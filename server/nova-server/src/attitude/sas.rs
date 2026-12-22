//! Rigid-body prediction and SAS hold (specs/design/control.md CTL-9,
//! CTL-10).
//!
//! Frames: a vessel's rotation is its root part's, `[x, y, z, w]`, taking
//! the root's axes into the inertial frame (`quat_rotate(q, v)` is `q v q*`,
//! [`crate::world::quat_rotate`]); its angular velocity is inertial,
//! right-handed, so the rotation moves as `dq/dt = ½ (ω, 0) ⊗ q`. Inertia
//! ([`MassProps`]) and torques are in the root's axes; authority is per
//! control axis (the rows of [`super::actuators::control_axes`]), each way.
//!
//! The hold law, per control axis: a rate loop that asks for the angular
//! acceleration `K_v (ω_d - ω)`, whose wanted rate `ω_d` turns toward the
//! target at `k e` near it and no faster than the vessel can stop from in
//! half its braking authority (time to stop) far from it, plus a slow
//! integral of the error near the target for torques nobody predicts. The
//! accelerations are made torques through the whole inertia tensor, so the
//! same gains suit a 1 t probe and a 30 t lander: what differs between
//! them is only the inertia and the authority, which the law reads. The
//! rate loop's time constant is ten steps; it acts in the physics step it
//! is worked out for, with no latency (D23).
//!
//! The target is fixed in the vessel's reference frame (CTL-25,
//! [`super::frame`]), and every rate above is relative to that frame's: in
//! *surface* the rate wanted at the target is the body's own rotation, so a
//! vessel that turns with the ground asks for nothing, and one that hovers
//! follows it with no lag for the integral to make up.

use super::frame::Axes;
use super::mass::MassProps;
use super::Authority;
use crate::world::{quat_conj, quat_mul, quat_rotate, quat_unit};

/// A vessel's attitude and spin: the root part's rotation (its local axes in
/// the inertial frame, `[x, y, z, w]`) and angular velocity (rad/s,
/// inertial axes, right-handed), as [`crate::world::Kinematics`] has them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub rotation: [f64; 4],
    pub angular_velocity: [f64; 3],
}

type Mat = [[f64; 3]; 3];

/// The longest step `predict` integrates over, s.
const MAX_SUBSTEP: f64 = 0.005;
/// The most it lets the vessel turn in one step, rad.
const MAX_TURN: f64 = 1e-3;
/// A bound on the work one call does, whatever it is given.
const MAX_SUBSTEPS: f64 = 10_000.0;

/// The rate loop's time constant, in steps.
const RATE_STEPS: f64 = 10.0;
/// The share of braking authority the approach is planned on; the rest is
/// margin for latency and for the rate loop's lag.
const BRAKE_SHARE: f64 = 0.5;
/// How close to the target, rad, the integral gathers error; also, as the
/// rate the linear loop turns at from there, how still the vessel must be
/// for it to gather error farther off.
const INTEGRAL_BAND: f64 = 0.0175;

fn finite<const N: usize>(v: &[f64; N]) -> bool {
    v.iter().all(|c| c.is_finite())
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn mat_vec(m: &Mat, v: [f64; 3]) -> [f64; 3] {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The inverse of an inertia tensor, if it has one worth using.
fn inverse(m: &Mat) -> Option<Mat> {
    if !m.iter().all(finite) {
        return None;
    }
    let size = m.iter().flatten().fold(0.0f64, |a, c| a.max(c.abs()));
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if !(size > 0.0) || !(det.abs() > 1e-12 * size * size * size) {
        return None;
    }
    let c = |r: usize, s: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (s1, s2) = ((s + 1) % 3, (s + 2) % 3);
        m[r1][s1] * m[r2][s2] - m[r1][s2] * m[r2][s1]
    };
    // The inverse is the transposed cofactors over the determinant.
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (s, v) in row.iter_mut().enumerate() {
            *v = c(s, r) / det;
        }
    }
    Some(out)
}

/// The rotation by rotation vector `v` (its axis, by its length in rad).
fn exp(v: [f64; 3]) -> [f64; 4] {
    let angle = dot(v, v).sqrt();
    if angle < 1e-12 {
        return quat_unit([v[0] / 2.0, v[1] / 2.0, v[2] / 2.0, 1.0]);
    }
    let s = (angle / 2.0).sin() / angle;
    [v[0] * s, v[1] * s, v[2] * s, (angle / 2.0).cos()]
}

/// The rotation vector of the shortest turn from `from` to `to`, inertial.
fn turn(from: [f64; 4], to: [f64; 4]) -> [f64; 3] {
    let mut q = quat_unit(quat_mul(to, quat_conj(from)));
    if q[3] < 0.0 {
        q = q.map(|c| -c);
    }
    let s = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
    if s < 1e-12 {
        return [2.0 * q[0], 2.0 * q[1], 2.0 * q[2]];
    }
    let angle = 2.0 * s.atan2(q[3]);
    [q[0] / s * angle, q[1] / s * angle, q[2] / s * angle]
}

/// The inertial angular velocity of momentum `l` at rotation `q`.
fn omega(q: [f64; 4], l: [f64; 3], inv: &Mat) -> [f64; 3] {
    quat_rotate(q, mat_vec(inv, quat_rotate(quat_conj(q), l)))
}

/// The state after each `(duration s, torque N m in root axes)` in order:
/// rigid rotation, Euler's equations in the inertial frame (the inertia
/// tensor turned with the vessel). Not part of the server's own loop,
/// which acts in the step it works out (D23): the stepping a client's
/// response model and prediction are built from (design §5.4). Angular momentum is carried and changed
/// only by torque, so a free spin keeps it exactly; the rotation steps by
/// the midpoint rule. A vessel with no usable inertia keeps its spin and
/// ignores torque; a state that is not numbers comes back as it was, still.
///
/// `external` is every other torque the server computes on the vessel
/// (architecture §5.1, D27: the aerodynamic moment), in root axes, as a
/// function of the state and the centre of mass it is taken about
/// (`mass.com`): each step's torque is its answer's plus `external` of the
/// state at the step's start. A torque from it that is not numbers counts
/// as none; `&|_, _| [0.0; 3]` adds nothing.
pub fn predict(state: &State, mass: &MassProps, in_flight: &[(f64, [f64; 3])], external: &dyn Fn(&State, [f64; 3]) -> [f64; 3]) -> State {
    let start = quat_unit(state.rotation);
    let w0 = if finite(&state.angular_velocity) { state.angular_velocity } else { [0.0; 3] };
    let still = State { rotation: start, angular_velocity: w0 };
    let durations = in_flight.iter().filter(|(d, _)| d.is_finite() && *d > 0.0);
    let Some(inv) = inverse(&mass.inertia) else {
        let mut q = start;
        for (d, _) in durations {
            q = quat_unit(quat_mul(exp(scale(w0, *d)), q));
        }
        return State { rotation: q, angular_velocity: w0 };
    };
    let mut q = start;
    let mut l = quat_rotate(q, mat_vec(&mass.inertia, quat_rotate(quat_conj(q), w0)));
    for &(d, tau) in durations {
        let tau = if finite(&tau) { tau } else { [0.0; 3] };
        let w = omega(q, l, &inv);
        let ext = external(&State { rotation: q, angular_velocity: w }, mass.com);
        let tau = if finite(&ext) && ext != [0.0; 3] { add(tau, ext) } else { tau };
        let n = (d / MAX_SUBSTEP).max(dot(w, w).sqrt() * d / MAX_TURN).ceil().clamp(1.0, MAX_SUBSTEPS);
        let h = d / n;
        for _ in 0..n as usize {
            let w = omega(q, l, &inv);
            let q_half = quat_unit(quat_mul(exp(scale(w, h / 2.0)), q));
            let push = scale(quat_rotate(q_half, tau), h);
            let w_half = omega(q_half, add(l, scale(push, 0.5)), &inv);
            q = quat_unit(quat_mul(exp(scale(w_half, h)), q));
            l = add(l, push);
        }
    }
    let out = State { rotation: q, angular_velocity: omega(q, l, &inv) };
    if finite(&out.rotation) && finite(&out.angular_velocity) {
        out
    } else {
        still
    }
}

/// The torque SAS asks for to hold `target`, inertial and not turning
/// (CTL-9, CTL-10: the orbit frame), in root axes,
/// within `authority` each way on each control axis. `integral` is the
/// loop's memory, one per control axis, kept by the caller from one step to
/// the next; `dt` the step. Zero for a vessel with nothing to act with or
/// nothing to act on.
pub fn hold_torque(
    state: &State,
    target: [f64; 4],
    mass: &MassProps,
    authority: &Authority,
    axes: &[[f64; 3]; 3],
    integral: &mut [f64; 3],
    dt: f64,
) -> [f64; 3] {
    if !finite(&target) {
        return [0.0; 3];
    }
    control(state, Some(quat_unit(target)), [0.0; 3], [false; 3], [0.0; 3], mass, authority, axes, integral, dt)
}

/// The angle between two attitudes, rad.
pub fn angle_between(a: [f64; 4], b: [f64; 4]) -> f64 {
    let v = turn(quat_unit(a), quat_unit(b));
    dot(v, v).sqrt()
}

/// The turn from `state`'s attitude to `target`, a rotation vector in root
/// axes, rad: the error the hold law acts on.
pub fn error(state: &State, target: [f64; 4]) -> [f64; 3] {
    let q = quat_unit(state.rotation);
    quat_rotate(quat_conj(q), turn(q, quat_unit(target)))
}

/// Whether the player has let go of every rotation axis: `input` is pitch,
/// yaw, roll, then translation along +x (right), +y (ventral), +z (forward). An axis that is not a
/// number counts as let go.
pub fn released(input: &[f64; 6]) -> bool {
    input[..3].iter().all(|v| !(v.is_finite() && *v != 0.0))
}

/// SAS in hold with the player's input (CTL-9): while any rotation axis has
/// input there is no target, the axes with input are left alone and the
/// others steadied; once every rotation axis is let go the target is the
/// attitude `predicted` then, and held. `hold` and `integral` are the
/// vessel's ([`crate::world::Attitude`]); `frame` is the axes `hold` is
/// fixed in, now ([`super::frame::axes`]): the target turns with them, and
/// an axis steadied is brought to their rate, not to rest against the
/// stars.
///
/// `foreseen` is the torque the server works out the vessel will feel at
/// `predicted` besides its actuators' (the aerodynamic moment), root axes:
/// SAS takes it out as part of what it asks for, on the axes it acts on,
/// within the vessel's authority (CTL-10: a torque it does not foresee is
/// left to the loop as any other disturbance).
#[allow(clippy::too_many_arguments)]
pub fn sas_torque(
    hold: &mut Option<[f64; 4]>,
    integral: &mut [f64; 3],
    frame: &Axes,
    predicted: &State,
    input: &[f64; 6],
    mass: &MassProps,
    authority: &Authority,
    axes: &[[f64; 3]; 3],
    dt: f64,
    foreseen: [f64; 3],
) -> [f64; 3] {
    if released(input) {
        if hold.is_none() && finite(&predicted.rotation) {
            *hold = Some(frame.within(predicted.rotation));
        }
        match *hold {
            Some(target) => {
                if !finite(&target) {
                    return [0.0; 3];
                }
                control(predicted, Some(quat_unit(frame.out(target))), frame.angular_velocity, [false; 3], foreseen, mass, authority, axes, integral, dt)
            }
            None => [0.0; 3],
        }
    } else {
        *hold = None;
        *integral = [0.0; 3];
        let free = [0, 1, 2].map(|i| input[i].is_finite() && input[i] != 0.0);
        control(predicted, None, frame.angular_velocity, free, foreseen, mass, authority, axes, integral, dt)
    }
}

/// The linear loop's gains for steps of `dt`: of the rate (1/s), and of the
/// error to the rate wanted (1/s), critically damped.
fn gains(dt: f64) -> (f64, f64) {
    let k_v = 1.0 / (RATE_STEPS * dt);
    (k_v, k_v / 4.0)
}

/// What the hold has to spare ([`super::rest::Strength`]) when it asks for
/// `torque` (root axes).
pub fn strength(torque: [f64; 3], mass: &MassProps, authority: &Authority, axes: &[[f64; 3]; 3], dt: f64) -> super::rest::Strength {
    let (k_v, k) = gains(dt);
    let mut s = super::rest::Strength { asked: 0.0, reach: f64::INFINITY };
    for (i, a) in axes.iter().enumerate() {
        let (pos, neg) = (authority.torque_pos[i], authority.torque_neg[i]);
        let t = dot(*a, torque);
        let limit = if t > 0.0 { pos } else { neg };
        if t != 0.0 && limit > 0.0 {
            s.asked = s.asked.max(t.abs() / limit);
        }
        let i_c = dot(*a, mat_vec(&mass.inertia, *a));
        if pos.min(neg) > 0.0 && i_c > 0.0 {
            s.reach = s.reach.min(pos.min(neg) / (4.0 * i_c * k_v * k));
        }
    }
    s
}

/// Whether the rows of `axes` are orthonormal.
fn orthonormal(axes: &[[f64; 3]; 3]) -> bool {
    axes.iter().all(finite)
        && (0..3).all(|i| (0..3).all(|j| (dot(axes[i], axes[j]) - if i == j { 1.0 } else { 0.0 }).abs() < 1e-6))
}

/// The hold law. With a target, turn to it and hold it; without one, stop
/// turning; either against axes that turn at `spin` (rad/s, inertial axes),
/// which the target turns with. Axes marked `free` get no torque. `foreseen` (root axes) is
/// taken out on the other axes, within their authority; one that is not
/// numbers is none.
#[allow(clippy::too_many_arguments)]
fn control(
    state: &State,
    target: Option<[f64; 4]>,
    spin: [f64; 3],
    free: [bool; 3],
    foreseen: [f64; 3],
    mass: &MassProps,
    authority: &Authority,
    axes: &[[f64; 3]; 3],
    integral: &mut [f64; 3],
    dt: f64,
) -> [f64; 3] {
    for c in integral.iter_mut() {
        if !c.is_finite() {
            *c = 0.0;
        }
    }
    let inertia = &mass.inertia;
    if !(dt.is_finite() && dt > 0.0)
        || !finite(&state.rotation)
        || !finite(&state.angular_velocity)
        || !orthonormal(axes)
        || inverse(inertia).is_none()
    {
        return [0.0; 3];
    }
    let foreseen = if finite(&foreseen) { foreseen } else { [0.0; 3] };
    let limit = |v: f64| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let pos = authority.torque_pos.map(limit);
    let neg = authority.torque_neg.map(limit);

    let (k_v, k) = gains(dt);
    let k_i = k_v * k_v * k / 16.0; // a sixteenth of the integral gain that would make it oscillate

    let q = quat_unit(state.rotation);
    let w_root = quat_rotate(quat_conj(q), state.angular_velocity);
    let spin_root = if finite(&spin) { quat_rotate(quat_conj(q), spin) } else { [0.0; 3] };
    let e_root = target.map(|t| quat_rotate(quat_conj(q), turn(q, t)));

    // The angular acceleration wanted about each control axis.
    let mut accel = [0.0; 3];
    let mut i_c = [0.0; 3];
    for i in 0..3 {
        let a = axes[i];
        i_c[i] = dot(a, mat_vec(inertia, a));
        if free[i] || !(i_c[i] > 0.0) || (pos[i] == 0.0 && neg[i] == 0.0) {
            integral[i] = 0.0;
            continue;
        }
        // The rate against the frame.
        let w = dot(a, w_root) - dot(a, spin_root);
        let wanted = match e_root {
            Some(e) => {
                let e = dot(a, e);
                // Turning toward the target is braked by the other way's torque.
                let brake = if e > 0.0 { neg[i] } else { pos[i] } / i_c[i];
                let stop = (2.0 * BRAKE_SHARE * brake * e.abs()).sqrt();
                let wanted = e.signum() * (k * e.abs()).min(stop);
                // Near the target; or off it, held still there by a torque
                // the loop does not know, with authority to spare. Not while
                // turning to it, nor while braking at the limit.
                let asked = i_c[i] * k_v * (wanted - w) - dot(a, foreseen);
                let spare = asked < pos[i] && -asked < neg[i];
                if e.abs() < INTEGRAL_BAND || (w.abs() < k * INTEGRAL_BAND && spare) {
                    integral[i] += e * dt;
                }
                let most = pos[i] / (i_c[i] * k_i);
                let least = -neg[i] / (i_c[i] * k_i);
                integral[i] = integral[i].clamp(least, most);
                wanted
            }
            None => 0.0,
        };
        accel[i] = k_v * (wanted - w) + k_i * integral[i];
    }

    // Through the whole inertia tensor, with the spin's own coupling, then
    // each control axis held to its authority.
    let alpha = (0..3).fold([0.0; 3], |s, i| add(s, scale(axes[i], accel[i])));
    let tau = add(mat_vec(inertia, alpha), cross(w_root, mat_vec(inertia, w_root)));
    let tau = [tau[0] - foreseen[0], tau[1] - foreseen[1], tau[2] - foreseen[2]];
    let mut out = [0.0; 3];
    for i in 0..3 {
        if free[i] || !(i_c[i] > 0.0) {
            continue;
        }
        let t = dot(axes[i], tau).clamp(-neg[i], pos[i]);
        out = add(out, scale(axes[i], t));
    }
    if finite(&out) {
        out
    } else {
        [0.0; 3]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{quat_conj, quat_mul, quat_rotate, quat_unit};

    const DT: f64 = 0.02;

    fn axis_angle(axis: [f64; 3], angle: f64) -> [f64; 4] {
        let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let s = (angle / 2.0).sin() / n;
        [axis[0] * s, axis[1] * s, axis[2] * s, (angle / 2.0).cos()]
    }

    /// The rotation vector taking `from` to `to`, inertial axes.
    fn rotvec(from: [f64; 4], to: [f64; 4]) -> [f64; 3] {
        let mut q = quat_unit(quat_mul(to, quat_conj(from)));
        if q[3] < 0.0 {
            q = q.map(|c| -c);
        }
        let s = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
        if s < 1e-15 {
            return [2.0 * q[0], 2.0 * q[1], 2.0 * q[2]];
        }
        let angle = 2.0 * s.atan2(q[3]);
        [q[0] / s * angle, q[1] / s * angle, q[2] / s * angle]
    }

    fn norm(v: [f64; 3]) -> f64 {
        (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
    }

    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    fn mat_vec(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
        [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
    }

    /// Inertial angular momentum of `state`.
    fn momentum(state: &State, mass: &MassProps) -> [f64; 3] {
        let w_root = quat_rotate(quat_conj(state.rotation), state.angular_velocity);
        quat_rotate(state.rotation, mat_vec(&mass.inertia, w_root))
    }

    fn energy(state: &State, mass: &MassProps) -> f64 {
        let w_root = quat_rotate(quat_conj(state.rotation), state.angular_velocity);
        0.5 * dot(w_root, mat_vec(&mass.inertia, w_root))
    }

    /// A uniform box of `kg` with full edges `s`, axes along the root's.
    fn solid_box(kg: f64, s: [f64; 3]) -> MassProps {
        let d = [
            kg / 12.0 * (s[1] * s[1] + s[2] * s[2]),
            kg / 12.0 * (s[0] * s[0] + s[2] * s[2]),
            kg / 12.0 * (s[0] * s[0] + s[1] * s[1]),
        ];
        MassProps { mass: kg, com: [0.0; 3], inertia: [[d[0], 0.0, 0.0], [0.0, d[1], 0.0], [0.0, 0.0, d[2]]] }
    }

    fn symmetric(torque_nm: f64) -> Authority {
        Authority { torque_pos: [torque_nm; 3], torque_neg: [torque_nm; 3], ..Default::default() }
    }

    /// A 1 t probe, a 1.25 m box, turned by an OKTO's wheel
    /// (data/Parts/Stock/probeCoreOcto.v2.toml: 300 N m each axis).
    fn probe() -> (MassProps, Authority) {
        (solid_box(1000.0, [1.25, 1.25, 1.25]), symmetric(300.0))
    }

    /// A 30 t lander, 2.5 m wide and 6 m along its stack, turned by a Mk2
    /// lander can's wheel (data/Parts/Stock/mk2LanderCabin.v2.toml: 15 kN m).
    fn lander() -> (MassProps, Authority) {
        (solid_box(30000.0, [2.5, 2.5, 6.0]), symmetric(15000.0))
    }

    const IDENTITY_AXES: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    const IDENTITY: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

    /// The closed loop: `predict` as the plant, each answer applied `delay`
    /// steps after the state it was worked out from. Returns the state at
    /// every step, the first being `start`.
    fn hold_loop(
        start: State,
        target: [f64; 4],
        (mass, authority): (MassProps, Authority),
        axes: &[[f64; 3]; 3],
        delay: usize,
        seconds: f64,
    ) -> Vec<State> {
        let mut state = start;
        let mut integral = [0.0; 3];
        let mut queue: std::collections::VecDeque<[f64; 3]> = std::iter::repeat([0.0; 3]).take(delay).collect();
        let mut out = vec![state];
        for _ in 0..(seconds / DT).round() as usize {
            let torque = hold_torque(&state, target, &mass, &authority, axes, &mut integral, DT);
            assert!(torque.iter().all(|t| t.is_finite()), "torque {torque:?}");
            queue.push_back(torque);
            let applied = queue.pop_front().unwrap();
            state = predict(&state, &mass, &[(DT, applied)], &|_, _| [0.0; 3]);
            out.push(state);
        }
        out
    }

    fn deg(rad: f64) -> f64 {
        rad.to_degrees()
    }

    #[test]
    fn predict_free_rotation_conserves_momentum() {
        let mass = MassProps { mass: 1000.0, com: [0.0; 3], inertia: [[100.0, 0.0, 0.0], [0.0, 200.0, 0.0], [0.0, 0.0, 300.0]] };
        // Spin about the root's principal y, the root turned off the inertial
        // axes: the spin is a steady turn.
        let r0 = axis_angle([1.0, 2.0, 3.0], 0.7);
        let axis = quat_rotate(r0, [0.0, 1.0, 0.0]);
        let w = axis.map(|c| c * 0.5);
        let mut s = State { rotation: r0, angular_velocity: w };
        for _ in 0..100 {
            s = predict(&s, &mass, &[(DT, [0.0; 3])], &|_, _| [0.0; 3]);
        }
        for k in 0..3 {
            assert!((s.angular_velocity[k] - w[k]).abs() < 1e-9, "{:?} vs {w:?}", s.angular_velocity);
        }
        let expected = quat_mul(axis_angle(axis, 0.5 * 100.0 * DT), r0);
        assert!(norm(rotvec(expected, s.rotation)) < 1e-9);

        // A spin about no principal axis tumbles, its momentum and energy
        // kept.
        let start = State { rotation: r0, angular_velocity: [0.3, 0.5, -0.2] };
        let (l0, e0) = (momentum(&start, &mass), energy(&start, &mass));
        let mut s = start;
        for _ in 0..100 {
            s = predict(&s, &mass, &[(DT, [0.0; 3])], &|_, _| [0.0; 3]);
        }
        let (l1, e1) = (momentum(&s, &mass), energy(&s, &mass));
        assert!((norm(l1) - norm(l0)).abs() < 1e-9 * norm(l0), "|L| {} -> {}", norm(l0), norm(l1));
        for k in 0..3 {
            assert!((l1[k] - l0[k]).abs() < 1e-9 * norm(l0), "L {l0:?} -> {l1:?}");
        }
        assert!((e1 - e0).abs() < 1e-6 * e0, "E {e0} -> {e1}");
        assert!(norm(rotvec(r0, s.rotation)) > 0.1, "it turned");
    }

    #[test]
    fn predict_applies_torque() {
        let mass = MassProps { mass: 1000.0, com: [0.0; 3], inertia: [[100.0, 0.0, 0.0], [0.0, 200.0, 0.0], [0.0, 0.0, 300.0]] };
        // The root turned 90 degrees about inertial x: its y is inertial z.
        let r0 = axis_angle([1.0, 0.0, 0.0], std::f64::consts::FRAC_PI_2);
        let start = State { rotation: r0, angular_velocity: [0.0; 3] };
        let tau = 50.0;
        let steps: Vec<(f64, [f64; 3])> = (0..50).map(|_| (DT, [0.0, tau, 0.0])).collect();
        let s = predict(&start, &mass, &steps, &|_, _| [0.0; 3]);
        let t = 50.0 * DT;
        let w = tau * t / 200.0;
        let expected = quat_rotate(r0, [0.0, w, 0.0]);
        for k in 0..3 {
            assert!((s.angular_velocity[k] - expected[k]).abs() < 1e-9, "{:?} vs {expected:?}", s.angular_velocity);
        }
        // Turned by half of w t about that axis.
        let turned = norm(rotvec(r0, s.rotation));
        assert!((turned - 0.5 * w * t).abs() < 1e-9, "{turned} vs {}", 0.5 * w * t);
    }

    /// Architecture §5.1, CTL-10: the prediction steps every torque the
    /// server computes. A constant external torque is the same as that
    /// torque added to every answer in flight; one that is zero, or not
    /// numbers, adds nothing; one that depends on the state is taken at
    /// each step's start, as stepping the steps one by one takes it.
    #[test]
    fn predict_steps_an_external_torque() {
        let mass = MassProps { mass: 1000.0, com: [0.0; 3], inertia: [[100.0, 5.0, 0.0], [5.0, 200.0, 0.0], [0.0, 0.0, 300.0]] };
        let start = State { rotation: axis_angle([1.0, 2.0, 3.0], 0.7), angular_velocity: [0.3, -0.1, 0.2] };
        let steps: Vec<(f64, [f64; 3])> = (0..5).map(|i| (DT, [10.0 * i as f64, -20.0, 5.0 * i as f64])).collect();
        let push = [3.0, -7.0, 11.0];
        let added: Vec<(f64, [f64; 3])> = steps.iter().map(|(d, t)| (*d, add(*t, push))).collect();
        assert_eq!(predict(&start, &mass, &steps, &|_, _| push), predict(&start, &mass, &added, &|_, _| [0.0; 3]));
        assert_ne!(predict(&start, &mass, &steps, &|_, _| push), predict(&start, &mass, &steps, &|_, _| [0.0; 3]));

        let none = predict(&start, &mass, &steps, &|_, _| [0.0; 3]);
        assert_eq!(predict(&start, &mass, &steps, &|_, _| [f64::NAN, 0.0, 0.0]), none);
        assert_eq!(predict(&start, &mass, &steps, &|_, _| [f64::INFINITY; 3]), none);

        // A torque turning the vessel back toward the identity, read from
        // the state each step starts from.
        let back = |s: &State, _: [f64; 3]| scale(quat_rotate(quat_conj(s.rotation), rotvec(s.rotation, IDENTITY)), 400.0);
        let whole = predict(&start, &mass, &steps, &back);
        let mut stepped = start;
        for &(d, t) in &steps {
            stepped = predict(&stepped, &mass, &[(d, add(t, back(&stepped, mass.com)))], &|_, _| [0.0; 3]);
        }
        assert!(norm(rotvec(stepped.rotation, whole.rotation)) < 1e-12, "{whole:?} vs {stepped:?}");
        for k in 0..3 {
            assert!((whole.angular_velocity[k] - stepped.angular_velocity[k]).abs() < 1e-12, "{whole:?} vs {stepped:?}");
        }
    }

    /// CTL-10: one step of latency. From 10 degrees off and 0.2 rad/s
    /// further away, on each control axis, a probe and a lander settle in
    /// 10 s without overshooting 2 degrees, and stay settled.
    fn settles(vessel: (MassProps, Authority), delay: usize) {
        for axis in 0..3 {
            let a = IDENTITY_AXES[axis];
            let start = State { rotation: axis_angle(a, 10f64.to_radians()), angular_velocity: a.map(|c| c * 0.2) };
            let run = hold_loop(start, IDENTITY, vessel, &IDENTITY_AXES, delay, 12.0);
            // Angle about the axis away from the target: overshoot is its
            // going negative.
            let angle: Vec<f64> = run.iter().map(|s| dot(rotvec(IDENTITY, s.rotation), a)).collect();
            let overshoot = deg(-angle.iter().cloned().fold(f64::INFINITY, f64::min)).max(0.0);
            assert!(overshoot < 2.0, "axis {axis}: overshoot {overshoot} degrees");
            let tail = &run[(10.0 / DT) as usize..];
            for s in tail {
                let err = deg(norm(rotvec(IDENTITY, s.rotation)));
                let rate = norm(s.angular_velocity);
                assert!(err < 0.1 && rate < 0.001, "axis {axis}: {err} degrees, {rate} rad/s after 10 s");
            }
            let last: Vec<f64> = run[run.len() - (2.0 / DT) as usize..].iter().map(|s| deg(norm(rotvec(IDENTITY, s.rotation)))).collect();
            let p2p = last.iter().cloned().fold(f64::MIN, f64::max) - last.iter().cloned().fold(f64::MAX, f64::min);
            assert!(p2p < 0.05, "axis {axis}: peak to peak {p2p} degrees in the last 2 s");
        }
    }

    #[test]
    fn hold_settles_one_frame() {
        settles(probe(), 1);
        settles(lander(), 1);
    }

    /// CTL-10: as much as four steps of latency, still stable. A disturbance
    /// on every axis at once, control axes not the root's.
    #[test]
    fn hold_stable_four_frames() {
        let axes = {
            let q = axis_angle([1.0, 1.0, 0.0], 0.9);
            IDENTITY_AXES.map(|a| quat_rotate(q, a))
        };
        for vessel in [probe(), lander()] {
            for delay in [1, 4] {
                let start = State { rotation: axis_angle([1.0, -2.0, 0.5], 10f64.to_radians()), angular_velocity: [0.1, 0.15, -0.08] };
                let run = hold_loop(start, IDENTITY, vessel, &axes, delay, 30.0);
                let end = run.last().unwrap();
                let err = deg(norm(rotvec(IDENTITY, end.rotation)));
                assert!(err < 0.5, "delay {delay}: {err} degrees at 30 s");
                assert!(norm(end.angular_velocity) < 0.001, "delay {delay}: {:?} at 30 s", end.angular_velocity);
            }
        }
    }

    /// CTL-10: the axis-by-axis settling of `hold_settles_one_frame` holds
    /// at four steps of latency too, short of its time bound.
    #[test]
    fn hold_stable_four_frames_each_axis() {
        for vessel in [probe(), lander()] {
            for axis in 0..3 {
                let a = IDENTITY_AXES[axis];
                let start = State { rotation: axis_angle(a, 10f64.to_radians()), angular_velocity: a.map(|c| c * 0.2) };
                let run = hold_loop(start, IDENTITY, vessel, &IDENTITY_AXES, 4, 30.0);
                let err = deg(norm(rotvec(IDENTITY, run.last().unwrap().rotation)));
                assert!(err < 0.5, "axis {axis}: {err} degrees at 30 s");
            }
        }
    }

    /// CTL-5, CTL-10: SAS asks for no more than the vessel can give, each
    /// way on each axis, and for nothing on an axis it has no authority on
    /// or for a vessel with no inertia.
    #[test]
    fn hold_respects_authority() {
        let (mass, _) = lander();
        let authority = Authority { torque_pos: [1000.0, 0.0, 4000.0], torque_neg: [2500.0, 300.0, 0.0], ..Default::default() };
        let axes = {
            let q = axis_angle([0.3, -1.0, 0.4], 1.1);
            IDENTITY_AXES.map(|a| quat_rotate(q, a))
        };
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        for _ in 0..500 {
            let state = State {
                rotation: quat_unit([next(), next(), next(), next()]),
                angular_velocity: [next(), next(), next()].map(|c| c * 0.5),
            };
            let target = quat_unit([next(), next(), next(), next()]);
            let mut integral = [next(), next(), next()].map(|c| c * 10.0);
            let t = hold_torque(&state, target, &mass, &authority, &axes, &mut integral, DT);
            for i in 0..3 {
                let along = dot(t, axes[i]);
                assert!(along <= authority.torque_pos[i] + 1e-6 && -along <= authority.torque_neg[i] + 1e-6, "axis {i}: {along} outside {authority:?}");
            }
        }
        // Nothing to act with, or nothing to act on: no torque, no NaN.
        let state = State { rotation: axis_angle([0.0, 1.0, 0.0], 0.3), angular_velocity: [0.1, 0.0, 0.2] };
        let mut integral = [0.0; 3];
        assert_eq!(hold_torque(&state, IDENTITY, &mass, &Authority::default(), &axes, &mut integral, DT), [0.0; 3]);
        assert_eq!(hold_torque(&state, IDENTITY, &MassProps::ZERO, &authority, &axes, &mut integral, DT), [0.0; 3]);
        let nan = MassProps { inertia: [[f64::NAN; 3]; 3], ..mass };
        assert_eq!(hold_torque(&state, IDENTITY, &nan, &authority, &axes, &mut integral, DT), [0.0; 3]);
        let bad = State { rotation: [f64::NAN; 4], angular_velocity: [f64::INFINITY, 0.0, 0.0] };
        assert_eq!(hold_torque(&bad, IDENTITY, &mass, &authority, &axes, &mut integral, DT), [0.0; 3]);
        assert!(integral.iter().all(|c| c.is_finite()));
        // Predicting a vessel with no inertia or a broken state gives
        // numbers, not NaN.
        let s = predict(&state, &MassProps::ZERO, &[(DT, [10.0, 0.0, 0.0])], &|_, _| [0.0; 3]);
        assert!(s.rotation.iter().chain(s.angular_velocity.iter()).all(|c| c.is_finite()));
    }

    /// CTL-10: a torque SAS does not foresee (here a steady fifth of the
    /// authority on every axis, as from the ground or the air) is taken out:
    /// the vessel comes back to its attitude, not to an offset from it.
    #[test]
    fn hold_takes_out_a_steady_torque() {
        for (mass, authority) in [probe(), lander()] {
            let push = authority.torque_pos.map(|t| 0.2 * t);
            let mut state = State { rotation: IDENTITY, angular_velocity: [0.0; 3] };
            let mut integral = [0.0; 3];
            let mut queue: std::collections::VecDeque<[f64; 3]> = std::iter::once([0.0; 3]).collect();
            for _ in 0..(30.0 / DT) as usize {
                let t = hold_torque(&state, IDENTITY, &mass, &authority, &IDENTITY_AXES, &mut integral, DT);
                queue.push_back(t);
                let t = queue.pop_front().unwrap();
                state = predict(&state, &mass, &[(DT, [t[0] + push[0], t[1] + push[1], t[2] + push[2]])], &|_, _| [0.0; 3]);
            }
            let err = deg(norm(rotvec(IDENTITY, state.rotation)));
            assert!(err < 0.01, "{err} degrees off after 30 s");
        }
    }

    /// CTL-10, CTL-16, CTL-17: a torque SAS foresees is taken out as part
    /// of what it asks for. At its target and still, it asks for exactly
    /// the torque's opposite while that is within authority; beyond it,
    /// each axis is held to its authority; an axis the player turns is
    /// left alone; a torque that is not numbers is none.
    #[test]
    fn sas_takes_out_a_foreseen_torque() {
        let (mass, authority) = probe();
        let still = State { rotation: IDENTITY, angular_velocity: [0.0; 3] };
        let ask = |foreseen: [f64; 3], input: [f64; 6]| {
            let (mut hold, mut integral) = (Some(IDENTITY), [0.0; 3]);
            sas_torque(&mut hold, &mut integral, &Axes::INERTIAL, &still, &input, &mass, &authority, &IDENTITY_AXES, DT, foreseen)
        };
        assert_eq!(ask([50.0, -30.0, 20.0], [0.0; 6]), [-50.0, 30.0, -20.0]);
        assert_eq!(ask([1000.0, -30.0, -900.0], [0.0; 6]), [-authority.torque_neg[0], 30.0, authority.torque_pos[2]]);
        assert_eq!(ask([50.0, -30.0, 20.0], [1.0, 0.0, 0.0, 0.0, 0.0, 0.0]), [0.0, 30.0, -20.0]);
        assert_eq!(ask([f64::NAN, 0.0, 0.0], [0.0; 6]), [0.0; 3]);
    }

    /// CTL-10: four steps late, SAS holds a probe against a torque that
    /// grows with how far it is turned (as the air's on an unstable body)
    /// and is stiffer than its loop, because it foresees it; left to the
    /// loop as a disturbance the same torque turns it away.
    #[test]
    fn sas_holds_against_a_foreseen_unstable_torque() {
        let (mass, authority) = probe();
        // The loop's stiffness about an axis is I·K_v·k (module docs); the
        // torque's is twice it.
        let i_x = mass.inertia[0][0];
        let k_v = 1.0 / (RATE_STEPS * DT);
        let stiffness = 2.0 * i_x * k_v * (k_v / 4.0);
        let push = move |s: &State, _: [f64; 3]| {
            let q = quat_unit(s.rotation);
            scale(quat_rotate(quat_conj(q), rotvec(IDENTITY, q)), stiffness)
        };
        let run = |foresee: bool| {
            let start = State { rotation: axis_angle([1.0, 1.0, 0.0], 5f64.to_radians()), angular_velocity: [0.0; 3] };
            let (mut state, mut hold, mut integral) = (start, Some(IDENTITY), [0.0; 3]);
            let mut queue: std::collections::VecDeque<[f64; 3]> = std::iter::repeat_n([0.0; 3], 4).collect();
            let mut worst: f64 = 0.0;
            for _ in 0..(20.0 / DT) as usize {
                let in_flight: Vec<(f64, [f64; 3])> = queue.iter().map(|t| (DT, *t)).collect();
                let predicted = predict(&state, &mass, &in_flight, &push);
                let foreseen = if foresee { push(&predicted, mass.com) } else { [0.0; 3] };
                let t = sas_torque(&mut hold, &mut integral, &Axes::INERTIAL, &predicted, &[0.0; 6], &mass, &authority, &IDENTITY_AXES, DT, foreseen);
                queue.push_back(t);
                state = predict(&state, &mass, &[(DT, queue.pop_front().unwrap())], &push);
                worst = worst.max(deg(norm(rotvec(IDENTITY, state.rotation))));
            }
            (deg(norm(rotvec(IDENTITY, state.rotation))), norm(state.angular_velocity), worst)
        };
        let (err, rate, worst) = run(true);
        assert!(err < 0.01 && rate < 1e-4, "foreseen: {err} degrees, {rate} rad/s after 20 s");
        assert!(worst < 6.0, "it turned {worst} degrees");
        let (err, _, _) = run(false);
        assert!(err > 30.0, "unforeseen, the loop alone holds it: {err} degrees");
    }

    #[test]
    fn released_only_without_rotation_input() {
        assert!(released(&[0.0; 6]));
        assert!(released(&[0.0, 0.0, 0.0, 1.0, -1.0, 0.5]));
        assert!(!released(&[0.2, 0.0, 0.0, 0.0, 0.0, 0.0]));
        assert!(!released(&[0.0, 0.0, -1.0, 0.0, 0.0, 0.0]));
    }

    /// CTL-9: while the player pitches, SAS lets pitch go and steadies yaw
    /// and roll; on release it holds the attitude the vessel has then, not
    /// the one it held before.
    #[test]
    fn release_recaptures() {
        let (mass, authority) = probe();
        let mut hold = Some(IDENTITY);
        let mut integral = [0.0; 3];
        let mut state = State { rotation: IDENTITY, angular_velocity: [0.0, 0.1, 0.0] };
        let mut queue: std::collections::VecDeque<[f64; 3]> = std::iter::once([0.0; 3]).collect();
        let mut captured = None;
        for step in 0..((11.0 / DT) as usize) {
            let pitch = if step < (1.0 / DT) as usize { 1.0 } else { 0.0 };
            let input = [pitch, 0.0, 0.0, 0.0, 0.0, 0.0];
            let sas = sas_torque(&mut hold, &mut integral, &Axes::INERTIAL, &state, &input, &mass, &authority, &IDENTITY_AXES, DT, [0.0; 3]);
            if pitch != 0.0 {
                assert_eq!(hold, None, "no target while the player turns");
                assert_eq!(sas[0], 0.0, "SAS leaves the pitch axis alone");
            } else if captured.is_none() {
                assert_eq!(hold, Some(state.rotation), "the attitude at release is held");
                captured = hold;
            }
            let player = [pitch * authority.torque_pos[0], 0.0, 0.0];
            queue.push_back([sas[0] + player[0], sas[1] + player[1], sas[2] + player[2]]);
            state = predict(&state, &mass, &[(DT, queue.pop_front().unwrap())], &|_, _| [0.0; 3]);
            if step + 1 == (1.0 / DT) as usize {
                assert!(state.angular_velocity[1].abs() < 0.05, "yaw steadied while pitching: {:?}", state.angular_velocity);
                assert!(state.angular_velocity[0] > 0.5, "pitched: {:?}", state.angular_velocity);
            }
        }
        let captured = captured.unwrap();
        assert!(deg(norm(rotvec(IDENTITY, captured))) > 5.0, "the release attitude is not the old one");
        let err = deg(norm(rotvec(captured, state.rotation)));
        assert!(err < 0.1, "{err} degrees off the release attitude after 10 s");
        assert!(norm(state.angular_velocity) < 0.001);
    }
}
