//! What the autopilot is told of the vessel: nothing that the server's
//! snapshot and response model (`proto/nova_realtime.proto`) do not carry,
//! but the ground's height and the vessel's foot, which the caller measures.

use nova_sim::Vec3d;

/// The body the vessel is at. Constant over a flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// Gravitational parameter, m³/s².
    pub mu: f64,
    /// The radius heights of ground are counted from (the sea's), m.
    pub radius: f64,
    /// How fast it turns about +Z, rad/s.
    pub spin: f64,
    /// How far it had turned at UT 0, rad: longitude 0 was this far from
    /// inertial +X toward +Y.
    pub angle_at_zero: f64,
}

/// Principal moments of inertia about the centre of mass, as the response
/// model gives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inertia {
    /// kg m².
    pub principal: Vec3d,
    /// The rotation taking the principal axes into root axes.
    pub axes: [f64; 4],
}

/// The most torque the vessel can give about each control axis (pitch, yaw,
/// roll), each way, N m, all >= 0: its attitude authority (CTL-5) now, at
/// the thrust it has now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Torque {
    pub positive: [f64; 3],
    pub negative: [f64; 3],
}

/// The vessel at one tick. All of it is of the same moment, `ut`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VesselState {
    /// UT, s.
    pub ut: f64,
    pub body: Body,
    /// The root part's origin, inertial, m (the snapshot's).
    pub position: Vec3d,
    /// Its velocity, inertial, m/s (the snapshot's).
    pub velocity: Vec3d,
    /// Root axes into inertial, `[x, y, z, w]`.
    pub rotation: [f64; 4],
    /// Inertial, right-handed, rad/s.
    pub angular_velocity: Vec3d,
    /// kg.
    pub mass: f64,
    /// Root axes, from the root part's origin, m.
    pub centre_of_mass: Vec3d,
    pub inertia: Inertia,
    /// The control point's axes: the rotation taking them into root axes.
    /// The identity when the vessel is controlled from its root part, as
    /// long as that part has no control direction of its own.
    pub control: [f64; 4],
    /// The force the vessel's engines would give at full throttle now, root
    /// axes, N: its size is what the throttle is a share of, its direction
    /// (not quite the stack's axis where the gimbals stand off centre to
    /// push through the centre of mass, CTL-15) is what is pointed. Zero
    /// with no engine lit. [`VesselState::set_response`] reads it from the
    /// response model.
    pub thrust: Vec3d,
    pub torque: Torque,
    /// The point of the vessel that meets the ground first when it stands
    /// upright, root axes, m: for a vessel on its engine bell, the middle of
    /// the bell's rim. Measured while it stands: the root's height above
    /// the ground, down the stack.
    pub foot: Vec3d,
    /// The ground's height under the vessel, m above `body.radius`: the
    /// top of whatever it would land on, scenery included.
    pub ground: f64,
    /// Any part touches anything. A late flag is allowed for: see
    /// [`crate::Program::Descend`].
    pub contact: bool,
}

/// `v` turned by the rotation `q`.
pub(crate) fn rotate(q: [f64; 4], v: Vec3d) -> Vec3d {
    let u = Vec3d::new(q[0], q[1], q[2]);
    let c = u.cross(v);
    v + (c * q[3] + u.cross(c)) * 2.0
}

pub(crate) fn conj(q: [f64; 4]) -> [f64; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

pub(crate) fn finite(v: Vec3d) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

impl Body {
    /// `body`, turning as the server turns it.
    pub fn of(body: &nova_sim::Body) -> Body {
        let r = &body.rotation;
        let spin = if r.rotates && r.period_seconds != 0.0 { std::f64::consts::TAU / r.period_seconds } else { 0.0 };
        Body { mu: body.mu, radius: body.radius, spin, angle_at_zero: r.initial_rotation_rad }
    }

    /// Gravity at `position`, inertial, m/s².
    pub fn gravity(&self, position: Vec3d) -> Vec3d {
        let r = position.norm();
        position * (-self.mu / (r * r * r))
    }

    /// The velocity of a point of the turning body at `position`.
    pub fn ground_velocity(&self, position: Vec3d) -> Vec3d {
        Vec3d::new(-self.spin * position.y, self.spin * position.x, 0.0)
    }
}

impl VesselState {
    /// The centre of mass, inertial, m.
    pub fn mass_position(&self) -> Vec3d {
        self.position + rotate(self.rotation, self.centre_of_mass)
    }

    /// The centre of mass's velocity, inertial, m/s.
    pub fn mass_velocity(&self) -> Vec3d {
        self.velocity + self.angular_velocity.cross(rotate(self.rotation, self.centre_of_mass))
    }

    /// Up at the vessel: away from the body's centre.
    pub fn up(&self) -> Vec3d {
        self.mass_position().normalize()
    }

    /// The foot's height above the ground, m.
    pub fn height(&self) -> f64 {
        (self.position + rotate(self.rotation, self.foot)).norm() - self.body.radius - self.ground
    }

    /// The angle of the control point's forward axis from up, rad.
    pub fn lean(&self) -> f64 {
        angle(self.forward(), self.up())
    }

    /// The control point's forward axis, inertial.
    pub fn forward(&self) -> Vec3d {
        rotate(self.rotation, rotate(self.control, Vec3d::new(0.0, 0.0, 1.0)))
    }

    /// The centre of mass's velocity against the turning ground, inertial
    /// axes, m/s.
    pub fn ground_velocity(&self) -> Vec3d {
        self.mass_velocity() - self.body.ground_velocity(self.mass_position())
    }

    /// Set `thrust` and `torque` from the server's response model
    /// (`ResponseModel`): `d_force_d_control[6]` (the throttle's row), and
    /// the first three rows of `d_torque_d_control` (pitch, yaw, roll), all
    /// inertial as they come. `rotation` and `control` must be set, from the
    /// same snapshot. A row is the slope about the controls applied now, so
    /// it stands for the authority both ways.
    pub fn set_response(&mut self, d_force_d_throttle: Vec3d, d_torque_d_turn: [Vec3d; 3]) {
        let to_root = conj(self.rotation);
        self.thrust = rotate(to_root, d_force_d_throttle);
        let axes = [Vec3d::new(1.0, 0.0, 0.0), Vec3d::new(0.0, 1.0, 0.0), Vec3d::new(0.0, 0.0, 1.0)];
        let mut each = [0.0; 3];
        for i in 0..3 {
            let axis = rotate(self.rotation, rotate(self.control, axes[i]));
            each[i] = d_torque_d_turn[i].dot(axis).max(0.0);
        }
        self.torque = Torque { positive: each, negative: each };
    }

    /// Whether every number can be flown on.
    pub(crate) fn usable(&self) -> bool {
        let q = self.rotation.iter().map(|c| c * c).sum::<f64>();
        let c = self.control.iter().map(|c| c * c).sum::<f64>();
        let a = self.inertia.axes.iter().map(|c| c * c).sum::<f64>();
        let unit = |n: f64| (n - 1.0).abs() < 1e-2;
        [self.position, self.velocity, self.angular_velocity, self.centre_of_mass, self.inertia.principal, self.thrust, self.foot]
            .into_iter()
            .all(finite)
            && self.torque.positive.iter().chain(&self.torque.negative).all(|t| t.is_finite() && *t >= 0.0)
            && [self.ut, self.ground, self.body.mu, self.body.radius, self.body.spin, self.body.angle_at_zero].iter().all(|x| x.is_finite())
            && unit(q)
            && unit(c)
            && unit(a)
            && self.mass.is_finite()
            && self.mass > 0.0
            && self.body.mu > 0.0
            && self.inertia.principal.x > 0.0
            && self.inertia.principal.y > 0.0
            && self.inertia.principal.z > 0.0
            && self.mass_position().norm() > 1.0
    }

    /// The angular acceleration (inertial) the torque `tau` (inertial)
    /// gives, rad/s², the spin's own coupling left out.
    pub(crate) fn turn_acceleration(&self, tau: Vec3d) -> Vec3d {
        let to = |v| rotate(conj(self.inertia.axes), rotate(conj(self.rotation), v));
        let t = to(tau);
        let i = self.inertia.principal;
        rotate(self.rotation, rotate(self.inertia.axes, Vec3d::new(t.x / i.x, t.y / i.y, t.z / i.z)))
    }
}

/// The angle between two directions, rad; 0 if either is none.
pub(crate) fn angle(a: Vec3d, b: Vec3d) -> f64 {
    a.cross(b).norm().atan2(a.dot(b))
}
