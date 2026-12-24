//! A patch of the surface as triangles.

use crate::math::{add, cross, dot, length, normalize, scale, sub, V};
use crate::math::Detail;
use crate::sample::{Sample, Terrain, MATERIALS, ROCK};
use crate::volume::{corner_kept, Rim, Volume};
use crate::sphere::{PatchKey, CELLS};

const N: usize = CELLS + 1;

/// A mesh in body-fixed axes about `centre`, metres. A surface patch has
/// `CELLS + 1` vertices a side, vertex `(i, j)` at `j · (CELLS + 1) + i`, and
/// two triangles a cell; a finest patch leaves out the cells a volume is
/// open to the sky at, so its triangles are not every patch's, and the
/// vertices round such a hole are off the lattice by up to half a cell.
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
    /// The parent's normal there, between its vertices as a renderer has it
    /// (so not of length one).
    pub morph_normals: Vec<[f32; 3]>,
    /// Of each vertex of a volume with hot rock, how hot it is and how much
    /// of the light of what is hot comes to it, 0 to 1. Else empty.
    pub glow: Vec<[f32; 2]>,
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
        let ground = |dir: V| {
            let (s, recipe) = self.surface_and_recipe(dir, spacing);
            let mut s = if finest { s } else { self.pit(dir, spacing, s) };
            if !finest && self.mouth(dir, spacing).is_some_and(|rock| rock < 0.0) {
                s.material = std::array::from_fn(|m| if m == ROCK { 1.0 } else { 0.0 });
            }
            (s, recipe)
        };
        let place = |dir: V, s: &Sample| scale(dir, r + s.height_m);
        let centre = {
            let c = key.centre();
            place(c, &ground(c).0)
        };
        // One ring more than the patch, for normals that agree across it.
        const M: usize = N + 2;
        let mut ring: Vec<V> = Vec::with_capacity(M * M);
        let mut material = Vec::with_capacity(N * N);
        // Whole, not about the centre: the volume decides by the same bits.
        let mut places = Vec::with_capacity(if holed { N * N } else { 0 });
        let mut rock = Vec::with_capacity(if holed { M * M } else { 0 });
        let (mut error, mut recipe) = (0f64, 0f64);
        for j in 0..M {
            for i in 0..M {
                let dir = key.direction(i as i64 - 1, j as i64 - 1);
                let (s, left) = ground(dir);
                recipe = recipe.max(left);
                ring.push(sub(place(dir, &s), centre));
                if holed && (1..=N).contains(&i) && (1..=N).contains(&j) {
                    places.push(place(dir, &s));
                }
                if holed {
                    rock.push(self.surface_rock(dir, s.height_m));
                }
                if (1..=N).contains(&i) && (1..=N).contains(&j) {
                    material.push(s.material);
                    error = error.max(s.omitted_m);
                }
            }
        }
        // An edit too small to show may lie between the vertices.
        if !self.edits().is_empty() {
            let heights = ring.iter().map(|p| length(add(*p, centre)) - r);
            let (low, high) = heights.fold((f64::MAX, f64::MIN), |(a, b), h| (a.min(h), b.max(h)));
            let left_out = self.edits.left_out(key, spacing, r, [low - recipe, high + recipe]);
            if left_out > 0.0 {
                error = error.max(recipe + left_out);
            }
        }
        // Nor need a vertex be on a flow of lava that crosses the patch.
        let left_out = self.lava().map_or(0.0, |l| l.left_out(key, spacing));
        if left_out > 0.0 {
            error = error.max(recipe + left_out);
        }
        for v in self.volumes.iter().filter(|v| !finest && v.is_under(key)) {
            error = error.max(self.sample(v.opening, spacing).omitted_m);
        }
        let at = |i: usize, j: usize| ring[(j + 1) * M + i + 1];
        let mut positions = Vec::with_capacity(N * N);
        let mut normals = Vec::with_capacity(N * N);
        let mut open = vec![false; if holed { N * N } else { 0 }];
        let mut bounds = 0f64;
        for j in 0..N {
            for i in 0..N {
                let mut p = at(i, j);
                if holed {
                    let beside = |a: i64, b: i64| (key.direction(i as i64 + a, j as i64 + b), rock[(j as i64 + 1 + b) as usize * M + (i as i64 + 1 + a) as usize]);
                    let rim = self.rim(beside);
                    open[j * N + i] = matches!(rim, Rim::Open);
                    if let Rim::Edge(q) = rim {
                        p = sub(q, centre);
                        places[j * N + i] = q;
                    }
                }
                bounds = bounds.max(length(p));
                positions.push(single(p));
                let k = (j + 1) * M + i + 1;
                // x crossed with y points down (`sphere::FACES`).
                let n = cross(sub(ring[k + M], ring[k - M]), sub(ring[k + 1], ring[k - 1]));
                let l = length(n);
                let n = if l > 0.0 { scale(n, 1.0 / l) } else { key.centre() };
                let n = if finest { n } else { self.shaded(n, key.direction(i as i64, j as i64), spacing) };
                debug_assert!(dot(n, add(p, centre)) > 0.0);
                normals.push(single(n));
            }
        }
        let mut triangles = Vec::with_capacity(CELLS * CELLS * 2);
        for j in 0..CELLS as u32 {
            for i in 0..CELLS as u32 {
                let v = j * N as u32 + i;
                let up = v + N as u32;
                let four = [v, v + 1, up, up + 1];
                if holed && four.iter().any(|c| open[*c as usize]) {
                    if let Some(kept) = corner_kept(four.map(|c| places[c as usize]), four.map(|c| open[c as usize])) {
                        triangles.push(kept.map(|c| four[c]));
                    }
                    continue;
                }
                triangles.push([v, up, v + 1]);
                triangles.push([v + 1, up, up + 1]);
            }
        }
        let (mut morph, mut morph_normals) = self.morph(key, centre, &positions, &normals);
        if holed {
            for j in 0..N {
                for i in 0..N {
                    // Any vertex of the hole's edge has air within a cell.
                    if (0..9).any(|k| rock[(j + k / 3) * M + i + k % 3] < 0.0) {
                        morph[j * N + i] = positions[j * N + i];
                        morph_normals[j * N + i] = normals[j * N + i];
                    }
                }
            }
        }
        PatchMesh { centre, glow: Vec::new(), morph, morph_normals, positions, normals, material, triangles, bounds_m: bounds as f32, error_m: error as f32 }
    }

    /// How far below each vertex of a patch's four sides (`y` along x = 0 and
    /// x = 1, then `x` along y = 0 and y = 1) a skirt has to hang, so that no
    /// opening shows to what may be drawn beside it: a patch at most two
    /// levels coarser or finer, and any of them in its own shape, its
    /// parent's, or between.
    pub fn drops(&self, key: PatchKey, mesh: &PatchMesh) -> [[f32; CELLS + 1]; 4] {
        let up = key.centre();
        let r = self.planet().radius_m;
        let spacing = self.spacing(key.level);
        let height = |p: V| dot(p, up);
        let ground = |dir: V, level: u8| {
            let s = self.sample(dir, self.spacing(level));
            (height(sub(scale(dir, r + s.height_m), mesh.centre)), s.omitted_m)
        };
        std::array::from_fn(|side| {
            let across = if side % 2 == 0 { 0 } else { CELLS };
            let (at, beside) = if side < 2 { (key.y, key.x) } else { (key.x, key.y) };
            let place = |k: &PatchKey, along: i64, cells: i64| if side < 2 { k.direction(across as i64 * cells, along) } else { k.direction(along, across as i64 * cells) };
            let vertex = |k: usize| if side < 2 { k * N + across } else { across * N + k };
            let own: [f64; N] = std::array::from_fn(|k| height(mesh.positions[vertex(k)].map(|c| c as f64)));
            let parents: [f64; N] = std::array::from_fn(|k| height(mesh.morph[vertex(k)].map(|c| c as f64)));
            let top: [f64; N] = std::array::from_fn(|k| own[k].max(parents[k]));
            let mut low: [f64; N] = std::array::from_fn(|k| own[k].min(parents[k]));
            // A coarser patch is over a side only where that is its own
            // side too; it has its shape or its parent's.
            let borders = |by: u8| key.level >= by && (beside + (side % 2) as u32) % (1 << by) == 0;
            for by in 2..=3u8.min(key.level) {
                if !(borders(by) && by == 2 || borders(by - 1)) {
                    continue;
                }
                let cells = 1usize << by;
                let along = (at as usize % cells) * CELLS;
                // Straight between its vertices, which are ours but for
                // some beyond our corners.
                let mut last = (usize::MAX, 0.0);
                let mut its = |fine: usize| {
                    if last.0 != fine {
                        last = (fine, ground(place(&key, fine as i64 - along as i64, 1), key.level - by).0);
                    }
                    last.1
                };
                let mut k = 0;
                while k < N {
                    let from = (along + k) / cells * cells;
                    let (a, b) = (its(from), if from + cells <= along + CELLS || (along + k) % cells != 0 { its(from + cells) } else { 0.0 });
                    while k < N && along + k < from + cells {
                        let part = (along + k - from) as f64 / cells as f64;
                        low[k] = low[k].min(if part > 0.0 { a * (1.0 - part) + b * part } else { a });
                        k += 1;
                    }
                }
            }
            // What a finer patch adds is what this one leaves out, about.
            let mut left_out = mesh.error_m as f64;
            let mut hang: [f64; N] = std::array::from_fn(|k| top[k] - low[k]);
            if key.level < self.planet().max_level {
                let finer = PatchKey { face: key.face, level: key.level + 1, x: key.x * 2, y: key.y * 2 };
                for k in 0..CELLS {
                    let (its, omitted) = ground(place(&finer, 2 * k as i64 + 1, 2), finer.level);
                    left_out = left_out.max(omitted);
                    let under = (top[k] + top[k + 1]) * 0.5 - its;
                    hang[k] = hang[k].max(under);
                    hang[k + 1] = hang[k + 1].max(under);
                }
            }
            let mut hang = hang.map(|d| (spacing + 3.0 * left_out).max(d + 0.25 * spacing));
            // In a cave under it a skirt would be seen: it ends in the roof.
            // (A patch coarser than these is not drawn over one that is near;
            // and beside a shallow one no skirt is long enough.)
            if key.level + 1 >= self.planet().max_level && self.volumes_under(key).iter().any(|i| self.volumes()[*i].is_deep()) {
                for (k, hang) in hang.iter_mut().enumerate() {
                    let p = add(mesh.centre, mesh.positions[vertex(k)].map(|c| c as f64));
                    let roof = self.roof_m(normalize(p), length(p) - r, *hang);
                    if *hang > roof + 1.0 {
                        *hang = roof.max(spacing);
                    }
                }
            }
            hang.map(|d| d as f32)
        })
    }

    /// Where a coarse patch shows a deep volume's opening as a pit, or a
    /// normal is made across the pit's edge: about how far inside rock the
    /// ground is, below zero in the opening.
    pub(crate) fn mouth(&self, dir: V, spacing: f64) -> Option<f64> {
        let shown = Detail::new(spacing);
        let at = |v: &&Volume| v.is_deep() && v.near(scale(dir, self.planet().radius_m)) && shown.shown(v.opening_m) > 0.0;
        let v = self.volumes().iter().find(at)?;
        let rock = v.rock(scale(dir, self.planet().radius_m + self.surface(dir, 0.0).height_m));
        // It is no more than twice the distance to the edge.
        (rock < 2.0 * spacing).then_some(rock)
    }
    /// A normal for light. The ground takes no shadow, so a pit's wall would
    /// stand in the full light of a low Sun where the cave it stands for is
    /// dark: it leans a quarter as much, about what KSP's shadows let through.
    pub(crate) fn shaded(&self, n: V, dir: V, spacing: f64) -> V {
        if self.mouth(dir, spacing).is_none() {
            return n;
        }
        let lean = sub(n, scale(dir, dot(n, dir)));
        normalize(add(dir, scale(lean, 0.25)))
    }

    fn morph(&self, key: PatchKey, centre: V, positions: &[[f32; 3]], normals: &[[f32; 3]]) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
        if key.level == 0 {
            return (positions.to_vec(), normals.to_vec());
        }
        let r = self.planet().radius_m;
        let spacing = self.spacing(key.level - 1);
        // The parent's vertices are this patch's even ones; one ring more,
        // for its normals.
        const H: usize = CELLS / 2 + 3;
        let mut coarse = Vec::with_capacity(H * H);
        for j in 0..H as i64 {
            for i in 0..H as i64 {
                let dir = key.direction(2 * i - 2, 2 * j - 2);
                coarse.push(sub(scale(dir, r + self.sample(dir, spacing).height_m), centre));
            }
        }
        let at = |i: usize, j: usize| coarse[(j + 1) * H + i + 1];
        let normal = |i: usize, j: usize| {
            let k = (j + 1) * H + i + 1;
            // As the parent's own are made.
            let n = cross(sub(coarse[k + H], coarse[k - H]), sub(coarse[k + 1], coarse[k - 1]));
            let l = length(n);
            let n = if l > 0.0 { scale(n, 1.0 / l) } else { key.centre() };
            self.shaded(n, key.direction(2 * i as i64, 2 * j as i64), spacing)
        };
        let mid = |a: V, b: V| scale(add(a, b), 0.5);
        let (mut places, mut leans) = (Vec::with_capacity(N * N), Vec::with_capacity(N * N));
        for j in 0..N {
            for i in 0..N {
                let (x, y) = (i / 2, j / 2);
                // Between two of the parent's vertices, on the diagonal its
                // cell is cut along where both are odd.
                let (a, b) = match (i % 2, j % 2) {
                    (0, 0) => ((x, y), (x, y)),
                    (1, 0) => ((x, y), (x + 1, y)),
                    (0, _) => ((x, y), (x, y + 1)),
                    _ => ((x + 1, y), (x, y + 1)),
                };
                places.push(single(mid(at(a.0, a.1), at(b.0, b.1))));
                leans.push(single(mid(normal(a.0, a.1), normal(b.0, b.1))));
            }
        }
        (places, leans)
    }
}
