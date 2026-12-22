//! Scenery is not terrain (#229): it has walls, undersides, edges that end
//! in the air, spikes and plates with no thickness, and its triangles'
//! winding says nothing. A vessel meets all of it as something solid, from
//! whichever side it is on, and no mesh, however broken, breaks the step.

mod common;
use common::*;
use nova_physics::*;

const DT: f64 = 0.02;
type Mesh = (Vec<V3>, Vec<[u32; 3]>);

/// A point of the ground's frame: up, east, north about the surface under
/// +X.
fn at(up: f64, e: f64, n: f64) -> V3 {
    V3::new(R + up, e, n)
}

/// The corners of a box of half-extents `half` about `middle`.
fn corners(middle: V3, half: V3) -> Vec<V3> {
    (0..8).map(|i| middle + V3::new(if i & 1 == 0 { -half.x } else { half.x }, if i & 2 == 0 { -half.y } else { half.y }, if i & 4 == 0 { -half.z } else { half.z })).collect()
}

/// A closed box, wound any way at all: every other face one way, the rest
/// the other.
fn boxed(middle: V3, half: V3) -> Mesh {
    let quads: [[u32; 4]; 6] = [[0, 2, 6, 4], [1, 3, 7, 5], [0, 4, 5, 1], [2, 6, 7, 3], [0, 1, 3, 2], [4, 5, 7, 6]];
    (corners(middle, half), quads.iter().flat_map(|&[a, b, c, d]| [[a, b, c], [a, c, d]]).collect())
}

/// A flat plate of no thickness, its corners in order.
fn plate(c: [V3; 4]) -> Mesh {
    (c.to_vec(), vec![[0, 1, 2], [0, 2, 3]])
}

/// A box of half-extents `half` (up, east, north) and `kg`, at `position`.
fn cube(world: &mut World, half: V3, kg: f64, position: V3, velocity: V3, crash_m_s: f64) -> VesselHandle {
    let part = PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![corners(V3::ZERO, half)], mass_kg: kg, joint: None, crash_tolerance_m_s: crash_m_s };
    world.add_vessel(vec![part], RigidState { position, velocity, rotation: Q::IDENTITY, angular_velocity: V3::ZERO }, false)
}

fn step(world: &mut World, v: VesselHandle, gravity: V3) -> VesselReport {
    world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity }]).vessels.remove(0)
}

const DOWN: V3 = V3::new(-G0, 0.0, 0.0);

/// What flies into a wall, a ceiling or a plate stops at it, at whatever
/// speed and from whichever side, strikes at its closing speed, and is not
/// left in it.
#[test]
fn it_is_solid_from_every_side() {
    let wall = boxed(at(0.0, 5.0, 0.0), V3::new(10.0, 0.1, 10.0));
    let sheet = plate([at(-10.0, 5.0, -10.0), at(10.0, 5.0, -10.0), at(10.0, 5.0, 10.0), at(-10.0, 5.0, 10.0)]);
    let ceiling = boxed(at(5.0, 0.0, 0.0), V3::new(0.1, 10.0, 10.0));
    let mut failed = Vec::new();
    for speed in [0.5, 8.0, 60.0] {
        for (name, mesh, from, way, stops) in [
            ("a wall", &wall, at(0.0, 0.0, 0.0), V3::Y, 4.4),
            ("a wall's far side", &wall, at(0.0, 10.0, 0.0), -V3::Y, 4.4),
            ("a plate", &sheet, at(0.0, 0.0, 0.0), V3::Y, 4.5),
            ("a plate's far side", &sheet, at(0.0, 10.0, 0.0), -V3::Y, 4.5),
            ("a ceiling, from under it", &ceiling, at(0.0, 0.0, 0.0), V3::X, 4.4),
            ("a floor, the ceiling's top", &ceiling, at(10.0, 0.0, 0.0), -V3::X, 4.4),
        ] {
            let mut world = World::new(params());
            world.add_scenery(1, mesh.0.clone(), mesh.1.clone());
            let v = cube(&mut world, V3::splat(0.5), 800.0, from, way * speed, 0.1);
            let (mut far, mut struck) = (0.0f64, Vec::new());
            for _ in 0..(12.0 / speed / DT) as usize {
                struck.extend(step(&mut world, v, V3::ZERO).impact_speeds);
                far = far.max((world.centre_of_mass(v) - from).dot(way));
            }
            let after = world.centre_of_mass_velocity(v).length();
            println!("{name} at {speed} m/s: got {far:.6} m of {stops}, struck at {struck:?}, {after:.2e} m/s after");
            if !((far - stops).abs() < 1e-5 && after < 1e-6 && struck.len() == 1 && (struck[0] - speed).abs() < 1e-6) {
                failed.push((name, speed));
            }
        }
    }
    assert!(failed.is_empty(), "not solid: {failed:?}");
}

/// A kerb of 3 cm is a step and not a seam to be smoothed over: a crate
/// slid against it stops there, and one already on top of it slides off its
/// far side and falls.
#[test]
fn a_kerb_is_solid() {
    let open = {
        // Its riser and its top alone: an open surface.
        let v = vec![at(0.0, 5.0, -20.0), at(0.0, 5.0, 20.0), at(0.03, 5.0, -20.0), at(0.03, 5.0, 20.0), at(0.03, 9.0, -20.0), at(0.03, 9.0, 20.0)];
        (v, vec![[0, 1, 2], [1, 3, 2], [2, 3, 4], [3, 5, 4]])
    };
    for (name, kerb) in [("open", open), ("closed", boxed(at(-0.47, 7.0, 0.0), V3::new(0.5, 2.0, 20.0)))] {
        let mut world = World::new(params());
        world.add_terrain(1, vec![at(0.0, -50.0, -50.0), at(0.0, 50.0, -50.0), at(0.0, 50.0, 50.0), at(0.0, -50.0, 50.0)], vec![[0, 1, 2], [0, 2, 3]]);
        world.add_scenery(2, kerb.0, kerb.1);
        let half = V3::new(0.3, 1.0, 1.0);
        let slid = cube(&mut world, half, 800.0, at(0.3, 2.5, 0.0), V3::Y * 6.0, f64::INFINITY);
        let mut high = 0.0f64;
        for _ in 0..200 {
            step(&mut world, slid, DOWN);
            high = high.max((world.centre_of_mass(slid) - at(0.0, 0.0, 0.0)).x);
        }
        let x = world.centre_of_mass(slid) - at(0.0, 0.0, 0.0);
        println!("{name} kerb: slid against it, at rest with its middle at {x:.4?}, highest {high:.4}");
        assert!(x.y < 4.001 && (x.x - 0.3).abs() < 1e-3, "stopped by the kerb, flat on the ground: {x}");
        assert!(world.centre_of_mass_velocity(slid).length() < 1e-6);
        world.remove_vessel(slid);
        let on = cube(&mut world, half, 800.0, at(0.33, 7.0, 0.0), V3::Y * 9.0, f64::INFINITY);
        for _ in 0..300 {
            step(&mut world, on, DOWN);
        }
        let x = world.centre_of_mass(on) - at(0.0, 0.0, 0.0);
        println!("{name} kerb: slid off it, at rest with its middle at {x:.4?}");
        assert!(x.y > 10.0 && (x.x - 0.3).abs() < 1e-3, "off the kerb's far side and down: {x}");
    }
}

/// What a flat base rests on may have none of the base's own corners over
/// it: a post under its middle, a spike, a ridge, a plate's bare edge.
/// It is held up by them, at their height, and stays.
#[test]
fn it_holds_up_what_overhangs_it() {
    let mut spikes: Mesh = Default::default();
    // A spike's tip is a point: three of them make a stand.
    for (e, n) in [(-1.0, -1.0), (1.2, -0.8), (0.1, 1.1)] {
        let i = spikes.0.len() as u32;
        spikes.0.extend([at(1.0, e, n), at(0.0, e - 0.2, n - 0.2), at(0.0, e + 0.2, n - 0.2), at(0.0, e, n + 0.3)]);
        spikes.1.extend([[i, i + 1, i + 2], [i, i + 3, i + 2], [i, i + 3, i + 1], [i + 1, i + 2, i + 3]]);
    }
    let (mut ridges, mut edges): (Mesh, Mesh) = Default::default();
    for e in [-1.0, 1.0] {
        let i = ridges.0.len() as u32;
        ridges.0.extend([at(1.0, e, -9.0), at(1.0, e, 9.0), at(0.0, e - 0.5, -9.0), at(0.0, e - 0.5, 9.0), at(0.0, e + 0.5, -9.0), at(0.0, e + 0.5, 9.0)]);
        ridges.1.extend([[i, i + 1, i + 2], [i + 1, i + 2, i + 3], [i, i + 4, i + 1], [i + 1, i + 5, i + 4]]);
        let i = edges.0.len() as u32;
        edges.0.extend([at(0.0, e, -9.0), at(1.0, e, -9.0), at(1.0, e, 9.0), at(0.0, e, 9.0)]);
        edges.1.extend([[i, i + 1, i + 2], [i, i + 2, i + 3]]);
    }
    let post = boxed(at(0.0, 0.1, 0.0), V3::new(1.0, 0.4, 0.3));
    let mut failed = Vec::new();
    for (name, mesh) in [("a post", post), ("three spikes", spikes), ("two ridges", ridges), ("two plates' edges", edges)] {
        for down in [0.0, 3.0] {
            let mut world = World::new(params());
            world.add_scenery(1, mesh.0.clone(), mesh.1.clone());
            let v = cube(&mut world, V3::new(0.5, 2.0, 2.0), 2000.0, at(1.501 + down * 0.1, 0.0, 0.0), -V3::X * down, f64::INFINITY);
            let mut low = f64::INFINITY;
            for _ in 0..500 {
                step(&mut world, v, DOWN);
                low = low.min((world.centre_of_mass(v) - at(0.0, 0.0, 0.0)).x);
            }
            let (x, speed, turn) = (world.centre_of_mass(v) - at(0.0, 0.0, 0.0), world.centre_of_mass_velocity(v).length(), world.state(v).angular_velocity.length());
            println!("{name}, set down at {down} m/s: middle {x:.6?} (lowest {low:.6}), {speed:.1e} m/s, {turn:.1e} rad/s");
            if !((x.x - 1.5).abs() < 1e-5 && low > 1.5 - 1e-4 && x.y.abs() < 1e-3 && x.z.abs() < 1e-3 && speed < 1e-6 && turn < 1e-6) {
                failed.push((name, down));
            }
        }
    }
    assert!(failed.is_empty(), "fell through or slid off: {failed:?}");
}

/// Edges that cross in the air, a beam's along two walls' tops: neither has
/// a corner over the other, and they bear on each other.
#[test]
fn edges_bear_on_edges() {
    let mut world = World::new(params());
    for (id, e) in [(1, -1.5), (2, 1.5)] {
        world.add_scenery(id, vec![at(1.0, e, -9.0), at(1.0, e, 9.0), at(0.0, e - 0.5, -9.0), at(0.0, e - 0.5, 9.0), at(0.0, e + 0.5, -9.0), at(0.0, e + 0.5, 9.0)], vec![[0, 1, 2], [1, 2, 3], [0, 4, 1], [1, 5, 4]]);
    }
    // A three-sided beam, an edge down.
    let beam: Vec<V3> = [-3.0, 3.0].iter().flat_map(|&e| [V3::new(-0.2, e, 0.0), V3::new(0.2, e, -0.6), V3::new(0.2, e, 0.6)]).collect();
    let part = PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![beam], mass_kg: 300.0, joint: None, crash_tolerance_m_s: f64::INFINITY };
    let v = world.add_vessel(vec![part], RigidState { position: at(1.21, 0.0, 0.0), velocity: -V3::X, rotation: Q::IDENTITY, angular_velocity: V3::ZERO }, false);
    // Balanced on its edge (what tips it grows from f64's last digits), for
    // a second.
    let place = |world: &World| world.state(v).position - at(0.0, 0.0, 0.0);
    for _ in 0..50 {
        step(&mut world, v, DOWN);
        assert!(place(&world).x > 1.2 - 1e-4, "through");
    }
    assert!((place(&world).x - 1.2).abs() < 1e-5, "on the ridges: {}", place(&world));
    assert_eq!(world.contacts(v).iter().filter(|c| c.impulse_n_s > 1.0).count(), 2, "one point on each ridge");
}

/// Whatever a mesh holds, a step is a step: triangles of no area, corners
/// all in one place or on one line, the same ground five times over, three
/// sheets on one edge, fins and slivers, a vessel begun deep inside. No
/// panic, nothing that is not a number, no solve past its bound, and a
/// vessel is thrown no faster than it fell.
#[test]
fn no_mesh_breaks_the_step() {
    let flat = |up: f64| plate([at(up, -20.0, -20.0), at(up, 20.0, -20.0), at(up, 20.0, 20.0), at(up, -20.0, 20.0)]);
    // Slivers, all from one corner.
    let mut fan = (vec![at(0.0, 0.0, 0.0)], Vec::new());
    for k in 0..=400u32 {
        let a = k as f64 / 400.0 * std::f64::consts::TAU;
        fan.0.push(at(0.001 * (k % 3) as f64, 15.0 * a.cos(), 15.0 * a.sin()));
        if k > 0 {
            fan.1.push(if k % 2 == 0 { [0, k, k + 1] } else { [0, k + 1, k] });
        }
    }
    let worlds: Vec<(&str, Vec<Mesh>)> = vec![
        ("nothing", vec![(vec![], vec![]), (vec![at(0.0, 0.0, 0.0)], vec![[0, 0, 0]])]),
        ("no area", vec![(vec![at(0.0, 0.0, 0.0); 3], vec![[0, 1, 2]]), (vec![at(0.0, 0.0, 0.0), at(0.0, 1.0, 0.0), at(0.0, 2.0, 0.0)], vec![[0, 1, 2]]), flat(-1.0)]),
        ("five times over", (0..5).map(|_| flat(0.0)).collect()),
        ("a millimetre apart", (0..5).map(|k| flat(0.001 * k as f64)).collect()),
        ("three sheets on an edge", vec![(vec![at(0.0, 0.0, -20.0), at(0.0, 0.0, 20.0), at(0.0, 20.0, 0.0), at(0.0, -20.0, 0.0), at(5.0, 0.0, 0.0)], vec![[0, 1, 2], [0, 1, 3], [0, 1, 4]])]),
        ("a triangle twice", vec![(vec![at(0.0, -20.0, -20.0), at(0.0, 20.0, -20.0), at(0.0, 0.0, 20.0)], vec![[0, 1, 2], [0, 1, 2], [2, 1, 0]])]),
        ("slivers", vec![fan]),
        ("inside a box", vec![boxed(at(0.0, 0.0, 0.0), V3::splat(4.0))]),
        ("inside a box its size", vec![boxed(at(2.0, 0.0, 0.0), V3::new(0.5, 1.0, 1.0))]),
    ];
    for terrain in [false, true] {
        for (name, meshes) in &worlds {
            for (up, velocity) in [(2.0, V3::ZERO), (0.45, -V3::X * 3.0), (0.5, V3::Y * 30.0), (3.0, V3::new(-90.0, 5.0, -40.0))] {
                let mut world = World::new(params());
                for (id, (v, t)) in meshes.iter().enumerate() {
                    if terrain {
                        world.add_terrain(id as u64, v.clone(), t.clone());
                    } else {
                        world.add_scenery(id as u64, v.clone(), t.clone());
                    }
                }
                let v = cube(&mut world, V3::new(0.5, 1.0, 1.0), 1000.0, at(up, 0.0, 0.0), velocity, f64::INFINITY);
                let mut fastest = velocity.length();
                for k in 0..200 {
                    // It gains what gravity gives, and no more.
                    fastest += G0 * DT;
                    step(&mut world, v, DOWN);
                    let s = world.state(v);
                    let speed = world.centre_of_mass_velocity(v).length();
                    assert!(s.position.is_finite() && s.rotation.is_finite() && speed.is_finite() && s.angular_velocity.is_finite(), "{name}, terrain {terrain}, step {k}: not numbers");
                    assert!(speed < fastest + 1e-6, "{name}, terrain {terrain}, from {up} m at {velocity}, step {k}: {speed} m/s, more than the {fastest} it can have");
                    let (iterations, _) = world.contact_effort(v);
                    assert!(iterations <= 12 * 40, "{name}: {iterations} iterations");
                }
            }
        }
    }
}
