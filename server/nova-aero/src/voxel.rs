//! A vessel's shape as voxels (design Decision 3; AERO-2): FAR's shell and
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
//! A shell cell next to the air has its volume fraction from lines through
//! it, inside by the parity of the triangles they cross; every other cell
//! the air does not reach is full. The surface is measured from the
//! triangles themselves, not from the cells: each piece of a triangle in a
//! cell counts its exact area when the air is found within three cells along
//! its normal, so a panel thinner than a cell keeps its whole area, and a
//! part inside a fairing, or a face pressed against another part, presents
//! nothing.

use crate::geometry::{add, cross, norm, scale, sub, PartShape, Pose, V3};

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
}

/// The lines per cell along each of the two axes across a line's axis.
const LATTICE: usize = 4;
/// How many shell cells a piece of surface looks across for the air.
const REACH: usize = 3;
/// How far outside a run of shell cells, in cells, a crossing still counts
/// as in it (a face lying on a cell plane, found a rounding below it).
const RUN_SLACK: f64 = 1e-9;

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

    /// The cell next to `cell` across `face` (+x, −x, +y, −y, +z, −z), or
    /// `None` outside the grid.
    fn neighbour(&self, cell: usize, face: usize) -> Option<usize> {
        neighbour(self.dims, cell, face)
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
#[derive(Clone, Copy)]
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
}

/// One piece of a triangle in one cell.
#[derive(Clone, Copy, Debug)]
struct Fragment {
    cell: u32,
    /// The part's place in `parts`.
    slot: u32,
    triangle: u32,
    area: f64,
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
}

/// Voxelise `parts` on a budget of `budget` cells, padding included
/// (Decision 3: 250,000 for a vessel with a command part, 20,000 otherwise
/// and for a part alone).
///
/// The cell edge starts at `cbrt(bounding-box volume / budget)` and grows by
/// 1 % at a time while the padded grid would exceed the budget, so the grid
/// never has more cells than the budget. The grid is centred on the
/// vertices' bounds, so it has at least one cell of padding on every side
/// and a shape and its mirror image lie alike in their grids (no result
/// depends on which way the vessel faces along an axis). A part with no
/// triangles, or whose placed vertices are not finite, is left out; with
/// none at all the grid is one exterior cell.
pub fn voxelise(parts: &[VoxelPart], budget: u32) -> Grid {
    // 1. Every part's vertices in the vessel frame.
    let placed: Vec<Placed> = parts
        .iter()
        .filter(|p| !p.shape.is_empty())
        .map(|p| Placed {
            index: p.index as u32,
            vertices: p.shape.vertices.iter().map(|v| p.pose.apply(*v)).collect(),
            triangles: &p.shape.triangles,
        })
        .filter(|p| p.vertices.iter().flatten().all(|c| c.is_finite()))
        .collect();
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &placed {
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
    if placed.is_empty() {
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
    let mut origin = [0.0; 3];
    for a in 0..3 {
        origin[a] = (lo[a] + hi[a]) / 2.0 - dims[a] as f64 * cell / 2.0;
    }
    let frame = Frame {
        origin,
        cell,
        dims,
        stride: [1, dims[0], dims[0] * dims[1]],
    };
    let total = dims[0] * dims[1] * dims[2];

    // 2. The shell: every triangle clipped into the cells it crosses.
    let mut fragments: Vec<Fragment> = Vec::new();
    for (slot, p) in placed.iter().enumerate() {
        for t in 0..p.triangles.len() {
            clip(&frame, &p.corners(t), &mut |cell, area| {
                fragments.push(Fragment {
                    cell: cell as u32,
                    slot: slot as u32,
                    triangle: t as u32,
                    area,
                })
            });
        }
    }
    let mut shell = vec![false; total];
    for f in &fragments {
        shell[f.cell as usize] = true;
    }

    // 3. The exterior: a flood from the padding over cells that are not shell.
    let exterior = flood_exterior(dims, &shell);

    // 5 (first, as the fill does not need it). Owners of the shell cells: the
    // part with the most area in each, ties to the lower index.
    let mut owner = vec![u32::MAX; total];
    {
        let mut best = vec![0.0f64; total];
        let mut sum = vec![0.0f64; total];
        let mut touched: Vec<usize> = Vec::new();
        let mut start = 0;
        while start < fragments.len() {
            let slot = fragments[start].slot;
            let mut end = start;
            while end < fragments.len() && fragments[end].slot == slot {
                let c = fragments[end].cell as usize;
                if sum[c] == 0.0 {
                    touched.push(c);
                }
                sum[c] += fragments[end].area;
                end += 1;
            }
            let index = placed[slot as usize].index;
            for &c in &touched {
                let a = sum[c];
                sum[c] = 0.0;
                if owner[c] == u32::MAX || a > best[c] || (a == best[c] && index < owner[c]) {
                    best[c] = a;
                    owner[c] = index;
                }
            }
            touched.clear();
            start = end;
        }
    }
    // Cells inside the shell: the nearest shell cell's owner.
    spread_owners(dims, &shell, &exterior, &mut owner);

    // 4. The fill.
    let boundary: Vec<bool> = (0..total)
        .map(|c| shell[c] && (0..6).any(|f| neighbour(dims, c, f).is_some_and(|n| exterior[n])))
        .collect();
    let mut inside_len = vec![0.0f64; total];
    for w in 0..3 {
        fill_axis(
            &frame,
            &placed,
            &shell,
            &exterior,
            &boundary,
            w,
            &mut inside_len,
        );
    }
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

    let mut grid = Grid {
        cell_m: cell,
        origin,
        dims,
        fill,
        owner,
        exterior,
        surface: Vec::new(),
    };

    // 6. The surface: each piece of a triangle whose air is within reach.
    let mut surface = Vec::new();
    let mut last: Option<(u32, u32, V3)> = None;
    for f in &fragments {
        let normal = match last {
            Some((s, t, n)) if s == f.slot && t == f.triangle => n,
            _ => {
                let [a, b, c] = placed[f.slot as usize].corners(f.triangle as usize);
                let n = crate::geometry::unit(cross(sub(b, a), sub(c, a)));
                last = Some((f.slot, f.triangle, n));
                n
            }
        };
        let mut axis = 0;
        for a in 1..3 {
            if normal[a].abs() > normal[axis].abs() {
                axis = a;
            }
        }
        let up = air_along(&grid, &shell, f.cell as usize, 2 * axis);
        let down = air_along(&grid, &shell, f.cell as usize, 2 * axis + 1);
        if !(up || down) {
            continue;
        }
        let normal = if up && !down && normal[axis] < 0.0 || down && !up && normal[axis] > 0.0 {
            scale(normal, -1.0)
        } else {
            normal
        };
        surface.push(Crossing {
            cell: f.cell,
            part: placed[f.slot as usize].index,
            area_m2: f.area,
            normal,
        });
    }
    grid.surface = surface;
    grid
}

/// Whether, walking from `cell` across `face` over at most [`REACH`] shell
/// cells, the first cell that is not shell is exterior.
fn air_along(grid: &Grid, shell: &[bool], cell: usize, face: usize) -> bool {
    let mut c = cell;
    for _ in 0..REACH {
        let Some(n) = grid.neighbour(c, face) else {
            return true;
        };
        if !shell[n] {
            return grid.exterior[n];
        }
        c = n;
    }
    false
}

/// Clips `triangle` exactly into the cells it crosses, along x, then y,
/// then z (Sutherland–Hodgman), calling `emit(cell, area)` for each piece of
/// positive area.
fn clip(frame: &Frame, triangle: &[V3; 3], emit: &mut dyn FnMut(usize, f64)) {
    layers(frame, triangle, 0, &mut |i, px| {
        layers(frame, px, 1, &mut |j, py| {
            layers(frame, py, 2, &mut |k, pz| {
                let area = polygon_area(pz);
                if area > 0.0 {
                    emit(i + frame.stride[1] * j + frame.stride[2] * k, area);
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

/// A line of the lattice meeting a triangle.
#[derive(Clone, Copy)]
struct Hit {
    line: u32,
    /// Where, in cells from the grid's origin along the line.
    s: f64,
    part: u32,
    slot: u32,
    triangle: u32,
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

/// Adds, for every shell cell next to the air, the length of each lattice
/// line along axis `w` through it that is inside the shape, in cells.
fn fill_axis(
    frame: &Frame,
    placed: &[Placed],
    shell: &[bool],
    exterior: &[bool],
    boundary: &[bool],
    w: usize,
    inside_len: &mut [f64],
) {
    let (u, v) = ((w + 1) % 3, (w + 2) % 3);
    let [su, sv, sw] = [frame.stride[u], frame.stride[v], frame.stride[w]];
    let (nu, nv, nw) = (frame.dims[u], frame.dims[v], frame.dims[w]);
    let (lu_count, lv_count) = (nu * LATTICE, nv * LATTICE);
    // The rows (cells along w) that hold a cell next to the air.
    let mut live = vec![false; nu * nv];
    for (c, &b) in boundary.iter().enumerate() {
        if b {
            let iu = (c / su) % nu;
            let iv = (c / sv) % nv;
            live[iu + nu * iv] = true;
        }
    }
    let lines = |lo: f64, hi: f64, a: usize, count: usize| -> (usize, usize) {
        let to = |x: f64| (x - frame.origin[a]) / frame.cell * LATTICE as f64 - 0.5;
        let first = to(lo).floor().max(0.0);
        let last = (to(hi).ceil() + 1.0).min(count as f64 - 1.0);
        if first.partial_cmp(&last) == Some(std::cmp::Ordering::Greater) || last < 0.0 {
            return (1, 0);
        }
        (first as usize, last as usize)
    };

    let mut hits: Vec<Hit> = Vec::new();
    for (slot, p) in placed.iter().enumerate() {
        for t in 0..p.triangles.len() {
            let [a, b, c] = p.corners(t);
            let (pa, pb, pc) = ([a[u], a[v]], [b[u], b[v]], [c[u], c[v]]);
            let (u0, u1) = lines(
                a[u].min(b[u]).min(c[u]),
                a[u].max(b[u]).max(c[u]),
                u,
                lu_count,
            );
            let (v0, v1) = lines(
                a[v].min(b[v]).min(c[v]),
                a[v].max(b[v]).max(c[v]),
                v,
                lv_count,
            );
            for lv in v0..=v1 {
                for lu in u0..=u1 {
                    if !live[lu / LATTICE + nu * (lv / LATTICE)] {
                        continue;
                    }
                    let x = [frame.line(u, lu), frame.line(v, lv)];
                    let (ea, sa) = edge(pb, pc, x); // opposite a
                    let (eb, sb) = edge(pc, pa, x); // opposite b
                    let (ec, sc) = edge(pa, pb, x); // opposite c
                    if sa == 0 || sa != sb || sb != sc {
                        continue;
                    }
                    let d = ea + eb + ec;
                    if d == 0.0 || !d.is_finite() {
                        continue;
                    }
                    let along = (ea * a[w] + eb * b[w] + ec * c[w]) / d;
                    let along = along.clamp(a[w].min(b[w]).min(c[w]), a[w].max(b[w]).max(c[w]));
                    hits.push(Hit {
                        line: (lu + lu_count * lv) as u32,
                        s: (along - frame.origin[w]) / frame.cell,
                        part: p.index,
                        slot: slot as u32,
                        triangle: t as u32,
                    });
                }
            }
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

    let mut next = 0;
    for lv in 0..lv_count {
        for lu in 0..lu_count {
            let (iu, iv) = (lu / LATTICE, lv / LATTICE);
            let line = (lu + lu_count * lv) as u32;
            let from = next;
            while next < hits.len() && hits[next].line == line {
                next += 1;
            }
            if !live[iu + nu * iv] {
                continue;
            }
            let base = iu * su + iv * sv;
            walk_line(
                &hits[from..next],
                |k| base + k * sw,
                nw,
                shell,
                exterior,
                boundary,
                inside_len,
            );
        }
    }
}

/// Along one line: each maximal run of shell cells is bounded by cells of
/// known state; inside within the run is the parity of the crossings from
/// the state before it, and a run whose parity does not end in the state
/// after it is solved from both ends, a point inside only where both say
/// so. Adds the inside length of each cell next to the air.
fn walk_line(
    hits: &[Hit],
    cell: impl Fn(usize) -> usize,
    n: usize,
    shell: &[bool],
    exterior: &[bool],
    boundary: &[bool],
    inside_len: &mut [f64],
) {
    let mut k = 0;
    let mut next = 0;
    while k < n {
        if !shell[cell(k)] {
            k += 1;
            continue;
        }
        let k0 = k;
        while k < n && shell[cell(k)] {
            k += 1;
        }
        let k1 = k; // the run is cells k0..k1
                    // The padding is never shell, so both bounds are inside the grid.
        let before = k0 > 0 && !exterior[cell(k0 - 1)];
        let after = k1 < n && !exterior[cell(k1)];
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
        let m = run.len();
        let consistent = (before ^ (m % 2 == 1)) == after;
        for j in 0..=m {
            let a = if j == 0 {
                lo
            } else {
                run[j - 1].s.clamp(lo, hi)
            };
            let b = if j == m { hi } else { run[j].s.clamp(lo, hi) };
            let forward = before ^ (j % 2 == 1);
            let inside = forward && (consistent || after ^ ((m - j) % 2 == 1));
            if !inside || b <= a {
                continue;
            }
            let first = (a.floor() as usize).max(k0);
            let last = (b.ceil() as usize).min(k1);
            for kk in first..last {
                let c = cell(kk);
                if boundary[c] {
                    let len = b.min(kk as f64 + 1.0) - a.max(kk as f64);
                    if len > 0.0 {
                        inside_len[c] += len;
                    }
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

    /// AERO-2: a sphere's voxels hold its volume, and its exposed surface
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

    /// AERO-2: a cylinder's and a box's wetted areas, ends included, also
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

    /// AERO-2, Decision 3: a fin much thinner than the cells of the vessel it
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

    /// AERO-2: a part wholly inside another meets no air, and changes
    /// neither the cross-section nor the outer part's exposure.
    #[test]
    fn a_part_inside_another_is_shielded() {
        let outer = cylinder(1.0, 4.0, 48);
        let inner = cylinder(0.5, 2.0, 48);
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
                clip(&frame, &tri, &mut |c, a| pieces.push((c, a)));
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
                for x in &grid.surface {
                    assert!(!grid.exterior[x.cell as usize]);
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
        assert!(close(wetted(&grid, 1), largest.area_m2(), 0.01));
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
