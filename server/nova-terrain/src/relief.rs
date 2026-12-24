//! A patch's ground finer than its triangles: a picture of its slopes and of
//! what it is made of, to be laid over them.
//!
//! A patch is drawn whole from 1.7 of its sides off and more, where one of
//! its cells is some twenty pixels wide. All that lies between its vertices,
//! gullies and what they lay bare, is in the ground and not in the mesh.
//!
//! For drawing only: it changes no height, and nothing stands on it.

use crate::math::{cross, dot, length, normalize, scale, smoothstep, sub, Detail, V};
use crate::sample::{Terrain, DARK_ROCK, ROCK};
use crate::sphere::{PatchKey, CELLS};

/// Texels along a side.
pub const TEXELS: usize = 128;
/// How many of them, at each end, are the neighbour's: they have its values,
/// so that no seam shows where the picture is blurred.
pub const BORDER: usize = 4;
/// The patch itself.
pub const INNER: usize = TEXELS - 2 * BORDER;

/// The cosines of the slopes a relief has bare rock from and nothing else
/// from: about the middle of `ROCK_SLOPE`'s, which are wide apart since what
/// is drawn by them alone has one slope for some twenty pixels.
const BARE: [f64; 2] = [0.80, 0.74];

/// The farthest apart that what is as wide as a hill is worked out at every
/// fourth place, m.
const WIDE_M: f64 = 170.0;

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

/// Places over a patch, `side` rows of `side`.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub key: PatchKey,
    /// Where the first is and how far apart they are, in the patch's cells.
    pub from: f64,
    pub step: f64,
    pub side: usize,
    /// How finely the ground is looked at, m.
    pub spacing_m: f64,
    /// What is as wide as a hill is worked out at every how many.
    pub every: usize,
}
impl Grid {
    pub fn direction(&self, i: f64, j: f64) -> V {
        self.key.between(self.from + i * self.step, self.from + j * self.step)
    }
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
    /// Whether patches of this level have a relief. The finest two have not:
    /// that of the patch two levels up shows all there is.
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
        let step = CELLS as f64 / INNER as f64;
        // The narrowest of what is filled in between is some hundreds of
        // metres wide.
        let every = if 4.0 * spacing < WIDE_M { 4 } else { 2 };
        let grid = Grid { key, from: (-0.5 - BORDER as f64) * step, step, side: M, spacing_m: spacing.max(self.spacing(planet.max_level)), every };
        let mut places = Vec::with_capacity(M * M);
        let mut material = Vec::with_capacity(M * M);
        for (k, (made, omitted_m)) in (planet.surfaces)(planet, &grid).into_iter().enumerate() {
            let dir = grid.direction((k % M) as f64, (k / M) as f64);
            let mut detail = Detail::new(grid.spacing_m);
            detail.omitted_m = omitted_m;
            let mut s = self.pit(dir, spacing, self.finish(dir, made, detail).0);
            if self.mouth(dir, spacing).is_some_and(|rock| rock < 0.0) {
                s.material = std::array::from_fn(|m| if m == ROCK { 1.0 } else { 0.0 });
            }
            places.push(sub(scale(dir, planet.radius_m + s.height_m), centre));
            material.push(s.material);
        }
        let mut out = Vec::with_capacity(TEXELS * TEXELS);
        for j in 1..=TEXELS {
            for i in 1..=TEXELS {
                let k = j * M + i;
                let n = cross(sub(places[k + M], places[k - M]), sub(places[k + 1], places[k - 1]));
                let n = scale(n, 1.0 / length(n).max(1e-9));
                let upright = dot(n, up);
                let m = &material[k];
                let steep = smoothstep(BARE[0], BARE[1], upright);
                let dark = if planet.dark_rock { m[DARK_ROCK] } else { 0.0 };
                let bare = steep as f32 * (1.0 - dark);
                // Rock is as dark as it is steep, but lit as if in shadow.
                let n = self.shaded(n, grid.direction(i as f64, j as f64), spacing);
                out.push(Texel { lean: [dot(n, x) as f32, dot(n, y) as f32], colour: planet.colour_by(m, upright, steep), rock: (m[ROCK] + dark) * (1.0 - bare) + bare });
            }
        }
        out
    }
}
