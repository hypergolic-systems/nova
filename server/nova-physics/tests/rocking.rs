//! #228 on Rapier alone, no Nova code: a slender body set upright on a
//! 1.8° slope of fixed ground rocks onto it. By Housner's rocking-block
//! analysis each impact on its other edge keeps about 0.93 of its energy,
//! so successive swings must shrink. A box hull (four base vertices) does
//! (3.99°, 3.45°, 3.03°, ... down to flush); a 16-sided prism hull and
//! Rapier's own cylinder do not: their swings hold or grow (5.08°, 4.97°,
//! 5.28°, then over), with warm starting on or off, with the Coulomb
//! friction model, with 2 to 32 solver iterations, with contact recycling
//! off, and with angular damping up to 1/s (swings of about 4° go on). Any
//! base whose support face has more vertices than a contact feature holds
//! (four) is affected: parry keeps four of them, and a round rim rocks on
//! a changing quadrilateral. Ignored until fixed.

use rapier3d_f64::prelude::*;

/// The tilt from vertical, degrees, after each step of `steps`.
fn rock(base: SharedShape, steps: usize) -> Vec<f64> {
    let mut world = PhysicsWorld::new();
    world.gravity = Vector::new(0.0, -9.81, 0.0);
    world.integration_parameters.dt = 0.02;
    world.integration_parameters.num_solver_iterations = 8;
    let ground = world.insert_body(RigidBodyBuilder::fixed());
    let (a, b) = (0.028, 0.015);
    let g = |x: f64, z: f64| Vector::new(x, a * x + b * z, z);
    world.insert_collider(ColliderBuilder::trimesh(vec![g(-60.0, -60.0), g(0.0, 60.0), g(60.0, -60.0)], vec![[0, 1, 2]]).unwrap().friction(0.8), Some(ground));
    let at = (10.0, -5.0);
    let clear = 0.6 * (a * a + b * b as f64).sqrt() + 0.001;
    let body = world.insert_body(RigidBodyBuilder::dynamic().translation(Vector::new(at.0, a * at.0 + b * at.1 + clear, at.1)).can_sleep(false));
    world.insert_collider(ColliderBuilder::new(base).density(1.0).friction(0.8), Some(body));
    (0..steps)
        .map(|_| {
            world.step();
            (world.bodies[body].rotation() * Vector::Y).dot(Vector::Y).clamp(-1.0, 1.0).acos().to_degrees()
        })
        .collect()
}

/// The peaks of the swings.
fn swings(t: &[f64]) -> Vec<f64> {
    (1..t.len() - 1).filter(|&i| t[i] > t[i - 1] && t[i] >= t[i + 1]).map(|i| t[i]).collect()
}

fn prism(sides: usize, h: f64, r: f64) -> SharedShape {
    let mut pts = Vec::new();
    for k in 0..sides {
        let a = core::f64::consts::TAU * k as f64 / sides as f64;
        for y in [0.0, h] {
            pts.push(Vector::new(r * a.cos(), y, r * a.sin()));
        }
    }
    SharedShape::convex_hull(&pts).unwrap()
}

#[test]
#[ignore = "#228: a many-sided base's rocking does not die out"]
fn rocking_never_grows() {
    let h = 8.0;
    let mut boxed = Vec::new();
    for y in [0.0, h] {
        for x in [-0.6, 0.6] {
            for z in [-0.6, 0.6] {
                boxed.push(Vector::new(x, y, z));
            }
        }
    }
    let mut failed = Vec::new();
    for (name, shape) in [("a box hull", SharedShape::convex_hull(&boxed).unwrap()), ("a 16-sided prism", prism(16, h, 0.6))] {
        let t = rock(shape, 3000);
        let s = swings(&t);
        println!("{name}: swings {:?}, {:.2}° at the end", s.iter().take(12).map(|x| (x * 100.0).round() / 100.0).collect::<Vec<_>>(), t.last().unwrap());
        // Above the slope's 1.8°: each swing no larger than the one before
        // (a hundredth of a degree of slack), and it never goes over.
        let grows = s.windows(2).any(|w| w[0] > 1.9 && w[1] > w[0] + 0.01);
        if grows || *t.last().unwrap() > 5.0 {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "rocking grew: {failed:?}");
}
