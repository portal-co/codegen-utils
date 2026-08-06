//! `ssa-translation2` — a new SSA-to-SSA lowering and transformation framework.
//!
//! This crate deliberately separates the **driver** (how to walk a source SSA
//! function and build a target SSA function) from the **translator** (what to
//! do with each value, terminator, and block parameter).  It also exposes hooks
//! for [`portal-lazy-transform`] so that lazy / demand-driven translation stages
//! can drive the same translator implementation.
#![no_std]
extern crate alloc;

pub mod driver;
pub mod lazy;