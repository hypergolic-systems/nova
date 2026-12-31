//! Planning to a moon and back, checked by flying the paths the plans make:
//! the vessel is stepped (RK4) under one body's gravity at a time, Kerbin's
//! outside the Mun's sphere of influence and the Mun's inside it. Nothing
//! the planner says about its own paths is believed; `periapsis_after` is
//! only ever the thing under test.

use nova_autopilot::moon::{correct, from_moon, periapsis_after, to_moon, Crossing, Moon};
use nova_autopilot::plan::{correct_periapsis, Maneuver, PlanError};
use nova_autopilot::Vec3d;
use nova_sim::fixtures::{ids, kerbol_bodies};
use nova_sim::{kepler, Body, OrbitalElements};
use std::f64::consts::{PI, TAU};

/// How near the periapsis asked for a plan must come, m (the task's).
const NEAR: f64 = 1000.0;

fn body(id: nova_sim::BodyId) -> Body {
    kerbol_bodies().into_iter().find(|b| b.id == id).expect("in the ephemeris")
}

fn kerbin() -> Body {
    body(ids::KERBIN)
}

fn mun() -> Moon {
    let b = body(ids::MUN);
    Moon { mu: b.mu, sphere: b.soi_radius, orbit: b.orbit.unwrap() }
}

fn minmus() -> Moon {
    let b = body(ids::MINMUS);
    Moon { mu: b.mu, sphere: b.soi_radius, orbit: b.orbit.unwrap() }
}

fn orbit(a: f64, e: f64, i: f64, lan: f64, argp: f64, m: f64) -> OrbitalElements {
    OrbitalElements { semi_major_axis: a, eccentricity: e, inclination: i, lan, arg_periapsis: argp, mean_anomaly_at_epoch: m, epoch: 0.0 }
}

fn at(mu: f64, o: &OrbitalElements, ut: f64) -> (Vec3d, Vec3d) {
    let (r, v) = kepler::state_at(mu, o, ut).expect("an orbit");
    (Vec3d::new(r[0], r[1], r[2]), Vec3d::new(v[0], v[1], v[2]))
}

/// A vessel about whichever body its state is relative to.
#[derive(Clone, Copy)]
struct Vessel {
    ut: f64,
    r: Vec3d,
    v: Vec3d,
}

impl Vessel {
    /// On `o`, just after `m`: made here, from the maneuver's directions.
    fn after(mu: f64, o: &OrbitalElements, m: &Maneuver) -> Vessel {
        let (r, v) = at(mu, o, m.ut);
        let ahead = v.normalize();
        let across = r.cross(v).normalize();
        let out = ahead.cross(across);
        Vessel { ut: m.ut, r, v: v + ahead * m.prograde + across * m.normal + out * m.radial }
    }

    fn stepped(self, mu: f64, h: f64) -> Vessel {
        let pull = |r: Vec3d| r * (-mu / r.norm().powi(3));
        let (r, v) = (self.r, self.v);
        let (a1, b1) = (v, pull(r));
        let (a2, b2) = (v + b1 * (h / 2.0), pull(r + a1 * (h / 2.0)));
        let (a3, b3) = (v + b2 * (h / 2.0), pull(r + a2 * (h / 2.0)));
        let (a4, b4) = (v + b3 * h, pull(r + a3 * h));
        Vessel {
            ut: self.ut + h,
            r: r + (a1 + (a2 + a3) * 2.0 + a4) * (h / 6.0),
            v: v + (b1 + (b2 + b3) * 2.0 + b4) * (h / 6.0),
        }
    }

    /// Step under `mu` until `done`, and find the moment by halving the
    /// step that passed it. `None` after `most` seconds.
    fn until(self, mu: f64, most: f64, done: impl Fn(&Vessel) -> bool) -> Option<Vessel> {
        let mut now = self;
        while now.ut < self.ut + most {
            // A six-hundredth of a turn on a circle here, so the fourth
            // order's error is far below a metre.
            let mut h = 0.01 * (now.r.norm().powi(3) / mu).sqrt();
            let next = now.stepped(mu, h);
            if !done(&next) {
                now = next;
                continue;
            }
            while h > 1e-6 {
                h /= 2.0;
                let half = now.stepped(mu, h);
                if !done(&half) {
                    now = half;
                }
            }
            return Some(now.stepped(mu, h));
        }
        None
    }

    fn climbing(&self) -> bool {
        self.r.dot(self.v) > 0.0
    }

    fn relative_to(self, moon: &Moon) -> Vessel {
        let (r, v) = at(kerbin().mu, &moon.orbit, self.ut);
        Vessel { ut: self.ut, r: self.r - r, v: self.v - v }
    }

    fn out_of(self, moon: &Moon) -> Vessel {
        let (r, v) = at(kerbin().mu, &moon.orbit, self.ut);
        Vessel { ut: self.ut, r: self.r + r, v: self.v + v }
    }

    /// From an orbit of Kerbin: the vessel at its periapsis at the Mun, or
    /// `None` if it does not get there within a month of the Mun's.
    fn at_the_mun(self, moon: &Moon) -> Option<Vessel> {
        let mu = kerbin().mu;
        let edge = self.until(mu, kepler::period(mu, &moon.orbit), |x| x.relative_to(moon).r.norm() < moon.sphere)?;
        edge.relative_to(moon).until(moon.mu, 1e6, Vessel::climbing)
    }

    /// From an orbit of the Mun: the vessel about Kerbin, just clear of the
    /// Mun's sphere. It must not hit the Mun first.
    fn clear(self, moon: &Moon) -> Option<Vessel> {
        let low = self.r.norm();
        let edge = self.until(moon.mu, 1e6, |x| x.r.norm() > moon.sphere || x.r.norm() < low * 0.9)?;
        assert!(edge.r.norm() >= moon.sphere, "it falls to the Mun");
        edge.out_of(moon).until(kerbin().mu, 1e6, |x| x.relative_to(moon).r.norm() > moon.sphere * 1.0001)
    }

    /// From an orbit of the Mun: the vessel at its periapsis at Kerbin.
    fn home(self, moon: &Moon) -> Option<Vessel> {
        self.clear(moon)?.falls(moon)
    }

    /// About Kerbin, clear of the Mun: at its next periapsis. It must not
    /// meet the Mun's sphere again on the way.
    fn falls(self, moon: &Moon) -> Option<Vessel> {
        let mu = kerbin().mu;
        let mut falling = self;
        if self.climbing() {
            falling = self.until(mu, 1e6, |x| !x.climbing() || x.relative_to(moon).r.norm() < moon.sphere)?;
        }
        let end = falling.until(mu, 1e6, |x| x.climbing() || x.relative_to(moon).r.norm() < moon.sphere)?;
        assert!(end.relative_to(moon).r.norm() > moon.sphere, "it meets the Mun again");
        Some(end)
    }
}

/// The speed at `r` on an orbit whose apsides are `r` and `other`.
fn at_apsis(mu: f64, r: f64, other: f64) -> f64 {
    (2.0 * mu * other / (r * (r + other))).sqrt()
}

/// Low orbits to leave Kerbin from: a hundred kilometres up, as an ascent
/// leaves them (a little long, a little tilted), lower, and higher.
fn parking() -> Vec<OrbitalElements> {
    vec![
        orbit(700_000.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        orbit(700_000.0, 0.0, 0.0, 0.0, 0.0, 2.5),
        orbit(681_000.0, 0.002, 0.0018, 1.0, 2.0, 3.0),
        orbit(700_000.0, 0.01, 0.009, 4.0, 5.0, 1.0),
        orbit(1_000_000.0, 0.1, 0.004, 2.0, 0.5, 5.0),
    ]
}

/// Orbits to leave the Mun from: 20 km up over its equator, tilted every
/// way, backward, and long.
fn low_at_the_mun() -> Vec<OrbitalElements> {
    vec![
        orbit(220_000.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        orbit(220_000.0, 0.003, 0.05, 1.0, 2.0, 3.0),
        orbit(220_000.0, 0.0, 0.7, 2.0, 0.0, 1.0),
        orbit(220_000.0, 0.0, PI / 2.0, 0.3, 0.0, 1.0),
        orbit(220_000.0, 0.0, PI / 2.0, 1.9, 0.0, 1.0),
        orbit(220_000.0, 0.0, PI, 0.0, 0.0, 4.0),
        orbit(400_000.0, 0.4, 0.3, 3.0, 1.0, 0.0),
    ]
}

#[test]
fn a_transfer_passes_the_mun_at_the_periapsis_asked() {
    let (k, moon) = (kerbin(), mun());
    for from in parking() {
        for (after, up) in [(0.0, 30_000.0), (50_000.0, 10_000.0), (4.0e6, 200_000.0)] {
            let asked = 200_000.0 + up;
            let m = to_moon(k.mu, &from, &moon, asked, after).unwrap_or_else(|e| panic!("{e:?}: {from:?} after {after}"));
            assert!(m.ut >= after, "{} is before {after}", m.ut);
            let there = Vessel::after(k.mu, &from, &m).at_the_mun(&moon).expect("reaches the Mun");
            let got = there.r.norm();
            assert!((got - asked).abs() < NEAR, "{got} at the Mun, asked {asked}: {m:?} on {from:?}");
        }
    }
}

/// A far, small moon that a faster transfer meets much sooner, so that the
/// time to leave moves with the size of the burn; from all round the parking
/// orbit, in Minmus's plane.
#[test]
fn a_transfer_passes_minmus_at_the_periapsis_asked() {
    let (k, moon) = (kerbin(), minmus());
    let r = 700_000.0;
    let reaching = |far: f64| at_apsis(k.mu, r, far) - (k.mu / r).sqrt();
    for phase in 0..6 {
        let from = orbit(r, 0.0, moon.orbit.inclination, moon.orbit.lan, 0.0, TAU * phase as f64 / 6.0);
        for after in [0.0, 5.0e5] {
            let asked = body(ids::MINMUS).radius + 20_000.0;
            let m = to_moon(k.mu, &from, &moon, asked, after).unwrap_or_else(|e| panic!("{e:?}: {from:?} after {after}"));
            assert!(m.ut >= after);
            let got = Vessel::after(k.mu, &from, &m).at_the_mun(&moon).expect("reaches Minmus").r.norm();
            assert!((got - asked).abs() < NEAR, "{got} at Minmus, asked {asked}: {m:?} on {from:?}");
            // Between reaching the near edge of its sphere and the far one.
            let a = moon.orbit.semi_major_axis;
            assert!(m.size() > reaching(a - moon.sphere) && m.size() < reaching(a + moon.sphere), "{} m/s", m.size());
        }
    }
}

/// From long orbits, at the times that fell between the turns looked at, or
/// where the cheapest burn just overshoots.
#[test]
fn a_transfer_from_a_long_orbit_passes_minmus_at_the_periapsis_asked() {
    let (k, moon) = (kerbin(), minmus());
    for (e, i) in [(0.1, 33.0), (0.2, 13.0), (0.25, 19.0), (0.7, 0.0)] {
        let from = orbit(700_000.0 / (1.0 - e), e, moon.orbit.inclination, moon.orbit.lan, 0.7 * i, 1.3 * i);
        let after = 7777.0 * i;
        let m = to_moon(k.mu, &from, &moon, 80_000.0, after).unwrap_or_else(|x| panic!("{x:?}: {from:?}"));
        assert!(m.ut >= after);
        let got = Vessel::after(k.mu, &from, &m).at_the_mun(&moon).expect("reaches Minmus").r.norm();
        assert!((got - 80_000.0).abs() < NEAR, "{got} at Minmus: {m:?} on {from:?}");
    }
}

/// From long orbits too, however they lie to the Mun: a turn always has a
/// place to leave from, if not always at the periapsis.
#[test]
fn a_transfer_from_a_long_orbit_passes_the_mun_at_the_periapsis_asked() {
    let (k, moon) = (kerbin(), mun());
    for e in [0.2, 0.3, 0.6] {
        for lies in 0..12 {
            let from = orbit(700_000.0 / (1.0 - e), e, 0.0, 0.0, TAU * lies as f64 / 12.0, 1.0);
            let m = to_moon(k.mu, &from, &moon, 230_000.0, 0.0).unwrap_or_else(|x| panic!("{x:?}: {from:?}"));
            let got = Vessel::after(k.mu, &from, &m).at_the_mun(&moon).expect("reaches the Mun").r.norm();
            assert!((got - 230_000.0).abs() < NEAR, "{got} at the Mun: {m:?} on {from:?}");
            // Nowhere on the turn does a slightly smaller burn do, but for
            // those that overshoot and meet the Mun coming back.
            for i in 0..if lies % 4 == 0 { 90 } else { 0 } {
                let ut = kepler::period(k.mu, &from) * i as f64 / 90.0;
                let less = Maneuver { ut, prograde: m.prograde * 0.995, ..m };
                let path = less.after(k.mu, &from).unwrap();
                let overshoots = kepler::apoapsis(&path) > moon.orbit.semi_major_axis + moon.sphere;
                let most = kepler::period(k.mu, &path) * if overshoots { 0.5 } else { 1.0 };
                let there = Vessel::after(k.mu, &from, &less).at_the_mun(&moon);
                let low = there.filter(|x| x.ut < ut + most).map(|x| x.r.norm());
                assert!(low.is_none_or(|low| low > 230_000.0), "{less:?} comes to {low:?}, for less than {m:?} on {from:?}");
            }
        }
    }
}

/// What it costs lies between reaching the near edge of the Mun's sphere
/// and reaching the far one, from the same place: less does not arrive, and
/// more is not needed. From 100 km up that is 820 to 856 m/s, and the
/// mission's budget is 860.
#[test]
fn a_transfer_costs_what_reaching_the_mun_does() {
    let (k, moon) = (kerbin(), mun());
    let r = 700_000.0;
    let m = to_moon(k.mu, &orbit(r, 0.0, 0.0, 0.0, 0.0, 1.0), &moon, 230_000.0, 0.0).unwrap();
    let reaching = |far: f64| at_apsis(k.mu, r, far) - (k.mu / r).sqrt();
    let a = moon.orbit.semi_major_axis;
    let (least, most) = (reaching(a - moon.sphere), reaching(a + moon.sphere));
    assert!(most < 860.0);
    assert!(m.size() > least && m.size() < most, "{} m/s, not in {least}..{most}", m.size());
}

#[test]
fn a_return_passes_kerbin_at_the_periapsis_asked() {
    let (k, moon) = (kerbin(), mun());
    for from in low_at_the_mun() {
        for (after, up) in [(0.0, 30_000.0), (60_000.0, 45_000.0), (4.0e6, 400_000.0)] {
            let asked = k.radius + up;
            let m = from_moon(k.mu, &from, &moon, asked, after).unwrap_or_else(|e| panic!("{e:?}: {from:?} after {after}"));
            assert!(m.ut >= after, "{} is before {after}", m.ut);
            let there = Vessel::after(moon.mu, &from, &m).home(&moon).expect("comes home");
            let got = there.r.norm();
            assert!((got - asked).abs() < NEAR, "{got} at Kerbin, asked {asked}: {m:?} on {from:?}");
        }
    }
}

/// Leaving with the excess speed that, straight against the Mun's motion,
/// leaves just the sideways speed a fall to that periapsis has: from the
/// near edge of the sphere at the least (260 m/s from 20 km up), from the
/// far edge at the most (291 m/s; the mission's budget is 280, and its
/// lander has 360 m/s over).
/// The plane of the orbit does not change it: any plane holds the direction
/// against the Mun's motion twice a month, and the plan waits for it.
#[test]
fn a_return_costs_what_falling_to_kerbin_does() {
    let (k, moon) = (kerbin(), mun());
    let (low, asked) = (220_000.0, k.radius + 30_000.0);
    let a = moon.orbit.semi_major_axis;
    let falling = |from: f64| {
        let excess = (k.mu / a).sqrt() - at_apsis(k.mu, from, asked);
        (excess * excess + 2.0 * moon.mu * (1.0 / low - 1.0 / moon.sphere)).sqrt() - (moon.mu / low).sqrt()
    };
    let (least, most) = (falling(a - moon.sphere), falling(a + moon.sphere));
    for from in low_at_the_mun().into_iter().filter(|o| o.semi_major_axis == low) {
        let m = from_moon(k.mu, &from, &moon, asked, 0.0).unwrap();
        assert!(m.size() > least && m.size() < most, "{} m/s, not in {least}..{most}: {from:?}", m.size());
    }
}

/// From a long orbit it matters where on it the burn is made, and when: over
/// the month the plan looks at, no place on any turn does it for less than
/// the 5 m/s the plan does not wait for.
#[test]
fn a_return_from_a_long_orbit_is_the_cheapest_of_the_month() {
    let (k, moon) = (kerbin(), mun());
    let asked = 630_000.0;
    for lies in 0..8 {
        let from = orbit(1.1e6, 0.8, 0.0, 0.0, TAU * lies as f64 / 8.0, 1.0);
        let m = from_moon(k.mu, &from, &moon, asked, 0.0).unwrap();
        let got = Vessel::after(moon.mu, &from, &m).home(&moon).expect("comes home").r.norm();
        assert!((got - asked).abs() < NEAR, "{got}: {m:?} on {from:?}");
        // The path across the edge by its elements here: stepping it from
        // thousands of places would take minutes.
        let lowest = |m: &Maneuver| {
            let v = Vessel::after(moon.mu, &from, m);
            let path = kepler::from_state(moon.mu, [v.r.x, v.r.y, v.r.z], [v.v.x, v.v.y, v.v.z], v.ut)?;
            let ut = kepler::radius_crossing(moon.mu, &path, moon.sphere, true, v.ut)?;
            let (r, v) = at(moon.mu, &path, ut);
            let out = Vessel { ut, r, v }.out_of(&moon);
            kepler::from_state(k.mu, [out.r.x, out.r.y, out.r.z], [out.v.x, out.v.y, out.v.z], ut).map(|o| kepler::periapsis(&o))
        };
        let month = kepler::period(k.mu, &moon.orbit);
        for less in [5.1, 15.0] {
            for i in 0..1000 {
                let it = Maneuver { ut: month * i as f64 / 1000.0, prograde: m.size() - less, ..m };
                assert!(lowest(&it).is_none_or(|low| low > asked), "{it:?} does it for less than {m:?} on {from:?}");
            }
        }
    }
}

/// From an orbit in the Mun's own plane every revolution is as good as any
/// other, so the plan does not wait for a later one.
#[test]
fn a_return_does_not_wait_for_nothing() {
    let (k, moon) = (kerbin(), mun());
    let from = orbit(220_000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let m = from_moon(k.mu, &from, &moon, 630_000.0, 1000.0).unwrap();
    assert!(m.ut <= 1000.0 + 2.0 * kepler::period(moon.mu, &from), "{}", m.ut);
}

/// A transfer to 30 km over the Mun, spoiled at the burn by `by` m/s, and a
/// time halfway along it.
fn spoiled(moon: &Moon, by: f64) -> (OrbitalElements, f64) {
    spoiled_on(moon, orbit(700_000.0, 0.0, 0.001, 1.0, 0.0, 1.0), by)
}

fn spoiled_on(moon: &Moon, from: OrbitalElements, by: f64) -> (OrbitalElements, f64) {
    let mu = kerbin().mu;
    let m = to_moon(mu, &from, moon, 230_000.0, 0.0).unwrap();
    let there = Vessel::after(mu, &from, &m).at_the_mun(moon).unwrap();
    let off = Maneuver { prograde: m.prograde + by, ..m };
    let v = Vessel::after(mu, &from, &off);
    let path = kepler::from_state(mu, [v.r.x, v.r.y, v.r.z], [v.v.x, v.v.y, v.v.z], v.ut).unwrap();
    (path, (m.ut + there.ut) / 2.0)
}

#[test]
fn a_spoiled_transfer_is_put_right_for_little() {
    let (k, moon) = (kerbin(), mun());
    for by in [1.0, -1.0, 0.2] {
        let (path, half) = spoiled(&moon, by);
        let fix = correct(k.mu, &path, &moon, 230_000.0, half).unwrap();
        assert_eq!(fix.ut, half);
        assert!(fix.size() < 10.0, "{} m/s for {by}", fix.size());
        let got = Vessel::after(k.mu, &path, &fix).at_the_mun(&moon).expect("reaches the Mun").r.norm();
        assert!((got - 230_000.0).abs() < NEAR, "{got} after {fix:?}");
    }
}

/// A burn a hundredth out, either way, is still put right halfway, if not
/// for little.
#[test]
fn a_badly_spoiled_transfer_still_gets_there() {
    let (k, moon) = (kerbin(), mun());
    for by in [-8.0, 8.0] {
        let (path, half) = spoiled(&moon, by);
        let fix = correct(k.mu, &path, &moon, 230_000.0, half).unwrap_or_else(|e| panic!("{e:?} for {by}"));
        let got = Vessel::after(k.mu, &path, &fix).at_the_mun(&moon).expect("reaches the Mun").r.norm();
        assert!((got - 230_000.0).abs() < NEAR, "{got} after {fix:?}");
    }
}

/// Aimed almost at the Mun's centre, a path is as well put out to one side
/// as to the other. A tenth of the way along, and halfway.
#[test]
fn a_path_aimed_at_the_centre_is_put_right() {
    let (k, moon) = (kerbin(), mun());
    let mut lowest = f64::INFINITY;
    for lies in 0..3 {
        for by in 0..9 {
            let from = orbit(700_000.0, 0.0, 0.0045 * lies as f64, lies as f64, 0.0, 1.0);
            let (path, half) = spoiled_on(&moon, from, 4.0 + 0.25 * by as f64);
            let (r, v) = at(k.mu, &path, half);
            lowest = lowest.min(Vessel { ut: half, r, v }.at_the_mun(&moon).unwrap().r.norm());
            for ut in [path.epoch + 0.2 * (half - path.epoch), half] {
                let fix = correct(k.mu, &path, &moon, 230_000.0, ut).unwrap_or_else(|e| panic!("{e:?} for {by}, {lies} at {ut}"));
                let got = Vessel::after(k.mu, &path, &fix).at_the_mun(&moon).expect("reaches the Mun").r.norm();
                assert!((got - 230_000.0).abs() < NEAR, "{got} after {fix:?}");
            }
        }
    }
    assert!(lowest < 1000.0, "one was aimed at the centre: {lowest}");
}

/// Late, and far out: three quarters of the way there a burn 10 m/s short is
/// still put right, and one 14 m/s short, whose path misses the sphere. Once
/// the vessel is in the sphere its path is about the Mun, and correcting the
/// old one is refused.
#[test]
fn a_late_correction_is_made_until_the_sphere_is_entered() {
    let (k, moon) = (kerbin(), mun());
    for by in [-10.0, -14.0] {
        let (path, half) = spoiled_on(&moon, orbit(700_000.0, 0.0, 0.0, 0.0, 0.0, 1.0), by);
        let late = path.epoch + 1.5 * (half - path.epoch);
        let fix = correct(k.mu, &path, &moon, 230_000.0, late).unwrap_or_else(|e| panic!("{e:?} for {by}"));
        let got = Vessel::after(k.mu, &path, &fix).at_the_mun(&moon).expect("reaches the Mun").r.norm();
        assert!((got - 230_000.0).abs() < NEAR, "{got} after {fix:?}");
    }
    let (path, half) = spoiled(&moon, 10.0);
    let inside = path.epoch + 1.8 * (half - path.epoch);
    let apart = (at(k.mu, &path, inside).0 - at(k.mu, &moon.orbit, inside).0).norm();
    assert!(apart < moon.sphere, "it is in the sphere: {apart}");
    assert_eq!(correct(k.mu, &path, &moon, 230_000.0, inside), Err(PlanError::Orbit));
}

/// No change a tenth smaller, whichever way it points, gets there: they all
/// leave the periapsis on the side it was on.
#[test]
fn a_correction_is_the_smallest() {
    let (k, moon) = (kerbin(), mun());
    let (path, half) = spoiled(&moon, 1.0);
    let fix = correct(k.mu, &path, &moon, 230_000.0, half).unwrap();
    let still = Maneuver { ut: half, prograde: 0.0, normal: 0.0, radial: 0.0 };
    // Passing the sphere by is passing too far out.
    let too_far = |m: &Maneuver| Vessel::after(k.mu, &path, m).at_the_mun(&moon).is_none_or(|x| x.r.norm() > 230_000.0);
    let was = too_far(&still);
    for i in 0..6 {
        let up = PI * (i as f64 + 0.5) / 6.0;
        for j in 0..12 {
            let round = TAU * j as f64 / 12.0;
            let d = Vec3d::new(up.sin() * round.cos(), up.sin() * round.sin(), up.cos()) * (0.9 * fix.size());
            let m = Maneuver { ut: half, prograde: d.x, normal: d.y, radial: d.z };
            assert_eq!(too_far(&m), was, "{m:?} does it for less than {fix:?}");
        }
    }
}

/// The least change, over directions five degrees apart, that brings the
/// periapsis of what is at `r`, moving at `v`, to `asked`, m/s; none over
/// `most`. The periapsis is worked out here, from energy and momentum.
fn least_by_trying(mu: f64, r: Vec3d, v: Vec3d, asked: f64, most: f64) -> f64 {
    let lowest = |v: Vec3d| {
        let (h2, energy) = (r.cross(v).norm_squared(), v.norm_squared() / 2.0 - mu / r.norm());
        h2 / mu / (1.0 + (1.0 + 2.0 * energy * h2 / (mu * mu)).max(0.0).sqrt())
    };
    let was = lowest(v) > asked;
    let mut least = f64::INFINITY;
    for i in 0..36 {
        let up = PI * (i as f64 + 0.5) / 36.0;
        for j in 0..72 {
            let round = TAU * j as f64 / 72.0;
            let d = Vec3d::new(up.sin() * round.cos(), up.sin() * round.sin(), up.cos());
            // The first size, a hundredth of the most at a time, that is
            // across, and then the crossing itself.
            let Some(k) = (1..=100).find(|k| (lowest(v + d * (most * *k as f64 / 100.0)) > asked) != was) else { continue };
            let (mut lo, mut hi) = (most * (k - 1) as f64 / 100.0, most * k as f64 / 100.0);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                if (lowest(v + d * mid) > asked) == was {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            least = least.min(hi);
        }
    }
    least
}

#[test]
fn a_spoiled_return_is_put_right_for_the_least_there_is() {
    let (k, moon) = (kerbin(), mun());
    let asked = k.radius + 30_000.0;
    for from in low_at_the_mun() {
        let m = from_moon(k.mu, &from, &moon, asked, 0.0).unwrap();
        for by in [1.0, -1.0] {
            let off = Maneuver { prograde: m.prograde + by, ..m };
            let v = Vessel::after(moon.mu, &from, &off).clear(&moon).unwrap();
            assert!((v.falls(&moon).unwrap().r.norm() - asked).abs() > NEAR, "it is spoiled");
            let path = kepler::from_state(k.mu, [v.r.x, v.r.y, v.r.z], [v.v.x, v.v.y, v.v.z], v.ut).unwrap();
            let fix = correct_periapsis(k.mu, &path, asked, v.ut).unwrap();
            assert_eq!(fix.ut, v.ut);
            let got = Vessel::after(k.mu, &path, &fix).falls(&moon).expect("comes home").r.norm();
            assert!((got - asked).abs() < NEAR, "{got} after {fix:?}");
            // The nearest direction tried is up to 3.5 degrees off the best,
            // which costs a five-hundredth more.
            let least = least_by_trying(k.mu, v.r, v.v, asked, 2.0 * fix.size());
            assert!(fix.size() <= least * (1.0 + 1e-6) && least < 1.005 * fix.size(), "{} m/s, {least} by trying", fix.size());
        }
    }
}

#[test]
fn an_orbit_that_never_reaches_has_no_window() {
    let (k, moon) = (kerbin(), mun());
    let low = orbit(700_000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let beyond = orbit(30.0e6, 0.0, 0.0, 0.0, 0.0, 2.0);
    for o in [low, beyond] {
        assert_eq!(correct(k.mu, &o, &moon, 230_000.0, 0.0), Err(PlanError::NoWindow), "{o:?}");
    }
    // Ahead of the Mun on its own orbit, and beyond it.
    for a in [12.0e6, 30.0e6] {
        let o = orbit(a, 0.0, 0.0, 0.0, 0.0, 2.0);
        assert_eq!(to_moon(k.mu, &o, &moon, 230_000.0, 0.0), Err(PlanError::NoWindow), "{a}");
    }
}

#[test]
fn what_cannot_be_is_refused() {
    let (k, moon) = (kerbin(), mun());
    let low = orbit(700_000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let there = orbit(220_000.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let tilted = |i: f64| OrbitalElements { inclination: i, ..low };
    assert_eq!(to_moon(k.mu, &tilted(PI), &moon, 230_000.0, 0.0), Err(PlanError::Planes), "backward");
    assert_eq!(to_moon(k.mu, &tilted(0.5), &moon, 230_000.0, 0.0), Err(PlanError::Planes));
    let open = orbit(-700_000.0, 2.0, 0.0, 0.0, 0.0, 1.0);
    assert_eq!(to_moon(k.mu, &open, &moon, 230_000.0, 0.0), Err(PlanError::Never));
    assert_eq!(from_moon(k.mu, &OrbitalElements { semi_major_axis: -220_000.0, ..open }, &moon, 630_000.0, 0.0), Err(PlanError::Never));
    assert_eq!(from_moon(k.mu, &OrbitalElements { semi_major_axis: 3.0e6, ..there }, &moon, 630_000.0, 0.0), Err(PlanError::Never), "outside the sphere");
    // A periapsis outside the sphere is not one at the moon, and one beyond
    // the moon's orbit is not a way home.
    assert_eq!(to_moon(k.mu, &low, &moon, 3.0e6, 0.0), Err(PlanError::Goal));
    assert_eq!(from_moon(k.mu, &there, &moon, 20.0e6, 0.0), Err(PlanError::Goal));

    let (path, half) = spoiled(&moon, 1.0);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(to_moon(bad, &low, &moon, 230_000.0, 0.0).is_err());
        assert!(to_moon(k.mu, &low, &moon, bad, 0.0).is_err());
        assert!(to_moon(k.mu, &low, &moon, 230_000.0, bad).is_err());
        assert!(from_moon(bad, &there, &moon, 630_000.0, 0.0).is_err());
        assert!(from_moon(k.mu, &there, &moon, bad, 0.0).is_err());
        assert!(from_moon(k.mu, &there, &moon, 630_000.0, bad).is_err());
        assert!(correct(bad, &path, &moon, 230_000.0, half).is_err());
        assert!(correct(k.mu, &path, &moon, bad, half).is_err());
        assert!(correct(k.mu, &path, &moon, 230_000.0, bad).is_err());
        let moons = [
            Moon { mu: bad, ..moon },
            Moon { sphere: bad, ..moon },
            Moon { orbit: OrbitalElements { semi_major_axis: bad, ..moon.orbit }, ..moon },
            Moon { orbit: OrbitalElements { inclination: bad, ..moon.orbit }, ..moon },
            Moon { orbit: OrbitalElements { epoch: bad, ..moon.orbit }, ..moon },
        ];
        for m in moons {
            assert!(to_moon(k.mu, &low, &m, 230_000.0, 0.0).is_err(), "{m:?}");
            assert!(from_moon(k.mu, &there, &m, 630_000.0, 0.0).is_err(), "{m:?}");
            assert!(correct(k.mu, &path, &m, 230_000.0, half).is_err(), "{m:?}");
        }
        for o in [OrbitalElements { eccentricity: bad, ..low }, OrbitalElements { semi_major_axis: bad, ..low }, OrbitalElements { mean_anomaly_at_epoch: bad, ..low }] {
            assert!(to_moon(k.mu, &o, &moon, 230_000.0, 0.0).is_err(), "{o:?}");
            assert!(from_moon(k.mu, &o, &moon, 630_000.0, 0.0).is_err(), "{o:?}");
            assert!(correct(k.mu, &o, &moon, 230_000.0, half).is_err(), "{o:?}");
        }
    }
    for zero in [0.0, -1.0] {
        assert!(to_moon(k.mu, &low, &moon, zero, 0.0).is_err());
        assert!(from_moon(k.mu, &there, &moon, zero, 0.0).is_err());
        assert!(correct(k.mu, &path, &moon, zero, half).is_err());
    }
}

/// The function the plans are searched on, against the stepped vessel, over
/// paths that go in, graze, and pass by.
#[test]
fn a_path_is_followed_to_the_periapsis_on_the_other_side() {
    let (k, moon) = (kerbin(), mun());
    let (mut met, mut passed) = (0, 0);
    for speed in [3068.0, 3080.0, 3090.0, 3120.0] {
        for lead in 0..24 {
            let turn = TAU * lead as f64 / 24.0;
            let v = Vessel { ut: 0.0, r: Vec3d::new(700_000.0 * turn.cos(), 700_000.0 * turn.sin(), 0.0), v: Vec3d::new(-speed * turn.sin(), speed * turn.cos(), 0.0) };
            let path = kepler::from_state(k.mu, [v.r.x, v.r.y, v.r.z], [v.v.x, v.v.y, v.v.z], 0.0).unwrap();
            let said = periapsis_after(k.mu, &path, &moon, Crossing::Into, 0.0).unwrap();
            // It is followed once round.
            let there = v.at_the_mun(&moon).filter(|x| said.ut.is_some() || x.ut < kepler::period(k.mu, &path));
            match (said.ut, there) {
                (Some(_), Some(x)) => {
                    met += 1;
                    assert!((said.periapsis - x.r.norm()).abs() < 100.0, "{said:?} against {} at {speed}, {turn}", x.r.norm());
                }
                (None, None) => {
                    passed += 1;
                    assert!(said.periapsis >= moon.sphere, "{said:?}");
                }
                (_, x) => panic!("{said:?} against {:?} at {speed}, {turn}", x.map(|x| x.r)),
            }
        }
    }
    assert!(met > 0 && passed > 0, "both kinds were tried: {met}, {passed}");
}
