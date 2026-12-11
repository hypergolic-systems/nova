//! The census itself: every `PART` KSP would load, as its config states it.
//!
//! Nothing here judges anything; [`crate::matrix`] does that.

use std::collections::BTreeMap;

use ksp_cfg::{File, Node};
use serde_json::{json, Value};

/// A `MODULE` node of a part.
#[derive(Clone, Debug)]
pub struct Module {
    pub name: String,
    pub node: Node,
}

impl Module {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.node.get(key)
    }
    pub fn number(&self, key: &str) -> Option<f64> {
        self.node.number(key)
    }
    /// A stock boolean field: `true`/`True`/`TRUE`.
    pub fn flag(&self, key: &str) -> bool {
        self.node.get(key).is_some_and(|v| v.eq_ignore_ascii_case("true"))
    }
}

/// A `RESOURCE` node of a part, in stock units.
#[derive(Clone, Debug)]
pub struct Resource {
    pub name: String,
    pub amount: f64,
    pub max_amount: f64,
}

/// What a `ModulePartVariants` changes besides looks.
#[derive(Clone, Debug, Default)]
pub struct Variants {
    pub names: Vec<String>,
    pub base: Option<String>,
    /// Variants with a `mass` that is not zero.
    pub change_mass: usize,
    pub change_cost: usize,
    /// Variants with a `NODES` node.
    pub move_nodes: usize,
    /// Variants switching model objects (`GAMEOBJECTS`).
    pub switch_objects: usize,
}

#[derive(Clone, Debug)]
pub struct Part {
    /// KSP's name: the config's with `_` as `.`.
    pub name: String,
    pub title: String,
    /// The config file, below GameData.
    pub path: String,
    /// `Squad`, `MakingHistory` or `Serenity` (Breaking Ground).
    pub expansion: String,
    /// The config's `category`; empty where it has none.
    pub category: String,
    /// Not offered to the player: no category or `none`, or `TechHidden`.
    pub hidden: bool,
    pub tech: String,
    pub entry_cost: f64,
    pub cost: f64,
    /// Tonnes, as the config has it.
    pub mass_t: Option<f64>,
    pub crew: u32,
    /// `PhysicsSignificance = 1`: no rigid body; KSP adds its mass to its parent.
    pub physicsless: bool,
    pub cross_feed: bool,
    pub vessel_type: String,
    pub internal: bool,
    /// `node_stack_*` and `node_attach` values of the config.
    pub nodes_cfg: Vec<String>,
    /// `NODE {}` nodes: placed from a transform of the model.
    pub nodes_model: Vec<String>,
    /// Nodes that only exist or move under a module (`ModuleDynamicNodes`,
    /// a procedural fairing's interstage nodes).
    pub nodes_dynamic: bool,
    pub drag_cube_in_cfg: bool,
    /// An entry in the install's `PartDatabase.cfg` (drag cubes rendered by
    /// an earlier run with graphics).
    pub drag_cube_cached: Option<bool>,
    pub modules: Vec<Module>,
    pub resources: Vec<Resource>,
    pub variants: Option<Variants>,
    pub node: Node,
}

impl Part {
    pub fn has(&self, module: &str) -> bool {
        self.modules.iter().any(|m| m.name == module)
    }
    pub fn modules_named<'a>(&'a self, module: &'a str) -> impl Iterator<Item = &'a Module> + 'a {
        self.modules.iter().filter(move |m| m.name == module)
    }
    pub fn module_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.modules.iter().map(|m| m.name.as_str()).collect();
        names.sort();
        names.dedup();
        names
    }
    /// How the part's attach nodes are given.
    pub fn nodes_source(&self) -> &'static str {
        let moves = self.nodes_dynamic || self.variants.as_ref().is_some_and(|v| v.move_nodes > 0);
        match (self.nodes_cfg.is_empty(), self.nodes_model.is_empty(), moves) {
            (true, true, false) => "none",
            (false, true, false) => "cfg",
            (true, false, false) => "model",
            (false, false, false) => "cfg+model",
            (true, true, true) => "module",
            (false, true, true) => "cfg+module",
            (true, false, true) => "model+module",
            (false, false, true) => "cfg+model+module",
        }
    }
}

fn node_json(node: &Node) -> Value {
    let values: Vec<Value> = node.values.iter().map(|(k, v)| json!([k, v])).collect();
    let nodes: Vec<Value> = node.nodes.iter().map(node_json).collect();
    json!({ "name": node.name, "values": values, "nodes": nodes })
}

impl Part {
    /// Everything, for `parts.json`. Module nodes are whole: values as
    /// `[key, value]` pairs in file order (keys repeat), and child nodes.
    pub fn json(&self) -> Value {
        json!({
            "name": self.name,
            "title": self.title,
            "path": self.path,
            "expansion": self.expansion,
            "category": self.category,
            "hidden": self.hidden,
            "tech": self.tech,
            "entry_cost": self.entry_cost,
            "cost": self.cost,
            "mass_t": self.mass_t,
            "crew": self.crew,
            "physicsless": self.physicsless,
            "cross_feed": self.cross_feed,
            "vessel_type": self.vessel_type,
            "internal": self.internal,
            "attach_nodes": {
                "source": self.nodes_source(),
                "cfg": self.nodes_cfg,
                "model": self.nodes_model,
                "dynamic": self.nodes_dynamic,
            },
            "drag_cube": { "in_cfg": self.drag_cube_in_cfg, "cached": self.drag_cube_cached },
            "variants": self.variants.as_ref().map(|v| json!({
                "names": v.names, "base": v.base, "change_mass": v.change_mass, "change_cost": v.change_cost,
                "move_nodes": v.move_nodes, "switch_objects": v.switch_objects,
            })),
            "resources": self.resources.iter().map(|r| json!({"name": r.name, "amount": r.amount, "max_amount": r.max_amount})).collect::<Vec<_>>(),
            "modules": self.modules.iter().map(|m| node_json(&m.node)).collect::<Vec<_>>(),
        })
    }
}

/// A stock `RESOURCE_DEFINITION`.
#[derive(Clone, Debug)]
pub struct StockResource {
    pub name: String,
    pub title: String,
    /// Tonnes per unit.
    pub density: f64,
    /// Litres per unit, where stock says (`volume`; it uses it to pack cargo).
    pub volume: Option<f64>,
    pub flow_mode: String,
    pub transfer: String,
    pub unit_cost: f64,
    pub hsp: f64,
}

pub struct Census {
    pub parts: Vec<Part>,
    pub resources: Vec<StockResource>,
    /// Names defined more than once (the first is kept, as stock keeps it).
    pub repeated: Vec<String>,
    pub files: usize,
}

fn expansion(path: &str) -> String {
    let mut pieces = path.split('/');
    match (pieces.next(), pieces.next()) {
        (Some("SquadExpansion"), Some(which)) => which.to_string(),
        (Some(first), _) => first.to_string(),
        _ => String::new(),
    }
}

fn variants(module: &Node) -> Variants {
    let mut v = Variants { base: module.get("baseVariant").map(str::to_string), ..Default::default() };
    for variant in module.nodes_named("VARIANT") {
        v.names.push(variant.get("name").unwrap_or("").to_string());
        if variant.number("mass").is_some_and(|m| m != 0.0) {
            v.change_mass += 1;
        }
        if variant.number("cost").is_some_and(|c| c != 0.0) {
            v.change_cost += 1;
        }
        if variant.node("NODES").is_some() {
            v.move_nodes += 1;
        }
        if variant.node("GAMEOBJECTS").is_some() {
            v.switch_objects += 1;
        }
    }
    v
}

/// Urls with drag cubes in a `PartDatabase.cfg`.
pub fn cached_drag_cubes(text: &str) -> Vec<String> {
    let parsed = ksp_cfg::parse(text);
    parsed
        .root
        .nodes_named("PART")
        .filter(|p| p.node("DRAG_CUBE").is_some())
        .filter_map(|p| p.get("url").map(str::to_string))
        .collect()
}

pub fn census(files: &[File], drag_cache: Option<&[String]>) -> Census {
    let mut english: BTreeMap<&str, &str> = BTreeMap::new();
    for f in files {
        for node in f.parsed.root.nodes_named("Localization") {
            for (tag, text) in node.node("en-us").map(|n| n.values.as_slice()).unwrap_or_default() {
                english.entry(tag).or_insert(text);
            }
        }
    }
    let local = |text: Option<&str>, fallback: &str| match text {
        Some(tag) if tag.starts_with('#') => english.get(tag).copied().unwrap_or(tag).to_string(),
        Some(text) => text.to_string(),
        None => fallback.to_string(),
    };

    let mut resources = Vec::new();
    let mut parts: BTreeMap<String, Part> = BTreeMap::new();
    let mut repeated = Vec::new();
    for f in files {
        for node in f.parsed.root.nodes_named("RESOURCE_DEFINITION") {
            let name = node.get("name").unwrap_or("").to_string();
            resources.push(StockResource {
                title: local(node.get("displayName"), &name),
                name,
                density: node.number("density").unwrap_or(0.0),
                volume: node.number("volume"),
                flow_mode: node.get("flowMode").unwrap_or("").to_string(),
                transfer: node.get("transfer").unwrap_or("").to_string(),
                unit_cost: node.number("unitCost").unwrap_or(0.0),
                hsp: node.number("hsp").unwrap_or(0.0),
            });
        }
        for node in f.parsed.root.nodes_named("PART") {
            let Some(raw) = node.get("name").filter(|n| !n.is_empty()) else { continue };
            let name = raw.replace('_', ".");
            if parts.contains_key(&name) {
                repeated.push(name);
                continue;
            }
            let category = node.get("category").unwrap_or("").to_string();
            let hidden =
                category.is_empty() || category.eq_ignore_ascii_case("none") || node.get("TechHidden").is_some_and(|v| v.eq_ignore_ascii_case("true"));
            let modules: Vec<Module> = node
                .nodes_named("MODULE")
                .map(|m| Module { name: m.get("name").unwrap_or("").to_string(), node: m.clone() })
                .collect();
            let nodes_cfg: Vec<String> =
                node.values.iter().filter(|(k, _)| k.starts_with("node_")).map(|(k, _)| k.clone()).collect();
            let nodes_model: Vec<String> = node
                .nodes_named("NODE")
                .map(|n| format!("{}@{}", n.get("name").unwrap_or(""), n.get("transform").unwrap_or("")))
                .collect();
            // The part's url as PartDatabase.cfg has it: the file without
            // its extension, then the config's own name.
            let url = format!("{}/{}", f.path.trim_end_matches(".cfg"), raw);
            let part = Part {
                title: local(node.get("title"), &name),
                path: f.path.clone(),
                expansion: expansion(&f.path),
                hidden,
                tech: node.get("TechRequired").unwrap_or("").to_string(),
                entry_cost: node.number("entryCost").unwrap_or(0.0),
                cost: node.number("cost").unwrap_or(0.0),
                mass_t: node.number("mass"),
                crew: node.number("CrewCapacity").unwrap_or(0.0) as u32,
                physicsless: node.number("PhysicsSignificance").is_some_and(|p| p == 1.0),
                cross_feed: !node.get("fuelCrossFeed").is_some_and(|v| v.eq_ignore_ascii_case("false")),
                vessel_type: node.get("vesselType").unwrap_or("").to_string(),
                internal: node.node("INTERNAL").is_some(),
                nodes_cfg,
                nodes_model,
                nodes_dynamic: modules.iter().any(|m| m.name == "ModuleDynamicNodes" || m.name == "ModuleProceduralFairing"),
                drag_cube_in_cfg: node.node("DRAG_CUBE").is_some(),
                drag_cube_cached: drag_cache.map(|urls| urls.iter().any(|u| *u == url)),
                resources: node
                    .nodes_named("RESOURCE")
                    .map(|r| Resource {
                        name: r.get("name").unwrap_or("").to_string(),
                        amount: r.number("amount").unwrap_or(0.0),
                        max_amount: r.number("maxAmount").unwrap_or(0.0),
                    })
                    .collect(),
                variants: modules.iter().find(|m| m.name == "ModulePartVariants").map(|m| variants(&m.node)),
                modules,
                category,
                node: node.clone(),
                name: name.clone(),
            };
            parts.insert(name, part);
        }
    }
    Census { parts: parts.into_values().collect(), resources, repeated, files: files.len() }
}
