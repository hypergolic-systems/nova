//! Ground the server makes itself, from Nova's own planets
//! (`nova_terrain`; docs/superpowers/specs/2026-12-21-terrain-generation-design.md),
//! in place of the quads it asks KSP for ([`crate::ground`]).
//!
//! A body Nova has a recipe for (matched by name and radius: [`planets`])
//! is given its planet's surface: the crate's finest patches as its lattice,
//! its sea, the bounds of its relief. The physics
//! ([`crate::physics::Physics::set_terrain`]) then makes the patches its
//! vessels need, in the tick, on the core's worker pool. They are a
//! function of the recipe: they are not in the world, a save or a journal,
//! and a load starts with none.
//!
//! ## What is made, and when
//!
//! A vessel's *sweep* ([`Sweep`]) is where it can be over the next
//! [`AHEAD_S`]: its bounds carried along its velocity over the ground and
//! widened by its greatest acceleration. It needs a patch when the sweep
//! is over it no higher than its ground can reach, which is judged by the
//! height at the patch's centre and [`RISE`]. Patches are made soonest
//! needed first: [`AHEAD_PATCHES`] a tick are ordered, made behind the tick
//! ([`Pool::start`]) and put on the ground [`DELIVERY_TICKS`] later, waited
//! for if they are not ready. One needed within
//! [`crate::ground::HORIZON_S`] is late: it is taken at once if it was
//! ordered, and otherwise made in the tick, with every worker ([`LATE_PATCHES`]; [`ENTRY_PATCHES`] under a vessel that is just
//! entering the physics). A vessel whose late patches are still not all
//! there is held where it is, as one waiting for KSP's ground is, so it
//! never falls through what has not been made.
//!
//! All of this is counted in patches and ticks, never in time, so the
//! result does not depend on the machine or its number of threads.
//!
//! ## Caves
//!
//! A planet may have volumes: air under its ground, open to the sky where
//! the patches have a hole. A volume is one mesh, scenery to the physics
//! since its roof faces the planet's centre, and takes seconds to make. So
//! it is begun, on a thread of its own, as soon as any vessel is about the
//! body or on its way there ([`MadeGround::start_caves`]), waited for by a
//! load that puts a vessel within [`CAVE_NEAR_M`], never far from now for a
//! vessel that comes by itself, and kept as long as the ground is what it
//! was. When it is on the ground is the simulation's: while a sweep reaches
//! it. What is in its air is not under the ground: [`depth_under`] is the
//! one judge of that.
//!
//! ## Ground that cannot be made
//!
//! The recipe is code, and a bug in it may panic. That ends no server: a
//! patch whose making panics, ordered or made in the tick, is held as one
//! with no ground, and so is a cave; it is tried again only if it is let go
//! of and wanted anew. A vessel that comes there goes through, and is
//! destroyed as one that struck the ground once it is wholly under it. A
//! change to the ground whose making panics is left out of the world
//! instead, and the ground stays as it was. All of it follows from the
//! recipe and the place alone, so it is the same on any number of threads
//! and in a replay.
//!
//! ## Changes to the ground
//!
//! [`MadeGround::replace`] puts one ground in place of another, between two
//! steps: what is held of it where it changed is made again, whole, before
//! anything steps on it. To make a tick of that no longer than another, the
//! new ground is made ready behind the ticks before it is wanted
//! ([`MadeGround::prepare`], [`MadeGround::settle`]; `crate::ground_edits`
//! says when).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use nova_physics::{GroundMesh, V3};
use nova_sim::{Body, OrbitalElements, QuadLattice};
use nova_terrain::{Edit, PatchKey, Terrain, CELLS};

use crate::ground::{quad_of, quad_side, QuadKey};
use crate::orbit;
use crate::pool::{caught, Pool, Started};

/// How far ahead ground is made, s.
pub const AHEAD_S: f64 = 2.0;
/// Patches ordered in a tick ahead of need, at most.
pub const AHEAD_PATCHES: usize = 2;
/// Physics steps from a patch's order to its delivery (0.2 s at real time;
/// a patch is 15 to 35 ms of one thread).
pub const DELIVERY_TICKS: u64 = 10;
/// Patches made in a tick for vessels that need them within the horizon,
/// at most.
pub const LATE_PATCHES: usize = 3;
/// Patches made in a tick under vessels entering the physics (a launch, a
/// load, off rails), at most: once each, where a hitch is not flight.
pub const ENTRY_PATCHES: usize = 16;
/// Ground is taken to rise or fall from a patch's centre by no more than
/// this times the way to it (72°, held over half a patch: 150 m on
/// Kerbin): a cliff may be steeper, not that much higher. What is wrong
/// about this is only that a patch is made late.
pub const RISE: f64 = 3.0;
/// Made ground is let go this far beyond every vessel's sweep, m.
const KEEP_M: f64 = 500.0;
/// A body is a planet of Nova's if their radii are this near, m.
const RADIUS_MATCH_M: f64 = 1.0;

/// The planets of Nova's among `bodies`, by body id, each such body given
/// its planet's surface.
pub fn planets(bodies: &mut [Body]) -> BTreeMap<u32, Arc<Terrain>> {
    let mut out = BTreeMap::new();
    for b in bodies {
        let Some(planet) = nova_terrain::recipe::by_name(&b.name).filter(|p| (p.radius_m - b.radius).abs() <= RADIUS_MATCH_M) else { continue };
        b.surface = nova_sim::Surface {
            ocean: planet.sea.is_some(),
            highest_m: planet.max_relief_m,
            lowest_m: if planet.sea.is_some() { 0.0 } else { -planet.max_relief_m },
            lattice: Some(QuadLattice::cube(planet.max_level.into())),
        };
        out.insert(b.id.0, Arc::new(Terrain::new(planet, Vec::new())));
    }
    out
}

/// A load waits for the mesh of a cave this near one of its vessels, m: a
/// minute of flight, and longer than the mesh takes.
pub const CAVE_NEAR_M: f64 = 50_000.0;
/// A cave's mesh is this near the rock it stands for, m
/// (`nova_terrain::Terrain::is_in_volume`): what is no deeper in the rock is not
/// taken to be in it.
pub const CAVE_MARGIN_M: f64 = 1.5;

/// How far under the made ground a body-fixed point is, m; 0 where it is
/// above it or in a cave's air. The one judge of what is under the ground.
pub fn depth_under(terrain: &Terrain, at: V3) -> f64 {
    depth_beyond(terrain, at, CAVE_MARGIN_M)
}

/// [`depth_under`] for what has just gone through a mesh: that it did is
/// known, so no margin is given it, and a hand's breadth into a cave's rock
/// is in the rock.
pub fn depth_crossed(terrain: &Terrain, at: V3) -> f64 {
    depth_beyond(terrain, at, 0.0)
}

fn depth_beyond(terrain: &Terrain, at: V3, margin_m: f64) -> f64 {
    let (r, p) = (at.length(), terrain.planet());
    if !(r > 0.0) || r > p.radius_m + p.max_relief_m {
        return 0.0;
    }
    let depth = p.radius_m + surface_height(terrain, at / r) - r;
    if depth > 0.0 && terrain.is_in_volume(at.to_array(), margin_m) {
        return 0.0;
    }
    depth.max(0.0)
}

/// Whether a body-fixed point is in a cave's air, or as good as.
pub fn in_cave(terrain: &Terrain, at: V3) -> bool {
    terrain.is_in_volume(at.to_array(), CAVE_MARGIN_M)
}

fn patch_key(k: QuadKey) -> PatchKey {
    PatchKey { face: k.face as u8, level: k.level as u8, x: k.x, y: k.y }
}

/// The height a vessel meets in a body-fixed direction, above the radius:
/// the ground's, or the sea's where there is one above it.
pub fn surface_height(terrain: &Terrain, dir: V3) -> f64 {
    let h = terrain.height([dir.x, dir.y, dir.z]);
    if terrain.planet().sea.is_some() {
        h.max(0.0)
    } else {
        h
    }
}

/// Where a vessel can be, body-fixed: at `t` seconds from now within
/// `bound_m + ½·accel·t²` of `at + velocity·t`.
#[derive(Clone, Copy, Debug)]
pub struct Sweep {
    pub at: V3,
    /// Over the ground, m/s.
    pub velocity: V3,
    pub bound_m: f64,
    pub accel: f64,
}

/// A stretch of a sweep: the patches under it, and the distances from the
/// body's centre it lies between.
struct Stretch {
    from_s: f64,
    low: f64,
    high: f64,
    quads: BTreeSet<QuadKey>,
}

impl Sweep {
    fn is_finite(&self) -> bool {
        self.at.is_finite() && self.at.length() > 0.0 && self.velocity.is_finite() && self.bound_m.is_finite() && self.accel.is_finite()
    }

    fn reach(&self, t: f64) -> f64 {
        self.bound_m + 0.5 * self.accel * t * t
    }

    /// The sweep over [`AHEAD_S`] in stretches no longer than a patch, each
    /// wholly within the horizon or wholly beyond it, but for those wholly
    /// above `highest` or below `lowest` (distances from the centre).
    fn stretches(&self, lattice: &QuadLattice, body_radius: f64, lowest: f64, highest: f64) -> Vec<Stretch> {
        if !self.is_finite() {
            return Vec::new();
        }
        let horizon = crate::ground::HORIZON_S;
        let width = narrowest(lattice, self.at.normalize()) * body_radius;
        let cuts = (self.velocity.length() * horizon / width).ceil().clamp(1.0, 256.0);
        let dt = horizon / cuts;
        let mut out = Vec::new();
        for i in 0..(AHEAD_S / dt).round() as u32 {
            let (from_s, to_s) = (i as f64 * dt, (i + 1) as f64 * dt);
            let (p, q) = (self.at + self.velocity * from_s, self.at + self.velocity * to_s);
            let widen = self.reach(to_s);
            let middle = (p + q) * 0.5;
            // The chord's middle may be nearer the centre than its ends.
            let low = p.length().min(q.length()).min(middle.length()) - widen;
            let high = p.length().max(q.length()) + widen;
            if low > highest || high < lowest {
                continue;
            }
            out.push(Stretch { from_s, low, high, quads: quads_within(lattice, middle, (q - p).length() * 0.5 + widen, body_radius) });
        }
        out
    }

    /// How far `point` (body-fixed) is from the sweep's line, m.
    fn beyond(&self, point: V3) -> f64 {
        let along = self.velocity * AHEAD_S;
        let l2 = along.length_squared();
        let t = if l2 > 0.0 { ((point - self.at).dot(along) / l2).clamp(0.0, 1.0) } else { 0.0 };
        (point - self.at - along * t).length()
    }
}

/// The narrowest a patch is about `dir`, on the unit sphere: along the
/// way from its face's centre.
fn narrowest(lattice: &QuadLattice, dir: V3) -> f64 {
    let depth = lattice.faces.iter().map(|f| dir.dot(V3::from_array(f.centre))).fold(0.0, f64::max);
    quad_side(lattice.max_level) * (depth * depth).max(1.0 / 3.0)
}

/// Every finest patch with a point within `reach_m` along the surface of
/// the point under `at` (and a few beyond).
fn quads_within(lattice: &QuadLattice, at: V3, reach_m: f64, body_radius: f64) -> BTreeSet<QuadKey> {
    let centre = at.normalize_or_zero();
    let mut out = BTreeSet::new();
    if centre == V3::ZERO {
        return out;
    }
    let step = narrowest(lattice, centre) / 3.0;
    let reach = (reach_m / body_radius).min(0.5) + step;
    let n = (reach / step).ceil().min(256.0);
    let step = reach / n;
    let east = V3::Z.cross(centre).try_normalize().unwrap_or(V3::X);
    let north = centre.cross(east);
    let n = n as i64;
    for a in -n..=n {
        for b in -n..=n {
            let (e, m) = (a as f64 * step, b as f64 * step);
            if e * e + m * m <= reach * reach * (1.0 + 1e-9) {
                out.extend(quad_of(lattice, (centre + east * e + north * m).normalize_or_zero()));
            }
        }
    }
    out
}

/// A vessel as [`MadeGround::plan`] is told of it.
pub struct Needs<V> {
    pub vessel: V,
    pub sweep: Sweep,
    /// It is entering the physics, not already in it or waiting.
    pub entering: bool,
}

/// What a tick makes, and who goes without ([`MadeGround::plan`]).
pub struct Plan<V> {
    pub make: Vec<QuadKey>,
    /// To be ordered, soonest needed first.
    pub order: Vec<QuadKey>,
    pub let_go: Vec<QuadKey>,
    /// Vessels that need ground within the horizon that is neither held
    /// nor in `make`.
    pub lacking: Vec<V>,
}

/// A patch's mesh as the physics takes it, body-fixed.
pub type Mesh = (Vec<V3>, Vec<[u32; 3]>);

/// What a tick changes of a body's ground ([`MadeGround::tick`]).
pub struct Changes<V> {
    /// The patches to put on the ground now, each in place of the one held
    /// under its key. (`None`: a mesh the physics cannot take.)
    pub new: Vec<(QuadKey, Option<GroundMesh>)>,
    pub let_go: Vec<QuadKey>,
    /// The caves to put on the ground now.
    pub caves: Vec<(usize, Option<GroundMesh>)>,
    /// The ground ids of the caves let go of.
    pub caves_gone: Vec<u64>,
    /// The vessels that must wait for more of the ground.
    pub lacking: Vec<V>,
}

/// One of the planet's volumes (see the module).
struct Cave {
    centre: V3,
    half_m: f64,
    mesh: CaveMesh,
    /// Its ground id while it is on the ground.
    held: Option<u64>,
    /// What is on the ground is not of the ground there is now.
    stale: bool,
}

enum CaveMesh {
    Unmade,
    Making(Started<Option<GroundMesh>>),
    Made(Option<GroundMesh>),
}

impl Cave {
    /// Whether it may differ after a change `within` that of a direction.
    fn touched(&self, within: Option<(V3, f64)>) -> bool {
        within.is_none_or(|(at, within_m)| (at.normalize_or_zero() * self.centre.length() - self.centre).length() < within_m + self.half_m)
    }

    /// Its mesh, waited for if it is not there yet.
    fn mesh(&mut self, terrain: &Terrain, i: usize) -> Option<GroundMesh> {
        let made = match std::mem::replace(&mut self.mesh, CaveMesh::Made(None)) {
            CaveMesh::Made(mesh) => mesh,
            CaveMesh::Making(job) => job.wait().flatten(),
            CaveMesh::Unmade => caught(|| cave_mesh(terrain, i)).flatten(),
        };
        if made.is_none() {
            log::error!(target: "physics", "a cave of {} could not be made: it has no walls and no floor", terrain.planet().name);
        }
        self.mesh = CaveMesh::Made(made.clone());
        made
    }
}

fn caves(terrain: &Terrain) -> Vec<Cave> {
    terrain.volumes().iter().map(|v| Cave { centre: V3::from_array(v.centre), half_m: v.half_m, mesh: CaveMesh::Unmade, held: None, stale: false }).collect()
}

/// The walls, roof and floor of a planet's volume `i`, as scenery.
fn cave_mesh(terrain: &Terrain, i: usize) -> Option<GroundMesh> {
    let m = terrain.volume_mesh(i);
    GroundMesh::scenery(&vertices(&m), &m.triangles)
}

/// A mesh's vertices, body-fixed.
fn vertices(m: &nova_terrain::PatchMesh) -> Vec<V3> {
    let centre = V3::from_array(m.centre);
    m.positions.iter().map(|p| centre + V3::new(p[0].into(), p[1].into(), p[2].into())).collect()
}

/// A body's ground with one more change, and the meshes that differ of what
/// was wanted when it was asked for ([`MadeGround::prepare`]).
pub struct Prepared {
    pub terrain: Arc<Terrain>,
    patches: BTreeMap<QuadKey, Option<GroundMesh>>,
    caves: Vec<(usize, Option<GroundMesh>)>,
}

/// The making of a [`Prepared`], to be done on any thread.
pub struct Preparation {
    pub work: Box<dyn FnOnce() -> Prepared + Send>,
    /// How much of it there is.
    pub patches: usize,
    pub cave: bool,
}

/// Where an edit changes the ground, as [`MadeGround::replace`] takes it.
pub fn within(e: &Edit) -> Option<(V3, f64)> {
    Some((V3::from_array(e.dir), e.reach_m()))
}

/// One body's made ground.
pub struct MadeGround {
    terrain: Arc<Terrain>,
    lattice: QuadLattice,
    /// The patches with colliders, and each one's ground id.
    pub held: BTreeMap<QuadKey, u64>,
    /// The patches being made, and the physics step each is put on the
    /// ground at.
    ordered: BTreeMap<QuadKey, (u64, Started<Option<GroundMesh>>)>,
    caves: Vec<Cave>,
    /// Held patches whose ground has changed since they were made: made
    /// again, all of them, in the next tick, each in place of the old one.
    changed: BTreeSet<QuadKey>,
    /// The height at the centre of each patch lately under a sweep, and how
    /// far from that its ground may be: worked out once (a function of the
    /// ground; kept for speed alone).
    centres: BTreeMap<QuadKey, (f64, f64)>,
    /// Patches made since it was new (measurements).
    pub made: u64,
}

impl MadeGround {
    pub fn new(terrain: Arc<Terrain>) -> MadeGround {
        let lattice = QuadLattice::cube(terrain.planet().max_level.into());
        let caves = caves(&terrain);
        MadeGround { terrain, lattice, caves, held: BTreeMap::new(), ordered: BTreeMap::new(), changed: BTreeSet::new(), centres: BTreeMap::new(), made: 0 }
    }

    pub fn terrain(&self) -> &Arc<Terrain> {
        &self.terrain
    }

    /// The ground is `terrain` from now on; it differs from what it was
    /// within `within_m` of the point under `centre` only, or anywhere
    /// (`None`). What is held there is made again by [`MadeGround::settle`],
    /// or else in the next tick, before anything steps on it.
    pub fn replace(&mut self, terrain: Arc<Terrain>, within: Option<(V3, f64)>) {
        let touched = self.touched(within);
        self.changed.extend(self.held.keys().copied().filter(&touched));
        self.centres.retain(|k, _| !touched(k));
        // What is being made there is of the old ground.
        self.ordered.retain(|k, _| !touched(k));
        // The cave there was stays on the ground until it is replaced.
        for (cave, new) in self.caves.iter_mut().zip(caves(&terrain)) {
            if cave.touched(within) {
                *cave = Cave { held: cave.held, stale: cave.held.is_some(), ..new };
            }
        }
        self.terrain = terrain;
    }

    /// Whether a patch may differ after a change `within` that of a
    /// direction.
    fn touched(&self, within: Option<(V3, f64)>) -> impl Fn(&QuadKey) -> bool {
        let radius = self.terrain.planet().radius_m;
        let half = quad_side(self.lattice.max_level) * radius;
        move |k| {
            within.is_none_or(|(at, within_m)| {
                let c = V3::from_array(patch_key(*k).centre());
                (c - at.normalize_or_zero()).length() * radius <= within_m + half
            })
        }
    }

    /// The making of this ground with `edits` in place of its own, of which
    /// `edit` is new: with it, what it changes of the ground held now and of
    /// that `under` vessels which stand and are not in the physics.
    pub fn prepare(&self, edits: Vec<Edit>, edit: &Edit, under: BTreeSet<QuadKey>) -> Preparation {
        let planet = self.terrain.planet().clone();
        let quads: BTreeSet<QuadKey> = self.held.keys().copied().chain(under).filter(self.touched(within(edit))).collect();
        let quads: Vec<QuadKey> = quads.into_iter().collect();
        let caves: Vec<usize> = (0..self.caves.len()).filter(|i| self.caves[*i].touched(within(edit))).collect();
        let (patches, cave) = (quads.len(), !caves.is_empty());
        let work = Box::new(move || {
            let terrain = Arc::new(Terrain::new(planet, edits));
            // A panic leaves the whole change out: no hole is dug with it.
            let meshes = made_meshes(&terrain, &quads, &Pool::new(1));
            let caves = caves.into_iter().map(|i| (i, cave_mesh(&terrain, i))).collect();
            Prepared { patches: quads.into_iter().zip(meshes).collect(), caves, terrain }
        });
        Preparation { work, patches, cave }
    }

    /// The patches under what stands within `bound_m` of a body-fixed place.
    pub fn under(&self, at: V3, bound_m: f64) -> BTreeSet<QuadKey> {
        quads_within(&self.lattice, at, bound_m, self.terrain.planet().radius_m)
    }

    /// The meshes to put on the ground at once, before anything steps on it
    /// or is measured against it: of every held patch that has changed, and
    /// of `under` what is not held. `made` has those that were made ready of
    /// the ground there is now ([`MadeGround::replace`]d by its terrain).
    pub fn settle(&mut self, under: BTreeSet<QuadKey>, made: Option<Prepared>, pool: &Pool) -> Vec<(QuadKey, Option<GroundMesh>)> {
        let mut want = std::mem::take(&mut self.changed);
        want.extend(under.into_iter().filter(|k| !self.held.contains_key(k)));
        let (mut ready, caves) = made.map(|m| (m.patches, m.caves)).unwrap_or_default();
        for (i, mesh) in caves {
            // The old one, if it is on the ground, is `stale` until a sweep
            // next wants it.
            self.caves[i].mesh = CaveMesh::Made(mesh);
        }
        let mut new: Vec<(QuadKey, Option<GroundMesh>)> = want.iter().filter_map(|k| ready.remove(k).map(|mesh| (*k, mesh))).collect();
        let make: Vec<QuadKey> = want.into_iter().filter(|k| !new.iter().any(|(n, _)| n == k)).collect();
        new.extend(make.iter().copied().zip(ground_meshes(&self.terrain, &make, pool)));
        for (k, _) in &new {
            self.ordered.remove(k);
        }
        self.made += new.len() as u64;
        new
    }

    /// Begin the caves' meshes, if they are not begun.
    pub fn start_caves(&mut self, pool: &Pool) {
        for (i, cave) in self.caves.iter_mut().enumerate().filter(|(_, c)| matches!(c.mesh, CaveMesh::Unmade)) {
            let terrain = self.terrain.clone();
            cave.mesh = CaveMesh::Making(pool.start_long(move || cave_mesh(&terrain, i)));
        }
    }

    /// Whether every cave's mesh is begun, at least.
    pub fn caves_begun(&self) -> bool {
        self.caves.iter().all(|c| !matches!(c.mesh, CaveMesh::Unmade))
    }

    /// Whether a cave's mesh is not begun, or not known to be there.
    pub fn awaits_caves(&self) -> bool {
        self.caves.iter().any(|c| !matches!(c.mesh, CaveMesh::Made(_)))
    }

    /// Wait for the meshes of the caves near a body-fixed place.
    pub fn finish_caves_near(&mut self, at: V3) {
        for (i, cave) in self.caves.iter_mut().enumerate() {
            if (cave.centre - at).length() < CAVE_NEAR_M {
                cave.mesh(&self.terrain, i);
            }
        }
    }

    /// Cave `i` is on the ground under `id`.
    pub fn hold_cave(&mut self, i: usize, id: u64) {
        self.caves[i].held = Some(id);
    }

    /// The ground ids of all that is held.
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.held.values().copied().chain(self.caves.iter().filter_map(|c| c.held))
    }

    /// Whether nothing of it is on the ground.
    pub fn is_bare(&self) -> bool {
        self.ids().next().is_none()
    }

    /// Every collider is gone (a replaced world).
    pub fn forget(&mut self) {
        self.held.clear();
        self.ordered.clear();
        self.changed.clear();
        self.caves.iter_mut().for_each(|c| (c.held, c.stale) = (None, false));
    }

    /// One physics step (`step` counts them): the ground made for `vessels`
    /// by [`MadeGround::plan`]'s rules.
    pub fn tick<V: Copy + Ord>(&mut self, vessels: &[Needs<V>], step: u64, pool: &Pool) -> Changes<V> {
        let plan = self.plan(vessels, pool);
        // Delivered: what is due, and what was ordered and is wanted now.
        let due: Vec<QuadKey> = self.ordered.iter().filter(|(k, (at, _))| *at <= step || plan.make.contains(k)).map(|(k, _)| *k).collect();
        let mut new: Vec<(QuadKey, Option<GroundMesh>)> = Vec::new();
        for k in due {
            // One that could not be made has no ground: it is not made again
            // here, where it would fail again.
            if let Some((_, job)) = self.ordered.remove(&k) {
                new.push((k, job.wait().flatten()));
            }
        }
        let make: Vec<QuadKey> = plan.make.iter().copied().filter(|k| !new.iter().any(|(n, _)| n == k)).collect();
        new.extend(make.iter().copied().zip(ground_meshes(&self.terrain, &make, pool)));
        for k in plan.order {
            let terrain = self.terrain.clone();
            self.ordered.insert(k, (step + DELIVERY_TICKS, pool.start(move || ground_meshes(&terrain, &[k], &Pool::new(1)).pop().flatten())));
        }
        self.made += new.len() as u64;
        let (mut caves, mut caves_gone) = (Vec::new(), Vec::new());
        for (i, cave) in self.caves.iter_mut().enumerate() {
            let within = |more: f64| vessels.iter().any(|v| v.sweep.is_finite() && v.sweep.beyond(cave.centre) <= v.sweep.reach(AHEAD_S) + cave.half_m + more);
            if within(0.0) && (cave.held.is_none() || cave.stale) {
                caves_gone.extend(cave.held.take());
                cave.stale = false;
                caves.push((i, cave.mesh(&self.terrain, i)));
            } else if !within(KEEP_M) {
                caves_gone.extend(cave.held.take());
                cave.stale = false;
            }
        }
        Changes { new, let_go: plan.let_go, caves, caves_gone, lacking: plan.lacking }
    }

    /// What to make and let go of this tick for `vessels` (see the module).
    pub fn plan<V: Copy + Ord>(&mut self, vessels: &[Needs<V>], pool: &Pool) -> Plan<V> {
        let p = self.terrain.planet();
        let radius = p.radius_m;
        let half = quad_side(self.lattice.max_level) * radius * std::f64::consts::FRAC_1_SQRT_2;
        let (lowest, highest) = (radius - p.max_relief_m, radius + p.max_relief_m);
        let swept: Vec<(&Needs<V>, Vec<Stretch>)> = vessels.iter().map(|v| (v, v.sweep.stretches(&self.lattice, radius, lowest, highest))).collect();
        // The height at each patch's centre.
        let under: BTreeSet<QuadKey> = swept.iter().flat_map(|(_, s)| s.iter().flat_map(|s| s.quads.iter().copied())).collect();
        self.centres.retain(|k, _| under.contains(k));
        let mut unknown: Vec<QuadKey> = under.iter().copied().filter(|k| !self.centres.contains_key(k)).collect();
        let terrain = &self.terrain;
        let volumes = terrain.volumes();
        let known = pool.map(&mut unknown, |k| {
            let key = patch_key(*k);
            // A change may be steeper than the ground it is made on. Over a
            // cave the centre may be its floor's.
            let steep: f64 = terrain.edits().iter().filter(|e| terrain.edit_touches(e, key)).map(crate::ground_edits::steepness).sum();
            let deep: f64 = terrain.volumes_under(key).iter().map(|i| volumes[*i].half_m).sum();
            (surface_height(terrain, V3::from_array(key.centre())), (RISE + steep) * half + deep)
        });
        self.centres.extend(unknown.into_iter().zip(known));
        // Each patch lacking, by when it is first needed.
        let mut entry: BTreeSet<QuadKey> = BTreeSet::new();
        let mut late: BTreeMap<QuadKey, f64> = BTreeMap::new();
        let mut ahead: BTreeMap<QuadKey, f64> = BTreeMap::new();
        let mut needed_now: Vec<(V, BTreeSet<QuadKey>)> = Vec::new();
        for (v, stretches) in &swept {
            let mut now = BTreeSet::new();
            for s in stretches {
                for k in &s.quads {
                    let (height, rise) = self.centres.get(k).copied().unwrap_or((0.0, highest));
                    let ground = radius + height;
                    if s.low > ground + rise || s.high < ground - rise || self.held.contains_key(k) {
                        continue;
                    }
                    let first = |m: &mut BTreeMap<QuadKey, f64>| {
                        let t = m.entry(*k).or_insert(s.from_s);
                        *t = t.min(s.from_s);
                    };
                    if s.from_s >= crate::ground::HORIZON_S * (1.0 - 1e-9) {
                        first(&mut ahead);
                    } else {
                        now.insert(*k);
                        if v.entering {
                            entry.insert(*k);
                        } else {
                            first(&mut late);
                        }
                    }
                }
            }
            needed_now.push((v.vessel, now));
        }
        // What changed is made again whole: half of it would leave a step
        // in the ground.
        let mut make: Vec<QuadKey> = std::mem::take(&mut self.changed).into_iter().collect();
        let soonest = |m: BTreeMap<QuadKey, f64>| {
            let mut v: Vec<(f64, QuadKey)> = m.into_iter().map(|(k, t)| (t, k)).collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            v.into_iter().map(|(_, k)| k)
        };
        let changed = make.len();
        let mut add = |quads: &mut dyn Iterator<Item = QuadKey>, most: usize| {
            for k in quads {
                if make.len() >= most {
                    break;
                }
                if !make.contains(&k) {
                    make.push(k);
                }
            }
            make.len()
        };
        // What was ordered costs a wait at most, and is not counted.
        let (ordered_entry, entry): (Vec<_>, Vec<_>) = entry.into_iter().partition(|k| self.ordered.contains_key(k));
        let (ordered_late, late): (Vec<_>, Vec<_>) = soonest(late).partition(|k| self.ordered.contains_key(k));
        let n = add(&mut ordered_entry.into_iter().chain(ordered_late), usize::MAX).max(changed);
        let n = add(&mut entry.into_iter(), n + ENTRY_PATCHES);
        add(&mut late.into_iter(), n + LATE_PATCHES);
        let order = soonest(ahead).filter(|k| !make.contains(k) && !self.ordered.contains_key(k)).take(AHEAD_PATCHES).collect();
        let lacking = needed_now.into_iter().filter(|(_, now)| now.iter().any(|k| !make.contains(k))).map(|(v, _)| v).collect();
        let let_go = self
            .held
            .keys()
            .copied()
            .filter(|k| {
                let c = V3::from_array(patch_key(*k).centre());
                !vessels.iter().any(|v| v.sweep.is_finite() && v.sweep.beyond(c * v.sweep.at.length()) <= v.sweep.reach(AHEAD_S) + half + KEEP_M)
            })
            .collect::<Vec<_>>();
        make.retain(|k| !let_go.contains(k));
        Plan { make, order, let_go, lacking }
    }

    /// The meshes of `quads`, in their order: the vertices of
    /// [`Terrain::patch`], bit for bit (KSP draws those), without what only
    /// drawing needs. Under a sea they are raised to it.
    pub fn meshes(&self, quads: &[QuadKey], pool: &Pool) -> Vec<Mesh> {
        meshes(&self.terrain, quads, pool)
    }
}

/// The meshes of `quads` for the physics, in their order; `None`, no ground,
/// for one whose making panics (see the module).
fn ground_meshes(terrain: &Terrain, quads: &[QuadKey], pool: &Pool) -> Vec<Option<GroundMesh>> {
    or_bare(terrain, quads, |quads| made_meshes(terrain, quads, pool))
}

/// What `make` gives for `quads`, together or, if that panics, one by one.
fn or_bare(terrain: &Terrain, quads: &[QuadKey], make: impl Fn(&[QuadKey]) -> Vec<Option<GroundMesh>>) -> Vec<Option<GroundMesh>> {
    if let Some(made) = caught(|| make(quads)) {
        return made;
    }
    quads
        .iter()
        .map(|k| {
            caught(|| make(&[*k]).pop().flatten()).unwrap_or_else(|| {
                log::error!(target: "physics", "the ground of {} could not be made at {k:?}: there is none there", terrain.planet().name);
                None
            })
        })
        .collect()
}

/// [`meshes`] as the physics takes them.
fn made_meshes(terrain: &Terrain, quads: &[QuadKey], pool: &Pool) -> Vec<Option<GroundMesh>> {
    let mut made: Vec<(QuadKey, Mesh)> = quads.iter().copied().zip(meshes(terrain, quads, pool)).collect();
    pool.map(&mut made, |(k, (vertices, triangles))| {
        let under = terrain.volumes_under(patch_key(*k));
        if under.is_empty() {
            return GroundMesh::terrain(vertices, triangles);
        }
        let deepest = under.iter().map(|i| 2.0 * terrain.volumes()[*i].half_m).fold(0.0, f64::max);
        let radius = terrain.planet().radius_m;
        let rock: Vec<f64> = vertices.iter().map(|v| terrain.roof_m(v.normalize_or_zero().to_array(), v.length() - radius, deepest)).collect();
        GroundMesh::terrain_over_air(vertices, triangles, &rock)
    })
}

/// [`MadeGround::meshes`], of `terrain`.
fn meshes(terrain: &Terrain, quads: &[QuadKey], pool: &Pool) -> Vec<Mesh> {
    // One with a hole in it is the crate's to make: its triangles are its
    // own, and the vertices round the hole are off the lattice.
    let holed = |k: &QuadKey| terrain.meets_opening(patch_key(*k));
    if !quads.iter().any(holed) {
        return whole_meshes(terrain, quads, pool);
    }
    let (open, whole): (Vec<QuadKey>, Vec<QuadKey>) = quads.iter().partition(|k| holed(k));
    let mut out: BTreeMap<QuadKey, Mesh> = whole.iter().copied().zip(whole_meshes(terrain, &whole, pool)).collect();
    let made = pool.map(&mut open.clone(), |k| {
        let m = terrain.patch(patch_key(*k));
        (vertices(&m), m.triangles)
    });
    out.extend(open.into_iter().zip(made));
    quads.iter().map(|k| out.get(k).cloned().unwrap_or_default()).collect()
}

/// The meshes of patches with no hole.
fn whole_meshes(terrain: &Terrain, quads: &[QuadKey], pool: &Pool) -> Vec<Mesh> {
    const N: usize = CELLS + 1;
    let radius = terrain.planet().radius_m;
    let sea = terrain.planet().sea.is_some();
    // A row of a patch is a task: one patch is made on many threads.
    // The first is its centre.
    let mut rows: Vec<(PatchKey, usize)> = quads.iter().flat_map(|k| (0..=N).map(|j| (patch_key(*k), j))).collect();
    let made: Vec<Vec<V3>> = pool.map(&mut rows, |&mut (key, j)| {
        let at = |dir: [f64; 3]| V3::from_array(dir) * (radius + terrain.height(dir));
        match j {
            0 => vec![at(key.centre())],
            _ => (0..N).map(|i| at(key.direction(i as i64, j as i64 - 1))).collect(),
        }
    });
    let mut triangles = Vec::with_capacity(2 * CELLS * CELLS);
    for j in 0..CELLS as u32 {
        for i in 0..CELLS as u32 {
            let v = j * N as u32 + i;
            let up = v + N as u32;
            triangles.push([v, up, v + 1]);
            triangles.push([v + 1, up, up + 1]);
        }
    }
    made.chunks(N + 1)
        .map(|rows| {
            let centre = rows[0][0];
            let vertex = |p: &V3| {
                let p = centre + (*p - centre).as_vec3().as_dvec3();
                if sea && p.length() < radius {
                    p.normalize_or_zero() * radius
                } else {
                    p
                }
            };
            (rows[1..].iter().flatten().map(vertex).collect(), triangles.clone())
        })
        .collect()
}

/// When a vessel on `el` about `b` first meets the ground in `[from, to]`:
/// its centre of mass against the height of the ground under it as the
/// body turns, never the bare radius. It steps by the time in which ground
/// rising by [`RISE`] could meet it, which passes over nothing but a spire,
/// unless that takes more than `most` looks: then evenly over the time it
/// is no higher than the highest ground, and a ridge between two looks is
/// missed. It never finds ground that is not there.
pub fn meets_ground(terrain: &Terrain, b: &Body, el: &OrbitalElements, from: f64, to: f64, most: usize) -> Option<f64> {
    /// The height a vessel in a cave is taken to have, m: it is looked at
    /// every fraction of that.
    const IN_CAVE_M: f64 = 1.0;
    let shell = b.radius + b.surface.highest_m;
    if orbit::periapsis(el) > shell || !(to >= from) {
        return None;
    }
    // Its height above the ground, m, and its speed; `None` above it all.
    let look = |t: f64| -> Option<(Option<f64>, f64)> {
        let (p, v) = orbit::state_at(b.mu, el, t)?;
        let (p, speed) = (V3::from_array(p), V3::from_array(v).length());
        let r = p.length();
        if r > shell {
            return Some((None, speed));
        }
        let turn = nova_physics::Q::from_rotation_z(-crate::world::meridian(b, t));
        let at = turn * p;
        let height = r - b.radius - surface_height(terrain, at / r);
        // In a cave's air: how near its rock is is not known, only that it
        // is not in it.
        let open = height <= 0.0 && depth_under(terrain, at) == 0.0;
        Some((Some(if open { IN_CAVE_M } else { height }), speed))
    };
    // How long it is no higher than the highest ground from `t`, where it
    // is, to `to`: a low pass is a small part of the orbit it belongs to.
    let low_for = |mut t: f64| -> f64 {
        /// Passes counted one by one; beyond them, all the time there is.
        const PASSES: usize = 8;
        let mut low = 0.0;
        for _ in 0..PASSES {
            let Some(up) = orbit::radius_crossing(b.mu, el, shell, true, t).filter(|up| *up < to) else { return low + (to - t) };
            low += up - t;
            match orbit::radius_crossing(b.mu, el, shell, false, up) {
                Some(down) if down < to => t = down,
                _ => return low,
            }
        }
        low + (to - t)
    };
    let mut above = None;
    let mut t = from;
    let mut last = false;
    for left in (0..most).rev() {
        let (height, speed) = look(t)?;
        let step = match height {
            // Above the highest ground: on to where it comes down to it.
            None => match orbit::radius_crossing(b.mu, el, shell, false, t) {
                Some(down) if down < to => (down - t).max(0.0) + 1e-3,
                _ => return None,
            },
            Some(h) if h <= 0.0 => {
                let Some(mut lo) = above else { return Some(t) };
                let mut hi = t;
                for _ in 0..24 {
                    let mid = 0.5 * (lo + hi);
                    match look(mid)?.0 {
                        Some(h) if h <= 0.0 => hi = mid,
                        _ => lo = mid,
                    }
                }
                return Some(hi);
            }
            // Never less than an even share of what is left: a smaller one
            // looks closer at first, and passes over the last of it.
            Some(h) => (h / ((1.0 + RISE) * speed.max(1.0))).max(1e-3).max(low_for(t) / left.max(1) as f64),
        };
        if last {
            return None;
        }
        above = Some(t);
        t += step;
        if t >= to || left == 1 {
            t = to;
            last = true;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Directions all over the sphere, the same every time.
    fn directions(n: usize) -> impl Iterator<Item = V3> {
        (0..n).map(move |i| {
            let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
            let a = i as f64 * 2.399963;
            let r = (1.0 - z * z).sqrt();
            V3::new(r * a.cos(), r * a.sin(), z)
        })
    }

    fn terrains() -> Vec<Arc<Terrain>> {
        nova_terrain::recipe::all().into_iter().map(|p| Arc::new(Terrain::new(p, Vec::new()))).collect()
    }

    /// The server's lattice and the crate's patches are the same division
    /// of the sphere, by the same keys.
    #[test]
    fn a_patch_is_the_lattices_quad() {
        let lattice = QuadLattice::cube(13);
        for d in directions(5000) {
            let q = quad_of(&lattice, d).unwrap();
            assert_eq!(patch_key(q), PatchKey::containing([d.x, d.y, d.z], 13), "at {d:?}");
        }
    }

    /// What is collided with is what is drawn: each vertex of the crate's
    /// own patch, or the sea's surface over it; whatever the workers.
    #[test]
    fn a_mesh_has_the_drawn_patchs_vertices() {
        for t in terrains() {
            let p = t.planet().clone();
            let m = MadeGround::new(t.clone());
            // And where a cave is open to the sky the ground has its hole.
            let open = t.volumes().iter().map(|v| V3::from_array(v.opening));
            let keys: Vec<QuadKey> = directions(3).chain(open).map(|d| quad_of(&m.lattice, d).unwrap()).collect();
            let meshes = m.meshes(&keys, &Pool::new(1));
            assert_eq!(meshes, m.meshes(&keys, &Pool::new(5)));
            for (k, (vertices, triangles)) in keys.iter().zip(&meshes) {
                let drawn = t.patch(patch_key(*k));
                assert_eq!(triangles, &drawn.triangles);
                assert_eq!(vertices.len(), drawn.positions.len());
                for (v, d) in vertices.iter().zip(&drawn.positions) {
                    let d = V3::from_array(drawn.centre) + V3::new(d[0] as f64, d[1] as f64, d[2] as f64);
                    if p.sea.is_some() && d.length() < p.radius_m {
                        assert!((v.length() - p.radius_m).abs() < 1e-6);
                    } else {
                        assert_eq!(*v, d);
                    }
                }
            }
        }
    }

    /// A patch whose making panicked is there with no ground, on any number
    /// of workers, ordered or made in the tick: it is not made again while
    /// it is held, and the others are as they would have been.
    #[test]
    fn a_patch_that_cannot_be_made_is_bare() {
        let t = terrains().remove(0);
        let d = V3::new(0.6, 0.5, 0.3).normalize();
        let at = d * (t.planet().radius_m + surface_height(&t, d) + 5.0);
        let needs = [Needs { vessel: 1, sweep: Sweep { at, velocity: V3::ZERO, bound_m: 30.0, accel: 0.0 }, entering: true }];
        for workers in [1, 4] {
            let pool = Pool::new(workers);
            let mut m = MadeGround::new(t.clone());
            let want = m.plan(&needs, &pool).make;
            assert!(want.len() > 1 && want.len() < ENTRY_PATCHES, "{} patches", want.len());
            m.ordered.insert(want[0], (0, pool.start(|| panic!("a patch"))));
            let new: BTreeMap<QuadKey, bool> = m.tick(&needs, 0, &pool).new.into_iter().map(|(k, mesh)| (k, mesh.is_some())).collect();
            assert_eq!(new, want.iter().map(|k| (*k, *k != want[0])).collect(), "{workers} workers");
            m.held.extend(new.keys().map(|k| (*k, 0)));
            assert!(m.tick(&needs, 1, &pool).new.is_empty(), "nothing is made again");
        }
        let all: Vec<QuadKey> = directions(5).map(|d| quad_of(&QuadLattice::cube(13), d).unwrap()).collect();
        let made = or_bare(&t, &all, |quads| {
            assert!(!quads.contains(&all[2]), "this one cannot be made");
            ground_meshes(&t, quads, &Pool::new(4))
        });
        assert_eq!(made.iter().map(Option::is_some).collect::<Vec<_>>(), [true, true, false, true, true]);
    }

    /// Nor is a cave whose making panicked made again.
    #[test]
    fn a_cave_that_cannot_be_made_is_not_made_again() {
        let t = terrains().into_iter().find(|t| !t.volumes().is_empty()).expect("a planet with a cave");
        let mut m = MadeGround::new(t.clone());
        m.caves[0].mesh = CaveMesh::Making(Pool::new(1).start_long(|| panic!("a cave")));
        m.finish_caves_near(m.caves[0].centre);
        assert!(matches!(m.caves[0].mesh, CaveMesh::Made(None)) && !m.awaits_caves());
    }

    /// What is in a cave's air is not under the ground, and what is in the
    /// rock round it is, by all of its depth.
    #[test]
    fn a_cave_is_not_under_the_ground() {
        let mut open = 0;
        for t in terrains() {
            for v in t.volumes() {
                let (up, r) = (V3::from_array(v.opening), t.planet().radius_m);
                let along = up.cross(V3::Z).normalize();
                let deep = |p: V3| r + surface_height(&t, p.normalize()) - p.length();
                for i in -60..=60 {
                    for j in 0..30 {
                        let p = V3::from_array(v.centre) + along * (i as f64 * 4.0) + up * (j as f64 * 4.0 - 60.0);
                        let (is, depth) = (t.is_open(p.to_array(), 0.0), depth_under(&t, p));
                        open += (is && deep(p) > 1.0) as u32;
                        assert!(!is || depth == 0.0, "{depth} m under the ground in the air");
                        if !t.is_open(p.to_array(), CAVE_MARGIN_M) {
                            assert!((depth - deep(p)).abs() < 1e-6 && depth > 0.0, "{depth} m, not {}", deep(p));
                        }
                    }
                }
                // Just under the plain, far from any cave, is under it.
                let beside = (up * r + along * 5_000.0).normalize();
                assert!((depth_under(&t, beside * (r + surface_height(&t, beside) - 0.2)) - 0.2).abs() < 1e-6);
            }
        }
        assert!(open > 100, "{open} places in a cave");
    }

    /// What went through a cave's wall is in the rock from the first
    /// centimetres, though what is merely found there has a margin.
    #[test]
    fn what_crosses_a_caves_rock_is_in_it() {
        let mut walls = 0;
        for t in terrains() {
            for v in t.volumes() {
                let up = V3::from_array(v.opening);
                let along = up.cross(V3::Z).normalize();
                let across = up.cross(along);
                // Out from inside the cave, away from its opening, every way.
                let centre = (-60..=60).map(|i| V3::from_array(v.centre) + along * (i as f64 * 4.0)).filter(|p| t.is_in_volume(p.to_array(), 0.0));
                for c in centre {
                    for way in [across, -across, -up] {
                        let Some(wall) = (0..4000).map(|i| c + way * (i as f64 * 0.02)).find(|p| !t.is_open(p.to_array(), 0.0)) else { continue };
                        assert!(depth_crossed(&t, wall + way * 0.05) > 0.0);
                        assert_eq!(depth_under(&t, wall + way * 0.05), 0.0);
                        assert_eq!(depth_crossed(&t, wall - way * 0.05), 0.0);
                        walls += 1;
                    }
                }
            }
        }
        assert!(walls > 20, "{walls} walls");
    }

    /// Every patch a vessel can reach over the horizon is made or it is
    /// told to wait: at any speed, slope and place, over a cube's corner
    /// too, however many ticks it takes.
    #[test]
    fn what_a_vessel_can_reach_is_made_or_it_waits() {
        let pool = Pool::new(0);
        for t in terrains() {
            let radius = t.planet().radius_m;
            let corner = V3::new(1.0, 1.0, 1.0).normalize();
            for (i, d) in directions(6).chain([corner]).enumerate() {
                let speed = [0.0, 30.0, 400.0, 2500.0][i % 4];
                let up = d * (radius + surface_height(&t, d) + 20.0);
                let along = d.cross(V3::new(0.3, 0.5, 0.8)).normalize();
                let sweep = Sweep { at: up, velocity: (along - d * 0.05 * (i % 3) as f64) * speed, bound_m: 12.0, accel: 25.0 };
                let mut m = MadeGround::new(t.clone());
                let mut ticks = 0;
                loop {
                    let plan = m.plan(&[Needs { vessel: 1, sweep, entering: false }], &pool);
                    assert!(plan.make.len() <= LATE_PATCHES, "{} patches in a tick", plan.make.len());
                    assert!(plan.order.len() <= AHEAD_PATCHES);
                    m.held.extend(plan.make.iter().map(|k| (*k, 0)));
                    ticks += 1;
                    if plan.lacking.is_empty() {
                        break;
                    }
                    assert!(!plan.make.is_empty() && ticks < 200, "it gets somewhere");
                }
                // Wherever it may be, its lowest point below the ground's
                // top: the patch is held.
                for s in 0..=40 {
                    let at = sweep.at + sweep.velocity * (crate::ground::HORIZON_S * s as f64 / 40.0);
                    let widen = sweep.reach(crate::ground::HORIZON_S * s as f64 / 40.0);
                    for a in 0..12 {
                        let out = (along * (a as f64 * 0.5236).cos() + d.cross(along) * (a as f64 * 0.5236).sin()) * widen;
                        let dir = (at + out).normalize();
                        let height = at.length() - radius - surface_height(&t, dir);
                        if height.abs() < widen + 50.0 {
                            assert!(m.held.contains_key(&quad_of(&m.lattice, dir).unwrap()), "{}: {speed} m/s, {height} m up at step {s}", t.planet().name);
                        }
                    }
                }
            }
        }
    }

    /// [`RISE`] holds with room to spare on the planets there are.
    #[test]
    fn ground_keeps_near_its_patchs_centre() {
        for t in terrains() {
            let radius = t.planet().radius_m;
            let level = t.planet().max_level;
            let half = quad_side(level.into()) * radius * std::f64::consts::FRAC_1_SQRT_2;
            for d in directions(300) {
                let k = PatchKey::containing([d.x, d.y, d.z], level);
                let c = t.height(k.centre());
                for i in (0..=CELLS as i64).step_by(8) {
                    for j in (0..=CELLS as i64).step_by(8) {
                        let h = t.height(k.direction(i, j));
                        assert!((h - c).abs() < RISE * half, "{}: {k:?} has {h} m and {c} m", t.planet().name);
                    }
                }
            }
        }
    }
}
