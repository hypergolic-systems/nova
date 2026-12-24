//! The Mohole on ground the server makes: 780 m down into Moho, with ledges,
//! overhangs, a chamber and passages (`nova_terrain`'s `planets::mohole`).
//! What holds of any cave is in `cave.rs`.

mod common;

use common::made::{bodies_with_moho, data_dir, install_with_moho, in_mohole, level, InCave, Rig};
use nova_autopilot::{Autopilot, Body, Limits, Place, Program};
use nova_physics::{Q, V3};
use nova_proto::control as cp;
use nova_scripted_client::autopilot::{fly_step, standing_foot, Site};
use nova_server::world::Situation;
use nova_terrain::Terrain;

/// `craft` on Moho not far from its pole, in flight, and Moho's id.
fn near(rig: &mut Rig, craft: &str) -> (u32, u32) {
    let moho = rig.body("Moho").id.0;
    let (lat, lon) = level(&rig.terrain(moho), 1.51, 0.4);
    let v = rig.landed(craft, moho, lat, lon);
    rig.tick();
    (v, moho)
}

/// How far a vessel's root is under the ground by the mouth, m.
fn under(rig: &Rig, v: u32, at: &InCave) -> f64 {
    rig.body("Moho").radius + at.plain_m - rig.fixed(v).length()
}

fn nothing_in_rock(rig: &Rig, moho: u32, what: &str) {
    let t = rig.terrain(moho);
    for id in rig.core.world().vessels.keys() {
        assert!(t.is_open(rig.fixed(*id).to_array(), t.volumes()[0].margin_m()), "{what}: vessel {id} is in the rock");
    }
}

fn scene(rig: &mut Rig, scene: cp::Scene) {
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: scene as i32 }));
}

/// The places looked at: from the axis, how far down to look for the floor
/// from, and the least that floor is under the mouth.
const FLOORS: [(&str, f64, f64, f64, f64); 4] = [
    ("the chamber's floor", 120.0, -10.0, 740.0, 760.0),
    ("the first ledge", -50.0, 30.0, 235.0, 245.0),
    ("the second ledge", 50.0, -50.0, 395.0, 405.0),
    ("the small room", -282.0, 116.0, 757.0, 760.0),
];

/// A vessel let down on the chamber's floor, on a ledge and in the room
/// stands there, and stands there still after a load by this server or a new
/// one and after a stay on rails.
#[test]
fn a_vessel_stands_in_the_mohole_and_is_saved_and_loaded() {
    for (k, (what, x, y, from, least)) in FLOORS.into_iter().enumerate() {
        let dir = data_dir(&format!("mohole-stands-{k}"));
        let mut rig = Rig::with_moho(dir.clone(), 0);
        let (v, moho) = near(&mut rig, "probe");
        let whole = rig.parts(v);
        let at = in_mohole(&rig.terrain(moho), x, y, from);
        rig.set_in_cave(v, &at, 3.0, [0.0, 0.0, 0.0]);
        for _ in 0..3000 {
            rig.tick();
            assert_eq!(rig.parts(v), whole, "{what}: whole");
        }
        let deep = under(&rig, v, &at);
        println!("{what}: {deep:.1} m under the mouth");
        assert!(deep > least, "{what}: {deep} m under the mouth");
        assert_eq!(rig.kinematics(v).situation, Situation::Landed, "{what}");
        nothing_in_rock(&rig, moho, what);
        let stood = rig.fixed(v);
        rig.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
        let mut other = Rig::with_moho(dir, 0);
        for (who, rig) in [("the same server", &mut rig), ("a new server", &mut other)] {
            rig.command(cp::command::Op::Quickload(cp::Quickload::default()));
            for _ in 0..200 {
                rig.tick();
                assert!(rig.core.physics().holds(v), "{what}, {who}: held, with its ground");
            }
            assert!((rig.fixed(v) - stood).length() < 0.01, "{what}, {who}: it moved {} m", (rig.fixed(v) - stood).length());
        }
        scene(&mut rig, cp::Scene::SpaceCenter);
        (0..100).for_each(|_| drop(rig.tick()));
        scene(&mut rig, cp::Scene::Flight);
        (0..200).for_each(|_| drop(rig.tick()));
        assert!(rig.core.world().vessels[&v].landed(), "{what}");
        assert!((rig.fixed(v) - stood).length() < 0.05, "{what}: after rails it moved {} m", (rig.fixed(v) - stood).length());
    }
}

/// Walls, overhangs, ledges, pillars, roof and floor are as hard as any
/// ground, and what is left is not in the rock.
#[test]
fn a_vessel_that_flies_into_the_moholes_rock_strikes_it() {
    let mut rig = Rig::with_moho(data_dir("mohole-strikes"), 0);
    // (what, craft, from the axis, under the mouth, velocity)
    for (what, craft, [x, y], down, velocity) in [
        ("the throat", "dart", [0.0, 0.0], 100.0, [60.0, 0.0, 0.0]),
        ("an overhang, from under it", "dart", [55.0, 0.0], 200.0, [0.0, 0.0, 70.0]),
        ("the first ledge, thin", "probe", [-50.0, 30.0], 220.0, [0.0, 0.0, -45.0]),
        ("the third bell's side, fast", "dart", [0.0, 0.0], 540.0, [0.0, 150.0, 0.0]),
        ("the chamber's roof", "dart", [150.0, 30.0], 700.0, [0.0, 0.0, 120.0]),
        ("the chamber's side", "probe", [120.0, 0.0], 720.0, [90.0, 0.0, 0.0]),
        ("a pillar", "dart", [60.0, -78.0], 690.0, [70.0, 0.0, 0.0]),
        ("the chamber's floor, fast", "dart", [120.0, 0.0], 700.0, [0.0, 0.0, -200.0]),
        ("a passage's side", "probe", [-195.0, 22.0], 760.0, [0.0, 50.0, 0.0]),
    ] {
        let (v, moho) = near(&mut rig, craft);
        let whole = rig.parts(v);
        let at = in_mohole(&rig.terrain(moho), x, y, down);
        let height = at.plain_m - at.floor_m - down;
        rig.set_in_cave(v, &at, height, velocity);
        (0..600).for_each(|_| drop(rig.tick()));
        nothing_in_rock(&rig, moho, what);
        let left: usize = rig.core.world().vessels.values().map(|v| v.parts.len()).sum();
        println!("{what}: {left} parts of {whole} left");
        assert!(left < whole, "{what}: it struck");
        for id in rig.core.world().vessels.keys() {
            assert!(under(&rig, *id, &at) > 0.0, "{what}: it is out through the rock");
        }
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
    }
}

/// What rubs along a wall under hundreds of metres of rock is pushed out of
/// the wall, never by the ground far above it: nowhere does it go faster than
/// it fell, though it is in the wall by as much as a contact lets it.
#[test]
fn nothing_is_thrown_by_the_ground_over_the_moholes_walls() {
    let mut rig = Rig::with_moho(data_dir("mohole-walls"), 0);
    let (v, moho) = near(&mut rig, "probe");
    let whole = rig.parts(v);
    let t = rig.terrain(moho);
    let spin = V3::new(0.0, 0.0, nova_server::world::spin(&rig.body("Moho")));
    let mut met = 0;
    let top = in_mohole(&t, 0.0, 0.0, 60.0).plain_m;
    for ([x, y], down) in [([0.0, 0.0], 245.0), ([20.0, -12.0], 400.0), ([-6.0, 16.0], 560.0), ([45.0, -25.0], 730.0), ([0.0, 0.0], 60.0)] {
        for k in 0..10 {
            let (s, c) = (k as f64 * 0.6283).sin_cos();
            let r = t.planet().radius_m;
            // To the wall, and a few metres back from it.
            let open = |m: f64| { let at = in_plan(&t, x + m * c, y + m * s); t.is_open((at * (r + top - down)).to_array(), 0.0) };
            let wall = (0..2000).map(|k| 0.2 * k as f64).find(|m| !open(*m)).unwrap() - 2.5;
            let at = in_mohole(&t, x + wall * c, y + wall * s, down);
            rig.set_in_cave(v, &at, at.plain_m - at.floor_m - down, [2.5 * c, 2.5 * s, 0.0]);
            // Long enough to meet the wall, too short to fall hard on a ledge.
            for i in 0..110 {
                rig.tick();
                assert_eq!(rig.parts(v), whole, "{down} m down, {k}: whole after {i} ticks");
                let k0 = rig.kinematics(v);
                let fast = (V3::from_array(k0.velocity) - spin.cross(V3::from_array(k0.position))).length();
                assert!(fast < 3.0 + 2.75 * 0.02 * (i + 1) as f64, "{down} m down, {k}: {fast} m/s after {i} ticks");
                met += (fast < 1.0) as i32;
            }
        }
    }
    assert!(met > 0, "it met no wall");
}

fn in_plan(t: &Terrain, x: f64, y: f64) -> V3 {
    let r = t.planet().radius_m;
    V3::new(-x / r, -y / r, 1.0).normalize()
}

/// On rails into the Mohole a vessel is not under the ground, and is foretold
/// to end at the rock it meets, not at the ground by the mouth nor in the
/// air: dropped down the middle, on the rubble 760 m down.
#[test]
fn an_impact_in_the_mohole_is_foretold_at_its_rock() {
    let mut rig = Rig::with_moho(data_dir("mohole-rails"), 0);
    let (v, moho) = near(&mut rig, "dart");
    for (what, [x, y], velocity, least) in [("down the middle", [5.0, 2.0], [0.0, 0.0, -30.0], 740.0), ("on the first ledge", [-50.0, 30.0], [0.0, 0.0, -10.0], 240.0), ("fast", [5.0, 2.0], [0.0, 0.0, -900.0], 740.0)] {
        let at = in_mohole(&rig.terrain(moho), x, y, 30.0);
        rig.set_in_cave(v, &at, at.plain_m - at.floor_m - 25.0, velocity);
        rig.tick();
        scene(&mut rig, cp::Scene::SpaceCenter);
        rig.tick();
        let last = *rig.core.world().vessels[&v].trajectory.patches.last().unwrap();
        assert_eq!(last.end_kind, nova_server::trajectory::PatchEnd::Impact, "{what}");
        let b = rig.body("Moho");
        let com = V3::from_array(nova_server::orbit::state_at(b.mu, &last.orbit.elements, last.end).unwrap().0);
        let com = Q::from_rotation_z(-nova_server::world::meridian(&b, last.end)) * com;
        let deep = b.radius + at.plain_m - com.length();
        println!("{what}: foretold {deep:.1} m under the mouth");
        let t = rig.terrain(moho);
        assert!(deep > least && t.is_open(com.to_array(), 3.5) && !t.is_open(com.to_array(), 0.5), "{what}: it ends {deep} m under the mouth");
        scene(&mut rig, cp::Scene::Flight);
        rig.tick();
    }
}

/// The same bytes on any number of workers.
#[test]
fn a_fall_down_the_mohole_is_the_same_bytes_on_any_workers() {
    let fly = |name: &str, workers: usize| {
        let mut rig = Rig::with_moho(data_dir(name), workers);
        let (v, moho) = near(&mut rig, "dart");
        let at = in_mohole(&rig.terrain(moho), 5.0, 2.0, 30.0);
        rig.set_in_cave(v, &at, at.plain_m - at.floor_m + 60.0, [6.0, 2.0, -60.0]);
        for _ in 0..700 {
            let out = rig.tick();
            rig.transcript.push(format!("{:?} {:?} {:?}", out.control, out.realtime, rig.core.world().vessels.values().map(|v| v.kinematics).collect::<Vec<_>>()));
        }
        rig.transcript
    };
    let one = fly("mohole-same-a", 1);
    assert_eq!(one.iter().zip(&fly("mohole-same-b", 7)).position(|(a, b)| a != b), None);
}

/// A lander flown by stick and throttle from over the mouth straight down
/// through throat and bells, across the chamber to level floor and onto its
/// legs; and up again and out.
#[test]
fn a_lander_goes_down_the_mohole_lands_and_comes_out_again() {
    let (shipped, extracted) = (common::shipped_definitions(), common::extracted_definitions());
    let server = common::TestServer::start(&["--terrain", "nova", "--definitions", shipped.to_str().unwrap(), "--definitions", extracted.to_str().unwrap()]);
    let mut c = server.client();
    // Launched, so that it has its pilot, from a place on Moho.
    let t = Terrain::new(nova_terrain::recipe::by_name("Moho").unwrap(), Vec::new());
    let moho = bodies_with_moho().bodies().iter().find(|b| b.name == "Moho").unwrap().clone();
    let (lat, lon) = level(&t, 1.51, 0.4);
    let ground = t.height(V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()).to_array());
    let catalog = nova_server::catalog::Catalog::from_dirs(None, &[shipped.clone(), extracted.clone()]);
    let mut install = install_with_moho(&catalog);
    install.launch_sites = vec![cp::LaunchSite { name: "Moho".into(), body: moho.id.0, latitude: lat, longitude: lon, altitude: ground }];
    c.command_ok(cp::command::Op::ReportInstall(install)).unwrap();
    c.bodies = bodies_with_moho();
    c.new_game().unwrap();
    c.command_ok(cp::command::Op::ReportPartGeometry(nova_scripted_client::geometry::attitude_stock_report())).unwrap();
    let v = c.command_ok(cp::command::Op::Launch(cp::Launch { craft: nova_server::crafts::POD_LANDER.into(), site: "Moho".into(), crew: vec![] })).unwrap().vessel;
    c.request_scene(cp::Scene::Flight).unwrap();
    c.command_ok(cp::command::Op::SetLegs(cp::SetLegs { vessel: v, extended: true })).unwrap();
    c.run_until(20.0, |c| c.last_snapshot.as_ref().and_then(|s| s.response.as_ref()).is_some_and(|r| r.vessel == v)).unwrap();
    c.run_for(8.0).unwrap();
    c.throttle = 0.0;
    c.stage().unwrap();
    c.run_for(0.2).unwrap();
    let body = Body::of(&moho);
    let parts = c.active().unwrap().parts.len();
    let foot = standing_foot(&body, c.vessels[&v].position, ground);

    // Straight down past every ledge, and where the floor is level.
    let (axis, floor) = (in_mohole(&t, 5.0, 2.0, 30.0), in_mohole(&t, 120.0, -10.0, 740.0));
    let place = |d: V3| Place { latitude: d.z.asin(), longitude: d.y.atan2(d.x) };
    let site = Site { body, control: nova_scripted_client::math::IDENTITY, foot, ground: floor.floor_m };
    let mouth = floor.plain_m - floor.floor_m;
    let turn = Q::from_rotation_z(nova_server::world::meridian(&moho, c.ut));
    let up = turn * axis.dir;
    let position = up * (moho.radius + floor.plain_m + 80.0);
    let (velocity, q) = (V3::new(0.0, 0.0, nova_server::world::spin(&moho)).cross(position), Q::from_rotation_arc(V3::Z, up));
    let d = |v: V3| Some(cp::Vec3d { x: v.x, y: v.y, z: v.z });
    c.command_ok(cp::command::Op::DevSetMotion(cp::DevSetMotion { vessel: v, position: d(position), velocity: d(velocity), rotation: Some(cp::Quatd { x: q.x, y: q.y, z: q.z, w: q.w }), angular_velocity: d(V3::ZERO), translation_only: false })).unwrap();
    // The autopilot holds the place its first state is at: that one's.
    c.run_for(0.2).unwrap();

    let limits = Limits { climb_speed: 20.0, descent_speed: 20.0, ..Limits::default() };
    let r = moho.radius;
    let mut fly = |flight: Vec<Program>| {
        let mut autopilot = Autopilot::new(flight, limits);
        let (from, mut least, mut next) = (c.ut, f64::MAX, c.ut);
        loop {
            let flown = fly_step(&mut c, &mut autopilot, &site).unwrap().expect("a state to fly on");
            let p = flown.state.mass_position();
            let fixed = Q::from_rotation_z(-nova_server::world::meridian(&moho, flown.state.ut)) * V3::new(p.x, p.y, p.z);
            let height = fixed.length() - r - floor.floor_m;
            // From a craft some 4 m round to any rock, while it is in the hole.
            if height < mouth && !flown.state.contact {
                least = least.min((0..120).map(|m| 0.5 * m as f64).find(|m| (0..40).any(|i| {
                    let z = 1.0 - (i as f64 + 0.5) / 20.0;
                    let (s, co) = (i as f64 * 2.399_963).sin_cos();
                    let w = V3::new((1.0 - z * z).sqrt() * co, (1.0 - z * z).sqrt() * s, z);
                    !t.is_open((fixed + w * *m).to_array(), 0.0)
                })).unwrap_or(60.0) + if height < 60.0 { 60.0 } else { 0.0 });
            }
            let s = flown.status;
            if c.ut >= next {
                println!("{:7.1} {:?} height {:.1} climbing {:.2} sideways {:.2} lean {:.2}° off {:.2}", c.ut - from, s.doing, s.height, s.climbing, s.sideways, s.lean.to_degrees(), s.off_place);
                next += 10.0;
            }
            assert_eq!(s.fault, None, "{s:?}");
            assert!(c.destructions.is_empty() && c.separations.is_empty(), "something broke: {s:?}");
            if s.finished {
                println!("{:.0} s, never nearer than {least} m to the rock over the floor", c.ut - from);
                return (s, least);
            }
        }
    };
    let target = place(floor.dir);
    let (s, least) = fly(vec![Program::Climb { height: 90.0 }, Program::Translate { to: target }, Program::Descend { speed: 1.0, onto: Some(target) }, Program::Rest { seconds: 20.0 }]);
    let touched = s.touchdown.expect("a touchdown");
    assert!((touched.down - 1.0).abs() < 0.4 && touched.off_place < 2.0, "{touched:?}");
    assert!(least > 10.0, "{least} m from the rock on the way down");
    let (s, least) = fly(vec![Program::Climb { height: 90.0 }, Program::Translate { to: place(axis.dir) }, Program::Climb { height: mouth + 100.0 }]);
    assert!(s.height > mouth + 95.0 && least > 10.0, "{s:?}, {least} m from the rock on the way up");
    assert_eq!(c.active().unwrap().parts.len(), parts, "whole");
}

/// What it costs (`cargo test --release --test mohole -- --ignored
/// --nocapture`): the mesh, as the physics takes it, on the ground; and the
/// ticks of a fall in from above, paced at 20 ms.
#[test]
#[ignore = "a measurement, for a release build"]
fn how_long_the_mohole_takes() {
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
    let terrain = Terrain::new(nova_terrain::recipe::by_name("Moho").unwrap(), Vec::new());
    let t = std::time::Instant::now();
    let m = terrain.volume_mesh(0);
    println!("mesh of {} vertices, {} triangles: {:.0} ms", m.positions.len(), m.triangles.len(), ms(t));
    let centre = V3::from_array(m.centre);
    let vertices: Vec<V3> = m.positions.iter().map(|p| centre + V3::new(p[0].into(), p[1].into(), p[2].into())).collect();
    let t = std::time::Instant::now();
    let mesh = nova_physics::GroundMesh::scenery(&vertices, &m.triangles).unwrap();
    println!("as the physics takes it: {:.0} ms", ms(t));
    let mut world = nova_physics::World::new(nova_physics::Params::default());
    let t = std::time::Instant::now();
    world.add_ground(1, &mesh);
    println!("on the ground: {:.3} ms", ms(t));
    let mut rig = Rig::with_moho(data_dir("mohole-time"), 8);
    let (v, moho) = near(&mut rig, "dart");
    let at = in_mohole(&rig.terrain(moho), 5.0, 2.0, 30.0);
    rig.set_in_cave(v, &at, at.plain_m - at.floor_m + 1500.0, [0.0, 0.0, -90.0]);
    let mut took = Vec::new();
    while rig.core.world().vessels.contains_key(&v) && under(&rig, v, &at) < 730.0 {
        let deep = under(&rig, v, &at);
        let t = std::time::Instant::now();
        rig.tick();
        took.push((ms(t), deep));
        std::thread::sleep(std::time::Duration::from_millis(20).saturating_sub(t.elapsed()));
    }
    let (above, inside): (Vec<(f64, f64)>, Vec<(f64, f64)>) = took[1..].iter().partition(|(_, deep)| *deep < 0.0);
    println!("the first tick {:.1} ms", took[0].0);
    for (what, mut all) in [("above", above), ("inside", inside)] {
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = all.len();
        println!("{n} ticks {what}: median {:.2}, 99 % {:.1}, longest {:.1} ms ({:.0} m under)", all[n / 2].0, all[n * 99 / 100].0, all[n - 1].0, all[n - 1].1);
    }
}
