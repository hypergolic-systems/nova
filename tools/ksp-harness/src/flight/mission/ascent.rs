//! From the pad to a round orbit clear of the air.

use super::phase::Phase;
use super::{judge, Mission};
use crate::scenario::Scenario;
use anyhow::{Context, Result};
use nova_autopilot::{plan, Limits, Program};
use nova_server::crafts::MUN_ROCKET;
use nova_server::world::atmosphere_depth;
use nova_sim::kepler;

pub const ALL: &[Scenario] = &[Scenario {
    name: "mission/ascent",
    about: "the Mun rocket from the pad to a round orbit 100 km up, in the Mun's plane, on its booster",
    ..Scenario::mission(|m| {
        m.to_pad(MUN_ROCKET)?;
        ascent(m)?;
        // Leaves the save the transfer begins from, and holds this orbit to
        // be one it can begin from.
        m.begin(Phase::Transfer)
    })
}];

/// How far up the orbit is, m: 30 km clear of the air, and low, where a burn
/// to the Mun costs least.
const UP: f64 = 100_000.0;
/// How far either apsis may be from that, m. A m/s wrong on this orbit moves
/// its far side by 1.2 km, so this is 1.6 m/s of a burn of hundreds. What
/// the plan's own errors make is far less: it takes the burn as given in an
/// instant, and one of 20 s, a sixteenth of a radian of the way round, loses
/// two ten-thousandths of itself by that; and it is cut to some hundredths of
/// a m/s. More than this is a burn that was not flown as planned.
const WITHIN: f64 = 2_000.0;
/// How far out of the Mun's plane, rad: the transfer is planned in one plane
/// and refuses to be from more than 0.57 degrees out of it.
const PLANE: f64 = 0.5 * std::f64::consts::PI / 180.0;
/// What the rocket's plan counts on for this, m/s
/// (docs/superpowers/plans/2026-12-30-mun-mission.md). Reported against, not
/// judged: what a flight takes over it comes out of a reserve that is the
/// whole mission's.
const BUDGET: f64 = 3_400.0;

pub fn ascent(m: &mut Mission) -> Result<()> {
    m.begin(Phase::Ascent)?;
    let before = left(m)?;
    let body = m.motion()?.1;
    let (mu, round, radius, air) = (body.mu, body.id.0, body.radius + UP, atmosphere_depth(body));
    let mun = m.bodies.bodies().iter().find(|b| b.name == "Mun").and_then(|b| b.orbit).context("the Mun has no orbit")?;

    m.fly(vec![Program::Ascend { apoapsis: radius, air, inclination: mun.inclination }], Limits::default())?;
    let ut = m.ut()?;
    let (_, up) = m.orbit()?;
    m.report.metric("climb_ends_s", format!("{ut:.1}"));
    m.report.metric("climb_apsides_km", format!("{:.2} by {:.2}", kepler::periapsis(&up) / 1e3, kepler::apoapsis(&up) / 1e3));

    // Round at the top.
    let top = plan::next_apoapsis(mu, &up, ut).map_err(|e| anyhow::anyhow!("no way round: {e:?}"))?;
    let maneuver = plan::circularise(mu, &up, top).map_err(|e| anyhow::anyhow!("no way round: {e:?}"))?;
    m.report.metric("circle_m_s", format!("{:.1} at {top:.1} s", maneuver.size()));
    let exhaust_velocity = m.rated_exhaust_velocity()?;
    m.fly(vec![Program::Execute { maneuver, exhaust_velocity }], Limits::default())?;

    let (at, orbit) = m.orbit()?;
    let asked = judge::Asked { body: round, periapsis: radius, apoapsis: radius, within: WITHIN, plane: Some((&mun, PLANE)) };
    let (ok, what) = judge::orbit((at, &orbit), &asked);
    m.report.judge(ok, what);
    m.report.metric("orbit_km", format!("{:.3} by {:.3}", kepler::periapsis(&orbit) / 1e3, kepler::apoapsis(&orbit) / 1e3));
    m.report.metric("orbit_reached_s", format!("{:.1}", m.ut()?));

    // All of the booster's: a stage dropped here is one the way to the Mun
    // counts on.
    let dropped = m.flown.client.separations.len() - m.began.1;
    m.report.judge(dropped == 0, format!("it got there on its booster: {dropped} stages were dropped"));

    let after = left(m)?;
    let each = |left: &[f64]| left.iter().map(|v| format!("{v:.0}")).collect::<Vec<_>>().join(", ");
    m.report.metric("stages_before_m_s", each(&before));
    m.report.metric("stages_after_m_s", format!("{} (what burns now, then each stage to fire)", each(&after)));
    let took = before.iter().sum::<f64>() - after.iter().sum::<f64>();
    m.report.metric("took_m_s", format!("{took:.0}, the plan {BUDGET:.0}"));
    m.report.metric("mass_after_kg", m.state()?.mass);
    m.held()
}

/// What the vessel has left by the server's figures, m/s: the engines lit,
/// and each stage still to fire.
pub(super) fn left(m: &Mission) -> Result<Vec<f64>> {
    let s = m.staging()?;
    Ok(s.burning.iter().chain(s.stages.iter().filter_map(|s| s.preview.as_ref())).map(|p| p.delta_v).collect())
}
