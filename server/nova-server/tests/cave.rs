//! The Mun's cave on ground the server makes: air under the plain, where a
//! vessel may be, with walls, a floor and a roof, where it may not.

mod common;

use common::made::{data_dir, in_cave, level, InCave, Rig};
use nova_physics::{Q, V3};
use nova_proto::control as cp;
use nova_server::ground_edits::{check, Refusal, LEAST_ROOF_M};
use nova_server::world::Situation;
use nova_terrain::{Edit, EditShape, Terrain};

/// `craft` on the Mun's plain near the cave, in flight, and the Mun's id.
fn near(rig: &mut Rig, craft: &str) -> (u32, u32) {
    let mun = rig.body("Mun").id.0;
    let (lat, lon) = level(&rig.terrain(mun), 0.0950, 0.5497);
    let v = rig.landed(craft, mun, lat, lon);
    rig.tick();
    (v, mun)
}

/// How far a vessel's root is under the plain over the cave, m.
fn under(rig: &Rig, v: u32, at: &InCave) -> f64 {
    let radius = rig.body("Mun").radius;
    radius + at.plain_m - rig.fixed(v).length()
}

/// What is left of every vessel is where a vessel can be: above the ground
/// or in the cave's air (its root, to within `margin` metres).
fn nothing_in_rock(rig: &Rig, mun: u32, margin: f64, what: &str) {
    let t = rig.terrain(mun);
    for id in rig.core.world().vessels.keys() {
        assert!(t.is_open(rig.fixed(*id).to_array(), margin), "{what}: vessel {id} is in the rock");
    }
}

fn scene(rig: &mut Rig, scene: cp::Scene) {
    rig.command(cp::command::Op::RequestScene(cp::RequestScene { scene: scene as i32 }));
}

/// Let down on the cave's floor, 60 m under the plain, a vessel comes to
/// rest there, whole.
#[test]
fn a_vessel_stands_in_the_cave() {
    for (craft, x) in [("dart", 100.0), ("probe", -90.0), ("probe", 0.0)] {
        let mut rig = Rig::new(&format!("cave-stands-{craft}-{x}"), 0);
        let (v, mun) = near(&mut rig, craft);
        let whole = rig.parts(v);
        let at = in_cave(&rig.terrain(mun), x, 0.0);
        rig.set_in_cave(v, &at, 8.0, [0.0, 0.0, -1.0]);
        for _ in 0..3000 {
            rig.tick();
            assert_eq!(rig.parts(v), whole, "{craft} at {x}: whole");
        }
        let before = rig.fixed(v);
        for _ in 0..50 {
            rig.tick();
        }
        assert!(rig.core.physics().holds(v));
        assert_eq!(rig.kinematics(v).situation, Situation::Landed, "{craft} at {x}");
        assert!((rig.fixed(v) - before).length() < 0.01, "{craft} at {x}: at rest");
        let deep = under(&rig, v, &at);
        println!("{craft} at {x}: {deep:.1} m under the plain");
        assert!(deep > 40.0, "{craft} at {x}: {deep} m under the plain");
        nothing_in_rock(&rig, mun, 0.5, craft);
    }
}

/// A lander stands on its feet, whole and still: on the plain,
/// on ground raised under it as it stands, and on the cave's floor.
#[test]
fn a_lander_stands_on_its_legs_on_made_ground() {
    let mut rig = Rig::stock("cave-legs");
    let (v, mun) = near(&mut rig, nova_server::crafts::POD_LANDER);
    let whole = rig.parts(v);
    let stands = |rig: &mut Rig, seconds: usize, what: &str| {
        for _ in 0..50 * seconds {
            rig.tick();
            assert_eq!(rig.parts(v), whole, "{what}: whole");
        }
        let stood = rig.fixed(v);
        for _ in 0..100 {
            rig.tick();
        }
        let legs: Vec<_> = rig.core.world().vessels[&v].parts.iter().filter_map(|p| p.leg).collect();
        // On uneven ground the fourth foot of a stiff craft may hang.
        assert!(legs.len() == 4 && legs.iter().all(|l| l.out) && legs.iter().filter(|l| l.down).count() >= 3, "{what}: on its feet: {legs:?}");
        assert!((rig.fixed(v) - stood).length() < 1e-4, "{what}: still, not {} m in 2 s", (rig.fixed(v) - stood).length());
        assert_eq!(rig.kinematics(v).situation, Situation::Landed, "{what}");
        nothing_in_rock(rig, mun, 0.5, what);
        stood.length()
    };
    rig.command(cp::command::Op::SetLegs(cp::SetLegs { vessel: v, extended: true }));
    let plain = stands(&mut rig, 40, "the plain");
    let at = rig.fixed(v).normalize();
    let shape = cp::dev_terrain_edit::Shape::Mound(cp::TerrainMound { radius_m: 60.0, height_m: 2.0 });
    rig.command(cp::command::Op::DevTerrainEdit(cp::DevTerrainEdit { body: mun, latitude: at.z.asin(), longitude: at.y.atan2(at.x), shape: Some(shape) }));
    let raised = stands(&mut rig, 20, "raised ground");
    assert!((raised - plain - 2.0).abs() < 0.2, "raised by {} m", raised - plain);
    let at = in_cave(&rig.terrain(mun), 100.0, 0.0);
    rig.set_in_cave(v, &at, 6.0, [0.0, 0.0, -1.0]);
    stands(&mut rig, 30, "the cave's floor");
    assert!(under(&rig, v, &at) > 40.0);
}

/// Flying about in the cave is flying: nothing of it is taken for being
/// under the ground.
#[test]
fn a_vessel_moves_in_the_cave() {
    let mut rig = Rig::new("cave-moves", 0);
    let (v, mun) = near(&mut rig, "dart");
    let whole = rig.parts(v);
    // Under the roof, past the skylight, and out under the roof again.
    let at = in_cave(&rig.terrain(mun), -70.0, 0.0);
    rig.set_in_cave(v, &at, 20.0, [22.0, 3.0, 5.0]);
    for i in 0..260 {
        rig.tick();
        assert_eq!(rig.parts(v), whole, "tick {i}");
        assert_eq!(rig.kinematics(v).situation, Situation::Flying);
        assert!(under(&rig, v, &at) > 15.0);
    }
    assert!((rig.fixed(v) - at.dir * rig.fixed(v).length()).length() > 100.0, "it flew along the tube");
}

/// Off to another scene and back while it is flying in the cave: on rails
/// its orbit is under the plain, not under the ground.
#[test]
fn a_vessel_in_the_cave_goes_on_rails_and_comes_back() {
    let mut rig = Rig::new("cave-rails", 0);
    let (v, mun) = near(&mut rig, "dart");
    let whole = rig.parts(v);
    let at = in_cave(&rig.terrain(mun), 60.0, 0.0);
    rig.set_in_cave(v, &at, 12.0, [8.0, 0.0, 5.0]);
    rig.tick();
    scene(&mut rig, cp::Scene::SpaceCenter);
    for _ in 0..200 {
        rig.tick();
        assert_eq!(rig.parts(v), whole, "on rails in the cave");
    }
    assert!(under(&rig, v, &at) > 20.0);
    scene(&mut rig, cp::Scene::Flight);
    for _ in 0..50 {
        rig.tick();
        assert_eq!(rig.parts(v), whole, "off rails in the cave");
    }
    assert!(rig.core.physics().holds(v));
    // Left on rails it meets the floor or a wall, not the plain, and is
    // foretold to.
    scene(&mut rig, cp::Scene::SpaceCenter);
    rig.tick();
    let last = *rig.core.world().vessels[&v].trajectory.patches.last().unwrap();
    assert_eq!(last.end_kind, nova_server::trajectory::PatchEnd::Impact);
    assert!(last.end > rig.core.ut() + 0.5, "foretold at {}, now {}", last.end, rig.core.ut());
    while rig.core.world().vessels.contains_key(&v) {
        assert!(rig.core.ut() < last.end + 0.1, "it ends where it was foretold to");
        rig.tick();
    }
    let b = rig.body("Mun");
    let com = V3::from_array(nova_server::orbit::state_at(b.mu, &last.orbit.elements, last.end).unwrap().0);
    let com = (Q::from_rotation_z(-nova_server::world::meridian(&b, last.end)) * com).to_array();
    let t = rig.terrain(mun);
    assert!(t.is_open(com, 2.0) && !t.is_open(com, 0.5), "it ended at the rock");
}

/// A vessel standing in the cave stands there after a load, by this server
/// or a new one, and after a stay on rails.
#[test]
fn a_vessel_in_the_cave_is_saved_and_loaded() {
    let dir = data_dir("cave-loaded");
    let mut rig = Rig::open(dir.clone(), 0);
    let (v, mun) = near(&mut rig, "probe");
    let at = in_cave(&rig.terrain(mun), 100.0, 0.0);
    rig.set_in_cave(v, &at, 3.0, [0.0, 0.0, 0.0]);
    for _ in 0..3000 {
        rig.tick();
    }
    assert!(rig.core.world().vessels[&v].landed());
    let stood = rig.fixed(v);
    rig.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
    let mut other = Rig::open(dir, 0);
    for (who, rig) in [("the same server", &mut rig), ("a new server", &mut other)] {
        rig.command(cp::command::Op::Quickload(cp::Quickload::default()));
        for _ in 0..200 {
            rig.tick();
            assert!(rig.core.physics().holds(v), "{who}: held, with its ground");
        }
        assert!((rig.fixed(v) - stood).length() < 0.005, "{who}: it moved {} m", (rig.fixed(v) - stood).length());
    }
    scene(&mut rig, cp::Scene::SpaceCenter);
    for _ in 0..100 {
        rig.tick();
    }
    scene(&mut rig, cp::Scene::Flight);
    for _ in 0..200 {
        rig.tick();
    }
    assert!(rig.core.world().vessels[&v].landed());
    assert!((rig.fixed(v) - stood).length() < 0.05, "after rails it moved {} m", (rig.fixed(v) - stood).length());
}

/// The cave is there before anything can need it: a load or a placement
/// near it has its mesh made before the first tick, and a vessel on its way
/// to the Mun from Kerbin, and none that is not, has it begun.
#[test]
fn the_cave_is_made_before_it_is_needed() {
    let dir = data_dir("cave-ready");
    let mut rig = Rig::open(dir.clone(), 0);
    let mun = rig.body("Mun").id.0;
    let caves = |rig: &Rig| rig.core.physics().made_ground(mun).map(|m| (m.caves_begun(), !m.awaits_caves())).unwrap();
    assert_eq!(caves(&rig), (false, false), "no vessel, no cave");
    let (lat, lon) = level(&rig.terrain(mun), 0.0950, 0.5497);
    rig.landed("probe", mun, lat, lon);
    assert_eq!(caves(&rig), (true, true), "placed beside it");
    rig.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
    let mut other = Rig::open(dir, 0);
    assert_eq!(caves(&other), (false, false));
    other.command(cp::command::Op::Quickload(cp::Quickload::default()));
    assert_eq!(caves(&other), (true, true), "loaded beside it");

    let mut rig = Rig::new("cave-bound", 0);
    let kerbin = rig.body("Kerbin");
    let far = nova_sim::OrbitalElements {
        semi_major_axis: 6_500_000.0,
        eccentricity: 0.88,
        inclination: 0.0,
        lan: 0.0,
        arg_periapsis: 0.0,
        mean_anomaly_at_epoch: 0.02,
        epoch: 0.0,
    };
    let mut bound = 0;
    for i in 0..24 {
        let v = rig.in_orbit(kerbin.id.0, nova_sim::OrbitalElements { lan: i as f64 * std::f64::consts::PI / 12.0, epoch: rig.core.ut(), ..far });
        rig.tick();
        bound += rig.core.world().vessels[&v].trajectory.patches.iter().any(|p| p.orbit.body == mun) as u32;
        assert_eq!(caves(&rig).0, bound > 0, "{bound} vessels on their way to the Mun");
        if i == 0 {
            assert_eq!(bound, 0, "the first is not");
        }
    }
    assert!(bound > 0);
}

/// The skylight is a hole: a vessel comes in through it, slowly or at more
/// than a metre a step, on rails too, and goes out again.
#[test]
fn a_vessel_flies_in_through_the_skylight() {
    for speed in [15.0, 90.0] {
        let mut rig = Rig::new(&format!("cave-in-{speed}"), 0);
        let (v, mun) = near(&mut rig, "dart");
        let whole = rig.parts(v);
        let at = in_cave(&rig.terrain(mun), 0.0, 0.0);
        rig.set_in_cave(v, &at, 90.0, [0.0, 0.0, -speed]);
        while under(&rig, v, &at) < 30.0 {
            let was = under(&rig, v, &at);
            rig.tick();
            assert_eq!(rig.parts(v), whole, "{speed} m/s, from {was} m under");
        }
        rig.set_in_cave(v, &at, 25.0, [0.0, 0.0, speed]);
        while under(&rig, v, &at) > -10.0 {
            let was = under(&rig, v, &at);
            rig.tick();
            assert_eq!(rig.parts(v), whole, "out at {speed} m/s, from {was} m under");
        }
    }
    let mut rig = Rig::new("cave-in-rails", 0);
    let (v, mun) = near(&mut rig, "dart");
    let at = in_cave(&rig.terrain(mun), 0.0, 0.0);
    rig.set_in_cave(v, &at, 110.0, [0.0, 0.0, -20.0]);
    rig.tick();
    scene(&mut rig, cp::Scene::SpaceCenter);
    while under(&rig, v, &at) < 30.0 {
        let was = under(&rig, v, &at);
        rig.tick();
        assert!(rig.core.world().vessels.contains_key(&v), "on rails, from {was} m under");
    }
}

/// The cave's walls and roof are as hard as any ground, from inside and
/// from outside, fast and slow; and what is left is not in the rock.
#[test]
fn a_vessel_that_flies_into_the_caves_rock_strikes_it() {
    let mut rig = Rig::new("cave-strikes", 0);
    // (what, craft, metres along the tube, height over the floor or over the plain, whether over the plain, velocity)
    for (what, craft, x, height, outside, velocity) in [
        ("a wall, fast", "dart", 100.0, 20.0, false, [0.0, 90.0, 0.0]),
        ("a wall, slower", "dart", 100.0, 20.0, false, [0.0, -30.0, 0.0]),
        ("a wall, thin", "probe", 100.0, 20.0, false, [0.0, 45.0, 0.0]),
        ("the roof, fast", "dart", 100.0, 15.0, false, [0.0, 0.0, 120.0]),
        ("the roof, slower", "probe", 100.0, 15.0, false, [0.0, 0.0, 40.0]),
        ("the floor, thin", "probe", 100.0, 15.0, false, [0.0, 0.0, -45.0]),
        ("the end, fast", "dart", 100.0, 15.0, false, [150.0, 0.0, 0.0]),
        ("the roof from outside, fast", "dart", 100.0, 40.0, true, [0.0, 0.0, -120.0]),
        ("the roof from outside, slower", "probe", 100.0, 40.0, true, [0.0, 0.0, -40.0]),
    ] {
        let (v, mun) = near(&mut rig, craft);
        let whole = rig.parts(v);
        let at = in_cave(&rig.terrain(mun), x, 0.0);
        let height = if outside { at.plain_m - at.floor_m + height } else { height };
        rig.set_in_cave(v, &at, height, velocity);
        for _ in 0..400 {
            rig.tick();
        }
        nothing_in_rock(&rig, mun, 1.5, what);
        let left: usize = rig.core.world().vessels.values().map(|v| v.parts.len()).sum();
        println!("{what}: {left} parts of {whole} left");
        assert!(left < whole, "{what}: it struck");
        if outside {
            for id in rig.core.world().vessels.keys() {
                assert!(under(&rig, *id, &at) < 5.0, "{what}: it is not through the roof");
            }
        }
        rig.command(cp::command::Op::NewGame(cp::NewGame::default()));
    }
}

/// The same bytes on any number of workers: when the cave is there does not
/// depend on how long it took to make.
#[test]
fn a_flight_in_the_cave_is_the_same_bytes_on_any_workers() {
    let fly = |name: &str, workers: usize| {
        let mut rig = Rig::new(name, workers);
        let (v, mun) = near(&mut rig, "dart");
        let at = in_cave(&rig.terrain(mun), 0.0, 0.0);
        rig.set_in_cave(v, &at, 85.0, [6.0, 2.0, -20.0]);
        for _ in 0..400 {
            let out = rig.tick();
            rig.transcript.push(format!("{:?} {:?} {:?}", out.control, out.realtime, rig.core.world().vessels.values().map(|v| v.kinematics).collect::<Vec<_>>()));
        }
        rig.transcript
    };
    let one = fly("cave-same-a", 1);
    for (name, workers) in [("cave-same-b", 1), ("cave-same-c", 7)] {
        assert_eq!(one.iter().zip(&fly(name, workers)).position(|(a, b)| a != b), None, "{workers} workers");
    }
}

/// The cave's price (`cargo test --release --test cave -- --ignored
/// --nocapture`): making its mesh, as the physics takes it, and putting it
/// on the ground; and the ticks of a flight in through the skylight, paced
/// at 20 ms.
#[test]
#[ignore = "a measurement, for a release build"]
fn how_long_the_cave_takes() {
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
    let terrain = nova_terrain::Terrain::new(nova_terrain::recipe::by_name("Mun").unwrap(), Vec::new());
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
    let mut rig = Rig::new("cave-time", 8);
    let (v, mun) = near(&mut rig, "dart");
    let at = in_cave(&rig.terrain(mun), 0.0, 0.0);
    rig.set_in_cave(v, &at, 600.0, [0.0, 0.0, -25.0]);
    let mut took = Vec::new();
    let deepest = |rig: &Rig| rig.core.world().vessels.contains_key(&v).then(|| under(rig, v, &at));
    while deepest(&rig).is_some_and(|d| d < 40.0) {
        let t = std::time::Instant::now();
        rig.tick();
        took.push(ms(t));
        std::thread::sleep(std::time::Duration::from_millis(20).saturating_sub(t.elapsed()));
    }
    let entry = took[0];
    took.sort_by(f64::total_cmp);
    let n = took.len();
    println!("{n} ticks in through the skylight: median {:.2}, 99 % {:.1}, longest {:.1} ms (the first {entry:.1})", took[n / 2], took[n * 99 / 100], took[n - 1]);
}

/// `rig`'s world saved with `edits` too, and that save loaded: ground
/// changed as it could be before a change was judged by the cave under it.
fn load_with(rig: &mut Rig, dir: &std::path::Path, body: u32, edits: Vec<Edit>) {
    rig.command(cp::command::Op::Quicksave(cp::Quicksave::default()));
    let mut world = nova_server::save::from_proto(&nova_server::save::to_proto(rig.core.world())).unwrap();
    world.terrain_edits.insert(body, edits);
    let file = dir.join("saves/quicksave.nvs");
    assert!(file.exists());
    std::fs::write(file, nova_server::save::encode(&world)).unwrap();
    rig.command(cp::command::Op::Quickload(cp::Quickload::default()));
}

/// Where the ground is no more than `most_m` thick over 4 m of the cave's
/// air or more, on a grid of a metre within `wide_m` of a direction: the
/// place, how high the ground is there, and how thick; thinnest first.
fn thin_roof(t: &Terrain, about: V3, wide_m: f64, most_m: f64) -> Vec<(V3, f64, f64)> {
    let r = t.planet().radius_m;
    let east = V3::Z.cross(about).normalize();
    let north = about.cross(east);
    let n = wide_m as i32;
    let mut found = Vec::new();
    for i in -n..=n {
        for j in -n..=n {
            let dir = (about + (east * f64::from(i) + north * f64::from(j)) / r).normalize();
            if t.is_opening(dir.to_array()) {
                continue;
            }
            let ground = t.height(dir.to_array());
            let air = |down: f64| t.is_in_volume((dir * (r + ground - down)).to_array(), 0.0);
            let Some(k) = (1..=(most_m / 0.05) as i32).map(|k| f64::from(k) * 0.05).find(|d| air(*d)) else { continue };
            if (0..=40).all(|a| air(k + 0.05 + f64::from(a) * 0.1)) {
                found.push((dir, ground, k));
            }
        }
    }
    found.sort_by(|a, b| a.2.total_cmp(&b.2));
    found
}

/// The ways a craft is set under a thin roof: how far under
/// it, m, and how fast it rises, m/s.
const RISES: [(f64, f64); 4] = [(1.0, 0.0), (1.0, 0.5), (1.0, 2.0), (1.6, 2.0)];

/// `v` set under each of these roofs in turn, rising: it stays whole, its
/// speed is never more than a fall's, and where the roof is `sound_m` thick
/// or more it comes down again, as it does under any other.
fn rises_under(rig: &mut Rig, v: u32, mun: u32, roofs: &[(V3, f64, f64)], sound_m: f64) {
    let whole = rig.parts(v);
    let r = rig.terrain(mun).planet().radius_m;
    let spin = V3::new(0.0, 0.0, nova_server::world::spin(&rig.body("Mun")));
    for &(dir, ground, roof) in roofs {
        for (under, rise) in RISES {
            let floor_m = ground - roof - under;
            rig.set_in_cave(v, &InCave { dir, plain_m: ground, floor_m, along: V3::ZERO }, 0.0, [0.0, 0.0, rise]);
            let mut fastest = 0.0f64;
            for _ in 0..200 {
                rig.tick();
                assert_eq!(rig.parts(v), whole, "roof {roof:.2} m, {under} m under it, rising at {rise}");
                let k = rig.kinematics(v);
                fastest = fastest.max((V3::from_array(k.velocity) - spin.cross(V3::from_array(k.position))).length());
            }
            let fell = floor_m - (rig.fixed(v).length() - r);
            assert!(fastest < 8.0, "roof {roof:.2} m, {under} m under it, rising at {rise}: {fastest} m/s");
            assert!(roof < sound_m || fell > 1.0, "roof {roof:.2} m, {under} m under it, rising at {rise}: it fell {fell} m");
        }
    }
}

/// Up to eight of these, over the whole of them.
fn some<T: Copy>(of: &[T]) -> Vec<T> {
    of.iter().step_by(of.len().div_ceil(8).max(1)).copied().collect()
}

/// A crater dug down to the cave is refused. In a save that has one from
/// before it was, a craft under what is left of the roof is not thrown, nor
/// held where the rock is thicker than what the physics takes for surface.
#[test]
fn under_a_roof_dug_too_thin_nothing_is_thrown() {
    let dir = data_dir("cave-thin");
    let mut rig = Rig::open(dir.clone(), 0);
    let (v, mun) = near(&mut rig, "probe");
    let t = rig.terrain(mun);
    let at = in_cave(&t, 130.0, 0.0);
    let crater = |depth_m| Edit { id: 1, dir: at.dir.to_array(), shape: EditShape::Crater { radius_m: 40.0, depth_m } };
    assert!(thin_roof(&t, at.dir, 60.0, LEAST_ROOF_M).is_empty(), "as made it is thick");
    assert!(matches!(check(&t, &[], &crater(25.0)), Err(Refusal::TooMuch(_))));
    load_with(&mut rig, &dir, mun, vec![crater(25.0)]);
    let thin = thin_roof(&rig.terrain(mun), at.dir, 60.0, 1.0);
    assert!(thin[0].2 < 0.1 && thin.last().unwrap().2 > 0.8, "roofs of {} to {}", thin[0].2, thin.last().unwrap().2);
    rises_under(&mut rig, v, mun, &some(&thin), 2.0 * nova_physics::DEEPEST_M);
}

/// Under the thinnest roof that a change may leave a craft moves as it does
/// anywhere in the cave, and on top of it stands as on any ground.
#[test]
fn the_thinnest_roof_accepted_is_a_roof_from_both_sides() {
    let dir = data_dir("cave-least");
    let mut rig = Rig::open(dir.clone(), 0);
    let (v, mun) = near(&mut rig, "probe");
    let t = rig.terrain(mun);
    let at = in_cave(&t, 130.0, 0.0);
    let crater = |depth_m: f64| Edit { id: 1, dir: at.dir.to_array(), shape: EditShape::Crater { radius_m: 40.0, depth_m } };
    let deepest = (0..100).map(|k| 25.0 - 0.25 * f64::from(k)).map(crater).find(|e| check(&t, &[], e).is_ok()).unwrap();
    load_with(&mut rig, &dir, mun, vec![deepest]);
    let changed = rig.terrain(mun);
    let roofs = thin_roof(&changed, at.dir, 60.0, 2.0 * LEAST_ROOF_M);
    let least = roofs[0].2;
    assert!(least > LEAST_ROOF_M - 0.5 && least < LEAST_ROOF_M + 0.5, "the thinnest is {least} m");
    rises_under(&mut rig, v, mun, &some(&roofs), 0.0);
    let (dir, plain_m, _) = roofs[0];
    rig.set_in_cave(v, &InCave { dir, plain_m, floor_m: plain_m, along: V3::ZERO }, 2.0, [0.0; 3]);
    let mut lowest = f64::MAX;
    for _ in 0..500 {
        rig.tick();
        let p = rig.fixed(v);
        lowest = lowest.min(p.length() - changed.planet().radius_m - changed.height(p.normalize().to_array()));
    }
    assert!(lowest > 0.0, "it went {lowest} m under the plain");
}
