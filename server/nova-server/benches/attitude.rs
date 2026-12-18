//! What attitude control costs per frame (specs/design/control.md; the
//! allocation design's cost budget: 1 ms per vessel at p99). Run with
//! `cargo bench -p nova-server --bench attitude`.
//!
//! Two figures per craft, each a median and a p99 over a flown, varied
//! input (every frame asks for a different mix, so every frame's answer
//! and its booking change):
//!
//! - **control_vessel**: mass properties, actuators, authority, prediction,
//!   SAS and the allocation, on a copy of the vessel as the core holds it,
//!   carrying the authority it kept itself from the frame before (so the
//!   frames that work authority out again are counted). Budget: p99 under
//!   1 ms on the 40-part craft and under 0.3 ms on the fixture.
//! - **booking**: the vessel's group re-solved after a change of the
//!   answer KSP applied, alone: on a copy of the world with simulations of
//!   its own, brought to the frame's UT first (not timed), then the newest
//!   answer set as applied and `Sims::sync` timed (CTL-22).
//!
//! For context it also prints whole frames (`Core::handle`) with the newest
//! answer applied and with none applied.

use std::path::PathBuf;
use std::time::Instant;

use nova_proto::control as cp;
use nova_server::attitude;
use nova_server::catalog::{Catalog, CraftDef, CraftPart, Placement};
use nova_server::core::{Config, Core, Input, Output};

const KSP: u64 = 1;
const FRAMES: usize = 2000;
const DT: f64 = 0.02;

fn placed(p: &str, parent: Option<usize>, stage: Option<usize>, at: [f32; 3]) -> CraftPart {
    CraftPart {
        part: p.into(),
        parent,
        stage,
        feeds: vec![],
        placement: Placement {
            org_pos: Some(nova_proto::save::Vec3 { x: at[0], y: at[1], z: at[2] }),
            org_rot: Some(nova_proto::save::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
            ..Default::default()
        },
        tanks: None,
        antenna_relay: false,
        shape: Default::default(),
        seat_titles: Vec::new(),
        source: (0, 0),
    }
}

/// The 40-part craft: a wheel probe, a monopropellant tank with sixteen RCS
/// blocks in four rings of four, a cryogenic tank with a gimballed engine,
/// and a stack of tanks and wheel cores to fill it out.
fn big_craft() -> CraftDef {
    let mut parts = vec![placed("wheelCore", None, None, [0.0, 0.0, 0.0]), placed("monoTank", Some(0), None, [0.0, -1.0, 0.0])];
    for ring in 0..4 {
        let y = -1.0 - 0.1 * ring as f32;
        for (x, z) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
            parts.push(placed("rcsBlock", Some(1), None, [x, y, z]));
        }
    }
    parts.push(placed("cryoTank", Some(1), None, [0.0, -2.5, 0.0]));
    let cryo = parts.len() - 1;
    parts.push(placed("gimbalEngine", Some(cryo), Some(0), [0.1, -4.0, 0.0]));
    // Fill to 40 with a chain hung off the probe core.
    let mut parent = 0;
    while parts.len() < 40 {
        let name = if parts.len() % 2 == 0 { "monoTank" } else { "wheelCore" };
        let y = 1.0 + parts.len() as f32 * 0.1;
        parts.push(placed(name, Some(parent), None, [0.0, y, 0.0]));
        parent = parts.len() - 1;
    }
    CraftDef { name: "bench-big".into(), title: "bench-big".into(), root_height: 0.0, parts }
}

fn geometry() -> cp::ReportPartGeometry {
    let v = |x: f64, y: f64, z: f64| Some(cp::Vec3d { x, y, z });
    let nozzle = |d: [f64; 3]| cp::Nozzle { position: v(0.0, 0.0, 0.0), direction: v(d[0], d[1], d[2]) };
    let six = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
    cp::ReportPartGeometry {
        parts: vec![
            cp::PartGeometry { name: "rcsBlock".into(), rcs_nozzles: six.iter().map(|d| nozzle(*d)).collect(), ..Default::default() },
            cp::PartGeometry {
                name: "gimbalEngine".into(),
                thrusts: vec![cp::Nozzle { position: v(0.0, 0.0, -1.0), direction: v(0.0, 0.0, -1.0) }],
                has_gimbal: true,
                gimbal_pivot: v(0.0, 0.0, -0.5),
                gimbal_x: v(1.0, 0.0, 0.0),
                gimbal_y: v(0.0, 1.0, 0.0),
                ..Default::default()
            },
        ],
        meshes: vec![],
    }
}

struct Rig {
    core: Core,
    now: f64,
    seq: u64,
    ut: f64,
    next_command: u32,
}

impl Rig {
    fn new(craft: &str, extra: Option<CraftDef>) -> (Rig, u32) {
        let mut catalog: Catalog = Catalog::builtin().clone();
        if let Some(c) = extra {
            catalog.insert_craft_for_test(c);
        }
        let dir: PathBuf = std::env::temp_dir().join(format!("nova-attitude-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = Config {
            data_dir: dir,
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
        };
        let mut rig = Rig { core: Core::with_catalog(config, catalog), now: 0.0, seq: 0, ut: 0.0, next_command: 1 };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        rig.command(cp::command::Op::ReportPartGeometry(geometry()));
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), ..Default::default() }));
        rig.fly(vec![unpacked(v)], None, 0);
        rig.command(cp::command::Op::ToggleRcs(cp::ToggleRcs { vessel: v }));
        rig.command(cp::command::Op::ToggleSas(cp::ToggleSas { vessel: v }));
        (rig, v)
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        self.core.handle(self.now, input)
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) -> Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn command(&mut self, op: cp::command::Op) -> u32 {
        let id = self.next_command;
        self.next_command += 1;
        let out = self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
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

    /// One frame; `applied` is the newest answer KSP says it applied.
    fn fly(&mut self, vessels: Vec<cp::VesselInput>, controls: Option<cp::Controls>, applied: u64) {
        self.seq += 1;
        self.ut += DT;
        self.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            ut: self.ut,
            warp_rate: 1.0,
            vessels,
            controls,
            separations_applied: u32::MAX,
            applied,
            ..Default::default()
        }));
    }
}

fn unpacked(vessel: u32) -> cp::VesselInput {
    cp::VesselInput {
        vessel,
        kinematics: Some(cp::Kinematics {
            body: 1,
            position: Some(cp::Vec3d { x: 700_000.0, y: 0.0, z: 0.0 }),
            velocity: Some(cp::Vec3d { x: 0.0, y: 2200.0, z: 0.0 }),
            rotation: Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
            angular_velocity: Some(cp::Vec3d { x: 0.0, y: 0.0, z: 0.0 }),
            situation: cp::Situation::Orbiting as i32,
        }),
        ..Default::default()
    }
}

/// A different mix of the six axes each frame.
fn input(i: usize) -> cp::Controls {
    let t = i as f64 * 0.37;
    cp::Controls {
        vessel: 0,
        throttle: 0.0,
        pitch: t.sin(),
        yaw: (t * 1.3).cos(),
        roll: (t * 0.7).sin() * 0.5,
        rcs_translation: Some(cp::Vec3d { x: (t * 0.9).sin(), y: (t * 1.7).cos() * 0.5, z: (t * 0.4).sin() * 0.3 }),
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    let i = ((sorted.len() as f64 * p).ceil() as usize).clamp(1, sorted.len()) - 1;
    sorted[i]
}

fn summarise(mut s: Vec<f64>) -> (f64, f64) {
    s.sort_by(|a, b| a.total_cmp(b));
    (percentile(&s, 0.5), percentile(&s, 0.99))
}

fn us(s: f64) -> String {
    format!("{:.0} µs", s * 1e6)
}

/// Median and p99 of control_vessel and of booking.
fn measure(label: &str, craft: &str, extra: Option<CraftDef>) -> ((f64, f64), (f64, f64)) {
    let (mut rig, v) = Rig::new(craft, extra);
    println!("{label}: {} parts", rig.core.world().vessels[&v].parts.len());
    // Warm up.
    for i in 0..50 {
        let applied = rig.seq;
        rig.fly(vec![unpacked(v)], Some(input(i)), applied);
    }
    let mut control = Vec::new();
    let mut with = Vec::new();
    let mut without = Vec::new();
    let mut kept = None;
    // Booking's own world and simulations.
    let mut world = rig.core.world().clone();
    let mut sims = nova_server::resources::Sims::new();
    sims.sync(&mut world, rig.core.bodies());
    let mut booking = Vec::new();
    for i in 0..FRAMES {
        // The frame that books: everything sent so far is applied.
        let applied = rig.seq;
        let t = Instant::now();
        rig.fly(vec![unpacked(v)], Some(input(i + 50)), applied);
        with.push(t.elapsed().as_secs_f64());

        // control_vessel alone, on a copy of the vessel as it stands, with
        // the authority it worked out itself the frame before: what it
        // keeps from frame to frame is its own, so the frames on which it
        // works authority out again are counted.
        let w = rig.core.world();
        let mut copy = w.vessels[&v].clone();
        copy.attitude.authority_kept = kept.take();
        let (roster, kg, ut) = (w.roster.clone(), w.kerbal_mass_kg, w.ut);
        let inp = attitude::clamp_input([0.5, -0.3, 0.2, 0.4, -0.2, 0.1]);
        let t = Instant::now();
        let a = attitude::control_vessel(&mut copy, &roster, kg, Some(&inp), ut, DT, 1, &|_, _| [0.0; 3]);
        control.push(t.elapsed().as_secs_f64());
        assert!(a.is_some());
        kept = copy.attitude.authority_kept.take();

        // Booking alone: the newest answer applied, the group re-solved.
        let bodies = rig.core.bodies();
        sims.advance(&mut world, bodies, rig.core.world().ut);
        let newest = rig.core.world().vessels[&v].attitude.sent.back().map(|(_, a)| a.clone()).unwrap_or_default();
        let bv = world.vessels.get_mut(&v).expect("the vessel");
        bv.attitude.applied = newest;
        bv.dirty = true;
        let t = Instant::now();
        sims.sync(&mut world, bodies);
        booking.push(t.elapsed().as_secs_f64());

        // The same frame as if nothing had been applied: no change booked.
        let t = Instant::now();
        rig.fly(vec![unpacked(v)], Some(input(i + 50)), 0);
        without.push(t.elapsed().as_secs_f64());
    }
    let c = summarise(control);
    let w = summarise(with);
    let wo = summarise(without);
    println!("  control_vessel      median {:>8}  p99 {:>8}", us(c.0), us(c.1));
    println!("  frame, applied      median {:>8}  p99 {:>8}", us(w.0), us(w.1));
    println!("  frame, none applied median {:>8}  p99 {:>8}", us(wo.0), us(wo.1));
    let b = summarise(booking);
    println!("  booking             median {:>8}  p99 {:>8}", us(b.0), us(b.1));
    (c, b)
}

/// Where control_vessel's time goes, stage by stage, on the vessel as the
/// core holds it after the flown frames.
fn stages(label: &str, craft: &str, extra: Option<CraftDef>) {
    use nova_server::attitude::{actuators, allocate, mass};
    let (mut rig, v) = Rig::new(craft, extra);
    for i in 0..50 {
        let applied = rig.seq;
        rig.fly(vec![unpacked(v)], Some(input(i)), applied);
    }
    let w = rig.core.world();
    let vessel = w.vessels[&v].clone();
    let (roster, kg, ut) = (w.roster.clone(), w.kerbal_mass_kg, w.ut);
    let demand = allocate::Demand { torque: [0.3, -0.2, 0.1], force: [0.4, -0.2, 0.1] };
    let mut t: Vec<Vec<f64>> = vec![Vec::new(); 5];
    for _ in 0..FRAMES {
        let now = Instant::now();
        let m = mass::mass_props(&vessel, ut, kg);
        t[0].push(now.elapsed().as_secs_f64());
        let now = Instant::now();
        let acts = actuators::actuators(&vessel, ut, &m, &roster);
        let engine = actuators::engine_torque(&vessel, &m);
        let axes = actuators::control_axes(&vessel, &roster);
        t[1].push(now.elapsed().as_secs_f64());
        let now = Instant::now();
        let a = allocate::authority(&acts, engine, &axes);
        t[2].push(now.elapsed().as_secs_f64());
        let now = Instant::now();
        let al = allocate::allocate(&acts, engine, &demand);
        t[3].push(now.elapsed().as_secs_f64());
        t[4].push(acts.columns.len() as f64);
        std::hint::black_box((a, al));
    }
    let cols = t.pop().unwrap()[0];
    println!("{label}: {cols} actuator columns");
    for (name, s) in ["mass_props", "actuators + axes", "authority", "allocate"].into_iter().zip(t) {
        let (m, p) = summarise(s);
        println!("  {name:<17} median {:>8}  p99 {:>8}", us(m), us(p));
    }
}

fn main() {
    println!("Attitude control per frame, release, {FRAMES} frames each (budget: p99 under 1 ms per vessel)\n");
    println!("Stages\n");
    stages("attitude fixture", "attitude", None);
    stages("bench-big", "bench-big", Some(big_craft()));
    println!();
    let small = measure("attitude fixture", "attitude", None);
    let big = measure("bench-big", "bench-big", Some(big_craft()));
    let control_over = small.0 .1 > 0.3e-3 || big.0 .1 > 1e-3;
    println!("\ncontrol_vessel: {}", if control_over { "OVER BUDGET (p99 0.3 ms fixture, 1 ms 40 parts)" } else { "within budget (p99 0.3 ms fixture, 1 ms 40 parts)" });
    let booking_over = small.1 .1 > 1e-3 || big.1 .1 > 1e-3;
    println!("booking: {}", if booking_over { "OVER BUDGET: p99 above 1 ms" } else { "within budget: p99 under 1 ms" });
}
