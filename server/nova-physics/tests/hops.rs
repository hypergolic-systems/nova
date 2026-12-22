//! Two landings that were flown and recorded, of a pod, a tank and an engine
//! on its bell, 4.1 t, SAS on, both hard. In the first it came down leaning
//! and drifting the way it leaned, slowly; it rocked and stood. In the second
//! it drifted fast against its lean, rolled over its bell from the one rim to
//! the other and went over that, as it must: stopping the drift at the foot
//! gives it over twice the energy it takes to lift it over the rim. The
//! ground may take energy out of a rocking craft, but not so much that it
//! saves the second.

mod common;
use common::*;
use nova_physics::*;

const MASS: f64 = 4094.0;
/// About an axis across it, kg m².
const INERTIA: f64 = 5876.0;
/// The centre of mass above the foot, and the bell's rim, m.
const HEIGHT: f64 = 2.36;
const RIM: f64 = 0.41;
/// What its pod's wheels can do about each axis, N m.
const WHEELS: f64 = 5000.0;

/// A body with that mass, inertia and centre of mass on a bell with that rim.
fn craft() -> Vec<PartSpec> {
    let radius = 0.625f64;
    let tall = (12.0 * INERTIA / MASS - 3.0 * radius * radius).sqrt();
    let bottom = HEIGHT - tall / 2.0;
    let joint = JointSpec { at: V3::Y * bottom, axis: V3::Y, node_size: 1, breaking_force_kn: 1e9, breaking_torque_knm: 1e9, surface: false };
    let part = |id, hull, mass_kg| PartSpec { id, parent: None, pose: (V3::ZERO, Q::IDENTITY), hulls: vec![hull], mass_kg, joint: None, crash_tolerance_m_s: f64::INFINITY };
    vec![part(1, prism(24, bottom, 2.0 * HEIGHT - bottom, radius), MASS - 1.0), PartSpec { parent: Some(0), joint: Some(joint), ..part(2, prism(24, 0.0, bottom, RIM), 1.0) }]
}

struct Hop {
    down: f64,
    /// The drift along the way it leans and across that, m/s.
    drift: (f64, f64),
    /// Degrees from the vertical, and the ground's from level, falling the
    /// way it leans.
    lean: f64,
    slope: f64,
    turning: f64,
}

const FIRST: Hop = Hop { down: 5.91, drift: (0.37, -0.08), lean: 4.56, slope: 0.04, turning: 0.003 };
const SECOND: Hop = Hop { down: 5.90, drift: (-1.45, -0.04), lean: 3.06, slope: -0.65, turning: -0.031 };

/// The most it leaned from its contact on, degrees, when it was still (or
/// lay), s, and how fast it turned as it had struck, rad/s.
fn land(hop: &Hop, damping: f64, sas: bool, heading: f64) -> (f64, f64, f64) {
    let mut w = World::new(Params { rocking_damping: damping, ..params() });
    let way = V3::Y * heading.cos() + V3::Z * heading.sin();
    let side = V3::X.cross(way);
    let fall = hop.slope.to_radians().tan();
    let at = |e: f64, n: f64| {
        let p = V3::Y * e + V3::Z * n;
        V3::X * (R - fall * p.dot(way)) + p
    };
    w.add_terrain(1, vec![at(-80.0, -60.0), at(80.0, -60.0), at(0.0, 90.0)], vec![[0, 1, 2]]);
    let parts = craft();
    let rotation = Q::from_scaled_axis(side * hop.lean.to_radians()) * Q::from_rotation_arc(V3::Y, V3::X);
    let low = parts.iter().flat_map(|p| p.hulls.iter().flatten()).map(|&q| rotation * q).map(|q| q.x + fall * q.dot(way)).fold(f64::INFINITY, f64::min);
    let velocity = way * hop.drift.0 + side * hop.drift.1 - V3::X * hop.down;
    let v = w.add_vessel(parts, RigidState { position: V3::X * (R - low + 1e-4), velocity, rotation, angular_velocity: side * hop.turning }, false);
    assert!((w.mass(v) - MASS).abs() < 1.0 && (w.centre_of_mass(v).dot(V3::X) - w.state(v).position.x - HEIGHT * hop.lean.to_radians().cos()).abs() < 0.01);
    let (mut most, mut still, mut struck) = (0.0f64, 0.0, 0.0);
    for k in 0..1500 {
        let s = w.state(v);
        let mut loads = Vec::new();
        if sas {
            // It holds how it leaned as it touched.
            let off = rotation * s.rotation.inverse();
            let (axis, angle) = if off.w < 0.0 { -off } else { off }.to_axis_angle();
            let asked = s.rotation.inverse() * ((axis * angle * 9.0 - s.angular_velocity * 6.0) * INERTIA);
            let most = asked.abs().max_element();
            loads.push(PartLoad { part: 0, at: w.centre_of_mass(v), force: V3::ZERO, torque: s.rotation * asked * (WHEELS / most.max(WHEELS)) });
        }
        w.step(&[VesselInput { handle: v, loads, gravity: -V3::X * G0 }]);
        let s = w.state(v);
        if k == 0 {
            struck = s.angular_velocity.length();
        }
        most = most.max((s.rotation * V3::Y).x.clamp(-1.0, 1.0).acos().to_degrees());
        if s.angular_velocity.length() > 2e-3 {
            still = k as f64 * 0.02;
        }
        if most > 60.0 {
            break;
        }
    }
    (most, still, struck)
}

#[test]
fn the_first_stands_and_the_second_goes_over() {
    for damping in [0.0, ROCKING_DAMPING] {
        for sas in [false, true] {
            for heading in [0.0, 0.13, 1.0, 2.5] {
                let (a, b) = (land(&FIRST, damping, sas, heading), land(&SECOND, damping, sas, heading));
                println!("damping {damping}, SAS {sas}, heading {heading}: the first leans {:.2} degrees at most, still after {:.1} s; the second struck to turn at {:.1} deg/s, {:.1} degrees at most after {:.1} s", a.0, a.1, b.2.to_degrees(), b.0, b.1);
                assert!(a.0 < 8.0 && a.1 < 20.0, "the first did not stand");
                assert!(b.0 > 60.0, "the second was saved, with damping {damping}, SAS {sas}");
            }
        }
    }
}
