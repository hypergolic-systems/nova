//! A vessel's shape as voxels (design Decision 3; AERO-2).
//!
//! Every part's convex pieces, placed at its rest pose in the vessel frame,
//! are scanned into one grid of cubic cells aligned with the vessel frame.
//! A cell's fill is the volume fraction the pieces take of it; its owner is
//! the part with the largest share. Cells the outside air reaches (a flood
//! from the padding over cells less than half full) are *exterior*: a face
//! between a solid cell and an exterior one is exposed to the flow, and a
//! cavity enclosed by the shape counts as solid, so a part inside a fairing
//! presents nothing and changes no cross-section.

use crate::geometry::{PartShape, Pose, V3};

/// One part as the voxeliser sees it.
#[derive(Clone, Copy, Debug)]
pub struct VoxelPart<'a> {
    /// The part's index, the owner number its cells carry.
    pub index: usize,
    /// Its rest pose in the vessel frame.
    pub pose: Pose,
    pub shape: &'a PartShape,
}

/// The voxels of a vessel. Cell `(i, j, k)` is `[origin + (i, j, k)·cell_m,
/// origin + (i + 1, j + 1, k + 1)·cell_m)`, at index
/// `i + dims[0]·(j + dims[1]·k)`. The outermost layer is padding, empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub cell_m: f64,
    pub origin: V3,
    pub dims: [usize; 3],
    /// The volume fraction of each cell inside some piece, in `[0, 1]`.
    pub fill: Vec<f32>,
    /// The part with the largest fill in each cell, `u32::MAX` for none.
    pub owner: Vec<u32>,
    /// Whether the outside air reaches the cell.
    pub exterior: Vec<bool>,
}

/// The lines per cell along each of the two axes across the scan.
const LATTICE: usize = 4;
/// The fill at and above which a cell is solid.
const SOLID: f32 = 0.5;

impl Grid {
    pub fn len(&self) -> usize {
        self.fill.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fill.is_empty()
    }

    /// The index of cell `(i, j, k)`.
    pub fn index(&self, i: usize, j: usize, k: usize) -> usize {
        i + self.dims[0] * (j + self.dims[1] * k)
    }

    /// The cell's share of the cross-section: its fill if the outside air
    /// reaches it or it is solid, 1 for an enclosed cell that is not (a
    /// cavity inside the shape is part of it).
    pub fn solid(&self, cell: usize) -> f64 {
        let fill = self.fill[cell];
        if self.exterior[cell] || fill >= SOLID {
            fill as f64
        } else {
            1.0
        }
    }

    /// The cell next to `cell` across `face` (+x, −x, +y, −y, +z, −z), or
    /// `None` outside the grid.
    fn neighbour(&self, cell: usize, face: usize) -> Option<usize> {
        let [nx, ny, nz] = self.dims;
        let i = cell % nx;
        let j = (cell / nx) % ny;
        let k = cell / (nx * ny);
        let (axis, up) = (face / 2, face.is_multiple_of(2));
        let (c, n, stride) = match axis {
            0 => (i, nx, 1),
            1 => (j, ny, nx),
            _ => (k, nz, nx * ny),
        };
        if up {
            (c + 1 < n).then(|| cell + stride)
        } else {
            (c > 0).then(|| cell - stride)
        }
    }

    /// The fill of cell `(i, j, k)` offset by `d`, 0 outside the grid.
    fn fill_at(&self, at: [usize; 3], d: [isize; 3]) -> f64 {
        let mut c = [0usize; 3];
        for a in 0..3 {
            let v = at[a] as isize + d[a];
            if v < 0 || v as usize >= self.dims[a] {
                return 0.0;
            }
            c[a] = v as usize;
        }
        self.fill[self.index(c[0], c[1], c[2])] as f64
    }
}

/// Voxelise `parts` on a budget of `budget` cells, padding included
/// (Decision 3: 250,000 for a vessel with a command part, 20,000 otherwise
/// and for a part alone).
///
/// The cell edge starts at `cbrt(bounding-box volume / budget)` and grows by
/// 1 % at a time while the padded grid would exceed the budget. Each piece
/// is scanned along the grid axis in which it is thinnest, on a 4×4 lattice
/// of lines per cell, exact along each line. A part with no pieces is left
/// out; with none at all the grid is one exterior cell.
pub fn voxelise(parts: &[VoxelPart], budget: u32) -> Grid {
    // Every piece in the vessel frame, with its part and bounds.
    let mut pieces = Vec::new();
    for part in parts {
        for piece in &part.shape.pieces {
            let placed = piece.transformed(&part.pose);
            let (lo, hi) = placed.bounds();
            if lo.iter().chain(&hi).all(|c| c.is_finite()) {
                pieces.push((part.index, placed, lo, hi));
            }
        }
    }
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for (_, _, plo, phi) in &pieces {
        for a in 0..3 {
            lo[a] = lo[a].min(plo[a]);
            hi[a] = hi[a].max(phi[a]);
        }
    }
    if pieces.is_empty() {
        return Grid {
            cell_m: 1.0,
            origin: [0.0; 3],
            dims: [1, 1, 1],
            fill: vec![0.0],
            owner: vec![u32::MAX],
            exterior: vec![true],
        };
    }

    let extent = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let budget = budget.max(27) as f64;
    let dims_for = |cell: f64| -> [usize; 3] {
        let mut d = [0usize; 3];
        for a in 0..3 {
            d[a] = ((extent[a] / cell).ceil() as usize).max(1) + 2;
        }
        d
    };
    let count = |d: [usize; 3]| d[0] as f64 * d[1] as f64 * d[2] as f64;
    let mut cell = (extent[0] * extent[1] * extent[2] / budget).cbrt();
    if !(cell > 0.0 && cell.is_finite()) {
        cell = extent[0].max(extent[1]).max(extent[2]).max(1e-3);
    }
    while count(dims_for(cell)) > budget {
        cell *= 1.01;
    }
    let dims = dims_for(cell);
    let origin = [lo[0] - cell, lo[1] - cell, lo[2] - cell];
    let total = dims[0] * dims[1] * dims[2];
    let stride = [1, dims[0], dims[0] * dims[1]];

    let mut fill = vec![0.0f64; total];
    let mut best = vec![0.0f64; total];
    let mut owner = vec![u32::MAX; total];
    // One part's fill at a time, and the cells it touched.
    let mut part_fill = vec![0.0f64; total];
    let mut touched: Vec<usize> = Vec::new();

    // Pieces grouped by part, in the order the parts were given.
    let mut start = 0;
    while start < pieces.len() {
        let index = pieces[start].0;
        let mut end = start;
        while end < pieces.len() && pieces[end].0 == index {
            let (_, piece, plo, phi) = &pieces[end];
            scan(
                piece,
                *plo,
                *phi,
                origin,
                cell,
                dims,
                stride,
                &mut part_fill,
                &mut touched,
            );
            end += 1;
        }
        touched.sort_unstable();
        touched.dedup();
        for &c in &touched {
            let f = part_fill[c].min(1.0);
            part_fill[c] = 0.0;
            if f <= 0.0 {
                continue;
            }
            fill[c] += f;
            let o = owner[c];
            if f > best[c] || (f == best[c] && (index as u32) < o) {
                best[c] = f;
                owner[c] = index as u32;
            }
        }
        touched.clear();
        start = end;
    }

    let fill: Vec<f32> = fill.iter().map(|f| f.min(1.0) as f32).collect();
    let mut grid = Grid {
        cell_m: cell,
        origin,
        dims,
        fill,
        owner,
        exterior: vec![false; total],
    };
    flood_exterior(&mut grid);
    grid
}

/// Adds one piece's volume fractions to `fill`, recording the cells touched.
#[allow(clippy::too_many_arguments)]
fn scan(
    piece: &crate::geometry::Piece,
    lo: V3,
    hi: V3,
    origin: V3,
    cell: f64,
    dims: [usize; 3],
    stride: [usize; 3],
    fill: &mut [f64],
    touched: &mut Vec<usize>,
) {
    // Along the axis in which the piece is thinnest (the lowest on a tie).
    let mut w = 0;
    for a in 1..3 {
        if hi[a] - lo[a] < hi[w] - lo[w] {
            w = a;
        }
    }
    let (u, v) = ((w + 1) % 3, (w + 2) % 3);
    let range = |a: usize| -> (usize, usize) {
        let to_cell = |x: f64| ((x - origin[a]) / cell).floor().max(0.0) as usize;
        let last = dims[a] - 1;
        (to_cell(lo[a]).min(last), to_cell(hi[a]).min(last))
    };
    let (u0, u1) = range(u);
    let (v0, v1) = range(v);
    let weight = 1.0 / (LATTICE * LATTICE) as f64;
    let last_w = dims[w] - 1;
    for iu in u0..=u1 {
        for su in 0..LATTICE {
            let cu = origin[u] + (iu as f64 + (su as f64 + 0.5) / LATTICE as f64) * cell;
            for iv in v0..=v1 {
                for sv in 0..LATTICE {
                    let cv = origin[v] + (iv as f64 + (sv as f64 + 0.5) / LATTICE as f64) * cell;
                    let mut o = [0.0; 3];
                    o[u] = cu;
                    o[v] = cv;
                    let Some((t0, t1)) = piece.line_interval(o, w) else {
                        continue;
                    };
                    // In cell units along w, clipped to the grid.
                    let s0 = ((t0 - origin[w]) / cell).max(0.0);
                    let s1 = ((t1 - origin[w]) / cell).min(dims[w] as f64);
                    if s1.partial_cmp(&s0) != Some(std::cmp::Ordering::Greater) {
                        continue;
                    }
                    let k0 = (s0.floor() as usize).min(last_w);
                    let k1 = (s1.floor() as usize).min(last_w);
                    let base = iu * stride[u] + iv * stride[v];
                    for k in k0..=k1 {
                        // A cell the line crosses whole takes exactly its
                        // share, so a cell inside a piece fills to exactly 1.
                        let share = if k > k0 && k < k1 {
                            1.0
                        } else {
                            let a = s0.max(k as f64);
                            let b = s1.min(k as f64 + 1.0);
                            (b - a).max(0.0)
                        };
                        if share > 0.0 {
                            let c = base + k * stride[w];
                            if fill[c] == 0.0 {
                                touched.push(c);
                            }
                            fill[c] += share * weight;
                        }
                    }
                }
            }
        }
    }
}

/// Marks the cells the outside air reaches: a 6-connected flood from every
/// boundary cell over cells less than half full.
fn flood_exterior(grid: &mut Grid) {
    let [nx, ny, nz] = grid.dims;
    let mut stack = Vec::new();
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let boundary =
                    i == 0 || j == 0 || k == 0 || i + 1 == nx || j + 1 == ny || k + 1 == nz;
                let c = grid.index(i, j, k);
                if boundary && grid.fill[c] < SOLID {
                    grid.exterior[c] = true;
                    stack.push(c);
                }
            }
        }
    }
    while let Some(c) = stack.pop() {
        for face in 0..6 {
            if let Some(n) = grid.neighbour(c, face) {
                if !grid.exterior[n] && grid.fill[n] < SOLID {
                    grid.exterior[n] = true;
                    stack.push(n);
                }
            }
        }
    }
}

/// What of a part the flow touches.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exposure {
    /// Exposed face area by the direction the face looks, in vessel axes:
    /// +x, −x, +y, −y, +z, −z.
    pub faces_m2: [f64; 6],
    /// The true area of the exposed surface.
    pub wetted_m2: f64,
}

/// Each part's exposure, for part indices `0..parts` (AERO-2). A face is
/// exposed where a solid cell (fill ≥ 0.5) meets an exterior cell, or the
/// edge of the grid; it counts to the solid cell's owner. A surface cell's
/// exposed faces count `|n|₁` per unit of true area (`n` its unit normal,
/// from the central-difference gradient of fill over its 3×3×3
/// neighbourhood), so its wetted area is its exposed face area over `|n|₁`.
pub fn exposure(grid: &Grid, parts: usize) -> Vec<Exposure> {
    let mut out = vec![Exposure::default(); parts];
    let face_m2 = grid.cell_m * grid.cell_m;
    let [nx, ny, nz] = grid.dims;
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let c = grid.index(i, j, k);
                if grid.fill[c] < SOLID {
                    continue;
                }
                let owner = grid.owner[c] as usize;
                if owner >= parts {
                    continue;
                }
                let mut faces = 0usize;
                for face in 0..6 {
                    let open = grid.neighbour(c, face).is_none_or(|n| grid.exterior[n]);
                    if open {
                        out[owner].faces_m2[face] += face_m2;
                        faces += 1;
                    }
                }
                if faces == 0 {
                    continue;
                }
                let mut g = [0.0f64; 3];
                for a in 0..3 {
                    let (b, d) = ((a + 1) % 3, (a + 2) % 3);
                    for db in -1..=1isize {
                        for dd in -1..=1isize {
                            let mut up = [0isize; 3];
                            up[a] = 1;
                            up[b] = db;
                            up[d] = dd;
                            let mut down = up;
                            down[a] = -1;
                            let weight = ((2 - db.abs()) * (2 - dd.abs())) as f64;
                            g[a] += weight
                                * (grid.fill_at([i, j, k], up) - grid.fill_at([i, j, k], down));
                        }
                    }
                }
                let l2 = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
                let l1 = g[0].abs() + g[1].abs() + g[2].abs();
                let ratio = if l2 > 0.0 { l1 / l2 } else { 1.0 };
                out[owner].wetted_m2 += faces as f64 * face_m2 / ratio;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::test_shapes::*;
    use crate::geometry::Piece;
    use std::f64::consts::PI;

    const VESSEL: u32 = 250_000;
    const ALONE: u32 = 20_000;

    fn shape(points: &[V3]) -> PartShape {
        PartShape {
            pieces: vec![Piece::from_points(&support(points)).expect("a valid piece")],
        }
    }

    fn at(index: usize, shape: &PartShape, pose: Pose) -> VoxelPart<'_> {
        VoxelPart { index, pose, shape }
    }

    fn volume(grid: &Grid) -> f64 {
        (0..grid.len()).map(|c| grid.solid(c)).sum::<f64>() * grid.cell_m.powi(3)
    }

    fn wetted(grid: &Grid, parts: usize) -> f64 {
        exposure(grid, parts).iter().map(|e| e.wetted_m2).sum()
    }

    fn close(got: f64, want: f64, rel: f64) -> bool {
        ((got - want) / want).abs() <= rel
    }

    /// A rotation of 30° about X, then 30° about Z.
    fn tilted() -> Pose {
        let h = (30f64.to_radians() / 2.0).sin_cos();
        let about_x = Pose {
            position: [0.0; 3],
            rotation: [h.0, 0.0, 0.0, h.1],
        };
        let about_z = Pose {
            position: [0.3, -0.2, 0.1],
            rotation: [0.0, 0.0, h.0, h.1],
        };
        about_z.then(&about_x)
    }

    /// AERO-2: a sphere's voxels hold its volume, and their exposed faces
    /// its surface.
    #[test]
    fn a_sphere_voxelises_to_its_volume_and_area() {
        let s = shape(&sphere(1.0));
        for budget in [VESSEL, ALONE] {
            let grid = voxelise(&[at(0, &s, Pose::IDENTITY)], budget);
            let v = volume(&grid);
            let a = wetted(&grid, 1);
            assert!(
                close(v, 4.0 * PI / 3.0, 0.02),
                "budget {budget}: volume {v}"
            );
            assert!(close(a, 4.0 * PI, 0.05), "budget {budget}: wetted {a}");
        }
    }

    /// AERO-2: a cylinder's and a box's wetted areas, ends included, also
    /// when they lie askew in the grid.
    #[test]
    fn a_cylinder_and_a_box_have_their_wetted_areas() {
        let (r, l) = (0.625, 4.0);
        let cylinder = shape(&cylinder(r, l, 64));
        let cuboid = shape(&cuboid([0.5, 1.0, 1.5]));
        let cases = [
            (&cylinder, 2.0 * PI * r * l + 2.0 * PI * r * r, "cylinder"),
            (&cuboid, 22.0, "box"),
        ];
        for (s, want, name) in cases {
            for pose in [Pose::IDENTITY, tilted()] {
                let grid = voxelise(&[at(0, s, pose)], VESSEL);
                let a = wetted(&grid, 1);
                assert!(
                    close(a, want, 0.05),
                    "{name} at {pose:?}: wetted {a}, want {want}"
                );
            }
        }
    }

    /// Decision 3: a panel thinner than most cells keeps its volume and its
    /// two faces.
    #[test]
    fn a_thin_plate_does_not_vanish() {
        let s = shape(&plate(4.0, 1.0, 0.03));
        for budget in [VESSEL, ALONE] {
            let grid = voxelise(&[at(0, &s, Pose::IDENTITY)], budget);
            let v = grid.fill.iter().map(|f| *f as f64).sum::<f64>() * grid.cell_m.powi(3);
            let a = wetted(&grid, 1);
            assert!(close(v, 0.12, 0.10), "budget {budget}: volume {v}");
            assert!(close(a, 8.0, 0.10), "budget {budget}: wetted {a}");
        }
    }

    /// AERO-2: a part wholly inside another meets no air, and changes
    /// neither the cross-section nor the outer part's exposure.
    #[test]
    fn a_part_inside_another_is_shielded() {
        let outer = shape(&cylinder(1.0, 4.0, 48));
        let inner = shape(&cylinder(0.5, 2.0, 48));
        let alone = voxelise(&[at(0, &outer, Pose::IDENTITY)], VESSEL);
        let both = voxelise(
            &[at(0, &outer, Pose::IDENTITY), at(1, &inner, Pose::IDENTITY)],
            VESSEL,
        );
        let exposed = exposure(&both, 2);
        assert_eq!(exposed[1], Exposure::default());
        assert_eq!(exposed[0], exposure(&alone, 1)[0]);
        let sum = |g: &Grid| (0..g.len()).map(|c| g.solid(c)).sum::<f64>();
        assert_eq!(sum(&both).to_bits(), sum(&alone).to_bits());
    }

    /// AERO-2: where two parts touch, neither presents a face to the other.
    #[test]
    fn parts_that_touch_present_no_faces_to_each_other() {
        let (r, l) = (0.625, 2.0);
        let s = shape(&cylinder(r, l, 64));
        let below = Pose {
            position: [0.0, -l / 2.0, 0.0],
            ..Pose::IDENTITY
        };
        let above = Pose {
            position: [0.0, l / 2.0, 0.0],
            ..Pose::IDENTITY
        };
        let grid = voxelise(&[at(0, &s, below), at(1, &s, above)], VESSEL);
        let a = wetted(&grid, 2);
        let want = 2.0 * PI * r * (2.0 * l) + 2.0 * PI * r * r;
        assert!(close(a, want, 0.03), "wetted {a}, want {want}");
    }

    #[test]
    fn voxelising_is_deterministic() {
        let a = shape(&sphere(0.8));
        let b = shape(&cylinder(0.4, 3.0, 32));
        let parts = [at(3, &a, tilted()), at(1, &b, Pose::IDENTITY)];
        assert_eq!(voxelise(&parts, ALONE), voxelise(&parts, ALONE));
    }

    /// Decision 3: the grid, padding included, keeps to its budget.
    #[test]
    fn the_budget_bounds_the_cells() {
        let shapes = [
            shape(&sphere(1.0)),
            shape(&cylinder(0.625, 4.0, 32)),
            shape(&plate(4.0, 1.0, 0.03)),
        ];
        for s in &shapes {
            for budget in [VESSEL, ALONE] {
                for pose in [Pose::IDENTITY, tilted()] {
                    let grid = voxelise(&[at(0, s, pose)], budget);
                    let cells = grid.dims.iter().product::<usize>();
                    assert_eq!(cells, grid.len());
                    assert!(
                        cells as f64 <= budget as f64 * 1.3,
                        "{cells} cells for {budget}"
                    );
                }
            }
        }
    }
}
