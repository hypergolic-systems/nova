//! The static stability analysis the editor serves (AERO-14, AERO-19;
//! plan Task 7): lift, drag and their ratio at a condition, the drag area
//! against Mach, the centre of pressure and each stage's static margin as
//! its centre of mass moves, the stall angle, the derivatives by central
//! differences, and the linear longitudinal and lateral modes.
//!
//! Every figure is the evaluator's ([`crate::eval::evaluate`]) on the
//! vessel's model, steady (no stall history), so the editor's figures are
//! flight's at the same condition (AERO-15). The build side: `nalgebra` is
//! used here and nowhere else (plan Decision 17).
//!
//! The analysis axes are the textbook's body axes, from the model's main
//! axis: `x` toward the nose ([`Model::axis`]), `z` down and `y` to the
//! right (`y = z × x`). "Up" is the grid axis after the main axis (Y's is
//! +Z, the evaluator's own convention: a panel with normal +Z lifts at
//! positive α), so a craft along Y has `x = +Y`, `z = −Z`, `y = +X`. At
//! angle of attack α and sideslip β the vessel moves through the air at
//! `V·(cos α cos β·x + sin β·y + sin α cos β·z)`; a positive pitching
//! moment (about `y`) raises the nose.

use crate::curve::MACH_KNOTS;
use crate::eval::{evaluate, Air};
use crate::frame::{add, cross, dot, norm, scale, sub, unit, V3};
use crate::model::Model;
use std::collections::BTreeMap;

/// The flight condition the analysis is at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Condition {
    pub mach: f64,
    pub alpha_deg: f64,
    pub air: Air,
    pub gravity_m_s2: f64,
}

/// A part's mass at its centre, in the vessel frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MassPoint {
    pub part: u32,
    pub mass_kg: f64,
    pub position: V3,
}

/// A stage's masses when it starts and when it ends (its propellant
/// spent), first stage first.
#[derive(Clone, Debug, PartialEq)]
pub struct StageMasses {
    pub stage: u32,
    pub start: Vec<MassPoint>,
    pub end: Vec<MassPoint>,
}

/// The lengths and area the coefficients are taken on: the wings' total
/// area, their area-weighted mean aerodynamic chord and twice the largest
/// half-wing's span; with no wings, the largest section's (smoothed) area,
/// the length and the length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reference {
    pub area_m2: f64,
    pub chord_m: f64,
    pub span_m: f64,
}

/// The stability derivatives, per radian, at the condition about the first
/// stage's starting centre of mass, on [`Reference`]: lift, drag and
/// pitching moment against α; side force, rolling and yawing moment
/// against β; and the damping against the non-dimensional rates `q̂ =
/// qc/2V`, `p̂ = pb/2V`, `r̂ = rb/2V`. Central differences of ±1° in α and
/// β and ±0.01 in each rate.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Derivatives {
    pub cl_alpha: f64,
    pub cd_alpha: f64,
    pub cm_alpha: f64,
    pub cy_beta: f64,
    pub croll_beta: f64,
    pub cn_beta: f64,
    pub cm_q: f64,
    pub croll_p: f64,
    pub cn_r: f64,
}

/// A stage's static margin (AERO-14): distances from the nose along the
/// main axis, and `margin = (cop − com)/L`, positive where the centre of
/// pressure is behind the centre of mass (stable).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StageMargin {
    pub stage: u32,
    pub com_start_m: f64,
    pub com_end_m: f64,
    pub cop_m: f64,
    pub margin_start: f64,
    pub margin_end: f64,
}

/// A linear mode: one eigenvalue (s⁻¹), one of each complex pair (the one
/// with positive imaginary part). Stable where `real < 0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mode {
    pub name: &'static str,
    pub real: f64,
    pub imag: f64,
}

/// What [`analyse`] gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub lift_n: f64,
    pub drag_n: f64,
    /// 0 where there is no drag.
    pub lift_over_drag: f64,
    /// (Mach, `D/q` in m²) at α 0 at each of [`MACH_KNOTS`].
    pub drag_area_vs_mach: Vec<(f64, f64)>,
    /// (distance from the nose, area) of each slice: [`Model::area`].
    pub area: Vec<(f64, f64)>,
    pub stall_angle_deg: Option<f64>,
    pub margins: Vec<StageMargin>,
    pub derivatives: Derivatives,
    pub modes: Vec<Mode>,
    pub reference: Reference,
}

/// The step of the central differences in α and β, and of the centre of
/// pressure.
const ANGLE_STEP_RAD: f64 = std::f64::consts::PI / 180.0;
/// The step of the central differences in each non-dimensional rate.
const RATE_STEP: f64 = 0.01;
/// The stall sweep: 0° to 90° by 0.5°.
const STALL_STEP_DEG: f64 = 0.5;
const STALL_STEPS: usize = 180;
/// The Mach knot 0 is evaluated at (no air moves at Mach 0; the curves
/// are flat between the knots 0 and 0.3, so only the Reynolds number
/// differs).
const LEAST_MACH: f64 = 0.01;
/// The eigenvalue solver's tolerance and iteration bound (Decision 17).
const SCHUR_MAX_ITERATIONS: usize = 1000;

/// The analysis body axes (module doc).
#[derive(Clone, Copy)]
struct Axes {
    x: V3,
    y: V3,
    z: V3,
}

fn axes(model: &Model) -> Axes {
    let x = match unit(model.axis) {
        a if norm(a) > 0.0 => a,
        _ => [0.0, 1.0, 0.0],
    };
    // The grid axis the main axis is most along, and "up" the next one.
    let mut k = 0;
    for a in 1..3 {
        if x[a].abs() > x[k].abs() {
            k = a;
        }
    }
    let mut up = [0.0; 3];
    up[(k + 1) % 3] = 1.0;
    let z = unit(scale(sub(up, scale(x, dot(x, up))), -1.0));
    Axes {
        x,
        y: cross(z, x),
        z,
    }
}

/// `a/b`, or 0 where that is not a finite number (no air, no reference).
fn ratio(a: f64, b: f64) -> f64 {
    let r = a / b;
    if r.is_finite() {
        r
    } else {
        0.0
    }
}

/// The centre of mass of `masses`; the vessel's origin for no mass.
fn centre_of_mass(masses: &[MassPoint]) -> V3 {
    let (mut sum, mut total) = ([0.0; 3], 0.0);
    for m in masses {
        if m.mass_kg.is_finite() && m.position.iter().all(|x| x.is_finite()) {
            sum = add(sum, scale(m.position, m.mass_kg));
            total += m.mass_kg;
        }
    }
    if total > 0.0 {
        scale(sum, 1.0 / total)
    } else {
        [0.0; 3]
    }
}

/// The vessel flown at one speed about one centre of mass.
struct Flight<'a> {
    model: &'a Model,
    air: Air,
    axes: Axes,
    com: V3,
}

/// Force and moment about the centre of mass in the vessel frame.
type Load = (V3, V3);

impl Flight<'_> {
    /// The force and moment at `speed`, angles (rad) and body rates
    /// `[p, q, r]` (rad/s), steady.
    fn load(&self, speed: f64, alpha: f64, beta: f64, rates: [f64; 3]) -> Load {
        let Axes { x, y, z } = self.axes;
        let (ca, sa) = (alpha.cos(), alpha.sin());
        let (cb, sb) = (beta.cos(), beta.sin());
        let v = scale(
            add(add(scale(x, ca * cb), scale(y, sb)), scale(z, sa * cb)),
            speed,
        );
        let w = add(
            add(scale(x, rates[0]), scale(y, rates[1])),
            scale(z, rates[2]),
        );
        evaluate(
            self.model,
            &self.air,
            v,
            w,
            self.com,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &mut BTreeMap::new(),
            true,
        )
    }

    /// Lift (across the flow, upward at β 0) and drag of a load at `alpha`.
    fn lift_drag(&self, (f, _): Load, alpha: f64) -> (f64, f64) {
        let Axes { x, z, .. } = self.axes;
        let (ca, sa) = (alpha.cos(), alpha.sin());
        let along = add(scale(x, ca), scale(z, sa));
        let lift_dir = sub(scale(x, sa), scale(z, ca));
        (dot(f, lift_dir), -dot(f, along))
    }
}

/// The reference area, chord and span (see [`Reference`]).
fn reference(model: &Model) -> Reference {
    let (mut area, mut chord) = (0.0, 0.0);
    for w in model.parts.iter().filter_map(|p| p.wing.as_ref()) {
        if w.area_m2.is_finite() && w.mac_m.is_finite() && w.area_m2 > 0.0 {
            area += w.area_m2;
            chord += w.area_m2 * w.mac_m;
        }
    }
    if area > 0.0 {
        Reference {
            area_m2: area,
            chord_m: chord / area,
            span_m: model.span_m,
        }
    } else {
        let largest = model
            .area
            .iter()
            .map(|(_, a)| *a)
            .filter(|a| a.is_finite())
            .fold(0.0, f64::max);
        Reference {
            area_m2: largest,
            chord_m: model.reference_length_m,
            span_m: model.reference_length_m,
        }
    }
}

/// The analysis of `model` at `condition`, with `stages`' masses (first
/// stage first; none gives no margins and no modes, and the vessel's
/// origin as its centre of mass):
///
/// - lift, drag and L/D at the condition about the first stage's starting
///   centre of mass;
/// - the drag area at α 0 at each [`MACH_KNOTS`] entry, in the condition's
///   air (the knot 0 at Mach [`LEAST_MACH`]);
/// - the centre of pressure at the condition's Mach, `x_cop =
///   −(dM/dα)/(dN/dα)` about the nose at α 0 (±1°), N the normal force
///   and M the pitching moment, and each stage's margins against it; a
///   vessel with no normal-force slope has it at the nose and margins of 0;
/// - the stall angle: the α of greatest lift on a sweep 0..90° by 0.5°
///   (`None` where the lift still rises at 90°, or there is none);
/// - [`Derivatives`] at the condition's α;
/// - the modes ([`modes`]).
pub fn analyse(model: &Model, stages: &[StageMasses], condition: &Condition) -> Analysis {
    let axes = axes(model);
    let reference = reference(model);
    let first = stages.first();
    let flight = Flight {
        model,
        air: condition.air,
        axes,
        com: centre_of_mass(first.map_or(&[][..], |s| &s.start)),
    };
    let a = condition.air.speed_of_sound_m_s;
    let speed = condition.mach * a;
    let dynamic = |v: f64| 0.5 * condition.air.density_kg_m3 * v * v;
    let qbar = dynamic(speed);
    let alpha = condition.alpha_deg.to_radians();

    let (lift_n, drag_n) = flight.lift_drag(flight.load(speed, alpha, 0.0, [0.0; 3]), alpha);
    let lift_over_drag = if drag_n > 0.0 {
        ratio(lift_n, drag_n)
    } else {
        0.0
    };

    let drag_area_vs_mach = MACH_KNOTS
        .iter()
        .map(|&m| {
            let v = m.max(LEAST_MACH) * a;
            let (_, d) = flight.lift_drag(flight.load(v, 0.0, 0.0, [0.0; 3]), 0.0);
            (m, ratio(d, dynamic(v)))
        })
        .collect();

    let lifts: Vec<f64> = (0..=STALL_STEPS)
        .map(|i| {
            let al = (i as f64 * STALL_STEP_DEG).to_radians();
            flight
                .lift_drag(flight.load(speed, al, 0.0, [0.0; 3]), al)
                .0
        })
        .collect();
    let mut best = 0;
    for (i, l) in lifts.iter().enumerate() {
        if *l > lifts[best] {
            best = i;
        }
    }
    let stall_angle_deg =
        (best < STALL_STEPS && lifts[best] > 0.0).then_some(best as f64 * STALL_STEP_DEG);

    // The centre of pressure: normal force and pitching moment about the
    // nose, which lies on the main axis through the centre of mass.
    let nose = add(
        flight.com,
        scale(axes.x, model.nose_m - dot(flight.com, axes.x)),
    );
    let about_nose = |al: f64| {
        let (f, m) = flight.load(speed, al, 0.0, [0.0; 3]);
        let m = add(m, cross(sub(flight.com, nose), f));
        (-dot(f, axes.z), dot(m, axes.y))
    };
    let (n_hi, m_hi) = about_nose(ANGLE_STEP_RAD);
    let (n_lo, m_lo) = about_nose(-ANGLE_STEP_RAD);
    let cop = -(m_hi - m_lo) / (n_hi - n_lo);
    let cop_m = if cop.is_finite() { Some(cop) } else { None };
    let length = model.reference_length_m;
    let from_nose = |masses: &[MassPoint]| model.nose_m - dot(centre_of_mass(masses), axes.x);
    let margins = stages
        .iter()
        .map(|s| {
            let (com_start_m, com_end_m) = (from_nose(&s.start), from_nose(&s.end));
            let margin = |com: f64| cop_m.map_or(0.0, |cop| ratio(cop - com, length));
            StageMargin {
                stage: s.stage,
                com_start_m,
                com_end_m,
                cop_m: cop_m.unwrap_or(0.0),
                margin_start: margin(com_start_m),
                margin_end: margin(com_end_m),
            }
        })
        .collect();

    let derivatives = derivatives(&flight, speed, alpha, qbar, &reference);
    let modes = match first {
        Some(s) => {
            let (cl, cd) = (
                ratio(lift_n, qbar * reference.area_m2),
                ratio(drag_n, qbar * reference.area_m2),
            );
            modes(
                &flight,
                &s.start,
                speed,
                qbar,
                cl,
                cd,
                &derivatives,
                &reference,
                condition.gravity_m_s2,
            )
        }
        None => Vec::new(),
    };

    Analysis {
        lift_n,
        drag_n,
        lift_over_drag,
        drag_area_vs_mach,
        area: model.area.clone(),
        stall_angle_deg,
        margins,
        derivatives,
        modes,
        reference,
    }
}

/// [`Derivatives`] at `alpha` (β 0), by central differences.
fn derivatives(flight: &Flight, speed: f64, alpha: f64, qbar: f64, r: &Reference) -> Derivatives {
    let Axes { x, y, z } = flight.axes;
    let (qs, qsc, qsb) = (
        qbar * r.area_m2,
        qbar * r.area_m2 * r.chord_m,
        qbar * r.area_m2 * r.span_m,
    );
    let h = ANGLE_STEP_RAD;
    let longitudinal = |al: f64| {
        let load = flight.load(speed, al, 0.0, [0.0; 3]);
        let (l, d) = flight.lift_drag(load, al);
        (ratio(l, qs), ratio(d, qs), ratio(dot(load.1, y), qsc))
    };
    let (hi, lo) = (longitudinal(alpha + h), longitudinal(alpha - h));
    let lateral = |be: f64, rates: [f64; 3]| {
        let (f, m) = flight.load(speed, alpha, be, rates);
        (
            ratio(dot(f, y), qs),
            ratio(dot(m, x), qsb),
            ratio(dot(m, z), qsb),
        )
    };
    let (bhi, blo) = (lateral(h, [0.0; 3]), lateral(-h, [0.0; 3]));
    // A rate of `k` non-dimensional is `k·2V/l` rad/s.
    let rate = |l: f64| ratio(RATE_STEP * 2.0 * speed, l);
    let pitch = |k: f64| ratio(dot(flight.load(speed, alpha, 0.0, [0.0, k, 0.0]).1, y), qsc);
    let roll = |k: f64| ratio(dot(flight.load(speed, alpha, 0.0, [k, 0.0, 0.0]).1, x), qsb);
    let yaw = |k: f64| ratio(dot(flight.load(speed, alpha, 0.0, [0.0, 0.0, k]).1, z), qsb);
    let (q, p) = (rate(r.chord_m), rate(r.span_m));
    let d = 2.0 * RATE_STEP;
    Derivatives {
        cl_alpha: (hi.0 - lo.0) / (2.0 * h),
        cd_alpha: (hi.1 - lo.1) / (2.0 * h),
        cm_alpha: (hi.2 - lo.2) / (2.0 * h),
        cy_beta: (bhi.0 - blo.0) / (2.0 * h),
        croll_beta: (bhi.1 - blo.1) / (2.0 * h),
        cn_beta: (bhi.2 - blo.2) / (2.0 * h),
        cm_q: (pitch(q) - pitch(-q)) / d,
        croll_p: (roll(p) - roll(-p)) / d,
        cn_r: (yaw(p) - yaw(-p)) / d,
    }
}

/// The linear modes about steady, level flight at `u0` (textbook small
/// perturbations in body axes, θ₀ = 0), with point-mass inertia from
/// `masses` about their centre (kg·m², the product `I_xz` included; audit
/// row 29):
///
/// - longitudinal, state `[w, u, q, θ]`: `ẇ = Z_w w + Z_u u + u0 q`,
///   `u̇ = X_w w + X_u u − g θ`, `q̇ = M_w w + M_q q`, `θ̇ = q`, with
///   `X_u = −2C_D·QS/(m u0)`, `X_w = (C_L − C_Dα)·QS/(m u0)`, `Z_u =
///   −2C_L·QS/(m u0)`, `Z_w = −(C_Lα + C_D)·QS/(m u0)`, `M_w =
///   C_mα·QSc/(I_y u0)`, `M_q = C_mq·(c/2u0)·QSc/I_y` (the Mach
///   derivatives, `Z_q` and `M_ẇ` left out);
/// - lateral, state `[v, p, r, φ]`: `v̇ = Y_v v − u0 r + g φ`, `ṗ = L'·x`,
///   `ṙ = N'·x`, `φ̇ = p`, with `Y_v = C_Yβ·QS/(m u0)`, `L_v =
///   C_lβ·QSb/u0`, `L_p = C_lp·(b/2u0)·QSb`, `N_v = C_nβ·QSb/u0`, `N_r =
///   C_nr·(b/2u0)·QSb` (the cross derivatives `L_r`, `N_p` and `Y_p`,
///   `Y_r` left out), and `L' = (I_z L + I_xz N)/(I_x I_z − I_xz²)`, `N' =
///   (I_xz L + I_x N)/(I_x I_z − I_xz²)`.
///
/// Each set's eigenvalues are named as [`name_longitudinal`] and
/// [`name_lateral`] say; a set whose matrix is not finite (no mass, no
/// speed, no inertia about an axis: point masses all on the main axis have
/// none in roll) gives no modes.
#[allow(clippy::too_many_arguments)]
fn modes(
    flight: &Flight,
    masses: &[MassPoint],
    u0: f64,
    qbar: f64,
    cl: f64,
    cd: f64,
    d: &Derivatives,
    r: &Reference,
    g: f64,
) -> Vec<Mode> {
    let Axes { x, y, z } = flight.axes;
    let (mut m, mut ix, mut iy, mut iz, mut ixz) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in masses {
        if !(p.mass_kg.is_finite() && p.position.iter().all(|c| c.is_finite())) {
            continue;
        }
        let o = sub(p.position, flight.com);
        let (dx, dy, dz) = (dot(o, x), dot(o, y), dot(o, z));
        m += p.mass_kg;
        ix += p.mass_kg * (dy * dy + dz * dz);
        iy += p.mass_kg * (dx * dx + dz * dz);
        iz += p.mass_kg * (dx * dx + dy * dy);
        ixz += p.mass_kg * dx * dz;
    }
    let (s, c, b) = (r.area_m2, r.chord_m, r.span_m);
    let qs = qbar * s;
    let k = qs / (m * u0);
    let long = [
        [-(d.cl_alpha + cd) * k, -2.0 * cl * k, u0, 0.0],
        [(cl - d.cd_alpha) * k, -2.0 * cd * k, 0.0, -g],
        [
            d.cm_alpha * qs * c / (iy * u0),
            0.0,
            d.cm_q * c / (2.0 * u0) * qs * c / iy,
            0.0,
        ],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let den = ix * iz - ixz * ixz;
    let lm = [
        d.croll_beta * qs * b / u0,
        d.croll_p * b / (2.0 * u0) * qs * b,
        0.0,
    ];
    let nm = [
        d.cn_beta * qs * b / u0,
        0.0,
        d.cn_r * b / (2.0 * u0) * qs * b,
    ];
    let primed = |a: f64, bb: f64, i: usize| (a * lm[i] + bb * nm[i]) / den;
    let lat = [
        [d.cy_beta * k, 0.0, -u0, g],
        [
            primed(iz, ixz, 0),
            primed(iz, ixz, 1),
            primed(iz, ixz, 2),
            0.0,
        ],
        [
            primed(ixz, ix, 0),
            primed(ixz, ix, 1),
            primed(ixz, ix, 2),
            0.0,
        ],
        [0.0, 1.0, 0.0, 0.0],
    ];
    let mut out = Vec::new();
    if let Some(e) = eigenvalues(&long) {
        out.extend(name_longitudinal(&e));
    }
    if let Some(e) = eigenvalues(&lat) {
        out.extend(name_lateral(&e));
    }
    out
}

/// The eigenvalues `(real, imaginary)` of a 4×4 matrix (rows), by
/// `nalgebra`'s real Schur decomposition (Decision 17); `None` for a
/// matrix with an entry that is not finite, a decomposition that does not
/// converge, or eigenvalues that are not finite.
fn eigenvalues(m: &[[f64; 4]; 4]) -> Option<Vec<(f64, f64)>> {
    if !m.iter().flatten().all(|x| x.is_finite()) {
        return None;
    }
    let matrix = nalgebra::Matrix4::from_fn(|i, j| m[i][j]);
    let schur = nalgebra::Schur::try_new(matrix, f64::EPSILON, SCHUR_MAX_ITERATIONS)?;
    let e: Vec<(f64, f64)> = schur
        .complex_eigenvalues()
        .iter()
        .map(|c| (c.re, c.im))
        .collect();
    e.iter()
        .all(|(re, im)| re.is_finite() && im.is_finite())
        .then_some(e)
}

/// An eigenvalue, `(real, imaginary)`.
type Eigenvalue = (f64, f64);

/// The complex pairs (one of each, positive imaginary part) by magnitude,
/// greatest first, and the real eigenvalues the same.
fn split(e: &[Eigenvalue]) -> (Vec<Eigenvalue>, Vec<Eigenvalue>) {
    let by_size = |a: &(f64, f64), b: &(f64, f64)| {
        let (ma, mb) = (a.0.hypot(a.1), b.0.hypot(b.1));
        mb.total_cmp(&ma)
            .then(a.0.total_cmp(&b.0))
            .then(a.1.total_cmp(&b.1))
    };
    let mut pairs: Vec<_> = e.iter().copied().filter(|(_, im)| *im > 0.0).collect();
    let mut reals: Vec<_> = e.iter().copied().filter(|(_, im)| *im == 0.0).collect();
    pairs.sort_by(by_size);
    reals.sort_by(by_size);
    (pairs, reals)
}

fn named(names: &[&'static str], values: &[(f64, f64)]) -> Vec<Mode> {
    names
        .iter()
        .zip(values)
        .map(|(name, (real, imag))| Mode {
            name,
            real: *real,
            imag: *imag,
        })
        .collect()
}

/// Two complex pairs are the short period and the phugoid, the faster
/// first; anything else is "longitudinal" (pairs, then reals).
fn name_longitudinal(e: &[(f64, f64)]) -> Vec<Mode> {
    let (pairs, reals) = split(e);
    if pairs.len() == 2 {
        return named(&["short period", "phugoid"], &pairs);
    }
    let all: Vec<_> = pairs.into_iter().chain(reals).collect();
    named(&["longitudinal"; 4], &all)
}

/// One complex pair and two reals are the dutch roll, then the roll and
/// the spiral (the reals, the greater first); anything else is "lateral".
fn name_lateral(e: &[(f64, f64)]) -> Vec<Mode> {
    let (pairs, reals) = split(e);
    if pairs.len() == 1 && reals.len() == 2 {
        let all: Vec<_> = pairs.into_iter().chain(reals).collect();
        return named(&["dutch roll", "roll", "spiral"], &all);
    }
    let all: Vec<_> = pairs.into_iter().chain(reals).collect();
    named(&["lateral"; 4], &all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{build, AeroPart, VesselShape, WingPlanform};
    use crate::frame::Pose;
    use crate::geometry::test_shapes::{cylinder, plate};
    use std::sync::Arc;

    /// The air at 1,000 m on Kerbin, roughly (the editor's default
    /// altitude, Decision 13).
    const AIR: Air = Air {
        density_kg_m3: 1.11,
        speed_of_sound_m_s: 336.0,
        temperature_k: 281.0,
        adiabatic_index: 1.4,
    };

    fn condition(mach: f64, alpha_deg: f64) -> Condition {
        Condition {
            mach,
            alpha_deg,
            air: AIR,
            gravity_m_s2: 9.81,
        }
    }

    /// A square fin of 1 m, as a panel and its plate.
    fn fin() -> WingPlanform {
        WingPlanform {
            span_m: 1.0,
            root_chord_m: 1.0,
            tip_chord_m: 1.0,
            sweep_deg: 0.0,
            incidence_deg: 0.0,
            root_offset_m: [0.0; 3],
            mirrored: false,
        }
    }

    /// A cylinder 6 m long and 1.25 m across along +Y (nose at +Y), with
    /// four fins about it, their mid-chords at `fins_y`.
    fn rocket(fins_y: f64) -> Model {
        let mut parts = vec![AeroPart {
            id: 1,
            parent: 0,
            pose: Pose::IDENTITY,
            shape: Some(Arc::new(cylinder(0.625, 6.0, 32))),
            wing: None,
            canopy: None,
        }];
        for k in 0..4u32 {
            let theta = f64::from(k) * std::f64::consts::FRAC_PI_2;
            let rotation = [0.0, (theta / 2.0).sin(), 0.0, (theta / 2.0).cos()];
            let turn = Pose {
                position: [0.0; 3],
                rotation,
            };
            parts.push(AeroPart {
                id: 2 + k,
                parent: 1,
                pose: Pose {
                    position: turn.rotate([-0.625, fins_y, 0.0]),
                    rotation,
                },
                shape: Some(Arc::new(plate(1.0, 1.0, 0.05))),
                wing: Some(fin()),
                canopy: None,
            });
        }
        build(&VesselShape {
            parts,
            controlled: false,
        })
    }

    /// 1,200 kg in twelve points, three rings of four 0.5 m about the axis,
    /// 2 m apart, centred at `y` on the axis.
    fn masses(y: f64) -> Vec<MassPoint> {
        let mut out = Vec::new();
        for ring in [-2.0, 0.0, 2.0] {
            for p in [[0.5, 0.0], [-0.5, 0.0], [0.0, 0.5], [0.0, -0.5]] {
                out.push(MassPoint {
                    part: 1,
                    mass_kg: 100.0,
                    position: [p[0], y + ring, p[1]],
                });
            }
        }
        out
    }

    fn stage(start_y: f64, end_y: f64) -> StageMasses {
        StageMasses {
            stage: 0,
            start: masses(start_y),
            end: masses(end_y),
        }
    }

    /// AERO-14: a cylinder 6 m long with four fins at its tail is stable
    /// about a centre of mass at its middle (every margin above 0, `Cmα`
    /// below 0); the same fins at its nose make it unstable (every margin
    /// below 0).
    #[test]
    fn fins_at_the_tail_are_stable_and_at_the_nose_unstable() {
        let stages = [stage(0.0, 0.0), stage(0.3, -0.3)];
        for mach in [0.5, 1.5] {
            let tail = analyse(&rocket(-2.5), &stages, &condition(mach, 5.0));
            assert_eq!(tail.margins.len(), 2);
            for m in &tail.margins {
                assert!(
                    m.margin_start > 0.0 && m.margin_end > 0.0,
                    "Mach {mach}: {m:?}"
                );
                // The centre of mass is at the middle, 3 m from the nose.
                assert!((m.com_start_m - 3.0).abs() < 0.31, "{m:?}");
            }
            assert!(tail.derivatives.cm_alpha < 0.0, "{:?}", tail.derivatives);
            let nose = analyse(&rocket(2.5), &stages, &condition(mach, 5.0));
            for m in &nose.margins {
                assert!(
                    m.margin_start < 0.0 && m.margin_end < 0.0,
                    "Mach {mach}: {m:?}"
                );
            }
            assert!(nose.derivatives.cm_alpha > 0.0, "{:?}", nose.derivatives);
        }
    }

    /// AERO-14: the margin moves with the centre of mass: a stage whose
    /// centre of mass ends further back than it starts ends with less
    /// margin, by the distance moved over the length.
    #[test]
    fn the_margin_moves_with_the_centre_of_mass() {
        let model = rocket(-2.5);
        let a = analyse(&model, &[stage(0.5, -0.5)], &condition(0.5, 5.0));
        let m = a.margins[0];
        assert!((m.com_end_m - m.com_start_m - 1.0).abs() < 1e-9, "{m:?}");
        assert!(m.margin_end < m.margin_start, "{m:?}");
        let l = model.reference_length_m;
        assert!((m.margin_start - (m.cop_m - m.com_start_m) / l).abs() < 1e-12);
        assert!(
            (m.margin_start - m.margin_end - 1.0 / l).abs() < 1e-9,
            "{m:?}"
        );
    }

    /// AERO-11 with AERO-19: the stall angle the analysis finds is lower
    /// for a wing of higher aspect ratio, and is the panel's own (FAR's
    /// `1.6/CLα`, study §5.C.1) to the sweep's step.
    #[test]
    fn stall_angle_is_lower_for_a_higher_aspect_ratio_wing() {
        let wing = |span: f64| {
            build(&VesselShape {
                parts: vec![AeroPart {
                    id: 1,
                    parent: 0,
                    pose: Pose::IDENTITY,
                    shape: None,
                    wing: Some(WingPlanform {
                        span_m: span,
                        ..fin()
                    }),
                    canopy: None,
                }],
                controlled: false,
            })
        };
        let mach = 0.3;
        let stall = |model: &Model| {
            let found = analyse(model, &[], &condition(mach, 5.0))
                .stall_angle_deg
                .expect("a stall");
            let own = model.parts[0]
                .wing
                .as_ref()
                .unwrap()
                .stall_angle_rad
                .at(mach);
            assert!(
                (found - own.to_degrees()).abs() <= STALL_STEP_DEG,
                "{found} {own}"
            );
            found
        };
        let (long, short) = (wing(4.0), wing(1.0));
        assert!(stall(&long) < stall(&short));
    }

    fn sorted(mut e: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
        e.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        e
    }

    /// Decision 17: the eigenvalues of a diagonal matrix and of one with a
    /// rotation block of ±2i, to 1e-9; a matrix with a NaN gives none and
    /// does not panic.
    #[test]
    fn eigenvalues_of_known_matrices() {
        let close = |got: Vec<(f64, f64)>, want: &[(f64, f64)]| {
            let got = sorted(got);
            assert_eq!(got.len(), want.len());
            for (g, w) in got.iter().zip(want) {
                assert!(
                    (g.0 - w.0).abs() < 1e-9 && (g.1 - w.1).abs() < 1e-9,
                    "{got:?}"
                );
            }
        };
        let diagonal = [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 3.0, 0.0, 0.0],
            [0.0, 0.0, -0.5, 0.0],
            [0.0, 0.0, 0.0, 7.0],
        ];
        close(
            eigenvalues(&diagonal).unwrap(),
            &[(-1.0, 0.0), (-0.5, 0.0), (3.0, 0.0), (7.0, 0.0)],
        );
        let rotation = [
            [0.0, 2.0, 0.0, 0.0],
            [-2.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 4.0],
            [0.0, 0.0, 0.0, -3.0],
        ];
        close(
            eigenvalues(&rotation).unwrap(),
            &[(-3.0, 0.0), (-1.0, 0.0), (0.0, -2.0), (0.0, 2.0)],
        );
        let mut nan = diagonal;
        nan[2][1] = f64::NAN;
        assert_eq!(eigenvalues(&nan), None);
        nan[2][1] = f64::INFINITY;
        assert_eq!(eigenvalues(&nan), None);
        // One pair and two reals are the lateral modes, the reals by size.
        let names: Vec<&str> = name_lateral(&eigenvalues(&rotation).unwrap())
            .iter()
            .map(|m| m.name)
            .collect();
        assert_eq!(names, ["dutch roll", "roll", "spiral"]);
    }

    /// The tail-finned cylinder's modes are damped. The model is the
    /// textbook's (no `L_r`, `N_p`), and an axisymmetric vessel has no
    /// rolling moment from sideslip, so its spiral mode is neutral (the
    /// bank angle changes nothing): its eigenvalue is 0 to rounding, the
    /// brief's "every mode's real part < 0" adapted to that (plan rules).
    #[test]
    fn a_stable_rocket_has_damped_modes() {
        let a = analyse(&rocket(-2.5), &[stage(0.0, 0.0)], &condition(0.5, 5.0));
        let names: Vec<&str> = a.modes.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            ["short period", "phugoid", "dutch roll", "roll", "spiral"],
            "{:?}",
            a.modes
        );
        let scale = a.modes.iter().map(|m| m.real.abs()).fold(0.0, f64::max);
        for m in &a.modes {
            if m.name == "spiral" {
                assert!(m.real.abs() <= 1e-9 * scale, "{m:?}");
            } else {
                assert!(m.real < 0.0, "{:?}", a.modes);
            }
        }
    }

    /// Review Focus 2: in a vacuum, at rest, and with no stages, the
    /// analysis is all finite: no NaN reaches the editor.
    #[test]
    fn vacuum_rest_and_no_stages_give_no_nan() {
        let model = rocket(-2.5);
        let vacuum = Condition {
            air: Air {
                density_kg_m3: 0.0,
                ..AIR
            },
            ..condition(0.5, 5.0)
        };
        for (stages, c) in [
            (vec![stage(0.0, 0.0)], vacuum),
            (vec![stage(0.0, 0.0)], condition(0.0, 5.0)),
            (Vec::new(), condition(0.5, 5.0)),
        ] {
            let a = analyse(&model, &stages, &c);
            let text = format!("{a:?}");
            assert!(!text.contains("NaN") && !text.contains("inf"), "{text}");
        }
    }

    /// The same model, stages and condition give the same analysis, to
    /// the bit.
    #[test]
    fn analysis_is_deterministic() {
        let model = rocket(-2.5);
        let stages = [stage(0.5, -0.5), stage(0.0, 0.0)];
        let one = analyse(&model, &stages, &condition(0.9, 4.0));
        let two = analyse(&model.clone(), &stages, &condition(0.9, 4.0));
        assert_eq!(format!("{one:?}"), format!("{two:?}"));
        assert_eq!(one, two);
    }
}
