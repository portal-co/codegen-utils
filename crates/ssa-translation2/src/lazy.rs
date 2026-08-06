//! Integration hooks for [`portal-lazy-transform`].
//!
//! The intended design is a `PlanSource` adapter that treats each source SSA
//! function as an artifact, each function facet (e.g., a lowered stage) as a
//! facet, and uses the driver in [`crate::driver`] to resolve dependencies.
//!
//! A concrete adapter will be added once the artifact/facet identity for the
//! first consumer (likely Volar IR/VAFFLE or Dreamcomp CPS) is stable.

pub use portal_lazy_transform::*;