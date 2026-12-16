//! The tables of `tools/stock-census/README.md`, by name.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::gen::{self, Level};
use crate::matrix::{self, Class, EXISTS, ITEMS, MILESTONES, ROWS};
use crate::model::{Census, Module, Variants};
use crate::{milestone_label, Entry};

fn examples(names: &[&str], n: usize) -> String {
    let mut s = names.iter().take(n).map(|x| format!("`{x}`")).collect::<Vec<_>>().join(", ");
    if names.len() > n {
        s.push_str(", …");
    }
    s
}

fn ticks(ids: &[&str]) -> String {
    ids.iter().map(|x| format!("`{x}`")).collect::<Vec<_>>().join(", ")
}

/// An item with everything it cannot be built without.
fn closure(id: &'static str, into: &mut BTreeSet<&'static str>) {
    if into.insert(id) {
        for dep in matrix::item(id).needs {
            closure(dep, into);
        }
    }
}

fn weight(size: &str) -> f64 {
    match size {
        "S" => 1.0,
        "M" => 3.0,
        "L" => 9.0,
        _ => 0.0,
    }
}

/// `designed`: the stock parts with a Nova definition; `removed`: the ones
/// the old design removed from the game.
pub fn tables(census: &Census, entries: &[Entry], designed: &BTreeSet<String>, removed: &BTreeSet<String>) -> BTreeMap<&'static str, String> {
    let mut t: BTreeMap<&'static str, String> = BTreeMap::new();
    let player: Vec<&Entry> = entries.iter().filter(|e| !e.part.hidden).collect();
    let hidden: Vec<&Entry> = entries.iter().filter(|e| e.part.hidden).collect();
    let exists: BTreeSet<&str> = EXISTS.iter().copied().collect();

    // ---- summary ---------------------------------------------------------
    let mut s = String::new();
    let count = |level: Level| player.iter().filter(|e| e.level == level).count();
    let _ = writeln!(s, "| | Count |\n|---|---:|");
    let _ = writeln!(s, "| `.cfg` files read | {} |", census.files);
    let _ = writeln!(s, "| Parts KSP loads (distinct names) | {} |", entries.len());
    let _ = writeln!(s, "| … offered to the player (a category, not `TechHidden`) | {} |", player.len());
    let _ = writeln!(s, "| … not offered (kerbals, flag, asteroid, comet, parts hidden from the tech tree) | {} |", hidden.len());
    let _ = writeln!(s, "| Distinct stock modules named by those parts | {} |", ROWS.len());
    let _ = writeln!(s, "| Player parts with no `MODULE` at all | {} |", player.iter().filter(|e| e.part.modules.is_empty()).count());
    let _ = writeln!(s, "| Stock parts with a designed Nova definition (`data/Parts/Stock`; §1.1) | {} |", designed.len());
    let _ = writeln!(s, "| *Analysis only:* player parts whose every blocking stock behaviour the server already has | {} |", player.iter().filter(|e| e.works_with(&exists)).count());
    let _ = writeln!(s, "| *Analysis only:* player parts whose stock config the generator can restate *completely* in the simulated subset of the schema | {} |", count(Level::Complete));
    let _ = writeln!(s, "| *Analysis only:* … *functionally* (losses listed in the draft) | {} |", count(Level::Functional));
    let _ = writeln!(s, "| *Analysis only:* … not restatable | {} |", count(Level::None));
    t.insert("summary", s);

    // ---- categories ------------------------------------------------------
    let mut s = String::new();
    let expansions = ["Squad", "MakingHistory", "Serenity"];
    let which = |e: &Entry| expansions.iter().position(|x| *x == e.part.expansion).unwrap_or(0);
    let mut cats: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    for e in &player {
        cats.entry(e.part.category.as_str()).or_default()[which(e)] += 1;
    }
    let _ = writeln!(s, "| Category | Squad | Making History | Breaking Ground (`Serenity`) | Total |\n|---|---:|---:|---:|---:|");
    let mut total = [0; 3];
    for (cat, n) in &cats {
        let _ = writeln!(s, "| {cat} | {} | {} | {} | {} |", n[0], n[1], n[2], n.iter().sum::<usize>());
        for i in 0..3 {
            total[i] += n[i];
        }
    }
    let _ = writeln!(s, "| **Player parts** | {} | {} | {} | **{}** |", total[0], total[1], total[2], total.iter().sum::<usize>());
    let mut h = [0; 3];
    for e in &hidden {
        h[which(e)] += 1;
    }
    let _ = writeln!(s, "| Not offered | {} | {} | {} | {} |", h[0], h[1], h[2], h.iter().sum::<usize>());
    let _ = writeln!(s, "\nNot offered: {}.", examples(&hidden.iter().map(|e| e.part.name.as_str()).collect::<Vec<_>>(), 99));
    if !census.repeated.is_empty() {
        let mut repeated = census.repeated.clone();
        repeated.sort();
        repeated.dedup();
        let _ = writeln!(s, "\nNames defined in more than one file (the first is kept): {}.", repeated.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", "));
    }
    t.insert("categories", s);

    // ---- modules -----------------------------------------------------------
    let mut users: BTreeMap<&str, (Vec<&str>, usize)> = BTreeMap::new();
    for e in entries {
        for m in &e.part.modules {
            let u = users.entry(m.name.as_str()).or_default();
            u.1 += 1;
            if u.0.last() != Some(&e.part.name.as_str()) {
                u.0.push(&e.part.name);
            }
        }
    }
    for (class, name) in [
        (Class::Sim, "modules-sim"),
        (Class::Ksp, "modules-ksp"),
        (Class::Keep, "modules-keep"),
        (Class::Drop, "modules-drop"),
        (Class::Owner, "modules-owner"),
    ] {
        let mut s = String::new();
        let _ = writeln!(s, "| Stock module | Parts | Uses | Work item | Size | Representative parts | What it is, and what happens to it |\n|---|---:|---:|---|:-:|---|---|");
        let mut rows: Vec<&matrix::Row> = ROWS.iter().filter(|r| r.class == class).collect();
        rows.sort_by_key(|r| std::cmp::Reverse(users.get(r.module).map_or(0, |u| u.0.len())));
        for r in rows {
            let (parts, uses) = users.get(r.module).cloned().unwrap_or_default();
            let _ = writeln!(s, "| `{}` | {} | {} | `{}` | {} | {} | {} |", r.module, parts.len(), uses, r.item, matrix::item(r.item).size, examples(&parts, 3), r.note);
        }
        t.insert(name, s);
    }
    let mut s = String::new();
    let _ = writeln!(s, "| Classification | Modules | Parts carrying at least one |\n|---|---:|---:|");
    for class in [Class::Sim, Class::Ksp, Class::Keep, Class::Drop, Class::Owner] {
        let modules: Vec<&str> = ROWS.iter().filter(|r| r.class == class).map(|r| r.module).collect();
        let parts = entries.iter().filter(|e| e.part.modules.iter().any(|m| modules.contains(&m.name.as_str()))).count();
        let _ = writeln!(s, "| {} | {} | {} |", class.label(), modules.len(), parts);
    }
    let unclassified: Vec<&str> = users.keys().filter(|m| matrix::row(m).is_none()).copied().collect();
    let unused: Vec<&str> = ROWS.iter().filter(|r| !users.contains_key(r.module)).map(|r| r.module).collect();
    let none = |list: &[&str]| if list.is_empty() { "none".to_string() } else { list.join(", ") };
    let _ = writeln!(s, "\nModules in the configs with no row: {}. Rows no config uses: {}.", none(&unclassified), none(&unused));
    t.insert("modules-classes", s);

    // ---- items ---------------------------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Work item | What | Size | Why that size | Needs | Parts blocked on it | Parts touched |\n|---|---|:-:|---|---|---:|---:|");
    for item in ITEMS {
        let blocked = player.iter().filter(|e| e.needs.iter().any(|n| n.item == item.id && n.blocking)).count();
        let touched = player.iter().filter(|e| e.needs.iter().any(|n| n.item == item.id)).count();
        let _ = writeln!(s, "| `{}` | {} | {} | {} | {} | {} | {} |", item.id, item.title, item.size, item.why, ticks(item.needs), blocked, touched);
    }
    t.insert("items", s);

    // ---- resources -------------------------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Stock resource | Parts holding it | Capacity, all parts (units) | Parts where it does not start full | Parts burning it (engines, RCS) | t per unit | Stock `volume` (L per unit) | kg/L at stock's volume | kg/L if a unit is a litre | Flow mode | Transfer |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---|---|");
    for r in &census.resources {
        let capacity: f64 = player.iter().flat_map(|e| e.part.resources.iter()).filter(|x| x.name == r.name).map(|x| x.max_amount).sum();
        let partial = player.iter().filter(|e| e.part.resources.iter().any(|x| x.name == r.name && x.amount != x.max_amount)).count();
        let burns = |m: &Module| {
            let listed = m.node.nodes_named("PROPELLANT").any(|p| p.get("name") == Some(r.name.as_str()));
            let single = m.node.nodes_named("PROPELLANT").count() == 0 && m.get("resourceName") == Some(r.name.as_str());
            (gen::is_engine(m) || m.name == "ModuleRCSFX") && (listed || single)
        };
        let burners = player.iter().filter(|e| e.part.modules.iter().any(burns)).count();
        let _ = writeln!(
            s,
            "| `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            r.name,
            player.iter().filter(|e| e.part.resources.iter().any(|x| x.name == r.name)).count(),
            gen::num(capacity),
            partial,
            burners,
            gen::num(r.density),
            r.volume.map_or("–".into(), gen::num),
            r.volume.map_or("–".into(), |v| gen::num(r.density * 1000.0 / v)),
            gen::num(r.density * 1000.0),
            r.flow_mode,
            r.transfer
        );
    }
    let _ = writeln!(s, "\nPlayer parts only; the kerbal parts hold `EVA Propellant`.");
    t.insert("resources", s);

    // ---- co-occurrence -----------------------------------------------------------
    let mut s = String::new();
    let cooc = |s: &mut String, title: &str, anchor: &dyn Fn(&Entry) -> bool, with: &[&str]| {
        let set: Vec<&&Entry> = player.iter().filter(|e| anchor(e)).collect();
        let _ = writeln!(s, "**{title}: {} parts.** Of those, with:\n\n| Module | Parts |\n|---|---:|", set.len());
        for m in with {
            let n = set.iter().filter(|e| e.part.has(m)).count();
            if n > 0 {
                let _ = writeln!(s, "| `{m}` | {n} |");
            }
        }
        let _ = writeln!(s);
    };
    let has_engine = |e: &Entry| e.part.modules.iter().any(gen::is_engine);
    cooc(&mut s, "Parts with an engine module", &has_engine, &[
        "ModuleGimbal", "ModuleAlternator", "FXModuleAnimateThrottle", "ModuleSurfaceFX", "ModuleJettison", "MultiModeEngine", "ModuleAnimateHeat",
        "ModuleAnimateGeneric", "ModuleResourceIntake", "ModulePartVariants", "ModuleCommand", "ModuleRoboticServoRotor", "ModuleCoreHeat", "ModuleTestSubject",
        "FXModuleLookAtConstraint", "ModuleColorChanger", "ModuleCargoPart",
    ]);
    let engines: Vec<&&Entry> = player.iter().filter(|e| has_engine(e)).collect();
    let fuel = |e: &Entry, name: &str| e.part.modules.iter().any(|m| gen::is_engine(m) && m.node.nodes_named("PROPELLANT").any(|p| p.get("name") == Some(name)));
    let n = |f: &dyn Fn(&Entry) -> bool| engines.iter().filter(|e| f(e)).count();
    let _ = writeln!(
        s,
        "Engine parts by what they burn: LiquidFuel + Oxidizer {}; LiquidFuel + IntakeAir {}; SolidFuel {}; MonoPropellant {}; XenonGas + ElectricCharge {}; LiquidFuel alone {}. Carrying their own propellant as a `RESOURCE`: {}. With more than one engine module: {}. Gimbal and alternator: {}; gimbal only: {}; alternator only: {}; neither: {}.\n",
        n(&|e| fuel(e, "LiquidFuel") && fuel(e, "Oxidizer")),
        n(&|e| fuel(e, "IntakeAir")),
        n(&|e| fuel(e, "SolidFuel")),
        n(&|e| fuel(e, "MonoPropellant")),
        n(&|e| fuel(e, "XenonGas")),
        n(&|e| fuel(e, "LiquidFuel") && !fuel(e, "Oxidizer") && !fuel(e, "IntakeAir")),
        n(&|e| e.part.resources.iter().any(|r| r.name != "ElectricCharge")),
        n(&|e| e.part.modules.iter().filter(|m| gen::is_engine(m)).count() > 1),
        n(&|e| e.part.has("ModuleGimbal") && e.part.has("ModuleAlternator")),
        n(&|e| e.part.has("ModuleGimbal") && !e.part.has("ModuleAlternator")),
        n(&|e| !e.part.has("ModuleGimbal") && e.part.has("ModuleAlternator")),
        n(&|e| !e.part.has("ModuleGimbal") && !e.part.has("ModuleAlternator")),
    );
    let crewed = |e: &Entry| e.part.modules.iter().any(|m| m.name == "ModuleCommand" && m.number("minimumCrew").unwrap_or(1.0) > 0.0);
    let probe = |e: &Entry| e.part.has("ModuleCommand") && !crewed(e);
    let with = [
        "ModuleReactionWheel", "ModuleSAS", "ModuleScienceContainer", "ModuleScienceExperiment", "ModuleDataTransmitter", "ModuleRCSFX",
        "ModuleKerbNetAccess", "ModuleProbeControlPoint", "ModuleInventoryPart", "ModuleLiftingSurface", "ModuleConductionMultiplier", "ModuleColorChanger",
        "ModuleAnimateGeneric", "ModuleLight", "ModuleDockingNode", "ModuleEngines", "ModuleEnginesFX", "ModuleDecouple", "ModulePartVariants", "FlagDecal",
        "ModuleDeployableSolarPanel", "ModuleCargoPart",
    ];
    cooc(&mut s, "Crewed command parts (`ModuleCommand`, `minimumCrew` > 0)", &crewed, &with);
    cooc(&mut s, "Uncrewed command parts (`ModuleCommand`, `minimumCrew` = 0)", &probe, &with);
    let p = |f: &dyn Fn(&Entry) -> bool| player.iter().filter(|e| f(e)).count();
    let holds = |e: &Entry, name: &str| e.part.resources.iter().any(|r| r.name == name);
    let _ = writeln!(
        s,
        "Command parts holding ElectricCharge: {} of {}; holding MonoPropellant: {}. Parts with `CrewCapacity` > 0: {} ({} of them with no `ModuleCommand`); with an `INTERNAL` (IVA): {}.\n",
        p(&|e| e.part.has("ModuleCommand") && holds(e, "ElectricCharge")),
        p(&|e| e.part.has("ModuleCommand")),
        p(&|e| e.part.has("ModuleCommand") && holds(e, "MonoPropellant")),
        p(&|e| e.part.crew > 0),
        p(&|e| e.part.crew > 0 && !e.part.has("ModuleCommand")),
        p(&|e| e.part.internal),
    );
    cooc(&mut s, "Parts with `ModuleDecouple` or `ModuleAnchoredDecoupler`", &|e| e.part.has("ModuleDecouple") || e.part.has("ModuleAnchoredDecoupler"), &[
        "ModuleToggleCrossfeed", "ModuleAblator", "ModuleJettison", "ModuleDynamicNodes", "ModulePartVariants", "ModuleEngines", "ModuleEnginesFX", "ModuleDockingNode", "ModuleLiftingSurface",
    ]);
    cooc(&mut s, "Parts with `ModuleWheelBase`", &|e| e.part.has("ModuleWheelBase"), &[
        "ModuleWheelSuspension", "ModuleWheelDamage", "ModuleWheelDeployment", "ModuleWheelBrakes", "ModuleWheelSteering", "ModuleWheelMotor",
        "ModuleWheelMotorSteering", "ModuleWheelLock", "ModuleWheelBogey", "ModuleStatusLight", "ModuleLight", "FXModuleLookAtConstraint", "FXModuleConstrainPosition",
    ]);
    cooc(&mut s, "Parts with `ModuleDataTransmitter`", &|e| e.part.has("ModuleDataTransmitter"), &["ModuleDeployableAntenna", "ModuleCommand", "ModuleGroundCommsPart", "ModuleAnimateGeneric"]);
    cooc(&mut s, "Parts with `ModuleAnimateGeneric`", &|e| e.part.has("ModuleAnimateGeneric"), &[
        "ModuleCargoBay", "ModuleScienceExperiment", "ModuleCommand", "ModuleEngines", "ModuleEnginesFX", "ModuleResourceIntake", "ModuleDockingNode", "ModuleAblator", "ModuleColorChanger",
        "ModuleLight", "ModuleDataTransmitter", "ModuleResourceScanner", "ModuleSAS",
    ]);
    cooc(&mut s, "Parts with `ModuleLiftingSurface`", &|e| e.part.has("ModuleLiftingSurface"), &[
        "ModuleControlSurface", "ModuleCommand", "ModuleAblator", "ModuleResourceIntake", "ModuleCargoBay", "ModuleEngines", "ModuleEnginesFX",
    ]);
    t.insert("cooccurrence", s);

    // ---- nodes, variants, physics --------------------------------------------------
    let mut s = String::new();
    let mut sources: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for e in &player {
        sources.entry(e.part.nodes_source()).or_default().push(&e.part.name);
    }
    let _ = writeln!(s, "| Attach nodes come from | Parts | For example |\n|---|---:|---|");
    for (source, parts) in &sources {
        let _ = writeln!(s, "| {source} | {} | {} |", parts.len(), examples(parts, 4));
    }
    let v: Vec<&&Entry> = player.iter().filter(|e| e.part.variants.is_some()).collect();
    let vs = |f: &dyn Fn(&Variants) -> bool| v.iter().filter(|e| f(e.part.variants.as_ref().expect("filtered"))).count();
    let _ = writeln!(s, "\n`cfg`: `node_stack_*` / `node_attach` values. `model`: `NODE {{ transform = … }}`, placed from the model. `module`: a variant with `NODES`, `ModuleDynamicNodes`, or a fairing's interstage nodes.\n");
    let _ = writeln!(
        s,
        "Variants: {} player parts have `ModulePartVariants`; in {} a variant changes mass, in {} cost, in {} it moves attach nodes, in {} it switches model objects; {} change textures only.\n",
        v.len(),
        vs(&|x| x.change_mass > 0),
        vs(&|x| x.change_cost > 0),
        vs(&|x| x.move_nodes > 0),
        vs(&|x| x.switch_objects > 0),
        vs(&|x| x.change_mass == 0 && x.move_nodes == 0 && x.switch_objects == 0 && x.change_cost == 0)
    );
    let cached = player.iter().filter(|e| e.part.drag_cube_cached == Some(true)).count();
    let known = player.iter().any(|e| e.part.drag_cube_cached.is_some());
    let _ = writeln!(
        s,
        "Physics: {} player parts are `PhysicsSignificance = 1` (no rigid body; mass goes to the parent). {} set `fuelCrossFeed = False`. Drag cubes: {} give one in the config; {}.",
        p(&|e| e.part.physicsless),
        p(&|e| !e.part.cross_feed),
        p(&|e| e.part.drag_cube_in_cfg),
        if known { format!("{cached} of {} have one cached in this install's `PartDatabase.cfg`", player.len()) } else { "no `PartDatabase.cfg` was found beside GameData".to_string() }
    );
    t.insert("nodes", s);

    // ---- schema-gap counts -----------------------------------------------------------
    let mut s = String::new();
    let all_modules = || player.iter().flat_map(|e| e.part.modules.iter());
    let named = |name: &'static str| all_modules().filter(move |m| m.name == name);
    let engine_modules: Vec<&Module> = all_modules().filter(|m| gen::is_engine(m)).collect();
    let em = |f: &dyn Fn(&Module) -> bool| engine_modules.iter().filter(|m| f(m)).count();
    let _ = writeln!(s, "| Fact of the stock configs the schema cannot state | Count |\n|---|---:|");
    let mut line = |what: &str, n: usize| {
        let _ = writeln!(s, "| {what} | {n} |");
    };
    line("Engine modules on player parts", engine_modules.len());
    line("… whose `atmosphereCurve` gives a different Isp at 1 atm", em(&|m| gen::sea_level_isp(m).is_some()));
    line("… with a velocity curve (`velCurve`) or density curve (`atmCurve`)", em(&|m| m.node.node("velCurve").is_some() || m.node.node("atmCurve").is_some()));
    line("… with `throttleLocked` (solid boosters)", em(&|m| m.flag("throttleLocked")));
    line("… with `allowShutdown = False`", em(&|m| m.get("allowShutdown").is_some_and(|v| v.eq_ignore_ascii_case("false"))));
    line("… with a thrust curve against propellant left", em(&|m| m.node.node("thrustCurve").is_some() || m.flag("useThrustCurve")));
    line("… with `minThrust` > 0", em(&|m| m.number("minThrust").unwrap_or(0.0) > 0.0));
    line("… with spool-up (`useEngineResponseTime`)", em(&|m| m.flag("useEngineResponseTime")));
    line("… burning ElectricCharge or IntakeAir", em(&|m| m.node.nodes_named("PROPELLANT").any(|p| matches!(p.get("name"), Some("ElectricCharge" | "IntakeAir")))));
    line("… with a thrust transform not named `thrustTransform`", em(&|m| m.get("thrustVectorTransformName").is_some_and(|n| n != "thrustTransform")));
    line("Parts with more than one engine module", p(&|e| e.part.modules.iter().filter(|m| gen::is_engine(m)).count() > 1));
    line("Gimbal modules", named("ModuleGimbal").count());
    line("… with per-axis ranges (`gimbalRangeXP` …)", named("ModuleGimbal").filter(|m| m.node.values.iter().any(|(k, _)| k.starts_with("gimbalRangeX") || k.starts_with("gimbalRangeY"))).count());
    line("Parts with two gimbal modules", p(&|e| e.part.modules_named("ModuleGimbal").count() > 1));
    line("Alternators", named("ModuleAlternator").count());
    line("RCS modules", named("ModuleRCSFX").count());
    line("Reaction wheels", named("ModuleReactionWheel").count());
    line("Parts with `CrewCapacity` > 0", p(&|e| e.part.crew > 0));
    line("Parts whose variants change mass", vs(&|x| x.change_mass > 0));
    line("Parts whose variants move attach nodes", vs(&|x| x.move_nodes > 0));
    line("Parts with a resource that does not start full", p(&|e| e.part.resources.iter().any(|r| r.amount != r.max_amount)));
    line("Parts holding a resource that cannot be pumped (SolidFuel, Ablator)", p(&|e| holds(e, "SolidFuel") || holds(e, "Ablator")));
    line("Decouplers with `isOmniDecoupler`", named("ModuleDecouple").filter(|m| m.flag("isOmniDecoupler")).count());
    line("Decouplers whose `explosiveNodeID` is not `top`", all_modules().filter(|m| (m.name == "ModuleDecouple" || m.name == "ModuleAnchoredDecoupler") && m.get("explosiveNodeID").is_some_and(|n| n != "top")).count());
    line("Solar panels that unfold or track", named("ModuleDeployableSolarPanel").filter(|m| !matrix::fixed_panel(m)).count());
    line("Solar panels `[solar]` covers (fixed, no animation)", named("ModuleDeployableSolarPanel").filter(|m| matrix::fixed_panel(m)).count());
    line("Parts with `TechRequired`, `entryCost` and `cost` (career)", p(&|e| !e.part.tech.is_empty()));
    t.insert("schema", s);

    // ---- module-index references (a hazard for keeping stock modules) ----------------
    let mut s = String::new();
    let mut refs: BTreeMap<(String, String), BTreeSet<&str>> = BTreeMap::new();
    for e in &player {
        for m in &e.part.modules {
            for (k, v) in &m.node.values {
                if k.to_ascii_lowercase().ends_with("moduleindex") && v.trim() != "-1" {
                    refs.entry((m.name.clone(), k.clone())).or_default().insert(&e.part.name);
                }
            }
        }
    }
    let _ = writeln!(s, "| Module | Field | Parts | For example |\n|---|---|---:|---|");
    for ((module, field), parts) in &refs {
        let names: Vec<&str> = parts.iter().copied().collect();
        let _ = writeln!(s, "| `{module}` | `{field}` | {} | {} |", parts.len(), examples(&names, 3));
    }
    t.insert("indices", s);

    // ---- milestones ------------------------------------------------------------------------
    let mut s = String::new();
    let player_designed = player.iter().filter(|e| designed.contains(&e.part.name)).count();
    let _ = writeln!(s, "| After | Adds | Parts whose stock behaviour is covered (\"work\") | … complete | … of the {player_designed} with a Nova design: work | … complete | Newly working | Newly working, by category |\n|---|---|---:|---:|---:|---:|---:|---|");
    let mut before: BTreeSet<&str> = BTreeSet::new();
    for (i, m) in MILESTONES.iter().enumerate() {
        let built = matrix::built_through(i);
        let working: Vec<&&Entry> = player.iter().filter(|e| e.works_with(&built)).collect();
        let complete = player.iter().filter(|e| e.complete_with(&built)).count();
        let mut by_cat: BTreeMap<&str, usize> = BTreeMap::new();
        let mut new = 0;
        for e in &working {
            if !before.contains(e.part.name.as_str()) {
                *by_cat.entry(e.part.category.as_str()).or_default() += 1;
                new += 1;
            }
        }
        before = working.iter().map(|e| e.part.name.as_str()).collect();
        let _ = writeln!(
            s,
            "| **{}** {} | {} | {} | {} | {} | {} | {} | {} |",
            m.id,
            m.title,
            if i == 0 { "(exists)".to_string() } else { ticks(m.items) },
            working.len(),
            complete,
            working.iter().filter(|e| designed.contains(&e.part.name)).count(),
            player.iter().filter(|e| designed.contains(&e.part.name) && e.complete_with(&built)).count(),
            new,
            by_cat.iter().map(|(c, n)| format!("{c} {n}")).collect::<Vec<_>>().join(", ")
        );
    }
    let never: Vec<&str> = player.iter().filter(|e| e.functional_at.is_none()).map(|e| e.part.name.as_str()).collect();
    let _ = writeln!(
        s,
        "\nOf {} player parts. \"Works\": every need that would leave the part unable to do its job is built. \"Complete\": every need is built, looks and secondary functions included. Never working: {}.",
        player.len(),
        if never.is_empty() { "none".into() } else { examples(&never, 20) }
    );
    let _ = writeln!(s, "\nThe milestones count stock behaviour the server would have to cover, part by part. They are not a count of Nova parts: a part is a Nova part only once it has a design (§1.1). The two middle columns are the parts that have one: how many of them the milestone leaves with nothing of stock's blocking behaviour missing, and with nothing of stock's missing at all.");
    t.insert("milestones", s);

    // ---- greedy ordering ---------------------------------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Step | Build (with what it needs) | Sizes | Newly working | Working |\n|---:|---|---|---:|---:|");
    let mut built: BTreeSet<&'static str> = EXISTS.iter().copied().collect();
    let count_with = |b: &BTreeSet<&'static str>| {
        let b2: BTreeSet<&str> = b.iter().copied().collect();
        player.iter().filter(|e| e.works_with(&b2)).count()
    };
    let mut step = 0;
    loop {
        let now = count_with(&built);
        // The next move is an item with its prerequisites, or (where no
        // single item frees a part) everything one part needs.
        let mut candidates: Vec<BTreeSet<&'static str>> = Vec::new();
        for item in ITEMS.iter().filter(|i| !built.contains(i.id) && i.id != matrix::RETIRED) {
            let mut add = BTreeSet::new();
            closure(item.id, &mut add);
            candidates.push(add);
        }
        for e in &player {
            if e.needs.iter().any(|n| n.blocking && n.item == matrix::RETIRED) {
                continue;
            }
            let mut add = BTreeSet::new();
            for n in e.needs.iter().filter(|n| n.blocking) {
                closure(n.item, &mut add);
            }
            candidates.push(add);
        }
        let mut best: Option<(f64, usize, BTreeSet<&'static str>)> = None;
        for add in candidates {
            let new: BTreeSet<&'static str> = add.difference(&built).copied().collect();
            if new.is_empty() {
                continue;
            }
            let cost: f64 = new.iter().map(|i| weight(matrix::item(i).size)).sum();
            let mut after = built.clone();
            after.extend(new.iter().copied());
            let gain = count_with(&after) - now;
            if gain == 0 {
                continue;
            }
            let score = gain as f64 / cost.max(0.5);
            if best.as_ref().map_or(true, |b| score > b.0) {
                best = Some((score, gain, new));
            }
        }
        let Some((_, gain, new)) = best else { break };
        step += 1;
        built.extend(new.iter().copied());
        let ids: Vec<&str> = new.iter().copied().collect();
        let _ = writeln!(s, "| {step} | {} | {} | {gain} | {} |", ticks(&ids), ids.iter().map(|i| matrix::item(i).size).collect::<Vec<_>>().join(" "), now + gain);
    }
    let _ = writeln!(s, "\nGreedy by parts newly working per unit of size (S = 1, M = 3, L = 9), each item taken with whatever it needs. It counts parts, not gameplay.");
    t.insert("greedy", s);

    // ---- generator -------------------------------------------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Category | Complete | Functional | Not written | Total |\n|---|---:|---:|---:|---:|");
    let mut by: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
    for e in &player {
        by.entry(e.part.category.as_str()).or_default()[e.level as usize] += 1;
    }
    let mut total = [0usize; 3];
    for (cat, n) in &by {
        let _ = writeln!(s, "| {cat} | {} | {} | {} | {} |", n[0], n[1], n[2], n.iter().sum::<usize>());
        for i in 0..3 {
            total[i] += n[i];
        }
    }
    let _ = writeln!(s, "| **All** | **{}** | **{}** | **{}** | **{}** |", total[0], total[1], total[2], total.iter().sum::<usize>());
    let kinds = |list: &[&&Entry]| {
        let c = |f: &dyn Fn(&gen::Draft) -> bool| list.iter().filter(|e| f(&e.draft)).count();
        format!(
            "dry mass only {}; with tanks {}; battery {}; engine {}; decoupler {}; command {}; generator {}; solar {}; fuel cell {}",
            c(&|d| d.tanks.is_empty() && d.battery_j.is_none() && d.engine.is_none() && d.decoupler_ns.is_none() && !d.command && d.generator_w.is_none() && d.solar_w.is_none() && d.fuel_cell.is_none()),
            c(&|d| !d.tanks.is_empty()),
            c(&|d| d.battery_j.is_some()),
            c(&|d| d.engine.is_some()),
            c(&|d| d.decoupler_ns.is_some()),
            c(&|d| d.command),
            c(&|d| d.generator_w.is_some()),
            c(&|d| d.solar_w.is_some()),
            c(&|d| d.fuel_cell.is_some()),
        )
    };
    let complete: Vec<&&Entry> = player.iter().filter(|e| e.level == Level::Complete).collect();
    let functional: Vec<&&Entry> = player.iter().filter(|e| e.level == Level::Functional).collect();
    let _ = writeln!(s, "\nComplete ({}): {}.\n", complete.len(), kinds(&complete));
    let _ = writeln!(s, "Functional ({}): {}.\n", functional.len(), kinds(&functional));
    let mut lost: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &functional {
        for n in e.needs.iter().filter(|n| !EXISTS.contains(&n.item) && n.item != "defs" && n.from != "ModuleCargoPart") {
            *lost.entry(n.item).or_default() += 1;
        }
    }
    let mut lost: Vec<(&str, usize)> = lost.into_iter().collect();
    lost.sort_by_key(|x| std::cmp::Reverse(x.1));
    let _ = writeln!(s, "What the functional ones lose, by work item: {}.\n", lost.iter().map(|(i, n)| format!("`{i}` {n}")).collect::<Vec<_>>().join(", "));
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    for e in player.iter().filter(|e| e.level == Level::None) {
        let mut reasons: Vec<String> = e.needs.iter().filter(|n| n.blocking && !EXISTS.contains(&n.item) && n.item != "defs").map(|n| format!("`{}`", n.item)).collect();
        if reasons.is_empty() {
            reasons = e.draft.gaps.iter().map(|g| if g.contains("starts at") { "schema: a resource that does not start full".to_string() } else { format!("schema: {g}") }).collect();
            reasons.dedup();
        }
        for r in reasons {
            *why.entry(r).or_default() += 1;
        }
    }
    let mut why: Vec<(String, usize)> = why.into_iter().collect();
    why.sort_by_key(|x| std::cmp::Reverse(x.1));
    let _ = writeln!(s, "Why the rest are not written (a part can have several reasons): {}.\n", why.iter().map(|(i, n)| format!("{i} {n}")).collect::<Vec<_>>().join(", "));
    let names = |list: &[&&Entry]| list.iter().map(|e| format!("`{}`", e.part.name)).collect::<Vec<_>>().join(", ");
    let _ = writeln!(s, "<details><summary>The {} complete ones</summary>\n\n{}\n\n</details>\n", complete.len(), names(&complete));
    let _ = writeln!(s, "<details><summary>The {} functional ones</summary>\n\n{}\n\n</details>", functional.len(), names(&functional));
    t.insert("generator", s);


    // ---- every part -----------------------------------------------------------------------------------
    let mut s = String::new();
    let _ = writeln!(s, "| Part | Title | Category | From | Mass t | Nova design | Needs, to work | Also, to be complete | Works | Complete | Restatable |\n|---|---|---|---|---:|:-:|---|---|:-:|:-:|:-:|");
    for e in entries {
        let list = |blocking: bool| e.needs.iter().filter(|n| n.blocking == blocking && !EXISTS.contains(&n.item)).map(|n| n.item).collect::<Vec<_>>().join(" ");
        let _ = writeln!(
            s,
            "| `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            e.part.name,
            e.part.title.replace('|', "/"),
            if e.part.hidden { "(not offered)" } else { e.part.category.as_str() },
            match e.part.expansion.as_str() {
                "MakingHistory" => "MH",
                "Serenity" => "BG",
                _ => "",
            },
            e.part.mass_t.map_or("–".into(), gen::num),
            if designed.contains(&e.part.name) {
                "**yes**"
            } else if removed.contains(&e.part.name) {
                "removed"
            } else {
                ""
            },
            list(true),
            list(false),
            milestone_label(e.functional_at),
            milestone_label(e.complete_at),
            match e.level {
                Level::Complete => "complete",
                Level::Functional => "functional",
                Level::None => "",
            }
        );
    }
    t.insert("parts", s);
    t
}
