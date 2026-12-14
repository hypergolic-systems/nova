//! The parser against a real KSP install: every `.cfg` under its GameData.
//!
//! The install is `$KSP_GAMEDATA`, or `game/GameData` at the repository
//! root. With neither present (CI) the tests pass without checking
//! anything, and say so.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ksp_cfg::{read_gamedata, Problem};

fn gamedata() -> Option<PathBuf> {
    let dir = match std::env::var_os("KSP_GAMEDATA") {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../game/GameData"),
    };
    if dir.is_dir() {
        Some(dir)
    } else {
        eprintln!("no KSP install at {}: stock-file tests skipped", dir.display());
        None
    }
}

/// What the brace structure of a file is, counted without the parser:
/// braces outside comments.
fn braces(text: &str) -> (usize, usize) {
    let (mut open, mut close) = (0, 0);
    for line in text.split(['\n', '\r']) {
        let line = line.split("//").next().unwrap_or("");
        open += line.matches('{').count();
        close += line.matches('}').count();
    }
    (open, close)
}

#[test]
fn every_stock_config_parses_to_the_tree_its_text_describes() {
    let Some(dir) = gamedata() else { return };
    let files = read_gamedata(&dir).expect("reading GameData");
    assert!(files.len() > 100, "only {} .cfg files under {}", files.len(), dir.display());

    let mut by_problem: BTreeMap<Problem, Vec<String>> = BTreeMap::new();
    let (mut values, mut nodes, mut bytes) = (0usize, 0usize, 0usize);
    for f in &files {
        let (v, n) = f.parsed.root.size();
        values += v;
        nodes += n;
        bytes += f.bytes.len();
        for d in &f.parsed.diagnostics {
            by_problem.entry(d.problem).or_default().push(format!("{}:{} {:?}", f.path, d.line, d.text));
        }
        // Independent of the parser: in a file with balanced braces and no
        // stray close, every open brace is one node.
        let text = String::from_utf8_lossy(&f.bytes);
        let (open, close) = braces(&text);
        let unbalanced = f
            .parsed
            .diagnostics
            .iter()
            .any(|d| matches!(d.problem, Problem::CloseAtTopLevel | Problem::Unclosed | Problem::TooDeep));
        if !unbalanced {
            assert_eq!(open, close, "{}", f.path);
            assert_eq!(n, open, "{}: {n} nodes from {open} open braces", f.path);
        }
        // And every line with an `=` outside a comment is one value, unless
        // a brace on the same line splits it.
        let assignments = text
            .split(['\n', '\r'])
            .map(|l| l.split("//").next().unwrap_or(""))
            .filter(|l| l.contains('=') && !l.contains(['{', '}']))
            .count();
        let braced = text
            .split(['\n', '\r'])
            .map(|l| l.split("//").next().unwrap_or(""))
            .filter(|l| l.contains('=') && l.contains(['{', '}']))
            .count();
        if !unbalanced {
            assert!(v >= assignments && v <= assignments + 4 * braced, "{}: {v} values from {assignments} assignment lines", f.path);
        }
    }

    println!("{} files, {} bytes: {} nodes, {} values", files.len(), bytes, nodes, values);
    for (problem, places) in &by_problem {
        println!("{problem:?}: {}", places.len());
        for p in places.iter().take(12) {
            println!("    {p}");
        }
    }
    // What stock's files are known to contain. A change here is a change in
    // the install, or in the parser.
    assert!(!by_problem.contains_key(&Problem::TooDeep));
    assert!(!by_problem.contains_key(&Problem::NotUtf8), "{:?}", by_problem.get(&Problem::NotUtf8));
}

#[test]
fn stock_parts_and_resources_are_where_the_part_loader_looks() {
    let Some(dir) = gamedata() else { return };
    let files = read_gamedata(&dir).expect("reading GameData");
    let mut parts = BTreeMap::new();
    let mut unnamed = Vec::new();
    let mut twice = Vec::new();
    let mut resources = 0;
    for f in &files {
        for n in &f.parsed.root.nodes {
            match n.name.as_str() {
                "PART" => match n.get("name") {
                    Some(name) => {
                        if parts.insert(name.replace('_', "."), (f.path.clone(), n)).is_some() {
                            twice.push(name.to_string());
                        }
                    }
                    None => unnamed.push(f.path.clone()),
                },
                "RESOURCE_DEFINITION" => resources += 1,
                _ => {}
            }
        }
    }
    println!("{} parts, {} resource definitions; PART nodes without a name: {unnamed:?}", parts.len(), resources);
    assert!(unnamed.is_empty());
    assert!(files.iter().all(|f| !f.path.contains("zDeprecated")), "KSP does not load zDeprecated");
    // The only names defined more than once in what KSP loads are its
    // kerbals, which each expansion defines again (and which KSP builds
    // itself, whatever the files say).
    assert!(twice.iter().all(|n| n.starts_with("kerbalEVA")), "{twice:?}");
    assert!(parts.len() > 250, "{}", parts.len());
    assert!(resources >= 10);

    // Spot checks against values read off the files by hand.
    let (path, tank) = &parts["fuelTank"];
    assert_eq!(path, "Squad/Parts/FuelTank/Size1_Tanks/fuelTankT400.cfg");
    assert_eq!(tank.number("mass"), Some(0.25));
    assert_eq!(tank.get("title"), Some("#autoLOC_500532"));
    assert_eq!(tank.get("node_stack_bottom"), Some("0.0, -0.9125, 0.0, 0.0, -1.0, 0.0"));
    let amounts: Vec<(&str, f64)> =
        tank.nodes_named("RESOURCE").map(|r| (r.get("name").unwrap(), r.number("maxAmount").unwrap())).collect();
    assert_eq!(amounts, vec![("LiquidFuel", 180.0), ("Oxidizer", 220.0)]);

    let (_, engine) = &parts["liquidEngine3.v2"];
    let module = engine.nodes_named("MODULE").find(|m| m.get("name") == Some("ModuleEngines")).unwrap();
    assert_eq!(module.number("maxThrust"), Some(60.0));
    assert_eq!(module.node("atmosphereCurve").unwrap().get_all("key").collect::<Vec<_>>(), vec!["0 345", "1 85", "3 0.001"]);
    assert_eq!(module.nodes_named("PROPELLANT").count(), 2);

    // Every part has a mass that is a number, except the ones KSP builds
    // itself; and every attach node line is at least six numbers, which is
    // what the part loader requires.
    let massless: Vec<&String> = parts.iter().filter(|(_, (_, node))| node.number("mass").is_none()).map(|(name, _)| name).collect();
    println!("parts with no mass: {massless:?}");
    assert!(massless.iter().all(|n| n.starts_with("kerbalEVA") || *n == "flag"), "{massless:?}");
    for (name, (_, node)) in &parts {
        for (key, value) in &node.values {
            if key.starts_with("node_") {
                let fields = ksp_cfg::numbers(value);
                assert!(fields.as_ref().is_some_and(|f| f.len() >= 6), "{name}: {key} = {value}");
            }
        }
    }
}
