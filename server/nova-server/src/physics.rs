//! The server's rigid-body physics as the core sees it (architecture D27,
//! D28, D30; design `docs/superpowers/specs/2026-12-17-server-physics-design.md`
//! §5.2): `nova_physics` adapted to the world, as `aero.rs` adapts
//! `nova_aero`. The one place that knows `nova_physics` handles: the core
//! holds plain data ([`crate::world::Kinematics`]) and this keeps it in
//! step with the bodies.
//!
//! One `nova_physics::World` per body with vessels or ground in it, in the
//! body's frame (body-centred, non-rotating, +Z north: the protocol's). A
//! vessel the core puts in physics is one rigid body: each part where the
//! rest layout puts it ([`crate::world::relative_pose`]), its collider the
//! convex hull of the meshes its definition's shape chooses
//! ([`crate::catalog::PartDef::shape`], `meshes::choose`), its mass the
//! part's mass now. Each step it is moved by what the server works out:
//! its actuators' forces as the allocation applies them and the resource
//! solver gives them ([`crate::attitude::actuators::applied_loads`]), the
//! air on each part by its aerodynamic model in the server's air
//! (`nova_aero::eval`), and gravity at its centre of mass.

use std::collections::{BTreeMap, BTreeSet};

use nova_aero::eval::{evaluate_part, PartFlow, WingState};
use nova_aero::model::Model;
use nova_physics::{LegDrive, LegSpec, JointSpec, PartLoad, PartSpec, Params, RigidState, VesselHandle, VesselInput, Q, V3};

use crate::aero::AeroModels;
use crate::catalog::LaunchSite;
use crate::world::{self, quat_unit, Kinematics, Part, PartId, Situation, Vessel, VesselId, World};

/// Seconds per physics step (architecture D30): physics warp takes more
/// steps, never a longer one.
pub const STEP_S: f64 = 0.02;
/// A launch site's pad: a square this many metres from its centre to each
/// edge, and this thick, its top at the site's altitude (the ground the
/// server stands in for a site until KSP sends the site's scenery, D33).
const PAD_HALF_M: f64 = 50.0;
const PAD_THICK_M: f64 = 4.0;
/// A craft is stood on the ground found within this far above or below its
/// root, m.
const LIFT_REACH_M: f64 = 100.0;
/// A vessel launched onto a pad stands this far above it, metres: its
/// lowest collider point, not its root's height from attach nodes.
const PAD_CLEARANCE_M: f64 = 0.001;
/// A vessel on the ground found deeper than this in scenery that has just
/// arrived (architecture §5.10) is lifted out of it by its penetration;
/// one less deep is resting on it and is left exactly as it is. A body at
/// rest sits about Rapier's allowed linear error (1 mm) into what it
/// stands on, so this is well clear of rest and well short of what a
/// building or a pad standing above the terrain puts a vessel into.
const SCENERY_PENETRATION_M: f64 = 0.005;
/// Made ground's flat triangles are nowhere this far above its height at a
/// point, m; and nothing that a vessel stands under is so low.
const OVER_GROUND_M: f64 = 1.0;

/// A centre of mass that goes through the ground moving farther than this
/// over it in a step (50 m/s), m, struck it, whatever its colliders did.
/// Slower, it did if it is under the ground now and does not touch it: a
/// vessel standing astride a rock that reaches past its centre of mass
/// touches it.
const THROUGH_M: f64 = 1.0;

/// How much farther under made ground than its own reach a vessel's centre
/// of mass is, m, when nothing of the vessel can be on that ground: more
/// than its flat triangles are off its height.
const UNDER_M: f64 = 5.0;
/// Vessels no further apart than this stand on each other, m: a piece just
/// pushed off another, or bouncing on it, has not left it.
const STANDING_ON_M: f64 = 0.02;
/// A launched vessel stands as it was launched while its root is this near
/// where it was stood, m, turned no more than this, rad, and slower over
/// the ground than this, m/s: it settles and rocks by less, and an engine
/// that has begun to lift it is past the last.
const AS_LAUNCHED_M: f64 = 0.1;
const AS_LAUNCHED_RAD: f64 = 0.035;
const AS_LAUNCHED_M_S: f64 = 0.1;

/// A vessel in the physics.
struct Held {
    body: u32,
    handle: VesselHandle,
    /// The structure the body was built from: a change rebuilds it.
    revision: u64,
    parts: Vec<PartId>,
    /// Each part's pose in the root's frame, as the body was built.
    poses: Vec<(V3, Q)>,
    /// Each wing's stall, kept from step to step (`nova_aero::eval`).
    wings: BTreeMap<u32, WingState>,
    /// Steps in a row it has not stood on the ground ([`standing`]): a
    /// vessel on the ground leaves it only after [`LEAVE_GROUND_STEPS`] of
    /// them.
    unsupported: u32,
    /// Steps in a row it has touched neither ground nor scenery: another
    /// vessel holds nothing up by itself.
    off_ground: u32,
}

/// How many steps in a row a vessel on the ground must not stand on it
/// ([`standing`]) to be off it (0.1 s). A vessel standing on the ground
/// loses a contact for a step now and then as it rocks (#223); that is not
/// a lift-off, and a vessel standing on the pad stays before its launch.
const LEAVE_GROUND_STEPS: u32 = 5;

/// What the ground needs of a vessel's shape, worked out once per structure
/// (and again when the catalogue's meshes change).
#[derive(Clone, Copy, Debug)]
struct Shape {
    revision: u64,
    /// The radius about its root that holds every collider, m; `None` for
    /// a vessel with nothing to collide with.
    bound_m: Option<f64>,
    /// Its engines' thrust together, N.
    thrust_n: f64,
}

/// What [`Physics::sync`] did for the core to act on.
#[derive(Debug, Default)]
pub struct Synced {
    /// Vessels that cannot be held, having nothing to collide with: the
    /// core keeps them on rails.
    pub refused: Vec<VesselId>,
    /// Vessels taken off rails into the physics.
    pub entered: Vec<VesselId>,
    /// Vessels that would reach ground the server does not have yet (D33):
    /// one on rails stays there; any other is held where it is, turning
    /// with its body, its motion kept, until the ground arrives.
    pub waiting: Vec<VesselId>,
    /// The ground to ask KSP for (`TerrainWanted`).
    pub wanted: Vec<crate::ground::Wanted>,
}

/// What a step changed for the core to tell, and to carry out (design
/// §5.5: every structure change is the server's).
#[derive(Debug, Default)]
pub struct Stepped {
    /// Vessels whose situation changed.
    pub situation: BTreeSet<VesselId>,
    /// Joints that broke (VES-1), by the part whose joint to its parent it
    /// is, per vessel, in part order.
    pub broken: Vec<(VesselId, Vec<PartId>)>,
    /// Parts destroyed by striking something faster than their crash
    /// tolerance (VES-1), per vessel, in part order.
    pub crashed: Vec<(VesselId, Vec<PartId>)>,
    /// Every joint's gauge after the step (design §5.6), by the part on
    /// the child's side: force and torque, shares of its strength.
    pub gauges: BTreeMap<PartId, (f32, f32)>,
    /// The speed each part of `crashed` struck at, m/s.
    pub impact_speeds: BTreeMap<PartId, f64>,
    /// What the step did to each vessel it was asked to describe (the
    /// replay's trace), in id order.
    pub details: Vec<(VesselId, StepDetail)>,
}

/// A force and a moment about the vessel's centre of mass at the step's
/// start, world axes (body-centred): N and N·m.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wrench {
    pub force: [f64; 3],
    pub moment: [f64; 3],
}

impl Wrench {
    fn add(&mut self, com: V3, at: V3, force: V3, torque: V3) {
        self.force = arr(v3(self.force) + force);
        self.moment = arr(v3(self.moment) + (at - com).cross(force) + torque);
    }
}

/// One step of one vessel as the physics took it (the replay's trace;
/// built only for a vessel asked for): its motion after it, its mass in
/// it, what moved it by source, what it touched and what its joints bore.
#[derive(Clone, Debug, PartialEq)]
pub struct StepDetail {
    /// The step's number in its body's physics world.
    pub step: u64,
    /// The motion is cut over the step (a new body, an impact).
    pub cut: bool,
    /// The root's motion after the step.
    pub state: RigidState,
    pub mass_kg: f64,
    /// The centre of mass and its velocity after the step.
    pub com: [f64; 3],
    pub com_velocity: [f64; 3],
    /// Gravity (with velocity Verlet's half-kick), the actuators' loads
    /// (engines, RCS, wheels), the air, and what the contacts did
    /// ([`nova_physics::VesselReport::contact_force`]).
    pub gravity: Wrench,
    pub thrust: Wrench,
    pub aero: Wrench,
    pub contact: Wrench,
    pub contacts: Vec<(PartId, nova_physics::ContactPoint)>,
    pub joints: Vec<(PartId, nova_physics::JointLoad, nova_physics::JointStrength)>,
    /// Each part the air acted on, in part order; `None` with no model of
    /// the vessel or no air.
    pub air: Option<Vec<PartAir>>,
}

/// The air on one part in a step: the flow at its origin, in its own axes
/// (KSP's: +Y along its stack, +Z its belly), and the force and moment its
/// model gave.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartAir {
    pub part: PartId,
    pub mach: f64,
    /// FAR's angle of attack and sideslip, degrees: the flow's turn
    /// toward +Z and +X from +Y.
    pub alpha_deg: f64,
    pub sideslip_deg: f64,
    pub q_pa: f64,
    pub wrench: Wrench,
}

/// The flow [`air_loads`] evaluated each part in, kept when asked for.
struct AirSeen {
    air: nova_aero::eval::Air,
    /// Each part's index and its origin's velocity through the air, part
    /// axes.
    flows: Vec<(usize, [f64; 3])>,
}

/// The physics of every vessel the core holds in it.
#[derive(Default)]
pub struct Physics {
    worlds: BTreeMap<u32, nova_physics::World>,
    held: BTreeMap<VesselId, Held>,
    /// The ground known and asked for (architecture §5.10).
    ground: crate::ground::Ground,
    /// The ground of the bodies the server makes it for, by body.
    made: BTreeMap<u32, crate::made_ground::MadeGround>,
    /// Vessels held where they are until their ground arrives.
    waiting: BTreeSet<VesselId>,
    shapes: BTreeMap<VesselId, Shape>,
    /// How many times a vessel's parts were built for the physics.
    builds: u64,
    /// Calls to [`Physics::sync`], one a physics step: the clock requests
    /// for terrain expire by.
    syncs: u64,
    /// The vessels whose motion the last step cut (design §5.4): a new
    /// body (a launch, a split, off rails) or an impact. A viewer does not
    /// interpolate across it.
    cut: BTreeSet<VesselId>,
    /// The vessels that touched anything at the end of the last step.
    touching: BTreeSet<VesselId>,
    /// Vessels near scenery that has arrived, not yet seen to because they
    /// were not held: when they next are ([`Physics::settle_on_scenery`]).
    lift_on_entry: BTreeSet<VesselId>,
    /// The world was replaced ([`Physics::clear`]): the pairs it keeps
    /// apart are kept apart again once its vessels are held.
    restore_apart: bool,
}

/// What a held vessel's next step starts from (design §5.4, the response
/// model): its root's motion, its mass properties with its parts' masses
/// now (what the step sets), its centre of mass in the world, and whether
/// it touched anything in the last step.
#[derive(Clone, Copy, Debug)]
pub struct Rigid {
    pub state: RigidState,
    pub mass: nova_physics::MassProps,
    pub com: V3,
    pub contact: bool,
}

/// The air's force and torque on a held vessel as its next step would
/// have them, and how they change with its velocity and attitude (design
/// §5.4): world axes, the torque about the centre of mass. Row `j` of
/// `d_force_d_velocity` is the change per m/s along axis `j`; of
/// `d_torque_d_attitude`, per radian of turn about axis `j`.
#[derive(Clone, Copy, Debug, Default)]
pub struct AirResponse {
    pub force: [f64; 3],
    pub torque: [f64; 3],
    pub d_force_d_velocity: [[f64; 3]; 3],
    pub d_torque_d_attitude: [[f64; 3]; 3],
}

/// The steps the air's derivatives are taken over: m/s, and radians.
const AIR_DV_M_S: f64 = 0.01;
const AIR_DTHETA_RAD: f64 = 1.0e-4;

/// The force and the torque about `com`, world axes, of `loads` (the root's
/// axes, as [`crate::attitude::actuators::applied_loads`] gives them) on a
/// vessel whose root is at `state`.
pub fn world_wrench(state: &RigidState, com: V3, loads: &[crate::attitude::actuators::Load]) -> (V3, V3) {
    let (mut force, mut torque) = (V3::ZERO, V3::ZERO);
    for l in loads {
        if !(finite3(l.at) && finite3(l.force) && finite3(l.torque)) {
            continue;
        }
        let f = state.rotation * v3(l.force);
        let at = state.position + state.rotation * v3(l.at);
        force += f;
        torque += (at - com).cross(f) + state.rotation * v3(l.torque);
    }
    (force, torque)
}

fn v3(a: [f64; 3]) -> V3 {
    V3::new(a[0], a[1], a[2])
}

fn arr(v: V3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn quat(q: [f64; 4]) -> Q {
    let q = quat_unit(q);
    Q::from_xyzw(q[0], q[1], q[2], q[3])
}

fn finite3(a: [f64; 3]) -> bool {
    a.iter().all(|x| x.is_finite())
}

/// A point of KSP's part axes in the protocol's (Y and Z swapped; see
/// [`crate::world::RelativePose`]). The swap is a reflection, so a
/// direction or point goes as `(x, z, y)` and an axial vector (a moment, a
/// rate) as `-(x, z, y)`; each is its own inverse.
fn swap(p: [f64; 3]) -> [f64; 3] {
    [p[0], p[2], p[1]]
}

fn axial_swap(p: [f64; 3]) -> [f64; 3] {
    [-p[0], -p[2], -p[1]]
}

/// The body's rotation now: body-fixed axes into the inertial frame, and
/// its angular velocity.
fn planet(b: &nova_sim::Body, ut: f64) -> (Q, V3) {
    (Q::from_rotation_z(world::meridian(b, ut)), V3::new(0.0, 0.0, world::spin(b)))
}

/// Gravity of a point mass at `at` (body-centred), m/s².
fn gravity(mu: f64, at: V3) -> V3 {
    let r = at.length();
    if !(r > 0.0 && r.is_finite() && mu.is_finite()) {
        return V3::ZERO;
    }
    -at * (mu / (r * r * r))
}

/// The part's pose in the root's frame (protocol axes).
fn part_pose(v: &Vessel, part: PartId) -> Option<(V3, Q)> {
    let r = world::relative_pose(v, part)?;
    finite3(r.offset).then(|| (v3(r.offset), quat(r.rotation)))
}

/// The part's colliders (design §5.2): one convex hull of each of its
/// collider meshes in the state it is in ([`crate::catalog::PartDef::colliders`],
/// not FAR's choice for the air), in its own protocol axes. None for a part
/// with no collider mesh, or a procedural one (never flown).
fn hulls(p: &Part, state: crate::meshes::ShapeKey) -> Vec<Vec<V3>> {
    let Some(def) = p.def().filter(|d| d.shape.is_none()) else { return Vec::new() };
    // A leg's strut is the physics's to put out (`leg_specs`).
    let state = if def.leg.as_ref().is_some_and(|l| l.geometry.is_some()) { crate::meshes::ShapeKey::Folded } else { state };
    def.colliders(state)
        .iter()
        .map(|shape| shape.vertices.iter().filter(|v| finite3(**v)).map(|v| v3(swap(*v))).collect::<Vec<V3>>())
        .filter(|points| points.len() >= 4)
        .collect()
}

/// The joint between a part and its parent: on the part's own attach node
/// that holds it where the craft says (`Placement::attachment`), else
/// halfway between the two parts' origins along the line joining them.
/// Strength is the weaker part's (`[structure]`).
fn joint(v: &Vessel, part: &Part, parent: &Part) -> Option<JointSpec> {
    let def = part.def()?;
    let (at_part, rot_part) = part_pose(v, part.id)?;
    let (at_parent, _) = part_pose(v, parent.id)?;
    let toward = at_parent - at_part;
    let toward = if toward.length() > 1e-9 { toward.normalize() } else { rot_part * V3::Z };
    let attachment = part.placement.attachment.as_ref();
    let surface = attachment.is_some_and(|a| a.child_node_index < 0 || a.srf_attach_pos.is_some());
    let node = attachment
        .filter(|_| !surface)
        .and_then(|a| usize::try_from(a.child_node_index).ok())
        .and_then(|i| def.attach_nodes.get(i))
        .or(if surface { def.surface_node.as_ref() } else { None });
    let (at, axis, size) = match node {
        Some(n) if finite3(n.position) && finite3(n.orientation) => {
            let at = at_part + rot_part * v3(swap(n.position));
            let o = rot_part * v3(swap(n.orientation));
            // A node's orientation points along the joint; which way is
            // taken from where the parent is.
            let axis = if o.length() > 1e-9 { o.normalize() } else { toward };
            (at, if axis.dot(toward) < 0.0 { -axis } else { axis }, n.size.clamp(0, 255) as u8)
        }
        _ => ((at_part + at_parent) * 0.5, toward, 1),
    };
    let strength = |p: &Part| p.def().map(|d| (d.structure.breaking_force_kn, d.structure.breaking_torque_knm));
    let (f, t) = strength(part)?;
    let (pf, pt) = strength(parent).unwrap_or((f, t));
    Some(JointSpec { at, axis, node_size: size, breaking_force_kn: f.min(pf), breaking_torque_knm: t.min(pt), surface })
}

/// The vessel's parts as the physics takes them, in part order, with their
/// masses at `ut`.
fn part_specs(v: &Vessel, ut: f64, kerbal_kg: f64) -> Option<Vec<PartSpec>> {
    let index: BTreeMap<PartId, usize> = v.parts.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
    let mut out = Vec::with_capacity(v.parts.len());
    for (i, p) in v.parts.iter().enumerate() {
        let pose = part_pose(v, p.id)?;
        let parent = (i > 0).then(|| index.get(&p.parent).copied()).flatten().filter(|&j| j < i);
        let joint = parent.and_then(|j| joint(v, p, &v.parts[j]));
        let mass = p.mass(ut, kerbal_kg).value;
        out.push(PartSpec {
            id: p.id,
            parent,
            pose,
            hulls: hulls(p, crate::aero::shape_key(p)),
            mass_kg: if mass.is_finite() && mass > 0.0 { mass } else { 0.0 },
            joint,
            crash_tolerance_m_s: p.def().map_or(f64::INFINITY, |d| d.structure.crash_tolerance_m_s),
        });
    }
    Some(out)
}

/// The landing legs of `v` whose strut KSP has measured, by part index, as
/// they are now. The strut is a pole to the foot's sole, drawn in no
/// further than its travel lets it; the housing is what the model has of
/// the leg out that does not slide.
fn leg_specs(v: &Vessel) -> Vec<(usize, LegSpec)> {
    let mut out = Vec::new();
    let all: V3 = v.parts.iter().filter_map(|p| leg_up(v, p)).sum();
    for (i, p) in v.parts.iter().enumerate() {
        let (Some(def), Some(leg)) = (p.def(), p.leg.as_ref()) else { continue };
        let Some((l, g)) = def.leg.as_ref().and_then(|l| Some((l, l.geometry.as_deref()?))) else { continue };
        let up = v3(swap(g.axis));
        // Its foot is level when the craft stands on its legs: below what it
        // turns about, the way all the legs together point.
        let level = match part_pose(v, p.id) {
            Some((_, turn)) if all.length() > 0.5 => turn.inverse() * all.normalize(),
            _ => up,
        };
        let foot = v3(swap(g.foot)) - level * g.sole;
        let (x, y) = (up.any_orthonormal_vector(), up.cross(up.any_orthonormal_vector()));
        let mut strut = vec![foot];
        for at in [foot + up * STRUT_M, foot + up * (l.travel_m + 2.0 * STRUT_M)] {
            strut.extend([x, y, -x, -y].map(|d| at + d * STRUT_M));
        }
        let housing = def
            .colliders(crate::meshes::ShapeKey::Extended)
            .iter()
            .map(|shape| shape.vertices.iter().filter(|v| finite3(**v)).map(|v| v3(swap(*v))).collect::<Vec<V3>>())
            .filter(|points| points.len() >= 4)
            .collect();
        out.push((
            i,
            LegSpec {
                foot,
                up,
                strut,
                housing,
                travel_m: l.travel_m,
                preload_n: l.preload_n,
                spring_n_m: l.spring_n_per_m,
                damping_in_n_s_m: l.damping_in_n_s_per_m,
                damping_out_n_s_m: l.damping_out_n_s_per_m,
                strength_n: l.strength_n,
                stop_m: l.stop_m,
                out: leg.out,
                short_m: leg.short_m,
                up_m: leg.up_m,
            },
        ));
    }
    out
}

/// The most a leg's strut slides at with its foot on the ground, m/s: a
/// craft is lifted and let down, not thrown (LEG-4).
const LIFT_M_S: f64 = 0.2;

/// The way `p`'s strut is pushed in, in its vessel's rest axes.
fn leg_up(v: &Vessel, p: &Part) -> Option<V3> {
    let g = p.def()?.leg.as_ref()?.geometry.as_deref()?;
    Some(part_pose(v, p.id)?.1 * v3(swap(g.axis)))
}

/// A strut's half width for contacts, m.
const STRUT_M: f64 = 0.04;

/// [`part_specs`] with each leg's hulls as it stands now.
fn standing_parts(v: &Vessel, ut: f64, kerbal_kg: f64) -> Option<Vec<PartSpec>> {
    let mut parts = part_specs(v, ut, kerbal_kg)?;
    for (i, l) in leg_specs(v).into_iter().filter(|(_, l)| l.out) {
        parts[i].hulls = l.housing;
        parts[i].hulls.push(l.strut.iter().map(|x| *x + l.up * l.up_m).collect());
    }
    Some(parts)
}

/// Where every collider point of a craft is in its root's frame, its legs
/// as they stand.
fn standing_points(parts: &[PartSpec], legs: &[(usize, LegSpec)]) -> Vec<V3> {
    let mut out = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let mut add = |points: &[V3], by: V3| out.extend(points.iter().map(|x| p.pose.0 + p.pose.1 * (*x + by)));
        match legs.iter().find(|(k, l)| *k == i && l.out) {
            Some((_, l)) => {
                l.housing.iter().for_each(|h| add(h, V3::ZERO));
                add(&l.strut, l.up * l.up_m);
            }
            None => p.hulls.iter().for_each(|h| add(h, V3::ZERO)),
        }
    }
    out
}

/// What the legs' motors do in the step from now to `to` (the position
/// ramps are already advanced to it).
fn leg_drives(v: &Vessel, to: f64) -> Vec<LegDrive> {
    let mut out = Vec::new();
    for (i, p) in v.parts.iter().enumerate() {
        let Some((l, leg)) = p.def().and_then(|d| d.leg.as_ref()).zip(p.leg.as_ref()) else { continue };
        let Some(g) = l.geometry.as_deref() else { continue };
        let drawn = g.drawn_at(leg.deploy.position.at(to, 1.0));
        let short = drawn.unwrap_or(leg.short_m);
        // Just swung out: it starts from where it is on its axis now.
        let from = if leg.out { leg.short_m } else { short };
        out.push(LegDrive { part: i, out: drawn.is_some(), short_m: from, rate_m_s: (short - from) / STEP_S, give_m: ((l.lift_n - l.preload_n) / l.spring_n_per_m).max(0.0) });
    }
    out
}

/// Every part's mass at `ut`, kg, in part order.
fn masses(v: &Vessel, ut: f64, kerbal_kg: f64) -> Vec<f64> {
    v.parts
        .iter()
        .map(|p| {
            let m = p.mass(ut, kerbal_kg).value;
            if m.is_finite() && m > 0.0 {
                m
            } else {
                0.0
            }
        })
        .collect()
}

impl Physics {
    /// Whether `vessel` is in the physics now.
    pub fn holds(&self, vessel: VesselId) -> bool {
        self.held.contains_key(&vessel)
    }

    /// The centre of mass of a vessel held, world (body-centred): where
    /// gravity acts on it and its aerodynamic moment is taken about.
    pub fn centre_of_mass(&self, vessel: VesselId) -> Option<[f64; 3]> {
        let h = self.held.get(&vessel)?;
        Some(arr(self.worlds.get(&h.body)?.centre_of_mass(h.handle)))
    }

    /// The position and velocity of a held vessel's centre of mass, world:
    /// the state its trajectory follows when it goes on rails (D16).
    pub fn centre_of_mass_motion(&self, vessel: VesselId) -> Option<([f64; 3], [f64; 3])> {
        let h = self.held.get(&vessel)?;
        let w = self.worlds.get(&h.body)?;
        Some((arr(w.centre_of_mass(h.handle)), arr(w.centre_of_mass_velocity(h.handle))))
    }

    /// A vessel's angular momentum about its centre of mass, world axes,
    /// N m s.
    pub fn angular_momentum(&self, vessel: VesselId) -> Option<[f64; 3]> {
        let h = self.held.get(&vessel)?;
        Some(arr(self.worlds.get(&h.body)?.angular_momentum(h.handle)))
    }

    /// Each joint's load in the last step, unsmoothed, by the part on the
    /// child's side (what the gauges are smoothed from; tests and
    /// inspection). Empty for a vessel not held.
    pub fn joint_loads(&self, vessel: VesselId) -> Vec<(PartId, nova_physics::JointLoad)> {
        let Some(h) = self.held.get(&vessel) else { return Vec::new() };
        let Some(w) = self.worlds.get(&h.body) else { return Vec::new() };
        w.joint_loads(h.handle).into_iter().filter_map(|l| Some((*h.parts.get(l.part)?, l))).collect()
    }

    /// Each joint's load in the last step, unsmoothed, with its strength
    /// and its load smoothed for breaking: by the part on the child's
    /// side, in part order. Empty for a vessel not held.
    pub fn joints(&self, vessel: VesselId) -> Vec<(PartId, nova_physics::JointLoad, nova_physics::JointStrength)> {
        let Some(h) = self.held.get(&vessel) else { return Vec::new() };
        let Some(w) = self.worlds.get(&h.body) else { return Vec::new() };
        joints_of(w, h)
    }

    /// A held vessel's mass, kg, as its body has it.
    pub fn mass(&self, vessel: VesselId) -> Option<f64> {
        let h = self.held.get(&vessel)?;
        Some(self.worlds.get(&h.body)?.mass(h.handle))
    }

    /// A held vessel's linear momentum, kg m/s: its body's mass times its
    /// centre of mass's velocity.
    pub fn linear_momentum(&self, vessel: VesselId) -> Option<[f64; 3]> {
        let h = self.held.get(&vessel)?;
        let w = self.worlds.get(&h.body)?;
        Some(arr(w.centre_of_mass_velocity(h.handle) * w.mass(h.handle)))
    }

    /// `vessel`'s mass properties as its body has them, its parts' masses
    /// those of the world at `ut`, in its root's axes: what attitude control
    /// works with (one source with the motion it controls).
    pub fn attitude_mass(&self, world: &World, vessel: VesselId, ut: f64) -> Option<crate::attitude::mass::MassProps> {
        let m = self.rigid(world, vessel, ut)?.mass;
        let f = m.principal_frame;
        let props = crate::attitude::mass::from_principal(m.mass, arr(m.local_com), arr(m.principal), [f.x, f.y, f.z, f.w]);
        (props.mass > 0.0 && props.com.iter().chain(props.inertia.iter().flatten()).all(|x| x.is_finite())).then_some(props)
    }

    /// What `vessel`'s next step starts from ([`Rigid`]), its parts'
    /// masses those of the world at `ut`.
    pub fn rigid(&self, world: &World, vessel: VesselId, ut: f64) -> Option<Rigid> {
        let h = self.held.get(&vessel)?;
        let w = self.worlds.get(&h.body)?;
        let v = world.vessels.get(&vessel)?;
        let kg = masses(v, ut, world.kerbal_mass_kg);
        let kg = if kg.len() == h.parts.len() { kg } else { Vec::new() };
        let mass = w.mass_properties_at(h.handle, &kg);
        let state = w.state(h.handle);
        let com = state.position + state.rotation * mass.local_com;
        Some(Rigid { state, mass, com, contact: self.touching.contains(&vessel) })
    }

    /// The air on `vessel` as its next step would have it at `rigid`
    /// ([`AirResponse`]), by differences of the model's evaluation; zero
    /// with no model of it, or no air.
    pub fn air_response(&self, world: &World, bodies: &nova_sim::Ephemeris, models: &AeroModels, vessel: VesselId, rigid: &Rigid, ut: f64) -> AirResponse {
        let mut out = AirResponse::default();
        let (Some(h), Some(v)) = (self.held.get(&vessel), world.vessels.get(&vessel)) else { return out };
        let Some(b) = crate::trajectory::body(bodies, h.body) else { return out };
        let Some((model, _)) = models.get(vessel).filter(|(m, _)| crate::aero::model_is_of(m, v)) else { return out };
        let (_, spin) = planet(b, ut);
        let com = rigid.com;
        let wrench = |state: &RigidState| -> (V3, V3) {
            let mut wings = h.wings.clone();
            let mut force = V3::ZERO;
            let mut torque = V3::ZERO;
            for l in air_loads(model, b, v, state, com, spin, ut, &mut wings, None) {
                force += l.force;
                torque += (l.at - com).cross(l.force) + l.torque;
            }
            (force, torque)
        };
        let s = rigid.state;
        let (f, t) = wrench(&s);
        out.force = arr(f);
        out.torque = arr(t);
        let axes = [V3::X, V3::Y, V3::Z];
        for (j, e) in axes.iter().enumerate() {
            let moved = |d: f64| RigidState { velocity: s.velocity + *e * d, ..s };
            let (fp, _) = wrench(&moved(AIR_DV_M_S));
            let (fm, _) = wrench(&moved(-AIR_DV_M_S));
            out.d_force_d_velocity[j] = arr((fp - fm) / (2.0 * AIR_DV_M_S));
            // Turned about the centre of mass, which stays where it is and
            // moves as it did.
            let v_com = s.velocity + s.angular_velocity.cross(com - s.position);
            let turned = |d: f64| {
                let turn = Q::from_scaled_axis(*e * d);
                let position = com + turn * (s.position - com);
                RigidState {
                    position,
                    velocity: v_com + s.angular_velocity.cross(position - com),
                    rotation: (turn * s.rotation).normalize(),
                    angular_velocity: s.angular_velocity,
                }
            };
            let (_, tp) = wrench(&turned(AIR_DTHETA_RAD));
            let (_, tm) = wrench(&turned(-AIR_DTHETA_RAD));
            out.d_torque_d_attitude[j] = arr((tp - tm) / (2.0 * AIR_DTHETA_RAD));
        }
        out
    }

    /// Whether the last step cut `vessel`'s motion (a new body: a launch, a
    /// split, off rails; or an impact): the snapshot after it is marked so
    /// (design §5.4, §5.5).
    pub fn cut(&self, vessel: VesselId) -> bool {
        self.cut.contains(&vessel)
    }

    /// `original` has just been divided, in the world, into itself (if it
    /// is still there) and `pieces` (design §5.5): its body is replaced by
    /// one per vessel, each where its parts were in the whole and moving as
    /// they moved, at the whole's velocity at the piece's own centre of
    /// mass and its rate. With `impulse` (N s, a decoupler's push) and two
    /// vessels, each is pushed apart by it along the line between their
    /// centres of mass, which leaves the sum of their momenta as it was.
    /// Collider pairs of the pieces that overlap, as their hulls did in the
    /// whole, do not collide until they come apart, move deeper, or 2 s
    /// pass (`nova_physics::World::keep_apart`).
    /// Each vessel's kinematics are written from its new body. A vessel
    /// not held is left as the world has it; a piece that cannot be held
    /// (nothing to collide with, no mass) is left for the next
    /// [`Physics::sync`] to refuse.
    pub fn split(&mut self, world: &mut World, original: VesselId, pieces: &[VesselId], impulse: f64) {
        let Some(h) = self.held.remove(&original) else { return };
        let Some(w) = self.worlds.get_mut(&h.body) else { return };
        let s = w.state(h.handle);
        let partners = w.kept_apart_from(h.handle);
        w.remove_vessel(h.handle);
        let pose_of: BTreeMap<PartId, (V3, Q)> = h.parts.iter().copied().zip(h.poses.iter().copied()).collect();
        let (ut, kerbal_kg) = (world.ut, world.kerbal_mass_kg);
        let mut made = Vec::new();
        for id in std::iter::once(original).chain(pieces.iter().copied()) {
            let Some(v) = world.vessels.get_mut(&id) else { continue };
            let Some(&(at, turn)) = pose_of.get(&v.root()) else { continue };
            let offset = s.rotation * at;
            let state = RigidState {
                position: s.position + offset,
                velocity: s.velocity + s.angular_velocity.cross(offset),
                rotation: (s.rotation * turn).normalize(),
                angular_velocity: s.angular_velocity,
            };
            v.kinematics = kinematics_of(h.body, &state, v.kinematics.situation);
            v.carried = None;
            let Some(parts) = part_specs(v, ut, kerbal_kg) else { continue };
            if !(parts.iter().map(|p| p.mass_kg).sum::<f64>() > 0.0) || parts.iter().all(|p| p.hulls.is_empty()) {
                continue;
            }
            let poses = parts.iter().map(|p| p.pose).collect();
            let handle = w.add_vessel(parts, state, false);
            let legs = leg_specs(v);
            if !legs.is_empty() {
                w.fit_legs(handle, legs, None);
            }
            made.push((id, handle));
            self.held.insert(id, Held { body: h.body, handle, revision: v.revision, parts: v.part_ids(), poses, wings: BTreeMap::new(), unsupported: 0, off_ground: 0 });
        }
        // Where the pieces' hulls overlap, as they did in the whole, they do
        // not collide yet; and where a piece still overlaps what the whole
        // was kept apart from, that goes on to its end.
        for (i, &(_, a)) in made.iter().enumerate() {
            for &(_, b) in &made[i + 1..] {
                w.keep_apart(a, b);
            }
            for &(c, until) in &partners {
                w.keep_apart_until(a, c, until);
            }
        }
        if let [(_, a), (_, b)] = made[..] {
            let apart = w.centre_of_mass(b) - w.centre_of_mass(a);
            if impulse.is_finite() && impulse > 0.0 && apart.length() > 1e-9 {
                let j = apart.normalize() * impulse;
                w.apply_impulse(b, j);
                w.apply_impulse(a, -j);
            }
        }
        for (id, handle) in made {
            if let Some(v) = world.vessels.get_mut(&id) {
                v.kinematics = kinematics_of(h.body, &w.state(handle), v.kinematics.situation);
            }
            // The pieces' motion is not the whole's from before the split
            // (an impulse, new bodies): a snapshot taken now is cut, as the
            // first step of each new body is (design §5.5).
            self.cut.insert(id);
        }
        self.mirror_kept_apart(world);
    }

    /// How many collider pairs of split pieces are kept apart now, over
    /// every body.
    pub fn kept_apart_pairs(&self) -> usize {
        self.worlds.values().map(|w| w.kept_apart_pairs()).sum()
    }

    /// Scale the strength of `part`'s joint to its parent in `vessel`'s body
    /// by `factor` (development and tests, `DevOverloadJoint`). False if
    /// the vessel is not held or the part has no joint there.
    pub fn overload_joint(&mut self, vessel: VesselId, part: PartId, factor: f64) -> bool {
        let Some(h) = self.held.get(&vessel) else { return false };
        let Some(index) = h.parts.iter().position(|p| *p == part) else { return false };
        let Some(w) = self.worlds.get_mut(&h.body) else { return false };
        w.scale_joint_strength(h.handle, index, factor)
    }

    /// The dynamic pressure, Pa, on a held vessel: the server's air at its
    /// centre of mass's altitude, and its centre of mass's speed through
    /// that air, which turns with the body (AERO-17).
    pub fn dynamic_pressure(&self, vessel: VesselId, bodies: &nova_sim::Ephemeris) -> Option<f64> {
        let h = self.held.get(&vessel)?;
        let w = self.worlds.get(&h.body)?;
        let b = crate::trajectory::body(bodies, h.body)?;
        let com = w.centre_of_mass(h.handle);
        let air = crate::aero::air(b.atmosphere.as_ref(), com.length() - b.radius);
        let spin = V3::new(0.0, 0.0, world::spin(b));
        let speed = (w.centre_of_mass_velocity(h.handle) - spin.cross(com)).length();
        let q = 0.5 * air.density_kg_m3 * speed * speed;
        q.is_finite().then_some(q)
    }

    /// Let go of every vessel (a replaced world): each is built again from
    /// the world's kinematics when it is next held. The ground stays, its
    /// colliders built again (`scenery`: the core's records of KSP's).
    pub fn clear(&mut self, bodies: &nova_sim::Ephemeris, scenery: &BTreeMap<String, crate::scenery_cache::SceneryRecord>) {
        self.waiting.clear();
        self.shapes.clear();
        self.cut.clear();
        self.touching.clear();
        self.lift_on_entry.clear();
        self.restore_apart = true;
        self.held.clear();
        // Made ground is made again under the new timeline's vessels.
        for m in self.made.values_mut() {
            m.forget();
        }
        // Every body's physics is made anew with its ground, so that the new
        // timeline steps the same whatever the old one did: Rapier's state
        // (its handles, its broad phase) is the history of what was put in
        // it and taken out (a journal's replay starts from this).
        // What cannot be built is left out, never the old timeline's
        // worlds kept (with their vessels in them).
        for why in self.build_ground(bodies, scenery) {
            log::error!(target: "physics", "a piece of the ground could not be built again: {why}; it is left out");
        }
    }

    /// Whether ground the server asked for has not come yet.
    pub fn awaiting_ground(&self) -> bool {
        !self.ground.asked.is_empty()
    }

    /// Let go of one vessel; it is built again from its kinematics when it
    /// is next held.
    pub fn forget(&mut self, vessel: VesselId) {
        if let Some(h) = self.held.remove(&vessel) {
            if let Some(w) = self.worlds.get_mut(&h.body) {
                w.remove_vessel(h.handle);
            }
        }
    }

    fn world(&mut self, body: u32) -> &mut nova_physics::World {
        self.worlds.entry(body).or_insert_with(|| nova_physics::World::new(Params { dt: STEP_S, ..Params::default() }))
    }

    /// The pad of a launch site, once, until KSP sends the site's scenery
    /// (architecture D33): a flat slab at the site's altitude, which stands
    /// in for the ground over its square. A site on a body the server does
    /// not know, or that is not numbers, has none. It goes into the store
    /// KSP's scenery does ([`Physics::scenery`]).
    pub fn add_site_pad(&mut self, bodies: &nova_sim::Ephemeris, site: &LaunchSite) {
        if self.ground.scenery.contains_key(&(site.body, site.name.clone())) {
            return;
        }
        let Some(b) = bodies.bodies().iter().find(|b| b.id.0 == site.body) else { return };
        let (lat, lon) = (site.latitude, site.longitude);
        if ![lat, lon, site.altitude, b.radius].iter().all(|x| x.is_finite()) {
            return;
        }
        let up = V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
        let east = V3::new(-lon.sin(), lon.cos(), 0.0);
        let north = V3::new(-lat.sin() * lon.cos(), -lat.sin() * lon.sin(), lat.cos());
        let top = b.radius + site.altitude;
        let mut vertices = Vec::new();
        for depth in [PAD_THICK_M, 0.0] {
            for e in [-PAD_HALF_M, PAD_HALF_M] {
                for n in [-PAD_HALF_M, PAD_HALF_M] {
                    vertices.push(up * (top - depth) + east * e + north * n);
                }
            }
        }
        // Index = 4·(top) + 2·(east high) + (north high); faces outward.
        let quads: [[u32; 4]; 6] = [[4, 6, 7, 5], [0, 1, 3, 2], [2, 3, 7, 6], [0, 4, 5, 1], [1, 5, 7, 3], [0, 2, 6, 4]];
        let mut triangles = Vec::new();
        for [a, b, c, d] in quads {
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
        let disc = crate::ground::Disc { body: site.body, centre: up, radius_m: PAD_HALF_M };
        let pad = crate::ground::Pad { stands_for: disc, vertices: vertices.clone(), triangles: triangles.clone() };
        self.put_scenery(site, vertices, triangles, Some(pad));
    }

    /// A launch site's scenery from KSP (`Scenery`, D33): it replaces what
    /// the server had for the site, the stand-in pad included. It is not
    /// the ground: that comes as terrain patches.
    pub fn scenery(&mut self, site: &LaunchSite, vertices: &[[f64; 3]], triangles: &[u32]) -> Result<(), crate::ground::Refusal> {
        let (vertices, triangles) = crate::ground::check_scenery(vertices, triangles)?;
        self.put_scenery(site, vertices, triangles, None);
        Ok(())
    }

    fn put_scenery(&mut self, site: &LaunchSite, vertices: Vec<V3>, triangles: Vec<[u32; 3]>, pad: Option<crate::ground::Pad>) {
        let key = (site.body, site.name.clone());
        if let Some((old, _)) = self.ground.scenery.remove(&key) {
            self.world(site.body).remove_ground(old);
        }
        let id = self.ground.next_ground_id();
        self.world(site.body).add_scenery(id, vertices, triangles);
        self.ground.scenery.insert(key, (id, pad));
        self.ground.generation += 1;
    }

    /// Quads of a body's ground from KSP (`TerrainQuads`, D33): each is
    /// kept in the world, and as a triangle mesh on the body's ground, in
    /// place of one held under the same key. Nothing is kept if any of
    /// them is refused. Requests are answered by the quads they asked for;
    /// a late answer to request `request_id`, which the server no longer
    /// has, is superseded: KSP answers a request when it can, and the
    /// server may have let it go by then.
    pub fn terrain_quads(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris, request_id: u32, body: u32, quads: &[crate::ground::QuadIn]) -> Result<(), crate::ground::Refusal> {
        let Some(b) = crate::trajectory::body(bodies, body).filter(|b| b.radius.is_finite() && b.radius > 0.0) else {
            return Err(crate::ground::Refusal::Unknown(format!("there is no body {body}")));
        };
        if self.made.contains_key(&body) {
            return Err(crate::ground::Refusal::Superseded(format!("the server makes {}'s ground", b.name)));
        }
        let Some(lattice) = b.surface.lattice.as_ref() else {
            return Err(crate::ground::Refusal::Unknown(format!("{} has no terrain", b.name)));
        };
        let checked = quads.iter().map(|q| crate::ground::check_quad(lattice, b.radius, q)).collect::<Result<Vec<_>, _>>()?;
        // Only what was asked for and not yet answered: what no vessel
        // needs would never be let go outside the physics, and be saved.
        if let Some((key, _)) = checked.iter().find(|(k, _)| !self.ground.asked.values().any(|w| w.body == body && w.quads.contains(k))) {
            if !self.ground.asked.contains_key(&request_id) {
                return Err(crate::ground::Refusal::Superseded(format!("terrain request {request_id} is no longer asked for")));
            }
            return Err(crate::ground::Refusal::Invalid(format!("the terrain quad {key:?} was not asked for")));
        }
        for (key, quad) in checked {
            world.terrain.insert((body, key), std::sync::Arc::new(quad));
            for w in self.ground.asked.values_mut().filter(|w| w.body == body) {
                w.quads.remove(&key);
            }
        }
        self.ground.asked.retain(|_, w| !w.quads.is_empty());
        self.sync_terrain(world, bodies);
        Ok(())
    }

    /// The bodies whose ground the server makes, and what of: in place of
    /// those there were. A body's number may be another planet's now (KSP
    /// counts them its own way): nothing of the ground of one is the other's,
    /// neither its caves nor its patches.
    pub fn set_terrains(&mut self, terrains: BTreeMap<u32, std::sync::Arc<nova_terrain::Terrain>>) {
        for body in self.made.keys().copied().collect::<Vec<_>>() {
            let same = |t: &std::sync::Arc<nova_terrain::Terrain>| self.made[&body].terrain().planet().name == t.planet().name;
            if !terrains.get(&body).is_some_and(same) {
                for id in self.made.remove(&body).map(|m| m.ids().collect::<Vec<_>>()).unwrap_or_default() {
                    self.world(body).remove_ground(id);
                }
            }
        }
        for (body, terrain) in terrains {
            self.set_terrain(body, terrain, None);
        }
    }

    /// `body`'s ground is `terrain`, made here and never asked of KSP. The
    /// one place a body's ground changes: it may be called while vessels
    /// stand on it, and what is held of it (within `within`, a direction
    /// and metres along the surface about it, if the change is no wider) is
    /// made again and its colliders replaced by [`Physics::settle_ground`],
    /// or else at the next [`Physics::sync`], before the next step.
    pub fn set_terrain(&mut self, body: u32, terrain: std::sync::Arc<nova_terrain::Terrain>, within: Option<(V3, f64)>) {
        match self.made.get_mut(&body) {
            Some(m) => m.replace(terrain, within),
            None => {
                self.made.insert(body, crate::made_ground::MadeGround::new(terrain));
            }
        }
    }

    /// The making of `body`'s ground with `edits`, of which `edit` is new
    /// (`crate::made_ground::MadeGround::prepare`). `None`: it is KSP's.
    pub fn prepare_ground(&mut self, world: &World, bodies: &nova_sim::Ephemeris, body: u32, edits: Vec<nova_terrain::Edit>, edit: &nova_terrain::Edit) -> Option<crate::made_ground::Preparation> {
        let near = self.near_change(world, bodies, body, crate::made_ground::within(edit));
        let m = self.made.get(&body)?;
        let standing = near.iter().filter(|n| world.vessels.get(&n.id).is_some_and(|v| v.on_rails()));
        Some(m.prepare(edits, edit, standing.flat_map(|n| m.under(n.at, n.bound_m)).collect()))
    }

    /// The vessels on `body` not in orbit, over the ground `within` a
    /// direction (or any of it) by their bounds, where they are now.
    fn near_change(&mut self, world: &World, bodies: &nova_sim::Ephemeris, body: u32, within: Option<(V3, f64)>) -> Vec<Near> {
        let Some(b) = crate::trajectory::body(bodies, body) else { return Vec::new() };
        let back = planet(b, world.ut).0.inverse();
        let mut out = Vec::new();
        for v in world.vessels.values().filter(|v| v.orbit.is_none()) {
            let k = v.rails_kinematics(bodies, world.ut).unwrap_or(v.kinematics);
            let at = back * v3(k.position);
            let Some(up) = at.try_normalize().filter(|_| k.body == body) else { continue };
            let Some(bound_m) = self.shape(v, world.ut, world.kerbal_mass_kg).bound_m else { continue };
            if within.is_none_or(|(dir, reach_m)| (up - dir.normalize_or_zero()).length() * b.radius <= reach_m + bound_m) {
                let state = RigidState { position: v3(k.position), velocity: v3(k.velocity), rotation: quat(k.rotation), angular_velocity: v3(k.angular_velocity) };
                out.push(Near { id: v.id, at, bound_m, state });
            }
        }
        out
    }

    /// `body`'s ground was `was` until now ([`Physics::set_terrain`], with the
    /// same `within`): the new is put under what stands on it, and a vessel
    /// it has risen into, standing or in the air, is moved straight up out of
    /// it by what its colliders need ([`Physics::ground_lift`]), with its
    /// motion. One it does not reach stays where it is (a launch pad stands
    /// above the ground), and so does one in a cave; one whose ground has
    /// sunk is left to fall. Those that touch one another move together: what
    /// rests on a vessel goes on resting on it. All of it is done when this
    /// returns, so that the world can be saved. `made`: what was made ready.
    /// The vessels moved on rails.
    #[allow(clippy::too_many_arguments)]
    pub fn settle_ground(
        &mut self,
        world: &mut World,
        bodies: &nova_sim::Ephemeris,
        body: u32,
        was: &nova_terrain::Terrain,
        within: Option<(V3, f64)>,
        made: Option<crate::made_ground::Prepared>,
        pool: &crate::pool::Pool,
    ) -> Vec<VesselId> {
        use crate::made_ground::{in_cave, surface_height};
        let mut on_rails = Vec::new();
        let (Some(b), Some(now)) = (crate::trajectory::body(bodies, body), self.terrain(body).cloned()) else { return on_rails };
        let mut near = self.near_change(world, bodies, body, within);
        near.retain(|n| {
            // No need to ask of one well above the ground about it: the
            // ground between two of these places is not that much higher.
            let up = n.at.normalize();
            let east = V3::Z.cross(up).try_normalize().unwrap_or(V3::X);
            let north = up.cross(east);
            let ground = (0..17).map(|i| {
                let (s, c) = (i as f64 * std::f64::consts::FRAC_PI_4).sin_cos();
                let d = [0.0, 0.5, 1.0][(i + 7) / 8] * n.bound_m / b.radius;
                surface_height(&now, (up + (east * c + north * s) * d).normalize())
            });
            n.at.length() - 2.0 * n.bound_m <= b.radius + ground.fold(f64::MIN, f64::max) && !in_cave(was, n.at)
        });
        let Some(m) = self.made.get_mut(&body) else { return on_rails };
        let under = near.iter().flat_map(|n| m.under(n.at, n.bound_m)).collect();
        let new = m.settle(under, made, pool);
        let gone: Vec<u64> = new.iter().filter_map(|(k, _)| m.held.remove(k)).collect();
        let ids: Vec<u64> = new.iter().map(|_| self.ground.next_ground_id()).collect();
        m.held.extend(new.iter().map(|(k, _)| *k).zip(ids.iter().copied()));
        let w = self.world(body);
        gone.into_iter().for_each(|id| w.remove_ground(id));
        for (id, mesh) in ids.into_iter().zip(new) {
            if let (_, Some(mesh)) = mesh {
                w.add_ground(id, &mesh);
            }
        }
        // How far each must go by itself.
        let (ut, kerbal_kg) = (world.ut, world.kerbal_mass_kg);
        let mut lifts: BTreeMap<VesselId, V3> = BTreeMap::new();
        for n in &near {
            let Some(parts) = world.vessels.get(&n.id).and_then(|v| standing_parts(v, ut, kerbal_kg)) else { continue };
            if let Some((up, m)) = self.ground_lift(b, &n.state, &standing_points(&parts, &[]), ut).filter(|&(_, m)| m - PAD_CLEARANCE_M > SCENERY_PENETRATION_M) {
                lifts.insert(n.id, up * m);
            }
        }
        if lifts.is_empty() {
            return on_rails;
        }
        // And with those it touches: as far as the one that must go farthest.
        let mut left: Vec<(Near, Vec<PartSpec>)> = Vec::new();
        for n in self.near_change(world, bodies, body, None) {
            if let Some(parts) = world.vessels.get(&n.id).and_then(|v| standing_parts(v, ut, kerbal_kg)).filter(|_| !in_cave(was, n.at)) {
                left.push((n, parts));
            }
        }
        while let Some(i) = left.iter().position(|(n, _)| lifts.contains_key(&n.id)) {
            let mut group = vec![left.remove(i)];
            let mut looked = 0;
            while let Some((n, parts)) = group.get(looked) {
                let touches = |(o, other): &(Near, Vec<PartSpec>)| {
                    (o.at - n.at).length() <= o.bound_m + n.bound_m + STANDING_ON_M && nova_physics::touching((parts, &n.state), (other, &o.state), STANDING_ON_M)
                };
                let (with, rest) = left.into_iter().partition(touches);
                left = rest;
                group.extend::<Vec<_>>(with);
                looked += 1;
            }
            let lift = group.iter().filter_map(|(n, _)| lifts.get(&n.id)).copied().max_by(|a, b| a.length().total_cmp(&b.length())).unwrap_or(V3::ZERO);
            for (n, _) in group {
                let Some(v) = world.vessels.get_mut(&n.id) else { continue };
                log::info!(target: "physics", "vessel {} ({}): the ground rose into it or what it touches: lifted {:.3} m", n.id, v.name, lift.length());
                if let Some(at) = &mut v.stood {
                    at.position = arr(v3(at.position) + planet(b, ut).0.inverse() * lift);
                }
                if let Some(s) = &mut v.surface {
                    s.position = arr(v3(s.position) + planet(b, ut).0.inverse() * lift);
                    v.dirty = true;
                    on_rails.push(n.id);
                } else {
                    v.kinematics.position = arr(v3(v.kinematics.position) + lift);
                    v.carried = None;
                    self.forget(n.id);
                }
            }
        }
        on_rails
    }

    /// The bodies whose ground is made, and what of.
    pub fn terrains(&self) -> BTreeMap<u32, std::sync::Arc<nova_terrain::Terrain>> {
        self.made.iter().map(|(b, m)| (*b, m.terrain().clone())).collect()
    }

    /// The ground `body` is made with; `None`: it is KSP's.
    pub fn terrain(&self, body: u32) -> Option<&std::sync::Arc<nova_terrain::Terrain>> {
        self.made.get(&body).map(|m| m.terrain())
    }

    /// The ground made on `body`, as it is held. For inspection.
    pub fn made_ground(&self, body: u32) -> Option<&crate::made_ground::MadeGround> {
        self.made.get(&body)
    }

    /// See that the caves of the bodies whose ground is made are there in
    /// time (`crate::made_ground`): begun if a vessel is about their body or
    /// on its way to it, and, after what may have put one anywhere
    /// (`moved`: a load), waited for where one is near. Changes nothing that
    /// the simulation can see.
    pub fn ready_caves(&mut self, world: &World, bodies: &nova_sim::Ephemeris, pool: &crate::pool::Pool, moved: bool) {
        for (&body, m) in self.made.iter_mut().filter(|(_, m)| if moved { m.awaits_caves() } else { !m.caves_begun() }) {
            let about = |v: &&Vessel| v.kinematics.body == body || v.trajectory.patches.iter().any(|p| p.orbit.body == body);
            let mut vessels = world.vessels.values().filter(about).peekable();
            if vessels.peek().is_none() {
                continue;
            }
            m.start_caves(pool);
            let Some(b) = crate::trajectory::body(bodies, body).filter(|_| moved) else { continue };
            let turn = planet(b, world.ut).0.inverse();
            for v in vessels {
                let k = v.rails_kinematics(bodies, world.ut).unwrap_or(v.kinematics);
                if k.body == body {
                    m.finish_caves_near(turn * v3(k.position));
                }
            }
        }
    }

    /// Make the ground the vessels of `keep` need, on each body whose
    /// ground is made (`crate::made_ground`), and let go of what none does:
    /// the vessels that must wait for more of it.
    fn make_ground(&mut self, world: &World, bodies: &nova_sim::Ephemeris, keep: &BTreeSet<VesselId>, known: &BTreeSet<VesselId>, pool: &crate::pool::Pool) -> BTreeSet<VesselId> {
        let mut lacking = BTreeSet::new();
        let ut = world.ut;
        for body in self.made.keys().copied().collect::<Vec<_>>() {
            let Some(b) = crate::trajectory::body(bodies, body) else { continue };
            let (turn, spin) = planet(b, ut);
            let mut vessels = Vec::new();
            for id in keep {
                let Some(v) = world.vessels.get(id) else { continue };
                let k = v.rails_kinematics(bodies, ut).unwrap_or(v.kinematics);
                if k.body != body {
                    continue;
                }
                let shape = self.shape(v, ut, world.kerbal_mass_kg);
                let Some(bound) = shape.bound_m else { continue };
                let mass = v.mass(ut, world.kerbal_mass_kg);
                let at = v3(k.position);
                let sweep = crate::made_ground::Sweep {
                    at: turn.inverse() * at,
                    velocity: turn.inverse() * (v3(k.velocity) - spin.cross(at)),
                    // An orbit is the centre of mass's: the root is within
                    // the bounds of it.
                    bound_m: if v.orbit.is_some() { 2.0 * bound } else { bound },
                    accel: if mass > 0.0 { lit_thrust(v) / mass } else { 0.0 } + gravity(b.mu, at).length(),
                };
                vessels.push(crate::made_ground::Needs { vessel: *id, sweep, entering: !known.contains(id) });
            }
            let Some(m) = self.made.get_mut(&body) else { continue };
            if vessels.is_empty() && m.is_bare() {
                continue;
            }
            let changes = m.tick(&vessels, self.syncs, pool);
            let mut gone: Vec<u64> = changes.let_go.iter().chain(changes.new.iter().map(|(k, _)| k)).filter_map(|k| m.held.remove(k)).collect();
            gone.extend(changes.caves_gone);
            let mut put: Vec<(u64, Option<nova_physics::GroundMesh>)> = Vec::new();
            for (k, mesh) in changes.new {
                let id = self.ground.next_ground_id();
                m.held.insert(k, id);
                put.push((id, mesh));
            }
            for (i, mesh) in changes.caves {
                let id = self.ground.next_ground_id();
                m.hold_cave(i, id);
                put.push((id, mesh));
            }
            let w = self.world(body);
            for id in gone {
                w.remove_ground(id);
            }
            for (id, mesh) in put {
                if let Some(mesh) = mesh {
                    w.add_ground(id, &mesh);
                }
            }
            lacking.extend(changes.lacking);
        }
        lacking
    }

    /// Give each body's ground a collider for every quad the world keeps,
    /// and none for a quad it does not.
    fn sync_terrain(&mut self, world: &World, bodies: &nova_sim::Ephemeris) {
        let gone: Vec<(u32, crate::ground::QuadKey)> = self
            .ground
            .quads
            .iter()
            .filter(|(k, (_, q))| world.terrain.get(*k).is_none_or(|w| !std::sync::Arc::ptr_eq(w, q)))
            .map(|(k, _)| *k)
            .collect();
        for k in gone {
            if let Some((id, _)) = self.ground.quads.remove(&k) {
                self.world(k.0).remove_ground(id);
                self.ground.generation += 1;
            }
        }
        for (k, q) in &world.terrain {
            if self.ground.quads.contains_key(k) || self.made.contains_key(&k.0) {
                continue;
            }
            let Some(b) = crate::trajectory::body(bodies, k.0) else { continue };
            let (vertices, triangles) = crate::ground::ground_mesh(q, b.surface.ocean.then_some(b.radius));
            let id = self.ground.next_ground_id();
            self.world(k.0).add_terrain(id, vertices, triangles);
            self.ground.quads.insert(*k, (id, q.clone()));
            self.ground.generation += 1;
        }
    }

    /// What is held of the ground made on `body` is as if it could not have
    /// been made (tests: [`crate::core::Core::bare_ground_for_test`]).
    pub fn bare_for_test(&mut self, body: u32) {
        let ids: Vec<u64> = self.made.get(&body).map(|m| m.ids().collect()).unwrap_or_default();
        let w = self.world(body);
        ids.into_iter().for_each(|id| w.remove_ground(id));
    }

    /// Ask for the quads under `disc` (tests: [`crate::core::Core::ask_ground_for_test`]).
    pub fn ask_for_test(&mut self, b: &nova_sim::Body, disc: crate::ground::Disc) -> Option<crate::ground::Wanted> {
        let quads = crate::ground::quads_under(b.surface.lattice.as_ref()?, &disc, b.radius);
        Some(self.ground.ask(disc.body, quads, self.syncs))
    }

    /// A new client: what was asked of the last is asked again when needed.
    pub fn forget_requests(&mut self) {
        self.ground.forget_requests();
    }

    /// The catalogue's meshes changed: every vessel's colliders are worked
    /// out again when next needed.
    pub fn forget_shapes(&mut self) {
        self.shapes.clear();
    }

    /// Requests for terrain sent and not answered.
    pub fn terrain_asked(&self) -> Vec<crate::ground::Wanted> {
        self.ground.asked.values().cloned().collect()
    }

    /// How many terrain quads have colliders.
    pub fn terrain_quads_held(&self) -> usize {
        self.ground.quads.len() + self.made.values().map(|m| m.held.len()).sum::<usize>()
    }

    /// How many patches of ground the server has made.
    pub fn patches_made(&self) -> u64 {
        self.made.values().map(|m| m.made).sum()
    }

    /// Whether `vessel` is held where it is until its ground arrives.
    pub fn waiting(&self, vessel: VesselId) -> bool {
        self.waiting.contains(&vessel)
    }

    /// How many times a vessel's parts have been built for the physics
    /// (each body made, and each shape worked out).
    pub fn builds(&self) -> u64 {
        self.builds
    }

    /// The vessel's shape for the ground, worked out once per structure.
    fn shape(&mut self, v: &Vessel, ut: f64, kerbal_kg: f64) -> Shape {
        if let Some(s) = self.shapes.get(&v.id).filter(|s| s.revision == v.revision) {
            return *s;
        }
        self.builds += 1;
        let parts = part_specs(v, ut, kerbal_kg).unwrap_or_default();
        let bound = parts
            .iter()
            .flat_map(|p| p.hulls.iter().flatten().map(move |x| (p.pose.0 + p.pose.1 * *x).length()))
            .chain(leg_specs(v).iter().flat_map(|(i, l)| {
                let (at, turn) = parts[*i].pose;
                l.housing.iter().flatten().chain(&l.strut).map(move |x| (at + turn * *x).length()).collect::<Vec<f64>>()
            }))
            .filter(|d| d.is_finite())
            .max_by(f64::total_cmp);
        let thrust_n = v.parts.iter().filter_map(|p| p.def()?.engine.as_ref().map(|e| e.max_thrust)).filter(|t| t.is_finite() && *t > 0.0).sum();
        let shape = Shape { revision: v.revision, bound_m: bound, thrust_n };
        self.shapes.insert(v.id, shape);
        shape
    }

    /// The ground `v` needs over `horizon_s` from its state `k`.
    fn need(b: &nova_sim::Body, k: &Kinematics, shape: &Shape, mass: f64, ut: f64, horizon_s: f64) -> Option<crate::ground::Disc> {
        let bound = shape.bound_m?;
        let (turn, spin) = planet(b, ut);
        let position = v3(k.position);
        let accel = if mass > 0.0 { shape.thrust_n / mass } else { 0.0 } + gravity(b.mu, position).length();
        crate::ground::need(b.id.0, b.radius, b.surface.highest_m, turn, spin, position, v3(k.velocity), bound, accel, horizon_s)
    }

    /// Hold exactly the vessels of `keep` (each in the world and
    /// materialised): a vessel that left is let go, a new one (or one
    /// whose structure or body changed) is built from its kinematics, and
    /// one on rails is taken off them, its body made from its trajectory's
    /// state at the world's UT (design §5.2): in orbit its centre of mass
    /// where the orbit has it (the orbit is the centre of mass's, D16), on
    /// the ground its root where it stands on the turning body.
    ///
    /// The ground (architecture §5.10): every vessel of `keep` whose sweep
    /// over [`crate::ground::ASK_AHEAD`] horizons of `horizon_s` (the round
    /// trip plus a margin, [`crate::ground::HORIZON_S`] locally) reaches
    /// ground neither
    /// known nor asked for has it asked for; one whose sweep over one
    /// horizon reaches ground not known is not held (it waits, see
    /// [`Synced::waiting`]), whether it was or not. Patches far from every
    /// vessel of `keep` are let go.
    ///
    /// On a body whose ground the server makes (`crate::made_ground`) it is
    /// made here, on `pool`, and nothing is asked for.
    ///
    /// What cannot be held for want of a collidable part is left for the
    /// core to keep on rails (it stays on them if it is). A vessel with no
    /// mass, or parts whose poses are not numbers, is not held either.
    pub fn sync(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris, keep: &BTreeSet<VesselId>, horizon_s: f64, pool: &crate::pool::Pool) -> Synced {
        use crate::ground::ASK_AHEAD;
        let mut out = Synced::default();
        self.syncs += 1;
        self.ground.expire(self.syncs);
        self.sync_terrain(world, bodies);
        let was_held: Vec<VesselId> = self.held.keys().copied().collect();
        let stale: Vec<VesselId> = self
            .held
            .iter()
            .filter(|(id, h)| {
                !keep.contains(id) || world.vessels.get(id).is_none_or(|v| v.on_rails() || v.revision != h.revision || v.kinematics.body != h.body || v.part_ids() != h.parts)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in stale {
            self.forget(id);
        }
        self.shapes.retain(|id, _| world.vessels.contains_key(id));
        self.lift_on_entry.retain(|id| world.vessels.get(id).is_some_and(|v| !v.on_rails()));
        let was_waiting = std::mem::take(&mut self.waiting);
        let known = was_held.into_iter().chain(was_waiting.iter().copied()).collect();
        let unmade = self.make_ground(world, bodies, keep, &known, pool);
        let ut = world.ut;
        let kerbal_kg = world.kerbal_mass_kg;
        // What each vessel's sweep covers, widened: the quads kept.
        let mut regions: Vec<crate::ground::Disc> = Vec::new();
        for id in keep {
            let Some(v) = world.vessels.get(id) else { continue };
            // Off rails: from where the trajectory has it now.
            let (k, at_com) = match v.rails_kinematics(bodies, ut) {
                Some(k) => (k, v.orbit.is_some()),
                None => (v.kinematics, false),
            };
            let Some(b) = crate::trajectory::body(bodies, k.body) else { continue };
            if !(finite3(k.position) && finite3(k.velocity) && finite3(k.angular_velocity) && k.rotation.iter().all(|x| x.is_finite())) {
                continue;
            }
            let shape = self.shape(v, ut, kerbal_kg);
            if shape.bound_m.is_none() {
                if !v.on_rails() {
                    log::warn!(target: "physics", "vessel {id} ({}) has no part with a collider: it stays on rails", v.name);
                }
                self.forget(*id);
                out.refused.push(*id);
                continue;
            }
            let mass = v.mass(ut, kerbal_kg);
            // Ask ahead of need (design §5.8) for the quads neither held nor
            // asked for.
            let lattice = b.surface.lattice.as_ref();
            let made = self.made.contains_key(&b.id.0);
            if let Some(ahead) = Physics::need(b, &k, &shape, mass, ut, horizon_s * ASK_AHEAD).filter(|_| !made) {
                regions.push(crate::ground::Disc { radius_m: ahead.radius_m + crate::ground::KEEP_MARGIN_M, ..ahead });
                if let Some(lattice) = lattice {
                    let lacking: Vec<crate::ground::QuadKey> = self.ground.lacking(lattice, &ahead, b.radius).into_iter().collect();
                    for chunk in lacking.chunks(crate::ground::MAX_ASK_QUADS) {
                        out.wanted.push(self.ground.ask(b.id.0, chunk.iter().copied().collect(), self.syncs));
                    }
                }
            }
            // Hold where it is what would reach ground the server lacks: on
            // the ground on rails it stays there; anything else is held
            // where it is with its motion, one on an orbit taken off it
            // first (its body made and let go of at once, so that its
            // root is where the orbit has its centre of mass).
            let wait = match made {
                true => unmade.contains(id),
                false => Physics::need(b, &k, &shape, mass, ut, horizon_s).is_some_and(|now| !self.ground.known(lattice, &now, b.radius)),
            };
            if wait {
                if self.held.contains_key(id) || (!v.on_rails() && !was_waiting.contains(id)) {
                    log::info!(target: "physics", "vessel {id} ({}) is held until the ground ahead of it arrives", v.name);
                }
                self.forget(*id);
                self.waiting.insert(*id);
                out.waiting.push(*id);
                if v.orbit.is_none() {
                    continue;
                }
            }
            if self.held.contains_key(id) {
                continue;
            }
            self.builds += 1;
            let Some(parts) = part_specs(v, ut, kerbal_kg) else { continue };
            if !(parts.iter().map(|p| p.mass_kg).sum::<f64>() > 0.0) {
                continue;
            }
            let poses: Vec<(V3, Q)> = parts.iter().map(|p| p.pose).collect();
            let mut state = RigidState {
                position: v3(k.position),
                velocity: v3(k.velocity),
                rotation: quat(k.rotation),
                angular_velocity: v3(k.angular_velocity),
            };
            let landed = matches!(k.situation, Situation::Prelaunch | Situation::Landed | Situation::Splashed);
            // A vessel the server has just placed (a launch, a development
            // placement) stands on the ground by its colliders; every other
            // vessel resumes exactly where it stood (architecture §5.10).
            let mut moved = v.on_rails();
            let mut legs = leg_specs(v);
            if !landed {
                // In flight nothing bears on a leg: it is where its motor
                // has it.
                for ((_, l), d) in legs.iter_mut().zip(leg_drives(v, ut)) {
                    if v.on_rails() {
                        (l.out, l.short_m, l.up_m) = (d.out, d.short_m + d.rate_m_s * STEP_S, d.short_m + d.rate_m_s * STEP_S);
                    }
                }
            }
            let stand = v.placed && landed;
            if stand {
                if let Some((up, n)) = self.ground_lift(b, &state, &standing_points(&parts, &legs), ut) {
                    state.position += up * n;
                    moved = true;
                }
            }
            let Some(v) = world.vessels.get_mut(id) else { continue };
            // A body the world's mirror says it had, carried on exactly
            // (a load: architecture §8); else a new one.
            let carried = v.carried.as_ref().filter(|c| !v.on_rails() && !moved && c.fits(v));
            let w = self.world(b.id.0);
            let (handle, wings) = match carried {
                Some(c) => {
                    let exact = RigidState { rotation: Q::from_xyzw(k.rotation[0], k.rotation[1], k.rotation[2], k.rotation[3]), ..state };
                    let carried = nova_physics::Carried {
                        com_velocity: v3(c.com_velocity),
                        last_gravity: c.last_gravity.map(v3),
                        age: c.age,
                        on_ground: c.on_ground,
                        gauges: c.gauges.clone(),
                    };
                    let wings = c.wings.iter().map(|(&i, &stall)| (i, WingState { stall })).collect();
                    let handle = w.add_vessel_carried(parts, exact, &carried);
                    if !legs.is_empty() {
                        w.fit_legs(handle, legs, Some(&carried));
                    }
                    (handle, wings)
                }
                None => {
                    let handle = w.add_vessel(parts, state, landed);
                    if !legs.is_empty() {
                        w.fit_legs(handle, legs, None);
                    }
                    if at_com {
                        w.place_centre_of_mass(handle, state.position, state.velocity);
                    }
                    (handle, BTreeMap::new())
                }
            };
            let s = w.state(handle);
            if v.on_rails() {
                v.off_rails();
                out.entered.push(*id);
            }
            if moved {
                v.kinematics = Kinematics {
                    body: b.id.0,
                    position: arr(s.position),
                    velocity: arr(s.velocity),
                    rotation: [s.rotation.x, s.rotation.y, s.rotation.z, s.rotation.w],
                    angular_velocity: arr(s.angular_velocity),
                    situation: k.situation,
                };
            }
            if wait {
                // Off its orbit, held where it is.
                v.kinematics = kinematics_of(b.id.0, &s, k.situation);
                w.remove_vessel(handle);
                continue;
            }
            v.placed = false;
            if stand && k.situation == Situation::Prelaunch {
                v.stood = Some(stood(b, &s, ut));
            }
            log::info!(target: "physics", "vessel {id} ({}) is in the physics of body {}", v.name, b.id.0);
            self.held.insert(*id, Held { body: b.id.0, handle, revision: v.revision, parts: v.part_ids(), poses, wings, unsupported: 0, off_ground: 0 });
        }
        self.evict(world, bodies, keep, regions);
        if std::mem::take(&mut self.restore_apart) {
            self.restore_kept_apart(world);
        }
        self.settle_on_scenery(world, bodies);
        self.mirror_kept_apart(world);
        out
    }

    /// The pairs a replaced world keeps apart (a load: design §5.5), on the
    /// bodies its vessels were built again with from their parts.
    fn restore_kept_apart(&mut self, world: &World) {
        for k in &world.kept_apart {
            let (Some(a), Some(b)) = (self.held.get(&k.vessels.0), self.held.get(&k.vessels.1)) else { continue };
            if a.body != b.body {
                continue;
            }
            let (ha, hb) = (a.handle, b.handle);
            if let Some(w) = self.worlds.get_mut(&a.body) {
                w.restore_kept_pair(nova_physics::KeptPair { vessels: (ha, hb), colliders: k.colliders, depth: k.depth_m, steps_left: k.steps_left });
            }
        }
    }

    /// The pairs kept apart, into the world's mirror (what a save keeps).
    fn mirror_kept_apart(&self, world: &mut World) {
        let id: BTreeMap<(u32, VesselHandle), VesselId> = self.held.iter().map(|(id, h)| ((h.body, h.handle), *id)).collect();
        world.kept_apart = self
            .worlds
            .iter()
            .flat_map(|(&body, w)| w.kept_pairs().into_iter().map(move |p| (body, p)))
            .filter_map(|(body, p)| {
                Some(world::KeptApart {
                    vessels: (*id.get(&(body, p.vessels.0))?, *id.get(&(body, p.vessels.1))?),
                    colliders: p.colliders,
                    depth_m: p.depth,
                    steps_left: p.steps_left,
                })
            })
            .collect();
    }

    /// Let go now of every quad no vessel needs, by the rule each physics
    /// step applies (a save keeps nothing else, and a load lets go of what
    /// came with it that nothing needs).
    pub fn prune_terrain(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris) {
        let ut = world.ut;
        let kerbal_kg = world.kerbal_mass_kg;
        // Every vessel off rails is in the physics, or will be at the next
        // step.
        let keep: BTreeSet<VesselId> = world.vessels.iter().filter(|(_, v)| !v.on_rails()).map(|(id, _)| *id).collect();
        let mut regions = Vec::new();
        for id in &keep {
            let Some(v) = world.vessels.get(id) else { continue };
            let Some(b) = crate::trajectory::body(bodies, v.kinematics.body) else { continue };
            let shape = self.shape(v, ut, kerbal_kg);
            let mass = v.mass(ut, kerbal_kg);
            if let Some(d) = Physics::need(b, &v.kinematics, &shape, mass, ut, crate::ground::HORIZON_S * crate::ground::ASK_AHEAD) {
                regions.push(crate::ground::Disc { radius_m: d.radius_m + crate::ground::KEEP_MARGIN_M, ..d });
            }
        }
        self.evict(world, bodies, &keep, regions);
    }

    /// Let go of every quad no vessel needs: one is kept while it is
    /// under `regions` (the sweeps of the vessels of the physics, widened),
    /// or under where a vessel on the ground (landed, splashed or on its
    /// pad, on rails or not) stands, widened the same.
    fn evict(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris, keep: &BTreeSet<VesselId>, mut regions: Vec<crate::ground::Disc>) {
        if world.terrain.is_empty() {
            return;
        }
        let ut = world.ut;
        for (id, v) in &world.vessels {
            if keep.contains(id) {
                continue;
            }
            let k = v.rails_kinematics(bodies, ut).unwrap_or(v.kinematics);
            if !matches!(k.situation, Situation::Prelaunch | Situation::Landed | Situation::Splashed) {
                continue;
            }
            let Some(b) = crate::trajectory::body(bodies, k.body) else { continue };
            let (turn, _) = planet(b, ut);
            let centre = (turn.inverse() * v3(k.position)).normalize_or_zero();
            let bound = self.shapes.get(id).and_then(|s| s.bound_m).unwrap_or(0.0);
            if centre != V3::ZERO {
                regions.push(crate::ground::Disc { body: k.body, centre, radius_m: bound + crate::ground::KEEP_MARGIN_M });
            }
        }
        let mut needed: BTreeSet<(u32, crate::ground::QuadKey)> = BTreeSet::new();
        // (Of a body whose ground is made the world keeps none.)
        for d in regions.iter().filter(|d| !self.made.contains_key(&d.body)) {
            let Some(b) = crate::trajectory::body(bodies, d.body) else { continue };
            let Some(lattice) = b.surface.lattice.as_ref() else { continue };
            needed.extend(crate::ground::quads_under(lattice, d, b.radius).into_iter().map(|q| (d.body, q)));
        }
        let before = world.terrain.len();
        world.terrain.retain(|k, _| needed.contains(k));
        if world.terrain.len() != before {
            self.sync_terrain(world, bodies);
        }
    }

    /// How far a held vessel's lowest collider point is above the ground
    /// under it now, m (negative: in it), each hull point against the
    /// first ground a ray meets going down from the vessel's top over it;
    /// and how many points had ground under them. For inspection.
    pub fn ground_clearance(&self, world: &World, bodies: &nova_sim::Ephemeris, vessel: VesselId) -> Option<(f64, usize)> {
        let h = self.held.get(&vessel)?;
        let w = self.worlds.get(&h.body)?;
        let b = crate::trajectory::body(bodies, h.body)?;
        let v = world.vessels.get(&vessel)?;
        let parts = part_specs(v, world.ut, world.kerbal_mass_kg)?;
        let state = w.state(h.handle);
        let (turn, _) = planet(b, world.ut);
        let back = turn.inverse();
        let up = (back * state.position).normalize_or_zero();
        let points: Vec<V3> = standing_points(&parts, &leg_specs(v)).into_iter().map(|x| back * (state.position + state.rotation * x)).collect();
        let top = points.iter().map(|x| x.dot(up)).max_by(f64::total_cmp)?;
        let mut best: Option<f64> = None;
        let mut n = 0;
        for x in &points {
            let from = *x + up * (top - x.dot(up) + 1.0);
            let Some(d) = w.cast_ground(from, -up, top - x.dot(up) + 1.0 + LIFT_REACH_M) else { continue };
            n += 1;
            let c = x.dot(up) - (from - up * d).dot(up);
            best = Some(best.map_or(c, |b: f64| b.min(c)));
        }
        best.map(|c| (c, n))
    }

    /// How far to move a craft standing at `state`, along the up at its
    /// root, so that no collider point is in the ground under it and the
    /// one deepest in it (or nearest above it) is [`PAD_CLEARANCE_M`] above
    /// it: each hull point's ground is the first ground a ray meets going
    /// down from the craft's own top over that point, so that a roof over
    /// it is never taken for its ground; or from [`OVER_GROUND_M`] above the
    /// made ground there, where that has risen over the craft. `None` with no
    /// ground under any point, or no collider.
    fn ground_lift(&self, b: &nova_sim::Body, state: &RigidState, points: &[V3], ut: f64) -> Option<(V3, f64)> {
        let (turn, _) = planet(b, ut);
        let w = self.worlds.get(&b.id.0)?;
        let back = turn.inverse();
        let up = (back * state.position).normalize_or_zero();
        if up == V3::ZERO {
            return None;
        }
        let points: Vec<V3> = points.iter().map(|x| back * (state.position + state.rotation * *x)).filter(|x| x.is_finite()).collect();
        let mut top = points.iter().map(|x| x.dot(up)).max_by(f64::total_cmp)?;
        if let Some(terrain) = self.terrain(b.id.0).filter(|t| !crate::made_ground::in_cave(t, back * state.position)) {
            let ground = |x: &V3| x.try_normalize().map(|d| (d * (b.radius + crate::made_ground::surface_height(terrain, d) + OVER_GROUND_M)).dot(up));
            top = points.iter().filter_map(ground).fold(top, f64::max);
        }
        let mut need: Option<f64> = None;
        for x in &points {
            let height = x.dot(up);
            // From just above the craft's top, straight down past the point
            // and as far again below it as LIFT_REACH_M.
            let from = *x + up * (top - height + PAD_CLEARANCE_M);
            let reach = top - height + PAD_CLEARANCE_M + LIFT_REACH_M;
            let Some(d) = w.cast_ground(from, -up, reach) else { continue };
            let ground = (from - up * d).dot(up);
            let lift = ground + PAD_CLEARANCE_M - height;
            need = Some(need.map_or(lift, |n: f64| n.max(lift)));
        }
        need.map(|n| (turn * up, n))
    }

    /// Scenery has just come (architecture §5.10, D33) at a site `vessels`
    /// are near: they are settled on it now if every one of them is held
    /// as the world has it, else as they are next held.
    pub fn scenery_came(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris, vessels: &[VesselId]) {
        self.lift_on_entry.extend(vessels);
        let current = |id: &VesselId| self.held.get(id).zip(world.vessels.get(id)).is_some_and(|(h, v)| h.revision == v.revision);
        if vessels.iter().all(current) {
            self.settle_on_scenery(world, bodies);
        }
    }

    /// Settle the vessels held of [`Physics::scenery_came`] on the scenery,
    /// by the one rule of architecture §5.10:
    ///
    /// - A vessel that still stands as it was launched
    ///   ([`stands_as_launched`]) and touches no other is stood on
    ///   the new ground by its colliders as a launch is, up or down.
    /// - Every other vessel is moved only if it is in the scenery deeper
    ///   than [`SCENERY_PENETRATION_M`]: straight up, out of it.
    /// - Vessels that stand on or in each other, or would come to by such
    ///   a move, move as one, by the most any of them needs to be out of
    ///   the scenery, so their places relative to each other are kept.
    ///
    /// Velocity and attitude are kept throughout, and nothing is moved
    /// that has no need to be.
    fn settle_on_scenery(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris) {
        struct One {
            id: VesselId,
            handle: VesselHandle,
            up: V3,
            need: f64,
            as_launched: bool,
        }
        let ids: Vec<VesselId> = self.lift_on_entry.iter().copied().filter(|id| self.held.contains_key(id)).collect();
        if ids.is_empty() {
            return;
        }
        let (ut, kerbal_kg) = (world.ut, world.kerbal_mass_kg);
        let mut by_body: BTreeMap<u32, Vec<One>> = BTreeMap::new();
        for id in ids {
            self.lift_on_entry.remove(&id);
            let (Some(h), Some(v)) = (self.held.get(&id), world.vessels.get(&id)) else { continue };
            let Some(b) = crate::trajectory::body(bodies, h.body) else { continue };
            let Some(parts) = part_specs(v, ut, kerbal_kg) else { continue };
            let Some(w) = self.worlds.get(&h.body) else { continue };
            let state = w.state(h.handle);
            let (up, n) = self.ground_lift(b, &state, &standing_points(&parts, &leg_specs(v)), ut).unwrap_or((state.position.normalize_or_zero(), PAD_CLEARANCE_M));
            // How far it is from resting on what is there: nothing, for one
            // that does.
            let need = if (n - PAD_CLEARANCE_M).abs() > SCENERY_PENETRATION_M { n } else { 0.0 };
            let as_launched = v.kinematics.situation == Situation::Prelaunch && v.stood.is_some_and(|s| stands_as_launched(b, &s, &state, ut, if legs_move(v) { LIFT_M_S } else { 0.0 }));
            by_body.entry(h.body).or_default().push(One { id, handle: h.handle, up, need, as_launched });
        }
        for (body, ones) in by_body {
            let Some(b) = crate::trajectory::body(bodies, body) else { continue };
            let Some(w) = self.worlds.get_mut(&body) else { continue };
            if ones.iter().all(|o| o.need == 0.0) {
                continue;
            }
            let mut group: Vec<usize> = (0..ones.len()).collect();
            let shift_of = |group: &[usize], g: usize| -> f64 {
                let mut of = (0..ones.len()).filter(|&i| group[i] == g);
                match (of.next(), of.next()) {
                    (Some(i), None) if ones[i].as_launched => ones[i].need,
                    _ => (0..ones.len()).filter(|&i| group[i] == g).map(|i| ones[i].need).fold(0.0, f64::max),
                }
            };
            // Joining a group can change how it moves, and so what it meets:
            // until none does. Each round joins two, so it ends.
            let meeting = |group: &[usize]| {
                (0..ones.len()).flat_map(|i| (i + 1..ones.len()).map(move |j| (i, j))).find(|&(i, j)| {
                    group[i] != group[j] && w.meet(ones[i].handle, ones[j].handle, ones[i].up * (shift_of(group, group[i]) - shift_of(group, group[j])), STANDING_ON_M)
                })
            };
            while let Some((i, j)) = meeting(&group) {
                let (to, from) = (group[i].min(group[j]), group[i].max(group[j]));
                group.iter_mut().filter(|g| **g == from).for_each(|g| *g = to);
            }
            for (i, one) in ones.iter().enumerate() {
                let n = shift_of(&group, group[i]);
                if n == 0.0 {
                    continue;
                }
                let Some(v) = world.vessels.get_mut(&one.id) else { continue };
                // One way for all of a group: its first vessel's up.
                w.shift(one.handle, ones[group[i]].up * n);
                let state = w.state(one.handle);
                v.kinematics = kinematics_of(body, &state, v.kinematics.situation);
                v.carried = None;
                if v.stood.is_some() && one.as_launched {
                    v.stood = Some(stood(b, &state, ut));
                }
                log::info!(target: "physics", "vessel {} ({}) is moved {n:.3} m up, onto scenery that came after it", one.id, v.name);
            }
        }
    }

    /// One step of [`STEP_S`] from `ut`: the planets turned to `ut`, every
    /// vessel held moved by its forces (worked out from the world as it is
    /// now: the allocation applied, the solver's thrust, each part's
    /// mass), and its kinematics and situation written back. Each vessel
    /// of `detail` held is described in [`Stepped::details`].
    pub fn step(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris, models: &AeroModels, ut: f64, detail: &BTreeSet<VesselId>) -> Stepped {
        let mut stepped = Stepped::default();
        self.cut.clear();
        self.touching.clear();
        // What waits for its ground turns with its body, its motion over
        // the ground kept (architecture §5.10).
        for id in &self.waiting {
            let Some(v) = world.vessels.get_mut(id).filter(|v| !v.on_rails()) else { continue };
            let Some(b) = crate::trajectory::body(bodies, v.kinematics.body) else { continue };
            let turn = Q::from_rotation_z(world::spin(b) * STEP_S);
            let k = &mut v.kinematics;
            k.position = arr(turn * v3(k.position));
            k.velocity = arr(turn * v3(k.velocity));
            k.angular_velocity = arr(turn * v3(k.angular_velocity));
            let q = (turn * quat(k.rotation)).normalize();
            k.rotation = [q.x, q.y, q.z, q.w];
            v.carried = None;
        }
        let kerbal_kg = world.kerbal_mass_kg;
        let roster = world.roster.clone();
        for (&body, w) in self.worlds.iter_mut() {
            let Some(b) = crate::trajectory::body(bodies, body) else { continue };
            let (turn, spin) = planet(b, ut);
            w.set_planet_rotation(turn, spin);
            let mut inputs = Vec::new();
            // The vessels described: the forces by source, about the
            // centre of mass at the step's start, and the air's flow.
            let mut described: BTreeMap<VesselHandle, (Wrench, Wrench, Option<AirSeen>, Vec<(usize, Wrench)>)> = BTreeMap::new();
            for (id, h) in self.held.iter_mut().filter(|(_, h)| h.body == body) {
                let Some(v) = world.vessels.get(id) else { continue };
                let masses = masses(v, ut, kerbal_kg);
                if masses.len() == h.parts.len() {
                    w.set_part_masses(h.handle, &masses);
                }
                let drives = leg_drives(v, ut + STEP_S);
                if !drives.is_empty() {
                    w.drive_legs(h.handle, &drives);
                }
                let state = w.state(h.handle);
                let com = w.centre_of_mass(h.handle);
                let index: BTreeMap<PartId, usize> = v.parts.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
                let to_world = |p: [f64; 3]| state.position + state.rotation * v3(p);
                let mut loads = Vec::new();
                let axes = crate::attitude::actuators::control_axes(v, &roster);
                for l in crate::attitude::actuators::applied_loads(v, &axes) {
                    let Some(&part) = index.get(&l.part) else { continue };
                    if !(finite3(l.at) && finite3(l.force) && finite3(l.torque)) {
                        continue;
                    }
                    loads.push(PartLoad { part, force: state.rotation * v3(l.force), at: to_world(l.at), torque: state.rotation * v3(l.torque) });
                }
                let actuators = loads.len();
                let mut seen = detail.contains(id).then(|| AirSeen { air: crate::aero::air(None, 0.0), flows: Vec::new() });
                let mut modelled = false;
                if let Some((model, _)) = models.get(*id).filter(|(m, _)| crate::aero::model_is_of(m, v)) {
                    modelled = true;
                    loads.extend(air_loads(model, b, v, &state, com, spin, ut, &mut h.wings, seen.as_mut()));
                }
                if detail.contains(id) {
                    let (mut thrust, mut aero) = (Wrench::default(), Wrench::default());
                    let mut parts: Vec<(usize, Wrench)> = Vec::new();
                    for (k, l) in loads.iter().enumerate() {
                        if k < actuators {
                            thrust.add(com, l.at, l.force, l.torque);
                        } else {
                            aero.add(com, l.at, l.force, l.torque);
                            match parts.last_mut() {
                                Some((i, w)) if *i == l.part => w.add(com, l.at, l.force, l.torque),
                                _ => {
                                    let mut w = Wrench::default();
                                    w.add(com, l.at, l.force, l.torque);
                                    parts.push((l.part, w));
                                }
                            }
                        }
                    }
                    let seen = seen.filter(|s| modelled && !s.flows.is_empty());
                    described.insert(h.handle, (thrust, aero, seen, parts));
                }
                inputs.push(VesselInput { handle: h.handle, loads, gravity: gravity(b.mu, com) });
            }
            // On made ground: each centre of mass, body-fixed, before it.
            let made = self.made.contains_key(&body);
            let before: Vec<(VesselId, V3)> = match made {
                true => self.held.iter().filter(|(_, h)| h.body == body).map(|(id, h)| (*id, turn.inverse() * w.centre_of_mass(h.handle))).collect(),
                false => Vec::new(),
            };
            let report = w.step(&inputs);
            let of: BTreeMap<VesselHandle, (VesselId, &Held)> = self.held.iter().filter(|(_, h)| h.body == body).map(|(id, h)| (h.handle, (*id, h))).collect();
            for r in &report.vessels {
                let Some(&(id, h)) = of.get(&r.handle) else { continue };
                let ids = |indices: &[usize]| indices.iter().filter_map(|i| h.parts.get(*i).copied()).collect::<Vec<PartId>>();
                if r.cut {
                    self.cut.insert(id);
                }
                if !r.touching.is_empty() {
                    self.touching.insert(id);
                }
                for g in &r.joints {
                    if let Some(&part) = h.parts.get(g.part) {
                        stepped.gauges.insert(part, (g.force, g.torque));
                    }
                }
                if !r.broken.is_empty() {
                    stepped.broken.push((id, ids(&r.broken)));
                }
                if !r.crashed.is_empty() {
                    stepped.crashed.push((id, ids(&r.crashed)));
                    for (i, speed) in r.crashed.iter().zip(&r.impact_speeds) {
                        if let Some(&part) = h.parts.get(*i) {
                            stepped.impact_speeds.insert(part, *speed);
                        }
                    }
                }
                if let Some((thrust, aero, seen, parts)) = described.remove(&r.handle) {
                    let state = w.state(h.handle);
                    let air = seen.map(|seen| {
                        let a = seen.air;
                        seen.flows
                            .iter()
                            .filter_map(|&(i, velocity)| {
                                let wrench = parts.iter().find(|(p, _)| *p == i).map_or(Wrench::default(), |(_, w)| *w);
                                let speed = v3(velocity).length();
                                Some(PartAir {
                                    part: *h.parts.get(i)?,
                                    mach: speed / a.speed_of_sound_m_s,
                                    alpha_deg: velocity[2].atan2(velocity[1]).to_degrees(),
                                    sideslip_deg: velocity[0].atan2(velocity[1]).to_degrees(),
                                    q_pa: 0.5 * a.density_kg_m3 * speed * speed,
                                    wrench,
                                })
                            })
                            .collect()
                    });
                    stepped.details.push((
                        id,
                        StepDetail {
                            step: w.steps(),
                            cut: r.cut,
                            state,
                            mass_kg: w.mass(h.handle),
                            com: arr(w.centre_of_mass(h.handle)),
                            com_velocity: arr(w.centre_of_mass_velocity(h.handle)),
                            gravity: Wrench { force: arr(r.gravity_force), moment: [0.0; 3] },
                            thrust,
                            aero,
                            contact: Wrench { force: arr(r.contact_force), moment: arr(r.contact_torque) },
                            contacts: w.contacts(h.handle).into_iter().filter_map(|c| Some((*h.parts.get(c.part)?, c))).collect(),
                            joints: joints_of(w, h),
                            air,
                        },
                    ));
                }
            }
            // Ground has no thickness: what is thin or fast enough to be on
            // either side of it from one step to the next touches nothing.
            // Its centre of mass went through: it struck the ground, whole.
            // So it did if it is simply under the ground, however it came
            // there (ground raised over it).
            let after = planet(b, ut + STEP_S).0.inverse();
            let terrain = self.made.get(&body).map(|m| m.terrain().clone());
            // Two that touch only each other can go through together.
            let on_ground: BTreeSet<VesselHandle> = report.vessels.iter().filter(|r| r.on_ground).map(|r| r.handle).collect();
            for (id, from) in before {
                let Some(h) = self.held.get(&id) else { continue };
                let Some(terrain) = &terrain else { continue };
                let com = after * w.centre_of_mass(h.handle);
                let moved = com - from;
                let far = moved.length();
                let grounded = on_ground.contains(&h.handle);
                let through = far > 0.0
                    && w.cast_ground(from, moved / far, far).is_some()
                    && (far > THROUGH_M || (!grounded && crate::made_ground::depth_crossed(terrain, com) > 0.0));
                let lost = || {
                    let reach = self.shapes.get(&id).and_then(|s| s.bound_m).unwrap_or(0.0);
                    !grounded && h.off_ground >= LEAVE_GROUND_STEPS && crate::made_ground::depth_under(terrain, com) > reach + UNDER_M
                };
                if !(through || lost()) {
                    continue;
                }
                log::info!(target: "physics", "vessel {id} {} the ground, at {:.0} m/s: it struck it", if through { "went through" } else { "is under" }, far / STEP_S);
                stepped.crashed.retain(|(v, _)| *v != id);
                stepped.broken.retain(|(v, _)| *v != id);
                stepped.impact_speeds.extend(h.parts.iter().map(|p| (*p, far / STEP_S)));
                stepped.crashed.push((id, h.parts.clone()));
            }
            let against: BTreeMap<VesselHandle, &[VesselHandle]> = report.vessels.iter().map(|r| (r.handle, r.against.as_slice())).collect();
            let standing = standing(&on_ground, &against);
            // On a body with a sea, a vessel touching ground at sea level
            // under its centre of mass is on the sea.
            let (turn_after, _) = planet(b, ut + STEP_S);
            let on_sea = |handle: VesselHandle| -> bool {
                if !b.surface.ocean {
                    return false;
                }
                let fixed = turn_after.inverse() * w.centre_of_mass(handle);
                let up = fixed.normalize_or_zero();
                let from = fixed + up * LIFT_REACH_M;
                w.cast_ground(from, -up, 2.0 * LIFT_REACH_M).is_some_and(|d| ((from - up * d).length() - b.radius).abs() < crate::ground::SEA_TOUCH_M)
            };
            for (id, h) in self.held.iter_mut().filter(|(_, h)| h.body == body) {
                let Some(v) = world.vessels.get_mut(id) else { continue };
                let s = w.state(h.handle);
                let stands = standing.contains(&h.handle);
                h.unsupported = if stands { 0 } else { h.unsupported.saturating_add(1) };
                h.off_ground = if on_ground.contains(&h.handle) { 0 } else { h.off_ground.saturating_add(1) };
                let on_ground = still_on_ground(v.landed(), stands, h.unsupported);
                let k = Kinematics {
                    body,
                    position: arr(s.position),
                    velocity: arr(s.velocity),
                    rotation: [s.rotation.x, s.rotation.y, s.rotation.z, s.rotation.w],
                    angular_velocity: arr(s.angular_velocity),
                    situation: situation(bodies, b, v.kinematics.situation, on_ground, || on_sea(h.handle), &s, ut + STEP_S),
                };
                if !(finite3(k.position) && finite3(k.velocity)) {
                    continue;
                }
                if k.situation != v.kinematics.situation {
                    stepped.situation.insert(*id);
                }
                v.kinematics = k;
                // Its legs lift it and let it down where it stands: it
                // stands there as it was launched still.
                if let Some(was) = v.stood.filter(|_| self.touching.contains(id) && legs_move(v)) {
                    if stands_as_launched(b, &was, &s, ut + STEP_S, LIFT_M_S) {
                        v.stood = Some(world::Stood { position: stood(b, &s, ut + STEP_S).position, ..was });
                    }
                }
                let drives = leg_drives(v, ut + STEP_S);
                for (l, d) in w.legs(h.handle).iter().zip(&drives) {
                    let Some(p) = v.parts.get_mut(l.part) else { continue };
                    let Some(def) = p.def.clone() else { continue };
                    let Some((lift, slide)) = def.leg.as_ref().and_then(|d| {
                        let at = p.leg.as_ref()?.deploy.position.at(ut + STEP_S, 1.0);
                        Some((d.lift_n, d.geometry.as_ref()?.slide_at(at) / d.deploy_s))
                    }) else {
                        continue;
                    };
                    let Some(leg) = p.leg.as_mut() else { continue };
                    (leg.short_m, leg.up_m) = (d.short_m + d.rate_m_s * STEP_S, l.up_m);
                    (leg.out, leg.load_n, leg.down) = (l.out, l.load_n, l.down);
                    // On the ground its motor goes slowly, and the load slows
                    // it, extending, to a stop at its lift (LEG-4); with no
                    // room to swing out it waits (LEG-3).
                    let gentle = if l.down && slide > LIFT_M_S { LIFT_M_S / slide } else { 1.0 };
                    leg.pace = match (leg.extend, l.out, d.out) {
                        (true, true, _) => gentle * (1.0 - l.load_n / lift).clamp(0.0, 1.0),
                        (true, false, true) => 0.0,
                        _ => gentle,
                    };
                }
                let c = w.carried(h.handle);
                v.carried = Some(world::Carried {
                    with: (k, v.revision),
                    com_velocity: arr(c.com_velocity),
                    last_gravity: c.last_gravity.map(arr),
                    age: c.age,
                    on_ground: c.on_ground,
                    gauges: c.gauges,
                    wings: h.wings.iter().map(|(&i, s)| (i, s.stall)).collect(),
                });
            }
        }
        self.mirror_kept_apart(world);
        stepped
    }
}

/// What the engines of `v` that are lit can push with, N. One lit later
/// is a new sweep, with time to make its ground: a craft starts slowly.
fn lit_thrust(v: &world::Vessel) -> f64 {
    v.parts
        .iter()
        .filter(|p| p.ignited && !p.shut_down)
        .filter_map(|p| p.def()?.engine.as_ref().map(|e| e.max_thrust))
        .filter(|t| t.is_finite() && *t > 0.0)
        .sum()
}

/// `h`'s joints in `w`: each one's load in the last step with its
/// strength, by part id.
fn joints_of(w: &nova_physics::World, h: &Held) -> Vec<(PartId, nova_physics::JointLoad, nova_physics::JointStrength)> {
    let strengths: BTreeMap<usize, nova_physics::JointStrength> = w.joint_strengths(h.handle).into_iter().map(|s| (s.part, s)).collect();
    w.joint_loads(h.handle).into_iter().filter_map(|l| Some((*h.parts.get(l.part)?, l, *strengths.get(&l.part)?))).collect()
}

type Terrain = BTreeMap<(u32, crate::ground::QuadKey), std::sync::Arc<crate::ground::TerrainQuad>>;

/// A load keeps the physics' ground and counters (a journal's carried
/// state: `core/carry.rs`); the vessels it held go with the timeline.
impl Physics {
    /// What a load leaves of this physics: the ground with its ids, the
    /// requests outstanding, the counters, and the shapes worked out
    /// (which a load's pruning of the ground reads). A quad that is the
    /// one `terrain` (the world's) keeps under its key is named, not
    /// copied; a launch site's scenery from KSP is the core's record of it.
    pub fn carry(&self, terrain: &Terrain) -> nova_proto::journal::PhysicsCarried {
        use nova_proto::journal as pj;
        let (next_request, next_ground) = self.ground.counters();
        pj::PhysicsCarried {
            quads: self
                .ground
                .quads
                .iter()
                .map(|((body, k), (id, q))| pj::HeldQuad {
                    body: *body,
                    face: k.face,
                    level: k.level,
                    x: k.x,
                    y: k.y,
                    id: *id,
                    own: (!terrain.get(&(*body, *k)).is_some_and(|w| std::sync::Arc::ptr_eq(w, q))).then(|| crate::save::ground_quad_to_proto(*body, *k, q)),
                })
                .collect(),
            scenery: self
                .ground
                .scenery
                .iter()
                .map(|((body, site), (id, pad))| pj::HeldScenery {
                    body: *body,
                    site: site.clone(),
                    id: *id,
                    stands_for: pad.as_ref().map(|p| pj::Disc { body: p.stands_for.body, x: p.stands_for.centre.x, y: p.stands_for.centre.y, z: p.stands_for.centre.z, radius_m: p.stands_for.radius_m }),
                    vertices: pad.iter().flat_map(|p| p.vertices.iter().flat_map(|v| [v.x, v.y, v.z])).collect(),
                    triangles: pad.iter().flat_map(|p| p.triangles.iter().flatten().copied()).collect(),
                })
                .collect(),
            asked: self
                .ground
                .asked
                .values()
                .map(|w| pj::TerrainAsked {
                    request_id: w.request_id,
                    body: w.body,
                    quads: w.quads.iter().map(|k| pj::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y }).collect(),
                    asked_at: w.asked_at,
                })
                .collect(),
            next_request,
            next_ground,
            generation: self.ground.generation,
            syncs: self.syncs,
            builds: self.builds,
            shapes: self.shapes.iter().map(|(v, s)| pj::VesselShape { vessel: *v, revision: s.revision, bound_m: s.bound_m, thrust_n: s.thrust_n }).collect(),
            lift_on_entry: self.lift_on_entry.iter().copied().collect(),
        }
    }

    /// The physics [`Physics::carry`] gave, holding no vessel: its ground
    /// built again, collider by collider in id order, on `bodies`. `terrain`
    /// is the world's and `scenery` the core's records, as they were given
    /// with it. `Err` names what does not fit.
    pub fn restore(
        c: &nova_proto::journal::PhysicsCarried,
        terrain: &Terrain,
        scenery: &BTreeMap<String, crate::scenery_cache::SceneryRecord>,
        bodies: &nova_sim::Ephemeris,
    ) -> Result<Physics, String> {
        use crate::ground::QuadKey;
        let mut p = Physics::default();
        for q in &c.quads {
            let key = (q.body, QuadKey { face: q.face, level: q.level, x: q.x, y: q.y });
            let quad = match &q.own {
                Some(own) => std::sync::Arc::new(crate::save::ground_quad_from_proto(own)?.1),
                None => terrain.get(&key).cloned().ok_or_else(|| format!("the held quad {key:?} is not the world's"))?,
            };
            p.ground.quads.insert(key, (q.id, quad));
        }
        for h in &c.scenery {
            let pad = match &h.stands_for {
                Some(d) => {
                    let vertices = h.vertices.chunks_exact(3).map(|v| V3::new(v[0], v[1], v[2])).collect();
                    let triangles = h.triangles.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
                    Some(crate::ground::Pad { stands_for: crate::ground::Disc { body: d.body, centre: V3::new(d.x, d.y, d.z), radius_m: d.radius_m }, vertices, triangles })
                }
                None => None,
            };
            p.ground.scenery.insert((h.body, h.site.clone()), (h.id, pad));
        }
        for a in &c.asked {
            let quads = a.quads.iter().map(|k| QuadKey { face: k.face, level: k.level, x: k.x, y: k.y }).collect();
            p.ground.asked.insert(a.request_id, crate::ground::Wanted { request_id: a.request_id, body: a.body, quads, asked_at: a.asked_at });
        }
        p.ground.set_counters(c.next_request, c.next_ground);
        p.ground.generation = c.generation;
        p.syncs = c.syncs;
        p.builds = c.builds;
        p.shapes = c.shapes.iter().map(|s| (s.vessel, Shape { revision: s.revision, bound_m: s.bound_m, thrust_n: s.thrust_n })).collect();
        p.lift_on_entry = c.lift_on_entry.iter().copied().collect();
        // Left out as the live load left it out (`Physics::clear`).
        for why in p.build_ground(bodies, scenery) {
            log::error!(target: "physics", "a piece of the ground carried could not be built: {why}; it is left out");
        }
        Ok(p)
    }

    /// Every body's physics made anew with the ground this physics knows
    /// and nothing else, collider by collider in the order their ids were
    /// given: what a load leaves, the same however the ground came
    /// (Rapier's state is its history). `scenery` is the core's record of
    /// each site's scenery from KSP.
    /// Every item is built that can be; what cannot is left out and said
    /// (the answer). The worlds are always replaced: nothing of the ones
    /// before is kept.
    fn build_ground(&mut self, bodies: &nova_sim::Ephemeris, scenery: &BTreeMap<String, crate::scenery_cache::SceneryRecord>) -> Vec<String> {
        let mut problems = Vec::new();
        enum Item<'a> {
            Quad(&'a crate::ground::TerrainQuad),
            Pad(&'a crate::ground::Pad),
            Scenery(&'a crate::scenery_cache::SceneryRecord),
        }
        let mut items: Vec<(u64, u32, Item)> = Vec::new();
        for ((body, _), (id, q)) in &self.ground.quads {
            items.push((*id, *body, Item::Quad(q)));
        }
        for ((body, site), (id, pad)) in &self.ground.scenery {
            match pad {
                Some(pad) => items.push((*id, *body, Item::Pad(pad))),
                None => match scenery.get(site).filter(|r| r.body == *body) {
                    Some(r) => items.push((*id, *body, Item::Scenery(r))),
                    None => problems.push(format!("the scenery of {site} held has no record")),
                },
            }
        }
        items.sort_by_key(|(id, _, _)| *id);
        let mut worlds: BTreeMap<u32, nova_physics::World> = BTreeMap::new();
        for (id, body, item) in items {
            let w = worlds.entry(body).or_insert_with(|| nova_physics::World::new(Params { dt: STEP_S, ..Params::default() }));
            match item {
                Item::Quad(q) => {
                    let Some(b) = crate::trajectory::body(bodies, body) else { continue };
                    let (vertices, triangles) = crate::ground::ground_mesh(q, b.surface.ocean.then_some(b.radius));
                    w.add_terrain(id, vertices, triangles);
                }
                Item::Pad(pad) => w.add_scenery(id, pad.vertices.clone(), pad.triangles.clone()),
                Item::Scenery(r) => match crate::ground::check_scenery(&r.vertices, &r.triangles) {
                    Ok((vertices, triangles)) => w.add_scenery(id, vertices, triangles),
                    Err(e) => problems.push(format!("the scenery of {}: {e:?}", r.site)),
                },
            }
        }
        self.worlds = worlds;
        problems
    }
}

/// The vessels that stand on the ground: those that touch it (`on_ground`),
/// and those that touch one that does, through any number of vessels.
/// `against`: which vessels each one touches, each told of the other.
/// Vessels that touch only each other stand on nothing.
fn standing<T: Copy + Ord>(on_ground: &BTreeSet<T>, against: &BTreeMap<T, &[T]>) -> BTreeSet<T> {
    let mut standing = on_ground.clone();
    let mut next: Vec<T> = on_ground.iter().copied().collect();
    while let Some(v) = next.pop() {
        for &o in against.get(&v).copied().unwrap_or_default() {
            if standing.insert(o) {
                next.push(o);
            }
        }
    }
    standing
}

/// Whether a vessel is on the ground after a step: it stands on it
/// ([`standing`]), or it was on the ground and has not stood on it for
/// fewer than [`LEAVE_GROUND_STEPS`] steps in a row (`unsupported`, this
/// one counted).
fn still_on_ground(was_on_ground: bool, stands: bool, unsupported: u32) -> bool {
    stands || (was_on_ground && unsupported < LEAVE_GROUND_STEPS)
}

/// Where `s` stands on the turning body.
fn stood(b: &nova_sim::Body, s: &RigidState, ut: f64) -> world::Stood {
    let back = planet(b, ut).0.inverse();
    let q = (back * s.rotation).normalize();
    world::Stood { position: arr(back * s.position), rotation: [q.x, q.y, q.z, q.w] }
}

/// Whether a leg of `v` that is out is on its way.
fn legs_move(v: &Vessel) -> bool {
    v.parts.iter().filter_map(|p| p.leg.as_ref()).any(|l| l.out && l.deploy.position.rate != 0.0)
}

/// Whether a vessel in state `s` is still where it was stood, and still but
/// for the `lift`, m/s, its legs may move it at.
fn stands_as_launched(b: &nova_sim::Body, was: &world::Stood, s: &RigidState, ut: f64, lift: f64) -> bool {
    let now = stood(b, s, ut);
    let over_ground = s.velocity - planet(b, ut).1.cross(s.position);
    (v3(now.position) - v3(was.position)).length() <= AS_LAUNCHED_M
        && quat(now.rotation).angle_between(quat(was.rotation)) <= AS_LAUNCHED_RAD
        && over_ground.length() <= AS_LAUNCHED_M_S + lift
}

/// A vessel's kinematics from its body's state.
fn kinematics_of(body: u32, s: &RigidState, situation: Situation) -> Kinematics {
    Kinematics {
        body,
        position: arr(s.position),
        velocity: arr(s.velocity),
        rotation: [s.rotation.x, s.rotation.y, s.rotation.z, s.rotation.w],
        angular_velocity: arr(s.angular_velocity),
        situation,
    }
}

/// A vessel's situation after a step: on the ground while it stands there
/// ([`still_on_ground`]; still before launch if it was; splashed on the sea), else
/// flying in the air, else what its orbit makes it.
fn situation(bodies: &nova_sim::Ephemeris, b: &nova_sim::Body, was: Situation, on_ground: bool, on_sea: impl Fn() -> bool, s: &RigidState, ut: f64) -> Situation {
    if on_ground {
        return if was == Situation::Prelaunch {
            Situation::Prelaunch
        } else if on_sea() {
            Situation::Splashed
        } else {
            Situation::Landed
        };
    }
    let altitude = s.position.length() - b.radius;
    if altitude < world::atmosphere_depth(b) {
        return Situation::Flying;
    }
    match crate::orbit::from_state(b.mu, arr(s.position), arr(s.velocity), ut) {
        Some(elements) => world::orbit_situation(bodies, &world::Orbit { body: b.id.0, elements }),
        None => Situation::Flying,
    }
}

/// The air's force on each part of `v` (AERO-3, D28): `model` evaluated
/// part by part as `nova_aero::eval::evaluate` does, in the server's air at
/// the centre of mass's altitude, the vessel's motion taken relative to
/// the air, which turns with the body (`spin`). Each engine's exhaust is
/// its thrust fraction (AERO-7) and each canopy's share its ramp now
/// (AERO-16). `wings` keeps each wing's stall from step to step.
#[allow(clippy::too_many_arguments)]
fn air_loads(
    model: &Model,
    b: &nova_sim::Body,
    v: &Vessel,
    state: &RigidState,
    com: V3,
    spin: V3,
    ut: f64,
    wings: &mut BTreeMap<u32, WingState>,
    mut seen: Option<&mut AirSeen>,
) -> Vec<PartLoad> {
    let air = crate::aero::air(b.atmosphere.as_ref(), com.length() - b.radius);
    if !(air.density_kg_m3 > 0.0) {
        return Vec::new();
    }
    if let Some(s) = seen.as_deref_mut() {
        s.air = air;
    }
    let flow = vessel_flow(state, com, spin);
    let mut out = Vec::new();
    let mut no_wing = WingState::default();
    for (i, (part, pose)) in model.parts.iter().zip(&model.poses).enumerate() {
        let Some(p) = v.parts.get(i) else { break };
        let inv = pose.inverse();
        let origin = add(flow.velocity, cross(flow.angular_velocity, sub(pose.position, flow.com)));
        let f = PartFlow {
            velocity: inv.rotate(origin),
            angular_velocity: inv.rotate(flow.angular_velocity),
            exhaust: if p.def().is_some_and(|d| d.engine.is_some()) { p.thrust_fraction } else { 0.0 },
            chute: p.chute_share(ut).unwrap_or(0.0),
            alone: false,
        };
        if let Some(s) = seen.as_deref_mut() {
            s.flows.push((i, f.velocity));
        }
        let state_of = if part.wing.is_some() { wings.entry(part.id).or_default() } else { &mut no_wing };
        for a in evaluate_part(part, &air, &f, model.reference_length_m, state_of, false) {
            // Model axes (the root's, KSP's) to the root's protocol axes,
            // then to the world.
            let at = swap(pose.apply(a.point));
            let force = swap(pose.rotate(a.force));
            out.push(PartLoad { part: i, force: state.rotation * v3(force), at: state.position + state.rotation * v3(at), torque: V3::ZERO });
        }
    }
    out
}

/// A vessel's motion through the air in its model's axes (the root's, in
/// KSP's axes): the centre of mass's velocity relative to the air, the
/// rate relative to the air's, and where the centre of mass is.
pub struct AirFlow {
    pub velocity: [f64; 3],
    pub angular_velocity: [f64; 3],
    pub com: [f64; 3],
}

/// [`AirFlow`] of a vessel at `state`, its centre of mass at `com`
/// (world), in air that turns at `spin` with its body.
pub fn vessel_flow(state: &RigidState, com: V3, spin: V3) -> AirFlow {
    let back = state.rotation.inverse();
    let v_com = state.velocity + state.angular_velocity.cross(com - state.position);
    let v_air = v_com - spin.cross(com);
    AirFlow {
        velocity: swap(arr(back * v_air)),
        angular_velocity: axial_swap(arr(back * (state.angular_velocity - spin))),
        com: swap(arr(back * (com - state.position))),
    }
}

/// A vessel the ground may have risen into: where its root is, body-fixed,
/// its reach from there, and its state.
struct Near {
    id: VesselId,
    at: V3,
    bound_m: f64,
    state: RigidState,
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Catalog;
    use crate::meshes::{MeshKind, Resolved, ShapeKey};
    use nova_aero::geometry::box_mesh;

    /// Design §5.2: a part's hulls are its collider meshes', one each, not
    /// FAR's choice for the air: a part whose renderers are far larger
    /// than its colliders collides as its colliders.
    #[test]
    fn hulls_are_the_colliders_not_the_renderers() {
        let mut catalog = Catalog::builtin().clone();
        let mesh = |kind, size: f64, at: f64| Resolved { kind, layer: 0, trigger: false, strut: false, shape: box_mesh([at, 0.0, 0.0], [size; 3]) };
        let trigger = Resolved { trigger: true, ..mesh(MeshKind::BoxCollider, 3.0, 0.0) };
        let meshes = [mesh(MeshKind::Renderer, 2.0, 0.0), mesh(MeshKind::BoxCollider, 0.5, 0.0), mesh(MeshKind::MeshCollider, 0.5, 1.0), trigger];
        assert!(catalog.set_part_meshes("probeCore", ShapeKey::Fixed, &meshes).unwrap());
        let mut world = World::new("t");
        let k = Kinematics { body: 1, position: [700_000.0, 0.0, 0.0], velocity: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3], situation: Situation::Orbiting };
        let v = world.launch_from(&catalog, "probe", k).unwrap();
        let hulls = hulls(&world.vessels[&v].parts[0], crate::meshes::ShapeKey::Fixed);
        assert_eq!(hulls.len(), 2, "one hull per collider, the trigger left out");
        for (hull, centre) in hulls.iter().zip([0.0, 1.0]) {
            for p in hull {
                // KSP's x is the protocol's x.
                assert!((p.x - centre).abs() <= 0.25 + 1e-9 && p.y.abs() <= 0.25 + 1e-9 && p.z.abs() <= 0.25 + 1e-9, "{p:?}");
            }
        }
    }

    /// A load's rebuild of the ground that meets an item it cannot build
    /// (here, scenery held with no record of it) leaves nothing of the old
    /// timeline in the physics: every world is new, with the rest of the
    /// ground in it.
    #[test]
    fn a_ground_item_that_cannot_be_built_leaves_no_old_world() {
        let mut p = Physics::default();
        p.world(1).step(&[]);
        p.world(2).step(&[]);
        assert!(p.worlds.values().all(|w| w.steps() == 1), "the old timeline's worlds have stepped");
        let id = p.ground.next_ground_id();
        p.ground.scenery.insert((1, "Nowhere".into()), (id, None));
        let pad = crate::ground::Pad {
            stands_for: crate::ground::Disc { body: 2, centre: V3::new(600_000.0, 0.0, 0.0), radius_m: 50.0 },
            vertices: vec![V3::new(600_000.0, -50.0, -50.0), V3::new(600_000.0, 50.0, -50.0), V3::new(600_000.0, 0.0, 50.0)],
            triangles: vec![[0, 1, 2]],
        };
        let id = p.ground.next_ground_id();
        p.ground.scenery.insert((2, "Pad".into()), (id, Some(pad)));
        p.clear(&nova_sim::Ephemeris::new(Vec::new()), &BTreeMap::new());
        assert!(p.worlds.values().all(|w| w.steps() == 0), "no world of the old timeline is left");
        assert!(p.worlds.contains_key(&2), "the pad that could be built is");
    }

    /// A vessel standing on the ground that loses its contact for a step
    /// or a few (it rocks on its pad, #223) is still on the ground, and so
    /// still before its launch (`situation` keeps PRELAUNCH while on the
    /// ground); one that stands on nothing for 0.1 s has left it. One in the
    /// air lands the step it touches.
    #[test]
    fn a_moment_without_contact_is_no_lift_off() {
        let mut unsupported = 0;
        let mut on_ground = true;
        let mut ticks_off = 0;
        // Contact lost for four steps, back for one, lost for good.
        for touched in [false, false, false, false, true, false, false, false, false, false, false] {
            unsupported = if touched { 0 } else { unsupported + 1 };
            on_ground = still_on_ground(on_ground, touched, unsupported);
            if !on_ground {
                ticks_off += 1;
            }
        }
        assert_eq!(ticks_off, 2, "off the ground from the fifth step in a row without a contact");
        assert!(!still_on_ground(false, false, 0) && still_on_ground(false, true, 0));
        assert_eq!(LEAVE_GROUND_STEPS as f64 * STEP_S, 0.1);
    }

    /// Architecture §5.5: a vessel stands on the ground by touching it or
    /// through any number of vessels, however they are numbered and
    /// whatever circle they touch in; vessels that touch only each other
    /// do not.
    #[test]
    fn what_touches_the_ground_holds_up_what_touches_it() {
        // By place: 0, 1, 2 and 3 a chain up from the ground, 1 to 3 closed
        // into a circle; 4 and 5 a pair in space; 6 alone on the ground; 7
        // alone in space.
        let pairs = [(0, 1), (1, 2), (2, 3), (3, 1), (4, 5)];
        for turned in 0..8u32 {
            for backwards in [false, true] {
                let name = |at: u32| (if backwards { 7 - at } else { at } + turned) % 8;
                let mut touches: BTreeMap<u32, Vec<u32>> = (0..8).map(|v| (v, Vec::new())).collect();
                for (a, b) in pairs {
                    touches.get_mut(&name(a)).unwrap().push(name(b));
                    touches.get_mut(&name(b)).unwrap().push(name(a));
                }
                let against = touches.iter().map(|(v, o)| (*v, o.as_slice())).collect();
                let named = |places: &[u32]| places.iter().map(|&at| name(at)).collect::<BTreeSet<u32>>();
                assert_eq!(standing(&named(&[0, 6]), &against), named(&[0, 1, 2, 3, 6]), "turned {turned}, backwards {backwards}");
                assert_eq!(standing(&BTreeSet::new(), &against), BTreeSet::new(), "nothing on the ground");
            }
        }
    }
}
