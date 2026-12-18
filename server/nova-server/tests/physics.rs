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
use nova_server::core::{Config, Core, Input, Output, MAX_PHYSICS_WARP};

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
/// transform at its base, exhausting down its stack, and an RCS block's
/// nozzle each way along each of its axes (protocol axes).
fn geometry() -> cp::ReportPartGeometry {
    let v = |x: f64, y: f64, z: f64| Some(cp::Vec3d { x, y, z });
    let six = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
    cp::ReportPartGeometry {
        parts: vec![
            cp::PartGeometry {
                name: "boosterEngine".into(),
                thrusts: vec![cp::Nozzle { position: v(0.0, 0.0, -0.5), direction: v(0.0, 0.0, -1.0) }],
                ..Default::default()
            },
            cp::PartGeometry { name: "rcsBlock".into(), rcs_nozzles: six.iter().map(|d| cp::Nozzle { position: v(0.0, 0.0, 0.0), direction: v(d[0], d[1], d[2]) }).collect(), ..Default::default() },
        ],
        meshes: vec![],
    }
}

/// The fixture's RCS blocks: thrust per nozzle, N, and Isp, s (rcsBlock.toml).
const RCS_THRUST_N: f64 = 1000.0;
const RCS_ISP_S: f64 = 230.0;

impl Rig {
    fn new(name: &str) -> Rig {
        Rig::open(data_dir(name), nova_server::catalog::Catalog::builtin().clone())
    }

    /// A core on `data_dir` as it is (a new server on an old data directory).
    fn open(data_dir: PathBuf, catalog: nova_server::catalog::Catalog) -> Rig {
        let config = Config {
            data_dir,
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
        };
        let mut rig = Rig { core: Core::with_catalog(config, catalog), now: 0.0, seq: 0, next_command: 1 };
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

    /// The centre of mass's velocity, world.
    fn com_velocity(&self, v: u32) -> ([f64; 3], [f64; 3]) {
        let k = self.kinematics(v);
        let com = self.core.physics().centre_of_mass(v).expect("held");
        let d = sub(com, k.position);
        let w = k.angular_velocity;
        let lever = [w[1] * d[2] - w[2] * d[1], w[2] * d[0] - w[0] * d[2], w[0] * d[1] - w[1] * d[0]];
        ([k.velocity[0] + lever[0], k.velocity[1] + lever[1], k.velocity[2] + lever[2]], com)
    }

    /// Hydrazine on board, kg.
    fn hydrazine(&self, v: u32) -> f64 {
        let w = self.core.world();
        let density = self.core.catalog().resource("Hydrazine").unwrap().density;
        w.vessels[&v].parts.iter().flat_map(|p| &p.tanks).filter(|t| t.resource == "Hydrazine").map(|t| t.level.at(w.ut, t.capacity)).sum::<f64>() * density
    }

    /// The forces and torques the vessel's actuators gave in the step just
    /// taken (what the server applies: the answer and the solver's share),
    /// world axes by the attitude `rotation` it began with.
    fn applied(&self, v: u32, rotation: [f64; 4]) -> Vec<nova_server::attitude::actuators::Load> {
        let w = self.core.world();
        let vessel = &w.vessels[&v];
        let axes = nova_server::attitude::actuators::control_axes(vessel, &w.roster);
        let q = nova_physics::Q::from_xyzw(rotation[0], rotation[1], rotation[2], rotation[3]);
        let turn = |a: [f64; 3]| {
            let r = q * nova_physics::V3::from_array(a);
            [r.x, r.y, r.z]
        };
        nova_server::attitude::actuators::applied_loads(vessel, &axes).into_iter().map(|l| nova_server::attitude::actuators::Load { force: turn(l.force), torque: turn(l.torque), ..l }).collect()
    }

    fn kinematics(&self, v: u32) -> nova_server::world::Kinematics {
        self.core.world().vessels[&v].kinematics
    }

    /// `craft` placed on `orbit` (on rails) and flown: the server takes it
    /// off rails into its physics at the next tick (design §5.2).
    fn in_orbit(name: &str, craft: &str, orbit: cp::Orbit) -> (Rig, u32) {
        let mut rig = Rig::new(name);
        let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: craft.into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }));
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        assert!(rig.core.world().vessels[&v].on_rails());
        rig.tick();
        assert!(!rig.core.world().vessels[&v].on_rails());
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

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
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
        // Independently of the evaluator: the body is slowed against its
        // motion through the air, v − Ω × r, more along it than across (a
        // body with no wing, broadside, makes some lift but less drag).
        let through = sub(v0.clone().try_into().unwrap(), [-omega * com[1], omega * com[0], 0.0]);
        let along = dot(a, through) / norm(through);
        let across = (norm(a).powi(2) - along * along).max(0.0).sqrt();
        assert!(along < 0.0 && -along > across, "the air slows it: {a:?} against {through:?}");
    }
    println!("aerodynamic acceleration against the evaluator: worst error {:.5} %", 100.0 * worst);
    assert!(worst < 1e-3, "{worst}");
}

/// ENG-19, CTL-22: RCS translating a vessel in orbit for a second. The
/// thrust its nozzles gave each step (throttle times the solver's share)
/// is exactly the hydrazine booked times the nozzles' exhaust velocity,
/// and the impulse its body took beyond gravity is the sum of their
/// forces.
#[test]
fn rcs_impulse_is_what_the_hydrazine_booked_gives() {
    let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() };
    let (mut rig, v) = Rig::in_orbit("rcs-impulse", "attitude", orbit);
    rig.command(cp::command::Op::ToggleRcs(cp::ToggleRcs { vessel: v }));
    let body = kerbin(&rig.core);
    let mut thrust_impulse = 0.0;
    let (mut given, mut received) = ([0.0; 3], [0.0; 3]);
    let start = rig.hydrazine(v);
    for i in 0..50 {
        // A different translation every few steps.
        let axis = [1.0, -0.6, 0.3].map(|x: f64| x * if (i / 7) % 2 == 0 { 1.0 } else { -0.5 });
        rig.frame(Some(cp::Controls { vessel: 0, throttle: 0.0, rcs_translation: Some(cp::Vec3d { x: axis[0], y: axis[1], z: axis[2] }), ..Default::default() }), vec![]);
        let k0 = rig.kinematics(v);
        let (v0, com) = rig.com_velocity(v);
        let m0 = rig.core.world().vessel_mass(v);
        rig.tick();
        let (v1, _) = rig.com_velocity(v);
        let g = gravity(body.mu, com);
        for (j, x) in received.iter_mut().enumerate() {
            *x += m0 * (v1[j] - v0[j] - g[j] * 0.02);
        }
        for l in rig.applied(v, k0.rotation) {
            thrust_impulse += norm(l.force) * 0.02;
            for (j, x) in given.iter_mut().enumerate() {
                *x += l.force[j] * 0.02;
            }
        }
    }
    let booked = start - rig.hydrazine(v);
    let expected = booked * RCS_ISP_S * G0;
    assert!(booked > 0.0 && thrust_impulse > 10.0 * RCS_THRUST_N * 0.02, "the nozzles fired");
    let error = (thrust_impulse - expected).abs() / expected;
    let body_error = norm(sub(received, given)) / norm(given);
    println!("RCS: {thrust_impulse:.3} N s given against {expected:.3} N s booked ({:.2e}); body {:.2e}", error, body_error);
    assert!(error < 1e-6, "{thrust_impulse} N s given, {expected} N s booked");
    assert!(body_error < 1e-3, "the body took {received:?} N s of {given:?}");
}

/// POW-22, CTL-22: a wheel pitching a vessel in orbit. The torque it gave
/// each step is what was booked against it (its draw, in its ratings, is
/// the torque's share of its rating), and the angular momentum its body
/// took is the sum of those torques.
#[test]
fn wheel_torque_is_what_the_body_receives_and_what_is_booked() {
    let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() };
    let (mut rig, v) = Rig::in_orbit("wheel-torque", "attitude", orbit);
    let wheel = rig.core.world().vessels[&v].parts.iter().find(|p| p.name == "wheelCore").unwrap().id;
    let rated = rig.core.catalog().part("wheelCore").unwrap().wheel.as_ref().unwrap().torque_nm;
    let (mut given, mut l0) = ([0.0; 3], None);
    for i in 0..20 {
        let pitch = if i < 10 { 0.8 } else { -0.3 };
        rig.frame(Some(controls(0.0, pitch)), vec![]);
        let k0 = rig.kinematics(v);
        l0.get_or_insert(rig.core.physics().angular_momentum(v).unwrap());
        rig.tick();
        let loads = rig.applied(v, k0.rotation);
        let torque = loads.iter().filter(|l| l.part == wheel).fold([0.0; 3], |a, l| [a[0] + l.torque[0], a[1] + l.torque[1], a[2] + l.torque[2]]);
        assert!(norm(torque) > 0.0, "the wheel turns it");
        for (j, x) in given.iter_mut().enumerate() {
            *x += torque[j] * 0.02;
        }
        // What was booked: the torque's share of the rating on each
        // control axis (the axes in the world by the same rotation).
        let w = rig.core.world();
        let axes = nova_server::attitude::actuators::control_axes(&w.vessels[&v], &w.roster);
        let q = nova_physics::Q::from_xyzw(k0.rotation[0], k0.rotation[1], k0.rotation[2], k0.rotation[3]);
        let share: f64 = (0..3)
            .map(|a| {
                let axis = q * nova_physics::V3::from_array(axes[a]);
                dot(torque, [axis.x, axis.y, axis.z]).abs() / rated[a]
            })
            .sum();
        let drew = w.vessels[&v].part(wheel).unwrap().devices.wheel;
        assert!((share - drew).abs() < 1e-9, "step {i}: gave {share} of its rating, booked {drew}");
    }
    let l1 = rig.core.physics().angular_momentum(v).unwrap();
    let took = sub(l1, l0.unwrap());
    let error = norm(sub(took, given)) / norm(given);
    println!("wheel: angular momentum taken {took:?} against {given:?} given: {error:.2e}");
    assert!(error < 1e-3, "{took:?} against {given:?}");
}

/// D30: a vessel the server's physics holds has the situation its
/// physics gives it; KSP's SituationChanged is not taken.
#[test]
fn ksp_s_situation_is_not_taken_for_a_held_vessel() {
    let mut rig = Rig::new("situation");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    rig.tick();
    assert!(rig.core.physics().holds(v));
    rig.frame(None, vec![cp::event::Kind::SituationChanged(cp::SituationChanged { vessel: v, situation: cp::Situation::Orbiting as i32 })]);
    assert!(rig.core.world().vessels[&v].landed(), "{:?}", rig.kinematics(v).situation);
    rig.tick();
    assert!(rig.core.world().vessels[&v].landed(), "{:?}", rig.kinematics(v).situation);
}

/// D33 (the ground the server knows): a vessel on its pad, saved, and
/// loaded by a new server that has launched nothing, stands on the pad
/// still: its height holds within a centimetre over 5 s.
#[test]
fn reloaded_vessel_on_pad_stands() {
    let dir = data_dir("reload");
    let v = {
        let mut rig = Rig::open(dir.clone(), nova_server::catalog::Catalog::builtin().clone());
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
        for _ in 0..60 {
            rig.tick();
        }
        rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        v
    };
    let mut rig = Rig::open(dir, nova_server::catalog::Catalog::builtin().clone());
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert!(rig.core.world().vessels.contains_key(&v));
    rig.tick();
    assert!(rig.core.physics().holds(v), "held: the pad is known");
    let mut heights = Vec::new();
    for _ in 0..250 {
        rig.tick();
        heights.push(norm(rig.kinematics(v).position));
        assert!(rig.core.world().vessels[&v].landed());
    }
    let (lo, hi) = heights.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    println!("reloaded on the pad: {:.6} m from lowest to highest over 5 s", hi - lo);
    assert!(hi - lo < 0.01, "{}", hi - lo);
}

/// Design §5.2, D33: a vessel with nothing to collide with is not put in
/// the physics, where it would fall through the ground: it stays on rails,
/// where it stands, turning with the body.
#[test]
fn vessel_without_hulls_stays_on_rails() {
    use nova_server::catalog::{Catalog, CraftDef, PartDef};
    let mut catalog = Catalog::builtin().clone();
    let mut part = PartDef::clone(catalog.part("probeCore").unwrap());
    part.name = "hullless".into();
    part.colliders.clear();
    catalog.insert_part_for_test(std::sync::Arc::new(part));
    let mut craft = CraftDef::clone(catalog.craft("probe").unwrap());
    craft.name = "hullless".into();
    craft.parts[0].part = "hullless".into();
    catalog.insert_craft_for_test(craft);
    let mut rig = Rig::open(data_dir("hullless"), catalog);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "hullless".into(), ..Default::default() }));
    rig.tick();
    let held = |rig: &Rig| rig.core.physics().holds(v);
    assert!(!held(&rig));
    let fix = rig.core.world().vessels[&v].surface.expect("on rails on the ground");
    for _ in 0..100 {
        rig.tick();
        assert!(!held(&rig) && rig.core.world().vessels[&v].on_rails());
    }
    assert_eq!(rig.core.world().vessels[&v].surface, Some(fix), "where it stands");
}

/// Kepler's motion of a point from `r0`, `v0` over `dt` (an ellipse), by
/// the f and g functions of the eccentric anomaly: independent of the
/// server's orbit code.
fn kepler(mu: f64, r0: [f64; 3], v0: [f64; 3], dt: f64) -> ([f64; 3], [f64; 3]) {
    let r0n = norm(r0);
    let a = 1.0 / (2.0 / r0n - dot(v0, v0) / mu);
    assert!(a > 0.0, "an ellipse");
    let n = (mu / (a * a * a)).sqrt();
    let sigma = dot(r0, v0) / mu.sqrt();
    let m = n * dt;
    // Kepler's equation in the change of eccentric anomaly.
    let f = |e: f64| e - (1.0 - r0n / a) * e.sin() + sigma / a.sqrt() * (1.0 - e.cos()) - m;
    let df = |e: f64| 1.0 - (1.0 - r0n / a) * e.cos() + sigma / a.sqrt() * e.sin();
    let mut e = m;
    for _ in 0..50 {
        let step = f(e) / df(e);
        e -= step;
        if step.abs() < 1e-15 {
            break;
        }
    }
    let r = a + (r0n - a) * e.cos() + sigma * a.sqrt() * e.sin();
    let ff = 1.0 - a / r0n * (1.0 - e.cos());
    let gg = dt - (a * a * a / mu).sqrt() * (e - e.sin());
    let fd = -(mu * a).sqrt() / (r * r0n) * e.sin();
    let gd = 1.0 - a / r * (1.0 - e.cos());
    (std::array::from_fn(|i| ff * r0[i] + gg * v0[i]), std::array::from_fn(|i| fd * r0[i] + gd * v0[i]))
}

impl Rig {
    /// Ask for warp at `rate` (SetWarp).
    fn warp(&mut self, rate: f64) {
        self.command(cp::command::Op::SetWarp(cp::SetWarp { rate }));
    }

    /// The root's place in the body's own (turning) axes.
    fn on_the_ground(&self, v: u32) -> [f64; 3] {
        let body = kerbin(&self.core);
        let a = -nova_server::world::meridian(&body, self.core.ut());
        let p = self.kinematics(v).position;
        [a.cos() * p[0] - a.sin() * p[1], a.sin() * p[0] + a.cos() * p[1], p[2]]
    }

    /// Tick until UT has moved on by `seconds`.
    fn run_for(&mut self, seconds: f64) {
        let until = self.core.ut() + seconds;
        while self.core.ut() < until {
            self.tick();
        }
    }
}

/// Design §5.2, architecture §5.9 (leaving and entering physics): rails
/// warp, or a rate brought down into physics warp and up again, puts a
/// vessel on rails inside the server from its state in the physics and
/// takes it back from its trajectory's state. In orbit, after 1000 s at
/// 100x, its centre of mass is where Kepler's motion from the state it
/// left with puts it, within a metre and a millimetre a second; on the
/// pad, it stands where it stood on the turning ground, within a
/// centimetre.
#[test]
fn rails_round_trip_keeps_state() {
    // In orbit, through 100x and back.
    let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() };
    let (mut rig, v) = Rig::in_orbit("rails-orbit", "attitude", orbit);
    let mu = kerbin(&rig.core).mu;
    for _ in 0..10 {
        rig.tick();
    }
    let check = |rig: &mut Rig, rate: f64, back: f64, seconds: f64, what: &str| {
        let (v0, c0) = rig.com_velocity(v);
        let ut0 = rig.core.ut();
        rig.warp(rate);
        rig.tick();
        assert!(!rig.core.physics().holds(v) && rig.core.world().vessels[&v].on_rails(), "{what}: on rails");
        rig.run_for(seconds - (rig.core.ut() - ut0));
        rig.warp(back);
        rig.tick();
        assert!(rig.core.physics().holds(v) && !rig.core.world().vessels[&v].on_rails(), "{what}: in the physics again");
        let (v1, c1) = rig.com_velocity(v);
        let (pk, vk) = kepler(mu, c0, v0, rig.core.ut() - ut0);
        let (dp, dv) = (norm(sub(c1, pk)), norm(sub(v1, vk)));
        println!("{what}: after {:.1} s the centre of mass is {dp:.3e} m and {dv:.3e} m/s from Kepler's", rig.core.ut() - ut0);
        assert!(dp < 1.0 && dv < 1e-3, "{what}: {dp} m, {dv} m/s from Kepler's motion");
    };
    check(&mut rig, 100.0, 1.0, 1000.0, "orbit, 100x to 1x");
    // Whatever brings the clock's rate down into physics warp (the
    // player, backpressure, an event ahead) takes the vessel back: here
    // from 10x to the edge of physics warp.
    check(&mut rig, 10.0, MAX_PHYSICS_WARP, 200.0, "orbit, 10x to 4x");

    // On the pad, through 100x and back.
    let mut rig = Rig::new("rails-pad");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..100 {
        rig.tick();
    }
    let before = rig.on_the_ground(v);
    rig.warp(100.0);
    rig.run_for(1000.0);
    assert!(rig.core.world().vessels[&v].surface.is_some(), "held on the ground");
    rig.warp(1.0);
    let mut worst: f64 = 0.0;
    for _ in 0..150 {
        rig.tick();
        assert!(rig.core.physics().holds(v) && rig.core.world().vessels[&v].landed());
        worst = worst.max(norm(sub(rig.on_the_ground(v), before)));
    }
    println!("pad: the root within {worst:.3e} m of where it stood, over 3 s back in the physics");
    assert!(worst < 0.01, "{worst} m");
}

/// Architecture §8, design §5.9: a save is the world's state, the motion
/// of the vessels in the server's physics included, written at once. A
/// quicksave mid-ascent and a quickload give the same next 100 ticks as
/// the run that was never saved.
#[test]
fn quicksave_quickload_restores_motion() {
    let (mut never, v) = ascent(Rig::new("qs-never"));
    let unsaved = record(&mut never, v);
    let (mut rig, v) = ascent(Rig::new("qs-saved"));
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    let saved = record(&mut rig, v);
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    rig.frame(Some(controls(1.0, 0.05)), vec![]);
    let loaded = record(&mut rig, v);
    assert_eq!(first_difference(&saved, &unsaved), None, "saving changed nothing");
    assert_eq!(first_difference(&loaded, &unsaved), None, "the loaded run is the run that was never saved");
}

/// Architecture §8, §6: the same, loaded by a new server (a new session,
/// its clock at tick 0, behind the saved game's): it counts UT on as the
/// saved game did, and the next 100 ticks are the unsaved run's, bit for
/// bit.
#[test]
fn a_new_server_loading_a_quicksave_steps_on_as_the_saved_game() {
    let (mut never, v) = ascent(Rig::new("qs-fresh-never"));
    let unsaved = record(&mut never, v);
    let dir = data_dir("qs-fresh");
    let (mut rig, v) = ascent(Rig::open(dir.clone(), nova_server::catalog::Catalog::builtin().clone()));
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    drop(rig);
    let mut rig = Rig::open(dir, nova_server::catalog::Catalog::builtin().clone());
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert!(rig.core.tick() < 300, "a fresh clock, behind the saved game's anchor: {}", rig.core.tick());
    rig.frame(Some(controls(1.0, 0.05)), vec![]);
    let loaded = record(&mut rig, v);
    assert_eq!(first_difference(&loaded, &unsaved), None, "the new server's run is the run that was never saved");
}

/// The dart launched, staged at full throttle with a little pitch, and
/// flown 3 s: mid-ascent, off the pad.
fn ascent(mut rig: Rig) -> (Rig, u32) {
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..60 {
        rig.tick();
    }
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    rig.frame(Some(controls(1.0, 0.05)), vec![]);
    for _ in 0..150 {
        rig.tick();
    }
    assert!(!rig.core.world().vessels[&v].landed(), "off the pad");
    (rig, v)
}

type Step = (u64, Vec<u64>, Vec<u64>, Vec<u64>, Vec<u64>, u64);

/// The next 100 ticks' UT, motion and mass, as bits.
fn record(rig: &mut Rig, v: u32) -> Vec<Step> {
    (0..100)
        .map(|_| {
            rig.tick();
            let k = rig.kinematics(v);
            let bits = |a: &[f64]| a.iter().map(|x| x.to_bits()).collect::<Vec<u64>>();
            (rig.core.ut().to_bits(), bits(&k.position), bits(&k.velocity), bits(&k.rotation), bits(&k.angular_velocity), rig.core.world().vessel_mass(v).to_bits())
        })
        .collect()
}

fn first_difference(a: &[Step], b: &[Step]) -> Option<usize> {
    a.iter().zip(b).position(|(x, y)| x != y)
}

