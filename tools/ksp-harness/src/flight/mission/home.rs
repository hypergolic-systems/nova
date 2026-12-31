//! Off the Mun and home: [`back`], up to a low orbit there and out of it onto
//! a path that comes down into Kerbin's air, and [`home`], through the air
//! and down under the parachute.
//!
//! [`Program::Ascend`] looks at no ground ahead, so the way up is flown
//! beforehand ([`approach::way_up`]) over the ground there is, and sent the
//! first way round that is clear. Any will do for the way home: every plane
//! holds the direction to leave in.
//!
//! The pod is let go above the air with its engine side first, the way it
//! has come. The lander is then ahead of it, and heavier for its size: the
//! air takes it farther ahead still, and it never comes up on the pod from
//! behind. What becomes of it is nobody's loss: its parts left the vessel in
//! a separation the stage was fired for, and by that alone are they counted
//! as staged ([`super::judge::whole`]). Whatever leaves the pod itself, the
//! parachute too, does so for another reason, or in none.

use super::approach::{self, Lander};
use super::ascent::left;
use super::judge::{self, Aboard, Opening};
use super::orbit::{self, burn, cost, no_plan, AGREES, TURN_S, WORTH_CORRECTING};
use super::phase::Phase;
use super::turn::{self, Kind};
use super::{Mission, STEADY_TURN};
use crate::scenario::{Report, Scenario};
use anyhow::{anyhow, bail, Context, Result};
use nova_autopilot::moon::{self, Crossing};
use nova_autopilot::plan::{self, Maneuver};
use nova_autopilot::{Body, Command, Limits, Place, Program, Vec3d, VesselState};
use nova_proto::topics::{self as tp, TopicKind};
use nova_proto::{control as cp, realtime as rp};
use nova_server::catalog::{ParachuteDef, G0};
use nova_server::crafts::MUN_ROCKET;
use nova_server::trajectory;
use nova_server::world::atmosphere_depth;
use nova_sim::kepler;
use nova_sim::orbit::OrbitalElements;
use std::cell::Cell;
use std::time::Instant;

pub const ALL: &[Scenario] = &[Scenario {
    name: "mission/mun",
    // As `mission/landing`, whose landing it flies.
    blocked_by: Some(284),
    about: "the whole mission, from the pad to the Mun and home: down under the parachute with its pilot; and beside it the same way home turned round Kerbin to where the ground is of the other kind, so that one is on land and one in the sea",
    ..Scenario::mission(|m| {
        m.to_pad(MUN_ROCKET)?;
        super::ascent::ascent(m)?;
        super::orbit::transfer(m)?;
        super::orbit::capture(m)?;
        super::landing::landing(m)?;
        super::landing::stay(m)?;
        back(m)?;
        let on = down(m)?;
        m.report.step("--- the mission is over");
        let other = further_round(m, &on)?;
        let both = [on.situation, other.situation];
        m.report.judge(both.contains(&tp::Situation::Landed) && both.contains(&tp::Situation::Splashed), format!("of the two ways home one is on land and one in the sea: {both:?}"));
        Ok(())
    })
}];

/// How far up the orbit of the Mun is, m: clear of its ground, which nowhere
/// rises more than 12 km (`nova-terrain`'s recipe), and low, where the burn
/// for home does most.
const UP: f64 = 20_000.0;
/// One way up is this far round from the next, degrees. Of the ways round
/// there are, a program goes the northern half, east through north to west.
const TRIES: usize = 12;
const APART: f64 = 180.0 / TRIES as f64;
/// The legs are drawn in this far up, m: clear of the ground whatever they
/// do, and before the vessel is fast enough to turn.
const LEGS_IN_AT: f64 = 50.0;
/// The most of the vessel's height that the ground may take up on the way as
/// it is flown. It was chosen for half at most; of the half left over the
/// vessel may lose half by flying lower.
const RISES: f64 = 0.75;
/// The lowest point of the way home, m over Kerbin's sea: in air that takes
/// the pod's speed in one pass, at a load its pilot can bear, and high enough
/// that a canopy opened too soon would live
/// (docs/superpowers/specs/2026-12-30-mun-mission-design.md, The parachutes).
const HOME: f64 = 30_000.0;
/// What the rocket's plan counts on, m/s
/// (docs/superpowers/plans/2026-12-30-mun-mission.md): 720 to orbit and 280
/// home.
const BUDGET: f64 = 1_000.0;

/// The pod is let go this long before the air, s. Its decoupler pushes each
/// with 1000 N s, a tonne and some two: they part at 1.5 m/s and are hundreds
/// of metres apart there ([`judge::parted`]), many times their length; and
/// the pod's battery, which nothing charges any more, runs its avionics for
/// 3.3 hours.
const ALONE_S: f64 = 300.0;
/// It is let go pointing this near the way it has come, rad.
const POINTS: f64 = 2.0 * std::f64::consts::PI / 180.0;
/// Falling with nothing to push it, it is this near where its path has it, m:
/// half a second of its way as it comes to the air. The physics it flies in
/// before and after a warp steps it some metres off in as many seconds as
/// that lasts. And it is as near as fast as would take it no farther off in
/// the time it has fallen so, or is yet to.
const ON_PATH: f64 = 1_000.0;
/// The load on the pilot is under this, g. The design has a pod like this
/// one, aimed as low, live through about 10 with its canopy armed in space
/// (docs/superpowers/specs/2026-12-30-mun-mission-design.md, The
/// parachutes); armed later, as here, it meets less.
const BEARS: f64 = 10.0;
/// The parachute is armed under this speed through the air, m/s: the plan's
/// figure (docs/superpowers/plans/2026-12-30-mun-mission.md, Task 10). The
/// air presses with the 20 kPa that tear it off at this speed where it is
/// denser than 0.64 kg/m³, under 5 km. On the pod's blunt end alone, 1.2 m²,
/// that is more than twice its weight: a pod so low has long slowed to where
/// the two are equal, unless it came in far steeper than it is aimed.
const ARMED_UNDER: f64 = 250.0;
/// From the air's edge to the ground, s, at most: three minutes through the
/// upper air, five from 18 km under a reefed canopy, two from 1 km under the
/// whole of it, and as long again. One that is not down by then went out of
/// the air again, or hangs in it.
const DOWN_WITHIN_S: f64 = 1_200.0;
/// The fastest it may touch, m/s. The canopy brings its rated tonne down at 8
/// at the sea, and this pod, a little over that, at 10 where the air has
/// thinned to two thirds, 3.4 km up. The pod breaks at 14. On ground higher
/// than that a touch faster than this says that the way home ends where its
/// canopy is too small for it, though all of it worked: that is no way home to
/// fly, and fails as it should.
const TOUCHES_UNDER: f64 = 10.0;

pub fn back(m: &mut Mission) -> Result<()> {
    m.begin(Phase::Return)?;
    let before = left(m)?;
    let (mun, kerbin) = (orbit::mun(m)?, orbit::body(m, "Kerbin")?);
    let (body, moon, radius) = (Body::of(&mun), orbit::as_moon(&mun)?, mun.radius + UP);

    let s = m.state()?;
    let (from, stood) = (Place::under(&body, s.mass_position(), s.ut), s.ground);
    let foot = m.foot.context("its foot was not measured")?;
    let ship = Lander { mass: s.mass, thrust: s.thrust.norm(), exhaust_velocity: m.rated_exhaust_velocity()?, stands: s.centre_of_mass.z - foot.z };
    // East first: the ground's own way round is speed it need not make.
    let (mut passed_over, mut found) = (Vec::new(), None);
    for k in 0..=TRIES {
        let inclination = (k as f64 * APART).to_radians();
        match approach::way_up(&body, from, s.ut, &ship, radius, inclination, |p| m.ground(&mun, p)) {
            Ok(way) if way.is_clear() => {
                found = Some((inclination, way));
                break;
            }
            Ok(way) => passed_over.push(format!("{:.0} degrees: the ground takes up {:.0} % of its height", k as f64 * APART, way.rises * 100.0)),
            Err(why) => passed_over.push(format!("{:.0} degrees: {why}", k as f64 * APART)),
        }
    }
    let Some((inclination, planned)) = found else {
        bail!("there is no way up that is clear of the ground: {}", passed_over.join("; "));
    };
    m.report.metric("way_up_passed_over", passed_over.join("; "));
    m.report.metric("way_up_planned", format!("inclined {:.0} degrees, {:.0} m/s in {:.0} s; the ground takes up {:.0} % of its height at most", inclination.to_degrees(), planned.cost, planned.cut - s.ut, planned.rises * 100.0));

    let most = Cell::new(0.0f64);
    let watch = |s: &VesselState| most.set(most.get().max(approach::share_risen(s, stood)));
    let climb = || vec![Program::Ascend { apoapsis: radius, air: 0.0, inclination }];
    m.fly_until(climb(), Limits::default(), |s| {
        watch(s);
        s.height() > LEGS_IN_AT
    })?;
    m.set_legs(false)?;
    m.foot = Some(m.shaped_foot()?);
    m.fly_until(climb(), Limits::default(), |s| {
        watch(s);
        false
    })?;
    let took = before.iter().sum::<f64>() - left(m)?.iter().sum::<f64>();
    m.report.metric("way_up", format!("{took:.0} m/s to {:.1} s, {:.1} km up", m.ut()?, m.state()?.height() / 1e3));
    m.report.judge(most.get() <= RISES, format!("the ground under the climb took up {:.0} % of the vessel's height over where it stood, at most {:.0}", most.get() * 100.0, RISES * 100.0));

    // Round at the top.
    let (_, up) = m.orbit()?;
    let top = plan::next_apoapsis(mun.mu, &up, m.ut()?).map_err(no_plan("top of the climb"))?;
    burn(m, plan::circularise(mun.mu, &up, top).map_err(no_plan("way round"))?)?;
    let (at, round) = m.orbit()?;
    // As far off as the orbit of the capture may be, and for its reasons.
    let (ok, what) = judge::orbit((at, &round), &judge::Asked { body: mun.id.0, periapsis: radius, apoapsis: radius, within: orbit::WITHIN, plane: None });
    m.report.judge(ok, what);
    let legs = m.legs()?;
    m.report.judge(!legs.is_empty() && legs.iter().all(|l| l.state() == tp::LegState::Folded), format!("its {} legs are folded", legs.len()));

    // Nearer the way chosen than the next one there was: the ground was looked
    // at under this one.
    let (ok, what) = judge::went_round(&round, inclination, from.latitude, APART.to_radians() / 2.0);
    m.report.judge(ok, what);

    // Home.
    let leave = moon::from_moon(kerbin.mu, &round, &moon, kerbin.radius + HOME, m.ut()? + TURN_S).map_err(no_plan("burn for home"))?;
    let planned = leave.after(mun.mu, &round).context("no path after the burn")?;
    m.report.metric("leave_m_s", format!("{:.1} at {:.1} s", leave.size(), leave.ut));
    let burns = burn(m, leave)?;
    let (_, now) = m.orbit()?;
    let r = kepler::distance_at(mun.mu, &round, leave.ut).context("no such orbit")?;
    let (ok, what) = orbit::fell_short(orbit::slower(mun.mu, &planned, &now, r), orbit::spread_loss(&burns, leave.ut, kepler::mean_motion(mun.mu, &round)));
    m.report.judge(ok, what);
    let there = orbit::compare(m, &moon, Crossing::OutOf, &kerbin, "after the burn for home")?.context("the server's path does not come to Kerbin")?;
    orbit::cross(m, &there, &kerbin)?;

    // Once, on Kerbin's side, where it is one conic to the air.
    let lowest = |m: &Mission| -> Result<f64> { Ok(kepler::periapsis(&m.orbit()?.1) - kerbin.radius) };
    let off = lowest(m)? - HOME;
    let mut within = WORTH_CORRECTING;
    if off.abs() <= WORTH_CORRECTING {
        m.report.metric("home_correction_m_s", format!("none: the periapsis is off by {off:.0} m"));
    } else {
        let (_, on) = m.orbit()?;
        let fix = plan::correct_periapsis(kerbin.mu, &on, kerbin.radius + HOME, m.ut()? + TURN_S).map_err(no_plan("correction"))?;
        m.report.metric("home_correction_m_s", format!("{:.2} at {:.1} s, for {off:.0} m", fix.size(), fix.ut));
        burn(m, fix)?;
        // Its burn is cut to 0.02 m/s, and a m/s there moves the periapsis by
        // 7 km (twice its radius over the speed across, 185 m/s): a seventh
        // of this.
        within = AGREES;
    }
    let off = lowest(m)? - HOME;
    m.report.judge(off.abs() <= within, format!("the way home comes to {:.0} km over Kerbin within {:.1} km: off by {off:.0} m", HOME / 1e3, within / 1e3));
    cost(m, &before, BUDGET)?;
    m.held()
}

pub fn home(m: &mut Mission) -> Result<()> {
    down(m).map(drop)
}

/// The parachute of the pod, by the server's account.
#[derive(Clone, Copy, Debug)]
struct Canopy {
    state: cp::ChuteState,
    /// Of its whole drag, 0 to 1.
    share: f64,
    /// When this opening began, UT.
    since: f64,
}

impl Canopy {
    fn of(o: &cp::PartOutput, ut: f64) -> Canopy {
        let share = o.chute.as_ref().map_or(0.0, |r| (r.value + r.rate * (ut - r.ut)).clamp(0.0, 1.0));
        Canopy { state: o.chute_state(), share, since: o.chute.as_ref().map_or(ut, |r| r.ut) }
    }

    fn open(&self) -> bool {
        self.state == cp::ChuteState::Full && self.share >= 1.0
    }
}

fn canopy(m: &Mission, part: u32) -> Result<Canopy> {
    let o = m.flown.client.outputs.get(&part).context("the server says nothing of the parachute")?;
    Ok(Canopy::of(o, m.ut()?))
}

/// What the way down was like for the pod.
#[derive(Default)]
struct Ride {
    /// The most it felt, g, how fast it went then, m/s, and how far its nose
    /// was from the way it had come, degrees.
    g: (f64, f64, f64),
    /// The most the air pressed on it, Pa, and how high that was, m.
    pressure: (f64, f64),
    /// The fastest it turned, rad/s.
    turned: f64,
}

impl Ride {
    fn see(&mut self, s: &VesselState, motion: &rp::VesselMotion) {
        let v = s.ground_velocity();
        let a = motion.acceleration.as_ref().map_or(Vec3d::ZERO, |a| Vec3d::new(a.x.into(), a.y.into(), a.z.into()));
        let felt = (a - s.body.gravity(s.mass_position())).norm() / G0;
        if felt > self.g.0 {
            self.g = (felt, v.norm(), backward(s));
        }
        let pressure = pressure(s, motion);
        if pressure > self.pressure.0 {
            self.pressure = (pressure, s.mass_position().norm() - s.body.radius);
        }
        self.turned = self.turned.max(s.angular_velocity.norm());
    }
}

/// How far the vessel's nose is from the way it has come, degrees.
fn backward(s: &VesselState) -> f64 {
    let back = s.ground_velocity().normalize() * -1.0;
    s.forward().cross(back).norm().atan2(s.forward().dot(back)).to_degrees()
}

/// The dynamic pressure of the air on it, Pa.
fn pressure(s: &VesselState, motion: &rp::VesselMotion) -> f64 {
    0.5 * f64::from(motion.air_density) * s.ground_velocity().norm_squared()
}

/// How a way home ended.
struct Down {
    situation: tp::Situation,
    at: Place,
    /// How far from there the same way turned round Kerbin is allowed to end,
    /// m ([`strays`]).
    strays: f64,
    /// The path the phase began on, and when it did and came to the air.
    path: OrbitalElements,
    falls: (f64, f64),
    /// The highest ground to look for one on, m over the sea ([`highest`]).
    highest: f64,
}

/// How far apart two ways home are allowed to end that are one path but for a
/// turn about the axis, m, after `way` m through the air, come into at `slope`
/// rad below level. Each may lie [`ON_PATH`] off its path, and one that much higher or
/// lower meets the same air farther on or sooner, by that over the slope's
/// sine. And each pod is let go pointing within [`POINTS`] of the way it has
/// come, and is not held after: the air's force on it, which acts along all
/// the way there, is turned aside by no more than its nose is.
///
/// An allowance, and no bound: the slope is the one at the air's edge, and a
/// way flattens on through the air, so one a whole [`ON_PATH`] too high may
/// end several times farther on than this has it. Two ways flown from one
/// save are metres off their paths, not that.
fn strays(way: f64, slope: f64) -> f64 {
    2.0 * (way * POINTS.tan() + ON_PATH / slope.sin())
}

/// How fast a pod of `mass` kg hangs under its whole canopy, m/s, in air of
/// `density` kg/m³.
fn hangs(mass: f64, chute: &ParachuteDef, gravity: f64, density: f64) -> f64 {
    (2.0 * mass * gravity / (density * chute.canopy_area_m2 * chute.drag_coefficient)).sqrt()
}

/// The highest ground such a pod touches with room under [`TOUCHES_UNDER`],
/// m over the sea: where thinner air has taken half of the room there is at
/// the sea, to 100 m. The other half is for what a canopy at its steady speed
/// leaves out. Below 0 there is none.
fn highest(hangs: impl Fn(f64) -> f64) -> f64 {
    let most = (hangs(0.0) + TOUCHES_UNDER) / 2.0;
    (0..).map(|i| f64::from(i) * 100.0).take_while(|h| hangs(*h) <= most.min(TOUCHES_UNDER)).last().unwrap_or(-1.0)
}

/// How often the way home is looked at against the Mun's, of its time to the
/// air. In a fall of five hours that is every 10 s, in which Kerbin's pull
/// out where the Mun is, 0.03 m/s², bends its way by less than a metre.
const LOOKS: usize = 2_000;

/// The phase [`Phase::Home`], and how it ended.
fn down(m: &mut Mission) -> Result<Down> {
    m.begin(Phase::Home)?;
    let kerbin = orbit::body(m, "Kerbin")?;
    let (body, air) = (Body::of(&kerbin), atmosphere_depth(&kerbin));
    // The path it is held to down to the air: none is read again to judge by.
    let (begins, (_, begun)) = (m.ut()?, m.orbit()?);
    let enters = kepler::radius_crossing(kerbin.mu, &begun, kerbin.radius + air, false, m.ut()?).context("the way home does not come to the air")?;
    m.report.metric("air_at_s", format!("{enters:.1}"));

    // Turned as for a burn against its speed there, which is not flown.
    m.coast(enters - ALONE_S - TURN_S)?;
    let slow = Maneuver { ut: enters, prograde: -1.0, normal: 0.0, radial: 0.0 };
    let back = slow.delta_v(kerbin.mu, &begun).context("no such path")?.normalize();
    let exhaust_velocity = m.rated_exhaust_velocity()?;
    let backs = |s: &VesselState| s.forward().cross(back).norm() < POINTS.sin() && s.forward().dot(back) > 0.0;
    m.fly_until(vec![Program::Execute { maneuver: slow, exhaust_velocity }], Limits::default(), |s| backs(s) && s.angular_velocity.norm() < STEADY_TURN / 10.0)?;

    // Turning pushes it nowhere: it is the wheels that turn it, and no engine
    // burns.
    let s = m.state()?;
    let (ok, what) = judge::followed(kerbin.mu, &begun, s.ut, (s.mass_position(), s.mass_velocity()), (ON_PATH, ON_PATH / (enters - s.ut)));
    m.report.judge(ok, format!("before the pod is let go, {what}"));
    let together = s.mass;

    // The pod alone.
    let stages = m.staging()?.stages;
    let left_to_fire = stages.len();
    m.report.check(left_to_fire == 2, format!("{left_to_fire} stages are left to fire, the pod's decoupler and its parachute"))?;
    let fired: Vec<_> = m.flown.client.active().context("no vessel is flown")?.parts.iter().filter(|p| stages[0].parts.contains(&p.id)).collect();
    let impulse: f64 = fired.iter().filter_map(|p| m.catalog.part(&p.name)?.decoupler.as_ref()).map(|d| d.ejection_impulse).sum();
    let parted = m.flown.client.separations.len();
    // Its height from here on is its root part's, as the server has it for
    // the parachute.
    m.fire()?;
    let alone = m.ut()?;
    m.tick(&Command::HANDS_OFF)?;
    let ours = m.vessel();
    let lander: Vec<u32> = m.flown.client.separations[parted..].iter().flat_map(|s| s.result.iter().map(|v| v.vessel)).filter(|v| *v != ours).collect();
    let parts = m.flown.client.active().context("no vessel is flown")?.parts.clone();
    let chutes: Vec<u32> = parts.iter().filter(|p| m.catalog.part(&p.name).is_some_and(|d| d.parachute.is_some())).map(|p| p.id).collect();
    let [chute] = chutes[..] else { bail!("the pod has {} parachutes", chutes.len()) };
    let canopy_def = parts.iter().filter(|p| p.id == chute).find_map(|p| m.catalog.part(&p.name)?.parachute.as_ref()).context("the parachute has no definition")?.clone();
    m.report.check(lander.len() == 1 && m.staging()?.stages.len() == 1, format!("the stage parts one vessel from the pod, {:.0} s before the air; {} go on: {}", enters - alone, parts.len(), parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")))?;
    let pod: Aboard = m.aboard()?;

    // Its path is now the one it began on and the push of the decoupler, by
    // the decoupler's own figure and not by what the server made of it, along
    // the way the pod points: away from the lander. 1000 N s on a tonne make
    // 1 m/s, which over the 7 minutes to the air is 400 m and more.
    let s = m.state()?;
    let masses = (s.mass, together - s.mass);
    let path = pushed(kerbin.mu, &begun, alone, s.forward() * (impulse / s.mass)).context("the pod is on no path")?;

    // Hands off from here to the ground.
    m.coast(enters)?;
    let s = m.state()?;
    let (ok, what) = judge::followed(kerbin.mu, &path, s.ut, (s.mass_position(), s.mass_velocity()), (ON_PATH, ON_PATH / (s.ut - alone)));
    m.report.judge(ok, format!("alone and hands off, {what}"));
    // The way home may have begun as far off as needs no correction, and the
    // push moves the lowest point by what the two paths differ in.
    let lowest = kepler::periapsis(&m.orbit()?.1) - kerbin.radius;
    let pushes = kepler::periapsis(&path) - kepler::periapsis(&begun);
    let within = WORTH_CORRECTING + pushes.abs();
    m.report.judge((lowest - HOME).abs() <= within, format!("the pod comes to {:.0} km over Kerbin within {:.2} km, {pushes:.0} m of it the decoupler's: to {:.2} km", HOME / 1e3, within / 1e3, lowest / 1e3));
    let apart = |m: &Mission| -> Option<f64> {
        let at = |v: u32| m.snapshot().ok()?.vessels.iter().find(|x| x.vessel == v)?.position.map(|p| Vec3d::new(p.x, p.y, p.z));
        Some((at(ours)? - at(lander[0])?).norm())
    };
    // Kerbin pulls hardest at the end of the way, at the air.
    let turning = (kerbin.mu / (kerbin.radius + air).powi(3)).sqrt();
    let (ok, what) = judge::parted(apart(m), impulse, masses, s.ut - alone, turning);
    m.report.judge(ok, format!("the pod is clear of the lander at the air: {what}"));
    // Where it comes into the air, and how steeply through it.
    let (edge, slope) = {
        let v = s.ground_velocity();
        (Place::under(&body, s.mass_position(), s.ut), (-v.dot(s.up()) / v.norm()).asin())
    };
    let mut ride = Ride::default();
    let (mut armed, mut reefed, mut full, mut open) = (None, None, None, None);
    let (mut last, mut said) = (m.state()?, 0.0);
    let touched = loop {
        m.tick(&Command::HANDS_OFF)?;
        let s = m.state()?;
        if s.contact {
            break s;
        }
        if s.ut > enters + DOWN_WITHIN_S {
            bail!("{DOWN_WITHIN_S} s after the air it is not down: {:.1} km up, {:.0} m/s", s.height() / 1e3, s.ground_velocity().norm());
        }
        let motion = m.motion()?.0.clone();
        ride.see(&s, &motion);
        let (speed, height, q) = (s.ground_velocity().norm(), s.height(), pressure(&s, &motion));
        if s.ut - alone >= said {
            m.report.step(format!("  {:6.1} s {:.1} km up, {speed:.0} m/s, {:.1} kPa, its nose {:.0} degrees from the way it came, turning {:.2} rad/s", s.ut - enters, height / 1e3, q / 1e3, backward(&s), s.angular_velocity.norm()));
            said = s.ut - alone + 20.0;
        }
        if armed.is_none() && m.in_air()? && speed < ARMED_UNDER {
            m.fire()?;
            armed = Some(format!("{:.1} km up at {speed:.0} m/s, {:.1} kPa", height / 1e3, q / 1e3));
        }
        // Torn off, it is another vessel's, and has no more to say here.
        if armed.is_some() {
            let now = canopy(m, chute)?;
            let seen = Opening::since(now.since, s.ut, height, speed);
            let here = || (seen, format!("{height:.0} m up at {speed:.0} m/s, {:.2} kPa, {:.1} s after the air", q / 1e3, s.ut - enters));
            if now.state == cp::ChuteState::Semi && reefed.is_none() {
                reefed = Some(here());
            }
            if now.state == cp::ChuteState::Full && full.is_none() {
                full = Some(here());
            }
            if now.open() && open.is_none() {
                open = Some(here());
            }
        }
        last = s;
    };
    let told = |x: &Option<(Opening, String)>| x.as_ref().map_or("never".to_string(), |(_, what)| what.clone());
    m.report.metric("felt", format!("{:.1} g at most, at {:.0} m/s with its nose {:.0} degrees from the way it came; {:.1} kPa at most, {:.1} km up; turning {:.2} rad/s at most", ride.g.0, ride.g.1, ride.g.2, ride.pressure.0 / 1e3, ride.pressure.1 / 1e3, ride.turned));
    let (ok, what) = judge::borne(ride.g.0, BEARS);
    m.report.judge(ok, what);
    m.report.metric("chute_armed", armed.as_deref().unwrap_or("never"));
    m.report.metric("chute_reefed", told(&reefed));
    m.report.metric("chute_opens", told(&full));
    let first = |x: &Option<(Opening, String)>| x.as_ref().map(|(seen, _)| *seen);
    let (ok, what) = judge::opened(first(&reefed), first(&full), canopy_def.deploy_altitude_m);
    m.report.judge(ok, what);
    m.report.judge(open.is_some(), format!("the canopy is fully open before the ground: {}", told(&open)));

    let (fell, across) = {
        let (v, up) = (last.ground_velocity(), last.up());
        (-v.dot(up), (v - up * v.dot(up)).norm())
    };
    let at = Place::under(&body, last.mass_position(), last.ut);
    let falls = |height: f64| {
        let gravity = kerbin.mu / (kerbin.radius + height).powi(2);
        hangs(last.mass, &canopy_def, gravity, kerbin.atmosphere.as_ref().map_or(0.0, |a| a.density_kg_m3(height)))
    };
    m.report.judge(fell.hypot(across) <= TOUCHES_UNDER, format!("it touches at {fell:.2} m/s down and {across:.2} across, at most {TOUCHES_UNDER} together; its canopy alone gives {:.2} in the air there", falls(last.ground)));
    m.report.metric("came_down", format!("at {:.1} s, {:.0} s after the air, {:.3} N {:.3} E, {:.0} m over the sea", touched.ut, touched.ut - enters, at.latitude.to_degrees(), at.longitude.to_degrees(), last.ground));
    m.stand()?;
    let situation = situation(m)?;
    m.report.judge(matches!(situation, tp::Situation::Landed | tp::Situation::Splashed), format!("the server says it has {situation:?}"));
    let (ok, what) = judge::whole(&pod, &Default::default(), &m.aboard()?);
    m.report.judge(ok, format!("of the pod: {what}"));
    m.report.metric("home_ends_s", format!("{:.1}", m.ut()?));
    m.held()?;
    m.replays()?;
    Ok(Down { situation, at, strays: strays(turn::apart(edge, at, kerbin.radius), slope), path: begun, falls: (begins, enters), highest: highest(falls) })
}

fn situation(m: &Mission) -> Result<tp::Situation> {
    let mut probe = m.flown.probe()?;
    probe.subscribe(TopicKind::Vessels, 0)?;
    probe.sync()?;
    Ok(probe.vessels.get(&m.vessel()).context("the server has no such vessel")?.situation())
}

/// The orbit `path` after a push at `ut` that changes the velocity by `dv`.
fn pushed(mu: f64, path: &OrbitalElements, ut: f64, dv: Vec3d) -> Option<OrbitalElements> {
    let (r, v) = kepler::state_at(mu, path, ut)?;
    kepler::from_state(mu, r, [v[0] + dv.x, v[1] + dv.y, v[2] + dv.z], ut)
}

/// Beside the mission, not in it: the world its way home began in, loaded
/// into a server of its own, the vessel's path turned round Kerbin's axis by a
/// development command, and flown home from there. The turn is the first that
/// ends well on the other kind of ground than `on`, by Nova's own, and has the
/// path clear of the Mun, which is not turned with it. How it ended.
fn further_round(m: &mut Mission, on: &Down) -> Result<Down> {
    let kerbin = orbit::body(m, "Kerbin")?;
    let kind = match on.situation {
        tp::Situation::Splashed => Kind::Land { highest: on.highest },
        _ => Kind::Sea,
    };
    let mun = orbit::mun(m)?;
    let clear = {
        let whole = (on.falls.1 - on.falls.0) / LOOKS as f64;
        let looks = (0..=LOOKS).map(|i| on.falls.0 + whole * i as f64).map(|ut| {
            let at = kepler::state_at(kerbin.mu, &on.path, ut).context("the way home has no such place")?.0;
            Ok((at, trajectory::body_state(&m.bodies, &mun, ut).0))
        });
        turn::clear_of(&looks.collect::<Result<Vec<_>>>()?, mun.soi_radius + ON_PATH).context("every turn of the way home meets the Mun's sphere")?
    };
    m.report.metric("further_round_clear", format!("of the Mun's sphere from {:.1} to {:.1} degrees", clear.start.to_degrees(), clear.end.to_degrees()));
    let turn = {
        let terrain = m.grounds.get(&kerbin.id.0).context("Kerbin has no ground")?;
        turn::first(on.at, kind, on.strays, kerbin.radius, clear, |d| terrain.height(d)).map_err(|why| anyhow!("there is no turn for the way home to end on the other kind of ground: {why}"))?
    };
    let said = |p: Place| format!("{:.3} N {:.3} E", p.latitude.to_degrees(), p.longitude.to_degrees());
    m.report.metric("further_round", format!("{:.2} degrees, for {kind:?} at {} and {:.1} km about", turn.angle.to_degrees(), said(turn.to), on.strays / 1e3));

    let save = m.report.dir.join(format!("{}.nvs", Phase::Home.save()));
    let dir = m.report.dir.join("further-round");
    let mut report = Report::new(Instant::now(), dir.clone());
    report.step(format!("--- the way home again from its save, {:.2} degrees further round", turn.angle.to_degrees()));
    let mut other = Mission::start(&mut report, &dir.join("server"))?;
    other.load(Phase::Home, &save)?;
    let s = other.state()?;
    let set = |v: Vec3d| {
        let v = round_axis(v, turn.angle);
        Some(cp::Vec3d { x: v.x, y: v.y, z: v.z })
    };
    let vessel = other.vessel();
    other.client().command_ok(cp::command::Op::DevSetMotion(cp::DevSetMotion { vessel, position: set(s.position), velocity: set(s.velocity), translation_only: true, ..Default::default() }))?;
    // Till the server's physics has it there.
    super::until_held(other.client())?;
    let ended = down(&mut other);
    drop(other);
    if let Ok(ended) = &ended {
        let off = turn::apart(ended.at, turn.to, kerbin.radius);
        report.judge(off <= on.strays, format!("the way home turned ends where the turn has it: at {}, expected {}, {off:.0} m off, at most {:.0}", said(ended.at), said(turn.to), on.strays));
    }
    let holds = report.holds();
    m.report.take_in("further_round", report);
    let ended = ended?;
    // The journal of one that failed is what there is to look into it with.
    if holds {
        std::fs::remove_dir_all(dir.join("server"))?;
    }
    Ok(ended)
}

/// `v` turned about the pole.
fn round_axis(v: Vec3d, angle: f64) -> Vec3d {
    let (s, c) = angle.sin_cos();
    Vec3d::new(c * v.x - s * v.y, s * v.x + c * v.y, v.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_canopy_is_open_when_the_whole_of_it_is() {
        let of = |state: cp::ChuteState, value: f64, rate: f64| Canopy::of(&cp::PartOutput { chute_state: state as i32, chute: Some(cp::Ramp { ut: 10.0, value, rate }), ..Default::default() }, 12.0);
        assert!(of(cp::ChuteState::Full, 1.0, 0.0).open());
        // It opens over a while, and is no more than open after it.
        assert!(!of(cp::ChuteState::Full, 0.1, 0.4).open());
        assert!(of(cp::ChuteState::Full, 0.1, 0.5).open());
        assert!(!of(cp::ChuteState::Semi, 1.0, 0.0).open(), "reefed");
        assert!(!Canopy::of(&cp::PartOutput { chute_state: cp::ChuteState::Full as i32, ..Default::default() }, 12.0).open(), "with no share told");
    }

    #[test]
    fn a_push_changes_the_speed_there_and_no_place() {
        let (mu, r, v) = (3.5316e12, [1.2e6, 0.0, 1e5], [-1_500.0, 1_800.0, 0.0]);
        let path = kepler::from_state(mu, r, v, 100.0).unwrap();
        let after = pushed(mu, &path, 100.0, Vec3d::new(1.0, -2.0, 0.5)).unwrap();
        let (at, now) = kepler::state_at(mu, &after, 100.0).unwrap();
        for i in 0..3 {
            assert!((at[i] - r[i]).abs() < 1e-3 && (now[i] - v[i] - [1.0, -2.0, 0.5][i]).abs() < 1e-6, "{at:?} {now:?}");
        }
    }

    #[test]
    fn the_way_home_further_round_is_the_same_way_turned() {
        let (r, v) = (Vec3d::new(3.0, 4.0, 5.0), Vec3d::new(-1.0, 2.0, 0.5));
        let further = 1.0;
        let (a, b) = (round_axis(r, further), round_axis(v, further));
        assert!((a.norm() - r.norm()).abs() < 1e-12 && (a.dot(b) - r.dot(v)).abs() < 1e-12 && a.z == r.z);
        // East, as the ground turns.
        let round = a.y.atan2(a.x) - r.y.atan2(r.x);
        assert!((round - further).abs() < 1e-9, "{round}");
    }

    /// The Mk16 brings its rated tonne down at 8 m/s at Kerbin's sea (the
    /// design's rule for all canopies), and slower than the limit on any
    /// ground it is sent to.
    #[test]
    fn ground_to_land_on_is_where_the_canopy_leaves_half_the_room() {
        let mk16 = ParachuteDef { min_pressure_atm: 0.04, deploy_altitude_m: 1e3, canopy_area_m2: 300.0, drag_coefficient: 0.8, semi_deployed_fraction: 0.05, deploy_s: 4.0, max_deploy_q_pa: Some(20e3), semi_animation: String::new(), full_animation: String::new(), canopy_transform: String::new() };
        // Air that thins by a factor e in 8 km.
        let falls = |mass: f64, h: f64| hangs(mass, &mk16, G0, 1.225 * (-h / 8e3).exp());
        assert!((falls(1e3, 0.0) - 8.0).abs() < 0.25);
        let top = highest(|h| falls(1e3, h));
        let room = |h: f64| TOUCHES_UNDER - falls(1e3, h);
        assert!(top > 0.0 && room(top) >= room(0.0) / 2.0 && room(top + 100.0) < room(0.0) / 2.0, "{top}");
        assert!(highest(|h| falls(2e3, h)) < 0.0, "too heavy to land anywhere");
    }

    #[test]
    fn two_ways_stray_by_twice_what_either_may() {
        // Straight down, only by how far off they came; and more the flatter
        // they come, and the longer the way.
        assert!((strays(0.0, std::f64::consts::FRAC_PI_2) - 2.0 * ON_PATH).abs() < 1e-9);
        assert!(strays(0.0, 0.1) > strays(0.0, 0.2) && strays(3e5, 0.2) > strays(2e5, 0.2));
    }
}
