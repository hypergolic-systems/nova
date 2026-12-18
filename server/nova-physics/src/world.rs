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
    /// Pairs of vessels (lower handle first) that do not collide with each
    /// other: pieces of one split, while their colliders' bounds still
    /// overlap ([`World::keep_apart`]).
    apart: std::collections::BTreeSet<(u32, u32)>,
}

impl World {
    pub fn new(params: Params) -> World {
        let mut rapier = PhysicsWorld::new();
        rapier.gravity = V3::ZERO;
        rapier.integration_parameters.dt = params.dt;
        rapier.integration_parameters.num_solver_iterations = params.solver_iterations;
        // Rapier clamps every body to 400 m/s by default; orbits are faster.
        rapier.integration_parameters.normalized_max_linear_velocity = f64::MAX;
        // The planet's centre is its centre of mass (its colliders carry
        // none), so its surface moves at ω × r.
        let planet = rapier.insert_body(RigidBodyBuilder::kinematic_position_based());
        World {
            params,
            rapier,
            vessels: BTreeMap::new(),
            next_vessel: 1,
            planet,
            ground: BTreeMap::new(),
            apart: std::collections::BTreeSet::new(),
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
            before: Before::default(),
            loads: Vec::new(),
            gravity: V3::ZERO,
            last_gravity: None,
            prev_gravity: None,
            verlet_dv: V3::ZERO,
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
        self.apart.retain(|&(a, b)| a != h.0 && b != h.0);
    }

    /// `a` and `b` are pieces of one split (design §5.5): built where their
    /// parts were in the one rigid body, their colliders may overlap where
    /// the parts' hulls did, which was never a collision. They do not
    /// collide with each other until their colliders' bounds no longer
    /// overlap; from then on they are two vessels like any others.
    pub fn keep_apart(&mut self, a: VesselHandle, b: VesselHandle) {
        if a != b && self.vessels.contains_key(&a.0) && self.vessels.contains_key(&b.0) {
            self.apart.insert((a.0.min(b.0), a.0.max(b.0)));
        }
    }

    /// The vessels `h` is kept apart from, in handle order.
    pub fn kept_apart_from(&self, h: VesselHandle) -> Vec<VesselHandle> {
        self.apart
            .iter()
            .filter_map(|&(a, b)| {
                if a == h.0 {
                    Some(VesselHandle(b))
                } else if b == h.0 {
                    Some(VesselHandle(a))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Whether any collider of `a` has bounds overlapping any of `b`'s.
    fn bounds_overlap(&self, a: u32, b: u32) -> bool {
        let bounds = |id: u32| -> Vec<Aabb> {
            self.vessels.get(&id).map_or_else(Vec::new, |v| {
                self.rapier.bodies[v.body]
                    .colliders()
                    .iter()
                    .filter_map(|c| self.rapier.colliders.get(*c))
                    .map(|c| c.compute_aabb())
                    .collect()
            })
        };
        let (ba, bb) = (bounds(a), bounds(b));
        ba.iter().any(|x| bb.iter().any(|y| x.intersects(y)))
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
    /// (development and tests: a joint made to break). A handle, part or
    /// factor that is not one changes nothing.
    pub fn scale_joint_strength(&mut self, h: VesselHandle, part: usize, factor: f64) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let Some(j) = self
            .vessels
            .get_mut(&h.0)
            .and_then(|v| v.parts.get_mut(part))
            .and_then(|p| p.joint.as_mut())
        else {
            return;
        };
        j.f_break *= factor;
        j.t_break *= factor;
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

    /// Static scenery as a triangle mesh in body-fixed axes. A mesh Rapier
    /// cannot take (no triangles, an index out of range) is not added. An
    /// `id` already in use is replaced.
    pub fn add_scenery(&mut self, id: u64, vertices: Vec<V3>, triangles: Vec<[u32; 3]>) {
        self.remove_ground(id);
        if triangles
            .iter()
            .flatten()
            .any(|&i| i as usize >= vertices.len())
        {
            return;
        }
        if vertices.is_empty() || vertices.iter().any(|v| !v.is_finite()) {
            return;
        }
        // The mesh is held about its own centre, not the planet's: its
        // vertices stay small numbers, and Rapier's bound on how far a
        // contact pair moved (relative rotation times the shapes' extent
        // from their origins) is not multiplied by the planet's radius,
        // which made every resting contact on it a full update each step.
        let centre = vertices.iter().copied().sum::<V3>() / vertices.len() as f64;
        let local = vertices.into_iter().map(|v| v - centre).collect();
        let Ok(builder) = ColliderBuilder::trimesh(local, triangles) else {
            return;
        };
        self.insert_ground(id, builder.position(Pose::from_translation(centre)));
    }

    /// Terrain as a grid of heights: `nx` by `nz` points `spacing_m` apart,
    /// `heights[iz * nx + ix]` along the local +Y of `origin_body_fixed`,
    /// whose position is the grid's (0, 0) corner and whose +X and +Z the
    /// grid's. A grid with fewer than 2 points a side, or heights that do
    /// not fill it, is not added.
    pub fn add_heightfield(
        &mut self,
        id: u64,
        origin_body_fixed: (V3, Q),
        heights: Vec<f64>,
        nx: usize,
        nz: usize,
        spacing_m: f64,
    ) {
        self.remove_ground(id);
        if nx < 2
            || nz < 2
            || heights.len() != nx * nz
            || spacing_m.is_nan()
            || spacing_m <= 0.0
            || heights.iter().any(|h| !h.is_finite())
        {
            return;
        }
        // Parry's grid: rows along z, columns along x, column-major,
        // centred on its origin.
        let mut data = vec![0.0; nx * nz];
        for iz in 0..nz {
            for ix in 0..nx {
                data[iz + ix * nz] = heights[iz * nx + ix];
            }
        }
        let (wx, wz) = ((nx - 1) as f64 * spacing_m, (nz - 1) as f64 * spacing_m);
        let centre = Pose::from_parts(origin_body_fixed.0, origin_body_fixed.1)
            * Pose::from_translation(V3::new(wx / 2.0, 0.0, wz / 2.0));
        let shape = SharedShape::heightfield(parry_array(nz, nx, data), V3::new(wx, 1.0, wz));
        self.insert_ground(id, ColliderBuilder::new(shape).position(centre));
    }

    pub fn remove_ground(&mut self, id: u64) {
        if let Some(c) = self.ground.remove(&id) {
            self.rapier.remove_collider(c);
        }
    }

    fn insert_ground(&mut self, id: u64, builder: ColliderBuilder) {
        let c = self.rapier.insert_collider(
            builder
                .mass_properties(MassProperties::default())
                .friction(FRICTION)
                .restitution(RESTITUTION),
            Some(self.planet),
        );
        self.ground.insert(id, c);
    }

    /// One step of `dt`: each vessel's loads and gravity applied, then
    /// Rapier's, then every joint's load, the gauges, what broke and what
    /// crashed. Inputs naming a vessel not in the world, or a part a vessel
    /// lacks, are ignored.
    pub fn step(&mut self, inputs: &[VesselInput]) -> StepReport {
        let dt = self.params.dt;
        for v in self.vessels.values_mut() {
            let b = &mut self.rapier.bodies[v.body];
            b.reset_forces(true);
            b.reset_torques(true);
            v.loads.clear();
            v.prev_gravity = v.last_gravity.take();
            v.gravity = V3::ZERO;
            v.verlet_dv = V3::ZERO;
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
        let apart: Vec<(u32, u32)> = self.apart.iter().copied().collect();
        for (a, b) in apart {
            if !self.bounds_overlap(a, b) {
                self.apart.remove(&(a, b));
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
            let at = |b: &Before, x: V3| b.linvel + b.angvel.cross(x - b.com);
            let mine = at(&v.before, t.contact.point);
            let theirs = match t.other {
                Other::Vessel(o) => self
                    .vessels
                    .get(&o)
                    .map_or(V3::ZERO, |o| at(&o.before, t.contact.point)),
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
        for t in touches {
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
            let (mut gauges, mut over, mut crashed) = (Vec::new(), Vec::new(), Vec::new());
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
                cut,
                joints: gauges,
                broken,
                crashed,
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

fn parry_array(
    nrows: usize,
    ncols: usize,
    data: Vec<f64>,
) -> rapier3d_f64::parry::utils::Array2<f64> {
    rapier3d_f64::parry::utils::Array2::new(nrows, ncols, data)
}

/// The contact filter: vessels kept apart do not collide; everything else
/// is solved as it would be with no filter (the only bodies that could be
/// filtered by default, two that are not dynamic, have no vessel collider
/// and are never asked about).
struct KeepApart<'a>(&'a std::collections::BTreeSet<(u32, u32)>);

impl PhysicsHooks for KeepApart<'_> {
    fn filter_contact_pair(&self, c: &PairFilterContext) -> Option<SolverFlags> {
        let vessel = |h: ColliderHandle| {
            c.colliders
                .get(h)
                .map(|co| co.user_data)
                .filter(|d| d & VESSEL_BIT != 0)
                .map(|d| (d >> 32) as u32)
        };
        if let (Some(a), Some(b)) = (vessel(c.collider1), vessel(c.collider2)) {
            if self.0.contains(&(a.min(b), a.max(b))) {
                return None;
            }
        }
        Some(SolverFlags::COMPUTE_RIGID_IMPULSES)
    }
}

/// One contact point of a vessel's part.
struct Touch {
    vessel: u32,
    part: usize,
    contact: Contact,
    other: Other,
    touching: bool,
}

/// What a part touches.
enum Other {
    Vessel(u32),
    Body(Option<RigidBodyHandle>),
}
