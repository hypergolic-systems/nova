//! Nova's aerodynamics, a pure and deterministic library with no dependencies
//! outside `std`, so that its evaluator can be mirrored in C# for KSP
//! (`docs/superpowers/specs/2026-12-16-aero-design.md`, `specs/design/aero.md`).
//!
//! - [`geometry`]: vectors, poses, and a part's shape as convex pieces (k-DOPs).
//! - [`flow`]: the air's laws that do not depend on a vessel (viscosity, skin friction).
//! - [`curve`]: coefficients tabulated against Mach at fixed knots.

pub mod curve;
pub mod flow;
pub mod geometry;
