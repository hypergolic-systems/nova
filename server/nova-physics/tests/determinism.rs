//! The same inputs give the same bytes (D26): two worlds stepped alike,
//! with contact, agree bit for bit.

mod common;
use common::*;
use nova_physics::*;

fn run() -> Vec<RigidState> {
    let mut world = World::new(params());
    add_pad(&mut world, 7);
    // Dropped from 5 cm, leaning, and pushed sideways near the top: the
    // stack lands, rocks and slides on the turning pad.
    let (parts, mut state) = stack_on_pad(0.05);
    state.rotation = Q::from_rotation_z(0.02) * state.rotation;
    let v = world.add_vessel(parts, state, true);
    let mut out = Vec::new();
    for k in 0..500 {
        let t = k as f64 * 0.02;
        world.set_planet_rotation(planet_rotation(t), omega());
        let g = gravity(world.centre_of_mass(v));
        let s = world.state(v);
        let push = PartLoad {
            part: 0,
            force: s.rotation * V3::new(0.0, 0.0, 2000.0),
            at: s.position,
            torque: V3::new(0.0, 0.0, 50.0),
        };
        world.step(&[VesselInput {
            handle: v,
            loads: vec![push],
            gravity: g,
        }]);
        out.push(world.state(v));
    }
    out
}

fn bits(s: &RigidState) -> [u64; 13] {
    let (p, v, w, q) = (s.position, s.velocity, s.angular_velocity, s.rotation);
    [
        p.x, p.y, p.z, v.x, v.y, v.z, w.x, w.y, w.z, q.x, q.y, q.z, q.w,
    ]
    .map(f64::to_bits)
}

#[test]
fn same_inputs_same_bytes() {
    let (a, b) = (run(), run());
    for (k, (x, y)) in a.iter().zip(&b).enumerate() {
        assert_eq!(bits(x), bits(y), "step {k}");
    }
    // It did move on the pad: the run is not trivially at rest.
    let on_pad = |k: usize| planet_rotation((k + 1) as f64 * 0.02).inverse() * a[k].position;
    let travel = (on_pad(a.len() - 1) - on_pad(0)).length();
    println!("same_inputs_same_bytes: 500 steps identical; moved {travel:.3} m on the pad");
    assert!(travel > 0.0);
}
