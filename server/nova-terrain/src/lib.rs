//! Nova's planets: the ground of a body from a recipe, a seed and edits.
//! Pure and deterministic: no IO, no clock, the same bits everywhere.
//!
//! Metres and f64, in body-fixed axes: +Z north, the prime meridian on +X.
//! A place is a unit vector from the body's centre; its ground is a height
//! above the body's radius. The surface is cut into patches, a cube-sphere's
//! quadtree ([`PatchKey`]).
//!
//! Transcendental functions are `libm`'s, never `std`'s, whose last bits
//! differ between platforms: KSP and the server must make the same ground.

pub mod bake;
mod edit;
pub mod landform;
pub mod lava;
pub mod math;
pub mod planets;
pub mod recipe;
mod mesh;
mod relief;
mod sample;
mod sphere;
mod strokes;
mod volume;

pub use bake::GlobeMaps;
pub use edit::{Edit, EditError, EditShape};
pub use lava::{Lava, LavaVertex, Molten};
pub use mesh::PatchMesh;
pub use relief::{Grid, Texel, BORDER, INNER, TEXELS};
pub use sample::{Air, Planet, Sample, Sea, Surface, Terrain, MATERIALS, DARK_ROCK, ROCK};
pub use sphere::{PatchKey, Side, CELLS};
pub use volume::{Volume, MUN_CAVE_LATITUDE, MUN_CAVE_LONGITUDE};
