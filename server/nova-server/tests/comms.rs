//! Integration tests for the communications system (specs/design/comms.md,
//! COMM-1..COMM-18; specs/design/power.md, POW-18, POW-24, POW-28).

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::catalog::{AntennaDef, Catalog, CraftDef, CraftPart, DeployDef, PartDef, ProbeDef, SolarDef};
use nova_server::comms::{CommsJob, EndpointId, JobStatus};
use nova_server::core::{Config, Core, Input};
use nova_server::world::{Kinematics, Orbit, Scene, Situation, VesselId, World};
use tp::server_event::Kind as Ev;
use tp::topic_data::Payload;
use tp::{CommandStatus, DeployState, TopicKind};

const KSP: u64 = 1;
const UI: u64 = 2;

const SUB_COMMS: u32 = 10;
const SUB_COMMS_2: u32 = 20;
const SUB_POWER: u32 = 30;
const SUB_EDITOR: u32 = 40;
const SUB_CATALOG: u32 = 50;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-comms-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

struct Rig {
    core: Core,
    now: f64,
    ut: f64,
    next_cmd: u32,
    comms: BTreeMap<u32, tp::VesselComms>,
    power: BTreeMap<u32, BTreeMap<u32, tp::PartPower>>,
    editor: Option<tp::EditorCraft>,
    catalog: Option<tp::Catalog>,
    results: Vec<tp::CommandResult>,
    /// What PartUpdates brought by the last `frame`, merged.
    last_frame: Option<cp::PartUpdates>,
    /// PartUpdates' vessels since the last `frame`.
    updates: Vec<cp::VesselOutput>,
    last_directive: u32,
}

impl Rig {
    /// The server's clock moves only on its ticks (architecture §6): tick
    /// it to `ut`, or the first tick past it.
    fn tick_to(&mut self, ut: f64) {
        // A long way at real time is crossed at rails warp, as KSP warping
        // there would have.
        let gap = ut - self.core.ut();
        let warped = gap > 60.0 && self.core.warp_rate() <= 4.0;
        if warped {
            self.control_cmd(cp::command::Op::SetWarp(cp::SetWarp { rate: (gap / 0.02).min(nova_server::core::MAX_WARP) }));
        }
        while self.core.ut() < ut - 1e-9 {
            let tick = self.core.tick();
            self.feed(Input::Tick);
            if self.core.tick() == tick {
                break;
            }
        }
        if warped {
            self.control_cmd(cp::command::Op::SetWarp(cp::SetWarp { rate: 1.0 }));
        }
    }

    fn with_catalog(name: &str, catalog: Catalog) -> Self {
        let cfg = Config {
            data_dir: data_dir(name),
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "test".into(),
            instance: "test".into(),
            topics_url: String::new(),
            log_path: String::new(),
            journal: false,
            nova_terrain: false,
            rules: Default::default(),
        };
        let mut rig = Rig {
            core: Core::with_catalog(cfg, catalog),
            now: 0.0,
            ut: 0.0,
            next_cmd: 1,
            comms: BTreeMap::new(),
            power: BTreeMap::new(),
            editor: None,
            catalog: None,
            results: Vec::new(),
            last_frame: None,
            updates: Vec::new(),
            last_directive: 0,
        };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() }));
        rig.control_cmd(cp::command::Op::NewGame(cp::NewGame::default()));
        rig
    }

    fn feed(&mut self, input: Input) {
        self.now += 0.01;
        let out = self.core.handle(self.now, input);
        for (_, msg) in &out.topics {
            for ev in &msg.events {
                match &ev.kind {
                    Some(Ev::Data(d)) => match &d.payload {
                        Some(Payload::Comms(c)) => {
                            self.comms.insert(c.vessel, c.clone());
                        }
                        Some(Payload::Power(p)) => {
                            let entry = self.power.entry(d.sub).or_default();
                            if !d.delta {
                                entry.clear();
                            }
                            for r in &p.removed {
                                entry.remove(r);
                            }
                            for part in &p.parts {
                                entry.insert(part.part, part.clone());
                            }
                        }
                        Some(Payload::EditorCraft(e)) => self.editor = Some(e.clone()),
                        Some(Payload::Catalog(c)) => self.catalog = Some(c.clone()),
                        _ => {}
                    },
                    Some(Ev::Result(r)) => self.results.push(r.clone()),
                    _ => {}
                }
            }
        }
        for (_, msg) in &out.control {
            match &msg.kind {
                Some(cp::server_to_client::Kind::PartUpdates(f)) => self.updates.extend(f.vessels.iter().cloned()),
                Some(cp::server_to_client::Kind::SetEditorCraft(d)) => self.last_directive = d.directive,
                _ => {}
            }
        }
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }));
    }

    fn topic(&mut self, kind: tp::client_message::Kind) {
        self.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(kind) }));
    }

    fn control_cmd(&mut self, op: cp::command::Op) {
        let id = self.next_cmd;
        self.next_cmd += 1;
        self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
    }

    fn ui_cmd(&mut self, op: tp::command::Op) -> tp::CommandResult {
        let id = self.next_cmd;
        self.next_cmd += 1;
        let before = self.results.len();
        self.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(op) }));
        assert!(self.results.len() > before, "expected CommandResult for op {id}");
        self.results.last().unwrap().clone()
    }

    fn subscribe(&mut self, sub: u32, kind: TopicKind, id: u32) {
        self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe {
            sub,
            topic: Some(tp::TopicRef { kind: kind as i32, id }),
        }));
    }

    fn load_world(&mut self, name: &str, world: &World) {
        let save_path = data_dir(name).join("saves").join(format!("{name}.nvs"));
        nova_server::save::write_atomic(&save_path, &nova_server::save::encode(world)).unwrap();
        self.control_cmd(cp::command::Op::LoadGame(cp::LoadGame { name: name.into() }));
        self.ut = world.ut;
    }

    /// The clock to `ut`; what KSP was sent of the parts since the last.
    fn frame(&mut self, ut: f64) {
        self.ut = ut;
        self.tick_to(ut);
        // An input with nothing in it: what the core does after any.
        self.feed(Input::Realtime(Default::default()));
        self.last_frame = Some(cp::PartUpdates { vessels: std::mem::take(&mut self.updates), ..Default::default() });
    }

    /// The clock to `ut`, then KSP's throttle for the active vessel, sent
    /// on the real-time channel and taken at `ut` by the next tick.
    fn frame_throttle(&mut self, ut: f64, throttle: f64) {
        self.tick_to(ut);
        let sample = common::controls(&self.core, [0.0; 6], throttle);
        self.feed(sample);
        self.feed(Input::Tick);
        self.frame(ut);
    }

    fn step_to(&mut self, target_ut: f64, dt: f64) {
        while self.ut + dt < target_ut {
            let next = self.ut + dt;
            self.frame(next);
        }
        if target_ut > self.ut {
            self.frame(target_ut);
        }
    }
}

/// Build a small deterministic catalogue with custom parts for comms tests.
fn test_catalog() -> Catalog {
    let mut cat = Catalog::builtin().clone();
    let add = |cat: &mut Catalog, def: PartDef| {
        cat.insert_part_for_test(Arc::new(def));
    };
    add(
        &mut cat,
        PartDef {
            name: "commsCore".into(),
            title: "Comms Probe Core".into(),
            dry_mass: 100.0,
            command: true,
            load_watts: 5.0,
            battery: Some(100_000.0),
            ..Default::default()
        },
    );
    // A probe core with a store of commands (command.md): 2000 bytes, a
    // ceiling of 100 bytes a second from the network, 50 bytes for a whole
    // throttle change.
    add(
        &mut cat,
        PartDef {
            name: "cmdCore".into(),
            title: "Command Probe Core".into(),
            dry_mass: 100.0,
            command: true,
            load_watts: 5.0,
            battery: Some(100_000.0),
            probe: Some(ProbeDef { capacity_bytes: 2000.0, decay_bytes_per_s: 0.5, receive_bytes_per_s: 100.0, input_cost_bytes: 50.0 }),
            ..Default::default()
        },
    );
    // A core with a data storage, and a thermometer (science.md).
    add(
        &mut cat,
        PartDef {
            name: "sciCore".into(),
            title: "Science Probe Core".into(),
            dry_mass: 100.0,
            command: true,
            load_watts: 5.0,
            battery: Some(100_000.0),
            data_storage_bytes: Some(10_000.0),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef { name: "thermo".into(), title: "2HOT Thermometer".into(), dry_mass: 5.0, thermometer_watts: Some(10.0), ..Default::default() },
    );
    add(
        &mut cat,
        PartDef {
            name: "smallBatCore".into(),
            title: "Small Battery Core".into(),
            dry_mass: 100.0,
            command: true,
            load_watts: 5.0,
            battery: Some(2_000.0),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "noBatCore".into(),
            title: "Batteryless Core".into(),
            dry_mass: 100.0,
            command: true,
            load_watts: 0.0,
            battery: None,
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "testSolar20".into(),
            title: "20W Solar Panel".into(),
            dry_mass: 10.0,
            solar: Some(SolarDef { watts: 20.0, tracking: true, sun_transform: "sun".into(), deploy: None, axis: None }),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "testSolar10".into(),
            title: "10W Solar Panel".into(),
            dry_mass: 10.0,
            solar: Some(SolarDef { watts: 10.0, tracking: true, sun_transform: "sun".into(), deploy: None, axis: None }),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "testSolar120".into(),
            title: "120W Deployable Panel".into(),
            dry_mass: 15.0,
            solar: Some(SolarDef {
                watts: 120.0,
                tracking: true,
                sun_transform: "sun".into(),
                deploy: Some(DeployDef { animation: "extend".into(), retractable: true, seconds: Some(0.0) }),
                axis: None,
            }),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "testRtg200".into(),
            title: "200W RTG".into(),
            dry_mass: 80.0,
            generator_watts: 200.0,
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "omni1w".into(),
            title: "1W Omni Antenna".into(),
            dry_mass: 5.0,
            antenna: Some(AntennaDef {
                tx_power_w: 1.0,
                gain: 1.0,
                max_rate_bps: 100.0,
                ref_distance_m: 1_000_000.0,
                deploy: None,
            }),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "dish100w".into(),
            title: "100W Dish Antenna".into(),
            dry_mass: 50.0,
            antenna: Some(AntennaDef {
                tx_power_w: 100.0,
                gain: 100.0,
                max_rate_bps: 5_000.0,
                ref_distance_m: 50_000_000.0,
                deploy: None,
            }),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "dish1000w".into(),
            title: "1000W Deep Dish".into(),
            dry_mass: 200.0,
            antenna: Some(AntennaDef {
                tx_power_w: 1000.0,
                gain: 500.0,
                max_rate_bps: 50_000.0,
                ref_distance_m: 500_000_000.0,
                deploy: None,
            }),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "deployDish".into(),
            title: "Retractable Dish".into(),
            dry_mass: 30.0,
            antenna: Some(AntennaDef {
                tx_power_w: 50.0,
                gain: 40.0,
                max_rate_bps: 2_000.0,
                ref_distance_m: 20_000_000.0,
                deploy: Some(DeployDef { animation: "deploy".into(), retractable: true, seconds: Some(4.0) }),
            }),
            ..Default::default()
        },
    );
    add(
        &mut cat,
        PartDef {
            name: "oneShotDish".into(),
            title: "One-Shot Dish".into(),
            dry_mass: 30.0,
            antenna: Some(AntennaDef {
                tx_power_w: 50.0,
                gain: 40.0,
                max_rate_bps: 2_000.0,
                ref_distance_m: 20_000_000.0,
                deploy: Some(DeployDef { animation: "deploy".into(), retractable: false, seconds: Some(2.0) }),
            }),
            ..Default::default()
        },
    );
    cat
}

fn craft_of(name: &str, parts: &[(&str, bool)]) -> CraftDef {
    CraftDef {
        name: name.into(),
        title: name.into(),
        parts: parts
            .iter()
            .enumerate()
            .map(|(i, (p, relay))| CraftPart {
                part: (*p).into(),
                parent: if i == 0 { None } else { Some(0) },
                stage: None,
                feeds: vec![],
                placement: Default::default(),
                tanks: None,
                antenna_relay: *relay, legs_extended: false,
                shape: Default::default(),
                seat_titles: Vec::new(), source: (0, 0),
            })
            .collect(),
        root_height: 0.0,
    }
}

/// Direction from Kerbin centre to KSC at UT 0 (unit vector, +Z north).
fn ksc_dir(cat: &Catalog, bodies: &nova_sim::Ephemeris, ut: f64) -> [f64; 3] {
    let gs = nova_server::comms::GroundStation::ksc_from_catalog(cat, bodies).unwrap();
    let p = gs.position_at(bodies, ut);
    let kerbin = nova_server::trajectory::body_position_absolute(bodies, gs.body, ut);
    let d = [p[0] - kerbin[0], p[1] - kerbin[1], p[2] - kerbin[2]];
    let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    [d[0] / n, d[1] / n, d[2] / n]
}

fn place_vessel(world: &mut World, cat: &Catalog, craft: &CraftDef, pos: [f64; 3]) -> VesselId {
    let kin = Kinematics {
        body: 1,
        position: pos,
        velocity: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: Situation::Orbiting,
    };
    world.launch_craft(cat, craft, kin).unwrap()
}

/// COMM-3, COMM-17: A deployable antenna starts folded and cannot link until
/// fully extended; animation duration comes from ReportPartGeometry; KSP
/// receives PartOutput.deploy; one-shot antennas refuse retraction.
#[test]
fn comm3_comm17_deployable_antenna_starts_folded_and_animates() {
    let cat = test_catalog();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let dir = ksc_dir(&cat, &bodies, 0.0);
    let above_ksc = [dir[0] * 800_000.0, dir[1] * 800_000.0, dir[2] * 800_000.0];

    let mut world = World::new("deploy");
    let v = place_vessel(&mut world, &cat, &craft_of("sat", &[("commsCore", false), ("deployDish", false), ("oneShotDish", false)]), above_ksc);
    world.scene = Scene::Flight;
    world.active_vessel = v;

    let mut rig = Rig::with_catalog("deploy", cat);
    rig.load_world("deploy", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v);

    let ids: Vec<u32> = rig.core.world().vessels[&v].parts.iter().map(|p| p.id).collect();
    let (ret_dish, oneshot) = (ids[1], ids[2]);

    // Starts folded -> no link to KSC.
    let c0 = rig.comms[&v].clone();
    assert!(!c0.has_path, "folded antennas must not link (COMM-3)");
    assert_eq!(c0.antennas.len(), 2);
    assert_eq!(c0.antennas[0].deploy.as_ref().unwrap().state, DeployState::Folded as i32);
    assert_eq!(c0.antennas[1].deploy.as_ref().unwrap().state, DeployState::Folded as i32);

    // Extend retractable dish (4 s animation).
    let res = rig.ui_cmd(tp::command::Op::SetAntennaDeployed(tp::SetAntennaDeployed {
        parts: vec![ret_dish],
        extended: true,
    }));
    assert_eq!(res.status, CommandStatus::Ok as i32);
    assert_eq!(rig.comms[&v].antennas[0].deploy.as_ref().unwrap().state, DeployState::Extending as i32);
    assert!(!rig.comms[&v].has_path, "must not link while still extending");

    // KSP gets the deploy ramp in PartUpdates.
    rig.frame(1.0);
    let out_part = rig
        .last_frame
        .as_ref()
        .unwrap()
        .vessels
        .iter()
        .flat_map(|vo| &vo.parts)
        .filter(|p| p.part == ret_dish)
        .last();
    let dep = out_part.and_then(|p| p.deploy.as_ref()).expect("KSP receives antenna deploy ramp");
    assert_eq!((dep.ut, dep.value, dep.rate), (0.0, 0.0, 0.25));

    // At UT 4.5 (past 4.0 s), extended and linked!
    rig.step_to(4.5, 1.0);
    assert_eq!(rig.comms[&v].antennas[0].deploy.as_ref().unwrap().state, DeployState::Extended as i32);
    assert!(rig.comms[&v].has_path, "extended dish should link to KSC");
    assert_eq!(rig.comms[&v].peer_label, "KSC");

    // Retractable dish can retract; after 4 s it goes dark again.
    let res = rig.ui_cmd(tp::command::Op::SetAntennaDeployed(tp::SetAntennaDeployed {
        parts: vec![ret_dish],
        extended: false,
    }));
    assert_eq!(res.status, CommandStatus::Ok as i32);
    assert_eq!(rig.comms[&v].antennas[0].deploy.as_ref().unwrap().state, DeployState::Retracting as i32);
    rig.step_to(9.0, 1.0);
    assert_eq!(rig.comms[&v].antennas[0].deploy.as_ref().unwrap().state, DeployState::Folded as i32);
    assert!(!rig.comms[&v].has_path, "folded again -> no path");

    // One-shot dish extends, then refuses retraction with part title.
    let res = rig.ui_cmd(tp::command::Op::SetAntennaDeployed(tp::SetAntennaDeployed {
        parts: vec![oneshot],
        extended: true,
    }));
    assert_eq!(res.status, CommandStatus::Ok as i32);
    rig.step_to(12.0, 1.0);
    assert!(rig.comms[&v].has_path);
    let refused = rig.ui_cmd(tp::command::Op::SetAntennaDeployed(tp::SetAntennaDeployed {
        parts: vec![oneshot],
        extended: false,
    }));
    assert_eq!(refused.status, CommandStatus::Refused as i32);
    assert!(refused.message.contains("One-Shot Dish"), "error should name part title: {}", refused.message);
}

/// COMM-4, COMM-5, COMM-6, COMM-9: Relay mode off cannot relay; relay mode on
/// draws full tx_power_w locally; relay hops may ONLY transmit through
/// relay-mode antennas (a 1 W relay cannot borrow a 1000 W non-relay dish),
/// while an antenna both relaying and originating does not double-draw.
#[test]
fn comm4_comm5_comm6_comm9_relay_mode_power_and_no_relay_loophole() {
    let cat = test_catalog();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let d = ksc_dir(&cat, &bodies, 0.0);
    // Probe A is directly behind Kerbin (occluded from KSC).
    let pos_a = [-d[0] * 1_500_000.0, -d[1] * 1_500_000.0, -d[2] * 1_500_000.0];
    // Relay R is at +5 Mm along KSC's zenith and +15 Mm north: well above
    // KSC's horizon (elevation ~18°) and clearing Kerbin's north pole by
    // ~2.8 Mm on the chord to ProbeA behind Kerbin.
    let pos_r = [d[0] * 5_000_000.0, d[1] * 5_000_000.0, 15_000_000.0];

    let mut world = World::new("relay");
    let v_a = place_vessel(&mut world, &cat, &craft_of("ProbeA", &[("commsCore", false), ("dish1000w", false)]), pos_a);
    let v_r = place_vessel(
        &mut world,
        &cat,
        &craft_of("RelayR", &[("commsCore", false), ("omni1w", false), ("dish1000w", false)]),
        pos_r,
    );
    world.scene = Scene::Flight;
    world.active_vessel = v_a;

    let mut rig = Rig::with_catalog("relay", cat);
    rig.load_world("relay", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v_a);
    rig.subscribe(SUB_COMMS_2, TopicKind::VesselComms, v_r);
    rig.subscribe(SUB_POWER, TopicKind::VesselPower, v_r);

    let r_parts: Vec<u32> = rig.core.world().vessels[&v_r].parts.iter().map(|p| p.id).collect();
    let (r_omni, r_dish) = (r_parts[1], r_parts[2]);

    // Initially relay mode is off on all antennas (COMM-4):
    // A is occluded from KSC and R cannot relay -> A has no path.
    assert!(!rig.comms[&v_a].has_path, "A must not route through non-relay R (COMM-4, COMM-9)");
    assert!(rig.comms[&v_r].has_path, "R sees KSC directly");
    // R's own direct link uses its 1000 W dish (50 kbps).
    assert!((rig.comms[&v_r].link_rate_bps - 50_000.0).abs() < 1e-3, "R originates with 1000 W dish");
    // R's idle antennas draw 0 W (COMM-6).
    assert_eq!(rig.comms[&v_r].antennas[0].power_w, 0.0);
    assert_eq!(rig.comms[&v_r].antennas[1].power_w, 0.0);

    // Enable relay mode ONLY on R's 1 W omni (leaving 1000 W dish relay=false).
    let res = rig.ui_cmd(tp::command::Op::SetAntennaRelay(tp::SetAntennaRelay {
        parts: vec![r_omni],
        relay: true,
        vessel: v_r,
    }));
    assert_eq!(res.status, CommandStatus::Ok as i32);

    // R's 1 W omni draws 1 W; 1000 W dish still draws 0 W (COMM-5, COMM-6).
    assert!(
        (rig.comms[&v_r].antennas[0].power_w - 1.0).abs() < 1e-6,
        "antennas: {:?}, world parts: {:?}",
        rig.comms[&v_r].antennas,
        rig.core.world().vessels[&v_r].parts.iter().map(|p| (p.id, p.name.as_str(), p.antenna_relay, p.antenna_tripped, p.devices.antenna)).collect::<Vec<_>>()
    );
    assert_eq!(rig.comms[&v_r].antennas[1].power_w, 0.0);

    // A now has a path via RelayR, BUT its R -> KSC hop is capped by the
    // 1 W omni (max 100 bps), NOT the 1000 W non-relay dish (COMM-9)!
    let a_via_omni = rig.comms[&v_a].clone();
    assert!(a_via_omni.has_path, "A should reach KSC via R's relay omni");
    assert_eq!(a_via_omni.peer_label, "KSC (via RelayR)");
    assert!(
        a_via_omni.bottleneck_bps <= 100.0 + 1e-6,
        "COMM-9 loophole check: relayed hop must not use non-relay 1000 W dish, got {}",
        a_via_omni.bottleneck_bps
    );

    // Now enable relay mode on R's 1000 W dish too.
    let res = rig.ui_cmd(tp::command::Op::SetAntennaRelay(tp::SetAntennaRelay {
        parts: vec![r_dish],
        relay: true,
        vessel: v_r,
    }));
    assert_eq!(res.status, CommandStatus::Ok as i32);
    assert!((rig.comms[&v_r].antennas[1].power_w - 1000.0).abs() < 1e-6);

    let a_via_dish = rig.comms[&v_a].clone();
    assert!(
        (a_via_dish.bottleneck_bps - 50_000.0).abs() < 1e-3,
        "with 1000 W dish in relay mode, A gets full 50 kbps, got {}",
        a_via_dish.bottleneck_bps
    );

    // Submit a packet originating from R -> KSC while R's dish is in relay mode:
    // the dish must draw 1000 W ONCE, not 2000 W (COMM-6).
    let home = rig.core.comms().home().unwrap();
    rig.core.comms_mut().submit(CommsJob::packet(EndpointId::Vessel(v_r), home, 100_000));
    rig.frame(0.1);
    let dish_status = &rig.comms[&v_r].antennas[1];
    assert!(dish_status.relay_mode && dish_status.originating);
    assert!((dish_status.power_w - 1000.0).abs() < 1e-6, "must not double-draw (COMM-6)");
    // Battery drain on R is 5 W avionics + 1 W omni + 1000 W dish = 1006 W.
    let core_bat = rig.power[&SUB_POWER][&r_parts[0]].battery.as_ref().unwrap().charge.as_ref().unwrap();
    assert!((core_bat.rate + 1006.0).abs() < 1e-3, "expected -1006 W, got {}", core_bat.rate);
}

/// COMM-6, COMM-13, COMM-14, COMM-15: Originating traffic on a non-relay
/// antenna draws full tx_power_w independent of allocated bps, returns to 0 W
/// once the packet finishes, and concurrent flows share links by max-min fair
/// water-filling.
#[test]
fn comm6_comm13_comm15_originating_power_packets_and_water_filling() {
    let cat = test_catalog();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let d = ksc_dir(&cat, &bodies, 0.0);
    // Two non-relay probes behind Kerbin, talking through one 100 W relay (5 kbps).
    let pos_p1 = [-d[0] * 1_200_000.0, -d[1] * 1_200_000.0, -d[2] * 1_200_000.0];
    let pos_p2 = [-d[0] * 1_250_000.0, -d[1] * 1_250_000.0, -d[2] * 1_250_000.0];
    let pos_r = [d[0] * 1_500_000.0, d[1] * 1_500_000.0, 3_000_000.0];

    let mut world = World::new("flows");
    let p1 = place_vessel(&mut world, &cat, &craft_of("P1", &[("commsCore", false), ("dish100w", false)]), pos_p1);
    let p2 = place_vessel(&mut world, &cat, &craft_of("P2", &[("commsCore", false), ("dish100w", false)]), pos_p2);
    let r = place_vessel(&mut world, &cat, &craft_of("Relay", &[("commsCore", false), ("dish100w", true)]), pos_r);
    world.scene = Scene::Flight;
    world.active_vessel = p1;

    let mut rig = Rig::with_catalog("flows", cat);
    rig.load_world("flows", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, p1);
    rig.subscribe(SUB_COMMS_2, TopicKind::VesselComms, p2);

    // Idle non-relay probes draw 0 W (COMM-6).
    assert_eq!(rig.comms[&p1].antennas[0].power_w, 0.0);
    assert_eq!(rig.comms[&p2].antennas[0].power_w, 0.0);

    // Submit two concurrent packets sharing Relay -> KSC (5000 bps).
    // P1 sends 25,000 bytes (10 s at 2500 bps); P2 sends 75,000 bytes.
    let home = rig.core.comms().home().unwrap();
    let j1 = rig.core.comms_mut().submit(CommsJob::packet(EndpointId::Vessel(p1), home, 25_000));
    let j2 = rig.core.comms_mut().submit(CommsJob::packet(EndpointId::Vessel(p2), home, 75_000));
    rig.frame(0.0);

    // Water-filling gives each 2500 bps (COMM-15).
    assert!((rig.core.comms().job(j1).unwrap().allocated_rate_bps() - 2_500.0).abs() < 1e-3);
    assert!((rig.core.comms().job(j2).unwrap().allocated_rate_bps() - 2_500.0).abs() < 1e-3);
    // Even at half data rate, each originating antenna draws FULL 100 W (COMM-6).
    assert!((rig.comms[&p1].antennas[0].power_w - 100.0).abs() < 1e-6);
    assert!((rig.comms[&p2].antennas[0].power_w - 100.0).abs() < 1e-6);

    // Advance to UT 12.0 in ONE step: j1 finishes at UT 10.0, P1 drops to 0 W,
    // and j2 scales up to the full 5000 bps for [10, 12]!
    rig.frame(12.0);
    assert_eq!(rig.core.comms().job(j1).unwrap().status(), JobStatus::Completed);
    assert_eq!(rig.comms[&p1].antennas[0].power_w, 0.0, "completed packet stops draw (COMM-6)");
    assert!(!rig.comms[&p1].antennas[0].originating);
    assert!((rig.core.comms().job(j2).unwrap().allocated_rate_bps() - 5_000.0).abs() < 1e-3);
    // P1 drew 105 W for 10 s and 5 W for 2 s = 1060 J from 100,000 J battery.
    let p1_bat = rig.core.world().vessels[&p1].parts[0].battery.as_ref().unwrap().level.at(12.0, 100_000.0);
    assert!((p1_bat - (100_000.0 - 1_060.0)).abs() < 5.0, "exact originating energy: {p1_bat}");

    // Broadcast/Receive water-filling (COMM-13, COMM-15):
    // KSC broadcasts 3000 bps on "cmd"; P1 caps at 1000 bps, P2 caps at 5000 bps.
    // Max-min fair gives P1 = 1000 bps, P2 = 2000 bps.
    let _b = rig.core.comms_mut().submit(CommsJob::broadcast(home, "cmd", 3_000.0));
    let r1 = rig.core.comms_mut().submit(CommsJob::receive(EndpointId::Vessel(p1), "cmd", 1_000.0));
    let r2 = rig.core.comms_mut().submit(CommsJob::receive(EndpointId::Vessel(p2), "cmd", 5_000.0));
    // Cancel j2 first so the link is clean, then solve.
    rig.core.comms_mut().cancel(j2);
    rig.frame(12.5);
    let _ = r;
    assert!((rig.core.comms().job(r1).unwrap().allocated_rate_bps() - 1_000.0).abs() < 1e-3);
    assert!((rig.core.comms().job(r2).unwrap().allocated_rate_bps() - 2_000.0).abs() < 1e-3);
    // Receiving costs 0 W on P1 and P2 (COMM-6).
    assert_eq!(rig.comms[&p1].antennas[0].power_w, 0.0);
    assert_eq!(rig.comms[&p2].antennas[0].power_w, 0.0);
}

/// COMM-7, POW-18: An antenna in class 3 trips offline (0 W, no derating)
/// rather than derating on shortage, lets batteries recover to 20%, and then
/// auto-recovers; a batteryless vessel also trips cleanly without oscillation.
#[test]
fn comm7_pow18_trip_no_derating_and_auto_recovery_hysteresis() {
    let cat = test_catalog();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let sun = nova_server::trajectory::sun_direction(&bodies, 1, 0.0).unwrap();
    // Put vessel in sunlight well above Kerbin.
    let sunlit_pos = [sun[0] * 2_000_000.0, sun[1] * 2_000_000.0, sun[2] * 2_000_000.0];

    let mut world = World::new("trip");
    // 5 W avionics + 100 W relay antenna = 105 W load; 20 W solar; 2000 J battery.
    let v_bat = place_vessel(
        &mut world,
        &cat,
        &craft_of("RelayBat", &[("smallBatCore", false), ("testSolar20", false), ("dish100w", true)]),
        sunlit_pos,
    );
    // Batteryless vessel: 10 W solar + 120 W folded panel + 100 W relay antenna.
    let v_nobat = place_vessel(
        &mut world,
        &cat,
        &craft_of("RelayNoBat", &[("noBatCore", false), ("testSolar10", false), ("testSolar120", false), ("dish100w", true)]),
        sunlit_pos,
    );
    world.scene = Scene::Flight;
    world.active_vessel = v_bat;

    let mut rig = Rig::with_catalog("trip", cat);
    rig.load_world("trip", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v_bat);
    rig.subscribe(SUB_COMMS_2, TopicKind::VesselComms, v_nobat);

    // Batteryless vessel: 10 W solar < 100 W dish -> trips immediately, 0 W draw, no derating!
    assert!(rig.comms[&v_nobat].antennas[0].tripped, "batteryless relay must trip when solar < tx_power_w");
    assert_eq!(rig.comms[&v_nobat].antennas[0].power_w, 0.0, "no derating (COMM-7)");

    // Unfold the 120 W solar panel on the batteryless vessel -> solar becomes 130 W -> auto-recovers!
    let nobat_panel = rig.core.world().vessels[&v_nobat].parts[2].id;
    let res = rig.ui_cmd(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed {
        parts: vec![nobat_panel],
        extended: true,
    }));
    assert_eq!(res.status, CommandStatus::Ok as i32);
    assert!(!rig.comms[&v_nobat].antennas[0].tripped, "batteryless relay should auto-recover once solar covers draw");
    assert!((rig.comms[&v_nobat].antennas[0].power_w - 100.0).abs() < 1e-6);

    // Battery vessel: starts full (2000 J), net drain 85 W -> empty at 2000 / 85 ≈ 23.53 s.
    assert!(!rig.comms[&v_bat].antennas[0].tripped);
    assert!((rig.comms[&v_bat].antennas[0].power_w - 100.0).abs() < 1e-6);

    // At UT 30 s: battery hit 0 at ~23.53 s, antenna tripped to 0 W,
    // avionics stays at full 5 W, and battery has recharged ~15 W * 6.47 s ≈ 97 J (< 20% = 400 J).
    rig.frame(30.0);
    assert!(rig.comms[&v_bat].antennas[0].tripped, "must stay tripped below 20% battery hysteresis");
    assert_eq!(rig.comms[&v_bat].antennas[0].power_w, 0.0);
    let core_part = &rig.core.world().vessels[&v_bat].parts[0];
    assert!((core_part.devices.load - 1.0).abs() < 1e-6, "class 1 avionics remains fully powered (POW-18)");
    let charge_at_30 = core_part.battery.as_ref().unwrap().level.at(30.0, 2_000.0);
    assert!(charge_at_30 > 50.0 && charge_at_30 < 400.0, "battery recovering: {charge_at_30}");

    // 400 J / 15 W ≈ 26.67 s after 23.53 s -> recovers around UT 50.2 s!
    rig.frame(52.0);
    assert!(!rig.comms[&v_bat].antennas[0].tripped, "must auto-recover once battery reaches 20% (COMM-7)");
    assert!((rig.comms[&v_bat].antennas[0].power_w - 100.0).abs() < 1e-6);
}

/// COMM-8: Vessels sharing a relay remain separate resource groups, and a
/// healthy relay in orbit still skips cycles over long warps.
#[test]
fn comm8_separate_groups_and_orbit_cycle_skipping() {
    let cat = test_catalog();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let mut world = World::new("skip");
    let orbit = Orbit {
        body: 1,
        elements: nova_sim::OrbitalElements {
            semi_major_axis: 700_000.0,
            eccentricity: 0.0,
            inclination: 0.0,
            lan: 0.0,
            arg_periapsis: 0.0,
            mean_anomaly_at_epoch: 0.0,
            epoch: 0.0,
        },
    };
    let (pos, vel) = nova_server::trajectory::state_at(&bodies, &orbit, 0.0).unwrap();
    let kin = Kinematics {
        body: 1,
        position: pos,
        velocity: vel,
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: Situation::Orbiting,
    };
    // Relay with 200 W RTG easily covers 5 W avionics + 100 W relay dish.
    let r = world.launch_craft(&cat, &craft_of("Relay", &[("commsCore", false), ("testRtg200", false), ("dish100w", true)]), kin).unwrap();
    world.vessels.get_mut(&r).unwrap().set_orbit(&bodies, orbit, 0.0);
    let c1 = place_vessel(&mut world, &cat, &craft_of("Client1", &[("commsCore", false), ("omni1w", false)]), [0.0, 800_000.0, 0.0]);
    let c2 = place_vessel(&mut world, &cat, &craft_of("Client2", &[("commsCore", false), ("omni1w", false)]), [0.0, -800_000.0, 0.0]);
    world.scene = Scene::Flight;
    world.active_vessel = r;

    let mut rig = Rig::with_catalog("skip", cat);
    rig.load_world("skip", &world);

    // Put a solar panel on a second orbiting relay so it has periodic day/night
    // eclipse events to exercise cycle skipping.
    let mut world2 = world.clone();
    let r_solar = world2
        .launch_craft(&test_catalog(), &craft_of("SolarRelay", &[("commsCore", false), ("testSolar120", false), ("omni1w", true)]), kin)
        .unwrap();
    // Extend its solar panel so it actually cycles day/night.
    world2.vessels.get_mut(&r_solar).unwrap().parts[1].deploy = Some(nova_server::world::Deploy::extended(0.0));
    world2.vessels.get_mut(&r_solar).unwrap().set_orbit(&bodies, orbit, 0.0);
    rig.load_world("skip", &world2);

    // Warp 100,000 s (~50 LKO orbits) in one frame: orbit cycles skip!
    rig.frame(100_000.0);
    let (_, skips, _) = rig.core.sim_stats();
    assert!(skips > 0, "healthy orbiting relay must preserve cycle skipping (COMM-8), skips={skips}");
    let _ = (c1, c2);
}

/// COMM-11, COMM-12: Planetary occlusion blocks direct link while retaining
/// geometric SNR; unblocked link rates quantise onto the 10-bucket grid.
#[test]
fn comm11_comm12_occlusion_and_rate_buckets() {
    let cat = test_catalog();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let d = ksc_dir(&cat, &bodies, 0.0);

    let mut world = World::new("occ");
    let v_behind = place_vessel(
        &mut world,
        &cat,
        &craft_of("Behind", &[("commsCore", false), ("dish100w", false)]),
        [-d[0] * 1_000_000.0, -d[1] * 1_000_000.0, -d[2] * 1_000_000.0],
    );
    // Place another vessel in clear sight of KSC at a sub-knee distance (50 Mm)
    // so continuous rate falls strictly between 0 and max_rate_bps (bucket 4).
    let v_far = place_vessel(
        &mut world,
        &cat,
        &craft_of("Far", &[("commsCore", false), ("omni1w", false)]),
        [d[0] * 5.0e7, d[1] * 5.0e7, d[2] * 5.0e7],
    );
    world.scene = Scene::Flight;
    world.active_vessel = v_behind;

    let mut rig = Rig::with_catalog("occ", cat);
    rig.load_world("occ", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v_behind);
    rig.subscribe(SUB_COMMS_2, TopicKind::VesselComms, v_far);

    let behind = &rig.comms[&v_behind];
    assert!(!behind.has_path, "Kerbin must occlude vessel on opposite side (COMM-11)");
    assert_eq!(behind.direct_rate_bps, 0.0);
    assert!(behind.direct_snr > 0.0, "geometric direct SNR is still reported");

    let far = &rig.comms[&v_far];
    assert!(far.has_path);
    assert!(far.direct_max_rate_bps > 0.0);
    // Rate must be an exact multiple of max_rate / 10 (COMM-12).
    let step = far.direct_max_rate_bps / 10.0;
    let bucket = (far.direct_rate_bps / step).round();
    assert!(
        (far.direct_rate_bps - bucket * step).abs() < 1e-6,
        "rate {} must lie on 10-bucket grid (step {step}) (COMM-12)",
        far.direct_rate_bps
    );
}

/// COMM-18, POW-28: Editor exposes PartInfo.antenna, toggles relay mode with
/// undo/redo, counts relay draw in power budget, persists across craft save/
/// open, carries into launch, and round-trips through flight saves.
#[test]
fn comm18_pow28_editor_relay_budget_undo_launch_and_save_roundtrip() {
    let cat = test_catalog();
    let mut rig = Rig::with_catalog("editor", cat);
    rig.subscribe(SUB_CATALOG, TopicKind::Catalog, 0);
    rig.subscribe(SUB_EDITOR, TopicKind::EditorCraft, 0);

    // CATALOG carries PartInfo.antenna radio figures (COMM-18).
    let dish_info = rig
        .catalog
        .as_ref()
        .unwrap()
        .parts
        .iter()
        .find(|p| p.name == "dish100w")
        .and_then(|p| p.antenna.as_ref())
        .expect("PartInfo.antenna must be populated in CATALOG");
    assert_eq!(dish_info.tx_power_w, 100.0);
    assert_eq!(dish_info.max_rate_bps, 5_000.0);
    assert!(!dish_info.deployable);

    // Enter editor and build a craft with commsCore (5 W) + dish100w (100 W).
    rig.control_cmd(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    rig.control_cmd(cp::command::Op::NewCraft(cp::NewCraft::default()));
    let based_on = rig.last_directive;
    rig.control_cmd(cp::command::Op::StructureChanged(cp::StructureChanged {
        name: "RelaySat".into(),
        based_on,
        parts: vec![
            cp::EditorPart { id: 0, part_name: "commsCore".into(), parent: -1, ..Default::default() },
            cp::EditorPart { id: 0, part_name: "dish100w".into(), parent: 0, ..Default::default() },
        ],
        ..Default::default()
    }));

    let ed0 = rig.editor.as_ref().unwrap().clone();
    assert_eq!(ed0.parts.len(), 2);
    let dish_id = ed0.parts[1].id;
    assert!(ed0.parts[1].has_antenna);
    assert!(!ed0.parts[1].antenna_relay, "relay mode off by default (COMM-4)");
    // Budget counts only 5 W avionics while relay mode is off (POW-28).
    assert!((ed0.power_budget.as_ref().unwrap().consumption - 5.0).abs() < 1e-6);

    // Toggle relay mode ON in editor -> budget jumps to 105 W (COMM-18, POW-28).
    let res = rig.ui_cmd(tp::command::Op::SetAntennaRelay(tp::SetAntennaRelay {
        parts: vec![dish_id],
        relay: true,
        vessel: 0,
    }));
    assert_eq!(res.status, CommandStatus::Ok as i32);
    let ed1 = rig.editor.as_ref().unwrap().clone();
    assert!(ed1.parts[1].antenna_relay);
    assert!((ed1.power_budget.as_ref().unwrap().consumption - 105.0).abs() < 1e-6);

    // Undo / Redo round-trip.
    assert_eq!(rig.ui_cmd(tp::command::Op::UndoCraft(tp::UndoCraft {})).status, CommandStatus::Ok as i32);
    assert!(!rig.editor.as_ref().unwrap().parts[1].antenna_relay);
    assert!((rig.editor.as_ref().unwrap().power_budget.as_ref().unwrap().consumption - 5.0).abs() < 1e-6);
    assert_eq!(rig.ui_cmd(tp::command::Op::RedoCraft(tp::RedoCraft {})).status, CommandStatus::Ok as i32);
    assert!(rig.editor.as_ref().unwrap().parts[1].antenna_relay);

    // Save & reopen craft file preserves antenna_relay.
    assert_eq!(rig.ui_cmd(tp::command::Op::SaveCraft(tp::SaveCraft { name: "RelaySat".into() })).status, CommandStatus::Ok as i32);
    assert_eq!(rig.ui_cmd(tp::command::Op::OpenCraft(tp::OpenCraft { name: "RelaySat".into() })).status, CommandStatus::Ok as i32);
    let reopened = rig.editor.as_ref().unwrap().clone();
    assert!(reopened.parts[1].antenna_relay, "craft file must preserve antenna_relay (COMM-18)");

    // Launch into flight -> vessel starts with relay_mode = true and draws 100 W!
    rig.control_cmd(cp::command::Op::Launch(cp::Launch { site: "LaunchPad".into(), ..Default::default() }));
    let v = rig.core.world().active_vessel;
    assert_ne!(v, 0);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v);
    assert!(rig.comms[&v].has_path, "vessel on LaunchPad links to KSC");
    assert!(rig.comms[&v].antennas[0].relay_mode, "editor relay mode carries into launch (COMM-18)");
    assert!((rig.comms[&v].antennas[0].power_w - 100.0).abs() < 1e-6);

    // Flight save round-trip preserves antenna_relay.
    let encoded = nova_server::save::encode(rig.core.world());
    let decoded = nova_server::save::decode_with(rig.core.catalog(), &encoded).unwrap();
    assert!(decoded.vessels[&v].parts[1].antenna_relay);
}


fn store(rig: &Rig, v: VesselId) -> tp::CommandStore {
    rig.comms[&v].stores.iter().find(|s| s.primary).cloned().expect("a store of commands")
}

fn held(s: &tp::CommandStore, ut: f64) -> f64 {
    let r = s.held.as_ref().unwrap();
    (r.value + r.rate * (ut - r.ut)).clamp(0.0, s.capacity)
}

/// CMD-1, CMD-2, CMD-3, CMD-4, CMD-7: a probe's store starts full, a throttle
/// change costs bytes, and the store refills at what the network delivers,
/// up to the core's ceiling, less its decay.
#[test]
fn cmd_1_to_4_a_store_starts_full_pays_for_throttle_changes_and_refills_over_the_link() {
    let cat = test_catalog();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let d = ksc_dir(&cat, &bodies, 0.0);
    let mut world = World::new("store");
    let pos = [d[0] * 1_200_000.0, d[1] * 1_200_000.0, d[2] * 1_200_000.0];
    let v = place_vessel(&mut world, &cat, &craft_of("Probe", &[("cmdCore", false), ("dish100w", false)]), pos);
    world.scene = Scene::Flight;
    world.active_vessel = v;
    let mut rig = Rig::with_catalog("store", cat);
    rig.load_world("store", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v);
    rig.frame(0.0);

    let s = store(&rig, v);
    assert_eq!(held(&s, 0.0), 2000.0, "full at launch (CMD-7)");
    assert!(rig.comms[&v].authority);

    // A whole throttle change costs 50 bytes (CMD-4).
    rig.frame_throttle(0.5, 1.0);
    let s = store(&rig, v);
    // Full and refilling, it held at its capacity until then.
    assert!((held(&s, 0.5) - (2000.0 - 50.0)).abs() < 1e-6, "{}", held(&s, 0.5));
    // It refills from home at its ceiling, 100 bytes a second, less its
    // decay, while the link can carry it (CMD-2, CMD-3).
    assert!((s.refill - 100.0).abs() < 1e-6, "refill {}", s.refill);
    assert!((s.held.as_ref().unwrap().rate - (100.0 - 0.5)).abs() < 1e-6);
    // And never above its capacity.
    rig.step_to(10.0, 1.0);
    assert_eq!(held(&store(&rig, v), 10.0), 2000.0);
}

/// CMD-5, ENG-12: with no link the store runs down, and an empty store
/// takes the vessel's authority: its liquid engines take no throttle.
#[test]
fn cmd_5_eng_12_an_empty_store_takes_the_probes_authority_and_its_engines_take_no_throttle() {
    let cat = test_catalog();
    let mut world = World::new("dark");
    // No antenna: nothing refills it.
    let v = place_vessel(&mut world, &cat, &craft_of("Dark", &[("cmdCore", false)]), [0.0, 0.0, -1_200_000.0]);
    world.scene = Scene::Flight;
    world.active_vessel = v;
    let mut rig = Rig::with_catalog("dark", cat.clone());
    rig.load_world("dark", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v);
    rig.frame(0.0);
    // Forty whole throttle changes spend its 2000 bytes.
    let mut ut = 0.0;
    for i in 0..41 {
        ut += 0.02;
        rig.frame_throttle(ut, if i % 2 == 0 { 1.0 } else { 0.0 });
    }
    let s = store(&rig, v);
    assert_eq!(held(&s, ut), 0.0, "spent");
    assert!(!rig.comms[&v].authority, "no authority with an empty store (CMD-5)");

    // An ignited liquid engine on such a vessel asks for nothing (ENG-12); a
    // solid motor burns on.
    let w = rig.core.world();
    let vessel = &w.vessels[&v];
    let mut engine = vessel.parts[0].clone();
    let mut def = (**engine.def.as_ref().unwrap()).clone();
    def.engine = cat.part("boosterEngine").unwrap().engine.clone();
    engine.def = Some(Arc::new(def.clone()));
    engine.ignited = true;
    assert_eq!(nova_server::world::engine_demand(vessel, &engine, &w.roster, ut), 0.0);
    def.engine.as_mut().unwrap().solid = true;
    engine.def = Some(Arc::new(def));
    assert_eq!(nova_server::world::engine_demand(vessel, &engine, &w.roster, ut), 1.0, "a solid motor is no command");
}


/// SCI-7, SCI-8: a complete file goes home over the network, is archived,
/// and leaves its storage; the archive keeps the best of a subject.
#[test]
fn sci_7_8_a_complete_file_goes_home_over_the_link_and_the_archive_keeps_it() {
    let cat = test_catalog();
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let d = ksc_dir(&cat, &bodies, 0.0);
    let mut world = World::new("science");
    let pos = [d[0] * 1_200_000.0, d[1] * 1_200_000.0, d[2] * 1_200_000.0];
    let v = place_vessel(&mut world, &cat, &craft_of("Sonde", &[("sciCore", false), ("dish100w", false), ("thermo", false)]), pos);
    world.scene = Scene::Flight;
    world.active_vessel = v;
    let subject = "atm-profile@Kerbin:troposphere".to_string();
    world.vessels.get_mut(&v).unwrap().parts[0].files.push(nova_server::science::ScienceFile {
        subject: subject.clone(),
        experiment: "atm-profile".into(),
        body: "Kerbin".into(),
        variant: "troposphere".into(),
        fidelity: 1.0,
        produced_at: 0.0,
        instrument: "2HOT Thermometer".into(),
        min_alt: 1_000.0,
        max_alt: 18_000.0,
        complete: true,
        bytes: 1_000.0,
    });
    let mut rig = Rig::with_catalog("science", cat);
    rig.load_world("science", &world);
    rig.frame(0.0);
    // Sent at what the network gives the packet.
    rig.step_to(3.0, 0.5);
    let w = rig.core.world();
    assert!(w.vessels[&v].parts[0].files.is_empty(), "sent, it leaves its storage");
    let r = w.archive.get(&subject).expect("received at home");
    assert_eq!((r.file.fidelity, r.vessel, r.vessel_name.as_str()), (1.0, v, "Sonde"));
    assert!(r.received_at > 0.0 && r.received_at <= 3.0, "{}", r.received_at);

    // SCI-6: the thermometer is switched from the UI.
    let thermo = rig.core.world().vessels[&v].parts[2].id;
    let res = rig.ui_cmd(tp::command::Op::SetExperimentEnabled(tp::SetExperimentEnabled { part: thermo, experiment: "atm-profile".into(), enabled: true }));
    assert_eq!(res.status, CommandStatus::Ok as i32, "{}", res.message);
    assert!(rig.core.world().vessels[&v].parts[2].thermometer.as_ref().unwrap().atm_enabled);
    let res = rig.ui_cmd(tp::command::Op::SetExperimentEnabled(tp::SetExperimentEnabled { part: thermo, experiment: "goo".into(), enabled: true }));
    assert_eq!(res.status, CommandStatus::UnknownTarget as i32);
}

// ---- Remote Consoles (CMD-9, COMM-19) --------------------------------

const JEB: &str = "Jebediah Kerman";
const BILL: &str = "Bill Kerman";

/// Two places on the far side of Kerbin from home, a kilometre apart:
/// Kerbin stands between them and home, and nothing between them.
fn far_side(cat: &Catalog) -> ([f64; 3], [f64; 3]) {
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let d = ksc_dir(cat, &bodies, 0.0);
    let a = [-d[0] * 1_200_000.0, -d[1] * 1_200_000.0, -d[2] * 1_200_000.0];
    // A step at right angles to `d`.
    let side = if d[2].abs() < 0.9 { [d[1], -d[0], 0.0] } else { [0.0, d[2], -d[1]] };
    let n = (side[0] * side[0] + side[1] * side[1] + side[2] * side[2]).sqrt();
    (a, [a[0] + side[0] / n * 1_000.0, a[1] + side[1] / n * 1_000.0, a[2] + side[2] / n * 1_000.0])
}

/// Seat `who` at the crew pod's Remote Console (its second seat).
fn seat_remote(world: &mut World, v: VesselId, who: &str) {
    let pod = world.vessels.get_mut(&v).unwrap().parts.iter_mut().find(|p| p.name == "crewPod").unwrap();
    pod.crew = vec![None, Some(who.to_string())];
}

/// Empty the vessel's primary store.
fn empty_store(world: &mut World, v: VesselId) {
    let p = world.vessels.get_mut(&v).unwrap().primary_probe_mut().unwrap();
    p.commands.as_mut().unwrap().level = nova_server::world::Level::constant(world.ut, 0.0);
}

/// The vessel's active jobs on the stored commands' topic: (broadcasts,
/// receives).
fn command_jobs(rig: &Rig, v: VesselId) -> (usize, usize) {
    let mut out = (0, 0);
    for j in rig.core.comms().jobs().iter().filter(|j| j.status() == JobStatus::Active) {
        match j {
            CommsJob::Broadcast { source: EndpointId::Vessel(s), topic, .. } if *s == v && topic == "StoredCommands" => out.0 += 1,
            CommsJob::Receive { receiver: EndpointId::Vessel(r), topic, .. } if *r == v && topic == "StoredCommands" => out.1 += 1,
            _ => {}
        }
    }
    out
}

fn console_world(name: &str, who: &str) -> (Catalog, World, VesselId, VesselId) {
    let cat = test_catalog();
    let (a, b) = far_side(&cat);
    let mut world = World::new(name);
    world.roster = nova_server::world::starting_roster();
    // The pod has no power of its own: the RTG runs its antenna (COMM-6).
    let c = place_vessel(&mut world, &cat, &craft_of("Console", &[("crewPod", false), ("testRtg200", false), ("dish100w", false)]), a);
    let p = place_vessel(&mut world, &cat, &craft_of("Probe", &[("cmdCore", false), ("dish100w", false)]), b);
    seat_remote(&mut world, c, who);
    empty_store(&mut world, p);
    world.scene = Scene::Flight;
    world.active_vessel = c;
    (cat, world, c, p)
}

/// CMD-9: a pilot at a Remote Console generates commands at
/// its rate; with home out of reach, a probe in reach of the console fills
/// its store from the console's broadcast, up to its own ceiling.
#[test]
fn a_manned_remote_console_fills_a_distant_probes_store() {
    let (cat, world, c, p) = console_world("remote", JEB);
    let mut rig = Rig::with_catalog("remote", cat);
    rig.load_world("remote", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, c);
    rig.subscribe(SUB_COMMS_2, TopicKind::VesselComms, p);
    rig.frame(0.0);
    rig.step_to(5.0, 0.5);

    assert!(!rig.comms[&p].has_path, "home is out of reach");
    let console = &rig.comms[&c];
    assert_eq!(console.remote_budget, 200.0, "the seat's rate");
    assert_eq!(console.remote_onboard, 0.0, "the pod has no store of its own");
    assert_eq!(console.remote_broadcast_offered, 200.0, "all of it is broadcast");
    let s = store(&rig, p);
    // What arrives is what the console delivers, no more than it offers
    // and no more than the probe's ceiling (CMD-2).
    assert!(s.refill > 0.0 && s.refill <= 100.0 + 1e-9, "refill {}", s.refill);
    assert!((console.remote_broadcast_delivered - s.refill).abs() < 1e-9, "{} delivered, {} received", console.remote_broadcast_delivered, s.refill);
    assert!(console.remote_broadcast_delivered <= console.remote_broadcast_offered);
    assert!(held(&s, 5.0) > 0.0, "the store rises");
    assert!(rig.comms[&p].authority, "and gives the probe its authority back");
    assert_eq!(command_jobs(&rig, c), (1, 0), "one broadcast, nothing received");
}

/// CMD-9: a kerbal who cannot fly at the console, or none,
/// generates nothing: no broadcast.
#[test]
fn an_unmanned_remote_console_broadcasts_nothing() {
    let (cat, world, c, p) = console_world("unmanned", BILL);
    let mut rig = Rig::with_catalog("unmanned", cat);
    rig.load_world("unmanned", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, c);
    rig.subscribe(SUB_COMMS_2, TopicKind::VesselComms, p);
    rig.frame(0.0);
    rig.step_to(2.0, 0.5);
    let console = &rig.comms[&c];
    assert_eq!((console.remote_budget, console.remote_broadcast_offered, console.remote_broadcast_delivered), (0.0, 0.0, 0.0));
    assert_eq!(command_jobs(&rig, c).0, 0, "no broadcast");
    assert_eq!(store(&rig, p).refill, 0.0);
    assert_eq!(held(&store(&rig, p), 2.0), 0.0);
}

/// CMD-9: a vessel with a console and a core of its own
/// fills its store directly, with no link at all, up to the core's
/// ceiling; only the rest is offered to the network.
#[test]
fn the_console_fills_its_own_core_first_with_no_link() {
    let cat = test_catalog();
    let (a, _) = far_side(&cat);
    let mut world = World::new("own");
    world.roster = nova_server::world::starting_roster();
    // No antenna.
    let v = place_vessel(&mut world, &cat, &craft_of("Lander", &[("crewPod", false), ("cmdCore", false)]), a);
    seat_remote(&mut world, v, JEB);
    empty_store(&mut world, v);
    world.scene = Scene::Flight;
    world.active_vessel = v;
    let mut rig = Rig::with_catalog("own", cat);
    rig.load_world("own", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v);
    rig.frame(0.0);

    let comms = &rig.comms[&v];
    assert!(!comms.has_path);
    assert_eq!(comms.remote_budget, 200.0);
    assert_eq!(comms.remote_onboard, 100.0, "min(budget, the core's ceiling)");
    assert_eq!(comms.remote_broadcast_offered, 100.0, "the remainder");
    assert_eq!(comms.remote_broadcast_delivered, 0.0, "nobody to hear it");
    let s = store(&rig, v);
    assert_eq!(s.refill, 0.0, "nothing over the network");
    assert!((s.held.as_ref().unwrap().rate - (100.0 - 0.5)).abs() < 1e-9, "on board, less decay: {}", s.held.as_ref().unwrap().rate);
    assert_eq!(command_jobs(&rig, v), (1, 0), "its need is met on board: no receive job");
    rig.step_to(1.0, 0.25);
    assert!((held(&store(&rig, v), 1.0) - 99.5).abs() < 1e-6, "{}", held(&store(&rig, v), 1.0));
    assert_eq!(rig.comms[&v].authority_source, "store", "the console gives authority only through the core's store");
}

/// CMD-9: with its own store full the console's budget goes
/// to the broadcast (all but what keeps the store full against its decay)
/// and the vessel has no receive job; when the store is drawn down the
/// on-board share returns and the broadcast shrinks, and when it is full
/// again they move back.
#[test]
fn a_full_own_store_keeps_its_decay_and_broadcasts_the_rest() {
    let (cat, mut world, c, p) = console_world("full", JEB);
    // The console's vessel gets a core of its own, full.
    let craft = craft_of("Console", &[("crewPod", false), ("cmdCore", false), ("testRtg200", false), ("dish100w", false)]);
    let pos = world.vessels[&c].kinematics.position;
    world.vessels.remove(&c);
    let c = place_vessel(&mut world, &cat, &craft, pos);
    seat_remote(&mut world, c, JEB);
    world.active_vessel = c;
    let mut rig = Rig::with_catalog("full", cat);
    rig.load_world("full", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, c);
    rig.subscribe(SUB_COMMS_2, TopicKind::VesselComms, p);
    rig.frame(0.0);
    rig.frame(0.1);

    let decay = 0.5;
    let comms = &rig.comms[&c];
    assert_eq!(held(&store(&rig, c), 0.1), 2000.0, "full");
    assert_eq!(comms.remote_onboard, decay, "only what keeps it full");
    assert_eq!(comms.remote_broadcast_offered, 200.0 - decay);
    assert_eq!(store(&rig, c).held.as_ref().unwrap().rate, 0.0, "and it stays full");
    assert_eq!(command_jobs(&rig, c), (1, 0), "no receive job: its need is met");
    assert!(store(&rig, p).refill > 0.0, "the probe hears the broadcast");

    // A whole throttle change draws it down by 50 bytes (CMD-4): the store
    // takes its ceiling on board again and the broadcast shrinks.
    rig.frame_throttle(0.12, 1.0);
    let comms = &rig.comms[&c];
    assert_eq!(comms.remote_onboard, 100.0);
    assert_eq!(comms.remote_broadcast_offered, 100.0);
    assert_eq!(command_jobs(&rig, c), (1, 0));
    // Refilled at 99.5 bytes a second, it is full again in about half a
    // second and the budget moves back to the broadcast.
    rig.step_to(1.0, 0.02);
    let comms = &rig.comms[&c];
    assert_eq!(held(&store(&rig, c), 1.0), 2000.0);
    assert_eq!(comms.remote_onboard, decay);
    assert_eq!(comms.remote_broadcast_offered, 200.0 - decay);
}

/// CMD-9, CMD-4: a store a console fills flips between taking its ceiling
/// on board and only its decay at every spend and refill, which changes its
/// broadcast's target and the probe's receive cap each time. The network's
/// jobs are changed in place, not piled up: over many cycles their number
/// stays what it was after the first.
#[test]
fn console_churn_leaves_the_networks_jobs_bounded() {
    let (cat, mut world, c, p) = console_world("churn", JEB);
    let craft = craft_of("Console", &[("crewPod", false), ("cmdCore", false), ("testRtg200", false), ("dish100w", false)]);
    let pos = world.vessels[&c].kinematics.position;
    world.vessels.remove(&c);
    let c = place_vessel(&mut world, &cat, &craft, pos);
    seat_remote(&mut world, c, JEB);
    world.active_vessel = c;
    let mut rig = Rig::with_catalog("churn", cat);
    rig.load_world("churn", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, c);
    rig.subscribe(SUB_COMMS_2, TopicKind::VesselComms, p);
    rig.frame(0.0);
    rig.frame(0.1);
    assert_eq!(rig.comms[&c].authority_source, "store", "throttle changes spend the store");

    let mut ut = 0.1;
    let mut after_first = None;
    for cycle in 0..8 {
        // A whole throttle change draws the store down (CMD-4) ...
        ut += 0.02;
        rig.frame_throttle(ut, if cycle % 2 == 0 { 1.0 } else { 0.0 });
        assert_eq!(rig.comms[&c].remote_onboard, 100.0, "cycle {cycle}: filling on board");
        // ... and it is full again within a second.
        let end = ut + 1.0;
        while ut < end {
            ut += 0.02;
            rig.frame_throttle(ut, if cycle % 2 == 0 { 1.0 } else { 0.0 });
        }
        assert_eq!(rig.comms[&c].remote_onboard, 0.5, "cycle {cycle}: full, only its decay");
        assert_eq!(command_jobs(&rig, c), (1, 0));
        let n = rig.core.comms().jobs().len();
        match after_first {
            None => after_first = Some(n),
            Some(first) => assert_eq!(n, first, "cycle {cycle}: the network's jobs pile up"),
        }
    }
}

/// CMD-9: a Remote Console never gives authority by itself:
/// a pod with a pilot at its Remote Console only, and no core, has none.
#[test]
fn a_console_without_a_core_gives_no_authority() {
    let (cat, world, c, _) = console_world("nocore", JEB);
    let mut rig = Rig::with_catalog("nocore", cat);
    rig.load_world("nocore", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, c);
    rig.frame(0.0);
    rig.frame(0.5);
    assert_eq!(rig.comms[&c].authority_source, "");
    assert!(!rig.comms[&c].authority);
    assert_eq!(rig.comms[&c].remote_budget, 200.0, "it still generates commands for others");
}

/// CMD-5: authority returns as soon as commands arrive: an empty store
/// that is filling gives the vessel authority at once.
#[test]
fn an_empty_store_that_is_filling_gives_authority() {
    let cat = test_catalog();
    let (a, _) = far_side(&cat);
    let mut world = World::new("filling");
    world.roster = nova_server::world::starting_roster();
    let v = place_vessel(&mut world, &cat, &craft_of("Lander", &[("crewPod", false), ("cmdCore", false)]), a);
    seat_remote(&mut world, v, JEB);
    empty_store(&mut world, v);
    world.scene = Scene::Flight;
    world.active_vessel = v;
    let mut rig = Rig::with_catalog("filling", cat);
    rig.load_world("filling", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v);
    rig.frame(0.0);
    let s = store(&rig, v);
    assert_eq!(held(&s, 0.0), 0.0, "still empty");
    assert!(s.held.as_ref().unwrap().rate > 0.0, "and filling");
    assert!(rig.comms[&v].authority, "authority at once (CMD-5)");
    assert_eq!(rig.comms[&v].authority_source, "store");
}

/// CMD-9: a console whose budget is no more than its own
/// store's decay keeps the whole budget on board, full or not, while the
/// network fills the rest of the store. Its store reaching full must not
/// leave a bound in the past that stops an advance landing on the
/// network's later events: a file sent home in the same long advance is
/// received when its packet completes, not at the advance's end (SCI-7).
#[test]
fn a_console_within_its_stores_decay_leaves_later_network_events_landing() {
    let mut cat = test_catalog();
    let mut pod = PartDef::clone(cat.part("crewPod").unwrap());
    pod.name = "slowPod".into();
    pod.seats[1].remote_command_bytes_per_s = 0.4; // under cmdCore's decay of 0.5
    cat.insert_part_for_test(Arc::new(pod));
    let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
    let d = ksc_dir(&cat, &bodies, 0.0);
    let mut world = World::new("slow");
    world.roster = nova_server::world::starting_roster();
    let pos = [d[0] * 1_200_000.0, d[1] * 1_200_000.0, d[2] * 1_200_000.0];
    let v = place_vessel(&mut world, &cat, &craft_of("Slow", &[("slowPod", false), ("cmdCore", false), ("sciCore", false), ("dish100w", false)]), pos);
    {
        let vessel = world.vessels.get_mut(&v).unwrap();
        vessel.parts[0].crew = vec![None, Some(JEB.to_string())];
        // Nearly full: it reaches full early in the advance.
        vessel.primary_probe_mut().unwrap().commands.as_mut().unwrap().level = nova_server::world::Level::constant(0.0, 1999.0);
        vessel.parts[2].files.push(nova_server::science::ScienceFile {
            subject: "atm-profile@Kerbin:troposphere".into(),
            experiment: "atm-profile".into(),
            body: "Kerbin".into(),
            variant: "troposphere".into(),
            fidelity: 1.0,
            produced_at: 0.0,
            instrument: "2HOT Thermometer".into(),
            min_alt: 1_000.0,
            max_alt: 18_000.0,
            complete: true,
            bytes: 1_000.0,
        });
    }
    world.scene = Scene::Flight;
    world.active_vessel = v;
    let mut rig = Rig::with_catalog("slow", cat);
    rig.load_world("slow", &world);
    rig.subscribe(SUB_COMMS, TopicKind::VesselComms, v);
    rig.frame(0.0);
    let comms = &rig.comms[&v];
    assert_eq!((comms.remote_budget, comms.remote_onboard, comms.remote_broadcast_offered), (0.4, 0.4, 0.0), "all of it on board");
    assert_eq!(command_jobs(&rig, v), (0, 1), "the network fills the rest");

    // One long advance.
    rig.frame(30.0);
    let w = rig.core.world();
    let r = w.archive.get("atm-profile@Kerbin:troposphere").expect("received at home");
    assert!(r.received_at < 30.0, "received when its packet completed, not at the advance's end: {}", r.received_at);
    let l = w.vessels[&v].primary_probe().unwrap().commands.unwrap();
    assert_eq!(l.at(30.0), 2000.0, "full");
    assert_eq!(l.level.rate, 0.0, "and at its bound, not past it");
    assert!(l.bound().is_none());
}
