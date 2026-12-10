//! Delta-v of stock tank-and-engine stacks, stock's numbers against Nova's
//! design for the same parts (`data/Parts/Stock`).
//!
//! The design goal was "roughly the same": a stock tank holds a volume
//! chosen so that, with Nova's propellants, a stage is worth about what it
//! is in stock. This measures it. Nothing here tunes anything.
//!
//! Both sides use the same dry masses (the old design left stock's alone),
//! the same payload, full tanks and vacuum Isp. Stock burns what of the
//! tank's contents its engine can (a Nerv on an LF/Ox tank burns the
//! LiquidFuel; the Oxidizer is taken to be drained). Nova is given twice:
//! with each tank's default loadout, where the engine can burn it, and
//! with the tank volume filled for the engine at its mixture ratio, which
//! is what the editor's tank configuration is for.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use nova_server::catalog::{PartDef, G0};
use nova_server::defs::Definitions;

use crate::gen::num;
use crate::model::{Census, Part};

/// A stack: engine, tank (none: the engine has its own), how many tanks,
/// payload in kg.
const STACKS: &[(&str, &str, Option<&str>, usize, f64)] = &[
    ("FL-T400 + LV-909 \"Terrier\"", "liquidEngine3.v2", Some("fuelTank"), 1, 1000.0),
    ("FL-T800 + LV-T45 \"Swivel\"", "liquidEngine2.v2", Some("fuelTank.long"), 1, 2000.0),
    ("FL-T800 + LV-T30 \"Reliant\"", "liquidEngine.v2", Some("fuelTank.long"), 1, 2000.0),
    ("Oscar-B + 48-7S \"Spark\"", "liquidEngineMini.v2", Some("miniFuelTank"), 1, 200.0),
    ("Oscar-B + LV-1 \"Ant\"", "microEngine.v2", Some("miniFuelTank"), 1, 100.0),
    ("X200-16 + RE-L10 \"Poodle\"", "liquidEngine2-2.v2", Some("Rockomax16.BW"), 1, 5000.0),
    ("X200-32 + RE-I5 \"Skipper\"", "engineLargeSkipper.v2", Some("Rockomax32.BW"), 1, 10000.0),
    ("Jumbo-64 + RE-M3 \"Mainsail\"", "liquidEngineMainsail.v2", Some("Rockomax64.BW"), 1, 20000.0),
    ("S3-14400 + KR-2L+ \"Rhino\"", "Size3AdvancedEngine", Some("Size3LargeTank"), 1, 50000.0),
    ("S3-14400 + KS-25x4 \"Mammoth\"", "Size3EngineCluster", Some("Size3LargeTank"), 1, 50000.0),
    ("LFB KR-1x2 \"Twin-Boar\" (its own tank)", "Size2LFB.v2", None, 1, 20000.0),
    ("FL-T800 + T-1 \"Dart\"", "toroidalAerospike", Some("fuelTank.long"), 1, 2000.0),
    ("FL-T400 + LV-N \"Nerv\"", "nuclearEngine", Some("fuelTank"), 1, 2000.0),
    ("RT-5 \"Flea\"", "solidBooster.sm.v2", None, 1, 1000.0),
    ("RT-10 \"Hammer\"", "solidBooster.v2", None, 1, 2000.0),
    ("BACC \"Thumper\"", "solidBooster1-1", None, 1, 5000.0),
    ("S1 SRB-KD25k \"Kickback\"", "MassiveBooster", None, 1, 10000.0),
    ("FL-R25 + O-10 \"Puff\"", "omsEngine", Some("RCSFuelTank"), 1, 500.0),
    ("PB-X150 + IX-6315 \"Dawn\"", "ionEngine", Some("xenonTank"), 1, 300.0),
];

/// An engine as one side has it: vacuum Isp and its propellants with
/// their ratio (by volume, or by stock unit) and density (kg per litre or
/// per unit).
struct Burner {
    isp: f64,
    chemistry: String,
    propellants: Vec<(String, f64, f64)>,
}

/// How much of `held` (name, amount) the burner can burn, in kg: the
/// mixture limits it, and what is left over is not carried.
fn burnable(burner: &Burner, held: &BTreeMap<String, f64>) -> f64 {
    let batches = burner.propellants.iter().map(|(name, ratio, _)| held.get(name).copied().unwrap_or(0.0) / ratio).fold(f64::INFINITY, f64::min);
    if !batches.is_finite() {
        return 0.0;
    }
    burner.propellants.iter().map(|(_, ratio, density)| batches * ratio * density).sum()
}

fn delta_v(isp: f64, dry: f64, propellant: f64) -> f64 {
    isp * G0 * ((dry + propellant) / dry).ln()
}

fn stock_burner(part: &Part, census: &Census) -> Option<Burner> {
    let module = part.modules.iter().find(|m| crate::gen::is_engine(m))?;
    let density = |name: &str| census.resources.iter().find(|r| r.name == name).map_or(0.0, |r| r.density * 1000.0);
    let propellants: Vec<(String, f64, f64)> = module
        .node
        .nodes_named("PROPELLANT")
        .filter_map(|p| Some((p.get("name")?.to_string(), p.number("ratio")?, density(p.get("name")?))))
        // Electric charge and intake air are not carried as propellant mass.
        .filter(|(name, _, density)| *density > 0.0 && name != "IntakeAir")
        .collect();
    Some(Burner { isp: crate::gen::vacuum_isp(module)?, chemistry: propellants.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join("+"), propellants })
}

fn nova_burner(def: &PartDef, defs: &Definitions) -> Option<Burner> {
    if let Some(engine) = &def.engine {
        let chemistry = def.unused.get("engine.chemistry").and_then(|c| c.as_str()).unwrap_or("?").to_string();
        return Some(Burner { isp: engine.isp, chemistry, propellants: engine.propellants.iter().map(|p| (p.resource.clone(), p.ratio, p.density)).collect() });
    }
    // Declared, not simulated: read as written.
    let table = def.inert.get("nuclear_engine").or(def.inert.get("ion_engine"))?;
    let number = |v: &toml::Value| v.as_float().or(v.as_integer().map(|i| i as f64));
    let propellants = table
        .get("propellant")?
        .as_array()?
        .iter()
        .filter_map(|p| {
            let name = p.get("resource")?.as_str()?;
            let density = defs.resources.iter().find(|r| r.name == name)?.density;
            Some((name.to_string(), number(p.get("ratio")?)?, density))
        })
        .collect();
    Some(Burner { isp: number(table.get("isp_s")?)?, chemistry: table.get("chemistry").and_then(|c| c.as_str()).unwrap_or("?").to_string(), propellants })
}

/// One stack on both sides. Masses in kg.
struct Row {
    dry: f64,
    stock_isp: f64,
    stock_propellant: f64,
    nova_isp: f64,
    chemistry: String,
    /// With the tanks' default loadout; `None` where the engine cannot burn it.
    nova_default: Option<f64>,
    /// With the tank volume filled for the engine.
    nova_configured: f64,
}

impl Row {
    fn stock_dv(&self) -> f64 {
        delta_v(self.stock_isp, self.dry, self.stock_propellant)
    }
    fn default_dv(&self) -> Option<f64> {
        self.nova_default.map(|p| delta_v(self.nova_isp, self.dry, p))
    }
    fn configured_dv(&self) -> f64 {
        delta_v(self.nova_isp, self.dry, self.nova_configured)
    }
}

struct Sides<'a> {
    census: &'a Census,
    defs: &'a Definitions,
}

impl Sides<'_> {
    fn stock(&self, name: &str) -> Option<&Part> {
        self.census.parts.iter().find(|p| p.name == name)
    }
    fn nova(&self, name: &str) -> Option<&PartDef> {
        self.defs.parts.iter().find(|p| p.name == name && p.file.contains("Parts/Stock/"))
    }

    fn row(&self, engine: &str, tank: Option<&str>, tanks: usize, payload: f64) -> Option<Row> {
        let (stock_engine, nova_engine) = (self.stock(engine)?, self.nova(engine)?);
        let (stock_burner, nova_burner) = (stock_burner(stock_engine, self.census)?, nova_burner(nova_engine, self.defs)?);
        // The parts that hold propellant: the tanks, and the engine itself.
        let mut holders: Vec<(&Part, &PartDef, f64)> = vec![(stock_engine, nova_engine, 1.0)];
        if let Some(tank) = tank {
            holders.push((self.stock(tank)?, self.nova(tank)?, tanks as f64));
        }
        let mut dry = payload;
        let (mut stock_held, mut nova_held): (BTreeMap<String, f64>, BTreeMap<String, f64>) = Default::default();
        let mut volume = 0.0;
        for (stock, nova, count) in &holders {
            dry += nova.dry_mass * count;
            for r in &stock.resources {
                *stock_held.entry(r.name.clone()).or_default() += r.max_amount * count;
            }
            for t in &nova.tanks {
                *nova_held.entry(t.resource.clone()).or_default() += t.capacity * count;
            }
            if let Some(v) = &nova.tank_volume {
                // A volume that holds one thing only is not reconfigured.
                let can = v.holds.as_ref().is_none_or(|h| nova_burner.propellants.iter().all(|p| h.contains(&p.0)));
                volume += if can { v.volume * count } else { 0.0 };
            }
        }
        let ratio: f64 = nova_burner.propellants.iter().map(|p| p.1).sum();
        let mix: f64 = nova_burner.propellants.iter().map(|p| p.1 * p.2).sum::<f64>() / ratio;
        let default = burnable(&nova_burner, &nova_held);
        Some(Row {
            dry,
            stock_isp: stock_burner.isp,
            stock_propellant: burnable(&stock_burner, &stock_held),
            nova_isp: nova_burner.isp,
            chemistry: nova_burner.chemistry.clone(),
            nova_default: (default > 0.0).then_some(default),
            nova_configured: volume * mix,
        })
        .filter(|r| r.stock_propellant > 0.0 && r.nova_configured > 0.0)
    }
}

fn t(kg: f64) -> String {
    num((kg / 10.0).round() / 100.0)
}

fn percent(ratio: f64) -> String {
    format!("{:+.0} %", (ratio - 1.0) * 100.0)
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    }
}

/// The tables `deltav`, `deltav-chemistry` and `deltav-engines`.
pub fn tables(census: &Census, defs: &Definitions) -> BTreeMap<&'static str, String> {
    let sides = Sides { census, defs };
    let mut out = BTreeMap::new();

    // ---- representative stacks ---------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Stack | Payload t | Dry t | Stock: propellant t | Isp s | Δv m/s | Nova as shipped: propellant t | Isp s | Δv m/s | vs stock | Nova, tank filled for the engine: propellant t | Δv m/s | vs stock |");
    let _ = writeln!(s, "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let mut missing = Vec::new();
    for (title, engine, tank, tanks, payload) in STACKS {
        let Some(r) = sides.row(engine, *tank, *tanks, *payload) else {
            missing.push(*title);
            continue;
        };
        let stock = r.stock_dv();
        let shipped = match (r.nova_default, r.default_dv()) {
            (Some(p), Some(dv)) => format!("{} | {} | {:.0} | {}", t(p), num(r.nova_isp), dv, percent(dv / stock)),
            _ => format!("cannot burn it ({}) | {} | – | –", r.chemistry, num(r.nova_isp)),
        };
        let _ = writeln!(
            s,
            "| {title} | {} | {} | {} | {} | {:.0} | {shipped} | {} | {:.0} | {} |",
            t(*payload),
            t(r.dry),
            t(r.stock_propellant),
            num(r.stock_isp),
            stock,
            t(r.nova_configured),
            r.configured_dv(),
            percent(r.configured_dv() / stock)
        );
    }
    let _ = writeln!(s, "\nDry mass is the engine, the tank and the payload; it is the same on both sides. Wet mass is dry plus propellant. \"As shipped\" is the tank's default loadout (kerosene and oxygen for every stock LF/Ox tank); \"filled for the engine\" is the tank's whole volume at the engine's mixture ratio.");
    if !missing.is_empty() {
        let _ = writeln!(s, "\nNot computed (a part has no design, or no engine on one side): {}.", missing.join("; "));
    }
    out.insert("deltav", s);

    // ---- every plausible pair ----------------------------------------------------
    // Engines and tanks that have a design; a pair is plausible when the
    // engine is between 1 % and 50 % of the full stock tank's mass.
    let mut pairs: Vec<(&PartDef, Option<&PartDef>, Row)> = Vec::new();
    let engines: Vec<&PartDef> = defs.parts.iter().filter(|p| p.file.contains("Parts/Stock/") && nova_burner(p, defs).is_some()).collect();
    let tanks: Vec<&PartDef> = defs.parts.iter().filter(|p| p.file.contains("Parts/Stock/") && p.tank_volume.is_some() && nova_burner(p, defs).is_none() && !p.command).collect();
    for engine in &engines {
        let Some(stock_engine) = sides.stock(&engine.name) else { continue };
        if stock_engine.hidden {
            continue;
        }
        if engine.tank_volume.is_some() {
            // Its own tank: a payload of half its full stock mass.
            let wet = engine.dry_mass + stock_engine.resources.iter().map(|r| r.max_amount * census.resources.iter().find(|x| x.name == r.name).map_or(0.0, |x| x.density * 1000.0)).sum::<f64>();
            if let Some(row) = sides.row(&engine.name, None, 1, wet / 2.0) {
                pairs.push((engine, None, row));
            }
            continue;
        }
        for tank in &tanks {
            let Some(stock_tank) = sides.stock(&tank.name) else { continue };
            let wet = tank.dry_mass + stock_tank.resources.iter().map(|r| r.max_amount * census.resources.iter().find(|x| x.name == r.name).map_or(0.0, |x| x.density * 1000.0)).sum::<f64>();
            if stock_tank.hidden || !(0.01..=0.5).contains(&(engine.dry_mass / wet)) {
                continue;
            }
            if let Some(row) = sides.row(&engine.name, Some(&tank.name), 1, wet / 2.0) {
                pairs.push((engine, Some(tank), row));
            }
        }
    }

    let mut by_chemistry: BTreeMap<String, Vec<&(&PartDef, Option<&PartDef>, Row)>> = BTreeMap::new();
    for pair in &pairs {
        by_chemistry.entry(pair.2.chemistry.clone()).or_default().push(pair);
    }
    let spread = |values: &mut Vec<f64>| -> String {
        if values.is_empty() {
            return "– | – | –".to_string();
        }
        let m = median(values);
        format!("{} | {} | {}", percent(values[0]), percent(m), percent(values[values.len() - 1]))
    };
    let mut s = String::new();
    let _ = writeln!(s, "| Nova chemistry | Engines | Stacks | Stacks that burn the default loadout | … Δv vs stock: least | median | most | Tank filled for the engine, Δv vs stock: least | median | most |");
    let _ = writeln!(s, "|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let mut all_default = Vec::new();
    let mut all_configured = Vec::new();
    for (chemistry, rows) in &by_chemistry {
        let mut default: Vec<f64> = rows.iter().filter_map(|p| p.2.default_dv().map(|dv| dv / p.2.stock_dv())).collect();
        let mut configured: Vec<f64> = rows.iter().map(|p| p.2.configured_dv() / p.2.stock_dv()).collect();
        all_default.extend(default.iter().copied());
        all_configured.extend(configured.iter().copied());
        let engines: std::collections::BTreeSet<&str> = rows.iter().map(|p| p.0.name.as_str()).collect();
        let _ = writeln!(s, "| {chemistry} | {} | {} | {} | {} | {} |", engines.len(), rows.len(), default.len(), spread(&mut default), spread(&mut configured));
    }
    let n = (all_default.len(), all_configured.len());
    let _ = writeln!(s, "| **All** | {} | {} | {} | {} | {} |", engines.iter().filter(|e| pairs.iter().any(|p| p.0.name == e.name)).count(), n.1, n.0, spread(&mut all_default), spread(&mut all_configured));
    let within = |values: &[f64], band: f64| values.iter().filter(|r| (*r - 1.0).abs() <= band).count();
    let _ = writeln!(
        s,
        "\nA stack is one engine under one tank, for every engine and tank with a design where the engine weighs between 1 % and 50 % of the full stock tank, with a payload of half the full stock tank; an engine with its own tank is a stack by itself. Tank filled for the engine: {} of {} stacks are within 10 % of stock's Δv, {} within 20 %. Default loadout: {} of the {} that can burn it are within 10 %.",
        within(&all_configured, 0.10),
        n.1,
        within(&all_configured, 0.20),
        within(&all_default, 0.10),
        n.0
    );
    out.insert("deltav-chemistry", s);

    let mut s = String::new();
    let _ = writeln!(s, "| Engine | Nova chemistry | Isp s, stock | Isp s, Nova | Stacks | Default loadout, Δv vs stock | Tank filled for the engine, Δv vs stock: least | median | most | |");
    let _ = writeln!(s, "|---|---|---:|---:|---:|---:|---:|---:|---:|---|");
    for engine in &engines {
        let rows: Vec<&Row> = pairs.iter().filter(|p| p.0.name == engine.name).map(|p| &p.2).collect();
        let Some(first) = rows.first() else { continue };
        let mut default: Vec<f64> = rows.iter().filter_map(|r| r.default_dv().map(|dv| dv / r.stock_dv())).collect();
        let mut configured: Vec<f64> = rows.iter().map(|r| r.configured_dv() / r.stock_dv()).collect();
        let m = median(&mut configured.clone());
        let shipped = if default.is_empty() { "cannot burn it".to_string() } else { percent(median(&mut default)) };
        let _ = writeln!(
            s,
            "| `{}` {} | {} | {} | {} | {} | {shipped} | {} | {} |",
            engine.name,
            sides.stock(&engine.name).map_or("", |p| p.title.as_str()),
            first.chemistry,
            num(first.stock_isp),
            num(first.nova_isp),
            rows.len(),
            spread(&mut configured),
            if (m - 1.0).abs() > 0.10 { "**outlier**" } else { "" }
        );
    }
    let _ = writeln!(s, "\nAn outlier is an engine whose median stack, with its tank filled for it, is more than 10 % from stock's Δv.");
    out.insert("deltav-engines", s);
    out
}
