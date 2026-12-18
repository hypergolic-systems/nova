//! `stock-census`: what stock KSP's parts are made of, against what Nova
//! simulates. Its tables are written into `tools/stock-census/README.md`; the
//! rules it measures against are `specs/part-data.md`.
//!
//! ```text
//! stock-census [--gamedata DIR] [--definitions DIR] [--out DIR] [--doc FILE] [--with item,item,...]
//! ```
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
mod structure;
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
    let root = root();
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

fn main() -> Result<()> {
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
    let designed: BTreeSet<String> = defs.parts.iter().filter(|d| designed::is_stock(d)).map(|d| d.name.clone()).collect();
    let mut tables = tables::tables(&census, &entries, &designed, &designed::removed());
    tables.extend(designed::tables(&entries, &defs, &census.resources));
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
    all.push(nova_server::defs::SourceFile { path: "(the drafts' place in the tree)".into(), text: gen::DRAFT_GROUPS.into() });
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
    println!("designed definitions: {} parts ({} stock)", defs.parts.len(), designed.len());
    println!("output in {}", args.out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_definition_reads_strictly_beside_the_shipped_resources() {
        let sources = nova_server::defs::read_dir(&root().join("data"), "data").unwrap();
        let defs = nova_server::defs::read(&sources);
        assert_eq!(defs.problems, Vec::<String>::new());
        // One part for every definition file under data/Parts' origins.
        let files: Vec<String> = ["Stock", "Restock", "Nova"]
            .iter()
            .flat_map(|o| std::fs::read_dir(root().join("data/Parts").join(o)).unwrap())
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect();
        assert_eq!(defs.parts.len(), files.len());
        assert!(defs.parts.iter().all(|p| !p.inert.contains_key("nuclear_engine")));
        // The old design's batteries, carried over as they were (part-data.md
        // §7): each is a whole number of kilograms of battery at 50 Wh/kg
        // (180 kJ/kg), and charges or discharges in an hour.
        let mut batteries = 0;
        for p in &defs.parts {
            let Some(capacity) = p.battery else { continue };
            batteries += 1;
            let kg = capacity / 180_000.0;
            assert!(kg >= 1.0 && kg.fract() == 0.0, "{}: {capacity} J is not a whole number of kg at 180 kJ/kg", p.name);
            assert_eq!(p.battery_max_rate, Some(capacity / 3600.0), "{}: not an hour", p.name);
        }
        assert_eq!(batteries, files.iter().filter(|t| t.lines().any(|l| l.trim() == "[battery]")).count());
        // A part the old design removed has no definition.
        let removed = designed::removed();
        assert_eq!(removed.len(), 16);
        assert!(defs.parts.iter().all(|p| !removed.contains(&p.name)));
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
