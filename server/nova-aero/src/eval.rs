//! The evaluator: each part's forces from its model and the flow
//! (AERO-2, AERO-6, AERO-7, AERO-9..AERO-12, AERO-16; study §4, §5), and a
//! rigid vessel's total.
//!
//! KSP runs a line-by-line C# port of [`evaluate_part`] every physics frame
//! (`plugins/Nova.Client/Aero/AeroEval.cs`, checked against
//! `tests/cases.txt`), so this file uses `std` and the evaluator's own
//! modules only (Decision 1) and keeps to plain arithmetic in a fixed order.

use crate::curve::MachCurve;
use crate::flow::{reference_temperature_k, skin_friction, smoothstep, viscosity_pa_s};
use crate::model::{BodyCoeffs, Canopy, Model, PartModel, WingCoeffs};
use std::collections::BTreeMap;

type V3 = [f64; 3];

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

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The cross product, componentwise as Unity's `Vector3.Cross`.
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// `a` at unit length; zero for a vector of no length (or not a number).
fn unit(a: V3) -> V3 {
    let n = norm(a);
    if n > 0.0 {
        scale(a, 1.0 / n)
    } else {
        [0.0; 3]
    }
}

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
/// on (the model's, or the alone coefficients' own).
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
/// the body's Reynolds number on the model's reference length.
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
    fn one(&mut self) -> Option<f64> {
        let x = *self.flat.get(self.at)?;
        self.at += 1;
        Some(x)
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
    /// wrong count, an id that is not a whole number in `u32`'s range, or
    /// a flag that is not 0 or 1.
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
mod tests {
    use super::*;
    use crate::cases::{canopy_part, cases, cylinder, fin, still, velocity, wing_part, SEA_LEVEL};
    use crate::geometry::Pose;

    /// What is swept, about which angle, and the force at an angle.
    type Sweep<'a> = (&'a str, f64, &'a dyn Fn(f64) -> V3);

    fn total(forces: &[AppliedForce]) -> V3 {
        let mut f = [0.0; 3];
        for a in forces {
            f = add(f, a.force);
        }
        f
    }

    fn moment(forces: &[AppliedForce], about: V3) -> V3 {
        let mut m = [0.0; 3];
        for a in forces {
            m = add(m, cross(sub(a.point, about), a.force));
        }
        m
    }

    fn finite(forces: &[AppliedForce]) -> bool {
        forces
            .iter()
            .all(|a| a.point.iter().chain(&a.force).all(|x| x.is_finite()))
    }

    fn eval(part: &PartModel, air: &Air, flow: &PartFlow) -> Vec<AppliedForce> {
        let mut state = WingState::default();
        evaluate_part(part, air, flow, 10.0, &mut state, true)
    }

    /// A wing's lift coefficient: its force across the flow over `q·S`.
    fn lift_coefficient(part: &PartModel, air: &Air, v: V3) -> f64 {
        let f = total(&eval(part, air, &still(v)));
        let w = part.wing.as_ref().expect("a wing");
        let vhat = scale(v, 1.0 / norm(v));
        let lift = sub(f, scale(vhat, dot(f, vhat)));
        let q = 0.5 * air.density_kg_m3 * dot(v, v);
        // Positive along the panel's normal side of the flow.
        norm(lift) * dot(lift, w.normal).signum() / (q * w.area_m2)
    }

    /// AERO-10: lift is proportional to dynamic pressure at the same Mach
    /// and Reynolds numbers (a wing of 10 m² at 4°: twice the lift at
    /// 10 kPa as at 5 kPa).
    #[test]
    fn lift_is_proportional_to_dynamic_pressure() {
        let wing = wing_part(1, 4.0, 3.0, 2.0, 0.0);
        assert!((wing.wing.as_ref().unwrap().area_m2 - 10.0).abs() < 1e-12);
        let v = velocity(150.0, 4.0, 0.0);
        let speed2 = dot(v, v);
        let air_at = |q: f64, temperature_k: f64| Air {
            density_kg_m3: 2.0 * q / speed2,
            speed_of_sound_m_s: 300.0,
            temperature_k,
            adiabatic_index: 1.4,
        };
        // The same Reynolds number at twice the density: twice the
        // viscosity at the reference temperature.
        let mach = 150.0 / 300.0;
        let mu = |t: f64| viscosity_pa_s(reference_temperature_k(t, mach, 1.4));
        let want = 2.0 * mu(250.0);
        let (mut lo, mut hi) = (250.0, 5000.0);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if mu(mid) < want {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let (low, high) = (air_at(5e3, 250.0), air_at(1e4, lo));
        let re = |a: &Air| {
            a.density_kg_m3 * 150.0
                / viscosity_pa_s(reference_temperature_k(a.temperature_k, mach, 1.4))
        };
        assert!((re(&high) / re(&low) - 1.0).abs() < 1e-12);
        let lift = |air: &Air| {
            let f = total(&eval(&wing, air, &still(v)));
            let vhat = scale(v, 1.0 / norm(v));
            norm(sub(f, scale(vhat, dot(f, vhat))))
        };
        let (l1, l2) = (lift(&low), lift(&high));
        assert!(l1 > 0.0);
        assert!((l2 / l1 - 2.0).abs() < 1e-12, "{l1} {l2}");
    }

    /// Review Focus 2, Decision 5: still air, vacuum and air at absolute
    /// zero give exactly no force, never NaN, and a wing's stall is reset;
    /// flows and coefficients that are not numbers give no NaN.
    #[test]
    fn still_air_and_vacuum_give_zero_force_and_no_nan() {
        let parts = [cylinder(true), fin(), canopy_part()];
        let moving = PartFlow {
            chute: 1.0,
            angular_velocity: [0.1, 0.2, 0.3],
            ..still(velocity(200.0, 10.0, 5.0))
        };
        let airs = [
            Air {
                density_kg_m3: 0.0,
                ..SEA_LEVEL
            },
            Air {
                density_kg_m3: 0.0,
                temperature_k: 0.0,
                speed_of_sound_m_s: 0.0,
                ..SEA_LEVEL
            },
            Air {
                temperature_k: 0.0,
                ..SEA_LEVEL
            },
            Air {
                density_kg_m3: -1.0,
                ..SEA_LEVEL
            },
            Air {
                density_kg_m3: f64::NAN,
                ..SEA_LEVEL
            },
            Air {
                speed_of_sound_m_s: 0.0,
                ..SEA_LEVEL
            },
            Air {
                adiabatic_index: 1.0,
                ..SEA_LEVEL
            },
        ];
        for part in &parts {
            // A wing's stall is reset; any other part's state is not its.
            let reset = |state: &WingState| part.wing.is_none() || state.stall == 0.0;
            for air in &airs {
                let mut state = WingState { stall: 0.7 };
                let f = evaluate_part(part, air, &moving, 10.0, &mut state, false);
                assert!(f.is_empty(), "{air:?}: {f:?}");
                assert!(reset(&state));
            }
            // Still air, and a flow slower than 0.1 m/s.
            for v in [[0.0; 3], [0.05, 0.0, 0.0]] {
                let mut state = WingState { stall: 0.7 };
                let f = evaluate_part(part, &SEA_LEVEL, &still(v), 10.0, &mut state, false);
                assert!(f.is_empty(), "{v:?}: {f:?}");
                assert!(reset(&state));
            }
            // Flows that are not numbers.
            for (v, w) in [
                ([f64::NAN, 0.0, 100.0], [0.0; 3]),
                ([0.0, 100.0, 0.0], [f64::INFINITY, 0.0, 0.0]),
                ([f64::INFINITY, 0.0, 0.0], [0.0; 3]),
            ] {
                let flow = PartFlow {
                    angular_velocity: w,
                    ..still(v)
                };
                let mut state = WingState { stall: f64::NAN };
                let f = evaluate_part(part, &SEA_LEVEL, &flow, 10.0, &mut state, false);
                assert!(finite(&f), "{f:?}");
                assert!(state.stall.is_finite());
            }
        }
        // Coefficients that are not numbers: no NaN, the good terms kept.
        let mut bad = cylinder(true);
        bad.body.skin_m2.0[3] = f64::NAN;
        bad.body.crossflow_m2 = f64::INFINITY;
        bad.body.flatness = 0.0;
        let f = eval(&bad, &SEA_LEVEL, &still(velocity(150.0, 10.0, 0.0)));
        assert!(finite(&f) && !f.is_empty(), "{f:?}");
        let mut bad = fin();
        let w = bad.wing.as_mut().unwrap();
        w.lift_slope_per_rad.0[2] = f64::NAN;
        w.normal = [f64::NAN; 3];
        let mut state = WingState::default();
        let f = evaluate_part(
            &bad,
            &SEA_LEVEL,
            &still(velocity(150.0, 10.0, 0.0)),
            1.0,
            &mut state,
            false,
        );
        assert!(finite(&f), "{f:?}");
        assert!(state.stall.is_finite());
        // A reference length of 0 (a part with no body) is no NaN either.
        let f = evaluate_part(
            &cylinder(false),
            &SEA_LEVEL,
            &still(velocity(150.0, 10.0, 0.0)),
            0.0,
            &mut state,
            true,
        );
        assert!(finite(&f) && !f.is_empty());
    }

    /// Review Focus 3, Decision 0: forces are finite and continuous through
    /// α 0°, 90° and 180° and β ±90°: stepping 0.01° across each, no step
    /// changes the force by more than 1 % of its magnitude 1° away.
    #[test]
    fn forces_are_continuous_through_alpha_0_90_180() {
        let a = SEA_LEVEL.speed_of_sound_m_s;
        let turning = PartFlow {
            angular_velocity: [0.02, 0.1, -0.05],
            ..still([0.0; 3])
        };
        for part in [cylinder(true), crate::cases::flat_body(), fin()] {
            for mach in [0.3, 1.0, 2.5] {
                let force = |alpha: f64, beta: f64| {
                    let flow = PartFlow {
                        velocity: velocity(mach * a, alpha, beta),
                        ..turning
                    };
                    let f = eval(&part, &SEA_LEVEL, &flow);
                    assert!(finite(&f), "{alpha} {beta}: {f:?}");
                    total(&f)
                };
                let sweeps: [Sweep; 5] = [
                    ("alpha", 0.0, &|x| force(x, 0.0)),
                    ("alpha", 90.0, &|x| force(x, 0.0)),
                    ("alpha", 180.0, &|x| force(x, 0.0)),
                    ("beta", 90.0, &|x| force(0.0, x)),
                    ("beta", -90.0, &|x| force(0.0, x)),
                ];
                for (what, at, f) in sweeps {
                    let reference = norm(f(at - 1.0)).max(norm(f(at + 1.0)));
                    assert!(reference > 0.0);
                    let mut last = f(at - 0.2);
                    for k in -19..=20 {
                        let x = at + 0.01 * k as f64;
                        let now = f(x);
                        let jump = norm(sub(now, last));
                        assert!(
                            jump <= 0.01 * reference,
                            "part {} Mach {mach} {what} {x}: jump {jump} of {reference}",
                            part.id
                        );
                        last = now;
                    }
                }
            }
        }
    }

    /// Decision 0: force coefficients are continuous across Mach 1: Mach
    /// stepped by 0.001 from 0.95 to 1.05 (the speed of sound varied, so
    /// the dynamic pressure stays), each step changes the force by less
    /// than 1 %.
    #[test]
    fn coefficients_are_continuous_across_mach_1() {
        for part in [cylinder(true), fin(), canopy_part()] {
            for alpha in [5.0, 30.0] {
                let v = velocity(300.0, alpha, 2.0);
                let flow = PartFlow {
                    chute: 1.0,
                    ..still(v)
                };
                let force = |mach: f64| {
                    let air = Air {
                        speed_of_sound_m_s: 300.0 / mach,
                        ..SEA_LEVEL
                    };
                    total(&eval(&part, &air, &flow))
                };
                let mut last = force(0.95);
                for k in 1..=100 {
                    let m = 0.95 + 0.001 * k as f64;
                    let now = force(m);
                    let change = norm(sub(now, last)) / norm(last);
                    assert!(
                        change < 0.01,
                        "part {} α {alpha} Mach {m}: {change}",
                        part.id
                    );
                    last = now;
                }
            }
        }
    }

    /// AERO-10: a fin's supersonic lift falls beyond Mach 1.4 (its lift
    /// coefficient at 4° is lower at Mach 2 than at 1.4), and the
    /// diamond's pressure difference is 0 with no angle of attack.
    #[test]
    fn supersonic_wing_lift_falls_beyond_mach_1_4() {
        let fin = fin();
        let cl = |mach: f64| {
            let air = Air {
                speed_of_sound_m_s: 300.0,
                ..SEA_LEVEL
            };
            lift_coefficient(&fin, &air, velocity(mach * 300.0, 4.0, 0.0))
        };
        assert!(cl(1.4) > 0.0);
        assert!(cl(2.0) < cl(1.4), "{} {}", cl(2.0), cl(1.4));
        assert!(cl(4.0) < cl(2.0));
        for m in [1.2, 1.5, 2.0, 5.0, 30.0] {
            assert_eq!(diamond_pressure_difference(m, 0.0, 1.4), 0.0);
            assert!(diamond_pressure_difference(m, 0.05, 1.4) > 0.0);
        }
    }

    /// Study §5.B.4: the shock-expansion on the diamond is finite at every
    /// Mach from 1.2 to 30 and every angle of attack, for any gas, and the
    /// same either side of the chord.
    #[test]
    fn the_shock_expansion_never_gives_nan() {
        let mut machs = Vec::new();
        let mut m = 1.2;
        while m <= 30.0 {
            machs.push(m);
            m += if m < 3.0 { 0.05 } else { 0.5 };
        }
        for gamma in [1.1, 1.2, 1.3, 1.4, 1.67] {
            for &m in &machs {
                for d in -90..=90 {
                    let alpha = (d as f64).to_radians();
                    let p = diamond_pressure_difference(m, alpha, gamma);
                    assert!(p.is_finite(), "M {m} α {d} γ {gamma}: {p}");
                    assert_eq!(p, diamond_pressure_difference(m, -alpha, gamma));
                }
                // The upper face's turn changes from a shock to an
                // expansion at the diamond's half-angle.
                let at = diamond_pressure_difference(m, 0.05, gamma);
                let below = diamond_pressure_difference(m, 0.05 - 1e-9, gamma);
                let above = diamond_pressure_difference(m, 0.05 + 1e-9, gamma);
                let near = 1e-6 * at.abs().max(1.0);
                assert!(at.is_finite() && (below - at).abs() < near && (above - at).abs() < near);
            }
        }
    }

    /// AERO-11 (study §5.C.2): with history, the lift is continuous as a
    /// rising angle of attack passes the stall angle; falling again the
    /// wing stays stalled 1° below it and has recovered 2.4° below it.
    #[test]
    fn stall_is_continuous_on_entry_and_recovers_only_below_by_a_margin() {
        let fin = fin();
        let air = Air {
            speed_of_sound_m_s: 300.0,
            ..SEA_LEVEL
        };
        let mach = 0.3;
        let stall_deg = fin
            .wing
            .as_ref()
            .unwrap()
            .stall_angle_rad
            .at(mach)
            .to_degrees();
        let step = |state: &mut WingState, alpha: f64| -> f64 {
            let v = velocity(mach * 300.0, alpha, 0.0);
            let f = total(&evaluate_part(&fin, &air, &still(v), 1.0, state, false));
            let vhat = scale(v, 1.0 / norm(v));
            norm(sub(f, scale(vhat, dot(f, vhat))))
        };
        let mut state = WingState::default();
        let mut lifts = Vec::new();
        let mut alpha = stall_deg - 0.5;
        while alpha < stall_deg + 0.5 {
            lifts.push(step(&mut state, alpha));
            alpha += 0.001;
        }
        let max = lifts.iter().copied().fold(0.0, f64::max);
        for w in lifts.windows(2) {
            assert!((w[1] - w[0]).abs() <= 1e-3 * max, "{} {}", w[0], w[1]);
        }
        assert!(state.stall > 0.0);
        // Deep into the stall, then back down.
        let mut alpha = stall_deg + 0.5;
        while alpha < stall_deg + 8.0 {
            step(&mut state, alpha);
            alpha += 0.25;
        }
        assert_eq!(state.stall, 1.0);
        let mut alpha = stall_deg + 8.0;
        while alpha > stall_deg - 1.0 {
            step(&mut state, alpha);
            alpha -= 0.25;
        }
        step(&mut state, stall_deg - 1.0);
        assert!(state.stall > 0.4, "{}", state.stall);
        let stalled = step(&mut state, stall_deg - 2.4);
        assert_eq!(state.stall, 0.0);
        let clean = step(&mut WingState::default(), stall_deg - 2.4);
        assert_eq!(stalled, clean);
        // With no history (steady), below the stall angle is clean.
        let mut s = WingState { stall: 1.0 };
        let v = velocity(mach * 300.0, stall_deg - 1.0, 0.0);
        evaluate_part(&fin, &air, &still(v), 1.0, &mut s, true);
        assert_eq!(s.stall, 0.0);
    }

    /// A cylinder with four fins at 90° about its axis, as a model.
    fn finned() -> Model {
        let body = cylinder(false);
        let mut parts = vec![body];
        let mut poses = vec![Pose::IDENTITY];
        for k in 0..4 {
            let theta = k as f64 * std::f64::consts::FRAC_PI_2;
            let rotation = [0.0, (theta / 2.0).sin(), 0.0, (theta / 2.0).cos()];
            let r = Pose {
                position: [0.0; 3],
                rotation,
            };
            let mut f = fin();
            f.id = 10 + k;
            parts.push(f);
            poses.push(Pose {
                position: r.rotate([-0.6, -4.0, 0.0]),
                rotation,
            });
        }
        Model {
            reference_length_m: 10.0,
            axis: [0.0, 1.0, 0.0],
            parts,
            poses,
            area: Vec::new(),
            unshaped: Vec::new(),
        }
    }

    /// A rigid vessel's force and moment about `com`.
    fn vessel_forces(model: &Model, v: V3, w: V3, com: V3) -> (V3, V3) {
        let mut states = BTreeMap::new();
        evaluate(
            model,
            &SEA_LEVEL,
            v,
            w,
            com,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &mut states,
            true,
        )
    }

    /// A vessel symmetric about its pitch plane makes no side force and no
    /// rolling moment at zero sideslip, at any angle of attack.
    #[test]
    fn a_symmetric_vessel_makes_no_side_force_or_roll_at_zero_sideslip() {
        let model = finned();
        for mach in [0.3, 0.9, 1.5, 3.0] {
            for d in 0..=12 {
                let alpha = 5.0 * d as f64;
                let v = velocity(mach * SEA_LEVEL.speed_of_sound_m_s, alpha, 0.0);
                let (f, m) = vessel_forces(&model, v, [0.0; 3], [0.0, -1.0, 0.0]);
                let size = norm(f);
                assert!(size > 0.0);
                assert!(f[0].abs() < 1e-9 * size, "Mach {mach} α {alpha}: {f:?}");
                assert!(m[1].abs() < 1e-9 * size, "Mach {mach} α {alpha}: {m:?}");
            }
        }
    }

    /// AERO-7: a firing engine takes off its part's base drag and nothing
    /// else: the difference is the base term, `q·base(M)·cos²α`.
    #[test]
    fn a_firing_engine_halves_nothing_but_lowers_base_drag() {
        let part = cylinder(true);
        for mach in [0.5, 0.95, 2.0] {
            let v = [0.0, mach * SEA_LEVEL.speed_of_sound_m_s, 0.0];
            let with = |exhaust: f64| {
                total(&eval(
                    &part,
                    &SEA_LEVEL,
                    &PartFlow {
                        exhaust,
                        ..still(v)
                    },
                ))
            };
            let (cold, firing) = (with(0.0), with(1.0));
            assert!(norm(firing) < norm(cold));
            let q = 0.5 * SEA_LEVEL.density_kg_m3 * dot(v, v);
            let base = q * part.body.base_m2.at(mach);
            assert!(base > 0.0);
            assert!(((firing[1] - cold[1]) / base - 1.0).abs() < 1e-12);
            assert_eq!(firing[0], cold[0]);
            assert_eq!(firing[2], cold[2]);
            // Half the exhaust, half the base drag off.
            let half = with(0.5);
            assert!(((half[1] - cold[1]) / base - 0.5).abs() < 1e-12);
        }
    }

    /// AERO-16: a canopy's drag is `q·Cd·area·share` against the flow, at
    /// its point.
    #[test]
    fn canopy_drag_is_q_times_area_times_cd_times_share() {
        let part = canopy_part();
        let c = part.canopy.clone().unwrap();
        let v = [3.0, -60.0, 1.0];
        let w = [0.1, 0.0, -0.2];
        for share in [0.0, 0.25, 1.0] {
            let flow = PartFlow {
                chute: share,
                angular_velocity: w,
                ..still(v)
            };
            let f = eval(&part, &SEA_LEVEL, &flow);
            if share == 0.0 {
                assert!(f.is_empty());
                continue;
            }
            assert_eq!(f.len(), 1);
            assert_eq!(f[0].point, c.point);
            let local = add(v, cross(w, c.point));
            let speed = norm(local);
            let q = 0.5 * SEA_LEVEL.density_kg_m3 * speed * speed;
            let want = scale(local, -q * c.drag_coefficient * c.area_m2 * share / speed);
            for k in 0..3 {
                assert!(
                    (f[0].force[k] - want[k]).abs() <= 1e-12 * norm(want),
                    "{f:?} {want:?}"
                );
            }
        }
    }

    /// The wing's profile skin factor is the build's (study §5.D.1).
    #[test]
    fn the_profile_skin_factor_is_the_wing_s() {
        assert_eq!(PROFILE_SKIN_FACTOR, crate::wing::PROFILE_SKIN_FACTOR);
    }

    /// Decision 11: a part flown alone uses its `alone` coefficients.
    #[test]
    fn a_part_flown_alone_uses_its_alone_coefficients() {
        let part = cylinder(true);
        let mut as_alone = part.clone();
        as_alone.body = part.alone.clone();
        let flow = PartFlow {
            angular_velocity: [0.1, -0.2, 0.3],
            exhaust: 0.3,
            ..still(velocity(250.0, 12.0, -4.0))
        };
        let alone = eval(
            &part,
            &SEA_LEVEL,
            &PartFlow {
                alone: true,
                ..flow
            },
        );
        assert_eq!(alone, eval(&as_alone, &SEA_LEVEL, &flow));
        assert_ne!(alone, eval(&part, &SEA_LEVEL, &flow));
    }

    /// Audit rows 13, 14: rotation is damped, never driven: each body
    /// term's velocity is `v + ω × p`, and the pitch, yaw and roll damping
    /// oppose the rate.
    #[test]
    fn damping_opposes_rotation() {
        let part = cylinder(false);
        for w in [
            [0.0, 3.0, 0.0],
            [0.0, -3.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
        ] {
            for alpha in [0.5, 10.0] {
                let v = velocity(200.0, alpha, 0.0);
                let turning = eval(
                    &part,
                    &SEA_LEVEL,
                    &PartFlow {
                        angular_velocity: w,
                        ..still(v)
                    },
                );
                let at_rest = eval(&part, &SEA_LEVEL, &still(v));
                let damping = sub(moment(&turning, [0.0; 3]), moment(&at_rest, [0.0; 3]));
                assert!(dot(damping, w) < 0.0, "ω {w:?} α {alpha}: {damping:?}");
            }
        }
    }

    /// The rigid vessel's total is the sum of its parts', each evaluated in
    /// its own axes with the velocity of its own origin, turned back into
    /// the vessel's axes; the moment is about `com`.
    #[test]
    fn evaluate_is_the_sum_of_the_parts_in_the_vessel_frame() {
        let model = finned();
        let (v, w, com) = (
            velocity(220.0, 7.0, 3.0),
            [0.05, 0.3, -0.1],
            [0.1, -1.0, 0.0],
        );
        let (f, m) = vessel_forces(&model, v, w, com);
        let (mut want_f, mut want_m) = ([0.0; 3], [0.0; 3]);
        for (part, pose) in model.parts.iter().zip(&model.poses) {
            let inv = pose.inverse();
            let origin_v = add(v, cross(w, sub(pose.position, com)));
            let flow = PartFlow {
                angular_velocity: inv.rotate(w),
                ..still(inv.rotate(origin_v))
            };
            for a in eval(part, &SEA_LEVEL, &flow) {
                let (p, force) = (pose.apply(a.point), pose.rotate(a.force));
                want_f = add(want_f, force);
                want_m = add(want_m, cross(sub(p, com), force));
            }
        }
        for k in 0..3 {
            assert!((f[k] - want_f[k]).abs() < 1e-9 * norm(want_f));
            assert!((m[k] - want_m[k]).abs() < 1e-9 * norm(want_f));
        }
        // Turning the whole vessel turns its force.
        let quarter = Pose {
            position: [0.0; 3],
            rotation: [0.0, 0.0, (0.25f64).sin(), (0.25f64).cos()],
        };
        let mut turned = model.clone();
        for p in turned.poses.iter_mut() {
            *p = quarter.then(p);
        }
        let (g, _) = vessel_forces(
            &turned,
            quarter.rotate(v),
            quarter.rotate(w),
            quarter.apply(com),
        );
        let want = quarter.rotate(f);
        for k in 0..3 {
            assert!((g[k] - want[k]).abs() < 1e-9 * norm(f), "{g:?} {want:?}");
        }
    }

    /// Decision 15: every case's part goes to the flat form and back
    /// unchanged; a flat form of the wrong length or with a flag that is
    /// not 0 or 1 is refused.
    #[test]
    fn flat_round_trips() {
        for c in cases() {
            let flat = c.part.to_flat();
            assert_eq!(
                PartModel::from_flat(&flat).as_ref(),
                Some(&c.part),
                "{}",
                c.name
            );
            assert_eq!(PartModel::from_flat(&flat[..flat.len() - 1]), None);
            let mut longer = flat.clone();
            longer.push(0.0);
            assert_eq!(PartModel::from_flat(&longer), None);
            let mut bad = flat.clone();
            *bad.last_mut().unwrap() = 0.5;
            assert_eq!(PartModel::from_flat(&bad), None);
            let mut bad = flat.clone();
            bad[0] = -1.0;
            assert_eq!(PartModel::from_flat(&bad), None);
        }
        assert_eq!(PartModel::from_flat(&[]), None);
    }

    /// Decision 1: the evaluator's side (`eval`, `flow`, `curve`, `model`)
    /// names no crate but `std`, `core` and its own: no `use`, `extern`
    /// or path of another.
    #[test]
    fn the_evaluator_uses_only_std() {
        let sources = [
            ("eval.rs", include_str!("eval.rs")),
            ("flow.rs", include_str!("flow.rs")),
            ("curve.rs", include_str!("curve.rs")),
            ("model.rs", include_str!("model.rs")),
        ];
        for (file, text) in sources {
            let found = foreign(text);
            assert!(found.is_empty(), "{file}: {found:?}");
        }
        // The check itself finds a crate's path, `use` or `extern`.
        let crate_use = ["use nalgebra", "Schur;"].join("::");
        let crate_path = ["let x = parry3d_f64", "query", "details();"].join("::");
        let external = ["extern", "crate", "foo;"].join(" ");
        for bad in [crate_use, crate_path, external] {
            assert!(!foreign(&bad).is_empty(), "{bad}");
        }
        let fine = [
            "use std",
            "f64",
            "consts",
            "PI; let c = MachCurve",
            "zero();",
        ]
        .join("::");
        assert!(foreign(&fine).is_empty());
    }

    /// The lines of `text` (not comments) that name a crate other than
    /// `std`, `core` and this one: a path whose first segment is not one
    /// of these, the crate's modules, a primitive or a type (capitalised),
    /// or an `extern crate`.
    fn foreign(text: &str) -> Vec<String> {
        let allowed = [
            "std", "core", "crate", "super", "self", "clippy", "f64", "f32", "u8", "u16", "u32",
            "u64", "usize", "i8", "i16", "i32", "i64", "isize", "bool", "char", "str",
        ];
        let modules = [
            "body",
            "cases",
            "curve",
            "eval",
            "flow",
            "geometry",
            "model",
            "sections",
            "voxel",
            "wing",
            "test_shapes",
        ];
        let external = ["extern", "crate"].join(" ");
        let mut found = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue;
            }
            let code = code.split("//").next().unwrap_or("");
            if code.contains(&external) {
                found.push(format!("{}: {line}", n + 1));
            }
            let bytes = code.as_bytes();
            let mut i = 0;
            while i + 1 < bytes.len() {
                if bytes[i] == b':' && bytes[i + 1] == b':' {
                    // The segment before `::`, if it begins a path.
                    let end = i;
                    let mut start = end;
                    while start > 0
                        && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
                    {
                        start -= 1;
                    }
                    let rooted = start == 0 || bytes[start - 1] != b':';
                    let root = &code[start..end];
                    let capitalised = root.as_bytes().first().is_some_and(u8::is_ascii_uppercase);
                    if rooted
                        && !root.is_empty()
                        && !capitalised
                        && !allowed.contains(&root)
                        && !modules.contains(&root)
                    {
                        found.push(format!("{}: `{root}` in {line}", n + 1));
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
        }
        found
    }
}
