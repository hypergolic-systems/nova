//! The air and the aerodynamic models as the server hands them out
//! (specs/design/aero.md; `specs/architecture.md` D29).
//!
//! Each body's atmosphere is Nova's (`data/Bodies`, [`crate::defs`]),
//! evaluated by the server alone (D29); KSP has no air. [`air`] is the one
//! way the server and the tests turn an atmosphere into the evaluator's
//! air.
//!
//! Each materialised vessel's model is built here from the world
//! ([`vessel_shape`], [`AeroModels`]), and the editor's from its document
//! ([`doc_shape`]); one adapter for both, so that the editor sees what
//! flight does (AERO-15).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use nova_aero::build::{build_keeping, build_on, AeroPart, Alone, VesselShape, WingPlanform};
use nova_aero::eval::Air;
use nova_aero::geometry::{PartShape, Pose};
use nova_aero::curve::{MachCurve, MACH_KNOTS};
use nova_aero::frame::V3;
use nova_aero::model::{BodyCoeffs, Canopy, Model, PartModel, WingCoeffs};
use nova_aero::stability::{analyse, Analysis, Condition, MassPoint};
use nova_proto::control as cp;
use nova_proto::debug as dp;
use nova_proto::topics as tp;
use nova_sim::Atmosphere;

use crate::catalog::{Catalog, PartDef, Placement};
use crate::craft::CraftDoc;
use crate::meshes::ShapeKey;
use crate::pool::Pool;
use crate::world::{quat_unit, Part, PartId, Vessel, VesselId, World};

/// The air at an altitude above the body's radius (AERO-2): density, speed
/// of sound and temperature from the atmosphere, and its gas's ratio of
/// specific heats. Every field is 0 with no atmosphere (Decision 5: no
/// force); at or above the top, or at an altitude that is not a number,
/// the atmosphere's own figures are 0 and only the gas's ratio is kept.
pub fn air(atmosphere: Option<&Atmosphere>, altitude_m: f64) -> Air {
    match atmosphere {
        None => Air { density_kg_m3: 0.0, speed_of_sound_m_s: 0.0, temperature_k: 0.0, adiabatic_index: 0.0 },
        Some(a) => Air {
            density_kg_m3: a.density_kg_m3(altitude_m),
            speed_of_sound_m_s: a.speed_of_sound_m_s(altitude_m),
            temperature_k: a.temperature_k(altitude_m),
            adiabatic_index: a.adiabatic_index,
        },
    }
}

/// A vessel's velocity through its body's air, in the body's inertial
/// frame: the air turns with the body about +Z ([`crate::world::spin`])
/// and there is no wind (AERO-2), so it is `velocity − ω × position`.
pub fn air_velocity(body: &nova_sim::Body, k: &crate::world::Kinematics) -> [f64; 3] {
    let omega = crate::world::spin(body);
    let p = k.position;
    [k.velocity[0] + omega * p[1], k.velocity[1] - omega * p[0], k.velocity[2]]
}

/// The air at `k`'s position and the Mach number of its motion through
/// it: (density kg/m³, Mach), both 0 above the atmosphere or on a body with
/// none. For the viewer's effects (`VesselMotion.air_density`, `mach`).
pub fn ambient(body: &nova_sim::Body, k: &crate::world::Kinematics) -> (f64, f64) {
    let p = k.position;
    let air = air(body.atmosphere.as_ref(), (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - body.radius);
    let density = if air.density_kg_m3.is_finite() && air.density_kg_m3 > 0.0 { air.density_kg_m3 } else { 0.0 };
    if density == 0.0 || !(air.speed_of_sound_m_s > 0.0) {
        return (density, 0.0);
    }
    let w = air_velocity(body, k);
    let mach = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt() / air.speed_of_sound_m_s;
    (density, if mach.is_finite() { mach } else { 0.0 })
}

/// Whether `model` is of `v`'s parts, in its order: a vessel whose model is
/// of other parts (a break-up not yet rebuilt) is not flown on it here.
pub fn model_is_of(model: &Model, v: &Vessel) -> bool {
    model.parts.iter().map(|p| p.id).eq(v.parts.iter().map(|p| p.id))
}

/// A vector of the root's protocol axes in KSP's (the model's frame, its
/// first part's rest axes, which are the root's: [`vessel_shape`]): a
/// polar vector or a point is `(x, z, y)`; the swap is a reflection, so an
/// axial one (an angular velocity, a moment) is `−(x, z, y)`. Each is its
/// own inverse.
fn polar_swap(v: [f64; 3]) -> [f64; 3] {
    [v[0], v[2], v[1]]
}

fn axial_swap(v: [f64; 3]) -> [f64; 3] {
    [-v[0], -v[2], -v[1]]
}

/// The aerodynamic moment the attitude prediction steps and SAS takes out
/// (architecture §5.1, D27; control.md CTL-10), N m in root protocol axes,
/// as a function of the vessel's state and the centre of mass it is taken
/// about: `air_velocity` is the vessel's velocity through the air and the
/// state's angular velocity is inertial, both turned into the root's axes
/// by the state's rotation; the centre of mass is in root protocol axes
/// ([`crate::attitude::mass::MassProps::com`]);
/// `exhaust` and `chutes` by part id, as [`nova_aero::eval::evaluate`]
/// takes them. Steady: a wing's stall hysteresis is KSP's to keep, and a
/// prediction over a few steps does not need it. A moment that is not
/// numbers is none. `model` must be of the vessel's parts
/// ([`model_is_of`]).
pub fn prediction_torque<'a>(
    model: &'a Model,
    air: Air,
    air_velocity: [f64; 3],
    exhaust: BTreeMap<u32, f64>,
    chutes: BTreeMap<u32, f64>,
) -> impl Fn(&crate::attitude::sas::State, [f64; 3]) -> [f64; 3] + 'a {
    move |s, com| {
        let com = polar_swap(com);
        let back = crate::world::quat_conj(quat_unit(s.rotation));
        let velocity = polar_swap(crate::world::quat_rotate(back, air_velocity));
        let spin = axial_swap(crate::world::quat_rotate(back, s.angular_velocity));
        let mut states = BTreeMap::new();
        let (_, moment) = nova_aero::eval::evaluate(model, &air, velocity, spin, com, &exhaust, &chutes, &mut states, true);
        let moment = axial_swap(moment);
        if moment.iter().all(|m| m.is_finite()) {
            moment
        } else {
            [0.0; 3]
        }
    }
}

// ---------------------------------------------------------------------------
// Models on the debug channel (`AeroModel`, AeroModelOf), for a peer that
// evaluates them independently of the server's physics.
// ---------------------------------------------------------------------------

fn v3_to_proto(v: V3) -> Option<cp::Vec3d> {
    Some(cp::Vec3d { x: v[0], y: v[1], z: v[2] })
}

fn curve_to_proto(c: &MachCurve) -> Vec<f64> {
    c.0.to_vec()
}

fn body_to_proto(b: &BodyCoeffs) -> dp::BodyAero {
    dp::BodyAero {
        axis: v3_to_proto(b.axis),
        flat_normal: v3_to_proto(b.flat_normal),
        flatness: b.flatness,
        reference_length_m: b.reference_length_m,
        skin_m2: curve_to_proto(&b.skin_m2),
        axial_forward_m2: curve_to_proto(&b.axial_forward_m2),
        axial_backward_m2: curve_to_proto(&b.axial_backward_m2),
        base_m2: curve_to_proto(&b.base_m2),
        axial_point: v3_to_proto(b.axial_point),
        potential_forward_m2: b.potential_forward_m2,
        potential_forward_point: v3_to_proto(b.potential_forward_point),
        potential_backward_m2: b.potential_backward_m2,
        potential_backward_point: v3_to_proto(b.potential_backward_point),
        crossflow_m2: b.crossflow_m2,
        crossflow_point: v3_to_proto(b.crossflow_point),
        crossflow_diameter_m: b.crossflow_diameter_m,
        moment_forward_m3: curve_to_proto(&b.moment_forward_m3),
        moment_backward_m3: curve_to_proto(&b.moment_backward_m3),
        roll_damping_m: b.roll_damping_m,
    }
}

fn wing_to_proto(w: &WingCoeffs) -> dp::WingAero {
    dp::WingAero {
        normal: v3_to_proto(w.normal),
        chord: v3_to_proto(w.chord),
        span: v3_to_proto(w.span),
        area_m2: w.area_m2,
        mac_m: w.mac_m,
        aspect_ratio: w.aspect_ratio,
        downwash_factor: w.downwash_factor,
        exposure: w.exposure,
        lift_slope_per_rad: curve_to_proto(&w.lift_slope_per_rad),
        stall_angle_rad: curve_to_proto(&w.stall_angle_rad),
        wave_drag: curve_to_proto(&w.wave_drag),
        induced_factor: curve_to_proto(&w.induced_factor),
        ac_subsonic: v3_to_proto(w.ac_subsonic),
        ac_supersonic: v3_to_proto(w.ac_supersonic),
        k_le: curve_to_proto(&w.k_le),
    }
}

/// A vessel's model as the control channel carries it (`AeroModel`): every
/// vector in the parts' own axes, unswapped (Decision 7), each part with
/// its rest pose; the area distribution, which is the editor's, is not
/// sent. Takes the vessel, not only its id, for what the model is flown
/// with beside it.
pub fn model_to_proto(v: &Vessel, serial: u64, model: &Model) -> dp::AeroModel {
    dp::AeroModel {
        vessel: v.id,
        serial,
        reference_length_m: model.reference_length_m,
        parts: model
            .parts
            .iter()
            .zip(&model.poses)
            .map(|(p, pose)| {
                let [x, y, z, w] = pose.rotation;
                dp::PartAero {
                    part: p.id,
                    body: Some(body_to_proto(&p.body)),
                    alone: Some(body_to_proto(&p.alone)),
                    wing: p.wing.as_ref().map(wing_to_proto),
                    canopy: p.canopy.as_ref().map(|c| dp::Canopy {
                        area_m2: c.area_m2,
                        drag_coefficient: c.drag_coefficient,
                        point: v3_to_proto(c.point),
                        // Its strength, which the client checks (AERO-17).
                        max_deploy_q_pa: v
                            .part(p.id)
                            .and_then(|part| part.def())
                            .and_then(|d| d.parachute.as_ref())
                            .and_then(|c| c.max_deploy_q_pa)
                            .unwrap_or(0.0),
                    }),
                    exposed_faces_m2: p.exposed_faces_m2.to_vec(),
                    wetted_m2: p.wetted_m2,
                    shielded: p.shielded,
                    position: v3_to_proto(pose.position),
                    rotation: Some(cp::Quatd { x, y, z, w }),
                }
            })
            .collect(),
        axis: v3_to_proto(model.axis),
        nose_m: model.nose_m,
        span_m: model.span_m,
        unshaped: model.unshaped.clone(),
    }
}

fn finite(x: f64) -> Option<f64> {
    x.is_finite().then_some(x)
}

fn v3_from_proto(v: &Option<cp::Vec3d>) -> Option<V3> {
    let v = v.as_ref()?;
    Some([finite(v.x)?, finite(v.y)?, finite(v.z)?])
}

fn curve_from_values(c: &[f64]) -> Option<MachCurve> {
    let values: [f64; MACH_KNOTS.len()] = c.try_into().ok()?;
    values.iter().all(|x| x.is_finite()).then_some(MachCurve(values))
}

fn body_from_proto(b: &Option<dp::BodyAero>) -> Option<BodyCoeffs> {
    let b = b.as_ref()?;
    Some(BodyCoeffs {
        axis: v3_from_proto(&b.axis)?,
        flat_normal: v3_from_proto(&b.flat_normal)?,
        flatness: finite(b.flatness)?,
        reference_length_m: finite(b.reference_length_m)?,
        skin_m2: curve_from_values(&b.skin_m2)?,
        axial_forward_m2: curve_from_values(&b.axial_forward_m2)?,
        axial_backward_m2: curve_from_values(&b.axial_backward_m2)?,
        base_m2: curve_from_values(&b.base_m2)?,
        axial_point: v3_from_proto(&b.axial_point)?,
        potential_forward_m2: finite(b.potential_forward_m2)?,
        potential_forward_point: v3_from_proto(&b.potential_forward_point)?,
        potential_backward_m2: finite(b.potential_backward_m2)?,
        potential_backward_point: v3_from_proto(&b.potential_backward_point)?,
        crossflow_m2: finite(b.crossflow_m2)?,
        crossflow_point: v3_from_proto(&b.crossflow_point)?,
        crossflow_diameter_m: finite(b.crossflow_diameter_m)?,
        moment_forward_m3: curve_from_values(&b.moment_forward_m3)?,
        moment_backward_m3: curve_from_values(&b.moment_backward_m3)?,
        roll_damping_m: finite(b.roll_damping_m)?,
    })
}

fn wing_from_proto(w: &dp::WingAero) -> Option<WingCoeffs> {
    Some(WingCoeffs {
        normal: v3_from_proto(&w.normal)?,
        chord: v3_from_proto(&w.chord)?,
        span: v3_from_proto(&w.span)?,
        area_m2: finite(w.area_m2)?,
        mac_m: finite(w.mac_m)?,
        aspect_ratio: finite(w.aspect_ratio)?,
        downwash_factor: finite(w.downwash_factor)?,
        exposure: finite(w.exposure)?,
        lift_slope_per_rad: curve_from_values(&w.lift_slope_per_rad)?,
        stall_angle_rad: curve_from_values(&w.stall_angle_rad)?,
        wave_drag: curve_from_values(&w.wave_drag)?,
        induced_factor: curve_from_values(&w.induced_factor)?,
        k_le: curve_from_values(&w.k_le)?,
        ac_subsonic: v3_from_proto(&w.ac_subsonic)?,
        ac_supersonic: v3_from_proto(&w.ac_supersonic)?,
    })
}

/// How far a rest pose's rotation may be from unit length (the server
/// sends it normalised in f64).
const UNIT_TOLERANCE: f64 = 1e-6;

/// A model from the control channel, as [`model_to_proto`] made it (with
/// no area distribution); `None` for anything a model cannot be: a curve
/// of other than one value per Mach knot, `exposed_faces_m2` of neither
/// none nor six values, a rotation that is missing, not finite or not of
/// unit length, a missing coefficient or any number that is not finite.
/// Never panics, whatever the message holds.
pub fn model_from_proto(p: &dp::AeroModel) -> Option<Model> {
    let mut parts = Vec::with_capacity(p.parts.len());
    let mut poses = Vec::with_capacity(p.parts.len());
    for part in &p.parts {
        let exposed_faces_m2 = match part.exposed_faces_m2.len() {
            0 => [0.0; 6],
            6 => {
                let faces: [f64; 6] = part.exposed_faces_m2.as_slice().try_into().ok()?;
                if !faces.iter().all(|x| x.is_finite()) {
                    return None;
                }
                faces
            }
            _ => return None,
        };
        let q = part.rotation.as_ref()?;
        let rotation = [finite(q.x)?, finite(q.y)?, finite(q.z)?, finite(q.w)?];
        let length = rotation.iter().map(|x| x * x).sum::<f64>().sqrt();
        if (length - 1.0).abs() > UNIT_TOLERANCE {
            return None;
        }
        poses.push(Pose { position: v3_from_proto(&part.position)?, rotation });
        parts.push(PartModel {
            id: part.part,
            body: body_from_proto(&part.body)?,
            alone: body_from_proto(&part.alone)?,
            wing: match &part.wing {
                None => None,
                Some(w) => Some(wing_from_proto(w)?),
            },
            canopy: match &part.canopy {
                None => None,
                Some(c) => Some(Canopy {
                    area_m2: finite(c.area_m2)?,
                    drag_coefficient: finite(c.drag_coefficient)?,
                    point: v3_from_proto(&c.point)?,
                }),
            },
            exposed_faces_m2,
            wetted_m2: finite(part.wetted_m2)?,
            shielded: part.shielded,
        });
    }
    Some(Model {
        reference_length_m: finite(p.reference_length_m)?,
        axis: v3_from_proto(&p.axis)?,
        nose_m: finite(p.nose_m)?,
        span_m: finite(p.span_m)?,
        parts,
        poses,
        area: Vec::new(),
        unshaped: p.unshaped.clone(),
    })
}

// ---------------------------------------------------------------------------
// Models: the world and the editor's document as the build sees them, and
// each materialised vessel's model, built on the worker pool.
// ---------------------------------------------------------------------------

/// A part by itself is the same for every part of one definition in one
/// shape state (`nova_aero::build::alone` depends on the shape only): the
/// definition's name and the state.
type AloneKey = (String, ShapeKey);

/// A part's rest pose in its craft's frame, as `nova_aero` takes it: KSP's
/// part axes, not swapped (Decision 7). The identity rotation where the
/// craft gave none or a zero quaternion.
fn rest_pose(p: &Placement) -> Pose {
    let position = p.org_pos.as_ref().map_or([0.0; 3], |v| [v.x as f64, v.y as f64, v.z as f64]);
    let rotation = match &p.org_rot {
        Some(q) if [q.x, q.y, q.z, q.w].iter().any(|x| *x != 0.0) => quat_unit([q.x as f64, q.y as f64, q.z as f64, q.w as f64]),
        _ => [0.0, 0.0, 0.0, 1.0],
    };
    Pose { position, rotation }
}

/// The shape state a part last settled in (Decision 12): `Fixed` for a part
/// with no deploy animation; else `Extended` once a move out has ended, and
/// `Folded` until then. A move under way keeps the state it started from
/// (`Deploy::start` keeps the start in `position.value` until
/// `Deploy::settle`), so a panel unfolding is still `Folded`.
pub fn shape_key(p: &Part) -> ShapeKey {
    if let Some(leg) = &p.leg {
        return if leg.settled_out { ShapeKey::Extended } else { ShapeKey::Folded };
    }
    match p.deploy_ramp() {
        None => ShapeKey::Fixed,
        Some(d) if d.position.value >= 1.0 => ShapeKey::Extended,
        Some(_) => ShapeKey::Folded,
    }
}

/// The state a part of the document flies in when launched: folded, if it
/// unfolds at all, but a landing leg the craft has out (EDIT-38).
/// `World::launch_craft` folds exactly the parts
/// [`PartDef::deployable`] names (POW-12, THERM-3, COMM-3), so the editor
/// sees the shape flight starts with (AERO-15).
fn doc_shape_key(def: &PartDef, legs_extended: bool) -> ShapeKey {
    if def.leg.is_some() && legs_extended {
        ShapeKey::Extended
    } else if def.deployable() {
        ShapeKey::Folded
    } else {
        ShapeKey::Fixed
    }
}

fn wing_of(def: &PartDef) -> Option<WingPlanform> {
    let w = def.wing.as_ref()?;
    Some(WingPlanform {
        span_m: w.span_m,
        root_chord_m: w.root_chord_m,
        tip_chord_m: w.tip_chord_m,
        sweep_deg: w.sweep_deg,
        incidence_deg: w.incidence_deg,
        root_offset_m: w.root_offset_m,
        // Decision 9: the prefab's surface node points along −X.
        mirrored: def.surface_node.as_ref().is_some_and(|n| n.orientation[0] < 0.0),
    })
}

/// A parachute's canopy at the part's origin, fully deployed (Decision 14:
/// how much of it is out is the part's output, not the model's).
fn canopy_of(def: &PartDef) -> Option<Canopy> {
    let c = def.parachute.as_ref()?;
    Some(Canopy { area_m2: c.canopy_area_m2, drag_coefficient: c.drag_coefficient, point: [0.0; 3] })
}

/// One part as the build sees it, and the key its `alone` is cached by
/// (`None` for a part whose shape is not the catalogue's).
struct Taken {
    part: AeroPart,
    alone: Option<AloneKey>,
}

/// One part of a craft, wherever it comes from: its id and parent, its
/// definition, its pose relative to the craft's first part, and its shape.
fn take(id: PartId, parent: PartId, def: Option<&PartDef>, pose: Pose, shape: Option<(Arc<PartShape>, Option<AloneKey>)>) -> Taken {
    let (shape, alone) = match shape {
        Some((s, key)) if !s.is_empty() => (Some(s), key),
        _ => (None, None),
    };
    Taken {
        part: AeroPart {
            id,
            parent,
            pose,
            shape,
            wing: def.and_then(wing_of),
            canopy: def.and_then(canopy_of),
        },
        alone,
    }
}

fn vessel_parts(v: &Vessel) -> (VesselShape, Vec<Option<AloneKey>>) {
    let origin = v.parts.first().map_or(Pose::IDENTITY, |p| rest_pose(&p.placement)).inverse();
    let taken: Vec<Taken> = v
        .parts
        .iter()
        .map(|p| {
            let def = p.def();
            // A procedural part never flies (a Payload is replaced at
            // launch and an adapter left out: payloads.md), and a vessel's
            // part keeps no dimensions: it has no shape here.
            let shape = def.filter(|d| d.shape.is_none()).and_then(|d| {
                let key = shape_key(p);
                d.shape(key).map(|s| (s.clone(), Some((d.name.clone(), key))))
            });
            take(p.id, p.parent, def, origin.then(&rest_pose(&p.placement)), shape)
        })
        .collect();
    let (parts, keys) = taken.into_iter().map(|t| (t.part, t.alone)).unzip();
    (VesselShape { parts, controlled: crate::catalog::has_command_part(v.parts.iter().map(|p| p.def())) }, keys)
}

/// A vessel as the build sees it: each part at its rest pose relative to
/// the first part, in its shape state ([`shape_key`]); wings from
/// `[wing]`, canopies from `[parachute]`; the voxel budget of a vessel
/// that can be controlled if it can.
pub fn vessel_shape(v: &Vessel) -> VesselShape {
    vessel_parts(v).0
}

/// The editor's document as the build sees it, as [`vessel_shape`] sees
/// the vessel it launches (AERO-15): the craft's parts (loose ones left
/// out, and a Payload Adapter, which a payload craft goes up without:
/// [`crate::compose::is_adapter`]), relative to the first, each in the
/// state it is launched in; a procedural part's shape from its configured
/// dimensions ([`crate::shape::aero_mesh`]). An adapter at the root hands
/// it to the part it holds, as the launch re-roots the craft there. A
/// document with no craft part has no part and no command part.
pub fn doc_shape(doc: &CraftDoc) -> VesselShape {
    let adapter = |p: &crate::craft::DocPart| p.def.as_deref().is_some_and(crate::compose::is_adapter);
    let adapters: BTreeMap<PartId, PartId> = doc.parts.iter().filter(|p| !p.loose && adapter(p)).map(|p| (p.id, p.parent)).collect();
    let craft: Vec<&crate::craft::DocPart> = doc.parts.iter().filter(|p| !p.loose && !adapter(p)).collect();
    let origin = craft.first().map_or(Pose::IDENTITY, |p| rest_pose(&p.placement)).inverse();
    let parts = craft
        .iter()
        .map(|p| {
            let def = p.def.as_deref();
            let shape = def.and_then(|d| match &d.shape {
                Some(procedural) => Some((Arc::new(crate::shape::aero_mesh(procedural, &p.config.shape)), None)),
                None => d.shape(doc_shape_key(d, p.config.legs_extended)).map(|s| (s.clone(), None)),
            });
            let parent = adapters.get(&p.parent).copied().unwrap_or(p.parent);
            take(p.id, parent, def, origin.then(&rest_pose(&p.placement)), shape).part
        })
        .collect();
    let controlled = crate::catalog::has_command_part(craft.iter().map(|p| p.def.as_deref()));
    VesselShape { parts, controlled }
}

/// What a vessel's model was built from (Decision 11): its structure, and
/// the state each part that changes shape last settled in. A model is
/// rebuilt when this changes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AeroKey {
    pub revision: u64,
    pub states: Vec<(PartId, ShapeKey)>,
}

pub fn aero_key(v: &Vessel) -> AeroKey {
    AeroKey {
        revision: v.revision,
        states: v.parts.iter().filter(|p| p.deploy_ramp().is_some()).map(|p| (p.id, shape_key(p))).collect(),
    }
}

/// A vessel's model at most this often, seconds of UT (Decision 11: FAR's
/// 80 physics ticks).
pub const REBUILD_INTERVAL_S: f64 = 1.6;

#[derive(Debug)]
struct Built {
    key: AeroKey,
    ut: f64,
    serial: u64,
    model: Arc<Model>,
    /// Taken from the models kept by what they were built from, not built.
    kept: bool,
}

/// The aerodynamic model of every materialised vessel (AERO-3, AERO-4),
/// derived from the world and never saved: built on the worker pool when a
/// vessel's [`AeroKey`] changes, at most once per [`REBUILD_INTERVAL_S`].
/// Each part's `alone` coefficients are kept across rebuilds, by
/// definition and shape state, while the catalogue's shape stays the same;
/// and the last [`KEPT_MODELS`] models by everything they were built from,
/// across replaced worlds, so a quickload or revert builds nothing it has
/// built before.
#[derive(Debug, Default)]
pub struct AeroModels {
    built: BTreeMap<VesselId, Built>,
    alone: BTreeMap<AloneKey, (Arc<PartShape>, Alone)>,
    /// Models by what they were built from, [`KEPT_MODELS`] at most, kept
    /// across a replaced world: a quickload or revert finds every vessel's
    /// model here, and so does a vessel that comes back into physics range
    /// or a craft launched again.
    kept: BTreeMap<BuildInput, Kept>,
    /// Counts the models taken from or put into `kept`, so that the one
    /// used longest ago goes first.
    uses: u64,
    /// The serial of the last model built; every build gets the next.
    serial: u64,
}

/// How many models [`AeroModels`] keeps by what they were built from.
pub const KEPT_MODELS: usize = 32;

/// Everything a model build reads ([`nova_aero::build::build_with`] is a
/// function of it alone), exactly: numbers by their bits, a part's mesh by
/// the address of the catalogue's `Arc` (held in [`Kept`], so it cannot be
/// reused by another mesh while the key exists).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BuildInput {
    controlled: bool,
    parts: Vec<PartInput>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct PartInput {
    id: u32,
    parent: u32,
    pose: [u64; 7],
    shape: Option<usize>,
    /// Span, root and tip chords, sweep, incidence, root offset; mirrored.
    wing: Option<([u64; 8], bool)>,
    /// Area, drag coefficient, point.
    canopy: Option<[u64; 5]>,
}

fn bits<const N: usize>(xs: [f64; N]) -> [u64; N] {
    xs.map(f64::to_bits)
}

fn build_input(shape: &VesselShape) -> BuildInput {
    BuildInput {
        controlled: shape.controlled,
        parts: shape
            .parts
            .iter()
            .map(|p| {
                let [x, y, z] = p.pose.position;
                let [qx, qy, qz, qw] = p.pose.rotation;
                PartInput {
                    id: p.id,
                    parent: p.parent,
                    pose: bits([x, y, z, qx, qy, qz, qw]),
                    shape: p.shape.as_ref().map(|s| Arc::as_ptr(s) as usize),
                    wing: p.wing.as_ref().map(|w| {
                        let [ox, oy, oz] = w.root_offset_m;
                        (bits([w.span_m, w.root_chord_m, w.tip_chord_m, w.sweep_deg, w.incidence_deg, ox, oy, oz]), w.mirrored)
                    }),
                    canopy: p.canopy.as_ref().map(|c| {
                        let [x, y, z] = c.point;
                        bits([c.area_m2, c.drag_coefficient, x, y, z])
                    }),
                }
            })
            .collect(),
    }
}

/// A model kept by what it was built from.
#[derive(Debug)]
struct Kept {
    /// The meshes its key names by address, held so that the addresses
    /// stay theirs.
    _shapes: Vec<Arc<PartShape>>,
    model: Arc<Model>,
    /// When it was last taken or put ([`AeroModels::uses`]).
    used: u64,
}

impl AeroModels {
    /// The materialised vessels whose model is due, in ascending id: those
    /// never built, and those whose key has changed at least
    /// [`REBUILD_INTERVAL_S`] after their last build (or with the clock
    /// behind it: a timeline that went back).
    pub fn due(&self, world: &World, materialised: &BTreeSet<VesselId>, ut: f64) -> Vec<VesselId> {
        materialised
            .iter()
            .filter(|id| {
                let Some(v) = world.vessels.get(id) else { return false };
                match self.built.get(id) {
                    None => true,
                    Some(b) => {
                        let since = ut - b.ut;
                        (since >= REBUILD_INTERVAL_S || since < 0.0) && b.key != aero_key(v)
                    }
                }
            })
            .copied()
            .collect()
    }

    /// Build the models of `vessels` (those the world has) on `pool`: each
    /// vessel whose inputs a model is kept for takes that model; the rest
    /// are built, each vessel's own work fanned out on the same pool,
    /// working out the `alone` coefficients not yet kept beside its body
    /// (and keeping them); merged in id order, so the models and their
    /// serials are the same on any number of workers. Returns the vessels
    /// given a model, ascending.
    pub fn build_now(&mut self, pool: &Pool, world: &World, vessels: &[VesselId], ut: f64) -> Vec<VesselId> {
        let ids: BTreeSet<VesselId> = vessels.iter().copied().filter(|id| world.vessels.contains_key(id)).collect();
        let mut heads = Vec::with_capacity(ids.len());
        let mut shapes = Vec::with_capacity(ids.len());
        for id in ids {
            let v = &world.vessels[&id];
            heads.push((id, aero_key(v)));
            shapes.push(vessel_parts(v));
        }

        // Each vessel with the parts by themselves the cache has for its
        // shapes; those it lacks are worked out within the vessel's build,
        // beside its body, and kept.
        let inputs: Vec<BuildInput> = shapes.iter().map(|(shape, _)| build_input(shape)).collect();
        let mut found: Vec<Option<Arc<Model>>> = Vec::with_capacity(inputs.len());
        for input in &inputs {
            self.uses += 1;
            let uses = self.uses;
            found.push(self.kept.get_mut(input).map(|k| {
                k.used = uses;
                k.model.clone()
            }));
        }
        let mut work: Vec<(VesselShape, Vec<Option<Alone>>)> = shapes
            .iter()
            .zip(&found)
            .filter(|(_, found)| found.is_none())
            .map(|((shape, keys), _)| {
                let known = shape
                    .parts
                    .iter()
                    .zip(keys)
                    .map(|(part, key)| {
                        let (kept, a) = self.alone.get(key.as_ref()?)?;
                        Arc::ptr_eq(kept, part.shape.as_ref()?).then(|| a.clone())
                    })
                    .collect();
                (shape.clone(), known)
            })
            .collect();
        let built = pool.map(&mut work, |(shape, known)| build_keeping(shape, &|i| known.get(i).cloned().flatten(), pool));
        let mut built = built.into_iter();
        let mut models = Vec::with_capacity(shapes.len());
        for (((shape, keys), input), found) in shapes.iter().zip(inputs).zip(found) {
            if let Some(model) = found {
                models.push((model, true));
                continue;
            }
            let (model, made) = built.next().expect("a build for every vessel not kept");
            for (s, a) in made {
                for (part, key) in shape.parts.iter().zip(keys) {
                    if let (Some(key), Some(p)) = (key, &part.shape) {
                        if Arc::ptr_eq(p, &s) {
                            self.alone.insert(key.clone(), (s.clone(), a.clone()));
                        }
                    }
                }
            }
            let model = Arc::new(model);
            self.keep(shape, input, model.clone());
            models.push((model, false));
        }
        let mut out = Vec::with_capacity(heads.len());
        for ((id, key), (model, kept)) in heads.into_iter().zip(models) {
            self.serial += 1;
            self.built.insert(id, Built { key, ut, serial: self.serial, model, kept });
            out.push(id);
        }
        out
    }

    /// Keep `model` as built from `input` (`shape`'s), the one used longest
    /// ago going if that makes more than [`KEPT_MODELS`].
    fn keep(&mut self, shape: &VesselShape, input: BuildInput, model: Arc<Model>) {
        self.uses += 1;
        let shapes = shape.parts.iter().filter_map(|p| p.shape.clone()).collect();
        self.kept.insert(input, Kept { _shapes: shapes, model, used: self.uses });
        while self.kept.len() > KEPT_MODELS {
            let oldest = self.kept.iter().min_by_key(|(_, k)| k.used).map(|(i, _)| i.clone()).expect("more than none");
            self.kept.remove(&oldest);
        }
    }

    /// How many models are kept by what they were built from.
    pub fn kept(&self) -> usize {
        self.kept.len()
    }

    /// A vessel's model and its serial, which grows with every build in
    /// this server process.
    pub fn get(&self, v: VesselId) -> Option<(&Arc<Model>, u64)> {
        self.built.get(&v).map(|b| (&b.model, b.serial))
    }

    /// Whether `v`'s model was taken from those kept by what they were
    /// built from rather than built; `None` with no model.
    pub fn was_kept(&self, v: VesselId) -> Option<bool> {
        self.built.get(&v).map(|b| b.kept)
    }

    /// Whether `v`'s model is of its shape as it is now: built, and from
    /// its current [`AeroKey`]. A `Reconcile` builds every vessel it
    /// carries that is not, whatever the interval.
    pub fn is_current(&self, v: &Vessel) -> bool {
        self.built.get(&v.id).is_some_and(|b| b.key == aero_key(v))
    }

    /// Drop these vessels' models: the next [`Self::due`] finds them never
    /// built.
    pub fn forget(&mut self, gone: impl Iterator<Item = VesselId>) {
        for v in gone {
            self.built.remove(&v);
        }
    }

    /// Keep only these vessels' models (those materialised).
    pub fn retain(&mut self, keep: &BTreeSet<VesselId>) {
        self.built.retain(|v, _| keep.contains(v));
    }

    /// Drop every vessel's model (the world was replaced: its ids and
    /// revisions name other vessels). The parts' `alone` coefficients and
    /// the models kept by what they were built from stay.
    pub fn clear(&mut self) {
        self.built.clear();
    }
}

// ---------------------------------------------------------------------------
// The editor's analysis (AERO-19; specs/topic-protocol.md §5.14).
// ---------------------------------------------------------------------------

/// The condition the editor's analysis is at until a UI sets another
/// (plan Decision 13): Mach 0.5, 1,000 m, 5°.
pub fn default_condition() -> tp::AeroCondition {
    tp::AeroCondition { mach: 0.5, altitude_m: 1000.0, alpha_deg: 5.0 }
}

/// The highest Mach number a condition may ask for: the Mach curves'
/// last knot (plan Decision 4).
pub const MAX_MACH: f64 = 25.0;

/// Whether a condition can be worked out over `body` (its name and air,
/// if it has a body): `Err` says why not, for the player. The Mach number
/// within 0 to [`MAX_MACH`], the altitude from the surface to the top of
/// the atmosphere, the angle of attack within ±90°.
pub fn check_condition(c: &tp::AeroCondition, body: Option<(&str, Option<&Atmosphere>)>) -> Result<(), String> {
    if !(0.0..=MAX_MACH).contains(&c.mach) {
        return Err(format!("Mach {} is outside 0 to {MAX_MACH}", c.mach));
    }
    match body {
        Some((name, Some(a))) if !(0.0..=a.depth_m).contains(&c.altitude_m) => {
            return Err(format!("{} m is outside the atmosphere of {name}, 0 to {} m", c.altitude_m, a.depth_m));
        }
        _ if !(c.altitude_m >= 0.0 && c.altitude_m.is_finite()) => {
            return Err(format!("{} m is below the surface", c.altitude_m));
        }
        _ => {}
    }
    if !(-90.0..=90.0).contains(&c.alpha_deg) {
        return Err(format!("an angle of attack of {}° is outside −90° to 90°", c.alpha_deg));
    }
    Ok(())
}

/// Each part's mass at its rest position, in the frame of the vessel's
/// first part: the frame [`vessel_shape`] and [`doc_shape`] build in.
/// `kerbal_kg` for each kerbal aboard ([`crate::world::Part::mass`]).
pub fn mass_points(v: &Vessel, ut: f64, kerbal_kg: f64) -> Vec<MassPoint> {
    let origin = v.parts.first().map_or(Pose::IDENTITY, |p| rest_pose(&p.placement)).inverse();
    v.parts
        .iter()
        .map(|p| MassPoint { part: p.id, mass_kg: p.mass(ut, kerbal_kg).value, position: origin.then(&rest_pose(&p.placement)).position })
        .collect()
}

/// The editor's aerodynamic analysis of `doc` at `condition` (AERO-19),
/// in the air of `site_body` (the launch site's): the air is the server's
/// own ([`air`], Nova's data, D29), the model the one the launched vessel
/// flies on ([`doc_shape`], AERO-15), the masses each stage's from the
/// preview's burn ([`crate::preview::stage_masses`]), gravity the body's
/// at that altitude. A craft with no part with a shape, a site on a body
/// with no air, or a craft the burn cannot launch gives no figures and a
/// `problem` saying so; parts with no shape are named in
/// `unshaped_parts`, and the rest has its figures.
pub fn editor_analysis(doc: &CraftDoc, catalog: &Catalog, bodies: &nova_sim::Ephemeris, site_body: Option<u32>, condition: &tp::AeroCondition, pool: &Pool) -> tp::EditorAero {
    let mut out = tp::EditorAero { revision: doc.revision, condition: Some(*condition), ..Default::default() };
    let shape = doc_shape(doc);
    let figures = || -> Result<(Analysis, Vec<u32>), String> {
        if shape.parts.is_empty() {
            return Err("the craft has no parts".into());
        }
        if shape.parts.iter().all(|p| p.shape.is_none()) {
            return Err("no part of the craft has a shape".into());
        }
        let body = site_body.and_then(|id| bodies.bodies().iter().find(|b| b.id.0 == id)).ok_or("there is no launch site")?;
        let atmosphere = body.atmosphere.as_ref().ok_or_else(|| format!("{} has no atmosphere", body.name))?;
        let stages = crate::preview::stage_masses(doc, catalog)?;
        let model = build_on(&shape, &|_| None, pool);
        let r = body.radius + condition.altitude_m;
        let at = Condition {
            mach: condition.mach,
            alpha_deg: condition.alpha_deg,
            air: air(Some(atmosphere), condition.altitude_m),
            gravity_m_s2: body.mu / (r * r),
        };
        Ok((analyse(&model, &stages, &at), model.unshaped.clone()))
    };
    let stall_of_body = !shape.parts.iter().any(|p| p.wing.is_some());
    match figures() {
        Err(why) => out.problem = why,
        Ok((a, unshaped)) => {
            out.unshaped_parts = unshaped;
            out.lift_n = a.lift_n;
            out.drag_n = a.drag_n;
            out.lift_over_drag = a.lift_over_drag;
            out.drag_area = a.drag_area_vs_mach.iter().map(|&(mach, drag_area_m2)| tp::MachPoint { mach, drag_area_m2 }).collect();
            out.area = a.area.iter().map(|&(x_m, area_m2)| tp::AreaPoint { x_m, area_m2 }).collect();
            out.stalls = a.stall_angle_deg.is_some();
            out.stall_angle_deg = a.stall_angle_deg.unwrap_or(0.0);
            out.stall_of_body = stall_of_body;
            out.margins = a
                .margins
                .iter()
                .map(|m| tp::StageMargin {
                    stage: m.stage,
                    com_start_m: m.com_start_m,
                    com_end_m: m.com_end_m,
                    cop_m: m.cop_m,
                    margin_start: m.margin_start,
                    margin_end: m.margin_end,
                })
                .collect();
            let d = a.derivatives;
            out.derivatives = Some(tp::AeroDerivatives {
                cl_alpha: d.cl_alpha,
                cd_alpha: d.cd_alpha,
                cm_alpha: d.cm_alpha,
                cy_beta: d.cy_beta,
                croll_beta: d.croll_beta,
                cn_beta: d.cn_beta,
                cm_q: d.cm_q,
                croll_p: d.croll_p,
                cn_r: d.cn_r,
                cz_q: d.cz_q,
                cy_p: d.cy_p,
                cn_p: d.cn_p,
                cy_r: d.cy_r,
                croll_r: d.croll_r,
                cl_mach: d.cl_mach,
                cd_mach: d.cd_mach,
                cm_mach: d.cm_mach,
            });
            out.modes = a.modes.iter().map(|m| tp::AeroMode { name: m.name.to_string(), real: m.real, imag: m.imag }).collect();
            out.reference = Some(tp::AeroReference { area_m2: a.reference.area_m2, chord_m: a.reference.chord_m, span_m: a.reference.span_m });
            out.trimmed = a.trimmed;
            out.trim_alpha_deg = a.trim_alpha_deg;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_aero::build::build;

    /// The air a viewer is told of is the server's own at the vessel, and
    /// the Mach number is the vessel's speed through that air (which turns
    /// with the body) over its speed of sound; above the atmosphere both are
    /// 0.
    #[test]
    fn the_ambient_air_is_the_servers_and_mach_is_against_the_turning_air() {
        let bodies = nova_sim::fixtures::kerbol_bodies();
        let kerbin = bodies.iter().find(|b| b.atmosphere.is_some()).expect("a body with air");
        let depth = kerbin.atmosphere.as_ref().unwrap().depth_m;
        let at = |altitude: f64, velocity: [f64; 3]| crate::world::Kinematics {
            body: kerbin.id.0,
            position: [kerbin.radius + altitude, 0.0, 0.0],
            velocity,
            rotation: [0.0, 0.0, 0.0, 1.0],
            angular_velocity: [0.0; 3],
            situation: crate::world::Situation::Flying,
        };
        for altitude in [0.0, 1000.0, 0.5 * depth] {
            // Still against the ground: no speed through the air.
            let turning = [0.0, crate::world::spin(kerbin) * (kerbin.radius + altitude), 0.0];
            let (density, mach) = ambient(kerbin, &at(altitude, turning));
            let air = air(kerbin.atmosphere.as_ref(), altitude);
            assert_eq!(density, air.density_kg_m3, "the server's air at {altitude} m");
            assert!(density > 0.0 && mach.abs() < 1e-9, "at rest in the air at {altitude} m: Mach {mach}");
            // Straight up at its speed of sound: Mach 1.
            let up = [turning[0] + air.speed_of_sound_m_s, turning[1], 0.0];
            let (_, mach) = ambient(kerbin, &at(altitude, up));
            assert!((mach - 1.0).abs() < 1e-9, "Mach {mach} at {altitude} m");
        }
        assert_eq!(ambient(kerbin, &at(depth + 1.0, [0.0, 2000.0, 0.0])), (0.0, 0.0), "above the air");
    }

    /// A vessel of one part with no shape, `id` its part's id: as many
    /// distinct build inputs as ids, each built at once.
    fn tiny(id: u32) -> VesselShape {
        let part = AeroPart { id, parent: 0, pose: Pose::IDENTITY, shape: None, wing: None, canopy: None };
        VesselShape { parts: vec![part], controlled: false }
    }

    /// The models kept by what they were built from are bounded, and the
    /// one used longest ago goes first: one taken again stays.
    #[test]
    fn kept_models_are_bounded_and_the_least_recently_used_goes() {
        let mut m = AeroModels::default();
        let first = tiny(1);
        m.keep(&first, build_input(&first), Arc::new(build(&first)));
        for id in 2..=(KEPT_MODELS as u32 + 8) {
            // The first is taken again before every keep, as a vessel
            // built from it each frame would be.
            m.uses += 1;
            m.kept.get_mut(&build_input(&first)).expect("still kept").used = m.uses;
            let v = tiny(id);
            m.keep(&v, build_input(&v), Arc::new(build(&v)));
            assert!(m.kept() <= KEPT_MODELS, "{} kept", m.kept());
        }
        assert_eq!(m.kept(), KEPT_MODELS);
        assert!(m.kept.contains_key(&build_input(&first)), "the one taken last stays");
        assert!(!m.kept.contains_key(&build_input(&tiny(2))), "the one used longest ago went");
        let last = tiny(KEPT_MODELS as u32 + 8);
        assert!(m.kept.contains_key(&build_input(&last)), "the newest stays");
    }

    /// The key is every input exactly: a part moved by the least step of
    /// its position, or another mesh of the same contents, is another key.
    #[test]
    fn a_build_input_is_its_inputs_exactly() {
        let a = tiny(1);
        let mut moved = a.clone();
        moved.parts[0].pose.position[0] = f64::from_bits(0.0f64.to_bits() + 1);
        assert_ne!(build_input(&a), build_input(&moved));
        let mesh = Arc::new(PartShape::new(vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[0, 1, 2]]).unwrap());
        let copy = Arc::new(PartShape::clone(&mesh));
        let (mut x, mut y) = (a.clone(), a.clone());
        x.parts[0].shape = Some(mesh.clone());
        y.parts[0].shape = Some(copy);
        assert_ne!(build_input(&x), build_input(&y), "a mesh by its Arc, not its contents");
        let mut z = a.clone();
        z.parts[0].shape = Some(mesh);
        assert_eq!(build_input(&x), build_input(&z));
    }

    /// Four tail fins at 90° about the stack axis, 4 m behind the origin
    /// (KSP axes: the stack is +Y), as `nova_aero`'s own finned cases are.
    fn tail_fins() -> Model {
        let (mut parts, mut poses) = (Vec::new(), Vec::new());
        for k in 0..4u32 {
            let theta = k as f64 * std::f64::consts::FRAC_PI_2;
            let rotation = [0.0, (theta / 2.0).sin(), 0.0, (theta / 2.0).cos()];
            let mut fin = nova_aero::cases::fin();
            fin.id = 10 + k;
            parts.push(fin);
            poses.push(Pose { position: Pose { position: [0.0; 3], rotation }.rotate([-0.6, -4.0, 0.0]), rotation });
        }
        Model { reference_length_m: 5.0, axis: [0.0, 1.0, 0.0], nose_m: 1.0, span_m: 0.0, parts, poses, area: Vec::new(), unshaped: Vec::new() }
    }

    fn turn(axis: [f64; 3], angle: f64) -> [f64; 4] {
        let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
        let s = (angle / 2.0).sin() / n;
        [axis[0] * s, axis[1] * s, axis[2] * s, (angle / 2.0).cos()]
    }

    /// Architecture §5.1, AERO-2, AERO-14: the moment the prediction steps
    /// is the evaluator's in KSP's axes, read back into the root's protocol
    /// axes, whatever the vessel's attitude; and a craft with fins behind
    /// its centre of mass, its nose 5° off the flow, is turned back into it.
    #[test]
    fn the_prediction_s_moment_is_the_evaluator_s_and_turns_a_finned_nose_into_the_flow() {
        let model = tail_fins();
        let air = air(Some(&nova_sim::fixtures::kerbin_atmosphere()), 0.0);
        let rotation = turn([1.0, 2.0, 3.0], 0.7);
        let (sin, cos) = 5f64.to_radians().sin_cos();
        // In the root's protocol axes (stack +Z): 150 m/s at 5° toward +X,
        // a pitch rate of 0.1 rad/s about +X, the centre of mass 0.3 m up
        // the stack. In inertial axes for the state and the velocity.
        let through_air = crate::world::quat_rotate(rotation, [150.0 * sin, 0.0, 150.0 * cos]);
        let spin = crate::world::quat_rotate(rotation, [0.1, 0.0, 0.0]);
        let com = [0.0, 0.0, 0.3];
        let moment = prediction_torque(&model, air, through_air, BTreeMap::new(), BTreeMap::new());
        let state = crate::attitude::sas::State { rotation, angular_velocity: spin };

        // The same in KSP's axes (stack +Y, left-handed), stated directly:
        // the velocity is (150 sin, 150 cos, 0); the pitch rate that swings
        // the nose toward protocol −Y, KSP's −Z, is −0.1 about KSP's X;
        // the centre of mass is (0, 0.3, 0). The moment comes back about
        // protocol X, Y, Z as minus KSP's X, Z, Y.
        let mut states = BTreeMap::new();
        let (_, m) = nova_aero::eval::evaluate(&model, &air, [150.0 * sin, 150.0 * cos, 0.0], [-0.1, 0.0, 0.0], [0.0, 0.3, 0.0], &BTreeMap::new(), &BTreeMap::new(), &mut states, true);
        let expected = [-m[0], -m[2], -m[1]];
        let got = moment(&state, com);
        for k in 0..3 {
            assert!((got[k] - expected[k]).abs() <= 1e-9 * (1.0 + expected[k].abs()), "{got:?} vs {expected:?}");
        }

        // With no spin: the nose (+Z) is 5° off the flow toward −X, and the
        // fins turn it toward +X, about the root's +Y, and about nothing
        // else.
        let still = crate::attitude::sas::State { rotation, angular_velocity: [0.0; 3] };
        let back = moment(&still, com);
        assert!(back[1] > 1.0, "turned back into the flow: {back:?}");
        assert!(back[0].abs() < 1e-6 * back[1] && back[2].abs() < 1e-6 * back[1], "only about +Y: {back:?}");
    }

    /// AERO-2, Decision 5: no atmosphere is no air at all; one gives its
    /// own figures, zero above its top.
    #[test]
    fn the_air_is_the_atmosphere_s_or_none() {
        let none = air(None, 0.0);
        assert_eq!((none.density_kg_m3, none.speed_of_sound_m_s, none.temperature_k, none.adiabatic_index), (0.0, 0.0, 0.0, 0.0));
        let kerbin = nova_sim::fixtures::kerbin_atmosphere();
        let sea = air(Some(&kerbin), 0.0);
        assert_eq!(sea.density_kg_m3, kerbin.density_kg_m3(0.0));
        assert_eq!(sea.speed_of_sound_m_s, kerbin.speed_of_sound_m_s(0.0));
        assert_eq!(sea.temperature_k, kerbin.temperature_k(0.0));
        assert_eq!(sea.adiabatic_index, kerbin.adiabatic_index);
        for alt in [kerbin.depth_m, f64::NAN] {
            let top = air(Some(&kerbin), alt);
            assert_eq!((top.density_kg_m3, top.speed_of_sound_m_s, top.temperature_k), (0.0, 0.0, 0.0));
        }
    }
}
