//! The evaluator: each part's forces from its model and the flow
//! (AERO-2, AERO-6, AERO-7, AERO-9..AERO-12, AERO-16; study §4, §5), and a
//! rigid vessel's total.
//!
//! KSP runs a line-by-line C# port of [`evaluate_part`] every physics frame
//! (`plugins/Nova.Client/Aero/AeroEval.cs`, checked against
//! `tests/cases.txt`), so this file uses `std` and the evaluator's own
//! modules only (Decision 1) and keeps to plain arithmetic in a fixed order.
//!
//! Notes for the C# port:
//!
//! - NaN: Rust's `f64::max`/`min` return the other operand where one is NaN,
//!   .NET's `Math.Max`/`Min` return NaN. Wherever a NaN can reach a choice
//!   this file writes the comparison out (`if a > b { a } else { b }`);
//!   mirror the form written, not a library call.
//! - .NET Framework 4.8 has no `Math.Clamp`: `x.clamp(lo, hi)` is
//!   `x < lo ? lo : (x > hi ? hi : x)`, which keeps a NaN as Rust's does.
//! - Two interpolation forms, each to be kept: [`MachCurve::at`] computes
//!   `t = (x − x_i)/(x_{i+1} − x_i)` first and returns `y_i + (y_{i+1} −
//!   y_i)·t`; `table` returns `y_a + (y_b − y_a)·(x − x_a)/(x_b − x_a)`,
//!   dividing last.
//! - No fused multiply-add anywhere: write `a * b + c` as two operations
//!   in the order given (the JIT does not contract them).
//! - `f64::signum` is not used; `asin`, `atan`, `sqrt`, `powf` and `sin`/
//!   `cos` are `Math`'s.

use crate::curve::MachCurve;
use crate::flow::{reference_temperature_k, skin_friction, smoothstep, viscosity_pa_s};
use crate::frame::{add, cross, dot, norm, scale, sub, unit, V3};
use crate::model::{BodyCoeffs, Canopy, Model, PartModel, WingCoeffs};
use std::collections::BTreeMap;

/// The air a part flies through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Air {
    pub density_kg_m3: f64,
    pub speed_of_sound_m_s: f64,
    pub temperature_k: f64,
    pub adiabatic_index: f64,
}

/// A part's motion through the air, in its own axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartFlow {
    /// The part origin's velocity through the air.
    pub velocity: V3,
    pub angular_velocity: V3,
    /// The part's engine thrust fraction (AERO-7), 0 to 1.
    pub exhaust: f64,
    /// The canopy's drag share (Decision 14), 0 to 1.
    pub chute: f64,
    /// Fly on the part's `alone` coefficients (Decision 11).
    pub alone: bool,
}

/// A wing's stall, kept between evaluations (study §5.C.2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WingState {
    pub stall: f64,
}

/// A force (N) at a point, in the part's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AppliedForce {
    pub point: V3,
    pub force: V3,
}

/// Below this speed through the air (m/s) a force point makes no force
/// (Decision 5).
pub const MIN_SPEED_M_S: f64 = 0.1;
/// FAR's pitch and yaw damping factor (study §4.2, `FARAeroSection.cs` 432).
const PITCH_DAMPING: f64 = 0.1;
/// FAR's floor on `|v|²` in the roll damping, m²/s² (study §4.2).
const ROLL_DAMPING_MIN_SPEED2: f64 = 0.001;
/// The diamond's half-angle, FAR's 4.8 % section (study §5.B.4, audit
/// row 19).
pub const DIAMOND_HALF_ANGLE_RAD: f64 = 0.05;
/// The lowest Mach the supersonic lift is taken at (study §5.B.3).
const SUPERSONIC_LIFT_MIN_MACH: f64 = 1.2;
/// FAR's transonic blend of wing lift and aerodynamic centre, `s(M)` from
/// 0.8 to 1.4 (audit row 21).
const TRANSONIC_FROM: f64 = 0.8;
const TRANSONIC_TO: f64 = 1.4;
/// A wing's profile drag is this times its skin friction: two faces and
/// FAR's 1.1 for thickness (study §5.D.1; as `wing::PROFILE_SKIN_FACTOR`).
const PROFILE_SKIN_FACTOR: f64 = 2.2;
/// FAR's stall (study §5.C.2–§5.C.3, audit row 24): the stall grows by 10
/// per radian past the stall angle, recovers 25 per radian below it, takes
/// 0.769 of the lift off and adds 3 times the drag when full, and is 0
/// below 1e-5.
const STALL_RISE_PER_RAD: f64 = 10.0;
const STALL_RECOVERY_PER_RAD: f64 = 25.0;
const STALL_LIFT_LOSS: f64 = 0.769;
const STALL_DRAG_GAIN: f64 = 3.0;
const MIN_STALL: f64 = 1e-5;
/// The fastest an expansion turns the flow to: the end of FAR's
/// Prandtl–Meyer table (`FARAeroUtil.cs` 204–231).
const EXPANSION_MAX_MACH: f64 = 250.0;
/// The inverse Prandtl–Meyer function's fixed number of steps.
const INVERSE_PRANDTL_MEYER_STEPS: usize = 40;
/// Half the distance between the two forces of a couple, m.
const COUPLE_ARM_M: f64 = 1.0;

/// FAR's crossflow drag coefficient against the crossflow Mach number
/// (study §4.1 item 3, `FARAeroSection.cs` 612–621), linear between its
/// points, held outside them.
const CROSSFLOW_MACH: [(f64, f64); 10] = [
    (0.0, 1.2),
    (0.3, 1.2),
    (0.7, 1.5),
    (0.85, 1.41),
    (0.95, 2.1),
    (1.0, 2.0),
    (1.3, 1.6),
    (2.0, 1.4),
    (5.0, 1.25),
    (10.0, 1.2),
];
/// FAR's drag-crisis factor on it against the crossflow Reynolds number
/// (`FARAeroSection.cs` 623–631), linear between its points, held outside.
const CROSSFLOW_REYNOLDS: [(f64, f64); 8] = [
    (1e4, 1.0),
    (1e5, 121.0 / 120.0),
    (1.8e5, 121.0 / 120.0),
    (2.5e5, 2.0 / 3.0),
    (3e5, 0.25),
    (5e5, 5.0 / 24.0),
    (1e6, 1.0 / 3.0),
    (1e7, 7.0 / 12.0),
];

/// `x` held to [0, 1]; 0 for a value that is not a number.
fn share(x: f64) -> f64 {
    if x > 1.0 {
        1.0
    } else if x > 0.0 {
        x
    } else {
        0.0
    }
}

/// `y` at `x` on a table of points: linear between them, the end values
/// outside (and the first for an `x` that is not a number).
fn table(points: &[(f64, f64)], x: f64) -> f64 {
    let (x0, y0) = points[0];
    if x.is_nan() || x <= x0 {
        return y0;
    }
    for k in 1..points.len() {
        let (xa, ya) = points[k - 1];
        let (xb, yb) = points[k];
        if x <= xb {
            return ya + (yb - ya) * (x - xa) / (xb - xa);
        }
    }
    points[points.len() - 1].1
}

/// FAR's viscous crossflow drag coefficient (study §4.1 item 3,
/// `FARAeroSection.cs` 634–647): the Mach curve times the drag-crisis
/// factor, the factor faded out between crossflow Mach 0.4 and 0.5.
fn crossflow_drag(crossflow_mach: f64, crossflow_reynolds: f64) -> f64 {
    let mach = table(&CROSSFLOW_MACH, crossflow_mach);
    if crossflow_mach > 0.5 {
        return mach;
    }
    let fade = if crossflow_mach > 0.4 {
        1.0 - (crossflow_mach - 0.4) * 10.0
    } else {
        1.0
    };
    ((table(&CROSSFLOW_REYNOLDS, crossflow_reynolds) - 1.0) * fade + 1.0) * mach
}

/// FAR's flat-plate normal drag coefficient at 90° (study §5.C.3,
/// `FARWingAerodynamicModel.cs` 1855–1866): 2 below Mach 0.5,
/// `2 + 2(M − 0.5)²` to Mach 1, `3.39 − 0.609091·M` to 1.2, then
/// `0.4/(M² − 1) + 1.75`. FAR's two middle pieces do not meet at Mach 1
/// (2.5 against 2.78); here it is linear between the first's value at
/// 0.95 and the second's at 1.05 (audit row 22).
fn flat_plate_drag(mach: f64) -> f64 {
    let subsonic = |m: f64| 2.0 + 2.0 * (m - 0.5) * (m - 0.5);
    let supersonic = |m: f64| {
        if m > 1.2 {
            0.4 / (m * m - 1.0) + 1.75
        } else {
            3.39 - 0.609091 * m
        }
    };
    if mach < 0.5 {
        2.0
    } else if mach < 0.95 {
        subsonic(mach)
    } else if mach < 1.05 {
        let (low, high) = (subsonic(0.95), supersonic(1.05));
        low + (high - low) * (mach - 0.95) / 0.1
    } else {
        supersonic(mach)
    }
}

/// Is this air a gas a part can fly through: a density, speed of sound
/// and temperature above 0, a ratio of specific heats above 1, all finite.
fn is_air(air: &Air) -> bool {
    let positive = |x: f64| x > 0.0 && x.is_finite();
    positive(air.density_kg_m3)
        && positive(air.speed_of_sound_m_s)
        && positive(air.temperature_k)
        && air.adiabatic_index > 1.0
        && air.adiabatic_index.is_finite()
}

/// The flow at one force point.
struct Local {
    speed: f64,
    /// The point's direction of motion through the air.
    dir: V3,
    /// Dynamic pressure, Pa.
    q: f64,
    mach: f64,
    /// The Reynolds number per metre, on the viscosity at Eckert's
    /// reference temperature (audit row 2).
    reynolds_per_m: f64,
}

/// The flow at `point` (part axes): the part's velocity plus `ω × point`
/// (audit row 13); `None` slower than [`MIN_SPEED_M_S`] or not a number.
fn local(air: &Air, flow: &PartFlow, point: V3) -> Option<Local> {
    let velocity = add(flow.velocity, cross(flow.angular_velocity, point));
    let speed = norm(velocity);
    if !(speed >= MIN_SPEED_M_S && speed.is_finite()) {
        return None;
    }
    let mach = speed / air.speed_of_sound_m_s;
    let reference = reference_temperature_k(air.temperature_k, mach, air.adiabatic_index);
    Some(Local {
        speed,
        dir: scale(velocity, 1.0 / speed),
        q: 0.5 * air.density_kg_m3 * speed * speed,
        mach,
        reynolds_per_m: air.density_kg_m3 * speed / viscosity_pa_s(reference),
    })
}

/// `s = sin α` and the lateral unit `n̂ = −(v̂ − c·axis)/s`, the way the
/// normal force pushes; `n̂` is zero where `s < 1e-9`.
fn lateral(dir: V3, axis: V3, c: f64) -> (f64, V3) {
    let s2 = 1.0 - c * c;
    let s = if s2 > 0.0 { s2.sqrt() } else { 0.0 };
    if s < 1e-9 {
        return (s, [0.0; 3]);
    }
    (s, scale(sub(dir, scale(axis, c)), -1.0 / s))
}

/// FAR's flatness factor `f_N = (1 − k²)/F + k²·F`, `k = n̂·flat_normal`
/// (study §4.1 item 4).
fn normal_factor(body: &BodyCoeffs, n: V3) -> f64 {
    let k = dot(n, body.flat_normal);
    let k2 = k * k;
    (1.0 - k2) / body.flatness + k2 * body.flatness
}

/// Adds a force that is not zero.
fn push(out: &mut Vec<AppliedForce>, point: V3, force: V3) {
    if force != [0.0; 3] {
        out.push(AppliedForce { point, force });
    }
}

/// Adds a torque as a couple at `point`: forces `±f` at `point ± e·h`,
/// with `e` a unit vector across the torque (across the coordinate axis
/// least along it) and `f = (τ × e)/2h`, so that `2h·e × f = τ` and the
/// forces sum to nothing.
fn push_couple(out: &mut Vec<AppliedForce>, point: V3, torque: V3) {
    if torque == [0.0; 3] {
        return;
    }
    let t = [torque[0].abs(), torque[1].abs(), torque[2].abs()];
    let k = if t[0] <= t[1] && t[0] <= t[2] {
        0
    } else if t[1] <= t[2] {
        1
    } else {
        2
    };
    let mut across = [0.0; 3];
    across[k] = 1.0;
    let e = unit(cross(torque, across));
    let f = scale(cross(torque, e), 0.5 / COUPLE_ARM_M);
    push(out, add(point, scale(e, COUPLE_ARM_M)), f);
    push(out, sub(point, scale(e, COUPLE_ARM_M)), scale(f, -1.0));
}

/// The body's forces (study §4.1–§4.2, FAR's arithmetic; audit rows 1, 2,
/// 10–15). With `c = v̂·axis`:
///
/// - at the axial point: skin friction `X_f = −q·Cf·skin(M)·c|c|`, of
///   which `(1 − Kn*)` acts along the axis and `|Kn*·X_f|` against the
///   flow, `Kn* = M/(Re + M)`; axial pressure `−q·P(M)·c|c|` (P each way);
///   base drag `−q·base(M)·(1 − exhaust)·c²` with the flow from the nose;
///   and as a couple there the pitching moment `q·c·s·M_f(M)/f_N` about
///   `axis × n̂`, the pitch and yaw damping `−q·0.1·|4·c·s·M_f(M)|·ω_⊥` and
///   the roll damping `−q·Cf·skin(M)·roll_damping_m·ω_ax|ω_ax|/max(|v|², 0.001)`
///   about the axis;
/// - at each potential point: `q·A_pot·2s·c'·√(½ + ½c')·f_N` along `n̂`
///   with `c' = c` forward, `−c` backward, while it is positive (the
///   slender-body `sin 2α·cos(α/2)`);
/// - at the crossflow point: `q·crossflow·s²·Cdc(M·s, Re_c)·f_N` along
///   `n̂`, `Re_c = (Re/L)·crossflow_diameter·s/f_N`.
///
/// Each point's flow is its own (`v + ω × p`); `Re` is on `length`.
fn body_forces(
    body: &BodyCoeffs,
    air: &Air,
    flow: &PartFlow,
    length: f64,
    out: &mut Vec<AppliedForce>,
) {
    let axis = body.axis;
    if let Some(l) = local(air, flow, body.axial_point) {
        let m = l.mach;
        let c = dot(l.dir, axis);
        let reynolds = l.reynolds_per_m * length;
        let knudsen = m / (reynolds + m);
        let skin = skin_friction(reynolds, m) * body.skin_m2.at(m);
        let friction = -l.q * skin * c * c.abs();
        let pressure = if c > 0.0 {
            body.axial_forward_m2.at(m)
        } else {
            body.axial_backward_m2.at(m)
        };
        let mut axial = (1.0 - knudsen) * friction - l.q * pressure * c * c.abs();
        if c > 0.0 {
            axial -= l.q * body.base_m2.at(m) * (1.0 - share(flow.exhaust)) * c * c;
        }
        let force = sub(scale(axis, axial), scale(l.dir, (knudsen * friction).abs()));
        push(out, body.axial_point, force);

        let (s, n) = lateral(l.dir, axis, c);
        let moment = if c > 0.0 {
            body.moment_forward_m3.at(m)
        } else {
            body.moment_backward_m3.at(m)
        };
        let pitching = l.q * c * s * moment / normal_factor(body, n);
        let mut torque = scale(cross(axis, n), pitching);
        let w = flow.angular_velocity;
        let w_axial = dot(w, axis);
        let w_across = sub(w, scale(axis, w_axial));
        let damping = l.q * PITCH_DAMPING * (4.0 * c * s * moment).abs();
        torque = sub(torque, scale(w_across, damping));
        let speed2 = l.speed * l.speed;
        let speed2 = if speed2 > ROLL_DAMPING_MIN_SPEED2 {
            speed2
        } else {
            ROLL_DAMPING_MIN_SPEED2
        };
        let roll = l.q * skin * body.roll_damping_m * w_axial * w_axial.abs() / speed2;
        torque = sub(torque, scale(axis, roll));
        push_couple(out, body.axial_point, torque);
    }

    for (area, point, way) in [
        (body.potential_forward_m2, body.potential_forward_point, 1.0),
        (
            body.potential_backward_m2,
            body.potential_backward_point,
            -1.0,
        ),
    ] {
        let Some(l) = local(air, flow, point) else {
            continue;
        };
        let c = dot(l.dir, axis);
        let along = way * c;
        if along.is_nan() || along <= 0.0 {
            continue;
        }
        let (s, n) = lateral(l.dir, axis, c);
        let size =
            l.q * area * 2.0 * s * along * (0.5 + 0.5 * along).sqrt() * normal_factor(body, n);
        push(out, point, scale(n, size));
    }

    if let Some(l) = local(air, flow, body.crossflow_point) {
        let c = dot(l.dir, axis);
        let (s, n) = lateral(l.dir, axis, c);
        let f_n = normal_factor(body, n);
        let reynolds = l.reynolds_per_m * body.crossflow_diameter_m * s / f_n;
        let cd = crossflow_drag(l.mach * s, reynolds);
        push(
            out,
            body.crossflow_point,
            scale(n, l.q * body.crossflow_m2 * s * s * cd * f_n),
        );
    }
}

/// The stall after one evaluation at `|α|` = `a` with history (study
/// §5.C.2): past the stall angle it grows to `10·(a − α_s)` and never
/// falls; below it falls to `1 − 25·(α_s − a)` and never grows.
fn stall_with_history(a: f64, stall_angle: f64, before: f64) -> f64 {
    let s = if a > stall_angle {
        let rise = ((a - stall_angle) * STALL_RISE_PER_RAD).clamp(0.0, 1.0);
        if rise > before {
            rise
        } else {
            before
        }
    } else if a < stall_angle {
        let fall = 1.0 - ((stall_angle - a) * STALL_RECOVERY_PER_RAD).clamp(0.0, 1.0);
        if fall < before {
            fall
        } else {
            before
        }
    } else {
        before
    };
    let s = s.clamp(0.0, 1.0);
    if s < MIN_STALL {
        0.0
    } else {
        s
    }
}

/// The stall with no history (study §5.C.2, FAR's `SteadyStall` with no
/// upstream stall): the rise past the stall angle, none below it.
fn steady_stall(a: f64, stall_angle: f64) -> f64 {
    let s = if a > stall_angle {
        ((a - stall_angle) * STALL_RISE_PER_RAD).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if s < MIN_STALL {
        0.0
    } else {
        s
    }
}

/// A wing panel's force (study §5.B–§5.E; AERO-10, AERO-11, AERO-12), at
/// its aerodynamic centre: the subsonic and supersonic centres blended by
/// FAR's `s(M)` on the Mach of the part's origin. With the flow there,
/// `α = asin(−v̂·normal)`:
///
/// - lift coefficient: `CLα(M)·sin α·cos α` blended by `s(M)` into
///   `cos α·sgn α·(2/(γ·M_s²))·Δp/p(M_s, α)·K_LE(M)`, `M_s = max(M, 1.2)`
///   ([`diamond_pressure_difference`]); times the downwash and exposure
///   factors, and `(1 − 0.769·stall)`;
/// - drag coefficient: `(2.2·Cf(Re on the MAC) + wave(M) + k_i(M)·CL²)·
///   (1 + 3·stall)`, at least the flat plate's `Cd_max(M)·sin²α`; `CL`
///   here before the stall's loss, as FAR's;
/// - lift along the flow's normal on the panel's side, drag against the
///   flow, both times `q·area`.
///
/// The stall angle is the current Mach's (audit row 23); `steady` takes
/// the stall with no history.
fn wing_force(
    wing: &WingCoeffs,
    air: &Air,
    flow: &PartFlow,
    state: &mut WingState,
    steady: bool,
    out: &mut Vec<AppliedForce>,
) {
    let before = if state.stall.is_finite() {
        state.stall.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let origin_mach = norm(flow.velocity) / air.speed_of_sound_m_s;
    let centre = smoothstep(TRANSONIC_FROM, TRANSONIC_TO, origin_mach);
    let point = add(
        scale(wing.ac_subsonic, 1.0 - centre),
        scale(wing.ac_supersonic, centre),
    );
    let Some(l) = local(air, flow, point) else {
        // FAR resets the stall in still air (`FARWingAerodynamicModel.cs`
        // 1087–1097).
        state.stall = 0.0;
        return;
    };
    let m = l.mach;
    let gamma = air.adiabatic_index;
    let across = dot(l.dir, wing.normal);
    let alpha = (-across).clamp(-1.0, 1.0).asin();
    let a = alpha.abs();
    let stall_angle = wing.stall_angle_rad.at(m);
    let stall = if steady {
        steady_stall(a, stall_angle)
    } else {
        stall_with_history(a, stall_angle, before)
    };
    state.stall = stall;

    let (sin_a, cos_a) = (alpha.sin(), alpha.cos());
    let blend = smoothstep(TRANSONIC_FROM, TRANSONIC_TO, m);
    let subsonic = wing.lift_slope_per_rad.at(m) * sin_a * cos_a;
    let supersonic = if blend > 0.0 {
        let ms = if m > SUPERSONIC_LIFT_MIN_MACH {
            m
        } else {
            SUPERSONIC_LIFT_MIN_MACH
        };
        let sign = if alpha < 0.0 { -1.0 } else { 1.0 };
        cos_a
            * sign
            * (2.0 / (gamma * ms * ms))
            * diamond_pressure_difference(ms, alpha, gamma)
            * wing.k_le.at(m)
    } else {
        0.0
    };
    let clean =
        ((1.0 - blend) * subsonic + blend * supersonic) * wing.downwash_factor * wing.exposure;
    let lift = clean * (1.0 - STALL_LIFT_LOSS * stall);
    let profile = PROFILE_SKIN_FACTOR * skin_friction(l.reynolds_per_m * wing.mac_m, m);
    let drag = (profile + wing.wave_drag.at(m) + wing.induced_factor.at(m) * clean * clean)
        * (1.0 + STALL_DRAG_GAIN * stall);
    let floor = flat_plate_drag(m) * sin_a * sin_a;
    let drag = if floor > drag { floor } else { drag };

    let lift_dir = unit(sub(wing.normal, scale(l.dir, across)));
    let size = l.q * wing.area_m2;
    let force = sub(scale(lift_dir, lift * size), scale(l.dir, drag * size));
    push(out, point, force);
}

/// A canopy's drag (AERO-16, Decision 14): `−q·Cd·area·share·v̂` at its
/// point.
fn canopy_force(canopy: &Canopy, air: &Air, flow: &PartFlow, out: &mut Vec<AppliedForce>) {
    let Some(l) = local(air, flow, canopy.point) else {
        return;
    };
    let size = l.q * canopy.drag_coefficient * canopy.area_m2 * share(flow.chute);
    push(out, canopy.point, scale(l.dir, -size));
}

/// The forces on one part (N, part axes): its body (or its `alone` body),
/// its wing and its canopy, as [`body_forces`], [`wing_force`] and
/// [`canopy_force`] give them. A torque is a couple of two forces.
///
/// Air that is not air (density, speed of sound or temperature not above
/// 0, ratio of specific heats not above 1, or not a number: a vacuum among
/// them) gives no force and resets a wing's stall; so does a force point
/// slower than [`MIN_SPEED_M_S`] (Decision 5). A force that is not finite
/// (a model or flow that is not numbers) is left out: never a NaN.
/// `reynolds_length_m` is the length the body's Reynolds number is taken
/// on: for a part in its vessel, the model's [`Model::reference_length_m`];
/// for a part flown alone, its `alone.reference_length_m` (one source,
/// Decision 11). A length of 0 is no NaN (the friction tends to its
/// rarefied limit and acts against the flow).
pub fn evaluate_part(
    part: &PartModel,
    air: &Air,
    flow: &PartFlow,
    reynolds_length_m: f64,
    wing_state: &mut WingState,
    steady: bool,
) -> Vec<AppliedForce> {
    let mut out = Vec::new();
    if !is_air(air) {
        wing_state.stall = 0.0;
        return out;
    }
    let body = if flow.alone { &part.alone } else { &part.body };
    body_forces(body, air, flow, reynolds_length_m, &mut out);
    if let Some(wing) = &part.wing {
        wing_force(wing, air, flow, wing_state, steady, &mut out);
    }
    if let Some(canopy) = &part.canopy {
        canopy_force(canopy, air, flow, &mut out);
    }
    out.retain(|a| a.point.iter().chain(&a.force).all(|x| x.is_finite()));
    if !wing_state.stall.is_finite() {
        wing_state.stall = 0.0;
    }
    out
}

/// A rigid vessel's aerodynamic force and moment about `com`, in the
/// vessel's axes (the root's): `velocity` is the air-relative velocity of
/// `com`, so a point `p` moves at `velocity + ω × (p − com)`. Each part
/// flies at its pose ([`Model::poses`]) on its share of the body, with its
/// engine's `exhaust` and its canopy's share in `chutes` (by part id, 0
/// where not given), its wing's stall in `states` (by part id, kept), and
/// the body's Reynolds number on the model's reference length. `poses`
/// must hold one pose per part (as [`crate::build::build`] gives it); a
/// debug build asserts it, and a release build evaluates the parts that
/// have one.
#[allow(clippy::too_many_arguments)]
pub fn evaluate(
    model: &Model,
    air: &Air,
    velocity: V3,
    angular_velocity: V3,
    com: V3,
    exhaust: &BTreeMap<u32, f64>,
    chutes: &BTreeMap<u32, f64>,
    states: &mut BTreeMap<u32, WingState>,
    steady: bool,
) -> (V3, V3) {
    debug_assert_eq!(model.parts.len(), model.poses.len(), "one pose per part");
    let (mut force, mut moment) = ([0.0; 3], [0.0; 3]);
    let mut no_wing = WingState::default();
    for (part, pose) in model.parts.iter().zip(&model.poses) {
        let inv = pose.inverse();
        let origin = add(velocity, cross(angular_velocity, sub(pose.position, com)));
        let flow = PartFlow {
            velocity: inv.rotate(origin),
            angular_velocity: inv.rotate(angular_velocity),
            exhaust: exhaust.get(&part.id).copied().unwrap_or(0.0),
            chute: chutes.get(&part.id).copied().unwrap_or(0.0),
            alone: false,
        };
        let state = if part.wing.is_some() {
            states.entry(part.id).or_default()
        } else {
            &mut no_wing
        };
        let forces = evaluate_part(part, air, &flow, model.reference_length_m, state, steady);
        for a in forces {
            let (p, f) = (pose.apply(a.point), pose.rotate(a.force));
            force = add(force, f);
            moment = add(moment, cross(sub(p, com), f));
        }
    }
    (force, moment)
}

/// The ratio of stagnation to static pressure, `(1 + (γ−1)/2·M²)^(γ/(γ−1))`,
/// of `inner` to `outer`, taken as one power so that it stays finite for
/// any γ above 1.
fn stagnation_ratio(inner: f64, outer: f64, gamma: f64) -> f64 {
    let k = 0.5 * (gamma - 1.0);
    ((1.0 + k * inner * inner) / (1.0 + k * outer * outer)).powf(gamma / (gamma - 1.0))
}

/// The sine of the weak oblique shock's angle turning flow at `mach` by
/// `deflection`, from the closed-form cubic (NASA CR-187173, as FAR,
/// `FARAeroUtil.cs` 753–794); NaN where the shock detaches (the cubic's
/// discriminant above 0.001).
fn sin_weak_shock_angle(mach: f64, gamma: f64, deflection: f64) -> f64 {
    let m2 = mach * mach;
    let r = 1.0 / m2;
    let s = deflection.sin();
    let s2 = s * s;
    let b = -((m2 + 2.0) * r + gamma * s2);
    let c =
        ((gamma + 1.0) * (gamma + 1.0) * 0.25 + (gamma - 1.0) * r) * s2 + (2.0 * m2 + 1.0) * r * r;
    let d = (s2 - 1.0) * r * r;
    let q = c / 3.0 - b * b / 9.0;
    let rr = b * c / 6.0 - 0.5 * d - b * b * b / 27.0;
    let disc = q * q * q + rr * rr;
    if disc > 0.001 {
        return f64::NAN;
    }
    let root = if disc < 0.0 { (-disc).sqrt() } else { 0.0 };
    let mut phi = (root / rr).atan();
    if rr < 0.0 {
        phi += std::f64::consts::PI;
    }
    phi /= 3.0;
    let minus_q = if q < 0.0 { (-q).sqrt() } else { 0.0 };
    let chi = -b / 3.0 - minus_q * (phi.cos() - 3f64.sqrt() * phi.sin());
    if chi > 0.0 {
        chi.sqrt()
    } else if chi.is_nan() {
        f64::NAN
    } else {
        0.0
    }
}

/// The sine of the shock angle of greatest deflection at `mach`
/// (`FARAeroUtil.cs` 796–818).
fn sin_max_shock_angle(mach: f64, gamma: f64) -> f64 {
    let m2 = mach * mach;
    let h = (gamma + 1.0) * 0.5 * m2;
    let b = (2.0 - h) * m2;
    let a = gamma * m2 * m2;
    let c = -(h + 1.0);
    let t = b * b - 4.0 * a * c;
    let root = if t > 0.0 { t.sqrt() } else { 0.0 };
    ((-b + root) / (2.0 * a)).sqrt()
}

/// An oblique shock turning flow at `mach` by `angle`: the static pressure
/// ratio across it and the Mach behind it (FAR's `ShockWaveCalculation`,
/// `FARWingAerodynamicModel.cs` 1707–1734): the weak shock, or the shock
/// of greatest deflection where it detaches; the normal Mach at least 1.
fn shock(angle: f64, mach: f64, gamma: f64) -> (f64, f64) {
    let mut sin_beta = sin_weak_shock_angle(mach, gamma, angle);
    if !sin_beta.is_finite() {
        sin_beta = sin_max_shock_angle(mach, gamma);
    }
    let normal = sin_beta * mach;
    let normal = if normal > 1.0 { normal } else { 1.0 };
    let tangential = mach * (1.0 - sin_beta * sin_beta).clamp(0.0, 1.0).sqrt();
    let n2 = normal * normal;
    let normal_out = (((gamma - 1.0) * n2 + 2.0) / (2.0 * gamma * n2 - (gamma - 1.0))).sqrt();
    let pressure = (2.0 * gamma * n2 - (gamma - 1.0)) / (gamma + 1.0);
    (
        pressure,
        (normal_out * normal_out + tangential * tangential).sqrt(),
    )
}

/// The Prandtl–Meyer angle (rad) of `β = √(M² − 1)`.
fn prandtl_meyer(beta: f64, gamma: f64) -> f64 {
    let g = ((gamma + 1.0) / (gamma - 1.0)).sqrt();
    g * (beta / g).atan() - beta.atan()
}

/// The Mach whose Prandtl–Meyer angle is `nu` (rad), at most
/// [`EXPANSION_MAX_MACH`]: Newton's method on `β = √(M² − 1)` with a
/// bracket, a step that leaves it replaced by bisection, for a fixed
/// [`INVERSE_PRANDTL_MEYER_STEPS`] (FAR interpolates a table instead).
fn inverse_prandtl_meyer(nu: f64, gamma: f64) -> f64 {
    let g2 = (gamma + 1.0) / (gamma - 1.0);
    let top = (EXPANSION_MAX_MACH * EXPANSION_MAX_MACH - 1.0).sqrt();
    let most = prandtl_meyer(top, gamma);
    let target = if nu > most {
        most
    } else if nu > 0.0 {
        nu
    } else {
        0.0
    };
    let (mut lo, mut hi, mut x) = (0.0, top, 1.0);
    for _ in 0..INVERSE_PRANDTL_MEYER_STEPS {
        let f = prandtl_meyer(x, gamma) - target;
        if f > 0.0 {
            hi = x;
        } else {
            lo = x;
        }
        let slope = 1.0 / (1.0 + x * x / g2) - 1.0 / (1.0 + x * x);
        let next = x - f / slope;
        x = if next >= lo && next <= hi {
            next
        } else {
            0.5 * (lo + hi)
        };
    }
    (1.0 + x * x).sqrt()
}

/// A Prandtl–Meyer expansion turning flow at `mach` (at least 1) by
/// `angle`: the static pressure ratio across it and the Mach after it
/// (FAR's `PMExpansionCalculation`, `FARWingAerodynamicModel.cs`
/// 1737–1762).
fn expansion(angle: f64, mach: f64, gamma: f64) -> (f64, f64) {
    let mach = if mach > 1.0 { mach } else { 1.0 };
    let beta = (mach * mach - 1.0).sqrt();
    let out = inverse_prandtl_meyer(prandtl_meyer(beta, gamma) + angle, gamma);
    (stagnation_ratio(mach, out, gamma), out)
}

/// FAR's shock-expansion pressure difference across a symmetric diamond
/// aerofoil of half-angle [`DIAMOND_HALF_ANGLE_RAD`] at `mach` and angle of
/// attack `alpha_rad`, over the free stream's static pressure (study
/// §5.B.4, `FARWingAerodynamicModel.cs` 1672–1705): the upper face's front
/// turns the flow by `0.05 − |α|` (a shock, or an expansion where that is
/// negative), its back expands it by 0.1; the lower face's front shocks it
/// by `0.05 + |α|`, its back expands it by 0.1; the result is
/// `((p₃ + p₄) − (p₁ + p₂))/2`, 0 at α = 0 and the same either side.
pub fn diamond_pressure_difference(mach: f64, alpha_rad: f64, adiabatic_index: f64) -> f64 {
    let gamma = adiabatic_index;
    let h = DIAMOND_HALF_ANGLE_RAD;
    let a = alpha_rad.abs();
    let upper = h - a;
    let (p1, m1) = if upper >= 0.0 {
        shock(upper, mach, gamma)
    } else {
        expansion(-upper, mach, gamma)
    };
    let p2 = expansion(2.0 * h, m1, gamma).0 * p1;
    let (p3, m3) = shock(h + a, mach, gamma);
    let p4 = expansion(2.0 * h, m3, gamma).0 * p3;
    (p3 + p4 - (p1 + p2)) * 0.5
}

fn flat_curve(out: &mut Vec<f64>, c: &MachCurve) {
    out.extend_from_slice(&c.0);
}

fn flat_body(out: &mut Vec<f64>, b: &BodyCoeffs) {
    out.extend_from_slice(&b.axis);
    out.extend_from_slice(&b.flat_normal);
    out.push(b.flatness);
    out.push(b.reference_length_m);
    flat_curve(out, &b.skin_m2);
    flat_curve(out, &b.axial_forward_m2);
    flat_curve(out, &b.axial_backward_m2);
    flat_curve(out, &b.base_m2);
    out.extend_from_slice(&b.axial_point);
    out.push(b.potential_forward_m2);
    out.extend_from_slice(&b.potential_forward_point);
    out.push(b.potential_backward_m2);
    out.extend_from_slice(&b.potential_backward_point);
    out.push(b.crossflow_m2);
    out.extend_from_slice(&b.crossflow_point);
    out.push(b.crossflow_diameter_m);
    flat_curve(out, &b.moment_forward_m3);
    flat_curve(out, &b.moment_backward_m3);
    out.push(b.roll_damping_m);
}

/// Reads a flat form front to back.
struct Reader<'a> {
    flat: &'a [f64],
    at: usize,
}

impl Reader<'_> {
    /// The next number; `None` past the end or for a number that is not
    /// finite.
    fn one(&mut self) -> Option<f64> {
        let x = *self.flat.get(self.at)?;
        self.at += 1;
        x.is_finite().then_some(x)
    }

    fn v3(&mut self) -> Option<V3> {
        Some([self.one()?, self.one()?, self.one()?])
    }

    fn curve(&mut self) -> Option<MachCurve> {
        let mut c = [0.0; 25];
        for x in c.iter_mut() {
            *x = self.one()?;
        }
        Some(MachCurve(c))
    }

    /// 0 or 1, and nothing else.
    fn flag(&mut self) -> Option<bool> {
        let x = self.one()?;
        if x == 0.0 {
            Some(false)
        } else if x == 1.0 {
            Some(true)
        } else {
            None
        }
    }

    fn body(&mut self) -> Option<BodyCoeffs> {
        Some(BodyCoeffs {
            axis: self.v3()?,
            flat_normal: self.v3()?,
            flatness: self.one()?,
            reference_length_m: self.one()?,
            skin_m2: self.curve()?,
            axial_forward_m2: self.curve()?,
            axial_backward_m2: self.curve()?,
            base_m2: self.curve()?,
            axial_point: self.v3()?,
            potential_forward_m2: self.one()?,
            potential_forward_point: self.v3()?,
            potential_backward_m2: self.one()?,
            potential_backward_point: self.v3()?,
            crossflow_m2: self.one()?,
            crossflow_point: self.v3()?,
            crossflow_diameter_m: self.one()?,
            moment_forward_m3: self.curve()?,
            moment_backward_m3: self.curve()?,
            roll_damping_m: self.one()?,
        })
    }

    fn wing(&mut self) -> Option<WingCoeffs> {
        Some(WingCoeffs {
            normal: self.v3()?,
            chord: self.v3()?,
            span: self.v3()?,
            area_m2: self.one()?,
            mac_m: self.one()?,
            aspect_ratio: self.one()?,
            downwash_factor: self.one()?,
            exposure: self.one()?,
            lift_slope_per_rad: self.curve()?,
            stall_angle_rad: self.curve()?,
            wave_drag: self.curve()?,
            induced_factor: self.curve()?,
            k_le: self.curve()?,
            ac_subsonic: self.v3()?,
            ac_supersonic: self.v3()?,
        })
    }
}

impl PartModel {
    /// The part's model as numbers, the form the shared cases carry
    /// (Decision 15): the id; `body` then `alone` (axis, flat normal,
    /// flatness, reference length, the skin, axial forward and backward
    /// and base curves, the axial point, the potential forward area and
    /// point, backward area and point, the crossflow area and point, the
    /// crossflow diameter, the forward and backward moment curves, the roll
    /// damping arm); 0 or 1 then the wing (normal, chord, span, area, MAC,
    /// aspect ratio, downwash, exposure, the lift slope, stall angle, wave
    /// drag, induced factor and `K_LE` curves, the subsonic and supersonic
    /// centres); 0 or 1 then the canopy (area, drag coefficient, point);
    /// the exposed faces, the wetted area, 0 or 1 for shielded. Vectors
    /// are three numbers, curves 25.
    pub fn to_flat(&self) -> Vec<f64> {
        let mut out = Vec::new();
        out.push(f64::from(self.id));
        flat_body(&mut out, &self.body);
        flat_body(&mut out, &self.alone);
        match &self.wing {
            None => out.push(0.0),
            Some(w) => {
                out.push(1.0);
                out.extend_from_slice(&w.normal);
                out.extend_from_slice(&w.chord);
                out.extend_from_slice(&w.span);
                out.push(w.area_m2);
                out.push(w.mac_m);
                out.push(w.aspect_ratio);
                out.push(w.downwash_factor);
                out.push(w.exposure);
                flat_curve(&mut out, &w.lift_slope_per_rad);
                flat_curve(&mut out, &w.stall_angle_rad);
                flat_curve(&mut out, &w.wave_drag);
                flat_curve(&mut out, &w.induced_factor);
                flat_curve(&mut out, &w.k_le);
                out.extend_from_slice(&w.ac_subsonic);
                out.extend_from_slice(&w.ac_supersonic);
            }
        }
        match &self.canopy {
            None => out.push(0.0),
            Some(c) => {
                out.push(1.0);
                out.push(c.area_m2);
                out.push(c.drag_coefficient);
                out.extend_from_slice(&c.point);
            }
        }
        out.extend_from_slice(&self.exposed_faces_m2);
        out.push(self.wetted_m2);
        out.push(if self.shielded { 1.0 } else { 0.0 });
        out
    }

    /// The part [`PartModel::to_flat`] wrote; `None` for numbers of the
    /// wrong count, any number that is not finite (a model is built by
    /// the server and finite), an id that is not a whole number in `u32`'s
    /// range, or a flag that is not 0 or 1. The evaluator still guards at
    /// run time against coefficients that are not numbers.
    pub fn from_flat(flat: &[f64]) -> Option<PartModel> {
        let mut r = Reader { flat, at: 0 };
        let id = r.one()?;
        if !(id >= 0.0 && id <= f64::from(u32::MAX) && id.fract() == 0.0) {
            return None;
        }
        let body = r.body()?;
        let alone = r.body()?;
        let wing = if r.flag()? { Some(r.wing()?) } else { None };
        let canopy = if r.flag()? {
            Some(Canopy {
                area_m2: r.one()?,
                drag_coefficient: r.one()?,
                point: r.v3()?,
            })
        } else {
            None
        };
        let mut exposed_faces_m2 = [0.0; 6];
        for x in exposed_faces_m2.iter_mut() {
            *x = r.one()?;
        }
        let wetted_m2 = r.one()?;
        let shielded = r.flag()?;
        if r.at != flat.len() {
            return None;
        }
        Some(PartModel {
            id: id as u32,
            body,
            alone,
            wing,
            canopy,
            exposed_faces_m2,
            wetted_m2,
            shielded,
        })
    }
}

#[cfg(test)]
mod tests;
