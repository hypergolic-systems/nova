//! Maneuver planning: from an orbit, a time and a goal to a change of
//! velocity. Orbits are `nova-sim`'s elements ([`nova_sim::kepler`]) about
//! a body of gravitational parameter `mu` (m³/s²), in its inertial frame;
//! radii are from its centre, m; times are UT, s; angles rad.
//!
//! A plan is a claim about the orbit it makes: [`Maneuver::after`] gives
//! that orbit.

use nova_sim::{kepler, OrbitalElements, Vec3d};
use std::f64::consts::TAU;

/// How far apart two planes may be and still be flown between by
/// [`hohmann`] as if they were one, rad: match them first.
pub const SAME_PLANE: f64 = 0.01;

/// Why there is no plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// The orbit is not one, or a number given is not usable.
    Orbit,
    /// The orbit never comes to where the maneuver would be made (an open
    /// orbit has no apoapsis, and passes its periapsis once).
    Never,
    /// The goal cannot be reached by this maneuver: an apoapsis below the
    /// periapsis, a radius that is not positive.
    Goal,
    /// The orbits' planes are too far apart: match them first.
    Planes,
    /// No departure in the foreseeable future meets the target.
    NoWindow,
}

/// A change of velocity at a moment on an orbit, in the orbit's own
/// directions there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Maneuver {
    /// UT, s.
    pub ut: f64,
    /// Along the velocity, m/s.
    pub prograde: f64,
    /// Along the orbit's angular momentum, m/s.
    pub normal: f64,
    /// In the orbit's plane, square to the velocity, away from the body,
    /// m/s.
    pub radial: f64,
}

/// A maneuver as engines give it: a burn of finite length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Burn {
    /// UT. Half of the change of velocity is given before the maneuver's
    /// time and half after it; the vessel lightens as it burns, so the first
    /// half takes longer.
    pub start: f64,
    pub end: f64,
    /// kg.
    pub propellant: f64,
}

fn vec(a: [f64; 3]) -> Vec3d {
    Vec3d::new(a[0], a[1], a[2])
}

/// Position and velocity on `orbit` at `ut`.
pub(crate) fn state(mu: f64, orbit: &OrbitalElements, ut: f64) -> Result<(Vec3d, Vec3d), PlanError> {
    kepler::state_at(mu, orbit, ut).map(|(r, v)| (vec(r), vec(v))).ok_or(PlanError::Orbit)
}

/// Prograde, normal and radial at a state.
fn directions(r: Vec3d, v: Vec3d) -> [Vec3d; 3] {
    let prograde = v.normalize();
    let normal = r.cross(v).normalize();
    [prograde, normal, prograde.cross(normal)]
}

impl Maneuver {
    /// The change of velocity, m/s.
    pub fn size(&self) -> f64 {
        Vec3d::new(self.prograde, self.normal, self.radial).norm()
    }

    /// The change of velocity on `orbit`, inertial, m/s. `None` if it makes
    /// no sense there.
    pub fn delta_v(&self, mu: f64, orbit: &OrbitalElements) -> Option<Vec3d> {
        let (r, v) = state(mu, orbit, self.ut).ok()?;
        let [p, n, o] = directions(r, v);
        let d = p * self.prograde + n * self.normal + o * self.radial;
        d.norm().is_finite().then_some(d)
    }

    /// The orbit it makes of `orbit`, given all at once.
    pub fn after(&self, mu: f64, orbit: &OrbitalElements) -> Option<OrbitalElements> {
        let (r, v) = state(mu, orbit, self.ut).ok()?;
        let v = v + self.delta_v(mu, orbit)?;
        kepler::from_state(mu, [r.x, r.y, r.z], [v.x, v.y, v.z], self.ut)
    }

    /// The burn that gives it, centred on its time: `thrust` (N) of engines
    /// of `exhaust_velocity` (m/s) on a vessel of `mass` (kg) at its start.
    pub fn burn(&self, thrust: f64, exhaust_velocity: f64, mass: f64) -> Option<Burn> {
        let half = burn_time(self.size() / 2.0, thrust, exhaust_velocity, mass)?;
        let whole = burn_time(self.size(), thrust, exhaust_velocity, mass)?;
        let start = self.ut - half;
        Some(Burn { start, end: start + whole, propellant: thrust / exhaust_velocity * whole })
    }

    /// The maneuver at `ut` on `orbit` that leaves it at velocity `to`.
    fn to_velocity(mu: f64, orbit: &OrbitalElements, ut: f64, to: Vec3d) -> Result<Maneuver, PlanError> {
        let (r, v) = state(mu, orbit, ut)?;
        let [p, n, o] = directions(r, v);
        let d = to - v;
        let m = Maneuver { ut, prograde: d.dot(p), normal: d.dot(n), radial: d.dot(o) };
        if m.size().is_finite() {
            Ok(m)
        } else {
            Err(PlanError::Goal)
        }
    }
}

/// How long `thrust` (N) of `exhaust_velocity` (m/s) takes to give a vessel
/// of `mass` (kg) `change` (m/s), s: the rocket equation. `None` without
/// thrust, or for numbers that are not.
pub fn burn_time(change: f64, thrust: f64, exhaust_velocity: f64, mass: f64) -> Option<f64> {
    let t = mass * exhaust_velocity / thrust * -(-change / exhaust_velocity).exp_m1();
    (thrust > 0.0 && exhaust_velocity > 0.0 && mass > 0.0 && change >= 0.0 && t.is_finite()).then_some(t)
}

/// The next time after `after` that `orbit` is at its periapsis.
pub fn next_periapsis(mu: f64, orbit: &OrbitalElements, after: f64) -> Result<f64, PlanError> {
    state(mu, orbit, after)?;
    let last = kepler::periapsis_time(mu, orbit, after);
    if kepler::closed(orbit) {
        Ok(last + kepler::period(mu, orbit))
    } else if last > after {
        Ok(last)
    } else {
        Err(PlanError::Never)
    }
}

/// The next time after `after` that `orbit` is at its apoapsis.
pub fn next_apoapsis(mu: f64, orbit: &OrbitalElements, after: f64) -> Result<f64, PlanError> {
    state(mu, orbit, after)?;
    if !kepler::closed(orbit) {
        return Err(PlanError::Never);
    }
    let period = kepler::period(mu, orbit);
    let t = kepler::periapsis_time(mu, orbit, after) + period / 2.0;
    Ok(if t > after { t } else { t + period })
}

/// The next time after `after` that `orbit` passes the direction `toward`
/// (from the body's centre; brought into the orbit's plane).
fn next_toward(mu: f64, orbit: &OrbitalElements, toward: Vec3d, after: f64) -> Result<f64, PlanError> {
    let at_periapsis = kepler::periapsis_time(mu, orbit, after);
    let (r, v) = state(mu, orbit, at_periapsis)?;
    let x = r.normalize();
    let z = r.cross(v).normalize();
    let y = z.cross(x);
    let nu = toward.dot(y).atan2(toward.dot(x));
    let e = orbit.eccentricity;
    let n = kepler::mean_motion(mu, orbit);
    if kepler::closed(orbit) {
        let ea = 2.0 * ((1.0 - e).sqrt() * (nu / 2.0).sin()).atan2((1.0 + e).sqrt() * (nu / 2.0).cos());
        let since = (ea - e * ea.sin()).rem_euclid(TAU) / n;
        let t = at_periapsis + since;
        Ok(if t > after { t } else { t + TAU / n })
    } else {
        // An open orbit only reaches the directions inside its asymptotes.
        if 1.0 + e * nu.cos() <= 0.0 {
            return Err(PlanError::Never);
        }
        let h = 2.0 * (((e - 1.0) / (e + 1.0)).sqrt() * (nu / 2.0).tan()).atanh();
        let t = at_periapsis + (e * h.sinh() - h) / n;
        if t > after {
            Ok(t)
        } else {
            Err(PlanError::Never)
        }
    }
}

/// Make the orbit a circle at the radius it has at `ut`, in its plane.
pub fn circularise(mu: f64, orbit: &OrbitalElements, ut: f64) -> Result<Maneuver, PlanError> {
    let (r, v) = state(mu, orbit, ut)?;
    let along = r.cross(v).cross(r).normalize();
    Maneuver::to_velocity(mu, orbit, ut, along * (mu / r.norm()).sqrt())
}

/// The speed at distance `r` on an orbit whose apsides are `r` and `other`.
pub(crate) fn speed_at_apsis(mu: f64, r: f64, other: f64) -> f64 {
    (2.0 * mu * other / (r * (r + other))).sqrt()
}

/// Bring the apoapsis to `radius`, at the next periapsis after `after`.
pub fn change_apoapsis(mu: f64, orbit: &OrbitalElements, radius: f64, after: f64) -> Result<Maneuver, PlanError> {
    let ut = next_periapsis(mu, orbit, after)?;
    let (r, v) = state(mu, orbit, ut)?;
    if !(radius >= r.norm() * (1.0 - 1e-9)) || !radius.is_finite() {
        return Err(PlanError::Goal);
    }
    Maneuver::to_velocity(mu, orbit, ut, v.normalize() * speed_at_apsis(mu, r.norm(), radius))
}

/// Bring the periapsis to `radius`, at the next apoapsis after `after`.
pub fn change_periapsis(mu: f64, orbit: &OrbitalElements, radius: f64, after: f64) -> Result<Maneuver, PlanError> {
    let ut = next_apoapsis(mu, orbit, after)?;
    let (r, v) = state(mu, orbit, ut)?;
    if !(radius > 0.0) || !(radius <= r.norm() * (1.0 + 1e-9)) {
        return Err(PlanError::Goal);
    }
    Maneuver::to_velocity(mu, orbit, ut, v.normalize() * speed_at_apsis(mu, r.norm(), radius))
}

/// The smallest change of velocity at `at` that gives the orbit `on` a
/// periapsis of `periapsis`, which has to be below where the vessel is then.
/// For any orbit, closed or open, at any point of it. It is the orbit's
/// periapsis that is set: on an open orbit going out it stays behind the
/// vessel.
pub fn correct_periapsis(mu: f64, on: &OrbitalElements, periapsis: f64, at: f64) -> Result<Maneuver, PlanError> {
    let (r, v) = state(mu, on, at)?;
    let here = r.norm();
    if !(periapsis > 0.0) || !(periapsis < here) {
        return Err(PlanError::Goal);
    }
    let out = r / here;
    let along = r.cross(v).cross(r).normalize();
    let (climb, level) = (v.dot(out), v.dot(along));
    // Energy and angular momentum here and at the periapsis agree for every
    // velocity (u out, w level) with a·w² - b·u² = c: a hyperbola, and what
    // is wanted is its point nearest to the velocity there is. Turning the
    // plane changes neither u nor w, so it only costs.
    let q = periapsis / here;
    let (a, b) = (1.0 - q * q, q * q);
    let c = 2.0 * mu / here * q * (1.0 - q);
    // The nearest point is where the way to it is square to the hyperbola:
    // u = climb / k, w = level·b / (1 - a·k), for the one k in 0..1/a that
    // puts them on it; a·w² - b·u² grows with k.
    let level_at = |k: f64| level * b / (1.0 - a * k);
    let (mut lo, mut hi) = (0.0, 1.0 / a);
    // Until the two meet: a hundred halvings and more for a k near nothing.
    for _ in 0..200 {
        let k = 0.5 * (lo + hi);
        if k <= lo || k >= hi {
            break;
        }
        if a * level_at(k).powi(2) - b * (climb / k).powi(2) < c {
            lo = k;
        } else {
            hi = k;
        }
    }
    let u = if climb != 0.0 {
        climb / hi
    } else {
        // Level flight, at an apsis. Where it is fast enough, dipping
        // towards the body is cheaper than slowing alone; up would do as
        // well.
        -((a * level_at(0.0).powi(2) - c).max(0.0) / b).sqrt()
    };
    let w = ((c + b * u * u) / a).sqrt();
    Maneuver::to_velocity(mu, on, at, out * u + along * w)
}

/// Turn the orbit into the plane whose angular momentum points along
/// `normal`, at the next crossing of that plane after `after`, its shape
/// kept. Of the two crossings an eccentric orbit has, the one farther out
/// is the cheaper: ask again after the first to compare.
pub fn change_plane(mu: f64, orbit: &OrbitalElements, normal: Vec3d, after: f64) -> Result<Maneuver, PlanError> {
    let (r, v) = state(mu, orbit, after)?;
    let normal = normal.normalize();
    if !(normal.norm() > 0.0) {
        return Err(PlanError::Goal);
    }
    let line = r.cross(v).normalize().cross(normal);
    if line.norm() < 1e-12 {
        // The same plane, or the same turned over: anywhere will do.
        return Maneuver::to_velocity(mu, orbit, after, turned_into(r, v, normal));
    }
    let ut = match (next_toward(mu, orbit, line, after), next_toward(mu, orbit, -line, after)) {
        (Ok(a), Ok(b)) => a.min(b),
        (Ok(a), Err(_)) | (Err(_), Ok(a)) => a,
        (Err(e), Err(_)) => return Err(e),
    };
    let (r, v) = state(mu, orbit, ut)?;
    Maneuver::to_velocity(mu, orbit, ut, turned_into(r, v, normal))
}

/// `v` turned about `r` into the plane of `normal`, which holds `r`.
fn turned_into(r: Vec3d, v: Vec3d, normal: Vec3d) -> Vec3d {
    let out = r.normalize();
    let climbing = out * v.dot(out);
    climbing + normal.cross(out).normalize() * (v - climbing).norm()
}

/// Change the orbit's inclination, its ascending node kept, at the next
/// crossing of the equator after `after`. (An orbit in the equator's plane
/// has its node at longitude `lan` of its elements.)
pub fn change_inclination(mu: f64, orbit: &OrbitalElements, inclination: f64, after: f64) -> Result<Maneuver, PlanError> {
    if !(0.0..=std::f64::consts::PI).contains(&inclination) {
        return Err(PlanError::Goal);
    }
    let (si, ci) = inclination.sin_cos();
    let (sl, cl) = orbit.lan.sin_cos();
    change_plane(mu, orbit, Vec3d::new(si * sl, -si * cl, ci), after)
}

/// The transfer that leaves `from` at `depart` along the ground's plane
/// (square to the radius) and meets the orbit `to` half a turn on, where the
/// second maneuver joins it. The second maneuver is on the orbit the first
/// makes, in that orbit's directions. For orbits in one plane; between two
/// circles it is Hohmann's, the cheapest of two burns.
///
/// It meets the orbit, not whatever flies on it: depart at a
/// [`hohmann_window`] for that.
pub fn hohmann(mu: f64, from: &OrbitalElements, to: &OrbitalElements, depart: f64) -> Result<[Maneuver; 2], PlanError> {
    let (r, v) = state(mu, from, depart)?;
    let (arrive, reach) = half_turn(mu, from, to, depart)?;
    let along = r.cross(v).cross(r).normalize();
    let first = Maneuver::to_velocity(mu, from, depart, along * speed_at_apsis(mu, r.norm(), reach))?;
    let between = first.after(mu, from).ok_or(PlanError::Goal)?;
    let joins = next_toward(mu, to, -r, arrive)?;
    let (_, there) = state(mu, to, joins)?;
    Ok([first, Maneuver::to_velocity(mu, &between, arrive, there)?])
}

/// When a transfer leaving `from` at `depart` is half a turn on, and `to`'s
/// radius there.
pub(crate) fn half_turn(mu: f64, from: &OrbitalElements, to: &OrbitalElements, depart: f64) -> Result<(f64, f64), PlanError> {
    let (r, v) = state(mu, from, depart)?;
    let (tr, tv) = state(mu, to, depart)?;
    let (h, th) = (r.cross(v), tr.cross(tv));
    if h.cross(th).norm().atan2(h.dot(th)) > SAME_PLANE {
        return Err(PlanError::Planes);
    }
    let there = next_toward(mu, to, -r, depart)?;
    let reach = state(mu, to, there)?.0.norm();
    let a = (r.norm() + reach) / 2.0;
    Ok((depart + TAU / 2.0 * (a * a * a / mu).sqrt(), reach))
}

/// The next time after `after` to leave `from` by [`hohmann`] and meet what
/// flies on `to` (its position as its elements have it), for two closed
/// orbits in one plane.
pub fn hohmann_window(mu: f64, from: &OrbitalElements, to: &OrbitalElements, after: f64) -> Result<f64, PlanError> {
    if !kepler::closed(from) || !kepler::closed(to) {
        return Err(PlanError::Never);
    }
    // How far the target is ahead of the meeting point when the vessel is
    // there, rad, -π..π.
    let ahead = |depart: f64| -> Result<f64, PlanError> {
        let (arrive, _) = half_turn(mu, from, to, depart)?;
        let (r, v) = state(mu, from, depart)?;
        let target = state(mu, to, arrive)?.0;
        let meet = -r;
        Ok(r.cross(v).normalize().dot(meet.cross(target)).atan2(meet.dot(target)))
    };
    let (pa, pb) = (kepler::period(mu, from), kepler::period(mu, to));
    let step = pa.min(pb) / 40.0;
    // The phase goes round once in the time one laps the other.
    let lap = 1.0 / (1.0 / pa - 1.0 / pb).abs();
    let steps = (1.5 * lap / step).min(20_000.0) as usize;
    let mut before = (after, ahead(after)?);
    for i in 1..=steps {
        let t = after + step * i as f64;
        let now = (t, ahead(t)?);
        if before.1.signum() != now.1.signum() && (before.1 - now.1).abs() < TAU / 2.0 {
            let (mut lo, mut hi) = (before, t);
            for _ in 0..60 {
                let mid = (lo.0 + hi) / 2.0;
                let f = ahead(mid)?;
                if f.signum() == lo.1.signum() {
                    lo = (mid, f);
                } else {
                    hi = mid;
                }
            }
            return Ok(hi);
        }
        before = now;
    }
    Err(PlanError::NoWindow)
}

/// Lambert's problem: the velocities at `from` and at `to` (positions) of
/// the orbit that goes from one to the other in `time` seconds, in less
/// than a whole turn, the way round that `normal` gives (its angular
/// momentum is on `normal`'s side). `None` where there is none to be had:
/// positions in line with the centre have no plane.
pub fn lambert(mu: f64, from: Vec3d, to: Vec3d, time: f64, normal: Vec3d) -> Option<(Vec3d, Vec3d)> {
    let (r1, r2) = (from.norm(), to.norm());
    let cross = from.cross(to);
    let usable = mu > 0.0 && r1 > 0.0 && r2 > 0.0 && time > 0.0 && time.is_finite() && cross.norm() > 1e-9 * r1 * r2;
    if !usable {
        return None;
    }
    let short = cross.dot(normal) >= 0.0;
    let cos = (from.dot(to) / (r1 * r2)).clamp(-1.0, 1.0);
    let sin = cross.norm() / (r1 * r2) * if short { 1.0 } else { -1.0 };
    // Universal variables (Bate, Mueller and White, §5.3): `psi` is the
    // square of the change of eccentric anomaly, negative for a hyperbola,
    // and the time grows with it, so bisection finds it.
    let a = sin * (r1 * r2 / (1.0 - cos)).sqrt();
    let y_of = |psi: f64| {
        let (c, s) = stumpff(psi);
        (r1 + r2 + a * (psi * s - 1.0) / c.sqrt(), c, s)
    };
    let time_of = |psi: f64| {
        let (y, c, s) = y_of(psi);
        if y < 0.0 {
            return 0.0; // below every orbit there is: the time is too short
        }
        ((y / c).powf(1.5) * s + a * y.sqrt()) / mu.sqrt()
    };
    let (mut lo, mut hi) = (-1.0, TAU * TAU);
    while time_of(lo) > time {
        lo *= 2.0;
        if lo < -1e5 {
            return None;
        }
    }
    for _ in 0..200 {
        let mid = (lo + hi) / 2.0;
        // A NaN (at the very end of the range) is a time too long.
        if time_of(mid) <= time {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let (y, _, _) = y_of((lo + hi) / 2.0);
    let f = 1.0 - y / r1;
    let g = a * (y / mu).sqrt();
    let g_dot = 1.0 - y / r2;
    let v1 = (to - from * f) / g;
    let v2 = (to * g_dot - from) / g;
    (v1.norm().is_finite() && v2.norm().is_finite()).then_some((v1, v2))
}

/// Stumpff's C and S.
fn stumpff(psi: f64) -> (f64, f64) {
    if psi > 1e-3 {
        let q = psi.sqrt();
        ((1.0 - q.cos()) / psi, (q - q.sin()) / (q * psi))
    } else if psi < -1e-3 {
        let q = (-psi).sqrt();
        ((q.cosh() - 1.0) / -psi, (q.sinh() - q) / (q * -psi))
    } else {
        (0.5 - psi / 24.0 + psi * psi / 720.0, 1.0 / 6.0 - psi / 120.0 + psi * psi / 5040.0)
    }
}

/// The transfer that leaves `from` at `depart` and meets what flies on `to`
/// at `arrive`, the way round `from` goes: any two orbits about one body.
/// The second maneuver, on the orbit the first makes, matches its velocity.
pub fn transfer(mu: f64, from: &OrbitalElements, to: &OrbitalElements, depart: f64, arrive: f64) -> Result<[Maneuver; 2], PlanError> {
    let (r, v) = state(mu, from, depart)?;
    let (tr, tv) = state(mu, to, arrive)?;
    let (leave, _) = lambert(mu, r, tr, arrive - depart, r.cross(v)).ok_or(PlanError::Goal)?;
    let first = Maneuver::to_velocity(mu, from, depart, leave)?;
    let between = first.after(mu, from).ok_or(PlanError::Goal)?;
    Ok([first, Maneuver::to_velocity(mu, &between, arrive, tv)?])
}
