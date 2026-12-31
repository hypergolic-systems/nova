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
use std::f64::consts::FRAC_PI_2;

/// How far a plan's periapsis may be from the one asked for, m. A search
/// that finds one ends within a metre; one that ends farther off has come to
/// a jump, not to an answer.
const TRUE_TO: f64 = 10.0;

/// Steps one search for a moon's sphere may take. It only bounds the work: a
/// path that needs more (about a moon whose sphere is a speck on its orbit)
/// is not followed.
const MOST_STEPS: usize = 2_000;

/// The stretches of a path at the moon's distance in one turn: out and back,
/// and a third where it begins inside one.
const ONCE_ROUND: usize = 3;

/// Rounds a correction may take. It only bounds the work: one that has not
/// settled by then is not going to.
const MOST_ROUNDS: usize = 40;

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
        Crossing::Into => coming_by(mu, orbit, moon, from, ONCE_ROUND),
        Crossing::OutOf => {
            state(moon.mu, orbit, from)?;
            let ut = kepler::radius_crossing(moon.mu, orbit, moon.sphere, true, from).ok_or(PlanError::Never)?;
            let (r, v) = state(moon.mu, orbit, ut)?;
            let (mr, mv) = state(mu, &moon.orbit, ut)?;
            across(mu, r + mr, v + mv, ut)
        }
    }
}

/// [`periapsis_after`] into the moon's sphere, on the first `stretches` of
/// the path that are at the moon's distance ([`meeting`]).
fn coming_by(mu: f64, orbit: &OrbitalElements, moon: &Moon, from: f64, stretches: usize) -> Result<Passage, PlanError> {
    let near = meeting(mu, orbit, moon, from, stretches)?;
    if !near.inside {
        return Ok(Passage { ut: None, periapsis: near.distance });
    }
    let (r, v) = state(mu, orbit, near.ut)?;
    let (mr, mv) = state(mu, &moon.orbit, near.ut)?;
    across(moon.mu, r - mr, v - mv, near.ut)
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

/// Where a path about the parent enters the moon's sphere, or, if it does
/// not, is nearest to the moon.
#[derive(Clone, Copy)]
struct Near {
    ut: f64,
    /// From the moon's centre, m: the sphere's radius where it enters.
    distance: f64,
    inside: bool,
}

/// Where a vessel on `orbit` about the parent first enters the moon's sphere
/// after `from`, or is nearest to the moon, on the first `stretches` of its
/// path that are as far from the parent as the sphere comes.
fn meeting(mu: f64, orbit: &OrbitalElements, moon: &Moon, from: f64, stretches: usize) -> Result<Near, PlanError> {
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

    // The two close at no more than the sum of their greatest speeds there.
    let fastest = |el: &OrbitalElements, r: f64| (mu * (2.0 / r - 1.0 / el.semi_major_axis)).max(0.0).sqrt();
    let closing = fastest(orbit, inner.max(kepler::periapsis(orbit))) + fastest(&moon.orbit, kepler::periapsis(&moon.orbit));
    // In a step of a quarter of the sphere's radius the distance has no more
    // than one dip, so three samples show it; the bottom of the dip is then
    // looked for by itself.
    let least_step = moon.sphere / 4.0 / closing;

    // Once round, or, if it is open, until it is past the moon's orbit; and
    // of that only the stretches in the shell. The next edge of the shell
    // the path crosses ends one or begins one.
    let crossing = |r: f64, outbound: bool, after: f64| kepler::radius_crossing(mu, orbit, r, outbound, after).unwrap_or(f64::INFINITY);
    let last = from + kepler::period(mu, orbit);
    let mut nearest = Near { ut: from, distance: f64::INFINITY, inside: false };
    let mut left = MOST_STEPS;
    let mut start = if radius < inner {
        crossing(inner, true, from)
    } else if radius > outer {
        crossing(outer, false, from)
    } else {
        from
    };
    for _ in 0..stretches {
        if !(start < last) {
            break;
        }
        let end = crossing(inner, false, start).min(crossing(outer, true, start)).min(last);
        if !end.is_finite() {
            break;
        }
        let mut before = (start, distance(start)?);
        let mut now = before;
        if now.1 < nearest.distance {
            nearest = Near { ut: now.0, distance: now.1, inside: false };
        }
        while now.0 < end {
            left -= 1;
            if left == 0 {
                return Err(PlanError::NoWindow);
            }
            let t = (now.0 + ((now.1 - moon.sphere) / closing).max(least_step)).min(end);
            let next = (t, distance(t)?);
            // Where it is inside, or, between three steps, nearest.
            let mut low = next;
            if next.1 >= moon.sphere && now.1 <= before.1 && now.1 <= next.1 {
                low = least(&|t| distance(t).unwrap_or(f64::INFINITY), before.0, t, moon.sphere);
            }
            if low.1 < moon.sphere {
                let (mut lo, mut hi) = (if low.0 < now.0 { before.0 } else { now.0 }, low.0);
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    if distance(mid)? < moon.sphere {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                return Ok(Near { ut: hi, distance: moon.sphere, inside: true });
            }
            if low.1 < nearest.distance {
                nearest = Near { ut: low.0, distance: low.1, inside: false };
            }
            (before, now) = (now, next);
        }
        start = crossing(inner, true, end).min(crossing(outer, false, end));
    }
    if nearest.distance.is_finite() {
        Ok(nearest)
    } else {
        Err(PlanError::NoWindow) // open, and past the moon's orbit
    }
}

/// Where between `lo` and `hi` a function with one dip there is least, and
/// what it is there, or the first place found where it is under `enough`:
/// the golden section.
fn least(f: &impl Fn(f64) -> f64, mut lo: f64, mut hi: f64, enough: f64) -> (f64, f64) {
    const SHARE: f64 = 0.618_033_988_749_894_9;
    let (mut a, mut b) = (hi - SHARE * (hi - lo), lo + SHARE * (hi - lo));
    let (mut fa, mut fb) = (f(a), f(b));
    // Thirty leave 5e-7 of the span, and a dip is flat at its bottom.
    for _ in 0..30 {
        if fa.min(fb) < enough {
            break;
        }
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

/// The cheapest prograde burn on `orbit` (a closed one about a body of `mu`),
/// made in the `span` seconds after `start`, whose path comes as low as
/// `asked`, if one of `most` m/s does. `lowest` says how low the path after a
/// burn comes.
///
/// How low a burn of one size can come dips where it is made at the right
/// time, and a bigger burn has a deeper dip, at another time. So `span` has
/// to be long enough that every size finds its time in it: once round
/// everything there is to line up with. The cheapest is then the size whose
/// dip just touches `asked`; and there, at the bottom of the dip, a burn made
/// a little early or late matters least.
fn cheapest(mu: f64, orbit: &OrbitalElements, (start, span): (f64, f64), most: f64, asked: f64, lowest: impl Fn(&OrbitalElements, f64) -> Result<Passage, PlanError>) -> Option<Maneuver> {
    let burn = |ut: f64, prograde: f64| Maneuver { ut, prograde, normal: 0.0, radial: 0.0 };
    // Ten degrees of a turn apart, in eccentric anomaly: evenly in time they
    // would crowd at the far end of a long orbit and leave out the near one,
    // where the cheapest burns are.
    const SAMPLES: usize = 36;
    let mut times = [start; SAMPLES + 1];
    let (e, n) = (orbit.eccentricity, kepler::mean_motion(mu, orbit));
    let at_periapsis = kepler::periapsis_time(mu, orbit, start);
    // Kepler's equation, whose left side grows with the anomaly.
    let anomaly = |ut: f64| {
        let mean = (ut - at_periapsis) * n;
        let (mut lo, mut hi) = (mean - 1.0, mean + 1.0);
        for _ in 0..60 {
            let mid = 0.5 * (lo + hi);
            if mid - e * mid.sin() < mean {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        lo
    };
    let (first, last) = (anomaly(start), anomaly(start + span));
    for (i, t) in times.iter_mut().enumerate() {
        let x = first + (last - first) * i as f64 / SAMPLES as f64;
        *t = (at_periapsis + (x - e * x.sin()) / n).clamp(start, start + span);
    }
    let height = |ut: f64, prograde: f64| {
        let path = burn(ut, prograde).after(mu, orbit);
        path.and_then(|path| lowest(&path, ut).ok()).map_or(f64::INFINITY, |p| p.periapsis)
    };
    // When a burn of this size comes as low as asked, if ever: at a sample,
    // or in a dip between three.
    let reaches = |prograde: f64| -> Option<f64> {
        let f = |ut: f64| height(ut, prograde);
        let lows = times.map(f);
        if let Some(i) = lows.iter().position(|low| *low <= asked) {
            return Some(times[i]);
        }
        (0..=SAMPLES).find_map(|i| {
            let (before, after) = (i.saturating_sub(1), (i + 1).min(SAMPLES));
            if !lows[i].is_finite() || lows[before] < lows[i] || lows[after] < lows[i] {
                return None;
            }
            let (ut, low) = least(&f, times[before], times[after], asked);
            (low <= asked).then_some(ut)
        })
    };
    let mut at = reaches(most)?;
    let (mut lo, mut hi) = (0.0, most);
    // To a millionth of a metre per second, which is a tenth of a metre at
    // the other end.
    while hi - lo > 1e-6 {
        let mid = 0.5 * (lo + hi);
        if mid <= lo || mid >= hi {
            break;
        }
        match reaches(mid) {
            Some(ut) => (hi, at) = (mid, ut),
            None => lo = mid,
        }
    }
    if asked - height(at, hi) <= TRUE_TO {
        return Some(burn(at, hi));
    }
    // The dip was cut off, where a little less no longer counts as reaching
    // the moon on the way out, and what is left goes lower than asked. Its
    // other side is whole: up that, to the height asked.
    [-1.0, 1.0].into_iter().find_map(|way| {
        let mut below = at;
        let mut step = way * span * 1e-6;
        while height(below + step, hi) <= asked {
            below += step;
            step *= 2.0;
        }
        let mut above = below + step;
        for _ in 0..60 {
            let mid = 0.5 * (below + above);
            if height(mid, hi) <= asked {
                below = mid;
            } else {
                above = mid;
            }
        }
        ((start..=start + span).contains(&below) && asked - height(below, hi) <= TRUE_TO).then_some(burn(below, hi))
    })
}

/// The burn on `from`, an orbit about the parent below the moon's, after
/// which the path comes by the moon at `periapsis`, on its way out: the
/// cheapest prograde one in the first turn after `after` that has any. For
/// orbits in one plane, or nearly ([`plan::SAME_PLANE`]): a prograde burn
/// stays in its own plane, so a moon that is farther out of it than its pull
/// makes up for has no window.
///
/// On a round orbit every turn is as good. On a long one the time to leave
/// comes at another place each turn, and a burn costs least near the
/// periapsis; this does not wait for that.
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
    let far = kepler::apoapsis(from);
    if far >= kepler::periapsis(&moon.orbit) - moon.sphere {
        return Err(PlanError::NoWindow); // it does not climb to the moon
    }
    plan::half_turn(mu, from, &moon.orbit, after)?; // for the planes
    // Once round, and as much more as the moon has gone on meanwhile.
    let turn = 1.0 / (1.0 / kepler::period(mu, from) - 1.0 / kepler::period(mu, &moon.orbit));
    // No more than what escapes, which gets to the moon's orbit from
    // anywhere; from the apoapsis that takes the most. A hundredth over,
    // since a path that only just escapes is a parabola and has no elements.
    let most = 1.01 * (2.0 * mu / far).sqrt() - plan::speed_at_apsis(mu, far, kepler::periapsis(from));
    // On the way out: up to where the path leaves the moon's distance on the
    // far side. A burn that overshoots and meets the moon coming back can be
    // a little cheaper, but it takes days, and small errors grow with them.
    let lowest = |path: &OrbitalElements, ut: f64| coming_by(mu, path, moon, ut, 1);
    let on_turn = |i: usize| {
        let m = cheapest(mu, from, (after + turn * i as f64, turn), most, periapsis, lowest)?;
        let there = lowest(&m.after(mu, from)?, m.ut).ok()?;
        (there.ut.is_some() && (there.periapsis - periapsis).abs() <= TRUE_TO).then_some(m)
    };
    // The time to leave moves with the size of the burn. On a long orbit it
    // can move out over the end of the one turn, and then it is in the next.
    on_turn(0).or_else(|| on_turn(1)).ok_or(PlanError::NoWindow)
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
        let Some(m) = cheapest(moon.mu, orbit, (start, turn), within, periapsis, lowest) else { continue };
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
        let again = meeting(mu, &home, moon, ut + 10.0, ONCE_ROUND)?;
        Ok((out.periapsis - periapsis).abs() <= TRUE_TO && !(again.inside && again.ut <= low))
    };
    fall().unwrap_or(false)
}

/// The smallest change of velocity at `at` on `on`, a path about the parent,
/// after which it comes by the moon at `periapsis`, on whichever side takes
/// less. `on` need not quite reach the moon's sphere, but has to come to the
/// shell the sphere sweeps, and `at` has to be before it is met.
pub fn correct(mu: f64, on: &OrbitalElements, moon: &Moon, periapsis: f64, at: f64) -> Result<Maneuver, PlanError> {
    usable(mu, moon)?;
    asked_at_moon(moon, periapsis)?;
    let still = Aimed::after(mu, on, moon, at, Vec3d::ZERO)?;
    // A path can be moved out from the moon's centre to either side. Aimed
    // almost at the centre both take about as much, and each is tried.
    let turn = 0.5 * (2.0 * still.slopes[0].dot(still.slopes[1])).atan2(still.slopes[0].norm_squared() - still.slopes[1].norm_squared());
    let easy = still.slopes[0] * turn.cos() + still.slopes[1] * turn.sin();
    let (one, other) = (correct_towards(mu, on, moon, periapsis, at, easy), correct_towards(mu, on, moon, periapsis, at, -easy));
    match (one, other) {
        (Ok(a), Ok(b)) => Ok(if a.size() <= b.size() { a } else { b }),
        (Ok(a), Err(_)) | (Err(_), Ok(a)) => Ok(a),
        (Err(e), Err(_)) => Err(e),
    }
}

/// [`correct`], to the side of the moon that a change `towards` moves the
/// path to.
///
/// The periapsis asked for is a circle of what [`Aimed`] says. Each round
/// takes that as linear in the change of velocity (Newton's method) and goes
/// to the smallest change that is on the circle.
fn correct_towards(mu: f64, on: &OrbitalElements, moon: &Moon, periapsis: f64, at: f64, towards: Vec3d) -> Result<Maneuver, PlanError> {
    let speed = state(mu, on, at)?.1.norm();
    let (mut d, mut good) = (Vec3d::ZERO, Vec3d::ZERO);
    let mut last = f64::INFINITY;
    for _ in 0..MOST_ROUNDS {
        let Ok(here) = Aimed::after(mu, on, moon, at, d) else {
            // A step to a path that does not come to the moon's distance at
            // all was too long.
            d = (d + good) / 2.0;
            continue;
        };
        good = d;
        // The angular momentum of a path with this energy and periapsis.
        let asked = (2.0 * periapsis * (moon.mu + here.energy * periapsis)).sqrt();
        let next = here.smallest_onto(asked, d, towards);
        if !next.norm().is_finite() {
            return Err(PlanError::NoWindow);
        }
        // A change greater than the speed there is would be another transfer,
        // not a correction.
        let next = if next.norm() > speed { next.normalize() * speed } else { next };
        let step = (next - d).norm();
        if step < 1e-3 && here.low.ut.is_some() && (here.low.periapsis - periapsis).abs() <= TRUE_TO {
            return Ok(change(at, d));
        }
        // Large changes are not linear, and whole steps can swing to and fro
        // across the answer: a step not half the last is halved.
        d = if step > last / 2.0 { (d + next) / 2.0 } else { next };
        last = step;
    }
    Err(PlanError::NoWindow)
}

/// The maneuver at `ut` with `d` along prograde, normal and radial.
fn change(ut: f64, d: Vec3d) -> Maneuver {
    Maneuver { ut, prograde: d.x, normal: d.y, radial: d.z }
}

/// How a path about the parent is aimed at the moon: its angular momentum
/// about the moon at the sphere's edge (or where it is nearest). That says
/// how far to the side of the centre it is aimed, and to which side. It lies
/// square to the approach, so it has two components, and unlike the
/// periapsis it changes evenly with the path's velocity, through the centre
/// as anywhere.
struct Aimed {
    /// m²/s.
    aim: [f64; 2],
    /// What a change of velocity (prograde, normal, radial) does to it.
    slopes: [Vec3d; 2],
    /// Of the path about the moon, for each kilogram, J/kg.
    energy: f64,
    low: Passage,
}

impl Aimed {
    /// Of `on` after the change `d` at `at`.
    fn after(mu: f64, on: &OrbitalElements, moon: &Moon, at: f64, d: Vec3d) -> Result<Aimed, PlanError> {
        let passing = |d: Vec3d| {
            let path = change(at, d).after(mu, on).ok_or(PlanError::Orbit)?;
            let near = meeting(mu, &path, moon, at, ONCE_ROUND)?;
            let (r, v) = state(mu, &path, near.ut)?;
            let (mr, mv) = state(mu, &moon.orbit, near.ut)?;
            Ok::<_, PlanError>((near, r - mr, v - mv))
        };
        let (near, r, v) = passing(d)?;
        let low = if near.inside { across(moon.mu, r, v, near.ut)? } else { Passage { ut: None, periapsis: near.distance } };
        let h = r.cross(v);
        // Two directions square to the approach, from the axis farthest from
        // it.
        let axes = [Vec3d::new(1.0, 0.0, 0.0), Vec3d::new(0.0, 1.0, 0.0), Vec3d::new(0.0, 0.0, 1.0)];
        let away = if v.x.abs() <= v.y.abs() && v.x.abs() <= v.z.abs() {
            axes[0]
        } else if v.y.abs() <= v.z.abs() {
            axes[1]
        } else {
            axes[2]
        };
        let one = v.cross(away).normalize();
        let two = v.normalize().cross(one);
        // Hundreds of metres at the moon, against a rounding of less than one.
        const PROBE: f64 = 0.01; // m/s
        let mut slopes = [Vec3d::ZERO; 2];
        for axis in axes {
            let (_, r, v) = passing(d + axis * PROBE)?;
            let by = (r.cross(v) - h) / PROBE;
            slopes[0] += axis * by.dot(one);
            slopes[1] += axis * by.dot(two);
        }
        Ok(Aimed { aim: [h.dot(one), h.dot(two)], slopes, energy: v.norm_squared() / 2.0 - moon.mu / r.norm(), low })
    }

    /// The smallest change in all, `d` having been made, that takes the aim
    /// to `radius` from the centre, within a quarter turn of the way a change
    /// `towards` takes it.
    fn smallest_onto(&self, radius: f64, d: Vec3d, towards: Vec3d) -> Vec3d {
        let [one, two] = self.slopes;
        // The aim with no change made.
        let none = [self.aim[0] - one.dot(d), self.aim[1] - two.dot(d)];
        // The smallest change that moves the aim by (x, y) is made of the two
        // slopes.
        let (p, q, s) = (one.norm_squared(), one.dot(two), two.norm_squared());
        let whole = p * s - q * q;
        let onto = |angle: f64| {
            let (x, y) = (radius * angle.cos() - none[0], radius * angle.sin() - none[1]);
            one * ((s * x - q * y) / whole) + two * ((p * y - q * x) / whole)
        };
        let middle = two.dot(towards).atan2(one.dot(towards));
        let (angle, _) = least(&|angle| onto(angle).norm(), middle - FRAC_PI_2, middle + FRAC_PI_2, 0.0);
        onto(angle)
    }
}
