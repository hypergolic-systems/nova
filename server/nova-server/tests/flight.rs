//! Whole scripted flights against a real `nova-server` process flying its
//! vessels in its own physics (D30), with the scripted client standing in
//! for KSP as a viewer (snapshots, tick-tagged input, the control channel;
//! the server's clock moved in lockstep with it) and a topic probe standing
//! in for the UI (specs/architecture.md §11):
//!
//!   launch from a pad that came over the protocol, burn until a tank
//!   empties, stage, burn the upper stage, quicksave, fly on, quickload,
//!   revert to launch, and fly again; a hop that ends in a crash; a joint
//!   broken in flight; the air's work on a dart and a chute.
//!
//! The assertions are invariants: mass and parts are conserved, both
//! channels describe the same world, tank levels equal the integrated
//! consumption, the motion is what the forces make it, ids are stable
//! across a load, and a load reuses what it can.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{close, TestServer};
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_scripted_client::client::DT;
use nova_scripted_client::topics::{sample, TopicState};
use nova_scripted_client::math;
use nova_scripted_client::{ScriptedClient, SimVessel, TopicProbe};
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

/// The vessel's thrust axis (its root's protocol +Z, the stack's up).
fn axis(v: &SimVessel) -> [f64; 3] {
    math::quat_rotate(v.rotation, [0.0, 0.0, 1.0])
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
    let v = c.launch("two-stage-finned").unwrap();
    assert_eq!(c.scene, cp::Scene::Flight);
    assert_eq!(c.active_vessel, v);
    assert_eq!(c.stats.materialised, 1);
    let launch_parts = all_parts(&c);
    assert_eq!(launch_parts.len(), 12);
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

    // On the pad, which came over the protocol as scenery: carried round
    // with the ground, nothing burning, not creeping.
    c.run_for(1.0).unwrap();
    let pad = c.active().unwrap().clone();
    let pad_altitude = c.altitude(&pad);
    let site = c.sites.iter().find(|s| s.name == "LaunchPad").unwrap().altitude;
    assert!(pad_altitude > site && pad_altitude < site + 20.0, "standing on the pad: {pad_altitude} m");
    // At rest with the ground, give or take the contact's chatter (mm/s at
    // the root, eight metres up the stack; issue #223).
    let drift = math::norm(math::sub(pad.velocity, c.body.surface_velocity(pad.position)));
    assert!(drift < 0.02, "at rest on the ground: {drift} m/s");
    assert_eq!(c.thrust(&pad), 0.0);
    c.run_for(1.0).unwrap();
    assert!((c.altitude(c.active().unwrap()) - pad_altitude).abs() < 1e-3, "no creep on the pad");
    assert!(c.ground_refused.is_empty(), "{:?}", c.ground_refused);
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
    assert!(c.altitude(c.active().unwrap()) > pad_altitude + 1.0, "lifted off");

    // Mid-burn, at instants that are not events: levels are the integral of
    // consumption, by independent routes; and the physics pushes with the
    // thrust the resources book.
    let outputs_before = c.part_outputs_received;
    let messages_before = ui.messages.len();
    for _ in 0..5 {
        c.run_for(3.7).unwrap();
        assert_channels_agree(&c, &mut ui);
        // (1) the analytic line from ignition;
        let level = ui.amount(v, "RP-1", c.ut);
        assert!(close(level, 1350.0 - rp1_flow * (c.ut - ignition_ut), 1e-6));
        // (2) the vessel's mass on the control channel;
        let consumed = propellant0 - propellant_mass(&ui, v, c.ut);
        assert!(close(mass0 - total_mass(&c), consumed, 1e-6));
        // (3) the force the server's physics puts on the vessel (its
        // response model's, every force but gravity) along the stack: the
        // thrust the resources book, and the air's from the vessel's model.
        let s = c.vessels[&v].clone();
        let r = c.last_snapshot.as_ref().unwrap().response.clone().expect("the flown vessel's response model");
        let f = r.force.unwrap();
        let along = math::dot([f.x as f64, f.y as f64, f.z as f64], axis(&s));
        let thrust = c.thrust(&s);
        let air = math::dot(common::aero_flight::model_load(&c, &s).0, axis(&s));
        assert!((along - (thrust + air)).abs() < 0.01 * thrust, "{along} N along the stack against {thrust} N of thrust and {air} N of air");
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

    // Nothing more was burned than the load.
    let consumed = propellant0 - propellant_mass(&ui, v, c.ut);
    assert!(close(consumed - boil_off(c.ut), 1350.0 * 0.8 + 1650.0 * 1.2, 1e-6), "the whole booster load was burned");

    // ---- Staging: a Separate -----------------------------------------------
    let before_split_mass = total_mass(&c);
    c.run_for(1.0).unwrap();
    c.stage().unwrap(); // the decoupler
    c.run_for(3.0 * DT).unwrap();
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v, debris], "the root side keeps its id");
    assert_eq!(all_parts(&c), launch_parts, "no part appeared or vanished");
    assert_eq!(c.vessels[&v].parts.len(), 5);
    assert_eq!(c.vessels[&debris].parts.len(), 7);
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
    // The pieces part, without a crash: the decoupler's push and the air
    // take them apart.
    c.run_for(1.0).unwrap();
    assert!(c.crashes.is_empty() && c.destructions.is_empty(), "nothing broke: {:?}", c.destructions);
    let gap = math::norm(math::sub(c.vessels[&v].position, c.vessels[&debris].position));
    assert!(gap > 1.0, "the pieces are apart: {gap} m");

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
    assert_eq!(on_disk.vessels[&v].kinematics.position, c.vessels[&v].position, "the save is where the last snapshot had it, to the bit");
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
    assert!(close(total_mass(&c), saved_mass, 1e-9));
    c.step().unwrap();
    assert!(close(c.ut, save_ut + DT, 1e-9), "the clock runs on from the save");
    assert_eq!(c.stale_frames, 0);
    assert_eq!(c.outputs[&upper_engine].thrust, 15_000.0);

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
    let expect = saved_lh2 - (0.5 * lh2_flow + 2000.0 * 5.0e-8) * (c.ut - save_ut);
    assert!(close(ui.amount(v, "Liquid Hydrogen", c.ut), expect, 1e-6));

    // ---- Revert to launch --------------------------------------------------
    let stats = c.stats;
    c.revert_to_launch().unwrap();
    assert_eq!(c.epoch, epoch1 + 2);
    assert_eq!(c.ut, launch_ut);
    assert_eq!(c.vessels.keys().copied().collect::<Vec<_>>(), vec![v]);
    assert_eq!(c.vessels[&v].structure_hash, launch_hash);
    assert_eq!(all_parts(&c), launch_parts);
    assert_eq!((c.stats.rebuilt, c.stats.torn_down), (stats.rebuilt + 1, stats.torn_down + 1));
    assert!(matches!(c.vessels[&v].situation, cp::Situation::Prelaunch), "on the pad");
    assert_eq!(c.throttle, 0.0);
    c.step().unwrap();
    assert_eq!(c.thrust(&c.vessels[&v]), 0.0);
    assert!(close(total_mass(&c), mass0 + 2000.0 * 5.0e-8 * 0.07 * (pad_ut - c.ut), 1e-6), "back to launch mass");
    ui.sync().unwrap();
    assert_eq!(ui.clock.unwrap().epoch, c.epoch);
    assert_eq!(ui.vessels.keys().copied().collect::<Vec<_>>(), vec![v]);
    assert!(matches!(ui.states[&(TopicKind::VesselTanks, debris)], TopicState::Absent { .. }));
    assert_eq!(ui.amount(v, "RP-1", c.ut), 1350.0);
    assert_eq!(ui.structures[&v].parts.len(), 12);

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

/// A vessel that falls back to the ground hits it faster than its parts
/// can bear and is destroyed by the server's physics (VES-1, DestroyParts),
/// and both channels learn of it.
#[test]
fn a_short_hop_ends_in_a_crash_and_the_vessel_is_gone_everywhere() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Session, 0).unwrap();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    c.new_game().unwrap();
    let v = c.launch("two-stage-finned").unwrap();
    ui.subscribe(TopicKind::VesselStructure, v).unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(3.0).unwrap();
    c.throttle = 0.0;
    // The cut-off acts at its tick; the thrust that follows comes back on
    // the control channel.
    c.run_until(1.0, |c| c.thrust(&c.vessels[&v]) == 0.0).unwrap();
    let cut_energy = c.body.energy(c.vessels[&v].position, c.vessels[&v].velocity);
    c.run_for(1.0).unwrap();
    // Coasting through the air, which takes energy and gives none.
    let e = c.body.energy(c.vessels[&v].position, c.vessels[&v].velocity);
    assert!(e < cut_energy, "{e} against {cut_energy} J/kg at the cut-off");

    c.run_until(120.0, |c| !c.vessels.contains_key(&v)).unwrap();
    c.step().unwrap();
    assert!(c.crashes.iter().any(|(id, _)| *id == v), "the vessel ended in a crash: {:?}", c.destructions);
    // What survived of it (a fin, say) is wreckage: never flown, so the
    // flight ends.
    assert_eq!(c.active_vessel, 0);
    assert_eq!(c.scene, cp::Scene::TrackingStation);
    ui.sync().unwrap();
    assert!(!ui.vessels.contains_key(&v));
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
    // core tank, the tanks falling away clear of it.
    let before = total_mass(&c);
    let split_ut = c.ut;
    c.stage().unwrap();
    for _ in 0..5 {
        c.step().unwrap();
        assert_eq!(c.outputs[&engine].thrust, 200_000.0);
    }
    assert_eq!(c.vessels.len(), 3);
    assert_eq!(c.vessels[&v].parts.len(), 4);
    c.run_for(1.0).unwrap();
    assert!(c.destructions.is_empty(), "nothing broke: {:?}", c.destructions);
    for (id, s) in &c.vessels {
        if *id != v {
            let gap = math::norm(math::sub(s.position, c.vessels[&v].position));
            assert!(gap > 1.5, "drop tank {id} is clear of the core: {gap} m");
        }
    }
    assert!(close(before - total_mass(&c), mass_flow("boosterEngine") * (c.ut - split_ut), 1e-6), "a split conserves mass");
    ui.sync().unwrap();
    assert_eq!(ui.vessels.len(), 3);
    assert_eq!(ui.tanks[&v].keys().copied().collect::<Vec<_>>(), vec![core]);
    assert!(close(ui.amount(v, "RP-1", c.ut), 1350.0 - rp1 * (c.ut - dry_ut), 1e-6));
    let log = server.process.log_text();
    assert!(!log.contains("\"level\":\"ERROR\"") && !log.contains("\"level\":\"WARN\""), "{log}");
}

/// AERO-2 (D29): the scripted client keeps the air the server sends it, as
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

// ---- Aerodynamics (aero.md) --------------------------------------------------

use common::aero_flight::{angle, model_load, model_load_at, put, through_air, turn_z_to};
use nova_scripted_client::math as physics;

/// A new game, `craft` placed in orbit 100 km up (no air) and flown, off
/// rails, with its model received.
fn placed_in_orbit(server: &TestServer, craft: &str) -> (ScriptedClient, u32) {
    let mut c = server.client();
    c.new_game().unwrap();
    let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let v = c.place_in_orbit(craft, "Test", orbit, true).unwrap();
    assert_eq!(c.request_scene(cp::Scene::Flight).unwrap().status, cp::Status::Ok as i32);
    c.run_until(5.0, |c| {
        c.vessels.get(&v).is_some_and(|s| !s.packed) && c.mass(&c.vessels[&v]).is_some() && c.models.contains_key(&v)
    })
    .unwrap();
    (c, v)
}

/// The dart launched and burnt `seconds` at full throttle straight up,
/// then the throttle cut and a frame for the cut to reach the physics.
fn dart_after_burn(c: &mut ScriptedClient, seconds: f64) -> u32 {
    c.new_game().unwrap();
    let v = c.launch("dart").unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(seconds).unwrap();
    c.throttle = 0.0;
    // The cut goes on the real-time channel for a tick ahead; the thrust
    // that follows comes back on the control channel.
    c.run_until(1.0, |c| c.thrust(&c.vessels[&v]) == 0.0).unwrap();
    v
}

/// AERO-2: a coasting vessel is pushed and turned by its model and nothing
/// else, in the server's physics. Over one tick, the change in the centre
/// of mass's velocity less gravity's (as the server steps it: velocity
/// Verlet) is the force the server's model gives at the snapshot's state,
/// evaluated here on the whole model, steady, over the mass; the change in
/// angular momentum is its moment, through the response model's inertia:
/// each within 1 % (the server evaluates each part in its own flow).
#[test]
fn a_coasting_vessel_decelerates_by_its_model() {
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = placed_in_orbit(&server, "dart");
    // At 3 km and 250 m/s through the air, its axis 5° off its path, so
    // that the air both slows and turns it.
    let position = [c.body.radius + 3000.0, 0.0, 0.0];
    let path = [0.0, 1.0, 0.0];
    let off = physics::quat_rotate(physics::quat_exp([5f64.to_radians(), 0.0, 0.0]), path);
    let velocity = physics::add(c.body.surface_velocity(position), physics::scale(path, 250.0));
    put(&mut c, v, position, velocity, turn_z_to(off));
    // Until its ground has come and the server's physics flies it.
    c.run_until(2.0, |c| c.last_snapshot.as_ref().is_some_and(|s| s.response.is_some())).unwrap();
    let s = c.vessels[&v].clone();
    assert!(physics::norm(through_air(&c, &s)) > 50.0, "coasting fast in air");
    let model = c.last_snapshot.as_ref().unwrap().response.clone().expect("the flown vessel's response model");
    assert!(!model.contact);
    let mass = model.mass;
    let (force, moment) = model_load(&c, &s);
    // The centre of mass's velocity and place, from the root's.
    let com_local = common::aero_flight::com(&c, &s);
    let com_of = |p: &SimVessel| {
        let arm = physics::quat_rotate(p.rotation, com_local);
        (physics::add(p.position, arm), physics::add(p.velocity, physics::cross(p.angular_velocity, arm)))
    };
    let (r0, v0) = com_of(&s);
    let previous = physics::sub(r0, physics::scale(v0, DT));
    c.step().unwrap();
    let after = c.vessels[&v].clone();
    let (_, v1) = com_of(&after);
    let (g0, g_last) = (c.body.gravity(r0), c.body.gravity(previous));
    let gravity = physics::add(physics::scale(g0, DT), physics::scale(physics::sub(g0, g_last), DT / 2.0));
    let by_air = physics::sub(physics::sub(v1, v0), gravity);
    let expected = physics::scale(force, DT / mass);
    assert!(physics::dot(expected, through_air(&c, &s)) < 0.0, "the model's force is a drag: {force:?}");
    assert!(
        physics::norm(physics::sub(by_air, expected)) <= 1e-2 * physics::norm(expected),
        "{by_air:?} against the model's {expected:?}"
    );
    // The angular momentum (inertial) the step added: the moment, turned
    // by the attitude at its start, times the step.
    let i = model.inertia.unwrap();
    let a = model.inertia_axes.unwrap();
    let axes = [a.x as f64, a.y as f64, a.z as f64, a.w as f64];
    let momentum = |q: physics::Quat, w: physics::V3| {
        let principal = physics::quat_mul(q, axes);
        let local = physics::quat_rotate(physics::quat_conj(principal), w);
        physics::quat_rotate(principal, [local[0] * i.x as f64, local[1] * i.y as f64, local[2] * i.z as f64])
    };
    let turned = physics::sub(momentum(after.rotation, after.angular_velocity), momentum(s.rotation, s.angular_velocity));
    let expected = physics::scale(physics::quat_rotate(s.rotation, moment), DT);
    assert!(physics::norm(expected) > 0.0, "the model turns it");
    assert!(
        physics::norm(physics::sub(turned, expected)) <= 1e-2 * physics::norm(expected),
        "{turned:?} against the model's {expected:?}"
    );
}

/// The highest point of `v`'s Kepler orbit from its state now, above the
/// body's radius.
fn vacuum_apex(c: &ScriptedClient, v: &SimVessel) -> f64 {
    let (r, w) = (v.position, v.velocity);
    let mu = c.body.mu;
    let energy = c.body.energy(r, w);
    let h = physics::norm(physics::cross(r, w));
    let a = -mu / (2.0 * energy);
    let e = (1.0 + 2.0 * energy * h * h / (mu * mu)).max(0.0).sqrt();
    a * (1.0 + e) - c.body.radius
}

/// AERO-2: the dart burnt straight up and coasting: the air takes it to a
/// lower apex than its orbit at the cut-off reaches in vacuum.
#[test]
fn drag_lowers_the_apoapsis() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    let v = dart_after_burn(&mut c, 8.0);
    let vacuum = vacuum_apex(&c, &c.vessels[&v]);
    c.run_until(300.0, |c| physics::dot(c.vessels[&v].velocity, physics::unit(c.vessels[&v].position)) < 0.0).unwrap();
    let with_air = c.altitude(&c.vessels[&v]);
    assert!(with_air < 0.99 * vacuum, "{with_air} m with air, {vacuum} m without");
}

/// AERO-14: a stable craft turns into the airflow. The dart at 2 km and
/// 200 m/s, its axis put 10° off its path: the angle shrinks.
#[test]
fn a_stable_dart_turns_into_the_airflow() {
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = placed_in_orbit(&server, "dart");
    let position = [c.body.radius + 2000.0, 0.0, 0.0];
    let path = [0.0, 1.0, 0.0];
    // Turned off it sideways (about the vertical), where gravity's bending
    // of the path does not bring them together.
    let off = physics::quat_rotate(physics::quat_exp([10f64.to_radians(), 0.0, 0.0]), path);
    let velocity = physics::add(c.body.surface_velocity(position), physics::scale(path, 200.0));
    put(&mut c, v, position, velocity, turn_z_to(off));
    // The dart's nose is its root's KSP +Y: protocol +Z.
    let off_path = |c: &ScriptedClient| {
        let s = &c.vessels[&v];
        angle(physics::quat_rotate(s.rotation, [0.0, 0.0, 1.0]), through_air(c, s)).to_degrees()
    };
    assert!((off_path(&c) - 10.0).abs() < 1e-9);
    let mut angles = Vec::new();
    for _ in 0..(6.0 / DT) as usize {
        c.step().unwrap();
        angles.push(off_path(&c));
    }
    // It swings through the path and back, less each time: the air both
    // turns it and damps the swing.
    let second = |n: usize| angles[n * (1.0 / DT) as usize..(n + 1) * (1.0 / DT) as usize].iter().cloned().fold(0.0, f64::max);
    let worst: Vec<f64> = (0..6).map(second).collect();
    assert!(worst[5] < 5.0, "still {} degrees off its path after 5 s: {worst:?}", worst[5]);
    assert!(worst[5] < worst[2] && worst[2] < 10.0, "the swing dies down: {worst:?}");
}

/// AERO-16: the chute brings a falling probe down to the speed where its
/// model's drag in the air there equals its weight. The probe placed
/// falling through 3 km at 80 m/s (a load its canopy bears semi-deployed)
/// above the pole (no wind from the body's turning), staged; below 500 m
/// it falls at that speed, within 2 %.
#[test]
fn a_chute_brings_a_falling_probe_to_its_terminal_speed() {
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = placed_in_orbit(&server, "chute-probe");
    let up = [0.0, 0.0, 1.0];
    let radius = c.body.radius;
    put(&mut c, v, [0.0, 0.0, radius + 3000.0], [0.0, 0.0, -80.0], physics::IDENTITY);
    c.stage().unwrap();
    c.run_until(120.0, |c| c.altitude(&c.vessels[&v]) < 500.0).unwrap();
    assert_eq!(c.vessels.len(), 1, "the chute held");
    let s = c.vessels[&v].clone();
    let chute = c.vessels[&v].parts.iter().find(|p| p.name == "fixtureChute").unwrap().id;
    let share = c.outputs[&chute].chute.as_ref().map(|r| r.value + r.rate * (c.ut - r.ut)).unwrap();
    assert!(share >= 1.0, "the chute is fully out: {share}");
    let weight = c.mass(&s).unwrap() * physics::norm(c.body.gravity(s.position));
    let lift = |speed: f64| physics::dot(model_load_at(&c, &s, physics::scale(up, -speed)).0, up);
    let (mut lo, mut hi) = (0.1, 200.0);
    assert!(lift(lo) < weight && lift(hi) > weight);
    for _ in 0..100 {
        let mid = (lo + hi) / 2.0;
        if lift(mid) < weight {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let speed = physics::norm(through_air(&c, &s));
    assert!((speed - lo).abs() < 0.02 * lo, "falling at {speed} m/s, terminal {lo} m/s");
}

/// AERO-17: a chute opened in dynamic pressure above its strength breaks
/// off, and the server learns of the break-up as of any other: the chute
/// is a vessel of its own on both channels.
#[test]
fn a_chute_opened_too_fast_breaks_off() {
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = placed_in_orbit(&server, "chute-probe");
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    let radius = c.body.radius;
    put(&mut c, v, [0.0, 0.0, radius + 8000.0], [0.0, 0.0, -400.0], physics::IDENTITY);
    let chute = c.vessels[&v].parts.iter().find(|p| p.name == "fixtureChute").unwrap().id;
    c.stage().unwrap();
    c.run_until(5.0, |c| c.vessels.len() == 2).unwrap();
    c.run_for(3.0 * DT).unwrap();
    let away = c.vessels.values().find(|s| s.has_part(chute)).unwrap();
    assert_ne!(away.id, v);
    assert_eq!(away.parts.len(), 1, "the chute alone");
    assert!(!c.vessels[&v].has_part(chute));
    ui.sync().unwrap();
    assert_eq!(ui.vessels.keys().copied().collect::<BTreeSet<_>>(), c.vessels.keys().copied().collect());
}

/// AERO-17: a chute breaks off once, until its canopy is stowed: the piece
/// that broke away, rooted at the chute, keeps the part above it.
#[test]
fn a_chute_breaks_off_once() {
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = placed_in_orbit(&server, "chute-stack");
    let radius = c.body.radius;
    put(&mut c, v, [0.0, 0.0, radius + 8000.0], [0.0, 0.0, -400.0], physics::IDENTITY);
    let chute = c.vessels[&v].parts.iter().find(|p| p.name == "fixtureChute").unwrap().id;
    c.stage().unwrap();
    c.run_until(5.0, |c| c.vessels.len() == 2).unwrap();
    c.run_for(1.0).unwrap();
    assert_eq!(c.vessels.len(), 2, "one break-up");
    let away = c.vessels.values().find(|s| s.has_part(chute)).unwrap();
    let names: Vec<&str> = away.parts.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["fixtureChute", "fixtureNoseCone"], "the chute and the part above it");
}

/// AERO-5: a vessel on rails moves as its orbit says, air or no air; off
/// rails, at the same place, the air takes energy from it.
#[test]
fn no_drag_on_rails() {
    let server = TestServer::start(&["--dev-commands"]);
    let mut c = server.client();
    c.new_game().unwrap();
    // 60 km up: inside Kerbin's air, which ends at 70 km.
    let orbit = cp::Orbit { body: 1, semi_major_axis: 660_000.0, ..Default::default() };
    let v = c.place_in_orbit("dart", "Skimmer", orbit, true).unwrap();
    c.set_rails_warp(5.0);
    assert_eq!(c.request_scene(cp::Scene::Flight).unwrap().status, cp::Status::Ok as i32);
    c.run_until(5.0, |c| c.models.contains_key(&v) && c.mass(&c.vessels[&v]).is_some()).unwrap();
    let energy = |c: &ScriptedClient| c.body.energy(c.vessels[&v].position, c.vessels[&v].velocity);
    let e0 = energy(&c);
    for _ in 0..100 {
        c.step().unwrap();
        assert!(c.vessels[&v].packed);
        assert!(((energy(&c) - e0) / e0).abs() < 1e-9, "on rails the orbit's energy is kept: {} against {e0}", energy(&c));
    }
    c.set_rails_warp(0.0);
    c.run_until(5.0, |c| !c.vessels[&v].packed).unwrap();
    let e1 = energy(&c);
    c.run_for(2.0).unwrap();
    assert!(energy(&c) < e1 - 1.0, "off rails the air takes energy: {} J/kg from {e1}", energy(&c));
}

/// VES-1, design §5.5: a joint that the server's physics breaks divides
/// the vessel as a decoupler would: a Separate with the reason, every part
/// in one of the two pieces, the UI told of both, and the pieces flying
/// apart. The two-stage craft spun end over end in orbit (its joints in
/// tension), the booster's joint to the decoupler made weak (DevOverloadJoint,
/// after the spin's rebuild of the body, which a rebuild would undo).
#[test]
fn a_joint_overloaded_in_flight_breaks_and_the_pieces_fly_apart() {
    let server = TestServer::start(&["--dev-commands"]);
    let (mut c, v) = placed_in_orbit(&server, "two-stage");
    let mut ui = server.probe();
    ui.subscribe(TopicKind::Vessels, 0).unwrap();
    let parts = all_parts(&c);
    let booster = part_named(&c, v, "boosterTank");
    let s = c.vessels[&v].clone();
    // A turn a second about the root's x, across the stack.
    let spin = physics::quat_rotate(s.rotation, [1.0, 0.0, 0.0]);
    common::aero_flight::set_motion(&mut c, v, s.position, s.velocity, Some((s.rotation, spin)));
    c.run_for(0.2).unwrap();
    assert_eq!(c.vessels.len(), 1, "whole while spinning at full strength");
    c.command_ok(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: booster, factor: 1e-6 })).unwrap();
    c.run_until(2.0, |c| c.vessels.len() == 2).unwrap();
    let broke = c.separations.last().expect("a Separate");
    assert_eq!(broke.reason, cp::SeparationReason::Broke as i32);
    assert_eq!(broke.vessel, v);
    assert_eq!(all_parts(&c), parts, "no part appeared or vanished");
    let away = *c.vessels.keys().find(|id| **id != v).unwrap();
    assert!(c.vessels[&away].has_part(booster) && !c.vessels[&v].has_part(booster));
    let gap0 = physics::norm(physics::sub(c.vessels[&v].position, c.vessels[&away].position));
    c.run_for(1.0).unwrap();
    let gap1 = physics::norm(physics::sub(c.vessels[&v].position, c.vessels[&away].position));
    assert!(gap1 > gap0 + 1.0, "the pieces fly apart: {gap0} m, then {gap1} m");
    assert!(c.destructions.is_empty());
    ui.sync().unwrap();
    assert_eq!(ui.vessels.keys().copied().collect::<BTreeSet<_>>(), c.vessels.keys().copied().collect());
}
