//! A flight: the programs it is made of, what flies them, and what can be
//! read of it.

use nova_sim::Vec3d;

use crate::guidance::Guidance;
use crate::pilot::Pilot;
use crate::plan::Maneuver;
use crate::state::{Body, VesselState};

/// A place on a body's ground, turning with it. Rad; latitude north
/// positive, longitude east positive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub latitude: f64,
    pub longitude: f64,
}

impl Place {
    /// The direction from the body's centre to it at `ut`, inertial, unit.
    pub fn direction(&self, body: &Body, ut: f64) -> Vec3d {
        let around = self.longitude + body.angle_at_zero + body.spin * ut;
        let (sa, ca) = around.sin_cos();
        let (sl, cl) = self.latitude.sin_cos();
        Vec3d::new(cl * ca, cl * sa, sl)
    }

    /// The place under `position` (inertial) at `ut`.
    pub fn under(body: &Body, position: Vec3d, ut: f64) -> Place {
        let around = position.y.atan2(position.x) - body.angle_at_zero - body.spin * ut;
        let turn = std::f64::consts::TAU;
        Place { latitude: position.z.atan2(position.x.hypot(position.y)), longitude: (around + turn / 2.0).rem_euclid(turn) - turn / 2.0 }
    }

    /// The place `east` and `north` of this one, m along the surface of
    /// `radius`; for distances small beside it.
    pub fn offset(&self, radius: f64, east: f64, north: f64) -> Place {
        Place { latitude: self.latitude + north / radius, longitude: self.longitude + east / (radius * self.latitude.cos()) }
    }
}

/// One thing to do. A flight is a list of them, each begun when the one
/// before it is done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Program {
    /// Go straight up (or down) to `height` over the place it began above.
    /// Done within half a metre of it and nearly still. Off the ground it
    /// rises upright; it steers once clear.
    Climb { height: f64 },
    /// Go to over `to` at the height it began at (above the ground under
    /// the vessel, so it follows the ground), by leaning. Done within half
    /// a metre and nearly still.
    Translate { to: Place },
    /// Come down and touch at `speed` (m/s, down), upright, without
    /// drifting, over `onto` (the place it began above if none): quickly at
    /// first, and at `speed` for the last [`Limits::final_height`], which it
    /// does not enter until it is steady over the place. At contact the
    /// command is [`Command::HANDS_OFF`] from that step on, and it is done.
    ///
    /// A vessel whose thrust does not stand along its axis hangs at a lean;
    /// for the touch it is stood upright, over the last second and a half.
    ///
    /// The descent is at a steady speed when it touches, so the thrust is
    /// the weight or less (the ground slows it, and it gives way): a contact
    /// flag that comes a few steps late does no harm.
    ///
    /// Contact ends it wherever it comes, a glancing one included. In the
    /// last metres it also ends when the vessel loses half its speed at
    /// once: a touch that came and went between two steps.
    Descend { speed: f64, onto: Option<Place> },
    /// Hands off for `seconds`: between a touchdown and the next climb.
    Rest { seconds: f64 },
    /// Execute `maneuver` on the orbit the vessel is on when the program
    /// begins: point along it, wait, burn centred on its time, cut off when
    /// its change of velocity has been given. `exhaust_velocity` (m/s, isp
    /// times 9.80665) is that of the engines that will burn. Its status says
    /// when the burn starts, so that the caller may warp there. A stage that
    /// runs dry meanwhile ([`Status::spent`]) is no end to it: the next one
    /// gives what is left, off the maneuver's centre by what its thrust
    /// differs.
    Execute { maneuver: Maneuver, exhaust_velocity: f64 },
    /// From the ground to a coast that rises to `apoapsis` (m from the
    /// body's centre), above the body's `air` (its depth, m above
    /// [`Body::radius`]; 0 for none), in the plane of `inclination` (rad, 0
    /// to pi; past a right angle against the body's turning). It does not
    /// circularise: that is a maneuver to plan at the apoapsis and
    /// [`Program::Execute`].
    ///
    /// Straight up to 60 m/s, then over: the pitch falls with the altitude,
    /// quickly at first, from upright to level at 0.65 of the air's depth.
    /// In the lower half of the air the thrust stays within 5° of the
    /// velocity against it. With no air there is nothing to climb out of but
    /// the ground's own relief: it is level a tenth of the way up from where
    /// it began to the apoapsis, and turns as fast as the pitch asks.
    ///
    /// The engine is cut at the apoapsis; what the air then takes from it is
    /// given back once above the air (sooner if it might not get there).
    /// Done when that is reached and the vessel is above the air.
    ///
    /// The plane is the one over the place it begins at, on its northward
    /// way. Where none so flat passes over it, it is the flattest that does.
    Ascend { apoapsis: f64, air: f64, inclination: f64 },
    /// From a path that meets the ground, such as a deorbit burn leaves, to
    /// a hover `height` m over it. For a body with no air: drag is not
    /// reckoned with. It coasts with its engine toward the way it goes
    /// ([`Doing::Waiting`] says until when, so that the caller may warp near
    /// there), brakes against its speed over the turning ground, and stands
    /// up over the last seconds. Done within 5 m of the height, slower than
    /// 0.5 m/s, hardly turning and leaning no more than
    /// [`Limits::max_lean`], for a
    /// [`Program::Translate`] or [`Program::Descend`] to go on from. The
    /// limits' speeds and accelerations do not hold it.
    ///
    /// The braking begins as late as 0.8 of full thrust allows, by the
    /// thrust and mass of that moment; from then on the throttle is what
    /// ends it at the height, up to full. The vessel grows lighter as it
    /// burns, so what is left in hand only grows.
    ///
    /// **It knows the ground beneath it and none of what is ahead.** Its
    /// path only goes down, to `height` over the ground it has beneath it,
    /// so it clears whatever rises by less than `height` above any ground it
    /// has crossed before it. It may hit what rises by more: ask for a
    /// height above the relief along the way, valleys counted.
    ///
    /// Where full thrust against the speed would no longer stop it above the
    /// ground (it begins late, the next stage is weaker, the ground rises
    /// faster than it can follow), it stands up early instead, for good: it
    /// holds itself up first, climbing with ground that rises, and gives
    /// what thrust is left to its speed sideways. That costs more, and the
    /// path may then pass lower over the ground than is said above.
    ///
    /// The engines are a [`Fault::Thrust`] when for a second they have been
    /// too weak to hold the vessel up at the end, or, standing up early, not
    /// sure to stop its fall before the ground: with 0.8 of their thrust,
    /// and the ground going on rising as it does. So it means that this may
    /// not end well. A vessel that leaves the plan with thrust to spare has
    /// no fault; one that had it keeps it, though it is saved in the end.
    ///
    /// A stage that runs dry is said to be ([`Status::spent`]), and the next
    /// one brakes on.
    Brake { height: f64 },
}

/// What a flight keeps within.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The most the vessel leans to move sideways, rad.
    pub max_lean: f64,
    /// m/s.
    pub climb_speed: f64,
    pub descent_speed: f64,
    pub sideways_speed: f64,
    /// The most it speeds up or slows down along the vertical, m/s².
    pub vertical_acceleration: f64,
    /// The height a descent goes at its touchdown speed from, m.
    pub final_height: f64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            max_lean: 5f64.to_radians(),
            climb_speed: 10.0,
            descent_speed: 10.0,
            sideways_speed: 10.0,
            vertical_acceleration: 2.0,
            final_height: 2.0,
        }
    }
}

/// What guidance wants of the vessel: where its thrust should point and how
/// much there should be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aim {
    /// Nothing: the engine cut, nobody turning it.
    HandsOff,
    /// Thrust (N, along `direction`, a unit inertial vector). With none, the
    /// vessel is still turned to point there. `turning` is how fast the
    /// direction is meant to turn just then (rad/s, inertial, right-handed),
    /// where that is known beforehand; zero where it only answers errors.
    Thrust { direction: Vec3d, newtons: f64, turning: Vec3d },
}

/// The player's stick and throttle, as `ControlSample` has them: held until
/// the next command.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Command {
    /// -1..1 about the control axes +X, +Y, +Z: a share of the vessel's
    /// authority that way (CTL-6).
    pub pitch: f64,
    pub yaw: f64,
    pub roll: f64,
    /// -1..1 along them. The pilot translates by leaning: always 0 now.
    pub x: f64,
    pub y: f64,
    pub z: f64,
    /// 0..1.
    pub throttle: f64,
}

impl Command {
    /// The engine cut and the stick let go, exactly.
    pub const HANDS_OFF: Command = Command { pitch: 0.0, yaw: 0.0, roll: 0.0, x: 0.0, y: 0.0, z: 0.0, throttle: 0.0 };
}

/// What the running program is at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Doing {
    /// No state has been seen yet.
    Nothing,
    Climbing,
    Translating,
    /// Coming down to [`Limits::final_height`].
    Descending,
    /// Held just above the final height until steady over the place.
    Settling,
    /// The last metres, at the touchdown speed.
    Landing,
    Resting,
    /// Pointing along a maneuver, or against the speed to brake from, and
    /// waiting; the burn starts at this UT. A braking's, never before the
    /// vessel falls, is worked out again every second, over the ground then
    /// beneath the vessel: higher ground ahead makes it earlier.
    Waiting { burn_at: f64 },
    /// Burning; this much change of velocity is left, m/s.
    Burning { left: f64 },
    /// Climbing under thrust to an ascent's apoapsis.
    Ascending,
    /// Its apoapsis reached, rising out of the air with the engine cut.
    Coasting,
    /// Braking to a hover.
    Braking,
    /// Every program is done.
    Finished,
}

/// Why a flight is not going as asked. The first is kept; what the vessel
/// does after it is said at each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    /// The state was not usable (a number that is not one, no mass) for a
    /// second, or time ran backwards (another timeline). Hands off, for
    /// good: it flies blind. A shorter spell repeats the last command.
    State,
    /// The engines cannot hold the vessel up (none lit, none left), or may
    /// not stop a braking's fall before the ground; or, in an ascent, a maneuver or a braking,
    /// there has been no thrust for the 5 s a caller has to stage in. The
    /// guidance goes on, with what thrust there is.
    Thrust,
    /// It leans past 45° in a program flown on its thrust. The guidance goes
    /// on trying to right it.
    Toppling,
    /// The program is not done in the time it could reasonably take. The
    /// guidance goes on with it.
    Late,
    /// The flight asks for something that cannot be flown to: a speed that is
    /// not positive, a place that is not a number, a limit of nothing. It is
    /// refused whole, from the start: hands off.
    Program,
    /// The maneuver cannot be flown from where the vessel is: its time has
    /// passed, or there is no orbit to make it on. Or an ascent's apoapsis
    /// is below the vessel or inside the air, or the path a braking is to
    /// begin from does not come down to its height. The program is skipped.
    Maneuver,
}

/// How a descent met the ground: the last state the ground had not yet
/// changed, which may be some steps before the first that says contact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touchdown {
    /// Its UT, and that of the first step that said contact.
    pub ut: f64,
    pub contact_ut: f64,
    /// Down, m/s, against the turning ground, the centre of mass's.
    pub down: f64,
    /// Sideways, m/s, of the centre of mass and of the foot.
    pub sideways: f64,
    pub foot_sideways: f64,
    /// rad, of the control point's forward axis from up.
    pub lean: f64,
    /// rad/s.
    pub turn_rate: f64,
    /// m, from the place it was to land on.
    pub off_place: f64,
    /// The foot's height by the state's own `ground`, m: how wrong that was,
    /// or how far it fell between the two steps.
    pub height: f64,
}

/// What can be read of a flight, after each step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Status {
    /// The index of the program running; the count of them when finished.
    pub program: usize,
    pub doing: Doing,
    /// Every program is done; the command is hands off (after a maneuver or
    /// a climb too: end a flight on something that can be let go).
    pub finished: bool,
    /// The first thing that went wrong. The caller decides whether to stop.
    pub fault: Option<Fault>,
    /// Thrust has been wanted for 0.3 s and there is none: time to stage. It
    /// is said until a state shows thrust again, however the vessel turns
    /// meanwhile, or there is nothing left to give; so for some steps after
    /// the caller has staged: stage once, and wait for it to clear before
    /// staging again.
    pub spent: bool,
    /// The foot's, m.
    pub height: f64,
    /// Against the turning ground, m/s; up positive.
    pub climbing: f64,
    pub sideways: f64,
    /// rad.
    pub lean: f64,
    /// m along the ground from the place the program is flying to or
    /// holding over; 0 for one that has none.
    pub off_place: f64,
    /// The last landing of this flight.
    pub touchdown: Option<Touchdown>,
}

/// Guidance and pilot together: a flight flown by stick and throttle.
#[derive(Clone, Debug)]
pub struct Autopilot {
    guidance: Guidance,
    pilot: Pilot,
    /// The last state's UT and the command it got.
    last: Option<(f64, Command)>,
}

impl Autopilot {
    pub fn new(flight: Vec<Program>, limits: Limits) -> Autopilot {
        Autopilot { guidance: Guidance::new(flight, limits), pilot: Pilot::new(), last: None }
    }

    /// The command for `state`. `delay` is how long after `state.ut` it
    /// acts, s: the snapshot's age and the input's lead together. The server
    /// applies the input for a tick in the step that ends in it: for the
    /// k-th tick after the state's that is k - 1 ticks, and nothing in
    /// lockstep, whose input is for the next. Give the best estimate at each step; it may vary.
    ///
    /// Steps may come at any rate, evenly or not. The same state again (the
    /// same UT) gives the same command again and changes nothing. The
    /// command holds until the next.
    pub fn step(&mut self, state: &VesselState, delay: f64) -> Command {
        if self.last.is_some_and(|(ut, _)| ut == state.ut) {
            return self.last.map_or(Command::HANDS_OFF, |(_, c)| c);
        }
        let command = if state.usable() {
            let acting = self.pilot.ahead(state, delay);
            let aim = self.guidance.step(state, &acting);
            self.pilot.fly(&acting, &aim)
        } else {
            // Nothing to steer by: the last command, until it has been too
            // long.
            match self.guidance.step(state, state) {
                Aim::HandsOff => Command::HANDS_OFF,
                Aim::Thrust { .. } => self.last.map_or(Command::HANDS_OFF, |(_, c)| c),
            }
        };
        self.last = Some((state.ut, command));
        command
    }

    /// How the flight stands, as of the last step.
    pub fn status(&self) -> &Status {
        self.guidance.status()
    }
}
