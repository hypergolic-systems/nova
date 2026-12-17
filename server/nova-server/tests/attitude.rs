//! Vessel control state (specs/design/control.md): the SAS and RCS switches
//! from the UI and from KSP's keys, saved with the vessel, shown on
//! VESSEL_CONTROL and told to KSP; the control point.

use std::collections::BTreeMap;
use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::core::{Config, Core, Input, Output};
use tp::server_event::Kind as Ev;
use tp::topic_data::Payload;
use tp::TopicKind;

const KSP: u64 = 1;
const UI: u64 = 2;
const CONTROL: u32 = 1;

/// The core with a KSP client and a UI connected, and what the UI holds of
/// VESSEL_CONTROL.
struct Rig {
    core: Core,
    now: f64,
    seq: u64,
    ut: f64,
    next_command: u32,
    control: BTreeMap<u32, tp::VesselControl>,
    results: Vec<tp::CommandResult>,
    last_frame: Option<cp::FrameOutput>,
}

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-attitude-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The fixture catalogue with a craft whose root is a part that cannot
/// control it and whose second part is a probe core (CTL-12).
fn catalog() -> nova_server::catalog::Catalog {
    use nova_server::catalog::{CraftDef, CraftPart, PartDef};
    let mut c = nova_server::catalog::Catalog::builtin().clone();
    let part = |name: &str, command: bool| PartDef { name: name.into(), title: name.into(), dry_mass: 100.0, command, ..Default::default() };
    c.insert_part_for_test(std::sync::Arc::new(part("ctlPlain", false)));
    c.insert_part_for_test(std::sync::Arc::new(part("ctlCore", true)));
    let craft_part = |p: &str, parent: Option<usize>| CraftPart {
        part: p.into(),
        parent,
        stage: None,
        feeds: vec![],
        placement: Default::default(),
        tanks: None,
        antenna_relay: false,
        shape: Default::default(),
        seat_titles: Vec::new(),
        source: (0, 0),
    };
    c.insert_craft_for_test(CraftDef {
        name: "ctl-two".into(),
        title: "ctl-two".into(),
        root_height: 0.0,
        parts: vec![craft_part("ctlPlain", None), craft_part("ctlCore", Some(0))],
    });
    c
}

impl Rig {
    fn new(name: &str) -> Rig {
        let config = Config {
            data_dir: data_dir(name),
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
        };
        let mut rig = Rig {
            core: Core::with_catalog(config, catalog()),
            now: 0.0,
            seq: 0,
            ut: 0.0,
            next_command: 1,
            control: BTreeMap::new(),
            results: Vec::new(),
            last_frame: None,
        };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        for (conn, message) in &out.topics {
            assert_eq!(*conn, UI);
            for event in &message.events {
                match &event.kind {
                    Some(Ev::Data(d)) => {
                        if let Some(Payload::Control(c)) = &d.payload {
                            self.control.insert(c.vessel, *c);
                        }
                    }
                    Some(Ev::Result(r)) => self.results.push(r.clone()),
                    _ => {}
                }
            }
        }
        for (_, message) in &out.control {
            if let Some(cp::server_to_client::Kind::Frame(f)) = &message.kind {
                self.last_frame = Some(f.clone());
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

    /// A control command; returns the result.
    fn try_command(&mut self, op: cp::command::Op) -> cp::CommandResult {
        let id = self.next_command;
        self.next_command += 1;
        let out = self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
        out.control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.clone()),
                _ => None,
            })
            .expect("a result")
    }

    fn command(&mut self, op: cp::command::Op) -> u32 {
        let r = self.try_command(op);
        assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
        r.vessel
    }

    fn ui_try(&mut self, op: tp::command::Op) -> tp::CommandResult {
        let id = self.next_command;
        self.next_command += 1;
        self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        let result = self.results.last().expect("a result").clone();
        assert_eq!(result.id, id);
        result
    }

    fn ui_command(&mut self, op: tp::command::Op) {
        let r = self.ui_try(op);
        assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    }

    fn subscribe(&mut self, sub: u32, kind: TopicKind, id: u32) {
        self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub, topic: Some(tp::TopicRef { kind: kind as i32, id }) }));
    }

    fn frame_with(&mut self, ut: f64, vessels: Vec<cp::VesselInput>, snapshots: Vec<cp::Snapshot>) {
        self.seq += 1;
        self.ut = ut;
        self.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            ut,
            warp_rate: 1.0,
            vessels,
            snapshots,
            ..Default::default()
        }));
        assert!(!self.last_frame.as_ref().expect("a FrameOutput").stale);
    }

    fn frame(&mut self, ut: f64) {
        self.frame_with(ut, vec![], vec![]);
    }

    /// What `VesselOutput.control` said in the last FrameOutput, if it did.
    fn told_ksp(&self, vessel: u32) -> Option<cp::VesselControlState> {
        self.last_frame.as_ref()?.vessels.iter().find(|v| v.vessel == vessel)?.control.clone()
    }

    /// A launched probe, with VESSEL_CONTROL subscribed.
    fn probe(name: &str) -> (Rig, u32) {
        let mut rig = Rig::new(name);
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "probe".into(), ..Default::default() }));
        rig.frame(0.7);
        rig.subscribe(CONTROL, TopicKind::VesselControl, v);
        (rig, v)
    }
}

#[test]
fn ctl_switches_reach_topic_and_ksp() {
    // CTL-7, CTL-11
    let (mut rig, v) = Rig::probe("switches");
    let held = rig.control[&v];
    assert!(!held.sas && !held.rcs && held.in_control, "{held:?}");
    assert_ne!(held.control_point, 0);
    // The first frame after a launch restates the vessel to KSP, in full.
    let first = rig.told_ksp(v).expect("told with the vessel");
    assert!(!first.sas && !first.rcs);
    assert_eq!(first.control_point, held.control_point);
    rig.frame(1.0);
    assert_eq!(rig.told_ksp(v), None, "nothing changed since");

    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    assert!(rig.control[&v].sas && !rig.control[&v].rcs);
    rig.frame(1.4);
    let told = rig.told_ksp(v).expect("KSP is told the switch moved");
    assert!(told.sas && !told.rcs);
    assert_eq!(told.control_point, held.control_point);
    rig.frame(2.1);
    assert_eq!(rig.told_ksp(v), None, "and only once");

    // KSP's key: vessel 0 is the active vessel.
    rig.command(cp::command::Op::ToggleRcs(cp::ToggleRcs { vessel: 0 }));
    assert!(rig.control[&v].rcs && rig.control[&v].sas);
    rig.frame(2.8);
    let told = rig.told_ksp(v).expect("told");
    assert!(told.sas && told.rcs);
    rig.command(cp::command::Op::ToggleSas(cp::ToggleSas { vessel: v }));
    assert!(!rig.control[&v].sas && rig.control[&v].rcs);
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: false }));
    assert!(!rig.control[&v].rcs);
    rig.frame(3.5);
    let told = rig.told_ksp(v).expect("told");
    assert!(!told.sas && !told.rcs);
}

#[test]
fn ctl_9_switching_sas_on_holds_the_attitude_the_vessel_has_and_off_lets_go() {
    let (mut rig, v) = Rig::probe("hold");
    let k = cp::Kinematics {
        body: 1,
        position: Some(cp::Vec3d { x: 700_000.0, y: 0.0, z: 0.0 }),
        rotation: Some(cp::Quatd { x: 0.0, y: 0.6, z: 0.0, w: 0.8 }),
        situation: cp::Situation::Flying as i32,
        ..Default::default()
    };
    rig.frame_with(1.4, vec![cp::VesselInput { vessel: v, kinematics: Some(k), ..Default::default() }], vec![]);
    assert_eq!(rig.core.world().vessels[&v].attitude.hold, None);
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    assert_eq!(rig.core.world().vessels[&v].attitude.hold, Some(rig.core.world().vessels[&v].kinematics.rotation));
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: false }));
    assert_eq!(rig.core.world().vessels[&v].attitude.hold, None);
}

#[test]
fn ctl_switches_saved() {
    // CTL-7, CTL-9, CTL-11, CTL-12
    let (mut rig, v) = Rig::probe("saved");
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    rig.frame(1.4);
    // The save waits for KSP's snapshot, so there is no result yet.
    rig.control(cp::client_to_server::Kind::Command(cp::Command { id: 100, op: Some(cp::command::Op::Quicksave(cp::Quicksave {})) }));
    rig.frame_with(2.1, vec![], vec![cp::Snapshot { id: 1, vessels: vec![] }]);
    let saved = rig.core.world().vessels[&v].attitude.clone();
    let point = rig.core.world().vessels[&v].control_point(&rig.core.world().roster);
    assert!(saved.sas && saved.rcs && saved.hold.is_some());
    // Turn them off, then load: the save's come back.
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: false }));
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: false }));
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    let loaded = &rig.core.world().vessels[&v];
    assert_eq!((loaded.attitude.sas, loaded.attitude.rcs, loaded.attitude.hold), (saved.sas, saved.rcs, saved.hold));
    assert_eq!(loaded.attitude.control_point, saved.control_point);
    assert_eq!(loaded.control_point(&rig.core.world().roster), point);
    // The UI is told of the loaded state, and so is KSP, in full.
    assert!(rig.control[&v].sas && rig.control[&v].rcs);
}

#[test]
fn ctl_12_default_control_point_is_the_first_part_the_vessel_can_be_controlled_from() {
    let mut rig = Rig::new("default-point");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "ctl-two".into(), ..Default::default() }));
    rig.frame(0.7);
    let world = rig.core.world();
    let vessel = &world.vessels[&v];
    let core = vessel.parts.iter().find(|p| p.name == "ctlCore").unwrap().id;
    assert_ne!(vessel.root(), core);
    assert_eq!(vessel.control_point(&world.roster), Some(core), "not the root: it cannot control");
    // KSP is told which, with the vessel.
    assert_eq!(rig.told_ksp(v).map(|c| c.control_point), Some(core));
    // The probe alone: its core.
    let (rig, p) = Rig::probe("default-point-probe");
    let world = rig.core.world();
    let core = world.vessels[&p].parts.iter().find(|p| p.def().is_some_and(|d| d.command)).unwrap().id;
    assert_eq!(world.vessels[&p].control_point(&world.roster), Some(core));
}

#[test]
fn set_sas_unknown_vessel_refused() {
    let (mut rig, _) = Rig::probe("unknown");
    let r = rig.ui_try(tp::command::Op::SetSas(tp::SetSas { vessel: 999, on: true }));
    assert_eq!(r.status, tp::CommandStatus::UnknownTarget as i32);
    let r = rig.ui_try(tp::command::Op::SetRcs(tp::SetRcs { vessel: 999, on: true }));
    assert_eq!(r.status, tp::CommandStatus::UnknownTarget as i32);
    let r = rig.try_command(cp::command::Op::ToggleSas(cp::ToggleSas { vessel: 999 }));
    assert_eq!(r.status, cp::Status::UnknownTarget as i32);
}
