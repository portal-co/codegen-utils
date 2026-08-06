//! Generic dead-code elimination (DCE) for SSA-like IRs.
//!
//! This module provides a policy-driven DCE driver.  The driver itself is
//! IR-agnostic: it computes the set of reachable blocks and the set of live
//! values, then delegates actual removal to the policy.  A policy can therefore
//! implement removal by dropping instructions from a block, replacing values
//! with a tombstone, or rebuilding the function entirely.

use alloc::{
    collections::{BTreeSet, VecDeque},
    vec::Vec,
};
use arena_traits::{Arena, IndexIter};
use cfg_traits::{Block as CfgBlock, Target as CfgTarget, Term as CfgTerm};
use core::hash::Hash;
use ssa_traits::{Block, Func, HasValues, TypedBlock, TypedFunc, Value};

/// Policy hooks for the generic DCE driver.
///
/// The driver computes liveness and reachability; the policy decides which
/// values are roots (must be kept even if their operands become dead) and
/// performs the actual IR mutations.
pub trait DcePolicy<F: TypedFunc> {
    /// Return `true` if `value` is a root that must be kept.
    fn is_root(&self, f: &F, value: F::Value) -> bool;

    /// Remove a dead value from the function.
    fn remove_value(&mut self, f: &mut F, value: F::Value);

    /// Remove an unreachable block from the function.
    fn remove_block(&mut self, f: &mut F, block: F::Block);
}

/// Compute the set of blocks reachable from the function entry.
fn reachable_blocks<
    F: Func<
        Block: Ord + Hash + Clone,
        Blocks: Arena<F::Block, Output: Block<F>>,
    >,
>(f: &F) -> BTreeSet<F::Block> {
    let mut visited: BTreeSet<F::Block> = BTreeSet::new();
    let mut queue: VecDeque<F::Block> = VecDeque::new();
    queue.push_back(f.entry());
    visited.insert(f.entry());
    while let Some(block) = queue.pop_front() {
        for target in f.blocks()[block.clone()].term().targets() {
            let succ = target.block();
            if visited.insert(succ.clone()) {
                queue.push_back(succ);
            }
        }
    }
    visited
}

/// Run dead-code elimination on `f` using the supplied policy.
///
/// The algorithm:
/// 1. Compute reachable blocks via BFS from the entry.
/// 2. Seed liveness with block parameters, terminator operands, and any
///    extra roots declared by the policy.
/// 3. Propagate liveness backwards through value operands.
/// 4. Ask the policy to remove every dead value in a reachable block.
/// 5. Ask the policy to remove every unreachable block.
pub fn dce<
    F: TypedFunc<
        Block: Ord + Hash + Clone,
        Value: Ord + Hash + Clone,
        Blocks: Arena<F::Block, Output: TypedBlock<F>>,
        Values: Arena<F::Value, Output: Value<F>>,
    >,
>(
    f: &mut F,
    policy: &mut impl DcePolicy<F>,
) {
    let reachable = reachable_blocks(f);
    let mut live: BTreeSet<F::Value> = BTreeSet::new();

    // Seed liveness.
    for block in &reachable {
        let block_ref = &f.blocks()[block.clone()];
        // Block parameters are kept so that branch-argument lists remain
        // consistent; removing them would require updating every predecessor.
        for (_, param) in block_ref.params() {
            live.insert(param);
        }
        // Values referenced by terminators are roots.
        for v in block_ref.term().values(f) {
            live.insert(v);
        }
    }
    // Policy-declared roots among reachable instructions.
    for block in &reachable {
        let insts: Vec<F::Value> = f.blocks()[block.clone()].insts().collect();
        for v in &insts {
            if policy.is_root(f, v.clone()) {
                live.insert(v.clone());
            }
        }
    }

    // Backward propagation: a live value keeps its operands alive.
    let mut worklist: Vec<F::Value> = live.iter().cloned().collect();
    while let Some(v) = worklist.pop() {
        for operand in f.values()[v.clone()].values(f) {
            if live.insert(operand.clone()) {
                worklist.push(operand);
            }
        }
    }

    // Remove dead values from reachable blocks.
    for block in &reachable {
        let to_remove: Vec<F::Value> = f.blocks()[block.clone()]
            .insts()
            .filter(|v| !live.contains(v))
            .collect();
        for v in to_remove {
            policy.remove_value(f, v);
        }
    }

    // Remove unreachable blocks.
    let all_blocks: Vec<F::Block> = f.blocks().iter().collect();
    for block in all_blocks {
        if !reachable.contains(&block) {
            policy.remove_block(f, block);
        }
    }
}