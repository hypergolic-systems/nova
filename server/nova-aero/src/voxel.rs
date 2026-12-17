//! A vessel's shape as voxels (design Decision 3; AERO-3): FAR's shell and
//! flood on a triangle soup.
//!
//! Every part's triangles, placed at its rest pose in the vessel frame, are
//! clipped exactly into the cells of one grid aligned with the vessel frame.
//! The cells they meet are the *shell*: conservative, so an opening narrower
//! than a cell never lets the air through. The outside air is a 6-connected
//! flood from the padding over cells that are not shell (*exterior*); what
//! the air does not reach is solid, so a cavity, or a part inside a
//! fairing, is cross-section and changes nothing.
//!
//! A shell cell next to the air has its volume fraction from a lattice of
//! lines through it: along each line, a run of shell cells is inside from
//! the first surface the line crosses coming from the air to the last one
//! before the air again, so what lies between (overlapping parts, a hollow
//! part's inner wall, a part close inside a fairing) changes nothing. Every
//! other cell the air does not reach is full.
//!
//! The surface is measured from the triangles themselves: each piece of a
//! triangle in a cell counts its exact area when, along a lattice line
//! through it on its normal's dominant axis, no other surface lies between
//! it and the outside air. A panel thinner than a cell keeps both faces; a
//! part inside a fairing, or a face pressed against another part, presents
//! nothing.
//!
//! The work is bounded (Decision 19): a part whose triangles would take the
//! vessel past [`WORK_PER_CELL`] pieces and line crossings a cell is left
//! out whole, and named in [`Grid::left_out`].

use crate::fork::{self, ForkJoin, Serial};
use crate::geometry::{add, cross, norm, scale, sub, unit, PartShape, Pose, V3};

/// One part as the voxeliser sees it.
#[derive(Clone, Copy, Debug)]
pub struct VoxelPart<'a> {
    /// The part's index, the owner number its cells carry.
    pub index: usize,
    /// Its rest pose in the vessel frame.
    pub pose: Pose,
    pub shape: &'a PartShape,
}

/// A piece of exposed surface: one triangle's piece in one cell, where the
/// air reaches it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crossing {
    /// The cell the piece is in.
    pub cell: u32,
    /// The index of the part whose triangle it is.
    pub part: u32,
    /// The piece's exact area.
    pub area_m2: f64,
    /// The triangle's unit normal, in vessel axes: turned to face the air
    /// when the air is on one side only, as wound when it is on both.
    pub normal: V3,
}

/// The voxels of a vessel. Cell `(i, j, k)` is `[origin + (i, j, k)·cell_m,
/// origin + (i + 1, j + 1, k + 1)·cell_m)`, at index
/// `i + dims[0]·(j + dims[1]·k)`. The outermost layer is padding, exterior.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub cell_m: f64,
    pub origin: V3,
    pub dims: [usize; 3],
    /// The volume fraction of each cell inside the shape, in `[0, 1]`: 0 for
    /// an exterior cell, 1 for one the air does not reach or touch.
    pub fill: Vec<f32>,
    /// The part with the most surface in each shell cell; in a cell inside
    /// the shell, the nearest shell cell's; `u32::MAX` for an exterior cell.
    pub owner: Vec<u32>,
    /// Whether the outside air reaches the cell.
    pub exterior: Vec<bool>,
    /// The exposed surface, in part, triangle and piece order.
    pub surface: Vec<Crossing>,
    /// The indices of the parts left out, in the order given: a triangle
    /// naming a vertex it does not have, a pose that places a vertex at no
    /// finite point, or more work than the vessel's budget had left.
    pub left_out: Vec<u32>,
}

/// The lines per cell along each of the two axes across a line's axis.
const LATTICE: usize = 4;
/// How far outside a run of shell cells, in cells, a crossing still counts
/// as in it (a face lying on a cell plane, found a rounding below it).
const RUN_SLACK: f64 = 1e-9;
/// How near, in cells, a crossing facing the same way must be to where a
/// piece's plane meets a line the piece does not cross, to stand for it: the
/// rest of the surface it is part of. A curved surface strays from the plane
/// by less across the at most 0.18 cell between a piece and its line (a
/// sphere one cell across, by 0.03 cell); another part, close inside a
/// fairing, is further (`a_part_inside_another_is_shielded` puts one 0.3
/// cell away).
const SAME_SURFACE: f64 = 0.05;
/// The work a vessel may take, per cell of its grid (Decision 19): the
/// pieces its triangles are clipped into plus, on each of the three axes,
/// each row of lattice lines a triangle spans and each line across its
/// chord in that row (the most line crossings it can make). A realistic
/// mesh, of triangles about a cell or smaller, costs a few units a
/// triangle: in `the_work_of_a_dense_vessel_is_well_inside_its_budget`, a
/// stack of sixteen dense parts (49,200 triangles) takes 4.9 a cell at
/// 250,000 cells, and the largest part allowed
/// ([`MAX_TRIANGLES_PER_PART`](crate::geometry::MAX_TRIANGLES_PER_PART)
/// triangles, ten times any stock part) 22.4 a cell alone at 20,000. 64
/// leaves thirteen times the first and nearly three times the second; at
/// it, a vessel's crossings on one axis (32 bytes each) hold at most 512 MB.
pub const WORK_PER_CELL: u64 = 64;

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

    /// The cell's share of the cross-section: 0 for an exterior cell, its
    /// fill otherwise (a cell inside the shell, or a shell cell the air does
    /// not touch, is 1: a cavity inside the shape is part of it).
    pub fn solid(&self, cell: usize) -> f64 {
        if self.exterior[cell] {
            0.0
        } else {
            self.fill[cell] as f64
        }
    }
}

/// The cell next to `cell` across `face` (+x, −x, +y, −y, +z, −z) in a grid
/// of `dims`, or `None` outside it.
fn neighbour(dims: [usize; 3], cell: usize, face: usize) -> Option<usize> {
    let [nx, ny, _] = dims;
    let i = cell % nx;
    let j = (cell / nx) % ny;
    let k = cell / (nx * ny);
    let (axis, up) = (face / 2, face.is_multiple_of(2));
    let (c, n, stride) = match axis {
        0 => (i, nx, 1),
        1 => (j, ny, nx),
        _ => (k, dims[2], nx * ny),
    };
    if up {
        (c + 1 < n).then(|| cell + stride)
    } else {
        (c > 0).then(|| cell - stride)
    }
}

/// Where the grid's cells are.
#[derive(Clone, Copy, PartialEq)]
struct Frame {
    origin: V3,
    cell: f64,
    dims: [usize; 3],
    stride: [usize; 3],
}

impl Frame {
    /// The coordinate along axis `a` of the plane below cell layer `i`.
    fn plane(&self, a: usize, i: usize) -> f64 {
        self.origin[a] + i as f64 * self.cell
    }

    /// The cell layer along axis `a` that `x` is in (a point on a plane is
    /// in the layer above it), held inside the padding.
    fn layer(&self, a: usize, x: f64) -> usize {
        let (first, last) = (1, self.dims[a] - 2);
        let guess = ((x - self.origin[a]) / self.cell).floor();
        let mut i = if guess.is_nan() {
            first
        } else {
            guess.clamp(first as f64, last as f64) as usize
        };
        while i < last && self.plane(a, i + 1) <= x {
            i += 1;
        }
        while i > first && self.plane(a, i) > x {
            i -= 1;
        }
        i
    }

    /// The coordinate along axis `a` of lattice line `l` (`LATTICE` lines a
    /// cell, at offsets `(k + ½)/LATTICE`).
    fn line(&self, a: usize, l: usize) -> f64 {
        self.origin[a] + (l as f64 + 0.5) / LATTICE as f64 * self.cell
    }

    /// The lattice lines along axis `a` from `lo` to `hi` (and a rounding
    /// beyond), as an inclusive range; `None` for none.
    fn lines(&self, a: usize, lo: f64, hi: f64) -> Option<(usize, usize)> {
        let count = self.dims[a] * LATTICE;
        let to = |x: f64| (x - self.origin[a]) / self.cell * LATTICE as f64 - 0.5;
        let first = (to(lo) - 1e-9).ceil().max(0.0);
        let last = (to(hi) + 1e-9).floor().min(count as f64 - 1.0);
        (first <= last).then_some((first as usize, last as usize))
    }

    /// The lattice lines along axis `w` that may cross `tri`, row by row
    /// of lines on axis `v`: for each line `lv` the triangle's projection
    /// meets, `f(lv, lu_first, lu_last)` with the lines on axis `u` across
    /// that row's chord of it (widened by a rounding, so that the edge test
    /// decides every line on an edge).
    fn lines_meeting(&self, tri: &[V3; 3], uv: [usize; 2], f: impl FnMut(usize, usize, usize)) {
        self.lines_meeting_in(tri, uv, (0, usize::MAX), f);
    }

    /// [`Frame::lines_meeting`] for the rows of lines on axis `v` from
    /// `rows.0` to `rows.1` only.
    fn lines_meeting_in(
        &self,
        tri: &[V3; 3],
        [u, v]: [usize; 2],
        rows: (usize, usize),
        mut f: impl FnMut(usize, usize, usize),
    ) {
        let lo = tri[0][v].min(tri[1][v]).min(tri[2][v]);
        let hi = tri[0][v].max(tri[1][v]).max(tri[2][v]);
        let Some((v0, v1)) = self.lines(v, lo, hi) else {
            return;
        };
        let (v0, v1) = (v0.max(rows.0), v1.min(rows.1));
        let slack = 1e-9 * self.cell;
        for lv in v0..=v1 {
            let y = self.line(v, lv);
            let (mut a, mut b) = (f64::INFINITY, f64::NEG_INFINITY);
            for i in 0..3 {
                let (p, q) = (tri[i], tri[(i + 1) % 3]);
                if (p[v] - y) * (q[v] - y) > 0.0 {
                    continue;
                }
                let x = if p[v] == q[v] {
                    a = a.min(p[u].min(q[u]));
                    b = b.max(p[u].max(q[u]));
                    continue;
                } else {
                    p[u] + (y - p[v]) * (q[u] - p[u]) / (q[v] - p[v])
                };
                a = a.min(x);
                b = b.max(x);
            }
            if let Some((u0, u1)) = self.lines(u, a - slack, b + slack) {
                f(lv, u0, u1);
            }
        }
    }

    /// The work of finding where lattice lines cross `tri`, on all three
    /// axes: each row of lines its projection spans, and each line across
    /// its chords (the most crossings it can make).
    fn lines_across(&self, tri: &[V3; 3]) -> u64 {
        let mut work = 0u64;
        for w in 0..3 {
            let (u, v) = ((w + 1) % 3, (w + 2) % 3);
            self.lines_meeting(tri, [u, v], |_, u0, u1| work += 1 + (u1 - u0 + 1) as u64);
        }
        work
    }
}

/// A part placed in the vessel frame.
struct Placed<'a> {
    index: u32,
    vertices: Vec<V3>,
    triangles: &'a [[u32; 3]],
}

impl Placed<'_> {
    fn corners(&self, t: usize) -> [V3; 3] {
        self.triangles[t].map(|i| self.vertices[i as usize])
    }

    fn normal(&self, t: usize) -> V3 {
        let [a, b, c] = self.corners(t);
        unit(cross(sub(b, a), sub(c, a)))
    }
}

/// The axis along which `n` is largest, the lower on a tie.
fn dominant(n: V3) -> usize {
    let mut axis = 0;
    for a in 1..3 {
        if n[a].abs() > n[axis].abs() {
            axis = a;
        }
    }
    axis
}

/// Voxelise `parts` on a budget of `budget` cells, padding included
/// (Decision 3: 250,000 for a vessel with a command part, 20,000 otherwise
/// and for a part alone).
///
/// The cell edge starts at `cbrt(bounding-box volume / budget)` (for a flat
/// shape with no volume, the longest extent over `cbrt(budget)`) and grows
/// by 1 % at a time while the padded grid would exceed the budget, so the
/// grid never has more cells than the budget. The grid is centred on the
/// vertices' bounds, so it has at least one cell of padding on every side
/// and a shape and its mirror image lie alike in their grids (no result
/// depends on which way the vessel faces along an axis). A part with no
/// triangles is left out silently; one that cannot be voxelised, or would
/// take the vessel past its work budget, is left out and named in
/// [`Grid::left_out`]. With no part at all the grid is one exterior cell.
pub fn voxelise(parts: &[VoxelPart], budget: u32) -> Grid {
    voxelise_on(parts, budget, &Serial)
}

/// [`voxelise`], the lattice lines' work fanned out on `fj`.
pub fn voxelise_on(parts: &[VoxelPart], budget: u32, fj: &dyn ForkJoin) -> Grid {
    voxelise_counted(parts, budget, fj).0
}

/// The triangles of `placed` in runs, as `(place, triangles)`: the tasks
/// the lattice lines' work is shared out in. A run ends at about
/// [`CHUNK_CELLS`] cells of triangle area (a triangle's pieces and the
/// lines it crosses grow with its area in cells), or at [`CHUNK_TRIANGLES`]
/// triangles. The runs depend on the shapes and the grid only.
fn chunks(frame: &Frame, placed: &[Placed]) -> Vec<(usize, std::ops::Range<usize>)> {
    const CHUNK_CELLS: f64 = 64.0;
    const CHUNK_TRIANGLES: usize = 64;
    let cell2 = frame.cell * frame.cell;
    let mut out = Vec::new();
    for (slot, p) in placed.iter().enumerate() {
        let n = p.triangles.len();
        let (mut start, mut work) = (0, 0.0);
        for t in 0..n {
            let [a, b, c] = p.corners(t);
            work += 1.0 + norm(cross(sub(b, a), sub(c, a))) / 2.0 / cell2;
            if work >= CHUNK_CELLS || t + 1 - start >= CHUNK_TRIANGLES || t + 1 == n {
                out.push((slot, start..t + 1));
                start = t + 1;
                work = 0.0;
            }
        }
    }
    out
}

/// [`voxelise`], and the work it took (counted as for [`WORK_PER_CELL`]).
fn voxelise_counted(parts: &[VoxelPart], budget: u32, fj: &dyn ForkJoin) -> (Grid, u64) {
    // 1. Every part's vertices in the vessel frame.
    let mut left_out: Vec<u32> = Vec::new();
    let mut candidates: Vec<Placed> = Vec::new();
    for p in parts.iter().filter(|p| !p.shape.is_empty()) {
        let n = p.shape.vertices.len();
        let vertices: Vec<V3> = p.shape.vertices.iter().map(|v| p.pose.apply(*v)).collect();
        let sound = p
            .shape
            .triangles
            .iter()
            .flatten()
            .all(|&i| (i as usize) < n)
            && vertices.iter().flatten().all(|c| c.is_finite());
        if sound {
            candidates.push(Placed {
                index: p.index as u32,
                vertices,
                triangles: &p.shape.triangles,
            });
        } else {
            left_out.push(p.index as u32);
        }
    }
    if candidates.is_empty() {
        return (empty_grid(left_out), 0);
    }

    // 2. The shell, part by part within the work budget, on a grid sized
    // from every part; then, if a part was left out, again on a grid sized
    // from the parts kept, so that a part left out does not size the
    // vessel's cells (a part left out on the second pass still has).
    let mut frame = size(&candidates, budget);
    let mut pass = shell_pass(&frame, candidates);
    let mut dropped = std::mem::take(&mut pass.left_out);
    if !dropped.is_empty() && !pass.placed.is_empty() {
        let second = size(&pass.placed, budget);
        if second != frame {
            frame = second;
            pass = shell_pass(&frame, pass.placed);
            dropped.append(&mut pass.left_out);
        }
    }
    left_out.append(&mut dropped);
    let ShellPass {
        placed,
        shell,
        mut owner,
        work,
        ..
    } = pass;
    if placed.is_empty() {
        left_out.sort_by_key(|&i| parts.iter().position(|p| p.index as u32 == i));
        return (empty_grid(left_out), work);
    }
    let Frame {
        origin, cell, dims, ..
    } = frame;
    let total = dims[0] * dims[1] * dims[2];

    // 3. The exterior: a flood from the padding over cells that are not shell.
    let exterior = flood_exterior(dims, &shell);
    // 5. Cells inside the shell: the nearest shell cell's owner.
    spread_owners(dims, &shell, &exterior, &mut owner);

    // 4 and 6. The fill and the surface, one axis at a time.
    let boundary: Vec<bool> = (0..total)
        .map(|c| shell[c] && (0..6).any(|f| neighbour(dims, c, f).is_some_and(|n| exterior[n])))
        .collect();
    let mut inside_len = vec![0.0f64; total];
    let mut surface: Vec<(u32, u32, u32, Crossing)> = Vec::new();
    for w in 0..3 {
        let lines = Lines::new(&frame, &placed, &shell, &boundary, w, fj);
        lines.fill(&frame, &exterior, &boundary, &mut inside_len, fj);
        surface.append(&mut lines.surface(&frame, &placed, &exterior, fj));
    }
    surface.sort_unstable_by_key(|&(slot, t, piece, _)| (slot, t, piece));
    let per_cell = (3 * LATTICE * LATTICE) as f64;
    let fill: Vec<f32> = (0..total)
        .map(|c| {
            if exterior[c] {
                0.0
            } else if boundary[c] {
                (inside_len[c] / per_cell).clamp(0.0, 1.0) as f32
            } else {
                1.0
            }
        })
        .collect();
    left_out.sort_by_key(|&i| parts.iter().position(|p| p.index as u32 == i));

    let grid = Grid {
        cell_m: cell,
        origin,
        dims,
        fill,
        owner,
        exterior,
        surface: surface.into_iter().map(|(_, _, _, x)| x).collect(),
        left_out,
    };
    (grid, work)
}

/// The grid of one exterior cell, for a vessel with nothing to voxelise.
fn empty_grid(left_out: Vec<u32>) -> Grid {
    Grid {
        cell_m: 1.0,
        origin: [0.0; 3],
        dims: [1, 1, 1],
        fill: vec![0.0],
        owner: vec![u32::MAX],
        exterior: vec![true],
        surface: Vec::new(),
        left_out,
    }
}

/// The grid for `parts` (not empty) on a budget of `budget` cells: the
/// cell edge from `cbrt(bounding-box volume / budget)` (for a flat shape,
/// the longest extent over `cbrt(budget)`), grown by 1 % until the padded
/// grid fits; centred on the bounds of the triangles' vertices.
fn size(parts: &[Placed], budget: u32) -> Frame {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in parts {
        for t in p.triangles {
            for &i in t {
                let v = p.vertices[i as usize];
                for a in 0..3 {
                    lo[a] = lo[a].min(v[a]);
                    hi[a] = hi[a].max(v[a]);
                }
            }
        }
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
    let longest = extent[0].max(extent[1]).max(extent[2]);
    let mut cell = (extent[0] * extent[1] * extent[2] / budget).cbrt();
    if !(cell > 0.0 && cell.is_finite()) {
        cell = longest / budget.cbrt();
    }
    if !(cell > 0.0 && cell.is_finite()) {
        cell = 1e-3;
    }
    while count(dims_for(cell)) > budget {
        cell *= 1.01;
    }
    let dims = dims_for(cell);
    let mut origin = [0.0; 3];
    for a in 0..3 {
        origin[a] = (lo[a] + hi[a]) / 2.0 - dims[a] as f64 * cell / 2.0;
    }
    Frame {
        origin,
        cell,
        dims,
        stride: [1, dims[0], dims[0] * dims[1]],
    }
}

/// The shell of the parts that fit the work budget.
struct ShellPass<'a> {
    placed: Vec<Placed<'a>>,
    /// The indices of the parts that did not fit, in order.
    left_out: Vec<u32>,
    shell: Vec<bool>,
    /// Each shell cell's owner.
    owner: Vec<u32>,
    /// The work of the parts kept.
    work: u64,
}

/// Clips `parts`, in order, into `frame`'s cells: the shell, and each
/// shell cell's owner (the part with the most area in it, ties to the lower
/// index). A part whose triangles would take the work past
/// `WORK_PER_CELL × cells` is given back and left out; once the work tried,
/// given back or not, passes twice that, every part after it is left out
/// untried, so the pass ends in bounded time however many parts are sent.
fn shell_pass<'a>(frame: &Frame, parts: Vec<Placed<'a>>) -> ShellPass<'a> {
    let total = frame.dims[0] * frame.dims[1] * frame.dims[2];
    let limit = WORK_PER_CELL * total as u64;
    let (mut work, mut tried) = (0u64, 0u64);
    let mut shell = vec![false; total];
    let mut owner = vec![u32::MAX; total];
    let mut best = vec![0.0f64; total];
    let mut sum = vec![0.0f64; total];
    let mut touched: Vec<usize> = Vec::new();
    let mut placed: Vec<Placed> = Vec::new();
    let mut left_out = Vec::new();
    for p in parts {
        if tried > 2 * limit {
            left_out.push(p.index);
            continue;
        }
        let before = work;
        let mut fits = true;
        for t in 0..p.triangles.len() {
            let tri = p.corners(t);
            let mut w = frame.lines_across(&tri);
            clip(frame, &tri, &mut |c, area, _| {
                w += 1;
                if sum[c] == 0.0 {
                    touched.push(c);
                }
                sum[c] += area;
            });
            work += w;
            tried += w;
            if work > limit {
                fits = false;
                break;
            }
        }
        if !fits {
            work = before;
            for &c in &touched {
                sum[c] = 0.0;
            }
            touched.clear();
            left_out.push(p.index);
            continue;
        }
        for &c in &touched {
            let a = sum[c];
            sum[c] = 0.0;
            shell[c] = true;
            if owner[c] == u32::MAX || a > best[c] || (a == best[c] && p.index < owner[c]) {
                best[c] = a;
                owner[c] = p.index;
            }
        }
        touched.clear();
        placed.push(p);
    }
    ShellPass {
        placed,
        left_out,
        shell,
        owner,
        work,
    }
}

/// Clips `triangle` exactly into the cells it crosses, along x, then y,
/// then z (Sutherland–Hodgman), calling `emit(cell, area, piece)` for each
/// piece of positive area, in a fixed order.
fn clip(frame: &Frame, triangle: &[V3; 3], emit: &mut dyn FnMut(usize, f64, &[V3])) {
    layers(frame, triangle, 0, &mut |i, px| {
        layers(frame, px, 1, &mut |j, py| {
            layers(frame, py, 2, &mut |k, pz| {
                let area = polygon_area(pz);
                if area > 0.0 {
                    emit(i + frame.stride[1] * j + frame.stride[2] * k, area, pz);
                }
            })
        })
    });
}
/// Cuts `poly` at the cell planes along axis `a`, calling `f(layer, piece)`
/// for each piece, lowest layer first.
fn layers(frame: &Frame, poly: &[V3], a: usize, f: &mut dyn FnMut(usize, &[V3])) {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in poly {
        lo = lo.min(v[a]);
        hi = hi.max(v[a]);
    }
    let (first, last) = (frame.layer(a, lo), frame.layer(a, hi));
    let mut rest = poly.to_vec();
    let (mut below, mut above) = (Vec::new(), Vec::new());
    for i in first..last {
        split(&rest, a, frame.plane(a, i + 1), &mut below, &mut above);
        if below.len() >= 3 {
            f(i, &below);
        }
        std::mem::swap(&mut rest, &mut above);
        if rest.len() < 3 {
            return;
        }
    }
    f(last, &rest);
}

/// Splits a convex polygon at the plane `x[a] = p`: `below` keeps `x[a] < p`,
/// `above` the rest; the points where an edge meets the plane go to both,
/// the same point whichever way the edge runs.
fn split(poly: &[V3], a: usize, p: f64, below: &mut Vec<V3>, above: &mut Vec<V3>) {
    below.clear();
    above.clear();
    for (i, &cur) in poly.iter().enumerate() {
        let next = poly[(i + 1) % poly.len()];
        let (cb, nb) = (cur[a] < p, next[a] < p);
        if cb {
            below.push(cur);
        } else {
            above.push(cur);
        }
        if cb != nb {
            let (s, e) = if cur < next { (cur, next) } else { (next, cur) };
            let mut x = add(s, scale(sub(e, s), (p - s[a]) / (e[a] - s[a])));
            x[a] = p;
            below.push(x);
            above.push(x);
        }
    }
}

/// The area of a planar polygon.
fn polygon_area(poly: &[V3]) -> f64 {
    let mut sum = [0.0; 3];
    for i in 1..poly.len().saturating_sub(1) {
        sum = add(sum, cross(sub(poly[i], poly[0]), sub(poly[i + 1], poly[0])));
    }
    norm(sum) / 2.0
}

/// Marks the cells the outside air reaches: a 6-connected flood from every
/// boundary cell over cells that are not shell.
fn flood_exterior(dims: [usize; 3], shell: &[bool]) -> Vec<bool> {
    let [nx, ny, nz] = dims;
    let mut exterior = vec![false; shell.len()];
    let mut stack = Vec::new();
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let boundary =
                    i == 0 || j == 0 || k == 0 || i + 1 == nx || j + 1 == ny || k + 1 == nz;
                let c = i + nx * (j + ny * k);
                if boundary && !shell[c] {
                    exterior[c] = true;
                    stack.push(c);
                }
            }
        }
    }
    while let Some(c) = stack.pop() {
        for face in 0..6 {
            if let Some(n) = neighbour(dims, c, face) {
                if !exterior[n] && !shell[n] {
                    exterior[n] = true;
                    stack.push(n);
                }
            }
        }
    }
    exterior
}

/// Gives each cell inside the shell the owner of the nearest shell cell: a
/// 6-connected breadth-first walk from every shell cell at once, cells taken
/// in increasing index order at each distance, ties to the lower owner.
fn spread_owners(dims: [usize; 3], shell: &[bool], exterior: &[bool], owner: &mut [u32]) {
    let mut level = vec![u32::MAX; shell.len()];
    let mut frontier: Vec<usize> = (0..shell.len()).filter(|&c| shell[c]).collect();
    for &c in &frontier {
        level[c] = 0;
    }
    let mut d = 0u32;
    while !frontier.is_empty() {
        d += 1;
        let mut next = Vec::new();
        for &c in &frontier {
            let o = owner[c];
            for face in 0..6 {
                let Some(n) = neighbour(dims, c, face) else {
                    continue;
                };
                if exterior[n] || shell[n] {
                    continue;
                }
                if level[n] == u32::MAX {
                    level[n] = d;
                    owner[n] = o;
                    next.push(n);
                } else if level[n] == d && o < owner[n] {
                    owner[n] = o;
                }
            }
        }
        next.sort_unstable();
        frontier = next;
    }
}

/// The edge function of the directed edge `p → q` at the point `x`, in the
/// two coordinates across a line, with its sign under a fixed infinitesimal
/// shift of the point (so that it is never zero for an edge of length): the
/// ends are taken in lexicographic order and the result negated for the
/// other direction, so two triangles sharing an edge get exactly opposite
/// values and signs, and a line through an edge or a vertex counts for
/// exactly one side of it.
fn edge(p: [f64; 2], q: [f64; 2], x: [f64; 2]) -> (f64, i8) {
    let flip = q < p;
    let (s, e) = if flip { (q, p) } else { (p, q) };
    let value = (e[0] - s[0]) * (x[1] - s[1]) - (e[1] - s[1]) * (x[0] - s[0]);
    let sign = if value > 0.0 {
        1
    } else if value < 0.0 {
        -1
    } else if e[1] != s[1] {
        // The point shifted by (δ, δ²): the first-order term.
        if e[1] > s[1] {
            -1
        } else {
            1
        }
    } else if e[0] != s[0] {
        if e[0] > s[0] {
            1
        } else {
            -1
        }
    } else {
        0
    };
    if flip {
        (-value, -sign)
    } else {
        (value, sign)
    }
}

/// Where the line across `x` (the coordinates on axes `u`, `v`) along axis
/// `w` crosses `tri`, as its coordinate along `w`; `None` if it misses. A
/// line through an edge or vertex crosses exactly one of the triangles that
/// share it ([`edge`]).
fn crossing(tri: &[V3; 3], [u, v, w]: [usize; 3], x: [f64; 2]) -> Option<f64> {
    let [a, b, c] = tri;
    let (pa, pb, pc) = ([a[u], a[v]], [b[u], b[v]], [c[u], c[v]]);
    let (ea, sa) = edge(pb, pc, x); // opposite a
    let (eb, sb) = edge(pc, pa, x); // opposite b
    let (ec, sc) = edge(pa, pb, x); // opposite c
    if sa == 0 || sa != sb || sb != sc {
        return None;
    }
    let d = ea + eb + ec;
    if d == 0.0 || !d.is_finite() {
        return None;
    }
    let along = (ea * a[w] + eb * b[w] + ec * c[w]) / d;
    Some(along.clamp(a[w].min(b[w]).min(c[w]), a[w].max(b[w]).max(c[w])))
}

/// A cell's own place across the lines, then the eight around it.
const AROUND: [(i64, i64); 9] = [
    (0, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// A lattice line crossing a triangle.
#[derive(Clone, Copy)]
struct Hit {
    /// Where, in cells from the grid's origin along the line.
    s: f64,
    /// The line, `lu + lu_count·lv`.
    line: u32,
    part: u32,
    /// The part's place among the parts voxelised.
    slot: u32,
    triangle: u32,
    /// Whether the triangle's normal points up the line (by its winding).
    up: bool,
}

/// The lattice lines along one axis `w`: every crossing of the parts'
/// triangles on the rows of cells that hold a cell next to the air, and
/// each shell cell's run of shell cells along `w`.
struct Lines {
    /// `[u, v, w]`: the two axes across the lines, then theirs.
    axes: [usize; 3],
    /// Lines on the `u` axis (`dims[u]·LATTICE`).
    lu_count: usize,
    /// Per row of cells `(iu, iv)`, at `iu + dims[u]·iv`: whether it holds a
    /// cell next to the air. Only these rows' lines are crossed.
    live: Vec<bool>,
    /// Per line `lu + lu_count·lv`, where its crossings begin in `hits`.
    offsets: Vec<usize>,
    /// The crossings, by line, then position, part, place and triangle.
    hits: Vec<Hit>,
    /// Per shell cell, the run of shell cells along `w` it is in, as the
    /// cells `[from, to)` along the line.
    runs: Vec<[u32; 2]>,
}

impl Lines {
    fn new(
        frame: &Frame,
        placed: &[Placed],
        shell: &[bool],
        boundary: &[bool],
        w: usize,
        fj: &dyn ForkJoin,
    ) -> Lines {
        let (u, v) = ((w + 1) % 3, (w + 2) % 3);
        let [su, sv, sw] = [frame.stride[u], frame.stride[v], frame.stride[w]];
        let (nu, nv, nw) = (frame.dims[u], frame.dims[v], frame.dims[w]);
        let (lu_count, lv_count) = (nu * LATTICE, nv * LATTICE);
        let mut live = vec![false; nu * nv];
        let mut runs = vec![[0u32; 2]; shell.len()];
        for iv in 0..nv {
            for iu in 0..nu {
                let base = iu * su + iv * sv;
                let mut k = 0;
                while k < nw {
                    if !shell[base + k * sw] {
                        k += 1;
                        continue;
                    }
                    let k0 = k;
                    while k < nw && shell[base + k * sw] {
                        live[iu + nu * iv] |= boundary[base + k * sw];
                        k += 1;
                    }
                    for kk in k0..k {
                        runs[base + kk * sw] = [k0 as u32, k as u32];
                    }
                }
            }
        }

        // Whether any row of cells in layer `iv` across `v` is live.
        let live_rows: Vec<bool> = (0..nv)
            .map(|iv| (0..nu).any(|iu| live[iu + nu * iv]))
            .collect();
        // The crossings, one task per row of cells across `v` (its
        // `LATTICE` rows of lines), each sorted by line, then position,
        // part, place and triangle; a triangle crosses a line once, so the
        // order is total. The rows in order are then the crossings sorted.
        let rows: Vec<usize> = (0..nv).filter(|&iv| live_rows[iv]).collect();
        let hits: Vec<Hit> = fork::map(fj, rows.len(), |k| {
            let first = rows[k] * LATTICE;
            let mut hits = Vec::new();
            for (slot, p) in placed.iter().enumerate() {
                for t in 0..p.triangles.len() {
                    let tri = p.corners(t);
                    let mut up = None;
                    frame.lines_meeting_in(
                        &tri,
                        [u, v],
                        (first, first + LATTICE - 1),
                        |lv, u0, u1| {
                            for lu in u0..=u1 {
                                if !live[lu / LATTICE + nu * (lv / LATTICE)] {
                                    continue;
                                }
                                let x = [frame.line(u, lu), frame.line(v, lv)];
                                if let Some(along) = crossing(&tri, [u, v, w], x) {
                                    hits.push(Hit {
                                        s: (along - frame.origin[w]) / frame.cell,
                                        line: (lu + lu_count * lv) as u32,
                                        part: p.index,
                                        slot: slot as u32,
                                        triangle: t as u32,
                                        up: *up.get_or_insert_with(|| p.normal(t)[w] > 0.0),
                                    });
                                }
                            }
                        },
                    );
                }
            }
            hits.sort_unstable_by(|x, y| {
                x.line
                    .cmp(&y.line)
                    .then(x.s.total_cmp(&y.s))
                    .then(x.part.cmp(&y.part))
                    .then(x.slot.cmp(&y.slot))
                    .then(x.triangle.cmp(&y.triangle))
            });
            hits
        })
        .concat();
        let mut offsets = vec![0usize; lu_count * lv_count + 1];
        for h in &hits {
            offsets[h.line as usize + 1] += 1;
        }
        for i in 1..offsets.len() {
            offsets[i] += offsets[i - 1];
        }
        Lines {
            axes: [u, v, w],
            lu_count,
            live,
            offsets,
            hits,
            runs,
        }
    }

    fn line_hits(&self, line: usize) -> &[Hit] {
        &self.hits[self.offsets[line]..self.offsets[line + 1]]
    }

    /// The cell's coordinates `(iu, iv, k)` across and along the lines.
    fn coords(&self, frame: &Frame, c: usize) -> [usize; 3] {
        self.axes.map(|a| (c / frame.stride[a]) % frame.dims[a])
    }

    /// Adds, for every shell cell next to the air, the length of each
    /// lattice line through it that is inside the shape, in cells.
    ///
    /// Along a line, a run of shell cells is bounded by cells the flood has
    /// decided: inside from the first crossing to the last between air and
    /// air; from the first crossing on from air to solid; up to the last
    /// from solid to air; all of it between solid and solid. A line that
    /// crosses nothing between air and anything has nothing inside.
    ///
    /// The lines of each layer of cells across `v` are worked out on `fj`;
    /// a layer's lines meet its cells only, and are added in order.
    fn fill(
        &self,
        frame: &Frame,
        exterior: &[bool],
        boundary: &[bool],
        inside_len: &mut [f64],
        fj: &dyn ForkJoin,
    ) {
        let nv = frame.dims[self.axes[1]];
        let layers = fork::map(fj, nv, |iv| {
            let mut add = Vec::new();
            self.fill_layer(frame, exterior, boundary, iv, &mut add);
            add
        });
        for (c, len) in layers.into_iter().flatten() {
            inside_len[c] += len;
        }
    }

    /// [`Lines::fill`]'s lengths in layer `iv`, as `(cell, length)` in
    /// the order they are added.
    fn fill_layer(
        &self,
        frame: &Frame,
        exterior: &[bool],
        boundary: &[bool],
        iv: usize,
        inside_len: &mut Vec<(usize, f64)>,
    ) {
        let [u, v, w] = self.axes;
        let (nu, nw, sw) = (frame.dims[u], frame.dims[w], frame.stride[w]);
        for lv in iv * LATTICE..(iv + 1) * LATTICE {
            for lu in 0..self.lu_count {
                let (iu, iv) = (lu / LATTICE, lv / LATTICE);
                if !self.live[iu + nu * iv] {
                    continue;
                }
                let base = iu * frame.stride[u] + iv * frame.stride[v];
                let hits = self.line_hits(lu + self.lu_count * lv);
                let cell = |k: usize| base + k * sw;
                let mut k = 0;
                let mut next = 0;
                while k < nw {
                    let c = cell(k);
                    // Not shell: no run (a run starts past the padding).
                    if self.runs[c] == [0, 0] {
                        k += 1;
                        continue;
                    }
                    let [k0, k1] = self.runs[c].map(|x| x as usize);
                    k = k1;
                    let (lo, hi) = (k0 as f64, k1 as f64);
                    while next < hits.len() && hits[next].s < lo - RUN_SLACK {
                        next += 1;
                    }
                    let from = next;
                    while next < hits.len() && hits[next].s <= hi + RUN_SLACK {
                        next += 1;
                    }
                    if !(k0..k1).any(|k| boundary[cell(k)]) {
                        continue;
                    }
                    let run = &hits[from..next];
                    // The padding is never shell, so both bounds are in the grid.
                    let before_air = exterior[cell(k0 - 1)];
                    let after_air = k1 < nw && exterior[cell(k1)];
                    let first = run.first().map(|h| h.s.clamp(lo, hi));
                    let last = run.last().map(|h| h.s.clamp(lo, hi));
                    let inside = match (before_air, after_air, first, last) {
                        (false, false, _, _) => Some((lo, hi)),
                        (true, true, Some(f), Some(l)) => Some((f, l)),
                        (true, false, Some(f), _) => Some((f, hi)),
                        (false, true, _, Some(l)) => Some((lo, l)),
                        _ => None,
                    };
                    let Some((a, b)) = inside else {
                        continue;
                    };
                    let (first, last) = ((a.floor() as usize).max(k0), (b.ceil() as usize).min(k1));
                    for kk in first..last {
                        let c = cell(kk);
                        if boundary[c] {
                            let len = b.min(kk as f64 + 1.0) - a.max(kk as f64);
                            if len > 0.0 {
                                inside_len.push((c, len));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Appends, for every triangle whose normal's dominant axis is `w`, its
    /// exposed pieces, keyed by (place, triangle, piece) for the surface's
    /// order.
    ///
    /// A piece is judged on the lattice lines nearest its centroid (all of
    /// them on a tie, so the choice does not depend on which way the lattice
    /// is counted): those through its cell its triangle crosses within the
    /// cell; if none, those through the cells around it its triangle crosses
    /// (the face beside it); if none, the lines through its cell, where the
    /// surface it is part of crosses them (the nearest crossing facing the
    /// same way within [`SAME_SURFACE`] of its plane). On each side, it is
    /// exposed when on any of those lines no other crossing lies between it
    /// and the end of its run of shell cells, and the cell past that end is
    /// exterior. A crossing facing the same way within [`SAME_SURFACE`] of
    /// it is the same surface (another part's laid on it): it does not
    /// block, and only the lowest (part, place, triangle) of them counts.
    fn surface(
        &self,
        frame: &Frame,
        placed: &[Placed],
        exterior: &[bool],
        fj: &dyn ForkJoin,
    ) -> Vec<(u32, u32, u32, Crossing)> {
        let chunks = chunks(frame, placed);
        fork::map(fj, chunks.len(), |i| {
            let (slot, ts) = chunks[i].clone();
            let mut out = Vec::new();
            self.surface_of(frame, &placed[slot], slot, ts, exterior, &mut out);
            out
        })
        .concat()
    }

    /// [`Lines::surface`] of triangles `ts` of part `p`, at `slot`.
    fn surface_of(
        &self,
        frame: &Frame,
        p: &Placed,
        slot: usize,
        ts: std::ops::Range<usize>,
        exterior: &[bool],
        out: &mut Vec<(u32, u32, u32, Crossing)>,
    ) {
        let [u, v, w] = self.axes;
        let (nu, nw, sw) = (frame.dims[u], frame.dims[w], frame.stride[w]);
        {
            for t in ts {
                let normal = p.normal(t);
                if dominant(normal) != w {
                    continue;
                }
                let tri = p.corners(t);
                let mut piece = 0u32;
                let mut crossed: Vec<(f64, usize, f64, usize, bool)> = Vec::new();
                let mut beside: Vec<(f64, usize, f64, usize, bool)> = Vec::new();
                let mut all: Vec<(f64, usize, f64, usize, bool)> = Vec::new();
                clip(frame, &tri, &mut |c, area, poly| {
                    let seq = piece;
                    piece += 1;
                    let [iu, iv, k] = self.coords(frame, c);
                    if !self.live[iu + nu * iv] {
                        return;
                    }
                    let n = poly.len() as f64;
                    let centre = [
                        poly.iter().map(|q| q[u]).sum::<f64>() / n,
                        poly.iter().map(|q| q[v]).sum::<f64>() / n,
                    ];
                    // The lines to judge it on, as (distance² from the
                    // centroid, line, where on it, the cell whose run it is
                    // judged in, whether the triangle itself crosses there):
                    // those through its cell its triangle crosses within the
                    // cell; else those through the cells around it its
                    // triangle crosses (the rest of the same face: a piece
                    // too small for a line of its own is judged as the face
                    // beside it is); else all sixteen through its cell, where
                    // the triangle's plane meets them.
                    let kf = k as f64;
                    let in_cell = |s: f64| s >= kf - RUN_SLACK && s <= kf + 1.0 + RUN_SLACK;
                    let to_s = |along: f64| (along - frame.origin[w]) / frame.cell;
                    crossed.clear();
                    beside.clear();
                    all.clear();
                    let (nu_, nv_) = (frame.dims[u], frame.dims[v]);
                    // The lines across the triangle's bounds: no other can
                    // cross it.
                    let span = |a: usize| {
                        let lo = tri[0][a].min(tri[1][a]).min(tri[2][a]);
                        let hi = tri[0][a].max(tri[1][a]).max(tri[2][a]);
                        frame.lines(a, lo, hi).unwrap_or((1, 0))
                    };
                    let (su_range, sv_range) = (span(u), span(v));
                    let may_cross = |lu: usize, lv: usize| {
                        (su_range.0..=su_range.1).contains(&lu)
                            && (sv_range.0..=sv_range.1).contains(&lv)
                    };
                    // Its own cell first: the cells around it count only
                    // where its triangle crosses no line through its own.
                    for (du, dv) in AROUND {
                        {
                            let (ju, jv) = (iu as i64 + du, iv as i64 + dv);
                            if ju < 0 || jv < 0 || ju >= nu_ as i64 || jv >= nv_ as i64 {
                                continue;
                            }
                            let (ju, jv) = (ju as usize, jv as usize);
                            let here = ju == iu && jv == iv;
                            if !here && (!crossed.is_empty() || !self.live[ju + nu * jv]) {
                                continue;
                            }
                            for sv in 0..LATTICE {
                                for su in 0..LATTICE {
                                    let (lu, lv) = (ju * LATTICE + su, jv * LATTICE + sv);
                                    let x = [frame.line(u, lu), frame.line(v, lv)];
                                    let d = (x[0] - centre[0]).powi(2) + (x[1] - centre[1]).powi(2);
                                    let line = lu + self.lu_count * lv;
                                    let hit = if may_cross(lu, lv) {
                                        crossing(&tri, [u, v, w], x).map(to_s)
                                    } else {
                                        None
                                    };
                                    match hit {
                                        Some(s) if here && in_cell(s) => {
                                            crossed.push((d, line, s, c, true));
                                        }
                                        Some(s) if !here => {
                                            let kk = (s.floor().max(1.0) as usize).min(nw - 2);
                                            let cc = ju * frame.stride[u]
                                                + jv * frame.stride[v]
                                                + kk * sw;
                                            if self.runs[cc] != [0, 0] {
                                                beside.push((d, line, s, cc, true));
                                            }
                                        }
                                        _ if here => {
                                            let a = tri[0];
                                            let along = a[w]
                                                - (normal[u] * (x[0] - a[u])
                                                    + normal[v] * (x[1] - a[v]))
                                                    / normal[w];
                                            all.push((d, line, to_s(along), c, false));
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    let candidates = if !crossed.is_empty() {
                        &crossed
                    } else if !beside.is_empty() {
                        &beside
                    } else {
                        &all
                    };
                    // The nearest lines, all of them on a tie (so the choice
                    // does not depend on which way the lattice is counted).
                    let nearest = candidates.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
                    let tie = nearest + 1e-9 * frame.cell * frame.cell;
                    let facing = normal[w] > 0.0;
                    let (mut up, mut down) = (false, false);
                    for &(_, line, s0, cc, own_hit) in candidates.iter().filter(|c| c.0 <= tie) {
                        let [k0, k1] = self.runs[cc].map(|x| x as usize);
                        let (lo, hi) = (k0 as f64 - RUN_SLACK, k1 as f64 + RUN_SLACK);
                        let kc = self.coords(frame, cc)[2];
                        let base = cc - kc * sw;
                        let air_up = k1 < nw && exterior[base + k1 * sw];
                        let air_down = k0 > 0 && exterior[base + (k0 - 1) * sw];
                        let hits = self.line_hits(line);
                        // The crossing that stands for the piece: its
                        // triangle's own, or (on a line it does not cross)
                        // the nearest facing the same way within
                        // [`SAME_SURFACE`] of its plane, the surface it is
                        // part of.
                        let mut own = (p.index, slot as u32, t as u32);
                        let mut s = s0;
                        if !own_hit {
                            if let Some(h) = hits
                                .iter()
                                .filter(|h| h.up == facing && (h.s - s0).abs() <= SAME_SURFACE)
                                .min_by(|a, b| (a.s - s0).abs().total_cmp(&(b.s - s0).abs()))
                            {
                                own = (h.part, h.slot, h.triangle);
                                s = h.s;
                            }
                        }
                        // A crossing facing the same way within
                        // [`SAME_SURFACE`] is the same surface, another
                        // part's laid on it (overlapping parts, coplanar
                        // panels): it does not block, and of all of them
                        // only the lowest (part, place, triangle) counts.
                        let (mut blocked_up, mut blocked_down) = (false, false);
                        let mut counts = true;
                        for h in hits {
                            let key = (h.part, h.slot, h.triangle);
                            if key == own || h.s < lo || h.s > hi {
                                continue;
                            }
                            if h.up == facing && (h.s - s).abs() <= SAME_SURFACE {
                                counts &= own < key;
                                continue;
                            }
                            blocked_up |= h.s >= s;
                            blocked_down |= h.s <= s;
                        }
                        up |= counts && air_up && !blocked_up;
                        down |= counts && air_down && !blocked_down;
                    }
                    if !(up || down) {
                        return;
                    }
                    let normal = if up && !down && normal[w] < 0.0 || down && !up && normal[w] > 0.0
                    {
                        scale(normal, -1.0)
                    } else {
                        normal
                    };
                    out.push((
                        slot as u32,
                        t as u32,
                        seq,
                        Crossing {
                            cell: c as u32,
                            part: p.index,
                            area_m2: area,
                            normal,
                        },
                    ));
                });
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
/// exposed crossings (AERO-3).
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
    use crate::geometry::{Affine, MAX_TRIANGLES_PER_PART};
    use parry3d_f64::bounding_volume::Aabb;
    use parry3d_f64::math::Vector;
    use parry3d_f64::query::details::intersection_test_aabb_triangle;
    use parry3d_f64::shape::Triangle;
    use parry3d_f64::transformation::voxelization::{FillMode, VoxelValue, VoxelizedVolume};
    use std::f64::consts::PI;

    const VESSEL: u32 = 250_000;
    const ALONE: u32 = 20_000;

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

    fn frame_of(grid: &Grid) -> Frame {
        Frame {
            origin: grid.origin,
            cell: grid.cell_m,
            dims: grid.dims,
            stride: [1, grid.dims[0], grid.dims[0] * grid.dims[1]],
        }
    }

    fn coords(grid: &Grid, c: usize) -> [usize; 3] {
        let [nx, ny, _] = grid.dims;
        [c % nx, (c / nx) % ny, c / (nx * ny)]
    }

    fn vector(p: V3) -> Vector {
        Vector::new(p[0], p[1], p[2])
    }

    /// AERO-3: a sphere's voxels hold its volume, and its exposed surface
    /// its area.
    #[test]
    fn a_sphere_voxelises_to_its_volume_and_area() {
        let s = sphere(1.0);
        for budget in [VESSEL, ALONE] {
            let grid = voxelise(&[at(0, &s, Pose::IDENTITY)], budget);
            let v = volume(&grid);
            let a = wetted(&grid, 1);
            // The mesh is inscribed in the sphere (about 0.2 % less volume);
            // the bound is the voxels' error about it.
            let sphere = 4.0 * PI / 3.0;
            assert!(
                v >= sphere * 0.995 && v <= sphere * 1.03,
                "budget {budget}: volume {v}"
            );
            assert!(close(a, 4.0 * PI, 0.05), "budget {budget}: wetted {a}");
        }
    }

    /// AERO-3: a cylinder's and a box's wetted areas, ends included, also
    /// when they lie askew in the grid.
    #[test]
    fn a_cylinder_and_a_box_have_their_wetted_areas() {
        let (r, l) = (0.625, 4.0);
        let cylinder = cylinder(r, l, 64);
        let cuboid = cuboid([0.5, 1.0, 1.5]);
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
        let s = plate(4.0, 1.0, 0.03);
        for budget in [VESSEL, ALONE] {
            let grid = voxelise(&[at(0, &s, Pose::IDENTITY)], budget);
            let v = grid.fill.iter().map(|f| *f as f64).sum::<f64>() * grid.cell_m.powi(3);
            let a = wetted(&grid, 1);
            assert!(close(v, 0.12, 0.10), "budget {budget}: volume {v}");
            assert!(close(a, 8.0, 0.10), "budget {budget}: wetted {a}");
        }
    }

    /// AERO-3, Decision 3: a fin much thinner than the cells of the vessel it
    /// is on keeps its whole surface, as it has alone.
    #[test]
    fn a_thin_wing_on_a_large_vessel_is_exposed() {
        let body = cylinder(2.5, 30.0, 64);
        for thickness in [0.06, 0.03] {
            let fin = plate(4.0, 1.0, thickness);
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

    /// AERO-3: a part wholly inside another meets no air, and changes
    /// neither the cross-section nor the outer part's exposure, bit for bit:
    /// also when it is closer to the outer wall than a cell (0.3, 0.8 and
    /// 1.5 cells, at its side and its ends), sharing the wall's cells.
    #[test]
    fn a_part_inside_another_is_shielded() {
        let outer = cylinder(1.0, 4.0, 48);
        let alone = voxelise(&[at(0, &outer, Pose::IDENTITY)], VESSEL);
        let cell = alone.cell_m;
        let sum = |g: &Grid| (0..g.len()).map(|c| g.solid(c)).sum::<f64>();
        let inners = [
            cylinder(0.5, 2.0, 48),
            cylinder(1.0 - 0.3 * cell, 4.0 - 0.6 * cell, 48),
            cylinder(1.0 - 0.8 * cell, 4.0 - 1.6 * cell, 48),
            cylinder(1.0 - 1.5 * cell, 4.0 - 3.0 * cell, 48),
        ];
        for (n, inner) in inners.iter().enumerate() {
            let both = voxelise(
                &[at(0, &outer, Pose::IDENTITY), at(1, inner, Pose::IDENTITY)],
                VESSEL,
            );
            assert_eq!(both.cell_m, cell);
            let exposed = exposure(&both, 2);
            assert_eq!(exposed[1], Exposure::default(), "inner {n}");
            assert_eq!(exposed[0], exposure(&alone, 1)[0], "inner {n}");
            assert_eq!(sum(&both).to_bits(), sum(&alone).to_bits(), "inner {n}");
        }
    }

    /// AERO-3, Decision 3: a hollow part (its outer surface and an inner one
    /// wound inward) is solid to the air: it has the outer sphere's volume,
    /// and only the outer surface is exposed.
    #[test]
    fn a_hollow_sphere_has_the_outer_sphere_s_volume() {
        for wall in [0.02, 0.05] {
            let inner = sphere(1.0 - wall);
            let inward = PartShape {
                vertices: inner.vertices.clone(),
                triangles: inner.triangles.iter().map(|&[a, b, c]| [a, c, b]).collect(),
            };
            let hollow = joined(&[(sphere(1.0), Pose::IDENTITY), (inward, Pose::IDENTITY)]);
            for budget in [VESSEL, ALONE] {
                let grid = voxelise(&[at(0, &hollow, Pose::IDENTITY)], budget);
                let v = volume(&grid);
                let a = wetted(&grid, 1);
                let sphere = 4.0 * PI / 3.0;
                assert!(
                    v >= sphere * 0.995 && v <= sphere * 1.03,
                    "wall {wall}, budget {budget}: volume {v}"
                );
                assert!(
                    close(a, 4.0 * PI, 0.05),
                    "wall {wall}, budget {budget}: wetted {a}"
                );
            }
        }
    }

    /// AERO-3: where two parts touch, neither presents a face to the other.
    #[test]
    fn parts_that_touch_present_no_faces_to_each_other() {
        let (r, l) = (0.625, 2.0);
        let s = cylinder(r, l, 64);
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
        let a = sphere(0.8);
        let b = cylinder(0.4, 3.0, 32);
        let parts = [at(3, &a, tilted()), at(1, &b, Pose::IDENTITY)];
        assert_eq!(voxelise(&parts, ALONE), voxelise(&parts, ALONE));
    }

    /// Decision 3: the grid, padding included, keeps to its budget. The cell
    /// grows from `cbrt(volume / budget)` until it does, so this holds
    /// exactly, not just to a margin.
    #[test]
    fn the_budget_bounds_the_cells() {
        let shapes = [sphere(1.0), cylinder(0.625, 4.0, 32), plate(4.0, 1.0, 0.03)];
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

    /// Decision 18: on closed meshes the voxels agree with parry's
    /// voxeliser: what it finds inside is solid here, and what it finds
    /// outside, away from the surface, is exterior.
    #[test]
    fn agrees_with_parry_s_voxeliser_on_closed_meshes() {
        let cases = [
            (sphere(1.0), Pose::IDENTITY),
            (cuboid([0.5, 1.0, 1.5]), tilted()),
            (cylinder(0.625, 4.0, 64), Pose::IDENTITY),
        ];
        for (n, (shape, pose)) in cases.iter().enumerate() {
            let grid = voxelise(&[at(0, shape, *pose)], ALONE);
            let h = grid.cell_m / 2.0;
            let mut points: Vec<Vector> = shape
                .vertices
                .iter()
                .map(|v| vector(pose.apply(*v)))
                .collect();
            // Parry's voxel (i, j, k) is centred at its points' minimum plus
            // (i, j, k) cells: two points at the centres of this grid's
            // corner cells line the two grids up.
            let far = |a: usize| grid.origin[a] + grid.dims[a] as f64 * grid.cell_m - h;
            points.push(vector(add(grid.origin, [h; 3])));
            points.push(vector([far(0), far(1), far(2)]));
            let parry = VoxelizedVolume::with_voxel_size(
                &points,
                &shape.triangles,
                grid.cell_m,
                FillMode::FloodFill {
                    detect_cavities: false,
                },
                false,
            );
            let res = parry.resolution();
            let dims = grid.dims;
            let within = |i: usize, a: usize| i < dims[a].min(res[a] as usize);
            let value = |i: usize, j: usize, k: usize| {
                (within(i, 0) && within(j, 1) && within(k, 2))
                    .then(|| parry.voxel(i as u32, j as u32, k as u32))
            };
            let (mut inside, mut outside) = (0, 0);
            for c in 0..grid.len() {
                let [i, j, k] = coords(&grid, c);
                match value(i, j, k) {
                    Some(VoxelValue::PrimitiveInsideSurface) => {
                        assert!(
                            !grid.exterior[c] && grid.fill[c] == 1.0,
                            "case {n}: cell {c}"
                        );
                        inside += 1;
                    }
                    Some(VoxelValue::PrimitiveOutsideSurface) => {
                        let near_surface = (0..27).any(|d| {
                            let off = |x: usize, s: usize| (x + s).checked_sub(1);
                            let (Some(a), Some(b), Some(e)) =
                                (off(i, d % 3), off(j, (d / 3) % 3), off(k, d / 9))
                            else {
                                return false;
                            };
                            value(a, b, e) == Some(VoxelValue::PrimitiveOnSurface)
                        });
                        if !near_surface {
                            assert!(grid.exterior[c], "case {n}: cell {c}");
                            outside += 1;
                        }
                    }
                    _ => {}
                }
            }
            assert!(
                inside > 100 && outside > 100,
                "case {n}: {inside} in, {outside} out"
            );
        }
    }

    /// Decision 3: the shell is exactly the cells the triangles meet, and a
    /// triangle's pieces add up to it.
    #[test]
    fn the_shell_is_the_cells_the_triangles_meet() {
        let ball = sphere(1.0);
        let block = cuboid([0.5, 1.0, 1.5]);
        let step = ball.triangles.len() / 200;
        let cases: [(&PartShape, Pose, Vec<usize>); 2] = [
            (&ball, Pose::IDENTITY, (0..200).map(|i| i * step).collect()),
            (&block, tilted(), (0..block.triangles.len()).collect()),
        ];
        for (shape, pose, triangles) in cases {
            let grid = voxelise(&[at(0, shape, pose)], ALONE);
            let frame = frame_of(&grid);
            let cell = grid.cell_m;
            for t in triangles {
                let tri = shape.corners(t).map(|p| pose.apply(p));
                let mut pieces: Vec<(usize, f64)> = Vec::new();
                clip(&frame, &tri, &mut |c, a, _| pieces.push((c, a)));
                let want = norm(cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]))) / 2.0;
                let got: f64 = pieces.iter().map(|p| p.1).sum();
                assert!(
                    (got - want).abs() <= 1e-12 * want,
                    "triangle {t}: {got} of {want}"
                );
                let parry_tri = Triangle::new(vector(tri[0]), vector(tri[1]), vector(tri[2]));
                let meets = |c: usize, grow: f64| {
                    let [i, j, k] = coords(&grid, c);
                    let lo = [i, j, k].map(|x| x as f64);
                    let lo = add(grid.origin, scale(lo, cell));
                    let g = grow * cell;
                    let aabb = Aabb::new(vector(sub(lo, [g; 3])), vector(add(lo, [cell + g; 3])));
                    intersection_test_aabb_triangle(&aabb, &parry_tri)
                };
                for &(c, _) in &pieces {
                    assert!(meets(c, 1e-9), "triangle {t}: cell {c} is not met");
                }
                for c in 0..grid.len() {
                    if meets(c, -1e-9) {
                        assert!(
                            pieces.iter().any(|p| p.0 == c),
                            "triangle {t}: cell {c} has no piece"
                        );
                    }
                }
            }
        }
    }

    /// A quad in the plane `x[axis] = side·h`, wound to face `side`, inset
    /// by `inset` from each of its edges.
    fn face(axis: usize, side: f64, h: f64, inset: f64) -> PartShape {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let e = h - inset;
        let mut corners = Vec::new();
        for (a, b) in [(-e, -e), (e, -e), (e, e), (-e, e)] {
            let mut p = [0.0; 3];
            p[axis] = side * h;
            p[u] = a;
            p[v] = b;
            corners.push(p);
        }
        let triangles = if side > 0.0 {
            vec![[0, 1, 2], [0, 2, 3]]
        } else {
            vec![[0, 2, 1], [0, 3, 2]]
        };
        PartShape::new(corners, triangles).unwrap()
    }

    /// Decision 3: the shell is conservative, so a seam narrower than a cell
    /// between the faces of a box lets no air in: what is inside is
    /// shielded.
    #[test]
    fn a_seam_narrower_than_a_cell_does_not_leak() {
        let h = 1.0;
        let inner = cylinder(0.3, 1.0, 24);
        // The cell the box is voxelised at: its bounds are the closed box's.
        let cell = voxelise(&[at(0, &cuboid([h; 3]), Pose::IDENTITY)], VESSEL).cell_m;
        let inset = 0.4 * cell;
        let faces: Vec<(PartShape, Pose)> = (0..6)
            .map(|f| {
                (
                    face(f / 2, if f % 2 == 0 { 1.0 } else { -1.0 }, h, inset),
                    Pose::IDENTITY,
                )
            })
            .collect();
        let open_box = joined(&faces);
        let grid = voxelise(
            &[
                at(0, &open_box, Pose::IDENTITY),
                at(1, &inner, Pose::IDENTITY),
            ],
            VESSEL,
        );
        assert_eq!(grid.cell_m, cell);
        for c in 0..grid.len() {
            let [i, j, k] = coords(&grid, c);
            let centre = [i, j, k].map(|x| x as f64 + 0.5);
            let centre = add(grid.origin, scale(centre, cell));
            if centre.iter().all(|x| x.abs() < h - 2.0 * cell) {
                assert!(!grid.exterior[c], "cell {c} at {centre:?} is exterior");
            }
        }
        assert_eq!(exposure(&grid, 2)[1], Exposure::default());
    }

    /// Decision 3: a part and its mirror image have the same volume and
    /// surface, its faces mirrored.
    #[test]
    fn a_mirrored_part_is_its_mirror_image() {
        let shape = joined(&[
            (frustum(0.4, 0.1, -0.7, 0.9, 24), tilted()),
            (
                cuboid([0.3, 0.2, 0.5]),
                Pose {
                    position: [0.61, 0.13, -0.27],
                    ..Pose::IDENTITY
                },
            ),
        ]);
        let mirror = mirrored_x(&shape);
        for budget in [VESSEL, ALONE] {
            let a = voxelise(&[at(0, &shape, Pose::IDENTITY)], budget);
            let b = voxelise(&[at(0, &mirror, Pose::IDENTITY)], budget);
            assert!(
                close(volume(&b), volume(&a), 1e-9),
                "{} {}",
                volume(&a),
                volume(&b)
            );
            let (ea, eb) = (&exposure(&a, 1)[0], &exposure(&b, 1)[0]);
            assert!(close(eb.wetted_m2, ea.wetted_m2, 1e-9));
            for (f, g) in [1, 0, 2, 3, 4, 5].into_iter().enumerate() {
                assert!(
                    close(eb.faces_m2[f], ea.faces_m2[g], 1e-9),
                    "face {f}: {:?} {:?}",
                    ea.faces_m2,
                    eb.faces_m2
                );
            }
        }
    }

    /// Review Focus 4: an open sheet is voxelised as it is, its area counted
    /// once, and the air does not pass through it; a single triangle too.
    #[test]
    fn an_open_sheet_is_voxelised_and_counts_its_area_once() {
        let triangle = PartShape::new(
            vec![[0.1, -0.3, 0.2], [1.7, 0.4, -0.5], [-0.2, 1.1, 0.9]],
            vec![[0, 1, 2]],
        )
        .unwrap();
        for (shape, pose) in [
            (sheet(4.0, 1.0), Pose::IDENTITY),
            (sheet(4.0, 1.0), tilted()),
            (triangle.clone(), Pose::IDENTITY),
        ] {
            let want = shape.area_m2();
            for budget in [VESSEL, ALONE] {
                let grid = voxelise(&[at(0, &shape, pose)], budget);
                let a = wetted(&grid, 1);
                assert!(
                    close(a, want, 0.01),
                    "budget {budget}: wetted {a} of {want}"
                );
                // It encloses nothing, and the air is on both sides of it:
                // each piece faces as it is wound.
                assert_eq!(volume(&grid), 0.0, "budget {budget}");
                let n = pose.rotate(shape.normal(0));
                for x in &grid.surface {
                    assert!(norm(sub(x.normal, n)) < 1e-12, "{:?} {n:?}", x.normal);
                }
                // A flat shape is sized on its longest extent.
                if pose == Pose::IDENTITY && shape == sheet(4.0, 1.0) {
                    assert!(grid.cell_m <= 1.0001 * 4.0 / (budget as f64).cbrt());
                }
                // Points of the sheet are in cells the air does not take.
                let frame = frame_of(&grid);
                for s in 1..20 {
                    for r in 1..20 {
                        let [p, q, o] = shape.corners(0).map(|v| pose.apply(v));
                        let (s, r) = (s as f64 / 20.0, r as f64 / 20.0);
                        if s + r >= 1.0 {
                            continue;
                        }
                        let x = add(p, add(scale(sub(q, p), s), scale(sub(o, p), r)));
                        let c = frame.layer(0, x[0])
                            + frame.stride[1] * frame.layer(1, x[1])
                            + frame.stride[2] * frame.layer(2, x[2]);
                        assert!(!grid.exterior[c], "{x:?}");
                    }
                }
            }
        }
    }

    /// A latitude–longitude sphere of exactly `MAX_TRIANGLES_PER_PART`
    /// triangles: 512 segments, 255 bands between rings and a fan at each
    /// pole.
    fn largest_sphere() -> (Vec<V3>, Vec<[u32; 3]>) {
        let (segments, rings) = (512usize, 256usize);
        let mut vertices = vec![[0.0, -1.0, 0.0]];
        for k in 1..=rings {
            let theta = PI * k as f64 / (rings + 1) as f64;
            let (r, y) = (theta.sin(), -theta.cos());
            for j in 0..segments {
                let a = 2.0 * PI * j as f64 / segments as f64;
                vertices.push([r * a.cos(), y, r * a.sin()]);
            }
        }
        vertices.push([0.0, 1.0, 0.0]);
        let top = (vertices.len() - 1) as u32;
        let at = |k: usize, j: usize| (1 + (k - 1) * segments + j % segments) as u32;
        let mut triangles = Vec::new();
        for j in 0..segments {
            triangles.push([0, at(1, j + 1), at(1, j)]);
            triangles.push([top, at(rings, j), at(rings, j + 1)]);
        }
        for k in 1..rings {
            for j in 0..segments {
                let (a, b) = (at(k, j), at(k, j + 1));
                let (d, c) = (at(k + 1, j), at(k + 1, j + 1));
                triangles.push([a, d, c]);
                triangles.push([a, c, b]);
            }
        }
        (vertices, triangles)
    }

    /// Review Focus 4, Decision 19: what no peer may send is refused, what
    /// is degenerate is voxelised or left out, and the largest part allowed
    /// is voxelised; nothing panics.
    #[test]
    fn hostile_meshes_are_refused_or_bounded() {
        let ok = vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let tri = vec![[0u32, 1, 2]];
        let mut nan = ok.clone();
        nan[0][1] = f64::NAN;
        assert!(PartShape::new(nan, tri.clone()).is_err());
        let mut huge = ok.clone();
        huge[2][2] = 1e6;
        assert!(PartShape::new(huge, tri.clone()).is_err());
        assert!(PartShape::new(ok.clone(), vec![[0, 1, 7]]).is_err());

        let (vertices, mut triangles) = largest_sphere();
        assert_eq!(triangles.len(), MAX_TRIANGLES_PER_PART);
        triangles.push(triangles[0]);
        assert!(PartShape::new(vertices.clone(), triangles.clone()).is_err());
        triangles.pop();

        let one = PartShape::new(ok.clone(), tri.clone()).unwrap();
        let mut s = one.clone();
        let flat = Affine::from_trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0]);
        assert_eq!(flat.det(), 0.0);
        assert!(s.append(&one, &flat).is_err());
        let mut nan_entry = Affine::IDENTITY;
        nan_entry.m[0][1] = f64::NAN;
        assert!(s.append(&one, &nan_entry).is_err());
        assert_eq!(s, one);

        let line = vec![[0.0; 3], [1.0, 1.0, 1.0], [2.0, 2.0, 2.0]];
        let empty = PartShape::new(line, vec![[0, 1, 2], [2, 1, 0], [0, 0, 1]]).unwrap();
        assert!(empty.is_empty());
        let grid = voxelise(&[at(0, &empty, Pose::IDENTITY)], VESSEL);
        assert_eq!(grid.len(), 1);
        assert!(grid.surface.is_empty());

        let speck = cuboid([0.5e-12; 3]);
        let grid = voxelise(&[at(0, &speck, Pose::IDENTITY)], VESSEL);
        assert!(grid.len() <= VESSEL as usize);
        assert!(grid.fill.iter().all(|f| f.is_finite()));

        // A part built around `PartShape::new` with an index out of range is
        // left out, not a panic.
        let bad = PartShape {
            vertices: ok.clone(),
            triangles: vec![[0, 1, 9]],
        };
        let grid = voxelise(
            &[at(4, &bad, Pose::IDENTITY), at(5, &one, Pose::IDENTITY)],
            ALONE,
        );
        assert_eq!(grid.left_out, vec![4]);
        assert!(!grid.surface.is_empty());

        let largest = PartShape::new(vertices, triangles).unwrap();
        assert_eq!(largest.triangles.len(), MAX_TRIANGLES_PER_PART);
        let start = std::time::Instant::now();
        let grid = voxelise(&[at(0, &largest, Pose::IDENTITY)], VESSEL);
        eprintln!(
            "a sphere of {} triangles voxelised at {VESSEL} cells in {:?}",
            largest.triangles.len(),
            start.elapsed()
        );
        assert!(grid.len() <= VESSEL as usize);
        assert!(grid.left_out.is_empty());
        assert!(close(wetted(&grid, 1), largest.area_m2(), 0.01));
    }

    /// Decision 19: a part of many triangles that each span the grid is more
    /// work than the vessel's budget: it is left out whole, quickly and in
    /// bounded memory, and the rest of the vessel is voxelised as alone.
    #[test]
    fn a_part_past_the_work_budget_is_left_out() {
        let soup = soup(20_000, 10.0, 0x2545_f491_4f6c_dd1d);
        let ball = sphere(1.0);
        let start = std::time::Instant::now();
        let (grid, work) = voxelise_counted(
            &[at(0, &ball, Pose::IDENTITY), at(1, &soup, Pose::IDENTITY)],
            VESSEL,
            &Serial,
        );
        let took = start.elapsed();
        eprintln!("a soup of 20,000 grid-spanning triangles: left out in {took:?}, work {work}");
        assert_eq!(grid.left_out, vec![1]);
        assert!(work <= WORK_PER_CELL * grid.len() as u64);
        assert!(took.as_secs() < 30, "{took:?}");
        // What is left is the ball as it is alone (in the soup's grid).
        let a = wetted(&grid, 2);
        assert!(close(a, ball.area_m2(), 0.02), "wetted {a}");
        assert_eq!(exposure(&grid, 2)[1], Exposure::default());
    }

    /// A part of `n` random triangles with vertices in `[-half, half]³`,
    /// each spanning much of it.
    fn soup(n: u32, half: f64, seed: u64) -> PartShape {
        let mut rng = seed;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            ((rng >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0) * half
        };
        let vertices: Vec<V3> = (0..3 * n).map(|_| [next(), next(), next()]).collect();
        let triangles = (0..n).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect();
        PartShape::new(vertices, triangles).unwrap()
    }

    /// Decision 19: the work tried, given back or not, is bounded too: after
    /// twice the budget every later part is left out untried, so many parts
    /// over the budget end quickly; the parts before them are kept.
    #[test]
    fn many_parts_past_the_work_budget_end_quickly() {
        let ball = sphere(1.0);
        let soups: Vec<PartShape> = (0..64).map(|i| soup(4_000, 10.0, 0x9e37 + i)).collect();
        let mut parts = vec![at(0, &ball, Pose::IDENTITY)];
        parts.extend(
            soups
                .iter()
                .enumerate()
                .map(|(i, s)| at(i + 1, s, Pose::IDENTITY)),
        );
        let start = std::time::Instant::now();
        let grid = voxelise(&parts, VESSEL);
        let took = start.elapsed();
        eprintln!("64 parts of 4,000 grid-spanning triangles: {took:?}");
        assert_eq!(grid.left_out, (1..=64).collect::<Vec<u32>>());
        assert!(took.as_secs_f64() < 10.0, "{took:?}");
        assert!(close(wetted(&grid, 65), ball.area_m2(), 0.02));
    }

    /// Decision 19: a part left out does not size the vessel's grid: a
    /// vessel with one left out far away is voxelised as without it.
    #[test]
    fn a_far_part_left_out_does_not_size_the_grid() {
        let ball = sphere(1.0);
        let far = soup(20_000, 1000.0, 77);
        let with = voxelise(
            &[at(0, &ball, Pose::IDENTITY), at(1, &far, Pose::IDENTITY)],
            VESSEL,
        );
        let without = voxelise(&[at(0, &ball, Pose::IDENTITY)], VESSEL);
        assert_eq!(with.left_out, vec![1]);
        assert_eq!(
            Grid {
                left_out: Vec::new(),
                ..with
            },
            without
        );
    }

    /// AERO-3: where two parts' surfaces coincide (same-diameter parts
    /// overlapping along their axis, a part inside another of its radius,
    /// coplanar panels overlapping), the surface counts once: the vessel
    /// has its union's area.
    #[test]
    fn coincident_surfaces_count_once() {
        // A 64-gon of radius 1: its perimeter and area.
        let (perimeter, disc) = (128.0 * (PI / 64.0).sin(), 32.0 * (PI / 32.0).sin());
        let body = cylinder(1.0, 2.5, 64);
        let along = |y: f64| Pose {
            position: [0.0, y, 0.0],
            ..Pose::IDENTITY
        };
        for overlap in [0.1, 0.5, 1.0] {
            let d = (2.5 - overlap) / 2.0;
            let grid = voxelise(&[at(0, &body, along(-d)), at(1, &body, along(d))], VESSEL);
            let want = perimeter * (5.0 - overlap) + 2.0 * disc;
            let a = wetted(&grid, 2);
            assert!(
                close(a, want, 0.01),
                "overlap {overlap}: wetted {a}, union {want}"
            );
        }

        let outer = cylinder(1.0, 4.0, 64);
        let inner = cylinder(1.0, 2.0, 64);
        let grid = voxelise(
            &[at(0, &outer, Pose::IDENTITY), at(1, &inner, Pose::IDENTITY)],
            VESSEL,
        );
        let want = perimeter * 4.0 + 2.0 * disc;
        let a = wetted(&grid, 2);
        assert!(
            close(a, want, 0.01),
            "inner of the same radius: wetted {a}, union {want}"
        );

        let panel = plate(4.0, 1.0, 0.05);
        let aside = Pose {
            position: [-2.0, 0.0, 0.0],
            ..Pose::IDENTITY
        };
        for budget in [VESSEL, ALONE] {
            let grid = voxelise(
                &[at(0, &panel, Pose::IDENTITY), at(1, &panel, aside)],
                budget,
            );
            let want = 2.0 * (6.0 * 1.0 + 6.0 * 0.05 + 1.0 * 0.05);
            let a = wetted(&grid, 2);
            assert!(
                close(a, want, 0.01),
                "budget {budget}: panels {a}, union {want}"
            );
        }
    }

    /// Decision 19: the work budget leaves a wide margin over realistic
    /// meshes: the largest part allowed alone, and a dense stack of parts.
    #[test]
    fn the_work_of_a_dense_vessel_is_well_inside_its_budget() {
        let (vertices, triangles) = largest_sphere();
        let largest = PartShape::new(vertices, triangles).unwrap();
        let (grid, work) = voxelise_counted(&[at(0, &largest, Pose::IDENTITY)], ALONE, &Serial);
        let per_cell = work as f64 / grid.len() as f64;
        eprintln!("largest part alone: {per_cell:.1} a cell");
        assert!(grid.left_out.is_empty());
        assert!(per_cell * 2.5 <= WORK_PER_CELL as f64, "{per_cell}");

        let shapes: Vec<PartShape> = (0..16)
            .map(|i| match i % 4 {
                0 => cylinder(1.25, 2.0, 1024),
                1 => frustum(1.25, 0.625, -1.0, 1.0, 512),
                2 => sphere(0.9),
                _ => joined(&[
                    (cylinder(1.25, 2.0, 256), Pose::IDENTITY),
                    (
                        plate(3.0, 1.5, 0.08),
                        Pose {
                            position: [-1.25, 0.0, 0.0],
                            ..Pose::IDENTITY
                        },
                    ),
                ]),
            })
            .collect();
        let parts: Vec<VoxelPart> = shapes
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let pose = Pose {
                    position: [0.0, 2.0 * i as f64, 0.0],
                    ..Pose::IDENTITY
                };
                at(i, s, pose)
            })
            .collect();
        let triangles: usize = shapes.iter().map(|s| s.triangles.len()).sum();
        let (grid, work) = voxelise_counted(&parts, VESSEL, &Serial);
        let per_cell = work as f64 / grid.len() as f64;
        eprintln!("a stack of 16 parts, {triangles} triangles: {per_cell:.1} a cell");
        assert!(grid.left_out.is_empty());
        assert!(per_cell * 10.0 <= WORK_PER_CELL as f64, "{per_cell}");
    }

    /// Decision 3, the departure from FAR's faces (audit item 3): a closed
    /// body alone presents exactly its triangles' area.
    #[test]
    fn wetted_area_is_the_triangles_area() {
        let cube = cuboid([0.5; 3]);
        for budget in [VESSEL, ALONE] {
            let grid = voxelise(&[at(0, &cube, Pose::IDENTITY)], budget);
            let a: f64 = grid.surface.iter().map(|x| x.area_m2).sum();
            assert!(close(a, cube.area_m2(), 1e-9), "budget {budget}: {a}");
        }
    }
}
