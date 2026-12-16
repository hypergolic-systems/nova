//! A vessel's engines in flight, through both channels with the core
//! in-process (specs/design/engines.md ENG-16, ENG-20; specs/design/staging.md
//! STAGE-60; specs/topic-protocol.md §5.7, §5.8): what each engine is doing on
//! `VESSEL_PROPULSION`, and what is burning now on `VESSEL_STAGING`, worked
//! out again while it burns.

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
    seq: u64,
    ut: f64,
    next: u32,
    vessel: u32,
    throttle: f64,
    propulsion: Vec<(f64, tp::VesselPropulsion)>,
    staging: Vec<(f64, tp::VesselStaging)>,
}

impl Rig {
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
            },
            Catalog::builtin().clone(),
        );
        let mut rig =
            Rig { core, data_dir, now: 0.0, seq: 0, ut: 0.0, next: 1, vessel: 0, throttle: 0.0, propulsion: vec![], staging: vec![] };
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

    /// One KSP frame `dt` seconds after the last, in game time and in real
    /// time, at the rig's throttle.
    fn frame(&mut self, dt: f64) -> Output {
        self.seq += 1;
        self.ut += dt;
        self.now += dt;
        let input = cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            ut: self.ut,
            warp_rate: 1.0,
            separations_applied: u32::MAX,
            controls: Some(cp::Controls { vessel: self.vessel, throttle: self.throttle, ..Default::default() }),
            ..Default::default()
        };
        self.control(cp::client_to_server::Kind::Frame(input))
    }

    fn stage(&mut self) {
        self.command(cp::command::Op::Stage(cp::Stage {}));
        self.frame(0.02);
    }

    fn engines(&self) -> Vec<tp::EngineStatus> {
        self.propulsion.last().expect("a VESSEL_PROPULSION frame").1.engines.clone()
    }

    fn states(&self) -> Vec<EngineState> {
        self.engines().iter().map(|e| e.state()).collect()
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
