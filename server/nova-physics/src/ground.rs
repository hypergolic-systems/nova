//! The ground a vessel can touch, and where it touches it: points between a
//! vessel's convex hulls and triangle meshes (terrain, scenery).
//!
//! Between a hull and a mesh there are four kinds of contact, and each is
//! taken from the features themselves, so its normal is that of a face or
//! of a pair of real edges and never the direction between two nearly
//! touching points, which is noise at rest:
//!
//! - a hull vertex on a triangle (what most vessels stand on; every vertex
//!   of a rim is one, so that the one a rocking vessel comes down on next is
//!   known before it touches, #228);
//! - a mesh vertex on a hull face (a spike under a flat base);
//! - a mesh edge on a hull face (a ridge under a flat base): the ends of
//!   the part of the edge that is under the face;
//! - a mesh edge across a hull edge.
//!
//! Only a mesh's convex features can be touched by a hull before the
//! triangles beside them are, so the last three are looked for only there:
//! the edges inside a flat or hollow surface are not features at all, and
//! nothing can catch on them.
//!
//! Terrain faces away from its planet's centre and its triangles are told
//! apart by what is under a point (straight down), so that every point is
//! over exactly one of them (two on their common edge). Scenery has no
//! winding to go by: a closed surface is a solid, faced outward; an open one
//! is a sheet, met from the side a hull is on.

use crate::V3;
use rapier3d_f64::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d_f64::parry::partitioning::Bvh;
use rapier3d_f64::parry::query::{Ray, RayCast};
use rapier3d_f64::parry::shape::{ConvexPolyhedron, TriMesh};
use rapier3d_f64::prelude::Pose;
use std::collections::BTreeMap;

/// How far outside a mesh edge's or vertex's own directions a hull's face
/// may face and still rest on it, rad: a face lying flat beside the edge is
/// this near to them on one side or the other. (Leaning further it is on
/// its vertices instead. A contact outside its cone by an angle throws what
/// slides over it up at that angle.)
const CONE: f64 = 1e-4;
/// The same for the direction square to two edges.
const CONE_EDGES: f64 = 1e-6;
/// Two triangles whose planes differ by less than this are one surface, rad.
const FLAT: f64 = 1e-9;
/// A point is not taken to be in scenery deeper than this, m.
const DEEPEST_M: f64 = 0.3;
/// A point this little behind a surface is on it, m.
const HAIR_M: f64 = 1e-6;
/// Two terrain meshes may leave a crack this wide between them, m (stock's
/// drawn quads beside exact ones): a point over it stands on the nearer.
const CRACK_M: f64 = 0.1;

/// No neighbour.
const NONE: u32 = u32::MAX;

struct Tri {
    p: [V3; 3],
    /// Unit normal, outward (terrain, solids) or consistent over a sheet.
    n: V3,
    piece: u32,
    edges: [u32; 3],
    corners: [u32; 3],
}

/// An edge of the mesh, its triangles, and the directions from it into
/// each, in that triangle's plane and at right angles to the edge.
struct Edge {
    p: [V3; 2],
    along: V3,
    tris: [u32; 2],
    into: [V3; 2],
    /// How far the second triangle rises above the first's plane (the sine
    /// of the bend): negative, convex; zero for an open edge.
    rise: f64,
}

struct Corner {
    p: V3,
    piece: u32,
    /// Unit directions along its edges.
    out: Vec<V3>,
}

pub(crate) struct GroundMesh {
    mesh: TriMesh,
    /// Its middle, body-fixed axes; everything in it is relative to this.
    pub centre: V3,
    aabb: Aabb,
    terrain: bool,
    tris: Vec<Tri>,
    edges: Vec<Edge>,
    corners: Vec<Corner>,
    /// Per connected part: it encloses a volume, and its triangles face out
    /// of it.
    solid: Vec<bool>,
}

impl GroundMesh {
    /// `None` for a mesh with no triangle to stand on. Every index must be
    /// in range and every vertex finite.
    pub fn new(vertices: &[V3], triangles: &[[u32; 3]], terrain: bool) -> Option<GroundMesh> {
        let centre = vertices.iter().copied().sum::<V3>() / vertices.len().max(1) as f64;
        // The same place twice is one corner: exact copies, as a modeller's
        // meshes hold them along hard edges.
        let mut at: BTreeMap<[u64; 3], u32> = BTreeMap::new();
        let mut corners: Vec<Corner> = Vec::new();
        let weld: Vec<u32> = vertices
            .iter()
            .map(|v| {
                let p = *v - centre;
                let key = [p.x + 0.0, p.y + 0.0, p.z + 0.0].map(f64::to_bits);
                *at.entry(key).or_insert_with(|| {
                    corners.push(Corner { p, piece: NONE, out: Vec::new() });
                    corners.len() as u32 - 1
                })
            })
            .collect();
        // Triangles with an area, outward from the planet if terrain.
        let mut kept: Vec<[u32; 3]> = Vec::new();
        for t in triangles {
            let mut c = t.map(|i| weld[i as usize]);
            let p = c.map(|i| corners[i as usize].p);
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            let longest = (p[1] - p[0]).length().max((p[2] - p[1]).length()).max((p[0] - p[2]).length());
            if n.length().partial_cmp(&(1e-9 * longest * longest)) != Some(std::cmp::Ordering::Greater) {
                continue;
            }
            if terrain && n.dot(centre + p[0]) < 0.0 {
                c.swap(1, 2);
            }
            kept.push(c);
        }
        if kept.is_empty() {
            return None;
        }
        // Each edge's triangles.
        let mut by_edge: BTreeMap<(u32, u32), Vec<u32>> = BTreeMap::new();
        for (i, c) in kept.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (c[k], c[(k + 1) % 3]);
                by_edge.entry((a.min(b), a.max(b))).or_default().push(i as u32);
            }
        }
        let runs = |c: &[u32; 3], a: u32, b: u32| (0..3).any(|k| c[k] == a && c[(k + 1) % 3] == b);
        let mut solid = Vec::new();
        let mut piece = vec![NONE; kept.len()];
        for first in 0..kept.len() {
            if piece[first] != NONE {
                continue;
            }
            let id = solid.len() as u32;
            piece[first] = id;
            let (mut queue, mut members, mut closed) = (vec![first], Vec::new(), true);
            while let Some(i) = queue.pop() {
                members.push(i);
                let c = kept[i];
                for k in 0..3 {
                    let (a, b) = (c[k], c[(k + 1) % 3]);
                    let shared = &by_edge[&(a.min(b), a.max(b))];
                    if shared.len() != 2 {
                        closed = false;
                        continue;
                    }
                    let j = if shared[0] as usize == i { shared[1] } else { shared[0] } as usize;
                    // Neighbours wound alike run their edge opposite ways.
                    let alike = runs(&kept[j], b, a);
                    if piece[j] == NONE {
                        piece[j] = id;
                        if !alike && !terrain {
                            kept[j].swap(1, 2);
                        }
                        queue.push(j);
                    } else if !alike {
                        closed = false;
                    }
                }
            }
            if closed && !terrain {
                let o = corners[kept[first][0] as usize].p;
                let volume: f64 = members
                    .iter()
                    .map(|&i| {
                        let p = kept[i].map(|c| corners[c as usize].p - o);
                        p[0].dot(p[1].cross(p[2]))
                    })
                    .sum();
                if volume < 0.0 {
                    for &i in &members {
                        kept[i].swap(1, 2);
                    }
                }
                closed = volume != 0.0;
            }
            solid.push(closed);
        }
        let mut tris: Vec<Tri> = kept
            .iter()
            .zip(&piece)
            .map(|(c, &piece)| {
                let p = c.map(|i| corners[i as usize].p);
                Tri { p, n: (p[1] - p[0]).cross(p[2] - p[0]).normalize(), piece, edges: [NONE; 3], corners: *c }
            })
            .collect();
        for t in &tris {
            for c in t.corners {
                corners[c as usize].piece = t.piece;
            }
        }
        let mut edges = Vec::new();
        for (&(a, b), shared) in &by_edge {
            let p = [corners[a as usize].p, corners[b as usize].p];
            let along = (p[1] - p[0]).normalize_or_zero();
            corners[a as usize].out.push(along);
            corners[b as usize].out.push(-along);
            let into = |t: u32| {
                let t = &tris[t as usize];
                let third = (0..3).find(|&k| t.corners[k] != a && t.corners[k] != b).map_or(p[0], |k| t.p[k]);
                let d = third - p[0];
                (d - along * d.dot(along)).normalize_or_zero()
            };
            // Two triangles make an edge; one, or more than two, are each
            // the end of their own surface there.
            let pairs: Vec<[u32; 2]> = if shared.len() == 2 { vec![[shared[0], shared[1]]] } else { shared.iter().map(|&t| [t, NONE]).collect() };
            let bent: Vec<_> = pairs
                .into_iter()
                .map(|pair| {
                    let first = into(pair[0]);
                    if pair[1] == NONE {
                        return (pair, [first, first], 0.0);
                    }
                    let second = into(pair[1]);
                    (pair, [first, second], tris[pair[0] as usize].n.dot(second))
                })
                .collect();
            for (pair, into, rise) in bent {
                let id = edges.len() as u32;
                edges.push(Edge { p, along, tris: pair, into, rise });
                for t in pair.into_iter().filter(|&t| t != NONE) {
                    let t = &mut tris[t as usize];
                    for k in 0..3 {
                        let (x, y) = (t.corners[k], t.corners[(k + 1) % 3]);
                        if (x.min(y), x.max(y)) == (a, b) {
                            t.edges[k] = id;
                        }
                    }
                }
            }
        }
        let mesh = TriMesh::new(corners.iter().map(|c| c.p).collect(), kept).ok()?;
        let aabb = mesh.local_aabb();
        Some(GroundMesh { mesh, centre, aabb, terrain, tris, edges, corners, solid })
    }

    /// The distance along the ray (body-fixed axes, unit direction) to the
    /// mesh.
    pub fn cast(&self, from: V3, direction: V3, max_m: f64) -> Option<f64> {
        self.mesh.cast_ray(&Pose::from_translation(self.centre), &Ray::new(from, direction), max_m, true)
    }

    fn bvh(&self) -> &Bvh {
        self.mesh.bvh()
    }

    /// Does the triangle's `k`-th edge end the surface or fall away from it,
    /// seen from `side`?
    fn ends(&self, tri: &Tri, k: usize, side: f64) -> bool {
        self.edges.get(tri.edges[k] as usize).is_none_or(|e| e.tris[1] == NONE || e.rise * side < -FLAT)
    }
}

struct Face {
    n: V3,
    /// Its middle.
    p: V3,
    /// Its edges' planes: a point on each, and the unit outward direction.
    sides: Vec<(V3, V3)>,
}

struct HullEdge {
    p: [V3; 2],
    /// The directions from it into its two faces.
    into: [V3; 2],
}

/// One convex hull of a vessel, in its body's (the root's) axes.
pub(crate) struct Hull {
    pub part: usize,
    pub points: Vec<V3>,
    faces: Vec<Face>,
    edges: Vec<HullEdge>,
    pub centre: V3,
    pub radius: f64,
    /// It is there now (a leg's hulls folded, or those of it out).
    pub on: bool,
    /// The leg it slides with (`VesselGround::legs`).
    pub leg: Option<usize>,
}

impl Hull {
    pub fn new(part: usize, shape: &ConvexPolyhedron, pose: &Pose) -> Hull {
        let points: Vec<V3> = shape.points().iter().map(|&p| pose * p).collect();
        let centre = points.iter().copied().sum::<V3>() / points.len().max(1) as f64;
        let radius = points.iter().map(|p| (*p - centre).length()).fold(0.0, f64::max);
        let faces: Vec<Face> = shape
            .faces()
            .iter()
            .map(|f| {
                let i = f.first_vertex_or_edge as usize;
                let ring: Vec<V3> = shape.vertices_adj_to_face()[i..i + f.num_vertices_or_edges as usize].iter().map(|&v| points[v as usize]).collect();
                let n = pose.rotation * f.normal;
                let middle = ring.iter().copied().sum::<V3>() / ring.len().max(1) as f64;
                let sides = (0..ring.len())
                    .filter_map(|k| {
                        let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                        let out = (b - a).cross(n).try_normalize()?;
                        Some((a, if out.dot(middle - a) > 0.0 { -out } else { out }))
                    })
                    .collect();
                Face { n, p: middle, sides }
            })
            .collect();
        let edges = shape
            .edges()
            .iter()
            .filter_map(|e| {
                let p = e.vertices.map(|v| points[v as usize]);
                let along = (p[1] - p[0]).try_normalize()?;
                // The line two triangles of one flat face meet in is no
                // edge.
                let n = [faces.get(e.faces[0] as usize)?.n, faces.get(e.faces[1] as usize)?.n];
                if n[0].cross(n[1]).length() < 1e-6 && n[0].dot(n[1]) > 0.0 {
                    return None;
                }
                let into = e.faces.map(|f| {
                    let f = faces.get(f as usize)?;
                    let d = f.n.cross(along).try_normalize()?;
                    Some(if d.dot(f.p - p[0]) < 0.0 { -d } else { d })
                });
                Some(HullEdge { p, into: [into[0]?, into[1]?] })
            })
            .collect();
        Hull { part, points, faces, edges, centre, radius, on: true, leg: None }
    }
}

/// A point where a hull touches the ground, or would within the reach
/// looked at: the hull's point stays on the side of the ground's plane its
/// normal points to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Point {
    pub part: usize,
    /// On the hull, body axes.
    pub body: V3,
    /// Out of the ground, body-fixed axes.
    pub normal: V3,
    /// Along the normal, m; negative: the hull is in the ground.
    pub gap: f64,
    /// Which two features these are: the same from substep to substep while
    /// they stay in reach.
    pub key: [u32; 5],
}

/// A pair of features close enough to meet in the step.
enum Pair {
    /// Hull vertex, mesh, triangle.
    Vertex(u32, u32, u32),
    /// Mesh, edge.
    Edge(u32, u32),
    /// Mesh, corner.
    Corner(u32, u32),
}

/// What of the ground one hull may touch in a step.
struct Near {
    hull: usize,
    pairs: Vec<Pair>,
    /// Sheets near it, by (mesh, piece), and the side of each it is on.
    side: BTreeMap<(u32, u32), f64>,
}

/// What of the ground a vessel's hulls may touch in a step: found once a
/// step, and looked at more closely at every substep.
#[derive(Default)]
pub(crate) struct Search {
    /// Body-fixed axes: every position in the search is relative to it (a
    /// planet's radius away they would lose their last digits).
    pub origin: V3,
    near: Vec<Near>,
}

/// One look at the ground, from one pose of the body.
struct Look<'a> {
    origin: V3,
    hull: &'a Hull,
    index: u32,
    near: &'a Near,
    meshes: &'a [&'a GroundMesh],
    at: &'a Pose,
    up: V3,
    reach: f64,
}

impl Search {
    pub fn is_empty(&self) -> bool {
        self.near.is_empty()
    }

    /// `at` takes body axes to body-fixed ones relative to `origin`, now;
    /// `slid` is how far a hull is from where it is drawn, body axes, and
    /// `reach` how far any of the vessel's points can come in the step.
    pub fn new(hulls: &[Hull], meshes: &[&GroundMesh], origin: V3, at: &Pose, slid: &dyn Fn(usize) -> V3, reach: f64) -> Search {
        let mut near = Vec::new();
        for (h, hull) in hulls.iter().enumerate().filter(|(_, h)| h.on) {
            let at = &slide(at, slid(h));
            let centre = at * hull.centre;
            let r = hull.radius + reach;
            let around = Aabb::new(centre - V3::splat(r), centre + V3::splat(r));
            let close: Vec<usize> = (0..meshes.len()).filter(|&m| meshes[m].aabb.intersects(&around.translated(origin - meshes[m].centre))).collect();
            if close.is_empty() {
                continue;
            }
            let points: Vec<V3> = hull.points.iter().map(|&p| at * p).collect();
            let bounds = Aabb::from_points(points.iter().copied()).loosened(reach);
            let up = (origin + centre).normalize_or_zero();
            let (mut pairs, mut side) = (Vec::new(), BTreeMap::new());
            for m in close {
                let mesh = meshes[m];
                let shift = origin - mesh.centre;
                let mut found: Vec<u32> = mesh.bvh().intersect_aabb(&bounds.translated(shift)).filter(|&t| (t as usize) < mesh.tris.len()).collect();
                found.sort_unstable();
                found.dedup();
                // The side of each sheet the hull is on: its nearest
                // triangle's.
                let mut nearest: BTreeMap<u32, (f64, f64, f64)> = BTreeMap::new();
                for &t in &found {
                    let tri = &mesh.tris[t as usize];
                    if mesh.terrain || mesh.solid[tri.piece as usize] {
                        continue;
                    }
                    let c = centre + shift;
                    let d = (c - closest(tri, c)).length();
                    let off = tri.n.dot(c - tri.p[0]);
                    let e = nearest.entry(tri.piece).or_insert((f64::INFINITY, 0.0, 1.0));
                    // On an edge shared by two, the one it faces more.
                    if d < e.0 - HAIR_M || (d < e.0 + HAIR_M && off.abs() > e.1) {
                        *e = (d, off.abs(), if off < 0.0 { -1.0 } else { 1.0 });
                    }
                }
                for (&piece, n) in &nearest {
                    side.insert((m as u32, piece), n.2);
                }
                let (mut edges, mut corners) = (Vec::new(), Vec::new());
                for &t in &found {
                    let tri = &mesh.tris[t as usize];
                    let n = tri.n * nearest.get(&tri.piece).map_or(1.0, |n| n.2);
                    let along = if mesh.terrain { up } else { n };
                    let mut any = false;
                    for (v, p) in points.iter().enumerate() {
                        let p = *p + shift;
                        let gap = n.dot(p - tri.p[0]);
                        if gap > reach {
                            continue;
                        }
                        any = true;
                        if !mesh.terrain && gap < -(DEEPEST_M + reach) {
                            continue;
                        }
                        if outside(tri, along, p) <= 1.5 * reach + CRACK_M {
                            pairs.push(Pair::Vertex(v as u32, m as u32, t));
                        }
                    }
                    if any {
                        edges.extend(tri.edges);
                        corners.extend(tri.corners);
                    }
                }
                edges.sort_unstable();
                edges.dedup();
                for e in edges.into_iter().filter(|&e| e != NONE) {
                    let edge = &mesh.edges[e as usize];
                    let s = nearest.get(&mesh.tris[edge.tris[0] as usize].piece).map_or(1.0, |n| n.2);
                    if edge.tris[1] != NONE && edge.rise * s >= -FLAT {
                        continue;
                    }
                    if (centre + shift - on_segment(edge.p, centre + shift)).length() <= r {
                        pairs.push(Pair::Edge(m as u32, e));
                    }
                }
                corners.sort_unstable();
                corners.dedup();
                for c in corners {
                    if (mesh.corners[c as usize].p - centre - shift).length() <= r {
                        pairs.push(Pair::Corner(m as u32, c));
                    }
                }
            }
            if !pairs.is_empty() {
                // Each hull vertex's triangles together, meshes in order.
                pairs.sort_by_key(|p| match *p {
                    Pair::Vertex(v, m, t) => (0, v, m, t),
                    Pair::Edge(m, e) => (1, m, e, 0),
                    Pair::Corner(m, c) => (2, m, c, 0),
                });
                near.push(Near { hull: h, pairs, side });
            }
        }
        Search { origin, near }
    }

    /// Every point where the hulls touch the ground, or are within `reach`
    /// of it, with the body at `at` and its point `x` (relative to the
    /// origin) on hull `h` moving by `motion(h, x)` over the time looked
    /// ahead; `slid` as in [`Search::new`].
    pub fn points(&self, hulls: &[Hull], meshes: &[&GroundMesh], at: &Pose, slid: &dyn Fn(usize) -> V3, reach: f64, motion: &dyn Fn(usize, V3) -> V3, out: &mut Vec<Point>) {
        for near in &self.near {
            let hull = &hulls[near.hull];
            let by = slid(near.hull);
            let at = &slide(at, by);
            let motion = &|x: V3| motion(near.hull, x);
            let first = out.len();
            let up = (self.origin + at * hull.centre).normalize_or_zero();
            let look = Look { origin: self.origin, hull, index: near.hull as u32, near, meshes, at, up, reach };
            let mut i = 0;
            while i < near.pairs.len() {
                match near.pairs[i] {
                    Pair::Vertex(v, ..) => {
                        let mut j = i + 1;
                        while matches!(near.pairs.get(j), Some(Pair::Vertex(w, ..)) if *w == v) {
                            j += 1;
                        }
                        look.vertex(v, &near.pairs[i..j], motion, out);
                        i = j;
                    }
                    Pair::Edge(m, e) => {
                        look.edge(m, e, out);
                        i += 1;
                    }
                    Pair::Corner(m, c) => {
                        look.corner(m, c, out);
                        i += 1;
                    }
                }
            }
            if by != V3::ZERO {
                out[first..].iter_mut().for_each(|p| p.body += by);
            }
        }
    }
}

/// `at` for a hull `by` from where it is drawn, body axes.
fn slide(at: &Pose, by: V3) -> Pose {
    if by == V3::ZERO {
        *at
    } else {
        Pose::from_parts(at * by, at.rotation)
    }
}

impl Look<'_> {
    fn vertex(&self, v: u32, pairs: &[Pair], motion: &dyn Fn(V3) -> V3, out: &mut Vec<Point>) {
        let body = self.hull.points[v as usize];
        let x = self.at * body;
        let ahead = motion(x);
        let first = out.len();
        let mut covered = false;
        // Over a crack between two pieces of terrain: the nearest triangle
        // that ends there.
        let mut beside: Option<(f64, Point)> = None;
        // Of each piece of scenery, how near its nearest surface is, and the
        // nearest the vertex is behind.
        let mut pieces: Vec<((u32, u32), f64, Option<(f64, Point)>)> = Vec::new();
        for pair in pairs {
            let Pair::Vertex(_, m, t) = *pair else { continue };
            let mesh = self.meshes[m as usize];
            let tri = &mesh.tris[t as usize];
            let shift = self.origin - mesh.centre;
            let s = self.near.side.get(&(m, tri.piece)).copied().unwrap_or(1.0);
            let n = tri.n * s;
            let p = x + shift;
            let gap = n.dot(p - tri.p[0]);
            if gap > self.reach {
                continue;
            }
            // Where it meets the triangle's plane, if it does in the time
            // ahead, or else where it is.
            let closing = -n.dot(ahead);
            let meets = if gap > 0.0 && closing > gap { p + ahead * (gap / closing) } else { p };
            let point = Point { part: self.hull.part, body, normal: n, gap, key: [self.index, v, m, t, 0] };
            if mesh.terrain {
                let off = outside(tri, self.up, meets);
                if off <= 1e-9 {
                    covered = true;
                    out.push(point);
                } else if off <= CRACK_M && open_side(mesh, tri, self.up, meets) && beside.is_none_or(|(d, _)| off < d) {
                    beside = Some((off, point));
                }
                continue;
            }
            // A little past the triangle's end too while above it, where it
            // may still come down on it as the vessel turns.
            if outside(tri, n, meets) > 1e-9 + 0.3 * gap.max(0.0) {
                continue;
            }
            // Behind the surface near a corner it is behind the other side
            // of, it came in by whichever is nearer.
            if gap < -1e-9 && inset(mesh, tri, s, p) < -gap {
                continue;
            }
            let id = (m, tri.piece);
            let i = pieces.iter().position(|q| q.0 == id).unwrap_or_else(|| {
                pieces.push((id, f64::INFINITY, None));
                pieces.len() - 1
            });
            let q = &mut pieces[i];
            q.1 = q.1.min(gap.abs());
            if gap >= -HAIR_M {
                out.push(point);
            } else if gap >= -DEEPEST_M && q.2.is_none_or(|(d, _)| -gap < d) {
                q.2 = Some((-gap, point));
            }
        }
        // A vertex is in a piece of scenery only if the nearest of its
        // surfaces is one it is behind (behind the far side of a thin wall
        // is in front of it).
        out.extend(pieces.iter().filter_map(|q| q.2.filter(|(d, _)| *d <= q.1).map(|(_, p)| p)));
        if let Some((_, p)) = beside.filter(|_| !covered && out.len() == first) {
            out.push(p);
        }
    }

    fn edge(&self, m: u32, e: u32, out: &mut Vec<Point>) {
        let (at, hull) = (self.at, self.hull);
        let mesh = self.meshes[m as usize];
        let edge = &mesh.edges[e as usize];
        let tri = &mesh.tris[edge.tris[0] as usize];
        let s = self.near.side.get(&(m, tri.piece)).copied().unwrap_or(1.0);
        let shift = self.origin - mesh.centre;
        // In body axes.
        let turn = at.rotation.inverse();
        let p = edge.p.map(|p| at.inverse_transform_point(p - shift));
        let (along, into) = (turn * edge.along, edge.into.map(|d| turn * d));
        let (n, up) = (turn * tri.n * s, turn * self.up);
        let least = |cone: f64| if edge.tris[1] == NONE { -cone } else { -1.0 };
        // Is `d` a direction the edge can be touched from?
        let faces = |d: V3, cone: f64| d.dot(into[0]) <= cone && d.dot(into[1]) <= cone && d.dot(n) >= least(cone) && (!mesh.terrain || d.dot(up) > 0.5);
        for (f, face) in hull.faces.iter().enumerate() {
            if face.n.dot(along).abs() > CONE || !faces(-face.n, CONE) {
                continue;
            }
            // The part of the edge under the face.
            let (mut lo, mut hi) = (0.0f64, 1.0f64);
            for (a, side) in &face.sides {
                let (x, y) = (side.dot(p[0] - *a), side.dot(p[1] - *a));
                if x > 0.0 && y > 0.0 {
                    hi = -1.0;
                    break;
                }
                if x > 0.0 {
                    lo = lo.max(x / (x - y));
                } else if y > 0.0 {
                    hi = hi.min(x / (x - y));
                }
            }
            if lo > hi {
                continue;
            }
            for (k, u) in [(1, lo), (2, hi)] {
                let q = p[0] + (p[1] - p[0]) * u;
                self.on_face(face, q, [self.index, f as u32, m, e, k], out);
            }
        }
        for (g, he) in hull.edges.iter().enumerate() {
            let w = he.p[1] - he.p[0];
            let c = along.cross(w);
            if c.length_squared() <= 1e-6 * w.length_squared() {
                continue;
            }
            let Some(mut c) = c.try_normalize() else { continue };
            if c.dot(hull.centre - he.p[0]) < 0.0 {
                c = -c;
            }
            // The hull must be touched on this edge from that side too: its
            // faces go away from it.
            if !faces(c, CONE_EDGES) || he.into.iter().any(|d| c.dot(*d) < -CONE_EDGES) {
                continue;
            }
            let gap = c.dot(he.p[0] - p[0]);
            if !(-DEEPEST_M..=self.reach).contains(&gap) {
                continue;
            }
            // Where they cross, looking along the normal.
            let l = p[1] - p[0];
            let det = l.cross(w).dot(c);
            let o = he.p[0] - p[0];
            let (u, t) = (o.cross(w).dot(c) / det, o.cross(l).dot(c) / det);
            if !((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&t)) {
                continue;
            }
            let body = he.p[0] + w * t;
            let normal = at.rotation * c;
            out.push(Point { part: hull.part, body, normal, gap, key: [self.index, g as u32, m, e, 3] });
        }
    }

    fn corner(&self, m: u32, c: u32, out: &mut Vec<Point>) {
        let mesh = self.meshes[m as usize];
        let corner = &mesh.corners[c as usize];
        let sheet = self.near.side.contains_key(&(m, corner.piece));
        // The corner of a sheet's end has no outward direction of its own to
        // be touched from (its edges and the hull's vertices see to it).
        if corner.out.len() < if sheet { 4 } else { 3 } {
            return;
        }
        let p = self.at.inverse_transform_point(corner.p - (self.origin - mesh.centre));
        let turn = self.at.rotation;
        for (f, face) in self.hull.faces.iter().enumerate() {
            let d = turn * -face.n;
            if (mesh.terrain && d.dot(self.up) <= 0.5) || corner.out.iter().any(|o| d.dot(*o) > CONE) {
                continue;
            }
            if face.sides.iter().any(|(a, side)| side.dot(p - *a) > 0.0) {
                continue;
            }
            self.on_face(face, p, [self.index, f as u32, m, c, 4], out);
        }
    }

    /// A point `q` of the ground (body axes) under a hull's face.
    fn on_face(&self, face: &Face, q: V3, key: [u32; 5], out: &mut Vec<Point>) {
        // Out of the hull by `gap`; behind the face, in it.
        let gap = face.n.dot(q - face.p);
        if (-DEEPEST_M..=self.reach).contains(&gap) {
            out.push(Point { part: self.hull.part, body: q - face.n * gap, normal: self.at.rotation * -face.n, gap, key });
        }
    }
}

/// How far `p` is outside the triangle, looking along `along`, m (negative:
/// inside by that).
fn outside(tri: &Tri, along: V3, p: V3) -> f64 {
    let s = if tri.n.dot(along) < 0.0 { -1.0 } else { 1.0 };
    (0..3)
        .map(|k| {
            let (a, b) = (tri.p[k], tri.p[(k + 1) % 3]);
            let out = (b - a).cross(along) * s;
            out.dot(p - a) / out.length().max(1e-300)
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Is `p`, outside the triangle, past an edge where its mesh ends?
fn open_side(mesh: &GroundMesh, tri: &Tri, along: V3, p: V3) -> bool {
    (0..3).any(|k| {
        let (a, b) = (tri.p[k], tri.p[(k + 1) % 3]);
        (b - a).cross(along).dot(p - a) > 0.0 && mesh.edges.get(tri.edges[k] as usize).is_some_and(|e| e.tris[1] == NONE)
    })
}

/// How far inside the triangle's convex and open edges `p` is, m.
fn inset(mesh: &GroundMesh, tri: &Tri, side: f64, p: V3) -> f64 {
    (0..3)
        .filter(|&k| mesh.ends(tri, k, side))
        .map(|k| {
            let (a, b) = (tri.p[k], tri.p[(k + 1) % 3]);
            let out = (b - a).cross(tri.n);
            -out.dot(p - a) / out.length().max(1e-300)
        })
        .fold(f64::INFINITY, f64::min)
}

fn on_segment(p: [V3; 2], x: V3) -> V3 {
    let d = p[1] - p[0];
    let u = (d.dot(x - p[0]) / d.length_squared().max(1e-300)).clamp(0.0, 1.0);
    p[0] + d * u
}

/// The triangle's point nearest `x`.
fn closest(tri: &Tri, x: V3) -> V3 {
    if outside(tri, tri.n, x) <= 0.0 {
        return x - tri.n * tri.n.dot(x - tri.p[0]);
    }
    (0..3)
        .map(|k| on_segment([tri.p[k], tri.p[(k + 1) % 3]], x))
        .min_by(|a, b| (*a - x).length_squared().total_cmp(&(*b - x).length_squared()))
        .unwrap_or(tri.p[0])
}
