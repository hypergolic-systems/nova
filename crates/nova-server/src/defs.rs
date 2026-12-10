//! Part and resource definitions from KSP config files.
//!
//! One file serves both programs. KSP reads a `PART` for the model, the
//! attach nodes and the rendering, and keeps without looking at it any node
//! it does not know. The server reads the same `PART` for:
//!
//! - `name` (KSP's part name: `_` becomes `.`), `title`, `mass` (tonnes);
//! - the attach nodes (`node_stack_*`, `node_dock_*`, `node_attach`), scaled
//!   as KSP's part loader scales them;
//! - the **`NOVA` node**: what the part is to the simulation.
//!
//! ```text
//! PART
//! {
//!     name = cryoTank
//!     mass = 0.35                 // tonnes; Nova's dry mass unless NOVA says otherwise
//!     node_stack_top = 0, 1.2, 0, 0, 1, 0
//!     NOVA
//!     {
//!         dry_mass = 350          // kg; optional
//!         command = true          // optional: the vessel can be controlled from it
//!         TANK { resource = Liquid Hydrogen  capacity = 2000  insulation = BAC }
//!         BATTERY { capacity = 18000 }            // joules
//!         LOAD { watts = 30 }
//!         GENERATOR { watts = 40 }
//!         SOLAR { watts = 60 }
//!         ENGINE
//!         {
//!             thrust = 30000      // newtons
//!             isp = 420           // seconds, vacuum
//!             thrust_transform = thrustTransform
//!             PROPELLANT { resource = Liquid Hydrogen  ratio = 60 }
//!         }
//!         FUEL_CELL
//!         {
//!             watts = 50  start_below = 0.2  stop_above = 0.8
//!             REACTANT { resource = Liquid Hydrogen  litres_per_second = 1.25e-5 }
//!         }
//!         DECOUPLER { ejection_impulse = 500 }    // newton-seconds to each side
//!     }
//! }
//! ```
//!
//! (Each value on its own line: the format has no separator within one.)
//!
//! Resources are top-level `NOVA_RESOURCE { name, density, boiloff_per_second }`
//! nodes: litres and kg per litre.
//!
//! A `NOVA` node is read strictly. An unknown key or node, a missing or
//! impossible number, a resource nobody defines: each is a *problem*, the
//! part is left unsimulated, and no game starts until it is fixed. A typo
//! must not silently make a tank that holds nothing.
//!
//! # STAND-IN: stock parts
//!
//! Nova does not have parts of its own yet. For [`STOCK_STAND_INS`], seven
//! stock parts, the simulation data is derived from stock's own `MODULE`
//! and `RESOURCE` nodes by [`stand_in`]. Every provisional choice there is
//! marked STAND-IN. It goes when those parts have `NOVA` nodes or are
//! replaced.

use std::collections::BTreeMap;

use ksp_cfg::Node;
use sha2::{Digest, Sha256};

use crate::catalog::{
    AttachNode, DecouplerDef, EngineDef, FuelCellDef, NodeKind, PartDef, Propellant, ResourceDef, Source, TankDef,
    TIER_BAC, TIER_HEAVY_MLI, TIER_MLI, TIER_ZBO,
};

/// STAND-IN: the stock parts the server simulates from stock's own config
/// nodes. A stock part not listed is known by name, mass and attach nodes
/// only, keeps its stock modules in KSP, and cannot be launched.
pub const STOCK_STAND_INS: &[&str] = &[
    "probeCoreOcto.v2",  // OKTO: command, avionics load, small battery
    "batteryBankMini",   // Z-200 battery
    "fuelTankSmallFlat", // FL-T100
    "fuelTank",          // FL-T400
    "liquidEngine3.v2",  // LV-909 Terrier
    "liquidEngine2.v2",  // LV-T45 Swivel
    "Decoupler.1",       // TD-12
];

/// STAND-IN: one stock unit of ElectricCharge is a kilojoule.
pub const JOULES_PER_ELECTRIC_CHARGE: f64 = 1000.0;
/// STAND-IN: a stock unit of a fluid stands for a litre, so a density is
/// stock's tonnes per unit times this (kg per "litre").
pub const KG_PER_TONNE: f64 = 1000.0;
/// STAND-IN: stock applies a decoupler's `ejectionForce` (kN), half to each
/// side, for one physics frame of this many seconds.
pub const STOCK_EJECTION_SECONDS: f64 = 0.02;
const STOCK_ELECTRIC_CHARGE: &str = "ElectricCharge";

#[derive(Debug, Default)]
pub struct Definitions {
    pub resources: Vec<ResourceDef>,
    /// Every `PART`, in file order; a name can appear more than once.
    pub parts: Vec<PartDef>,
    /// What is wrong with Nova's own definitions. See the module
    /// documentation.
    pub problems: Vec<String>,
}

fn finite_at_least(node: &Node, key: &str, min: f64, what: &str) -> Result<f64, String> {
    let text = node.get(key).ok_or_else(|| format!("{what} has no `{key}`"))?;
    match ksp_cfg::number(text) {
        Some(x) if x >= min => Ok(x),
        _ => Err(format!("{what}: `{key} = {text}` is not a number of at least {min}")),
    }
}

fn positive(node: &Node, key: &str, what: &str) -> Result<f64, String> {
    let text = node.get(key).ok_or_else(|| format!("{what} has no `{key}`"))?;
    match ksp_cfg::number(text) {
        Some(x) if x > 0.0 => Ok(x),
        _ => Err(format!("{what}: `{key} = {text}` is not a number above zero")),
    }
}

/// Fails on any key or child node of `node` that is not listed: a
/// misspelling is an error, not something ignored.
fn only(node: &Node, keys: &[&str], nodes: &[&str], what: &str) -> Result<(), String> {
    for (k, _) in &node.values {
        if !keys.contains(&k.as_str()) {
            return Err(format!("{what}: unknown key `{k}`"));
        }
    }
    for n in &node.nodes {
        if !nodes.contains(&n.name.as_str()) {
            return Err(format!("{what}: unknown node `{}`", n.name));
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    for (k, _) in &node.values {
        if seen.contains(&k.as_str()) {
            return Err(format!("{what}: `{k}` is given twice"));
        }
        seen.push(k);
    }
    Ok(())
}

fn one<'a>(node: &'a Node, name: &'a str, what: &str) -> Result<Option<&'a Node>, String> {
    let mut found = node.nodes_named(name);
    let first = found.next();
    if found.next().is_some() {
        return Err(format!("{what}: more than one {name}"));
    }
    Ok(first)
}

fn truth(node: &Node, key: &str, what: &str) -> Result<bool, String> {
    match node.get(key) {
        None => Ok(false),
        Some(t) if t.eq_ignore_ascii_case("true") => Ok(true),
        Some(t) if t.eq_ignore_ascii_case("false") => Ok(false),
        Some(t) => Err(format!("{what}: `{key} = {t}` is neither true nor false")),
    }
}

/// The attach nodes of a `PART`, as `PartLoader` builds them: each
/// `node_stack_*` and `node_dock_*` line in order (KSP's `attachNodes`
/// index), `node_attach` apart, positions multiplied by `rescaleFactor`
/// (1.25 when absent) and by any `scale` given *before* the line.
fn attach_nodes(part: &Node) -> (Vec<AttachNode>, Option<AttachNode>) {
    let rescale = part.number("rescaleFactor").unwrap_or(1.25);
    let mut scale = rescale;
    let mut nodes = Vec::new();
    let mut surface = None;
    for (key, value) in &part.values {
        if key == "scale" || key == "exportScale" {
            if let Some(s) = ksp_cfg::number(value) {
                scale = s * rescale;
            }
            continue;
        }
        if !key.starts_with("node") {
            continue;
        }
        let words: Vec<&str> = key.split('_').collect();
        let Some(fields) = ksp_cfg::numbers(value).filter(|f| f.len() >= 6) else { continue };
        let kind = match words.get(1) {
            Some(&"stack") => NodeKind::Stack,
            Some(&"dock") => NodeKind::Dock,
            Some(&"attach") => NodeKind::Surface,
            _ => continue,
        };
        let node = AttachNode {
            id: if kind == NodeKind::Surface { "srfAttach".to_string() } else { words.get(2).unwrap_or(&"").to_string() },
            kind,
            position: [fields[0] * scale, fields[1] * scale, fields[2] * scale],
            orientation: [fields[3] * scale, fields[4] * scale, fields[5] * scale],
            size: fields.get(6).map_or(1, |s| *s as i32),
        };
        if kind == NodeKind::Surface {
            surface = Some(node);
        } else {
            nodes.push(node);
        }
    }
    (nodes, surface)
}

/// What the `NOVA` node of a part says. `resources` are the ones defined.
fn nova(part: &mut PartDef, node: &Node, resources: &BTreeMap<String, ResourceDef>) -> Result<(), String> {
    let what = format!("NOVA of part {:?}", part.name);
    only(
        node,
        &["dry_mass", "command"],
        &["TANK", "BATTERY", "LOAD", "GENERATOR", "SOLAR", "ENGINE", "FUEL_CELL", "DECOUPLER"],
        &what,
    )?;
    let known = |name: Option<&str>, what: &str| -> Result<ResourceDef, String> {
        let name = name.ok_or_else(|| format!("{what} has no `resource`"))?;
        resources.get(name).cloned().ok_or_else(|| format!("{what} uses resource {name:?}, which no NOVA_RESOURCE defines"))
    };
    if node.get("dry_mass").is_some() {
        part.dry_mass = finite_at_least(node, "dry_mass", 0.0, &what)?;
    }
    part.command = truth(node, "command", &what)?;

    for tank in node.nodes_named("TANK") {
        let what = format!("a TANK of part {:?}", part.name);
        only(tank, &["resource", "capacity", "insulation"], &[], &what)?;
        let resource = known(tank.get("resource"), &what)?;
        let tier = match tank.get("insulation") {
            None | Some("MLI") => TIER_MLI,
            Some("HEAVY_MLI") => TIER_HEAVY_MLI,
            Some("BAC") => TIER_BAC,
            Some("ZBO") => TIER_ZBO,
            Some(other) => return Err(format!("{what}: insulation {other:?} is not MLI, HEAVY_MLI, BAC or ZBO")),
        };
        part.tanks.push(TankDef { resource: resource.name, capacity: finite_at_least(tank, "capacity", 0.0, &what)?, tier });
    }
    let watts = |name: &str| -> Result<f64, String> {
        let what = format!("{name} of part {:?}", part.name);
        match one(node, name, &what)? {
            None => Ok(0.0),
            Some(n) => {
                only(n, &["watts"], &[], &what)?;
                finite_at_least(n, "watts", 0.0, &what)
            }
        }
    };
    part.load_watts = watts("LOAD")?;
    part.generator_watts = watts("GENERATOR")?;
    part.solar_watts = watts("SOLAR")?;
    if let Some(battery) = one(node, "BATTERY", &what)? {
        let what = format!("BATTERY of part {:?}", part.name);
        only(battery, &["capacity"], &[], &what)?;
        part.battery = Some(positive(battery, "capacity", &what)?);
    }
    if let Some(engine) = one(node, "ENGINE", &what)? {
        let what = format!("ENGINE of part {:?}", part.name);
        only(engine, &["thrust", "isp", "thrust_transform"], &["PROPELLANT"], &what)?;
        let mut propellants = Vec::new();
        for p in engine.nodes_named("PROPELLANT") {
            only(p, &["resource", "ratio"], &[], &what)?;
            let resource = known(p.get("resource"), &what)?;
            propellants.push(Propellant { resource: resource.name, ratio: positive(p, "ratio", &what)?, density: resource.density });
        }
        // An engine must burn something that has mass, or its volume flow
        // is undefined.
        if !propellants.iter().any(|p| p.density > 0.0) {
            return Err(format!("{what} has no propellant with mass"));
        }
        part.engine = Some(EngineDef {
            max_thrust: positive(engine, "thrust", &what)?,
            isp: positive(engine, "isp", &what)?,
            propellants,
            thrust_transform: engine.get("thrust_transform").unwrap_or("thrustTransform").to_string(),
        });
    }
    if let Some(cell) = one(node, "FUEL_CELL", &what)? {
        let what = format!("FUEL_CELL of part {:?}", part.name);
        only(cell, &["watts", "start_below", "stop_above"], &["REACTANT"], &what)?;
        let mut reactants = Vec::new();
        for r in cell.nodes_named("REACTANT") {
            only(r, &["resource", "litres_per_second"], &[], &what)?;
            reactants.push((known(r.get("resource"), &what)?.name, positive(r, "litres_per_second", &what)?));
        }
        let start_below = finite_at_least(cell, "start_below", 0.0, &what)?;
        let stop_above = finite_at_least(cell, "stop_above", 0.0, &what)?;
        if !(start_below < stop_above && stop_above <= 1.0) {
            return Err(format!("{what} must start below where it stops, within 0..1"));
        }
        part.fuel_cell = Some(FuelCellDef { watts: positive(cell, "watts", &what)?, reactants, start_below, stop_above });
    }
    if let Some(d) = one(node, "DECOUPLER", &what)? {
        let what = format!("DECOUPLER of part {:?}", part.name);
        only(d, &["ejection_impulse"], &[], &what)?;
        part.decoupler = Some(DecouplerDef {
            ejection_impulse: if d.get("ejection_impulse").is_some() {
                finite_at_least(d, "ejection_impulse", 0.0, &what)?
            } else {
                0.0
            },
        });
    }
    Ok(())
}

/// STAND-IN: a stock part's simulation data, from stock's own nodes. It
/// reads the config, which is the same before and after the client takes
/// the stock modules off the prefab.
///
/// - `RESOURCE`: ElectricCharge is a battery ([`JOULES_PER_ELECTRIC_CHARGE`]);
///   anything else is a tank slice of `maxAmount` litres, plain insulation.
///   The resource's density is stock's ([`KG_PER_TONNE`]) and it does not
///   boil off.
/// - `ModuleEngines`, `ModuleEnginesFX`: `maxThrust` (kN), the vacuum point
///   of `atmosphereCurve`, the `PROPELLANT` ratios.
/// - `ModuleDecouple`, `ModuleAnchoredDecoupler`: a decoupler, with stock's
///   `ejectionForce` as an impulse ([`STOCK_EJECTION_SECONDS`]).
/// - `ModuleCommand`: a command part; its ElectricCharge `rate` is a
///   constant load.
///
/// Everything else stock gives the part (reaction wheels, SAS, gimbals,
/// variants, cargo) is not simulated.
fn stand_in(
    part: &mut PartDef,
    node: &Node,
    stock_density: &BTreeMap<String, f64>,
    resources: &mut BTreeMap<String, ResourceDef>,
) -> Result<(), String> {
    let name = part.name.clone();
    let mut resource = |resource: Option<&str>| -> Result<ResourceDef, String> {
        let resource = resource.ok_or_else(|| format!("stock part {name:?} has a resource with no name"))?;
        let density = stock_density
            .get(resource)
            .ok_or_else(|| format!("stock part {name:?} uses resource {resource:?}, which no RESOURCE_DEFINITION defines"))?;
        let def = ResourceDef { name: resource.to_string(), density: density * KG_PER_TONNE, boiloff_per_second: 0.0 };
        match resources.get(resource) {
            Some(existing) if *existing != def => {
                Err(format!("resource {resource:?} is defined by both a NOVA_RESOURCE and stock, differently"))
            }
            _ => {
                resources.insert(resource.to_string(), def.clone());
                Ok(def)
            }
        }
    };
    for r in node.nodes_named("RESOURCE") {
        let what = format!("a RESOURCE of stock part {:?}", part.name);
        let capacity = finite_at_least(r, "maxAmount", 0.0, &what)?;
        if r.get("name") == Some(STOCK_ELECTRIC_CHARGE) {
            if capacity > 0.0 {
                part.battery = Some(part.battery.unwrap_or(0.0) + capacity * JOULES_PER_ELECTRIC_CHARGE);
            }
            continue;
        }
        let def = resource(r.get("name"))?;
        part.tanks.push(TankDef { resource: def.name, capacity, tier: TIER_MLI });
    }
    for module in node.nodes_named("MODULE") {
        match module.get("name") {
            Some("ModuleEngines" | "ModuleEnginesFX") => {
                let what = format!("the engine module of stock part {:?}", part.name);
                // atmosphereCurve: "key = <pressure, atm> <Isp, s>"; vacuum is 0.
                let isp = module
                    .node("atmosphereCurve")
                    .and_then(|curve| {
                        curve.get_all("key").find_map(|key| {
                            let mut fields = key.split_whitespace().map(ksp_cfg::number);
                            match (fields.next().flatten(), fields.next().flatten()) {
                                (Some(pressure), Some(isp)) if pressure == 0.0 => Some(isp),
                                _ => None,
                            }
                        })
                    })
                    .filter(|isp| *isp > 0.0)
                    .ok_or_else(|| format!("{what} has no vacuum point on its atmosphereCurve"))?;
                let mut propellants = Vec::new();
                for p in module.nodes_named("PROPELLANT") {
                    let def = resource(p.get("name"))?;
                    propellants.push(Propellant { resource: def.name, ratio: positive(p, "ratio", &what)?, density: def.density });
                }
                if !propellants.iter().any(|p| p.density > 0.0) {
                    return Err(format!("{what} has no propellant with mass"));
                }
                part.engine = Some(EngineDef {
                    max_thrust: positive(module, "maxThrust", &what)? * 1000.0,
                    isp,
                    propellants,
                    thrust_transform: module.get("thrustVectorTransformName").unwrap_or("thrustTransform").to_string(),
                });
            }
            Some("ModuleDecouple" | "ModuleAnchoredDecoupler") => {
                let force = module.number("ejectionForce").filter(|f| *f >= 0.0).unwrap_or(0.0);
                part.decoupler = Some(DecouplerDef { ejection_impulse: force * 1000.0 * 0.5 * STOCK_EJECTION_SECONDS });
            }
            Some("ModuleCommand") => {
                part.command = true;
                // The probe core's standing draw: RESOURCE { rate } is units
                // per second.
                for input in module.nodes_named("RESOURCE") {
                    if input.get("name") == Some(STOCK_ELECTRIC_CHARGE) {
                        part.load_watts += input.number("rate").filter(|r| *r >= 0.0).unwrap_or(0.0) * JOULES_PER_ELECTRIC_CHARGE;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Read every definition in `files`. See the module documentation.
pub fn read(files: &[ksp_cfg::File]) -> Definitions {
    let mut problems = Vec::new();

    // Titles: stock's are localisation tags, and the dictionary is a config
    // file like any other.
    let mut english: BTreeMap<&str, &str> = BTreeMap::new();
    let mut stock_density: BTreeMap<String, f64> = BTreeMap::new();
    let mut resources: BTreeMap<String, ResourceDef> = BTreeMap::new();
    for f in files {
        for node in &f.parsed.root.nodes {
            match node.name.as_str() {
                "Localization" => {
                    for (tag, text) in node.node("en-us").map(|n| n.values.as_slice()).unwrap_or_default() {
                        english.entry(tag).or_insert(text);
                    }
                }
                "RESOURCE_DEFINITION" => {
                    if let (Some(name), Some(density)) = (node.get("name"), node.number("density")) {
                        stock_density.entry(name.to_string()).or_insert(density);
                    }
                }
                "NOVA_RESOURCE" => {
                    let what = format!("NOVA_RESOURCE in {}", f.path);
                    let read = || -> Result<ResourceDef, String> {
                        only(node, &["name", "density", "boiloff_per_second"], &[], &what)?;
                        let name = node.get("name").filter(|n| !n.is_empty()).ok_or_else(|| format!("a {what} has no name"))?;
                        Ok(ResourceDef {
                            name: name.to_string(),
                            density: finite_at_least(node, "density", 0.0, &format!("{what} ({name})"))?,
                            boiloff_per_second: if node.get("boiloff_per_second").is_some() {
                                finite_at_least(node, "boiloff_per_second", 0.0, &format!("{what} ({name})"))?
                            } else {
                                0.0
                            },
                        })
                    };
                    match read() {
                        Ok(def) if resources.contains_key(&def.name) => {
                            problems.push(format!("resource {:?} is defined twice (again in {})", def.name, f.path))
                        }
                        Ok(def) => {
                            resources.insert(def.name.clone(), def);
                        }
                        Err(why) => problems.push(why),
                    }
                }
                _ => {}
            }
        }
    }

    // A NOVA node names Nova's resources, never one that is only there
    // because a stand-in part happened to be read first.
    let nova_resources = resources.clone();
    let mut parts = Vec::new();
    for f in files {
        let mut source = None;
        for node in f.parsed.root.nodes_named("PART") {
            let Some(name) = node.get("name").filter(|n| !n.is_empty()) else {
                if node.node("NOVA").is_some() {
                    problems.push(format!("a PART with a NOVA node in {} has no name", f.path));
                }
                continue;
            };
            let source = source
                .get_or_insert_with(|| Source { file: f.path.clone(), sha256: Sha256::digest(&f.bytes).to_vec() })
                .clone();
            let name = name.replace('_', ".");
            let title = match node.get("title") {
                Some(tag) if tag.starts_with('#') => english.get(tag).copied().unwrap_or(tag).to_string(),
                Some(text) => text.to_string(),
                None => name.clone(),
            };
            let (attach_nodes, surface_node) = attach_nodes(node);
            let mut part = PartDef {
                name,
                title,
                dry_mass: node.number("mass").filter(|m| *m >= 0.0).unwrap_or(0.0) * KG_PER_TONNE,
                attach_nodes,
                surface_node,
                source: Some(source),
                ..Default::default()
            };
            let plain = part.clone();
            let outcome = if let Some(n) = node.node("NOVA") {
                if node.nodes_named("NOVA").count() > 1 {
                    Some(Err(format!("part {:?} has more than one NOVA node", part.name)))
                } else if node.number("mass").is_none() && n.get("dry_mass").is_none() {
                    Some(Err(format!("part {:?} has neither `mass` nor a NOVA `dry_mass`", part.name)))
                } else {
                    Some(nova(&mut part, n, &nova_resources))
                }
            } else if STOCK_STAND_INS.contains(&part.name.as_str()) {
                Some(stand_in(&mut part, node, &stock_density, &mut resources))
            } else {
                None
            };
            match outcome {
                Some(Ok(())) => {
                    part.simulated = true;
                    parts.push(part);
                }
                Some(Err(why)) => {
                    problems.push(format!("{why} ({})", f.path));
                    parts.push(plain);
                }
                None => parts.push(part),
            }
        }
    }
    Definitions { resources: resources.into_values().collect(), parts, problems }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(texts: &[(&str, &str)]) -> Vec<ksp_cfg::File> {
        texts
            .iter()
            .map(|(path, text)| ksp_cfg::File { path: path.to_string(), bytes: text.as_bytes().to_vec(), parsed: ksp_cfg::parse(text) })
            .collect()
    }

    const RESOURCES: &str = "NOVA_RESOURCE\n{\n name = Fuel\n density = 0.8\n}\nNOVA_RESOURCE\n{\n name = Charge\n density = 0\n}\n";

    fn part_with(nova: &str) -> Definitions {
        let text = format!("PART\n{{\n name = thing_one\n mass = 0.5\n NOVA\n {{\n{nova}\n }}\n}}\n");
        read(&files(&[("r.cfg", RESOURCES), ("p.cfg", &text)]))
    }

    #[test]
    fn a_nova_node_is_the_parts_simulation_data() {
        let d = part_with(
            "command = true\nTANK\n{\n resource = Fuel\n capacity = 100\n insulation = ZBO\n}\nBATTERY\n{\n capacity = 5\n}\nLOAD\n{\n watts = 2\n}\nENGINE\n{\n thrust = 1000\n isp = 300\n PROPELLANT\n {\n  resource = Fuel\n  ratio = 1\n }\n}\nDECOUPLER\n{\n ejection_impulse = 40\n}",
        );
        assert_eq!(d.problems, Vec::<String>::new());
        let p = &d.parts[0];
        assert_eq!(p.name, "thing.one", "KSP's part name: _ becomes .");
        assert!(p.simulated && p.command);
        assert_eq!(p.dry_mass, 500.0);
        assert_eq!(p.tanks, vec![TankDef { resource: "Fuel".into(), capacity: 100.0, tier: TIER_ZBO }]);
        assert_eq!((p.battery, p.load_watts), (Some(5.0), 2.0));
        let e = p.engine.as_ref().unwrap();
        assert_eq!((e.max_thrust, e.isp, e.thrust_transform.as_str()), (1000.0, 300.0, "thrustTransform"));
        assert_eq!(e.propellants[0].density, 0.8);
        assert_eq!(p.decoupler, Some(DecouplerDef { ejection_impulse: 40.0 }));
        assert_eq!(p.source.as_ref().unwrap().file, "p.cfg");
        assert_eq!(p.source.as_ref().unwrap().sha256.len(), 32);
    }

    #[test]
    fn an_empty_nova_node_is_a_structural_part_and_no_node_is_not_simulated() {
        let d = part_with("");
        assert!(d.problems.is_empty() && d.parts[0].simulated && d.parts[0].engine.is_none());
        let d = read(&files(&[("p.cfg", "PART\n{\n name = plain\n mass = 0.5\n}\n")]));
        assert!(d.problems.is_empty());
        assert!(!d.parts[0].simulated);
        assert_eq!(d.parts[0].dry_mass, 500.0);
    }

    #[test]
    fn a_nova_node_is_read_strictly_and_a_wrong_one_leaves_the_part_unsimulated() {
        let wrong = [
            ("a misspelt key", "comand = true"),
            ("a misspelt node", "TANKS\n{\n}"),
            ("an unknown resource", "TANK\n{\n resource = Unobtainium\n capacity = 1\n}"),
            ("a tank with no capacity", "TANK\n{\n resource = Fuel\n}"),
            ("a negative capacity", "TANK\n{\n resource = Fuel\n capacity = -1\n}"),
            ("a capacity that is not a number", "TANK\n{\n resource = Fuel\n capacity = lots\n}"),
            ("an unknown insulation", "TANK\n{\n resource = Fuel\n capacity = 1\n insulation = WOOL\n}"),
            ("an engine with no thrust", "ENGINE\n{\n thrust = 0\n isp = 300\n PROPELLANT\n {\n  resource = Fuel\n  ratio = 1\n }\n}"),
            ("an engine burning nothing", "ENGINE\n{\n thrust = 1\n isp = 300\n}"),
            ("an engine burning only charge", "ENGINE\n{\n thrust = 1\n isp = 300\n PROPELLANT\n {\n  resource = Charge\n  ratio = 1\n }\n}"),
            ("two engines", "ENGINE\n{\n}\nENGINE\n{\n}"),
            ("a NaN mass", "dry_mass = NaN"),
            ("a key twice", "command = true\ncommand = false"),
            ("a truth that is neither", "command = maybe"),
            ("an empty battery", "BATTERY\n{\n capacity = 0\n}"),
            ("a fuel cell that stops below where it starts", "FUEL_CELL\n{\n watts = 1\n start_below = 0.8\n stop_above = 0.2\n}"),
            ("an unknown key in a module", "LOAD\n{\n watts = 1\n volts = 2\n}"),
        ];
        for (what, nova) in wrong {
            let d = part_with(nova);
            assert_eq!(d.problems.len(), 1, "{what}: {:?}", d.problems);
            assert!(d.problems[0].contains("thing.one") && d.problems[0].contains("p.cfg"), "{what}: {}", d.problems[0]);
            assert_eq!(d.parts.len(), 1, "{what}");
            let p = &d.parts[0];
            assert!(!p.simulated && p.tanks.is_empty() && p.engine.is_none() && !p.command, "{what}");
            assert_eq!(p.dry_mass, 500.0, "{what}: the part is still known for what KSP reads");
        }
    }

    #[test]
    fn resources_are_checked_too() {
        let d = read(&files(&[("r.cfg", "NOVA_RESOURCE\n{\n name = A\n density = 1\n}\nNOVA_RESOURCE\n{\n name = A\n density = 2\n}\nNOVA_RESOURCE\n{\n density = 2\n}\nNOVA_RESOURCE\n{\n name = B\n density = -1\n}\nNOVA_RESOURCE\n{\n name = C\n density = 1\n colour = red\n}\n")]));
        assert_eq!(d.problems.len(), 4, "{:?}", d.problems);
        assert_eq!(d.resources, vec![ResourceDef { name: "A".into(), density: 1.0, boiloff_per_second: 0.0 }]);
    }

    #[test]
    fn attach_nodes_follow_the_part_loader() {
        let text = "PART\n{\n name = n\n mass = 1\n node_stack_bottom = 0, -1, 0, 0, -1, 0, 2\n node_stack_top = 0, 1, 0, 0, 1, 0\n node_attach = 0.5, 0, 0, 1, 0, 0\n scale = 2\n node_dock_port_a = 0, 0, 1, 0, 0, 1\n node_stack_bad = 1, 2\n}\nPART\n{\n name = unscaled\n mass = 1\n rescaleFactor = 1\n node_stack_top = 0, 1, 0, 0, 1, 0\n}\n";
        let d = read(&files(&[("p.cfg", text)]));
        let p = &d.parts[0];
        // No rescaleFactor: 1.25.
        let ids: Vec<(&str, NodeKind, f64, i32)> =
            p.attach_nodes.iter().map(|n| (n.id.as_str(), n.kind, n.position[1] + n.position[2], n.size)).collect();
        assert_eq!(ids, vec![("bottom", NodeKind::Stack, -1.25, 2), ("top", NodeKind::Stack, 1.25, 1), ("port", NodeKind::Dock, 2.5, 1)]);
        assert_eq!(p.node("top").unwrap().0, 1, "the index is the config order, which is KSP's attachNodes index");
        let surface = p.surface_node.as_ref().unwrap();
        assert_eq!((surface.id.as_str(), surface.position[0]), ("srfAttach", 0.625));
        assert_eq!(d.parts[1].attach_nodes[0].position[1], 1.0);
    }
}
