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
#[ignore = "Task 11"]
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
#[ignore = "Task 11: the scripted client's flight is its own physics; the server's now moves the vessel (D30)"]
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
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    // What does arrive is the fleet list, which is subscribed: the vessel
    // has left the pad and its orbit is changing under thrust, and that is
    // shown at most once a second of real time (it lifts off; one look).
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
#[ignore = "Task 11: a save no longer waits for KSP (architecture §8); rewrite with the real-time client"]
fn a_ui_quicksave_waits_for_ksps_snapshot_and_a_ui_quickload_reaches_ksp() {
    let (server, mut c, v) = on_the_pad();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(3.0).unwrap();

    // Quicksave from the UI: the save needs KSP's kinematic snapshot, so the
    // result comes only after KSP's next frame.
    let id = ui.send_command(tp::command::Op::Quicksave(tp::Quicksave {})).unwrap();
    ui.sync().unwrap();
    assert!(!server.quicksave_path().exists(), "not saved before the snapshot");
    // KSP reads the SnapshotRequest while waiting for a frame's output, and
    // answers it with the frame after.
    c.step().unwrap();
    c.step().unwrap();
    let (result, _) = ui.wait_result(id).unwrap();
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
    assert!(clock.paused && clock.ut == save_ut, "UT is held at the save until KSP is on the new timeline: {clock:?}");
    assert!(close(ui.amount(v, "RP-1", save_ut), saved_rp1, 1e-9));

    // KSP learns of it at its next frame: it reconciles, and carries on from
    // the save. Nothing it sent is applied to the wrong timeline.
    c.step().unwrap();
    assert_eq!((c.epoch, c.ut), (epoch + 1, save_ut));
    assert_eq!(c.stale_frames, 1, "the frame that crossed the load was answered stale and ignored");
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    assert!(!ui.clock.unwrap().paused);
    let flows = nova_server::catalog::part_def("boosterEngine").unwrap().engine.as_ref().unwrap().max_volume_flows();
    assert!(close(ui.amount(v, "RP-1", c.ut), saved_rp1 - flows[0].1 * (c.ut - save_ut), 1e-6));

    // Revert from the UI.
    let (result, _) = ui.command(tp::command::Op::RevertToLaunch(tp::RevertToLaunch {})).unwrap();
    assert_eq!(result.status, tp::CommandStatus::Ok as i32);
    assert_eq!(ui.amount(v, "RP-1", 0.0), 1350.0);
    c.step().unwrap();
    assert_eq!((c.epoch, c.ut), (epoch + 2, 0.0));
    assert!(c.vessels[&v].landed());
}

#[test]
#[ignore = "Task 11"]
fn with_no_ksp_connected_a_save_is_immediate_and_a_load_works() {
    let (server, mut c, v) = on_the_pad();
    c.run_for(1.0).unwrap();
    let ut = c.ut;
    drop(c);
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    for _ in 0..200 {
        ui.sync().unwrap();
        if ui.clock.unwrap().paused {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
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
#[ignore = "Task 11"]
fn ping_reports_the_servers_monotonic_clock_and_the_clock_topic_tracks_ksp() {
    let (server, mut c, _v) = on_the_pad();
    let mut ui = server.probe();
    let t0 = ui.welcome.server_time;
    let t1 = ui.sync().unwrap();
    let t2 = ui.sync().unwrap();
    assert!(t0 > 0.0 && t0 <= t1 && t1 <= t2 && t2 - t0 < 5.0, "{t0} {t1} {t2}");

    ui.subscribe(TopicKind::Clock, 0).unwrap();
    // The scripted client runs far faster than real time while reporting
    // rate 1, so the server has to keep correcting; each correction restates
    // UT at a server time, and the formula gives KSP's UT back.
    c.run_for(2.0).unwrap();
    let now = ui.sync().unwrap();
    let clock = ui.clock.unwrap();
    assert!(!clock.paused);
    assert!(clock.server_time <= now);
    assert!(clock.ut <= c.ut && clock.ut > c.ut - 3.0 * DT, "{clock:?} vs {}", c.ut);
    assert!(clock.rate > 0.0);

    assert_eq!(ui.states[&(TopicKind::Clock, 0)], TopicState::Live);
    let _ = server;
}

#[test]
#[ignore = "Task 11"]
fn pause_and_physics_warp_reach_the_ui_through_the_clock_and_the_flight_stays_exact() {
    let (server, mut c, v) = on_the_pad();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    assert!(!ui.clock.unwrap().paused);
    let flows = nova_server::catalog::part_def("boosterEngine").unwrap().engine.as_ref().unwrap().max_volume_flows();
    let ignition = ui.tank(v, part_named(&c, v, "boosterTank"), 0).unwrap().amount.unwrap().ut;
    let expect = |ut: f64| 1350.0 - flows[0].1 * (ut - ignition);

    // Paused: frames keep coming, UT holds, and the UI is told once.
    c.paused = true;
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

    // Warp 4: four physics steps a frame. The burn is the same burn.
    c.paused = false;
    c.warp = 4;
    c.warp_rate = 4.0;
    let frames = c.frames;
    c.run_for(8.0).unwrap();
    assert_eq!(c.frames - frames, 100);
    ui.sync().unwrap();
    let clock = ui.clock.unwrap();
    assert!(!clock.paused && clock.rate > 0.0);
    assert!(clock.ut <= c.ut && clock.ut > c.ut - 3.0 * 4.0 * DT, "{clock:?} vs {}", c.ut);
    assert!(close(ui.amount(v, "RP-1", c.ut), expect(c.ut), 1e-6));
    assert!(c.event_failures.is_empty());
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
