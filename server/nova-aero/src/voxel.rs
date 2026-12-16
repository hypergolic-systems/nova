//! A vessel's shape as voxels (design Decision 3; AERO-2).
//!
//! Every part's convex pieces, placed at its rest pose in the vessel frame,
//! are scanned into one grid of cubic cells aligned with the vessel frame.
//! A cell's fill is the volume fraction the pieces take of it; its owner is
//! the part with the largest share. Cells the outside air reaches (a flood
//! from the padding over cells less than half full) are *exterior*, and a
//! cavity enclosed by the shape counts as solid, so a part inside a fairing
//! changes no cross-section.
//!
//! The surface is measured where the scan lines cross the pieces' faces, not
//! from the cells, so a panel thinner than a cell keeps its area. A crossing
//! is exposed when its cell, or the cell beyond it along the line, is
//! exterior: a part inside a fairing, or a face pressed against another
//! part, presents nothing.

use crate::geometry::{PartShape, Piece, Pose, V3};

/// One part as the voxeliser sees it.
#[derive(Clone, Copy, Debug)]
pub struct VoxelPart<'a> {
    /// The part's index, the owner number its cells carry.
    pub index: usize,
    /// Its rest pose in the vessel frame.
    pub pose: Pose,
    pub shape: &'a PartShape,
}

/// A piece of exposed surface: where a scan line crosses a face of a piece
/// and the air reaches it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    /// The cell the crossing is in.
    pub cell: u32,
    /// The index of the part whose piece it is.
    pub part: u32,
    /// The true surface area the crossing stands for.
    pub area_m2: f64,
    /// The face's outward unit normal, in vessel axes.
    pub normal: V3,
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
    /// The exposed surface, in part order, then piece, axis and line order.
    pub surface: Vec<Crossing>,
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
}

/// Where the grid's cells are: what a scan needs of it.
#[derive(Clone, Copy)]
struct Frame {
    origin: V3,
    cell: f64,
    dims: [usize; 3],
    stride: [usize; 3],
}

/// One line of a scan: the index of its first cell (coordinate 0 along the
/// line), and where it enters and leaves the piece, in cells along the line
/// from the grid's origin, unclipped, with the planes that bound each end.
struct Line {
    base: usize,
    enter: (f64, usize),
    leave: (f64, usize),
}

impl Frame {
    /// Every line of the 4×4 lattice per cell along axis `w` that meets
    /// `piece` (bounds `lo`, `hi`), in a fixed order.
    fn lines(&self, piece: &Piece, lo: V3, hi: V3, w: usize, mut f: impl FnMut(Line)) {
        let (u, v) = ((w + 1) % 3, (w + 2) % 3);
        let range = |a: usize| -> (usize, usize) {
            let to_cell = |x: f64| ((x - self.origin[a]) / self.cell).floor().max(0.0) as usize;
            let last = self.dims[a] - 1;
            (to_cell(lo[a]).min(last), to_cell(hi[a]).min(last))
        };
        let (u0, u1) = range(u);
        let (v0, v1) = range(v);
        let at = |a: usize, i: usize, s: usize| {
            self.origin[a] + (i as f64 + (s as f64 + 0.5) / LATTICE as f64) * self.cell
        };
        for iu in u0..=u1 {
            for su in 0..LATTICE {
                for iv in v0..=v1 {
                    for sv in 0..LATTICE {
                        let mut o = [0.0; 3];
                        o[u] = at(u, iu, su);
                        o[v] = at(v, iv, sv);
                        let Some(((t0, p0), (t1, p1))) = piece.line_crossings(o, w) else {
                            continue;
                        };
                        let s = |t: f64| (t - self.origin[w]) / self.cell;
                        f(Line {
                            base: iu * self.stride[u] + iv * self.stride[v],
                            enter: (s(t0), p0),
                            leave: (s(t1), p1),
                        });
                    }
                }
            }
        }
    }
}

/// Voxelise `parts` on a budget of `budget` cells, padding included
/// (Decision 3: 250,000 for a vessel with a command part, 20,000 otherwise
/// and for a part alone).
///
/// The cell edge starts at `cbrt(bounding-box volume / budget)` and grows by
/// 1 % at a time while the padded grid would exceed the budget, so the grid
/// never has more cells than the budget. Each piece's fill is scanned along
/// the grid axis in which it is thinnest, on a 4×4 lattice of lines per
/// cell, exact along each line. Its surface is scanned along all three axes:
/// a line's entry and exit are crossings of the faces that bound them, each
/// standing for `(cell²/16) / |n|₁` of true area (a face of unit normal `n`
/// is crossed by the lines along axis `a` at `|n_a|` per unit of the
/// lattice's area, so the three scans together count it once, whatever its
/// slope). A part with no pieces is left out; with none at all the grid is
/// one exterior cell.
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
            surface: Vec::new(),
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
    let frame = Frame {
        origin: [lo[0] - cell, lo[1] - cell, lo[2] - cell],
        cell,
        dims,
        stride: [1, dims[0], dims[0] * dims[1]],
    };
    let total = dims[0] * dims[1] * dims[2];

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
            scan_fill(&frame, piece, *plo, *phi, &mut part_fill, &mut touched);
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
        origin: frame.origin,
        dims,
        fill,
        owner,
        exterior: vec![false; total],
        surface: Vec::new(),
    };
    flood_exterior(&mut grid);
    let mut surface = Vec::new();
    for (index, piece, plo, phi) in &pieces {
        scan_surface(
            &frame,
            &grid,
            *index as u32,
            piece,
            *plo,
            *phi,
            &mut surface,
        );
    }
    grid.surface = surface;
    grid
}

/// Adds one piece's volume fractions to `fill`, recording the cells touched.
fn scan_fill(
    frame: &Frame,
    piece: &Piece,
    lo: V3,
    hi: V3,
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
    let weight = 1.0 / (LATTICE * LATTICE) as f64;
    let n = frame.dims[w];
    frame.lines(piece, lo, hi, w, |line| {
        // Clipped to the grid.
        let s0 = line.enter.0.max(0.0);
        let s1 = line.leave.0.min(n as f64);
        if s1.partial_cmp(&s0) != Some(std::cmp::Ordering::Greater) {
            return;
        }
        let k0 = (s0.floor() as usize).min(n - 1);
        let k1 = (s1.floor() as usize).min(n - 1);
        for k in k0..=k1 {
            // A cell the line crosses whole takes exactly its share, so a
            // cell inside a piece fills to exactly 1.
            let share = if k > k0 && k < k1 {
                1.0
            } else {
                let a = s0.max(k as f64);
                let b = s1.min(k as f64 + 1.0);
                (b - a).max(0.0)
            };
            if share > 0.0 {
                let c = line.base + k * frame.stride[w];
                if fill[c] == 0.0 {
                    touched.push(c);
                }
                fill[c] += share * weight;
            }
        }
    });
}

/// Appends one piece's exposed crossings to `surface`, scanning along each
/// axis in turn.
fn scan_surface(
    frame: &Frame,
    grid: &Grid,
    part: u32,
    piece: &Piece,
    lo: V3,
    hi: V3,
    surface: &mut Vec<Crossing>,
) {
    let lattice_m2 = frame.cell * frame.cell / (LATTICE * LATTICE) as f64;
    for w in 0..3 {
        let n = frame.dims[w];
        frame.lines(piece, lo, hi, w, |line| {
            if line.leave.0.partial_cmp(&line.enter.0) != Some(std::cmp::Ordering::Greater) {
                return;
            }
            // The cell each end is in, and the one beyond it along the line
            // (None past the grid's edge).
            let first = (line.enter.0.floor().max(0.0) as usize).min(n - 1);
            let last = ((line.leave.0.ceil() - 1.0).max(0.0) as usize).clamp(first, n - 1);
            let ends = [
                (first, first.checked_sub(1), line.enter.1),
                (last, (last + 1 < n).then_some(last + 1), line.leave.1),
            ];
            for (k, beyond, plane) in ends {
                let cell = line.base + k * frame.stride[w];
                let open = grid.exterior[cell]
                    || beyond.is_none_or(|b| grid.exterior[line.base + b * frame.stride[w]]);
                if !open {
                    continue;
                }
                let normal = piece.normals[plane];
                let l1 = normal[0].abs() + normal[1].abs() + normal[2].abs();
                surface.push(Crossing {
                    cell: cell as u32,
                    part,
                    area_m2: lattice_m2 / l1,
                    normal,
                });
            }
        });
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
    /// Exposed area projected on each direction it faces, in vessel axes:
    /// +x, −x, +y, −y, +z, −z (a face of area `A` and outward normal `n`
    /// counts `A·max(n_x, 0)` to +x).
    pub faces_m2: [f64; 6],
    /// The true area of the exposed surface.
    pub wetted_m2: f64,
}

/// Each part's exposure, for part indices `0..parts`, summed from the grid's
/// exposed crossings (AERO-2).
pub fn exposure(grid: &Grid, parts: usize) -> Vec<Exposure> {
    let mut out = vec![Exposure::default(); parts];
    for c in &grid.surface {
        let Some(e) = out.get_mut(c.part as usize) else {
            continue;
        };
        e.wetted_m2 += c.area_m2;
        for a in 0..3 {
            e.faces_m2[2 * a] += c.area_m2 * c.normal[a].max(0.0);
            e.faces_m2[2 * a + 1] += c.area_m2 * (-c.normal[a]).max(0.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::test_shapes::*;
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
            // The piece is a 162-plane k-DOP of the sphere's points, which
            // circumscribes the sphere: its own volume is about 1.9 % more,
            // at every budget. The voxels hold that volume, so the bound is
            // one-sided: no less than the sphere (to the voxels' error), no
            // more than the circumscription's 3 %.
            let sphere = 4.0 * PI / 3.0;
            assert!(
                v >= sphere * 0.995 && v <= sphere * 1.03,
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

    /// AERO-2, Decision 3: a fin much thinner than the cells of the vessel it
    /// is on keeps its whole surface, as it has alone.
    #[test]
    fn a_thin_wing_on_a_large_vessel_is_exposed() {
        let body = shape(&cylinder(2.5, 30.0, 64));
        for thickness in [0.06, 0.03] {
            let fin = shape(&plate(4.0, 1.0, thickness));
            // Root against the body's side, spanning out along −X.
            let on_side = Pose {
                position: [-2.5, 0.0, 0.0],
                ..Pose::IDENTITY
            };
            let vessel = voxelise(
                &[at(0, &body, Pose::IDENTITY), at(1, &fin, on_side)],
                VESSEL,
            );
            assert!(vessel.cell_m > 2.0 * thickness, "cell {}", vessel.cell_m);
            let on_vessel = exposure(&vessel, 2)[1].wetted_m2;
            let alone = wetted(&voxelise(&[at(0, &fin, Pose::IDENTITY)], ALONE), 1);
            let want = 2.0 * 4.0 + 2.0 * (4.0 + 1.0) * thickness;
            assert!(
                close(on_vessel, 8.0, 0.10),
                "{thickness} m: wetted {on_vessel}"
            );
            assert!(close(alone, want, 0.05), "{thickness} m: alone {alone}");
            assert!(
                on_vessel / alone >= 0.9,
                "{thickness} m: {on_vessel} of {alone}"
            );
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

    /// Decision 3: the grid, padding included, keeps to its budget. The cell
    /// grows from `cbrt(volume / budget)` until it does, so this holds
    /// exactly, not just to a margin.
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
                    assert!(cells <= budget as usize, "{cells} cells for {budget}");
                }
            }
        }
    }
}
