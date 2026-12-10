//! Nova's definition files: what a part is to the simulation, what the
//! resources weigh, and attach nodes extracted from KSP.
//!
//! These are Nova's own files, in TOML, kept apart from KSP's configs. The
//! server reads every `*.toml` below each definitions directory it is given
//! (`--definitions`; in an install, `GameData/Nova/Data`). A file is one of
//! three things, told apart by its top-level keys.
//!
//! # A part: `part = "<KSP part name>"`
//!
//! One part per file. `part` names the KSP part the file is the simulation
//! of, as KSP knows it (`AvailablePart.name`: a `_` in a config's `name` is
//! a `.` there). It can be one of Nova's own parts, a stock part or anyone
//! else's: the file is the same.
//!
//! ```toml
//! part = "cryoStage"
//! stand_in = true            # optional: provisional values, to be replaced
//! dry_mass_kg = 350          # the part with nothing in it
//! command = true             # optional: the vessel can be controlled from it
//!
//! [[tank]]                   # any number; all start full
//! resource = "Liquid Hydrogen"
//! capacity_l = 2000
//! insulation = "bac"         # optional: mli (default), heavy_mli, bac, zbo
//!
//! [battery]
//! capacity_j = 18000
//!
//! [load]                     # constant electrical draw
//! power_w = 30
//!
//! [generator]                # constant electrical output
//! power_w = 40
//!
//! [solar]                    # electrical output in sunlight
//! power_w = 60
//!
//! [engine]
//! thrust_n = 30000           # at full throttle
//! isp_s = 420                # vacuum
//! thrust_transform = "thrustTransform"   # optional; this is the default
//!
//! [[engine.propellant]]      # at least one with mass
//! resource = "Liquid Hydrogen"
//! ratio = 60                 # by volume
//!
//! [fuel_cell]                # starts when a battery falls to start_below
//! power_w = 50               # of its capacity, stops at stop_above
//! start_below = 0.2
//! stop_above = 0.8
//!
//! [[fuel_cell.reactant]]
//! resource = "Liquid Hydrogen"
//! rate_l_per_s = 1.25e-5     # at full output
//!
//! [decoupler]
//! ejection_impulse_ns = 500  # optional, to each side; default 0
//! ```
//!
//! Units are in the key names: kilograms, litres, joules, watts, newtons,
//! seconds. Everything but `part` and `dry_mass_kg` is optional; a part
//! with only those two is structural.
//!
//! # Resources: `[[resource]]`
//!
//! ```toml
//! [[resource]]
//! name = "Liquid Hydrogen"
//! density_kg_per_l = 0.07    # 0 for electric charge, which is joules
//! boiloff_per_s = 5.0e-6     # optional: fraction of capacity, uncooled
//! ```
//!
//! # Attach nodes: `[[attach_nodes]]`
//!
//! Generated, not written by hand (`just extract-attach-nodes`): what KSP's
//! part loader made of each part's nodes, for running with no KSP. A
//! connected KSP reports its own and those replace these.
//!
//! ```toml
//! [[attach_nodes]]
//! part = "fuelTank"
//! nodes = [
//!   { id = "top", kind = "stack", position = [0.0, 0.9375, 0.0], orientation = [0.0, 1.0, 0.0], size = 1 },
//! ]
//! surface = { position = [0.625, 0.0, 0.0], orientation = [1.0, 0.0, 0.0], size = 1 }
//!
//! [[attach_nodes.variant]]   # only variants that move a node
//! name = "Orange"
//! nodes = [ ... ]            # the whole list, in the same order
//! ```
//!
//! # Strictness
//!
//! Every file is read strictly: an unknown key, a missing or impossible
//! number, a resource nobody defines, a part or resource defined twice.
//! Each is a *problem* naming the file, line and column; the definition is
//! not used, and no game starts until it is fixed. A typo must not silently
//! make a tank that holds nothing.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use serde::Deserialize;
use toml::Spanned;

use crate::catalog::{
    AttachNode, DecouplerDef, EngineDef, FuelCellDef, NodeKind, PartDef, Propellant, ResourceDef, TankDef, TIER_BAC,
    TIER_HEAVY_MLI, TIER_MLI, TIER_ZBO,
};

/// One definition file as read.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceFile {
    /// For messages: the path as the user would recognise it.
    pub path: String,
    pub text: String,
}

/// A part's attach nodes as KSP compiled them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NodeSet {
    /// Stack and dock nodes, in the order of KSP's `Part.attachNodes`.
    pub nodes: Vec<AttachNode>,
    pub surface: Option<AttachNode>,
    /// For each variant that moves a node: the whole list under it.
    pub variants: BTreeMap<String, Vec<AttachNode>>,
}

#[derive(Debug, Default)]
pub struct Definitions {
    pub resources: Vec<ResourceDef>,
    /// Sound part definitions, one per part name, without what KSP knows
    /// (title, attach nodes).
    pub parts: Vec<PartDef>,
    /// Extracted attach nodes, by KSP part name.
    pub attach_nodes: BTreeMap<String, NodeSet>,
    /// What is wrong, each naming its file and place. See the module
    /// documentation.
    pub problems: Vec<String>,
}

// ---- The files, as written ---------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PartDoc {
    part: Spanned<String>,
    #[serde(default)]
    stand_in: bool,
    dry_mass_kg: Spanned<f64>,
    #[serde(default)]
    command: bool,
    #[serde(default)]
    tank: Vec<TankDoc>,
    battery: Option<BatteryDoc>,
    load: Option<PowerDoc>,
    generator: Option<PowerDoc>,
    solar: Option<PowerDoc>,
    engine: Option<Spanned<EngineDoc>>,
    fuel_cell: Option<Spanned<FuelCellDoc>>,
    decoupler: Option<DecouplerDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TankDoc {
    resource: Spanned<String>,
    capacity_l: Spanned<f64>,
    #[serde(default)]
    insulation: Insulation,
}

#[derive(Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Insulation {
    #[default]
    Mli,
    HeavyMli,
    Bac,
    Zbo,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatteryDoc {
    capacity_j: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PowerDoc {
    power_w: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EngineDoc {
    thrust_n: Spanned<f64>,
    isp_s: Spanned<f64>,
    thrust_transform: Option<String>,
    #[serde(default)]
    propellant: Vec<PropellantDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PropellantDoc {
    resource: Spanned<String>,
    ratio: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FuelCellDoc {
    power_w: Spanned<f64>,
    start_below: Spanned<f64>,
    stop_above: Spanned<f64>,
    #[serde(default)]
    reactant: Vec<ReactantDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReactantDoc {
    resource: Spanned<String>,
    rate_l_per_s: Spanned<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecouplerDoc {
    ejection_impulse_ns: Option<Spanned<f64>>,
}

/// A file of resources and extracted attach nodes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DataDoc {
    #[serde(default)]
    resource: Vec<ResourceDoc>,
    #[serde(default)]
    attach_nodes: Vec<NodesDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourceDoc {
    name: Spanned<String>,
    density_kg_per_l: Spanned<f64>,
    boiloff_per_s: Option<Spanned<f64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NodesDoc {
    part: Spanned<String>,
    #[serde(default)]
    nodes: Vec<Spanned<NodeDoc>>,
    surface: Option<Spanned<NodeDoc>>,
    #[serde(default)]
    variant: Vec<VariantDoc>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VariantDoc {
    name: Spanned<String>,
    nodes: Vec<Spanned<NodeDoc>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NodeDoc {
    /// Required for a stack or dock node; a surface node is `srfAttach`.
    id: Option<String>,
    kind: Option<KindDoc>,
    position: [f64; 3],
    orientation: [f64; 3],
    size: i32,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum KindDoc {
    Stack,
    Dock,
}

// ---- Reading -----------------------------------------------------------------

/// The id KSP gives a part's surface-attach node.
pub const SURFACE_NODE_ID: &str = "srfAttach";

/// An attach node from its parts. KSP holds these as 32-bit floats; they
/// are snapped to that, so that a node is the same number whether it came
/// from a file or from KSP.
pub fn attach_node(id: &str, kind: NodeKind, position: [f64; 3], orientation: [f64; 3], size: i32) -> AttachNode {
    let snap = |v: [f64; 3]| v.map(|x| x as f32 as f64);
    AttachNode { id: id.to_string(), kind, position: snap(position), orientation: snap(orientation), size }
}

/// Where in a file something is, for messages.
struct Place<'a> {
    file: &'a SourceFile,
}

impl Place<'_> {
    /// `path:line:column` of a byte offset.
    fn at(&self, offset: usize) -> String {
        let text = &self.file.text;
        let offset = offset.min(text.len());
        let before = &text.as_bytes()[..offset];
        let line = before.iter().filter(|b| **b == b'\n').count() + 1;
        let line_start = before.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let column = text[line_start..offset].chars().count() + 1;
        format!("{}:{line}:{column}", self.file.path)
    }

    fn problem(&self, span: Range<usize>, what: impl std::fmt::Display) -> String {
        format!("{}: {what}", self.at(span.start))
    }

    fn finite_at_least(&self, value: &Spanned<f64>, min: f64, key: &str) -> Result<f64, String> {
        let x = *value.get_ref();
        if x.is_finite() && x >= min {
            Ok(x)
        } else {
            Err(self.problem(value.span(), format!("`{key} = {x}` is not a number of at least {min}")))
        }
    }

    fn positive(&self, value: &Spanned<f64>, key: &str) -> Result<f64, String> {
        let x = *value.get_ref();
        if x.is_finite() && x > 0.0 {
            Ok(x)
        } else {
            Err(self.problem(value.span(), format!("`{key} = {x}` is not a number above zero")))
        }
    }

    fn name(&self, value: &Spanned<String>, key: &str) -> Result<String, String> {
        let name = value.get_ref();
        if name.is_empty() || name.trim() != name {
            return Err(self.problem(value.span(), format!("`{key} = {name:?}` is not a name")));
        }
        Ok(name.clone())
    }

    fn toml(&self, e: &toml::de::Error) -> String {
        let at = e.span().map_or_else(|| self.file.path.clone(), |s| self.at(s.start));
        format!("{at}: {}", e.message())
    }
}

fn tier(insulation: Insulation) -> i32 {
    match insulation {
        Insulation::Mli => TIER_MLI,
        Insulation::HeavyMli => TIER_HEAVY_MLI,
        Insulation::Bac => TIER_BAC,
        Insulation::Zbo => TIER_ZBO,
    }
}

/// A part file, checked. `resources` are the ones defined.
fn part(place: &Place, doc: PartDoc, resources: &BTreeMap<String, ResourceDef>) -> Result<PartDef, String> {
    let known = |name: &Spanned<String>| -> Result<&ResourceDef, String> {
        resources
            .get(name.get_ref())
            .ok_or_else(|| place.problem(name.span(), format!("resource {:?} is not defined by any [[resource]]", name.get_ref())))
    };
    let mut def = PartDef {
        name: place.name(&doc.part, "part")?,
        file: place.file.path.clone(),
        stand_in: doc.stand_in,
        dry_mass: place.finite_at_least(&doc.dry_mass_kg, 0.0, "dry_mass_kg")?,
        command: doc.command,
        ..Default::default()
    };
    // What the server will show until KSP's config gives a title.
    def.title = def.name.clone();
    for tank in &doc.tank {
        def.tanks.push(TankDef {
            resource: known(&tank.resource)?.name.clone(),
            capacity: place.finite_at_least(&tank.capacity_l, 0.0, "capacity_l")?,
            tier: tier(tank.insulation),
        });
    }
    if let Some(battery) = &doc.battery {
        def.battery = Some(place.positive(&battery.capacity_j, "capacity_j")?);
    }
    let watts = |power: &Option<PowerDoc>| -> Result<f64, String> {
        power.as_ref().map_or(Ok(0.0), |p| place.finite_at_least(&p.power_w, 0.0, "power_w"))
    };
    def.load_watts = watts(&doc.load)?;
    def.generator_watts = watts(&doc.generator)?;
    def.solar_watts = watts(&doc.solar)?;
    if let Some(engine) = &doc.engine {
        let span = engine.span();
        let engine = engine.get_ref();
        let mut propellants = Vec::new();
        for p in &engine.propellant {
            let resource = known(&p.resource)?;
            propellants.push(Propellant {
                resource: resource.name.clone(),
                ratio: place.positive(&p.ratio, "ratio")?,
                density: resource.density,
            });
        }
        // An engine must burn something that has mass, or its volume flow
        // is undefined.
        if !propellants.iter().any(|p| p.density > 0.0) {
            return Err(place.problem(span, "the engine has no propellant with mass"));
        }
        def.engine = Some(EngineDef {
            max_thrust: place.positive(&engine.thrust_n, "thrust_n")?,
            isp: place.positive(&engine.isp_s, "isp_s")?,
            propellants,
            thrust_transform: engine.thrust_transform.clone().unwrap_or_else(|| "thrustTransform".to_string()),
        });
    }
    if let Some(cell) = &doc.fuel_cell {
        let span = cell.span();
        let cell = cell.get_ref();
        let mut reactants = Vec::new();
        for r in &cell.reactant {
            reactants.push((known(&r.resource)?.name.clone(), place.positive(&r.rate_l_per_s, "rate_l_per_s")?));
        }
        let start_below = place.finite_at_least(&cell.start_below, 0.0, "start_below")?;
        let stop_above = place.finite_at_least(&cell.stop_above, 0.0, "stop_above")?;
        if !(start_below < stop_above && stop_above <= 1.0) {
            return Err(place.problem(span, "the fuel cell must start below where it stops, within 0..1"));
        }
        def.fuel_cell =
            Some(FuelCellDef { watts: place.positive(&cell.power_w, "power_w")?, reactants, start_below, stop_above });
    }
    if let Some(decoupler) = &doc.decoupler {
        def.decoupler = Some(DecouplerDef {
            ejection_impulse: match &decoupler.ejection_impulse_ns {
                Some(impulse) => place.finite_at_least(impulse, 0.0, "ejection_impulse_ns")?,
                None => 0.0,
            },
        });
    }
    Ok(def)
}

fn node(place: &Place, doc: &Spanned<NodeDoc>, surface: bool) -> Result<AttachNode, String> {
    let span = doc.span();
    let doc = doc.get_ref();
    if doc.position.iter().chain(&doc.orientation).any(|x| !x.is_finite()) {
        return Err(place.problem(span, "an attach node has a coordinate that is not a number"));
    }
    if surface {
        if doc.id.is_some() || doc.kind.is_some() {
            return Err(place.problem(span, "a surface node has no `id` or `kind`"));
        }
        return Ok(attach_node(SURFACE_NODE_ID, NodeKind::Surface, doc.position, doc.orientation, doc.size));
    }
    let id = doc.id.as_deref().ok_or_else(|| place.problem(span.clone(), "an attach node has no `id`"))?;
    let kind = match doc.kind.ok_or_else(|| place.problem(span, "an attach node has no `kind`"))? {
        KindDoc::Stack => NodeKind::Stack,
        KindDoc::Dock => NodeKind::Dock,
    };
    Ok(attach_node(id, kind, doc.position, doc.orientation, doc.size))
}

fn node_set(place: &Place, doc: &NodesDoc) -> Result<(String, NodeSet), String> {
    let name = place.name(&doc.part, "part")?;
    let list = |nodes: &[Spanned<NodeDoc>]| nodes.iter().map(|n| node(place, n, false)).collect::<Result<Vec<_>, _>>();
    let mut set = NodeSet {
        nodes: list(&doc.nodes)?,
        surface: doc.surface.as_ref().map(|n| node(place, n, true)).transpose()?,
        variants: BTreeMap::new(),
    };
    for v in &doc.variant {
        let variant = place.name(&v.name, "name")?;
        let nodes = list(&v.nodes)?;
        // A variant moves nodes; it does not add, remove or reorder them.
        if nodes.len() != set.nodes.len() || nodes.iter().zip(&set.nodes).any(|(a, b)| a.id != b.id) {
            return Err(place.problem(v.name.span(), format!("variant {variant:?} of part {name:?} does not have the part's own nodes, in order")));
        }
        if set.variants.insert(variant.clone(), nodes).is_some() {
            return Err(place.problem(v.name.span(), format!("variant {variant:?} of part {name:?} is given twice")));
        }
    }
    Ok((name, set))
}

/// Which of the two shapes a file has: one with `[[resource]]` or
/// `[[attach_nodes]]` at the top is data, anything else is a part.
fn is_data(text: &str) -> bool {
    toml::from_str::<toml::Table>(text).is_ok_and(|t| t.contains_key("resource") || t.contains_key("attach_nodes"))
}

/// Read every definition in `files`. See the module documentation.
pub fn read(files: &[SourceFile]) -> Definitions {
    let mut out = Definitions::default();
    let mut resources: BTreeMap<String, ResourceDef> = BTreeMap::new();
    let mut resource_files: BTreeMap<String, String> = BTreeMap::new();
    let mut node_files: BTreeMap<String, String> = BTreeMap::new();
    let mut part_files: Vec<&SourceFile> = Vec::new();

    // Resources and extracted nodes first: parts name resources.
    for file in files {
        let place = Place { file };
        if !is_data(&file.text) {
            part_files.push(file);
            continue;
        }
        let doc: DataDoc = match toml::from_str(&file.text) {
            Ok(doc) => doc,
            Err(e) => {
                out.problems.push(place.toml(&e));
                continue;
            }
        };
        for r in &doc.resource {
            let read = || -> Result<ResourceDef, String> {
                Ok(ResourceDef {
                    name: place.name(&r.name, "name")?,
                    density: place.finite_at_least(&r.density_kg_per_l, 0.0, "density_kg_per_l")?,
                    boiloff_per_second: match &r.boiloff_per_s {
                        Some(rate) => place.finite_at_least(rate, 0.0, "boiloff_per_s")?,
                        None => 0.0,
                    },
                })
            };
            match read() {
                Ok(def) => match resource_files.get(&def.name) {
                    Some(first) => out.problems.push(place.problem(r.name.span(), format!("resource {:?} is already defined in {first}", def.name))),
                    None => {
                        resource_files.insert(def.name.clone(), file.path.clone());
                        resources.insert(def.name.clone(), def);
                    }
                },
                Err(why) => out.problems.push(why),
            }
        }
        for n in &doc.attach_nodes {
            match node_set(&place, n) {
                Ok((name, set)) => match node_files.get(&name) {
                    Some(first) => out.problems.push(place.problem(n.part.span(), format!("the attach nodes of part {name:?} are already given in {first}"))),
                    None => {
                        node_files.insert(name.clone(), file.path.clone());
                        out.attach_nodes.insert(name, set);
                    }
                },
                Err(why) => out.problems.push(why),
            }
        }
    }

    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for file in part_files {
        let place = Place { file };
        let doc: PartDoc = match toml::from_str(&file.text) {
            Ok(doc) => doc,
            Err(e) => {
                out.problems.push(place.toml(&e));
                continue;
            }
        };
        let span = doc.part.span();
        match part(&place, doc, &resources) {
            Ok(def) => match seen.get(&def.name) {
                // One definition per part: there is no telling which is meant.
                Some(first) => out.problems.push(place.problem(span, format!("part {:?} is already defined in {first}", def.name))),
                None => {
                    seen.insert(def.name.clone(), file.path.clone());
                    out.parts.push(def);
                }
            },
            Err(why) => out.problems.push(why),
        }
    }
    out.resources = resources.into_values().collect();
    out
}

/// Attach nodes as an `[[attach_nodes]]` file: what [`read`] reads back
/// exactly. `header` is written first, as comment lines.
pub fn write_attach_nodes(header: &str, sets: &BTreeMap<String, NodeSet>) -> String {
    fn vector(v: [f64; 3]) -> String {
        // The shortest text that gives the 32-bit number back.
        format!("[{:?}, {:?}, {:?}]", v[0] as f32, v[1] as f32, v[2] as f32)
    }
    fn node(n: &AttachNode) -> String {
        let kind = match n.kind {
            NodeKind::Stack => "stack",
            NodeKind::Dock => "dock",
            NodeKind::Surface => {
                return format!("{{ position = {}, orientation = {}, size = {} }}", vector(n.position), vector(n.orientation), n.size)
            }
        };
        format!(
            "{{ id = {}, kind = \"{kind}\", position = {}, orientation = {}, size = {} }}",
            toml::Value::String(n.id.clone()),
            vector(n.position),
            vector(n.orientation),
            n.size
        )
    }
    fn list(nodes: &[AttachNode]) -> String {
        if nodes.is_empty() {
            return "nodes = []\n".to_string();
        }
        let mut out = "nodes = [\n".to_string();
        for n in nodes {
            out.push_str(&format!("  {},\n", node(n)));
        }
        out.push_str("]\n");
        out
    }
    let mut out = String::new();
    for line in header.lines() {
        out.push_str(&format!("# {line}\n"));
    }
    for (name, set) in sets {
        out.push_str(&format!("\n[[attach_nodes]]\npart = {}\n", toml::Value::String(name.clone())));
        out.push_str(&list(&set.nodes));
        if let Some(surface) = &set.surface {
            out.push_str(&format!("surface = {}\n", node(surface)));
        }
        for (variant, nodes) in &set.variants {
            out.push_str(&format!("\n[[attach_nodes.variant]]\nname = {}\n", toml::Value::String(variant.clone())));
            out.push_str(&list(nodes));
        }
    }
    out
}

/// Every `*.toml` file below `dir`, in path order. `label` stands for `dir`
/// in the paths messages show.
pub fn read_dir(dir: &Path, label: &str) -> std::io::Result<Vec<SourceFile>> {
    fn walk(dir: &Path, found: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            // Following links: a test install is made of them.
            if std::fs::metadata(&path)?.is_dir() {
                walk(&path, found)?;
            } else if path.extension().is_some_and(|e| e == "toml") {
                found.push(path);
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    walk(dir, &mut paths)?;
    paths.sort();
    let mut files = Vec::new();
    for path in paths {
        let relative = path.strip_prefix(dir).unwrap_or(&path).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let bytes = std::fs::read(&path)?;
        // A file that is not UTF-8 is reported where the others are: as a
        // problem with that file, by the TOML reader.
        files.push(SourceFile { path: format!("{label}/{relative}"), text: String::from_utf8_lossy(&bytes).into_owned() });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESOURCES: &str = "[[resource]]\nname = \"Fuel\"\ndensity_kg_per_l = 0.8\n\n[[resource]]\nname = \"Charge\"\ndensity_kg_per_l = 0\n";

    fn files(texts: &[(&str, &str)]) -> Vec<SourceFile> {
        texts.iter().map(|(path, text)| SourceFile { path: path.to_string(), text: text.to_string() }).collect()
    }

    fn part_with(body: &str) -> Definitions {
        let text = format!("part = \"thing.one\"\ndry_mass_kg = 500\n{body}\n");
        read(&files(&[("r.toml", RESOURCES), ("Parts/p.toml", &text)]))
    }

    #[test]
    fn a_part_file_is_the_parts_simulation_data() {
        let d = part_with(
            "command = true\nstand_in = true\n[[tank]]\nresource = \"Fuel\"\ncapacity_l = 100\ninsulation = \"zbo\"\n[battery]\ncapacity_j = 5\n[load]\npower_w = 2\n[engine]\nthrust_n = 1000\nisp_s = 300\n[[engine.propellant]]\nresource = \"Fuel\"\nratio = 1\n[decoupler]\nejection_impulse_ns = 40",
        );
        assert_eq!(d.problems, Vec::<String>::new());
        let p = &d.parts[0];
        assert_eq!((p.name.as_str(), p.file.as_str()), ("thing.one", "Parts/p.toml"));
        assert!(p.command && p.stand_in);
        assert_eq!(p.dry_mass, 500.0);
        assert_eq!(p.tanks, vec![TankDef { resource: "Fuel".into(), capacity: 100.0, tier: TIER_ZBO }]);
        assert_eq!((p.battery, p.load_watts), (Some(5.0), 2.0));
        let e = p.engine.as_ref().unwrap();
        assert_eq!((e.max_thrust, e.isp, e.thrust_transform.as_str()), (1000.0, 300.0, "thrustTransform"));
        assert_eq!(e.propellants[0].density, 0.8);
        assert_eq!(p.decoupler, Some(DecouplerDef { ejection_impulse: 40.0 }));
        assert!(p.attach_nodes.is_empty(), "attach nodes are KSP's to say");
    }

    #[test]
    fn a_part_with_only_a_name_and_a_mass_is_structural() {
        let d = part_with("");
        assert_eq!(d.problems, Vec::<String>::new());
        let p = &d.parts[0];
        assert!(p.engine.is_none() && p.tanks.is_empty() && !p.command && !p.stand_in && p.decoupler.is_none());
        // A decoupler with nothing said about it pushes nothing.
        assert_eq!(part_with("[decoupler]").parts[0].decoupler, Some(DecouplerDef { ejection_impulse: 0.0 }));
    }

    /// Every kind of wrong part file: what is wrong with it, the body, and
    /// the place and words its problem must have.
    #[test]
    fn a_part_file_is_read_strictly_and_a_wrong_one_is_a_problem_naming_file_line_and_column() {
        let wrong: &[(&str, &str, &str, &str)] = &[
            ("a misspelt key", "comand = true", "Parts/p.toml:3:1", "unknown field `comand`"),
            ("a misspelt table", "[[tanks]]\nresource = \"Fuel\"", "Parts/p.toml:3:3", "unknown field `tanks`"),
            ("an unknown resource", "[[tank]]\nresource = \"Unobtainium\"\ncapacity_l = 1", "Parts/p.toml:4:12", "resource \"Unobtainium\" is not defined"),
            ("a tank with no capacity", "[[tank]]\nresource = \"Fuel\"", "Parts/p.toml:3:1", "missing field `capacity_l`"),
            ("a negative capacity", "[[tank]]\nresource = \"Fuel\"\ncapacity_l = -1", "Parts/p.toml:5:14", "`capacity_l = -1` is not a number of at least 0"),
            ("a capacity that is not a number", "[[tank]]\nresource = \"Fuel\"\ncapacity_l = \"lots\"", "Parts/p.toml:5:14", "invalid type: string \"lots\", expected f64"),
            ("an unknown insulation", "[[tank]]\nresource = \"Fuel\"\ncapacity_l = 1\ninsulation = \"wool\"", "Parts/p.toml:6:14", "unknown variant `wool`"),
            ("an engine with no thrust", "[engine]\nthrust_n = 0\nisp_s = 300\n[[engine.propellant]]\nresource = \"Fuel\"\nratio = 1", "Parts/p.toml:4:12", "`thrust_n = 0` is not a number above zero"),
            ("an engine burning nothing", "[engine]\nthrust_n = 1\nisp_s = 300", "Parts/p.toml:3:1", "the engine has no propellant with mass"),
            ("an engine burning only charge", "[engine]\nthrust_n = 1\nisp_s = 300\n[[engine.propellant]]\nresource = \"Charge\"\nratio = 1", "Parts/p.toml:3:1", "the engine has no propellant with mass"),
            ("two engines", "[engine]\nthrust_n = 1\nisp_s = 1\n[engine]\nthrust_n = 1\nisp_s = 1", "Parts/p.toml:6:2", "duplicate key"),
            ("a key twice", "command = true\ncommand = false", "Parts/p.toml:4:1", "duplicate key"),
            ("a truth that is neither", "command = \"maybe\"", "Parts/p.toml:3:11", "invalid type: string \"maybe\", expected a boolean"),
            ("an empty battery", "[battery]\ncapacity_j = 0", "Parts/p.toml:4:14", "`capacity_j = 0` is not a number above zero"),
            ("a NaN load", "[load]\npower_w = nan", "Parts/p.toml:4:11", "`power_w = NaN` is not a number of at least 0"),
            ("a fuel cell that stops below where it starts", "[fuel_cell]\npower_w = 1\nstart_below = 0.8\nstop_above = 0.2", "Parts/p.toml:3:1", "must start below where it stops"),
            ("an unknown key in a component", "[load]\npower_w = 1\nvolts = 2", "Parts/p.toml:5:1", "unknown field `volts`"),
            ("a negative impulse", "[decoupler]\nejection_impulse_ns = -1", "Parts/p.toml:4:23", "`ejection_impulse_ns = -1`"),
            ("text that is not TOML", "this is not toml", "Parts/p.toml:3:6", "expected"),
        ];
        let mut unexpected = Vec::new();
        for (what, body, place, words) in wrong {
            let d = part_with(body);
            assert_eq!(d.problems.len(), 1, "{what}: {:?}", d.problems);
            let problem = &d.problems[0];
            if !problem.starts_with(&format!("{place}: ")) || !problem.contains(words) {
                unexpected.push(format!("{what}: {problem}"));
            }
            assert!(d.parts.is_empty(), "{what}: a wrong definition is not used");
            assert_eq!(d.resources.len(), 2, "{what}: the other files are");
        }
        assert_eq!(unexpected, Vec::<String>::new());
    }

    #[test]
    fn the_part_and_its_mass_are_required_and_checked() {
        let one = |text: &str| read(&files(&[("p.toml", text)])).problems;
        let cases = [
            ("dry_mass_kg = 1\n", "p.toml:1:1", "missing field `part`"),
            ("part = \"a\"\n", "p.toml:1:1", "missing field `dry_mass_kg`"),
            ("part = \"\"\ndry_mass_kg = 1\n", "p.toml:1:8", "`part = \"\"` is not a name"),
            ("part = \"a\"\ndry_mass_kg = -3\n", "p.toml:2:15", "`dry_mass_kg = -3`"),
            ("part = \"a\"\ndry_mass_kg = inf\n", "p.toml:2:15", "`dry_mass_kg = inf`"),
            ("prat = \"a\"\ndry_mass_kg = 1\n", "p.toml:1:1", "unknown field `prat`"),
            ("", "p.toml:1:1", "missing field `part`"),
        ];
        let mut unexpected = Vec::new();
        for (text, place, words) in cases {
            let problems = one(text);
            assert_eq!(problems.len(), 1, "{text:?}: {problems:?}");
            if !problems[0].starts_with(&format!("{place}: ")) || !problems[0].contains(words) {
                unexpected.push(format!("{text:?}: {}", problems[0]));
            }
        }
        assert_eq!(unexpected, Vec::<String>::new());
    }

    #[test]
    fn a_part_defined_in_two_files_is_a_problem_naming_both() {
        let text = "part = \"a\"\ndry_mass_kg = 1\n";
        let d = read(&files(&[("one.toml", text), ("two.toml", text)]));
        assert_eq!(d.problems, vec!["two.toml:1:8: part \"a\" is already defined in one.toml".to_string()]);
        assert_eq!(d.parts.len(), 1);
    }

    #[test]
    fn resources_are_checked_too() {
        let text = "[[resource]]\nname = \"A\"\ndensity_kg_per_l = 1\n[[resource]]\nname = \"A\"\ndensity_kg_per_l = 2\n[[resource]]\nname = \"B\"\ndensity_kg_per_l = -1\n[[resource]]\nname = \"C\"\ndensity_kg_per_l = 1\nboiloff_per_s = -0.5\n";
        let d = read(&files(&[("r.toml", text)]));
        assert_eq!(
            d.problems,
            vec![
                "r.toml:5:8: resource \"A\" is already defined in r.toml".to_string(),
                "r.toml:9:20: `density_kg_per_l = -1` is not a number of at least 0".to_string(),
                "r.toml:13:17: `boiloff_per_s = -0.5` is not a number of at least 0".to_string(),
            ]
        );
        assert_eq!(d.resources, vec![ResourceDef { name: "A".into(), density: 1.0, boiloff_per_second: 0.0 }]);
        // A whole file that does not parse gives one problem and no resources.
        let d = read(&files(&[("r.toml", "[[resource]]\nname = \"A\"\ndensity_kg_per_l = 1\ncolour = \"red\"\n")]));
        assert_eq!(d.problems.len(), 1);
        assert!(d.problems[0].starts_with("r.toml:4:1: unknown field `colour`"), "{}", d.problems[0]);
        assert!(d.resources.is_empty());
        let d = read(&files(&[("r.toml", "[[resource]]\ndensity_kg_per_l = 1\n")]));
        assert!(d.problems[0].contains("missing field `name`"), "{}", d.problems[0]);
    }

    const NODES: &str = r#"[[attach_nodes]]
part = "tank"
nodes = [
  { id = "top", kind = "stack", position = [0.0, 0.9375, 0.0], orientation = [0.0, 1.0, 0.0], size = 1 },
  { id = "port", kind = "dock", position = [0.0, -0.2870818, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },
]
surface = { position = [0.625, 0.0, 0.0], orientation = [1.0, 0.0, 0.0], size = 1 }

[[attach_nodes.variant]]
name = "Short"
nodes = [
  { id = "top", kind = "stack", position = [0.0, 0.5, 0.0], orientation = [0.0, 1.0, 0.0], size = 1 },
  { id = "port", kind = "dock", position = [0.0, -0.2870818, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },
]
"#;

    #[test]
    fn extracted_attach_nodes_are_read_in_ksps_order_at_ksps_precision() {
        let d = read(&files(&[("nodes.toml", NODES)]));
        assert_eq!(d.problems, Vec::<String>::new());
        let set = &d.attach_nodes["tank"];
        let ids: Vec<(&str, NodeKind, i32)> = set.nodes.iter().map(|n| (n.id.as_str(), n.kind, n.size)).collect();
        assert_eq!(ids, vec![("top", NodeKind::Stack, 1), ("port", NodeKind::Dock, 0)]);
        assert_eq!(set.nodes[1].position[1], -0.2870818f32 as f64, "a node is the 32-bit number KSP holds");
        let surface = set.surface.as_ref().unwrap();
        assert_eq!((surface.id.as_str(), surface.kind, surface.position[0]), ("srfAttach", NodeKind::Surface, 0.625));
        assert_eq!(set.variants["Short"][0].position[1], 0.5);
        assert_eq!(set.variants["Short"][1], set.nodes[1]);
    }

    #[test]
    fn written_attach_nodes_read_back_exactly() {
        let mut sets = read(&files(&[("nodes.toml", NODES)])).attach_nodes;
        sets.insert("bare \"part\"".into(), NodeSet::default());
        sets.insert("odd".into(), NodeSet { nodes: vec![attach_node("a b", NodeKind::Stack, [1.0e-7, -0.1, 1.0 / 3.0], [0.0, 1.0, 0.0], -1)], ..Default::default() });
        let text = write_attach_nodes("Generated.\nDo not edit.", &sets);
        assert!(text.starts_with("# Generated.\n# Do not edit.\n"), "{text}");
        let back = read(&files(&[("out.toml", &text)]));
        assert_eq!(back.problems, Vec::<String>::new(), "{text}");
        assert_eq!(back.attach_nodes, sets);
    }

    #[test]
    fn wrong_attach_node_files_are_problems() {
        let cases = [
            (NODES.replace("kind = \"dock\", position = [0.0, -0.2870818, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },\n]\nsurface", "position = [0.0, 0.0, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },\n]\nsurface"), "an attach node has no `kind`"),
            (NODES.replace("[0.625, 0.0, 0.0]", "[nan, 0.0, 0.0]"), "a coordinate that is not a number"),
            (NODES.replace("name = \"Short\"\nnodes = [\n  { id = \"top\"", "name = \"Short\"\nnodes = [\n  { id = \"bottom\""), "does not have the part's own nodes"),
            (NODES.replace("size = 1 }\n\n", "size = 1, id = \"x\" }\n\n"), "a surface node has no `id` or `kind`"),
            (format!("{NODES}\n[[attach_nodes]]\npart = \"tank\"\n"), "the attach nodes of part \"tank\" are already given in nodes.toml"),
            (NODES.replace("size = 1 },\n  { id = \"port\", kind = \"dock\", position = [0.0, -0.2870818, 0.0], orientation = [0.0, -1.0, 0.0], size = 0 },\n]\nsurface", "size = 1, radius = 2 },\n]\nsurface"), "unknown field `radius`"),
        ];
        for (text, words) in cases {
            assert_ne!(text, NODES, "{words}: the case changes the file");
            let d = read(&files(&[("nodes.toml", &text)]));
            assert_eq!(d.problems.len(), 1, "{words}: {:?}", d.problems);
            assert!(d.problems[0].starts_with("nodes.toml:") && d.problems[0].contains(words), "{}", d.problems[0]);
        }
    }

    #[test]
    fn a_directory_is_read_whole_in_path_order_and_only_its_toml_files() {
        let dir = std::env::temp_dir().join(format!("nova-defs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Parts/Deep")).unwrap();
        std::fs::write(dir.join("Resources.toml"), RESOURCES).unwrap();
        std::fs::write(dir.join("Parts/Deep/b.toml"), "part = \"b\"\ndry_mass_kg = 2\n").unwrap();
        std::fs::write(dir.join("Parts/a.toml"), "part = \"a\"\ndry_mass_kg = 1\n").unwrap();
        std::fs::write(dir.join("Parts/readme.txt"), "not a definition").unwrap();
        std::fs::write(dir.join("Parts/ksp.cfg"), "PART\n{\n}\n").unwrap();
        let files = read_dir(&dir, "Data").unwrap();
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["Data/Parts/Deep/b.toml", "Data/Parts/a.toml", "Data/Resources.toml"]);
        let d = read(&files);
        assert_eq!(d.problems, Vec::<String>::new());
        assert_eq!(d.parts.iter().map(|p| (p.name.as_str(), p.file.as_str())).collect::<Vec<_>>(), vec![("b", "Data/Parts/Deep/b.toml"), ("a", "Data/Parts/a.toml")]);
        assert!(read_dir(&dir.join("nowhere"), "x").is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
