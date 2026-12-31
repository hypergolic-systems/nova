//! The pilot: an [`Aim`] made stick and throttle.
//!
//! The law, about each control axis: the thrust is turned toward where it is
//! wanted at a rate in proportion to the angle left, no faster than half the
//! vessel's authority can stop, and the stick asks for the angular
//! acceleration that brings the turn rate there. Roll is only stilled. The
//! accelerations are made stick through the vessel's inertia and authority,
//! so one pair of gains suits any vessel; they soften as the input delay
//! grows, since what is guessed of the delay's length is wrong by a share of
//! it.

use nova_sim::Vec3d;

use crate::flight::{Aim, Command};
use crate::state::{angle, conj, finite, rotate, VesselState};

/// The rate loop's time constant with no delay, s, and how much longer it is
/// per second of delay.
const RATE_TIME: f64 = 0.12;
const RATE_TIME_PER_DELAY: f64 = 0.75;
/// The angle loop's time constant, in rate loops: a little under critical
/// damping (4), for a twentieth part of overshoot at most.
const ANGLE_TIMES: f64 = 2.5;
/// The share of authority a turn's stop is planned on.
const BRAKE_SHARE: f64 = 0.5;
/// Over how long the thrust's direction in the vessel is averaged, s: the
/// lean the gimbals stand at is kept, their steering is not followed.
const TRIM_TIME: f64 = 1.0;
/// The longest delay allowed for, s, and the step it is flown ahead in.
const MOST_DELAY: f64 = 1.0;
const AHEAD_STEP: f64 = 0.02;

/// Turns the vessel's thrust to where it is wanted, allowing for the delay
/// before an input acts.
#[derive(Clone, Debug, Default)]
pub struct Pilot {
    /// The commands given and when each acts (UT), oldest first: the one in
    /// force at the last state, and those after it.
    given: Vec<(f64, Command)>,
    /// The direction of the thrust in the vessel, root axes, averaged; and
    /// the UT it is of.
    trim: Option<(Vec3d, f64)>,
    /// The turn rate at the last state, root axes, and its UT.
    turn: Option<(Vec3d, f64)>,
    delay: f64,
}

/// `q` turned by the rotation vector `v`.
fn turned(q: [f64; 4], v: Vec3d) -> [f64; 4] {
    let a = v.norm();
    let s = if a < 1e-9 { 0.5 } else { (a / 2.0).sin() / a };
    let (x, y, z, w) = (v.x * s, v.y * s, v.z * s, (a / 2.0).cos());
    let r = [
        w * q[0] + x * q[3] + y * q[2] - z * q[1],
        w * q[1] - x * q[2] + y * q[3] + z * q[0],
        w * q[2] + x * q[1] - y * q[0] + z * q[3],
        w * q[3] - x * q[0] - y * q[1] - z * q[2],
    ];
    let n = r.iter().map(|c| c * c).sum::<f64>().sqrt();
    if n > 0.0 && n.is_finite() {
        r.map(|c| c / n)
    } else {
        q
    }
}

/// A share of the authority on axis `i`, the way it points (CTL-6), N m.
fn torque_of(state: &VesselState, i: usize, stick: f64) -> f64 {
    stick * if stick >= 0.0 { state.torque.positive[i] } else { state.torque.negative[i] }
}

/// The control axes, inertial.
fn control_axes(state: &VesselState) -> [Vec3d; 3] {
    [Vec3d::new(1.0, 0.0, 0.0), Vec3d::new(0.0, 1.0, 0.0), Vec3d::new(0.0, 0.0, 1.0)].map(|a| rotate(state.rotation, rotate(state.control, a)))
}

impl Pilot {
    pub fn new() -> Pilot {
        Pilot::default()
    }

    /// `state` as it will be `delay` seconds on, under the commands already
    /// given: what the next command will act on. The ground and the air are
    /// not foreseen; a vessel in contact is taken to stay as it is. Its
    /// `thrust` points as the vessel's thrust does on average over the last
    /// second, without the gimbals' steering.
    pub fn ahead(&mut self, state: &VesselState, delay: f64) -> VesselState {
        let delay = if delay.is_finite() { delay.clamp(0.0, MOST_DELAY) } else { 0.0 };
        self.delay = delay;
        let mut s = *state;
        s.thrust = self.averaged(state);
        s.ut = state.ut + delay;
        // Only the commands from the one in force now on are of use.
        if let Some(first) = self.given.iter().rposition(|(at, _)| *at <= state.ut) {
            self.given.drain(..first);
        }
        if state.contact || delay == 0.0 {
            return s;
        }
        let steps = (delay / AHEAD_STEP).ceil().max(1.0);
        let h = delay / steps;
        let mut at = state.mass_position();
        let mut moving = state.mass_velocity();
        for k in 0..steps as usize {
            let t = state.ut + (k as f64 + 0.5) * h;
            let command = self.given.iter().rev().find(|(from, _)| *from <= t).map_or(Command::HANDS_OFF, |(_, c)| *c);
            let axes = control_axes(&s);
            let stick = [command.pitch, command.yaw, command.roll];
            let torque = (0..3).fold(Vec3d::ZERO, |sum, i| sum + axes[i] * torque_of(&s, i, stick[i]));
            s.angular_velocity += s.turn_acceleration(torque) * h;
            s.rotation = turned(s.rotation, s.angular_velocity * h);
            let push = rotate(s.rotation, s.thrust) * (command.throttle / s.mass);
            moving += (push + s.body.gravity(at)) * h;
            at += moving * h;
        }
        let arm = rotate(s.rotation, s.centre_of_mass);
        s.position = at - arm;
        s.velocity = moving - s.angular_velocity.cross(arm);
        s
    }

    /// The thrust, its direction averaged over [`TRIM_TIME`].
    fn averaged(&mut self, state: &VesselState) -> Vec3d {
        let size = state.thrust.norm();
        let steering = self.steering(state);
        let Some((old, at)) = self.trim else {
            if size > 0.0 {
                self.trim = Some((state.thrust / size, state.ut));
            }
            return state.thrust;
        };
        if size == 0.0 {
            return Vec3d::ZERO;
        }
        let share = 1.0 - (-(state.ut - at).max(0.0) / TRIM_TIME).exp();
        // What of the lean is steering is no part of how the thrust stands:
        // followed, it would turn the aim against the turn it makes.
        let off = state.thrust / size - old;
        let way = steering.normalize();
        let steered = way * off.dot(way).clamp(0.0, steering.norm());
        let new = (old + (off - steered) * share).normalize();
        self.trim = Some((new, state.ut.max(at)));
        new * size
    }

    /// The lean of the thrust, root axes, that gives the vessel the turn it
    /// has taken on since the last state, if the gimbals gave all of it: its
    /// angular acceleration times the radius of gyration's square over the
    /// engines' lever and the thrust's acceleration. The lever is not known,
    /// and is taken for the radius of gyration too: engines are near a
    /// vessel's end.
    fn steering(&mut self, state: &VesselState) -> Vec3d {
        let turn = rotate(conj(state.rotation), state.angular_velocity);
        let Some((was, at)) = self.turn.replace((turn, state.ut)) else { return Vec3d::ZERO };
        let throttle = self.given.iter().rev().find(|(from, _)| *from <= state.ut).map_or(0.0, |(_, c)| c.throttle);
        let push = throttle * state.thrust.norm() / state.mass;
        if state.ut <= at || push == 0.0 {
            return Vec3d::ZERO;
        }
        let i = state.inertia.principal;
        let gyration = (i.x.max(i.y).max(i.z) / state.mass).sqrt();
        let lean = state.thrust.normalize().cross((turn - was) / (state.ut - at)) * (gyration / push);
        if finite(lean) { lean } else { Vec3d::ZERO }
    }

    /// The command that serves `aim` in `state` (as [`Pilot::ahead`] gives
    /// it, its `ut` the moment the command acts).
    pub fn fly(&mut self, state: &VesselState, aim: &Aim) -> Command {
        let command = match *aim {
            Aim::Thrust { direction, newtons, turning } if finite(direction) && finite(turning) && newtons.is_finite() => {
                self.steer(state, direction, newtons, turning)
            },
            _ => Command::HANDS_OFF,
        };
        self.given.push((state.ut, command));
        command
    }

    fn steer(&self, state: &VesselState, direction: Vec3d, newtons: f64, turning: Vec3d) -> Command {
        let most = state.thrust.norm();
        // With no engine to point, the way the vessel faces.
        let thrust = if most > 0.0 { rotate(state.rotation, state.thrust / most) } else { state.forward() };
        let axes = control_axes(state);
        let off = angle(thrust, direction);
        let mut about = thrust.cross(direction).normalize();
        if about == Vec3d::ZERO {
            about = axes[0]; // facing it, or dead away from it: either way round
        }
        let rate = 1.0 / (RATE_TIME + RATE_TIME_PER_DELAY * self.delay);
        let near = rate / ANGLE_TIMES;
        let mut stick = [0.0; 3];
        for i in 0..3 {
            // rad/s² at full stick, each way.
            let answer = |torque: f64| state.turn_acceleration(axes[i] * torque).dot(axes[i]);
            let (up, down) = (answer(state.torque.positive[i]), answer(state.torque.negative[i]));
            let left = if i == 2 { 0.0 } else { off * about.dot(axes[i]) };
            let brake = if left > 0.0 { down } else { up };
            let wanted = left.signum() * (near * left.abs()).min((2.0 * BRAKE_SHARE * brake * left.abs()).sqrt()) + turning.dot(axes[i]);
            let accel = rate * (wanted - state.angular_velocity.dot(axes[i]));
            let full = if accel > 0.0 { up } else { down };
            stick[i] = if full > 0.0 { (accel / full).clamp(-1.0, 1.0) } else { 0.0 };
        }
        let throttle = if most > 0.0 { (newtons * thrust.dot(direction).max(0.0) / most).clamp(0.0, 1.0) } else { 0.0 };
        Command { pitch: stick[0], yaw: stick[1], roll: stick[2], throttle, ..Command::HANDS_OFF }
    }

}
