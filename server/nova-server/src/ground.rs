//! The ground the server's physics knows (architecture §5.10, D33; design
//! `docs/superpowers/specs/2026-12-17-server-physics-design.md` §5.8):
//! which of each body's quads it holds, what it must ask KSP for next, and
//! the checks on what a peer sends.
//!
//! The ground is KSP's own: the quads of its PQS at the body's finest
//! subdivision, the triangles stock draws and collides with. They are a
//! fixed lattice ([`nova_sim::QuadLattice`]; a quad is a [`QuadKey`]), so a
//! quad is asked for once and kept, whatever the camera does, while any
//! vessel needs it; the quads kept are part of the world
//! ([`crate::world::World::terrain`]) and saved with it. Each launch site's
//! pad, as the server stands it in until KSP sends the site's scenery, is
//! ground over its square; scenery KSP sends is not ground.
//!
//! What a vessel needs is its bounds swept along its velocity over the
//! ground for a horizon, widened by its greatest acceleration: the quads
//! under that sweep, unless it stays above the body's highest ground (KSP's
//! report, `nova_sim::Surface`). The server asks for the quads under the
//! sweep over twice the horizon, so that what it needs has arrived before
//! it needs it, and holds a vessel whose sweep over one horizon reaches a
//! quad it does not have. A request not answered in [`ASK_TIMEOUT_STEPS`]
//! is dropped, and asked again if still needed. A quad is let go when no
//! vessel's sweep over twice the horizon, widened by [`KEEP_MARGIN_M`],
//! covers it.
//!
//! On a body with an ocean the sea is at its radius: the ground is the
//! higher of the quads and the sea (a vertex under it is raised to it).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use nova_physics::{Q, V3};
use nova_sim::QuadLattice;

/// How far ahead the server must know the ground, s: the round trip to the
/// client plus a margin (0.5 s for a client on the same machine).
pub const HORIZON_S: f64 = 0.5;
/// The ground is asked for over this many horizons ahead.
pub const ASK_AHEAD: f64 = 2.0;
/// A request not answered in this many physics steps (2 s) is dropped.
pub const ASK_TIMEOUT_STEPS: u64 = 100;
/// Ground within this of sea level, on a body with an ocean, is the sea,
/// m: a vessel resting on it is splashed. (A facet between vertices raised
/// to the sea lies below the sphere by its sagitta, 5 mm for Kerbin's
/// 150 m facets.)
pub const SEA_TOUCH_M: f64 = 0.01;
/// A quad is kept while it is within this of a vessel's need, m along the
/// surface: a vessel moving about on the ground does not let go of a quad
/// and ask for it again.
pub const KEEP_MARGIN_M: f64 = 500.0;
/// Limits on what a peer sends (`nova_control.proto`, TerrainQuads and
/// Scenery).
pub const MAX_QUAD_VERTICES: usize = 4096;
pub const MAX_QUAD_TRIANGLES: usize = 2 * MAX_QUAD_VERTICES;
pub const MAX_HEIGHT_M: f64 = 100_000.0;
pub const MAX_SCENERY_VERTICES: usize = 1 << 20;
pub const MAX_SCENERY_TRIANGLES: usize = 1 << 21;
/// The deepest lattice the server takes (KSP's deepest is 12).
pub const MAX_LEVEL: u32 = 20;
/// The most quads one request asks for: a wider need is asked for in
/// several.
pub const MAX_ASK_QUADS: usize = 64;
/// No coordinate of scenery is farther from its body's centre than this, m.
const MAX_COORDINATE_M: f64 = 1.0e9;

/// One quad of a body's lattice (`nova_control.proto`, QuadKey).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct QuadKey {
    pub face: u32,
    pub level: u32,
    pub x: u32,
    pub y: u32,
}

/// A quad's mesh as KSP sent it: its vertices, body-fixed, metres, and its
/// triangles. Shared, so that a world and its copies hold one.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainQuad {
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

fn v3(a: [f64; 3]) -> V3 {
    V3::new(a[0], a[1], a[2])
}

fn finite_within(v: [f64; 3], limit: f64) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= limit)
}

/// The side of a quad of `level` on the lattice's cube (half-side 1).
pub fn quad_side(level: u32) -> f64 {
    2.0 / (1u64 << level) as f64
}

/// The point on the lattice's cube at (u, v) of face `face`, u and v from
/// −1 to 1.
fn on_face(lattice: &QuadLattice, face: usize, u: f64, v: f64) -> V3 {
    let f = &lattice.faces[face];
    v3(f.centre) + v3(f.axis_x) * u + v3(f.axis_z) * v
}

/// The centre of a quad on the lattice's cube.
pub fn quad_centre(lattice: &QuadLattice, key: QuadKey) -> V3 {
    let side = quad_side(key.level);
    on_face(lattice, key.face as usize % 6, -1.0 + (key.x as f64 + 0.5) * side, -1.0 + (key.y as f64 + 0.5) * side)
}

/// The direction (unit, body-fixed) of vertex (i, j) of a quad of `n` by
/// `n` vertices, as stock lays them (PQS.CreateCache: vertex `j·n + i` at
/// (½ − i/(n−1), ½ − j/(n−1)) of the quad's side along its face's x and z).
pub fn quad_vertex_direction(lattice: &QuadLattice, key: QuadKey, n: usize, i: usize, j: usize) -> V3 {
    let f = &lattice.faces[key.face as usize % 6];
    let side = quad_side(key.level);
    let step = 1.0 / (n.max(2) - 1) as f64;
    let at = quad_centre(lattice, key) + v3(f.axis_x) * ((0.5 - i as f64 * step) * side) + v3(f.axis_z) * ((0.5 - j as f64 * step) * side);
    at.normalize_or_zero()
}

/// Stock's triangulation of a quad of `n` by `n` vertices
/// (PQS.CreateIndexCache, with no edge stitched to a coarser neighbour):
/// two triangles a cell.
pub fn stock_triangles(n: usize) -> Vec<[u32; 3]> {
    let n = n as u32;
    let mut t = Vec::new();
    for row in 0..n.saturating_sub(1) {
        for col in 0..n - 1 {
            let v = row * n + col;
            t.push([v, v + n, v + 1]);
            t.push([v + 1, v + n, v + n + 1]);
        }
    }
    t
}

/// The quad of the lattice's finest level a direction (body-fixed) is in.
pub fn quad_of(lattice: &QuadLattice, dir: V3) -> Option<QuadKey> {
    let (face, along) = (0..6)
        .map(|f| (f, dir.dot(v3(lattice.faces[f].centre))))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    if !(along > 0.0) {
        return None;
    }
    let on = dir / along;
    let f = &lattice.faces[face];
    let (u, v) = (on.dot(v3(f.axis_x)), on.dot(v3(f.axis_z)));
    let level = lattice.max_level;
    let cells = (1u64 << level) as f64;
    let cell = |c: f64| ((c + 1.0) / 2.0 * cells).floor().clamp(0.0, cells - 1.0) as u32;
    (u.is_finite() && v.is_finite()).then(|| QuadKey { face: face as u32, level, x: cell(u), y: cell(v) })
}

/// The most samples `quads_under` takes from the middle of a disc to its
/// edge: a wider disc is sampled coarser (and says so in the log).
pub const SAMPLE_CAP: f64 = 512.0;

/// Every quad of the lattice's finest level that has a point within the
/// disc (and a few beyond it): the disc is sampled on a grid a quarter of
/// the narrowest quad's width apart, reaching that far beyond its edge.
pub fn quads_under(lattice: &QuadLattice, disc: &Disc, body_radius: f64) -> BTreeSet<QuadKey> {
    let mut out = BTreeSet::new();
    let centre = disc.centre.normalize_or_zero();
    if centre == V3::ZERO || !(disc.radius_m.is_finite() && body_radius > 0.0) || lattice.max_level > MAX_LEVEL {
        return out;
    }
    // A quad is narrowest at the cube's corners: its side over 3 of the
    // body's radius.
    let step = quad_side(lattice.max_level) * body_radius / 12.0;
    let reach = disc.radius_m.max(0.0) + step;
    let east = V3::Z.cross(centre).try_normalize().unwrap_or(V3::X);
    let north = centre.cross(east);
    let wanted = (reach / step).ceil();
    if wanted > SAMPLE_CAP {
        log::warn!(target: "physics", "the ground under a disc of {:.0} m is sampled {SAMPLE_CAP} a side, not {wanted}: quads narrower than {:.0} m may be missed", disc.radius_m, 2.0 * reach / SAMPLE_CAP);
    }
    let n = wanted.min(SAMPLE_CAP) as i64;
    let step = if n > 0 { reach / n as f64 } else { step };
    for a in -n..=n {
        for b in -n..=n {
            let (e, m) = (a as f64 * step, b as f64 * step);
            if e * e + m * m > reach * reach + 1e-9 {
                continue;
            }
            // Along the surface: the tangent plane's point is pushed onto
            // the sphere by direction, which is near enough for a margin.
            let dir = (centre * body_radius + east * e + north * m).normalize_or_zero();
            if let Some(k) = quad_of(lattice, dir) {
                out.insert(k);
            }
        }
    }
    out
}

/// Why a peer's ground was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// A body or site the server does not know.
    Unknown(String),
    /// Not a quad of the lattice, or not a mesh.
    Invalid(String),
    /// An answer to a request the server no longer has (it expired, or a
    /// new client or timeline let it go): nothing is kept. Not a fault.
    Superseded(String),
}

/// A quad as KSP sends it (`TerrainQuad`), before the checks.
#[derive(Clone, Debug)]
pub struct QuadIn {
    pub key: Option<QuadKey>,
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<u32>,
}

/// The checks on a quad (`nova_control.proto`, TerrainQuads) of a body of
/// `body_radius` whose lattice is `lattice`.
pub fn check_quad(lattice: &QuadLattice, body_radius: f64, q: &QuadIn) -> Result<(QuadKey, TerrainQuad), Refusal> {
    let bad = |why: String| Err(Refusal::Invalid(format!("the terrain quad is not one of the body's: {why}")));
    let Some(key) = q.key else { return bad("it has no key".into()) };
    if key.face >= 6 || key.level != lattice.max_level || key.level > MAX_LEVEL || u64::from(key.x) >= 1u64 << key.level || u64::from(key.y) >= 1u64 << key.level {
        return bad(format!("{key:?} is not of the finest level, {}", lattice.max_level));
    }
    if !(3..=MAX_QUAD_VERTICES).contains(&q.vertices.len()) {
        return bad(format!("{} vertices (3 to {MAX_QUAD_VERTICES})", q.vertices.len()));
    }
    if q.triangles.is_empty() || q.triangles.len() % 3 != 0 {
        return bad(format!("{} indices, not whole triangles", q.triangles.len()));
    }
    if q.triangles.len() / 3 > MAX_QUAD_TRIANGLES {
        return bad(format!("{} triangles (at most {MAX_QUAD_TRIANGLES})", q.triangles.len() / 3));
    }
    if let Some(i) = q.triangles.iter().find(|&&i| i as usize >= q.vertices.len()) {
        return bad(format!("index {i} of {} vertices", q.vertices.len()));
    }
    if let Some(v) = q.vertices.iter().find(|v| {
        let p = v3(**v);
        !(p.is_finite() && (p.length() - body_radius).abs() <= MAX_HEIGHT_M)
    }) {
        return bad(format!("a vertex at {v:?}"));
    }
    // Where it lies: the middle of its vertices is under the quad.
    let middle = q.vertices.iter().map(|v| v3(*v)).sum::<V3>() / q.vertices.len() as f64;
    if quad_of(lattice, middle.normalize_or_zero()) != Some(key) {
        return bad(format!("{key:?} is sent where the lattice has another quad"));
    }
    Ok((key, TerrainQuad { vertices: q.vertices.clone(), triangles: q.triangles.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect() }))
}

/// A quad's mesh as the physics takes it: on a body with an ocean every
/// vertex under the sea (`sea_radius` from the centre) raised to it.
pub fn ground_mesh(quad: &TerrainQuad, sea_radius: Option<f64>) -> (Vec<V3>, Vec<[u32; 3]>) {
    let vertices = quad
        .vertices
        .iter()
        .map(|v| {
            let p = v3(*v);
            match sea_radius {
                Some(r) if p.length() < r => p.normalize_or_zero() * r,
                _ => p,
            }
        })
        .collect();
    (vertices, quad.triangles.clone())
}

/// The height above `body_radius` of the ground `quad` gives, or of the sea
/// over it (`sea`), in a body-fixed direction it lies under: where the line
/// from the body's centre meets its mesh. `None` if it lies nowhere there.
pub fn quad_height(quad: &TerrainQuad, body_radius: f64, sea: bool, dir: V3) -> Option<f64> {
    /// Quads are drawn centimetres off the lattice (single precision), so a
    /// direction the lattice puts in a quad can be that far beyond its
    /// mesh: the triangle it is nearest to is taken, if it is not beyond it
    /// by more than this share of its size.
    const BEYOND: f64 = 0.01;
    let (vertices, triangles) = ground_mesh(quad, sea.then_some(body_radius));
    triangles
        .iter()
        .filter_map(|t| {
            let [a, b, c] = t.map(|i| vertices.get(i as usize).copied());
            let (a, b, c) = (a?, b?, c?);
            // `dir` as a sum of the corners; the weights' sum is one over
            // the distance.
            let weights = [dir.dot(b.cross(c)), dir.dot(c.cross(a)), dir.dot(a.cross(b))].map(|w| w / a.dot(b.cross(c)));
            let sum: f64 = weights.iter().sum();
            let least = weights.iter().map(|w| w / sum).fold(f64::INFINITY, f64::min);
            (sum > 0.0 && sum.is_finite() && least >= -BEYOND).then_some((least, 1.0 / sum - body_radius))
        })
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .map(|(_, height)| height)
}

/// A disc of a body's surface: every point within `radius_m`, along the
/// surface, of the point under `centre` (a unit vector, body-fixed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Disc {
    pub body: u32,
    pub centre: V3,
    pub radius_m: f64,
}

impl Disc {
    /// Distance along the surface (at `body_radius`) between the points
    /// under two unit vectors.
    fn apart(a: V3, b: V3, body_radius: f64) -> f64 {
        body_radius * a.cross(b).length().atan2(a.dot(b))
    }

    /// Whether `other` lies wholly within this disc.
    pub fn holds(&self, other: &Disc, body_radius: f64) -> bool {
        self.body == other.body && Disc::apart(self.centre, other.centre, body_radius) + other.radius_m <= self.radius_m
    }

    /// How far `point` (unit, body-fixed) is beyond the disc's edge, m (0
    /// within it).
    pub fn beyond(&self, point: V3, body_radius: f64) -> f64 {
        (Disc::apart(self.centre, point, body_radius) - self.radius_m).max(0.0)
    }
}

/// A request for terrain the server has sent and not had answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub request_id: u32,
    pub body: u32,
    pub quads: BTreeSet<QuadKey>,
    /// The physics step it was asked at.
    pub asked_at: u64,
}

/// The checks on scenery (`nova_control.proto`, Scenery): vertices
/// body-fixed, metres, and indices three to a triangle.
pub fn check_scenery(vertices: &[[f64; 3]], triangles: &[u32]) -> Result<(Vec<V3>, Vec<[u32; 3]>), Refusal> {
    let bad = |why: String| Err(Refusal::Invalid(format!("the scenery is not a mesh: {why}")));
    if vertices.len() > MAX_SCENERY_VERTICES || triangles.len() / 3 > MAX_SCENERY_TRIANGLES {
        return bad(format!("{} vertices and {} triangles (at most {MAX_SCENERY_VERTICES} and {MAX_SCENERY_TRIANGLES})", vertices.len(), triangles.len() / 3));
    }
    if triangles.is_empty() || triangles.len() % 3 != 0 {
        return bad(format!("{} indices, not whole triangles", triangles.len()));
    }
    if let Some(i) = triangles.iter().find(|&&i| i as usize >= vertices.len()) {
        return bad(format!("index {i} of {} vertices", vertices.len()));
    }
    if !vertices.iter().all(|v| finite_within(*v, MAX_COORDINATE_M)) {
        return bad("a vertex that is not a point".into());
    }
    Ok((vertices.iter().map(|v| V3::new(v[0], v[1], v[2])).collect(), triangles.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect()))
}

/// What a vessel needs of the ground over `horizon_s` (see the module):
/// `position` and `velocity` its root's, world (body-centred, inertial),
/// `bound_m` the radius about its root that holds its colliders, `accel`
/// its greatest acceleration, m/s². `turn` and `spin` are the body's
/// rotation now (body-fixed to inertial) and its angular velocity;
/// `highest_m` how high its ground reaches above `body_radius`. `None`:
/// the sweep stays above that.
#[allow(clippy::too_many_arguments)]
pub fn need(body: u32, body_radius: f64, highest_m: f64, turn: Q, spin: V3, position: V3, velocity: V3, bound_m: f64, accel: f64, horizon_s: f64) -> Option<Disc> {
    let back = turn.inverse();
    let p0 = back * position;
    let over_ground = back * (velocity - spin.cross(position));
    let p1 = p0 + over_ground * horizon_s;
    let widen = bound_m + 0.5 * accel * horizon_s * horizon_s;
    if !(p0.is_finite() && p1.is_finite() && widen.is_finite()) {
        return None;
    }
    let lowest = p0.length().min(p1.length()) - widen - body_radius;
    if lowest > highest_m.max(0.0) {
        return None;
    }
    let centre = ((p0 + p1) * 0.5).normalize_or_zero();
    if centre == V3::ZERO {
        return None;
    }
    Some(Disc { body, centre, radius_m: (p1 - p0).length() * 0.5 + widen })
}

/// The ground the server knows and has asked for, over every body: the
/// physics' side of it (which quads have colliders, and their ids); what
/// the quads are is the world's.
#[derive(Default)]
pub struct Ground {
    /// Each quad held, by body, with its ground id.
    pub quads: BTreeMap<(u32, QuadKey), (u64, Arc<TerrainQuad>)>,
    /// Each launch site's scenery by (body, site): its ground id, and,
    /// for the server's own stand-in pad only, the pad.
    pub scenery: BTreeMap<(u32, String), (u64, Option<Pad>)>,
    /// Requests sent and not answered, by id.
    pub asked: BTreeMap<u32, Wanted>,
    next_request: u32,
    next_ground: u64,
    /// Counts every change to what is known or asked: a vessel refused at
    /// one generation is refused at it again.
    pub generation: u64,
}

/// The server's stand-in for a launch site's ground until KSP sends the
/// site's scenery: the disc it holds the ground over, and its mesh.
#[derive(Clone, Debug)]
pub struct Pad {
    pub stands_for: Disc,
    pub vertices: Vec<V3>,
    pub triangles: Vec<[u32; 3]>,
}

impl Ground {
    /// The ids the next request and the next collider take after these
    /// (a journal's carried state: `core/carry.rs`).
    pub fn counters(&self) -> (u32, u64) {
        (self.next_request, self.next_ground)
    }

    pub fn set_counters(&mut self, next_request: u32, next_ground: u64) {
        self.next_request = next_request;
        self.next_ground = next_ground;
    }

    pub fn next_ground_id(&mut self) -> u64 {
        self.next_ground += 1;
        self.next_ground
    }

    /// Whether the ground over `disc` is known: a stand-in pad holds it,
    /// or every quad under it is held.
    pub fn known(&self, lattice: Option<&QuadLattice>, disc: &Disc, body_radius: f64) -> bool {
        if self.scenery.values().filter_map(|(_, p)| p.as_ref()).any(|p| p.stands_for.holds(disc, body_radius)) {
            return true;
        }
        let Some(lattice) = lattice else { return false };
        quads_under(lattice, disc, body_radius).iter().all(|k| self.quads.contains_key(&(disc.body, *k)))
    }

    /// The quads under `disc` neither held nor asked for.
    pub fn lacking(&self, lattice: &QuadLattice, disc: &Disc, body_radius: f64) -> BTreeSet<QuadKey> {
        quads_under(lattice, disc, body_radius)
            .into_iter()
            .filter(|k| !self.quads.contains_key(&(disc.body, *k)) && !self.asked.values().any(|w| w.body == disc.body && w.quads.contains(k)))
            .collect()
    }

    /// Ask, at physics step `step`, for `quads` of `body`.
    pub fn ask(&mut self, body: u32, quads: BTreeSet<QuadKey>, step: u64) -> Wanted {
        self.next_request = self.next_request.wrapping_add(1).max(1);
        let w = Wanted { request_id: self.next_request, body, quads, asked_at: step };
        self.asked.insert(w.request_id, w.clone());
        self.generation += 1;
        w
    }

    /// Drop the requests not answered by physics step `step`.
    pub fn expire(&mut self, step: u64) {
        let before = self.asked.len();
        self.asked.retain(|_, w| step.saturating_sub(w.asked_at) < ASK_TIMEOUT_STEPS);
        if self.asked.len() != before {
            self.generation += 1;
        }
    }

    /// Forget every request (a new client: it never had them).
    pub fn forget_requests(&mut self) {
        if !self.asked.is_empty() {
            self.asked.clear();
            self.generation += 1;
        }
    }
}

/// Vertices a side of a stock quad (PQS.cacheSideVertCount).
pub const STOCK_SIDE: usize = 15;

/// A quad built as stock builds one (PQS.BuildQuad) on ground whose
/// distance from the body's centre along each direction is `radius_at`:
/// `STOCK_SIDE` by `STOCK_SIDE` vertices, each on the ground along its
/// lattice direction, and stock's triangles. For tests and the scripted
/// client, which stand in for KSP.
pub fn build_quad(lattice: &QuadLattice, key: QuadKey, radius_at: &dyn Fn(V3) -> f64) -> TerrainQuad {
    let n = STOCK_SIDE;
    let mut vertices = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            let d = quad_vertex_direction(lattice, key, n, i, j);
            let p = d * radius_at(d);
            vertices.push([p.x, p.y, p.z]);
        }
    }
    TerrainQuad { vertices, triangles: stock_triangles(n) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: f64 = 600_000.0;

    fn lattice() -> QuadLattice {
        QuadLattice::cube(9)
    }

    /// [`quad_height`] is the mesh's own: at a vertex the vertex's, also a
    /// little beyond the quad's edge, between vertices no higher nor lower
    /// than those around, and nothing where the quad is not. Over the sea it
    /// is the sea's.
    #[test]
    fn the_height_of_a_quad_is_its_meshs() {
        let l = lattice();
        let (n, key) = (STOCK_SIDE, QuadKey { face: 2, level: 9, x: 200, y: 311 });
        let ground = |d: V3| 900.0 * (3000.0 * d.x).sin() + 700.0 * (2500.0 * d.z).cos();
        let quad = build_quad(&l, key, &|d| R + ground(d));
        let centre = quad_centre(&l, key).normalize();
        let vertex = |i, j| quad_vertex_direction(&l, key, n, i, j).normalize();
        for i in 0..n {
            for j in 0..n {
                let d = vertex(i, j);
                let beyond = (d + (d - centre) * 1e-5).normalize();
                for at in [d, beyond] {
                    for (sea, height) in [(false, ground(d)), (true, ground(d).max(0.0))] {
                        let h = quad_height(&quad, R, sea, at).expect("on the quad");
                        assert!((h - height).abs() < 0.1, "({i}, {j}), sea {sea}: {h} for {height}");
                    }
                }
                if i + 1 < n && j + 1 < n {
                    let corners = [vertex(i, j), vertex(i + 1, j), vertex(i, j + 1), vertex(i + 1, j + 1)];
                    let h = quad_height(&quad, R, false, corners.iter().sum::<V3>().normalize()).expect("on the quad");
                    let heights = corners.map(ground);
                    let (low, high) = (heights.iter().copied().fold(f64::MAX, f64::min), heights.iter().copied().fold(f64::MIN, f64::max));
                    assert!(h > low - 0.1 && h < high + 0.1, "{h} between {low} and {high}");
                }
            }
        }
        let next = quad_centre(&l, QuadKey { x: key.x + 1, ..key }).normalize();
        assert_eq!(quad_height(&quad, R, false, next), None, "another quad's");
        assert_eq!(quad_height(&quad, R, false, -centre), None, "the other side of the body");
    }

    /// The lattice (`nova_control.proto`, QuadLattice): every quad's centre
    /// and vertices lie in it, and a quad's edge vertices are its
    /// neighbour's, on the same face and across a face's edge.
    #[test]
    fn quads_tile_the_sphere() {
        let l = lattice();
        let n = STOCK_SIDE;
        let last = (1u32 << l.max_level) - 1;
        let keys = [
            QuadKey { face: 0, level: 9, x: 0, y: 0 },
            QuadKey { face: 2, level: 9, x: 200, y: 311 },
            QuadKey { face: 5, level: 9, x: last, y: 7 },
        ];
        for key in keys {
            let centre = quad_centre(&l, key).normalize();
            assert_eq!(quad_of(&l, centre), Some(key), "the centre of {key:?}");
            // An interior vertex is in the quad.
            let d = quad_vertex_direction(&l, key, n, 3, 9);
            assert_eq!(quad_of(&l, d), Some(key), "a vertex of {key:?}");
            // Its x neighbour on the face shares its edge: vertex (0, j) of
            // the quad at x is vertex (n−1, j) of the quad at x+1 (stock's
            // vertices run against the face's axes).
            if key.x < last {
                let next = QuadKey { x: key.x + 1, ..key };
                for j in 0..n {
                    let a = quad_vertex_direction(&l, key, n, 0, j);
                    let b = quad_vertex_direction(&l, next, n, n - 1, j);
                    assert!((a - b).length() < 1e-12, "{key:?} and {next:?} share their edge");
                }
            }
        }
        // Across faces: the directions on either side of a face's edge are
        // in two quads, each on its face.
        let edge = V3::new(1.0, 1.0, 0.3).normalize();
        let a = quad_of(&l, (edge + V3::new(1e-6, 0.0, 0.0)).normalize()).unwrap();
        let b = quad_of(&l, (edge + V3::new(0.0, 1e-6, 0.0)).normalize()).unwrap();
        assert_ne!(a.face, b.face);
    }

    /// Stock's triangulation covers each cell of a quad with two triangles
    /// and every triangle of it is wound the same way.
    #[test]
    fn stock_triangulation_covers_each_cell_once() {
        let n = STOCK_SIDE;
        let t = stock_triangles(n);
        assert_eq!(t.len(), 2 * (n - 1) * (n - 1));
        let l = lattice();
        let key = QuadKey { face: 1, level: 9, x: 40, y: 99 };
        let q = build_quad(&l, key, &|_| R);
        let normals: Vec<f64> = t
            .iter()
            .map(|[a, b, c]| {
                let (a, b, c) = (v3(q.vertices[*a as usize]), v3(q.vertices[*b as usize]), v3(q.vertices[*c as usize]));
                (b - a).cross(c - a).dot(a + b + c)
            })
            .collect();
        assert!(normals.iter().all(|x| x.signum() == normals[0].signum() && *x != 0.0), "one winding");
        // Each vertex pair of a cell's diagonal is shared by exactly two
        // triangles; the quad's area is its cells'.
        let area: f64 = t
            .iter()
            .map(|[a, b, c]| {
                let (a, b, c) = (v3(q.vertices[*a as usize]), v3(q.vertices[*b as usize]), v3(q.vertices[*c as usize]));
                (b - a).cross(c - a).length() / 2.0
            })
            .sum();
        let corners = [0, n - 1, n * n - 1, n * (n - 1)].map(|i| v3(q.vertices[i]));
        let whole = ((corners[1] - corners[0]).cross(corners[3] - corners[0]).length() + (corners[1] - corners[2]).cross(corners[3] - corners[2]).length()) / 2.0;
        assert!((area - whole).abs() / whole < 1e-3, "{area} against {whole}");
    }

    /// Every point of a disc is in a quad `quads_under` lists, on a face and
    /// across a face's corner.
    #[test]
    fn the_quads_under_a_disc_cover_it() {
        let l = lattice();
        for (centre, radius) in [(V3::new(0.3, -0.2, 1.0), 300.0), (V3::new(1.0, 1.0, 1.0), 4000.0), (V3::new(1.0, 0.0, 0.0), 10.0)] {
            let centre = centre.normalize();
            let disc = Disc { body: 1, centre, radius_m: radius };
            let quads = quads_under(&l, &disc, R);
            let east = V3::Z.cross(centre).normalize();
            let north = centre.cross(east);
            for k in 0..2000 {
                let a = k as f64 * 2.399963;
                let r = radius * ((k as f64 + 0.5) / 2000.0).sqrt();
                let d = (centre * R + east * (r * a.cos()) + north * (r * a.sin())).normalize();
                let q = quad_of(&l, d).unwrap();
                assert!(quads.contains(&q), "{q:?} of a point of the disc about {centre:?}, {radius} m");
            }
        }
    }

    /// Nothing a peer sends may panic the server: a quad that is not of the
    /// lattice, not a mesh, or not numbers is refused.
    #[test]
    fn a_bad_quad_is_refused() {
        let l = lattice();
        let key = QuadKey { face: 3, level: 9, x: 17, y: 401 };
        let good = build_quad(&l, key, &|_| R + 100.0);
        let quad_in = |key: Option<QuadKey>, vertices: Vec<[f64; 3]>, triangles: Vec<u32>| QuadIn { key, vertices, triangles };
        let tris: Vec<u32> = good.triangles.iter().flatten().copied().collect();
        assert!(check_quad(&l, R, &quad_in(Some(key), good.vertices.clone(), tris.clone())).is_ok());
        let mut nan = good.vertices.clone();
        nan[7][1] = f64::NAN;
        let mut far = good.vertices.clone();
        far[3] = [R * 3.0, 0.0, 0.0];
        let cases: Vec<(&str, QuadIn)> = vec![
            ("no key", quad_in(None, good.vertices.clone(), tris.clone())),
            ("face 6", quad_in(Some(QuadKey { face: 6, ..key }), good.vertices.clone(), tris.clone())),
            ("a coarser level", quad_in(Some(QuadKey { level: 8, ..key }), good.vertices.clone(), tris.clone())),
            ("x past the face", quad_in(Some(QuadKey { x: 512, ..key }), good.vertices.clone(), tris.clone())),
            ("another quad's place", quad_in(Some(QuadKey { x: 18, ..key }), good.vertices.clone(), tris.clone())),
            ("a NaN vertex", quad_in(Some(key), nan, tris.clone())),
            ("a vertex far off", quad_in(Some(key), far, tris.clone())),
            ("an index past the vertices", quad_in(Some(key), good.vertices.clone(), [tris.clone(), vec![0, 1, 225]].concat())),
            ("not whole triangles", quad_in(Some(key), good.vertices.clone(), tris[..4].to_vec())),
            ("no triangles", quad_in(Some(key), good.vertices.clone(), vec![])),
            ("too few vertices", quad_in(Some(key), good.vertices[..2].to_vec(), vec![0, 1, 0])),
            ("too many triangles", quad_in(Some(key), good.vertices.clone(), [0u32, 1, 2].repeat(MAX_QUAD_TRIANGLES + 1))),
        ];
        for (what, q) in cases {
            assert!(matches!(check_quad(&l, R, &q), Err(Refusal::Invalid(_))), "{what} is refused");
        }
    }

    /// The sea: a vertex under it is raised to it; one above it is not.
    #[test]
    fn the_sea_raises_what_is_under_it() {
        let l = lattice();
        let key = QuadKey { face: 0, level: 9, x: 256, y: 256 };
        let q = build_quad(&l, key, &|d| R + if d.y > 0.0 { 20.0 } else { -50.0 });
        let (v, _) = ground_mesh(&q, Some(R));
        for (raw, got) in q.vertices.iter().zip(&v) {
            let r = v3(*raw).length();
            assert!((got.length() - r.max(R)).abs() < 1e-6);
        }
    }
}
