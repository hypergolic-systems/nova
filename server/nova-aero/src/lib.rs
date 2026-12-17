//! Nova's aerodynamics, a pure and deterministic library with no dependencies
//! outside `std` (`parry3d-f64` is a test oracle only), so that its evaluator
//! can be mirrored in C# for KSP
//! (`docs/superpowers/specs/2026-12-16-aero-design.md`, `specs/design/aero.md`).
//!
//! - [`frame`]: vectors and rigid poses (std only; the evaluator's).
//! - [`geometry`]: placements, and a part's shape as a triangle mesh.
//! - [`flow`]: the air's laws that do not depend on a vessel (viscosity, skin friction).
//! - [`curve`]: coefficients tabulated against Mach at fixed knots.
//! - [`voxel`]: a vessel's shape as voxels (a shell of its triangles and a flood of
//!   the outside air); what of each part the flow touches.
//! - [`sections`]: the area distribution along a vessel; its wave, pressure and base drag.
//! - [`body`]: each part's share of the body model, from the sections.
//! - [`wing`]: wing panels from their planforms: lift slope, stall, drag, interaction.
//! - [`model`]: a vessel's aerodynamic model (plain data, mirrored in C#).
//! - [`build`]: the model built from the parts' shapes and definitions.
//! - [`eval`]: each part's forces from its model and the flow, and a rigid
//!   vessel's total (mirrored in C#).
//! - [`cases`]: the shared cases the C# evaluator is checked against.

pub mod body;
pub mod build;
pub mod cases;
pub mod curve;
pub mod eval;
pub mod flow;
pub mod frame;
pub mod geometry;
pub mod model;
pub mod sections;
pub mod voxel;
pub mod wing;
