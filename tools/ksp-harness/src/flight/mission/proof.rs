//! The mission's runner shown to work, on crafts that go nowhere near the
//! Mun: each thing a phase is built on, on a real server and Nova's ground.

use super::phase::Phase;
use super::{rules, Mission};
use crate::scenario::{Report, Scenario};
use anyhow::{Context, Result};
use nova_autopilot::{plan::Maneuver, Limits, Program};
use nova_scripted_client::client::DT;
use nova_server::catalog::G0;
use nova_server::crafts::{POD_LANDER, SLICE};
use nova_server::world::atmosphere_depth;
use nova_sim::kepler;
use std::time::Instant;

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "runner/space",
        about: "two stages straight up, the second fired when the first is dry; coasts by warp above the air, a save and load there, a burn",
        ..Scenario::mission(space)
    },
    Scenario {
        name: "runner/pad",
        about: "a pilot on the pad through an hour's warp, and a hop",
        ..Scenario::mission(pad)
    },
    Scenario {
        name: "runner/save",
        about: "a phase's save loaded into servers of their own: flown from as that phase, refused as another",
        ..Scenario::mission(save)
    },
];

/// The mission cannot begin `phase` here, and says so before it does
/// anything.
fn refuses(m: &mut Mission, phase: Phase, found: &str) -> Result<()> {
    let ut = m.ut()?;
    let why = m.begin(phase).err().map(|e| e.to_string()).unwrap_or_default();
    let named = why.contains(&format!("the {} cannot begin here", phase.name())) && why.contains(found);
    let untouched = m.ut()? == ut && !m.report.dir.join(format!("{}.nvs", phase.save())).exists();
    m.report.judge(named && untouched, format!("a phase that cannot begin here is refused by name, before anything is flown or saved: {why:?}"));
    Ok(())
}

/// Coast to `until`, and judge that real time began 10 s before it.
fn coasts(m: &mut Mission, until: f64) -> Result<()> {
    m.coast(until)?;
    let left = until - m.ut()?;
    // Up to half a tick early, and late by the ticks it takes to be flown
    // again: to be told of the rate, to leave the rails, to be sent.
    let ok = left <= rules::REAL_TIME_S + DT / 2.0 && left > rules::REAL_TIME_S - 5.0 * DT;
    m.report.judge(ok && m.state().is_ok(), format!("the vessel is flown in real time again {left:.2} s before the moment asked, at 10 s"));
    Ok(())
}

fn space(m: &mut Mission) -> Result<()> {
    m.to_pad(SLICE)?;
    refuses(m, Phase::Capture, "standing on Kerbin")?;
    m.begin(Phase::Ascent)?;
    // Straight up: the craft has no gimbal on its upper engine to hold a lean
    // in the air. High enough for a minute and a half above it on the way.
    let body = m.motion()?.1;
    let (mu, high) = (body.mu, body.radius + atmosphere_depth(body) + 40_000.0);
    let limits = Limits { climb_speed: 3000.0, vertical_acceleration: 40.0, ..Limits::default() };
    let up = Program::Climb { height: 500_000.0 };
    m.fly_until(vec![up], limits, |s| {
        let (r, v) = (s.mass_position(), s.mass_velocity());
        kepler::from_state(mu, [r.x, r.y, r.z], [v.x, v.y, v.z], s.ut).is_some_and(|o| kepler::apoapsis(&o) > high)
    })?;
    let dropped = m.flown.client.separations.len();
    m.report.judge(dropped == 1, format!("{dropped} stage was dropped on the way, the one that ran dry"));

    let (_, orbit) = m.orbit()?;
    // It rises: the last periapsis was less than half a round ago.
    let top = kepler::periapsis_time(mu, &orbit, m.ut()?) + kepler::period(mu, &orbit) / 2.0;
    // Half a minute before it, less the 10 s.
    coasts(m, top - 30.0)?;
    m.save_and_reload("runner-space")?;
    let isp = m.catalog.part("liquidEngine3.v2").and_then(|d| d.engine.as_ref()).context("no such engine")?.isp;
    let burn = Maneuver { ut: top, prograde: 200.0, normal: 0.0, radial: 0.0 };
    let speed = |m: &Mission| -> Result<f64> { Ok(kepler::state_at(mu, &m.orbit()?.1, top).context("no such orbit")?.1.iter().map(|x| x * x).sum::<f64>().sqrt()) };
    let before = speed(m)?;
    m.fly(vec![Program::Execute { maneuver: burn, exhaust_velocity: isp * G0 }], Limits::default())?;
    let gave = speed(m)? - before;
    // 1 % of it: more is a burn cut off by something else than its end.
    m.report.judge((gave - burn.prograde).abs() < 0.01 * burn.prograde, format!("the burn gave {gave:.2} m/s of the {} asked, after a wait warped through", burn.prograde));
    let (_, after) = m.orbit()?;
    m.report.metric("orbit_after_m", format!("{} by {}", kepler::periapsis(&after), kepler::apoapsis(&after)));
    let mass = m.state()?.mass;
    m.report.metric("mass_after_kg", mass);
    m.held()
}

fn pad(m: &mut Mission) -> Result<()> {
    m.to_pad(POD_LANDER)?;
    m.begin(Phase::Ascent)?;
    let hour = m.ut()? + 3600.0;
    coasts(m, hour)?;
    let down = m.fly(vec![Program::Climb { height: 30.0 }, Program::Descend { speed: 0.5, onto: None }], Limits::default())?.touchdown.context("no touchdown")?;
    m.report.judge((down.down - 0.5).abs() < 0.2 && down.off_place < 1.0, format!("it touched down at {:.2} m/s, {:.2} m from where it rose, asked 0.5 m/s", down.down, down.off_place));
    m.stand()?;
    let s = m.state()?;
    m.report.metric("stands_at_m", format!("{:?}", s.position));
    m.report.metric("mass_after_kg", s.mass);
    m.held()
}

fn save(m: &mut Mission) -> Result<()> {
    m.to_pad(POD_LANDER)?;
    m.begin(Phase::Ascent)?;
    let made = m.ut()?;
    let save = m.report.dir.join("mission-ascent.nvs");
    let dir = m.report.dir.join("from-save");
    let mut report = Report::new(Instant::now(), dir.clone());
    let refused = Mission::start(&mut report, &dir.join("refused"))?.load(Phase::Landing, &save).err().map(|e| e.to_string()).unwrap_or_default();
    m.report.judge(refused.contains("mission-ascent.nvs: the landing cannot begin here") && refused.contains("Pod Lander is standing on Kerbin"), format!("a save of another phase is refused: {refused:?}"));
    let mut again = Mission::start(&mut report, &dir.join("flown"))?;
    again.load(Phase::Ascent, &save)?;
    let since = again.ut()? - made;
    m.report.judge((0.0..60.0).contains(&since), format!("the mission goes on from its save, {since:.2} s later when the vessel is found standing"));
    // Its foot was measured, or this would not be flown.
    let down = again.fly(vec![Program::Climb { height: 5.0 }, Program::Descend { speed: 0.5, onto: None }], Limits::default())?.touchdown;
    m.report.judge(down.is_some(), "a hop is flown from it");
    drop(again);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
