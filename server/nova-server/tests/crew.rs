//! The space programme's kerbals, through both channels with the core
//! in-process (specs/design/crew.md): the roster a game starts with, who a
//! launch seats, who is aboard on VESSEL_CREW and VESSELS, and what becomes
//! of them.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::catalog::{Catalog, Console, CraftDef, CraftPart, PartDef, ProbeDef, SeatDef};
use nova_server::core::{Config, Core, Input, Output};
use nova_server::rules::Rules;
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
                antenna_relay: false, legs_extended: false,
                shape: Default::default(),
                seat_titles: Vec::new(), source: (0, 0),
            })
            .collect(),
    };
    c.insert_craft_for_test(craft("capsule", &["pod", "cabin"]));
    c.insert_craft_for_test(craft("lander", &["pod"]));
    // The fixture's own pod, which the physics has a shape for.
    c.insert_craft_for_test(craft("crewed", &["crewPod"]));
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
    comms: Vec<tp::VesselComms>,
    vessels: Vec<tp::VesselSummary>,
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

    /// A new game, as a client asks for one.
    fn new(name: &str) -> Rig {
        let mut rig = Rig::at_menu(name);
        assert_eq!(rig.command(cp::command::Op::NewGame(cp::NewGame::default())).status, cp::Status::Ok as i32);
        rig
    }

    /// KSP and a UI connected, KSP at its main menu: no game yet, and
    /// nothing in the data directory.
    fn at_menu(name: &str) -> Rig {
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
            journal: false,
            nova_terrain: false,
            rules: Default::default(),
        };
        let mut rig = Rig { core: Core::with_catalog(cfg, catalog()), data_dir, now: 0.0, next: 1, crew: vec![], comms: vec![], vessels: vec![] };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 1, topic: Some(tp::TopicRef { kind: TopicKind::Vessels as i32, id: 0 }) }));
        rig
    }

    fn persistent(&self) -> PathBuf {
        self.data_dir.join("saves/persistent.nvs")
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.01;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.topics {
            for e in &m.events {
                if let Some(Ev::Data(d)) = &e.kind {
                    match &d.payload {
                        Some(Payload::Crew(c)) => self.crew.push(c.clone()),
                        Some(Payload::Comms(c)) => self.comms.push(c.clone()),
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

    /// Launch a fixture craft with `crew` in its seats, one after another in
    /// part order and seat order (a fixture's part is named by its index + 1).
    fn launch(&mut self, craft: &str, crew: &[&str]) -> cp::CommandResult {
        let cat = self.core.catalog().clone();
        let def = cat.craft(craft).expect("a fixture craft");
        let seats = def.parts.iter().enumerate().flat_map(|(i, p)| (0..cat.part(&p.part).map_or(0, |d| d.seats.len())).map(move |s| (i as u32 + 1, s as u32)));
        let crew = seats.zip(crew).map(|((part, seat), name)| cp::LaunchSeatPick { slot: 0, part, seat, kerbal: name.to_string() }).collect();
        self.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), site: String::new(), crew }))
    }

    /// The clock to `ut`, then KSP's throttle for the active vessel on the
    /// real-time channel, which the next tick takes.
    fn frame_throttle(&mut self, ut: f64, throttle: f64) {
        self.tick_to(ut);
        let sample = common::controls(&self.core, [0.0; 6], throttle);
        self.feed(sample);
        self.feed(Input::Tick);
    }

    fn subscribe_crew(&mut self, vessel: u32) -> tp::VesselCrew {
        self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 100 + vessel, topic: Some(tp::TopicRef { kind: TopicKind::VesselCrew as i32, id: vessel }) }));
        self.crew.iter().rev().find(|c| c.vessel == vessel).cloned().expect("a VESSEL_CREW frame")
    }

    fn subscribe_comms(&mut self, vessel: u32) -> tp::VesselComms {
        self.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 200 + vessel, topic: Some(tp::TopicRef { kind: TopicKind::VesselComms as i32, id: vessel }) }));
        self.comms.iter().rev().find(|c| c.vessel == vessel).cloned().expect("a VESSEL_COMMS frame")
    }

    /// The kerbals aboard each part, in seat order, empty seats left out.
    fn names(c: &tp::VesselCrew) -> Vec<Vec<String>> {
        c.parts.iter().map(|p| p.seats.iter().filter_map(|s| s.kerbal.as_ref()).map(|k| k.name.clone()).collect()).collect()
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

/// A game entered from the main menu as KSP's Start Game enters one, with
/// `persistent` as the save on disk: a scene asked for and no `NewGame`.
/// The server has ticked at the menu, as it does while the player reads it.
fn start_game(name: &str, persistent: Option<&[u8]>) -> Rig {
    let mut rig = Rig::at_menu(name);
    if let Some(bytes) = persistent {
        std::fs::create_dir_all(rig.data_dir.join("saves")).unwrap();
        std::fs::write(rig.persistent(), bytes).unwrap();
    }
    for _ in 0..25 {
        rig.feed(Input::Tick);
    }
    let r = rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    rig
}

/// CREW-1: a game started with nothing to resume is a new game, its kerbals
/// and all, in the world and in the file saved as it is entered; and one of
/// them can fly a crewed pod (CREW-10, CREW-14).
fn assert_starts_a_new_game(name: &str, persistent: Option<&[u8]>) -> Rig {
    let new = Rig::new(&format!("{name}-new"));
    let mut started = start_game(name, persistent);
    assert!(!new.core.world().roster.is_empty());
    assert_eq!(started.core.world().roster, new.core.world().roster, "{name}: the kerbals of a new game");
    assert_eq!(started.core.world(), new.core.world(), "{name}: the world of a new game");
    let saved = |rig: &Rig| nova_server::save::decode_with(&catalog(), &std::fs::read(rig.persistent()).unwrap()).unwrap();
    assert_eq!(saved(&started), saved(&new), "{name}: the save of a new game");
    assert_eq!(saved(&started).roster, new.core.world().roster, "{name}: the kerbals are saved");

    let r = started.launch("lander", &[]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{name}: {}", r.message);
    assert_eq!(started.subscribe_comms(r.vessel).authority_source, "pilot", "{name}: a pilot at Flight Controls");
    started
}

#[test]
fn crew_1_a_game_started_with_no_save_is_a_new_game() {
    assert_starts_a_new_game("start-no-save", None);
}

#[test]
fn crew_1_a_game_started_where_the_save_does_not_open_is_a_new_game_and_keeps_the_save() {
    let old = b"\xff\xffnot a save";
    let started = assert_starts_a_new_game("start-damaged", Some(old));
    let files = std::fs::read_dir(started.data_dir.join("saves")).unwrap().map(|e| e.unwrap().path());
    assert_eq!(files.filter(|p| std::fs::read(p).unwrap() == old).count(), 1, "the old save is kept beside the new game's");
}

#[test]
fn crew_1_a_launch_from_the_menu_has_a_new_games_kerbals() {
    // The scripted client launches with no game started: that is a new game too.
    let mut rig = Rig::at_menu("menu-launch");
    let r = rig.launch("lander", &[]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    assert_eq!(rig.subscribe_comms(r.vessel).authority_source, "pilot");
}

#[test]
fn crew_2_3_a_launch_with_no_crew_named_is_prefilled_and_the_vessel_says_who_is_aboard() {
    // CREW-14: with no picks the server pre-fills the titled seats by trait.
    let mut rig = Rig::new("seat");
    let r = rig.launch("capsule", &[]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let c = rig.subscribe_crew(r.vessel);
    // The pod's Pilot and Engineer seats; its untitled seat and the cabin's stay empty.
    assert_eq!(seats_of(rig.core.world(), r.vessel), vec![vec![Some("Jebediah Kerman".into()), Some("Bill Kerman".into()), None], vec![None, None]]);
    assert_eq!(Rig::names(&c), vec![vec!["Jebediah Kerman", "Bill Kerman"], vec![]]);
    assert_eq!(c.parts.iter().map(|p| p.seats.len()).collect::<Vec<_>>(), vec![3, 2]);
    assert_eq!(c.parts[0].seats[0].kerbal.as_ref().unwrap().r#trait, "Pilot");
    let summary = rig.vessels.iter().rev().find(|v| v.id == r.vessel).unwrap();
    assert_eq!(summary.crew, 2);
    assert_eq!(summary.kind(), tp::VesselKind::Ship, "a crewed vessel is a ship");
    assert_eq!(rig.core.world().available_crew().iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["Bob Kerman", "Valentina Kerman"]);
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

#[test]
fn vessel_crew_lists_every_seat_with_title_console_and_kerbal() {
    // CREW-7: every seat of every crewed part, in seat order,
    // empty seats included, with its title ("" untitled), its console and
    // who sits in it.
    let mut rig = Rig::new("crew-seats");
    let r = rig.launch("lander", &["Jebediah Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let c = rig.subscribe_crew(r.vessel);
    assert_eq!(c.parts.len(), 1);
    let seats: Vec<(&str, &str, Option<&str>)> = c.parts[0].seats.iter().map(|s| (s.title.as_str(), s.console.as_str(), s.kerbal.as_ref().map(|k| k.name.as_str()))).collect();
    assert_eq!(seats, vec![("Pilot", "flight", Some("Jebediah Kerman")), ("Engineer", "engineering", None), ("", "", None)]);
    let jeb = c.parts[0].seats[0].kerbal.as_ref().unwrap();
    assert_eq!(jeb.r#trait, "Pilot");
}

#[test]
fn comms_says_where_authority_comes_from() {
    // CREW-7, CMD-8, CMD-5: a pilot at Flight Controls, else the primary
    // store, else a core with no store; "" for none.
    let cases: [(&str, &str, &str); 4] = [
        ("lander", "Jebediah Kerman", "pilot"),
        ("piloted", "Bob Kerman", "store"),
        ("tug", "Bob Kerman", "unlimited"),
        ("lander", "Bob Kerman", ""),
    ];
    for (craft, kerbal, source) in cases {
        let mut rig = Rig::new(&format!("source-{craft}-{source}"));
        let r = rig.launch(craft, &[kerbal]);
        assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
        let c = rig.subscribe_comms(r.vessel);
        assert_eq!(c.authority_source, source, "{craft} with {kerbal}");
        assert_eq!(c.authority, !source.is_empty(), "{craft} with {kerbal}");
    }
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
    // CMD-5: authority from a pilot at Flight Controls; the player's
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
    // CMD-5: only a kerbal who can fly gives authority from a seat.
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
    // CMD-5, CMD-10: a crewed part with no command (the cupola) seats kerbals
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
    // CREW-3, CREW-6: a kerbal stays in their seat, gaps and all.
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
fn a_crewed_pods_figures_burn_it_as_flown_whoever_is_aboard() {
    // STAGE-29: the figures burn the craft as flown; authority never
    // enters them. A pod with a scientist at Flight Controls and no core
    // has no authority (CMD-5), and its figures are a pilot's.
    let cat = catalog();
    let craft = cat.craft("pod-rocket").unwrap().clone();
    let (stages, _) = nova_server::preview::craft_stages(&cat, &craft, &[(0, 0)]).unwrap();
    assert!(stages[0].delta_v > 0.0, "{stages:?}");

    let mut rig = Rig::new("preview");
    let r = rig.launch("pod-rocket", &["Bob Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    assert_eq!(rig.core.world().vessels[&r.vessel].authority_source(&rig.core.world().roster, rig.core.world().ut), AuthoritySource::None);
    let unflown = nova_server::preview::vessel_stages(rig.core.world(), r.vessel);
    let mut rig = Rig::new("preview-pilot");
    let r = rig.launch("pod-rocket", &["Jebediah Kerman"]);
    let flown = nova_server::preview::vessel_stages(rig.core.world(), r.vessel);
    assert!(flown.stages[0].delta_v > 0.0);
    assert_eq!(unflown.stages, flown.stages, "who is aboard does not change the figures");
}

// ---- Choosing the crew at launch (CREW-2, CREW-14, CREW-15) -----------------------

/// A session on this file's catalogue with LAUNCH_SETUP subscribed and
/// `parts` built in the editor as the craft "Capsule": the document's ids.
fn dialog(name: &str, parts: &[(&str, Option<usize>)]) -> (common::session::Session, Vec<u32>) {
    dialog_by(name, parts, Rules::default())
}

/// [`dialog`] with the game's rules relaxed as `rules` says.
fn dialog_by(name: &str, parts: &[(&str, Option<usize>)], rules: Rules) -> (common::session::Session, Vec<u32>) {
    let mut s = common::session::Session::new_by(name, catalog(), rules);
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 79, topic: Some(tp::TopicRef { kind: TopicKind::LaunchSetup as i32, id: 0 }) }));
    let ids = common::session::build(&mut s, "Capsule", parts);
    (s, ids)
}

/// The editor's document as the draft's launcher; `crew` the player's
/// picks (part id, seat, name), or `None` for the server's pre-fill.
fn draft(crew: Option<&[(u32, u32, &str)]>) -> tp::LaunchDraft {
    tp::LaunchDraft {
        crew: crew.unwrap_or_default().iter().map(|&(part, seat, kerbal)| tp::SeatPick { slot: 0, part, seat, kerbal: kerbal.into() }).collect(),
        set_crew: crew.is_some(),
        ..Default::default()
    }
}

fn set_draft(s: &mut common::session::Session, crew: Option<&[(u32, u32, &str)]>) -> tp::LaunchSetup {
    s.ui(tp::command::Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft(crew)) }));
    last_setup(s)
}

fn launch_mission(s: &mut common::session::Session, crew: Option<&[(u32, u32, &str)]>) -> tp::CommandResult {
    s.ui_result(tp::command::Op::LaunchMission(tp::LaunchMission { draft: Some(draft(crew)) }))
}

/// The last LAUNCH_SETUP frame.
fn last_setup(s: &common::session::Session) -> tp::LaunchSetup {
    s.outs
        .iter()
        .rev()
        .flat_map(|o| o.topics.iter().rev())
        .flat_map(|(_, m)| m.events.iter().rev())
        .find_map(|e| match &e.kind {
            Some(Ev::Data(d)) => match &d.payload {
                Some(Payload::LaunchSetup(l)) => Some(l.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("a LAUNCH_SETUP frame")
}

/// Who the setup seats where, by (part, seat); empty seats left out.
fn seated(setup: &tp::LaunchSetup) -> BTreeMap<(u32, u32), String> {
    setup.seats.iter().filter(|r| !r.kerbal.is_empty()).map(|r| ((r.part, r.seat), r.kerbal.clone())).collect()
}

fn names(pairs: &[((u32, u32), &str)]) -> BTreeMap<(u32, u32), String> {
    pairs.iter().map(|(k, v)| (*k, v.to_string())).collect()
}

fn seat_title(s: &mut common::session::Session, part: u32, seat: u32, title: &str) {
    s.ui(tp::command::Op::SetSeatTitle(tp::SetSeatTitle { part, seat, title: title.into() }));
}

#[test]
fn the_dialog_prefills_titled_seats_by_trait() {
    // CREW-14, pre-fill: Pilot, Engineer, untitled in each pod; the
    // preset titles take the first kerbal of their trait in roster order.
    let (mut s, ids) = dialog("prefill", &[("pod", None), ("pod", Some(0))]);
    let setup = set_draft(&mut s, None);
    assert!(setup.launchable, "{}", setup.problem);
    assert_eq!(
        seated(&setup),
        names(&[((ids[0], 0), "Jebediah Kerman"), ((ids[0], 1), "Bill Kerman"), ((ids[1], 0), "Valentina Kerman")]),
        "the second pod's Engineer seat has no engineer left, and the untitled seats stay empty"
    );
    let row = setup.seats.iter().find(|r| (r.part, r.seat) == (ids[0], 0)).unwrap();
    assert_eq!((row.part_title.as_str(), row.title.as_str(), row.console.as_str(), row.payload.as_str(), row.slot), ("Mk1-3 Command Pod", "Pilot", "flight", "", 0));
    assert!(row.warnings.is_empty(), "{:?}", row.warnings);
    assert_eq!(setup.available.iter().map(|k| (k.name.as_str(), k.r#trait.as_str())).collect::<Vec<_>>(), [
        ("Jebediah Kerman", "Pilot"),
        ("Bill Kerman", "Engineer"),
        ("Bob Kerman", "Scientist"),
        ("Valentina Kerman", "Pilot")
    ]);
    // And it launches so.
    let r = launch_mission(&mut s, None);
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let w = s.core.world();
    assert_eq!(seats_of(w, w.active_vessel), vec![
        vec![Some("Jebediah Kerman".into()), Some("Bill Kerman".into()), None],
        vec![Some("Valentina Kerman".into()), None, None]
    ]);
}

#[test]
fn custom_titles_take_whoever_is_left() {
    // CREW-14: other titled seats get any kerbal left, in roster order.
    let (mut s, ids) = dialog("custom", &[("pod", None)]);
    seat_title(&mut s, ids[0], 2, "Commander");
    let setup = set_draft(&mut s, None);
    assert_eq!(seated(&setup), names(&[((ids[0], 0), "Jebediah Kerman"), ((ids[0], 1), "Bill Kerman"), ((ids[0], 2), "Bob Kerman")]));
}

#[test]
fn titled_seats_are_listed_first() {
    // CREW-14, rows: titled seats before untitled, each in part and seat order.
    let (mut s, ids) = dialog("order", &[("cabin", None), ("pod", Some(0))]);
    seat_title(&mut s, ids[0], 1, "Scientist");
    let setup = set_draft(&mut s, None);
    let rows: Vec<(u32, u32, &str)> = setup.seats.iter().map(|r| (r.part, r.seat, r.title.as_str())).collect();
    assert_eq!(rows, vec![(ids[0], 1, "Scientist"), (ids[1], 0, "Pilot"), (ids[1], 1, "Engineer"), (ids[0], 0, ""), (ids[1], 2, "")]);
    assert_eq!(seated(&setup)[&(ids[0], 1)], "Bob Kerman");
}

#[test]
fn a_mismatch_warns_and_still_launches() {
    // CREW-15, warnings never refuse; CMD-5: a scientist at Flight
    // Controls gives no authority.
    let (mut s, ids) = dialog("mismatch", &[("pod", None)]);
    let picks = [(ids[0], 0, "Bob Kerman")];
    let setup = set_draft(&mut s, Some(&picks));
    assert!(setup.launchable, "{}", setup.problem);
    assert_eq!(seated(&setup), names(&[((ids[0], 0), "Bob Kerman")]), "exactly the picks");
    let first = &setup.seats[0];
    assert_eq!((first.part, first.seat), (ids[0], 0));
    assert_eq!(first.warnings, vec![
        "Bob Kerman is a Scientist, not a Pilot".to_string(),
        "Bob Kerman cannot fly: this seat is the flight controls".to_string(),
        "Capsule has no pilot at its flight controls and no probe core: it cannot be flown".to_string(),
    ]);
    assert!(setup.seats[1..].iter().all(|r| r.warnings.is_empty()));

    let r = launch_mission(&mut s, Some(&picks));
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let w = s.core.world();
    let v = &w.vessels[&w.active_vessel];
    assert_eq!(seats_of(w, v.id), vec![vec![Some("Bob Kerman".into()), None, None]]);
    assert_eq!(v.authority_source(&w.roster, w.ut), AuthoritySource::None);
}

#[test]
fn launch_refuses_a_pick_who_is_no_longer_available() {
    // CREW-2, refusals: the draft names a kerbal who launched, then died,
    // after it was set up. The launcher is a craft file, its parts named
    // 1.. in file order.
    let (mut s, _) = dialog("gone", &[("pod", None)]);
    s.ui(tp::command::Op::SaveCraft(tp::SaveCraft { name: "Capsule".into() }));
    let file_draft = |kerbal: &str| tp::LaunchDraft {
        launcher: "Capsule".into(),
        crew: vec![tp::SeatPick { slot: 0, part: 1, seat: 0, kerbal: kerbal.into() }],
        set_crew: true,
        ..Default::default()
    };
    let mission = |s: &mut common::session::Session, kerbal: &str| s.ui_result(tp::command::Op::LaunchMission(tp::LaunchMission { draft: Some(file_draft(kerbal)) }));
    s.ui(tp::command::Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(file_draft("Jebediah Kerman")) }));
    let setup = last_setup(&s);
    assert!(setup.launchable, "{}", setup.problem);
    assert_eq!(seated(&setup), names(&[((1, 0), "Jebediah Kerman")]));

    // Jebediah goes up from a fixture, by the control channel.
    let lander = cp::LaunchSeatPick { slot: 0, part: 1, seat: 0, kerbal: "Jebediah Kerman".into() };
    let flying = s.command(cp::command::Op::Launch(cp::Launch { craft: "lander".into(), site: String::new(), crew: vec![lander] })).vessel;
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
    let setup = last_setup(&s);
    assert!(!setup.launchable);
    assert_eq!(setup.problem, "Jebediah Kerman is not available");
    assert_eq!(seated(&setup), names(&[((1, 0), "Jebediah Kerman")]), "shown as picked");
    let before = nova_server::save::encode(s.core.world());
    let r = mission(&mut s, "Jebediah Kerman");
    assert_eq!((r.status, r.message.as_str()), (tp::CommandStatus::Refused as i32, "Jebediah Kerman is not available"));
    assert_eq!(nova_server::save::encode(s.core.world()), before, "nothing launched");

    // He dies with his vessel.
    s.ui(tp::command::Op::TerminateVessel(tp::TerminateVessel { vessel: flying }));
    assert_eq!(s.core.world().roster.iter().find(|k| k.name == "Jebediah Kerman").unwrap().fate, Fate::Dead);
    let r = mission(&mut s, "Jebediah Kerman");
    assert_eq!((r.status, r.message.as_str()), (tp::CommandStatus::Refused as i32, "Jebediah Kerman is dead"));
    // And one who never was.
    let r = mission(&mut s, "Nobody Kerman");
    assert_eq!((r.status, r.message.as_str()), (tp::CommandStatus::Refused as i32, "there is no kerbal called Nobody Kerman"));
    assert!(s.core.world().vessels.is_empty(), "nothing launched");
}

#[test]
fn one_kerbal_in_two_seats_is_refused() {
    let (mut s, ids) = dialog("twice", &[("pod", None)]);
    let picks = [(ids[0], 0, "Jebediah Kerman"), (ids[0], 2, "Jebediah Kerman")];
    let setup = set_draft(&mut s, Some(&picks));
    assert!(!setup.launchable);
    assert_eq!(setup.problem, "Jebediah Kerman is in two seats");
    let r = launch_mission(&mut s, Some(&picks));
    assert_eq!((r.status, r.message.as_str()), (tp::CommandStatus::Refused as i32, "Jebediah Kerman is in two seats"));
    assert!(s.core.world().vessels.is_empty());
}

#[test]
fn an_empty_crew_launches_uncrewed() {
    let (mut s, _) = dialog("uncrewed", &[("pod", None)]);
    let setup = set_draft(&mut s, Some(&[]));
    assert!(setup.launchable, "{}", setup.problem);
    assert!(seated(&setup).is_empty());
    let r = launch_mission(&mut s, Some(&[]));
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let w = s.core.world();
    assert_eq!(w.vessels[&w.active_vessel].crew_count(), 0);
    assert_eq!(w.available_crew().len(), 4);
}

#[test]
fn control_launch_with_no_crew_uses_the_prefill() {
    // CREW-14: the control channel's Launch with no crew is the pre-fill;
    // with picks, exactly those, by document id.
    let (mut s, ids) = dialog("control", &[("pod", None)]);
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![] })).vessel;
    assert_eq!(seats_of(s.core.world(), v), vec![vec![Some("Jebediah Kerman".into()), Some("Bill Kerman".into()), None]]);

    let (mut s, _) = dialog("control-picked", &[("pod", None)]);
    let pick = cp::LaunchSeatPick { slot: 0, part: ids[0], seat: 2, kerbal: "Valentina Kerman".into() };
    let v = s.command(cp::command::Op::Launch(cp::Launch { craft: String::new(), site: "LaunchPad".into(), crew: vec![pick] })).vessel;
    assert_eq!(seats_of(s.core.world(), v), vec![vec![None, None, Some("Valentina Kerman".into())]]);
}

// ---- A kerbal's mass (crew.md CREW-16) --------------------------------------

/// What one kerbal weighs: Nova's data (`Crew/kerbal.toml`), never a number
/// of the tests'.
fn kerbal_kg() -> f64 {
    catalog().kerbal_mass_kg()
}

/// The mass each part was last given to KSP (`PartOutput.mass`), by part id.
fn sent_masses(outs: &[&Output]) -> BTreeMap<u32, f64> {
    let mut masses = BTreeMap::new();
    for out in outs {
        for (_, m) in &out.control {
            let parts: Vec<&cp::PartOutput> = match &m.kind {
                Some(cp::server_to_client::Kind::Reconcile(r)) => r.vessels.iter().flat_map(|v| &v.outputs).collect(),
                Some(cp::server_to_client::Kind::PartUpdates(f)) => f.vessels.iter().flat_map(|v| &v.parts).collect(),
                _ => Vec::new(),
            };
            for p in parts {
                if let Some(mass) = &p.mass {
                    masses.insert(p.part, mass.value);
                }
            }
        }
    }
    masses
}

/// A part's mass with nobody aboard: its definition's dry mass and what its
/// tanks hold.
fn empty_mass(w: &nova_server::world::World, part: &nova_server::world::Part) -> f64 {
    part.def().map_or(0.0, |d| d.dry_mass) + part.tanks.iter().map(|t| t.level.at(w.ut, t.capacity) * t.density).sum::<f64>()
}

#[test]
fn a_seated_kerbal_adds_their_mass_to_their_part() {
    // CREW-16: each seated kerbal adds a kerbal's mass to their part, and
    // so to the vessel, and to what KSP is sent.
    assert!(kerbal_kg() > 0.0);
    let mut rig = Rig::new("mass");
    let cmd = cp::client_to_server::Kind::Command(cp::Command {
        id: 500,
        op: Some(cp::command::Op::Launch(cp::Launch {
            craft: "capsule".into(),
            site: String::new(),
            crew: ["Jebediah Kerman", "Bill Kerman"]
                .iter()
                .enumerate()
                .map(|(seat, k)| cp::LaunchSeatPick { slot: 0, part: 1, seat: seat as u32, kerbal: k.to_string() })
                .collect(),
        })),
    });
    let out = rig.control(cmd);
    let w = rig.core.world();
    let v = &w.vessels[&w.active_vessel];
    let (pod, cabin) = (&v.parts[0], &v.parts[1]);
    assert_eq!(pod.crew.iter().flatten().count(), 2);
    let sent = sent_masses(&[&out]);
    assert!((sent[&pod.id] - (empty_mass(w, pod) + 2.0 * kerbal_kg())).abs() < 1e-9, "{sent:?}");
    assert!((sent[&cabin.id] - empty_mass(w, cabin)).abs() < 1e-9, "an empty seat weighs nothing");
    let empty: f64 = v.parts.iter().map(|p| empty_mass(w, p)).sum();
    assert!((w.vessel_mass(v.id) - (empty + 2.0 * kerbal_kg())).abs() < 1e-9);
}

#[test]
fn crew_mass_moves_with_the_part_at_staging() {
    // CREW-16, CREW-6: staging carries the pod away with its kerbal and
    // their mass; nothing is lost or made.
    let mut rig = Rig::new("mass-staged");
    let r = rig.launch("drop-pod", &["Jebediah Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let total = |w: &nova_server::world::World| w.vessels.keys().map(|id| w.vessel_mass(*id)).sum::<f64>();
    let before = total(rig.core.world());
    let pod = rig.core.world().vessels[&r.vessel].parts[2].id;
    assert_eq!(rig.command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    let w = rig.core.world();
    assert_eq!(w.vessels.len(), 2);
    assert!((total(w) - before).abs() < 1e-9, "conserved across the separation");
    let carried = w.find_part(pod).unwrap();
    let piece = &w.vessels[&carried];
    let empty: f64 = piece.parts.iter().map(|p| empty_mass(w, p)).sum();
    assert!((w.vessel_mass(carried) - (empty + kerbal_kg())).abs() < 1e-9, "the pod's kerbal went with it");
    let rest = &w.vessels[&r.vessel];
    let empty: f64 = rest.parts.iter().map(|p| empty_mass(w, p)).sum();
    assert!((w.vessel_mass(r.vessel) - empty).abs() < 1e-9, "and left nothing behind");
}

#[test]
fn a_dead_kerbals_mass_goes_with_the_part() {
    // CREW-5, CREW-16: the pod is destroyed and its kerbal dies with it;
    // their mass leaves the vessel with the part.
    let mut rig = Rig::new("mass-dead");
    let r = rig.launch("tug", &["Jebediah Kerman"]);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let pod = rig.core.world().vessels[&r.vessel].parts[1].id;
    rig.tick_to(rig.core.world().ut + 0.02);
    rig.core.destroy_parts_for_test(r.vessel, &[pod]);
    let w = rig.core.world();
    assert!(w.find_part(pod).is_none());
    assert_eq!(w.roster.iter().find(|k| k.name == "Jebediah Kerman").unwrap().fate, Fate::Dead);
    let v = &w.vessels[&r.vessel];
    let empty: f64 = v.parts.iter().map(|p| empty_mass(w, p)).sum();
    assert!((w.vessel_mass(r.vessel) - empty).abs() < 1e-9);
}

#[test]
fn the_editors_figures_count_a_kerbal_in_every_titled_seat() {
    // CREW-16, STAGE-29: the editor's preview seats the planned crew, a
    // kerbal in every titled seat (the pod's Pilot and Engineer; its
    // untitled seat stays empty).
    let (mut s, ids) = dialog("mass-editor", &[("pod", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    common::session::subscribe_craft(&mut s);
    let crewed = common::session::last_craft(&s);
    let start = |c: &tp::EditorCraft| c.stages.iter().find_map(|st| st.preview.as_ref().filter(|p| p.start_mass > 0.0).map(|p| p.start_mass)).unwrap();
    assert!(crewed.stages.iter().any(|st| st.preview.as_ref().is_some_and(|p| p.delta_v > 0.0)), "a titled Flight Controls seat flies it");
    seat_title(&mut s, ids[0], 0, "");
    seat_title(&mut s, ids[0], 1, "");
    let uncrewed = common::session::last_craft(&s);
    assert!((start(&crewed) - start(&uncrewed) - 2.0 * kerbal_kg()).abs() < 1e-6, "{} {}", start(&crewed), start(&uncrewed));
}

#[test]
fn the_launch_dialogs_figures_count_the_crew_picked() {
    // CREW-16: LAUNCH_SETUP's mass and stage figures seat the draft's crew.
    let (mut s, ids) = dialog("mass-dialog", &[("pod", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    let none = set_draft(&mut s, Some(&[]));
    let one = set_draft(&mut s, Some(&[(ids[0], 0, "Jebediah Kerman")]));
    let prefill = set_draft(&mut s, None);
    assert!((one.mass - none.mass - kerbal_kg()).abs() < 1e-6, "{} {}", one.mass, none.mass);
    assert!((prefill.mass - none.mass - 2.0 * kerbal_kg()).abs() < 1e-6, "{} {}", prefill.mass, none.mass);
    let first = |l: &tp::LaunchSetup| l.stages.iter().find_map(|st| st.preview.as_ref().filter(|p| p.start_mass > 0.0).map(|p| p.start_mass)).unwrap();
    assert!((first(&one) - first(&none) - kerbal_kg()).abs() < 1e-6);
}

/// The first stage that burns, from an EDITOR_CRAFT or LAUNCH_SETUP's stages.
fn burning(stages: &[tp::CraftStage]) -> tp::StagePreview {
    stages.iter().find_map(|st| st.preview.clone().filter(|p| p.start_mass > 0.0)).expect("a stage with figures")
}

#[test]
fn stage_29_an_untitled_flight_seat_previews_the_craft_as_flown() {
    // STAGE-29: authority never enters the editor's figures. With the
    // pod's Flight Controls seat untitled nobody planned can fly it, and
    // its figures are the flown craft's less one kerbal's mass (CREW-16).
    let (mut s, ids) = dialog("flown-editor", &[("pod", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    common::session::subscribe_craft(&mut s);
    let titled = burning(&common::session::last_craft(&s).stages);
    seat_title(&mut s, ids[0], 0, "");
    let untitled = burning(&common::session::last_craft(&s).stages);
    assert!(titled.delta_v > 0.0, "{titled:?}");
    assert!((titled.start_mass - untitled.start_mass - kerbal_kg()).abs() < 1e-6, "{titled:?} {untitled:?}");
    assert!((titled.end_mass - untitled.end_mass - kerbal_kg()).abs() < 1e-6, "{titled:?} {untitled:?}");
    // The same burn on 45 kg less: the same exhaust velocity, more delta-v.
    let exhaust = titled.delta_v / (titled.start_mass / titled.end_mass).ln();
    let expected = exhaust * (untitled.start_mass / untitled.end_mass).ln();
    assert!(untitled.delta_v > titled.delta_v);
    assert!((untitled.delta_v - expected).abs() < 1e-3 * expected, "{} against {expected}", untitled.delta_v);
    assert_eq!(untitled.thrust, titled.thrust);
}

#[test]
fn stage_29_the_launch_dialogs_figures_with_nobody_at_the_controls() {
    // STAGE-29: the Launch dialog's figures burn the vehicle as flown,
    // with the crew chosen: none here, so no authority, and still thrust.
    let (mut s, _) = dialog("flown-dialog", &[("pod", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    let empty = set_draft(&mut s, Some(&[]));
    let first = burning(&empty.stages);
    assert!(first.delta_v > 0.0 && first.twr > 0.0, "{first:?}");
}

#[test]
fn stage_29_a_vessel_with_no_authority_has_figures_and_its_engine_no_throttle() {
    // STAGE-29: VESSEL_STAGING burns the vessel as flown. CMD-5, ENG-12:
    // in flight the empty pod's engine still takes no throttle.
    let (mut s, _) = dialog("flown-flight", &[("pod", None), ("boosterTank", Some(0)), ("boosterEngine", Some(1))]);
    let r = launch_mission(&mut s, Some(&[]));
    assert_eq!(r.status, tp::CommandStatus::Ok as i32, "{}", r.message);
    let v = s.core.world().active_vessel;
    assert_eq!(s.core.world().vessels[&v].crew_count(), 0);
    s.topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub: 90, topic: Some(tp::TopicRef { kind: TopicKind::VesselStaging as i32, id: v }) }));
    let staging = s
        .outs
        .iter()
        .rev()
        .flat_map(|o| o.topics.iter().rev())
        .flat_map(|(_, m)| m.events.iter().rev())
        .find_map(|e| match &e.kind {
            Some(Ev::Data(d)) => match &d.payload {
                Some(Payload::Staging(st)) if st.vessel == v => Some(st.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("a VESSEL_STAGING frame");
    let first = burning(&staging.stages);
    assert!(first.delta_v > 0.0, "{staging:?}");

    assert_eq!(s.command(cp::command::Op::Stage(cp::Stage {})).status, cp::Status::Ok as i32);
    let ut = s.core.world().ut;
    let sample = common::controls(&s.core, [0.0; 6], 1.0);
    s.feed(sample);
    s.tick_to(ut + 0.02);
    let w = s.core.world();
    let vessel = &w.vessels[&v];
    assert_eq!(vessel.throttle, 1.0, "KSP's throttle is open");
    let engine = vessel.parts.iter().find(|p| p.def().is_some_and(|d| d.engine.is_some())).unwrap();
    assert!(engine.ignited);
    assert_eq!(nova_server::world::engine_demand(vessel, engine, &w.roster, w.ut), 0.0);
}

// ---- Immortal crew (`--debug`, the exception to CREW-5) ---------------------------

const JEB: &str = "Jebediah Kerman";

/// The two ways a game is played: by the real rules, and with crew immortal.
fn both_rules() -> [(&'static str, Rules); 2] {
    [("mortal", Rules::default()), ("immortal", Rules { immortal_crew: true })]
}

fn fate(s: &common::session::Session, name: &str) -> Fate {
    s.core.world().roster.iter().find(|k| k.name == name).expect("in the roster").fate
}

fn is_available(s: &common::session::Session, name: &str) -> bool {
    s.core.world().available_crew().iter().any(|k| k.name == name)
}

/// Jebediah alone on the pad in the fixture's pod, through the control channel:
/// the vessel.
fn launch_jeb(s: &mut common::session::Session) -> u32 {
    let crew = vec![cp::LaunchSeatPick { slot: 0, part: 1, seat: 0, kerbal: JEB.into() }];
    s.command(cp::command::Op::Launch(cp::Launch { craft: "crewed".into(), site: String::new(), crew })).vessel
}

/// Every way a kerbal is lost, done to the vessel Jebediah is in.
type Loss = fn(&mut common::session::Session, u32);

fn losses() -> [(&'static str, Loss); 4] {
    [
        // His part destroyed, as the physics does in a crash.
        ("crash", |s, v| {
            let pod = s.core.world().vessels[&v].root();
            s.core.destroy_parts_for_test(v, &[pod]);
        }),
        // KSP found the vessel below its terrain.
        ("below", |s, v| {
            while !s.core.physics().holds(v) {
                let ut = s.core.ut() + 0.1;
                assert!(ut < 10.0, "the physics never took the vessel");
                s.tick_to(ut);
            }
            s.command(cp::command::Op::BelowTerrain(cp::BelowTerrain { vessel: v }));
        }),
        ("terminated", |s, v| s.ui(tp::command::Op::TerminateVessel(tp::TerminateVessel { vessel: v }))),
        // On rails, its orbit reaching the ground.
        ("rails", |s, v| {
            let mut k = s.core.world().vessels[&v].kinematics;
            k.position = [900_000.0, 0.0, 0.0];
            k.velocity = [0.0, 1_500.0, 0.0];
            k.situation = nova_server::world::Situation::Flying;
            s.core.set_motion_for_test(v, k);
            s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
            let end = s.core.world().vessels[&v].trajectory.patches[0].end;
            s.command(cp::command::Op::SetWarp(cp::SetWarp { rate: 1_000.0 }));
            s.tick_to(end + 100.0);
        }),
    ]
}

#[test]
fn crew_5_a_lost_kerbal_dies_or_with_immortal_crew_is_available_at_once() {
    for (kind, rules) in both_rules() {
        for (how, lose) in losses() {
            let case = format!("{kind}-{how}");
            let mut s = common::session::Session::new_by(&case, catalog(), rules);
            let v = launch_jeb(&mut s);
            assert!(!is_available(&s, JEB), "{case}: he flies");
            lose(&mut s, v);
            assert!(!s.core.world().vessels.contains_key(&v), "{case}: the vessel has ended");
            assert_eq!(fate(&s, JEB), if rules.immortal_crew { Fate::Alive } else { Fate::Dead }, "{case}");
            assert_eq!(is_available(&s, JEB), rules.immortal_crew, "{case}: CREW-4");
            // Those who were not aboard are as they were.
            assert_eq!(s.core.world().roster.iter().filter(|k| k.fate == Fate::Alive).count(), if rules.immortal_crew { 4 } else { 3 }, "{case}");
        }
    }
}

#[test]
fn crew_4_a_recovered_vessels_kerbals_are_available_by_either_rules() {
    for (kind, rules) in both_rules() {
        let mut s = common::session::Session::new_by(&format!("{kind}-recovered"), catalog(), rules);
        let v = launch_jeb(&mut s);
        s.command(cp::command::Op::Recover(cp::Recover { vessel: v }));
        assert!(is_available(&s, JEB), "{kind}");
    }
}

#[test]
fn with_immortal_crew_a_crashs_kerbal_can_be_picked_and_launched_again_at_once() {
    // CREW-2, CREW-14: LAUNCH_SETUP, what KSP is told, and the next launch.
    let (mut s, ids) = dialog_by("immortal-again", &[("pod", None)], Rules { immortal_crew: true });
    let picks = [(ids[0], 0, JEB)];
    set_draft(&mut s, Some(&picks));
    let v = launch_jeb(&mut s);
    let pod = s.core.world().vessels[&v].root();
    let told = |s: &common::session::Session| {
        s.outs.iter().flat_map(|o| &o.control).filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Reconcile(r)) => Some(r.clone()),
            _ => None,
        }).last().expect("a desired world")
    };
    let state = |r: &cp::Reconcile| r.crew.iter().find(|k| k.name == JEB).map(|k| (k.state, k.assigned_vessel_id));
    assert_eq!(state(&told(&s)), Some((1, v)), "KSP is told he flies");
    s.core.destroy_parts_for_test(v, &[pod]);
    let ut = s.core.ut() + 0.1;
    s.tick_to(ut);
    let setup = last_setup(&s);
    assert!(setup.launchable, "{}", setup.problem);
    assert!(setup.available.iter().any(|k| k.name == JEB), "the dialog offers him: {:?}", setup.available);
    s.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
    assert_eq!(state(&told(&s)), Some((0, 0)), "KSP is told he is available");

    let again = launch_jeb(&mut s);
    assert_eq!(seats_of(s.core.world(), again), vec![vec![Some(JEB.to_string()), None]]);
    assert_eq!(state(&told(&s)), Some((1, again)));
}

#[test]
fn the_dead_live_again_when_a_world_is_loaded_with_immortal_crew_only() {
    for (kind, rules) in both_rules() {
        // A game in which Jebediah died by the real rules, saved.
        let mut s = common::session::Session::new(&format!("{kind}-dead"), catalog());
        let v = launch_jeb(&mut s);
        s.ui(tp::command::Op::TerminateVessel(tp::TerminateVessel { vessel: v }));
        assert_eq!(fate(&s, JEB), Fate::Dead);
        let bytes = nova_server::save::encode(s.core.world());

        let mut s = common::session::Session::new_by(&format!("{kind}-loads"), catalog(), rules);
        let saves = common::session::saves_dir(&s);
        std::fs::create_dir_all(&saves).unwrap();
        for name in ["quicksave", "old"] {
            std::fs::write(saves.join(format!("{name}.nvs")), &bytes).unwrap();
        }
        let expected = if rules.immortal_crew { Fate::Alive } else { Fate::Dead };
        s.command(cp::command::Op::LoadGame(cp::LoadGame { name: "old".into() }));
        assert_eq!((fate(&s, JEB), is_available(&s, JEB)), (expected, rules.immortal_crew), "{kind}: a load");
        s.command(cp::command::Op::Quickload(cp::Quickload {}));
        assert_eq!((fate(&s, JEB), is_available(&s, JEB)), (expected, rules.immortal_crew), "{kind}: a quickload");
        assert_eq!(s.core.world().roster.len(), 4, "{kind}: nobody new");
    }
}

#[test]
fn a_revert_after_a_crash_seats_its_kerbal_again_with_immortal_crew() {
    // CREW-3: he is in his seat, and in no other place.
    for to_editor in [false, true] {
        let mut s = common::session::Session::new_by(&format!("immortal-revert-{to_editor}"), catalog(), Rules { immortal_crew: true });
        let v = launch_jeb(&mut s);
        let pod = s.core.world().vessels[&v].root();
        s.core.destroy_parts_for_test(v, &[pod]);
        assert!(is_available(&s, JEB));
        if to_editor {
            s.command(cp::command::Op::RevertToEditor(cp::RevertToEditor {}));
            assert!(is_available(&s, JEB));
        } else {
            s.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
            assert_eq!(seats_of(s.core.world(), v), vec![vec![Some(JEB.to_string()), None]]);
            assert!(!is_available(&s, JEB), "he flies");
        }
    }
}

#[test]
fn a_game_saved_with_immortal_crew_is_an_ordinary_save() {
    // CREW-6: loaded by the real rules, everyone is where they were, and
    // mortal.
    let mut s = common::session::Session::new_by("immortal-saved", catalog(), Rules { immortal_crew: true });
    let v = launch_jeb(&mut s);
    s.ui(tp::command::Op::TerminateVessel(tp::TerminateVessel { vessel: v }));
    let v = launch_jeb(&mut s);
    let bytes = nova_server::save::encode(s.core.world());
    let roster = s.core.world().roster.clone();

    let mut s = common::session::Session::new("mortal-resumes", catalog());
    let saves = common::session::saves_dir(&s);
    std::fs::create_dir_all(&saves).unwrap();
    std::fs::write(saves.join("old.nvs"), &bytes).unwrap();
    s.command(cp::command::Op::LoadGame(cp::LoadGame { name: "old".into() }));
    assert_eq!(s.core.world().roster, roster);
    assert_eq!(seats_of(s.core.world(), v), vec![vec![Some(JEB.to_string()), None]]);
    s.ui(tp::command::Op::TerminateVessel(tp::TerminateVessel { vessel: v }));
    assert_eq!(fate(&s, JEB), Fate::Dead);
}
