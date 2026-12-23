//! A craft pinched between two surfaces that leave it no room: the ground's
//! contacts never give it energy (architecture §5.9), whether or not their
//! solution is found.

mod common;
use common::*;
use nova_physics::*;

struct Rng(u64);

impl Rng {
    fn within(&mut self, a: f64, b: f64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        a + (b - a) * ((self.0 >> 11) as f64 / (1u64 << 53) as f64)
    }

    fn turn(&mut self) -> V3 {
        V3::new(self.within(-1.0, 1.0), self.within(-1.0, 1.0), self.within(-1.0, 1.0))
    }
}

/// Gravity on the Mun, m/s².
const G: f64 = 1.63;
/// What is in the ground is brought out of it no faster than this, m/s
/// (`contact::PUSH_OUT_M_S`): that lifts it.
const PUSHED_OUT_M_S: f64 = 0.03;

/// A square of 160 m, `at` metres over the surface in its middle and
/// climbing by these slopes along +Y and +Z.
fn slab(at: f64, slopes: [f64; 2]) -> (Vec<V3>, Vec<[u32; 3]>) {
    const N: u32 = 8;
    let place = |i: u32| (f64::from(i) / f64::from(N) - 0.5) * 160.0;
    let vertices = (0..=N)
        .flat_map(|j| (0..=N).map(move |i| (place(i), place(j))))
        .map(|(y, z)| V3::new(R + at + slopes[0] * y + slopes[1] * z, y, z))
        .collect();
    let cells = (0..N).flat_map(|j| (0..N).map(move |i| j * (N + 1) + i));
    (vertices, cells.flat_map(|a| [[a, a + 1, a + N + 1], [a + 1, a + N + 2, a + N + 1]]).collect())
}

/// The most mechanical energy a craft came to have over what it began with,
/// J/kg, in 3 s.
fn gain(mut w: World, size: [f64; 2], state: RigidState) -> f64 {
    let part = PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![prism(12, -size[1], size[1], size[0])], mass_kg: 1000.0, joint: None, crash_tolerance_m_s: f64::INFINITY };
    let v = w.add_vessel(vec![part], state, false);
    let mass = w.mass(v);
    let energy = |w: &World| {
        let turning = 0.5 * w.angular_momentum(v).dot(w.state(v).angular_velocity) / mass;
        0.5 * w.centre_of_mass_velocity(v).length_squared() + turning + G * (w.centre_of_mass(v).x - R)
    };
    let first = energy(&w);
    let mut most = 0.0f64;
    for _ in 0..150 {
        w.step(&[VesselInput { handle: v, loads: vec![], gravity: V3::X * -G }]);
        most = most.max(energy(&w) - first);
    }
    most
}

/// Slid into where a building's overhang comes down to the ground, and
/// risen into a lip of ground too thin to be in from below: at any slope,
/// attitude and size, with the damping of rocking and without.
#[test]
fn a_craft_with_no_room_is_not_thrown() {
    for damping in [0.0, ROCKING_DAMPING] {
        for seed in 1..=60u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            for _ in 0..5 {
                rng.turn();
            }
            let size = [rng.within(0.3, 1.2), rng.within(0.2, 1.5)];
            let rotation = Q::from_scaled_axis(rng.turn() * 2.0);
            let angular_velocity = rng.turn() * 0.4;
            let speed = rng.within(0.0, 5.0);
            let slopes = [rng.within(-0.6, 0.6), rng.within(-0.6, 0.6)];
            let new = || World::new(Params { rocking_damping: damping, ..params() });

            let mut w = new();
            let fall = rng.within(0.05, 0.6);
            let (v, t) = slab(0.0, slopes.map(|s| 0.1 * s));
            w.add_terrain(1, v, t);
            let (v, t) = slab(6.0 * fall, [-fall, rng.within(-0.1, 0.1)]);
            w.add_scenery(2, v, t);
            // How far it reaches up and down as it lies.
            let along = (rotation * V3::Y).x;
            let half = along.abs() * size[1] + (1.0 - along * along).max(0.0).sqrt() * size[0];
            let position = V3::new(R + half + 0.05, 5.0 - 2.5 * half / fall, 0.0);
            let overhang = (position.y > -75.0).then(|| gain(w, size, RigidState { position, velocity: V3::new(0.0, 2.0 + speed, 0.2), rotation, angular_velocity }));

            let mut w = new();
            let thick = rng.within(0.02, 0.6);
            let (v, t) = slab(0.0, slopes);
            w.add_terrain(1, v, t);
            let (v, t) = slab(-thick, slopes.map(|s| s + rng.within(-0.5, 0.5)));
            w.add_scenery(2, v, t);
            let position = V3::X * (R - thick - 1.3 * size[0].hypot(size[1]) - 0.2);
            let lip = gain(w, size, RigidState { position, velocity: V3::new(speed, rng.within(-1.0, 1.0), rng.within(-1.0, 1.0)), rotation, angular_velocity });

            // In the lip gravity may go on pulling at a craft that is held: its
            // speed is then a fall's, never more.
            let fallen = 0.5 * (G * 3.0) * (G * 3.0);
            for (what, gained, most) in [("under an overhang", overhang.unwrap_or(0.0), 0.0), ("in a lip", lip, fallen)] {
                assert!(gained <= most + G * PUSHED_OUT_M_S * 3.0 + 0.01, "seed {seed}, damping {damping}, {what}: it gained {gained} J/kg");
            }
        }
    }
}

/// A roof of 5 m over a cave whose air goes far down: what is in that air is
/// not in the ground over it, also where it is so large and slanted that its
/// bounds reach the roof's top; what stands on the roof stands.
#[test]
fn what_is_under_a_roof_is_not_in_the_ground_over_it() {
    const ROOF_M: f64 = 5.0;
    let slopes = [0.5, 0.3];
    let hull = || vec![PartSpec { id: 1, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![prism(12, -8.0, 8.0, 2.0)], mass_kg: 1000.0, joint: None, crash_tolerance_m_s: f64::INFINITY }];
    let start = |x: f64| RigidState { position: V3::X * (R + x), velocity: V3::ZERO, rotation: Q::from_scaled_axis(V3::Z * -0.5), angular_velocity: V3::ZERO };
    let after = |rock_m: f64, x: f64, steps: usize| {
        let mut w = World::new(params());
        let (v, t) = slab(0.0, slopes);
        let rock = vec![rock_m; v.len()];
        w.add_ground(1, &GroundMesh::terrain_over_air(&v, &t, &rock).unwrap());
        let (v, mut t) = slab(-ROOF_M, slopes);
        t.iter_mut().for_each(|t| t.swap(1, 2));
        w.add_scenery(2, v, t);
        let v = w.add_vessel(hull(), start(x), false);
        for _ in 0..steps {
            w.step(&[VesselInput { handle: v, loads: vec![], gravity: V3::X * -G }]);
        }
        w.state(v)
    };
    // As far under the rock as it can be and have the roof's top in its
    // bounds.
    let under = -ROOF_M - 8.5;
    let fallen = after(ROOF_M, under, 100);
    assert!((fallen.position.x - (R + under - 0.5 * G * 4.0)).abs() < 0.1, "it fell {} m", R + under - fallen.position.x);
    assert!(fallen.angular_velocity.length() < 1e-9, "and touched nothing");
    assert!(after(f64::INFINITY, under, 100).position.x > fallen.position.x + 1.0, "ground with no cave under it lifts it");
    // Also at the very edge of an opening, where the rock comes to nothing.
    for rock_m in [ROOF_M, 0.0] {
        assert_eq!(after(rock_m, 9.0, 200).position, after(f64::INFINITY, 9.0, 200).position, "on the roof it is ground like any other");
    }
}
