//! The ground the server's physics knows (architecture §5.10, D33; design
//! `docs/superpowers/specs/2026-12-17-server-physics-design.md` §5.8):
//! which parts of each body's surface it has from KSP, what it must ask for
//! next, and the checks on what a peer sends.
//!
//! The ground is known over discs of a body's surface: each terrain patch
//! over the disc it was asked for (or, unasked, the disc its grid holds),
//! and the server's stand-in pad over its square. Scenery KSP sends is not
//! ground: the terrain under and around it comes as patches.
//!
//! What a vessel needs is its bounds swept along its velocity over the
//! ground for a horizon, widened by its greatest acceleration: a disc of
//! the surface under that sweep, unless the sweep stays above the body's
//! highest ground (KSP's report, `nova_sim::Surface`). The server asks for
//! that disc over twice the horizon, so that what it needs has arrived
//! before it needs it, and holds a vessel whose sweep over one horizon
//! reaches ground it does not have. A request not answered in
//! [`ASK_TIMEOUT_STEPS`] is dropped, and asked again if still needed.
//!
//! On a body with an ocean the sea is a plane at its radius: the ground of
//! a patch is the higher of its terrain and the sea.

use std::collections::BTreeMap;

use nova_physics::{Q, V3};

/// How far ahead the server must know the ground, s: the round trip to the
/// client plus a margin (0.5 s for a client on the same machine).
pub const HORIZON_S: f64 = 0.5;
/// The ground is asked for over this many horizons ahead.
pub const ASK_AHEAD: f64 = 2.0;
/// A request not answered in this many physics steps (2 s) is dropped.
pub const ASK_TIMEOUT_STEPS: u64 = 100;
/// Ground within this of sea level, on a body with an ocean, is the sea,
/// m: a vessel resting on it is splashed.
pub const SEA_TOUCH_M: f64 = 0.01;
/// A disc asked for reaches this much beyond what is needed, m, so that a
/// vessel moving on is not asking again at once.
pub const ASK_MARGIN_M: f64 = 50.0;
/// The finest spacing asked for, m (design §5.8: 1 m near a vessel), and
/// the most samples a side asked for: a wider disc is sampled coarser.
pub const NEAR_SPACING_M: f64 = 1.0;
pub const ASK_SIDE: f64 = 256.0;
/// A patch farther than this from every vessel in the physics, m along the
/// surface from its disc's edge, is let go.
pub const EVICT_M: f64 = 5_000.0;
/// Limits on what a peer sends (`nova_control.proto`, TerrainPatch and
/// Scenery).
pub const MAX_PATCH_SIDE: u32 = 1025;
pub const MAX_SPACING_M: f64 = 1000.0;
pub const MAX_HEIGHT_M: f64 = 100_000.0;
pub const MAX_SCENERY_VERTICES: usize = 1 << 20;
pub const MAX_SCENERY_TRIANGLES: usize = 1 << 21;
/// No coordinate of a patch or scenery is farther from its body's centre
/// than this, m.
const MAX_COORDINATE_M: f64 = 1.0e9;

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
    pub disc: Disc,
    /// Body-fixed, metres: the point under the disc's centre on the
    /// body's radius.
    pub centre_body_fixed: V3,
    pub spacing_m: f64,
    /// The physics step it was asked at.
    pub asked_at: u64,
}

/// A terrain patch as KSP sends it (`TerrainPatch`), body-fixed.
#[derive(Clone, Debug)]
pub struct PatchIn {
    pub request_id: u32,
    pub body: u32,
    pub origin: [f64; 3],
    pub rotation: [f64; 4],
    pub nx: u32,
    pub nz: u32,
    pub spacing_m: f64,
    pub heights: Vec<f64>,
}

/// Why a peer's ground was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// A body or site the server does not know.
    Unknown(String),
    /// Not a grid, or not a mesh.
    Invalid(String),
}

/// A patch that has passed the checks, its grid's frame a unit rotation.
#[derive(Clone, Debug)]
pub struct Grid {
    pub origin: V3,
    pub rotation: Q,
    pub nx: usize,
    pub nz: usize,
    pub spacing_m: f64,
    pub heights: Vec<f64>,
}

impl Grid {
    /// Raise every sample to the sea, a sphere of `sea_radius` about the
    /// body's centre: the ground of a body with an ocean is the higher of
    /// its terrain and the sea.
    pub fn raise_to_sea(&mut self, sea_radius: f64) {
        let up = self.rotation * V3::Y;
        for iz in 0..self.nz {
            for ix in 0..self.nx {
                let p = self.origin + self.rotation * V3::new(ix as f64 * self.spacing_m, 0.0, iz as f64 * self.spacing_m);
                // |p + h·up| = sea_radius, the root on the sea's near side:
                // h = −a + √(a² − c), written to keep its digits when a is
                // large (c = |p|² − R², as (|p| − R)(|p| + R)).
                let a = p.dot(up);
                let len = p.length();
                let c = (len - sea_radius) * (len + sea_radius);
                let disc = a * a - c;
                if !(disc >= 0.0) {
                    continue;
                }
                let root = disc.sqrt();
                let h = if a > 0.0 { -c / (a + root) } else { -a + root };
                let i = iz * self.nx + ix;
                if h.is_finite() && h > self.heights[i] {
                    self.heights[i] = h;
                }
            }
        }
    }

    /// The largest disc around the point under `centre` (unit, body-fixed)
    /// the grid holds, by its extent in its own plane; `None` if the point
    /// is off the grid. The surface's curve under a patch is a few
    /// centimetres at most, and is ignored.
    pub fn disc_around(&self, body: u32, centre: V3, body_radius: f64) -> Option<Disc> {
        let local = self.rotation.inverse() * (centre * body_radius - self.origin);
        let (wx, wz) = ((self.nx - 1) as f64 * self.spacing_m, (self.nz - 1) as f64 * self.spacing_m);
        let edge = local.x.min(wx - local.x).min(local.z).min(wz - local.z);
        (edge >= 0.0).then_some(Disc { body, centre, radius_m: edge })
    }

    /// The largest disc about the grid's centre that it holds.
    pub fn inscribed(&self, body: u32) -> Option<Disc> {
        let (wx, wz) = ((self.nx - 1) as f64 * self.spacing_m, (self.nz - 1) as f64 * self.spacing_m);
        let centre = (self.origin + self.rotation * V3::new(wx / 2.0, 0.0, wz / 2.0)).normalize_or_zero();
        (centre != V3::ZERO).then_some(Disc { body, centre, radius_m: wx.min(wz) / 2.0 })
    }
}

fn finite_within(v: [f64; 3], limit: f64) -> bool {
    v.iter().all(|x| x.is_finite() && x.abs() <= limit)
}

/// The checks on a terrain patch (`nova_control.proto`, TerrainPatch); the
/// body's existence is the caller's.
pub fn check_patch(p: &PatchIn) -> Result<Grid, Refusal> {
    let bad = |why: &str| Err(Refusal::Invalid(format!("the terrain patch is not a grid: {why}")));
    if !(2..=MAX_PATCH_SIDE).contains(&p.nx) || !(2..=MAX_PATCH_SIDE).contains(&p.nz) {
        return bad(&format!("{} by {} samples (2 to {MAX_PATCH_SIDE} a side)", p.nx, p.nz));
    }
    let (nx, nz) = (p.nx as usize, p.nz as usize);
    if p.heights.len() != nx * nz {
        return bad(&format!("{} heights for {nx} by {nz} samples", p.heights.len()));
    }
    if !(p.spacing_m.is_finite() && p.spacing_m > 0.0 && p.spacing_m <= MAX_SPACING_M) {
        return bad(&format!("a spacing of {} m (above 0, at most {MAX_SPACING_M})", p.spacing_m));
    }
    if let Some(h) = p.heights.iter().find(|h| !(h.is_finite() && h.abs() <= MAX_HEIGHT_M)) {
        return bad(&format!("a height of {h} m"));
    }
    if !finite_within(p.origin, MAX_COORDINATE_M) {
        return bad("its origin is not a point");
    }
    let q = p.rotation;
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if !(n.is_finite() && n > 1e-6) {
        return bad("its rotation is not a rotation");
    }
    Ok(Grid {
        origin: V3::new(p.origin[0], p.origin[1], p.origin[2]),
        rotation: Q::from_xyzw(q[0] / n, q[1] / n, q[2] / n, q[3] / n).normalize(),
        nx,
        nz,
        spacing_m: p.spacing_m,
        heights: p.heights.clone(),
    })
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

/// The ground the server knows and has asked for, over every body.
#[derive(Default)]
pub struct Ground {
    /// Each terrain patch by its ground id, with the disc it covers.
    pub patches: BTreeMap<u64, Disc>,
    /// The patch answering each request.
    pub by_request: BTreeMap<u32, u64>,
    /// Each launch site's scenery by (body, site): its ground id, and the
    /// disc it stands in for the ground over (the server's own pad only).
    pub scenery: BTreeMap<(u32, String), (u64, Option<Disc>)>,
    /// Requests sent and not answered, by id.
    pub asked: BTreeMap<u32, Wanted>,
    next_request: u32,
    next_ground: u64,
    /// Counts every change to what is known or asked: a vessel refused at
    /// one generation is refused at it again.
    pub generation: u64,
}

impl Ground {
    pub fn next_ground_id(&mut self) -> u64 {
        self.next_ground += 1;
        self.next_ground
    }

    /// Whether the ground over `disc` is known.
    pub fn known(&self, disc: &Disc, body_radius: f64) -> bool {
        self.patches.values().chain(self.scenery.values().filter_map(|(_, d)| d.as_ref())).any(|k| k.holds(disc, body_radius))
    }

    /// Whether the ground over `disc` has been asked for.
    pub fn asked_for(&self, disc: &Disc, body_radius: f64) -> bool {
        self.asked.values().any(|w| w.disc.holds(disc, body_radius))
    }

    /// Ask, at physics step `step`, for the ground over `need` and a
    /// margin beyond it.
    pub fn ask(&mut self, need: &Disc, body_radius: f64, step: u64) -> Wanted {
        self.next_request = self.next_request.wrapping_add(1).max(1);
        let radius_m = need.radius_m + ASK_MARGIN_M;
        let w = Wanted {
            request_id: self.next_request,
            disc: Disc { radius_m, ..*need },
            centre_body_fixed: need.centre * body_radius,
            spacing_m: (2.0 * radius_m / ASK_SIDE).max(NEAR_SPACING_M),
            asked_at: step,
        };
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
