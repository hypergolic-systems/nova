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
const TURN_S: f64 = 120.0;
/// A path is corrected when its periapsis is farther than this from the one
/// asked, m: as far as the orbit made there may be off ([`WITHIN`]), so that
/// one nearer needs nothing.
const WORTH_CORRECTING: f64 = 2_000.0;
/// How far the periapsis at the Mun may be from the plan's, m. What the plan
/// and the server work out from one path is the same arithmetic of two
/// conics, and differs by metres. What a corrected path is off by is the end
/// of its burn, cut to 0.02 m/s: a third of this, at the 15 km a m/s moves
/// it from halfway.
const AGREES: f64 = 1_000.0;
/// How far either apsis of the orbit of the Mun may be off, m. A m/s wrong
/// there moves the far side by 1.7 km, and the path came within
/// [`AGREES`]; the burn, taken as given in an instant, is spread over a
/// twenty-fifth of a radian to either side, and loses a thousandth of itself
/// at most by that.
const WITHIN: f64 = 2_000.0;
/// How long after the Mun's sphere is entered the coast to it ends, s: long
/// enough that the edge is crossed on rails, at a warp, and nothing beside
/// the hour and a half from there to the periapsis.
const PAST_EDGE_S: f64 = 60.0;
/// What the rocket's plan counts on, m/s
/// (docs/superpowers/plans/2026-12-30-mun-mission.md): reported against, as
/// the ascent's is.
const TRANSFER_BUDGET: f64 = 860.0;
const CAPTURE_BUDGET: f64 = 310.0;

fn no_plan(what: &'static str) -> impl Fn(PlanError) -> anyhow::Error {
    move |e| anyhow!("no {what}: {e:?}")
}

/// The Mun as the server has it.
fn mun(m: &Mission) -> Result<nova_sim::Body> {
    m.bodies.bodies().iter().find(|b| b.name == "Mun").cloned().context("there is no Mun")
}

/// The most a burn falls short of its maneuver by taking its time, m/s. It
/// points one way while the path turns beneath it at `turning` rad/s, so
/// what is given `t` s from the maneuver's moment is off the path by the
/// angle `turning * t`, and lost to it by 1 less its cosine. `farthest`: the
/// longest such time in the burn, s.
fn spread_loss(size: f64, turning: f64, farthest: f64) -> f64 {
    size * (1.0 - (turning * farthest).cos())
}

/// How much slower a vessel on `now` is than on `planned`, m/s, both at the
/// distance `r` from the body.
fn slower(mu: f64, planned: &OrbitalElements, now: &OrbitalElements, r: f64) -> f64 {
    let speed = |o: &OrbitalElements| (mu * (2.0 / r - 1.0 / o.semi_major_axis)).sqrt();
    speed(planned) - speed(now)
}

/// Fly `maneuver`, and give the burns it was made of, a stage each.
fn burn(m: &mut Mission, maneuver: Maneuver) -> Result<Vec<Burn>> {
    let exhaust_velocity = m.rated_exhaust_velocity()?;
    let before = m.burns.len();
    m.fly(vec![Program::Execute { maneuver, exhaust_velocity }], Limits::default())?;
    m.burns.extend(m.burning.take());
    Ok(m.burns[before..].to_vec())
}

/// What a phase has cost, and what it leaves.
fn cost(m: &mut Mission, before: &[f64], budget: f64) -> Result<()> {
    let after = left(m)?;
    let name = m.phase;
    let took = before.iter().sum::<f64>() - after.iter().sum::<f64>();
    let burnt: f64 = m.burns.iter().map(|b| b.change).sum();
    m.report.metric(&format!("{name}_took_m_s"), format!("{took:.0}, of it {burnt:.0} in burns; the plan {budget:.0}"));
    m.report.metric(&format!("{name}_leaves_m_s"), format!("{} (what burns now, then each stage to fire)", after.iter().map(|v| format!("{v:.0}")).collect::<Vec<_>>().join(", ")));
    let mass = m.state()?.mass;
    m.report.metric(&format!("{name}_leaves_kg"), format!("{mass:.1}, {:.1} boiled off in its coasts", m.boiled));
    m.report.metric(&format!("{name}_ends_s"), format!("{:.1}", m.ut()?));
    let (ok, what) = judge::battery(&m.charge);
    m.report.judge(ok, what);
    Ok(())
}

/// Judge the server's own account of the path to the Mun against the plan's,
/// of the same path; give the server's periapsis there, from the centre.
fn compare(m: &mut Mission, moon: &Moon, mun: &nova_sim::Body, when: &str) -> Result<Option<f64>> {
    let path = m.foretold()?;
    let (ut, mu, (_, orbit)) = (m.ut()?, m.motion()?.1.mu, m.orbit()?);
    let ours = moon::periapsis_after(mu, &orbit, moon, Crossing::Into, ut).map_err(no_plan("way to the Mun"))?;
    // One that passes the sphere by has a nearest point and no periapsis.
    let planned = ours.ut.map(|_| ours.periapsis - mun.radius);
    let (ok, what) = judge::passage(&path, mun.id.0, planned, AGREES);
    m.report.judge(ok, format!("{when}, {what}"));
    if let (Some(edge), Some(ours)) = (judge::passes(&path, mun.id.0).map(|p| p.start_ut), ours.ut) {
        m.report.metric(&format!("{}_edge_s", when.replace(' ', "_")), format!("{edge:.3} by the server, {ours:.3} by the plan"));
    }
    Ok(judge::passes(&path, mun.id.0).map(|p| p.periapsis + mun.radius))
}

pub fn transfer(m: &mut Mission) -> Result<()> {
    m.begin(Phase::Transfer)?;
    let before = left(m)?;
    let (mu, mun) = (m.motion()?.1.mu, mun(m)?);
    let moon = Moon { mu: mun.mu, sphere: mun.soi_radius, orbit: mun.orbit.context("the Mun has no orbit")? };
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
    let farthest = (maneuver.ut - first.from).max(last.to - maneuver.ut);
    let (_, now) = m.orbit()?;
    let r = kepler::state_at(mu, &from, maneuver.ut).context("no such orbit")?.0.iter().map(|x| x * x).sum::<f64>().sqrt();
    let (short, most) = (slower(mu, &planned, &now, r), spread_loss(maneuver.size(), kepler::mean_motion(mu, &from), farthest));
    m.report.judge(short.abs() <= most, format!("the burn left the vessel {short:.2} m/s short of the plan's {:.1}, at most the {most:.1} that burning up to {farthest:.0} s from its moment can lose", maneuver.size()));
    m.report.metric("transfer_apoapsis_km", format!("{:.1}, the plan {:.1}", kepler::apoapsis(&now) / 1e3, kepler::apoapsis(&planned) / 1e3));

    // Once, halfway in time: late enough that the burn's error is known for
    // what it is, early enough that a few m/s put it right.
    let comes = compare(m, &moon, &mun, "after the burn")?;
    let wrong = comes.is_none_or(|p| (p - asked).abs() > WORTH_CORRECTING);
    if wrong {
        let (_, on) = m.orbit()?;
        let fix = moon::correct(mu, &on, &moon, asked, (maneuver.ut + edge) / 2.0).map_err(no_plan("correction"))?;
        m.report.metric("correction_m_s", format!("{:.2} at {:.1} s", fix.size(), fix.ut));
        burn(m, fix)?;
        let comes = compare(m, &moon, &mun, "after the correction")?;
        let off = comes.map_or(f64::INFINITY, |p| p - asked);
        m.report.judge(off.abs() <= AGREES, format!("one correction brings the periapsis to {:.0} km over the Mun within {:.1} km: off by {off:.0} m", UP / 1e3, AGREES / 1e3));
    } else {
        m.report.metric("correction_m_s", "none needed");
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
        let there = *judge::passes(&path, mun.id.0).context("the server's path does not come to the Mun")?;
        m.coast(there.start_ut + PAST_EDGE_S)?;
        // Before any program is given a state.
        let (body, now) = m.orbit()?;
        m.report.check(body == mun.id.0, format!("{:.0} s after the edge the vessel is at the Mun, body {body}", m.ut()? - there.start_ut))?;
        let off = kepler::periapsis(&now) - mun.radius - there.periapsis;
        m.report.judge(off.abs() <= AGREES, format!("the vessel came over the edge onto the path foretold: its periapsis is {off:.2} m from it"));
        m.report.judge(m.crossed >= rules::SLOWEST_ON_RAILS, format!("the edge was crossed on rails, at {}x", m.crossed));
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

    /// Against the burn itself, in little steps on a round orbit: it loses
    /// something, and no more than the bound says.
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
            let (short, most) = (slower(MU, &planned, &now, r), spread_loss(size, turning, f64::max(early, late)));
            assert!(short > 0.0 && short <= most, "{early} s before to {late} s after: {short} of {most} m/s");
        }
    }
}
