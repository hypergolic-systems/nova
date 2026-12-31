//! A small rigid vessel to fly: one engine, whose thrust stands a little
//! off its axis, wheels, propellant that runs down, stages, inputs that act
//! late, level ground, and air that only slows it. Its own arithmetic, not the crate's.
#![allow(dead_code)]

use nova_autopilot::{Body, Command, Inertia, Place, Torque, Vec3d, VesselState};

pub const DT: f64 = 0.02;
pub const KERBIN: Body = Body { mu: 3.5316e12, radius: 600_000.0, spin: std::f64::consts::TAU / 21_549.425, angle_at_zero: 1.0 };
pub const PAD: Place = Place { latitude: -0.0017, longitude: -1.3012 };

pub fn mul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

pub fn turn(q: [f64; 4], v: Vec3d) -> Vec3d {
    let p = mul(mul(q, [v.x, v.y, v.z, 0.0]), [-q[0], -q[1], -q[2], q[3]]);
    Vec3d::new(p[0], p[1], p[2])
}

/// The rotation taking +Z to `up`.
pub fn upright(up: Vec3d) -> [f64; 4] {
    let z = Vec3d::new(0.0, 0.0, 1.0);
    let c = z.cross(up);
    let q = [c.x, c.y, c.z, 1.0 + z.dot(up)];
    let n = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    q.map(|x| x / n)
}

/// Air that halves in density every 5 km up to `depth`, and the area it
/// meets: density times the speed's square times half of `drag_area` is the
/// force, against the motion through it.
#[derive(Clone, Copy, Debug)]
pub struct Air {
    /// kg/m³ at the body's radius.
    pub density: f64,
    pub depth: f64,
    /// m², the drag coefficient in it.
    pub drag_area: f64,
}

/// What flies once the stage under it is dropped: the fields of [`Model`]
/// that change.
#[derive(Clone, Copy, Debug)]
pub struct Stage {
    pub mass: f64,
    pub dry: f64,
    pub inertia_per_kg: Vec3d,
    pub com: Vec3d,
    pub full_thrust: f64,
    pub exhaust: f64,
    pub gimbal: f64,
    pub lever: f64,
}

#[derive(Clone, Debug)]
pub struct Model {
    pub ut: f64,
    pub body: Body,
    /// Centre of mass.
    pub at: Vec3d,
    pub moving: Vec3d,
    pub q: [f64; 4],
    /// Root axes.
    pub spin: Vec3d,
    pub mass: f64,
    pub dry: f64,
    pub inertia_per_kg: Vec3d,
    pub com: Vec3d,
    pub foot: Vec3d,
    pub full_thrust: f64,
    pub exhaust: f64,
    /// The way the thrust points in the vessel, unit.
    pub thrust_line: Vec3d,
    pub wheel: f64,
    /// Gimbal range, rad, and its lever below the centre of mass, m.
    pub gimbal: f64,
    pub lever: f64,
    pub ground: f64,
    pub contact: bool,
    /// What the gimbal's lean makes of the thrust across the vessel, N.
    pub aside: Vec3d,
    pub air: Option<Air>,
    /// The stages above this one, the next first.
    pub above: Vec<Stage>,
    /// The change of velocity the engines have given, m/s.
    pub given: f64,
    /// Commands on their way: the tick each acts at.
    pub coming: Vec<(u64, Command)>,
    pub acting: Command,
    pub tick: u64,
}

impl Model {
    /// About the craft of the first scenario: 4 t, 215 kN, a 3° gimbal, a
    /// 300 N m wheel, its thrust `trim` rad off its axis.
    pub fn on_the_pad(trim: f64) -> Model {
        let ut = 500.0;
        let ground = 75.0;
        let up = PAD.direction(&KERBIN, ut);
        let (com, foot) = (Vec3d::new(0.02, 0.01, -1.3), Vec3d::new(0.0, 0.0, -3.4));
        let q = upright(up);
        let root = up * (KERBIN.radius + ground + 3.4);
        let at = root + turn(q, com);
        Model {
            ut,
            body: KERBIN,
            at,
            moving: Vec3d::new(-KERBIN.spin * at.y, KERBIN.spin * at.x, 0.0),
            q,
            spin: Vec3d::ZERO,
            mass: 4100.0,
            dry: 2000.0,
            inertia_per_kg: Vec3d::new(1.4, 1.4, 0.15),
            com,
            foot,
            full_thrust: 215_000.0,
            exhaust: 315.0 * 9.80665,
            thrust_line: Vec3d::new(trim.sin(), 0.0, trim.cos()),
            wheel: 300.0,
            gimbal: 3f64.to_radians(),
            lever: 1.5,
            ground,
            contact: true,
            aside: Vec3d::ZERO,
            air: None,
            above: vec![],
            given: 0.0,
            coming: vec![],
            acting: Command::HANDS_OFF,
            tick: 0,
        }
    }

    /// Stand it upright and still at `latitude` of `body`, `ground` m above
    /// its radius.
    pub fn stand_on(&mut self, body: Body, latitude: f64, ground: f64) {
        let up = Place { latitude, longitude: 0.0 }.direction(&body, self.ut);
        (self.body, self.ground, self.q) = (body, ground, upright(up));
        self.at = up * (body.radius + ground - self.foot.z) + turn(self.q, self.com);
        self.moving = Vec3d::new(-body.spin * self.at.y, body.spin * self.at.x, 0.0);
    }

    /// Drop the stage that is burning and light the next. What is left moves
    /// on as it did.
    pub fn stage(&mut self) {
        let next = self.above.remove(0);
        let moved = turn(self.q, next.com - self.com);
        self.at += moved;
        self.moving += turn(self.q, self.spin).cross(moved);
        self.foot.z += next.com.z - self.com.z;
        (self.mass, self.dry, self.inertia_per_kg, self.com) = (next.mass, next.dry, next.inertia_per_kg, next.com);
        (self.full_thrust, self.exhaust, self.gimbal, self.lever) = (next.full_thrust, next.exhaust, next.gimbal, next.lever);
    }

    /// Its velocity against the air, which turns with the body.
    pub fn against_air(&self) -> Vec3d {
        self.moving - Vec3d::new(-self.body.spin * self.at.y, self.body.spin * self.at.x, 0.0)
    }

    pub fn altitude(&self) -> f64 {
        self.at.norm() - self.body.radius
    }

    fn drag(&self) -> Vec3d {
        let Some(air) = self.air.filter(|a| self.altitude() < a.depth) else { return Vec3d::ZERO };
        let v = self.against_air();
        v * (-0.5 * air.density * 0.5f64.powf(self.altitude() / 5000.0) * air.drag_area * v.norm())
    }

    fn thrust_now(&self) -> f64 {
        if self.mass > self.dry {
            self.full_thrust * self.acting.throttle.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn authority(&self) -> [f64; 3] {
        let g = self.gimbal * self.thrust_now() * self.lever;
        [self.wheel + g, self.wheel + g, self.wheel]
    }

    fn inertia(&self) -> Vec3d {
        self.inertia_per_kg * self.mass
    }

    pub fn state(&self) -> VesselState {
        let w = turn(self.q, self.spin);
        let arm = turn(self.q, self.com);
        // The way it points now, the gimbal's lean with it.
        let push = self.thrust_line * self.thrust_now() + self.aside;
        let line = if push.norm() > 0.0 { push.normalize() } else { self.thrust_line };
        VesselState {
            ut: self.ut,
            body: self.body,
            position: self.at - arm,
            velocity: self.moving - w.cross(arm),
            rotation: self.q,
            angular_velocity: w,
            mass: self.mass,
            centre_of_mass: self.com,
            inertia: Inertia { principal: self.inertia(), axes: [0.0, 0.0, 0.0, 1.0] },
            control: [0.0, 0.0, 0.0, 1.0],
            thrust: line * if self.mass > self.dry { self.full_thrust } else { 0.0 },
            torque: Torque { positive: self.authority(), negative: self.authority() },
            foot: self.foot,
            ground: self.ground,
            contact: self.contact,
        }
    }

    /// `command` acts from `late` ticks after the state there is now: with 0
    /// in the very next step.
    pub fn send(&mut self, command: Command, late: u64) {
        let at = self.tick + 1 + late;
        self.coming.retain(|(t, _)| *t != at);
        self.coming.push((at, command));
        self.coming.sort_by_key(|c| c.0);
    }

    pub fn step(&mut self) {
        self.tick += 1;
        while self.coming.first().is_some_and(|c| c.0 <= self.tick) {
            self.acting = self.coming.remove(0).1;
        }
        let c = self.acting;
        let thrust = self.thrust_now();
        let auth = self.authority();
        let stick = [c.pitch, c.yaw, c.roll].map(|x| x.clamp(-1.0, 1.0));
        let tau = Vec3d::new(stick[0] * auth[0], stick[1] * auth[1], stick[2] * auth[2]);
        // The gimbal gives what it can of a torque, as the server has it
        // (its wheels the rest), and that pushes the vessel aside.
        let by_gimbal = |t: f64| t.clamp(self.wheel - auth[0], auth[0] - self.wheel) / self.lever;
        self.aside = Vec3d::new(-by_gimbal(tau.y), by_gimbal(tau.x), 0.0);
        let aside = self.aside;
        let i = self.inertia();
        let l = Vec3d::new(self.spin.x * i.x, self.spin.y * i.y, self.spin.z * i.z);
        let t = tau - self.spin.cross(l);
        self.spin += Vec3d::new(t.x / i.x, t.y / i.y, t.z / i.z) * DT;
        let w = self.spin;
        let dq = mul(self.q, [w.x * DT / 2.0, w.y * DT / 2.0, w.z * DT / 2.0, 1.0]);
        let n = dq.iter().map(|x| x * x).sum::<f64>().sqrt();
        self.q = dq.map(|x| x / n);
        let r = self.at.norm();
        let accel = self.at * (-self.body.mu / (r * r * r)) + turn(self.q, self.thrust_line * thrust + aside) / self.mass + self.drag() / self.mass;
        self.given += thrust / self.mass * DT;
        self.moving += accel * DT;
        self.at += self.moving * DT;
        self.mass -= thrust / self.exhaust * DT;
        self.ut += DT;
        // Level ground: it stands where it is put, turning with the body.
        let foot = self.at + turn(self.q, self.foot - self.com);
        let ground_moves = Vec3d::new(-self.body.spin * self.at.y, self.body.spin * self.at.x, 0.0);
        let up = self.at.normalize();
        let below = self.body.radius + self.ground - foot.norm();
        self.contact = below > -1e-6;
        if self.contact && (self.moving - ground_moves).dot(up) <= 0.0 {
            self.at += up * below;
            self.moving = ground_moves;
            self.spin = Vec3d::ZERO;
        }
    }

    pub fn lean(&self) -> f64 {
        turn(self.q, Vec3d::new(0.0, 0.0, 1.0)).dot(self.at.normalize()).clamp(-1.0, 1.0).acos()
    }
}
