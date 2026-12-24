//! A vessel's contacts with the ground, solved (#228, #229).
//!
//! Every point of the vessel that is on the ground is one constraint: it
//! does not move into the ground, the ground only pushes, and friction (Coulomb's)
//! resists its sliding by at most `FRICTION` times the push. All of a
//! vessel's points are solved together, as the least of one convex function
//! of its six velocities: the kinetic energy of the change, a very stiff
//! spring for each point's motion into the ground, and for its sliding a
//! resistance that is a very stiff damper up to the friction limit. So
//! the answer does not depend on the order the points are in, points that
//! share a load share it evenly, and whatever the number of iterations the
//! step can only take energy out of the motion relative to the ground.
//!
//! Friction's limits come from the pushes, which come from the solution:
//! they are held while the velocities are solved for and then taken from
//! the result, until they agree (the pushes themselves are never made to
//! open the contact so that it can slide, as a relaxed cone does).
//!
//! It is Rapier's substeps this is solved in (`SolvePass`): the biased pass's
//! velocity takes the vessel over the substep to where it just touches, and
//! the unbiased one's, solved afresh for the points it then touches at, is
//! what it keeps. So a point the vessel only comes near never changes its
//! velocity, but for an impact, which takes time (`IMPACT_S`): the points
//! that would strike while the first is still being stopped are stopped with
//! it, the later the less (`VesselGround::solve`). A landing leg's foot does
//! not strike: its strut is one more unknown of the problem (`leg`). Nothing is carried from step to step (but the last push, for a
//! vessel that touches another one: `VesselGround::push`).

use crate::ground::{GroundMesh, Hull, Point, Search};
use crate::leg::{Leg, Slide};
use crate::loads::{footprint, Contact};
use crate::{Q, V3};
use rapier3d_f64::math::Matrix;
use rapier3d_f64::pipeline::{SolvePass, SubstepBody};
use rapier3d_f64::prelude::Pose;
use std::collections::{BTreeMap, BTreeSet};

/// Friction of a vessel on the ground (as between vessels, `world`).
pub(crate) const FRICTION: f64 = 0.8;
/// How stiff the springs and dampers are, as multiples of the vessel's
/// mass: a point at rest sinks at this fraction of the speed it would have
/// fallen by in the substep (and is put back), and creeps down a slope at
/// that of the speed it would have slid by.
const STIFF_NORMAL: f64 = 1e6;
const STIFF_SLIP: f64 = 1e5;
/// A gap less than this is none, m (f64's resolution a planet's radius from
/// its centre is 1e-10 m).
const NO_GAP_M: f64 = 1e-9;
/// After a substep's motion, a point this near the ground is on it, m.
const ON_M: f64 = 1e-6;
/// A point in the ground is brought out by this share of its depth in a
/// substep, no faster than this, m/s.
const PUSH_OUT: f64 = 0.2;
const PUSH_OUT_M_S: f64 = 0.03;
/// How far beyond what the motion says the ground is looked for, m.
const MARGIN_M: f64 = 0.02;
/// How long the ground takes to stop what strikes it, s. A structure is
/// stopped, not when its foot is, but when the rest of it has come down on
/// that: a quarter of a period of its lengthwise vibration. Launchers ask
/// that of a spacecraft standing on its base to be at 31 Hz or more (27 Hz
/// from 4.5 t; Ariane 5 User's Manual, issue 5 revision 2, October 2016,
/// §4.2.3.4): 1/(4·31 Hz). It is no give of the ground or the vessel: it
/// only says which points strike together, those a few millimetres apart in
/// a landing at a few m/s, and nothing at rest. Half of it and twice give
/// nearly the same landings (a craft 4 m tall on a base 0.9 m wide, at 3
/// m/s: the same up to 0.6° off level; at 2.2°, where it matters least and
/// the craft goes on rocking, 0.51, 0.45 and 0.43 m/s sideways, against
/// 0.58 with edges that strike one by one).
const IMPACT_S: f64 = 0.008;
/// The parts an impact is worked out in.
const STAGES: usize = 8;
/// The share of critical damping a craft that rocks or rolls on its foot has
/// from the ground and the foot giving under it, and not giving all of it
/// back: footings rocking on soil dissipate as much as 20 % does (Gajan and
/// Kutter, *Capacity, Settlement, and Energy Dissipation of Shallow Footings
/// Subjected to Rocking*, J. Geotech. Geoenviron. Eng. 134(8), 2008).
pub const ROCKING_DAMPING: f64 = 0.2;
/// The bounds on the iterations: velocities at given friction limits, and
/// friction limits.
const NEWTON: usize = 40;
const LIMITS: usize = 12;
/// And on how often a substep's motion is solved for the turn it makes.
const BENDS: usize = 5;

type V6 = [f64; 6];

/// The ground in one step.
pub(crate) struct Ground<'a> {
    /// The planet's rotation at the step's start and its angular velocity.
    pub rotation: Q,
    pub spin: V3,
    pub meshes: Vec<&'a GroundMesh>,
    /// `ROCKING_DAMPING`, or a test's.
    pub rocking: f64,
}

/// What happened at one point in a step.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Touched {
    pub part: usize,
    /// On the hull, body axes.
    pub body: V3,
    /// Out of the ground: body-fixed axes, world ones once the step is
    /// finished.
    pub normal: V3,
    /// Now, or when it last pushed if it is no longer over the ground.
    pub gap: f64,
    /// It is within reach of the ground after the step.
    pub near: bool,
    /// The normal impulse it kept over the step, N·s.
    pub impulse: f64,
    /// It was on the ground when it pushed (an impact also stops points
    /// about to strike: `IMPACT_S`).
    pub pressed: bool,
    /// It was on the ground and closing on it in an impact, whether or not
    /// any of what stopped the vessel came out at it.
    pub struck: bool,
    /// It is on the strut of a leg that slides.
    pub leg: Option<usize>,
    key: [u32; 5],
}

/// One vessel's contacts with the ground through a step.
#[derive(Default)]
pub(crate) struct VesselGround {
    search: Search,
    /// The centre of mass, body axes.
    com: V3,
    radius: f64,
    /// What the known forces do to its motion, m/s² and rad/s².
    rate: (V3, V3),
    /// Where the body was at the substep's start, about the search's origin
    /// in the ground's axes.
    start: Pose,
    /// The change of velocity the ground made in the last substep, applied
    /// again at the start of the next so that Rapier, solving the vessel's
    /// contacts with other vessels, has it standing on its ground. Set
    /// before a step to the last step's for a vessel touching another.
    pub push: (V3, V3),
    /// What of the velocity now is the ground's in this substep.
    applied: (V3, V3),
    limits: Vec<([u32; 5], f64)>,
    /// Each touching part's patch on the ground, found once a step: its
    /// middle, body axes, and half its width, m.
    patches: BTreeMap<usize, (V3, f64)>,
    points: Vec<Point>,
    pub touched: Vec<Touched>,
    /// The vessel's legs, for the step.
    pub legs: Vec<Leg>,
    /// Where in `touched` a point is.
    index: BTreeMap<[u32; 5], usize>,
    /// The most iterations a solve of the step took, and how many ended
    /// unconverged.
    pub iterations: usize,
    pub unconverged: usize,
}

impl VesselGround {
    /// Before a step: what of the ground the vessel may touch in it, from
    /// its pose and motion and the change of motion its known forces make.
    pub fn new(hulls: &[Hull], ground: &Ground, pose: &Pose, com: V3, velocity: (V3, V3), change: (V3, V3), dt: f64, legs: Vec<Leg>) -> VesselGround {
        let turn = ground.rotation.inverse();
        let at = pose * com;
        if hulls.is_empty() || ground.meshes.is_empty() || !(at.is_finite() && velocity.0.is_finite() && velocity.1.is_finite()) {
            return VesselGround { legs, ..Default::default() };
        }
        let origin = turn * at;
        let rotation = turn * pose.rotation;
        let radius = hulls.iter().map(|h| (h.centre - com).length() + h.radius).fold(0.0, f64::max);
        let speed = (velocity.0 - ground.spin.cross(at)).length() + change.0.length() + ((velocity.1 - ground.spin).length() + change.1.length()) * radius;
        let reach = MARGIN_M + speed * (dt * 1.5 + IMPACT_S);
        // A strut comes out by itself too.
        let reach = legs.iter().filter(|l| l.slides()).map(|l| reach + 1.5 * dt * l.free(dt).abs()).fold(reach, f64::max);
        // Where a place on it goes in the step and a substep more, moving as
        // it does now.
        let (u, w) = (turn * (velocity.0 + change.0 - ground.spin.cross(at)), turn * (velocity.1 - ground.spin));
        let way = |x: V3| (u + w.cross(x)) * (dt * 1.125);
        let search = Search::new(hulls, &ground.meshes, origin, &Pose::from_parts(-(rotation * com), rotation), &|h| slid(hulls, &legs, h), reach, &way);
        VesselGround { search, com, radius, rate: (change.0 / dt, change.1 / dt), legs, ..Default::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.search.is_empty()
    }

    /// How much of the ground was examined for the step: triangles, and
    /// pairs of features.
    pub fn looked(&self) -> usize {
        self.search.looked
    }

    pub fn solve(&mut self, body: &mut SubstepBody, hulls: &[Hull], ground: &Ground) {
        if self.search.is_empty() {
            return;
        }
        let mut legs = std::mem::take(&mut self.legs);
        if body.pass == SolvePass::Biased {
            legs.iter_mut().for_each(Leg::begin);
        }
        self.solve_with(body, hulls, ground, &mut legs);
        if !matches!(body.pass, SolvePass::Biased | SolvePass::WarmStart) {
            legs.iter_mut().for_each(|l| l.end(body.dt));
        }
        self.legs = legs;
    }

    fn solve_with(&mut self, body: &mut SubstepBody, hulls: &[Hull], ground: &Ground, legs: &mut [Leg]) {
        if body.pass == SolvePass::WarmStart {
            self.applied = self.push;
            if self.push != (V3::ZERO, V3::ZERO) {
                body.linvel += self.push.0;
                body.angvel += self.push.1;
            }
            return;
        }
        let h = body.dt;
        let biased = body.pass == SolvePass::Biased;
        // Everything in the ground's axes now, relative to the search's
        // origin.
        let turn = Q::from_scaled_axis(ground.spin * body.time) * ground.rotation;
        let back = turn.inverse();
        let com = back * body.center_of_mass - self.search.origin;
        let rotation = back * body.rotation;
        let at = Pose::from_parts(com - rotation * self.com, rotation);
        let free = (body.linvel - self.applied.0, body.angvel - self.applied.1);
        let (u, w) = (back * free.0, back * free.1);
        let spin = back * ground.spin;
        // How the ground moves at a place: over the substep (by the chord of
        // its turn, which is what a velocity does to a body in it), or now.
        let origin = self.search.origin;
        let angle = spin.length() * h;
        let (axis, half) = (spin.normalize_or_zero(), (angle / 2.0).sin());
        let ground_at = |x: V3| {
            let y = origin + x;
            if biased {
                let across = axis.cross(y);
                (across * angle.sin() + axis.cross(across) * (2.0 * half * half)) / h
            } else {
                spin.cross(y)
            }
        };
        let speed = (u - ground_at(com)).length() + (w - spin).length() * self.radius;
        // The struts, as they would move with nothing on their feet.
        let free_speed: Vec<f64> = legs.iter().map(|l| if l.slides() { l.free(h) } else { 0.0 }).collect();
        let fastest = free_speed.iter().fold(0.0f64, |a, v| a.max(v.abs()));
        let reach = if biased { 0.005 + 2.0 * h * (speed + fastest) } else { ON_M };
        let axes: Vec<V3> = legs.iter().map(|l| rotation * l.axis).collect();
        let slides_with = |hull: usize| hulls[hull].leg.filter(|&l| legs[l].slides());
        let motion = |hull: usize, x: V3| {
            if !biased {
                return V3::ZERO;
            }
            let strut = slides_with(hull).map_or(V3::ZERO, |l| axes[l] * free_speed[l]);
            (u + w.cross(x - com) + strut - ground_at(x)) * h
        };
        self.points.clear();
        // Where nothing pushes, nothing changes: a vessel whose motion takes
        // it to no ground in the substep goes on by it, and what else is in
        // reach need not be found. Not with friction left from the last
        // substep to start from, nor for struts, which are solved for as
        // soon as their feet are near. What a point's way bends by as the
        // vessel turns (below), and what it is pushed out of the ground by,
        // is let count as ground met.
        let untouched = biased && self.limits.iter().all(|l| l.1 == 0.0) && !legs.iter().any(Leg::slides);
        let touching = untouched.then(|| 2.0 * self.radius * (w.length() * h).powi(2) + 1e-4);
        self.search.points(hulls, &ground.meshes, &at, &|h| slid(hulls, legs, h), reach, &motion, touching, &mut self.points);
        let leg_of = |p: &Point| slides_with(p.key[0] as usize);

        let im = body.inv_mass.x;
        let half_mass = im.max(0.0).sqrt();
        let i = body.inv_inertia;
        let world = Matrix::from_cols(V3::new(i.m11, i.m12, i.m13), V3::new(i.m12, i.m22, i.m23), V3::new(i.m13, i.m23, i.m33));
        let m = Matrix::from_quat(back);
        let half_inertia = cholesky3(m * world * m.transpose());
        let half_t = half_inertia.transpose();
        // A point's constraint: `bound` is the least it may leave the ground
        // by, m/s, `limit` what its friction's limit is taken to be at first.
        let row = |p: &Point, (u, w): (V3, V3), bound: f64, limit: f64| {
            let x = at * p.body;
            let r = x - com;
            let rel = u + w.cross(r) - ground_at(x);
            let along = |d: V3| -> V6 {
                let a = d * half_mass;
                let b = half_t * r.cross(d);
                [a.x, a.y, a.z, b.x, b.y, b.z]
            };
            let t1 = p.normal.any_orthonormal_vector();
            let t2 = p.normal.cross(t1);
            let slide = leg_of(p).map(|l| (l, [p.normal, t1, t2].map(|d| d.dot(axes[l]))));
            Row { slide, n: along(p.normal), t: [along(t1), along(t2)], bound, short: bound - rel.dot(p.normal), slip: [rel.dot(t1), rel.dot(t2)], limit, stiff: STIFF_SLIP / im.max(1e-300), centre: [0.0; 2], width: 0.0, rocks: None, push: 0.0, off: 0.0, drag: [0.0; 2] }
        };
        let limits = std::mem::take(&mut self.limits);
        let limit = |p: &Point| limits.binary_search_by(|l| l.0.cmp(&p.key)).map_or(0.0, |i| limits[i].1);
        let effort = &mut (self.iterations, self.unconverged);
        let mut solved = |rows: &mut [Row], slides: &mut [Slide]| {
            let mut z = [0.0; 6];
            let (n, ok) = solve(rows, slides, 1.0 / im, &mut z);
            effort.0 = effort.0.max(n);
            effort.1 += usize::from(!ok);
            (V3::new(z[0], z[1], z[2]) * half_mass, half_inertia * V3::new(z[3], z[4], z[5]))
        };

        let mut change = (V3::ZERO, V3::ZERO);
        // What each point pushed, N·s, and whether it is on the ground.
        let mut pushes: Vec<(f64, bool)> = Vec::new();
        // Those of them that struck: on the ground, and closing on it.
        let mut hits = BTreeSet::new();
        self.limits.clear();
        if biased {
            self.start = at;
        }
        // What the ground does at each point on a strut, along its normal and
        // across it.
        let mut on_legs: Vec<(usize, Point, V3)> = Vec::new();
        // The moment against rocking and rolling on what it touches: from the
        // points on the ground, about their middle. A leg's foot turns at its
        // ankle and bears none.
        let patches = &mut self.patches;
        let mut rocking = |points: &[Point]| -> Option<Rocking> {
            let solid: Vec<Point>;
            let points = if legs.is_empty() {
                points
            } else {
                solid = points.iter().filter(|p| leg_of(p).is_none()).copied().collect();
                &solid
            };
            let n = points.iter().map(|p| p.normal).sum::<V3>().normalize_or_zero();
            if biased || ground.rocking <= 0.0 || im <= 0.0 || n == V3::ZERO {
                return None;
            }
            for p in points {
                if !patches.contains_key(&p.part) {
                    let patch = {
                        let on: Vec<Contact> = points.iter().filter(|q| q.part == p.part).map(|q| Contact { point: at * q.body, normal: q.normal }).collect();
                        let verts: Vec<V3> = hulls.iter().filter(|h| h.part == p.part && h.on).flat_map(|h| h.points.iter().map(|&x| at * x)).collect();
                        let (middle, half) = footprint(&on, &verts).unwrap_or((at * p.body, 0.0));
                        (at.inverse() * middle, half)
                    };
                    patches.insert(p.part, patch);
                }
            }
            let arm = points.iter().map(|p| at * p.body).sum::<V3>() / points.len() as f64 - com;
            let inertia = arm.length_squared() / im + 3.0 / (i.m11 + i.m22 + i.m33).max(1e-300);
            let along = |d: V3| -> V6 {
                let b = half_t * d;
                [0.0, 0.0, 0.0, b.x, b.y, b.z]
            };
            let t1 = n.any_orthonormal_vector();
            let t2 = n.cross(t1);
            Some(Rocking { t: [along(t1), along(t2)], axes: [t1, t2], n, per_root: 2.0 * ground.rocking * (arm.length() * inertia * h).sqrt() })
        };

        // The first of the points on the ground to strike it, by how it
        // moved before this substep: a point at rest there has not.
        let before = (u - back * self.rate.0 * h, w - back * self.rate.1 * h);
        let closing = |p: &Point| {
            let x = at * p.body;
            -(before.0 + before.1.cross(x - com) - ground_at(x)).dot(p.normal)
        };
        let struck = !biased && im > 0.0 && self.points.iter().any(|p| leg_of(p).is_none() && closing(p) * IMPACT_S > ON_M);
        let mut slides: Vec<Slide> = legs.iter().map(|l| l.slide(h, STIFF_NORMAL / im.max(1e-300))).collect();
        let friction = |rows: &[Row], points: &[Point], out: &mut Vec<(usize, Point, V3)>| {
            for (r, p) in rows.iter().zip(points) {
                if let Some((l, _)) = r.slide {
                    let t1 = p.normal.any_orthonormal_vector();
                    let t2 = p.normal.cross(t1);
                    out.push((l, *p, p.normal * r.push + t1 * r.drag[0] + t2 * r.drag[1]));
                }
            }
        };
        if struck {
            // The legs bear what they bear at the speed it comes in at; what
            // strikes is stopped from what they leave of it.
            let mut feet: Vec<Point> = Vec::new();
            if !legs.is_empty() {
                feet = self.points.iter().filter(|p| leg_of(p).is_some()).copied().collect();
                self.points.retain(|p| leg_of(p).is_none());
            }
            let mut feet_pushes = Vec::new();
            if !feet.is_empty() {
                let mut rows: Vec<Row> = feet.iter().map(|p| row(p, (u, w), 0.0, limit(p))).collect();
                change = solved(&mut rows, &mut slides);
                feet_pushes = rows.iter().map(|r| (r.push, true)).collect();
                friction(&rows, &feet, &mut on_legs);
            }

            // From where the substep began, when each point gets to the
            // ground: those on it now, and those that will be soon.
            let ahead = h + IMPACT_S;
            let on: Vec<Point> = std::mem::take(&mut self.points);
            let mut soon = Vec::new();
            let towards = |x: V3| (before.0 + before.1.cross(x - self.start * self.com) - ground_at(x)) * ahead;
            self.search.points(hulls, &ground.meshes, &self.start, &|h| slid(hulls, legs, h), speed * ahead, &|_, x| towards(x), None, &mut soon);
            soon.retain(|p| leg_of(p).is_none());
            soon.sort_unstable_by_key(|p| p.key);
            let when = |p: &Point| {
                let c = closing(p);
                if c * IMPACT_S <= ON_M {
                    return None;
                }
                let was = soon.binary_search_by(|q| q.key.cmp(&p.key)).map_or(0.0, |i| soon[i].gap);
                Some((was - ON_M).max(0.0) / c)
            };
            let first = on.iter().filter_map(when).fold(f64::INFINITY, f64::min);
            let late = |p: &Point| when(p).map(|t| (t - first).max(0.0) / IMPACT_S);
            // (A point on the ground that was not closing was on it.)
            let mut points: Vec<(Point, f64, bool)> = on.iter().map(|p| (*p, late(p).unwrap_or(0.0).min(0.999), true)).collect();
            let here: BTreeSet<_> = on.iter().map(|p| p.key).collect();
            points.extend(soon.iter().filter(|p| !here.contains(&p.key)).filter_map(|p| late(p).filter(|&l| l < 1.0).map(|l| (*p, l, false))));
            pushes = vec![(0.0, false); points.len()];
            let rock = rocking(&on);
            // The impact's force is steady, and would by itself have stopped
            // the points it is at by its end: in each stage they lose their
            // share of what is left. A point that arrives within a stage may
            // go on through it as fast as it was, by as much of the stage as
            // it was not there for.
            for stage in 0..STAGES {
                let share = 1.0 / (STAGES - stage) as f64;
                let now = (u + change.0, w + change.1);
                let (mut rows, mut of) = (Vec::with_capacity(points.len()), Vec::with_capacity(points.len()));
                for (i, (p, late, _)) in points.iter().enumerate() {
                    let away = late * STAGES as f64 - stage as f64;
                    if away < 1.0 {
                        let x = at * p.body;
                        let falls = (now.0 + now.1.cross(x - com) - ground_at(x)).dot(p.normal).min(0.0);
                        rows.push(row(p, now, falls * away.clamp(0.0, 1.0), 0.0));
                        of.push(i);
                    }
                }
                if let Some(k) = &rock {
                    for (r, &i) in rows.iter_mut().zip(&of) {
                        k.stand(r, &at, &points[i].0, patches);
                    }
                    rows.push(k.row(now.1 - spin));
                }
                let z = solved(&mut rows, &mut []);
                change = (change.0 + z.0 * share, change.1 + z.1 * share);
                for (r, i) in rows.iter().zip(of) {
                    pushes[i].0 += r.push * share;
                }
            }
            for ((_, _, on), push) in points.iter().zip(&mut pushes) {
                push.1 = *on;
            }
            hits = on.iter().filter(|p| when(p).is_some()).map(|p| p.key).collect();
            self.points = points.into_iter().map(|p| p.0).chain(feet).collect();
            pushes.extend(feet_pushes);
        } else if im > 0.0 && !self.points.is_empty() {
            let mut rows: Vec<Row> = self.points.iter().map(|p| row(p, (u, w), 0.0, limit(p))).collect();
            if let Some(k) = rocking(&self.points) {
                for (r, p) in rows.iter_mut().zip(&self.points) {
                    k.stand(r, &at, p, &self.patches);
                }
                rows.push(k.row(w - spin));
            }
            // A turning body's points do not go as straight as their
            // velocities say. How far off depends on the turn, which the
            // ground changes: a foot that trips goes from none to a fast one
            // within the substep, and taken as it was before, the foot would
            // end off the ground and be thought not to touch it.
            let mut off = vec![0.0; self.points.len()];
            for again in 0..BENDS {
                let turned = turn_over(w + change.1, h);
                let mut far = 0.0f64;
                if biased {
                    for ((p, r), off) in self.points.iter().zip(&mut rows).zip(&mut off) {
                        let x = at * p.body - com;
                        let mut bent = p.normal.dot(turned * x - x - (w + change.1).cross(x) * h);
                        if let Some((l, _)) = r.slide {
                            let strut = axes[l] * (slides[l].speed * h);
                            bent += p.normal.dot(turned * strut - strut);
                        }
                        let gap = p.gap + bent;
                        let bound = if gap > NO_GAP_M {
                            -gap / h
                        } else if p.gap < -NO_GAP_M {
                            (-p.gap * PUSH_OUT / h).min(PUSH_OUT_M_S)
                        } else {
                            0.0
                        };
                        r.short += bound - r.bound;
                        r.bound = bound;
                        far = far.max((bent - *off).abs());
                        *off = bent;
                    }
                }
                if again > 0 && far <= 0.01 * ON_M {
                    break;
                }
                change = solved(&mut rows, &mut slides);
                if !biased {
                    break;
                }
            }
            rows.truncate(self.points.len());
            friction(&rows, &self.points, &mut on_legs);
            pushes = rows.iter().map(|r| (r.push, true)).collect();
            self.limits.extend(self.points.iter().zip(&rows).map(|(p, r)| (p.key, r.limit)));
            self.limits.sort_unstable_by_key(|l| l.0);
        }
        (self.iterations, self.unconverged) = *effort;
        if biased {
            let mut on = vec![false; legs.len()];
            self.points.iter().filter_map(leg_of).for_each(|l| on[l] = true);
            for (l, leg) in legs.iter_mut().enumerate() {
                if leg.held {
                    leg.up = leg.up.max((leg.short + leg.rate * h).max(0.0));
                } else if leg.out {
                    leg.moved(if on[l] && im > 0.0 { slides[l].speed } else { free_speed[l] }, h);
                }
            }
        } else {
            let to_body = rotation.inverse();
            for (l, p, impulse) in &on_legs {
                let (leg, j) = (&mut legs[*l], to_body * *impulse);
                leg.moment += (p.body - leg.foot - leg.axis * leg.up).cross(j);
                leg.impulse += j;
                leg.down = true;
            }
        }
        let push = (turn * change.0, turn * change.1);
        if !(push.0.is_finite() && push.1.is_finite()) {
            // Nothing sensible can be done to a body of no sensible motion.
            body.linvel = free.0;
            body.angvel = free.1;
            self.applied = (V3::ZERO, V3::ZERO);
            self.push = self.applied;
            return;
        }
        body.linvel = free.0 + push.0;
        body.angvel = free.1 + push.1;
        self.applied = push;
        if !biased {
            self.push = push;
            self.applied = (V3::ZERO, V3::ZERO);
            // (Of what strikes together, all the push may come out at points
            // that were only about to: what was on the ground struck it all
            // the same.)
            for (p, &(push, on)) in self.points.iter().zip(&pushes).filter(|(p, of)| of.0 > 0.0 || hits.contains(&p.key)) {
                let (on, struck) = (on && push > 0.0, hits.contains(&p.key));
                match self.index.get(&p.key).map(|&i| &mut self.touched[i]) {
                    Some(t) => (t.impulse, t.pressed, t.struck) = (t.impulse + push, t.pressed || on, t.struck || struck),
                    None => {
                        self.index.insert(p.key, self.touched.len());
                        self.touched.push(Touched { part: p.part, body: p.body, normal: p.normal, gap: p.gap, near: true, impulse: push, pressed: on, struck, leg: hulls[p.key[0] as usize].leg.filter(|&l| legs[l].slides()), key: p.key });
                    }
                }
            }
        }
    }

    /// After a step, with the vessel at `pose` and the planet turned to
    /// `rotation`: every point that pushed in the step, and every one
    /// within `near` of the ground now, with its gap now.
    pub fn finish(&mut self, hulls: &[Hull], ground: &Ground, rotation: Q, pose: &Pose, near: f64) {
        if self.search.is_empty() {
            return;
        }
        let back = rotation.inverse();
        let turned = back * pose.rotation;
        let at = Pose::from_parts(back * (pose * self.com) - self.search.origin - turned * self.com, turned);
        self.points.clear();
        let legs = &self.legs;
        self.search.points(hulls, &ground.meshes, &at, &|h| slid(hulls, legs, h), near, &|_, _| V3::ZERO, None, &mut self.points);
        for t in &mut self.touched {
            t.near = false;
        }
        for p in &self.points {
            match self.index.get(&p.key).map(|&i| &mut self.touched[i]) {
                Some(t) => (t.body, t.normal, t.gap, t.near) = (p.body, p.normal, p.gap, true),
                None => self.touched.push(Touched { part: p.part, body: p.body, normal: p.normal, gap: p.gap, near: true, impulse: 0.0, pressed: false, struck: false, leg: hulls[p.key[0] as usize].leg.filter(|&l| legs[l].slides()), key: p.key }),
            }
        }
        for t in &mut self.touched {
            t.normal = rotation * t.normal;
        }
        self.touched.sort_by_key(|t| t.key);
    }
}

/// How far a hull is from where it is drawn: a strut in its leg.
fn slid(hulls: &[Hull], legs: &[Leg], hull: usize) -> V3 {
    hulls[hull].leg.map_or(V3::ZERO, |l| legs[l].shift())
}

/// The moment against a vessel's rocking and rolling on the ground. A rocking
/// body has a pendulum's frequency, √(N·R/I) for the load N it is on, R from
/// its middle to its centre of mass and its inertia I about there; at a share
/// ζ of critical damping the moment is 2·ζ·√(N·R·I) for each rad/s. It is as
/// friction is: against the motion, nothing without it, and no more than the
/// load can give. That is to be borne by the patch the foot stands on, which
/// only pushes: the moment moves the push from where the rigid foot has it,
/// to no farther from the patch's middle than half its width. So on its edge
/// a foot is held back as it comes down, by the ground under the rest of it,
/// and hardly as it goes up, there being nothing outside the edge to push.
struct Rocking {
    t: [V6; 2],
    axes: [V3; 2],
    n: V3,
    /// 2·ζ·√(R·I·h): times the root of the push over a substep h, N·s, it is
    /// N·m·s of impulse for each rad/s.
    per_root: f64,
}

impl Rocking {
    /// What moment the push of a point's row can be made to give.
    fn stand(&self, r: &mut Row, at: &Pose, p: &Point, patches: &BTreeMap<usize, (V3, f64)>) {
        let Some(&(middle, half)) = patches.get(&p.part) else { return };
        let moved = at * middle - at * p.body;
        let across = moved - self.n * moved.dot(self.n);
        r.centre = self.axes.map(|a| -across.cross(self.n).dot(a));
        // (A point of the hull outside the patch's round middle: the push
        // is there all the same.)
        r.width = half.max(across.length());
    }

    /// With the vessel turning at `rate` against the ground.
    fn row(&self, rate: V3) -> Row {
        Row { slide: None, drag: [0.0; 2], n: [0.0; 6], t: self.t, bound: 0.0, short: f64::NEG_INFINITY, slip: self.axes.map(|a| rate.dot(a)), limit: 0.0, stiff: 0.0, centre: [0.0; 2], width: 0.0, rocks: Some(self.per_root), push: 0.0, off: 0.0 }
    }
}

/// One point's constraint. Velocities are `z` in coordinates in which the
/// vessel's kinetic energy is ½|z|²; a point's velocity along a direction is
/// what it is without the ground plus that direction's row times `z`.
#[derive(Clone, Copy, Debug)]
struct Row {
    /// On a leg's strut: which, and what the strut's speed adds to the
    /// point's along the normal and the two directions across it.
    slide: Option<(usize, [f64; 3])>,
    n: V6,
    t: [V6; 2],
    /// The least it may leave the ground by, m/s.
    bound: f64,
    /// How much too slowly it leaves the ground, without the ground, m/s.
    short: f64,
    /// How it slides, without the ground, m/s.
    slip: [f64; 2],
    /// The most friction may do, N·s.
    limit: f64,
    /// What friction does short of that, N·s for each m/s.
    stiff: f64,
    /// Of a point, what moment its push can be made to give against rocking,
    /// N·m for each N: up to `width` from `centre` (in `Rocking::axes`). Of
    /// the vessel's rocking, `centre` is that of all its pushes, N·m·s, about
    /// which its limit is; of the friction of a point the limit is about 0.
    centre: [f64; 2],
    width: f64,
    /// Not a point's but the vessel's rocking: `Rocking::per_root`. Its slip
    /// is a rate, rad/s, its limit a moment's impulse, N·m·s, and it has no
    /// push.
    rocks: Option<f64>,
    /// What the ground pushes, N·s.
    push: f64,
    /// How far the limit was from what the push allows, N·s.
    off: f64,
    /// What friction does to the vessel along `t`, N·s.
    drag: [f64; 2],
}

impl Row {
    /// What its limit is about.
    fn about(&self) -> [f64; 2] {
        if self.rocks.is_some() {
            self.centre
        } else {
            [0.0; 2]
        }
    }

    /// Its velocities along the normal and across it that `z` and the
    /// struts' speeds make.
    fn moves(&self, z: &V6, speed: impl Fn(usize) -> f64) -> [f64; 3] {
        let mut v = [dot(&self.n, z), dot(&self.t[0], z), dot(&self.t[1], z)];
        if let Some((l, k)) = self.slide {
            let s = speed(l);
            v = [v[0] + k[0] * s, v[1] + k[1] * s, v[2] + k[2] * s];
        }
        v
    }
}

/// A strut's share of a Newton step: its own gradient and curvature, and
/// the curvature between it and the vessel's six velocities.
#[derive(Clone, Copy, Default)]
struct Strut {
    g: f64,
    h: f64,
    across: V6,
}

impl Strut {
    /// `k`·(a, s)·(a, s)ᵀ for a row of `s` on the strut and `a` on the rest.
    fn curve(&mut self, a: &V6, s: f64, k: f64) {
        self.h += k * s * s;
        add(&mut self.across, a, k * s);
    }
}

fn dot(a: &V6, b: &V6) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3] + a[4] * b[4] + a[5] * b[5]
}

/// Solves the rows on a vessel of `mass`: `z` from its start to the
/// solution, each row's push and friction limit with it. Returns the
/// iterations taken and whether it converged. However few it is given, what
/// it returns has no more kinetic energy relative to the ground than the
/// free motion at the limits it used.
fn solve(rows: &mut [Row], slides: &mut [Slide], mass: f64, z: &mut V6) -> (usize, bool) {
    let kn = STIFF_NORMAL * mass;
    // (1e-10 m/s)² of the vessel's mass.
    let still = mass * 1e-20;
    let (mut taken, mut share) = (0, 1.0);
    let mut struts = vec![Strut::default(); slides.len()];
    let mut by = vec![0.0; slides.len()];
    for outer in 0..LIMITS {
        let mut converged = false;
        for _ in 0..NEWTON {
            taken += 1;
            let mut g = *z;
            let mut hess = [[0.0; 6]; 6];
            for (i, h) in hess.iter_mut().enumerate() {
                h[i] = 1.0;
            }
            for (s, l) in struts.iter_mut().zip(slides.iter()) {
                let (g, h) = l.resists(l.speed);
                *s = Strut { g, h, across: [0.0; 6] };
            }
            for r in rows.iter() {
                let v = r.moves(z, |l| slides[l].speed);
                let e = r.short - v[0];
                if e > 0.0 {
                    add(&mut g, &r.n, -kn * e);
                    outer_product(&mut hess, &r.n, &r.n, kn);
                    if let Some((l, k)) = r.slide {
                        struts[l].g -= kn * e * k[0];
                        struts[l].curve(&r.n, k[0], kn);
                    }
                }
                if r.limit > 0.0 {
                    let kt = r.stiff;
                    let about = r.about();
                    let s = [r.slip[0] + v[1], r.slip[1] + v[2]];
                    let q = [kt * s[0] - about[0], kt * s[1] - about[1]];
                    let size = (q[0] * q[0] + q[1] * q[1]).sqrt();
                    if size <= r.limit {
                        for (t, s) in r.t.iter().zip(s) {
                            add(&mut g, t, kt * s);
                            outer_product(&mut hess, t, t, kt);
                        }
                        if let Some((l, k)) = r.slide {
                            for i in 0..2 {
                                struts[l].g += kt * s[i] * k[i + 1];
                                struts[l].curve(&r.t[i], k[i + 1], kt);
                            }
                        }
                    } else {
                        let (c, d) = (q[0] / size, q[1] / size);
                        let mut across = [0.0; 6];
                        for (i, a) in across.iter_mut().enumerate() {
                            g[i] += (about[0] + r.limit * c) * r.t[0][i] + (about[1] + r.limit * d) * r.t[1][i];
                            *a = c * r.t[1][i] - d * r.t[0][i];
                        }
                        outer_product(&mut hess, &across, &across, kt * r.limit / size);
                        if let Some((l, k)) = r.slide {
                            struts[l].g += r.limit * (c * k[1] + d * k[2]);
                            struts[l].curve(&across, c * k[2] - d * k[1], kt * r.limit / size);
                        }
                    }
                }
            }
            // Each strut's speed is in its own rows only: taken out of the
            // step first, and found from it after.
            for s in &mut struts {
                s.h = s.h.max(1e-9 * mass);
                add(&mut g, &s.across, -s.g / s.h);
                outer_product(&mut hess, &s.across, &s.across, -1.0 / s.h);
            }
            let Some(d) = descend(&mut hess, &g) else { return (taken, false) };
            let mut fall = -dot(&g, &d);
            for (s, by) in struts.iter().zip(&mut by) {
                *by = -(s.g + dot(&s.across, &d)) / s.h;
                fall += s.g * s.g / s.h;
            }
            if fall.partial_cmp(&still) != Some(std::cmp::Ordering::Greater) {
                converged = fall.is_finite();
                break;
            }
            let a = search(rows, slides, z, &d, &by, kn);
            for (z, d) in z.iter_mut().zip(d) {
                *z += a * d;
            }
            for (l, by) in slides.iter_mut().zip(&by) {
                l.speed += a * by;
            }
        }
        // How far each limit is from what its push now allows, and how that
        // moved since the last time.
        let (mut far, mut total, mut turn, mut moved) = (0.0f64, 0.0, 0.0, 0.0);
        let (mut pushed, mut held, mut centre) = (0.0, 0.0, [0.0; 2]);
        for r in rows.iter_mut() {
            let most = if let Some(per_root) = r.rocks {
                // (Last of the rows.)
                r.stiff = per_root * f64::sqrt(pushed);
                r.centre = centre;
                held
            } else {
                let v = r.moves(z, |l| slides[l].speed);
                r.push = kn * (r.short - v[0]).max(0.0);
                if r.slide.is_some() {
                    let q = [r.stiff * (r.slip[0] + v[1]), r.stiff * (r.slip[1] + v[2])];
                    let size = (q[0] * q[0] + q[1] * q[1]).sqrt();
                    let k = if size > r.limit { r.limit / size } else { 1.0 };
                    r.drag = [-k * q[0], -k * q[1]];
                }
                pushed += r.push;
                held += r.width * r.push;
                centre = [centre[0] + r.centre[0] * r.push, centre[1] + r.centre[1] * r.push];
                FRICTION * r.push
            };
            let off = most - r.limit;
            let d = off - r.off;
            turn += r.off * d;
            moved += d * d;
            r.off = off;
            far = far.max(off.abs());
            total += most;
        }
        if far <= 1e-6 * total + still.sqrt() * 1e-3 {
            return (taken, converged);
        }
        // The limits go to what the pushes allow; where that overshoots
        // or falls short from one time to the next, by as much less or more
        // (Aitken's extrapolation).
        if outer > 0 && moved > 0.0 {
            share = (-share * turn / moved).clamp(0.1, 4.0);
        }
        for r in rows.iter_mut() {
            r.limit = (r.limit + share * r.off).max(0.0);
            // What the last solve gives stands, whether the limits agree with
            // it or not: the middle is then no farther out than the limit.
            // About one farther out the moment would drive the vessel, not
            // damp it.
            let far = (r.centre[0] * r.centre[0] + r.centre[1] * r.centre[1]).sqrt();
            if outer + 2 == LIMITS && r.rocks.is_some() && far > r.limit {
                r.centre = r.centre.map(|c| c * (r.limit / far));
            }
        }
    }
    (taken, false)
}

/// How far to go along `d` from `z` for the least of the function: it is
/// convex, so where its slope, which only rises, crosses zero.
fn search(rows: &[Row], slides: &[Slide], z: &V6, d: &V6, by: &[f64], kn: f64) -> f64 {
    let (zd, dd) = (dot(z, d), dot(d, d));
    // Each row along the line: its value at `z` and its change per unit.
    let lines: Vec<([f64; 6], &Row)> = rows
        .iter()
        .map(|r| {
            let (v, dv) = (r.moves(z, |l| slides[l].speed), r.moves(d, |l| by[l]));
            ([r.short - v[0], -dv[0], r.slip[0] + v[1], dv[1], r.slip[1] + v[2], dv[2]], r)
        })
        .collect();
    let slope = |a: f64| {
        let (mut s, mut c) = (zd + a * dd, dd);
        for &([e, de, x, dx, y, dy], r) in &lines {
            let e = e + a * de;
            if e > 0.0 {
                s += kn * e * de;
                c += kn * de * de;
            }
            if r.limit > 0.0 {
                let (kt, about) = (r.stiff, r.about());
                let (x, y) = (kt * (x + a * dx) - about[0], kt * (y + a * dy) - about[1]);
                let size = (x * x + y * y).sqrt();
                if size <= r.limit {
                    s += (x + about[0]) * dx + (y + about[1]) * dy;
                    c += kt * (dx * dx + dy * dy);
                } else {
                    let k = r.limit / size;
                    s += (about[0] + k * x) * dx + (about[1] + k * y) * dy;
                    c += k * kt * (x * dy - y * dx).powi(2) / (size * size);
                }
            }
        }
        for (l, by) in slides.iter().zip(by) {
            let (force, rise) = l.resists(l.speed + a * by);
            s += force * by;
            c += rise * by * by;
        }
        (s, c)
    };
    let first = slope(0.0).0;
    let (mut lo, mut hi, mut a) = (0.0, f64::INFINITY, 1.0);
    for _ in 0..40 {
        let (s, c) = slope(a);
        if s.abs() <= 1e-10 * first.abs() {
            break;
        }
        if s < 0.0 {
            lo = a;
        } else {
            hi = a;
        }
        let next = a - s / c;
        a = if next > lo && next < hi {
            next
        } else if hi.is_finite() {
            0.5 * (lo + hi)
        } else {
            2.0 * a
        };
    }
    a
}

fn add(g: &mut V6, a: &V6, k: f64) {
    for (g, a) in g.iter_mut().zip(a) {
        *g += k * a;
    }
}

/// The lower half of `k`·a·bᵀ.
fn outer_product(h: &mut [[f64; 6]; 6], a: &V6, b: &V6, k: f64) {
    for i in 0..6 {
        let x = k * a[i];
        for j in 0..=i {
            h[i][j] += x * b[j];
        }
    }
}

/// −H⁻¹·g by Cholesky's factors, H's lower half given; `None` if it is not
/// numbers.
fn descend(h: &mut [[f64; 6]; 6], g: &V6) -> Option<V6> {
    for j in 0..6 {
        let mut d = h[j][j];
        for k in 0..j {
            d -= h[j][k] * h[j][k];
        }
        // It is the identity and more: anything less is rounding.
        let d = if d.is_nan() || d.is_infinite() { return None } else { d.max(1e-3).sqrt() };
        h[j][j] = d;
        for i in j + 1..6 {
            let mut x = h[i][j];
            for k in 0..j {
                x -= h[i][k] * h[j][k];
            }
            h[i][j] = x / d;
        }
    }
    let mut x = g.map(|g| -g);
    for i in 0..6 {
        for k in 0..i {
            x[i] -= h[i][k] * x[k];
        }
        x[i] /= h[i][i];
    }
    for i in (0..6).rev() {
        for k in i + 1..6 {
            x[i] -= h[k][i] * x[k];
        }
        x[i] /= h[i][i];
    }
    x.iter().all(|x| x.is_finite()).then_some(x)
}

/// The turn Rapier gives a body at an angular velocity over a substep.
fn turn_over(w: V3, h: f64) -> Q {
    let half = w * (0.5 * h);
    Q::from_xyzw(half.x, half.y, half.z, 1.0).normalize()
}

/// The lower B with B·Bᵀ = `m`, a positive semidefinite matrix (a direction
/// it has nothing in gets nothing).
fn cholesky3(m: Matrix) -> Matrix {
    let root = |x: f64| if x > 0.0 { x.sqrt() } else { 0.0 };
    let over = |x: f64, d: f64| if d > 0.0 { x / d } else { 0.0 };
    let a = root(m.x_axis.x);
    let (b, c) = (over(m.x_axis.y, a), over(m.x_axis.z, a));
    let d = root(m.y_axis.y - b * b);
    let e = over(m.y_axis.z - b * c, d);
    let f = root(m.z_axis.z - c * c - e * e);
    Matrix::from_cols(V3::new(a, b, c), V3::new(0.0, d, e), V3::new(0.0, 0.0, f))
}
