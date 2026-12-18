//! Vectors and quaternions as plain arrays, the protocol's axes and KSP's,
//! and what the client knows of a body (its gravity: the client computes
//! its own, architecture §5.11). Rotation: a vessel's attitude is its root
//! part's, `[x, y, z, w]`, taking root axes (protocol axes: right-handed,
//! KSP's Y and Z swapped) into the inertial frame; its angular velocity is
//! inertial.

pub type V3 = [f64; 3];

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
pub fn unit(a: V3) -> V3 {
    let n = norm(a);
    if n == 0.0 {
        [0.0; 3]
    } else {
        scale(a, 1.0 / n)
    }
}

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

// ---- Rotation ------------------------------------------------------------

/// A rotation `[x, y, z, w]`.
pub type Quat = [f64; 4];
pub type Mat = [[f64; 3]; 3];

pub const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

pub fn quat_mul(a: Quat, b: Quat) -> Quat {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

pub fn quat_conj(q: Quat) -> Quat {
    [-q[0], -q[1], -q[2], q[3]]
}

/// `q` of unit length; the identity for one that is not a rotation.
pub fn quat_unit(q: Quat) -> Quat {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n > 0.0 && n.is_finite() {
        q.map(|c| c / n)
    } else {
        IDENTITY
    }
}

/// `v` turned by the unit quaternion `q`: `q v q*`.
pub fn quat_rotate(q: Quat, v: V3) -> V3 {
    let u = [q[0], q[1], q[2]];
    let c = cross(u, v);
    let cc = cross(u, c);
    [v[0] + 2.0 * (q[3] * c[0] + cc[0]), v[1] + 2.0 * (q[3] * c[1] + cc[1]), v[2] + 2.0 * (q[3] * c[2] + cc[2])]
}

/// The rotation by rotation vector `v`: about it, by its length in radians.
pub fn quat_exp(v: V3) -> Quat {
    let angle = norm(v);
    if angle < 1e-15 {
        return IDENTITY;
    }
    let s = (angle / 2.0).sin() / angle;
    [v[0] * s, v[1] * s, v[2] * s, (angle / 2.0).cos()]
}

/// The angle, radians, of the turn from `a` to `b`.
pub fn quat_angle_between(a: Quat, b: Quat) -> f64 {
    let d = quat_mul(quat_unit(b), quat_conj(quat_unit(a)));
    2.0 * norm([d[0], d[1], d[2]]).atan2(d[3].abs())
}

/// A KSP part's rest pose (stock `orgPos`, `orgRot`, KSP part axes, Unity's
/// left-handed quaternion) relative to the root part's, in the root's
/// protocol axes: Y and Z swapped, the quaternion's vector part with them
/// and negated (the swap is a reflection).
pub fn relative_pose(root: (V3, Quat), part: (V3, Quat)) -> (V3, Quat) {
    let (root_position, root_rotation) = (root.0, quat_unit(root.1));
    let in_root = quat_rotate(quat_conj(root_rotation), sub(part.0, root_position));
    let r = quat_mul(quat_conj(root_rotation), quat_unit(part.1));
    ([in_root[0], in_root[2], in_root[1]], [-r[0], -r[2], -r[1], r[3]])
}

/// A polar vector or a point of the root's protocol axes in KSP's (the
/// aerodynamic model's frame, `proto/nova_control.proto` AeroModel): Y and
/// Z swapped. Its own inverse; as `nova_server::aero`'s `polar_swap`.
pub fn to_ksp(v: V3) -> V3 {
    [v[0], v[2], v[1]]
}

/// A polar vector or a point of KSP's axes in the root's protocol axes:
/// [`to_ksp`] again.
pub fn from_ksp_polar(v: V3) -> V3 {
    to_ksp(v)
}

/// An axial vector (an angular velocity, a moment) between KSP's axes and
/// the protocol's, either way: the swap is a reflection, so it is
/// `−(x, z, y)`. Its own inverse; as `nova_server::aero`'s `axial_swap`.
pub fn from_ksp_axial(v: V3) -> V3 {
    [-v[0], -v[2], -v[1]]
}

/// What KSP knows about a celestial body, as KSP would.
#[derive(Copy, Clone, Debug)]
pub struct Body {
    pub index: u32,
    pub mu: f64,
    pub radius: f64,
    /// Sidereal rotation period, seconds.
    pub rotation_period: f64,
}

/// Stock Kerbin; index as in `FlightGlobals.Bodies`.
pub const KERBIN: Body = Body { index: 1, mu: 3.5316e12, radius: 600_000.0, rotation_period: 21_549.425 };

impl Body {
    pub fn gravity(&self, r: V3) -> V3 {
        let d = norm(r);
        scale(r, -self.mu / (d * d * d))
    }

    /// Angular speed about +Z, rad/s.
    pub fn omega(&self) -> f64 {
        std::f64::consts::TAU / self.rotation_period
    }

    /// Velocity of the ground under `r`.
    pub fn surface_velocity(&self, r: V3) -> V3 {
        let w = self.omega();
        [-w * r[1], w * r[0], 0.0]
    }

    /// `r` carried round with the surface for `dt` seconds.
    pub fn rotate_with_surface(&self, r: V3, dt: f64) -> V3 {
        let (s, c) = (self.omega() * dt).sin_cos();
        [c * r[0] - s * r[1], s * r[0] + c * r[1], r[2]]
    }

    /// Specific orbital energy, J/kg.
    pub fn energy(&self, r: V3, v: V3) -> f64 {
        dot(v, v) / 2.0 - self.mu / norm(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_poses_relative_to_the_root_in_protocol_axes() {
        // A part a metre up KSP's Y from a root turned a half turn about
        // KSP's X: below it, in the root's axes, along protocol -Z.
        let (p, q) = relative_pose(([0.0; 3], [1.0, 0.0, 0.0, 0.0]), ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0, 0.0]));
        assert!(norm(sub(p, [0.0, 0.0, -1.0])) < 1e-12, "{p:?}");
        assert!(quat_angle_between(IDENTITY, q) < 1e-12);
    }

    #[test]
    fn the_swap_to_ksp_axes_keeps_cross_products() {
        // A moment r × F worked out in KSP's axes is the protocol's, axially
        // swapped: the swap is a reflection.
        let (r, f) = ([0.3, -1.2, 2.0], [4.0, 0.5, -1.5]);
        let in_ksp = cross(to_ksp(r), to_ksp(f));
        assert!(norm(sub(from_ksp_axial(in_ksp), cross(r, f))) < 1e-12);
        assert_eq!(from_ksp_polar(to_ksp(r)), r);
        assert_eq!(from_ksp_axial(from_ksp_axial(r)), r);
    }

    #[test]
    fn the_ground_moves_with_the_body() {
        let r = [600_000.0, 0.0, 0.0];
        let quarter = KERBIN.rotate_with_surface(r, KERBIN.rotation_period / 4.0);
        assert!(quarter[0].abs() < 1e-6 && (quarter[1] - 600_000.0).abs() < 1e-6);
        let v = KERBIN.surface_velocity(r);
        assert!((v[1] - 174.94).abs() < 0.01, "{v:?}");
    }
}
