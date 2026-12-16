//! The parts that have a Nova design (`data/Parts`), against stock's parts:
//! which are simulated in full today, which carry components the server
//! does not simulate yet, and which stock parts have no design at all.
//!
//! A part has an identity in Nova only if it was designed: its definition
//! is checked in and hand-owned. A stock part with none is not a Nova
//! part; the tables here list those as the backlog, and nothing fills it
//! in automatically.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use nova_server::catalog::PartDef;
use nova_server::defs::{Definitions, INERT_COMPONENTS, UNUSED_ATTRIBUTES};

use crate::model::StockResource;
use crate::Entry;

/// How much of a definition the server acts on today.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Coverage {
    /// Everything it says.
    Full,
    /// Every component, but not every attribute of them.
    UnusedAttributes,
    /// It carries at least one component that is inert.
    InertComponents,
}

pub fn coverage(def: &PartDef) -> Coverage {
    if !def.inert.is_empty() {
        Coverage::InertComponents
    } else if !def.unused.is_empty() {
        Coverage::UnusedAttributes
    } else {
        Coverage::Full
    }
}

fn ticks<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    names.into_iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
}

pub fn is_stock(def: &PartDef) -> bool {
    def.file.contains("Parts/Stock/")
}

const AIR_BREATHING: &str = "no air-breathing model";
const LF_ONLY: &str = "nothing burned LiquidFuel alone";
const SEPARATOR: &str = "any decoupler could separate both sides";

/// The stock parts the old design removed from the game (`!PART`), with its
/// reason for each. A decision, kept here by hand now that the old patches
/// are gone: these are not in the backlog.
pub const REMOVED: &[(&str, &str)] = &[
    ("JetEngine", AIR_BREATHING),
    ("RAPIER", AIR_BREATHING),
    ("Separator.0", SEPARATOR),
    ("Separator.1", SEPARATOR),
    ("Separator.2", SEPARATOR),
    ("Separator.3", SEPARATOR),
    ("miniFuselage", LF_ONLY),
    ("miniJetEngine", AIR_BREATHING),
    ("mk2Fuselage", LF_ONLY),
    ("mk2FuselageShortLiquid", LF_ONLY),
    ("mk3FuselageLF.100", LF_ONLY),
    ("mk3FuselageLF.25", LF_ONLY),
    ("mk3FuselageLF.50", LF_ONLY),
    ("turboFanEngine", AIR_BREATHING),
    ("turboFanSize2", AIR_BREATHING),
    ("turboJet", AIR_BREATHING),
];

/// The names of [`REMOVED`].
pub fn removed() -> BTreeSet<String> {
    REMOVED.iter().map(|r| r.0.to_string()).collect()
}

/// Stock resources a Nova tank volume takes the place of.
const TANKED: &[&str] = &["LiquidFuel", "Oxidizer", "MonoPropellant", "XenonGas", "SolidFuel"];

/// The tables `designed`, `designed-categories`, `inert`, `backlog`,
/// `removed`, `tanks` and `chemistry`. `stock_resources` is the install's resources,
/// for stock's densities.
pub fn tables(entries: &[Entry], defs: &Definitions, stock_resources: &[StockResource]) -> BTreeMap<&'static str, String> {
    let mut out = BTreeMap::new();
    let by_name: BTreeMap<&str, &Entry> = entries.iter().map(|e| (e.part.name.as_str(), e)).collect();
    let stock: Vec<&PartDef> = defs.parts.iter().filter(|d| is_stock(d)).collect();
    let restock = defs.parts.iter().filter(|d| d.file.contains("Parts/Restock/")).count();
    let nova = defs.parts.iter().filter(|d| d.file.contains("Parts/Nova/")).count();
    let designed: BTreeMap<&str, &PartDef> = stock.iter().map(|d| (d.name.as_str(), *d)).collect();
    let player: Vec<&Entry> = entries.iter().filter(|e| !e.part.hidden).collect();
    let offered = |d: &PartDef| by_name.get(d.name.as_str()).is_some_and(|e| !e.part.hidden);
    let count = |c: Coverage, of: &[&PartDef]| of.iter().filter(|d| coverage(d) == c).count();
    let player_designed: Vec<&PartDef> = stock.iter().copied().filter(|d| offered(d)).collect();
    let removed: BTreeSet<&str> = REMOVED.iter().map(|r| r.0).collect();
    let player_removed = player.iter().filter(|e| removed.contains(e.part.name.as_str())).count();
    // Tonnes per unit of a stock resource a tank volume replaces; kg per
    // litre of one of Nova's.
    let stock_density = |name: &str| {
        if !TANKED.contains(&name) {
            return 0.0;
        }
        stock_resources.iter().find(|r| r.name == name).map_or(0.0, |r| r.density)
    };
    let density = |name: &str| defs.resources.iter().find(|r| r.name == name).map(|r| r.density);

    // ---- summary -----------------------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| | Count |\n|---|---:|");
    let _ = writeln!(s, "| Parts with a designed Nova definition (`data/Parts`) | {} |", defs.parts.len());
    let _ = writeln!(s, "| … stock parts (`data/Parts/Stock`) | {} |", stock.len());
    let _ = writeln!(s, "| …… offered to the player, of {} | {} |", player.len(), player_designed.len());
    let _ = writeln!(s, "| …… not offered ({}) | {} |", ticks(stock.iter().filter(|d| !offered(d)).map(|d| d.name.as_str())), stock.len() - player_designed.len());
    let _ = writeln!(s, "| … ReStock Plus parts (`data/Parts/Restock`) | {restock} |");
    if nova > 0 {
        let _ = writeln!(s, "| … Nova's own parts (`data/Parts/Nova`) | {nova} |");
    }
    let _ = writeln!(s, "| Of the {} player stock parts with a design: everything in the definition is simulated today | {} |", player_designed.len(), count(Coverage::Full, &player_designed));
    let _ = writeln!(s, "| … every component is simulated; some attributes are declared and unused | {} |", count(Coverage::UnusedAttributes, &player_designed));
    let _ = writeln!(s, "| … at least one component is declared and inert | {} |", count(Coverage::InertComponents, &player_designed));
    let _ = writeln!(s, "| Player stock parts the old design removed from the game (`!PART`) | {player_removed} |");
    let _ = writeln!(s, "| Player stock parts with no design: not Nova parts (the backlog) | {} |", player.len() - player_designed.len() - player_removed);
    out.insert("designed", s);

    // ---- by category ----------------------------------------------------------
    let mut categories: BTreeMap<&str, Vec<&Entry>> = BTreeMap::new();
    for e in &player {
        categories.entry(e.part.category.as_str()).or_default().push(e);
    }
    let mut s = String::new();
    let _ = writeln!(s, "| Category | Player parts | Designed | … all simulated | … unused attributes only | … inert components | Removed by the old design | No design |\n|---|---:|---:|---:|---:|---:|---:|---:|");
    let mut totals = [0usize; 7];
    for (category, parts) in &categories {
        let defs: Vec<&PartDef> = parts.iter().filter_map(|e| designed.get(e.part.name.as_str()).copied()).collect();
        let gone = parts.iter().filter(|e| removed.contains(e.part.name.as_str())).count();
        let row = [
            parts.len(),
            defs.len(),
            count(Coverage::Full, &defs),
            count(Coverage::UnusedAttributes, &defs),
            count(Coverage::InertComponents, &defs),
            gone,
            parts.len() - defs.len() - gone,
        ];
        for (total, x) in totals.iter_mut().zip(row) {
            *total += x;
        }
        let _ = writeln!(s, "| {category} | {} |", row.map(|x| x.to_string()).join(" | "));
    }
    let _ = writeln!(s, "| **All** | {} |", totals.map(|x| format!("**{x}**")).join(" | "));
    out.insert("designed-categories", s);

    // ---- what is declared and not simulated -------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Declared, not simulated | Stock parts | ReStock Plus parts | Stock parts carrying it |\n|---|---:|---:|---|");
    let line = |s: &mut String, label: &str, has: &dyn Fn(&PartDef) -> bool| {
        let with: Vec<&str> = stock.iter().filter(|d| has(d)).map(|d| d.name.as_str()).collect();
        let other = defs.parts.iter().filter(|d| !is_stock(d) && has(d)).count();
        if !with.is_empty() || other > 0 {
            let _ = writeln!(s, "| {label} | {} | {other} | {} |", with.len(), ticks(with.iter().copied()));
        }
    };
    for kind in INERT_COMPONENTS.iter().copied().chain(["solar"]) {
        let label = if kind == "solar" { "**inert** `[solar]` with a `deploy_animation`".to_string() } else { format!("**inert** `[{kind}]`") };
        line(&mut s, &label, &|d| d.inert.contains_key(kind));
    }
    for path in UNUSED_ATTRIBUTES {
        line(&mut s, &format!("unused `{path}`"), &|d| d.unused.contains_key(*path));
    }
    line(&mut s, "unused `rtg.*` (all but `power_w`)", &|d| d.unused.keys().any(|k| k.starts_with("rtg.")));
    out.insert("inert", s);

    // ---- the backlog ----------------------------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Category | No design | Parts |\n|---|---:|---|");
    for (category, parts) in &categories {
        let none: Vec<&str> = parts.iter().map(|e| e.part.name.as_str()).filter(|n| !designed.contains_key(n) && !removed.contains(n)).collect();
        if !none.is_empty() {
            let _ = writeln!(s, "| {category} | {} | {} |", none.len(), ticks(none.iter().copied()));
        }
    }
    out.insert("backlog", s);

    // ---- removed -------------------------------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Part | Title | Category | Why the old design removed it |\n|---|---|---|---|");
    for (name, why) in REMOVED {
        let (title, category) = by_name.get(name).map_or(("(not in this install)", ""), |e| (e.part.title.as_str(), e.part.category.as_str()));
        let _ = writeln!(s, "| `{name}` | {title} | {category} | {why} |");
    }
    out.insert("removed", s);

    // ---- how stock's tanks were converted --------------------------------------------
    // By what the part holds in stock: litres of Nova tank volume per stock
    // unit, and Nova's default contents against stock's, by mass.
    let mut kinds: BTreeMap<String, Vec<(&str, f64, f64)>> = BTreeMap::new();
    for d in &stock {
        let (Some(volume), Some(e)) = (&d.tank_volume, by_name.get(d.name.as_str())) else { continue };
        let held: Vec<&crate::model::Resource> = e.part.resources.iter().filter(|r| stock_density(&r.name) > 0.0).collect();
        if held.is_empty() {
            continue;
        }
        let units: f64 = held.iter().map(|r| r.max_amount).sum();
        let stock_kg: f64 = held.iter().map(|r| r.max_amount * stock_density(&r.name) * 1000.0).sum();
        let nova_kg: f64 = d.tanks.iter().map(|t| t.capacity * density(&t.resource).unwrap_or(0.0)).sum();
        let kind = format!(
            "{} → {}",
            held.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(" + "),
            d.tanks.iter().map(|t| t.resource.as_str()).collect::<Vec<_>>().join(" + ")
        );
        kinds.entry(kind).or_default().push((d.name.as_str(), volume.volume / units, nova_kg / stock_kg));
    }
    let mut s = String::new();
    let _ = writeln!(s, "| Stock contents → Nova default contents | Parts | Litres per stock unit | Nova mass / stock mass | More than 10 % from stock's mass |\n|---|---:|---:|---:|---|");
    let range = |values: &[f64], digits: usize| {
        let (lo, hi) = values.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
        if (hi - lo).abs() < 0.5 * 10f64.powi(-(digits as i32)) {
            format!("{lo:.digits$}")
        } else {
            format!("{lo:.digits$} – {hi:.digits$}")
        }
    };
    for (kind, parts) in &kinds {
        let off: Vec<String> = parts.iter().filter(|p| (p.2 - 1.0).abs() > 0.10).map(|p| format!("`{}` ({:.2})", p.0, p.2)).collect();
        let _ = writeln!(
            s,
            "| {kind} | {} | {} | {} | {} |",
            parts.len(),
            range(&parts.iter().map(|p| p.1).collect::<Vec<_>>(), 3),
            range(&parts.iter().map(|p| p.2).collect::<Vec<_>>(), 2),
            off.join(", ")
        );
    }
    out.insert("tanks", s);

    // ---- the mixtures -------------------------------------------------------------------
    struct Mix {
        propellants: Vec<(String, f64, f64)>,
        stock: Vec<String>,
        restock: usize,
    }
    let mut mixes: BTreeMap<String, Mix> = BTreeMap::new();
    for d in &defs.parts {
        let number = |v: &toml::Value| v.as_float().or(v.as_integer().map(|i| i as f64));
        let found: Option<(String, Vec<(String, f64, f64)>)> = if let Some(engine) = &d.engine {
            (!engine.chemistry.is_empty()).then(|| (engine.chemistry.clone(), engine.propellants.iter().map(|p| (p.resource.clone(), p.ratio, p.density)).collect()))
        } else {
            d.inert.get("ion_engine").and_then(|t| {
                let list = t.get("propellant")?.as_array()?;
                let propellants = list
                    .iter()
                    .filter_map(|p| {
                        let name = p.get("resource")?.as_str()?;
                        Some((name.to_string(), number(p.get("ratio")?)?, density(name)?))
                    })
                    .collect();
                Some((t.get("chemistry")?.as_str()?.to_string(), propellants))
            })
        };
        let Some((chemistry, propellants)) = found else { continue };
        let mix = mixes.entry(chemistry).or_insert(Mix { propellants, stock: Vec::new(), restock: 0 });
        if is_stock(d) {
            mix.stock.push(d.name.clone());
        } else {
            mix.restock += 1;
        }
    }
    let mut s = String::new();
    let _ = writeln!(s, "| Chemistry | Propellants, by volume | Mixture kg/L | By mass | Stock engines | ReStock Plus engines |\n|---|---|---:|---|---|---:|");
    for (chemistry, mix) in &mixes {
        let total: f64 = mix.propellants.iter().map(|p| p.1).sum();
        let mass: f64 = mix.propellants.iter().map(|p| p.1 * p.2).sum();
        let _ = writeln!(
            s,
            "| `{chemistry}` | {} | {} | {} | {} | {} |",
            mix.propellants.iter().map(|p| format!("{} {}", p.0, crate::gen::num(p.1))).collect::<Vec<_>>().join(" : "),
            crate::gen::num((mass / total * 1e4).round() / 1e4),
            mix.propellants.iter().map(|p| format!("{} {:.0} %", p.0, p.1 * p.2 / mass * 100.0)).collect::<Vec<_>>().join(", "),
            ticks(mix.stock.iter().map(String::as_str)),
            mix.restock
        );
    }
    out.insert("chemistry", s);
    out
}
