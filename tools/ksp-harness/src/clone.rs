//! Derived KSP installs: a directory that KSP treats as a complete install
//! but whose bulk is symlinks into a base install.
//!
//! Two uses:
//! - Parallel instances. KSP writes KSP.log, settings.cfg, PartDatabase.cfg
//!   and saves/ into its root, so one install runs one KSP. A clone costs a
//!   few hundred symlinks and ~40 MB, and runs beside the base.
//! - Test profiles. A clone can leave out the expansions and all parts a
//!   test does not need, which is most of what KSP spends its boot on.
//!
//! Layout rules that are not obvious:
//! - `KSP.x86_64` and `UnityPlayer.so` are real files (hard links when the
//!   filesystem allows, else copies). Unity finds its data next to the
//!   executable it was started as.
//! - `KSP_Data` is a real directory of symlinks, never a symlink itself:
//!   KSP computes its root as `KSP_Data/..`, which the kernel resolves
//!   through a symlinked KSP_Data into the *base* install.
//! - Everything KSP writes is a real file or directory in the clone.

use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct CloneOptions {
    pub from: PathBuf,
    pub to: PathBuf,
    /// Leave out GameData/SquadExpansion (Making History, Breaking Ground).
    pub no_expansions: bool,
    /// Leave out the in-game manual (GameData/Squad/KSPedia, ~190 asset
    /// bundles that are opened one by one at boot).
    pub no_kspedia: bool,
    /// If set, keep only these parts from GameData/Squad/Parts (plus the
    /// ones KSP itself needs; see [`ESSENTIAL_PARTS`]). Names as in craft
    /// files or part configs; `.` and `_` are interchangeable.
    pub keep_parts: Option<BTreeSet<String>>,
    /// Replace an existing clone at `to`.
    pub force: bool,
}

#[derive(Debug, Default)]
pub struct CloneReport {
    pub symlinks: usize,
    pub copied_bytes: u64,
    pub parts_kept: usize,
    pub parts_dropped: usize,
    pub part_dirs_dropped: usize,
}

/// Marker file identifying a directory as a clone made by this module (the
/// only kind of directory `force` will delete).
pub const MARKER: &str = ".ksp-harness-clone";

/// Real files: the player binaries. Hard-linked or copied.
const BINARIES: &[&str] = &["KSP.x86_64", "UnityPlayer.so"];
/// Small files KSP rewrites; copied so the base stays untouched.
const COPIED: &[&str] = &["settings.cfg", "Physics.cfg", "PartDatabase.cfg", "buildID.txt", "buildID64.txt"];
/// Never carried over: per-run output.
const SKIPPED: &[&str] = &["KSP.log", "KSP.log.old", "Logs", "Screenshots", "saves", "thumbs", "Player.log", MARKER];

/// Parts stock KSP instantiates by itself, whatever the craft: kerbals on
/// EVA and their default inventory, flags, asteroids and comets.
pub const ESSENTIAL_PARTS: &[&str] = &[
    "kerbalEVA", "kerbalEVAfemale", "kerbalEVAVintage", "kerbalEVAfemaleVintage", "kerbalEVAFuture", "kerbalEVAfemaleFuture",
    "kerbalEVASlimSuit", "kerbalEVASlimSuitFemale", "flag", "evaChute", "evaJetpack", "evaCylinder", "evaRepairKit",
    "evaScienceKit", "PotatoRoid", "PotatoComet",
];

pub fn normalize_part_name(name: &str) -> String {
    name.trim().replace('_', ".")
}

/// Part names used by a .craft file (`part = mk1pod.v2_4294576582`).
pub fn parts_in_craft(path: &Path) -> Result<BTreeSet<String>> {
    let text = fs::read_to_string(path).with_context(|| format!("reading craft {}", path.display()))?;
    let mut parts = BTreeSet::new();
    for line in text.lines() {
        if let Some(value) = line.trim().strip_prefix("part = ") {
            let name = value.rsplit_once('_').map(|(name, _id)| name).unwrap_or(value);
            parts.insert(normalize_part_name(name));
        }
    }
    if parts.is_empty() {
        bail!("no parts found in craft {}", path.display());
    }
    Ok(parts)
}

pub fn clone_install(opts: &CloneOptions) -> Result<CloneReport> {
    let from = opts.from.canonicalize().with_context(|| format!("base install {} not found", opts.from.display()))?;
    if !from.join("KSP.x86_64").is_file() || !from.join("KSP_Data").is_dir() {
        bail!("{} is not a KSP install", from.display());
    }
    if from.join(MARKER).exists() {
        bail!("{} is itself a clone; clone from its base install instead", from.display());
    }
    let to = &opts.to;
    if to.exists() {
        if !opts.force {
            bail!("{} already exists (use --force to replace a previous clone)", to.display());
        }
        if !to.join(MARKER).is_file() {
            bail!("{} exists and is not a ksp-harness clone; refusing to delete it", to.display());
        }
        let running = crate::process::running_ksp_pids(&to.canonicalize()?);
        if !running.is_empty() {
            bail!("KSP is running from {} (pid {running:?}); stop it before replacing the clone", to.display());
        }
        fs::remove_dir_all(to)?;
    }
    fs::create_dir_all(to)?;
    let to = to.canonicalize()?;
    if to.starts_with(&from) || from.starts_with(&to) {
        bail!("clone and base must not contain each other");
    }
    let mut report = CloneReport::default();
    fs::write(to.join(MARKER), format!("base = {}\n", from.display()))?;

    for entry in fs::read_dir(&from)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let src = entry.path();
        let dst = to.join(&name);
        if SKIPPED.contains(&name_str.as_ref()) {
            continue;
        } else if BINARIES.contains(&name_str.as_ref()) {
            if fs::hard_link(&src, &dst).is_err() {
                report.copied_bytes += fs::copy(&src, &dst)?;
            }
        } else if COPIED.contains(&name_str.as_ref()) {
            report.copied_bytes += fs::copy(&src, &dst)?;
        } else if name_str == "KSP_Data" {
            link_children(&src, &dst, &mut report)?;
        } else if name_str == "GameData" {
            clone_gamedata(&src, &dst, opts, &mut report)?;
        } else {
            link(&src, &dst, &mut report)?;
        }
    }
    // KSP's own stock scenarios and tutorials stay reachable; harness saves
    // are created here as real directories.
    let saves = to.join("saves");
    fs::create_dir_all(&saves)?;
    if from.join("saves").is_dir() {
        for name in ["scenarios", "training"] {
            let src = from.join("saves").join(name);
            if src.exists() {
                link(&src, &saves.join(name), &mut report)?;
            }
        }
    }
    Ok(report)
}

fn link(src: &Path, dst: &Path, report: &mut CloneReport) -> Result<()> {
    symlink(src, dst).with_context(|| format!("linking {} -> {}", dst.display(), src.display()))?;
    report.symlinks += 1;
    Ok(())
}

/// `dst` becomes a real directory whose entries are symlinks to `src`'s.
fn link_children(src: &Path, dst: &Path, report: &mut CloneReport) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        link(&entry.path(), &dst.join(entry.file_name()), report)?;
    }
    Ok(())
}

fn clone_gamedata(src: &Path, dst: &Path, opts: &CloneOptions, report: &mut CloneReport) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy().to_string();
        let (s, d) = (entry.path(), dst.join(&name));
        match name_str.as_str() {
            "SquadExpansion" if opts.no_expansions => {}
            // The driver is copied, so installing a new build into the
            // clone never writes through to the base.
            "NovaTestDriver" => {
                fs::create_dir_all(&d)?;
                for file in fs::read_dir(&s)? {
                    let file = file?;
                    if file.file_type()?.is_file() {
                        report.copied_bytes += fs::copy(file.path(), d.join(file.file_name()))?;
                    }
                }
            }
            "Squad" if opts.keep_parts.is_some() || opts.no_kspedia => {
                fs::create_dir_all(&d)?;
                for child in fs::read_dir(&s)? {
                    let child = child?;
                    if child.file_name() == "KSPedia" && opts.no_kspedia {
                        continue;
                    } else if child.file_name() == "Parts" && opts.keep_parts.is_some() {
                        prune_parts(&s, &child.path(), &d.join("Parts"), opts.keep_parts.as_ref().unwrap(), report)?;
                    } else {
                        link(&child.path(), &d.join(child.file_name()), report)?;
                    }
                }
            }
            _ => link(&s, &d, report)?,
        }
    }
    Ok(())
}

/// Top-level `PART { name = X }` names defined by a config file. Empty for
/// configs that define something else (those are always kept).
fn part_names(cfg_text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0usize;
    let mut in_part = false;
    let mut pending_part = false;
    for raw in cfg_text.lines() {
        let line = raw.trim_start_matches('\u{feff}').split("//").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if depth == 0 && (line == "PART" || line.starts_with("PART{") || line.starts_with("PART {")) {
            pending_part = true;
        }
        if depth == 1 && in_part {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "name" {
                    names.push(normalize_part_name(value));
                }
            }
        }
        for c in line.chars() {
            match c {
                '{' => {
                    if depth == 0 {
                        in_part = pending_part;
                        pending_part = false;
                    }
                    depth += 1;
                }
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        in_part = false;
                    }
                }
                _ => {}
            }
        }
    }
    names
}

struct PartsTree {
    /// Directories (relative to GameData) that hold files.
    dirs: Vec<PathBuf>,
    /// (config path, the parts it defines).
    cfgs: Vec<(PathBuf, Vec<String>)>,
}

fn scan(dir: &Path, tree: &mut PartsTree) -> Result<()> {
    tree.dirs.push(dir.to_path_buf());
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            scan(&path, tree)?;
        } else if path.extension().is_some_and(|e| e == "cfg") {
            let text = String::from_utf8_lossy(&fs::read(&path)?).to_string();
            tree.cfgs.push((path, part_names(&text)));
        }
    }
    Ok(())
}

/// Mirror `parts_src` (GameData/Squad/Parts) into `parts_dst`, keeping only
/// the configs of wanted parts and the directories those configs live in or
/// refer to (models and textures are addressed by GameData-relative URL and
/// are often shared between parts in sibling directories).
fn prune_parts(squad_src: &Path, parts_src: &Path, parts_dst: &Path, keep: &BTreeSet<String>, report: &mut CloneReport) -> Result<()> {
    let gamedata = squad_src.parent().context("Squad has no parent")?;
    let mut wanted: BTreeSet<String> = keep.iter().map(|n| normalize_part_name(n)).collect();
    wanted.extend(ESSENTIAL_PARTS.iter().map(|n| normalize_part_name(n)));

    let mut tree = PartsTree { dirs: Vec::new(), cfgs: Vec::new() };
    scan(parts_src, &mut tree)?;

    let mut kept_cfgs: BTreeSet<PathBuf> = BTreeSet::new();
    let mut referenced_text = String::new();
    let mut found: BTreeSet<String> = BTreeSet::new();
    for (path, names) in &tree.cfgs {
        let keep_cfg = names.is_empty() || names.iter().any(|n| wanted.contains(n));
        if keep_cfg {
            kept_cfgs.insert(path.clone());
            referenced_text.push_str(&String::from_utf8_lossy(&fs::read(path)?));
            referenced_text.push('\n');
            found.extend(names.iter().filter(|n| wanted.contains(*n)).cloned());
            report.parts_kept += names.len();
        } else {
            report.parts_dropped += names.len();
        }
    }
    let missing: Vec<&String> = keep.iter().filter(|n| !found.contains(&normalize_part_name(n))).collect();
    if !missing.is_empty() {
        bail!("parts not found under {}: {missing:?}", parts_src.display());
    }

    for dir in &tree.dirs {
        let url = dir.strip_prefix(gamedata)?.to_string_lossy().to_string();
        let has_kept_cfg = kept_cfgs.iter().any(|c| c.parent() == Some(dir.as_path()));
        // A kept config that mentions "<this dir's URL>/" needs its assets.
        let referenced = referenced_text.contains(&format!("{url}/"));
        let is_root = dir == parts_src;
        if !(has_kept_cfg || referenced || is_root) {
            report.part_dirs_dropped += 1;
            continue;
        }
        let out = parts_dst.join(dir.strip_prefix(parts_src)?);
        fs::create_dir_all(&out)?;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                continue;
            }
            if path.extension().is_some_and(|e| e == "cfg") && !kept_cfgs.contains(&path) {
                continue;
            }
            link(&path, &out.join(entry.file_name()), report)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_names_reads_only_top_level_part_nodes() {
        let cfg = "\u{feff}PART\n{\n\tname = mk1pod_v2\n\tMODULE\n\t{\n\t\tname = ModuleCommand\n\t}\n}\nPART {\n name = other // c\n}\nRESOURCE_DEFINITION\n{\n name = Ore\n}\n";
        assert_eq!(part_names(cfg), vec!["mk1pod.v2", "other"]);
        assert!(part_names("VARIANTTHEME\n{\n name = Dark\n}\n").is_empty());
    }

    #[test]
    fn craft_part_names_drop_the_instance_id() {
        let dir = std::env::temp_dir().join(format!("ksp-harness-craft-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let craft = dir.join("a.craft");
        fs::write(&craft, "ship = x\nPART\n{\n\tpart = mk1pod.v2_4294576582\n}\nPART\n{\n\tpart = solidBooster.sm.v2_4294430078\n}\n").unwrap();
        let parts = parts_in_craft(&craft).unwrap();
        assert_eq!(parts.into_iter().collect::<Vec<_>>(), vec!["mk1pod.v2", "solidBooster.sm.v2"]);
        fs::remove_dir_all(dir).unwrap();
    }
}
