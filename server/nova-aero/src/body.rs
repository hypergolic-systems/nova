//! Each part's share of the body model (AERO-3, AERO-6, AERO-7, AERO-9;
//! study §3, §4): the vessel's slices, their skin friction, pressure, base
//! and wave drag, potential and crossflow normal force, moments and
//! damping, shared out among the parts the flow meets in each slice
//! (Decision 8).
//!
//! A slice's share goes to the parts with exposed surface in it, by exposed
//! area ([`Sections::share`]). Each part's force acts at one point per term
//! (axial, potential, crossflow), the centroid of its slices' points
//! weighted by what it takes from each. A slice's point for a part is, as
//! FAR places it (`FARAeroSection.cs` 146–183), the slice's centroid along
//! the axis and the part's own lateral position, moved by the difference
//! between the slice's centroid and the parts' weighted mean lateral
//! position, so that over all the parts the weighted mean is the slice's
//! centroid. FAR's lateral position is the part's origin; here it is the
//! centroid of the part's exposed surface in that slice (of its cells, in
//! a slice that shares by fill), which the grid gives and which lies where
//! the part meets the air.
//!
//! Everything here is in the vessel's axes; [`crate::build::build`] turns
//! it into each part's.

use crate::curve::{MachCurve, MACH_KNOTS};
use crate::flow::smoothstep;
use crate::fork::{ForkJoin, Serial};
use crate::geometry::{scale, unit, V3};
use crate::model::BodyCoeffs;
use crate::sections::{
    axial_area, centre, coords, fineness, pressure_curves_both, Sections, BASE_CLAMP_SLICES,
    SUBSONIC_SKIN_DIVISOR,
};
use crate::voxel::{Exposure, Grid};
use std::f64::consts::PI;

/// FAR's Mach numbers for its blend of the slices' Newtonian moments
/// (`FARAeroSection.cs` 393–404): below the first, 0.6 of the moment with
/// the flow taken the other way; above the second, the moment itself.
const MOMENT_LOW_MACH: f64 = 0.6;
const MOMENT_HIGH_MACH: f64 = 6.0;
/// The share of the other way's moment below [`MOMENT_LOW_MACH`].
const MOMENT_LOW_SHARE: f64 = 0.6;

/// What one part takes from the slices, summed as they are read.
#[derive(Clone)]
struct Acc {
    any: bool,
    skin_m2: f64,
    pressure_forward: MachCurve,
    pressure_backward: MachCurve,
    base: MachCurve,
    /// Σ weight·point and Σ weight for the axial point: by the part's
    /// wetted area in each slice, else by its share of the slice's section.
    axial_by_wet: (V3, f64),
    axial_by_area: (V3, f64),
    potential_forward: f64,
    potential_forward_at: V3,
    potential_backward: f64,
    potential_backward_at: V3,
    crossflow: f64,
    crossflow_at: V3,
    /// Σ crossflow area · diameter.
    crossflow_diameter: f64,
    moment_forward: MachCurve,
    moment_backward: MachCurve,
    /// Σ wetted area · roll damping arm.
    roll: f64,
    /// Σ share of section · flatness, Σ share of section.
    flatness: (f64, f64),
    /// The flat normals' second-moment tensor across the axis,
    /// `[uu, uv, vv]`, each slice by its share of section times `F − 1`.
    normal: [f64; 3],
}

impl Acc {
    fn new() -> Acc {
        Acc {
            any: false,
            skin_m2: 0.0,
            pressure_forward: MachCurve::zero(),
            pressure_backward: MachCurve::zero(),
            base: MachCurve::zero(),
            axial_by_wet: ([0.0; 3], 0.0),
            axial_by_area: ([0.0; 3], 0.0),
            potential_forward: 0.0,
            potential_forward_at: [0.0; 3],
            potential_backward: 0.0,
            potential_backward_at: [0.0; 3],
            crossflow: 0.0,
            crossflow_at: [0.0; 3],
            crossflow_diameter: 0.0,
            moment_forward: MachCurve::zero(),
            moment_backward: MachCurve::zero(),
            roll: 0.0,
            flatness: (0.0, 0.0),
            normal: [0.0; 3],
        }
    }
}

/// `acc += k·p`.
fn add_point(acc: &mut V3, p: V3, k: f64) {
    for a in 0..3 {
        acc[a] += p[a] * k;
    }
}

/// `sum / weight`, or `fallback` with no weight.
fn mean_point(sum: V3, weight: f64, fallback: V3) -> V3 {
    if weight > 0.0 && weight.is_finite() {
        scale(sum, 1.0 / weight)
    } else {
        fallback
    }
}

/// Adds `(w, p·w)` to part `part`'s entry in a list kept sorted by part.
fn add_lateral(list: &mut Vec<(u32, V3, f64)>, part: u32, p: V3, w: f64) {
    let k = match list.binary_search_by_key(&part, |(q, _, _)| *q) {
        Ok(k) => k,
        Err(k) => {
            list.insert(k, (part, [0.0; 3], 0.0));
            k
        }
    };
    add_point(&mut list[k].1, p, w);
    list[k].2 += w;
}

/// FAR's Newtonian moment coefficient of the frustum from area `low`
/// (toward the flow) to `high` over `dx` (study §3.3, `VehicleAerodynamics.cs`
/// 1639–1657): `−dx·2π(r₁² + r₂² + dx²/2)Δr²/(dx² + Δr²)`, 0 where the area
/// does not grow. Negative, as FAR's.
fn newtonian_moment(low: f64, high: f64, dx: f64) -> f64 {
    if low.partial_cmp(&high) != Some(std::cmp::Ordering::Less) {
        return 0.0;
    }
    let r1 = (low.max(0.0) / PI).sqrt();
    let r2 = (high.max(0.0) / PI).sqrt();
    let dr2 = (r2 - r1).powi(2);
    -dx * 2.0 * PI * (r2 * r2 + r1 * r1 + dx * dx / 2.0) * dr2 / (dx * dx + dr2)
}

/// Each slice's Newtonian moment coefficient (nose to tail, as
/// [`Sections`]) with the flow from the nose (`forward`) or the tail: FAR's
/// [`newtonian_moment`] of each step of the faired area as the axial drag
/// sees it ([`axial_area`]: padded with no area outside the body, its end
/// faces placed inside their slices, smoothed as FAR smooths it, and cut
/// finer than the slices), summed into the slice each step is in. FAR takes
/// it slice by slice on its area with the end values held outside, which
/// leaves each end of the body a step one slice long, whose moment
/// (`≈ −2π·r²·dx`) shrinks with the cell; on the padded distribution a face
/// is the same ramp at any cell size (Decision 0).
fn newtonian_moments(s: &Sections, forward: bool) -> Vec<f64> {
    let n = s.area.len();
    let mut out = vec![0.0; n];
    if n == 0 {
        return out;
    }
    let axial = axial_area(s, forward);
    for e in 1..axial.area.len() {
        let j = axial.slice(e, n);
        let i = if forward { j } else { n - 1 - j };
        out[i] += newtonian_moment(axial.area[e - 1], axial.area[e], axial.dx);
    }
    out
}

/// FAR's blend of a slice's Newtonian moments for flow meeting it as
/// `with` (`FARAeroSection.cs` 389–431, study §4.2): `0.6·m_against` below
/// Mach 0.6, `m_with` above Mach 6, and between them, with
/// `t = (6 − M)/5.4`, `0.6t·m_against + (1 − t)·m_with`.
fn moment_blend(with: f64, against: f64, mach: f64) -> f64 {
    if mach > MOMENT_HIGH_MACH {
        with
    } else if mach < MOMENT_LOW_MACH {
        MOMENT_LOW_SHARE * against
    } else {
        let t = (MOMENT_HIGH_MACH - mach) / (MOMENT_HIGH_MACH - MOMENT_LOW_MACH);
        MOMENT_LOW_SHARE * t * against + (1.0 - t) * with
    }
}

/// The greatest body form factor. FAR's `1 + 60/FR³ + 0.0025·FR` is
/// DATCOM's empirical law for slender bodies and grows without bound for
/// stubby ones (about 481 at FR 0.5, 1.5×10⁴ for a decoupler alone), which
/// would multiply a stubby body's skin drag far past anything felt in FAR
/// (audit row 1, Decision 0): a stubby body's drag is its pressure terms'.
/// Task 13a revisits the value.
const MAX_FORM_FACTOR: f64 = 3.0;

/// FAR's body skin-friction curve per unit of wetted area (audit row 1,
/// study §3.2; `VehicleAerodynamics.cs` 1516–1521): `FF/D` at Mach 0 and 1,
/// 1 at Mach 2 and above, FAR's Hermite with slope 0 at each of its knots
/// (a smooth step from 1 to 2), held outside them; `D` is
/// [`SUBSONIC_SKIN_DIVISOR`] and `FF` the vessel's [`form_factor`].
fn skin_shape(fineness_ratio: f64) -> MachCurve {
    let low = form_factor(fineness_ratio) / SUBSONIC_SKIN_DIVISOR;
    MachCurve::from_fn(|m| low + (1.0 - low) * smoothstep(1.0, 2.0, m))
}

/// The body form factor `FF = 1 + 60/FR³ + 0.0025·FR` (study §3.2), at
/// most [`MAX_FORM_FACTOR`]; 1 for a body with no fineness.
fn form_factor(fineness_ratio: f64) -> f64 {
    if fineness_ratio > 0.0 && fineness_ratio.is_finite() {
        (1.0 + 60.0 / fineness_ratio.powi(3) + 0.0025 * fineness_ratio).min(MAX_FORM_FACTOR)
    } else {
        1.0
    }
}

/// Shares the vessel's per-part axial pressure curves so that no part pulls
/// forward and the vessel's total is kept. A slice's pressure can be
/// negative (its share of the von Kármán wave drag, [`pressure_curves`]), so
/// a part's plain sum of its slices' shares can be too, while the vessel's
/// total is drag. At each knot the total `T` is given out among the parts
/// whose own sum is positive, in proportion to it: part `p` gets
/// `max(T, 0)·max(R_p, 0)/Σ max(R_q, 0)`. A part that would pull forward
/// gets nothing, and what it would have pulled is taken off the others in
/// proportion to their drag; a total that is not drag (which the sections
/// do not make) gives every part nothing.
fn share_without_thrust(raw: &mut [&mut MachCurve]) {
    for k in 0..MACH_KNOTS.len() {
        let total: f64 = raw.iter().map(|c| c.0[k]).sum();
        let positive: f64 = raw.iter().map(|c| c.0[k].max(0.0)).sum();
        for c in raw.iter_mut() {
            c.0[k] = if positive > 0.0 && total > 0.0 {
                total * c.0[k].max(0.0) / positive
            } else {
                0.0
            };
        }
    }
}

/// Each part's body coefficients, in the vessel's axes, for part indices
/// `0..exposures.len()` (as the grid's owners and crossings name them);
/// [`BodyCoeffs::none`] for a part with no share of any slice. Per slice
/// `i` and part `p` with share `w`:
///
/// - **skin** (audit row 1): `S_w = Σ w·S_wet,i`, the part's exposed
///   wetted area, times [`skin_shape`]; the evaluator multiplies by `Cf`.
/// - **axial pressure** (audit rows 7, 9): `Σ w·pressure_i` of
///   [`pressure_curves`] each way, shared out by [`share_without_thrust`].
/// - **base** (audit row 10, forward flow only): `Σ w·base_i`.
/// - **potential** (AERO-9, audit row 11): the central change of the
///   smoothed area `ΔA_c,i` (one-sided at the ends, no area outside), held
///   to `±min(0.1·min(A_{i±1}), 0.01 L)`; forward its growth toward the
///   tail, backward toward the nose, never negative. FAR holds each
///   slice's change against its neighbours' areas; here the change is held
///   as if the slice were `L/`[`BASE_CLAMP_SLICES`] long (FAR's typical
///   slice), against the areas that far ahead and behind, and scaled back
///   to the slice, so that the same body is held alike at any cell size
///   (Decision 0).
/// - **crossflow**: `w·2r_i·dx` (`r_i` of the smoothed area), and the
///   crossflow-weighted mean diameter `2r_i`.
/// - **moments** (audit row 14): `Σ w·m_f,i(M)` with `m_f` [`moment_blend`]
///   of the slices' Newtonian moments each way ([`newtonian_moments`]),
///   sampled at [`MACH_KNOTS`] (FAR's corner at Mach 6, between knots 5 and
///   7, is interpolated across).
/// - **roll damping** (audit row 14): FAR's per section is
///   `Cf·skin_i(M)·0.5·(2r_i)·(0.75 + 0.25F_i)` (`FARAeroSection.cs`
///   325, 433–436: its `curve(M)` is the section's own skin-friction
///   curve). Every slice's skin curve has the same shape in Mach, so the
///   part's sum is `Cf·skin_m2(M)·roll_damping_m` with `roll_damping_m` the
///   wetted-area-weighted mean of `0.5·(2r_i)·(0.75 + 0.25F_i)`: the
///   evaluator multiplies it by `Cf` and the part's `skin_m2(M)`.
/// - **flatness** the `w·A`-weighted mean; **flat normal** the principal
///   direction of the slices' normals, each by `w·A·(F − 1)` (a round slice
///   has no normal to give).
pub fn body_coeffs(grid: &Grid, s: &Sections, exposures: &[Exposure]) -> Vec<BodyCoeffs> {
    body_coeffs_on(grid, s, exposures, &Serial)
}

/// [`body_coeffs`], its oblique cuts fanned out on `fj`.
pub fn body_coeffs_on(
    grid: &Grid,
    s: &Sections,
    exposures: &[Exposure],
    fj: &dyn ForkJoin,
) -> Vec<BodyCoeffs> {
    let parts = exposures.len();
    let n = s.area.len();
    let mut out = vec![BodyCoeffs::none(); parts];
    if n == 0
        || parts == 0
        || s.dx.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
        || s.share.len() != n
        || s.smoothed.len() != n
    {
        return out;
    }
    let axis = s.axis;
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let dx = s.dx;
    let length = s.length_m;
    // The layer of slice 0; slice i is layer `top − i`.
    let top = ((s.x0 - grid.origin[axis]) / dx - 0.5).round() as isize;
    let slice_of = |cell: usize| -> Option<usize> {
        let i = top - coords(grid, cell)[axis] as isize;
        (0..n as isize).contains(&i).then_some(i as usize)
    };

    // Per slice: wetted area, and each part's lateral centroid by its
    // exposed surface and by its cells.
    let mut wet = vec![0.0; n];
    let mut by_surface = vec![Vec::<(u32, V3, f64)>::new(); n];
    for x in &grid.surface {
        if (x.part as usize) >= parts || !x.area_m2.is_finite() {
            continue;
        }
        let Some(i) = slice_of(x.cell as usize) else {
            continue;
        };
        wet[i] += x.area_m2;
        let c = centre(grid, coords(grid, x.cell as usize));
        add_lateral(&mut by_surface[i], x.part, c, x.area_m2);
    }
    let mut by_cells = vec![Vec::<(u32, V3, f64)>::new(); n];
    for c in 0..grid.len() {
        let solid = grid.solid(c);
        let o = grid.owner[c];
        if solid <= 0.0 || (o as usize) >= parts {
            continue;
        }
        if let Some(i) = slice_of(c) {
            add_lateral(&mut by_cells[i], o, centre(grid, coords(grid, c)), solid);
        }
    }

    let [(pressure_forward, base), (pressure_backward, _)] = pressure_curves_both(grid, s, fj);
    let sm: Vec<f64> = s.smoothed.iter().map(|a| a.max(0.0)).collect();
    let at = |i: isize| -> f64 {
        if i < 0 || i as usize >= n {
            0.0
        } else {
            sm[i as usize]
        }
    };
    let reference_slice = length / BASE_CLAMP_SLICES;
    // The smoothed area at a fractional slice, linear between slices, none
    // outside the body.
    let area_at = |x: f64| -> f64 {
        if !x.is_finite() || x < 0.0 || x > (n - 1) as f64 {
            return 0.0;
        }
        let i = (x.floor() as usize).min(n - 1);
        let t = x - i as f64;
        if i + 1 < n {
            sm[i] * (1.0 - t) + sm[i + 1] * t
        } else {
            sm[i]
        }
    };
    let moments_forward = newtonian_moments(s, true);
    let moments_backward = newtonian_moments(s, false);

    let mut acc = vec![Acc::new(); parts];
    for i in 0..n {
        let share = &s.share[i];
        if share.is_empty() {
            continue;
        }
        let ii = i as isize;
        let (prev, here, next) = (at(ii - 1), at(ii), at(ii + 1));
        // Potential: the central change, held as FAR holds it on a slice
        // of the reference length.
        let change = if n == 1 {
            0.0
        } else if i == 0 {
            next - here
        } else if i == n - 1 {
            here - prev
        } else {
            (next - prev) / 2.0
        };
        // FAR's limit from the neighbours of a slice of the reference
        // length: the area a reference slice ahead and behind.
        let (ahead, behind) = (
            area_at(i as f64 - reference_slice / dx),
            area_at(i as f64 + reference_slice / dx),
        );
        let limit = (0.1 * ahead.min(behind)).min(0.01 * length);
        // Never a bound `clamp` cannot take.
        let limit = if limit.is_nan() { 0.0 } else { limit.max(0.0) };
        let held = if reference_slice > 0.0 {
            let k = reference_slice / dx;
            (change * k).clamp(-limit, limit) / k
        } else {
            0.0
        };
        let radius = (here / PI).sqrt();
        let diameter = 2.0 * radius;
        let crossflow = diameter * dx;
        let (m_forward, m_backward) = (moments_forward[i], moments_backward[i]);
        let flatness = s.flatness[i];
        let roll_arm = 0.5 * diameter * (0.75 + 0.25 * flatness);
        let normal = s.flat_normal[i];
        let (nu, nv) = (normal[u], normal[v]);
        let section = s.area[i].max(0.0);

        // Each part's point in this slice.
        let lateral = if by_surface[i].iter().any(|(_, _, w)| *w > 0.0) {
            &by_surface[i]
        } else {
            &by_cells[i]
        };
        let centroid = s.centroid[i];
        let lateral_of = |p: u32| -> V3 {
            match lateral.binary_search_by_key(&p, |(q, _, _)| *q) {
                Ok(k) if lateral[k].2 > 0.0 => scale(lateral[k].1, 1.0 / lateral[k].2),
                _ => centroid,
            }
        };
        let mut mean = [0.0; 3];
        for &(p, w) in share {
            add_point(&mut mean, lateral_of(p), w);
        }
        let point_of = |p: u32| -> V3 {
            let mut q = lateral_of(p);
            q[axis] = centroid[axis];
            q[u] += centroid[u] - mean[u];
            q[v] += centroid[v] - mean[v];
            q
        };

        for &(p, w) in share {
            let Some(a) = acc.get_mut(p as usize) else {
                continue;
            };
            let point = point_of(p);
            a.any = true;
            let wet_share = w * wet[i];
            a.skin_m2 += wet_share;
            a.pressure_forward.add_scaled(&pressure_forward[i], w);
            a.pressure_backward.add_scaled(&pressure_backward[i], w);
            a.base.add_scaled(&base[i], w);
            add_point(&mut a.axial_by_wet.0, point, wet_share);
            a.axial_by_wet.1 += wet_share;
            add_point(&mut a.axial_by_area.0, point, w * section);
            a.axial_by_area.1 += w * section;
            let forward = w * held.max(0.0);
            let backward = w * (-held).max(0.0);
            a.potential_forward += forward;
            add_point(&mut a.potential_forward_at, point, forward);
            a.potential_backward += backward;
            add_point(&mut a.potential_backward_at, point, backward);
            a.crossflow += w * crossflow;
            add_point(&mut a.crossflow_at, point, w * crossflow);
            a.crossflow_diameter += w * crossflow * diameter;
            for (k, &m) in MACH_KNOTS.iter().enumerate() {
                a.moment_forward.0[k] += w * moment_blend(m_forward, m_backward, m);
                a.moment_backward.0[k] += w * moment_blend(m_backward, m_forward, m);
            }
            a.roll += wet_share * roll_arm;
            a.flatness.0 += w * section * flatness;
            a.flatness.1 += w * section;
            let k = w * section * (flatness - 1.0).max(0.0);
            a.normal[0] += k * nu * nu;
            a.normal[1] += k * nu * nv;
            a.normal[2] += k * nv * nv;
        }
    }

    {
        let mut forward: Vec<&mut MachCurve> =
            acc.iter_mut().map(|a| &mut a.pressure_forward).collect();
        share_without_thrust(&mut forward);
    }
    {
        let mut backward: Vec<&mut MachCurve> =
            acc.iter_mut().map(|a| &mut a.pressure_backward).collect();
        share_without_thrust(&mut backward);
    }

    let skin = skin_shape(fineness(s));
    let mut along = [0.0; 3];
    along[axis] = 1.0;
    let mut across = [0.0; 3];
    across[u] = 1.0;
    for (p, a) in acc.into_iter().enumerate() {
        if !a.any {
            continue;
        }
        let mut skin_m2 = MachCurve::zero();
        skin_m2.add_scaled(&skin, a.skin_m2);
        let axial_fallback = mean_point(a.axial_by_area.0, a.axial_by_area.1, s.centroid[0]);
        let axial_point = mean_point(a.axial_by_wet.0, a.axial_by_wet.1, axial_fallback);
        let flatness = if a.flatness.1 > 0.0 {
            a.flatness.0 / a.flatness.1
        } else {
            1.0
        };
        let [nuu, nuv, nvv] = a.normal;
        let flat_normal = if nuu + nvv > 0.0 {
            // The tensor's major axis.
            let phi = 0.5 * (2.0 * nuv).atan2(nuu - nvv);
            let mut d = [0.0; 3];
            d[u] = phi.cos();
            d[v] = phi.sin();
            unit(d)
        } else {
            across
        };
        out[p] = BodyCoeffs {
            axis: along,
            flat_normal,
            flatness,
            reference_length_m: length,
            skin_m2,
            axial_forward_m2: a.pressure_forward,
            axial_backward_m2: a.pressure_backward,
            base_m2: a.base,
            axial_point,
            potential_forward_m2: a.potential_forward,
            potential_forward_point: mean_point(
                a.potential_forward_at,
                a.potential_forward,
                axial_point,
            ),
            potential_backward_m2: a.potential_backward,
            potential_backward_point: mean_point(
                a.potential_backward_at,
                a.potential_backward,
                axial_point,
            ),
            crossflow_m2: a.crossflow,
            crossflow_point: mean_point(a.crossflow_at, a.crossflow, axial_point),
            crossflow_diameter_m: if a.crossflow > 0.0 {
                a.crossflow_diameter / a.crossflow
            } else {
                0.0
            },
            moment_forward_m3: a.moment_forward,
            moment_backward_m3: a.moment_backward,
            roll_damping_m: if a.skin_m2 > 0.0 {
                a.roll / a.skin_m2
            } else {
                0.0
            },
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FAR's moment blend is continuous at its two corners and swaps the
    /// two ways' moments (study §4.2).
    #[test]
    fn the_moment_blend_is_far_s_and_continuous() {
        let (f, b) = (-2.0, -5.0);
        assert_eq!(moment_blend(f, b, 0.3), 0.6 * b);
        assert_eq!(moment_blend(f, b, 7.0), f);
        let eps = 1e-9;
        for m in [MOMENT_LOW_MACH, MOMENT_HIGH_MACH] {
            let (lo, hi) = (moment_blend(f, b, m - eps), moment_blend(f, b, m + eps));
            assert!((lo - hi).abs() < 1e-6, "at {m}: {lo} vs {hi}");
        }
        // FAR's own constants: t = −0.185185185·M + 1.11111111.
        let m: f64 = 2.0;
        let t = -0.185185185 * m + 1.11111111111;
        let far = t * b * 0.6 + (1.0 - t) * f;
        assert!((moment_blend(f, b, m) - far).abs() < 1e-7);
    }

    /// The skin curve is FAR's knots: `FF/D` to Mach 1, 1 from Mach 2.
    #[test]
    fn the_skin_curve_has_far_s_knots() {
        let fr = 9.0;
        let ff = 1.0 + 60.0 / 729.0 + 0.0025 * 9.0;
        let c = skin_shape(fr);
        for m in [0.0, 0.5, 1.0] {
            assert!((c.at(m) - ff / SUBSONIC_SKIN_DIVISOR).abs() < 1e-12);
        }
        for m in [2.0, 5.0, 25.0] {
            assert_eq!(c.at(m), 1.0);
        }
        assert!(c.at(1.5) > c.at(1.2) && c.at(1.75) > c.at(1.5));
    }

    /// Audit row 1, Decision 0: a stubby body's form factor is held at
    /// [`MAX_FORM_FACTOR`]; a slender one's is FAR's.
    #[test]
    fn a_stubby_body_s_form_factor_is_held() {
        assert_eq!(form_factor(0.3), MAX_FORM_FACTOR);
        assert_eq!(
            skin_shape(0.3).at(0.5),
            MAX_FORM_FACTOR / SUBSONIC_SKIN_DIVISOR
        );
        let fr: f64 = 9.0;
        assert_eq!(form_factor(fr), 1.0 + 60.0 / fr.powi(3) + 0.0025 * fr);
        assert_eq!(form_factor(0.0), 1.0);
    }

    /// Sharing keeps the total and makes no part pull forward.
    #[test]
    fn sharing_keeps_the_total_and_gives_no_thrust() {
        let mut a = MachCurve::from_fn(|m| 1.0 + m);
        let mut b = MachCurve::from_fn(|m| -0.5 * m);
        let mut c = MachCurve::from_fn(|_| 0.25);
        let total: Vec<f64> = (0..25).map(|k| a.0[k] + b.0[k] + c.0[k]).collect();
        share_without_thrust(&mut [&mut a, &mut b, &mut c]);
        for (k, t) in total.iter().enumerate() {
            assert!(a.0[k] >= 0.0 && b.0[k] >= 0.0 && c.0[k] >= 0.0);
            let sum = a.0[k] + b.0[k] + c.0[k];
            assert!((sum - t.max(0.0)).abs() < 1e-12, "knot {k}");
        }
    }
}
