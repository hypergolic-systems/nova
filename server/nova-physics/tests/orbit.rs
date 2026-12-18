//! A body coasting in orbit on the gravity it is given each step keeps to
//! Kepler's circle and conserves its specific energy.

mod common;
use common::*;
use nova_physics::*;

#[test]
fn coasts_like_kepler() {
    let r0 = R + 100_000.0;
    let speed = (MU / r0).sqrt();
    let period = std::f64::consts::TAU * (r0.powi(3) / MU).sqrt();
    let mut world = World::new(params());
    let part = PartSpec {
        id: 1,
        parent: None,
        pose: (V3::ZERO, Q::IDENTITY),
        hulls: vec![prism(16, -1.0, 1.0, 0.625)],
        mass_kg: 1000.0,
        joint: None,
        crash_tolerance_m_s: 6.0,
    };
    let state = RigidState {
        position: V3::new(r0, 0.0, 0.0),
        velocity: V3::new(0.0, speed, 0.0),
        rotation: Q::IDENTITY,
        angular_velocity: V3::ZERO,
    };
    let v = world.add_vessel(vec![part], state, false);
    let energy = |w: &World| {
        let c = w.centre_of_mass(v);
        let s = w.state(v);
        let vc = s.velocity + s.angular_velocity.cross(c - s.position);
        0.5 * vc.length_squared() - MU / c.length()
    };
    let e0 = energy(&world);
    let steps = (10.0 * period / 0.02).ceil() as usize;
    let (mut dr_max, mut de_max) = (0.0f64, 0.0f64);
    for _ in 0..steps {
        let g = gravity(world.centre_of_mass(v));
        world.step(&[VesselInput {
            handle: v,
            loads: Vec::new(),
            gravity: g,
        }]);
        dr_max = dr_max.max((world.centre_of_mass(v).length() - r0).abs());
        de_max = de_max.max(((energy(&world) - e0) / e0).abs());
    }
    println!("coasts_like_kepler: {steps} steps (10 orbits of {period:.1} s): radius error max {dr_max:.4} m, energy drift max {de_max:.3e}");
    assert!(dr_max < 1.0, "radius off by {dr_max} m");
    assert!(de_max < 1e-6, "energy drift {de_max}");
}
