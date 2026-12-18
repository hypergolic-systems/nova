//! A body resting on ground carried by a kinematic body that turns about a distant centre
//! (a planet's surface, 600 km out, turning once in 21549.425 s: 175 m/s) stays at rest on
//! it for ten minutes. Recycled contact pairs keep their solver normal and lever arms frozen
//! in world space for as long as the pair barely moves; the ground's arm is 600 km long, so
//! unless the frozen data turns with the kinematic body the contact is driven with a stale
//! arm and normal, and the body slides (by 3 cm/s after a few minutes).

use rapier3d_f64::prelude::*;

fn prism(sides: usize, hh: f64, r: f64) -> Vec<Vector> {
    let mut pts = Vec::new();
    for k in 0..sides {
        let a = core::f64::consts::TAU * k as f64 / sides as f64;
        for y in [-hh, hh] {
            pts.push(Vector::new(r * a.cos(), y, r * a.sin()));
        }
    }
    pts
}

/// The largest speed of the body against the ground (the change of its centre of mass's
/// position in the ground's frame over a step) after it has settled.
fn creep(radius: f64, omega: f64) -> f64 {
    let dt = 0.02;
    let mut world = PhysicsWorld::new();
    world.gravity = Vector::ZERO;
    world.integration_parameters.dt = dt;
    world.integration_parameters.num_solver_iterations = 8;
    world.integration_parameters.normalized_max_linear_velocity = Real::MAX;
    let ground = world.insert_body(RigidBodyBuilder::kinematic_position_based());
    world.insert_collider(
        ColliderBuilder::cuboid(1.0, 20.0, 20.0)
            .translation(Vector::new(radius - 1.0, 0.0, 0.0))
            .mass_properties(MassProperties::default())
            .friction(0.8),
        Some(ground),
    );
    let w = Vector::new(0.0, 0.0, omega);
    let (hh, r) = (4.5, 0.625);
    let p0 = Vector::new(radius + hh + 0.002, 0.0, 0.0);
    let body = world.insert_body(
        RigidBodyBuilder::dynamic()
            .pose(Pose::from_parts(p0, Rotation::from_rotation_arc(Vector::Y, Vector::X)))
            .linvel(w.cross(p0))
            .angvel(w)
            .can_sleep(false),
    );
    world.insert_collider(
        ColliderBuilder::convex_hull(&prism(16, hh, r)).unwrap().density(1000.0).friction(0.8),
        Some(body),
    );
    let turn = |t: f64| Rotation::from_scaled_axis(w * t);
    let mut worst: f64 = 0.0;
    for k in 0..30000 {
        let t = k as f64 * dt;
        world.bodies[ground].set_position(Pose::from_rotation(turn(t)), true);
        world.bodies[ground].set_next_kinematic_position(Pose::from_rotation(turn(t + dt)));
        let b = &mut world.bodies[body];
        let before = b.center_of_mass();
        b.reset_forces(true);
        b.add_force(-before.normalize() * (9.81 * b.mass()), true);
        world.step();
        let after = world.bodies[body].center_of_mass();
        let moved = turn(t + dt).inverse() * after - turn(t).inverse() * before;
        if t > 5.0 {
            worst = worst.max(moved.length() / dt);
        }
    }
    worst
}

#[test]
fn rests_on_ground_turning_about_a_distant_centre() {
    let kerbin = core::f64::consts::TAU / 21549.425;
    let c = creep(600_000.0, kerbin);
    assert!(c < 1e-5, "creeps at {c} m/s");
}
