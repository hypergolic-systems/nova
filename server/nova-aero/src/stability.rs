//! The static stability analysis the editor serves (AERO-14, AERO-19;
//! plan Task 7): lift, drag and their ratio at a condition, the drag area
//! against Mach, the centre of pressure and each stage's static margin as
//! its centre of mass moves, the stall angle, the derivatives by central
//! differences, and the linear longitudinal and lateral modes about the
//! trimmed flight.
//!
//! Every figure is the evaluator's ([`crate::eval::evaluate`]) on the
//! vessel's model, steady (no stall history), so the editor's figures are
//! flight's at the same condition (AERO-15). The build side: `nalgebra` is
//! used here and nowhere else (plan Decision 17).
//!
//! The analysis axes are the textbook's body axes, from the model's main
//! axis: `x` toward the nose ([`Model::axis`]), `z` down and `y` to the
//! right (`y = z × x`). Up is the root's −Z made square to the main axis,
//! as KSP has a vessel's top: positive pitch input turns the nose toward
//! the reference transform's −Z (`ModuleReactionWheel.cs` 289–291, 411: a
//! torque of `rotation · −(pitch, roll, yaw)`, with `PITCH_UP` raising
//! `pitch`, `FlightInputHandler.cs` 1529–1540, `GameSettings.cs` 1230), and
//! a craft on its wheels has `−forward` as its up (`ModuleWheelSteering.cs`
//! 725–742). Where the main axis is ±Z, up is the root's −X, the next axis,
//! taken the same way. So a craft along Y has `x = +Y`, `z = +Z`, `y = −X`.
//! At angle of attack α and sideslip β the vessel moves through the air at
//! `V·(cos α cos β·x + sin β·y + sin α cos β·z)`; a positive pitching
//! moment (about `y`) raises the nose.
//!
//! What is left to the editor's analysis (Tasks 13, 13a): the reference
//! span's convention (twice the largest half-wing's semispan) against
//! FAR's, and the centre of pressure, which is taken at α 0 only.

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

/// The stability derivatives at the analysis's α ([`Analysis::trim_alpha_deg`])
/// about the first stage's starting centre of mass, on [`Reference`]:
/// lift, drag and pitching moment against α; side force, rolling and yawing
/// moment against β (per radian); the body-axis normal force (`C_Z`, along
/// `z`, down), pitching moment, side force, rolling and yawing moment
/// against the non-dimensional rates `q̂ = qc/2V`, `p̂ = pb/2V`, `r̂ =
/// rb/2V`; and lift, drag and pitching moment against Mach (per unit
/// Mach). Central differences of ±1° in α and β, ±0.01 in each rate and
/// ±0.05 in Mach.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Derivatives {
    pub cl_alpha: f64,
    pub cd_alpha: f64,
    pub cm_alpha: f64,
    pub cy_beta: f64,
    pub croll_beta: f64,
    pub cn_beta: f64,
    pub cz_q: f64,
    pub cm_q: f64,
    pub cy_p: f64,
    pub croll_p: f64,
    pub cn_p: f64,
    pub cy_r: f64,
    pub croll_r: f64,
    pub cn_r: f64,
    pub cl_mach: f64,
    pub cd_mach: f64,
    pub cm_mach: f64,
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
    /// Lift, drag and their ratio at the condition's α.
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
    /// Whether level flight was trimmed: an α within ±30° whose lift
    /// carries the first stage's starting weight.
    pub trimmed: bool,
    /// The α the derivatives and modes are taken at: the trim's, or the
    /// condition's where it was not trimmed.
    pub trim_alpha_deg: f64,
    pub derivatives: Derivatives,
    pub modes: Vec<Mode>,
    pub reference: Reference,
}

/// The step of the central differences in α and β, and of the centre of
/// pressure.
const ANGLE_STEP_RAD: f64 = std::f64::consts::PI / 180.0;
/// The step of the central differences in each non-dimensional rate.
const RATE_STEP: f64 = 0.01;
/// The step of the central differences in Mach.
const MACH_STEP: f64 = 0.05;
/// The stall sweep: 0° to 90° by 0.5°.
const STALL_STEP_DEG: f64 = 0.5;
const STALL_STEPS: usize = 180;
/// The Mach knot 0 is evaluated at (no air moves at Mach 0; the curves
/// are flat between the knots 0 and 0.3, so only the Reynolds number
/// differs), and the least Mach a Mach derivative is taken from.
const LEAST_MACH: f64 = 0.01;
/// The trim's search (FAR's): α within ±30°, by the secant method from
/// 0° and 2° held to a bracket once there is one, to a lift coefficient
/// within 1e-9 of the one needed.
const TRIM_LIMIT_RAD: f64 = std::f64::consts::PI / 6.0;
const TRIM_STEPS: usize = 100;
const TRIM_TOLERANCE: f64 = 1e-9;
/// The eigenvalue solver's iteration bound (Decision 17).
const SCHUR_MAX_ITERATIONS: usize = 1000;
/// An eigenvalue whose imaginary part is below this share of its size is
/// real.
const REAL_SHARE: f64 = 1e-9;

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
    // Up: the root's −Z square to the main axis; −X where that is the
    // main axis itself.
    let square = |up: V3| sub(up, scale(x, dot(x, up)));
    let mut up = square([0.0, 0.0, -1.0]);
    if norm(up) < 1e-6 {
        up = square([-1.0, 0.0, 0.0]);
    }
    let z = unit(scale(up, -1.0));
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

/// The mass points that are numbers.
fn finite(masses: &[MassPoint]) -> impl Iterator<Item = &MassPoint> {
    masses
        .iter()
        .filter(|m| m.mass_kg.is_finite() && m.position.iter().all(|x| x.is_finite()))
}

/// The centre of mass of `masses`; the vessel's origin for no mass.
fn centre_of_mass(masses: &[MassPoint]) -> V3 {
    let (mut sum, mut total) = ([0.0; 3], 0.0);
    for m in finite(masses) {
        sum = add(sum, scale(m.position, m.mass_kg));
        total += m.mass_kg;
    }
    if total > 0.0 {
        scale(sum, 1.0 / total)
    } else {
        [0.0; 3]
    }
}

/// The vessel's cross-section (smoothed) at `s` from the nose, linear
/// between the slices' middles and held at the end slices; 0 off the body.
fn section_at(model: &Model, s: f64) -> f64 {
    let area = &model.area;
    let (Some(first), Some(last)) = (area.first(), area.last()) else {
        return 0.0;
    };
    if !(s >= 0.0 && s <= model.reference_length_m) {
        return 0.0;
    }
    if s <= first.0 {
        return first.1;
    }
    if s >= last.0 {
        return last.1;
    }
    for w in area.windows(2) {
        let ((s0, a0), (s1, a1)) = (w[0], w[1]);
        if s >= s0 && s <= s1 {
            return a0 + (a1 - a0) * ratio(s - s0, s1 - s0);
        }
    }
    0.0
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
/// stage first; none gives no margins, no trim and no modes, and the
/// vessel's origin as its centre of mass):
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
/// - the trim (FAR's): the α within ±30° at which the lift coefficient is
///   `m·g/(q·S)`, by the secant method; where there is none, the
///   condition's α, and [`Analysis::trimmed`] false;
/// - [`Derivatives`] at that α;
/// - the modes about level flight at that α ([`modes`]).
pub fn analyse(model: &Model, stages: &[StageMasses], condition: &Condition) -> Analysis {
    let axes = axes(model);
    let reference = reference(model);
    let first = stages.first();
    let start: &[MassPoint] = first.map_or(&[], |s| &s.start);
    let flight = Flight {
        model,
        air: condition.air,
        axes,
        com: centre_of_mass(start),
    };
    let a = condition.air.speed_of_sound_m_s;
    let speed = condition.mach * a;
    let dynamic = |v: f64| 0.5 * condition.air.density_kg_m3 * v * v;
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

    let mass: f64 = finite(start).map(|m| m.mass_kg).sum();
    let at = Point {
        flight: &flight,
        mach: condition.mach,
        sound: a,
        density: condition.air.density_kg_m3,
        reference,
    };
    let trim = at.trim(mass * condition.gravity_m_s2);
    let trim_alpha = trim.unwrap_or(alpha);
    let derivatives = at.derivatives(trim_alpha);
    let modes = if first.is_some() {
        let inertia = inertia(model, &flight, start);
        let steady = at.steady(trim_alpha, mass, condition.gravity_m_s2, inertia);
        modes(&steady, &derivatives)
    } else {
        Vec::new()
    };

    Analysis {
        lift_n,
        drag_n,
        lift_over_drag,
        drag_area_vs_mach,
        area: model.area.clone(),
        stall_angle_deg,
        margins,
        trimmed: trim.is_some(),
        trim_alpha_deg: trim_alpha.to_degrees(),
        derivatives,
        modes,
        reference,
    }
}

/// The vessel's inertia about the centre of mass in the analysis axes,
/// kg·m² (audit row 29): each mass point's parallel-axis terms, and its own
/// as a uniform solid cylinder along the main axis of the radius of the
/// vessel's section at its station, `r = √(A/π)` ([`section_at`]): `m r²/2`
/// in roll, `m r²/4` in pitch and yaw (FAR adds each body's own). The
/// product `I_xz` is the points'.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Inertia {
    ix: f64,
    iy: f64,
    iz: f64,
    ixz: f64,
}

fn inertia(model: &Model, flight: &Flight, masses: &[MassPoint]) -> Inertia {
    let Axes { x, y, z } = flight.axes;
    let mut i = Inertia::default();
    for p in finite(masses) {
        let o = sub(p.position, flight.com);
        let (dx, dy, dz) = (dot(o, x), dot(o, y), dot(o, z));
        let r2 = section_at(model, model.nose_m - dot(p.position, x)) / std::f64::consts::PI;
        let m = p.mass_kg;
        i.ix += m * (dy * dy + dz * dz) + m * r2 / 2.0;
        i.iy += m * (dx * dx + dz * dz) + m * r2 / 4.0;
        i.iz += m * (dx * dx + dy * dy) + m * r2 / 4.0;
        i.ixz += m * dx * dz;
    }
    i
}

/// The vessel at the condition's Mach and air, on its reference.
struct Point<'a> {
    flight: &'a Flight<'a>,
    mach: f64,
    sound: f64,
    density: f64,
    reference: Reference,
}

/// Lift, drag and pitching moment coefficients.
type Longitudinal = (f64, f64, f64);

impl Point<'_> {
    fn qs(&self, speed: f64) -> f64 {
        0.5 * self.density * speed * speed * self.reference.area_m2
    }

    /// `C_L`, `C_D`, `C_m` at `mach` and `alpha`, β 0, no rotation.
    fn longitudinal(&self, mach: f64, alpha: f64) -> Longitudinal {
        let speed = mach * self.sound;
        let qs = self.qs(speed);
        let load = self.flight.load(speed, alpha, 0.0, [0.0; 3]);
        let (l, d) = self.flight.lift_drag(load, alpha);
        let m = dot(load.1, self.flight.axes.y);
        (
            ratio(l, qs),
            ratio(d, qs),
            ratio(m, qs * self.reference.chord_m),
        )
    }

    /// The α (rad) within ±30° whose lift carries `weight_n`: the secant
    /// method from 0° and 2°, each step held to ±30°, and once two α have
    /// been found on either side of the root, kept between them (a step
    /// that leaves them is a bisection). `None` where no α within ±30° is
    /// found in [`TRIM_STEPS`] steps.
    fn trim(&self, weight_n: f64) -> Option<f64> {
        let need = ratio(weight_n, self.qs(self.mach * self.sound));
        if !(weight_n > 0.0 && need > 0.0) {
            return None;
        }
        let f = |a: f64| self.longitudinal(self.mach, a).0 - need;
        let tolerance = TRIM_TOLERANCE * need.max(1.0);
        let (mut a0, mut a1) = (0.0, 2f64.to_radians());
        let (mut f0, mut f1) = (f(a0), f(a1));
        // The α at which the lift is short of the need and over it.
        let mut bracket: (Option<f64>, Option<f64>) = (None, None);
        let note = |a: f64, fa: f64, bracket: &mut (Option<f64>, Option<f64>)| {
            if fa < 0.0 {
                bracket.0 = Some(a);
            } else if fa > 0.0 {
                bracket.1 = Some(a);
            }
        };
        note(a0, f0, &mut bracket);
        note(a1, f1, &mut bracket);
        for _ in 0..TRIM_STEPS {
            if f1.abs() <= tolerance {
                return Some(a1);
            }
            let secant = a1 - f1 * (a1 - a0) / (f1 - f0);
            let next = match bracket {
                (Some(lo), Some(hi)) => {
                    let (l, h) = if lo < hi { (lo, hi) } else { (hi, lo) };
                    if secant.is_finite() && secant > l && secant < h {
                        secant
                    } else {
                        0.5 * (lo + hi)
                    }
                }
                _ if secant.is_finite() => secant.clamp(-TRIM_LIMIT_RAD, TRIM_LIMIT_RAD),
                _ => return None,
            };
            if next == a1 {
                break;
            }
            let fn_ = f(next);
            if !fn_.is_finite() {
                return None;
            }
            note(next, fn_, &mut bracket);
            (a0, f0, a1, f1) = (a1, f1, next, fn_);
        }
        (f1.abs() <= tolerance).then_some(a1)
    }

    /// [`Derivatives`] at `alpha` (β 0), by central differences.
    fn derivatives(&self, alpha: f64) -> Derivatives {
        let flight = self.flight;
        let Axes { x, y, z } = flight.axes;
        let r = &self.reference;
        let speed = self.mach * self.sound;
        let qs = self.qs(speed);
        let (qsc, qsb) = (qs * r.chord_m, qs * r.span_m);
        let h = ANGLE_STEP_RAD;
        let (hi, lo) = (
            self.longitudinal(self.mach, alpha + h),
            self.longitudinal(self.mach, alpha - h),
        );
        // Never below the least Mach the evaluator makes a force at: near
        // Mach 0 the difference is one-sided toward the faster flow.
        let (m_hi, m_lo) = (
            self.mach + MACH_STEP,
            (self.mach - MACH_STEP).max(LEAST_MACH),
        );
        let (mhi, mlo) = (
            self.longitudinal(m_hi, alpha),
            self.longitudinal(m_lo, alpha),
        );
        let dm = m_hi - m_lo;
        // Side force, rolling, yawing moment; and the normal force and
        // pitching moment.
        let coefficients = |be: f64, rates: [f64; 3]| {
            let (f, m) = flight.load(speed, alpha, be, rates);
            [
                ratio(dot(f, y), qs),
                ratio(dot(m, x), qsb),
                ratio(dot(m, z), qsb),
                ratio(dot(f, z), qs),
                ratio(dot(m, y), qsc),
            ]
        };
        let (bhi, blo) = (coefficients(h, [0.0; 3]), coefficients(-h, [0.0; 3]));
        // A rate of `k` non-dimensional is `k·2V/l` rad/s.
        let rate = |l: f64| ratio(RATE_STEP * 2.0 * speed, l);
        let (q, pr) = (rate(r.chord_m), rate(r.span_m));
        let d = 2.0 * RATE_STEP;
        let per = |axis: usize, k: f64| {
            let mut w = [0.0; 3];
            w[axis] = k;
            let (a, b) = (coefficients(0.0, w), {
                w[axis] = -k;
                coefficients(0.0, w)
            });
            let mut out = [0.0; 5];
            for i in 0..5 {
                out[i] = (a[i] - b[i]) / d;
            }
            out
        };
        let (p_, q_, r_) = (per(0, pr), per(1, q), per(2, pr));
        Derivatives {
            cl_alpha: (hi.0 - lo.0) / (2.0 * h),
            cd_alpha: (hi.1 - lo.1) / (2.0 * h),
            cm_alpha: (hi.2 - lo.2) / (2.0 * h),
            cy_beta: (bhi[0] - blo[0]) / (2.0 * h),
            croll_beta: (bhi[1] - blo[1]) / (2.0 * h),
            cn_beta: (bhi[2] - blo[2]) / (2.0 * h),
            cz_q: q_[3],
            cm_q: q_[4],
            cy_p: p_[0],
            croll_p: p_[1],
            cn_p: p_[2],
            cy_r: r_[0],
            croll_r: r_[1],
            cn_r: r_[2],
            cl_mach: ratio(mhi.0 - mlo.0, dm),
            cd_mach: ratio(mhi.1 - mlo.1, dm),
            cm_mach: ratio(mhi.2 - mlo.2, dm),
        }
    }

    /// The steady flight the modes are about, at `alpha`.
    fn steady(&self, alpha: f64, mass: f64, g: f64, inertia: Inertia) -> Steady {
        let (cl, cd, _) = self.longitudinal(self.mach, alpha);
        Steady {
            speed: self.mach * self.sound,
            mach: self.mach,
            alpha,
            qs: self.qs(self.mach * self.sound),
            mass,
            g,
            inertia,
            reference: self.reference,
            cl,
            cd,
        }
    }
}

/// Level flight at `alpha` (the flight path level, so θ₀ = α), what the
/// linear modes are about.
#[derive(Clone, Copy, Debug)]
struct Steady {
    speed: f64,
    mach: f64,
    alpha: f64,
    qs: f64,
    mass: f64,
    g: f64,
    inertia: Inertia,
    reference: Reference,
    cl: f64,
    cd: f64,
}

/// The longitudinal matrix, state `[w, u, q, θ]`, in body axes about level
/// flight at α (`U₀ = V cos α`, `W₀ = V sin α`, θ₀ = α):
///
/// - `ẇ = Z_w w + Z_u u + (U₀ + Z_q) q − g sin θ₀ θ`
/// - `u̇ = X_w w + X_u u − W₀ q − g cos θ₀ θ`
/// - `q̇ = M_w w + M_u u + M_q q`, `θ̇ = q`
///
/// The force derivatives in `u` and `w` linearise `Q S C(M, α)` (Nelson's
/// forms at α 0) for the body-axis `C_X = C_L sin α − C_D cos α` and `C_Z
/// = −C_L cos α − C_D sin α`: with the speed (`(2C + M·∂C/∂M)/V`) by
/// `∂V/∂u = cos α` and `∂V/∂w = sin α`, and with α (`∂C/∂α`) by `∂α/∂u =
/// −sin α/V` and `∂α/∂w = cos α/V`. The moment's are the same with `C_m`
/// itself taken as 0, held trimmed by the controls (Nelson's `C_m0 = 0`;
/// only the lift is trimmed here). `Z_q =
/// C_Zq·(c/2V)·QS/m`, `M_q = C_mq·(c/2V)·QSc/I_y`. Left out: `X_q` and
/// `M_ẇ` (no derivatives for them), and the products of inertia other than
/// `I_xz`.
fn longitudinal_matrix(s: &Steady, d: &Derivatives) -> [[f64; 4]; 4] {
    let (sa, ca) = s.alpha.sin_cos();
    let v = s.speed;
    let (u0, w0) = (v * ca, v * sa);
    let c = s.reference.chord_m;
    let cx = s.cl * sa - s.cd * ca;
    let cz = -s.cl * ca - s.cd * sa;
    let cx_a = d.cl_alpha * sa + s.cl * ca - d.cd_alpha * ca + s.cd * sa;
    let cz_a = -d.cl_alpha * ca + s.cl * sa - d.cd_alpha * sa - s.cd * ca;
    let cx_m = d.cl_mach * sa - d.cd_mach * ca;
    let cz_m = -d.cl_mach * ca - d.cd_mach * sa;
    // d/du and d/dw of a coefficient force `Q S C`, per unit mass or
    // inertia `k`.
    let du = |coef: f64, coef_m: f64, coef_a: f64, k: f64| {
        k * ((2.0 * coef + s.mach * coef_m) / v * ca - coef_a * sa / v)
    };
    let dw = |coef: f64, coef_m: f64, coef_a: f64, k: f64| {
        k * ((2.0 * coef + s.mach * coef_m) / v * sa + coef_a * ca / v)
    };
    let (km, ki) = (s.qs / s.mass, s.qs * c / s.inertia.iy);
    let (sth, cth) = (sa, ca);
    [
        [
            dw(cz, cz_m, cz_a, km),
            du(cz, cz_m, cz_a, km),
            u0 + d.cz_q * c / (2.0 * v) * km,
            -s.g * sth,
        ],
        [
            dw(cx, cx_m, cx_a, km),
            du(cx, cx_m, cx_a, km),
            -w0,
            -s.g * cth,
        ],
        [
            dw(0.0, d.cm_mach, d.cm_alpha, ki),
            // The pitching moment is trimmed by the controls (only the
            // lift is trimmed here, as FAR does), so no `2C_m/V`: Nelson's
            // `M_u` from `M·∂C_m/∂M`.
            du(0.0, d.cm_mach, d.cm_alpha, ki),
            d.cm_q * c / (2.0 * v) * ki,
            0.0,
        ],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

/// The lateral matrix, state `[v, p, r, φ]`, in body axes about level
/// flight at α (Nelson's, with the body-axis kinematic terms):
///
/// - `v̇ = Y_v v + (Y_p + W₀) p + (Y_r − U₀) r + g cos θ₀ φ`
/// - `ṗ = L′_v v + L′_p p + L′_r r`, `ṙ = N′_v v + N′_p p + N′_r r`
/// - `φ̇ = p + tan θ₀ r`
///
/// with `Y_v = C_Yβ·QS/(mV)`, `Y_p = C_Yp·(b/2V)·QS/m` (and `r`), `L_v =
/// C_lβ·QSb/V`, `L_p = C_lp·(b/2V)·QSb` (and `r`, and `N` the same), and
/// `L′ = (I_z L + I_xz N)/(I_x I_z − I_xz²)`, `N′ = (I_xz L + I_x N)/(I_x
/// I_z − I_xz²)`.
fn lateral_matrix(s: &Steady, d: &Derivatives) -> [[f64; 4]; 4] {
    let (sa, ca) = s.alpha.sin_cos();
    let v = s.speed;
    let (u0, w0) = (v * ca, v * sa);
    let b = s.reference.span_m;
    let k = s.qs / s.mass;
    let half = b / (2.0 * v);
    let qsb = s.qs * b;
    let lm = [
        d.croll_beta * qsb / v,
        d.croll_p * half * qsb,
        d.croll_r * half * qsb,
    ];
    let nm = [
        d.cn_beta * qsb / v,
        d.cn_p * half * qsb,
        d.cn_r * half * qsb,
    ];
    let Inertia { ix, iz, ixz, .. } = s.inertia;
    let den = ix * iz - ixz * ixz;
    let primed = |a: f64, bb: f64, i: usize| (a * lm[i] + bb * nm[i]) / den;
    [
        [
            d.cy_beta * k / v,
            d.cy_p * half * k + w0,
            d.cy_r * half * k - u0,
            s.g * ca,
        ],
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
        [0.0, 1.0, sa / ca, 0.0],
    ]
}

/// The linear modes ([`longitudinal_matrix`], [`lateral_matrix`]), each
/// set's eigenvalues named as [`name_longitudinal`] and [`name_lateral`]
/// say. A set whose matrix is not finite (no mass, no speed, no inertia)
/// gives no modes.
fn modes(s: &Steady, d: &Derivatives) -> Vec<Mode> {
    let mut out = Vec::new();
    if let Some(e) = eigenvalues(&longitudinal_matrix(s, d)) {
        out.extend(name_longitudinal(&e));
    }
    if let Some(e) = eigenvalues(&lateral_matrix(s, d)) {
        out.extend(name_lateral(&e));
    }
    out
}

/// An eigenvalue, `(real, imaginary)`.
type Eigenvalue = (f64, f64);

/// The eigenvalues of a 4×4 matrix (rows), by `nalgebra`'s real Schur
/// decomposition (Decision 17), read off its quasi-triangular factor here:
/// a 2×2 block's roots are a complex pair where its discriminant is below
/// 0 and two reals otherwise (one that rounding left above 0 included),
/// and an imaginary part below [`REAL_SHARE`] of the root's size is 0.
/// `None` for a matrix with an entry that is not finite, a decomposition
/// that does not converge, or roots that are not finite.
fn eigenvalues(m: &[[f64; 4]; 4]) -> Option<Vec<Eigenvalue>> {
    if !m.iter().flatten().all(|x| x.is_finite()) {
        return None;
    }
    let matrix = nalgebra::Matrix4::from_fn(|i, j| m[i][j]);
    let (_, t) = nalgebra::Schur::try_new(matrix, f64::EPSILON, SCHUR_MAX_ITERATIONS)?.unpack();
    let mut e = Vec::with_capacity(4);
    let mut i = 0;
    while i < 4 {
        if i == 3 || t[(i + 1, i)] == 0.0 {
            e.push((t[(i, i)], 0.0));
            i += 1;
            continue;
        }
        let (a, b, c, dd) = (t[(i, i)], t[(i, i + 1)], t[(i + 1, i)], t[(i + 1, i + 1)]);
        let half_trace = (a + dd) * 0.5;
        let half_diff = (a - dd) * 0.5;
        let disc = b * c + half_diff * half_diff;
        if disc >= 0.0 {
            let root = disc.sqrt();
            e.push((half_trace + root, 0.0));
            e.push((half_trace - root, 0.0));
        } else {
            let im = (-disc).sqrt();
            e.push((half_trace, im));
            e.push((half_trace, -im));
        }
        i += 2;
    }
    for (re, im) in e.iter_mut() {
        if im.abs() < REAL_SHARE * re.hypot(*im) {
            *im = 0.0;
        }
    }
    e.iter()
        .all(|(re, im)| re.is_finite() && im.is_finite())
        .then_some(e)
}

/// The complex pairs (one of each, positive imaginary part) by magnitude,
/// greatest first, and the real eigenvalues the same.
fn split(e: &[Eigenvalue]) -> (Vec<Eigenvalue>, Vec<Eigenvalue>) {
    let by_size = |a: &Eigenvalue, b: &Eigenvalue| {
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

fn named(names: &[&'static str], values: &[Eigenvalue]) -> Vec<Mode> {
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
fn name_longitudinal(e: &[Eigenvalue]) -> Vec<Mode> {
    let (pairs, reals) = split(e);
    if pairs.len() == 2 {
        return named(&["short period", "phugoid"], &pairs);
    }
    let all: Vec<_> = pairs.into_iter().chain(reals).collect();
    named(&["longitudinal"; 4], &all)
}

/// One complex pair and two reals are the dutch roll, then the roll and
/// the spiral (the reals, the greater first); anything else is "lateral".
fn name_lateral(e: &[Eigenvalue]) -> Vec<Mode> {
    let (pairs, reals) = split(e);
    let all: Vec<_> = pairs.iter().copied().chain(reals.iter().copied()).collect();
    if pairs.len() == 1 && reals.len() == 2 {
        return named(&["dutch roll", "roll", "spiral"], &all);
    }
    named(&["lateral"; 4], &all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::{build, AeroPart, VesselShape, WingPlanform};
    use crate::frame::Pose;
    use crate::geometry::test_shapes::{cylinder, mirrored_x, plate};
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
        // A double root (the discriminant 0, or rounded above it) gives
        // two reals, never no roots.
        let double = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, -2.0, 0.0, 0.0],
            [0.0, 0.0, -3.0, 0.0],
            [0.0, 0.0, 0.0, -4.0],
        ];
        let e = sorted(eigenvalues(&double).expect("roots"));
        assert_eq!(e.len(), 4);
        for (g, w) in e.iter().zip([-4.0, -3.0, -1.0, -1.0]) {
            assert!((g.0 - w).abs() < 1e-6 && g.1.abs() < 1e-6, "{e:?}");
        }
        // One pair and two reals are the lateral modes, the reals by size.
        let names: Vec<&str> = name_lateral(&eigenvalues(&rotation).unwrap())
            .iter()
            .map(|m| m.name)
            .collect();
        assert_eq!(names, ["dutch roll", "roll", "spiral"]);
    }

    /// The tail-finned cylinder's modes are damped, but for the spiral.
    /// Trimmed in level flight its fins lift, and a yaw rate rolls it
    /// (`C_lr` > 0) while sideslip does not (`C_lβ` = 0 by symmetry), so
    /// the textbook's spiral criterion `L_β N_r > L_r N_β` fails: the
    /// spiral diverges, slowly. The brief's "every mode's real part < 0"
    /// is adapted to that (plan rules): every other mode is damped and the
    /// spiral is slower than a tenth of the roll mode.
    #[test]
    fn a_finned_rocket_s_modes_are_damped_but_a_slow_spiral() {
        let a = analyse(&rocket(-2.5), &[stage(0.0, 0.0)], &condition(0.5, 5.0));
        assert!(a.trimmed);
        let names: Vec<&str> = a.modes.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            ["short period", "phugoid", "dutch roll", "roll", "spiral"],
            "{:?}",
            a.modes
        );
        let roll = a.modes[3].real;
        for m in &a.modes {
            if m.name == "spiral" {
                assert!(m.real.abs() < 0.1 * roll.abs(), "{m:?}");
            } else {
                assert!(m.real < 0.0, "{:?}", a.modes);
            }
        }
    }

    /// A rotation of `deg` about the unit `axis`.
    fn turn(axis: V3, deg: f64, position: V3) -> Pose {
        let (s, c) = (deg.to_radians() / 2.0).sin_cos();
        Pose {
            position,
            rotation: [axis[0] * s, axis[1] * s, axis[2] * s, c],
        }
    }

    /// A panel part: a plate under its planform, turned so its normal is
    /// the vessel's up (−Z): half a turn about Y; `mirrored` for the one
    /// whose span then runs along −X.
    fn panel(id: u32, span: f64, chord: f64, mirrored: bool, at: V3) -> AeroPart {
        let shape = plate(span, chord, 0.05);
        AeroPart {
            id,
            parent: 1,
            pose: turn([0.0, 1.0, 0.0], 180.0, at),
            shape: Some(Arc::new(if mirrored { mirrored_x(&shape) } else { shape })),
            wing: Some(WingPlanform {
                span_m: span,
                root_chord_m: chord,
                tip_chord_m: chord,
                mirrored,
                ..fin()
            }),
            canopy: None,
        }
    }

    /// A glider along +Y: a fuselage 6 m long, wings of 5 m a side at
    /// +0.5 m, a tailplane of 1.2 m a side and a fin of `fin_span` at
    /// −2.6 m.
    fn glider(fin_span: f64) -> Model {
        let mut fin_part = panel(7, fin_span, 0.6, false, [0.0, -2.6, -0.3]);
        // Span up (−Z), normal along −X: a quarter turn about Y.
        fin_part.pose = turn([0.0, 1.0, 0.0], -90.0, [0.0, -2.6, -0.3]);
        build(&VesselShape {
            parts: vec![
                AeroPart {
                    id: 1,
                    parent: 0,
                    pose: Pose::IDENTITY,
                    shape: Some(Arc::new(cylinder(0.3, 6.0, 24))),
                    wing: None,
                    canopy: None,
                },
                panel(2, 5.0, 1.0, false, [0.3, 0.5, 0.0]),
                panel(3, 5.0, 1.0, true, [-0.3, 0.5, 0.0]),
                panel(4, 1.2, 0.6, false, [0.3, -2.6, 0.0]),
                panel(5, 1.2, 0.6, true, [-0.3, -2.6, 0.0]),
                fin_part,
            ],
            controlled: false,
        })
    }

    /// The glider's 1,200 kg: 300 kg in each wing at 2.5 m, 300 kg at each
    /// end of the fuselage, the centre of mass 0.9 m ahead of its middle.
    fn glider_masses() -> StageMasses {
        let at = |m: f64, p: V3| MassPoint {
            part: 1,
            mass_kg: m,
            position: p,
        };
        let points = vec![
            at(300.0, [2.5, 0.9, 0.0]),
            at(300.0, [-2.5, 0.9, 0.0]),
            at(300.0, [0.0, 2.9, 0.0]),
            at(300.0, [0.0, -1.1, 0.0]),
        ];
        StageMasses {
            stage: 0,
            start: points.clone(),
            end: points,
        }
    }

    /// Lanchester's phugoid (`ω = √2·g/u₀`, Nelson §4.4) is what the
    /// linear longitudinal model gives a trimmed glider of little drag:
    /// within 15 %.
    #[test]
    fn a_trimmed_glider_has_lanchester_s_phugoid() {
        let c = condition(0.2, 0.0);
        let a = analyse(&glider(1.0), &[glider_masses()], &c);
        assert!(a.trimmed, "{a:?}");
        assert!(a.trim_alpha_deg > 0.0 && a.trim_alpha_deg < 15.0);
        let phugoid = a
            .modes
            .iter()
            .find(|m| m.name == "phugoid")
            .unwrap_or_else(|| panic!("{:?}", a.modes));
        let omega = phugoid.real.hypot(phugoid.imag);
        let lanchester = 2f64.sqrt() * c.gravity_m_s2 / (c.mach * AIR.speed_of_sound_m_s);
        assert!(
            (omega / lanchester - 1.0).abs() < 0.15,
            "{omega} {lanchester}: {:?}",
            a.modes
        );
    }

    /// The spiral root rises with the rolling moment due to yaw rate (the
    /// criterion `L_β N_r > L_r N_β`), all else held: the cross
    /// derivatives are in the lateral matrix.
    #[test]
    fn the_spiral_root_rises_with_roll_due_to_yaw_rate() {
        let model = glider(1.0);
        let stages = [glider_masses()];
        let c = condition(0.2, 0.0);
        let a = analyse(&model, &stages, &c);
        let flight = Flight {
            model: &model,
            air: AIR,
            axes: axes(&model),
            com: centre_of_mass(&stages[0].start),
        };
        let at = Point {
            flight: &flight,
            mach: c.mach,
            sound: AIR.speed_of_sound_m_s,
            density: AIR.density_kg_m3,
            reference: a.reference,
        };
        let steady = at.steady(
            a.trim_alpha_deg.to_radians(),
            1200.0,
            c.gravity_m_s2,
            inertia(&model, &flight, &stages[0].start),
        );
        let spiral = |croll_r: f64| {
            let d = Derivatives {
                croll_r,
                ..a.derivatives
            };
            let modes = name_lateral(&eigenvalues(&lateral_matrix(&steady, &d)).unwrap());
            modes
                .iter()
                .find(|m| m.name == "spiral")
                .expect("a spiral")
                .real
        };
        let base = a.derivatives.croll_r;
        assert!(base > 0.0, "{:?}", a.derivatives);
        assert!(spiral(0.0) < spiral(base) && spiral(base) < spiral(2.0 * base));
        assert_eq!(
            spiral(base),
            a.modes.iter().find(|m| m.name == "spiral").unwrap().real
        );
    }

    /// Review ruling 1: each mass has its own inertia across the vessel's
    /// section, so a stack whose masses are all on its axis has lateral
    /// modes, and a craft of one mass has longitudinal ones.
    #[test]
    fn masses_on_the_axis_still_have_lateral_modes() {
        let model = rocket(-2.5);
        let on_axis = |ys: &[f64]| StageMasses {
            stage: 0,
            start: ys
                .iter()
                .map(|&y| MassPoint {
                    part: 1,
                    mass_kg: 400.0,
                    position: [0.0, y, 0.0],
                })
                .collect(),
            end: Vec::new(),
        };
        let stack = analyse(&model, &[on_axis(&[-2.0, 0.0, 2.0])], &condition(0.5, 5.0));
        let names: Vec<&str> = stack.modes.iter().map(|m| m.name).collect();
        assert!(
            names.contains(&"dutch roll") && names.contains(&"roll"),
            "{names:?}"
        );
        let one = analyse(&model, &[on_axis(&[0.0])], &condition(0.5, 5.0));
        assert!(
            one.modes.iter().any(|m| m.name == "short period"),
            "{:?}",
            one.modes
        );
    }

    /// Review ruling 4 (KSP's top is the root's −Z): a wing whose normal is
    /// the vessel's up, at a positive incidence, lifts at α 0.
    #[test]
    fn a_wing_at_positive_incidence_lifts_at_zero_alpha() {
        let mut part = panel(1, 3.0, 1.0, false, [0.0; 3]);
        part.parent = 0;
        part.shape = None;
        part.wing.as_mut().unwrap().incidence_deg = 3.0;
        let model = build(&VesselShape {
            parts: vec![part],
            controlled: false,
        });
        let a = analyse(&model, &[], &condition(0.3, 0.0));
        assert!(a.lift_n > 0.0, "{}", a.lift_n);
    }

    /// A cylinder 6 m long and 1.25 m across, alone.
    fn bare_cylinder() -> Model {
        build(&VesselShape {
            parts: vec![AeroPart {
                id: 1,
                parent: 0,
                pose: Pose::IDENTITY,
                shape: Some(Arc::new(cylinder(0.625, 6.0, 32))),
                wing: None,
                canopy: None,
            }],
            controlled: false,
        })
    }

    /// Near Mach 0 the Mach derivatives are taken where the evaluator
    /// makes a force: at Mach 0.03 they are finite and small beside the
    /// coefficients (a change of a whole Mach number changes each by less
    /// than itself), not a coefficient over the step to Mach 0. At 2°: at
    /// a greater α the crossflow's drag crisis (FAR's Reynolds curve, audit
    /// row 12) makes the lift's change with speed this slow a real one.
    #[test]
    fn mach_derivatives_near_mach_0_are_small() {
        let model = bare_cylinder();
        let c = condition(0.03, 2.0);
        let a = analyse(&model, &[], &c);
        let qs =
            0.5 * AIR.density_kg_m3 * (0.03 * AIR.speed_of_sound_m_s).powi(2) * a.reference.area_m2;
        let (cl, cd) = (a.lift_n / qs, a.drag_n / qs);
        let d = a.derivatives;
        assert!(cl > 0.0 && cd > 0.0, "{cl} {cd}");
        assert!(
            d.cl_mach.is_finite() && d.cl_mach.abs() < cl,
            "{} {cl}",
            d.cl_mach
        );
        assert!(
            d.cd_mach.is_finite() && d.cd_mach.abs() < cd,
            "{} {cd}",
            d.cd_mach
        );
        assert!(d.cm_mach.is_finite());
    }

    /// The trim finds an α the secant method steps past the bound from: a
    /// wingless cylinder, whose lift is small near 0° and grows, at the
    /// weight its lift carries at 20°.
    #[test]
    fn a_body_needing_twenty_degrees_trims() {
        let model = bare_cylinder();
        let c = condition(0.5, 0.0);
        let at20 = analyse(&model, &[], &condition(0.5, 20.0)).lift_n;
        let mass = at20 / c.gravity_m_s2;
        let stage = StageMasses {
            stage: 0,
            start: vec![MassPoint {
                part: 1,
                mass_kg: mass,
                position: [0.0; 3],
            }],
            end: Vec::new(),
        };
        let a = analyse(&model, &[stage], &c);
        assert!(a.trimmed, "{a:?}");
        assert!(
            (a.trim_alpha_deg - 20.0).abs() < 1e-3,
            "{}",
            a.trim_alpha_deg
        );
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
