//! Planning to a moon and back: which burn on an orbit about a body comes
//! by its moon at a height asked for, and which on an orbit about the moon
//! falls back to the body.
//!
//! The paths are patched conics, joined as the server joins them
//! (`nova-server`'s `trajectory.rs`): one body's gravity at a time, the
//! moon's inside its sphere of influence and the parent's outside; the
//! vessel changes over where it is the sphere's radius from the moon's
//! centre, and keeps its place and velocity there, less the moon's own.
//! Other moons are not looked at.
//!
//! A burn is planned as if given all at once, at `after` at the earliest:
//! the caller leaves itself the time for the first half of the real one.
//!
//! Radii are from the centre of the body they are about, m; all times and
//! epochs are UT in one clock, s.

use crate::plan::{self, state, Maneuver, PlanError};
use nova_sim::{kepler, OrbitalElements, Vec3d};
use std::f64::consts::TAU;

/// How far a plan's periapsis may be from the one asked for, m. A search
/// that finds one ends within a metre; one that ends farther off has come to
/// a jump, not to an answer.
const TRUE_TO: f64 = 10.0;

/// Steps one search for the moon's sphere may take: a transfer takes some
/// hundreds, and an orbit that shares the Mun's about twelve hundred.
const MOST_STEPS: usize = 2_000;

/// What waiting for a later chance to leave a moon has to save, m/s: less
/// than a fiftieth of what leaving the Mun takes is not worth hours.
const WORTH_WAITING: f64 = 5.0;

/// Chances to leave looked at in one month of the moon's. Between one and
/// the next its direction of flight turns by 6°, which costs the excess
/// speed half a hundredth at most.
const MOST_CHANCES: f64 = 64.0;

/// A moon, as planning sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moon {
    /// Its gravitational parameter, m³/s².
    pub mu: f64,
    /// The radius of its sphere of influence, m.
    pub sphere: f64,
    /// Its orbit about the parent.
    pub orbit: OrbitalElements,
}

/// Which way a path crosses the edge of the moon's sphere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crossing {
    /// From an orbit about the parent.
    Into,
    /// From an orbit about the moon.
    OutOf,
}

/// Where a path comes by the body on the other side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passage {
    /// When it crosses the sphere's edge. `None`: it passes the moon by
    /// outside the sphere.
    pub ut: Option<f64>,
    /// The periapsis on the other side; for a path that passes the sphere
    /// by, the nearest it comes to the moon's centre. The one runs into the
    /// other at the edge, so a search can come from outside.
    pub periapsis: f64,
}

/// The moon's orbit and sphere are ones a path can be patched at.
fn usable(mu: f64, moon: &Moon) -> Result<(), PlanError> {
    let ok = mu > 0.0
        && moon.mu > 0.0
        && kepler::closed(&moon.orbit)
        && moon.sphere > 0.0
        // The parent is outside the sphere.
        && moon.sphere < kepler::periapsis(&moon.orbit);
    if ok {
        Ok(())
    } else {
        Err(PlanError::Orbit)
    }
}

/// Follow `orbit` from `from` to the edge of the moon's sphere, across it,
/// and to the periapsis on the other side. An orbit about the parent
/// (`Into`) is followed once round, an open one until it is past the moon's.
pub fn periapsis_after(mu: f64, orbit: &OrbitalElements, moon: &Moon, way: Crossing, from: f64) -> Result<Passage, PlanError> {
    usable(mu, moon)?;
    match way {
        Crossing::Into => {
            let (ut, nearest) = meeting(mu, orbit, moon, from)?;
            let Some(ut) = ut else { return Ok(Passage { ut: None, periapsis: nearest }) };
            let (r, v) = state(mu, orbit, ut)?;
            let (mr, mv) = state(mu, &moon.orbit, ut)?;
            across(moon.mu, r - mr, v - mv, ut)
        }
        Crossing::OutOf => {
            state(moon.mu, orbit, from)?;
            let ut = kepler::radius_crossing(moon.mu, orbit, moon.sphere, true, from).ok_or(PlanError::Never)?;
            let (r, v) = state(moon.mu, orbit, ut)?;
            let (mr, mv) = state(mu, &moon.orbit, ut)?;
            across(mu, r + mr, v + mv, ut)
        }
    }
}

/// The passage of what is at `r`, moving at `v`, about the body it has
/// crossed over to.
fn across(mu: f64, r: Vec3d, v: Vec3d, ut: f64) -> Result<Passage, PlanError> {
    let el = kepler::from_state(mu, [r.x, r.y, r.z], [v.x, v.y, v.z], ut).ok_or(PlanError::Orbit)?;
    if !kepler::closed(&el) && r.dot(v) > 0.0 {
        return Err(PlanError::Never); // it leaves for good
    }
    Ok(Passage { ut: Some(ut), periapsis: kepler::periapsis(&el) })
}

/// When a vessel on `orbit` about the parent first enters the moon's sphere
/// after `from`, if it does, and the nearest it comes to the moon's centre
/// up to then.
fn meeting(mu: f64, orbit: &OrbitalElements, moon: &Moon, from: f64) -> Result<(Option<f64>, f64), PlanError> {
    // The sphere sweeps the shell between these two radii, and only there
    // can it be met.
    let inner = kepler::periapsis(&moon.orbit) - moon.sphere;
    let outer = kepler::apoapsis(&moon.orbit) + moon.sphere;
    let radius = state(mu, orbit, from)?.0.norm();
    if kepler::apoapsis(orbit) < inner || kepler::periapsis(orbit) > outer {
        return Err(PlanError::NoWindow);
    }
    let distance = |t: f64| Ok::<f64, PlanError>((state(mu, orbit, t)?.0 - state(mu, &moon.orbit, t)?.0).norm());
    if distance(from)? < moon.sphere {
        return Err(PlanError::Orbit); // about the wrong body
    }

    // The stretches of the path in the shell: until it falls out of it
    // inward, and from where it climbs into it again; no further than once
    // round, or, if it is open, out of the far side.
    let crossing = |r: f64, outbound: bool, after: f64| kepler::radius_crossing(mu, orbit, r, outbound, after).unwrap_or(f64::INFINITY);
    let last = if kepler::closed(orbit) { from + kepler::period(mu, orbit) } else { crossing(outer, true, from) };
    let falls = if radius < inner { from } else { crossing(inner, false, from) };
    let stretches = [(from, falls.min(last)), (crossing(inner, true, falls.min(last)), last)];

    // The two close at no more than the sum of their greatest speeds there.
    let fastest = |el: &OrbitalElements, r: f64| (mu * (2.0 / r - 1.0 / el.semi_major_axis)).max(0.0).sqrt();
    let closing = fastest(orbit, inner.max(kepler::periapsis(orbit))) + fastest(&moon.orbit, kepler::periapsis(&moon.orbit));
    // A step that skips no more than this of the sphere's breadth sees every
    // dip towards it; the bottom of the dip is then looked for by itself.
    let least_step = moon.sphere / 20.0 / closing;

    let mut nearest = f64::INFINITY;
    let mut left = MOST_STEPS;
    for (start, end) in stretches {
        if !(start < end) {
            continue;
        }
        if !end.is_finite() {
            return Err(PlanError::NoWindow); // open, and past the moon's orbit
        }
        let mut before = (start, distance(start)?);
        let mut now = before;
        nearest = nearest.min(now.1);
        while now.0 < end {
            left -= 1;
            if left == 0 {
                return Err(PlanError::NoWindow);
            }
            let t = (now.0 + ((now.1 - moon.sphere) / closing).max(least_step)).min(end);
            let next = (t, distance(t)?);
            // Where it is inside, or, between three steps, nearest.
            let mut inside = (next.1 < moon.sphere).then_some(t);
            if inside.is_none() && now.1 <= before.1 && now.1 <= next.1 {
                let (t, d) = least(&|t| distance(t).unwrap_or(f64::INFINITY), before.0, t);
                nearest = nearest.min(d);
                inside = (d < moon.sphere).then_some(t);
            }
            if let Some(inside) = inside {
                let (mut lo, mut hi) = (if inside < now.0 { before.0 } else { now.0 }, inside);
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    if distance(mid)? < moon.sphere {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                return Ok((Some(hi), moon.sphere));
            }
            nearest = nearest.min(next.1);
            (before, now) = (now, next);
        }
    }
    Ok((None, nearest))
}

/// Where between `lo` and `hi` a function with one dip there is least, and
/// what it is there: the golden section.
fn least(f: &impl Fn(f64) -> f64, mut lo: f64, mut hi: f64) -> (f64, f64) {
    const SHARE: f64 = 0.618_033_988_749_894_9;
    let (mut a, mut b) = (hi - SHARE * (hi - lo), lo + SHARE * (hi - lo));
    let (mut fa, mut fb) = (f(a), f(b));
    // Thirty leave 5e-7 of the span, and a dip is flat at its bottom.
    for _ in 0..30 {
        if fa <= fb {
            (hi, b, fb) = (b, a, fa);
            a = hi - SHARE * (hi - lo);
            fa = f(a);
        } else {
            (lo, a, fa) = (a, b, fb);
            b = lo + SHARE * (hi - lo);
            fb = f(b);
        }
    }
    if fa <= fb {
        (a, fa)
    } else {
        (b, fb)
    }
}

/// The cheapest prograde burn on `orbit` (about a body of `mu`), made
/// between `start` and `end`, whose path comes as low as `asked`, if one of
/// at most `most` m/s does. `lowest` says how low the path after a burn
/// comes.
///
/// How low a burn of one size can come has one dip over the time it is made
/// at, and the dip deepens as the burn grows. So the cheapest is the size
/// whose dip just touches `asked`; and there, at the bottom of the dip, a
/// burn made a little early or late matters least.
fn cheapest(mu: f64, orbit: &OrbitalElements, (start, end): (f64, f64), most: f64, asked: f64, lowest: impl Fn(&OrbitalElements, f64) -> Result<Passage, PlanError>) -> Option<Maneuver> {
    let burn = |ut: f64, prograde: f64| Maneuver { ut, prograde, normal: 0.0, radial: 0.0 };
    let height = |ut: f64, prograde: f64| {
        let path = burn(ut, prograde).after(mu, orbit)?;
        lowest(&path, ut).ok().map(|p| p.periapsis)
    };
    // Ten degrees apart where a whole turn of a round orbit is searched; a
    // dip is broader than that, so a sample falls in it.
    const SAMPLES: usize = 36;
    let step = (end - start) / SAMPLES as f64;
    let dip = |prograde: f64| {
        let f = |ut: f64| height(ut, prograde).unwrap_or(f64::INFINITY);
        let mut best = (start, f64::INFINITY);
        for i in 0..=SAMPLES {
            let ut = start + step * i as f64;
            let h = f(ut);
            if h < best.1 {
                best = (ut, h);
            }
        }
        if !best.1.is_finite() {
            return best;
        }
        let finer = least(&f, (best.0 - step).max(start), (best.0 + step).min(end));
        if finer.1 < best.1 {
            finer
        } else {
            best
        }
    };
    let mut at = dip(most);
    if !(at.1 <= asked) {
        return None;
    }
    let (mut lo, mut hi) = (0.0, most);
    // To a millionth of a metre per second, which is a tenth of a metre at
    // the other end.
    while hi - lo > 1e-6 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        let d = dip(mid);
        if d.1 <= asked {
            (hi, at) = (mid, d);
        } else {
            lo = mid;
        }
    }
    Some(burn(at.0, hi))
}

/// The burn on `from`, an orbit about the parent below the moon's, after
/// which the path comes by the moon at `periapsis`: the cheapest prograde
/// one at the first [`plan::hohmann_window`] after `after`. For orbits in
/// one plane, or nearly ([`plan::SAME_PLANE`]).
///
/// Which side of the moon it passes on is not chosen, and either can be
/// captured from for the same.
pub fn to_moon(mu: f64, from: &OrbitalElements, moon: &Moon, periapsis: f64, after: f64) -> Result<Maneuver, PlanError> {
    usable(mu, moon)?;
    state(mu, from, after)?;
    asked_at_moon(moon, periapsis)?;
    if !kepler::closed(from) {
        return Err(PlanError::Never);
    }
    if kepler::apoapsis(from) >= kepler::periapsis(&moon.orbit) - moon.sphere {
        return Err(PlanError::NoWindow); // it does not climb to the moon
    }
    // The sphere's breadth, seen from the parent, is what leaving early or
    // late can make up for; twice that to either side of the window.
    let either_side = 2.0 * moon.sphere / kepler::periapsis(&moon.orbit) / TAU * kepler::period(mu, from);
    let window = plan::hohmann_window(mu, from, &moon.orbit, after + either_side)?;
    // No more than what reaches the far edge of the sphere.
    let (r, v) = state(mu, from, window)?;
    let most = plan::speed_at_apsis(mu, r.norm(), kepler::apoapsis(&moon.orbit) + moon.sphere) - v.norm();
    let lowest = |path: &OrbitalElements, ut: f64| periapsis_after(mu, path, moon, Crossing::Into, ut);
    let m = cheapest(mu, from, (window - either_side, window + either_side), most, periapsis, lowest).ok_or(PlanError::NoWindow)?;
    let path = m.after(mu, from).ok_or(PlanError::Orbit)?;
    let there = lowest(&path, m.ut)?;
    if there.ut.is_some() && (there.periapsis - periapsis).abs() <= TRUE_TO {
        Ok(m)
    } else {
        Err(PlanError::NoWindow)
    }
}

/// A periapsis at the moon is above its centre and inside its sphere.
fn asked_at_moon(moon: &Moon, periapsis: f64) -> Result<(), PlanError> {
    if periapsis > 0.0 && periapsis < moon.sphere {
        Ok(())
    } else {
        Err(PlanError::Goal)
    }
}

/// The burn on `orbit`, a closed one about the moon, after which the vessel
/// leaves the moon and falls to `periapsis` about the parent without meeting
/// the moon again. It is on `orbit`, whose body is the moon.
///
/// It is prograde, whatever the orbit's plane: any plane holds the direction
/// against the moon's motion twice a month. So it looks a month ahead, and
/// takes the first chance that no later one betters by [`WORTH_WAITING`].
pub fn from_moon(mu: f64, orbit: &OrbitalElements, moon: &Moon, periapsis: f64, after: f64) -> Result<Maneuver, PlanError> {
    usable(mu, moon)?;
    let (_, moving) = state(mu, &moon.orbit, after)?;
    state(moon.mu, orbit, after)?;
    if !kepler::closed(orbit) || kepler::apoapsis(orbit) >= moon.sphere {
        return Err(PlanError::Never);
    }
    if !(periapsis > 0.0) || !(periapsis < kepler::periapsis(&moon.orbit)) {
        return Err(PlanError::Goal);
    }
    let (turn, month) = (kepler::period(moon.mu, orbit), kepler::period(mu, &moon.orbit));
    // No more than what leaves, from the orbit's lowest point, as fast as
    // the moon goes: against its motion that is a fall straight down.
    let r = kepler::periapsis(orbit);
    let most = (moving.norm_squared() + 2.0 * moon.mu / r).sqrt() - plan::speed_at_apsis(moon.mu, r, kepler::apoapsis(orbit));
    let lowest = |path: &OrbitalElements, ut: f64| periapsis_after(mu, path, moon, Crossing::OutOf, ut);

    let between = turn.max(month / MOST_CHANCES);
    let chances = (month / between).ceil().clamp(1.0, MOST_CHANCES) as usize;
    let mut chosen: Option<Maneuver> = None;
    for i in 0..chances {
        let start = after + between * i as f64;
        let within = chosen.map_or(most, |m| m.prograde - WORTH_WAITING);
        let Some(m) = cheapest(moon.mu, orbit, (start, start + turn), within, periapsis, lowest) else { continue };
        if m.after(moon.mu, orbit).is_some_and(|path| falls_to(mu, &path, moon, periapsis, m.ut)) {
            chosen = Some(m);
        }
    }
    chosen.ok_or(PlanError::NoWindow)
}

/// Whether `path`, about the moon, leaves it for that periapsis about the
/// parent and does not meet the moon again before.
fn falls_to(mu: f64, path: &OrbitalElements, moon: &Moon, periapsis: f64, from: f64) -> bool {
    let fall = || -> Result<bool, PlanError> {
        let out = periapsis_after(mu, path, moon, Crossing::OutOf, from)?;
        let ut = out.ut.ok_or(PlanError::Never)?;
        let (r, v) = state(moon.mu, path, ut)?;
        let (mr, mv) = state(mu, &moon.orbit, ut)?;
        let (r, v) = (r + mr, v + mv);
        let home = kepler::from_state(mu, [r.x, r.y, r.z], [v.x, v.y, v.z], ut).ok_or(PlanError::Orbit)?;
        let low = plan::next_periapsis(mu, &home, ut)?;
        // Ten seconds on it is clear of the edge it has just crossed.
        let again = meeting(mu, &home, moon, ut + 10.0)?.0;
        Ok((out.periapsis - periapsis).abs() <= TRUE_TO && again.is_none_or(|t| t > low))
    };
    fall().unwrap_or(false)
}

/// The smallest change of velocity at `at` on `on`, a path about the parent,
/// after which it comes by the moon at `periapsis`, on the side it would
/// have passed on. `on` need not quite reach the moon's sphere, but has to
/// come to the shell the sphere sweeps.
pub fn correct(mu: f64, on: &OrbitalElements, moon: &Moon, periapsis: f64, at: f64) -> Result<Maneuver, PlanError> {
    usable(mu, moon)?;
    asked_at_moon(moon, periapsis)?;
    let (_, moving) = state(mu, &moon.orbit, at)?;
    let speed = state(mu, on, at)?.1.norm();
    // The periapsis grows with the square of how far to the side the path is
    // aimed, near the moon's centre, and in step with it far out. This grows
    // in step with it all the way, which is what the steps below need. The
    // moon's own speed stands for the speed the two meet at.
    let bend = 2.0 * moon.mu / moving.norm_squared();
    let aside = |low: f64| (low * (low + bend)).sqrt();
    let change = |d: Vec3d| Maneuver { ut: at, prograde: d.x, normal: d.y, radial: d.z };
    let passage = |d: Vec3d| periapsis_after(mu, &change(d).after(mu, on).ok_or(PlanError::Orbit)?, moon, Crossing::Into, at);

    // Newton's method on one equation in three unknowns: each round goes to
    // the point nearest to no change at all on the plane that touches it.
    const PROBE: f64 = 0.01; // m/s: hundreds of metres at the moon, against a rounding of less than one
    // Where the paths wanted curve round more tightly than they are far off
    // (a large correction), whole steps swing to and fro across the nearest:
    // a step not half the last is halved.
    let mut d = Vec3d::ZERO;
    let mut last = f64::INFINITY;
    // Small corrections take under ten rounds; one still going after forty
    // goes nowhere.
    for _ in 0..40 {
        let here = passage(d)?;
        let slope = |axis: Vec3d| Ok::<f64, PlanError>((aside(passage(d + axis * PROBE)?.periapsis) - aside(here.periapsis)) / PROBE);
        let g = Vec3d::new(slope(Vec3d::new(1.0, 0.0, 0.0))?, slope(Vec3d::new(0.0, 1.0, 0.0))?, slope(Vec3d::new(0.0, 0.0, 1.0))?);
        let next = g * ((aside(periapsis) - aside(here.periapsis) + g.dot(d)) / g.norm_squared());
        // Farther off than its own speed it is no correction. (Nor is a NaN.)
        if !(next.norm() < speed) {
            return Err(PlanError::NoWindow);
        }
        let step = (next - d).norm();
        if here.ut.is_some() && (here.periapsis - periapsis).abs() <= TRUE_TO && step < 1e-3 {
            return Ok(change(d));
        }
        d = if step > last / 2.0 { (d + next) / 2.0 } else { next };
        last = step;
    }
    Err(PlanError::NoWindow)
}
