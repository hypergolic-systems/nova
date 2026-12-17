//! Vectors and rigid poses: the frame arithmetic the evaluator shares with
//! the build (std only, Decision 1; mirrored in C#). Every vector is in a
//! part's own axes as KSP has them; a cross product is taken componentwise
//! as Unity's `Vector3.Cross`.

/// A point or vector, metres unless said otherwise.
pub type V3 = [f64; 3];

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
