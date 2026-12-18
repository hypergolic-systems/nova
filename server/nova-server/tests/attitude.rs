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
    /// What KSP holds of each part's output: the last PartOutput sent.
    outputs: BTreeMap<u32, cp::PartOutput>,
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
    // Parts placed where KSP's editor would put them: `at` is Unity's
    // org_pos (Y up the stack), the rotation the identity.
    let placed = |p: &str, parent: Option<usize>, stage: Option<usize>, at: [f32; 3]| CraftPart {
        stage,
        placement: nova_server::catalog::Placement {
            org_pos: Some(nova_proto::save::Vec3 { x: at[0], y: at[1], z: at[2] }),
            org_rot: Some(nova_proto::save::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
            ..Default::default()
        },
        ..craft_part(p, parent)
    };
    let craft = |name: &str, parts: Vec<CraftPart>| CraftDef { name: name.into(), title: name.into(), root_height: 0.0, parts };
    // A wheel probe with a monopropellant tank and four RCS blocks around it.
    c.insert_craft_for_test(craft(
        "ctl-rcs",
        vec![
            placed("wheelCore", None, None, [0.0, 0.0, 0.0]),
            placed("monoTank", Some(0), None, [0.0, -1.0, 0.0]),
            placed("rcsBlock", Some(1), None, [1.0, -1.0, 0.0]),
            placed("rcsBlock", Some(1), None, [-1.0, -1.0, 0.0]),
            placed("rcsBlock", Some(1), None, [0.0, -1.0, 1.0]),
            placed("rcsBlock", Some(1), None, [0.0, -1.0, -1.0]),
        ],
    ));
    // The same with a gimballed engine mounted off the stack's axis.
    c.insert_craft_for_test(craft(
        "ctl-engine",
        vec![
            placed("wheelCore", None, None, [0.0, 0.0, 0.0]),
            placed("cryoTank", Some(0), None, [0.0, -1.5, 0.0]),
            placed("gimbalEngine", Some(1), Some(0), [0.1, -3.0, 0.0]),
            placed("monoTank", Some(1), None, [0.0, -1.5, -1.25]),
            placed("rcsBlock", Some(1), None, [1.25, -1.5, 0.0]),
            placed("rcsBlock", Some(1), None, [-1.25, -1.5, 0.0]),
        ],
    ));
    // Two wheel probes joined by a decoupler: staging makes two vessels.
    c.insert_craft_for_test(craft(
        "ctl-pair",
        vec![
            placed("wheelCore", None, None, [0.0, 0.0, 0.0]),
            placed("decoupler", Some(0), Some(0), [0.0, -0.7, 0.0]),
            placed("wheelCore", Some(1), None, [0.0, -1.4, 0.0]),
        ],
    ));
    c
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
        Rig::with_catalog(name, catalog())
    }

    fn with_catalog(name: &str, catalog: nova_server::catalog::Catalog) -> Rig {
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
            core: Core::with_catalog(config, catalog),
            now: 0.0,
            seq: 0,
            ut: 0.0,
            next_command: 1,
            control: BTreeMap::new(),
            results: Vec::new(),
            last_frame: None,
            outputs: BTreeMap::new(),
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
            match &message.kind {
                Some(cp::server_to_client::Kind::Frame(f)) => {
                    for p in f.vessels.iter().flat_map(|v| &v.parts) {
                        self.outputs.insert(p.part, p.clone());
                    }
                    self.last_frame = Some(f.clone());
                }
                Some(cp::server_to_client::Kind::Reconcile(r)) => {
                    for p in r.vessels.iter().flat_map(|v| &v.outputs) {
                        self.outputs.insert(p.part, p.clone());
                    }
                }
                _ => {}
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
        self.tick_to(ut);
        self.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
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

// ---- Attitude control in the frame exchange (control.md CTL-1 to CTL-6,
// CTL-9 to CTL-11, CTL-15, CTL-21, CTL-22; command.md CMD-4, CMD-5) ----

/// Kinematics of a vessel in flight: unturned, spinning at `spin` (rad/s,
/// inertial), `offset` metres along x from the first vessel.
fn kin(spin: [f64; 3], offset: f64) -> cp::Kinematics {
    cp::Kinematics {
        body: 1,
        position: Some(cp::Vec3d { x: 700_000.0 + offset, y: 0.0, z: 0.0 }),
        velocity: Some(cp::Vec3d { x: 0.0, y: 2200.0, z: 0.0 }),
        rotation: Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
        angular_velocity: Some(cp::Vec3d { x: spin[0], y: spin[1], z: spin[2] }),
        situation: cp::Situation::Orbiting as i32,
    }
}

fn unpacked(vessel: u32, spin: [f64; 3]) -> cp::VesselInput {
    cp::VesselInput { vessel, kinematics: Some(kin(spin, 0.0)), ..Default::default() }
}

/// The player's input for the active vessel: `[pitch, yaw, roll, x, y, z]`.
fn input(axes: [f64; 6], throttle: f64) -> cp::Controls {
    cp::Controls {
        vessel: 0,
        throttle,
        pitch: axes[0],
        yaw: axes[1],
        roll: axes[2],
        rcs_translation: Some(cp::Vec3d { x: axes[3], y: axes[4], z: axes[5] }),
    }
}

/// What a nozzle of each RCS block reports: one at its centre each way
/// along each of its axes.
fn geometry() -> cp::ReportPartGeometry {
    let v = |x: f64, y: f64, z: f64| Some(cp::Vec3d { x, y, z });
    let nozzle = |d: [f64; 3]| cp::Nozzle { position: v(0.0, 0.0, 0.0), direction: v(d[0], d[1], d[2]) };
    let six = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
    cp::ReportPartGeometry {
        parts: vec![
            cp::PartGeometry { name: "rcsBlock".into(), rcs_nozzles: six.iter().map(|d| nozzle(*d)).collect(), ..Default::default() },
            cp::PartGeometry {
                name: "gimbalEngine".into(),
                thrusts: vec![cp::Nozzle { position: v(0.0, 0.0, -1.0), direction: v(0.0, 0.0, -1.0) }],
                has_gimbal: true,
                gimbal_pivot: v(0.0, 0.0, -0.5),
                gimbal_x: v(1.0, 0.0, 0.0),
                gimbal_y: v(0.0, 1.0, 0.0),
                ..Default::default()
            },
        ],
        meshes: vec![],
    }
}

impl Rig {
    /// `craft` launched, KSP's measure of the actuators given, and one
    /// frame in flight, still.
    fn launched(name: &str, craft: &str) -> (Rig, u32) {
        let mut rig = Rig::new(name);
        rig.command(cp::command::Op::ReportPartGeometry(geometry()));
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), ..Default::default() }));
        rig.subscribe(CONTROL, TopicKind::VesselControl, v);
        rig.fly(0.7, vec![unpacked(v, [0.0; 3])], None);
        (rig, v)
    }

    /// A frame as KSP sends it from a local server: every answer sent has
    /// been applied.
    fn fly(&mut self, ut: f64, vessels: Vec<cp::VesselInput>, controls: Option<cp::Controls>) {
        let applied = self.seq;
        self.fly_applied(ut, vessels, controls, applied);
    }

    fn fly_applied(&mut self, ut: f64, vessels: Vec<cp::VesselInput>, controls: Option<cp::Controls>, applied: u64) {
        self.seq += 1;
        self.ut = ut;
        self.tick_to(ut);
        self.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            vessels,
            controls,
            separations_applied: u32::MAX,
            applied,
            ..Default::default()
        }));
        assert!(!self.last_frame.as_ref().expect("a FrameOutput").stale);
    }

    fn part_named(&self, v: u32, name: &str) -> Vec<u32> {
        self.core.world().vessels[&v].parts.iter().filter(|p| p.name == name).map(|p| p.id).collect()
    }

    fn output(&self, part: u32) -> cp::PartOutput {
        self.outputs.get(&part).cloned().unwrap_or_default()
    }

    fn wheel(&self, part: u32) -> [f64; 3] {
        let w = self.output(part).wheel_torque.unwrap_or_default();
        [w.x, w.y, w.z]
    }

    fn nozzles(&self, v: u32) -> Vec<f64> {
        self.part_named(v, "rcsBlock").into_iter().flat_map(|p| self.output(p).rcs_throttles).collect()
    }

    /// The whole torque and RCS force the newest answer for `v` gives,
    /// from the actuator model (root axes).
    fn effect(&self, v: u32) -> ([f64; 3], [f64; 3]) {
        use nova_server::attitude::{actuators, mass};
        let w = self.core.world();
        let vessel = &w.vessels[&v];
        let m = mass::mass_props(vessel, w.ut, w.kerbal_mass_kg);
        let acts = actuators::actuators(vessel, w.ut, &m, &w.roster);
        let alloc = vessel.attitude.sent.back().map(|(_, a)| a.clone()).unwrap_or_default();
        let engine = actuators::engine_torque(vessel, &m);
        (nova_server::attitude::allocation_torque(&acts, engine, &alloc), nova_server::attitude::allocation_force(&acts, &alloc))
    }

    fn store(&self, v: u32) -> f64 {
        let w = self.core.world();
        w.vessels[&v].primary_probe().and_then(|p| p.commands).map_or(0.0, |l| l.at(w.ut))
    }
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// Every attitude setting KSP holds for `v`'s parts is zero.
fn all_idle(rig: &Rig, v: u32) -> bool {
    rig.core.world().vessels[&v].parts.iter().all(|p| {
        let o = rig.output(p.id);
        let g = o.gimbal.unwrap_or_default();
        let w = o.wheel_torque.unwrap_or_default();
        g.x == 0.0 && g.y == 0.0 && w.x == 0.0 && w.y == 0.0 && w.z == 0.0 && o.rcs_throttles.iter().all(|t| *t == 0.0)
    })
}

#[test]
fn ctl_input_pitch_uses_wheel_first() {
    // CTL-6, CTL-18: half pitch is within the wheel's torque: no RCS.
    let (mut rig, v) = Rig::launched("pitch-wheel", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    rig.fly(0.72, vec![unpacked(v, [0.0; 3])], Some(input([0.5, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    let core = rig.part_named(v, "wheelCore")[0];
    let wheel = rig.wheel(core);
    assert!(wheel[0] > 0.0, "the wheel pitches the vessel up (about +x): {wheel:?}");
    assert!(rig.nozzles(v).iter().all(|t| *t == 0.0), "{:?}", rig.nozzles(v));
    // Half of the authority on that axis (CTL-6).
    let authority = rig.core.world().vessels[&v].attitude.authority;
    let (torque, _) = rig.effect(v);
    assert!((torque[0] - 0.5 * authority.torque_pos[0]).abs() < 1e-6 * authority.torque_pos[0], "{torque:?} {authority:?}");
    // The UI is told the vessel's authority (CTL-24).
    let shown = rig.control[&v].torque_pos.unwrap();
    assert!((shown.x - authority.torque_pos[0]).abs() <= 0.02 * authority.torque_pos[0]);
}

#[test]
fn ctl_input_beyond_wheel_fires_rcs() {
    // CTL-18: full pitch is more than the wheel gives: RCS fires for the rest.
    let (mut rig, v) = Rig::launched("pitch-rcs", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    rig.fly(0.72, vec![unpacked(v, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    let authority = rig.core.world().vessels[&v].attitude.authority;
    let wheel_rated = 5000.0; // wheelCore.toml
    assert!(authority.torque_pos[0] > wheel_rated);
    assert!(rig.nozzles(v).iter().any(|t| *t > 0.0), "{:?}", rig.nozzles(v));
    assert!(rig.nozzles(v).iter().all(|t| (0.0..=1.0).contains(t)));
    // ENG-19: each nozzle's thrust is sent in newtons, its throttle times
    // the block's thrust per nozzle, as an engine's thrust is.
    let per_nozzle = nova_server::catalog::part_def("rcsBlock").unwrap().rcs.as_ref().unwrap().thrust_n;
    for p in rig.part_named(v, "rcsBlock") {
        let o = rig.output(p);
        assert_eq!(o.rcs_thrust.len(), o.rcs_throttles.len());
        for (n, t) in o.rcs_thrust.iter().zip(&o.rcs_throttles) {
            assert!((n - t * per_nozzle).abs() <= 1e-9 * per_nozzle, "{n} N at throttle {t}");
        }
    }
    // RCS off (CTL-11): the wheel alone, at its rating.
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: false }));
    rig.fly(0.74, vec![unpacked(v, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    assert!(rig.nozzles(v).iter().all(|t| *t == 0.0));
    let core = rig.part_named(v, "wheelCore")[0];
    assert!((rig.wheel(core)[0] - wheel_rated).abs() < 1e-6 * wheel_rated, "{:?}", rig.wheel(core));
}

#[test]
fn ctl_translation_fires_rcs_without_torque() {
    // CTL-6, CTL-16: a translation pushes the vessel and turns it by nothing.
    let (mut rig, v) = Rig::launched("translate", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    for (i, axis) in [3, 4, 5].into_iter().enumerate() {
        let mut axes = [0.0; 6];
        axes[axis] = 0.5;
        rig.fly(0.72 + 0.02 * i as f64, vec![unpacked(v, [0.0; 3])], Some(input(axes, 0.0)));
        assert!(rig.nozzles(v).iter().any(|t| *t > 0.0));
        let (torque, force) = rig.effect(v);
        let authority = rig.core.world().vessels[&v].attitude.authority;
        let row = axis - 3;
        assert!(authority.force_pos[row] > 0.0);
        assert!((force[row] - 0.5 * authority.force_pos[row]).abs() < 1e-6 * authority.force_pos[row], "{axis}: {force:?}");
        assert!(norm(torque) < 1e-6 * authority.force_pos[row], "{axis}: {torque:?}");
    }
}

#[test]
fn eng_17_gimbal_cancels_offset_engine() {
    // ENG-17, CTL-15: an engine off the centre of mass burns; with no input
    // and SAS off the gimbal stands off centre and RCS stays silent.
    let (mut rig, v) = Rig::launched("offset", "ctl-engine");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    assert_eq!(rig.try_command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    rig.fly(0.72, vec![unpacked(v, [0.0; 3])], Some(input([0.0; 6], 1.0)));
    rig.fly(0.74, vec![unpacked(v, [0.0; 3])], Some(input([0.0; 6], 1.0)));
    let engine = rig.part_named(v, "gimbalEngine")[0];
    assert!(rig.core.world().vessels[&v].part(engine).unwrap().thrust() > 0.0);
    let g = rig.output(engine).gimbal.unwrap_or_default();
    assert!(g.x != 0.0 || g.y != 0.0, "{g:?}");
    assert!(g.x.abs() <= 5f64.to_radians() + 1e-12 && g.y.abs() <= 5f64.to_radians() + 1e-12);
    assert!(rig.nozzles(v).iter().all(|t| *t == 0.0), "{:?}", rig.nozzles(v));
}

#[test]
fn cmd_4_input_spends_commands_sas_does_not() {
    // CMD-4: attitude input spends the input cost times its largest axis
    // for each second held; SAS holding spends nothing.
    let run = |name: &str, sas: bool, axes: [f64; 6]| {
        let (mut rig, v) = Rig::launched(name, "ctl-rcs");
        if sas {
            rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
        }
        let before = rig.store(v);
        let spin = if sas { [0.05, 0.0, 0.0] } else { [0.0; 3] };
        for i in 1..=10 {
            rig.fly(0.7 + 0.1 * i as f64, vec![unpacked(v, spin)], Some(input(axes, 0.0)));
        }
        before - rig.store(v)
    };
    let idle = run("cost-idle", false, [0.0; 6]);
    let held = run("cost-input", false, [0.5, 0.0, 0.0, 0.0, -0.25, 0.0]);
    let sas = run("cost-sas", true, [0.0; 6]);
    let cost = 50.0; // wheelCore.toml, input_cost_bytes_per_s
    assert!((held - idle - cost * 0.5 * 1.0).abs() < 1e-6, "{held} {idle}");
    assert!((sas - idle).abs() < 1e-9, "{sas} {idle}");
}

#[test]
fn cmd_5_no_authority_drops_input_sas_holds() {
    // CMD-5: with its store empty the player's input is dropped and costs
    // nothing, and SAS still holds.
    let (mut rig, v) = Rig::launched("no-authority", "ctl-rcs");
    // Full pitch for longer than the store lasts (2000 bytes at 50 a second).
    rig.fly(0.72, vec![unpacked(v, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    rig.fly(60.0, vec![unpacked(v, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    assert_eq!(rig.store(v), 0.0);
    assert!(!rig.core.world().vessels[&v].authority(&rig.core.world().roster, rig.ut));
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    // Pitching up, with full pitch-up input: SAS brakes the turn.
    rig.fly(60.02, vec![unpacked(v, [0.1, 0.0, 0.0])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    let core = rig.part_named(v, "wheelCore")[0];
    assert!(rig.wheel(core)[0] < 0.0, "{:?}", rig.wheel(core));
    assert!(rig.core.world().vessels[&v].attitude.hold.is_some(), "the input is not taken as the player turning");
}

#[test]
fn pow_20_out_of_control_does_nothing() {
    // POW-20, CTL-1: with its battery flat the probe is out of control:
    // no input, no SAS, every actuator idle.
    let (mut rig, v) = Rig::launched("flat", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    rig.fly(0.72, vec![unpacked(v, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    assert!(!all_idle(&rig, v));
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    // 200 kJ at 30 W: flat in under two hours.
    rig.fly(10_000.0, vec![unpacked(v, [0.1, 0.0, 0.0])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    rig.fly(10_000.02, vec![unpacked(v, [0.1, 0.0, 0.0])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    assert!(!rig.core.world().vessels[&v].in_control(&rig.core.world().roster));
    assert!(all_idle(&rig, v));
    assert_eq!(rig.core.world().vessels[&v].attitude.authority, Default::default());
}

#[test]
fn background_vessel_acts_only_with_sas() {
    // CTL-2, CTL-3: a vessel the player does not fly, in physics range and
    // in control, holds its attitude with SAS on and does nothing with it off.
    let (mut rig, a) = Rig::launched("background", "ctl-pair");
    assert_eq!(rig.try_command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    let b = *rig.core.world().vessels.keys().find(|id| **id != a).expect("the piece");
    assert_eq!(rig.core.world().active_vessel, a);
    let both = |spin: [f64; 3]| vec![unpacked(a, [0.0; 3]), cp::VesselInput { vessel: b, kinematics: Some(kin(spin, 5.0)), ..Default::default() }];
    rig.fly(0.72, both([0.1, 0.0, 0.0]), Some(input([0.0; 6], 0.0)));
    rig.fly(0.74, both([0.1, 0.0, 0.0]), Some(input([0.0; 6], 0.0)));
    assert!(all_idle(&rig, b), "SAS off: idle");
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: b, on: true }));
    rig.fly(0.76, both([0.1, 0.0, 0.0]), Some(input([0.0; 6], 0.0)));
    let core_b = rig.part_named(b, "wheelCore")[0];
    assert!(rig.wheel(core_b)[0] < 0.0, "SAS brakes its spin: {:?}", rig.wheel(core_b));
    // The player's input is the active vessel's only.
    rig.fly(0.78, both([0.0; 3]), Some(input([0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 0.0)));
    let core_a = rig.part_named(a, "wheelCore")[0];
    assert!(rig.wheel(core_a)[2] > 0.0);
    assert!(rig.wheel(core_b)[2].abs() < 1e-9, "{:?}", rig.wheel(core_b));
}

#[test]
fn no_actuators_no_nan() {
    // CTL-5: a vessel with nothing to act with has no authority, and input
    // and SAS ask for nothing.
    let (mut rig, v) = Rig::launched("bare", "probe");
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    rig.fly(0.72, vec![unpacked(v, [0.3, -0.2, 0.1])], Some(input([1.0, -1.0, 1.0, 1.0, -1.0, 1.0], 0.0)));
    rig.fly(0.74, vec![unpacked(v, [0.3, -0.2, 0.1])], Some(input([0.0; 6], 0.0)));
    let att = &rig.core.world().vessels[&v].attitude;
    assert_eq!(att.authority, Default::default());
    assert!(att.sent.iter().all(|(_, a)| a.parts.is_empty()));
    assert!(all_idle(&rig, v));
    let shown = rig.control[&v];
    for a in [shown.torque_pos, shown.torque_neg, shown.force_pos, shown.force_neg] {
        let a = a.unwrap_or_default();
        assert!(a.x == 0.0 && a.y == 0.0 && a.z == 0.0);
    }
}

#[test]
fn hostile_controls_and_poses_ignored() {
    // Nothing KSP sends may make the server panic or book what was not sent.
    let (mut rig, v) = Rig::launched("hostile", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    let core = rig.part_named(v, "wheelCore")[0];
    let pose = |part: u32, p: f64, q: f64| cp::PartPose {
        part,
        position: Some(cp::Vec3d { x: p, y: 0.0, z: 0.0 }),
        rotation: Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: q }),
    };
    let mut vi = unpacked(v, [f64::NAN, 0.0, f64::INFINITY]);
    vi.poses = vec![pose(core, f64::NAN, 1.0), pose(core, 0.0, f64::INFINITY), pose(9999, 0.0, 1.0), pose(core, 0.0, 0.0)];
    let wild = input([f64::NAN, f64::INFINITY, -1e300, f64::NEG_INFINITY, 7.0, f64::NAN], f64::NAN);
    rig.fly_applied(0.72, vec![vi.clone()], Some(wild.clone()), u64::MAX);
    rig.fly_applied(0.74, vec![vi], Some(wild), u64::MAX);
    let att = rig.core.world().vessels[&v].attitude.clone();
    assert!(att.poses.is_empty(), "{:?}", att.poses);
    assert_eq!(att.applied, Default::default(), "an answer from the future is not booked");
    for (_, a) in &att.sent {
        for s in a.parts.values() {
            assert!(s.gimbal.iter().chain(&s.wheel).chain(&s.rcs).all(|x| x.is_finite()));
        }
    }
    // Clamped to -1..1: 7 is full up translation, -1e300 full roll down.
    let authority = att.authority;
    let (torque, force) = rig.effect(v);
    assert!(torque.iter().chain(&force).all(|x| x.is_finite()));
    assert!(force[1] <= authority.force_pos[1] * (1.0 + 1e-9));
    for t in rig.nozzles(v) {
        assert!((0.0..=1.0).contains(&t));
    }

    // From before a quickload: no answer of the new timeline has that seq.
    rig.fly(0.76, vec![unpacked(v, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    let old = rig.seq;
    rig.control(cp::client_to_server::Kind::Command(cp::Command { id: 100, op: Some(cp::command::Op::Quicksave(cp::Quicksave {})) }));
    rig.frame_with(0.78, vec![unpacked(v, [0.0; 3])], vec![cp::Snapshot { id: 1, vessels: vec![] }]);
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert!(rig.core.world().vessels[&v].attitude.sent.is_empty());
    rig.fly_applied(0.80, vec![unpacked(v, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)), old);
    assert_eq!(rig.core.world().vessels[&v].attitude.applied, Default::default());
}

#[test]
fn separation_clears_in_flight() {
    // Answers in flight when the vessel's structure changes are dropped:
    // nothing is booked for a part that left on either vessel.
    let (mut rig, a) = Rig::launched("separation", "ctl-pair");
    let lower = rig.part_named(a, "wheelCore")[1];
    // Two answers in flight, none applied.
    rig.fly_applied(0.72, vec![unpacked(a, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)), 0);
    rig.fly_applied(0.74, vec![unpacked(a, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)), 0);
    assert!(rig.core.world().vessels[&a].attitude.sent.iter().any(|(_, al)| al.parts.contains_key(&lower)));
    let in_flight = rig.seq;
    assert_eq!(rig.try_command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    let b = *rig.core.world().vessels.keys().find(|id| **id != a).expect("the piece");
    // KSP says it applied the last answer from before the separation.
    rig.fly_applied(0.76, vec![unpacked(a, [0.0; 3]), unpacked(b, [0.0; 3])], None, in_flight);
    let w = rig.core.world();
    for id in [a, b] {
        let att = &w.vessels[&id].attitude;
        let ids = w.vessels[&id].part_ids();
        assert!(att.applied.parts.keys().all(|p| ids.contains(p)), "{id}: {:?}", att.applied);
        assert!(att.sent.iter().all(|(seq, al)| *seq > in_flight && al.parts.keys().all(|p| ids.contains(p))), "{id}");
    }
    assert_eq!(w.vessels[&a].attitude.applied, Default::default());
}

#[test]
fn ctl_7_a_vessel_that_separates_keeps_sas_and_rcs() {
    let (mut rig, a) = Rig::launched("separation-switches", "ctl-pair");
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: a, on: true }));
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: a, on: true }));
    rig.fly(0.72, vec![unpacked(a, [0.0; 3])], None);
    assert_eq!(rig.try_command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    let b = *rig.core.world().vessels.keys().find(|id| **id != a).expect("the piece");
    for id in [a, b] {
        let att = &rig.core.world().vessels[&id].attitude;
        assert!(att.sas && att.rcs, "{id} keeps its switches");
    }
    assert_eq!(rig.core.world().vessels[&b].attitude.hold, None);
    rig.fly(0.76, vec![unpacked(a, [0.0; 3]), unpacked(b, [0.0; 3])], None);
    rig.fly(0.78, vec![unpacked(a, [0.0; 3]), unpacked(b, [0.0; 3])], None);
    let active = rig.core.world().active_vessel;
    let w = rig.core.world();
    assert!(w.vessels[&active].attitude.sas && w.vessels[&active].attitude.hold.is_some(), "the active piece's SAS holds");
}

#[test]
fn packed_vessel_gets_nothing() {
    // CTL-4: on rails nothing acts and nothing is booked.
    let (mut rig, v) = Rig::launched("packed", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    rig.ui_command(tp::command::Op::SetSas(tp::SetSas { vessel: v, on: true }));
    rig.fly(0.72, vec![unpacked(v, [0.1, 0.0, 0.0])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    rig.fly(0.74, vec![unpacked(v, [0.1, 0.0, 0.0])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    assert_ne!(rig.core.world().vessels[&v].attitude.applied, Default::default());
    let mut packed = unpacked(v, [0.1, 0.0, 0.0]);
    packed.packed = true;
    rig.fly(0.76, vec![packed], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    let att = &rig.core.world().vessels[&v].attitude;
    assert_eq!(att.applied, Default::default(), "booked as nothing from the step it packs");
    assert!(att.sent.iter().all(|(_, a)| a.parts.is_empty()));
    assert!(all_idle(&rig, v));
}

#[test]
fn a_turn_of_the_control_axes_resends_the_wheel_torque() {
    // CTL-12, CTL-21: the same pitch asked about control axes that have
    // turned is a different torque in the root's axes, and KSP is told it.
    let (mut rig, v) = Rig::launched("axes-turn", "ctl-rcs");
    let core = rig.part_named(v, "wheelCore")[0];
    rig.fly(0.72, vec![unpacked(v, [0.0; 3])], Some(input([0.5, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    let before = rig.wheel(core);
    assert!(before[0] > 0.0 && before[1].abs() < 1e-9, "{before:?}");
    let setting = |rig: &Rig| rig.core.world().vessels[&v].attitude.sent.back().unwrap().1.parts[&core].wheel;
    let asked = setting(&rig);
    // The control point (the probe core) reported turned a quarter about
    // the root's z: its pitch axis is now the root's y.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let mut turned = unpacked(v, [0.0; 3]);
    turned.poses = vec![cp::PartPose {
        part: core,
        position: Some(cp::Vec3d::default()),
        rotation: Some(cp::Quatd { x: 0.0, y: 0.0, z: h, w: h }),
    }];
    rig.fly(0.74, vec![turned], Some(input([0.5, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    assert_eq!(setting(&rig), asked, "the same torque about the control axes");
    let after = rig.wheel(core);
    assert!(after[0].abs() < 1e-6 * before[0] && (after[1] - before[0]).abs() < 1e-6 * before[0], "resent about the root's y: {after:?}");
}

// ---- Accounting (control.md CTL-22; engines.md ENG-19; power.md POW-22) ----

const G0: f64 = 9.80665;
/// rcsBlock.toml.
const RCS_THRUST: f64 = 1000.0;
const RCS_ISP: f64 = 230.0;
/// wheelCore.toml.
const WHEEL_TORQUE: f64 = 5000.0;
const WHEEL_POWER: f64 = 250.0;
const AVIONICS: f64 = 30.0;

impl Rig {
    /// Hydrazine on board, kg.
    fn hydrazine(&self, v: u32) -> f64 {
        let w = self.core.world();
        let density = self.core.catalog().resource("Hydrazine").unwrap().density;
        w.vessels[&v].parts.iter().flat_map(|p| &p.tanks).filter(|t| t.resource == "Hydrazine").map(|t| t.level.at(w.ut, t.capacity)).sum::<f64>()
            * density
    }

    fn battery(&self, v: u32) -> f64 {
        let w = self.core.world();
        w.vessels[&v].parts.iter().filter_map(|p| p.battery.as_ref()).map(|b| b.level.at(w.ut, b.capacity)).sum()
    }

    fn wheel_store(&self, v: u32) -> nova_server::world::WheelState {
        let core = self.part_named(v, "wheelCore")[0];
        self.core.world().vessels[&v].part(core).unwrap().wheel.clone().expect("a wheel store")
    }

    /// Every answer for `v` sent so far, by sequence.
    fn record_sent(&self, v: u32, into: &mut BTreeMap<u64, nova_server::attitude::Allocation>) {
        for (seq, a) in &self.core.world().vessels[&v].attitude.sent {
            into.insert(*seq, a.clone());
        }
    }
}

/// The answer KSP applied when it says it applied `applied`: the newest
/// sent at or before it, or what was booked before if there is none.
fn answer_at(sent: &BTreeMap<u64, nova_server::attitude::Allocation>, applied: u64, before: &nova_server::attitude::Allocation) -> nova_server::attitude::Allocation {
    sent.range(..=applied).next_back().map(|(_, a)| a.clone()).unwrap_or_else(|| before.clone())
}

/// Newton seconds the nozzles of `a` give over `dt`.
fn impulse(a: &nova_server::attitude::Allocation, dt: f64) -> f64 {
    a.parts.values().flat_map(|s| &s.rcs).map(|t| t * RCS_THRUST * dt).sum()
}

/// A varying translation, frame by frame.
fn pattern(i: usize) -> [f64; 6] {
    let mut axes = [0.0; 6];
    axes[3 + i % 3] = if i % 2 == 0 { 0.3 + 0.07 * (i % 5) as f64 } else { -0.45 };
    axes
}

/// Fly `ctl-rcs` with RCS on for ten seconds on [`pattern`], KSP saying
/// it applied the answer `lag(i)` frames older than the newest it has.
/// Returns (hydrazine burned, kg; impulse of what was applied, N s).
fn burn(name: &str, lag: impl Fn(usize) -> u64) -> (f64, f64) {
    let (mut rig, v) = Rig::launched(name, "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    let mut sent = BTreeMap::new();
    rig.record_sent(v, &mut sent);
    let mut booked = rig.core.world().vessels[&v].attitude.applied.clone();
    let before = rig.hydrazine(v);
    let mut total = 0.0;
    let mut ut = rig.ut;
    for i in 0..100 {
        let next = 0.8 + 0.1 * i as f64;
        let applied = rig.seq.saturating_sub(lag(i));
        rig.fly_applied(next, vec![unpacked(v, [0.0; 3])], Some(input(pattern(i), 0.0)), applied);
        booked = answer_at(&sent, applied, &booked);
        assert_eq!(rig.core.world().vessels[&v].attitude.applied, booked, "frame {i}");
        total += impulse(&booked, next - ut);
        ut = next;
        rig.record_sent(v, &mut sent);
    }
    assert!(total > 0.0);
    (before - rig.hydrazine(v), total)
}

#[test]
#[ignore = "Task 6: KSP's `applied` is booked after the ticks it applies to"]
fn eng_19_rcs_propellant_matches_impulse() {
    // ENG-19, CTL-22: every answer applied the frame after it was sent.
    let (burned, impulse) = burn("rcs-impulse", |_| 0);
    let expected = impulse / (RCS_ISP * G0);
    assert!((burned - expected).abs() <= 1e-6 * expected, "{burned} kg burned, {expected} kg for the impulse");
}

#[test]
#[ignore = "Task 6: KSP's `applied` is booked after the ticks it applies to"]
fn booking_is_exact_under_delay() {
    // CTL-22: answers applied one to three frames late, the delay varying.
    let (burned, impulse) = burn("rcs-delay", |i| [2, 0, 1, 2, 2, 1][i % 6]);
    let expected = impulse / (RCS_ISP * G0);
    assert!((burned - expected).abs() <= 1e-6 * expected, "{burned} kg burned, {expected} kg for the impulse");
}

#[test]
#[ignore = "Task 6: KSP's `applied` is booked after the ticks it applies to"]
fn rcs_runs_dry_in_step() {
    // ENG-19: a step longer than the tank lasts burns what it holds and no
    // more; the next answer fires no nozzle.
    let (mut rig, v) = Rig::launched("rcs-dry", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    let full_x = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    rig.fly(0.8, vec![unpacked(v, [0.0; 3])], Some(input(full_x, 0.0)));
    assert!(rig.nozzles(v).iter().any(|t| *t > 0.0));
    let held = rig.hydrazine(v);
    let rate: f64 = impulse(&rig.core.world().vessels[&v].attitude.sent.back().unwrap().1, 1.0) / (RCS_ISP * G0);
    assert!(held / rate < 1000.0, "the tank lasts {} s", held / rate);
    rig.fly(1000.8, vec![unpacked(v, [0.0; 3])], Some(input(full_x, 0.0)));
    let w = rig.core.world();
    for t in w.vessels[&v].parts.iter().flat_map(|p| &p.tanks) {
        assert!(t.level.at(w.ut, t.capacity) >= 0.0 && t.level.value >= 0.0, "{t:?}");
        assert_eq!(t.level.rate, 0.0, "nothing drains an empty tank: {t:?}");
    }
    assert!(rig.hydrazine(v) < 1e-9, "{}", rig.hydrazine(v));
    assert!(rig.nozzles(v).iter().all(|t| *t == 0.0), "{:?}", rig.nozzles(v));
    let authority = w.vessels[&v].attitude.authority;
    assert_eq!(authority.force_pos, [0.0; 3]);
    let rcs = w.vessels[&v].parts.iter().filter(|p| p.name == "rcsBlock").map(|p| p.devices.rcs).collect::<Vec<_>>();
    assert!(rcs.iter().all(|d| *d == 0.0), "{rcs:?}");
}

#[test]
fn on_rails_stops_draw() {
    // CTL-4: a packed vessel's thrusters and wheel draw nothing.
    let (mut rig, v) = Rig::launched("rails-draw", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    let axes = [1.0, 0.0, 0.0, 0.5, 0.0, 0.0];
    rig.fly(0.8, vec![unpacked(v, [0.0; 3])], Some(input(axes, 0.0)));
    rig.fly(0.9, vec![unpacked(v, [0.0; 3])], Some(input(axes, 0.0)));
    let store = rig.wheel_store(v);
    assert!(store.level.rate < 0.0, "the wheel draws while flown: {store:?}");
    let mut packed = unpacked(v, [0.0; 3]);
    packed.packed = true;
    rig.fly(1.0, vec![packed.clone()], Some(input(axes, 0.0)));
    let fuel = rig.hydrazine(v);
    let charge = rig.wheel_store(v).level.at(rig.ut, f64::INFINITY);
    rig.fly(100.0, vec![packed], Some(input(axes, 0.0)));
    assert_eq!(rig.hydrazine(v), fuel);
    assert_eq!(rig.wheel_store(v).level.at(rig.ut, f64::INFINITY), charge);
    assert_eq!(rig.wheel_store(v).level.rate, 0.0);
}

#[test]
#[ignore = "Task 6: KSP's `applied` is booked after the ticks it applies to"]
fn pow_22_wheel_store_drains_and_refills() {
    // POW-22: full pitch on the wheel alone draws its rating from its own
    // store; at a tenth the bus recharges it at the rating; let go, it
    // fills and stops. What the battery gives is the avionics and the
    // recharge, and the recharge is what the wheel took less what the
    // store lost.
    let (mut rig, v) = Rig::launched("wheel-store", "ctl-rcs");
    let capacity = WHEEL_POWER * 10.0;
    assert_eq!(rig.wheel_store(v).capacity, capacity);
    assert_eq!(rig.wheel_store(v).level.at(rig.ut, capacity), capacity, "launched full");
    let start = (rig.ut, rig.battery(v));
    let mut drawn = 0.0;
    let mut ut = rig.ut;
    let mut step = |rig: &mut Rig, next: f64, pitch: f64| {
        rig.fly(next, vec![unpacked(v, [0.0; 3])], Some(input([pitch, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
        let a = &rig.core.world().vessels[&v].attitude.applied;
        let share: f64 = a.parts.values().map(|s| s.wheel.iter().map(|t| t.abs() / WHEEL_TORQUE).sum::<f64>()).sum();
        drawn += share * WHEEL_POWER * (next - ut);
        ut = next;
    };
    let mut fell = None;
    for i in 1..=150 {
        step(&mut rig, 0.7 + 0.1 * i as f64, 1.0);
        let s = rig.wheel_store(v);
        if fell.is_none() && s.refilling {
            fell = Some((rig.ut, s.level.at(rig.ut, capacity)));
        }
    }
    let (when, level) = fell.expect("the store fell to a tenth and is recharged");
    // Nine seconds at the rating take it from full to a tenth: drawn from
    // 0.8 (the first answer that pitches is applied over the step after
    // it), seen at the end of the step in which it happens.
    assert!(when >= 0.8 + 9.0 - 1e-9 && when <= 0.8 + 9.0 + 0.1 + 1e-9, "{when}");
    assert!((level - 0.1 * capacity).abs() <= 1e-6 * capacity, "{level}");
    // Recharged at the rating while the wheel draws it: it stays there.
    let s = rig.wheel_store(v);
    assert!(s.refilling && (s.level.at(rig.ut, capacity) - 0.1 * capacity).abs() <= 1e-6 * capacity, "{s:?}");
    for i in 1..=120 {
        step(&mut rig, 15.7 + 0.1 * i as f64, 0.0);
    }
    let s = rig.wheel_store(v);
    assert!(!s.refilling && (s.level.at(rig.ut, capacity) - capacity).abs() <= 1e-6 * capacity, "full again: {s:?}");
    let recharge = drawn - (capacity - s.level.at(rig.ut, capacity));
    let given = start.1 - rig.battery(v);
    let expected = AVIONICS * (rig.ut - start.0) + recharge;
    assert!(recharge > 0.0);
    assert!((given - expected).abs() <= 1e-6 * expected, "{given} J from the battery, {expected} J expected");
}

#[test]
fn pow_22_an_empty_wheel_store_holds_a_hundredth_before_it_is_charged() {
    // POW-22: a store that has run out counts as empty until it holds a
    // hundredth of its capacity again. Asked for all three axes (three
    // times what the bus recharges it at) it runs out; then asked for that
    // and for less than the bus gives by turns, it neither empties and
    // fills frame by frame nor changes state but at a crossing.
    let (mut rig, v) = Rig::launched("wheel-hysteresis", "ctl-rcs");
    let capacity = WHEEL_POWER * 10.0;
    let all = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0];
    let little = [0.2, 0.0, 0.0, 0.0, 0.0, 0.0];
    let mut seen: Vec<(bool, f64)> = Vec::new();
    for i in 1..=400 {
        let axes = if i < 80 || i % 2 == 0 { all } else { little };
        rig.fly(0.7 + 0.05 * i as f64, vec![unpacked(v, [0.0; 3])], Some(input(axes, 0.0)));
        let s = rig.wheel_store(v);
        seen.push((s.empty, s.level.at(rig.ut, capacity)));
    }
    assert!(seen.iter().any(|(empty, _)| *empty), "the store ran out");
    let changes: Vec<usize> = (1..seen.len()).filter(|&i| seen[i].0 != seen[i - 1].0).collect();
    for &i in &changes {
        let (empty, level) = seen[i];
        if empty {
            assert!(level <= 1e-6 * capacity, "ran out at {level} J");
        } else {
            assert!(level >= 0.01 * capacity, "charged again at {level} J");
        }
    }
    // Between running out and charging again it fills by a hundredth of
    // its capacity, which takes more than one frame at its rating.
    for w in changes.windows(2) {
        assert!(w[1] - w[0] > 1, "changed on consecutive frames at {w:?}");
    }
}

fn short_catalog() -> nova_server::catalog::Catalog {
    use nova_server::catalog::{CraftDef, CraftPart, PartDef, WheelDef};
    let mut c = catalog();
    c.insert_part_for_test(std::sync::Arc::new(PartDef {
        name: "ctlWheelGen".into(),
        title: "ctlWheelGen".into(),
        dry_mass: 100.0,
        command: true,
        load_watts: AVIONICS,
        generator_watts: AVIONICS + 100.0,
        wheel: Some(WheelDef { torque_nm: [1000.0; 3], power_w: WHEEL_POWER }),
        ..Default::default()
    }));
    c.insert_craft_for_test(CraftDef {
        name: "ctl-short".into(),
        title: "ctl-short".into(),
        root_height: 0.0,
        parts: vec![CraftPart {
            part: "ctlWheelGen".into(),
            parent: None,
            stage: None,
            feeds: vec![],
            placement: Default::default(),
            tanks: None,
            antenna_relay: false,
            shape: Default::default(),
            seat_titles: Vec::new(),
            source: (0, 0),
        }],
    });
    c
}

#[test]
fn pow_22_wheel_store_empty_bus_short_limits_torque() {
    // POW-22, CTL-20: no battery, and a generator that leaves 100 W of the
    // wheel's 250: once its store is empty the wheel gives the share of its
    // torque that the bus can keep up, and no more.
    let mut rig = Rig::with_catalog("wheel-short", short_catalog());
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "ctl-short".into(), ..Default::default() }));
    rig.fly(0.7, vec![unpacked(v, [0.0; 3])], None);
    let part = rig.part_named(v, "ctlWheelGen")[0];
    let pitch = Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0));
    rig.fly(0.8, vec![unpacked(v, [0.0; 3])], pitch.clone());
    assert!((rig.wheel(part)[0] - 1000.0).abs() < 1e-3, "full from the store: {:?}", rig.wheel(part));
    // 2250 J at 250 W, then 250 J at 150 W: empty after about 10.7 s.
    for i in 1..=200 {
        rig.fly(0.8 + 0.1 * i as f64, vec![unpacked(v, [0.0; 3])], pitch.clone());
    }
    let w = rig.core.world();
    let p = w.vessels[&v].part(part).unwrap();
    let store = p.wheel.clone().unwrap();
    assert!(store.level.at(w.ut, store.capacity) <= 1e-6 * store.capacity, "empty: {store:?}");
    let share = 100.0 / WHEEL_POWER;
    // Within the solver's tolerance: asking a hair under what the bus
    // gives leaves the hair in the store.
    assert!((p.devices.wheel - share).abs() < 1e-6 * share, "{:?}", p.devices);
    assert!(w.vessels[&v].in_control(&w.roster));
    let authority = w.vessels[&v].attitude.authority;
    assert!((authority.torque_pos[0] - share * 1000.0).abs() < 1e-3, "{authority:?}");
    assert!((rig.wheel(part)[0] - share * 1000.0).abs() < 1e-3, "{:?}", rig.wheel(part));
}

#[test]
fn pow_22_wheel_store_saved() {
    // POW-22: the store's level and whether it is being recharged survive
    // a save.
    let (mut rig, v) = Rig::launched("wheel-saved", "ctl-rcs");
    for i in 1..=100 {
        rig.fly(0.7 + 0.1 * i as f64, vec![unpacked(v, [0.0; 3])], Some(input([1.0, 0.0, 0.0, 0.0, 0.0, 0.0], 0.0)));
    }
    let saved = rig.wheel_store(v);
    assert!(saved.refilling && saved.level.at(rig.ut, saved.capacity) < saved.capacity);
    rig.control(cp::client_to_server::Kind::Command(cp::Command { id: 100, op: Some(cp::command::Op::Quicksave(cp::Quicksave {})) }));
    let at = rig.ut + 0.1;
    rig.frame_with(at, vec![unpacked(v, [0.0; 3])], vec![cp::Snapshot { id: 1, vessels: vec![] }]);
    let saved = rig.wheel_store(v);
    // Change it, then load: the save's comes back.
    for i in 1..=50 {
        rig.fly(at + 0.1 * i as f64, vec![unpacked(v, [0.0; 3])], None);
    }
    assert_ne!(rig.wheel_store(v).level.at(rig.ut, saved.capacity), saved.level.at(at, saved.capacity));
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    let loaded = rig.wheel_store(v);
    let ut = rig.core.world().ut;
    assert!((loaded.level.at(ut, loaded.capacity) - saved.level.at(ut, saved.capacity)).abs() < 1e-9, "{loaded:?} {saved:?}");
    assert_eq!(loaded.refilling, saved.refilling);
}

#[test]
fn pow_22_wheel_store_empty_three_axes_get_what_is_paid_for() {
    // POW-22, CTL-22: with its store empty and the bus giving 100 W of its
    // 250, a wheel asked for full torque on all three axes gives, over the
    // three together, only what the bus keeps up; and what it is booked
    // is the energy of the torque KSP applied.
    let mut rig = Rig::with_catalog("wheel-three", short_catalog());
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "ctl-short".into(), ..Default::default() }));
    rig.fly(0.7, vec![unpacked(v, [0.0; 3])], None);
    let part = rig.part_named(v, "ctlWheelGen")[0];
    let all = Some(input([1.0, 1.0, 1.0, 0.0, 0.0, 0.0], 0.0));
    let mut checked = 0;
    // The step in which the store runs dry is booked as RCS running dry
    // is (ENG-19): the solver gives what there is, and the next answer
    // asks no more. Every step that starts with it empty is checked.
    let mut was_empty = false;
    for i in 1..=200 {
        rig.fly(0.7 + 0.1 * i as f64, vec![unpacked(v, [0.0; 3])], all.clone());
        let w = rig.core.world();
        let p = w.vessels[&v].part(part).unwrap();
        let store = p.wheel.clone().unwrap();
        let empty = store.level.at(w.ut, store.capacity) <= 1e-6 * store.capacity;
        if !std::mem::replace(&mut was_empty, empty) || !empty {
            continue;
        }
        // Booked over the step just ended: the draw the solver gave is the
        // energy of the applied torque, and the store pays none of it.
        let applied: f64 = w.vessels[&v].attitude.applied.parts.get(&part).map_or(0.0, |s| s.wheel.iter().map(|t| t.abs() / 1000.0).sum());
        assert!((p.devices.wheel - applied).abs() <= 1e-9 + 1e-6 * applied, "step {i}: drew {} for {applied}", p.devices.wheel);
        assert!(store.level.rate.abs() <= 1e-6 * WHEEL_POWER, "the store pays nothing: {store:?}");
        // The next answer is within what the bus keeps up.
        let next = w.vessels[&v].attitude.sent.back().unwrap().1.parts.get(&part).map_or(0.0, |s| s.wheel.iter().map(|t| t.abs() / 1000.0).sum::<f64>());
        assert!(next <= p.devices.wheel + 1e-9, "step {i}: asks {next}, the bus keeps up {}", p.devices.wheel);
        checked += 1;
    }
    assert!(checked > 50, "{checked}");
    let w = rig.core.world();
    let share = 100.0 / WHEEL_POWER;
    assert!((w.vessels[&v].part(part).unwrap().devices.wheel - share).abs() < 1e-6);
}

/// The parts a FrameOutput restated, for `v`.
fn sent_parts(rig: &Rig, v: u32) -> Vec<u32> {
    rig.last_frame.as_ref().map_or(Vec::new(), |f| f.vessels.iter().filter(|o| o.vessel == v).flat_map(|o| o.parts.iter().map(|p| p.part)).collect())
}

/// Fly `ctl-engine` burning at full throttle with SAS off for 60 frames,
/// the engine reported at its rest pose moved by `flex(i)` metres along x.
/// Returns how many frames after the tenth restated a part, and the
/// engine's gimbal as kept and as KSP holds it.
fn steady_burn(name: &str, flex: impl Fn(usize) -> f64) -> (usize, [f64; 2], [f64; 2]) {
    let (mut rig, v) = Rig::launched(name, "ctl-engine");
    assert_eq!(rig.try_command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    let engine = rig.part_named(v, "gimbalEngine")[0];
    let rest = nova_server::world::relative_pose(&rig.core.world().vessels[&v], engine).unwrap();
    let mut restated = 0;
    for i in 0..60 {
        let mut vi = unpacked(v, [0.0; 3]);
        let r = rest.rotation;
        vi.poses = vec![cp::PartPose {
            part: engine,
            position: Some(cp::Vec3d { x: rest.offset[0] + flex(i), y: rest.offset[1], z: rest.offset[2] }),
            rotation: Some(cp::Quatd { x: r[0], y: r[1], z: r[2], w: r[3] }),
        }];
        rig.fly(0.72 + 0.02 * i as f64, vec![vi], Some(input([0.0; 6], 1.0)));
        if i >= 10 && !sent_parts(&rig, v).is_empty() {
            restated += 1;
        }
    }
    let kept = rig.core.world().vessels[&v].attitude.sent.back().unwrap().1.parts[&engine].gimbal;
    let g = rig.output(engine).gimbal.unwrap();
    (restated, kept, [g.x, g.y])
}

#[test]
fn a_steady_burn_is_not_restated_for_flex() {
    // CTL-15, CTL-21: the engine off the axis burns with SAS off. The stack
    // flexing by a micrometre frame to frame moves the cancelling by far
    // less than the deadbands, and nothing more is sent for it than for a
    // rigid stack, where only the drain's slow drift is restated now and
    // then.
    let (rigid, kept, held) = steady_burn("steady-rigid", |_| 0.0);
    let (flexing, kept_flexing, held_flexing) = steady_burn("steady-flex", |i| if i % 2 == 0 { 1e-6 } else { -1e-6 });
    // The drift may cross a deadband a frame earlier or later with flex.
    assert!(flexing <= rigid + 1, "flex is not sent: {flexing} against {rigid}");
    assert!(held[0].hypot(held[1]) > 1e-3, "the gimbal stands off centre: {held:?}");
    // What is kept as sent is what KSP was told.
    assert_eq!((kept, kept_flexing), (held, held_flexing));
}

#[test]
#[ignore = "Task 6: KSP's `applied` is booked after the ticks it applies to"]
fn booking_follows_what_ksp_was_told() {
    // CTL-22: the allocator's answer jitters within the RCS deadband, KSP
    // goes on firing what it was last told, and propellant is drawn for
    // exactly that.
    let (mut rig, v) = Rig::launched("told-booking", "ctl-rcs");
    rig.ui_command(tp::command::Op::SetRcs(tp::SetRcs { vessel: v, on: true }));
    rig.fly(0.72, vec![unpacked(v, [0.0; 3])], Some(input([0.0, 0.0, 0.0, 0.3, 0.0, 0.0], 0.0)));
    let before = rig.hydrazine(v);
    let mut impulse_held = 0.0;
    let mut restated = 0;
    let actuators: Vec<u32> = rig.part_named(v, "rcsBlock").into_iter().chain(rig.part_named(v, "wheelCore")).collect();
    let mut ut = rig.ut;
    for i in 0..50 {
        // What KSP holds, and fires over the step this frame ends.
        let held: f64 = rig.nozzles(v).iter().sum();
        let next = 0.82 + 0.1 * i as f64;
        let jitter = 1e-5 * (i % 3) as f64;
        rig.fly(next, vec![unpacked(v, [0.0; 3])], Some(input([0.0, 0.0, 0.0, 0.3 + jitter, 0.0, 0.0], 0.0)));
        impulse_held += held * RCS_THRUST * (next - ut);
        ut = next;
        if sent_parts(&rig, v).iter().any(|p| actuators.contains(p)) {
            restated += 1;
        }
    }
    assert!(impulse_held > 0.0);
    assert_eq!(restated, 0, "jitter within the deadbands is not sent");
    let expected = impulse_held / (RCS_ISP * G0);
    let burned = before - rig.hydrazine(v);
    assert!((burned - expected).abs() <= 1e-6 * expected, "{burned} kg burned, {expected} kg for what KSP fired");
}
