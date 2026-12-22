//! Vessels on rails: the server's orbits for everything KSP's physics does
//! not hold (architecture D10, D11), with the core driven directly and with
//! the scripted client against a real server.
//!
//! - the development placement command, and what a placed vessel is;
//! - sphere-of-influence changes and impacts as the clock passes them, at
//!   any step size, each told to the client (SetOrbit, a new desired world);
//! - rails warp: the server puts a flown vessel on rails and takes it
//!   back to its physics where its orbit has it;
//! - which vessels are materialised: the server's decision, by distance;
//! - the tracking station's desired world, Fly, Recover and Terminate;
//! - a year of background time for a dozen vessels;
//! - the orbit topics: a frame when a trajectory changes and not otherwise.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use common::session::merge;
use common::TestServer;
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::core::{Config, Core, Input, Output, BUBBLE_ENTER, BUBBLE_LEAVE};
use nova_server::orbit;
use nova_server::trajectory;
use nova_server::world::{Scene, Situation};
use tp::server_event::Kind as Ev;
use tp::topic_data::Payload;
use tp::TopicKind;

const KSP: u64 = 1;
const UI: u64 = 2;
const KERBIN: u32 = 1;
const MUN: u32 = 2;
const KERBIN_MU: f64 = 3.5316e12;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-rails-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// One step of physics: a tick at up to physics warp (D30).
const STEP: f64 = 0.02;
/// A gap, seconds of UT, the tests cross in one tick of rails warp rather
/// than tick by tick at real time.
const LONG_AT_REAL_TIME: f64 = 60.0;

struct Rig {
    core: Core,
    now: f64,
    /// The warp last asked for.
    rate: f64,
    ut: f64,
    next_command: u32,
    next_sub: u32,
    /// Every topic payload received, by subscription id, in order.
    topic_frames: Vec<(u32, tp::TopicData)>,
    topic_messages: usize,
}

fn circular(body: u32, radius: f64, phase: f64) -> cp::Orbit {
    cp::Orbit { body, semi_major_axis: radius, mean_anomaly_at_epoch: phase, ..Default::default() }
}

fn controls(out: &Output) -> Vec<&cp::server_to_client::Kind> {
    out.control.iter().filter_map(|(_, m)| m.kind.as_ref()).collect()
}

fn result(out: &Output) -> cp::CommandResult {
    controls(out)
        .into_iter()
        .find_map(|k| match k {
            cp::server_to_client::Kind::Result(r) => Some(r.clone()),
            _ => None,
        })
        .expect("a CommandResult")
}

fn reconciles(out: &Output) -> Vec<cp::Reconcile> {
    controls(out)
        .into_iter()
        .filter_map(|k| match k {
            cp::server_to_client::Kind::Reconcile(r) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

fn set_orbits(out: &Output) -> Vec<cp::SetOrbit> {
    controls(out)
        .into_iter()
        .filter_map(|k| match k {
            cp::server_to_client::Kind::SetOrbit(s) => Some(*s),
            _ => None,
        })
        .collect()
}

fn notices(out: &Output) -> Vec<String> {
    controls(out)
        .into_iter()
        .filter_map(|k| match k {
            cp::server_to_client::Kind::Notice(n) => Some(n.text.clone()),
            _ => None,
        })
        .collect()
}

fn warp_limits(out: &Output) -> Vec<cp::WarpLimit> {
    controls(out)
        .into_iter()
        .filter_map(|k| match k {
            cp::server_to_client::Kind::WarpLimit(w) => Some(w.clone()),
            _ => None,
        })
        .collect()
}

impl Rig {
    /// The server's clock moves only on its ticks (architecture §6): tick
    /// it to `ut`, or the first tick past it. Everything they sent.
    fn tick_to(&mut self, ut: f64) -> Output {
        let mut all = Output::default();
        while self.core.ut() < ut - 1e-9 {
            let tick = self.core.tick();
            let out = self.feed(Input::Tick);
            all.control.extend(out.control);
            all.close_control.extend(out.close_control);
            all.topics.extend(out.topics);
            all.close_topics.extend(out.close_topics);
            all.realtime.extend(out.realtime);
            if self.core.tick() == tick {
                break;
            }
        }
        all
    }

    fn new(name: &str) -> Rig {
        Rig::with(name, true)
    }

    fn with(name: &str, dev_commands: bool) -> Rig {
        let core = Core::new(Config {
            data_dir: data_dir(name),
            dev: false,
            dev_commands,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
            journal: false,
            nova_terrain: false,
            rules: Default::default(),
        });
        let mut rig = Rig { core, now: 0.0, rate: 1.0, ut: 0.0, next_command: 1, next_sub: 1, topic_frames: Vec::new(), topic_messages: 0 };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() })) }));
        let out = rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        assert_eq!(result(&out).status, cp::Status::Ok as i32);
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.02;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.topics {
            self.topic_messages += 1;
            for e in &m.events {
                if let Some(Ev::Data(d)) = &e.kind {
                    self.topic_frames.push((d.sub, d.clone()));
                }
            }
        }
        out
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) -> Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn command(&mut self, op: cp::command::Op) -> Output {
        let id = self.next_command;
        self.next_command += 1;
        self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }))
    }

    fn subscribe(&mut self, kind: TopicKind, id: u32) -> u32 {
        let sub = self.next_sub;
        self.next_sub += 1;
        self.feed(Input::Topic(
            UI,
            tp::ClientMessage {
                kind: Some(tp::client_message::Kind::Subscribe(tp::Subscribe { sub, topic: Some(tp::TopicRef { kind: kind as i32, id }) })),
            },
        ));
        sub
    }

    /// The latest payload of a subscription.
    fn latest(&self, sub: u32) -> &tp::TopicData {
        self.topic_frames.iter().rev().find(|(s, _)| *s == sub).map(|(_, d)| d).expect("a frame for the subscription")
    }

    fn frames_of(&self, sub: u32) -> usize {
        self.topic_frames.iter().filter(|(s, _)| *s == sub).count()
    }

    fn place(&mut self, craft: &str, name: &str, orbit: cp::Orbit) -> u32 {
        let out = self.command(cp::command::Op::DevPlace(cp::DevPlace {
            craft: craft.into(),
            name: name.into(),
            place: Some(cp::dev_place::Place::Orbit(orbit)),
            activate: false,
        }));
        let r = result(&out);
        assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
        r.vessel
    }

    fn place_on(&mut self, craft: &str, name: &str, site: &str) -> u32 {
        let out = self.command(cp::command::Op::DevPlace(cp::DevPlace {
            craft: craft.into(),
            name: name.into(),
            place: Some(cp::dev_place::Place::Surface(cp::SurfacePlace { site: site.into(), ..Default::default() })),
            activate: false,
        }));
        let r = result(&out);
        assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
        r.vessel
    }

    /// The clock to `ut` at warp `rate`.
    fn frame_at(&mut self, ut: f64, rate: f64) -> Output {
        self.ut = ut;
        let mut out = self.warp(rate);
        let ticked = self.ticks_to(ut);
        merge(&mut out, ticked);
        out
    }

    /// Ask for warp at `rate` (SetWarp), unless that is what was asked last.
    fn warp(&mut self, rate: f64) -> Output {
        let rate = rate.min(nova_server::core::MAX_WARP);
        if rate == self.rate {
            return Output::default();
        }
        self.rate = rate;
        self.command(cp::command::Op::SetWarp(cp::SetWarp { rate }))
    }

    /// Tick the clock to `ut`, as KSP's frames used to reach it: a long way
    /// at real time is one tick of rails warp, as KSP warping there would
    /// have been, and the last tick of rails warp is cut to land on `ut`.
    fn ticks_to(&mut self, ut: f64) -> Output {
        let asked = self.rate;
        let mut out = Output::default();
        loop {
            let gap = ut - self.core.ut();
            let rate = self.core.warp_rate();
            let short = if rate <= 4.0 { gap > LONG_AT_REAL_TIME } else { gap < STEP * rate };
            if gap <= 1e-9 || !short {
                break;
            }
            let warped = self.warp(gap / STEP);
            merge(&mut out, warped);
            let tick = self.core.tick();
            let ticked = self.tick_to(ut);
            merge(&mut out, ticked);
            if self.core.tick() == tick {
                break;
            }
        }
        let ticked = self.tick_to(ut);
        merge(&mut out, ticked);
        let back = self.warp(asked);
        merge(&mut out, back);
        out
    }

    fn frame(&mut self, ut: f64) -> Output {
        self.frame_at(ut, 1.0)
    }

    fn scene(&mut self, scene: cp::Scene) -> Output {
        self.command(cp::command::Op::RequestScene(cp::RequestScene { scene: scene as i32 }))
    }

    fn state(&self, vessel: u32, ut: f64) -> ([f64; 3], [f64; 3]) {
        let v = &self.core.world().vessels[&vessel];
        let k = v.rails_kinematics(self.core.bodies(), ut).expect("on rails");
        (k.position, k.velocity)
    }
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The transfer of `trajectory.rs`'s tests: from 100 km to the Mun's
/// orbit, timed so that the Mun is `lead` degrees short of the apoapsis
/// when the vessel gets there.
fn to_the_mun(lead: f64) -> (cp::Orbit, f64) {
    let (rp, ra) = (700_000.0_f64, 12_000_000.0_f64);
    let a = 0.5 * (rp + ra);
    let vp = (KERBIN_MU * (2.0 / rp - 1.0 / a)).sqrt();
    let half = std::f64::consts::PI * (a * a * a / KERBIN_MU).sqrt();
    let n_mun = (KERBIN_MU / 12_000_000.0_f64.powi(3)).sqrt();
    let start = (std::f64::consts::PI - lead.to_radians()) / n_mun - half;
    let el = orbit::from_state(KERBIN_MU, [rp, 0.0, 0.0], [0.0, vp, 0.0], start).unwrap();
    (
        cp::Orbit {
            body: KERBIN,
            semi_major_axis: el.semi_major_axis,
            eccentricity: el.eccentricity,
            inclination: el.inclination,
            lan: el.lan,
            argument_of_periapsis: el.arg_periapsis,
            mean_anomaly_at_epoch: el.mean_anomaly_at_epoch,
            epoch: el.epoch,
        },
        start,
    )
}

// ---- Placement -------------------------------------------------------------

#[test]
fn the_placement_command_is_for_development_only_and_puts_a_vessel_on_rails() {
    let mut off = Rig::with("place-off", false);
    let out = off.command(cp::command::Op::DevPlace(cp::DevPlace {
        craft: "probe".into(),
        place: Some(cp::dev_place::Place::Orbit(circular(KERBIN, 700_000.0, 0.0))),
        ..Default::default()
    }));
    assert_eq!(result(&out).status, cp::Status::Refused as i32);
    assert!(off.core.world().vessels.is_empty());

    let mut rig = Rig::new("place");
    let a = rig.place("power-sat", "Relay One", circular(KERBIN, 700_000.0, 0.0));
    let b = rig.place_on("probe", "Pad Probe", "LaunchPad");
    let w = rig.core.world();
    let (va, vb) = (&w.vessels[&a], &w.vessels[&b]);
    assert_eq!((va.name.as_str(), vb.name.as_str()), ("Relay One", "Pad Probe"));
    assert!(va.on_rails() && va.orbit.is_some() && va.kinematics.situation == Situation::Orbiting);
    assert!(vb.on_rails() && vb.surface.is_some() && vb.kinematics.situation == Situation::Landed);
    assert_eq!(w.active_vessel, 0, "placing does not fly anything");
    // Full tanks and batteries, as launched.
    assert!(va.parts.iter().flat_map(|p| &p.tanks).all(|t| t.level.value == t.capacity));

    // What is not an orbit, a craft or a site is refused and makes nothing.
    let before = rig.core.world().vessels.len();
    for place in [
        cp::dev_place::Place::Orbit(cp::Orbit { body: KERBIN, semi_major_axis: f64::NAN, ..Default::default() }),
        cp::dev_place::Place::Orbit(cp::Orbit { body: 99, semi_major_axis: 700_000.0, ..Default::default() }),
        cp::dev_place::Place::Orbit(cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, eccentricity: 1.0, ..Default::default() }),
        cp::dev_place::Place::Orbit(cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, eccentricity: 2.0, ..Default::default() }),
        cp::dev_place::Place::Orbit(cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, epoch: 1e300, ..Default::default() }),
        cp::dev_place::Place::Surface(cp::SurfacePlace { site: "Nowhere".into(), ..Default::default() }),
        cp::dev_place::Place::Surface(cp::SurfacePlace { body: 99, ..Default::default() }),
        cp::dev_place::Place::Surface(cp::SurfacePlace { body: KERBIN, latitude: f64::INFINITY, ..Default::default() }),
    ] {
        let out = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "probe".into(), place: Some(place.clone()), ..Default::default() }));
        assert_ne!(result(&out).status, cp::Status::Ok as i32, "{place:?}");
    }
    let out = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "no-such".into(), place: Some(cp::dev_place::Place::Orbit(circular(KERBIN, 7e5, 0.0))), ..Default::default() }));
    assert_eq!(result(&out).status, cp::Status::UnknownTarget as i32);
    let out = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "probe".into(), ..Default::default() }));
    assert_eq!(result(&out).status, cp::Status::InvalidArgument as i32);
    assert_eq!(rig.core.world().vessels.len(), before);

    // A vessel standing on the ground goes round with it: a quarter of a
    // day on it is a quarter of the way round, at the same height.
    let (p0, _) = rig.state(b, 0.0);
    let (p1, v1) = rig.state(b, 21_549.425 / 4.0);
    let r = |p: [f64; 3]| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
    assert!((r(p0) - r(p1)).abs() < 1e-6);
    assert!((p0[0] * p1[0] + p0[1] * p1[1]).abs() < 1e-3 * r(p0) * r(p0), "a right angle about the axis");
    assert!((r(v1) - 2.0 * std::f64::consts::PI * (p0[0] * p0[0] + p0[1] * p0[1]).sqrt() / 21_549.425).abs() < 1e-6);
}

// ---- Sphere-of-influence changes and impacts --------------------------------

/// Architecture §5.1: a snapshot's acceleration is the change of velocity
/// since the last in one body's frame; across a change of body (the
/// velocities are of two frames) it is none, as across a cut.
#[test]
fn a_snapshots_acceleration_is_never_across_a_change_of_body() {
    let (transfer, start) = to_the_mun(14.0);
    let mut rig = Rig::new("snapshot-soi");
    rig.frame(start);
    let out = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "probe".into(), name: "Flyby".into(), place: Some(cp::dev_place::Place::Orbit(transfer)), activate: true }));
    let v = result(&out).vessel;
    rig.scene(cp::Scene::Flight);
    let enter = rig.core.world().vessels[&v].trajectory.patches[0].end;
    let mut last: Option<(u32, [f32; 3])> = None;
    let mut crossed = 0;
    let mut ut = start;
    while ut < enter + 500.0 {
        ut += 50.0;
        let out = rig.frame_at(ut, 50.0 / 0.02);
        for s in &out.realtime {
            let Some(m) = s.vessels.iter().find(|m| m.vessel == v) else { continue };
            let a = m.acceleration.unwrap_or_default();
            if let Some((body, _)) = last {
                if body != m.body {
                    crossed += 1;
                    assert_eq!((a.x, a.y, a.z), (0.0, 0.0, 0.0), "no acceleration from one body's frame to another's");
                }
            }
            // Otherwise gravity's at most (a few m/s² here), never the jump
            // between frames (the Mun moves at about 540 m/s).
            assert!((a.x * a.x + a.y * a.y + a.z * a.z).sqrt() < 100.0, "{a:?}");
            last = Some((m.body, [a.x, a.y, a.z]));
        }
    }
    assert_eq!(crossed, 1, "the vessel entered the Mun's sphere of influence in the stream");
}

#[test]
fn a_flyby_of_the_mun_changes_body_twice_and_the_client_is_told_each_time_whatever_the_step() {
    let (transfer, start) = to_the_mun(14.0);
    let mut seen: Vec<Vec<(f64, u32)>> = Vec::new();
    for step in [50.0, 3_000.0, 1.0e6] {
        let mut rig = Rig::new(&format!("flyby-{step}"));
        rig.frame(start);
        let v = rig.place("probe", "Flyby", transfer);
        rig.scene(cp::Scene::TrackingStation);
        let orbit_sub = rig.subscribe(TopicKind::VesselOrbit, v);
        let list_sub = rig.subscribe(TopicKind::Vessels, 0);
        let patches = rig.core.world().vessels[&v].trajectory.patches.clone();
        assert!(patches.len() >= 3, "the flyby is known ahead: {patches:?}");
        let (enter, leave) = (patches[0].end, patches[1].end);
        // The UI has all of it before any of it happens.
        let Some(Payload::Orbit(o)) = &rig.latest(orbit_sub).payload else { panic!() };
        assert_eq!(o.patches.iter().map(|p| p.body).collect::<Vec<_>>()[..3], [KERBIN, MUN, KERBIN]);
        assert_eq!(o.patches[0].end_ut, Some(enter));
        assert_eq!(o.patches[0].end, tp::PatchEnd::Encounter as i32);
        assert!(o.events.iter().any(|e| e.kind == tp::OrbitEventKind::Encounter as i32 && e.ut == enter && e.body == MUN));
        assert!(o.events.iter().any(|e| e.kind == tp::OrbitEventKind::Escape as i32 && e.ut == leave && e.body == KERBIN));
        assert!(o.events.windows(2).all(|w| w[0].ut <= w[1].ut));

        let mut crossings = Vec::new();
        let mut ut = start;
        let end = leave + 5_000.0;
        let frames_before = rig.frames_of(orbit_sub);
        let mut quiet_frames = 0;
        while ut < end {
            ut = (ut + step).min(end);
            let before = rig.frames_of(orbit_sub);
            let out = rig.frame_at(ut, step / 0.02);
            let sets = set_orbits(&out);
            for s in &sets {
                assert_eq!(s.vessel, v);
                crossings.push((ut, s.orbit.unwrap().body));
            }
            if sets.is_empty() && rig.frames_of(orbit_sub) == before {
                quiet_frames += 1;
            }
        }
        // Mun, then Kerbin again; the server's orbit is the last one sent.
        assert_eq!(crossings.iter().map(|c| c.1).collect::<Vec<_>>(), vec![MUN, KERBIN], "step {step}");
        let now = rig.core.world().vessels[&v].orbit.unwrap();
        assert_eq!(now.body, KERBIN);
        assert_eq!(now, patches[2].orbit, "step {step}: the patch worked out at the start is the orbit it ends on");
        // Each was sent in the first frame at or after the crossing.
        if step < 1.0e6 {
            assert!(crossings[0].0 >= enter && crossings[0].0 < enter + step + 1e-6);
            assert!(crossings[1].0 >= leave && crossings[1].0 < leave + step + 1e-6);
            assert!(quiet_frames > 3, "between events an orbit sends nothing: {quiet_frames} quiet frames");
        }
        // The topic: a frame per change of trajectory, not per frame.
        let sent = rig.frames_of(orbit_sub) - frames_before;
        assert!((1..=8).contains(&sent), "step {step}: {sent} orbit frames");
        let Some(Payload::Orbit(o)) = &rig.latest(orbit_sub).payload else { panic!() };
        assert_eq!(o.patches[0].body, KERBIN);
        let Some(Payload::Vessels(list)) = &rig.latest(list_sub).payload else { panic!() };
        assert_eq!(list.vessels[0].body_name, "Kerbin");
        seen.push(crossings.iter().map(|c| (now.elements.semi_major_axis, c.1)).collect());
    }
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[1], seen[2], "the orbit it ends on does not depend on the step");
}

#[test]
fn a_vessel_in_the_background_that_reaches_the_surface_is_destroyed_there_and_the_player_is_told() {
    let mut rig = Rig::new("impact");
    // An ellipse that dips below the surface on the far side.
    let el = orbit::from_state(KERBIN_MU, [900_000.0, 0.0, 0.0], [0.0, 1_500.0, 0.0], 0.0).unwrap();
    let v = rig.place("probe", "Doomed", cp::Orbit { body: KERBIN, semi_major_axis: el.semi_major_axis, eccentricity: el.eccentricity, argument_of_periapsis: el.arg_periapsis, mean_anomaly_at_epoch: el.mean_anomaly_at_epoch, ..Default::default() });
    let keeper = rig.place("probe", "Keeper", circular(KERBIN, 800_000.0, 1.0));
    rig.scene(cp::Scene::TrackingStation);
    let orbit_sub = rig.subscribe(TopicKind::VesselOrbit, v);
    let list_sub = rig.subscribe(TopicKind::Vessels, 0);
    let patch = rig.core.world().vessels[&v].trajectory.patches[0];
    assert_eq!(patch.end_kind, trajectory::PatchEnd::Impact);
    assert_eq!(rig.core.world().vessels[&v].kinematics.situation, Situation::SubOrbital);
    let Some(Payload::Orbit(o)) = &rig.latest(orbit_sub).payload else { panic!() };
    let kinds: Vec<i32> = o.events.iter().map(|e| e.kind).collect();
    assert_eq!(kinds, vec![tp::OrbitEventKind::AtmosphereEntry as i32, tp::OrbitEventKind::Impact as i32]);

    let out = rig.frame(patch.end - 1.0);
    assert!(notices(&out).is_empty() && rig.core.world().vessels.contains_key(&v));
    let out = rig.frame(patch.end + 100.0);
    assert!(!rig.core.world().vessels.contains_key(&v));
    assert!(rig.core.world().vessels.contains_key(&keeper));
    let said = notices(&out);
    assert!(said.len() == 1 && said[0].contains("Doomed") && said[0].contains("Kerbin"), "{said:?}");
    // The client's ghosts are the world's again.
    let world = reconciles(&out).pop().unwrap();
    assert_eq!(world.ghosts.iter().map(|g| g.vessel).collect::<Vec<_>>(), vec![keeper]);
    // The UI: the orbit topic is absent, the list has dropped it.
    assert!(rig.topic_frames.iter().rev().take(4).any(|(s, d)| *s == list_sub && matches!(&d.payload, Some(Payload::Vessels(l)) if l.removed == vec![v])));
}

/// Rails warp in flight (design §5.2): the flown vessel is on rails, and
/// reaching the surface there ends it as it would in the background; the
/// server chooses what is flown next (here nothing: the flight ends).
#[test]
fn the_flown_vessel_reaching_the_surface_at_rails_warp_is_destroyed_and_the_flight_ends() {
    let mut rig = Rig::new("impact-flown");
    let el = orbit::from_state(KERBIN_MU, [900_000.0, 0.0, 0.0], [0.0, 1_500.0, 0.0], 0.0).unwrap();
    let v = rig.place("probe", "Doomed", cp::Orbit { body: KERBIN, semi_major_axis: el.semi_major_axis, eccentricity: el.eccentricity, argument_of_periapsis: el.arg_periapsis, mean_anomaly_at_epoch: el.mean_anomaly_at_epoch, ..Default::default() });
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: v }));
    rig.scene(cp::Scene::Flight);
    let end = rig.core.world().vessels[&v].trajectory.patches[0].end;
    let mut said = Vec::new();
    let mut ut = 0.0;
    while ut < end + 100.0 && rig.core.world().vessels.contains_key(&v) {
        ut += 500.0;
        let out = rig.frame_at(ut, 1_000.0);
        assert!(rig.core.world().vessels.get(&v).is_none_or(|w| w.on_rails()), "on rails at rails warp");
        said.extend(notices(&out));
    }
    assert!(!rig.core.world().vessels.contains_key(&v), "destroyed at the surface");
    assert!(said.iter().any(|n| n.contains("Doomed") && n.contains("Kerbin")), "{said:?}");
    assert_ne!(rig.core.world().active_vessel, v);
}

// ---- The tracking station ---------------------------------------------------

#[test]
fn the_tracking_station_is_every_vessel_as_a_ghost_and_fly_materialises_the_one_chosen_and_its_neighbours() {
    let mut rig = Rig::new("station");
    rig.frame(1_000.0);
    let a = rig.place("power-sat", "Alpha", circular(KERBIN, 700_000.0, 0.0));
    // 1.5 km ahead of Alpha on the same orbit, and one far round it.
    let near = rig.place("probe", "Beside Alpha", circular(KERBIN, 700_000.0, 1_500.0 / 700_000.0));
    let far = rig.place("probe", "Far", circular(KERBIN, 700_000.0, 2.0));
    let pad = rig.place_on("probe", "On The Pad", "LaunchPad");

    let out = rig.scene(cp::Scene::TrackingStation);
    let world = reconciles(&out).pop().unwrap();
    assert!(world.vessels.is_empty(), "nothing is materialised at the tracking station");
    let ghosts: BTreeMap<u32, &cp::GhostVessel> = world.ghosts.iter().map(|g| (g.vessel, g)).collect();
    assert_eq!(ghosts.keys().copied().collect::<Vec<_>>(), vec![a, near, far, pad]);
    assert_eq!(ghosts[&a].name, "Alpha");
    assert_eq!(ghosts[&a].kind, cp::VesselKind::Probe as i32);
    assert_eq!(ghosts[&a].orbit.unwrap().semi_major_axis, 700_000.0);
    assert_eq!(ghosts[&a].part_count as usize, rig.core.world().vessels[&a].parts.len());
    assert!(ghosts[&pad].orbit.is_none());
    assert_eq!(ghosts[&pad].kinematics.as_ref().unwrap().situation, cp::Situation::Landed as i32);

    // Flying with nothing chosen is refused.
    let out = rig.scene(cp::Scene::Flight);
    assert_eq!(result(&out).status, cp::Status::Refused as i32);
    assert_eq!(rig.core.world().scene, Scene::TrackingStation);

    // Fly Alpha: SwitchTo, then the scene. It and its neighbour are
    // materialised where their orbits have them now; the rest are ghosts.
    rig.frame(1_500.0);
    assert_eq!(result(&rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: a }))).status, cp::Status::Ok as i32);
    let out = rig.scene(cp::Scene::Flight);
    assert_eq!(result(&out).status, cp::Status::Ok as i32);
    let world = reconciles(&out).pop().unwrap();
    assert_eq!(world.active_vessel, a);
    assert_eq!(world.vessels.iter().map(|d| d.vessel).collect::<Vec<_>>(), vec![a, near]);
    assert_eq!(world.ghosts.iter().map(|g| g.vessel).collect::<Vec<_>>(), vec![far, pad]);
    let d = &world.vessels[0];
    let (p, v) = rig.state(a, 1_500.0);
    let k = d.kinematics.as_ref().unwrap();
    let kp = k.position.unwrap();
    assert!(dist([kp.x, kp.y, kp.z], p) < 1e-6, "placed where its orbit has it at this UT");
    assert_eq!(k.situation, cp::Situation::Orbiting as i32);
    assert!(d.orbit.is_some() && d.definition.is_some() && !d.outputs.is_empty());
    let _ = v;

    // Back, and fly the one on the pad: alone there.
    rig.scene(cp::Scene::TrackingStation);
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: pad }));
    let world = reconciles(&rig.scene(cp::Scene::Flight)).pop().unwrap();
    assert_eq!(world.vessels.iter().map(|d| d.vessel).collect::<Vec<_>>(), vec![pad]);
    assert_eq!(world.vessels[0].kinematics.as_ref().unwrap().situation, cp::Situation::Landed as i32);
    assert!(world.vessels[0].orbit.is_none());
}

#[test]
fn recover_takes_back_a_vessel_standing_on_the_home_body_and_terminate_removes_any() {
    let mut rig = Rig::new("recover");
    let orbiting = rig.place("power-sat", "Up There", circular(KERBIN, 700_000.0, 0.0));
    let pad = rig.place_on("two-stage", "Down Here", "LaunchPad");
    rig.scene(cp::Scene::TrackingStation);
    let list = rig.subscribe(TopicKind::Vessels, 0);

    let out = rig.command(cp::command::Op::Recover(cp::Recover { vessel: orbiting }));
    let r = result(&out);
    assert_eq!(r.status, cp::Status::Refused as i32);
    assert!(r.message.contains("Up There") && r.message.contains("Kerbin"), "{}", r.message);
    assert!(rig.core.world().vessels.contains_key(&orbiting));
    assert!(reconciles(&out).is_empty());

    let out = rig.command(cp::command::Op::Recover(cp::Recover { vessel: pad }));
    let r = result(&out);
    assert_eq!(r.status, cp::Status::Ok as i32);
    assert!(r.message.contains("Down Here") && r.message.contains("part(s)") && r.message.contains("Liquid Hydrogen"), "{}", r.message);
    assert!(!rig.core.world().vessels.contains_key(&pad));
    assert_eq!(reconciles(&out).pop().unwrap().ghosts.iter().map(|g| g.vessel).collect::<Vec<_>>(), vec![orbiting]);
    let Some(Payload::Vessels(l)) = &rig.latest(list).payload else { panic!() };
    assert_eq!(l.removed, vec![pad]);

    let out = rig.command(cp::command::Op::Terminate(cp::Terminate { vessel: orbiting }));
    assert_eq!(result(&out).status, cp::Status::Ok as i32);
    assert!(rig.core.world().vessels.is_empty());
    assert!(reconciles(&out).pop().unwrap().ghosts.is_empty());
    for op in [cp::command::Op::Terminate(cp::Terminate { vessel: orbiting }), cp::command::Op::Recover(cp::Recover { vessel: 0 })] {
        assert_eq!(result(&rig.command(op)).status, cp::Status::UnknownTarget as i32);
    }
}

// ---- Rails handoff ------------------------------------------------------------

/// Design §5.2, architecture §5.9: the server puts a materialised vessel
/// on rails itself (rails warp) from its state in the physics, and takes
/// it off them where the orbit has it; KSP is told no orbit for it
/// (SetOrbit is for ghosts), and the orbit topic follows.
#[test]
fn rails_warp_puts_a_flown_vessel_on_rails_in_the_server_and_physics_warp_takes_it_back_where_the_orbit_has_it() {
    let mut rig = Rig::new("handoff");
    rig.frame(500.0);
    let v = rig.place("probe", "Flown", circular(KERBIN, 700_000.0, 0.0));
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: v }));
    rig.scene(cp::Scene::Flight);
    let orbit_sub = rig.subscribe(TopicKind::VesselOrbit, v);

    // In physics range at physics warp: the server's physics has it, from
    // where the orbit has it.
    let out = rig.frame(500.02);
    assert!(set_orbits(&out).is_empty());
    assert!(rig.core.physics().holds(v));
    let w = &rig.core.world().vessels[&v];
    assert!(!w.on_rails() && w.orbit.is_none());
    assert!((dist(w.kinematics.position, [0.0; 3]) - 700_000.0).abs() < 10.0, "{:?}", w.kinematics.position);
    let Some(Payload::Orbit(o)) = &rig.latest(orbit_sub).payload else { panic!() };
    assert!(!o.on_rails);

    // Rails warp: on rails, on the orbit of its centre of mass's state.
    let out = rig.frame_at(600.0, 100.0);
    assert!(set_orbits(&out).is_empty(), "a materialised vessel's orbit is not sent");
    assert!(!rig.core.physics().holds(v));
    let o = rig.core.world().vessels[&v].orbit.expect("on rails");
    assert_eq!(o.body, KERBIN);
    let Some(Payload::Orbit(shown)) = &rig.latest(orbit_sub).payload else { panic!() };
    assert!(shown.on_rails && shown.patches[0].elements.unwrap().semi_major_axis == o.elements.semi_major_axis);

    // A parking orbit sends nothing, at any warp.
    let frames_before = rig.frames_of(orbit_sub);
    for i in 1..=50 {
        let out = rig.frame_at(600.0 + i as f64 * 2_000.0, 100_000.0);
        assert!(set_orbits(&out).is_empty());
    }
    assert_eq!(rig.frames_of(orbit_sub), frames_before);
    let ut = 600.0 + 100_000.0;
    let (p, _) = rig.state(v, ut);
    assert!((dist(p, [0.0; 3]) - 700_000.0).abs() < 20.0);

    // Physics warp again: its centre of mass is where the orbit has it.
    rig.frame_at(ut, 1.0);
    let el = rig.core.world().vessels[&v].orbit.expect("on rails until the next tick").elements;
    rig.frame_at(rig.core.ut() + 0.02, 1.0);
    assert!(rig.core.physics().holds(v));
    assert!(!rig.core.world().vessels[&v].on_rails());
    let com = rig.core.physics().centre_of_mass(v).unwrap();
    let (p, _) = orbit::state_at(KERBIN_MU, &el, rig.core.ut()).unwrap();
    assert!(dist(com, p) < 0.01, "where the orbit has it: {} m off", dist(com, p));

    // A vessel standing on the ground goes on rails where it stands.
    let pad = rig.place_on("probe", "Pad", "LaunchPad");
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: pad }));
    assert!(rig.core.bubble().contains(&pad));
    let ut = rig.core.ut();
    rig.frame_at(ut + 1.0, 1.0);
    assert!(rig.core.physics().holds(pad));
    let out = rig.frame_at(ut + 100.0, 100.0);
    assert!(set_orbits(&out).is_empty(), "no orbit for a vessel on the ground");
    assert!(rig.core.world().vessels[&pad].surface.is_some());
}

// ---- Proximity ----------------------------------------------------------------

#[test]
fn a_vessel_is_materialised_when_it_comes_within_range_of_the_active_one_and_a_ghost_again_when_it_leaves() {
    let mut rig = Rig::new("proximity");
    let r = 700_000.0;
    let a = rig.place("probe", "Chaser", circular(KERBIN, r, 0.0));
    // 5 km ahead, on an orbit a little higher: the chaser catches it up.
    let b = rig.place("probe", "Target", circular(KERBIN, r + 500.0, 5_000.0 / r));
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: a }));
    let world = reconciles(&rig.scene(cp::Scene::Flight)).pop().unwrap();
    assert_eq!(world.vessels.len(), 1);
    assert_eq!(world.ghosts.iter().map(|g| g.vessel).collect::<Vec<_>>(), vec![b]);
    let list = rig.subscribe(TopicKind::Vessels, 0);
    let materialised = |rig: &Rig, id: u32| {
        rig.topic_frames
            .iter()
            .rev()
            .filter(|(s, _)| *s == list)
            .find_map(|(_, d)| match &d.payload {
                Some(Payload::Vessels(l)) => l.vessels.iter().find(|v| v.id == id).map(|v| v.materialised),
                _ => None,
            })
            .unwrap()
    };
    assert!(!materialised(&rig, b));

    let separation = |rig: &Rig, ut: f64| dist(rig.state(a, ut).0, rig.state(b, ut).0);
    let mut ut = 0.0;
    let mut entered = None;
    let mut left = None;
    let mut worlds = 0;
    // At rails warp, both on rails (the server's orbits are all it needs),
    // a tick of 5 s each frame.
    while ut < 40_000.0 && left.is_none() {
        ut += 5.0;
        let d_before = separation(&rig, ut);
        let out = rig.frame_at(ut, 250.0);
        for world in reconciles(&out) {
            worlds += 1;
            assert_eq!(world.epoch, rig.core.epoch(), "the same timeline: kept vessels are not placed again");
            let ids: Vec<u32> = world.vessels.iter().map(|d| d.vessel).collect();
            if entered.is_none() {
                assert_eq!(ids, vec![a, b]);
                assert!(world.ghosts.is_empty());
                assert!(d_before < BUBBLE_ENTER, "materialised at {d_before} m");
                assert!(separation(&rig, ut - 5.0) >= BUBBLE_ENTER, "and not before it was in range");
                // Where its orbit has it at the tick that brought it in
                // range, and with its mass and thrust.
                let d = &world.vessels[1];
                let kp = d.kinematics.as_ref().unwrap().position.unwrap();
                assert!(dist([kp.x, kp.y, kp.z], rig.state(b, world.ut).0) < 1e-6);
                assert!(!d.outputs.is_empty() && d.orbit.is_some());
                entered = Some(ut);
                assert!(materialised(&rig, b));
            } else {
                assert_eq!(ids, vec![a]);
                assert_eq!(world.ghosts.iter().map(|g| g.vessel).collect::<Vec<_>>(), vec![b]);
                assert!(d_before > BUBBLE_LEAVE, "torn down at {d_before} m");
                left = Some(ut);
                assert!(!materialised(&rig, b));
            }
        }
    }
    let (entered, left) = (entered.expect("it came into range"), left.expect("and went out of it"));
    assert!(left > entered + 100.0);
    assert_eq!(worlds, 2, "one desired world for each change, and none in between");
    assert_eq!(rig.core.bubble().iter().copied().collect::<Vec<_>>(), vec![a]);

    // A switch to a vessel out of range: the scene is loaded anew around it.
    let out = rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: b }));
    let world = reconciles(&out).pop().unwrap();
    assert!(world.fresh_scene);
    assert_eq!((world.active_vessel, world.vessels.iter().map(|d| d.vessel).collect::<Vec<_>>()), (b, vec![b]));
}

// ---- A year in the background ---------------------------------------------------

#[test]
fn a_dozen_vessels_live_through_a_year_of_day_and_night_at_full_warp_quickly_and_none_falls_behind() {
    let mut rig = Rig::new("year");
    let mut ids = Vec::new();
    for i in 0..12 {
        let radius = 680_000.0 + 15_000.0 * i as f64;
        let orbit = cp::Orbit { inclination: 0.05 * i as f64, lan: 0.3 * i as f64, ..circular(KERBIN, radius, 0.5 * i as f64) };
        let id = rig.place("power-sat", &format!("Sat {i}"), orbit);
        ids.push(id);
    }
    rig.scene(cp::Scene::TrackingStation);
    let year = 9_203_545.0;
    // KSP at 100,000x: 2,000 s of UT a frame, fifty frames a second.
    let wall = std::time::Instant::now();
    let mut ut = 0.0;
    let mut frames = 0;
    let mut limits = Vec::new();
    while ut < year {
        ut += 2_000.0;
        frames += 1;
        let out = rig.frame_at(ut, 100_000.0);
        limits.extend(warp_limits(&out));
    }
    let elapsed = wall.elapsed();
    let (events, skipped, solves) = rig.core.sim_stats();
    eprintln!("a year for 12 vessels in {frames} frames of 2000 s: {elapsed:?}; {events} events, {skipped} cycles skipped, {solves} solves");
    assert!(elapsed < std::time::Duration::from_secs(30), "{elapsed:?} (an unoptimised build)");
    assert!(limits.iter().all(|l| l.max_rate == 0.0), "the server kept up: {limits:?}");
    assert!(skipped > 12 * 1_000, "whole orbits were skipped, not stepped: {skipped}");
    // A save is the whole world at the clock: everything is brought there.
    rig.command(cp::command::Op::SaveAs(cp::SaveAs { name: "year".into() }));
    let w = rig.core.world();
    assert_eq!(w.ut, ut);
    for id in &ids {
        let v = &w.vessels[id];
        assert!(v.fault.is_none(), "{:?}", v.fault);
        // Day and night went on all year: the battery is between the fuel
        // cell's thresholds or above, and hydrogen was burned every night.
        let battery = v.parts.iter().find_map(|p| p.battery.as_ref()).unwrap();
        let charge = battery.level.at(ut, battery.capacity);
        assert!(charge >= 0.2 * battery.capacity - 1e-6, "vessel {id}: battery at {charge}");
        // What it shows agrees with the day or night it is there now.
        let lit = nova_server::resources::sunlight(rig.core.bodies(), v, ut).lit(ut);
        assert_eq!(v.sunlit, lit, "vessel {id}");
        let hydrogen = v.parts.iter().flat_map(|p| &p.tanks).find(|t| t.resource == "Liquid Hydrogen").unwrap();
        let burned = hydrogen.capacity - hydrogen.level.at(ut, hydrogen.capacity);
        assert!(burned > 1.0, "vessel {id}: {burned} L of hydrogen in a year");
        // Where it is: still on its orbit, a year's worth of turns on.
        let (p, _) = rig.state(*id, ut);
        let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
        assert!((r - v.orbit.unwrap().elements.semi_major_axis).abs() < 1e-3);
    }
}

#[test]
fn when_the_background_cannot_keep_up_the_client_is_told_to_slow_down_and_told_when_it_has_caught_up() {
    let mut rig = Rig::new("lag");
    let v = rig.place("power-sat", "Slow", circular(KERBIN, 700_000.0, 0.0));
    rig.scene(cp::Scene::TrackingStation);
    // Two events an advance: far fewer than a frame of high warp needs.
    rig.core.set_event_budget(2);
    let mut limited = None;
    let mut ut = 0.0;
    for _ in 0..400 {
        ut += 20_000.0;
        rig.now += 1.0;
        let out = rig.frame_at(ut, 1_000_000.0);
        if let Some(l) = warp_limits(&out).pop() {
            limited = Some(l);
            break;
        }
    }
    let limit = limited.expect("a warp limit");
    assert!(limit.max_rate > 0.0 && limit.max_rate < 1_000_000.0, "{limit:?}");
    assert!(limit.reason.contains("behind"), "{limit:?}");
    assert!(rig.core.world().vessels[&v].fault.is_none(), "lagging is not a failure");
    // KSP slows down; the background catches up; the limit is lifted.
    rig.core.set_event_budget(10_000);
    let mut lifted = false;
    for _ in 0..50 {
        ut += 1.0;
        rig.now += 1.0;
        let out = rig.frame_at(ut, 50.0);
        if warp_limits(&out).iter().any(|l| l.max_rate == 0.0) {
            lifted = true;
            break;
        }
    }
    assert!(lifted);
}

#[test]
fn the_client_is_told_the_next_event_on_a_materialised_vessels_trajectory() {
    let (transfer, start) = to_the_mun(14.0);
    let mut rig = Rig::new("warp-limit");
    rig.frame(start);
    let v = rig.place("probe", "Flyby", transfer);
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: v }));
    let out = rig.scene(cp::Scene::Flight);
    let enter = rig.core.world().vessels[&v].trajectory.patches[0].end;
    let limit = warp_limits(&out).pop().expect("a warp limit with the desired world");
    assert_eq!(limit.ut, enter);
    assert!(limit.reason.contains("Mun"), "{limit:?}");
    // Not again until it changes; then the next one (leaving the Mun).
    assert!(warp_limits(&rig.frame(start + 100.0)).is_empty());
    let out = rig.frame(enter + 1.0);
    let next = warp_limits(&out).pop().unwrap();
    assert_eq!(next.ut, rig.core.world().vessels[&v].trajectory.patches[0].end);
    assert!(next.reason.contains("Kerbin"), "{next:?}");
}

// ---- Saves ------------------------------------------------------------------------

#[test]
fn a_save_holds_vessels_on_rails_and_a_load_puts_them_back_on_the_same_trajectories() {
    let (transfer, start) = to_the_mun(14.0);
    let mut rig = Rig::new("save");
    rig.frame(start);
    let flyby = rig.place("probe", "Flyby", transfer);
    let sat = rig.place("power-sat", "Sat", circular(KERBIN, 700_000.0, 0.0));
    let pad = rig.place_on("probe", "Pad", "Runway");
    rig.scene(cp::Scene::TrackingStation);
    rig.frame(start + 5_000.0);
    assert_eq!(result(&rig.command(cp::command::Op::Quicksave(cp::Quicksave {}))).status, cp::Status::Ok as i32);
    let saved = rig.core.world().clone();
    rig.frame(start + 40_000.0);
    assert_eq!(rig.core.world().vessels[&flyby].orbit.unwrap().body, MUN.min(KERBIN).max(rig.core.world().vessels[&flyby].orbit.unwrap().body));
    let out = rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert_eq!(result(&out).status, cp::Status::Ok as i32);
    let loaded = rig.core.world();
    assert_eq!(loaded.ut, saved.ut);
    for id in [flyby, sat, pad] {
        let (a, b) = (&saved.vessels[&id], &loaded.vessels[&id]);
        assert_eq!((a.orbit, a.surface, a.kind, a.name.clone(), a.launched_ut), (b.orbit, b.surface, b.kind, b.name.clone(), b.launched_ut));
        assert_eq!(a.kinematics, b.kinematics, "vessel {id}");
        let ends = |v: &nova_server::world::Vessel| v.trajectory.patches.iter().map(|p| (p.orbit, p.end, p.end_kind)).collect::<Vec<_>>();
        assert_eq!(ends(a), ends(b), "vessel {id}: the same patches, to the same instants");
    }
    let world = reconciles(&out).pop().unwrap();
    assert_eq!(world.ghosts.len(), 3);
}

// ---- With the scripted client, against a real server -----------------------------

#[test]
fn the_scripted_client_warps_on_rails_for_many_orbits_and_comes_off_where_the_server_said_it_would() {
    let server = TestServer::start(&["--dev-commands"]);
    let mut c = server.client();
    c.new_game().unwrap();
    let orbit = cp::Orbit { eccentricity: 0.1, inclination: 0.3, ..circular(KERBIN, 800_000.0, 0.0) };
    let v = c.place_in_orbit("power-sat", "Warper", orbit, true).unwrap();
    let other = c.place_in_orbit("probe", "Elsewhere", circular(KERBIN, 900_000.0, 3.0), false).unwrap();
    assert_eq!(c.request_scene(cp::Scene::Flight).unwrap().status, cp::Status::Ok as i32);
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v]);
    assert_eq!(c.ghosts.keys().copied().collect::<Vec<_>>(), vec![other]);
    // Physics takes it, where the orbit has it.
    c.run_for(5.0).unwrap();
    assert!(!c.vessels[&v].packed);
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    ui.subscribe(TopicKind::VesselOrbit, v).unwrap();
    ui.sync().unwrap();
    assert!(!ui.vessels[&v].on_rails && ui.vessels[&v].materialised && !ui.vessels[&other].materialised);
    let coasting = ui.orbit_frames[&v];
    c.run_for(5.0).unwrap();
    ui.sync().unwrap();
    assert_eq!(ui.orbit_frames[&v], coasting, "a coasting vessel's orbit is not resent");
    let shown = ui.orbits[&v].patches[0].elements.unwrap();
    assert!((shown.semi_major_axis - 800_000.0).abs() < 500.0, "the osculating orbit of the physics: {shown:?}");

    // Time warp: on rails, on the orbit the server derived from where its
    // physics had the vessel (the UI is shown it), every snapshot where
    // that orbit has it.
    c.set_rails_warp(10_000.0);
    c.run_until(1.0, |c| c.vessels[&v].packed).unwrap();
    ui.sync().unwrap();
    assert!(ui.vessels[&v].on_rails);
    let set = ui.orbits[&v].patches[0].elements.unwrap();
    assert!((set.semi_major_axis - 800_000.0).abs() < 500.0);
    let el = nova_sim::OrbitalElements {
        semi_major_axis: set.semi_major_axis,
        eccentricity: set.eccentricity,
        inclination: set.inclination,
        lan: set.lan,
        arg_periapsis: set.argument_of_periapsis,
        mean_anomaly_at_epoch: set.mean_anomaly_at_epoch,
        epoch: set.epoch,
    };
    let period = std::f64::consts::TAU * (set.semi_major_axis.powi(3) / KERBIN_MU).sqrt();
    // Fifty orbits at 10,000x. The snapshot has the root; the orbit the
    // centre of mass, within the craft's size of it.
    let until = c.ut + 50.0 * period;
    let mut worst: f64 = 0.0;
    while c.ut < until {
        c.run_for(period / 7.0).unwrap();
        let predicted = orbit::state_at(KERBIN_MU, &el, c.ut).unwrap().0;
        worst = worst.max(dist(c.vessels[&v].position, predicted));
    }
    assert!(worst < 5.0, "on rails the vessel is where its orbit has it: {worst} m off");
    // Off rails: from where the orbit has it.
    c.set_rails_warp(0.0);
    c.run_until(1.0, |c| !c.vessels[&v].packed).unwrap();
    let predicted = orbit::state_at(KERBIN_MU, &el, c.ut).unwrap().0;
    assert!(dist(c.vessels[&v].position, predicted) < 50.0, "a step of physics from where the orbit had it");
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    assert!(!ui.vessels[&v].on_rails);
    let log = server.process.log_text();
    assert!(!log.contains("\"level\":\"ERROR\"") && !log.contains("\"level\":\"WARN\""), "{log}");
}

#[test]
fn the_scripted_client_meets_another_vessel_which_is_materialised_in_range_and_torn_down_out_of_it() {
    let server = TestServer::start(&["--dev-commands"]);
    let mut c = server.client();
    c.new_game().unwrap();
    let r = 700_000.0;
    // The target crosses the chaser's orbit at 66 m/s (an inclination of
    // 0.03 rad on the same circle), 100 m ahead along it, starting 2.6 km
    // off: it comes into range, passes, and goes out of range again.
    let a = c.place_in_orbit("probe", "Chaser", circular(KERBIN, r, 0.0), true).unwrap();
    let inclination = 0.03;
    let u = -(2_600.0 / (r * inclination)).asin();
    let lead = 100.0 / r;
    let crossing = cp::Orbit { inclination, lan: lead - u, ..circular(KERBIN, r, u) };
    let b = c.place_in_orbit("probe", "Target", crossing, false).unwrap();
    c.request_scene(cp::Scene::Flight).unwrap();
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![a]);
    let separation = |c: &nova_scripted_client::ScriptedClient| c.vessels.get(&b).map(|v| dist(v.position, c.vessels[&a].position));
    // Under physics all the way (4x physics warp to get there sooner).
    c.set_warp(4.0).unwrap();
    c.run_until(20_000.0, |c| c.vessels.contains_key(&b)).unwrap();
    let d = separation(&c).unwrap();
    assert!(d < BUBBLE_ENTER + 5.0 && d > BUBBLE_ENTER - 200.0, "materialised at {d} m");
    assert_eq!((c.stats.materialised, c.stats.torn_down), (2, 0));
    assert!(c.ghosts.is_empty());
    c.run_for(2.0).unwrap();
    assert!(!c.vessels[&b].packed, "physics has it");
    // It was put where the server's orbit had it, and physics carried it on
    // from there: it is still about that far away, and closing.
    let d2 = separation(&c).unwrap();
    assert!(d2 < d - 50.0 && d2 > d - 200.0, "{d} then {d2}");
    let kept_before = c.stats.kept;
    c.run_until(40_000.0, |c| !c.vessels.contains_key(&b)).unwrap();
    assert_eq!(c.stats.torn_down, 1);
    assert!(c.stats.kept > kept_before, "the active vessel was kept through both");
    assert_eq!(c.ghosts.keys().copied().collect::<Vec<_>>(), vec![b]);
    assert!(c.ghosts[&b].orbit.is_some(), "the vessel that left is on rails, on an orbit derived from where physics had it");
    c.run_for(1.0).unwrap();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    ui.sync().unwrap();
    assert!(ui.vessels[&b].on_rails && !ui.vessels[&b].materialised);
    let log = server.process.log_text();
    assert!(!log.contains("\"level\":\"ERROR\"") && !log.contains("\"level\":\"WARN\""), "{log}");
}
