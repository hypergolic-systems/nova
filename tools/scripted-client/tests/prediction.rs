//! The client's prediction of the flown vessel (architecture §5.11; design
//! §5.7, §8; the viewer notes §6), measured against a real `nova-server`
//! through a network that delays, jitters and drops datagrams.
//!
//! The `attitude` craft in orbit (touching nothing, SAS off, RCS off: its
//! wheel turns it), flown with the viewer spike's key program for 4.5 s:
//! full-scale stick steps every 0.4 s on three axes, spinning it up and
//! back, until its wheel's store (POW-22) has run dry; then 3.5 s with the
//! stick let go, while the store fills again. The
//! client runs at 60 frames a second in wall time, tags each sample with
//! `ceil((wall + baseline + lead) / dt) + 1` and repeats the three before
//! it. Each frame, `Viewer::predict_tick` predicts the vessel to the tick
//! boundary at or before its prediction clock (`wall + baseline + lead`),
//! from the newest snapshot and the samples sent since; every such
//! prediction is compared with the server's snapshot of that tick: within
//! 0.01° and 5 cm, at 100 ms and at 200 ms round trip, 1 % of the datagrams
//! lost each way. What is measured is the model and its integration at tick
//! boundaries, not the drawn pose (the sub-tick extrapolation and the
//! decaying corrections are not in it). While the newest snapshot's model
//! says an actuator's supply limits it (`supply_limited`, issue #222: the
//! store running dry and empty), the vessel is not predicted but drawn from
//! the playout; the run passes through that and out of it again.
//!
//! The 200 ms run is also written to `tmp/viewer-cases/stream.bin` (format
//! in `src/recording.rs`) for the C# viewer's replay.
//!
//! Needs `target/debug/nova-server` (`cargo build -p nova-server`); skipped
//! without it.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use nova_proto::control as cp;
use nova_proto::realtime as rp;
use nova_scripted_client::netem::{Profile, Proxy};
use nova_scripted_client::recording::{Kind, Recording};
use nova_scripted_client::viewer::{pose_of, Pose, DT};
use nova_scripted_client::{ScriptedClient, ServerProcess};
use prost::Message as _;

fn server_bin() -> Option<PathBuf> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/nova-server");
    p.exists().then_some(p)
}

/// The key program at `t` seconds into it: each axis full one way or the
/// other, stepped every 0.4 s, the three axes out of phase.
fn keys(t: f64) -> [f64; 6] {
    let step = (t / 0.4).floor() as i64;
    let sign = |k: i64| if k.rem_euclid(2) == 0 { 1.0 } else { -1.0 };
    [sign(step), sign(step / 2 + 1), sign(step / 3), 0.0, 0.0, 0.0]
}

struct Outcome {
    worst_deg: f64,
    worst_m: f64,
    compared: usize,
    max_spin: f64,
    limited: usize,
    after_limited: usize,
}

fn run(rtt: f64, record: Option<&std::path::Path>) -> Option<Outcome> {
    let bin = server_bin()?;
    let data = std::env::temp_dir().join(format!("nova-prediction-{}-{}", std::process::id(), (rtt * 1000.0) as u32));
    let _ = std::fs::remove_dir_all(&data);
    let server = ServerProcess::spawn(&bin, &["--data-dir", data.to_str().unwrap(), "--dev-commands"]).unwrap();
    let a = server.announcement.clone();
    let mut c = ScriptedClient::connect(&a.control, &a.token).unwrap();
    c.new_game().unwrap();
    let orbit = cp::Orbit { body: 1, semi_major_axis: 700_000.0, ..Default::default() };
    let v = c.place_in_orbit("attitude", "Spinner", orbit, true).unwrap();
    assert_eq!(c.request_scene(cp::Scene::Flight).unwrap().status, cp::Status::Ok as i32);
    c.run_until(10.0, |c| c.last_snapshot.as_ref().is_some_and(|s| s.response.as_ref().is_some_and(|r| r.vessel == v))).unwrap();

    // Through the network from here on.
    let server_rt = std::net::SocketAddr::new(c.connection().peer_addr().unwrap().ip(), c.welcome.realtime_port as u16);
    let (truth_tx, truth_rx) = std::sync::mpsc::channel();
    let proxy = Proxy::start(server_rt, Profile { rtt, jitter: rtt * 0.03, loss: 0.01, seed: 7 }, Some(truth_tx)).unwrap();
    c.frame_period = 1.0 / 60.0;
    c.route_realtime(proxy.addr);
    // The recording starts with the first snapshot through the network:
    // those the server sent before it took the new route come the direct
    // way, a round trip sooner, and are of another network. The proxy hands
    // on every snapshot it takes, undelayed; the first of them is held for
    // the truth.
    let mut early_truth = Vec::new();
    let first = loop {
        c.step().unwrap();
        if let Ok((taken, bytes)) = truth_rx.try_recv() {
            let tick = rp::Snapshot::decode(bytes.as_slice()).map_or(0, |s| s.tick);
            early_truth.push((taken, bytes));
            break tick;
        }
    };
    while c.viewer.newest().is_none_or(|s| s.tick < first) {
        c.step().unwrap();
    }
    // What the clocks measured of the direct way is of another network.
    c.viewer.restart();
    if record.is_some() {
        c.recording = Some(Recording::default());
    }
    // Settle: the baseline, the jitter and the lead are measured.
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_secs(2) {
        c.step().unwrap();
    }

    let mu = c.mu(1);
    let mut predicted: BTreeMap<u64, Vec<Pose>> = BTreeMap::new();
    // Frames whose newest model was supply-limited, and of the predictions,
    // those made after the first such frame.
    let (mut limited, mut after_limited) = (0usize, 0usize);
    let start = Instant::now();
    let (keyed, length) = (4.5, 8.0);
    while start.elapsed().as_secs_f64() < length {
        let t = start.elapsed().as_secs_f64();
        c.input = if t < keyed { keys(t) } else { [0.0; 6] };
        c.step().unwrap();
        let wall = c.wall();
        let (Some(baseline), Some(newest)) = (c.viewer.baseline(), c.viewer.newest()) else { continue };
        let (newest_tick, supply_limited) = (newest.tick, newest.response.as_ref().is_some_and(|r| r.supply_limited));
        let tick = ((wall + baseline + c.viewer.lead) / DT).floor() as u64;
        if tick <= newest_tick {
            continue;
        }
        let p = c.viewer.predict_tick(v, tick, mu);
        if supply_limited {
            limited += 1;
            assert!(p.is_none(), "predicted from a supply-limited model");
        }
        if let Some(p) = p {
            if limited > 0 {
                after_limited += 1;
            }
            predicted.entry(tick).or_default().push(p);
        }
    }
    c.input = [0.0; 6];
    // The last predictions' truth.
    let tail = Instant::now();
    while tail.elapsed() < Duration::from_secs_f64(rtt + 0.3) {
        c.step().unwrap();
    }
    let mut truth: BTreeMap<u64, (Pose, bool)> = BTreeMap::new();
    let mut recording = c.recording.take();
    let wall = c.wall();
    for (taken, bytes) in early_truth.into_iter().chain(truth_rx.try_iter()) {
        let Ok(s) = rp::Snapshot::decode(bytes.as_slice()) else { continue };
        if let Some(m) = s.vessels.iter().find(|m| m.vessel == v) {
            let contact = s.response.as_ref().is_some_and(|r| r.contact);
            truth.insert(s.tick, (pose_of(m), contact));
        }
        if let Some(r) = &mut recording {
            // When the proxy took it from the server, on the client's clock.
            r.push(Kind::Truth, wall - taken.elapsed().as_secs_f64(), bytes);
        }
    }
    if let Some(r) = &mut recording {
        r.push(Kind::Body, 0.0, nova_scripted_client::recording::body(1, mu));
    }
    if let (Some(path), Some(r)) = (record, &recording) {
        r.write(path).unwrap();
    }
    let (mut worst_deg, mut worst_m, mut compared, mut max_spin) = (0.0f64, 0.0f64, 0, 0.0f64);
    for (tick, poses) in &predicted {
        let Some((t, contact)) = truth.get(tick) else { continue };
        assert!(!contact, "in orbit the vessel touches nothing");
        max_spin = max_spin.max(t.angular_velocity.length());
        for p in poses {
            worst_deg = worst_deg.max(p.rotation.angle_between(t.rotation).to_degrees());
            worst_m = worst_m.max((p.position - t.position).length());
            compared += 1;
        }
    }
    drop(proxy);
    let _ = c.goodbye();
    let _ = std::fs::remove_dir_all(&data);
    Some(Outcome { worst_deg, worst_m, compared, max_spin, limited, after_limited })
}

/// Design §8: the flown vessel predicted to a tick is the server's later
/// truth of it, within 0.01° and 5 cm, at 100 and 200 ms round trip with
/// loss, wherever it is predicted; while an actuator's supply limits it
/// (issue #222) it is not, and once the supply is back it is again.
#[test]
fn predicted_attitude_within_bound() {
    let stream = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tmp/viewer-cases/stream.bin");
    for (rtt, record) in [(0.1, None), (0.2, Some(stream.as_path()))] {
        let Some(o) = run(rtt, record) else {
            eprintln!("skipped: no target/debug/nova-server");
            return;
        };
        eprintln!(
            "prediction at {} ms RTT: {} predictions compared, worst {:.2e}° and {:.2e} m, the vessel spinning up to {:.2} rad/s; {} frames supply-limited, {} predictions after",
            rtt * 1000.0,
            o.compared,
            o.worst_deg,
            o.worst_m,
            o.max_spin,
            o.limited,
            o.after_limited
        );
        assert!(o.limited > 0, "the wheel's store ran dry within the run");
        assert!(o.after_limited > 30, "prediction came back once the store filled: {}", o.after_limited);
        assert!(o.compared > 100, "enough predictions were compared: {}", o.compared);
        assert!(o.max_spin > 0.5, "the key program spun it: {} rad/s", o.max_spin);
        assert!(o.worst_deg <= 0.01, "{} ms: {}° off", rtt * 1000.0, o.worst_deg);
        assert!(o.worst_m <= 0.05, "{} ms: {} m off", rtt * 1000.0, o.worst_m);
    }
}
