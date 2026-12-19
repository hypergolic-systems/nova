//! The area distribution along a vessel, its slender-body wave drag (AERO-8)
//! and FAR's subsonic pressure and base drag around it (AERO-7; study §2,
//! §3.3–§3.6).
//!
//! The vessel's voxels are cut into slices one cell thick across its main
//! axis, nose first. Each slice has its area, centroid and flatness, and its
//! share among the parts (Decision 8). Wave drag is the von Kármán
//! slender-body integral over the faired (AERO-1) and smoothed area
//! distribution: of the normal cuts at Mach 1, of the oblique Mach-plane cuts
//! above it.
//!
//! Everything here reads only the grid's fields (`fill` through
//! [`Grid::solid`], `owner`, `surface`), never the triangles it was filled from.

use crate::curve::{MachCurve, MACH_KNOTS};
use crate::flow::{smoothstep, stagnation_pressure_coefficient, ADIABATIC_INDEX_AIR};
use crate::fork::{self, ForkJoin, Serial};
use crate::geometry::V3;
use crate::voxel::{Exposure, Grid};
use std::f64::consts::PI;

/// The Gaussian smoothing's standard deviation, as a fraction of the length
/// (study §2.2 step 4, FAR's default), for the sections and for every cut
/// wave drag is taken from. It is deliberate forgiveness, FAR's tuning: a
/// craft is treated as if it were well faired, so the joints and steps
/// between parts cost little while a blunt nose or a bare base still costs
/// much. It takes about 12 % off a Sears–Haack body's drag against the
/// closed form.
const SIGMA_OF_LENGTH: f64 = 0.015;
/// The kernel's half-width, in standard deviations.
const KERNEL_SIGMAS: f64 = 3.0;
/// The roll angles of the oblique cuts: θ = kπ/4.
const ROLLS: usize = 8;
/// The Mach number up to which wave drag is the oblique cuts' own, and the
/// span over which it is blended to the Newtonian drag after it.
const OBLIQUE_UP_TO: f64 = 3.0;
const BLEND_OVER: f64 = 7.0;
/// The highest Mach number oblique cuts are taken at: the last knot whose
/// blend weight is below 1 (Mach 7). [`wave_drag_m2`] holds any higher Mach
/// to it, which also bounds how far a cut can lean.
pub const MAX_WAVE_MACH: f64 = 7.0;

/// FAR's greatest flatness (study §10.5).
pub const MAX_FLATNESS: f64 = 10.0;
/// FAR's subsonic body skin friction is `Cf·FF·S_wet/N` with `N` the slice
/// count (study §3.2), a magnitude players know but one that changes with the
/// voxel resolution. Nova divides by this fixed count instead, a typical FAR
/// slice count for stock craft (audit row 1; Task 13a sets the final value
/// against FAR).
pub const SUBSONIC_SKIN_DIVISOR: f64 = 100.0;
/// FAR's subsonic pressure drag: `0.325·H·φ·λ` (study §3.5).
const SUBSONIC_PRESSURE: f64 = 0.325;
/// FAR's base-pressure coefficient: the base term is `0.21·ΔA` (study §3.5).
const BASE_PRESSURE: f64 = 0.21;
/// The share of the base term below the critical Mach (study §3.5).
const SUBSONIC_BASE_SHARE: f64 = 0.2;
/// FAR scales the base term of a slice whose area changes by less than
/// `ΔA_max = min(0.1·min(A_{i±1}), 0.01 L)` by `|ΔA/ΔA_max|` (study §3.5).
/// FAR's `ΔA` is the change across one slice, which shrinks with the cell
/// size and so makes a gentle taper's base drag depend on the resolution;
/// Nova takes the change over a slice of `L / BASE_CLAMP_SLICES` instead,
/// FAR's typical slice count for stock craft, the same at any resolution
/// (Decision 0).
pub(crate) const BASE_CLAMP_SLICES: f64 = 100.0;
/// The subsonic pressure is held to Mach 1 and gone at this Mach, where the
/// supersonic pressure carries the drag (FAR replaces its subsonic value by
/// its sonic one).
const SUBSONIC_FADE_TO: f64 = 1.2;
/// A slice faces the flow, for the stagnation bound, where its smoothed
/// faired area grows by more than this share of the largest area per length
/// of body: noise in a straight body's area is not a face.
const FACING_SLOPE: f64 = 0.01;
/// The first slice of a body holds a face (for the separation proxy) when
/// it is less full than the second and the second is at least this full
/// against the third: the body does not go on growing behind it, as it does
/// behind a cone's or an ogive's tip.
const FACE_FULL: f64 = 0.9;

/// The slices of a vessel across its main axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Sections {
    /// The vessel-frame axis the slices are cut across (0 X, 1 Y, 2 Z).
    pub axis: usize,
    /// Whether slice 0 is at the +axis end (the nose); [`sections`] always
    /// cuts them so.
    pub forward: bool,
    /// The slices' thickness, the grid's cell edge.
    pub dx: f64,
    /// The coordinate along `axis` of slice 0's middle; slice `i`'s is
    /// `x0 − i·dx`.
    pub x0: f64,
    /// Each slice's cross-sectional area, m².
    pub area: Vec<f64>,
    /// The area as the air sees it for axial drag, the craft faired
    /// ([`faired_area`], AERO-1): every dip below both the area ahead and
    /// the area behind filled. Wave, pressure, base and Newtonian drag and
    /// the critical Mach are built on it; the centroids, flatness, shares
    /// and every term across the axis stay on [`Sections::area`].
    pub faired: Vec<f64>,
    /// The area smoothed (two Gaussian passes of σ = 0.015 L, the end values
    /// held outside both ends).
    pub smoothed: Vec<f64>,
    /// `dA/ds` of the smoothed area, `s` measured nose to tail, m²/m.
    pub d1: Vec<f64>,
    /// `d²A/ds²` of the smoothed area, smoothed once more (ends held).
    pub d2: Vec<f64>,
    /// Each slice's centroid in the vessel frame (an empty slice's lies on
    /// the solid's centroid line).
    pub centroid: Vec<V3>,
    /// FAR's flatness `(λ_max/λ_min)^¼` of the slice's central second
    /// moments of area (audit row 4: √2 for a section twice as wide as it is
    /// deep), at most [`MAX_FLATNESS`]; 1 for a round or empty slice.
    pub flatness: Vec<f64>,
    /// The normal of a flat section: the unit direction the slice is
    /// thinnest in (the λ_min principal axis), across `axis`; the first axis
    /// across it for a round or empty slice.
    pub flat_normal: Vec<V3>,
    /// The parts' weights in each slice, by part index ascending, summing to
    /// 1 (empty for a slice that holds nothing).
    pub share: Vec<Vec<(u32, f64)>>,
    /// The solid's extent along `axis`: slices times `dx`.
    pub length_m: f64,
    pub max_area_m2: f64,
}

/// Where the solid is: its main axis and the range of layer indices along
/// it, nose (highest) first.
struct Span {
    axis: usize,
    lo: usize,
    hi: usize,
    /// The solid's centroid, vessel frame.
    centroid: V3,
}

pub(crate) fn coords(grid: &Grid, cell: usize) -> [usize; 3] {
    let [nx, ny, _] = grid.dims;
    [cell % nx, (cell / nx) % ny, cell / (nx * ny)]
}

pub(crate) fn centre(grid: &Grid, ijk: [usize; 3]) -> V3 {
    let mut p = [0.0; 3];
    for a in 0..3 {
        p[a] = grid.origin[a] + (ijk[a] as f64 + 0.5) * grid.cell_m;
    }
    p
}

/// The grid axis the solid is longest along (ties to Y, then X, then Z);
/// Y with no solid. The main axis of a part by itself, and of a vessel
/// whose parts give no other ([`crate::model`]).
pub fn longest_axis(grid: &Grid) -> usize {
    let mut lo = [usize::MAX; 3];
    let mut hi = [0usize; 3];
    let mut any = false;
    for c in 0..grid.len() {
        if grid.solid(c) <= 0.0 {
            continue;
        }
        any = true;
        let ijk = coords(grid, c);
        for a in 0..3 {
            lo[a] = lo[a].min(ijk[a]);
            hi[a] = hi[a].max(ijk[a]);
        }
    }
    if !any {
        return 1;
    }
    let extent = |a: usize| hi[a] - lo[a];
    let mut axis = 1;
    for a in [0, 2] {
        if extent(a) > extent(axis) {
            axis = a;
        }
    }
    axis
}

/// The solid's layers along grid axis `axis` (0 X, 1 Y, 2 Z); `None` with
/// no solid.
fn span(grid: &Grid, axis: usize) -> Option<Span> {
    let mut lo = [usize::MAX; 3];
    let mut hi = [0usize; 3];
    let mut mass = 0.0;
    let mut moment = [0.0; 3];
    for c in 0..grid.len() {
        let s = grid.solid(c);
        if s <= 0.0 {
            continue;
        }
        let ijk = coords(grid, c);
        let p = centre(grid, ijk);
        for a in 0..3 {
            lo[a] = lo[a].min(ijk[a]);
            hi[a] = hi[a].max(ijk[a]);
            moment[a] += s * p[a];
        }
        mass += s;
    }
    if mass <= 0.0 {
        return None;
    }
    Some(Span {
        axis,
        lo: lo[axis],
        hi: hi[axis],
        centroid: [moment[0] / mass, moment[1] / mass, moment[2] / mass],
    })
}

/// A normalised Gaussian kernel of standard deviation `sigma` (in samples),
/// half-width `ceil(3σ)`; `[1]` for no width.
fn kernel(sigma: f64) -> Vec<f64> {
    if !(sigma > 0.0 && sigma.is_finite()) {
        return vec![1.0];
    }
    let m = (KERNEL_SIGMAS * sigma).ceil() as usize;
    let w: Vec<f64> = (0..=m)
        .map(|n| (-(n as f64).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let total = w[0] + 2.0 * w[1..].iter().sum::<f64>();
    w.iter().map(|x| x / total).collect()
}

/// One pass of the symmetric kernel `k` (from its middle out) over `v`, the
/// samples before the first being `left` and after the last `right`.
fn smooth(v: &[f64], k: &[f64], left: f64, right: f64) -> Vec<f64> {
    let n = v.len() as isize;
    let at = |i: isize| {
        if i < 0 {
            left
        } else if i >= n {
            right
        } else {
            v[i as usize]
        }
    };
    (0..n)
        .map(|i| {
            let mut sum = k[0] * at(i);
            for (j, w) in k.iter().enumerate().skip(1) {
                let j = j as isize;
                sum += w * (at(i - j) + at(i + j));
            }
            sum
        })
        .collect()
}

/// Central first and second differences of `v` at spacing `dx`, with the
/// same outside values as [`smooth`].
fn differences(v: &[f64], dx: f64, left: f64, right: f64) -> (Vec<f64>, Vec<f64>) {
    let n = v.len();
    let at = |i: isize| {
        if i < 0 {
            left
        } else if i as usize >= n {
            right
        } else {
            v[i as usize]
        }
    };
    let mut d1 = Vec::with_capacity(n);
    let mut d2 = Vec::with_capacity(n);
    for i in 0..n as isize {
        d1.push((at(i + 1) - at(i - 1)) / (2.0 * dx));
        d2.push((at(i + 1) - 2.0 * at(i) + at(i - 1)) / (dx * dx));
    }
    (d1, d2)
}

/// The sections' kernel for a body of `length` cut at `dx`.
fn kernel_for(length: f64, dx: f64) -> Vec<f64> {
    kernel(SIGMA_OF_LENGTH * length / dx)
}

/// The area distribution as the air sees it for axial drag, the craft
/// treated as if it were well faired (AERO-1): `A_f(i) = min(max_{j≤i}
/// A(j), max_{j≥i} A(j))`. A dip below both the area ahead and the area
/// behind (a narrower tank between two wider ones) is filled, as a fairing
/// at the full diameter would fill it; bumps, noses and bases are left as
/// they are.
pub fn faired_area(area: &[f64]) -> Vec<f64> {
    let n = area.len();
    let mut ahead = Vec::with_capacity(n);
    let mut m = f64::NEG_INFINITY;
    for &a in area {
        m = m.max(a);
        ahead.push(m);
    }
    let mut out = vec![0.0; n];
    let mut m = f64::NEG_INFINITY;
    for i in (0..n).rev() {
        m = m.max(area[i]);
        out[i] = ahead[i].min(m);
    }
    out
}

/// The faired area ([`Sections::faired`]) along the flow, padded with no
/// area ahead of and behind the body (as a wave cut is) and smoothed as
/// [`sections`] smooths the area. A blunt face is then the smoothed step
/// from no area to the body's, whatever share of its first slice the voxels
/// fill: an end slice less full than its neighbour is taken as the
/// neighbour's section over the filled share of the slice (the face inside
/// it), the same volume. Each slice is cut into at least four samples, and
/// enough that the smoothing's σ spans four, so that a face is smoothed to
/// the same profile at any cell size.
pub(crate) struct Axial {
    /// Samples per slice.
    pub(crate) per_slice: usize,
    /// The samples' spacing, the slice's over `per_slice`.
    pub(crate) dx: f64,
    /// Samples of padding ahead of the first slice.
    pub(crate) pad: usize,
    /// The body's length with its end faces placed inside their slices
    /// (not the whole of each end slice), for the smoothing's σ and the
    /// fineness.
    length: f64,
    /// The smoothed area at every sample.
    pub(crate) area: Vec<f64>,
}

impl Axial {
    /// The slice (along the flow, `0..n`) a sample counts to: samples
    /// outside the body count to its end slices.
    pub(crate) fn slice(&self, e: usize, n: usize) -> usize {
        (e.saturating_sub(self.pad) / self.per_slice).min(n - 1)
    }
}

pub(crate) fn axial_area(s: &Sections, forward: bool) -> Axial {
    let body = body_samples(s, forward);
    let k = kernel_for(body.length, body.dx);
    let pad = 3 * k.len() + 1;
    let mut padded = vec![0.0; pad];
    padded.extend_from_slice(&body.area);
    padded.extend(vec![0.0; pad]);
    let (area, _, _) = far_smooth(&padded, &k, body.dx);
    Axial {
        per_slice: body.per_slice,
        dx: body.dx,
        pad,
        length: body.length,
        area,
    }
}

/// The faired area along the flow, cut into samples as [`Axial`] describes
/// (an end slice less full than its neighbour taken as the neighbour's
/// section over its filled share), neither padded nor smoothed.
struct BodySamples {
    per_slice: usize,
    dx: f64,
    /// The body's length with its end faces placed inside their slices.
    length: f64,
    area: Vec<f64>,
}

fn body_samples(s: &Sections, forward: bool) -> BodySamples {
    let along: Vec<f64> = if forward {
        s.faired.iter().map(|a| a.max(0.0)).collect()
    } else {
        s.faired.iter().rev().map(|a| a.max(0.0)).collect()
    };
    let n = along.len();
    // The empty share of an end slice less full than its neighbour: the
    // face is inside it, the neighbour's section over the filled share.
    let empty_share = |end: usize, inner: usize| -> f64 {
        let (a, full) = (along[end], along[inner]);
        if n >= 2 && full > a && full > 0.0 {
            1.0 - a / full
        } else {
            0.0
        }
    };
    let (front, back) = if n >= 2 {
        (empty_share(0, 1), empty_share(n - 1, n - 2))
    } else {
        (0.0, 0.0)
    };
    let length = (s.length_m - (front + back) * s.dx).max(s.dx.min(s.length_m));
    let sigma = SIGMA_OF_LENGTH * length;
    let per_slice = if sigma > 0.0 && s.dx > 0.0 {
        ((4.0 * s.dx / sigma).ceil() as usize).clamp(4, 64)
    } else {
        4
    };
    let dx = s.dx / per_slice as f64;
    let mut area = Vec::with_capacity(n * per_slice);
    for (j, &a) in along.iter().enumerate() {
        let start = area.len();
        area.extend(std::iter::repeat_n(a, per_slice));
        let (empty, full, at_front) = if j == 0 && front > 0.0 {
            (front, along[1], true)
        } else if j + 1 == n && back > 0.0 {
            (back, along[n - 2], false)
        } else {
            continue;
        };
        let empty = empty * per_slice as f64;
        let samples = &mut area[start..];
        for (q, x) in samples.iter_mut().enumerate() {
            // How much of this sample is empty.
            let e = (empty - q as f64).clamp(0.0, 1.0);
            *x = full * (1.0 - e);
        }
        if !at_front {
            samples.reverse();
        }
    }
    BodySamples {
        per_slice,
        dx,
        length,
        area,
    }
}

/// FAR's smoothing of an area distribution (study §2.2 step 4): two passes
/// of `k` on the area, central differences, one pass on A″, each holding the
/// end values outside both ends. Returns the smoothed area, A′ and A″.
fn far_smooth(area: &[f64], k: &[f64], dx: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    if area.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let ends = |v: &[f64]| (v[0], v[v.len() - 1]);
    let (l0, r0) = ends(area);
    let smoothed = smooth(&smooth(area, k, l0, r0), k, l0, r0);
    let (l1, r1) = ends(&smoothed);
    let (d1, d2) = differences(&smoothed, dx, l1, r1);
    let (l2, r2) = ends(&d2);
    let d2 = smooth(&d2, k, l2, r2);
    (smoothed, d1, d2)
}

/// The slices of `grid` across grid axis `axis` (0 X, 1 Y, 2 Z; the main
/// axis is the caller's to choose, [`longest_axis`] for a part by itself),
/// nose first (the +axis end). An axis beyond Z is taken as
/// [`longest_axis`]. `parts` are the parts' exposures, indexed as the
/// grid's owners: a crossing or owner beyond them takes no share.
pub fn sections(grid: &Grid, parts: &[Exposure], axis: usize) -> Sections {
    let dx = grid.cell_m;
    let axis = if axis < 3 { axis } else { longest_axis(grid) };
    let Some(sp) = span(grid, axis) else {
        return Sections {
            axis,
            forward: true,
            dx,
            x0: 0.0,
            area: Vec::new(),
            faired: Vec::new(),
            smoothed: Vec::new(),
            d1: Vec::new(),
            d2: Vec::new(),
            centroid: Vec::new(),
            flatness: Vec::new(),
            flat_normal: Vec::new(),
            share: Vec::new(),
            length_m: 0.0,
            max_area_m2: 0.0,
        };
    };
    let axis = sp.axis;
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let n = sp.hi - sp.lo + 1;
    let slice_of = |layer: usize| sp.hi - layer;
    let cell2 = dx * dx;

    // Per slice: mass, first and second moments across the axis.
    let mut mass = vec![0.0; n];
    let mut first = vec![[0.0; 3]; n];
    let mut second = vec![[0.0; 3]; n]; // Σ s·uu, Σ s·uv, Σ s·vv
    let mut owned = vec![Vec::<(u32, f64)>::new(); n];
    for c in 0..grid.len() {
        let s = grid.solid(c);
        if s <= 0.0 {
            continue;
        }
        let ijk = coords(grid, c);
        let i = slice_of(ijk[axis]);
        let p = centre(grid, ijk);
        mass[i] += s;
        for a in 0..3 {
            first[i][a] += s * p[a];
        }
        let (pu, pv) = (p[u] - sp.centroid[u], p[v] - sp.centroid[v]);
        // A cell's own second moment, so a full rectangle of cells has its
        // exact moments.
        let own = cell2 / 12.0;
        second[i][0] += s * (pu * pu + own);
        second[i][1] += s * pu * pv;
        second[i][2] += s * (pv * pv + own);
        let o = grid.owner[c];
        if (o as usize) < parts.len() {
            add_weight(&mut owned[i], o, s);
        }
    }

    let mut exposed = vec![Vec::<(u32, f64)>::new(); n];
    for x in &grid.surface {
        if (x.part as usize) >= parts.len() || x.area_m2.is_nan() {
            continue;
        }
        let layer = coords(grid, x.cell as usize)[axis];
        if layer < sp.lo || layer > sp.hi {
            continue;
        }
        add_weight(&mut exposed[slice_of(layer)], x.part, x.area_m2);
    }

    let mut area = Vec::with_capacity(n);
    let mut centroid = Vec::with_capacity(n);
    let mut flatness = Vec::with_capacity(n);
    let mut flat_normal = Vec::with_capacity(n);
    let mut share = Vec::with_capacity(n);
    for i in 0..n {
        area.push(mass[i] * cell2);
        let mut e = [0.0; 3];
        e[u] = 1.0;
        if mass[i] > 0.0 {
            let c = [
                first[i][0] / mass[i],
                first[i][1] / mass[i],
                first[i][2] / mass[i],
            ];
            centroid.push(c);
            // Central moments by the parallel-axis rule.
            let (cu, cv) = (c[u] - sp.centroid[u], c[v] - sp.centroid[v]);
            let iuu = second[i][0] / mass[i] - cu * cu;
            let iuv = second[i][1] / mass[i] - cu * cv;
            let ivv = second[i][2] / mass[i] - cv * cv;
            let (f, dir) = principal(iuu, iuv, ivv);
            flatness.push(f);
            let mut nrm = [0.0; 3];
            nrm[u] = dir.0;
            nrm[v] = dir.1;
            flat_normal.push(if f > 1.0 { nrm } else { e });
        } else {
            let mut c = sp.centroid;
            c[axis] = grid.origin[axis] + ((sp.hi - i) as f64 + 0.5) * dx;
            centroid.push(c);
            flatness.push(1.0);
            flat_normal.push(e);
        }
        let weights = if exposed[i].iter().any(|(_, w)| *w > 0.0) {
            &exposed[i]
        } else {
            &owned[i]
        };
        let total: f64 = weights.iter().map(|(_, w)| w).sum();
        share.push(if total > 0.0 {
            weights
                .iter()
                .filter(|(_, w)| *w > 0.0)
                .map(|(p, w)| (*p, w / total))
                .collect()
        } else {
            Vec::new()
        });
    }

    let length_m = n as f64 * dx;
    let (smoothed, d1, d2) = far_smooth(&area, &kernel_for(length_m, dx), dx);
    let max_area_m2 = area.iter().cloned().fold(0.0, f64::max);
    Sections {
        axis,
        forward: true,
        dx,
        x0: grid.origin[axis] + (sp.hi as f64 + 0.5) * dx,
        faired: faired_area(&area),
        area,
        smoothed,
        d1,
        d2,
        centroid,
        flatness,
        flat_normal,
        share,
        length_m,
        max_area_m2,
    }
}

/// Adds `w` to part `p`'s weight in a list kept sorted by part.
fn add_weight(list: &mut Vec<(u32, f64)>, p: u32, w: f64) {
    match list.binary_search_by_key(&p, |(q, _)| *q) {
        Ok(k) => list[k].1 += w,
        Err(k) => list.insert(k, (p, w)),
    }
}

/// FAR's flatness `(λ_max/λ_min)^¼` of the central second moments
/// `[[iuu, iuv], [iuv, ivv]]`, clamped to [`MAX_FLATNESS`] and 1 for moments
/// that are not numbers (study §1.10 item 4, §10.5), and the λ_min direction
/// `(u, v)`, the section's normal (not FAR's λ_max, which makes edge-on
/// crossflow the stronger: study §1.10).
fn principal(iuu: f64, iuv: f64, ivv: f64) -> (f64, (f64, f64)) {
    let mean = (iuu + ivv) / 2.0;
    let d = (((iuu - ivv) / 2.0).powi(2) + iuv * iuv).sqrt();
    let (big, small) = (mean + d, mean - d);
    if small.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
        || d <= 1e-12 * mean
        || d.is_nan()
    {
        return (1.0, (1.0, 0.0));
    }
    let phi = 0.5 * (2.0 * iuv).atan2(iuu - ivv);
    let f = (big / small).sqrt().sqrt();
    if f.is_finite() {
        // φ is the λ_max axis; the normal is square to it.
        (f.min(MAX_FLATNESS), (-phi.sin(), phi.cos()))
    } else {
        (1.0, (1.0, 0.0))
    }
}

/// The slender-body (von Kármán) wave drag `D/q` (m²) at `mach` (normal cuts
/// at Mach 1 and below, oblique Mach-plane cuts above), and each slice's
/// contribution, summing to it. `forward = false` is flow from the tail.
///
/// Every solid cell is binned along the flow by `x − β(y cos θ + z sin θ)`
/// (x nose to tail, y and z across the axis about the solid's centroid
/// line), shared linearly between the two nearest bins; a bin's volume over
/// `dx` is the projected area of that cut. The larger by faired area of the
/// last two slices is held behind the body (the wake), for as many slices
/// again or until its oblique cuts are whole. Each roll angle's
/// distribution is faired ([`faired_area`], AERO-1) and smoothed as
/// [`sections`] smooths the area (FAR's forgiveness for joints,
/// [`SIGMA_OF_LENGTH`]), and its drag is the discrete integral
/// `D/q = −(dx²/2π) Σ_i Σ_j A″_i A″_j K(|i−j|)` with `K` the cell average of
/// `ln|x − ξ|`. A cut ahead of the nose counts to slice 0, one behind the
/// tail to the last. A Mach above [`MAX_WAVE_MACH`] is taken as it.
pub fn wave_drag_m2(grid: &Grid, s: &Sections, mach: f64, forward: bool) -> (f64, Vec<f64>) {
    mean_of_rolls(s, &wave_drag_by_roll(grid, s, mach, forward))
}

/// The rolls' per-slice wave drag averaged, and its total.
fn mean_of_rolls(s: &Sections, rolls: &[Vec<f64>]) -> (f64, Vec<f64>) {
    let n = s.area.len();
    let mut per_slice = vec![0.0; n];
    for roll in rolls {
        for (p, c) in per_slice.iter_mut().zip(roll) {
            *p += c / rolls.len() as f64;
        }
    }
    let total = per_slice.iter().sum();
    (total, per_slice)
}

/// Each roll angle's per-slice wave drag (one roll at Mach 1 and below,
/// where the cuts are normal); none with no slices.
fn wave_drag_by_roll(grid: &Grid, s: &Sections, mach: f64, forward: bool) -> Vec<Vec<f64>> {
    Cuts::new(grid, s, &Serial).map_or_else(Vec::new, |cuts| cuts.by_roll(s, mach, forward))
}

/// The number of roll angles the cuts at `mach` are taken at: one at Mach 1
/// and below, where the cuts are normal.
fn rolls_at(mach: f64) -> usize {
    if lean(mach) == 0.0 {
        1
    } else {
        ROLLS
    }
}

/// `β = √(M² − 1)` above Mach 1 (the Mach held to [`MAX_WAVE_MACH`]), the
/// lean of the Mach planes; 0 at Mach 1 and below.
fn lean(mach: f64) -> f64 {
    let mach = mach.min(MAX_WAVE_MACH);
    let beta = if mach > 1.0 {
        (mach * mach - 1.0).sqrt()
    } else {
        0.0
    };
    if beta.is_finite() {
        beta
    } else {
        0.0
    }
}

/// The solid's cells as the oblique cuts bin them, gathered once for every
/// Mach number and both directions of flow: for each roll angle θ, the
/// cells of each slice summed by their offset across the axis along θ,
/// `y cos θ + z sin θ` (y and z about the solid's centroid line). Cells
/// are summed together only where that offset is the same number to the
/// last bit, so a cut bins exactly what binning the cells one by one bins,
/// summed in another order.
pub(crate) struct Cuts {
    /// Per roll: `(slice nose first, offset, area)`, by slice, then offset.
    rolls: Vec<Vec<(usize, f64, f64)>>,
    /// Per roll and slice (nose first): its least and greatest offset, the
    /// ends of its cut (a cell's bin moves monotonically with its offset).
    ends: Vec<Vec<Option<(f64, f64)>>>,
}

impl Cuts {
    /// `None` with no slices, or with slices that are not the grid's solid.
    /// The roll angles are gathered on `fj`.
    pub(crate) fn new(grid: &Grid, s: &Sections, fj: &dyn ForkJoin) -> Option<Cuts> {
        let n = s.area.len();
        let sp = span(grid, s.axis).filter(|sp| sp.hi - sp.lo + 1 == n)?;
        if n == 0 {
            return None;
        }
        let axis = s.axis;
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let dx = s.dx;
        let (nu, nv) = (grid.dims[u], grid.dims[v]);
        let across =
            |a: usize, i: usize| grid.origin[a] + (i as f64 + 0.5) * grid.cell_m - sp.centroid[a];
        let ys: Vec<f64> = (0..nu).map(|i| across(u, i)).collect();
        let zs: Vec<f64> = (0..nv).map(|i| across(v, i)).collect();
        // Every solid cell: its slice nose first, its place across, area.
        let mut cells: Vec<(usize, usize, f64)> = Vec::new();
        for c in 0..grid.len() {
            let sv = grid.solid(c);
            if sv <= 0.0 {
                continue;
            }
            let ijk = coords(grid, c);
            cells.push((sp.hi - ijk[axis], ijk[u] + nu * ijk[v], sv * dx * dx));
        }
        let rolls = fork::map(fj, ROLLS, |r| {
            let theta = r as f64 * PI / 4.0;
            let (sin, cos) = theta.sin_cos();
            let offset: Vec<f64> = (0..nu * nv)
                .map(|q| ys[q % nu] * cos + zs[q / nu] * sin)
                .collect();
            // The distinct offsets, ascending, and each place's.
            let mut order: Vec<usize> = (0..offset.len()).collect();
            order.sort_by(|&a, &b| offset[a].total_cmp(&offset[b]).then(a.cmp(&b)));
            let mut group = vec![0usize; offset.len()];
            let mut values: Vec<f64> = Vec::new();
            for &q in &order {
                if values.last().map(|l: &f64| l.to_bits()) != Some(offset[q].to_bits()) {
                    values.push(offset[q]);
                }
                group[q] = values.len() - 1;
            }
            let g = values.len();
            let mut sum = vec![0.0; n * g];
            let mut seen = vec![false; n * g];
            for &(t, q, a) in &cells {
                let k = t * g + group[q];
                sum[k] += a;
                seen[k] = true;
            }
            (0..n * g)
                .filter(|&k| seen[k])
                .map(|k| (k / g, values[k % g], sum[k]))
                .collect()
        });
        let ends = rolls
            .iter()
            .map(|cells: &Vec<(usize, f64, f64)>| {
                let mut ends = vec![None; n];
                for &(t, p, _) in cells {
                    let e: &mut Option<(f64, f64)> = &mut ends[t];
                    *e = Some(e.map_or((p, p), |(lo, _)| (lo, p)));
                }
                ends
            })
            .collect();
        Some(Cuts { rolls, ends })
    }

    /// [`wave_drag_by_roll`].
    pub(crate) fn by_roll(&self, s: &Sections, mach: f64, forward: bool) -> Vec<Vec<f64>> {
        (0..rolls_at(mach))
            .map(|r| self.roll(s, r, mach, forward))
            .collect()
    }

    /// Roll `r`'s per-slice wave drag at `mach`.
    pub(crate) fn roll(&self, s: &Sections, r: usize, mach: f64, forward: bool) -> Vec<f64> {
        let n = s.area.len();
        let dx = s.dx;
        let beta = lean(mach);
        let cells = &self.rolls[r];

        // The wake is held at the larger of the last two slices (along the
        // flow) by faired area: the last is often only partly filled, never
        // more than its full neighbour, and holding it would make a step in the
        // cut that is the voxels' and not the body's.
        let along = |t: usize| s.faired.get(if forward { t } else { n - 1 - t }).copied();
        let wake = if n >= 2 && along(n - 2) > along(n - 1) {
            n - 2
        } else {
            n - 1
        };
        let slice = |t: usize| if forward { t } else { n - 1 - t };

        let k = kernel_for(s.length_m, dx);
        // Room ahead of the nose for three passes of the kernel.
        let pad = 3 * k.len() + 1;
        // Bin coordinate (in slices, bin centres at integers) of a cell.
        let shift = |p: f64| -beta * p / dx;
        let mut lo_bin = 0isize;
        let mut hi_body = 0isize;
        let mut hi_last = 0isize;
        // A slice's cells bin between the bins of its ends.
        for (t, e) in self.ends[r].iter().enumerate() {
            let Some((lo, hi)) = *e else { continue };
            let t = slice(t);
            for p in [lo, hi] {
                let b = t as f64 + shift(p);
                lo_bin = lo_bin.min(b.floor() as isize);
                hi_body = hi_body.max(b.floor() as isize + 1);
                if t == wake {
                    let rel = shift(p);
                    hi_last = hi_last.max(rel.floor() as isize + 1);
                }
            }
        }
        let end = (2 * n as isize)
            .max(hi_body + 2)
            .max(n as isize + hi_last + 1);
        let first = lo_bin - pad as isize;
        let len = (end - first) as usize;
        let mut dist = vec![0.0; len];
        // The wake slice's profile relative to its own place.
        let mut last = std::collections::BTreeMap::<isize, f64>::new();
        for &(t, p, a) in cells {
            let t = slice(t);
            let rel = shift(p);
            let b = t as f64 + rel;
            let f = b.floor();
            let w = b - f;
            let i = (f as isize - first) as usize;
            dist[i] += a * (1.0 - w);
            dist[i + 1] += a * w;
            if t == wake {
                let fr = rel.floor();
                *last.entry(fr as isize).or_insert(0.0) += a * (1.0 - (rel - fr));
                *last.entry(fr as isize + 1).or_insert(0.0) += a * (rel - fr);
            }
        }
        // The wake: slice n, n + 1, ... each the wake slice again, so bin b
        // holds its profile up to b − n.
        let mut cum = 0.0;
        let mut profile = last.iter().peekable();
        for b in first..end {
            while let Some((&kk, &a)) = profile.peek() {
                if kk <= b - n as isize {
                    cum += a;
                    profile.next();
                } else {
                    break;
                }
            }
            dist[(b - first) as usize] += cum;
        }

        // AERO-1: the cut faired before it is smoothed.
        let (_, _, d2) = far_smooth(&faired_area(&dist), &k, dx);
        let contributions = von_karman(&d2, dx);
        let mut per_slice = vec![0.0; n];
        for (e, c) in contributions.iter().enumerate() {
            let b = (first + e as isize).clamp(0, n as isize - 1) as usize;
            per_slice[slice(b)] += c;
        }
        per_slice
    }
}

/// Each sample's share of `−(dx²/2π) Σ_i Σ_j A″_i A″_j K(|i−j|)`.
fn von_karman(d2: &[f64], dx: f64) -> Vec<f64> {
    let n = d2.len();
    let xlnx = |x: f64| if x > 0.0 { x * x * x.ln() } else { 0.0 };
    let kern: Vec<f64> = (0..n)
        .map(|j| {
            let j = j as f64;
            dx.ln() + 0.5 * (xlnx(j + 1.0) - 2.0 * xlnx(j) + xlnx((j - 1.0).abs())) - 1.5
        })
        .collect();
    let scale = -(dx * dx) / (2.0 * PI);
    // Only where A″ is not zero.
    let live: Vec<usize> = (0..n).filter(|&i| d2[i] != 0.0).collect();
    let mut out = vec![0.0; n];
    for &i in &live {
        let mut g = 0.0;
        for &j in &live {
            g += d2[j] * kern[i.abs_diff(j)];
        }
        out[i] = scale * d2[i] * g;
    }
    out
}

/// The Mach number at which the drag rise begins (study §3.6, AERO-1,
/// AERO-8): FAR's base value by fineness ratio, times FAR's roughness
/// factor `min(1, c + 3.5(1 − c)/(4 + FR))` (`c` from the body's
/// shoulders, below), for flow from the nose (`forward`) or from the tail:
/// the end that meets the flow is the front. 1 for a body with no area.
///
/// FAR's `R = 0.5·max|A′| + 0.3·max|A″|` is not kept (the owner's rulings
/// on AERO-1 win where it disagrees): it is dimensional (m², m and 1 in one
/// sum, so a shape's critical Mach changes with its size), it is taken at
/// the voxels' scale, it counts the ends of the body (a flat base, the step
/// from the padding to a pointed tip), and it counts any slope, so that a
/// Sears–Haack body begins its rise well before a flat-ended cylinder.
/// Nova's `c` comes from the body's shoulders alone, [`largest_step_up`]:
/// the abrupt rise in faired area (the share of it made where the surface
/// turns more steeply than about 30° to 50°, the front face included)
/// gathered over half a diameter to two and a half along the flow, as a
/// share of the largest area. Up to [`STEP_FORGIVEN`] (stock's nose cones
/// and fairing adapters, a step between parts of similar size) `c` is 1 and
/// costs nothing; from there it falls linearly to [`C_OF_FULL_STEP`] at a
/// whole face (a flat top, or a probe core sitting on a wider tank). `c` is
/// set from the reading directly, not through FAR's `c(ρ)`, which is at its
/// steepest at `ρ = 0`, and linearly, so that a small change in the
/// reading is a small change in the critical Mach. Steps down, a
/// boat-tail and the base are not shoulders: the flow separates behind
/// them, which is the base drag's cost.
pub fn critical_mach(s: &Sections, forward: bool) -> f64 {
    let a_max = s.max_area_m2;
    if a_max.is_nan() || a_max <= 0.0 {
        return 1.0;
    }
    let fr = fineness(s);
    let base = if fr <= 1.5 {
        0.285
    } else if fr <= 3.0 {
        0.33 * fr - 0.21
    } else if fr <= 4.0 {
        0.07 * fr + 0.57
    } else if fr <= 6.0 {
        0.025 * fr + 0.75
    } else if fr <= 10.0 {
        0.00625 * fr + 0.8625
    } else {
        0.925
    };
    let step = largest_step_up(s, forward);
    let shoulder = if step.is_finite() {
        ((step - STEP_FORGIVEN) / (1.0 - STEP_FORGIVEN)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let c = 1.0 - (1.0 - C_OF_FULL_STEP) * shoulder;
    let factor = (c + 3.5 * (1.0 - c) / (4.0 + fr)).min(1.0);
    base * factor
}

/// The scale at which the body's slope is read, in equivalent diameters:
/// the slope is fitted over twice this (a least-squares line through the
/// area). What lies closer together than about this is read as one slope:
/// a fine staircase as its envelope, a lone step as a slope in proportion
/// to its height (`1.5·Δr/(2σ)`), a face of a full radius as a steep one.
/// It is large enough that a controlled vessel's voxels put two slices or
/// more in it for bodies of fineness up to about 30.
const SHOULDER_SIGMA_DIAMETERS: f64 = 0.1;
/// Where a rise in section begins to count as abrupt, and where it counts
/// whole: the fitted slope of the radius, the change of radius per length
/// (the tangent of the surface's half-angle: 0.55 at 29°, 1.15 at 49°),
/// along a smoothstep between. A step of three tenths of the radius (half
/// the section onto the whole of it) fits at about 1.1, so a column on a
/// flat top reads the same whether its two faces are closer than `2σ` or
/// not, and its reading changes smoothly with its height.
const ABRUPT_SLOPE_FROM: f64 = 0.55;
const ABRUPT_SLOPE_TO: f64 = 1.15;
/// How far along the body abrupt rises are gathered, in equivalent
/// diameters: whole within the first, nothing past the second, linearly
/// between. A blunt nose built of steps (a probe core on a wider tank, a
/// stack of narrower parts) is one blunt nose, and a column's reading
/// changes smoothly as it is made taller (by under 0.03 of the critical
/// Mach for each 0.1 m on a 1.25 m stack).
const SHOULDER_REACH_DIAMETERS: (f64, f64) = (0.5, 2.5);
/// The most samples the shoulders are read on, the slices cut into fewer
/// where there would be more: a body thinner than a few slices across
/// (σ under a quarter of a slice) and thousands of slices long. Its window
/// then spans two samples, wider than `2σ`, and its slopes read the gentler;
/// its faces are read as faces all the same (σ is under a slice).
const MAX_SHOULDER_SAMPLES: usize = 1 << 16;
/// A rise in a slice under this share of the largest area is no rise, for
/// telling a face from a slope: the voxels' own noise.
const FLAT_RISE: f64 = 0.002;
/// The abrupt rise, as a share of the largest area, up to which it costs
/// nothing (AERO-1's forgiveness: the stock part that fairs a step is the
/// fix). Measured on stock's parts voxelised from their models, on budgets
/// of 250k, 30k and 20k cells: the Aerodynamic Nose Cone, the bluntest of
/// stock's cones, reads 0.51, 0.58 and 0.60; the Mk1 pod 0.32 to 0.37, the
/// Mk1-3 pod 0.29 to 0.32, the Mk7 and Mk12A cones 0.17 to 0.19, the
/// Advanced cones 0.05 to 0.08, the Small Nose Cone, the CH-J3 and the C7,
/// FL-A10 and ADTP-2-3 adapters (narrow end forward) nothing; an unfaired
/// step from 2.5 m to 3.75 m 0.54, and 1.25 m to 1.875 m to 2.5 m in two
/// steps 0.9 m apart 0.38 to 0.42 (steps between parts of similar size). A
/// flat top reads 1, as does a probe core on a 1.25 m tank, and an unfaired
/// step from 0.625 m or 1.25 m to twice the size or the FL-A5 adapter (a
/// turn of about 60° in 0.16 m) 0.74 to 0.75.
const STEP_FORGIVEN: f64 = 0.6;
/// FAR's `c` for a full step (a flat front face): 0.5, where FAR's
/// `c = 0.5 + (A_max − 0.5R)/(2A_max + 5R)` has `R = 2A_max` and its
/// numerator vanishes (FAR's own `c` falls on toward 0.4 for a very rough
/// body).
const C_OF_FULL_STEP: f64 = 0.5;

/// A running mean of `width` samples (centred, one more ahead for an even
/// width), the samples before the first taken as 0 and after the last as
/// the last: a staircase of steps `width` long becomes the line through
/// their middles.
fn smooth_box(v: &[f64], width: usize) -> Vec<f64> {
    let n = v.len() as isize;
    let width = width.max(1) as isize;
    let at = |i: isize| {
        if i < 0 {
            0.0
        } else if i >= n {
            v[v.len() - 1]
        } else {
            v[i as usize]
        }
    };
    let lo = -(width / 2);
    (0..n)
        .map(|i| (lo..lo + width).map(|k| at(i + k)).sum::<f64>() / width as f64)
        .collect()
}

/// The body's shoulders: the largest abrupt rise in faired area gathered
/// over [`SHOULDER_REACH_DIAMETERS`], read along the flow (nose to tail when
/// `forward`, else tail to nose), as a share of the largest area (0 to 1).
///
/// The faired area is made a line between the slices' middles, with none
/// ahead of the end that meets the flow and the last section held behind
/// the other. At each rise in area from one slice to the next, the slope of
/// the equal-area radius is fitted over `2σ` ([`SHOULDER_SIGMA_DIAMETERS`]):
/// the area's least-squares slope over the window's mean circumference. The
/// rise counts by it: not at all below [`ABRUPT_SLOPE_FROM`], whole
/// above [`ABRUPT_SLOPE_TO`]. So a face counts whole, a nose cone or an
/// adapter gentler than the first counts nothing however much area it adds,
/// a staircase counts as its steps' heights and spacing allow (for the same
/// rise, finer steps never count more), and nothing counts but rises:
/// neither the base nor any fall in area. The faired area is FAR's
/// forgiveness (AERO-1): a dip between wider parts is filled and is no
/// shoulder.
///
/// Where `σ` spans under two slices (fully under one, blended out by two),
/// each run of rising slices is also given the slope a fine grid would fit
/// it, from its rise in radius and its length: the spread of its rises less
/// the spread the voxels give a sharp step, and, where `σ` spans under one
/// and a half slices, no more than the fewest slices the run could fill
/// less one. A run no longer than the fit's reach for a step reads as a
/// step, `1.5·Δr/(2σ)`; a longer one, up to `2σ` and two slices, at its
/// mean slope, fading out over one slice more. Within a longer run, the
/// slices about its largest rise that rise by more than twice its median
/// are read as a face of their own (a face straight into a ramp).
///
/// The limit is the slice. Where `σ` spans fewer than about two slices (a
/// body of fineness over about 7 on 60,000 cells, over about 2.5 on the
/// debris budget's 20,000) a face reads whole and a gentle fairing reads
/// nothing, as on a fine grid, but a rise the slices cannot resolve reads
/// as the steeper of what it may be. Measured on a slender 1.25 m body at
/// 20,000 or 60,000 cells: a frustum under about 0.3 m, a face straight
/// into a ramp of up to 0.4 m, and two quarter-radius steps 0.2 m apart
/// read as a step where 250,000 cells read a slope or a fairing (up to
/// about 0.3 of the critical Mach); a cone half a diameter long on a body
/// of fineness 20 or 30 at 20,000 cells reads as a face where 250,000 read
/// 0.82 (about 0.18 of the
/// critical Mach); the Aerodynamic Nose Cone on ten FL-T400 reads 0.704 at
/// 20,000 cells (its critical Mach 0.826, not the table's 0.925), 0.594 at
/// 60,000 and 0.545 at 250,000. Where `σ` spans more than about one and a
/// half slices a shoulder whose fitted slope lies on the band
/// ([`ABRUPT_SLOPE_FROM`] to [`ABRUPT_SLOPE_TO`]) moves with the cell size
/// by up to about 0.08 either way.
///
/// The diameter and the share are of the largest area of the whole
/// cross-section, wings and fins included where they are in the sections:
/// a winged body's scales are the longer, and its rises read the smaller.
pub fn largest_step_up(s: &Sections, forward: bool) -> f64 {
    let a_max = s.faired.iter().cloned().fold(0.0f64, f64::max);
    if s.faired.is_empty() || a_max.is_nan() || a_max <= 0.0 || s.dx.is_nan() || s.dx <= 0.0 {
        return 0.0;
    }
    let diameter = 2.0 * (a_max / PI).sqrt();
    let sigma = SHOULDER_SIGMA_DIAMETERS * diameter;
    // Enough samples that the window spans 32, within
    // [`MAX_SHOULDER_SAMPLES`] over the body.
    let per_slice = ((16.0 * s.dx / sigma).ceil() as usize)
        .clamp(4, 64)
        .min((MAX_SHOULDER_SAMPLES / s.faired.len()).max(1));
    // The slices as they are, each cut into samples (an end slice's face is
    // not placed inside it, which would make a pointed tip a face).
    let along: Vec<f64> = if forward {
        s.faired.iter().map(|a| a.max(0.0)).collect()
    } else {
        s.faired.iter().rev().map(|a| a.max(0.0)).collect()
    };
    let a: &Vec<f64> = &along
        .iter()
        .flat_map(|&x| std::iter::repeat_n(x, per_slice))
        .collect();
    let dx = s.dx / per_slice as f64;
    let n = a.len();
    // The radius, a line between the slices' middles (a box of a slice's
    // samples over their staircase), none ahead and the last held behind.
    // The area, a line between the slices' middles (a box of a slice's
    // samples over their staircase): a slice that holds a step in part
    // holds area in proportion to where the step is, so the line, and the
    // slope fitted to it, move with the step and not with the slices.
    let line = smooth_box(a, per_slice);
    let at = |i: isize| {
        if i < 0 {
            0.0
        } else if i as usize >= n {
            line[n - 1]
        } else {
            line[i as usize]
        }
    };
    // The window, `2σ` in samples, even.
    let w = ((2.0 * sigma / dx).round() as usize).max(2) as isize;
    let w = w + w % 2;
    // The least-squares slope of the area over the window, from prefix sums
    // of A, k·A and √A (k the index in `ext`, padded by a window each way),
    // made a slope of the radius over the window's mean radius:
    // `dr/dx = (dA/dx)/(2π r̄)`.
    let pad = w as usize + 1;
    let ext: Vec<f64> = (-(pad as isize)..(n + pad) as isize).map(at).collect();
    let m = ext.len() + 1;
    let (mut sa, mut ska, mut sr) = (vec![0.0; m], vec![0.0; m], vec![0.0; m]);
    for (k, &x) in ext.iter().enumerate() {
        sa[k + 1] = sa[k] + x;
        ska[k + 1] = ska[k] + k as f64 * x;
        sr[k + 1] = sr[k] + (x / PI).sqrt();
    }
    let cnt = (w + 1) as f64;
    let sxx = cnt * (cnt * cnt - 1.0) / 12.0;
    let fitted: Vec<f64> = (0..n as isize)
        .map(|i| {
            // Samples i − 1 − w/2 ..= i − 1 + w/2, about the rise into i.
            let a0 = (i - 1 - w / 2 + pad as isize) as usize;
            let a1 = a0 + w as usize + 1;
            let sum_a = sa[a1] - sa[a0];
            let sum_ka = ska[a1] - ska[a0];
            let mean_k = (a0 + a1 - 1) as f64 / 2.0;
            let area_slope = (sum_ka - mean_k * sum_a) / sxx / dx;
            let mean_r = (sr[a1] - sr[a0]) / cnt;
            if mean_r > 0.0 {
                area_slope / (2.0 * PI * mean_r)
            } else {
                0.0
            }
        })
        .collect();
    // Near-faces: each run of rising slices (with none on either side) is
    // given the slope a fine grid would fit it, from its rise in radius and
    // its length along the body: the spread of its rises in area, less the
    // spread the voxels give a sharp step (a quarter of a slice squared, a
    // step split between two slices), as a uniform rise's (`√12` of its
    // standard deviation). A rise shorter than the fit's reach for a sharp
    // step (`2σ/1.5`) fits as a step, `1.5·Δr/(2σ)`; a longer one at its
    // mean slope `Δr/ℓ`. It is a near-face only while it is no longer than
    // `2σ` and two slices, fading out over one slice more: a longer run is
    // a slope the fit reads itself.
    let ns = along.len();
    let flat = |j: usize| {
        j >= ns || along[j] - if j == 0 { 0.0 } else { along[j - 1] } <= FLAT_RISE * a_max
    };
    let mut face = vec![0.0; ns];
    let mut j = 0;
    while j < ns {
        if flat(j) {
            j += 1;
            continue;
        }
        let start = j;
        while j < ns && !flat(j) {
            j += 1;
        }
        let rise = |k: usize| along[k] - if k == 0 { 0.0 } else { along[k - 1] };
        let total: f64 = (start..j).map(rise).sum();
        let mean = (start..j).map(|k| k as f64 * rise(k)).sum::<f64>() / total;
        let var = (start..j)
            .map(|k| (k as f64 - mean).powi(2) * rise(k))
            .sum::<f64>()
            / total;
        let radius_rise = |k: usize| {
            (along[k] / PI).sqrt()
                - if k == 0 {
                    0.0
                } else {
                    (along[k - 1] / PI).sqrt()
                }
        };
        let rises: Vec<f64> = (start..j).map(radius_rise).collect();
        // Its length from the spread of its rises; and, where σ spans under
        // one and a half slices (fully under half a slice), no more than the
        // fewest slices it could fill (its rise in radius over its median
        // rise in a slice), less one for its ends: what the slices cannot
        // resolve reads as the shorter, the steeper.
        let mut sorted = rises.clone();
        sorted.sort_by(f64::total_cmp);
        let median = sorted[sorted.len() / 2];
        let fewest = if median > 0.0 {
            rises.iter().sum::<f64>() / median
        } else {
            0.0
        };
        let spread = s.dx * (12.0 * (var - 0.25).max(0.0)).sqrt();
        let shortest = spread.min(s.dx * (fewest - 1.0).max(0.0));
        let unresolved = (1.5 - sigma / s.dx).clamp(0.0, 1.0);
        let length = spread + unresolved * (shortest - spread);
        let before = if start == 0 { 0.0 } else { along[start - 1] };
        let dr = (along[j - 1] / PI).sqrt() - (before / PI).sqrt();
        let slope = dr / length.max(2.0 * sigma / 1.5);
        let near = ((2.0 * sigma + 2.0 * s.dx - length) / s.dx).clamp(0.0, 1.0);
        face[start..j].iter_mut().for_each(|f| *f = near * slope);
        // A face inside a longer run (a face straight into a ramp, after a
        // gentle nose) is not the run's: the slices about its largest rise
        // that rise by more than twice what the run rises in a slice (its
        // median), less that median, are a face of their own, as short as
        // the slices allow (their count less the two their ends may fill in
        // part).
        let top = (0..rises.len()).fold(0, |m, k| if rises[k] > rises[m] { k } else { m });
        let (mut lo, mut hi) = (top, top);
        while lo > 0 && rises[lo - 1] > 2.0 * median {
            lo -= 1;
        }
        while hi + 1 < rises.len() && rises[hi + 1] > 2.0 * median {
            hi += 1;
        }
        let excess: f64 = rises[lo..=hi].iter().map(|r| r - median).sum();
        let span = (hi - lo + 1) as f64;
        let face_slope = if rises.len() >= 3 {
            excess / (s.dx * (span - 2.0).max(0.0)).max(2.0 * sigma / 1.5)
        } else {
            0.0
        };
        let best = (excess, start + lo, start + hi);
        for f in &mut face[best.1..=best.2] {
            *f = f.max(face_slope);
        }
    }
    // The near-faces' slope only where the window spans under two slices,
    // and fully under one: where it spans more, the fit reads them itself.
    let coarse = (2.0 - sigma / s.dx).clamp(0.0, 1.0);
    // The fit at its steepest within a slice of the rise: a step the
    // voxels split between two slices is two rises a slice apart, each the
    // step's, and a fit off a step's middle reads it less steep.
    let steepest = |i: usize| {
        fitted[i.saturating_sub(per_slice)..(i + per_slice + 1).min(n)]
            .iter()
            .fold(f64::NEG_INFINITY, |m, &x| m.max(x))
    };
    let slope = |i: usize| {
        let fit = steepest(i);
        fit + coarse * (face[i / per_slice] - fit).max(0.0)
    };
    // Each rise into sample `i`, counted by that slope.
    let rises: Vec<(usize, f64)> = (0..n)
        .filter_map(|i| {
            let rise = (a[i] - if i == 0 { 0.0 } else { a[i - 1] }) / a_max;
            (rise > 0.0).then(|| {
                (
                    i,
                    rise * smoothstep(ABRUPT_SLOPE_FROM, ABRUPT_SLOPE_TO, slope(i)),
                )
            })
        })
        .filter(|&(_, c)| c > 0.0)
        .collect();
    let (whole, none) = SHOULDER_REACH_DIAMETERS;
    let (whole, none) = (whole * diameter / dx, none * diameter / dx);
    let taper = |u: f64| {
        if u <= whole {
            1.0
        } else if u < none {
            (none - u) / (none - whole)
        } else {
            0.0
        }
    };
    // The best start is at a rise: the gathering falls off behind it.
    let mut best = 0.0f64;
    for (k, &(start, _)) in rises.iter().enumerate() {
        let sum: f64 = rises[k..]
            .iter()
            .map(|&(i, c)| c * taper((i - start) as f64))
            .sum();
        best = best.max(sum);
    }
    best.clamp(0.0, 1.0)
}

/// Wave drag against Mach, total and per slice: none below the critical
/// Mach, `D(1)·smoothstep(M_crit, 1, M)` up to Mach 1, the oblique cuts'
/// drag at each knot from 1 to 3; above Mach 3 each knot's own oblique-cut
/// drag blended linearly to the Newtonian drag ([`newtonian_m2`]) by
/// `w = clamp((M − 3)/7, 0, 1)`, the Newtonian drag alone from Mach 10.
pub fn wave_curve(grid: &Grid, s: &Sections, forward: bool) -> (MachCurve, Vec<MachCurve>) {
    wave_curves(grid, s, &[forward], &Serial).remove(0)
}

/// [`wave_curve`] for each direction of flow in `directions`, in order,
/// every cut fanned out on `fj`.
pub(crate) fn wave_curves(
    grid: &Grid,
    s: &Sections,
    directions: &[bool],
    fj: &dyn ForkJoin,
) -> Vec<(MachCurve, Vec<MachCurve>)> {
    let n = s.area.len();
    if n == 0 {
        return directions
            .iter()
            .map(|_| (MachCurve::zero(), Vec::new()))
            .collect();
    }
    // The Mach numbers cuts are taken at: Mach 1, and each knot above it
    // short of the Newtonian drag alone.
    let blend = |m: f64| ((m - OBLIQUE_UP_TO) / BLEND_OVER).clamp(0.0, 1.0);
    let machs: Vec<f64> = std::iter::once(1.0)
        .chain(
            MACH_KNOTS
                .iter()
                .copied()
                .filter(|&m| m > 1.0 && blend(m) < 1.0),
        )
        .collect();
    let cuts = Cuts::new(grid, s, fj);
    let mut tasks: Vec<(bool, f64, usize)> = Vec::new();
    for &forward in directions {
        for &m in &machs {
            let rolls = if cuts.is_some() { rolls_at(m) } else { 0 };
            tasks.extend((0..rolls).map(|r| (forward, m, r)));
        }
    }
    let mut rolls = fork::map(fj, tasks.len(), |i| {
        let (forward, m, r) = tasks[i];
        cuts.as_ref()
            .map_or_else(Vec::new, |c| c.roll(s, r, m, forward))
    })
    .into_iter();
    directions
        .iter()
        .map(|&forward| {
            let drag: Vec<(f64, Vec<f64>)> = machs
                .iter()
                .map(|&m| {
                    let count = if cuts.is_some() { rolls_at(m) } else { 0 };
                    let of_m: Vec<Vec<f64>> = rolls.by_ref().take(count).collect();
                    mean_of_rolls(s, &of_m)
                })
                .collect();
            let at = |m: f64| &drag[machs.iter().position(|&x| x == m).expect("a cut Mach")];
            wave_curve_from(s, forward, at)
        })
        .collect()
}

/// [`wave_curve`] from the wave drag at each Mach of the cuts.
fn wave_curve_from<'a>(
    s: &Sections,
    forward: bool,
    wave_drag_m2: impl Fn(f64) -> &'a (f64, Vec<f64>),
) -> (MachCurve, Vec<MachCurve>) {
    let n = s.area.len();
    let mut total = MachCurve::zero();
    let mut slices = vec![MachCurve::zero(); n];
    let m_crit = critical_mach(s, forward);
    let newtonian = newtonian_m2(s, forward);
    let h_total: f64 = newtonian.iter().sum();
    let at_one = wave_drag_m2(1.0);
    for (k, &m) in MACH_KNOTS.iter().enumerate() {
        if m < 1.0 {
            let f = if m < m_crit {
                0.0
            } else {
                smoothstep(m_crit, 1.0, m)
            };
            total.0[k] = at_one.0 * f;
            for (c, d) in slices.iter_mut().zip(&at_one.1) {
                c.0[k] = d * f;
            }
        } else if m <= OBLIQUE_UP_TO {
            let d = wave_drag_m2(m);
            total.0[k] = d.0;
            for (c, x) in slices.iter_mut().zip(&d.1) {
                c.0[k] = *x;
            }
        } else {
            let w = ((m - OBLIQUE_UP_TO) / BLEND_OVER).clamp(0.0, 1.0);
            if w >= 1.0 {
                total.0[k] = h_total;
                for (c, h) in slices.iter_mut().zip(&newtonian) {
                    c.0[k] = *h;
                }
                continue;
            }
            let d = wave_drag_m2(m);
            total.0[k] = (1.0 - w) * d.0 + w * h_total;
            for ((c, x), h) in slices.iter_mut().zip(&d.1).zip(&newtonian) {
                c.0[k] = (1.0 - w) * x + w * h;
            }
        }
    }
    (total, slices)
}

/// Each slice's Newtonian drag area (study §3.3) on the faired area
/// (AERO-1): the frustum from the previous slice's equivalent radius `r₁`
/// (toward the flow) to its own `r₂` gives
/// `2π Δr³ (r₁ + r₂) / (dx² + Δr²)` where the area grows away from the
/// flow, 0 elsewhere. Forward the flow meets slice 0 first; backward the
/// last.
pub fn newtonian_m2(s: &Sections, forward: bool) -> Vec<f64> {
    let n = s.area.len();
    (0..n)
        .map(|i| {
            let prev = if forward {
                i.checked_sub(1).map_or(0.0, |j| s.faired[j])
            } else if i + 1 < n {
                s.faired[i + 1]
            } else {
                0.0
            };
            frustum_drag(prev, s.faired[i], s.dx)
        })
        .collect()
}

/// The Newtonian drag area of the frustum from area `a1` (toward the flow)
/// to `a2` over `dx` (study §3.3); 0 where the area does not grow.
fn frustum_drag(a1: f64, a2: f64, dx: f64) -> f64 {
    let r1 = (a1.max(0.0) / PI).sqrt();
    let r2 = (a2.max(0.0) / PI).sqrt();
    let dr = r2 - r1;
    if dr > 0.0 {
        2.0 * PI * dr.powi(3) * (r1 + r2) / (dx * dx + dr * dr)
    } else {
        0.0
    }
}

/// The most a base can pull: vacuum behind it, `2/(γM²)` of the dynamic
/// pressure (AERO-7).
fn vacuum_pressure_coefficient(mach: f64, adiabatic_index: f64) -> f64 {
    let m2 = mach * mach;
    if m2 > 0.0 && m2.is_finite() {
        2.0 / (adiabatic_index * m2)
    } else if m2 == 0.0 {
        f64::INFINITY
    } else {
        0.0
    }
}

/// The fineness ratio, length over equivalent diameter (study §3.6); 0 for
/// a body with no area.
pub(crate) fn fineness(s: &Sections) -> f64 {
    fineness_of(s.length_m, s.max_area_m2)
}

fn fineness_of(length: f64, max_area: f64) -> f64 {
    if max_area > 0.0 {
        length / (2.0 * (max_area / PI).sqrt())
    } else {
        0.0
    }
}

/// Per slice (nose to tail, as [`Sections`]), the axial pressure drag area
/// against Mach without the base term, and the base term; `forward = false`
/// is flow from the tail. FAR's subsonic and base drag (study §3.5, audit
/// rows 9 and 10) around Task 3's wave drag (audit row 7), on the faired
/// area padded with no area outside the body and smoothed ([`axial_area`];
/// FAR's forgiveness, AERO-1):
///
/// - pressure: FAR's subsonic `0.325·H·φ·λ` (`H` the Newtonian drag of
///   the smoothed area; `φ = sin⁸θ` its separation proxy divided by `F²`,
///   the angle from the faired area as it is, a flat face's 90°, the
///   slices' `H/2ΔA` averaged as the area is smoothed; `λ = 1/(1 + FR/2)`),
///   held to Mach 1 and faded linearly to nothing at Mach 1.2, where the
///   supersonic pressure carries the drag as in FAR; plus the slice's
///   share of [`wave_curve`]. Then bounded by stagnation pressure on each
///   run of slices facing the flow (below).
/// - base: `B = 0.21·ΔA` where the area shrinks along the flow (`ΔA` its
///   central difference), scaled by FAR's clamp (taken over a fixed share
///   of the length, [`BASE_CLAMP_SLICES`]) and divided by `F²`; `0.2·B·λ` up
///   to the critical Mach, linear to `B` at Mach 1, then FAR's `1/β`
///   schedule, `B·min(1, 1/√(M² − 1))`, but never more than vacuum behind
///   the base pulls, `2/(γM²)` on the area it loses: a bare base costs at
///   every Mach.
///
/// What the padding and smoothing put outside the body counts to its end
/// slices.
///
/// **The stagnation bound** (AERO-7). Slender-body theory overstates a
/// blunt face near Mach 1, and the oblique cuts understate it above, so the
/// pressure drag of each *run* (a maximal run of slices whose smoothed
/// faired area grows along the flow, by more than [`FACING_SLOPE`] of the
/// largest area per length) is held between
/// - at most `Cp₀(M)·ΔA⁺`, the stagnation pressure coefficient
///   ([`stagnation_pressure_coefficient`], γ of air) on the run's growth:
///   air brought to rest presses no harder on a face; and
/// - at least `w·Cp₀(M)/2·H` from Mach 1 (`w = smoothstep(1, 1.5, M)`, `H`
///   the run's Newtonian drag, [`newtonian_m2`]): modified Newtonian flow.
///
/// It is bounded run by run, not slice by slice, because the von Kármán
/// shares are spread along the body and some are negative: a slice's share
/// is not the pressure on that slice's own face, but a forebody's shares
/// together are the forebody's. A slice outside every run (a cylinder, a
/// boat-tail, a base) keeps its shares as they are, so a slender body,
/// far inside both bounds, keeps its wave drag. Above the cap the run's
/// positive shares are scaled down until its total meets it; below the
/// floor the shortfall is added to the run's slices by their Newtonian drag.
///
/// **The vacuum bound** (AERO-7). At every Mach a run facing away from the
/// flow (its smoothed faired area shrinking by more than [`FACING_SLOPE`])
/// has its pressure drag held to at most `2/(γM²)` on its loss of area, the
/// pull of vacuum behind it, in the same way: the step behind a payload
/// wider than its stack costs no more than that.
///
/// Only totals are drag-positive: a slice's pressure can be negative where
/// its share of the wave drag is (Task 4 handles parts).
///
/// Sampled at [`MACH_KNOTS`].
pub fn pressure_curves(
    grid: &Grid,
    s: &Sections,
    forward: bool,
) -> (Vec<MachCurve>, Vec<MachCurve>) {
    let n = s.area.len();
    if n == 0 || s.faired.len() != n || s.flatness.len() != n {
        return (vec![MachCurve::zero(); n], vec![MachCurve::zero(); n]);
    }
    let (_, wave) = wave_curve(grid, s, forward);
    pressure_curves_from(s, forward, wave)
}

/// [`pressure_curves`] in both directions of flow, forward first, every
/// oblique cut fanned out on `fj`.
pub(crate) fn pressure_curves_both(
    grid: &Grid,
    s: &Sections,
    fj: &dyn ForkJoin,
) -> [(Vec<MachCurve>, Vec<MachCurve>); 2] {
    let n = s.area.len();
    if n == 0 || s.faired.len() != n || s.flatness.len() != n {
        return [true, false].map(|_| (vec![MachCurve::zero(); n], vec![MachCurve::zero(); n]));
    }
    let mut waves = wave_curves(grid, s, &[true, false], fj).into_iter();
    [true, false]
        .map(|forward| pressure_curves_from(s, forward, waves.next().expect("a wave curve").1))
}

/// [`pressure_curves`] given the per-slice wave drag ([`wave_curve`]).
fn pressure_curves_from(
    s: &Sections,
    forward: bool,
    wave: Vec<MachCurve>,
) -> (Vec<MachCurve>, Vec<MachCurve>) {
    let n = s.area.len();
    let newtonian = newtonian_m2(s, forward);
    let m_crit = critical_mach(s, forward);
    let axial = axial_area(s, forward);
    let length = axial.length;
    let lambda = 1.0 / (1.0 + fineness_of(length, s.max_area_m2) / 2.0);
    let dx = axial.dx;
    let sm = &axial.area;
    // Slice `j` along the flow is body slice `body(j)`.
    let body = |j: usize| if forward { j } else { n - 1 - j };
    let by_flatness = |x: f64, i: usize| {
        let f = s.flatness[i];
        let f2 = if f.is_finite() && f > 0.0 { f * f } else { 1.0 };
        if f2 >= 1.0 {
            x / f2
        } else {
            x * f2
        }
    };

    // The separation proxy φ = sin⁸θ, its angle from the faired area as it
    // is (a flat face is θ = 90°, φ = 1, whatever the smoothing makes of
    // it): each slice's Newtonian drag `H` and growth `ΔA` (`H/2ΔA = sin²θ`)
    // spread along the flow as the area is smoothed, and φ the fourth power
    // of their ratio, so that the angle is the mean over the neighbourhood
    // and not one slice's, which the voxels set to a degree or two.
    let along: Vec<f64> = (0..n).map(|j| s.faired[body(j)].max(0.0)).collect();
    let front_face = n >= 2 && along[0] < along[1] && (n == 2 || along[1] >= FACE_FULL * along[2]);
    let mut half_h = vec![0.0; n];
    let mut grown = vec![0.0; n];
    for j in 0..n {
        if front_face && j <= 1 {
            if j == 0 {
                // A face inside the first slice: Cp = 2 on all of it.
                half_h[0] = along[1];
                grown[0] = along[1];
            }
            continue;
        }
        let prev = if j == 0 { 0.0 } else { along[j - 1] };
        let h = frustum_drag(prev, along[j], s.dx);
        let grow = along[j] - prev;
        if grow > 0.0 && h > 0.0 {
            half_h[j] = h / 2.0;
            grown[j] = grow;
        }
    }
    let k = kernel_for(length, dx);
    let spread = |per: &[f64]| {
        let mut v = vec![0.0; sm.len()];
        for (j, x) in per.iter().enumerate() {
            for q in 0..axial.per_slice {
                v[axial.pad + j * axial.per_slice + q] = x / axial.per_slice as f64;
            }
        }
        smooth(&smooth(&v, &k, 0.0, 0.0), &k, 0.0, 0.0)
    };
    let (half_h, grown) = (spread(&half_h), spread(&grown));
    let grown_max = grown.iter().cloned().fold(0.0, f64::max);
    let phi_at = |e: usize| {
        if grown[e] > 1e-12 * grown_max {
            let i = body(axial.slice(e, n));
            by_flatness((half_h[e] / grown[e]).clamp(0.0, 1.0).powi(4), i)
        } else {
            0.0
        }
    };

    // Per slice along the flow: subsonic pressure, growth and shrinkage,
    // base and the area it acts on.
    let mut subsonic = vec![0.0; n];
    let mut growth = vec![0.0; n];
    let mut shrink = vec![0.0; n];
    let mut lost = vec![0.0; n];
    let mut lost_area = vec![0.0; n];
    let at = |e: isize| -> f64 {
        if e < 0 || e as usize >= sm.len() {
            0.0
        } else {
            sm[e as usize]
        }
    };
    for e in 0..sm.len() as isize {
        let j = axial.slice(e as usize, n);
        let i = body(j);
        let (prev, here, next) = (at(e - 1), at(e), at(e + 1));
        // Subsonic pressure: a share of the Newtonian drag, weighted to
        // steep, blunt changes (study §3.5).
        let h = frustum_drag(prev, here, dx);
        let grow = here - prev;
        subsonic[j] += SUBSONIC_PRESSURE * h * phi_at(e as usize) * lambda;
        growth[j] += grow.max(0.0);
        shrink[j] += (-grow).max(0.0);
        // Base: the area lost along the flow.
        let change = (next - prev) / 2.0;
        let limit = (0.1 * prev.min(next)).min(0.01 * length);
        let clamp = if limit > 0.0 && dx > 0.0 {
            (change.abs() * (length / BASE_CLAMP_SLICES) / dx / limit).min(1.0)
        } else {
            1.0
        };
        lost[j] += by_flatness(BASE_PRESSURE * (-change).max(0.0) * clamp, i);
        lost_area[j] += (-change).max(0.0);
    }

    // The runs facing the flow and facing away from it, by the slope of
    // the smoothed area.
    let facing = FACING_SLOPE * s.max_area_m2 / length.max(f64::MIN_POSITIVE) * s.dx;
    let runs_of = |change: &[f64]| {
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut j = 0;
        while j < n {
            if change[j] > facing {
                let start = j;
                while j < n && change[j] > facing {
                    j += 1;
                }
                runs.push((start, j));
            } else {
                j += 1;
            }
        }
        runs
    };
    let runs = runs_of(&growth);
    let aft_runs = runs_of(&shrink);
    // Scales a run's positive shares down until its total meets `cap`.
    let hold_to = |p: &mut [f64], cap: f64| {
        let total: f64 = p.iter().sum();
        if total > cap {
            let positive: f64 = p.iter().map(|x| x.max(0.0)).sum();
            let negative = total - positive;
            let scale = ((cap - negative) / positive).clamp(0.0, 1.0);
            for x in p.iter_mut() {
                if *x > 0.0 {
                    *x *= scale;
                }
            }
        }
    };

    let mut pressure = vec![MachCurve::zero(); n];
    let mut base = vec![MachCurve::zero(); n];
    let mut p = vec![0.0; n];
    for (k, &m) in MACH_KNOTS.iter().enumerate() {
        let fade = 1.0 - ((m - 1.0) / (SUBSONIC_FADE_TO - 1.0)).clamp(0.0, 1.0);
        for j in 0..n {
            p[j] = subsonic[j] * fade + wave[body(j)].0[k];
        }
        let cp0 = stagnation_pressure_coefficient(m, ADIABATIC_INDEX_AIR);
        let weight = smoothstep(1.0, 1.5, m);
        for &(a, b) in &runs {
            let run = a..b;
            let cap = cp0 * growth[run.clone()].iter().sum::<f64>();
            let h: f64 = run.clone().map(|j| newtonian[body(j)]).sum();
            let floor = (weight * cp0 / 2.0 * h).min(cap);
            let total: f64 = p[run.clone()].iter().sum();
            if total > cap {
                hold_to(&mut p[run], cap);
            } else if total < floor && h > 0.0 {
                for j in run {
                    p[j] += (floor - total) * newtonian[body(j)] / h;
                }
            }
        }
        // Behind an aft face the pressure can fall no lower than vacuum, at
        // every Mach (at rest the bound is infinite: nothing to hold).
        let vacuum = vacuum_pressure_coefficient(m, ADIABATIC_INDEX_AIR);
        if vacuum.is_finite() {
            for &(a, b) in &aft_runs {
                let cap = vacuum * shrink[a..b].iter().sum::<f64>();
                hold_to(&mut p[a..b], cap);
            }
        }
        for j in 0..n {
            let i = body(j);
            pressure[i].0[k] = p[j];
            let b = lost[j];
            let low = SUBSONIC_BASE_SHARE * b * lambda;
            base[i].0[k] = if m <= m_crit {
                low
            } else if m < 1.0 {
                low + (b - low) * (m - m_crit) / (1.0 - m_crit)
            } else {
                let beta = (m * m - 1.0).sqrt();
                let far = b * if beta > 1.0 { 1.0 / beta } else { 1.0 };
                far.min(vacuum * lost_area[j])
            };
        }
    }
    (pressure, base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::test_shapes::*;
    use crate::geometry::{PartShape, Pose};
    use crate::voxel::{exposure, voxelise, VoxelPart};
    use std::f64::consts::PI;

    const VESSEL: u32 = 250_000;

    /// One part per shape, each at its pose.
    fn build(parts: &[(PartShape, Pose)]) -> (Grid, Sections) {
        build_on(parts, VESSEL)
    }

    /// [`build`] on a budget of `budget` cells.
    fn build_on(parts: &[(PartShape, Pose)], budget: u32) -> (Grid, Sections) {
        let voxel_parts: Vec<VoxelPart> = parts
            .iter()
            .enumerate()
            .map(|(index, (shape, pose))| VoxelPart {
                index,
                pose: *pose,
                shape,
            })
            .collect();
        let grid = voxelise(&voxel_parts, budget);
        let s = sections(&grid, &exposure(&grid, parts.len()), longest_axis(&grid));
        (grid, s)
    }

    fn at(y: f64) -> Pose {
        Pose {
            position: [0.0, y, 0.0],
            ..Pose::IDENTITY
        }
    }

    /// A tangent ogive of `length` and base radius `r`, base at `y_base`,
    /// tip toward +Y, as `slices` frustums.
    fn ogive(r: f64, length: f64, y_base: f64, slices: usize) -> Vec<(PartShape, Pose)> {
        let rho = (r * r + length * length) / (2.0 * r);
        // Distance from the tip.
        let radius = |d: f64| (rho * rho - (length - d).powi(2)).max(0.0).sqrt() + r - rho;
        (0..slices)
            .map(|i| {
                let d0 = length * i as f64 / slices as f64;
                let d1 = length * (i + 1) as f64 / slices as f64;
                let tip = y_base + length;
                let points = frustum(
                    radius(d1).max(0.0),
                    radius(d0).max(0.0),
                    tip - d1,
                    tip - d0,
                    48,
                );
                (points, Pose::IDENTITY)
            })
            .collect()
    }

    fn close(got: f64, want: f64, rel: f64) -> bool {
        ((got - want) / want).abs() <= rel
    }

    /// The area distribution of a cylinder is its cross-section.
    #[test]
    fn a_cylinder_has_area_pi_r_squared_along_its_length() {
        let r = 0.625;
        let (_, s) = build(&[(cylinder(r, 6.0, 64), Pose::IDENTITY)]);
        assert_eq!(s.axis, 1);
        assert!(s.forward);
        assert!(close(s.length_m, 6.0, 0.02), "length {}", s.length_m);
        let mut checked = 0;
        for (i, a) in s.area.iter().enumerate() {
            let y = s.x0 - i as f64 * s.dx;
            if y.abs() <= 2.0 {
                assert!(close(*a, PI * r * r, 0.02), "slice {i} at {y}: {a}");
                checked += 1;
            }
        }
        assert!(checked > 20, "{checked} slices");
        // AERO-7: the Newtonian drag of its flat face is Cp = 2 on its area.
        // To 4 %, a dependence on placement the design builds in: a cell
        // cut by the flat face has its fill from the 4×4 lattice of lines
        // across each axis, so the lines along the face's plane count it in
        // quarters. With the grid centred on the body (Task 3b) the face
        // ends 0.78 of the way into its layer of cells, which those lines
        // count as 3/4; the area then rises over two slices, and the
        // Newtonian sum's slope term leaves it 3.9 % short.
        let h: f64 = newtonian_m2(&s, true).iter().sum();
        assert!(close(h, 2.0 * PI * r * r, 0.04), "newtonian {h}");
    }

    /// Decision 3, AERO-3: two parts that overlap (one clipped into the
    /// other) have their union's volume, and no dip in section where they
    /// overlap.
    #[test]
    fn overlapping_parts_have_their_union_s_volume_and_section() {
        let r = 1.0;
        let (_, s) = build(&[
            (cylinder(r, 3.0, 64), at(-1.0)),
            (cylinder(r, 3.0, 64), at(1.0)),
        ]);
        let volume: f64 = s.area.iter().sum::<f64>() * s.dx;
        assert!(close(volume, PI * r * r * 5.0, 0.02), "volume {volume}");
        let mut checked = 0;
        for (i, a) in s.area.iter().enumerate() {
            let y = s.x0 - i as f64 * s.dx;
            if y.abs() <= 2.0 {
                assert!(close(*a, PI * r * r, 0.02), "slice {i} at {y}: {a}");
                checked += 1;
            }
        }
        assert!(checked > 20, "{checked} slices");
    }

    /// AERO-8: the Sears–Haack body, the least wave drag for its length and
    /// volume, has the drag of its distribution as smoothed for every craft,
    /// near its closed form `D/q = 9π A_max² / (2 L²)`.
    #[test]
    fn a_sears_haack_body_has_its_closed_form_wave_drag() {
        let (l, r) = (10.0, 0.5);
        let (grid, s) = build(&[(sears_haack(l, r, 200), Pose::IDENTITY)]);
        let a_max = PI * r * r;
        let want = 9.0 * PI * a_max * a_max / (2.0 * l * l);
        let (forward, slices) = wave_drag_m2(&grid, &s, 1.0, true);
        let (backward, _) = wave_drag_m2(&grid, &s, 1.0, false);
        eprintln!(
            "Sears–Haack: forward {forward}, backward {backward}, closed form {want}, \
             error {:+.2} %; the exact distribution smoothed the same way {}",
            100.0 * (forward / want - 1.0),
            smoothed_sears_haack_drag(l, r, s.dx)
        );
        // The smoothing is deliberate forgiveness, FAR's tuning
        // ([`SIGMA_OF_LENGTH`]), not error: it takes about 12 % off this
        // body's drag. So the voxels are held to the exact distribution
        // smoothed the same way, and the closed form only loosely (the
        // integral itself is held to it in
        // `the_discrete_integral_has_the_closed_form`).
        let reference = smoothed_sears_haack_drag(l, r, s.dx);
        assert!(
            close(forward, reference, 0.05),
            "forward {forward}, smoothed reference {reference}"
        );
        assert!(close(forward, want, 0.15), "forward {forward}, want {want}");
        assert!(
            close(backward, forward, 0.02),
            "backward {backward}, forward {forward}"
        );
        assert_eq!(slices.len(), s.area.len());
        let sum: f64 = slices.iter().sum();
        assert!(
            (sum - forward).abs() <= 1e-9 * forward.abs(),
            "{sum} vs {forward}"
        );
    }

    /// The Sears–Haack area distribution sampled at `dx` (padded ahead and
    /// behind), smoothed as [`wave_drag_m2`] smooths a cut, and its drag.
    fn smoothed_sears_haack_drag(l: f64, r: f64, dx: f64) -> f64 {
        let n = (l / dx).round() as usize;
        let k = kernel_for(l, dx);
        let pad = 3 * k.len() + 2;
        let mut a = vec![0.0; pad];
        a.extend((0..n).map(|i| {
            let xi = (i as f64 + 0.5) / n as f64;
            PI * r * r * (4.0 * xi * (1.0 - xi)).powf(1.5)
        }));
        a.extend(vec![0.0; pad]);
        let (_, _, d2) = far_smooth(&a, &k, dx);
        von_karman(&d2, dx).iter().sum()
    }

    /// AERO-8: the discrete von Kármán integral of the Sears–Haack
    /// distribution, unsmoothed, is its closed form `9π A_max² / (2 L²)`.
    #[test]
    fn the_discrete_integral_has_the_closed_form() {
        let (l, r) = (10.0, 0.5);
        let want = 9.0 * PI * (PI * r * r).powi(2) / (2.0 * l * l);
        for n in [200, 400] {
            let dx = l / n as f64;
            let mut a = vec![0.0; 4];
            a.extend((0..n).map(|i| {
                let xi = (i as f64 + 0.5) / n as f64;
                PI * r * r * (4.0 * xi * (1.0 - xi)).powf(1.5)
            }));
            a.extend(vec![0.0; 4]);
            let (_, d2) = differences(&a, dx, 0.0, 0.0);
            let d: f64 = von_karman(&d2, dx).iter().sum();
            assert!(close(d, want, 0.02), "{n} slices: {d}, want {want}");
        }
    }

    /// The two bodies of the same area distribution, their drag at Mach 1
    /// checked.
    fn round_and_square_bodies() -> (Grid, Sections, Grid, Sections) {
        let r = 0.625;
        let nose = ogive(r, 2.0, 1.0, 12);
        let mut round = nose.clone();
        round.push((cylinder(r, 4.0, 64), at(-1.0)));
        let (g_round, s_round) = build(&round);
        // The brief's side is r√π, the area of the circle. But the round
        // body is a 64-gon, about 0.16 % less than πr², and its voxels
        // measure it to their own error. The rule is about equal area
        // distributions, so the square's side is that of the round body's
        // own section, measured mid-body.
        let mid = s_round.area.len() * 3 / 4;
        let side = s_round.area[mid].sqrt();
        let mut square = nose;
        square.push((cuboid([side / 2.0, 2.0, side / 2.0]), at(-1.0)));
        let (g_square, s_square) = build(&square);
        assert!(close(s_square.area[mid], s_round.area[mid], 0.002));
        let d = |g: &Grid, s: &Sections, m: f64| wave_drag_m2(g, s, m, true).0;
        let (r1, q1) = (d(&g_round, &s_round, 1.0), d(&g_square, &s_square, 1.0));
        eprintln!("Mach 1: round {r1}, square {q1}");
        assert!(close(q1, r1, 0.01), "Mach 1: round {r1}, square {q1}");
        (g_round, s_round, g_square, s_square)
    }

    /// AERO-8, the area rule: two bodies of the same area distribution have
    /// the same wave drag at Mach 1, whatever the shape of their sections.
    /// Only at Mach 1, where the Mach planes are normal to the axis and the
    /// cuts are the cross-sections themselves: above it the drag is that of
    /// the oblique cuts, which differ between a round and a square body of
    /// equal sections (where the square's corners begin behind a round nose),
    /// so their drag rightly differs.
    #[test]
    fn equal_area_distributions_have_equal_wave_drag() {
        round_and_square_bodies();
    }

    /// AERO-8, the supersonic area rule: above Mach 1 a body's wave drag is
    /// that of its oblique Mach-plane cuts, which for an axisymmetric body
    /// are the same at every roll angle.
    #[test]
    fn an_axisymmetric_body_has_the_same_oblique_cuts_at_every_roll() {
        let (g_round, s_round, _, _) = round_and_square_bodies();
        let rolls: Vec<f64> = wave_drag_by_roll(&g_round, &s_round, 1.2, true)
            .iter()
            .map(|r| r.iter().sum())
            .collect();
        assert_eq!(rolls.len(), ROLLS);
        let mean = rolls.iter().sum::<f64>() / rolls.len() as f64;
        eprintln!("rolls at Mach 1.2: {rolls:?}, mean {mean}");
        for (k, d) in rolls.iter().enumerate() {
            assert!(close(*d, mean, 0.01), "roll {k}: {d}, mean {mean}");
        }
    }

    /// AERO-8's example: wings added where the body narrows, its area kept
    /// that of the bare body, make less wave drag at Mach 1 than the same
    /// wings on a straight body.
    #[test]
    fn a_waisted_body_has_less_wave_drag_than_a_straight_one_with_the_same_wings() {
        let r = 0.625;
        let (span, chord, thickness) = (2.0, 1.5, 0.1);
        let r_waist = (r * r - 2.0 * span * thickness / PI).sqrt();
        let wing = |root: f64| -> [(PartShape, Pose); 2] {
            let side = |x: f64| Pose {
                position: [x, 0.0, 0.0],
                ..Pose::IDENTITY
            };
            [
                (plate(span, chord, thickness), side(-root)),
                (mirrored_x(&plate(span, chord, thickness)), side(root)),
            ]
        };
        // Nose from 2.5 to 5, body from −5 to 2.5, wings at mid-length.
        let nose = ogive(r, 2.5, 2.5, 12);
        let mut straight = nose.clone();
        straight.push((cylinder(r, 7.5, 64), at(-1.25)));
        straight.extend(wing(r));
        let mut waisted = nose;
        let half = chord / 2.0;
        waisted.push((frustum(r, r, -5.0, -half, 64), Pose::IDENTITY));
        waisted.push((frustum(r_waist, r_waist, -half, half, 64), Pose::IDENTITY));
        waisted.push((frustum(r, r, half, 2.5, 64), Pose::IDENTITY));
        waisted.extend(wing(r_waist));
        let (g_straight, s_straight) = build(&straight);
        let (g_waisted, s_waisted) = build(&waisted);
        let d_straight = wave_drag_m2(&g_straight, &s_straight, 1.0, true).0;
        let d_waisted = wave_drag_m2(&g_waisted, &s_waisted, 1.0, true).0;
        eprintln!("D(1): waisted {d_waisted}, straight {d_straight}");
        assert!(
            d_waisted < d_straight,
            "waisted {d_waisted}, straight {d_straight}"
        );
    }

    /// AERO-8: a body whose area changes abruptly begins its drag rise at a
    /// lower Mach number, and peaks higher, than a smooth one of the same
    /// length and volume. The cylinder's abrupt change that counts for the
    /// start of the rise is its flat front face, a shoulder (AERO-1); its
    /// flat base is not one, and the Sears–Haack body's slopes are none.
    #[test]
    fn the_drag_rise_begins_earlier_and_peaks_higher_for_an_abrupt_body() {
        let (l, r_max) = (10.0, 0.5);
        let volume = 3.0 * PI * PI * r_max * r_max * l / 16.0;
        let r_cylinder = (volume / (PI * l)).sqrt();
        let (g_smooth, s_smooth) = build(&[(sears_haack(l, r_max, 200), Pose::IDENTITY)]);
        let (g_blunt, s_blunt) = build(&[(cylinder(r_cylinder, l, 64), Pose::IDENTITY)]);
        let (m_smooth, m_blunt) = (
            critical_mach(&s_smooth, true),
            critical_mach(&s_blunt, true),
        );
        eprintln!("critical Mach: blunt {m_blunt}, smooth {m_smooth}");
        assert!(m_blunt < m_smooth, "blunt {m_blunt}, smooth {m_smooth}");
        let peak_smooth = wave_curve(&g_smooth, &s_smooth, true).0.at(1.0);
        let peak_blunt = wave_curve(&g_blunt, &s_blunt, true).0.at(1.0);
        eprintln!("D(1): blunt {peak_blunt}, smooth {peak_smooth}");
        assert!(
            peak_blunt > peak_smooth,
            "blunt {peak_blunt}, smooth {peak_smooth}"
        );
        // The curve's shape: none below the critical Mach, the rise to the
        // peak at Mach 1, the Newtonian drag from Mach 10.
        for (g, s, m_crit) in [
            (&g_smooth, &s_smooth, m_smooth),
            (&g_blunt, &s_blunt, m_blunt),
        ] {
            let (total, slices) = wave_curve(g, s, true);
            for &m in MACH_KNOTS.iter().filter(|&&m| m < m_crit) {
                assert_eq!(total.at(m), 0.0, "Mach {m}");
            }
            assert!(total.at((m_crit + 1.0) / 2.0) < total.at(1.0));
            let newtonian: f64 = newtonian_m2(s, true).iter().sum();
            assert!(close(total.at(10.0), newtonian, 1e-12));
            for &m in &MACH_KNOTS {
                let sum: f64 = slices.iter().map(|c| c.at(m)).sum();
                assert!(
                    (sum - total.at(m)).abs() <= 1e-9 * total.at(1.0),
                    "Mach {m}"
                );
            }
        }
    }

    /// FAR's base critical Mach by fineness (study §3.6), restated from the
    /// study so that the tests do not take it from the code they check.
    fn far_table(fr: f64) -> f64 {
        if fr <= 1.5 {
            0.285
        } else if fr <= 3.0 {
            0.33 * fr - 0.21
        } else if fr <= 4.0 {
            0.07 * fr + 0.57
        } else if fr <= 6.0 {
            0.025 * fr + 0.75
        } else if fr <= 10.0 {
            0.00625 * fr + 0.8625
        } else {
            0.925
        }
    }

    /// A body's critical Mach over FAR's table value for its fineness.
    fn of_table(s: &Sections) -> f64 {
        critical_mach(s, true) / far_table(fineness(s))
    }

    /// How the front of [`body`] ends.
    #[derive(Clone, Copy, Debug)]
    enum Nose {
        Flat,
        /// A cone two diameters long.
        Cone,
        /// A tangent ogive two diameters long.
        Ogive,
        /// A cone this many diameters long.
        ConeOf(f64),
        /// A cap 0.55 of the diameter across and a quarter of a diameter
        /// long, flat on the stack: a probe core sitting on a wider tank.
        Cap,
    }

    /// How the tail of [`body`] ends.
    #[derive(Clone, Copy, Debug)]
    enum Tail {
        Flat,
        /// A boat-tail: a frustum 1.5 radii long to 0.6 of the radius.
        Boat,
    }

    /// A 1.25 m stack 8 m long along +Y (×`k`), its nose and tail as
    /// given.
    fn body(k: f64, nose: Nose, tail: Tail) -> Vec<(PartShape, Pose)> {
        body_of(k, 8.0, nose, tail)
    }

    /// [`body`] with a stack `length` m long (×`k`).
    fn body_of(k: f64, length: f64, nose: Nose, tail: Tail) -> Vec<(PartShape, Pose)> {
        let r = 0.625 * k;
        let len = length * k;
        let mut parts = vec![(cylinder(r, len, 64), at(len / 2.0))];
        match nose {
            Nose::Flat => {}
            Nose::Cone => parts.push((frustum(r, 0.0, len, len + 4.0 * r, 64), Pose::IDENTITY)),
            Nose::Ogive => parts.extend(ogive(r, 4.0 * r, len, 40)),
            Nose::ConeOf(d) => {
                parts.push((frustum(r, 0.0, len, len + 2.0 * d * r, 64), Pose::IDENTITY))
            }
            Nose::Cap => parts.push((
                frustum(0.55 * r, 0.55 * r, len, len + 0.5 * r, 64),
                Pose::IDENTITY,
            )),
        }
        match tail {
            Tail::Flat => {}
            Tail::Boat => parts.push((frustum(0.6 * r, r, -1.5 * r, 0.0, 64), Pose::IDENTITY)),
        }
        parts
    }

    /// A cone-nosed stack along +Y (×`k`): a 0.625 m part 2 m long and a
    /// 1.25 m part 6 m long (an unfaired step to twice the size; a step
    /// between parts of similar size, 0.8 m to 1.25 m, costs nothing), the narrow one ahead (`narrow_ahead`, a step
    /// up read nose to tail) or behind (a step down), joined by a plain
    /// step or, `adapter`, by a frustum 1 m long in place of 1 m of the
    /// narrow part.
    fn two_widths(k: f64, narrow_ahead: bool, adapter: bool) -> Vec<(PartShape, Pose)> {
        let (wide, narrow) = (0.625 * k, 0.3125 * k);
        let (w_len, n_len) = (6.0 * k, 2.0 * k);
        let a_len = if adapter { 1.0 * k } else { 0.0 };
        let mut parts = Vec::new();
        // Bottom to top.
        let (lower, lower_len, upper, upper_len) = if narrow_ahead {
            (wide, w_len, narrow, n_len - a_len)
        } else {
            (narrow, n_len - a_len, wide, w_len)
        };
        parts.push((cylinder(lower, lower_len, 64), at(lower_len / 2.0)));
        let mut y = lower_len;
        if adapter {
            parts.push((frustum(lower, upper, y, y + a_len, 64), Pose::IDENTITY));
            y += a_len;
        }
        parts.push((cylinder(upper, upper_len, 64), at(y + upper_len / 2.0)));
        y += upper_len;
        parts.push((frustum(upper, 0.0, y, y + 4.0 * upper, 64), Pose::IDENTITY));
        parts
    }

    /// AERO-8, study §3.6: a slender smooth body (Sears–Haack, or a
    /// tangent-ogive nose with a boat-tail, at fineness 10 or more) begins
    /// its drag rise at FAR's table value for its fineness: its gentle
    /// slopes are no shoulder.
    #[test]
    fn a_slender_smooth_body_begins_its_rise_at_far_s_table_value() {
        for (name, parts) in [
            (
                "Sears–Haack FR 10",
                vec![(sears_haack(10.0, 0.5, 200), Pose::IDENTITY)],
            ),
            (
                "Sears–Haack FR 15",
                vec![(sears_haack(15.0, 0.5, 200), Pose::IDENTITY)],
            ),
            (
                "ogive, boat-tail",
                body_of(1.0, 11.0, Nose::Ogive, Tail::Boat),
            ),
        ] {
            let (_, s) = build(&parts);
            let fr = fineness(&s);
            eprintln!(
                "{name}: FR {fr}, M_crit {}, table {}",
                critical_mach(&s, true),
                far_table(fr)
            );
            assert!(fr >= 10.0, "{name}: FR {fr}");
            assert!(close(of_table(&s), 1.0, 0.01), "{name}: {}", of_table(&s));
        }
    }

    /// AERO-1, AERO-8: a blunt front face is a shoulder and a nose cone
    /// fixes it. A flat-faced cylinder begins its rise clearly below FAR's
    /// table value; the same stack under a cone or an ogive at it.
    #[test]
    fn a_blunt_front_lowers_the_critical_mach_and_a_nose_cone_fixes_it() {
        let (_, flat) = build(&body(1.0, Nose::Flat, Tail::Flat));
        let (_, cone) = build(&body(1.0, Nose::Cone, Tail::Flat));
        let (_, ogive) = build(&body(1.0, Nose::Ogive, Tail::Flat));
        let (m_flat, m_cone, m_ogive) = (
            critical_mach(&flat, true),
            critical_mach(&cone, true),
            critical_mach(&ogive, true),
        );
        eprintln!(
            "flat {m_flat} ({}), cone {m_cone} ({}), ogive {m_ogive} ({})",
            of_table(&flat),
            of_table(&cone),
            of_table(&ogive)
        );
        assert!(m_flat < m_cone && m_flat < m_ogive);
        assert!(of_table(&flat) < 0.8, "flat {}", of_table(&flat));
        assert!(of_table(&cone) > 0.97, "cone {}", of_table(&cone));
        assert!(
            close(of_table(&ogive), 1.0, 0.01),
            "ogive {}",
            of_table(&ogive)
        );
    }

    /// AERO-1: the base is not a shoulder (the flow separates there, and
    /// that is the base drag's cost): a flat base and a boat-tail on
    /// otherwise equal nosed bodies begin their rise at the same Mach, as
    /// far as their fineness differs not.
    #[test]
    fn a_flat_base_and_a_boat_tail_have_the_same_critical_mach() {
        for nose in [Nose::Cone, Nose::Ogive] {
            let (_, flat) = build(&body(1.0, nose, Tail::Flat));
            let (_, boat) = build(&body(1.0, nose, Tail::Boat));
            eprintln!(
                "{nose:?}: flat base {} ({}), boat-tail {} ({})",
                critical_mach(&flat, true),
                of_table(&flat),
                critical_mach(&boat, true),
                of_table(&boat)
            );
            assert!(
                close(of_table(&flat), of_table(&boat), 0.01),
                "{nose:?}: flat {}, boat {}",
                of_table(&flat),
                of_table(&boat)
            );
        }
    }

    /// AERO-1, AERO-8: an internal step up in section (a narrow part ahead
    /// of a wider one, read nose to tail) is a shoulder: the stack begins
    /// its rise earlier than the same stack with an adapter in its place. A
    /// step down (a wider part ahead of a narrower one) is not.
    #[test]
    fn a_step_up_is_a_shoulder_and_a_step_down_is_not() {
        let m = |narrow_ahead, adapter| {
            critical_mach(&build(&two_widths(1.0, narrow_ahead, adapter)).1, true)
        };
        let (up, up_faired) = (m(true, false), m(true, true));
        let (down, down_faired) = (m(false, false), m(false, true));
        eprintln!("step up {up}, faired {up_faired}; step down {down}, faired {down_faired}");
        assert!(up < 0.95 * up_faired, "step up {up}, faired {up_faired}");
        assert!(
            close(down, down_faired, 0.01),
            "step down {down}, faired {down_faired}"
        );
    }

    /// `parts` turned end for end (half a turn about X).
    fn flipped(parts: &[(PartShape, Pose)]) -> Vec<(PartShape, Pose)> {
        parts
            .iter()
            .map(|(shape, p)| {
                let [x, y, z, w] = p.rotation;
                let pose = Pose {
                    position: [p.position[0], -p.position[1], -p.position[2]],
                    rotation: [w, -z, y, -x],
                };
                (shape.clone(), pose)
            })
            .collect()
    }

    /// AERO-1, AERO-8: the face that meets the flow is the front face, from
    /// either end. A body turned end for end and flown tail first begins
    /// its rise where the body itself does flown nose first, and a body
    /// flown tail first is judged by its tail: a cone-nosed stack with a
    /// flat base meets the flow tail first with a blunt face.
    #[test]
    fn the_critical_mach_is_judged_from_the_end_that_meets_the_flow() {
        for parts in [
            body(1.0, Nose::Cone, Tail::Flat),
            body(1.0, Nose::Flat, Tail::Boat),
            two_widths(1.0, true, false),
            two_widths(1.0, false, false),
        ] {
            let (_, s) = build(&parts);
            let (_, f) = build(&flipped(&parts));
            let (ahead, behind) = (critical_mach(&s, true), critical_mach(&f, false));
            eprintln!("nose first {ahead}, turned and tail first {behind}");
            assert!(close(behind, ahead, 0.005), "{ahead} vs {behind}");
        }
        let (_, s) = build(&body(1.0, Nose::Cone, Tail::Flat));
        let (ahead, tail_first) = (critical_mach(&s, true), critical_mach(&s, false));
        eprintln!("cone nose, flat base: nose first {ahead}, tail first {tail_first}");
        assert!(tail_first < 0.8 * ahead, "{ahead} vs {tail_first}");
    }

    /// [`body`]'s flat-topped stack (1.25 m, 8 m) with a column of `share`
    /// of its section and `h` m tall on top, its top flat (`Top::Flat`),
    /// under a cone two of its diameters long (`Top::Cone`), or flat and
    /// widening to the stack along a frustum two stack diameters long
    /// (`Top::Fair`).
    fn column(share: f64, h: f64, top: Top) -> Vec<(PartShape, Pose)> {
        let (r, len) = (0.625, 8.0);
        let rc = r * share.sqrt();
        let mut parts = body(1.0, Nose::Flat, Tail::Flat);
        let mut y = len;
        if let Top::Fair = top {
            parts.push((frustum(r, rc, y, y + 2.5, 64), Pose::IDENTITY));
            y += 2.5;
        }
        parts.push((cylinder(rc, h, 64), at(y + h / 2.0)));
        if let Top::Cone = top {
            parts.push((
                frustum(rc, 0.0, y + h, y + h + 4.0 * rc, 64),
                Pose::IDENTITY,
            ));
        }
        parts
    }

    #[derive(Clone, Copy)]
    enum Top {
        Flat,
        Cone,
        Fair,
    }

    /// AERO-1: a blunt nose built of steps (a narrower column on a flat
    /// top, as a probe core on a tank) is one blunt nose. While the column
    /// is no taller than the reach gathers whole (half a diameter), it
    /// reads as both its steps together (each read alone, the other
    /// faired), and begins its drag rise no later than either alone.
    #[test]
    fn a_blunt_nose_of_steps_is_one_blunt_nose() {
        for share in [0.5, 0.56, 0.3] {
            for h in [0.1, 0.15, 0.2, 0.3, 0.45, 0.6] {
                assert!(h <= 0.5 * 1.25);
                let (_, s) = build(&column(share, h, Top::Flat));
                let (_, face) = build(&column(share, h, Top::Fair));
                let (_, step) = build(&column(share, h, Top::Cone));
                let reading = largest_step_up(&s, true);
                let alone = (largest_step_up(&face, true), largest_step_up(&step, true));
                let m = critical_mach(&s, true);
                let m_alone = critical_mach(&face, true).min(critical_mach(&step, true));
                eprintln!("share {share}, {h} m: reads {reading} against {alone:?}; M_crit {m}, alone {m_alone}");
                assert!(
                    reading >= (alone.0 + alone.1).min(1.0) - 0.02,
                    "share {share}, {h} m"
                );
                assert!(
                    m <= m_alone * (1.0 + 1e-9),
                    "share {share}, {h} m: {m} against {m_alone}"
                );
            }
        }
    }

    /// AERO-1, AERO-8: a column on a flat top made taller changes the
    /// critical Mach smoothly: by no more than 0.03 for each 0.1 m, from
    /// 0.1 m to two diameters (half and three tenths of the section).
    #[test]
    fn a_column_s_critical_mach_is_continuous_in_its_height() {
        for share in [0.5, 0.3] {
            let m: Vec<f64> = (1..=25)
                .map(|k| critical_mach(&build(&column(share, 0.1 * k as f64, Top::Flat)).1, true))
                .collect();
            eprintln!("share {share}: {m:?}");
            for (k, pair) in m.windows(2).enumerate() {
                assert!(
                    (pair[1] - pair[0]).abs() <= 0.03,
                    "share {share}, {} m: {pair:?}",
                    0.1 * (k + 1) as f64
                );
            }
        }
    }

    /// A staircase nose on [`body`]'s stack: `n` steps of radius up to the
    /// stack's, each `step` m long (the last onto the stack itself).
    fn staircase(n: usize, step: f64) -> Vec<(PartShape, Pose)> {
        let (r, len) = (0.625, 8.0);
        let mut parts = body(1.0, Nose::Flat, Tail::Flat);
        for k in 1..n {
            let rk = r * (n - k) as f64 / n as f64;
            let y = len + (k - 1) as f64 * step;
            parts.push((cylinder(rk, step, 64), at(y + step / 2.0)));
        }
        parts
    }

    /// AERO-1: a staircase is never blunter than a flat top of the same
    /// length; for the same rise over the same length, more and smaller
    /// steps never read blunter; and a staircase whose envelope is a cone
    /// two diameters long (forgiven) reads as forgiven.
    #[test]
    fn a_staircase_is_read_by_its_steps_and_their_spacing() {
        for (n, step) in [(8, 0.1), (8, 0.2), (4, 0.3), (2, 0.5)] {
            let (_, s) = build(&staircase(n, step));
            let length = 8.0 + (n - 1) as f64 * step;
            let (_, flat) = build(&body_of(1.0, length, Nose::Flat, Tail::Flat));
            let (m, m_flat) = (critical_mach(&s, true), critical_mach(&flat, true));
            eprintln!(
                "{n} steps of {step} m: reads {}, M_crit {m}; flat {m_flat}",
                largest_step_up(&s, true)
            );
            assert!(largest_step_up(&s, true) <= largest_step_up(&flat, true) + 1e-9);
            assert!(
                m >= m_flat * (1.0 - 1e-9),
                "{n} × {step}: {m} against {m_flat}"
            );
        }
        let mut last = f64::INFINITY;
        for n in [2, 4, 8, 16] {
            let reading = largest_step_up(&build(&staircase(n, 1.6 / (n - 1) as f64)).1, true);
            eprintln!("1.6 m in {n} steps: {reading}");
            assert!(reading <= last + 0.02, "{n} steps: {reading} after {last}");
            last = reading;
        }
        let (_, stair) = build(&staircase(16, 2.5 / 15.0));
        let reading = largest_step_up(&stair, true);
        eprintln!("a cone of two diameters in 16 steps: {reading}");
        assert!(reading <= STEP_FORGIVEN, "{reading}");
    }

    /// A slender stack (fineness about 25): a 1.25 m part 30 m long, a
    /// frustum `l` m long narrowing to a 0.625 m part `narrow` m long, under
    /// a cone two of its diameters long.
    fn slender_step(l: f64, narrow_len: f64) -> Vec<(PartShape, Pose)> {
        let (wide, narrow) = (0.625, 0.3125);
        let mut parts = vec![(cylinder(wide, 30.0, 64), at(15.0))];
        let mut y = 30.0;
        if l > 0.0 {
            parts.push((frustum(wide, narrow, y, y + l, 64), Pose::IDENTITY));
            y += l;
        }
        parts.push((cylinder(narrow, narrow_len, 64), at(y + narrow_len / 2.0)));
        y += narrow_len;
        parts.push((
            frustum(narrow, 0.0, y, y + 4.0 * narrow, 64),
            Pose::IDENTITY,
        ));
        parts
    }

    /// [`slender_step`]'s 1.25 m part 30 m long, then (toward the nose) a
    /// frustum `ramp` m long to half its radius, a face onto a column of
    /// 0.3 of its radius `column` m long, and a cone two of its diameters
    /// long: a face straight into a ramp.
    fn face_ramp(ramp: f64, column: f64) -> Vec<(PartShape, Pose)> {
        let r = 0.625;
        let mut parts = vec![(cylinder(r, 30.0, 64), at(15.0))];
        let mut y = 30.0;
        if ramp > 0.0 {
            parts.push((frustum(r, 0.5 * r, y, y + ramp, 64), Pose::IDENTITY));
            y += ramp;
        } else {
            parts.push((cylinder(0.5 * r, 0.01, 64), at(y + 0.005)));
        }
        parts.push((cylinder(0.3 * r, column, 64), at(y + column / 2.0)));
        y += column;
        parts.push((frustum(0.3 * r, 0.0, y, y + 1.2 * r, 64), Pose::IDENTITY));
        parts
    }

    /// [`slender_step`]'s 1.25 m part 30 m long, then a column of 0.75 of
    /// its radius `gap` m long, a column of half its radius 1 m long and a
    /// cone two of its diameters long: two steps `gap` apart.
    fn two_steps(gap: f64) -> Vec<(PartShape, Pose)> {
        let r = 0.625;
        let mut parts = vec![(cylinder(r, 30.0, 64), at(15.0))];
        parts.push((cylinder(0.75 * r, gap, 64), at(30.0 + gap / 2.0)));
        let y = 30.0 + gap;
        parts.push((cylinder(0.5 * r, 1.0, 64), at(y + 0.5)));
        parts.push((
            frustum(0.5 * r, 0.0, y + 1.0, y + 1.0 + 2.0 * r, 64),
            Pose::IDENTITY,
        ));
        parts
    }

    /// Decision 0, AERO-1: on a slender body, a face straight into a ramp
    /// (the ramp 0 to 0.4 m long, the column ahead of the face 0.3, 1 and
    /// 2 m long, so that the slices fall differently) and two steps (0.5 to 0.75 to 1 of the
    /// radius, 0.1 to 0.5 m apart) never read gentler on the debris budget
    /// or 60k than on 250k, by more than the band's tolerance (8 %).
    #[test]
    fn a_face_in_a_longer_rise_is_still_a_face() {
        let shapes: Vec<(String, Vec<(PartShape, Pose)>)> = [0.3, 1.0, 2.0]
            .iter()
            .flat_map(|&c| (0..=10).map(move |k| (c, 0.04 * k as f64)))
            .map(|(c, l)| {
                (
                    format!("face into a ramp of {l:.2} m, column {c} m"),
                    face_ramp(l, c),
                )
            })
            .chain(
                (1..=5)
                    .map(|k| 0.1 * k as f64)
                    .map(|g| (format!("two steps {g:.1} m apart"), two_steps(g))),
            )
            .collect();
        for (name, parts) in &shapes {
            let fine = critical_mach(&build_on(parts, 250_000).1, true);
            for budget in [20_000, 60_000] {
                let (_, sc) = build_on(parts, budget);
                let coarse = critical_mach(&sc, true);
                eprintln!(
                    "{name}: {budget} {coarse} (reads {}), 250k {fine}",
                    largest_step_up(&sc, true)
                );
                assert!(
                    coarse <= fine * 1.08,
                    "{name}: {budget} {coarse} against {fine}"
                );
            }
        }
    }

    /// Decision 0, AERO-1: a step up on a slender body (fineness about 25,
    /// the shape of a dropped booster, built on the debris budget) made a
    /// frustum of growing length `l`, 0 to 0.4 m: on every budget (20k,
    /// 60k, 250k) the critical Mach never falls as `l` grows, but for 0.01
    /// of the voxels' noise; it is never later than 250k's by more than the
    /// band's tolerance (8 %); and it is within that tolerance of 250k
    /// either way wherever `l` is longer than `2σ` and two of the coarser
    /// grid's slices. Shorter, the coarser grid cannot tell the frustum from
    /// a step (two or three slices split it as they split a step) and may
    /// read it as the step, the steeper of the two. With the part ahead 0.5, 1 and 3 m long, so that the
    /// slices fall differently.
    #[test]
    fn a_shorter_frustum_is_never_a_gentler_step() {
        let ls: Vec<f64> = (0..=20).map(|k| 0.02 * k as f64).collect();
        for narrow_len in [0.5, 1.0, 3.0] {
            let at_budget = |budget: u32| -> Vec<(f64, f64)> {
                ls.iter()
                    .map(|&l| {
                        let (_, s) = build_on(&slender_step(l, narrow_len), budget);
                        (critical_mach(&s, true), s.dx)
                    })
                    .collect()
            };
            let fine = at_budget(250_000);
            for budget in [20_000, 60_000, 250_000] {
                let m = if budget == 250_000 {
                    fine.clone()
                } else {
                    at_budget(budget)
                };
                eprintln!(
                    "part ahead {narrow_len} m, {budget}: {:?}",
                    m.iter()
                        .map(|x| (x.0 * 1000.0).round() / 1000.0)
                        .collect::<Vec<_>>()
                );
                for k in 0..m.len() {
                    if k > 0 {
                        assert!(
                            m[k].0 >= m[k - 1].0 - 0.01,
                            "{narrow_len} m, {budget}, l {}: {m:?}",
                            ls[k]
                        );
                    }
                    // σ is 0.125 m.
                    let resolved = ls[k] >= 0.25 + 2.0 * m[k].1;
                    let (coarse, fine) = (m[k].0, fine[k].0);
                    assert!(
                        coarse <= fine * 1.08,
                        "{narrow_len} m, {budget}, l {}: {coarse} against {fine}",
                        ls[k]
                    );
                    if resolved {
                        assert!(
                            close(coarse, fine, 0.08),
                            "{narrow_len} m, {budget}, l {}: {coarse} against {fine}",
                            ls[k]
                        );
                    }
                }
            }
        }
    }

    /// A rod far thinner than its slices are many (5 cm across, 100 m
    /// long: about 10,000 slices, σ half a slice) is read on at most
    /// [`MAX_SHOULDER_SAMPLES`] samples, and its flat front face still
    /// reads whole.
    #[test]
    fn a_long_thin_rod_is_read_on_a_bounded_number_of_samples() {
        let (_, s) = build(&[(cylinder(0.025, 100.0, 16), Pose::IDENTITY)]);
        assert!(
            s.faired.len() * 32 > MAX_SHOULDER_SAMPLES,
            "{} slices",
            s.faired.len()
        );
        let reading = largest_step_up(&s, true);
        eprintln!("{} slices: reads {reading}", s.faired.len());
        assert!(reading > 0.95, "{reading}");
    }

    /// A test shape at scale `k`.
    type Scaled = fn(f64) -> Vec<(PartShape, Pose)>;

    /// AERO-1: the critical Mach is a property of the shape, not of its
    /// size: every test shape at ×0.5, ×1 and ×2 gives the same.
    #[test]
    fn the_critical_mach_does_not_depend_on_the_scale() {
        let shapes: [(&str, Scaled); 4] = [
            ("flat cylinder", |k| body(k, Nose::Flat, Tail::Flat)),
            ("cone, boat-tail", |k| body(k, Nose::Cone, Tail::Boat)),
            ("step up", |k| two_widths(k, true, false)),
            ("step down", |k| two_widths(k, false, false)),
        ];
        for (name, shape) in shapes {
            let m: Vec<f64> = [0.5, 1.0, 2.0]
                .iter()
                .map(|&k| critical_mach(&build(&shape(k)).1, true))
                .collect();
            eprintln!("{name} at ×0.5, ×1, ×2: {m:?}");
            for x in &m {
                assert!(close(*x, m[1], 1e-6), "{name}: {m:?}");
            }
        }
    }

    /// Decision 0: the critical Mach does not depend on the voxels' size.
    /// Every test shape on 20k (`build::BUDGET_DEBRIS`), 60k and 120k cells
    /// against a controlled vessel's 250k (`BUDGET_CONTROLLED`): within 1.5
    /// % where its reading is forgiven or a whole face on both, within 8 %
    /// where either lies on the rise between; where `σ` spans under one and
    /// a half slices of the coarser grid, only never gentler by more than
    /// that (a rise the slices cannot resolve reads as the steeper of what
    /// it may be: a cone half a diameter long on a body of fineness 20 or 30
    /// at 20k reads as a face). Among the shapes are cones
    /// across the band of slopes where a rise turns abrupt (0.9, 0.75, 0.6,
    /// 0.5 and 0.45 diameters long: 29° to 48°) and steeper (0.4, 0.35),
    /// cones and an ogive below it, a probe core's cap, steps up and down,
    /// and slender bodies (fineness 20 and 30) with a cone half a diameter
    /// long or a flat nose.
    ///
    /// 8 %, not 2: a cone on the band is read by the slope the voxels give
    /// its surface, fitted over `2σ`, and that slope moves by up to about 3
    /// % between budgets where `σ` spans fewer than two or three slices
    /// (every budget but 250k for these bodies; the limit
    /// [`largest_step_up`] states). On the band the smoothstep and the
    /// mapping to `c` turn that into up to about 7.5 % of the critical Mach
    /// (a cone 0.5 diameters long at 20k, a slender body's at 120k); the
    /// most seen is 7.7 %. Off the band, faces and fairings, the reading
    /// does not depend on the budget.
    #[test]
    fn the_critical_mach_does_not_depend_on_the_budget() {
        let shapes = [
            ("flat cylinder", body(1.0, Nose::Flat, Tail::Flat)),
            ("cone, boat-tail", body(1.0, Nose::Cone, Tail::Boat)),
            ("ogive", body(1.0, Nose::Ogive, Tail::Flat)),
            ("cone 1.5 D", body(1.0, Nose::ConeOf(1.5), Tail::Flat)),
            ("cone 1.25 D", body(1.0, Nose::ConeOf(1.25), Tail::Flat)),
            ("cone 0.9 D", body(1.0, Nose::ConeOf(0.9), Tail::Flat)),
            ("cone 0.75 D", body(1.0, Nose::ConeOf(0.75), Tail::Flat)),
            ("cone 0.6 D", body(1.0, Nose::ConeOf(0.6), Tail::Flat)),
            ("cone 0.5 D", body(1.0, Nose::ConeOf(0.5), Tail::Flat)),
            ("cone 0.45 D", body(1.0, Nose::ConeOf(0.45), Tail::Flat)),
            ("cone 0.4 D", body(1.0, Nose::ConeOf(0.4), Tail::Flat)),
            ("cone 0.35 D", body(1.0, Nose::ConeOf(0.35), Tail::Flat)),
            ("cap", body(1.0, Nose::Cap, Tail::Flat)),
            (
                "FR 20, cone 0.5 D",
                body_of(1.0, 24.4, Nose::ConeOf(0.5), Tail::Flat),
            ),
            ("FR 20, flat", body_of(1.0, 25.0, Nose::Flat, Tail::Flat)),
            (
                "FR 30, cone 0.5 D",
                body_of(1.0, 36.9, Nose::ConeOf(0.5), Tail::Flat),
            ),
            ("FR 30, flat", body_of(1.0, 37.5, Nose::Flat, Tail::Flat)),
            ("step up", two_widths(1.0, true, false)),
            ("step down", two_widths(1.0, false, false)),
            (
                "Sears–Haack",
                vec![(sears_haack(10.0, 0.5, 200), Pose::IDENTITY)],
            ),
        ];
        for (name, parts) in &shapes {
            let (_, sf) = build_on(parts, 250_000);
            let (fine, fine_step) = (critical_mach(&sf, true), largest_step_up(&sf, true));
            for budget in [20_000, 60_000, 120_000] {
                let (_, sc) = build_on(parts, budget);
                let (coarse, step) = (critical_mach(&sc, true), largest_step_up(&sc, true));
                eprintln!(
                    "{name}: {budget} {coarse} (step {step}), 250k {fine} (step {fine_step})"
                );
                let sigma_slices = 0.1 * 2.0 * (sc.max_area_m2 / PI).sqrt() / sc.dx;
                let settled = |x: f64| x <= STEP_FORGIVEN || x >= 0.99;
                let tolerance = if settled(step) && settled(fine_step) {
                    0.015
                } else {
                    0.08
                };
                // Never gentler than 250k by more than the tolerance; where σ
                // spans under one and a half slices, steeper as far as the
                // slices cannot resolve (the limit `largest_step_up` states).
                assert!(
                    coarse <= fine * (1.0 + tolerance),
                    "{name}: {budget} {coarse}, 250k {fine} (σ {sigma_slices} slices)"
                );
                if sigma_slices >= 1.5 {
                    assert!(
                        close(coarse, fine, tolerance),
                        "{name}: {budget} {coarse}, 250k {fine} (σ {sigma_slices} slices)"
                    );
                }
            }
        }
    }

    /// AERO-9, FAR's flatness (audit row 4): a section twice as wide as it
    /// is deep has `F = (λ_max/λ_min)^¼ = √2`, its flat normal across the
    /// wide side (along the narrow one).
    #[test]
    fn flatness_is_the_fourth_root_of_the_moments_ratio() {
        let (_, s) = build(&[(cuboid([1.0, 2.0, 0.5]), Pose::IDENTITY)]);
        assert_eq!(s.axis, 1);
        let mut checked = 0;
        for i in 0..s.area.len() {
            let y = s.x0 - i as f64 * s.dx;
            if y.abs() <= 1.5 {
                assert!(
                    close(s.flatness[i], 2f64.sqrt(), 0.03),
                    "slice {i}: {}",
                    s.flatness[i]
                );
                // The normal of the flat section: along the 1 m side (Z).
                assert!(s.flat_normal[i][2].abs() > 0.999, "{:?}", s.flat_normal[i]);
                checked += 1;
            }
        }
        assert!(checked > 10);
        // A round section is not flat.
        let (_, s) = build(&[(cylinder(0.625, 6.0, 64), Pose::IDENTITY)]);
        let mid = s.area.len() / 2;
        assert!(close(s.flatness[mid], 1.0, 0.03), "{}", s.flatness[mid]);
    }

    /// Decision 8: every slice with area shares it out among its parts, the
    /// weights summing to one; a slice goes to the parts it has faces of.
    #[test]
    fn shares_sum_to_one() {
        let r = 0.625;
        let parts = vec![
            (cylinder(r, 2.0, 64), at(-1.0)),
            (cylinder(r, 2.0, 64), at(1.0)),
            (
                plate(1.5, 1.0, 0.05),
                Pose {
                    position: [-r, -1.0, 0.0],
                    ..Pose::IDENTITY
                },
            ),
        ];
        let (_, s) = build(&parts);
        let mut fin_slices = 0;
        for (i, share) in s.share.iter().enumerate() {
            if s.area[i] <= 0.0 {
                continue;
            }
            let sum: f64 = share.iter().map(|(_, w)| w).sum();
            assert!((sum - 1.0).abs() < 1e-12, "slice {i}: {share:?}");
            assert!(share.iter().all(|(p, w)| *p < 3 && *w > 0.0));
            assert!(share.windows(2).all(|w| w[0].0 < w[1].0));
            let y = s.x0 - i as f64 * s.dx;
            let has_fin = share.iter().any(|(p, _)| *p == 2);
            if (y + 1.0).abs() < 0.45 {
                assert!(has_fin, "slice {i} at {y}: {share:?}");
                fin_slices += 1;
            }
            if (y + 1.0).abs() > 0.55 {
                assert!(!has_fin, "slice {i} at {y}: {share:?}");
            }
        }
        assert!(fin_slices > 5);
    }

    /// A Mach number past the last knot oblique cuts are taken at is held to
    /// it: no unbounded lean of the cuts, nothing that is not a number.
    #[test]
    fn a_huge_mach_is_held_to_the_last_oblique_knot() {
        let (grid, s) = build(&[(cylinder(0.5, 3.0, 32), Pose::IDENTITY)]);
        let at_max = wave_drag_m2(&grid, &s, MAX_WAVE_MACH, true);
        assert!(at_max.0.is_finite());
        for m in [8.0, 1e6, 1e300, f64::INFINITY] {
            assert_eq!(wave_drag_m2(&grid, &s, m, true), at_max, "Mach {m}");
        }
        let nan = wave_drag_m2(&grid, &s, f64::NAN, true);
        assert!(nan.0.is_finite());
    }

    /// Nothing to slice: no slices, no drag, nothing that is not a number.
    #[test]
    fn an_empty_grid_has_no_sections() {
        let grid = voxelise(&[], VESSEL);
        let s = sections(&grid, &[], longest_axis(&grid));
        assert!(s.area.is_empty() && s.share.is_empty());
        assert_eq!(s.length_m, 0.0);
        assert_eq!(wave_drag_m2(&grid, &s, 1.5, true), (0.0, Vec::new()));
        let (total, slices) = wave_curve(&grid, &s, false);
        assert_eq!(total, MachCurve::zero());
        assert!(slices.is_empty());
        assert!(critical_mach(&s, true).is_finite());
    }

    /// FAR's clamp on the flatness: at most 10, and 1 for moments that are
    /// not numbers.
    #[test]
    fn flatness_is_clamped_to_ten() {
        assert_eq!(principal(1e9, 0.0, 1.0).0, MAX_FLATNESS);
        assert!(close(principal(16.0, 0.0, 1.0).0, 2.0, 1e-12));
        assert_eq!(principal(f64::NAN, 0.0, 1.0).0, 1.0);
        assert_eq!(principal(1.0, 0.0, 0.0).0, 1.0);
    }

    /// The sum over slices of the pressure and base curves at `mach`, `D/q`
    /// in m² (skin friction is the body's own term, Task 4).
    fn pressure_drag(grid: &Grid, s: &Sections, mach: f64, forward: bool) -> f64 {
        let (pressure, base) = pressure_curves(grid, s, forward);
        pressure.iter().chain(&base).map(|c| c.at(mach)).sum()
    }

    /// A stack along Y of three cylinders 2 m long, the middle one of
    /// radius `r_middle`, the others 0.625 m (1.25 m across), topped with a
    /// cone of fineness 2 (`cone`) or left flat.
    fn stack(r_middle: f64, cone: bool) -> Vec<(PartShape, Pose)> {
        let r = 0.625;
        let mut parts = vec![
            (cylinder(r, 2.0, 64), at(1.0)),
            (cylinder(r_middle, 2.0, 64), at(3.0)),
            (cylinder(r, 2.0, 64), at(5.0)),
        ];
        if cone {
            parts.push((frustum(r, 0.0, 6.0, 6.0 + 4.0 * r, 64), Pose::IDENTITY));
        }
        parts
    }

    /// Audit row 7, AERO-7: a closed body's pressure drag (with its base)
    /// is drag, never thrust, at every Mach and from either end; its base
    /// term is drag slice by slice. On a coarse grid (4,000 cells), for
    /// time, and the stack on the vessel's budget too.
    #[test]
    fn the_pressure_drag_of_a_closed_body_is_not_negative() {
        let bodies: Vec<(&str, Vec<(PartShape, Pose)>)> = vec![
            ("cylinder", vec![(cylinder(0.625, 6.0, 64), Pose::IDENTITY)]),
            (
                "cone",
                vec![(frustum(0.625, 0.0, -2.0, 2.0, 64), Pose::IDENTITY)],
            ),
            (
                "sears-haack",
                vec![(sears_haack(10.0, 0.5, 200), Pose::IDENTITY)],
            ),
            ("stack", stack(0.55, true)),
        ];
        let stack_fine = stack(0.55, true);
        let cases = bodies
            .iter()
            .map(|(name, parts)| (*name, parts, 4_000))
            .chain([("stack, fine", &stack_fine, VESSEL)]);
        for (name, parts, budget) in cases {
            let (grid, s) = build_on(parts, budget);
            for forward in [true, false] {
                let (pressure, base) = pressure_curves(&grid, &s, forward);
                assert_eq!(pressure.len(), s.area.len());
                assert_eq!(base.len(), s.area.len());
                for &m in &MACH_KNOTS {
                    let d: f64 = pressure.iter().chain(&base).map(|c| c.at(m)).sum();
                    assert!(d.is_finite() && d >= 0.0, "{name} {forward} Mach {m}: {d}");
                    for c in &base {
                        assert!(c.at(m) >= 0.0, "{name} {forward} Mach {m}");
                    }
                }
            }
        }
    }

    /// AERO-1: a step between parts of similar size costs little. Three
    /// 1.25 m tanks whose middle one is 1.1 m, against three of 1.25 m,
    /// under the same nose: their pressure drag (with base) at Mach 0.5 and
    /// Mach 1 within 10 %.
    ///
    /// The waist is a dip in the area that a fairing at the full diameter
    /// would fill, so the axial drag sees it filled ([`faired_area`]).
    #[test]
    fn a_step_between_parts_of_similar_size_costs_little() {
        let (g_even, s_even) = build(&stack(0.625, true));
        let (g_step, s_step) = build(&stack(0.55, true));
        for m in [0.5, 1.0] {
            let parts = |g: &Grid, s: &Sections| {
                let (p, b) = pressure_curves(g, s, true);
                let sum = |c: &[MachCurve]| c.iter().map(|c| c.at(m)).sum::<f64>();
                (sum(&p), wave_curve(g, s, true).0.at(m), sum(&b))
            };
            let (even, step) = (parts(&g_even, &s_even), parts(&g_step, &s_step));
            eprintln!("Mach {m}, (pressure, of it wave, base): even {even:?}, stepped {step:?}");
            let (even, step) = (even.0 + even.2, step.0 + step.2);
            assert!(
                close(step, even, 0.10),
                "Mach {m}: even {even}, stepped {step}"
            );
        }
    }

    /// AERO-1: a payload wider than its stack, with no fairing, costs much.
    /// A 2.5 m payload under a cone of fineness 2 on three 1.25 m tanks,
    /// against the three tanks under their own cone: at least 1.5 times
    /// the pressure drag (with base) at Mach 1.
    #[test]
    fn an_unfaired_payload_wider_than_its_stack_costs_much() {
        let r = 1.25;
        let mut payload = stack(0.625, false);
        payload.push((cylinder(r, 2.0, 64), at(7.0)));
        payload.push((frustum(r, 0.0, 8.0, 8.0 + 4.0 * r, 64), Pose::IDENTITY));
        let (g_stack, s_stack) = build(&stack(0.625, true));
        let (g_payload, s_payload) = build(&payload);
        let stack_drag = pressure_drag(&g_stack, &s_stack, 1.0, true);
        let payload_drag = pressure_drag(&g_payload, &s_payload, 1.0, true);
        eprintln!(
            "Mach 1: stack {stack_drag}, payload {payload_drag}, ratio {}",
            payload_drag / stack_drag
        );
        assert!(
            payload_drag >= 1.5 * stack_drag,
            "stack {stack_drag}, payload {payload_drag}"
        );
    }

    /// AERO-7: the vacuum bound holds at every Mach, so nothing jumps at
    /// Mach 1. Through the transonic knots (0.9 to 1.05) the wide payload,
    /// the flat top and the cone-nosed stack never lose more of their drag
    /// from one knot to the next than the vacuum bound itself does, its
    /// `1/M²` (about 10 % a knot here: 9.75 % from Mach 0.95 to 1). The
    /// payload loses 3.1 %, 3.9 % and 5.7 % a knot.
    #[test]
    fn no_drag_jumps_through_mach_1() {
        let mut payload = stack(0.625, false);
        payload.push((cylinder(1.25, 2.0, 64), at(7.0)));
        payload.push((frustum(1.25, 0.0, 8.0, 13.0, 64), Pose::IDENTITY));
        let knots = [0.9, 0.95, 1.0, 1.05];
        for (name, parts) in [
            ("payload", payload),
            ("flat top", stack(0.625, false)),
            ("stack", stack(0.625, true)),
        ] {
            let (grid, s) = build(&parts);
            let (pressure, base) = pressure_curves(&grid, &s, true);
            let d: Vec<f64> = knots
                .iter()
                .map(|&m| pressure.iter().chain(&base).map(|c| c.at(m)).sum::<f64>())
                .collect();
            eprintln!("{name}, Mach 0.9, 0.95, 1, 1.05: {d:?}");
            for (w, k) in d.windows(2).zip(knots.windows(2)) {
                let fall = (k[0] / k[1]).powi(2);
                assert!(
                    w[1] >= w[0] * fall,
                    "{name} Mach {} to {}: {d:?}",
                    k[0],
                    k[1]
                );
            }
        }
    }

    /// AERO-1: the faired area fills every dip below both the area ahead
    /// and the area behind, and leaves bumps, noses and bases alone.
    #[test]
    fn faired_area_fills_dips_only() {
        // A waist between two wider tanks is filled to the lower side.
        assert_eq!(
            faired_area(&[0.0, 2.0, 2.0, 1.0, 1.0, 3.0, 3.0, 0.0]),
            vec![0.0, 2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 0.0]
        );
        // A bump, a nose and a base are left alone.
        let bump = [1.0, 1.0, 3.0, 1.0, 1.0];
        assert_eq!(faired_area(&bump), bump.to_vec());
        let nose_and_base = [0.0, 0.5, 1.0, 2.0, 2.0, 1.0, 0.0];
        assert_eq!(faired_area(&nose_and_base), nose_and_base.to_vec());
        // Nested dips fill to the lower of the two rims around each.
        assert_eq!(
            faired_area(&[3.0, 1.0, 2.0, 0.5, 2.5, 0.0]),
            vec![3.0, 2.5, 2.5, 2.5, 2.5, 0.0]
        );
        assert!(faired_area(&[]).is_empty());
        // Never below the area.
        let a = [0.3, 0.1, 0.7, 0.2, 0.9, 0.4, 0.6, 0.0];
        for (f, a) in faired_area(&a).iter().zip(&a) {
            assert!(f >= a);
        }
    }

    /// Decision 0, AERO-8: the wake is held at the body's full section, not
    /// at its last slice's partial fill. A 2.5 m cylinder under a cone of
    /// fineness 2: its wave drag at Mach 1 within 5 % on three budgets.
    #[test]
    fn the_wave_drag_does_not_depend_on_the_last_slice_s_fill() {
        let parts = [
            (cylinder(1.25, 4.0, 64), Pose::IDENTITY),
            (frustum(1.25, 0.0, 2.0, 7.0, 64), Pose::IDENTITY),
        ];
        let d: Vec<f64> = [20_000, 60_000, 250_000]
            .iter()
            .map(|&budget| {
                let (grid, s) = build_on(&parts, budget);
                wave_drag_m2(&grid, &s, 1.0, true).0
            })
            .collect();
        eprintln!("D(1) at 20k, 60k, 250k: {d:?}");
        for x in &d {
            assert!(close(*x, d[2], 0.05), "{d:?}");
        }
    }

    /// The pressure drag (with base) of the flat-topped stack over its
    /// frontal area, at each Mach.
    fn flat_top_cd() -> impl Fn(f64) -> f64 {
        let (grid, s) = build(&stack(0.625, false));
        let (pressure, base) = pressure_curves(&grid, &s, true);
        let a = s.max_area_m2;
        move |m: f64| pressure.iter().chain(&base).map(|c| c.at(m)).sum::<f64>() / a
    }

    /// AERO-7, the stagnation bound: a blunt body's pressure drag over its
    /// frontal area is a capsule's, between 1.0 and 1.6 at Mach 1 and
    /// between 1.4 and 1.9 at Mach 2, 3 and 5: no more than air brought to
    /// rest presses, no less than modified Newtonian flow.
    #[test]
    fn a_blunt_body_has_a_capsule_s_drag_above_mach_1() {
        let cd = flat_top_cd();
        let figures: Vec<(f64, f64)> = MACH_KNOTS.iter().map(|&m| (m, cd(m))).collect();
        eprintln!("flat top, (Mach, Cd): {figures:?}");
        let one = cd(1.0);
        assert!((1.0..=1.6).contains(&one), "Mach 1: {one}");
        for m in [2.0, 3.0, 5.0] {
            let c = cd(m);
            assert!((1.4..=1.9).contains(&c), "Mach {m}: {c}");
        }
    }

    /// AERO-7: a blunt body keeps a capsule's drag through the hypersonic
    /// range: its pressure drag (with base) over its frontal area within
    /// 1.4 and 1.9 at every knot from Mach 2 to Mach 10.
    #[test]
    fn a_blunt_body_s_drag_stays_a_capsule_s_to_mach_10() {
        let cd = flat_top_cd();
        for &m in MACH_KNOTS.iter().filter(|m| (2.0..=10.0).contains(*m)) {
            let c = cd(m);
            assert!((1.4..=1.9).contains(&c), "Mach {m}: {c}");
        }
    }

    /// AERO-7: the stagnation bound does not touch a slender body. A 10°
    /// cone and the Sears–Haack body keep their wave drag as their pressure
    /// drag, within 5 %, from Mach 1 to 3.
    #[test]
    fn a_slender_body_keeps_its_wave_drag() {
        let l = 0.625 / 10f64.to_radians().tan();
        let bodies = [
            (
                "10° cone",
                vec![(frustum(0.625, 0.0, -l / 2.0, l / 2.0, 64), Pose::IDENTITY)],
            ),
            (
                "Sears–Haack",
                vec![(sears_haack(10.0, 0.5, 200), Pose::IDENTITY)],
            ),
        ];
        for (name, parts) in bodies {
            let (grid, s) = build(&parts);
            let (pressure, _) = pressure_curves(&grid, &s, true);
            let (wave, _) = wave_curve(&grid, &s, true);
            for &m in MACH_KNOTS.iter().filter(|m| (1.0..=3.0).contains(*m)) {
                let p: f64 = pressure.iter().map(|c| c.at(m)).sum();
                assert!(
                    close(p, wave.at(m), 0.05),
                    "{name} Mach {m}: {p} vs {}",
                    wave.at(m)
                );
            }
        }
    }

    /// AERO-1, AERO-7: a flat face costs much subsonically: the
    /// flat-topped stack's pressure drag (with base) at Mach 0.5 at least
    /// five times the cone-nosed stack's (measured 12.2×: 0.1397 against
    /// 0.0114 m²).
    ///
    /// Its absolute figure, Cd 0.114 on its frontal area under FAR's
    /// subsonic law `0.325·H·φ·λ` (λ = 0.29 for this stack) against about
    /// 0.8 for a flat-faced cylinder in the tunnel (Hoerner), is left to
    /// Task 13a and the owner.
    #[test]
    fn a_flat_face_costs_much_subsonically() {
        let (g_flat, s_flat) = build(&stack(0.625, false));
        let (g_cone, s_cone) = build(&stack(0.625, true));
        let flat = pressure_drag(&g_flat, &s_flat, 0.5, true);
        let cone = pressure_drag(&g_cone, &s_cone, 0.5, true);
        eprintln!(
            "Mach 0.5: flat {flat}, cone {cone}, ratio {}, flat Cd {}",
            flat / cone,
            flat / s_flat.max_area_m2
        );
        assert!(flat >= 5.0 * cone, "flat {flat}, cone {cone}");
    }

    /// AERO-7: a smooth body has next to no subsonic pressure drag: the
    /// Sears–Haack body's below a thousandth of its frontal area, far below
    /// a flat-topped stack's.
    #[test]
    fn a_smooth_body_has_little_subsonic_pressure_drag() {
        let subsonic = |parts: &[(PartShape, Pose)]| {
            let (grid, s) = build(parts);
            let (pressure, _) = pressure_curves(&grid, &s, true);
            (
                pressure.iter().map(|c| c.at(0.0)).sum::<f64>(),
                s.max_area_m2,
            )
        };
        let (smooth, a) = subsonic(&[(sears_haack(10.0, 0.5, 200), Pose::IDENTITY)]);
        let (flat, b) = subsonic(&stack(0.625, false));
        eprintln!("subsonic pressure: Sears–Haack {smooth}, flat top {flat}");
        assert!(smooth >= 0.0 && smooth < 1e-3 * a, "{smooth}");
        assert!(flat > 0.05 * b, "{flat}");
    }

    /// AERO-1, AERO-7: a blunt nose costs much. The same stack with a flat
    /// top has at least twice the pressure drag of the stack under a cone of
    /// fineness 2, at Mach 0.5 and at Mach 1.
    #[test]
    fn a_blunt_nose_costs_much() {
        let (g_cone, s_cone) = build(&stack(0.625, true));
        let (g_flat, s_flat) = build(&stack(0.625, false));
        for m in [0.5, 1.0] {
            let cone = pressure_drag(&g_cone, &s_cone, m, true);
            let flat = pressure_drag(&g_flat, &s_flat, m, true);
            eprintln!("Mach {m}: cone {cone}, flat {flat}, ratio {}", flat / cone);
            assert!(flat >= 2.0 * cone, "Mach {m}: cone {cone}, flat {flat}");
        }
    }

    /// AERO-1, AERO-7: a bare base costs at every Mach: the base term is
    /// held up to the critical Mach, rises to its full value at Mach 1 and
    /// falls as FAR's `1/β` above (audit row 10), never pulling harder than
    /// vacuum behind it, `2/(γM²)` on its area; from Mach 10 a slender
    /// body's pressure drag is the Newtonian drag alone.
    #[test]
    fn the_pressure_and_base_curves_have_far_s_shape() {
        let (grid, s) = build(&stack(0.625, true));
        let (pressure, base) = pressure_curves(&grid, &s, true);
        let base_at = |m: f64| base.iter().map(|c| c.at(m)).sum::<f64>();
        let m_crit = critical_mach(&s, true);
        let low = base_at(0.0);
        assert!(low > 0.0);
        for &m in MACH_KNOTS.iter().filter(|&&m| m <= m_crit) {
            assert_eq!(base_at(m), low, "Mach {m}");
        }
        // Full at Mach 1, held while β < 1, then FAR's 1/β.
        assert!(base_at(1.0) > low && base_at(1.35) == base_at(1.0));
        // The base's area: the body's section at its tail.
        let a_base = s.area[s.area.len() * 3 / 4];
        let vacuum = |m: f64| 2.0 / (1.4 * m * m) * a_base;
        for &m in MACH_KNOTS.iter().filter(|&&m| m >= 1.5) {
            let beta = (m * m - 1.0).sqrt();
            let b = base_at(m);
            assert!(b > 0.0, "Mach {m}");
            assert!(b <= base_at(1.0) / beta * (1.0 + 1e-12), "Mach {m}: {b}");
            assert!(b <= vacuum(m) * 1.02, "Mach {m}: {b} vs {}", vacuum(m));
        }
        // FAR's 1/β while it is below vacuum's pull, vacuum's at the last.
        assert!(close(base_at(2.0), base_at(1.0) / 3f64.sqrt(), 1e-12));
        assert!(
            close(base_at(25.0), vacuum(25.0), 0.03),
            "{}",
            base_at(25.0)
        );
        // The subsonic pressure is gone by Mach 1.2; from Mach 10 this
        // slender stack's pressure drag is its Newtonian drag, inside the
        // stagnation bounds.
        let newtonian: f64 = newtonian_m2(&s, true).iter().sum();
        let at_ten: f64 = pressure.iter().map(|c| c.at(10.0)).sum();
        assert!(close(at_ten, newtonian, 1e-12), "{at_ten} vs {newtonian}");
        // The base of a cylinder is its area times FAR's 0.21 at Mach 1.
        let a = s.area[s.area.len() / 2];
        assert!(
            close(base_at(1.0), 0.21 * a, 0.05),
            "{} vs {}",
            base_at(1.0),
            0.21 * a
        );
    }

    /// Decision 0: nothing in the pressure and base drag depends on the
    /// cell size. A body with a nose, a boat-tail and a base, voxelised on
    /// FAR's two budgets: its pressure drag (with base) below the critical
    /// Mach within 3 %. A flat-topped stack (φ = 1 at its face) on three
    /// budgets: its subsonic pressure within 5 % (its critical Mach within 8 %).
    #[test]
    fn pressure_drag_does_not_depend_on_the_budget() {
        let r = 0.625;
        let parts = [
            (frustum(r, 0.0, 4.0, 6.5, 64), Pose::IDENTITY),
            (cylinder(r, 4.0, 64), at(2.0)),
            (frustum(0.4, r, -1.5, 0.0, 64), Pose::IDENTITY),
        ];
        let drag = |budget: u32| {
            let (grid, s) = build_on(&parts, budget);
            let (pressure, base) = pressure_curves(&grid, &s, true);
            let p: f64 = pressure.iter().map(|c| c.at(0.5)).sum();
            let b: f64 = base.iter().map(|c| c.at(0.5)).sum();
            (p, b)
        };
        let (fine, coarse) = (drag(250_000), drag(20_000));
        eprintln!("Mach 0.5, (pressure, base): fine {fine:?}, coarse {coarse:?}");
        let total = |(p, b): (f64, f64)| p + b;
        assert!(
            close(total(coarse), total(fine), 0.03),
            "fine {fine:?}, coarse {coarse:?}"
        );
        // A flat top (a blunt face whose first slice the voxels fill only
        // in part, φ = 1 at its face).
        subsonic_pressure_is_the_same_on_three_budgets("flat top", &stack(0.625, false), 0.05);
    }

    /// The subsonic pressure alone (Mach 0, below any wave drag) within
    /// `tolerance`, and the critical Mach within 8 %, of `parts` on budgets
    /// of 20k, 60k and 250k.
    fn subsonic_pressure_is_the_same_on_three_budgets(
        name: &str,
        parts: &[(PartShape, Pose)],
        tolerance: f64,
    ) {
        let figures: Vec<(f64, f64)> = [20_000, 60_000, 250_000]
            .iter()
            .map(|&budget| {
                let (grid, s) = build_on(parts, budget);
                let (pressure, _) = pressure_curves(&grid, &s, true);
                (
                    pressure.iter().map(|c| c.at(0.0)).sum(),
                    critical_mach(&s, true),
                )
            })
            .collect();
        eprintln!("{name}, (subsonic pressure, M_crit) at 20k, 60k, 250k: {figures:?}");
        let (p, m) = figures[2];
        assert!(p > 0.0);
        for (q, n) in &figures {
            assert!(close(*q, p, tolerance), "{name}: {figures:?}");
            // 8 %: a 45° cone lies on the band of slopes where a rise turns
            // abrupt (`the_critical_mach_does_not_depend_on_the_budget`).
            assert!(close(*n, m, 0.08), "{name}: {figures:?}");
        }
    }

    /// Decision 0: a stack under a 45° cone, whose `φ = sin⁸45° = 1/16`
    /// is set by its slices' slope: its subsonic pressure within 6 % on
    /// three budgets.
    ///
    /// Within 6 %, not 5: the angle is the mean of the slices' own, and
    /// sin⁸ multiplies an error in sin² eightfold, so where the voxels put
    /// the cone's tip and its joint to the tank moves it by a few per cent
    /// with no trend: 0.004294, 0.003971, 0.004006, 0.004030, 0.004231,
    /// 0.004278 m² at 20k, 40k, 60k, 120k, 250k, 1M (±4 % about 0.00413;
    /// 60k against 250k is 5.3 %).
    #[test]
    fn a_cone_s_subsonic_pressure_does_not_depend_on_the_budget() {
        let mut blunt_cone = stack(0.625, false);
        blunt_cone.push((frustum(0.625, 0.0, 6.0, 6.625, 64), Pose::IDENTITY));
        subsonic_pressure_is_the_same_on_three_budgets("45° cone", &blunt_cone, 0.06);
    }

    #[test]
    fn sections_and_wave_drag_are_deterministic() {
        let parts = vec![
            (cylinder(0.5, 3.0, 32), Pose::IDENTITY),
            (sphere(0.6), at(1.5)),
        ];
        let (g, s) = build(&parts);
        let (g2, s2) = build(&parts);
        assert_eq!(s, s2);
        assert_eq!(wave_curve(&g, &s, true), wave_curve(&g2, &s2, true));
    }
}
