//! The server's own ground (`nova_server::made_ground`): vessels on Nova's
//! planets, with KSP asked for nothing.

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use nova_physics::{Q, V3};
use nova_proto::control as cp;
use nova_server::catalog::Catalog;
use nova_server::core::{Config, Core, Input, Output};
use nova_server::made_ground::{meets_ground, surface_height};
use nova_server::world::{Kinematics, Situation};
use nova_terrain::{Planet, Surface, Terrain};

const KSP: u64 = 1;

struct Rig {
    core: Core,
    now: f64,
    next: u32,
    transcript: Vec<String>,
}

fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-made-ground-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

impl Rig {
    fn new(name: &str, workers: usize) -> Rig {
        Rig::open(data_dir(name), workers)
    }

    fn open(data_dir: PathBuf, workers: usize) -> Rig {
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
            nova_terrain: true,
            rules: Default::default(),
        };
        let mut core = Core::with_catalog(config, Catalog::builtin().clone());
        core.set_sim_workers(workers);
        let mut rig = Rig { core, now: 0.0, next: 1, transcript: Vec::new() };
        rig.feed(Input::ControlOpened(KSP));
        let out = rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        let told = out.control.iter().find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Welcome(w)) => Some(w.made_ground.clone()),
            _ => None,
        });
        assert_eq!(told, Some(nova_terrain::recipe::all().iter().map(|p| p.name.to_string()).collect()), "the client is told whose ground is Nova's");
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        rig
    }

    /// Every output is looked at: the server asks KSP for no ground.
    fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.control {
            assert!(!matches!(&m.kind, Some(cp::server_to_client::Kind::TerrainWanted(_))), "KSP is asked for ground");
        }
        out
    }

    fn control(&mut self, kind: cp::client_to_server::Kind) -> Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    fn command(&mut self, op: cp::command::Op) -> u32 {
        let id = self.next;
        self.next += 1;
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

    fn tick(&mut self) -> Output {
        self.feed(Input::Tick)
    }

    /// `craft` standing on the ground of `body`, in flight.
    fn landed(&mut self, craft: &str, body: u32, lat: f64, lon: f64) -> u32 {
        let place = cp::SurfacePlace { site: String::new(), body, latitude: lat, longitude: lon, altitude: 0.0 };
        let v = self.command(cp::command::Op::DevPlace(cp::DevPlace { craft: craft.into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
        self.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        v
    }

    fn in_orbit(&mut self, body: u32, el: nova_sim::OrbitalElements) -> u32 {
        let orbit = cp::Orbit {
            body,
            semi_major_axis: el.semi_major_axis,
            eccentricity: el.eccentricity,
            inclination: el.inclination,
            lan: el.lan,
            argument_of_periapsis: el.arg_periapsis,
            mean_anomaly_at_epoch: el.mean_anomaly_at_epoch,
            epoch: el.epoch,
        };
        self.command(cp::command::Op::DevPlace(cp::DevPlace { craft: "dart".into(), name: String::new(), place: Some(cp::dev_place::Place::Orbit(orbit)), activate: false }))
    }

    fn body(&self, name: &str) -> nova_sim::Body {
        self.core.bodies().bodies().iter().find(|b| b.name == name).unwrap_or_else(|| panic!("{name}")).clone()
    }

    fn terrain(&self, body: u32) -> Arc<Terrain> {
        self.core.physics().terrain(body).expect("made ground").clone()
    }

    fn kinematics(&self, v: u32) -> Kinematics {
        self.core.world().vessels[&v].kinematics
    }

    /// A vessel's root, body-fixed.
    fn fixed(&self, v: u32) -> V3 {
        let k = self.kinematics(v);
        let b = self.core.bodies().bodies().iter().find(|b| b.id.0 == k.body).unwrap();
        Q::from_rotation_z(-nova_server::world::meridian(b, self.core.ut())) * V3::from_array(k.position)
    }

    /// How far its lowest collider point is above `Terrain::height`.
    fn clearance(&self, v: u32) -> f64 {
        let vessel = &self.core.world().vessels[&v];
        let k = vessel.kinematics;
        let b = self.core.bodies().bodies().iter().find(|b| b.id.0 == k.body).unwrap();
        let terrain = self.terrain(k.body);
        let back = Q::from_rotation_z(-nova_server::world::meridian(b, self.core.ut()));
        let quat = |q: [f64; 4]| Q::from_xyzw(q[0], q[1], q[2], q[3]).normalize();
        let mut lowest = f64::INFINITY;
        for p in &vessel.parts {
            let pose = nova_server::world::relative_pose(vessel, p.id).unwrap();
            for shape in p.def().unwrap().colliders(nova_server::aero::shape_key(p)) {
                for x in &shape.vertices {
                    let in_root = V3::from_array(pose.offset) + quat(pose.rotation) * V3::new(x[0], x[2], x[1]);
                    let at = back * (V3::from_array(k.position) + quat(k.rotation) * in_root);
                    lowest = lowest.min(at.length() - b.radius - surface_height(&terrain, at.normalize()));
                }
            }
        }
        lowest
    }

    /// `v` set moving over the ground at `velocity` (east, north, up) at
    /// `height_m` above it.
    fn set_flying(&mut self, v: u32, lat: f64, lon: f64, height_m: f64, velocity: [f64; 3]) {
        let k = self.kinematics(v);
        let b = self.core.bodies().bodies().iter().find(|b| b.id.0 == k.body).unwrap().clone();
        let dir = V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
        let height = surface_height(&self.terrain(k.body), dir) + height_m;
        let turn = Q::from_rotation_z(nova_server::world::meridian(&b, self.core.ut()));
        let up = turn * dir;
        let east = V3::Z.cross(up).normalize();
        let north = up.cross(east);
        let at = up * (b.radius + height);
        let spin = V3::new(0.0, 0.0, nova_server::world::spin(&b));
        let u = spin.cross(at) + east * velocity[0] + north * velocity[1] + up * velocity[2];
        let q = Q::from_rotation_arc(V3::Z, up);
        self.core.set_motion_for_test(
            v,
            Kinematics { position: at.to_array(), velocity: u.to_array(), rotation: [q.x, q.y, q.z, q.w], angular_velocity: spin.to_array(), situation: Situation::Flying, ..k },
        );
    }
}

/// Somewhere level near a place: the least of the ground's slope over some
/// metres, looking about it.
fn level(t: &Terrain, lat: f64, lon: f64) -> (f64, f64) {
    let r = t.planet().radius_m;
    let at = |lat: f64, lon: f64| t.height([lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()]);
    let mut best = (f64::INFINITY, lat, lon);
    for i in 0..30 {
        for j in 0..30 {
            let (a, o) = (lat + i as f64 * 15.0 / r, lon + j as f64 * 15.0 / r);
            let h = at(a, o);
            let d = 3.0 / r;
            let worst = [(d, 0.0), (-d, 0.0), (0.0, d), (0.0, -d)].iter().map(|(x, y)| (at(a + x, o + y) - h).abs()).fold(0.0, f64::max);
            if h > 1.0 && worst < best.0 {
                best = (worst, a, o);
            }
        }
    }
    (best.1, best.2)
}

/// Architecture §5.10 on Nova's own planets: a vessel let down a few metres
/// comes to rest with its lowest point on the crate's ground, on each of
/// them. (Between two vertices the ground collided with is a flat of a
/// metre or two, so level places are looked for.)
#[test]
fn a_vessel_comes_to_rest_on_generated_ground() {
    for (name, lat, lon) in [("Kerbin", 0.1, -1.2), ("Mun", 0.3, 0.7), ("Duna", -0.4, 2.0)] {
        let mut rig = Rig::new(&format!("rest-{name}"), 0);
        let body = rig.body(name).id.0;
        let (lat, lon) = level(&rig.terrain(body), lat, lon);
        let v = rig.landed("dart", body, lat, lon);
        rig.tick();
        rig.set_flying(v, lat, lon, 8.0, [0.0, 0.0, -1.0]);
        for _ in 0..1500 {
            rig.tick();
        }
        assert!(rig.core.physics().holds(v), "{name}: in the physics");
        let before = rig.fixed(v);
        for _ in 0..50 {
            rig.tick();
        }
        let c = rig.clearance(v);
        println!("{name}: lowest point {c:.4} m above Terrain::height, moved {:.6} m in the last second", (rig.fixed(v) - before).length());
        assert!(rig.core.world().vessels[&v].landed(), "{name}: on the ground");
        assert!((rig.fixed(v) - before).length() < 0.01, "{name}: at rest");
        assert!(c.abs() < 0.05, "{name}: its lowest point is {c} m above the ground");
    }
}

/// D33 with made ground: through a launch, a flight, a descent and a load
/// KSP is asked for nothing (every output is checked, [`Rig::feed`]), what
/// it sends is not taken, and its word that a vessel is below its ground
/// destroys nothing.
#[test]
fn no_terrain_is_asked_of_ksp() {
    let mut rig = Rig::new("asks-nothing", 0);
    let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
    for _ in 0..50 {
        rig.tick();
    }
    assert!(rig.core.physics().holds(v) && rig.core.world().vessels[&v].landed(), "it stands on its pad");
    assert!(rig.core.physics().terrain_quads_held() > 0);
    rig.set_flying(v, 0.0, 1.0, 400.0, [80.0, 0.0, -30.0]);
    for _ in 0..100 {
        rig.tick();
        assert!(rig.core.physics().holds(v), "it flies on, waiting for no ground");
    }
    assert!(rig.core.world().terrain.is_empty(), "made ground is not the world's to save");
    rig.command(cp::command::Op::BelowTerrain(cp::BelowTerrain { vessel: v }));
    assert!(rig.core.world().vessels.contains_key(&v), "the server's ground is the server's to judge by");
    rig.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
    rig.command(cp::command::Op::Quickload(cp::Quickload::default()));
    rig.tick();
    assert!(rig.core.physics().holds(v), "loaded, it flies on at once");
}

/// The same flight gives the same bytes, whatever the number of workers.
#[test]
fn the_same_flight_twice_is_the_same_bytes() {
    let fly = |name: &str, workers: usize| {
        let mut rig = Rig::new(name, workers);
        let mun = rig.body("Mun").id.0;
        let v = rig.landed("dart", mun, 0.2, 0.4);
        rig.tick();
        rig.set_flying(v, 0.2, 0.4, 60.0, [90.0, 40.0, -25.0]);
        for _ in 0..400 {
            let out = rig.tick();
            rig.transcript.push(format!("{:?} {:?} {:?}", out.control, out.realtime, rig.core.world().vessels.values().map(|v| v.kinematics).collect::<Vec<_>>()));
        }
        rig.transcript
    };
    let one = fly("same-a", 1);
    for (name, workers) in [("same-b", 1), ("same-c", 7)] {
        let again = fly(name, workers);
        assert_eq!(one.iter().zip(&again).position(|(a, b)| a != b), None, "{workers} workers");
    }
}

/// A landed vessel saved and loaded, by this server or a new one, stands
/// where it stood, in the physics from the first tick.
#[test]
fn a_landed_vessel_loaded_stands_where_it_stood() {
    let dir = data_dir("loaded");
    let mut rig = Rig::open(dir.clone(), 0);
    let mun = rig.body("Mun").id.0;
    let (lat, lon) = level(&rig.terrain(mun), 0.3, 0.7);
    let v = rig.landed("dart", mun, lat, lon);
    for _ in 0..1500 {
        rig.tick();
    }
    assert!(rig.core.world().vessels[&v].landed());
    let stood = rig.fixed(v);
    rig.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
    let check = |rig: &mut Rig, who: &str| {
        rig.command(cp::command::Op::Quickload(cp::Quickload::default()));
        rig.tick();
        assert!(rig.core.physics().holds(v), "{who}: its ground is made at once");
        for _ in 0..200 {
            rig.tick();
            assert!(rig.core.world().vessels[&v].landed(), "{who}: it stays on the ground");
        }
        let moved = (rig.fixed(v) - stood).length();
        println!("{who}: moved {:.6} m in 4 s after the load", moved);
        assert!(moved < 0.005, "{who}: it moved {moved} m");
    };
    check(&mut rig, "the same server");
    for _ in 0..50 {
        rig.tick();
    }
    let mut other = Rig::open(dir.clone(), 0);
    check(&mut other, "a new server");
}

/// A fast vessel over ground that was not made in time does not fall
/// through it: at each tick it is above the ground, or it is gone, having
/// struck it. Level and steep, faster than ground can be made.
#[test]
fn a_fast_vessel_does_not_fall_through_what_is_not_made() {
    for (i, velocity) in [[2500.0, 0.0, -150.0], [900.0, 900.0, -400.0], [0.0, 50.0, -3000.0], [600.0, 0.0, -20.0]].into_iter().enumerate() {
        let mut rig = Rig::new(&format!("fast-{i}"), 0);
        let mun = rig.body("Mun").id.0;
        let v = rig.landed("dart", mun, 0.5, -2.0);
        rig.tick();
        rig.set_flying(v, 0.5, -2.0 + i as f64 * 0.1, 120.0, velocity);
        let whole = rig.core.world().vessels[&v].parts.len();
        let mut waited = 0;
        for _ in 0..400 {
            rig.tick();
            waited += rig.core.physics().waiting(v) as u32;
            for id in rig.core.world().vessels.keys() {
                let at = rig.fixed(*id);
                let height = at.length() - 200_000.0 - surface_height(&rig.terrain(mun), at.normalize());
                // (The root's height: no more than the dart's length below
                // what of it is still above the ground.)
                assert!(height > -8.0, "{velocity:?}: vessel {id}'s root is {height} m above the ground");
            }
        }
        let left: usize = rig.core.world().vessels.values().map(|x| x.parts.len()).sum();
        println!("{velocity:?}: waited {waited} ticks, {left} parts of {whole} left");
        assert!(left < whole, "{velocity:?}: it struck the ground");
    }
}

/// A vessel on rails meets the ground there is: one whose orbit cuts a
/// mountain ends where it does and was foretold to; one that passes over a
/// basin below the body's radius does not end at the radius.
#[test]
fn a_vessel_on_rails_meets_the_ground_and_not_the_radius() {
    let mut rig = Rig::new("rails", 0);
    let mun = rig.body("Mun");
    let terrain = rig.terrain(mun.id.0);
    // Straight down over many places: the ground's height decides.
    let (mut above, mut below) = (0, 0);
    let mut expected = Vec::new();
    let turn = Q::from_rotation_z(nova_server::world::meridian(&mun, rig.core.ut()));
    for i in 0..12 {
        let (lat, lon) = (0.9 - 0.15 * i as f64, i as f64 * 2.4);
        let dir = V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
        let at = turn * dir * (mun.radius + 30_000.0);
        let east = V3::Z.cross(at).normalize();
        let el = nova_server::orbit::from_state(mun.mu, at.to_array(), (east * 60.0 - at.normalize() * 300.0).to_array(), rig.core.ut()).unwrap();
        let hit = meets_ground(&terrain, &mun, &el, rig.core.ut(), rig.core.ut() + 400.0, 512).expect("it comes down");
        // Where it is then is on the ground.
        let p = V3::from_array(nova_server::orbit::state_at(mun.mu, &el, hit).unwrap().0);
        let fixed = Q::from_rotation_z(-nova_server::world::meridian(&mun, hit)) * p;
        let h = surface_height(&terrain, fixed.normalize());
        assert!((fixed.length() - mun.radius - h).abs() < 1.0, "at {hit}: {} m, the ground {h} m", fixed.length() - mun.radius);
        if h > 50.0 {
            above += 1;
        }
        if h < -50.0 {
            below += 1;
        }
        expected.push((rig.in_orbit(mun.id.0, el), hit));
    }
    assert!(above > 0 && below > 0, "ground on both sides of the radius: {above} and {below}");
    while rig.core.ut() < 400.0 {
        rig.tick();
        for (v, hit) in &expected {
            let there = rig.core.world().vessels.contains_key(v);
            assert_eq!(there, rig.core.ut() < *hit, "vessel {v} at {} meets the ground at {hit}", rig.core.ut());
        }
        if rig.core.world().vessels.is_empty() {
            break;
        }
    }
    assert!(rig.core.world().vessels.is_empty());
}

fn flat(height: fn(&Planet) -> f64) -> impl Fn(&Planet) -> Planet {
    move |p: &Planet| Planet { max_relief_m: height(p).abs() + 100.0, surface: LEVEL, ..p.clone() }
}

const LEVEL: fn(&Planet, [f64; 3], &mut nova_terrain::math::Detail) -> Surface = |p, _, _| Surface { height_m: p.max_relief_m - 100.0, material: [1.0; nova_terrain::MATERIALS], zone: 0 };

/// A body's ground is replaced in one place, while a vessel stands on it
/// (`Physics::set_terrain`): there is ground under it at every tick, and it
/// comes to stand on the new. What the change did not reach is left as it
/// was.
#[test]
fn ground_replaced_under_a_vessel_is_there_at_the_next_step() {
    let mut rig = Rig::new("replaced", 0);
    let mun = rig.body("Mun").id.0;
    let planet = rig.terrain(mun).planet().clone();
    let at = |h: f64| {
        let f: fn(&Planet) -> f64 = if h == 50.0 { |_| 50.0 } else { |_| 48.0 };
        Arc::new(Terrain::new(flat(f)(&planet), Vec::new()))
    };
    rig.core.set_terrain(mun, at(50.0), None);
    let v = rig.landed("dart", mun, 0.0, 0.3);
    for _ in 0..500 {
        rig.tick();
    }
    let (held, stood) = (rig.core.physics().terrain_quads_held(), rig.fixed(v));
    // Far from it: nothing changes.
    rig.core.set_terrain(mun, at(50.0), Some((-stood.normalize(), 30.0)));
    rig.tick();
    assert!((rig.fixed(v) - stood).length() < 1e-3);
    rig.core.set_terrain(mun, at(48.0), Some((stood.normalize(), 5_000.0)));
    for _ in 0..500 {
        rig.tick();
        assert!(rig.core.physics().holds(v), "never without ground");
    }
    assert!(rig.core.physics().terrain_quads_held() >= held);
    assert!(rig.core.world().vessels[&v].landed());
    let drop = stood.length() - rig.fixed(v).length();
    assert!((1.5..2.5).contains(&drop), "two metres down onto the new ground: {drop} m");
}

/// `v`'s height above the ground under its root.
fn height(rig: &Rig, v: u32) -> f64 {
    let b = rig.kinematics(v).body;
    let radius = rig.core.bodies().bodies().iter().find(|x| x.id.0 == b).unwrap().radius;
    let at = rig.fixed(v);
    at.length() - radius - surface_height(&rig.terrain(b), at.normalize())
}

/// Ground has no thickness, and a part thinner than a step's fall can be
/// above it at one step and wholly below it at the next: it has struck the
/// ground all the same. Whatever the speed and wherever in the step it
/// meets it, what is left of it is on the ground.
#[test]
fn a_thin_part_does_not_fall_through() {
    let mut rig = Rig::new("thin", 0);
    let mun = rig.body("Mun").id.0;
    let (lat, lon) = level(&rig.terrain(mun), 0.3, 0.7);
    let mut through = Vec::new();
    for speed in [10.0, 20.0, 30.0, 40.0, 45.0, 49.0] {
        for i in 0..8 {
            let v = rig.landed("probe", mun, lat, lon);
            rig.tick();
            let start = 3.0 + speed * 0.02 * i as f64 / 8.0;
            rig.set_flying(v, lat, lon, start, [0.0, 0.0, -speed]);
            for _ in 0..150 {
                rig.tick();
            }
            for id in rig.core.world().vessels.keys().copied().collect::<Vec<_>>() {
                let h = height(&rig, id);
                if h < -1.0 {
                    through.push((speed, i, h));
                }
            }
            rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        }
    }
    assert!(through.is_empty(), "fell through (speed, start, height at the end): {through:?}");
}

/// Ground raised over a vessel leaves nothing under it: it does not fall
/// to the middle of the planet, whether it stood there or flew.
#[test]
fn a_vessel_left_under_raised_ground_does_not_fall_for_ever() {
    for flying in [false, true] {
        let mut rig = Rig::new(&format!("raised-{flying}"), 0);
        let mun = rig.body("Mun").id.0;
        let planet = rig.terrain(mun).planet().clone();
        rig.core.set_terrain(mun, Arc::new(Terrain::new(flat(|_| 50.0)(&planet), Vec::new())), None);
        let v = rig.landed("dart", mun, 0.0, 0.3);
        for _ in 0..200 {
            rig.tick();
        }
        if flying {
            rig.set_flying(v, 0.0, 0.3, 30.0, [0.0, 0.0, 0.0]);
        }
        rig.core.set_terrain(mun, Arc::new(Terrain::new(flat(|_| 150.0)(&planet), Vec::new())), None);
        for _ in 0..600 {
            rig.tick();
        }
        for id in rig.core.world().vessels.keys() {
            assert!(height(&rig, *id) > -1.0, "flying {flying}: vessel {id} is at {} m", height(&rig, *id));
        }
    }
}

/// Somewhere near a place that slopes by `wanted` degrees, or up to ten
/// more.
fn sloping(t: &Terrain, lat: f64, lon: f64, wanted: f64) -> (f64, f64) {
    let r = t.planet().radius_m;
    let at = |lat: f64, lon: f64| t.height([lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()]);
    let slope = |a: f64, o: f64| ((at(a + 5.0 / r, o) - at(a - 5.0 / r, o)) / 10.0).hypot((at(a, o + 5.0 / r) - at(a, o - 5.0 / r)) / 10.0).atan().to_degrees();
    (0..20_000)
        .map(|i| (lat + (i / 141) as f64 * 200.0 / r, lon + (i % 141) as f64 * 200.0 / r))
        .find(|&(a, o)| (wanted..wanted + 10.0).contains(&slope(a, o)))
        .unwrap_or_else(|| panic!("no slope of {wanted} degrees"))
}

/// `other` beside `v` in the physics, `apart` m away along the ground (or
/// up, `on_top`), at the same motion and attitude.
fn set_beside(rig: &mut Rig, other: u32, v: u32, apart: f64, on_top: bool) {
    let k = rig.kinematics(v);
    let at = V3::from_array(k.position);
    let along = if on_top { at.normalize() } else { V3::Z.cross(at).normalize() };
    rig.core.set_motion_for_test(other, Kinematics { position: (at + along * apart).to_array(), ..k });
}

/// Two that touch each other are held by nothing: they do not go through
/// the ground together, as two pieces of a break-up might.
#[test]
fn two_thin_parts_touching_do_not_fall_through_together() {
    let mut rig = Rig::new("thin-pair", 0);
    let mun = rig.body("Mun").id.0;
    let (lat, lon) = level(&rig.terrain(mun), 0.3, 0.7);
    let mut through = Vec::new();
    for speed in [40.0, 45.0, 49.0] {
        for apart in [0.60, 0.62] {
            for i in 0..6 {
                let v = rig.landed("probe", mun, lat, lon);
                let other = rig.landed("probe", mun, lat, lon + 1e-4);
                rig.tick();
                rig.set_flying(v, lat, lon, 3.0 + speed * 0.02 * i as f64 / 6.0, [0.0, 0.0, -speed]);
                set_beside(&mut rig, other, v, apart, false);
                for _ in 0..300 {
                    rig.tick();
                }
                for id in rig.core.world().vessels.keys() {
                    let h = height(&rig, *id);
                    if h < -1.0 {
                        through.push((speed, apart, i, h));
                    }
                }
                rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
            }
        }
    }
    assert!(through.is_empty(), "fell through (speed, apart, start, height at the end): {through:?}");
}

/// A vessel that stands on another and not on the ground is on neither side
/// of it by that: both stay, on the level and on a slope.
#[test]
fn a_vessel_resting_on_another_stays() {
    let mut rig = Rig::new("stacked", 0);
    let mun = rig.body("Mun").id.0;
    let planet = rig.terrain(mun).planet().clone();
    // Even ground, on which one stands on the other: a slope of 8 degrees
    // at the equator, going up to the north.
    const SLOPE: fn(&Planet, [f64; 3], &mut nova_terrain::math::Detail) -> Surface =
        |p, d, _| Surface { height_m: 500.0 + 200.0 * (d[2] * p.radius_m * 0.14 / 200.0).sin(), material: [1.0; nova_terrain::MATERIALS], zone: 0 };
    let (lat, lon) = (0.0, 0.3);
    for (what, surface) in [("level", LEVEL), ("slope", SLOPE)] {
        rig.core.set_terrain(mun, Arc::new(Terrain::new(Planet { max_relief_m: 1_000.0, surface, ..planet.clone() }, Vec::new())), None);
        let v = rig.landed("probe", mun, lat, lon);
        let other = rig.landed("probe", mun, lat, lon + 1e-4);
        rig.tick();
        rig.set_flying(v, lat, lon, 0.3, [0.0, 0.0, 0.0]);
        set_beside(&mut rig, other, v, 0.42, true);
        let mut on_top = 0;
        for _ in 0..1000 {
            rig.tick();
            assert_eq!(rig.core.world().vessels.len(), 2, "{what}: both stay");
            on_top += (height(&rig, other) - height(&rig, v) > 0.35) as u32;
        }
        println!("{what}: one on the other for {on_top} ticks of 1000");
        assert!(on_top > 900, "{what}: it rested on the other ({on_top} ticks)");
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
    }
}

/// What is on the ground, however it lies, is never taken for something
/// under it: stood up, tipped over, on a steep slope, on the sea.
#[test]
fn a_vessel_on_the_ground_is_not_taken_for_one_under_it() {
    let mut rig = Rig::new("not-under", 0);
    let (mun, kerbin) = (rig.body("Mun").id.0, rig.body("Kerbin").id.0);
    let t = rig.terrain(mun);
    let flat_at = level(&t, 0.3, 0.7);
    let k = rig.terrain(kerbin);
    let sea = (0..2000)
        .map(|i| (0.3 * (i as f64 * 0.7).sin(), i as f64 * 2.399963))
        .find(|&(lat, lon): &(f64, f64)| k.height([lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()]) < -100.0)
        .expect("a sea");
    for (what, craft, body, (lat, lon), tipped) in [
        ("stood", "dart", mun, flat_at, false),
        ("tipped", "dart", mun, flat_at, true),
        ("thin", "probe", mun, flat_at, true),
        ("slope", "dart", mun, sloping(&t, 0.3, 0.7, 25.0), true),
        ("slope, thin", "probe", mun, sloping(&t, 0.3, 0.7, 25.0), false),
        ("sea", "dart", kerbin, sea, true),
        ("sea, thin", "probe", kerbin, sea, false),
    ] {
        let v = rig.landed(craft, body, lat, lon);
        rig.tick();
        rig.set_flying(v, lat, lon, 3.0, [0.0, 0.0, 0.0]);
        if tipped {
            let mut k = rig.kinematics(v);
            let q = Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]) * Q::from_rotation_x(1.4);
            k.rotation = [q.x, q.y, q.z, q.w];
            rig.core.set_motion_for_test(v, k);
        }
        let whole = rig.core.world().vessels[&v].parts.len();
        for _ in 0..1000 {
            rig.tick();
        }
        let left = rig.core.world().vessels.get(&v).map_or(0, |x| x.parts.len());
        assert_eq!(left, whole, "{what}: parts left");
        println!("{what}: {:?} at {:.2} m", rig.kinematics(v).situation, height(&rig, v));
        if body == kerbin {
            assert_eq!(rig.kinematics(v).situation, Situation::Splashed, "{what}");
        }
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
    }
}

/// A craft on KSP's scenery of its pad stands there as on any ground.
#[test]
fn a_craft_on_ksps_scenery_stays() {
    for offset in [0.0, -0.3] {
        let mut rig = Rig::new(&format!("scenery{offset}"), 0);
        let v = rig.command(cp::command::Op::Launch(cp::Launch { craft: "dart".into(), ..Default::default() }));
        rig.tick();
        let site = rig.core.catalog().site("LaunchPad").unwrap().clone();
        let body = rig.body("Kerbin");
        // A 10 m square slab at the site, as KSP might send its pad.
        let (lat, lon) = (site.latitude, site.longitude);
        let up = V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
        let east = V3::new(-lon.sin(), lon.cos(), 0.0);
        let north = up.cross(east);
        let mut vertices = Vec::new();
        for depth in [2.0, 0.0] {
            for e in [-5.0, 5.0] {
                for n in [-5.0, 5.0] {
                    let p = up * (body.radius + site.altitude + offset - depth) + east * e + north * n;
                    vertices.push(cp::Vec3d { x: p.x, y: p.y, z: p.z });
                }
            }
        }
        let quads: [[u32; 4]; 6] = [[4, 6, 7, 5], [0, 1, 3, 2], [2, 3, 7, 6], [0, 4, 5, 1], [1, 5, 7, 3], [0, 2, 6, 4]];
        let triangles: Vec<u32> = quads.iter().flat_map(|[a, b, c, d]| [*a, *b, *c, *a, *c, *d]).collect();
        rig.command(cp::command::Op::Scenery(cp::Scenery { site: site.name.clone(), vertices, triangles, facilities: String::new() }));
        for _ in 0..1000 {
            rig.tick();
        }
        assert_eq!(rig.core.world().vessels.get(&v).map_or(0, |x| x.parts.len()), 9, "{offset}");
        assert!(rig.core.world().vessels[&v].landed());
    }
}

/// When a vessel on `el` first meets the ground after `from`, looked for
/// every 0.05 s, and how deep it then goes within the next seconds.
fn truth(t: &Terrain, b: &nova_sim::Body, el: &nova_sim::OrbitalElements, from: f64, to: f64) -> Option<(f64, f64)> {
    let h = |at: f64| {
        let p = V3::from_array(nova_server::orbit::state_at(b.mu, el, at).unwrap().0);
        if p.length() > b.radius + b.surface.highest_m {
            return f64::INFINITY;
        }
        p.length() - b.radius - surface_height(t, Q::from_rotation_z(-nova_server::world::meridian(b, at)) * p.normalize())
    };
    let n = ((to - from) / 0.05) as usize;
    let first = (0..n).map(|i| from + i as f64 * 0.05).find(|&at| h(at) <= 0.0)?;
    let deepest = (0..40).map(|i| h(first + i as f64 * 0.05)).fold(0.0, f64::min);
    Some((first, -deepest))
}

/// A low pass is short beside the orbit it belongs to: the looks go where
/// the ground is, and the mountain in the way is foretold, for an orbit
/// that comes down from far out and for one that comes from outside.
#[test]
fn a_low_pass_is_foretold_its_mountain() {
    let mut rig = Rig::new("low-pass", 0);
    let mun = rig.body("Mun");
    let t = rig.terrain(mun.id.0);
    let (mut met, mut clear, mut missed) = ([0, 0], [0, 0], Vec::new());
    for i in 0..120 {
        let flyby = i % 2;
        let pe = mun.radius - 200.0 + 25.0 * i as f64;
        let e = if flyby == 1 { [1.8, 1.1][i / 2 % 2] } else { 1.0 - 2.0 * pe / (pe + mun.radius + 800_000.0) };
        let a = pe / (1.0 - e);
        let n = (mun.mu / a.abs().powi(3)).sqrt();
        // Periapsis 3000 s from now.
        let at_pe = rig.core.ut() + 3_000.0;
        let el = nova_sim::OrbitalElements { semi_major_axis: a, eccentricity: e, inclination: 0.1 * i as f64, lan: 0.7 * i as f64, arg_periapsis: 1.3 * i as f64, mean_anomaly_at_epoch: -n * 3_000.0, epoch: rig.core.ut() };
        let Some((at, deep)) = truth(&t, &mun, &el, at_pe - 300.0, at_pe + 300.0) else {
            clear[flyby] += 1;
            continue;
        };
        if deep < 50.0 {
            continue;
        }
        met[flyby] += 1;
        let v = rig.in_orbit(mun.id.0, el);
        rig.tick();
        let last = *rig.core.world().vessels[&v].trajectory.patches.last().unwrap();
        if last.end_kind != nova_server::trajectory::PatchEnd::Impact || (last.end - at).abs() > 0.5 {
            missed.push((i, at, deep, last.end, last.end_kind));
        }
    }
    println!("met {met:?}, clear {clear:?}");
    assert!(met.iter().all(|n| *n >= 3), "{met:?}");
    assert!(missed.is_empty(), "(case, meets it at, how deep, foretold end): {missed:?}");
}

/// New ground, new ends: what was foretold of the ground there was goes
/// with it, both ways.
#[test]
fn new_ground_is_foretold_anew() {
    use nova_server::trajectory::PatchEnd;
    let mut rig = Rig::new("foretold-anew", 0);
    let mun = rig.body("Mun");
    let planet = rig.terrain(mun.id.0).planet().clone();
    let low = Arc::new(Terrain::new(flat(|_| 50.0)(&planet), Vec::new()));
    let high = Arc::new(Terrain::new(flat(|_| 3_000.0)(&planet), Vec::new()));
    rig.core.set_terrain(mun.id.0, low.clone(), None);
    let (pe, ap) = (mun.radius + 2_000.0, mun.radius + 50_000.0);
    let a = 0.5 * (pe + ap);
    let el = nova_sim::OrbitalElements { semi_major_axis: a, eccentricity: (ap - pe) / (ap + pe), inclination: 0.3, lan: 0.0, arg_periapsis: 0.0, mean_anomaly_at_epoch: std::f64::consts::PI, epoch: rig.core.ut() };
    let v = rig.in_orbit(mun.id.0, el);
    rig.tick();
    let end = |rig: &Rig| rig.core.world().vessels[&v].trajectory.patches[0].end_kind;
    let first = rig.core.world().vessels[&v].trajectory.clone();
    assert_ne!(end(&rig), PatchEnd::Impact);
    rig.core.set_terrain(mun.id.0, high, None);
    rig.tick();
    assert_eq!(end(&rig), PatchEnd::Impact, "a plain higher than its periapsis");
    rig.core.set_terrain(mun.id.0, low, None);
    rig.tick();
    assert_eq!(rig.core.world().vessels[&v].trajectory, first, "as it was foretold before");
}

/// A real server started with `--terrain nova`: a launch, a flight and a
/// revert, the client asked for no ground.
#[test]
fn a_real_server_makes_its_ground() {
    let server = common::TestServer::start(&["--terrain", "nova"]);
    let mut c = server.client();
    c.new_game().unwrap();
    let v = c.launch("dart").unwrap();
    c.run_for(1.0).unwrap();
    let pad = c.altitude(c.active().unwrap());
    c.throttle = 1.0;
    c.stage().unwrap();
    c.run_for(4.0).unwrap();
    assert!(c.altitude(c.active().unwrap()) > pad + 5.0, "it flies");
    c.revert_to_launch().unwrap();
    c.throttle = 0.0;
    c.run_for(1.0).unwrap();
    assert_eq!(c.active_vessel, v);
    assert!((c.altitude(c.active().unwrap()) - pad).abs() < 0.01, "on its pad again");
    assert!(c.terrain_wanted.is_empty(), "{:?}", c.terrain_wanted);
}

/// This thread's time on a processor, ms (Linux).
fn on_cpu_ms() -> f64 {
    std::fs::read_to_string("/proc/thread-self/schedstat").ok().and_then(|s| s.split(' ').next()?.parse::<f64>().ok()).map_or(f64::NAN, |ns| ns / 1e6)
}

/// How long ticks take while ground is made, at their real pace of 20 ms
/// (what is made behind them has that long too): a landing, and fast low passes
/// flown from many places until each strikes a hill
/// (`cargo test --release --test generated_ground -- --ignored --nocapture`;
/// WORKERS=0,8 for the numbers of workers).
#[test]
#[ignore = "a measurement, for a release build"]
fn how_long_a_tick_takes() {
    let workers: Vec<usize> = std::env::var("WORKERS").map_or(vec![0, 8, 4, 1], |w| w.split(',').map(|x| x.parse().unwrap()).collect());
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
    let show = |mut all: Vec<f64>| {
        all.sort_by(f64::total_cmp);
        let n = all.len();
        if n == 0 {
            return "none".to_string();
        }
        format!("{n}: median {:.1}, 99 % {:.1}, longest {:.1} ms", all[n / 2], all[n * 99 / 100], all[n - 1])
    };
    // The pieces of it, on one thread.
    for (name, body) in [("Kerbin", 1u32), ("Mun", 2), ("Duna", 6)] {
        let terrain = Arc::new(Terrain::new(nova_terrain::recipe::by_name(name).unwrap(), Vec::new()));
        let level = u32::from(terrain.planet().max_level);
        let made = nova_server::made_ground::MadeGround::new(terrain);
        let pool = nova_server::pool::Pool::new(1);
        let mut world = nova_physics::World::new(nova_physics::Params::default());
        let (mut mesh, mut collider) = (Vec::new(), Vec::new());
        for i in 0..40u32 {
            let key = nova_server::ground::QuadKey { face: i % 6, level, x: (i * 997) % (1 << level), y: (i * 5381) % (1 << level) };
            let t = std::time::Instant::now();
            let (v, tri) = made.meshes(&[key], &pool).pop().unwrap();
            mesh.push(ms(t));
            let t = std::time::Instant::now();
            world.add_terrain(i.into(), v, tri);
            collider.push(ms(t));
        }
        println!("{name} (body {body}), one patch on one thread: mesh {}; collider {}", show(mesh), show(collider));
    }
    for workers in workers {
        for (what, body, height, velocity, places) in [
            ("landing", "Mun", 300.0, [15.0, 0.0, -20.0], 1),
            ("low pass", "Mun", 100.0, [560.0, 0.0, 5.0], 4),
            ("low pass", "Kerbin", 100.0, [300.0, 0.0, 5.0], 1),
            ("low pass", "Duna", 100.0, [800.0, 0.0, 5.0], 4),
        ] {
            let (mut making, mut not, mut entry, mut most) = (Vec::new(), Vec::new(), Vec::new(), 0);
            let (mut waited, mut made, mut cpu) = (0, 0, Vec::new());
            for place in 0..places {
                let (lat, lon) = (0.02 + 0.05 * place as f64, 0.4 + place as f64);
                let mut rig = Rig::new(&format!("time-{workers}"), workers);
                let b = rig.body(body).id.0;
                let v = rig.landed("dart", b, lat, lon);
                let t = std::time::Instant::now();
                rig.tick();
                entry.push(ms(t));
                rig.set_flying(v, lat, lon, height, velocity);
                rig.tick();
                for _ in 0..500 {
                    let before = rig.core.physics().patches_made();
                    let whole = rig.core.world().vessels.values().map(|v| v.parts.len()).collect::<Vec<_>>();
                    let (t, c) = (std::time::Instant::now(), on_cpu_ms());
                    rig.tick();
                    let took = ms(t);
                    let n = rig.core.physics().patches_made() - before;
                    made += n;
                    most = most.max(n);
                    if took > 20.0 {
                        let left = rig.core.world().vessels.values().map(|v| v.parts.len()).collect::<Vec<_>>();
                        println!("  over 20 ms: {took:.0} ms with {n} patches, {:.1} ms its own; vessels' parts {whole:?}, then {left:?}", on_cpu_ms() - c);
                    }
                    if n > 0 {
                        cpu.push(on_cpu_ms() - c);
                    }
                    if n > 0 { &mut making } else { &mut not }.push(took);
                    std::thread::sleep(std::time::Duration::from_millis(20).saturating_sub(t.elapsed()));
                    waited += rig.core.physics().waiting(v) as u32;
                    if rig.core.world().vessels.get(&v).is_none_or(|v| v.parts.len() < 9) && what != "landing" {
                        break;
                    }
                }
            }
            println!("{workers} workers, {body} {what}: ticks making ground {}; of its own thread {}; others {}; entry {}; {made} patches, at most {most} a tick; waited {waited} ticks", show(making), show(cpu), show(not), show(entry));
        }
    }
}
