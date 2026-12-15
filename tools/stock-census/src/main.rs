//! `stock-census`: what stock KSP's parts are made of, against what Nova
//! simulates. Its tables are written into `tools/stock-census/README.md`; the
//! rules it measures against are `specs/part-data.md`.
//!
//! ```text
//! stock-census [--gamedata DIR] [--definitions DIR] [--out DIR] [--doc FILE] [--with item,item,...]
//! stock-census port [--gamedata DIR] [--restock DIR] [--overrides DIR] [--data DIR] [--check]
//! ```
//!
//! `port` writes Nova's definitions of the parts the old design covered
//! (`legacy/configs/overrides`) into `data/Parts`; see [`port`]. ReStock
//! Plus's parts are read from an install that has them (`--restock DIR` or
//! `$RESTOCK_GAMEDATA`); without one its definitions are left alone.
//!
//! The census itself:
//!
//! - `--gamedata`: a KSP install's GameData (default `$KSP_GAMEDATA`, else
//!   `game/GameData` in the repository).
//! - `--definitions`: Nova's definitions, checked against the configs
//!   (default `data` in the repository).
//! - `--out`: where everything is written (default `target/stock-census`):
//!   `parts.json`, `parts.csv`, `modules.csv`, `resources.csv`,
//!   `engines.csv`, `tables.md`, and `generated/` (draft definitions: an
//!   analysis aid, never copied into `data/`).
//! - `--doc`: a Markdown file whose `<!-- census:NAME -->` ...
//!   `<!-- /census:NAME -->` blocks are replaced by the tables of that name.
//! - `--with`: print how many parts work with these work items built on top
//!   of what exists (ids as in the work-item table), and stop.

mod designed;
mod dv;
mod gen;
mod matrix;
mod model;
mod port;
mod tables;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::json;

use gen::Level;
use matrix::{Need, EXISTS, ITEMS, MILESTONES, ROWS};
use model::Part;

struct Args {
    gamedata: PathBuf,
    definitions: PathBuf,
    out: PathBuf,
    doc: Option<PathBuf>,
    with: Option<Vec<String>>,
}

fn args() -> Result<Args> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut a = Args {
        gamedata: std::env::var_os("KSP_GAMEDATA").map(PathBuf::from).unwrap_or_else(|| root.join("game/GameData")),
        definitions: root.join("data"),
        out: root.join("target/stock-census"),
        doc: None,
        with: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || it.next().with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--gamedata" => a.gamedata = value()?.into(),
            "--definitions" => a.definitions = value()?.into(),
            "--out" => a.out = value()?.into(),
            "--doc" => a.doc = Some(value()?.into()),
            "--with" => a.with = Some(value()?.split(',').map(str::to_string).collect()),
            other => bail!("unknown argument {other:?}; see the top of tools/stock-census/src/main.rs"),
        }
    }
    Ok(a)
}

/// A part with what was worked out for it.
pub struct Entry<'a> {
    pub part: &'a Part,
    pub needs: Vec<Need>,
    pub draft: gen::Draft,
    pub level: Level,
    pub functional_at: Option<usize>,
    pub complete_at: Option<usize>,
}

impl Entry<'_> {
    pub fn works_with(&self, built: &BTreeSet<&str>) -> bool {
        self.needs.iter().filter(|n| n.blocking).all(|n| built.contains(n.item))
    }
    pub fn complete_with(&self, built: &BTreeSet<&str>) -> bool {
        self.needs.iter().all(|n| built.contains(n.item))
    }
}

fn csv(field: &str) -> String {
    if field.contains([',', '"', '\n']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn csv_line(out: &mut String, fields: &[String]) {
    out.push_str(&fields.iter().map(|f| csv(f)).collect::<Vec<_>>().join(","));
    out.push('\n');
}

pub fn milestone_label(at: Option<usize>) -> &'static str {
    at.map_or("never", |i| MILESTONES[i].id)
}

/// Replace each `<!-- census:NAME -->` block of `text` with its table.
fn fill(text: &str, tables: &BTreeMap<&'static str, String>) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("<!-- census:") {
        let after = &rest[at + "<!-- census:".len()..];
        let end = after.find(" -->").context("an unclosed census marker")?;
        let name = &after[..end];
        let close = format!("<!-- /census:{name} -->");
        let stop = after.find(&close).with_context(|| format!("no {close}"))?;
        let table = tables.get(name).with_context(|| format!("no table named {name:?}"))?;
        out.push_str(&rest[..at]);
        let _ = write!(out, "<!-- census:{name} -->\n{}\n{close}", table.trim_end());
        rest = &after[stop + close.len()..];
    }
    out.push_str(rest);
    Ok(out)
}

/// The repository's root.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A GameData holding ReStock Plus, where there is one: `$RESTOCK_GAMEDATA`.
fn restock_gamedata() -> Option<PathBuf> {
    std::env::var_os("RESTOCK_GAMEDATA").map(PathBuf::from)
}

/// Stock's parts, with ReStock Plus's where an install has them, and the
/// old design ported onto them. `gamedata` may itself be the modded
/// install; `restock` is another GameData of which only `ReStockPlus/` is
/// read.
fn ported(gamedata: &Path, restock: Option<&Path>, overrides: &Path) -> Result<(port::Overrides, port::Port)> {
    let mut files = ksp_cfg::read_gamedata(gamedata).with_context(|| format!("reading {}", gamedata.display()))?;
    if let Some(restock) = restock.filter(|r| !files.iter().any(|f| f.path.starts_with("ReStockPlus/")) && r.join("ReStockPlus").is_dir()) {
        let more = ksp_cfg::read_gamedata(restock).with_context(|| format!("reading {}", restock.display()))?;
        files.extend(more.into_iter().filter(|f| f.path.starts_with("ReStockPlus/")));
    }
    let census = model::census(&files, None);
    if !census.parts.iter().any(|p| p.expansion == "Squad") {
        bail!("no stock PART in {}", gamedata.display());
    }
    let o = port::read_overrides(overrides)?;
    let ported = port::port(&o, &census.parts)?;
    Ok((o, ported))
}

/// `stock-census port [--check]`: write the old design's parts as
/// definition files under `data/`, or check that they are as written.
fn port_command(mut rest: impl Iterator<Item = String>) -> Result<()> {
    let root = root();
    let mut gamedata = std::env::var_os("KSP_GAMEDATA").map(PathBuf::from).unwrap_or_else(|| root.join("game/GameData"));
    let mut overrides = root.join("legacy/configs/overrides");
    let mut data = root.join("data");
    let mut restock = restock_gamedata();
    let mut check = false;
    while let Some(flag) = rest.next() {
        let mut value = || rest.next().with_context(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--gamedata" => gamedata = value()?.into(),
            "--overrides" => overrides = value()?.into(),
            "--data" => data = value()?.into(),
            "--restock" => restock = Some(value()?.into()),
            "--check" => check = true,
            other => bail!("unknown argument {other:?} to `port`"),
        }
    }
    let (_, ported) = ported(&gamedata, restock.as_deref(), &overrides)?;
    for (name, files) in ported.orphans.iter().filter(|o| ported.restock || !o.0.starts_with("restock-")) {
        eprintln!("not ported: {name} ({files}) is not a part of the install");
    }
    if !ported.restock {
        eprintln!("no ReStock Plus install (--restock DIR or $RESTOCK_GAMEDATA): data/Parts/Restock is left as it is and not checked");
    }
    if check {
        let wrong = port::stale(&ported, &data)?;
        for w in &wrong {
            eprintln!("{w}");
        }
        if !wrong.is_empty() {
            bail!("{} definition file(s) under {} are not what `stock-census port` writes", wrong.len(), data.display());
        }
        println!("{} ported definitions are as the converter writes them", ported.parts.len());
        return Ok(());
    }
    let written = port::write(&ported, &data)?;
    let out = root.join("target/stock-census");
    std::fs::create_dir_all(&out)?;
    std::fs::write(out.join("port-report.md"), port::report(&ported))?;
    let stock = ported.parts.iter().filter(|p| !p.restock).count();
    println!("{} patch files: {} parts ported ({stock} stock, {} ReStock Plus), {written} files written under {}", ported.files, ported.parts.len(), ported.parts.len() - stock, data.display());
    println!("{} parts the old design removed; {} patched parts that do not exist; what was noticed: target/stock-census/port-report.md", ported.removed.len(), ported.orphans.len());
    Ok(())
}

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("port") => return port_command(std::env::args().skip(2)),
        _ => {}
    }
    let args = args()?;
    let files = ksp_cfg::read_gamedata(&args.gamedata).with_context(|| format!("reading {}", args.gamedata.display()))?;
    let cache = args.gamedata.parent().map(|p| p.join("PartDatabase.cfg")).and_then(|p| std::fs::read_to_string(p).ok());
    let cached = cache.as_deref().map(model::cached_drag_cubes);
    let census = model::census(&files, cached.as_deref());
    if census.parts.is_empty() {
        bail!("no PART in {}", args.gamedata.display());
    }

    let entries: Vec<Entry> = census
        .parts
        .iter()
        .map(|part| {
            let needs = matrix::needs(part);
            let draft = gen::draft(part);
            let level = gen::level(part, &draft, &needs);
            let functional_at = matrix::milestone_for(&needs, false);
            let complete_at = matrix::milestone_for(&needs, true);
            Entry { part, needs, draft, level, functional_at, complete_at }
        })
        .collect();

    if let Some(with) = &args.with {
        let mut built: BTreeSet<&str> = EXISTS.iter().copied().collect();
        for id in with {
            let item = ITEMS.iter().find(|i| i.id == id).with_context(|| format!("no work item {id:?}"))?;
            built.insert(item.id);
        }
        let player: Vec<&Entry> = entries.iter().filter(|e| !e.part.hidden).collect();
        let works = player.iter().filter(|e| e.works_with(&built)).count();
        println!("built: {}", built.iter().copied().collect::<Vec<_>>().join(", "));
        println!("{works} of {} player parts work; {} are complete", player.len(), player.iter().filter(|e| e.complete_with(&built)).count());
        let mut missing: BTreeMap<&str, usize> = BTreeMap::new();
        for e in player.iter().filter(|e| !e.works_with(&built)) {
            for n in e.needs.iter().filter(|n| n.blocking && !built.contains(n.item)) {
                *missing.entry(n.item).or_default() += 1;
            }
        }
        let mut missing: Vec<_> = missing.into_iter().collect();
        missing.sort_by_key(|x| std::cmp::Reverse(x.1));
        println!("still blocked on: {}", missing.iter().map(|(i, n)| format!("{i} {n}")).collect::<Vec<_>>().join(", "));
        return Ok(());
    }

    std::fs::create_dir_all(&args.out)?;

    let sources = nova_server::defs::read_dir(&args.definitions, "data").with_context(|| format!("reading {}", args.definitions.display()))?;
    let defs = nova_server::defs::read(&sources);
    for p in &defs.problems {
        eprintln!("problem in the definitions: {p}");
    }
    if !defs.problems.is_empty() {
        bail!("{} problem(s) in the definitions under {}", defs.problems.len(), args.definitions.display());
    }
    // The old design, ported: what the definitions were written from.
    let (_, port) = ported(&args.gamedata, restock_gamedata().as_deref(), &root().join("legacy/configs/overrides"))?;
    let stale = port::stale(&port, &args.definitions)?;
    for w in &stale {
        eprintln!("{w}");
    }
    let designed: BTreeSet<String> = defs.parts.iter().filter(|d| designed::is_stock(d)).map(|d| d.name.clone()).collect();
    let removed: BTreeSet<String> = port.removed.iter().map(|r| r.0.clone()).collect();
    let mut tables = tables::tables(&census, &entries, &designed, &removed);
    tables.extend(designed::tables(&entries, &defs, &port));
    tables.extend(dv::tables(&census, &defs));

    // ---- machine-readable -------------------------------------------------
    let parts_json: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            let mut v = e.part.json();
            v["needs"] = json!(e.needs.iter().map(|n| json!({"item": n.item, "blocking": n.blocking, "from": n.from})).collect::<Vec<_>>());
            v["works_at"] = json!(e.functional_at.map(|i| MILESTONES[i].id));
            v["complete_at"] = json!(e.complete_at.map(|i| MILESTONES[i].id));
            v["generated"] = json!(e.level.label());
            v["schema_gaps"] = json!(e.draft.gaps);
            v
        })
        .collect();
    std::fs::write(args.out.join("parts.json"), serde_json::to_string_pretty(&json!({ "parts": parts_json }))?)?;

    let mut s = String::from("name,title,expansion,category,hidden,mass_t,cost,entry_cost,tech,crew,physicsless,nodes_source,variants,modules,resources,needs_blocking,needs_other,works_at,complete_at,generated\n");
    for e in &entries {
        let p = e.part;
        csv_line(&mut s, &[
            p.name.clone(),
            p.title.clone(),
            p.expansion.clone(),
            p.category.clone(),
            p.hidden.to_string(),
            p.mass_t.map_or(String::new(), gen::num),
            gen::num(p.cost),
            gen::num(p.entry_cost),
            p.tech.clone(),
            p.crew.to_string(),
            p.physicsless.to_string(),
            p.nodes_source().to_string(),
            p.variants.as_ref().map_or(String::new(), |v| v.names.join(";")),
            p.modules.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(";"),
            p.resources.iter().map(|r| format!("{}={}/{}", r.name, gen::num(r.amount), gen::num(r.max_amount))).collect::<Vec<_>>().join(";"),
            e.needs.iter().filter(|n| n.blocking && !EXISTS.contains(&n.item)).map(|n| n.item).collect::<Vec<_>>().join(";"),
            e.needs.iter().filter(|n| !n.blocking).map(|n| n.item).collect::<Vec<_>>().join(";"),
            milestone_label(e.functional_at).to_string(),
            milestone_label(e.complete_at).to_string(),
            e.level.label().to_string(),
        ]);
    }
    std::fs::write(args.out.join("parts.csv"), s)?;

    let mut s = String::from("module,parts,uses,player_parts,class,work_item,size,note,part_names\n");
    let mut users: BTreeMap<&str, (BTreeSet<&str>, usize, usize)> = BTreeMap::new();
    for e in &entries {
        for m in &e.part.modules {
            let u = users.entry(m.name.as_str()).or_default();
            u.1 += 1;
            if u.0.insert(&e.part.name) && !e.part.hidden {
                u.2 += 1;
            }
        }
    }
    for (module, (parts, uses, player)) in &users {
        let row = matrix::row(module);
        csv_line(&mut s, &[
            module.to_string(),
            parts.len().to_string(),
            uses.to_string(),
            player.to_string(),
            row.map_or("UNCLASSIFIED".into(), |r| r.class.label().to_string()),
            row.map_or(String::new(), |r| r.item.to_string()),
            row.map_or(String::new(), |r| matrix::item(r.item).size.to_string()),
            row.map_or(String::new(), |r| r.note.to_string()),
            parts.iter().copied().collect::<Vec<_>>().join(";"),
        ]);
    }
    std::fs::write(args.out.join("modules.csv"), s)?;

    let mut s = String::from("name,title,t_per_unit,stock_volume_l_per_unit,flow_mode,transfer,unit_cost,hsp,parts\n");
    for r in &census.resources {
        let holders = entries.iter().filter(|e| e.part.resources.iter().any(|x| x.name == r.name)).count();
        csv_line(&mut s, &[r.name.clone(), r.title.clone(), gen::num(r.density), r.volume.map_or(String::new(), gen::num), r.flow_mode.clone(), r.transfer.clone(), gen::num(r.unit_cost), gen::num(r.hsp), holders.to_string()]);
    }
    std::fs::write(args.out.join("resources.csv"), s)?;

    let mut s = String::from("part,module,engine_id,max_thrust_kn,min_thrust_kn,isp_vac_s,isp_1atm_s,propellants,throttle_locked,thrust_transform,vel_curve,atm_curve,gimbal_range_deg,alternator_ec_per_s\n");
    for e in &entries {
        let gimbal = e.part.modules_named("ModuleGimbal").next().and_then(|m| m.get("gimbalRange")).unwrap_or("");
        let alternator: f64 = e
            .part
            .modules_named("ModuleAlternator")
            .flat_map(|m| m.node.nodes_named("RESOURCE").chain(m.node.nodes_named("OUTPUT_RESOURCE")))
            .filter_map(|r| r.number("rate"))
            .sum();
        for m in e.part.modules.iter().filter(|m| gen::is_engine(m)) {
            csv_line(&mut s, &[
                e.part.name.clone(),
                m.name.clone(),
                m.get("engineID").unwrap_or("").to_string(),
                m.get("maxThrust").unwrap_or("").to_string(),
                m.get("minThrust").unwrap_or("").to_string(),
                e.draft.engine.as_ref().map_or(String::new(), |x| gen::num(x.isp_s)),
                gen::sea_level_isp(m).map_or(String::new(), gen::num),
                m.node.nodes_named("PROPELLANT").map(|p| format!("{}:{}", p.get("name").unwrap_or(""), p.get("ratio").unwrap_or(""))).collect::<Vec<_>>().join(";"),
                m.flag("throttleLocked").to_string(),
                m.get("thrustVectorTransformName").unwrap_or("").to_string(),
                m.node.node("velCurve").is_some().to_string(),
                m.node.node("atmCurve").is_some().to_string(),
                gimbal.to_string(),
                if alternator > 0.0 { gen::num(alternator) } else { String::new() },
            ]);
        }
    }
    std::fs::write(args.out.join("engines.csv"), s)?;

    let mut md = String::new();
    for (name, table) in &tables {
        let _ = writeln!(md, "## {name}\n\n{table}\n");
    }
    std::fs::write(args.out.join("tables.md"), md)?;

    // ---- generated definitions ------------------------------------------------
    let generated = args.out.join("generated");
    if generated.exists() {
        std::fs::remove_dir_all(&generated)?;
    }
    let already: BTreeSet<String> = defs.resources.iter().map(|r| r.name.clone()).collect();
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    let mut written: Vec<nova_server::defs::SourceFile> = Vec::new();
    let mut counts = [0usize; 2];
    for e in entries.iter().filter(|e| e.level != Level::None) {
        let dir = generated.join(e.level.label()).join("Parts/Stock");
        std::fs::create_dir_all(&dir)?;
        let text = gen::toml(e.part, &e.draft, &e.needs, e.level);
        let path = dir.join(format!("{}.toml", e.part.name));
        std::fs::write(&path, &text)?;
        wanted.extend(gen::resources_of(&e.draft));
        written.push(nova_server::defs::SourceFile { path: path.display().to_string(), text });
        counts[e.level as usize] += 1;
    }
    let resources = gen::resources_toml(&wanted, &census.resources, &already);
    std::fs::create_dir_all(generated.join("Resources"))?;
    let resources_path = generated.join("Resources/StockGenerated.toml");
    std::fs::write(&resources_path, &resources)?;

    // What was written must read back, strictly, through the server's own
    // reader, beside the resource definitions already in `data/`.
    let mut all: Vec<nova_server::defs::SourceFile> = sources.iter().filter(|f| f.text.contains("[[resource]]")).cloned().collect();
    all.push(nova_server::defs::SourceFile { path: resources_path.display().to_string(), text: resources });
    let expected = written.len();
    all.extend(written);
    let read = nova_server::defs::read(&all);
    for p in &read.problems {
        eprintln!("generated definition does not read: {p}");
    }
    if !read.problems.is_empty() || read.parts.len() != expected {
        bail!("{} of {} generated definitions read back, with {} problem(s)", read.parts.len(), expected, read.problems.len());
    }

    if let Some(doc) = &args.doc {
        let text = std::fs::read_to_string(doc).with_context(|| format!("reading {}", doc.display()))?;
        std::fs::write(doc, fill(&text, &tables)?)?;
        println!("tables written into {}", doc.display());
    }

    let player = entries.iter().filter(|e| !e.part.hidden).count();
    println!("{} files, {} parts ({} offered to the player), {} modules classified", census.files, entries.len(), player, ROWS.len());
    println!("generated: {} complete, {} functional definitions; all {} read back through nova_server::defs", counts[0], counts[1], expected);
    println!("designed definitions: {} parts ({} stock); {} not as `stock-census port` writes them", defs.parts.len(), designed.len(), stale.len());
    println!("output in {}", args.out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A KSP install's GameData, where there is one.
    fn gamedata() -> Option<PathBuf> {
        let dir = std::env::var_os("KSP_GAMEDATA").map(PathBuf::from).unwrap_or_else(|| root().join("game/GameData"));
        dir.join("Squad").is_dir().then_some(dir)
    }

    #[test]
    fn the_checked_in_definitions_are_what_the_converter_writes_and_it_writes_the_same_twice() {
        let Some(gamedata) = gamedata() else {
            eprintln!("no KSP install: skipped");
            return;
        };
        // ReStock Plus's half is ported and checked where an install has
        // it ($RESTOCK_GAMEDATA, or the install itself); elsewhere its
        // definitions are left alone.
        let restock = restock_gamedata();
        let overrides = root().join("legacy/configs/overrides");
        let (_, first) = ported(&gamedata, restock.as_deref(), &overrides).unwrap();
        let (_, second) = ported(&gamedata, restock.as_deref(), &overrides).unwrap();
        if first.restock {
            assert_eq!(first.parts.len(), 223);
            assert!(first.orphans.is_empty(), "{:?}", first.orphans);
        } else {
            eprintln!("no ReStock Plus install: its 77 definitions are not checked");
            assert_eq!(first.parts.len(), 146);
            assert!(first.orphans.len() == 77 && first.orphans.iter().all(|o| o.0.starts_with("restock-")), "{:?}", first.orphans);
        }
        // The densities the notes on tanks are worked out with are the install's.
        let census = model::census(&ksp_cfg::read_gamedata(&gamedata).unwrap(), None);
        for name in ["LiquidFuel", "Oxidizer", "MonoPropellant", "XenonGas", "SolidFuel"] {
            assert_eq!(census.resources.iter().find(|r| r.name == name).map(|r| r.density), Some(port::stock_density(name)), "{name}");
        }
        for (a, b) in first.parts.iter().zip(&second.parts) {
            assert_eq!((&a.path, &a.text), (&b.path, &b.text));
        }
        assert_eq!(port::stale(&first, &root().join("data")).unwrap(), Vec::<String>::new(), "run `just port-parts`, or mark a file `# Hand-ported`");
        // Every part the old design removed is a part stock has.
        assert_eq!(first.removed.len(), 16);
        assert!(first.removed.iter().all(|r| r.2), "{:?}", first.removed);
        // The old design's batteries, carried over as they were (part-data.md
        // §7): each is a whole number of kilograms of battery at
        // 50 Wh/kg, and charges or discharges in an hour. There is no one
        // rate per stock unit: only the battery parts are 9 kJ a unit.
        let value = |text: &str, key: &str| {
            text.lines().find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=')?.split('#').next()?.trim().parse::<f64>().ok())
        };
        let mut batteries = 0;
        for p in &first.parts {
            let Some(capacity) = value(&p.text, "capacity_j") else { continue };
            batteries += 1;
            let kg = capacity / 180_000.0;
            assert!(kg >= 1.0 && kg.fract() == 0.0, "{}: {capacity} J is not a whole number of kg at 180 kJ/kg", p.part);
            assert_eq!(value(&p.text, "max_rate_w"), Some(capacity / 3600.0), "{}: not an hour", p.part);
            assert!(p.kj_per_ec.is_some(), "{}", p.part);
        }
        assert_eq!(batteries, if first.restock { 33 } else { 26 });
    }

    #[test]
    fn what_the_port_changes_is_in_its_two_tables_and_said_in_the_file() {
        // On the server's stock-shaped fixture (seven parts) in place of an
        // install: parts it lacks are simply not ported.
        let fixture = root().join("server/nova-server/fixtures/stock-shaped/GameData");
        let (_, port) = ported(&fixture, None, &root().join("legacy/configs/overrides")).unwrap();
        assert!(!port.restock && port.parts.len() == 7);
        // The old nuclear engines are not carried over, and nothing of
        // them is in any definition.
        assert_eq!(port.dropped.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), vec!["nuclearEngine", "restock-engine-cherenkov"]);
        assert!(port.parts.iter().all(|p| !p.text.contains("nuclear") && !p.text.contains("ntr")));
        // A core's battery is the old patch's, not rescaled to stock's
        // units (part-data.md §7): 360 kJ for the OKTO's 10 units.
        let core = port.parts.iter().find(|p| p.part == "probeCoreOcto.v2").unwrap();
        assert!(core.text.contains("capacity_j = 360000 ") && core.text.contains("max_rate_w = 100 "), "{}", core.text);
        assert!(core.corrections.is_empty() && !core.text.contains("CORRECTED"), "{}", core.text);
        // A part with no entry in the table is the old patch, untouched.
        let tank = port.parts.iter().find(|p| p.part == "fuelTank").unwrap();
        assert!(tank.corrections.is_empty() && !tank.text.contains("CORRECTED") && tank.text.contains("volume_l = 2000"));
    }

    #[test]
    fn every_ported_definition_reads_strictly_beside_the_shipped_resources() {
        let sources = nova_server::defs::read_dir(&root().join("data"), "data").unwrap();
        let defs = nova_server::defs::read(&sources);
        assert_eq!(defs.problems, Vec::<String>::new());
        assert_eq!(defs.parts.len(), 223);
        assert!(defs.parts.iter().all(|p| !p.inert.contains_key("nuclear_engine")));
        // One file per part, named for it, and every one of them ported or
        // marked as ported by hand.
        for file in sources.iter().filter(|f| f.path.contains("/Parts/")) {
            let header = file.text.lines().take(8).map(|l| l.trim_start_matches('#').trim()).collect::<Vec<_>>().join(" ");
            assert!(header.contains("by `stock-census port`") || file.text.starts_with(port::HAND_PORTED), "{}", file.path);
        }
    }

    #[test]
    fn a_document_is_refilled_between_its_markers_and_nowhere_else() {
        let mut tables = BTreeMap::new();
        tables.insert("a", "| new |\n".to_string());
        let doc = "before\n<!-- census:a -->\nold\n<!-- /census:a -->\nafter\n";
        let filled = fill(doc, &tables).unwrap();
        assert_eq!(filled, "before\n<!-- census:a -->\n| new |\n<!-- /census:a -->\nafter\n");
        assert_eq!(fill(&filled, &tables).unwrap(), filled, "filling twice changes nothing");
        assert!(fill("<!-- census:b -->\n<!-- /census:b -->", &tables).is_err());
        assert!(fill("<!-- census:a -->", &tables).is_err());
    }
}
