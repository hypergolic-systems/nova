//! State vectors to Keplerian elements, in f64 (architecture D16).
//!
//! The elements are `nova_sim::OrbitalElements`, so `nova-sim`'s propagation
//! applies to them. That propagation covers closed orbits only; for an
//! escape trajectory the elements returned here are still correct but
//! nothing in the skeleton propagates them.

use nova_sim::{OrbitalElements, Vec3d};
use std::f64::consts::TAU;

const TINY: f64 = 1e-11;

fn angle(a: Vec3d, b: Vec3d) -> f64 {
    let d = a.norm() * b.norm();
    if d == 0.0 {
        0.0
    } else {
        (a.dot(b) / d).clamp(-1.0, 1.0).acos()
    }
}

/// Osculating elements of a body at `position` (m) moving at `velocity`
/// (m/s) relative to a primary with gravitational parameter `mu`, at `ut`.
/// Returns `None` for a degenerate state (at the centre, or not moving
/// sideways at all).
pub fn from_state(mu: f64, position: [f64; 3], velocity: [f64; 3], ut: f64) -> Option<OrbitalElements> {
    let r = Vec3d::new(position[0], position[1], position[2]);
    let v = Vec3d::new(velocity[0], velocity[1], velocity[2]);
    let rn = r.norm();
    let h = r.cross(v);
    let hn = h.norm();
    // Written with negations so that NaN fails every test.
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    let degenerate = !(mu > 0.0) || !(rn > 0.0) || !(hn > 0.0) || !hn.is_finite();
    if degenerate {
        return None;
    }
    let energy = v.norm_squared() / 2.0 - mu / rn;
    if energy.abs() < TINY {
        return None; // parabolic: no semi-major axis
    }
    let semi_major_axis = -mu / (2.0 * energy);
    let e_vec = (r * (v.norm_squared() - mu / rn) - v * r.dot(v)) / mu;
    let eccentricity = e_vec.norm();
    let inclination = (h.z / hn).clamp(-1.0, 1.0).acos();

    // Ascending node direction; +X when the orbit is equatorial.
    let n = Vec3d::new(-h.y, h.x, 0.0);
    let equatorial = n.norm() < TINY * hn;
    let node = if equatorial { Vec3d::new(1.0, 0.0, 0.0) } else { n };
    let lan = if equatorial { 0.0 } else { n.y.atan2(n.x).rem_euclid(TAU) };

    // Angle from the node to `x`, measured in the direction of motion.
    let from_node = |x: Vec3d| -> f64 {
        let a = angle(node, x);
        if node.cross(x).dot(h) < 0.0 {
            TAU - a
        } else {
            a
        }
    };

    let circular = eccentricity < TINY;
    let arg_periapsis = if circular { 0.0 } else { from_node(e_vec) };
    let true_anomaly = if circular {
        from_node(r)
    } else {
        let nu = angle(e_vec, r);
        if r.dot(v) < 0.0 {
            TAU - nu
        } else {
            nu
        }
    };

    let mean_anomaly = if eccentricity < 1.0 {
        let half = true_anomaly / 2.0;
        let ea = 2.0 * ((1.0 - eccentricity).sqrt() * half.sin()).atan2((1.0 + eccentricity).sqrt() * half.cos());
        (ea - eccentricity * ea.sin()).rem_euclid(TAU)
    } else {
        let half = true_anomaly / 2.0;
        let ha = 2.0 * (((eccentricity - 1.0) / (eccentricity + 1.0)).sqrt() * half.tan()).atanh();
        eccentricity * ha.sinh() - ha
    };

    Some(OrbitalElements {
        semi_major_axis,
        eccentricity,
        inclination,
        lan,
        arg_periapsis,
        mean_anomaly_at_epoch: mean_anomaly,
        epoch: ut,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MU: f64 = 3.5316e12;

    fn close(a: Vec3d, b: [f64; 3], tol: f64) -> bool {
        (a - Vec3d::new(b[0], b[1], b[2])).norm() < tol
    }

    /// The derived elements reproduce the state they came from: position at
    /// the epoch, and position a short time later to first order in velocity.
    #[test]
    fn elements_reproduce_the_state_vector_they_were_derived_from() {
        let cases: &[([f64; 3], [f64; 3])] = &[
            ([700_000.0, 0.0, 0.0], [0.0, 2246.1, 0.0]),          // circular equatorial
            ([700_000.0, 0.0, 0.0], [0.0, 2600.0, 0.0]),          // elliptical, at periapsis
            ([0.0, 800_000.0, 100_000.0], [-1900.0, 300.0, 900.0]), // inclined, eccentric
            ([-650_000.0, 200_000.0, -50_000.0], [-500.0, -2100.0, 400.0]),
            ([700_000.0, 0.0, 0.0], [0.0, -2246.1, 0.0]),         // retrograde equatorial
            ([0.0, 0.0, 900_000.0], [1900.0, 0.0, 0.0]),          // polar, over the pole
            ([700_000.0, 10_000.0, 0.0], [300.0, 2200.0, 0.0]),   // equatorial, eccentric
        ];
        for (r, v) in cases {
            let el = from_state(MU, *r, *v, 1234.5).expect("orbit");
            assert!(el.eccentricity < 1.0, "test cases are closed orbits");
            assert!(close(el.position_at(MU, 1234.5), *r, 1e-3), "{r:?} {v:?} -> {el:?}");
            let dt = 0.01;
            let moved = [r[0] + v[0] * dt, r[1] + v[1] * dt, r[2] + v[2] * dt];
            assert!(close(el.position_at(MU, 1234.5 + dt), moved, 1e-3), "{r:?} {v:?} -> {el:?}");
            // Vis-viva: the semi-major axis carries the state's energy.
            let rn = Vec3d::new(r[0], r[1], r[2]).norm();
            let v2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
            assert!((v2 - MU * (2.0 / rn - 1.0 / el.semi_major_axis)).abs() < 1e-6 * v2);
        }
    }

    #[test]
    fn degenerate_states_have_no_orbit() {
        assert!(from_state(MU, [0.0; 3], [1.0, 0.0, 0.0], 0.0).is_none());
        assert!(from_state(MU, [700_000.0, 0.0, 0.0], [10.0, 0.0, 0.0], 0.0).is_none()); // radial
        assert!(from_state(MU, [700_000.0, 0.0, 0.0], [0.0; 3], 0.0).is_none());
        assert!(from_state(0.0, [700_000.0, 0.0, 0.0], [0.0, 2000.0, 0.0], 0.0).is_none());
    }

    #[test]
    fn an_escape_trajectory_has_negative_semi_major_axis() {
        let el = from_state(MU, [700_000.0, 0.0, 0.0], [0.0, 4000.0, 0.0], 0.0).unwrap();
        assert!(el.eccentricity > 1.0 && el.semi_major_axis < 0.0);
    }
}
