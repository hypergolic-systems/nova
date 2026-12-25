//! A core in process on ground it makes itself (`nova_server::made_ground`),
//! with a client that sends it none.

use std::path::PathBuf;
use std::sync::Arc;

use nova_physics::{Q, V3};
use nova_proto::control as cp;
use nova_server::catalog::Catalog;
use nova_server::core::{Config, Core, Input, Output};
use nova_server::made_ground::surface_height;
use nova_server::world::{Kinematics, Situation};
use nova_terrain::{Planet, Surface, Terrain};

pub const KSP: u64 = 1;

pub struct Rig {
    pub core: Core,
    pub now: f64,
    pub next: u32,
    pub transcript: Vec<String>,
    /// Every list of the ground's changes the client was sent.
    pub lists: Vec<cp::TerrainEdits>,
}

pub fn data_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("nova-made-ground-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

impl Rig {
    pub fn new(name: &str, workers: usize) -> Rig {
        Rig::open(data_dir(name), workers)
    }

    pub fn open(data_dir: PathBuf, workers: usize) -> Rig {
        let mut rig = Rig::bare(data_dir, workers, true, true);
        rig.begin();
        rig
    }

    /// [`Rig::open`] in a system with Moho.
    pub fn with_moho(data_dir: PathBuf, workers: usize) -> Rig {
        let mut rig = Rig::bare(data_dir, workers, true, true);
        rig.command(cp::command::Op::ReportInstall(install_with_moho(Catalog::builtin())));
        rig.begin();
        rig
    }

    /// A new game, but over another server's quicksave: that is there to be
    /// loaded, and a new game would keep it aside.
    fn begin(&mut self) {
        if !self.core.data_dir().join("saves/quicksave.nvs").exists() {
            self.command(cp::command::Op::NewGame(cp::NewGame::default()));
        }
    }

    /// A server and its client in the main menu, with no game.
    pub fn bare(data_dir: PathBuf, workers: usize, dev: bool, nova_terrain: bool) -> Rig {
        Rig::of(data_dir, workers, dev, nova_terrain, Catalog::builtin().clone())
    }

    /// [`Rig::new`] on Nova's design for stock's parts, their geometry
    /// reported: what `pod-lander` is of.
    pub fn stock(name: &str) -> Rig {
        let catalog = Catalog::from_dirs(None, &[super::shipped_definitions(), super::extracted_definitions()]);
        let mut rig = Rig::of(data_dir(name), 0, true, true, catalog);
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
        rig.command(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::attitude_stock_report()));
        rig
    }

    fn of(data_dir: PathBuf, workers: usize, dev: bool, nova_terrain: bool, catalog: Catalog) -> Rig {
        let config = Config {
            data_dir,
            dev,
            dev_commands: dev,
            token: String::new(),
            build: "b".into(),
            instance: "i".into(),
            topics_url: String::new(),
            log_path: String::new(),
            journal: false,
            nova_terrain,
            rules: Default::default(),
        };
        let mut core = Core::with_catalog(config, catalog);
        core.set_sim_workers(workers);
        let mut rig = Rig { core, now: 0.0, next: 1, transcript: Vec::new(), lists: Vec::new() };
        rig.feed(Input::ControlOpened(KSP));
        let out = rig.control(cp::client_to_server::Kind::Hello(cp::Hello { protocol: cp::PROTOCOL, ..Default::default() }));
        let told = out.control.iter().find_map(|(_, m)| match &m.kind {
            Some(cp::server_to_client::Kind::Welcome(w)) => Some(w.made_ground.clone()),
            _ => None,
        });
        let made = nova_terrain::recipe::all().into_iter().filter(|_| nova_terrain);
        assert_eq!(told, Some(made.map(|p| p.name.to_string()).collect()), "the client is told whose ground is Nova's");
        rig
    }

    /// Every output is looked at: the server asks KSP for no ground it makes.
    pub fn feed(&mut self, input: Input) -> Output {
        self.now += 0.001;
        let out = self.core.handle(self.now, input);
        for (_, m) in &out.control {
            match &m.kind {
                Some(cp::server_to_client::Kind::TerrainWanted(_)) => panic!("KSP is asked for ground"),
                Some(cp::server_to_client::Kind::TerrainEdits(e)) => self.lists.push(e.clone()),
                _ => {}
            }
        }
        out
    }

    pub fn control(&mut self, kind: cp::client_to_server::Kind) -> Output {
        self.feed(Input::Control(KSP, cp::ClientToServer { kind: Some(kind) }))
    }

    pub fn command(&mut self, op: cp::command::Op) -> u32 {
        let r = self.ask(op);
        assert_eq!(r.status, cp::Status::Ok as i32, "{}", r.message);
        r.vessel
    }

    /// The answer to a command, whatever it is.
    pub fn ask(&mut self, op: cp::command::Op) -> cp::CommandResult {
        let id = self.next;
        self.next += 1;
        let out = self.control(cp::client_to_server::Kind::Command(cp::Command { id, op: Some(op) }));
        out.control
            .iter()
            .find_map(|(_, m)| match &m.kind {
                Some(cp::server_to_client::Kind::Result(r)) => Some(r.clone()),
                _ => None,
            })
            .expect("a result")
    }

    pub fn tick(&mut self) -> Output {
        self.feed(Input::Tick)
    }

    /// `craft` standing on the ground of `body`, in flight.
    pub fn landed(&mut self, craft: &str, body: u32, lat: f64, lon: f64) -> u32 {
        let place = cp::SurfacePlace { site: String::new(), body, latitude: lat, longitude: lon, altitude: 0.0 };
        let v = self.command(cp::command::Op::DevPlace(cp::DevPlace { craft: craft.into(), name: String::new(), place: Some(cp::dev_place::Place::Surface(place)), activate: true }));
        self.command(cp::command::Op::RequestScene(cp::RequestScene { scene: cp::Scene::Flight as i32 }));
        v
    }

    pub fn in_orbit(&mut self, body: u32, el: nova_sim::OrbitalElements) -> u32 {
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

    pub fn body(&self, name: &str) -> nova_sim::Body {
        self.core.bodies().bodies().iter().find(|b| b.name == name).unwrap_or_else(|| panic!("{name}")).clone()
    }

    pub fn terrain(&self, body: u32) -> Arc<Terrain> {
        self.core.physics().terrain(body).expect("made ground").clone()
    }

    pub fn kinematics(&self, v: u32) -> Kinematics {
        self.core.world().vessels[&v].kinematics
    }

    /// A vessel's root, body-fixed.
    pub fn fixed(&self, v: u32) -> V3 {
        let vessel = &self.core.world().vessels[&v];
        let k = vessel.rails_kinematics(self.core.bodies(), self.core.ut()).unwrap_or(vessel.kinematics);
        let b = self.core.bodies().bodies().iter().find(|b| b.id.0 == k.body).unwrap();
        Q::from_rotation_z(-nova_server::world::meridian(b, self.core.ut())) * V3::from_array(k.position)
    }

    /// How far its lowest collider point is above `Terrain::height`.
    pub fn clearance(&self, v: u32) -> f64 {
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
    pub fn set_flying(&mut self, v: u32, lat: f64, lon: f64, height_m: f64, velocity: [f64; 3]) {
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
pub fn level(t: &Terrain, lat: f64, lon: f64) -> (f64, f64) {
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

/// `v`'s height above the ground under its root.
pub fn height(rig: &Rig, v: u32) -> f64 {
    let b = rig.kinematics(v).body;
    let radius = rig.core.bodies().bodies().iter().find(|x| x.id.0 == b).unwrap().radius;
    let at = rig.fixed(v);
    at.length() - radius - surface_height(&rig.terrain(b), at.normalize())
}

/// A place in the Mun's cave: `x` metres along its tube from under the
/// skylight's middle (it is open from about -120 to 170 m), `off` metres to
/// the side of the tube's middle. Its direction, the height of the plain
/// over it and of the cave's floor under that, above the radius; and the
/// way along the tube.
pub struct InCave {
    pub dir: V3,
    pub plain_m: f64,
    pub floor_m: f64,
    pub along: V3,
}

pub fn in_cave(t: &Terrain, x: f64, off: f64) -> InCave {
    let r = t.planet().radius_m;
    let up = V3::from_array(t.volumes()[0].opening);
    let east = V3::Z.cross(up).normalize();
    let north = up.cross(east);
    let (s, c) = 86f64.to_radians().sin_cos();
    let along = north * c + east * s;
    let across = up.cross(along);
    // The tube winds (`nova_terrain::volume`).
    let y = 16.0 * (x / 62.0).sin() + 5.0 * (x / 21.0).sin() + off;
    let dir = (up * r + along * x + across * y).normalize();
    // The plain: beside the skylight, whose own height is the pit's floor.
    let beside = (up * r + across * 150.0).normalize();
    let plain_m = t.height(beside.to_array());
    let open = |h: f64| t.is_open((dir * (r + h)).to_array(), 0.0);
    let mut floor_m = plain_m - 45.0;
    assert!(open(floor_m), "there is a cave {x} m along");
    while open(floor_m) {
        floor_m -= 0.02;
    }
    InCave { dir, plain_m, floor_m, along }
}

/// The fixture's bodies and Moho, as stock has it and where KSP has it: with
/// the number that the fixture, which the server has until KSP reports, gives
/// another planet.
pub fn bodies_with_moho() -> nova_sim::Ephemeris {
    use nova_sim::fixtures::ids;
    let mut bodies = nova_sim::fixtures::kerbol_bodies();
    let last = nova_sim::BodyId(bodies.len() as u32);
    let mut moho = bodies.iter().find(|b| b.id == ids::MUN).unwrap().clone();
    bodies.iter_mut().find(|b| b.id == ids::DUNA).unwrap().id = last;
    moho.id = ids::DUNA;
    moho.name = "Moho".into();
    moho.parent = Some(ids::SUN);
    (moho.mu, moho.radius, moho.soi_radius) = (1.6860938e11, 250_000.0, 9_646_663.0);
    moho.rotation = nova_sim::BodyRotation { rotates: true, period_seconds: 1_210_000.0, ..Default::default() };
    moho.orbit = Some(nova_sim::OrbitalElements::circular(5_263_138_304.0));
    bodies.push(moho);
    nova_sim::Ephemeris::new(bodies)
}

/// What KSP reports where it has `catalog`'s parts and those bodies.
pub fn install_with_moho(catalog: &Catalog) -> cp::ReportInstall {
    use nova_server::catalog::{AttachNode, NodeKind};
    let v = |p: [f64; 3]| Some(cp::Vec3d { x: p[0], y: p[1], z: p[2] });
    let node = |n: &AttachNode| cp::AttachNode {
        id: n.id.clone(),
        kind: match n.kind {
            NodeKind::Stack => cp::NodeKind::Stack,
            NodeKind::Dock => cp::NodeKind::Dock,
            NodeKind::Surface => cp::NodeKind::Surface,
        } as i32,
        position: v(n.position),
        orientation: v(n.orientation),
        size: n.size,
    };
    cp::ReportInstall {
        parts: catalog
            .parts()
            .map(|p| cp::LoadedPart {
                name: p.name.clone(),
                attach_nodes: p.attach_nodes.iter().map(node).collect(),
                surface_node: p.surface_node.as_ref().map(node),
                ..Default::default()
            })
            .collect(),
        bodies: nova_scripted_client::ground::body_table(&bodies_with_moho()),
        launch_sites: vec![cp::LaunchSite { name: "LaunchPad".into(), body: 1, latitude: -0.0017, longitude: -1.3013, altitude: 70.0 }],
    }
}

/// A place in the Mohole, `x` and `y` metres from its axis (the x of
/// `nova_terrain`'s `planets::mohole`, and its y): the floor is what is first
/// met from `from_m` under the mouth, and `plain_m` the ground by the mouth.
pub fn in_mohole(t: &Terrain, x: f64, y: f64, from_m: f64) -> InCave {
    let r = t.planet().radius_m;
    let at = |x: f64, y: f64| V3::new(-x / r, -y / r, 1.0).normalize();
    let dir = at(x, y);
    let plain_m = t.height(at(0.0, 1.3 * t.volumes()[0].opening_m).to_array());
    let open = |h: f64| t.is_open((dir * (r + h)).to_array(), 0.0);
    let mut floor_m = plain_m - from_m;
    assert!(open(floor_m), "it is open {from_m} m under the mouth at {x}, {y}");
    while open(floor_m) {
        floor_m -= 0.02;
    }
    InCave { dir, plain_m, floor_m, along: -V3::X }
}

impl Rig {
    /// `v` set moving at `velocity` (along the tube, to its left, up) over
    /// the ground, its root `height_m` above the cave's floor at `at`.
    pub fn set_in_cave(&mut self, v: u32, at: &InCave, height_m: f64, velocity: [f64; 3]) {
        let k = self.kinematics(v);
        let b = self.core.bodies().bodies().iter().find(|b| b.id.0 == k.body).unwrap().clone();
        let turn = Q::from_rotation_z(nova_server::world::meridian(&b, self.core.ut()));
        let up = turn * at.dir;
        let along = turn * at.along;
        let position = up * (b.radius + at.floor_m + height_m);
        let spin = V3::new(0.0, 0.0, nova_server::world::spin(&b));
        let u = spin.cross(position) + along * velocity[0] + up.cross(along) * velocity[1] + up * velocity[2];
        let q = Q::from_rotation_arc(V3::Z, up);
        self.core.set_motion_for_test(
            v,
            Kinematics { position: position.to_array(), velocity: u.to_array(), rotation: [q.x, q.y, q.z, q.w], angular_velocity: spin.to_array(), situation: Situation::Flying, ..k },
        );
    }

    pub fn parts(&self, v: u32) -> usize {
        self.core.world().vessels.get(&v).map_or(0, |v| v.parts.len())
    }
}

/// A planet's surface 100 m below its highest, everywhere.
pub const LEVEL: fn(&Planet, [f64; 3], &mut nova_terrain::math::Detail) -> Surface = |p, _, _| Surface { height_m: p.max_relief_m - 100.0, material: [1.0; nova_terrain::MATERIALS], zone: 0 };

/// `other` beside `v` in the physics, `apart` m away along the ground (or
/// up, `on_top`), at the same motion and attitude.
pub fn set_beside(rig: &mut Rig, other: u32, v: u32, apart: f64, on_top: bool) {
    let k = rig.kinematics(v);
    let at = V3::from_array(k.position);
    let along = if on_top { at.normalize() } else { V3::Z.cross(at).normalize() };
    rig.core.set_motion_for_test(other, Kinematics { position: (at + along * apart).to_array(), ..k });
}
