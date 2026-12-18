//! The simulation core driven directly, with no sockets and no clock:
//! determinism, and structural events that the point-mass stand-in cannot
//! produce (docking, a part destroyed mid-tree, rails).

mod common;

use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use common::session::{tick_to, STEP};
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

fn frame(seq: u64, epoch: u32, events: Vec<cp::event::Kind>) -> Input {
    control(cp::client_to_server::Kind::Frame(cp::FrameInput {
        seq,
        epoch,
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
    let feed = |c: &mut Core, now: &mut f64, input: Input| {
        *now += 0.0137;
        c.handle(*now, input)
    };
    outs.push(feed(&mut c, &mut now, subscribe(1, TopicKind::Clock, 0)));
    outs.push(feed(&mut c, &mut now, subscribe(2, TopicKind::VesselTanks, v)));
    outs.push(feed(&mut c, &mut now, command(20, cp::command::Op::SwitchTo(cp::SwitchTo { vessel: v }))));
    outs.push(feed(&mut c, &mut now, command(21, cp::command::Op::Stage(cp::Stage {}))));
    outs.push(tick_to(&mut c, &mut now, 0.02));
    let mut input = cp::FrameInput { seq: 1, epoch: 2, ..Default::default() };
    input.controls = Some(cp::Controls { vessel: v, throttle: 0.8, ..Default::default() });
    outs.push(feed(&mut c, &mut now, control(cp::client_to_server::Kind::Frame(input))));
    for i in 2..400u64 {
        outs.push(tick_to(&mut c, &mut now, 0.37 * i as f64));
        outs.push(feed(&mut c, &mut now, frame(i, 2, vec![])));
    }
    outs.push(feed(&mut c, &mut now, command(22, cp::command::Op::Quicksave(cp::Quicksave {}))));
    outs.push(tick_to(&mut c, &mut now, 150.0));
    let mut input = cp::FrameInput { seq: 400, epoch: 2, ..Default::default() };
    input.snapshots = vec![cp::Snapshot { id: 1, vessels: vec![] }];
    outs.push(feed(&mut c, &mut now, control(cp::client_to_server::Kind::Frame(input))));
    outs.push(tick_to(&mut c, &mut now, 160.0));
    outs.push(feed(&mut c, &mut now, frame(401, 2, vec![])));
    outs.push(feed(&mut c, &mut now, command(23, cp::command::Op::Quickload(cp::Quickload {}))));
    outs.push(feed(&mut c, &mut now, frame(402, 3, vec![])));
    outs.push(feed(&mut c, &mut now, command(24, cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}))));
    outs.push(feed(&mut c, &mut now, frame(403, 4, vec![])));
    let end = c.ut() + 1.0;
    outs.push(tick_to(&mut c, &mut now, end));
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

    tick_to(&mut c, &mut 2.0, 1.0);
    let out = c.handle(
        2.1,
        frame(1, c.epoch(), vec![cp::event::Kind::VesselsDocked(cp::VesselsDocked { a, port_a, b, port_b })]),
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
    tick_to(&mut c, &mut 2.0, 1.0);
    let before = c.world().clone();
    let out = c.handle(
        2.1,
        frame(1, c.epoch(), vec![cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: ids[2] })]),
    );
    let r = &frame_output(&out).event_results[0];
    assert_eq!(r.status, cp::Status::InvalidArgument as i32);
    assert!(r.message.contains("still has part") && r.vessels.is_empty(), "{}", r.message);
    assert_eq!(frame_state_aside(&c.world().vessels), frame_state_aside(&before.vessels), "refused whole");
    assert!(topic_events(&out).iter().all(|e| !matches!(&e.kind, Some(Ev::Data(_)))), "and nothing is published");

    // The client says where each piece went, then that the part is gone.
    let out = c.handle(
        2.2,
        frame(
            2,
            c.epoch(),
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
    tick_to(&mut c, &mut 2.0, 100.0);
    let out = c.handle(
        2.0,
        frame(1, c.epoch(), vec![cp::event::Kind::OnRails(cp::OnRails { vessel: v, kinematics: Some(kinematics), ..Default::default() })]),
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

    tick_to(&mut c, &mut 2.2, 101.0);
    let out = c.handle(2.2, frame(2, c.epoch(), vec![cp::event::Kind::OffRails(cp::OffRails { vessel: v })]));
    assert_eq!(frame_output(&out).event_results[0].status, cp::Status::Ok as i32);
    assert!(c.world().vessels[&v].orbit.is_none());
}

/// Every Clock frame the UI was sent in `out`.
fn clocks(out: &Output) -> Vec<tp::Clock> {
    topic_events(out)
        .into_iter()
        .filter_map(|e| match &e.kind {
            Some(Ev::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::Clock(k)) => Some(*k),
                _ => None,
            },
            _ => None,
        })
        .collect()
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
    tick_to(&mut c1, &mut 0.3, 42.0);
    let ut1 = c1.ut();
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
    assert_eq!(c2.world().ut, ut1);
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

// ---- Part meshes (aero plan Task 10; Decisions 2, 19, 20) ----------------------

/// A core with KSP connected and welcomed, nothing else.
fn connected(mut c: Core) -> Core {
    c.handle(0.001, Input::ControlOpened(KSP));
    c.handle(
        0.002,
        control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() })),
    );
    c
}

fn command_result(out: &Output) -> &cp::CommandResult {
    out.control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Result(r)) => Some(r),
            _ => None,
        })
        .expect("a command result")
}

fn send_meshes(out: &Output) -> Vec<&cp::SendMeshes> {
    out.control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SendMeshes(s)) => Some(s),
            _ => None,
        })
        .collect()
}

/// A box of `size` about `center`, as KSP sends a mesh it has no file for.
fn box_triangles(center: [f64; 3], size: [f64; 3]) -> cp::MeshTriangles {
    let shape = nova_aero::geometry::box_mesh(center, size);
    cp::MeshTriangles {
        vertices: shape.vertices.iter().flat_map(|v| v.map(|c| c as f32)).collect(),
        indices: shape.triangles.iter().flatten().copied().collect(),
    }
}

fn given(t: cp::MeshTriangles) -> cp::MeshPlacement {
    cp::MeshPlacement { kind: cp::MeshKind::Renderer as i32, triangles: Some(t), object: "body".into(), ..Default::default() }
}

fn part_meshes(name: &str, meshes: Vec<cp::MeshPlacement>) -> cp::PartMeshes {
    cp::PartMeshes { name: name.into(), variant: String::new(), state: cp::ShapeState::Fixed as i32, meshes }
}

fn report_meshes(c: &mut Core, id: u32, meshes: Vec<cp::PartMeshes>) -> Output {
    c.handle(1.0 + f64::from(id), command(id, cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry { parts: vec![], meshes })))
}

/// The shape as the core holds it: what KSP's triangles become.
fn shape_of(t: &cp::MeshTriangles) -> nova_aero::geometry::PartShape {
    nova_aero::geometry::PartShape::new(
        t.vertices.as_chunks::<3>().0.iter().map(|v| v.map(f64::from)).collect(),
        t.indices.as_chunks::<3>().0.to_vec(),
    )
    .unwrap()
}

/// KSP's install report in outline: these parts, a sun and one planet.
fn install_report(parts: Vec<cp::LoadedPart>) -> cp::ReportInstall {
    let body = |index: u32, name: &str, parent: i32| cp::BodyDef {
        index,
        name: name.into(),
        parent,
        mu: 3.5316e12,
        radius: 600_000.0,
        soi_radius: if parent < 0 { f64::INFINITY } else { 84_159_286.0 },
        rotates: true,
        rotation_period: 21_549.425,
        orbit: (parent >= 0).then(|| cp::Orbit { body: parent as u32, semi_major_axis: 13_599_840_256.0, ..Default::default() }),
        ..Default::default()
    };
    cp::ReportInstall { parts, bodies: vec![body(0, "Sun", -1), body(1, "Kerbin", 0)], launch_sites: vec![] }
}

/// AERO-2 (the shape the air sees is the part's own): the answer to KSP's
/// install report asks every simulated part for its meshes, at both ends
/// of the animation that unfolds a solar panel, antenna or radiator.
#[test]
fn install_check_asks_for_every_simulated_part_s_meshes() {
    let catalog = nova_server::catalog::Catalog::from_dirs(None, &[common::shipped_definitions()]);
    let mut c = connected(Core::with_catalog(
        Config {
            data_dir: data_dir("install-shapes"),
            dev: false,
            dev_commands: false,
            token: "t".into(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: "ws://x/topics".into(),
            log_path: String::new(),
        },
        catalog,
    ));
    let parts = ["largeSolarPanel", "commDish", "foldingRadSmall", "fuelTank", "probeCoreOcto.v2"];
    let report = install_report(parts.iter().map(|p| cp::LoadedPart { name: p.to_string(), ..Default::default() }).collect());
    let out = c.handle(1.0, command(5, cp::command::Op::ReportInstall(report)));
    let r = command_result(&out);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let install = r.install.as_ref().expect("an install check");
    let mut asked: Vec<(&str, &str)> = install
        .parts
        .iter()
        .map(|p| (p.name.as_str(), p.shape.as_ref().expect("every simulated part is asked for its meshes").deploy_animation.as_str()))
        .collect();
    asked.sort();
    assert_eq!(
        asked,
        vec![
            ("commDish", "dish"),
            ("foldingRadSmall", "Deploy"),
            ("fuelTank", ""),
            ("largeSolarPanel", "bigsolarpanel"),
            ("probeCoreOcto.v2", ""),
        ]
    );
}

/// Decision 2: what KSP reports of a part's meshes replaces what its
/// config assembles to.
#[test]
fn reported_meshes_replace_the_config_s() {
    let mut c = connected(core("meshes-replace"));
    let config = c.catalog().shape("boosterTank", nova_server::meshes::ShapeKey::Fixed).unwrap().clone();
    let cube = box_triangles([0.0, 0.5, 0.0], [1.25, 3.0, 1.25]);
    let out = report_meshes(&mut c, 5, vec![part_meshes("boosterTank", vec![given(cube.clone())])]);
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    assert!(send_meshes(&out).is_empty());
    let shape = c.catalog().shape("boosterTank", nova_server::meshes::ShapeKey::Fixed).unwrap();
    assert_eq!(**shape, shape_of(&cube));
    assert_ne!(**shape, *config);
    // A part the server does not simulate is passed over.
    let out = report_meshes(&mut c, 6, vec![part_meshes("noSuchPart", vec![given(cube)])]);
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32);
}

/// Decision 20: a placement still naming a file reached the core because
/// the server could not read it: the part keeps its shape, and one
/// `SendMeshes` asks for that part, state and placement; KSP's answer with
/// the triangles is taken.
#[test]
fn meshes_the_server_cannot_read_are_asked_for() {
    let mut c = connected(core("meshes-ask"));
    let key = nova_server::meshes::ShapeKey::Fixed;
    let before = c.catalog().shape("boosterTank", key).unwrap().clone();
    let lower = box_triangles([0.0, -1.0, 0.0], [1.25, 1.0, 1.25]);
    let upper = box_triangles([0.0, 1.0, 0.0], [1.25, 1.0, 1.25]);
    let file = cp::MeshPlacement {
        kind: cp::MeshKind::Renderer as i32,
        model: "NovaFixture/Models/noSuchModel".into(),
        to_part: vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        object: "upper".into(),
        ..Default::default()
    };
    let out = report_meshes(&mut c, 5, vec![part_meshes("boosterTank", vec![given(lower.clone()), file])]);
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    let wanted = cp::MeshWanted { part: "boosterTank".into(), state: cp::ShapeState::Fixed as i32, mesh: 1 };
    assert_eq!(send_meshes(&out), vec![&cp::SendMeshes { wanted: vec![wanted] }]);
    assert_eq!(c.catalog().shape("boosterTank", key), Some(&before), "kept until the triangles come");

    let out = report_meshes(&mut c, 6, vec![part_meshes("boosterTank", vec![given(lower.clone()), given(upper.clone())])]);
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    assert!(send_meshes(&out).is_empty());
    let mut expected = shape_of(&lower);
    expected.append(&shape_of(&upper), &nova_aero::geometry::Affine::IDENTITY).unwrap();
    assert_eq!(**c.catalog().shape("boosterTank", key).unwrap(), expected);
}

/// Review Focus 4 (Decision 19): hostile meshes from KSP are refused with
/// INVALID_ARGUMENT, naming the part by its title, with the catalogue
/// unchanged and no panic; a good part in the same report is not taken
/// either.
#[test]
fn report_part_geometry_refuses_bad_meshes() {
    use nova_server::meshes::MAX_MESHES_PER_PART;
    let mut c = connected(core("meshes-refuse"));
    let key = nova_server::meshes::ShapeKey::Fixed;
    let title = c.catalog().part("boosterTank").unwrap().title.clone();
    let tank = c.catalog().shape("boosterTank", key).unwrap().clone();
    let decoupler = c.catalog().shape("decoupler", key).unwrap().clone();
    let triangle = |a: [f32; 3]| cp::MeshTriangles { vertices: [a, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].concat(), indices: vec![0, 1, 2] };
    let file = |to_part: Vec<f64>| cp::MeshPlacement {
        kind: cp::MeshKind::Renderer as i32,
        model: "NovaFixture/Models/boosterTank".into(),
        to_part,
        ..Default::default()
    };
    let identity = vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let mut singular = identity.clone();
    singular[5] = 0.0;
    let mut nan_matrix = identity.clone();
    nan_matrix[3] = f64::NAN;
    let cases: Vec<(&str, cp::PartMeshes)> = vec![
        ("a vertex that is not a number", part_meshes("boosterTank", vec![given(triangle([f32::NAN, 0.0, 0.0]))])),
        ("a vertex 1e6 m out", part_meshes("boosterTank", vec![given(triangle([1.0e6, 0.0, 0.0]))])),
        ("a matrix of 11 numbers", part_meshes("boosterTank", vec![file(identity[..11].to_vec())])),
        ("a singular matrix", part_meshes("boosterTank", vec![file(singular)])),
        ("a matrix that is not a number", part_meshes("boosterTank", vec![file(nan_matrix)])),
        (
            "an index out of range",
            part_meshes("boosterTank", vec![given(cp::MeshTriangles { vertices: vec![0.0; 9], indices: vec![0, 1, 3] })]),
        ),
        (
            "a vertex list that is not whole triples",
            part_meshes("boosterTank", vec![given(cp::MeshTriangles { vertices: vec![0.0; 8], indices: vec![0, 1, 2] })]),
        ),
        (
            "a path deeper than a model nests",
            part_meshes(
                "boosterTank",
                vec![cp::MeshPlacement { path: vec![0; ksp_mu::MAX_DEPTH + 1], ..file(identity.clone()) }],
            ),
        ),
        (
            "a state it does not have",
            cp::PartMeshes { state: cp::ShapeState::Folded as i32, ..part_meshes("boosterTank", vec![given(triangle([0.0, 0.0, 1.0]))]) },
        ),
        ("too many placements", part_meshes("boosterTank", vec![given(triangle([0.0, 0.0, 1.0])); MAX_MESHES_PER_PART + 1])),
        ("no kind", part_meshes("boosterTank", vec![cp::MeshPlacement { kind: 0, ..given(triangle([0.0, 0.0, 1.0])) }])),
        ("no state", cp::PartMeshes { state: 0, ..part_meshes("boosterTank", vec![given(triangle([0.0, 0.0, 1.0]))]) }),
        (
            "triangles and a matrix",
            part_meshes("boosterTank", vec![cp::MeshPlacement { to_part: identity.clone(), ..given(triangle([0.0, 0.0, 1.0])) }]),
        ),
        ("neither a model nor triangles", part_meshes("boosterTank", vec![cp::MeshPlacement::default()])),
    ];
    for (i, (what, bad)) in cases.into_iter().enumerate() {
        // A good part first: refused with the rest.
        let good = part_meshes("decoupler", vec![given(box_triangles([0.0; 3], [1.0; 3]))]);
        let out = report_meshes(&mut c, 10 + i as u32, vec![good, bad]);
        let r = command_result(&out);
        assert_eq!(r.status, cp::Status::InvalidArgument as i32, "{what}: {}", r.message);
        assert!(r.message.contains(&title), "{what}: named by title: {}", r.message);
        assert!(send_meshes(&out).is_empty(), "{what}");
        assert_eq!(c.catalog().shape("boosterTank", key), Some(&tank), "{what}: unchanged");
        assert_eq!(c.catalog().shape("decoupler", key), Some(&decoupler), "{what}: unchanged");
    }
    // The same part and state twice in one report is refused, even if
    // each would do.
    let twice = part_meshes("boosterTank", vec![given(triangle([0.0, 0.0, 1.0]))]);
    let out = report_meshes(&mut c, 50, vec![twice.clone(), twice]);
    assert_eq!(command_result(&out).status, cp::Status::InvalidArgument as i32);
    assert!(command_result(&out).message.contains(&title));
    assert_eq!(c.catalog().shape("boosterTank", key), Some(&tank));
    // A solar geometry that is not a number refuses the command before
    // any mesh is taken.
    let out = c.handle(
        60.0,
        command(
            60,
            cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry {
                parts: vec![cp::PartGeometry { name: "solarPanel".into(), deploy_seconds: f64::NAN, ..Default::default() }],
                meshes: vec![part_meshes("boosterTank", vec![given(box_triangles([0.0; 3], [1.0; 3]))])],
            }),
        ),
    );
    assert_eq!(command_result(&out).status, cp::Status::InvalidArgument as i32);
    assert_eq!(c.catalog().shape("boosterTank", key), Some(&tank), "no side effect");
}

/// Decision 19: a part over the triangle limit, in one placement or in
/// the meshes the server chooses, is left with no shape in that state,
/// and the rest of KSP's report is taken.
#[test]
fn a_part_over_the_triangle_limit_is_left_unshaped_and_the_rest_is_taken() {
    use nova_aero::geometry::MAX_TRIANGLES_PER_PART;
    let mut c = connected(core("meshes-over"));
    let key = nova_server::meshes::ShapeKey::Fixed;
    // `n` triangles, all on one vertex triple.
    let many = |n: usize| cp::MeshTriangles { vertices: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0], indices: [0u32, 1, 2].repeat(n) };
    let cube = box_triangles([0.0; 3], [1.0; 3]);
    let out = report_meshes(
        &mut c,
        5,
        vec![
            part_meshes("boosterTank", vec![given(many(MAX_TRIANGLES_PER_PART + 1))]),
            part_meshes("boosterEngine", vec![given(many(MAX_TRIANGLES_PER_PART / 2 + 1)), given(many(MAX_TRIANGLES_PER_PART / 2 + 1))]),
            part_meshes("decoupler", vec![given(cube.clone())]),
        ],
    );
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    assert!(c.catalog().shape("boosterTank", key).is_none(), "one placement over the limit: no shape");
    assert!(c.catalog().shape("boosterEngine", key).is_none(), "the chosen meshes over the limit: no shape");
    assert_eq!(**c.catalog().shape("decoupler", key).unwrap(), shape_of(&cube), "the rest is taken");

    // A deployable part (the shipped large solar panel) over the limit when
    // extended has no shape extended: not its config's `Fixed` assembly.
    let catalog = nova_server::catalog::Catalog::from_dirs(None, &[common::shipped_definitions()]);
    let mut c = connected(Core::with_catalog(
        Config {
            data_dir: data_dir("meshes-over-deployable"),
            dev: false,
            dev_commands: false,
            token: "t".into(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: "ws://x/topics".into(),
            log_path: String::new(),
        },
        catalog,
    ));
    let parts = vec![cp::LoadedPart { name: "largeSolarPanel".into(), ..Default::default() }];
    let out = c.handle(1.0, command(4, cp::command::Op::ReportInstall(install_report(parts))));
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    use nova_server::meshes::ShapeKey::{Extended, Fixed, Folded};
    let state = |s: cp::ShapeState, meshes| cp::PartMeshes { state: s as i32, ..part_meshes("largeSolarPanel", meshes) };
    let out = report_meshes(
        &mut c,
        5,
        vec![
            state(cp::ShapeState::Folded, vec![given(cube.clone())]),
            state(cp::ShapeState::Extended, vec![given(many(MAX_TRIANGLES_PER_PART + 1))]),
        ],
    );
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    let catalog = c.catalog();
    assert_eq!(**catalog.shape("largeSolarPanel", Folded).unwrap(), shape_of(&cube));
    assert!(catalog.shape("largeSolarPanel", Extended).is_none(), "no shape extended, not a stand-in");
    // A state never reported still falls back to `Fixed` (none here: no
    // config was read, so there is none).
    assert_eq!(catalog.shape("largeSolarPanel", Fixed), None);
}

/// Decision 20: each mesh is asked for once. A placement asked for and
/// sent as a reference again, or answered with no triangles, is no mesh:
/// no second `SendMeshes`, and the part has no shape if nothing is left.
#[test]
fn a_mesh_is_asked_for_once() {
    let mut c = connected(core("meshes-once"));
    let key = nova_server::meshes::ShapeKey::Fixed;
    let reference = cp::MeshPlacement {
        kind: cp::MeshKind::Renderer as i32,
        model: "NovaFixture/Models/noSuchModel".into(),
        to_part: vec![1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        object: "body".into(),
        ..Default::default()
    };
    for name in ["boosterTank", "decoupler"] {
        let out = report_meshes(&mut c, 5, vec![part_meshes(name, vec![reference.clone()])]);
        assert_eq!(send_meshes(&out).len(), 1, "{name}: asked once");
        assert!(c.catalog().shape(name, key).is_some(), "{name}: keeps its shape meanwhile");
    }
    // Sent as a reference again: no mesh, not asked again.
    let out = report_meshes(&mut c, 6, vec![part_meshes("boosterTank", vec![reference.clone()])]);
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32);
    assert!(send_meshes(&out).is_empty(), "not asked again");
    assert!(c.catalog().shape("boosterTank", key).is_none(), "nothing left: no shape");
    // Answered with no triangles: no mesh either.
    let empty = given(cp::MeshTriangles::default());
    let out = report_meshes(&mut c, 7, vec![part_meshes("decoupler", vec![empty])]);
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    assert!(send_meshes(&out).is_empty());
    assert!(c.catalog().shape("decoupler", key).is_none());
}

/// A part with a definition that KSP did not load is not simulated: its
/// meshes are passed over, nothing is asked for and nothing refused.
#[test]
fn meshes_of_a_part_ksp_did_not_load_are_passed_over() {
    let mut c = connected(core("meshes-unloaded"));
    let parts = common::loaded_parts(&common::fixture_gamedata()).into_iter().filter(|p| p.name != "boosterTank").collect();
    let out = c.handle(1.0, command(4, cp::command::Op::ReportInstall(install_report(parts))));
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    assert!(c.catalog().part("boosterTank").is_none());
    let reference = cp::MeshPlacement {
        kind: cp::MeshKind::Renderer as i32,
        model: "NovaFixture/Models/noSuchModel".into(),
        to_part: vec![f64::NAN; 12],
        ..Default::default()
    };
    let out = report_meshes(&mut c, 5, vec![part_meshes("boosterTank", vec![reference])]);
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    assert!(send_meshes(&out).is_empty());
}

/// AERO-15 (the editor sees what flight does): a mesh report while a
/// document is open gives the document's parts their new definition.
#[test]
fn a_mesh_report_reaches_the_open_document() {
    let mut c = connected(core("meshes-editor"));
    let mut now = 1.0;
    let mut run = |c: &mut Core, id: u32, op: cp::command::Op| {
        now += 0.01;
        let out = c.handle(now, command(id, op));
        assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
        out
    };
    run(&mut c, 2, cp::command::Op::NewGame(cp::NewGame::default()));
    run(&mut c, 3, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Editor as i32 }));
    let out = run(&mut c, 4, cp::command::Op::NewCraft(cp::NewCraft::default()));
    let based_on = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SetEditorCraft(d)) => Some(d.directive),
            _ => None,
        })
        .unwrap_or_default();
    run(
        &mut c,
        5,
        cp::command::Op::StructureChanged(cp::StructureChanged {
            name: "Tank".into(),
            based_on,
            parts: vec![cp::EditorPart { id: 0, part_name: "boosterTank".into(), parent: -1, ..Default::default() }],
            ..Default::default()
        }),
    );
    let key = nova_server::meshes::ShapeKey::Fixed;
    let def = |c: &Core| c.world().editor.as_ref().unwrap().parts[0].def.clone().expect("a definition");
    let cube = box_triangles([0.0; 3], [1.0; 3]);
    assert_ne!(def(&c).shapes.get(&key).map(|s| (**s).clone()), Some(shape_of(&cube)));
    run(&mut c, 6, cp::command::Op::ReportPartGeometry(cp::ReportPartGeometry { parts: vec![], meshes: vec![part_meshes("boosterTank", vec![given(cube.clone())])] }));
    assert_eq!(def(&c).shapes.get(&key).map(|s| (**s).clone()), Some(shape_of(&cube)));
    assert!(std::sync::Arc::ptr_eq(&def(&c), c.catalog().part("boosterTank").unwrap()));
}

// ---- The air (aero plan Task 11; Decision 21, D29) ------------------------------

/// The depths the bodies topic gives, by body name.
fn atmosphere_depths(out: &Output) -> Vec<(String, f64)> {
    topic_events(out)
        .iter()
        .find_map(|e| match &e.kind {
            Some(Ev::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::Bodies(l)) => Some(l.bodies.iter().map(|b| (b.name.clone(), b.atmosphere_depth)).collect()),
                _ => None,
            },
            _ => None,
        })
        .expect("the bodies topic")
}

/// AERO-2: the air is the server's own. Before KSP reports, the fixture's
/// Kerbin has the data's atmosphere; after a report, which carries no air,
/// KSP's Kerbin has it too, and a body with no file has none.
#[test]
fn the_server_flies_on_its_own_air_after_a_report() {
    let stock = nova_sim::fixtures::kerbin_atmosphere();
    let mut c = connected(core("own-air"));
    c.handle(0.5, Input::TopicOpened(UI));
    c.handle(0.55, topic(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, token: "t".into(), ..Default::default() })));
    let before = atmosphere_depths(&c.handle(0.6, subscribe(1, TopicKind::Bodies, 0)));
    assert!(before.contains(&("Kerbin".to_string(), stock.depth_m)), "{before:?}");
    let kerbin = |c: &Core| c.bodies().bodies().iter().find(|b| b.name == "Kerbin").unwrap().atmosphere.clone();
    assert_eq!(kerbin(&c).as_ref(), Some(&stock));

    let out = c.handle(1.0, command(5, cp::command::Op::ReportInstall(install_report(vec![]))));
    let r = command_result(&out);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let after = atmosphere_depths(&c.handle(1.1, subscribe(2, TopicKind::Bodies, 0)));
    assert_eq!(after, vec![("Sun".to_string(), 0.0), ("Kerbin".to_string(), stock.depth_m)]);
    assert_eq!(kerbin(&c).as_ref(), Some(&stock));
}

fn set_atmospheres(out: &Output) -> Vec<&cp::SetAtmospheres> {
    out.control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SetAtmospheres(a)) => Some(a),
            _ => None,
        })
        .collect()
}

/// AERO-2 (D29: the air is the server's): KSP is sent every body's air
/// once it is welcomed, keyed by the bodies the server holds (the
/// fixture's before a report), and again after the InstallCheck of every
/// accepted install report, keyed by KSP's indices. A refused report
/// sends none.
#[test]
fn the_air_is_sent_after_welcome_and_after_an_accepted_report() {
    let mut c = core("air-sent");
    let kerbin = c.catalog().atmospheres().get("Kerbin").cloned().expect("the fixture's Kerbin has air");
    c.handle(0.001, Input::ControlOpened(KSP));
    let out = c.handle(
        0.002,
        control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() })),
    );
    let kinds: Vec<_> = out.control.iter().map(|(_, m)| m.kind.as_ref()).collect();
    assert!(matches!(kinds.first(), Some(Some(cp::server_to_client::Kind::Welcome(_)))), "Welcome first");
    let welcomed = set_atmospheres(&out);
    assert_eq!(welcomed.len(), 1, "one SetAtmospheres after Welcome");
    let fixture_kerbin = nova_sim::fixtures::ids::KERBIN.0;
    let entry = welcomed[0].bodies.iter().find(|b| b.body == fixture_kerbin).expect("Kerbin's air, by the fixture's id");
    assert_eq!(nova_server::aero::atmosphere_from_proto(entry).as_ref(), Some(&kerbin));

    // KSP's report, with its own indices: here Kerbin is 0 and the Sun 1
    // (the fixture has them the other way round).
    let mut report = install_report(vec![]);
    report.bodies[0].index = 1;
    report.bodies[1].index = 0;
    report.bodies[1].parent = 1;
    report.bodies[1].orbit.as_mut().unwrap().body = 1;
    let out = c.handle(1.0, command(5, cp::command::Op::ReportInstall(report)));
    assert_eq!(command_result(&out).status, cp::Status::Ok as i32, "{}", command_result(&out).message);
    let position = |out: &Output, f: fn(&cp::server_to_client::Kind) -> bool| {
        out.control.iter().position(|(_, m)| m.kind.as_ref().is_some_and(f)).expect("sent")
    };
    assert!(
        position(&out, |k| matches!(k, cp::server_to_client::Kind::Result(_)))
            < position(&out, |k| matches!(k, cp::server_to_client::Kind::SetAtmospheres(_))),
        "the air follows the InstallCheck"
    );
    let reported = set_atmospheres(&out);
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].bodies.iter().map(|b| b.body).collect::<Vec<_>>(), vec![0]);
    assert_eq!(nova_server::aero::atmosphere_from_proto(&reported[0].bodies[0]).as_ref(), Some(&kerbin));

    // A report that is refused changes no air and sends none.
    let mut bad = install_report(vec![]);
    bad.bodies[1].mu = -1.0;
    let out = c.handle(2.0, command(6, cp::command::Op::ReportInstall(bad)));
    assert_ne!(command_result(&out).status, cp::Status::Ok as i32);
    assert!(set_atmospheres(&out).is_empty(), "a refused report sends no air");
}

/// AERO-2: a body with no air (no file in Nova's data) is not listed; the
/// client takes one not listed to have none.
#[test]
fn a_body_with_no_air_is_not_listed() {
    let mut c = connected(core("air-unlisted"));
    let out = c.handle(1.0, command(5, cp::command::Op::ReportInstall(install_report(vec![]))));
    let sent = set_atmospheres(&out);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].bodies.iter().map(|b| b.body).collect::<Vec<_>>(), vec![1], "the Sun has no air");
}

/// AERO-2: every shipped body's air and the fixture's go through the
/// protocol unchanged, key for key; a table the definition reader would
/// refuse comes back as none.
#[test]
fn atmospheres_round_trip_through_the_protocol() {
    use nova_server::aero::{atmosphere_from_proto, atmospheres_to_proto};
    let shipped = common::shipped_catalog();
    assert!(shipped.atmospheres().len() >= 6, "{:?}", shipped.atmospheres().keys());
    let mut bodies: Vec<nova_sim::Body> = Vec::new();
    for (i, (_, air)) in shipped.atmospheres().iter().enumerate() {
        let mut b = nova_sim::fixtures::kerbol_bodies().remove(1);
        b.id = nova_sim::BodyId(10 + i as u32);
        b.parent = None;
        b.orbit = None;
        b.atmosphere = Some(air.clone());
        bodies.push(b);
    }
    let mut fixture = nova_sim::fixtures::kerbol_bodies().remove(1);
    fixture.atmosphere = Some(nova_sim::fixtures::kerbin_atmosphere());
    fixture.parent = None;
    fixture.orbit = None;
    bodies.push(fixture);
    let mut airless = nova_sim::fixtures::kerbol_bodies().remove(2);
    airless.parent = None;
    airless.orbit = None;
    airless.atmosphere = None;
    bodies.push(airless);
    // Shuffled ids: the message is in ascending id whatever the order.
    bodies.reverse();
    let ephemeris = nova_sim::Ephemeris::new(bodies.clone());
    let sent = atmospheres_to_proto(&ephemeris);
    let ids: Vec<u32> = sent.bodies.iter().map(|b| b.body).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{ids:?}");
    assert_eq!(sent.bodies.len(), bodies.len() - 1, "the airless body is left out");
    for p in &sent.bodies {
        let b = bodies.iter().find(|b| b.id.0 == p.body).unwrap();
        assert_eq!(atmosphere_from_proto(p).as_ref(), b.atmosphere.as_ref(), "{}", b.name);
    }

    let good = sent.bodies.iter().find(|b| b.body == nova_sim::fixtures::ids::KERBIN.0).unwrap().clone();
    type Spoil = (&'static str, fn(&mut cp::BodyAtmosphere));
    let spoils: [Spoil; 13] = [
        ("a NaN pressure", |b| b.pressure_pa[1].value = f64::NAN),
        ("an infinite tangent", |b| b.temperature_k[1].out_tangent = f64::INFINITY),
        ("a NaN altitude", |b| b.pressure_pa[2].altitude_m = f64::NAN),
        ("keys out of order", |b| b.pressure_pa.swap(1, 2)),
        ("two keys at one altitude", |b| b.temperature_k[2].altitude_m = b.temperature_k[1].altitude_m),
        ("a first key above 0", |b| b.pressure_pa[0].altitude_m = 1.0),
        ("a key above the top", |b| b.depth_m = b.pressure_pa[3].altitude_m),
        ("one key", |b| b.temperature_k.truncate(1)),
        ("a negative pressure", |b| b.pressure_pa[1].value = -1.0),
        ("a temperature of 0", |b| b.temperature_k[1].value = 0.0),
        ("no gas", |b| b.molar_mass_kg_per_mol = 0.0),
        ("an adiabatic index of 1", |b| b.adiabatic_index = 1.0),
        ("an infinite depth", |b| b.depth_m = f64::INFINITY),
    ];
    assert!(atmosphere_from_proto(&good).is_some());
    for (what, spoil) in spoils {
        let mut b = good.clone();
        spoil(&mut b);
        assert_eq!(atmosphere_from_proto(&b), None, "{what}");
    }
}

/// The vessels with what attitude control works out frame by frame set
/// aside ([`nova_server::world::Vessel::without_frame_state`]).
fn frame_state_aside(vessels: &std::collections::BTreeMap<u32, nova_server::world::Vessel>) -> std::collections::BTreeMap<u32, nova_server::world::Vessel> {
    vessels.iter().map(|(id, v)| (*id, v.without_frame_state())).collect()
}

// ---- The clock (architecture §6, D30) ----------------------------------------

fn tick(c: &mut Core, now: &mut f64) -> Output {
    *now += STEP;
    c.handle(*now, Input::Tick)
}

fn ok(out: &Output) {
    let r = command_result(out);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
}

fn warp_limits(out: &Output) -> Vec<cp::WarpLimit> {
    out.control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::WarpLimit(w)) => Some(w.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn clock_advances_only_on_ticks() {
    let (mut c, _, v) = session("clock-ticks", &["probe"]);
    let (ut0, tick0) = (c.ut(), c.tick());
    let mut now = 1.0;
    // Messages from the client move nothing, whatever time they arrive at.
    now += 5.0;
    c.handle(now, frame(1, c.epoch(), vec![]));
    c.handle(now + 5.0, command(30, cp::command::Op::ToggleSas(cp::ToggleSas { vessel: v[0] })));
    assert_eq!((c.ut(), c.tick()), (ut0, tick0), "only a tick moves the clock");
    // Each tick is one step of 0.02 s at real time: 1000 are 20 s, exactly.
    for _ in 0..1000 {
        tick(&mut c, &mut now);
    }
    assert_eq!(c.tick(), tick0 + 1000);
    assert_eq!(c.ut(), ut0 + 1000.0 * STEP);
    assert_eq!(c.world().ut, c.ut(), "the world is at the clock");
    assert_eq!(c.ticks_per_second(), Some(50.0), "paced at 50 Hz at real time");
}

#[test]
fn paused_ticks_move_nothing() {
    let (mut c, _, _) = session("clock-paused", &["probe"]);
    let mut now = 1.0;
    c.handle(now, subscribe(1, TopicKind::Clock, 0));
    ok(&c.handle(now, command(30, cp::command::Op::SetPaused(cp::SetPaused { paused: true }))));
    let (ut0, tick0) = (c.ut(), c.tick());
    assert_eq!(c.ticks_per_second(), None, "the pacer stands while paused");
    let mut shown = Vec::new();
    for _ in 0..100 {
        let out = tick(&mut c, &mut now);
        shown.extend(clocks(&out));
    }
    assert_eq!((c.ut(), c.tick()), (ut0, tick0), "a tick while paused moves nothing");
    let out = c.handle(now, command(31, cp::command::Op::SetPaused(cp::SetPaused { paused: false })));
    ok(&out);
    assert!(clocks(&out).last().is_some_and(|k| !k.paused), "the UI is told the clock runs again");
    tick(&mut c, &mut now);
    assert_eq!(c.tick(), tick0 + 1);
    assert_eq!(c.ut(), ut0 + STEP);
}

#[test]
fn rails_warp_tick_moves_ut_by_rate() {
    let (mut c, _, v) = session("clock-rails", &["probe"]);
    let mut now = 1.0;
    // Physics warp: more ticks a second, each the same step (D30).
    ok(&c.handle(now, command(30, cp::command::Op::SetWarp(cp::SetWarp { rate: 3.0 }))));
    assert_eq!(c.ticks_per_second(), Some(150.0));
    let ut0 = c.ut();
    tick(&mut c, &mut now);
    assert_eq!(c.ut(), ut0 + STEP);
    assert!(!c.world().vessels[&v[0]].on_rails(), "physics warp keeps the vessel in physics");
    // Rails warp: 50 ticks a second, each moving UT by the step times the
    // rate, with every vessel on rails.
    ok(&c.handle(now, command(31, cp::command::Op::SetWarp(cp::SetWarp { rate: 100.0 }))));
    assert_eq!(c.ticks_per_second(), Some(50.0));
    let (ut1, tick1) = (c.ut(), c.tick());
    for _ in 0..10 {
        tick(&mut c, &mut now);
    }
    assert_eq!(c.tick(), tick1 + 10);
    assert!((c.ut() - (ut1 + 10.0 * STEP * 100.0)).abs() < 1e-9, "{} after {ut1}", c.ut());
    assert!(c.world().vessels.values().all(|v| v.on_rails()), "every vessel is on rails above physics warp");
    // Rates the server cannot take are refused.
    for rate in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let out = c.handle(now, command(32, cp::command::Op::SetWarp(cp::SetWarp { rate })));
        assert_ne!(command_result(&out).status, cp::Status::Ok as i32, "{rate}");
    }
}

#[test]
fn warp_command_clamped_by_warp_limit() {
    let (mut c, _, _) = session("clock-limit", &[]);
    let mut now = 1.0;
    // From its apoapsis, down into Kerbin's air: an atmosphere entry ahead.
    let (rp, ra) = (630_000.0, 1_300_000.0);
    let orbit = cp::Orbit {
        body: 1,
        semi_major_axis: 0.5 * (rp + ra),
        eccentricity: (ra - rp) / (ra + rp),
        mean_anomaly_at_epoch: std::f64::consts::PI,
        epoch: c.ut(),
        ..Default::default()
    };
    let out = c.handle(
        now,
        command(
            30,
            cp::command::Op::DevPlace(cp::DevPlace {
                craft: "probe".into(),
                name: "Dive".into(),
                place: Some(cp::dev_place::Place::Orbit(orbit)),
                activate: true,
            }),
        ),
    );
    ok(&out);
    let out = c.handle(now, command(31, cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 })));
    let mut limits = warp_limits(&out);
    let out = c.handle(now, command(32, cp::command::Op::SetWarp(cp::SetWarp { rate: 100_000.0 })));
    ok(&out);
    limits.extend(warp_limits(&out));
    let limit = limits.pop().expect("the event is announced");
    assert!(limit.ut > c.ut() && limit.reason.contains("atmosphere"), "{limit:?}");
    assert!(c.warp_rate() < 100_000.0 && c.warp_rate() >= 50.0, "held below the rate asked for: {}", c.warp_rate());
    // Stepped down as the clock nears it; passed at no more than 50x.
    let mut last = c.warp_rate();
    let mut passed = false;
    for _ in 0..100_000 {
        let rate = c.warp_rate();
        let before = c.ut();
        tick(&mut c, &mut now);
        if before < limit.ut {
            assert!(rate <= last, "the rate only falls before the event: {last} then {rate}");
            last = rate;
        }
        if before < limit.ut && c.ut() >= limit.ut {
            assert!(rate <= 50.0, "passed the event at {rate}x");
            passed = true;
            break;
        }
    }
    assert!(passed, "the clock reached the event");
}

/// A debug peer (proto/nova_debug.proto) on `core`, welcomed.
fn debug_peer(c: &mut Core, conn: u64) {
    c.handle(0.5, Input::DebugOpened(conn));
    let hello = nova_proto::debug::Hello { protocol: nova_proto::debug::PROTOCOL, token: "t".into(), client: "test".into() };
    c.handle(0.5, Input::Debug(conn, nova_proto::debug::DebugRequest { id: 1, kind: Some(nova_proto::debug::debug_request::Kind::Hello(hello)) }));
}

fn debug_run(c: &mut Core, conn: u64, id: u32, rate: f64) -> nova_proto::debug::debug_response::Kind {
    let out = c.handle(0.6, Input::Debug(conn, nova_proto::debug::DebugRequest { id, kind: Some(nova_proto::debug::debug_request::Kind::Run(nova_proto::debug::Run { rate })) }));
    out.debug.into_iter().find(|(_, r)| r.id == id).and_then(|(_, r)| r.kind).expect("an answer")
}

#[test]
fn tiny_and_huge_warp_rates_are_refused_and_the_clock_keeps_its_rate() {
    let (mut c, _, _) = session("clock-rates", &["probe"]);
    let tiny = [1.0e-300, 5.0e-299, f64::MIN_POSITIVE, 1.0e-18, 1.0e-6, nova_server::core::MIN_WARP / 2.0];
    for (i, rate) in tiny.into_iter().chain([nova_server::core::MAX_WARP * 2.0, f64::MAX]).enumerate() {
        let out = c.handle(1.0, command(40 + i as u32, cp::command::Op::SetWarp(cp::SetWarp { rate })));
        assert_eq!(command_result(&out).status, cp::Status::InvalidArgument as i32, "{rate}");
        assert_eq!(c.warp_rate(), 1.0, "{rate}");
        assert_eq!(c.ticks_per_second(), Some(50.0), "{rate}");
    }
    // The slowest and the fastest it takes are clocks a pacer can keep.
    for rate in [nova_server::core::MIN_WARP, nova_server::core::MAX_WARP] {
        ok(&c.handle(1.0, command(50, cp::command::Op::SetWarp(cp::SetWarp { rate }))));
        let per_second = c.ticks_per_second().unwrap();
        assert!(per_second.is_finite() && per_second > 0.0 && std::time::Duration::try_from_secs_f64(1.0 / per_second).is_ok(), "{rate}: {per_second}");
    }

    // The debug channel's Run, with no KSP, takes the same rates.
    let mut c = core("clock-rates-debug");
    debug_peer(&mut c, 9);
    for (i, rate) in tiny.into_iter().enumerate() {
        let answer = debug_run(&mut c, 9, 10 + i as u32, rate);
        assert!(matches!(answer, nova_proto::debug::debug_response::Kind::Error(_)), "{rate}: {answer:?}");
        assert_eq!(c.ticks_per_second(), None, "{rate}: the clock was not started");
    }
    assert!(matches!(debug_run(&mut c, 9, 30, 2.0), nova_proto::debug::debug_response::Kind::Clock(_)));
    assert_eq!(c.ticks_per_second(), Some(100.0));
}

#[test]
fn the_ui_clock_is_told_again_when_the_game_runs_slower_than_its_rate() {
    let (mut c, _, _) = session("clock-slow", &["probe"]);
    let mut now = 1.0;
    c.handle(now, subscribe(1, TopicKind::Clock, 0));
    // Ticks a fifth as fast as real time: a pacer that cannot keep up.
    let mut told = Vec::new();
    for _ in 0..100 {
        now += 5.0 * STEP;
        let out = c.handle(now, Input::Tick);
        told.extend(clocks(&out).into_iter().map(|k| (k, c.ut(), now)));
    }
    assert!(!told.is_empty(), "the UI's clock was corrected");
    for (k, ut, _) in &told {
        assert_eq!(k.ut, *ut, "re-anchored where the world is: {k:?}");
        assert!(!k.paused && k.rate == 1.0, "{k:?}");
    }
    // Never more than the tolerance off between corrections.
    let (k, _, at) = told.last().unwrap();
    assert!((k.ut + (now - at) - c.ut()).abs() <= 0.02 + 5.0 * STEP, "{k:?} at {at}, now {now}, UT {}", c.ut());
}

#[test]
fn the_clock_holds_when_the_client_is_gone() {
    let (mut c, _, _) = session("clock-gone", &["probe"]);
    let mut now = 1.0;
    c.handle(now, subscribe(1, TopicKind::Clock, 0));
    tick(&mut c, &mut now);
    let out = c.handle(now, Input::ControlClosed(KSP));
    assert!(clocks(&out).last().is_some_and(|k| k.paused), "the UI sees time stop");
    let (ut, ticks) = (c.ut(), c.tick());
    assert_eq!(c.ticks_per_second(), None, "the pacer stands");
    for _ in 0..50 {
        tick(&mut c, &mut now);
    }
    assert_eq!((c.ut(), c.tick()), (ut, ticks), "no client, no time");
}

#[test]
fn a_ksp_that_connects_starts_the_clock_at_real_time_unpaused() {
    let (mut c, _, _) = session("clock-hello", &["probe"]);
    let mut now = 1.0;
    ok(&c.handle(now, command(30, cp::command::Op::SetWarp(cp::SetWarp { rate: 100.0 }))));
    ok(&c.handle(now, command(31, cp::command::Op::SetPaused(cp::SetPaused { paused: true }))));
    c.handle(now, Input::ControlClosed(KSP));
    c.handle(now, Input::ControlOpened(KSP));
    c.handle(now, control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() })));
    assert_eq!(c.warp_rate(), 1.0);
    assert_eq!(c.ticks_per_second(), Some(50.0));
    let ut = c.ut();
    tick(&mut c, &mut now);
    assert_eq!(c.ut(), ut + STEP);
}
