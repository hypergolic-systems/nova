//! The real-time channel (architecture §4, §5.1, §5.11; design
//! `docs/superpowers/specs/2026-12-17-server-physics-design.md` §5.4;
//! `proto/nova_realtime.proto`): the player's input tagged by tick and kept
//! in a buffer, applied at its tick; snapshots every tick, with the `cut`
//! mark and the flown vessel's response model; the parts' state that is not
//! motion as PartUpdates on the control channel, joint gauges among it; and
//! the UDP socket, which drops what is not the session's.
//!
//! The core in-process on the fixture catalogue, and, for the socket, a
//! real server process.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use nova_physics::{Q, V3};
use nova_proto::control as cp;
use nova_proto::realtime as rp;
use nova_server::catalog::{Catalog, CraftDef, CraftPart, Placement};
use nova_server::core::{Config, Core, Input, Output};
use prost::Message as _;

mod common;
use common::flat_quads;

const KSP: u64 = 1;
const KERBIN: u32 = 1;
const DT: f64 = 0.02;

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-realtime-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A craft of the fixture's parts at rest poses (`[x, y]` in the craft's
/// frame, KSP's axes).
fn placed_craft(name: &str, parts: &[(&str, Option<usize>, Option<usize>, [f32; 2])]) -> CraftDef {
    use nova_proto::save as pb;
    CraftDef {
        name: name.into(),
        title: name.into(),
        root_height: 0.0,
        parts: parts
            .iter()
            .map(|&(part, parent, stage, [x, y])| CraftPart {
                part: part.into(),
                parent,
                stage,
                feeds: vec![],
                placement: Placement { org_pos: Some(pb::Vec3 { x, y, z: 0.0 }), org_rot: Some(pb::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }), attachment: None },
                tanks: None,
                antenna_relay: false, legs_extended: false,
                shape: Default::default(),
                seat_titles: Vec::new(),
                source: (0, 0),
            })
            .collect(),
    }
}

/// The fixture catalogue with test crafts:
/// - `wheel`: the reaction-wheel core (5000 N m each way on each axis) on
///   a full tank: a vessel whose answer to its stick is its wheel's, heavy
///   enough to turn a little each step;
/// - `stack`: a probe core on a tank, a decoupler (the first stage), a
///   tank and an engine.
fn catalog() -> Catalog {
    let mut catalog = Catalog::builtin().clone();
    catalog.insert_craft_for_test(placed_craft("wheel", &[("wheelCore", None, None, [0.0, 0.0]), ("boosterTank", Some(0), None, [0.0, -1.7])]));
    // `burner`: a probe core on a tank and an engine (the first stage);
    // `burner-dry` the same with its tank emptied by the player.
    let burner = [("wheelCore", None, None, [0.0, 0.0]), ("boosterTank", Some(0), None, [0.0, -1.7]), ("boosterEngine", Some(1), Some(0), [0.0, -3.8])];
    catalog.insert_craft_for_test(placed_craft("burner", &burner));
    let mut dry = placed_craft("burner-dry", &burner);
    dry.parts[1].tanks = Some(Vec::new());
    catalog.insert_craft_for_test(dry);
    catalog.insert_craft_for_test(placed_craft(
        "stack",
        &[
            ("probeCore", None, None, [0.0, 0.0]),
            ("boosterTank", Some(0), None, [0.0, -1.7]),
            ("decoupler", Some(1), Some(0), [0.0, -3.3]),
            ("boosterTank", Some(2), None, [0.0, -4.9]),
            ("boosterEngine", Some(3), Some(1), [0.0, -7.0]),
        ],
    ));
    catalog
}

struct Rig {
    core: Core,
    now: f64,
    next_command: u32,
    /// Every snapshot, oldest first.
    snapshots: Vec<rp::Snapshot>,
    /// Every PartUpdates, oldest first.
    updates: Vec<cp::PartUpdates>,
    /// Control messages KSP has been sent, its Welcome the first.
    received: u64,
}

impl Rig {
    fn new(name: &str) -> Rig {
        let config = Config {
            data_dir: data_dir(name),
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: format!("realtime-{name}"),
            topics_url: String::new(),
            log_path: String::new(),
            journal: false,
            nova_terrain: false,
            rules: Default::default(),
        };
        let mut rig = Rig { core: Core::with_catalog(config, catalog()), now: 0.0, next_command: 1, snapshots: Vec::new(), updates: Vec::new(), received: 0 };
        rig.feed(Input::ControlOpened(KSP));
        rig.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() })) }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        rig.command(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::geometry_report()));
        rig
    }

    /// `craft` in a 700 km orbit, flown, held by the server's physics,
    /// still.
    fn in_orbit(name: &str, craft: &str) -> (Rig, u32) {
        let mut rig = Rig::new(name);
        let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() };
        let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: craft.into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }));
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        rig.tick();
        rig.tick();
        assert!(rig.core.physics().holds(v), "held by the server's physics");
        (rig, v)
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        self.received += out.control.iter().filter(|(c, _)| *c == KSP).count() as u64;
        for (_, m) in &out.control {
            match &m.kind {
                Some(cp::server_to_client::Kind::TerrainWanted(w)) => {
                    let quads = flat_quads(w, self.core.bodies(), 0.0);
                    let id = self.next_command;
                    self.next_command += 1;
                    let out = self.core.handle(self.now, Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(cp::command::Op::TerrainQuads(quads)) })) }));
                    self.received += out.control.iter().filter(|(c, _)| *c == KSP).count() as u64;
                    self.snapshots.extend(out.realtime);
                }
                Some(cp::server_to_client::Kind::PartUpdates(u)) => self.updates.push(u.clone()),
                _ => {}
            }
        }
        self.snapshots.extend(out.realtime.iter().cloned());
        out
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

    /// One tick; its snapshot.
    fn tick(&mut self) -> rp::Snapshot {
        let before = self.core.tick();
        let out = self.feed(Input::Tick);
        assert_eq!(self.core.tick(), before + 1, "the clock runs");
        out.realtime.last().cloned().expect("a snapshot every tick")
    }

    /// A datagram from KSP carrying `samples` (each for the vessel flown
    /// unless it names one), with the session's key and timeline.
    fn send(&mut self, samples: Vec<rp::ControlSample>) -> Output {
        let flown = self.core.world().active_vessel;
        let samples = samples.into_iter().map(|s| if s.vessel == 0 { rp::ControlSample { vessel: flown, ..s } } else { s }).collect();
        let packet = rp::ClientPacket { client_time: 0.0, session_key: self.core.session_key().expect("a session"), epoch: self.core.epoch(), samples };
        self.feed(Input::Realtime(packet))
    }

    fn angular_velocity(&self, v: u32) -> [f64; 3] {
        self.core.world().vessels[&v].kinematics.angular_velocity
    }
}

fn stick(tick: u64, pitch: f32) -> rp::ControlSample {
    rp::ControlSample { tick, pitch, ..Default::default() }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// The change of a vessel's rate over each of the next `n` ticks.
fn rate_changes(rig: &mut Rig, v: u32, n: usize) -> Vec<f64> {
    (0..n)
        .map(|_| {
            let before = rig.angular_velocity(v);
            rig.tick();
            norm(sub(rig.angular_velocity(v), before))
        })
        .collect()
}

// ---- The input buffer ---------------------------------------------------------

/// Architecture §5.1: the sample tagged for tick t is applied at tick t,
/// and at no other: the wheel turns the vessel in that tick's step and not
/// in the one before. Released for t+1, it stops turning it at t+1.
#[test]
fn input_applies_on_its_tick() {
    let (mut rig, v) = Rig::in_orbit("on-its-tick", "wheel");
    let t = rig.core.tick() + 3;
    rig.send(vec![stick(t, 1.0), stick(t + 1, 0.0)]);
    let changes = rate_changes(&mut rig, v, 4);
    // Ticks t-2, t-1, t, t+1.
    assert_eq!(changes[0], 0.0, "nothing before its tick");
    assert_eq!(changes[1], 0.0, "nothing the tick before (t-1)");
    assert!(changes[2] > 1e-4, "the step of tick t turns it: {changes:?}");
    assert!(changes[3] < 1e-9 * changes[2], "and the stick released for t+1 turns it no more: {changes:?}");
    assert_eq!(rig.snapshots.last().unwrap().last_input_tick, t + 1);
}

/// Architecture §6: samples tagged for ticks after a pause began are for no
/// tick the player meant; the server lets them go on SetPaused, and after
/// the pause only samples sent afresh turn the vessel.
#[test]
fn a_pause_lets_go_of_the_samples_ahead() {
    let (mut rig, v) = Rig::in_orbit("pause-samples", "wheel");
    let t = rig.core.tick();
    rig.send((1..=10).map(|i| stick(t + i, 1.0)).collect());
    rig.command(cp::command::Op::SetPaused(cp::SetPaused { paused: true }));
    rig.command(cp::command::Op::SetPaused(cp::SetPaused { paused: false }));
    assert!(rate_changes(&mut rig, v, 5).iter().all(|c| *c == 0.0), "a sample from before the pause was applied");
    rig.send(vec![stick(rig.core.tick() + 1, 1.0)]);
    assert!(rate_changes(&mut rig, v, 1)[0] > 1e-4, "a fresh sample after it is");
}

/// Architecture §5.1: a sample sent again (each packet repeats the three
/// before it) changes nothing: the same inputs once or many times give the
/// same world and the same snapshots, bit for bit.
#[test]
fn repeated_samples_are_idempotent() {
    let run = |name: &str, repeats: usize| -> (Vec<u8>, Vec<rp::Snapshot>) {
        let (mut rig, _) = Rig::in_orbit(name, "wheel");
        let t0 = rig.core.tick();
        let samples: Vec<rp::ControlSample> = (1..=12u64).map(|i| stick(t0 + i, if i % 4 < 2 { 0.5 } else { -0.25 })).collect();
        rig.snapshots.clear();
        for i in 0..samples.len() {
            // As KSP sends them: each packet the newest and the three
            // before it, `repeats` times over.
            let packet: Vec<rp::ControlSample> = samples[i.saturating_sub(3)..=i].iter().rev().cloned().collect();
            for _ in 0..repeats {
                rig.send(packet.clone());
            }
            rig.tick();
        }
        (nova_server::save::encode(rig.core.world()), rig.snapshots.clone())
    };
    let (once, snaps_once) = run("once", 1);
    let (thrice, snaps_thrice) = run("thrice", 3);
    assert!(snaps_once.iter().any(|s| s.response.as_ref().is_some_and(|r| r.controls.as_ref().is_some_and(|c| c.pitch != 0.0))), "the samples were applied");
    assert_eq!(once, thrice, "the same world");
    assert_eq!(snaps_once, snaps_thrice, "the same snapshots");
}

/// Architecture §5.1: a sample that arrives after its tick is dropped, and
/// the latest earlier input stays in force.
#[test]
fn late_sample_dropped() {
    let (mut rig, v) = Rig::in_orbit("late", "wheel");
    let t = rig.core.tick() + 1;
    rig.send(vec![stick(t, 0.5)]);
    let held = rate_changes(&mut rig, v, 1)[0];
    assert!(held > 0.0);
    // Too late: for the tick just run, and for the one before.
    rig.send(vec![stick(t, -1.0), stick(t - 1, 1.0)]);
    let snap = rig.tick();
    assert_eq!(snap.last_input_tick, t, "the late samples were not applied");
    // The half stick still holds: each step turns it by as much.
    let after = rate_changes(&mut rig, v, 3);
    for d in after {
        assert!((d - held).abs() < 1e-9 * held.max(1.0), "{d} against {held}");
    }
    let r = rig.snapshots.last().unwrap().response.clone().expect("a response model");
    assert_eq!(r.controls.unwrap().pitch, 0.5);
}

/// The player's input is the session's: when the client goes and another
/// is welcomed, the stick the last one held, and what it had buffered, are
/// let go.
#[test]
fn a_new_session_starts_with_the_stick_let_go() {
    let (mut rig, v) = Rig::in_orbit("new-session", "wheel");
    let t = rig.core.tick();
    // Held hard over, and more buffered for later ticks.
    rig.send(vec![stick(t + 1, 1.0), stick(t + 3, 1.0), stick(t + 4, 1.0)]);
    assert!(rate_changes(&mut rig, v, 1)[0] > 0.0);
    rig.feed(Input::ControlClosed(KSP));
    rig.feed(Input::ControlOpened(KSP));
    rig.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() })) }));
    let changes = rate_changes(&mut rig, v, 4);
    assert!(changes.iter().all(|d| *d < 1e-12), "nothing of the last session's stick: {changes:?}");
    assert_eq!(rig.snapshots.last().unwrap().last_input_tick, 0);
}

/// The input is for the vessel flown: when another is flown, what was held
/// and buffered for the last one (the throttle included, and what it would
/// cost, CMD-4) is not applied to it.
#[test]
fn another_vessel_flown_starts_with_the_stick_let_go() {
    let (mut rig, a) = Rig::in_orbit("switch", "wheel");
    let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, mean_anomaly_at_epoch: 1.0e-4, ..Default::default() };
    let b = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "wheel".into(), name: "B".into(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: false }));
    rig.tick();
    rig.tick();
    assert!(rig.core.physics().holds(b), "the other is near enough to be in the physics");
    let t = rig.core.tick();
    let throttled = rp::ControlSample { throttle: 1.0, ..stick(0, 1.0) };
    rig.send((1..=6).map(|i| rp::ControlSample { tick: t + i, ..throttled }).collect());
    rig.tick();
    assert_eq!(rig.core.world().vessels[&a].throttle, 1.0);
    let (before, store) = (rig.angular_velocity(b), rig.core.world().vessels[&b].throttle);
    rig.command(cp::command::Op::SwitchTo(cp::SwitchTo { vessel: b }));
    assert_eq!(rig.core.world().active_vessel, b);
    for _ in 0..4 {
        rig.tick();
    }
    assert!(norm(sub(rig.angular_velocity(b), before)) < 1e-12, "the last vessel's stick does not turn this one");
    assert_eq!(rig.core.world().vessels[&b].throttle, store, "nor its throttle open it");
    assert_eq!(rig.snapshots.last().unwrap().last_input_tick, 0);
}

/// Architecture §4, §5.1 (Review Focus 3): a datagram with a wrong key,
/// from another timeline, with no session, with samples beyond what is
/// kept, or with numbers that are not numbers moves nothing it should not
/// and never panics: the world after is the one a run without them makes.
#[test]
fn bad_key_or_epoch_or_garbage_ignored() {
    let run = |name: &str, hostile: bool| -> Vec<u8> {
        let (mut rig, _) = Rig::in_orbit(name, "wheel");
        let t = rig.core.tick();
        let key = rig.core.session_key().unwrap();
        let epoch = rig.core.epoch();
        if hostile {
            // For a tick the sane sample below does not overwrite.
            let wild = rp::ControlSample { tick: t + 2, pitch: 1.0, yaw: 1.0, roll: 1.0, x: 1.0, y: 1.0, z: 1.0, throttle: 1.0, vessel: rig.core.world().active_vessel };
            for packet in [
                rp::ClientPacket { client_time: 0.0, session_key: key.wrapping_add(1), epoch, samples: vec![wild] },
                rp::ClientPacket { client_time: 0.0, session_key: 0, epoch, samples: vec![wild] },
                rp::ClientPacket { client_time: 0.0, session_key: key, epoch: epoch.wrapping_sub(1), samples: vec![wild] },
                rp::ClientPacket { client_time: 0.0, session_key: key, epoch: epoch + 1, samples: vec![wild] },
                // Far ahead (more than 10 s of ticks), and at the ends of
                // the range.
                rp::ClientPacket { client_time: 0.0, session_key: key, epoch, samples: vec![rp::ControlSample { tick: t + 100_000, ..wild }, rp::ControlSample { tick: u64::MAX, ..wild }, rp::ControlSample { tick: 0, ..wild }] },
                // Beyond the eight a packet may carry: the ninth on is
                // never read.
                rp::ClientPacket { client_time: 0.0, session_key: key, epoch, samples: (0..1000).map(|i| rp::ControlSample { tick: if i < 8 { 0 } else { t + 2 }, ..wild }).collect() },
            ] {
                rig.feed(Input::Realtime(packet));
            }
            // With no control client at all, nothing either.
            let _ = rig.feed(Input::ControlClosed(99));
        }
        // Then what a sane client sends, in both runs: numbers that are
        // not numbers are no input.
        let nan = rp::ControlSample { tick: t + 1, pitch: f32::NAN, yaw: f32::INFINITY, roll: f32::NEG_INFINITY, x: f32::NAN, y: 0.0, z: 0.0, throttle: f32::NAN, vessel: rig.core.world().active_vessel };
        rig.feed(Input::Realtime(rp::ClientPacket { client_time: 0.0, session_key: key, epoch, samples: vec![nan] }));
        for _ in 0..5 {
            rig.tick();
        }
        nova_server::save::encode(rig.core.world())
    };
    let calm = run("calm", false);
    let hostile = run("hostile", true);
    assert_eq!(calm, hostile, "nothing hostile reached the world");

    // No session: a datagram before any Welcome, and after the client has
    // gone, is dropped.
    let (mut rig, v) = Rig::in_orbit("gone", "wheel");
    let key = rig.core.session_key().unwrap();
    let (t, epoch) = (rig.core.tick(), rig.core.epoch());
    rig.feed(Input::ControlClosed(KSP));
    assert_eq!(rig.core.session_key(), None, "the session ends with its client");
    rig.feed(Input::Realtime(rp::ClientPacket { client_time: 0.0, session_key: key, epoch, samples: vec![stick(t + 1, 1.0)] }));
    rig.feed(Input::ControlOpened(KSP));
    rig.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() })) }));
    assert_ne!(rig.core.session_key(), Some(key), "a new Welcome, a new key");
    rig.feed(Input::Realtime(rp::ClientPacket { client_time: 0.0, session_key: key, epoch, samples: vec![stick(rig.core.tick() + 1, 1.0)] }));
    let before = rig.angular_velocity(v);
    rig.tick();
    assert_eq!(rig.angular_velocity(v), before, "the old key moves nothing");
}

/// The network layer's filter (net.rs): only a datagram of at most 1024
/// bytes that decodes and carries the session's key gets through, whatever
/// the bytes.
#[test]
fn the_socket_takes_only_the_sessions_datagrams() {
    use nova_server::net::{accept_datagram, REALTIME_MAX_DATAGRAM};
    let key = 0x1234_5678_9abc_def0;
    let good = rp::ClientPacket { client_time: 0.0, session_key: key, epoch: 2, samples: vec![stick(10, 0.5)] };
    let bytes = good.encode_to_vec();
    assert_eq!(accept_datagram(&bytes, Some(key)), Some(good.clone()));
    assert_eq!(accept_datagram(&bytes, Some(key + 1)), None, "another key");
    assert_eq!(accept_datagram(&bytes, None), None, "no session");
    let big = rp::ClientPacket { samples: vec![stick(10, 0.5); 200], ..good.clone() }.encode_to_vec();
    assert!(big.len() > REALTIME_MAX_DATAGRAM);
    assert_eq!(accept_datagram(&big, Some(key)), None, "too large");
    // Bytes of every kind, never a panic.
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    for n in 0..2000usize {
        let len = n % 64;
        let junk: Vec<u8> = (0..len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed as u8
            })
            .collect();
        if let Some(p) = accept_datagram(&junk, Some(key)) {
            assert_eq!(p.session_key, key);
        }
    }
    // Cut short: never a partial packet with the key.
    for cut in 0..bytes.len() {
        if let Some(p) = accept_datagram(&bytes[..cut], Some(key)) {
            assert_eq!(p.session_key, key);
        }
    }
}

// ---- Snapshots -----------------------------------------------------------------

/// Design §5.4, §5.5: the snapshot after a split marks both pieces cut, and
/// the one after that neither; coasting is never cut. Each vessel's motion
/// is the world's, and the snapshot names every materialised vessel.
#[test]
fn snapshot_carries_cut_after_a_split() {
    let (mut rig, v) = Rig::in_orbit("cut", "stack");
    for _ in 0..3 {
        let s = rig.tick();
        let m = s.vessels.iter().find(|m| m.vessel == v).expect("the vessel's motion");
        assert!(!m.cut, "coasting is not cut");
        let k = rig.core.world().vessels[&v].kinematics;
        let p = m.position.as_ref().unwrap();
        assert_eq!([p.x, p.y, p.z], k.position, "the motion is the world's");
        assert_eq!(m.structure_revision, rig.core.world().vessels[&v].revision);
    }
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    let new = *rig.core.world().vessels.keys().find(|id| **id != v).expect("two vessels");
    let s = rig.tick();
    let ids: Vec<u32> = s.vessels.iter().map(|m| m.vessel).collect();
    assert_eq!(ids, vec![v, new], "every materialised vessel, ascending");
    assert!(s.vessels.iter().all(|m| m.cut), "the split is cut for both: {:?}", s.vessels);
    assert!(s.vessels.iter().all(|m| m.acceleration == Some(rp::Vec3f::default())), "no acceleration across a cut");
    let s = rig.tick();
    assert!(s.vessels.iter().all(|m| !m.cut), "and then neither");
}

/// Design §5.5: a break-up inside a tick (a joint the physics breaks after
/// its step) is cut in the snapshot of that very tick, for the piece that
/// keeps the id as for the new one.
#[test]
fn a_break_inside_a_tick_is_cut_in_its_snapshot() {
    let (mut rig, v) = Rig::in_orbit("break-cut", "stack");
    // Spinning end over end, the joint under the decoupler made weak: it
    // breaks in tension.
    let k = rig.core.world().vessels[&v].kinematics;
    let across = Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]) * V3::X;
    rig.core.set_motion_for_test(v, nova_server::world::Kinematics { angular_velocity: [across.x, across.y, across.z], ..k });
    for _ in 0..3 {
        rig.tick();
    }
    let parts = rig.core.world().vessels[&v].part_ids();
    rig.command(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: parts[3], factor: 1e-9 }));
    let before = rig.core.world().vessels.len();
    for _ in 0..10 {
        let s = rig.tick();
        if rig.core.world().vessels.len() > before {
            assert_eq!(s.vessels.len(), 2);
            assert!(s.vessels.iter().all(|m| m.cut), "both pieces cut in the tick of the break: {:?}", s.vessels);
            return;
        }
        assert!(s.vessels.iter().all(|m| !m.cut));
    }
    panic!("the joint was meant to break");
}

/// The clock in every snapshot: its tick, server time as tick times the
/// step, the world's UT and timeline, the rate.
#[test]
fn snapshots_carry_the_clock() {
    let (mut rig, _) = Rig::in_orbit("clock", "wheel");
    let mut last = rig.tick();
    for _ in 0..5 {
        let s = rig.tick();
        assert_eq!(s.tick, last.tick + 1);
        assert_eq!(s.server_time, s.tick as f64 * DT);
        assert_eq!(s.ut, rig.core.ut());
        assert!((s.ut - last.ut - DT).abs() < 1e-9);
        assert_eq!((s.epoch, s.warp_rate), (rig.core.epoch(), 1.0));
        last = s;
    }
}

// ---- The response model ----------------------------------------------------------

/// Substeps of a server step (`num_solver_iterations`, design §5.2).
const SUBSTEPS: usize = 8;

/// One tick of the flown vessel's rotation from a snapshot and its response
/// model, as the client predicts it (architecture §5.11): Euler's equations
/// integrated as the server's physics integrates them, the torque the model
/// gives for the sample `u` held over the step (its rate of change of
/// angular momentum fixed in the inertial frame, through the inertia the
/// vessel starts the step with), the gyroscopic term and the turn of the
/// principal axes taken in eight substeps, each keeping the angular
/// momentum's size as it was.
fn predict_rate(snapshot: &rp::Snapshot, u: [f64; 7]) -> [f64; 3] {
    let r = snapshot.response.as_ref().expect("a response model");
    let m = snapshot.vessels.iter().find(|m| m.vessel == r.vessel).expect("its motion");
    let q = m.rotation.unwrap();
    let a = r.inertia_axes.unwrap();
    let axes = Q::from_xyzw(a.x as f64, a.y as f64, a.z as f64, a.w as f64).normalize();
    let mut rotation = Q::from_xyzw(q.x, q.y, q.z, q.w);
    let f = |v: &rp::Vec3f| V3::new(v.x as f64, v.y as f64, v.z as f64);
    let inertia = f(r.inertia.as_ref().unwrap());
    let mut w = f(m.angular_velocity.as_ref().unwrap());
    let c = r.controls.unwrap();
    let u0 = [c.pitch, c.yaw, c.roll, c.x, c.y, c.z, c.throttle].map(|x| x as f64);
    let mut torque = f(r.torque.as_ref().unwrap());
    for i in 0..7 {
        torque += f(&r.d_torque_d_control[i]) * (u[i] - u0[i]);
    }
    let h = DT / SUBSTEPS as f64;
    let start = rotation * axes;
    let dw = start * ((start.inverse() * torque) / inertia * h);
    for _ in 0..SUBSTEPS {
        w += dw;
        // The gyroscopic term, explicit, the momentum's size kept.
        let principal = rotation * axes;
        let wp = principal.inverse() * w;
        let momentum = inertia * wp;
        let total = momentum - wp.cross(momentum) * h;
        if total.length_squared() != 0.0 {
            w = principal * (total * (momentum.length_squared() / total.length_squared()).sqrt() / inertia);
        }
        rotation = (Q::from_scaled_axis(w * h) * rotation).normalize();
    }
    [w.x, w.y, w.z]
}

/// Design §5.4: integrating the response model one tick from a snapshot
/// gives the next snapshot's angular velocity within 1e-6 rad/s, under a
/// stick step and while the stick is held, out of contact: on the wheel,
/// and on the RCS of the `attitude` craft. With SAS on as well, its
/// steadying of the axes let go in the model's torque: there the steps keep
/// every rotation axis in hand, since SAS (CTL-9) switches between leaving
/// an axis alone and steadying it as the axis's input leaves or reaches
/// zero, which no derivative follows.
#[test]
fn response_model_predicts_next_tick() {
    let mut worst: f64 = 0.0;
    for (craft, sas, rcs) in [("wheel", false, false), ("wheel", true, false), ("attitude", false, true)] {
        let (mut rig, v) = Rig::in_orbit(&format!("predict-{craft}-{sas}"), craft);
        if sas {
            rig.command(cp::command::Op::SetSas(cp::SetSas { vessel: v, on: true }));
        }
        if rcs {
            rig.command(cp::command::Op::SetRcs(cp::SetRcs { vessel: v, on: true }));
        }
        let plan: Vec<[f64; 6]> = if sas {
            (0..40)
                .map(|i| match i / 10 {
                    0 => [0.5, 0.2, -0.1, 0.0, 0.0, 0.0],
                    1 => [0.5, -0.3, 0.1, 0.0, 0.0, 0.0],
                    2 => [-0.2, 0.1, 0.4, 0.0, 0.0, 0.0],
                    _ => [0.3, 0.3, -0.3, 0.0, 0.0, 0.0],
                })
                .collect()
        } else {
            // A step on each axis in turn, held, then let go; translation
            // too.
            (0..40)
                .map(|i| match i / 8 {
                    0 => [0.5, 0.0, 0.0, 0.0, 0.0, 0.0],
                    1 => [0.5, -0.3, 0.0, 0.0, 0.0, 0.0],
                    2 => [0.0, 0.0, 0.4, 0.0, if rcs { 0.6 } else { 0.0 }, 0.0],
                    3 => [0.0; 6],
                    _ => [-0.2, 0.1, 0.0, if rcs { -0.5 } else { 0.0 }, 0.0, 0.0],
                })
                .collect()
        };
        if sas {
            // Every rotation axis in hand from the start.
            let first = plan[0];
            rig.send(vec![rp::ControlSample { tick: rig.core.tick() + 1, pitch: first[0] as f32, yaw: first[1] as f32, roll: first[2] as f32, ..Default::default() }]);
        }
        let mut snap = rig.tick();
        for axes in plan {
            let r = snap.response.clone().expect("the flown vessel has a response model");
            assert_eq!(r.vessel, v);
            assert!(!r.contact, "in orbit, touching nothing");
            assert_eq!((r.d_force_d_control.len(), r.d_torque_d_control.len()), (7, 7));
            let u = [axes[0], axes[1], axes[2], axes[3], axes[4], axes[5], 0.0];
            let predicted = predict_rate(&snap, u);
            rig.send(vec![rp::ControlSample {
                tick: rig.core.tick() + 1,
                pitch: axes[0] as f32,
                yaw: axes[1] as f32,
                roll: axes[2] as f32,
                x: axes[3] as f32,
                y: axes[4] as f32,
                z: axes[5] as f32,
                throttle: 0.0,
                vessel: v,
            }]);
            snap = rig.tick();
            let m = snap.vessels.iter().find(|m| m.vessel == v).unwrap();
            let w = m.angular_velocity.as_ref().unwrap();
            let err = norm(sub(predicted, [w.x as f64, w.y as f64, w.z as f64]));
            worst = worst.max(err);
            assert!(err < 1e-6, "{craft} SAS {sas}: predicted {predicted:?}, the server gave {w:?} ({err:e} rad/s)");
        }
        assert!(norm(rig.angular_velocity(v)) > 1e-3, "the vessel was turned");
    }
    eprintln!("response model: worst angular velocity error over a tick {worst:e} rad/s");
}

/// Issue #222 (proto `ResponseModel.supply_limited`): an actuator whose
/// supply gives out answers its controls in a way no derivative follows,
/// so the model says so. The `wheel` craft with every axis at full, the
/// stick reversed every 10 ticks, until its wheel's store (POW-22) has run
/// dry and well after: wherever the model is not flagged, integrating it
/// one tick for the next sample gives the next snapshot's rate within
/// 1e-6 rad/s; it is flagged while the store is empty, and from at least
/// the client's prediction horizon (0.5 s) before it empties.
#[test]
fn the_response_model_says_when_supply_limits_it() {
    let (mut rig, v) = Rig::in_orbit("supply-limited", "wheel");
    let empty = |rig: &Rig| rig.core.world().vessels[&v].parts.iter().any(|p| p.wheel.as_ref().is_some_and(|w| w.empty));
    let mut snap = rig.tick();
    let (mut first_flag, mut first_empty) = (None::<u64>, None::<u64>);
    let (mut held, mut flagged_off) = (0usize, 0usize);
    let mut worst_flagged: f64 = 0.0;
    for i in 0..450u64 {
        let sign = if (i / 10) % 2 == 0 { 1.0 } else { -1.0 };
        let u = [sign, -sign, sign, 0.0, 0.0, 0.0, 0.0];
        let r = snap.response.clone().expect("a response model");
        let predicted = predict_rate(&snap, u);
        if r.supply_limited {
            first_flag.get_or_insert(snap.tick);
        }
        rig.send(vec![rp::ControlSample { tick: rig.core.tick() + 1, pitch: u[0] as f32, yaw: u[1] as f32, roll: u[2] as f32, vessel: v, ..Default::default() }]);
        snap = rig.tick();
        if empty(&rig) {
            first_empty.get_or_insert(snap.tick);
            assert!(snap.response.as_ref().unwrap().supply_limited, "tick {}: the store is empty and the model is not flagged", snap.tick);
        }
        let m = snap.vessels.iter().find(|m| m.vessel == v).unwrap();
        let w = m.angular_velocity.as_ref().unwrap();
        let err = norm(sub(predicted, [w.x as f64, w.y as f64, w.z as f64]));
        if r.supply_limited {
            worst_flagged = worst_flagged.max(err);
            flagged_off += 1;
        } else {
            held += 1;
            assert!(err < 1e-6, "tick {}: unflagged, predicted {predicted:?}, the server gave {w:?} ({err:e} rad/s)", snap.tick);
        }
    }
    let (flag, dry) = (first_flag.expect("the model was flagged"), first_empty.expect("the store ran dry"));
    eprintln!("supply: flagged from tick {flag}, the store empty from tick {dry}; {held} ticks predicted, {flagged_off} flagged (worst one-tick error there {worst_flagged:e} rad/s)");
    assert!(dry >= flag + (0.5 / DT) as u64, "flagged at tick {flag}, less than the horizon before the store ran dry at {dry}");
    assert!(held > 100, "the model held for a while first");
}

/// Proto `ResponseModel` (the throttle's row): at zero throttle an ignited
/// engine counts for all its thrust when propellant reaches it and for none
/// when it does not (a starved engine would give nothing however far the
/// throttle opened).
#[test]
fn a_starved_engine_is_not_in_the_throttle_row() {
    let row = |craft: &str| {
        let (mut rig, _) = Rig::in_orbit(&format!("throttle-row-{craft}"), craft);
        rig.command(cp::command::Op::Stage(cp::Stage {}));
        let s = rig.tick();
        let r = s.response.expect("a response model");
        assert_eq!(r.controls.unwrap().throttle, 0.0, "the throttle is shut");
        let d = &r.d_force_d_control[6];
        (d.x as f64).hypot(d.y as f64).hypot(d.z as f64)
    };
    let (wet, dry) = (row("burner"), row("burner-dry"));
    assert!(wet > 1.0, "an engine its propellant reaches counts: {wet} N per unit of throttle");
    assert_eq!(dry, 0.0, "a starved engine counts for nothing");
}

/// Design §5.4: the model's mass, centre of mass and inertia are the body's
/// that the next step moves, and its force out of the air with the stick
/// let go is none on a vessel with nothing firing.
#[test]
fn the_response_model_is_the_bodys() {
    let (mut rig, v) = Rig::in_orbit("model-body", "wheel");
    let s = rig.tick();
    // One flown vessel's snapshot fits a datagram with room to spare.
    let motion = s.vessels[0].encoded_len();
    let model = s.response.as_ref().unwrap().encoded_len();
    eprintln!("snapshot: {} bytes ({motion} the vessel's motion, {model} its response model)", s.encoded_len());
    assert!(s.encoded_len() < 1200);
    let r = s.response.unwrap();
    let mass = rig.core.physics().mass(v).unwrap();
    assert!((r.mass - mass).abs() < 1e-9 * mass, "{} against {mass}", r.mass);
    let com = rig.core.physics().centre_of_mass(v).unwrap();
    let k = rig.core.world().vessels[&v].kinematics;
    let q = Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]);
    let c = r.centre_of_mass.unwrap();
    let world = V3::new(k.position[0], k.position[1], k.position[2]) + q * V3::new(c.x as f64, c.y as f64, c.z as f64);
    assert!((world - V3::new(com[0], com[1], com[2])).length() < 1e-4, "the centre of mass, root frame");
    let i = r.inertia.unwrap();
    assert!(i.x > 0.0 && i.y > 0.0 && i.z > 0.0);
    let f = r.force.unwrap();
    assert_eq!((f.x, f.y, f.z), (0.0, 0.0, 0.0), "nothing fires");
    // Pitch moves torque, not force: the wheel's torque per unit of stick
    // is its rating (5000 N m) about the pitch axis.
    let d = &r.d_torque_d_control[0];
    let per = (d.x as f64).hypot(d.y as f64).hypot(d.z as f64);
    assert!((per - 5000.0).abs() < 1.0, "{per}");
    let df = &r.d_force_d_control[0];
    assert_eq!((df.x, df.y, df.z), (0.0, 0.0, 0.0));
}

/// No response model for a vessel the physics does not hold, or outside
/// flight; snapshots outside flight carry the clock and no vessel.
#[test]
fn no_response_model_off_the_physics() {
    let (mut rig, _) = Rig::in_orbit("no-model", "wheel");
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::TrackingStation as i32 }));
    let s = rig.tick();
    assert!(s.response.is_none() && s.vessels.is_empty());
}

// ---- Joint gauges in PartUpdates ----------------------------------------------------

/// Design §5.6: a joint's gauge goes to KSP in PartUpdates only from 0.1 of
/// its strength, again only when it moves past the deadband, and once unset
/// when it drops back under 0.1; a steady load sends nothing more.
#[test]
fn gauges_in_part_updates_only_above_a_tenth_and_on_change() {
    let (mut rig, v) = Rig::in_orbit("gauges", "stack");
    // Spinning end over end: the lower half pulls on the joints.
    let k = rig.core.world().vessels[&v].kinematics;
    let q = Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]);
    let across = q * V3::X;
    rig.core.set_motion_for_test(v, nova_server::world::Kinematics { angular_velocity: [across.x * 0.5, across.y * 0.5, across.z * 0.5], ..k });
    for _ in 0..30 {
        rig.tick();
    }
    let parts = rig.core.world().vessels[&v].part_ids();
    let joint = parts[3];
    let (f, t) = rig.core.joint_gauges()[&joint];
    let load = f.max(t) as f64;
    assert!(load > 0.0 && load < 0.1, "a light load to start from: {load}");
    rig.updates.clear();
    // Weakened so that its load is 0.5 of what is left.
    rig.command(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: joint, factor: load / 0.5 }));
    for _ in 0..150 {
        rig.tick();
    }
    let gauge = rig.core.joint_gauges()[&joint];
    assert!(gauge.0.max(gauge.1) > 0.4, "the joint is loaded: {gauge:?}");

    // What KSP was told of every part, in order.
    let mut told: BTreeMap<u32, Vec<Option<cp::JointGauge>>> = BTreeMap::new();
    for u in &rig.updates {
        for p in u.vessels.iter().flat_map(|v| &v.parts) {
            told.entry(p.part).or_default().push(p.gauge);
        }
    }
    let sent: Vec<cp::JointGauge> = told.get(&joint).into_iter().flatten().flatten().copied().collect();
    assert!(!sent.is_empty(), "the loaded joint's gauge was sent");
    for g in told.values().flatten().flatten() {
        assert!(g.force.max(g.torque) >= 0.1, "only from a tenth: {g:?}");
    }
    for pair in sent.windows(2) {
        let moved = (pair[1].force - pair[0].force).abs().max((pair[1].torque - pair[0].torque).abs());
        assert!(moved > 0.02, "only on a change past the deadband: {pair:?}");
    }
    // Steady now: nothing more is sent.
    rig.updates.clear();
    for _ in 0..50 {
        rig.tick();
    }
    let again = rig.updates.iter().flat_map(|u| u.vessels.iter().flat_map(|v| &v.parts)).filter(|p| p.part == joint).count();
    assert_eq!(again, 0, "a steady load sends nothing");
    // Stopped, the load goes: the gauge is unset once.
    let k = rig.core.world().vessels[&v].kinematics;
    rig.core.set_motion_for_test(v, nova_server::world::Kinematics { angular_velocity: [0.0; 3], ..k });
    rig.tick();
    rig.command(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: joint, factor: load / 0.5 }));
    for _ in 0..100 {
        rig.tick();
    }
    let last: Vec<Option<cp::JointGauge>> = rig.updates.iter().flat_map(|u| u.vessels.iter().flat_map(|v| &v.parts)).filter(|p| p.part == joint).map(|p| p.gauge).collect();
    assert_eq!(last.last(), Some(&None), "unset when it drops under a tenth: {last:?}");
    assert_eq!(last.iter().filter(|g| g.is_none()).count(), 1, "once");
}

// ---- PartUpdates ----------------------------------------------------------------------

/// Architecture §5.1: the parts' state goes as it changes and is keyed by
/// tick; a coasting vessel with nothing changing sends none.
#[test]
fn part_updates_are_keyed_by_tick_and_sent_on_change() {
    let (mut rig, v) = Rig::in_orbit("updates", "wheel");
    for _ in 0..5 {
        rig.tick();
    }
    rig.updates.clear();
    for _ in 0..20 {
        rig.tick();
    }
    assert!(rig.updates.is_empty(), "nothing changes, nothing is sent: {:?}", rig.updates);
    rig.send(vec![stick(rig.core.tick() + 1, 1.0)]);
    rig.tick();
    let u = rig.updates.last().expect("the wheel's new setting");
    assert_eq!(u.tick, rig.core.tick());
    assert_eq!(u.epoch, rig.core.epoch());
    assert!(u.vessels.iter().any(|o| o.vessel == v));
}

// ---- The socket -------------------------------------------------------------------------

/// Architecture §4 (Review Focus 3): a real server's real-time socket. The
/// Welcome gives its port and the session's key; a datagram with another
/// key gets no snapshot back, nor do bytes that are not one; one with the
/// key makes the server send its snapshots to where it came from, each
/// one tick on from the last.
#[test]
fn the_udp_channel_answers_only_the_sessions_key() {
    let server = common::TestServer::start_wall(&[]);
    let a = server.process.announcement.clone();
    let (mut conn, welcome) = nova_scripted_client::control::Connection::connect(&a.control, &a.token, "").expect("connect");
    assert_ne!(welcome.realtime_port, 0, "the Welcome gives the port");
    assert_ne!(welcome.session_key, 0, "and a key");
    let host = conn.peer_addr().unwrap().ip();
    let to = std::net::SocketAddr::new(host, welcome.realtime_port as u16);
    let socket = std::net::UdpSocket::bind((host, 0)).unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let epoch = loop {
        if let Some(cp::server_to_client::Kind::Reconcile(r)) = conn.recv().unwrap().kind {
            break r.epoch;
        }
    };
    let receive = |within: Duration| -> Vec<rp::Snapshot> {
        let mut out = Vec::new();
        let until = Instant::now() + within;
        let mut buf = vec![0u8; 65_536];
        while Instant::now() < until {
            if let Ok(n) = socket.recv(&mut buf) {
                out.push(rp::Snapshot::decode(&buf[..n]).expect("a snapshot"));
            }
        }
        out
    };
    // Another key, garbage, too large: nothing comes back.
    let wrong = rp::ClientPacket { client_time: 0.0, session_key: welcome.session_key ^ 1, epoch, samples: vec![] };
    socket.send_to(&wrong.encode_to_vec(), to).unwrap();
    socket.send_to(b"\xff\xff\xff\xff garbage", to).unwrap();
    socket.send_to(&vec![0u8; 4000], to).unwrap();
    assert!(receive(Duration::from_millis(400)).is_empty(), "no snapshot for a datagram without the key");
    // The key: snapshots every tick, to here.
    let good = rp::ClientPacket { client_time: 0.0, session_key: welcome.session_key, epoch, samples: vec![] };
    socket.send_to(&good.encode_to_vec(), to).unwrap();
    let snaps = receive(Duration::from_millis(500));
    assert!(snaps.len() >= 10, "about 50 a second: {}", snaps.len());
    for pair in snaps.windows(2) {
        assert!(pair[1].tick > pair[0].tick, "in tick order here, on loopback");
    }
    assert!(snaps.iter().all(|s| s.epoch == epoch));
    // The server still serves its control client.
    conn.send(cp::client_to_server::Kind::Command(cp::Command { id: 1, op: Some(cp::command::Op::NewGame(Default::default())) })).unwrap();
    let r = loop {
        if let Some(cp::server_to_client::Kind::Result(r)) = conn.recv().unwrap().kind {
            break r;
        }
    };
    assert_eq!(r.status, cp::Status::Ok as i32);
    assert!(!server.process.log_text().contains("panic"));
}

/// Architecture §5.1: a sample is for the vessel the client flew when it
/// read it; one tagged for another vessel than the one flown is dropped,
/// so a sample in flight across a switch is not applied to the vessel
/// switched to.
#[test]
fn a_sample_for_another_vessel_is_dropped() {
    let (mut rig, v) = Rig::in_orbit("other-vessel", "wheel");
    let t = rig.core.tick() + 1;
    rig.send(vec![rp::ControlSample { vessel: v + 1000, ..stick(t, 1.0) }]);
    let changes = rate_changes(&mut rig, v, 2);
    assert!(changes.iter().all(|d| *d < 1e-12), "another vessel's stick turns nothing: {changes:?}");
    assert_eq!(rig.snapshots.last().unwrap().last_input_tick, 0, "nothing was applied");
    // The same sample, for this vessel, is.
    let t = rig.core.tick() + 1;
    rig.send(vec![rp::ControlSample { vessel: v, ..stick(t, 1.0) }]);
    assert!(rate_changes(&mut rig, v, 1)[0] > 1e-4);
}

/// The echo the client measures its lead by: each snapshot carries the
/// newest packet's client time and the ticks the server had run when it
/// came. And each counts the control messages the client had been sent by
/// then, those of its own tick included: on a tick that sends a directive
/// (a request for ground) too.
#[test]
fn snapshots_echo_the_newest_packet_and_count_the_control_messages() {
    let (mut rig, v) = Rig::in_orbit("echo", "wheel");
    let before = rig.core.tick();
    let packet = rp::ClientPacket { client_time: 12.5, session_key: rig.core.session_key().unwrap(), epoch: rig.core.epoch(), samples: vec![] };
    rig.feed(Input::Realtime(packet));
    let s = rig.tick();
    assert_eq!((s.echo_client_time, s.echo_arrived_tick), (12.5, before));
    assert_eq!(s.control_messages, rig.received, "every message before it, and none after");
    // Low over the ground: the next tick asks for it.
    let k = rig.core.world().vessels[&v].kinematics;
    let low = [0.0, 0.0, 600_000.0 + 1_500.0];
    let d = |a: [f64; 3]| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    rig.command(cp::command::Op::DevSetMotion(cp::DevSetMotion {
        vessel: v,
        position: d(low),
        velocity: d([0.0, 0.0, -100.0]),
        rotation: Some(cp::Quatd { x: k.rotation[0], y: k.rotation[1], z: k.rotation[2], w: k.rotation[3] }),
        angular_velocity: d([0.0; 3]),
        translation_only: false,
    }));
    let received = rig.received;
    let out = rig.feed(Input::Tick);
    assert!(out.control.iter().any(|(_, m)| matches!(m.kind, Some(cp::server_to_client::Kind::TerrainWanted(_)))), "the tick sent a directive");
    let tick_messages = out.control.iter().filter(|(c, _)| *c == KSP).count() as u64;
    let s = out.realtime.last().expect("a snapshot");
    assert_eq!(s.control_messages, received + tick_messages, "the tick's own messages are counted in its snapshot");
}

/// DevSetMotion (development and tests) refuses what is no motion: a number
/// that is not one, a zero rotation, a position beyond 1e12 m, a velocity
/// beyond 1e6 m/s, a spin beyond 1e3 rad/s; a vessel that does not exist or
/// is not materialised; and anything at all without development commands.
/// What it refuses changes nothing.
#[test]
fn dev_set_motion_refuses_what_is_no_motion() {
    let (mut rig, v) = Rig::in_orbit("set-motion", "wheel");
    let k = rig.core.world().vessels[&v].kinematics;
    let d = |a: [f64; 3]| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    let set = |vessel: u32, position: [f64; 3], velocity: [f64; 3], rotation: [f64; 4], spin: [f64; 3]| {
        cp::command::Op::DevSetMotion(cp::DevSetMotion {
            vessel,
            position: d(position),
            velocity: d(velocity),
            rotation: Some(cp::Quatd { x: rotation[0], y: rotation[1], z: rotation[2], w: rotation[3] }),
            angular_velocity: d(spin),
            translation_only: false,
        })
    };
    let status = |rig: &mut Rig, op: cp::command::Op| {
        let id = rig.next_command;
        rig.next_command += 1;
        let out = rig.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) })) }));
        out.control.iter().find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Result(r)) => Some(r.status),
            _ => None,
        })
    };
    let (p, w, q) = (k.position, k.velocity, k.rotation);
    let invalid = cp::Status::InvalidArgument as i32;
    for (what, op) in [
        ("NaN", set(v, [f64::NAN, 0.0, 0.0], w, q, [0.0; 3])),
        ("infinite spin", set(v, p, w, q, [f64::INFINITY, 0.0, 0.0])),
        ("zero rotation", set(v, p, w, [0.0; 4], [0.0; 3])),
        ("far", set(v, [2e12, 0.0, 0.0], w, q, [0.0; 3])),
        ("fast", set(v, p, [0.0, 2e6, 0.0], q, [0.0; 3])),
        ("spinning", set(v, p, w, q, [0.0, 0.0, 2e3])),
    ] {
        assert_eq!(status(&mut rig, op), Some(invalid), "{what}");
    }
    assert_eq!(status(&mut rig, set(v + 1000, p, w, q, [0.0; 3])), Some(cp::Status::UnknownTarget as i32), "no such vessel");
    assert_eq!(rig.core.world().vessels[&v].kinematics, k, "nothing refused moved it");
    // Within the bounds it is taken.
    assert_eq!(status(&mut rig, set(v, p, w, q, [0.0, 0.0, 999.0])), Some(cp::Status::Ok as i32));
    // Not materialised: outside the flight scene.
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::TrackingStation as i32 }));
    assert_eq!(status(&mut rig, set(v, p, w, q, [0.0; 3])), Some(cp::Status::UnknownTarget as i32), "not materialised");

    // Without development commands, refused whatever it says.
    let config = Config {
        data_dir: data_dir("set-motion-off"),
        dev: false,
        dev_commands: false,
        token: String::new(),
        build: "b".into(),
        instance: "set-motion-off".into(),
        topics_url: String::new(),
        log_path: String::new(),
        journal: false,
        nova_terrain: false,
        rules: Default::default(),
    };
    let mut core = Core::with_catalog(config, catalog());
    core.handle(0.0, Input::ControlOpened(KSP));
    core.handle(0.0, Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() })) }));
    let out = core.handle(0.0, Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id: 1, op: Some(set(1, p, w, q, [0.0; 3])) })) }));
    let refused = out.control.iter().any(|(_, m)| matches!(&m.kind, Some(cp::server_to_client::Kind::Result(r)) if r.status == cp::Status::Refused as i32));
    assert!(refused, "refused without development commands");
}
