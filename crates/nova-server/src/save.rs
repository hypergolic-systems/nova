//! The world to and from the persistence schema (`proto/nova.proto`), and
//! save files on disk.
//!
//! A save is the world at one UT. Store levels are written as their values
//! at that UT; rates are not saved, they are recomputed by solving after a
//! load. Loading validates everything it reads: a damaged file is an error,
//! never a panic.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use nova_proto::save as pb;
use nova_sim::OrbitalElements;
use prost::Message;
use sha2::{Digest, Sha256};

use crate::world::{
    Battery, Kinematics, Level, Orbit, Part, PartKinematics, Scene, Situation, Tank, Vessel, World,
};

#[derive(Debug)]
pub enum SaveError {
    Io(std::io::Error),
    Decode(prost::DecodeError),
    Invalid(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::Io(e) => write!(f, "{e}"),
            SaveError::Decode(e) => write!(f, "not a Nova save: {e}"),
            SaveError::Invalid(m) => write!(f, "invalid save: {m}"),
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
                tank_volume: (!p.tanks.is_empty()).then(|| pb::TankVolumeStructure {
                    volume: p.tanks.iter().map(|t| t.capacity).sum(),
                    max_rate: 0.0,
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
        situation: situation_to_i32(k.situation),
        stages: v.stages.iter().map(|s| pb::Stage { part_ids: s.clone() }).collect(),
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
                        })
                        .collect(),
                }),
                battery: p.battery.as_ref().map(|b| pb::BatteryState { value: b.level.at(ut, b.capacity) }),
                engine: p
                    .def()
                    .is_some_and(|d| d.engine.is_some())
                    .then_some(pb::EngineState { active: p.ignited }),
                activated: p.ignited,
                ..Default::default()
            })
            .collect(),
        flight: Some(pb::FlightState {
            main_throttle: v.throttle as f32,
            current_stage: v.stages.len() as i32,
            on_rails: v.orbit.is_some(),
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
                parts: v
                    .part_kinematics
                    .iter()
                    .map(|pk| pb::PartKinematics {
                        id: pk.part,
                        position: v3(pk.position),
                        velocity: v3(pk.velocity),
                        rotation: q4(pk.rotation),
                    })
                    .collect(),
            }),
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
        ..Default::default()
    }
}

pub fn encode(world: &World) -> Vec<u8> {
    to_proto(world).encode_to_vec()
}

fn vessel_from_proto(pv: &pb::Vessel, ut: f64) -> Result<Vessel, SaveError> {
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
                let mut tank = Tank {
                    resource: t.resource.clone(),
                    capacity,
                    tier: t.insulation,
                    cooling_stage: 0,
                    level: Level::constant(ut, amount),
                    boiloff_rate: 0.0,
                };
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
                let value = st.and_then(|s| s.battery.as_ref()).map_or(capacity, |s| s.value);
                Some(Battery { capacity, level: Level::constant(ut, finite(value, "battery level")?.clamp(0.0, capacity)) })
            }
            None => None,
        };
        parts.push(Part {
            id: ps.id,
            parent,
            name: ps.part_name.clone(),
            tanks,
            battery,
            ignited: st.is_some_and(|s| s.engine.as_ref().is_some_and(|e| e.active)),
            thrust_fraction: 0.0,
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
                epoch: finite(o.epoch, "orbit")?,
            },
        }),
        _ => None,
    };

    Ok(Vessel {
        id,
        name: state.name.clone(),
        revision: 1,
        stages: state
            .stages
            .iter()
            .map(|s| s.part_ids.iter().copied().filter(|p| ids.contains(p)).collect::<Vec<_>>())
            .filter(|s| !s.is_empty())
            .collect(),
        parts,
        throttle: finite(flight.main_throttle as f64, "throttle")?.clamp(0.0, 1.0),
        kinematics,
        part_kinematics: k
            .parts
            .iter()
            .filter(|p| ids.contains(&p.id))
            .map(|p| PartKinematics {
                part: p.id,
                position: from_v3(&p.position),
                velocity: from_v3(&p.velocity),
                rotation: from_q4(&p.rotation),
            })
            .collect(),
        orbit,
        static_pressure_kpa: 0.0,
        dirty: true,
    })
}

pub fn from_proto(file: &pb::SaveFile) -> Result<World, SaveError> {
    let ut = file.universal_time;
    if !ut.is_finite() {
        return invalid(format!("universal time is {ut}"));
    }
    let game = file.game.clone().unwrap_or_default();
    let mut world = World::new(&game.title);
    world.ut = ut;
    world.scene = scene_from_i32(game.scene);
    let mut part_ids = BTreeSet::new();
    for pv in &file.vessels {
        let v = vessel_from_proto(pv, ut)?;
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
    // Counters must be past every id in use, whatever the file says.
    let max_vessel = world.vessels.keys().max().copied().unwrap_or(0);
    let max_part = part_ids.iter().max().copied().unwrap_or(0);
    world.next_vessel_id = file.next_vessel_id.max(max_vessel.saturating_add(1)).max(1);
    world.next_part_id = file.next_part_id.max(max_part.saturating_add(1)).max(1);
    Ok(world)
}

pub fn decode(bytes: &[u8]) -> Result<World, SaveError> {
    from_proto(&pb::SaveFile::decode(bytes).map_err(SaveError::Decode)?)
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

pub fn read(path: &Path) -> Result<World, SaveError> {
    decode(&fs::read(path).map_err(SaveError::Io)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources;
    use crate::world::subtree;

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

    /// A world with some history: mid-burn, staged, one vessel on rails.
    fn world() -> World {
        let mut w = World::new("Test Game");
        w.ut = 500.0;
        w.scene = Scene::Flight;
        let v = w.launch("two-stage", kin()).unwrap();
        w.active_vessel = v;
        {
            let vessel = w.vessels.get_mut(&v).unwrap();
            vessel.parts.iter_mut().find(|p| p.name == "boosterEngine").unwrap().ignited = true;
            vessel.throttle = 0.5;
            vessel.stages.remove(0);
            resources::solve(vessel, 500.0);
            resources::advance(vessel, 500.0, 520.0);
        }
        w.ut = 520.0;
        let decoupler = w.vessels[&v].parts.iter().find(|p| p.is_decoupler()).unwrap().id;
        let set = subtree(&w.vessels[&v], decoupler);
        let debris = w.split(v, &[(set, None)]).unwrap()[0];
        let d = w.vessels.get_mut(&debris).unwrap();
        d.orbit = Some(Orbit { body: 1, elements: OrbitalElements::circular(700_000.0) });
        d.part_kinematics.push(PartKinematics {
            part: decoupler,
            position: [0.0, 1.0, 2.0],
            velocity: [0.1, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
        });
        w
    }

    /// What a save must preserve: everything except rates (recomputed) and
    /// the structure revision (per session).
    fn comparable(mut w: World) -> World {
        let ut = w.ut;
        for v in w.vessels.values_mut() {
            v.revision = 1;
            v.dirty = true;
            for p in &mut v.parts {
                p.thrust_fraction = 0.0;
                for t in &mut p.tanks {
                    t.level = Level::constant(ut, t.level.at(ut, t.capacity));
                    t.boiloff_rate = 0.0;
                }
                if let Some(b) = &mut p.battery {
                    b.level = Level::constant(ut, b.level.at(ut, b.capacity));
                }
            }
        }
        w
    }

    #[test]
    fn a_save_round_trips_the_world() {
        let w = world();
        let loaded = decode(&encode(&w)).unwrap();
        assert_eq!(loaded, comparable(w.clone()));
        // And is stable: saving what was loaded gives the same bytes.
        assert_eq!(encode(&loaded), encode(&w));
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
            resources::advance(vessel, 520.0, 600.0);
        }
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

        let mut f = good.clone();
        f.universal_time = f64::NAN;
        assert!(from_proto(&f).is_err());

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
