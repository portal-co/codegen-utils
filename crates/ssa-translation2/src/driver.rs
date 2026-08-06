//! Generic SSA-to-SSA translation driver.
//!
//! The driver is responsible for walking the source CFG, creating corresponding
//! target blocks, mapping block parameters, and ensuring that every reachable
//! source value is translated exactly once.  The actual IR-specific work is
//! delegated to the [`Translator`] trait.

use alloc::collections::BTreeMap;
use anyhow::Result;
use arena_traits::{Arena, IndexAlloc};
use cfg_traits::{Block as CfgBlock, Target as CfgTarget, Term as CfgTerm};
use ssa_traits::{Block, TypedFunc};

/// IR-specific translation callbacks.
///
/// Implementors receive the source function immutably and mutate the target
/// function and the current target block.  The driver guarantees that every
/// source block is visited at most once in a BFS from the entry, and that
/// block-parameter mappings are available before the block's body is
/// translated.
pub trait Translator<F: TypedFunc, G: TypedFunc> {
    /// Translate the block parameters of `src_block` into `dst_block`.
    fn translate_blockparams(
        &mut self,
        src: &F,
        src_block: F::Block,
        dst: &mut G,
        dst_block: G::Block,
    ) -> Result<()>;

    /// Translate a single source value and append it to `dst_block`.
    fn translate_value(
        &mut self,
        src: &F,
        src_value: F::Value,
        dst: &mut G,
        dst_block: G::Block,
    ) -> Result<G::Value>;

    /// Translate the terminator of `src_block` and terminate `dst_block`.
    /// `block_map` contains target blocks for every CFG successor.
    fn translate_terminator(
        &mut self,
        src: &F,
        src_block: F::Block,
        block_map: &BTreeMap<F::Block, G::Block>,
        dst: &mut G,
        dst_block: G::Block,
    ) -> Result<()>;
}

/// Translate reachable blocks of `src` into `dst`, starting at `dst_entry`.
///
/// The driver creates a target block on demand for every reachable source
/// block and records the mapping in a local block map.  It does not attempt to
/// handle irreducible CFGs or loops specially; those concerns belong to the
/// translator or to a higher-level pass such as `ssa-reloop2`.
pub fn translate<
    F: TypedFunc<Block: Ord + Clone, Value: Clone>,
    G: TypedFunc<
        Block: Ord + Clone,
        Blocks: Arena<G::Block, Output: Block<G> + Default>,
    >,
    T: Translator<F, G>,
>(
    src: &F,
    dst: &mut G,
    dst_entry: G::Block,
    translator: &mut T,
) -> Result<()> {
    let mut block_map: BTreeMap<F::Block, G::Block> = BTreeMap::new();
    let mut queue: alloc::vec::Vec<F::Block> = alloc::vec::Vec::new();
    block_map.insert(src.entry(), dst_entry);
    queue.push(src.entry());

    while let Some(src_block) = queue.pop() {
        let dst_block = block_map[&src_block].clone();
        translator.translate_blockparams(src, src_block.clone(), dst, dst_block.clone())?;
        for value in src.blocks()[src_block.clone()].insts() {
            translator.translate_value(src, value, dst, dst_block.clone())?;
        }

        // Discover successor target blocks before translating the terminator so
        // the terminator can refer to blocks that have not been translated yet.
        let succs: alloc::vec::Vec<F::Block> = src.blocks()[src_block.clone()]
            .term()
            .targets()
            .map(|t| t.block())
            .collect();
        for succ in &succs {
            if !block_map.contains_key(succ) {
                let new_dst = dst.blocks_mut().alloc(Default::default());
                block_map.insert(succ.clone(), new_dst);
                queue.push(succ.clone());
            }
        }

        translator.translate_terminator(
            src,
            src_block,
            &block_map,
            dst,
            dst_block,
        )?;
    }
    Ok(())
}