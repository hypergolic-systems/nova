//! The mission's runner shown to work, on crafts that go nowhere near the
//! Mun: each thing a phase is built on, on a real server and Nova's ground.

use super::phase::Phase;
use super::{rules, Mission};
use crate::scenario::{Report, Scenario};
use anyhow::{ensure, Context, Result};
use nova_autopilot::{plan::Maneuver, Command, Limits, Program};
use nova_proto::{control as cp, topics as tp};
use nova_scripted_client::client::DT;
use nova_server::catalog::G0;
use nova_server::crafts::{MUN_ROCKET, POD_LANDER, SLICE};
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
        about: "a pilot on the pad through an hour's warp, a hop, and its legs put out under it",
        ..Scenario::mission(pad)
    },
    Scenario {
        name: "runner/save",
        about: "a phase's save loaded into servers of their own: flown from as that phase, refused as another",
        ..Scenario::mission(save)
    },
    Scenario {
        name: "runner/empty",
        about: "the last engine flown dry with a decoupler still to fire: the flight ends with an error, and the decoupler is not fired",
        ..Scenario::mission(empty)
    },
    Scenario {
        name: "runner/nobody",
        about: "a booster lit and full with nobody to command it: said to be that, and not dropped for the stages above it",
        ..Scenario::mission(nobody)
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

/// More than any craft here reaches, m.
const FAR_UP: f64 = 500_000.0;

/// Not held back to a hop's gentle limits: 3 km/s is more than these crafts
/// have in them, and 40 m/s² is the 4 g of a crewed launch.
fn flat_out() -> Limits {
    Limits { climb_speed: 3000.0, vertical_acceleration: 40.0, ..Limits::default() }
}

fn space(m: &mut Mission) -> Result<()> {
    m.to_pad(SLICE)?;
    refuses(m, Phase::Capture, "standing on Kerbin")?;
    m.begin(Phase::Ascent)?;
    // Straight up: the craft has no gimbal on its upper engine to hold a lean
    // in the air. High enough for a minute and a half above it on the way.
    let body = m.motion()?.1;
    let (mu, high) = (body.mu, body.radius + atmosphere_depth(body) + 40_000.0);
    m.fly_until(vec![Program::Climb { height: FAR_UP }], flat_out(), |s| {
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

/// A vessel still on its rails at the moment it is to be flown: an error,
/// and none of the time after it.
fn comes_late(m: &mut Mission) -> Result<()> {
    // 10x is the slowest rate that puts it on rails, 0.2 s a tick.
    const RATE: f64 = 10.0;
    m.warp(RATE)?;
    while m.state().is_ok() {
        m.tick(&Command::HANDS_OFF)?;
    }
    let until = m.ut()? + 5.0;
    let why = m.held_by(until).err().map(|e| e.to_string()).unwrap_or_default();
    let past = m.ut()? - until;
    m.warp(1.0)?;
    m.held_by(until + rules::REAL_TIME_S)?;
    m.report.judge(why.contains("not back in the server's physics") && past <= RATE * DT, format!("a vessel on its rails when it is to be flown is an error, {past:.2} s after that at most a tick: {why:?}"));
    Ok(())
}

fn pad(m: &mut Mission) -> Result<()> {
    m.to_pad(POD_LANDER)?;
    m.begin(Phase::Ascent)?;
    comes_late(m)?;
    let hour = m.ut()? + 3600.0;
    coasts(m, hour)?;
    let down = m.fly(vec![Program::Climb { height: 30.0 }, Program::Descend { speed: 0.5, onto: None }], Limits::default())?.touchdown.context("no touchdown")?;
    // What a hop has to land within (the flight design §3, check 1): 0.2 m/s
    // of the speed asked, a metre of the place.
    m.report.judge((down.down - 0.5).abs() < 0.2 && down.off_place < 1.0, format!("it touched down at {:.2} m/s, {:.2} m from where it rose, asked 0.5 m/s", down.down, down.off_place));
    m.stand()?;
    let s = m.state()?;
    m.report.metric("stands_at_m", format!("{:?}", s.position));
    m.report.metric("mass_after_kg", s.mass);
    // On its bell, and then lifted off that by its legs.
    let on_bell = foot_is_its_shapes(m, "on its engine")?;
    m.legs_out()?;
    m.wait(LEGS_OUT_S)?;
    m.stand()?;
    let on_legs = foot_is_its_shapes(m, "on its legs")?;
    m.report.judge(on_legs < on_bell, format!("its legs reach lower than its engine, {on_legs:.3} m against {on_bell:.3}"));
    // A hop low in the air has no burn to judge.
    m.held_with(false)
}

/// Time for legs to come out and lift their craft, s: 3 s to unfold, and then
/// the strut's metre at 0.2 m/s (LEG-4).
const LEGS_OUT_S: f64 = 10.0;

/// How low the vessel's foot is by its parts' shapes, m, held to where it is
/// measured to stand.
fn foot_is_its_shapes(m: &mut Mission, when: &str) -> Result<f64> {
    let (measured, shaped) = (m.foot.context("its foot was not measured")?.z, m.shaped_foot()?.z);
    // A touchdown's height is known to the tick: 2 cm at 1 m/s.
    m.report.judge((measured - shaped).abs() < 0.02, format!("{when} its foot is where its parts' shapes have it, {:.1} mm off", (measured - shaped) * 1e3));
    Ok(shaped)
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
    // Loading measures its foot again, and gives a vessel a minute to stand.
    m.report.judge((0.0..60.0).contains(&since), format!("the mission goes on from its save, {since:.2} s later when the vessel is found standing"));
    // Its foot was measured, or this would not be flown.
    let down = again.fly(vec![Program::Climb { height: 5.0 }, Program::Descend { speed: 0.5, onto: None }], Limits::default())?.touchdown;
    m.report.judge(down.is_some(), "a hop is flown from it");
    drop(again);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// The way up `ended` for the reason `said`, and nothing was dropped for it.
fn gave_up(m: &mut Mission, ended: Result<()>, said: &[&str]) -> Result<()> {
    let why = ended.err().map(|e| e.to_string()).unwrap_or_default();
    m.report.judge(said.iter().all(|s| why.contains(s)), format!("it ends saying {said:?}: {why:?}"));
    let dropped = m.flown.client.separations.len();
    m.report.judge(dropped == 0, format!("{dropped} separations"));
    Ok(())
}

fn empty(m: &mut Mission) -> Result<()> {
    m.to_pad(SLICE)?;
    // As a player would in the staging stack: both engines at once, and the
    // decoupler between them left for last.
    let vessel = m.vessel();
    let parts = &m.flown.client.active().context("no vessel is flown")?.parts;
    let upper = parts.iter().find(|p| p.name == "liquidEngine3.v2").context("no upper engine")?.id;
    let first = m.staging()?.next;
    let to = tp::command::Op::SetPartStage(tp::SetPartStage { parts: vec![upper], vessel, to: Some(tp::set_part_stage::To::Stage(first)) });
    let (r, _) = m.flown.probe()?.command(to)?;
    ensure!(r.status() == tp::CommandStatus::Ok, "the engine's stage is not changed: {}", r.message);
    m.begin(Phase::Ascent)?;
    let before = m.staging()?.stages.len();
    // Flat out all the way it topples 7 km up or so; why is not known. So
    // it keeps to 200 m/s, 25 kPa at the most, up to 12 km, where the air is
    // a tenth of the ground's.
    let climb = || vec![Program::Climb { height: FAR_UP }];
    m.fly_until(climb(), Limits { climb_speed: 200.0, ..flat_out() }, |s| s.height() > 12_000.0)?;
    let ended = m.fly(climb(), flat_out()).map(drop);
    gave_up(m, ended, &["there is no thrust, and none of the", "stages left gives any"])?;
    let staging = m.staging()?;
    m.report.judge(before == staging.stages.len() + 1 && staging.burning.is_none(), format!("of {before} stages the first alone was fired, and nothing is left to burn"));
    m.report.metric("mass_after_kg", m.state()?.mass);
    Ok(())
}

fn nobody(m: &mut Mission) -> Result<()> {
    // The pod is the craft's first part. A scientist cannot fly it, and it
    // has no core.
    m.to_pad_with(MUN_ROCKET, vec![cp::LaunchSeatPick { slot: 0, part: 1, seat: 0, kerbal: "Bob Kerman".into() }])?;
    m.stage()?;
    let left = m.staging()?.burning.context("no engine is lit")?.delta_v;
    let ended = m.fly(vec![Program::Climb { height: FAR_UP }], flat_out()).map(drop);
    gave_up(m, ended, &["there is no thrust, though the engines lit have", &format!("{left:.0} m/s left")])
}
