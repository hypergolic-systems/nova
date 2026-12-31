//! Maneuver planning, checked by flying the orbits the plans make: each
//! plan is applied to its orbit's state and the result propagated
//! (`nova_sim::kepler::state_at`); no figure of the plan's own is believed.

use nova_autopilot::plan::{self, Maneuver, PlanError};
use nova_autopilot::Vec3d;
use nova_sim::{kepler, OrbitalElements};
use std::f64::consts::{PI, TAU};

const MU: f64 = 3.5316e12;

fn orbit(a: f64, e: f64, i: f64, lan: f64, argp: f64, m: f64) -> OrbitalElements {
    OrbitalElements { semi_major_axis: a, eccentricity: e, inclination: i, lan, arg_periapsis: argp, mean_anomaly_at_epoch: m, epoch: 1000.0 }
}

/// Closed orbits of every kind: round and long, flat, tilted, polar and
/// backward.
fn orbits() -> Vec<OrbitalElements> {
    let mut out = vec![];
    for (k, e) in [0.0, 1e-6, 0.01, 0.3, 0.8].into_iter().enumerate() {
        for (j, i) in [0.0, 0.1, 1.2, PI / 2.0, 2.8].into_iter().enumerate() {
            let x = (k * 5 + j) as f64;
            out.push(orbit(700_000.0 + 2.0e5 * x, e, i, (0.7 * x) % TAU, (1.3 * x) % TAU, (2.1 * x) % TAU));
        }
    }
    out
}

fn at(o: &OrbitalElements, ut: f64) -> (Vec3d, Vec3d) {
    let (r, v) = kepler::state_at(MU, o, ut).expect("an orbit");
    (Vec3d::new(r[0], r[1], r[2]), Vec3d::new(v[0], v[1], v[2]))
}

/// The nearest and farthest a vessel on `o` gets, by going round it.
fn reach(o: &OrbitalElements) -> (f64, f64) {
    let p = kepler::period(MU, o);
    assert!(p.is_finite(), "{o:?}");
    let radius = |t: f64| at(o, o.epoch + t).0.norm();
    let n = 720;
    let mut best = (f64::INFINITY, 0.0, 0.0, 0.0); // least, its time, most, its time
    for k in 0..n {
        let t = p * k as f64 / n as f64;
        let r = radius(t);
        if r < best.0 {
            (best.0, best.1) = (r, t);
        }
        if r > best.2 {
            (best.2, best.3) = (r, t);
        }
    }
    // Narrowed by thirds.
    let narrow = |at: f64, sign: f64| {
        let (mut lo, mut hi) = (at - p / n as f64, at + p / n as f64);
        for _ in 0..80 {
            let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if sign * radius(a) < sign * radius(b) {
                hi = b;
            } else {
                lo = a;
            }
        }
        radius((lo + hi) / 2.0)
    };
    (narrow(best.1, 1.0), narrow(best.3, -1.0))
}

/// The orbit after `m`, made here from the state and the change of velocity,
/// which is what `Maneuver::after` must say too.
fn made(o: &OrbitalElements, m: &Maneuver) -> OrbitalElements {
    let (r, v) = at(o, m.ut);
    let ahead = v.normalize();
    let across = r.cross(v).normalize();
    let out = ahead.cross(across);
    assert!(out.dot(r) > 0.0, "radial is away from the body");
    let v = v + ahead * m.prograde + across * m.normal + out * m.radial;
    let new = kepler::from_state(MU, [r.x, r.y, r.z], [v.x, v.y, v.z], m.ut).expect("an orbit");
    let said = m.after(MU, o).expect("an orbit");
    let t = m.ut + 500.0;
    assert!((at(&new, t).0 - at(&said, t).0).norm() < 1e-6 * r.norm());
    new
}

fn close(a: f64, b: f64, share: f64) -> bool {
    (a - b).abs() <= share * b.abs()
}

#[test]
fn circularising_makes_a_circle_where_it_is() {
    for o in orbits() {
        for dt in [0.0, 300.0, 4000.0] {
            let ut = 1000.0 + dt;
            let m = plan::circularise(MU, &o, ut).unwrap();
            assert_eq!(m.ut, ut);
            let here = at(&o, ut).0.norm();
            let (near, far) = reach(&made(&o, &m));
            assert!(close(near, here, 1e-8) && close(far, here, 1e-8), "{near}..{far} at {here}");
            assert!(m.normal.abs() < 1e-6, "in its own plane");
        }
    }
    // An open orbit too: capture.
    let open = orbit(-2.0e6, 1.4, 0.3, 1.0, 2.0, 0.0);
    let m = plan::circularise(MU, &open, 1000.0).unwrap();
    let (near, far) = reach(&made(&open, &m));
    assert!(close(near, far, 1e-8));
}

#[test]
fn an_apsis_goes_where_it_is_asked_and_the_other_stays() {
    for o in orbits() {
        let (near, far) = reach(&o);
        for share in [1.0, 1.1, 3.0] {
            let to = far * share;
            let m = plan::change_apoapsis(MU, &o, to, 1000.0).unwrap();
            assert!(m.ut > 1000.0 && m.ut <= 1000.0 + kepler::period(MU, &o) * (1.0 + 1e-9), "the next one");
            let (n, f) = reach(&made(&o, &m));
            assert!(close(f, to, 1e-6) && close(n, near, 1e-6), "{n}..{f}, asked {near}..{to}");
        }
        for share in [1.0, 0.9, 0.3] {
            let to = near * share;
            let m = plan::change_periapsis(MU, &o, to, 1000.0).unwrap();
            assert!(m.ut > 1000.0);
            let (n, f) = reach(&made(&o, &m));
            assert!(close(n, to, 1e-6) && close(f, far, 1e-6), "{n}..{f}, asked {to}..{far}");
        }
    }
}

/// Anywhere on any orbit, closed or open, going out or coming in, raised or
/// lowered; and no change a tenth smaller gets there, whichever way it
/// points.
#[test]
fn a_periapsis_is_put_right_from_anywhere() {
    let mut all = orbits();
    all.push(orbit(-2.0e6, 1.4, 0.3, 1.0, 2.0, -0.5));
    all.push(orbit(-2.0e6, 1.4, 2.0, 1.0, 2.0, 0.5));
    // At its periapsis and at its apoapsis, to the bit.
    all.push(orbit(1.0e6, 0.3, 0.0, 0.0, 0.0, 0.0));
    all.push(orbit(1.0e6, 0.3, 0.0, 0.0, 0.0, PI));
    let low = |o: &OrbitalElements| o.semi_major_axis * (1.0 - o.eccentricity);
    for o in all {
        for dt in [0.0, 400.0, 2500.0] {
            let ut = 1000.0 + dt;
            let here = at(&o, ut).0.norm();
            for share in [0.05, 0.5, 0.9, 0.999] {
                let to = here * share;
                let m = plan::correct_periapsis(MU, &o, to, ut).unwrap_or_else(|e| panic!("{e:?}: {to} at {ut} on {o:?}"));
                assert_eq!(m.ut, ut);
                let got = low(&made(&o, &m));
                assert!(close(got, to, 1e-6), "{got}, asked {to}: {m:?} at {ut} on {o:?}");
                let above = low(&o) > to;
                for i in 0..6 {
                    let up = PI * (i as f64 + 0.5) / 6.0;
                    for j in 0..24 {
                        let round = TAU * j as f64 / 24.0;
                        let d = Vec3d::new(up.sin() * round.cos(), up.sin() * round.sin(), up.cos()) * (0.9 * m.size());
                        let less = Maneuver { ut, prograde: d.x, normal: d.y, radial: d.z };
                        let got = low(&less.after(MU, &o).expect("an orbit"));
                        assert_eq!(got > to, above, "{less:?} does it for less than {m:?} at {ut} on {o:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_periapsis_that_cannot_be_is_refused() {
    let o = orbit(1.0e6, 0.2, 0.3, 1.0, 2.0, 1.0);
    let here = at(&o, 1000.0).0.norm();
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0, here * 1.001, 1e300] {
        assert_eq!(plan::correct_periapsis(MU, &o, bad, 1000.0), Err(PlanError::Goal), "{bad}");
    }
    for bad in [f64::NAN, f64::INFINITY] {
        assert!(plan::correct_periapsis(bad, &o, 5e5, 1000.0).is_err());
        assert!(plan::correct_periapsis(MU, &o, 5e5, bad).is_err());
        assert!(plan::correct_periapsis(MU, &OrbitalElements { eccentricity: bad, ..o }, 5e5, 1000.0).is_err());
    }
    // Far below anything flown, it is still an answer or an error.
    for tiny in [1e-300, 1e-9, here * (1.0 - 1e-15)] {
        if let Ok(m) = plan::correct_periapsis(MU, &o, tiny, 1000.0) {
            assert!(m.size().is_finite(), "{m:?}");
        }
    }
}

#[test]
fn what_cannot_be_is_refused() {
    let o = orbit(1.0e6, 0.2, 0.3, 1.0, 2.0, 0.0);
    let open = orbit(-2.0e6, 1.4, 0.3, 1.0, 2.0, 0.5);
    assert_eq!(plan::change_apoapsis(MU, &o, 0.7e6, 1000.0), Err(PlanError::Goal));
    assert_eq!(plan::change_periapsis(MU, &o, 1.3e6, 1000.0), Err(PlanError::Goal));
    assert_eq!(plan::change_periapsis(MU, &o, -1.0, 1000.0), Err(PlanError::Goal));
    assert_eq!(plan::change_periapsis(MU, &open, 1e6, 1000.0), Err(PlanError::Never));
    assert_eq!(plan::change_apoapsis(MU, &open, 1e7, 1000.0), Err(PlanError::Never), "past its periapsis");
    assert_eq!(plan::change_inclination(MU, &o, 4.0, 1000.0), Err(PlanError::Goal));
    assert_eq!(plan::hohmann(MU, &o, &orbit(3.0e6, 0.0, 1.0, 0.0, 0.0, 0.0), 1000.0), Err(PlanError::Planes));
    let (round, ahead) = (orbit(1.0e6, 0.0, 0.3, 1.0, 0.0, 0.0), orbit(1.0e6, 0.0, 0.3, 1.0, 0.0, 1.0));
    assert_eq!(plan::hohmann_window(MU, &round, &ahead, 1000.0), Err(PlanError::NoWindow), "it never catches it up");
    for bad in [f64::NAN, f64::INFINITY] {
        assert!(plan::circularise(MU, &o, bad).is_err());
        assert!(plan::circularise(bad, &o, 1000.0).is_err());
        assert!(plan::change_apoapsis(MU, &o, bad, 1000.0).is_err());
        assert!(plan::change_periapsis(MU, &o, bad, 1000.0).is_err());
        assert!(plan::change_apoapsis(MU, &o, 2e6, bad).is_err());
        assert!(plan::change_inclination(MU, &o, bad, 1000.0).is_err());
        assert!(plan::change_plane(MU, &o, Vec3d::new(bad, 0.0, 1.0), 1000.0).is_err());
        assert!(plan::hohmann(MU, &o, &o, bad).is_err());
        assert!(plan::transfer(MU, &o, &o, 1000.0, bad).is_err());
        assert!(plan::burn_time(bad, 1.0, 1.0, 1.0).is_none() || bad.is_infinite());
        let broken = orbit(bad, 0.1, 0.0, 0.0, 0.0, 0.0);
        assert!(plan::circularise(MU, &broken, 1000.0).is_err());
        assert!(plan::hohmann_window(MU, &broken, &o, 1000.0).is_err());
        assert!(plan::change_plane(MU, &broken, Vec3d::new(0.0, 0.0, 1.0), 1000.0).is_err());
    }
}

/// The new plane is the one asked for, the shape is kept, and the vessel
/// was in both planes when it turned.
#[test]
fn a_plane_change_turns_the_orbit_and_nothing_else() {
    for o in orbits() {
        let (near, far) = reach(&o);
        for normal in [Vec3d::new(0.0, 0.0, 1.0), Vec3d::new(0.3, -0.2, 0.9), Vec3d::new(1.0, 0.0, 0.0), Vec3d::new(0.1, 0.1, -1.0)] {
            let m = plan::change_plane(MU, &o, normal, 1000.0).unwrap();
            assert!(m.ut >= 1000.0 && m.ut <= 1000.0 + kepler::period(MU, &o), "the next crossing");
            let new = made(&o, &m);
            let (n, f) = reach(&new);
            assert!(close(n, near, 1e-6) && close(f, far, 1e-6), "{n}..{f} was {near}..{far}");
            for k in 0..8 {
                let (r, v) = at(&new, m.ut + 700.0 * k as f64);
                assert!((r.normalize().dot(normal.normalize())).abs() < 1e-7);
                assert!(r.cross(v).dot(normal) > 0.0, "the way round that was asked");
            }
        }
    }
}

#[test]
fn an_inclination_change_keeps_the_node() {
    for o in orbits() {
        for to in [0.0, 0.2, 1.5, 3.0] {
            let new = made(&o, &plan::change_inclination(MU, &o, to, 1000.0).unwrap());
            let (r, v) = at(&new, 2000.0);
            let h = r.cross(v).normalize();
            assert!((h.z.clamp(-1.0, 1.0).acos() - to).abs() < 1e-6, "{to}");
            if to > 0.0 {
                // The node: where it goes up through the equator.
                let node = Vec3d::new(-h.y, h.x, 0.0).normalize();
                assert!((node - Vec3d::new(o.lan.cos(), o.lan.sin(), 0.0)).norm() < 1e-6);
            }
        }
    }
}

/// Orbits in `o`'s plane, of other sizes and shapes.
fn beside(o: &OrbitalElements) -> Vec<OrbitalElements> {
    [(0.6, 0.0, 1.0), (2.5, 0.0, 4.0), (6.0, 0.05, 2.0)]
        .into_iter()
        .map(|(s, e, m)| OrbitalElements { semi_major_axis: o.semi_major_axis * s, eccentricity: e, mean_anomaly_at_epoch: m, ..*o })
        .collect()
}

/// After both burns the vessel is on the target's orbit; left in a window,
/// it is where the target is, at its velocity.
#[test]
fn hohmann_joins_the_orbit_and_in_its_window_the_target() {
    for o in orbits().into_iter().filter(|o| o.eccentricity < 0.1) {
        for to in beside(&o) {
            let [a, b] = plan::hohmann(MU, &o, &to, 1500.0).unwrap();
            let joined = made(&made(&o, &a), &b);
            let (want, got) = (reach(&to), reach(&joined));
            assert!(close(got.0, want.0, 1e-6) && close(got.1, want.1, 1e-6), "{got:?} for {want:?}");

            let leave = plan::hohmann_window(MU, &o, &to, 1500.0).unwrap();
            assert!(leave >= 1500.0);
            let [a, b] = plan::hohmann(MU, &o, &to, leave).unwrap();
            let joined = made(&made(&o, &a), &b);
            for dt in [0.0, 1000.0, 5000.0] {
                let ((r, v), (tr, tv)) = (at(&joined, b.ut + dt), at(&to, b.ut + dt));
                assert!((r - tr).norm() < 1e-4 * tr.norm(), "{} m off the target", (r - tr).norm());
                assert!((v - tv).norm() < 1e-3 * tv.norm());
            }
        }
    }
}

/// Between circles no two-burn transfer Lambert finds is cheaper.
#[test]
fn hohmann_is_the_cheapest_between_circles() {
    let o = orbit(700_000.0, 0.0, 0.4, 1.0, 0.0, 0.0);
    let to = orbit(2_000_000.0, 0.0, 0.4, 1.0, 0.0, 0.0);
    let leave = plan::hohmann_window(MU, &o, &to, 1000.0).unwrap();
    let cost = |m: &[Maneuver; 2]| m[0].size() + m[1].size();
    let best = plan::hohmann(MU, &o, &to, leave).unwrap();
    let time = best[1].ut - best[0].ut;
    for early in [-400.0, -100.0, 100.0, 400.0] {
        for longer in [0.7, 0.9, 1.1, 1.3] {
            let other = plan::transfer(MU, &o, &to, leave + early, leave + early + time * longer).unwrap();
            assert!(cost(&other) >= cost(&best) * (1.0 - 1e-9), "{} under {}", cost(&other), cost(&best));
        }
    }
}

/// Lambert's velocity takes the vessel there, in the time asked for, the
/// way round asked for: short and long ways, fast (open) and slow orbits.
#[test]
fn lambert_arrives() {
    let from = Vec3d::new(700_000.0, 100_000.0, -50_000.0);
    let mut open = 0;
    for angle in [0.05, 0.5, 1.5, 3.0, 3.3, 5.0, 6.2f64] {
        for size in [0.5, 1.0, 4.0] {
            for time in [100.0, 1000.0, 5000.0, 50_000.0] {
                let to = Vec3d::new(size * 700_000.0 * angle.cos(), size * 700_000.0 * angle.sin(), 90_000.0);
                for normal in [Vec3d::new(0.0, 0.0, 1.0), Vec3d::new(0.0, 0.0, -1.0)] {
                    let (v1, v2) = plan::lambert(MU, from, to, time, normal).unwrap_or_else(|| panic!("angle {angle} size {size} time {time}"));
                    assert!(from.cross(v1).dot(normal) > 0.0);
                    let o = kepler::from_state(MU, [from.x, from.y, from.z], [v1.x, v1.y, v1.z], 0.0).unwrap();
                    open += usize::from(!kepler::closed(&o));
                    // Aimed so near the centre, the last digits decide where
                    // it goes; no vessel flies it.
                    if kepler::periapsis(&o) < 1000.0 {
                        continue;
                    }
                    let (r, v) = at(&o, time);
                    assert!((r - to).norm() < 1e-5 * to.norm(), "{} m off (angle {angle} size {size} time {time})", (r - to).norm());
                    assert!((v - v2).norm() < 1e-5 * v2.norm());
                    // In less than a whole turn.
                    assert!(time < kepler::period(MU, &o));
                }
            }
        }
    }
    assert!(open > 0, "some of them were open orbits");
    assert!(plan::lambert(MU, from, from * -2.0, 1000.0, Vec3d::new(0.0, 0.0, 1.0)).is_none(), "no plane");
    assert!(plan::lambert(MU, from, from, -5.0, Vec3d::new(0.0, 0.0, 1.0)).is_none());
}

/// Between orbits in different planes, of any shape.
#[test]
fn a_transfer_meets_the_target_and_stays_with_it() {
    let o = orbit(800_000.0, 0.1, 0.2, 1.0, 0.5, 0.0);
    for to in [orbit(2.0e6, 0.2, 0.5, 2.0, 1.0, 3.0), orbit(700_000.0, 0.0, 1.0, 0.0, 0.0, 1.0)] {
        for time in [900.0, 2500.0] {
            let [a, b] = plan::transfer(MU, &o, &to, 1200.0, 1200.0 + time).unwrap();
            let joined = made(&made(&o, &a), &b);
            let ((r, v), (tr, tv)) = (at(&joined, b.ut + 3000.0), at(&to, b.ut + 3000.0));
            assert!((r - tr).norm() < 1e-4 * tr.norm() && (v - tv).norm() < 1e-4 * tv.norm(), "{} m off", (r - tr).norm());
        }
    }
}

/// A burn of finite length gives the change of velocity asked for (the
/// rocket equation, by flying it: an engine burning in empty space), half of
/// it by the maneuver's time.
#[test]
fn a_burn_is_centred_on_its_maneuver() {
    let m = Maneuver { ut: 5000.0, prograde: 900.0, normal: -200.0, radial: 100.0 };
    let (thrust, exhaust, mass) = (60_000.0, 3400.0, 12_000.0);
    let b = m.burn(thrust, exhaust, mass).unwrap();
    let n = 200_000;
    let h = (b.end - b.start) / n as f64;
    let (mut left, mut given, mut by_then) = (mass, 0.0, 0.0);
    for k in 0..n {
        if b.start + (k as f64 + 0.5) * h < m.ut {
            by_then = given;
        }
        given += thrust / (left - thrust / exhaust * h / 2.0) * h;
        left -= thrust / exhaust * h;
    }
    assert!(close(given, m.size(), 1e-6), "{given} of {}", m.size());
    assert!(close(by_then, m.size() / 2.0, 1e-4), "{by_then}");
    assert!(close(mass - left, b.propellant, 1e-9));
    assert!(m.burn(0.0, exhaust, mass).is_none(), "no engine");
}
