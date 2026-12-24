//! A vessel's engines in flight, through both channels with the core
//! in-process (specs/design/engines.md ENG-16, ENG-20; specs/design/staging.md
//! STAGE-60; specs/topic-protocol.md §5.7, §5.8): what each engine is doing on
//! `VESSEL_PROPULSION`, and what is burning now on `VESSEL_STAGING`, worked
//! out again while it burns.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::catalog::Catalog;
use nova_server::core::{Config, Core, Input, Output};
use tp::server_event::Kind as Ev;
use tp::topic_data::Payload;
use tp::{EngineState, TopicKind};

const KSP: u64 = 1;
const UI: u64 = 2;

/// The core on the fixture parts, KSP and a UI connected, `two-stage`
/// launched (firing order: booster engine; decoupler; upper engine), the UI
/// subscribed to its propulsion and staging.
struct Rig {
    core: Core,
    data_dir: PathBuf,
    now: f64,
    ut: f64,
    next: u32,
    vessel: u32,
    throttle: f64,
    propulsion: Vec<(f64, tp::VesselPropulsion)>,
    staging: Vec<(f64, tp::VesselStaging)>,
    /// What KSP holds of each part, as it keeps it: the last output sent.
    outputs: BTreeMap<u32, cp::PartOutput>,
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
            self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: u32::MAX, op: Some(cp::command::Op::SetWarp(cp::SetWarp { rate })) })) }));
        }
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
        if warped {
            let rate = 1.0;
            self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: u32::MAX, op: Some(cp::command::Op::SetWarp(cp::SetWarp { rate })) })) }));
        }
        all
    }

    fn new(name: &str) -> Rig {
        let data_dir = std::env::temp_dir().join(format!("nova-propulsion-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        let core = Core::with_catalog(
            Config {
                data_dir: data_dir.clone(),
                dev: false,
                dev_commands: false,
                token: "t".into(),
                build: "b".into(),
                instance: "i".into(),
                topics_url: "ws://x/topics".into(),
                log_path: String::new(),
                journal: false,
                nova_terrain: false,
                rules: Default::default(),
            },
            Catalog::builtin().clone(),
        );
        let mut rig =
            Rig { core, data_dir, now: 0.0, ut: 0.0, next: 1, vessel: 0, throttle: 0.0, propulsion: vec![], staging: vec![], outputs: BTreeMap::new() };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), ..Default::default() }));
        rig.vessel = out.vessel;
        rig.frame(0.02);
        for (sub, kind) in [(1, TopicKind::VesselPropulsion), (2, TopicKind::VesselStaging)] {
            rig.topic(tp::client_message::Kind::Subscribe(tp::Subscribe {
                sub,
                topic: Some(tp::TopicRef { kind: kind as i32, id: rig.vessel }),
            }));
        }
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.control {
            let sent: Vec<&cp::PartOutput> = match &m.kind {
                Some(cp::server_to_client::Kind::Reconcile(r)) => r.vessels.iter().flat_map(|v| &v.outputs).collect(),
                Some(cp::server_to_client::Kind::PartUpdates(u)) => u.vessels.iter().flat_map(|v| &v.parts).collect(),
                _ => continue,
            };
            self.outputs.extend(sent.into_iter().map(|o| (o.part, o.clone())));
        }
        for (_, m) in &out.topics {
            for e in &m.events {
                if let Some(Ev::Data(d)) = &e.kind {
                    match &d.payload {
                        Some(Payload::Propulsion(p)) => {
                            assert!(!d.delta, "VESSEL_PROPULSION is never a delta");
                            self.propulsion.push((self.now, p.clone()));
                        }
                        Some(Payload::Staging(s)) => self.staging.push((self.now, s.clone())),
                        _ => {}
                    }
                }
            }
        }
        out
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) -> Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn topic(&mut self, kind: tp::client_message::Kind) -> Output {
        self.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(kind) }))
    }

    fn command(&mut self, op: cp::command::Op) -> cp::CommandResult {
        let id = self.next;
        self.next += 1;
        let out = self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
        let result = out
            .control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.clone()),
                _ => None,
            })
            .expect("a command result");
        assert_eq!(result.status, cp::Status::Ok as i32, "{}", result.message);
        result
    }

    /// `dt` seconds on, in game time and in real time, at the rig's
    /// throttle (sent on the real-time channel for the first tick).
    fn frame(&mut self, dt: f64) -> Output {
        self.ut += dt;
        self.now += dt;
        let sample = common::controls(&self.core, [0.0; 6], self.throttle);
        let mut out = self.feed(sample);
        let ticked = self.tick_to(self.ut);
        out.control.extend(ticked.control);
        out.topics.extend(ticked.topics);
        out
    }

    fn stage(&mut self) {
        self.command(cp::command::Op::Stage(cp::Stage {}));
        self.frame(0.02);
    }

    /// A command from the UI: its status and message.
    fn ui(&mut self, op: tp::command::Op) -> (i32, String) {
        let id = 1000 + self.next;
        self.next += 1;
        let out = self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        out.topics
            .iter()
            .flat_map(|(_, m)| &m.events)
            .find_map(|e| match &e.kind {
                Some(Ev::Result(r)) if r.id == id => Some((r.status, r.message.clone())),
                _ => None,
            })
            .expect("a command result")
    }

    fn set_running(&mut self, part: u32, running: bool) -> (i32, String) {
        self.ui(tp::command::Op::SetEngineRunning(tp::SetEngineRunning { part, running }))
    }

    fn engines(&self) -> Vec<tp::EngineStatus> {
        self.propulsion.last().expect("a VESSEL_PROPULSION frame").1.engines.clone()
    }

    fn states(&self) -> Vec<EngineState> {
        self.engines().iter().map(|e| e.state()).collect()
    }

    /// KSP, which draws an engine and plays its sounds from what it was
    /// last sent (ENG-23), knows each engine's state and thrust as the UI
    /// does; and no part without an engine has a state.
    fn check_ksp(&self) {
        let engines = self.engines();
        for e in &engines {
            let o = self.outputs.get(&e.part).expect("KSP was sent every engine");
            assert_eq!(o.engine_state as i32, e.state as i32, "KSP's state of the engine is the UI's: {e:?}");
            assert_eq!(o.thrust, e.thrust, "and its thrust: {e:?}");
        }
        for (part, o) in &self.outputs {
            assert_eq!(o.engine_state() == cp::EngineState::Unspecified, engines.iter().all(|e| e.part != *part), "{o:?}");
        }
    }

    fn last_staging(&self) -> tp::VesselStaging {
        self.staging.last().expect("a VESSEL_STAGING frame").1.clone()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

/// What every frame promises: an engine's thrust is never more than its
/// rating, and it gives thrust exactly when it is burning.
fn check(p: &tp::VesselPropulsion) {
    for e in &p.engines {
        assert!(e.thrust >= 0.0 && e.thrust <= e.rated_thrust * (1.0 + 1e-9), "thrust within its rating: {e:?}");
        assert_eq!(e.thrust > 0.0, e.state() == EngineState::Burning, "thrust exactly when burning: {e:?}");
    }
}

#[test]
fn eng_20_every_engine_has_a_state_its_thrust_and_its_rating() {
    let mut rig = Rig::new("states");
    // Before anything fires: two engines, both off.
    assert_eq!(rig.states(), vec![EngineState::Off, EngineState::Off]);
    assert!(rig.engines().iter().all(|e| e.rated_thrust > 0.0 && e.thrust == 0.0));

    // Staged with the throttle shut: the booster is ignited and idle (ENG-9).
    rig.stage();
    let booster = rig.engines().iter().position(|e| e.state() != EngineState::Off).expect("the booster ignited");
    assert_eq!(rig.engines()[booster].state(), EngineState::Idle);

    // Throttle up: it burns at its rating (ENG-10), and the frame says the throttle.
    rig.throttle = 1.0;
    rig.frame(0.02);
    let p = rig.propulsion.last().unwrap().1.clone();
    check(&p);
    assert_eq!(p.throttle, 1.0);
    let e = &p.engines[booster];
    assert_eq!(e.state(), EngineState::Burning);
    assert!((e.thrust - e.rated_thrust).abs() <= 1e-6 * e.rated_thrust, "full thrust at full throttle: {e:?}");

    // Half throttle: half the thrust.
    rig.throttle = 0.5;
    rig.frame(0.02);
    let e = rig.engines()[booster].clone();
    assert!((e.thrust - 0.5 * e.rated_thrust).abs() <= 1e-6 * e.rated_thrust, "half thrust at half throttle: {e:?}");

    // The upper engine stays off until its own stage fires.
    let upper = 1 - booster;
    assert_eq!(rig.engines()[upper].state(), EngineState::Off);
}

#[test]
fn eng_16_an_engine_that_runs_dry_with_the_throttle_up_has_flamed_out_and_idles_when_it_is_shut() {
    let mut rig = Rig::new("flameout");
    rig.stage();
    rig.throttle = 1.0;
    rig.frame(0.02);
    let booster = rig.engines().iter().position(|e| e.state() == EngineState::Burning).expect("the booster burning");
    for _ in 0..2000 {
        if rig.engines()[booster].state() != EngineState::Burning {
            break;
        }
        rig.frame(1.0);
    }
    for (_, p) in &rig.propulsion {
        check(p);
    }
    assert_eq!(rig.engines()[booster].state(), EngineState::FlamedOut, "out of propellant with the throttle up");
    assert_eq!(rig.engines()[booster].thrust, 0.0);
    rig.throttle = 0.0;
    rig.frame(0.02);
    assert_eq!(rig.engines()[booster].state(), EngineState::Idle, "the mark clears when the throttle is brought to zero");
}

#[test]
fn stage_60_what_is_burning_has_its_figures_and_they_follow_the_burn() {
    let mut rig = Rig::new("burning");
    // Nothing ignited: nothing is burning.
    assert!(rig.last_staging().burning.is_none(), "no figures for a burn before any engine is lit");

    rig.stage();
    rig.throttle = 1.0;
    rig.frame(0.02);
    let first = rig.last_staging().burning.expect("the booster's figures while it burns");
    assert!(first.delta_v > 0.0 && first.burn_time > 0.0 && first.twr > 0.0, "{first:?}");

    // Burn on: the figures are worked out again, at most every second of
    // real time, and what is left falls as the propellant goes.
    let frames_before = rig.staging.len();
    for _ in 0..10 {
        rig.frame(0.25);
    }
    let refreshed: Vec<(f64, tp::StagePreview)> =
        rig.staging[frames_before..].iter().filter_map(|(t, s)| s.burning.clone().map(|b| (*t, b))).collect();
    assert!(!refreshed.is_empty(), "the burning figures are sent again while it burns");
    for w in rig.staging.windows(2) {
        let same_stages = w[0].1.stages == w[1].1.stages;
        if same_stages {
            assert!(w[1].0 - w[0].0 >= 1.0 - 1e-9, "a refresh comes no sooner than a second after the last");
        }
    }
    let later = &refreshed.last().unwrap().1;
    assert!(later.delta_v < first.delta_v, "delta-v left falls as it burns: {} then {}", first.delta_v, later.delta_v);
    assert!(later.burn_time < first.burn_time, "burn time left falls as it burns");

    // Burnt out: nothing is burning, and the frame says so.
    for _ in 0..2000 {
        if rig.engines().iter().all(|e| e.state() != EngineState::Burning) {
            break;
        }
        rig.frame(1.0);
    }
    rig.frame(1.0);
    assert!(rig.last_staging().burning.is_none(), "no figures once nothing can burn");
}

#[test]
fn eng_11_an_ignited_engine_is_shut_down_and_started_again_from_the_ui() {
    let mut rig = Rig::new("stop-start");
    rig.stage();
    // What the vessel's tanks do with nothing burning: boil-off alone.
    let rates = |rig: &Rig| -> f64 { rig.core.world().vessels[&rig.vessel].parts.iter().flat_map(|p| &p.tanks).map(|t| t.level.rate.abs()).sum() };
    let idle = rates(&rig);
    rig.throttle = 1.0;
    rig.frame(0.02);
    let booster = rig.engines().iter().find(|e| e.state() == EngineState::Burning).expect("the booster burning").clone();

    // STOP: it is off and gives nothing, though the throttle is up.
    let (status, message) = rig.set_running(booster.part, false);
    assert_eq!(status, tp::CommandStatus::Ok as i32, "{message}");
    rig.frame(0.02);
    let e = rig.engines().into_iter().find(|e| e.part == booster.part).unwrap();
    assert_eq!((e.state(), e.shut_down, e.thrust), (EngineState::Off, true, 0.0), "a shut-down engine ignores the throttle");
    assert!((rates(&rig) - idle).abs() < 1e-9, "nothing burns while it is shut down: only boil-off goes");
    assert!(rig.last_staging().burning.is_none(), "nothing is burning");

    // START: it burns again, and nothing was consumed by the restart.
    let (status, _) = rig.set_running(booster.part, true);
    assert_eq!(status, tp::CommandStatus::Ok as i32);
    rig.frame(0.02);
    let e = rig.engines().into_iter().find(|e| e.part == booster.part).unwrap();
    assert_eq!((e.state(), e.shut_down), (EngineState::Burning, false));

    // As often as the player likes.
    for _ in 0..3 {
        assert_eq!(rig.set_running(booster.part, false).0, tp::CommandStatus::Ok as i32);
        assert_eq!(rig.set_running(booster.part, true).0, tp::CommandStatus::Ok as i32);
    }
}

#[test]
fn eng_23_ksp_is_told_each_change_of_an_engines_state_and_nothing_between() {
    let mut rig = Rig::new("told");
    rig.check_ksp();
    // Staged with the throttle shut: the thrust does not change, the state does.
    rig.stage();
    rig.check_ksp();
    let booster = rig.engines().iter().find(|e| e.state() == EngineState::Idle).expect("the booster lit").part;
    let seen = |rig: &Rig| rig.outputs[&booster].engine_state();
    rig.throttle = 1.0;
    rig.frame(0.02);
    rig.check_ksp();
    assert_eq!(seen(&rig), cp::EngineState::Burning);
    // Shut down with the throttle up: off, not flamed out (ENG-11).
    rig.set_running(booster, false);
    rig.frame(0.02);
    rig.check_ksp();
    assert_eq!(seen(&rig), cp::EngineState::Off);
    rig.set_running(booster, true);
    rig.frame(0.02);
    rig.check_ksp();
    // Run dry with the throttle up: flamed out, once (ENG-16).
    let mut changes = Vec::new();
    for _ in 0..200 {
        let before = seen(&rig);
        rig.frame(1.0);
        rig.check_ksp();
        if seen(&rig) != before {
            changes.push(seen(&rig));
        }
    }
    assert_eq!(changes, vec![cp::EngineState::FlamedOut]);
    // The throttle shut: the mark clears, with no thrust before or after.
    rig.throttle = 0.0;
    rig.frame(0.02);
    rig.check_ksp();
    assert_eq!(seen(&rig), cp::EngineState::Idle);
    // Nothing changes: nothing more is said of the engine.
    let said = |out: &Output| {
        out.control.iter().any(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::PartUpdates(u)) => u.vessels.iter().flat_map(|v| &v.parts).any(|o| o.part == booster),
            _ => false,
        })
    };
    let quiet = rig.frame(1.0);
    assert!(!said(&quiet), "an engine at rest is not told again");
}

#[test]
fn eng_11_an_engine_not_yet_staged_is_refused_and_says_why_by_title() {
    let mut rig = Rig::new("not-staged");
    let upper = rig.engines()[0].part;
    let (status, message) = rig.set_running(upper, true);
    assert_eq!(status, tp::CommandStatus::Refused as i32);
    assert!(message.contains("has not been staged") && !message.chars().any(|c| c.is_ascii_digit()), "{message}");
    assert_eq!(rig.core.world().vessels[&rig.vessel].part(upper).unwrap().ignited, false, "nothing changes");
}

#[test]
fn eng_11_a_part_that_is_not_an_engine_is_an_unknown_target() {
    let mut rig = Rig::new("not-engine");
    let probe = rig.core.world().vessels[&rig.vessel].parts[0].id;
    assert_eq!(rig.set_running(probe, false).0, tp::CommandStatus::UnknownTarget as i32);
}
