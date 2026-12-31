//! Guidance: where the thrust should point, and how much there should be.
//! It knows nothing of how the vessel is turned.
//!
//! Flying near the ground is three loops one inside the other: the distance
//! left gives a speed, the speed's error an acceleration, and the
//! acceleration, with gravity and the turning of the ground, the thrust.
//! Each speed is one the vessel can stop from in the distance left, and the
//! thrust never leans further than [`Limits::max_lean`].

use nova_sim::{kepler, OrbitalElements, Vec3d};

use crate::flight::{Aim, Doing, Fault, Limits, Place, Program, Status, Touchdown};
use crate::plan;
use crate::state::{angle, rotate, Body, VesselState};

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
/// The share of the lean there may be that is asked for: turning to it runs
/// over a little.
const LEAN_SHARE: f64 = 0.95;
/// Below this height a climb goes straight up, m.
const CLEAR: f64 = 2.0;

/// Being there: m of height, m from the place, and m/s.
const AT_HEIGHT: f64 = 0.5;
const AT_PLACE: f64 = 0.5;
const STILL: f64 = 0.15;
/// Steady enough to go down the last metres: m/s sideways, rad/s.
const STEADY_DRIFT: f64 = 0.04;
const STEADY_TURN: f64 = 0.01;

/// Standing up for the touch. A vessel whose centre of mass is off its
/// thrust hangs under it at a lean; stood upright it is pushed aside, by its
/// weight times that angle's tangent. So the last seconds are a course
/// worked out back from the touch: upright for [`STAND`] s, turned there
/// over the [`RIGHTING`] s before, and in the [`LEAD`] s before that (begun
/// over [`EASING`] s) leaned [`COUNTER`] times as far the other way, which
/// brings it to just the drift that the push then takes out.
const STAND: f64 = 0.8;
const RIGHTING: f64 = 1.2;
const LEAD: f64 = 2.0;
const EASING: f64 = 1.0;
const COUNTER: f64 = (STAND + RIGHTING / 2.0) / (RIGHTING / 2.0 + LEAD + EASING / 2.0);
const COURSE: f64 = STAND + RIGHTING + LEAD + EASING;
/// The parts the course is summed in.
const COURSE_PARTS: usize = 64;
/// How far off a descent may get and still go on, m and m/s.
const ASTRAY: f64 = 1.0;
const ASTRAY_DRIFT: f64 = 0.2;

/// The share of a landing's speed lost at once that is taken for the ground.
const STRUCK: f64 = 0.5;
/// How late a contact flag may be, s; and a change of speed that no thrust
/// asked for makes in a step, m/s.
const LATELY: f64 = 0.3;
const JOLT: f64 = 0.05;

/// How long engines may take to light before their lack is a fault, s; the
/// same for a program that may be staged in the middle of, whose caller has
/// to see it, stage and have an answer; and how long an unusable state may
/// last.
const LIGHTING: f64 = 1.0;
const STAGING: f64 = 5.0;
const BLIND: f64 = 1.0;
/// Unusable states without a UT to time them by, in steps.
const BLIND_STEPS: u32 = 50;
const GIVEN_UP: u32 = u32::MAX;
/// How long there is no thrust before the stage is said to be spent, s: more
/// than an engine's lighting or a late state makes, and little of a climb.
const SPENT: f64 = 0.3;
/// Past this lean it is falling over, rad.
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

/// An ascent goes straight up to this speed, m/s: slower, the wind or a few
/// degrees of lean would turn its path far.
const TURN_SPEED: f64 = 60.0;
/// Where it is level, as a share of the air's depth: above, there is little
/// air left to climb out of.
const LEVEL_AT: f64 = 0.65;
/// And with no air, as a share of the way up to the apoapsis: early, since
/// speed upward is of no use to an orbit, but not before it is over the hills
/// near by (2 km up, for an apoapsis 20 km up).
const LEVEL_AT_AIRLESS: f64 = 0.1;
/// The pitch falls with this power of the share of that height: under 1, it
/// turns most where the vessel is slow, which costs least. Not much under: a
/// square root is steeper than a heavy vessel can follow within
/// [`MOST_OFF_WIND`] of its velocity, and it falls back. This value has no
/// better reason than that it is the middle of what flew well on the model of
/// `tests/ascend.rs`: 0.5 fell back when the drag was doubled or the way was
/// north, 0.6 to 0.8 arrived within the rocket's budget, 1 cost more.
const TURN_SHAPE: f64 = 0.7;
/// Up to this share of the air's depth it is thick enough to break or turn
/// over a vessel flown across it, and the thrust stays this near the
/// velocity against it, rad.
const THICK: f64 = 0.5;
const MOST_OFF_WIND: f64 = 5.0 * std::f64::consts::PI / 180.0;
/// The least speed along the plane an ascent steers by, as a share of a
/// circle's: near the end a small error across it must not turn it aside.
/// A tenth is a guess. And how much sooner the speed across it is taken out
/// than the circle's would be reached: the engine is cut hundreds of m/s
/// short of a circle. Twice is what was tried first and was enough: on the
/// model of `tests/ascend.rs` it ends within 0.2° of its plane, where at the
/// same pace as the circle's (1) it was 0.7° out.
const LEAST_ALONG: f64 = 0.1;
const ACROSS_FIRST: f64 = 2.0;
/// The least throttle an ascent ends its climb at: eased to nothing against
/// the air's drag it would come to hold its speed and never arrive. A fifth
/// is a guess between two needs: more than the drag where an ascent is cut,
/// and little enough to stop on time (at 4 g full, a tick of it is 0.2 m/s,
/// some 200 m of apoapsis at Kerbin).
const LEAST_CLIMB: f64 = 0.2;

/// A braking begins when this share of full thrust would only just stop it
/// at its height: later costs less, and the rest is for ground that rises.
const BRAKE_SHARE: f64 = 0.8;
/// It stands up from the speed [`DRIFT_GAIN`] takes out with that share, and
/// stops its fall on this share of what the thrust has over the weight: the
/// sideways speed and the turn upright want the rest. A half is a guess.
const STAND_UP_SHARE: f64 = 0.5;
/// How fast a vessel is taken to turn upright, rad/s: a guess, and a slow
/// one (a quarter turn in 3 s), for a doubt is to be said too soon rather
/// than too late.
const TURNS_UP: f64 = 0.5;
/// What a thrust with next to nothing over the weight is taken to have, as
/// a share of the weight: a fall is planned on something.
const LEAST_OVER: f64 = 0.01;
/// A braking is flown ahead in steps that change its speed by this share at
/// most: steps of half that changed what a landing cost by 3 m/s at most, and
/// each new state puts right what they got wrong. It takes some fifty of them
/// from orbital speed; after this many it is not coming down at all.
const BRAKE_STEP: f64 = 0.1;
const BRAKE_STEPS: usize = 1000;
/// Halvings of the throttle's range: to a thousandth, finer than anything it
/// stands for. And of the time a coast has left (an hour or so): to a
/// hundredth of a second.
const THROTTLE_HALVINGS: usize = 10;
const COAST_HALVINGS: usize = 20;
/// How often the time it will begin is worked out again, s: the ground
/// beneath changes, but not faster than a caller could act on.
const RECKONED_EVERY: f64 = 1.0;
/// Near enough to the height, m, and slow enough, m/s, for what comes next
/// to take over: it takes that out in seconds, with the little it may lean.
const BRAKED_HEIGHT: f64 = 5.0;
const BRAKED_SPEED: f64 = 0.5;
/// And turning no faster than this, rad/s: about what it may lean, a second.
const BRAKED_TURN: f64 = 0.1;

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
    /// A descent is steady over its place and going down to touch.
    committed: bool,
    /// And in its last metres.
    landing: bool,
    /// The maneuver, inertial.
    burn: Option<Burn>,
    ascent: Option<Ascent>,
    brake: Option<Braking>,
}

#[derive(Clone, Copy, Debug)]
struct Braking {
    /// When it will begin (UT), and when that was worked out.
    begins: f64,
    reckoned: f64,
    /// It has begun; and has slowed so far that it stands up.
    begun: bool,
    standing: bool,
    /// It stands up early: against its speed it would have met the ground.
    saving: bool,
    /// The engines lit are too weak for it.
    weak: bool,
}

#[derive(Clone, Copy, Debug)]
struct Ascent {
    /// The normal of the plane it began in, inertial, unit: it goes round
    /// this right-handed.
    normal: Vec3d,
    /// The altitude it began at, m.
    from: f64,
    /// The altitude its turn began at, m, once it has.
    turned_at: Option<f64>,
    /// It has reached its apoapsis, and coasts.
    coasting: bool,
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
    /// Those of the last [`LATELY`] seconds, oldest first.
    lately: Vec<VesselState>,
    aim: Aim,
    /// Unusable states since then; [`GIVEN_UP`] once it has given up.
    blind: u32,
    /// UT since when the engines cannot hold it up.
    weak_since: Option<f64>,
    /// UT since when thrust is wanted and there is none.
    dry_since: Option<f64>,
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

/// The two planes of `inclination` over `at`, on their northward and their
/// southward way, as their normals; both the flattest over it where none so
/// flat passes.
fn planes_over(at: Vec3d, inclination: f64) -> [Vec3d; 2] {
    let up = at.normalize();
    // As long as the latitude's cosine: none at a pole, where every plane
    // is a polar one and any way will do.
    let east = Vec3d::new(-up.y, up.x, 0.0);
    let cos = east.norm();
    if cos < 1e-9 {
        return [Vec3d::new(0.0, 1.0, 0.0); 2];
    }
    let east = east / cos;
    let eastward = (inclination.cos() / cos).clamp(-1.0, 1.0);
    let northward = up.cross(east) * (1.0 - eastward * eastward).sqrt();
    [up.cross(east * eastward + northward), up.cross(east * eastward - northward)]
}

/// The speed still to give, m/s, for an apoapsis `apoapsis` from the centre,
/// the way the vessel is moving kept; not positive once it has it. From the
/// orbit's energy and its angular momentum, which are the same at both ends.
fn short_of(s: &VesselState, apoapsis: f64) -> f64 {
    let (at, v) = (s.mass_position(), s.mass_velocity());
    let (r, speed) = (at.norm(), v.norm());
    if r >= apoapsis {
        return 0.0;
    }
    let level = if speed > 0.0 { sideways(v, s.up()).norm() / speed } else { 0.0 };
    let share = r * level / apoapsis;
    (2.0 * s.body.mu * (1.0 / r - 1.0 / apoapsis) / (1.0 - share * share)).sqrt() - speed
}

/// What a braking is planned on, by the thrust and mass of one moment.
#[derive(Clone, Copy, Debug)]
struct Stopping {
    body: Body,
    /// What full thrust gives, m/s².
    most: f64,
    /// The speed over the ground it stands up from, m/s, and what it then
    /// stops its fall with, m/s².
    slow: f64,
    slowing: f64,
}

impl Stopping {
    /// Down to `floor` (m from the body's centre), where the weight counts.
    fn of(s: &VesselState, floor: f64) -> Stopping {
        let most = s.thrust.norm() / s.mass;
        let weight = s.body.mu / (floor * floor);
        Stopping {
            body: s.body,
            most,
            slow: BRAKE_SHARE * most / DRIFT_GAIN,
            slowing: (STAND_UP_SHARE * (most - weight)).max(LEAST_OVER * weight),
        }
    }

    /// The speed to fall at with `left` metres to go, and what slows it
    /// along that: at a steady rate, then easing to a stop.
    fn fall(&self, left: f64) -> (f64, f64) {
        let eases = self.slowing / (HEIGHT_GAIN * HEIGHT_GAIN);
        if left <= eases {
            (HEIGHT_GAIN * left, HEIGHT_GAIN * HEIGHT_GAIN * left)
        } else {
            ((2.0 * self.slowing * (left - eases / 2.0)).sqrt(), self.slowing)
        }
    }

    /// The metres it takes to stop a fall of `down` that way.
    fn drop(&self, down: f64) -> f64 {
        let eases = self.slowing / (HEIGHT_GAIN * HEIGHT_GAIN);
        let left = down.max(0.0) / HEIGHT_GAIN;
        if left <= eases {
            left
        } else {
            down * down / (2.0 * self.slowing) + eases / 2.0
        }
    }

    /// Whether `share` of full thrust, held against the speed over the
    /// ground from `at` and `v` on, stops it no lower than `floor`. Flown
    /// ahead step by step: gravity turns the path down as it slows, and no
    /// formula has the end of that.
    fn stops_above(&self, mut at: Vec3d, mut v: Vec3d, share: f64, floor: f64) -> bool {
        let pull = |at: Vec3d, v: Vec3d| {
            let over = v - self.body.ground_velocity(at);
            self.body.gravity(at) - over.normalize() * (share * self.most)
        };
        for _ in 0..BRAKE_STEPS {
            let r = at.norm();
            if !(r >= floor) {
                return false;
            }
            let over = v - self.body.ground_velocity(at);
            let speed = over.norm();
            if speed <= self.slow {
                return r - self.drop(-over.dot(at) / r) >= floor;
            }
            let h = BRAKE_STEP * speed / (share * self.most + self.body.mu / (r * r));
            let half = v + pull(at, v) * (h / 2.0);
            v += pull(at + v * (h / 2.0), half) * h;
            at += half * h;
        }
        true
    }

    /// Whether it surely stops the fall above `ground`, which is `rising`
    /// (m/s) under it, when that comes first: with [`BRAKE_SHARE`] of its
    /// thrust, once it has turned up from `off` (rad) away. The speed
    /// sideways holds it up a little too.
    fn catches(&self, at: Vec3d, v: Vec3d, rising: f64, off: f64, ground: f64) -> bool {
        let r = at.norm();
        let up = at / r;
        let down = rising - v.dot(up);
        let weight = self.body.mu / (r * r) - sideways(v, up).norm_squared() / r;
        let over = BRAKE_SHARE * self.most - weight;
        let turning = off / TURNS_UP;
        let (then, fallen) = (down + weight * turning, (down + weight * turning / 2.0) * turning);
        over > 0.0 && fallen + then.max(0.0).powi(2) / (2.0 * over) < r - ground
    }

    /// The least share of full thrust that stops it no lower than `floor`,
    /// held against its speed; 1 if none does.
    fn share(&self, at: Vec3d, v: Vec3d, floor: f64) -> f64 {
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..THROTTLE_HALVINGS {
            let middle = (low + high) / 2.0;
            if self.stops_above(at, v, middle, floor) {
                high = middle;
            } else {
                low = middle;
            }
        }
        high
    }

    /// When a vessel that coasts from `s` has to begin, UT: not before it
    /// falls, if it still rises.
    fn begins(&self, s: &VesselState, floor: f64) -> f64 {
        let Some(orbit) = orbit_of(s) else { return s.ut };
        let rises = s.mass_velocity().dot(s.up()) > 0.0;
        let mut early = if rises { plan::next_apoapsis(s.body.mu, &orbit, s.ut).unwrap_or(s.ut) } else { s.ut };
        // Not up to the height: as soon as it falls.
        let Some(mut late) = kepler::radius_crossing(s.body.mu, &orbit, floor, false, early) else { return early };
        for _ in 0..COAST_HALVINGS {
            let middle = (early + late) / 2.0;
            let stops = kepler::state_at(s.body.mu, &orbit, middle).is_some_and(|(r, v)| {
                self.stops_above(Vec3d::new(r[0], r[1], r[2]), Vec3d::new(v[0], v[1], v[2]), BRAKE_SHARE, floor)
            });
            if stops {
                early = middle;
            } else {
                late = middle;
            }
        }
        early
    }
}

/// The orbit its centre of mass is on. One straight up or down has no
/// elements, and near it they are no good: it is given 1 m/s sideways, which
/// changes nothing that is read from it by as much as a second.
fn orbit_of(s: &VesselState) -> Option<OrbitalElements> {
    let (r, mut v) = (s.mass_position(), s.mass_velocity());
    if sideways(v, s.up()).norm() < 1.0 {
        let up = s.up();
        let any = if up.z.abs() < 0.5 { Vec3d::new(0.0, 0.0, 1.0) } else { Vec3d::new(1.0, 0.0, 0.0) };
        v = up * v.dot(up) + up.cross(any).normalize();
    }
    kepler::from_state(s.body.mu, [r.x, r.y, r.z], [v.x, v.y, v.z], s.ut)
}

/// How far from the body's centre the ground under it would hold its centre
/// of mass, were it upright, m.
fn standing(s: &VesselState) -> f64 {
    let forward = rotate(s.control, Vec3d::new(0.0, 0.0, 1.0));
    s.body.radius + s.ground + (s.centre_of_mass - s.foot).dot(forward)
}

/// Where a vessel standing up for a touch should be.
struct Course {
    /// From where it should touch to where it should be, m; its drift, m/s;
    /// the push aside, m/s², and how fast that grows, m/s³. All along the
    /// ground.
    offset: Vec3d,
    drift: Vec3d,
    push: Vec3d,
    growing: Vec3d,
}

/// The course to the touch ([`STAND`]), `to_touch` seconds before it.
fn standing_up(s: &VesselState, to_touch: f64) -> Course {
    let up = s.up();
    // The way the thrust leans with the vessel upright: in the control
    // point's axes, laid on the ground.
    let axis = |a| sideways(rotate(s.rotation, rotate(s.control, a)), up).normalize();
    let (x, y, forward) = (axis(Vec3d::new(1.0, 0.0, 0.0)), axis(Vec3d::new(0.0, 1.0, 0.0)), s.forward());
    let thrust = rotate(s.rotation, s.thrust);
    let along = thrust.dot(forward);
    let mut push = Vec3d::ZERO;
    if along > 0.0 {
        let c = |a| thrust.dot(rotate(s.rotation, rotate(s.control, a))) / along;
        push = (x * c(Vec3d::new(1.0, 0.0, 0.0)) + y * c(Vec3d::new(0.0, 1.0, 0.0))) * s.body.gravity(s.mass_position()).norm();
    }
    // Shares of the push, by the time left, and how fast they grow.
    let share = |t: f64| {
        let mut t = t;
        for (length, from, to) in [(STAND, 1.0, 1.0), (RIGHTING, 1.0, -COUNTER), (LEAD, -COUNTER, -COUNTER), (EASING, -COUNTER, 0.0)] {
            if t < length {
                return (from + (to - from) * t / length, (from - to) / length);
            }
            t -= length;
        }
        (0.0, 0.0)
    };
    let left = to_touch.clamp(0.0, COURSE);
    let h = left / COURSE_PARTS as f64;
    let (mut speed, mut gone) = (0.0, 0.0);
    for i in 0..COURSE_PARTS {
        let more = share((i as f64 + 0.5) * h).0 * h;
        gone += (speed + more / 2.0) * h;
        speed += more;
    }
    // Back from the touch, where the drift is none.
    let (now, growing) = share(to_touch);
    Course { offset: push * gone, drift: push * -speed, push: push * now, growing: push * growing }
}

impl Guidance {
    pub fn new(flight: Vec<Program>, limits: Limits) -> Guidance {
        let status = Status {
            program: 0,
            doing: Doing::Nothing,
            finished: false,
            fault: None,
            spent: false,
            height: 0.0,
            climbing: 0.0,
            sideways: 0.0,
            lean: 0.0,
            off_place: 0.0,
            touchdown: None,
        };
        let mut guidance = Guidance { flight, limits, status, running: None, last: None, lately: Vec::new(), aim: Aim::HandsOff, blind: 0, weak_since: None, dry_since: None };
        if !guidance.sensible() {
            guidance.fault(Fault::Program);
            guidance.blind = GIVEN_UP;
        }
        guidance
    }

    pub fn status(&self) -> &Status {
        &self.status
    }

    /// Whether every number asked for can be flown to.
    fn sensible(&self) -> bool {
        let l = &self.limits;
        let positive = |x: f64| x.is_finite() && x > 0.0;
        let real = |p: &Place| p.latitude.is_finite() && p.longitude.is_finite();
        [l.max_lean, l.climb_speed, l.descent_speed, l.sideways_speed, l.vertical_acceleration, l.final_height].into_iter().all(positive)
            && l.max_lean < TOPPLED
            && self.flight.iter().all(|p| match p {
                Program::Climb { height } => positive(*height),
                Program::Translate { to } => real(to),
                Program::Descend { speed, onto } => positive(*speed) && onto.as_ref().is_none_or(real),
                Program::Rest { seconds } => seconds.is_finite(),
                Program::Execute { maneuver: m, exhaust_velocity } => {
                    positive(*exhaust_velocity) && positive(m.size()) && m.ut.is_finite()
                }
                Program::Ascend { apoapsis, air, inclination } => {
                    positive(*apoapsis) && air.is_finite() && *air >= 0.0 && (0.0..=std::f64::consts::PI).contains(inclination)
                }
                Program::Brake { height } => positive(*height),
            })
    }

    fn fault(&mut self, fault: Fault) {
        self.status.fault.get_or_insert(fault);
    }

    /// Whether it has given up: hands off for good.
    fn given_up(&self) -> bool {
        self.blind == GIVEN_UP
    }

    fn give_up(&mut self) -> Aim {
        self.fault(Fault::State);
        self.blind = GIVEN_UP;
        self.running = None;
        self.status.spent = false;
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
        self.lately.push(*now);
        let old = self.lately.iter().take_while(|s| s.ut < now.ut - LATELY).count();
        self.lately.drain(..old);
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
                Program::Ascend { apoapsis, air, inclination } => self.ascend(now, acting, &mut run, apoapsis, air, inclination),
                Program::Brake { height } => self.brake(now, acting, &mut run, height),
            };
            self.running = Some(run);
            match aim {
                Some(aim) => {
                    if now.ut > run.due {
                        self.fault(Fault::Late);
                    }
                    self.check(&program, now, &aim);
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
        self.status.spent = false;
        self.status.off_place = 0.0;
        Aim::HandsOff
    }

    /// Whether there is the thrust the program's `aim` wants, and the faults
    /// of a vessel flown on its thrust.
    fn check(&mut self, program: &Program, now: &VesselState, aim: &Aim) {
        let dry = now.thrust == Vec3d::ZERO && matches!(aim, Aim::Thrust { newtons, .. } if *newtons > 0.0);
        self.dry_since = if dry { self.dry_since.or(Some(now.ut)) } else { None };
        self.status.spent = self.dry_since.is_some_and(|since| now.ut - since >= SPENT);
        let on_thrust = matches!(program, Program::Climb { .. } | Program::Translate { .. } | Program::Descend { .. });
        if on_thrust && now.thrust.norm() < now.mass * now.body.gravity(now.mass_position()).norm() {
            if now.ut - *self.weak_since.get_or_insert(now.ut) > LIGHTING {
                self.fault(Fault::Thrust);
            }
        } else if now.thrust != Vec3d::ZERO && self.running.and_then(|r| r.brake).is_some_and(|b| b.weak) {
            if now.ut - *self.weak_since.get_or_insert(now.ut) > LIGHTING {
                self.fault(Fault::Thrust);
            }
        } else {
            self.weak_since = None;
        }
        if !on_thrust && self.dry_since.is_some_and(|since| now.ut - since > STAGING) {
            self.fault(Fault::Thrust);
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
        let mut ascent = None;
        let mut brake = None;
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
            Program::Ascend { apoapsis, air, inclination } => {
                let at = now.mass_position();
                if apoapsis <= at.norm() || apoapsis <= now.body.radius + air {
                    return None;
                }
                ascent = Some(Ascent { normal: planes_over(at, inclination)[0], from: at.norm() - now.body.radius, turned_at: None, coasting: false });
                // Once round at the apoapsis: the coast up is less than half
                // of that, which leaves the rest for the climb.
                std::f64::consts::TAU * (apoapsis * apoapsis * apoapsis / now.body.mu).sqrt()
            }
            Program::Brake { height } => {
                let floor = standing(now) + height;
                let orbit = orbit_of(now)?;
                let leaving = !kepler::closed(&orbit) && now.mass_velocity().dot(now.up()) > 0.0;
                if kepler::periapsis(&orbit) > floor || leaving {
                    return None;
                }
                brake = Some(Braking { begins: now.ut, reckoned: f64::NEG_INFINITY, begun: false, standing: false, saving: false, weak: false });
                // Set as it begins: a coast is as long as it is.
                f64::INFINITY
            }
        };
        // A NaN here is never late.
        Some(Running { since: now.ut, due: now.ut + time, over, height, committed: false, landing: false, burn, ascent, brake })
    }

    /// The push that accelerates the vessel by `up_by` up and `along`
    /// sideways, against the turning ground, m/s²: its lift, and the rest of
    /// it, sideways.
    fn push(&self, s: &VesselState, up_by: f64, along: Vec3d) -> (f64, Vec3d) {
        let up = s.up();
        let r = s.mass_position();
        let spin = Vec3d::new(0.0, 0.0, s.body.spin);
        // The ground turns: standing still over it is a circle, and moving
        // over it is turned aside.
        let turning = spin.cross(spin.cross(r)) + spin.cross(s.ground_velocity()) * 2.0;
        let gravity = s.body.gravity(r);
        let push = up * up_by + along + turning - gravity;
        (push.dot(up).max(LEAST_LIFT * gravity.norm()), sideways(push, up))
    }

    /// The thrust that gives that push, within the lean there may be.
    fn thrust(&self, s: &VesselState, up_by: f64, along: Vec3d) -> Aim {
        let (lift, aside) = self.push(s, up_by, along);
        // The lean is the vessel's: its thrust may stand a little off it.
        let trim = if s.thrust == Vec3d::ZERO { 0.0 } else { angle(rotate(s.rotation, s.thrust), s.forward()) };
        let lean = (self.limits.max_lean * LEAN_SHARE - trim).max(0.0);
        let push = s.up() * lift + within(aside, lift * lean.tan());
        Aim::Thrust { direction: push.normalize(), newtons: s.mass * push.norm(), turning: Vec3d::ZERO }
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

    /// The sideways acceleration that takes it `left` (m, along the ground)
    /// and stops it there.
    fn over_point(&self, s: &VesselState, left: Vec3d) -> Vec3d {
        let l = &self.limits;
        let stop = 2.0 * STOP_SHARE * s.body.gravity(s.mass_position()).norm() * l.max_lean.tan() * left.norm();
        let wanted = within(left * PLACE_GAIN, stop.sqrt().min(l.sideways_speed));
        (wanted - sideways(s.ground_velocity(), s.up())) * DRIFT_GAIN
    }

    /// The same, to over `place`.
    fn over(&self, s: &VesselState, place: &Place) -> Vec3d {
        self.over_point(s, to_place(s, place))
    }

    fn climb(&mut self, now: &VesselState, acting: &VesselState, run: &Running, height: f64) -> Option<Aim> {
        self.status.doing = Doing::Climbing;
        self.status.off_place = to_place(now, &run.over).norm();
        if (height - self.status.height).abs() < AT_HEIGHT && self.status.climbing.abs() < STILL && self.status.sideways < STILL {
            return None;
        }
        let along = if acting.height() < CLEAR { Vec3d::ZERO } else { self.over(acting, &run.over) };
        Some(self.thrust(acting, self.climb_at(acting, self.to_height(acting, height)), along))
    }

    fn translate(&mut self, now: &VesselState, acting: &VesselState, run: &Running, to: Place) -> Option<Aim> {
        self.status.doing = Doing::Translating;
        self.status.off_place = to_place(now, &to).norm();
        if self.status.off_place < AT_PLACE && self.status.sideways < STILL && self.status.climbing.abs() < STILL {
            return None;
        }
        Some(self.thrust(acting, self.climb_at(acting, self.to_height(acting, run.height)), self.over(acting, &to)))
    }

    fn descend(&mut self, now: &VesselState, acting: &VesselState, run: &mut Running, speed: f64) -> Option<Aim> {
        let l = self.limits;
        self.status.off_place = to_place(now, &run.over).norm();
        if now.contact || (run.landing && self.struck(now, speed)) {
            self.status.touchdown = self.before_touch(now, run.since).map(|last| touchdown(&last, now, &run.over));
            return None;
        }
        let height = acting.height();
        let above = height - l.final_height;
        let brake = STOP_SHARE * l.vertical_acceleration;
        let fastest = l.descent_speed.max(speed);
        // Down to the final height at a speed it can slow from, then on; and
        // the time to the ground that way, but for a stretch at the fastest,
        // which is before anything that depends on it.
        let down_at = |height: f64| (speed * speed + 2.0 * brake * (height - l.final_height).max(0.0)).sqrt().min(fastest);
        let time_from = |height: f64| (down_at(height) - speed) / brake + height.min(l.final_height).max(0.0) / speed;
        let down = down_at(height);
        let to_touch = time_from(height);
        // Not steady yet, it goes to where the whole course is before it.
        let course = standing_up(acting, if run.committed { to_touch } else { COURSE });
        let astray = to_place(acting, &run.over) + course.offset;
        let drift = sideways(acting.ground_velocity(), acting.up()) - course.drift;
        let was = run.committed;
        run.committed = if was {
            run.landing || (astray.norm() < ASTRAY && drift.norm() < ASTRAY_DRIFT)
        } else {
            astray.norm() < AT_PLACE && drift.norm() < STEADY_DRIFT && now.angular_velocity.norm() < STEADY_TURN + now.body.spin.abs()
        };
        run.landing |= was && run.committed && above <= 0.0;
        if !was || !run.committed {
            let enough = |hold: &f64| time_from(*hold) >= COURSE || down_at(*hold) >= fastest;
            let hold = (0..400).map(|i| l.final_height + 0.25 * i as f64).find(enough).unwrap_or(l.final_height) + AT_HEIGHT;
            // What may begin the course is high enough for it.
            run.committed &= to_touch >= COURSE;
            if !run.committed {
                self.status.doing = if height > hold + 1.0 { Doing::Descending } else { Doing::Settling };
                let over = self.over_point(acting, astray);
                return Some(self.thrust(acting, self.climb_at(acting, self.to_height(acting, hold)), over));
            }
        }
        self.status.doing = if run.landing { Doing::Landing } else { Doing::Descending };
        let braking = if above > 0.0 && down < fastest { brake } else { 0.0 };
        // Close to the ground it only keeps to the drift, not to the place.
        let back = if to_touch < STAND + RIGHTING { Vec3d::ZERO } else { within(astray * PLACE_GAIN, ASTRAY_DRIFT) };
        let along = course.push + (back - drift) * DRIFT_GAIN;
        let mut aim = self.thrust(acting, self.climb_at(acting, -down) + braking, along);
        if let Aim::Thrust { turning, .. } = &mut aim {
            *turning = acting.up().cross(course.growing) / acting.body.gravity(acting.mass_position()).norm();
        }
        Some(aim)
    }

    /// The last state the ground had not yet touched, of this program: the
    /// one before the first of the last few steps in which the vessel's fall
    /// was slowed by more than its thrust would (the flag comes later than
    /// the touch), else the last that did not say contact.
    fn before_touch(&self, now: &VesselState, since: f64) -> Option<VesselState> {
        let seen: Vec<&VesselState> = self.lately.iter().filter(|s| s.ut >= since && !s.contact).collect();
        let slowed = |a: &VesselState, b: &VesselState| {
            let gained = b.ground_velocity().dot(b.up()) - a.ground_velocity().dot(a.up());
            gained > 1.5 * self.limits.vertical_acceleration * (b.ut - a.ut) + JOLT
        };
        let after = seen.iter().copied().skip(1).chain([now]);
        let first = seen.iter().copied().zip(after).find(|(a, b)| slowed(a, b)).map(|(a, _)| a);
        first.or(seen.last().copied()).copied()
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
            // A new stage has its own time for what is left. Thrust back
            // from a shorter gap is the same stage's.
            if self.status.spent && now.thrust != Vec3d::ZERO {
                let length = plan::burn_time(left.norm(), now.thrust.norm(), exhaust, now.mass).unwrap_or(0.0);
                run.due = run.due.max(now.ut + 2.0 * length + 60.0);
            }
            self.status.doing = Doing::Burning { left: burn.left.norm() };
        } else {
            let length = plan::burn_time(left.norm() / 2.0, now.thrust.norm(), exhaust, now.mass).unwrap_or(0.0);
            let burn_at = at - length;
            self.status.doing = Doing::Waiting { burn_at };
            if acting.ut < burn_at {
                return Some(Aim::Thrust { direction: burn.along, newtons: 0.0, turning: Vec3d::ZERO });
            }
            burn.started = true;
        }
        // Pointing elsewhere it holds its thrust; with none to hold, it goes
        // on wanting it, however it drifts, until the next stage is lit.
        let newtons = if acting.thrust == Vec3d::ZERO || angle(points(acting), burn.along) < BURN_OFF { acting.mass * left.dot(burn.along).max(0.0) / BURN_TAIL } else { 0.0 };
        Some(Aim::Thrust { direction: burn.along, newtons, turning: Vec3d::ZERO })
    }

    fn ascend(&mut self, now: &VesselState, acting: &VesselState, run: &mut Running, apoapsis: f64, air: f64, inclination: f64) -> Option<Aim> {
        self.status.off_place = 0.0;
        let ascent = run.ascent.as_mut()?;
        let altitude = |s: &VesselState| s.mass_position().norm() - s.body.radius;
        let clear = altitude(now) > air;
        // By the time this acts. In the air a coast is let sink half of the
        // way to the air's top before it is mended: little and often would
        // only fight the drag. Above it the rest is given.
        let short = short_of(acting, apoapsis);
        ascent.coasting = if ascent.coasting && !clear {
            short_of(acting, (apoapsis + acting.body.radius + air) / 2.0) <= 0.0
        } else {
            short <= BURN_DONE
        };
        if ascent.coasting && clear {
            return None;
        }
        self.status.doing = if ascent.coasting { Doing::Coasting } else { Doing::Ascending };

        let up = acting.up();
        let wind = acting.ground_velocity();
        let high = altitude(acting);
        if ascent.turned_at.is_none() && wind.norm() >= TURN_SPEED {
            ascent.turned_at = Some(high);
        }
        let direction = match ascent.turned_at {
            None => up,
            Some(from) => {
                let level = if air > 0.0 { LEVEL_AT * air } else { ascent.from + LEVEL_AT_AIRLESS * (apoapsis - acting.body.radius - ascent.from) };
                let share = if level > from { ((high - from) / (level - from)).clamp(0.0, 1.0) } else { 1.0 };
                let pitch = std::f64::consts::FRAC_PI_2 * (1.0 - share.powf(TURN_SHAPE));
                let wanted = along_plane(acting, inclination, ascent.normal) * pitch.cos() + up * pitch.sin();
                if air > 0.0 && high < THICK * air {
                    toward(wind, wanted, MOST_OFF_WIND)
                } else {
                    wanted
                }
            }
        };
        let newtons = if ascent.coasting { 0.0 } else { (acting.mass * short / BURN_TAIL).max(LEAST_CLIMB * acting.thrust.norm()) };
        Some(Aim::Thrust { direction, newtons, turning: Vec3d::ZERO })
    }

    fn brake(&mut self, now: &VesselState, acting: &VesselState, run: &mut Running, height: f64) -> Option<Aim> {
        self.status.off_place = 0.0;
        let brake = run.brake.as_mut()?;
        let (at, v, over, up) = (acting.mass_position(), acting.mass_velocity(), acting.ground_velocity(), acting.up());
        let ground = standing(acting);
        let floor = ground + height;
        let stopping = Stopping::of(acting, floor);
        let falling = over.dot(up) < 0.0;
        // Against the speed, once it falls: while it still rises, the way
        // that will be, for a push would only take it down.
        let back = up * over.dot(up).abs() - sideways(over, up);
        let direction = if back == Vec3d::ZERO { up } else { back.normalize() };
        brake.weak = stopping.most < acting.body.mu / (floor * floor);
        if now.thrust == Vec3d::ZERO {
            // Nothing to plan on, and nothing to wait for either: what is
            // next has to be lit for it.
            self.status.doing = Doing::Braking;
            return Some(Aim::Thrust { direction, newtons: acting.mass * acting.body.gravity(at).norm(), turning: Vec3d::ZERO });
        }
        // A new stage has its own time for what is left. Thrust back from a
        // shorter gap is the same stage's.
        let mut timed = self.status.spent;
        if !brake.begun {
            let slow = over.norm() <= stopping.slow;
            if (!falling && !slow) || stopping.stops_above(at, v, BRAKE_SHARE, floor) {
                if !(now.ut - brake.reckoned < RECKONED_EVERY) {
                    (brake.begins, brake.reckoned) = (stopping.begins(acting, floor), now.ut);
                }
                self.status.doing = Doing::Waiting { burn_at: brake.begins };
                return Some(Aim::Thrust { direction, newtons: 0.0, turning: Vec3d::ZERO });
            }
            brake.begun = true;
            timed = true;
        }
        if timed {
            // Twice as long as it takes with what is over the weight, and
            // the stop, and time to settle.
            let time = (over.norm() + stopping.fall((at.norm() - floor).max(0.0)).0) / stopping.slowing + 60.0;
            run.due = if run.due.is_finite() { run.due.max(now.ut + time) } else { now.ut + time };
        }
        self.status.doing = Doing::Braking;
        brake.standing |= over.norm() <= stopping.slow;
        if !brake.standing {
            let share = stopping.share(at, v, floor);
            if share < 1.0 || stopping.stops_above(at, v, 1.0, ground) {
                return Some(Aim::Thrust { direction, newtons: share * acting.thrust.norm(), turning: Vec3d::ZERO });
            }
            // Held up first, it has longer to lose its speed in: it stands
            // up now, and for good, so as not to go to and fro.
            (brake.standing, brake.saving) = (true, true);
        }
        let mut follows = 0.0;
        brake.saving &= over.norm() > stopping.slow;
        if brake.saving {
            // Ground that has been rising is taken to go on.
            let rising = self.lately.first().filter(|s| s.ut < now.ut).map_or(0.0, |s| (now.ground - s.ground) / (now.ut - s.ut)).max(0.0);
            brake.weak |= !stopping.catches(at, v, rising, angle(points(acting), up), ground);
            // It climbs with it, the more the nearer it is.
            follows = rising * ((floor - at.norm()) / height).clamp(0.0, 1.0);
        }
        // The way its thrust points without its steering, which is as ahead.
        let leans = angle(points(&VesselState { thrust: acting.thrust, ..*now }), now.up());
        let still = now.ground_velocity().norm() < BRAKED_SPEED && leans < self.limits.max_lean;
        let steady = now.angular_velocity.norm() < BRAKED_TURN;
        if still && steady && (now.height() - height).abs() < BRAKED_HEIGHT {
            return None;
        }
        let left = at.norm() - floor;
        let climbing = over.dot(up);
        let (speed, slowing) = if left > 0.0 {
            let (speed, slowing) = stopping.fall(left);
            (-speed, slowing)
        } else {
            // Its weight stops a climb.
            let stop = (2.0 * STOP_SHARE * acting.body.gravity(at).norm() * -left).sqrt();
            ((HEIGHT_GAIN * -left).min(stop), 0.0)
        };
        let up_by = CLIMB_GAIN * (speed + follows - climbing) + slowing;
        let (lift, aside) = self.push(acting, up_by, sideways(over, up) * -DRIFT_GAIN);
        // Holding it up comes first.
        let lift = lift.min(stopping.most);
        let push = up * lift + within(aside, (stopping.most * stopping.most - lift * lift).sqrt());
        Some(Aim::Thrust { direction: push.normalize(), newtons: acting.mass * push.norm(), turning: Vec3d::ZERO })
    }
}

/// The way its thrust points, or the vessel with none; inertial.
fn points(s: &VesselState) -> Vec3d {
    if s.thrust == Vec3d::ZERO {
        s.forward()
    } else {
        rotate(s.rotation, s.thrust)
    }
}

/// The way along the ground to push, unit: to a circle's speed in a plane of
/// `inclination`, and to none across it, which takes out what the turning
/// body gave the vessel that way. The plane is the one over where the vessel
/// is now, for it drifts from the one it began in; of the two there, the one
/// nearer to that (`began`), so that it goes on over the plane's highest
/// latitude and down the other side.
fn along_plane(s: &VesselState, inclination: f64, began: Vec3d) -> Vec3d {
    let (r, v) = (s.mass_position(), s.mass_velocity());
    let [north, south] = planes_over(r, inclination);
    let normal = if north.dot(began) >= south.dot(began) { north } else { south };
    let along = normal.cross(s.up());
    let circle = (s.body.mu / r.norm()).sqrt();
    let more = (circle - v.dot(along)).max(LEAST_ALONG * circle);
    (along * more - normal * (ACROSS_FIRST * v.dot(normal))).normalize()
}

/// `to`, or as far that way as `most` (rad) from `from`; unit.
fn toward(from: Vec3d, to: Vec3d, most: f64) -> Vec3d {
    let off = angle(from, to);
    if off <= most {
        return to.normalize();
    }
    let from = from.normalize();
    from * most.cos() + sideways(to, from).normalize() * most.sin()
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
