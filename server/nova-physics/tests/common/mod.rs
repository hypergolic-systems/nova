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
        ..Params::default()
    }
}

/// A stock-shaped part for the larger test craft (the rapier spike's
/// `rocket.rs`): Nova's full mass, stock's stack nodes (y up the stack),
/// node size, collider radius, `breakingForce` (= `breakingTorque`), kN,
/// `crashTolerance`, m/s, and thrust, N.
#[derive(Clone, Copy, Debug)]
pub struct Def {
    pub name: &'static str,
    pub mass: f64,
    pub top: f64,
    pub bottom: f64,
    pub size: u8,
    pub radius: f64,
    pub stock_break_kn: f64,
    pub crash_m_s: f64,
    pub thrust_n: f64,
    pub gimbal_deg: f64,
}

const RP1: f64 = 0.8; // kg/L, data/Resources/Nova.toml
const LOX: f64 = 1.2;

#[allow(clippy::too_many_arguments)]
const fn def(
    name: &'static str,
    mass: f64,
    top: f64,
    bottom: f64,
    size: u8,
    radius: f64,
    stock_break_kn: f64,
    crash_m_s: f64,
) -> Def {
    Def {
        name,
        mass,
        top,
        bottom,
        size,
        radius,
        stock_break_kn,
        crash_m_s,
        thrust_n: 0.0,
        gimbal_deg: 0.0,
    }
}

pub const POD: Def = def(
    "mk1-3pod",
    2600.0 + 120.0,
    1.19319,
    -0.47924,
    1,
    0.9375,
    22.0,
    20.0,
);
pub const T800: Def = def(
    "fuelTank.long",
    500.0 + 1600.0 * RP1 + 2400.0 * LOX,
    1.875,
    -1.8875,
    1,
    0.625,
    50.0,
    6.0,
);
pub const TD12: Def = def("Decoupler.1", 40.0, 0.05, -0.05, 1, 0.625, 150.0, 6.0);
pub const JUMBO: Def = def(
    "Rockomax64.BW",
    4000.0 + 12800.0 * RP1 + 19200.0 * LOX,
    3.73,
    -3.73,
    2,
    1.25,
    200.0,
    6.0,
);
pub const JUMBO32: Def = def(
    "Rockomax32.BW",
    2000.0 + 6400.0 * RP1 + 9600.0 * LOX,
    1.86,
    -1.86,
    2,
    1.25,
    200.0,
    6.0,
);
pub const MAINSAIL: Def = Def {
    thrust_n: 1_500_000.0,
    gimbal_deg: 2.0,
    ..def(
        "liquidEngineMainsail.v2",
        6000.0,
        1.01359,
        -1.95705,
        2,
        1.2,
        200.0,
        7.0,
    )
};
pub const SKIPPER: Def = Def {
    thrust_n: 650_000.0,
    gimbal_deg: 2.0,
    ..def(
        "engineLargeSkipper.v2",
        3000.0,
        1.013,
        -1.362,
        2,
        1.2,
        200.0,
        8.0,
    )
};
pub const TD37: Def = def("Decoupler.3", 360.0, 0.15, -0.15, 3, 1.875, 150.0, 6.0);
pub const S3_14400: Def = def(
    "Size3LargeTank",
    9000.0 + 28800.0 * RP1 + 43200.0 * LOX,
    3.74,
    -3.74,
    3,
    1.875,
    400.0,
    6.0,
);
/// No bottom node in stock: the bell's length is a guess (the spike's).
pub const MAMMOTH: Def = Def {
    thrust_n: 4_000_000.0,
    gimbal_deg: 2.0,
    ..def(
        "Size3EngineCluster",
        15000.0,
        1.527248,
        -4.0,
        3,
        1.875,
        400.0,
        20.0,
    )
};

/// pod / T800 / TD-12 (40 kg) / Jumbo / Jumbo / Mainsail: ~88 t.
pub fn heavy() -> Vec<Def> {
    vec![POD, T800, TD12, JUMBO, JUMBO, MAINSAIL]
}

/// Pod / T800 / TD-12 / Jumbo-32 / Skipper / TD-37 / 2 x S3-14400 /
/// Mammoth: a three-stage heavy lifter, ~210 t.
pub fn lifter() -> Vec<Def> {
    vec![
        POD, T800, TD12, JUMBO32, SKIPPER, TD37, S3_14400, S3_14400, MAMMOTH,
    ]
}

/// Each part's origin up the stack (root at 0), +Y up.
pub fn stack_origins(defs: &[Def]) -> Vec<f64> {
    let mut y = vec![0.0];
    for i in 1..defs.len() {
        y.push(y[i - 1] + defs[i - 1].bottom - defs[i].top);
    }
    y
}

/// A stack, root (the first) at the top, each part a 16-sided prism between
/// its stack nodes; the joint's node size is the smaller part's, its
/// breaking force and torque the weaker part's.
pub fn stack(defs: &[Def]) -> Vec<PartSpec> {
    let y = stack_origins(defs);
    defs.iter()
        .enumerate()
        .map(|(i, d)| PartSpec {
            id: i as u32 + 1,
            parent: (i > 0).then(|| i - 1),
            pose: (V3::new(0.0, y[i], 0.0), Q::IDENTITY),
            hulls: vec![prism(16, d.bottom, d.top, d.radius)],
            mass_kg: d.mass,
            joint: (i > 0).then(|| {
                let p = &defs[i - 1];
                let brk = d.stock_break_kn.min(p.stock_break_kn);
                JointSpec {
                    at: V3::new(0.0, y[i] + d.top, 0.0),
                    axis: V3::Y,
                    node_size: d.size.min(p.size),
                    breaking_force_kn: brk,
                    breaking_torque_knm: brk,
                    surface: false,
                }
            }),
            crash_tolerance_m_s: d.crash_m_s,
        })
        .collect()
}

/// How far below the root's origin a stack's lowest point is.
pub fn stack_depth(defs: &[Def]) -> f64 {
    let y = stack_origins(defs);
    -(0..defs.len())
        .map(|i| y[i] + defs[i].bottom)
        .fold(f64::INFINITY, f64::min)
}

/// Standard gravity for the flat-ground tests, m/s².
pub const G0: f64 = 9.81;

/// Flat, still ground: the planet's body left at rest, its top at y = 0, a
/// 400 m square slab 2 m thick, as a closed triangle mesh.
pub fn add_flat_ground(world: &mut World, id: u64) {
    let h = 200.0;
    let mut v = Vec::new();
    for x in [-h, h] {
        for y in [-2.0, 0.0] {
            for z in [-h, h] {
                v.push(V3::new(x, y, z));
            }
        }
    }
    // Index = 4·(x high) + 2·(y is top) + (z high); faces wound outward.
    let quads: [[u32; 4]; 6] = [
        [2, 3, 7, 6], // +Y (top)
        [0, 4, 5, 1], // -Y
        [4, 6, 7, 5], // +X
        [0, 1, 3, 2], // -X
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

pub const T400: Def = def(
    "fuelTank",
    250.0 + 800.0 * RP1 + 1200.0 * LOX,
    0.981725,
    -0.9125,
    1,
    0.625,
    50.0,
    6.0,
);
pub const TT38K: Def = def("radialDecoupler", 25.0, 0.3, -0.3, 1, 0.1, 22.0, 8.0);

/// The rapier spike's pancake: pod over 24 T400s over a Mainsail, with
/// eight radial stacks (TT-38K, 20 T400s, a Mainsail) off the core's 18th
/// tank, on surface joints (202 parts). Returns the parts and each part's
/// definition.
pub fn pancake() -> (Vec<PartSpec>, Vec<Def>) {
    let mut defs = vec![POD];
    let mut parent: Vec<Option<usize>> = vec![None];
    // Origin, joint point and axis (child toward parent), and surface.
    let mut at = vec![V3::ZERO];
    let mut joint: Vec<Option<(V3, V3, bool)>> = vec![None];
    let below = |defs: &mut Vec<Def>,
                 parent: &mut Vec<Option<usize>>,
                 at: &mut Vec<V3>,
                 joint: &mut Vec<Option<(V3, V3, bool)>>,
                 p: usize,
                 d: Def| {
        let j = at[p] + V3::new(0.0, defs[p].bottom, 0.0);
        at.push(j - V3::new(0.0, d.top, 0.0));
        joint.push(Some((j, V3::Y, false)));
        defs.push(d);
        parent.push(Some(p));
    };
    let side = |defs: &mut Vec<Def>,
                parent: &mut Vec<Option<usize>>,
                at: &mut Vec<V3>,
                joint: &mut Vec<Option<(V3, V3, bool)>>,
                p: usize,
                d: Def,
                angle: f64| {
        let out = V3::new(angle.cos(), 0.0, angle.sin());
        let j = at[p] + out * defs[p].radius;
        at.push(j + out * d.radius);
        joint.push(Some((j, -out, true)));
        defs.push(d);
        parent.push(Some(p));
    };
    for i in 0..24 {
        below(&mut defs, &mut parent, &mut at, &mut joint, i, T400);
    }
    below(&mut defs, &mut parent, &mut at, &mut joint, 24, MAINSAIL);
    for k in 0..8 {
        let angle = std::f64::consts::TAU * k as f64 / 8.0;
        side(
            &mut defs,
            &mut parent,
            &mut at,
            &mut joint,
            18,
            TT38K,
            angle,
        );
        let d = defs.len() - 1;
        side(&mut defs, &mut parent, &mut at, &mut joint, d, T400, angle);
        for _ in 1..20 {
            let up = defs.len() - 1;
            below(&mut defs, &mut parent, &mut at, &mut joint, up, T400);
        }
        let up = defs.len() - 1;
        below(&mut defs, &mut parent, &mut at, &mut joint, up, MAINSAIL);
    }
    let parts = (0..defs.len())
        .map(|i| {
            let d = &defs[i];
            PartSpec {
                id: i as u32 + 1,
                parent: parent[i],
                pose: (at[i], Q::IDENTITY),
                hulls: vec![prism(16, d.bottom, d.top, d.radius)],
                mass_kg: d.mass,
                joint: joint[i].map(|(j, axis, surface)| {
                    let p = &defs[parent[i].unwrap()];
                    let brk = d.stock_break_kn.min(p.stock_break_kn);
                    JointSpec {
                        at: j,
                        axis,
                        node_size: d.size.min(p.size),
                        breaking_force_kn: brk,
                        breaking_torque_knm: brk,
                        surface,
                    }
                }),
                crash_tolerance_m_s: d.crash_m_s,
            }
        })
        .collect();
    (parts, defs)
}
