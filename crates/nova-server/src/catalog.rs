//! The catalogue: what a part *is* (dry mass, attach nodes, engine
//! performance, default tanks), what the resources weigh, which crafts can
//! be launched and from where.
//!
//! **Parts and resources are read by the server itself** from the `.cfg`
//! files of a GameData directory ([`Catalog::from_gamedata`], [`crate::defs`]):
//! the same files KSP loads, with nothing patching them in between. KSP
//! takes the model, the attach nodes and the rendering from a `PART`; the
//! server takes the name, the mass, the attach nodes, and the simulation
//! data from the `NOVA` node inside it. The client does not send part data.
//! It reports what KSP loaded ([`Catalog::check_install`]), and a
//! difference refuses the game.
//!
//! **Bodies and launch sites still come from KSP** in that same report
//! ([`bodies_from_proto`]): stock's bodies are baked into game assets, not
//! config files.
//!
//! **Crafts** are the server's ([`crate::crafts`]): fixtures until the
//! editor exists.
//!
//! With no GameData directory the server runs on [`Catalog::builtin`]: the
//! fixture GameData compiled into it (`fixtures/GameData`: ten parts in
//! Nova's own format) and two launch sites on the fixture Kerbin. That is
//! what `--dev` and most tests use.
//!
//! A world's parts hold their definition (`Arc<PartDef>`), resolved when the
//! part is created or loaded, so nothing below the core looks a name up.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use nova_proto::control as cp;
use nova_proto::save as pb;

/// Standard gravity used to turn specific impulse into mass flow, m/s².
pub const G0: f64 = 9.80665;

pub const ELECTRIC_CHARGE: &str = "Electric Charge";

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceDef {
    pub name: String,
    /// kg per litre. Zero for electric charge (joules).
    pub density: f64,
    /// Fraction of a slice's capacity that boils off per second with no
    /// cooling. Zero for storables.
    pub boiloff_per_second: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Propellant {
    pub resource: String,
    /// Proportion by volume.
    pub ratio: f64,
    /// kg per litre, from the resource definition.
    pub density: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EngineDef {
    /// Newtons at full throttle.
    pub max_thrust: f64,
    /// Seconds. Vacuum only: static pressure is not modelled yet.
    pub isp: f64,
    pub propellants: Vec<Propellant>,
    /// Name of the model transform(s) thrust acts along. Not used by the
    /// simulation: handed to the client, which applies the force.
    pub thrust_transform: String,
}

impl EngineDef {
    /// Mass flow at full throttle, kg/s.
    pub fn max_mass_flow(&self) -> f64 {
        self.max_thrust / (self.isp * G0)
    }

    /// Volume flow of each propellant at full throttle, litres per second.
    pub fn max_volume_flows(&self) -> Vec<(&str, f64)> {
        let total_ratio: f64 = self.propellants.iter().map(|p| p.ratio).sum();
        let mix_density: f64 = self.propellants.iter().map(|p| p.ratio * p.density).sum::<f64>() / total_ratio;
        let total_flow = self.max_mass_flow() / mix_density;
        self.propellants.iter().map(|p| (p.resource.as_str(), total_flow * p.ratio / total_ratio)).collect()
    }
}

/// Insulation tiers, as `nova.v1.InsulationTier` and the topic schema's.
pub const TIER_MLI: i32 = 0;
pub const TIER_HEAVY_MLI: i32 = 1;
pub const TIER_BAC: i32 = 2;
pub const TIER_ZBO: i32 = 3;

/// Highest cryocooler stage a slice of this tier can run.
pub fn cooling_max_stage(tier: i32) -> u32 {
    match tier {
        2 => 1,
        3 => 2,
        _ => 0,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TankDef {
    pub resource: String,
    /// Litres.
    pub capacity: f64,
    pub tier: i32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Stack,
    Dock,
    Surface,
}

/// Where another part can be attached, in the part's own axes (KSP's: +Y
/// along the stack), metres, as KSP computes it from the config: the
/// `node_*` line scaled by `rescaleFactor`.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachNode {
    /// `top`, `bottom`, ...; `srfAttach` for the surface node.
    pub id: String,
    pub kind: NodeKind,
    pub position: [f64; 3],
    pub orientation: [f64; 3],
    pub size: i32,
}

/// A decoupler: staging it separates the vessel at the joint above it.
#[derive(Clone, Debug, PartialEq)]
pub struct DecouplerDef {
    /// Newton-seconds applied to each side, pushing them apart.
    pub ejection_impulse: f64,
}

/// The config file a part definition was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Path below GameData, `/`-separated.
    pub file: String,
    /// SHA-256 of the file's bytes as the server read them.
    pub sha256: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartDef {
    /// KSP's name for the part: the config's `name` with `_` as `.`.
    pub name: String,
    pub title: String,
    /// kg.
    pub dry_mass: f64,
    /// Stack and dock nodes, in config order: the index is KSP's index into
    /// `Part.attachNodes`, which is what `nova.v1.Attachment` holds.
    pub attach_nodes: Vec<AttachNode>,
    pub surface_node: Option<AttachNode>,
    /// The server simulates this part: it has Nova data (a `NOVA` node, or
    /// the stand-in mapping). The client takes stock behaviour off exactly
    /// these parts, and only these can be launched.
    pub simulated: bool,
    /// A command part: the vessel can be controlled from it.
    pub command: bool,
    pub engine: Option<EngineDef>,
    /// Default loadout: one tank volume, these slices, all full.
    pub tanks: Vec<TankDef>,
    /// Joules.
    pub battery: Option<f64>,
    /// Constant electrical load, watts (a probe core's avionics).
    pub load_watts: f64,
    /// Constant electrical generation, watts (an RTG).
    pub generator_watts: f64,
    /// Electrical generation in sunlight, watts.
    pub solar_watts: f64,
    pub fuel_cell: Option<FuelCellDef>,
    pub decoupler: Option<DecouplerDef>,
    /// `None` for a definition that did not come from a file.
    pub source: Option<Source>,
}

impl PartDef {
    /// The stack or dock node with this id, and its index.
    pub fn node(&self, id: &str) -> Option<(usize, &AttachNode)> {
        self.attach_nodes.iter().enumerate().find(|(_, n)| n.id == id)
    }
}

/// A fuel cell on a two-level controller: it starts when a battery falls to
/// `start_below` of its capacity and stops when one rises to `stop_above`.
#[derive(Clone, Debug, PartialEq)]
pub struct FuelCellDef {
    /// Electrical output at full activity, watts.
    pub watts: f64,
    /// Reactants and their consumption at full activity, litres per second.
    pub reactants: Vec<(String, f64)>,
    pub start_below: f64,
    pub stop_above: f64,
}

/// A battery raises its low-charge alarm when it falls to this fraction of
/// its capacity, and clears it when it has risen back to [`BATTERY_OK`].
pub const BATTERY_LOW: f64 = 0.10;
pub const BATTERY_OK: f64 = 0.15;

/// One part of a craft.
#[derive(Clone, Debug, PartialEq)]
pub struct CraftPart {
    pub part: String,
    /// Index of the parent within the craft; `None` for the root.
    pub parent: Option<usize>,
    /// Index into the firing order (0 fires first); `None` if not staged.
    pub stage: Option<usize>,
    /// Stages this part's tanks are marked as also feeding (see
    /// [`crate::world::Part::feeds`]).
    pub feeds: Vec<i32>,
    /// Where the part sits; the server carries it for the client.
    pub placement: Placement,
}

/// A part's rest pose and how it is attached to its parent
/// (`nova.v1.PartStructure`), in KSP's part axes. It is part of the
/// structure, and so of the structure hash, and is handed to the client in
/// every definition. The server reads it for one thing: where the root of a
/// vessel it has just separated is ([`crate::world::separated_kinematics`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placement {
    pub org_pos: Option<pb::Vec3>,
    pub org_rot: Option<pb::Quat>,
    pub attachment: Option<pb::Attachment>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CraftDef {
    pub name: String,
    pub title: String,
    pub parts: Vec<CraftPart>,
    /// Height of the root part's origin above the craft's lowest point, m.
    pub root_height: f64,
}

/// Where `Launch` puts a craft.
#[derive(Clone, Debug, PartialEq)]
pub struct LaunchSite {
    pub name: String,
    pub body: u32,
    /// Radians.
    pub latitude: f64,
    pub longitude: f64,
    /// Of the ground, metres above the body's radius.
    pub altitude: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    resources: BTreeMap<String, Arc<ResourceDef>>,
    parts: BTreeMap<String, Arc<PartDef>>,
    /// Further definitions of a part name, from other files. KSP uses the
    /// first one it happens to compile; which that was is learned from the
    /// client's report. (Stock defines its kerbals twice or three times.)
    alternatives: BTreeMap<String, Vec<Arc<PartDef>>>,
    crafts: BTreeMap<String, Arc<CraftDef>>,
    sites: Vec<LaunchSite>,
    /// What is wrong with the Nova definitions that were read. Not empty:
    /// no game can start.
    problems: Vec<String>,
    /// Where it was read from, for messages.
    origin: String,
}

/// What the server and KSP disagree on, from [`Catalog::check_install`].
pub type Mismatches = Vec<String>;

impl Catalog {
    pub fn resource(&self, name: &str) -> Option<&ResourceDef> {
        self.resources.get(name).map(Arc::as_ref)
    }

    pub fn part(&self, name: &str) -> Option<&Arc<PartDef>> {
        self.parts.get(name)
    }

    pub fn craft(&self, name: &str) -> Option<&Arc<CraftDef>> {
        self.crafts.get(name)
    }

    pub fn parts(&self) -> impl Iterator<Item = &Arc<PartDef>> {
        self.parts.values()
    }

    pub fn resources(&self) -> impl Iterator<Item = &Arc<ResourceDef>> {
        self.resources.values()
    }

    pub fn crafts(&self) -> impl Iterator<Item = &Arc<CraftDef>> {
        self.crafts.values()
    }

    /// Other definitions of this part name than the one in use.
    pub fn alternatives(&self, name: &str) -> &[Arc<PartDef>] {
        self.alternatives.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The site with this name, or the first one: an unknown name launches
    /// from the default site.
    pub fn site(&self, name: &str) -> Option<&LaunchSite> {
        self.sites.iter().find(|s| s.name == name).or(self.sites.first())
    }

    pub(crate) fn insert_craft(&mut self, craft: CraftDef) {
        self.crafts.insert(craft.name.clone(), Arc::new(craft));
    }

    /// The catalogue of a set of config files: every `PART`, with Nova's
    /// data where it has any, and the resources. Never fails: what is wrong
    /// is in [`Self::problems`]. Launch sites are the fixture's until KSP
    /// reports its own.
    pub fn from_files(files: &[ksp_cfg::File], origin: &str) -> Catalog {
        let defs = crate::defs::read(files);
        let mut c = Catalog { problems: defs.problems, origin: origin.to_string(), ..Default::default() };
        for r in defs.resources {
            c.resources.insert(r.name.clone(), Arc::new(r));
        }
        for p in defs.parts {
            let p = Arc::new(p);
            if c.parts.contains_key(&p.name) {
                // A part Nova simulates must have one definition: there is
                // no telling which KSP would use.
                if p.simulated || c.parts[&p.name].simulated {
                    c.problems.push(format!(
                        "part {:?} is defined in both {} and {}",
                        p.name,
                        c.parts[&p.name].source.as_ref().map_or("?", |s| s.file.as_str()),
                        p.source.as_ref().map_or("?", |s| s.file.as_str()),
                    ));
                }
                c.alternatives.entry(p.name.clone()).or_default().push(p);
            } else {
                c.parts.insert(p.name.clone(), p);
            }
        }
        c.sites = fixture_sites();
        crate::crafts::add_known(&mut c);
        c
    }

    /// The catalogue of a GameData directory on disk.
    pub fn from_gamedata(dir: &Path) -> std::io::Result<Catalog> {
        let files = ksp_cfg::read_gamedata(dir)?;
        Ok(Catalog::from_files(&files, &dir.display().to_string()))
    }

    /// The catalogue of the fixture GameData compiled into the server
    /// (`fixtures/GameData`): ten parts in Nova's own format, the crafts
    /// built from them ([`crate::crafts`]), and two launch sites on the
    /// fixture Kerbin.
    pub fn builtin() -> &'static Catalog {
        static BUILTIN: OnceLock<Catalog> = OnceLock::new();
        BUILTIN.get_or_init(|| {
            let files: Vec<ksp_cfg::File> = FIXTURE_GAMEDATA
                .iter()
                .map(|(path, text)| ksp_cfg::File {
                    path: path.to_string(),
                    bytes: text.as_bytes().to_vec(),
                    parsed: ksp_cfg::parse(text),
                })
                .collect();
            Catalog::from_files(&files, "the built-in fixture")
        })
    }

    /// Compare what KSP loaded with what the server read, and take the
    /// launch sites KSP reports. `Err` lists every difference and changes
    /// nothing: the two would simulate and show different parts.
    ///
    /// - Every part KSP loaded from a config file must be one the server
    ///   read, from the same file, with the same bytes, and the file must
    ///   not have changed since KSP loaded it. (Parts KSP builds itself,
    ///   reported with no file, are not compared.)
    /// - Every part the server read must be one KSP loaded.
    /// - The Nova definitions must be sound ([`Self::problems`]).
    ///
    /// Where a name has several definitions, the one from the file KSP
    /// loaded becomes the one in use.
    pub fn check_install(
        &mut self,
        loaded: &[cp::LoadedPart],
        sites: &[cp::LaunchSite],
        bodies: &BTreeSet<u32>,
    ) -> Result<(), Mismatches> {
        const MAX_LISTED: usize = 200;
        let mut wrong: Mismatches = self.problems.clone();
        let mut chosen: BTreeMap<String, Arc<PartDef>> = BTreeMap::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for l in loaded {
            if !seen.insert(l.name.as_str()) {
                wrong.push(format!("KSP reported part {:?} twice", l.name));
                continue;
            }
            if l.file.is_empty() {
                // A part KSP builds itself rather than compiling from a part
                // config of record: stock's kerbals on EVA and its flag.
                // There is nothing to compare, and nothing of the server's
                // may depend on it.
                if self.parts.get(&l.name).is_some_and(|p| p.simulated) {
                    wrong.push(format!("the server simulates part {:?}, which KSP did not load from a config file", l.name));
                }
                continue;
            }
            let Some(current) = self.parts.get(&l.name) else {
                wrong.push(format!("KSP loaded part {:?} from {}; the server found no such part under {}", l.name, l.file, self.origin));
                continue;
            };
            let from_file = |p: &&Arc<PartDef>| p.source.as_ref().is_some_and(|s| s.file == l.file);
            let Some(def) = std::iter::once(current).chain(self.alternatives(&l.name)).find(from_file) else {
                wrong.push(format!(
                    "KSP loaded part {:?} from {}; the server read it from {}",
                    l.name,
                    l.file,
                    current.source.as_ref().map_or("no file", |s| s.file.as_str())
                ));
                continue;
            };
            if def.source.as_ref().is_some_and(|s| s.sha256 != l.sha256) {
                wrong.push(format!(
                    "{} (part {:?}) is not the file the server read: it was changed after the server started, or the server read another install",
                    l.file, l.name
                ));
            } else if l.changed_since_load {
                wrong.push(format!("{} (part {:?}) was changed after KSP loaded it", l.file, l.name));
            } else if !Arc::ptr_eq(def, current) {
                chosen.insert(l.name.clone(), def.clone());
            }
        }
        for name in self.parts.keys() {
            if !seen.contains(name.as_str()) {
                wrong.push(format!(
                    "the server read part {name:?} from {}; KSP did not load it",
                    self.parts[name].source.as_ref().map_or("no file", |s| s.file.as_str())
                ));
            }
        }
        let mut new_sites = Vec::new();
        for s in sites {
            if !bodies.contains(&s.body) {
                wrong.push(format!("launch site {:?} is on unknown body {}", s.name, s.body));
            }
            if ![s.latitude, s.longitude, s.altitude].iter().all(|x| x.is_finite()) {
                wrong.push(format!("launch site {:?} has a coordinate that is not a number", s.name));
            }
            new_sites.push(LaunchSite {
                name: s.name.clone(),
                body: s.body,
                latitude: s.latitude,
                longitude: s.longitude,
                altitude: s.altitude,
            });
        }
        if !wrong.is_empty() {
            let more = wrong.len().saturating_sub(MAX_LISTED);
            wrong.truncate(MAX_LISTED);
            if more > 0 {
                wrong.push(format!("and {more} more"));
            }
            return Err(wrong);
        }
        for (name, def) in chosen {
            if let Some(old) = self.parts.insert(name.clone(), def.clone()) {
                let others = self.alternatives.entry(name).or_default();
                others.retain(|p| !Arc::ptr_eq(p, &def));
                others.push(old);
            }
        }
        self.sites = new_sites;
        // Crafts are built from the parts in use.
        self.crafts.clear();
        crate::crafts::add_known(self);
        Ok(())
    }
}

/// The fixture GameData, compiled in. A test checks it against the
/// directory.
pub const FIXTURE_GAMEDATA: &[(&str, &str)] = &[
    ("NovaFixture/Parts/boosterEngine.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/boosterEngine.cfg")),
    ("NovaFixture/Parts/boosterTank.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/boosterTank.cfg")),
    ("NovaFixture/Parts/cryoTank.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/cryoTank.cfg")),
    ("NovaFixture/Parts/decoupler.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/decoupler.cfg")),
    ("NovaFixture/Parts/fuelCell.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/fuelCell.cfg")),
    ("NovaFixture/Parts/monoTank.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/monoTank.cfg")),
    ("NovaFixture/Parts/probeCore.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/probeCore.cfg")),
    ("NovaFixture/Parts/rtg.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/rtg.cfg")),
    ("NovaFixture/Parts/solarPanel.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/solarPanel.cfg")),
    ("NovaFixture/Parts/vacEngine.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/vacEngine.cfg")),
    ("NovaFixture/Resources.cfg", include_str!("../fixtures/GameData/NovaFixture/Resources.cfg")),
];

/// STUB: launch pad and runway of the stock KSC, on the fixture's Kerbin.
/// In the game KSP reports its own.
fn fixture_sites() -> Vec<LaunchSite> {
    let kerbin = nova_sim::fixtures::ids::KERBIN.0;
    let site = |name: &str, lat: f64, lon: f64, altitude: f64| LaunchSite {
        name: name.to_string(),
        body: kerbin,
        latitude: lat.to_radians(),
        longitude: lon.to_radians(),
        altitude,
    };
    vec![site("LaunchPad", -0.0972, -74.5577, 75.0), site("Runway", -0.0486, -74.7244, 70.0)]
}

/// The body table from a client's report, checked: every number is finite
/// and in range and the bodies form one tree. `Err` says what is wrong.
pub fn bodies_from_proto(defs: &[cp::BodyDef]) -> Result<Vec<nova_sim::Body>, String> {
    fn num(x: f64, what: &str, min: f64) -> Result<f64, String> {
        if x.is_finite() && x >= min {
            Ok(x)
        } else {
            Err(format!("{what} is {x}"))
        }
    }
    fn positive(x: f64, what: &str) -> Result<f64, String> {
        if x.is_finite() && x > 0.0 {
            Ok(x)
        } else {
            Err(format!("{what} is {x}"))
        }
    }
    // Bodies: one tree, every parent present.
    if defs.is_empty() || defs.len() > 10_000 {
        return Err(format!("{} bodies", defs.len()));
    }
    let indices: BTreeSet<u32> = defs.iter().map(|b| b.index).collect();
    if indices.len() != defs.len() || indices.iter().next_back().is_some_and(|m| *m as usize >= defs.len()) {
        return Err("body indices must be 0..n, each once".into());
    }
    let parent_of: BTreeMap<u32, i32> = defs.iter().map(|b| (b.index, b.parent)).collect();
    if parent_of.values().filter(|p| **p < 0).count() != 1 {
        return Err("exactly one body must have no parent".into());
    }
    let mut bodies = Vec::new();
    for b in defs {
        let what = |field: &str| format!("{field} of body {:?}", b.name);
        let parent = match b.parent {
            p if p < 0 => None,
            p if indices.contains(&(p as u32)) && p as u32 != b.index => Some(nova_sim::BodyId(p as u32)),
            p => return Err(format!("body {:?} has parent {p}", b.name)),
        };
        // No cycles: walking up must reach the root within n steps.
        let mut at = b.index;
        let mut steps = 0;
        while let Some(p) = parent_of.get(&at).copied().filter(|p| *p >= 0) {
            at = p as u32;
            steps += 1;
            if steps > defs.len() {
                return Err(format!("body {:?} is its own ancestor", b.name));
            }
        }
        let orbit = match (&b.orbit, parent) {
            (_, None) => None,
            (None, Some(_)) => return Err(format!("body {:?} has a parent but no orbit", b.name)),
            (Some(o), Some(_)) => {
                let e = num(o.eccentricity, &what("eccentricity"), 0.0)?;
                if e >= 1.0 {
                    return Err(format!("body {:?} is not on a closed orbit", b.name));
                }
                for (x, field) in [
                    (o.inclination, "inclination"),
                    (o.lan, "LAN"),
                    (o.argument_of_periapsis, "argument of periapsis"),
                    (o.mean_anomaly_at_epoch, "mean anomaly"),
                    (o.epoch, "epoch"),
                ] {
                    if !x.is_finite() {
                        return Err(format!("{} is {x}", what(field)));
                    }
                }
                Some(nova_sim::OrbitalElements {
                    semi_major_axis: positive(o.semi_major_axis, &what("semi-major axis"))?,
                    eccentricity: e,
                    inclination: o.inclination,
                    lan: o.lan,
                    arg_periapsis: o.argument_of_periapsis,
                    mean_anomaly_at_epoch: o.mean_anomaly_at_epoch,
                    epoch: o.epoch,
                })
            }
        };
        if !b.initial_rotation.is_finite() {
            return Err(format!("{} is {}", what("initial rotation"), b.initial_rotation));
        }
        let rotates = b.rotates && b.rotation_period.is_finite() && b.rotation_period != 0.0;
        bodies.push(nova_sim::Body {
            id: nova_sim::BodyId(b.index),
            name: b.name.clone(),
            parent,
            mu: positive(b.mu, &what("mu"))?,
            radius: positive(b.radius, &what("radius"))?,
            soi_radius: if parent.is_none() { f64::INFINITY } else { positive(b.soi_radius, &what("sphere of influence"))? },
            atmosphere: None,
            rotation: nova_sim::BodyRotation {
                rotates,
                period_seconds: if rotates { b.rotation_period } else { 0.0 },
                initial_rotation_rad: b.initial_rotation,
                tidally_locked: b.tidally_locked,
            },
            orbit,
        });
    }
    bodies.sort_by_key(|b| b.id.0);
    Ok(bodies)
}

/// A part of the built-in fixture. For tests.
pub fn part_def(name: &str) -> Option<&'static PartDef> {
    Catalog::builtin().part(name).map(Arc::as_ref)
}

/// A resource of the built-in fixture. For tests.
pub fn resource(name: &str) -> Option<&'static ResourceDef> {
    Catalog::builtin().resource(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_volume_flows_carry_exactly_the_engine_mass_flow() {
        let mut engines = 0;
        for p in Catalog::builtin().parts() {
            let Some(e) = &p.engine else { continue };
            engines += 1;
            let mass: f64 = e
                .max_volume_flows()
                .iter()
                .map(|(name, flow)| flow * resource(name).unwrap().density)
                .sum();
            assert!((mass - e.max_mass_flow()).abs() < 1e-9 * e.max_mass_flow(), "{}", p.name);
        }
        assert_eq!(engines, 2);
    }

    #[test]
    fn every_built_in_craft_refers_to_simulated_parts_and_earlier_parents() {
        assert_eq!(Catalog::builtin().crafts().count(), 4);
        for c in Catalog::builtin().crafts() {
            for (i, p) in c.parts.iter().enumerate() {
                assert!(part_def(&p.part).is_some_and(|d| d.simulated), "{}: {}", c.name, p.part);
                match p.parent {
                    None => assert_eq!(i, 0),
                    Some(parent) => assert!(parent < i),
                }
            }
        }
    }
}
