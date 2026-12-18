//! Who changes a vessel's structure (proto/nova_control.proto):
//!
//! - what the server decides flows server -> client as a directive that
//!   carries its result (`Separate`), and
//! - what physics decides flows client -> server as events with explicit
//!   results.
//!
//! The first half of this file drives the core in-process, one message at a
//! time, to hold the window between a directive being sent and the client
//! carrying it out open for as long as a test needs. The second half flies
//! the scripted client against a real server process.

mod common;

use std::path::PathBuf;

use common::{stock_catalog, TestServer};
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::catalog::Catalog;
use nova_server::core::{Config, Core, Input, Output};
use nova_server::save;
use nova_server::world::{Vessel, World, NEVER_DISCARDED};

const KSP: u64 = 1;
/// The slice's decoupler below its root, metres down the stack.
const DECOUPLER_BELOW_ROOT: f64 = 1.8920818;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-structure-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// The core on the stock-shaped parts, a client connected, the slice craft
/// launched and its booster stage fired: the decoupler is next.
struct Rig {
    core: Core,
    data_dir: PathBuf,
    now: f64,
    seq: u64,
    ut: f64,
    next_command: u32,
    vessel: u32,
    /// Top of the stack first.
    parts: Vec<u32>,
}

fn kinematics_at(position: [f64; 3], rotation: [f64; 4]) -> cp::Kinematics {
    cp::Kinematics {
        body: 1,
        position: Some(cp::Vec3d { x: position[0], y: position[1], z: position[2] }),
        velocity: Some(cp::Vec3d { x: 10.0, y: 20.0, z: 30.0 }),
        rotation: Some(cp::Quatd { x: rotation[0], y: rotation[1], z: rotation[2], w: rotation[3] }),
        angular_velocity: None,
        situation: cp::Situation::Flying as i32,
    }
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

    fn new(name: &str, craft: &str) -> Rig {
        let data_dir = data_dir(name);
        let catalog = if craft == "slice" {
            stock_catalog()
        } else {
            let mut c = Catalog::builtin().clone();
            // The fixture's crewed command pod alone.
            c.insert_craft_for_test(nova_server::catalog::CraftDef {
                name: "lone-pod".into(),
                title: "Lone Pod".into(),
                root_height: 0.0,
                parts: vec![nova_server::catalog::CraftPart {
                    part: "crewPod".into(),
                    parent: None,
                    stage: None,
                    feeds: vec![],
                    placement: Default::default(),
                    tanks: None,
                    antenna_relay: false,
                    shape: Default::default(),
                    seat_titles: Vec::new(), source: (0, 0),
                }],
            });
            c
        };
        let core = Core::with_catalog(
            Config {
                data_dir: data_dir.clone(),
                dev: false,
            dev_commands: true,
                token: "t".into(),
                build: "b".into(),
                instance: "i".into(),
                topics_url: "ws://x/topics".into(),
                log_path: String::new(),
            },
            catalog,
        );
        let mut rig = Rig { core, data_dir, now: 0.0, seq: 0, ut: 0.0, next_command: 1, vessel: 0, parts: vec![] };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, token: "t".into(), ..Default::default() }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), ..Default::default() }));
        rig.vessel = result(&out).vessel;
        rig.parts = rig.core.world().vessels[&rig.vessel].part_ids();
        rig.frame(&[], vec![]);
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        self.core.handle(self.now, input)
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) -> Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn command(&mut self, op: cp::command::Op) -> Output {
        let id = self.next_command;
        self.next_command += 1;
        self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }))
    }

    fn stage(&mut self) -> Output {
        self.command(cp::command::Op::Stage(cp::Stage {}))
    }

    fn input(&mut self, vessels: &[(u32, cp::Kinematics)], events: Vec<cp::event::Kind>, applied: u32) -> cp::FrameInput {
        self.seq += 1;
        self.ut += 0.02;
        self.tick_to(self.ut);
        cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            vessels: vessels
                .iter()
                .map(|(vessel, k)| cp::VesselInput { vessel: *vessel, kinematics: Some(k.clone()), ..Default::default() })
                .collect(),
            events: events.into_iter().map(|k| cp::Event { kind: Some(k) }).collect(),
            separations_applied: applied,
            ..Default::default()
        }
    }

    /// A frame from a client that has carried out every directive so far.
    fn frame(&mut self, vessels: &[(u32, cp::Kinematics)], events: Vec<cp::event::Kind>) -> Output {
        let input = self.input(vessels, events, u32::MAX);
        self.control(cp::client_to_server::Kind::Frame(input))
    }

    /// A frame from a client that has carried out directives up to `applied`.
    fn frame_having_applied(&mut self, applied: u32, vessels: &[(u32, cp::Kinematics)], events: Vec<cp::event::Kind>) -> Output {
        let input = self.input(vessels, events, applied);
        self.control(cp::client_to_server::Kind::Frame(input))
    }

    fn world(&self) -> &World {
        self.core.world()
    }

    fn vessel(&self, id: u32) -> &Vessel {
        &self.core.world().vessels[&id]
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.data_dir);
    }
}

fn result(out: &Output) -> &cp::CommandResult {
    out.control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Result(r)) => Some(r),
            _ => None,
        })
        .expect("a CommandResult")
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

fn separations(outs: &[&Output]) -> Vec<cp::Separate> {
    outs.iter()
        .flat_map(|o| &o.control)
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Separate(s)) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

fn radius(p: [f64; 3]) -> f64 {
    (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    radius([a[0] - b[0], a[1] - b[1], a[2] - b[2]])
}

// ---- Server-decided: the directive carries the result ------------------------

#[test]
fn staging_a_decoupler_splits_the_servers_world_at_once_and_the_directive_carries_the_result() {
    let mut rig = Rig::new("at-once", "slice");
    let (v, parts) = (rig.vessel, rig.parts.clone());
    let decoupler = parts[4];
    assert!(separations(&[&rig.stage()]).is_empty(), "the booster stage holds no decoupler");
    let world_before = rig.world().clone();

    let out = rig.stage();
    // Before the client has been heard from again, the world is two vessels.
    assert_eq!(rig.world().vessels.len(), 2);
    let new = *rig.world().vessels.keys().find(|id| **id != v).unwrap();
    assert_eq!(rig.vessel(v).part_ids(), parts[..4].to_vec());
    assert_eq!(rig.vessel(new).part_ids(), parts[4..].to_vec());
    assert_eq!(rig.world().active_vessel, v, "the root side stays the active vessel");
    assert_eq!(rig.world().next_vessel_id, world_before.next_vessel_id + 1, "the id was minted by the server");

    // One directive, sent before the command's result, carrying exactly that.
    let kinds: Vec<&str> = out
        .control
        .iter()
        .map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Separate(_)) => "separate",
            Some(cp::server_to_client::Kind::Result(_)) => "result",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, vec!["separate", "result"]);
    assert_eq!(result(&out).status, cp::Status::Ok as i32);
    let d = &separations(&[&out])[0];
    assert_eq!((d.id, d.vessel, d.part), (1, v, decoupler));
    assert_eq!(d.impulse, 1000.0, "the decoupler's, from its definition");
    assert_eq!(d.result.len(), 2);
    for (identity, id) in d.result.iter().zip([v, new]) {
        let vessel = rig.vessel(id);
        assert_eq!(identity.vessel, id);
        assert_eq!(identity.parts, vessel.part_ids());
        assert_eq!(identity.root_part, vessel.root());
        assert_eq!(identity.structure_hash, save::structure_hash(vessel), "the hash the next Reconcile will carry");
    }
    assert_eq!(d.result[1].root_part, decoupler);
    assert_eq!(rig.core.separations_pending(), 1);

    // There is no vessel with a fired decoupler still in it: each half is
    // whole, and its resource simulation was rebuilt as such.
    for id in [v, new] {
        assert!(rig.vessel(id).discard_stages().values().all(|s| *s == NEVER_DISCARDED));
        assert!(rig.vessel(id).fault.is_none());
    }
    assert_eq!(rig.vessel(v).stages.iter().map(|s| s.parts.clone()).collect::<Vec<_>>(), vec![vec![parts[3]]], "the upper engine is next");
    assert!(rig.vessel(new).stages.is_empty());
    // Mass and parts are conserved by the server's own split.
    let mass = |w: &World| w.vessels.keys().map(|id| w.vessel_mass(*id)).sum::<f64>();
    assert!((mass(rig.world()) - mass(&world_before)).abs() < 1e-9);

    // The next frame output restates both vessels in full.
    let out = rig.frame_having_applied(0, &[], vec![]);
    let full: Vec<(u32, bool, usize)> = frame_output(&out).vessels.iter().map(|x| (x.vessel, x.full, x.parts.len())).collect();
    assert_eq!(full, vec![(v, true, 4), (new, true, 3)]);
}

#[test]
#[ignore = "Task 8: the window is of the client's kinematics, which the server no longer reads (D30)"]
fn until_the_client_has_carried_it_out_the_new_vessel_is_held_where_it_rigidly_is() {
    let mut rig = Rig::new("window", "slice");
    let v = rig.vessel;
    rig.stage();
    // In flight, pointing up: the root's own +Z (KSP's +Y, the stack axis)
    // is inertial +X.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let up = [0.0, h, 0.0, h];
    rig.frame(&[(v, kinematics_at([700_000.0, 0.0, 0.0], up))], vec![]);
    let d = separations(&[&rig.stage()])[0].clone();
    let new = d.result[1].vessel;

    // At once: the piece is its rest pose below the root, moving with it.
    let k = rig.vessel(new).kinematics;
    assert!(dist(k.position, [700_000.0 - DECOUPLER_BELOW_ROOT, 0.0, 0.0]) < 1e-6, "{:?}", k.position);
    assert_eq!(k.velocity, [10.0, 20.0, 30.0]);
    assert_eq!(k.rotation, up);

    // Frames that were in flight when the directive was sent describe one
    // vessel, the old one. The server follows it and carries the piece.
    for step in 1..=5 {
        let at = [700_000.0 + step as f64, 3.0 * step as f64, 0.0];
        let out = rig.frame_having_applied(0, &[(v, kinematics_at(at, up))], vec![]);
        assert!(frame_output(&out).event_results.is_empty());
        assert_eq!(rig.core.separations_pending(), 1);
        assert_eq!(rig.vessel(v).kinematics.position, at);
        let k = rig.vessel(new).kinematics;
        assert!(dist(k.position, [at[0] - DECOUPLER_BELOW_ROOT, at[1], 0.0]) < 1e-6, "step {step}: {:?}", k.position);
    }
    // Turned over: the piece is on the other side.
    let down = [0.0, -h, 0.0, h];
    rig.frame_having_applied(0, &[(v, kinematics_at([700_000.0, 0.0, 0.0], down))], vec![]);
    let k = rig.vessel(new).kinematics;
    assert!(dist(k.position, [700_000.0 + DECOUPLER_BELOW_ROOT, 0.0, 0.0]) < 1e-6, "{:?}", k.position);
    assert_eq!(k.rotation, down);

    // The client carries it out: its frames now describe both, and the
    // server stops placing the piece.
    let piece_at = [699_990.0, 5.0, 5.0];
    rig.frame_having_applied(d.id, &[(v, kinematics_at([700_010.0, 0.0, 0.0], up)), (new, kinematics_at(piece_at, up))], vec![]);
    assert_eq!(rig.core.separations_pending(), 0);
    assert_eq!(rig.vessel(new).kinematics.position, piece_at);
    rig.frame_having_applied(d.id, &[(v, kinematics_at([700_020.0, 0.0, 0.0], up))], vec![]);
    assert_eq!(rig.vessel(new).kinematics.position, piece_at, "a vessel a frame does not mention is left alone");
}

#[test]
#[ignore = "Task 8: the window is of the client's kinematics, which the server no longer reads (D30)"]
fn a_quicksave_in_the_window_saves_both_vessels_where_they_are_still_joined() {
    let mut rig = Rig::new("save-window", "slice");
    let v = rig.vessel;
    rig.stage();
    let d = separations(&[&rig.stage()])[0].clone();
    let new = d.result[1].vessel;

    let out = rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    let snapshot = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SnapshotRequest(s)) => Some(s.id),
            _ => None,
        })
        .expect("the save waits for KSP's snapshot");

    // KSP has not carried the directive out (it is paused, say): its
    // snapshot has the one vessel it still has.
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let k = kinematics_at([700_100.0, 0.0, 0.0], [0.0, h, 0.0, h]);
    let mut input = rig.input(&[(v, k.clone())], vec![], 0);
    input.snapshots = vec![cp::Snapshot { id: snapshot, vessels: vec![cp::VesselSnapshot { vessel: v, kinematics: Some(k), parts: vec![] }] }];
    let out = rig.control(cp::client_to_server::Kind::Frame(input));
    assert_eq!(result(&out).status, cp::Status::Ok as i32, "the save completes; it does not wait for the separation");
    assert_eq!(rig.core.separations_pending(), 1);

    let saved = save::read_with(rig.core.catalog(), &rig.data_dir.join("saves/quicksave.nvs")).unwrap();
    assert_eq!(saved.vessels.len(), 2, "the save is of the server's world, which is already two vessels");
    assert_eq!(saved.vessels[&v].kinematics.position, [700_100.0, 0.0, 0.0]);
    let piece = &saved.vessels[&new];
    assert!(dist(piece.kinematics.position, [700_100.0 - DECOUPLER_BELOW_ROOT, 0.0, 0.0]) < 1e-6, "{:?}", piece.kinematics.position);
    assert_eq!(piece.kinematics.velocity, saved.vessels[&v].kinematics.velocity, "joined: moving as one");
    assert_eq!(save::structure_hash(piece), d.result[1].structure_hash);
    assert_eq!(save::structure_hash(&saved.vessels[&v]), d.result[0].structure_hash);

    // Loading it gives the client two vessels to materialise, under the ids
    // the directive announced, and nothing left to carry out.
    let out = rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert_eq!(rig.core.separations_pending(), 0, "a directive does not outlive its timeline");
    let reconcile = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Reconcile(r)) => Some(r.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(reconcile.vessels.iter().map(|x| x.vessel).collect::<Vec<_>>(), vec![v, new]);
    assert_eq!(reconcile.last_separation, d.id);
    assert_eq!(reconcile.vessels[1].structure_hash, d.result[1].structure_hash);
}

#[test]
fn an_event_that_crossed_a_directive_is_superseded_and_changes_nothing() {
    let mut rig = Rig::new("crossed", "slice");
    let (v, parts) = (rig.vessel, rig.parts.clone());
    rig.stage();
    let d = separations(&[&rig.stage()])[0].clone();
    let new = d.result[1].vessel;
    let before = rig.world().vessels.clone();

    // Sent by a client that had not seen the directive: about the vessel as
    // it was. Each names a vessel the server has since separated.
    let crossed = vec![
        cp::event::Kind::VesselSplit(cp::VesselSplit { vessel: v, new_vessels: vec![cp::PartSet { parts: parts[5..].to_vec(), kinematics: None }] }),
        cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: parts[6] }),
        cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: parts[3] }),
        cp::event::Kind::VesselDestroyed(cp::VesselDestroyed { vessel: v }),
        cp::event::Kind::VesselsDocked(cp::VesselsDocked { a: 99, port_a: 1, b: v, port_b: parts[0] }),
    ];
    let n = crossed.len();
    let out = rig.frame_having_applied(0, &[], crossed.clone());
    let results = &frame_output(&out).event_results;
    assert_eq!(results.len(), n);
    for r in results {
        assert_eq!(r.status, cp::Status::Superseded as i32, "{}", r.message);
        assert!(r.message.contains("separated by directive 1") && r.vessels.is_empty());
    }
    let unchanged = |a: &std::collections::BTreeMap<u32, Vessel>, b: &std::collections::BTreeMap<u32, Vessel>| {
        a.len() == b.len() && a.iter().zip(b).all(|((ia, va), (ib, vb))| ia == ib && va.part_ids() == vb.part_ids() && va.revision == vb.revision)
    };
    assert!(unchanged(&rig.world().vessels, &before), "no structure moved");
    assert_eq!(rig.core.separations_pending(), 1);

    // What is not about structure is not held back: the root side's
    // situation is the old vessel's.
    let out = rig.frame_having_applied(0, &[], vec![cp::event::Kind::SituationChanged(cp::SituationChanged { vessel: v, situation: cp::Situation::SubOrbital as i32 })]);
    assert_eq!(frame_output(&out).event_results[0].status, cp::Status::Ok as i32);

    // Once the client has taken the directive's identities, it reports
    // what it finds against them, and that is applied.
    let out = rig.frame_having_applied(
        d.id,
        &[],
        vec![
            cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: new, part: parts[6] }),
            cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: parts[3] }),
        ],
    );
    assert!(frame_output(&out).event_results.iter().all(|r| r.status == cp::Status::Ok as i32));
    assert_eq!(rig.vessel(new).part_ids(), parts[4..6].to_vec());
    assert_eq!(rig.vessel(v).part_ids(), parts[..3].to_vec());
}

#[test]
fn a_directive_does_not_outlive_its_timeline_its_scene_or_its_client() {
    for how in ["revert", "leave flight", "disconnect"] {
        let mut rig = Rig::new(&format!("outlive-{}", how.replace(' ', "-")), "slice");
        rig.stage();
        let d = separations(&[&rig.stage()])[0].clone();
        assert_eq!(rig.core.separations_pending(), 1);
        match how {
            "revert" => {
                let out = rig.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
                assert_eq!(result(&out).status, cp::Status::Ok as i32);
                assert_eq!(rig.world().vessels.len(), 1, "the launch state is one vessel");
            }
            "leave flight" => {
                rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 }));
                assert_eq!(rig.world().vessels.len(), 2, "the world keeps both");
            }
            _ => {
                rig.feed(Input::ControlClosed(KSP));
            }
        }
        assert_eq!(rig.core.separations_pending(), 0, "{how}");
        let _ = d;
    }
}

#[test]
fn separations_are_numbered_once_and_a_desired_world_says_which_it_includes() {
    let mut rig = Rig::new("numbered", "drop-tanks");
    let v = rig.vessel;
    rig.stage();
    // Two decouplers in one stage: two directives, each with the world as
    // the one before left it.
    let out = rig.stage();
    let ds = separations(&[&out]);
    assert_eq!(ds.iter().map(|d| d.id).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(ds[0].result[0].parts.len(), 6);
    assert_eq!(ds[1].result[0].parts.len(), 4, "the second separates what the first left");
    assert_eq!(ds[1].result[0].structure_hash, save::structure_hash(rig.vessel(v)));
    assert_eq!(rig.world().vessels.len(), 3);
    assert_eq!(rig.core.separations_pending(), 2);

    // A desired world sent in the window names the last directive it
    // includes, so the client applies the two in the order they were sent.
    let out = rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    let reconcile = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Reconcile(r)) => Some(r.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(reconcile.last_separation, 2);
    assert_eq!(reconcile.vessels.len(), 3);

    // Applied one at a time.
    rig.frame_having_applied(1, &[], vec![]);
    assert_eq!(rig.core.separations_pending(), 1);
    rig.frame_having_applied(2, &[], vec![]);
    assert_eq!(rig.core.separations_pending(), 0);

    // Ids go on from there after a revert: none is reused by this server.
    rig.command(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
    rig.frame(&[], vec![]);
    rig.stage();
    let ds = separations(&[&rig.stage()]);
    assert_eq!(ds.iter().map(|d| d.id).collect::<Vec<_>>(), vec![3, 4]);
    // A client still reporting the old count has applied neither.
    rig.frame_having_applied(2, &[], vec![]);
    assert_eq!(rig.core.separations_pending(), 2);
}

#[test]
fn a_decoupler_that_is_its_vessels_root_separates_nothing() {
    let mut rig = Rig::new("root-decoupler", "slice");
    let parts = rig.parts.clone();
    rig.stage();
    let d = separations(&[&rig.stage()])[0].clone();
    let new = d.result[1].vessel;
    rig.frame_having_applied(d.id, &[], vec![]);
    // The piece's root is the decoupler. Staging the piece again (it has no
    // stages left) is refused; nothing is sent.
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: new }));
    let out = rig.stage();
    assert_eq!(result(&out).status, cp::Status::Refused as i32);
    assert!(separations(&[&out]).is_empty());
    assert_eq!(rig.vessel(new).root(), parts[4]);
}

/// AERO-4 (aero plan Decision 11, Review Focus 5): a separation inside the
/// rebuild interval still gives both vessels their models, in the
/// directive itself: `vessel`'s first, then the new one's, each of exactly
/// that vessel's parts, built after the split. (The two-stage craft's
/// parts have no placements, so its shape is degenerate; which models are
/// sent does not depend on it.)
#[test]
fn separate_carries_both_models_inside_the_rebuild_window() {
    let mut rig = Rig::new("aero-window", "two-stage");
    let v = rig.vessel;
    let (_, launched) = rig.core.aero_models().get(v).map(|(m, n)| (m.clone(), n)).expect("built at launch");
    while rig.ut < 0.1 - 1e-9 {
        rig.frame(&[], vec![]);
    }
    assert!(rig.ut < nova_server::aero::REBUILD_INTERVAL_S, "inside the interval since the launch's build");
    // The booster engine, then the decoupler.
    assert!(separations(&[&rig.stage()]).is_empty());
    let out = rig.stage();
    let d = separations(&[&out]).pop().expect("a Separate");
    let new = d.result[1].vessel;
    let vessels: Vec<u32> = d.aero.iter().map(|m| m.vessel).collect();
    assert_eq!(vessels, vec![v, new], "`vessel`'s model, then the new one's");
    for m in &d.aero {
        let parts: Vec<u32> = m.parts.iter().map(|p| p.part).collect();
        assert_eq!(parts, rig.vessel(m.vessel).part_ids(), "vessel {}'s model is of its own parts", m.vessel);
        assert!(m.serial > launched, "built after the split: {} after {launched}", m.serial);
        assert_eq!(rig.core.aero_models().get(m.vessel).map(|(_, n)| n), Some(m.serial), "the model the server holds");
        assert!(nova_server::aero::model_from_proto(m).is_some());
    }
    assert!(rig.core.aero_pending().is_empty(), "both models went with the directive");
    // The frames after send nothing more for them.
    let mut set = 0;
    for _ in 0..100 {
        let out = rig.frame(&[], vec![]);
        set += out.control.iter().filter(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::SetAeroModel(_)))).count();
    }
    assert_eq!(set, 0, "nothing to rebuild: the Separate's models are of the shapes as they are");
}

// ---- Physics-decided: explicit results, no guessing ---------------------------

#[test]
fn a_destroyed_root_is_refused_unless_the_client_says_where_every_survivor_went() {
    let mut rig = Rig::new("root", "two-stage");
    let (v, parts) = (rig.vessel, rig.parts.clone());
    let before = rig.world().clone();

    // The root part alone: which of what hung from it is the vessel now?
    // The server will not choose.
    let out = rig.frame(&[], vec![cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: parts[0] })]);
    let r = &frame_output(&out).event_results[0];
    assert_eq!(r.status, cp::Status::InvalidArgument as i32);
    assert!(r.message.contains(&format!("part {} still has part {} attached", parts[0], parts[1])), "{}", r.message);
    assert_eq!(frame_state_aside(&rig.world().vessels), frame_state_aside(&before.vessels), "the world is unchanged");
    assert_eq!(rig.world().active_vessel, v);

    // A split that tries to take the root's side away is refused too.
    let out = rig.frame(&[], vec![cp::event::Kind::VesselSplit(cp::VesselSplit { vessel: v, new_vessels: vec![cp::PartSet { parts: vec![parts[0]], kinematics: None }] })]);
    assert_eq!(frame_output(&out).event_results[0].status, cp::Status::InvalidArgument as i32);
    assert_eq!(frame_state_aside(&rig.world().vessels), frame_state_aside(&before.vessels));

    // Said in full, as KSP does it: every part on the root becomes the root
    // of a vessel of its own, and then the root is gone, alone.
    let rtg = vec![parts[1]];
    let rest = parts[2..].to_vec();
    let out = rig.frame(
        &[],
        vec![
            cp::event::Kind::VesselSplit(cp::VesselSplit {
                vessel: v,
                new_vessels: vec![cp::PartSet { parts: rtg.clone(), kinematics: None }, cp::PartSet { parts: rest.clone(), kinematics: None }],
            }),
            cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: v, part: parts[0] }),
        ],
    );
    let results = &frame_output(&out).event_results;
    assert!(results.iter().all(|r| r.status == cp::Status::Ok as i32), "{results:?}");
    let split = &results[0];
    assert_eq!(split.vessels.iter().map(|i| i.parts.clone()).collect::<Vec<_>>(), vec![vec![parts[0]], rtg, rest]);
    assert!(results[1].vessels.is_empty(), "the vessel ended with its root: nothing stands in its place");
    assert!(!rig.world().vessels.contains_key(&v));
    assert_eq!(rig.world().vessels.len(), 2);
    let ids: Vec<u32> = rig.world().vessels.keys().copied().collect();
    assert_eq!(ids, vec![split.vessels[1].vessel, split.vessels[2].vessel], "survivors have new ids");
    assert!(ids.iter().all(|id| *id != v), "nothing inherits the identity");
    // Which of them the player flies now is the server's choice, by rule:
    // neither can be controlled, and wreckage is not flown. Nothing else is
    // near: the flight ends, at the tracking station, and the player is
    // told why. All of it after the FrameOutput that answers the events.
    assert_eq!(rig.world().active_vessel, 0);
    assert_eq!(rig.world().scene, nova_server::world::Scene::TrackingStation);
    assert!(active_directives(&out).is_empty(), "no vessel is named: the scene is left");
    let kinds: Vec<&str> = out
        .control
        .iter()
        .map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Frame(_)) => "frame",
            Some(cp::server_to_client::Kind::Notice(_)) => "notice",
            Some(cp::server_to_client::Kind::EnterScene(_)) => "scene",
            Some(cp::server_to_client::Kind::Reconcile(_)) => "world",
            _ => "other",
        })
        .filter(|k| *k != "other")
        .collect();
    assert_eq!(kinds, vec!["frame", "notice", "scene", "world"]);
    let notice = notices(&out).pop().unwrap();
    assert!(notice.contains("was destroyed") && notice.contains("flight has ended"), "{notice}");
    let world = reconciles(&out).pop().unwrap();
    assert_eq!((world.active_vessel, world.vessels.len()), (0, 0));
    assert_eq!(world.ghosts.iter().map(|g| g.vessel).collect::<Vec<_>>(), ids, "the wreckage is still in the world, on rails");
    assert!(rig.world().vessels.values().all(|v| v.on_rails()));
}

fn notices(out: &Output) -> Vec<String> {
    out.control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Notice(n)) => Some(n.text.clone()),
            _ => None,
        })
        .collect()
}

// ---- The active vessel is the server's choice ----------------------------------

/// The SetActiveVessel directives in `out`; each must come after the
/// FrameOutput, if there is one: its event results are what introduce the
/// vessel named.
fn active_directives(out: &Output) -> Vec<u32> {
    let mut frame_seen = false;
    let has_frame = out.control.iter().any(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::Frame(_))));
    let mut found = Vec::new();
    for (_, m) in &out.control {
        match &m.kind {
            Some(cp::server_to_client::Kind::Frame(_)) => frame_seen = true,
            Some(cp::server_to_client::Kind::SetActiveVessel(a)) => {
                assert!(frame_seen || !has_frame, "SetActiveVessel was sent before the FrameOutput");
                found.push(a.vessel);
            }
            _ => {}
        }
    }
    found
}

fn reconciles(out: &Output) -> Vec<cp::Reconcile> {
    out.control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Reconcile(r)) => Some(r.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_switch_is_asked_of_the_server_and_granted_with_a_directive_not_a_desired_world() {
    let mut rig = Rig::new("switch", "two-stage");
    let v = rig.vessel;
    let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: "probe".into(), ..Default::default() }));
    let probe = result(&out).vessel;
    assert_eq!(rig.world().active_vessel, probe, "the last launch is active");
    assert_eq!(reconciles(&out).last().unwrap().active_vessel, probe, "a desired world says which vessel is flown");
    assert!(active_directives(&out).is_empty(), "and then no directive repeats it");

    let out = rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: v }));
    assert_eq!(result(&out).status, cp::Status::Ok as i32);
    assert_eq!(rig.world().active_vessel, v);
    assert_eq!(active_directives(&out), vec![v]);
    assert!(reconciles(&out).is_empty(), "no vessel is restated for a switch");
    let directive_at = out.control.iter().position(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::SetActiveVessel(_)))).unwrap();
    let result_at = out.control.iter().position(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::Result(_)))).unwrap();
    assert!(directive_at < result_at, "the effect comes before the result");

    // To the vessel already flown: nothing to say.
    let out = rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: v }));
    assert_eq!(result(&out).status, cp::Status::Ok as i32);
    assert!(active_directives(&out).is_empty());

    // To no vessel: refused, and the client is told nothing, so KSP stays
    // where the server has it.
    let out = rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: 999 }));
    assert_eq!(result(&out).status, cp::Status::UnknownTarget as i32);
    assert!(active_directives(&out).is_empty());
    assert_eq!(rig.world().active_vessel, v);

    // The controls a frame carries do not choose the active vessel either.
    let mut input = rig.input(&[], vec![], u32::MAX);
    input.controls = Some(cp::Controls { vessel: probe, throttle: 0.5, ..Default::default() });
    let out = rig.control(cp::client_to_server::Kind::Frame(input));
    assert_eq!(rig.world().active_vessel, v);
    assert!(active_directives(&out).is_empty());
}

#[test]
fn when_the_active_vessel_ends_the_server_chooses_the_next_by_rule_and_tells_the_client() {
    let mut rig = Rig::new("choose", "two-stage");
    let (a, parts) = (rig.vessel, rig.parts.clone());
    let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: "probe".into(), ..Default::default() }));
    let probe = result(&out).vessel;
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: a }));

    // A vessel that is not the active one ends: nothing changes.
    let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: "probe".into(), ..Default::default() }));
    let spare = result(&out).vessel;
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: a }));
    let out = rig.frame(&[], vec![cp::event::Kind::VesselDestroyed(cp::VesselDestroyed { vessel: spare })]);
    assert_eq!(rig.world().active_vessel, a);
    assert!(active_directives(&out).is_empty());

    // The active vessel's root is destroyed. Neither piece can be
    // controlled, so neither is flown, massive as one is: the nearest
    // vessel that can be controlled and is stable is, which is the probe
    // standing beside it.
    let (rtg, rest) = (vec![parts[1]], parts[2..].to_vec());
    let out = rig.frame(
        &[],
        vec![
            cp::event::Kind::VesselSplit(cp::VesselSplit {
                vessel: a,
                new_vessels: vec![cp::PartSet { parts: rtg, kinematics: None }, cp::PartSet { parts: rest, kinematics: None }],
            }),
            cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: a, part: parts[0] }),
        ],
    );
    let split = frame_output(&out).event_results[0].clone();
    let (small, large) = (split.vessels[1].vessel, split.vessels[2].vessel);
    assert!(rig.world().vessel_mass(large) > rig.world().vessel_mass(probe));
    let roster = &rig.world().roster;
    assert!(!rig.vessel(large).controllable(roster) && !rig.vessel(small).controllable(roster) && rig.vessel(probe).controllable(roster));
    assert_eq!(rig.world().active_vessel, probe);
    assert_eq!(active_directives(&out), vec![probe], "one directive, after the results");
    assert!(reconciles(&out).is_empty());
    assert_eq!(notices(&out).len(), 1, "the player is told which vessel is flown now");
    assert_eq!(rig.world().scene, nova_server::world::Scene::Flight);

    // The player terminates the vessel being flown. Only wreckage is left:
    // the flight ends at the tracking station, with the wreckage as ghosts.
    let out = rig.command(cp::command::Op::Terminate(cp::Terminate { vessel: probe }));
    assert_eq!(result(&out).status, cp::Status::Ok as i32);
    assert_eq!(rig.world().active_vessel, 0);
    assert_eq!(rig.world().scene, nova_server::world::Scene::TrackingStation);
    let reconcile = reconciles(&out).pop().unwrap();
    assert_eq!((reconcile.active_vessel, reconcile.vessels.len()), (0, 0));
    assert_eq!(reconcile.ghosts.iter().map(|g| g.vessel).collect::<Vec<_>>(), vec![small, large]);
    assert!(active_directives(&out).is_empty());
    assert!(notices(&out).pop().unwrap().contains("was terminated"));
}

#[test]
fn choose_active_skips_an_empty_pod() {
    // CMD-10: a crewed pod nobody can fly is not controllable, so the
    // server never hands it to the player after a break-up.
    let mut rig = Rig::new("empty-pod", "two-stage");
    let (a, parts) = (rig.vessel, rig.parts.clone());
    // Every kerbal is lost, so the next pod flies empty.
    for crew in [["Jebediah Kerman", "Bob Kerman"], ["Valentina Kerman", "Bill Kerman"]] {
        let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: "lone-pod".into(), crew: crew.iter().enumerate().map(|(seat, s)| cp::LaunchSeatPick { slot: 0, part: 1, seat: seat as u32, kerbal: s.to_string() }).collect(), ..Default::default() }));
        let pod = result(&out).vessel;
        assert!(rig.vessel(pod).controllable(&rig.world().roster), "a pilot at Flight Controls");
        assert_eq!(result(&rig.command(cp::command::Op::Terminate(cp::Terminate { vessel: pod }))).status, cp::Status::Ok as i32);
    }
    let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: "lone-pod".into(), ..Default::default() }));
    let pod = result(&out).vessel;
    let out = rig.command(cp::command::Op::Launch(cp::Launch { craft: "probe".into(), ..Default::default() }));
    let probe = result(&out).vessel;
    assert!(pod < probe, "the pod is the lower id: equally near, it would be chosen first if it could be");
    assert_eq!(rig.vessel(pod).crew_count(), 0);
    assert!(!rig.vessel(pod).controllable(&rig.world().roster));
    assert_eq!(rig.vessel(pod).kind, nova_server::world::VesselKind::Debris, "an empty pod is debris");
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: a }));
    assert_eq!(rig.world().active_vessel, a);

    // The active vessel's root is destroyed: neither piece can be
    // controlled. The empty pod stands as near as the probe; the probe is flown.
    let out = rig.frame(
        &[],
        vec![
            cp::event::Kind::VesselSplit(cp::VesselSplit {
                vessel: a,
                new_vessels: vec![cp::PartSet { parts: vec![parts[1]], kinematics: None }, cp::PartSet { parts: parts[2..].to_vec(), kinematics: None }],
            }),
            cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: a, part: parts[0] }),
        ],
    );
    assert!(frame_output(&out).event_results.iter().all(|r| r.status == cp::Status::Ok as i32));
    assert_eq!(rig.world().active_vessel, probe);
    assert_eq!(active_directives(&out), vec![probe]);
}

#[test]
fn the_choice_of_active_vessel_is_the_servers_on_every_timeline() {
    // After a quickload the split that made a piece is history the server
    // no longer holds: the rule still answers, from the vessels there are.
    let mut rig = Rig::new("choose-loaded", "two-stage");
    let (a, parts) = (rig.vessel, rig.parts.clone());
    rig.stage();
    let out = rig.stage();
    let booster = separations(&[&out])[0].result[1].vessel;
    rig.frame(&[], vec![]);
    let out = rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    let snapshot = out
        .control
        .iter()
        .find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SnapshotRequest(r)) => Some(r.id),
            _ => None,
        })
        .unwrap();
    let mut input = rig.input(&[], vec![], u32::MAX);
    input.snapshots = vec![cp::Snapshot { id: snapshot, vessels: vec![] }];
    let out = rig.control(cp::client_to_server::Kind::Frame(input));
    assert_eq!(result(&out).status, cp::Status::Ok as i32);
    let out = rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert_eq!(reconciles(&out).pop().unwrap().active_vessel, a, "a save holds which vessel was flown");
    rig.ut = rig.world().ut;
    let rest = parts[1..5].to_vec();
    let out = rig.frame(
        &[],
        vec![
            cp::event::Kind::VesselSplit(cp::VesselSplit { vessel: a, new_vessels: vec![cp::PartSet { parts: vec![parts[1]], kinematics: None }, cp::PartSet { parts: rest[1..].to_vec(), kinematics: None }] }),
            cp::event::Kind::PartDestroyed(cp::PartDestroyed { vessel: a, part: parts[0] }),
        ],
    );
    let results = &frame_output(&out).event_results;
    assert!(results.iter().all(|r| r.status == cp::Status::Ok as i32), "{results:?}");
    // Nothing left can be controlled: not the pieces of this break-up, and
    // not the booster separated long ago, which is no piece of it and is
    // heavier than either. No wreckage is flown: the flight ends.
    let upper = results[0].vessels[2].vessel;
    assert!(rig.world().vessel_mass(booster) > rig.world().vessel_mass(upper));
    assert_eq!(rig.world().active_vessel, 0);
    assert_eq!(rig.world().scene, nova_server::world::Scene::TrackingStation);
    assert!(active_directives(&out).is_empty());
    assert_eq!(reconciles(&out).pop().unwrap().ghosts.len(), 3);
}

// ---- End to end: the scripted client against a real server --------------------

fn server_parts(ui: &mut nova_scripted_client::TopicProbe) -> std::collections::BTreeMap<u32, Vec<u32>> {
    ui.subscribe(tp::TopicKind::Vessels, 0).unwrap();
    ui.sync().unwrap();
    let ids: Vec<u32> = ui.vessels.keys().copied().collect();
    for id in &ids {
        ui.subscribe(tp::TopicKind::VesselStructure, *id).unwrap();
    }
    ui.sync().unwrap();
    ids.iter().map(|id| (*id, ui.structures[id].parts.iter().map(|p| p.id).collect())).collect()
}

fn client_parts(c: &nova_scripted_client::ScriptedClient) -> std::collections::BTreeMap<u32, Vec<u32>> {
    c.vessels.iter().map(|(id, v)| (*id, v.parts.iter().map(|p| p.id).collect())).collect()
}

fn no_complaints(server: &TestServer) {
    let log = server.process.log_text();
    assert!(!log.contains("\"level\":\"ERROR\"") && !log.contains("\"level\":\"WARN\""), "{log}");
}

#[test]
fn the_client_takes_its_vessel_ids_from_the_directive_and_reports_no_split() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("two-stage").unwrap();
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(2.0).unwrap();
    let events_before = c.event_log.len();

    // The server answers the command only after it has split its world.
    c.stage().unwrap();
    let mut ui = server.probe();
    let on_server = server_parts(&mut ui);
    assert_eq!(on_server.len(), 2, "split on the server before the client has sent another frame");
    assert_eq!(c.vessels.len(), 1, "and before the client has done anything");
    assert_eq!(c.separations_waiting(), 1);
    let d = c.separations[0].clone();
    assert_eq!(on_server.keys().copied().collect::<Vec<_>>(), d.result.iter().map(|i| i.vessel).collect::<Vec<_>>());

    // One frame crosses (it still describes one vessel); then the client
    // carries the directive out.
    c.step().unwrap();
    assert_eq!(c.separations_applied, d.id);
    assert_eq!(client_parts(&c), on_server, "the client's vessels are the ones the directive announced");
    for identity in &d.result {
        assert_eq!(c.vessels[&identity.vessel].structure_hash, identity.structure_hash);
    }
    c.run_for(1.0).unwrap();
    // It was not reported back: no structure event was sent at all.
    let sent: Vec<&cp::Event> = c.event_log[events_before..].iter().map(|(e, _)| e).collect();
    assert!(sent.iter().all(|e| !matches!(e.kind, Some(cp::event::Kind::VesselSplit(_)) | Some(cp::event::Kind::PartDestroyed(_)))), "{sent:?}");
    assert_eq!((c.event_failures.len(), c.superseded.len()), (0, 0));
    assert_eq!(client_parts(&c), server_parts(&mut ui));
    // The ejection impulse moved the two apart: 500 N s to each side.
    let (upper, lower) = (&c.vessels[&v], &c.vessels[&d.result[1].vessel]);
    assert!(dist(upper.velocity, lower.velocity) > 0.1, "{:?} {:?}", upper.velocity, lower.velocity);

    // A quickload of a save made after it keeps both part trees: the hashes
    // the directive gave are the ones the Reconcile carries.
    c.quicksave().unwrap();
    let stats = c.stats;
    c.quickload().unwrap();
    assert_eq!((c.stats.kept, c.stats.rebuilt), (stats.kept + 2, stats.rebuilt));
    no_complaints(&server);
}

#[test]
fn a_desired_world_sent_in_the_window_finds_the_directive_already_applied() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("two-stage").unwrap();
    c.stage().unwrap();
    c.run_for(1.0).unwrap();
    c.stage().unwrap();
    assert_eq!(c.separations_waiting(), 1);
    let piece = c.separations[0].result[1].vessel;
    let stats = c.stats;
    // The player switches vessel and the scene is restated before KSP's
    // next physics frame: the Reconcile arrives with the directive still
    // waiting.
    c.command_ok(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: piece })).unwrap();
    assert_eq!(c.active_directives, vec![piece], "the switch itself is a directive naming a vessel the client will have");
    assert_eq!(c.separations_waiting(), 1, "and restates nothing");
    // A desired world for the scene, sent in the window.
    c.command_ok(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 })).unwrap();
    assert_eq!(c.separations_waiting(), 0, "the directive was sent first, so it is applied first");
    assert_eq!(c.active_vessel, piece);
    assert_eq!((c.stats.kept - stats.kept, c.stats.rebuilt, c.stats.materialised), (2, stats.rebuilt, stats.materialised), "both part trees are kept");
    c.run_for(0.5).unwrap();
    assert_eq!(c.vessels.len(), 2);
    assert!(c.vessels.contains_key(&v));
    assert_eq!((c.event_failures.len(), c.superseded.len()), (0, 0));
    no_complaints(&server);
}

#[test]
fn a_decoupler_destroyed_before_the_directive_arrives_leaves_both_sides_agreeing() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("two-stage").unwrap();
    c.stage().unwrap();
    c.run_for(1.0).unwrap();
    let ids: Vec<u32> = c.vessels[&v].parts.iter().map(|p| p.id).collect();
    let decoupler = ids[5];

    // The server separates at the decoupler. In the same frame, on the
    // client, the decoupler is destroyed: what hung from it is a piece of
    // its own, and KSP has reported that against the vessel as it knew it.
    c.stage().unwrap();
    c.destroy_part(v, decoupler);
    c.step().unwrap();
    assert_eq!(c.superseded.len(), 2, "the split and the destruction both crossed the directive");
    assert!(c.superseded.iter().all(|r| r.status == cp::Status::Superseded as i32));
    // The joint was not there to break. The client took the identities all
    // the same, and reports what it has against them.
    c.run_for(0.2).unwrap();
    assert_eq!(c.event_failures, vec![]);
    let mut ui = server.probe();
    let on_server = server_parts(&mut ui);
    assert_eq!(client_parts(&c), on_server, "the same vessels and parts on both sides");
    assert_eq!(on_server.len(), 2);
    assert_eq!(on_server[&v], ids[..5].to_vec(), "the root side is what the directive said");
    let announced = c.separations[0].result[1].vessel;
    assert!(!on_server.contains_key(&announced), "the vessel the directive announced ended with its root, the decoupler");
    let wreck = on_server.iter().find(|(id, _)| **id != v).unwrap();
    assert_eq!(wreck.1, &ids[6..].to_vec(), "what hung from the decoupler is a new vessel");
    assert!(*wreck.0 > announced);
    // The re-report was explicit: a split of the announced vessel, then its root.
    let kinds: Vec<&cp::event::Kind> = c.event_log.iter().rev().take(2).rev().filter_map(|(e, _)| e.kind.as_ref()).collect();
    assert!(matches!(kinds[0], cp::event::Kind::VesselSplit(s) if s.vessel == announced));
    assert!(matches!(kinds[1], cp::event::Kind::PartDestroyed(p) if p.vessel == announced && p.part == decoupler));
    let log = server.process.log_text();
    assert!(log.contains(&format!("part {decoupler} was not attached within vessel {v} any more")), "the server's log says the client could not break the joint");
    no_complaints(&server);
    // And the flight goes on.
    c.stage().unwrap();
    c.throttle = 1.0;
    c.run_for(1.0).unwrap();
    assert!(c.thrust(&c.vessels[&v]) > 0.0);
}

#[test]
fn a_joint_physics_broke_first_is_given_the_directives_identity() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("two-stage").unwrap();
    c.stage().unwrap();
    c.run_for(1.0).unwrap();
    let ids: Vec<u32> = c.vessels[&v].parts.iter().map(|p| p.id).collect();
    // The very joint the decoupler would break gives way, and the report
    // of that is on its way when the server stages.
    c.break_joint(v, ids[5]);
    c.stage().unwrap();
    c.step().unwrap();
    assert_eq!(c.superseded.len(), 1);
    c.run_for(0.2).unwrap();
    assert_eq!(c.event_failures, vec![]);
    let announced = c.separations[0].result[1].vessel;
    let mut ui = server.probe();
    let on_server = server_parts(&mut ui);
    assert_eq!(client_parts(&c), on_server);
    assert_eq!(on_server[&announced], ids[5..].to_vec(), "the piece physics made is the vessel the server announced");
    assert_eq!(on_server.len(), 2);
    no_complaints(&server);
}

#[test]
fn physics_breakage_is_reported_by_the_client_and_applied_as_told() {
    let server = TestServer::start(&[]);
    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("two-stage").unwrap();
    c.run_for(0.2).unwrap();
    let ids: Vec<u32> = c.vessels[&v].parts.iter().map(|p| p.id).collect();

    // A joint breaks with no directive: the client reports the split and
    // the server mints the id.
    c.break_joint(v, ids[6]);
    c.run_for(0.1).unwrap();
    // A part mid-tree is destroyed: its children are reported as pieces.
    c.destroy_part(v, ids[2]);
    c.run_for(0.1).unwrap();
    // The root is destroyed: every survivor is a new vessel and the old id ends.
    c.destroy_part(v, ids[0]);
    c.run_for(0.1).unwrap();
    assert_eq!(c.event_failures, vec![]);
    assert!(c.separations.is_empty(), "none of it was the server's decision");
    let mut ui = server.probe();
    let on_server = server_parts(&mut ui);
    assert!(!on_server.contains_key(&v));
    let mut pieces: Vec<Vec<u32>> = on_server.values().cloned().collect();
    pieces.sort();
    assert_eq!(pieces, vec![vec![ids[1]], vec![ids[3]], vec![ids[4], ids[5]], vec![ids[6], ids[7]]]);
    // The vessel ended with its root. None of the pieces can be controlled,
    // and wreckage is not flown: the server ended the flight, the client
    // followed it to the tracking station, and every piece is a ghost there
    // under the server's id.
    ui.subscribe(tp::TopicKind::Session, 0).unwrap();
    ui.sync().unwrap();
    let session = ui.session.unwrap();
    assert_eq!((session.active_vessel, session.scene), (0, tp::Scene::TrackingStation as i32));
    assert_eq!(c.active_vessel, 0);
    assert_eq!(c.scene, cp::Scene::TrackingStation);
    assert!(c.active_directives.is_empty());
    assert!(c.vessels.is_empty(), "nothing is materialised at the tracking station");
    assert_eq!(c.ghosts.keys().copied().collect::<Vec<_>>(), on_server.keys().copied().collect::<Vec<_>>());
    assert_eq!(c.notices.len(), 1, "{:?}", c.notices);
    no_complaints(&server);
}

/// The vessels with what attitude control works out frame by frame set
/// aside ([`nova_server::world::Vessel::without_frame_state`]).
/// The vessels without what changes step by step whatever happens: what
/// attitude control works out, and where the server's physics has moved
/// them over a frame's ticks.
fn frame_state_aside(vessels: &std::collections::BTreeMap<u32, nova_server::world::Vessel>) -> std::collections::BTreeMap<u32, nova_server::world::Vessel> {
    vessels
        .iter()
        .map(|(id, v)| {
            let mut v = v.without_frame_state();
            v.kinematics = nova_server::world::Kinematics { position: [0.0; 3], velocity: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3], ..v.kinematics };
            (*id, v)
        })
        .collect()
}
