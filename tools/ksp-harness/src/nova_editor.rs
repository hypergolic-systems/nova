//! The editor with Nova.Client (specs/architecture.md §9), in the real game.
//!
//! A craft is put together in stock's editor, by stock's own editor code
//! (the mod's test hooks stand in for the mouse and nothing else:
//! `plugins/Nova.Client/EditorHooks.cs`), and what is asserted is Nova's side
//! of it: the document on the server follows the editor, parts carry the
//! server's ids, staging is the server's, the launch button launches the
//! document, and the vessel that results flies.
//!
//! These run on the install with the whole of stock and every definition
//! Nova ships (`just scenario editor`): the parts list is only
//! interesting where there are parts Nova has no definition for.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use nova_proto::topics as tp;
use nova_scripted_client::TopicProbe;
use serde_json::{json, Value};

use crate::nova::{command_ok, f, new_game, nova, ready, sample_at, server_log_lines, server_log_problems, set_throttle, status, topics, vessel, wait_status, wait_vessels, DT};
use crate::scenario::{Ctx, Needs, Scenario};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "editor/build",
        about: "a craft is built in stock's editor from stock parts, with a symmetric pair: the server's document follows every change (ids, held parts, deletion), stages it, launches it from stock's launch button, it flies through its stages, and a revert to the editor gives the craft back",
        ..Scenario::ksp(Needs::EDITOR, editor)
    },
    Scenario {
        name: "editor/parts",
        about: "a wider sample of the stock parts Nova defines (pods, legs, panels, docking ports, parts with no physics of their own) is built into craft in the editor, launched and left to stand: what each side then holds",
        ..Scenario::ksp(Needs::EDITOR, parts)
    },
    Scenario {
        name: "editor/browser",
        about: "Nova's parts browser in place of stock's parts list: stock's list is hidden, and a pick and a throw-away sent on the UI's channel are carried out by stock's editor through the server: a picked part is held and attached into the document, a pick while a part is held throws it away and picks nothing up, the held part is thrown away on its own, and a part the catalogue lacks is refused",
        ..Scenario::ksp(Needs::EDITOR, browser)
    },
    Scenario {
        name: "editor/files",
        about: "craft files are the server's: a craft is built and configured, saved with stock's Save button, the editor emptied with New, the craft opened again and rebuilt in stock's editor from the server's document (tree, poses, symmetry, ids, staging, loadouts), worked on, launched, flown, and rebuilt again on a revert to the editor",
        ..Scenario::ksp(Needs::EDITOR, files)
    },
    Scenario {
        name: "editor/history",
        about: "undo and redo are the document's history on the server, behind stock's keys: a placement, a staging change (the editor is not rebuilt), the deletion of a configured part; a copied part has its source's configuration; the root, offset and rotate tools are followed and undone",
        ..Scenario::ksp(Needs::EDITOR, history)
    },
    Scenario {
        name: "editor/power",
        about: "electrical power in the game (specs/design/power.md): a craft with two retractable panels, one that does not retract, a fuel cell with hydrogen and oxygen and two radiators for its heat, a Z-100 and an OKTO is built and launched; the panels start folded, are extended and retracted from the UI's channel while KSP poses their animation from the server's ramp and they make power only once out; the OKTO's test load then drains the batteries under warp until the fuel cell starts at a fifth of their total and stops at four fifths",
        ..Scenario::ksp(Needs::EDITOR, power)
    },
    Scenario {
        name: "editor/preview",
        about: "the editor's previews (STAGE-29, POW-28): the slice craft built in the editor has a power budget and a delta-v and thrust-to-weight on each stage from the server; the same document placed in a high orbit (DevPlace) and flown there in vacuum, with SAS off, at full throttle, staged as each stage's tanks run dry, the delta-v KSP's own thrust and mass give each burning stage is the preview's within 1 %",
        ..Scenario::ksp(Needs::EDITOR, preview)
    },
    Scenario {
        name: "editor/loadout",
        about: "starting amounts, the craft's name and description, craft files renamed and deleted, the explosive node: a craft with its decoupler upside down and its tank a quarter full is renamed and described from the UI's channel (stock's fields follow), saved, its file renamed and deleted, opened again, launched at the mass the document gave, burnt to the predicted burn-out, and staged: the decoupler stays with the pod",
        ..Scenario::ksp(Needs::EDITOR, loadout)
    },
    Scenario {
        name: "editor/payload",
        about: "a launcher and its payload (the launch dialog's design): a payload craft on a Payload Adapter and a launcher with a Payload part are built and saved; the Payload is resized from the UI's channel and KSP redraws it from the server's shape; from the space centre the pad is Nova's, and the mission set up on LAUNCH_SETUP is launched: one vessel without the Payload or the adapter, which lifts off, drops the launcher at its decoupler and leaves the payload flying on its own engine",
        ..Scenario::ksp(Needs::EDITOR, payload)
    },
    Scenario {
        name: "editor/crew",
        about: "crew seats (docs/superpowers/specs/2026-12-16-crew-seats-design.md): a Mk1-3 pod on the slice stack has its seats titled Pilot, Engineer and Scientist in the editor; the Launch dialog's draft pre-fills Jebediah, Bill and Bob, the player puts Valentina in the pilot's seat and launches; KSP seats the three in the pod in seat order, VESSEL_CREW names Valentina at Flight Controls, the vessel's authority is the pilot's, the engine burns without the probe core's store spending a byte, and a revert to launch keeps everyone in their seat",
        ..Scenario::ksp(Needs::EDITOR, crew)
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

pub(crate) fn id_of(p: &Value) -> u32 {
    f(&p["id"]) as u32
}

/// The space centre, then stock's way into the editor; an empty editor and
/// an empty document.
pub(crate) fn enter_editor(ctx: &mut Ctx) -> Result<()> {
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
pub(crate) fn pick(ctx: &mut Ctx, part: &str) -> Result<u32> {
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
pub(crate) fn add(ctx: &mut Ctx, part: &str, parent: u32, how: Value) -> Result<Vec<u32>> {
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

pub(crate) fn surface(angle: f64, height: f64, symmetry: u32) -> Value {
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
pub(crate) fn launch(ctx: &mut Ctx) -> Result<u32> {
    launch_from(ctx, false)
}

/// The same from Nova's toolbar: the topic channel's EditorAction, which
/// the server passes on to KSP, whose launch button it presses.
fn launch_from(ctx: &mut Ctx, toolbar: bool) -> Result<u32> {
    synced(ctx)?;
    let before = f(&status(ctx)?["commands"]["launch"]["id"]);
    if toolbar {
        ui_command(ctx, editor_action(tp::EditorActionKind::Launch, 0), "the toolbar's launch is passed on")?;
    } else {
        nova(ctx, "editor_launch", json!({}))?;
    }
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
    wait_vessels(ctx, "the craft under physics with the server's masses", 60, |v| vessel(v, id).is_ok_and(|x| crate::nova::in_physics(x) && x["server_mass"].is_number()))?;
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

// ---- editor/build -------------------------------------------------------------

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
        doc.parts[1].tanks_uninitialised && doc.parts[1].tanks.is_empty() && doc.parts[1].tank_engines.is_empty() && doc.launchable,
        "no engine draws from the tank yet: it has nothing in it, and the craft can still be launched",
    )?;
    let engine = add(ctx, "liquidEngine2.v2", tank, stack("bottom"))?[0];
    let (_, doc) = check_same(ctx, "the engine attached")?;
    ctx.check(firing_order(&doc) == vec![vec![engine]], "the engine was staged by the server as it was attached: one stage, holding it")?;
    let loaded: Vec<(String, f64)> = doc.parts[1].tanks.iter().map(|t| (t.resource.clone(), t.capacity)).collect();
    let burns: Vec<(String, f64)> = doc.parts[2].propellants.iter().map(|p| (p.resource.clone(), p.fraction * doc.parts[1].tank_volume)).collect();
    ctx.check(
        !doc.parts[1].tanks_uninitialised && !loaded.is_empty() && loaded.iter().zip(&burns).all(|(a, b)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-6) && doc.parts[1].tank_loaded_for == engine,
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
    let (result, _) = probe.command(tp::command::Op::SetPartStage(tp::SetPartStage { parts: vec![engine], to: Some(tp::set_part_stage::To::Stage(booster_stage)), vessel: 0 }))?;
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
    let thrust_of = |v: &Value, part: u32| v["parts"].as_array().and_then(|a| a.iter().find(|p| f(&p["id"]) as u32 == part)).map_or(0.0, |p| f(&p["drawn_thrust"]));
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let up = wait_vessels(ctx, "lift-off", 30, |v| vessel(v, id).is_ok_and(|x| f(&x["altitude"]) > 90.0 && f(&x["drawn_thrust"]) > 0.0))?;
    let v = vessel(&up, id)?;
    ctx.check(
        thrust_of(v, flown_id(engine)) > 0.0 && thrust_of(v, flown_id(boosters[0])) > 0.0 && thrust_of(v, flown_id(boosters[1])) > 0.0,
        format!("the first stage is what the document says: both boosters and the engine burn ({:.0} N in all)", f(&v["drawn_thrust"])),
    )?;
    // A solid motor does not hear the throttle: shut, the liquid engine
    // stops and both boosters burn on.
    set_throttle(ctx, 0.0)?;
    let anywhere = |v: &Value, part: u32| -> f64 {
        v["vessels"].as_array().into_iter().flatten().flat_map(|x| x["parts"].as_array().cloned().unwrap_or_default()).find(|p| f(&p["id"]) as u32 == part).map_or(0.0, |p| f(&p["drawn_thrust"]))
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
        .flat_map(|v| boosters_flown.iter().filter_map(|b| tanks.tank(*v, *b, 0).cloned()).collect::<Vec<_>>())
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
    ctx.check(s["directives_waiting"] == 0, "KSP carried out every directive the server sent")?;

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
    // the id counters with everything else, specs/topic-protocol.md §5.1.)
    ctx.check(!document_ids.contains(&extra), "a part added now has an id no part of the document has")?;
    let id = launch(ctx)?;
    let vessels = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&vessels, id)?;
    ctx.check(v["parts"].as_array().map_or(0, Vec::len) == 11 && v["situation"] == "PRELAUNCH", "the changed craft is on the pad, eleven parts")?;

    finish(ctx, log_from, warnings)
}

// ---- editor/browser -------------------------------------------------------

/// Send an editor action on the UI's channel and wait until KSP has
/// carried it out. Returns the mod's status then.
fn carried_out(ctx: &mut Ctx, op: tp::command::Op, what: &str) -> Result<Value> {
    let before = f(&nova(ctx, "editor_toolbar", json!({}))?["actions"]);
    ui_command(ctx, op, what)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while f(&nova(ctx, "editor_toolbar", json!({}))?["actions"]) <= before {
        if Instant::now() > deadline {
            bail!("{what}: KSP did not carry it out");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    synced(ctx)?;
    status(ctx)
}

/// What stock's editor holds, by the mod's status and by the frame the
/// NovaEditorState topic is sent.
fn check_held(ctx: &mut Ctx, s: &Value, want: Option<&str>, what: &str) -> Result<()> {
    let want = want.map_or(Value::Null, |w| json!(w));
    ctx.check(s["held_part"] == want, format!("{what}: stock's editor holds {}", s["held_part"]))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let frame = editor_frame(&nova(ctx, "editor_toolbar", json!({}))?);
        if frame.len() == 6 && frame[5] == want {
            return ctx.check(true, format!("{what}: the editor's state says so ({frame:?})"));
        }
        if Instant::now() > deadline {
            bail!("{what}: the editor's state is {frame:?}");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Nova's parts browser drives stock's editor: stock's list is hidden, and
/// the browser's pick and throw-away go UI -> server -> KSP
/// (`EditorAction` PICK_PART and DISCARD_HELD).
fn browser(ctx: &mut Ctx) -> Result<()> {
    use tp::EditorActionKind as K;
    new_game(ctx)?;
    enter_editor(ctx)?;
    let t = nova(ctx, "editor_toolbar", json!({}))?;
    ctx.check(t["nova_ui"] == true, "the scenario runs with Nova's UI (NOVA_UI=1)")?;
    ctx.check(t["parts_list_shown"] == false, "stock's parts list, its categories and its tooltip are not shown")?;

    ctx.step("a part picked from the browser is held, and attached into the document");
    // Stock's welcome to the building holds the editor's locks, picking
    // from the parts list among them, while it is up: a player closes it
    // first.
    nova(ctx, "dismiss_dialogs", json!({}))?;
    let pod = pick(ctx, "mk1pod.v2")?;
    let s = carried_out(ctx, pick_part("fuelTank"), "the browser picks an FL-T400")?;
    check_held(ctx, &s, Some("fuelTank"), "the picked part")?;
    nova(ctx, "editor_attach", json!({"parent": pod, "node": "bottom", "child_node": "top"}))?;
    let (_, doc) = check_same(ctx, "the picked part attached")?;
    ctx.check(doc.parts.iter().any(|p| p.name == "fuelTank" && p.parent == pod), "the document has the tank under the pod")?;
    let s = status(ctx)?;
    check_held(ctx, &s, None, "once attached")?;

    ctx.step("a pick while a part is held throws it away and picks nothing up");
    let s = carried_out(ctx, pick_part("liquidEngine2.v2"), "the browser picks an LV-T30")?;
    check_held(ctx, &s, Some("liquidEngine2.v2"), "the picked engine")?;
    let s = carried_out(ctx, pick_part("batteryBankMini"), "the browser picks a battery while the engine is held")?;
    check_held(ctx, &s, None, "the engine thrown away, the battery not taken")?;
    let (_, after) = check_same(ctx, "after the throw-away")?;
    ctx.check(by_id(&after) == by_id(&doc), "the document is as it was: the pod and the tank")?;

    ctx.step("the held part thrown away on its own");
    let s = carried_out(ctx, pick_part("batteryBankMini"), "the browser picks the battery")?;
    check_held(ctx, &s, Some("batteryBankMini"), "the picked battery")?;
    let s = carried_out(ctx, editor_action(K::DiscardHeld, 0), "the browser throws the held part away")?;
    check_held(ctx, &s, None, "the battery thrown away")?;
    let (_, after) = check_same(ctx, "after the discard")?;
    ctx.check(by_id(&after) == by_id(&doc), "the document is as it was")?;

    ctx.step("a part the catalogue does not have is refused, and KSP is asked nothing");
    let before = f(&nova(ctx, "editor_toolbar", json!({}))?["actions"]);
    ui_refused(ctx, pick_part("noSuchPart"), tp::CommandStatus::InvalidArgument, "a pick of a part the catalogue lacks is refused")?;
    std::thread::sleep(Duration::from_millis(300));
    let t = nova(ctx, "editor_toolbar", json!({}))?;
    ctx.check(f(&t["actions"]) == before, "nothing was passed to KSP")?;
    let s = status(ctx)?;
    check_held(ctx, &s, None, "and nothing is held")?;
    Ok(())
}

// ---- editor/parts ---------------------------------------------------------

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
            // The cupola seats crew but commands nothing: the OKTO makes the
            // station controllable.
            ("probeCoreOcto.v2", Stack(4, "bottom")),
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
            unloaded == sample.empty.iter().copied().collect::<BTreeSet<&str>>(),
            format!("{}: every tank an engine draws from was loaded for it; not loaded, and flagged so: {unloaded:?}", sample.name),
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
        // A sample is a bag of parts, not a designed lander: one that can
        // only stand on two points, or on one nozzle with its legs folded,
        // leans over until it rests (the server's rigid-body physics; KSP
        // only draws it). What must not be is a craft still moving.
        let tilt_now = |ctx: &mut Ctx| -> Result<f64> {
            let v = nova(ctx, "vessels", json!({}))?;
            Ok(v["vessels"].as_array().and_then(|a| a.iter().find(|x| x["id"] == id)).map_or(f64::NAN, |x| f(&x["tilt_deg"])))
        };
        let (mut before, mut resting) = (f(&standing["tilt_deg"]), false);
        for _ in 0..30 {
            std::thread::sleep(Duration::from_secs(1));
            let after = tilt_now(ctx)?;
            if (after - before).abs() < 0.5 {
                resting = true;
                before = after;
                break;
            }
            before = after;
        }
        ctx.metric(&format!("sample_{}_resting_tilt_deg", sample.name), format!("{before:.1}"));
        if !resting {
            findings.push(format!("{}: still turning on the pad half a minute on ({before:.1} degrees)", sample.name));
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
        ctx.check(s["directives_waiting"] == 0, format!("{}: KSP carried out every directive the server sent", sample.name))?;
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
            .filter(|p| f(&p["thrust"]) > 0.0 || f(&p["drawn_thrust"]) > 0.0)
            .map(|p| format!("{} {:.0} N", p["name"].as_str().unwrap_or(""), f(&p["drawn_thrust"])))
            .collect();
        let applied: BTreeSet<String> = burning["vessels"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|x| x["parts"].as_array().cloned().unwrap_or_default())
            .filter(|p| f(&p["drawn_thrust"]) > 0.0)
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

// ---- editor/files, editor/history -----------------------------------

/// One part as stock's editor holds it: what a rebuilt craft is compared by.
#[derive(Clone, Debug)]
struct Seen {
    id: u32,
    name: String,
    parent: u32,
    surface: bool,
    /// Relative to the craft's root.
    position: [f64; 3],
    rotation: [f64; 4],
    att_pos: [f64; 3],
    symmetry: BTreeSet<u32>,
}

/// The craft in stock's editor, root first.
fn seen(e: &Value) -> Vec<Seen> {
    let parts: Vec<Value> = editor_parts(e).into_iter().filter(|p| p["loose"] != true).collect();
    let root = parts.first().map(|p| [f(&p["x"]), f(&p["y"]), f(&p["z"])]).unwrap_or_default();
    let list = |v: &Value| -> Vec<f64> { v.as_array().map(|a| a.iter().map(f).collect()).unwrap_or_default() };
    parts
        .iter()
        .map(|p| {
            let (rot, att) = (list(&p["rot"]), list(&p["att_pos"]));
            Seen {
                id: id_of(p),
                name: p["name"].as_str().unwrap_or("").to_string(),
                parent: f(&p["parent"]) as u32,
                surface: p["surface"] == true,
                position: [f(&p["x"]) - root[0], f(&p["y"]) - root[1], f(&p["z"]) - root[2]],
                rotation: [rot.first().copied().unwrap_or(0.0), rot.get(1).copied().unwrap_or(0.0), rot.get(2).copied().unwrap_or(0.0), rot.get(3).copied().unwrap_or(1.0)],
                att_pos: [att.first().copied().unwrap_or(0.0), att.get(1).copied().unwrap_or(0.0), att.get(2).copied().unwrap_or(0.0)],
                symmetry: p["symmetry_ids"].as_array().into_iter().flatten().map(|s| f(s) as u32).collect(),
            }
        })
        .collect()
}

/// How far two crafts in the editor are from being the same craft, under a
/// renaming of ids: `None` if they are (the same parts on the same parents,
/// attached the same way, in the same symmetry groups, where they were to
/// within a millimetre and a rounding of rotation).
fn craft_difference(a: &[Seen], b: &[Seen], rename: &BTreeMap<u32, u32>) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{} parts against {}", a.len(), b.len()));
    }
    let to = |id: u32| if id == 0 { Some(0) } else { rename.get(&id).copied() };
    for p in a {
        let Some(q) = to(p.id).and_then(|id| b.iter().find(|q| q.id == id)) else { return Some(format!("{} ({}) has no counterpart", p.name, p.id)) };
        if p.name != q.name || to(p.parent) != Some(q.parent) || p.surface != q.surface {
            return Some(format!("{} ({}): {:?} on {:?} surface {} against {:?} on {} surface {}", p.name, p.id, p.name, to(p.parent), p.surface, q.name, q.parent, q.surface));
        }
        let moved = (0..3).map(|i| (p.position[i] - q.position[i]).abs()).fold(0.0, f64::max);
        let dot: f64 = (0..4).map(|i| p.rotation[i] * q.rotation[i]).sum();
        let offset = (0..3).map(|i| (p.att_pos[i] - q.att_pos[i]).abs()).fold(0.0, f64::max);
        if moved > 1e-3 || (dot.abs() - 1.0).abs() > 1e-5 || offset > 1e-3 {
            return Some(format!("{} ({}): moved {moved:.5} m, rotation dot {dot:.7}, offset-tool state {offset:.5} m", p.name, p.id));
        }
        let group: Option<BTreeSet<u32>> = p.symmetry.iter().map(|s| to(*s)).collect();
        if group.as_ref() != Some(&q.symmetry) {
            return Some(format!("{} ({}): symmetry {:?} against {:?}", p.name, p.id, p.symmetry, q.symmetry));
        }
    }
    None
}

fn identity(parts: &[Seen]) -> BTreeMap<u32, u32> {
    parts.iter().map(|p| (p.id, p.id)).collect()
}

/// What a document says of its craft that the editor does not hold:
/// staging by position, and each part's loadout.
fn configuration(doc: &tp::EditorCraft) -> (Vec<Vec<usize>>, Vec<Vec<(String, i64, i32)>>) {
    let at = |id: &u32| doc.parts.iter().position(|p| p.id == *id).unwrap_or(usize::MAX);
    (
        doc.stages.iter().map(|s| s.parts.iter().map(at).collect()).collect(),
        doc.parts.iter().map(|p| p.tanks.iter().map(|t| (t.resource.clone(), (t.capacity * 1000.0).round() as i64, t.tier)).collect()).collect(),
    )
}

fn editor_action(kind: tp::EditorActionKind, arg: u32) -> tp::command::Op {
    tp::command::Op::EditorAction(tp::EditorAction { kind: kind as i32, arg, part: String::new() })
}

fn pick_part(part: &str) -> tp::command::Op {
    tp::command::Op::EditorAction(tp::EditorAction { kind: tp::EditorActionKind::PickPart as i32, arg: 0, part: part.into() })
}

/// What stock's editor shows, as the NovaEditorState topic says it:
/// [tool, symmetry, mirror, snap, space, held].
fn editor_frame(t: &Value) -> Vec<Value> {
    serde_json::from_str::<Vec<Value>>(t["state"].as_str().unwrap_or("null")).unwrap_or_default()
}

/// Wait for the numbers of what stock's editor shows ([tool, symmetry,
/// mirror, snap, space]) to satisfy `want`.
fn toolbar_state(ctx: &mut Ctx, what: &str, want: impl Fn(&[i64]) -> bool) -> Result<Vec<i64>> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let t = nova(ctx, "editor_toolbar", json!({}))?;
        let frame = editor_frame(&t);
        let state: Vec<i64> = frame.iter().take(5).filter_map(Value::as_i64).collect();
        if frame.len() == 6 && state.len() == 5 && want(&state) {
            ctx.check(true, format!("{what} ({state:?})"))?;
            return Ok(state);
        }
        if Instant::now() > deadline {
            bail!("{what}: the editor shows {t}");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Nova's toolbar in place of stock's: stock's is not shown, and what
/// Nova's asks of KSP (through the server) is done by stock's editor.
fn toolbar(ctx: &mut Ctx) -> Result<()> {
    use tp::EditorActionKind as K;
    ctx.step("Nova's toolbar: stock's is hidden, and the toolbar's actions reach stock's editor through the server");
    let t = nova(ctx, "editor_toolbar", json!({}))?;
    // Hidden only where Nova's UI stands in for it (NOVA_UI=1 in
    // Needs::EDITOR: the clone has no Dragonglass).
    if t["nova_ui"] == true {
        ctx.check(t["shown"] == false && t["path"] != "", format!("with Nova's UI installed, stock's editor toolbar is not shown ({})", t["path"]))?;
    } else {
        ctx.check(t["shown"] == true, "without Nova's UI, stock's editor toolbar stays")?;
    }
    if t["nova_ui"] == true {
        ctx.check(t["parts_list_shown"] == false, "with Nova's UI installed, stock's parts list is not shown either: Nova's browser replaces it")?;
    } else {
        ctx.check(t["parts_list_shown"] == true, "without Nova's UI, stock's parts list stays")?;
    }
    let start = toolbar_state(ctx, "the editor's state is published", |s| s[0] == 0)?;
    ui_command(ctx, editor_action(K::Symmetry, 0), "one step more symmetry")?;
    let more = toolbar_state(ctx, "stock's symmetry is one step on", |s| s[1] > start[1])?;
    ui_command(ctx, editor_action(K::Symmetry, 1), "one step fewer")?;
    toolbar_state(ctx, "and back", |s| s[1] == start[1])?;
    ui_command(ctx, editor_action(K::SymmetryMethod, 0), "mirror for radial")?;
    toolbar_state(ctx, "stock's symmetry method changed", |s| s[2] != more[2])?;
    ui_command(ctx, editor_action(K::SymmetryMethod, 0), "and back")?;
    toolbar_state(ctx, "and back", |s| s[2] == start[2])?;
    ui_command(ctx, editor_action(K::AngleSnap, 0), "angle snap")?;
    toolbar_state(ctx, "stock's angle snap changed", |s| s[3] != start[3])?;
    ui_command(ctx, editor_action(K::AngleSnap, 0), "and back")?;
    toolbar_state(ctx, "and back", |s| s[3] == start[3])?;
    synced(ctx)?;
    Ok(())
}

/// The toolbar's tools, once there is a craft: stock locks the offset and
/// rotate tools while the editor is empty.
fn toolbar_tools(ctx: &mut Ctx) -> Result<()> {
    use tp::EditorActionKind as K;
    // Stock's welcome to the building locks the tools while it is up; a
    // player closes it first.
    nova(ctx, "dismiss_dialogs", json!({}))?;
    ui_command(ctx, editor_action(K::Tool, tp::EditorTool::Offset as u32), "the offset tool")?;
    toolbar_state(ctx, "stock's tool is the offset tool", |s| s[0] == 1)?;
    ui_command(ctx, editor_action(K::Tool, tp::EditorTool::Rotate as u32), "the rotate tool")?;
    toolbar_state(ctx, "stock's tool is the rotate tool", |s| s[0] == 2)?;
    ui_command(ctx, editor_action(K::Tool, tp::EditorTool::Place as u32), "the place tool")?;
    toolbar_state(ctx, "and the place tool again", |s| s[0] == 0)?;
    let t = nova(ctx, "editor_toolbar", json!({}))?;
    ctx.check(f(&t["actions"]) >= 9.0, format!("each was carried out by the client ({})", t["actions"]))?;
    synced(ctx)?;
    Ok(())
}

pub(crate) fn ui_command(ctx: &mut Ctx, op: tp::command::Op, what: &str) -> Result<tp::EditorCraft> {
    let mut probe = ui(ctx)?;
    let (result, _) = probe.command(op)?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("{what} ({})", result.message))?;
    Ok(probe.editor_craft.clone().unwrap_or_default())
}

fn editor_op(ctx: &mut Ctx, op: &str, args: Value) -> Result<Value> {
    nova(ctx, op, args)?;
    synced(ctx)
}

/// The craft both new scenarios work on: a pod, a tank and an engine; two
/// solid boosters on radial decouplers; a battery on the tank's side.
struct Built {
    pod: u32,
    tank: u32,
    engine: u32,
    decouplers: Vec<u32>,
    boosters: Vec<u32>,
    battery: u32,
}

fn build(ctx: &mut Ctx) -> Result<Built> {
    let pod = pick(ctx, "mk1pod.v2")?;
    let tank = add(ctx, "fuelTank", pod, stack("bottom"))?[0];
    let engine = add(ctx, "liquidEngine2.v2", tank, stack("bottom"))?[0];
    let decouplers = add(ctx, "radialDecoupler", tank, surface(0.0, 0.0, 2))?;
    let boosters = add(ctx, "solidBooster.v2", decouplers[0], json!({"surface": true, "away": true, "symmetry": 2}))?;
    let battery = add(ctx, "batteryPack", tank, surface(90.0, 0.5, 1))?[0];
    Ok(Built { pod, tank, engine, decouplers, boosters, battery })
}

fn files(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    enter_editor(ctx)?;
    let errors_from = ctx.driver.status()?["log"]["seq"].clone();
    let load_button = nova(ctx, "editor_load_button", json!({}))?;
    ctx.check(load_button == false, "stock's Load button, and so its craft browser, is not shown: craft files are the server's")?;
    toolbar(ctx)?;

    ctx.step("build a craft and configure it");
    let b = build(ctx)?;
    toolbar_tools(ctx)?;
    // The offset tool on the battery, so that the craft holds a part the
    // tool has moved.
    editor_op(ctx, "editor_offset", json!({"part": b.battery, "dy": 0.25}))?;
    let (_, doc) = check_same(ctx, "the craft built")?;
    let stage = doc.stages[0].id;
    ui_command(ctx, tp::command::Op::SetPartStage(tp::SetPartStage { parts: vec![b.engine], to: Some(tp::set_part_stage::To::Stage(stage)), vessel: 0 }), "the engine is staged with the boosters")?;
    let loadout = vec![tp::LoadoutTank { resource: "RP-1".into(), capacity: 700.0, tier: 0, amount: 700.0 }, tp::LoadoutTank { resource: "Liquid Oxygen".into(), capacity: 1100.0, tier: 1, amount: 1100.0 }];
    ui_command(ctx, tp::command::Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![b.tank], tanks: loadout.clone(), automatic: false }), "the tank is loaded the player's way")?;
    let (e, built) = check_same(ctx, "the craft configured")?;
    let was = seen(&e);
    ctx.check(was.len() == 8 && was.iter().any(|p| p.id == b.battery && p.att_pos[1].abs() > 0.1), format!("eight parts, the battery moved by the offset tool ({:?})", was.iter().find(|p| p.id == b.battery).map(|p| p.att_pos)))?;

    ctx.step("save it: stock's Save button saves the document on the server");
    let name = "Nova Test Craft (v1)";
    editor_op(ctx, "editor_save", json!({"name": name}))?;
    let e = state(ctx)?;
    ctx.check(e["last_save"] == name, format!("the server saved it as {name:?}"))?;
    let mut list = topics(ctx, &[(tp::TopicKind::CraftFiles, 0)])?;
    list.sync()?;
    let listed: Vec<(String, u32, u32)> = list.craft_files.as_ref().map(|c| c.crafts.iter().map(|c| (c.name.clone(), c.parts, c.stages)).collect()).unwrap_or_default();
    ctx.check(listed == vec![(name.to_string(), 8, 2)], format!("the craft list a UI is served has it: {listed:?}"))?;
    drop(list);
    let ships = ctx.ksp.ksp_dir.join("saves").join("Nova").join("Ships");
    let stock_files = std::fs::read_dir(ships.join("VAB")).map(|d| d.count()).unwrap_or(0);
    ctx.check(stock_files == 0, "stock wrote no .craft file")?;
    let (_, saved) = check_same(ctx, "after saving")?;
    ctx.check(by_id(&saved) == by_id(&built) || saved.name == name, "saving changes nothing of the craft")?;

    ctx.step("new: stock's New button empties the editor and the document");
    let rebuilds = f(&e["rebuilds"]);
    editor_op(ctx, "editor_new", json!({}))?;
    let (e, empty) = check_same(ctx, "a new craft")?;
    ctx.check(editor_parts(&e).is_empty() && empty.parts.is_empty() && empty.stages.is_empty() && empty.undo_steps == 0, "the editor holds nothing, the document is empty and has no history")?;

    ctx.step("open: the craft is rebuilt in stock's editor from the server's document");
    nova(ctx, "editor_open", json!({"name": name}))?;
    let e = synced(ctx)?;
    ctx.check(e["open_result"].as_str().is_some_and(|r| r.starts_with("StatusOk")), format!("the server opened it ({})", e["open_result"]))?;
    let (e, opened) = check_same(ctx, "the craft opened")?;
    ctx.check(f(&e["rebuilds"]) > rebuilds, "the editor built it from the directive")?;
    let now = seen(&e);
    let rename: BTreeMap<u32, u32> = saved.parts.iter().zip(&opened.parts).map(|(a, b)| (a.id, b.id)).collect();
    let fresh = opened.parts.iter().all(|p| !saved.parts.iter().any(|q| q.id == p.id));
    ctx.check(fresh, "every part has a new id: a craft file holds no identity")?;
    let difference = craft_difference(&was, &now, &rename);
    ctx.check(difference.is_none(), format!("the rebuilt craft is the craft that was built: {} parts, the same tree, attachments, symmetry groups, poses and offset-tool state ({difference:?})", now.len()))?;
    ctx.check(configuration(&opened) == configuration(&saved), format!("with its staging and its loadouts ({:?})", configuration(&opened).0))?;
    ctx.check(opened.name == name && e["ship_name"] == name, "and its name, in the document and in stock's name field")?;
    // The first report of the rebuilt craft restated the document.
    let (_, again) = check_same(ctx, "the report of the opened craft")?;
    ctx.check(again.revision == opened.revision && again.undo_steps == 0, "the editor's report of the craft it was told to hold changed nothing")?;

    ctx.step("the reopened craft can be worked on: a part added, an undo");
    let extra = add(ctx, "solarPanels5", rename[&b.tank], surface(180.0, 0.2, 1))?[0];
    let (_, with_extra) = check_same(ctx, "a part added to the opened craft")?;
    ctx.check(with_extra.parts.len() == 9 && with_extra.undo_steps == 1, "nine parts, one step of history")?;
    editor_op(ctx, "editor_undo", json!({}))?;
    let (e, undone) = check_same(ctx, "the addition undone")?;
    ctx.check(undone.parts.len() == 8 && !undone.parts.iter().any(|p| p.id == extra) && craft_difference(&now, &seen(&e), &identity(&now)).is_none(), "undone, it is the opened craft again")?;

    ctx.step("launch the reopened craft from Nova's toolbar and fly it");
    let id = launch_from(ctx, true)?;
    let stager = nova(ctx, "stock_stager_shown", json!({}))?;
    let toolbar = nova(ctx, "editor_toolbar", json!({}))?;
    let nova_ui = toolbar["nova_ui"] == true;
    let locks = toolbar["locks"].as_str().unwrap_or("").to_string();
    ctx.check(!locks.split(", ").any(|l| l == "physicsHold"), format!("stock's hold on the controls until its physics starts is not set: the server's physics holds the vessel ({locks})"))?;
    ctx.check(stager == !nova_ui, format!("stock's staging stack in flight is {} (Nova's UI {})", if nova_ui { "hidden: Nova's UI draws the vessel's staging" } else { "shown" }, if nova_ui { "installed" } else { "not installed" }))?;
    let chrome = nova(ctx, "stock_flight_ui_shown", json!({}))?;
    ctx.check(chrome == !nova_ui, format!("stock's navball, time and top frames, gauges, portraits and app launcher in flight are {}", if nova_ui { "hidden: Nova's UI draws its own" } else { "shown" }))?;
    let vessels = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&vessels, id)?.clone();
    let flown = v["parts"].as_array().cloned().unwrap_or_default();
    let names: Vec<&str> = flown.iter().map(|p| p["name"].as_str().unwrap_or("")).collect();
    ctx.check(names == undone.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>() && v["situation"] == "PRELAUNCH", format!("the vessel on the pad is the opened craft ({} parts)", names.len()))?;
    let (mass, server_mass) = (f(&v["mass"]), f(&v["server_mass"]));
    ctx.check((mass - server_mass).abs() < 0.5, format!("KSP's mass is the server's ({mass:.1} kg)"))?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let up = wait_vessels(ctx, "lift-off", 30, |v| vessel(v, id).is_ok_and(|x| f(&x["altitude"]) > 90.0 && f(&x["drawn_thrust"]) > 0.0))?;
    let burning = vessel(&up, id)?["parts"].as_array().map(|a| a.iter().filter(|p| f(&p["drawn_thrust"]) > 0.0).count()).unwrap_or(0);
    ctx.check(burning == 3, format!("the first stage is as it was saved: the engine and both boosters burn ({burning})"))?;
    // The tank holds what the player loaded, not what its engine would.
    let mut tanks = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    tanks.sync()?;
    let tank_part = flown.iter().find(|p| p["name"] == "fuelTank").map(|p| f(&p["id"]) as u32).unwrap_or(0);
    let held: Vec<(String, f64)> = (0..2).filter_map(|i| tanks.tank(id, tank_part, i).map(|t| (t.resource.clone(), t.capacity))).collect();
    ctx.check(held == vec![("RP-1".to_string(), 700.0), ("Liquid Oxygen".to_string(), 1100.0)], format!("the tank flies with the loadout that was saved: {held:?}"))?;
    drop(tanks);
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "both boosters to leave", 30, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 3))?;

    ctx.step("revert to the editor: the craft is rebuilt from the document");
    let s = status(ctx)?;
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
    let (e, reverted) = check_same(ctx, "after the revert")?;
    ctx.check(by_id(&reverted) == by_id(&undone) && reverted.stages == undone.stages, "the document is the one that was launched")?;
    let difference = craft_difference(&now, &seen(&e), &identity(&now));
    ctx.check(difference.is_none(), format!("and the editor's craft, built from it, is the craft that was launched, under the same ids ({difference:?})"))?;
    ctx.check((reverted.undo_steps, reverted.redo_steps) == (undone.undo_steps, undone.redo_steps), format!("with its history: {} step(s) back, {} forward", reverted.undo_steps, reverted.redo_steps))?;
    editor_op(ctx, "editor_redo", json!({}))?;
    let (_, redone) = check_same(ctx, "a redo after the revert")?;
    ctx.check(redone.parts.len() == 9 && redone.parts.iter().any(|p| p.id == extra), "the step undone before the launch can still be redone: the panel is back under its id")?;

    ctx.step("leave the editor from Nova's toolbar: the server passes Exit on, and KSP asks for the space centre");
    ui_command(ctx, editor_action(tp::EditorActionKind::Exit, 0), "the toolbar's exit is passed on")?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    wait_status(ctx, "the space centre's desired world", 30, |s| s["desired_applied"] == true && s["server_scene"] == "SceneSpaceCenter")?;
    ctx.check(true, "KSP is at the space centre, granted by the server")?;

    let editor_errors = errors_since(ctx, &errors_from)?;
    ctx.check(editor_errors.is_empty(), format!("stock logged no error through all of it ({editor_errors:?})"))?;
    let problems = server_log_problems(ctx, log_from)?;
    ctx.check(problems.is_empty(), format!("no WARN or ERROR in the server log ({problems:?})"))?;
    finish(ctx, log_from, warnings)
}

fn history(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    enter_editor(ctx)?;
    let errors_from = ctx.driver.status()?["log"]["seq"].clone();
    let b = build(ctx)?;
    let (e, built) = check_same(ctx, "the craft built")?;
    let was = seen(&e);
    ctx.check(built.undo_steps >= 6 && built.redo_steps == 0, format!("every placement was a step of the document's history ({})", built.undo_steps))?;

    ctx.step("undo and redo a placement, with stock's keys");
    let rebuilds = f(&e["rebuilds"]);
    editor_op(ctx, "editor_undo", json!({}))?;
    let (e, undone) = check_same(ctx, "the battery's placement undone")?;
    ctx.check(undone.parts.len() == 7 && !undone.parts.iter().any(|p| p.id == b.battery) && f(&e["rebuilds"]) == rebuilds + 1.0, "stock's undo asked the server: the battery is gone from the document and from the editor, which rebuilt its craft")?;
    ctx.check((undone.undo_steps, undone.redo_steps) == (built.undo_steps - 1, 1), "one step back, one forward")?;
    editor_op(ctx, "editor_redo", json!({}))?;
    let (e, redone) = check_same(ctx, "the placement redone")?;
    let difference = craft_difference(&was, &seen(&e), &identity(&was));
    ctx.check(by_id(&redone) == by_id(&built) && difference.is_none(), format!("redone, the battery is back under its id, where it was ({difference:?})"))?;
    ctx.check((redone.undo_steps, redone.redo_steps) == (built.undo_steps, 0), "and the editor's report of the rebuilt craft was no new step")?;

    ctx.step("undo a staging change: the editor is not touched");
    let stage = built.stages[0].id;
    let staged = ui_command(ctx, tp::command::Op::SetPartStage(tp::SetPartStage { parts: vec![b.engine], to: Some(tp::set_part_stage::To::Stage(stage)), vessel: 0 }), "the engine into the boosters' stage")?;
    ctx.check(staged.stages.len() == 2, "two stages")?;
    let e = synced(ctx)?;
    let (rebuilds, kept) = (f(&e["rebuilds"]), f(&e["kept"]));
    editor_op(ctx, "editor_undo", json!({}))?;
    let (e, unstaged) = check_same(ctx, "the staging change undone")?;
    ctx.check(unstaged.stages == built.stages, format!("the staging is what it was ({:?})", firing_order(&unstaged)))?;
    ctx.check(f(&e["rebuilds"]) == rebuilds && f(&e["kept"]) == kept + 1.0, "the craft was not rebuilt: the editor already held it")?;
    editor_op(ctx, "editor_redo", json!({}))?;
    let (_, restaged) = check_same(ctx, "the staging change redone")?;
    ctx.check(restaged.stages == staged.stages, "redone, the engine is with the boosters again")?;

    ctx.step("delete a configured part and undo: it comes back with its id and its configuration");
    let loadout = vec![tp::LoadoutTank { resource: "RP-1".into(), capacity: 500.0, tier: 0, amount: 500.0 }, tp::LoadoutTank { resource: "Liquid Oxygen".into(), capacity: 900.0, tier: 1, amount: 900.0 }];
    ui_command(ctx, tp::command::Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![b.tank], tanks: loadout.clone(), automatic: false }), "the tank is loaded the player's way")?;
    let (e, configured) = check_same(ctx, "the craft configured")?;
    let before = seen(&e);
    // The tank, and with it the engine, the decouplers, the boosters and
    // the battery: pulled off and dropped on the parts list.
    nova(ctx, "editor_detach", json!({"part": b.tank}))?;
    synced(ctx)?;
    editor_op(ctx, "editor_delete", json!({}))?;
    let (_, deleted) = check_same(ctx, "the tank deleted")?;
    ctx.check(deleted.parts.len() == 1 && deleted.stages.is_empty() && deleted.loose_parts == 0, "only the pod is left, and no stage")?;
    editor_op(ctx, "editor_undo", json!({}))?;
    let (e, back) = check_same(ctx, "the deletion undone")?;
    let difference = craft_difference(&before, &seen(&e), &identity(&before));
    ctx.check(by_id(&back) == by_id(&configured) && back.stages == configured.stages, "undone, every part is back under its id, the tank with its loadout, the staging as it was")?;
    ctx.check(difference.is_none(), format!("and the editor holds them where they were ({difference:?})"))?;
    let tank = back.parts.iter().find(|p| p.id == b.tank).cloned().unwrap_or_default();
    ctx.check(tank.tanks == loadout, format!("the tank holds {:?}", tank.tanks.iter().map(|t| (t.resource.as_str(), t.capacity)).collect::<Vec<_>>()))?;

    ctx.step("Alt-click: a copy has its source's configuration");
    editor_op(ctx, "editor_copy", json!({"part": b.battery}))?;
    let (e, _) = check_same(ctx, "a battery copied and held")?;
    let copy = f(&e["held"]) as u32;
    ctx.check(copy != 0 && copy != b.battery && e["held_name"] == "batteryPack", "the copy is held: a new part with a new id")?;
    editor_op(ctx, "editor_attach", json!({"parent": b.tank, "surface": true, "angle": 270.0, "height": -0.4}))?;
    let (_, with_copy) = check_same(ctx, "the copy attached")?;
    ctx.check(with_copy.parts.len() == 9 && with_copy.parts.iter().any(|p| p.id == copy && p.parent == b.tank), "attached, it is the ninth part")?;
    // A tank and the engine on it, copied: the copies are configured as
    // their sources are.
    editor_op(ctx, "editor_detach", json!({"part": b.battery}))?;
    editor_op(ctx, "editor_delete", json!({}))?;
    let (_, lighter) = check_same(ctx, "the first battery deleted")?;
    let engine_stage = lighter.parts.iter().find(|p| p.id == b.engine).map(|p| p.stage).unwrap_or(0);
    editor_op(ctx, "editor_copy", json!({"part": b.decouplers[0]}))?;
    let e = synced(ctx)?;
    let held = f(&e["held"]) as u32;
    editor_op(ctx, "editor_attach", json!({"parent": b.tank, "surface": true, "angle": 90.0, "height": 0.0}))?;
    let (_, copied) = check_same(ctx, "a decoupler and its booster copied onto the tank")?;
    let booster_copy = copied.parts.iter().find(|p| p.parent == held).cloned().unwrap_or_default();
    let source_stage = |id: u32| lighter.parts.iter().find(|p| p.id == id).map(|p| p.stage).unwrap_or(0);
    let copy_stage = |id: u32| copied.parts.iter().find(|p| p.id == id).map(|p| p.stage).unwrap_or(0);
    ctx.check(
        held != 0 && booster_copy.name == "solidBooster.v2" && copy_stage(held) == source_stage(b.decouplers[0]) && booster_copy.stage == source_stage(b.boosters[0]) && engine_stage != 0,
        format!("the copied decoupler and its booster are in their sources' stages ({:?})", firing_order(&copied)),
    )?;
    editor_op(ctx, "editor_undo", json!({}))?;
    let (_, uncopied) = check_same(ctx, "the copy's attachment undone")?;
    ctx.check(uncopied.parts.len() == lighter.parts.len(), "undone, the copy is not part of the craft")?;

    ctx.step("the root tool: another part becomes the craft's root");
    let (e, before_root) = check_same(ctx, "before re-rooting")?;
    if f(&e["held"]) != 0.0 {
        editor_op(ctx, "editor_delete", json!({}))?;
    }
    editor_op(ctx, "editor_reroot", json!({"part": b.tank}))?;
    let (_, rerooted) = check_same(ctx, "re-rooted at the tank")?;
    let same_parts: BTreeSet<u32> = rerooted.parts.iter().map(|p| p.id).collect();
    ctx.check(
        rerooted.root == b.tank && same_parts == before_root.parts.iter().map(|p| p.id).collect::<BTreeSet<u32>>() && rerooted.parts.iter().any(|p| p.id == b.pod && p.parent == b.tank),
        "the tank is the root, the pod hangs from it, and every part kept its id",
    )?;
    ctx.check(configuration(&rerooted).1.iter().flatten().count() == configuration(&before_root).1.iter().flatten().count() && rerooted.stages.iter().map(|s| sorted(s.parts.clone())).collect::<Vec<_>>() == before_root.stages.iter().map(|s| sorted(s.parts.clone())).collect::<Vec<_>>(), "staging and loadouts are untouched")?;
    editor_op(ctx, "editor_undo", json!({}))?;
    let (_, unrooted) = check_same(ctx, "the re-rooting undone")?;
    ctx.check(unrooted.root == b.pod && by_id(&unrooted) == by_id(&before_root), "undone, the pod is the root again")?;

    ctx.step("the offset and rotate tools");
    let (e, before_tools) = check_same(ctx, "before the tools")?;
    let at = |e: &Value, id: u32| seen(e).into_iter().find(|p| p.id == id);
    let panel = add(ctx, "solarPanels5", b.tank, surface(180.0, 0.3, 1))?[0];
    let (e0, _) = check_same(ctx, "a panel to move")?;
    let p0 = at(&e0, panel).ok_or_else(|| anyhow!("no panel"))?;
    let _ = (e, before_tools);
    let state_after = editor_op(ctx, "editor_offset", json!({"part": panel, "dy": -0.3}))?;
    let (e1, offset_doc) = check_same(ctx, "the panel moved with the offset tool")?;
    let p1 = at(&e1, panel).ok_or_else(|| anyhow!("no panel"))?;
    let moved = p1.position[1] - p0.position[1];
    ctx.check((moved + 0.3).abs() < 0.02 && state_after["state"] == "st_idle", format!("stock's offset tool moved it {moved:.3} m along the tank, and the document followed"))?;
    editor_op(ctx, "editor_rotate", json!({"part": panel, "angle": 30.0, "ax": 1.0, "ay": 0.0, "az": 0.0}))?;
    let (e2, rotated_doc) = check_same(ctx, "the panel turned with the rotate tool")?;
    let p2 = at(&e2, panel).ok_or_else(|| anyhow!("no panel"))?;
    let dot: f64 = (0..4).map(|i| p1.rotation[i] * p2.rotation[i]).sum();
    let turned = 2.0 * dot.abs().min(1.0).acos().to_degrees();
    ctx.check((turned - 30.0).abs() < 1.0 && rotated_doc.revision > offset_doc.revision, format!("stock's rotate tool turned it {turned:.1} degrees, and the document followed"))?;
    // Each was a step: two undos put it back where it was placed, and the
    // editor, rebuilt, has it there with the tool's state as it was.
    editor_op(ctx, "editor_undo", json!({}))?;
    let (e3, _) = check_same(ctx, "the rotation undone")?;
    let p3 = at(&e3, panel).ok_or_else(|| anyhow!("no panel"))?;
    let back_dot: f64 = (0..4).map(|i| p1.rotation[i] * p3.rotation[i]).sum();
    ctx.check((back_dot.abs() - 1.0).abs() < 1e-5 && (p3.position[1] - p1.position[1]).abs() < 1e-3, "one undo: turned back, still moved")?;
    editor_op(ctx, "editor_undo", json!({}))?;
    let (e4, _) = check_same(ctx, "the offset undone")?;
    let p4 = at(&e4, panel).ok_or_else(|| anyhow!("no panel"))?;
    let home = (0..3).map(|i| (p4.position[i] - p0.position[i]).abs()).fold(0.0, f64::max);
    let tool = (0..3).map(|i| (p4.att_pos[i] - p0.att_pos[i]).abs()).fold(0.0, f64::max);
    ctx.check(home < 1e-3 && tool < 1e-3, format!("a second: where it was placed ({home:.5} m off, the tool's own offset {tool:.5} m off)"))?;

    ctx.step("the bound: history is the server's, and stock's own undo list is not consulted");
    let (_, end) = check_same(ctx, "at the end")?;
    for _ in 0..end.undo_steps {
        nova(ctx, "editor_undo", json!({}))?;
        synced(ctx)?;
    }
    let (e, first) = check_same(ctx, "every step undone")?;
    ctx.check(first.parts.is_empty() && first.undo_steps == 0 && editor_parts(&e).is_empty(), "undone to the very start: an empty craft, an empty editor")?;
    editor_op(ctx, "editor_undo", json!({}))?;
    let (_, still) = check_same(ctx, "one undo too many")?;
    ctx.check(still.revision == first.revision, "an undo with nothing to undo does nothing")?;
    editor_op(ctx, "editor_redo", json!({}))?;
    let (e, pod_again) = check_same(ctx, "the first step redone")?;
    ctx.check(pod_again.parts.len() == 1 && pod_again.root == b.pod && seen(&e).first().is_some_and(|p| p.name == "mk1pod.v2"), "redo: the pod is back, under its id")?;

    let editor_errors = errors_since(ctx, &errors_from)?;
    ctx.check(editor_errors.is_empty(), format!("stock logged no error through all of it ({editor_errors:?})"))?;
    let problems = server_log_problems(ctx, log_from)?;
    ctx.check(problems.is_empty(), format!("no WARN or ERROR in the server log ({problems:?})"))?;
    finish(ctx, log_from, warnings)
}

// ---- editor/loadout ---------------------------------------------------------

/// A topic command that the server is expected to turn down this way.
fn ui_refused(ctx: &mut Ctx, op: tp::command::Op, want: tp::CommandStatus, what: &str) -> Result<()> {
    let mut probe = ui(ctx)?;
    let (result, _) = probe.command(op)?;
    ctx.check(result.status == want as i32, format!("{what} ({:?}: {})", tp::CommandStatus::try_from(result.status).ok(), result.message))
}

/// The craft files this scenario made: those whose names begin "Nova
/// Quarter" or "Nova Spare" (an earlier scenario of the run may have left
/// its own).
fn craft_files(ctx: &mut Ctx) -> Result<Vec<tp::CraftFileSummary>> {
    let list = topics(ctx, &[(tp::TopicKind::CraftFiles, 0)])?;
    Ok(list.craft_files.as_ref().map(|c| c.crafts.iter().filter(|c| c.name.starts_with("Nova Quarter") || c.name.starts_with("Nova Spare")).cloned().collect()).unwrap_or_default())
}

fn craft_files_on_disk(ctx: &Ctx) -> usize {
    let dir = ctx.ksp.ksp_dir.join("NovaData").join("crafts");
    std::fs::read_dir(dir).map(|d| d.flatten().filter(|f| f.file_name().to_string_lossy().starts_with("Nova Quarter") || f.file_name().to_string_lossy().starts_with("Nova Spare")).count()).unwrap_or(0)
}

/// TANK-41, TANK-39 (starting amounts), STAGE-10 (the explosive node) and
/// the craft's name, description and files, in the game.
fn loadout(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    enter_editor(ctx)?;
    let errors_from = ctx.driver.status()?["log"]["seq"].clone();

    ctx.step("build: a pod, a decoupler upside down (its top, where it lets go, away from the pod), a tank, an engine");
    let pod = pick(ctx, "mk1pod.v2")?;
    let decoupler = add(ctx, "Decoupler.1", pod, json!({"node": "bottom", "child_node": "bottom"}))?[0];
    let tank = add(ctx, "fuelTank", decoupler, json!({"node": "top", "child_node": "top"}))?[0];
    let engine = add(ctx, "liquidEngine2.v2", tank, stack("bottom"))?[0];
    let (_, built) = check_same(ctx, "the craft built")?;
    let part = |doc: &tp::EditorCraft, id: u32| doc.parts.iter().find(|p| p.id == id).cloned().unwrap_or_default();
    let leaves: Vec<i32> = [pod, decoupler, tank, engine].iter().map(|id| part(&built, *id).leaves_with).collect();
    ctx.check(leaves == vec![-1, -1, 0, 0], format!("the document says the decoupler stays with the pod and the tank and engine leave: {leaves:?}"))?;
    let full = part(&built, tank).tanks;
    ctx.check(full.len() == 2 && full.iter().all(|t| t.amount == t.capacity) && part(&built, tank).tank_loaded_for == engine, format!("the tank was loaded for the engine, full: {full:?}"))?;
    ctx.check(built.unsaved && built.saved_file.is_empty(), "a craft never saved is unsaved")?;

    ctx.step("a quarter of each propellant: the starting amounts");
    let quarter: Vec<tp::LoadoutTank> = full.iter().map(|t| tp::LoadoutTank { amount: t.capacity * 0.25, ..t.clone() }).collect();
    let set = ui_command(ctx, tp::command::Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![tank], tanks: quarter.clone(), automatic: false }), "the tank is to start a quarter full")?;
    ctx.check(part(&set, tank).tanks == quarter, "the document holds the amounts")?;
    let catalog = topics(ctx, &[(tp::TopicKind::Catalog, 0)])?.catalog.clone().ok_or_else(|| anyhow!("no catalogue"))?;
    let density = |name: &str| catalog.resources.iter().find(|r| r.name == name).map_or(0.0, |r| r.density);
    let mass_of = |doc: &tp::EditorCraft| -> f64 { doc.parts.iter().map(|p| p.dry_mass + p.tanks.iter().map(|t| t.amount * density(&t.resource)).sum::<f64>()).sum() };
    let dry: f64 = set.parts.iter().map(|p| p.dry_mass).sum();
    let propellant: f64 = quarter.iter().map(|t| t.amount * density(&t.resource)).sum();

    ctx.step("rename and describe the craft from the UI's channel: stock's fields follow");
    let name = "Nova Quarter Full";
    ui_command(ctx, tp::command::Op::RenameCraft(tp::RenameCraft { name: name.into() }), "the craft is renamed")?;
    ui_command(ctx, tp::command::Op::SetCraftDescription(tp::SetCraftDescription { description: "A quarter of a tank.".into() }), "the craft is described")?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let e = loop {
        let e = synced(ctx)?;
        if e["ship_name"] == name && e["ship_description"] == "A quarter of a tank." {
            break e;
        }
        if Instant::now() > deadline {
            bail!("stock's fields did not follow: {} / {}", e["ship_name"], e["ship_description"]);
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let (_, named) = check_same(ctx, "after the rename")?;
    ctx.check(named.name == name && named.description == "A quarter of a tank." && named.undo_steps == set.undo_steps, format!("stock's name and description fields show them ({}), its report restates them, and neither is a step of history", e["ship_name"]))?;
    let rebuilds_now = f(&state(ctx)?["rebuilds"]);
    ctx.check(f(&e["rebuilds"]) == rebuilds_now, "the editor's craft was not rebuilt for it")?;

    ctx.step("save with stock's Save button; the list says what was saved");
    editor_op(ctx, "editor_save", json!({}))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while state(ctx)?["last_save"] != name {
        if Instant::now() > deadline {
            bail!("the craft was not saved as {name:?}: {}", state(ctx)?["last_save"]);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let saved = document(ctx)?;
    ctx.check(!saved.unsaved && saved.saved_file == name, "saved, the document is not unsaved, and says which file holds it")?;
    let listed = craft_files(ctx)?;
    let file = listed.iter().find(|c| c.name == name).cloned().unwrap_or_default();
    ctx.check(listed.len() == 1 && file.description == "A quarter of a tank." && file.saved_at > 1_600_000_000, format!("the list has its description and when it was saved ({})", file.saved_at))?;
    let contents = mass_of(&saved) - dry;
    ctx.check((file.dry_mass - dry).abs() < 0.01 && (file.loaded_mass - (dry + contents)).abs() < 0.01 && contents > propellant, format!("and its masses: {:.1} kg dry, {:.1} kg loaded (dry plus the {contents:.1} kg its tanks start with, {propellant:.1} kg of it the quarter tank)", file.dry_mass, file.loaded_mass))?;

    ctx.step("a change, and its undo: unsaved, and saved again");
    let changed = ui_command(ctx, tp::command::Op::AddStage(tp::AddStage { at: 0, vessel: 0 }), "a stage is added")?;
    ctx.check(changed.unsaved, "a change makes it unsaved")?;
    editor_op(ctx, "editor_undo", json!({}))?;
    let undone = document(ctx)?;
    ctx.check(!undone.unsaved, "undone back to what was saved, it is not")?;

    ctx.step("craft files: saved under another name, renamed, deleted; what cannot be done is refused");
    ui_command(ctx, tp::command::Op::SaveCraft(tp::SaveCraft { name: "Nova Spare".into() }), "saved as a second file")?;
    ui_refused(ctx, tp::command::Op::RenameCraftFile(tp::RenameCraftFile { name: name.into(), to: "Nova Spare".into() }), tp::CommandStatus::Refused, "renaming onto a file that exists is refused")?;
    ui_refused(ctx, tp::command::Op::RenameCraftFile(tp::RenameCraftFile { name: "Never".into(), to: "Other".into() }), tp::CommandStatus::UnknownTarget, "renaming a file that is not there is refused")?;
    ui_refused(ctx, tp::command::Op::DeleteCraftFile(tp::DeleteCraftFile { name: "Never".into() }), tp::CommandStatus::UnknownTarget, "deleting a file that is not there is refused")?;
    let renamed = "Nova Quarter (renamed)";
    ui_command(ctx, tp::command::Op::RenameCraftFile(tp::RenameCraftFile { name: name.into(), to: renamed.into() }), "the first file is renamed")?;
    let listed = craft_files(ctx)?;
    let names: Vec<&str> = listed.iter().map(|c| c.name.as_str()).collect();
    let kept = listed.iter().find(|c| c.name == renamed).cloned().unwrap_or_default();
    ctx.check(names == vec![renamed, "Nova Spare"] && kept.saved_at == file.saved_at && kept.loaded_mass == file.loaded_mass, format!("the list has it under its new name, saved when it was: {names:?}"))?;
    let on_disk = craft_files_on_disk(ctx);
    ctx.check(on_disk == 2, format!("two files in the server's crafts directory ({on_disk})"))?;
    let before = document(ctx)?;
    ctx.check(before.saved_file == "Nova Spare" && !before.unsaved && before.name == name, "the open craft was last saved to the second file, and kept its own name")?;
    ui_command(ctx, tp::command::Op::DeleteCraftFile(tp::DeleteCraftFile { name: "Nova Spare".into() }), "the second file is deleted")?;
    let after = document(ctx)?;
    ctx.check(after.unsaved && after.saved_file.is_empty() && after.revision == before.revision, "with its file deleted the open craft is unsaved, and is otherwise untouched")?;
    let on_disk = craft_files_on_disk(ctx);
    let left = craft_files(ctx)?.len();
    ctx.check(left == 1 && on_disk == 1, "one file is left, in the list and on disk")?;

    ctx.step("new, and open the renamed file: the name, the description and the amounts come back");
    editor_op(ctx, "editor_new", json!({}))?;
    nova(ctx, "editor_open", json!({"name": renamed}))?;
    let e = synced(ctx)?;
    ctx.check(e["open_result"].as_str().is_some_and(|r| r.starts_with("StatusOk")), format!("the server opened it ({})", e["open_result"]))?;
    let (e, opened) = check_same(ctx, "the craft opened")?;
    let tank_now = opened.parts.iter().find(|p| p.name == "fuelTank").cloned().unwrap_or_default();
    ctx.check(opened.name == renamed && e["ship_name"] == renamed && opened.description == "A quarter of a tank." && e["ship_description"] == "A quarter of a tank.", "named as its file, with its description, in the document and in stock's fields")?;
    ctx.check(tank_now.tanks == quarter && !opened.unsaved && opened.saved_file == renamed, "a quarter full, as saved; and not unsaved")?;
    let expected_mass = mass_of(&opened);

    ctx.step("launch: KSP's mass is the server's, and both are dry mass plus the starting amounts plus the crew seated");
    let id = launch(ctx)?;
    let vessels = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&vessels, id)?.clone();
    let (mass, server_mass) = (f(&v["mass"]), f(&v["server_mass"]));
    // The launch pre-fills the pod's titled seat; each kerbal is the
    // design's 45 kg (data/Crew/kerbal.toml), and KSP adds none of its own.
    let crew = ksp_crew(ctx)?.len();
    let expected_mass = expected_mass + crew as f64 * KERBAL_MASS_KG;
    ctx.metric("quarter_full_mass_kg", format!("{mass:.2}"));
    ctx.check((mass - server_mass).abs() < 0.5 && (server_mass - expected_mass).abs() < 0.5, format!("KSP has {mass:.1} kg, the server {server_mass:.1} kg, the document said {expected_mass:.1} kg ({dry:.1} dry + {:.1} starting amounts + {crew} kerbal(s))", expected_mass - dry - crew as f64 * KERBAL_MASS_KG))?;
    let flown = v["parts"].as_array().cloned().unwrap_or_default();
    let flight_id = |name: &str| flown.iter().find(|p| p["name"] == name).map(|p| f(&p["id"]) as u32).unwrap_or(0);
    let (tank_part, engine_part) = (flight_id("fuelTank"), flight_id("liquidEngine2.v2"));

    ctx.step("burn it out: the engine stops when the starting amounts are gone");
    let mut tanks = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "thrust on the engine", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) > 0.0))?;
    tanks.sync()?;
    let ramps: Vec<tp::Ramp> = (0..2).filter_map(|i| tanks.tank(id, tank_part, i).and_then(|t| t.amount.clone())).collect();
    ctx.check(ramps.len() == 2 && ramps.iter().all(|r| r.rate < 0.0), format!("both propellants are being drawn: {:?}", ramps.iter().map(|r| r.rate).collect::<Vec<_>>()))?;
    // The server's prediction: the first tank to reach nothing ends the burn.
    let depletion = ramps.iter().map(|r| r.ut + r.value / -r.rate).fold(f64::INFINITY, f64::min);
    let ignition = ramps[0].ut;
    let burn_time = depletion - ignition;
    let by_mass = propellant / (-ramps.iter().zip(&quarter).map(|(r, t)| r.rate * density(&t.resource)).sum::<f64>());
    ctx.metric("quarter_full_burn_s", format!("{burn_time:.3}"));
    ctx.check((burn_time - by_mass).abs() < 0.05, format!("the server expects {burn_time:.3} s of burn, which is the starting {propellant:.1} kg at the engine's flow ({by_mass:.3} s)"))?;
    drop(tanks);
    let after = sample_at(ctx, depletion + 1.0)?;
    let changes = nova(ctx, "thrust_changes", json!({}))?;
    let burnout = changes
        .as_array()
        .and_then(|a| a.iter().rev().find(|c| f(&c["part"]) as u32 == engine_part && f(&c["thrust"]) == 0.0))
        .cloned()
        .ok_or_else(|| anyhow!("the engine never stopped: {changes}"))?;
    let late = f(&burnout["ut"]) - depletion;
    ctx.metric("quarter_full_burnout_after_prediction_s", format!("{late:.3}"));
    // The server stops the engine in the tick the tank empties; KSP draws
    // that from the PartUpdates it reads, at its own UT, which runs behind
    // the server's by the playout's delay: either side by a few frames.
    ctx.check(late.abs() <= 4.0 * DT, format!("KSP stopped drawing thrust within a few frames of the predicted burn-out ({late:.3} s after)"))?;
    let burnt_out = expected_mass - propellant;
    ctx.check((f(&after["mass"]) - burnt_out).abs() < 1.0, format!("and the vessel has lost exactly what the tank started with: {:.1} kg, of {burnt_out:.1}", f(&after["mass"])))?;

    ctx.step("stage the decoupler: it lets go at its top, so it stays with the pod (STAGE-10)");
    command_ok(ctx, "stage", "stage", json!({}))?;
    let split = wait_vessels(ctx, "two vessels", 30, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 2))?;
    let names = |v: &Value| -> Vec<String> { v["parts"].as_array().map(|a| a.iter().map(|p| p["name"].as_str().unwrap_or("").to_string()).collect()).unwrap_or_default() };
    let kept = names(vessel(&split, id)?);
    let dropped: Vec<Vec<String>> = split["vessels"].as_array().into_iter().flatten().filter(|v| f(&v["id"]) as u32 != id).map(names).collect();
    ctx.check(kept == vec!["mk1pod.v2", "Decoupler.1"] && dropped == vec![vec!["fuelTank".to_string(), "liquidEngine2.v2".to_string()]], format!("the pod keeps the decoupler ({kept:?}); the tank and engine are the piece that left ({dropped:?})"))?;

    // Leave no craft file behind for the scenarios that list them.
    let mut probe = topics(ctx, &[(tp::TopicKind::CraftFiles, 0)])?;
    let (result, _) = probe.command(tp::command::Op::DeleteCraftFile(tp::DeleteCraftFile { name: renamed.into() }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32 && craft_files_on_disk(ctx) == 0, "the last file is deleted, from the flight scene")?;
    drop(probe);

    let editor_errors = errors_since(ctx, &errors_from)?;
    ctx.check(editor_errors.is_empty(), format!("stock logged no error through all of it ({editor_errors:?})"))?;
    finish(ctx, log_from, warnings)
}

/// A panel's power device on the topic, by part.
fn panel(ui: &TopicProbe, vessel: u32, part: u32) -> Option<tp::PowerDevice> {
    ui.power.get(&vessel)?.get(&part)?.devices.iter().find(|d| d.kind == tp::PowerDeviceKind::SolarPanel as i32).cloned()
}

/// How far KSP has posed each part's deploy animation (-1: it has none).
pub(crate) fn posed(ctx: &mut Ctx, vessel_id: u32) -> Result<BTreeMap<u32, f64>> {
    let all = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&all, vessel_id)?.clone();
    Ok(v["parts"].as_array().into_iter().flatten().map(|p| (id_of(p), f(&p["deploy"]))).collect())
}

fn power(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    // Said once, when KSP reported its install.
    let lines = crate::nova::server_log_since(ctx, 0)?;
    // "KSP described <taken> deployable part(s) of <reported>", said for a
    // report that describes parts: <reported> counts every part KSP gave
    // geometry for (actuators too: RCS, wheels, gimbals), <taken> the
    // deployable ones among them. The eight solar panels are deployable.
    let parse = |l: &str| -> Option<(usize, usize)> {
        let rest = &l[l.find("KSP described ")? + "KSP described ".len()..];
        let taken: usize = rest.split_whitespace().next()?.parse().ok()?;
        let of: usize = rest[rest.find(" of ")? + 4..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
        Some((taken, of))
    };
    let described = lines
        .iter()
        .filter(|l| l.contains("KSP described") && l.contains("deployable part(s)"))
        .find(|l| parse(l).is_some_and(|(_, of)| of > 0))
        .cloned();
    let counts = described.as_deref().and_then(parse);
    ctx.check(
        counts.is_some_and(|(taken, of)| taken >= 8 && taken <= of),
        format!("KSP measured every deployable part's model, the eight panels among them, for the server ({described:?})"),
    )?;

    ctx.step("build: an OKTO, a tank, a Z-100, a fuel cell and two radiators, two SP-W 3x2 and an OX-4L");
    enter_editor(ctx)?;
    let core = pick(ctx, "probeCoreOcto.v2")?;
    let tank = add(ctx, "fuelTankSmall", core, stack("bottom"))?[0];
    let battery = add(ctx, "batteryPack", tank, surface(0.0, 0.2, 1))?[0];
    let cell = add(ctx, "FuelCell", tank, surface(90.0, 0.0, 1))?[0];
    let spw = add(ctx, "solarPanels1", tank, surface(180.0, 0.0, 2))?;
    let ox4 = add(ctx, "solarPanels4", tank, surface(45.0, -0.2, 1))?[0];
    // The cell carries the test load, the avionics and the batteries' charge
    // rates: 1355 W, and 903 W of heat (POW-14). Two panels take 1.25 kW
    // with the sun full on both (THERM-2).
    add(ctx, "radPanelLg", tank, surface(135.0, 0.0, 2))?;
    let full = |resource: &str, capacity: f64| tp::LoadoutTank { resource: resource.into(), capacity, tier: 0, amount: capacity };
    ui_command(
        ctx,
        tp::command::Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![tank], tanks: vec![full("Liquid Hydrogen", 600.0), full("Liquid Oxygen", 400.0)], automatic: false }),
        "the tank is given the fuel cell's reactants",
    )?;
    let _ = battery;

    ctx.step("launch: every panel starts folded");
    let id = launch(ctx)?;
    // Parts keep their editor ids into flight? No: a launch mints new ones;
    // find the panels by name.
    let all = nova(ctx, "vessels", json!({}))?;
    let parts = vessel(&all, id)?["parts"].as_array().cloned().unwrap_or_default();
    let named = |name: &str| -> Vec<u32> { parts.iter().filter(|p| p["name"] == name).map(id_of).collect() };
    let (spw, ox4, core, cell) = {
        let _ = (spw, ox4, core, cell);
        (named("solarPanels1"), named("solarPanels4")[0], named("probeCoreOcto.v2")[0], named("FuelCell")[0])
    };
    ctx.check(spw.len() == 2, format!("two SP-W panels in flight ({spw:?})"))?;
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselPower, id)])?;
    for p in spw.iter().chain([&ox4]) {
        let d = panel(&ui, id, *p).ok_or_else(|| anyhow!("panel {p} has no power entry"))?;
        let deploy = d.deploy.clone().unwrap_or_default();
        ctx.check(deploy.state == tp::DeployState::Folded as i32 && d.available_power == 0.0 && d.power == 0.0, format!("panel {p} is folded and gives nothing ({d:?})"))?;
    }
    let pose = posed(ctx, id)?;
    ctx.check(spw.iter().chain([&ox4]).all(|p| pose.get(p) == Some(&0.0)), format!("KSP holds each panel's animation folded ({pose:?})"))?;

    ctx.step("extend all from the UI's channel: the server times the move, KSP poses the animation from its ramp");
    let (result, _) = ui.command(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: spw.iter().copied().chain([ox4]).collect(), extended: true }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("extend all ({})", result.message))?;
    let d = panel(&ui, id, spw[0]).unwrap_or_default();
    let ramp = d.deploy.clone().unwrap_or_default().position.unwrap_or_default();
    ctx.check(d.deploy.as_ref().is_some_and(|x| x.state == tp::DeployState::Extending as i32) && ramp.rate > 0.0, format!("the SP-W is extending at {:.3} a second", ramp.rate))?;
    let seconds = 1.0 / ramp.rate;
    ctx.metric("sp_w_deploy_seconds", format!("{seconds:.2}"));
    // Half way: KSP's pose follows the server's ramp.
    let half = ramp.ut + 0.5 * seconds;
    let deadline = Instant::now() + Duration::from_secs(60);
    while f(&status(ctx)?["ut"]) < half {
        if Instant::now() > deadline {
            bail!("half the deploy time did not pass");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mid = posed(ctx, id)?;
    let at = mid.get(&spw[0]).copied().unwrap_or(-1.0);
    ctx.check(at > 0.2 && at < 0.95, format!("half way through, the SP-W's animation is part way out ({at:.2})"))?;
    ui.sync()?;
    ctx.check(panel(&ui, id, spw[0]).is_some_and(|d| d.power == 0.0), "no power while it unfolds")?;
    let done = ramp.ut + seconds.max(1.0 / panel(&ui, id, ox4).and_then(|d| d.deploy).and_then(|x| x.position).map_or(1.0, |r| r.rate.max(1e-3))) + 1.0;
    let deadline = Instant::now() + Duration::from_secs(120);
    while f(&status(ctx)?["ut"]) < done {
        if Instant::now() > deadline {
            bail!("the panels did not finish unfolding");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselPower, id)])?;
    let pose = posed(ctx, id)?;
    for p in spw.iter().chain([&ox4]) {
        let d = panel(&ui, id, *p).unwrap_or_default();
        ctx.check(d.deploy.as_ref().is_some_and(|x| x.state == tp::DeployState::Extended as i32), format!("panel {p} is extended ({d:?})"))?;
        ctx.check(pose.get(p) == Some(&1.0), format!("and KSP holds its animation out ({:?})", pose.get(p)))?;
    }
    let sun = panel(&ui, id, ox4).map_or(0.0, |d| d.available_power);
    ctx.metric("ox4l_available_w", format!("{sun:.1}"));

    ctx.step("retract: the OX-4L refuses; the SP-W folds and makes power until it has");
    let (refused, _) = ui.command(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: vec![ox4], extended: false }))?;
    ctx.check(refused.status == tp::CommandStatus::Refused as i32, format!("the OX-4L cannot be retracted ({})", refused.message))?;
    let (result, _) = ui.command(tp::command::Op::SetSolarDeployed(tp::SetSolarDeployed { parts: spw.clone(), extended: false }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("retract the SP-Ws ({})", result.message))?;
    let d = panel(&ui, id, spw[0]).unwrap_or_default();
    ctx.check(d.deploy.as_ref().is_some_and(|x| x.state == tp::DeployState::Retracting as i32), format!("retracting ({d:?})"))?;
    let back = f(&status(ctx)?["ut"]) + seconds + 1.0;
    let deadline = Instant::now() + Duration::from_secs(60);
    while f(&status(ctx)?["ut"]) < back {
        if Instant::now() > deadline {
            bail!("the SP-W did not fold");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselPower, id)])?;
    let pose = posed(ctx, id)?;
    ctx.check(
        panel(&ui, id, spw[0]).is_some_and(|d| d.deploy.is_some_and(|x| x.state == tp::DeployState::Folded as i32)) && pose.get(&spw[0]) == Some(&0.0),
        format!("folded again, on the server and in KSP ({:?})", pose.get(&spw[0])),
    )?;

    ctx.step("the test load drains the batteries under warp: the fuel cell starts at a fifth of their total and stops at four fifths");
    let (result, _) = ui.command(tp::command::Op::SetTestLoad(tp::SetTestLoad { part: core, on: true }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("test load on ({})", result.message))?;
    let total = |ui: &TopicProbe, ut: f64| -> f64 {
        ui.power.get(&id).into_iter().flat_map(|m| m.values()).filter_map(|p| p.battery.as_ref()).map(|b| {
            let r = b.charge.clone().unwrap_or_default();
            (r.value + r.rate * (ut - r.ut).max(0.0)).clamp(0.0, b.capacity)
        }).sum()
    };
    let capacity: f64 = ui.power.get(&id).into_iter().flat_map(|m| m.values()).filter_map(|p| p.battery.as_ref()).map(|b| b.capacity).sum();
    let start_ut = f(&status(ctx)?["ut"]);
    crate::nova_fleet::set_warp(ctx, 3)?;
    let (mut started, mut stopped): (Option<(f64, f64)>, Option<(f64, f64)>) = (None, None);
    let deadline = Instant::now() + Duration::from_secs(400);
    let mut was = false;
    while stopped.is_none() {
        if Instant::now() > deadline {
            bail!("the fuel cell did not cycle (started {started:?}, from UT {start_ut})");
        }
        ui = topics(ctx, &[(tp::TopicKind::VesselPower, id)])?;
        let on = ui.power.get(&id).and_then(|m| m.get(&cell)).and_then(|p| p.devices.iter().find(|d| d.kind == tp::PowerDeviceKind::FuelCell as i32)).is_some_and(|d| d.on);
        if on != was {
            // The batteries' ramps are anchored at the switch.
            let at = ui.power.get(&id).and_then(|m| m.values().filter_map(|p| p.battery.as_ref()).filter_map(|b| b.charge.as_ref()).map(|r| r.ut).reduce(f64::max)).unwrap_or(0.0);
            let level = total(&ui, at);
            if on { started = Some((at, level)) } else { stopped = Some((at, level)) }
            was = on;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    crate::nova_fleet::set_warp(ctx, 0)?;
    let (s, e) = (started.unwrap_or_default(), stopped.unwrap_or_default());
    ctx.metric("fuel_cell_on_off", format!("on at UT {:.0} at {:.4} of the total, off at UT {:.0} at {:.4}", s.0, s.1 / capacity, e.0, e.1 / capacity));
    ctx.check((s.1 / capacity - 0.2).abs() < 1e-3, format!("it started at a fifth of the batteries' total ({:.4})", s.1 / capacity))?;
    ctx.check((e.1 / capacity - 0.8).abs() < 1e-3, format!("and stopped at four fifths ({:.4})", e.1 / capacity))?;
    crate::nova::finish(ctx, log_from, warnings)
}

/// One sample of the flown vessel as the server's physics has it (its
/// newest snapshot): the UT, the force on it beyond gravity (its response
/// model's; in vacuum, the engines') and its mass, kilograms.
fn thrust_and_mass(ctx: &mut Ctx, id: u32) -> Result<(f64, f64, f64)> {
    let s = nova(ctx, "snapshot", json!({}))?;
    let r = &s["response"];
    if f(&r["vessel"]) as u32 != id {
        return Ok((f(&s["ut"]), 0.0, 0.0));
    }
    let force = crate::nova::vec3(&r["force"]);
    Ok((f(&s["ut"]), crate::nova::norm3(force), f(&r["mass"])))
}

/// Burn at full throttle until the vessel has given no thrust for a
/// second of game time after giving some; the delta-v the server's force
/// and mass give over the burn, by the trapezoid rule.
fn burn_out(ctx: &mut Ctx, id: u32, limit_s: u64) -> Result<f64> {
    let deadline = Instant::now() + Duration::from_secs(limit_s);
    let mut last = thrust_and_mass(ctx, id)?;
    let (mut dv, mut burnt, mut quiet_since) = (0.0, false, f64::NAN);
    loop {
        if Instant::now() > deadline {
            bail!("the stage did not burn out in {limit_s} s (delta-v so far {dv:.1} m/s)");
        }
        std::thread::sleep(Duration::from_millis(20));
        let now = thrust_and_mass(ctx, id)?;
        if now.0 > last.0 && now.2 > 0.0 && last.2 > 0.0 {
            dv += 0.5 * (last.1 / last.2 + now.1 / now.2) * (now.0 - last.0);
        }
        if now.1 > 0.0 {
            burnt = true;
            quiet_since = f64::NAN;
        } else if burnt && quiet_since.is_nan() {
            quiet_since = now.0;
        }
        last = now;
        if burnt && !quiet_since.is_nan() && now.0 - quiet_since > 1.0 {
            return Ok(dv);
        }
    }
}

/// Kerbin's index among the bodies KSP reports.
const KERBIN: u32 = 1;
/// The orbit editor/preview burns from: 2,400 km up, so that a burn
/// of the slice's whole delta-v in any direction stays far above the air.
const VACUUM_ORBIT_RADIUS_M: f64 = 3_000_000.0;

fn preview(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    ctx.step("build the slice craft in the editor");
    enter_editor(ctx)?;
    let core = pick(ctx, "probeCoreOcto.v2")?;
    let battery = add(ctx, "batteryBankMini", core, stack("bottom"))?[0];
    let upper_tank = add(ctx, "fuelTankSmallFlat", battery, stack("bottom"))?[0];
    let upper = add(ctx, "liquidEngine3.v2", upper_tank, stack("bottom"))?[0];
    let decoupler = add(ctx, "Decoupler.1", upper, stack("bottom"))?[0];
    let lower_tank = add(ctx, "fuelTank", decoupler, stack("bottom"))?[0];
    let lower = add(ctx, "liquidEngine2.v2", lower_tank, stack("bottom"))?[0];
    let doc = document(ctx)?;
    let stage_of = |part: u32| doc.stages.iter().position(|st| st.parts.contains(&part));
    let order = (stage_of(lower), stage_of(decoupler), stage_of(upper));
    ctx.check(order == (Some(0), Some(1), Some(2)), format!("the LV-T45 fires first, then the decoupler, then the LV-909 ({order:?})"))?;
    let previews: Vec<tp::StagePreview> = doc.stages.iter().map(|st| st.preview.clone().unwrap_or_default()).collect();
    ctx.metric("preview", previews.iter().map(|p| format!("{:.1} m/s TWR {:.2} over {:.1} s", p.delta_v, p.twr, p.burn_time)).collect::<Vec<_>>().join("; "));
    ctx.check(previews[0].delta_v > 0.0 && previews[0].twr > 1.0, format!("the first stage lifts off: {:?}", previews[0]))?;
    ctx.check(previews[1].delta_v == 0.0 && previews[1].twr == 0.0, "the decoupler's stage burns nothing and shows zero")?;
    ctx.check(previews[2].delta_v > 0.0, format!("the upper stage burns: {:?}", previews[2]))?;
    let budget = doc.power_budget.clone().unwrap_or_default();
    // The OKTO's 5 W and its wheel's 15 W against nothing; 360 kJ and 1.8 MJ.
    ctx.check(
        budget.generation == 0.0 && budget.consumption == 20.0 && budget.storage == 360_000.0 + 1_800_000.0,
        format!("the power budget is the parts' rated figures ({budget:?})"),
    )?;
    let _ = (core, upper_tank, lower_tank);

    ctx.step("put the document in a high orbit and fly it there");
    // No launch: the vessel measured is the document placed by DevPlace,
    // which needs no launch site. The editor is left by Nova's toolbar's
    // exit, for the space centre.
    synced(ctx)?;
    ui_command(ctx, editor_action(tp::EditorActionKind::Exit, 0), "the toolbar's exit is passed on")?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    wait_status(ctx, "the space centre's desired world", 30, |s| s["desired_applied"] == true && s["server_scene"] == "SceneSpaceCenter")?;
    // What is compared is resource flow and mass: the force the server's
    // physics applied over its mass against the preview's burn on the
    // solver. Burnt in vacuum, far
    // above the air, the measure depends on no force but thrust and on no
    // attitude, so SAS stays off whichever way the craft points.
    crate::nova_fleet::enter(ctx, "TRACKSTATION")?;
    let ut = f(&nova(ctx, "bodies", json!({"uts": []}))?["ut"]);
    let r = command_ok(
        ctx,
        "dev_place",
        "dev_place",
        json!({"craft": "", "name": "Preview", "body": KERBIN, "activate": true, "sma": VACUUM_ORBIT_RADIUS_M, "ecc": 0.0, "epoch": ut}),
    )?;
    let id = f(&r["vessel"]) as u32;
    crate::nova_fleet::enter(ctx, "FLIGHT")?;
    wait_vessels(ctx, "the placed craft under physics with the server's masses", 60, |v| vessel(v, id).is_ok_and(|x| crate::nova::in_physics(x) && x["server_mass"].is_number()))?;

    ctx.step("fly it: full throttle, staging as each stage's tanks run dry");
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let first = burn_out(ctx, id, 240)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let second = burn_out(ctx, id, 600)?;
    set_throttle(ctx, 0.0)?;
    ctx.metric("flown", format!("{first:.1} m/s, then {second:.1} m/s"));
    for (flown, p, what) in [(first, &previews[0], "the LV-T45's stage"), (second, &previews[2], "the LV-909's stage")] {
        let off = (flown - p.delta_v) / p.delta_v;
        ctx.check(off.abs() < 0.01, format!("{what}: flown {flown:.1} m/s, the preview said {:.1} m/s ({:+.2} %)", p.delta_v, off * 100.0))?;
    }
    crate::nova::finish(ctx, log_from, warnings)
}

// ---- editor/payload -----------------------------------------------------

/// The height and the width of the mesh NovaShapeModule drew for an editor
/// part, metres, through the C# evaluator; None while there is none.
fn shape_mesh(ctx: &mut Ctx, part: u32) -> Result<Option<(f64, f64)>> {
    let code = format!(
        "System.Linq.Enumerable.ToArray(System.Linq.Enumerable.Select(System.Linq.Enumerable.Where(System.Linq.Enumerable.First(EditorLogic.fetch.ship.parts, p => p.persistentId == {part}u).GetComponentsInChildren<UnityEngine.MeshFilter>(true), m => m.name == \"NovaShape\" && m.sharedMesh != null), m => new double[] {{ m.sharedMesh.bounds.size.y, m.sharedMesh.bounds.size.x }}))"
    );
    let out = nova(ctx, "eval", json!({"code": code, "depth": 3}))?;
    if out["error"].as_str().is_some_and(|e| !e.is_empty()) {
        bail!("the evaluation of the Payload's mesh failed: {}", out["error"]);
    }
    let v: Value = serde_json::from_str(out["json"].as_str().unwrap_or("null"))?;
    Ok(v.as_array().and_then(|a| a.first()).and_then(|m| Some((m.get(0)?.as_f64()?, m.get(1)?.as_f64()?))))
}

fn launch_draft(launcher: &str, payloads: &[&str]) -> tp::LaunchDraft {
    tp::LaunchDraft { launcher: launcher.into(), payloads: payloads.iter().map(|p| p.to_string()).collect(), ..Default::default() }
}

fn part_names(v: &Value) -> Vec<String> {
    v["parts"].as_array().map(|a| a.iter().map(|p| p["name"].as_str().unwrap_or("").to_string()).collect()).unwrap_or_default()
}

fn payload(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    enter_editor(ctx)?;
    let errors_from = ctx.driver.status()?["log"]["seq"].clone();

    ctx.step("a payload craft: a probe core, a small tank and an LV-909 on a Payload Adapter, saved as Lander");
    let core = pick(ctx, "probeCoreOcto.v2")?;
    let tank = add(ctx, "fuelTankSmallFlat", core, stack("bottom"))?[0];
    let engine = add(ctx, "liquidEngine3.v2", tank, stack("bottom"))?[0];
    let adapter = add(ctx, "NovaPayloadAdapter", engine, stack("bottom"))?[0];
    let (_, lander) = check_same(ctx, "the payload craft")?;
    ctx.check(lander.parts.len() == 4 && lander.parts.iter().any(|p| p.id == adapter && p.name == "NovaPayloadAdapter"), "four parts, the adapter under the engine")?;
    let adapter_mesh = wait_mesh(ctx, adapter, |h, _| h > 0.0)?;
    ctx.check((adapter_mesh.1 - 1.25).abs() < 0.01, format!("KSP draws the adapter from the server's shape: a ring {:.3} m across", adapter_mesh.1))?;
    editor_op(ctx, "editor_save", json!({"name": "Lander"}))?;
    let saved = state(ctx)?["last_save"] == "Lander";
    ctx.check(saved, "saved as Lander")?;

    ctx.step("a launcher: a tank and an LV-T45, a decoupler on the tank's top and a Payload on the decoupler, 3 m long; saved as Launcher");
    editor_op(ctx, "editor_new", json!({}))?;
    let lower_tank = pick(ctx, "fuelTank")?;
    let lower = add(ctx, "liquidEngine2.v2", lower_tank, stack("bottom"))?[0];
    let decoupler = add(ctx, "Decoupler.1", lower_tank, json!({"node": "top", "child_node": "bottom"}))?[0];
    let slot = add(ctx, "NovaPayload", decoupler, json!({"node": "top", "child_node": "bottom"}))?[0];
    let before = wait_mesh(ctx, slot, |h, _| h > 0.0)?;
    ctx.check((before.0 - 4.0).abs() < 0.01 && (before.1 - 2.5).abs() < 0.01, format!("the Payload is drawn at its default shape, 4 m long and 2.5 m across ({:.3} m, {:.3} m)", before.0, before.1))?;
    let dims = [("length_m".to_string(), 3.0)].into_iter().collect();
    ui_command(ctx, tp::command::Op::SetPartShape(tp::SetPartShape { part: slot, dims }), "the Payload is made 3 m long")?;
    let after = wait_mesh(ctx, slot, |h, _| (h - 3.0).abs() < 0.01)?;
    ctx.check((after.1 - 2.5).abs() < 0.01, format!("KSP redraws the Payload from the server's shape: its mesh is {:.3} m high and {:.3} m across", after.0, after.1))?;
    // The decoupler joined the craft after the engine and is given its own
    // stage by the default rule; the player puts the engine first.
    ui_command(ctx, tp::command::Op::SetPartStage(tp::SetPartStage { parts: vec![lower], to: Some(tp::set_part_stage::To::NewStageAt(0)), vessel: 0 }), "the LV-T45 is staged to fire first")?;
    let (_, launcher) = check_same(ctx, "the launcher")?;
    let stage_of = |part: u32| launcher.stages.iter().position(|st| st.parts.contains(&part));
    ctx.check(launcher.stages.len() == 2 && (stage_of(lower), stage_of(decoupler)) == (Some(0), Some(1)), format!("the LV-T45 fires first, then the decoupler ({:?})", (stage_of(lower), stage_of(decoupler))))?;
    editor_op(ctx, "editor_save", json!({"name": "Launcher"}))?;
    let saved = state(ctx)?["last_save"] == "Launcher";
    ctx.check(saved, "saved as Launcher")?;
    let listed = topics(ctx, &[(tp::TopicKind::CraftFiles, 0)])?;
    let names: BTreeSet<String> = listed.craft_files.as_ref().map(|c| c.crafts.iter().map(|c| c.name.clone()).collect()).unwrap_or_default();
    drop(listed);
    ctx.check(names.contains("Lander") && names.contains("Launcher"), format!("both are craft files on the server ({names:?})"))?;

    ctx.step("the space centre: the launch pad is Nova's");
    ui_command(ctx, editor_action(tp::EditorActionKind::Exit, 0), "the toolbar's exit is passed on")?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    wait_status(ctx, "the space centre's desired world", 30, |s| s["desired_applied"] == true && s["server_scene"] == "SceneSpaceCenter")?;
    let clicks = f(&nova(ctx, "pad_clicks", json!({}))?);
    nova(ctx, "pad_click", json!({}))?;
    let now = f(&nova(ctx, "pad_clicks", json!({}))?);
    ctx.check(now > clicks, format!("a click on the pad is Nova's ({clicks} -> {now}): it opens the Launch dialog"))?;

    ctx.step("the Launch dialog's draft: Launcher with Lander in its slot, then launched");
    let mut setup = topics(ctx, &[(tp::TopicKind::LaunchSetup, 0)])?;
    let draft = launch_draft("Launcher", &["Lander"]);
    let (result, _) = setup.command(tp::command::Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft.clone()) }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("the draft is set ({})", result.message))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let evaluated = loop {
        setup.sync()?;
        if let Some(s) = setup.launch_setup.clone().filter(|s| s.slots.first().is_some_and(|slot| slot.craft == "Lander")) {
            break s;
        }
        if Instant::now() > deadline {
            bail!("LAUNCH_SETUP never showed the draft: {:?}", setup.launch_setup);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let s0 = evaluated.slots[0].clone();
    ctx.metric("launch_setup", format!("{} slot(s); slot 0 {} m x {} m rated {} kg holding {:?} of {:.1} kg; {} stages, {:.1} kg; {:?}", evaluated.slots.len(), s0.diameter, s0.length, s0.rating_kg, s0.craft, s0.mass_kg, evaluated.stages.len(), evaluated.mass, evaluated.problem));
    ctx.check(evaluated.launchable && evaluated.problem.is_empty(), format!("it can be launched ({:?})", evaluated.problem))?;
    ctx.check(evaluated.slots.len() == 1 && s0.position == "top" && (s0.length - 3.0).abs() < 1e-9 && (s0.diameter - 2.5).abs() < 1e-9, "one slot, on top, 3 m long and 2.5 m across: the Payload as it was saved")?;
    ctx.check(s0.mass_kg > 0.0 && s0.mass_kg < s0.rating_kg && s0.outside.is_empty(), format!("Lander fits it: {:.1} kg of {:.0}, nothing outside ({:?})", s0.mass_kg, s0.rating_kg, s0.outside))?;
    // Only the number of stages: which piece the figures follow once a
    // decoupler has fired is a design gap (GitHub #167), and with a launcher
    // rooted at a tank it reaches back to the first stage's.
    ctx.check(evaluated.stages.len() == 3, format!("the composed vehicle has three stages: the launcher's two, then the payload's ({:?})", evaluated.stages.iter().map(|s| s.preview.clone().unwrap_or_default().twr).collect::<Vec<_>>()))?;
    let (result, _) = setup.command(tp::command::Op::LaunchMission(tp::LaunchMission { draft: Some(draft) }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("LaunchMission is accepted ({})", result.message))?;
    drop(setup);
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
    wait_status(ctx, "the flight scene's desired world", 30, |s| s["desired_applied"] == true)?;
    let vessels = wait_vessels(ctx, "the composed vessel under physics", 60, |v| {
        v["vessels"].as_array().is_some_and(|a| a.len() == 1 && crate::nova::in_physics(&a[0]) && a[0]["server_mass"].is_number())
    })?;
    let flown = vessels["vessels"][0].clone();
    let id = f(&flown["id"]) as u32;
    let names = part_names(&flown);
    ctx.metric("composed", names.join(", "));
    ctx.check(flown["active"] == true && flown["situation"] == "PRELAUNCH", "one vessel on the pad, the active one")?;
    ctx.check(!names.iter().any(|n| n == "NovaPayload" || n == "NovaPayloadAdapter"), "neither the Payload nor the adapter is in KSP's vessel: they are not flown")?;
    let mut want: Vec<&str> = vec!["probeCoreOcto.v2", "fuelTankSmallFlat", "liquidEngine3.v2", "Decoupler.1", "fuelTank", "liquidEngine2.v2"];
    want.sort_unstable();
    let mut have: Vec<&str> = names.iter().map(String::as_str).collect();
    have.sort_unstable();
    ctx.check(have == want, format!("it is the launcher with Lander on it: {have:?}"))?;
    let (mass, server_mass) = (f(&flown["mass"]), f(&flown["server_mass"]));
    ctx.check((mass - server_mass).abs() < 0.5 && (server_mass - evaluated.mass).abs() < 1.0, format!("KSP's mass is the server's, and the dialog's ({mass:.1} kg, {:.1} kg)", evaluated.mass))?;

    ctx.step("fly: the LV-T45 lifts it, then the decoupler drops the launcher");
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "lift-off", 30, |v| vessel(v, id).is_ok_and(|x| f(&x["altitude"]) > 90.0 && f(&x["drawn_thrust"]) > 0.0 && f(&x["altitude"]) > 120.0))?;
    // Coasting, so that the dropped stage does not run into the lander.
    set_throttle(ctx, 0.0)?;
    wait_vessels(ctx, "the LV-T45 to stop", 10, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) == 0.0))?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let two = wait_vessels(ctx, "two vessels after the decoupler", 30, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["exists"] == true)))?;
    let pieces: Vec<(u32, Vec<String>, bool)> = two["vessels"].as_array().unwrap().iter().map(|x| (f(&x["id"]) as u32, part_names(x), x["active"] == true)).collect();
    ctx.metric("pieces", format!("{pieces:?}"));
    let lander_piece = pieces.iter().find(|p| p.1.iter().any(|n| n == "liquidEngine3.v2"));
    let launcher_piece = pieces.iter().find(|p| p.1.iter().any(|n| n == "liquidEngine2.v2"));
    let ok = match (lander_piece, launcher_piece) {
        (Some(a), Some(b)) => {
            let mut a1: Vec<&str> = a.1.iter().map(String::as_str).collect();
            a1.sort_unstable();
            let mut b1: Vec<&str> = b.1.iter().map(String::as_str).collect();
            b1.sort_unstable();
            a.0 != b.0 && a1 == ["fuelTankSmallFlat", "liquidEngine3.v2", "probeCoreOcto.v2"] && b1 == ["Decoupler.1", "fuelTank", "liquidEngine2.v2"]
        }
        _ => false,
    };
    ctx.check(ok, "the payload's three parts are one vessel, the launcher with its decoupler the other")?;

    // Which piece is flown after a separation is a design gap (GitHub
    // #167): the server's choice is reported, and the lander is then asked
    // for as a player would switch to it.
    let lander_id = lander_piece.map(|p| p.0).unwrap_or(0);
    let active = pieces.iter().find(|p| p.2).map(|p| p.0);
    ctx.metric("active_after_separation", format!("{active:?} (the lander is {lander_id})"));
    ctx.step("the lander, switched to through the server, stages and burns");
    if active != Some(lander_id) {
        command_ok(ctx, "switch_to", "switch_to", json!({"vessel": lander_id}))?;
    }
    let flying = wait_vessels(ctx, "the lander to be the active vessel", 20, |v| vessel(v, lander_id).is_ok_and(|x| x["active"] == true && crate::nova::in_physics(x)))?;
    let others_active = flying["vessels"].as_array().map_or(0, |a| a.iter().filter(|x| x["active"] == true && f(&x["id"]) as u32 != lander_id).count());
    ctx.check(others_active == 0, "the lander is flown, and nothing else")?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let burning = wait_vessels(ctx, "the lander's engine to burn", 30, |v| vessel(v, lander_id).is_ok_and(|x| f(&x["drawn_thrust"]) > 0.0))?;
    let lv909 = vessel(&burning, lander_id)?["parts"].as_array().and_then(|a| a.iter().find(|p| p["name"] == "liquidEngine3.v2")).map_or(0.0, |p| f(&p["drawn_thrust"]));
    ctx.check(lv909 > 0.0, format!("its stage fires and the LV-909 burns ({lv909:.0} N)"))?;
    set_throttle(ctx, 0.0)?;

    // Leave no craft file behind for the scenarios that list them.
    let mut probe = topics(ctx, &[(tp::TopicKind::CraftFiles, 0)])?;
    for name in ["Lander", "Launcher"] {
        let (result, _) = probe.command(tp::command::Op::DeleteCraftFile(tp::DeleteCraftFile { name: name.into() }))?;
        ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("the craft file {name} is deleted ({})", result.message))?;
    }
    probe.sync()?;
    let left: Vec<String> = probe.craft_files.as_ref().map(|c| c.crafts.iter().map(|c| c.name.clone()).collect()).unwrap_or_default();
    ctx.check(!left.iter().any(|n| n == "Lander" || n == "Launcher"), format!("neither is listed any more ({left:?})"))?;
    drop(probe);

    let stock_errors = errors_since(ctx, &errors_from)?;
    ctx.check(stock_errors.is_empty(), format!("stock logged no error through all of it ({stock_errors:?})"))?;
    let problems = server_log_problems(ctx, log_from)?;
    ctx.check(problems.is_empty(), format!("no WARN or ERROR in the server log ({problems:?})"))?;
    finish(ctx, log_from, warnings)
}

/// Wait until NovaShapeModule's mesh of `part` (height, width) is as wanted.
fn wait_mesh(ctx: &mut Ctx, part: u32, want: impl Fn(f64, f64) -> bool) -> Result<(f64, f64)> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mesh = shape_mesh(ctx, part)?;
        if let Some((h, w)) = mesh.filter(|&(h, w)| want(h, w)) {
            return Ok((h, w));
        }
        if Instant::now() > deadline {
            bail!("the shape of part {part} was not drawn as expected: {mesh:?}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

// ---- editor/crew --------------------------------------------------------

/// A kerbal's mass, from the design (data/Crew/kerbal.toml).
const KERBAL_MASS_KG: f64 = 45.0;

const JEB: &str = "Jebediah Kerman";
const BILL: &str = "Bill Kerman";
const BOB: &str = "Bob Kerman";
const VAL: &str = "Valentina Kerman";

/// The kerbals KSP holds in the active vessel's parts, as "name@seat" in
/// each part's crew order, through the C# evaluator.
fn ksp_crew(ctx: &mut Ctx) -> Result<Vec<String>> {
    let code = "System.Linq.Enumerable.ToArray(System.Linq.Enumerable.Select(FlightGlobals.ActiveVessel.GetVesselCrew(), c => c.name + \"@\" + c.seatIdx))";
    let out = nova(ctx, "eval", json!({"code": code, "depth": 2}))?;
    if out["error"].as_str().is_some_and(|e| !e.is_empty()) {
        bail!("the evaluation of KSP's crew failed: {}", out["error"]);
    }
    let v: Value = serde_json::from_str(out["json"].as_str().unwrap_or("null"))?;
    Ok(v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default())
}

/// The seats of the vessel's one crewed part on VESSEL_CREW: (title,
/// console, kerbal) in seat order.
fn served_seats(ui: &TopicProbe, vessel: u32) -> Vec<(String, String, String)> {
    ui.crew
        .get(&vessel)
        .and_then(|c| c.parts.iter().find(|p| !p.seats.is_empty()))
        .map(|p| p.seats.iter().map(|s| (s.title.clone(), s.console.clone(), s.kerbal.as_ref().map(|k| k.name.clone()).unwrap_or_default())).collect())
        .unwrap_or_default()
}

fn wait_served_seats(ctx: &mut Ctx, vessel: u32, want: &[(&str, &str, &str)]) -> Result<Vec<(String, String, String)>> {
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselCrew, vessel)])?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        ui.sync()?;
        let seats = served_seats(&ui, vessel);
        let wanted: Vec<(String, String, String)> = want.iter().map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())).collect();
        if seats == wanted || Instant::now() > deadline {
            return Ok(seats);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The vessel's primary store of commands on VESSEL_COMMS.
fn primary_store(c: &tp::VesselComms) -> Option<tp::CommandStore> {
    c.stores.iter().find(|s| s.primary).cloned()
}

fn crew(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    enter_editor(ctx)?;
    let errors_from = ctx.driver.status()?["log"]["seq"].clone();

    ctx.step("a Mk1-3 pod on the slice stack, its OKTO an OKTO2 (the core with a store of commands): the OKTO2, a battery, a tank and an LV-909, a decoupler, a tank and an LV-T45");
    let pod = pick(ctx, "mk1-3pod")?;
    let core = add(ctx, "probeCoreOcto2.v2", pod, stack("bottom"))?[0];
    let battery = add(ctx, "batteryBankMini", core, stack("bottom"))?[0];
    let upper_tank = add(ctx, "fuelTankSmallFlat", battery, stack("bottom"))?[0];
    let upper = add(ctx, "liquidEngine3.v2", upper_tank, stack("bottom"))?[0];
    let decoupler = add(ctx, "Decoupler.1", upper, stack("bottom"))?[0];
    let lower_tank = add(ctx, "fuelTank", decoupler, stack("bottom"))?[0];
    let lower = add(ctx, "liquidEngine2.v2", lower_tank, stack("bottom"))?[0];
    let (_, doc) = check_same(ctx, "the crewed slice")?;
    let titles = |doc: &tp::EditorCraft| doc.parts.iter().find(|p| p.id == pod).map(|p| p.seat_titles.clone()).unwrap_or_default();
    ctx.check(titles(&doc) == ["Pilot", "Engineer", ""], format!("the pod's seats start titled by their consoles: Pilot, Engineer and untitled ({:?})", titles(&doc)))?;
    let stage_of = |part: u32| doc.stages.iter().position(|st| st.parts.contains(&part));
    ctx.check(stage_of(lower) == Some(0), format!("the LV-T45 fires first ({:?})", stage_of(lower)))?;

    ctx.step("the third seat is titled Scientist from the UI's channel");
    let doc = ui_command(ctx, tp::command::Op::SetSeatTitle(tp::SetSeatTitle { part: pod, seat: 2, title: "Scientist".into() }), "SetSeatTitle is accepted")?;
    ctx.check(titles(&doc) == ["Pilot", "Engineer", "Scientist"], format!("the document holds the title ({:?})", titles(&doc)))?;

    ctx.step("the Launch dialog's draft for the open document: the server's pre-fill");
    let mut setup = topics(ctx, &[(tp::TopicKind::LaunchSetup, 0)])?;
    let draft = launch_draft("", &[]);
    let (result, _) = setup.command(tp::command::Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft) }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("the draft is set ({})", result.message))?;
    let seats_of = |s: &tp::LaunchSetup| -> Vec<(u32, String, String, String)> {
        let mut rows: Vec<(u32, String, String, String)> = s.seats.iter().filter(|r| r.slot == 0 && r.part == pod).map(|r| (r.seat, r.title.clone(), r.console.clone(), r.kerbal.clone())).collect();
        rows.sort();
        rows
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let evaluated = loop {
        setup.sync()?;
        if let Some(s) = setup.launch_setup.clone().filter(|s| s.seats.len() == 3) {
            break s;
        }
        if Instant::now() > deadline {
            bail!("LAUNCH_SETUP never showed the pod's three seats: {:?}", setup.launch_setup);
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let rows = seats_of(&evaluated);
    ctx.metric("prefill", format!("{rows:?}"));
    ctx.check(evaluated.launchable && evaluated.problem.is_empty(), format!("it can be launched ({:?})", evaluated.problem))?;
    let want: Vec<(u32, String, String, String)> = [(0, "Pilot", "flight", JEB), (1, "Engineer", "engineering", BILL), (2, "Scientist", "", BOB)]
        .iter()
        .map(|&(i, t, c, k)| (i, t.to_string(), c.to_string(), k.to_string()))
        .collect();
    ctx.check(rows == want, "the pre-fill seats a kerbal of each title's trait: Jebediah the Pilot, Bill the Engineer, Bob the Scientist")?;
    ctx.check(evaluated.available.iter().any(|k| k.name == VAL), "Valentina is among the kerbals who can be picked")?;

    ctx.step("the player puts Valentina in the pilot's seat and launches");
    let pick_of = |seat: u32, kerbal: &str| tp::SeatPick { slot: 0, part: pod, seat, kerbal: kerbal.into() };
    let draft = tp::LaunchDraft { crew: vec![pick_of(0, VAL), pick_of(1, BILL), pick_of(2, BOB)], set_crew: true, ..launch_draft("", &[]) };
    let (result, _) = setup.command(tp::command::Op::SetLaunchDraft(tp::SetLaunchDraft { draft: Some(draft.clone()) }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("the picks are set ({})", result.message))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let picked = loop {
        setup.sync()?;
        let rows = setup.launch_setup.as_ref().map(seats_of).unwrap_or_default();
        if rows.first().is_some_and(|r| r.3 == VAL) || Instant::now() > deadline {
            break rows;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let kerbals: Vec<&str> = picked.iter().map(|r| r.3.as_str()).collect();
    ctx.check(kerbals == [VAL, BILL, BOB], format!("LAUNCH_SETUP shows the picks ({kerbals:?})"))?;
    let (result, _) = setup.command(tp::command::Op::LaunchMission(tp::LaunchMission { draft: Some(draft) }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("LaunchMission is accepted ({})", result.message))?;
    drop(setup);
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
    wait_status(ctx, "the flight scene's desired world", 30, |s| s["desired_applied"] == true)?;
    let vessels = wait_vessels(ctx, "the crewed vessel under physics", 60, |v| {
        v["vessels"].as_array().is_some_and(|a| a.len() == 1 && crate::nova::in_physics(&a[0]) && a[0]["server_mass"].is_number())
    })?;
    let flown = vessels["vessels"][0].clone();
    let id = f(&flown["id"]) as u32;
    ctx.check(flown["active"] == true && flown["situation"] == "PRELAUNCH" && flown["controllable"] == true, "one vessel on the pad, active and controllable")?;

    ctx.step("seated: KSP's vessel and VESSEL_CREW");
    let aboard = ksp_crew(ctx)?;
    ctx.metric("ksp_crew", format!("{aboard:?}"));
    let seated = [format!("{VAL}@0"), format!("{BILL}@1"), format!("{BOB}@2")];
    ctx.check(aboard == seated, format!("KSP holds the three in the pod, each in the seat the server gave ({aboard:?})"))?;
    let want_seats = [("Pilot", "flight", VAL), ("Engineer", "engineering", BILL), ("Scientist", "", BOB)];
    let served = wait_served_seats(ctx, id, &want_seats)?;
    ctx.check(
        served.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect::<Vec<_>>() == want_seats,
        format!("VESSEL_CREW: Valentina at Flight Controls, Bill at the engineering console, Bob in the Scientist's seat ({served:?})"),
    )?;

    ctx.step("authority is the pilot's: the engine burns and the OKTO2's store spends nothing");
    let mut comms = topics(ctx, &[(tp::TopicKind::VesselComms, id)])?;
    // The store refills from home on the pad; wait for it to be full, so
    // that any spending shows as a store below its capacity.
    let deadline = Instant::now() + Duration::from_secs(90);
    let store = loop {
        comms.sync()?;
        let ut = f(&ctx.driver.status()?["ut"]);
        if let Some(s) = comms.comms.get(&id).and_then(primary_store) {
            if let Some(held) = &s.held {
                if nova_scripted_client::topics::sample(held, ut) >= s.capacity - 0.5 {
                    break s;
                }
            }
        }
        if Instant::now() > deadline {
            bail!("the OKTO2's store did not fill: {:?}", comms.comms.get(&id));
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let c = comms.comms.get(&id).cloned().unwrap_or_default();
    ctx.check(c.authority && c.authority_source == "pilot", format!("VESSEL_COMMS: authority, from the pilot ({}, {:?})", c.authority, c.authority_source))?;
    let from = comms.messages.len();
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let burning = wait_vessels(ctx, "the LV-T45 to burn", 30, |v| {
        vessel(v, id).is_ok_and(|x| x["parts"].as_array().is_some_and(|a| a.iter().any(|p| p["name"] == "liquidEngine2.v2" && f(&p["drawn_thrust"]) > 0.0)))
    })?;
    let thrust = f(&vessel(&burning, id)?["drawn_thrust"]);
    ctx.check(thrust > 0.0, format!("full throttle and staged: the LV-T45 burns ({thrust:.0} N)"))?;
    // Watch the store for a while, every update it gets.
    let t0 = f(&ctx.driver.status()?["ut"]);
    let deadline = Instant::now() + Duration::from_secs(30);
    while f(&ctx.driver.status()?["ut"]) < t0 + 2.0 && Instant::now() < deadline {
        comms.sync()?;
        std::thread::sleep(Duration::from_millis(30));
    }
    set_throttle(ctx, 0.0)?;
    std::thread::sleep(Duration::from_millis(500));
    comms.sync()?;
    let lowest = comms.messages[from..]
        .iter()
        .flat_map(|m| m.events.iter())
        .filter_map(|e| match &e.kind {
            Some(tp::server_event::Kind::Data(d)) => match &d.payload {
                Some(tp::topic_data::Payload::Comms(c)) if c.vessel == id => primary_store(c).and_then(|s| s.held.map(|h| nova_scripted_client::topics::sample(&h, h.ut))),
                _ => None,
            },
            _ => None,
        })
        .fold(f64::INFINITY, f64::min);
    ctx.metric("store_after_throttle", format!("capacity {:.0} B, lowest published {lowest:.1} B", store.capacity));
    ctx.check(lowest == f64::INFINITY || lowest >= store.capacity - 0.5, format!("the throttle up and down spent no stored commands: the store never fell below its capacity ({lowest:.1} of {:.0} B)", store.capacity))?;
    let c = comms.comms.get(&id).cloned().unwrap_or_default();
    ctx.check(c.authority_source == "pilot", format!("still the pilot's authority ({:?})", c.authority_source))?;
    drop(comms);
    let _ = (upper, upper_tank, lower_tank, decoupler);

    ctx.step("revert to launch: everyone in the same seat");
    let epoch = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "stock_revert", "revert_to_launch", json!({}))?;
    wait_status(ctx, "the launch state to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    // KSP does not judge a puppet's situation: the server's.
    ctx.wait(&["flight_ready==true"], 60)?;
    let situation = crate::nova::server_situation(ctx, id)?;
    ctx.check(situation == tp::Situation::Prelaunch, format!("before its launch again, by the server's say ({situation:?})"))?;
    wait_vessels(ctx, "the vessel back on the pad under physics", 60, |v| vessel(v, id).is_ok_and(|x| crate::nova::in_physics(x) && x["server_mass"].is_number()))?;
    let aboard = ksp_crew(ctx)?;
    ctx.check(aboard == seated, format!("KSP holds the same three in the same seats ({aboard:?})"))?;
    let served = wait_served_seats(ctx, id, &want_seats)?;
    ctx.check(
        served.iter().map(|(a, b, c)| (a.as_str(), b.as_str(), c.as_str())).collect::<Vec<_>>() == want_seats,
        format!("VESSEL_CREW after the revert: Valentina still at Flight Controls ({served:?})"),
    )?;

    let stock_errors = errors_since(ctx, &errors_from)?;
    ctx.check(stock_errors.is_empty(), format!("stock logged no error through all of it ({stock_errors:?})"))?;
    let problems = server_log_problems(ctx, log_from)?;
    ctx.check(problems.is_empty(), format!("no WARN or ERROR in the server log ({problems:?})"))?;
    finish(ctx, log_from, warnings)
}
