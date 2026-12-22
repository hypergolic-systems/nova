//! A patch of the surface as triangles.

use crate::edit;
use crate::math::{add, cross, dot, length, scale, sub, V};
use crate::sample::{Sample, Terrain, MATERIALS};
use crate::sphere::{PatchKey, CELLS};

const N: usize = CELLS + 1;

/// A mesh in body-fixed axes about `centre`, metres. A surface patch has
/// `CELLS + 1` vertices a side, vertex `(i, j)` at `j · (CELLS + 1) + i`, and
/// two triangles a cell; a finest patch leaves out the cells a volume is
/// open to the sky at, so its triangles are not every patch's.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchMesh {
    pub centre: V,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub material: Vec<[f32; MATERIALS]>,
    /// Where each vertex is on the parent's triangles, about the same
    /// centre: a patch drawn there is its parent. Round a volume's opening
    /// it is the vertex itself, so that the hole keeps its edge.
    pub morph: Vec<[f32; 3]>,
    /// Anticlockwise seen from the sky.
    pub triangles: Vec<[u32; 3]>,
    /// The farthest vertex from the centre, m.
    pub bounds_m: f32,
    /// The most the finest ground differs from this at a vertex, m.
    pub error_m: f32,
}

pub(crate) fn single(v: V) -> [f32; 3] {
    v.map(|c| c as f32)
}

impl Terrain {
    pub fn patch(&self, key: PatchKey) -> PatchMesh {
        let r = self.planet().radius_m;
        let spacing = self.spacing(key.level);
        // The finest patches have a hole where a coarser one has a pit.
        let finest = key.level >= self.planet().max_level;
        let holed = finest && self.volumes.iter().any(|v| v.is_under(key));
        let ground = |dir: V| if finest { self.surface(dir, spacing) } else { self.sample(dir, spacing) };
        let place = |dir: V, s: &Sample| scale(dir, r + s.height_m);
        let centre = {
            let c = key.centre();
            place(c, &ground(c))
        };
        // One ring more than the patch, for normals that agree across it.
        const M: usize = N + 2;
        let mut ring: Vec<V> = Vec::with_capacity(M * M);
        let mut material = Vec::with_capacity(N * N);
        let mut open = Vec::with_capacity(if holed { M * M } else { 0 });
        let mut error = 0f64;
        for j in 0..M {
            for i in 0..M {
                let dir = key.direction(i as i64 - 1, j as i64 - 1);
                let s = ground(dir);
                ring.push(sub(place(dir, &s), centre));
                if holed {
                    open.push(self.breaks_surface(dir, s.height_m));
                }
                if (1..=N).contains(&i) && (1..=N).contains(&j) {
                    material.push(s.material);
                    error = error.max(s.omitted_m);
                }
            }
        }
        // An edit too small to show may lie between the vertices.
        for e in self.edits().iter().filter(|e| e.shown(spacing) < 1.0 && edit::reaches(e, key, r)) {
            error = error.max(self.sample(e.dir, spacing).omitted_m);
        }
        for v in self.volumes.iter().filter(|v| !finest && v.is_under(key)) {
            error = error.max(self.sample(v.opening, spacing).omitted_m);
        }
        // Whether the cell up from a vertex of the ring is left out: any of
        // its corners is in a volume's air.
        let hole = |i: usize, j: usize| holed && [0, 1, M, M + 1].iter().any(|k| open[j * M + i + k]);
        let at = |i: usize, j: usize| ring[(j + 1) * M + i + 1];
        let mut positions = Vec::with_capacity(N * N);
        let mut normals = Vec::with_capacity(N * N);
        let mut bounds = 0f64;
        for j in 0..N {
            for i in 0..N {
                let p = at(i, j);
                bounds = bounds.max(length(p));
                positions.push(single(p));
                let k = (j + 1) * M + i + 1;
                // x crossed with y points down (`sphere::FACES`).
                let n = cross(sub(ring[k + M], ring[k - M]), sub(ring[k + 1], ring[k - 1]));
                let l = length(n);
                let n = if l > 0.0 { scale(n, 1.0 / l) } else { key.centre() };
                debug_assert!(dot(n, add(p, centre)) > 0.0);
                normals.push(single(n));
            }
        }
        let mut triangles = Vec::with_capacity(CELLS * CELLS * 2);
        for j in 0..CELLS as u32 {
            for i in 0..CELLS as u32 {
                if hole(i as usize + 1, j as usize + 1) {
                    continue;
                }
                let v = j * N as u32 + i;
                let up = v + N as u32;
                triangles.push([v, up, v + 1]);
                triangles.push([v + 1, up, up + 1]);
            }
        }
        let mut morph = self.morph(key, centre, &positions);
        if holed {
            for j in 0..N {
                for i in 0..N {
                    if hole(i, j) || hole(i + 1, j) || hole(i, j + 1) || hole(i + 1, j + 1) {
                        morph[j * N + i] = positions[j * N + i];
                    }
                }
            }
        }
        PatchMesh { centre, morph, positions, normals, material, triangles, bounds_m: bounds as f32, error_m: error as f32 }
    }

    fn morph(&self, key: PatchKey, centre: V, positions: &[[f32; 3]]) -> Vec<[f32; 3]> {
        if key.level == 0 {
            return positions.to_vec();
        }
        let r = self.planet().radius_m;
        let spacing = self.spacing(key.level - 1);
        // The parent's vertices are this patch's even ones.
        const H: usize = CELLS / 2 + 1;
        let mut coarse = Vec::with_capacity(H * H);
        for j in 0..H {
            for i in 0..H {
                let dir = key.direction(2 * i as i64, 2 * j as i64);
                coarse.push(sub(scale(dir, r + self.sample(dir, spacing).height_m), centre));
            }
        }
        let at = |i: usize, j: usize| coarse[j * H + i];
        let mid = |a: V, b: V| scale(add(a, b), 0.5);
        let mut out = Vec::with_capacity(N * N);
        for j in 0..N {
            for i in 0..N {
                let (x, y) = (i / 2, j / 2);
                out.push(single(match (i % 2, j % 2) {
                    (0, 0) => at(x, y),
                    (1, 0) => mid(at(x, y), at(x + 1, y)),
                    (0, _) => mid(at(x, y), at(x, y + 1)),
                    // On the diagonal the parent's cell is cut along.
                    _ => mid(at(x + 1, y), at(x, y + 1)),
                }));
            }
        }
        out
    }
}
