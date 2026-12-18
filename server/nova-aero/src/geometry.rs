//! Placements and the shape of a part as a triangle mesh; vectors and
//! poses are [`crate::frame`]'s, re-exported here.
//!
//! A part's shape is a triangle soup in the part's own axes (design
//! Decisions 2, 19): the triangles of KSP's own meshes, each placed in the
//! part by an [`Affine`] map, not required to be closed or consistently
//! wound. Collider primitives become triangles here ([`box_mesh`],
//! [`sphere_mesh`], [`capsule_mesh`]).
//!
//! Every vector is in a part's own axes as KSP has them; a cross product is
//! taken componentwise as Unity's `Vector3.Cross`.

pub use crate::frame::{add, cross, dot, norm, scale, sub, unit, Pose, V3};
use std::collections::BTreeMap;
use std::fmt;

/// The largest coordinate a vertex may have, in the part's axes after its
/// placement.
pub const MAX_COORD_M: f64 = 1000.0;
/// The most triangles one part may have in one state (Decision 19): at least
/// twice the largest stock part's.
pub const MAX_TRIANGLES_PER_PART: usize = 262_144;
/// The most triangles one vessel is voxelised from (Decision 19).
pub const MAX_TRIANGLES_PER_VESSEL: usize = 8_388_608;
/// The bounds on a placement's determinant (Decision 19).
const MIN_DET: f64 = 1e-9;
const MAX_DET: f64 = 1e9;

/// An icosahedron subdivided `levels` times, on the unit sphere: its
/// vertices in a fixed order (the twelve vertices, then each level's edge
/// midpoints in the order the faces are split) and its faces, wound outward.
fn icosphere(levels: u32) -> (Vec<V3>, Vec<[usize; 3]>) {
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
    (vertices, faces)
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

/// An affine map, `x' = m·[x, 1]`: rows of `[linear | translation]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub m: [[f64; 4]; 3],
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        m: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
    };

    /// A point mapped.
    pub fn apply(&self, p: V3) -> V3 {
        let m = &self.m;
        [
            m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + m[0][3],
            m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + m[1][3],
            m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + m[2][3],
        ]
    }

    /// A direction mapped by the linear part only.
    pub fn linear(&self, v: V3) -> V3 {
        let m = &self.m;
        [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
        ]
    }

    /// `self ∘ child`: `self.then(child).apply(x) == self.apply(child.apply(x))`.
    pub fn then(&self, child: &Affine) -> Affine {
        let (a, c) = (&self.m, &child.m);
        let mut m = [[0.0; 4]; 3];
        for (r, row) in m.iter_mut().enumerate() {
            for (k, out) in row.iter_mut().enumerate() {
                *out = a[r][0] * c[0][k] + a[r][1] * c[1][k] + a[r][2] * c[2][k];
            }
            row[3] += a[r][3];
        }
        Affine { m }
    }

    /// The determinant of the linear part.
    pub fn det(&self) -> f64 {
        let m = &self.m;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }

    /// Every entry finite and the determinant's magnitude in `[1e-9, 1e9]`
    /// (Decision 19).
    pub fn is_valid(&self) -> bool {
        if self.m.iter().flatten().any(|e| !e.is_finite()) {
            return false;
        }
        let d = self.det().abs();
        (MIN_DET..=MAX_DET).contains(&d)
    }

    /// The pose as a map: its rotation's matrix, its position the translation.
    pub fn from_pose(p: &Pose) -> Affine {
        let mut m = [[0.0; 4]; 3];
        let columns = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(|e| p.rotate(e));
        for (r, row) in m.iter_mut().enumerate() {
            *row = [columns[0][r], columns[1][r], columns[2][r], p.position[r]];
        }
        Affine { m }
    }

    /// Unity's `Matrix4x4.TRS`: scale, then rotate (a unit quaternion
    /// `[x, y, z, w]`), then translate.
    pub fn from_trs(position: V3, rotation: [f64; 4], scale: V3) -> Affine {
        let mut a = Affine::from_pose(&Pose { position, rotation });
        for row in &mut a.m {
            for c in 0..3 {
                row[c] *= scale[c];
            }
        }
        a
    }
}

/// Why a shape was refused, for a message that names the part or file.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeError(pub String);

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ShapeError {}

/// A part's surface as a triangle soup, in its own axes. Not required to be
/// closed, consistently wound or free of duplicates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartShape {
    pub vertices: Vec<V3>,
    pub triangles: Vec<[u32; 3]>,
}

/// The vertex check of Decision 19.
fn check_vertex(v: &V3) -> Result<(), ShapeError> {
    if v.iter().all(|c| c.is_finite() && c.abs() <= MAX_COORD_M) {
        Ok(())
    } else {
        Err(ShapeError(format!(
            "a vertex {v:?} is not finite or lies beyond {MAX_COORD_M} m"
        )))
    }
}

/// The index check of Decision 19.
fn check_indices(triangles: &[[u32; 3]], vertices: usize) -> Result<(), ShapeError> {
    match triangles
        .iter()
        .find(|t| t.iter().any(|&i| i as usize >= vertices))
    {
        Some(t) => Err(ShapeError(format!(
            "a triangle {t:?} names a vertex beyond the {vertices} given"
        ))),
        None => Ok(()),
    }
}

/// The triangles that have an area, in order.
fn with_area(vertices: &[V3], triangles: impl Iterator<Item = [u32; 3]>) -> Vec<[u32; 3]> {
    triangles
        .filter(|t| {
            let [a, b, c] = t.map(|i| vertices[i as usize]);
            norm(cross(sub(b, a), sub(c, a))) > 0.0
        })
        .collect()
}

impl PartShape {
    /// Checks every vertex (finite, `|c| ≤ MAX_COORD_M`), every index and
    /// the count (`≤ MAX_TRIANGLES_PER_PART`); drops triangles of zero area.
    pub fn new(vertices: Vec<V3>, triangles: Vec<[u32; 3]>) -> Result<PartShape, ShapeError> {
        if triangles.len() > MAX_TRIANGLES_PER_PART {
            return Err(ShapeError(format!(
                "{} triangles, more than {MAX_TRIANGLES_PER_PART}",
                triangles.len()
            )));
        }
        vertices.iter().try_for_each(check_vertex)?;
        check_indices(&triangles, vertices.len())?;
        let triangles = with_area(&vertices, triangles.into_iter());
        Ok(PartShape {
            vertices,
            triangles,
        })
    }

    /// Appends `other` placed by `placement` (refused if it is not
    /// [valid](Affine::is_valid)); a placement with `det < 0` reverses each
    /// triangle's winding. The same checks as [`new`](Self::new) on the
    /// result; on a refusal `self` is unchanged.
    pub fn append(&mut self, other: &PartShape, placement: &Affine) -> Result<(), ShapeError> {
        if !placement.is_valid() {
            return Err(ShapeError(format!(
                "a placement {:?} is not finite or its determinant is outside [{MIN_DET}, {MAX_DET}]",
                placement.m
            )));
        }
        let placed: Vec<V3> = other.vertices.iter().map(|v| placement.apply(*v)).collect();
        placed.iter().try_for_each(check_vertex)?;
        check_indices(&other.triangles, placed.len())?;
        let base = self.vertices.len();
        if base + placed.len() > u32::MAX as usize {
            return Err(ShapeError("too many vertices".into()));
        }
        let flip = placement.det() < 0.0;
        let triangles = with_area(
            &placed,
            other
                .triangles
                .iter()
                .map(|&[a, b, c]| if flip { [a, c, b] } else { [a, b, c] }),
        );
        if self.triangles.len() + triangles.len() > MAX_TRIANGLES_PER_PART {
            return Err(ShapeError(format!(
                "{} triangles, more than {MAX_TRIANGLES_PER_PART}",
                self.triangles.len() + triangles.len()
            )));
        }
        let base = base as u32;
        self.vertices.extend(placed);
        self.triangles
            .extend(triangles.into_iter().map(|t| t.map(|i| i + base)));
        Ok(())
    }

    /// No triangles.
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    /// The sum of the triangles' areas.
    pub fn area_m2(&self) -> f64 {
        (0..self.triangles.len())
            .map(|t| {
                let [a, b, c] = self.corners(t);
                norm(cross(sub(b, a), sub(c, a))) / 2.0
            })
            .sum()
    }

    /// The axis-aligned bounds of the triangles' vertices, `(min, max)`, or
    /// `None` with no triangles.
    pub fn bounds(&self) -> Option<(V3, V3)> {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for t in &self.triangles {
            for &i in t {
                let p = self.vertices[i as usize];
                for a in 0..3 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
            }
        }
        (!self.triangles.is_empty()).then_some((lo, hi))
    }

    /// The triangle's unit normal by its winding, `(b − a) × (c − a)` as
    /// Unity's cross.
    pub fn normal(&self, triangle: usize) -> V3 {
        let [a, b, c] = self.corners(triangle);
        unit(cross(sub(b, a), sub(c, a)))
    }

    /// The triangle's three vertices.
    pub fn corners(&self, triangle: usize) -> [V3; 3] {
        self.triangles[triangle].map(|i| self.vertices[i as usize])
    }

    /// The convex hull of the triangles' vertices, wound outward: how KSP
    /// and PhysX take a mesh collider (KSP makes every one convex), so that
    /// a collider that is only a wall, open at its ends, is the solid it
    /// bounds. The shape as it is when its vertices span no volume (fewer
    /// than four, or all in a plane), or when the hull comes out with an
    /// edge not shared by exactly two of its faces.
    ///
    /// Incremental, the points taken in a fixed order (a sorted, deduplicated
    /// copy), so the same vertices give the same hull, bit for bit. A point
    /// within `1e-9` of the shape's extent of a face's plane is not outside
    /// it. Of more than [`MAX_HULL_POINTS`] distinct points, one is kept in
    /// each occupied cell of a [`HULL_LATTICE`]³ lattice over their box, the
    /// one farthest from the box's middle: a hull inside the true one by no
    /// more than a cell, as PhysX simplifies a collider of more than 255
    /// hull vertices to one of 255.
    pub fn convex_hull(&self) -> PartShape {
        // The vertices the triangles use, each once.
        let mut used = vec![false; self.vertices.len()];
        for t in &self.triangles {
            for &i in t {
                used[i as usize] = true;
            }
        }
        let mut points: Vec<V3> = self
            .vertices
            .iter()
            .zip(&used)
            .filter(|(_, &u)| u)
            .map(|(v, _)| *v)
            .collect();
        if points.len() > MAX_HULL_POINTS {
            points = thinned(&points);
        }
        points.sort_by(lexicographic);
        points.dedup();
        hull_of(&points).unwrap_or_else(|| self.clone())
    }

    /// A shape from vertices and triangles this crate made: valid by
    /// construction.
    fn made(vertices: Vec<V3>, triangles: Vec<[usize; 3]>) -> PartShape {
        PartShape {
            vertices,
            triangles: triangles.into_iter().map(|t| t.map(|i| i as u32)).collect(),
        }
    }
}

/// A box collider as its 12 triangles, wound outward.
pub fn box_mesh(center: V3, size: V3) -> PartShape {
    let mut vertices = Vec::with_capacity(8);
    for k in 0..8 {
        let s = |bit: usize| if k & (1 << bit) != 0 { 0.5 } else { -0.5 };
        vertices.push([
            center[0] + s(0) * size[0],
            center[1] + s(1) * size[1],
            center[2] + s(2) * size[2],
        ]);
    }
    // Vertex k has x from bit 0, y from bit 1, z from bit 2.
    let quads: [[usize; 4]; 6] = [
        [1, 3, 7, 5], // +x
        [0, 4, 6, 2], // −x
        [2, 6, 7, 3], // +y
        [0, 1, 5, 4], // −y
        [4, 5, 7, 6], // +z
        [0, 2, 3, 1], // −z
    ];
    let mut triangles = Vec::with_capacity(12);
    for [a, b, c, d] in quads {
        triangles.push([a, b, c]);
        triangles.push([a, c, d]);
    }
    PartShape::made(vertices, triangles)
}

/// A sphere collider: an icosahedron subdivided twice (320 triangles).
pub fn sphere_mesh(center: V3, radius: f64) -> PartShape {
    icosphere_mesh(center, radius, 2)
}

fn icosphere_mesh(center: V3, radius: f64, levels: u32) -> PartShape {
    let (vertices, faces) = icosphere(levels);
    PartShape::made(
        vertices
            .into_iter()
            .map(|v| add(center, scale(v, radius)))
            .collect(),
        faces,
    )
}

/// A capsule collider: two hemispheres and a 32-segment tube along axis
/// `direction` (0 X, 1 Y, 2 Z, as Unity's), `height` end to end, held to at
/// least `2·radius` as Unity holds it.
pub fn capsule_mesh(center: V3, radius: f64, height: f64, direction: usize) -> PartShape {
    const SEGMENTS: usize = 32;
    const RINGS: usize = 8; // per hemisphere, pole excluded
    let half = (height.max(2.0 * radius) / 2.0 - radius).max(0.0);
    let quarter = std::f64::consts::FRAC_PI_2;
    // From the bottom pole to the top pole.
    let mut profile = vec![(0.0, -half - radius)];
    for k in 1..=RINGS {
        let a = quarter - k as f64 * quarter / RINGS as f64; // from −90° up to 0°
        profile.push((radius * a.cos(), -half - radius * a.sin()));
    }
    for k in 0..RINGS {
        let a = k as f64 * quarter / RINGS as f64; // from 0° up to 90°
        profile.push((radius * a.cos(), half + radius * a.sin()));
    }
    profile.push((0.0, half + radius));
    let shape = revolve(&profile, SEGMENTS);
    // The Y axis carried onto `direction` by a cyclic permutation (a rotation).
    let to_axis = |[x, y, z]: V3| -> V3 {
        match direction {
            0 => [y, z, x],
            2 => [z, x, y],
            _ => [x, y, z],
        }
    };
    PartShape {
        vertices: shape
            .vertices
            .into_iter()
            .map(|v| add(center, to_axis(v)))
            .collect(),
        triangles: shape.triangles,
    }
}

/// A closed body of revolution about +Y, wound outward: `profile` is
/// `(radius, y)` from the bottom to the top; a radius of 0 is a pole, and an
/// end with a radius is closed by a flat cap. `segments` vertices a ring
/// (at least 3), the first at angle 0 on +X, turning toward +Z.
pub fn revolve(profile: &[(f64, f64)], segments: usize) -> PartShape {
    let segments = segments.max(3);
    let mut vertices: Vec<V3> = Vec::new();
    let mut triangles: Vec<[usize; 3]> = Vec::new();
    // Each profile point: the index of its first vertex and whether it is a
    // ring.
    let mut rings: Vec<(usize, bool)> = Vec::new();
    let angle = |j: usize| 2.0 * std::f64::consts::PI * (j % segments) as f64 / segments as f64;
    for &(r, y) in profile {
        let first = vertices.len();
        if r > 0.0 {
            for j in 0..segments {
                vertices.push([r * angle(j).cos(), y, r * angle(j).sin()]);
            }
            rings.push((first, true));
        } else {
            vertices.push([0.0, y, 0.0]);
            rings.push((first, false));
        }
    }
    let at =
        |(first, ring): (usize, bool), j: usize| if ring { first + j % segments } else { first };
    // Caps at an end that is a ring.
    if let (Some(&(r, y)), Some(&bottom)) = (profile.first(), rings.first()) {
        if r > 0.0 {
            let c = vertices.len();
            vertices.push([0.0, y, 0.0]);
            for j in 0..segments {
                triangles.push([c, at(bottom, j), at(bottom, j + 1)]);
            }
        }
    }
    if let (Some(&(r, y)), Some(&top)) = (profile.last(), rings.last()) {
        if r > 0.0 && profile.len() > 1 {
            let c = vertices.len();
            vertices.push([0.0, y, 0.0]);
            for j in 0..segments {
                triangles.push([c, at(top, j + 1), at(top, j)]);
            }
        }
    }
    for w in rings.windows(2) {
        let (lower, upper) = (w[0], w[1]);
        for j in 0..segments {
            let (a, b) = (at(lower, j), at(lower, j + 1));
            let (d, c) = (at(upper, j), at(upper, j + 1));
            match (lower.1, upper.1) {
                (true, true) => {
                    triangles.push([a, d, c]);
                    triangles.push([a, c, b]);
                }
                (true, false) => triangles.push([a, d, b]),
                (false, true) => triangles.push([a, d, c]),
                (false, false) => {}
            }
        }
    }
    PartShape::made(vertices, triangles)
}

/// Meshes of simple shapes, for tests here and in the tasks that build on
/// this crate. Each is a closed, outward-wound mesh unless it says otherwise.
pub mod test_shapes {
    use super::*;

    /// A sphere of radius `r` about the origin: an icosahedron subdivided
    /// four times (2562 vertices, 5120 triangles).
    pub fn sphere(r: f64) -> PartShape {
        icosphere_mesh([0.0; 3], r, 4)
    }

    /// A cylinder of radius `r` and `length` along +Y, centred on the
    /// origin, with its ends.
    pub fn cylinder(r: f64, length: f64, segments: usize) -> PartShape {
        frustum(r, r, -length / 2.0, length / 2.0, segments)
    }

    /// A box of half-extents `half` about the origin.
    pub fn cuboid(half: V3) -> PartShape {
        box_mesh([0.0; 3], scale(half, 2.0))
    }

    /// A frustum about the Y axis: radius `r_bottom` at `y_bottom`, `r_top`
    /// at `y_top`, each ring of `segments` vertices, with its ends (a radius
    /// of 0 is a cone's tip).
    pub fn frustum(
        r_bottom: f64,
        r_top: f64,
        y_bottom: f64,
        y_top: f64,
        segments: usize,
    ) -> PartShape {
        revolve(&[(r_bottom, y_bottom), (r_top, y_top)], segments)
    }

    /// A flat plate laid as a wing panel is (design Decision 9): root at the
    /// origin, `span` along −X, `chord` along Y centred, `thickness` along Z
    /// centred.
    pub fn plate(span: f64, chord: f64, thickness: f64) -> PartShape {
        box_mesh([-span / 2.0, 0.0, 0.0], [span, chord, thickness])
    }

    /// A Sears–Haack body of `length` along Y, centred on the origin, nose at
    /// +Y, radius `r_max·(4ξ(1−ξ))^¾`: one closed body of revolution of
    /// `slices` bands, 24 segments.
    pub fn sears_haack(length: f64, r_max: f64, slices: usize) -> PartShape {
        let radius = |xi: f64| r_max * (4.0 * xi * (1.0 - xi)).max(0.0).powf(0.75);
        let slices = slices.max(1);
        let profile: Vec<(f64, f64)> = (0..=slices)
            .map(|i| {
                let xi = i as f64 / slices as f64;
                let r = if i == 0 || i == slices {
                    0.0
                } else {
                    radius(xi)
                };
                (r, (xi - 0.5) * length)
            })
            .collect();
        revolve(&profile, 24)
    }

    /// An open, one-sided rectangle laid as [`plate`] is, in the plane Z = 0,
    /// wound so its normal is +Z.
    pub fn sheet(span: f64, chord: f64) -> PartShape {
        let h = chord / 2.0;
        PartShape::made(
            vec![
                [-span, -h, 0.0],
                [0.0, -h, 0.0],
                [0.0, h, 0.0],
                [-span, h, 0.0],
            ],
            vec![[0, 1, 2], [0, 2, 3]],
        )
    }

    /// `shape` reflected in the plane X = 0 (x → −x), its winding reversed
    /// so it stays outward.
    pub fn mirrored_x(shape: &PartShape) -> PartShape {
        PartShape {
            vertices: shape.vertices.iter().map(|&[x, y, z]| [-x, y, z]).collect(),
            triangles: shape.triangles.iter().map(|&[a, b, c]| [a, c, b]).collect(),
        }
    }

    /// Several shapes in one part, each at its pose.
    pub fn joined(shapes: &[(PartShape, Pose)]) -> PartShape {
        let mut out = PartShape::default();
        for (shape, pose) in shapes {
            out.append(shape, &Affine::from_pose(pose))
                .expect("test shapes are valid");
        }
        out
    }
}

/// The most distinct points a collider's hull is made from
/// ([`PartShape::convex_hull`]): stock's mesh colliders have a few hundred.
/// Past it the points are thinned on a lattice ([`HULL_LATTICE`]), which
/// bounds the hull's cost, so that a peer's dense mesh (a placement may
/// carry hundreds of thousands of points) cannot stall the core: the hull
/// is made of at most `HULL_LATTICE³` points.
pub const MAX_HULL_POINTS: usize = 2048;
/// The lattice a dense collider's points are thinned on: a cell per
/// sixteenth of its box along each axis.
pub const HULL_LATTICE: usize = 16;

/// `points` thinned to one per occupied cell of a [`HULL_LATTICE`]³
/// lattice over their box: the one farthest from the box's middle, the
/// last in [`lexicographic`] order on a tie, so that their order does not
/// matter.
fn thinned(points: &[V3]) -> Vec<V3> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in points {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    let mid = scale(add(lo, hi), 0.5);
    let g = HULL_LATTICE;
    let cell = |p: &V3| -> usize {
        (0..3).fold(0, |acc, a| {
            let span = hi[a] - lo[a];
            let i = if span > 0.0 {
                (((p[a] - lo[a]) / span * g as f64) as usize).min(g - 1)
            } else {
                0
            };
            acc * g + i
        })
    };
    let mut best: BTreeMap<usize, (f64, V3)> = BTreeMap::new();
    for p in points {
        let d = norm(sub(*p, mid));
        let e = best.entry(cell(p)).or_insert((d, *p));
        if d > e.0 || (d == e.0 && lexicographic(p, &e.1).is_gt()) {
            *e = (d, *p);
        }
    }
    best.into_values().map(|(_, p)| p).collect()
}

/// Points in order of x, then y, then z (`total_cmp`).
fn lexicographic(a: &V3, b: &V3) -> std::cmp::Ordering {
    a.iter()
        .zip(b)
        .map(|(x, y)| x.total_cmp(y))
        .find(|o| o.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// The convex hull of `points` (sorted, distinct), or `None` where it is
/// not a closed solid ([`PartShape::convex_hull`]).
fn hull_of(points: &[V3]) -> Option<PartShape> {
    if points.len() < 4 || points.len() > u32::MAX as usize {
        return None;
    }
    let extent = points
        .iter()
        .flat_map(|p| p.iter())
        .fold(0.0f64, |m, c| m.max(c.abs()));
    let eps = 1e-9 * extent.max(1e-9);
    // The first simplex: the first point, the one farthest from it, the one
    // farthest from their line, the one farthest from their plane.
    let farthest = |key: &dyn Fn(V3) -> f64| -> (usize, f64) {
        let mut best = (0, f64::NEG_INFINITY);
        for (i, p) in points.iter().enumerate() {
            let k = key(*p);
            if k > best.1 {
                best = (i, k);
            }
        }
        best
    };
    let a = 0;
    let (b, d) = farthest(&|p| norm(sub(p, points[a])));
    if d.is_nan() || d <= eps {
        return None;
    }
    let ab = sub(points[b], points[a]);
    let (c, d) = farthest(&|p| norm(cross(ab, sub(p, points[a]))) / norm(ab));
    if d.is_nan() || d <= eps {
        return None;
    }
    let n = unit(cross(ab, sub(points[c], points[a])));
    let (e, d) = farthest(&|p| dot(n, sub(p, points[a])).abs());
    if d.is_nan() || d <= eps {
        return None;
    }
    // Faces wound so that their normal points away from the simplex.
    struct Face {
        v: [usize; 3],
        n: V3,
        off: f64,
    }
    let face = |v: [usize; 3]| -> Option<Face> {
        let n = cross(
            sub(points[v[1]], points[v[0]]),
            sub(points[v[2]], points[v[0]]),
        );
        let len = norm(n);
        if !(len > 0.0 && len.is_finite()) {
            return None;
        }
        let n = scale(n, 1.0 / len);
        Some(Face {
            v,
            n,
            off: dot(n, points[v[0]]),
        })
    };
    let above = |f: &Face, p: V3| dot(f.n, p) - f.off;
    let mut faces: Vec<Face> = Vec::new();
    let inside = scale(
        add(add(points[a], points[b]), add(points[c], points[e])),
        0.25,
    );
    for v in [[a, b, c], [a, b, e], [a, c, e], [b, c, e]] {
        let f = face(v)?;
        faces.push(if above(&f, inside) > 0.0 {
            face([v[0], v[2], v[1]])?
        } else {
            f
        });
    }
    for (i, &p) in points.iter().enumerate() {
        if [a, b, c, e].contains(&i) {
            continue;
        }
        let visible: Vec<bool> = faces.iter().map(|f| above(f, p) > eps).collect();
        if !visible.iter().any(|&v| v) {
            continue;
        }
        // The horizon: the visible faces' edges whose other face is not
        // visible, each kept in its face's winding.
        let mut edges = std::collections::BTreeSet::new();
        for (f, _) in faces.iter().zip(&visible).filter(|(_, &v)| v) {
            for k in 0..3 {
                edges.insert((f.v[k], f.v[(k + 1) % 3]));
            }
        }
        let mut kept: Vec<Face> = Vec::with_capacity(faces.len());
        let mut horizon = Vec::new();
        for (f, v) in faces.into_iter().zip(visible) {
            if v {
                for k in 0..3 {
                    let (x, y) = (f.v[k], f.v[(k + 1) % 3]);
                    if !edges.contains(&(y, x)) {
                        horizon.push((x, y));
                    }
                }
            } else {
                kept.push(f);
            }
        }
        for (x, y) in horizon {
            kept.push(face([x, y, i])?);
        }
        faces = kept;
    }
    // A closed hull: every edge in two faces, once each way.
    let mut edges = std::collections::BTreeMap::new();
    for f in &faces {
        for k in 0..3 {
            *edges.entry((f.v[k], f.v[(k + 1) % 3])).or_insert(0u32) += 1;
        }
    }
    if edges
        .iter()
        .any(|(&(x, y), &count)| count != 1 || edges.get(&(y, x)) != Some(&1))
    {
        return None;
    }
    // Only the points the faces use, in order.
    let mut index = vec![u32::MAX; points.len()];
    let mut vertices = Vec::new();
    for f in &faces {
        for &v in &f.v {
            if index[v] == u32::MAX {
                index[v] = vertices.len() as u32;
                vertices.push(points[v]);
            }
        }
    }
    let triangles = faces.iter().map(|f| f.v.map(|v| index[v])).collect();
    Some(PartShape {
        vertices,
        triangles,
    })
}

#[cfg(test)]
mod tests {
    use super::test_shapes::*;
    use super::*;
    use std::f64::consts::PI;

    /// A fixed xorshift stream in [-1, 1).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
        }
        fn pose(&mut self) -> Pose {
            let q = [self.next(), self.next(), self.next(), self.next()];
            let n = (q.iter().map(|c| c * c).sum::<f64>()).sqrt();
            Pose {
                position: [self.next() * 10.0, self.next() * 10.0, self.next() * 10.0],
                rotation: [q[0] / n, q[1] / n, q[2] / n, q[3] / n],
            }
        }
        fn affine(&mut self) -> Affine {
            let mut m = [[0.0; 4]; 3];
            for row in &mut m {
                for e in row.iter_mut() {
                    *e = self.next() * 3.0;
                }
            }
            Affine { m }
        }
    }

    /// The volume a closed, outward-wound shape encloses (the divergence
    /// theorem over its triangles).
    fn enclosed_volume(s: &PartShape) -> f64 {
        (0..s.triangles.len())
            .map(|t| {
                let [a, b, c] = s.corners(t);
                dot(a, cross(b, c)) / 6.0
            })
            .sum()
    }

    /// Every directed edge once, and its reverse once: a closed surface.
    fn each_edge_twice(s: &PartShape) -> bool {
        let mut edges = BTreeMap::new();
        for t in &s.triangles {
            for k in 0..3 {
                *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
            }
        }
        edges
            .iter()
            .all(|(&(a, b), &n)| n == 1 && edges.get(&(b, a)) == Some(&1))
    }

    /// AERO-3, the shape the air sees: a mesh collider is the convex solid
    /// it bounds, as KSP and PhysX take it. The hull of a cube's corners
    /// with points inside it is the unit cube, closed and wound outward;
    /// of a twelve-sided wall with no end caps (stock's tank colliders),
    /// the prism it bounds.
    #[test]
    fn a_convex_hull_is_the_solid_its_points_bound() {
        let mut rng = Rng(7);
        let mut cube = box_mesh([0.5; 3], [1.0; 3]);
        let base = cube.vertices.len() as u32;
        for _ in 0..50 {
            cube.vertices.push([
                0.5 + 0.4 * rng.next(),
                0.5 + 0.4 * rng.next(),
                0.5 + 0.4 * rng.next(),
            ]);
        }
        cube.triangles
            .extend((0..48).map(|k| [base + k, base + k + 1, base + k + 2]));
        let h = cube.convex_hull();
        assert!(each_edge_twice(&h));
        assert!(
            (enclosed_volume(&h) - 1.0).abs() < 1e-12,
            "{}",
            enclosed_volume(&h)
        );
        assert!(h.vertices.len() == 8, "{}", h.vertices.len());

        // A wall: twelve quads around Y, no caps.
        let (r, len, sides) = (0.625, 1.875, 12);
        let mut wall = PartShape::default();
        for k in 0..sides {
            let ang = |k: usize| 2.0 * PI * (k % sides) as f64 / sides as f64;
            let at = |k: usize, y: f64| [r * ang(k).cos(), y, r * ang(k).sin()];
            let v = wall.vertices.len() as u32;
            wall.vertices
                .extend([at(k, 0.0), at(k + 1, 0.0), at(k + 1, len), at(k, len)]);
            wall.triangles
                .extend([[v, v + 2, v + 1], [v, v + 3, v + 2]]);
        }
        assert!(!each_edge_twice(&wall));
        let h = wall.convex_hull();
        assert!(each_edge_twice(&h));
        let prism = 0.5 * sides as f64 * r * r * (2.0 * PI / sides as f64).sin() * len;
        assert!(
            (enclosed_volume(&h) - prism).abs() < 1e-9 * prism,
            "{} vs {prism}",
            enclosed_volume(&h)
        );
    }

    /// The hull of a cloud of points has parry's volume, and the same
    /// vertices in another order give the same hull, bit for bit.
    #[test]
    fn a_convex_hull_has_parry_s_volume_and_does_not_depend_on_order() {
        use parry3d_f64::math::Vector;
        let mut rng = Rng(42);
        for n in [4usize, 10, 100, 1000] {
            let points: Vec<V3> = (0..n)
                .map(|_| [rng.next() * 3.0, rng.next(), rng.next() * 0.5])
                .collect();
            let shape = PartShape {
                vertices: points.clone(),
                triangles: (0..n as u32)
                    .map(|i| [i, (i + 1) % n as u32, (i + 2) % n as u32])
                    .collect(),
            };
            let h = shape.convex_hull();
            assert!(each_edge_twice(&h), "{n} points");
            let pv: Vec<Vector> = points
                .iter()
                .map(|p| Vector::new(p[0], p[1], p[2]))
                .collect();
            let (v, t) = parry3d_f64::transformation::convex_hull(&pv);
            let theirs = PartShape {
                vertices: v.iter().map(|p| [p.x, p.y, p.z]).collect(),
                triangles: t,
            };
            let (ours, parry) = (enclosed_volume(&h), enclosed_volume(&theirs));
            assert!(
                (ours - parry).abs() <= 1e-9 * parry.abs(),
                "{n} points: {ours} vs {parry}"
            );
            let mut reversed = shape.clone();
            reversed.vertices.reverse();
            for t in &mut reversed.triangles {
                *t = t.map(|i| n as u32 - 1 - i);
            }
            assert_eq!(reversed.convex_hull(), h);
        }
    }

    /// A dense collider (an icosphere of 2,562 vertices, over
    /// [`MAX_HULL_POINTS`]) is still hulled, from the points kept: closed,
    /// and inside the sphere by little.
    #[test]
    fn a_dense_collider_is_hulled_from_some_of_its_points() {
        let ball = sphere(1.0);
        assert!(ball.vertices.len() > MAX_HULL_POINTS);
        let h = ball.convex_hull();
        assert!(each_edge_twice(&h));
        assert!(h.vertices.len() <= MAX_HULL_POINTS);
        let v = enclosed_volume(&h);
        let full = enclosed_volume(&PartShape {
            vertices: ball.vertices.clone(),
            triangles: ball.triangles.clone(),
        });
        assert!(
            v <= full * (1.0 + 1e-12) && v > 0.99 * full,
            "{v} against {full}"
        );
    }

    /// A cloud far past [`MAX_HULL_POINTS`] (200,000 points filling a
    /// unit cube) is hulled from at most `HULL_LATTICE³` of them: closed,
    /// within the cube, and filling most of it.
    #[test]
    fn a_huge_cloud_is_thinned_before_it_is_hulled() {
        let mut rng = Rng(99);
        let n = 200_000u32;
        let cloud = PartShape {
            vertices: (0..n)
                .map(|_| [rng.next() * 0.5, rng.next() * 0.5, rng.next() * 0.5])
                .collect(),
            triangles: (0..n).map(|i| [i, (i + 1) % n, (i + 2) % n]).collect(),
        };
        let h = cloud.convex_hull();
        assert!(each_edge_twice(&h));
        assert!(h.vertices.len() <= HULL_LATTICE.pow(3));
        let v = enclosed_volume(&h);
        assert!(v <= 1.0 && v > 0.8, "{v}");
    }

    /// Points in a plane bound no solid: the shape is kept as it is.
    #[test]
    fn a_flat_shape_has_no_hull_of_its_own() {
        let plate = PartShape {
            vertices: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        assert_eq!(plate.convex_hull(), plate);
        assert_eq!(PartShape::default().convex_hull(), PartShape::default());
    }

    fn close(a: V3, b: V3, tol: f64) -> bool {
        norm(sub(a, b)) <= tol
    }

    /// The volume a mesh encloses, by the divergence theorem: positive for a
    /// closed mesh wound outward.
    fn signed_volume(s: &PartShape) -> f64 {
        (0..s.triangles.len())
            .map(|t| {
                let [a, b, c] = s.corners(t);
                dot(a, cross(b, c)) / 6.0
            })
            .sum()
    }

    /// Every edge is used once in each direction: the mesh is closed and
    /// consistently wound.
    fn is_closed(s: &PartShape) -> bool {
        let mut edges: BTreeMap<(u32, u32), i32> = BTreeMap::new();
        for &[a, b, c] in &s.triangles {
            for (p, q) in [(a, b), (b, c), (c, a)] {
                *edges.entry((p.min(q), p.max(q))).or_default() += if p < q { 1 } else { -1 };
            }
        }
        edges.values().all(|&n| n == 0)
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

    /// Decision 2: placements compose as maps do, a pose's map is the pose,
    /// TRS is Unity's, and a mirroring placement keeps a mesh outward.
    #[test]
    fn affines_compose_invert_and_mirror() {
        let mut rng = Rng(777);
        for _ in 0..100 {
            let (a, b) = (rng.affine(), rng.affine());
            let x = [rng.next() * 5.0, rng.next() * 5.0, rng.next() * 5.0];
            assert!(close(a.then(&b).apply(x), a.apply(b.apply(x)), 1e-12));
            assert!(
                (a.then(&b).det() - a.det() * b.det()).abs()
                    <= 1e-9 * (1.0 + (a.det() * b.det()).abs())
            );
            assert!(close(
                a.linear(x),
                sub(a.apply(x), a.apply([0.0; 3])),
                1e-12
            ));
            let p = rng.pose();
            assert!(close(Affine::from_pose(&p).apply(x), p.apply(x), 1e-12));
            // A pose's inverse undoes its map.
            let back = Affine::from_pose(&p.inverse()).then(&Affine::from_pose(&p));
            assert!(close(back.apply(x), x, 1e-12));
            assert!((Affine::from_pose(&p).det() - 1.0).abs() < 1e-12);
        }
        assert_eq!(Affine::IDENTITY.then(&Affine::IDENTITY), Affine::IDENTITY);
        // TRS: scale first, then rotate, then translate.
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let trs = Affine::from_trs([1.0, 2.0, 3.0], [0.0, h, 0.0, h], [2.0, 3.0, 4.0]);
        assert!(close(trs.apply([0.0, 0.0, 1.0]), [5.0, 2.0, 3.0], 1e-12));
        assert!(close(trs.apply([0.0, 1.0, 0.0]), [1.0, 5.0, 3.0], 1e-12));
        assert!((trs.det() - 24.0).abs() < 1e-12);
        // What is not a placement.
        let mut nan = Affine::IDENTITY;
        nan.m[1][3] = f64::NAN;
        let flat = Affine::from_trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0]);
        let huge = Affine::from_trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], [1e4, 1e4, 1e4]);
        assert!(!nan.is_valid() && !flat.is_valid() && !huge.is_valid());
        assert!(Affine::IDENTITY.is_valid());
        // A mirror reverses the winding, so the mesh stays outward.
        let mirror = Affine::from_trs([0.0; 3], [0.0, 0.0, 0.0, 1.0], [-1.0, 1.0, 1.0]);
        let body = frustum(0.5, 0.2, 0.0, 1.0, 16);
        let mut m = PartShape::default();
        m.append(&body, &mirror).unwrap();
        assert!(is_closed(&m));
        assert!((signed_volume(&m) - signed_volume(&body)).abs() < 1e-12);
        assert!(signed_volume(&m) > 0.0);
        assert_eq!(m, mirrored_x(&body));
    }

    /// Decision 2: the collider primitives are closed, wound outward and of
    /// their size.
    #[test]
    fn collider_primitives_are_closed_and_sized() {
        let b = box_mesh([1.0, -2.0, 0.5], [1.0, 2.0, 3.0]);
        assert_eq!(b.triangles.len(), 12);
        assert!(is_closed(&b));
        assert_eq!(b.area_m2(), 2.0 * (2.0 + 3.0 + 6.0));
        assert!((signed_volume(&b) - 6.0).abs() < 1e-12);
        assert_eq!(b.bounds(), Some(([0.5, -3.0, -1.0], [1.5, -1.0, 2.0])));

        let r = 0.7;
        let s = sphere_mesh([0.0, 1.0, 0.0], r);
        assert_eq!(s.triangles.len(), 320);
        assert!(is_closed(&s));
        assert!(signed_volume(&s) > 0.0);
        let want = 4.0 * PI * r * r;
        assert!(
            (s.area_m2() / want - 1.0).abs() < 0.02,
            "sphere {}",
            s.area_m2()
        );

        for direction in 0..3 {
            let (r, h) = (0.5, 3.0);
            let c = capsule_mesh([0.0; 3], r, h, direction);
            assert!(is_closed(&c));
            assert!(signed_volume(&c) > 0.0);
            let want = 4.0 * PI * r * r + 2.0 * PI * r * (h - 2.0 * r);
            assert!(
                (c.area_m2() / want - 1.0).abs() < 0.02,
                "capsule {}",
                c.area_m2()
            );
            let (lo, hi) = c.bounds().unwrap();
            assert!((hi[direction] - lo[direction] - h).abs() < 1e-12);
        }
        // A height under the diameter is a sphere, as Unity holds it.
        let c = capsule_mesh([0.0; 3], 0.5, 0.2, 1);
        let (lo, hi) = c.bounds().unwrap();
        assert!((hi[1] - lo[1] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn test_shapes_are_closed_and_have_their_dimensions() {
        for s in [
            sphere(1.0),
            cylinder(0.625, 2.0, 32),
            cuboid([0.5, 1.0, 1.5]),
            frustum(0.5, 0.0, -1.0, 1.0, 16),
            plate(3.0, 1.0, 0.05),
            sears_haack(4.0, 0.5, 20),
        ] {
            assert!(is_closed(&s));
            assert!(signed_volume(&s) > 0.0);
        }
        assert_eq!(sphere(1.0).vertices.len(), 2562);
        let (lo, hi) = cylinder(0.625, 2.0, 32).bounds().unwrap();
        assert!((hi[1] - lo[1] - 2.0).abs() < 1e-12 && (hi[0] - 0.625).abs() < 1e-12);
        assert_eq!(
            plate(3.0, 1.0, 0.05).bounds(),
            Some(([-3.0, -0.5, -0.025], [0.0, 0.5, 0.025]))
        );
        let (lo, hi) = sears_haack(4.0, 0.5, 20).bounds().unwrap();
        assert!((lo[1] + 2.0).abs() < 1e-12 && (hi[1] - 2.0).abs() < 1e-12);
        let sheet = sheet(4.0, 1.0);
        assert_eq!(sheet.area_m2(), 4.0);
        assert_eq!(sheet.normal(0), [0.0, 0.0, 1.0]);
        let two = joined(&[
            (cuboid([0.5; 3]), Pose::IDENTITY),
            (
                cuboid([0.5; 3]),
                Pose {
                    position: [3.0, 0.0, 0.0],
                    ..Pose::IDENTITY
                },
            ),
        ]);
        assert_eq!(two.triangles.len(), 24);
        assert_eq!(two.bounds(), Some(([-0.5; 3], [3.5, 0.5, 0.5])));
    }

    /// Review Focus 4, Decision 19: what no peer may send is refused; a
    /// triangle of no area is dropped.
    #[test]
    fn invalid_shapes_are_refused() {
        let tri = vec![[0, 1, 2]];
        let ok = vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        assert!(PartShape::new(ok.clone(), tri.clone()).is_ok());
        let mut nan = ok.clone();
        nan[1][2] = f64::NAN;
        assert!(PartShape::new(nan, tri.clone()).is_err());
        let mut far = ok.clone();
        far[2][0] = MAX_COORD_M * 1.01;
        assert!(PartShape::new(far, tri.clone()).is_err());
        assert!(PartShape::new(ok.clone(), vec![[0, 1, 3]]).is_err());
        let line = vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]];
        assert!(PartShape::new(line, tri.clone()).unwrap().is_empty());
        // A placement that would carry a vertex too far is refused, and the
        // shape is unchanged.
        let mut s = PartShape::new(ok.clone(), tri.clone()).unwrap();
        let before = s.clone();
        let away = Affine::from_trs([MAX_COORD_M, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0; 3]);
        assert!(s.append(&before, &away).is_err());
        assert_eq!(s, before);
        assert_eq!(s.normal(0), [0.0, 0.0, 1.0]);
        // A shape built around `new` with an index out of range is refused
        // by `append` with the same check.
        let bad = PartShape {
            vertices: ok.clone(),
            triangles: vec![[0, 1, 3]],
        };
        assert!(s.append(&bad, &Affine::IDENTITY).is_err());
        assert_eq!(s, before);
    }
}
