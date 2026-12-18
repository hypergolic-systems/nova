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
use nova_physics::{JointSpec, PartLoad, PartSpec, Params, RigidState, VesselHandle, VesselInput, Q, V3};

use crate::aero::AeroModels;
use crate::catalog::LaunchSite;
use crate::world::{self, quat_unit, Kinematics, Part, PartId, Situation, Vessel, VesselId, World};

/// Seconds per physics step (architecture D30): physics warp takes more
/// steps, never a longer one.
pub const STEP_S: f64 = 0.02;
/// A launch site's pad: a square this many metres from its centre to each
/// edge, and this thick, its top at the site's altitude (stand-in ground
/// until KSP streams the site's scenery, D33).
const PAD_HALF_M: f64 = 50.0;
const PAD_THICK_M: f64 = 4.0;
/// A vessel launched onto a pad stands this far above it, metres: its
/// lowest collider point, not its root's height from attach nodes.
const PAD_CLEARANCE_M: f64 = 0.001;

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
}

/// A launch site's pad, body-fixed.
#[derive(Clone, Copy, Debug)]
struct Pad {
    body: u32,
    /// Up at the pad, a unit vector in body-fixed axes.
    up: [f64; 3],
    /// The pad top's distance from the body's centre, metres.
    top_m: f64,
}

/// What [`Physics::sync`] did for the core to act on.
#[derive(Debug, Default)]
pub struct Synced {
    /// Vessels that cannot be held: the core keeps them on rails.
    pub refused: Vec<VesselId>,
    /// Vessels taken off rails into the physics.
    pub entered: Vec<VesselId>,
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
}

/// The physics of every vessel the core holds in it.
#[derive(Default)]
pub struct Physics {
    worlds: BTreeMap<u32, nova_physics::World>,
    held: BTreeMap<VesselId, Held>,
    pads: BTreeMap<(u32, String), (u64, Pad)>,
    next_ground: u64,
    /// The vessels whose motion the last step cut (design §5.4): a new
    /// body (a launch, a split, off rails) or an impact. A viewer does not
    /// interpolate across it.
    cut: BTreeSet<VesselId>,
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
fn hulls(p: &Part) -> Vec<Vec<V3>> {
    let Some(def) = p.def().filter(|d| d.shape.is_none()) else { return Vec::new() };
    def.colliders(crate::aero::shape_key(p))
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
            hulls: hulls(p),
            mass_kg: if mass.is_finite() && mass > 0.0 { mass } else { 0.0 },
            joint,
            crash_tolerance_m_s: p.def().map_or(f64::INFINITY, |d| d.structure.crash_tolerance_m_s),
        });
    }
    Some(out)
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
            made.push((id, handle));
            self.held.insert(id, Held { body: h.body, handle, revision: v.revision, parts: v.part_ids(), poses, wings: BTreeMap::new() });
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
        }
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
    /// the world's kinematics when it is next held. Ground stays.
    pub fn clear(&mut self) {
        for (_, h) in std::mem::take(&mut self.held) {
            if let Some(w) = self.worlds.get_mut(&h.body) {
                w.remove_vessel(h.handle);
            }
        }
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

    /// The pad of a launch site, once (architecture D33: the ground's shape
    /// is KSP's to send; until it is, a launch site stands on a flat pad
    /// at its altitude). A site on a body the server does not know, or
    /// that is not numbers, has none.
    pub fn add_site_pad(&mut self, bodies: &nova_sim::Ephemeris, site: &LaunchSite) {
        let key = (site.body, site.name.clone());
        if self.pads.contains_key(&key) {
            return;
        }
        let Some(b) = bodies.bodies().iter().find(|b| b.id.0 == site.body) else { return };
        let (lat, lon) = (site.latitude, site.longitude);
        if ![lat, lon, site.altitude, b.radius].iter().all(|x| x.is_finite()) {
            return;
        }
        let up = [lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()];
        let east = [-lon.sin(), lon.cos(), 0.0];
        let north = [-lat.sin() * lon.cos(), -lat.sin() * lon.sin(), lat.cos()];
        let top = b.radius + site.altitude;
        let mut vertices = Vec::new();
        for depth in [PAD_THICK_M, 0.0] {
            for e in [-PAD_HALF_M, PAD_HALF_M] {
                for n in [-PAD_HALF_M, PAD_HALF_M] {
                    let r = top - depth;
                    vertices.push(V3::new(
                        r * up[0] + e * east[0] + n * north[0],
                        r * up[1] + e * east[1] + n * north[1],
                        r * up[2] + e * east[2] + n * north[2],
                    ));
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
        self.next_ground += 1;
        let id = self.next_ground;
        self.world(site.body).add_scenery(id, vertices, triangles);
        self.pads.insert(key, (id, Pad { body: site.body, up, top_m: top }));
    }

    /// Hold exactly the vessels of `keep` (each in the world and
    /// materialised): a vessel that left is let go, a new one (or one
    /// whose structure or body changed) is built from its kinematics, and
    /// one on rails is taken off them, its body made from its trajectory's
    /// state at the world's UT (design §5.2): in orbit its centre of mass
    /// where the orbit has it (the orbit is the centre of mass's, D16), on
    /// the ground its root where it stands on the turning body.
    ///
    /// What cannot be held is left for the core to keep on rails (it stays
    /// on them if it is): a vessel with no collidable part, and one on the
    /// ground with no ground known under it (it would fall through). A
    /// vessel with no mass, or parts whose poses are not numbers, is not
    /// held either.
    pub fn sync(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris, keep: &BTreeSet<VesselId>) -> Synced {
        let mut out = Synced::default();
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
        let ut = world.ut;
        let kerbal_kg = world.kerbal_mass_kg;
        for id in keep {
            if self.held.contains_key(id) {
                continue;
            }
            let Some(v) = world.vessels.get_mut(id) else { continue };
            // Off rails: from where the trajectory has it now.
            let (k, at_com) = match v.rails_kinematics(bodies, ut) {
                Some(k) => (k, v.orbit.is_some()),
                None => (v.kinematics, false),
            };
            let Some(b) = crate::trajectory::body(bodies, k.body) else { continue };
            let Some(parts) = part_specs(v, ut, kerbal_kg) else { continue };
            if !(parts.iter().map(|p| p.mass_kg).sum::<f64>() > 0.0) {
                continue;
            }
            let poses: Vec<(V3, Q)> = parts.iter().map(|p| p.pose).collect();
            if !(finite3(k.position) && finite3(k.velocity) && finite3(k.angular_velocity) && k.rotation.iter().all(|x| x.is_finite())) {
                continue;
            }
            let mut state = RigidState {
                position: v3(k.position),
                velocity: v3(k.velocity),
                rotation: quat(k.rotation),
                angular_velocity: v3(k.angular_velocity),
            };
            let landed = matches!(k.situation, Situation::Prelaunch | Situation::Landed | Situation::Splashed);
            if parts.iter().all(|p| p.hulls.is_empty()) {
                if !v.on_rails() {
                    log::warn!(target: "physics", "vessel {id} ({}) has no part with a collider: it stays on rails", v.name);
                }
                out.refused.push(*id);
                continue;
            }
            if landed && self.pad_under(b, state.position, ut).is_none() {
                if !v.on_rails() {
                    log::warn!(target: "physics", "vessel {id} ({}) stands where the server knows no ground: it stays on rails", v.name);
                }
                out.refused.push(*id);
                continue;
            }
            // A craft on its launch pad stands on it by its colliders.
            let mut moved = v.on_rails();
            if k.situation == Situation::Prelaunch {
                if let Some(lift) = self.pad_lift(b, &state, &parts, ut) {
                    state.position += lift;
                    moved = true;
                }
            }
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
                    (w.add_vessel_carried(parts, exact, &carried), wings)
                }
                None => {
                    let handle = w.add_vessel(parts, state, landed);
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
            log::info!(target: "physics", "vessel {id} ({}) is in the physics of body {}", v.name, b.id.0);
            self.held.insert(*id, Held { body: b.id.0, handle, revision: v.revision, parts: v.part_ids(), poses, wings });
        }
        out
    }

    /// The pad under a point (world, body-centred) at `ut`: within its
    /// square and 100 m of its top. `None`: no ground known there.
    fn pad_under(&self, b: &nova_sim::Body, position: V3, ut: f64) -> Option<Pad> {
        let (turn, _) = planet(b, ut);
        let fixed = turn.inverse() * position;
        self.pads
            .values()
            .map(|(_, p)| *p)
            .filter(|p| p.body == b.id.0)
            .filter(|p| {
                let along = fixed.dot(v3(p.up));
                let across = (fixed - v3(p.up) * along).length();
                across <= PAD_HALF_M && (along - p.top_m).abs() < 100.0
            })
            .min_by(|a, c| (fixed.dot(v3(a.up)) - a.top_m).abs().total_cmp(&(fixed.dot(v3(c.up)) - c.top_m).abs()))
    }

    /// How far to move a craft standing at `state` so that its lowest
    /// collider point is [`PAD_CLEARANCE_M`] above the top of the pad it
    /// stands on: `None` with no pad under it or no collider.
    fn pad_lift(&self, b: &nova_sim::Body, state: &RigidState, parts: &[PartSpec], ut: f64) -> Option<V3> {
        let (turn, _) = planet(b, ut);
        let pad = self.pad_under(b, state.position, ut)?;
        let up = turn * v3(pad.up);
        let lowest = parts
            .iter()
            .flat_map(|p| p.hulls.iter().flatten().map(move |x| state.position + state.rotation * (p.pose.0 + p.pose.1 * *x)))
            .map(|x| x.dot(up))
            .min_by(f64::total_cmp)?;
        let top = (turn * (v3(pad.up) * pad.top_m)).dot(up);
        Some(up * (top + PAD_CLEARANCE_M - lowest))
    }

    /// One step of [`STEP_S`] from `ut`: the planets turned to `ut`, every
    /// vessel held moved by its forces (worked out from the world as it is
    /// now: the allocation applied, the solver's thrust, each part's
    /// mass), and its kinematics and situation written back.
    pub fn step(&mut self, world: &mut World, bodies: &nova_sim::Ephemeris, models: &AeroModels, ut: f64) -> Stepped {
        let mut stepped = Stepped::default();
        self.cut.clear();
        let kerbal_kg = world.kerbal_mass_kg;
        let roster = world.roster.clone();
        for (&body, w) in self.worlds.iter_mut() {
            let Some(b) = crate::trajectory::body(bodies, body) else { continue };
            let (turn, spin) = planet(b, ut);
            w.set_planet_rotation(turn, spin);
            let mut inputs = Vec::new();
            for (id, h) in self.held.iter_mut().filter(|(_, h)| h.body == body) {
                let Some(v) = world.vessels.get(id) else { continue };
                let masses = masses(v, ut, kerbal_kg);
                if masses.len() == h.parts.len() {
                    w.set_part_masses(h.handle, &masses);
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
                if let Some((model, _)) = models.get(*id).filter(|(m, _)| crate::aero::model_is_of(m, v)) {
                    loads.extend(air_loads(model, b, v, &state, com, spin, ut, &mut h.wings));
                }
                inputs.push(VesselInput { handle: h.handle, loads, gravity: gravity(b.mu, com) });
            }
            let report = w.step(&inputs);
            let of: BTreeMap<VesselHandle, (VesselId, &Held)> = self.held.iter().filter(|(_, h)| h.body == body).map(|(id, h)| (h.handle, (*id, h))).collect();
            for r in &report.vessels {
                let Some(&(id, h)) = of.get(&r.handle) else { continue };
                let ids = |indices: &[usize]| indices.iter().filter_map(|i| h.parts.get(*i).copied()).collect::<Vec<PartId>>();
                if r.cut {
                    self.cut.insert(id);
                }
                if !r.broken.is_empty() {
                    stepped.broken.push((id, ids(&r.broken)));
                }
                if !r.crashed.is_empty() {
                    stepped.crashed.push((id, ids(&r.crashed)));
                }
            }
            let touching: BTreeMap<VesselHandle, bool> = report.vessels.iter().map(|r| (r.handle, !r.touching.is_empty())).collect();
            for (id, h) in self.held.iter().filter(|(_, h)| h.body == body) {
                let Some(v) = world.vessels.get_mut(id) else { continue };
                let s = w.state(h.handle);
                let k = Kinematics {
                    body,
                    position: arr(s.position),
                    velocity: arr(s.velocity),
                    rotation: [s.rotation.x, s.rotation.y, s.rotation.z, s.rotation.w],
                    angular_velocity: arr(s.angular_velocity),
                    situation: situation(bodies, b, v.kinematics.situation, touching.get(&h.handle).copied().unwrap_or(false), &s, ut + STEP_S),
                };
                if !(finite3(k.position) && finite3(k.velocity)) {
                    continue;
                }
                if k.situation != v.kinematics.situation {
                    stepped.situation.insert(*id);
                }
                v.kinematics = k;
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
        stepped
    }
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

/// A vessel's situation after a step: on the ground while it touches
/// something (still before launch if it was), else flying in the air, else
/// what its orbit makes it.
fn situation(bodies: &nova_sim::Ephemeris, b: &nova_sim::Body, was: Situation, touching: bool, s: &RigidState, ut: f64) -> Situation {
    if touching {
        return if was == Situation::Prelaunch { Situation::Prelaunch } else { Situation::Landed };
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
fn air_loads(model: &Model, b: &nova_sim::Body, v: &Vessel, state: &RigidState, com: V3, spin: V3, ut: f64, wings: &mut BTreeMap<u32, WingState>) -> Vec<PartLoad> {
    let air = crate::aero::air(b.atmosphere.as_ref(), com.length() - b.radius);
    if !(air.density_kg_m3 > 0.0) {
        return Vec::new();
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
            chute: p.chute_share(ut).map_or(0.0, |l| l.at(ut, 1.0).clamp(0.0, 1.0)),
            alone: false,
        };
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
        let mesh = |kind, size: f64, at: f64| Resolved { kind, layer: 0, trigger: false, shape: box_mesh([at, 0.0, 0.0], [size; 3]) };
        let trigger = Resolved { trigger: true, ..mesh(MeshKind::BoxCollider, 3.0, 0.0) };
        let meshes = [mesh(MeshKind::Renderer, 2.0, 0.0), mesh(MeshKind::BoxCollider, 0.5, 0.0), mesh(MeshKind::MeshCollider, 0.5, 1.0), trigger];
        assert!(catalog.set_part_meshes("probeCore", ShapeKey::Fixed, &meshes).unwrap());
        let mut world = World::new("t");
        let k = Kinematics { body: 1, position: [700_000.0, 0.0, 0.0], velocity: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3], situation: Situation::Orbiting };
        let v = world.launch_from(&catalog, "probe", k).unwrap();
        let hulls = hulls(&world.vessels[&v].parts[0]);
        assert_eq!(hulls.len(), 2, "one hull per collider, the trigger left out");
        for (hull, centre) in hulls.iter().zip([0.0, 1.0]) {
            for p in hull {
                // KSP's x is the protocol's x.
                assert!((p.x - centre).abs() <= 0.25 + 1e-9 && p.y.abs() <= 0.25 + 1e-9 && p.z.abs() <= 0.25 + 1e-9, "{p:?}");
            }
        }
    }
}
