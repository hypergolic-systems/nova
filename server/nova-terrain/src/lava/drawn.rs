//! The lava as it is drawn: figures for the vertices of a patch's own mesh.
//!
//! The molten surface has no mesh of its own. The ground is already level
//! with it, so whoever draws it draws the patch's triangles again: at any
//! level of detail the two are the same surface, and change level together.

use crate::math::V;
use crate::sample::Terrain;
use crate::sphere::{PatchKey, CELLS};

/// What flows at a vertex. See [`super::Molten`]; the same but in single
/// precision, and with what the parent patch has at the same place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LavaVertex {
    /// Which way it flows, along the ground; nothing where there is no lava
    /// near.
    pub flow: [f32; 3],
    pub speed_m_s: f32,
    pub along_m: f32,
    pub travel_s: f32,
    pub across_m: f32,
    /// Lava is where this, between the vertices, is above 0.
    pub edge_m: f32,
    pub share: f32,
    pub crust: f32,
    /// The last two but one as they are on the parent patch's triangles, for
    /// where the ground takes its parent's shape.
    pub parents_edge_m: f32,
    pub parents_share: f32,
}

/// How far an edit may move the ground and leave the lava on it, m.
pub const MOVED_M: f64 = 0.5;

impl LavaVertex {
    /// Whether there is lava at the vertex, in its patch's shape or its
    /// parent's.
    pub fn is_lava(&self) -> bool {
        self.edge_m > 0.0 || self.parents_edge_m > 0.0
    }
}

impl Terrain {
    /// The lava at a place, as [`super::Lava::at`], but none where an edit has
    /// moved the ground by over [`MOVED_M`]: dug away or buried. What is
    /// farther down flows on as if nothing had been done.
    pub fn lava_at(&self, dir: V, spacing_m: f64) -> Option<super::Molten> {
        let mut m = self.lava()?.at(dir, spacing_m)?;
        // Steep, so that it ends near where the ground is so far off.
        m.edge_m = m.edge_m.min(8.0 * (MOVED_M - self.moved_m(dir, m.surface_m, spacing_m)));
        Some(m)
    }
    /// What flows over a patch and lights it, for each vertex of its mesh in
    /// turn: `None` where there is none within [`super::LIT_M`].
    pub fn patch_lava(&self, key: PatchKey) -> Option<Vec<LavaVertex>> {
        const N: usize = CELLS + 1;
        const H: usize = CELLS / 2 + 1;
        let lava = self.lava()?;
        let r = self.planet().radius_m;
        let spacing = self.spacing(key.level);
        if key.distance(lava.centre(), 1) * r > lava.reach_m() + 2.0 * spacing {
            return None;
        }
        // Every second vertex is the parent's too.
        let above = self.spacing(key.level.saturating_sub(1));
        let of = |m: &super::Molten| (m.edge_m as f32, m.share as f32);
        // Farther from the lava than a triangle of the patch is wide.
        let none = |spacing: f64| (-super::around(spacing) as f32, 0.0f32);
        let parents: Vec<(f32, f32)> = (0..H * H).map(|k| self.lava_at(key.direction(2 * (k % H) as i64, 2 * (k / H) as i64), above).as_ref().map_or(none(above), of)).collect();
        let mut out = Vec::with_capacity(N * N);
        for j in 0..N {
            for i in 0..N {
                let dir: V = key.direction(i as i64, j as i64);
                let own = self.lava_at(dir, spacing);
                let (edge_m, share) = own.as_ref().map_or(none(spacing), of);
                let (parents_edge_m, parents_share) = if key.level == 0 {
                    (edge_m, share)
                } else {
                    // Halfway along the parent's own edges, as `Terrain::morph`.
                    let (x, y) = (i / 2, j / 2);
                    let (a, b) = match (i % 2, j % 2) {
                        (0, 0) => ((x, y), (x, y)),
                        (1, 0) => ((x, y), (x + 1, y)),
                        (0, _) => ((x, y), (x, y + 1)),
                        _ => ((x + 1, y), (x, y + 1)),
                    };
                    let (a, b) = (parents[a.1 * H + a.0], parents[b.1 * H + b.0]);
                    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
                };
                // The rest where only the parent is wide enough to have any.
                let m = own.or_else(|| if parents_share > 0.0 { self.lava_at(dir, above) } else { None });
                out.push(m.map_or(LavaVertex { edge_m, share, parents_edge_m, parents_share, ..Default::default() }, |m| LavaVertex {
                    flow: m.flow.map(|c| c as f32),
                    speed_m_s: m.speed_m_s as f32,
                    along_m: m.along_m as f32,
                    travel_s: m.travel_s as f32,
                    across_m: m.across_m as f32,
                    edge_m,
                    share,
                    crust: m.crust as f32,
                    parents_edge_m,
                    parents_share,
                }));
            }
        }
        // Ground beside it is lit by it.
        let lit = |v: &LavaVertex| v.is_lava() || f64::from(v.edge_m.max(v.parents_edge_m)) > -super::LIT_M;
        out.iter().any(lit).then_some(out)
    }
}
