//! Test craft and ground: the rapier spike's `small()` stack (Mk1-3 pod,
//! FL-T800, FL-T400, LV-T45 at their stock node heights and Nova's full
//! masses), each part a 16-sided prism between its stack nodes, and a pad
//! on Kerbin's equator.
#![allow(dead_code)]

use nova_physics::*;

/// Kerbin (stock): gravitational parameter, m³/s², radius, m, and sidereal
/// rotation period, s.
pub const MU: f64 = 3.5316e12;
pub const R: f64 = 600_000.0;
pub const SIDEREAL_S: f64 = 21_549.425;

/// The planet's spin, rad/s, about +Z (north).
pub fn omega() -> V3 {
    V3::new(0.0, 0.0, std::f64::consts::TAU / SIDEREAL_S)
}

/// The planet's rotation at `t` seconds.
pub fn planet_rotation(t: f64) -> Q {
    Q::from_scaled_axis(omega() * t)
}

/// Point-mass gravity at `x`, m/s².
pub fn gravity(x: V3) -> V3 {
    -x * (MU / x.length().powi(3))
}

/// (name, mass kg, top y, bottom y, radius m, stock breakingForce kN, crashTolerance m/s)
const SMALL: [(&str, f64, f64, f64, f64, f64, f64); 4] = [
    (
        "mk1-3pod",
        2600.0 + 120.0,
        1.19319,
        -0.47924,
        0.9375,
        22.0,
        20.0,
    ),
    (
        "fuelTank.long",
        500.0 + 1600.0 * 0.8 + 2400.0 * 1.2,
        1.875,
        -1.8875,
        0.625,
        50.0,
        6.0,
    ),
    (
        "fuelTank",
        250.0 + 800.0 * 0.8 + 1200.0 * 1.2,
        0.981725,
        -0.9125,
        0.625,
        50.0,
        6.0,
    ),
    ("liquidEngine2.v2", 1500.0, 0.0, -1.63, 0.6, 22.0, 7.0),
];

pub fn prism(sides: usize, bottom: f64, top: f64, r: f64) -> Vec<V3> {
    let mut pts = Vec::new();
    for k in 0..sides {
        let a = std::f64::consts::TAU * k as f64 / sides as f64;
        for y in [bottom, top] {
            pts.push(V3::new(r * a.cos(), y, r * a.sin()));
        }
    }
    pts
}

/// The four-part stack, root (the pod) first, +Y up the stack. Returns the
/// parts and how far below the root's origin its lowest point is.
pub fn small() -> (Vec<PartSpec>, f64) {
    let mut parts = Vec::new();
    let mut y = 0.0;
    for (i, &(_, mass, top, bottom, r, brk, crash)) in SMALL.iter().enumerate() {
        if i > 0 {
            let p = SMALL[i - 1];
            y += p.3 - top;
        }
        let joint = (i > 0).then(|| JointSpec {
            at: V3::new(0.0, y + top, 0.0),
            axis: V3::Y,
            node_size: 1,
            breaking_force_kn: brk.min(SMALL[i - 1].5),
            breaking_torque_knm: brk.min(SMALL[i - 1].5),
            surface: false,
        });
        parts.push(PartSpec {
            id: i as u32 + 1,
            parent: (i > 0).then(|| i - 1),
            pose: (V3::new(0.0, y, 0.0), Q::IDENTITY),
            hulls: vec![prism(16, bottom, top, r)],
            mass_kg: mass,
            joint,
            crash_tolerance_m_s: crash,
        });
    }
    let low = -(y + SMALL[3].3);
    (parts, low)
}

pub fn total_mass(parts: &[PartSpec]) -> f64 {
    parts.iter().map(|p| p.mass_kg).sum()
}

/// A 40 m square pad, 2 m thick, its top at the surface on the equator
/// under body-fixed +X, as a closed triangle mesh in body-fixed axes.
pub fn add_pad(world: &mut World, id: u64) {
    let (x0, x1, h) = (R - 2.0, R, 20.0);
    let mut v = Vec::new();
    for x in [x0, x1] {
        for y in [-h, h] {
            for z in [-h, h] {
                v.push(V3::new(x, y, z));
            }
        }
    }
    // Index = 4·(x is top) + 2·(y high) + (z high); faces wound outward.
    let quads: [[u32; 4]; 6] = [
        [4, 6, 7, 5], // +X (top)
        [0, 1, 3, 2], // -X
        [2, 3, 7, 6], // +Y
        [0, 4, 5, 1], // -Y
        [1, 5, 7, 3], // +Z
        [0, 2, 6, 4], // -Z
    ];
    let mut t = Vec::new();
    for [a, b, c, d] in quads {
        t.push([a, b, c]);
        t.push([a, c, d]);
    }
    world.add_scenery(id, v, t);
}

/// The stack standing on the pad at t = 0, its base `gap` above the pad,
/// turning with the planet.
pub fn stack_on_pad(gap: f64) -> (Vec<PartSpec>, RigidState) {
    let (parts, low) = small();
    let position = V3::new(R + low + gap, 0.0, 0.0);
    let state = RigidState {
        position,
        velocity: omega().cross(position),
        rotation: Q::from_rotation_arc(V3::Y, V3::X),
        angular_velocity: omega(),
    };
    (parts, state)
}

pub fn params() -> Params {
    Params {
        dt: 0.02,
        solver_iterations: 8,
    }
}
