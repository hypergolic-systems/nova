//! Wing panels (AERO-10..AERO-12; design Decisions 9, 10; FAR's wing model,
//! study §5.A–§5.E, under Decision 0). A wing is voxelised like any part,
//! so its shape gives skin friction and volume wave drag as a body (study
//! §10.2 item 12, kept); its definition's `[wing]` adds the lift, the
//! wing's own profile and induced drag, and its stall, built here.
//!
//! A panel lies in its part's X–Y plane: span along −X (+X for a prefab
//! whose surface node points along −X), leading edge toward +Y, normal +Z,
//! turned about the span by its incidence (positive raises the leading
//! edge toward +Z), its root mid-chord at `root_offset_m`. Its `sweep_deg`
//! is of the quarter-chord line, aft toward the tip.

use crate::build::{AeroPart, VesselShape, WingPlanform};
use crate::curve::MachCurve;
use crate::flow::{skin_friction, smoothstep};
use crate::geometry::{add, dot, scale, sub, unit, V3};
use crate::model::WingCoeffs;
use crate::voxel::Exposure;
use std::collections::BTreeMap;
use std::f64::consts::PI;

/// The bounds on a half-wing's aspect ratio ("keeps the Oswald numbers in
/// check", study §5.A.5).
pub const MIN_ASPECT_RATIO: f64 = 0.25;
pub const MAX_ASPECT_RATIO: f64 = 30.0;
/// Panels joined in the tree are one half-wing when their normals are this
/// parallel (Decision 9).
pub const PARALLEL_NORMALS: f64 = 0.98;
/// FAR's critical lift coefficient: the subsonic stall angle is `1.6/CLα`
/// (study §5.C.1).
pub const CRITICAL_LIFT_COEFFICIENT: f64 = 1.6;
/// The stall angle above Mach 1.4, 60° (study §5.C.1).
pub const SUPERSONIC_STALL_RAD: f64 = std::f64::consts::FRAC_PI_3;
/// `1 − M²` is frozen at its Mach 0.9 value above it (study §5.B.2).
const FROZEN_BETA_SQUARED: f64 = 0.19;
const FROZEN_FROM_MACH: f64 = 0.9;
/// `√(M² − 1)` is floored at its Mach 1.2 value, √0.44 (study §5.B.4).
const MIN_BETA_SQUARED: f64 = 0.44;
/// The transonic blend of lift and induced drag runs between these
/// (FAR's cubic `s(M)`, study §5.B.3; the same cubic as `smoothstep`).
const TRANSONIC_FROM: f64 = 0.8;
const TRANSONIC_TO: f64 = 1.4;
/// `4τ²` of FAR's fixed 4.8 % diamond section (audit row 19; study §5.D.2).
const DIAMOND_WAVE_DRAG: f64 = 0.009216;
/// Nita–Scholz's fuselage interference `1 − 2(d/b)²` at FAR's mean
/// `d/b = 0.114` (study §5.D.3).
const FUSELAGE_INTERFERENCE: f64 = 0.974008;
/// The Reynolds number the Oswald factor's profile drag is taken at, so
/// that `e` stays a curve in Mach (audit row 25).
const OSWALD_REYNOLDS: f64 = 1e7;
/// The profile drag's skin friction: two faces, 1.1 for thickness (study
/// §5.D.1).
pub const PROFILE_SKIN_FACTOR: f64 = 2.2;
/// A group of panels is a whole wing when its ends reach past the vessel's
/// centre on both sides by this share of its span, and by at least
/// [`WHOLE_WING_MARGIN_M`]: a root that sits a little across the
/// centreline (a panel rooted at the middle of a thin body, a few
/// centimetres of placement) is still a half-wing's, while two halves
/// joined across the centre reach out on each side by about half the span.
pub const WHOLE_WING_MARGIN: f64 = 0.05;
pub const WHOLE_WING_MARGIN_M: f64 = 0.05;
/// A half-wing is ahead of another when its aerodynamic centre is this far
/// ahead along the vessel's axis (Decision 10).
const AHEAD_M: f64 = 0.1;

/// A panel's planform worked out, in its part's axes.
#[derive(Clone, Debug)]
struct Panel {
    normal: V3,
    chord: V3,
    span: V3,
    span_m: f64,
    taper: f64,
    area_m2: f64,
    mac_m: f64,
    /// The half-chord line's sweep.
    tan_half: f64,
    /// FAR's leading-edge sweep (audit row 18).
    cos_le: f64,
    tan_le: f64,
    root_mid: V3,
    tip_mid: V3,
    ac_subsonic: V3,
    ac_supersonic: V3,
}

/// A planform's panel, or `None` for one that makes no wing (a span or
/// root chord that is not finite and positive, a tip chord that is not
/// finite and at least 0, an angle that is not finite, a sweep of 90° or
/// more). A tip chord of 0 is a pointed tip (a delta, a pointed fin).
fn panel(w: &WingPlanform) -> Option<Panel> {
    let lengths = [w.span_m, w.root_chord_m];
    if !lengths.iter().all(|x| x.is_finite() && *x > 0.0)
        || !(w.tip_chord_m.is_finite() && w.tip_chord_m >= 0.0)
        || !w.sweep_deg.is_finite()
        || w.sweep_deg.abs() >= 90.0
        || !w.incidence_deg.is_finite()
        || !w.root_offset_m.iter().all(|x| x.is_finite())
    {
        return None;
    }
    let (b, root, tip) = (w.span_m, w.root_chord_m, w.tip_chord_m);
    let span = if w.mirrored {
        [1.0, 0.0, 0.0]
    } else {
        [-1.0, 0.0, 0.0]
    };
    let (si, ci) = w.incidence_deg.to_radians().sin_cos();
    let chord = [0.0, ci, si];
    let normal = [0.0, -si, ci];
    let taper = tip / root;
    let area_m2 = b * (root + tip) / 2.0;
    let mac_m = 2.0 / 3.0 * root * (1.0 + taper + taper * taper) / (1.0 + taper);
    // The panel's own aspect ratio, reflected: the planform's geometry.
    let ar = 2.0 * b * b / area_m2;
    let k = (1.0 - taper) / (1.0 + taper);
    let tan_quarter = w.sweep_deg.to_radians().tan();
    // The textbook move from the quarter- to the half-chord line, then
    // FAR's to the leading edge, `2/AR_t` with `AR_t = AR/2` (audit row
    // 18: twice the textbook's).
    let tan_half = tan_quarter - k / ar;
    let tan_le_signed = tan_half + 2.0 / (ar / 2.0) * k;
    let cos_le = 1.0 / (1.0 + tan_le_signed * tan_le_signed).sqrt();
    let tan_le = tan_le_signed.abs();
    // The mean aerodynamic chord's station and its quarter-chord point (the
    // geometry's own sweep: aft is −chord). Above Mach 1.4 FAR puts the
    // centre 0.10 MAC ahead of the mid-chord, at 40 % of the chord
    // (`FARWingAerodynamicModel.cs` 766, 770; study §5.E.1).
    let y_mac = b / 3.0 * (1.0 + 2.0 * taper) / (1.0 + taper);
    let root_mid = w.root_offset_m;
    let quarter = add(
        add(root_mid, scale(span, y_mac)),
        scale(chord, root / 4.0 - y_mac * tan_quarter),
    );
    let tip_mid = add(add(root_mid, scale(span, b)), scale(chord, -b * tan_half));
    Some(Panel {
        normal,
        chord,
        span,
        span_m: b,
        taper,
        area_m2,
        mac_m,
        tan_half,
        cos_le,
        tan_le,
        root_mid,
        tip_mid,
        ac_subsonic: quarter,
        ac_supersonic: add(quarter, scale(chord, -0.15 * mac_m)),
    })
}

/// FAR's `β = √(M² − 1)`, floored at √0.44 (study §5.B.4).
fn beta(mach: f64) -> f64 {
    (mach * mach - 1.0).max(MIN_BETA_SQUARED).sqrt()
}

/// The subsonic lift slope per radian, Helmbold's (DATCOM) form with
/// `1 − M²` frozen at 0.19 from Mach 0.9 (study §5.B.2).
fn lift_slope(aspect_ratio: f64, tan_half: f64, mach: f64) -> f64 {
    let a = aspect_ratio;
    let b2 = if mach < FROZEN_FROM_MACH {
        1.0 - mach * mach
    } else {
        FROZEN_BETA_SQUARED
    };
    2.0 * PI * a / (2.0 + (a * a * (b2 + tan_half * tan_half) + 4.0).sqrt())
}

/// The stall angle: `1.6/CLα` below Mach 0.8 on the slope at that Mach
/// (audit row 23), 60° above 1.4, linear between (study §5.C.1).
fn stall_angle(aspect_ratio: f64, tan_half: f64, mach: f64) -> f64 {
    let subsonic = |m: f64| CRITICAL_LIFT_COEFFICIENT / lift_slope(aspect_ratio, tan_half, m);
    if mach < TRANSONIC_FROM {
        subsonic(mach)
    } else if mach > TRANSONIC_TO {
        SUPERSONIC_STALL_RAD
    } else {
        let t = (mach - TRANSONIC_FROM) / (TRANSONIC_TO - TRANSONIC_FROM);
        subsonic(TRANSONIC_FROM) + (SUPERSONIC_STALL_RAD - subsonic(TRANSONIC_FROM)) * t
    }
}

/// The wing's zero-lift wave drag coefficient (study §5.D.2, DATCOM
/// 4.1.5.1; FAR's fixed 4.8 % section, audit row 19): zero below
/// `M_dd = 0.8/√cos Λ_LE`, FAR's cubic to `0.025·cos^2.5 Λ_LE` at
/// `M_pk = 1.1/√cos Λ_LE`, blended linearly from `min(M_pk, 1.2)` to 1.4
/// into the supersonic `0.009216/β`, or `0.009216/tan Λ_LE` for a subsonic
/// leading edge. Unlike FAR the blend applies also below `M_dd` (a leading
/// edge swept past about 71°), where FAR jumps at Mach 1.4 (Decision 0).
fn wave_drag(mach: f64, cos_le: f64, tan_le: f64) -> f64 {
    let b = beta(mach);
    let supersonic = if tan_le > 0.0 && b / tan_le < 1.0 {
        DIAMOND_WAVE_DRAG / tan_le
    } else {
        DIAMOND_WAVE_DRAG / b
    };
    if mach > TRANSONIC_TO {
        return supersonic;
    }
    let r = 1.0 / cos_le.sqrt();
    let (md, mp) = (0.8 * r, 1.1 * r);
    let peak = 0.025 * cos_le.powf(2.5);
    let transonic = if mach < md {
        0.0
    } else if mach > mp {
        peak
    } else {
        let m = mach;
        let cubic = peak
            * (2.0 * m * m * m - 3.0 * (md + mp) * m * m
                + 6.0 * md * mp * m
                + md * md * (md - 3.0 * mp))
            / (md - mp).powi(3);
        // 0 at `M_dd` to rounding only.
        cubic.max(0.0)
    };
    let from = mp.min(1.2);
    if mach < from {
        transonic
    } else {
        let t = (mach - TRANSONIC_TO) / (from - TRANSONIC_TO);
        transonic * t + supersonic * (1.0 - t)
    }
}

/// FAR's supersonic leading-edge factor `K_LE` (study §5.B.4,
/// `FARWingAerodynamicModel.cs` 1636–1668): fits for a subsonic leading edge
/// (`x = β/tan Λ_LE < 1`) and a supersonic one, which meet at `x = 1`.
fn leading_edge_factor(mach: f64, aspect_ratio: f64, tan_le: f64) -> f64 {
    let b = beta(mach);
    let a = aspect_ratio;
    let at = a * tan_le;
    if tan_le <= 0.0 {
        // x is infinite: the supersonic edge's limit.
        return 1.0;
    }
    let x = b / tan_le;
    if x < 0.5 {
        b * 1.57 * a / (at + 0.5)
    } else if x < 1.0 {
        b * (1.57 - 0.28 * (x - 0.5)) * a / (at + 0.5 - 0.25 * (x - 0.5))
    } else {
        1.0 + (1.43 * at / (at + 0.375) - 1.0) / x
    }
}

/// Nita and Scholz's theoretical efficiency of a wing of `aspect_ratio`,
/// leading-edge sweep `acos(cos_le)` and `taper` (study §5.D.3 steps 1–3;
/// the exponential exact where FAR approximates it).
fn oswald_theoretical(aspect_ratio: f64, cos_le: f64, taper: f64) -> f64 {
    let sweep_deg = cos_le.clamp(-1.0, 1.0).acos().to_degrees();
    let l = taper - (0.45 * (-0.0375 * sweep_deg).exp() - 0.357);
    let f = (((0.0524 * l - 0.15) * l + 0.1659) * l - 0.0706) * l + 0.0119;
    1.0 / (1.0 + f * aspect_ratio)
}

/// Oswald's factor with the fuselage's interference and the profile drag
/// `cd0` (study §5.D.3 steps 4–5).
fn oswald(aspect_ratio: f64, cos_le: f64, taper: f64, cd0: f64) -> f64 {
    let e = FUSELAGE_INTERFERENCE * oswald_theoretical(aspect_ratio, cos_le, taper);
    e / (1.0 + 0.38 * cd0 * aspect_ratio * PI * e)
}

/// The induced drag factor `k` of `CDi = k·CL²` (study §5.D.3): `1/(πAe)`
/// to Mach 0.8, `β/(πAe)` above 1.4, FAR's `s(M)` between; `e` with the
/// profile drag `wave_drag(M) + 2.2·Cf(Re 10⁷, M)` (audit row 25).
fn induced_factor(mach: f64, aspect_ratio: f64, p: &Panel) -> f64 {
    let cd0 = wave_drag(mach, p.cos_le, p.tan_le)
        + PROFILE_SKIN_FACTOR * skin_friction(OSWALD_REYNOLDS, mach);
    let e = oswald(aspect_ratio, p.cos_le, p.taper, cd0);
    let s = smoothstep(TRANSONIC_FROM, TRANSONIC_TO, mach);
    (s * beta(mach) + (1.0 - s)) / (PI * aspect_ratio * e)
}

/// The panels of `parts` grouped into half-wings (Decision 9): panels
/// joined in the part tree (one the other's parent) whose normals, in the
/// vessel's axes, are parallel (`|n·n′| ≥ 0.98`). Indices into `parts`,
/// sorted; groups sorted by their first index. A part whose planform makes
/// no wing is in no group.
pub fn half_wings(parts: &[AeroPart]) -> Vec<Vec<usize>> {
    let normals: Vec<Option<V3>> = parts
        .iter()
        .map(|p| {
            let panel = panel(p.wing.as_ref()?)?;
            Some(p.pose.rotate(panel.normal))
        })
        .collect();
    let mut index_of: BTreeMap<u32, usize> = BTreeMap::new();
    for (i, p) in parts.iter().enumerate() {
        index_of.entry(p.id).or_insert(i);
    }
    // Union–find, each set's root its least index.
    let mut root: Vec<usize> = (0..parts.len()).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    for (i, p) in parts.iter().enumerate() {
        let Some(n) = normals[i] else { continue };
        let Some(&j) = index_of.get(&p.parent) else {
            continue;
        };
        let Some(m) = normals[j] else { continue };
        // A normal that is not a number (a pose that is not) joins nothing.
        let parallel = dot(n, m).abs();
        if j == i || parallel.is_nan() || parallel < PARALLEL_NORMALS {
            continue;
        }
        let (a, b) = (find(&mut root, i), find(&mut root, j));
        let (lo, hi) = (a.min(b), a.max(b));
        root[hi] = lo;
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, n) in normals.iter().enumerate() {
        if n.is_some() {
            let r = find(&mut root, i);
            groups.entry(r).or_default().push(i);
        }
    }
    groups.into_values().collect()
}

/// A half-wing as the downwash sees it, in the vessel's axes.
struct HalfWing {
    aspect_ratio: f64,
    /// Root to tip; half the tip-to-tip span of a whole wing.
    semispan_m: f64,
    lift_slope: f64,
    /// The area-weighted subsonic aerodynamic centre.
    ac: V3,
    normal: V3,
    span: V3,
    /// Root and tip mid-chord points of each panel.
    ends: Vec<V3>,
}

/// The share of the points' extent along `dir` that lies inside `[lo, hi]`
/// (for points all at one place, 1 inside, 0 outside).
fn overlap(points: &[V3], dir: V3, lo: f64, hi: f64) -> f64 {
    let along: Vec<f64> = points.iter().map(|p| dot(*p, dir)).collect();
    let a = along.iter().copied().fold(f64::INFINITY, f64::min);
    let b = along.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if b - a <= 1e-9 || b.is_nan() || a.is_nan() {
        return if a >= lo && a <= hi { 1.0 } else { 0.0 };
    }
    ((b.min(hi) - a.max(lo)) / (b - a)).clamp(0.0, 1.0)
}

/// Every part's wing coefficients (`None` for a part with no wing), in the
/// order of [`VesselShape::parts`]. `model_axis` is the vessel's main axis
/// toward its nose, in the vessel's axes; `exposures` each part's exposure
/// in the vessel and `alone_wetted` its wetted area voxelised alone (0 for
/// a part with no shape).
///
/// Per panel, FAR's wing model (study §5.A–§5.D, under Decision 0): its
/// half-wing's aspect ratio clamped to [0.25, 30]; the lift slope, stall
/// angle, wave drag, induced factor and leading-edge factor against Mach;
/// the aerodynamic centre at the quarter of the mean aerodynamic chord
/// subsonic and at 40 % of it supersonic (FAR's), at its spanwise station.
///
/// A half-wing's span `b` is the extent of its panels' root and tip
/// mid-chord points along its span direction (so panels joined chordwise
/// add area, not span), and its aspect ratio `2b²/S`, reflected across the
/// body (Decision 9). A group whose ends lie on both sides of the vessel's
/// centre (its origin, projected on the span line), each by more than
/// [`WHOLE_WING_MARGIN`] of `b` and at least [`WHOLE_WING_MARGIN_M`], is a
/// whole wing (two halves joined to each other across the centreline): `b`
/// is tip to tip and its aspect ratio `b²/S`. Which way a panel's span
/// points plays no part: a panel turned over or drawn mirrored on one side
/// is still a half-wing's.
///
/// Downwash (Decision 10, audit row 26): for each other half-wing U whose
/// centre is more than 0.1 m ahead of this one's W along `model_axis`,
/// `dε/dα += 2·CLα_U(0)/(π·AR_U) · o / (1 + (2h/b_U)²) · |n_W·n_U|`, `o`
/// the share of W's span inside U's along U's span line, `h` the distance
/// of W's centre from U's plane, `b_U` U's semispan, and the last factor
/// the share of the air U turns that is across W (none for a fin standing
/// across a wing); `downwash_factor = clamp(1 − Σ dε/dα, 0, 1)`. Exposure
/// (Decision 10): `clamp(exposed wetted / alone wetted, 0, 1)`, and 1 where
/// the part has no wetted area alone to judge by (no shape: the wing keeps
/// its lift, Review Focus 1).
///
/// Besides, the reference span (`crate::stability`): twice the largest
/// half-wing's semispan (a whole wing's `b` tip to tip), 0 with no wings.
pub fn wing_coeffs(
    vessel: &VesselShape,
    model_axis: V3,
    exposures: &[Exposure],
    alone_wetted: &[f64],
) -> (Vec<Option<WingCoeffs>>, f64) {
    let parts = &vessel.parts;
    let panels: Vec<Option<Panel>> = parts
        .iter()
        .map(|p| p.wing.as_ref().and_then(panel))
        .collect();
    let axis = unit(model_axis);
    let groups = half_wings(parts);
    let mut group_of = vec![usize::MAX; parts.len()];
    let mut halves = Vec::with_capacity(groups.len());
    for (g, members) in groups.iter().enumerate() {
        let (mut area, mut longest) = (0.0, 0.0f64);
        for &i in members {
            group_of[i] = g;
            let p = panels[i].as_ref().expect("grouped panels are wings");
            area += p.area_m2;
            longest = longest.max(p.span_m);
        }
        let first = &parts[members[0]];
        let first_panel = panels[members[0]].as_ref().expect("a wing");
        let (n0, s0) = (
            first.pose.rotate(first_panel.normal),
            first.pose.rotate(first_panel.span),
        );
        let (mut ac, mut normal, mut span) = ([0.0; 3], [0.0; 3], [0.0; 3]);
        let mut ends = Vec::with_capacity(2 * members.len());
        for &i in members {
            let (part, p) = (&parts[i], panels[i].as_ref().expect("a wing"));
            let w = p.area_m2 / area;
            ac = add(ac, scale(part.pose.apply(p.ac_subsonic), w));
            let n = part.pose.rotate(p.normal);
            normal = add(normal, scale(n, w * dot(n, n0).signum()));
            let s = part.pose.rotate(p.span);
            span = add(span, scale(s, w * dot(s, s0).signum()));
            ends.push(part.pose.apply(p.root_mid));
            ends.push(part.pose.apply(p.tip_mid));
        }
        let (normal, span) = (unit(normal), unit(span));
        let along: Vec<f64> = ends.iter().map(|p| dot(*p, span)).collect();
        let extent = along.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - along.iter().copied().fold(f64::INFINITY, f64::min);
        // A group at no finite place has its longest panel's span.
        let b = if extent.is_finite() && extent > 0.0 {
            extent
        } else {
            longest
        };
        // The vessel's centre plane meets the span line at the vessel's
        // origin's projection, 0, whichever way the line runs.
        let centre = 0.0;
        let margin = (WHOLE_WING_MARGIN * b).max(WHOLE_WING_MARGIN_M);
        let whole = along.iter().any(|x| *x < centre - margin)
            && along.iter().any(|x| *x > centre + margin);
        let (semispan_m, reflected) = if whole { (b / 2.0, 1.0) } else { (b, 2.0) };
        let aspect_ratio = (reflected * b * b / area).clamp(MIN_ASPECT_RATIO, MAX_ASPECT_RATIO);
        let slope = members
            .iter()
            .map(|&i| {
                let p = panels[i].as_ref().expect("a wing");
                p.area_m2 / area * lift_slope(aspect_ratio, p.tan_half, 0.0)
            })
            .sum();
        halves.push(HalfWing {
            aspect_ratio,
            semispan_m,
            lift_slope: slope,
            ac,
            normal,
            span,
            ends,
        });
    }

    let downwash: Vec<f64> = halves
        .iter()
        .enumerate()
        .map(|(wi, w)| {
            let mut sum = 0.0;
            for (ui, u) in halves.iter().enumerate() {
                let ahead = dot(sub(u.ac, w.ac), axis);
                if ui == wi || ahead.is_nan() || ahead <= AHEAD_M {
                    continue;
                }
                let along: Vec<f64> = u.ends.iter().map(|p| dot(*p, u.span)).collect();
                let lo = along.iter().copied().fold(f64::INFINITY, f64::min);
                let hi = along.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let o = overlap(&w.ends, u.span, lo, hi);
                let h = dot(sub(w.ac, u.ac), u.normal).abs();
                let r = 2.0 * h / u.semispan_m;
                let across = dot(w.normal, u.normal).abs();
                let d = 2.0 * u.lift_slope / (PI * u.aspect_ratio) * o / (1.0 + r * r) * across;
                // A half-wing at no finite place turns no air.
                if d.is_finite() {
                    sum += d;
                }
            }
            (1.0 - sum).clamp(0.0, 1.0)
        })
        .collect();

    let span_m = halves
        .iter()
        .map(|h| 2.0 * h.semispan_m)
        .filter(|s| s.is_finite())
        .fold(0.0, f64::max);
    let coeffs = parts
        .iter()
        .enumerate()
        .map(|(i, _)| {
            let p = panels[i].as_ref()?;
            let g = group_of[i];
            let (aspect_ratio, downwash_factor) = (halves[g].aspect_ratio, downwash[g]);
            let alone = alone_wetted.get(i).copied().unwrap_or(0.0);
            let exposed = exposures.get(i).map_or(0.0, |e| e.wetted_m2);
            let exposure = if alone > 0.0 && alone.is_finite() && exposed.is_finite() {
                (exposed / alone).clamp(0.0, 1.0)
            } else {
                1.0
            };
            Some(WingCoeffs {
                normal: p.normal,
                chord: p.chord,
                span: p.span,
                area_m2: p.area_m2,
                mac_m: p.mac_m,
                aspect_ratio,
                downwash_factor,
                exposure,
                lift_slope_per_rad: MachCurve::from_fn(|m| lift_slope(aspect_ratio, p.tan_half, m)),
                stall_angle_rad: MachCurve::from_fn(|m| stall_angle(aspect_ratio, p.tan_half, m)),
                wave_drag: MachCurve::from_fn(|m| wave_drag(m, p.cos_le, p.tan_le)),
                induced_factor: MachCurve::from_fn(|m| induced_factor(m, aspect_ratio, p)),
                k_le: MachCurve::from_fn(|m| leading_edge_factor(m, aspect_ratio, p.tan_le)),
                ac_subsonic: p.ac_subsonic,
                ac_supersonic: p.ac_supersonic,
            })
        })
        .collect();
    (coeffs, span_m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::MACH_KNOTS;
    use crate::geometry::Pose;

    fn planform(span: f64, root: f64, tip: f64, sweep_deg: f64) -> WingPlanform {
        WingPlanform {
            span_m: span,
            root_chord_m: root,
            tip_chord_m: tip,
            sweep_deg,
            incidence_deg: 0.0,
            root_offset_m: [0.0; 3],
            mirrored: false,
        }
    }

    fn at(position: V3) -> Pose {
        Pose {
            position,
            ..Pose::IDENTITY
        }
    }

    fn wing_part(id: u32, parent: u32, pose: Pose, wing: WingPlanform) -> AeroPart {
        AeroPart {
            id,
            parent,
            pose,
            shape: None,
            wing: Some(wing),
            canopy: None,
        }
    }

    fn body_part(id: u32) -> AeroPart {
        AeroPart {
            id,
            parent: 0,
            pose: Pose::IDENTITY,
            shape: None,
            wing: None,
            canopy: None,
        }
    }

    /// The coefficients of every part of `parts`, nose toward +Y, with no
    /// shapes (every exposure 1).
    fn coeffs(parts: Vec<AeroPart>) -> Vec<Option<WingCoeffs>> {
        let n = parts.len();
        let vessel = VesselShape {
            parts,
            controlled: true,
        };
        wing_coeffs(
            &vessel,
            [0.0, 1.0, 0.0],
            &vec![Exposure::default(); n],
            &vec![0.0; n],
        )
        .0
    }

    /// One panel on a body: its coefficients.
    fn lone(wing: WingPlanform) -> WingCoeffs {
        coeffs(vec![body_part(1), wing_part(2, 1, Pose::IDENTITY, wing)])[1]
            .clone()
            .expect("a wing")
    }

    /// A rectangular half-wing of aspect ratio `ar` (reflected), chord 1.
    fn of_aspect_ratio(ar: f64, sweep_deg: f64) -> WingCoeffs {
        lone(planform(ar / 2.0, 1.0, 1.0, sweep_deg))
    }

    /// AERO-10: an unswept, untapered wing's subsonic lift slope is the
    /// lifting line's `2πA/(A + 2)` to 5 % (FAR's Helmbold form, study
    /// §5.B.2).
    #[test]
    fn an_unswept_wing_has_the_lifting_line_slope() {
        for ar in [6.0, 8.0, 12.0] {
            let w = of_aspect_ratio(ar, 0.0);
            assert!((w.aspect_ratio - ar).abs() < 1e-12, "AR {}", w.aspect_ratio);
            let want = 2.0 * std::f64::consts::PI * ar / (ar + 2.0);
            let got = w.lift_slope_per_rad.at(0.0);
            assert!(
                ((got - want) / want).abs() < 0.05,
                "AR {ar}: {got} against {want}"
            );
        }
    }

    /// AERO-10: the lift slope rises toward Mach 1 (the supersonic fall is
    /// the evaluator's shock-expansion, Task 6).
    #[test]
    fn lift_slope_rises_toward_mach_1() {
        let w = of_aspect_ratio(6.0, 0.0);
        let below: Vec<f64> = MACH_KNOTS
            .iter()
            .filter(|m| **m <= 0.9)
            .map(|m| w.lift_slope_per_rad.at(*m))
            .collect();
        assert!(below.windows(2).all(|p| p[1] > p[0]), "{below:?}");
        // Frozen above Mach 0.9.
        assert_eq!(w.lift_slope_per_rad.at(0.9), w.lift_slope_per_rad.at(3.0));
    }

    /// AERO-10: a swept wing has a lower lift slope.
    #[test]
    fn sweep_lowers_the_lift_slope() {
        let straight = of_aspect_ratio(6.0, 0.0).lift_slope_per_rad.at(0.0);
        let swept = of_aspect_ratio(6.0, 35.0).lift_slope_per_rad.at(0.0);
        assert!(swept < straight, "swept {swept}, straight {straight}");
    }

    /// AERO-11: a wing of greater aspect ratio stalls at a lower angle.
    #[test]
    fn higher_aspect_ratio_stalls_earlier() {
        let long = of_aspect_ratio(10.0, 0.0).stall_angle_rad.at(0.0);
        let short = of_aspect_ratio(3.0, 0.0).stall_angle_rad.at(0.0);
        assert!(long < short, "AR 10 {long}, AR 3 {short}");
        // FAR's critical lift coefficient, on the current slope.
        let w = of_aspect_ratio(10.0, 0.0);
        assert!((w.stall_angle_rad.at(0.0) * w.lift_slope_per_rad.at(0.0) - 1.6).abs() < 1e-12);
        assert!((w.stall_angle_rad.at(2.0) - 60f64.to_radians()).abs() < 1e-12);
    }

    /// AERO-12: a tail in the wing's plane 5 m behind it is in its
    /// downwash; the same tail 50 m above is not; a lone wing has none.
    #[test]
    fn a_tail_behind_a_wing_gets_downwash_and_one_far_above_does_not() {
        let wing = || planform(4.0, 1.5, 1.5, 0.0);
        let tail = || planform(2.0, 1.0, 1.0, 0.0);
        let factor = |tail_at: V3| {
            let c = coeffs(vec![
                body_part(1),
                wing_part(2, 1, Pose::IDENTITY, wing()),
                wing_part(3, 1, at(tail_at), tail()),
            ]);
            let (w, t) = (c[1].clone().unwrap(), c[2].clone().unwrap());
            assert_eq!(w.downwash_factor, 1.0, "the wing is ahead of the tail");
            t.downwash_factor
        };
        // A vertical fin there: the air the wing turns is along it.
        let (sn, cs) = (45f64.to_radians().sin(), 45f64.to_radians().cos());
        let upright = Pose {
            position: [0.0, -5.0, 0.0],
            rotation: [0.0, sn, 0.0, cs],
        };
        let c = coeffs(vec![
            body_part(1),
            wing_part(2, 1, Pose::IDENTITY, wing()),
            wing_part(3, 1, upright, tail()),
        ]);
        let fin = c[2].as_ref().unwrap().downwash_factor;
        assert!((fin - 1.0).abs() < 1e-12, "a vertical fin: {fin}");
        let near = factor([0.0, -5.0, 0.0]);
        assert!(near < 0.8, "in the plane: {near}");
        let far = factor([0.0, -5.0, 50.0]);
        assert!(far > 0.99, "50 m above: {far}");
        assert_eq!(lone(wing()).downwash_factor, 1.0);
    }

    /// Decision 9: panels joined in the tree with parallel normals are one
    /// half-wing; at 90° they are two.
    #[test]
    fn panels_joined_in_the_tree_make_one_half_wing() {
        let panel = || planform(2.0, 1.0, 1.0, 0.0);
        let inner = wing_part(2, 1, Pose::IDENTITY, panel());
        let outer = wing_part(3, 2, at([-2.0, 0.0, 0.0]), panel());
        let parts = vec![body_part(1), inner.clone(), outer.clone()];
        assert_eq!(half_wings(&parts), vec![vec![1, 2]]);
        let c = coeffs(parts);
        let s = 4.0;
        for w in [&c[1], &c[2]] {
            let w = w.as_ref().unwrap();
            assert!((w.aspect_ratio - 2.0 * 4.0 * 4.0 / s).abs() < 1e-12);
        }
        // The outer panel turned 90° about its span.
        let (sn, cs) = (45f64.to_radians().sin(), 45f64.to_radians().cos());
        let folded = AeroPart {
            pose: Pose {
                position: [-2.0, 0.0, 0.0],
                rotation: [sn, 0.0, 0.0, cs],
            },
            ..outer
        };
        let parts = vec![body_part(1), inner, folded];
        assert_eq!(half_wings(&parts), vec![vec![1], vec![2]]);
        let c = coeffs(parts);
        assert!((c[1].as_ref().unwrap().aspect_ratio - 4.0).abs() < 1e-12);
        // Two panels joined chordwise add area, not span.
        let behind = wing_part(3, 2, at([0.0, -1.0, 0.0]), panel());
        let parts = vec![
            body_part(1),
            wing_part(2, 1, Pose::IDENTITY, panel()),
            behind,
        ];
        assert_eq!(half_wings(&parts), vec![vec![1, 2]]);
        let c = coeffs(parts);
        assert!((c[1].as_ref().unwrap().aspect_ratio - 2.0 * 2.0 * 2.0 / 4.0).abs() < 1e-12);
        // Two halves joined to each other across the centreline are a whole
        // wing, tip to tip: b²/S, as each half reflected.
        let mut right = panel();
        right.mirrored = true;
        let parts = vec![
            body_part(1),
            wing_part(2, 1, Pose::IDENTITY, panel()),
            wing_part(3, 2, Pose::IDENTITY, right),
        ];
        assert_eq!(half_wings(&parts), vec![vec![1, 2]]);
        let c = coeffs(parts);
        assert!((c[1].as_ref().unwrap().aspect_ratio - 4.0 * 4.0 / 4.0).abs() < 1e-12);
        assert_eq!(
            c[1].as_ref().unwrap().aspect_ratio,
            lone(panel()).aspect_ratio
        );
        // On one side, an outer panel turned 180° about its normal, or drawn
        // mirrored, spans back toward the root: still one half-wing, 4 m.
        let turned_over = Pose {
            position: [-4.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 1.0, 0.0],
        };
        let mut drawn_mirrored = panel();
        drawn_mirrored.mirrored = true;
        for outer in [
            wing_part(3, 2, turned_over, panel()),
            wing_part(3, 2, at([-4.0, 0.0, 0.0]), drawn_mirrored),
        ] {
            let parts = vec![
                body_part(1),
                wing_part(2, 1, Pose::IDENTITY, panel()),
                outer,
            ];
            assert_eq!(half_wings(&parts), vec![vec![1, 2]]);
            let c = coeffs(parts);
            let ar = c[1].as_ref().unwrap().aspect_ratio;
            assert!((ar - 2.0 * 4.0 * 4.0 / 4.0).abs() < 1e-12, "AR {ar}");
        }
        // A half-wing spanning along the vessel's axis (a craft wider than
        // long seen along its span) is still a half-wing: one side of the
        // origin, whatever the axis.
        let (sn, cs) = (45f64.to_radians().sin(), 45f64.to_radians().cos());
        let along_axis = Pose {
            position: [0.0, -0.5, 0.0],
            rotation: [0.0, 0.0, sn, cs],
        };
        let c = coeffs(vec![
            body_part(1),
            wing_part(2, 1, along_axis, planform(2.0, 1.0, 1.0, 0.0)),
        ]);
        let ar = c[1].as_ref().unwrap().aspect_ratio;
        assert!((ar - 2.0 * 2.0 * 2.0 / 2.0).abs() < 1e-12, "AR {ar}");
        // Panels not joined to each other (both on the body) stay apart.
        let apart = vec![
            body_part(1),
            wing_part(2, 1, Pose::IDENTITY, panel()),
            wing_part(3, 1, at([-2.0, 0.0, 0.0]), panel()),
        ];
        assert_eq!(half_wings(&apart), vec![vec![1], vec![2]]);
    }

    /// Study §5.D.3: Nita–Scholz's theoretical efficiency of a tapered,
    /// unswept wing is near 1.
    #[test]
    fn oswald_factor_is_near_one_for_a_tapered_unswept_wing() {
        // AR 8 (reflected) at taper 0.45: span 4, chords 1.379 and 0.621.
        let root = 2.0 / 1.45;
        let w = planform(4.0, root, 0.45 * root, 0.0);
        let p = panel(&w).unwrap();
        assert!((2.0 * 16.0 / p.area_m2 - 8.0).abs() < 1e-9);
        let e = oswald_theoretical(8.0, p.cos_le, 0.45);
        assert!(e >= 0.98, "e_theo {e}");
        assert!(e <= 1.0);
    }

    /// Decision 0 (no NaN, no jump): every curve is finite for any sweep
    /// and taper a definition may state, the wave drag never negative, and
    /// FAR's leading-edge fits meet where they change over.
    #[test]
    fn wing_curves_are_finite_for_any_planform_and_the_fits_meet() {
        for sweep in [-79.0, -45.0, -10.0, 0.0, 10.0, 35.0, 60.0, 79.0] {
            for taper in [0.0, 0.05, 0.45, 1.0, 2.0] {
                for span in [0.1, 1.0, 20.0] {
                    let w = lone(planform(span, 1.0, taper, sweep));
                    for c in [
                        &w.lift_slope_per_rad,
                        &w.stall_angle_rad,
                        &w.wave_drag,
                        &w.induced_factor,
                        &w.k_le,
                    ] {
                        assert!(
                            c.0.iter().all(|x| x.is_finite()),
                            "{sweep}° {taper} {span}: {c:?}"
                        );
                    }
                    assert!(
                        w.wave_drag.0.iter().all(|x| *x >= 0.0),
                        "{sweep}° {taper} {span}: {:?}",
                        w.wave_drag
                    );
                    assert!(w.induced_factor.0.iter().all(|x| *x > 0.0));
                    assert!((MIN_ASPECT_RATIO..=MAX_ASPECT_RATIO).contains(&w.aspect_ratio));
                }
            }
        }
        // The wave drag is continuous at the ends of FAR's pieces.
        for (cos_le, tan_le) in [(1.0, 0.0), (0.8, 0.75), (0.3, 3.18)] {
            let r = 1.0 / f64::sqrt(cos_le);
            for m in [0.8 * r, 1.1 * r, (1.1 * r).min(1.2), 1.4] {
                let (a, b) = (
                    wave_drag(m - 1e-9, cos_le, tan_le),
                    wave_drag(m + 1e-9, cos_le, tan_le),
                );
                assert!((a - b).abs() < 1e-6, "Mach {m}, cos {cos_le}: {a} {b}");
            }
        }
        // K_LE's three fits meet at x = 0.5 and x = 1.
        for (a, tan_le) in [(2.0f64, 1.0f64), (6.0, 0.5)] {
            for x in [0.5f64, 1.0] {
                let m = (1.0 + (x * tan_le) * (x * tan_le)).sqrt();
                if m * m - 1.0 < MIN_BETA_SQUARED {
                    continue;
                }
                let (lo, hi) = (
                    leading_edge_factor(m - 1e-9, a, tan_le),
                    leading_edge_factor(m + 1e-9, a, tan_le),
                );
                assert!((lo - hi).abs() < 1e-6, "x {x}: {lo} {hi}");
            }
        }
        // A planform that makes no wing gives none, and no group.
        let mut bad = planform(0.0, 1.0, 1.0, 0.0);
        assert!(coeffs(vec![
            body_part(1),
            wing_part(2, 1, Pose::IDENTITY, bad.clone())
        ])[1]
            .is_none());
        bad.span_m = f64::NAN;
        assert!(half_wings(&[wing_part(2, 1, Pose::IDENTITY, bad)]).is_empty());
    }

    /// Study §5.E.1 as the brief states it: the centre at the quarter of
    /// the mean aerodynamic chord subsonic and its half supersonic, at its
    /// spanwise station, in the part's axes; a mirrored panel spans +X;
    /// incidence turns the chord and normal about the span.
    #[test]
    fn the_aerodynamic_centres_are_on_the_mean_aerodynamic_chord() {
        let mut w = planform(3.0, 2.0, 1.0, 0.0);
        w.root_offset_m = [0.1, 0.2, 0.3];
        let c = lone(w.clone());
        let taper: f64 = 0.5;
        let mac = 2.0 / 3.0 * 2.0 * (1.0 + taper + taper * taper) / (1.0 + taper);
        let y_mac = 3.0 / 3.0 * (1.0 + 2.0 * taper) / (1.0 + taper);
        assert!((c.mac_m - mac).abs() < 1e-12);
        assert!((c.area_m2 - 4.5).abs() < 1e-12);
        // The quarter-chord line is unswept: at the root it is 0.5 ahead.
        let want = [0.1 - y_mac, 0.2 + 0.5, 0.3];
        for (got, want) in c.ac_subsonic.iter().zip(want) {
            assert!((got - want).abs() < 1e-12, "{:?}", c.ac_subsonic);
        }
        // FAR's supersonic centre: 40 % of the chord, 0.15 MAC behind the
        // quarter.
        assert!((c.ac_subsonic[1] - c.ac_supersonic[1] - 0.15 * mac).abs() < 1e-12);
        w.mirrored = true;
        w.incidence_deg = 90.0;
        let m = lone(w);
        assert_eq!(m.span, [1.0, 0.0, 0.0]);
        assert!((m.ac_subsonic[0] - (0.1 + y_mac)).abs() < 1e-12);
        assert!((m.chord[2] - 1.0).abs() < 1e-12 && (m.normal[1] + 1.0).abs() < 1e-12);
    }

    /// A symmetric pair: left and right panels, and a tail pair behind
    /// them, at poses mirrored across the vessel's X = 0 plane (the right
    /// ones turned 180° about the axis, as a symmetric copy is), have
    /// equal coefficients in their own axes and mirrored centres in the
    /// vessel's; a right panel drawn mirrored (`mirrored`, spanning +X)
    /// has the same coefficients with its span and centres reflected.
    #[test]
    fn a_symmetric_pair_has_equal_coefficients_and_mirrored_centres() {
        // Turned 180° about the axis, a panel's incidence is turned too (its
        // leading edge goes down), so the turned pair has none; the
        // mirrored one below has some.
        let mut wing = planform(3.0, 2.0, 0.8, 30.0);
        let tail = planform(1.5, 1.0, 0.5, 20.0);
        let turned = |position: V3| Pose {
            position,
            rotation: [0.0, 1.0, 0.0, 0.0],
        };
        let parts = vec![
            body_part(1),
            wing_part(2, 1, at([-0.5, 0.0, 0.0]), wing.clone()),
            wing_part(3, 1, turned([0.5, 0.0, 0.0]), wing.clone()),
            wing_part(4, 1, at([-0.5, -6.0, 0.3]), tail.clone()),
            wing_part(5, 1, turned([0.5, -6.0, 0.3]), tail.clone()),
        ];
        let poses: Vec<Pose> = parts.iter().map(|p| p.pose).collect();
        let c = coeffs(parts);
        for (l, r) in [(1, 2), (3, 4)] {
            let (left, right) = (c[l].as_ref().unwrap(), c[r].as_ref().unwrap());
            assert_eq!(left, right, "panels {l} and {r}");
            for (a, b) in [
                (left.ac_subsonic, right.ac_subsonic),
                (left.ac_supersonic, right.ac_supersonic),
            ] {
                let (a, b) = (poses[l].apply(a), poses[r].apply(b));
                assert!((a[0] + b[0]).abs() < 1e-12 && (a[1] - b[1]).abs() < 1e-12);
            }
        }
        assert!(c[3].as_ref().unwrap().downwash_factor < 1.0);
        // The right panels drawn mirrored instead.
        wing.incidence_deg = 2.0;
        let mut right_wing = wing.clone();
        right_wing.mirrored = true;
        let mut right_tail = tail.clone();
        right_tail.mirrored = true;
        let c = coeffs(vec![
            body_part(1),
            wing_part(2, 1, at([-0.5, 0.0, 0.0]), wing),
            wing_part(3, 1, at([0.5, 0.0, 0.0]), right_wing),
            wing_part(4, 1, at([-0.5, -6.0, 0.3]), tail),
            wing_part(5, 1, at([0.5, -6.0, 0.3]), right_tail),
        ]);
        let reflect = |v: V3| [-v[0], v[1], v[2]];
        for (l, r) in [(1, 2), (3, 4)] {
            let (left, right) = (c[l].as_ref().unwrap(), c[r].as_ref().unwrap());
            let reflected = WingCoeffs {
                span: reflect(left.span),
                ac_subsonic: reflect(left.ac_subsonic),
                ac_supersonic: reflect(left.ac_supersonic),
                ..left.clone()
            };
            assert_eq!(&reflected, right, "panels {l} and {r}");
        }
    }
}
