//! The space programme's kerbals, through both channels with the core
//! in-process (specs/design/crew.md): the roster a game starts with, who a
//! launch seats, who is aboard on VESSEL_CREW and VESSELS, and what becomes
//! of them.

use std::path::PathBuf;
use std::sync::Arc;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::catalog::{Catalog, Console, CraftDef, CraftPart, PartDef, SeatDef};
use nova_server::core::{Config, Core, Input, Output};
use nova_server::world::Fate;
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
            })
            .collect(),
    };
    c.insert_craft_for_test(craft("capsule", &["pod", "cabin"]));
    c.insert_craft_for_test(craft("lander", &["pod"]));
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
    let seats = |w: &nova_server::world::World| -> Vec<Vec<String>> { w.vessels[&r.vessel].parts.iter().map(|p| p.crew.clone()).collect() };
    assert_eq!(seats(&back), seats(&w));
}
