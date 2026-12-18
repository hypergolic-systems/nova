//! `transcribe-structure`: writes each definition's `[structure]` table once,
//! from the `PART` config of the part it names. A one-off, run on
//! 2026-12-18 by the owner's decision: a part's strength is stock's
//! `breakingForce`, `breakingTorque` and `crashTolerance`, transcribed into
//! its definition as designed data (as dry masses were left as stock's;
//! specs/architecture.md D34, §5.6). From then on the tables are maintained
//! by hand like the rest of `data/`; this is kept to show where the numbers
//! came from, and is not meant to be run again.
//!
//! ```text
//! transcribe-structure [--write]
//! ```
//!
//! Without `--write` it prints what it would write. A file that already has
//! a `[structure]` table is left alone. The table is appended at the end of
//! the file, so nothing else in it moves.
//!
//! Where each set of definitions finds its configs (all read with
//! `ksp-cfg`, as stock parses them; the raw files, before any ModuleManager
//! patch):
//!
//! - `data/Parts/Stock`, and the harness's stand-in for stock's Mk16
//!   (`tools/ksp-harness/fixtures/aero`): `game/GameData` (`$KSP_GAMEDATA`).
//! - `data/Parts/Restock`: `~/games/KSP-restock/GameData` (`$RESTOCK_GAMEDATA`).
//! - the server's fixture parts (`server/nova-server/fixtures/GameData/Nova/Data/Parts`):
//!   their own configs, `fixtures/GameData/NovaFixture`.
//!
//! `data/Parts/Nova` is not transcribed: Nova's own parts state theirs by
//! hand.
//!
//! **The value KSP uses, not only the value the config writes**: the last
//! value of a key, else `Part`'s initial value, which the file marks as KSP's
//! default (the rule: `src/structure.rs`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

#[path = "../structure.rs"]
mod structure;

/// A `PART` config: where it is and the node.
#[derive(Clone)]
struct Config {
    path: String,
    node: ksp_cfg::Node,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every root `PART` node below a GameData directory, by KSP's name for the
/// part (the config's `name` with `_` as `.`). A name may have several
/// (stock's `kerbalEVA`); a definition naming one of those is refused, since
/// which one KSP keeps would be a guess.
fn configs(gamedata: &Path) -> Result<BTreeMap<String, Vec<Config>>> {
    let files = ksp_cfg::read_gamedata(gamedata).with_context(|| format!("reading {}", gamedata.display()))?;
    let mut parts: BTreeMap<String, Vec<Config>> = BTreeMap::new();
    for f in files {
        for node in f.parsed.root.nodes_named("PART") {
            let Some(name) = node.get("name") else { continue };
            parts.entry(name.trim().replace('_', ".")).or_default().push(Config { path: f.path.clone(), node: node.clone() });
        }
    }
    Ok(parts)
}

/// The definition's `part = "..."`.
fn part_name(text: &str, file: &Path) -> Result<String> {
    let table: toml::Table = text.parse().with_context(|| format!("{}", file.display()))?;
    match table.get("part") {
        Some(toml::Value::String(s)) => Ok(s.clone()),
        _ => bail!("{} has no `part = \"...\"`", file.display()),
    }
}

/// The table to append for this config, and whether any key took KSP's default.
fn table(config: &Config) -> Result<(String, bool)> {
    let values = structure::values(&config.node).map_err(|e| anyhow::anyhow!("{}: {e}", config.path))?;
    let mut s = String::new();
    let _ = writeln!(s, "\n# The strength KSP gives the part, transcribed once from its PART config,");
    let _ = writeln!(s, "# {} (specs/architecture.md D34).", config.path);
    s.push_str(&structure::table(&values));
    Ok((s, values.iter().any(|v| v.defaulted)))
}

fn main() -> Result<()> {
    let mut write = false;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--write" => write = true,
            other => bail!("unknown argument {other:?}; see the top of tools/stock-census/src/bin/transcribe_structure.rs"),
        }
    }
    let root = root();
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let stock = std::env::var_os("KSP_GAMEDATA").map(PathBuf::from).unwrap_or_else(|| root.join("game/GameData"));
    let restock = std::env::var_os("RESTOCK_GAMEDATA").map(PathBuf::from).unwrap_or_else(|| home.join("games/KSP-restock/GameData"));
    // The whole fixture GameData, so the paths written start at it.
    let fixture = root.join("server/nova-server/fixtures/GameData");

    let stock_configs = configs(&stock)?;
    let sets: [(PathBuf, BTreeMap<String, Vec<Config>>); 4] = [
        (root.join("data/Parts/Stock"), stock_configs.clone()),
        (root.join("data/Parts/Restock"), configs(&restock)?),
        (root.join("server/nova-server/fixtures/GameData/Nova/Data/Parts"), configs(&fixture)?),
        (root.join("tools/ksp-harness/fixtures/aero"), stock_configs),
    ];

    let (mut from_config, mut with_default, mut skipped) = (0, 0, 0);
    let mut unmatched = Vec::new();
    for (dir, configs) in &sets {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .with_context(|| format!("reading {}", dir.display()))?
            .map(|e| e.map(|e| e.path()))
            .collect::<Result<_, _>>()?;
        files.retain(|p| p.extension().is_some_and(|x| x == "toml") && p.file_name().is_some_and(|n| n != "groups.toml"));
        files.sort();
        for file in files {
            let text = std::fs::read_to_string(&file)?;
            let table_header = text.lines().any(|l| l.trim_start().starts_with("[structure]"));
            if table_header {
                skipped += 1;
                continue;
            }
            let name = part_name(&text, &file)?;
            let config = match configs.get(&name).map(Vec::as_slice) {
                Some([config]) => config,
                Some(several) => {
                    let paths: Vec<&str> = several.iter().map(|c| c.path.as_str()).collect();
                    unmatched.push(format!("{}: {name:?} has several PART configs: {}", file.display(), paths.join(", ")));
                    continue;
                }
                None => {
                    unmatched.push(format!("{}: no PART config for {name:?}", file.display()));
                    continue;
                }
            };
            let (table, defaulted) = table(config)?;
            if defaulted {
                with_default += 1;
            } else {
                from_config += 1;
            }
            let mut out = text.clone();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&table);
            if write {
                std::fs::write(&file, out)?;
            } else {
                println!("== {}{table}", file.display());
            }
        }
    }
    eprintln!(
        "{} definitions: {from_config} with all three values from their configs, {with_default} with at least one KSP default, {skipped} already done, {} unmatched",
        from_config + with_default,
        unmatched.len()
    );
    for u in &unmatched {
        eprintln!("  {u}");
    }
    if !unmatched.is_empty() {
        bail!("some definitions name a part with no config");
    }
    Ok(())
}
