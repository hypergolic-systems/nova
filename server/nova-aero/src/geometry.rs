//! Vectors, poses and the shape of a part as convex pieces.
//!
//! A part's shape arrives as pieces, each given by its support points (the
//! vertices of one collider or mesh that are extreme along any of
//! [`directions`]). Each piece is held as a 162-plane k-DOP: the half-spaces
//! `normals[k]·x ≤ offsets[k]`, which voxelises by intersecting intervals
//! along a line ([`Piece::line_interval`]).
//!
//! Every vector is in a part's own axes as KSP has them; a cross product is
//! taken componentwise as Unity's `Vector3.Cross`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// A point or vector, metres unless said otherwise.
pub type V3 = [f64; 3];

/// The thinnest a piece may be along any direction: a flat or one-point
/// piece is thickened to this, never dropped.
pub const MIN_THICKNESS_M: f64 = 0.01;
/// The most support points one piece may have.
pub const MAX_POINTS: usize = 512;
/// The most pieces one part shape may have.
pub const MAX_PIECES: usize = 64;
/// The largest coordinate a support point may have, in the part's axes.
pub const MAX_COORD_M: f64 = 1000.0;

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The cross product, componentwise as Unity's `Vector3.Cross`.
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// `a` scaled to unit length; the zero vector stays zero.
pub fn unit(a: V3) -> V3 {
    let n = norm(a);
    if n > 0.0 {
        scale(a, 1.0 / n)
    } else {
        [0.0; 3]
    }
}

/// The 162 directions: the vertices of an icosahedron subdivided twice,
/// normalised, in a fixed generated order. The set is symmetric under
/// negation and holds the six axis directions exactly.
pub fn directions() -> &'static [V3] {
    &tables().directions
}

/// For each direction, the index of its negation.
fn opposites() -> &'static [usize] {
    &tables().opposites
}

struct Tables {
    directions: Vec<V3>,
    opposites: Vec<usize>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let directions = icosphere(2);
        let opposites = directions
            .iter()
            .map(|d| {
                let neg = scale(*d, -1.0);
                (0..directions.len())
                    .min_by(|&i, &j| {
                        let di = norm(sub(directions[i], neg));
                        let dj = norm(sub(directions[j], neg));
                        di.total_cmp(&dj)
                    })
                    .expect("directions are not empty")
            })
            .collect();
        Tables {
            directions,
            opposites,
        }
    })
}

/// The vertices of an icosahedron subdivided `levels` times, on the unit
/// sphere, in a fixed order: the twelve vertices, then each level's edge
/// midpoints in the order the faces are split.
pub(crate) fn icosphere(levels: u32) -> Vec<V3> {
    let phi = (1.0 + 5f64.sqrt()) / 2.0;
    let mut vertices: Vec<V3> = [
        [-1.0, phi, 0.0],
        [1.0, phi, 0.0],
        [-1.0, -phi, 0.0],
        [1.0, -phi, 0.0],
        [0.0, -1.0, phi],
        [0.0, 1.0, phi],
        [0.0, -1.0, -phi],
        [0.0, 1.0, -phi],
        [phi, 0.0, -1.0],
        [phi, 0.0, 1.0],
        [-phi, 0.0, -1.0],
        [-phi, 0.0, 1.0],
    ]
    .iter()
    .map(|v| snap(unit(*v)))
    .collect();
    let mut faces: Vec<[usize; 3]> = vec![
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    for _ in 0..levels {
        let mut midpoints: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        let mut midpoint = |a: usize, b: usize, vertices: &mut Vec<V3>| -> usize {
            let key = (a.min(b), a.max(b));
            *midpoints.entry(key).or_insert_with(|| {
                vertices.push(snap(unit(add(vertices[a], vertices[b]))));
                vertices.len() - 1
            })
        };
        let mut next = Vec::with_capacity(faces.len() * 4);
        for [a, b, c] in faces {
            let ab = midpoint(a, b, &mut vertices);
            let bc = midpoint(b, c, &mut vertices);
            let ca = midpoint(c, a, &mut vertices);
            next.extend([[a, ab, ca], [b, bc, ab], [c, ca, bc], [ab, bc, ca]]);
        }
        faces = next;
    }
    vertices
}

/// A unit vector within rounding of an axis made that axis exactly.
fn snap(v: V3) -> V3 {
    for axis in 0..3 {
        if (v[axis].abs() - 1.0).abs() < 1e-12 {
            let mut e = [0.0; 3];
            e[axis] = v[axis].signum();
            return e;
        }
    }
    v
}

/// A rigid placement: `apply(p) = position + rotation·p`. The rotation is a
/// unit quaternion `[x, y, z, w]`, as KSP's `orgRot`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: V3,
    pub rotation: [f64; 4],
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };

    /// A point in the child frame, placed in this pose's parent frame.
    pub fn apply(&self, p: V3) -> V3 {
        add(self.position, self.rotate(p))
    }

    /// A direction rotated by this pose (no translation), as Unity's
    /// `Quaternion * Vector3`.
    pub fn rotate(&self, v: V3) -> V3 {
        let [x, y, z, w] = self.rotation;
        let q = [x, y, z];
        // v' = v + 2w(q × v) + 2 q × (q × v)
        let t = scale(cross(q, v), 2.0);
        add(add(v, scale(t, w)), cross(q, t))
    }

    pub fn inverse(&self) -> Pose {
        let [x, y, z, w] = self.rotation;
        let rotation = [-x, -y, -z, w];
        let inv = Pose {
            position: [0.0; 3],
            rotation,
        };
        Pose {
            position: scale(inv.rotate(self.position), -1.0),
            rotation,
        }
    }

    /// The pose of `child`'s frame in this pose's parent frame:
    /// `self.then(child).apply(x) == self.apply(child.apply(x))`.
    pub fn then(&self, child: &Pose) -> Pose {
        let [ax, ay, az, aw] = self.rotation;
        let [bx, by, bz, bw] = child.rotation;
        let rotation = [
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ];
        Pose {
            position: self.apply(child.position),
            rotation,
        }
    }
}

/// A convex piece of a part: the half-spaces `normals[k]·x ≤ offsets[k]`,
/// and the support points they were made from (its bounds).
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub points: Vec<V3>,
    pub normals: Vec<V3>,
    pub offsets: Vec<f64>,
}

impl Piece {
    /// The k-DOP of `points` over [`directions`], or `None` for points no
    /// peer may send: none, more than [`MAX_POINTS`], a coordinate that is not
    /// finite or exceeds [`MAX_COORD_M`]. A piece thinner than
    /// [`MIN_THICKNESS_M`] along a direction is thickened there, equally on
    /// both sides (its points are widened with it, so they stay its support
    /// points and its bounds).
    pub fn from_points(points: &[V3]) -> Option<Piece> {
        if points.is_empty() || points.len() > MAX_POINTS {
            return None;
        }
        if points
            .iter()
            .flatten()
            .any(|c| !c.is_finite() || c.abs() > MAX_COORD_M)
        {
            return None;
        }
        let dirs = directions();
        let opp = opposites();
        let offsets_of = |pts: &[V3]| -> Vec<f64> {
            dirs.iter()
                .map(|d| {
                    pts.iter()
                        .map(|p| dot(*d, *p))
                        .fold(f64::NEG_INFINITY, f64::max)
                })
                .collect()
        };
        // Only support points matter: at most one per direction is kept.
        let mut points = support_points(points);
        let mut offsets = offsets_of(&points);
        // Each thin pair ±d once (k < its opposite), padded on both sides.
        let pads: Vec<(usize, f64)> = (0..dirs.len())
            .filter(|&k| k < opp[k])
            .filter_map(|k| {
                let width = offsets[k] + offsets[opp[k]];
                (width < MIN_THICKNESS_M).then(|| (k, (MIN_THICKNESS_M - width) / 2.0))
            })
            .collect();
        if !pads.is_empty() {
            let mut padded = Vec::with_capacity(points.len() * (1 + 2 * pads.len()));
            for p in &points {
                padded.push(*p);
                for &(k, pad) in &pads {
                    padded.push(add(*p, scale(dirs[k], pad)));
                    padded.push(sub(*p, scale(dirs[k], pad)));
                }
            }
            offsets = offsets_of(&padded);
            points = support_points(&padded);
        }
        Some(Piece {
            points,
            normals: dirs.to_vec(),
            offsets,
        })
    }

    /// This piece placed by `pose`: points and normals rotated, points
    /// translated, each offset grown by `n'·t`.
    pub fn transformed(&self, pose: &Pose) -> Piece {
        let normals: Vec<V3> = self.normals.iter().map(|n| pose.rotate(*n)).collect();
        let offsets = normals
            .iter()
            .zip(&self.offsets)
            .map(|(n, h)| h + dot(*n, pose.position))
            .collect();
        Piece {
            points: self.points.iter().map(|p| pose.apply(*p)).collect(),
            normals,
            offsets,
        }
    }

    /// The axis-aligned bounds of the support points, `(min, max)`.
    pub fn bounds(&self) -> (V3, V3) {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in &self.points {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        (lo, hi)
    }

    /// Where the line through `origin` along grid axis `axis` (0, 1, 2) is
    /// inside the piece, as `(from, to)` coordinates along that axis, or
    /// `None` if it misses. `origin`'s own coordinate along `axis` is ignored.
    pub fn line_interval(&self, origin: V3, axis: usize) -> Option<(f64, f64)> {
        self.line_crossings(origin, axis)
            .map(|((from, _), (to, _))| (from, to))
    }

    /// [`line_interval`](Self::line_interval) with the plane that bounds each
    /// end: `((from, entry plane), (to, exit plane))`, indices into
    /// `normals`. On a tie the first plane in order bounds the end.
    pub fn line_crossings(&self, origin: V3, axis: usize) -> Option<((f64, usize), (f64, usize))> {
        let mut o = origin;
        o[axis] = 0.0;
        let mut from = (f64::NEG_INFINITY, usize::MAX);
        let mut to = (f64::INFINITY, usize::MAX);
        for (k, (n, h)) in self.normals.iter().zip(&self.offsets).enumerate() {
            let along = n[axis];
            let room = h - dot(*n, o);
            if !room.is_finite() {
                return None;
            }
            if along.abs() < 1e-15 {
                if room < 0.0 {
                    return None;
                }
            } else if along > 0.0 {
                let t = room / along;
                if t < to.0 {
                    to = (t, k);
                }
            } else {
                let t = room / along;
                if t > from.0 {
                    from = (t, k);
                }
            }
        }
        (from.0 <= to.0 && from.0.is_finite() && to.0.is_finite()).then_some((from, to))
    }
}

/// The support points of `points` along [`directions`]: for each direction
/// the point furthest along it, first-found order, no duplicates (at most
/// 162). Empty for no points.
fn support_points(points: &[V3]) -> Vec<V3> {
    let mut out: Vec<V3> = Vec::new();
    for d in directions() {
        let best = points
            .iter()
            .copied()
            .max_by(|a, b| dot(*d, *a).total_cmp(&dot(*d, *b)));
        if let Some(best) = best {
            if !out.contains(&best) {
                out.push(best);
            }
        }
    }
    out
}

/// A part's shape in one state: its convex pieces, in the part's axes.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PartShape {
    pub pieces: Vec<Piece>,
}

/// Point sets of simple shapes, for tests here and in the tasks that build
/// on this crate.
pub mod test_shapes {
    use super::*;
    use std::f64::consts::PI;

    /// The support points of `points` along [`directions`], first-found
    /// order, no duplicates: what a client sends for a mesh. Empty for no
    /// points.
    pub fn support(points: &[V3]) -> Vec<V3> {
        support_points(points)
    }

    /// A sphere of radius `r` about the origin: an icosahedron subdivided
    /// four times (2562 points).
    pub fn sphere(r: f64) -> Vec<V3> {
        icosphere(4).into_iter().map(|v| scale(v, r)).collect()
    }

    /// A cylinder of radius `r` and `length` along +Y, centred on the origin.
    pub fn cylinder(r: f64, length: f64, segments: usize) -> Vec<V3> {
        frustum(r, r, -length / 2.0, length / 2.0, segments)
    }

    /// A box of half-extents `half` about the origin.
    pub fn cuboid(half: V3) -> Vec<V3> {
        let mut out = Vec::with_capacity(8);
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    out.push([sx * half[0], sy * half[1], sz * half[2]]);
                }
            }
        }
        out
    }

    /// A frustum about the Y axis: radius `r_bottom` at `y_bottom`, `r_top`
    /// at `y_top`, each ring of `segments` points.
    pub fn frustum(
        r_bottom: f64,
        r_top: f64,
        y_bottom: f64,
        y_top: f64,
        segments: usize,
    ) -> Vec<V3> {
        let mut out = Vec::with_capacity(2 * segments);
        for (r, y) in [(r_bottom, y_bottom), (r_top, y_top)] {
            for i in 0..segments {
                let a = 2.0 * PI * i as f64 / segments as f64;
                out.push([r * a.cos(), y, r * a.sin()]);
            }
        }
        out
    }

    /// A flat plate laid as a wing panel is (design Decision 9): root at the
    /// origin, `span` along −X, `chord` along Y centred, `thickness` along Z
    /// centred.
    pub fn plate(span: f64, chord: f64, thickness: f64) -> Vec<V3> {
        let mut out = Vec::with_capacity(8);
        for x in [-span, 0.0] {
            for y in [-chord / 2.0, chord / 2.0] {
                for z in [-thickness / 2.0, thickness / 2.0] {
                    out.push([x, y, z]);
                }
            }
        }
        out
    }

    /// A Sears–Haack body of `length` along Y, centred on the origin, nose at
    /// +Y, radius `r_max·(4ξ(1−ξ))^¾`, as one frustum per slice.
    pub fn sears_haack(length: f64, r_max: f64, slices: usize) -> Vec<Vec<V3>> {
        let radius = |xi: f64| r_max * (4.0 * xi * (1.0 - xi)).max(0.0).powf(0.75);
        (0..slices)
            .map(|i| {
                let xi0 = i as f64 / slices as f64;
                let xi1 = (i + 1) as f64 / slices as f64;
                let y0 = (xi0 - 0.5) * length;
                let y1 = (xi1 - 0.5) * length;
                frustum(radius(xi0), radius(xi1), y0, y1, 24)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::test_shapes::*;
    use super::*;

    /// A fixed xorshift stream in [-1, 1).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
        }
        fn unit(&mut self) -> V3 {
            loop {
                let v = [self.next(), self.next(), self.next()];
                let n = norm(v);
                if n > 0.1 && n <= 1.0 {
                    return scale(v, 1.0 / n);
                }
            }
        }
        fn pose(&mut self) -> Pose {
            let q = [self.next(), self.next(), self.next(), self.next()];
            let n = (q.iter().map(|c| c * c).sum::<f64>()).sqrt();
            Pose {
                position: [self.next() * 10.0, self.next() * 10.0, self.next() * 10.0],
                rotation: [q[0] / n, q[1] / n, q[2] / n, q[3] / n],
            }
        }
    }

    fn close(a: V3, b: V3, tol: f64) -> bool {
        norm(sub(a, b)) <= tol
    }

    #[test]
    fn directions_are_162_distinct_unit_vectors_and_cover_the_sphere() {
        let d = directions();
        assert_eq!(d.len(), 162);
        for v in d {
            assert!((norm(*v) - 1.0).abs() < 1e-12, "{v:?} is not unit");
        }
        let min_cos = 5f64.to_radians().cos();
        for i in 0..d.len() {
            for j in i + 1..d.len() {
                assert!(
                    dot(d[i], d[j]) < min_cos,
                    "directions {i} and {j} are within 5°"
                );
            }
        }
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for _ in 0..1000 {
            let u = rng.unit();
            let best = d
                .iter()
                .map(|v| dot(*v, u))
                .fold(f64::NEG_INFINITY, f64::max);
            assert!(best > 0.97, "{u:?} is {best} from the nearest direction");
        }
        // Symmetric under negation, with the axes exactly.
        for (k, v) in d.iter().enumerate() {
            assert_eq!(d[opposites()[k]], scale(*v, -1.0));
        }
        for a in 0..3 {
            let mut e = [0.0; 3];
            e[a] = 1.0;
            assert!(d.contains(&e));
        }
    }

    #[test]
    fn a_kdop_holds_its_points_and_little_more() {
        let points = cuboid([1.0, 1.0, 1.0]);
        let piece = Piece::from_points(&points).unwrap();
        let inside = |x: V3| {
            piece
                .normals
                .iter()
                .zip(&piece.offsets)
                .all(|(n, h)| dot(*n, x) <= h + 1e-12)
        };
        for p in &points {
            assert!(inside(*p));
        }
        assert!(!inside([1.05, 0.0, 0.0]));
        assert_eq!(piece.bounds(), ([-1.0, -1.0, -1.0], [1.0, 1.0, 1.0]));
    }

    /// The planes that bound a line's ends are the faces it enters and leaves
    /// by.
    #[test]
    fn line_crossings_name_the_faces_entered_and_left() {
        let piece = Piece::from_points(&cuboid([0.5, 1.0, 1.5])).unwrap();
        let ((from, entry), (to, exit)) = piece.line_crossings([0.1, 0.0, 0.2], 1).unwrap();
        assert_eq!((from, to), (-1.0, 1.0));
        assert_eq!(piece.normals[entry], [0.0, -1.0, 0.0]);
        assert_eq!(piece.normals[exit], [0.0, 1.0, 0.0]);
        assert_eq!(piece.line_interval([0.1, 0.0, 0.2], 1), Some((from, to)));
    }

    #[test]
    fn line_interval_through_a_sphere_is_its_chord() {
        let points = sphere(1.0);
        assert_eq!(points.len(), 2562);
        let piece = Piece::from_points(&support(&points)).unwrap();
        let (from, to) = piece.line_interval([0.6, 0.0, 0.0], 1).unwrap();
        assert!((from + 0.8).abs() < 0.8 * 0.02, "from {from}");
        assert!((to - 0.8).abs() < 0.8 * 0.02, "to {to}");
        assert!(piece.line_interval([1.1, 0.0, 0.0], 1).is_none());
        // The origin's own coordinate along the line does not matter.
        assert_eq!(piece.line_interval([0.6, 5.0, 0.0], 1), Some((from, to)));
    }

    #[test]
    fn poses_compose_and_invert() {
        let mut rng = Rng(12345);
        for _ in 0..100 {
            let p = rng.pose();
            let q = rng.pose();
            let x = [rng.next() * 5.0, rng.next() * 5.0, rng.next() * 5.0];
            assert!(close(p.then(&q).apply(x), p.apply(q.apply(x)), 1e-12));
            assert!(close(p.inverse().apply(p.apply(x)), x, 1e-12));
            assert!(close(p.then(&p.inverse()).apply(x), x, 1e-12));
        }
        // Quarter turn about +Y takes +Z to +X, as Unity's Quaternion.AngleAxis(90, up).
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let turn = Pose {
            position: [0.0; 3],
            rotation: [0.0, h, 0.0, h],
        };
        assert!(close(turn.rotate([0.0, 0.0, 1.0]), [1.0, 0.0, 0.0], 1e-12));
    }

    #[test]
    fn transformed_pieces_bound_the_transformed_points() {
        let mut rng = Rng(777);
        let piece = Piece::from_points(&cuboid([1.0, 0.5, 0.2])).unwrap();
        for _ in 0..20 {
            let pose = rng.pose();
            let moved = piece.transformed(&pose);
            for p in &moved.points {
                assert!(moved
                    .normals
                    .iter()
                    .zip(&moved.offsets)
                    .all(|(n, h)| dot(*n, *p) <= h + 1e-9));
            }
            let centre = pose.apply([0.0; 3]);
            let outside = pose.apply([1.2, 0.0, 0.0]);
            assert!(moved
                .normals
                .iter()
                .zip(&moved.offsets)
                .all(|(n, h)| dot(*n, centre) <= *h));
            assert!(moved
                .normals
                .iter()
                .zip(&moved.offsets)
                .any(|(n, h)| dot(*n, outside) > *h));
        }
    }

    fn thinnest(piece: &Piece) -> f64 {
        (0..piece.offsets.len())
            .map(|k| piece.offsets[k] + piece.offsets[opposites()[k]])
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn degenerate_pieces_are_thickened_not_dropped() {
        // A flat square: thickened to the minimum through its plane.
        let square = [
            [-1.0, -1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
            [-1.0, 1.0, 0.0],
        ];
        let piece = Piece::from_points(&square).unwrap();
        assert!((thinnest(&piece) - MIN_THICKNESS_M).abs() < 1e-12);
        let (lo, hi) = piece.bounds();
        assert!((hi[2] - lo[2] - MIN_THICKNESS_M).abs() < 1e-12);
        assert!(piece.line_interval([0.5, 0.5, 0.0], 2).is_some());

        // A single point: a cube of that edge in its bounds.
        let piece = Piece::from_points(&[[3.0, -2.0, 1.0]]).unwrap();
        assert!((thinnest(&piece) - MIN_THICKNESS_M).abs() < 1e-12);
        let (lo, hi) = piece.bounds();
        for a in 0..3 {
            assert!((hi[a] - lo[a] - MIN_THICKNESS_M).abs() < 1e-12);
        }

        // What no peer may send.
        assert!(Piece::from_points(&[]).is_none());
        assert!(Piece::from_points(&[[f64::NAN, 0.0, 0.0]]).is_none());
        assert!(Piece::from_points(&[[0.0, f64::INFINITY, 0.0]]).is_none());
        assert!(Piece::from_points(&[[0.0, 0.0, MAX_COORD_M * 1.01]]).is_none());
        let many = vec![[0.0; 3]; MAX_POINTS + 1];
        assert!(Piece::from_points(&many).is_none());
        assert!(Piece::from_points(&many[..MAX_POINTS]).is_some());
    }

    /// Review Focus 4: a hostile piece, tiny in every direction and sent with
    /// as many points as allowed, keeps no more than one point per direction.
    #[test]
    fn a_piece_never_holds_more_points_than_directions() {
        let piece = Piece::from_points(&[[0.0; 3]; MAX_POINTS]).unwrap();
        assert!(
            piece.points.len() <= directions().len(),
            "{} points",
            piece.points.len()
        );
        assert!((thinnest(&piece) - MIN_THICKNESS_M).abs() < 1e-12);
        // A tiny sphere of many distinct points: every pair thin, still bounded.
        let tiny: Vec<V3> = sphere(0.001).into_iter().take(MAX_POINTS).collect();
        let piece = Piece::from_points(&tiny).unwrap();
        assert!(piece.points.len() <= directions().len());
        assert!((thinnest(&piece) - MIN_THICKNESS_M).abs() < 1e-12);
        // The points are still inside the piece, and its support.
        for p in &piece.points {
            assert!(piece
                .normals
                .iter()
                .zip(&piece.offsets)
                .all(|(n, h)| dot(*n, *p) <= h + 1e-15));
        }
        for (n, h) in piece.normals.iter().zip(&piece.offsets) {
            let best = piece
                .points
                .iter()
                .map(|p| dot(*n, *p))
                .fold(f64::NEG_INFINITY, f64::max);
            assert_eq!(best, *h);
        }
        assert!(support(&[]).is_empty());
    }

    #[test]
    fn a_line_with_a_coordinate_that_is_not_finite_misses() {
        let piece = Piece::from_points(&cuboid([1.0, 1.0, 1.0])).unwrap();
        assert!(piece.line_interval([f64::NAN, 0.0, 0.0], 1).is_none());
        assert!(piece.line_interval([0.0, 0.0, f64::INFINITY], 1).is_none());
        let moved = piece.transformed(&Pose {
            position: [f64::NAN, 0.0, 0.0],
            ..Pose::IDENTITY
        });
        assert!(moved.line_interval([0.0; 3], 1).is_none());
    }

    #[test]
    fn test_shapes_have_their_dimensions() {
        let (lo, hi) = Piece::from_points(&cylinder(0.625, 2.0, 32))
            .unwrap()
            .bounds();
        assert!((hi[1] - lo[1] - 2.0).abs() < 1e-12 && (hi[0] - 0.625).abs() < 1e-12);
        let (lo, hi) = Piece::from_points(&plate(3.0, 1.0, 0.05)).unwrap().bounds();
        assert_eq!((lo, hi), ([-3.0, -0.5, -0.025], [0.0, 0.5, 0.025]));
        let slices = sears_haack(4.0, 0.5, 20);
        assert_eq!(slices.len(), 20);
        let ys: Vec<f64> = slices.iter().flatten().map(|p| p[1]).collect();
        assert!((ys.iter().cloned().fold(f64::INFINITY, f64::min) + 2.0).abs() < 1e-12);
        assert!((ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max) - 2.0).abs() < 1e-12);
        for s in &slices {
            assert!(Piece::from_points(s).is_some());
        }
    }
}
