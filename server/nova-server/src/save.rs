//! The world to and from the persistence schema (`proto/nova.proto`), and
//! save files on disk.
//!
//! A save is the world at one UT, including the state of the resource
//! simulation as the world mirrors it: every store's segment (anchor UT,
//! value, rate), controller states (a fuel cell switched on) and alarms.
//! Activities and thrust are not saved; the simulation that is built from
//! the loaded world computes them, and takes up the saved segments where
//! they agree with it (`crate::resources`). Loading validates everything it
//! reads: a damaged file is an error, never a panic.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::Path;

use nova_proto::save as pb;
use nova_sim::OrbitalElements;
use prost::Message;
use sha2::{Digest, Sha256};

use crate::catalog::{Catalog, Placement};
use crate::craft::CraftDoc;
use crate::world::{
    Battery, Devices, Kinematics, Level, Orbit, Part, Scene, Situation, SurfaceFix, Tank, Vessel,
    VesselKind, World,
};

#[derive(Debug)]
pub enum SaveError {
    Io(std::io::Error),
    Decode(prost::DecodeError),
    Invalid(String),
    /// A world on Nova's own ground (`nova`) or KSP's, opened over the other.
    OtherGround { nova: bool },
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Io(e) => write!(f, "{e}"),
            SaveError::Decode(e) => write!(f, "not a Nova save: {e}"),
            SaveError::Invalid(m) => write!(f, "invalid save: {m}"),
            SaveError::OtherGround { nova } => {
                // The option too: a server started with it takes no notice of the variable.
                let (made, running, ksp, server) = if *nova {
                    ("Nova's", "KSP's", "without NOVA_TERRAIN", "without NOVA_TERRAIN and --terrain")
                } else {
                    ("KSP's", "Nova's", "with NOVA_TERRAIN=ksp", "with --terrain ksp")
                };
                write!(
                    f,
                    "This game was made on {made} terrain and Nova is running with {running}, where its craft would not stand on the ground. \
                     To open it, start KSP again {ksp} in its environment, and nova-server, if you start it yourself, {server}."
                )
            }
        }
    }
}

impl std::error::Error for SaveError {}

fn invalid<T>(msg: String) -> Result<T, SaveError> {
    Err(SaveError::Invalid(msg))
}

// KSP's Vessel.Situations values, which is what VesselState.situation holds.
fn situation_to_i32(s: Situation) -> i32 {
    match s {
        Situation::Landed => 1,
        Situation::Splashed => 2,
        Situation::Prelaunch => 4,
        Situation::Flying => 8,
        Situation::SubOrbital => 16,
        Situation::Orbiting => 32,
        Situation::Escaping => 64,
    }
}

fn situation_from_i32(v: i32) -> Situation {
    match v {
        1 => Situation::Landed,
        2 => Situation::Splashed,
        4 => Situation::Prelaunch,
        16 => Situation::SubOrbital,
        32 => Situation::Orbiting,
        64 => Situation::Escaping,
        _ => Situation::Flying,
    }
}

// KSP's GameScenes values, which is what GameMetadata.scene holds.
fn scene_to_i32(s: Scene) -> i32 {
    match s {
        Scene::MainMenu => 2,
        Scene::SpaceCenter => 5,
        Scene::Editor => 6,
        Scene::Flight => 7,
        Scene::TrackingStation => 8,
    }
}

fn scene_from_i32(v: i32) -> Scene {
    match v {
        2 => Scene::MainMenu,
        6 => Scene::Editor,
        7 => Scene::Flight,
        8 => Scene::TrackingStation,
        _ => Scene::SpaceCenter,
    }
}

fn v3(a: [f64; 3]) -> Option<pb::Vec3D> {
    Some(pb::Vec3D { x: a[0], y: a[1], z: a[2] })
}

fn q4(a: [f64; 4]) -> Option<pb::QuatD> {
    Some(pb::QuatD { x: a[0], y: a[1], z: a[2], w: a[3] })
}

fn from_v3(v: &Option<pb::Vec3D>) -> [f64; 3] {
    v.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z])
}

fn from_q4(q: &Option<pb::QuatD>) -> [f64; 4] {
    q.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |q| [q.x, q.y, q.z, q.w])
}

fn segment(level: &Level) -> Option<pb::StoreSegment> {
    Some(pb::StoreSegment { ut: level.ut, value: level.value, rate: level.rate })
}

/// A store's level from a save: the saved segment if it is sound and gives
/// `amount` at `ut`, else a constant `amount`.
fn level_from(seg: Option<&pb::StoreSegment>, amount: f64, capacity: f64, ut: f64) -> Level {
    if let Some(s) = seg {
        let level = Level { ut: s.ut, value: s.value, rate: s.rate };
        let sound = s.ut.is_finite()
            && s.rate.is_finite()
            && s.ut <= ut
            && s.value >= 0.0
            && s.value <= capacity
            && (level.at(ut, capacity) - amount).abs() <= 1e-9 * capacity;
        if sound {
            return level;
        }
    }
    Level::constant(ut, amount)
}

/// The static half of a vessel: what the structure hash covers.
pub fn structure_to_proto(v: &Vessel) -> pb::VesselStructure {
    let index_of = |id: u32| v.parts.iter().position(|p| p.id == id).map_or(-1, |i| i as i32);
    pb::VesselStructure {
        persistent_id: v.id,
        vessel_id: String::new(),
        parts: v
            .parts
            .iter()
            .map(|p| pb::PartStructure {
                id: p.id,
                part_name: p.name.clone(),
                parent_index: if p.parent == 0 { -1 } else { index_of(p.parent) },
                org_pos: p.placement.org_pos.clone(),
                org_rot: p.placement.org_rot.clone(),
                attachment: p.placement.attachment.clone(),
                tank_volume: (!p.tanks.is_empty()).then(|| pb::TankVolumeStructure {
                    volume: p.tanks.iter().map(|t| t.capacity).sum(),
                    max_rate: 0.0,
                    feeds_stages: p.feeds.clone(),
                    tanks: p
                        .tanks
                        .iter()
                        .map(|t| pb::TankStructure {
                            resource: t.resource.clone(),
                            capacity: t.capacity,
                            insulation: t.tier,
                        })
                        .collect(),
                }),
                battery: p.battery.as_ref().map(|b| pb::BatteryStructure { capacity: b.capacity }),
                ..Default::default()
            })
            .collect(),
    }
}

// KSP's VesselType values, which is what VesselState.vessel_type holds.
fn kind_to_i32(k: VesselKind) -> i32 {
    match k {
        VesselKind::Debris => 0,
        VesselKind::Probe => 2,
        VesselKind::Ship => 6,
    }
}

fn kind_from_i32(v: i32) -> Option<VesselKind> {
    match v {
        0 => Some(VesselKind::Debris),
        2 => Some(VesselKind::Probe),
        6 => Some(VesselKind::Ship),
        _ => None,
    }
}

/// SHA-256 of the encoded structure. Two vessels with the same hash have the
/// same parts, ids, tree and configuration (architecture §7).
pub fn structure_hash(v: &Vessel) -> Vec<u8> {
    Sha256::digest(structure_to_proto(v).encode_to_vec()).to_vec()
}

/// A whole vessel, levels evaluated at `ut`.
pub fn vessel_to_proto(v: &Vessel, ut: f64) -> pb::Vessel {
    let structure = structure_to_proto(v);
    let structure_hash = Sha256::digest(structure.encode_to_vec()).to_vec();
    let k = &v.kinematics;
    let state = pb::VesselState {
        name: v.name.clone(),
        vessel_type: kind_to_i32(v.kind),
        launch_time: v.launched_ut,
        coolant: v.coolant.as_ref().map(|c| pb::CoolantState { litres: c.litres, cold_j: c.cold.at(ut, c.capacity_j), segment: segment(&c.cold) }),
        control: Some(pb::VesselControl {
            sas: v.attitude.sas,
            sas_mode: 0,
            rcs: v.attitude.rcs,
            control_point: v.attitude.control_point.unwrap_or(0),
            hold: v.attitude.hold.and_then(q4),
            frame: match v.attitude.frame {
                crate::world::ReferenceFrame::Surface => 0,
                crate::world::ReferenceFrame::Orbit => 1,
            },
            high: !v.attitude.low,
            hold_body: v.attitude.hold_body,
        }),
        situation: situation_to_i32(k.situation),
        stages: v.stages.iter().map(|s| pb::Stage { part_ids: s.parts.clone(), id: s.id }).collect(),
        parts: v
            .parts
            .iter()
            .map(|p| pb::PartState {
                id: p.id,
                tank_volume: (!p.tanks.is_empty()).then(|| pb::TankVolumeState {
                    tanks: p
                        .tanks
                        .iter()
                        .map(|t| pb::TankState {
                            amount: t.level.at(ut, t.capacity),
                            cooler_stage: t.cooling_stage as i32,
                            segment: segment(&t.level),
                        })
                        .collect(),
                }),
                battery: p.battery.as_ref().map(|b| pb::BatteryState {
                    value: b.level.at(ut, b.capacity),
                    segment: segment(&b.level),
                    low_alarm: b.low,
                }),
                fuel_cell: p.def().is_some_and(|d| d.fuel_cell.is_some()).then(|| pb::FuelCellState {
                    is_active: p.fuel_cell_running,
                    refill_active: p.manifold.as_ref().is_some_and(|m| m.refilling),
                    manifold: p.manifold.as_ref().map(|m| pb::AccumulatorState {
                        contents: m.level.at(ut, m.capacity),
                        segment: segment(&m.level),
                    }),
                }),
                reaction_wheel: p.wheel.as_ref().map(|w| pb::ReactionWheelState {
                    refill_active: w.refilling,
                    empty: w.empty,
                    buffer: Some(pb::AccumulatorState { contents: w.level.at(ut, w.capacity), segment: segment(&w.level) }),
                }),
                rtg: p.rtg_since.map(|since| pb::RtgState {
                    reference_ut: since,
                    heat: p.rtg_heat.as_ref().map(|h| pb::AccumulatorState { contents: h.at(ut, f64::INFINITY), segment: segment(h) }),
                }),
                // What the store holds; its refill is the network's, worked
                // out again after a load (CMD-7).
                probe: p.commands.map(|l| pb::ProbeState { command_baseline_bytes: l.at(ut), command_baseline_ut: ut }),
                data_storage: p.def().is_some_and(|d| d.data_storage_bytes.is_some()).then(|| pb::DataStorageState { files: p.files.iter().map(file_to_proto).collect() }),
                thermometer: p.thermometer.as_ref().map(|t| pb::ThermometerState { atm_enabled: t.atm_enabled, lts_enabled: false }),
                solar_panel: p.deploy.as_ref().filter(|_| p.def().is_some_and(|d| d.solar.is_some())).map(|d| pb::SolarPanelState {
                    is_deployed: d.generating(),
                    position: segment(&d.position),
                }),
                radiator: p.deploy.as_ref().filter(|_| p.def().is_some_and(|d| d.radiator.is_some())).map(|d| pb::RadiatorState {
                    is_deployed: d.generating(),
                    position: segment(&d.position),
                }),
                evaporator: p.def().is_some_and(|d| d.evaporator.is_some()).then_some(pb::EvaporatorState { on: p.evaporator_on }),
                antenna: p.has_antenna().then(|| pb::AntennaState {
                    is_deployed: p.antenna_deployed(),
                    position: p.antenna_deploy.as_ref().and_then(|d| segment(&d.position)),
                    relay_mode: p.antenna_relay,
                    tripped: p.antenna_tripped,
                }),
                landing_leg: p.leg.as_ref().map(|l| pb::LandingLegState {
                    position: segment(&l.deploy.position),
                    extend: l.extend,
                    settled_out: l.settled_out,
                    out: l.out,
                    up_m: l.up_m,
                    pace: l.pace,
                    power: l.power,
                    load_n: l.load_n,
                    down: l.down,
                    short_m: l.short_m,
                }),
                engine: p
                    .def()
                    .is_some_and(|d| d.engine.is_some())
                    .then_some(pb::EngineState { active: p.ignited, shut_down: p.shut_down }),
                activated: p.fired,
                seat_titles: p.seat_titles.clone(),
                parachute: p.chute.map(|c| {
                    let (stage, since, from) = match c {
                        crate::world::ChuteState::Stowed => (pb::ChuteStage::Stowed, 0.0, 0.0),
                        crate::world::ChuteState::Armed => (pb::ChuteStage::Armed, 0.0, 0.0),
                        crate::world::ChuteState::Semi { since } => (pb::ChuteStage::Semi, since, 0.0),
                        crate::world::ChuteState::Full { since, from } => (pb::ChuteStage::Full, since, from),
                    };
                    pb::ParachuteState { stage: stage as i32, since, from }
                }),
                ..Default::default()
            })
            .zip(&v.parts)
            .map(|(state, p)| match &p.unknown_state {
                // What every part has is its own; the rest is as it was read.
                Some(read) => pb::PartState { id: state.id, tank_volume: state.tank_volume, battery: state.battery, activated: state.activated, ..(**read).clone() },
                None => state,
            })
            .collect(),
        flight: Some(pb::FlightState {
            main_throttle: v.throttle as f32,
            throttle: v.throttle,
            current_stage: v.stages.len() as i32,
            next_stage_id: v.next_stage_id,
            on_rails: v.on_rails(),
            surface: v.surface.as_ref().map(|s| pb::SurfaceState {
                body_index: s.body as i32,
                position: v3(s.position),
                rotation: q4(s.rotation),
            }),
            orbit: v.orbit.map(|o| pb::OrbitalState {
                inclination: o.elements.inclination,
                eccentricity: o.elements.eccentricity,
                semi_major_axis: o.elements.semi_major_axis,
                lan: o.elements.lan,
                argument_of_periapsis: o.elements.arg_periapsis,
                mean_anomaly_at_epoch: o.elements.mean_anomaly_at_epoch,
                epoch: o.elements.epoch,
                body_index: o.body as i32,
            }),
            kinematics: Some(pb::KinematicState {
                body_index: k.body as i32,
                position: v3(k.position),
                velocity: v3(k.velocity),
                rotation: q4(k.rotation),
                angular_velocity: v3(k.angular_velocity),
            }),
            carried: v.carried.as_ref().filter(|c| c.fits(v)).map(|c| pb::RigidCarried {
                com_velocity: v3(c.com_velocity),
                last_gravity: c.last_gravity.and_then(v3),
                age: c.age,
                on_ground: c.on_ground,
                gauges: c.gauges.iter().map(|g| pb::JointGauges { shown_force: g[0], shown_torque: g[1], held_force: g[2], held_torque: g[3] }).collect(),
                wings: c.wings.iter().map(|(&part_index, &stall)| pb::WingStall { part_index, stall }).collect(),
            }),
            placed: v.placed,
            stood: v.stood.map(|s| pb::Stood { position: v3(s.position), rotation: q4(s.rotation) }),
            ..Default::default()
        }),
        ..Default::default()
    };
    pb::Vessel { structure: Some(structure), state: Some(state), structure_hash }
}

pub fn to_proto(world: &World) -> pb::SaveFile {
    pb::SaveFile {
        universal_time: world.ut,
        active_vessel_index: world.vessels.keys().position(|id| *id == world.active_vessel).map_or(-1, |i| i as i32),
        vessels: world.vessels.values().map(|v| vessel_to_proto(v, world.ut)).collect(),
        game: Some(pb::GameMetadata {
            title: world.title.clone(),
            scene: scene_to_i32(world.scene),
            ..Default::default()
        }),
        active_vessel_id: world.active_vessel,
        next_vessel_id: world.next_vessel_id,
        next_part_id: world.next_part_id,
        editor_craft: world.editor.as_ref().map(CraftDoc::to_proto),
        clock_anchor_ut: world.clock_anchor.0,
        clock_anchor_ticks: world.clock_anchor.1,
        terrain: world.terrain.iter().map(|((body, k), q)| ground_quad_to_proto(*body, *k, q)).collect(),
        terrain_edits: world
            .terrain_edits
            .iter()
            .flat_map(|(body, edits)| edits.iter().map(|e| pb::TerrainEdit { body: *body, edit: e.to_bytes().to_vec() }))
            .collect(),
        nova_terrain: Some(world.nova_terrain),
        kept_apart: world
            .kept_apart
            .iter()
            .map(|k| pb::KeptApart {
                vessel_a: k.vessels.0,
                vessel_b: k.vessels.1,
                collider_a: k.colliders.0,
                collider_b: k.colliders.1,
                depth_m: k.depth_m,
                steps_left: k.steps_left,
            })
            .collect(),
        crew: crew_to_proto(world),
        science_archive: Some(pb::ScienceArchive {
            records: world
                .archive
                .values()
                .map(|r| pb::ArchivedScienceRecord {
                    file: Some(file_to_proto(&r.file)),
                    received_at_ut: r.received_at,
                    source_vessel_persistent_id: r.vessel,
                    source_vessel_name: r.vessel_name.clone(),
                })
                .collect(),
        }),
        ..Default::default()
    }
}

fn file_to_proto(f: &crate::science::ScienceFile) -> pb::ScienceFile {
    pb::ScienceFile {
        subject_id: f.subject.clone(),
        experiment_id: f.experiment.clone(),
        fidelity: f.fidelity,
        produced_at: f.produced_at,
        instrument: f.instrument.clone(),
        recorded_min_alt_m: f.min_alt,
        recorded_max_alt_m: f.max_alt,
        is_complete: f.complete,
        ..Default::default()
    }
}

fn finite(x: f64, what: &str) -> Result<f64, SaveError> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err(SaveError::Invalid(format!("{what} is {x}")))
    }
}

/// A saved file; its body and layer from its subject (`atm-profile@Kerbin:troposphere`).
fn file_from_proto(f: &pb::ScienceFile) -> Result<crate::science::ScienceFile, SaveError> {
    let (body, variant) = f
        .subject_id
        .split_once('@')
        .and_then(|(_, rest)| rest.split_once(':'))
        .ok_or_else(|| SaveError::Invalid(format!("science file {:?} names no body and layer", f.subject_id)))?;
    Ok(crate::science::ScienceFile {
        subject: f.subject_id.clone(),
        experiment: f.experiment_id.clone(),
        body: body.to_string(),
        variant: variant.to_string(),
        fidelity: finite(f.fidelity, "file fidelity")?.clamp(0.0, 1.0),
        produced_at: finite(f.produced_at, "file time")?,
        instrument: f.instrument.clone(),
        min_alt: finite(f.recorded_min_alt_m, "file altitude")?,
        max_alt: finite(f.recorded_max_alt_m, "file altitude")?,
        complete: f.is_complete,
        bytes: crate::science::ATM_PROFILE_BYTES,
    })
}

/// The roster, each kerbal with the seat they are in (crew.md CREW-6).
pub fn crew_to_proto(world: &World) -> Vec<pb::Kerbal> {
    let mut seat: BTreeMap<&str, (u32, u32, i32)> = BTreeMap::new();
    for v in world.vessels.values() {
        for p in &v.parts {
            for (i, name) in p.crew.iter().enumerate() {
                if let Some(name) = name {
                    seat.insert(name.as_str(), (v.id, p.id, i as i32));
                }
            }
        }
    }
    world
        .roster
        .iter()
        .map(|k| {
            let at = seat.get(k.name.as_str()).copied();
            pb::Kerbal {
                name: k.name.clone(),
                gender: k.gender,
                r#trait: k.r#trait.name().to_string(),
                state: match (k.fate, at) {
                    (crate::world::Fate::Dead, _) => 2,
                    (_, Some(_)) => 1,
                    _ => 0,
                },
                veteran: k.veteran,
                assigned_vessel_id: at.map_or(0, |a| a.0),
                assigned_part_id: at.map_or(0, |a| a.1),
                seat_index: at.map_or(-1, |a| a.2),
                ..Default::default()
            }
        })
        .collect()
}

/// One quad of a body's ground as a save holds it (`GroundQuad`).
pub fn ground_quad_to_proto(body: u32, k: crate::ground::QuadKey, q: &crate::ground::TerrainQuad) -> pb::GroundQuad {
    pb::GroundQuad {
        body,
        face: k.face,
        level: k.level,
        x: k.x,
        y: k.y,
        vertices: q.vertices.iter().flatten().copied().collect(),
        triangles: q.triangles.iter().flatten().copied().collect(),
    }
}

/// A saved quad back, checked to be a mesh (whether it is of its body's
/// lattice is not asked again: it was checked when KSP sent it).
pub fn ground_quad_from_proto(g: &pb::GroundQuad) -> Result<((u32, crate::ground::QuadKey), crate::ground::TerrainQuad), String> {
    let key = crate::ground::QuadKey { face: g.face, level: g.level, x: g.x, y: g.y };
    if g.vertices.len() % 3 != 0 || g.triangles.len() % 3 != 0 || g.vertices.iter().any(|x| !x.is_finite()) || g.triangles.iter().any(|&i| i as usize >= g.vertices.len() / 3) {
        return Err(format!("the ground's quad {key:?} of body {} is not a mesh", g.body));
    }
    let quad = crate::ground::TerrainQuad {
        vertices: g.vertices.chunks_exact(3).map(|v| [v[0], v[1], v[2]]).collect(),
        triangles: g.triangles.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect(),
    };
    Ok(((g.body, key), quad))
}


pub fn encode(world: &World) -> Vec<u8> {
    to_proto(world).encode_to_vec()
}

/// A vessel, and whether the save said what kind it is (if not, it is
/// classified once its crew is seated).
fn vessel_from_proto(catalog: &Catalog, pv: &pb::Vessel, ut: f64) -> Result<(Vessel, bool), SaveError> {
    let structure = pv.structure.as_ref().ok_or_else(|| SaveError::Invalid("vessel without structure".into()))?;
    let id = structure.persistent_id;
    if id == 0 {
        return invalid("vessel with id 0".into());
    }
    if structure.parts.is_empty() {
        return invalid(format!("vessel {id} has no parts"));
    }
    let default_state = pb::VesselState::default();
    let state = pv.state.as_ref().unwrap_or(&default_state);
    let finite = |x: f64, what: &str| -> Result<f64, SaveError> {
        if x.is_finite() {
            Ok(x)
        } else {
            invalid(format!("vessel {id}: {what} is {x}"))
        }
    };

    let mut parts = Vec::with_capacity(structure.parts.len());
    for (i, ps) in structure.parts.iter().enumerate() {
        if ps.id == 0 {
            return invalid(format!("vessel {id}: part with id 0"));
        }
        let parent = match ps.parent_index {
            -1 if i == 0 => 0,
            p if p >= 0 && (p as usize) < i => structure.parts[p as usize].id,
            p => return invalid(format!("vessel {id}: part {} has parent index {p} at position {i}", ps.id)),
        };
        let st = state.parts.iter().find(|s| s.id == ps.id);
        let tank_state = st.and_then(|s| s.tank_volume.as_ref());
        let mut tanks = Vec::new();
        if let Some(tv) = &ps.tank_volume {
            for (ti, t) in tv.tanks.iter().enumerate() {
                let capacity = finite(t.capacity, "tank capacity")?;
                if capacity < 0.0 {
                    return invalid(format!("vessel {id}: part {} has a tank of capacity {capacity}", ps.id));
                }
                let ts = tank_state.and_then(|s| s.tanks.get(ti));
                let amount = finite(ts.map_or(capacity, |s| s.amount), "tank amount")?.clamp(0.0, capacity);
                let mut tank = Tank::new(catalog, &t.resource, capacity, t.insulation, ut);
                tank.level = level_from(ts.and_then(|s| s.segment.as_ref()), amount, capacity, ut);
                tank.cooling_stage = (ts.map_or(0, |s| s.cooler_stage).max(0) as u32).min(tank.cooling_max_stage());
                tanks.push(tank);
            }
        }
        let battery = match &ps.battery {
            Some(b) => {
                let capacity = finite(b.capacity, "battery capacity")?;
                if capacity < 0.0 {
                    return invalid(format!("vessel {id}: part {} has a battery of capacity {capacity}", ps.id));
                }
                let bs = st.and_then(|s| s.battery.as_ref());
                let value = finite(bs.map_or(capacity, |s| s.value), "battery level")?.clamp(0.0, capacity);
                Some(Battery {
                    capacity,
                    level: level_from(bs.and_then(|s| s.segment.as_ref()), value, capacity, ut),
                    low: bs.is_some_and(|s| s.low_alarm),
                    gauge: Default::default(),
                })
            }
            None => None,
        };
        let def = catalog.part(&ps.part_name).cloned();
        let cell = st.and_then(|s| s.fuel_cell.as_ref());
        let manifold = match def.as_deref().and_then(|d| d.fuel_cell.as_ref()).and_then(|c| c.manifold) {
            Some(m) => {
                let saved = cell.and_then(|c| c.manifold.as_ref());
                let value = finite(saved.map_or(m.capacity, |s| s.contents), "manifold level")?.clamp(0.0, m.capacity);
                Some(crate::world::Manifold {
                    capacity: m.capacity,
                    level: level_from(saved.and_then(|s| s.segment.as_ref()), value, m.capacity, ut),
                    refilling: cell.is_some_and(|c| c.refill_active),
                })
            }
            None => None,
        };
        // A wheel's own store (POW-22).
        let wheel = match def.as_deref().and_then(|d| d.wheel.as_ref()).map(|w| w.store_j()).filter(|c| *c > 0.0) {
            Some(capacity) => {
                let saved = st.and_then(|s| s.reaction_wheel.as_ref());
                let buffer = saved.and_then(|w| w.buffer.as_ref());
                let value = finite(buffer.map_or(capacity, |b| b.contents), "wheel store level")?.clamp(0.0, capacity);
                Some(crate::world::WheelState {
                    capacity,
                    level: level_from(buffer.and_then(|b| b.segment.as_ref()), value, capacity, ut),
                    refilling: saved.is_some_and(|w| w.refill_active),
                    empty: saved.is_some_and(|w| w.empty),
                })
            }
            None => None,
        };
        let rtg_since = match def.as_deref().and_then(|d| d.rtg_half_life) {
            Some(_) => Some(finite(st.and_then(|s| s.rtg.as_ref()).map_or(ut, |r| r.reference_ut), "RTG reference")?),
            None => None,
        };
        // A panel's or a folding radiator's unfolding.
        let unfolds = def.as_deref().and_then(|d| d.solar.as_ref().and_then(|s| s.deploy.as_ref()).or(d.radiator.as_ref().and_then(|r| r.deploy.as_ref())));
        let deploy = match unfolds {
            Some(_) => {
                let (deployed, position) = match (st.and_then(|s| s.solar_panel.as_ref()), st.and_then(|s| s.radiator.as_ref())) {
                    (Some(s), _) => (s.is_deployed, s.position.as_ref()),
                    (None, Some(r)) => (r.is_deployed, r.position.as_ref()),
                    (None, None) => (false, None),
                };
                let at = |v: f64| crate::world::Deploy { position: Level::constant(ut, v) };
                Some(match position {
                    Some(seg) => {
                        let (t, v, r) = (finite(seg.ut, "panel")?, finite(seg.value, "panel")?, finite(seg.rate, "panel")?);
                        crate::world::Deploy { position: Level { ut: t, value: v.clamp(0.0, 1.0), rate: r } }
                    }
                    None => at(if deployed { 1.0 } else { 0.0 }),
                })
            }
            None => None,
        };
        let seats = def.as_deref().map_or(0, |d| d.seats.len());
        let seat_titles = def.as_deref().map(|d| crate::craft::normalise_seat_titles(d, st.map_or(&[][..], |s| &s.seat_titles))).unwrap_or_default();
        let thermometer = def.as_deref().and_then(|d| d.thermometer_watts).map(|_| crate::science::Thermometer {
            atm_enabled: st.and_then(|s| s.thermometer.as_ref()).is_some_and(|t| t.atm_enabled),
            last: None,
        });
        let commands = match def.as_deref().and_then(|d| d.probe.as_ref()) {
            Some(probe) => {
                let saved = st.and_then(|s| s.probe.as_ref());
                let bytes = finite(saved.map_or(probe.capacity_bytes, |s| s.command_baseline_bytes), "stored commands")?.clamp(0.0, probe.capacity_bytes);
                let mut l = crate::world::Ledger { level: Level::constant(ut, bytes), capacity: probe.capacity_bytes, refill: 0.0, onboard: 0.0, decay: probe.decay_bytes_per_s };
                l.rebase(ut);
                Some(l)
            }
            None => None,
        };
        let rtg_heat = match def.as_deref().and_then(|d| d.rtg_heat.as_ref()) {
            Some(h) => {
                let saved = st.and_then(|s| s.rtg.as_ref()).and_then(|r| r.heat.as_ref());
                let cap = h.capacity_j();
                let value = finite(saved.map_or(0.0, |s| s.contents), "RTG heat")?.clamp(0.0, cap);
                Some(level_from(saved.and_then(|s| s.segment.as_ref()), value, cap, ut))
            }
            None => None,
        };
        let antenna_deploy = match def.as_deref().and_then(|d| d.antenna.as_ref()).and_then(|a| a.deploy.as_ref()) {
            Some(_) => {
                let saved = st.and_then(|s| s.antenna.as_ref());
                let at = |v: f64| crate::world::Deploy { position: Level::constant(ut, v) };
                Some(match saved.and_then(|s| s.position.as_ref()) {
                    Some(seg) => {
                        let (t, v, r) = (finite(seg.ut, "antenna")?, finite(seg.value, "antenna")?, finite(seg.rate, "antenna")?);
                        crate::world::Deploy { position: Level { ut: t, value: v.clamp(0.0, 1.0), rate: r } }
                    }
                    None => at(if saved.is_some_and(|s| s.is_deployed) { 1.0 } else { 0.0 }),
                })
            }
            None => None,
        };
        // A parachute's deployment (AERO-16); one saved with no state is
        // stowed, one saved with a stage or a share that is none is refused.
        let chute = match def.as_deref().and_then(|d| d.parachute.as_ref()) {
            Some(_) => Some(match st.and_then(|s| s.parachute.as_ref()) {
                None => crate::world::ChuteState::Stowed,
                Some(c) => match pb::ChuteStage::try_from(c.stage) {
                    Ok(pb::ChuteStage::Armed) => crate::world::ChuteState::Armed,
                    Ok(pb::ChuteStage::Semi) => crate::world::ChuteState::Semi { since: finite(c.since, "parachute")? },
                    Ok(pb::ChuteStage::Full) => {
                        if !(0.0..=1.0).contains(&c.from) {
                            return Err(SaveError::Invalid(format!("a parachute opening from a share of {}", c.from)));
                        }
                        crate::world::ChuteState::Full { since: finite(c.since, "parachute")?, from: c.from }
                    }
                    Ok(pb::ChuteStage::Stowed) => crate::world::ChuteState::Stowed,
                    Ok(pb::ChuteStage::Unspecified) | Err(_) => return Err(SaveError::Invalid(format!("parachute stage {} is not one", c.stage))),
                },
            }),
            None => None,
        };
        let leg = match def.as_deref().and_then(|d| d.leg.as_ref()) {
            Some(d) => Some(match st.and_then(|s| s.landing_leg.as_ref()) {
                None => crate::world::LegState::at_rest(ut, false),
                Some(l) => {
                    let seg = l.position.as_ref();
                    let end = if l.extend { 1.0 } else { 0.0 };
                    let far = 2.0 * d.travel_m + d.stop_m;
                    crate::world::LegState {
                        deploy: crate::world::Deploy {
                            position: Level {
                                ut: finite(seg.map_or(ut, |s| s.ut), "landing leg")?,
                                value: finite(seg.map_or(end, |s| s.value), "landing leg")?.clamp(0.0, 1.0),
                                rate: finite(seg.map_or(0.0, |s| s.rate), "landing leg")?,
                            },
                        },
                        extend: l.extend,
                        settled_out: l.settled_out,
                        out: l.out,
                        short_m: finite(l.short_m, "landing leg")?.clamp(0.0, far),
                        up_m: finite(l.up_m, "landing leg")?.clamp(0.0, far),
                        pace: finite(l.pace, "landing leg")?.clamp(0.0, 1.0),
                        power: finite(l.power, "landing leg")?.clamp(0.0, 1.0),
                        load_n: finite(l.load_n, "landing leg")?,
                        down: l.down,
                    }
                }
            }),
            None => None,
        };
        let has_antenna = def.as_deref().is_some_and(|d| d.antenna.is_some());
        let saved_ant = st.and_then(|s| s.antenna.as_ref());
        let evaporator_on = def.as_deref().is_some_and(|d| d.evaporator.is_some()) && st.and_then(|s| s.evaporator.as_ref()).is_some_and(|e| e.on);
        let unknown_state = if def.is_none() { st.cloned().map(Box::new) } else { None };
        parts.push(Part {
            id: ps.id,
            unknown_state,
            parent,
            name: ps.part_name.clone(),
            def,
            placement: Placement {
                org_pos: ps.org_pos.clone(),
                org_rot: ps.org_rot.clone(),
                attachment: ps.attachment.clone(),
            },
            tanks,
            battery,
            feeds: ps.tank_volume.as_ref().map(|tv| tv.feeds_stages.clone()).unwrap_or_default(),
            ignited: st.is_some_and(|s| s.engine.as_ref().is_some_and(|e| e.active)),
            shut_down: st.is_some_and(|s| s.engine.as_ref().is_some_and(|e| e.shut_down)),
            fired: st.is_some_and(|s| s.activated),
            fuel_cell_running: cell.is_some_and(|f| f.is_active),
            manifold,
            wheel,
            rtg_heat,
            commands,
            crew: vec![None; seats],
            seat_titles,
            files: st.and_then(|s| s.data_storage.as_ref()).map(|d| d.files.iter().map(file_from_proto).collect::<Result<Vec<_>, _>>()).transpose()?.unwrap_or_default(),
            thermometer,
            rtg_since,
            deploy,
            antenna_deploy,
            chute,
            leg,
            antenna_relay: has_antenna && saved_ant.is_some_and(|a| a.relay_mode),
            antenna_tripped: has_antenna && saved_ant.is_some_and(|a| a.tripped),
            antenna_originating: false,
            evaporator_on,
            // Never saved: off at every load (POW-21).
            test_load: false,
            thrust_fraction: 0.0,
            devices: Devices::default(),
        });
    }
    let ids: BTreeSet<u32> = parts.iter().map(|p| p.id).collect();
    if ids.len() != parts.len() {
        return invalid(format!("vessel {id}: duplicate part ids"));
    }

    let flight = state.flight.clone().unwrap_or_default();
    let k = flight.kinematics.clone().unwrap_or_default();
    let kinematics = Kinematics {
        body: k.body_index.max(0) as u32,
        position: from_v3(&k.position),
        velocity: from_v3(&k.velocity),
        rotation: from_q4(&k.rotation),
        angular_velocity: from_v3(&k.angular_velocity),
        situation: situation_from_i32(state.situation),
    };
    for x in kinematics.position.iter().chain(&kinematics.velocity) {
        finite(*x, "kinematic state")?;
    }
    let orbit = match (&flight.orbit, flight.on_rails) {
        (Some(o), true) => Some(Orbit {
            body: o.body_index.max(0) as u32,
            elements: OrbitalElements {
                semi_major_axis: finite(o.semi_major_axis, "orbit")?,
                eccentricity: finite(o.eccentricity, "orbit")?,
                inclination: finite(o.inclination, "orbit")?,
                lan: finite(o.lan, "orbit")?,
                arg_periapsis: finite(o.argument_of_periapsis, "orbit")?,
                mean_anomaly_at_epoch: finite(o.mean_anomaly_at_epoch, "orbit")?,
                epoch: match finite(o.epoch, "orbit")? {
                    e if e.abs() <= crate::core::MAX_UT => e,
                    e => return invalid(format!("vessel {id}: orbit epoch is {e}")),
                },
            },
        }),
        _ => None,
    };

    let surface = match (&flight.surface, flight.on_rails, &orbit) {
        (Some(s), true, None) => {
            let position = from_v3(&s.position);
            for x in &position {
                finite(*x, "surface position")?;
            }
            Some(SurfaceFix {
                body: s.body_index.max(0) as u32,
                position,
                rotation: from_q4(&s.rotation),
                situation: match kinematics.situation {
                    s @ (Situation::Prelaunch | Situation::Landed | Situation::Splashed) => s,
                    _ => Situation::Landed,
                },
            })
        }
        _ => None,
    };

    // The amount its capacity was worked out from, not what the tanks hold
    // now: the loaded world has the capacity the saved one had.
    let coolant = match (&state.coolant, crate::thermal::coolant_def(&parts)) {
        (Some(s), Some(def)) => {
            let litres = finite(s.litres, "coolant")?;
            let cold = finite(s.cold_j, "coolant's cold")?;
            let level = |capacity: f64| level_from(s.segment.as_ref(), cold.clamp(0.0, capacity), capacity, ut);
            match crate::thermal::Coolant::of(litres, &def, level) {
                Some(c) => Some(c),
                None => return invalid(format!("vessel {id}: {litres} litres of coolant")),
            }
        }
        _ => None,
    };
    let default_control = pb::VesselControl::default();
    let control = state.control.as_ref().unwrap_or(&default_control);
    let mut vessel = Vessel {
        id,
        bus_gauge: Default::default(),
        coolant,
        name: state.name.clone(),
        revision: 1,
        stages: stages_from_proto(&state.stages, &ids),
        next_stage_id: 0,
        parts,
        throttle: finite(
            if flight.throttle as f32 == flight.main_throttle { flight.throttle } else { flight.main_throttle as f64 },
            "throttle",
        )?
        .clamp(0.0, 1.0),
        kinematics,
        orbit,
        // Derived from the orbit and the bodies: the core works it out when
        // it takes the world on.
        trajectory: Default::default(),
        surface,
        kind: VesselKind::Debris,
        launched_ut: finite(state.launch_time, "launch time")?,
        dirty: true,
        sunlit: true,
        sunlight: 1.0,
        ambient_atm: 0.0,
        fault: None,
        assume_flown: false,
        held_for_ground: false,
        carried: None,
        placed: flight.placed,
        stood: match &flight.stood {
            Some(s) => {
                let position = from_v3(&s.position);
                for x in &position {
                    finite(*x, "where it was stood")?;
                }
                Some(crate::world::Stood { position, rotation: from_q4(&s.rotation) })
            }
            None => None,
        },
        attitude: crate::world::Attitude {
            sas: control.sas,
            sas_mode: crate::world::SasMode::Hold,
            rcs: control.rcs,
            control_point: Some(control.control_point).filter(|id| ids.contains(id)),
            frame: if control.frame == 1 { crate::world::ReferenceFrame::Orbit } else { crate::world::ReferenceFrame::Surface },
            low: !control.high,
            hold_body: control.hold_body,
            hold: control.hold.as_ref().filter(|q| [q.x, q.y, q.z, q.w].iter().all(|x| x.is_finite())).map(|q| [q.x, q.y, q.z, q.w]),
            ..Default::default()
        },
    };
    let saved_kind = kind_from_i32(state.vessel_type);
    if let Some(kind) = saved_kind {
        vessel.kind = kind;
    }
    // The body it had in the server's physics, carried on (a vessel on
    // rails has none).
    if let Some(c) = flight.carried.as_ref().filter(|_| !vessel.on_rails()) {
        let gauges: Vec<[f64; 4]> = c.gauges.iter().map(|g| [g.shown_force, g.shown_torque, g.held_force, g.held_torque]).collect();
        let com_velocity = from_v3(&c.com_velocity);
        let last_gravity = c.last_gravity.as_ref().map(|g| [g.x, g.y, g.z]);
        let numbers = gauges.iter().flatten().chain(&com_velocity).chain(last_gravity.iter().flatten()).chain(c.wings.iter().map(|w| &w.stall));
        for x in numbers {
            finite(*x, "carried motion")?;
        }
        if gauges.len() != vessel.parts.len() {
            return invalid(format!("vessel {id}: {} joint gauges for {} parts", gauges.len(), vessel.parts.len()));
        }
        vessel.carried = Some(crate::world::Carried {
            with: (vessel.kinematics, vessel.revision),
            com_velocity,
            last_gravity,
            age: c.age,
            on_ground: c.on_ground,
            gauges,
            wings: c.wings.iter().map(|w| (w.part_index, w.stall)).collect(),
        });
    }
    // Never an id one of its stages has.
    vessel.next_stage_id = flight.next_stage_id.max(vessel.stages.iter().map(|s| s.id).max().unwrap_or(0).saturating_add(1));
    Ok((vessel, saved_kind.is_some()))
}

/// A vessel's stages as saved: parts it does not have are dropped, and a
/// stage that loses all of its parts to that goes (one saved empty, added
/// by the player, stays). A stage with no id, or one another has, gets a
/// new one.
fn stages_from_proto(saved: &[pb::Stage], ids: &BTreeSet<u32>) -> Vec<crate::world::Stage> {
    let mut stages: Vec<crate::world::Stage> = Vec::new();
    let mut taken = BTreeSet::new();
    for s in saved {
        let parts: Vec<u32> = s.part_ids.iter().copied().filter(|p| ids.contains(p)).collect();
        if parts.is_empty() && !s.part_ids.is_empty() {
            continue;
        }
        let id = if s.id != 0 && taken.insert(s.id) { s.id } else { 0 };
        stages.push(crate::world::Stage { id, parts });
    }
    let mut next = saved.iter().map(|s| s.id).max().unwrap_or(0).saturating_add(1);
    for s in stages.iter_mut().filter(|s| s.id == 0) {
        s.id = crate::staging::mint(&mut next);
    }
    stages
}

/// [`from_proto_with`] the built-in fixture catalogue.
pub fn from_proto(file: &pb::SaveFile) -> Result<World, SaveError> {
    from_proto_with(Catalog::builtin(), file)
}

/// Whether a save was made on Nova's ground (or KSP's). It is the last thing
/// a save says: one that does not is not whole.
fn ground_of(file: &pb::SaveFile) -> Result<bool, SaveError> {
    file.nova_terrain.ok_or_else(|| SaveError::Invalid("it does not say which ground it was made on: it is cut short, or older than this Nova can open".to_string()))
}

/// The world a save holds. Parts and resources are resolved against
/// `catalog`; a part it does not know is kept, inert and massless, with
/// what the save says of its state (`Part::unknown_state`).
pub fn from_proto_with(catalog: &Catalog, file: &pb::SaveFile) -> Result<World, SaveError> {
    let ut = file.universal_time;
    if !(0.0..=crate::core::MAX_UT).contains(&ut) {
        return invalid(format!("universal time is {ut}"));
    }
    let game = file.game.clone().unwrap_or_default();
    let mut world = World::new(&game.title);
    world.ut = ut;
    world.clock_anchor = (finite(file.clock_anchor_ut, "clock anchor")?, file.clock_anchor_ticks);
    world.scene = scene_from_i32(game.scene);
    world.nova_terrain = ground_of(file)?;
    // The ground kept: each quad a mesh (whether it is of its body's
    // lattice the physics' checks do not ask again: it was checked when
    // KSP sent it).
    for g in &file.terrain {
        let (key, quad) = ground_quad_from_proto(g).map_err(SaveError::Invalid)?;
        world.terrain.insert(key, std::sync::Arc::new(quad));
    }
    // The pairs kept apart: one naming a vessel or collider the physics
    // lacks is ignored there. Coincident shapes overlap without limit (an
    // infinite depth).
    for k in &file.kept_apart {
        if !(k.depth_m > 0.0) {
            return invalid(format!("a pair kept apart of vessels {} and {} overlaps by {} m", k.vessel_a, k.vessel_b, k.depth_m));
        }
        world.kept_apart.push(crate::world::KeptApart {
            vessels: (k.vessel_a, k.vessel_b),
            colliders: (k.collider_a, k.collider_b),
            depth_m: k.depth_m,
            steps_left: k.steps_left.min((nova_physics::KEEP_APART_S / crate::physics::STEP_S).ceil() as u64),
        });
    }
    for e in &file.terrain_edits {
        let Some(edit) = nova_terrain::Edit::from_bytes(&e.edit) else {
            return invalid(format!("a change to the ground of body {} is not one", e.body));
        };
        // They count up from 1; there must be room for the next.
        if edit.id > u32::MAX.into() {
            return invalid(format!("a change to the ground of body {} has the id {}", e.body, edit.id));
        }
        let edits = world.terrain_edits.entry(e.body).or_default();
        if edits.last().is_some_and(|last| last.id >= edit.id) {
            return invalid(format!("the changes to the ground of body {} are not in the order of their ids", e.body));
        }
        edits.push(edit);
    }
    let mut part_ids = BTreeSet::new();
    let mut unclassified = Vec::new();
    for pv in &file.vessels {
        let (v, kind_saved) = vessel_from_proto(catalog, pv, ut)?;
        if !kind_saved {
            unclassified.push(v.id);
        }
        for p in &v.parts {
            if !part_ids.insert(p.id) {
                return invalid(format!("part id {} is used twice", p.id));
            }
        }
        if world.vessels.contains_key(&v.id) {
            return invalid(format!("vessel id {} is used twice", v.id));
        }
        world.vessels.insert(v.id, v);
    }
    if file.active_vessel_id != 0 && !world.vessels.contains_key(&file.active_vessel_id) {
        return invalid(format!("active vessel {} is not in the save", file.active_vessel_id));
    }
    world.active_vessel = file.active_vessel_id;
    // What has been received at home (SCI-8).
    for r in file.science_archive.iter().flat_map(|a| &a.records) {
        let Some(f) = &r.file else { continue };
        let f = file_from_proto(f)?;
        world.archive.insert(
            f.subject.clone(),
            crate::science::ArchiveRecord { file: f, received_at: finite(r.received_at_ut, "archive time")?, vessel: r.source_vessel_persistent_id, vessel_name: r.source_vessel_name.clone() },
        );
    }
    // The roster, and each kerbal back in their seat.
    let mut seated: Vec<(u32, u32, i32, String)> = Vec::new();
    for k in &file.crew {
        if k.name.is_empty() || world.roster.iter().any(|x| x.name == k.name) {
            return invalid(format!("kerbal {:?} is listed twice or has no name", k.name));
        }
        world.roster.push(crate::world::Kerbal {
            name: k.name.clone(),
            r#trait: crate::world::Trait::from_name(&k.r#trait),
            gender: k.gender,
            veteran: k.veteran,
            fate: if k.state == 2 || k.state == 3 { crate::world::Fate::Dead } else { crate::world::Fate::Alive },
        });
        if k.state == 1 && k.assigned_part_id != 0 {
            seated.push((k.assigned_vessel_id, k.assigned_part_id, k.seat_index, k.name.clone()));
        }
    }
    seated.sort_by_key(|s| (s.0, s.1, s.2));
    for (vessel, part, seat, name) in seated {
        let Some(p) = world.vessels.get_mut(&vessel).and_then(|v| v.part_mut(part)) else {
            return invalid(format!("{name} is in part {part} of vessel {vessel}, which the save does not have"));
        };
        let seats = p.def().map_or(0, |d| d.seats.len());
        let Some(slot) = usize::try_from(seat).ok().filter(|s| *s < seats).and_then(|s| p.crew.get_mut(s)) else {
            return invalid(format!("{name} is in seat {seat} of part {part}, which has {seats} seats"));
        };
        if slot.is_some() {
            return invalid(format!("{name} is in seat {seat} of part {part}, which someone else is in"));
        }
        *slot = Some(name);
    }
    // A vessel whose kind the save does not give, from its parts and crew.
    for id in unclassified {
        if let Some(v) = world.vessels.get_mut(&id) {
            v.kind = v.classify(&world.roster);
        }
    }
    if let Some(d) = &file.editor_craft {
        let doc = CraftDoc::from_proto(catalog, d).map_err(SaveError::Invalid)?;
        for p in &doc.parts {
            if !part_ids.insert(p.id) {
                return invalid(format!("part id {} is used twice", p.id));
            }
        }
        world.editor = Some(doc);
    }
    // Counters must be past every id in use, whatever the file says.
    let max_vessel = world.vessels.keys().max().copied().unwrap_or(0);
    let max_part = part_ids.iter().max().copied().unwrap_or(0);
    world.next_vessel_id = file.next_vessel_id.max(max_vessel.saturating_add(1)).max(1);
    world.next_part_id = file.next_part_id.max(max_part.saturating_add(1)).max(1);
    Ok(world)
}

pub fn decode(bytes: &[u8]) -> Result<World, SaveError> {
    decode_with(Catalog::builtin(), bytes)
}

pub fn decode_with(catalog: &Catalog, bytes: &[u8]) -> Result<World, SaveError> {
    from_proto_with(catalog, &pb::SaveFile::decode(bytes).map_err(SaveError::Decode)?)
}

/// [`decode_with`], for a core on Nova's own ground (`nova_terrain`) or on
/// KSP's: every way into a game goes through here, and a world of the other
/// ground is refused, whatever is in it.
pub fn decode_on(catalog: &Catalog, bytes: &[u8], nova_terrain: bool) -> Result<World, SaveError> {
    let file = pb::SaveFile::decode(bytes).map_err(SaveError::Decode)?;
    let nova = ground_of(&file)?;
    if nova != nova_terrain {
        return Err(SaveError::OtherGround { nova });
    }
    from_proto_with(catalog, &file)
}

/// Save names become file names: keep them to something safe on every
/// platform.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' '))
        && name.trim() == name
}

/// Writes `bytes` to `path` atomically: a temporary file in the same
/// directory, flushed, then renamed over the target.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), SaveError> {
    let dir = path.parent().ok_or_else(|| SaveError::Invalid(format!("{} has no directory", path.display())))?;
    fs::create_dir_all(dir).map_err(SaveError::Io)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp{}", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp);
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(SaveError::Io)
}

/// Why a file is set aside: what its new name says of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Aside {
    /// This server cannot open it.
    Unreadable,
    /// A sound file of another game's.
    Old,
}

impl Aside {
    /// What follows the file's whole name, before a number. The name then
    /// ends in no extension the server looks for, so the file is never
    /// opened or written to again under it.
    fn suffix(self) -> &'static str {
        match self {
            Aside::Unreadable => ".unreadable-",
            Aside::Old => ".old-",
        }
    }
}

/// The number at the end of the name [`set_aside`] gives a file of
/// `extension`; none if `file` is not one.
pub fn aside_number(file: &str, extension: &str) -> Option<u32> {
    [Aside::Unreadable, Aside::Old].iter().find_map(|why| {
        let (name, n) = file.rsplit_once(why.suffix())?;
        name.ends_with(&format!(".{extension}")).then(|| n.parse().ok())?
    })
}

/// Keep the file at `path` under a new name beside it (the first number
/// free), replacing nothing: that name. On an error it is where it was.
pub fn set_aside(path: &Path, why: Aside) -> std::io::Result<String> {
    // A look first, so that a missing file claims no name.
    let is_dir = fs::symlink_metadata(path)?.is_dir();
    let (kept, to) = claim_beside(path, why, is_dir)?;
    match fs::rename(path, &to) {
        Ok(()) => Ok(kept),
        Err(e) => {
            let _ = if is_dir { fs::remove_dir(&to) } else { fs::remove_file(&to) };
            Err(e)
        }
    }
}

/// Write a save under a name beside `path`, as [`set_aside`] names the file
/// there, which stays as it is: that name.
pub fn write_beside(path: &Path, why: Aside, bytes: &[u8]) -> Result<String, SaveError> {
    fs::create_dir_all(path.parent().unwrap_or(Path::new(""))).map_err(SaveError::Io)?;
    let (kept, to) = claim_beside(path, why, false).map_err(SaveError::Io)?;
    match write_atomic(&to, bytes) {
        Ok(()) => Ok(kept),
        Err(e) => {
            let _ = fs::remove_file(&to);
            Err(e)
        }
    }
}

/// The first free name beside `path`, taken by an empty file (or directory).
fn claim_beside(path: &Path, why: Aside, is_dir: bool) -> std::io::Result<(String, std::path::PathBuf)> {
    let name = path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?.to_string_lossy().into_owned();
    for n in 1..=u32::MAX {
        let kept = format!("{name}{}{n}", why.suffix());
        let to = path.with_file_name(&kept);
        // The name is claimed before the rename, which would replace a file
        // there: made anew, it is nobody else's.
        let claimed = if is_dir { fs::create_dir(&to) } else { fs::File::create_new(&to).map(drop) };
        match claimed {
            Ok(()) => return Ok((kept, to)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::ErrorKind::AlreadyExists.into())
}

/// What tells whether a file has been written since: its size and time.
/// `None` where the file system does not say.
pub type Stamp = Option<(u64, std::time::SystemTime)>;

pub fn stamp(path: &Path) -> Stamp {
    let m = fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()?))
}

pub fn read(path: &Path) -> Result<World, SaveError> {
    read_with(Catalog::builtin(), path)
}

pub fn read_with(catalog: &Catalog, path: &Path) -> Result<World, SaveError> {
    decode_with(catalog, &fs::read(path).map_err(SaveError::Io)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::Sims;
    use crate::world::subtree;

    fn bodies() -> nova_sim::Ephemeris {
        nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies())
    }

    fn kin() -> Kinematics {
        Kinematics {
            body: 1,
            position: [600_075.0, 12.5, -3.25],
            velocity: [1.5, 174.9, 0.0],
            rotation: [0.1, 0.2, 0.3, 0.9],
            angular_velocity: [0.0, 0.0, 2.9e-4],
            situation: Situation::Flying,
        }
    }

    /// A world with some history: mid-burn, staged, one vessel on rails;
    /// a part whose stage has fired, and the player's own firing order
    /// (reordered, with an empty stage added) and feed marks, one of them
    /// naming no stage (specs/design/staging.md STAGE-40, STAGE-41,
    /// STAGE-21, STAGE-42).
    fn world() -> World {
        let mut w = World::new("Test Game");
        w.ut = 500.0;
        w.scene = Scene::Flight;
        let v = w.launch("two-stage", kin()).unwrap();
        w.active_vessel = v;
        {
            let vessel = w.vessels.get_mut(&v).unwrap();
            let booster = vessel.parts.iter_mut().find(|p| p.name == "boosterEngine").unwrap();
            booster.ignited = true;
            booster.fired = true;
            vessel.throttle = 0.5;
            // The upper engine was lit and shut down again (ENG-11).
            let upper = vessel.parts.iter_mut().find(|p| p.name == "vacEngine").unwrap();
            upper.ignited = true;
            upper.shut_down = true;
            vessel.stages.remove(0);
        }
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 520.0);
        let decoupler = w.vessels[&v].parts.iter().find(|p| p.is_decoupler()).unwrap().id;
        let set = subtree(&w.vessels[&v], decoupler);
        let debris = w.split(v, &[(set, None)]).unwrap()[0];
        {
            let vessel = w.vessels.get_mut(&v).unwrap();
            let added = crate::staging::mint(&mut vessel.next_stage_id);
            vessel.stages.push(crate::staging::Stage { id: added, parts: vec![] });
            vessel.stages.reverse();
            vessel.parts.iter_mut().find(|p| p.name == "cryoTank").unwrap().feeds = vec![crate::world::NO_STAGE, 0];
        }
        let d = w.vessels.get_mut(&debris).unwrap();
        d.orbit = Some(Orbit { body: 1, elements: OrbitalElements::circular(700_000.0) });
        // The flown vessel in the server's physics, with what its body
        // carries from step to step; and where the clock counts from.
        let flown = w.vessels.get_mut(&v).unwrap();
        flown.carried = Some(crate::world::Carried {
            with: (flown.kinematics, flown.revision),
            com_velocity: [1.25, 175.0, -0.5],
            last_gravity: Some([-9.75, 0.0, 0.125]),
            age: 123,
            on_ground: true,
            gauges: flown.parts.iter().enumerate().map(|(i, _)| [0.1 * i as f64, 0.2, 0.3, 0.4]).collect(),
            wings: [(2, 0.5), (3, 0.0)].into_iter().collect(),
        });
        flown.stood = Some(crate::world::Stood { position: [600_000.5, 1.25, -2.0], rotation: [0.0, 0.6, 0.0, 0.8] });
        w.clock_anchor = (480.0, 1_000);
        w
    }

    /// What a save must preserve: everything except what the simulation
    /// recomputes from it (activities, thrust, sunlight, ambient pressure) and the structure
    /// revision (per session). Store segments are preserved to the bit.
    fn comparable(mut w: World) -> World {
        for v in w.vessels.values_mut() {
            v.revision = 1;
            if let Some(c) = &mut v.carried {
                c.with.1 = 1;
            }
            v.dirty = true;
            v.sunlit = true;
            v.sunlight = 1.0;
            v.ambient_atm = 0.0;
            for p in &mut v.parts {
                p.thrust_fraction = 0.0;
                p.devices = Devices::default();
                for t in &mut p.tanks {
                    t.boiloff_rate = 0.0;
                    for c in &mut t.cooler_stages {
                        c.activity = 0.0;
                    }
                }
            }
        }
        w
    }

    #[test]
    fn a_save_round_trips_the_world() {
        let w = world();
        // What the fixture is for: a fired part, an empty stage first in
        // the order, and a mark naming no stage are all there to keep.
        let v = &w.vessels[&w.active_vessel];
        assert!(v.stages.len() >= 2 && v.stages[0].parts.is_empty(), "{:?}", v.stages);
        assert!(v.parts.iter().any(|p| p.feeds.contains(&crate::world::NO_STAGE)));
        assert!(w.vessels.values().flat_map(|v| &v.parts).any(|p| p.fired));
        let loaded = decode(&encode(&w)).unwrap();
        assert_eq!(loaded, comparable(w.clone()));
        // And is stable: saving what was loaded gives the same bytes.
        assert_eq!(encode(&loaded), encode(&w));
    }

    #[test]
    fn therm_7_a_loaded_world_with_warm_coolant_continues_exactly_as_the_saved_one() {
        use crate::power_tests::{coolant_tank, launch, part};
        let craft = vec![part("probeCore", None), part("hotRtg", Some(0)), coolant_tank(0, 100.0, 70.0), coolant_tank(0, 100.0, 1.0 / 3.0)];
        let (mut w, v) = launch(Catalog::builtin(), craft, true);
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 1000.0);
        // A piece's coolant has been worked out again: that is saved too.
        let last = *w.vessels[&v].part_ids().last().unwrap();
        w.split(v, &[(vec![last], None)]).unwrap();
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 2000.0);
        let c = w.vessels[&v].coolant.unwrap();
        assert!(c.cold.rate < 0.0 && crate::thermal::warm_share(&c, 2000.0) > 0.0, "it is warming: {c:?}");

        let mut loaded = decode(&encode(&w)).unwrap();
        for (id, vessel) in &w.vessels {
            assert_eq!(loaded.vessels[id].coolant, vessel.coolant, "to the bit");
        }
        let mut loaded_sims = Sims::new();
        loaded_sims.sync(&mut loaded, &bodies());
        for ut in [2000.0, 2500.0, 1.0e5, 2.0e5, 1.0e6] {
            sims.advance(&mut w, &bodies(), ut);
            loaded_sims.advance(&mut loaded, &bodies(), ut);
            for (id, vessel) in &w.vessels {
                assert_eq!(loaded.vessels[id].coolant, vessel.coolant, "at {ut}");
                assert_eq!(loaded.vessels[id].parts, vessel.parts, "at {ut}");
            }
            assert_eq!(encode(&loaded), encode(&w), "at {ut}");
        }
        assert_eq!(crate::thermal::warm_share(&w.vessels[&v].coolant.unwrap(), w.ut), 1.0);
    }

    #[test]
    fn damaged_coolant_is_an_error_or_none_not_a_panic() {
        use crate::power_tests::{coolant_tank, launch, part};
        let (w, _) = launch(Catalog::builtin(), vec![part("probeCore", None), coolant_tank(0, 100.0, 70.0)], true);
        let good = to_proto(&w);
        let load = |f: &dyn Fn(&mut pb::CoolantState)| {
            let mut file = good.clone();
            f(file.vessels[0].state.as_mut().unwrap().coolant.as_mut().unwrap());
            from_proto(&file).map(|w| w.vessels.values().next().unwrap().coolant)
        };
        assert_eq!(load(&|_| {}).unwrap(), w.vessels.values().next().unwrap().coolant);
        for bad in [f64::NAN, f64::INFINITY] {
            assert!(load(&|c| c.litres = bad).is_err());
            assert!(load(&|c| c.cold_j = bad).is_err());
        }
        assert!(load(&|c| c.litres = 1.0e306).is_err(), "a capacity that is no number");
        assert!(load(&|c| c.litres = -1.0).is_err());
        let c = load(&|c| c.cold_j = 1.0e300).unwrap().unwrap();
        assert_eq!(c.cold.at(0.0, f64::INFINITY), c.capacity_j, "no colder than cold");
        // Coolant with no tank to be in is none.
        let mut file = good.clone();
        file.vessels[0].structure.as_mut().unwrap().parts[1].tank_volume = None;
        assert_eq!(from_proto(&file).unwrap().vessels.values().next().unwrap().coolant, None);
    }

    #[test]
    fn the_structure_hash_changes_with_structure_and_configuration_but_not_with_state() {
        let mut w = world();
        let v = w.active_vessel;
        let h0 = structure_hash(&w.vessels[&v]);
        {
            let vessel = w.vessels.get_mut(&v).unwrap();
            vessel.throttle = 1.0;
            vessel.kinematics.position[0] += 100.0;
            vessel.dirty = true;
        }
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 600.0);
        assert_eq!(structure_hash(&w.vessels[&v]), h0, "state is not structure");

        let last = *w.vessels[&v].part_ids().last().unwrap();
        w.split(v, &[(vec![last], None)]).unwrap();
        assert_ne!(structure_hash(&w.vessels[&v]), h0, "a part left");
    }

    #[test]
    fn damaged_saves_are_errors_not_panics() {
        assert!(decode(&[0xff, 0xff, 0xff]).is_err());
        let good = to_proto(&world());

        let mut f = good.clone();
        f.vessels[0].structure.as_mut().unwrap().parts[1].parent_index = 7;
        assert!(from_proto(&f).is_err(), "parent after child");

        let mut f = good.clone();
        f.vessels[0].structure.as_mut().unwrap().parts[1].id = f.vessels[0].structure.as_ref().unwrap().parts[0].id;
        assert!(from_proto(&f).is_err(), "duplicate part id");

        let mut f = good.clone();
        f.vessels[1].structure.as_mut().unwrap().persistent_id = f.vessels[0].structure.as_ref().unwrap().persistent_id;
        assert!(from_proto(&f).is_err(), "duplicate vessel id");

        let mut f = good.clone();
        f.active_vessel_id = 999;
        assert!(from_proto(&f).is_err(), "active vessel missing");

        for ut in [f64::NAN, f64::INFINITY, -1.0, 1.0e300] {
            let mut f = good.clone();
            f.universal_time = ut;
            assert!(from_proto(&f).is_err(), "UT {ut}");
        }

        let mut f = good.clone();
        f.vessels[1].state.as_mut().unwrap().flight.as_mut().unwrap().orbit.as_mut().unwrap().epoch = -1.0e300;
        assert!(from_proto(&f).is_err(), "an orbit from before time");

        // A segment that does not give the saved amount is ignored, not
        // believed: the store starts from the amount.
        let amount = good.vessels[0].state.as_ref().unwrap().parts[2].tank_volume.as_ref().unwrap().tanks[0].amount;
        for bad in [(f64::NAN, 1.0, 0.0), (0.0, amount + 5.0, 0.0), (1.0e9, amount, -1.0), (0.0, -3.0, 0.001), (0.0, amount, f64::NAN)] {
            let mut f = good.clone();
            f.vessels[0].state.as_mut().unwrap().parts[2].tank_volume.as_mut().unwrap().tanks[0].segment =
                Some(pb::StoreSegment { ut: bad.0, value: bad.1, rate: bad.2 });
            let w = from_proto(&f).unwrap();
            let level = w.vessels.values().next().unwrap().parts[2].tanks[0].level;
            assert_eq!(level, Level::constant(w.ut, amount), "{bad:?}");
        }

        let mut f = good.clone();
        f.vessels[0].state.as_mut().unwrap().parts[2].tank_volume.as_mut().unwrap().tanks[0].amount = f64::INFINITY;
        assert!(from_proto(&f).is_err());

        // Counters that would reuse ids are corrected, not trusted.
        let mut f = good.clone();
        f.next_part_id = 1;
        f.next_vessel_id = 0;
        let w = from_proto(&f).unwrap();
        assert!(w.next_part_id > w.vessels.values().flat_map(|v| v.part_ids()).max().unwrap());
        assert!(w.next_vessel_id > *w.vessels.keys().max().unwrap());

        // Truncation anywhere is survivable.
        let bytes = good.encode_to_vec();
        for cut in (0..bytes.len()).step_by(7) {
            let _ = decode(&bytes[..cut]);
        }
    }

    /// The ground is the file's to say, and the last thing it says: one cut
    /// short is damaged, never the other ground's.
    #[test]
    fn a_save_cut_short_is_of_no_ground() {
        for nova in [false, true] {
            let mut w = world();
            w.nova_terrain = nova;
            let bytes = encode(&w);
            for on in [false, true] {
                assert_eq!(decode_on(Catalog::builtin(), &bytes, on).is_ok(), on == nova, "made on Nova's {nova}, opened on it {on}");
                for cut in 0..bytes.len() {
                    let e = decode_on(Catalog::builtin(), &bytes[..cut], on).expect_err("cut short");
                    assert!(!matches!(e, SaveError::OtherGround { .. }), "{cut} of {} bytes: {e}", bytes.len());
                }
            }
        }
    }

    /// A part whose definition is gone does nothing, but what it held is the
    /// player's, for the day the definition is back.
    #[test]
    fn a_part_without_its_definition_keeps_its_state() {
        let mut before = to_proto(&world());
        for v in &mut before.vessels {
            for p in &mut v.structure.as_mut().unwrap().parts {
                p.part_name = format!("gone-{}", p.part_name);
            }
        }
        // Kerbals sit in parts with seats: a save with one in a part
        // without is refused, not opened.
        for k in &mut before.crew {
            (k.state, k.assigned_part_id, k.assigned_vessel_id) = (0, 0, 0);
        }
        let after = to_proto(&from_proto(&before).unwrap());
        let states = |f: &pb::SaveFile| f.vessels.iter().map(|v| v.state.clone().unwrap().parts).collect::<Vec<_>>();
        assert!(states(&before).iter().flatten().any(|p| p.engine.is_some_and(|e| e.active)), "an engine burns in it");
        assert_eq!(states(&after), states(&before));
    }

    #[test]
    fn writes_are_atomic_and_names_are_checked() {
        let dir = std::env::temp_dir().join(format!("nova-save-test-{}", std::process::id()));
        let path = dir.join("saves").join("a.nvs");
        let w = world();
        write_atomic(&path, &encode(&w)).unwrap();
        write_atomic(&path, &encode(&w)).unwrap();
        assert_eq!(read(&path).unwrap(), comparable(w));
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "no temporary files left behind");
        let _ = fs::remove_dir_all(&dir);

        assert!(valid_name("quicksave"));
        assert!(valid_name("My Save 2"));
        for bad in ["", "../x", "a/b", "a\\b", " lead", "nul\0", "x.nvs"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }
}
