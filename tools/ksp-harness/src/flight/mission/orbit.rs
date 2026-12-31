//! From an orbit of Kerbin into a low one of the Mun: the transfer, which
//! ends on a path that comes by the Mun at the height asked, and the capture
//! there.

use super::ascent::left;
use super::judge::{self, Burn};
use super::phase::Phase;
use super::{rules, Mission};
use crate::scenario::Scenario;
use anyhow::{anyhow, Context, Result};
use nova_autopilot::moon::{self, Crossing, Moon};
use nova_autopilot::plan::{self, Maneuver, PlanError};
use nova_autopilot::{Limits, Program};
use nova_proto::topics as tp;
use nova_server::crafts::MUN_ROCKET;
use nova_sim::kepler;
use nova_sim::orbit::OrbitalElements;

pub const ALL: &[Scenario] = &[Scenario {
    name: "mission/orbit",
    about: "the ascent, and on from it: a burn to the Mun that stages in its middle, one correction halfway, and into a round orbit 30 km up there",
    ..Scenario::mission(|m| {
        m.to_pad(MUN_ROCKET)?;
        super::ascent::ascent(m)?;
        transfer(m)?;
        capture(m)?;
        // Leaves the save the landing begins from, and holds this orbit to
        // be one it can begin from.
        m.begin(Phase::Landing)
    })
}];

/// How far up the Mun the path passes and the orbit is, m: well over its
/// ground, which nowhere rises more than 12 km (`nova-terrain`'s recipe), and
/// low, where a burn does most.
const UP: f64 = 30_000.0;
/// How long the vessel is given to turn to its burn, s, before the earliest
/// moment one is planned for. The pod's wheel alone turns the whole rocket
/// end for end in about a minute, and a burn's first half is ten seconds. It
/// costs nothing to be generous: one turn's window is as good as another's.
pub(super) const TURN_S: f64 = 120.0;
/// A path is corrected when its periapsis is farther than this from the one
/// asked, m: as far as the orbit made there may be off ([`WITHIN`]).
/// One nearer is flown on as it is, though it may use up by itself all that
/// the capture is allowed.
pub(super) const WORTH_CORRECTING: f64 = 2_000.0;
/// How far the periapsis at the Mun may be from the plan's, m. What the plan
/// and the server work out from one path is the same arithmetic of two
/// conics, and differs by metres. What a corrected path is off by is the end
/// of its burn, cut to 0.02 m/s: a third of this, at the 15 km a m/s moves
/// it from halfway.
pub(super) const AGREES: f64 = 1_000.0;
/// How far either apsis of the orbit of the Mun may be off, m. A corrected
/// path came within [`AGREES`], which leaves the burn 1 km, or 0.6 m/s at the
/// 1.7 km a m/s moves the far side by: taken as given in an instant, it is
/// spread over a twenty-fifth of a radian to either side, and loses a
/// thousandth of itself at most by that. A path that was near enough to need
/// no correction may use up all of this by itself ([`WORTH_CORRECTING`]):
/// then the capture can fail for it, and the transfer says how far off it
/// was.
pub(super) const WITHIN: f64 = 2_000.0;
/// How much of a maneuver may be left or given over when its burn is cut, m/s:
/// what `nova-autopilot` ends a burn at.
const CUT: f64 = 0.02;
/// How long after the Mun's sphere is entered the coast to it ends, s: long
/// enough that the edge is crossed on rails, at a warp, and nothing beside
/// the hour and a half from there to the periapsis.
const PAST_EDGE_S: f64 = 60.0;
/// What the rocket's plan counts on, m/s
/// (docs/superpowers/plans/2026-12-30-mun-mission.md): reported against, as
/// the ascent's is.
const TRANSFER_BUDGET: f64 = 860.0;
const CAPTURE_BUDGET: f64 = 310.0;

pub(super) fn no_plan(what: &'static str) -> impl Fn(PlanError) -> anyhow::Error {
    move |e| anyhow!("no {what}: {e:?}")
}

/// A body as the server has it.
pub(super) fn body(m: &Mission, name: &str) -> Result<nova_sim::Body> {
    m.bodies.bodies().iter().find(|b| b.name == name).cloned().with_context(|| format!("there is no {name}"))
}

pub(super) fn mun(m: &Mission) -> Result<nova_sim::Body> {
    body(m, "Mun")
}

/// The Mun as planning sees it.
pub(super) fn as_moon(mun: &nova_sim::Body) -> Result<Moon> {
    Ok(Moon { mu: mun.mu, sphere: mun.soi_radius, orbit: mun.orbit.context("the Mun has no orbit")? })
}

/// The most `burns` fall short of their maneuver, at `ut`, by taking their
/// time, m/s. They point one way while the path turns beneath them at
/// `turning` rad/s, so what is given `t` s from the maneuver's moment is off
/// the path by the angle `turning * t`, and lost to it by 1 less its cosine.
/// Each burn is counted as given at its own farthest from that moment.
pub(super) fn spread_loss(burns: &[Burn], ut: f64, turning: f64) -> f64 {
    burns.iter().map(|b| b.change * (1.0 - (turning * (ut - b.from).abs().max((b.to - ut).abs())).cos())).sum()
}

/// A burn left the vessel `short` m/s of its maneuver: at most what its
/// spread can lose, and never over it but by the cut, for spreading a burn
/// gains nothing.
pub(super) fn fell_short(short: f64, spread: f64) -> (bool, String) {
    ((-CUT..=spread + CUT).contains(&short), format!("the burn left the vessel {short:.2} m/s short of its maneuver: at most the {spread:.2} its spread can lose, and none over, to {CUT} m/s"))
}

/// How much slower a vessel on `now` is than on `planned`, m/s, both at the
/// distance `r` from the body.
pub(super) fn slower(mu: f64, planned: &OrbitalElements, now: &OrbitalElements, r: f64) -> f64 {
    let speed = |o: &OrbitalElements| (mu * (2.0 / r - 1.0 / o.semi_major_axis)).sqrt();
    speed(planned) - speed(now)
}

/// Fly `maneuver`, and give the burns it was made of, a stage each.
pub(super) fn burn(m: &mut Mission, maneuver: Maneuver) -> Result<Vec<Burn>> {
    let exhaust_velocity = m.rated_exhaust_velocity()?;
    let before = m.burns.len();
    m.fly(vec![Program::Execute { maneuver, exhaust_velocity }], Limits::default())?;
    m.burns.extend(m.burning.take());
    Ok(m.burns[before..].to_vec())
}

/// What a phase has cost, and what it leaves.
pub(super) fn cost(m: &mut Mission, before: &[f64], budget: f64) -> Result<()> {
    let after = left(m)?;
    let name = m.phase.name();
    let took = before.iter().sum::<f64>() - after.iter().sum::<f64>();
    let burnt: f64 = m.burns.iter().map(|b| b.change).sum();
    m.report.metric(&format!("{name}_took_m_s"), format!("{took:.0}, of it {burnt:.0} in burns; the plan {budget:.0}"));
    m.report.metric(&format!("{name}_leaves_m_s"), format!("{} (what burns now, then each stage to fire)", after.iter().map(|v| format!("{v:.0}")).collect::<Vec<_>>().join(", ")));
    let mass = m.state()?.mass;
    m.report.metric(&format!("{name}_leaves_kg"), format!("{mass:.1}, {:.1} boiled off in its coasts", m.boiled));
    m.report.metric(&format!("{name}_ends_s"), format!("{:.1}", m.ut()?));
    Ok(())
}

/// Judge the server's own account of the path over the edge of the Mun's
/// sphere, `way` across it and so to body `to`, against the plan's of the
/// same path; give the server's of the stretch there.
pub(super) fn compare(m: &mut Mission, moon: &Moon, way: Crossing, to: &nova_sim::Body, when: &str) -> Result<Option<tp::OrbitPatch>> {
    let path = m.foretold()?;
    let (ut, mu, (_, orbit)) = (m.ut()?, body(m, "Kerbin")?.mu, m.orbit()?);
    let ours = moon::periapsis_after(mu, &orbit, moon, way, ut).map_err(no_plan("way across the edge"))?;
    // One that passes the sphere by has a nearest point and no periapsis.
    let planned = ours.ut.map(|_| ours.periapsis - to.radius);
    let end = match way {
        Crossing::Into => tp::PatchEnd::Encounter,
        Crossing::OutOf => tp::PatchEnd::Escape,
    };
    let (ok, what) = judge::passage(&path, end, to.id.0, planned, AGREES);
    m.report.judge(ok, format!("{when}, {what}"));
    let there = judge::passes(&path, end, to.id.0).copied();
    if let (Some(edge), Some(ours)) = (there.map(|p| p.start_ut), ours.ut) {
        m.report.metric(&format!("{}_edge_s", when.replace(' ', "_")), format!("{edge:.3} by the server, {ours:.3} by the plan"));
    }
    Ok(there)
}

/// Coast over the edge of a sphere, onto the stretch `there` the server
/// foretold at body `to`, and judge that the vessel comes onto it.
pub(super) fn cross(m: &mut Mission, there: &tp::OrbitPatch, to: &nova_sim::Body) -> Result<()> {
    m.coast(there.start_ut + PAST_EDGE_S)?;
    // Before any program is given a state.
    let (body, now) = m.orbit()?;
    m.report.check(body == to.id.0, format!("{:.0} s after the edge the vessel is at {}, body {body}", m.ut()? - there.start_ut, to.name))?;
    let off = kepler::periapsis(&now) - to.radius - there.periapsis;
    m.report.judge(off.abs() <= AGREES, format!("the vessel came over the edge onto the path foretold: its periapsis is {off:.2} m from it"));
    m.report.judge(m.crossed >= rules::SLOWEST_ON_RAILS, format!("the server crossed the edge on rails, at {}x", m.crossed));
    Ok(())
}

pub fn transfer(m: &mut Mission) -> Result<()> {
    m.begin(Phase::Transfer)?;
    let before = left(m)?;
    let (mu, mun) = (m.motion()?.1.mu, mun(m)?);
    let moon = as_moon(&mun)?;
    let asked = mun.radius + UP;

    let (_, from) = m.orbit()?;
    let maneuver = moon::to_moon(mu, &from, &moon, asked, m.ut()? + TURN_S).map_err(no_plan("burn to the Mun"))?;
    let planned = maneuver.after(mu, &from).context("no path after the burn")?;
    let there = moon::periapsis_after(mu, &planned, &moon, Crossing::Into, maneuver.ut).map_err(no_plan("way to the Mun"))?;
    let edge = there.ut.context("the planned path passes the Mun by")?;
    m.report.metric("transfer_m_s", format!("{:.1} at {:.1} s", maneuver.size(), maneuver.ut));

    let burns = burn(m, maneuver)?;
    let (first, last) = (burns.first().context("nothing burned")?, burns.last().context("nothing burned")?);
    let each = burns.iter().map(|b| format!("{:.1} m/s in {:.1} s", b.change, b.to - b.from)).collect::<Vec<_>>().join(", ");
    let unlit = last.to - first.from - burns.iter().map(|b| b.to - b.from).sum::<f64>();
    m.report.metric("transfer_burn", format!("{each}; {unlit:.2} s without thrust between"));
    let (_, now) = m.orbit()?;
    let r = kepler::state_at(mu, &from, maneuver.ut).context("no such orbit")?.0.iter().map(|x| x * x).sum::<f64>().sqrt();
    let (ok, what) = fell_short(slower(mu, &planned, &now, r), spread_loss(&burns, maneuver.ut, kepler::mean_motion(mu, &from)));
    m.report.judge(ok, what);
    m.report.metric("transfer_apoapsis_km", format!("{:.1}, the plan {:.1}", kepler::apoapsis(&now) / 1e3, kepler::apoapsis(&planned) / 1e3));

    // Once, halfway in time: late enough that the burn's error is known for
    // what it is, early enough that a few m/s put it right.
    let comes = compare(m, &moon, Crossing::Into, &mun, "after the burn")?;
    if let Some(off) = comes.map(|p| p.periapsis - UP).filter(|off| off.abs() <= WORTH_CORRECTING) {
        m.report.metric("correction_m_s", format!("none: the periapsis is off by {off:.0} m, under {:.1} km", WORTH_CORRECTING / 1e3));
    } else {
        let (_, on) = m.orbit()?;
        let fix = moon::correct(mu, &on, &moon, asked, (maneuver.ut + edge) / 2.0).map_err(no_plan("correction"))?;
        m.report.metric("correction_m_s", format!("{:.2} at {:.1} s", fix.size(), fix.ut));
        burn(m, fix)?;
        let comes = compare(m, &moon, Crossing::Into, &mun, "after the correction")?;
        let off = comes.map_or(f64::INFINITY, |p| p.periapsis - UP);
        m.report.judge(off.abs() <= AGREES, format!("one correction brings the periapsis to {:.0} km over the Mun within {:.1} km: off by {off:.0} m", UP / 1e3, AGREES / 1e3));
    }
    cost(m, &before, TRANSFER_BUDGET)?;
    m.held()
}

pub fn capture(m: &mut Mission) -> Result<()> {
    m.begin(Phase::Capture)?;
    let before = left(m)?;
    let mun = mun(m)?;
    let radius = mun.radius + UP;

    // Begun from a save it may be inside the sphere already.
    if m.motion()?.1.id != mun.id {
        let path = m.foretold()?;
        let there = *judge::passes(&path, tp::PatchEnd::Encounter, mun.id.0).context("the server's path does not come to the Mun")?;
        cross(m, &there, &mun)?;
    }
    let (_, path) = m.orbit()?;
    let ut = m.ut()?;
    let low = plan::next_periapsis(mun.mu, &path, ut).map_err(no_plan("periapsis"))?;
    let maneuver = plan::circularise(mun.mu, &path, low).map_err(no_plan("way round"))?;
    m.report.metric("capture_m_s", format!("{:.1} at {low:.1} s", maneuver.size()));
    let burns = burn(m, maneuver)?;
    m.report.metric("capture_burn", burns.iter().map(|b| format!("{:.1} m/s in {:.1} s", b.change, b.to - b.from)).collect::<Vec<_>>().join(", "));

    let (at, orbit) = m.orbit()?;
    let (ok, what) = judge::orbit((at, &orbit), &judge::Asked { body: mun.id.0, periapsis: radius, apoapsis: radius, within: WITHIN, plane: None });
    m.report.judge(ok, what);
    m.report.metric("mun_orbit_km", format!("{:.3} by {:.3}, inclined {:.2} degrees", kepler::periapsis(&orbit) / 1e3, kepler::apoapsis(&orbit) / 1e3, orbit.inclination.to_degrees()));
    cost(m, &before, CAPTURE_BUDGET)?;
    m.held()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MU: f64 = 3.5316e12;

    fn round(radius: f64) -> OrbitalElements {
        OrbitalElements { semi_major_axis: radius, eccentricity: 0.0, inclination: 0.0, lan: 0.0, arg_periapsis: 0.0, mean_anomaly_at_epoch: 0.0, epoch: 0.0 }
    }

    #[test]
    fn a_vessel_is_as_much_slower_as_its_maneuver_was_short() {
        let from = round(700e3);
        let to = |prograde: f64| Maneuver { ut: 100.0, prograde, normal: 0.0, radial: 0.0 }.after(MU, &from).unwrap();
        for short in [-3.0, 0.0, 1.0, 20.0] {
            assert!((slower(MU, &to(840.0), &to(840.0 - short), 700e3) - short).abs() < 1e-6);
        }
    }

    /// Spreading a burn only loses: too much given is as wrong as too little.
    #[test]
    fn a_burn_may_fall_short_by_its_spread_and_not_go_over() {
        for (short, ok) in [(0.0, true), (3.0, true), (-0.01, true), (3.1, false), (-0.1, false), (-3.0, false), (f64::NAN, false)] {
            assert_eq!(fell_short(short, 3.0).0, ok, "{short}");
        }
    }

    /// Against the burn itself, in little steps on a round orbit: it loses
    /// something, and no more than the bound says. In two halves the bound is
    /// nearer.
    #[test]
    fn a_burn_loses_no_more_than_its_spread_allows() {
        let (from, r) = (round(700e3), 700e3);
        let turning = kepler::mean_motion(MU, &from);
        for (early, late) in [(10.0, 10.0), (11.0, 47.0), (60.0, 60.0)] {
            const STEP: f64 = 0.01;
            let size = 840.0;
            let vec = |a: [f64; 3]| nova_autopilot::Vec3d::new(a[0], a[1], a[2]);
            let (p, v) = kepler::state_at(MU, &from, -early).unwrap();
            let (mut p, mut v) = (vec(p), vec(v));
            let along = vec(kepler::state_at(MU, &from, 0.0).unwrap().1).normalize();
            let push = along * (size / (early + late));
            let pull = |p: nova_autopilot::Vec3d| p * (-MU / p.norm().powi(3)) + push;
            for _ in 0..((early + late) / STEP).round() as usize {
                let half = v + pull(p) * (STEP / 2.0);
                p += half * STEP;
                v = half + pull(p) * (STEP / 2.0);
            }
            let now = kepler::from_state(MU, [p.x, p.y, p.z], [v.x, v.y, v.z], late).unwrap();
            let planned = Maneuver { ut: 0.0, prograde: size, normal: 0.0, radial: 0.0 }.after(MU, &from).unwrap();
            let short = slower(MU, &planned, &now, r);
            let part = |from: f64, to: f64| Burn { from, to, change: size * (to - from) / (early + late), ..Burn::default() };
            let whole = spread_loss(&[part(-early, late)], 0.0, turning);
            let halves = spread_loss(&[part(-early, 0.0), part(0.0, late)], 0.0, turning);
            assert!(short > 0.0 && short <= halves && halves <= whole, "{early} s before to {late} s after: {short} of {halves} or {whole} m/s");
        }
    }
}
