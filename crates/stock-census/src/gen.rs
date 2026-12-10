//! First-draft Nova definitions from stock configs, and the check of the
//! hand-written ones against the same conversion.
//!
//! The conversion is the one the stand-in files state (`data/Parts/Stock`):
//! tonnes to kilograms, kilonewtons to newtons, a unit of ElectricCharge to
//! a kilojoule, a unit of any other resource to a litre. The last is a
//! stand-in the document argues against (§3); it is kept here so that what
//! is generated sits beside the seven files and the resource definitions
//! they use.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::matrix::{self, Need};
use crate::model::{Module, Part, StockResource};

pub const JOULES_PER_EC: f64 = 1000.0;
pub const LITRES_PER_UNIT: f64 = 1.0;
/// Stock applies a decoupler's `ejectionForce` (kN) as a force for one
/// physics frame (0.02 s), half to each side (`ModuleDecouple`,
/// `ModuleAnchoredDecoupler`): newton-seconds per side per kN.
pub const IMPULSE_PER_KN: f64 = 1000.0 * 0.02 * 0.5;
/// Not in any stock config: the old design's fuel-cell hysteresis.
pub const FUEL_CELL_START: f64 = 0.2;
pub const FUEL_CELL_STOP: f64 = 0.8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Engine {
    pub thrust_n: f64,
    pub isp_s: f64,
    pub transform: String,
    pub propellants: Vec<(String, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FuelCell {
    pub power_w: f64,
    pub reactants: Vec<(String, f64)>,
}

/// What the existing schema can say of a part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub dry_mass_kg: f64,
    pub command: bool,
    pub tanks: Vec<(String, f64)>,
    pub battery_j: Option<f64>,
    pub load_w: Option<f64>,
    pub generator_w: Option<f64>,
    pub solar_w: Option<f64>,
    pub engine: Option<Engine>,
    pub fuel_cell: Option<FuelCell>,
    pub decoupler_ns: Option<f64>,
    /// Facts of the config the schema has no place for, each of which makes
    /// the definition wrong rather than merely incomplete.
    pub gaps: Vec<String>,
}

/// How far a generated definition goes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Everything the part does is in the definition. Nothing is lost by
    /// taking its stock modules off (bar being storable in an inventory).
    Complete,
    /// The part does its job; what is lost is listed in the file.
    Functional,
    /// Not written: the part needs something the schema or the server lacks.
    None,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Complete => "complete",
            Level::Functional => "functional",
            Level::None => "none",
        }
    }
}

/// A number as the files have it: rid of binary noise, shortest form.
pub fn num(x: f64) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let digits = 10 - 1 - x.abs().log10().floor() as i32;
    let scale = 10f64.powi(digits);
    let rounded = (x * scale).round() / scale;
    let text = format!("{rounded}");
    // TOML has no bare exponent-free form problem: Rust prints f64 without one.
    text
}

fn vacuum_isp(module: &Module) -> Option<f64> {
    let curve = module.node.node("atmosphereCurve")?;
    curve.get_all("key").find_map(|k| {
        let mut fields = k.split_whitespace().map(ksp_cfg::number);
        match (fields.next()?, fields.next()?) {
            (Some(p), Some(isp)) if p == 0.0 => Some(isp),
            _ => None,
        }
    })
}

/// Isp at one atmosphere, by the curve's key at pressure 1 (no interpolation).
pub fn sea_level_isp(module: &Module) -> Option<f64> {
    let curve = module.node.node("atmosphereCurve")?;
    curve.get_all("key").find_map(|k| {
        let mut fields = k.split_whitespace().map(ksp_cfg::number);
        match (fields.next()?, fields.next()?) {
            (Some(p), Some(isp)) if p == 1.0 => Some(isp),
            _ => None,
        }
    })
}

pub fn is_engine(module: &Module) -> bool {
    module.name == "ModuleEngines" || module.name == "ModuleEnginesFX"
}

pub fn draft(part: &Part) -> Draft {
    let mut d = Draft { dry_mass_kg: part.mass_t.unwrap_or(0.0) * 1000.0, ..Default::default() };
    if part.mass_t.is_none() {
        d.gaps.push("the config has no mass".into());
    }
    let mut charge = 0.0;
    for r in &part.resources {
        match r.name.as_str() {
            "ElectricCharge" => {
                charge += r.max_amount;
                if r.amount != r.max_amount {
                    d.gaps.push(format!("the battery starts at {} of {} units; a battery starts full", r.amount, r.max_amount));
                }
            }
            "Ablator" | "IntakeAir" | "EVA Propellant" => d.gaps.push(format!("{} is not a tank resource", r.name)),
            name => {
                d.tanks.push((name.to_string(), r.max_amount * LITRES_PER_UNIT));
                if r.amount != r.max_amount {
                    d.gaps.push(format!("{name} starts at {} of {} units; every tank starts full", r.amount, r.max_amount));
                }
            }
        }
    }
    if charge > 0.0 {
        d.battery_j = Some(charge * JOULES_PER_EC);
    }
    let engines: Vec<&Module> = part.modules.iter().filter(|m| is_engine(m)).collect();
    if engines.len() > 1 {
        d.gaps.push(format!("{} engine modules; a part has one engine", engines.len()));
    }
    for m in &part.modules {
        match m.name.as_str() {
            "ModuleCommand" => {
                if m.number("minimumCrew").unwrap_or(1.0) > 0.0 {
                    d.gaps.push("command needs crew".into());
                } else {
                    d.command = true;
                }
                let draw: f64 = m
                    .node
                    .nodes_named("RESOURCE")
                    .filter(|r| r.get("name") == Some("ElectricCharge"))
                    .filter_map(|r| r.number("rate"))
                    .sum();
                if draw > 0.0 {
                    d.load_w = Some(d.load_w.unwrap_or(0.0) + draw * JOULES_PER_EC);
                }
            }
            "ModuleEngines" | "ModuleEnginesFX" if engines.len() == 1 => {
                let mut e = Engine {
                    thrust_n: m.number("maxThrust").unwrap_or(0.0) * 1000.0,
                    isp_s: vacuum_isp(m).unwrap_or(0.0),
                    transform: m.get("thrustVectorTransformName").unwrap_or("thrustTransform").to_string(),
                    propellants: Vec::new(),
                };
                for p in m.node.nodes_named("PROPELLANT") {
                    let name = p.get("name").unwrap_or("");
                    if name == "ElectricCharge" || name == "IntakeAir" {
                        d.gaps.push(format!("the engine consumes {name}, which is not a tank resource"));
                    }
                    e.propellants.push((name.to_string(), p.number("ratio").unwrap_or(0.0)));
                }
                if e.thrust_n <= 0.0 || e.isp_s <= 0.0 {
                    d.gaps.push("the engine has no thrust or no vacuum Isp".into());
                }
                d.engine = Some(e);
            }
            "ModuleGenerator" => {
                let out: f64 = m
                    .node
                    .nodes_named("OUTPUT_RESOURCE")
                    .filter(|r| r.get("name") == Some("ElectricCharge"))
                    .filter_map(|r| r.number("rate"))
                    .sum();
                if out > 0.0 {
                    d.generator_w = Some(out * JOULES_PER_EC);
                }
                if m.node.nodes_named("INPUT_RESOURCE").count() > 0 {
                    d.gaps.push("the generator has inputs".into());
                }
            }
            "ModuleDeployableSolarPanel" => {
                if let Some(rate) = m.number("chargeRate") {
                    d.solar_w = Some(rate * JOULES_PER_EC);
                }
            }
            "ModuleResourceConverter" if matrix::is_fuel_cell(m) => {
                if d.fuel_cell.is_some() {
                    d.gaps.push("more than one fuel cell".into());
                }
                let rate = |r: &ksp_cfg::Node| r.number("Ratio").unwrap_or(0.0);
                d.fuel_cell = Some(FuelCell {
                    power_w: m.node.nodes_named("OUTPUT_RESOURCE").map(rate).sum::<f64>() * JOULES_PER_EC,
                    reactants: m
                        .node
                        .nodes_named("INPUT_RESOURCE")
                        .map(|r| (r.get("ResourceName").unwrap_or("").to_string(), rate(r) * LITRES_PER_UNIT))
                        .collect(),
                });
            }
            "ModuleDecouple" | "ModuleAnchoredDecoupler" => {
                d.decoupler_ns = Some(m.number("ejectionForce").unwrap_or(10.0) * IMPULSE_PER_KN);
            }
            _ => {}
        }
    }
    d
}

/// Work items the generator stands in for by itself.
fn supplied(item: &str) -> bool {
    matrix::EXISTS.contains(&item) || item == "defs"
}

/// Needs that cost nothing when the stock module is taken off.
fn harmless(need: &Need) -> bool {
    need.from == "ModuleCargoPart" && !need.blocking
}

pub fn level(part: &Part, draft: &Draft, needs: &[Need]) -> Level {
    if part.hidden || !draft.gaps.is_empty() {
        return Level::None;
    }
    let unmet: Vec<&Need> = needs.iter().filter(|n| !supplied(n.item) && !harmless(n)).collect();
    if unmet.iter().any(|n| n.blocking) {
        Level::None
    } else if unmet.is_empty() {
        Level::Complete
    } else {
        Level::Functional
    }
}

/// The resources a draft names, besides electric charge.
pub fn resources_of(draft: &Draft) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = draft.tanks.iter().map(|(n, _)| n.clone()).collect();
    if let Some(e) = &draft.engine {
        names.extend(e.propellants.iter().map(|(n, _)| n.clone()));
    }
    if let Some(c) = &draft.fuel_cell {
        names.extend(c.reactants.iter().map(|(n, _)| n.clone()));
    }
    names
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// The definition file, in the shape of the hand-written ones.
pub fn toml(part: &Part, d: &Draft, needs: &[Need], level: Level) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "# GENERATED by stock-census from {}. Not hand-checked.", part.path);
    let _ = writeln!(s, "# STAND-IN: stock's {}, simulated until Nova has a part of its own.", part.title);
    let _ = writeln!(s, "# The values are stock's, converted: tonnes to kg, a unit of propellant to a");
    let _ = writeln!(s, "# litre, a unit of ElectricCharge to 1 kJ, kN to N.");
    let _ = writeln!(s, "part = {}", quoted(&part.name));
    let _ = writeln!(s, "stand_in = true");
    let _ = writeln!(s, "dry_mass_kg = {}", num(d.dry_mass_kg));
    if d.command {
        let _ = writeln!(s, "command = true");
    }
    for (resource, litres) in &d.tanks {
        let _ = writeln!(s, "\n[[tank]]\nresource = {}\ncapacity_l = {}", quoted(resource), num(*litres));
    }
    if let Some(j) = d.battery_j {
        let _ = writeln!(s, "\n[battery]\ncapacity_j = {}", num(j));
    }
    if let Some(w) = d.load_w {
        let _ = writeln!(s, "\n[load]\npower_w = {}", num(w));
    }
    if let Some(w) = d.generator_w {
        let _ = writeln!(s, "\n[generator]\npower_w = {}", num(w));
    }
    if let Some(w) = d.solar_w {
        let _ = writeln!(s, "\n[solar]\npower_w = {}", num(w));
    }
    if let Some(e) = &d.engine {
        let _ = writeln!(s, "\n[engine]\nthrust_n = {}\nisp_s = {}\nthrust_transform = {}", num(e.thrust_n), num(e.isp_s), quoted(&e.transform));
        for (resource, ratio) in &e.propellants {
            let _ = writeln!(s, "\n[[engine.propellant]]\nresource = {}\nratio = {}", quoted(resource), num(*ratio));
        }
    }
    if let Some(c) = &d.fuel_cell {
        let _ = writeln!(
            s,
            "\n[fuel_cell]\npower_w = {}\nstart_below = {}    # not stock's: stock runs a converter whenever it is switched on\nstop_above = {}",
            num(c.power_w),
            num(FUEL_CELL_START),
            num(FUEL_CELL_STOP)
        );
        for (resource, rate) in &c.reactants {
            let _ = writeln!(s, "\n[[fuel_cell.reactant]]\nresource = {}\nrate_l_per_s = {}", quoted(resource), num(*rate));
        }
    }
    if let Some(ns) = d.decoupler_ns {
        let _ = writeln!(s, "\n[decoupler]\nejection_impulse_ns = {}", num(ns));
    }
    let lost: Vec<&Need> = needs.iter().filter(|n| !supplied(n.item)).collect();
    if !lost.is_empty() {
        let _ = writeln!(s, "\n# Level: {}. Not simulated or lost with the stock modules:", level.label());
        for n in lost {
            let _ = writeln!(s, "#   {} ({})", matrix::item(n.item).title, n.from);
        }
    }
    if part.physicsless {
        let _ = writeln!(s, "# PhysicsSignificance = 1: KSP gives this part no rigid body and adds its mass to its parent.");
    }
    s
}

/// The `[[resource]]` file for `names`, at the stand-in convention: a stock
/// unit is a litre, so kg/L is stock's tonnes per unit times a thousand.
pub fn resources_toml(names: &BTreeSet<String>, stock: &[StockResource], already: &BTreeSet<String>) -> String {
    let mut s = String::from(
        "# GENERATED by stock-census. STAND-IN: stock resources the generated parts hold,\n# at the convention of Resources/Stock.toml: a stock unit stands for a litre.\n",
    );
    for name in names {
        if already.contains(name) {
            continue;
        }
        let Some(r) = stock.iter().find(|r| &r.name == name) else { continue };
        let _ = writeln!(s, "\n[[resource]]\nname = {}\ndensity_kg_per_l = {}", quoted(name), num(r.density * 1000.0 / LITRES_PER_UNIT));
    }
    s
}

/// Differences between a hand-written definition and the conversion of its
/// config, one line each.
pub fn compare(def: &nova_server::catalog::PartDef, d: &Draft) -> Vec<String> {
    let mut out = Vec::new();
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0);
    let mut number = |what: &str, file: f64, cfg: f64| {
        if !close(file, cfg) {
            out.push(format!("{what}: the file has {}, the config gives {}", num(file), num(cfg)));
        }
    };
    number("dry_mass_kg", def.dry_mass, d.dry_mass_kg);
    number("battery capacity_j", def.battery.unwrap_or(0.0), d.battery_j.unwrap_or(0.0));
    number("load power_w", def.load_watts, d.load_w.unwrap_or(0.0));
    number("generator power_w", def.generator_watts, d.generator_w.unwrap_or(0.0));
    number("solar power_w", def.solar_watts, d.solar_w.unwrap_or(0.0));
    number("decoupler ejection_impulse_ns", def.decoupler.as_ref().map_or(0.0, |x| x.ejection_impulse), d.decoupler_ns.unwrap_or(0.0));
    let file_tanks: Vec<(String, f64)> = def.tanks.iter().map(|t| (t.resource.clone(), t.capacity)).collect();
    if file_tanks.len() != d.tanks.len() || file_tanks.iter().zip(&d.tanks).any(|(a, b)| a.0 != b.0 || !close(a.1, b.1)) {
        out.push(format!("tanks: the file has {file_tanks:?}, the config gives {:?}", d.tanks));
    }
    if def.command != d.command {
        out.push(format!("command: the file has {}, the config gives {}", def.command, d.command));
    }
    match (&def.engine, &d.engine) {
        (None, None) => {}
        (Some(a), Some(b)) => {
            let mut number = |what: &str, file: f64, cfg: f64| {
                if !close(file, cfg) {
                    out.push(format!("{what}: the file has {}, the config gives {}", num(file), num(cfg)));
                }
            };
            number("engine thrust_n", a.max_thrust, b.thrust_n);
            number("engine isp_s", a.isp, b.isp_s);
            if a.thrust_transform != b.transform {
                out.push(format!("engine thrust_transform: the file has {:?}, the config gives {:?}", a.thrust_transform, b.transform));
            }
            let file: Vec<(String, f64)> = a.propellants.iter().map(|p| (p.resource.clone(), p.ratio)).collect();
            if file.len() != b.propellants.len() || file.iter().zip(&b.propellants).any(|(x, y)| x.0 != y.0 || !close(x.1, y.1)) {
                out.push(format!("engine propellants: the file has {file:?}, the config gives {:?}", b.propellants));
            }
        }
        (a, b) => out.push(format!("engine: the file has {}, the config gives {}", a.is_some(), b.is_some())),
    }
    if def.fuel_cell.is_some() != d.fuel_cell.is_some() {
        out.push("fuel cell: in one and not the other".into());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_lose_binary_noise_and_nothing_else() {
        assert_eq!(num(0.02 * 1000.0), "20");
        assert_eq!(num(0.0625 * 1000.0), "62.5");
        assert_eq!(num(0.0016875), "0.0016875");
        assert_eq!(num(215.0 * 1000.0), "215000");
        assert_eq!(num(0.0), "0");
        assert_eq!(num(1.0 / 3.0), "0.3333333333");
    }
}
