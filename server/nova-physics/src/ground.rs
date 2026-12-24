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
//! over exactly one of them (two on their common edge). Where terrain is the
//! roof of a cave (`GroundMesh::new`'s `rock_m`) what is in the cave is under
//! it and not in it. Scenery has no winding to go by: a closed surface is a
//! solid, faced outward; an open one is a sheet, met from the side a hull is
//! on.
//!
//! Where to look (`Search`): each look at the ground asks only for the
//! triangles its own answer can come from, so a fast vessel over finely
//! triangulated ground is not tested against all that lies within its speed.
//! A slow vessel's are found once, for the whole step.

use crate::V3;
use rapier3d_f64::parry::bounding_volume::{Aabb, BoundingVolume};
use rapier3d_f64::parry::partitioning::{Bvh, BvhNode};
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
pub const DEEPEST_M: f64 = 0.3;
/// A point this little behind a surface is on it, m.
const HAIR_M: f64 = 1e-6;
/// Two terrain meshes may leave a crack this wide between them, m (stock's
/// drawn quads beside exact ones): a point over it stands on the nearer.
const CRACK_M: f64 = 0.1;

/// A vessel none of whose points can come farther than this in a step has
/// the ground near it found once for the step, m; for a faster one each look
/// finds its own. What is found is the same either way: this is only which
/// is less work (a landed craft looks some 17 times a step at the same few
/// triangles; at 1 m a craft does 26 m/s).
pub(crate) const ONCE_M: f64 = 1.0;
/// A place no more than `CRACK_M` outside each edge of a triangle is no
/// farther than this from it, m, if its corners are of 30° and more (at a
/// sharper one it is off the ground's end by more than a crack).
const BESIDE_M: f64 = 0.4;
/// The same for scenery's own margin, 0.3 of the gap (`Look::vertex`): how
/// far that reaches, as a share of the gap. (Past the point of a sliver a
/// place can be within that of the lines of its edges and yet far from it:
/// no contact with it is lost by not finding that.)
const BESIDE_GAP: f64 = 1.2;

/// No neighbour.
const NONE: u32 = u32::MAX;

struct Tri {
    p: [V3; 3],
    /// Unit normal, outward (terrain, solids) or consistent over a sheet.
    n: V3,
    piece: u32,
    edges: [u32; 3],
    corners: [u32; 3],
    /// A point farther under it than this, straight down, is not in the
    /// ground, m: there is air under terrain that is a roof.
    deep: f64,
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
    ///
    /// `rock_m`, if given, is how thick the ground is under each vertex where
    /// there is air under that, infinite where not: a point is in terrain down
    /// to half of it, or as deep as in scenery where that is less. Farther
    /// down it is nearer the roof's underside, and what is there is that
    /// surface's to say.
    pub fn new(vertices: &[V3], triangles: &[[u32; 3]], terrain: bool, rock_m: &[f64]) -> Option<GroundMesh> {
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
        let mut deep = vec![f64::INFINITY; corners.len()];
        for (&c, &rock) in weld.iter().zip(rock_m) {
            deep[c as usize] = deep[c as usize].min((0.5 * rock).max(DEEPEST_M));
        }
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
                let deep = c.iter().map(|&i| deep[i as usize]).fold(f64::INFINITY, f64::min);
                Tri { p, n: (p[1] - p[0]).cross(p[2] - p[0]).normalize(), piece, edges: [NONE; 3], corners: *c, deep }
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
    /// Its middle at the step's start, where the side of a sheet is told
    /// from, and how it was turned.
    start: Pose,
    centre: V3,
    /// The box it stays in through the step, about the search's origin: its
    /// own at the step's start and the reach round it. A look from a pose
    /// that takes it farther widens it.
    within: Aabb,
    reach: f64,
    /// The meshes with a triangle in that box (or that may have one, if all
    /// is found for the whole step).
    meshes: Vec<u32>,
    /// What it will sweep in the step and somewhat round that, if there is
    /// no ground in it nor any terrain over it.
    clear: Option<Swept>,
    /// Every pair in it, if they were found for the whole step.
    pairs: Option<Vec<Pair>>,
    /// Sheets near it, by (mesh, piece), and the side of each it is on.
    side: BTreeMap<(u32, u32), f64>,
}

/// What of the ground a vessel's hulls may touch in a step, looked at more
/// closely at every substep.
///
/// A contact may turn a vessel any way within the step, or another vessel
/// throw it. That needs no bound on the step's motion: each look goes by
/// where the vessel is and how it moves then, and by what the substep it is
/// for can do to it (its `reach`, twice as far as it moves). Only a vessel
/// with no ground in the whole step's reach is not looked at again.
#[derive(Default)]
pub(crate) struct Search {
    /// Body-fixed axes: every position in the search is relative to it (a
    /// planet's radius away they would lose their last digits).
    pub origin: V3,
    near: Vec<Near>,
    /// If all was found for the whole step: where the vessel began it, how
    /// far its hulls are from its root's origin, and how far they may go.
    whole: Option<(Pose, f64, f64)>,
    /// Triangles and pairs of features examined so far: its work.
    pub looked: usize,
}

/// A box moved along a line: what a hull sweeps.
#[derive(Clone, Copy)]
struct Swept {
    middle: V3,
    /// Half of the line, and half of the box's sides.
    along: V3,
    half: V3,
}

impl Swept {
    fn new(from: V3, by: V3, half: V3) -> Swept {
        // (Rounding, a planet's radius away from nothing.)
        Swept { middle: from + by * 0.5, along: by * 0.5, half: half + V3::splat(HAIR_M) }
    }

    /// Is the box of `half` about `x` all in it? (Not said of every one that
    /// is.)
    fn holds(&self, x: V3, half: f64) -> bool {
        let d = x - self.middle;
        let at = (d.dot(self.along) / self.along.length_squared().max(1e-300)).clamp(-1.0, 1.0);
        ((d - self.along * at).abs() + V3::splat(half)).cmple(self.half).all()
    }

    fn moved(self, by: V3) -> Swept {
        Swept { middle: self.middle + by, ..self }
    }

    /// Does it meet the box? (The separating axes of a segment and a box as
    /// much larger.)
    fn meets(&self, mins: V3, maxs: V3) -> bool {
        let half = (maxs - mins) * 0.5 + self.half;
        let t = self.middle - (mins + maxs) * 0.5;
        let a = self.along.abs();
        if t.x.abs() > half.x + a.x || t.y.abs() > half.y + a.y || t.z.abs() > half.z + a.z {
            return false;
        }
        let c = self.along.cross(t).abs();
        c.x <= half.y * a.z + half.z * a.y && c.y <= half.x * a.z + half.z * a.x && c.z <= half.x * a.y + half.y * a.x
    }
}

/// How one look goes about one hull.
enum How {
    /// By the pairs found for the whole step.
    Found,
    /// There is nothing for it to find.
    Nothing,
    /// By finding what it needs.
    Look(View),
}

/// A hull in one look: where its points are and how they move over the time
/// looked ahead.
struct View {
    points: Vec<V3>,
    moves: Vec<V3>,
    bounds: Aabb,
    /// How its points move in the mean, how far the farthest from that and
    /// how far at most.
    mean: V3,
    stray: f64,
    far: f64,
    up: V3,
}

impl View {
    fn new(hull: &Hull, at: &Pose, origin: V3, motion: &dyn Fn(V3) -> V3) -> View {
        let points: Vec<V3> = hull.points.iter().map(|&p| at * p).collect();
        let moves: Vec<V3> = points.iter().map(|&x| motion(x)).collect();
        let mean = moves.iter().copied().sum::<V3>() / moves.len().max(1) as f64;
        let stray = moves.iter().map(|m| (*m - mean).length()).fold(0.0, f64::max);
        let far = moves.iter().map(|m| m.length()).fold(0.0, f64::max);
        View { bounds: Aabb::from_points(points.iter().copied()), points, moves, mean, stray, far, up: (origin + at * hull.centre).normalize_or_zero() }
    }
}

fn bounds(tri: &Tri) -> (V3, V3) {
    (tri.p[0].min(tri.p[1]).min(tri.p[2]), tri.p[0].max(tri.p[1]).max(tri.p[2]))
}

fn boxes_meet(a: &Aabb, mins: V3, maxs: V3) -> bool {
    a.mins.cmple(maxs).all() && mins.cmple(a.maxs).all()
}

impl Near {
    /// Every pair of features within the step's reach, wherever the hull
    /// goes in it.
    fn all(&mut self, hull: &Hull, meshes: &[&GroundMesh], origin: V3, points: &[V3], looked: &mut usize) {
        let (centre, reach) = (self.centre, self.reach);
        let r = hull.radius + reach;
        let up = (origin + centre).normalize_or_zero();
        let mut pairs = Vec::new();
        for m in self.meshes.iter().map(|&m| m as usize) {
            let mesh = meshes[m];
            let shift = origin - mesh.centre;
            let mut found: Vec<u32> = mesh.bvh().intersect_aabb(&self.within.translated(shift)).filter(|&t| (t as usize) < mesh.tris.len()).collect();
            found.sort_unstable();
            found.dedup();
            *looked += found.len() * (1 + points.len());
            let mut sides: BTreeMap<u32, Side> = BTreeMap::new();
            for &t in &found {
                let tri = &mesh.tris[t as usize];
                if !(mesh.terrain || mesh.solid[tri.piece as usize]) {
                    sides.entry(tri.piece).or_default().see(tri, centre + shift);
                }
            }
            for (&piece, s) in &sides {
                self.side.insert((m as u32, piece), s.sign);
            }
            let (mut edges, mut corners) = (Vec::new(), Vec::new());
            for &t in &found {
                let tri = &mesh.tris[t as usize];
                let n = tri.n * sides.get(&tri.piece).map_or(1.0, |s| s.sign);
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
                let s = sides.get(&mesh.tris[edge.tris[0] as usize].piece).map_or(1.0, |s| s.sign);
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
        // Each hull vertex's triangles together, meshes in order.
        pairs.sort_by_key(|p| match *p {
            Pair::Vertex(v, m, t) => (0, v, m, t),
            Pair::Edge(m, e) => (1, m, e, 0),
            Pair::Corner(m, c) => (2, m, c, 0),
        });
        self.pairs = Some(pairs);
    }

    /// The side of the sheet the hull was on when the step began: its
    /// nearest triangle's.
    fn sheet(&mut self, meshes: &[&GroundMesh], origin: V3, m: u32, piece: u32, looked: &mut usize) {
        let mesh = meshes[m as usize];
        if mesh.terrain || mesh.solid[piece as usize] || self.side.contains_key(&(m, piece)) {
            return;
        }
        let c = self.centre + origin - mesh.centre;
        let away = |node: &BvhNode| (node.mins() - c).max(c - node.maxs()).max(V3::ZERO).length();
        let of = |t: u32| mesh.tris.get(t as usize).filter(|t| t.piece == piece);
        let Some((_, nearest)) = mesh.bvh().find_best(f64::MAX, |node, _| away(node), |t, _| of(t).map(|t| (c - closest(t, c)).length())) else { return };
        // On an edge shared by two, the one it faces more.
        let mut found: Vec<u32> = mesh.bvh().leaves(|node| away(node) <= nearest + 2.0 * HAIR_M).filter(|&t| of(t).is_some()).collect();
        found.sort_unstable();
        *looked += found.len();
        let mut side = Side::default();
        found.iter().for_each(|&t| side.see(&mesh.tris[t as usize], c));
        self.side.insert((m, piece), side.sign);
    }

    /// The pairs one look needs: with the hull as `view` has it, every pair
    /// that can give a point within `reach`. `free` asks for less: only
    /// those that can give a point the hull gets to, or to within that far
    /// of, by the motion it is looked at with.
    ///
    /// What each kind of point needs, by the conditions in [`Look`]:
    /// - a vertex on terrain is told by what is straight under where it
    ///   meets the triangle's plane, on the line it moves along, or, if it
    ///   does not get there, under (or over) where it is: the hull swept
    ///   along its motion, and up and down;
    /// - a vertex on scenery is as near it as `reach`, and a little past a
    ///   triangle's end; if it gets there, its line passes there;
    /// - an edge or a corner of the ground is no farther than `reach` from
    ///   the hull. If the hull's point x gets there by the way a it moves,
    ///   the ground's is x − c·g with g ≤ −c·a, c the normal: in the ball
    ///   that has the hull's way as its diameter.
    fn look(&mut self, hull: &Hull, meshes: &[&GroundMesh], origin: V3, view: &View, reach: f64, free: Option<f64>, looked: &mut usize) -> Vec<Pair> {
        let (from, half) = (view.bounds.center(), view.bounds.half_extents());
        let wider = |by: f64| half + V3::splat(by);
        let height = (self.within.maxs - self.within.mins).length();
        let path = Swept::new(from, view.mean, wider(BESIDE_M + view.stray));
        let column = Swept::new(from - view.up * height, view.up * (2.0 * height), wider(BESIDE_M));
        let (features, scenery) = match free {
            None => (Swept::new(from, V3::ZERO, wider(reach.max(DEEPEST_M) + BESIDE_M)), Swept::new(from, V3::ZERO, wider((1.6 * reach).max(view.far + BESIDE_GAP * reach).max(DEEPEST_M) + BESIDE_M))),
            Some(more) => {
                let more = view.stray + more + DEEPEST_M + BESIDE_M;
                (Swept::new(from, view.mean, wider(0.5 * view.far + more)), Swept::new(from, view.mean, wider(BESIDE_GAP * view.far + more)))
            }
        };
        let centre = view.points.iter().copied().sum::<V3>() / view.points.len().max(1) as f64;
        // How far off the straight line under the hull its shadow on an edge
        // or a corner can be.
        let shadow = hull.radius + DEEPEST_M + 1e-3 * (reach + 1.0);
        // Terrain is told apart by what is seen from above.
        let flat = |x: V3| x - view.up * x.dot(view.up);
        let seen: Vec<(V3, V3)> = view.points.iter().zip(&view.moves).map(|(&x, &by)| (flat(x), flat(by))).collect();
        // Of each triangle to look at the vertices for: its mesh, itself,
        // and for terrain its middle seen from above and its size.
        let mut under: Vec<(u32, u32, V3, f64)> = Vec::new();
        let mut edges_of: Vec<Pair> = Vec::new();
        let mut corners_of: Vec<Pair> = Vec::new();
        for m in self.meshes.clone() {
            let mesh = meshes[m as usize];
            let shift = origin - mesh.centre;
            let within = self.within.translated(shift);
            let (path, column, features, scenery) = (path.moved(shift), column.moved(shift), features.moved(shift), scenery.moved(shift));
            let asked = |mins: V3, maxs: V3| {
                boxes_meet(&within, mins, maxs) && if mesh.terrain { features.meets(mins, maxs) || path.meets(mins, maxs) || column.meets(mins, maxs) } else { scenery.meets(mins, maxs) }
            };
            if !asked(mesh.aabb.mins, mesh.aabb.maxs) {
                continue;
            }
            let mut found: Vec<u32> = mesh.bvh().leaves(|node| asked(node.mins(), node.maxs())).filter(|&t| (t as usize) < mesh.tris.len()).collect();
            found.sort_unstable();
            *looked += found.len();
            let c = centre + shift;
            let (mut edges, mut corners) = (Vec::new(), Vec::new());
            for &t in &found {
                let tri = &mesh.tris[t as usize];
                self.sheet(meshes, origin, m, tri.piece, looked);
                let (mins, maxs) = bounds(tri);
                let s = self.side.get(&(m, tri.piece)).copied().unwrap_or(1.0);
                let n = tri.n * s;
                // (Asked for less, no farther than it moves toward it.)
                let near = free.map_or(reach, |more| reach.min(more + view.stray - n.dot(view.mean)));
                if n.dot(c - tri.p[0]) - hull.radius <= near + HAIR_M && (!mesh.terrain || path.meets(mins, maxs) || column.meets(mins, maxs)) {
                    let q = (tri.p[0] + tri.p[1] + tri.p[2]) / 3.0;
                    let size = tri.p.iter().map(|p| (*p - q).length()).fold(0.0, f64::max);
                    under.push((m, t, flat(q - shift), size + BESIDE_M));
                }
                if !features.meets(mins, maxs) {
                    continue;
                }
                // Those of its edges and corners that are features, and that
                // the hull is over.
                edges.extend(tri.edges.iter().copied().filter(|&e| {
                    let Some(edge) = mesh.edges.get(e as usize) else { return false };
                    if edge.tris[1] != NONE && edge.rise * s >= -FLAT {
                        return false;
                    }
                    let d = c - edge.p[0];
                    let t = d.dot(edge.along);
                    d.dot(edge.into[0]) <= shadow && d.dot(edge.into[1]) <= shadow && t >= -shadow && t <= (edge.p[1] - edge.p[0]).length() + shadow
                }));
                corners.extend(tri.corners.iter().copied().filter(|&k| {
                    let corner = &mesh.corners[k as usize];
                    let d = c - corner.p;
                    corner.out.iter().all(|o| d.dot(*o) <= shadow)
                }));
            }
            edges.sort_unstable();
            edges.dedup();
            edges_of.extend(edges.into_iter().map(|e| Pair::Edge(m, e)));
            corners.sort_unstable();
            corners.dedup();
            corners_of.extend(corners.into_iter().map(|k| Pair::Corner(m, k)));
        }
        let mut pairs = Vec::new();
        for (v, (&x, &(over, by))) in view.points.iter().zip(&seen).enumerate() {
            for &(m, t, q, size) in &under {
                let mesh = meshes[m as usize];
                let tri = &mesh.tris[t as usize];
                let n = tri.n * self.side.get(&(m, tri.piece)).copied().unwrap_or(1.0);
                let gap = n.dot(x + origin - mesh.centre - tri.p[0]);
                if gap > reach || free.is_some_and(|more| gap > more - n.dot(view.moves[v])) {
                    continue;
                }
                let off = if mesh.terrain { (on_segment([over, over + by], q) - q).length() > size } else { gap < -DEEPEST_M };
                if !off {
                    pairs.push(Pair::Vertex(v as u32, m, t));
                }
            }
        }
        *looked += under.len() * view.points.len() + edges_of.len() + corners_of.len();
        pairs.append(&mut edges_of);
        pairs.append(&mut corners_of);
        pairs
    }

    /// Is what the hull will sweep free of ground, going by `way` in the
    /// step? Then [`Near::misses`] can tell the looks that find nothing.
    fn clears(&mut self, meshes: &[&GroundMesh], origin: V3, radius: f64, way: V3) {
        let path = Swept::new(self.centre, way, V3::splat(radius + 1.0 + 0.1 * way.length()));
        let up = (origin + self.centre).normalize_or_zero();
        let height = (self.within.maxs - self.within.mins).length();
        let over = Swept::new(path.middle, up * height, path.half + path.along.abs());
        // (Of all the meshes: it may reach out of the step's box.)
        let met = meshes.iter().any(|mesh| {
            let shift = origin - mesh.centre;
            let (path, over) = (path.moved(shift), over.moved(shift));
            let asked = |mins: V3, maxs: V3| path.meets(mins, maxs) || (mesh.terrain && over.meets(mins, maxs));
            asked(mesh.aabb.mins, mesh.aabb.maxs) && mesh.bvh().leaves(|node| asked(node.mins(), node.maxs())).next().is_some()
        });
        self.clear = (!met).then_some(path);
    }

    /// Is a look sure to find nothing (or, if `free`, nothing its motion
    /// gets to), the ground being clear all round where it would look? What
    /// it looks at is [`Near::look`]'s, for a hull as a ball. A look that
    /// reaches out for what a hull does not move to is not sure of anything.
    fn misses(&self, hull: &Hull, at: &Pose, reach: f64, free: Option<f64>, motion: &dyn Fn(V3) -> V3) -> bool {
        let Some(clear) = &self.clear else { return false };
        let x = at * hull.centre;
        let round = hull.radius + DEEPEST_M + BESIDE_M + 2.0 * HAIR_M;
        let Some(more) = free else { return reach <= 1e-4 && clear.holds(x, round + 1e-3) };
        let by = motion(x);
        // The motion is linear in place: how far its points' differ.
        let stray = [V3::X, V3::Y, V3::Z].iter().map(|&d| (motion(x + d * hull.radius) - by).length_squared()).sum::<f64>().sqrt();
        let half = round + BESIDE_GAP * (by.length() + stray) + 2.0 * stray + more;
        clear.holds(x, half) && clear.holds(x + by, half)
    }

    /// The step's box takes in where the hull is now. The pairs found for the
    /// whole step stay: they are all there are within its reach of where it
    /// began, which `Search::whole` and `How::Found` go by.
    fn widen(&mut self, meshes: &[&GroundMesh], origin: V3, bounds: &Aabb) {
        self.within = self.within.merged(bounds);
        self.meshes = in_box(meshes, origin, &self.within, true);
        self.clear = None;
    }
}

/// The meshes whose own box meets this one (about `origin`); `sure`, only
/// those with a triangle whose does.
fn in_box(meshes: &[&GroundMesh], origin: V3, bounds: &Aabb, sure: bool) -> Vec<u32> {
    let has = |mesh: &GroundMesh| {
        let b = bounds.translated(origin - mesh.centre);
        mesh.aabb.intersects(&b) && (!sure || mesh.bvh().intersect_aabb(&b).next().is_some())
    };
    (0..meshes.len() as u32).filter(|&m| has(meshes[m as usize])).collect()
}

/// Of the triangles of a sheet seen so far, the nearest and its side.
struct Side {
    away: f64,
    faces: f64,
    sign: f64,
}

impl Default for Side {
    fn default() -> Side {
        Side { away: f64::INFINITY, faces: 0.0, sign: 1.0 }
    }
}

impl Side {
    fn see(&mut self, tri: &Tri, c: V3) {
        let d = (c - closest(tri, c)).length();
        let off = tri.n.dot(c - tri.p[0]);
        // On an edge shared by two, the one it faces more.
        if d < self.away - HAIR_M || (d < self.away + HAIR_M && off.abs() > self.faces) {
            *self = Side { away: d, faces: off.abs(), sign: if off < 0.0 { -1.0 } else { 1.0 } };
        }
    }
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
    /// `reach` how far any of the vessel's points can come in the step;
    /// `way` is where each is taken by its motion as it is, by its place.
    pub fn new(hulls: &[Hull], meshes: &[&GroundMesh], origin: V3, at: &Pose, slid: &dyn Fn(usize) -> V3, reach: f64, way: &dyn Fn(V3) -> V3) -> Search {
        let (mut near, mut looked, mut any) = (Vec::new(), 0, false);
        for (h, hull) in hulls.iter().enumerate().filter(|(_, h)| h.on) {
            let start = slide(at, slid(h));
            let points: Vec<V3> = hull.points.iter().map(|&p| start * p).collect();
            let within = Aabb::from_points(points.iter().copied()).loosened(reach);
            let once = reach <= once_m();
            let mut n = Near { hull: h, start, centre: start * hull.centre, within, reach, meshes: in_box(meshes, origin, &within, !once), clear: None, pairs: None, side: BTreeMap::new() };
            if once {
                n.all(hull, meshes, origin, &points, &mut looked);
            } else {
                n.clears(meshes, origin, hull.radius, way(n.centre));
            }
            any |= n.pairs.as_ref().map_or(!n.meshes.is_empty(), |p| !p.is_empty());
            near.push(n);
        }
        if !any {
            near.clear();
        }
        // (Not with a strut's hull, which goes farther than its vessel.)
        let whole = near.iter().all(|n| n.pairs.is_some() && hulls[n.hull].leg.is_none());
        let far = near.iter().map(|n| hulls[n.hull].centre.length() + hulls[n.hull].radius).fold(0.0, f64::max);
        Search { origin, near, whole: whole.then_some((*at, far, reach)), looked }
    }

    /// Every point where the hulls touch the ground, or are within `reach`
    /// of it, with the body at `at` and its point `x` (relative to the
    /// origin) on hull `h` moving by `motion(h, x)` over the time looked
    /// ahead; `slid` as in [`Search::new`].
    ///
    /// With `free`, a vessel that by that motion would touch nothing, nor
    /// come within `free` of it, may be given no points: they would not
    /// change how it moves.
    #[allow(clippy::too_many_arguments)]
    pub fn points(&mut self, hulls: &[Hull], meshes: &[&GroundMesh], at: &Pose, slid: &dyn Fn(usize) -> V3, reach: f64, motion: &dyn Fn(usize, V3) -> V3, free: Option<f64>, out: &mut Vec<Point>) {
        // The most common look, of a craft that stands or lands: all of it is
        // where it was found for.
        if self.whole.is_some_and(|(start, far, room)| (at.translation - start.translation).length() + turned(&start, at) * far + reach <= room) {
            return self.gather(hulls, meshes, at, slid, reach, motion, None, None, out);
        }
        let origin = self.origin;
        let how = |near: &mut Near, free: Option<f64>| {
            let hull = &hulls[near.hull];
            let at = slide(at, slid(near.hull));
            let motion = |x: V3| motion(near.hull, x);
            // Those found for the whole step do while the hull is where they
            // were found for.
            if near.pairs.is_some() && (at * hull.centre - near.centre).length() + turned(&near.start, &at) * hull.radius + reach <= near.reach {
                return How::Found;
            }
            if near.misses(hull, &at, reach, free, &motion) {
                return How::Nothing;
            }
            let view = View::new(hull, &at, origin, &motion);
            let bounds = view.bounds.loosened(reach);
            if !near.within.contains(&bounds) {
                near.widen(meshes, origin, &bounds);
            }
            How::Look(view)
        };
        let begun = out.len();
        if let Some(more) = free.filter(|_| self.near.iter().all(|n| n.pairs.is_none())) {
            let hows: Vec<How> = self.near.iter_mut().map(|n| how(n, free)).collect();
            self.gather(hulls, meshes, at, slid, reach, motion, Some(&hows), free, out);
            let gets_there = |p: &Point| {
                let h = p.key[0] as usize;
                p.gap <= more - p.normal.dot(motion(h, at * p.body))
            };
            let still = !out[begun..].iter().any(gets_there);
            out.truncate(begun);
            if still {
                return;
            }
        }
        let hows: Vec<How> = self.near.iter_mut().map(|n| how(n, None)).collect();
        self.gather(hulls, meshes, at, slid, reach, motion, Some(&hows), None, out);
    }

    #[allow(clippy::too_many_arguments)]
    fn gather(&mut self, hulls: &[Hull], meshes: &[&GroundMesh], at: &Pose, slid: &dyn Fn(usize) -> V3, reach: f64, motion: &dyn Fn(usize, V3) -> V3, hows: Option<&[How]>, free: Option<f64>, out: &mut Vec<Point>) {
        for (i, near) in self.near.iter_mut().enumerate() {
            let how = hows.map_or(&How::Found, |h| &h[i]);
            let hull = &hulls[near.hull];
            let found = match how {
                How::Look(view) => near.look(hull, meshes, self.origin, view, reach, free, &mut self.looked),
                _ => Vec::new(),
            };
            let near = &*near;
            let pairs = match (how, &near.pairs) {
                (How::Found, Some(pairs)) => pairs,
                _ => &found,
            };
            if pairs.is_empty() {
                continue;
            }
            if matches!(how, How::Found) {
                self.looked += pairs.len();
            }
            let by = slid(near.hull);
            let at = &slide(at, by);
            let motion = &|x: V3| motion(near.hull, x);
            let first = out.len();
            let up = (self.origin + at * hull.centre).normalize_or_zero();
            let look = Look { origin: self.origin, hull, index: near.hull as u32, near, meshes, at, up, reach };
            let mut i = 0;
            while i < pairs.len() {
                match pairs[i] {
                    Pair::Vertex(v, ..) => {
                        let mut j = i + 1;
                        while matches!(pairs.get(j), Some(Pair::Vertex(w, ..)) if *w == v) {
                            j += 1;
                        }
                        look.vertex(v, &pairs[i..j], motion, out);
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

#[cfg(not(test))]
fn once_m() -> f64 {
    ONCE_M
}

#[cfg(test)]
thread_local!(pub(crate) static ONCE: std::cell::Cell<f64> = const { std::cell::Cell::new(ONCE_M) });

/// `ONCE_M`, or a test's: without end, everything within the step's reach is
/// found once and looked at every time; below nothing, never.
#[cfg(test)]
fn once_m() -> f64 {
    ONCE.get()
}

/// No less than the angle between two poses, rad (as far as a point a metre
/// off is moved by it).
fn turned(a: &Pose, b: &Pose) -> f64 {
    2.0 * (a.rotation - b.rotation).length().min((a.rotation + b.rotation).length())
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
                let under = -gap > tri.deep * n.dot(self.up);
                let off = outside(tri, self.up, meets);
                if off <= 1e-9 {
                    covered = true;
                    if !under {
                        out.push(point);
                    }
                } else if !under && off <= CRACK_M && open_side(mesh, tri, self.up, meets) && beside.is_none_or(|(d, _)| off < d) {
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

/// The points of one look, by going through every triangle, edge and corner
/// whose triangle's box is in the step's reach of the hull where the step
/// began, or in the look's where it is now: no search at all.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn everything(hulls: &[Hull], meshes: &[&GroundMesh], origin: V3, start: &Pose, step: f64, at: &Pose, reach: f64, motion: &dyn Fn(usize, V3) -> V3, out: &mut Vec<Point>) {
    for (h, hull) in hulls.iter().enumerate() {
        let around = |at: &Pose, by: f64| Aabb::from_points(hull.points.iter().map(|&p| at * p)).loosened(by);
        let (begun, now) = (around(start, step), around(at, reach));
        let within = if begun.contains(&now) { begun } else { begun.merged(&now) };
        let mut near = Near { hull: h, start: *start, centre: start * hull.centre, within, reach: step, meshes: vec![], clear: None, pairs: None, side: BTreeMap::new() };
        let (mut vertices, mut edges, mut corners) = (Vec::new(), Vec::new(), Vec::new());
        for (m, mesh) in meshes.iter().enumerate() {
            let c = near.centre + origin - mesh.centre;
            let mut sides: BTreeMap<u32, Side> = BTreeMap::new();
            for (t, tri) in mesh.tris.iter().enumerate() {
                if !mesh.terrain && !mesh.solid[tri.piece as usize] {
                    sides.entry(tri.piece).or_default().see(tri, c);
                }
                let (mins, maxs) = bounds(tri);
                if boxes_meet(&within.translated(origin - mesh.centre), mins, maxs) {
                    vertices.extend((0..hull.points.len() as u32).map(|v| (v, m as u32, t as u32)));
                    edges.extend(tri.edges.iter().filter(|&&e| e != NONE).map(|&e| (m as u32, e)));
                    corners.extend(tri.corners.map(|k| (m as u32, k)));
                }
            }
            near.side.extend(sides.iter().map(|(&p, s)| ((m as u32, p), s.sign)));
        }
        vertices.sort_unstable();
        edges.sort_unstable();
        edges.dedup();
        corners.sort_unstable();
        corners.dedup();
        let look = Look { origin, hull, index: h as u32, near: &near, meshes, at, up: (origin + at * hull.centre).normalize_or_zero(), reach };
        for of in vertices.chunk_by(|a, b| a.0 == b.0) {
            let pairs: Vec<Pair> = of.iter().map(|&(v, m, t)| Pair::Vertex(v, m, t)).collect();
            look.vertex(of[0].0, &pairs, &|x| motion(h, x), out);
        }
        for (m, e) in edges {
            let edge = &meshes[m as usize].edges[e as usize];
            let s = near.side.get(&(m, meshes[m as usize].tris[edge.tris[0] as usize].piece)).copied().unwrap_or(1.0);
            // Only what is convex is a feature.
            if edge.tris[1] == NONE || edge.rise * s < -FLAT {
                look.edge(m, e, out);
            }
        }
        corners.into_iter().for_each(|(m, k)| look.corner(m, k, out));
    }
}

/// Is this point of a look past the point of a sliver of scenery: a vertex
/// within 0.3 of its gap of the lines of the triangle's edges, but farther
/// than `BESIDE_GAP` of it from the triangle?
#[cfg(test)]
pub(crate) fn past_a_sliver(p: &Point, meshes: &[&GroundMesh], origin: V3, at: &Pose, motion: &dyn Fn(usize, V3) -> V3) -> bool {
    let mesh = meshes[p.key[2] as usize];
    if mesh.terrain || p.key[4] != 0 {
        return false;
    }
    let tri = &mesh.tris[p.key[3] as usize];
    let (x, ahead) = (at * p.body, motion(p.key[0] as usize, at * p.body));
    let closing = -p.normal.dot(ahead);
    let meets = if p.gap > 0.0 && closing > p.gap { x + ahead * (p.gap / closing) } else { x } + origin - mesh.centre;
    let on = meets - tri.n * tri.n.dot(meets - tri.p[0]);
    (closest(tri, on) - on).length() > BESIDE_GAP * p.gap.max(0.0)
}
