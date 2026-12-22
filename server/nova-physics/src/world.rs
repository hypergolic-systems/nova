//! One planet's physics: Rapier's sets, the vessels in them, and the
//! ground, carried by one kinematic body turned with the planet.

use crate::loads::{gauge, joint_loads, Contact, Inertial, Motion};
use crate::vessel::{hull_shapes, Before, Part, Vessel};
use crate::*;
use rapier3d_f64::prelude::*;
use std::collections::BTreeMap;

/// Friction and restitution of every collider (the spike's).
const FRICTION: f64 = 0.8;
const RESTITUTION: f64 = 0.0;
/// The grid the planet's centre of mass is put on, among its vessels, m
/// ([`World::centre_planet`]): a vessel 10 km from it has its ground off by
/// 2 µm/s.
const PLANET_CENTRE_GRID_M: f64 = 1000.0;
/// A contact point counts as touching within this distance, m.
const TOUCH_M: f64 = 0.01;
/// `user_data` of a vessel's collider: this bit, the vessel's handle and
/// the part's index. Ground colliders have none of it.
const VESSEL_BIT: u128 = 1 << 64;

pub struct World {
    params: Params,
    rapier: PhysicsWorld,
    vessels: BTreeMap<u32, Vessel>,
    next_vessel: u32,
    /// The planet: a kinematic body at the origin, its pose the planet's
    /// rotation; every ground collider is on it in body-fixed axes.
    planet: RigidBodyHandle,
    ground: BTreeMap<u64, ColliderHandle>,
    /// Pairs of colliders of two vessels that do not collide with each
    /// other: the overlapping hulls of pieces of one split
    /// ([`World::keep_apart`]).
    apart: BTreeMap<PairKey, Apart>,
    /// Steps taken by this world.
    steps: u64,
}

/// A piece of the ground as the physics takes it, in body-fixed axes: made
/// apart from any [`World`] (its search tree is most of the work, and may be
/// done on another thread) and put into one by [`World::add_ground`].
#[derive(Clone)]
pub struct GroundMesh {
    shape: SharedShape,
    /// The mesh is held about its own centre, not the planet's: its
    /// vertices stay small numbers, and Rapier's bound on how far a
    /// contact pair moved (relative rotation times the shapes' extent
    /// from their origins) is not multiplied by the planet's radius,
    /// which made every resting contact on it a full update each step.
    centre: V3,
}

impl GroundMesh {
    /// Scenery: triangles that may face any way. `None`: no triangles, an
    /// index out of range, or a vertex that is not a number.
    pub fn scenery(vertices: Vec<V3>, triangles: Vec<[u32; 3]>) -> Option<GroundMesh> {
        GroundMesh::about_centre(vertices, triangles, TriMeshFlags::empty())
    }

    /// Terrain. Each triangle is turned to face away from the body's
    /// centre, and contacts on the mesh's internal edges are taken along
    /// its faces (parry's `FIX_INTERNAL_EDGES`), so that what slides over
    /// the ground does not catch where two of its triangles meet. `None` as
    /// for scenery.
    pub fn terrain(vertices: Vec<V3>, mut triangles: Vec<[u32; 3]>) -> Option<GroundMesh> {
        for t in &mut triangles {
            let [a, b, c] = *t;
            let (pa, pb, pc) = (*vertices.get(a as usize)?, *vertices.get(b as usize)?, *vertices.get(c as usize)?);
            if (pb - pa).cross(pc - pa).dot(pa + pb + pc) < 0.0 {
                *t = [a, c, b];
            }
        }
        GroundMesh::about_centre(vertices, triangles, TriMeshFlags::ORIENTED | TriMeshFlags::FIX_INTERNAL_EDGES)
    }

    fn about_centre(vertices: Vec<V3>, triangles: Vec<[u32; 3]>, flags: TriMeshFlags) -> Option<GroundMesh> {
        if triangles.iter().flatten().any(|&i| i as usize >= vertices.len()) || vertices.is_empty() || vertices.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let centre = vertices.iter().copied().sum::<V3>() / vertices.len() as f64;
        let local = vertices.into_iter().map(|v| v - centre).collect();
        Some(GroundMesh { shape: SharedShape::trimesh_with_flags(local, triangles, flags).ok()?, centre })
    }
}

/// Whether two vessels, held by a world or not, come within `margin_m` of
/// each other, by their parts' hulls.
pub fn touching(a: (&[PartSpec], &RigidState), b: (&[PartSpec], &RigidState), margin_m: f64) -> bool {
    use rapier3d_f64::parry::query;
    let shapes = |(parts, state): (&[PartSpec], &RigidState)| -> Vec<(Pose, SharedShape)> {
        parts
            .iter()
            .flat_map(|p| hull_shapes(&p.hulls).into_iter().map(move |s| (p, s)))
            // About the first one's root: a planet's radius is too much.
            .map(|(p, s)| (Pose::from_parts(state.position - a.1.position + state.rotation * p.pose.0, state.rotation * p.pose.1), s))
            .collect()
    };
    let (of_a, of_b) = (shapes(a), shapes(b));
    of_a.iter().any(|(pa, sa)| of_b.iter().any(|(pb, sb)| query::distance(pa, &*sa.0, pb, &*sb.0).is_ok_and(|d| d.distance <= margin_m)))
}

impl World {
    pub fn new(params: Params) -> World {
        let mut rapier = PhysicsWorld::new();
        rapier.gravity = V3::ZERO;
        rapier.integration_parameters.dt = params.dt;
        rapier.integration_parameters.num_solver_iterations = params.solver_iterations;
        // Rapier clamps every body to 400 m/s by default; orbits are faster.
        rapier.integration_parameters.normalized_max_linear_velocity = f64::MAX;
        // The planet: its centre of mass is put where its vessels are
        // ([`World::step`]), not at its centre.
        let planet = rapier.insert_body(RigidBodyBuilder::kinematic_position_based());
        World {
            params,
            rapier,
            vessels: BTreeMap::new(),
            next_vessel: 1,
            planet,
            ground: BTreeMap::new(),
            apart: BTreeMap::new(),
            steps: 0,
        }
    }

    /// Adds a vessel in `state`. `on_ground`: it is set down on the ground,
    /// and gravity eases in over `GRAVITY_EASE_S` so it starts with no
    /// contact transient.
    pub fn add_vessel(
        &mut self,
        parts: Vec<PartSpec>,
        state: RigidState,
        on_ground: bool,
    ) -> VesselHandle {
        let id = self.next_vessel;
        self.next_vessel += 1;
        let body = self.rapier.insert_body(
            RigidBodyBuilder::dynamic()
                .pose(Pose::from_parts(state.position, state.rotation))
                .can_sleep(false),
        );
        let joints: Vec<_> = (0..parts.len())
            .map(|i| crate::loads::joint_model(&parts, i))
            .collect();
        let mut out = Vec::with_capacity(parts.len());
        for ((i, spec), joint) in parts.into_iter().enumerate().zip(joints) {
            let shapes = hull_shapes(&spec.hulls);
            let unit = shapes
                .iter()
                .map(|s| s.mass_properties(1.0))
                .reduce(|a, b| a + b);
            let pose = Pose::from_parts(spec.pose.0, spec.pose.1);
            let hull_root = shapes
                .iter()
                .filter_map(|s| s.as_convex_polyhedron())
                .flat_map(|h| h.points().iter().map(|&p| pose * p))
                .collect();
            for shape in shapes {
                self.rapier.insert_collider(
                    ColliderBuilder::new(shape)
                        .position(pose)
                        // Mass is the vessel's, set on the body.
                        .mass_properties(MassProperties::default())
                        .friction(FRICTION)
                        .restitution(RESTITUTION)
                        .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS)
                        .user_data(VESSEL_BIT | (id as u128) << 32 | i as u128),
                    Some(body),
                );
            }
            out.push(Part {
                spec,
                unit,
                hull_root,
                joint,
                inertial: Inertial {
                    mass: 0.0,
                    com: V3::ZERO,
                    inertia: Default::default(),
                },
                contacts: Vec::new(),
                solved: Vec::new(),
                shown: (0.0, 0.0),
                held: (0.0, 0.0),
                broken: false,
                crashed: false,
            });
        }
        let n = out.len();
        let vessel = Vessel {
            body,
            parts: out,
            age: 0,
            on_ground,
            fresh: true,
            touching: vec![false; n],
            grounded: false,
            before: Before::default(),
            loads: Vec::new(),
            gravity: V3::ZERO,
            last_gravity: None,
            prev_gravity: None,
            verlet_dv: V3::ZERO,
            gravity_force: V3::ZERO,
            loads_out: Vec::new(),
        };
        self.vessels.insert(id, vessel);
        let h = VesselHandle(id);
        self.update_mass(h);
        let b = &mut self.rapier.bodies[body];
        let com = b.center_of_mass();
        b.set_linvel(
            state.velocity + state.angular_velocity.cross(com - state.position),
            true,
        );
        b.set_angvel(state.angular_velocity, true);
        h
    }

    /// Adds a vessel in `state` that carries on from where it was
    /// (`carried`, from [`World::carried`]): the same body, velocity,
    /// history and gauges, so that it steps as it would have. `state`'s
    /// rotation is taken as it is (it came from a body).
    pub fn add_vessel_carried(
        &mut self,
        parts: Vec<PartSpec>,
        state: RigidState,
        carried: &Carried,
    ) -> VesselHandle {
        let h = self.add_vessel(parts, state, carried.on_ground);
        let v = self.vessels.get_mut(&h.0).expect("just added");
        v.age = carried.age;
        v.last_gravity = carried.last_gravity;
        for (p, g) in v.parts.iter_mut().zip(&carried.gauges) {
            p.shown = (g[0], g[1]);
            p.held = (g[2], g[3]);
        }
        let b = &mut self.rapier.bodies[v.body];
        b.set_position(Pose::from_parts(state.position, state.rotation), true);
        b.set_linvel(carried.com_velocity, true);
        b.set_angvel(state.angular_velocity, true);
        h
    }

    /// What the vessel carries from step to step beyond its state. Panics
    /// on a handle not in this world.
    pub fn carried(&self, h: VesselHandle) -> Carried {
        let v = self.vessel(h);
        Carried {
            com_velocity: self.rapier.bodies[v.body].linvel(),
            last_gravity: v.last_gravity,
            age: v.age,
            on_ground: v.on_ground,
            gauges: v
                .parts
                .iter()
                .map(|p| [p.shown.0, p.shown.1, p.held.0, p.held.1])
                .collect(),
        }
    }

    pub fn remove_vessel(&mut self, h: VesselHandle) {
        if let Some(v) = self.vessels.remove(&h.0) {
            self.rapier.remove_body_with_colliders(v.body, true);
        }
        self.apart.retain(|_, p| p.vessels.0 != h.0 && p.vessels.1 != h.0);
    }

    /// `a` and `b` are pieces of one split (design §5.5), built where their
    /// parts were in the one rigid body: where two of their colliders
    /// overlap, as their hulls did, that was never a collision. Each such
    /// pair (shapes that intersect, not merely bounds) does not collide
    /// until its shapes no longer intersect, or they move deeper into each
    /// other than they were (a real collision), or [`KEEP_APART_S`] has
    /// passed. Pairs that do not intersect now collide at once.
    pub fn keep_apart(&mut self, a: VesselHandle, b: VesselHandle) {
        let until = self.steps + (KEEP_APART_S / self.params.dt).ceil() as u64;
        self.keep_apart_until(a, b, until);
    }

    /// [`World::keep_apart`], ending by step `until` (a pair carried over
    /// from an earlier split keeps that split's end).
    pub fn keep_apart_until(&mut self, a: VesselHandle, b: VesselHandle, until: u64) {
        let (Some(va), Some(vb)) = (self.vessels.get(&a.0), self.vessels.get(&b.0)) else { return };
        if a == b {
            return;
        }
        let ca: Vec<ColliderHandle> = self.rapier.bodies[va.body].colliders().to_vec();
        let cb: Vec<ColliderHandle> = self.rapier.bodies[vb.body].colliders().to_vec();
        for &x in &ca {
            for &y in &cb {
                if let Some(depth) = self.overlap(x, y).filter(|d| *d > 0.0) {
                    let (key, vessels) = if raw(x) < raw(y) { ((raw(x), raw(y)), (a.0, b.0)) } else { ((raw(y), raw(x)), (b.0, a.0)) };
                    self.apart.insert(key, Apart { vessels, depth, until });
                }
            }
        }
    }

    /// The vessels `h` has collider pairs kept apart from, each with the
    /// step its pairs end by, in handle order.
    pub fn kept_apart_from(&self, h: VesselHandle) -> Vec<(VesselHandle, u64)> {
        let mut out: BTreeMap<u32, u64> = BTreeMap::new();
        for p in self.apart.values() {
            let other = if p.vessels.0 == h.0 {
                p.vessels.1
            } else if p.vessels.1 == h.0 {
                p.vessels.0
            } else {
                continue;
            };
            let e = out.entry(other).or_insert(p.until);
            *e = (*e).min(p.until);
        }
        out.into_iter().map(|(v, u)| (VesselHandle(v), u)).collect()
    }

    /// Every collider pair kept apart now, by what outlasts a rebuild of
    /// the two vessels' bodies from the same parts (a save and a load):
    /// each collider by its place among its body's colliders, which a body
    /// built from the same parts has in the same order. In key order.
    pub fn kept_pairs(&self) -> Vec<KeptPair> {
        let place = |v: u32, c: (u32, u32)| -> Option<u32> {
            let body = self.vessels.get(&v)?.body;
            let c = ColliderHandle::from_raw_parts(c.0, c.1);
            self.rapier.bodies[body].colliders().iter().position(|&x| x == c).map(|i| i as u32)
        };
        self.apart
            .iter()
            .filter_map(|(key, p)| {
                Some(KeptPair {
                    vessels: (VesselHandle(p.vessels.0), VesselHandle(p.vessels.1)),
                    colliders: (place(p.vessels.0, key.0)?, place(p.vessels.1, key.1)?),
                    depth: p.depth,
                    steps_left: p.until.saturating_sub(self.steps),
                })
            })
            .collect()
    }

    /// Keep apart again a pair [`World::kept_pairs`] gave, on bodies built
    /// again from the same parts: as it was, its depth and its end the
    /// same. A pair naming a vessel or a collider this world lacks, or a
    /// vessel with itself, is ignored.
    pub fn restore_kept_pair(&mut self, p: KeptPair) {
        if p.vessels.0 == p.vessels.1 || p.steps_left == 0 || !(p.depth > 0.0) {
            return;
        }
        let collider = |v: VesselHandle, i: u32| -> Option<ColliderHandle> {
            let body = self.vessels.get(&v.0)?.body;
            self.rapier.bodies[body].colliders().get(i as usize).copied()
        };
        let (Some(x), Some(y)) = (collider(p.vessels.0, p.colliders.0), collider(p.vessels.1, p.colliders.1)) else { return };
        let (key, vessels) = if raw(x) < raw(y) { ((raw(x), raw(y)), (p.vessels.0 .0, p.vessels.1 .0)) } else { ((raw(y), raw(x)), (p.vessels.1 .0, p.vessels.0 .0)) };
        self.apart.insert(key, Apart { vessels, depth: p.depth, until: self.steps + p.steps_left });
    }

    /// How many collider pairs are kept apart now.
    pub fn kept_apart_pairs(&self) -> usize {
        self.apart.len()
    }

    /// Steps this world has taken.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// How deep two colliders' shapes overlap, m (positive: they
    /// intersect; shapes that only touch do not); `None` for a collider
    /// that is gone or shapes parry cannot compare. Where parry measures
    /// no depth for shapes one of whose centres is inside the other
    /// (coincident shapes), they overlap without limit.
    fn overlap(&self, x: ColliderHandle, y: ColliderHandle) -> Option<f64> {
        use rapier3d_f64::parry::query;
        let (cx, cy) = (self.rapier.colliders.get(x)?, self.rapier.colliders.get(y)?);
        let (px, py) = (cx.position(), cy.position());
        match query::contact(px, cx.shape(), py, cy.shape(), 0.0).ok()? {
            Some(c) if c.dist < 0.0 => Some(-c.dist),
            Some(_) => {
                let centre = |c: &Collider| c.position() * c.shape().compute_local_aabb().center();
                let inside = cy.shape().contains_point(py, centre(cx)) || cx.shape().contains_point(px, centre(cy));
                Some(if inside { f64::INFINITY } else { 0.0 })
            }
            None => Some(f64::NEG_INFINITY),
        }
    }

    /// Every part's mass, kg, in part order (a mass ramp's value now). The
    /// body's motion is kept: its centre of mass's velocity and its rate.
    pub fn set_part_masses(&mut self, h: VesselHandle, kg: &[f64]) {
        let v = self.vessel_mut(h);
        for (p, &m) in v.parts.iter_mut().zip(kg) {
            p.spec.mass_kg = m;
        }
        self.update_mass(h);
    }

    fn update_mass(&mut self, h: VesselHandle) {
        let v = self.vessels.get_mut(&h.0).expect("a vessel of this world");
        for p in &mut v.parts {
            p.inertial = p.inertial();
        }
        let mp = v.mass_properties(v.parts.iter().map(|p| p.spec.mass_kg));
        let b = &mut self.rapier.bodies[v.body];
        b.set_additional_mass_properties(mp, true);
        b.recompute_mass_properties_from_colliders(&self.rapier.colliders);
    }

    /// The vessel's mass properties with its parts at `kg` (part order),
    /// as [`World::set_part_masses`] would give its body, without changing
    /// it: what the next step moves it with. Panics on a handle not in
    /// this world.
    pub fn mass_properties_at(&self, h: VesselHandle, kg: &[f64]) -> MassProps {
        let v = self.vessel(h);
        let mp = v.mass_properties(
            v.parts
                .iter()
                .enumerate()
                .map(|(i, p)| kg.get(i).copied().unwrap_or(p.spec.mass_kg)),
        );
        MassProps {
            mass: mp.mass(),
            local_com: mp.local_com,
            principal: mp.principal_inertia(),
            principal_frame: mp.principal_inertia_local_frame,
        }
    }

    /// The motion of the vessel's root part frame. Panics on a handle not
    /// in this world.
    pub fn state(&self, h: VesselHandle) -> RigidState {
        let b = &self.rapier.bodies[self.vessel(h).body];
        let position = b.translation();
        RigidState {
            position,
            velocity: b.velocity_at_point(position),
            rotation: *b.rotation(),
            angular_velocity: b.angvel(),
        }
    }

    /// The vessel's angular momentum about its centre of mass, world axes.
    /// Panics on a handle not in this world.
    pub fn angular_momentum(&self, h: VesselHandle) -> V3 {
        let b = &self.rapier.bodies[self.vessel(h).body];
        b.mass_properties().effective_angular_inertia() * b.angvel()
    }

    /// The vessel's centre of mass, world.
    pub fn centre_of_mass(&self, h: VesselHandle) -> V3 {
        self.rapier.bodies[self.vessel(h).body].center_of_mass()
    }

    /// The vessel's mass, kg, as its body has it.
    pub fn mass(&self, h: VesselHandle) -> f64 {
        self.rapier.bodies[self.vessel(h).body].mass()
    }

    /// The velocity of the vessel's centre of mass, world.
    pub fn centre_of_mass_velocity(&self, h: VesselHandle) -> V3 {
        self.rapier.bodies[self.vessel(h).body].linvel()
    }

    /// An impulse, N·s, at the vessel's centre of mass (a decoupler's push):
    /// its velocity changes by it over its mass at once. A handle not in
    /// this world, or an impulse that is not numbers, changes nothing.
    pub fn apply_impulse(&mut self, h: VesselHandle, impulse: V3) {
        let Some(v) = self.vessels.get(&h.0) else {
            return;
        };
        if impulse.is_finite() {
            self.rapier.bodies[v.body].apply_impulse(impulse, true);
        }
    }

    /// Scale the strength of part `part`'s joint to its parent by `factor`
    /// (development and tests: a joint made to break). False, changing
    /// nothing, for a handle, part or factor that is not one, or a part
    /// with no joint.
    pub fn scale_joint_strength(&mut self, h: VesselHandle, part: usize, factor: f64) -> bool {
        if !(factor.is_finite() && factor > 0.0) {
            return false;
        }
        let Some(j) = self
            .vessels
            .get_mut(&h.0)
            .and_then(|v| v.parts.get_mut(part))
            .and_then(|p| p.joint.as_mut())
        else {
            return false;
        };
        j.f_break *= factor;
        j.t_break *= factor;
        true
    }

    /// Move the vessel, as it is turned now, so that its centre of mass is
    /// at `com` moving at `velocity` (its rate kept): a vessel coming off
    /// a trajectory, which is its centre of mass's. Before a step only.
    pub fn place_centre_of_mass(&mut self, h: VesselHandle, com: V3, velocity: V3) {
        let body = self.vessel(h).body;
        let b = &mut self.rapier.bodies[body];
        let offset = b.center_of_mass() - b.translation();
        let rotation = *b.rotation();
        b.set_position(Pose::from_parts(com - offset, rotation), true);
        b.set_linvel(velocity, true);
    }

    /// The planet's rotation now (body-fixed to inertial axes) and its
    /// angular velocity: the ground is put there and turns at that rate
    /// through the next step.
    pub fn set_planet_rotation(&mut self, rotation: Q, angular_velocity: V3) {
        let next = Q::from_scaled_axis(angular_velocity * self.params.dt) * rotation;
        let b = &mut self.rapier.bodies[self.planet];
        b.set_position(Pose::from_parts(V3::ZERO, rotation), true);
        b.set_next_kinematic_position(Pose::from_parts(V3::ZERO, next.normalize()));
    }

    /// Put the planet's centre of mass (it has no mass to speak of: a
    /// kinematic body's only use for one is the point its velocity is
    /// taken at) at the middle of its vessels, to the nearest point of a
    /// [`PLANET_CENTRE_GRID_M`] grid. Rapier moves a kinematic
    /// body over a step by the straight line its centre of mass travels
    /// and a turn about it: at the centre of mass the ground's velocity is
    /// exactly how it moves over the step, and a point `d` from it is off
    /// by the turn's curvature, ω²·d·dt/2 (at the planet's centre, 600 km
    /// from its surface, 0.5 mm/s at Kerbin's rate: a vessel at rest on it
    /// crept at 2 mm/s and its support was off by 2 % of its weight). With
    /// no vessels it stays where it was.
    fn centre_planet(&mut self) {
        let turn = *self.rapier.bodies[self.planet].rotation();
        let (mut sum, mut n) = (V3::ZERO, 0.0);
        for v in self.vessels.values() {
            let at = turn.inverse() * self.rapier.bodies[v.body].center_of_mass();
            if at.is_finite() {
                sum += at;
                n += 1.0;
            }
        }
        if n == 0.0 {
            return;
        }
        // On a fixed grid, so that where it is follows from the vessels
        // now and not from the steps before.
        let middle = ((sum / n) / PLANET_CENTRE_GRID_M).round() * PLANET_CENTRE_GRID_M;
        let b = &mut self.rapier.bodies[self.planet];
        if b.mass_properties().local_mprops.local_com != middle {
            b.set_additional_mass_properties(MassProperties::new(middle, 1.0, V3::ONE), false);
        }
    }

    /// Static scenery as a triangle mesh in body-fixed axes
    /// ([`GroundMesh::scenery`]). A mesh Rapier cannot take (no triangles, an
    /// index out of range) is not added. An `id` already in use is replaced.
    pub fn add_scenery(&mut self, id: u64, vertices: Vec<V3>, triangles: Vec<[u32; 3]>) {
        self.remove_ground(id);
        if let Some(mesh) = GroundMesh::scenery(vertices, triangles) {
            self.add_ground(id, &mesh);
        }
    }

    /// A piece of terrain (one of a body's PQS quads, design §5.8) as a
    /// triangle mesh in body-fixed axes ([`GroundMesh::terrain`]). A mesh
    /// Rapier cannot take (no triangles, an index out of range, a vertex
    /// that is not a number) is not added. An `id` already in use is
    /// replaced.
    pub fn add_terrain(&mut self, id: u64, vertices: Vec<V3>, triangles: Vec<[u32; 3]>) {
        self.remove_ground(id);
        if let Some(mesh) = GroundMesh::terrain(vertices, triangles) {
            self.add_ground(id, &mesh);
        }
    }

    /// A mesh made ahead, put on the ground: its triangles are shared, not
    /// copied, so it costs little however many there are. An `id` already in
    /// use is replaced.
    pub fn add_ground(&mut self, id: u64, mesh: &GroundMesh) {
        self.remove_ground(id);
        let builder = ColliderBuilder::new(mesh.shape.clone()).position(Pose::from_translation(mesh.centre));
        let c = self.rapier.insert_collider(
            builder
                .mass_properties(MassProperties::default())
                .friction(FRICTION)
                .restitution(RESTITUTION),
            Some(self.planet),
        );
        self.ground.insert(id, c);
    }

    /// Where a ray from `from` along the unit `direction`, both in the
    /// planet's body-fixed axes, first meets the ground or scenery, as the
    /// distance along it, within `max_m`. `None`: nothing there.
    pub fn cast_ground(&self, from: V3, direction: V3, max_m: f64) -> Option<f64> {
        if !(from.is_finite() && direction.is_finite() && max_m > 0.0) {
            return None;
        }
        let ray = rapier3d_f64::parry::query::Ray::new(from, direction);
        self.ground
            .values()
            .filter_map(|&c| {
                let c = &self.rapier.colliders[c];
                c.shape().cast_ray(c.position_wrt_parent()?, &ray, max_m, true)
            })
            .min_by(f64::total_cmp)
    }

    pub fn remove_ground(&mut self, id: u64) {
        if let Some(c) = self.ground.remove(&id) {
            self.rapier.remove_collider(c);
        }
    }

    /// One step of `dt`: each vessel's loads and gravity applied, then
    /// Rapier's, then every joint's load, the gauges, what broke and what
    /// crashed. Inputs naming a vessel not in the world, or a part a vessel
    /// lacks, are ignored.
    pub fn step(&mut self, inputs: &[VesselInput]) -> StepReport {
        let dt = self.params.dt;
        self.centre_planet();
        for v in self.vessels.values_mut() {
            let b = &mut self.rapier.bodies[v.body];
            b.reset_forces(true);
            b.reset_torques(true);
            v.loads.clear();
            v.prev_gravity = v.last_gravity.take();
            v.gravity = V3::ZERO;
            v.verlet_dv = V3::ZERO;
            v.gravity_force = V3::ZERO;
            v.before = Before {
                linvel: b.linvel(),
                angvel: b.angvel(),
                dv: V3::ZERO,
                dw: V3::ZERO,
                com: b.center_of_mass(),
                pose: *b.position(),
            };
        }
        for input in inputs {
            let Some(v) = self.vessels.get_mut(&input.handle.0) else {
                continue;
            };
            let g = input.gravity * v.gravity_scale(dt);
            let easing = v.easing(dt);
            let b = &mut self.rapier.bodies[v.body];
            let (m, com) = (b.mass(), b.center_of_mass());
            let (mut force, mut torque) = (g * m, V3::ZERO);
            // Gravity is a force, spread over Rapier's substeps like the
            // contacts that hold it, so a vessel rests dead still (a kick
            // at the start of the step leaves it chattering at cm/s). Over
            // a step that moves the body by v·dt + (n+1)/(2n)·g·dt² and
            // changes its velocity by g·dt (n substeps, g frozen at the
            // step's start), which is not symplectic: a 100 km orbit gained
            // 3.5e-3 of its energy in ten orbits. Two corrections make it
            // velocity Verlet: here the velocity takes the second half of
            // the last step's gravity from this step's (½(g − g_last)·dt),
            // and after the step a vessel in free flight is moved by
            // −g·dt²/(2n) (below). Not while gravity eases in on the
            // ground: the ramp is not motion to integrate, and its
            // corrections would add 0.1 m/s downward.
            b.add_force(g * m, true);
            if let Some(last) = v.prev_gravity.filter(|_| !easing) {
                let dv = (g - last) * (dt / 2.0);
                b.set_linvel(b.linvel() + dv, true);
                force += dv * m / dt;
                v.verlet_dv = dv;
            }
            v.gravity_force = force;
            for l in input.loads.iter().filter(|l| l.part < v.parts.len()) {
                b.add_force_at_point(l.force, l.at, true);
                b.add_torque(l.torque, true);
                force += l.force;
                torque += (l.at - com).cross(l.force) + l.torque;
                v.loads.push(*l);
            }
            v.gravity = g;
            v.last_gravity = Some(g);
            let inv_m = if m > 0.0 { 1.0 / m } else { 0.0 };
            let rot = *b.rotation();
            let inv_i = b
                .mass_properties()
                .local_mprops
                .reconstruct_inverse_inertia_matrix();
            v.before.dv = force * inv_m * dt;
            v.before.dw = rot * (inv_i * (rot.inverse() * torque)) * dt;
        }

        let hooks = KeepApart(&self.apart);
        self.rapier.step_with_events(&hooks, &());
        self.steps += 1;
        // A pair kept apart is let go once its shapes no longer intersect,
        // once they have moved into each other deeper than they were (a
        // real collision), and in any case at its end.
        let keys: Vec<PairKey> = self.apart.keys().copied().collect();
        for key in keys {
            let handle = |(i, g): (u32, u32)| ColliderHandle::from_raw_parts(i, g);
            let now = self.overlap(handle(key.0), handle(key.1));
            let Some(p) = self.apart.get_mut(&key) else { continue };
            match now {
                Some(d) if d > 0.0 && d <= p.depth + KEEP_APART_DEEPER_M && self.steps < p.until => p.depth = p.depth.min(d),
                _ => {
                    self.apart.remove(&key);
                }
            }
        }

        let touches = self.touches();
        // A part the solver meets something with for the first time has hit
        // it at the speed it closed on it, from the motion before the step.
        // (A fast part is stopped from Rapier's prediction distance: by the
        // step's end it may have bounced clear of touching.)
        let mut impacts: BTreeMap<(u32, usize), f64> = BTreeMap::new();
        for t in &touches {
            let Some(v) = self.vessels.get(&t.vessel) else {
                continue;
            };
            if t.part >= v.parts.len() || !v.parts[t.part].solved.is_empty() {
                continue;
            }
            // The contact is where the step left it, the motion from before
            // the step: the velocity is of the point of the body that is
            // now there, where it was then. (On Kerbin's turning ground a
            // body moves 3.5 m in a step: taken at its new place, a body
            // turning at 3 rad/s closes 10 m/s too fast or too slow.)
            let at = |v: &Vessel, x: V3| {
                let b = &v.before;
                let now = self.rapier.bodies[v.body].position();
                b.linvel + b.angvel.cross(b.pose * (now.inverse() * x) - b.com)
            };
            let mine = at(v, t.contact.point);
            let theirs = match t.other {
                Other::Vessel(o) => self
                    .vessels
                    .get(&o)
                    .map_or(V3::ZERO, |o| at(o, t.contact.point)),
                Other::Body(Some(b)) => self
                    .rapier
                    .bodies
                    .get(b)
                    .map_or(V3::ZERO, |b| b.velocity_at_point(t.contact.point)),
                Other::Body(None) => V3::ZERO,
            };
            let speed = (-(mine - theirs).dot(t.contact.normal)).max(0.0);
            let e = impacts.entry((t.vessel, t.part)).or_insert(0.0);
            *e = e.max(speed);
        }
        for v in self.vessels.values_mut() {
            for p in &mut v.parts {
                p.contacts.clear();
                p.solved.clear();
            }
        }
        for v in self.vessels.values_mut() {
            v.grounded = false;
        }
        for t in touches {
            if let Some(v) = self.vessels.get_mut(&t.vessel) {
                v.grounded |= t.touching && matches!(t.other, Other::Body(_));
            }
            if let Some(p) = self
                .vessels
                .get_mut(&t.vessel)
                .and_then(|v| v.parts.get_mut(t.part))
            {
                p.solved.push(t.contact);
                if t.touching {
                    p.contacts.push(t.contact);
                }
            }
        }

        let n = self.params.solver_iterations.max(1) as f64;
        let k_ground = self.params.ground_stiffness_n_m3;
        let (k_shown, k_held) = (dt / (GAUGE_TAU_S + dt), dt / (BREAK_TAU_S + dt));
        let mut report = StepReport::default();
        for (&id, v) in self.vessels.iter_mut() {
            for (t, p) in v.touching.iter_mut().zip(&v.parts) {
                *t = !p.contacts.is_empty();
            }
            let b = &mut self.rapier.bodies[v.body];
            if !v.touching.iter().any(|&t| t) && v.gravity != V3::ZERO {
                // The rest of velocity Verlet (above): Rapier moved the body
                // (n+1)/(2n)·g·dt² for gravity, Verlet ½·g·dt². Only in free
                // flight; in contact the ground holds the position.
                let shift = -v.gravity * (dt * dt / (2.0 * n));
                b.set_translation(b.translation() + shift, true);
            }
            let jump_v = (b.linvel() - v.before.linvel - v.before.dv).length();
            let jump_w = (b.angvel() - v.before.angvel - v.before.dw).length();
            let cut = v.fresh || jump_v > CUT_DV_M_S || jump_w > CUT_DW_RAD_S;
            // What the step's contacts did to the body: its change of
            // motion beyond what the known forces make (Rapier keeps the
            // normal impulses it applied, not the friction).
            let (contact_force, contact_torque) = if v.parts.iter().any(|p| !p.solved.is_empty()) {
                let rot = v.before.pose.rotation;
                let inertia = b.mass_properties().local_mprops.reconstruct_inertia_matrix();
                let dw = b.angvel() - v.before.angvel - v.before.dw;
                (
                    (b.linvel() - v.before.linvel - v.before.dv) * (b.mass() / dt),
                    rot * (inertia * (rot.inverse() * dw)) / dt,
                )
            } else {
                (V3::ZERO, V3::ZERO)
            };

            // The joints' loads over the step.
            let motion = Motion {
                rotation: *b.rotation(),
                com: b.center_of_mass(),
                local_com: b.mass_properties().local_mprops.local_com,
                accel: (b.linvel() - v.before.linvel) / dt,
                alpha: (b.angvel() - v.before.angvel) / dt,
                omega: b.angvel(),
                field: v.gravity + v.verlet_dv / dt,
            };
            // Each load where it was applied on the body, which has moved
            // since (3.5 m in a step on Kerbin's turning pad).
            let applied: Vec<PartLoad> = v
                .loads
                .iter()
                .map(|l| PartLoad {
                    at: motion.com
                        + motion.rotation * (v.before.pose.inverse() * l.at - motion.local_com),
                    ..*l
                })
                .collect();
            v.loads_out = joint_loads(&motion, &v.parts, &applied, k_ground);

            // Gauges and breakage: no joint breaks while gravity eases in.
            let settled = v.gravity_scale(dt) >= 1.0;
            let (mut gauges, mut over, mut crashed, mut impact_speeds) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for l in &v.loads_out {
                let p = &mut v.parts[l.part];
                let Some(j) = &p.joint else { continue };
                let raw = gauge(l, j);
                p.shown.0 += (raw.0 - p.shown.0) * k_shown;
                p.shown.1 += (raw.1 - p.shown.1) * k_shown;
                p.held.0 += (raw.0 - p.held.0) * k_held;
                p.held.1 += (raw.1 - p.held.1) * k_held;
                gauges.push(JointGauge {
                    part: l.part,
                    force: p.shown.0 as f32,
                    torque: p.shown.1 as f32,
                });
                if settled && !p.broken && p.held.0.max(p.held.1) > 1.0 {
                    over.push((l.part, p.held.0.max(p.held.1)));
                }
            }
            let broken = progressive(&v.parts, &over);
            for (i, _) in &over {
                let p = &mut v.parts[*i];
                if broken.contains(i) {
                    p.broken = true;
                } else {
                    // Left for the next step's load to decide: it breaks
                    // then only if that load alone is still over strength.
                    p.held = (p.held.0.min(1.0), p.held.1.min(1.0));
                }
            }
            for (&(vid, i), &speed) in impacts.range((id, 0)..=(id, usize::MAX)) {
                debug_assert_eq!(vid, id);
                let p = &mut v.parts[i];
                if !p.crashed && speed > p.spec.crash_tolerance_m_s {
                    p.crashed = true;
                    crashed.push(i);
                    impact_speeds.push(speed);
                }
            }

            v.fresh = false;
            v.age += 1;
            report.vessels.push(VesselReport {
                handle: VesselHandle(id),
                touching: v
                    .touching
                    .iter()
                    .enumerate()
                    .filter(|(_, &t)| t)
                    .map(|(i, _)| i)
                    .collect(),
                on_ground: v.grounded,
                cut,
                joints: gauges,
                broken,
                crashed,
                impact_speeds,
                gravity_force: v.gravity_force,
                contact_force,
                contact_torque,
            });
        }
        report
    }

    /// Every contact point of the pairs Rapier solved in the step, each with
    /// the normal into the vessel's part, and whether it touches (within
    /// `TOUCH_M`) after the step.
    fn touches(&self) -> Vec<Touch> {
        let mut out = Vec::new();
        let vessel_of = |c: ColliderHandle| {
            let co = self.rapier.colliders.get(c)?;
            let data = co.user_data;
            Some((data, *co.position(), co.parent()))
        };
        for pair in self.rapier.narrow_phase.contact_pairs() {
            if !pair.has_any_active_contact() {
                continue;
            }
            let (Some(c1), Some(c2)) = (vessel_of(pair.collider1), vessel_of(pair.collider2))
            else {
                continue;
            };
            let other = |(data, _, body): (u128, Pose, Option<RigidBodyHandle>)| {
                if data & VESSEL_BIT != 0 {
                    Other::Vessel((data >> 32) as u32)
                } else {
                    Other::Body(body)
                }
            };
            for (me, them, first) in [(c1, c2, true), (c2, c1, false)] {
                let (data, pose, _) = me;
                if data & VESSEL_BIT == 0 {
                    continue;
                }
                let (vessel, part) = ((data >> 32) as u32, data as u32 as usize);
                for m in pair.manifolds() {
                    for pt in &m.points {
                        let (depth, impulse) = (-pt.dist, pt.data.impulse);
                        let (local, normal) = if first {
                            (pt.local_p1, -m.data.normal)
                        } else {
                            (pt.local_p2, m.data.normal)
                        };
                        out.push(Touch {
                            vessel,
                            part,
                            contact: Contact {
                                point: pose * local,
                                normal,
                            },
                            other: other(them),
                            touching: pt.dist <= TOUCH_M,
                            depth,
                            impulse,
                        });
                    }
                }
            }
        }
        out
    }

    /// Every joint's load in the last step (one per part with a joint, in
    /// part order), unsmoothed. None for a handle not in this world.
    pub fn joint_loads(&self, h: VesselHandle) -> Vec<JointLoad> {
        self.vessels
            .get(&h.0)
            .map_or_else(Vec::new, |v| v.loads_out.clone())
    }

    /// Every contact point of the pairs Rapier solved for the vessel in
    /// the last step, as it left them; empty for a handle not in this
    /// world.
    pub fn contacts(&self, h: VesselHandle) -> Vec<ContactPoint> {
        if !self.vessels.contains_key(&h.0) {
            return Vec::new();
        }
        self.touches()
            .into_iter()
            .filter(|t| t.vessel == h.0)
            .map(|t| ContactPoint {
                part: t.part,
                point: t.contact.point,
                normal: t.contact.normal,
                depth_m: t.depth,
                impulse_n_s: t.impulse,
            })
            .collect()
    }

    /// Every joint's strength (one per part with a joint, in part order)
    /// and its load smoothed for breaking, as shares of it; empty for a
    /// handle not in this world.
    pub fn joint_strengths(&self, h: VesselHandle) -> Vec<JointStrength> {
        let Some(v) = self.vessels.get(&h.0) else {
            return Vec::new();
        };
        v.parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let j = p.joint.as_ref()?;
                Some(JointStrength {
                    part: i,
                    force_n: j.f_break,
                    torque_n_m: j.t_break,
                    held: p.held,
                })
            })
            .collect()
    }

    fn vessel(&self, h: VesselHandle) -> &Vessel {
        self.vessels.get(&h.0).expect("a vessel of this world")
    }

    fn vessel_mut(&mut self, h: VesselHandle) -> &mut Vessel {
        self.vessels.get_mut(&h.0).expect("a vessel of this world")
    }
}

/// Progressive failure: of the joints `over` their strength (part, held
/// share), the ones that break in this step. One load solution can
/// overload a whole chain that the first break would unload (a column
/// pulled at its foot is overloaded at every joint, by the mass above
/// each), so along each path to the root only the most overloaded joint
/// breaks, the one nearer the load (farther from the root) on a tie, and
/// the next step's load, on the vessel as it then is, decides the rest.
/// Joints on separate paths (two radial stacks) break in the same step.
fn progressive(parts: &[Part], over: &[(usize, f64)]) -> Vec<usize> {
    let parent = |i: usize| parts[i].spec.parent.filter(|&p| p < i);
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(p) = parent(i) {
            d += 1;
            i = p;
        }
        d
    };
    let above = |mut i: usize, a: usize| {
        while let Some(p) = parent(i) {
            if p == a {
                return true;
            }
            i = p;
        }
        false
    };
    over.iter()
        .filter(|&&(j, share)| {
            over.iter().all(|&(k, other)| {
                if k == j || !(above(j, k) || above(k, j)) {
                    return true;
                }
                share > other || (share == other && depth(j) > depth(k))
            })
        })
        .map(|&(j, _)| j)
        .collect()
}

/// The contact filter: vessels kept apart do not collide; everything else
/// is solved as it would be with no filter (the only bodies that could be
/// filtered by default, two that are not dynamic, have no vessel collider
/// and are never asked about).
struct KeepApart<'a>(&'a BTreeMap<PairKey, Apart>);

impl PhysicsHooks for KeepApart<'_> {
    fn filter_contact_pair(&self, c: &PairFilterContext) -> Option<SolverFlags> {
        let (x, y) = (raw(c.collider1), raw(c.collider2));
        if self.0.contains_key(&(x.min(y), x.max(y))) {
            return None;
        }
        Some(SolverFlags::COMPUTE_RIGID_IMPULSES)
    }
}

/// Two colliders, lower raw handle first.
type PairKey = ((u32, u32), (u32, u32));

fn raw(c: ColliderHandle) -> (u32, u32) {
    c.into_raw_parts()
}

/// A collider pair kept apart: the vessels of its two colliders (in key
/// order), the shallowest it has overlapped since the split, m, and the
/// step it ends by.
struct Apart {
    vessels: (u32, u32),
    depth: f64,
    until: u64,
}

/// A collider pair kept apart (design §5.5), as [`World::kept_pairs`]
/// gives it: the two vessels, each collider's place among its body's
/// colliders, the shallowest the pair has overlapped since the split, m,
/// and the steps left before it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeptPair {
    pub vessels: (VesselHandle, VesselHandle),
    pub colliders: (u32, u32),
    pub depth: f64,
    pub steps_left: u64,
}

/// The longest a pair of a split's pieces is kept apart, s.
pub const KEEP_APART_S: f64 = 2.0;
/// A pair kept apart that moves this much deeper into each other than it
/// has been is colliding: it is let go, m.
pub const KEEP_APART_DEEPER_M: f64 = 0.005;

/// One contact point of a vessel's part.
struct Touch {
    vessel: u32,
    part: usize,
    contact: Contact,
    other: Other,
    touching: bool,
    /// How deep the shapes overlap, m (negative: apart), and the normal
    /// impulse Rapier applied at the point over the step, N·s.
    depth: f64,
    impulse: f64,
}

/// What a part touches.
enum Other {
    Vessel(u32),
    Body(Option<RigidBodyHandle>),
}
