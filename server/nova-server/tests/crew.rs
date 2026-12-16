//! The space programme's kerbals, through both channels with the core
//! in-process (specs/design/crew.md): the roster a game starts with, who a
//! launch seats, who is aboard on VESSEL_CREW and VESSELS, and what becomes
//! of them.

use std::path::PathBuf;
use std::sync::Arc;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::catalog::{Catalog, Console, CraftDef, CraftPart, PartDef, ProbeDef, SeatDef};
use nova_server::core::{Config, Core, Input, Output};
use nova_server::world::{AuthoritySource, Fate, VesselKind};
use tp::server_event::Kind as Ev;
use tp::topic_data::Payload;
use tp::TopicKind;

const KSP: u64 = 1;
const UI: u64 = 2;

/// The fixture catalogue with a three-seat command pod, a two-seat cabin
/// that commands nothing, and crafts of them.
fn catalog() -> Catalog {
    let mut c = Catalog::builtin().clone();
    let seats = |consoles: &[Option<Console>]| -> Vec<SeatDef> { consoles.iter().map(|&console| SeatDef { console, ..Default::default() }).collect() };
    let pod = PartDef { name: "pod".into(), title: "Mk1-3 Command Pod".into(), dry_mass: 2600.0, command: true, seats: seats(&[Some(Console::Flight), Some(Console::Engineering), None]), ..Default::default() };
    let cabin = PartDef { name: "cabin".into(), title: "Hitchhiker Storage Container".into(), dry_mass: 2500.0, seats: seats(&[None, None]), ..Default::default() };
    c.insert_part_for_test(Arc::new(pod));
    c.insert_part_for_test(Arc::new(cabin));
    // A probe core with a store of commands, 50 bytes for a whole throttle change.
    let store = PartDef {
        name: "storeCore".into(),
        title: "Command Probe Core".into(),
        dry_mass: 100.0,
        command: true,
        probe: Some(ProbeDef { capacity_bytes: 2000.0, decay_bytes_per_s: 0.5, receive_bytes_per_s: 100.0, input_cost_bytes: 50.0 }),
        ..Default::default()
    };
    c.insert_part_for_test(Arc::new(store));
    let craft = |name: &str, parts: &[&str]| CraftDef {
        name: name.into(),
        title: name.into(),
        root_height: 0.0,
        parts: parts
            .iter()
            .enumerate()
            .map(|(i, p)| CraftPart {
                part: (*p).into(),
                parent: (i > 0).then_some(0),
                stage: None,
                feeds: vec![],
                placement: Default::default(),
                tanks: None,
                antenna_relay: false,
                shape: Default::default(),
                seat_titles: Vec::new(),
            })
            .collect(),
    };
    c.insert_craft_for_test(craft("capsule", &["pod", "cabin"]));
    c.insert_craft_for_test(craft("lander", &["pod"]));
    c.insert_craft_for_test(craft("hitchhiker", &["cabin"]));
    c.insert_craft_for_test(craft("tug", &["probeCore", "pod"]));
    // A core with the pod on a decoupler the first stage fires.
    let mut drop_pod = craft("drop-pod", &["probeCore", "decoupler", "pod"]);
    drop_pod.parts[1].stage = Some(0);
    drop_pod.parts[2].parent = Some(1);
    c.insert_craft_for_test(drop_pod);
    // A pod with a probe core's store and an engine the first stage lights.
    let mut piloted = craft("piloted", &["pod", "storeCore", "boosterTank", "boosterEngine"]);
    piloted.parts[3].parent = Some(2);
    piloted.parts[3].stage = Some(0);
    c.insert_craft_for_test(piloted);
    // The same with no core: only a pilot can fly it.
    let mut pod_only = craft("pod-rocket", &["pod", "boosterTank", "boosterEngine"]);
    pod_only.parts[2].parent = Some(1);
    pod_only.parts[2].stage = Some(0);
    c.insert_craft_for_test(pod_only);
    c
}

struct Rig {
    core: Core,
    data_dir: PathBuf,
    now: f64,
    next: u32,
    crew: Vec<tp::VesselCrew>,
    vessels: Vec<tp::VesselSummary>,
}

impl Rig {
    fn new(name: &str) -> Rig {
        let data_dir = std::env::temp_dir().join(format!("nova-crew-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data_dir);
        let cfg = Config {
            data_dir: data_dir.clone(),
            dev: false,
            dev_commands: false,
            token: "t".into(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: "ws://x/topics".into(),
            log_path: String::new(),
        };
        let mut rig = Rig { core: Core::with_catalog(cfg, catalog()), data_dir, now: 0.0, next: 1, crew: vec![], vessels: vec![] };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 1, topic: Some(tp::TopicRef { kind: TopicKind::Vessels as i32, id: 0 }) }));
        assert_eq!(rig.command(cp::command::Op::NewGame(cp::NewGame::default())).status, cp::Status::Ok as i32);
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.01;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.topics {
            for e in &m.events {
                if let Some(Ev::Data(d)) = &e.kind {
                    match &d.payload {
                        Some(Payload::Crew(c)) => self.crew.push(c.clone()),
                        Some(Payload::Vessels(l)) => self.vessels.extend(l.vessels.iter().cloned()),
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
        out.control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.clone()),
                _ => None,
            })
            .expect("a command result")
    }

    fn launch(&mut self, craft: &str, crew: &[&str]) -> cp::CommandResult {
        self.command(cp::command::Op::Launch(cp::Launch {
            craft: craft.into(),
            site: String::new(),
            crew: crew.iter().map(|s| s.to_string()).collect(),
        }))
    }

    /// A frame at `ut` with KSP's throttle for the active vessel.
    fn frame_throttle(&mut self, ut: f64, throttle: f64) {
        self.next += 1;
        let frame = cp::FrameInput {
            seq: self.next as u64,
            epoch: self.core.epoch(),
            ut,
            warp_rate: 1.0,
            controls: Some(cp::Controls { vessel: 0, throttle, ..Default::default() }),
            ..Default::default()
        };
        self.control(cp::client_to_server::Kind::Frame(frame));
    }

    fn subscribe_crew(&mut self, vessel: u32) -> tp::VesselCrew {
        self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 100 + vessel, topic: Some(tp::TopicRef { kind: TopicKind::VesselCrew as i32, id: vessel }) }));
        self.crew.iter().rev().find(|c| c.vessel == vessel).cloned().expect("a VESSEL_CREW frame")
    }

    fn names(c: &tp::VesselCrew) -> Vec<Vec<String>> {
        c.parts.iter().map(|p| p.kerbals.iter().map(|k| k.name.clone()).collect()).collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

#[test]
fn crew_1_a_new_game_has_four_kerbals_and_every_one_is_available() {
    let rig = Rig::new("roster");
    let w = rig.core.world();
    assert_eq!(w.roster.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["Jebediah Kerman", "Bill Kerman", "Bob Kerman", "Valentina Kerman"]);
    assert_eq!(w.available_crew().len(), 4);
}

#[test]
fn crew_2_3_a_launch_fills_its_command_seats_from_the_roster_and_the_vessel_says_who_is_aboard() {
    let mut rig = Rig::new("seat");
    let r = rig.launch("capsule", &[]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let c = rig.subscribe_crew(r.vessel);
    // The pod's three seats, in roster order; the cabin, commanding nothing, empty.
    assert_eq!(Rig::names(&c), vec![vec!["Jebediah Kerman", "Bill Kerman", "Bob Kerman"], vec![]]);
    assert_eq!(c.parts.iter().map(|p| p.seats).collect::<Vec<_>>(), vec![3, 2]);
    assert_eq!(c.parts[0].kerbals[0].r#trait, "Pilot");
    let summary = rig.vessels.iter().rev().find(|v| v.id == r.vessel).unwrap();
    assert_eq!(summary.crew, 3);
    assert_eq!(summary.kind(), tp::VesselKind::Ship, "a crewed vessel is a ship");
    assert_eq!(rig.core.world().available_crew().iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["Valentina Kerman"]);
}

#[test]
fn crew_2_a_launch_seats_the_kerbals_it_names_and_refuses_one_who_cannot_fly() {
    let mut rig = Rig::new("named");
    let r = rig.launch("capsule", &["Valentina Kerman", "Bob Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    assert_eq!(Rig::names(&rig.subscribe_crew(r.vessel)), vec![vec!["Valentina Kerman", "Bob Kerman"], vec![]]);
    // Already flying, or unknown: refused, and nothing is launched.
    let vessels = rig.core.world().vessels.len();
    for (crew, why) in [(vec!["Bob Kerman"], "not available"), (vec!["Nobody Kerman"], "no kerbal called")] {
        let r = rig.launch("lander", &crew);
        assert_ne!(r.status, cp::Status::Ok as i32);
        assert!(r.message.contains(why), "{}", r.message);
        assert_eq!(rig.core.world().vessels.len(), vessels);
    }
    let r = rig.launch("lander", &["Jebediah Kerman", "Bill Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    assert_eq!(rig.core.world().vessels.len(), vessels + 1);
}

#[test]
fn crew_5_a_terminated_vessels_kerbals_are_lost_and_cannot_fly_again() {
    let mut rig = Rig::new("lost");
    let r = rig.launch("lander", &["Jebediah Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32);
    let id = 900;
    rig.topic(tp::client_message::Kind::Command(tp::Command { id, op: Some(tp::command::Op::TerminateVessel(tp::TerminateVessel { vessel: r.vessel })) }));
    let jeb = rig.core.world().roster.iter().find(|k| k.name == "Jebediah Kerman").unwrap().clone();
    assert_eq!(jeb.fate, Fate::Dead);
    let again = rig.launch("lander", &["Jebediah Kerman"]);
    assert_ne!(again.status, cp::Status::Ok as i32);
    assert_eq!(rig.core.world().available_crew().len(), 3);
}

#[test]
fn crew_6_a_save_keeps_the_roster_and_who_sits_where() {
    let mut rig = Rig::new("saved");
    let r = rig.launch("capsule", &["Bob Kerman", "Valentina Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32);
    let w = rig.core.world().clone();
    let bytes = nova_server::save::encode(&w);
    let back = nova_server::save::decode_with(&catalog(), &bytes).unwrap();
    assert_eq!(back.roster, w.roster);
    let seats = |w: &nova_server::world::World| -> Vec<Vec<Option<String>>> { w.vessels[&r.vessel].parts.iter().map(|p| p.crew.clone()).collect() };
    assert_eq!(seats(&back), seats(&w));
}

/// The crew of each part of `vessel`, seat by seat.
fn seats_of(w: &nova_server::world::World, vessel: u32) -> Vec<Vec<Option<String>>> {
    w.vessels[&vessel].parts.iter().map(|p| p.crew.clone()).collect()
}

/// Launch `piloted` with `crew`, stage it, open the throttle: what its
/// store held before and after (at the same moment), and its engine's demand.
fn throttle_up(rig: &mut Rig, crew: &[&str]) -> (f64, f64, f64, AuthoritySource) {
    let r = rig.launch("piloted", crew);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    assert_eq!(rig.command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    let ut = rig.core.world().ut;
    let before = rig.core.world().vessels[&r.vessel].primary_probe().and_then(|p| p.commands).expect("a store");
    rig.frame_throttle(ut + 0.02, 1.0);
    let w = rig.core.world();
    let v = &w.vessels[&r.vessel];
    let after = v.primary_probe().and_then(|p| p.commands).unwrap();
    let engine = v.parts.iter().find(|p| p.def().is_some_and(|d| d.engine.is_some())).unwrap();
    (before.at(w.ut), after.at(w.ut), nova_server::world::engine_demand(v, engine, &w.roster, w.ut), v.authority_source(&w.roster, w.ut))
}

#[test]
fn a_pilot_at_flight_controls_gives_authority_and_spends_nothing() {
    // seats §4: authority from a pilot at Flight Controls; the player's
    // inputs spend stored commands only when authority is the store's (CMD-4).
    let mut rig = Rig::new("pilot");
    let (before, after, demand, source) = throttle_up(&mut rig, &["Jebediah Kerman"]);
    assert_eq!(source, AuthoritySource::Pilot);
    assert_eq!(after, before, "a pilot's throttle costs the store nothing");
    assert!(demand > 0.0, "the engine follows the throttle");

    // The same vessel flown from its store: the throttle spends it.
    let mut rig = Rig::new("pilot-store");
    let (before, after, demand, source) = throttle_up(&mut rig, &["Bob Kerman"]);
    assert_eq!(source, AuthoritySource::Store);
    assert!(after < before, "a throttle change spends stored commands (CMD-4)");
    assert!(demand > 0.0);
}

#[test]
fn a_scientist_at_flight_controls_gives_none() {
    // seats §4: only a kerbal who can fly gives authority from a seat.
    let mut rig = Rig::new("scientist");
    let r = rig.launch("lander", &["Bob Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let w = rig.core.world();
    let v = &w.vessels[&r.vessel];
    assert_eq!(seats_of(w, r.vessel), vec![vec![Some("Bob Kerman".to_string()), None, None]]);
    assert_eq!(v.authority_source(&w.roster, w.ut), AuthoritySource::None);
    assert!(!v.authority(&w.roster, w.ut));
    assert!(!v.controllable(&w.roster) && !v.pilot_at(&w.roster, Console::Flight));
    assert_eq!(v.kind, VesselKind::Ship, "crewed, though nobody aboard can fly it");
}

#[test]
fn a_crewed_non_command_part_gives_no_authority() {
    // seats §4: a crewed part with no command (the cupola) seats kerbals
    // and makes a ship, but gives no authority and no control.
    let mut rig = Rig::new("cabin");
    let r = rig.launch("hitchhiker", &["Jebediah Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let w = rig.core.world();
    let v = &w.vessels[&r.vessel];
    assert_eq!(v.crew_count(), 1);
    assert_eq!(v.kind, VesselKind::Ship);
    assert!(!v.controllable(&w.roster));
    assert_eq!(v.authority_source(&w.roster, w.ut), AuthoritySource::None);
}

#[test]
fn crew_seats_keep_their_index_through_save_and_breakup() {
    // seats §4, CREW-3, CREW-6: a kerbal stays in their seat, gaps and all.
    let mut rig = Rig::new("gaps");
    let r = rig.launch("tug", &["Jebediah Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let mut w = rig.core.world().clone();
    let pod = w.vessels[&r.vessel].parts[1].id;
    let gaps = vec![Some("Jebediah Kerman".to_string()), None, Some("Bob Kerman".to_string())];
    w.vessels.get_mut(&r.vessel).unwrap().part_mut(pod).unwrap().crew = gaps.clone();

    let back = nova_server::save::decode_with(&catalog(), &nova_server::save::encode(&w)).unwrap();
    assert_eq!(back.vessels[&r.vessel].part(pod).unwrap().crew, gaps, "save and load");
    assert_eq!(back.available_crew().len(), 2);

    let piece = w.split(r.vessel, &[(vec![pod], None)]).unwrap()[0];
    assert_eq!(w.vessels[&piece].part(pod).unwrap().crew, gaps, "a break-up");
    assert_eq!(w.vessels[&piece].kind, VesselKind::Ship);
    assert!(w.vessels[&piece].controllable(&w.roster), "Jebediah at Flight Controls");
    assert_eq!(w.vessels[&r.vessel].crew_count(), 0);
    let back = nova_server::save::decode_with(&catalog(), &nova_server::save::encode(&w)).unwrap();
    assert_eq!(back.vessels[&piece].part(pod).unwrap().crew, gaps, "save and load after the break-up");

    // Staging: the server's own separation carries the pod away, its
    // kerbals in their seats. The gap is made in a save the core loads.
    let mut rig = Rig::new("gaps-staged");
    let r = rig.launch("drop-pod", &["Jebediah Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let mut w = rig.core.world().clone();
    let pod = w.vessels[&r.vessel].parts[2].id;
    w.vessels.get_mut(&r.vessel).unwrap().part_mut(pod).unwrap().crew = gaps.clone();
    let path = rig.data_dir.join("saves").join("gaps.nvs");
    nova_server::save::write_atomic(&path, &nova_server::save::encode(&w)).unwrap();
    assert_eq!(rig.command(cp::command::Op::LoadGame(cp::LoadGame { name: "gaps".into() })).status, cp::Status::Ok as i32);
    assert_eq!(rig.core.world().vessels[&r.vessel].part(pod).unwrap().crew, gaps, "loaded");
    assert_eq!(rig.command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    let w = rig.core.world();
    let carried = w.find_part(pod).expect("the pod still exists");
    assert_ne!(carried, r.vessel, "the pod left with the decoupler");
    assert_eq!(w.vessels[&carried].part(pod).unwrap().crew, gaps, "staging");
    assert_eq!(w.vessels[&carried].kind, VesselKind::Ship);
    assert_eq!(w.vessels[&r.vessel].crew_count(), 0);
}

#[test]
fn a_save_that_seats_a_kerbal_beyond_the_parts_seats_is_refused() {
    use prost::Message;
    let mut rig = Rig::new("bad-seat");
    let r = rig.launch("lander", &["Jebediah Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let bytes = nova_server::save::encode(rig.core.world());
    let mut file = nova_proto::save::SaveFile::decode(bytes.as_slice()).unwrap();
    file.crew.iter_mut().find(|k| k.name == "Jebediah Kerman").unwrap().seat_index = 3;
    assert!(nova_server::save::decode_with(&catalog(), &file.encode_to_vec()).is_err());
}

#[test]
fn a_crewed_pods_preview_assumes_a_pilot_and_its_flight_figures_who_is_aboard() {
    // seats §4, STAGE-29: the editor's figures are what the craft does when
    // flown; who flies it is chosen at launch.
    let cat = catalog();
    let craft = cat.craft("pod-rocket").unwrap().clone();
    let (stages, _) = nova_server::preview::craft_stages(&cat, &craft).unwrap();
    assert!(stages[0].delta_v > 0.0, "{stages:?}");

    // In flight, the figures are the vessel's as it is: with a scientist at
    // Flight Controls and no core its engine takes no throttle.
    let mut rig = Rig::new("preview");
    let r = rig.launch("pod-rocket", &["Bob Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let figures = nova_server::preview::vessel_stages(rig.core.world(), r.vessel);
    assert_eq!(figures.stages[0].delta_v, 0.0);
    let mut rig = Rig::new("preview-pilot");
    let r = rig.launch("pod-rocket", &["Jebediah Kerman"]);
    let figures = nova_server::preview::vessel_stages(rig.core.world(), r.vessel);
    assert!(figures.stages[0].delta_v > 0.0);
}
