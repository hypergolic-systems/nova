//! A whole scripted flight against a real `nova-server` process, with the
//! scripted client standing in for KSP on the control channel and a topic
//! probe standing in for the UI (specs/architecture.md §11):
//!
//!   launch, burn until a tank empties, stage, burn the upper stage,
//!   quicksave, fly on, quickload, change the structure, quickload again,
//!   revert to launch, and fly again.
//!
//! The assertions are invariants: mass and parts are conserved, both
//! channels describe the same world, tank levels equal the integrated
//! consumption, ids are stable across a load, and a load reuses what it can.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{close, TestServer};
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_scripted_client::client::DT;
use nova_scripted_client::topics::{sample, TopicState};
use nova_scripted_client::{ScriptedClient, TopicProbe};
use nova_server::catalog;
use tp::TopicKind;

fn part_named(c: &ScriptedClient, vessel: u32, name: &str) -> u32 {
    c.vessels[&vessel].parts.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no {name}")).id
}

fn all_parts(c: &ScriptedClient) -> BTreeSet<u32> {
    c.vessels.values().flat_map(|v| v.parts.iter().map(|p| p.id)).collect()
}

/// Mass of every materialised vessel, from the control channel's ramps.
fn total_mass(c: &ScriptedClient) -> f64 {
    c.vessels.values().map(|v| c.mass(v).expect("mass known")).sum()
}

/// Propellant mass in a vessel at `ut`, from the topic channel's ramps.
fn propellant_mass(ui: &TopicProbe, vessel: u32, ut: f64) -> f64 {
    ui.tanks
        .get(&vessel)
        .into_iter()
        .flat_map(|parts| parts.values())
        .flat_map(|p| &p.tanks)
        .map(|s| sample(s.amount.as_ref().unwrap(), ut) * catalog::resource(&s.resource).unwrap().density)
        .sum()
}

/// Mass flow of an engine part at full throttle, kg/s.
fn mass_flow(name: &str) -> f64 {
    catalog::part_def(name).unwrap().engine.as_ref().unwrap().max_mass_flow()
}

/// Propellant burned according to the impulse the physics applied.
fn burned_by_impulse(c: &ScriptedClient) -> f64 {
    let mut kg = 0.0;
    for v in c.vessels.values() {
        for p in &v.parts {
            if let (Some(impulse), Some(engine)) =
                (c.impulse.get(&p.id), catalog::part_def(&p.name).and_then(|d| d.engine.as_ref()))
            {
                kg += impulse / (engine.isp * catalog::G0);
            }
        }
    }
    kg
}

/// The two channels describe one world: for every vessel the UI watches, the
/// mass the KSP client is told equals dry mass plus the tank contents the UI
/// is told, at the same UT.
fn assert_channels_agree(c: &ScriptedClient, ui: &mut TopicProbe) {
    ui.sync().unwrap();
    for v in c.vessels.values() {
        if !ui.tanks.contains_key(&v.id) {
            continue;
        }
        let dry: f64 = v.parts.iter().map(|p| catalog::part_def(&p.name).unwrap().dry_mass).sum();
        let from_ui = dry + propellant_mass(ui, v.id, c.ut);
        let from_control = c.mass(v).unwrap();
        assert!(close(from_ui, from_control, 1e-6), "vessel {} at UT {}: UI {from_ui} kg, control {from_control} kg", v.id, c.ut);
    }
    // The clock the UI holds is the UT KSP last reported, within the drift
    // the server tolerates before it sends a correction (and one frame).
    let clock = ui.clock.expect("clock");
    assert_eq!(clock.epoch, c.epoch);
    assert!(clock.ut <= c.ut + 1e-9 && clock.ut >= c.ut - 3.0 * DT, "clock {} vs UT {}", clock.ut, c.ut);
}

/// Number of messages since `from` that carried tank data for `vessel`'s
/// subscription `sub`.
fn tank_messages(ui: &TopicProbe, from: usize, sub: u32) -> usize {
    ui.messages[from..]
        .iter()
        .filter(|m| m.events.iter().any(|e| matches!(&e.kind, Some(tp::server_event::Kind::Data(d)) if d.sub == sub)))
        .count()
}

#[test]
fn scripted_flight_launch_burn_stage_quicksave_quickload_revert() {
    let started = std::time::Instant::now();
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Clock, 0).unwrap();
    ui.subscribe(TopicKind::Session, 0).unwrap();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();

    // ---- Launch ------------------------------------------------------------
    c.new_game().unwrap();
    assert_eq!(c.scene, cp::Scene::SpaceCenter);
    let epoch0 = c.epoch;
    let v = c.launch("two-stage").unwrap();
    assert_eq!(c.scene, cp::Scene::Flight);
    assert_eq!(c.active_vessel, v);
    assert_eq!(c.stats.materialised, 1);
    let launch_parts = all_parts(&c);
    assert_eq!(launch_parts.len(), 8);
    assert!(!launch_parts.contains(&0), "ids are never zero");
    let launch_hash = c.vessels[&v].structure_hash.clone();
    let launch_ut = c.ut;

    ui.sync().unwrap();
    assert_eq!(ui.session.unwrap().active_vessel, v);
    assert_eq!(ui.session.unwrap().scene, tp::Scene::Flight as i32);
    assert_eq!(ui.vessels.keys().copied().collect::<Vec<_>>(), vec![v]);
    let tanks_sub = ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    ui.subscribe(TopicKind::VesselStructure, v).unwrap();
    // The vessel staging will create does not exist yet: a valid
    // subscription, answered absent.
    let debris = v + 1;
    ui.subscribe(TopicKind::VesselTanks, debris).unwrap();
    assert!(matches!(ui.states[&(TopicKind::VesselTanks, debris)], TopicState::Absent { .. }));
    // Both channels use the same ids, and they are KSP-sized.
    let ui_parts: BTreeSet<u32> = ui.structures[&v].parts.iter().map(|p| p.id).collect();
    assert_eq!(ui_parts, launch_parts);

    // On the pad: carried round with the ground, nothing burning.
    c.run_for(1.0).unwrap();
    let pad = c.active().unwrap().clone();
    assert!(pad.landed());
    assert!(close(c.altitude(&pad), 75.0, 1e-6));
    assert_eq!(c.thrust(&pad), 0.0);
    let mass0 = total_mass(&c);
    let propellant0 = propellant_mass(&ui, v, c.ut);
    let pad_ut = c.ut;
    // Liquid hydrogen boils off throughout, at a rate the burn does not change.
    let boil_off = |ut: f64| 2000.0 * 5.0e-8 * 0.07 * (ut - pad_ut);
    assert_channels_agree(&c, &mut ui);

    // ---- First stage: burn until the tank empties --------------------------
    let booster_engine = part_named(&c, v, "boosterEngine");
    let booster_tank = part_named(&c, v, "boosterTank");
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(2.0 * DT).unwrap();
    assert_eq!(c.outputs[&booster_engine].thrust, 200_000.0);
    assert_eq!(c.outputs[&booster_engine].thrust_fraction, 1.0);

    // The UI was told once: a level, a rate and the UT they apply from.
    ui.sync().unwrap();
    let rp1 = ui.tank(v, booster_tank, 0).unwrap().clone();
    assert_eq!(rp1.resource, "RP-1");
    let ramp = rp1.amount.unwrap();
    let ignition_ut = ramp.ut;
    let flows = catalog::part_def("boosterEngine").unwrap().engine.as_ref().unwrap().max_volume_flows();
    let rp1_flow = flows.iter().find(|(n, _)| *n == "RP-1").unwrap().1;
    assert!(close(ramp.rate, -rp1_flow, 1e-9), "the rate is the engine's volume flow");
    assert_eq!((ramp.value, ramp.min, ramp.max), (1350.0, Some(0.0), Some(1350.0)));
    let burn_out_ut = ignition_ut + 1350.0 / rp1_flow;

    c.run_for(1.0).unwrap();
    assert!(!c.active().unwrap().landed(), "lifted off");
    assert!(c.event_failures.is_empty(), "{:?}", c.event_failures);

    // Mid-burn, at instants that are not events: levels are the integral of
    // consumption, by three independent routes.
    let outputs_before = c.part_outputs_received;
    let messages_before = ui.messages.len();
    for _ in 0..5 {
        c.run_for(3.7).unwrap();
        assert_channels_agree(&c, &mut ui);
        // (1) the analytic line from ignition;
        let level = ui.amount(v, "RP-1", c.ut);
        assert!(close(level, 1350.0 - rp1_flow * (c.ut - ignition_ut), 1e-6));
        // (2) the impulse the physics actually applied: thrust / (Isp g0);
        let consumed = propellant0 - propellant_mass(&ui, v, c.ut);
        let boiled = boil_off(c.ut);
        assert!(close(consumed - boiled, burned_by_impulse(&c), 1e-6), "{consumed} - {boiled} vs {}", burned_by_impulse(&c));
        // (3) the vessel's mass on the control channel.
        assert!(close(mass0 - total_mass(&c), consumed, 1e-6));
    }
    // Event-driven on both channels: a steady burn sends nothing.
    assert_eq!(c.part_outputs_received, outputs_before, "no PartOutput during a steady burn");
    assert_eq!(tank_messages(&ui, messages_before, tanks_sub), 0, "no tank frames during a steady burn");

    c.run_until(60.0, |c| c.outputs[&booster_engine].thrust == 0.0).unwrap();
    let flameout_frame_ut = c.ut;

    // Burn-out is an exact event: exactly empty, at the UT the tank ran dry,
    // which is between two frames.
    ui.sync().unwrap();
    for tank in &ui.tanks[&v][&booster_tank].tanks {
        let r = tank.amount.unwrap();
        assert_eq!((r.value, r.rate), (0.0, 0.0), "{} is exactly empty", tank.resource);
        assert!(close(r.ut, burn_out_ut, 1e-9), "{}: event at {}, expected {burn_out_ut}", tank.resource, r.ut);
    }
    assert!(burn_out_ut < flameout_frame_ut && burn_out_ut > flameout_frame_ut - DT - 1e-9);
    assert!(((burn_out_ut - ignition_ut) / DT).fract().min(1.0 - ((burn_out_ut - ignition_ut) / DT).fract()) > 1e-6);
    assert_eq!(tank_messages(&ui, messages_before, tanks_sub), 1, "one frame for the whole burn-out");

    // The one-frame lag, exactly: the physics applied thrust to the end of
    // the frame in which the tank ran dry. It neither created nor destroyed
    // propellant on the server.
    let consumed = propellant0 - propellant_mass(&ui, v, c.ut);
    let boiled = boil_off(c.ut);
    let excess = burned_by_impulse(&c) - (consumed - boiled);
    assert!(close(excess, mass_flow("boosterEngine") * (flameout_frame_ut - burn_out_ut), 1e-6), "excess {excess}");
    assert!(close(consumed - boiled, 1350.0 * 0.8 + 1650.0 * 1.2, 1e-6), "the whole booster load was burned");

    // ---- Staging: a VesselSplit --------------------------------------------
    let before_split_mass = total_mass(&c);
    c.run_for(1.0).unwrap();
    c.stage().unwrap(); // the decoupler
    c.run_for(3.0 * DT).unwrap();
    assert!(c.event_failures.is_empty(), "{:?}", c.event_failures);
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v, debris], "the root side keeps its id");
    assert_eq!(all_parts(&c), launch_parts, "no part appeared or vanished");
    assert_eq!(c.vessels[&v].parts.len(), 5);
    assert_eq!(c.vessels[&debris].parts.len(), 3);
    assert_ne!(c.vessels[&v].structure_hash, launch_hash);
    assert!(close(total_mass(&c), before_split_mass - 2000.0 * 5.0e-8 * 0.07 * (1.0 + 3.0 * DT), 1e-6), "mass is conserved by a split");

    ui.sync().unwrap();
    assert_eq!(ui.vessels.keys().copied().collect::<Vec<_>>(), vec![v, debris]);
    assert_eq!(ui.structures[&v].revision, 2);
    assert_eq!(ui.structures[&v].parts.len(), 5);
    assert!(!ui.tanks[&v].contains_key(&booster_tank), "the departed tank left the active vessel's topic");
    // The subscription that was absent is now live, with no retry.
    assert_eq!(ui.states[&(TopicKind::VesselTanks, debris)], TopicState::Live);
    assert_eq!(ui.tanks[&debris].keys().copied().collect::<Vec<_>>(), vec![booster_tank]);
    assert_channels_agree(&c, &mut ui);

    // ---- Upper stage -------------------------------------------------------
    let upper_engine = part_named(&c, v, "vacEngine");
    c.stage().unwrap();
    c.run_for(10.0).unwrap();
    assert_eq!(c.outputs[&upper_engine].thrust, 30_000.0);
    c.throttle = 0.5;
    c.run_for(5.0).unwrap();
    assert_eq!(c.outputs[&upper_engine].thrust, 15_000.0);
    assert_channels_agree(&c, &mut ui);

    // ---- Quicksave ---------------------------------------------------------
    assert!(!server.quicksave_path().exists());
    c.quicksave().unwrap();
    let save_ut = c.ut;
    ui.sync().unwrap();
    let saved_kinematics: BTreeMap<u32, _> = c.vessels.iter().map(|(id, v)| (*id, (v.position, v.velocity))).collect();
    let saved_hashes: BTreeMap<u32, _> = c.vessels.iter().map(|(id, v)| (*id, v.structure_hash.clone())).collect();
    let saved_lh2 = ui.amount(v, "Liquid Hydrogen", save_ut);
    let saved_lox = ui.amount(v, "Liquid Oxygen", save_ut);
    let saved_mass = total_mass(&c);
    // The file is on disk, complete, and is this world at this UT.
    let on_disk = nova_server::save::read(&server.quicksave_path()).unwrap();
    assert_eq!(on_disk.ut, save_ut);
    assert_eq!(on_disk.vessels.keys().copied().collect::<Vec<_>>(), vec![v, debris]);
    assert_eq!(on_disk.vessels[&v].kinematics.position, c.vessels[&v].position, "the snapshot is KSP's state, to the bit");
    assert_eq!(on_disk.vessels[&v].throttle, 0.5);

    // ---- Fly on, then quickload --------------------------------------------
    c.throttle = 1.0;
    c.run_for(4.0).unwrap();
    assert!(ui_sync_amount(&mut ui, v, "Liquid Hydrogen", c.ut) < saved_lh2 - 10.0);
    let stats = c.stats;
    let epoch1 = c.epoch;
    assert_eq!(epoch1, epoch0, "one timeline so far");
    let messages_before = ui.messages.len();

    c.quickload().unwrap();
    assert_eq!(c.epoch, epoch1 + 1, "a load is a new timeline");
    assert_eq!(c.ut, save_ut, "UT comes from the save");
    // Reconcile reused both part trees: same ids, same structure.
    assert_eq!(c.stats.kept, stats.kept + 2);
    assert_eq!((c.stats.rebuilt, c.stats.materialised, c.stats.torn_down), (stats.rebuilt, stats.materialised, stats.torn_down));
    for (id, vessel) in &c.vessels {
        assert_eq!((vessel.position, vessel.velocity), saved_kinematics[id], "vessel {id} is where it was saved");
        assert_eq!(vessel.structure_hash, saved_hashes[id]);
    }
    assert_eq!(c.throttle, 0.5, "control state is restored");
    c.step().unwrap(); // KSP's first frame after the load reports, it does not integrate
    assert_eq!(c.ut, save_ut);
    assert_eq!(c.stale_frames, 0);
    assert_eq!(c.outputs[&upper_engine].thrust, 15_000.0);
    assert!(close(total_mass(&c), saved_mass, 1e-9));

    // The UI went from the old timeline to the new one in a single message:
    // the Clock with the new epoch first, then every subscription.
    ui.sync().unwrap();
    assert_eq!(ui.clock.unwrap().epoch, c.epoch);
    let reset = ui.messages[messages_before..]
        .iter()
        .find(|m| {
            m.events.iter().any(|e| {
                matches!(&e.kind, Some(tp::server_event::Kind::Data(d))
                    if matches!(&d.payload, Some(tp::topic_data::Payload::Clock(k)) if k.epoch == c.epoch))
            })
        })
        .expect("a message with the new epoch");
    assert!(
        matches!(&reset.events[0].kind, Some(tp::server_event::Kind::Data(d)) if matches!(d.payload, Some(tp::topic_data::Payload::Clock(_)))),
        "the Clock frame comes first"
    );
    let answered: BTreeSet<u32> = reset
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            Some(tp::server_event::Kind::Data(d)) if !d.delta => Some(d.sub),
            Some(tp::server_event::Kind::Absent(a)) => Some(a.sub),
            _ => None,
        })
        .collect();
    assert_eq!(answered.len(), 6, "all six subscriptions were re-answered in that message: {answered:?}");
    assert!(ui.states.values().all(|s| *s == TopicState::Live));
    assert!(close(ui.amount(v, "Liquid Hydrogen", save_ut), saved_lh2, 1e-9));
    assert!(close(ui.amount(v, "Liquid Oxygen", save_ut), saved_lox, 1e-9));
    assert_eq!(ui.vessels.keys().copied().collect::<Vec<_>>(), vec![v, debris], "ids are stable across a load");
    assert_eq!(ui.structures[&v].parts.iter().map(|p| p.id).collect::<BTreeSet<_>>(), c.vessels[&v].parts.iter().map(|p| p.id).collect());

    // The restored world runs: half throttle from the saved level.
    c.run_for(2.0).unwrap();
    assert_channels_agree(&c, &mut ui);
    let lh2_flow = catalog::part_def("vacEngine").unwrap().engine.as_ref().unwrap().max_volume_flows()[0].1;
    let expect = saved_lh2 - (0.5 * lh2_flow + 2000.0 * 5.0e-8) * 2.0;
    assert!(close(ui.amount(v, "Liquid Hydrogen", c.ut), expect, 1e-6));

    // ---- Change the structure, lose a vessel, quickload again --------------
    let rtg = part_named(&c, v, "rtg");
    c.destroy_leaf_part(v, rtg);
    c.destroy_vessel(debris);
    c.run_for(2.0 * DT).unwrap();
    assert!(c.event_failures.is_empty(), "{:?}", c.event_failures);
    ui.sync().unwrap();
    assert_eq!(ui.vessels.keys().copied().collect::<Vec<_>>(), vec![v]);
    assert_eq!(ui.structures[&v].parts.len(), 4);
    assert_eq!(ui.states[&(TopicKind::VesselTanks, debris)], TopicState::Absent { reason: tp::AbsentReason::Destroyed as i32, successor: 0 });

    let stats = c.stats;
    c.quickload().unwrap();
    assert_eq!(c.epoch, epoch1 + 2);
    // Same id, different structure: rebuilt. Not live: materialised. Nothing
    // else was touched.
    assert_eq!((c.stats.rebuilt, c.stats.materialised), (stats.rebuilt + 1, stats.materialised + 1));
    assert_eq!((c.stats.kept, c.stats.torn_down), (stats.kept, stats.torn_down));
    assert_eq!(all_parts(&c), launch_parts, "the destroyed part and the lost vessel are back, with their ids");
    c.step().unwrap();
    ui.sync().unwrap();
    assert_eq!(ui.states[&(TopicKind::VesselTanks, debris)], TopicState::Live, "restored by the load");
    assert!(close(ui.amount(v, "Liquid Hydrogen", save_ut), saved_lh2, 1e-9));

    // ---- Revert to launch --------------------------------------------------
    let stats = c.stats;
    c.revert_to_launch().unwrap();
    assert_eq!(c.epoch, epoch1 + 3);
    assert_eq!(c.ut, launch_ut);
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v]);
    assert_eq!(c.vessels[&v].structure_hash, launch_hash);
    assert_eq!(all_parts(&c), launch_parts);
    assert_eq!((c.stats.rebuilt, c.stats.torn_down), (stats.rebuilt + 1, stats.torn_down + 1));
    assert!(c.vessels[&v].landed());
    assert_eq!(c.throttle, 0.0);
    c.step().unwrap();
    assert_eq!(c.thrust(&c.vessels[&v]), 0.0);
    assert!(close(total_mass(&c), mass0 + 2000.0 * 5.0e-8 * 0.07 * 1.0, 1e-6), "back to launch mass");
    ui.sync().unwrap();
    assert_eq!(ui.clock.unwrap().epoch, c.epoch);
    assert_eq!(ui.vessels.keys().copied().collect::<Vec<_>>(), vec![v]);
    assert!(matches!(ui.states[&(TopicKind::VesselTanks, debris)], TopicState::Absent { .. }));
    assert_eq!(ui.amount(v, "RP-1", c.ut), 1350.0);
    assert_eq!(ui.structures[&v].parts.len(), 8);

    // The reverted world is a working world, and replays identically: the
    // same split mints the same id.
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(2.0).unwrap();
    assert_eq!(c.outputs[&booster_engine].thrust, 200_000.0);
    c.stage().unwrap();
    c.run_for(3.0 * DT).unwrap();
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v, debris]);
    assert_channels_agree(&c, &mut ui);

    // Nothing went wrong on the server along the way.
    let log = server.process.log_text();
    assert!(!log.contains("\"level\":\"ERROR\""), "{log}");
    assert!(!log.contains("\"level\":\"WARN\""), "{log}");
    eprintln!("scripted flight: {} frames in {:?}", c.frames, started.elapsed());
}

fn ui_sync_amount(ui: &mut TopicProbe, vessel: u32, resource: &str, ut: f64) -> f64 {
    ui.sync().unwrap();
    ui.amount(vessel, resource, ut)
}

/// A vessel that falls back to the ground is destroyed (the stand-in for
/// KSP's Crashed), and both channels learn of it.
#[test]
fn a_short_hop_ends_in_a_crash_and_the_vessel_is_gone_everywhere() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Session, 0).unwrap();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    c.new_game().unwrap();
    let v = c.launch("two-stage").unwrap();
    ui.subscribe(TopicKind::VesselStructure, v).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(3.0).unwrap();
    c.throttle = 0.0;
    c.run_for(2.0 * DT).unwrap(); // the cut-off reaches the physics a frame later
    assert_eq!(c.thrust(&c.vessels[&v]), 0.0);
    let apex_energy = c.body.energy(c.vessels[&v].position, c.vessels[&v].velocity);
    c.run_for(1.0).unwrap();
    // Coasting: the stand-in physics conserves orbital energy.
    let e = c.body.energy(c.vessels[&v].position, c.vessels[&v].velocity);
    assert!(((e - apex_energy) / apex_energy).abs() < 1e-9);

    c.run_until(120.0, |c| c.vessels.is_empty()).unwrap();
    c.step().unwrap();
    assert_eq!(c.crashes.len(), 1);
    assert!(c.event_failures.is_empty());
    ui.sync().unwrap();
    assert!(ui.vessels.is_empty());
    assert_eq!(ui.session.unwrap().active_vessel, 0);
    assert_eq!(
        ui.states[&(TopicKind::VesselStructure, v)],
        TopicState::Absent { reason: tp::AbsentReason::Destroyed as i32, successor: 0 }
    );
    // It can still be reverted.
    c.revert_to_launch().unwrap();
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v]);
}

/// Decision D8 flown end to end: drop tanks marked as feeding the core's
/// stage drain first, the core takes over without a gap when they run dry,
/// and staging them away changes nothing for the engine.
#[test]
fn drop_tanks_marked_as_feeding_the_core_drain_first_and_stage_away_cleanly() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let mut ui = server.probe();
    c.new_game().unwrap();
    let v = c.launch("drop-tanks").unwrap();
    let tanks_sub = ui.subscribe(TopicKind::VesselTanks, v).unwrap();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    ui.subscribe(TopicKind::VesselPower, v).unwrap();
    let engine = part_named(&c, v, "boosterEngine");
    let tanks: Vec<u32> = c.vessels[&v].parts.iter().filter(|p| p.name == "boosterTank").map(|p| p.id).collect();
    let (core, drops) = (tanks[0], [tanks[1], tanks[2]]);
    let flows = catalog::part_def("boosterEngine").unwrap().engine.as_ref().unwrap().max_volume_flows();
    let rp1 = flows[0].1;

    // The other topic of this vessel: a full battery, held by the RTG.
    let battery = ui.battery(v).unwrap().clone();
    assert_eq!((battery.charge.unwrap().value, battery.charge.unwrap().rate, battery.low), (18_000.0, 0.0, false));
    assert_eq!(ui.device(v, tp::PowerDeviceKind::Generator).unwrap().power, 30.0, "curtailed to the avionics' 30 W");

    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(1.0).unwrap();
    ui.sync().unwrap();
    let rate = |ui: &TopicProbe, part: u32| ui.tank(v, part, 0).unwrap().amount.unwrap().rate;
    assert_eq!(rate(&ui, core), 0.0, "the core tank waits");
    for d in drops {
        assert!(close(rate(&ui, d), -rp1 / 2.0, 1e-9));
    }
    let ignition = ui.tank(v, drops[0], 0).unwrap().amount.unwrap().ut;
    let mass0 = total_mass(&c) + mass_flow("boosterEngine") * (c.ut - ignition);

    // Burn until the drop tanks are dry. The engine never notices.
    let messages_before = ui.messages.len();
    let dry_ut = ignition + 2.0 * 1350.0 / rp1;
    let mut min_thrust = f64::INFINITY;
    while c.ut < dry_ut + 1.0 {
        c.step().unwrap();
        min_thrust = min_thrust.min(c.outputs[&engine].thrust);
    }
    ui.sync().unwrap();
    assert_eq!(min_thrust, 200_000.0);
    assert_eq!(tank_messages(&ui, messages_before, tanks_sub), 1, "both drop tanks dry and the core taking over: one message");
    for d in drops {
        let r = ui.tank(v, d, 0).unwrap().amount.unwrap();
        assert_eq!((r.value, r.rate), (0.0, 0.0));
        assert!(close(r.ut, dry_ut, 1e-9));
    }
    let r = ui.tank(v, core, 0).unwrap().amount.unwrap();
    assert!(close(r.ut, dry_ut, 1e-9) && close(r.rate, -rp1, 1e-9) && r.value == 1350.0, "{r:?}");
    assert!(close(mass0 - total_mass(&c), mass_flow("boosterEngine") * (c.ut - ignition), 1e-6), "mass left at the engine's flow throughout");

    // Stage: two decouplers, two new vessels, and the burn goes on from the
    // core tank across the frames in which the server and KSP disagree
    // about the structure.
    let before = total_mass(&c);
    let split_ut = c.ut;
    c.stage().unwrap();
    for _ in 0..5 {
        c.step().unwrap();
        assert_eq!(c.outputs[&engine].thrust, 200_000.0);
    }
    assert!(c.event_failures.is_empty(), "{:?}", c.event_failures);
    assert_eq!(c.vessels.len(), 3);
    assert_eq!(c.vessels[&v].parts.len(), 4);
    assert!(close(before - total_mass(&c), mass_flow("boosterEngine") * (c.ut - split_ut), 1e-6), "a split conserves mass");
    ui.sync().unwrap();
    assert_eq!(ui.vessels.len(), 3);
    assert_eq!(ui.tanks[&v].keys().copied().collect::<Vec<_>>(), vec![core]);
    assert!(close(ui.amount(v, "RP-1", c.ut), 1350.0 - rp1 * (c.ut - dry_ut), 1e-6));
    let log = server.process.log_text();
    assert!(!log.contains("\"level\":\"ERROR\"") && !log.contains("\"level\":\"WARN\""), "{log}");
}

/// AERO-2 (D28): the scripted client keeps the air the server sends it, as
/// KSP does: the fixture's Kerbin, by the fixture's id, before any report.
#[test]
fn the_scripted_client_keeps_the_server_s_air() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    assert_eq!(c.atmosphere_directives, 1, "one SetAtmospheres after Welcome");
    assert_eq!(c.atmospheres.keys().copied().collect::<Vec<_>>(), vec![nova_sim::fixtures::ids::KERBIN.0]);
    assert_eq!(c.atmospheres.get(&nova_sim::fixtures::ids::KERBIN.0), Some(&nova_sim::fixtures::kerbin_atmosphere()));
}
