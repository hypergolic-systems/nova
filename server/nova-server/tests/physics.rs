//! The server's rigid-body physics in the core (architecture D27, D28, D30;
//! design `docs/superpowers/specs/2026-12-17-server-physics-design.md`
//! §5.2, §5.3): vessels stand on their pad and fly on the server's ticks,
//! moved by the forces the server works out, and what moved them is what
//! the resource simulation booked (control.md CTL-22).
//!
//! The core in-process on the fixture catalogue, with a KSP client that
//! sends only what a viewer does (commands and the player's input).

use std::collections::BTreeMap;
use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_server::core::{Config, Core, Input, Output};

const KSP: u64 = 1;
const UI: u64 = 2;
const KERBIN: u32 = 1;
const G0: f64 = 9.80665;
/// The fixture's boosterEngine.toml.
const BOOSTER_ISP_S: f64 = 300.0;

struct Rig {
    core: Core,
    now: f64,
    seq: u64,
    next_command: u32,
}

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-physics-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// What KSP reports of the actuators the tests fire: the booster's thrust
/// transform at its base, exhausting down its stack (protocol axes).
fn geometry() -> cp::ReportPartGeometry {
    let v = |x: f64, y: f64, z: f64| Some(cp::Vec3d { x, y, z });
    cp::ReportPartGeometry {
        parts: vec![cp::PartGeometry {
            name: "boosterEngine".into(),
            thrusts: vec![cp::Nozzle { position: v(0.0, 0.0, -0.5), direction: v(0.0, 0.0, -1.0) }],
            ..Default::default()
        }],
        meshes: vec![],
    }
}

impl Rig {
    fn new(name: &str) -> Rig {
        let config = Config {
            data_dir: data_dir(name),
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
        };
        let mut rig = Rig { core: Core::with_catalog(config, nova_server::catalog::Catalog::builtin().clone()), now: 0.0, seq: 0, next_command: 1 };
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() })) }));
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        rig.command(cp::command::Op::ReportPartGeometry(geometry()));
        rig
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

    /// A frame from KSP: the player's controls and events, no kinematics.
    fn frame(&mut self, controls: Option<cp::Controls>, events: Vec<cp::event::Kind>) {
        self.seq += 1;
        self.control(cp::client_to_server::Kind::Frame(cp::FrameInput {
            seq: self.seq,
            epoch: self.core.epoch(),
            controls,
            events: events.into_iter().map(|k| cp::Event { kind: Some(k) }).collect(),
            separations_applied: u32::MAX,
            ..Default::default()
        }));
    }

    fn tick(&mut self) {
        let before = self.core.tick();
        self.feed(Input::Tick);
        assert_eq!(self.core.tick(), before + 1, "the clock runs");
    }

    fn kinematics(&self, v: u32) -> nova_server::world::Kinematics {
        self.core.world().vessels[&v].kinematics
    }

    /// `craft` placed on `orbit`, flown, and taken off rails as KSP's
    /// physics range would: in the server's physics from the next tick.
    fn in_orbit(name: &str, craft: &str, orbit: cp::Orbit) -> (Rig, u32) {
        let mut rig = Rig::new(name);
        let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: craft.into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }));
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        rig.frame(None, vec![cp::event::Kind::OffRails(cp::OffRails { vessel: v })]);
        assert!(!rig.core.world().vessels[&v].on_rails());
        rig.tick();
        assert!(rig.core.physics().holds(v), "held by the server's physics");
        (rig, v)
    }
}

fn controls(throttle: f64, pitch: f64) -> cp::Controls {
    cp::Controls { vessel: 0, throttle, pitch, yaw: 0.0, roll: 0.0, rcs_translation: Some(cp::Vec3d::default()) }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn gravity(mu: f64, at: [f64; 3]) -> [f64; 3] {
    let r = norm(at);
    at.map(|x| -x * mu / (r * r * r))
}

fn kerbin(core: &Core) -> nova_sim::Body {
    core.bodies().bodies().iter().find(|b| b.id.0 == KERBIN).expect("Kerbin").clone()
}

/// The fixture's dart (a probe core and a nose cone over a kerosene stage
/// with fins) stands on its pad for 10 s of ticks: its height above the
/// pad holds within a centimetre, and it stays on the ground.
#[test]
fn launch_stands_on_pad() {
    let mut rig = Rig::new("stands");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    rig.tick();
    assert!(rig.core.physics().holds(v));
    let mut heights = Vec::new();
    for _ in 0..500 {
        rig.tick();
        let k = rig.kinematics(v);
        heights.push(norm(k.position));
        assert!(rig.core.world().vessels[&v].landed(), "{:?}", k.situation);
    }
    let (lo, hi) = heights.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    println!("the root's height over 10 s on the pad: {:.6} m from lowest to highest", hi - lo);
    assert!(hi - lo < 0.01, "the root's height moved by {} m", hi - lo);
}

/// The dart at full throttle (D27, CTL-22, ENG-19): it leaves the pad,
/// rising faster; and over its first second off the ground, the impulse
/// its body took beyond gravity is the propellant the resource simulation
/// booked times the engine's exhaust velocity. The air's drag at those
/// speeds is below a twentieth of a percent of the thrust; Rapier's
/// substepping biases a constant push by about 6 mm/s per burn (the
/// nova-physics finding), a hundredth of a percent here.
#[test]
fn burn_lifts_off_and_books_propellant() {
    let mut rig = Rig::new("burn");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..60 {
        rig.tick();
    }
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    rig.frame(Some(controls(1.0, 0.0)), vec![]);
    let body = kerbin(&rig.core);
    let up = |k: &nova_server::world::Kinematics| {
        let r = norm(k.position);
        k.position.map(|x| x / r)
    };
    // To the first tick off the ground.
    let mut rate = Vec::new();
    for _ in 0..200 {
        rig.tick();
        if !rig.core.world().vessels[&v].landed() {
            break;
        }
    }
    assert!(!rig.core.world().vessels[&v].landed(), "it left the pad");
    // One second of flight: (velocity, mass, where) at each tick.
    let mut track = Vec::new();
    for _ in 0..=50 {
        let k = rig.kinematics(v);
        let mass = rig.core.world().vessel_mass(v);
        track.push((k.velocity, mass, k.position));
        let rel = k.velocity;
        rate.push(rel.iter().zip(up(&k)).map(|(a, b)| a * b).sum::<f64>());
        rig.tick();
    }
    assert!(rate.windows(2).all(|w| w[1] > w[0]), "its vertical speed rises: {rate:?}");
    let dt = 0.02;
    let mut impulse = [0.0; 3];
    for w in track.windows(2) {
        let ((v0, m0, at), (v1, _, _)) = (w[0], w[1]);
        let g = gravity(body.mu, at);
        for i in 0..3 {
            impulse[i] += m0 * (v1[i] - v0[i] - g[i] * dt);
        }
    }
    let burned = track.first().unwrap().1 - track.last().unwrap().1;
    let expected = burned * BOOSTER_ISP_S * G0;
    let got = norm(impulse);
    assert!(burned > 0.0);
    let error = (got - expected).abs() / expected;
    println!("impulse {got:.1} N s, propellant {burned:.3} kg x ve = {expected:.1} N s: error {:.4} %", 100.0 * error);
    assert!(error < 0.005, "impulse {got} N s against {expected} N s booked");
}

/// SAS in free space (CTL-9): a vessel in orbit with SAS on, struck into a
/// tumble, is brought back below 0.01 rad/s within 5 s by its wheel alone,
/// in the step the answer is worked out for (D23: no answer in flight).
#[test]
fn sas_holds_attitude_in_crosswind_free_space() {
    let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() };
    let (mut rig, v) = Rig::in_orbit("sas", "attitude", orbit);
    rig.command(cp::command::Op::ToggleSas(cp::ToggleSas { vessel: v }));
    rig.tick();
    let struck = nova_server::world::Kinematics { angular_velocity: [0.15, -0.1, 0.05], ..rig.kinematics(v) };
    rig.core.set_motion_for_test(v, struck);
    rig.tick();
    assert!(norm(rig.kinematics(v).angular_velocity) > 0.1, "struck: {:?}", rig.kinematics(v).angular_velocity);
    let mut settled = None;
    for i in 1..=250 {
        rig.tick();
        let w = norm(rig.kinematics(v).angular_velocity);
        if w < 0.01 {
            settled.get_or_insert(i as f64 * 0.02);
        } else {
            settled = None;
        }
    }
    let at = settled.expect("the rate is back below 0.01 rad/s and stays there");
    println!("settled below 0.01 rad/s after {at:.2} s");
    assert!(at <= 5.0, "{at}");
}

/// The air on a vessel in flight is the server's evaluator's (AERO-3,
/// D28): at 5 km and 200 m/s through the air, the acceleration of its body
/// beyond gravity over a step is the force `nova_aero::eval::evaluate`
/// gives for its model at the step's start, over its mass.
#[test]
fn aero_drag_matches_evaluator() {
    // A state 5 km over the equator, 200 m/s through the air eastward and
    // 30 m/s down; its orbit from that, at UT 0.
    let probe = Rig::new("aero-probe");
    let body = kerbin(&probe.core);
    drop(probe);
    let omega = nova_server::world::spin(&body);
    let r = body.radius + 5000.0;
    let position = [r, 0.0, 0.0];
    let velocity = [-30.0, 200.0 + omega * r, 0.0];
    let el = nova_server::orbit::from_state(body.mu, position, velocity, 0.0).expect("an orbit");
    let orbit = cp::Orbit {
        body: KERBIN,
        semi_major_axis: el.semi_major_axis,
        eccentricity: el.eccentricity,
        inclination: el.inclination,
        lan: el.lan,
        argument_of_periapsis: el.arg_periapsis,
        mean_anomaly_at_epoch: el.mean_anomaly_at_epoch,
        epoch: el.epoch,
    };
    let (mut rig, v) = Rig::in_orbit("aero", "chute-stack", orbit);
    let mut worst: f64 = 0.0;
    for _ in 0..20 {
        let k0 = rig.kinematics(v);
        let com = rig.core.physics().centre_of_mass(v).expect("held");
        let mass = rig.core.world().vessel_mass(v);
        let ut = rig.core.ut();
        let (model, _) = rig.core.aero_models().get(v).expect("a model");
        let model = model.clone();
        // The evaluator's force at the step's start, in the world.
        let state = nova_physics::RigidState {
            position: nova_physics::V3::from_array(k0.position),
            velocity: nova_physics::V3::from_array(k0.velocity),
            rotation: nova_physics::Q::from_xyzw(k0.rotation[0], k0.rotation[1], k0.rotation[2], k0.rotation[3]),
            angular_velocity: nova_physics::V3::from_array(k0.angular_velocity),
        };
        let flow = nova_server::physics::vessel_flow(&state, nova_physics::V3::from_array(com), nova_physics::V3::new(0.0, 0.0, omega));
        let air = nova_server::aero::air(body.atmosphere.as_ref(), norm(com) - body.radius);
        let chutes: BTreeMap<u32, f64> = BTreeMap::new();
        let (force, _) = nova_aero::eval::evaluate(&model, &air, flow.velocity, flow.angular_velocity, flow.com, &BTreeMap::new(), &chutes, &mut BTreeMap::new(), false);
        let force = state.rotation * nova_physics::V3::new(force[0], force[2], force[1]);
        let expected = [force.x / mass, force.y / mass, force.z / mass];
        assert!(norm(expected) > 1.0, "a real drag: {expected:?} m/s²");
        rig.tick();
        assert!((rig.core.ut() - ut - 0.02).abs() < 1e-9, "one step");
        let k1 = rig.kinematics(v);
        let g = gravity(body.mu, com);
        // The root's velocity is the centre of mass's less ω × (com − root),
        // and that term moves as the rate does.
        let lever = |k: &nova_server::world::Kinematics, com: [f64; 3]| {
            let w = k.angular_velocity;
            let d = sub(com, k.position);
            [w[1] * d[2] - w[2] * d[1], w[2] * d[0] - w[0] * d[2], w[0] * d[1] - w[1] * d[0]]
        };
        let com1 = rig.core.physics().centre_of_mass(v).expect("held");
        let v0: Vec<f64> = (0..3).map(|i| k0.velocity[i] + lever(&k0, com)[i]).collect();
        let v1: Vec<f64> = (0..3).map(|i| k1.velocity[i] + lever(&k1, com1)[i]).collect();
        let a: [f64; 3] = std::array::from_fn(|i| (v1[i] - v0[i]) / 0.02 - g[i]);
        let error = norm(sub(a, expected)) / norm(expected);
        worst = worst.max(error);
    }
    println!("aerodynamic acceleration against the evaluator: worst error {:.5} %", 100.0 * worst);
    assert!(worst < 1e-3, "{worst}");
}
