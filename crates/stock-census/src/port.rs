//! `stock-census port`: the old design's part data, as Nova definition files.
//!
//! The old design stated what each stock (and ReStock Plus) part is to
//! Nova as ModuleManager patches (`configs/overrides/**`): strip stock's
//! modules and resources, add `Nova*Module`s. This reads those patches and
//! writes one definition file per part (`data/Parts/Stock`,
//! `data/Parts/Restock`), in the format of `nova_server::defs`.
//!
//! What a patch does not say comes from the part it patches: its dry mass
//! and title, and (as `_finalize/gimbal-inherit.cfg` did at load) the name
//! of its gimbal transform. Stock's parts are read from a KSP install, and
//! ReStock Plus's from an install that has it (`--restock`, or
//! `$RESTOCK_GAMEDATA`: a GameData directory holding `ReStockPlus`).
//! Without one the ReStock Plus definitions are left as they are, neither
//! rewritten nor checked.
//!
//! Two tables below are where the port departs from the old patches, each
//! entry with its reason: [`DROPPED`] (parts whose old design is not
//! carried over) and [`CORRECTIONS`] (values that broke a conversion rule
//! the rest of the old data follows).
//!
//! The three `_finalize` patches ran after everything else; here:
//!
//! - `chemistry.cfg` (a `novaChemistry` tag becomes `PROPELLANT` blocks):
//!   the catalogue is read from that file and each tagged engine gets the
//!   propellants written out, with the tag kept as `chemistry`.
//! - `gimbal-inherit.cfg` (an engine with a surviving stock `ModuleGimbal`
//!   takes its transform name; the stock module is then removed): the
//!   transform is written as `engine.gimbal.transform`.
//! - `internal-antennas.cfg` (every part with a `NovaCommandModule` and no
//!   antenna gets a small one): that `[antenna]` is written into each.
//!
//! The output is deterministic, and a test holds the checked-in files to
//! it. A file whose first line starts `# Hand-ported` is left alone.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::gen::num;
use crate::model::Part;

// ---- ModuleManager patch files, with their comments --------------------------

/// A node of a patch file. `before` are the comment lines above it; an
/// empty string is a blank line between them.
#[derive(Clone, Debug, Default)]
pub struct PNode {
    pub head: String,
    pub before: Vec<String>,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub enum Item {
    Value { key: String, value: String, before: Vec<String>, after: Option<String> },
    Node(PNode),
}

impl PNode {
    fn values(&self) -> impl Iterator<Item = (&str, &str, &[String], Option<&str>)> {
        self.items.iter().filter_map(|i| match i {
            Item::Value { key, value, before, after } => Some((key.as_str(), value.as_str(), before.as_slice(), after.as_deref())),
            Item::Node(_) => None,
        })
    }
    fn nodes(&self) -> impl Iterator<Item = &PNode> {
        self.items.iter().filter_map(|i| match i {
            Item::Node(n) => Some(n),
            Item::Value { .. } => None,
        })
    }
    fn get(&self, key: &str) -> Option<&str> {
        self.values().find(|v| v.0 == key).map(|v| v.1)
    }
}

/// A patch file's top-level nodes. Line-oriented, as the files are: a
/// comment runs from `//` to the end of the line; a node is `head {` or
/// `head` with `{` on the next line; `head {}` is an empty node.
pub fn parse_patch(text: &str) -> Result<Vec<PNode>> {
    let mut stack: Vec<PNode> = vec![PNode::default()];
    let mut pending: Vec<String> = Vec::new();
    let mut bare: Option<String> = None;
    for (n, line) in text.lines().enumerate() {
        let (code, comment) = match line.find("//") {
            Some(at) => (line[..at].trim(), Some(line[at + 2..].trim_end().strip_prefix(' ').unwrap_or(&line[at + 2..]).trim_end().to_string())),
            None => (line.trim(), None),
        };
        let fail = |what: &str| anyhow::anyhow!("line {}: {what}: {line:?}", n + 1);
        if code.is_empty() {
            match comment {
                Some(c) => pending.push(c),
                None if !pending.is_empty() => pending.push(String::new()),
                None => {}
            }
            continue;
        }
        let open = |stack: &mut Vec<PNode>, head: &str, pending: &mut Vec<String>| {
            while pending.last().is_some_and(String::is_empty) {
                pending.pop();
            }
            stack.push(PNode { head: head.to_string(), before: std::mem::take(pending), items: Vec::new() });
        };
        let close = |stack: &mut Vec<PNode>| -> bool {
            if stack.len() < 2 {
                return false;
            }
            let done = stack.pop().unwrap();
            stack.last_mut().unwrap().items.push(Item::Node(done));
            true
        };
        if let Some(head) = bare.take() {
            if code != "{" {
                return Err(fail(&format!("expected `{{` after {head:?}")));
            }
            open(&mut stack, &head, &mut pending);
        } else if let Some(head) = code.strip_suffix("{}") {
            open(&mut stack, head.trim(), &mut pending);
            close(&mut stack);
        } else if let Some(head) = code.strip_suffix('{') {
            open(&mut stack, head.trim(), &mut pending);
        } else if code == "}" {
            if pending.iter().any(|c| !c.is_empty()) {
                return Err(fail("comments just above a closing brace belong to nothing and would be lost"));
            }
            pending.clear();
            if !close(&mut stack) {
                return Err(fail("a `}` with nothing open"));
            }
        } else if let Some((key, value)) = code.split_once('=') {
            while pending.last().is_some_and(String::is_empty) {
                pending.pop();
            }
            stack.last_mut().unwrap().items.push(Item::Value {
                key: key.trim().to_string(),
                value: value.trim().to_string(),
                before: std::mem::take(&mut pending),
                after: comment.filter(|c| !c.is_empty()),
            });
            continue;
        } else {
            bare = Some(code.to_string());
        }
        if comment.is_some_and(|c| !c.is_empty()) {
            return Err(fail("a comment after a brace is not carried over"));
        }
    }
    if stack.len() != 1 || bare.is_some() {
        bail!("the file ends inside a node");
    }
    if pending.iter().any(|c| !c.is_empty()) {
        bail!("comments at the end of the file belong to nothing and would be lost");
    }
    Ok(stack.pop().unwrap().items.into_iter().filter_map(|i| if let Item::Node(n) = i { Some(n) } else { None }).collect())
}

// ---- What the patches say ---------------------------------------------------

/// One `@PART[name]` block, with the comments that head its file.
struct Block {
    /// Below `configs/overrides`.
    file: String,
    file_comments: Vec<String>,
    node: PNode,
}

/// `chemistry.cfg`: a tag's module and propellants (resource, ratio).
struct Chemistry {
    module: String,
    propellants: Vec<(String, String)>,
}

pub struct Overrides {
    /// By the config's part name (`_` not yet `.`), in file order.
    blocks: BTreeMap<String, Vec<Block>>,
    /// `!PART[name]`: parts the old design removed from the game.
    pub removed: BTreeMap<String, (String, Vec<String>)>,
    chemistry: BTreeMap<String, Chemistry>,
    /// `internal-antennas.cfg`: the module it adds.
    internal_antenna: PNode,
    pub files: usize,
}

const GIMBAL_INHERIT: &str = "@PART:HAS[@MODULE[NovaEngineModule],@MODULE[ModuleGimbal]]:LAST[Nova]";
const INTERNAL_ANTENNAS: &str = "@PART:HAS[@MODULE[NovaCommandModule],!MODULE[NovaAntennaModule]]:LAST[Nova]";

fn names_in(head: &str) -> Option<Vec<String>> {
    let inside = head.split_once('[')?.1.strip_suffix(']')?;
    Some(inside.split([',', '|']).map(|n| n.trim().to_string()).collect())
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            walk(&path, found)?;
        } else if path.extension().is_some_and(|e| e == "cfg") {
            found.push(path);
        }
    }
    Ok(())
}

pub fn read_overrides(dir: &Path) -> Result<Overrides> {
    let mut paths = Vec::new();
    walk(dir, &mut paths).with_context(|| format!("reading {}", dir.display()))?;
    paths.sort();
    let mut o = Overrides { blocks: BTreeMap::new(), removed: BTreeMap::new(), chemistry: BTreeMap::new(), internal_antenna: PNode::default(), files: paths.len() };
    let mut finalize = [false; 3];
    for path in &paths {
        let file = path.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/");
        let text = std::fs::read_to_string(path)?;
        let mut nodes = parse_patch(&text).with_context(|| format!("configs/overrides/{file}"))?;
        // Comments heading the file, set off from the first node by a blank
        // line or shared by several nodes, are about every part in it.
        let mut file_comments = Vec::new();
        if let Some(first) = nodes.first_mut() {
            if let Some(blank) = first.before.iter().rposition(String::is_empty) {
                file_comments = first.before.drain(..=blank).collect();
                while file_comments.last().is_some_and(String::is_empty) {
                    file_comments.pop();
                }
            }
        }
        for node in nodes {
            let head = node.head.clone();
            if file.starts_with("_finalize/") {
                if head == GIMBAL_INHERIT {
                    finalize[0] = true;
                } else if head == INTERNAL_ANTENNAS {
                    finalize[1] = true;
                    o.internal_antenna = node.nodes().find(|n| n.head == "MODULE").context("internal-antennas.cfg adds no MODULE")?.clone();
                } else if let Some(tag) = head.strip_prefix("@PART:HAS[#novaChemistry[").and_then(|h| h.strip_suffix("]]:LAST[Nova]")) {
                    finalize[2] = true;
                    let edit = node.nodes().find(|n| n.head.starts_with("@MODULE[")).with_context(|| format!("chemistry {tag}: no @MODULE"))?;
                    let module = names_in(&edit.head).context("chemistry: @MODULE[?]")?.remove(0);
                    if module == "NovaNuclearEngineModule" {
                        // The old nuclear engine is not carried over: see DROPPED.
                        continue;
                    }
                    let propellants = edit
                        .nodes()
                        .filter(|n| n.head == "PROPELLANT")
                        .map(|p| Ok((p.get("resource").context("PROPELLANT without resource")?.to_string(), p.get("ratio").context("PROPELLANT without ratio")?.to_string())))
                        .collect::<Result<Vec<_>>>()?;
                    o.chemistry.insert(tag.to_string(), Chemistry { module, propellants });
                } else {
                    bail!("configs/overrides/{file}: a _finalize patch this converter does not know: {head}");
                }
            } else if head.starts_with("!PART[") {
                for name in names_in(&head).with_context(|| format!("{file}: {head}"))? {
                    let mut why = file_comments.clone();
                    why.extend(node.before.iter().cloned());
                    o.removed.insert(name, (file.clone(), why));
                }
            } else if head.starts_with("@PART[") && head.ends_with(']') {
                for name in names_in(&head).with_context(|| format!("{file}: {head}"))? {
                    o.blocks.entry(name).or_default().push(Block { file: file.clone(), file_comments: file_comments.clone(), node: node.clone() });
                }
            } else {
                bail!("configs/overrides/{file}: a patch this converter does not know: {head}");
            }
        }
    }
    if finalize != [true; 3] {
        bail!("configs/overrides/_finalize: expected the gimbal, internal-antenna and chemistry patches");
    }
    Ok(o)
}

// ---- Writing a definition ---------------------------------------------------

/// A TOML string.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A number of a patch, times `scale`. With no scaling the patch's own
/// text is kept (`0.000496`, `2.5e-6`).
fn scaled(text: &str, scale: f64) -> Result<String> {
    let x = ksp_cfg::number(text).with_context(|| format!("{text:?} is not a number"))?;
    Ok(if scale == 1.0 && !text.starts_with('.') && !text.ends_with('.') { text.to_string() } else { num(x * scale) })
}

/// Lines of one definition file, with `key = value` comments aligned.
#[derive(Default)]
struct Out {
    lines: Vec<String>,
}

impl Out {
    fn blank(&mut self) {
        if self.lines.last().is_some_and(|l| !l.is_empty()) {
            self.lines.push(String::new());
        }
    }
    fn comment(&mut self, text: &str) {
        self.lines.push(if text.is_empty() { "#".to_string() } else { format!("# {text}") });
    }
    fn comments(&mut self, lines: &[String]) {
        for line in lines {
            self.comment(line);
        }
    }
    fn table(&mut self, name: &str) {
        self.lines.push(format!("[{name}]"));
    }
    fn array(&mut self, name: &str) {
        self.lines.push(format!("[[{name}]]"));
    }
    fn key(&mut self, key: &str, value: &str, note: Option<&str>) {
        let line = format!("{key} = {value}");
        self.lines.push(match note {
            Some(note) => format!("{line:<26} # {note}"),
            None => line,
        });
    }
    fn text(mut self) -> String {
        while self.lines.last().is_some_and(String::is_empty) {
            self.lines.pop();
        }
        let mut text = self.lines.join("\n");
        text.push('\n');
        text
    }
}

/// How a module's key is written: the new key, a scale for numbers, or a
/// string or boolean.
enum As {
    Number(&'static str, f64),
    Text(&'static str),
    Bool(&'static str),
}

/// Write a module's plain keys by `map`, in the map's order, each with the
/// comments it had. `skip` are keys handled elsewhere. A key the map does
/// not know is an error: nothing is dropped unseen.
fn keys(out: &mut Out, module: &PNode, map: &[(&str, As, Option<&str>)], skip: &[&str]) -> Result<()> {
    for (key, _, _, _) in module.values() {
        if key != "name" && !skip.contains(&key) && !map.iter().any(|m| m.0 == key) {
            bail!("{}: no rule for the key `{key}`", module.get("name").unwrap_or("?"));
        }
    }
    for (old, how, note) in map {
        for (key, value, before, after) in module.values().filter(|v| v.0 == *old) {
            let _ = key;
            out.comments(before);
            let (new, text) = match how {
                As::Number(new, scale) => (*new, scaled(value, *scale)?),
                As::Text(new) => (*new, quoted(value)),
                As::Bool(new) => (*new, match value.to_ascii_lowercase().as_str() {
                    "true" => "true".to_string(),
                    "false" => "false".to_string(),
                    other => bail!("`{old} = {other}` is not true or false"),
                }),
            };
            let rescaled = matches!(how, As::Number(_, scale) if *scale != 1.0);
            let note = match (after, note) {
                // The patch's own remark may name the patch's unit.
                (Some(a), _) if rescaled => Some(format!("the patch: {value}, {a}")),
                (Some(a), _) => Some(a.to_string()),
                (None, Some(n)) => Some(n.to_string()),
                (None, None) => None,
            };
            out.key(new, &text, note.as_deref());
        }
    }
    Ok(())
}

fn propellants(out: &mut Out, table: &str, list: &[(String, String)]) {
    for (resource, ratio) in list {
        out.blank();
        out.array(&format!("{table}.propellant"));
        out.key("resource", &quoted(resource), None);
        out.key("ratio", ratio, Some("by volume"));
    }
}

/// A definition file and what was noticed while writing it.
pub struct Ported {
    /// KSP's name for the part.
    pub part: String,
    pub restock: bool,
    /// Below `data/`.
    pub path: String,
    pub text: String,
    /// Things the owner should know: inconsistencies, half-designs.
    pub flags: Vec<String>,
    /// The `Nova*Module`s the patches added.
    pub modules: Vec<String>,
    /// Stock modules the patches removed.
    pub removed_modules: Vec<String>,
    /// The battery's kilojoules per unit of the ElectricCharge it replaces.
    pub kj_per_ec: Option<f64>,
    /// Values changed against the old patch ([`CORRECTIONS`]): what, old → new, why.
    pub corrections: Vec<String>,
}

pub struct Port {
    pub parts: Vec<Ported>,
    /// Parts the old design removed from the game (`!PART`): KSP's name,
    /// the patch file, whether a base part of that name exists.
    pub removed: Vec<(String, String, bool)>,
    /// Patches for parts that exist neither in the install nor in the
    /// ReStock Plus cut: not ported.
    pub orphans: Vec<(String, String)>,
    /// Patched parts whose old design is not carried over ([`DROPPED`]):
    /// KSP's name, the patch file, why.
    pub dropped: Vec<(String, String, &'static str)>,
    /// Whether ReStock Plus's parts were among the parts read. Without
    /// them its patches are orphans and its definitions are left alone.
    pub restock: bool,
    pub files: usize,
}

/// Parts the old design patched whose design is **not carried over**, and
/// why. They get no definition; `docs/stock-parts.md` lists them with the
/// backlog. By the config's part name.
pub const DROPPED: &[(&str, &str)] = &[
    (
        "nuclearEngine",
        "Nova will design its own nuclear thruster, more immersive and technically founded than a reactor that throws hydrogen out of the back for high delta-v. Nothing models a nuclear thermal rocket until then (owner, 2026-12-10).",
    ),
    ("restock-engine-cherenkov", "As the LV-N: the old nuclear thermal engine is not carried over."),
];

/// A conversion rule of the old design, applied to a part that broke it.
#[derive(Copy, Clone)]
pub enum Rule {
    /// The tank's volume and every slice of it are multiplied by this.
    /// Rules: an LF/Ox tank is 5 L per stock unit (53 of the 55 such tanks
    /// in the old data); a monopropellant tank is 4 L of hydrazine per
    /// stock unit, which is stock's mass exactly (7 of 13).
    TankScale(f64),
    /// The battery holds 9 kJ per unit of the stock ElectricCharge it
    /// replaces, as all five battery parts and the MPO probe do (6 of 33;
    /// the other 27 follow eleven different rates from 0.9 to 60 kJ with
    /// no comment saying why), and charges or discharges in an hour
    /// (`maxRate` = capacity / 3600 s, which all 33 follow).
    BatteryPerCharge,
    /// The reaction wheel draws 50 W per kN·m of torque, averaged over its
    /// three axes (24 of 27).
    WheelPower,
}

/// Values of the old patches that are **corrected** in porting: scaling
/// errors against the old design's own rules, never design choices
/// (mixture ratios, Isp, thrust and what a part holds by default are left
/// exactly as they were). By the config's part name. Each correction is
/// also written into the head of the definition it changes, old value and
/// new, and listed in `docs/stock-parts.md` §10.1.
pub const CORRECTIONS: &[(&str, Rule, &str)] = &[
    // The Twin-Boar's built-in tank: 6400 L for stock's 6400 *units*. Its
    // own comment ("sized to the same 6400 L total volume (2880 LF + 3520
    // Ox stock)") shows units were read as litres.
    ("Size2LFB", Rule::TankScale(5.0), "an LF/Ox tank is 5 L per stock unit; this one was 1"),
    ("Size2LFB_v2", Rule::TankScale(5.0), "an LF/Ox tank is 5 L per stock unit; this one was 1"),
    // Monopropellant at 5 L per unit (stock's cargo volume, the LF/Ox rule)
    // where the RCS tanks and the converted pods are mass-matched at 4.
    ("mk2FuselageShortMono", Rule::TankScale(0.8), "a monopropellant tank is 4 L per stock unit; this one was 5"),
    ("mk3FuselageMONO", Rule::TankScale(0.8), "a monopropellant tank is 4 L per stock unit; this one was 5"),
    ("restock-fuel-tank-rcs-1875-1", Rule::TankScale(0.8), "a monopropellant tank is 4 L per stock unit; this one was 5"),
    ("restock-fuel-tank-rcs-375-1", Rule::TankScale(0.8), "a monopropellant tank is 4 L per stock unit; this one was 5"),
    ("restock-fuel-tank-rcs-radial-tiny-1", Rule::TankScale(0.8), "a monopropellant tank is 4 L per stock unit; this one was 5"),
    // 20 L for 20 units: units read as litres, as on the Twin-Boar.
    ("restock-mk2-pod", Rule::TankScale(4.0), "a monopropellant tank is 4 L per stock unit; this one was 1"),
    // Batteries of pods and cores. No patch comments on its battery, so
    // none is taken to be deliberate.
    ("HECS2_ProbeCore", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 0.9"),
    ("mk2DroneCore", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 3.6"),
    ("MtmStage", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 4.5"),
    ("roverBody_v2", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 7.5"),
    ("probeStackLarge", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 12"),
    ("probeStackSmall", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 12"),
    ("mk1pod_v2", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 18"),
    ("mk3Cockpit_Shuttle", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 18"),
    ("restock-drone-core-0625-1", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 18"),
    ("restock-drone-core-1875-1", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 18"),
    ("restock-pod-sphere-1", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 18"),
    ("restock-drone-core-375-1", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 22.5"),
    ("mk2Cockpit_Standard", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 24"),
    ("cupola", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 27"),
    ("mk2Cockpit_Inline", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 30"),
    ("Mark1Cockpit", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("Mark2Cockpit", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("mk2LanderCabin_v2", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("probeCoreCube", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("probeCoreHex_v2", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("probeCoreOcto_v2", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("probeCoreSphere_v2", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("restock-mk2-pod", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("restock-pod-sphere-2", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 36"),
    ("landerCabinSmall", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 54"),
    ("restock-pod-sphere-3", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 54"),
    ("mk1-3pod", Rule::BatteryPerCharge, "a battery is 9 kJ per stock unit of ElectricCharge; this one was 60"),
    // Wheel power taken from ReStock Plus's ElectricCharge rate at 1 kW per
    // unit a second, where every other wheel is sized from its torque.
    ("restock-drone-core-0625-1", Rule::WheelPower, "a reaction wheel draws 50 W per kN·m; this one drew 100"),
    ("restock-drone-core-1875-1", Rule::WheelPower, "a reaction wheel draws 50 W per kN·m; this one drew 100"),
    ("restock-drone-core-375-1", Rule::WheelPower, "a reaction wheel draws 50 W per kN·m; this one drew 20"),
];

/// Set a value of a patch node, giving what it was.
fn set(node: &mut PNode, key: &str, new: String) -> Result<String> {
    for item in &mut node.items {
        if let Item::Value { key: k, value, .. } = item {
            if k == key {
                return Ok(std::mem::replace(value, new));
            }
        }
    }
    bail!("{}: no `{key}` to correct", node.get("name").unwrap_or(&node.head))
}

fn number_of(node: &PNode, key: &str) -> Result<f64> {
    node.get(key).and_then(ksp_cfg::number).with_context(|| format!("{}: no number `{key}`", node.get("name").unwrap_or(&node.head)))
}

/// Apply the part's corrections to its modules. Returns one line per
/// value changed: what, old and new, and the rule.
fn correct(cfg_name: &str, modules: &mut [PNode], base: &Part) -> Result<Vec<String>> {
    let mut changed = Vec::new();
    for (_, rule, why) in CORRECTIONS.iter().filter(|c| c.0 == cfg_name) {
        let find = |name: &str, modules: &[PNode]| -> Result<usize> {
            modules.iter().position(|m| m.get("name") == Some(name)).with_context(|| format!("a correction for {cfg_name} needs its {name}"))
        };
        let before = changed.len();
        match rule {
            Rule::TankScale(factor) => {
                let m = &mut modules[find("NovaTankModule", modules)?];
                let volume = num(number_of(m, "volume")? * factor);
                let old = set(m, "volume", volume.clone())?;
                changed.push(format!("tank volume {old} L → {volume} L"));
                for item in &mut m.items {
                    let Item::Node(tank) = item else { continue };
                    let capacity = num(number_of(tank, "capacity")? * factor);
                    let old = set(tank, "capacity", capacity.clone())?;
                    if tank.get("value").is_some() {
                        set(tank, "value", capacity.clone())?;
                    }
                    changed.push(format!("{} {old} L → {capacity} L", tank.get("resource").unwrap_or("?")));
                }
            }
            Rule::BatteryPerCharge => {
                let units = base
                    .resources
                    .iter()
                    .find(|r| r.name == "ElectricCharge")
                    .map(|r| r.max_amount)
                    .with_context(|| format!("{cfg_name} holds no stock ElectricCharge to size a battery from"))?;
                let m = &mut modules[find("NovaBatteryModule", modules)?];
                let (capacity, rate) = (num(units * 9000.0), num(units * 9000.0 / 3600.0));
                let old = set(m, "capacity", capacity.clone())?;
                set(m, "value", capacity.clone())?;
                let old_rate = set(m, "maxRate", rate.clone())?;
                if old != capacity {
                    changed.push(format!("battery {old} J → {capacity} J, and its rate {old_rate} W → {rate} W"));
                }
            }
            Rule::WheelPower => {
                let m = &mut modules[find("NovaReactionWheelModule", modules)?];
                let mean = (number_of(m, "pitchTorque")? + number_of(m, "yawTorque")? + number_of(m, "rollTorque")?) / 3.0;
                let power = num(mean * 50.0);
                let old = set(m, "electricRate", power.clone())?;
                if old != power {
                    changed.push(format!("reaction wheel power {old} W → {power} W"));
                }
            }
        }
        if changed.len() == before {
            bail!("the correction for {cfg_name} ({why}) changes nothing: the old data already follows the rule");
        }
        for line in &mut changed[before..] {
            line.push_str(&format!(" ({why})"));
        }
    }
    Ok(changed)
}

/// Stock modules each `Nova*Module` stands in for.
fn replaces(module: &str) -> &'static [&'static str] {
    match module {
        "NovaEngineModule" | "NovaIonEngineModule" => &["ModuleEngines", "ModuleEnginesFX"],
        "NovaRcsModule" => &["ModuleRCS", "ModuleRCSFX"],
        "NovaReactionWheelModule" => &["ModuleReactionWheel"],
        "NovaCommandModule" | "NovaProbeModule" => &["ModuleCommand"],
        "NovaDecouplerModule" => &["ModuleDecouple", "ModuleAnchoredDecoupler"],
        "NovaDockingModule" => &["ModuleDockingNode"],
        "NovaSolarModule" | "NovaDeployableSolarModule" => &["ModuleDeployableSolarPanel"],
        "NovaAntennaModule" => &["ModuleDataTransmitter", "ModuleDeployableAntenna"],
        "NovaRadiatorModule" => &["ModuleActiveRadiator", "ModuleDeployableRadiator"],
        "NovaLightModule" => &["ModuleLight"],
        "NovaRtgModule" => &["ModuleGenerator"],
        "NovaFuelCellModule" => &["ModuleResourceConverter"],
        "NovaLandingLegModule" => &["ModuleWheelDeployment"],
        "NovaThermometerModule" => &["ModuleEnviroSensor"],
        "NovaMysteryGooModule" => &["ModuleScienceExperiment"],
        _ => &[],
    }
}

/// Nova's density of a resource, kg/L, for the notes on tanks
/// (`mod/Nova.Core/Resources/Resource.cs`, `data/Resources/Nova.toml`).
pub fn density(resource: &str) -> Option<f64> {
    Some(match resource {
        "Liquid Hydrogen" => 0.07,
        "Liquid Oxygen" => 1.2,
        "RP-1" => 0.8,
        "Hydrazine" => 1.0,
        "Xenon" => 2.0,
        "Methane" => 0.42,
        "NTO" => 1.45,
        "Solid Propellant" => 1.8,
        _ => return None,
    })
}

/// Stock resources a Nova tank volume takes the place of.
const TANKED: &[&str] = &["LiquidFuel", "Oxidizer", "MonoPropellant", "XenonGas", "SolidFuel"];

/// Stock's density of each of them, tonnes per unit (KSP 1.12.5's
/// `ResourcesGeneric.cfg`, which will not change), for the notes on tanks.
pub fn stock_density(resource: &str) -> f64 {
    match resource {
        "LiquidFuel" | "Oxidizer" => 0.005,
        "MonoPropellant" => 0.004,
        "XenonGas" => 0.0001,
        "SolidFuel" => 0.0075,
        _ => 0.0,
    }
}

fn port_part(o: &Overrides, cfg_name: &str, blocks: &[Block], base: &Part) -> Result<Ported> {
    let restock = base.expansion == "ReStockPlus";
    let mut flags: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut removed_modules: BTreeSet<String> = BTreeSet::new();
    let mut removed_resources: BTreeSet<String> = BTreeSet::new();
    let mut chemistry: Option<String> = None;
    let mut patched: Vec<PNode> = Vec::new();
    let mut header: Vec<String> = Vec::new();
    let mut sources: Vec<String> = Vec::new();
    let mut kj_per_ec = None;
    for block in blocks {
        // A file can patch a part twice: it is named, and its heading
        // comments carried, once.
        let seen = sources.contains(&block.file);
        if !seen {
            sources.push(block.file.clone());
        }
        let none = Vec::new();
        for group in [if seen { &none } else { &block.file_comments }, &block.node.before] {
            if !group.is_empty() {
                if !header.is_empty() {
                    header.push(String::new());
                }
                header.extend(group.iter().cloned());
            }
        }
        for item in &block.node.items {
            match item {
                Item::Value { key, value, before, .. } => {
                    match key.as_str() {
                        "novaChemistry" => chemistry = Some(value.clone()),
                        "stagingIcon" => notes.push(format!("set `stagingIcon = {value}`")),
                        other => bail!("{}: no rule for the part-level `{other}`", block.file),
                    }
                    if !before.is_empty() {
                        header.push(String::new());
                        header.extend(before.iter().cloned());
                    }
                }
                Item::Node(node) => {
                    if let Some(name) = node.head.strip_prefix("!MODULE[").and_then(|h| h.strip_suffix(']')) {
                        removed_modules.insert(name.to_string());
                    } else if let Some(name) = node.head.strip_prefix("!RESOURCE[").and_then(|h| h.strip_suffix(']')) {
                        removed_resources.insert(name.to_string());
                    } else if node.head == "!EFFECTS" {
                        notes.push("removed the part's `EFFECTS`".to_string());
                    } else if node.head == "MODULE" {
                        patched.push(node.clone());
                        continue;
                    } else {
                        bail!("{}: no rule for `{}`", block.file, node.head);
                    }
                    // A comment on a removal or a part-level edit is about the part.
                    if !node.before.is_empty() {
                        header.push(String::new());
                        header.extend(node.before.iter().cloned());
                    }
                }
            }
        }
    }
    let corrections = correct(cfg_name, &mut patched, base)?;
    let modules: Vec<&PNode> = patched.iter().collect();
    let module_name = |m: &PNode| m.get("name").unwrap_or("").to_string();
    let named = |name: &str| modules.iter().copied().find(|m| module_name(m) == name);
    let names: Vec<String> = modules.iter().map(|m| module_name(m)).collect();
    for name in &names {
        if names.iter().filter(|n| *n == name).count() > 1 {
            bail!("{name} is added more than once: which is meant cannot be decided");
        }
    }

    // ---- what the patches leave of the part itself --------------------------
    let stock_modules: Vec<&str> = base.module_names();
    let kept: Vec<String> = stock_modules.iter().filter(|m| !removed_modules.contains(**m)).map(|m| m.to_string()).collect();
    let gone: Vec<String> = stock_modules.iter().filter(|m| removed_modules.contains(**m)).map(|m| m.to_string()).collect();
    for name in &names {
        for stock in replaces(name) {
            if kept.iter().any(|k| k == stock) {
                // gimbal-inherit removes ModuleGimbal itself; nothing else is implied.
                flags.push(format!("`{name}` is added but stock's `{stock}` is not removed: both would run"));
            }
        }
    }
    for r in &base.resources {
        let removed = removed_resources.contains(&r.name);
        let replaced = match r.name.as_str() {
            "ElectricCharge" => named("NovaBatteryModule").is_some(),
            name if TANKED.contains(&name) => named("NovaTankModule").is_some(),
            _ => false,
        };
        match (removed, replaced) {
            (true, false) => flags.push(format!("stock's {} ({} units) is removed and nothing of Nova's holds its like", r.name, num(r.max_amount))),
            (false, true) => flags.push(format!("stock's {} ({} units) is not removed though a Nova store replaces it", r.name, num(r.max_amount))),
            (false, false) if r.name == "ElectricCharge" || TANKED.contains(&r.name.as_str()) => {
                flags.push(format!("stock's {} ({} units) is left on the part: the old design did not convert it", r.name, num(r.max_amount)))
            }
            _ => {}
        }
    }
    for r in &removed_resources {
        if !base.resources.iter().any(|x| &x.name == r) {
            flags.push(format!("the patch removes `RESOURCE[{r}]`, which the part does not have"));
        }
    }

    // ---- the file ------------------------------------------------------------
    let mut out = Out::default();
    let from = sources.iter().map(|s| format!("configs/overrides/{s}")).collect::<Vec<_>>().join(" and ");
    // Stock writes a trailing space in a title as an escape.
    let title = base.title.replace("\\u0020", " ");
    out.comment(&format!("{} ({} `{}`).", title.trim(), if restock { "ReStock Plus" } else { "stock" }, base.name));
    for line in wrap(&format!("Nova's design for it, ported from {from} by `stock-census port`. The format: crates/nova-server/src/defs.rs."), 76) {
        out.comment(&line);
    }
    // One blank line between groups of comments, none at either end.
    header.dedup_by(|a, b| a.is_empty() && b.is_empty());
    while header.first().is_some_and(String::is_empty) {
        header.remove(0);
    }
    while header.last().is_some_and(String::is_empty) {
        header.pop();
    }
    if !header.is_empty() {
        out.comment("");
        out.comments(&header);
    }
    let mut about: Vec<String> = Vec::new();
    if !notes.is_empty() {
        about.push(format!("On the KSP side the old patch {}.", notes.join(" and ")));
    }
    if !gone.is_empty() {
        about.push(format!("It removed the part's {}.", gone.join(", ")));
    }
    if !kept.is_empty() {
        about.push(format!("It left the part's {} in place.", kept.join(", ")));
    }
    if !about.is_empty() {
        out.comment("");
        for line in wrap(&about.join(" "), 76) {
            out.comment(&line);
        }
    }
    if !corrections.is_empty() {
        out.comment("");
        out.comment("CORRECTED in porting (the table CORRECTIONS in");
        out.comment("crates/stock-census/src/port.rs), against the old design's own rules:");
        for c in &corrections {
            for (i, line) in wrap(c, 72).iter().enumerate() {
                out.comment(&format!("{}{line}", if i == 0 { "  - " } else { "    " }));
            }
        }
    }
    out.key("part", &quoted(&base.name), None);
    let mass = base.mass_t.with_context(|| "the part's config has no mass")?;
    out.key("dry_mass_kg", &num(mass * 1000.0), Some(if restock { "ReStock Plus's mass: the patch leaves it alone" } else { "stock's mass: the patch leaves it alone" }));

    let command = named("NovaCommandModule").or(named("NovaProbeModule"));
    if named("NovaCommandModule").is_some() && named("NovaProbeModule").is_some() {
        bail!("both NovaCommandModule and NovaProbeModule: which is meant cannot be decided");
    }
    if command.is_some() {
        out.key("command", "true", None);
    }
    if let Some(crew) = named("NovaCrewModule") {
        out.comments(&crew.before);
        keys(&mut out, crew, &[("capacity", As::Number("crew_capacity", 1.0), None)], &[])?;
        let seats = crew.get("capacity").and_then(ksp_cfg::number).unwrap_or(0.0);
        if seats != base.crew as f64 {
            flags.push(format!("`NovaCrewModule` seats {} where the part's `CrewCapacity` is {}", num(seats), base.crew));
        }
    } else if base.crew > 0 {
        flags.push(format!("the part's `CrewCapacity` is {} and the patch adds no `NovaCrewModule`", base.crew));
    }

    if let Some(m) = command {
        out.blank();
        out.comments(&m.before);
        out.table("load");
        keys(
            &mut out,
            m,
            &[
                ("idleDraw", As::Number("power_w", 1.0), Some("avionics, always on")),
                ("testLoadRate", As::Number("test_power_w", 1.0), Some("a load to exercise the bus with, off by default")),
            ],
            &["sasLevel", "commandCapacityBytes", "commandDecayBps", "commandReceiveRateBps", "inputCostBps"],
        )?;
        if module_name(m) == "NovaProbeModule" {
            out.blank();
            out.table("probe");
            keys(
                &mut out,
                m,
                &[
                    ("sasLevel", As::Number("sas_level", 1.0), None),
                    ("commandCapacityBytes", As::Number("command_capacity_bytes", 1.0), None),
                    ("commandDecayBps", As::Number("command_decay_bytes_per_s", 1.0), None),
                    ("commandReceiveRateBps", As::Number("command_receive_bytes_per_s", 1.0), None),
                    ("inputCostBps", As::Number("input_cost_bytes_per_s", 1.0), Some("per unit of control input")),
                ],
                &["idleDraw", "testLoadRate"],
            )?;
            flags.push("`NovaProbeModule` (control over a link, SAS level) is on this part alone; every other core has `NovaCommandModule`, which has neither".to_string());
        }
    }
    if let Some(m) = named("NovaBatteryModule") {
        out.blank();
        out.comments(&m.before);
        out.table("battery");
        let stock_ec = base.resources.iter().find(|r| r.name == "ElectricCharge").map(|r| r.max_amount);
        let capacity = m.get("capacity").and_then(ksp_cfg::number).context("NovaBatteryModule without capacity")?;
        kj_per_ec = stock_ec.filter(|ec| *ec > 0.0).map(|ec| capacity / ec / 1000.0);
        let note = stock_ec.filter(|ec| *ec > 0.0).map(|ec| format!("stock: {} units of ElectricCharge ({} kJ each)", num(ec), num(capacity / ec / 1000.0)));
        keys(&mut out, m, &[("capacity", As::Number("capacity_j", 1.0), note.as_deref()), ("maxRate", As::Number("max_rate_w", 1.0), Some("in or out"))], &["value"])?;
        if m.get("value") != m.get("capacity") {
            bail!("NovaBatteryModule starts at {:?} of {:?}: the format has batteries start full", m.get("value"), m.get("capacity"));
        }
    }
    if let Some(m) = named("NovaReactionWheelModule") {
        out.blank();
        out.comments(&m.before);
        out.table("reaction_wheel");
        keys(
            &mut out,
            m,
            &[
                ("pitchTorque", As::Number("pitch_torque_nm", 1000.0), None),
                ("yawTorque", As::Number("yaw_torque_nm", 1000.0), None),
                ("rollTorque", As::Number("roll_torque_nm", 1000.0), None),
                ("electricRate", As::Number("power_w", 1.0), Some("with one axis at full torque")),
            ],
            &[],
        )?;
    }
    if let Some(m) = named("NovaTankModule") {
        out.blank();
        out.comments(&m.before);
        let mut slices: Vec<(String, f64)> = Vec::new();
        for tank in m.nodes() {
            if tank.head != "TANK" {
                bail!("NovaTankModule: no rule for `{}`", tank.head);
            }
            let resource = tank.get("resource").context("TANK without resource")?.to_string();
            let capacity = tank.get("capacity").and_then(ksp_cfg::number).context("TANK without capacity")?;
            if tank.get("value").is_some_and(|v| ksp_cfg::number(v) != Some(capacity)) {
                bail!("a TANK of {resource} starts at {:?} of {capacity}: the format has tanks start full", tank.get("value"));
            }
            slices.push((resource, capacity));
        }
        // What stock held, against what Nova holds: the conversion at a glance.
        let stock: Vec<&crate::model::Resource> = base.resources.iter().filter(|r| TANKED.contains(&r.name.as_str())).collect();
        if !stock.is_empty() {
            let stock_kg: f64 = stock.iter().map(|r| r.max_amount * stock_density(&r.name) * 1000.0).sum();
            let nova_kg: f64 = slices.iter().map(|(r, c)| c * density(r).unwrap_or(0.0)).sum();
            let line = format!(
                "{} holds {} ({} kg); this holds {} ({} kg).",
                if restock { "The part as ReStock Plus has it" } else { "Stock" },
                stock.iter().map(|r| format!("{} units of {}", num(r.max_amount), r.name)).collect::<Vec<_>>().join(" and "),
                num(stock_kg),
                slices.iter().map(|(r, c)| format!("{} L of {r}", num(*c))).collect::<Vec<_>>().join(" and "),
                num(nova_kg)
            );
            for line in wrap(&line, 76) {
                out.comment(&line);
            }
        } else {
            flags.push("a Nova tank on a part that holds no propellant in stock".to_string());
        }
        out.table("tank_volume");
        let solid = slices.iter().all(|(r, _)| r == "Solid Propellant");
        keys(&mut out, m, &[("volume", As::Number("volume_l", 1.0), None), ("maxRate", As::Number("max_rate_l_per_s", 1.0), Some("in or out, shared by the slices"))], &[])?;
        if solid {
            // Not in the old data: its editor let any tank hold anything.
            out.key("holds", "[\"Solid Propellant\"]", Some("a cast grain: not reconfigurable (added in porting)"));
        }
        // Not in the old data either: its tanks all started as their patch
        // filled them. Nova's start empty unless built for one thing, which
        // is what a patch that lists a single resource describes.
        let resources: std::collections::BTreeSet<&str> = slices.iter().map(|(r, _)| r.as_str()).collect();
        if resources.len() == 1 {
            out.key("fixed_contents", "true", Some("built for this: never starts empty (added in porting)"));
        }
        for (i, tank) in m.nodes().enumerate() {
            out.blank();
            out.comments(&tank.before);
            out.array("tank");
            keys(&mut out, tank, &[("resource", As::Text("resource"), None), ("capacity", As::Number("capacity_l", 1.0), None)], &["value", "insulation"])?;
            if let Some(tier) = tank.get("insulation") {
                let tier = match tier.to_ascii_lowercase().as_str() {
                    "mli" => "mli",
                    "heavymli" => "heavy_mli",
                    "bac" => "bac",
                    "zbo" => "zbo",
                    other => bail!("unknown insulation {other:?}"),
                };
                out.key("insulation", &quoted(tier), None);
            }
            let _ = i;
        }
        let volume = m.get("volume").and_then(ksp_cfg::number).unwrap_or(0.0);
        let total: f64 = slices.iter().map(|s| s.1).sum();
        if (volume - total).abs() > 1e-6 {
            flags.push(format!("the tank's slices come to {} L of its {} L", num(total), num(volume)));
        }
    }

    // ---- engines -------------------------------------------------------------
    let mix = |module: &str| -> Result<Option<(&str, &Chemistry)>> {
        let Some(tag) = chemistry.as_deref() else { return Ok(None) };
        let c = o.chemistry.get(tag).with_context(|| format!("`novaChemistry = {tag}` is not in _finalize/chemistry.cfg"))?;
        Ok((c.module == module).then_some((tag, c)))
    };
    let stock_engine = base.modules.iter().find(|m| crate::gen::is_engine(m));
    let thrust_transform = stock_engine.and_then(|m| m.get("thrustVectorTransformName")).filter(|t| *t != "thrustTransform");
    let stock_gimbals: Vec<&crate::model::Module> = base.modules_named("ModuleGimbal").collect();
    let mut chemistry_used = false;
    if let Some(m) = named("NovaEngineModule") {
        out.blank();
        out.comments(&m.before);
        out.table("engine");
        keys(
            &mut out,
            m,
            &[("thrust", As::Number("thrust_n", 1000.0), Some("vacuum")), ("isp", As::Number("isp_s", 1.0), Some("vacuum"))],
            &["engineClass", "gimbalRange"],
        )?;
        if let Some(class) = m.get("engineClass") {
            out.key("class", &quoted(&class.to_ascii_lowercase()), None);
        }
        if let Some(t) = thrust_transform {
            out.key("thrust_transform", &quoted(t), Some("the part's own name for it"));
        }
        match mix("NovaEngineModule")? {
            Some((tag, c)) => {
                chemistry_used = true;
                out.key("chemistry", &quoted(tag), Some("_finalize/chemistry.cfg: the propellants below"));
                propellants(&mut out, "engine", &c.propellants);
            }
            None => flags.push("the engine has no `novaChemistry` tag for its module: it would burn nothing".to_string()),
        }
        // gimbal-inherit.cfg: the transform comes from the stock module, if
        // the patch left one; the range is the patch's own.
        let inherits = !stock_gimbals.is_empty() && !removed_modules.contains("ModuleGimbal");
        match (m.get("gimbalRange"), inherits) {
            (Some(range), _) => {
                out.blank();
                out.table("engine.gimbal");
                let stock_range = stock_gimbals.first().and_then(|g| g.number("gimbalRange"));
                let note = match stock_range {
                    Some(s) if ksp_cfg::number(range) == Some(s) => Some("as stock".to_string()),
                    Some(s) => Some(format!("stock: {}", num(s))),
                    None => None,
                };
                out.key("range_deg", &scaled(range, 1.0)?, note.as_deref());
                if inherits {
                    let transform = stock_gimbals[0].get("gimbalTransformName").context("stock's ModuleGimbal names no transform")?;
                    out.key("transform", &quoted(transform), Some("_finalize/gimbal-inherit.cfg: from the part's ModuleGimbal"));
                    if stock_gimbals.len() > 1 {
                        flags.push(format!("the part has {} `ModuleGimbal`s; the old design took the first's transform for one gimbal", stock_gimbals.len()));
                    }
                } else if stock_gimbals.is_empty() {
                    flags.push(format!("`gimbalRange = {range}` on a part with no `ModuleGimbal` to take a transform from (the module's default, `Gimbal`, would apply)"));
                } else {
                    flags.push(format!("`gimbalRange = {range}` but the patch removes `ModuleGimbal`, so no transform is inherited (the module's default, `Gimbal`, would apply)"));
                }
            }
            (None, true) => flags.push(format!(
                "stock gimbals {}° and the patch gives no `gimbalRange`: the engine lost its gimbal, perhaps not on purpose",
                stock_gimbals.first().and_then(|g| g.get("gimbalRange")).unwrap_or("?")
            )),
            (None, false) => {}
        }
    }
    if let Some(m) = named("NovaIonEngineModule") {
        out.blank();
        out.comments(&m.before);
        out.table("ion_engine");
        keys(
            &mut out,
            m,
            &[
                ("thrust", As::Number("thrust_n", 1000.0), None),
                ("isp", As::Number("isp_s", 1.0), None),
                ("ratedPowerW", As::Number("rated_power_w", 1.0), None),
                ("jetEfficiency", As::Number("jet_efficiency", 1.0), None),
                ("thermalMassJK", As::Number("thermal_mass_j_per_k", 1.0), None),
                ("ambientK", As::Number("ambient_k", 1.0), None),
                ("maxOperatingTempK", As::Number("max_operating_temp_k", 1.0), None),
                ("maxHeatRejectionW", As::Number("max_heat_rejection_w", 1.0), None),
                ("tripXeShortfallThreshold", As::Number("trip_propellant_shortfall", 1.0), None),
            ],
            &["engineClass"],
        )?;
        if let Some(class) = m.get("engineClass") {
            out.key("class", &quoted(&class.to_ascii_lowercase()), None);
        }
        match mix("NovaIonEngineModule")? {
            Some((tag, c)) => {
                chemistry_used = true;
                out.key("chemistry", &quoted(tag), Some("_finalize/chemistry.cfg: the propellant below"));
                propellants(&mut out, "ion_engine", &c.propellants);
            }
            None => flags.push("the ion engine has no `novaChemistry` tag for its module".to_string()),
        }
    }
    if let (Some(tag), false) = (&chemistry, chemistry_used) {
        flags.push(format!("`novaChemistry = {tag}` matches none of the part's engine modules: `_finalize/chemistry.cfg` would add nothing"));
    }
    if let Some(m) = named("NovaRcsModule") {
        out.blank();
        out.comments(&m.before);
        out.table("rcs");
        keys(
            &mut out,
            m,
            &[
                ("thrusterPower", As::Number("thrust_n", 1000.0), Some("per nozzle, vacuum")),
                ("isp", As::Number("isp_s", 1.0), Some("vacuum")),
                ("thrusterTransformName", As::Text("thruster_transform"), None),
            ],
            &[],
        )?;
        let list: Vec<(String, String)> = m
            .nodes()
            .map(|p| {
                if p.head != "PROPELLANT" {
                    bail!("NovaRcsModule: no rule for `{}`", p.head);
                }
                Ok((p.get("resource").context("PROPELLANT without resource")?.to_string(), p.get("ratio").context("PROPELLANT without ratio")?.to_string()))
            })
            .collect::<Result<_>>()?;
        propellants(&mut out, "rcs", &list);
    }

    // ---- structure -------------------------------------------------------------
    if let Some(m) = named("NovaDecouplerModule") {
        out.blank();
        out.comments(&m.before);
        out.table("decoupler");
        let force = m.get("ejectionForce").context("NovaDecouplerModule without ejectionForce")?;
        // Stock and the old module alike push with this many kN for one
        // 0.02 s physics frame, half to each side.
        out.key("ejection_impulse_ns", &scaled(force, 10.0)?, Some(&format!("to each side: ejectionForce = {force} kN, halved, for one 0.02 s frame")));
        keys(&mut out, m, &[], &["ejectionForce", "explosiveNodeID"])?;
        match m.get("explosiveNodeID") {
            Some(node @ ("top" | "bottom" | "srf")) => out.key("explosive_node", &quoted(node), None),
            Some(other) => bail!("explosiveNodeID = {other}: not top, bottom or srf"),
            None => flags.push("the decoupler names no `explosiveNodeID` (the module's default applies)".to_string()),
        }
        for feed in m.nodes() {
            if feed.head != "ALLOWED_RESOURCE" {
                bail!("NovaDecouplerModule: no rule for `{}`", feed.head);
            }
            out.blank();
            out.comments(&feed.before);
            out.array("decoupler.crossfeed");
            keys(&mut out, feed, &[("resource", As::Text("resource"), None), ("direction", As::Text("direction"), None)], &[])?;
        }
        if m.nodes().next().is_some() {
            flags.push("the decoupler lists `ALLOWED_RESOURCE`s (crossfeed through it), which staging-derived reach replaces (D8); kept as `decoupler.crossfeed`".to_string());
        }
    }
    if let Some(m) = named("NovaDockingModule") {
        out.blank();
        out.comments(&m.before);
        out.table("docking_port");
        let force = m.get("undockEjectionForce");
        keys(
            &mut out,
            m,
            &[
                ("nodeType", As::Text("node_type"), None),
                ("nodeTransformName", As::Text("node_transform"), None),
                ("referenceAttachNode", As::Text("reference_node"), None),
                ("controlTransformName", As::Text("control_transform"), None),
                ("undockEjectionForce", As::Number("undock_impulse_ns", 10.0), force.map(|f| format!("to each side: undockEjectionForce = {f} kN, halved, for one 0.02 s frame")).as_deref()),
            ],
            &[],
        )?;
    }
    if let Some(m) = named("NovaLandingLegModule") {
        out.blank();
        out.comments(&m.before);
        out.table("landing_leg");
        keys(
            &mut out,
            m,
            &[
                ("animationName", As::Text("deploy_animation"), None),
                ("motorPowerW", As::Number("motor_power_w", 1.0), None),
                ("deploySeconds", As::Number("deploy_s", 1.0), None),
                ("deployThreshold", As::Number("deploy_threshold", 1.0), Some("fraction deployed at which the foot takes load")),
                ("requiresStaging", As::Bool("requires_staging"), None),
                ("startsDeployed", As::Bool("starts_deployed"), None),
            ],
            &[],
        )?;
    }

    // ---- power -----------------------------------------------------------------
    for name in ["NovaSolarModule", "NovaDeployableSolarModule"] {
        if let Some(m) = named(name) {
            out.blank();
            out.comments(&m.before);
            out.table("solar");
            keys(
                &mut out,
                m,
                &[
                    ("chargeRate", As::Number("power_w", 1.0), Some("in full sun")),
                    ("isTracking", As::Bool("tracking"), None),
                    ("secondaryTransformName", As::Text("sun_transform"), Some("what must see the sun")),
                    ("animationName", As::Text("deploy_animation"), None),
                    ("retractable", As::Bool("retractable"), None),
                ],
                &[],
            )?;
        }
    }
    if let Some(m) = named("NovaRtgModule") {
        out.blank();
        out.comments(&m.before);
        out.table("rtg");
        keys(
            &mut out,
            m,
            &[
                ("referencePower", As::Number("power_w", 1.0), Some("electrical, when new")),
                ("halfLifeDays", As::Number("half_life_days", 1.0), None),
                ("thermalOutput", As::Number("thermal_output_w", 1.0), Some("decay heat, when new")),
                ("maxOperatingTempC", As::Number("max_operating_temp_c", 1.0), None),
                ("thermalMassJK", As::Number("thermal_mass_j_per_k", 1.0), None),
                ("maxHeatRateOut", As::Number("max_heat_out_w", 1.0), Some("to the vessel's heat bus")),
                ("vacuumRejectionW", As::Number("vacuum_rejection_w", 1.0), Some("radiated when hot")),
                ("atmRejectionW", As::Number("atm_rejection_w", 1.0), None),
            ],
            &[],
        )?;
    }
    if let Some(m) = named("NovaFuelCellModule") {
        out.blank();
        out.comments(&m.before);
        out.table("fuel_cell");
        keys(&mut out, m, &[("ecOutput", As::Number("power_w", 1.0), None)], &["lh2Rate", "loxRate", "manifoldCapacity", "refillRate"])?;
        // The old module's own constants (FuelCell.cs): not in any patch.
        out.key("start_below", "0.2", Some("FuelCell.cs: it starts when a battery falls to this"));
        out.key("stop_above", "0.8", Some("and stops when one has risen to this"));
        keys(
            &mut out,
            m,
            &[
                ("manifoldCapacity", As::Number("manifold_l", 1.0), Some("reactants held inside, both together")),
                ("refillRate", As::Number("manifold_refill_l_per_s", 1.0), Some("from the tanks")),
            ],
            &["ecOutput", "lh2Rate", "loxRate"],
        )?;
        for (key, resource) in [("lh2Rate", "Liquid Hydrogen"), ("loxRate", "Liquid Oxygen")] {
            out.blank();
            out.array("fuel_cell.reactant");
            out.key("resource", &quoted(resource), None);
            keys(&mut out, m, &[(key, As::Number("rate_l_per_s", 1.0), Some("at full output"))], &["ecOutput", "lh2Rate", "loxRate", "manifoldCapacity", "refillRate"])?;
        }
    }
    if let Some(m) = named("NovaLightModule") {
        out.blank();
        out.comments(&m.before);
        out.table("light");
        keys(&mut out, m, &[("rate", As::Number("power_w", 1.0), None)], &[])?;
    }

    // ---- communications, science, thermal ----------------------------------------
    const ANTENNA: &[(&str, As, Option<&str>)] = &[
        ("txPower", As::Number("tx_power_w", 1.0), None),
        ("gain", As::Number("gain", 1.0), None),
        ("maxRate", As::Number("max_rate_bps", 1.0), Some("between two of these at ref_distance_m")),
        ("refDistance", As::Number("ref_distance_m", 1.0), None),
        ("animationName", As::Text("deploy_animation"), None),
    ];
    if let Some(m) = named("NovaAntennaModule") {
        out.blank();
        out.comments(&m.before);
        out.table("antenna");
        keys(&mut out, m, ANTENNA, &[])?;
    } else if named("NovaCommandModule").is_some() {
        out.blank();
        out.comment("_finalize/internal-antennas.cfg: every command part with no antenna of");
        out.comment("its own has this one built in.");
        out.comments(&o.internal_antenna.before);
        out.table("antenna");
        keys(&mut out, &o.internal_antenna, ANTENNA, &[])?;
    } else if named("NovaProbeModule").is_some() {
        flags.push("no built-in antenna: `_finalize/internal-antennas.cfg` matches `NovaCommandModule`, and this part has `NovaProbeModule`".to_string());
    }
    if let Some(m) = named("NovaDataStorageModule") {
        out.blank();
        out.comments(&m.before);
        out.table("data_storage");
        keys(&mut out, m, &[("capacityBytes", As::Number("capacity_bytes", 1.0), None)], &[])?;
    }
    if let Some(m) = named("NovaThermometerModule") {
        out.blank();
        out.comments(&m.before);
        out.table("thermometer");
        keys(&mut out, m, &[("ecRate", As::Number("power_w", 1.0), None)], &[])?;
    }
    if let Some(m) = named("NovaMysteryGooModule") {
        out.blank();
        out.comments(&m.before);
        out.table("mystery_goo");
        keys(&mut out, m, &[("capacity", As::Number("capacity", 1.0), Some("samples")), ("animationName", As::Text("deploy_animation"), None)], &["allowedSampleType", "initialSample"])?;
        for (old, new) in [("allowedSampleType", "allowed_samples"), ("initialSample", "initial_samples")] {
            let list: Vec<String> = m.values().filter(|v| v.0 == old).map(|v| quoted(v.1)).collect();
            out.key(new, &format!("[{}]", list.join(", ")), None);
        }
    }
    if let Some(m) = named("NovaRadiatorModule") {
        out.blank();
        out.comments(&m.before);
        out.table("radiator");
        keys(
            &mut out,
            m,
            &[
                ("vacuumCoolingW", As::Number("vacuum_cooling_w", 1.0), None),
                ("atmCoolingW", As::Number("atm_cooling_w", 1.0), None),
                ("ecPerWattCooling", As::Number("power_per_cooling_w", 1.0), Some("watts of electricity per watt rejected")),
                ("animationName", As::Text("deploy_animation"), None),
            ],
            &[],
        )?;
    }
    if let Some(m) = named("ModuleWaterfallFX") {
        out.blank();
        out.comments(&m.before);
        let mut controllers = Vec::new();
        let mut template = None;
        for node in m.nodes() {
            match node.head.as_str() {
                "TEMPLATE" => template = node.get("templateName"),
                "ATMOSPHEREDENSITYCONTROLLER" | "RANDOMNESSCONTROLLER" => {
                    let extra: Vec<String> = node.values().filter(|v| v.0 != "name").map(|v| format!("{} = {}", v.0, v.1)).collect();
                    if !extra.is_empty() {
                        out.comment(&format!("The old patch's {} `{}` had {}.", node.head, node.get("name").unwrap_or("?"), extra.join(", ")));
                    }
                    controllers.push(quoted(node.get("name").context("a controller without a name")?));
                }
                other => bail!("ModuleWaterfallFX: no rule for `{other}`"),
            }
        }
        out.table("effects");
        out.key("waterfall_template", &quoted(template.context("ModuleWaterfallFX without a TEMPLATE")?), None);
        keys(&mut out, m, &[("moduleID", As::Text("waterfall_module_id"), None)], &[])?;
        if !controllers.is_empty() {
            out.key("waterfall_controllers", &format!("[{}]", controllers.join(", ")), Some("stock Waterfall controllers the template reads"));
        }
    }
    const KNOWN: &[&str] = &[
        "NovaTankModule", "NovaEngineModule", "NovaIonEngineModule", "NovaBatteryModule", "NovaCommandModule",
        "NovaProbeModule", "NovaCrewModule", "NovaReactionWheelModule", "NovaRcsModule", "NovaDecouplerModule", "NovaDockingModule",
        "NovaLandingLegModule", "NovaSolarModule", "NovaDeployableSolarModule", "NovaRtgModule", "NovaFuelCellModule", "NovaLightModule",
        "NovaAntennaModule", "NovaDataStorageModule", "NovaThermometerModule", "NovaMysteryGooModule", "NovaRadiatorModule", "ModuleWaterfallFX",
    ];
    if let Some(unknown) = names.iter().find(|n| !KNOWN.contains(&n.as_str())) {
        bail!("no rule for the module `{unknown}`");
    }
    if names.is_empty() {
        flags.push("the patch only removes stock modules and resources; the part is structural to Nova".to_string());
    }
    let dir = if restock { "Parts/Restock" } else { "Parts/Stock" };
    Ok(Ported {
        part: base.name.clone(),
        restock,
        path: format!("{dir}/{}.toml", base.name),
        text: out.text(),
        flags,
        modules: names,
        removed_modules: gone,
        kj_per_ec,
        corrections,
    })
}

/// Words of `text` in lines of at most `width`.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// Port every patched part that exists among `parts` (stock's and the
/// ReStock Plus cut's). A part that cannot be ported mechanically is an
/// error naming it: port it by hand (`# Hand-ported`) and say why.
pub fn port(o: &Overrides, parts: &[Part]) -> Result<Port> {
    let by_name: BTreeMap<&str, &Part> = parts.iter().map(|p| (p.name.as_str(), p)).collect();
    let restock = parts.iter().any(|p| p.expansion == "ReStockPlus");
    let mut out = Port { parts: Vec::new(), removed: Vec::new(), orphans: Vec::new(), dropped: Vec::new(), restock, files: o.files };
    for cfg_name in DROPPED.iter().map(|d| d.0).chain(CORRECTIONS.iter().map(|c| c.0)) {
        if !o.blocks.contains_key(cfg_name) {
            bail!("DROPPED or CORRECTIONS names {cfg_name}, which no patch is for");
        }
    }
    for (cfg_name, blocks) in &o.blocks {
        let name = cfg_name.replace('_', ".");
        if let Some((_, why)) = DROPPED.iter().find(|d| d.0 == cfg_name) {
            out.dropped.push((name, blocks[0].file.clone(), why));
            continue;
        }
        match by_name.get(name.as_str()) {
            Some(base) => out.parts.push(port_part(o, cfg_name, blocks, base).with_context(|| format!("porting {cfg_name} ({})", blocks[0].file))?),
            None => out.orphans.push((name, blocks.iter().map(|b| b.file.clone()).collect::<Vec<_>>().join(", "))),
        }
    }
    for (cfg_name, (file, _)) in &o.removed {
        let name = cfg_name.replace('_', ".");
        let exists = by_name.contains_key(name.as_str());
        out.removed.push((name, file.clone(), exists));
    }
    out.parts.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// The first line of a definition file that the converter leaves alone.
pub const HAND_PORTED: &str = "# Hand-ported";

/// The ported files against the ones under `data`: paths that differ, are
/// missing, or are there with no patch behind them.
pub fn stale(port: &Port, data: &Path) -> Result<Vec<String>> {
    let mut wrong = Vec::new();
    let mut expected: BTreeSet<String> = BTreeSet::new();
    for p in &port.parts {
        expected.insert(p.path.clone());
        match std::fs::read_to_string(data.join(&p.path)) {
            Ok(text) if text.starts_with(HAND_PORTED) || text == p.text => {}
            Ok(_) => wrong.push(format!("{}: differs from what the converter writes", p.path)),
            Err(_) => wrong.push(format!("{}: missing", p.path)),
        }
    }
    // With no ReStock Plus to port from, its definitions are not judged.
    for dir in ["Parts/Stock", "Parts/Restock"].into_iter().filter(|d| port.restock || *d == "Parts/Stock") {
        let Ok(entries) = std::fs::read_dir(data.join(dir)) else { continue };
        for entry in entries {
            let path = format!("{dir}/{}", entry?.file_name().to_string_lossy());
            if !expected.contains(&path) {
                let text = std::fs::read_to_string(data.join(&path)).unwrap_or_default();
                if !text.starts_with(HAND_PORTED) {
                    wrong.push(format!("{path}: no patch in configs/overrides is behind it"));
                }
            }
        }
    }
    Ok(wrong)
}

/// Write the ported files under `data`, removing ported files that no
/// patch is behind any more. Hand-ported files are left alone.
pub fn write(port: &Port, data: &Path) -> Result<usize> {
    let mut written = 0;
    for dir in ["Parts/Stock", "Parts/Restock"].into_iter().filter(|d| port.restock || *d == "Parts/Stock") {
        std::fs::create_dir_all(data.join(dir))?;
        for entry in std::fs::read_dir(data.join(dir))? {
            let path = entry?.path();
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            if !text.starts_with(HAND_PORTED) {
                std::fs::remove_file(&path)?;
            }
        }
    }
    for p in &port.parts {
        let path = data.join(&p.path);
        if std::fs::read_to_string(&path).is_ok_and(|t| t.starts_with(HAND_PORTED)) {
            continue;
        }
        std::fs::write(&path, &p.text)?;
        written += 1;
    }
    Ok(written)
}

/// What the porting noticed, as Markdown.
pub fn report(port: &Port) -> String {
    let mut s = String::new();
    let stock = port.parts.iter().filter(|p| !p.restock).count();
    let _ = writeln!(s, "{} patch files; {} parts ported ({} stock, {} ReStock Plus); {} removed by `!PART`; {} patched parts that do not exist.\n", port.files, port.parts.len(), stock, port.parts.len() - stock, port.removed.len(), port.orphans.len());
    let mut by_flag: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for p in &port.parts {
        for f in &p.flags {
            by_flag.entry(f.clone()).or_default().push(&p.part);
        }
    }
    let _ = writeln!(s, "| Noticed | Parts |\n|---|---|");
    for (flag, parts) in &by_flag {
        let _ = writeln!(s, "| {} | {} |", flag.replace('|', "\\|"), parts.iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", "));
    }
    s.push_str(&report_modules(port));
    s
}

/// Every value corrected against the old patches, as Markdown.
pub fn report_corrections(port: &Port) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "| Part | Corrected: old → new (the rule) |\n|---|---|");
    for p in port.parts.iter().filter(|p| !p.corrections.is_empty()) {
        let _ = writeln!(s, "| `{}` | {} |", p.part, p.corrections.join("; "));
    }
    if !port.restock {
        let _ = writeln!(s, "\nReStock Plus was not installed where this was written: its parts' corrections are not listed.");
    }
    s
}

/// Stock modules the patches removed with nothing of Nova's in their
/// place, and the battery conversions, as Markdown.
pub fn report_modules(port: &Port) -> String {
    let mut s = String::new();
    let mut bare: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for p in &port.parts {
        for stock in &p.removed_modules {
            if !p.modules.iter().any(|m| replaces(m).contains(&stock.as_str())) {
                bare.entry(stock).or_default().push(&p.part);
            }
        }
    }
    let _ = writeln!(s, "\n| Stock module removed with nothing of Nova's in its place | Parts | Which |\n|---|---:|---|");
    for (module, parts) in &bare {
        let which = if parts.len() > 8 { format!("{}, …", parts[..8].iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ")) } else { parts.iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ") };
        let _ = writeln!(s, "| `{module}` | {} | {which} |", parts.len());
    }
    // Keyed so that the rows come in order of the rate.
    let mut rates: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for p in &port.parts {
        if let Some(kj) = p.kj_per_ec {
            rates.entry(format!("{:>12.3}", kj)).or_default().push(&p.part);
        }
    }
    let _ = writeln!(s, "\n| Battery: kJ per unit of the stock ElectricCharge it replaces | Parts | Which |\n|---:|---:|---|");
    for (kj, parts) in &rates {
        let kj = kj.trim().parse::<f64>().map_or(kj.clone(), num);
        let _ = writeln!(s, "| {kj} | {} | {} |", parts.len(), parts.iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", "));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_file_is_read_with_its_comments_where_they_were() {
        let text = "// About the file.\n\n// About the part.\n@PART[a_b]\n{\n  !MODULE[X] {}\n  tag = kerolox\n\n  // About the module.\n  MODULE {\n    name = NovaThing\n    // About the key.\n    power = 5   // trailing\n    SUB\n    {\n      x = 1\n    }\n  }\n}\n!PART[c] {}\n";
        let nodes = parse_patch(text).unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!((nodes[0].head.as_str(), nodes[1].head.as_str()), ("@PART[a_b]", "!PART[c]"));
        assert_eq!(nodes[0].before, vec!["About the file.", "", "About the part."]);
        assert_eq!(nodes[0].get("tag"), Some("kerolox"));
        let module = nodes[0].nodes().find(|n| n.head == "MODULE").unwrap();
        assert_eq!(module.before, vec!["About the module."]);
        let power = module.values().find(|v| v.0 == "power").unwrap();
        assert_eq!((power.1, power.2, power.3), ("5", &["About the key.".to_string()][..], Some("trailing")));
        assert_eq!(module.nodes().next().unwrap().get("x"), Some("1"));
        assert!(parse_patch("@PART[a]\n{\n").is_err());
        assert!(parse_patch("}\n").is_err());
    }

    #[test]
    fn numbers_keep_the_patchs_text_unless_scaled() {
        assert_eq!(scaled("0.000496", 1.0).unwrap(), "0.000496");
        assert_eq!(scaled("2.5e-6", 1.0).unwrap(), "2.5e-6");
        assert_eq!(scaled("0.09", 1000.0).unwrap(), "90");
        assert_eq!(scaled("12.5", 1000.0).unwrap(), "12500");
        assert_eq!(scaled("100", 10.0).unwrap(), "1000");
        assert!(scaled("lots", 1.0).is_err());
    }
}
