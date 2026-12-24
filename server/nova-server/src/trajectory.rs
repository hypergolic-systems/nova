//! Where a vessel on rails goes: patched conics (architecture D10, D11).
//!
//! A vessel that KSP's physics does not hold follows a Kepler orbit about
//! one body until something ends it: it leaves the body's sphere of
//! influence, enters a daughter body's, or reaches the surface. A
//! [`Patch`] is one such stretch; a [`Trajectory`] is the patch the vessel
//! is on followed by the ones after it, as far as they have been worked
//! out.
//!
//! Everything here is a function of the body table, an orbit and a time,
//! in f64, with no state of its own and no steps: where a vessel is at a
//! UT is evaluated from the patch that holds that UT, so a frame that
//! moves the clock by a second and one that moves it by a year arrive at
//! the same place. That is what lets KSP run at any warp rate with the
//! server's orbits ahead of it.
//!
//! ## What ends a patch
//!
//! - **Escape**: the orbit reaches the body's sphere of influence going
//!   outward. The time is exact (a radius crossing of a conic).
//! - **Impact**: the orbit reaches the body's radius going inward. Exact
//!   likewise. Where the ground is KSP's, the server does not know it away
//!   from its vessels, and the radius is the datum; where the server makes
//!   the ground it is looked for along the patch, and the patch ends where
//!   the vessel meets it ([`Trajectory::seek_ground`]).
//! - **Encounter**: the vessel comes within a daughter body's sphere of
//!   influence. There is no closed form for this, so it is searched for:
//!   the search steps forward by no more than the time in which the two
//!   could close the gap between them at their greatest speeds
//!   (conservative advancement), which cannot step over an encounter, and
//!   then bisects to the crossing. A daughter whose orbit the vessel's
//!   never comes near (by radius alone) is not searched at all, which is
//!   the common case and makes a parking orbit a single patch that never
//!   ends.
//! - **Horizon**: the search has only been made this far. Not an event:
//!   the patch carries on, and [`Trajectory::advance`] searches further
//!   when the clock nears it.
//!
//! Atmosphere entry does not end a patch (drag on rails is not modelled);
//! it is reported as an event of the patch ([`events`]).

use nova_sim::{Body, BodyId, Ephemeris, OrbitalElements};

use crate::orbit;
use crate::world::Orbit;

/// Patches worked out beyond the current one, at most.
pub const MAX_PATCHES: usize = 4;
/// The shortest step of an encounter search, seconds. An encounter that
/// lasts less than this may be passed over; at these speeds that is a graze
/// a few kilometres deep.
const MIN_STEP: f64 = 1.0;
/// How far past the clock an encounter search is kept, at least, seconds.
const MIN_LOOKAHEAD: f64 = 3_600.0;
/// How far ahead of the clock a search may be asked to go, seconds.
const MAX_LOOKAHEAD: f64 = 4.0e7;
/// Steps one encounter search may take before it stops at a horizon.
const MAX_SEARCH_STEPS: usize = 20_000;

pub fn body(bodies: &Ephemeris, id: u32) -> Option<&Body> {
    bodies.bodies().iter().find(|b| b.id.0 == id)
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// Position and velocity of a body relative to its parent at `ut`; zero
/// for the root.
pub fn body_state(bodies: &Ephemeris, b: &Body, ut: f64) -> ([f64; 3], [f64; 3]) {
    let parent_mu = b.parent.and_then(|p| body(bodies, p.0)).map(|p| p.mu);
    match (&b.orbit, parent_mu) {
        (Some(el), Some(mu)) => orbit::state_at(mu, el, ut).unwrap_or(([0.0; 3], [0.0; 3])),
        _ => ([0.0; 3], [0.0; 3]),
    }
}

/// Position of body `id` relative to the root body at `ut`.
pub fn body_position_absolute(bodies: &Ephemeris, id: u32, ut: f64) -> [f64; 3] {
    let mut at = body(bodies, id);
    let mut p = [0.0; 3];
    // The body table is a tree (checked when it is reported); the bound
    // only keeps a broken one from looping.
    for _ in 0..64 {
        let Some(b) = at else { break };
        p = add(p, body_state(bodies, b, ut).0);
        at = b.parent.and_then(|x| body(bodies, x.0));
    }
    p
}

/// The unit vector from body `id` towards the root body (the star) at
/// `ut`. `None` for the star itself.
pub fn sun_direction(bodies: &Ephemeris, id: u32, ut: f64) -> Option<[f64; 3]> {
    let p = body_position_absolute(bodies, id, ut);
    let n = norm(p);
    (n > 0.0).then(|| [-p[0] / n, -p[1] / n, -p[2] / n])
}

/// Position and velocity on `orbit` at `ut`, relative to its body.
pub fn state_at(bodies: &Ephemeris, orbit: &Orbit, ut: f64) -> Option<([f64; 3], [f64; 3])> {
    orbit::state_at(body(bodies, orbit.body)?.mu, &orbit.elements, ut)
}

/// Why a patch ends.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum PatchEnd {
    /// It does not: a closed orbit that nothing disturbs.
    Final,
    /// It leaves the body's sphere of influence, into the parent's.
    Escape { to: u32 },
    /// It enters a daughter body's sphere of influence.
    Encounter { to: u32 },
    /// It reaches the surface.
    Impact,
    /// Encounters have been searched for up to here and no further.
    Horizon,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Patch {
    pub orbit: Orbit,
    pub start: f64,
    /// Infinite for [`PatchEnd::Final`].
    pub end: f64,
    pub end_kind: PatchEnd,
    /// Made ground (`crate::made_ground`) has been looked for along it, and
    /// `end` is where it meets it if it does.
    pub ground_sought: bool,
}

/// An upcoming point on a trajectory, for display and for warp limits.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum EventKind {
    Periapsis,
    Apoapsis,
    Escape { to: u32 },
    Encounter { to: u32 },
    AtmosphereEntry,
    Impact,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Event {
    pub kind: EventKind,
    pub ut: f64,
    /// The body of the patch the event belongs to.
    pub body: u32,
}

/// The greatest speed on an orbit, m/s: at its periapsis.
fn max_speed(mu: f64, el: &OrbitalElements) -> f64 {
    let rp = orbit::periapsis(el);
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(rp > 0.0) {
        return f64::INFINITY;
    }
    // Vis-viva; -1/a is positive for a hyperbola.
    (mu * (2.0 / rp - 1.0 / el.semi_major_axis)).max(0.0).sqrt()
}

/// The first time in `(from, until]` at which a vessel on `el` about `b`
/// is inside the sphere of influence of `b`'s daughter `c`.
///
/// `Ok(t)`: the encounter. `Err(t)`: none up to `t`, which is `until`
/// unless the step budget ran out first.
fn encounter(b: &Body, el: &OrbitalElements, c: &Body, from: f64, until: f64) -> Result<f64, f64> {
    let Some(c_el) = &c.orbit else { return Err(until) };
    let soi = c.soi_radius;
    // By radius alone: the vessel's range of distances from `b` against the
    // shell the daughter's sphere sweeps.
    let reach = orbit::apoapsis(el).min(b.soi_radius);
    if reach < orbit::periapsis(c_el) - soi || orbit::periapsis(el) > orbit::apoapsis(c_el) + soi {
        return Err(until);
    }
    let closing = max_speed(b.mu, el) + max_speed(b.mu, c_el);
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(closing > 0.0) || !closing.is_finite() || !(soi > 0.0) {
        return Err(until);
    }
    let gap = |t: f64| -> Option<f64> {
        let v = orbit::state_at(b.mu, el, t)?.0;
        let d = orbit::state_at(b.mu, c_el, t)?.0;
        Some(norm(sub(v, d)) - soi)
    };
    let mut t = from;
    // The last sample that was outside the sphere.
    let mut outside = from;
    // A vessel that has just left this sphere starts on its edge; it has
    // not met it again until it has first been clear of it.
    let mut clear = false;
    for _ in 0..MAX_SEARCH_STEPS {
        let Some(g) = gap(t) else { return Err(until) };
        if g < 0.0 && clear {
            // Inside: the crossing is between the last sample and this one.
            let (mut lo, mut hi) = (outside, t);
            for _ in 0..80 {
                let mid = 0.5 * (lo + hi);
                if mid <= lo || mid >= hi {
                    break;
                }
                match gap(mid) {
                    Some(m) if m < 0.0 => hi = mid,
                    _ => lo = mid,
                }
            }
            return Ok(hi);
        }
        if g > 1e-6 * soi {
            clear = true;
        }
        if g >= 0.0 {
            outside = t;
        }
        if t >= until {
            return Err(until);
        }
        let step = if clear { (g / closing).max(MIN_STEP) } else { MIN_STEP };
        t = (t + step).min(until);
    }
    Err(t)
}

/// What ends the patch on `orbit` that starts at `from`, looking no
/// further than `until` for encounters.
fn end_of(bodies: &Ephemeris, orbit: &Orbit, from: f64, until: f64) -> (f64, PatchEnd) {
    let Some(b) = body(bodies, orbit.body) else { return (f64::INFINITY, PatchEnd::Final) };
    let el = &orbit.elements;
    let mut end = (f64::INFINITY, PatchEnd::Final);
    if let (Some(parent), Some((r, _))) = (b.parent, orbit::state_at(b.mu, el, from)) {
        // Already outside the sphere (a state reported from beyond it):
        // it has left.
        if norm(r) > b.soi_radius * (1.0 + 1e-6) {
            return (from, PatchEnd::Escape { to: parent.0 });
        }
    }
    let floor = b.radius + b.surface.lowest_m;
    if orbit::periapsis(el) < floor {
        if let Some(t) = orbit::radius_crossing(b.mu, el, floor, false, from) {
            end = (t, PatchEnd::Impact);
        }
    }
    if let Some(parent) = b.parent {
        if orbit::apoapsis(el) > b.soi_radius {
            if let Some(t) = orbit::radius_crossing(b.mu, el, b.soi_radius, true, from) {
                if t < end.0 {
                    end = (t, PatchEnd::Escape { to: parent.0 });
                }
            }
        }
    }
    // Encounters, up to whichever comes first.
    let mut searched = until.min(end.0);
    let mut searchable = false;
    for child in bodies.children(BodyId(orbit.body)) {
        let Some(c) = body(bodies, child.0) else { continue };
        let Some(c_el) = &c.orbit else { continue };
        let reach = orbit::apoapsis(el).min(b.soi_radius);
        if reach < orbit::periapsis(c_el) - c.soi_radius || orbit::periapsis(el) > orbit::apoapsis(c_el) + c.soi_radius {
            continue;
        }
        searchable = true;
        match encounter(b, el, c, from, searched.min(end.0)) {
            Ok(t) => {
                if t < end.0 {
                    end = (t, PatchEnd::Encounter { to: c.id.0 });
                }
                searched = searched.min(t);
            }
            Err(t) => searched = searched.min(t),
        }
    }
    if searchable && searched < end.0 {
        // Nothing found in the part that was searched.
        return (searched, PatchEnd::Horizon);
    }
    end
}

/// The orbit a vessel is on once it has crossed from `orbit`'s body into
/// `to` (its parent or one of its daughters) at `ut`.
fn crossed(bodies: &Ephemeris, orbit: &Orbit, to: u32, ut: f64) -> Option<Orbit> {
    let from_body = body(bodies, orbit.body)?;
    let to_body = body(bodies, to)?;
    let (r, v) = orbit::state_at(from_body.mu, &orbit.elements, ut)?;
    let (r, v) = if from_body.parent == Some(to_body.id) {
        let (br, bv) = body_state(bodies, from_body, ut);
        (add(r, br), add(v, bv))
    } else if to_body.parent == Some(from_body.id) {
        let (br, bv) = body_state(bodies, to_body, ut);
        (sub(r, br), sub(v, bv))
    } else {
        return None;
    };
    Some(Orbit { body: to, elements: orbit::from_state(to_body.mu, r, v, ut)? })
}

/// How far ahead of the clock encounters are searched for on `orbit`.
fn lookahead(bodies: &Ephemeris, orbit: &Orbit) -> f64 {
    let period = body(bodies, orbit.body).map_or(f64::INFINITY, |b| orbit::period(b.mu, &orbit.elements));
    if period.is_finite() {
        period.clamp(MIN_LOOKAHEAD, MAX_LOOKAHEAD)
    } else {
        MAX_LOOKAHEAD
    }
}

/// The patch a vessel is on and the ones that follow.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Trajectory {
    /// The current patch first. Empty for a vessel that is not in orbit.
    pub patches: Vec<Patch>,
}

/// What [`Trajectory::advance`] found.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Advanced {
    /// The vessel crossed into another body's sphere of influence at `ut`
    /// and is on `orbit` now.
    Crossed { ut: f64, orbit: Orbit, kind: PatchEnd },
    /// The vessel reached the surface at `ut`.
    Impact { ut: f64 },
}

impl Trajectory {
    /// The trajectory of a vessel that is on `orbit` at `ut`.
    pub fn new(bodies: &Ephemeris, orbit: Orbit, ut: f64) -> Trajectory {
        let mut t = Trajectory { patches: Vec::new() };
        t.push(bodies, orbit, ut, ut);
        // The patch began when the vessel came onto this orbit, which is
        // the orbit's epoch: the same whenever the trajectory is worked out.
        if let Some(p) = t.patches.first_mut() {
            p.start = p.start.min(orbit.elements.epoch);
        }
        t.extend(bodies, ut);
        t
    }

    /// End the first patch that meets made ground where it does, looking
    /// from `now` over each patch's first time round (a later one meets
    /// ground that has turned: the core looks as it flies). `terrain`: the
    /// ground of a body, if it is made. `left`: how many patches may still
    /// be searched that come down to where ground can be; one not searched is
    /// left for the next call.
    pub fn seek_ground<'a>(&mut self, bodies: &Ephemeris, now: f64, left: &mut usize, terrain: impl Fn(u32) -> Option<&'a nova_terrain::Terrain>) {
        /// Looks along one patch, at most (some 10 ms).
        const MOST: usize = 512;
        for i in 0..self.patches.len() {
            let p = &mut self.patches[i];
            let (Some(b), Some(ground)) = (body(bodies, p.orbit.body), terrain(p.orbit.body)) else { continue };
            if p.ground_sought {
                continue;
            }
            if orbit::periapsis(&p.orbit.elements) <= b.radius + b.surface.highest_m {
                if *left == 0 {
                    return;
                }
                *left -= 1;
            }
            p.ground_sought = true;
            let from = p.start.max(now);
            let to = p.end.min(from + orbit::period(b.mu, &p.orbit.elements));
            if !to.is_finite() {
                continue;
            }
            if let Some(at) = crate::made_ground::meets_ground(ground, b, &p.orbit.elements, from, to, MOST) {
                p.end = at;
                p.end_kind = PatchEnd::Impact;
                self.patches.truncate(i + 1);
                return;
            }
        }
    }

    /// Look for made ground along what is flown from `from` to `ut`, with
    /// at most `most` looks a patch, and end the patch that meets it there:
    /// [`Trajectory::advance`] then reports the impact. Whatever a patch is
    /// foretold to end in: [`Trajectory::seek_ground`] looks from farther
    /// and may have passed over a ridge.
    pub fn meet_ground<'a>(&mut self, bodies: &Ephemeris, from: f64, ut: f64, most: usize, terrain: impl Fn(u32) -> Option<&'a nova_terrain::Terrain>) {
        /// An end found this close to the one foretold is the same, s.
        const SAME: f64 = 1e-3;
        for (i, p) in self.patches.iter_mut().enumerate() {
            if p.start > ut {
                return;
            }
            let (Some(b), Some(ground)) = (body(bodies, p.orbit.body), terrain(p.orbit.body)) else { continue };
            let Some(at) = crate::made_ground::meets_ground(ground, b, &p.orbit.elements, from.max(p.start), ut.min(p.end), most) else { continue };
            if p.end_kind != PatchEnd::Impact || at < p.end - SAME {
                p.end = at;
                p.end_kind = PatchEnd::Impact;
            }
            self.patches.truncate(i + 1);
            return;
        }
    }

    pub fn current(&self) -> Option<&Patch> {
        self.patches.first()
    }

    /// Append the patch on `orbit` from `start`, searched to a lookahead
    /// past `now`.
    fn push(&mut self, bodies: &Ephemeris, orbit: Orbit, start: f64, now: f64) {
        let until = now.max(start) + lookahead(bodies, &orbit);
        let (end, end_kind) = end_of(bodies, &orbit, start, until);
        self.patches.push(Patch { orbit, start, end, end_kind, ground_sought: false });
    }

    /// Work out the patches that follow the last one, up to
    /// [`MAX_PATCHES`] beyond the current, and search a patch that ends at
    /// a horizon further when the clock is near it.
    pub fn extend(&mut self, bodies: &Ephemeris, now: f64) {
        for _ in 0..(MAX_PATCHES + 2) {
            let Some(last) = self.patches.last().copied() else { return };
            match last.end_kind {
                PatchEnd::Final | PatchEnd::Impact => return,
                PatchEnd::Horizon => {
                    let ahead = lookahead(bodies, &last.orbit);
                    if last.end >= now + 0.5 * ahead {
                        return;
                    }
                    // Search on from where the last search stopped: the
                    // same patch, known further.
                    let (end, end_kind) = end_of(bodies, &last.orbit, last.end, now.max(last.end) + 2.0 * ahead);
                    if let Some(p) = self.patches.last_mut() {
                        p.end = end;
                        p.end_kind = end_kind;
                        // Nobody has looked for ground on what is new of it.
                        p.ground_sought = false;
                    }
                }
                PatchEnd::Escape { to } | PatchEnd::Encounter { to } => {
                    if self.patches.len() > MAX_PATCHES {
                        return;
                    }
                    match crossed(bodies, &last.orbit, to, last.end) {
                        Some(orbit) => self.push(bodies, orbit, last.end, now),
                        None => {
                            // No orbit on the other side (a degenerate
                            // state): the vessel stays on this one.
                            log::warn!(target: "orbit", "a sphere-of-influence crossing into body {to} at UT {} has no orbit; the patch is held", last.end);
                            if let Some(p) = self.patches.last_mut() {
                                p.end = f64::INFINITY;
                                p.end_kind = PatchEnd::Final;
                            }
                            return;
                        }
                    }
                }
            }
        }
    }

    /// Move to `ut`: everything that ends at or before it has happened.
    /// Returns the crossings and the impact passed on the way, in order;
    /// after an impact the trajectory is empty.
    pub fn advance(&mut self, bodies: &Ephemeris, ut: f64) -> Vec<Advanced> {
        let mut out = Vec::new();
        // Bounded: each pass removes a patch or pushes a horizon forward by
        // at least a lookahead.
        for _ in 0..100_000 {
            self.extend(bodies, ut);
            let Some(first) = self.patches.first().copied() else { break };
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            if !(first.end <= ut) {
                break;
            }
            match first.end_kind {
                PatchEnd::Final | PatchEnd::Horizon => break,
                PatchEnd::Impact => {
                    self.patches.clear();
                    out.push(Advanced::Impact { ut: first.end });
                    break;
                }
                PatchEnd::Escape { .. } | PatchEnd::Encounter { .. } => {
                    if self.patches.len() < 2 {
                        break;
                    }
                    self.patches.remove(0);
                    if let Some(next) = self.patches.first() {
                        out.push(Advanced::Crossed { ut: first.end, orbit: next.orbit, kind: first.end_kind });
                    }
                }
            }
        }
        out
    }
}

/// The events of one patch that fall in `(after, patch.end]`: the next
/// periapsis and apoapsis, atmosphere entry, and what ends it.
/// `atmosphere` is the depth of the body's atmosphere, 0 for none.
pub fn events(bodies: &Ephemeris, patch: &Patch, after: f64, atmosphere: f64) -> Vec<Event> {
    let mut out = Vec::new();
    let Some(b) = body(bodies, patch.orbit.body) else { return out };
    let el = &patch.orbit.elements;
    let id = patch.orbit.body;
    let after = after.max(patch.start);
    let within = |t: f64| t > after && t <= patch.end;
    let n = orbit::mean_motion(b.mu, el);
    if n > 0.0 && n.is_finite() {
        let tp = orbit::periapsis_time(b.mu, el, after);
        if orbit::closed(el) {
            let p = std::f64::consts::TAU / n;
            let next_pe = if tp > after { tp } else { tp + p };
            if within(next_pe) && orbit::periapsis(el) > b.radius {
                out.push(Event { kind: EventKind::Periapsis, ut: next_pe, body: id });
            }
            let ap = tp + 0.5 * p;
            let next_ap = if ap > after { ap } else { ap + p };
            if within(next_ap) && orbit::apoapsis(el) < b.soi_radius {
                out.push(Event { kind: EventKind::Apoapsis, ut: next_ap, body: id });
            }
        } else if within(tp) && orbit::periapsis(el) > b.radius {
            out.push(Event { kind: EventKind::Periapsis, ut: tp, body: id });
        }
    }
    if atmosphere > 0.0 {
        if let Some(t) = orbit::radius_crossing(b.mu, el, b.radius + atmosphere, false, after) {
            if within(t) {
                out.push(Event { kind: EventKind::AtmosphereEntry, ut: t, body: id });
            }
        }
    }
    let kind = match patch.end_kind {
        PatchEnd::Escape { to } => Some(EventKind::Escape { to }),
        PatchEnd::Encounter { to } => Some(EventKind::Encounter { to }),
        PatchEnd::Impact => Some(EventKind::Impact),
        PatchEnd::Final | PatchEnd::Horizon => None,
    };
    if let Some(kind) = kind {
        if patch.end > after {
            out.push(Event { kind, ut: patch.end, body: id });
        }
    }
    out.sort_by(|a, b| a.ut.total_cmp(&b.ut));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_sim::fixtures::{ids, kerbol_bodies};

    fn bodies() -> Ephemeris {
        Ephemeris::new(kerbol_bodies())
    }

    const KERBIN: u32 = 1;
    const MUN: u32 = 2;
    const SUN: u32 = 0;

    fn orbit_from(bodies: &Ephemeris, b: u32, r: [f64; 3], v: [f64; 3], ut: f64) -> Orbit {
        Orbit { body: b, elements: orbit::from_state(body(bodies, b).unwrap().mu, r, v, ut).unwrap() }
    }

    /// Position and velocity relative to the star.
    fn absolute(bodies: &Ephemeris, o: &Orbit, ut: f64) -> ([f64; 3], [f64; 3]) {
        let (mut r, mut v) = state_at(bodies, o, ut).unwrap();
        let mut at = body(bodies, o.body);
        while let Some(b) = at {
            let (br, bv) = body_state(bodies, b, ut);
            r = add(r, br);
            v = add(v, bv);
            at = b.parent.and_then(|p| body(bodies, p.0));
        }
        (r, v)
    }

    #[test]
    fn body_positions_agree_with_nova_sims_ephemeris() {
        let b = bodies();
        let mut worst: f64 = 0.0;
        for id in [ids::KERBIN, ids::MUN, ids::MINMUS, ids::DUNA] {
            for k in 0..200 {
                let ut = k as f64 * 461_333.3;
                let theirs = b.body_position_absolute(id, ut);
                let ours = body_position_absolute(&b, id.0, ut);
                let d = norm(sub(ours, [theirs.x, theirs.y, theirs.z]));
                worst = worst.max(d / theirs.norm());
            }
        }
        assert!(worst < 1e-12, "worst relative disagreement {worst:e}");
    }

    #[test]
    fn a_parking_orbit_is_one_patch_that_never_ends_and_costs_no_search() {
        let b = bodies();
        let o = Orbit { body: KERBIN, elements: OrbitalElements::circular(700_000.0) };
        let mut t = Trajectory::new(&b, o, 0.0);
        assert_eq!(t.patches.len(), 1);
        assert_eq!(t.patches[0].end_kind, PatchEnd::Final);
        assert!(t.advance(&b, 9.2e6 * 10.0).is_empty(), "ten years on, nothing has happened");
        assert_eq!(t.patches[0].orbit, o);
    }

    #[test]
    fn a_sub_orbital_arc_ends_at_the_surface_at_the_analytic_time() {
        let b = bodies();
        // Straight up from 100 km at 500 m/s with a little sideways speed.
        let o = orbit_from(&b, KERBIN, [700_000.0, 0.0, 0.0], [500.0, 200.0, 0.0], 100.0);
        let mut t = Trajectory::new(&b, o, 100.0);
        let p = t.patches[0];
        assert_eq!(p.end_kind, PatchEnd::Impact);
        let (r, v) = state_at(&b, &o, p.end).unwrap();
        assert!((norm(r) - 600_000.0).abs() < 1e-3, "at the surface: {}", norm(r));
        assert!(r[0] * v[0] + r[1] * v[1] + r[2] * v[2] < 0.0, "going down");
        assert!(p.end > 100.0 && p.end < 2_000.0);
        // Atmosphere entry comes first, at the edge of the atmosphere.
        let ev = events(&b, &p, 100.0, 70_000.0);
        let entry = ev.iter().find(|e| e.kind == EventKind::AtmosphereEntry).expect("entry");
        assert!((norm(state_at(&b, &o, entry.ut).unwrap().0) - 670_000.0).abs() < 1e-3);
        assert!(entry.ut < p.end);
        assert_eq!(ev.last().unwrap().kind, EventKind::Impact);
        // Advancing past it reports the impact once and leaves nothing.
        assert!(t.advance(&b, p.end - 1.0).is_empty());
        assert_eq!(t.advance(&b, p.end + 5.0), vec![Advanced::Impact { ut: p.end }]);
        assert!(t.patches.is_empty());
        assert!(t.advance(&b, p.end + 50.0).is_empty());
    }

    /// A transfer from low Kerbin orbit that arrives at the Mun's orbit
    /// just ahead of the Mun.
    fn to_the_mun(b: &Ephemeris, lead_deg: f64) -> Orbit {
        // Hohmann: periapsis 700 km, apoapsis 12,000 km, from +X at UT 0.
        let (rp, ra) = (700_000.0_f64, 12_000_000.0_f64);
        let mu = body(b, KERBIN).unwrap().mu;
        let a = 0.5 * (rp + ra);
        let vp = (mu * (2.0 / rp - 1.0 / a)).sqrt();
        let half = std::f64::consts::PI * (a * a * a / mu).sqrt();
        // The Mun is at angle n·t from +X; the vessel reaches apoapsis at
        // angle pi at `half`. Start so that the Mun is `lead` short of it.
        let n_mun = (mu / 12_000_000.0_f64.powi(3)).sqrt();
        let start = (std::f64::consts::PI - lead_deg.to_radians()) / n_mun - half;
        orbit_from(b, KERBIN, [rp, 0.0, 0.0], [0.0, vp, 0.0], start)
    }

    #[test]
    fn a_mun_flyby_is_three_patches_that_join_in_position_and_velocity() {
        let b = bodies();
        // Aimed to pass 200 km above the Mun's surface.
        let o = to_the_mun(&b, 14.0);
        let t0 = o.elements.epoch;
        let t = Trajectory::new(&b, o, t0);
        let kinds: Vec<PatchEnd> = t.patches.iter().map(|p| p.end_kind).collect();
        assert!(matches!(kinds[0], PatchEnd::Encounter { to: MUN }), "{kinds:?}");
        assert!(matches!(kinds[1], PatchEnd::Escape { to: KERBIN }), "{kinds:?}");
        assert_eq!(t.patches[1].orbit.body, MUN);
        assert!(t.patches[1].orbit.elements.eccentricity > 1.0, "a flyby is a hyperbola about the Mun");
        assert_eq!(t.patches[2].orbit.body, KERBIN);
        let soi = body(&b, MUN).unwrap().soi_radius;
        for pair in t.patches.windows(2) {
            let at = pair[0].end;
            assert_eq!(pair[1].start, at);
            let (r0, v0) = absolute(&b, &pair[0].orbit, at);
            let (r1, v1) = absolute(&b, &pair[1].orbit, at);
            assert!(norm(sub(r0, r1)) < 1e-3, "position jumps by {} m", norm(sub(r0, r1)));
            assert!(norm(sub(v0, v1)) < 1e-6, "velocity jumps by {} m/s", norm(sub(v0, v1)));
            // And the crossing is on the Mun's sphere.
            let about_mun = if pair[0].orbit.body == MUN { &pair[0].orbit } else { &pair[1].orbit };
            let d = norm(state_at(&b, about_mun, at).unwrap().0);
            assert!((d - soi).abs() < 1.0, "crossing at {d} m from the Mun, its sphere is {soi}");
        }
        // The flyby changed the orbit about Kerbin.
        assert!((t.patches[2].orbit.elements.semi_major_axis - o.elements.semi_major_axis).abs() > 1e5);

        // Advancing in one jump and in many small steps arrives at the same patch.
        let end = t.patches[1].end + 1000.0;
        let mut jump = Trajectory::new(&b, o, t0);
        let crossed = jump.advance(&b, end);
        assert_eq!(crossed.len(), 2);
        let mut steps = Trajectory::new(&b, o, t0);
        let mut seen = Vec::new();
        let mut ut = t0;
        while ut < end {
            ut = (ut + 37.0).min(end);
            seen.extend(steps.advance(&b, ut));
        }
        assert_eq!(seen, crossed);
        assert_eq!(steps.patches[0].orbit, jump.patches[0].orbit);
    }

    #[test]
    fn an_orbit_inside_the_muns_sphere_stays_there() {
        let b = bodies();
        // Captured: a closed orbit about the Mun, well inside its sphere.
        let mun = body(&b, MUN).unwrap();
        let v = (mun.mu / 300_000.0).sqrt();
        let o = orbit_from(&b, MUN, [300_000.0, 0.0, 0.0], [0.0, v * 1.1, 0.0], 0.0);
        let mut t = Trajectory::new(&b, o, 0.0);
        assert_eq!(t.patches.len(), 1);
        assert_eq!(t.patches[0].end_kind, PatchEnd::Final);
        assert!(t.advance(&b, 1.0e8).is_empty());
        // One whose apoapsis is beyond the sphere leaves it for Kerbin.
        let o = orbit_from(&b, MUN, [300_000.0, 0.0, 0.0], [0.0, v * 1.39, 0.0], 0.0);
        assert!(orbit::closed(&o.elements) && orbit::apoapsis(&o.elements) > mun.soi_radius);
        let t = Trajectory::new(&b, o, 0.0);
        assert_eq!(t.patches[0].end_kind, PatchEnd::Escape { to: KERBIN });
        assert_eq!(t.patches[1].orbit.body, KERBIN);
    }

    #[test]
    fn leaving_kerbin_ends_in_an_orbit_about_the_sun() {
        let b = bodies();
        let kerbin = body(&b, KERBIN).unwrap();
        // 1.5 times circular speed at 700 km: a hyperbola.
        let v = (kerbin.mu / 700_000.0).sqrt() * 1.5;
        let o = orbit_from(&b, KERBIN, [700_000.0, 0.0, 0.0], [0.0, v, 0.0], 5_000.0);
        assert!(o.elements.eccentricity > 1.0 && o.elements.semi_major_axis < 0.0);
        let mut t = Trajectory::new(&b, o, 5_000.0);
        let first = t.patches[0];
        assert_eq!(first.end_kind, PatchEnd::Escape { to: SUN });
        let d = norm(state_at(&b, &o, first.end).unwrap().0);
        assert!((d - kerbin.soi_radius).abs() < 1e-3 * kerbin.soi_radius * 1e-6 + 1.0, "{d}");
        let sun = t.patches[1].orbit;
        assert_eq!(sun.body, SUN);
        assert!(orbit::closed(&sun.elements), "{sun:?}");
        // About the size of Kerbin's own orbit.
        assert!((sun.elements.semi_major_axis / 13_599_840_256.0 - 1.0).abs() < 0.3);
        let (r0, v0) = absolute(&b, &o, first.end);
        let (r1, v1) = absolute(&b, &sun, first.end);
        assert!(norm(sub(r0, r1)) < 1e-2 && norm(sub(v0, v1)) < 1e-6);
        // It does not fall straight back into the sphere it left.
        let crossed = t.advance(&b, first.end + 86_400.0);
        assert_eq!(crossed.len(), 1);
        assert_eq!(t.patches[0].orbit, sun);
        // Energy about the sun is conserved along the patch.
        let e = |ut: f64| {
            let (r, v) = state_at(&b, &sun, ut).unwrap();
            0.5 * (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]) - body(&b, SUN).unwrap().mu / norm(r)
        };
        assert!(((e(first.end) - e(first.end + 3.0e6)) / e(first.end)).abs() < 1e-12);
    }

    #[test]
    fn an_encounter_is_not_stepped_over_however_far_the_clock_jumps() {
        let b = bodies();
        // An ellipse that crosses the Mun's orbit and misses it for several
        // turns before it meets it.
        let o = to_the_mun(&b, 70.0);
        let t0 = o.elements.epoch;
        let mut t = Trajectory::new(&b, o, t0);
        assert_eq!(t.patches[0].end_kind, PatchEnd::Horizon, "nothing on the first orbit");
        let crossed = t.advance(&b, t0 + 5.0e7);
        let first = crossed.first().expect("it meets the Mun in the end");
        let Advanced::Crossed { ut, kind, .. } = *first else { panic!("{first:?}") };
        assert_eq!(kind, PatchEnd::Encounter { to: MUN });
        let soi = body(&b, MUN).unwrap().soi_radius;
        let mun_at = body_state(&b, body(&b, MUN).unwrap(), ut).0;
        let d = norm(sub(state_at(&b, &o, ut).unwrap().0, mun_at));
        assert!((d - soi).abs() < 1.0, "{d}");
        // Before that time it was never inside the sphere: sampled finely.
        let mut ut2 = t0;
        while ut2 < ut - 30.0 {
            let m = body_state(&b, body(&b, MUN).unwrap(), ut2).0;
            assert!(norm(sub(state_at(&b, &o, ut2).unwrap().0, m)) > soi, "inside at {ut2}, before the reported {ut}");
            ut2 += 30.0;
        }
    }

    #[test]
    fn periapsis_and_apoapsis_events_are_where_the_orbit_is_nearest_and_farthest() {
        let b = bodies();
        let o = orbit_from(&b, KERBIN, [700_000.0, 0.0, 0.0], [0.0, 2500.0, 300.0], 1000.0);
        let t = Trajectory::new(&b, o, 1000.0);
        let ev = events(&b, &t.patches[0], 1500.0, 70_000.0);
        let at = |k: EventKind| ev.iter().find(|e| e.kind == k).map(|e| e.ut).unwrap();
        let (pe, ap) = (at(EventKind::Periapsis), at(EventKind::Apoapsis));
        assert!(pe > 1500.0 && ap > 1500.0 && ap < pe, "it left periapsis at 1000: {ev:?}");
        let r = |ut: f64| norm(state_at(&b, &o, ut).unwrap().0);
        assert!((r(pe) - orbit::periapsis(&o.elements)).abs() < 1e-3);
        assert!((r(ap) - orbit::apoapsis(&o.elements)).abs() < 1e-3);
        assert!(!ev.iter().any(|e| e.kind == EventKind::AtmosphereEntry));
    }

    /// The Mun's ground, and the bodies as they are with made ground.
    fn made() -> (Ephemeris, nova_terrain::Terrain) {
        let mut list = kerbol_bodies();
        let terrain = crate::made_ground::planets(&mut list).remove(&MUN).expect("the Mun's ground is made");
        let terrain = std::sync::Arc::try_unwrap(terrain).unwrap_or_else(|t| nova_terrain::Terrain::new(t.planet().clone(), Vec::new()));
        (Ephemeris::new(list), terrain)
    }

    /// A patch known further than it was is looked at for ground again: a
    /// vessel that passed clear of it the first time round may not the
    /// next.
    #[test]
    fn a_patch_made_longer_is_searched_for_ground_again() {
        let b = bodies();
        // Out to the Mun's distance and back: its end is a horizon.
        let (pe, ap) = (700_000.0, 11.0e6);
        let elements = OrbitalElements { semi_major_axis: 0.5 * (pe + ap), eccentricity: (ap - pe) / (ap + pe), inclination: 1.0, lan: 0.0, arg_periapsis: 1.0, mean_anomaly_at_epoch: 0.0, epoch: 0.0 };
        let mut t = Trajectory::new(&b, Orbit { body: KERBIN, elements }, 0.0);
        assert_eq!(t.patches[0].end_kind, PatchEnd::Horizon);
        let ground = nova_terrain::Terrain::new(nova_terrain::recipe::by_name("Kerbin").unwrap(), Vec::new());
        t.seek_ground(&b, 0.0, &mut usize::MAX.clone(), |id| (id == KERBIN).then_some(&ground));
        let (end, sought) = (t.patches[0].end, t.patches[0].ground_sought);
        assert!(sought);
        t.extend(&b, end);
        assert!(t.patches[0].end > end, "known further");
        assert!(!t.patches[0].ground_sought, "and what is new of it is still to be searched");
    }

    /// The looks from afar can miss a ridge before the end they foretell;
    /// what a vessel flies through is found as it flies, tick by tick.
    #[test]
    fn a_ridge_missed_from_afar_is_met_in_flight() {
        let (b, ground) = made();
        let mun = body(&b, MUN).unwrap().clone();
        let mut met = 0;
        for i in 0..20 {
            // Coming down at a slant: it meets the ground, and would reach
            // the lowest there is later.
            let a = i as f64 * 2.4;
            let r = mun.radius + 15_000.0;
            let o = orbit_from(&b, MUN, [r * a.cos(), r * a.sin(), 0.0], [-300.0 * a.sin() - 150.0 * a.cos(), 300.0 * a.cos() - 150.0 * a.sin(), 0.0], 0.0);
            let mut t = Trajectory::new(&b, o, 0.0);
            let floor = t.patches[0];
            assert_eq!(floor.end_kind, PatchEnd::Impact);
            let truth = crate::made_ground::meets_ground(&ground, &mun, &o.elements, 0.0, floor.end, 100_000).expect("it meets the ground");
            if truth > floor.end - 1.0 {
                continue;
            }
            met += 1;
            // Searched, and nothing found.
            t.patches[0].ground_sought = true;
            let mut ut = 0.0;
            let at = loop {
                t.meet_ground(&b, ut, ut + 0.02, 64, |id| (id == MUN).then_some(&ground));
                ut += 0.02;
                if let Some(Advanced::Impact { ut: at }) = t.advance(&b, ut).first() {
                    break *at;
                }
            };
            assert!((at - truth).abs() < 0.05, "met at {at}, the ground is at {truth}, the lowest there is at {}", floor.end);
        }
        assert!(met > 5, "{met}");
    }
}
