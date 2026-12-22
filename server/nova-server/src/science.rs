//! Science (specs/design/science.md): data storage, the thermometer's
//! atmospheric profile, and the files it makes. The world holds it all as
//! plain data (`world::Part::files`, `world::Part::thermometer`,
//! `World::archive`); this module is the rules.
//!
//! Transmission home is the core's (`Core::sync_science`): a complete file
//! goes home as a comms packet, one at a time per vessel, and the archive
//! keeps the best of each subject.

use crate::world::{Part, Vessel};

/// The atmospheric profile's experiment id.
pub const ATM_PROFILE: &str = "atm-profile";
/// What one atmospheric profile file is, bytes (SCI-2).
pub const ATM_PROFILE_BYTES: f64 = 1000.0;
/// No profile is taken below this, metres above the surface (SCI-5).
pub const SURFACE_FLOOR_M: f64 = 1000.0;
/// Fidelity at which a file is complete.
pub const COMPLETE: f64 = 0.999;

/// A body's atmospheric layers, by the altitude each tops out at, metres
/// (SCI-5). The old design's table.
pub fn layers(body: &str) -> &'static [(&'static str, f64)] {
    match body {
        "Kerbin" => &[("troposphere", 18_000.0), ("stratosphere", 45_000.0), ("mesosphere", 70_000.0)],
        "Eve" => &[("troposphere", 30_000.0), ("stratosphere", 60_000.0), ("mesosphere", 90_000.0)],
        "Duna" => &[("troposphere", 15_000.0), ("stratosphere", 35_000.0), ("mesosphere", 50_000.0)],
        "Jool" => &[("troposphere", 50_000.0), ("stratosphere", 120_000.0), ("mesosphere", 200_000.0)],
        "Laythe" => &[("troposphere", 15_000.0), ("stratosphere", 35_000.0), ("mesosphere", 50_000.0)],
        _ => &[],
    }
}

/// The layer `altitude` is in, with its bottom and top; `None` below the
/// surface floor or above the atmosphere.
pub fn layer_at(body: &str, altitude: f64) -> Option<(&'static str, f64, f64)> {
    if altitude < SURFACE_FLOOR_M {
        return None;
    }
    let mut bottom = SURFACE_FLOOR_M;
    for &(name, top) in layers(body) {
        if altitude < top {
            return Some((name, bottom, top));
        }
        bottom = top;
    }
    None
}

/// The bounds of a layer by name.
pub fn layer_bounds(body: &str, layer: &str) -> Option<(f64, f64)> {
    let mut bottom = SURFACE_FLOOR_M;
    for &(name, top) in layers(body) {
        if name == layer {
            return Some((bottom, top));
        }
        bottom = top;
    }
    None
}

pub fn subject(experiment: &str, body: &str, variant: &str) -> String {
    format!("{experiment}@{body}:{variant}")
}

/// One observation kept in a data storage (SCI-2).
#[derive(Clone, Debug, PartialEq)]
pub struct ScienceFile {
    pub subject: String,
    pub experiment: String,
    pub body: String,
    /// The layer, for a profile.
    pub variant: String,
    pub fidelity: f64,
    pub produced_at: f64,
    pub instrument: String,
    pub min_alt: f64,
    pub max_alt: f64,
    pub complete: bool,
    /// What it takes of its storage, bytes: reserved whole when made.
    pub bytes: f64,
}

impl ScienceFile {
    fn widen(&mut self, altitude: f64) {
        self.min_alt = self.min_alt.min(altitude);
        self.max_alt = self.max_alt.max(altitude);
        if let Some((bottom, top)) = layer_bounds(&self.body, &self.variant) {
            self.fidelity = ((self.max_alt - self.min_alt) / (top - bottom)).clamp(0.0, 1.0);
        }
        if self.fidelity >= COMPLETE {
            self.fidelity = 1.0;
            self.complete = true;
        }
    }
}

/// A thermometer's state (SCI-4): whether its profile is on, and the
/// layer it was last in, with the altitude.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Thermometer {
    pub atm_enabled: bool,
    pub last: Option<(String, String, f64)>,
}

/// Bytes a storage part has free.
pub fn free(part: &Part) -> f64 {
    part.def().and_then(|d| d.data_storage_bytes).unwrap_or(0.0) - part.files.iter().map(|f| f.bytes).sum::<f64>()
}

/// Where a file of `subject` goes on `vessel` (SCI-3): the storage that
/// holds that subject already, else the first with room for `bytes`.
fn storage_for(vessel: &Vessel, subject: &str, bytes: f64) -> Option<usize> {
    let storages = || vessel.parts.iter().enumerate().filter(|(_, p)| p.def().is_some_and(|d| d.data_storage_bytes.is_some()));
    storages().find(|(_, p)| p.files.iter().any(|f| f.subject == subject)).map(|(i, _)| i).or_else(|| storages().find(|(_, p)| free(p) >= bytes).map(|(i, _)| i))
}

/// Discard what is stored of `subject` (SCI-6: a profile is one unbroken
/// observation, so switching it on starts it again).
pub fn discard(vessel: &mut Vessel, subject: &str) -> bool {
    let mut any = false;
    for p in &mut vessel.parts {
        let before = p.files.len();
        p.files.retain(|f| f.subject != subject || f.complete);
        any |= p.files.len() != before;
    }
    any
}

/// The subject a thermometer on `vessel` would observe now, if any.
pub fn atm_subject(body: &str, altitude: f64) -> Option<String> {
    layer_at(body, altitude).map(|(layer, _, _)| subject(ATM_PROFILE, body, layer))
}

/// Widen the profile of the layer `altitude` is in, for each thermometer of
/// `vessel` that is on (SCI-5). Crossing into another layer since the last
/// observation, each of the two layers' files reaches the boundary between
/// them. Whether anything changed.
pub fn observe(vessel: &mut Vessel, body: &str, altitude: f64, ut: f64) -> bool {
    let mut changed = false;
    let probes: Vec<usize> =
        vessel.parts.iter().enumerate().filter(|(_, p)| p.thermometer.as_ref().is_some_and(|t| t.atm_enabled)).map(|(i, _)| i).collect();
    for ti in probes {
        let instrument = vessel.parts[ti].title().to_string();
        let last = vessel.parts[ti].thermometer.as_ref().and_then(|t| t.last.clone());
        let now = layer_at(body, altitude);
        // The boundary crossed since the last observation, if one was.
        if let (Some((lb, ll, la)), Some((layer, bottom, top))) = (&last, now) {
            if lb == body && ll != layer {
                let edge = if altitude > *la { bottom } else { top };
                changed |= record(vessel, body, ll, edge, ut, &instrument);
                changed |= record(vessel, body, layer, edge, ut, &instrument);
            }
        }
        if let Some((layer, _, _)) = now {
            changed |= record(vessel, body, layer, altitude, ut, &instrument);
        }
        if let Some(t) = vessel.parts[ti].thermometer.as_mut() {
            t.last = now.map(|(layer, _, _)| (body.to_string(), layer.to_string(), altitude));
        }
    }
    changed
}

/// Widen the file of one layer to `altitude`, making it if there is room.
fn record(vessel: &mut Vessel, body: &str, layer: &str, altitude: f64, ut: f64, instrument: &str) -> bool {
    let subject = subject(ATM_PROFILE, body, layer);
    let Some(si) = storage_for(vessel, &subject, ATM_PROFILE_BYTES) else { return false };
    let files = &mut vessel.parts[si].files;
    match files.iter_mut().find(|f| f.subject == subject) {
        Some(f) if f.complete => false,
        Some(f) => {
            let before = (f.min_alt, f.max_alt);
            f.widen(altitude);
            before != (f.min_alt, f.max_alt)
        }
        None => {
            let mut f = ScienceFile {
                subject,
                experiment: ATM_PROFILE.to_string(),
                body: body.to_string(),
                variant: layer.to_string(),
                fidelity: 0.0,
                produced_at: ut,
                instrument: instrument.to_string(),
                min_alt: altitude,
                max_alt: altitude,
                complete: false,
                bytes: ATM_PROFILE_BYTES,
            };
            f.widen(altitude);
            files.push(f);
            true
        }
    }
}

/// What the game has received at home of one subject: its best (SCI-8).
#[derive(Clone, Debug, PartialEq)]
pub struct ArchiveRecord {
    pub file: ScienceFile,
    pub received_at: f64,
    pub vessel: u32,
    pub vessel_name: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Catalog, CraftDef, CraftPart, PartDef};
    use crate::world::{Kinematics, Situation, VesselId, World};
    use std::sync::Arc;

    /// A probe with a thermometer and a storage of `bytes`, launched.
    fn probe(bytes: f64) -> (World, VesselId) {
        let mut c = Catalog::builtin().clone();
        c.insert_part_for_test(Arc::new(PartDef { name: "core".into(), title: "Core".into(), dry_mass: 100.0, command: true, data_storage_bytes: Some(bytes), ..Default::default() }));
        c.insert_part_for_test(Arc::new(PartDef { name: "thermo".into(), title: "2HOT Thermometer".into(), dry_mass: 5.0, thermometer_watts: Some(10.0), ..Default::default() }));
        let part = |name: &str, parent: Option<usize>| CraftPart { part: name.into(), parent, stage: None, feeds: vec![], placement: Default::default(), tanks: None, antenna_relay: false, legs_extended: false, shape: Default::default(), seat_titles: Vec::new(), source: (0, 0) };
        let craft = CraftDef { name: "p".into(), title: "Sonde".into(), root_height: 0.0, parts: vec![part("core", None), part("thermo", Some(0))] };
        let mut w = World::new("t");
        let kin = Kinematics { body: 1, position: [601_000.0, 0.0, 0.0], velocity: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3], situation: Situation::Flying };
        let v = w.launch_craft(&c, &craft, kin).unwrap();
        w.vessels.get_mut(&v).unwrap().parts[1].thermometer.as_mut().unwrap().atm_enabled = true;
        (w, v)
    }

    fn file<'a>(w: &'a World, v: VesselId, layer: &str) -> Option<&'a ScienceFile> {
        w.vessels[&v].parts[0].files.iter().find(|f| f.variant == layer)
    }

    #[test]
    fn sci_5_a_profile_is_the_share_of_its_layer_flown_through_and_is_complete_when_all_of_it_is() {
        let (mut w, v) = probe(10_000.0);
        let vessel = w.vessels.get_mut(&v).unwrap();
        // Up from 2 km to 9.5 km: half the troposphere's 17 km.
        assert!(observe(vessel, "Kerbin", 2_000.0, 10.0));
        observe(vessel, "Kerbin", 9_500.0, 20.0);
        let f = file(&w, v, "troposphere").unwrap();
        assert!((f.fidelity - 7_500.0 / 17_000.0).abs() < 1e-12, "{}", f.fidelity);
        assert_eq!((f.bytes, f.complete, f.produced_at), (ATM_PROFILE_BYTES, false, 10.0));
        // Down to the floor and up through the top: the boundary crossed
        // counts as reached on both sides of it, and the layer is complete.
        let vessel = w.vessels.get_mut(&v).unwrap();
        observe(vessel, "Kerbin", 1_000.0, 30.0);
        observe(vessel, "Kerbin", 20_000.0, 40.0);
        let f = file(&w, v, "troposphere").unwrap();
        assert!(f.complete && f.fidelity == 1.0, "{f:?}");
        let s = file(&w, v, "stratosphere").unwrap();
        assert_eq!((s.min_alt, s.max_alt), (18_000.0, 20_000.0));
    }

    #[test]
    fn sci_3_a_file_is_kept_where_there_is_room_and_none_is_made_without_it() {
        let (mut w, v) = probe(1_500.0);
        let vessel = w.vessels.get_mut(&v).unwrap();
        observe(vessel, "Kerbin", 2_000.0, 0.0);
        // A second layer's file does not fit beside the first.
        observe(vessel, "Kerbin", 30_000.0, 1.0);
        assert!(file(&w, v, "troposphere").is_some());
        assert!(file(&w, v, "stratosphere").is_none());
        assert!(free(&w.vessels[&v].parts[0]) >= 0.0);
    }

    #[test]
    fn sci_6_switching_a_profile_on_again_discards_what_it_had_begun_of_the_layer() {
        let (mut w, v) = probe(10_000.0);
        let vessel = w.vessels.get_mut(&v).unwrap();
        observe(vessel, "Kerbin", 2_000.0, 0.0);
        observe(vessel, "Kerbin", 3_000.0, 1.0);
        assert!(discard(vessel, &subject(ATM_PROFILE, "Kerbin", "troposphere")));
        assert!(file(&w, v, "troposphere").is_none());
    }

    #[test]
    fn sci_5_kerbins_layers_start_at_the_surface_floor_and_end_at_the_top_of_its_atmosphere() {
        assert_eq!(layer_at("Kerbin", 500.0), None, "below the floor");
        assert_eq!(layer_at("Kerbin", 1_000.0), Some(("troposphere", 1_000.0, 18_000.0)));
        assert_eq!(layer_at("Kerbin", 18_000.0), Some(("stratosphere", 18_000.0, 45_000.0)));
        assert_eq!(layer_at("Kerbin", 69_999.0).map(|l| l.0), Some("mesosphere"));
        assert_eq!(layer_at("Kerbin", 70_000.0), None, "above the atmosphere");
        assert_eq!(layer_at("Mun", 5_000.0), None, "no atmosphere");
    }
}
