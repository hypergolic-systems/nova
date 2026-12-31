//! One planet's physics: Rapier's sets, the vessels in them, and the
//! ground, which turns with the planet.

use crate::contact::{Ground, VesselGround, FRICTION};
use crate::ground::{GroundMesh as Mesh, Hull};
use crate::leg::Leg;
use crate::loads::{gauge, joint_loads, Contact, Inertial, Motion};
use crate::vessel::{hull_shapes, Before, LegBody, LegShape, Part, Vessel};
use crate::*;
use rapier3d_f64::prelude::*;
use rapier3d_f64::pipeline::SubstepBody;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// Restitution of every collider, as of the ground: none.
const RESTITUTION: f64 = 0.0;
/// A contact point counts as touching within this distance, m: of another
/// vessel (Rapier holds two bodies up to so far apart), and of the ground.
const TOUCH_M: f64 = 0.01;
const TOUCH_GROUND_M: f64 = 1e-4;
/// `user_data` of a vessel's collider: this bit, the vessel's handle and
/// the part's index.
const VESSEL_BIT: u128 = 1 << 64;

pub struct World {
    params: Params,
    rapier: PhysicsWorld,
    vessels: BTreeMap<u32, Vessel>,
    next_vessel: u32,
    /// The planet's rotation at the start of the next step (body-fixed to
    /// inertial axes) and its angular velocity through it.
    rotation: Q,
    spin: V3,
    /// Terrain and scenery, body-fixed axes.
    ground: BTreeMap<u64, GroundMesh>,
    /// Pairs of colliders of two vessels that do not collide with each
    /// other: the overlapping hulls of pieces of one split
    /// ([`World::keep_apart`]).
    apart: BTreeMap<PairKey, Apart>,
    /// Steps taken by this world.
    steps: u64,
}

/// A piece of the ground as the physics takes it, in body-fixed axes: made
/// apart from any [`World`] (its search tree and its edges are most of the
/// work, and may be done on another thread) and put into one by
/// [`World::add_ground`]. A clone shares it. `None` from either way of
/// making one: nothing to stand on (no triangle with an area, an index out
/// of range, a vertex that is not a number).
#[derive(Clone)]
pub struct GroundMesh(Arc<Mesh>);

impl GroundMesh {
    /// Scenery. Its winding is not read: a closed surface is a solid, an
    /// open one a sheet met from either side.
    pub fn scenery(vertices: &[V3], triangles: &[[u32; 3]]) -> Option<GroundMesh> {
        GroundMesh::of(vertices, triangles, false, &[])
    }

    /// Terrain: a surface that faces away from the body's centre whatever
    /// its winding.
    pub fn terrain(vertices: &[V3], triangles: &[[u32; 3]]) -> Option<GroundMesh> {
        GroundMesh::of(vertices, triangles, true, &[])
    }

    /// Terrain with a cave under some of it: `rock_m` thick under each
    /// vertex before there is air, infinite where there is none. What is
    /// under more than half of that is in the cave and not in the ground:
    /// the cave's roof, given as scenery, keeps it there.
    pub fn terrain_over_air(vertices: &[V3], triangles: &[[u32; 3]], rock_m: &[f64]) -> Option<GroundMesh> {
        GroundMesh::of(vertices, triangles, true, rock_m)
    }

    fn of(vertices: &[V3], triangles: &[[u32; 3]], terrain: bool, rock_m: &[f64]) -> Option<GroundMesh> {
        if vertices.iter().any(|v| !v.is_finite()) || triangles.iter().flatten().any(|&i| i as usize >= vertices.len()) {
            return None;
        }
        Mesh::new(vertices, triangles, terrain, rock_m).map(|m| GroundMesh(Arc::new(m)))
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
        World {
            params,
            rapier,
            vessels: BTreeMap::new(),
            next_vessel: 1,
            rotation: Q::IDENTITY,
            spin: V3::ZERO,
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
        let mut hulls = Vec::new();
        for ((i, spec), joint) in parts.into_iter().enumerate().zip(joints) {
            let shapes = hull_shapes(&spec.hulls);
            let unit = shapes
                .iter()
                .map(|s| s.mass_properties(1.0))
                .reduce(|a, b| a + b);
            let pose = Pose::from_parts(spec.pose.0, spec.pose.1);
            let mine: Vec<Hull> = shapes
                .iter()
                .filter_map(|s| s.as_convex_polyhedron())
                .map(|h| Hull::new(i, h, &pose))
                .collect();
            let hull_root = mine.iter().flat_map(|h| h.points.iter().copied()).collect();
            hulls.extend(mine);
            for shape in shapes {
                self.rapier.insert_collider(vessel_collider(shape, pose, id, i), Some(body));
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
                pressed: false,
                foot_pressed: false,
                foot_down: false,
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
            hulls,
            ground: VesselGround::default(),
            legs: Vec::new(),
            leaning: false,
            age: 0,
            on_ground,
            fresh: true,
            touching: vec![false; n],
            grounded: false,
            against: BTreeSet::new(),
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

    /// Gives a vessel just added its landing legs, `(part, leg)`: at most
    /// one a part. Its root's motion stays; for a vessel that carries on
    /// ([`World::add_vessel_carried`]) `carried` is given again. A leg of a
    /// part the vessel lacks is ignored. Panics on a handle not in this
    /// world.
    pub fn fit_legs(&mut self, h: VesselHandle, legs: Vec<(usize, LegSpec)>, carried: Option<&Carried>) {
        let state = self.state(h);
        let v = self.vessels.get_mut(&h.0).expect("a vessel of this world");
        for (part, spec) in legs {
            let Some(p) = v.parts.get(part) else { continue };
            let pose = Pose::from_parts(p.spec.pose.0, p.spec.pose.1);
            let mine = |c: &ColliderHandle| self.rapier.colliders[*c].user_data as u32 as usize == part;
            let folded = LegShape {
                hulls: v.hulls.iter().enumerate().filter(|(_, h)| h.part == part).map(|(i, _)| i).collect(),
                colliders: self.rapier.bodies[v.body].colliders().iter().copied().filter(mine).collect(),
                unit: p.unit,
                root: p.hull_root.clone(),
            };
            let leg = Leg::new(part, spec, p.spec.pose);
            let index = v.ground.legs.len();
            let mut out = LegShape::default();
            let mut strut = Vec::new();
            let housing = hull_shapes(&leg.spec.housing).into_iter().map(|s| (s, false));
            let struts = hull_shapes(std::slice::from_ref(&leg.spec.strut)).into_iter().map(|s| (s, true));
            for (shape, slides) in housing.chain(struts) {
                let mp = shape.mass_properties(1.0);
                out.unit = Some(out.unit.map_or(mp, |u| u + mp));
                if let Some(poly) = shape.as_convex_polyhedron() {
                    let mut hull = Hull::new(part, poly, &pose);
                    hull.leg = slides.then_some(index);
                    out.root.extend(hull.points.iter().copied());
                    out.hulls.push(v.hulls.len());
                    v.hulls.push(hull);
                }
                let c = self.rapier.insert_collider(vessel_collider(shape, pose, h.0, part), Some(v.body));
                out.colliders.push(c);
                if slides {
                    strut.push(c);
                }
            }
            v.legs.push(LegBody { shapes: [folded, out], strut, pose, drawn: V3::ZERO });
            v.ground.legs.push(leg);
            v.show_leg(index, &mut self.rapier.colliders);
        }
        self.update_mass(h);
        let b = &mut self.rapier.bodies[self.vessels[&h.0].body];
        let com = b.center_of_mass();
        b.set_linvel(carried.map_or(state.velocity + state.angular_velocity.cross(com - state.position), |c| c.com_velocity), true);
        b.set_angvel(state.angular_velocity, true);
    }

    /// What the legs' motors do in the next step. A leg whose foot has not
    /// the room to swing out ([`LegDrive::give_m`]) stays folded; its
    /// [`LegReport`] says so. A vessel touching nothing keeps its centre of
    /// mass, its momentum and its angular momentum as a leg swings; one that
    /// stands on something keeps its place.
    pub fn drive_legs(&mut self, h: VesselHandle, drives: &[LegDrive]) {
        let Some(v) = self.vessels.get_mut(&h.0) else { return };
        let mut swung = false;
        for d in drives {
            let Some(i) = v.ground.legs.iter().position(|l| l.part == d.part) else { continue };
            let leg = &mut v.ground.legs[i];
            (leg.short, leg.rate) = (d.short_m, d.rate_m_s);
            if leg.out == d.out {
                if !leg.out {
                    leg.up = leg.short;
                } else {
                    leg.up = leg.up.max(leg.short);
                }
                continue;
            }
            leg.up = d.short_m;
            if d.out {
                // How far in its foot is at once, for the ground under it.
                let pose = self.rapier.bodies[v.body].position();
                let back = self.rotation.inverse();
                let top = leg.foot + leg.axis * (d.short_m + leg.spec.travel_m);
                let length = leg.spec.travel_m;
                let (from, down) = (back * (pose * top), back * (pose.rotation * -leg.axis));
                let room = self.ground.values().filter_map(|m| m.0.cast(from, down, length)).min_by(f64::total_cmp).unwrap_or(length);
                let pressed = (length - room).max(0.0);
                if pressed > d.give_m.min(length) {
                    continue;
                }
                leg.up += pressed;
            }
            leg.out = d.out;
            v.show_leg(i, &mut self.rapier.colliders);
            swung = true;
        }
        if !swung {
            return;
        }
        let standing = v.touching.iter().any(|&t| t);
        let b = &self.rapier.bodies[v.body];
        let (com, velocity, spin) = (b.center_of_mass(), b.linvel(), b.angvel());
        let turning = b.mass_properties().effective_angular_inertia() * spin;
        let (body, at) = (v.body, b.translation());
        self.update_mass(h);
        let b = &mut self.rapier.bodies[body];
        if standing {
            b.set_linvel(velocity + spin.cross(b.center_of_mass() - com), true);
        } else {
            b.set_translation(at + com - b.center_of_mass(), true);
            b.set_linvel(velocity, true);
            let (rot, inverse) = (*b.rotation(), b.mass_properties().local_mprops.reconstruct_inverse_inertia_matrix());
            b.set_angvel(rot * (inverse * (rot.inverse() * turning)), true);
        }
    }

    /// Every leg after the last step, in the order they were given; empty
    /// for a handle not in this world.
    pub fn legs(&self, h: VesselHandle) -> Vec<LegReport> {
        let Some(v) = self.vessels.get(&h.0) else { return Vec::new() };
        let rotation = *self.rapier.bodies[v.body].rotation();
        v.ground
            .legs
            .iter()
            .map(|l| LegReport {
                part: l.part,
                out: l.out,
                up_m: l.up,
                load_n: l.load_n(self.params.dt),
                down: v.parts[l.part].foot_down,
                force: rotation * l.impulse / self.params.dt,
            })
            .collect()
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

    /// Move the vessel by `by` as it is, its motion and what it is kept
    /// apart from unchanged. Before a step only.
    pub fn shift(&mut self, h: VesselHandle, by: V3) {
        let Some(v) = self.vessels.get_mut(&h.0) else { return };
        // Its loads are not read across the move.
        v.fresh = true;
        let b = &mut self.rapier.bodies[v.body];
        let pose = Pose::from_parts(b.translation() + by, *b.rotation());
        b.set_position(pose, true);
        let colliders = b.colliders().to_vec();
        for c in colliders {
            if let Some(c) = self.rapier.colliders.get_mut(c) {
                if let Some(local) = c.position_wrt_parent().copied() {
                    c.set_position(pose * local);
                }
            }
        }
    }

    /// Whether `a` and `b` have hulls no further apart than `within`, m, or
    /// would come to if `a` moved by `by` past `b`.
    pub fn meet(&self, a: VesselHandle, b: VesselHandle, by: V3, within: f64) -> bool {
        use rapier3d_f64::parry::query::{self, ShapeCastOptions};
        let (Some(va), Some(vb)) = (self.vessels.get(&a.0), self.vessels.get(&b.0)) else { return false };
        // Each where it is on its body now: a leg's shape as it stands, its
        // strut where the last step left it (Rapier puts a collider that has
        // moved on its body in its place in the next).
        let shapes = |v: &Vessel| -> Vec<(Pose, &dyn Shape)> {
            let b = &self.rapier.bodies[v.body];
            let mine = b.colliders().iter().filter_map(|&c| self.rapier.colliders.get(c)).filter(|c| c.is_enabled());
            mine.map(|c| (c.position_wrt_parent().map_or(*c.position(), |&local| *b.position() * local), c.shape())).collect()
        };
        let others = shapes(vb);
        let options = ShapeCastOptions { max_time_of_impact: 1.0, target_distance: within, ..Default::default() };
        shapes(va).into_iter().any(|(at, x)| {
            let near = x.compute_aabb(&at).loosened(within);
            let near = near.merged(&Aabb::new(near.mins + by, near.maxs + by));
            others.iter().filter(|(to, y)| near.intersects(&y.compute_aabb(to))).any(|&(to, y)| {
                query::distance(&at, x, &to, y).is_ok_and(|d| d.distance <= within)
                    || (by != V3::ZERO && matches!(query::cast_shapes(&at, by, x, &to, V3::ZERO, y, options), Ok(Some(_))))
            })
        })
    }

    /// The planet's rotation now (body-fixed to inertial axes) and its
    /// angular velocity: the ground is put there and turns at that rate
    /// through the next step.
    pub fn set_planet_rotation(&mut self, rotation: Q, angular_velocity: V3) {
        self.rotation = rotation;
        self.spin = angular_velocity;
    }

    /// Static scenery as a triangle mesh in body-fixed axes
    /// ([`GroundMesh::scenery`]). A mesh of nothing to stand on is not
    /// added. An `id` already in use is replaced.
    pub fn add_scenery(&mut self, id: u64, vertices: Vec<V3>, triangles: Vec<[u32; 3]>) {
        self.replace_ground(id, GroundMesh::scenery(&vertices, &triangles));
    }

    /// A piece of terrain (one of a body's PQS quads, design §5.8) as a
    /// triangle mesh in body-fixed axes ([`GroundMesh::terrain`]). A mesh of
    /// nothing to stand on is not added, and an `id` already in use is
    /// replaced, as scenery's.
    pub fn add_terrain(&mut self, id: u64, vertices: Vec<V3>, triangles: Vec<[u32; 3]>) {
        self.replace_ground(id, GroundMesh::terrain(&vertices, &triangles));
    }

    /// A mesh made ahead, put on the ground: it is shared, not copied. An
    /// `id` already in use is replaced.
    pub fn add_ground(&mut self, id: u64, mesh: &GroundMesh) {
        self.replace_ground(id, Some(mesh.clone()));
    }

    fn replace_ground(&mut self, id: u64, mesh: Option<GroundMesh>) {
        match mesh {
            Some(mesh) => self.ground.insert(id, mesh),
            None => self.ground.remove(&id),
        };
    }

    /// Where a ray from `from` along the unit `direction`, both in the
    /// planet's body-fixed axes, first meets the ground or scenery, as the
    /// distance along it, within `max_m`. `None`: nothing there.
    pub fn cast_ground(&self, from: V3, direction: V3, max_m: f64) -> Option<f64> {
        if !(from.is_finite() && direction.is_finite() && max_m > 0.0) {
            return None;
        }
        self.ground.values().filter_map(|m| m.0.cast(from, direction, max_m)).min_by(f64::total_cmp)
    }

    pub fn remove_ground(&mut self, id: u64) {
        self.ground.remove(&id);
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
            v.gravity_force = V3::ZERO;
            v.before = Before {
                linvel: b.linvel(),
                angvel: b.angvel(),
                dv: V3::ZERO,
                dw: V3::ZERO,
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

        // The contacts with the ground are Nova's (`contact`), solved in
        // each of Rapier's substeps; Rapier's are those between vessels.
        let ground = Ground { rotation: self.rotation, spin: self.spin, meshes: self.ground.values().map(|m| &*m.0).collect(), rocking: self.params.rocking_damping };
        let mut standing = BTreeMap::new();
        for v in self.vessels.values_mut() {
            let last = std::mem::take(&mut v.ground);
            let (push, mut legs) = (last.push, last.legs);
            legs.iter_mut().for_each(Leg::begin_step);
            let b = &self.rapier.bodies[v.body];
            let com = b.mass_properties().local_mprops.local_com;
            v.ground = VesselGround::new(&v.hulls, &ground, b.position(), com, (b.linvel(), b.angvel()), (v.before.dv, v.before.dw), dt, legs);
            if !v.ground.is_empty() {
                if v.leaning {
                    v.ground.push = push;
                }
                standing.insert(raw_body(v.body), Mutex::new((&mut v.ground, v.hulls.as_slice())));
            }
        }
        let hooks = Hooks { apart: &self.apart, ground: &ground, standing };
        self.rapier.step_with_events(&hooks, &());
        drop(hooks);
        let turned = Q::from_scaled_axis(self.spin * dt) * self.rotation;
        let substeps = self.params.solver_iterations.max(1);
        for v in self.vessels.values_mut() {
            if v.ground.is_empty() {
                v.ground.legs.iter_mut().for_each(|l| l.relax(dt / substeps as f64, substeps));
            }
            v.ground.finish(&v.hulls, &ground, turned, self.rapier.bodies[v.body].position(), TOUCH_GROUND_M);
            (0..v.legs.len()).for_each(|i| v.slide_leg(i, &mut self.rapier.colliders));
        }
        let spin = self.spin;
        // Until it is told otherwise the planet stays where it is now.
        self.rotation = turned;
        self.spin = V3::ZERO;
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
        // (A part stopped from another vessel by Rapier is stopped from its
        // prediction distance: by the step's end it may have bounced clear
        // of touching.)
        let mut impacts: BTreeMap<(u32, usize), f64> = BTreeMap::new();
        for t in touches.iter().filter(|t| t.pressed || t.struck) {
            let Some(v) = self.vessels.get(&t.vessel) else {
                continue;
            };
            // A leg that stands on its foot has not struck with the rest of it.
            if v.parts.get(t.part).is_none_or(|p| if t.leg.is_some() { p.foot_pressed } else { p.pressed }) {
                continue;
            }
            // The contact is where the step left it, the motion from before
            // the step: the velocity is of the point of the body that is
            // now there, where it was then. (On Kerbin's turning ground a
            // body moves 3.5 m in a step: taken at its new place, a body
            // turning at 3 rad/s closes 10 m/s too fast or too slow.)
            let at = |v: &Vessel| {
                let b = &self.rapier.bodies[v.body];
                let on_body = b.position().inverse() * t.contact.point;
                let arm = on_body - b.mass_properties().local_mprops.local_com;
                v.before.linvel + v.before.angvel.cross(v.before.pose.rotation * arm)
            };
            let mine = at(v);
            let theirs = match t.other {
                Other::Vessel(o) => self.vessels.get(&o).map_or(V3::ZERO, at),
                Other::Ground => spin.cross(t.contact.point),
            };
            let mut speed = (-(mine - theirs).dot(t.contact.normal)).max(0.0);
            if let Some(l) = t.leg {
                // Along its axis a leg gives way: what strikes it is what
                // comes across it.
                let along = (self.rapier.bodies[v.body].rotation() * v.ground.legs[l].axis).dot(t.contact.normal);
                speed *= (1.0 - along * along).max(0.0).sqrt();
            }
            // What struck and pushed nothing has struck only if it is
            // destroyed by it: else it is on the ground as if it had not.
            if !t.pressed && !v.parts[t.part].crashes_at(speed) {
                continue;
            }
            let e = impacts.entry((t.vessel, t.part)).or_insert(0.0);
            *e = e.max(speed);
        }
        let given_way = self.crush(&impacts, &touches, spin);
        for v in self.vessels.values_mut() {
            v.leaning = false;
            v.grounded = false;
            v.against.clear();
            for p in &mut v.parts {
                p.contacts.clear();
                p.solved.clear();
                p.pressed = false;
                p.foot_pressed = false;
                p.foot_down = false;
            }
            v.ground.legs.iter_mut().for_each(|l| l.held = false);
        }
        for t in touches.into_iter().filter(|t| t.touching || t.pressed || t.impulse > 0.0) {
            let Some(v) = self.vessels.get_mut(&t.vessel) else { continue };
            v.grounded |= t.touching && matches!(t.other, Other::Ground);
            if let Other::Vessel(o) = t.other {
                v.leaning = true;
                if t.touching {
                    v.against.insert(o);
                }
                v.ground.legs.iter_mut().filter(|l| l.part == t.part).for_each(|l| l.held = true);
            }
            if let Some(p) = v.parts.get_mut(t.part) {
                if t.leg.is_some() {
                    // What it bears is known (`Leg::impulse`).
                    p.foot_pressed |= t.pressed;
                    p.foot_down |= t.touching;
                    continue;
                }
                p.solved.push(t.contact);
                p.pressed |= t.pressed;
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
                *t = !p.contacts.is_empty() || p.foot_down;
            }
            let b = &mut self.rapier.bodies[v.body];
            if !v.touching.iter().any(|&t| t) && !v.parts.iter().any(|p| p.pressed || p.foot_pressed) && v.gravity != V3::ZERO {
                // The rest of velocity Verlet (above): Rapier moved the body
                // (n+1)/(2n)·g·dt² for gravity, Verlet ½·g·dt². Only in free
                // flight all the step; in contact the ground holds the
                // position (a craft it let go of within the step would be
                // lifted, and given energy, for the part it stood).
                let shift = -v.gravity * (dt * dt / (2.0 * n));
                b.set_translation(b.translation() + shift, true);
            }
            // What the ground did through the legs is no jolt, and known.
            let on_legs = v.leg_loads(b, dt);
            let (legs_dv, legs_dw) = change_of_motion(b, &on_legs, dt);
            let jump_v = (b.linvel() - v.before.linvel - v.before.dv - legs_dv).length();
            let jump_w = (b.angvel() - v.before.angvel - v.before.dw - legs_dw).length();
            let cut = v.fresh || jump_v > CUT_DV_M_S || jump_w > CUT_DW_RAD_S;
            // What the step's contacts did to the body: its change of
            // motion beyond what the known forces make (Rapier keeps the
            // normal impulses it applied, not the friction).
            let (contact_force, contact_torque) = if v.parts.iter().any(|p| !p.solved.is_empty() || p.pressed || p.foot_pressed) {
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
                .chain(on_legs)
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
                if p.crashes_at(speed) {
                    p.crashed = true;
                    crashed.push(i);
                    impact_speeds.push(speed);
                }
            }
            // A leg pressed through its stop is destroyed.
            for l in v.ground.legs.iter().filter(|l| l.through()) {
                let p = &mut v.parts[l.part];
                if !p.crashed {
                    p.crashed = true;
                    crashed.push(l.part);
                    impact_speeds.push(impacts.get(&(id, l.part)).copied().unwrap_or(0.0));
                }
            }

            // What stood under it gave way: whatever of it meets the ground
            // or another vessel from here strikes at the speed it has left,
            // though it was against it in this step.
            if given_way.contains(&id) {
                for p in &mut v.parts {
                    (p.pressed, p.foot_pressed) = (false, false);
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
                against: v.against.iter().map(|&o| VesselHandle(o)).collect(),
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

    /// A part destroyed by its impact stops its vessel only as far as it
    /// could: by the energy its own mass has at its crash tolerance. The
    /// step just taken has stopped the vessel whole (nothing in it gave
    /// way); where parts are destroyed and that took more energy than they
    /// had to give, every contact impulse of the step is cut down, all by
    /// one share, to what they had. Vessels against each other are taken
    /// together, so that what each gives the other stays equal.
    ///
    /// What the legs that still stand gave through their struts in the step
    /// (LEG-9, LEG-14) is theirs, and not of this: their suspension passes
    /// on what it bears and no more, whatever crumples beside it. It is a
    /// known force on the motion, as gravity is. A leg destroyed by its
    /// strike is a part like any other, and what it bore is cut down with
    /// the rest.
    ///
    /// Between the motion with no contact and the one with all of it, the
    /// energy falls all the way (the contacts only take it out), so there is
    /// one such share, a crash never adds energy, and no point closes faster
    /// than it would have with nothing in its way.
    ///
    /// Returns the vessels whose contacts were cut down.
    fn crush(&mut self, impacts: &BTreeMap<(u32, usize), f64>, touches: &[Touch], spin: V3) -> BTreeSet<u32> {
        let mut given: BTreeMap<u32, f64> = BTreeMap::new();
        for (&(vessel, part), &speed) in impacts {
            let p = &self.vessels[&vessel].parts[part];
            if p.crashes_at(speed) {
                *given.entry(vessel).or_default() += 0.5 * p.spec.mass_kg.max(0.0) * p.spec.crash_tolerance_m_s.max(0.0).powi(2);
            }
        }
        let wrecked = |v: &Vessel, id: u32, part: usize| impacts.get(&(id, part)).is_some_and(|&speed| v.parts[part].crashes_at(speed));
        let mut cut = BTreeSet::new();
        while let Some((&first, _)) = given.first_key_value() {
            let mut group = BTreeSet::from([first]);
            loop {
                let n = group.len();
                for t in touches {
                    if let Other::Vessel(o) = t.other {
                        if group.contains(&t.vessel) || group.contains(&o) {
                            group.extend([t.vessel, o]);
                        }
                    }
                }
                if group.len() == n {
                    break;
                }
            }
            let budget: f64 = group.iter().filter_map(|v| given.remove(v)).sum();
            // Each vessel's motion had it met nothing, and what its contacts
            // changed of it; and the energy they took, about the ground:
            // `a` − `b` of all of them, `a`·s − `b`·s² of a share s.
            let (mut a, mut b) = (0.0, 0.0);
            let mut motions = Vec::with_capacity(group.len());
            for &id in &group {
                let v = &self.vessels[&id];
                let body = &self.rapier.bodies[v.body];
                let inertia = body.mass_properties().local_mprops.reconstruct_inertia_matrix();
                let inverse = body.mass_properties().local_mprops.reconstruct_inverse_inertia_matrix();
                let (was, now) = (v.before.pose.rotation, *body.rotation());
                let about = |q: Q, m: &Matrix, w: V3| q * (*m * (q.inverse() * w));
                let free = (
                    v.before.linvel + v.before.dv,
                    about(now, &inverse, about(was, &inertia, v.before.angvel + v.before.dw)),
                );
                let mut stand = v.leg_loads(body, self.params.dt);
                stand.retain(|l| !wrecked(v, id, l.part));
                let legs = change_of_motion(body, &stand, self.params.dt);
                let free = (free.0 + legs.0, free.1 + legs.1);
                let change = (body.linvel() - free.0, body.angvel() - free.1);
                let over = (free.0 - spin.cross(body.center_of_mass()), free.1 - spin);
                let turned = about(now, &inertia, change.1);
                a -= body.mass() * over.0.dot(change.0) + over.1.dot(turned);
                b += 0.5 * (body.mass() * change.0.length_squared() + change.1.dot(turned));
                motions.push((id, free, change));
            }
            if !(a - b > budget) {
                continue;
            }
            let share = 2.0 * budget / (a + (a * a - 4.0 * b * budget).max(0.0).sqrt());
            if !share.is_finite() {
                continue;
            }
            for (id, free, change) in motions {
                let v = self.vessels.get_mut(&id).expect("in the group");
                let body = &mut self.rapier.bodies[v.body];
                body.set_linvel(free.0 + change.0 * share, true);
                body.set_angvel(free.1 + change.1 * share, true);
                let standing: Vec<bool> = v.ground.legs.iter().map(|l| !wrecked(v, id, l.part)).collect();
                for (l, _) in v.ground.legs.iter_mut().zip(&standing).filter(|(_, &stands)| !stands) {
                    (l.impulse, l.moment) = (l.impulse * share, l.moment * share);
                }
                for t in v.ground.touched.iter_mut().filter(|t| !t.leg.is_some_and(|l| standing[l])) {
                    t.impulse *= share;
                }
            }
            cut.append(&mut group);
        }
        cut
    }

    /// Every contact point solved in the step, with the ground and between
    /// vessels, each with the normal into the vessel's part, and whether it
    /// touches (within `TOUCH_M`, `TOUCH_GROUND_M`) after the step.
    fn touches(&self) -> Vec<Touch> {
        let mut out = Vec::new();
        for (&vessel, v) in &self.vessels {
            let pose = self.rapier.bodies[v.body].position();
            out.extend(v.ground.touched.iter().map(|t| Touch {
                vessel,
                part: t.part,
                contact: Contact { point: pose * t.body, normal: t.normal },
                other: Other::Ground,
                touching: t.near,
                pressed: t.pressed,
                struck: t.struck,
                leg: t.leg,
                depth: -t.gap,
                impulse: t.impulse,
            }));
        }
        let vessel_of = |c: ColliderHandle| {
            let co = self.rapier.colliders.get(c)?;
            Some((((co.user_data >> 32) as u32, co.user_data as u32 as usize), *co.position()))
        };
        for pair in self.rapier.narrow_phase.contact_pairs() {
            if !pair.has_any_active_contact() {
                continue;
            }
            let (Some(c1), Some(c2)) = (vessel_of(pair.collider1), vessel_of(pair.collider2))
            else {
                continue;
            };
            for (me, them, first) in [(c1, c2, true), (c2, c1, false)] {
                let ((vessel, part), pose) = me;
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
                            other: Other::Vessel(them.0 .0),
                            touching: pt.dist <= TOUCH_M,
                            pressed: true,
                            struck: true,
                            leg: None,
                            depth: -pt.dist,
                            impulse: pt.data.impulse,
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

    /// Every point the vessel was on the ground or against another vessel at
    /// in the last step, as the step left them; empty for a handle not in this
    /// world.
    pub fn contacts(&self, h: VesselHandle) -> Vec<ContactPoint> {
        if !self.vessels.contains_key(&h.0) {
            return Vec::new();
        }
        self.touches()
            .into_iter()
            .filter(|t| t.vessel == h.0 && (t.touching || t.pressed))
            .map(|t| ContactPoint {
                part: t.part,
                point: t.contact.point,
                normal: t.contact.normal,
                depth_m: t.depth,
                impulse_n_s: t.impulse,
            })
            .collect()
    }

    /// How hard the vessel's contacts with the ground were to solve in the
    /// last step: the most iterations one solve took, and how many solves
    /// ran into their bound. Zeros for a handle not in this world.
    pub fn contact_effort(&self, h: VesselHandle) -> (usize, usize) {
        self.vessels.get(&h.0).map_or((0, 0), |v| (v.ground.iterations, v.ground.unconverged))
    }

    /// How much of the ground the last step examined for the vessel's
    /// contacts: triangles and pairs of features, each time one was looked
    /// at. The work, whatever the machine. 0 for a handle not in this world.
    pub fn contact_work(&self, h: VesselHandle) -> usize {
        self.vessels.get(&h.0).map_or(0, |v| v.ground.looked())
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

/// A hull of part `part` of vessel `id`, for contacts with other vessels.
fn vessel_collider(shape: SharedShape, pose: Pose, id: u32, part: usize) -> ColliderBuilder {
    ColliderBuilder::new(shape)
        .position(pose)
        // Mass is the vessel's, set on the body.
        .mass_properties(MassProperties::default())
        .friction(FRICTION)
        .restitution(RESTITUTION)
        .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS)
        .user_data(VESSEL_BIT | (id as u128) << 32 | part as u128)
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

/// What Rapier asks of Nova in a step: which vessels' colliders collide
/// (all but those kept apart), and each vessel's contacts with the ground.
struct Hooks<'a> {
    apart: &'a BTreeMap<PairKey, Apart>,
    ground: &'a Ground<'a>,
    /// By body: the vessels near the ground.
    standing: BTreeMap<(u32, u32), Mutex<(&'a mut VesselGround, &'a [Hull])>>,
}

impl PhysicsHooks for Hooks<'_> {
    fn filter_contact_pair(&self, c: &PairFilterContext) -> Option<SolverFlags> {
        let (x, y) = (raw(c.collider1), raw(c.collider2));
        if self.apart.contains_key(&(x.min(y), x.max(y))) {
            return None;
        }
        Some(SolverFlags::COMPUTE_RIGID_IMPULSES)
    }

    fn solves_bodies(&self) -> bool {
        !self.standing.is_empty()
    }

    fn solve_body(&self, body: &mut SubstepBody) {
        if let Some(v) = self.standing.get(&raw_body(body.handle)) {
            let mut v = v.lock().unwrap_or_else(|e| e.into_inner());
            let (contacts, hulls) = &mut *v;
            contacts.solve(body, hulls, self.ground);
        }
    }
}

/// Two colliders, lower raw handle first.
type PairKey = ((u32, u32), (u32, u32));

fn raw(c: ColliderHandle) -> (u32, u32) {
    c.into_raw_parts()
}

fn raw_body(b: RigidBodyHandle) -> (u32, u32) {
    b.into_raw_parts()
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
    /// It was pushed there in the step (rather than only near, or about to
    /// strike and stopped with what did).
    pressed: bool,
    /// It struck there, though none of what stopped it may have come out
    /// at this point.
    struck: bool,
    /// It is on the strut of a leg that slides (`VesselGround::legs`).
    leg: Option<usize>,
    /// How deep the shapes overlap, m (negative: apart), and the normal
    /// impulse applied at the point over the step, N·s.
    depth: f64,
    impulse: f64,
}

/// What a part touches.
enum Other {
    Vessel(u32),
    Ground,
}

/// What `loads` on the body `b` over a step of `dt` change of its velocity
/// and its rate.
fn change_of_motion(b: &RigidBody, loads: &[PartLoad], dt: f64) -> (V3, V3) {
    if loads.is_empty() {
        return (V3::ZERO, V3::ZERO);
    }
    let (com, rot, own) = (b.center_of_mass(), *b.rotation(), b.mass_properties().local_mprops);
    let force = loads.iter().map(|l| l.force).sum::<V3>();
    let torque = loads.iter().map(|l| (l.at - com).cross(l.force) + l.torque).sum::<V3>();
    (force * (dt * own.inv_mass), rot * (own.reconstruct_inverse_inertia_matrix() * (rot.inverse() * torque)) * dt)
}
