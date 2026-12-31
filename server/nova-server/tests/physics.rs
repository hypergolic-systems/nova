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

mod common;
use common::flat_quads;
use nova_scripted_client::ground::named;

const KSP: u64 = 1;
const UI: u64 = 2;
const KERBIN: u32 = 1;
const G0: f64 = 9.80665;
/// The fixture's boosterEngine.toml.
const BOOSTER_ISP_S: f64 = 300.0;

struct Rig {
    core: Core,
    now: f64,
    next_command: u32,
    /// Answer the server's `TerrainWanted` as KSP would, with flat ground
    /// `ground_m` above the body's radius (architecture §5.10).
    answer_terrain: bool,
    ground_m: f64,
    /// Ground other than flat: its distance from the body's centre along
    /// each body-fixed direction.
    ground: Option<Box<dyn Fn(nova_physics::V3) -> f64>>,
    /// Every `TerrainWanted` the server sent.
    wanted: Vec<cp::TerrainWanted>,
    /// Every `SceneryWanted` the server sent in answer to a command.
    scenery_wanted: Vec<cp::SceneryWanted>,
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
        Rig::open_by(data_dir, catalog, Default::default())
    }

    fn open_by(data_dir: PathBuf, catalog: nova_server::catalog::Catalog, rules: nova_server::rules::Rules) -> Rig {
        let config = Config {
            data_dir,
            dev: true,
            dev_commands: true,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
            journal: false,
            nova_terrain: false,
            rules,
        };
        let mut rig = Rig { core: Core::with_catalog(config, catalog), now: 0.0, next_command: 1, answer_terrain: true, ground_m: 0.0, ground: None, wanted: Vec::new(), scenery_wanted: Vec::new() };
        // As main.rs starts a server: the scenery cached in its data
        // directory.
        nova_server::scenery_cache::load_into(&mut rig.core);
        rig.feed(Input::ControlOpened(KSP));
        rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        rig.feed(Input::TopicOpened(UI));
        rig.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(tp::client_message::Kind::Hello(tp::Hello { protocol: tp::PROTOCOL, ..Default::default() })) }));
        // Over another server's quicksave there is that to load, which a
        // new game would keep aside.
        if !rig.core.data_dir().join("saves/quicksave.nvs").exists() {
            rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        }
        rig.command(cp::command::Op::ReportPartGeometry(geometry()));
        rig
    }

    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        // As net.rs does: the scenery KSP sent, into the cache.
        for r in &out.scenery {
            nova_server::scenery_cache::write(self.core.data_dir(), r).expect("the scenery cached");
        }
        for (_, m) in &out.control {
            if let Some(cp::server_to_client::Kind::TerrainWanted(w)) = &m.kind {
                self.wanted.push(w.clone());
                if self.answer_terrain {
                    let quads = match &self.ground {
                        Some(g) => common::quads_on(w, self.core.bodies(), g.as_ref()),
                        None => flat_quads(w, self.core.bodies(), self.ground_m),
                    };
                    let r = self.send_quads(quads);
                    assert_eq!(r.status, cp::Status::Ok as i32, "the server took the ground it asked for: {}", r.message);
                }
            }
        }
        out
    }

    /// Terrain quads from KSP; the answer.
    fn send_quads(&mut self, quads: cp::TerrainQuads) -> cp::CommandResult {
        self.command_result(cp::command::Op::TerrainQuads(quads))
    }

    /// KSP's answer to `w`: flat ground `height_m` above the radius.
    fn answer(&mut self, w: &cp::TerrainWanted, height_m: f64) -> cp::CommandResult {
        let quads = flat_quads(w, self.core.bodies(), height_m);
        self.send_quads(quads)
    }

    fn command_result(&mut self, op: cp::command::Op) -> cp::CommandResult {
        let id = self.next_command;
        self.next_command += 1;
        self.now += 0.001;
        let out = self.core.handle(self.now, Input::Control(KSP, cp::ClientToServer { kind: Some(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) })) }));
        for r in &out.scenery {
            nova_server::scenery_cache::write(self.core.data_dir(), r).expect("the scenery cached");
        }
        for (_, m) in &out.control {
            if let Some(cp::server_to_client::Kind::SceneryWanted(w)) = &m.kind {
                self.scenery_wanted.push(w.clone());
            }
        }
        out.control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) if r.id == id => Some(r.clone()),
                _ => None,
            })
            .expect("a result")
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

    /// The player's controls from KSP for the next tick, on the real-time
    /// channel: `[pitch, yaw, roll, x, y, z]` and the throttle; none: the
    /// stick let go, the throttle where it is.
    fn frame(&mut self, controls: Option<([f64; 6], f64)>) {
        let throttle = self.core.world().vessels.get(&self.core.world().active_vessel).map_or(0.0, |v| v.throttle);
        let (axes, throttle) = controls.unwrap_or(([0.0; 6], throttle));
        let input = common::controls(&self.core, axes, throttle);
        self.feed(input);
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
        // The first tick asks for the ground under it if it is low (KSP
        // answers at once); the next takes it into the physics.
        rig.tick();
        if !rig.core.physics().holds(v) {
            rig.tick();
        }
        assert!(!rig.core.world().vessels[&v].on_rails());
        assert!(rig.core.physics().holds(v), "held by the server's physics");
        (rig, v)
    }
}

fn controls(throttle: f64, pitch: f64) -> ([f64; 6], f64) {
    ([pitch, 0.0, 0.0, 0.0, 0.0, 0.0], throttle)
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
/// pad holds within a centimetre, and it stays on the ground, before its
/// launch: a contact lost for a step as it rocks is no lift-off.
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
        assert_eq!(k.situation, nova_server::world::Situation::Prelaunch);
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
    rig.frame(Some(controls(1.0, 0.0)));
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
    rig.command(cp::command::Op::SetSas(cp::SetSas { vessel: v, on: true }));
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

/// CTL-15, CTL-21: the gimbal aims the engine's thrust through the centre
/// of mass the server's physics turns the vessel about. A stock engine's
/// collider hangs below its origin (the LV-T45's is 1.6 m long, all below
/// it), and the body's centre of mass is its colliders' at their parts'
/// masses: here the attitude craft's gimballed engine is reported with a
/// collider a metre long hung below its origin. With SAS off and no
/// input, at full thrust for 5 s, it burns straight and does not spin up.
#[test]
fn a_gimbal_aims_through_the_bodys_centre_of_mass() {
    let mut rig = Rig::new("gimbal-com");
    let mut report = nova_scripted_client::geometry::geometry_report();
    report.parts.retain(|p| p.name == "gimbalEngine" || p.name == "rcsBlock");
    // A closed box about KSP's +Y, from 1.5 m to 0.5 m below the origin.
    let (r, lo, hi) = (0.3f32, -1.5f32, -0.5f32);
    let mut vertices = Vec::new();
    for y in [lo, hi] {
        for (x, z) in [(-r, -r), (r, -r), (r, r), (-r, r)] {
            vertices.extend([x, y, z]);
        }
    }
    let faces: [[u32; 4]; 6] = [[0, 1, 2, 3], [4, 7, 6, 5], [0, 4, 5, 1], [1, 5, 6, 2], [2, 6, 7, 3], [3, 7, 4, 0]];
    let indices: Vec<u32> = faces.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).collect();
    let placement = |kind: cp::MeshKind| cp::MeshPlacement { kind: kind as i32, triangles: Some(cp::MeshTriangles { vertices: vertices.clone(), indices: indices.clone() }), object: "hung".into(), ..Default::default() };
    report.meshes = vec![cp::PartMeshes { name: "gimbalEngine".into(), variant: String::new(), state: cp::ShapeState::Fixed as i32, meshes: vec![placement(cp::MeshKind::Renderer), placement(cp::MeshKind::MeshCollider)] }];
    let r = rig.command_result(cp::command::Op::ReportPartGeometry(report));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "attitude".into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    for _ in 0..2 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v));
    let parts_com = nova_server::attitude::mass::mass_props(&rig.core.world().vessels[&v], rig.core.world().ut, 0.0).com;
    let body_com = rig.core.physics().attitude_mass(rig.core.world(), v, rig.core.world().ut).expect("held").com;
    assert!(norm(sub(parts_com, body_com)) > 0.05, "the hung collider moves the body's centre of mass off the parts' origins: {parts_com:?} {body_com:?}");
    let start = rig.kinematics(v).rotation;
    rig.frame(Some(controls(1.0, 0.0)));
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    let mut spin: f64 = 0.0;
    for _ in 0..250 {
        rig.frame(Some(controls(1.0, 0.0)));
        rig.tick();
        spin = spin.max(norm(rig.kinematics(v).angular_velocity));
    }
    let q = rig.kinematics(v).rotation;
    let d = (q[0] * start[0] + q[1] * start[1] + q[2] * start[2] + q[3] * start[3]).abs().min(1.0);
    let turned = (2.0 * d.acos()).to_degrees();
    println!("5 s at full thrust: turned {turned:.4} degrees, spin at most {spin:.2e} rad/s");
    assert!(rig.core.world().vessels[&v].parts.iter().any(|p| p.thrust() > 0.0), "the engine burns");
    assert!(turned < 0.5 && spin < 0.01, "turned {turned} degrees, spun up to {spin} rad/s");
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
    rig.command(cp::command::Op::SetRcs(cp::SetRcs { vessel: v, on: true }));
    let body = kerbin(&rig.core);
    let mut thrust_impulse = 0.0;
    let (mut given, mut received) = ([0.0; 3], [0.0; 3]);
    let start = rig.hydrazine(v);
    for i in 0..50 {
        // A different translation every few steps.
        let axis = [1.0, -0.6, 0.3].map(|x: f64| x * if (i / 7) % 2 == 0 { 1.0 } else { -0.5 });
        rig.frame(Some(([0.0, 0.0, 0.0, axis[0], axis[1], axis[2]], 0.0)));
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
        rig.frame(Some(controls(0.0, pitch)));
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
    rig.frame(Some(controls(1.0, 0.05)));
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
    rig.frame(Some(controls(1.0, 0.05)));
    let loaded = record(&mut rig, v);
    assert_eq!(first_difference(&loaded, &unsaved), None, "the new server's run is the run that was never saved");
}

/// Architecture §6, §8: a quickload asked for from rails warp starts the
/// new timeline at real time and counts UT on from the save's anchor at
/// that rate, not at the warp the old timeline had: the next 100 ticks
/// are the run that was never saved, bit for bit.
#[test]
fn a_quickload_from_warp_steps_on_as_the_saved_game() {
    let in_orbit = |name: &str| {
        let (mut rig, v) = Rig::craft_in_orbit(name, "stack-overlap", [0.0; 3]);
        for _ in 0..10 {
            rig.tick();
        }
        (rig, v)
    };
    let (mut never, v) = in_orbit("qs-warp-never");
    never.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    let unsaved = record(&mut never, v);
    let (mut rig, v) = in_orbit("qs-warp");
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    rig.warp(100.0);
    for _ in 0..20 {
        rig.tick();
    }
    assert!(rig.core.world().vessels[&v].on_rails(), "on rails at 100x");
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    let loaded = record(&mut rig, v);
    assert_eq!(first_difference(&loaded, &unsaved), None, "the loaded run is the run that was never saved");
}

/// The dart launched, staged at full throttle with a little pitch, and
/// flown 3 s: mid-ascent, off the pad.
fn ascent(mut rig: Rig) -> (Rig, u32) {
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..60 {
        rig.tick();
    }
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    rig.frame(Some(controls(1.0, 0.05)));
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


// ---- Structure changes (design §5.5; vessels.md VES-1) -------------------------

/// A craft of the fixture's parts at rest poses: (part, parent, stage,
/// KSP's (x, y) of its origin).
fn placed_craft(name: &str, parts: &[(&str, Option<usize>, Option<usize>, [f32; 2])]) -> nova_server::catalog::CraftDef {
    use nova_proto::save as pb;
    use nova_server::catalog::{CraftDef, CraftPart, Placement};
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
                placement: Placement {
                    org_pos: Some(pb::Vec3 { x, y, z: 0.0 }),
                    org_rot: Some(pb::Quat { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
                    attachment: None,
                },
                tanks: None,
                antenna_relay: false, legs_extended: false,
                shape: Default::default(),
                seat_titles: Vec::new(),
                source: (0, 0),
            })
            .collect(),
    }
}

/// The fixture catalogue with test crafts at rest poses:
/// - `stack`: a probe core on a tank, a decoupler (the first stage), a
///   tank and an engine, each part's hull touching the next;
/// - `stack-overlap`: the same with the decoupler's hull 5 cm into each
///   tank's, as stock's colliders overlap at their nodes;
/// - `srb-stack`: a probe core on a tank, a decoupler overlapping it and
///   the solid motor below (the motor first, then the decoupler);
/// - `tee`: a tank as root, a probe core and nose cone on its top and a
///   monopropellant tank on its side, which hang from it.
fn stack_catalog() -> nova_server::catalog::Catalog {
    let mut catalog = nova_server::catalog::Catalog::builtin().clone();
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
    catalog.insert_craft_for_test(placed_craft(
        "stack-overlap",
        &[
            ("probeCore", None, None, [0.0, 0.0]),
            ("boosterTank", Some(0), None, [0.0, -1.7]),
            ("decoupler", Some(1), Some(0), [0.0, -3.25]),
            ("boosterTank", Some(2), None, [0.0, -4.8]),
            ("boosterEngine", Some(3), Some(1), [0.0, -6.9]),
        ],
    ));
    catalog.insert_craft_for_test(placed_craft(
        "srb-stack",
        &[
            ("probeCore", None, None, [0.0, 0.0]),
            ("boosterTank", Some(0), None, [0.0, -1.7]),
            ("decoupler", Some(1), Some(1), [0.0, -3.25]),
            ("solidBooster", Some(2), Some(0), [0.0, -4.0]),
        ],
    ));
    catalog.insert_craft_for_test(placed_craft(
        "tee",
        &[
            ("boosterTank", None, None, [0.0, 0.0]),
            ("probeCore", Some(0), None, [0.0, 1.7]),
            ("fixtureNoseCone", Some(1), None, [0.0, 2.1]),
            ("monoTank", Some(0), None, [0.95, 0.5]),
        ],
    ));
    catalog
}

impl Rig {
    /// One tick, and everything it sent.
    fn tick_out(&mut self) -> Output {
        let before = self.core.tick();
        let out = self.feed(Input::Tick);
        assert_eq!(self.core.tick(), before + 1, "the clock runs");
        out
    }

    fn command_out(&mut self, op: cp::command::Op) -> (cp::CommandResult, Output) {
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
        (r, out)
    }

    /// The stack in orbit, held by the server's physics and turning at
    /// `rate` (rad/s, world axes).
    fn stack_in_orbit(name: &str, rate: [f64; 3]) -> (Rig, u32) {
        Rig::craft_in_orbit(name, "stack", rate)
    }

    /// One of [`stack_catalog`]'s crafts in orbit, held by the server's
    /// physics and turning at `rate` (rad/s, world axes).
    fn craft_in_orbit(name: &str, craft: &str, rate: [f64; 3]) -> (Rig, u32) {
        let mut rig = Rig::open(data_dir(name), stack_catalog());
        let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() };
        let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: craft.into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: true }));
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        rig.tick();
        let turning = nova_server::world::Kinematics { angular_velocity: rate, ..rig.kinematics(v) };
        rig.core.set_motion_for_test(v, turning);
        rig.tick();
        assert!(rig.core.physics().holds(v));
        (rig, v)
    }
}

fn separates(out: &Output) -> Vec<cp::Separate> {
    out.control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Separate(s)) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

fn destroys(out: &Output) -> Vec<cp::DestroyParts> {
    out.control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::DestroyParts(d)) => Some(d.clone()),
            _ => None,
        })
        .collect()
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    a.map(|x| x * k)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Design §5.5: staging divides the rigid body. Each piece moves as it did
/// as part of the whole (the whole's velocity at the piece's own centre of
/// mass, the whole's rate), and the decoupler's impulse pushes the two
/// apart along the line between their centres of mass: the sum of their
/// momenta, linear and angular about the common centre of mass, is the
/// whole's.
#[test]
fn staging_splits_bodies_and_conserves_momentum() {
    let rate = [0.3, -0.2, 0.1];
    let (mut rig, v) = Rig::stack_in_orbit("split-momentum", rate);
    let physics = rig.core.physics();
    let (mass, p0) = (physics.mass(v).unwrap(), physics.linear_momentum(v).unwrap());
    let (com, _) = physics.centre_of_mass_motion(v).unwrap();
    let l0 = physics.angular_momentum(v).unwrap();
    let w0 = rig.kinematics(v).angular_velocity;
    let velocity = scale(p0, 1.0 / mass);

    let (r, out) = rig.command_out(cp::command::Op::Stage(cp::Stage {}));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let d = separates(&out).pop().expect("a Separate");
    assert_eq!(d.reason, cp::SeparationReason::Staged as i32);
    let new = d.result[1].vessel;
    let impulse = d.impulse;
    assert!(impulse > 0.0, "the decoupler's");
    let physics = rig.core.physics();
    assert!(physics.holds(v) && physics.holds(new), "both pieces are bodies at once");
    let pieces = [v, new];
    let m: Vec<f64> = pieces.iter().map(|id| physics.mass(*id).unwrap()).collect();
    let (c, u): (Vec<[f64; 3]>, Vec<[f64; 3]>) = pieces.iter().map(|id| physics.centre_of_mass_motion(*id).unwrap()).unzip();
    assert!(((m[0] + m[1]) - mass).abs() < 1e-9 * mass, "mass is the whole's");

    // Momentum: linear, and angular about the whole's centre of mass.
    let p1 = add(scale(u[0], m[0]), scale(u[1], m[1]));
    let linear = norm(sub(p1, p0)) / norm(p0);
    let mut l1 = [0.0; 3];
    for (i, id) in pieces.iter().enumerate() {
        let own = physics.angular_momentum(*id).unwrap();
        l1 = add(l1, add(own, scale(cross(sub(c[i], com), sub(u[i], velocity)), m[i])));
    }
    let angular = norm(sub(l1, l0)) / norm(l0);
    // The pieces' orbital terms are differences of velocities near orbital
    // speed: rounding is of the order of mass times orbital speed times
    // their distance apart, not of the spin's small momentum.
    let rounding = mass * norm(velocity) * norm(sub(c[1], c[0]));
    println!(
        "split: momentum off by {linear:.2e} (linear, of {:.3e} kg m/s) and {angular:.2e} (angular, of {:.3e} kg m2/s; {:.2e} of m v d)",
        norm(p0),
        norm(l0),
        norm(sub(l1, l0)) / rounding
    );
    assert!(linear < 1e-9, "linear momentum off by {linear:e}");
    assert!(norm(sub(l1, l0)) < 1e-12 * rounding, "angular momentum off by {angular:e} of its {:e}", norm(l0));

    // Each piece: the whole's motion at its centre of mass, plus its share
    // of the push; the whole's rate.
    let apart = sub(c[1], c[0]);
    let along = scale(apart, 1.0 / norm(apart));
    for (i, id) in pieces.iter().enumerate() {
        let sign = if i == 0 { -1.0 } else { 1.0 };
        let rigid = add(velocity, cross(w0, sub(c[i], com)));
        let expected = add(rigid, scale(along, sign * impulse / m[i]));
        assert!(norm(sub(u[i], expected)) < 1e-9 * norm(velocity), "piece {id}: {:?} against {:?}", u[i], expected);
        assert!(norm(sub(rig.kinematics(*id).angular_velocity, w0)) < 1e-12, "piece {id} turns at the whole's rate");
    }
}

/// Design §5.4, §5.5: the step after a split is cut for both pieces (new
/// bodies: a viewer does not interpolate across it); the steps after that
/// are not.
#[test]
fn split_marks_cut() {
    let (mut rig, v) = Rig::stack_in_orbit("split-cut", [0.0; 3]);
    rig.tick();
    assert!(!rig.core.physics().cut(v), "coasting is not cut");
    let (_, out) = rig.command_out(cp::command::Op::Stage(cp::Stage {}));
    let new = separates(&out).pop().expect("a Separate").result[1].vessel;
    rig.tick();
    assert!(rig.core.physics().cut(v) && rig.core.physics().cut(new), "the step after the split is cut for both");
    rig.tick();
    assert!(!rig.core.physics().cut(v) && !rig.core.physics().cut(new), "and then neither");
}

/// VES-1: a joint whose load passes its strength breaks, and the server
/// divides the vessel there: the piece holding the root keeps the id, the
/// other is a new vessel with an id the server mints, and the client is
/// told with `Separate`, its reason a break. The stack spinning end over
/// end in orbit pulls its lower half outward through the joint under the
/// decoupler (centripetal tension), which `DevOverloadJoint` makes weak.
#[test]
fn overload_breaks_into_two_vessels() {
    // About the root's X: across the stack.
    let (mut rig, v) = Rig::stack_in_orbit("overload", [0.0; 3]);
    let k = rig.kinematics(v);
    let q = nova_physics::Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]);
    let across = q * nova_physics::V3::X;
    rig.core.set_motion_for_test(v, nova_server::world::Kinematics { angular_velocity: [across.x, across.y, across.z], ..k });
    rig.tick();
    let parts = rig.core.world().vessels[&v].part_ids();
    let next = rig.core.world().next_vessel_id;
    // Strong as designed, it holds.
    for _ in 0..10 {
        assert!(separates(&rig.tick_out()).is_empty());
    }
    rig.command(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: parts[3], factor: 1e-9 }));
    let mut broke = None;
    for _ in 0..5 {
        if let Some(d) = separates(&rig.tick_out()).pop() {
            broke = Some(d);
            break;
        }
    }
    let d = broke.expect("the weakened joint broke");
    assert_eq!(d.reason, cp::SeparationReason::Broke as i32);
    assert_eq!((d.vessel, d.part, d.impulse), (v, parts[3], 0.0));
    assert_eq!(d.result.iter().map(|i| i.vessel).collect::<Vec<_>>(), vec![v, next]);
    assert_eq!(d.result[1].parts, parts[3..].to_vec());
    let w = rig.core.world();
    assert_eq!(w.vessels.len(), 2);
    assert_eq!(w.vessels[&v].part_ids(), parts[..3].to_vec());
    assert!(rig.core.physics().holds(v) && rig.core.physics().holds(next));
}

/// DevOverloadJoint is a development command: refused without them, and
/// for a vessel the physics does not hold.
#[test]
fn dev_overload_joint_is_refused_where_it_cannot_act() {
    let (mut rig, v) = Rig::stack_in_orbit("overload-refused", [0.0; 3]);
    let parts = rig.core.world().vessels[&v].part_ids();
    let (r, _) = rig.command_out(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: 999, part: parts[3], factor: 0.5 }));
    assert_eq!(r.status, cp::Status::InvalidArgument as i32);
    let (r, _) = rig.command_out(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: parts[0], factor: 0.5 }));
    assert_eq!(r.status, cp::Status::InvalidArgument as i32, "the root has no joint");
    let (r, _) = rig.command_out(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part: parts[3], factor: f64::NAN }));
    assert_eq!(r.status, cp::Status::InvalidArgument as i32);

    let config = Config {
        data_dir: data_dir("overload-off"),
        dev: false,
        dev_commands: false,
        token: String::new(),
        build: "b".into(),
        instance: "i".into(),
        topics_url: String::new(),
        log_path: String::new(),
        journal: false,
        nova_terrain: false,
        rules: Default::default(),
    };
    let mut off = Rig { core: Core::with_catalog(config, stack_catalog()), now: 0.0, next_command: 1, answer_terrain: true, ground_m: 0.0, ground: None, wanted: Vec::new(), scenery_wanted: Vec::new() };
    off.feed(Input::ControlOpened(KSP));
    off.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
    let (r, _) = off.command_out(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: 1, part: 2, factor: 0.5 }));
    assert_eq!(r.status, cp::Status::Refused as i32);
}

/// VES-1, CREW-5: a crewed pod dropped onto its pad faster than its crash
/// tolerance is destroyed, and its kerbals with it; the server tells the
/// client with `DestroyParts`. It was the vessel: the vessel ends.
#[test]
fn crash_destroys_parts_and_kills_crew() {
    use nova_server::catalog::{CraftDef, CraftPart};
    let mut catalog = nova_server::catalog::Catalog::builtin().clone();
    let pod = catalog.part("crewPod").unwrap().clone();
    catalog.insert_craft_for_test(CraftDef {
        name: "lone-pod".into(),
        title: "Lone Pod".into(),
        root_height: 1.0,
        parts: vec![CraftPart {
            part: "crewPod".into(),
            parent: None,
            stage: None,
            feeds: vec![],
            placement: Default::default(),
            tanks: None,
            antenna_relay: false, legs_extended: false,
            shape: Default::default(),
            seat_titles: nova_server::craft::default_seat_titles(&pod),
            source: (0, 0),
        }],
    });
    let mut rig = Rig::open(data_dir("crash"), catalog);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "lone-pod".into(), ..Default::default() }));
    let crew: Vec<String> = rig.core.world().vessels[&v].parts[0].crew.iter().flatten().cloned().collect();
    assert!(!crew.is_empty(), "a kerbal in the pod");
    for _ in 0..60 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v));
    let tolerance = pod.structure.crash_tolerance_m_s;
    // Three metres up, falling at three times its tolerance.
    let k = rig.kinematics(v);
    let up = scale(k.position, 1.0 / norm(k.position));
    let dropped = nova_server::world::Kinematics {
        position: add(k.position, scale(up, 3.0)),
        velocity: add(k.velocity, scale(up, -3.0 * tolerance)),
        situation: nova_server::world::Situation::Flying,
        ..k
    };
    rig.core.set_motion_for_test(v, dropped);
    let mut destroyed = None;
    for _ in 0..50 {
        if let Some(d) = destroys(&rig.tick_out()).pop() {
            destroyed = Some(d);
            break;
        }
    }
    let d = destroyed.expect("the pod was destroyed");
    let part = d.parts[0];
    assert_eq!((d.vessel, d.parts.len()), (v, 1));
    assert!(d.result.is_empty(), "nothing is left of it");
    let w = rig.core.world();
    assert!(!w.vessels.contains_key(&v) && w.find_part(part).is_none());
    for name in &crew {
        assert_eq!(w.roster.iter().find(|k| &k.name == name).unwrap().fate, nova_server::world::Fate::Dead, "{name} died with the pod");
    }
    assert!(!rig.core.physics().holds(v));
}

/// AERO-17: a parachute out in air too fast for its canopy breaks off,
/// taking what hangs from it; the probe keeps the vessel's id, and the
/// client is told with `Separate`, its reason a break. Slow enough, it
/// holds.
#[test]
fn an_overloaded_chute_breaks_off() {
    let fall = |name: &str, speed: f64| {
        let mut rig = Rig::new(name);
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "chute-stack".into(), ..Default::default() }));
        rig.tick();
        let parts = rig.core.world().vessels[&v].part_ids();
        let k = rig.kinematics(v);
        let up = scale(k.position, 1.0 / norm(k.position));
        let radius = kerbin(&rig.core).radius;
        // 500 m up, below the chute's altitude, falling through the air,
        // which turns with the body (the pad's velocity is the air's).
        let at = scale(up, radius + 500.0);
        let air = scale(k.velocity, (radius + 500.0) / norm(k.position));
        rig.core.set_motion_for_test(v, nova_server::world::Kinematics { position: at, velocity: add(air, scale(up, -speed)), situation: nova_server::world::Situation::Flying, ..k });
        rig.command(cp::command::Op::Stage(cp::Stage {}));
        let mut seen = Vec::new();
        for _ in 0..25 {
            seen.extend(separates(&rig.tick_out()));
        }
        (rig, v, parts, seen)
    };
    let limit = nova_server::catalog::Catalog::builtin().part("fixtureChute").unwrap().parachute.as_ref().unwrap().max_deploy_q_pa.unwrap();
    // ½ρv² either side of the limit at 500 m (ρ about 1.17 kg/m³).
    let (fast, slow) = ((4.0 * limit / 1.17_f64).sqrt(), (0.25 * limit / 1.17_f64).sqrt());

    let (rig, v, parts, seen) = fall("chute-fast", fast);
    let d = seen.first().expect("the chute broke off");
    assert_eq!(seen.len(), 1, "once: {:?}", seen.iter().map(|d| d.part).collect::<Vec<_>>());
    assert_eq!(d.reason, cp::SeparationReason::Broke as i32);
    assert_eq!((d.vessel, d.part), (v, parts[1]));
    assert_eq!(d.result[1].parts, parts[1..].to_vec(), "the chute and the nose cone on it");
    assert_eq!(rig.core.world().vessels[&v].part_ids(), vec![parts[0]]);

    let (rig, v, parts, seen) = fall("chute-slow", slow);
    assert!(seen.is_empty(), "broke at {} m/s: {:?}", slow, seen.iter().map(|d| d.part).collect::<Vec<_>>());
    assert_eq!(rig.core.world().vessels[&v].part_ids(), parts);
    assert!(rig.core.world().vessels[&v].part(parts[1]).unwrap().chute.is_some_and(|c| c != nova_server::world::ChuteState::Stowed && c != nova_server::world::ChuteState::Armed), "it opened");
}

/// Design §5.5: a split's pieces whose hulls overlap, as stock's colliders
/// do at their nodes, are kept from colliding only while that overlap
/// lasts: on the pad, the joint above the decoupler broken, the upper
/// piece stands on the lower one and does not sink into it.
#[test]
fn pieces_resting_on_each_other_after_a_break_stay_put() {
    let mut rig = Rig::open(data_dir("rest-after-break"), stack_catalog());
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "stack-overlap".into(), ..Default::default() }));
    for _ in 0..100 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v));
    let parts = rig.core.world().vessels[&v].part_ids();
    rig.core.break_joint_for_test(parts[2]);
    let lower = rig.core.world().find_part(parts[2]).unwrap();
    assert_ne!(lower, v);
    assert!(rig.core.physics().kept_apart_pairs() > 0, "the overlapping hulls are kept apart");
    let height = |rig: &Rig, id: u32| norm(rig.kinematics(id).position);
    let (h0, l0) = (height(&rig, v), height(&rig, lower));
    let (mut lo, mut hi) = (h0, h0);
    for _ in 0..250 {
        rig.tick();
        let h = height(&rig, v);
        lo = lo.min(h);
        hi = hi.max(h);
    }
    println!("the upper piece over 5 s: {:.4} m to {:.4} m from where it was; the lower moved {:.4} m", lo - h0, hi - h0, height(&rig, lower) - l0);
    // It does not sink; once the pair is let go, the solver pushes the
    // overlap out, lifting it by at most the 5 cm the hulls overlapped.
    assert!(h0 - lo < 0.02, "the upper piece sank {:.3} m", h0 - lo);
    assert!(hi - h0 < 0.05 + 0.01, "the upper piece rose {:.3} m", hi - h0);
    assert_eq!(rig.core.physics().kept_apart_pairs(), 0);
}

/// Design §5.5: a split's overlapping hulls are kept apart for 2 s at
/// most.
#[test]
fn keep_apart_pairs_are_empty_two_seconds_after_a_split() {
    let (mut rig, _) = Rig::craft_in_orbit("apart-2s", "stack-overlap", [0.0; 3]);
    let (_, out) = rig.command_out(cp::command::Op::Stage(cp::Stage {}));
    assert_eq!(separates(&out).len(), 1);
    assert!(rig.core.physics().kept_apart_pairs() > 0, "the decoupler's hull overlaps the upper tank's");
    for _ in 0..100 {
        rig.tick();
    }
    assert_eq!(rig.core.physics().kept_apart_pairs(), 0);
}

/// Design §5.5, architecture §8: a quicksave made while a split's pieces
/// are still kept apart (their hulls overlapped in the whole), then
/// quickloaded, keeps them apart as the unsaved game does: the pieces'
/// motion after the load is the unsaved run's, bit for bit, where pieces
/// rebuilt without their pairs would collide at once and push apart.
#[test]
fn a_quickload_soon_after_a_split_keeps_its_pieces_apart() {
    let staged = |name: &str| {
        let (mut rig, v) = Rig::craft_in_orbit(name, "stack-overlap", [0.0; 3]);
        let (_, out) = rig.command_out(cp::command::Op::Stage(cp::Stage {}));
        let new = separates(&out).pop().expect("a Separate").result[1].vessel;
        for _ in 0..2 {
            rig.tick();
        }
        assert!(rig.core.physics().kept_apart_pairs() > 0, "still kept apart");
        (rig, [v, new])
    };
    let both = |rig: &mut Rig, pieces: [u32; 2]| -> Vec<Vec<u64>> {
        (0..100)
            .map(|_| {
                rig.tick();
                pieces.iter().flat_map(|&id| {
                    let k = rig.kinematics(id);
                    k.position.into_iter().chain(k.velocity).chain(k.rotation).chain(k.angular_velocity).map(f64::to_bits).collect::<Vec<u64>>()
                })
                .collect()
            })
            .collect()
    };
    let (mut never, pieces) = staged("apart-load-never");
    let unsaved = both(&mut never, pieces);
    let (mut rig, pieces) = staged("apart-load");
    let pairs = rig.core.physics().kept_apart_pairs();
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    rig.tick();
    assert_eq!(rig.core.physics().kept_apart_pairs(), pairs, "the pairs kept apart are kept apart again");
    // The tick just taken is the unsaved run's first.
    let loaded: Vec<Vec<u64>> = std::iter::once({
        pieces.iter().flat_map(|&id| {
            let k = rig.kinematics(id);
            k.position.into_iter().chain(k.velocity).chain(k.rotation).chain(k.angular_velocity).map(f64::to_bits).collect::<Vec<u64>>()
        })
        .collect()
    })
    .chain(both(&mut rig, pieces).into_iter().take(99))
    .collect();
    assert_eq!(loaded.iter().zip(&unsaved).position(|(a, b)| a != b), None, "the loaded run is the run that was never saved");
}

/// Design §5.5: a lower stage still pushing after it is dropped (a solid
/// motor burns on: ENG-9) runs into the upper stage, which it pushes: it
/// does not pass through it.
#[test]
fn staging_under_thrust_the_lower_stage_does_not_pass_through_the_upper() {
    let (mut rig, v) = Rig::craft_in_orbit("thrust-split", "srb-stack", [0.0; 3]);
    let mut geometry = geometry();
    geometry.parts.push(cp::PartGeometry {
        name: "solidBooster".into(),
        thrusts: vec![cp::Nozzle { position: Some(cp::Vec3d { x: 0.0, y: 0.0, z: -0.7 }), direction: Some(cp::Vec3d { x: 0.0, y: 0.0, z: -1.0 }) }],
        ..Default::default()
    });
    rig.command(cp::command::Op::ReportPartGeometry(geometry));
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    for _ in 0..10 {
        rig.tick();
    }
    let (_, out) = rig.command_out(cp::command::Op::Stage(cp::Stage {}));
    let lower = separates(&out).pop().expect("a Separate").result[1].vessel;
    let k = rig.kinematics(v);
    let up = nova_physics::Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]) * nova_physics::V3::Z;
    let up = [up.x, up.y, up.z];
    // The roots' distance along the lower stage's axis as it is now: the
    // upper stage's probe core from the lower stage's decoupler (not the
    // centres of mass: the motor's burns away; and the two may slide and
    // turn against each other).
    let apart = |rig: &Rig| {
        let k = rig.kinematics(lower);
        let axis = nova_physics::Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]) * nova_physics::V3::Z;
        dot(sub(rig.kinematics(v).position, k.position), [axis.x, axis.y, axis.z])
    };
    let along = |rig: &Rig, id: u32| dot(rig.core.physics().centre_of_mass_motion(id).unwrap().1, up);
    let (d0, u0) = (apart(&rig), along(&rig, v));
    let (mut least, mut last) = (d0, d0);
    for i in 0..150 {
        rig.tick();
        least = least.min(apart(&rig));
        if i == 99 {
            last = least;
        }
    }
    println!("thrust split: the stages' roots {d0:.3} m apart along the stack at the split, at least {least:.3} m over 3 s; the upper stage gained {:.1} m/s", along(&rig, v) - u0);
    assert!(along(&rig, v) - u0 > 1.0, "the motor pushed the upper stage");
    // Kept apart, the overlapping pair is let go once it moves 5 mm deeper;
    // the solver's contact then holds the motor's 227 kN with a few mm
    // more. Passing through would be the decoupler's 0.2 m and more, and
    // growing: it stays put over the last second.
    assert!(least > d0 - 0.02, "the lower stage went {:.3} m into the upper", d0 - least);
    assert!(least > last - 0.005, "it went on into it: {:.3} m more in the last second", last - least);
}

/// VES-1, CREW-5 on a break-up: the `tee` dropped on its pad, its root (the
/// tank it lands on) destroyed. Every piece that hung from it is a new
/// vessel in the server's physics, the vessel ends, the UI is told (the
/// new vessels listed, the old one absent as destroyed), and the player
/// flies the piece that can be controlled.
#[test]
fn a_crash_of_the_root_leaves_new_vessels_and_flies_the_controllable_piece() {
    let mut rig = Rig::open(data_dir("crash-root"), stack_catalog());
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "tee".into(), ..Default::default() }));
    let parts = rig.core.world().vessels[&v].part_ids();
    for _ in 0..60 {
        rig.tick();
    }
    let subscribe = |rig: &mut Rig, sub: u32, kind: tp::TopicKind, id: u32| {
        rig.feed(Input::Topic(UI, tp::ClientMessage { kind: Some(tp::client_message::Kind::Subscribe(tp::Subscribe { sub, topic: Some(tp::TopicRef { kind: kind as i32, id }) })) }));
    };
    subscribe(&mut rig, 1, tp::TopicKind::Vessels, 0);
    subscribe(&mut rig, 2, tp::TopicKind::VesselStructure, v);
    let tolerance = rig.core.catalog().part("boosterTank").unwrap().structure.crash_tolerance_m_s;
    let k = rig.kinematics(v);
    let up = scale(k.position, 1.0 / norm(k.position));
    rig.core.set_motion_for_test(
        v,
        nova_server::world::Kinematics { position: add(k.position, scale(up, 2.0)), velocity: add(k.velocity, scale(up, -3.0 * tolerance)), situation: nova_server::world::Situation::Flying, ..k },
    );
    let tank_kg = {
        let w = rig.core.world();
        w.vessels[&v].parts[0].mass(w.ut, w.kerbal_mass_kg).at(w.ut, f64::INFINITY)
    };
    let mut crash = None;
    let mut mass_kg = 0.0;
    for _ in 0..50 {
        mass_kg = rig.core.world().vessel_mass(v);
        let out = rig.tick_out();
        if let Some(d) = destroys(&out).pop() {
            crash = Some((d, out));
            break;
        }
    }
    let (d, out) = crash.expect("the tank was destroyed");
    assert_eq!((d.vessel, d.parts.clone()), (v, vec![parts[0]]), "the root, which struck the pad");
    let pieces: Vec<Vec<u32>> = d.result.iter().map(|i| i.parts.clone()).collect();
    assert_eq!(pieces, vec![vec![parts[1], parts[2]], vec![parts[3]]], "each part on it, with all below it");
    let w = rig.core.world();
    assert!(!w.vessels.contains_key(&v), "the vessel ended with its root");
    let new: Vec<u32> = d.result.iter().map(|i| i.vessel).collect();
    for id in &new {
        assert!(*id > v && w.vessels.contains_key(id), "piece {id} is a new vessel");
        assert!(rig.core.physics().holds(*id), "piece {id} is in the server's physics");
    }
    // VES-3: the tank took no more than it is worth out of their fall.
    let worth_j = 0.5 * tank_kg * tolerance * tolerance;
    let least = ((3.0 * tolerance).powi(2) - 2.0 * worth_j / mass_kg).sqrt();
    for id in &new {
        // (Over the pad, which moves as the vessel standing on it did.)
        let down = -dot(add(rig.kinematics(*id).velocity, scale(k.velocity, -1.0)), up);
        assert!(down > least - 0.05, "piece {id} falls at {down} m/s, not {least}");
    }
    assert!(w.vessels[&new[0]].controllable(&w.roster) && !w.vessels[&new[1]].controllable(&w.roster));
    assert_eq!(w.active_vessel, new[0], "the player flies the piece with the probe core");
    let active: Vec<u32> = out
        .control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::SetActiveVessel(a)) => Some(a.vessel),
            _ => None,
        })
        .collect();
    assert_eq!(active, vec![new[0]]);
    // The UI: the pieces listed, the vessel gone, its structure absent as destroyed.
    let (mut listed, mut removed, mut absent) = (Vec::new(), Vec::new(), None);
    for (_, m) in &out.topics {
        for e in &m.events {
            match &e.kind {
                Some(tp::server_event::Kind::Data(d)) => {
                    if let Some(tp::topic_data::Payload::Vessels(list)) = &d.payload {
                        listed.extend(list.vessels.iter().map(|x| x.id));
                        removed.extend(list.removed.iter().copied());
                    }
                }
                Some(tp::server_event::Kind::Absent(a)) if a.sub == 2 => absent = Some((a.reason, a.successor)),
                _ => {}
            }
        }
    }
    assert!(new.iter().all(|id| listed.contains(id)), "listed {listed:?}");
    assert!(removed.contains(&v), "removed {removed:?}");
    assert_eq!(absent, Some((tp::AbsentReason::Destroyed as i32, 0)));
}

/// Each part's place and crash tolerance, body-fixed.
fn parts_over_ground(rig: &Rig) -> BTreeMap<u32, (nova_physics::V3, f64)> {
    let body = kerbin(&rig.core);
    let w = rig.core.world();
    w.vessels
        .values()
        .flat_map(|v| v.parts.iter().map(move |p| (v, p)))
        .map(|(v, p)| {
            let at = nova_server::world::separated_kinematics(v, p.id).unwrap().position;
            (p.id, (body_fixed(&body, at, w.ut), p.def().unwrap().structure.crash_tolerance_m_s))
        })
        .collect()
}

/// VES-4: whatever the craft, its speed and how it comes down, nothing is
/// left standing by the flight's end that was moving over the ground in
/// that tick faster than its crash tolerance.
#[test]
fn no_wreckage_is_stopped_dead_by_the_end_of_a_flight() {
    let (mut ended, mut left, mut failed) = (0, 0, Vec::new());
    for craft in ["solid-boosters", "drop-tanks", "two-stage", "tee"] {
        for speed in [30.0, 100.0, 600.0, 2500.0] {
            for dive in [0.2f64, 1.5] {
                for turn in 0..2 {
                    let mut rig = Rig::open(data_dir(&format!("dead-{craft}-{speed}-{dive}-{turn}")), stack_catalog());
                    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), ..Default::default() }));
                    set_over_ground(&mut rig, v, 1.0, 40.0, [speed * dive.cos(), 0.0, -speed * dive.sin()]);
                    let k = rig.kinematics(v);
                    let q = nova_physics::Q::from_scaled_axis(nova_physics::V3::new(0.3, 0.9, -0.4).normalize() * (1.1 * f64::from(turn))) * nova_physics::Q::from_array(k.rotation);
                    rig.core.set_motion_for_test(v, nova_server::world::Kinematics { rotation: q.to_array(), angular_velocity: [0.2, 0.1, 0.3], ..k });
                    for _ in 0..600 {
                        let (before, ut) = (parts_over_ground(&rig), rig.core.ut());
                        rig.tick();
                        if rig.core.world().scene == nova_server::world::Scene::Flight {
                            continue;
                        }
                        ended += 1;
                        let (after, dt) = (parts_over_ground(&rig), rig.core.ut() - ut);
                        for x in rig.core.world().vessels.values().filter(|x| x.landed()) {
                            for part in x.part_ids() {
                                left += 1;
                                let (at, tolerance) = after[&part];
                                let moved = (at - before[&part].0).length() / dt;
                                if moved > tolerance {
                                    failed.push((craft, speed, dive, turn, part, moved));
                                }
                            }
                        }
                        break;
                    }
                }
            }
        }
    }
    assert!(ended > 32, "{ended} flights ended");
    assert!(failed.is_empty(), "{} of {left} parts left standing were moving (craft, m/s, dive, turn, part, m/s then): {failed:?}", failed.len());
}

/// VES-4: as a crash ends the flight, wreckage on the ground that moves
/// faster than its crash tolerance is destroyed, its kerbals with it, and
/// KSP is told before it is sent to the tracking station; what slides
/// slower or stands stays, and so does everything when the player leaves.
#[test]
fn a_crash_that_ends_the_flight_destroys_the_wreckage_that_still_slides() {
    use nova_server::world::{Fate, Kinematics, Scene, Situation};
    const BOB: &str = "Bob Kerman";
    let mut catalog = nova_server::catalog::Catalog::builtin().clone();
    catalog.insert_craft_for_test(placed_craft("lone-pod", &[("crewPod", None, None, [0.0, 0.0])]));
    let tolerance = catalog.part("crewPod").unwrap().structure.crash_tolerance_m_s;
    let ground = catalog.site("LaunchPad").unwrap().altitude;
    for (immortal_crew, crash, slide) in [
        (false, true, 0.0),
        (false, true, 0.6 * tolerance),
        (false, true, 3.0 * tolerance),
        (true, true, 3.0 * tolerance),
        (false, false, 3.0 * tolerance),
    ] {
        let dies = crash && slide > tolerance;
        let case = format!("slides-{immortal_crew}-{crash}-{slide:.0}");
        let mut rig = Rig::open_by(data_dir(&case), catalog.clone(), nova_server::rules::Rules { immortal_crew });
        rig.ground_m = ground;
        // Two pods side by side: one nobody can fly, and the one flown.
        let pod = |rig: &mut Rig, seat: u32, kerbal: &str, lon: f64| {
            let crew = vec![cp::LaunchSeatPick { slot: 0, part: 1, seat, kerbal: kerbal.into() }];
            let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "lone-pod".into(), crew, ..Default::default() }));
            set_over_ground(rig, v, lon, ground + 1.2, [0.0; 3]);
            for _ in 0..200 {
                rig.tick();
            }
            v
        };
        let wreck = pod(&mut rig, 1, BOB, 1.0);
        let flown = pod(&mut rig, 0, "Jebediah Kerman", 1.0002);
        let part = rig.core.world().vessels[&wreck].root();
        let (at, k) = (rig.kinematics(wreck), rig.kinematics(flown));
        assert!(rig.core.physics().holds(wreck) && at.situation == Situation::Landed, "{case}: {at:?}");
        let up = scale(at.position, 1.0 / norm(at.position));
        rig.core.set_motion_for_test(wreck, Kinematics { velocity: add(at.velocity, scale([0.0, 0.0, 1.0], slide)), ..at });
        if crash {
            rig.core.set_motion_for_test(flown, Kinematics { position: add(k.position, scale(up, 2.0)), velocity: add(k.velocity, scale(up, -3.0 * tolerance)), situation: Situation::Flying, ..k });
        }
        let (mut told, mut last) = (Vec::new(), at);
        for t in 0..30 {
            last = rig.kinematics(wreck);
            let out = if !crash && t == 5 {
                rig.command_out(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::SpaceCenter as i32 })).1
            } else {
                rig.tick_out()
            };
            told.extend(out.control.into_iter().filter_map(|(_, m)| m.kind));
            if rig.core.world().scene != Scene::Flight {
                break;
            }
        }
        let w = rig.core.world();
        assert_eq!(w.scene, if crash { Scene::TrackingStation } else { Scene::SpaceCenter }, "{case}: the flight is over");
        assert_eq!(last.situation, Situation::Landed, "{case}: it slid on the ground");
        assert_eq!(w.vessels.get(&wreck).map(|v| v.on_rails()), (!dies).then_some(true), "{case}");
        let fate = w.roster.iter().find(|k| k.name == BOB).unwrap().fate;
        assert_eq!(fate, if dies && !immortal_crew { Fate::Dead } else { Fate::Alive }, "{case}");
        let destroyed = told.iter().position(|m| matches!(m, cp::server_to_client::Kind::DestroyParts(d) if d.vessel == wreck && d.parts == [part] && d.result.is_empty()));
        assert_eq!(destroyed.is_some(), dies, "{case}: KSP is told");
        let left = told.iter().position(|m| matches!(m, cp::server_to_client::Kind::EnterScene(_))).expect("KSP leaves the flight");
        assert!(destroyed.is_none_or(|d| d < left), "{case}: told before it leaves");
    }
}

/// VES-3: a crash, its pieces' falls and what they lose in their turn are
/// the same bytes on any number of workers: all that is sent, and the world.
#[test]
fn a_crash_is_the_same_on_any_number_of_workers() {
    use prost::Message;
    let crash = |workers: usize| {
        let mut rig = Rig::open(data_dir(&format!("crash-workers-{workers}")), stack_catalog());
        rig.core.set_sim_workers(workers);
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "tee".into(), ..Default::default() }));
        for _ in 0..60 {
            rig.tick();
        }
        let k = rig.kinematics(v);
        let up = scale(k.position, 1.0 / norm(k.position));
        // Turning as it falls, so that it does not strike squarely.
        let falling = nova_server::world::Kinematics {
            position: add(k.position, scale(up, 4.0)),
            velocity: add(k.velocity, scale(up, -30.0)),
            angular_velocity: [0.3, 1.1, 0.7],
            situation: nova_server::world::Situation::Flying,
            ..k
        };
        rig.core.set_motion_for_test(v, falling);
        let (mut sent, mut lost) = (Vec::new(), 0);
        for _ in 0..100 {
            let out = rig.tick_out();
            lost += destroys(&out).iter().map(|d| d.parts.len()).sum::<usize>();
            sent.extend(out.control.iter().map(|(_, m)| m.encode_to_vec()));
            sent.extend(out.topics.iter().map(|(_, m)| m.encode_to_vec()));
        }
        assert!(lost > 1, "{lost} parts destroyed");
        (sent, nova_server::save::encode(rig.core.world()))
    };
    let one = crash(1);
    for workers in [3, 0] {
        assert!(crash(workers) == one, "1 worker against {workers}");
    }
}

// ---- The ground (architecture §5.10, D33; design §5.8) ----------------------

/// Where a world point is over the body, body-fixed, at `ut`.
fn body_fixed(body: &nova_sim::Body, at: [f64; 3], ut: f64) -> nova_physics::V3 {
    let turn = nova_physics::Q::from_rotation_z(nova_server::world::meridian(body, ut));
    turn.inverse() * nova_physics::V3::from_array(at)
}

/// `craft` at `altitude_m` over the equator at longitude `lon`, moving
/// over the ground at `over_ground` (east, north, up; m/s), off its pad and
/// out of the physics: it is taken into the physics at the next tick, if
/// it may be.
fn set_over_ground(rig: &mut Rig, v: u32, lon: f64, altitude_m: f64, over_ground: [f64; 3]) {
    let body = kerbin(&rig.core);
    let ut = rig.core.ut();
    let turn = nova_physics::Q::from_rotation_z(nova_server::world::meridian(&body, ut));
    let up = turn * nova_physics::V3::new(lon.cos(), lon.sin(), 0.0);
    let east = turn * nova_physics::V3::new(-lon.sin(), lon.cos(), 0.0);
    let north = nova_physics::V3::Z;
    let at = up * (body.radius + altitude_m);
    let spin = nova_physics::V3::new(0.0, 0.0, nova_server::world::spin(&body));
    let velocity = spin.cross(at) + east * over_ground[0] + north * over_ground[1] + up * over_ground[2];
    // Standing up: the root's +Y (protocol +Z after the swap) along up.
    let rotation = nova_physics::Q::from_rotation_arc(nova_physics::V3::Z, up);
    let k = rig.kinematics(v);
    rig.core.set_motion_for_test(
        v,
        nova_server::world::Kinematics {
            position: [at.x, at.y, at.z],
            velocity: [velocity.x, velocity.y, velocity.z],
            rotation: [rotation.x, rotation.y, rotation.z, rotation.w],
            angular_velocity: [spin.x, spin.y, spin.z],
            situation: nova_server::world::Situation::Flying,
            ..k
        },
    );
}

fn wanted_in(out: &Output) -> Vec<cp::TerrainWanted> {
    out.control
        .iter()
        .filter_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::TerrainWanted(w)) => Some(w.clone()),
            _ => None,
        })
        .collect()
}

/// Architecture §5.10: a vessel coming down onto ground the server does
/// not have asks for it ahead of need: the disc asked for holds every
/// point under the vessel over twice the horizon, with the vessel's
/// bounds around each. Until it arrives the vessel is held where it is
/// (not falling, turning with the body, its motion kept); once it
/// arrives, the vessel is released and comes down.
#[test]
fn asks_for_ground_ahead_of_descent() {
    use nova_server::ground::{ASK_AHEAD, HORIZON_S};
    let mut rig = Rig::new("descent");
    rig.answer_terrain = false;
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    rig.tick();
    // 300 m up over open ground a quarter of the way round from the pad,
    // coming down at 40 m/s and moving east at 30 m/s.
    let lon = 1.0;
    set_over_ground(&mut rig, v, lon, 300.0, [30.0, 0.0, -40.0]);
    let body = kerbin(&rig.core);
    let (k0, ut0) = (rig.kinematics(v), rig.core.ut());
    let out = rig.tick_out();
    let wanted = wanted_in(&out);
    assert_eq!(wanted.len(), 1, "one request: {wanted:?}");
    let w = &wanted[0];
    assert_eq!(w.body, KERBIN);
    assert!(w.request_id != 0, "{w:?}");
    let lattice = body.surface.lattice.unwrap();
    let asked: std::collections::BTreeSet<nova_server::ground::QuadKey> = w.quads.iter().map(|k| nova_server::ground::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y }).collect();
    assert!(asked.iter().all(|k| k.level == lattice.max_level), "the finest quads");
    // Every quad under the root over the horizons asked, its bounds (the
    // dart's hulls lie within 10 m of its root) around it.
    let p0 = body_fixed(&body, k0.position, ut0);
    let over_ground = nova_physics::V3::new(0.0, 30.0, -40.0).length();
    let east = nova_physics::V3::new(-lon.sin(), lon.cos(), 0.0);
    let north = nova_physics::V3::Z;
    for i in 0..=10 {
        let t = HORIZON_S * ASK_AHEAD * i as f64 / 10.0;
        // East over the ground and down: the point under it moves east.
        let p = p0 + east * 30.0 * t;
        for k in 0..=8 {
            let a = k as f64 * std::f64::consts::TAU / 8.0;
            let at = p + (east * a.cos() + north * a.sin()) * if k == 8 { 0.0 } else { 10.0 };
            let q = nova_server::ground::quad_of(&lattice, at.normalize()).unwrap();
            assert!(asked.contains(&q), "at {t} s the vessel reaches {q:?}, which was not asked for");
        }
    }
    assert!(over_ground > 0.0);
    // Held where it is: not in the physics, not falling.
    let height = |rig: &Rig| norm(rig.kinematics(v).position) - body.radius;
    assert!(!rig.core.physics().holds(v) && rig.core.physics().waiting(v));
    let (h0, p_fixed) = (height(&rig), body_fixed(&body, rig.kinematics(v).position, rig.core.ut()));
    for _ in 0..25 {
        let out = rig.tick_out();
        assert!(wanted_in(&out).is_empty(), "asked once");
        assert!(rig.core.physics().waiting(v) && !rig.core.physics().holds(v));
        assert!((height(&rig) - h0).abs() < 1e-6, "held at its height: {} m from {h0}", height(&rig));
        let p = body_fixed(&body, rig.kinematics(v).position, rig.core.ut());
        assert!((p - p_fixed).length() < 1e-6, "turning with the body");
    }
    // Its motion is kept: the same velocity over the ground.
    let k = rig.kinematics(v);
    let spin = nova_physics::V3::new(0.0, 0.0, nova_server::world::spin(&body));
    let rel = nova_physics::V3::from_array(k.velocity) - spin.cross(nova_physics::V3::from_array(k.position));
    assert!((rel.length() - over_ground).abs() < 1e-6, "{} m/s over the ground", rel.length());
    // The ground arrives, 0 m above the radius: released, and down it comes.
    let r = rig.answer(w, 0.0);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    rig.tick();
    assert!(rig.core.physics().holds(v) && !rig.core.physics().waiting(v));
    for _ in 0..10 {
        rig.tick();
    }
    assert!(height(&rig) < h0 - 4.0, "coming down: {} m from {h0}", height(&rig));
}

/// Architecture §5.10: a vessel standing where the server knows no ground
/// is held on the ground with the body, not dropped through it, and asks
/// for it; when its patch arrives it is released into the physics and
/// stands on it.
#[test]
fn vessel_waits_for_ground() {
    let mut rig = Rig::new("waits");
    rig.answer_terrain = false;
    let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: 0.2, longitude: 1.0, altitude: 120.0 };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    let fix = rig.core.world().vessels[&v].surface.expect("on the ground");
    let out = rig.tick_out();
    let wanted = wanted_in(&out);
    assert_eq!(wanted.len(), 1);
    for _ in 0..100 {
        rig.tick();
        assert!(!rig.core.physics().holds(v), "not in the physics without ground");
        assert_eq!(rig.core.world().vessels[&v].surface, Some(fix), "held where it stands");
    }
    // Its ground: 120 m above the radius, as the place says.
    let r = rig.answer(&wanted[0], 120.0);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    rig.tick();
    assert!(rig.core.physics().holds(v), "released onto its ground");
    let body = kerbin(&rig.core);
    let mut heights = Vec::new();
    for i in 0..250 {
        rig.tick();
        if i >= 100 {
            heights.push(norm(rig.kinematics(v).position) - body.radius);
        }
        assert!(rig.core.world().vessels[&v].landed());
    }
    let (lo, hi) = heights.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    println!("standing on its patch: the root at {lo:.4} to {hi:.4} m");
    assert!(hi - lo < 0.01 && lo > 120.0, "it stands on its ground: {lo} to {hi} m");
}

/// Every triangle of each quad again, degenerate: repeated (the same
/// triangle twice, so each of its edges is shared by three or four
/// triangles), wound the other way, with a repeated index (no area), and
/// on a vertex that coincides with one of its own (no area, two vertices
/// at one place).
fn degenerate(mut quads: cp::TerrainQuads) -> cp::TerrainQuads {
    for q in &mut quads.quads {
        let good: Vec<[u32; 3]> = q.triangles.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
        let first = good[0][0];
        let twin = q.vertices.len() as u32;
        q.vertices.push(q.vertices[first as usize]);
        for [a, b, c] in good {
            q.triangles.extend([a, b, c, a, c, b, a, a, b]);
            if a == first {
                q.triangles.extend([twin, b, c, a, twin, b]);
            }
        }
    }
    quads
}

/// Ground whose quads carry degenerate triangles among their good ones
/// (zero area, repeated, coincident vertices, edges shared by three
/// triangles), as a peer could send: taken without a panic, and a vessel
/// standing on it stands on the good triangles, every state finite,
/// exactly where it stands on the same quads without them.
#[test]
fn a_vessel_stands_on_degenerate_ground() {
    let stand = |name: &str, spoil: bool| -> Vec<f64> {
        let mut rig = Rig::new(name);
        rig.answer_terrain = false;
        let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: 0.2, longitude: 1.0, altitude: 120.0 };
        let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        let body = kerbin(&rig.core);
        let mut answered = 0;
        let mut heights = Vec::new();
        for i in 0..300 {
            rig.tick();
            for w in rig.wanted[answered..].to_vec() {
                let quads = flat_quads(&w, rig.core.bodies(), 120.0);
                let r = rig.send_quads(if spoil { degenerate(quads) } else { quads });
                assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
            }
            answered = rig.wanted.len();
            let k = rig.kinematics(v);
            assert!(k.position.iter().chain(&k.velocity).chain(&k.rotation).chain(&k.angular_velocity).all(|x| x.is_finite()), "finite at tick {i}: {k:?}");
            if i >= 150 {
                assert!(rig.core.physics().holds(v), "in the physics");
                assert!(rig.core.world().vessels[&v].landed());
                heights.push(norm(k.position) - body.radius);
            }
        }
        heights
    };
    let clean = stand("degenerate-clean", false);
    let spoilt = stand("degenerate", true);
    let range = |h: &[f64]| h.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
    let ((clo, chi), (slo, shi)) = (range(&clean), range(&spoilt));
    println!("on clean quads {clo:.4} to {chi:.4} m; with degenerate triangles {slo:.4} to {shi:.4} m");
    assert!(shi - slo < 0.01 && slo > 120.0, "it stands on its ground: {slo} to {shi} m");
    assert!((slo - clo).abs() < 0.002 && (shi - chi).abs() < 0.002, "where it stands without them");
}

/// KSP's scenery for the launch pad: a 10 m square slab, 2 m thick, its top
/// at the site's altitude. It replaces the server's stand-in pad, and is
/// not ground.
fn ksp_pad_scenery(rig: &mut Rig) {
    ksp_pad_scenery_at(rig, 0.0);
}

/// As [`ksp_pad_scenery`], its top `offset_m` above the site's altitude.
fn ksp_pad_scenery_at(rig: &mut Rig, offset_m: f64) {
    let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
    let body = kerbin(&rig.core);
    // A 10 m square slab at the site, as KSP might send its pad.
    let (lat, lon) = (site.latitude, site.longitude);
    let up = nova_physics::V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
    let east = nova_physics::V3::new(-lon.sin(), lon.cos(), 0.0);
    let north = up.cross(east);
    let mut vertices = Vec::new();
    for depth in [2.0, 0.0] {
        for e in [-5.0, 5.0] {
            for n in [-5.0, 5.0] {
                let p = up * (body.radius + site.altitude + offset_m - depth) + east * e + north * n;
                vertices.push(cp::Vec3d { x: p.x, y: p.y, z: p.z });
            }
        }
    }
    let quads: [[u32; 4]; 6] = [[4, 6, 7, 5], [0, 1, 3, 2], [2, 3, 7, 6], [0, 4, 5, 1], [1, 5, 7, 3], [0, 2, 6, 4]];
    let triangles: Vec<u32> = quads.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).collect();
    offer(rig, named(cp::Scenery { site: site.name.clone(), vertices, triangles, ..Default::default() }));
}

/// Scenery offered as KSP offers it, and sent if the server asks for it.
/// Whether it asked.
fn offer(rig: &mut Rig, s: cp::Scenery) -> bool {
    let before = rig.scenery_wanted.len();
    let r = rig.command_result(cp::command::Op::OfferScenery(cp::OfferScenery { site: s.site.clone(), name: s.name.clone() }));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let wanted = rig.scenery_wanted[before..].to_vec();
    if wanted.is_empty() {
        return false;
    }
    assert_eq!(wanted, vec![cp::SceneryWanted { site: s.site.clone(), name: s.name.clone() }]);
    let r = rig.command_result(cp::command::Op::Scenery(s));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    true
}

/// KSP sends the pad's scenery a few seconds into the first flight of a
/// session: a vessel launched before it stands on the server's stand-in
/// pad, and is then stood on the scenery by its colliders, as a launch is
/// (architecture §5.10), still before its launch. Here the scenery's top is
/// 30 cm below the stand-in's: the dart is set down on it, not dropped (a
/// fall of 30 cm takes a quarter of a second and would lift it off the
/// ground for longer than a rocking step).
#[test]
fn a_vessel_stands_on_its_pads_scenery_when_it_comes() {
    let mut rig = Rig::new("scenery-late");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..100 {
        rig.tick();
    }
    let before = norm(rig.kinematics(v).position);
    ksp_pad_scenery_at(&mut rig, -0.3);
    let mut heights = Vec::new();
    for _ in 0..200 {
        rig.tick();
        assert_eq!(rig.kinematics(v).situation, nova_server::world::Situation::Prelaunch);
        heights.push(norm(rig.kinematics(v).position));
    }
    let (lo, hi) = heights[50..].iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    println!("on the stand-in at {before:.4} m; on the scenery {lo:.4} to {hi:.4} m");
    assert!(hi - lo < 0.01, "it stands still on the scenery: {lo} to {hi}");
    assert!((before - hi - 0.3).abs() < 0.01, "on the scenery, 30 cm lower: {} m", before - hi);
}

/// A two-stage craft on the server's stand-in pad, its decoupler staged
/// (engines cold) and `ticks` ticks run since: the two vessels.
fn staged_on_the_pad(name: &str, ticks: usize) -> (Rig, [u32; 2]) {
    let mut rig = Rig::new(name);
    let upper = rig.command(cp::command::Op::Launch(cp::Launch { craft: "two-stage".into(), ..Default::default() }));
    for _ in 0..100 {
        rig.tick();
    }
    for _ in 0..3 {
        if rig.core.world().vessels.len() == 1 {
            rig.command(cp::command::Op::Stage(cp::Stage {}));
        }
    }
    let ids: Vec<u32> = rig.core.world().vessels.keys().copied().collect();
    assert_eq!(ids.len(), 2, "the decoupler made two vessels");
    let lower = *ids.iter().find(|id| **id != upper).unwrap();
    for _ in 0..ticks {
        rig.tick();
    }
    (rig, [upper, lower])
}

/// Where `b` is from `a`, and how it moves past it, world axes.
fn between(rig: &Rig, [a, b]: [u32; 2]) -> ([f64; 3], [f64; 3]) {
    let (a, b) = (rig.kinematics(a), rig.kinematics(b));
    (sub(b.position, a.position), sub(b.velocity, a.velocity))
}

fn part_count(rig: &Rig) -> usize {
    rig.core.world().vessels.values().map(|v| v.parts.len()).sum()
}

/// Architecture §5.10: the pad's scenery comes just after a staging on the
/// stand-in pad. Both pieces are still before their launch, but neither
/// stands as it was launched: they keep their places relative to each
/// other, are lifted together where the scenery stands higher, gain no
/// speed by it, and nothing breaks.
#[test]
fn scenery_that_comes_after_a_staging_keeps_the_pieces_together() {
    for ticks in [0, 1, 2, 50] {
        for offset in [-0.3, 0.0, 0.3, 1.0] {
            let name = format!("scenery-staged-{ticks}-{}", (offset * 10.0) as i32);
            // The same flight with no scenery, for what it would have done.
            let (mut plain, pair) = staged_on_the_pad(&format!("{name}-plain"), ticks);
            let (mut rig, same) = staged_on_the_pad(&name, ticks);
            assert_eq!(pair, same);
            let parts = part_count(&rig);
            let (at, moving) = between(&rig, pair);
            let height = norm(rig.kinematics(pair[1]).position);
            ksp_pad_scenery_at(&mut rig, offset);
            let (at_then, moving_then) = between(&rig, pair);
            assert!(norm(sub(at_then, at)) < 1e-6 && norm(sub(moving_then, moving)) < 1e-6, "{name}: moved past each other by {} m", norm(sub(at_then, at)));
            let lift = norm(rig.kinematics(pair[1]).position) - height;
            assert!((lift - offset.max(0.0)).abs() < 0.02, "{name}: lifted by {lift} m");
            let (mut fastest, mut fastest_plain) = (0.0f64, 0.0f64);
            for _ in 0..50 {
                for v in pair {
                    let (f, _) = over_the_ground(&mut rig, v, 1);
                    fastest = fastest.max(f);
                    let (f, _) = over_the_ground(&mut plain, v, 1);
                    fastest_plain = fastest_plain.max(f);
                }
            }
            println!("{name}: lifted {lift:.4} m; fastest {fastest:.3} m/s, {fastest_plain:.3} with no scenery");
            assert_eq!(part_count(&rig), parts, "{name}: nothing is destroyed");
            // Where the scenery is lower they fall to it, no faster than
            // the fall gives.
            let fall = (2.0 * G0 * (-offset).max(0.0)).sqrt();
            assert!(fastest < fastest_plain + fall + 0.1, "{name}: {fastest} m/s against {fastest_plain}");
        }
    }
}


/// The vessel's root put `east` and `up` metres from where it is, still
/// over the ground.
fn put_aside(rig: &mut Rig, v: u32, from: nova_server::world::Kinematics, east: f64, up: f64) {
    let p = nova_physics::V3::from_array(from.position);
    let u = p.normalize();
    let e = nova_physics::V3::Z.cross(u).normalize();
    let p = p + e * east + u * up;
    let spin = nova_physics::V3::new(0.0, 0.0, nova_server::world::spin(&kerbin(&rig.core)));
    let w = spin.cross(p);
    let v3 = |a: nova_physics::V3| Some(cp::Vec3d { x: a.x, y: a.y, z: a.z });
    let r = from.rotation;
    rig.command(cp::command::Op::DevSetMotion(cp::DevSetMotion {
        vessel: v,
        position: v3(p),
        velocity: v3(w),
        rotation: Some(cp::Quatd { x: r[0], y: r[1], z: r[2], w: r[3] }),
        angular_velocity: v3(spin),
        translation_only: false,
    }));
}

fn launch_dart(rig: &mut Rig) -> u32 {
    rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }))
}

/// VES-1: when the vessel flown ends in a crash with nothing left to fly,
/// every piece is on rails, also what came off other wreckage in the same
/// step: none is left where nothing moves it.
#[test]
fn a_flight_that_ends_in_a_crash_leaves_no_piece_behind() {
    let (mut ended, mut failed) = (0, Vec::new());
    for craft in ["solid-boosters", "drop-tanks"] {
        for speed in [100.0, 300.0, 600.0] {
            for turn in 0..4 {
                let mut rig = Rig::new(&format!("ends-{craft}-{speed}-{turn}"));
                let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: craft.into(), ..Default::default() }));
                for _ in 0..3 {
                    rig.tick();
                }
                let k = rig.kinematics(v);
                let up = scale(k.position, 1.0 / norm(k.position));
                let q = nova_physics::Q::from_scaled_axis(nova_physics::V3::new(0.3, 0.9, -0.4).normalize() * (1.1 * f64::from(turn))) * nova_physics::Q::from_array(k.rotation);
                rig.core.set_motion_for_test(
                    v,
                    nova_server::world::Kinematics {
                        position: add(k.position, scale(up, 25.0)),
                        velocity: add(k.velocity, scale(up, -speed)),
                        rotation: q.to_array(),
                        angular_velocity: [0.2, 0.1, 0.3],
                        situation: nova_server::world::Situation::Flying,
                        ..k
                    },
                );
                for _ in 0..100 {
                    rig.tick();
                }
                let w = rig.core.world();
                if w.scene != nova_server::world::Scene::Flight {
                    ended += 1;
                    let left: Vec<u32> = w.vessels.values().filter(|x| !x.on_rails()).map(|x| x.id).collect();
                    if !left.is_empty() {
                        failed.push((craft, speed, turn, left));
                    }
                }
            }
        }
    }
    assert!(ended > 12, "{ended} flights ended");
    assert!(failed.is_empty(), "neither on rails nor in the physics (craft, m/s, turn, vessels): {failed:?}");
}

/// Architecture §5.9: a vessel that stands and is struck from above by
/// another keeps its ground through the step it is struck in. It is not
/// driven down by more than a small part of the striker's speed, and at a
/// few m/s, under what its parts bear, nothing of either is destroyed.
#[test]
fn a_standing_vessel_that_is_struck_keeps_its_ground() {
    let v3 = |a: nova_physics::V3| Some(cp::Vec3d { x: a.x, y: a.y, z: a.z });
    let mut failed = Vec::new();
    for speed in [2.0, 4.0, 6.0] {
        let mut rig = Rig::new(&format!("knocked-{speed}"));
        // Two on the site, side by side.
        let struck = launch_dart(&mut rig);
        for _ in 0..50 {
            rig.tick();
        }
        let k = rig.kinematics(struck);
        put_aside(&mut rig, struck, k, 6.0, 0.0);
        for _ in 0..50 {
            rig.tick();
        }
        let striker = launch_dart(&mut rig);
        for _ in 0..50 {
            rig.tick();
        }
        // Now one falls on the other.
        let (parts, below, k) = (part_count(&rig), rig.kinematics(struck), rig.kinematics(striker));
        let at = nova_physics::V3::from_array(below.position);
        let (at, up) = (at + at.normalize() * 8.0, at.normalize());
        let spin = nova_physics::V3::new(0.0, 0.0, nova_server::world::spin(&kerbin(&rig.core)));
        let r = k.rotation;
        rig.command(cp::command::Op::DevSetMotion(cp::DevSetMotion {
            vessel: striker,
            position: v3(at),
            velocity: v3(spin.cross(at) - up * speed),
            rotation: Some(cp::Quatd { x: r[0], y: r[1], z: r[2], w: r[3] }),
            angular_velocity: v3(spin),
            translation_only: false,
        }));
        let (mut down, mut falls, mut knocked) = (0.0f64, speed, false);
        for _ in 0..200 {
            rig.tick();
            if !rig.core.world().vessels.contains_key(&struck) || !rig.core.world().vessels.contains_key(&striker) {
                break;
            }
            let rate = |rig: &Rig, v: u32| {
                let k = rig.kinematics(v);
                (nova_physics::V3::from_array(k.velocity) - spin.cross(nova_physics::V3::from_array(k.position))).dot(up)
            };
            // (Until it first strikes: what follows is a tumble.)
            let now = -rate(&rig, striker);
            down = down.max(-rate(&rig, struck));
            if now < 0.7 * falls {
                knocked = true;
                break;
            }
            falls = now;
        }
        println!("struck at {falls:.2} m/s: goes down at {down:.3} m/s, {} parts of {parts}", part_count(&rig));
        assert!(knocked, "the one struck the other");
        if down > 0.1 * falls || part_count(&rig) != parts {
            failed.push((falls, down, part_count(&rig)));
        }
    }
    assert!(failed.is_empty(), "driven into the ground, or destroyed (struck at, down at, parts left): {failed:?}");
}

/// Architecture §5.10, two vessels at one site when its scenery comes. A
/// launch still standing is stood on it, up or down; one moved by hand
/// since its launch is not set down on lower scenery, but is lifted out of
/// higher. Neither moves the other.
#[test]
fn only_a_launch_that_still_stands_is_set_down_on_lower_scenery() {
    for offset in [-0.3, 0.3] {
        let mut rig = Rig::new(&format!("scenery-two-{}", (offset * 10.0) as i32));
        let moved = launch_dart(&mut rig);
        for _ in 0..100 {
            rig.tick();
        }
        let k = rig.kinematics(moved);
        put_aside(&mut rig, moved, k, 3.5, 0.0);
        for _ in 0..50 {
            rig.tick();
        }
        let stands = launch_dart(&mut rig);
        assert_ne!(moved, stands);
        for _ in 0..100 {
            rig.tick();
        }
        let parts = part_count(&rig);
        let height = |rig: &Rig, v: u32| norm(rig.kinematics(v).position);
        let before = [moved, stands].map(|v| height(&rig, v));
        ksp_pad_scenery_at(&mut rig, offset);
        let by = [height(&rig, moved) - before[0], height(&rig, stands) - before[1]];
        println!("scenery at {offset}: the moved one by {:.4} m, the launch by {:.4} m", by[0], by[1]);
        assert!((by[1] - offset).abs() < 0.01, "the launch is stood on it: {} m", by[1]);
        assert!((by[0] - offset.max(0.0)).abs() < 0.01, "the one moved is only lifted: {} m", by[0]);
        for _ in 0..200 {
            rig.tick();
        }
        assert_eq!(part_count(&rig), parts, "nothing is destroyed");
        for (v, was) in [(moved, before[0]), (stands, before[1])] {
            assert!((height(&rig, v) - was - offset).abs() < 0.02, "vessel {v} rests on the scenery");
        }
    }
}

/// Architecture §5.10: a vessel resting on a launch that still stands. The
/// launch is not set down from under it, nor lifted into it.
#[test]
fn a_launch_with_a_vessel_on_it_moves_with_it() {
    for offset in [-0.3, 0.3] {
        let (mut rig, [under, over]) = one_on_another(&format!("scenery-upon-{}", (offset * 10.0) as i32));
        assert_eq!(rig.core.world().vessels.len(), 2);
        let k = rig.kinematics(under);
        let (at, moving) = between(&rig, [under, over]);
        ksp_pad_scenery_at(&mut rig, offset);
        let (at_then, moving_then) = between(&rig, [under, over]);
        assert!(norm(sub(at_then, at)) < 1e-6 && norm(sub(moving_then, moving)) < 1e-6, "they moved as one");
        let lift = norm(rig.kinematics(under).position) - norm(k.position);
        assert!((lift - offset.max(0.0)).abs() < 0.02, "by {lift} m");
    }
}

/// Whether `v`'s colliders touch anything, another vessel included.
fn touches(rig: &Rig, v: u32) -> bool {
    rig.core.physics().rigid(rig.core.world(), v, rig.core.ut()).expect("held").contact
}

/// Two darts in line on one orbit, the one behind closing at 0.3 m/s, at
/// the tick they meet.
fn met_in_orbit(name: &str) -> (Rig, [u32; 2]) {
    let orbit = cp::Orbit { body: KERBIN, semi_major_axis: 700_000.0, ..Default::default() };
    let (mut rig, a) = Rig::in_orbit(name, "dart", orbit);
    let near = cp::Orbit { mean_anomaly_at_epoch: 1e-4, ..orbit };
    let b = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(near)), activate: false }));
    rig.tick();
    let k = rig.kinematics(a);
    let r = k.rotation;
    let along = (nova_physics::Q::from_xyzw(r[0], r[1], r[2], r[3]) * nova_physics::V3::Y).to_array();
    let v3 = |a: [f64; 3]| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    rig.command(cp::command::Op::DevSetMotion(cp::DevSetMotion {
        vessel: b,
        position: v3(add(k.position, scale(along, 7.0))),
        velocity: v3(sub(k.velocity, scale(along, 0.3))),
        rotation: Some(cp::Quatd { x: r[0], y: r[1], z: r[2], w: r[3] }),
        angular_velocity: v3(k.angular_velocity),
        translation_only: false,
    }));
    for _ in 0..1000 {
        rig.tick();
        if touches(&rig, a) {
            assert!(touches(&rig, b));
            return (rig, [a, b]);
        }
    }
    panic!("they never met");
}

/// Architecture §5.5: vessels that touch only each other stand on nothing.
/// Two that meet in orbit stay in orbit, and warp begun at any moment after
/// takes each along the orbit it is on.
#[test]
fn vessels_that_touch_in_space_have_not_landed() {
    for after in [0, 1, 4, 20] {
        let (mut rig, pair) = met_in_orbit(&format!("touch-in-space-{after}"));
        for _ in 0..after {
            assert!(pair.iter().all(|v| !rig.core.world().vessels[v].landed()), "landed in space");
            rig.tick();
        }
        assert!(pair.iter().all(|v| !rig.core.world().vessels[v].landed()), "landed in space, {after} ticks after they met");
        let mu = kerbin(&rig.core).mu;
        let from = pair.map(|v| rig.com_velocity(v));
        let ut = rig.core.ut();
        rig.warp(100.0);
        rig.run_for(400.0);
        assert!(pair.iter().all(|v| rig.core.world().vessels[v].orbit.is_some()), "on rails in orbit");
        rig.warp(1.0);
        rig.tick();
        for (v, (velocity, com)) in pair.into_iter().zip(from) {
            let (at, _) = kepler(mu, com, velocity, rig.core.ut() - ut);
            let off = norm(sub(rig.com_velocity(v).1, at));
            assert!(off < 1.0, "vessel {v} is {off} m from its orbit");
        }
    }
}

/// A dart standing on the pad and another let down onto its top, too slowly
/// to break anything: (the lower, the upper), at the tick they meet.
fn one_on_another(name: &str) -> (Rig, [u32; 2]) {
    let mut rig = Rig::new(name);
    let over = launch_dart(&mut rig);
    for _ in 0..100 {
        rig.tick();
    }
    let k = rig.kinematics(over);
    // Out of the way while the other is launched, then just over it.
    put_aside(&mut rig, over, k, 20.0, 0.0);
    let under = launch_dart(&mut rig);
    for _ in 0..100 {
        rig.tick();
    }
    let mut up = 14.0;
    loop {
        up -= 0.02;
        assert!(up > 1.0, "it met the other's top");
        let k = rig.kinematics(under);
        put_aside(&mut rig, over, k, 0.0, up);
        rig.tick();
        if touches(&rig, over) {
            return (rig, [under, over]);
        }
    }
}

/// Architecture §5.5: a vessel that stands on one that stands on the ground
/// has landed, from the tick it touches it. When the lower lifts off with
/// the upper still on it, both have left the ground.
#[test]
fn a_vessel_on_one_that_stands_has_landed_until_both_lift_off() {
    let (mut rig, [under, over]) = one_on_another("on-another");
    let landed = |rig: &Rig| [under, over].map(|v| rig.core.world().vessels[&v].landed());
    for _ in 0..25 {
        assert_eq!(landed(&rig), [true, true]);
        rig.tick();
    }
    let height = |rig: &Rig| norm(rig.kinematics(under).position);
    let stood = height(&rig);
    assert_eq!(rig.core.world().active_vessel, under);
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    rig.frame(Some(controls(1.0, 0.0)));
    // Until its engine has it well clear of the pad, and 0.1 s more.
    for _ in 0..500 {
        rig.tick();
        if height(&rig) > stood + 0.2 {
            break;
        }
    }
    assert!(height(&rig) > stood + 0.2, "it lifts off");
    for _ in 0..5 {
        rig.tick();
        assert!([under, over].iter().all(|v| touches(&rig, *v)), "still one on the other");
    }
    for _ in 0..10 {
        assert_eq!(landed(&rig), [false, false], "off the ground, one on the other");
        rig.tick();
    }
}

/// Architecture §5.10: an engine burning too weakly to lift its craft has
/// not moved it: it is stood on the scenery as any launch is.
#[test]
fn a_launch_whose_engine_burns_but_has_not_moved_it_is_stood_on_the_scenery() {
    let mut rig = Rig::new("scenery-burning");
    let v = launch_dart(&mut rig);
    for _ in 0..100 {
        rig.tick();
    }
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    rig.frame(Some(controls(0.1, 0.0)));
    for _ in 0..25 {
        rig.tick();
    }
    assert!(rig.core.world().vessels[&v].landed() && rig.core.world().vessels[&v].parts.iter().any(|p| p.thrust_fraction > 0.0), "it burns on the pad");
    let before = norm(rig.kinematics(v).position);
    ksp_pad_scenery_at(&mut rig, -0.3);
    let by = norm(rig.kinematics(v).position) - before;
    assert!((by + 0.3).abs() < 0.01, "set down on it: {by} m");
}

/// Architecture §5.10: a joint broken on the pad leaves two pieces standing
/// in each other: neither is stood on its own.
#[test]
fn scenery_that_comes_after_a_break_on_the_pad_keeps_the_pieces_together() {
    let mut rig = Rig::new("scenery-broken");
    let v = launch_dart(&mut rig);
    for _ in 0..100 {
        rig.tick();
    }
    let part = rig.core.world().vessels[&v].parts.iter().find(|p| p.parent != 0 && p.name.to_lowercase().contains("fin")).expect("a fin").id;
    rig.command(cp::command::Op::DevOverloadJoint(cp::DevOverloadJoint { vessel: v, part, factor: 1e-6 }));
    for _ in 0..10 {
        if rig.core.world().vessels.len() == 2 {
            break;
        }
        rig.tick();
    }
    let ids: Vec<u32> = rig.core.world().vessels.keys().copied().collect();
    let pair = [ids[0], ids[1]];
    let parts = part_count(&rig);
    let (at, _) = between(&rig, pair);
    ksp_pad_scenery_at(&mut rig, 0.3);
    let (at_then, _) = between(&rig, pair);
    assert!(norm(sub(at_then, at)) < 1e-6, "they moved as one");
    for _ in 0..200 {
        rig.tick();
    }
    assert_eq!(part_count(&rig), parts, "nothing is destroyed");
}

/// The dart placed landed on the launch pad (not before its launch: as
/// one landed back on it, or on the runway, would be), let settle on the
/// server's stand-in pad, quicksaved, and loaded by a new server, which has
/// only the stand-in pad (scenery is not saved). Its height from the
/// body's centre at rest before the save, and the loaded rig after
/// `ticks` ticks on the stand-in (KSP's scenery not yet come; with none,
/// not yet in the physics).
fn landed_on_the_pad_loaded_fresh(name: &str, ticks: usize) -> (Rig, u32, f64) {
    let dir = data_dir(name);
    let mut rig = Rig::open(dir.clone(), nova_server::catalog::Catalog::builtin().clone());
    let place = cp::SurfacePlace { site: "LaunchPad".into(), body: KERBIN, latitude: 0.0, longitude: 0.0, altitude: 0.0 };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    for _ in 0..200 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v));
    assert_eq!(rig.kinematics(v).situation, nova_server::world::Situation::Landed);
    let rest = norm(rig.kinematics(v).position);
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    drop(rig);
    let mut rig = Rig::open(dir, nova_server::catalog::Catalog::builtin().clone());
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    for _ in 0..ticks {
        rig.tick();
        assert!((norm(rig.kinematics(v).position) - rest).abs() < 0.002, "loaded where it stood, on the stand-in pad");
    }
    assert_eq!(rig.kinematics(v).situation, nova_server::world::Situation::Landed);
    (rig, v, rest)
}

/// The fastest the vessel moves over the ground, and its heights, over
/// `ticks` ticks.
fn over_the_ground(rig: &mut Rig, v: u32, ticks: usize) -> (f64, Vec<f64>) {
    let body = kerbin(&rig.core);
    let spin = nova_physics::V3::new(0.0, 0.0, nova_server::world::spin(&body));
    let (mut fastest, mut heights) = (0.0f64, Vec::new());
    for _ in 0..ticks {
        rig.tick();
        let k = rig.kinematics(v);
        let p = nova_physics::V3::from_array(k.position);
        fastest = fastest.max((nova_physics::V3::from_array(k.velocity) - spin.cross(p)).length());
        heights.push(norm(k.position));
    }
    (fastest, heights)
}

/// Architecture §5.10, D33: KSP's scenery comes 2 to 3 s after a load,
/// and scenery is not saved, so a landed vessel loaded into a new server
/// stands on the stand-in pad until it comes. Here the scenery's top is
/// 30 cm above the stand-in's: the vessel is inside it when it comes, and
/// is lifted out by its penetration, not pushed out by the contact solve
/// (which would throw it); it ends resting on the scenery.
#[test]
fn a_landed_vessel_loaded_before_its_scenery_is_lifted_out_of_it() {
    // In the physics when the scenery comes, and not yet in it.
    for (name, ticks) in [("scenery-load-in", 100), ("scenery-load-in-first", 0)] {
        let (mut rig, v, rest) = landed_on_the_pad_loaded_fresh(name, ticks);
        ksp_pad_scenery_at(&mut rig, 0.3);
        let (fastest, heights) = over_the_ground(&mut rig, v, 250);
        let (lo, hi) = heights[100..].iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
        println!("{name}: rested at {rest:.4} m; on the scenery {lo:.4} to {hi:.4} m; fastest over the ground {fastest:.4} m/s");
        // Set down from the lift's 1 mm clearance it settles at centimetres
        // a second; the contact solve pushing it out of 30 cm throws it at
        // 0.6 m/s, and harder the deeper it is.
        assert!(fastest < 0.1, "no hard push out of the scenery: {fastest} m/s");
        assert!(hi - lo < 0.01, "it rests on the scenery: {lo} to {hi}");
        assert!((hi - rest - 0.3).abs() < 0.01, "on the scenery, 30 cm higher: {} m", hi - rest);
        assert!(rig.core.world().vessels[&v].landed());
    }
}

/// The same with the scenery's top where the stand-in's was: the vessel
/// rests on it as it rested on the stand-in, and is not moved.
#[test]
fn a_landed_vessel_resting_where_its_scenery_comes_is_not_moved() {
    let (mut rig, v, rest) = landed_on_the_pad_loaded_fresh("scenery-load-on", 100);
    ksp_pad_scenery_at(&mut rig, 0.0);
    let (fastest, heights) = over_the_ground(&mut rig, v, 200);
    let (lo, hi) = heights.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    println!("rested at {rest:.4} m; with the scenery {lo:.4} to {hi:.4} m; fastest over the ground {fastest:.4} m/s");
    assert!(fastest < 0.05, "not moved: {fastest} m/s");
    assert!((lo - rest).abs() < 0.002 && (hi - rest).abs() < 0.002, "where it rested: {lo} to {hi} against {rest}");
}

/// Architecture §5.10, D33: a launch site's scenery KSP sent is kept in a
/// cache in the server's data directory, and a new server has it from its
/// first tick. Here the dart lands on scenery 30 cm above the stand-in pad
/// and is quicksaved; a new server on the same data directory, whose
/// client never sends scenery, loads it: the dart is in the physics on the
/// scenery from tick 0, neither falling to the stand-in nor lifted.
#[test]
fn a_new_server_has_the_scenery_it_was_sent_before() {
    let dir = data_dir("scenery-cache");
    let mut rig = Rig::open(dir.clone(), nova_server::catalog::Catalog::builtin().clone());
    let place = cp::SurfacePlace { site: "LaunchPad".into(), body: KERBIN, latitude: 0.0, longitude: 0.0, altitude: 0.0 };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    for _ in 0..100 {
        rig.tick();
    }
    let on_stand_in = norm(rig.kinematics(v).position);
    ksp_pad_scenery_at(&mut rig, 0.3);
    for _ in 0..200 {
        rig.tick();
    }
    let on_scenery = norm(rig.kinematics(v).position);
    assert!((on_scenery - on_stand_in - 0.3).abs() < 0.01, "on the scenery: {} m above the stand-in", on_scenery - on_stand_in);
    assert!(nova_server::scenery_cache::path(&dir, "LaunchPad").exists(), "the scenery is cached");
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    drop(rig);

    let mut rig = Rig::open(dir, nova_server::catalog::Catalog::builtin().clone());
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    let mut heights = Vec::new();
    for _ in 0..200 {
        rig.tick();
        assert!(rig.core.physics().holds(v), "in the physics from the first tick");
        heights.push(norm(rig.kinematics(v).position));
    }
    let (lo, hi) = heights.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    println!("saved at {on_scenery:.4} m; after the load {lo:.4} to {hi:.4} m, with no scenery from KSP");
    assert!((lo - on_scenery).abs() < 0.002 && (hi - on_scenery).abs() < 0.002, "on the cached scenery: {lo} to {hi} against {on_scenery}");
}

/// The cache holds the scenery KSP last sent: a Scenery that differs (a
/// building upgraded, another install) replaces it, and a new server
/// stands a vessel on the newer one.
#[test]
fn newer_scenery_replaces_the_cached() {
    let dir = data_dir("scenery-replaced");
    let mut rig = Rig::open(dir.clone(), nova_server::catalog::Catalog::builtin().clone());
    let cached = |dir: &std::path::Path| nova_server::scenery_cache::read(dir);
    ksp_pad_scenery_at(&mut rig, 0.3);
    let first = cached(&dir);
    assert_eq!(first.len(), 1);
    ksp_pad_scenery_at(&mut rig, 0.3);
    assert_eq!(cached(&dir), first, "the same scenery again leaves the cache as it was");
    ksp_pad_scenery_at(&mut rig, 0.5);
    let second = cached(&dir);
    assert_eq!(second.len(), 1, "one per site");
    assert_ne!(second, first, "the newer scenery replaced it");
    drop(rig);

    // A new server: a dart placed on the pad stands on the newer scenery.
    let mut rig = Rig::open(dir.clone(), nova_server::catalog::Catalog::builtin().clone());
    let mut fresh = Rig::new("scenery-replaced-none");
    let stand = |rig: &mut Rig| {
        let place = cp::SurfacePlace { site: "LaunchPad".into(), body: KERBIN, latitude: 0.0, longitude: 0.0, altitude: 0.0 };
        let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        for _ in 0..200 {
            rig.tick();
        }
        norm(rig.kinematics(v).position)
    };
    let (cached_height, stand_in) = (stand(&mut rig), stand(&mut fresh));
    assert!((cached_height - stand_in - 0.5).abs() < 0.01, "on the newer scenery, 50 cm above the stand-in: {} m", cached_height - stand_in);
}

/// Architecture §5.10, D33: a site's scenery is sent once to a data
/// directory. A server that has what it is offered asks for nothing, in the
/// same session or as a new process; it asks when the scenery differs (a
/// facility at another level), when it has none, when a cache cannot be read
/// (one of before scenery had names), and again when an upload it asked for
/// never came.
#[test]
fn scenery_is_asked_for_once_a_data_directory() {
    let catalog = || nova_server::catalog::Catalog::builtin().clone();
    let slab = |level: &str| {
        let v = |x: f64, y: f64| cp::Vec3d { x: 600_000.0, y, z: x };
        named(cp::Scenery { site: "LaunchPad".into(), vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0)], triangles: vec![0, 1, 2], facilities: level.into(), ..Default::default() })
    };
    let dir = data_dir("scenery-once");
    let mut rig = Rig::open(dir.clone(), catalog());
    // Asked for, and the connection lost before it came: asked for again.
    let first = slab("pad=1");
    let o = |s: &cp::Scenery| cp::command::Op::OfferScenery(cp::OfferScenery { site: s.site.clone(), name: s.name.clone() });
    rig.command_result(o(&first));
    assert_eq!(rig.scenery_wanted.len(), 1);
    assert!(offer(&mut rig, first.clone()), "never came: asked for again");
    assert!(!offer(&mut rig, first.clone()), "it has it");
    let mut rig = Rig::open(dir.clone(), catalog());
    assert!(!offer(&mut rig, first.clone()), "a new server has it");
    let upgraded = slab("pad=2");
    assert!(offer(&mut rig, upgraded.clone()), "a facility at another level is asked for");
    let mut rig = Rig::open(dir.clone(), catalog());
    assert!(!offer(&mut rig, upgraded.clone()), "once");
    // A cache as it was before scenery had names.
    let old = nova_proto::save::SceneryCache { site: "LaunchPad".into(), body: KERBIN, vertices: vec![0.0; 9], triangles: vec![0, 1, 2], ..Default::default() };
    std::fs::write(nova_server::scenery_cache::path(&dir, "LaunchPad"), prost::Message::encode_to_vec(&old)).unwrap();
    let mut rig = Rig::open(dir.clone(), catalog());
    assert!(offer(&mut rig, upgraded.clone()), "asked for in place of it");
    let mut rig = Rig::open(dir, catalog());
    assert!(!offer(&mut rig, upgraded), "and then never again");
}

/// A launch site's scenery from KSP is not the ground: it replaces the
/// server's stand-in pad, and a launch waits for its pad's patch.
#[test]
fn a_launch_waits_for_its_pads_patch() {
    let mut rig = Rig::new("launch-waits");
    rig.answer_terrain = false;
    let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
    let body = kerbin(&rig.core);
    ksp_pad_scenery(&mut rig);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    let out = rig.tick_out();
    let wanted = wanted_in(&out);
    assert_eq!(wanted.len(), 1, "the pad's patch is asked for");
    let h0 = norm(rig.kinematics(v).position);
    for _ in 0..50 {
        rig.tick();
        assert!(!rig.core.physics().holds(v), "the launch waits");
        assert!((norm(rig.kinematics(v).position) - h0).abs() < 1e-6, "held on the pad");
    }
    let r = rig.answer(&wanted[0], site.altitude - 2.0);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    rig.tick();
    assert!(rig.core.physics().holds(v));
    let mut heights = Vec::new();
    for _ in 0..200 {
        rig.tick();
        heights.push(norm(rig.kinematics(v).position));
    }
    let (lo, hi) = heights[100..].iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    assert!(hi - lo < 0.01 && lo > body.radius + site.altitude, "it stands on KSP's pad: {lo} to {hi}");
}

/// Architecture §5.10: a vessel in the physics driven off its pad toward
/// ground the server does not have is held before it leaves what is
/// known, never falling through; the ground beyond is asked for, and once
/// it arrives the vessel goes on over it.
#[test]
fn driven_off_the_pad_onto_unknown_ground_it_waits() {
    let mut rig = Rig::new("off-pad");
    rig.answer_terrain = false;
    let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
    let body = kerbin(&rig.core);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..60 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v));
    let (lat, lon) = (site.latitude, site.longitude);
    let up = nova_physics::V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
    let east = nova_physics::V3::new(-lon.sin(), lon.cos(), 0.0);
    let top = body.radius + site.altitude;
    // 40 m east of the pad's centre, sliding east at 25 m/s: on the pad
    // (50 m to its edge) it would leave it within a second.
    let k = rig.kinematics(v);
    let fixed = body_fixed(&body, k.position, rig.core.ut());
    let height = fixed.dot(up) - top;
    let turn = nova_physics::Q::from_rotation_z(nova_server::world::meridian(&body, rig.core.ut()));
    let at = turn * (up * (top + height) + east * 40.0);
    let spin = nova_physics::V3::new(0.0, 0.0, nova_server::world::spin(&body));
    let velocity = spin.cross(at) + turn * east * 25.0;
    rig.core.set_motion_for_test(v, nova_server::world::Kinematics { position: [at.x, at.y, at.z], velocity: [velocity.x, velocity.y, velocity.z], ..k });
    let mut waited = false;
    for _ in 0..100 {
        rig.tick();
        let p = body_fixed(&body, rig.kinematics(v).position, rig.core.ut());
        let out_east = (p - up * p.dot(up)).dot(east);
        assert!(p.dot(up) - top > height - 0.5, "not through the ground: {} m above the pad", p.dot(up) - top);
        if rig.core.physics().holds(v) {
            assert!(out_east < 50.0, "in the physics only over known ground: {out_east} m east of the pad's centre");
        } else {
            waited = true;
            assert!(rig.core.physics().waiting(v));
        }
    }
    assert!(waited, "it waited at the edge");
    assert!(!rig.wanted.is_empty(), "the ground beyond the pad was asked for");
    // The ground beyond arrives, level with the pad: it goes on (each
    // request still outstanding answered).
    let outstanding: Vec<u32> = rig.core.physics().terrain_asked().iter().map(|w| w.request_id).collect();
    for w in rig.wanted.clone().iter().filter(|w| outstanding.contains(&w.request_id)) {
        let r = rig.answer(w, site.altitude);
        assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    }
    rig.answer_terrain = true;
    rig.ground_m = site.altitude;
    rig.tick();
    assert!(rig.core.physics().holds(v), "released onto the ground beyond");
    for _ in 0..100 {
        rig.tick();
        let p = body_fixed(&body, rig.kinematics(v).position, rig.core.ut());
        assert!(p.dot(up) - top > -1.0, "on the ground beyond: {} m", p.dot(up) - top);
    }
    let p = body_fixed(&body, rig.kinematics(v).position, rig.core.ut());
    assert!((p - up * p.dot(up)).dot(east) > 50.0, "off the pad");
}

/// What is refused for want of ground or colliders is not built again
/// each tick: a vessel waiting on the ground, and one with nothing to
/// collide with, cost one build of their parts between them, however long
/// they wait.
#[test]
fn a_refused_vessel_is_not_rebuilt_every_tick() {
    use nova_server::catalog::{CraftDef, PartDef};
    let mut catalog = nova_server::catalog::Catalog::builtin().clone();
    let mut part = PartDef::clone(catalog.part("probeCore").unwrap());
    part.name = "hullless".into();
    part.colliders.clear();
    catalog.insert_part_for_test(std::sync::Arc::new(part));
    let mut craft = CraftDef::clone(catalog.craft("probe").unwrap());
    craft.name = "hullless".into();
    craft.parts[0].part = "hullless".into();
    catalog.insert_craft_for_test(craft);
    let mut rig = Rig::open(data_dir("cheap-refusal"), catalog);
    rig.answer_terrain = false;
    // The dart 200 m north of the pad, off its square, on ground the
    // server does not have; the hull-less probe on the pad, flown.
    let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
    let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: site.latitude + 200.0 / 600_000.0, longitude: site.longitude, altitude: site.altitude };
    let waits = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: false }));
    let hullless = rig.command(cp::command::Op::Launch(cp::Launch { craft: "hullless".into(), ..Default::default() }));
    rig.tick();
    rig.tick();
    assert!(rig.core.physics().waiting(waits) && !rig.core.physics().holds(waits), "the dart waits for its ground");
    assert!(!rig.core.physics().holds(hullless) && rig.core.world().vessels[&hullless].on_rails(), "the probe stays on rails");
    let builds = rig.core.physics().builds();
    for _ in 0..200 {
        rig.tick();
    }
    assert_eq!(rig.core.physics().builds(), builds, "no build while they are refused");
}

/// The backstop (architecture §5.10): KSP finds a vessel deep below its
/// ground; the server destroys it whole, as a high-speed penetration, and
/// tells KSP with `DestroyParts`; its crew die (VES-1). A vessel not in the
/// server's physics is refused (it is where the server put it); one that
/// does not exist is an unknown target.
#[test]
fn below_terrain_destroys() {
    use nova_server::catalog::{CraftDef, CraftPart};
    let mut catalog = nova_server::catalog::Catalog::builtin().clone();
    let pod = catalog.part("crewPod").unwrap().clone();
    let probe = catalog.craft("dart").unwrap().clone();
    let mut craft = CraftDef::clone(&probe);
    craft.name = "crewed-dart".into();
    craft.parts.push(CraftPart {
        part: "crewPod".into(),
        parent: Some(0),
        stage: None,
        feeds: vec![],
        placement: Default::default(),
        tanks: None,
        antenna_relay: false, legs_extended: false,
        shape: Default::default(),
        seat_titles: nova_server::craft::default_seat_titles(&pod),
        source: (0, 0),
    });
    catalog.insert_craft_for_test(craft);
    let mut rig = Rig::open(data_dir("below"), catalog);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "crewed-dart".into(), ..Default::default() }));
    // Not yet in the server's physics: where the server put it.
    let r = rig.command_result(cp::command::Op::BelowTerrain(cp::BelowTerrain { vessel: v }));
    assert_eq!(r.status, cp::Status::Refused as i32, "{}", r.message);
    assert!(rig.core.world().vessels.contains_key(&v));
    for _ in 0..10 {
        rig.tick();
    }
    let parts = rig.core.world().vessels[&v].part_ids();
    let crew: Vec<String> = rig.core.world().vessels[&v].parts.iter().flat_map(|p| p.crew.iter().flatten().cloned()).collect();
    assert!(!crew.is_empty(), "a kerbal aboard");
    let (r, out) = rig.command_out(cp::command::Op::BelowTerrain(cp::BelowTerrain { vessel: v }));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let d = destroys(&out);
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].vessel, v);
    let mut destroyed = d[0].parts.clone();
    destroyed.sort();
    let mut all = parts.clone();
    all.sort();
    assert_eq!(destroyed, all, "every part");
    assert!(d[0].result.is_empty(), "nothing is left of it");
    let w = rig.core.world();
    assert!(!w.vessels.contains_key(&v) && parts.iter().all(|p| w.find_part(*p).is_none()));
    for name in &crew {
        assert_eq!(w.roster.iter().find(|k| &k.name == name).unwrap().fate, nova_server::world::Fate::Dead, "{name} died with it");
    }
    assert!(!rig.core.physics().holds(v));
    let r = rig.command_result(cp::command::Op::BelowTerrain(cp::BelowTerrain { vessel: v }));
    assert_eq!(r.status, cp::Status::UnknownTarget as i32);
}

/// Nothing a peer sends of the ground may make the server panic: quads
/// that are not of the body's lattice, or not meshes, or not asked for by
/// the request they answer (an answer to a request the server no longer
/// has, which expired or was let go, is superseded instead), or
/// scenery that is not a mesh, are refused with a status and nothing of them kept
/// (nova_control.proto, TerrainQuads and Scenery; the checks of each quad
/// are `ground::tests::a_bad_quad_is_refused`).
#[test]
fn malformed_ground_refused() {
    let mut rig = Rig::new("malformed");
    rig.answer_terrain = false;
    let body = kerbin(&rig.core);
    let lattice = body.surface.lattice.unwrap();
    let key = nova_server::ground::quad_of(&lattice, nova_physics::V3::new(0.3, 0.9, 0.1).normalize()).unwrap();
    let quad = common::quad_to_proto(key, &nova_server::ground::build_quad(&lattice, key, &|_| body.radius + 10.0));
    let good = cp::TerrainQuads { request_id: 0, body: KERBIN, quads: vec![quad.clone()] };
    let mut nan = quad.clone();
    nan.vertices[5].y = f64::NAN;
    let mut past = quad.clone();
    past.triangles.extend([0, 1, 100_000]);
    let invalid = cp::Status::InvalidArgument as i32;
    let cases: Vec<(&str, cp::TerrainQuads, i32)> = vec![
        ("a NaN vertex", cp::TerrainQuads { quads: vec![nan], ..good.clone() }, invalid),
        ("an index past the vertices", cp::TerrainQuads { quads: vec![past], ..good.clone() }, invalid),
        ("no key", cp::TerrainQuads { quads: vec![cp::TerrainQuad { key: None, ..quad.clone() }], ..good.clone() }, invalid),
        ("a good quad with a bad one", cp::TerrainQuads { quads: vec![quad.clone(), cp::TerrainQuad { triangles: vec![], ..quad.clone() }], ..good.clone() }, invalid),
        ("an unknown body", cp::TerrainQuads { body: 999, ..good.clone() }, cp::Status::UnknownTarget as i32),
        ("a body with no terrain", cp::TerrainQuads { body: 0, ..good.clone() }, cp::Status::UnknownTarget as i32),
        ("an answer to a request the server does not have", good.clone(), cp::Status::Superseded as i32),
    ];
    for (what, quads, status) in cases {
        let r = rig.send_quads(quads);
        assert_eq!(r.status, status, "{what}: {}", r.message);
        assert_eq!(rig.core.physics().terrain_quads_held(), 0, "{what}: nothing kept");
        assert!(rig.core.world().terrain.is_empty(), "{what}: nothing kept");
    }
    // A request the server has, answered with a quad it did not ask for:
    // refused, nothing of the answer kept.
    let at = |d: nova_physics::V3| (d * body.radius).to_array();
    let wanted = rig.core.ask_ground_for_test(KERBIN, at(nova_physics::V3::new(-0.3, -0.9, 0.1).normalize()), 50.0).expect("a request");
    let mut answer = flat_quads(&wanted, rig.core.bodies(), 10.0);
    answer.quads.push(quad.clone());
    let r = rig.send_quads(answer);
    assert_eq!(r.status, invalid, "a quad its request did not ask for: {}", r.message);
    assert!(rig.core.world().terrain.is_empty(), "nothing of that answer kept");
    let v = |x: f64| cp::Vec3d { x, y: 0.0, z: 0.0 };
    let scenery = |vertices: Vec<cp::Vec3d>, triangles: Vec<u32>| cp::Scenery { site: "LaunchPad".into(), vertices, triangles, name: vec![1], ..Default::default() };
    let bad_scenery = [
        ("an index past the vertices", scenery(vec![v(0.0), v(1.0), v(2.0)], vec![0, 1, 3])),
        ("a part of a triangle", scenery(vec![v(0.0), v(1.0), v(2.0)], vec![0, 1])),
        ("no triangles", scenery(vec![v(0.0), v(1.0), v(2.0)], vec![])),
        ("a NaN vertex", scenery(vec![v(0.0), v(f64::NAN), v(2.0)], vec![0, 1, 2])),
    ];
    for (what, s) in bad_scenery {
        let r = rig.command_result(cp::command::Op::Scenery(s));
        assert_eq!(r.status, invalid, "{what}: {}", r.message);
    }
    let r = rig.command_result(cp::command::Op::Scenery(cp::Scenery { site: "Nowhere".into(), vertices: vec![v(0.0), v(1.0), v(2.0)], triangles: vec![0, 1, 2], name: vec![1], ..Default::default() }));
    assert_eq!(r.status, cp::Status::UnknownTarget as i32);
    // Offers: a site there is not, no name, a name too long; none is asked
    // for, nor is scenery with such a name taken.
    let offer = |site: &str, name: Vec<u8>| cp::command::Op::OfferScenery(cp::OfferScenery { site: site.into(), name });
    for (o, status) in [(offer("Nowhere", vec![1]), cp::Status::UnknownTarget), (offer("LaunchPad", vec![]), cp::Status::InvalidArgument), (offer("LaunchPad", vec![1; 65]), cp::Status::InvalidArgument)] {
        assert_eq!(rig.command_result(o).status, status as i32);
    }
    let r = rig.command_result(cp::command::Op::Scenery(cp::Scenery { name: vec![], ..scenery(vec![v(0.0), v(1.0), v(2.0)], vec![0, 1, 2]) }));
    assert_eq!(r.status, invalid, "scenery with no name: {}", r.message);
    assert!(rig.scenery_wanted.is_empty(), "nothing asked for");
    // The server still runs, and takes a good quad it asked for.
    let centre = nova_server::ground::quad_centre(&lattice, key).normalize() * body.radius;
    rig.core.ask_ground_for_test(KERBIN, nova_physics::Q::from_rotation_z(nova_server::world::meridian(&body, rig.core.ut())) .mul_vec3(centre).to_array(), 1.0).expect("asked");
    let r = rig.send_quads(good);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    assert_eq!(rig.core.physics().terrain_quads_held(), 1);
}

/// Architecture §5.10, D33: a body's sea is a plane at its radius. A
/// vessel set down over the sea, whose patch carries the sea floor far
/// below, comes to rest at sea level, splashed.
#[test]
fn splashdown_floats_on_the_sea_plane() {
    let mut rig = Rig::new("splashdown");
    rig.ground_m = -500.0;
    // How far the dart's root stands above the ground it rests on.
    let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
    let body = kerbin(&rig.core);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..50 {
        rig.tick();
    }
    let stands = norm(rig.kinematics(v).position) - body.radius - site.altitude;
    assert!(stands > 0.0);
    assert!(body.surface.ocean, "Kerbin has a sea");
    // 30 cm above the sea, still over the ground, a quarter of the way
    // round from the pad.
    set_over_ground(&mut rig, v, 1.0, stands + 0.3, [0.0, 0.0, 0.0]);
    for _ in 0..250 {
        rig.tick();
        assert!(rig.core.world().vessels.contains_key(&v), "not crashed");
    }
    let height = norm(rig.kinematics(v).position) - body.radius;
    println!("on the sea: the root {height:.4} m above sea level, {stands:.4} m standing on the pad");
    assert!((height - stands).abs() < 0.05, "at rest on the sea: {height} m, standing {stands} m");
    assert_eq!(rig.kinematics(v).situation, nova_server::world::Situation::Splashed);
    let before = height;
    for _ in 0..50 {
        rig.tick();
    }
    let height = norm(rig.kinematics(v).position) - body.radius;
    assert!((height - before).abs() < 0.005, "afloat, not sinking: {before} to {height} m");
}

/// Architecture §5.10: the server asks for terrain only where a vessel
/// could reach below its body's highest ground (KSP's report; Kerbin's
/// about 6.8 km): at 8 km nothing is asked and the vessel flies on; at
/// 5 km the ground under it is asked for.
#[test]
fn asks_only_below_the_bodys_highest_ground() {
    for (altitude, asks) in [(8_000.0, false), (5_000.0, true)] {
        let mut rig = Rig::new(&format!("highest-{altitude}"));
        rig.answer_terrain = false;
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
        rig.tick();
        assert!(kerbin(&rig.core).surface.highest_m < 8_000.0 && kerbin(&rig.core).surface.highest_m > 5_000.0);
        set_over_ground(&mut rig, v, 1.0, altitude, [0.0, 0.0, 0.0]);
        let mut wanted = Vec::new();
        for _ in 0..10 {
            wanted.extend(wanted_in(&rig.tick_out()));
        }
        assert_eq!(!wanted.is_empty(), asks, "{altitude} m: {wanted:?}");
        assert_eq!(rig.core.physics().holds(v), !asks, "{altitude} m: flying in the physics only above the highest ground");
    }
}

/// A request KSP never answers does not hold a vessel for ever: it is
/// dropped after `ASK_TIMEOUT_STEPS` and asked again, with a new id.
#[test]
fn an_unanswered_request_is_asked_again() {
    use nova_server::ground::ASK_TIMEOUT_STEPS;
    let mut rig = Rig::new("asked-again");
    rig.answer_terrain = false;
    let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: 0.2, longitude: 1.0, altitude: 120.0 };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    let mut asks: Vec<(u64, cp::TerrainWanted)> = Vec::new();
    for tick in 0..(2 * ASK_TIMEOUT_STEPS + 10) {
        for w in wanted_in(&rig.tick_out()) {
            asks.push((tick, w));
        }
    }
    let ticks: Vec<u64> = asks.iter().map(|(t, _)| *t).collect();
    assert_eq!(ticks, vec![0, ASK_TIMEOUT_STEPS, 2 * ASK_TIMEOUT_STEPS], "asked at once and again each time it lapsed");
    assert!(asks.windows(2).all(|w| w[1].1.request_id > w[0].1.request_id), "each a new request");
    // The last answered: released.
    let last = asks.last().unwrap().1.clone();
    let r = rig.answer(&last, 120.0);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    rig.tick();
    assert!(rig.core.physics().holds(v));
}

/// Architecture §5.10: a vessel held for its ground is still: nothing on
/// it burns. A solid motor staged on a launch that waits for its pad's
/// patch does not burn (a solid motor, which ignores the throttle, burns
/// from its staging on except while its vessel is held), and nothing is
/// booked; once the ground arrives it burns.
#[test]
fn nothing_burns_while_a_vessel_waits_for_ground() {
    let mut rig = Rig::open(data_dir("waits-unburnt"), stack_catalog());
    rig.answer_terrain = false;
    ksp_pad_scenery(&mut rig);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "srb-stack".into(), ..Default::default() }));
    let out = rig.tick_out();
    let wanted = wanted_in(&out);
    assert!(rig.core.physics().waiting(v));
    rig.frame(Some(controls(1.0, 0.0)));
    rig.command(cp::command::Op::Stage(cp::Stage {}));
    let motor = rig.core.world().vessels[&v].parts.iter().find(|p| p.name == "solidBooster").expect("the motor").id;
    assert!(rig.core.world().vessels[&v].part(motor).unwrap().ignited, "staged");
    let mass = |rig: &Rig| rig.core.world().vessel_mass(v);
    let m0 = mass(&rig);
    for _ in 0..50 {
        rig.tick();
        assert!(rig.core.physics().waiting(v));
    }
    println!("waiting with its motor staged: {:.6} kg of {m0:.1} kg gone in 1 s", m0 - mass(&rig));
    assert!((m0 - mass(&rig)).abs() < 0.01, "nothing burnt: {} kg gone", m0 - mass(&rig));
    let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
    let r = rig.answer(&wanted[0], site.altitude - 2.0);
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let m1 = mass(&rig);
    for _ in 0..50 {
        rig.tick();
    }
    assert!(m1 - mass(&rig) > 1.0, "it burns once released: {} kg", m1 - mass(&rig));
}

/// How a vessel rests after a load: its root's largest speed and
/// acceleration against the ground (body-fixed), m/s and m/s², from tick
/// `settle` on, and how far it wandered over the 5 s, m. Asserts that it
/// is in the physics from the first tick, never held for its ground, and
/// that nothing is asked of KSP.
fn rests_after_a_load(rig: &mut Rig, v: u32, settle: usize, what: &str) -> (f64, f64, f64) {
    let body = kerbin(&rig.core);
    let mut fixed = Vec::new();
    for i in 0..250 {
        let out = rig.tick_out();
        assert!(wanted_in(&out).is_empty(), "{what}: tick {i} asked KSP for ground");
        assert!(rig.core.physics().holds(v) && !rig.core.physics().waiting(v), "{what}: in the physics from tick {i} on, its ground present");
        assert!(rig.core.world().vessels[&v].landed(), "{what}: landed");
        if i >= settle {
            fixed.push(body_fixed(&body, rig.kinematics(v).position, rig.core.ut()));
        }
    }
    let dt = nova_server::physics::STEP_S;
    let speeds: Vec<nova_physics::V3> = fixed.windows(2).map(|w| (w[1] - w[0]) / dt).collect();
    let speed = speeds.iter().map(|s| s.length()).fold(0.0, f64::max);
    let accel = speeds.windows(2).map(|w| ((w[1] - w[0]) / dt).length()).fold(0.0, f64::max);
    let wander = fixed.iter().map(|p| (*p - fixed[0]).length()).fold(0.0, f64::max);
    println!("{what}: from tick {settle}, at most {:.3} mm/s and {:.4} m/s² against the ground, {:.3} mm of wander", speed * 1e3, accel, wander * 1e3);
    (speed, accel, wander)
}

/// Design §5.8 (owner, 2026-12-18): the ground kept for a vessel on it is
/// saved with the world. A dart landed on open ground (its quads from KSP)
/// and quicksaved:
///
/// - quickloaded in the same session after the vessel was moved far off
///   and its quads let go;
/// - loaded by a new server whose KSP never answers a request for ground;
///
/// rests from its first tick on the ground the save brought: in the
/// physics at once, not held, nothing asked, no creep (under 1 mm/s), no
/// bounce, its support its weight (its acceleration against the ground
/// under half a percent of g) and under a centimetre of wander.
#[test]
fn saved_ground_comes_back_with_the_world() {
    let dir = data_dir("saved-ground");
    let check = |(speed, accel, wander): (f64, f64, f64), what: &str| {
        assert!(speed < 1e-3 && accel < 0.005 * G0 && wander < 0.01, "{what}: not at rest ({speed} m/s, {accel} m/s², {wander} m)");
    };
    let v = {
        let mut rig = Rig::open(dir.clone(), nova_server::catalog::Catalog::builtin().clone());
        rig.ground_m = 120.0;
        let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: 0.2, longitude: 1.0, altitude: 120.0 };
        let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
        rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        for _ in 0..250 {
            rig.tick();
        }
        assert!(rig.core.physics().holds(v) && !rig.core.world().terrain.is_empty());
        rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
        // Far off over the sea, held there for want of ground (KSP no
        // longer answers): the quads where it stood are let go.
        rig.answer_terrain = false;
        set_over_ground(&mut rig, v, 2.5, 300.0, [0.0, 0.0, 0.0]);
        for _ in 0..5 {
            rig.tick();
        }
        assert!(rig.core.world().terrain.is_empty() && rig.core.physics().terrain_quads_held() == 0, "nothing kept where it stood");
        rig.command(cp::command::Op::Quickload(cp::Quickload {}));
        assert!(!rig.core.world().terrain.is_empty(), "the save's ground is back");
        check(rests_after_a_load(&mut rig, v, 0, "quickloaded"), "quickloaded");
        v
    };
    let mut rig = Rig::open(dir, nova_server::catalog::Catalog::builtin().clone());
    rig.answer_terrain = false;
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    check(rests_after_a_load(&mut rig, v, 0, "loaded by a new server"), "loaded by a new server");
}

/// The same for a revert to the launch: the dart launched onto KSP's pad
/// scenery, which is not ground, stands on its pad's quads; moved far off
/// until they are let go, then reverted, it is in the physics on them from
/// its first tick, nothing asked of KSP, and once its gravity has eased in
/// (as at any launch, 1 s) it rests as above.
#[test]
fn a_revert_to_launch_brings_its_ground_back() {
    let mut rig = Rig::new("revert-ground");
    let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
    rig.ground_m = site.altitude - 2.0;
    ksp_pad_scenery(&mut rig);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..100 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v) && !rig.core.world().terrain.is_empty());
    rig.answer_terrain = false;
    set_over_ground(&mut rig, v, 2.5, 300.0, [0.0, 0.0, 0.0]);
    for _ in 0..5 {
        rig.tick();
    }
    assert!(rig.core.world().terrain.is_empty(), "the pad's quads are let go");
    let r = rig.command_result(cp::command::Op::RevertToLaunch(cp::RevertToLaunch {}));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let (speed, accel, wander) = rests_after_a_load(&mut rig, v, 100, "reverted to the launch");
    assert!(speed < 1e-3 && accel < 0.005 * G0 && wander < 0.01, "not at rest ({speed} m/s, {accel} m/s², {wander} m)");
}

/// Design §5.8: a quad is asked for once and kept while a vessel needs it,
/// whatever KSP does. The dart flying low and fast over open ground, KSP
/// answering: no quad is asked for twice, and none is asked for that the
/// server holds. A dart set down on open ground, after which KSP sends
/// nothing more for 20 s: it keeps its quads, stays in the physics and asks
/// for nothing. Moved far off, its old quads are let go: no vessel needs
/// them.
#[test]
fn quads_are_asked_once_and_kept_while_needed() {
    let key = |k: &cp::QuadKey| nova_server::ground::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y };
    let mut rig = Rig::new("quads-asked");
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    rig.tick();
    set_over_ground(&mut rig, v, 1.0, 1500.0, [300.0, 0.0, 0.0]);
    let mut asked = std::collections::BTreeSet::new();
    for _ in 0..400 {
        let held: std::collections::BTreeSet<(u32, nova_server::ground::QuadKey)> = rig.core.world().terrain.keys().copied().collect();
        let out = rig.tick_out();
        for w in wanted_in(&out) {
            for k in &w.quads {
                assert!(!held.contains(&(w.body, key(k))), "{k:?} was asked for while held");
                assert!(asked.insert((w.body, key(k))), "{k:?} was asked for twice");
            }
        }
    }
    let quads_wide = asked.len();
    println!("flying 2.4 km over open ground: {quads_wide} quads asked for");
    assert!(quads_wide > 1 && rig.core.physics().holds(v), "it flew over several quads");

    let mut rig = Rig::new("quads-kept");
    let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: 0.2, longitude: 1.0, altitude: 0.0 };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    for _ in 0..100 {
        rig.tick();
    }
    let kept = rig.core.world().terrain.len();
    assert!(kept > 0 && rig.core.physics().holds(v));
    rig.answer_terrain = false;
    for _ in 0..1000 {
        let out = rig.tick_out();
        assert!(wanted_in(&out).is_empty(), "nothing asked of KSP");
        assert!(rig.core.physics().holds(v), "in the physics on its quads");
    }
    assert_eq!(rig.core.world().terrain.len(), kept, "its quads kept");
    assert_eq!(rig.core.physics().terrain_quads_held(), kept, "each with its collider");
    set_over_ground(&mut rig, v, 2.5, 300.0, [0.0, 0.0, 0.0]);
    rig.tick();
    assert!(rig.core.world().terrain.is_empty() && rig.core.physics().terrain_quads_held() == 0, "let go when no vessel needs them");
}

/// A landed vessel coming off rails with no body of its own to carry on (a
/// `DevPlace`, placed by its attach nodes) is stood on the ground by its
/// colliders, as a launch is on its pad: the dart placed half a metre into
/// ground KSP says is higher than the place says comes out of it at once,
/// standing (not thrown: it stays upright and whole, its height steady).
#[test]
fn a_landed_vessel_off_rails_stands_on_its_colliders() {
    let mut rig = Rig::new("landed-lift");
    rig.ground_m = 120.5;
    let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: 0.2, longitude: 1.0, altitude: 120.0 };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    let parts = rig.core.world().vessels[&v].parts.len();
    let mut heights = Vec::new();
    for _ in 0..250 {
        rig.tick();
        let k = rig.kinematics(v);
        let q = nova_physics::Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]);
        let up = nova_physics::V3::from_array(k.position).normalize();
        let tilt = (q * nova_physics::V3::Z).dot(up).clamp(-1.0, 1.0).acos().to_degrees();
        assert!(tilt < 0.1, "upright: {tilt}°");
        heights.push(norm(k.position) - 600_000.0);
    }
    assert_eq!(rig.core.world().vessels[&v].parts.len(), parts, "whole");
    let (lo, hi) = heights[50..].iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
    assert!(hi - lo < 0.001 && lo > 120.5, "standing on the higher ground: {lo} to {hi} m");
}

/// Architecture §5.10: a vessel on the ground is held where it stands
/// while on rails and resumes there exactly. A probe set down on ground
/// sloping 15° (stood on it once, as placed), left to settle, then taken
/// through rails warp at 100x and back: back in the physics it is within
/// a centimetre of where it stood, not lifted and dropped again.
#[test]
fn a_landed_rails_round_trip_on_a_slope_stays_put() {
    let mut rig = Rig::new("slope-rails");
    let body = kerbin(&rig.core);
    let (lat, lon) = (0.2f64, 1.0f64);
    let up = nova_physics::V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
    let east = nova_physics::V3::new(-lon.sin(), lon.cos(), 0.0);
    let (radius, slope) = (body.radius, 15f64.to_radians().tan());
    // A plane through the point 120 m up, rising east at 15°.
    rig.ground = Some(Box::new(move |d: nova_physics::V3| {
        let p = d * radius;
        radius + 120.0 + slope * (p - up * radius).dot(east)
    }));
    let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: lat, longitude: lon, altitude: 120.0 };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "probe".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    for _ in 0..500 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v) && rig.core.world().vessels[&v].landed(), "standing on the slope");
    let before = rig.on_the_ground(v);
    rig.warp(100.0);
    rig.run_for(1000.0);
    assert!(rig.core.world().vessels[&v].on_rails(), "on rails");
    rig.warp(1.0);
    let mut worst: f64 = 0.0;
    for _ in 0..150 {
        rig.tick();
        assert!(rig.core.physics().holds(v) && rig.core.world().vessels[&v].landed());
        worst = worst.max(norm(sub(rig.on_the_ground(v), before)));
    }
    println!("15° slope: the root within {worst:.3e} m of where it stood, over 3 s back in the physics");
    assert!(worst < 0.01, "{worst} m");
}

/// Architecture §5.10: a vessel placed under an overhang stands on the
/// ground under it, not on the roof: the dart launched onto a pad that has
/// a roof 30 m over it (KSP's scenery for the site) stands on the pad.
#[test]
fn a_vessel_under_an_overhang_is_not_put_on_it() {
    let mut rig = Rig::new("overhang");
    let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
    rig.ground_m = site.altitude - 2.0;
    let body = kerbin(&rig.core);
    let (lat, lon) = (site.latitude, site.longitude);
    let up = nova_physics::V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
    let east = nova_physics::V3::new(-lon.sin(), lon.cos(), 0.0);
    let north = up.cross(east);
    let mut vertices = Vec::new();
    let mut triangles: Vec<u32> = Vec::new();
    // A slab 10 m square, 2 m thick, its top `at` above the site's altitude.
    for at in [0.0, 30.0] {
        let first = vertices.len() as u32;
        for depth in [2.0, 0.0] {
            for e in [-5.0, 5.0] {
                for n in [-5.0, 5.0] {
                    let p = up * (body.radius + site.altitude + at - depth) + east * e + north * n;
                    vertices.push(cp::Vec3d { x: p.x, y: p.y, z: p.z });
                }
            }
        }
        let quads: [[u32; 4]; 6] = [[4, 6, 7, 5], [0, 1, 3, 2], [2, 3, 7, 6], [0, 4, 5, 1], [1, 5, 7, 3], [0, 2, 6, 4]];
        triangles.extend(quads.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).map(|i| i + first));
    }
    let r = rig.command_result(cp::command::Op::Scenery(named(cp::Scenery { site: site.name.clone(), vertices, triangles, ..Default::default() })));
    assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..200 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v));
    let height = norm(rig.kinematics(v).position) - body.radius - site.altitude;
    println!("under the roof: the root {height:.3} m above the pad");
    assert!(height > 0.0 && height < 28.0, "on the pad, under the roof: {height} m");
}

/// Design §5.8: a save holds the ground only of vessels that need it. The
/// dart landed on open ground, then put far off over the sea between two
/// steps (no step has let its quads go yet), and saved: the save holds no
/// quad, and the world, quickloaded, keeps none.
#[test]
fn a_save_holds_only_the_ground_vessels_need() {
    let dir = data_dir("save-prunes");
    let mut rig = Rig::open(dir.clone(), nova_server::catalog::Catalog::builtin().clone());
    let place = cp::SurfacePlace { site: String::new(), body: KERBIN, latitude: 0.2, longitude: 1.0, altitude: 0.0 };
    let v = rig.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
    for _ in 0..50 {
        rig.tick();
    }
    assert!(!rig.core.world().terrain.is_empty());
    set_over_ground(&mut rig, v, 2.5, 20_000.0, [0.0, 0.0, 0.0]);
    rig.command(cp::command::Op::Quicksave(cp::Quicksave {}));
    let saved = nova_server::save::read(&dir.join("saves").join("quicksave.nvs")).expect("the quicksave");
    assert!(saved.terrain.is_empty(), "{} quads saved that no vessel needs", saved.terrain.len());
    rig.command(cp::command::Op::Quickload(cp::Quickload {}));
    assert!(rig.core.world().terrain.is_empty(), "none kept after the load");
}
