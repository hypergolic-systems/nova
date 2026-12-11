//! The editor with Nova.Client (docs/architecture.md §9), in the real game.
//!
//! A craft is put together in stock's editor, by stock's own editor code
//! (the mod's test hooks stand in for the mouse and nothing else:
//! `mod/Nova.Client/EditorHooks.cs`), and what is asserted is Nova's side
//! of it: the document on the server follows the editor, parts carry the
//! server's ids, staging is the server's, the launch button launches the
//! document, and the vessel that results flies.
//!
//! These run on the install with the whole of stock and every definition
//! Nova ships (`just harness-nova-editor`): the parts list is only
//! interesting where there are parts Nova has no definition for.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use nova_proto::topics as tp;
use nova_scripted_client::TopicProbe;
use serde_json::{json, Value};

use crate::nova::{command_ok, f, new_game, nova, ready, server_log_lines, server_log_problems, set_throttle, status, topics, vessel, wait_status, wait_vessels};
use crate::scenario::{Ctx, Scenario};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "nova-editor",
        about: "a craft is built in stock's editor from stock parts, with a symmetric pair: the server's document follows every change (ids, held parts, deletion), stages it, launches it from stock's launch button, it flies through its stages, and a revert to the editor gives the craft back",
        run: editor,
    },
    Scenario {
        name: "nova-editor-parts",
        about: "a wider sample of the stock parts Nova defines (pods, legs, panels, docking ports, parts with no physics of their own) is built into craft in the editor, launched and left to stand: what each side then holds",
        run: parts,
    },
];

/// A part of stock's that Nova has no definition for.
const UNDEFINED_PART: &str = "parachuteSingle";

fn state(ctx: &mut Ctx) -> Result<Value> {
    nova(ctx, "editor", json!({}))
}

/// Wait until the document is in line with the editor: nothing changed
/// since the last report, and that report has been answered.
fn synced(ctx: &mut Ctx) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        ctx.ksp.check_alive()?;
        let e = state(ctx)?;
        if e["synced"] == true {
            if e["refusal"] != "" {
                bail!("the server refused a structure report: {}", e["refusal"]);
            }
            return Ok(e);
        }
        if Instant::now() > deadline {
            bail!("the editor did not come in line with the server: {e}");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn ui(ctx: &mut Ctx) -> Result<TopicProbe> {
    topics(ctx, &[(tp::TopicKind::EditorCraft, 0)])
}

/// The document as the topic channel has it, once the editor is in line.
fn document(ctx: &mut Ctx) -> Result<tp::EditorCraft> {
    synced(ctx)?;
    ui(ctx)?.editor_craft.ok_or_else(|| anyhow!("the server has no craft document open"))
}

fn editor_parts(e: &Value) -> Vec<Value> {
    e["parts"].as_array().cloned().unwrap_or_default()
}

fn id_of(p: &Value) -> u32 {
    f(&p["id"]) as u32
}

/// The space centre, then stock's way into the editor; an empty editor and
/// an empty document.
fn enter_editor(ctx: &mut Ctx) -> Result<()> {
    ctx.call("scene", json!({"name": "SPACECENTER"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    wait_status(ctx, "the space centre's desired world", 30, |s| s["desired_applied"] == true && s["server_scene"] == "SceneSpaceCenter")?;
    nova(ctx, "stock_editor", json!({}))?;
    ctx.wait(&["scene==EDITOR", "transitioning==false"], 180)?;
    wait_status(ctx, "the editor's desired world", 30, |s| s["desired_applied"] == true && s["server_scene"] == "SceneEditor")?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while state(ctx)?["started"] != true {
        if Instant::now() > deadline {
            bail!("the editor did not start");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    synced(ctx)?;
    Ok(())
}

/// Take a part from the parts list. Returns its server id: the root's, or
/// the held part's.
fn pick(ctx: &mut Ctx, part: &str) -> Result<u32> {
    nova(ctx, "editor_pick", json!({"part": part}))?;
    let e = synced(ctx)?;
    let held = f(&e["held"]) as u32;
    let id = if held != 0 { held } else { editor_parts(&e).first().map(id_of).unwrap_or(0) };
    if id == 0 {
        bail!("{part} was picked and has no server id: {e}");
    }
    Ok(id)
}

/// Take a part and click it onto `parent`. Returns the server ids of the
/// part and of the symmetry counterparts stock made with it.
fn add(ctx: &mut Ctx, part: &str, parent: u32, how: Value) -> Result<Vec<u32>> {
    let id = pick(ctx, part)?;
    let mut args = how;
    args["parent"] = json!(parent);
    nova(ctx, "editor_attach", args)?;
    let e = synced(ctx)?;
    let parts = editor_parts(&e);
    let placed = parts.iter().find(|p| id_of(p) == id).ok_or_else(|| anyhow!("{part} is not in the editor after it was attached: {e}"))?;
    if placed["loose"] == true || f(&placed["parent"]) as u32 != parent {
        bail!("{part} was not attached to part {parent}: {placed}");
    }
    let mut ids = vec![id];
    ids.extend(placed["symmetry"].as_array().into_iter().flatten().map(|s| f(s) as u32));
    if ids.contains(&0) {
        bail!("a symmetry counterpart of {part} has no server id: {e}");
    }
    Ok(ids)
}

fn stack(node: &str) -> Value {
    json!({"node": node, "child_node": "top"})
}

fn surface(angle: f64, height: f64, symmetry: u32) -> Value {
    json!({"surface": true, "angle": angle, "height": height, "symmetry": symmetry})
}

/// The editor and the document hold the same craft: the same ids, each
/// written into KSP's own id field, the same tree.
fn check_same(ctx: &mut Ctx, what: &str) -> Result<(Value, tp::EditorCraft)> {
    let doc = document(ctx)?;
    let e = state(ctx)?;
    let parts = editor_parts(&e);
    let craft: Vec<&Value> = parts.iter().filter(|p| p["loose"] != true).collect();
    let tree: Vec<(u32, u32, String)> = craft.iter().map(|p| (id_of(p), f(&p["parent"]) as u32, p["name"].as_str().unwrap_or("").to_string())).collect();
    let served: Vec<(u32, u32, String)> = doc.parts.iter().map(|p| (p.id, p.parent, p.name.clone())).collect();
    let ids: BTreeSet<u32> = parts.iter().map(id_of).collect();
    ctx.check(
        tree == served && ids.len() == parts.len() && !ids.contains(&0) && parts.iter().all(|p| p["persistent_id"] == p["id"]),
        format!("{what}: the document is the editor's craft, part for part ({} parts), and every part's persistentId is the server's id", served.len()),
    )?;
    ctx.check(
        doc.loose_parts as usize == parts.len() - craft.len() && f(&e["ship_parts_destroyed"]) == 0.0 && f(&e["ship_parts"]) as usize == craft.len(),
        format!("{what}: {} part(s) loose on both sides, and stock's ship holds the craft's parts and nothing destroyed", doc.loose_parts),
    )?;
    Ok((e, doc))
}

fn firing_order(doc: &tp::EditorCraft) -> Vec<Vec<u32>> {
    doc.stages.iter().map(|s| s.parts.clone()).collect()
}

/// The parts of a document by id: what is the same however stock orders a
/// part's children (a part attached again is its parent's last child).
fn by_id(doc: &tp::EditorCraft) -> Vec<tp::CraftPart> {
    let mut parts = doc.parts.clone();
    parts.sort_by_key(|p| p.id);
    parts
}

fn sorted(mut v: Vec<u32>) -> Vec<u32> {
    v.sort_unstable();
    v
}

/// Stock's launch button, and the flight scene with the craft under
/// physics. Returns the vessel's id.
fn launch(ctx: &mut Ctx) -> Result<u32> {
    synced(ctx)?;
    let before = f(&status(ctx)?["commands"]["launch"]["id"]);
    nova(ctx, "editor_launch", json!({}))?;
    let s = wait_status(ctx, "the server's answer to the launch", 30, |s| {
        let c = &s["commands"]["launch"];
        c["done"] == true && f(&c["id"]) != before
    })?;
    let result = &s["commands"]["launch"];
    if result["ok"] != true {
        bail!("the launch was refused: {result}");
    }
    let id = f(&result["vessel"]) as u32;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
    wait_status(ctx, "the flight scene's desired world", 30, |s| s["desired_applied"] == true)?;
    wait_vessels(ctx, "the craft under physics with the server's masses", 60, |v| vessel(v, id).is_ok_and(|x| x["packed"] == false && x["server_mass"].is_number()))?;
    Ok(id)
}

/// Errors the driver saw that are not the null graphics device's.
fn errors_since(ctx: &mut Ctx, since: &Value) -> Result<Vec<String>> {
    let log = ctx.call("log", json!({"since": since, "limit": 200}))?;
    Ok(log["entries"]
        .as_array()
        .map(|a| a.iter().map(|e| e["message"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string()).collect::<Vec<_>>())
        .unwrap_or_default())
}

fn finish(ctx: &mut Ctx, log_from: usize, warnings_before: f64) -> Result<()> {
    crate::nova::finish(ctx, log_from, warnings_before)
}

// ---- nova-editor -------------------------------------------------------------

fn editor(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let s = ready(ctx)?;
    let warnings = f(&s["warnings"]);
    let simulated: BTreeSet<String> = s["simulated_parts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    new_game(ctx)?;
    let mut absent = topics(ctx, &[(tp::TopicKind::EditorCraft, 0)])?;
    ctx.check(absent.editor_craft.is_none(), "before the editor is entered the server has no craft document")?;
    enter_editor(ctx)?;
    absent.sync()?;
    ctx.check(absent.editor_craft.as_ref().is_some_and(|d| d.parts.is_empty() && d.root == 0 && !d.launchable), "entering the editor opens an empty document, which a UI already subscribed is sent")?;
    drop(absent);

    ctx.step("what the editor shows: only parts Nova defines, and not stock's staging stack");
    let listed: BTreeSet<String> = nova(ctx, "editor_part_list", json!({}))?.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let reported = nova(ctx, "reported_parts", json!({}))?;
    let loaded = reported.as_array().map_or(0, Vec::len);
    let undefined_exists = reported.as_array().is_some_and(|a| a.iter().any(|p| p == UNDEFINED_PART || p["name"] == UNDEFINED_PART));
    let strangers: Vec<&String> = listed.difference(&simulated).collect();
    ctx.check(strangers.is_empty() && listed.len() > 100, format!("the parts list offers {} parts, every one of them a part Nova has a definition for ({strangers:?})", listed.len()))?;
    ctx.check(undefined_exists && !listed.contains(UNDEFINED_PART), format!("{UNDEFINED_PART}, which KSP loaded ({loaded} parts in all) and Nova does not define, is not offered"))?;
    let unlisted: Vec<&String> = simulated.difference(&listed).collect();
    ctx.metric("editor_parts_listed", listed.len());
    ctx.metric("editor_defined_parts_not_listed", format!("{unlisted:?}"));
    let e = state(ctx)?;
    ctx.check(e["stock_staging_shown"] == false, "stock's staging stack is not shown")?;

    ctx.step("build: a pod, a tank and an engine, stacked");
    let errors_from = ctx.driver.status()?["log"]["seq"].clone();
    let pod = pick(ctx, "mk1pod.v2")?;
    let (_, doc) = check_same(ctx, "the root part")?;
    ctx.check(doc.root == pod && doc.launchable, "the pod is the document's root, and a craft of one part can be launched")?;
    // A part taken from the list is held before it is attached: it has the
    // server's id already, and is not yet part of the craft.
    let tank = pick(ctx, "fuelTank")?;
    let (e, doc) = check_same(ctx, "a part held")?;
    ctx.check(doc.parts.len() == 1 && doc.loose_parts == 1 && f(&e["held"]) as u32 == tank, "the held tank has an id and is not part of the craft")?;
    nova(ctx, "editor_attach", json!({"parent": pod, "node": "bottom", "child_node": "top"}))?;
    let (e, doc) = check_same(ctx, "the tank attached")?;
    ctx.check(doc.parts.len() == 2 && doc.parts[1].id == tank && doc.parts[1].parent == pod && f(&e["held"]) == 0.0, "attached, it is the part it was when held: the same id")?;
    ctx.check(
        doc.parts[1].tanks_uninitialised && doc.parts[1].tanks.is_empty() && doc.notices.len() == 1 && doc.launchable,
        format!("no engine draws from the tank yet: it has nothing in it, and the document says it would launch empty ({:?})", doc.notices),
    )?;
    let engine = add(ctx, "liquidEngine2.v2", tank, stack("bottom"))?[0];
    let (_, doc) = check_same(ctx, "the engine attached")?;
    ctx.check(firing_order(&doc) == vec![vec![engine]], "the engine was staged by the server as it was attached: one stage, holding it")?;
    let loaded: Vec<(String, f64)> = doc.parts[1].tanks.iter().map(|t| (t.resource.clone(), t.capacity)).collect();
    let burns: Vec<(String, f64)> = doc.parts[2].propellants.iter().map(|p| (p.resource.clone(), p.fraction * doc.parts[1].tank_volume)).collect();
    ctx.check(
        !doc.parts[1].tanks_uninitialised && !loaded.is_empty() && loaded.iter().zip(&burns).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-6) && doc.notices.is_empty(),
        format!("connecting the engine loaded the tank with what it burns, in its proportions ({loaded:?})"),
    )?;

    ctx.step("a symmetric pair of decouplers, and a booster on each");
    let decouplers = add(ctx, "radialDecoupler", tank, surface(0.0, 0.0, 2))?;
    ctx.check(decouplers.len() == 2, "stock placed two decouplers in one click")?;
    let boosters = add(ctx, "solidBooster.v2", decouplers[0], json!({"surface": true, "away": true, "symmetry": 2}))?;
    ctx.check(boosters.len() == 2, "and a booster on each of them")?;
    let (e, doc) = check_same(ctx, "the boosters attached")?;
    let part = |id: u32| doc.parts.iter().find(|p| p.id == id).cloned().unwrap_or_default();
    ctx.check(
        part(decouplers[0]).symmetry == vec![decouplers[1]] && part(decouplers[1]).symmetry == vec![decouplers[0]] && part(boosters[0]).symmetry == vec![boosters[1]],
        "the document knows each pair as a symmetry group",
    )?;
    ctx.check(part(boosters[0]).parent == decouplers[0] && part(boosters[1]).parent == decouplers[1], "each booster is on its own decoupler")?;
    let order = firing_order(&doc);
    ctx.check(
        order.len() == 3 && sorted(order[0].clone()) == sorted(boosters.clone()) && sorted(order[1].clone()) == sorted(decouplers.clone()) && order[2] == vec![engine],
        format!("the server's default firing order: both boosters, both decouplers, the engine ({order:?})"),
    )?;
    ctx.check(e["stock_stages"] == 0 || e["stock_staging_shown"] == false, "none of it through stock's staging")?;

    ctx.step("parts with no physics of their own: a battery pack and a pair of solar panels on the tank");
    let battery = add(ctx, "batteryPack", tank, surface(90.0, 0.5, 1))?[0];
    let panels = add(ctx, "solarPanels5", tank, surface(90.0, -0.3, 2))?;
    let (_, built) = check_same(ctx, "the craft built")?;
    ctx.check(built.parts.len() == 10 && panels.len() == 2, "ten parts")?;
    ctx.check(firing_order(&built) == order, "parts that are not staged change nothing in the order")?;

    ctx.step("pull the engine off and hold it; put it back");
    let stage_ids: Vec<u32> = built.stages.iter().map(|s| s.id).collect();
    nova(ctx, "editor_detach", json!({"part": engine}))?;
    let (e, held) = check_same(ctx, "the engine held")?;
    ctx.check(f(&e["held"]) as u32 == engine && held.parts.len() == 9 && held.loose_parts == 1, "the engine is held: it keeps its id and is not part of the craft")?;
    ctx.check(
        held.stages.iter().map(|s| s.id).collect::<Vec<_>>() == stage_ids && held.stages[2].parts.is_empty(),
        "its stage keeps its place in the order, empty while the engine is off the craft",
    )?;
    nova(ctx, "editor_attach", json!({"parent": tank, "node": "bottom", "child_node": "top"}))?;
    let (_, back) = check_same(ctx, "the engine back")?;
    ctx.check(by_id(&back) == by_id(&built) && back.stages == built.stages && back.root == built.root, "attached again, the document is what it was: every part's id, parent, stage and symmetry, and the stages")?;

    ctx.step("put a part down unattached, pick it up, delete it");
    let spare = pick(ctx, "batteryPack")?;
    nova(ctx, "editor_drop", json!({}))?;
    let (e, doc) = check_same(ctx, "a part put down")?;
    ctx.check(f(&e["held"]) == 0.0 && doc.loose_parts == 1 && doc.parts.len() == 10, "the part lying loose in the editor is in the document, not in the craft")?;
    nova(ctx, "editor_detach", json!({"part": spare}))?;
    let (e, _) = check_same(ctx, "picked up again")?;
    ctx.check(f(&e["held"]) as u32 == spare, "picked up again it is the same part")?;
    nova(ctx, "editor_delete", json!({}))?;
    let (e, doc) = check_same(ctx, "the part deleted")?;
    ctx.check(doc.loose_parts == 0 && editor_parts(&e).iter().all(|p| id_of(p) != spare), "deleted, it is gone from the editor and from the document")?;
    // And a part of the craft: delete the battery pack, add another.
    nova(ctx, "editor_detach", json!({"part": battery}))?;
    synced(ctx)?;
    nova(ctx, "editor_delete", json!({}))?;
    let (_, doc) = check_same(ctx, "a part of the craft deleted")?;
    ctx.check(doc.parts.len() == 9 && doc.parts.iter().all(|p| p.id != battery), "the battery pack is deleted from the craft")?;
    let battery2 = add(ctx, "batteryPack", tank, surface(90.0, 0.5, 1))?[0];
    ctx.check(battery2 != battery && battery2 != spare, "the one put in its place is a new part with a new id")?;

    ctx.step("staging is the server's: the UI's commands reorder it");
    let (_, doc) = check_same(ctx, "before staging")?;
    let mut probe = ui(ctx)?;
    let booster_stage = doc.stages[0].id;
    let (result, _) = probe.command(tp::command::Op::SetPartStage(tp::SetPartStage { parts: vec![engine], to: Some(tp::set_part_stage::To::Stage(booster_stage)) }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, "SetPartStage: the engine into the boosters' stage")?;
    let staged = probe.editor_craft.clone().unwrap_or_default();
    let first = sorted(staged.stages[0].parts.clone());
    ctx.check(staged.stages.len() == 2 && first == sorted(vec![boosters[0], boosters[1], engine]), format!("two stages: boosters and engine together, then the decouplers ({:?})", firing_order(&staged)))?;
    drop(probe);
    let e = state(ctx)?;
    ctx.check(e["synced"] == true && f(&e["reports"]) > 0.0, "the editor was not asked to do anything for it")?;
    let editor_errors = errors_since(ctx, &errors_from)?;
    ctx.check(editor_errors.is_empty(), format!("stock's editor logged no error through all of it ({editor_errors:?})"))?;

    ctx.step("stock's launch button launches the document");
    let reports = f(&state(ctx)?["reports"]);
    let id = launch(ctx)?;
    let vessels = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&vessels, id)?.clone();
    let flown = v["parts"].as_array().cloned().unwrap_or_default();
    let names: Vec<&str> = flown.iter().map(|p| p["name"].as_str().unwrap_or("")).collect();
    let expected: Vec<&str> = staged.parts.iter().map(|p| p.name.as_str()).collect();
    ctx.check(names == expected, format!("the vessel on the pad is the document's craft, part for part ({} parts)", names.len()))?;
    let document_ids: BTreeSet<u32> = staged.parts.iter().map(|p| p.id).collect();
    let flown_ids: Vec<u32> = flown.iter().map(|p| f(&p["id"]) as u32).collect();
    ctx.check(flown_ids.iter().all(|p| !document_ids.contains(p)), "its parts are new parts: the document keeps its own ids")?;
    ctx.check(flown.iter().all(|p| p["modules"] == json!(["NovaPartModule"]) && p["resources"] == 0 && p["state"] != "ACTIVE"), "every part has the Nova module and nothing of stock's")?;
    let (mass, server_mass) = (f(&v["mass"]), f(&v["server_mass"]));
    ctx.check((mass - server_mass).abs() < 0.5 && mass > 7000.0, format!("KSP's mass is the server's ({mass:.1} kg, {server_mass:.1} kg)"))?;
    ctx.check(v["situation"] == "PRELAUNCH" && f(&v["tilt_deg"]) < 2.0 && v["controllable"] == true, format!("standing on the pad, upright, controllable (tilt {:.2} deg, altitude {:.1} m)", f(&v["tilt_deg"]), f(&v["altitude"])))?;
    ctx.metric("editor_launch_reports", reports);
    let saves = ctx.ksp.ksp_dir.join("saves").join("Nova").join("Ships");
    let craft_files = std::fs::read_dir(saves.join("VAB")).map(|d| d.count()).unwrap_or(0);
    ctx.check(craft_files == 0, "stock wrote no craft file: the craft is the server's")?;

    ctx.step("it flies as the document was staged");
    let index = |part: u32| staged.parts.iter().position(|p| p.id == part).unwrap_or(usize::MAX);
    let flown_id = |part: u32| flown_ids.get(index(part)).copied().unwrap_or(0);
    let thrust_of = |v: &Value, part: u32| v["parts"].as_array().and_then(|a| a.iter().find(|p| f(&p["id"]) as u32 == part)).map_or(0.0, |p| f(&p["applied_thrust"]));
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let up = wait_vessels(ctx, "lift-off", 30, |v| vessel(v, id).is_ok_and(|x| x["situation"] == "FLYING" && f(&x["applied_thrust"]) > 0.0))?;
    let v = vessel(&up, id)?;
    ctx.check(
        thrust_of(v, flown_id(engine)) > 0.0 && thrust_of(v, flown_id(boosters[0])) > 0.0 && thrust_of(v, flown_id(boosters[1])) > 0.0,
        format!("the first stage is what the document says: both boosters and the engine burn ({:.0} N in all)", f(&v["applied_thrust"])),
    )?;
    // A solid motor does not hear the throttle: shut, the liquid engine
    // stops and both boosters burn on.
    set_throttle(ctx, 0.0)?;
    let anywhere = |v: &Value, part: u32| -> f64 {
        v["vessels"].as_array().into_iter().flatten().flat_map(|x| x["parts"].as_array().cloned().unwrap_or_default()).find(|p| f(&p["id"]) as u32 == part).map_or(0.0, |p| f(&p["applied_thrust"]))
    };
    let (engine_flown, boosters_flown) = (flown_id(engine), [flown_id(boosters[0]), flown_id(boosters[1])]);
    let shut = wait_vessels(ctx, "the liquid engine to stop with the throttle shut", 30, |v| anywhere(v, engine_flown) == 0.0)?;
    ctx.check(
        boosters_flown.iter().all(|b| anywhere(&shut, *b) > 0.0),
        format!("with the throttle shut the liquid engine makes no thrust and both solid boosters burn at {:.0} N each", anywhere(&shut, boosters_flown[0])),
    )?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let apart = wait_vessels(ctx, "both boosters to leave", 30, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 3 && a.iter().all(|x| x["exists"] == true && x["server_mass"].is_number())))?;
    // Dropped, they are vessels of their own with propellant left, and
    // they go on burning it.
    let dropped_ids: Vec<u32> = apart["vessels"].as_array().into_iter().flatten().filter(|x| x["id"] != id).map(|x| f(&x["id"]) as u32).collect();
    let mut tanks = topics(ctx, &dropped_ids.iter().map(|v| (tp::TopicKind::VesselTanks, *v)).collect::<Vec<_>>())?;
    let after = wait_vessels(ctx, "the dropped boosters to be burning as vessels of their own", 30, |v| boosters_flown.iter().all(|b| anywhere(v, *b) > 0.0))?;
    tanks.sync()?;
    // A level is a ramp from the UT it was last anchored at (here the
    // ignition): what is left now is read off it at KSP's UT.
    let now = f(&ctx.driver.status()?["ut"]);
    let grain: Vec<(f64, f64, f64)> = dropped_ids
        .iter()
        .flat_map(|v| boosters_flown.iter().filter_map(|b| tanks.slice(*v, *b, 0).cloned()).collect::<Vec<_>>())
        .map(|t| { let a = t.amount.unwrap_or_default(); ((a.value + a.rate * (now - a.ut)).round(), a.rate, t.capacity) })
        .collect();
    ctx.check(
        grain.len() == 2 && grain.iter().all(|(left, rate, capacity)| *left > 0.0 && *left < *capacity && *rate < 0.0),
        format!("each dropped booster still has propellant and is burning it at full ({:.0} N applied; litres left, litres per second, capacity: {grain:?})", anywhere(&after, boosters_flown[0])),
    )?;
    drop(tanks);
    let core = vessel(&apart, id)?;
    ctx.check(core["parts"].as_array().map_or(0, Vec::len) == 6, "the second stage drops both: the vessel flown keeps its six parts")?;
    let dropped: Vec<Vec<String>> = apart["vessels"]
        .as_array()
        .map(|a| a.iter().filter(|x| x["id"] != id).map(|x| x["parts"].as_array().map(|p| p.iter().map(|p| p["name"].as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()).collect())
        .unwrap_or_default();
    ctx.check(dropped.len() == 2 && dropped.iter().all(|d| d == &["radialDecoupler".to_string(), "solidBooster.v2".to_string()]), "each piece is a decoupler with its booster")?;
    let s = status(ctx)?;
    ctx.check(s["event_failures"] == 0, "the server accepted every event")?;

    ctx.step("revert to the editor: the craft, the document and the ids are back");
    let epoch = f(&s["epoch"]);
    nova(ctx, "stock_revert_to_editor", json!({}))?;
    wait_status(ctx, "the editor's world on a new timeline", 60, |s| f(&s["epoch"]) > epoch && s["server_scene"] == "SceneEditor")?;
    ctx.wait(&["scene==EDITOR", "transitioning==false"], 180)?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while state(ctx)?["started"] != true {
        if Instant::now() > deadline {
            bail!("the editor did not start after the revert");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let (_, reverted) = check_same(ctx, "after the revert")?;
    ctx.check(by_id(&reverted) == by_id(&staged) && reverted.stages == staged.stages && reverted.root == staged.root, "the document is the one that was launched: the same parts under the same ids, the same staging")?;
    let v = nova(ctx, "vessels", json!({}))?;
    ctx.check(v["vessels"].as_array().is_some_and(Vec::is_empty), "and no vessel is left in the world")?;

    ctx.step("change it and launch again");
    let extra = add(ctx, "solarPanels5", tank, surface(0.0, 0.6, 1))?[0];
    // (It may be an id a part of the reverted flight had: a revert rewinds
    // the id counters with everything else, docs/topic-protocol.md §5.1.)
    ctx.check(!document_ids.contains(&extra), "a part added now has an id no part of the document has")?;
    let id = launch(ctx)?;
    let vessels = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&vessels, id)?;
    ctx.check(v["parts"].as_array().map_or(0, Vec::len) == 11 && v["situation"] == "PRELAUNCH", "the changed craft is on the pad, eleven parts")?;

    finish(ctx, log_from, warnings)
}

// ---- nova-editor-parts ---------------------------------------------------------

/// How one part of a sample craft is attached.
enum How {
    Root,
    /// On the part at this index, its node to the new part's `top`.
    Stack(usize, &'static str),
    /// As `Stack`, by the new part's own node of this name.
    StackBy(usize, &'static str, &'static str),
    /// On the surface of the part at this index: angle round it, height
    /// along it, how many (radial symmetry).
    Surface(usize, f64, f64, u32),
}

struct Sample {
    name: &'static str,
    parts: &'static [(&'static str, How)],
    /// The engines that must burn when the first stage fires, with no
    /// loadout touched by anyone: those a tank was loaded for.
    burns: &'static [&'static str],
    /// The tanks no engine draws from: they stand on the pad empty, and
    /// the document says so.
    empty: &'static [&'static str],
}

use How::{Root, Stack, StackBy, Surface};

const SAMPLES: &[Sample] = &[
    Sample {
        name: "lander",
        parts: &[
            ("mk2LanderCabin.v2", Root),
            ("dockingPort2", StackBy(0, "top", "bottom")),
            ("fuelTankSmall", Stack(0, "bottom")),
            ("liquidEngine3.v2", Stack(2, "bottom")),
            ("landingLeg1", Surface(2, 0.0, 0.0, 3)),
            ("solarPanels5", Surface(2, 60.0, 0.3, 2)),
            ("batteryPack", Surface(2, 60.0, -0.3, 1)),
            ("longAntenna", Surface(0, 30.0, 0.0, 1)),
            ("sensorThermometer", Surface(0, 200.0, 0.0, 1)),
            ("RCSBlock.v2", Surface(2, 45.0, 0.0, 4)),
            ("GooExperiment", Surface(0, 120.0, 0.0, 2)),
            ("spotLight1.v2", Surface(0, 270.0, 0.0, 1)),
        ],
        burns: &["liquidEngine3.v2"],
        empty: &[],
    },
    Sample {
        name: "station",
        parts: &[
            ("cupola", Root),
            ("dockingPortLarge", StackBy(0, "top", "bottom")),
            ("asasmodule1-2", Stack(0, "bottom")),
            ("Rockomax8BW", Stack(2, "bottom")),
            ("batteryBankLarge", Stack(3, "bottom")),
            ("largeSolarPanel", Surface(3, 0.0, 0.0, 2)),
            ("foldingRadSmall", Surface(3, 90.0, 0.0, 2)),
            ("rtg", Surface(3, 45.0, 0.0, 1)),
            ("FuelCell", Surface(3, 135.0, 0.0, 1)),
            ("HighGainAntenna5.v2", Surface(0, 60.0, 0.0, 1)),
            ("RelayAntenna5", Surface(3, 225.0, 0.0, 1)),
            ("ksp.r.largeBatteryPack", Surface(3, 315.0, 0.0, 1)),
            ("linearRcs", Surface(3, 20.0, 0.3, 4)),
            ("radPanelSm", Surface(3, 70.0, -0.3, 2)),
        ],
        burns: &[],
        empty: &["Rockomax8BW"],
    },
    Sample {
        name: "pods",
        parts: &[
            ("mk1-3pod", Root),
            ("dockingPort3", StackBy(0, "top", "bottom")),
            ("probeStackLarge", Stack(0, "bottom")),
            ("RCSTank1-2", Stack(2, "bottom")),
            ("Rockomax16.BW", Stack(3, "bottom")),
            ("liquidEngine2-2.v2", Stack(4, "bottom")),
            ("landingLeg1-2", Surface(4, 0.0, -0.5, 3)),
            ("solarPanels4", Surface(4, 60.0, 0.3, 2)),
            ("solarPanelOX10L", Surface(4, 150.0, 0.3, 2)),
            ("dockingPort1", Surface(4, 100.0, 0.0, 1)),
            ("commDish", Surface(3, 20.0, 0.0, 1)),
            ("SurfAntenna", Surface(3, 200.0, 0.0, 1)),
            ("mediumDishAntenna", Surface(3, 110.0, 0.0, 1)),
            ("radialRCSTank", Surface(4, 240.0, 0.0, 2)),
            ("vernierEngine", Surface(4, 30.0, -0.6, 2)),
        ],
        burns: &["liquidEngine2-2.v2"],
        empty: &[],
    },
    Sample {
        name: "probe",
        parts: &[
            ("probeCoreHex.v2", Root),
            ("batteryBank", Stack(0, "bottom")),
            ("xenonTank", Stack(1, "bottom")),
            ("ionEngine", Stack(2, "bottom")),
            ("miniLandingLeg", Surface(1, 0.0, 0.0, 3)),
            ("solarPanels2", Surface(1, 60.0, 0.0, 2)),
            ("RCSblock.01.small", Surface(1, 30.0, 0.0, 2)),
            ("RelayAntenna50", StackBy(0, "top", "bottom")),
            ("rcsTankRadialLong", Surface(2, 90.0, 0.0, 2)),
            ("smallRadialEngine.v2", Surface(1, 150.0, 0.0, 2)),
        ],
        burns: &[],
        empty: &[],
    },
    // Hypergolic engines on the side of a tank: nothing but the engines
    // says what the tank should hold.
    Sample {
        name: "hypergolic",
        parts: &[
            ("probeCoreOcto.v2", Root),
            ("fuelTankSmallFlat", Stack(0, "bottom")),
            ("smallRadialEngine.v2", Surface(1, 0.0, 0.0, 2)),
        ],
        burns: &["smallRadialEngine.v2"],
        empty: &[],
    },
];

fn parts(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    let mut flown: BTreeSet<&str> = BTreeSet::new();
    let mut findings: Vec<String> = Vec::new();

    for sample in SAMPLES {
        ctx.step(format!("{}: {} kinds of part, built in the editor", sample.name, sample.parts.len()));
        enter_editor(ctx)?;
        let errors_from = ctx.driver.status()?["log"]["seq"].clone();
        // The first of each group placed, for parents.
        let mut ids: Vec<u32> = Vec::new();
        let mut expected: BTreeMap<String, usize> = BTreeMap::new();
        for (name, how) in sample.parts {
            let placed = match how {
                Root => vec![pick(ctx, name)?],
                Stack(parent, node) => add(ctx, name, ids[*parent], stack(node))?,
                StackBy(parent, node, own) => add(ctx, name, ids[*parent], json!({"node": node, "child_node": own}))?,
                Surface(parent, angle, height, count) => {
                    let placed = add(ctx, name, ids[*parent], surface(*angle, *height, *count))?;
                    if placed.len() != *count as usize {
                        findings.push(format!("{}: {name} was placed {} time(s) with symmetry {count}", sample.name, placed.len()));
                    }
                    placed
                }
            };
            *expected.entry(name.to_string()).or_default() += placed.len();
            ids.push(placed[0]);
        }
        let (_, doc) = check_same(ctx, sample.name)?;
        let total: usize = expected.values().sum();
        ctx.check(doc.parts.len() == total && doc.launchable, format!("{}: the document holds the {total} parts and can be launched", sample.name))?;
        let unloaded: BTreeSet<&str> = doc.parts.iter().filter(|p| p.tanks_uninitialised).map(|p| p.name.as_str()).collect();
        ctx.check(
            unloaded == sample.empty.iter().copied().collect::<BTreeSet<&str>>() && doc.notices.is_empty() == sample.empty.is_empty(),
            format!("{}: every tank an engine draws from was loaded for it; left empty, and said to be: {unloaded:?} ({:?})", sample.name, doc.notices),
        )?;
        let editor_errors = errors_since(ctx, &errors_from)?;
        ctx.check(editor_errors.is_empty(), format!("{}: stock's editor logged no error building it ({editor_errors:?})", sample.name))?;

        let errors_from = ctx.driver.status()?["log"]["seq"].clone();
        let id = launch(ctx)?;
        let first = nova(ctx, "vessels", json!({}))?;
        let v0 = vessel(&first, id)?.clone();
        let on_pad = v0["parts"].as_array().cloned().unwrap_or_default();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for p in &on_pad {
            *counts.entry(p["name"].as_str().unwrap_or("").to_string()).or_default() += 1;
        }
        ctx.check(counts == expected, format!("{}: every part is in the vessel KSP holds ({} parts)", sample.name, on_pad.len()))?;
        let unclean: Vec<String> = on_pad.iter().filter(|p| p["modules"] != json!(["NovaPartModule"]) || p["resources"] != 0).map(|p| p["name"].to_string()).collect();
        ctx.check(unclean.is_empty(), format!("{}: each has the Nova module and nothing of stock's ({unclean:?})", sample.name))?;
        let (mass, server_mass) = (f(&v0["mass"]), f(&v0["server_mass"]));
        ctx.check((mass - server_mass).abs() < 0.5, format!("{}: KSP's mass is the server's ({mass:.1} kg, {server_mass:.1} kg)", sample.name))?;

        // Let it stand for five seconds of game time and look again.
        let t0 = f(&ctx.driver.status()?["ut"]);
        let deadline = Instant::now() + Duration::from_secs(60);
        while f(&ctx.driver.status()?["ut"]) < t0 + 5.0 {
            ctx.ksp.check_alive()?;
            if Instant::now() > deadline {
                bail!("{}: five seconds of game time did not pass", sample.name);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let later = nova(ctx, "vessels", json!({}))?;
        let all = later["vessels"].as_array().cloned().unwrap_or_default();
        let standing = all.iter().find(|x| x["id"] == id).cloned().unwrap_or(Value::Null);
        let left = standing["parts"].as_array().map_or(0, Vec::len);
        ctx.metric(
            &format!("sample_{}", sample.name),
            format!(
                "parts {left}/{total}, vessels {}, situation {}, tilt {:.1} deg, altitude {:.2} m (launched at {:.2} m), mass {mass:.0} kg, controllable {}",
                all.len(),
                standing["situation"],
                f(&standing["tilt_deg"]),
                f(&standing["altitude"]),
                f(&v0["altitude"]),
                standing["controllable"]
            ),
        );
        if all.len() != 1 || left != total {
            findings.push(format!("{}: after five seconds on the pad there are {} vessel(s) and the craft has {left} of its {total} parts", sample.name, all.len()));
        }
        if f(&standing["tilt_deg"]) > 5.0 {
            findings.push(format!("{}: it leans {:.1} degrees after five seconds on the pad", sample.name, f(&standing["tilt_deg"])));
        }
        if (f(&standing["altitude"]) - f(&v0["altitude"])).abs() > 1.0 {
            findings.push(format!("{}: it moved {:.2} m vertically standing on the pad", sample.name, f(&standing["altitude"]) - f(&v0["altitude"])));
        }
        if standing["controllable"] != true {
            findings.push(format!("{}: it is not controllable", sample.name));
        }
        let flight_errors = errors_since(ctx, &errors_from)?;
        for e in &flight_errors {
            findings.push(format!("{}: logged in flight: {e}", sample.name));
        }
        let s = status(ctx)?;
        ctx.check(s["event_failures"] == 0, format!("{}: the server accepted every event the mod sent", sample.name))?;
        // Both sides still agree on what exists.
        let server_parts: usize = all.iter().map(|x| x["server_parts"].as_array().map_or(0, Vec::len)).sum();
        let ksp_parts: usize = all.iter().map(|x| x["parts"].as_array().map_or(0, Vec::len)).sum();
        ctx.check(server_parts == ksp_parts, format!("{}: the server and KSP hold the same number of parts ({server_parts}, {ksp_parts})", sample.name))?;
        flown.extend(sample.parts.iter().map(|(name, _)| *name));

        // Fire its first stage at full throttle. Nobody has touched a
        // loadout: the engines a tank was loaded for must burn.
        set_throttle(ctx, 1.0)?;
        // A craft with nothing staged has nothing to fire.
        let staged = if doc.stages.is_empty() { json!({"status": "not asked: the craft has no stage"}) } else { crate::nova::command(ctx, "stage", "stage", json!({}))? };
        let t0 = f(&ctx.driver.status()?["ut"]);
        let deadline = Instant::now() + Duration::from_secs(60);
        while f(&ctx.driver.status()?["ut"]) < t0 + 2.0 && Instant::now() < deadline {
            ctx.ksp.check_alive()?;
            std::thread::sleep(Duration::from_millis(100));
        }
        let burning = nova(ctx, "vessels", json!({}))?;
        let engines: Vec<String> = burning["vessels"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|x| x["parts"].as_array().cloned().unwrap_or_default())
            .filter(|p| f(&p["thrust"]) > 0.0 || f(&p["applied_thrust"]) > 0.0)
            .map(|p| format!("{} {:.0} N", p["name"].as_str().unwrap_or(""), f(&p["applied_thrust"])))
            .collect();
        let applied: BTreeSet<String> = burning["vessels"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|x| x["parts"].as_array().cloned().unwrap_or_default())
            .filter(|p| f(&p["applied_thrust"]) > 0.0)
            .filter_map(|p| p["name"].as_str().map(str::to_string))
            .collect();
        let missing: Vec<&str> = sample.burns.iter().copied().filter(|name| !applied.contains(*name)).collect();
        ctx.check(missing.is_empty(), format!("{}: with no loadout edited, {:?} burn(s) ({engines:?}; not burning: {missing:?})", sample.name, sample.burns))?;
        let mut fleet = topics(ctx, &[(tp::TopicKind::Vessels, 0)])?;
        fleet.sync()?;
        let faults: Vec<String> = fleet.vessels.values().filter(|v| !v.fault.is_empty()).map(|v| v.fault.clone()).collect();
        let now = burning["vessels"].as_array().and_then(|a| a.iter().find(|x| x["id"] == id)).cloned().unwrap_or(Value::Null);
        ctx.metric(
            &format!("sample_{}_first_stage", sample.name),
            format!(
                "stage: {} {}; burning: {engines:?}; situation {}, {} vessel(s); simulation faults: {faults:?}",
                staged["status"].as_str().unwrap_or(""),
                staged["message"].as_str().unwrap_or(""),
                now["situation"],
                burning["vessels"].as_array().map_or(0, Vec::len)
            ),
        );
        for fault in faults {
            findings.push(format!("{}: the resource simulation stopped: {fault}", sample.name));
        }
        let stage_errors = errors_since(ctx, &errors_from)?;
        for e in stage_errors.iter().skip(flight_errors.len()) {
            findings.push(format!("{}: logged after staging: {e}", sample.name));
        }

        // Clear the pad for the next one.
        let epoch = f(&s["epoch"]);
        nova(ctx, "stock_revert_to_editor", json!({}))?;
        wait_status(ctx, "the editor after the revert", 60, |s| f(&s["epoch"]) > epoch && s["server_scene"] == "SceneEditor")?;
        ctx.wait(&["scene==EDITOR", "transitioning==false"], 180)?;
    }

    ctx.metric("sample_part_kinds_flown", flown.len());
    for (i, finding) in findings.iter().enumerate() {
        ctx.metric(&format!("finding_{}", i + 1), finding);
    }
    ctx.check(findings.is_empty(), format!("nothing broke: {} kinds of part stood on the pad in {} craft ({} finding(s): {findings:?})", flown.len(), SAMPLES.len(), findings.len()))?;
    let problems = server_log_problems(ctx, log_from)?;
    ctx.check(problems.is_empty(), format!("no WARN or ERROR in the server log ({problems:?})"))?;
    finish(ctx, log_from, warnings)
}
