//! A patch's ground finer than its triangles: a picture of its slopes and of
//! what it is made of, to be laid over them.
//!
//! A patch is drawn whole from 1.7 of its sides off and more, where one of
//! its cells is some twenty pixels wide. All that lies between its vertices,
//! gullies and what they lay bare, is in the ground and not in the mesh.
//!
//! For drawing only: it changes no height, and nothing stands on it.

use crate::bake::ROCK_SLOPE;
use crate::math::{cross, dot, length, normalize, scale, smoothstep, sub, V};
use crate::sample::{Terrain, DARK_ROCK, ROCK};
use crate::sphere::{PatchKey, CELLS};

/// Texels along a side.
pub const TEXELS: usize = 128;
/// How many of them, at each end, are the neighbour's: they have its values,
/// so that no seam shows where the picture is blurred.
pub const BORDER: usize = 4;
/// The patch itself.
pub const INNER: usize = TEXELS - 2 * BORDER;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Texel {
    /// How far the ground's normal leans along the patch's x and y
    /// ([`PatchKey::axes`]), −1 to 1. What is left of it is up.
    pub lean: [f32; 2],
    /// The ground's own colour, linear, bare rock on what is steep and all.
    pub colour: [f32; 3],
    /// How much of it is rock of either kind.
    pub rock: f32,
}

impl PatchKey {
    /// Along the patch's x, along its y (as nearly as is square to it), and
    /// up, at its centre.
    pub fn axes(&self) -> [V; 3] {
        let up = self.centre();
        let x = self.along_x();
        let x = normalize(sub(x, scale(up, dot(x, up))));
        // x crossed with y points down (`FACES`).
        [x, cross(x, up), up]
    }
}

impl Terrain {
    /// Whether a patch of this level has ground finer than its triangles to
    /// show that is not in a finer patch's picture already, or that no
    /// coarser one's shows as well.
    pub fn has_relief(&self, level: u8) -> bool {
        level + 2 <= self.planet().max_level
    }

    /// Rows of [`TEXELS`] along the patch's x, one after the other along its
    /// y. A texel is the ground under its middle.
    pub fn relief(&self, key: PatchKey) -> Vec<Texel> {
        const M: usize = TEXELS + 2;
        let planet = self.planet();
        let spacing = self.spacing(key.level) * CELLS as f64 / INNER as f64;
        let [x, y, up] = key.axes();
        let centre = scale(up, planet.radius_m);
        let at = |k: usize| (k as f64 - 1.0 - BORDER as f64 + 0.5) * CELLS as f64 / INNER as f64;
        let mut places = Vec::with_capacity(M * M);
        let mut material = Vec::with_capacity(M * M);
        for j in 0..M {
            for i in 0..M {
                let dir = key.between(at(i), at(j));
                let s = self.sample(dir, spacing);
                places.push(sub(scale(dir, planet.radius_m + s.height_m), centre));
                material.push(s.material);
            }
        }
        let mut out = Vec::with_capacity(TEXELS * TEXELS);
        for j in 1..=TEXELS {
            for i in 1..=TEXELS {
                let k = j * M + i;
                let n = cross(sub(places[k + M], places[k - M]), sub(places[k + 1], places[k - 1]));
                let n = scale(n, 1.0 / length(n).max(1e-9));
                let upright = dot(n, up);
                let m = &material[k];
                let steep = smoothstep(ROCK_SLOPE[0], ROCK_SLOPE[1], upright) as f32;
                let dark = if planet.dark_rock { m[DARK_ROCK] } else { 0.0 };
                let steep = steep * (1.0 - dark);
                out.push(Texel { lean: [dot(n, x) as f32, dot(n, y) as f32], colour: planet.colour(m, upright), rock: (m[ROCK] + dark) * (1.0 - steep) + steep });
            }
        }
        out
    }
}
