//! One vessel: its rigid body, its parts and their colliders, its mass, and
//! the bookkeeping a step keeps per vessel (what was applied, the motion
//! before the step, which parts touch), which joint loads are worked out
//! from.

use crate::{PartLoad, PartSpec, V3};
use rapier3d_f64::prelude::*;

pub(crate) struct Part {
    pub spec: PartSpec,
    /// The hulls' mass properties at unit density in the part's frame;
    /// `None`: no hull, the part is a point mass at its origin.
    pub unit: Option<MassProperties>,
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
}

pub(crate) struct Vessel {
    pub body: RigidBodyHandle,
    pub parts: Vec<Part>,
    /// Steps taken since it was added.
    pub age: u64,
    /// Spawned on the ground: gravity eases in.
    pub on_ground: bool,
    /// Its motion was cut since the last report (a new body).
    pub fresh: bool,
    /// Which parts touch the world after the last step.
    pub touching: Vec<bool>,
    pub before: Before,
    /// This step's loads and the gravity applied (eased), kept for the
    /// joint-load pass.
    pub loads: Vec<PartLoad>,
    pub gravity: V3,
    /// The gravity applied in the last step this vessel had an input, and
    /// in the one before (velocity Verlet's second half-kick, `World::step`).
    pub last_gravity: Option<V3>,
    pub prev_gravity: Option<V3>,
}

impl Vessel {
    /// The whole vessel's mass properties in the root's frame.
    pub fn mass_properties(&self, masses: impl Iterator<Item = f64>) -> MassProperties {
        self.parts
            .iter()
            .zip(masses)
            .fold(MassProperties::default(), |acc, (p, m)| {
                acc + p.mass_properties(m)
            })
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
