//! Kepler orbits in f64: state vectors to elements (architecture D16) and
//! elements to state vectors at any time, for closed and open orbits alike.
//!
//! The elements are [`OrbitalElements`], whose own `position_at` covers
//! closed orbits only and gives no velocity; what the server propagates and
//! the autopilot plans on goes through [`state_at`], which agrees with it
//! where both apply (tested below).
//!
//! Conventions, which are KSP's: the reference plane is XY with +Z north;
//! a hyperbolic orbit has a negative semi-major axis and its mean anomaly
//! is `e·sinh H − H`.

use crate::{OrbitalElements, Vec3d};
use std::f64::consts::{PI, TAU};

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

/// The rotation from the perifocal frame (x to periapsis, z along the
/// angular momentum) to the inertial one: `Rz(lan)·Rx(inc)·Rz(argp)`,
/// as its first two columns.
fn perifocal_axes(el: &OrbitalElements) -> (Vec3d, Vec3d) {
    let (sl, cl) = el.lan.sin_cos();
    let (si, ci) = el.inclination.sin_cos();
    let (sw, cw) = el.arg_periapsis.sin_cos();
    (
        Vec3d::new(cl * cw - sl * sw * ci, sl * cw + cl * sw * ci, sw * si),
        Vec3d::new(-cl * sw - sl * cw * ci, -sl * sw + cl * cw * ci, cw * si),
    )
}

/// Mean motion, rad/s; for a hyperbola the rate of its mean anomaly.
pub fn mean_motion(mu: f64, el: &OrbitalElements) -> f64 {
    let a = el.semi_major_axis.abs();
    (mu / (a * a * a)).sqrt()
}

/// `E − e·sin E = m` for `0 <= e < 1`: Newton's method kept inside a
/// bracket, so it converges for every eccentricity below 1.
fn eccentric_anomaly(m: f64, e: f64) -> f64 {
    let m = (m + PI).rem_euclid(TAU) - PI;
    // The root has the sign of m and lies between m and m + e·sign(m).
    let (mut lo, mut hi) = if m >= 0.0 { (m, m + e) } else { (m - e, m) };
    let mut x = if e < 0.8 { m } else { m + e * m.signum() * 0.85 };
    for _ in 0..64 {
        let f = x - e * x.sin() - m;
        if f > 0.0 {
            hi = x;
        } else {
            lo = x;
        }
        let d = 1.0 - e * x.cos();
        let mut next = x - f / d;
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(next > lo && next < hi) {
            next = 0.5 * (lo + hi);
        }
        if (next - x).abs() <= 1e-15 * (1.0 + x.abs()) {
            return next;
        }
        x = next;
    }
    x
}

/// `e·sinh H − H = m` for `e > 1`, by Newton's method from a start that is
/// on the far side of the root, where the function is convex.
fn hyperbolic_anomaly(m: f64, e: f64) -> f64 {
    let s = m.signum();
    let m = m.abs();
    // e·sinh H − H >= (e − 1)·sinh H, so asinh(m / (e − 1)) is at or beyond
    // the root; ln(2m/e + 1.8) is the usual start for large m.
    let mut x = (m / (e - 1.0)).asinh().min((2.0 * m / e + 1.8).ln().max(0.0) + 1.0);
    for _ in 0..128 {
        let f = e * x.sinh() - x - m;
        let d = e * x.cosh() - 1.0;
        let next = (x - f / d).max(0.0);
        if (next - x).abs() <= 1e-15 * (1.0 + x.abs()) {
            return s * next;
        }
        x = next;
    }
    s * x
}

/// Position (m) and velocity (m/s) at `ut` on the orbit `el` about a
/// primary with gravitational parameter `mu`, in the primary's inertial
/// frame. `None` if the elements are not an orbit (a parabola, a negative
/// eccentricity, a number that is not finite).
pub fn state_at(mu: f64, el: &OrbitalElements, ut: f64) -> Option<([f64; 3], [f64; 3])> {
    let (a, e) = (el.semi_major_axis, el.eccentricity);
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(mu > 0.0) || !a.is_finite() || !(e >= 0.0) || !e.is_finite() || !ut.is_finite() {
        return None;
    }
    let n = mean_motion(mu, el);
    let m = el.mean_anomaly_at_epoch + n * (ut - el.epoch);
    let (x, y, vx, vy) = if e < 1.0 && a > 0.0 {
        let ea = eccentric_anomaly(m, e);
        let (s, c) = ea.sin_cos();
        let b = (1.0 - e * e).sqrt();
        let r = a * (1.0 - e * c);
        let k = (mu * a).sqrt() / r;
        (a * (c - e), a * b * s, -k * s, k * b * c)
    } else if e > 1.0 && a < 0.0 {
        let h = hyperbolic_anomaly(m, e);
        let (s, c) = (h.sinh(), h.cosh());
        let b = (e * e - 1.0).sqrt();
        let r = a * (1.0 - e * c);
        let k = (mu * -a).sqrt() / r;
        (a * (c - e), -a * b * s, -k * s, k * b * c)
    } else {
        return None;
    };
    let (p, q) = perifocal_axes(el);
    let r = p * x + q * y;
    let v = p * vx + q * vy;
    let out = ([r.x, r.y, r.z], [v.x, v.y, v.z]);
    out.0.iter().chain(&out.1).all(|c| c.is_finite()).then_some(out)
}

/// Distance from the primary's centre at `ut`, m: [`state_at`]'s, straight
/// from the anomaly, so that on a circle it is the semi-major axis exactly
/// at every time. `None` where [`state_at`] has no answer.
pub fn distance_at(mu: f64, el: &OrbitalElements, ut: f64) -> Option<f64> {
    let (a, e) = (el.semi_major_axis, el.eccentricity);
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(mu > 0.0) || !a.is_finite() || !(e >= 0.0) || !e.is_finite() || !ut.is_finite() {
        return None;
    }
    let m = el.mean_anomaly_at_epoch + mean_motion(mu, el) * (ut - el.epoch);
    let r = if e < 1.0 && a > 0.0 {
        a * (1.0 - e * eccentric_anomaly(m, e).cos())
    } else if e > 1.0 && a < 0.0 {
        a * (1.0 - e * hyperbolic_anomaly(m, e).cosh())
    } else {
        return None;
    };
    r.is_finite().then_some(r)
}

/// Whether the orbit is closed (an ellipse).
pub fn closed(el: &OrbitalElements) -> bool {
    el.eccentricity < 1.0 && el.semi_major_axis > 0.0
}

/// Period of a closed orbit, seconds; infinite for an open one.
pub fn period(mu: f64, el: &OrbitalElements) -> f64 {
    if closed(el) {
        TAU / mean_motion(mu, el)
    } else {
        f64::INFINITY
    }
}

/// Distance of the periapsis from the primary's centre, m.
pub fn periapsis(el: &OrbitalElements) -> f64 {
    el.semi_major_axis * (1.0 - el.eccentricity)
}

/// Distance of the apoapsis from the primary's centre, m; infinite for an
/// open orbit.
pub fn apoapsis(el: &OrbitalElements) -> f64 {
    if closed(el) {
        el.semi_major_axis * (1.0 + el.eccentricity)
    } else {
        f64::INFINITY
    }
}

/// The time of a periapsis passage: the latest at or before `ut` for a
/// closed orbit, the only one for an open orbit.
pub fn periapsis_time(mu: f64, el: &OrbitalElements, ut: f64) -> f64 {
    let n = mean_motion(mu, el);
    let tp = el.epoch - el.mean_anomaly_at_epoch / n;
    if closed(el) {
        let p = TAU / n;
        tp + ((ut - tp) / p).floor() * p
    } else {
        tp
    }
}

/// The first time after `after` at which the orbit is at distance `radius`
/// from the primary, going outward (`outbound`) or inward. `None` if it
/// never is: the radius is outside the orbit's range, or an open orbit has
/// already passed it.
pub fn radius_crossing(mu: f64, el: &OrbitalElements, radius: f64, outbound: bool, after: f64) -> Option<f64> {
    let (a, e) = (el.semi_major_axis, el.eccentricity);
    let is_closed = closed(el);
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(radius > 0.0) || !(e > 0.0) || !(is_closed || (e > 1.0 && a < 0.0)) {
        return None;
    }
    if radius < periapsis(el) || radius > apoapsis(el) {
        return None;
    }
    let n = mean_motion(mu, el);
    // Time from periapsis to the outbound crossing.
    let dt = if is_closed {
        let cos_e = ((1.0 - radius / a) / e).clamp(-1.0, 1.0);
        let ea = cos_e.acos();
        (ea - e * ea.sin()) / n
    } else {
        let cosh_h = ((1.0 - radius / a) / e).max(1.0);
        let h = cosh_h.acosh();
        (e * h.sinh() - h) / n
    };
    let dt = if outbound { dt } else { -dt };
    let tp = periapsis_time(mu, el, after);
    if is_closed {
        let p = TAU / n;
        // Candidates in the orbit that holds `after` and the two around it.
        [-1.0, 0.0, 1.0, 2.0].iter().map(|k| tp + dt + k * p).find(|t| *t > after)
    } else {
        Some(tp + dt).filter(|t| *t > after)
    }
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

    fn v(a: [f64; 3]) -> Vec3d {
        Vec3d::new(a[0], a[1], a[2])
    }

    /// Elements and state vectors are inverses of each other, for closed
    /// and open orbits, at the epoch and long after.
    #[test]
    fn state_at_inverts_from_state_for_ellipses_and_hyperbolas() {
        let cases: &[([f64; 3], [f64; 3])] = &[
            ([700_000.0, 0.0, 0.0], [0.0, 2246.1, 0.0]),
            ([0.0, 800_000.0, 100_000.0], [-1900.0, 300.0, 900.0]),
            ([-650_000.0, 200_000.0, -50_000.0], [-500.0, -2100.0, 400.0]),
            ([700_000.0, 0.0, 0.0], [0.0, 4000.0, 0.0]),                 // hyperbola at periapsis
            ([0.0, 900_000.0, 300_000.0], [-3900.0, 1200.0, 700.0]),     // hyperbola, inclined
            ([5_000_000.0, 1_000_000.0, 0.0], [-1500.0, -200.0, 50.0]),  // hyperbola, inbound
            ([700_000.0, 0.0, 0.0], [10.0, 3170.0, 0.0]),                // e = 0.99
        ];
        for (r, vel) in cases {
            let el = from_state(MU, *r, *vel, 500.0).expect("orbit");
            let (r0, v0) = state_at(MU, &el, 500.0).expect("state");
            assert!(close(v(r0), *r, 1e-4), "{r:?} -> {r0:?} ({el:?})");
            assert!(close(v(v0), *vel, 1e-7), "{vel:?} -> {v0:?} ({el:?})");
            // Propagate, derive elements there, and propagate back.
            for dt in [10.0, 1234.5, 50_000.0] {
                let (r1, v1) = state_at(MU, &el, 500.0 + dt).unwrap();
                let el1 = from_state(MU, r1, v1, 500.0 + dt).unwrap();
                let (r2, _) = state_at(MU, &el1, 500.0).unwrap();
                let scale = v(r1).norm().max(v(*r).norm());
                assert!(close(v(r2), *r, 1e-8 * scale), "there and back: {r:?} -> {r2:?} (dt {dt})");
                // Energy and angular momentum are constants of the motion.
                let e0 = v(*vel).norm_squared() / 2.0 - MU / v(*r).norm();
                let e1 = v(v1).norm_squared() / 2.0 - MU / v(r1).norm();
                assert!((e0 - e1).abs() < 1e-9 * e0.abs().max(1.0), "energy {e0} -> {e1}");
                let (h0, h1) = (v(*r).cross(v(*vel)), v(r1).cross(v(v1)));
                assert!((h0 - h1).norm() < 1e-9 * h0.norm());
            }
        }
    }

    #[test]
    fn state_at_agrees_with_nova_sim_on_closed_orbits_and_with_the_analytic_circle() {
        let el = OrbitalElements {
            semi_major_axis: 1_000_000.0,
            eccentricity: 0.3,
            inclination: 0.4,
            lan: 1.1,
            arg_periapsis: 2.2,
            mean_anomaly_at_epoch: 0.7,
            epoch: 100.0,
        };
        for k in 0..500 {
            let ut = 100.0 + k as f64 * 977.7;
            let theirs = el.position_at(MU, ut);
            let (r, _) = state_at(MU, &el, ut).unwrap();
            assert!((v(r) - theirs).norm() < 1e-6, "at {ut}: {r:?} against {theirs:?}");
        }
        // A circle of radius r: angle n·t, speed sqrt(mu/r), a year on.
        let r = 700_000.0;
        let c = OrbitalElements::circular(r);
        let n = (MU / (r * r * r)).sqrt();
        for ut in [0.0, 1.0, 1900.0, 9_203_545.0] {
            let (p, vel) = state_at(MU, &c, ut).unwrap();
            let want = [r * (n * ut).cos(), r * (n * ut).sin(), 0.0];
            assert!(close(v(p), want, 1e-3), "at {ut}: {p:?} against {want:?}");
            assert!((v(vel).norm() - (MU / r).sqrt()).abs() < 1e-9);
        }
        assert!((period(MU, &c) - TAU / n).abs() < 1e-9);
    }

    #[test]
    fn distance_at_is_the_length_of_the_position_and_a_circles_is_its_radius_exactly() {
        let mu = 1.1723328e18;
        for (a, e) in [(1.4e10, 0.0), (1.4e10, 0.4), (2.0e10, 0.97), (-3.0e9, 1.3), (-1.0e10, 4.0)] {
            let el = OrbitalElements { eccentricity: e, inclination: 0.4, lan: 1.1, arg_periapsis: 2.0, mean_anomaly_at_epoch: 0.3, ..OrbitalElements::circular(a) };
            for k in -20..20 {
                let ut = k as f64 * 7.3e5;
                let (p, _) = state_at(mu, &el, ut).unwrap();
                let r = distance_at(mu, &el, ut).unwrap();
                assert!((r / (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - 1.0).abs() < 1e-12);
                assert!(e != 0.0 || r == a);
            }
        }
        assert_eq!(distance_at(mu, &OrbitalElements { eccentricity: 1.0, ..OrbitalElements::circular(1.0e10) }, 0.0), None);
    }

    #[test]
    fn radius_crossings_are_on_the_radius_in_the_stated_direction_and_after_the_stated_time() {
        let ellipse = from_state(MU, [700_000.0, 0.0, 0.0], [0.0, 2900.0, 0.0], 0.0).unwrap();
        let hyperbola = from_state(MU, [700_000.0, 0.0, 0.0], [300.0, 4000.0, 0.0], 0.0).unwrap();
        for el in [ellipse, hyperbola] {
            for after in [0.0, 400.0, 5000.0, 123_456.0] {
                for outbound in [true, false] {
                    let radius = 1_000_000.0;
                    let Some(t) = radius_crossing(MU, &el, radius, outbound, after) else {
                        assert!(!closed(&el), "a closed orbit always comes round again");
                        continue;
                    };
                    assert!(t > after);
                    let (r, vel) = state_at(MU, &el, t).unwrap();
                    assert!((v(r).norm() - radius).abs() < 1e-3, "{}", v(r).norm());
                    assert_eq!(v(r).dot(v(vel)) > 0.0, outbound);
                    if closed(&el) {
                        assert!(t - after <= period(MU, &el) + 1e-6, "the first such crossing");
                    }
                }
            }
            assert!(radius_crossing(MU, &el, 100.0, true, 0.0).is_none(), "below periapsis");
        }
        assert!(radius_crossing(MU, &ellipse, 1.0e9, true, 0.0).is_none(), "above apoapsis");
        // An open orbit passes a radius outward once.
        let t = radius_crossing(MU, &hyperbola, 1_000_000.0, true, 0.0).unwrap();
        assert!(radius_crossing(MU, &hyperbola, 1_000_000.0, true, t + 1.0).is_none());
    }

    #[test]
    fn elements_that_are_not_an_orbit_have_no_state() {
        let mut el = OrbitalElements::circular(700_000.0);
        assert!(state_at(MU, &el, f64::NAN).is_none());
        el.eccentricity = 1.0;
        assert!(state_at(MU, &el, 0.0).is_none());
        el.eccentricity = 1.5; // with a positive semi-major axis
        assert!(state_at(MU, &el, 0.0).is_none());
        el.eccentricity = -0.1;
        assert!(state_at(MU, &el, 0.0).is_none());
        el = OrbitalElements::circular(f64::NAN);
        assert!(state_at(MU, &el, 0.0).is_none());
        assert!(state_at(0.0, &OrbitalElements::circular(1.0), 0.0).is_none());
    }
}
