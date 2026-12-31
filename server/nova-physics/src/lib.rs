//! Nova's rigid-body physics (design `docs/superpowers/specs/2026-12-17-server-physics-design.md`
//! §5.2): every vessel is one rigid body on Rapier with a collider per
//! convex hull of its parts, moved by the forces the server computes
//! (applied at their points) and gravity at its centre of mass, against
//! ground that turns with its planet.
//!
//! The frame is the planet's: body-centred, non-rotating, f64, +Z north
//! (Nova's protocol frame). Terrain and scenery are given in body-fixed axes
//! and turned by `World::set_planet_rotation`, so a landed vessel rides its
//! pad with no Coriolis or centrifugal term to integrate.
//!
//! A vessel's contacts with the ground are Nova's own: where they are
//! (`ground`) and what they do (`contact`), solved for the whole vessel at
//! once in each of Rapier's substeps. Contacts between vessels are Rapier's.
//!
//! Pure and deterministic: no IO, no clock; the same calls give the same
//! bytes (Rapier and parry with `enhanced-determinism`, vendored).

mod compliance;
mod contact;
mod ground;
mod leg;
mod loads;
#[cfg(test)]
mod sweep;
mod vessel;
mod world;

pub use contact::{FRICTION, ROCKING_DAMPING};
pub use ground::DEEPEST_M;
pub use leg::{LegDrive, LegReport, LegSpec};
pub use world::{touching, GroundMesh, KeptPair, World, KEEP_APART_DEEPER_M, KEEP_APART_S};

/// Rapier's vector and rotation (glam's `DVec3`, `DQuat`).
pub type V3 = rapier3d_f64::math::Vector;
pub type Q = rapier3d_f64::math::Rotation;

/// The step's settings.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Seconds per step (Nova: 0.02; physics warp takes more steps, never a
    /// larger one).
    pub dt: f64,
    /// Substeps a step is solved in (Nova: 8).
    pub solver_iterations: usize,
    /// The ground's stiffness per square metre of contact patch, N/m per m²
    /// (a Winkler foundation): how a vessel's contact force is shared among
    /// its touching parts, never how it moves (`compliance::K_GROUND`).
    pub ground_stiffness_n_m3: f64,
    /// The share of critical damping rocking on the ground has
    /// (`ROCKING_DAMPING`); 0 for none.
    pub rocking_damping: f64,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            dt: 0.02,
            solver_iterations: 8,
            ground_stiffness_n_m3: compliance::K_GROUND,
            rocking_damping: ROCKING_DAMPING,
        }
    }
}

/// A vessel in a `World`: stable while it is in it, never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VesselHandle(pub(crate) u32);

/// One part of a vessel.
#[derive(Clone, Debug)]
pub struct PartSpec {
    /// Nova's part id.
    pub id: u32,
    /// The parent part, an index into the vessel's parts (parents come
    /// before their children); `None` for the root.
    pub parent: Option<usize>,
    /// The part's frame in the vessel root's frame.
    pub pose: (V3, Q),
    /// Convex hulls (point clouds) in the part's frame; none: the part has
    /// mass but no collider. A hull whose points span no volume is ignored.
    pub hulls: Vec<Vec<V3>>,
    pub mass_kg: f64,
    /// The joint to its parent.
    pub joint: Option<JointSpec>,
    pub crash_tolerance_m_s: f64,
}

/// A part's joint to its parent (loads and breakage are worked out on it;
/// the vessel is rigid).
#[derive(Clone, Copy, Debug)]
pub struct JointSpec {
    /// Where, in the root's frame.
    pub at: V3,
    /// From the child toward the parent, root frame.
    pub axis: V3,
    pub node_size: u8,
    pub breaking_force_kn: f64,
    pub breaking_torque_knm: f64,
    /// A surface (radial) attachment rather than a stack node.
    pub surface: bool,
}

/// A vessel's mass properties in its root part's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MassProps {
    pub mass: f64,
    /// The centre of mass, root frame.
    pub local_com: V3,
    /// The principal moments of inertia about the centre of mass.
    pub principal: V3,
    /// The principal axes: a rotation taking them into the root frame.
    pub principal_frame: Q,
}

/// The motion of a vessel's root part frame, in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidState {
    pub position: V3,
    /// The velocity of the root frame's origin.
    pub velocity: V3,
    pub rotation: Q,
    pub angular_velocity: V3,
}

/// What a vessel's motion carries from step to step beyond its
/// [`RigidState`]: with the state, enough to build the vessel again (after a
/// save, in a new world) and have it take the same steps, bit for bit, in
/// flight or on the ground, as long as it touches no other vessel (those
/// contacts are Rapier's own and are not carried).
#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    /// The centre of mass's velocity, as the body holds it (the root's
    /// velocity is worked out from it, not the other way round).
    pub com_velocity: V3,
    /// The gravity of the last step (velocity Verlet's history).
    pub last_gravity: Option<V3>,
    /// Steps taken since the vessel was made, and whether it was set down
    /// on the ground then (gravity easing in).
    pub age: u64,
    pub on_ground: bool,
    /// Each part's joint gauges: shown (force, torque) and held (force,
    /// torque), smoothed.
    pub gauges: Vec<[f64; 4]>,
}

/// A force (at a world point) and a pure torque on one part, for one step.
#[derive(Clone, Copy, Debug)]
pub struct PartLoad {
    pub part: usize,
    pub force: V3,
    pub at: V3,
    pub torque: V3,
}

/// What acts on a vessel during one step. A vessel given no input in a step
/// feels nothing, not even gravity.
#[derive(Clone, Debug)]
pub struct VesselInput {
    pub handle: VesselHandle,
    pub loads: Vec<PartLoad>,
    /// Gravitational acceleration at the centre of mass, m/s².
    pub gravity: V3,
}

/// What one step did.
#[derive(Clone, Debug, Default)]
pub struct StepReport {
    /// Every vessel in the world, in handle order.
    pub vessels: Vec<VesselReport>,
}

#[derive(Clone, Debug)]
pub struct VesselReport {
    pub handle: VesselHandle,
    /// Parts touching anything outside the vessel after the step.
    pub touching: Vec<usize>,
    /// A part touches the ground or scenery after the step, not only
    /// another vessel.
    pub on_ground: bool,
    /// The other vessels a part of it touches after the step, in handle
    /// order.
    pub against: Vec<VesselHandle>,
    /// The motion is discontinuous over this step: a new body, or a contact
    /// impulse that changed its velocity by more than `CUT_DV_M_S` (or its
    /// rate by more than `CUT_DW_RAD_S`) beyond what the known forces
    /// explain. A viewer does not interpolate across it.
    pub cut: bool,
    /// One per part with a joint, in part order.
    pub joints: Vec<JointGauge>,
    /// Parts whose joint to their parent broke in this step: its load,
    /// smoothed over `BREAK_TAU_S`, passed its strength, and no joint on
    /// the same path to the root is more overloaded (progressive failure:
    /// one per path per step). Each joint is reported once; the vessel
    /// stays whole until it is rebuilt.
    pub broken: Vec<usize>,
    /// Parts destroyed in this step: their first contact with anything
    /// outside the vessel was faster than their crash tolerance. Each part
    /// is reported once. They have taken out of the vessel's motion no more
    /// than the energy of their own mass at their crash tolerance: the
    /// caller is to take them out before the next step, and what is left
    /// goes on from the state it is in, to strike in its turn. (Left in
    /// place they are not destroyed again, and hold the vessel up.)
    pub crashed: Vec<usize>,
    /// The speed each part of `crashed` struck at, m/s, in its order.
    pub impact_speeds: Vec<f64>,
    /// Gravity's force on the vessel over the step, N: the field at its
    /// centre of mass (eased in on the ground) times its mass, with
    /// velocity Verlet's half-kick (the second half of the last step's
    /// gravity taken from this one's) as the force that makes it.
    pub gravity_force: V3,
    /// What the step's contacts did to the vessel: its change of momentum
    /// beyond gravity's and the loads', over the step (N), and its change
    /// of angular momentum about the centre of mass beyond the loads',
    /// with the step's starting inertia (N·m; this takes in the gyroscopic
    /// term Rapier integrates too). Zero in a step it touched nothing in.
    /// So `(gravity_force + Σ loads + contact_force) / mass` is the change
    /// of its centre of mass's velocity over the step, `dt`.
    pub contact_force: V3,
    pub contact_torque: V3,
}

/// One point of a vessel's part on the ground or against another vessel in
/// the last step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactPoint {
    pub part: usize,
    /// World.
    pub point: V3,
    /// Into the part.
    pub normal: V3,
    /// How deep the shapes overlap, m; negative: apart (still closing, or
    /// moved off since it pushed).
    pub depth_m: f64,
    /// The normal impulse at the point over the step, N·s; against another
    /// vessel, what it was before a part destroyed there gave way.
    pub impulse_n_s: f64,
}

/// A joint's strength, and its load smoothed over `BREAK_TAU_S` as shares
/// of it (force, torque): it breaks above 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointStrength {
    pub part: usize,
    pub force_n: f64,
    pub torque_n_m: f64,
    pub held: (f64, f64),
}

/// What a joint carries as a share of its strength, smoothed over
/// `GAUGE_TAU_S`: `force` the larger of tension and shear (compression
/// never breaks a joint), `torque` the larger of bending and torsion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointGauge {
    pub part: usize,
    pub force: f32,
    pub torque: f32,
}

/// A joint's load in the last step, unsmoothed: the wrench the parent puts
/// on the child's side, along and across the joint's axis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct JointLoad {
    pub part: usize,
    /// Along the axis, toward the parent; negative is compression.
    pub axial_n: f64,
    pub shear_n: f64,
    pub bending_n_m: f64,
    /// About the axis.
    pub torsion_n_m: f64,
}

/// A velocity change in one step, beyond the known forces', that cuts the
/// motion (50 m/s² over 0.02 s: an impact, never resting support).
pub const CUT_DV_M_S: f64 = 1.0;
/// The same for the rate.
pub const CUT_DW_RAD_S: f64 = 0.5;
/// Seconds over which gravity eases in on a vessel spawned on the ground.
pub const GRAVITY_EASE_S: f64 = 1.0;
/// A joint breaks when its load, smoothed by a first-order lag of this
/// time constant (s), passes its strength. Each step moves the smoothed
/// load dt / (τ + dt) of the way to the step's load (a third at the
/// 0.02 s step), so a one-step spike alone breaks a joint only if it is
/// more than (τ + dt) / dt (three) times its strength.
pub const BREAK_TAU_S: f64 = 0.04;
/// The gauges' smoothing, s: what a player is shown.
pub const GAUGE_TAU_S: f64 = 0.1;
