//! The resource simulations on worker threads (architecture §6, D26), with
//! the core driven directly through both protocols.
//!
//! The invariant: what the server sends and what it holds are the same,
//! byte for byte, on any number of worker threads, and the same every time.
//! Checked over a session that has everything the threads touch: many
//! vessels on rails at high warp, some watched by a UI and so kept at the
//! clock while the rest lag and catch up once a second; an event budget
//! too small for the warp rate, so that the server asks KSP to slow down
//! and later lifts the limit; a save and a quicksave (each a catch-up of
//! everything first); a quickload. Before all that, a vessel is flown with
//! SAS and RCS on, spinning, under the player's input, its answers applied
//! at varying delays: attitude control and the booking of what its wheels
//! and thrusters were applied for.

mod common;

use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::core::{Config, Core, Input, Output};
use nova_server::save;
use tp::TopicKind;

const KSP: u64 = 1;
const UI: u64 = 2;
const KERBIN: u32 = 1;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-threads-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Everything the session produced, exactly: each output as its messages'
/// encoded bytes, and the encoded world wherever the script looked.
#[derive(PartialEq, Default)]
struct Record {
    steps: Vec<(String, Vec<Vec<u8>>, Vec<Vec<u8>>)>,
    worlds: Vec<(String, Vec<u8>)>,
    warp_limits: Vec<(f64, f64)>,
    stats: (u64, u64, u64),
}

impl Record {
    fn first_difference(&self, other: &Record) -> Option<String> {
        for (i, (a, b)) in self.steps.iter().zip(&other.steps).enumerate() {
            if a != b {
                return Some(format!("output {i} ({} / {}) differs", a.0, b.0));
            }
        }
        if self.steps.len() != other.steps.len() {
            return Some(format!("{} outputs against {}", self.steps.len(), other.steps.len()));
        }
        for (a, b) in self.worlds.iter().zip(&other.worlds) {
            if a != b {
                return Some(format!("the world at {:?} differs", a.0));
            }
        }
        (self != other).then(|| "counters or warp limits differ".to_string())
    }
}

struct Rig {
    core: Core,
    now: f64,
    /// The warp last asked for (SetWarp).
    asked: f64,
    seq: u64,
    next_command: u32,
    next_sub: u32,
    record: Record,
}

impl Rig {
    /// The server's clock moves only on its ticks (architecture §6): tick
    /// it to `ut`, or the first tick past it. Everything they sent.
    fn tick_to(&mut self, ut: f64) -> Output {
        let mut all = Output::default();
        // A long way at real time is crossed at rails warp, as KSP warping
        // there would have.
        let gap = ut - self.core.ut();
        let warped = gap > 60.0 && self.core.warp_rate() <= 4.0;
        if warped {
            let rate = (gap / 0.02).min(nova_server::core::MAX_WARP);
            self.feed("warp", Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: u32::MAX, op: Some(cp::command::Op::SetWarp(cp::SetWarp { rate })) })) }));
        }
        while self.core.ut() < ut - 1e-9 {
            let tick = self.core.tick();
            let out = self.feed("tick", Input::Tick);
            all.control.extend(out.control);
            all.close_control.extend(out.close_control);
            all.topics.extend(out.topics);
            all.close_topics.extend(out.close_topics);
            if self.core.tick() == tick {
                break;
            }
        }
        if warped {
            let rate = 1.0;
            self.feed("warp", Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: u32::MAX, op: Some(cp::command::Op::SetWarp(cp::SetWarp { rate })) })) }));
        }
        all
    }

    fn new(name: &str, workers: usize) -> Rig {
        let mut core = Core::new(Config {
            data_dir: data_dir(name),
            dev: false,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
        });
        core.set_sim_workers(workers);
        let mut rig = Rig { core, now: 0.0, asked: 1.0, seq: 0, next_command: 1, next_sub: 1, record: Record::default() };
        rig.feed("open", Input::ControlOpened(KSP));
        rig.control("hello", cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        rig.feed("ui", Input::TopicOpened(UI));
        rig.feed(
            "ui hello",
            Input::Topic(UI, tp::ClientMessage { kind: Some(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() })) }),
        );
        rig.command("new game", cp::command::Op::NewGame(cp::NewGame::default()));
        rig
    }

    fn feed(&mut self, label: &str, input: Input) -> Output {
        use prost::Message;
        self.now += 0.02;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.control {
            if let Some(cp::server_to_client::Kind::WarpLimit(w)) = &m.kind {
                self.record.warp_limits.push((w.ut, w.max_rate));
            }
        }
        self.record.steps.push((
            label.to_string(),
            out.control.iter().map(|(_, m)| m.encode_to_vec()).collect(),
            out.topics.iter().map(|(_, m)| m.encode_to_vec()).collect(),
        ));
        out
    }

    fn control(&mut self, label: &str, kind: cp::client_to_server::Kind) -> Output {
        self.feed(label, Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn command(&mut self, label: &str, op: cp::command::Op) -> cp::CommandResult {
        let id = self.next_command;
        self.next_command += 1;
        let out = self.control(label, cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
        let result = out
            .control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.clone()),
                _ => None,
            })
            .expect("a command result");
        assert_eq!(result.status, cp::Status::Ok as i32, "{label}: {}", result.message);
        result
    }

    fn subscribe(&mut self, kind: TopicKind, id: u32) {
        let sub = self.next_sub;
        self.next_sub += 1;
        self.feed(
            "subscribe",
            Input::Topic(
                UI,
                tp::ClientMessage {
                    kind: Some(tp::client_message::Kind::Subscribe(tp::Subscribe { sub, topic: Some(tp::TopicRef { kind: kind as i32, id }) })),
                },
            ),
        );
    }

    fn place(&mut self, craft: &str, i: usize) -> u32 {
        let orbit = cp::Orbit {
            body: KERBIN,
            semi_major_axis: 680_000.0 + 11_000.0 * (i % 29) as f64,
            inclination: 0.05 * (i % 9) as f64,
            lan: 0.3 * (i % 13) as f64,
            mean_anomaly_at_epoch: 0.5 * i as f64,
            ..Default::default()
        };
        self.command(
            "place",
            cp::command::Op::DevPlace(cp::DevPlace { craft: craft.into(), name: format!("V{i}"), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: false }),
        )
        .vessel
    }

    /// A frame at `ut` and warp `rate`, `wall` seconds of real time after
    /// the last input.
    fn frame(&mut self, ut: f64, rate: f64, wall: f64) -> Output {
        self.seq += 1;
        self.now += wall - 0.02;
        if rate != self.asked {
            self.asked = rate;
            self.command("warp", cp::command::Op::SetWarp(cp::SetWarp { rate }));
        }
        self.tick_to(ut);
        let frame = cp::FrameInput { seq: self.seq, epoch: self.core.epoch(), separations_applied: u32::MAX, ..Default::default() };
        self.control("frame", cp::client_to_server::Kind::Frame(frame))
    }

    /// A physics frame in flight at `ut`: `vessels` in the bubble, the
    /// player's `controls`, `events`, and the answers up to `lag` frames
    /// back applied.
    fn fly(&mut self, ut: f64, vessels: Vec<cp::VesselInput>, controls: cp::Controls, events: Vec<cp::Event>, lag: u64) -> Output {
        self.seq += 1;
        self.tick_to(ut);
        let frame = cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            vessels,
            controls: Some(controls),
            events,
            separations_applied: u32::MAX,
            applied: self.seq.saturating_sub(1 + lag),
            ..Default::default()
        };
        self.control("fly", cp::client_to_server::Kind::Frame(frame))
    }

    fn look(&mut self, label: &str) {
        self.record.worlds.push((label.to_string(), save::encode(self.core.world())));
    }
}

/// The session. Returns its record and how often groups were fanned out.
fn session(name: &str, workers: usize, vessels: usize) -> (Record, u64) {
    let mut rig = Rig::new(name, workers);
    let crafts = ["power-sat", "power-sat", "probe", "power-sat", "two-stage"];
    let ids: Vec<u32> = (0..vessels).map(|i| rig.place(crafts[i % crafts.len()], i)).collect();
    let mut ut = 0.0;
    // Attitude control: the `attitude` craft flown with SAS and RCS on,
    // spinning, pitched and translated by the player, its answers applied
    // zero to two frames late.
    rig.command("geometry", cp::command::Op::ReportPartGeometry(nova_scripted_client::physics::geometry_report()));
    let flown = rig
        .command(
            "place flown",
            cp::command::Op::DevPlace(cp::DevPlace {
                craft: "attitude".into(),
                name: "Flown".into(),
                place: Some(cp::dev_place::Place::Orbit(cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() })),
                activate: true,
            }),
        )
        .vessel;
    rig.command("flight", cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    rig.command("sas", cp::command::Op::ToggleSas(cp::ToggleSas { vessel: flown }));
    rig.command("rcs", cp::command::Op::ToggleRcs(cp::ToggleRcs { vessel: flown }));
    let k = rig.core.world().vessels[&flown].kinematics;
    let v3 = |a: [f64; 3]| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    let hydrazine = |rig: &Rig| -> f64 {
        let w = rig.core.world();
        w.vessels[&flown].parts.iter().flat_map(|p| &p.tanks).filter(|t| t.resource == "Hydrazine").map(|t| t.level.at(w.ut, t.capacity)).sum()
    };
    let full = hydrazine(&rig);
    for i in 0..60u64 {
        ut += 0.02;
        let spin = [0.3 - 0.005 * i as f64, -0.2, 0.1];
        let input = cp::VesselInput {
            vessel: flown,
            kinematics: Some(cp::Kinematics {
                body: k.body,
                position: v3(k.position),
                velocity: v3(k.velocity),
                rotation: Some(cp::Quatd { x: k.rotation[0], y: k.rotation[1], z: k.rotation[2], w: k.rotation[3] }),
                angular_velocity: v3(spin),
                situation: cp::Situation::Orbiting as i32,
            }),
            ..Default::default()
        };
        let pitch = if i < 30 { 1.0 } else { 0.0 };
        let controls = cp::Controls { vessel: flown, pitch, rcs_translation: v3([0.0, 0.5, 0.0]), ..Default::default() };
        // Physics takes it off rails in the first frame.
        let events = if i == 0 { vec![cp::Event { kind: Some(cp::event::Kind::OffRails(cp::OffRails { vessel: flown })) }] } else { vec![] };
        rig.fly(ut, vec![input], controls, events, i % 3);
    }
    rig.look("after attitude control");
    assert!(hydrazine(&rig) < full, "RCS was meant to fire and be booked");
    rig.command("tracking station", cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::TrackingStation as i32 }));
    // A UI watches a few of them: those are kept at the clock.
    for id in ids.iter().step_by(7) {
        rig.subscribe(TopicKind::VesselPower, *id);
        rig.subscribe(TopicKind::VesselTanks, *id);
    }
    // Ordinary rates: everything every frame.
    for _ in 0..40 {
        ut += 0.5;
        rig.frame(ut, 25.0, 0.02);
    }
    rig.look("after ordinary rates");
    // High warp: the watched every frame, the rest once a second of real
    // time (fifty frames), each in one span with whole orbits skipped.
    for _ in 0..260 {
        ut += 2_000.0;
        rig.frame(ut, 100_000.0, 0.02);
    }
    rig.look("lagging at high warp");
    assert!(rig.core.world().vessels.len() == vessels + 1);
    // A save is the whole world at the clock.
    rig.command("save", cp::command::Op::SaveAs(cp::SaveAs { name: "threads".into() }));
    rig.look("saved");
    let skipped = rig.core.sim_stats().1;
    assert!(skipped > 1_000, "whole orbits were meant to be skipped: {skipped}");
    // Too few events allowed for the rate: the background falls behind and
    // KSP is asked to slow down.
    rig.core.set_event_budget(2);
    let before = rig.record.warp_limits.len();
    // (Behind by more than three seconds of real time at the rate: 150
    // ticks of 20,000 s.)
    for _ in 0..40 {
        ut += 100_000.0;
        rig.frame(ut, 1_000_000.0, 1.0);
    }
    assert!(rig.record.warp_limits[before..].iter().any(|(_, max)| *max > 0.0), "the server was meant to fall behind");
    rig.look("behind");
    rig.core.set_event_budget(10_000);
    let before = rig.record.warp_limits.len();
    for _ in 0..40 {
        ut += 1.0;
        rig.frame(ut, 50.0, 1.0);
    }
    assert!(rig.record.warp_limits[before..].iter().any(|(_, max)| *max == 0.0), "the limit was meant to be lifted");
    rig.look("caught up");
    // Quicksave, carry on, and come back to it.
    rig.command("quicksave", cp::command::Op::Quicksave(cp::Quicksave {}));
    rig.look("quicksaved");
    for _ in 0..60 {
        ut += 2_000.0;
        rig.frame(ut, 100_000.0, 0.02);
    }
    rig.look("carried on");
    rig.command("quickload", cp::command::Op::Quickload(cp::Quickload {}));
    rig.look("quickloaded");
    for _ in 0..60 {
        ut += 2_000.0;
        rig.frame(ut, 100_000.0, 0.02);
    }
    rig.command("save again", cp::command::Op::SaveAs(cp::SaveAs { name: "threads-2".into() }));
    rig.look("the end");
    rig.record.stats = rig.core.sim_stats();
    let fan_outs = rig.core.sim_fan_outs();
    (rig.record, fan_outs)
}

fn assert_same(a: &Record, b: &Record, what: &str) {
    if let Some(d) = a.first_difference(b) {
        panic!("{what}: {d}");
    }
}

#[test]
fn the_server_sends_and_holds_the_same_bytes_on_one_thread_and_on_many() {
    let (serial, fan_outs) = session("serial", 1, 36);
    assert_eq!(fan_outs, 0);
    for workers in [3, 0] {
        let (parallel, fan_outs) = session(&format!("parallel-{workers}"), workers, 36);
        assert!(fan_outs > 20, "{workers} workers: the groups were meant to be fanned out ({fan_outs})");
        assert_same(&serial, &parallel, &format!("1 worker against {workers}"));
    }
}

#[test]
fn a_session_on_many_threads_is_the_same_every_time() {
    let (first, _) = session("again-0", 8, 24);
    for i in 1..3 {
        let (next, _) = session(&format!("again-{i}"), 8, 24);
        assert_same(&first, &next, &format!("run {i}"));
    }
}

#[test]
fn many_more_groups_than_workers_through_the_protocol() {
    let (serial, _) = session("stress-serial", 1, 150);
    let (parallel, fan_outs) = session("stress-parallel", 4, 150);
    assert!(fan_outs > 20);
    assert_same(&serial, &parallel, "150 groups: 1 worker against 4");
}

/// The aerodynamic models (aero Decision 11) are built on the worker pool
/// and merged in id order: every model, and its serial, is the same on one
/// worker and on four.
#[test]
fn aero_models_are_the_same_bytes_on_any_number_of_workers() {
    use nova_server::aero::AeroModels;
    use nova_server::pool::Pool;
    let mut rig = Rig::new("aero", 1);
    let crafts = ["two-stage", "power-sat", "probe", "drop-tanks", "solid-boosters"];
    let ids: Vec<u32> = (0..8).map(|i| rig.place(crafts[i % crafts.len()], i)).collect();
    let world = rig.core.world();
    let models = |workers: usize| {
        let mut m = AeroModels::default();
        let built = m.build_now(&Pool::new(workers), world, &ids, world.ut);
        assert_eq!(built, ids, "every vessel built, in id order");
        ids.iter().map(|id| format!("{:?}", m.get(*id).expect("a model"))).collect::<Vec<String>>()
    };
    let serial = models(1);
    assert_eq!(serial, models(4), "one worker against four");
}
