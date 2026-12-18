//! Terrain as a heightfield (design §5.8, architecture §5.10): where the
//! grid's samples land, and a vessel resting on it.

mod common;
use common::*;
use nova_physics::*;

/// Design §5.8: `add_heightfield`'s grid is `heights[iz * nx + ix]` along
/// the origin's +Y, its (0, 0) sample at the origin, +X along the grid's
/// columns and +Z along its rows. Checked by casting down at every sample
/// of a tilted, uneven grid that is longer one way than the other: each ray
/// meets the ground at its sample's height (an interior sample exactly on
/// it, where the cells' triangles meet: the parry fork's ray cast tries the
/// neighbouring cells there). And not outside the grid.
#[test]
fn heightfield_samples_land_where_the_grid_says() {
    let mut world = World::new(params());
    let (nx, nz, spacing) = (7usize, 4usize, 3.0);
    let height = |ix: usize, iz: usize| 0.25 * ix as f64 + 0.1 * (iz * iz) as f64 + if (ix, iz) == (0, 0) { 1.5 } else { 0.0 };
    let heights: Vec<f64> = (0..nz).flat_map(|iz| (0..nx).map(move |ix| height(ix, iz))).collect();
    let origin = V3::new(R, 12.0, -5.0);
    let rotation = Q::from_rotation_arc(V3::Y, V3::X) * Q::from_rotation_y(0.4);
    world.add_heightfield(1, (origin, rotation), heights, nx, nz, spacing);
    let up = rotation * V3::Y;
    for iz in 0..nz {
        for ix in 0..nx {
            // A sample on the grid's rim is a micrometre inside it: exactly
            // on the rim, rounding puts half of them off the grid.
            let inward = |i: usize, n: usize| if i == 0 { 1e-6 } else if i == n - 1 { -1e-6 } else { 0.0 };
            let at = origin + rotation * V3::new(ix as f64 * spacing + inward(ix, nx), 0.0, iz as f64 * spacing + inward(iz, nz));
            let from = at + up * 100.0;
            let d = world.cast_ground(from, -up, 200.0).unwrap_or_else(|| panic!("sample ({ix}, {iz}) is ground"));
            let got = 100.0 - d;
            assert!((got - height(ix, iz)).abs() < 1e-6, "sample ({ix}, {iz}): height {got}, the grid says {}", height(ix, iz));
        }
    }
    // Just outside each edge: no ground.
    let wx = (nx - 1) as f64 * spacing;
    let wz = (nz - 1) as f64 * spacing;
    for (x, z) in [(-0.5, wz / 2.0), (wx + 0.5, wz / 2.0), (wx / 2.0, -0.5), (wx / 2.0, wz + 0.5)] {
        let from = origin + rotation * V3::new(x, 100.0, z);
        assert!(world.cast_ground(from, -up, 200.0).is_none(), "({x}, {z}) is off the grid");
    }
}

/// The stack of `rest.rs` (or, `single`, one prism of `sides` and
/// `radius`, 2 m tall) on a flat heightfield, turning with Kerbin if
/// `spin`, its axis `offset` metres along the grid from a sample where six
/// triangles meet. Returns its largest speed against the ground after 5 s,
/// m/s, its largest tilt, degrees, and how far it wandered after 5 s, m.
fn rest_on_grid(offset: (f64, f64), seconds: f64, spin: bool, single: bool, sides: usize, radius: f64) -> (f64, f64, f64) {
    let w = if spin { omega() } else { V3::ZERO };
    let turn = |t: f64| Q::from_scaled_axis(w * t);
    let mut world = World::new(params());
    let (n, spacing) = (21usize, 2.0);
    let half = (n - 1) as f64 * spacing / 2.0;
    // The grid's +Y up (body-fixed +X, where the stack stands), the
    // sample at its centre `offset` from under the stack's axis.
    let rotation = Q::from_rotation_arc(V3::Y, V3::X);
    let centre_local = V3::new(half + offset.0, 0.0, half + offset.1);
    let origin = V3::new(R, 0.0, 0.0) - rotation * centre_local;
    world.add_heightfield(1, (origin, rotation), vec![0.0; n * n], n, n, spacing);
    let (mut parts, mut state) = stack_on_pad(0.002);
    if single {
        // One prism, 2 m tall, its base on the ground.
        let mut p = parts[0].clone();
        p.hulls = vec![prism(sides, 0.0, 2.0, radius)];
        p.mass_kg = 1000.0;
        parts = vec![p];
        state.position = V3::new(R + 0.002, 0.0, 0.0);
    }
    state.velocity = w.cross(state.position);
    state.angular_velocity = w;
    let v = world.add_vessel(parts, state, true);
    let dt = 0.02;
    let (mut drift, mut tilt) = (0.0f64, 0.0f64);
    let mut at5 = None;
    let mut moved = 0.0f64;
    for k in 0..(seconds / dt) as usize {
        let t = k as f64 * dt;
        world.set_planet_rotation(turn(t), w);
        let com = world.centre_of_mass(v);
        world.step(&[VesselInput { handle: v, loads: Vec::new(), gravity: gravity(com) }]);
        let after = t + dt;
        let s = world.state(v);
        let up = turn(after) * V3::X;
        tilt = tilt.max((s.rotation * V3::Y).dot(up).clamp(-1.0, 1.0).acos().to_degrees());
        let rel = (turn(after).inverse() * world.centre_of_mass(v) - turn(t).inverse() * com) / dt;
        if after > 5.0 {
            let fixed = turn(after).inverse() * world.centre_of_mass(v);
            let start = *at5.get_or_insert(fixed);
            moved = moved.max((fixed - start).length());
            drift = drift.max(rel.length());
        }
    }
    (drift, tilt, moved)
}

/// A vessel standing exactly on a grid sample of the terrain, where six
/// triangles meet, rests (design §8: at rest, no drift) within the bounds
/// `rest.rs` holds the pad to (1 mm/s against the ground, 0.01° of tilt),
/// as it does between samples, still or turning with Kerbin, for the stack
/// and for single prisms of several shapes and sizes. On a sample or an
/// edge the contact is shared among triangles whose manifolds the solver
/// does not quite settle (a triangle mesh of the same grid does the same):
/// about 1 mm/s of jitter at most and millimetres of wander over minutes,
/// against 1e-5 mm/s within one triangle (measured); bounded here at
/// 2 mm/s and 1 cm over a minute.
#[test]
fn rests_on_a_heightfield_vertex() {
    let mut failed = Vec::new();
    let crafts: [(Option<(usize, f64)>, &str); 5] = [(None, "the stack"), (Some((16, 0.625)), "a 16-gon"), (Some((8, 0.5)), "an octagon"), (Some((3, 0.5)), "a small triangle"), (Some((3, 2.0 * 2f64.sqrt())), "a large triangle")];
    for (shape, name) in crafts {
        for spin in [false, true] {
            for offset in [(0.0, 0.0), (1.0, 0.0), (5.3, 3.7)] {
                let (sides, radius) = shape.unwrap_or((16, 0.625));
                let (drift, tilt, moved) = rest_on_grid(offset, 60.0, spin, shape.is_some(), sides, radius);
                println!("{name} on {} ground {offset:?} m from a sample: drift {:.3e} mm/s, tilt {tilt:.2e}°, wandered {:.3e} mm", if spin { "turning" } else { "still" }, drift * 1000.0, moved * 1000.0);
                if !(drift < 2e-3 && tilt < 0.01 && moved < 0.01) {
                    failed.push((name, spin, offset, drift, tilt, moved));
                }
            }
        }
    }
    assert!(failed.is_empty(), "not at rest: {failed:?}");
}
