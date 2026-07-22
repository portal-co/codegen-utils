use std::collections::{BTreeMap, BTreeSet};

use arena_traits::IndexIter;
use cfg_traits::{Block as CfgBlock, Func, Target, Term};
use ssa_impls::{
    cfg::postorder,
    dom::{dominates, domtree},
};

pub type LoopId = u32;

#[derive(Debug, Clone)]
pub enum BranchMode {
    LoopBreak(LoopId),
    LoopBreakIntoMulti(LoopId),
    LoopContinue(LoopId),
    LoopContinueIntoMulti(LoopId),
    MergedBranch,
    MergedBranchIntoMulti,
    SetLabelAndBreak,
}

pub struct SimpleBlock<L: Ord + Clone> {
    pub label: L,
    pub immediate: Option<Box<StructuredBlock<L>>>,
    pub branches: BTreeMap<L, BranchMode>,
    pub next: Option<Box<StructuredBlock<L>>>,
}

pub struct LoopBlock<L: Ord + Clone> {
    pub loop_id: LoopId,
    pub inner: Box<StructuredBlock<L>>,
    pub next: Option<Box<StructuredBlock<L>>>,
}

pub struct MultipleBlock<L: Ord + Clone> {
    pub handled: Vec<HandledBlock<L>>,
}

pub struct HandledBlock<L: Ord + Clone> {
    pub labels: Vec<L>,
    pub inner: StructuredBlock<L>,
    pub break_after: bool,
}

pub enum StructuredBlock<L: Ord + Clone> {
    Simple(SimpleBlock<L>),
    Loop(LoopBlock<L>),
    Multiple(MultipleBlock<L>),
}

/// Stackify a CFG into structured control flow.
///
/// Generic over any `cfg_traits::Func` — does not depend on the `relooper` crate.
pub fn go<F>(f: &F) -> Box<StructuredBlock<F::Block>>
where
    F: Func,
    F::Block: Ord + Clone,
{
    let mut rpo = postorder(f);
    rpo.reverse(); // entry is rpo[0]

    assert!(!rpo.is_empty(), "CFG has no reachable blocks");

    let idom = domtree(f);

    // Predecessor map for efficient loop-body computation.
    let mut pred_map: BTreeMap<F::Block, Vec<F::Block>> = BTreeMap::new();
    for a in f.blocks().iter() {
        for t in f.blocks()[a.clone()].term().targets() {
            pred_map.entry(t.block()).or_default().push(a.clone());
        }
    }

    // Back edges: (a→b) is a back edge iff b dominates a.
    let mut back_edges: BTreeSet<(F::Block, F::Block)> = BTreeSet::new();
    for a in f.blocks().iter() {
        for t in f.blocks()[a.clone()].term().targets() {
            let b = t.block();
            if dominates::<F>(&idom, Some(b.clone()), Some(a.clone())) {
                back_edges.insert((a.clone(), b));
            }
        }
    }

    let loop_headers: BTreeSet<F::Block> = back_edges.iter().map(|(_, h)| h.clone()).collect();

    // Loop body of header H: all blocks dominated by H that can reach H via a back edge.
    let mut loop_body: BTreeMap<F::Block, BTreeSet<F::Block>> = BTreeMap::new();
    for header in &loop_headers {
        let mut body: BTreeSet<F::Block> = BTreeSet::new();
        body.insert(header.clone());
        let mut worklist: Vec<F::Block> = back_edges
            .iter()
            .filter(|(_, h)| h == header)
            .map(|(latch, _)| latch.clone())
            .collect();
        while let Some(b) = worklist.pop() {
            if body.contains(&b) {
                continue;
            }
            if dominates::<F>(&idom, Some(header.clone()), Some(b.clone())) {
                body.insert(b.clone());
                if let Some(preds) = pred_map.get(&b) {
                    for p in preds {
                        worklist.push(p.clone());
                    }
                }
            }
        }
        loop_body.insert(header.clone(), body);
    }

    let mut next_id: u32 = 0;
    build::<F>(
        &rpo,
        &idom,
        &back_edges,
        &loop_headers,
        &loop_body,
        &pred_map,
        &[],
        &mut next_id,
        f,
    )
    .expect("non-empty RPO produces a structured block")
}

fn successors<F: Func<Block: Clone>>(f: &F, b: F::Block) -> Vec<F::Block> {
    f.blocks()[b].term().targets().map(|t| t.block()).collect()
}

/// Recursive Stackifier: processes `rpo_slice` in order, emitting structured blocks.
fn build<F: Func<Block: Ord + Clone>>(
    rpo_slice: &[F::Block],
    idom: &BTreeMap<Option<F::Block>, F::Block>,
    back_edges: &BTreeSet<(F::Block, F::Block)>,
    loop_headers: &BTreeSet<F::Block>,
    loop_body: &BTreeMap<F::Block, BTreeSet<F::Block>>,
    pred_map: &BTreeMap<F::Block, Vec<F::Block>>,
    loop_stack: &[(F::Block, u32)], // innermost first
    next_id: &mut u32,
    f: &F,
) -> Option<Box<StructuredBlock<F::Block>>> {
    if rpo_slice.is_empty() {
        return None;
    }

    let b = rpo_slice[0].clone();
    let slice_set: BTreeSet<F::Block> = rpo_slice.iter().cloned().collect();
    let already_in_stack = loop_stack.iter().any(|(h, _)| *h == b);

    // ── Loop header: wrap the body in a Loop node ──────────────────────────
    if loop_headers.contains(&b) && !already_in_stack {
        let loop_id = *next_id;
        *next_id += 1;

        let body = loop_body.get(&b).expect("header has loop body");
        // Partition `rpo_slice` into the loop's own body and everything else, filtering
        // by actual `loop_body` membership rather than taking a contiguous range.
        //
        // A contiguous `rpo_slice[..=last_body_pos]` range is unsound: postorder can
        // interleave blocks that are *not* part of this loop between the loop's
        // header/middle and its latch (the block whose back edge closes the loop) —
        // e.g. an entirely unrelated sibling branch that happens to sort between them.
        // Slicing by position would then silently pull those unrelated blocks into the
        // loop's own body, corrupting both halves: the loop body gains dead weight it
        // doesn't dominate, and — more seriously — the latch itself can end up *outside*
        // its own loop's body slice, so anything the latch still needs to do gets
        // processed as if it were ordinary post-loop code. Since the latch's only
        // purpose is to jump back to the header, that misplaced code ends up emitting a
        // `continue`/`break` to a label that doesn't lexically enclose it — a hard
        // compile error in the target language, not just a subtly wrong result.
        let body_slice: Vec<F::Block> = rpo_slice
            .iter()
            .filter(|blk| body.contains(blk))
            .cloned()
            .collect();
        let rest: Vec<F::Block> = rpo_slice
            .iter()
            .filter(|blk| !body.contains(blk))
            .cloned()
            .collect();

        let mut new_stack: Vec<(F::Block, u32)> = Vec::with_capacity(loop_stack.len() + 1);
        new_stack.push((b.clone(), loop_id));
        new_stack.extend_from_slice(loop_stack);

        let inner = build::<F>(
            &body_slice,
            idom,
            back_edges,
            loop_headers,
            loop_body,
            pred_map,
            &new_stack,
            next_id,
            f,
        )
        .expect("loop body slice is non-empty");
        let next = build::<F>(
            &rest,
            idom,
            back_edges,
            loop_headers,
            loop_body,
            pred_map,
            loop_stack,
            next_id,
            f,
        );

        return Some(Box::new(StructuredBlock::Loop(LoopBlock {
            loop_id,
            inner,
            next,
        })));
    }

    // ── Plain block ────────────────────────────────────────────────────────
    let succs = successors::<F>(f, b.clone());
    let mut branches: BTreeMap<F::Block, BranchMode> = BTreeMap::new();
    let mut fwd_in_slice: Vec<F::Block> = Vec::new();

    for s in &succs {
        if back_edges.contains(&(b.clone(), s.clone())) {
            // Back edge → LoopContinue to the matching loop.
            let id = loop_stack
                .iter()
                .find(|(h, _)| h == s)
                .map(|(_, id)| *id)
                .unwrap_or(0);
            branches.insert(s.clone(), BranchMode::LoopContinue(id));
        } else if !slice_set.contains(s) {
            // Exits the current scope.
            if let Some((_, id)) = loop_stack.first() {
                // Inside a loop: emit a labeled break to the innermost loop.
                branches.insert(s.clone(), BranchMode::LoopBreak(*id));
            } else {
                // Outside all loops: the successor will be handled by the
                // enclosing Multiple's `next`. Just set CFF and fall through.
                branches.insert(s.clone(), BranchMode::MergedBranch);
            }
        } else {
            branches.insert(s.clone(), BranchMode::MergedBranch);
            fwd_in_slice.push(s.clone());
        }
    }

    // Sort forward in-slice successors by their position in this slice.
    let pos: BTreeMap<F::Block, usize> = rpo_slice
        .iter()
        .enumerate()
        .map(|(i, b)| (b.clone(), i))
        .collect();
    fwd_in_slice.sort_by_key(|b| pos[b]);

    // Simple fallthrough: zero or one forward successor that is the next block.
    let is_fallthrough = fwd_in_slice.len() == 0
        || (fwd_in_slice.len() == 1 && rpo_slice.get(1) == fwd_in_slice.first());

    if is_fallthrough {
        let next = build::<F>(
            &rpo_slice[1..],
            idom,
            back_edges,
            loop_headers,
            loop_body,
            pred_map,
            loop_stack,
            next_id,
            f,
        );
        return Some(Box::new(StructuredBlock::Simple(SimpleBlock {
            label: b,
            branches,
            immediate: None,
            next,
        })));
    }

    // Conditional / multi-way branch: emit a Multiple block.
    //
    // Partition `after` into each fwd_succ's own dominated region ("branch_region": every
    // block owned by *some* fwd_succ) versus the genuine reconverge point ("tail": blocks
    // owned by none, i.e. reachable other than exclusively through one specific arm) —
    // by dominance, not by rpo position. A single positional cutoff (`after[..r]` /
    // `after[r..]`) is unsound: postorder can interleave one arm's descendants with
    // another's (or with its own loop's latch), so any single "everything before this
    // index is a branch, everything after is the tail" split can silently exclude blocks
    // that dominance says truly belong to a branch — including, in the loop case, the
    // very latch that needs to close it, which then gets emitted as ordinary tail code
    // instead of loop-body code, producing a `continue`/`break` outside its own loop.
    let after = &rpo_slice[1..];
    // A fwd_succ `s` genuinely, exclusively owns itself only if every OTHER predecessor
    // it has (besides `b`, the block making this very branch) is itself dominated by `s`
    // — i.e. any extra incoming edge is an internal one from `s`'s own subtree (like a
    // nested loop's back edge), not an external merge from a sibling branch. Dominance
    // alone can't distinguish this for `blk == s` since every block trivially dominates
    // itself: without this check, a block that's *also* reachable from another fwd_succ
    // (e.g. the code after an `if`/loop that both branches eventually flow into) gets
    // wrongly treated as exclusive to whichever branch happens to name it directly,
    // instead of being recognized as the shared reconverge point. Concretely, that
    // wrongly turns it into its own `switch` case sitting alongside the loop's case —
    // and since a JS `switch` never re-dispatches after committing to a case, cff
    // transitioning to that value from *inside* the loop's own case never reaches it.
    let is_exclusive_fwd_succ = |s: &F::Block| -> bool {
        pred_map
            .get(s)
            .into_iter()
            .flatten()
            .all(|p| p == &b || dominates::<F>(idom, Some(s.clone()), Some(p.clone())))
    };
    let owned = |blk: &F::Block| -> bool {
        fwd_in_slice.iter().any(|s| {
            if !dominates::<F>(idom, Some(s.clone()), Some(blk.clone())) {
                return false;
            }
            blk != s || is_exclusive_fwd_succ(s)
        })
    };
    let branch_region: Vec<F::Block> = after.iter().filter(|blk| owned(blk)).cloned().collect();
    let tail: Vec<F::Block> = after.iter().filter(|blk| !owned(blk)).cloned().collect();
    let fwd_in_slice: Vec<F::Block> = fwd_in_slice.iter().filter(|s| owned(s)).cloned().collect();

    let handled = partition_branches::<F>(
        &branch_region,
        &fwd_in_slice,
        idom,
        back_edges,
        loop_headers,
        loop_body,
        pred_map,
        loop_stack,
        next_id,
        f,
    );

    let next = build::<F>(
        &tail,
        idom,
        back_edges,
        loop_headers,
        loop_body,
        pred_map,
        loop_stack,
        next_id,
        f,
    );

    Some(Box::new(StructuredBlock::Simple(SimpleBlock {
        label: b,
        branches,
        immediate: Some(Box::new(StructuredBlock::Multiple(MultipleBlock {
            handled,
        }))),
        next,
    })))
}

/// Assigns each block in `branch_region` to the fwd_succ that dominates it,
/// then recursively builds each handled block.
///
/// Ownership is decided by dominance (`s` owns `blk` iff `s` dominates `blk`), *not* by
/// position within `branch_region` — a contiguous `branch_region[start..end]` range
/// (keyed by two fwd_succs' positions) is unsound whenever postorder interleaves one
/// fwd_succ's descendants with another's, e.g. a loop whose latch happens to sort after
/// an unrelated sibling branch's blocks. Filtering by actual ownership keeps each
/// fwd_succ's full dominated region intact regardless of where its members land in rpo
/// order — the same fix applied to the loop-header body/rest split in `build`.
fn partition_branches<F: Func<Block: Ord + Clone>>(
    branch_region: &[F::Block],
    fwd_succs: &[F::Block], // sorted by RPO position
    idom: &BTreeMap<Option<F::Block>, F::Block>,
    back_edges: &BTreeSet<(F::Block, F::Block)>,
    loop_headers: &BTreeSet<F::Block>,
    loop_body: &BTreeMap<F::Block, BTreeSet<F::Block>>,
    pred_map: &BTreeMap<F::Block, Vec<F::Block>>,
    loop_stack: &[(F::Block, u32)],
    next_id: &mut u32,
    f: &F,
) -> Vec<HandledBlock<F::Block>> {
    fwd_succs
        .iter()
        .map(|s| {
            let region: Vec<F::Block> = branch_region
                .iter()
                .filter(|blk| dominates::<F>(idom, Some(s.clone()), Some((*blk).clone())))
                .cloned()
                .collect();
            let inner = build::<F>(
                &region,
                idom,
                back_edges,
                loop_headers,
                loop_body,
                pred_map,
                loop_stack,
                next_id,
                f,
            )
            .unwrap_or_else(|| {
                // Empty region — emit a bare Simple with no body.
                // This happens when the branch jumps directly to the reconverge point.
                Box::new(StructuredBlock::Simple(SimpleBlock {
                    label: s.clone(),
                    branches: BTreeMap::new(),
                    immediate: None,
                    next: None,
                }))
            });

            HandledBlock {
                labels: vec![s.clone()],
                inner: *inner,
                break_after: true,
            }
        })
        .collect()
}
