//! The stand-in for KSP's physics: a point mass under one body's gravity, a
//! thrust force and the aerodynamic force, and a rigid body turning under
//! the torques of the actuators the server sets and the aerodynamic
//! moment. No collision.
//!
//! Rotation: a vessel's attitude is its root part's, `[x, y, z, w]`, taking
//! root axes (protocol axes: right-handed, KSP's Y and Z swapped) into the
//! inertial frame; its angular velocity is inertial. Its inertia is each
//! part a uniform 1.25 m cube at its current mass, centred on its rest
//! pose (the client knows no part's size), plus the parallel-axis terms.
//! The actuators' geometry is [`ACTUATORS`], KSP's measure of the fixture
//! parts as the client reports it in `ReportPartGeometry`.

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

fn mat_vec(m: &Mat, v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

/// The inverse of a symmetric positive inertia tensor; `None` if it has none.
fn inverse(m: &Mat) -> Option<Mat> {
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if !(det.is_finite() && det > 0.0) {
        return None;
    }
    let c = |r: usize, s: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (s1, s2) = ((s + 1) % 3, (s + 2) % 3);
        m[r1][s1] * m[r2][s2] - m[r1][s2] * m[r2][s1]
    };
    let mut out = [[0.0; 3]; 3];
    for (r, row) in out.iter_mut().enumerate() {
        for (s, v) in row.iter_mut().enumerate() {
            *v = c(s, r) / det;
        }
    }
    Some(out)
}

/// What a part is for the rigid body: its mass, kg, and its rest pose in
/// root axes.
#[derive(Clone, Copy, Debug)]
pub struct Mass {
    pub kg: f64,
    pub position: V3,
}

/// Edge of the cube each part is taken to be, metres.
pub const PART_SIZE: f64 = 1.25;

/// Total mass, centre of mass and inertia about it, root axes.
pub fn mass_properties(parts: &[Mass]) -> (f64, V3, Mat) {
    let total: f64 = parts.iter().map(|p| p.kg).sum();
    if !(total > 0.0) {
        return (0.0, [0.0; 3], [[0.0; 3]; 3]);
    }
    let com = parts.iter().fold([0.0; 3], |c, p| add(c, scale(p.position, p.kg / total)));
    let mut inertia = [[0.0; 3]; 3];
    for p in parts {
        let own = p.kg * PART_SIZE * PART_SIZE / 6.0;
        let d = sub(p.position, com);
        for a in 0..3 {
            for b in 0..3 {
                let diagonal = if a == b { own + p.kg * dot(d, d) } else { 0.0 };
                inertia[a][b] += diagonal - p.kg * d[a] * d[b];
            }
        }
    }
    (total, com, inertia)
}

/// The longest turn one substep of [`turn`] makes, radians.
const MAX_TURN: f64 = 0.01;

/// One step of a rigid body's rotation: `rotation` and `angular_velocity`
/// (inertial) after `dt` under `torque` (root axes), with `inertia` (root
/// axes) about its centre of mass. The torque changes the angular momentum;
/// the attitude follows the momentum, the inertia tensor turning with the
/// body, in substeps small enough for a fast spin. A body with no inertia
/// keeps its spin.
pub fn turn(rotation: Quat, angular_velocity: V3, inertia: &Mat, torque: V3, dt: f64) -> (Quat, V3) {
    let mut q = quat_unit(rotation);
    let Some(inv) = inverse(inertia) else {
        return (quat_unit(quat_mul(quat_exp(scale(angular_velocity, dt)), q)), angular_velocity);
    };
    let world_omega = |q: Quat, l: V3| quat_rotate(q, mat_vec(&inv, quat_rotate(quat_conj(q), l)));
    let momentum = quat_rotate(q, mat_vec(inertia, quat_rotate(quat_conj(q), angular_velocity)));
    let l = add(momentum, scale(quat_rotate(q, torque), dt));
    let steps = ((norm(world_omega(q, l)) * dt / MAX_TURN).ceil() as usize).clamp(1, 10_000);
    let h = dt / steps as f64;
    for _ in 0..steps {
        // Midpoint: the spin half a substep on.
        let half = quat_unit(quat_mul(quat_exp(scale(world_omega(q, l), h / 2.0)), q));
        q = quat_unit(quat_mul(quat_exp(scale(world_omega(half, l), h)), q));
    }
    (q, world_omega(q, l))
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

// ---- The fixture parts' actuators, as KSP measures them -------------------

/// A nozzle: where it is and the way its exhaust leaves (thrust is
/// opposite), part axes, protocol convention.
#[derive(Clone, Copy, Debug)]
pub struct Nozzle {
    pub position: V3,
    pub direction: V3,
}

/// A gimbal: its pivot and the axes it turns the thrust about, part axes.
#[derive(Clone, Copy, Debug)]
pub struct Gimbal {
    pub pivot: V3,
    pub x: V3,
    pub y: V3,
}

/// What KSP measures of one part's actuators (`ReportPartGeometry`). How
/// hard each pushes is the server's to say (`PartOutput.thrust`,
/// `rcs_thrust`).
#[derive(Clone, Debug)]
pub struct Actuator {
    pub part: &'static str,
    pub rcs_nozzles: Vec<Nozzle>,
    pub thrusts: Vec<Nozzle>,
    pub gimbal: Option<Gimbal>,
    /// A reaction wheel: no geometry, only its pose is reported.
    pub wheel: bool,
}

/// The fixture parts' actuators: an RCS block with a nozzle at its centre
/// each way along each of its axes; the
/// gimballed engine's one thrust transform a metre below its origin, its
/// gimbal half way; the wheel probe core.
pub fn actuators() -> Vec<Actuator> {
    let six = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];
    vec![
        Actuator {
            part: "rcsBlock",
            rcs_nozzles: six.iter().map(|d| Nozzle { position: [0.0; 3], direction: *d }).collect(),
            thrusts: vec![],
            gimbal: None,
            wheel: false,
        },
        Actuator {
            part: "gimbalEngine",
            rcs_nozzles: vec![],
            thrusts: vec![Nozzle { position: [0.0, 0.0, -1.0], direction: [0.0, 0.0, -1.0] }],
            gimbal: Some(Gimbal { pivot: [0.0, 0.0, -0.5], x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0] }),
            wheel: false,
        },
        Actuator { part: "wheelCore", rcs_nozzles: vec![], thrusts: vec![], gimbal: None, wheel: true },
    ]
}

/// The table above as KSP reports it.
pub fn geometry_report() -> nova_proto::control::ReportPartGeometry {
    use nova_proto::control as cp;
    let v = |a: V3| Some(cp::Vec3d { x: a[0], y: a[1], z: a[2] });
    let nozzle = |n: &Nozzle| cp::Nozzle { position: v(n.position), direction: v(n.direction) };
    cp::ReportPartGeometry {
        parts: actuators()
            .iter()
            .filter(|a| !a.wheel)
            .map(|a| cp::PartGeometry {
                name: a.part.into(),
                rcs_nozzles: a.rcs_nozzles.iter().map(nozzle).collect(),
                thrusts: a.thrusts.iter().map(nozzle).collect(),
                has_gimbal: a.gimbal.is_some(),
                gimbal_pivot: a.gimbal.and_then(|g| v(g.pivot)),
                gimbal_x: a.gimbal.and_then(|g| v(g.x)),
                gimbal_y: a.gimbal.and_then(|g| v(g.y)),
                ..Default::default()
            })
            .collect(),
        meshes: vec![],
    }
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

/// One step of velocity Verlet under gravity plus a constant thrust
/// acceleration `a_thrust` (already divided by mass).
pub fn step(body: &Body, r: V3, v: V3, a_thrust: V3, dt: f64) -> (V3, V3) {
    let a0 = add(body.gravity(r), a_thrust);
    let r1 = add(r, add(scale(v, dt), scale(a0, 0.5 * dt * dt)));
    let a1 = add(body.gravity(r1), a_thrust);
    let v1 = add(v, scale(add(a0, a1), 0.5 * dt));
    (r1, v1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_coasting_orbit_conserves_energy_and_angular_momentum() {
        let mut r = [700_000.0, 0.0, 0.0];
        let mut v = [0.0, 2400.0, 300.0];
        let e0 = KERBIN.energy(r, v);
        let h0 = r[0] * v[1] - r[1] * v[0];
        for _ in 0..50_000 {
            (r, v) = step(&KERBIN, r, v, [0.0; 3], 0.02);
        }
        assert!(((KERBIN.energy(r, v) - e0) / e0).abs() < 1e-7);
        assert!(((r[0] * v[1] - r[1] * v[0] - h0) / h0).abs() < 1e-9);
    }

    #[test]
    fn thrust_in_free_space_gives_the_ideal_velocity_change() {
        // Far from the body gravity is negligible; a = F/m exactly.
        let far = Body { mu: 0.0, ..KERBIN };
        let (_, v) = (0..500).fold(([1e9, 0.0, 0.0], [0.0; 3]), |(r, v), _| step(&far, r, v, [0.0, 3.0, 0.0], 0.02));
        assert!((v[1] - 30.0).abs() < 1e-9);
    }

    #[test]
    fn a_free_spin_keeps_its_momentum_and_energy() {
        let inertia = [[100.0, 5.0, 0.0], [5.0, 200.0, -10.0], [0.0, -10.0, 300.0]];
        let (mut q, mut w) = (quat_exp([0.3, -0.2, 0.9]), [0.4, 0.7, -0.3]);
        let momentum = |q: Quat, w: V3| quat_rotate(q, mat_vec(&inertia, quat_rotate(quat_conj(q), w)));
        let energy = |q: Quat, w: V3| dot(w, momentum(q, w)) / 2.0;
        let (l0, e0) = (momentum(q, w), energy(q, w));
        for _ in 0..2000 {
            (q, w) = turn(q, w, &inertia, [0.0; 3], 0.02);
        }
        assert!(norm(sub(momentum(q, w), l0)) < 1e-9 * norm(l0), "{:?} vs {l0:?}", momentum(q, w));
        assert!(((energy(q, w) - e0) / e0).abs() < 1e-3, "{} vs {e0}", energy(q, w));
    }

    #[test]
    fn a_torque_spins_the_body_up_about_its_axis() {
        // Root turned a quarter about inertial x: its y is inertial z.
        let q0 = quat_exp([std::f64::consts::FRAC_PI_2, 0.0, 0.0]);
        let inertia = [[100.0, 0.0, 0.0], [0.0, 200.0, 0.0], [0.0, 0.0, 300.0]];
        let (mut q, mut w) = (q0, [0.0; 3]);
        for _ in 0..50 {
            (q, w) = turn(q, w, &inertia, [0.0, 50.0, 0.0], 0.02);
        }
        assert!(norm(sub(w, [0.0, 0.0, 0.25])) < 1e-9, "{w:?}");
        // Half of w t, give or take the first step's lag.
        assert!((quat_angle_between(q0, q) - 0.125).abs() < 0.003, "{}", quat_angle_between(q0, q));
    }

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
