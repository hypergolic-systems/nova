//! Guidance: where the thrust should point, and how much there should be.
//! It knows nothing of how the vessel is turned.
//!
//! Flying near the ground is three loops one inside the other: the distance
//! left gives a speed, the speed's error an acceleration, and the
//! acceleration, with gravity and the turning of the ground, the thrust.
//! Each speed is one the vessel can stop from in the distance left, and the
//! thrust never leans further than [`Limits::max_lean`].

use nova_sim::{kepler, Vec3d};

use crate::flight::{Aim, Doing, Fault, Limits, Place, Program, Status, Touchdown};
use crate::plan;
use crate::state::{angle, rotate, VesselState};

/// Per second: a sideways speed for each metre left, and an acceleration for
/// each m/s of its error.
const PLACE_GAIN: f64 = 0.15;
const DRIFT_GAIN: f64 = 0.6;
/// The same, up and down.
const HEIGHT_GAIN: f64 = 0.5;
const CLIMB_GAIN: f64 = 1.5;
/// The share of the acceleration there is that stops are planned on.
const STOP_SHARE: f64 = 0.4;
/// The least thrust wanted in flight, as a share of the weight: engines
/// steer by their thrust, so it never lets go of it.
const LEAST_LIFT: f64 = 0.3;
/// Below this height a climb goes straight up, m.
const CLEAR: f64 = 2.0;

/// Being there: m of height, m from the place, and m/s.
const AT_HEIGHT: f64 = 0.5;
const AT_PLACE: f64 = 0.5;
const STILL: f64 = 0.15;
/// Steady enough to go down the last metres: m/s sideways, rad/s.
const STEADY_DRIFT: f64 = 0.04;
const STEADY_TURN: f64 = 0.01;

/// The share of a landing's speed lost at once that is taken for the ground.
const STRUCK: f64 = 0.5;

/// How long engines may take to light before their lack is a fault, s; and
/// how long an unusable state may last.
const LIGHTING: f64 = 1.0;
const BLIND: f64 = 1.0;
/// Unusable states without a UT to time them by, in steps.
const BLIND_STEPS: u32 = 50;
const TOPPLED: f64 = std::f64::consts::FRAC_PI_4;

/// A burn is throttled to give what is left of it in this long, s, which
/// brings it to a soft end; it ends with this much left, m/s.
const BURN_TAIL: f64 = 0.5;
const BURN_DONE: f64 = 0.02;
/// Below this much left, m/s, a burn keeps its direction: what is left is
/// small against the errors in it.
const BURN_FIXED: f64 = 1.0;
/// How far off the maneuver's direction it may point and still burn, rad.
const BURN_OFF: f64 = 0.1;

/// A program under way.
#[derive(Clone, Copy, Debug)]
struct Running {
    /// UT it began at, and that it should be done by.
    since: f64,
    due: f64,
    /// The place held over or flown to.
    over: Place,
    /// The height it began at, m.
    height: f64,
    /// A descent is in its last metres.
    landing: bool,
    /// The maneuver, inertial.
    burn: Option<Burn>,
}

#[derive(Clone, Copy, Debug)]
struct Burn {
    /// Change of velocity left to give, m/s, and the way it points.
    left: Vec3d,
    along: Vec3d,
    started: bool,
}

/// Flies a list of [`Program`]s, as an [`Aim`] for each state.
#[derive(Clone, Debug)]
pub struct Guidance {
    flight: Vec<Program>,
    limits: Limits,
    status: Status,
    running: Option<Running>,
    /// The last usable state, and the aim it got.
    last: Option<VesselState>,
    aim: Aim,
    /// Unusable states since then; [`u32::MAX`] once it has given up.
    blind: u32,
    /// UT since when the engines cannot hold it up.
    weak_since: Option<f64>,
}

fn sideways(v: Vec3d, up: Vec3d) -> Vec3d {
    v - up * v.dot(up)
}

/// `v`, no longer than `most`.
fn within(v: Vec3d, most: f64) -> Vec3d {
    let n = v.norm();
    if n > most && n > 0.0 {
        v * (most / n)
    } else {
        v
    }
}

/// From the point under the vessel to `place`, along the ground, m.
fn to_place(state: &VesselState, place: &Place) -> Vec3d {
    let up = state.up();
    let there = place.direction(&state.body, state.ut);
    let flat = sideways(there, up).normalize();
    flat * (angle(up, there) * (state.body.radius + state.ground))
}

impl Guidance {
    pub fn new(flight: Vec<Program>, limits: Limits) -> Guidance {
        let status = Status {
            program: 0,
            doing: Doing::Nothing,
            finished: false,
            fault: None,
            height: 0.0,
            climbing: 0.0,
            sideways: 0.0,
            lean: 0.0,
            off_place: 0.0,
            touchdown: None,
        };
        Guidance { flight, limits, status, running: None, last: None, aim: Aim::HandsOff, blind: 0, weak_since: None }
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    fn fault(&mut self, fault: Fault) {
        self.status.fault.get_or_insert(fault);
    }

    /// Whether it has given up: hands off for good.
    fn given_up(&self) -> bool {
        self.blind == u32::MAX
    }

    fn give_up(&mut self) -> Aim {
        self.fault(Fault::State);
        self.blind = u32::MAX;
        self.running = None;
        self.aim = Aim::HandsOff;
        self.aim
    }

    /// What is wanted of the vessel. `now` is its state; `acting` the state
    /// it will be in when the aim acts, which the laws work on: `now` again
    /// for a caller that acts at once, [`crate::Pilot::ahead`] for a pilot.
    /// What is measured (the status, contact, a touchdown, a burn's
    /// progress) is of `now`.
    pub fn step(&mut self, now: &VesselState, acting: &VesselState) -> Aim {
        if self.given_up() {
            return Aim::HandsOff;
        }
        if !now.usable() || !acting.usable() {
            self.blind = self.blind.saturating_add(1);
            let long = self.last.is_some_and(|l| now.ut.is_finite() && (now.ut - l.ut).abs() > BLIND);
            if long || self.blind >= BLIND_STEPS {
                return self.give_up();
            }
            return self.aim;
        }
        if self.last.is_some_and(|l| now.ut < l.ut - BLIND) {
            return self.give_up();
        }
        self.blind = 0;
        self.observe(now);
        self.aim = self.decide(now, acting);
        self.last = Some(*now);
        self.aim
    }

    fn observe(&mut self, now: &VesselState) {
        let up = now.up();
        let v = now.ground_velocity();
        self.status.height = now.height();
        self.status.climbing = v.dot(up);
        self.status.sideways = sideways(v, up).norm();
        self.status.lean = now.lean();
    }

    fn decide(&mut self, now: &VesselState, acting: &VesselState) -> Aim {
        // A program that is done hands over to the next in the same step.
        while let Some(&program) = self.flight.get(self.status.program) {
            if self.running.is_none() {
                match self.begin(&program, now) {
                    Some(r) => self.running = Some(r),
                    None => {
                        self.fault(Fault::Maneuver);
                        self.status.program += 1;
                        continue;
                    }
                }
            }
            let Some(mut run) = self.running else { break };
            let aim = match program {
                Program::Climb { height } => self.climb(now, acting, &run, height),
                Program::Translate { to } => self.translate(now, acting, &run, to),
                Program::Descend { speed, .. } => self.descend(now, acting, &mut run, speed),
                Program::Rest { seconds } => {
                    self.status.doing = Doing::Resting;
                    self.status.off_place = 0.0;
                    (now.ut < run.since + seconds).then_some(Aim::HandsOff)
                }
                Program::Execute { maneuver, exhaust_velocity } => self.execute(now, acting, &mut run, maneuver.ut, exhaust_velocity),
            };
            self.running = Some(run);
            match aim {
                Some(aim) => {
                    if now.ut > run.due {
                        self.fault(Fault::Late);
                    }
                    self.check(&program, now);
                    return aim;
                }
                None => {
                    self.running = None;
                    self.status.program += 1;
                }
            }
        }
        self.status.doing = Doing::Finished;
        self.status.finished = true;
        self.status.off_place = 0.0;
        Aim::HandsOff
    }

    /// Faults of a vessel flown on its thrust.
    fn check(&mut self, program: &Program, now: &VesselState) {
        let on_thrust = matches!(program, Program::Climb { .. } | Program::Translate { .. } | Program::Descend { .. });
        let weak = match program {
            Program::Execute { .. } => self.running.and_then(|r| r.burn).is_some_and(|b| b.started) && now.thrust == Vec3d::ZERO,
            _ => on_thrust && now.thrust.norm() < now.mass * now.body.gravity(now.mass_position()).norm(),
        };
        if weak {
            if now.ut - *self.weak_since.get_or_insert(now.ut) > LIGHTING {
                self.fault(Fault::Thrust);
            }
        } else {
            self.weak_since = None;
        }
        if on_thrust && now.lean() > TOPPLED {
            self.fault(Fault::Toppling);
        }
    }

    fn begin(&self, program: &Program, now: &VesselState) -> Option<Running> {
        let l = &self.limits;
        let under = Place::under(&now.body, now.mass_position(), now.ut);
        let height = now.height();
        // Twice the time at the speeds asked for, and time to settle.
        let mut over = under;
        let mut burn = None;
        let time = match *program {
            Program::Climb { height: to } => 2.0 * (to - height).abs() / l.climb_speed.min(l.descent_speed) + 30.0,
            Program::Translate { to } => {
                over = to;
                2.0 * to_place(now, &to).norm() / l.sideways_speed + 60.0
            }
            Program::Descend { speed, onto } => {
                over = onto.unwrap_or(under);
                2.0 * (height / l.descent_speed + to_place(now, &over).norm() / l.sideways_speed + l.final_height / speed) + 60.0
            }
            Program::Rest { .. } => f64::INFINITY,
            Program::Execute { maneuver, exhaust_velocity } => {
                let (r, v) = (now.mass_position(), now.mass_velocity());
                let orbit = kepler::from_state(now.body.mu, [r.x, r.y, r.z], [v.x, v.y, v.z], now.ut)?;
                let change = maneuver.delta_v(now.body.mu, &orbit)?;
                // A little late is nothing beside the burn's own length.
                if !(change.norm() > 0.0) || !(exhaust_velocity > 0.0) || maneuver.ut < now.ut - 1.0 {
                    return None;
                }
                burn = Some(Burn { left: change, along: change.normalize(), started: false });
                let length = plan::burn_time(change.norm(), now.thrust.norm(), exhaust_velocity, now.mass).unwrap_or(0.0);
                maneuver.ut - now.ut + 2.0 * length + 60.0
            }
        };
        // A NaN here is never late.
        Some(Running { since: now.ut, due: now.ut + time, over, height, landing: false, burn })
    }

    /// The thrust that accelerates the vessel by `up_by` up and `along`
    /// sideways, against the turning ground, m/s².
    fn thrust(&self, s: &VesselState, up_by: f64, along: Vec3d) -> Aim {
        let up = s.up();
        let r = s.mass_position();
        let spin = Vec3d::new(0.0, 0.0, s.body.spin);
        // The ground turns: standing still over it is a circle, and moving
        // over it is turned aside.
        let turning = spin.cross(spin.cross(r)) + spin.cross(s.ground_velocity()) * 2.0;
        let gravity = s.body.gravity(r);
        let push = up * up_by + along + turning - gravity;
        let lift = push.dot(up).max(LEAST_LIFT * gravity.norm());
        // The lean is the vessel's: its thrust may stand a little off it.
        let trim = if s.thrust == Vec3d::ZERO { 0.0 } else { angle(rotate(s.rotation, s.thrust), s.forward()) };
        let lean = (self.limits.max_lean - trim).max(0.0);
        let push = up * lift + within(sideways(push, up), lift * lean.tan());
        Aim::Thrust { direction: push.normalize(), newtons: s.mass * push.norm() }
    }

    /// The upward acceleration that brings the climb to `speed` (up).
    fn climb_at(&self, s: &VesselState, speed: f64) -> f64 {
        let most = self.limits.vertical_acceleration;
        (CLIMB_GAIN * (speed - s.ground_velocity().dot(s.up()))).clamp(-most, most)
    }

    /// The climb that takes it to `height` and stops there.
    fn to_height(&self, s: &VesselState, height: f64) -> f64 {
        let left = height - s.height();
        let l = &self.limits;
        let most = if left > 0.0 { l.climb_speed } else { l.descent_speed };
        let stop = (2.0 * STOP_SHARE * l.vertical_acceleration * left.abs()).sqrt();
        left.signum() * (HEIGHT_GAIN * left.abs()).min(stop).min(most)
    }

    /// The sideways acceleration that takes it to over `place` and stops it
    /// there; with none, that stops it.
    fn over(&self, s: &VesselState, place: Option<&Place>) -> Vec3d {
        let l = &self.limits;
        let wanted = match place {
            Some(p) => {
                let left = to_place(s, p);
                let stop = 2.0 * STOP_SHARE * s.body.gravity(s.mass_position()).norm() * l.max_lean.tan() * left.norm();
                within(left * PLACE_GAIN, stop.sqrt().min(l.sideways_speed))
            }
            None => Vec3d::ZERO,
        };
        (wanted - sideways(s.ground_velocity(), s.up())) * DRIFT_GAIN
    }

    fn climb(&mut self, now: &VesselState, acting: &VesselState, run: &Running, height: f64) -> Option<Aim> {
        self.status.doing = Doing::Climbing;
        self.status.off_place = to_place(now, &run.over).norm();
        if (height - self.status.height).abs() < AT_HEIGHT && self.status.climbing.abs() < STILL && self.status.sideways < STILL {
            return None;
        }
        let along = if acting.height() < CLEAR { Vec3d::ZERO } else { self.over(acting, Some(&run.over)) };
        Some(self.thrust(acting, self.climb_at(acting, self.to_height(acting, height)), along))
    }

    fn translate(&mut self, now: &VesselState, acting: &VesselState, run: &Running, to: Place) -> Option<Aim> {
        self.status.doing = Doing::Translating;
        self.status.off_place = to_place(now, &to).norm();
        if self.status.off_place < AT_PLACE && self.status.sideways < STILL && self.status.climbing.abs() < STILL {
            return None;
        }
        Some(self.thrust(acting, self.climb_at(acting, self.to_height(acting, run.height)), self.over(acting, Some(&to))))
    }

    fn descend(&mut self, now: &VesselState, acting: &VesselState, run: &mut Running, speed: f64) -> Option<Aim> {
        let l = self.limits;
        self.status.off_place = to_place(now, &run.over).norm();
        if now.contact || (run.landing && self.struck(now, speed)) {
            if let Some(last) = self.last.filter(|s| !s.contact && s.ut >= run.since) {
                self.status.touchdown = Some(touchdown(&last, now, &run.over));
            }
            return None;
        }
        let above = acting.height() - l.final_height;
        let steady =
            self.status.off_place < AT_PLACE && self.status.sideways < STEADY_DRIFT && now.angular_velocity.norm() < STEADY_TURN + now.body.spin.abs();
        run.landing |= steady && above <= 0.0;
        // Slowing down along the way, what the slowing itself takes.
        let mut braking = 0.0;
        let (climb, along) = if run.landing {
            self.status.doing = Doing::Landing;
            (-speed, self.over(acting, None))
        } else if steady && above > 0.0 {
            self.status.doing = Doing::Descending;
            let brake = STOP_SHARE * l.vertical_acceleration;
            let stop = (speed * speed + 2.0 * brake * above).sqrt();
            let most = l.descent_speed.max(speed);
            if stop < most {
                braking = brake;
            }
            (-stop.min(most), self.over(acting, Some(&run.over)))
        } else {
            self.status.doing = if above > 1.0 { Doing::Descending } else { Doing::Settling };
            (self.to_height(acting, l.final_height), self.over(acting, Some(&run.over)))
        };
        Some(self.thrust(acting, self.climb_at(acting, climb) + braking, along))
    }

    /// The ground has stopped it since the last state, though neither says
    /// contact: a touch may be shorter than the time between two steps. Its
    /// descent lost more speed than the thrust would have taken.
    fn struck(&self, now: &VesselState, speed: f64) -> bool {
        self.last.is_some_and(|last| {
            let slowed = now.ground_velocity().dot(now.up()) - last.ground_velocity().dot(last.up());
            slowed > self.limits.vertical_acceleration * (now.ut - last.ut) + STRUCK * speed
        })
    }

    fn execute(&mut self, now: &VesselState, acting: &VesselState, run: &mut Running, at: f64, exhaust: f64) -> Option<Aim> {
        self.status.off_place = 0.0;
        let burn = run.burn.as_mut()?;
        let mut left = burn.left;
        if burn.started {
            // What the engines have given since the last state: the change
            // of velocity gravity does not account for.
            if let Some(last) = self.last.filter(|l| l.ut < now.ut) {
                burn.left = left - given(&last, now);
            }
            // And will have by the time this acts.
            left = burn.left - given(now, acting);
            if left.norm() > BURN_FIXED {
                burn.along = left.normalize();
            }
            if burn.left.dot(burn.along) <= BURN_DONE {
                return None;
            }
            self.status.doing = Doing::Burning { left: burn.left.norm() };
        } else {
            let length = plan::burn_time(left.norm() / 2.0, now.thrust.norm(), exhaust, now.mass).unwrap_or(0.0);
            let burn_at = at - length;
            self.status.doing = Doing::Waiting { burn_at };
            if acting.ut < burn_at {
                return Some(Aim::Thrust { direction: burn.along, newtons: 0.0 });
            }
            burn.started = true;
        }
        let points = if acting.thrust == Vec3d::ZERO { acting.forward() } else { rotate(acting.rotation, acting.thrust) };
        let newtons = if angle(points, burn.along) < BURN_OFF { acting.mass * left.dot(burn.along).max(0.0) / BURN_TAIL } else { 0.0 };
        Some(Aim::Thrust { direction: burn.along, newtons })
    }
}

/// The change of velocity from `a` to `b` that is not gravity's, m/s.
fn given(a: &VesselState, b: &VesselState) -> Vec3d {
    let (ra, rb) = (a.mass_position(), b.mass_position());
    b.mass_velocity() - a.mass_velocity() - (a.body.gravity(ra) + b.body.gravity(rb)) * ((b.ut - a.ut) / 2.0)
}

fn touchdown(last: &VesselState, contact: &VesselState, onto: &Place) -> Touchdown {
    let up = last.up();
    let v = last.ground_velocity();
    let arm = rotate(last.rotation, last.foot - last.centre_of_mass);
    let foot = v + last.angular_velocity.cross(arm);
    Touchdown {
        ut: last.ut,
        contact_ut: contact.ut,
        down: -v.dot(up),
        sideways: sideways(v, up).norm(),
        foot_sideways: sideways(foot, up).norm(),
        lean: last.lean(),
        turn_rate: last.angular_velocity.norm(),
        off_place: to_place(last, onto).norm(),
        height: last.height(),
    }
}
