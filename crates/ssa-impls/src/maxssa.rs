use crate::preds;
use alloc::{
    collections::{BTreeMap, BTreeSet},
    vec::Vec,
};
use arena_traits::{Arena, IndexIter};
use cfg_traits::{Block as CFGBlock, Target as CFGTarget, Term as CFGTerm};
use core::hash::Hash;
use ssa_traits::{Block, Func, HasValues, Target, TypedFunc, TypedValue};

/// Configuration for the generic max-SSA pass.
///
/// `cut_blocks` is the set of blocks at which the pass must insert explicit
/// block parameters. When `None`, every block is treated as a cut block,
/// producing full max-SSA. When `Some`, only the listed blocks force values to
/// be threaded through params; values used across other blocks are left as
/// cross-block references (if the IR supports it) or handled by the policy.
pub struct MaxSsaConfig<F: TypedFunc> {
    /// Blocks at which all live values must cross through block params.
    /// `None` means all blocks.
    pub cut_blocks: Option<BTreeSet<F::Block>>,
}

impl<F: TypedFunc> Default for MaxSsaConfig<F> {
    fn default() -> Self {
        Self { cut_blocks: None }
    }
}

/// Policy hooks for the generic max-SSA pass.
///
/// `ThreadedValue` is an opaque token produced by `should_thread` and consumed
/// by `materialize_use`. It lets a policy carry per-value state from the
/// decision point to every use site without recomputing it.
pub trait MaxSsaPolicy<F: TypedFunc> {
    type ThreadedValue;

    /// Decide whether `value` should be threaded as a block param in `block`.
    /// Return `Some(token)` if it should be threaded; the driver will pass the
    /// token back to `materialize_use` at every use site.
    fn should_thread(
        &self,
        f: &F,
        value: F::Value,
        block: F::Block,
    ) -> Option<Self::ThreadedValue>;

    /// Materialize a use of a threaded value in `use_block`. The `token` is the
    /// value returned by `should_thread` for this value; the policy may use it
    /// to emit a block-param reference, a reload, a copy, or any other IR-specific
    /// materialization.
    fn materialize_use(
        &self,
        f: &mut F,
        token: Self::ThreadedValue,
        use_block: F::Block,
    ) -> F::Value;
}

/// Default policy: thread every value that is live across a cut block.
pub struct DefaultPolicy<F: TypedFunc> {
    _marker: core::marker::PhantomData<F>,
}

impl<F: TypedFunc> DefaultPolicy<F> {
    /// Create a new default policy.
    pub fn new() -> Self {
        Self {
            _marker: core::marker::PhantomData,
        }
    }
}

impl<F: TypedFunc> Default for DefaultPolicy<F> {
    fn default() -> Self {
        Self::new()
    }
}

impl<F: TypedFunc<Block: Ord + Hash + Clone, Value: Hash + Clone + Ord>> MaxSsaPolicy<F>
    for DefaultPolicy<F>
{
    type ThreadedValue = F::Value;

    fn should_thread(
        &self,
        _f: &F,
        value: F::Value,
        _block: F::Block,
    ) -> Option<Self::ThreadedValue> {
        Some(value)
    }

    fn materialize_use(
        &self,
        _f: &mut F,
        token: Self::ThreadedValue,
        _use_block: F::Block,
    ) -> F::Value {
        token
    }
}

/// Run max-SSA on `f` with the default policy and the given configuration.
pub fn maxssa<
    F: TypedFunc<
        Block: Ord + Hash + Clone,
        Value: Hash + Clone + Ord,
        Values: Arena<F::Value, Output: Clone>,
        Blocks: Arena<F::Block, Output: Block<F, Terminator: Clone>>,
    >,
>(
    f: &mut F,
) {
    run(f, &DefaultPolicy::new(), MaxSsaConfig::default());
}

/// Run max-SSA on `f` with a custom policy and an optional explicit cut set.
///
/// `cut_blocks` denotes the blocks at which a cross-block use must become a
/// block parameter. `None` retains full max-SSA behavior; callers such as a
/// reducifier can provide the smaller set of control-flow cut points.
pub fn run_with_cut_blocks<
    F: TypedFunc<
        Block: Ord + Hash + Clone,
        Value: Hash + Clone + Ord,
        Values: Arena<F::Value, Output: Clone>,
        Blocks: Arena<F::Block, Output: Block<F, Terminator: Clone>>,
    >,
>(
    body: &mut F,
    policy: &impl MaxSsaPolicy<F>,
    cut_blocks: Option<BTreeSet<F::Block>>,
) {
    run(body, policy, MaxSsaConfig { cut_blocks });
}

/// Run max-SSA on `f` with a custom policy and configuration.
pub fn run<
    F: TypedFunc<
        Block: Ord + Hash + Clone,
        Value: Hash + Clone + Ord,
        Values: Arena<F::Value, Output: Clone>,
        Blocks: Arena<F::Block, Output: Block<F, Terminator: Clone>>,
    >,
>(
    body: &mut F,
    policy: &impl MaxSsaPolicy<F>,
    config: MaxSsaConfig<F>,
) {
    MaxSSAPass::new(policy, config).run(body);
}

/// Internal max-SSA driver.
struct MaxSSAPass<'a, F: TypedFunc, P: MaxSsaPolicy<F>> {
    /// Blocks at which all live values must cross through blockparams
    /// (or if None, then all blocks).
    cut_blocks: Option<BTreeSet<F::Block>>,
    policy: &'a P,
    /// Additional block args that must be passed to each block, in
    /// order. Value numbers are *original* values.
    new_args: BTreeMap<F::Block, Vec<F::Value>>,
    /// For each block, a value map: from original value to local copy
    /// of value.
    value_map: BTreeMap<(F::Block, F::Value), F::Value>,
    /// Opaque tokens associated with each threaded value, per block.
    /// Stored alongside `new_args` so the policy can use them during
    /// `materialize_use`.
    tokens: BTreeMap<(F::Block, F::Value), P::ThreadedValue>,
}

impl<
        'a,
        F: TypedFunc<
            Block: Ord + Hash + Clone,
            Value: Hash + Clone + Ord,
            Values: Arena<F::Value, Output: Clone>,
            Blocks: Arena<F::Block, Output: Block<F, Terminator: Clone>>,
        >,
        P: MaxSsaPolicy<F>,
    > MaxSSAPass<'a, F, P>
{
    fn new(policy: &'a P, config: MaxSsaConfig<F>) -> Self {
        Self {
            cut_blocks: config.cut_blocks,
            policy,
            new_args: BTreeMap::new(),
            value_map: BTreeMap::new(),
            tokens: BTreeMap::new(),
        }
    }

    fn is_cut_block(&self, block: &F::Block) -> bool {
        self.cut_blocks
            .as_ref()
            .map(|cut| cut.contains(block))
            .unwrap_or(true)
    }

    fn run(mut self, body: &mut F) {
        for block in body.blocks().iter().collect::<Vec<_>>() {
            self.visit(body, block);
        }
        self.update(body);
    }

    fn visit(&mut self, body: &mut F, block: F::Block) {
        // For each use in the block, process the use. Collect all
        // uses first to deduplicate and allow more efficient
        // processing (and to appease the borrow checker).
        let mut uses = BTreeSet::default();
        for inst in body.blocks()[block.clone()].insts() {
            for w in <F as Func>::values(&*body)[inst].values(body) {
                uses.insert(w);
            }
        }
        for u in body.blocks()[block.clone()].term().values(body) {
            uses.insert(u.clone());
        }
        for u in uses {
            self.visit_use(body, block.clone(), u);
        }
    }

    fn visit_use(&mut self, body: &mut F, block: F::Block, value: F::Value) {
        if self.value_map.contains_key(&(block.clone(), value.clone())) {
            return;
        }
        // Value defined in this block: no need to thread.
        for i in body.blocks()[block.clone()].insts() {
            if i == value {
                return;
            }
        }
        // If this is not a cut block, leave the value as a cross-block reference.
        if !self.is_cut_block(&block) {
            return;
        }
        // Ask the policy whether this value should be threaded here.
        let token = match self.policy.should_thread(body, value.clone(), block.clone()) {
            Some(t) => t,
            None => return,
        };

        self.new_args
            .entry(block.clone())
            .or_default()
            .push(value.clone());
        self.tokens
            .insert((block.clone(), value.clone()), token);

        // Create a placeholder value.
        let ty = <F as Func>::values(&*body)[value.clone()].ty(body);
        let blockparam = body.add_blockparam(block.clone(), ty);
        self.value_map
            .insert((block.clone(), value.clone()), blockparam);

        // Recursively visit preds and use the value there, to ensure
        // they have the value available as well.
        for pred in preds(&*body, block.clone()).collect::<Vec<_>>() {
            // Only recurse if the pred doesn't already have this value mapped.
            if !self.value_map.contains_key(&(pred.clone(), value.clone())) {
                self.visit_use(body, pred, value.clone());
            }
        }
    }

    fn update_branch_args(&mut self, body: &mut F) {
        // First pass: materialize any policy fallbacks for (block, new_arg) pairs
        // that are not in value_map. We do this before borrowing any targets.
        let mut fallback: BTreeMap<(F::Block, F::Value), F::Value> = BTreeMap::new();
        let keys: Vec<(F::Block, F::Value)> = self
            .new_args
            .iter()
            .flat_map(|(b, vs)| vs.iter().map(move |v| (b.clone(), v.clone())))
            .collect();
        for (block, new_arg) in keys {
            let key = (block.clone(), new_arg.clone());
            if self.value_map.get(&key).is_none() {
                let token = self
                    .tokens
                    .remove(&key)
                    .expect("missing token for threaded value");
                let v = self.policy.materialize_use(body, token, block.clone());
                fallback.insert(key.clone(), v);
            }
        }

        for block in body.blocks().iter().collect::<Vec<_>>() {
            let blockdata = &mut body.blocks_mut()[block.clone()];
            for target in blockdata.term_mut().targets_mut() {
                if let Some(new_args) = self.new_args.get(&target.block()).cloned() {
                    for new_arg in new_args {
                        let key = (block.clone(), new_arg.clone());
                        let actual_value = self
                            .value_map
                            .get(&key)
                            .cloned()
                            .or_else(|| fallback.get(&key).cloned())
                            .unwrap_or(new_arg.clone());
                        target.push_value(actual_value);
                    }
                }
            }
        }
    }

    fn update_uses(&mut self, body: &mut F, block: F::Block) {
        let resolve = |value: F::Value| {
            self.value_map
                .get(&(block.clone(), value.clone()))
                .cloned()
                .unwrap_or(value)
        };
        for inst in body.blocks()[block.clone()].insts().collect::<Vec<_>>() {
            let mut def = <F as Func>::values(&*body)[inst.clone()].clone();
            for a in def.values_mut(body) {
                *a = resolve(a.clone());
            }
            body.values_mut()[inst] = def;
        }
        let mut term = body.blocks()[block.clone()].term().clone();
        for a in term.values_mut(body) {
            *a = resolve(a.clone());
        }
        *body.blocks_mut()[block.clone()].term_mut() = term;
    }

    fn update(&mut self, body: &mut F) {
        self.update_branch_args(body);
        for block in body.blocks().iter().collect::<Vec<_>>() {
            self.update_uses(body, block);
        }
    }
}
