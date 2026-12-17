//! The simulation core driven directly, with no sockets and no clock:
//! determinism, and structural events that the point-mass stand-in cannot
//! produce (docking, a part destroyed mid-tree, rails).

use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::core::{Config, Core, Input, Output};
use tp::server_event::Kind as Ev;
use tp::TopicKind;

const KSP: u64 = 1;
const UI: u64 = 2;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-core-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn core(name: &str) -> Core {
    Core::new(Config {
        data_dir: data_dir(name),
        dev: false,
            dev_commands: true,
        token: "t".into(),
        build: "b".into(),
        instance: "i".into(),
        topics_url: "ws://x/topics".into(),
        log_path: String::new(),
    })
}

fn control(kind: cp::client_to_server::Kind) -> Input {
    Input::Control(KSP, cp::ClientToServer { kind: Some(kind) })
}

fn command(id: u32, op: cp::command::Op) -> Input {
    control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }))
}

fn topic(kind: tp::client_message::Kind) -> Input {
    Input::Topic(UI, tp::ClientMessage { kind: Some(kind) })
}

fn subscribe(sub: u32, kind: TopicKind, id: u32) -> Input {
    topic(tp::client_message::Kind::Subscribe(tp::Subscribe { sub, topic: Some(tp::TopicRef { kind: kind as i32, id }) }))
}

fn frame(seq: u64, epoch: u32, ut: f64, events: Vec<cp::event::Kind>) -> Input {
    control(cp::client_to_server::Kind::Frame(cp::FrameInput {
        seq,
        epoch,
        ut,
        warp_rate: 1.0,
        events: events.into_iter().map(|k| cp::Event { kind: Some(k) }).collect(),
        ..Default::default()
    }))
}

/// Both clients connected, a new game, and the given crafts launched.
/// Returns the core, the outputs so far and the vessel ids.
fn session(name: &str, crafts: &[&str]) -> (Core, Vec<Output>, Vec<u32>) {
    let mut c = core(name);
    let mut outs = Vec::new();
    let mut now = 0.0;
    let mut feed = |c: &mut Core, input: Input| {
        now += 0.001;
        c.handle(now, input)
    };
    outs.push(feed(&mut c, Input::ControlOpened(KSP)));
    outs.push(feed(
        &mut c,
        control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() })),
    ));
    outs.push(feed(&mut c, Input::TopicOpened(UI)));
    outs.push(feed(
        &mut c,
        topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() })),
    ));
    outs.push(feed(&mut c, command(1, cp::command::Op::NewGame(cp::NewGame::default()))));
    let mut vessels = Vec::new();
    for (i, craft) in crafts.iter().enumerate() {
        let out = feed(
            &mut c,
            command(10 + i as u32, cp::command::Op::Launch(cp::Launch { craft: craft.to_string(), ..Default::default() })),
        );
        let id = out
            .control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.vessel),
                _ => None,
            })
            .expect("launch result");
        vessels.push(id);
        outs.push(out);
    }
    (c, outs, vessels)
}

fn topic_events(out: &Output) -> Vec<&tp::ServerEvent> {
    out.topics.iter().flat_map(|(_, m)| &m.events).collect()
}

fn frame_output(out: &Output) -> &cp::FrameOutput {
    out.control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Frame(f)) => Some(f),
            _ => None,
        })
        .expect("a FrameOutput")
}

/// Everything a run of the core sent, as comparable text.
fn transcript(outs: &[Output]) -> String {
    outs.iter().map(|o| format!("{:?}\n{:?}\n{:?}\n{:?}\n", o.control, o.topics, o.close_control, o.close_topics)).collect()
}

fn scripted_run(name: &str) -> String {
    let (mut c, mut outs, v) = session(name, &["two-stage", "probe"]);
    let v = v[0];
    let mut now = 1.0;
    let mut feed = |c: &mut Core, input: Input| {
        now += 0.0137;
        c.handle(now, input)
    };
    outs.push(feed(&mut c, subscribe(1, TopicKind::Clock, 0)));
    outs.push(feed(&mut c, subscribe(2, TopicKind::VesselTanks, v)));
    outs.push(feed(&mut c, command(20, cp::command::Op::SwitchTo(cp::SwitchTo { vessel: v }))));
    outs.push(feed(&mut c, command(21, cp::command::Op::Stage(cp::Stage {}))));
    let mut input = cp::FrameInput { seq: 1, epoch: 2, ut: 0.02, warp_rate: 1.0, ..Default::default() };
    input.controls = Some(cp::Controls { vessel: v, throttle: 0.8, ..Default::default() });
    outs.push(feed(&mut c, control(cp::client_to_server::Kind::Frame(input))));
    for i in 2..400u64 {
        outs.push(feed(&mut c, frame(i, 2, 0.37 * i as f64, vec![])));
    }
    outs.push(feed(&mut c, command(22, cp::command::Op::Quicksave(cp::Quicksave {}))));
    let mut input = cp::FrameInput { seq: 400, epoch: 2, ut: 150.0, warp_rate: 1.0, ..Default::default() };
    input.snapshots = vec![cp::Snapshot { id: 1, vessels: vec![] }];
    outs.push(feed(&mut c, control(cp::client_to_server::Kind::Frame(input))));
    outs.push(feed(&mut c, frame(401, 2, 160.0, vec![])));
    outs.push(feed(&mut c, command(23, cp::command::Op::Quickload(cp::Quickload {}))));
    outs.push(feed(&mut c, frame(402, 3, 150.0, vec![])));
    outs.push(feed(&mut c, command(24, cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}))));
    outs.push(feed(&mut c, frame(403, 4, 0.0, vec![])));
    transcript(&outs)
}

#[test]
fn the_core_is_deterministic() {
    let a = scripted_run("det-a");
    let b = scripted_run("det-b");
    assert!(a.len() > 10_000, "the run did something");
    assert!(a.contains("Reconcile") && a.contains("stale: false") && a.contains("epoch: 4"));
    assert_eq!(a, b, "same inputs at the same times, same outputs");
}

#[test]
fn docking_merges_into_the_first_vessel_and_every_topic_of_the_other_goes_absent_with_a_successor() {
    let (mut c, _, v) = session("dock", &["two-stage", "probe"]);
    let (a, b) = (v[0], v[1]);
    assert_eq!(c.world().active_vessel, b, "the last launch is active");
    let port_a = c.world().vessels[&a].parts[3].id; // the mono tank
    let port_b = c.world().vessels[&b].root();
    c.handle(2.0, subscribe(1, TopicKind::Session, 0));
    c.handle(2.0, subscribe(2, TopicKind::Vessels, 0));
    c.handle(2.0, subscribe(3, TopicKind::VesselStructure, a));
    c.handle(2.0, subscribe(4, TopicKind::VesselStructure, b));
    c.handle(2.0, subscribe(5, TopicKind::VesselTanks, b));
    c.handle(2.0, subscribe(6, TopicKind::VesselTanks, a));
    let mass_before: f64 = c.world().vessels.values().map(|x| x.mass(1.0, 0.0)).sum();

    let out = c.handle(
        2.1,
        frame(1, c.epoch(), 1.0, vec![cp::event::Kind::VesselsDocked(cp::VesselsDocked { a, port_a, b, port_b })]),
    );
    let f = frame_output(&out);
    assert_eq!(f.event_results[0].status, cp::Status::Ok as i32);
    assert_eq!(f.event_results[0].vessels.len(), 1);
    assert_eq!(f.event_results[0].vessels[0].vessel, a, "the survivor");
    assert_eq!(f.event_results[0].vessels[0].parts.len(), 9);
    // The client is owed the merged vessel's outputs in full.
    assert!(f.vessels.iter().any(|o| o.vessel == a && o.full && o.parts.len() == 9));

    let world = c.world();
    assert_eq!(world.vessels.len(), 1);
    assert_eq!(world.active_vessel, a, "the active vessel was absorbed: its successor is active");
    assert_eq!(world.vessels[&a].part(port_b).unwrap().parent, port_a);
    assert!((world.vessels[&a].mass(1.0, 0.0) - mass_before).abs() < 1e-9, "docking conserves mass");

    // One message; §7's row for "Vessels docked".
    assert_eq!(out.topics.len(), 1);
    let events = topic_events(&out);
    let mut seen = std::collections::BTreeMap::new();
    for e in &events {
        match &e.kind {
            Some(Ev::Data(d)) => {
                seen.insert(d.sub, if d.delta { "delta" } else { "full" });
                if let Some(tp::topic_data::Payload::Vessels(list)) = &d.payload {
                    assert_eq!(list.removed, vec![b]);
                }
                if let Some(tp::topic_data::Payload::Session(s)) = &d.payload {
                    assert_eq!(s.active_vessel, a);
                }
                if let Some(tp::topic_data::Payload::Structure(s)) = &d.payload {
                    assert_eq!((s.vessel, s.revision, s.parts.len()), (a, 2, 9));
                }
            }
            Some(Ev::Absent(x)) => {
                assert_eq!((x.reason, x.successor), (tp::AbsentReason::Merged as i32, a));
                seen.insert(x.sub, "absent");
            }
            _ => {}
        }
    }
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        vec![(1, "full"), (2, "delta"), (3, "full"), (4, "absent"), (5, "absent")],
        "the probe has no tanks, so vessel a's tank topic has nothing to add"
    );
}

#[test]
fn a_part_destroyed_mid_tree_is_reported_with_where_everything_beyond_it_went() {
    let (mut c, _, v) = session("destroy", &["two-stage"]);
    let v = v[0];
    let ids = c.world().vessels[&v].part_ids();
    c.handle(2.0, subscribe(1, TopicKind::Vessels, 0));
    c.handle(2.0, subscribe(2, TopicKind::VesselTanks, v));
    c.handle(2.0, subscribe(3, TopicKind::VesselStructure, v));
    // The cryo tank goes: the mono tank, and the engine with the whole
    // booster, were attached to it. Said on its own, that leaves the server
    // to decide what the pieces are; it does not.
    let before = c.world().clone();
    let out = c.handle(
        2.1,
        frame(1, c.epoch(), 1.0, vec![cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: ids[2] })]),
    );
    let r = &frame_output(&out).event_results[0];
    assert_eq!(r.status, cp::Status::InvalidArgument as i32);
    assert!(r.message.contains("still has part") && r.vessels.is_empty(), "{}", r.message);
    assert_eq!(without_frame_state(&c.world().vessels), without_frame_state(&before.vessels), "refused whole");
    assert!(topic_events(&out).iter().all(|e| !matches!(&e.kind, Some(Ev::Data(_)))), "and nothing is published");

    // The client says where each piece went, then that the part is gone.
    let out = c.handle(
        2.2,
        frame(
            2,
            c.epoch(),
            1.0,
            vec![
                cp::event::Kind::VesselSplit(cp::VesselSplit {
                    vessel: v,
                    new_vessels: vec![
                        cp::PartSet { parts: vec![ids[3]], kinematics: None },
                        cp::PartSet { parts: ids[4..].to_vec(), kinematics: None },
                    ],
                }),
                cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: ids[2] }),
            ],
        ),
    );
    let results = &frame_output(&out).event_results;
    assert!(results.iter().all(|r| r.status == cp::Status::Ok as i32), "{results:?}");
    let r = &results[0];
    assert_eq!(r.vessels.len(), 3, "the original, then one per set, as listed");
    assert_eq!(r.vessels[0].vessel, v);
    assert_eq!(r.vessels[0].parts, vec![ids[0], ids[1], ids[2]]);
    assert_eq!(r.vessels[1].parts, vec![ids[3]]);
    assert_eq!(r.vessels[2].parts, ids[4..].to_vec());
    let after = &results[1];
    assert_eq!(after.vessels.len(), 1, "a destroyed part makes no vessel");
    assert_eq!((after.vessels[0].vessel, after.vessels[0].parts.clone()), (v, vec![ids[0], ids[1]]));
    assert_ne!(after.vessels[0].structure_hash, r.vessels[0].structure_hash);
    let mut all: Vec<u32> = after.vessels.iter().chain(&r.vessels[1..]).flat_map(|x| x.parts.clone()).collect();
    all.push(ids[2]);
    all.sort();
    assert_eq!(all, ids, "every part is accounted for exactly once");
    for identity in &r.vessels {
        assert_eq!(identity.structure_hash.len(), 32);
    }
    assert_eq!(c.world().vessels.len(), 3);

    let events = topic_events(&out);
    let tanks_removed = events.iter().find_map(|e| match &e.kind {
        Some(Ev::Data(d)) if d.sub == 2 => match &d.payload {
            Some(tp::topic_data::Payload::Tanks(t)) => Some(t.removed.clone()),
            _ => None,
        },
        _ => None,
    });
    // Every departed part is listed, with or without tanks: removing a key
    // that is not there does nothing.
    let mut tanks_removed = tanks_removed.expect("a tanks delta");
    tanks_removed.sort_unstable();
    assert_eq!(tanks_removed, ids[2..].to_vec(), "departed parts leave the tanks topic");
    let added = events.iter().find_map(|e| match &e.kind {
        Some(Ev::Data(d)) if d.sub == 1 => match &d.payload {
            Some(tp::topic_data::Payload::Vessels(l)) => Some(l.vessels.iter().map(|x| x.id).collect::<Vec<_>>()),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(added, Some(vec![r.vessels[1].vessel, r.vessels[2].vessel]));
}

#[test]
fn going_on_rails_hands_the_trajectory_to_the_server_which_answers_with_the_orbit() {
    let (mut c, _, v) = session("rails", &["probe"]);
    let v = v[0];
    // A circular equatorial orbit at 100 km.
    let r = 700_000.0;
    let speed = (3.5316e12_f64 / r).sqrt();
    let kinematics = cp::Kinematics {
        body: 1,
        position: Some(cp::Vec3d { x: r, y: 0.0, z: 0.0 }),
        velocity: Some(cp::Vec3d { x: 0.0, y: speed, z: 0.0 }),
        situation: cp::Situation::Orbiting as i32,
        ..Default::default()
    };
    let out = c.handle(
        2.0,
        frame(1, c.epoch(), 100.0, vec![cp::event::Kind::OnRails(cp::OnRails { vessel: v, kinematics: Some(kinematics), ..Default::default() })]),
    );
    assert_eq!(frame_output(&out).event_results[0].status, cp::Status::Ok as i32);
    let set = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SetOrbit(s)) => Some(*s),
            _ => None,
        })
        .expect("SetOrbit");
    let orbit = set.orbit.unwrap();
    assert_eq!((set.vessel, orbit.body, orbit.epoch), (v, 1, 100.0));
    assert!((orbit.semi_major_axis - r).abs() < 1e-3 && orbit.eccentricity < 1e-9 && orbit.inclination < 1e-12);
    assert!(c.world().vessels[&v].orbit.is_some());

    // The orbit is part of the world: it is in a save and in a ghost.
    let out = c.handle(2.1, command(30, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })));
    let reconcile = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Reconcile(r)) => Some(r.clone()),
            _ => None,
        })
        .expect("Reconcile");
    assert!(reconcile.vessels.is_empty());
    assert_eq!(reconcile.ghosts[0].orbit, Some(orbit));
    let restored = nova_server::save::decode(&nova_server::save::encode(c.world())).unwrap();
    assert_eq!(restored.vessels[&v].orbit, c.world().vessels[&v].orbit);

    let out = c.handle(2.2, frame(2, c.epoch(), 101.0, vec![cp::event::Kind::OffRails(cp::OffRails { vessel: v })]));
    assert_eq!(frame_output(&out).event_results[0].status, cp::Status::Ok as i32);
    assert!(c.world().vessels[&v].orbit.is_none());
}

#[test]
fn a_frame_claiming_an_impossible_time_is_answered_and_not_followed() {
    let (mut c, _, v) = session("time", &["two-stage"]);
    let v = v[0];
    let epoch = c.epoch();
    c.handle(2.0, frame(1, epoch, 5.0, vec![]));
    let lh2 = c.world().vessels[&v].parts[2].tanks[0].level;
    for (seq, ut) in [(2, f64::NAN), (3, f64::INFINITY), (4, 1.0e300), (5, -4.0), (6, 4.0)] {
        let out = c.handle(2.0 + seq as f64, frame(seq, epoch, ut, vec![]));
        let f = frame_output(&out);
        assert_eq!((f.seq, f.stale, f.simulated_through_ut), (seq, false, 5.0), "UT {ut}");
        assert_eq!(c.world().ut, 5.0);
        assert_eq!(c.world().vessels[&v].parts[2].tanks[0].level, lh2);
    }
    // And time goes on from where it was.
    let out = c.handle(9.0, frame(7, epoch, 6.0, vec![]));
    assert_eq!(frame_output(&out).simulated_through_ut, 6.0);
}

#[test]
fn an_editor_action_with_no_ksp_to_carry_it_out_is_unavailable() {
    let (mut c, _, _) = session("editor-action-no-ksp", &[]);
    let out = c.handle(1.0, command(2, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 })));
    assert!(out.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Result(r)) if r.status == cp::Status::Ok as i32)));
    c.handle(1.1, Input::ControlClosed(KSP));
    let action = tp::EditorAction { kind: tp::EditorActionKind::Tool as i32, arg: 1, part: String::new() };
    let out = c.handle(1.2, topic(tp::client_message::Kind::Command(tp::Command { id: 7, op: Some(tp::command::Op::EditorAction(action)) })));
    let result = topic_events(&out)
        .into_iter()
        .find_map(|e| match &e.kind {
            Some(Ev::Result(r)) => Some(r.clone()),
            _ => None,
        })
        .expect("a result");
    assert_eq!(result.status, tp::CommandStatus::Unavailable as i32);
    assert_eq!(result.message, "KSP is not connected");
    assert!(out.control.is_empty(), "nothing is sent to a client that is not there");
}

#[test]
fn persistent_save_auto_saves_and_resumes_from_main_menu() {
    let dir = data_dir("persistent-resume");
    let make = |dir: &PathBuf| {
        let mut c = Core::new(Config {
            data_dir: dir.clone(),
            dev: false,
            dev_commands: true,
            token: "t".into(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: "ws://x/topics".into(),
            log_path: String::new(),
        });
        c.handle(0.001, Input::ControlOpened(KSP));
        c.handle(0.002, control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() })));
        c
    };

    // First session: entering from main menu with no persistent.nvs starts fresh
    // and writes persistent.nvs; launching and advancing time updates it on
    // scene change / disconnect.
    let mut c1 = make(&dir);
    let out = c1.handle(0.1, command(1, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })));
    assert!(out.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Result(r)) if r.status == cp::Status::Ok as i32)));
    assert_eq!(c1.world().scene, nova_server::world::Scene::SpaceCenter);
    assert!(dir.join("saves/persistent.nvs").exists(), "entering the game creates persistent.nvs");

    let out = c1.handle(0.2, command(2, cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), ..Default::default() })));
    let id = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Result(r)) => Some(r.vessel),
            _ => None,
        })
        .expect("launch result");
    c1.handle(0.3, frame(1, c1.epoch(), 42.0, vec![]));
    // Returning to main menu and re-entering in the same session keeps the live
    // world and epoch without reloading from disk.
    let epoch_before = c1.epoch();
    c1.handle(0.4, command(3, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::MainMenu as i32 })));
    c1.handle(0.5, command(4, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })));
    assert_eq!(c1.epoch(), epoch_before, "re-entering in the same session keeps the timeline");
    assert!(c1.world().vessels.contains_key(&id));
    // Simulate KSP quitting.
    c1.handle(0.6, Input::ControlClosed(KSP));

    // A server that starts and exits while still on the main menu (never
    // entering a game) must not overwrite persistent.nvs with an empty world.
    let mut c_idle = make(&dir);
    assert!(c_idle.world().vessels.is_empty(), "boot stays empty at main menu so ReportInstall is accepted");
    c_idle.save_persistent();
    c_idle.handle(0.1, Input::ControlClosed(KSP));

    // Second session: entering SpaceCenter from MainMenu resumes persistent.nvs
    // with the vessel and UT intact, on rails at SpaceCenter.
    let mut c2 = make(&dir);
    assert!(c2.world().vessels.is_empty(), "empty until entering the game");
    let out = c2.handle(0.1, command(1, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })));
    assert!(out.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Result(r)) if r.status == cp::Status::Ok as i32)));
    assert_eq!(c2.world().scene, nova_server::world::Scene::SpaceCenter);
    assert_eq!(c2.world().ut, 42.0);
    assert!(c2.world().vessels.contains_key(&id), "saved vessel resumed");
    assert!(c2.world().vessels[&id].on_rails(), "resumed into SpaceCenter puts vessels on rails");

    // Corrupt persistent.nvs: entering from MainMenu warns and starts fresh
    // rather than leaving the player stuck on the menu.
    std::fs::write(dir.join("saves/persistent.nvs"), b"not a valid save").unwrap();
    let mut c3 = make(&dir);
    let out = c3.handle(0.1, command(1, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })));
    assert!(out.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Result(r)) if r.status == cp::Status::Ok as i32)));
    assert!(out.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Notice(_)))), "player is told why it started fresh");
    assert_eq!(c3.world().scene, nova_server::world::Scene::SpaceCenter);
    assert!(c3.world().vessels.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

/// The vessels without what attitude control works out frame by frame
/// (`Attitude`'s fields that are not saved): the world as the save and the
/// simulation see it.
fn without_frame_state(vessels: &std::collections::BTreeMap<u32, nova_server::world::Vessel>) -> std::collections::BTreeMap<u32, nova_server::world::Vessel> {
    vessels
        .iter()
        .map(|(id, v)| {
            let mut v = v.clone();
            let a = &v.attitude;
            v.attitude = nova_server::world::Attitude { sas: a.sas, sas_mode: a.sas_mode, rcs: a.rcs, control_point: a.control_point, hold: a.hold, ..Default::default() };
            (*id, v)
        })
        .collect()
}
