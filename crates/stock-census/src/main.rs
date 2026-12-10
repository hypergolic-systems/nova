//! `stock-census`: what stock KSP's parts are made of, against what Nova
//! simulates. See `docs/stock-parts.md`, whose tables this prints.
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
//!   `engines.csv`, `tables.md`, and `generated/` (draft definitions).
//! - `--doc`: a Markdown file whose `<!-- census:NAME -->` ...
//!   `<!-- /census:NAME -->` blocks are replaced by the tables of that name.
//! - `--with`: print how many parts work with these work items built on top
//!   of what exists (ids as in the work-item table), and stop.

mod gen;
mod matrix;
mod model;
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
            other => bail!("unknown argument {other:?}; see the top of crates/stock-census/src/main.rs"),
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

/// The hand-written definitions against the conversion of their configs:
/// the text of the document's section, and how many values differ.
fn check_existing(defs: &nova_server::defs::Definitions, census: &model::Census, entries: &[Entry]) -> (String, usize) {
    let mut out = String::new();
    for p in &defs.problems {
        let _ = writeln!(out, "Problem reading the definitions: {p}\n");
    }
    let mut discrepancies = 0;
    for def in &defs.parts {
        let _ = writeln!(out, "**`{}`**", def.name);
        let Some(e) = entries.iter().find(|e| e.part.name == def.name) else {
            let _ = writeln!(out, "\n- **No stock config defines this part.**\n");
            discrepancies += 1;
            continue;
        };
        let _ = writeln!(out, " — {} (`{}`)\n", e.part.title, e.part.path);
        let diffs = gen::compare(def, &e.draft);
        if diffs.is_empty() {
            let _ = writeln!(out, "- Every value in the file is the config's, converted.");
        }
        for d in &diffs {
            discrepancies += 1;
            let _ = writeln!(out, "- **Differs.** {d}");
        }
        for g in &e.draft.gaps {
            let _ = writeln!(out, "- Not expressible: {g}.");
        }
        let missing: Vec<String> = e
            .needs
            .iter()
            .filter(|n| !EXISTS.contains(&n.item) && n.item != "defs")
            .map(|n| format!("{} (`{}`{})", matrix::item(n.item).title, n.from, if n.blocking { ", blocking" } else { "" }))
            .collect();
        if !missing.is_empty() {
            let _ = writeln!(out, "- Stock behaviour the file does not cover: {}.", missing.join("; "));
        }
        for m in &e.part.modules {
            let rates = |names: &[&str]| -> f64 { names.iter().flat_map(|n| m.node.nodes_named(n)).filter_map(|r| r.number("rate")).sum() };
            match m.name.as_str() {
                "ModuleEngines" | "ModuleEnginesFX" => {
                    let _ = writeln!(
                        out,
                        "- Config: Isp {} s at 1 atm against {} s in vacuum; `minThrust` {}; `EngineType` {}.",
                        gen::sea_level_isp(m).map_or("?".into(), gen::num),
                        e.draft.engine.as_ref().map_or("?".into(), |x| gen::num(x.isp_s)),
                        m.get("minThrust").unwrap_or("0"),
                        m.get("EngineType").unwrap_or("?")
                    );
                }
                "ModuleGimbal" => {
                    let _ = writeln!(out, "- Config: gimbal range {}° on `{}`.", m.get("gimbalRange").unwrap_or("?"), m.get("gimbalTransformName").unwrap_or("?"));
                }
                "ModuleAlternator" => {
                    let rate = rates(&["RESOURCE", "OUTPUT_RESOURCE"]);
                    let _ = writeln!(out, "- Config: alternator {} EC/s at full thrust ({} W).", gen::num(rate), gen::num(rate * gen::JOULES_PER_EC));
                }
                "ModuleReactionWheel" => {
                    let _ = writeln!(
                        out,
                        "- Config: reaction wheel {}/{}/{} kN·m for {} EC/s.",
                        m.get("PitchTorque").unwrap_or("?"),
                        m.get("YawTorque").unwrap_or("?"),
                        m.get("RollTorque").unwrap_or("?"),
                        gen::num(rates(&["RESOURCE"]))
                    );
                }
                "ModuleSAS" => {
                    let _ = writeln!(out, "- Config: SAS level {}.", m.get("SASServiceLevel").unwrap_or("0"));
                }
                "ModuleCommand" => {
                    let _ = writeln!(out, "- Config: hibernation {}; {} named control point(s).", m.get("hasHibernation").unwrap_or("False"), m.node.nodes_named("CONTROLPOINT").count());
                }
                "ModuleDecouple" => {
                    let _ = writeln!(out, "- Config: `ejectionForce` {} kN, `explosiveNodeID` {}.", m.get("ejectionForce").unwrap_or("10 (default)"), m.get("explosiveNodeID").unwrap_or("top (default)"));
                }
                _ => {}
            }
        }
        if let Some(v) = &e.part.variants {
            let _ = writeln!(out, "- Config: {} variants ({}); {} change mass, {} move nodes.", v.names.len(), v.names.join(", "), v.change_mass, v.move_nodes);
        }
        if !e.part.cross_feed {
            let _ = writeln!(out, "- Config: `fuelCrossFeed = False`.");
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "**Resources**\n");
    for r in &defs.resources {
        match census.resources.iter().find(|s| s.name == r.name) {
            Some(stock) => {
                let expect = stock.density * 1000.0 / gen::LITRES_PER_UNIT;
                let ok = (expect - r.density).abs() < 1e-9;
                if !ok {
                    discrepancies += 1;
                }
                let _ = writeln!(
                    out,
                    "- `{}`: {} kg/L in the file; stock's {} t per unit at a litre per unit is {} kg/L{}. Stock's own `volume` is {} L per unit, which makes it {} kg/L.",
                    r.name,
                    gen::num(r.density),
                    gen::num(stock.density),
                    gen::num(expect),
                    if ok { "" } else { " — **differs**" },
                    stock.volume.map_or("?".into(), gen::num),
                    stock.volume.map_or("?".into(), |v| gen::num(stock.density * 1000.0 / v))
                );
            }
            None => {
                let _ = writeln!(out, "- `{}`: not a stock resource.", r.name);
            }
        }
    }
    let _ = writeln!(out, "\n**{discrepancies} value(s) differ** between the {} hand-written part files, the resource definitions and the stock configs.", defs.parts.len());
    (out, discrepancies)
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
    let (existing, discrepancies) = check_existing(&defs, &census, &entries);
    let tables = tables::tables(&census, &entries, &existing, defs.parts.len());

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
    println!("existing definitions: {} part(s) checked, {discrepancies} discrepancy(ies)", defs.parts.len());
    println!("output in {}", args.out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
