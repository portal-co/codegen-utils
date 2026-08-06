#![allow(dead_code)]
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use arena_traits::{IndexAlloc, IndexIter};
use cfg_traits::{Block as CfgBlock, Func as CfgFunc, Target as CfgTarget, Term as CfgTerm};
use core::hash::Hash;
use core::iter::{empty, once};
use ssa_traits::{Block, Func, HasValues, Target, TypedBlock, TypedFunc, TypedValue, Value};

// A minimal test IR: usize-indexed blocks and values, simple operators.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TVal {
    Param(usize),
    Op(TTermOp, Vec<usize>),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TTermOp {
    Add,
}

impl HasValues<TFunc> for TVal {
    fn values<'a>(&'a self, _f: &'a TFunc) -> Box<dyn Iterator<Item = usize> + 'a> {
        match self {
            TVal::Param(_) => Box::new(empty()),
            TVal::Op(_, args) => Box::new(args.iter().cloned()),
        }
    }
    fn values_mut<'a>(
        &'a mut self,
        _g: &'a mut TFunc,
    ) -> Box<dyn Iterator<Item = &'a mut usize> + 'a>
    where
        TFunc: 'a,
    {
        match self {
            TVal::Param(_) => Box::new(empty()),
            TVal::Op(_, args) => Box::new(args.iter_mut()),
        }
    }
}
impl Value<TFunc> for TVal {}
impl TypedValue<TFunc> for TVal {
    fn ty(&self, _func: &TFunc) -> () {}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TTerm(pub TTermEnum);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TTermEnum {
    Return(usize),
    Jmp(TTarget),
    CondJmp { cond: usize, if_true: TTarget, if_false: TTarget },
}
impl Default for TTermEnum {
    fn default() -> Self { TTermEnum::Return(0) }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TTarget {
    pub block: usize,
    pub args: Vec<usize>,
}

impl HasValues<TFunc> for TTarget {
    fn values<'a>(&'a self, _f: &'a TFunc) -> Box<dyn Iterator<Item = usize> + 'a> {
        Box::new(self.args.iter().cloned())
    }
    fn values_mut<'a>(
        &'a mut self,
        _g: &'a mut TFunc,
    ) -> Box<dyn Iterator<Item = &'a mut usize> + 'a>
    where
        TFunc: 'a,
    {
        Box::new(self.args.iter_mut())
    }
}
impl CfgTarget<TFunc> for TTarget {
    fn block(&self) -> usize { self.block }
    fn block_mut(&mut self) -> &mut usize { &mut self.block }
}
impl CfgTerm<TFunc> for TTarget {
    type Target = TTarget;
    fn targets<'a>(&'a self) -> Box<dyn Iterator<Item = &'a TTarget> + 'a>
    where
        TFunc: 'a,
    {
        Box::new(once(self))
    }
    fn targets_mut<'a>(&'a mut self) -> Box<dyn Iterator<Item = &'a mut TTarget> + 'a>
    where
        TFunc: 'a,
    {
        Box::new(once(self))
    }
}
impl Target<TFunc> for TTarget {
    fn push_value(&mut self, v: usize) { self.args.push(v); }
    fn from_values_and_block(a: impl Iterator<Item = usize>, k: usize) -> Self {
        TTarget { block: k, args: a.collect() }
    }
}
impl HasValues<TFunc> for TTerm {
    fn values<'a>(&'a self, _f: &'a TFunc) -> Box<dyn Iterator<Item = usize> + 'a> {
        match &self.0 {
            TTermEnum::Return(v) => Box::new(once(*v)),
            TTermEnum::Jmp(t) => t.values(_f),
            TTermEnum::CondJmp { cond, if_true, if_false } => {
                Box::new(once(*cond).chain(if_true.values(_f)).chain(if_false.values(_f)))
            }
        }
    }
    fn values_mut<'a>(&'a mut self, _g: &'a mut TFunc) -> Box<dyn Iterator<Item = &'a mut usize> + 'a>
    where
        TFunc: 'a,
    {
        match &mut self.0 {
            TTermEnum::Return(v) => Box::new(once(v)),
            TTermEnum::Jmp(_) => Box::new(empty()),
            TTermEnum::CondJmp { cond, .. } => Box::new(once(cond)),
        }
    }
}
impl CfgTerm<TFunc> for TTerm {
    type Target = TTarget;
    fn targets<'a>(&'a self) -> Box<dyn Iterator<Item = &'a TTarget> + 'a>
    where
        TFunc: 'a,
    {
        match &self.0 {
            TTermEnum::Return(_) => Box::new(empty()),
            TTermEnum::Jmp(t) => Box::new(once(t)),
            TTermEnum::CondJmp { if_true, if_false, .. } => {
                Box::new([if_true, if_false].into_iter())
            }
        }
    }
    fn targets_mut<'a>(&'a mut self) -> Box<dyn Iterator<Item = &'a mut TTarget> + 'a>
    where
        TFunc: 'a,
    {
        match &mut self.0 {
            TTermEnum::Return(_) => Box::new(empty()),
            TTermEnum::Jmp(t) => Box::new(once(t)),
            TTermEnum::CondJmp { if_true, if_false, .. } => {
                let mut out: Vec<&'a mut TTarget> = Vec::new();
                out.push(if_true);
                out.push(if_false);
                Box::new(out.into_iter())
            }
        }
    }
}
// Term blanket impl in ssa_traits covers TTerm because it implements HasValues + cfg_traits::Term with Target: Target.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TBlock {
    pub params: Vec<((), usize)>,
    pub stmts: Vec<usize>,
    pub term: TTerm,
}

impl CfgBlock<TFunc> for TBlock {
    type Terminator = TTerm;
    fn term(&self) -> &TTerm { &self.term }
    fn term_mut(&mut self) -> &mut TTerm { &mut self.term }
}
impl Block<TFunc> for TBlock {
    fn insts(&self) -> impl Iterator<Item = usize> { self.stmts.iter().cloned() }
    fn add_inst(func: &mut TFunc, key: usize, v: usize) {
        func.blocks[key].stmts.push(v);
    }
}
impl TypedBlock<TFunc> for TBlock {
    fn params(&self) -> impl Iterator<Item = ((), usize)> { self.params.iter().cloned() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VecArena<T>(pub Vec<T>);
impl<T> Default for VecArena<T> {
    fn default() -> Self { Self(Vec::new()) }
}

impl<T> core::ops::Index<usize> for VecArena<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T { &self.0[i] }
}
impl<T> core::ops::IndexMut<usize> for VecArena<T> {
    fn index_mut(&mut self, i: usize) -> &mut T { &mut self.0[i] }
}
impl<T> IndexAlloc<usize> for VecArena<T> {
    fn alloc(&mut self, v: T) -> usize {
        let id = self.0.len();
        self.0.push(v);
        id
    }
}
impl<T> IndexIter<usize> for VecArena<T> {
    fn iter<'a>(&'a self) -> Box<dyn Iterator<Item = usize> + 'a> {
        Box::new(0..self.0.len())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TFunc {
    pub blocks: VecArena<TBlock>,
    pub values: VecArena<TVal>,
    pub entry: usize,
}
impl Default for TFunc {
    fn default() -> Self {
        Self { blocks: VecArena::default(), values: VecArena::default(), entry: 0 }
    }
}

impl CfgFunc for TFunc {
    type Block = usize;
    type Blocks = VecArena<TBlock>;
    fn blocks(&self) -> &VecArena<TBlock> { &self.blocks }
    fn blocks_mut(&mut self) -> &mut VecArena<TBlock> { &mut self.blocks }
    fn entry(&self) -> usize { self.entry }
}
impl Func for TFunc {
    type Value = usize;
    type Values = VecArena<TVal>;
    fn values(&self) -> &VecArena<TVal> { &self.values }
    fn values_mut(&mut self) -> &mut VecArena<TVal> { &mut self.values }
}
impl TypedFunc for TFunc {
    type Ty = ();
    fn add_blockparam(&mut self, k: usize, _ty: ()) -> usize {
        let v = self.values.alloc(TVal::Param(k));
        self.blocks[k].params.push(((), v));
        v
    }
}

fn build_func() -> TFunc {
    TFunc::default()
}

fn add_block(f: &mut TFunc) -> usize {
    f.blocks.alloc(TBlock::default())
}

fn add_op(f: &mut TFunc, block: usize, op: TTermOp, args: &[usize]) -> usize {
    let v = f.values.alloc(TVal::Op(op, args.to_vec()));
    f.blocks[block].stmts.push(v);
    v
}

#[test]
fn domtree_on_simple_linear_cfg() {
    let mut f = build_func();
    let b0 = add_block(&mut f);
    let b1 = add_block(&mut f);
    f.entry = b0;
    f.blocks[b0].term = TTerm(TTermEnum::Jmp(TTarget { block: b1, args: vec![] }));
    f.blocks[b1].term = TTerm(TTermEnum::Return(0));

    let idom = crate::dom::domtree(&f);
    assert!(crate::dom::dominates::<TFunc>(&idom, Some(b0), Some(b0)));
    assert!(crate::dom::dominates::<TFunc>(&idom, Some(b0), Some(b1)));
    assert!(!crate::dom::dominates::<TFunc>(&idom, Some(b1), Some(b0)));
}

impl crate::reducify::RedFunc for TFunc {}

struct TDcePolicy;
impl crate::dce::DcePolicy<TFunc> for TDcePolicy {
    fn is_root(&self, _f: &TFunc, _v: usize) -> bool { false }
    fn remove_value(&mut self, f: &mut TFunc, v: usize) {
        for block in f.blocks.0.iter_mut() {
            block.stmts.retain(|&x| x != v);
        }
    }
    fn remove_block(&mut self, f: &mut TFunc, block: usize) {
        f.blocks.0[block] = TBlock::default();
    }
}

#[test]
fn dce_removes_dead_value_and_unreachable_block() {
    let mut f = build_func();
    let b0 = add_block(&mut f);
    let b1 = add_block(&mut f);
    let b2 = add_block(&mut f);
    f.entry = b0;

    let live = add_op(&mut f, b0, TTermOp::Add, &[]);
    let dead = add_op(&mut f, b0, TTermOp::Add, &[]);
    f.blocks[b0].term = TTerm(TTermEnum::Jmp(TTarget { block: b1, args: vec![] }));
    f.blocks[b1].term = TTerm(TTermEnum::Return(live));
    // b2 is unreachable and contains a value.
    let _unreachable_val = add_op(&mut f, b2, TTermOp::Add, &[]);
    f.blocks[b2].term = TTerm(TTermEnum::Return(0));

    crate::dce::dce(&mut f, &mut TDcePolicy);

    assert!(
        f.blocks[b0].stmts.contains(&live) && !f.blocks[b0].stmts.contains(&dead),
        "DCE should keep the live value and remove the dead one"
    );
    assert_eq!(f.blocks[b2].stmts.len(), 0, "unreachable block should be cleared");
}

#[test]
fn reducify_duplicates_irreducible_diamond() {
    // Classic irreducible loop: two entries (b1 and b2) into body b3,
    // with a back-edge b3 -> b1.
    let mut f = build_func();
    let b0 = add_block(&mut f);
    let b1 = add_block(&mut f);
    let b2 = add_block(&mut f);
    let b3 = add_block(&mut f);
    f.entry = b0;

    let cond = add_op(&mut f, b0, TTermOp::Add, &[]);
    f.blocks[b0].term = TTerm(TTermEnum::CondJmp {
        cond,
        if_true: TTarget { block: b1, args: vec![] },
        if_false: TTarget { block: b2, args: vec![] },
    });
    f.blocks[b1].term = TTerm(TTermEnum::Jmp(TTarget { block: b3, args: vec![] }));
    f.blocks[b2].term = TTerm(TTermEnum::Jmp(TTarget { block: b3, args: vec![] }));
    f.blocks[b3].term = TTerm(TTermEnum::Jmp(TTarget { block: b1, args: vec![] }));

    let mut r = crate::reducify::Reducifier::<TFunc>::default();
    r.run(&mut f);

    assert!(
        f.blocks.0.len() > 4,
        "reducify should duplicate blocks for an irreducible diamond loop"
    );
}

#[test]
fn maxssa_threads_cross_block_use() {
    extern crate std;
    let mut f = build_func();
    let b0 = add_block(&mut f);
    let b1 = add_block(&mut f);
    f.entry = b0;

    let one = f.values.alloc(TVal::Op(TTermOp::Add, vec![]));
    f.blocks[b0].stmts.push(one);
    f.blocks[b0].term = TTerm(TTermEnum::Jmp(TTarget { block: b1, args: vec![] }));
    // Use `one` from b1 via a new instruction that references it.
    let use_one = f.values.alloc(TVal::Op(TTermOp::Add, vec![one]));
    f.blocks[b1].stmts.push(use_one);
    f.blocks[b1].term = TTerm(TTermEnum::Return(use_one));

    crate::maxssa::maxssa(&mut f);

    // b1 should have a block param for `one`, and the branch to b1 should pass `one`.
    assert_eq!(f.blocks[b1].params.len(), 1, "b1 should gain a block param for cross-block value");
    let param = f.blocks[b1].params[0].1;
    assert!(matches!(f.values[param], TVal::Param(k) if k == b1));
    assert_eq!(f.blocks[b0].term.0, TTermEnum::Jmp(TTarget { block: b1, args: vec![one] }),
              "branch from b0 to b1 must pass the original value as argument");
    // The use_one instruction should now reference the block param.
    assert_eq!(f.values[f.blocks[b1].stmts[0]], TVal::Op(TTermOp::Add, vec![param]));
}