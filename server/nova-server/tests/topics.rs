//! The topic channel against a real server (specs/topic-protocol.md):
//! commands and their ordering guarantee, event-driven silence, several
//! clients, game-level operations from the UI while KSP is flying.

mod common;

use common::{close, TestServer};
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_scripted_client::client::DT;
use nova_scripted_client::topics::TopicState;
use nova_scripted_client::ScriptedClient;
use tp::server_event::Kind as Ev;
use tp::TopicKind;

fn part_named(c: &ScriptedClient, vessel: u32, name: &str) -> u32 {
    c.vessels[&vessel].parts.iter().find(|p| p.name == name).unwrap().id
}

/// A server with a two-stage craft on the pad, and its KSP stand-in.
fn on_the_pad() -> (TestServer, ScriptedClient, u32) {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("two-stage").unwrap();
    c.run_for(0.5).unwrap();
    (server, c, v)
}

#[test]
fn a_commands_effect_arrives_before_its_result_in_the_same_message() {
    let (server, mut c, v) = on_the_pad();
    let cryo = part_named(&c, v, "cryoTank");
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    let sub = ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    let mut other = server.probe();
    other.subscribe(TopicKind::VesselTanks, v).unwrap();

    let before = ui.tank(v, cryo, 0).unwrap().clone();
    // Launched with its cooler running: a hundredth of what plain
    // insulation would lose, for about 4 W.
    assert_eq!((before.cooling_stage, before.cooling_max_stage), (1, 1));
    assert!(close(before.boiloff_rate, 2000.0 * 5.0e-6 * 0.01, 1e-15) && close(before.amount.unwrap().rate, -before.boiloff_rate, 1e-15));
    assert!(before.cooler_power > 4.0 && before.cooler_power == before.cooler_rated_power && before.cooler_heat > before.cooler_power);
    let level_before = ui.amount(v, "Liquid Hydrogen", c.ut);

    let (result, index) = ui
        .command(tp::command::Op::SetTankCooling(tp::SetTankCooling { part: cryo, tank: 0, stage: 0 }))
        .unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32);
    // One message: the tank delta, then the result.
    let message = &ui.messages[index];
    let kinds: Vec<&str> = message
        .events
        .iter()
        .map(|e| match &e.kind {
            Some(Ev::Data(d)) if d.sub == sub && d.delta => "tanks-delta",
            Some(Ev::Result(_)) => "result",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["tanks-delta", "result"]);
    // So when the result is in hand the view already shows the effect,
    // with no optimistic state.
    let after = ui.tank(v, cryo, 0).unwrap().clone();
    // The cooler off: the insulation alone, ten times the loss, no power.
    assert_eq!((after.cooling_stage, after.cooler_power, after.cooler_rated_power, after.cooler_heat), (0, 0.0, 0.0, 0.0));
    assert!(close(after.boiloff_rate, 2000.0 * 5.0e-6 * 0.10, 1e-15) && close(after.amount.unwrap().rate, -after.boiloff_rate, 1e-15));
    assert!(close(ui.amount(v, "Liquid Hydrogen", c.ut), level_before, 1e-9), "the level is continuous across the change");
    // Only the changed part was sent, not the vessel.
    let Some(Ev::Data(d)) = &message.events[0].kind else { unreachable!() };
    let Some(tp::topic_data::Payload::Tanks(t)) = &d.payload else { panic!("tanks payload") };
    assert_eq!(t.parts.iter().map(|p| p.part).collect::<Vec<_>>(), vec![cryo]);

    // The other UI saw the effect and no result.
    other.sync().unwrap();
    assert_eq!(other.tank(v, cryo, 0).unwrap().cooling_stage, 0);
    assert!(other.messages.iter().all(|m| m.events.iter().all(|e| !matches!(e.kind, Some(Ev::Result(_))))));

    // Out of range is refused and changes nothing.
    let (result, _) = ui
        .command(tp::command::Op::SetTankCooling(tp::SetTankCooling { part: cryo, tank: 0, stage: 2 }))
        .unwrap();
    assert_eq!(result.status, tp::CommandStatus::InvalidArgument as i32);
    assert_eq!(ui.tank(v, cryo, 0).unwrap().cooling_stage, 0);
    let (result, _) = ui
        .command(tp::command::Op::SetTankCooling(tp::SetTankCooling { part: cryo, tank: 9, stage: 0 }))
        .unwrap();
    assert_eq!(result.status, tp::CommandStatus::UnknownTarget as i32);
    c.run_for(0.1).unwrap();
}

#[test]
fn nothing_is_sent_while_nothing_changes_and_nothing_for_topics_nobody_watches() {
    let (server, mut c, v) = on_the_pad();
    let cryo = part_named(&c, v, "cryoTank");
    let mut ui = server.probe();
    let tanks = ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    ui.subscribe(TopicKind::VesselStructure, v).unwrap();
    ui.subscribe(TopicKind::Session, 0).unwrap();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    // With the cooler on, nothing on this vessel has a rate.
    ui.command(tp::command::Op::SetTankCooling(tp::SetTankCooling { part: cryo, tank: 0, stage: 1 })).unwrap();
    ui.sync().unwrap();

    // 500 frames (10 s of UT): only the Pong.
    let before = ui.messages.len();
    c.run_for(500.0 * DT).unwrap();
    ui.sync().unwrap();
    assert_eq!(ui.messages.len() - before, 1, "{:?}", &ui.messages[before..]);

    // A burn changes rates once; an unsubscribed topic sends nothing at all.
    ui.unsubscribe(tanks).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    let pad = c.altitude(&c.vessels[&v]);
    c.run_for(1.0).unwrap();
    assert!(c.altitude(&c.vessels[&v]) > pad + 1.0, "lifted off");
    // The fleet list is shown at most once a second of real time, and the
    // lockstep clock runs a second of UT in less: one more look after it.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    c.step().unwrap();
    ui.sync().unwrap();
    // What does arrive is the fleet list, which is subscribed: the vessel
    // has left the pad and its orbit is changing under thrust (it lifts
    // off; one look).
    let since: Vec<_> = ui.messages[before + 1..].iter().flat_map(|m| &m.events).collect();
    assert!(since.iter().all(|e| match &e.kind {
        Some(Ev::Pong(_)) => true,
        Some(Ev::Data(d)) => matches!(d.payload, Some(tp::topic_data::Payload::Vessels(_))) && d.delta,
        _ => false,
    }), "tank rates changed but nobody is subscribed: {:?}", &ui.messages[before..]);
    assert!(ui.messages.len() - before <= 4, "{:?}", &ui.messages[before..]);
    assert_eq!(ui.vessels[&v].situation, tp::Situation::Flying as i32);
    assert!(ui.vessels[&v].orbit.is_some() && !ui.vessels[&v].on_rails && ui.vessels[&v].materialised);
    // No whole-world snapshots, ever: nothing arrived without a subscription.
    for m in &ui.messages {
        for e in &m.events {
            if let Some(Ev::Data(d)) = &e.kind {
                assert_ne!(d.sub, 0);
            }
        }
    }
}

#[test]
fn a_ui_quicksave_is_the_servers_world_and_a_ui_quickload_reaches_ksp() {
    let (server, mut c, v) = on_the_pad();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(3.0).unwrap();

    // Quicksave from the UI: the world is the server's, so it is saved at
    // once (architecture §8), where the last snapshot placed the vessel.
    let (result, _) = ui.command(tp::command::Op::Quicksave(tp::Quicksave {})).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32, "{}", result.message);
    let save_ut = c.ut;
    let saved = nova_server::save::read(&server.quicksave_path()).unwrap();
    assert_eq!(saved.ut, save_ut);
    assert_eq!(saved.vessels[&v].kinematics.position, c.vessels[&v].position);
    let saved_rp1 = ui.amount(v, "RP-1", save_ut);

    c.run_for(3.0).unwrap();
    let epoch = c.epoch;

    // Quickload from the UI while KSP is flying. The result follows the new
    // timeline in the same message.
    let (result, index) = ui.command(tp::command::Op::Quickload(tp::Quickload {})).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32);
    let message = &ui.messages[index];
    assert!(matches!(&message.events[0].kind, Some(Ev::Data(d)) if matches!(&d.payload, Some(tp::topic_data::Payload::Clock(k)) if k.epoch == epoch + 1)));
    assert!(matches!(message.events.last().unwrap().kind, Some(Ev::Result(_))));
    assert_eq!(message.events.len(), 3, "clock, tanks, result");
    let clock = ui.clock.unwrap();
    assert!(clock.ut == save_ut, "UT is the save's: {clock:?}");
    assert!(close(ui.amount(v, "RP-1", save_ut), saved_rp1, 1e-9));

    // KSP learns of it at its next frame: it reconciles, and carries on from
    // the save. Nothing it sent is applied to the wrong timeline.
    c.poll().unwrap();
    assert_eq!((c.epoch, c.ut), (epoch + 1, save_ut));
    assert_eq!(c.stale_frames, 0, "the control channel is in order: nothing of the old timeline after the new");
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    assert_eq!(ui.clock.unwrap().ut, c.ut, "the UI's clock went on from the save with KSP's");
    let flows = nova_server::catalog::part_def("boosterEngine").unwrap().engine.as_ref().unwrap().max_volume_flows();
    assert!(close(ui.amount(v, "RP-1", c.ut), saved_rp1 - flows[0].1 * (c.ut - save_ut), 1e-6));

    // Revert from the UI.
    let (result, _) = ui.command(tp::command::Op::RevertToLaunch(tp::RevertToLaunch {})).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32);
    assert_eq!(ui.amount(v, "RP-1", 0.0), 1350.0);
    c.poll().unwrap();
    assert_eq!((c.epoch, c.ut), (epoch + 2, 0.0));
    assert!(matches!(c.vessels[&v].situation, cp::Situation::Prelaunch | cp::Situation::Landed), "back on the pad");
}

#[test]
fn with_no_ksp_connected_a_save_is_immediate_and_a_load_works() {
    let (server, mut c, v) = on_the_pad();
    c.run_for(1.0).unwrap();
    let ut = c.ut;
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    drop(c);
    ui.wait_clock_restated().unwrap();
    let (result, _) = ui.command(tp::command::Op::Quicksave(tp::Quicksave {})).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32, "{}", result.message);
    assert_eq!(nova_server::save::read(&server.quicksave_path()).unwrap().ut, ut);
    let epoch = ui.clock.unwrap().epoch;
    let (result, _) = ui.command(tp::command::Op::LoadGame(tp::LoadGame { name: "quicksave".into() })).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32);
    assert_eq!(ui.clock.unwrap().epoch, epoch + 1);
    assert!(ui.vessels.contains_key(&v));
}

#[test]
fn switching_vessel_from_the_ui_updates_the_session_and_tells_ksp() {
    let (server, mut c, v) = on_the_pad();
    let w = c.launch("probe").unwrap();
    c.run_for(0.1).unwrap();
    assert_eq!(c.active_vessel, w);
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Session, 0).unwrap();
    assert_eq!(ui.session.unwrap().active_vessel, w);

    let (result, index) = ui.command(tp::command::Op::SwitchVessel(tp::SwitchVessel { vessel: v })).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32);
    assert_eq!(ui.session.unwrap().active_vessel, v);
    assert_eq!(ui.messages[index].events.len(), 2, "session, then result");
    c.step().unwrap();
    assert_eq!(c.active_vessel, v);
    assert_eq!(c.active_directives, vec![v], "by a SetActiveVessel directive");
    assert_eq!(c.reconciles.last().unwrap().active_vessel, w, "no desired world was restated for it");
    // Both vessels stayed materialised and untouched.
    assert_eq!(c.stats.torn_down + c.stats.rebuilt, 0);

    // Leaving flight: nothing is materialised, everything is a ghost.
    c.command_ok(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::TrackingStation as i32 })).unwrap();
    assert_eq!(c.scene, cp::Scene::TrackingStation);
    assert!(c.vessels.is_empty());
    let last = c.reconciles.last().unwrap();
    assert_eq!(last.ghosts.iter().map(|g| g.vessel).collect::<Vec<_>>(), vec![v, w]);
    ui.sync().unwrap();
    assert_eq!(ui.session.unwrap().scene, tp::Scene::TrackingStation as i32);
}

#[test]
fn ping_reports_the_servers_monotonic_clock_and_the_clock_topic_tracks_ksp() {
    let (server, mut c, _v) = on_the_pad();
    let mut ui = server.probe();
    let t0 = ui.welcome.server_time;
    let t1 = ui.sync().unwrap();
    let t2 = ui.sync().unwrap();
    assert!(t0 > 0.0 && t0 <= t1 && t1 <= t2 && t2 - t0 < 5.0, "{t0} {t1} {t2}");

    ui.subscribe(TopicKind::Clock, 0).unwrap();
    // The scripted client steps the server's clock, so the clock stands
    // whenever nobody steps it, and the formula gives KSP's UT however long
    // after the last step it is read (topic-protocol §6.1).
    c.run_for(2.0).unwrap();
    let now = ui.sync().unwrap();
    let clock = ui.clock.unwrap();
    assert!(clock.server_time <= now);
    assert_eq!(ui.ut_at(now), Some(c.ut), "{clock:?}");
    assert_eq!(ui.ut_at(now + 60.0), Some(c.ut), "{clock:?}");
    assert_eq!(clock.rate, 1.0);

    assert_eq!(ui.states[&(TopicKind::Clock, 0)], TopicState::Live);
    let _ = server;
}

#[test]
fn pause_and_physics_warp_reach_the_ui_through_the_clock_and_the_flight_stays_exact() {
    let (server, mut c, v) = on_the_pad();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    assert_eq!(ui.clock.unwrap().ut, c.ut);
    let flows = nova_server::catalog::part_def("boosterEngine").unwrap().engine.as_ref().unwrap().max_volume_flows();
    let ignition = ui.tank(v, part_named(&c, v, "boosterTank"), 0).unwrap().amount.unwrap().ut;
    let expect = |ut: f64| 1350.0 - flows[0].1 * (ut - ignition);

    // Paused: the client's frames keep coming, UT holds, and the UI is
    // told once.
    c.set_paused(true).unwrap();
    let ut = c.ut;
    c.step().unwrap();
    ui.sync().unwrap();
    let before = ui.messages.len();
    for _ in 0..50 {
        c.step().unwrap();
    }
    ui.sync().unwrap();
    let clock = ui.clock.unwrap();
    assert_eq!((c.ut, clock.ut, clock.paused), (ut, ut, true));
    assert_eq!(ui.messages.len() - before, 1, "only the Pong: {:?}", &ui.messages[before..]);
    assert!(close(ui.amount(v, "RP-1", ui.ut_at(clock.server_time + 5.0).unwrap()), expect(ut), 1e-6), "nothing drains while paused");

    // Physics warp 4: four ticks of 0.02 s where one was (D30), each a
    // physics step. The burn is the same burn.
    c.set_paused(false).unwrap();
    c.set_warp(4.0).unwrap();
    let ticks = c.tick;
    c.run_for(8.0).unwrap();
    assert_eq!(c.tick - ticks, 400, "a tick is a step of 0.02 s at physics warp");
    assert_eq!(c.warp_rate, 4.0);
    ui.sync().unwrap();
    let clock = ui.clock.unwrap();
    assert_eq!((clock.rate, clock.ut), (4.0, c.ut), "{clock:?}");
    assert!(close(ui.amount(v, "RP-1", c.ut), expect(c.ut), 1e-6));
}

/// The keys, titles and children of a tree of groups, in order.
fn tree(groups: &[tp::PartGroup]) -> Vec<(String, String, Vec<(String, String, usize)>)> {
    groups
        .iter()
        .map(|g| (g.key.clone(), g.title.clone(), g.children.iter().map(|c| (c.key.clone(), c.title.clone(), c.children.len())).collect()))
        .collect()
}

/// The keys of the nodes with no children: what a part may belong to.
fn leaves(groups: &[tp::PartGroup], out: &mut Vec<String>) {
    for g in groups {
        if g.children.is_empty() {
            out.push(g.key.clone());
        } else {
            leaves(&g.children, out);
        }
    }
}

#[test]
fn catalog_serves_the_tree_in_order_and_each_parts_leaf() {
    let server = TestServer::start(&[]);
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Catalog, 0).unwrap();
    let catalog = ui.catalog.clone().expect("the catalogue");
    // The fixture's groups.toml, in the order it declares, every key the
    // full path from its category down.
    let s = |a: &str, b: &str| (a.to_string(), b.to_string(), 0);
    let c = |key: &str, title: &str, children: Vec<(String, String, usize)>| (key.to_string(), title.to_string(), children);
    assert_eq!(
        tree(&catalog.groups),
        vec![
            c("avionics", "Avionics", vec![s("avionics.probe-cores", "Probe cores")]),
            c("propulsion", "Propulsion", vec![s("propulsion.booster", "Booster"), s("propulsion.vacuum", "Vacuum"), s("propulsion.solid", "Solid")]),
            c("tanks", "Tanks", vec![s("tanks.1-25m", "1.25 m"), s("tanks.2-5m", "2.5 m"), s("tanks.monopropellant", "Monopropellant")]),
            c("power", "Power", vec![s("power.generation", "Generation"), s("power.thermal", "Thermal")]),
            c("structural", "Structural", vec![s("structural.coupling", "Coupling")]),
            c("payload", "Payload", vec![s("payload.payload", "Payload")]),
            c("aero", "Aerodynamics", vec![s("aero.nose-cones", "Nose cones"), s("aero.fins", "Fins"), s("aero.parachutes", "Parachutes")]),
        ]
    );
    let mut leaf = Vec::new();
    leaves(&catalog.groups, &mut leaf);
    assert!(!catalog.parts.is_empty());
    for part in &catalog.parts {
        assert!(leaf.contains(&part.group), "{} is in {:?}, which is not a leaf of the tree", part.name, part.group);
    }
}

// ---- VESSEL_STRESS ----------------------------------------------------------------------

mod stress {
    //! The core in-process, so that the test sees what each joint carries
    //! (the step's raw loads and the smoothed gauges) beside what the UI's
    //! topic and KSP's PartUpdates say of it, on a clock whose real time it
    //! chooses.

    use std::collections::{BTreeMap, BTreeSet};

    use nova_physics::{Q, V3};
    use nova_proto::control as cp;
    use nova_proto::realtime as rp;
    use nova_proto::topics as tp;
    use nova_server::catalog::{Catalog, CraftDef, CraftPart, Placement};
    use nova_server::core::{Config, Core, Input, Output};
    use tp::server_event::Kind as Ev;
    use tp::topic_data::Payload;

    const KSP: u64 = 1;
    const UI: u64 = 2;
    const SUB: u32 = 7;
    /// Real seconds a tick takes at 1x.
    const DT: f64 = 0.02;
    /// §6.4: a player-driven quantity is sent at most 20 times a second.
    const MIN_INTERVAL_S: f64 = 1.0 / 20.0;
    /// Design §5.6: a joint is shown from a tenth of its strength.
    const SHOWN: f32 = 0.1;

    /// A probe core with a reaction wheel on a full tank and an engine (the
    /// first stage), at rest poses along the craft's axis.
    fn catalog() -> Catalog {
        use nova_proto::save as pb;
        let parts: [(&str, Option<usize>, Option<usize>, f32); 3] =
            [("wheelCore", None, None, 0.0), ("boosterTank", Some(0), None, -1.7), ("boosterEngine", Some(1), Some(0), -3.8)];
        let craft = CraftDef {
            name: "burner".into(),
            title: "burner".into(),
            root_height: 0.0,
            parts: parts
                .iter()
                .map(|&(part, parent, stage, y)| CraftPart {
                    part: part.into(),
                    parent,
                    stage,
                    feeds: vec![],
                    placement: Placement { org_pos: Some(pb::Vec3 { x: 0.0, y, z: 0.0 }), org_rot: Some(pb::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }), attachment: None },
                    tanks: None,
                    antenna_relay: false, legs_extended: false,
                    shape: Default::default(),
                    seat_titles: Vec::new(),
                    source: (0, 0),
                })
                .collect(),
        };
        let mut catalog = Catalog::builtin().clone();
        catalog.insert_craft_for_test(craft);
        catalog
    }

    /// A joint as the UI or KSP holds it: (force, torque).
    type Held = BTreeMap<u32, (f32, f32)>;

    struct Rig {
        core: Core,
        now: f64,
        next_command: u32,
        vessel: u32,
        /// The gauges KSP holds, from every PartUpdates (design §5.6).
        ksp: Held,
        /// The VESSEL_STRESS frames, with the real time each was sent at.
        frames: Vec<(f64, Held)>,
    }

    impl Rig {
        fn new() -> Rig {
            let dir = std::env::temp_dir().join(format!("nova-topics-stress-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let config = Config {
                data_dir: dir,
                dev: true,
                dev_commands: true,
                token: String::new(),
                build: "b".into(),
                instance: "stress".into(),
                topics_url: String::new(),
                log_path: String::new(),
                journal: false,
                nova_terrain: false,
                rules: Default::default(),
            };
            let mut rig = Rig { core: Core::with_catalog(config, catalog()), now: 0.0, next_command: 1, vessel: 0, ksp: Held::new(), frames: Vec::new() };
            rig.feed(Input::ControlOpened(KSP));
            rig.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() })) }));
            rig.feed(Input::TopicOpened(UI));
            rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() }));
            rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
            rig.command(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::geometry_report()));
            let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
            rig.vessel = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "burner".into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }));
            rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
            rig.tick();
            rig.tick();
            assert!(rig.core.physics().holds(rig.vessel), "held by the server's physics");
            let out = rig.topic(tp::client_message::Kind::Subscribe(tp::Subscribe {
                sub: SUB,
                topic: Some(tp::TopicRef { kind: tp::TopicKind::VesselStress as i32, id: rig.vessel }),
            }));
            assert!(stress_frames(&out).next().is_some(), "a subscription is answered at once");
            rig
        }

        fn feed(&mut self, input: Input) -> Output {
            self.now += 0.0001;
            let out = self.core.handle(self.now, input);
            for (_, m) in &out.control {
                if let Some(cp::server_to_client::Kind::PartUpdates(u)) = &m.kind {
                    for p in u.vessels.iter().flat_map(|v| &v.parts) {
                        match p.gauge {
                            Some(g) => self.ksp.insert(p.part, (g.force, g.torque)),
                            None => self.ksp.remove(&p.part),
                        };
                    }
                }
            }
            let frames: Vec<Held> = stress_frames(&out).collect();
            for frame in frames {
                self.check_frame(&frame);
                self.frames.push((self.now, frame));
            }
            out
        }

        /// A frame of VESSEL_STRESS, as it is sent.
        fn check_frame(&self, frame: &Held) {
            let parts: BTreeSet<u32> = self.core.world().vessels[&self.vessel].part_ids().into_iter().collect();
            let gauges = self.core.joint_gauges();
            for (part, &(force, torque)) in frame {
                assert!(force.max(torque) >= SHOWN, "only joints from a tenth of their strength: {part} {force} {torque}");
            }
            // Every joint from a tenth, by the gauges as they are now.
            let loaded: BTreeSet<u32> = gauges.iter().filter(|(p, g)| parts.contains(p) && g.0.max(g.1) >= SHOWN).map(|(p, _)| *p).collect();
            assert_eq!(frame.keys().copied().collect::<BTreeSet<_>>(), loaded, "every joint from a tenth, and no other");
            // The same shares as KSP's bars, to the bit.
            let ksp: Held = self.ksp.iter().filter(|(p, _)| parts.contains(p)).map(|(p, g)| (*p, *g)).collect();
            assert_eq!(frame, &ksp, "the shares the gauges carry");
        }

        fn topic(&mut self, kind: tp::client_message::Kind) -> Output {
            self.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(kind) }))
        }

        fn command(&mut self, op: cp::command::Op) -> u32 {
            let id = self.next_command;
            self.next_command += 1;
            let out = self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) })) }));
            let r = out
                .control
                .iter()
                .find_map(|(_, m)| match &m.kind {
                    Some(cp::server_to_client::Kind::Result(r)) => Some(r.clone()),
                    _ => None,
                })
                .expect("a result");
            assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
            r.vessel
        }

        /// One tick, a tick's real time after the last.
        fn tick(&mut self) {
            self.now += DT;
            self.feed(Input::Tick);
        }

        fn ticks(&mut self, n: usize) {
            for _ in 0..n {
                self.tick();
            }
        }

        fn throttle(&mut self, throttle: f32) {
            let sample = rp::ControlSample { tick: self.core.tick() + 1, throttle, vessel: self.vessel, ..Default::default() };
            let packet = rp::ClientPacket { client_time: 0.0, session_key: self.core.session_key().unwrap(), epoch: self.core.epoch(), samples: vec![sample] };
            self.feed(Input::Realtime(packet));
        }

        /// What the UI holds of the topic now: its last frame.
        fn shown(&self) -> &Held {
            &self.frames.last().expect("a frame").1
        }

        /// The joint above `part`'s load in the last step, raw.
        fn load(&self, part: u32) -> nova_physics::JointLoad {
            self.core.physics().joint_loads(self.vessel).into_iter().find(|(p, _)| *p == part).expect("a joint").1
        }
    }

    fn stress_frames(out: &Output) -> impl Iterator<Item = Held> + '_ {
        out.topics.iter().flat_map(|(_, m)| &m.events).filter_map(|e| match &e.kind {
            Some(Ev::Data(d)) if d.sub == SUB => match &d.payload {
                Some(Payload::Stress(s)) => {
                    assert!(!d.delta, "never a delta");
                    Some(s.joints.iter().map(|j| (j.part, (j.force, j.torque))).collect())
                }
                other => panic!("VESSEL_STRESS carries VesselStress: {other:?}"),
            },
            _ => None,
        })
    }

    /// Design §5.6, specs/topic-protocol.md §5.15 (VES-2): VESSEL_STRESS
    /// lists every joint at a tenth of its strength or more and no other
    /// (each frame is checked as it is sent, in `Rig::check_frame`), with
    /// the very shares KSP's bars are sent; compression is not counted; it
    /// is sent at most 20 times a second, and a change held back by that is
    /// sent all the same.
    #[test]
    fn stress_topic_only_loaded_joints() {
        let mut rig = Rig::new();
        let v = rig.vessel;
        let parts = rig.core.world().vessels[&v].part_ids();
        let (tank, engine) = (parts[1], parts[2]);
        assert!(rig.shown().is_empty(), "a vessel coasting carries nothing: {:?}", rig.shown());

        // Tension: tumbling end over end, the ends pull on the joints.
        // The engine's joint weakened until it reads about half.
        let k = rig.core.world().vessels[&v].kinematics;
        let q = Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]);
        let across = q * V3::X;
        rig.core.set_motion_for_test(v, nova_server::world::Kinematics { angular_velocity: [across.x * 0.5, across.y * 0.5, across.z * 0.5], ..k });
        rig.ticks(30);
        let light = rig.core.joint_gauges()[&engine];
        assert!(light.0.max(light.1) < SHOWN, "a light load to start from: {light:?}");
        let weaken = light.0.max(light.1) as f64 / 0.5;
        rig.command(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: engine, factor: weaken }));
        let start = rig.frames.len();
        rig.ticks(150);
        let held = rig.core.joint_gauges()[&engine];
        assert!(held.0 > 0.4, "the joint is loaded in tension: {held:?}");
        assert!(rig.frames[start..].iter().any(|(_, f)| f.contains_key(&engine)), "the loaded joint was sent");
        // Steady: the last frame is what is so now, and nothing more is sent.
        assert_eq!(rig.shown().get(&engine), rig.ksp.get(&engine));
        let sent = rig.frames.len();
        rig.ticks(50);
        assert_eq!(rig.frames.len(), sent, "a steady load sends nothing");
        // The joint's strength, from what it carries and its gauge: the
        // force share is the larger of tension and shear over it.
        let l = rig.load(engine);
        let strength = l.axial_n.max(0.0).max(l.shear_n) / held.0 as f64 / weaken;

        // Stopped, the load goes: the joint leaves the topic.
        let k = rig.core.world().vessels[&v].kinematics;
        rig.core.set_motion_for_test(v, nova_server::world::Kinematics { angular_velocity: [0.0; 3], ..k });
        rig.ticks(50);
        assert!(rig.shown().is_empty(), "nothing carries a tenth: {:?}", rig.shown());

        // Compression: the engine pushes on the tank. Weakened until the
        // load it carries is its whole strength, it is still not shown.
        rig.command(cp::command::Op::Stage(cp::Stage {}));
        rig.throttle(1.0);
        rig.ticks(25);
        let l = rig.load(engine);
        assert!(l.axial_n < 0.0, "the engine's joint is in compression: {l:?}");
        let pushing = -l.axial_n;
        rig.command(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: engine, factor: pushing / strength }));
        let start = rig.frames.len();
        rig.ticks(50);
        let l = rig.load(engine);
        assert!(-l.axial_n > 0.5 * pushing, "counted, the compression would read over half its strength: {l:?}");
        let g = rig.core.joint_gauges()[&engine];
        assert!(g.0.max(g.1) < SHOWN, "compression is not counted: {g:?}");
        assert!(rig.frames[start..].iter().all(|(_, f)| !f.contains_key(&engine) && !f.contains_key(&tank)), "no joint in compression is shown");
        assert_eq!(rig.core.world().vessels[&v].part_ids().len(), 3, "nor does it break");

        eprintln!(
            "stress: {} frames, engine's joint {:.0} N strong; closest {:.3} s apart",
            rig.frames.len(),
            strength,
            rig.frames.windows(2).map(|p| p[1].0 - p[0].0).fold(f64::MAX, f64::min)
        );
        // The rate: never two frames closer than a twentieth of a second.
        for pair in rig.frames.windows(2) {
            assert!(pair[1].0 - pair[0].0 >= MIN_INTERVAL_S - 1e-9, "frames {} s apart", pair[1].0 - pair[0].0);
        }
    }
}

#[test]
fn therm_8_the_player_switches_an_evaporator_and_a_quickload_brings_the_switch_back() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let v = c.place_in_orbit("hot-sat", "Kettle", orbit, true).unwrap();
    assert_eq!(c.request_scene(cp::Scene::Flight).unwrap().status, cp::Status::Ok as i32);
    c.run_for(0.5).unwrap();
    let (evaporator, core, tank) = (part_named(&c, v, "evaporator"), part_named(&c, v, "probeCore"), part_named(&c, v, "serviceTank"));
    let mut ui = server.probe();
    ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    // Its RTGs' heat has nowhere else to go, so while it is on it spends
    // ammonia, and off it spends none.
    let spending = |ui: &nova_scripted_client::topics::TopicProbe| ui.tank(v, tank, 0).unwrap().amount.unwrap().rate < 0.0;
    let set = |parts: Vec<u32>, on: bool| tp::command::Op::SetEvaporator(tp::SetEvaporator { parts, on });
    assert!(!spending(&ui), "launched off");

    // A part that is not one, or is not there, refuses all of it.
    for other in [core, 999_999] {
        let (r, _) = ui.command(set(vec![evaporator, other], true)).unwrap();
        assert_eq!(r.status, tp::CommandStatus::UnknownTarget as i32, "{}", r.message);
        assert!(!r.message.is_empty() && !spending(&ui));
    }
    // On, and on again.
    for _ in 0..2 {
        let (r, _) = ui.command(set(vec![evaporator], true)).unwrap();
        assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
        assert!(spending(&ui));
    }

    let (r, _) = ui.command(tp::command::Op::Quicksave(tp::Quicksave {})).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let (r, _) = ui.command(set(vec![evaporator], false)).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Ok as i32);
    assert!(!spending(&ui));
    let (r, _) = ui.command(tp::command::Op::Quickload(tp::Quickload {})).unwrap();
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    assert!(spending(&ui), "on again, as saved");
}
