//! One vessel: its rigid body, its parts and their colliders, its mass, and
//! the bookkeeping a step keeps per vessel (what was applied, the motion
//! before the step, which parts touch), which joint loads are worked out
//! from.

use crate::contact::VesselGround;
use crate::ground::Hull;
use crate::loads::{Contact, Inertial, JointModel};
use crate::{PartLoad, PartSpec, V3};
use rapier3d_f64::prelude::*;
use std::collections::BTreeSet;

pub(crate) struct Part {
    pub spec: PartSpec,
    /// The hulls' mass properties at unit density in the part's frame;
    /// `None`: no hull, the part is a point mass at its origin.
    pub unit: Option<MassProperties>,
    /// Every vertex of its hulls, in the root's frame (contact patches).
    pub hull_root: Vec<V3>,
    /// The joint to its parent.
    pub joint: Option<JointModel>,
    /// Its mass, centre of mass and inertia (the joint-load pass).
    pub inertial: Inertial,
    /// Where it touches the world after the last step.
    pub contacts: Vec<Contact>,
    /// Every point it was solved for in the last step, touching now or not
    /// (one that pushed and has moved off, one of another vessel's still
    /// closing).
    pub solved: Vec<Contact>,
    /// It was pushed at one of them: the first step of that is its impact.
    pub pressed: bool,
    /// The same of the foot of a leg on its strut, which is not in
    /// `pressed`.
    pub foot_pressed: bool,
    /// It touches the ground with a leg's strut after the last step.
    pub foot_down: bool,
    /// The joint's two shares of strength, smoothed for the gauge and for
    /// breaking.
    pub shown: (f64, f64),
    pub held: (f64, f64),
    /// Reported broken, or destroyed: never reported again.
    pub broken: bool,
    pub crashed: bool,
}

impl Part {
    /// The part's mass properties in the root's frame at `mass_kg`: its
    /// hulls' at uniform density, scaled to the mass.
    pub fn mass_properties(&self, mass_kg: f64) -> MassProperties {
        if mass_kg.is_nan() || mass_kg <= 0.0 {
            return MassProperties::default();
        }
        let (at, rot) = self.spec.pose;
        match self.unit {
            Some(mut mp) => {
                mp.set_mass(mass_kg, true);
                mp.transform_by(&Pose::from_parts(at, rot))
            }
            None => MassProperties::new(at, mass_kg, Vector::ZERO),
        }
    }
}

impl Part {
    /// An impact at `speed`, m/s, destroys it (and has not already).
    pub fn crashes_at(&self, speed: f64) -> bool {
        !self.crashed && speed > self.spec.crash_tolerance_m_s
    }

    /// Where the world pushed on it in the last step: its points touching,
    /// else every point the solver acted on.
    pub fn support(&self) -> &[Contact] {
        if self.contacts.is_empty() {
            &self.solved
        } else {
            &self.contacts
        }
    }

    /// Its mass, centre of mass and inertia now, in the root's frame.
    pub fn inertial(&self) -> Inertial {
        let mp = self.mass_properties(self.spec.mass_kg);
        Inertial {
            mass: mp.mass(),
            com: mp.local_com,
            inertia: mp.reconstruct_inertia_matrix(),
        }
    }
}

/// The convex polyhedra of a part's hulls; a hull spanning no volume is
/// left out.
pub(crate) fn hull_shapes(hulls: &[Vec<V3>]) -> Vec<SharedShape> {
    hulls
        .iter()
        .filter_map(|pts| SharedShape::convex_hull(pts))
        .filter(|s| s.mass_properties(1.0).mass() > 0.0)
        .collect()
}

/// The motion and the known forces of one step, kept from before it to
/// after it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Before {
    pub linvel: V3,
    pub angvel: V3,
    /// The velocity and rate changes the known forces alone make over the
    /// step.
    pub dv: V3,
    pub dw: V3,
    /// The body's pose before the step: the loads' points are where they
    /// were applied on it.
    pub pose: rapier3d_f64::math::Pose,
}

/// A leg part's hulls (in `Vessel::hulls`), colliders, mass at unit
/// density and vertices in the root's frame: folded, or out.
#[derive(Default)]
pub(crate) struct LegShape {
    pub hulls: Vec<usize>,
    pub colliders: Vec<ColliderHandle>,
    pub unit: Option<MassProperties>,
    pub root: Vec<V3>,
}

/// What a leg is for contacts.
pub(crate) struct LegBody {
    /// Folded, out.
    pub shapes: [LegShape; 2],
    /// The colliders of the strut, the part's pose, and how far from fully
    /// extended they were last put.
    pub strut: Vec<ColliderHandle>,
    pub pose: Pose,
    pub drawn: V3,
}

pub(crate) struct Vessel {
    pub body: RigidBodyHandle,
    pub parts: Vec<Part>,
    /// Every convex hull of its parts, in part order.
    pub hulls: Vec<Hull>,
    /// Its contacts with the ground in the last step, and its legs.
    pub ground: VesselGround,
    /// Its legs' hulls and colliders, by leg.
    pub legs: Vec<LegBody>,
    /// It touched another vessel in the last step.
    pub leaning: bool,
    /// Steps taken since it was added.
    pub age: u64,
    /// Spawned on the ground: gravity eases in.
    pub on_ground: bool,
    /// Its motion was cut since the last report (a new body).
    pub fresh: bool,
    /// Which parts touch the world after the last step.
    pub touching: Vec<bool>,
    /// Whether one of them touches the planet, not only another vessel.
    pub grounded: bool,
    /// The other vessels one of them touches, by handle.
    pub against: BTreeSet<u32>,
    pub before: Before,
    /// This step's loads and the gravity applied (eased), kept for the
    /// joint-load pass.
    pub loads: Vec<PartLoad>,
    pub gravity: V3,
    /// The gravity applied in the last step this vessel had an input, and
    /// in the one before (velocity Verlet's second half-kick, `World::step`).
    pub last_gravity: Option<V3>,
    pub prev_gravity: Option<V3>,
    /// The velocity velocity Verlet added at the step's start: an
    /// acceleration of all mass alike, like gravity.
    pub verlet_dv: V3,
    /// Gravity's force in this step with velocity Verlet's half-kick
    /// (`World::step`), N: what the step's known forces start from.
    pub gravity_force: V3,
    /// Every joint's load in the last step.
    pub loads_out: Vec<crate::JointLoad>,
}

impl Vessel {
    /// Leg `i`'s part has the shape its leg has now.
    pub fn show_leg(&mut self, i: usize, colliders: &mut ColliderSet) {
        let leg = &self.ground.legs[i];
        let (out, part) = (leg.out, leg.part);
        for (shape, on) in self.legs[i].shapes.iter().zip([!out, out]) {
            shape.hulls.iter().for_each(|&h| self.hulls[h].on = on);
            for &c in &shape.colliders {
                if let Some(c) = colliders.get_mut(c).filter(|c| c.is_enabled() != on) {
                    c.set_enabled(on);
                }
            }
        }
        let shape = &self.legs[i].shapes[usize::from(out)];
        let p = &mut self.parts[part];
        p.unit = shape.unit;
        p.hull_root.clone_from(&shape.root);
        self.slide_leg(i, colliders);
    }

    /// Leg `i`'s strut's colliders are where the strut is.
    pub fn slide_leg(&mut self, i: usize, colliders: &mut ColliderSet) {
        let by = self.ground.legs[i].shift();
        let body = &mut self.legs[i];
        if body.drawn == by {
            return;
        }
        body.drawn = by;
        for &c in &body.strut {
            if let Some(c) = colliders.get_mut(c) {
                c.set_position_wrt_parent(Pose::from_parts(body.pose.translation + by, body.pose.rotation));
            }
        }
    }

    /// What the ground did to its legs' feet in the last step, as loads on
    /// their parts where the body `b` is now.
    pub fn leg_loads(&self, b: &RigidBody, dt: f64) -> Vec<PartLoad> {
        let pose = b.position();
        self.ground
            .legs
            .iter()
            .filter(|l| l.down)
            .map(|l| PartLoad { part: l.part, force: pose.rotation * l.impulse / dt, at: pose * (l.foot + l.shift()), torque: pose.rotation * l.moment / dt })
            .collect()
    }

    /// The whole vessel's mass properties in the root's frame.
    pub fn mass_properties(&self, masses: impl Iterator<Item = f64>) -> MassProperties {
        self.parts
            .iter()
            .zip(masses)
            .fold(MassProperties::default(), |acc, (p, m)| {
                acc + p.mass_properties(m)
            })
    }

    /// Gravity is still easing in (it was below full in the last step).
    pub fn easing(&self, dt: f64) -> bool {
        self.on_ground && (self.age as f64) * dt < crate::GRAVITY_EASE_S
    }

    /// The fraction of gravity felt `age` steps after spawning.
    pub fn gravity_scale(&self, dt: f64) -> f64 {
        if self.on_ground {
            ((self.age + 1) as f64 * dt / crate::GRAVITY_EASE_S).min(1.0)
        } else {
            1.0
        }
    }
}
