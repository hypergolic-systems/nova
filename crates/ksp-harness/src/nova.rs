//! Scenarios for Nova.Client: KSP as a client of nova-server
//! (docs/architecture.md, milestone 4).
//!
//! They need an install with Nova.Client in it (`just harness-nova`). Each
//! asserts on both sides: KSP's, through the driver's `nova` command
//! (mod/Nova.Client/TestHooks.cs) and its stock commands; and the server's,
//! through the topic channel as the UI sees it and through the save file it
//! writes.
//!
//! The expected numbers are stock's, written out here rather than read from
//! the game, so that a mistake in the server's reading of the part configs
//! (crates/nova-server/src/defs.rs) shows up as a failed check.

use crate::scenario::{Ctx, Scenario};
use anyhow::{anyhow, bail, Context, Result};
use nova_proto::save as pb;
use nova_proto::topics as tp;
use nova_scripted_client::topics::{sample, TopicProbe};
use prost::Message as _;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "nova-connect",
        about: "the mod starts nova-server on KSP's GameData, handshakes, reports what KSP loaded (which is what the server read), and exchanges frames; KSP's save path writes nothing",
        run: connect,
    },
    Scenario {
        name: "nova-scenes",
        about: "every scene change is granted by the server, and KSP moves between scenes on a Game that exists only in memory",
        run: scenes,
    },
    Scenario {
        name: "nova-launch",
        about: "launch through the server: the craft is materialised from the server's definition with the server's ids, stock behaviour off",
        run: launch,
    },
    Scenario {
        name: "nova-burn",
        about: "fly under server-computed thrust and mass; burn the booster tank to exact depletion",
        run: burn,
    },
    Scenario {
        name: "nova-stage",
        about: "stage: the server splits its world and sends Separate with the result; KSP carries it out and takes the ids; a quicksave in the window; parts and mass conserved",
        run: stage,
    },
    Scenario {
        name: "nova-breakage",
        about: "parts destroyed by KSP (a leaf, a part mid-tree, a vessel's root) reach the server as explicit events, and both sides hold the same pieces",
        run: breakage,
    },
    Scenario {
        name: "nova-crash",
        about: "a hard landing: destroyed parts and broken joints reach the server as events, and both sides end with the same wreckage",
        run: crash,
    },
    Scenario {
        name: "nova-saves",
        about: "quicksave, quickload (part trees reused), quickload across a staging (rebuilt), revert to launch",
        run: saves,
    },
    Scenario {
        name: "nova-no-server",
        about: "(start KSP with NOVA_SERVER_BIN pointing nowhere, and --allow-log-errors) a server that cannot start is reported to the player, and the game stays stock",
        run: no_server,
    },
    Scenario {
        name: "nova-mismatch",
        about: "(start KSP with NOVA_GAMEDATA pointing at a GameData whose FL-T400 config was edited, and --allow-log-errors) the server's part definitions are not what KSP loaded: no game starts, and the player is told which file",
        run: mismatch,
    },
    Scenario {
        name: "nova-server-lost",
        about: "(run it last, with --allow-log-errors) the server dies in flight: the game is paused and the player is told",
        run: server_lost,
    },
];

// ---- What stock's configs say about the slice's craft ----------------------

/// (part name, dry mass kg), top of the stack first.
const CRAFT: &[(&str, f64)] = &[
    ("probeCoreOcto.v2", 100.0),
    ("batteryBankMini", 10.0),
    ("fuelTankSmallFlat", 62.5),
    ("liquidEngine3.v2", 500.0),
    ("Decoupler.1", 40.0),
    ("fuelTank", 250.0),
    ("liquidEngine2.v2", 1500.0),
];
/// kg per unit of LiquidFuel and of Oxidizer.
const DENSITY: f64 = 5.0;
/// FL-T400: units of LiquidFuel and Oxidizer. FL-T100: 45 and 55.
const BOOSTER_LF: f64 = 180.0;
const BOOSTER_OX: f64 = 220.0;
const UPPER_PROPELLANT_KG: f64 = 500.0;
const BOOSTER_PROPELLANT_KG: f64 = (BOOSTER_LF + BOOSTER_OX) * DENSITY;
/// LV-T45: newtons and vacuum Isp. LV-909: 60 kN.
const BOOSTER_THRUST: f64 = 215_000.0;
const BOOSTER_ISP: f64 = 320.0;
const UPPER_THRUST: f64 = 60_000.0;
const G0: f64 = 9.80665;
const PAD_LATITUDE: f64 = -0.0972;
const PAD_LONGITUDE: f64 = -74.5577;
/// KSP's physics step, seconds.
const DT: f64 = 0.02;

fn dry_mass() -> f64 {
    CRAFT.iter().map(|(_, m)| m).sum()
}

fn wet_mass() -> f64 {
    dry_mass() + UPPER_PROPELLANT_KG + BOOSTER_PROPELLANT_KG
}

fn booster_mass_flow() -> f64 {
    BOOSTER_THRUST / (BOOSTER_ISP * G0)
}

// ---- Helpers ---------------------------------------------------------------

fn nova(ctx: &mut Ctx, op: &str, mut args: Value) -> Result<Value> {
    args["op"] = json!(op);
    ctx.call("nova", args)
}

fn status(ctx: &mut Ctx) -> Result<Value> {
    nova(ctx, "status", json!({}))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

fn vec3(v: &Value) -> [f64; 3] {
    [f(&v[0]), f(&v[1]), f(&v[2])]
}

fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Poll `nova status` until `done`.
fn wait_status(ctx: &mut Ctx, what: &str, secs: u64, mut done: impl FnMut(&Value) -> bool) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        ctx.ksp.check_alive()?;
        let s = status(ctx)?;
        if done(&s) {
            return Ok(s);
        }
        if s["state"] == "Failed" {
            bail!("waiting for {what}: the link to nova-server failed: {}", s["failure"]);
        }
        if Instant::now() > deadline {
            bail!("timed out after {secs} s waiting for {what}; nova status: {s}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// As [`wait_status`], for scenarios in which the link failing is the point.
fn wait_status_any(ctx: &mut Ctx, what: &str, secs: u64, mut done: impl FnMut(&Value) -> bool) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        ctx.ksp.check_alive()?;
        let s = status(ctx)?;
        if done(&s) {
            return Ok(s);
        }
        if Instant::now() > deadline {
            bail!("timed out after {secs} s waiting for {what}; nova status: {s}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Poll `nova vessels` until `done`.
fn wait_vessels(ctx: &mut Ctx, what: &str, secs: u64, mut done: impl FnMut(&Value) -> bool) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        ctx.ksp.check_alive()?;
        let v = nova(ctx, "vessels", json!({}))?;
        if done(&v) {
            return Ok(v);
        }
        if Instant::now() > deadline {
            bail!("timed out after {secs} s waiting for {what}; nova vessels: {v}");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Send a command through the hooks and wait for the server's result.
fn command(ctx: &mut Ctx, op: &str, record: &str, args: Value) -> Result<Value> {
    let before = f(&status(ctx)?["commands"][record]["id"]);
    nova(ctx, op, args)?;
    let s = wait_status(ctx, &format!("the result of {record}"), 30, |s| {
        let c = &s["commands"][record];
        c["done"] == true && f(&c["id"]) != before
    })?;
    Ok(s["commands"][record].clone())
}

fn command_ok(ctx: &mut Ctx, op: &str, record: &str, args: Value) -> Result<Value> {
    let result = command(ctx, op, record, args)?;
    if result["ok"] != true {
        bail!("{record} was refused: {result}");
    }
    Ok(result)
}

fn probe(ctx: &mut Ctx) -> Result<TopicProbe> {
    let s = status(ctx)?;
    let url = s["topics_url"].as_str().ok_or_else(|| anyhow!("no topic URL in nova status"))?;
    let token = s["topics_token"].as_str().unwrap_or("");
    TopicProbe::connect(url, token).context("connecting to the topic channel")
}

/// A fresh connection to the topic channel with these topics subscribed and
/// up to date. A probe is not kept across a long wait: the server drops a
/// topic connection it has heard nothing from for 30 s.
fn topics(ctx: &mut Ctx, subscriptions: &[(tp::TopicKind, u32)]) -> Result<TopicProbe> {
    let mut ui = probe(ctx)?;
    for (kind, id) in subscriptions {
        ui.subscribe(*kind, *id)?;
    }
    ui.sync()?;
    Ok(ui)
}

/// Every file below `dir`.
fn files_under(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(d) = pending.pop() {
        for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found
}

/// The server log's WARN and ERROR lines from `from_line` on.
fn server_log_problems(ctx: &mut Ctx, from_line: usize) -> Result<Vec<String>> {
    let s = status(ctx)?;
    let path = s["server_log"].as_str().ok_or_else(|| anyhow!("no server log path"))?;
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    Ok(text
        .lines()
        .skip(from_line)
        .filter(|line| {
            serde_json::from_str::<Value>(line).map(|v| v["level"] == "WARN" || v["level"] == "ERROR").unwrap_or(true)
        })
        .map(str::to_string)
        .collect())
}

fn server_log_lines(ctx: &mut Ctx) -> Result<usize> {
    let s = status(ctx)?;
    let path = s["server_log"].as_str().ok_or_else(|| anyhow!("no server log path"))?;
    Ok(std::fs::read_to_string(path).map(|t| t.lines().count()).unwrap_or(0))
}

/// What every scenario ends with: neither side complained.
fn finish(ctx: &mut Ctx, log_from: usize, warnings_before: f64) -> Result<()> {
    let s = status(ctx)?;
    ctx.check(s["errors"] == 0, "the mod logged no errors")?;
    let warnings = f(&s["warnings"]) - warnings_before;
    ctx.check(warnings == 0.0, format!("the mod logged no warnings ({warnings} found)"))?;
    ctx.check(s["event_failures"] == 0, "the server accepted every event the mod sent")?;
    let problems = server_log_problems(ctx, log_from)?;
    for p in &problems {
        println!("    server log: {p}");
    }
    ctx.check(problems.is_empty(), "no WARN or ERROR in the server log")?;
    Ok(())
}

/// Main menu, Nova in charge.
fn ready(ctx: &mut Ctx) -> Result<Value> {
    wait_status(ctx, "Nova to take charge (handshake and install check)", 60, |s| s["active"] == true)
}

/// A new game on the server, and KSP in the space centre it asks for.
fn new_game(ctx: &mut Ctx) -> Result<()> {
    ready(ctx)?;
    command_ok(ctx, "new_game", "new_game", json!({"title": "Harness"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    wait_status(ctx, "the space centre's desired world to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > 0.0)?;
    Ok(())
}

/// The slice craft on the pad, under physics. Returns the server's vessel id.
fn to_pad(ctx: &mut Ctx) -> Result<u32> {
    new_game(ctx)?;
    let result = command_ok(ctx, "launch", "launch", json!({"craft": "slice"}))?;
    let id = f(&result["vessel"]) as u32;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
    wait_status(ctx, "the flight scene's desired world to be applied", 30, |s| s["desired_applied"] == true)?;
    wait_vessels(ctx, "the server's mass for every part", 30, |v| {
        v["vessels"].as_array().is_some_and(|a| a.len() == 1 && a[0]["server_mass"].is_number() && a[0]["packed"] == false)
    })?;
    Ok(id)
}

fn vessel<'a>(vessels: &'a Value, id: u32) -> Result<&'a Value> {
    vessels["vessels"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["id"] == id))
        .ok_or_else(|| anyhow!("no vessel {id} in {vessels}"))
}

fn part_ids(vessel: &Value) -> Vec<u32> {
    vessel["parts"].as_array().map(|a| a.iter().map(|p| f(&p["id"]) as u32).collect()).unwrap_or_default()
}

fn part_objects(vessel: &Value) -> Vec<(u32, i64)> {
    vessel["parts"]
        .as_array()
        .map(|a| a.iter().map(|p| (f(&p["id"]) as u32, p["object"].as_i64().unwrap_or(0))).collect())
        .unwrap_or_default()
}

/// Both sides agree on the mass of a vessel, and it is `expected`.
fn check_mass(ctx: &mut Ctx, v: &Value, expected: f64, what: &str) -> Result<()> {
    let (ksp, server) = (f(&v["mass"]), f(&v["server_mass"]));
    ctx.check((ksp - server).abs() < 0.5, format!("{what}: KSP's mass is the server's ({ksp:.2} kg, {server:.2} kg)"))?;
    ctx.check((ksp - expected).abs() < 0.5, format!("{what}: the mass is {expected:.1} kg ({ksp:.2})"))?;
    Ok(())
}

/// Stock behaviour is off: one Nova module per part, no stock resources.
fn check_stock_off(ctx: &mut Ctx, v: &Value) -> Result<()> {
    let parts = v["parts"].as_array().cloned().unwrap_or_default();
    let clean = parts.iter().all(|p| p["modules"] == json!(["NovaPartModule"]) && p["resources"] == 0 && p["state"] != "ACTIVE");
    ctx.check(clean, "every part has the Nova module and nothing else: no stock module, no stock resource, never activated by stock staging")
}

fn set_throttle(ctx: &mut Ctx, value: f64) -> Result<()> {
    ctx.call("throttle", json!({"value": value}))?;
    Ok(())
}

/// Sample the active vessel at the first physics frame at or after `ut`.
fn sample_at(ctx: &mut Ctx, ut: f64) -> Result<Value> {
    let before = nova(ctx, "samples", json!({}))?.as_array().map_or(0, Vec::len);
    nova(ctx, "watch", json!({"ut": ut}))?;
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        ctx.ksp.check_alive()?;
        let samples = nova(ctx, "samples", json!({}))?;
        if let Some(s) = samples.as_array().filter(|a| a.len() > before).and_then(|a| a.last()) {
            return Ok(s.clone());
        }
        if Instant::now() > deadline {
            bail!("no sample at UT {ut}");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Altitude the vessel had at exactly `wanted_ut`, to first order.
fn altitude_at_wanted(s: &Value) -> f64 {
    f(&s["altitude"]) - f(&s["vertical_speed"]) * (f(&s["ut"]) - f(&s["wanted_ut"]))
}

fn save_path(ctx: &mut Ctx, name: &str) -> Result<PathBuf> {
    let s = status(ctx)?;
    let dir = s["data_dir"].as_str().ok_or_else(|| anyhow!("no data directory in nova status"))?;
    Ok(PathBuf::from(dir).join("saves").join(format!("{name}.nvs")))
}

fn read_save(ctx: &mut Ctx, name: &str) -> Result<pb::SaveFile> {
    let path = save_path(ctx, name)?;
    let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    pb::SaveFile::decode(bytes.as_slice()).context("decoding the save")
}

/// Saved attitude and angular velocity of a vessel's root part.
fn saved_attitude(save: &pb::SaveFile, vessel: u32) -> Result<([f64; 4], [f64; 3])> {
    let v = save
        .vessels
        .iter()
        .find(|v| v.structure.as_ref().is_some_and(|s| s.persistent_id == vessel))
        .ok_or_else(|| anyhow!("vessel {vessel} is not in the save"))?;
    let k = v.state.as_ref().and_then(|s| s.flight.as_ref()).and_then(|f| f.kinematics.as_ref()).ok_or_else(|| anyhow!("no kinematics saved"))?;
    let q = k.rotation.as_ref().map_or([f64::NAN; 4], |q| [q.x, q.y, q.z, q.w]);
    let w = k.angular_velocity.as_ref().map_or([f64::NAN; 3], |v| [v.x, v.y, v.z]);
    Ok((q, w))
}

fn saved_kinematics(save: &pb::SaveFile, vessel: u32) -> Result<([f64; 3], [f64; 3])> {
    let v = save
        .vessels
        .iter()
        .find(|v| v.structure.as_ref().is_some_and(|s| s.persistent_id == vessel))
        .ok_or_else(|| anyhow!("vessel {vessel} is not in the save"))?;
    let k = v.state.as_ref().and_then(|s| s.flight.as_ref()).and_then(|f| f.kinematics.as_ref()).ok_or_else(|| anyhow!("no kinematics saved"))?;
    let v3 = |v: &Option<pb::Vec3D>| v.as_ref().map_or([f64::NAN; 3], |v| [v.x, v.y, v.z]);
    Ok((v3(&k.position), v3(&k.velocity)))
}

// ---- (a) and (b): lifecycle, catalogue, frames, saves a no-op ---------------

fn connect(ctx: &mut Ctx) -> Result<()> {
    ctx.step("waiting for Nova to take charge");
    let s = ready(ctx)?;
    let log_from = 0;
    ctx.check(s["state"] == "Up" && s["server_running"] == true, "the mod started nova-server and completed the handshake")?;
    ctx.check(f(&s["server_pid"]) > 0.0 && s["topics_url"].as_str().is_some_and(|u| u.starts_with("ws://127.0.0.1:")), "the server announced itself and its topic channel")?;
    ctx.step(format!("  server pid {} control {} topics {} build {}", s["server_pid"], s["control"], s["topics_url"], s["server_build"]));
    ctx.check(s["install_accepted"] == true && s["install_mismatches"] == json!([]), "what KSP loaded is what the server read from the same GameData: the install check passed")?;
    let gamedata = ctx.ksp.ksp_dir.join("GameData");
    ctx.check(s["gamedata"].as_str().is_some_and(|g| std::path::Path::new(g) == gamedata), format!("the server was given this KSP's GameData ({})", gamedata.display()))?;
    let mut simulated: Vec<String> = s["simulated_parts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    simulated.sort();
    let mut expected: Vec<String> = CRAFT.iter().map(|c| c.0.to_string()).collect();
    expected.sort();
    ctx.check(simulated == expected, format!("the server named the parts it simulates, and stock modules were removed from exactly those prefabs ({})", simulated.len()))?;
    let log = std::fs::read_to_string(s["server_log"].as_str().unwrap_or("")).unwrap_or_default();
    let read = log.lines().find(|l| l.contains("KSP loaded what the server read")).map(str::to_string);
    ctx.step(format!("  server: {}", read.as_deref().unwrap_or("(no install line in the server log)")));
    ctx.check(read.is_some_and(|l| l.contains("(7 simulated)") && l.contains("bodies from KSP")), "the server read its part definitions from the config files; KSP sent it none, only the bodies")?;

    let info = ctx.call("info", json!({}))?;
    let assemblies: Vec<String> = info["assemblies"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    ctx.check(assemblies.iter().any(|a| a == "Nova.Client") && !assemblies.iter().any(|a| a == "Nova"), "Nova.Client is loaded and the old Nova mod is not")?;

    ctx.step("the topic channel, as the UI would use it");
    let mut ui = probe(ctx)?;
    ui.subscribe(tp::TopicKind::Clock, 0)?;
    ui.subscribe(tp::TopicKind::Session, 0)?;
    ui.sync()?;
    ctx.check(ui.clock.is_some(), "the token the mod was given opens the topic channel")?;

    ctx.step("a new game: the server sends the space centre and KSP goes there");
    new_game(ctx)?;
    let s = status(ctx)?;
    ctx.check(s["server_scene"] == "SceneSpaceCenter", "the scene KSP is in is the one the server sent")?;
    ui.sync()?;
    ctx.check(ui.session.is_some_and(|x| x.scene == tp::Scene::SpaceCenter as i32), "the server's session topic says space centre")?;

    ctx.step("frames with no vessels: the server's clock follows KSP's");
    nova(ctx, "reset_measurements", json!({}))?;
    let a = status(ctx)?;
    std::thread::sleep(Duration::from_secs(3));
    let b = status(ctx)?;
    let sent = f(&b["frames"]) - f(&a["frames"]);
    let ut_passed = f(&b["ut"]) - f(&a["ut"]);
    ctx.check((sent - ut_passed / DT).abs() <= 3.0, format!("one FrameInput per physics frame ({sent} frames in {ut_passed:.2} s of UT)"))?;
    ctx.check(f(&b["seq"]) - f(&b["last_output_seq"]) <= 3.0, "every frame is answered within a few frames")?;
    ctx.check(b["stale_frames"] == a["stale_frames"], "no frame was answered as stale")?;
    let now = ui.sync()?;
    let ksp_ut = f(&status(ctx)?["ut"]);
    let server_ut = ui.ut_at(now).unwrap_or(f64::NAN);
    ctx.check((server_ut - ksp_ut).abs() < 0.5, format!("the clock topic's UT is KSP's ({server_ut:.2} vs {ksp_ut:.2})"))?;
    ctx.metric("ksc_frame_cost_mean_us", format!("{:.1}", f(&b["frame_cost_mean_us"])));
    ctx.metric("ksc_frame_cost_max_us", format!("{:.1}", f(&b["frame_cost_max_us"])));
    ctx.metric("ksc_lag_frames_mean", format!("{:.2}", f(&b["lag_mean_frames"])));

    ctx.step("KSP's own save path is a no-op");
    let written = nova(ctx, "stock_save", json!({}))?;
    ctx.check(written == "", "GamePersistence.SaveGame returns without writing")?;
    ctx.check(files_under(&ctx.ksp.ksp_dir.join("saves").join("Nova")).is_empty(), "there is no persistent.sfs, nor any other file in KSP's save folder")?;

    finish(ctx, log_from, 0.0)
}

// ---- Scenes: the minimal stock Game ------------------------------------------

/// Ask for a scene the way stock does (HighLogic.LoadScene), and check that
/// KSP gets there because the server said so, with the clock unbroken.
fn go(ctx: &mut Ctx, ui: &mut TopicProbe, driver_scene: &str, server_scene: &str, topic_scene: tp::Scene) -> Result<()> {
    let before = status(ctx)?;
    if driver_scene == "EDITOR" {
        nova(ctx, "stock_editor", json!({}))?;
    } else {
        ctx.call("scene", json!({"name": driver_scene}))?;
    }
    ctx.wait(&[&format!("scene=={driver_scene}"), "transitioning==false"], 180)?;
    let s = wait_status(ctx, "the scene's desired world to be applied", 30, |s| s["desired_applied"] == true && s["server_scene"] == server_scene)?;
    ui.sync()?;
    ctx.check(ui.session.is_some_and(|x| x.scene == topic_scene as i32), format!("{driver_scene}: KSP is there and the server's session says so"))?;
    ctx.check(s["epoch"] == before["epoch"], format!("{driver_scene}: a scene change is not a new timeline"))?;
    if driver_scene != "EDITOR" && driver_scene != "MAINMENU" {
        std::thread::sleep(Duration::from_millis(500));
        let later = status(ctx)?;
        ctx.check(f(&later["ut"]) > f(&before["ut"]) && f(&later["frames"]) > f(&s["frames"]), format!("{driver_scene}: UT carries on from {:.2} and frames flow", f(&before["ut"])))?;
        let now = ui.sync()?;
        let (server_ut, ksp_ut) = (ui.ut_at(now).unwrap_or(f64::NAN), f(&status(ctx)?["ut"]));
        ctx.check((server_ut - ksp_ut).abs() < 0.5, format!("{driver_scene}: the server's clock is KSP's ({server_ut:.2}, {ksp_ut:.2})"))?;
    }
    Ok(())
}

fn scenes(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    let mut ui = topics(ctx, &[(tp::TopicKind::Clock, 0), (tp::TopicKind::Session, 0), (tp::TopicKind::Vessels, 0)])?;

    ctx.step("space centre -> tracking station -> space centre -> editor -> space centre");
    go(ctx, &mut ui, "TRACKSTATION", "SceneTrackingStation", tp::Scene::TrackingStation)?;
    go(ctx, &mut ui, "SPACECENTER", "SceneSpaceCenter", tp::Scene::SpaceCenter)?;
    go(ctx, &mut ui, "EDITOR", "SceneEditor", tp::Scene::Editor)?;
    go(ctx, &mut ui, "SPACECENTER", "SceneSpaceCenter", tp::Scene::SpaceCenter)?;

    ctx.step("launch, leave the flight for the space centre, and come back to the tracking station");
    let result = command_ok(ctx, "launch", "launch", json!({"craft": "slice"}))?;
    let id = f(&result["vessel"]) as u32;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
    wait_status(ctx, "the flight scene's desired world to be applied", 30, |s| s["desired_applied"] == true)?;
    go(ctx, &mut ui, "SPACECENTER", "SceneSpaceCenter", tp::Scene::SpaceCenter)?;
    ctx.check(ui.vessels.contains_key(&id), "the vessel left on the pad is still in the server's world")?;
    let vessels = ctx.call("vessels", json!({}))?;
    ctx.check(vessels.as_array().is_some_and(Vec::is_empty), "and KSP holds no vessel objects outside flight")?;
    go(ctx, &mut ui, "TRACKSTATION", "SceneTrackingStation", tp::Scene::TrackingStation)?;

    ctx.step("and out to the main menu");
    go(ctx, &mut ui, "MAINMENU", "SceneMainMenu", tp::Scene::MainMenu)?;

    ctx.check(files_under(&ctx.ksp.ksp_dir.join("saves").join("Nova")).is_empty(), "through all of it KSP wrote no file to its save folder")?;
    finish(ctx, log_from, warnings)
}

// ---- (c): launch through the server, materialise ----------------------------

fn launch(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let wall = Instant::now();
    let id = to_pad(ctx)?;
    ctx.metric("new_game_to_pad_under_physics_s", format!("{:.1}", wall.elapsed().as_secs_f64()));
    let s = status(ctx)?;
    ctx.metric("launch_command_to_flight_ready_s", format!("{:.2}", f(&s["launch_to_ready_s"])));
    ctx.metric("launch_command_to_physics_s", format!("{:.2}", f(&s["launch_to_physics_s"])));

    let vessels = nova(ctx, "vessels", json!({}))?;
    ctx.check(vessels["ksp_vessel_count"] == 1, "KSP holds exactly the vessel the server described: no asteroids, nothing of stock's own")?;
    let v = vessel(&vessels, id)?.clone();
    ctx.check(v["ksp_id"] == id, format!("KSP's vessel id is the server's ({id})"))?;
    ctx.check(v["active"] == true && v["controllable"] == true, "it is the active vessel and controllable")?;

    let mut ui = probe(ctx)?;
    ui.subscribe(tp::TopicKind::Session, 0)?;
    ui.subscribe(tp::TopicKind::Vessels, 0)?;
    ui.subscribe(tp::TopicKind::VesselStructure, id)?;
    ui.subscribe(tp::TopicKind::VesselTanks, id)?;
    ui.sync()?;
    ctx.check(ui.session.is_some_and(|x| x.scene == tp::Scene::Flight as i32 && x.active_vessel == id), "the server's session: in flight, this vessel active")?;
    let structure = ui.structures.get(&id).ok_or_else(|| anyhow!("no structure topic for vessel {id}"))?.clone();
    let server_parts: Vec<(u32, u32, String)> = structure.parts.iter().map(|p| (p.id, p.parent, p.name.clone())).collect();
    let ksp_parts: Vec<(u32, u32, String)> = v["parts"]
        .as_array()
        .map(|a| a.iter().map(|p| (f(&p["id"]) as u32, f(&p["parent"]) as u32, p["name"].as_str().unwrap_or("").to_string())).collect())
        .unwrap_or_default();
    ctx.check(ksp_parts == server_parts, format!("KSP's part tree is the server's: same ids, parents and parts, in order ({} parts)", ksp_parts.len()))?;
    let names: Vec<&str> = ksp_parts.iter().map(|p| p.2.as_str()).collect();
    ctx.check(names == CRAFT.iter().map(|c| c.0).collect::<Vec<_>>(), "they are the slice craft's parts")?;
    check_stock_off(ctx, &v)?;

    ctx.step(format!("  on the pad: lat {:.4} lon {:.4} alt {:.2} tilt {:.2} deg", f(&v["latitude"]), f(&v["longitude"]), f(&v["altitude"]), f(&v["tilt_deg"])));
    ctx.check(v["situation"] == "PRELAUNCH", "it is PRELAUNCH")?;
    ctx.check((f(&v["latitude"]) - PAD_LATITUDE).abs() < 0.01 && (f(&v["longitude"]) - PAD_LONGITUDE).abs() < 0.01, "it stands on the launch pad")?;
    ctx.check(f(&v["tilt_deg"]) < 2.0, "it stands upright")?;
    check_mass(ctx, &v, wet_mass(), "on the pad")?;
    let per_part_ok = v["parts"].as_array().is_some_and(|a| a.iter().all(|p| (f(&p["mass"]) - f(&p["server_mass"])).abs() < 0.05 && (f(&p["rb_mass"]) - f(&p["mass"])).abs() < 0.05));
    ctx.check(per_part_ok, "every part's mass, and its rigid body's, is the server's for that part")?;

    ctx.step("the craft is the server's: stacked from the attach nodes it read, which are the ones KSP built");
    // What the old client-side builder did with KSP's prefabs, done here
    // from KSP's prefabs again, against what the server made of the files.
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    let save = read_save(ctx, "quicksave")?;
    let saved = save.vessels.first().and_then(|v| v.structure.as_ref()).ok_or_else(|| anyhow!("no structure in the save"))?;
    let mut y = 0.0;
    let mut previous_bottom: Option<(i32, f64)> = None;
    let mut worst: f64 = 0.0;
    let mut indices_agree = true;
    for (i, part) in saved.parts.iter().enumerate() {
        let nodes = nova(ctx, "attach_nodes", json!({"part": part.part_name}))?;
        let node = |id: &str| -> Result<(i32, f64)> {
            nodes
                .as_array()
                .and_then(|a| a.iter().position(|n| n["id"] == id).map(|at| (at as i32, f(&a[at]["position"][1]))))
                .ok_or_else(|| anyhow!("{} has no {id} node in KSP", part.part_name))
        };
        if let Some((above, bottom)) = previous_bottom {
            let (below, top) = node("top")?;
            y += bottom - top;
            let a = part.attachment.as_ref().ok_or_else(|| anyhow!("part {i} has no attachment"))?;
            indices_agree &= a.parent_node_index == above && a.child_node_index == below;
        }
        let server_y = part.org_pos.as_ref().map_or(f64::NAN, |p| p.y as f64);
        worst = worst.max((server_y - y).abs());
        previous_bottom = Some(node("bottom")?);
    }
    ctx.check(worst < 1e-4, format!("every part's rest position is where KSP's own attach nodes put it (worst {worst:.6} m over {} parts)", saved.parts.len()))?;
    ctx.check(indices_agree, "and each attachment names the node indices KSP has for top and bottom")?;

    ctx.step("it rests on the pad under KSP's physics");
    std::thread::sleep(Duration::from_secs(3));
    let later = nova(ctx, "vessels", json!({}))?;
    let w = vessel(&later, id)?;
    ctx.check((f(&w["altitude"]) - f(&v["altitude"])).abs() < 0.5 && w["situation"] == "PRELAUNCH" && f(&w["tilt_deg"]) < 2.0, "it has not moved")?;
    ctx.check(f(&w["thrust"]) == 0.0, "no thrust before staging")?;
    let status_doc = ctx.driver.status()?;
    ctx.check(status_doc["vessel"]["ground_contacts"].as_i64().unwrap_or(0) > 0, "it is touching the ground")?;

    let s = status(ctx)?;
    ctx.metric("pad_frame_cost_mean_us", format!("{:.1}", f(&s["frame_cost_mean_us"])));
    finish(ctx, log_from, warnings)
}

// ---- (d): thrust and mass from the server ----------------------------------

/// Throttle up and fire the first stage; returns the UT the booster's tank
/// began to drain, from the server.
fn ignite(ctx: &mut Ctx, ui: &mut TopicProbe, id: u32, booster_tank: u32) -> Result<f64> {
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "thrust on the booster engine", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["applied_thrust"]) > 0.0))?;
    ui.sync()?;
    let slice = ui.slice(id, booster_tank, 0).ok_or_else(|| anyhow!("no tank topic for the booster tank"))?;
    let ramp = slice.amount.as_ref().ok_or_else(|| anyhow!("no amount"))?;
    Ok(ramp.ut)
}

fn burn(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let before = nova(ctx, "vessels", json!({}))?;
    let ids = part_ids(vessel(&before, id)?);
    let (booster_tank, booster_engine) = (ids[5], ids[6]);

    let mut ui = probe(ctx)?;
    ui.subscribe(tp::TopicKind::VesselTanks, id)?;
    ui.sync()?;

    ctx.step("throttle up and stage: the Stage command, not stock staging");
    nova(ctx, "reset_measurements", json!({}))?;
    let t0 = ignite(ctx, &mut ui, id, booster_tank)?;
    let lf = ui.slice(id, booster_tank, 0).and_then(|s| s.amount.clone()).ok_or_else(|| anyhow!("no LiquidFuel slice"))?;
    let ox = ui.slice(id, booster_tank, 1).and_then(|s| s.amount.clone()).ok_or_else(|| anyhow!("no Oxidizer slice"))?;
    let flow = booster_mass_flow();
    let total = BOOSTER_LF + BOOSTER_OX;
    let (lf_rate, ox_rate) = (-flow / DENSITY * BOOSTER_LF / total, -flow / DENSITY * BOOSTER_OX / total);
    ctx.check((lf.rate - lf_rate).abs() < 1e-6 && (ox.rate - ox_rate).abs() < 1e-6, format!("the server drains the tank at the engine's mass flow ({flow:.4} kg/s: LiquidFuel {:.5}, Oxidizer {:.5} units/s)", lf.rate, ox.rate))?;
    let burn_time = BOOSTER_PROPELLANT_KG / flow;
    let depletion = t0 + burn_time;
    let server_depletion = lf.ut + lf.value / -lf.rate;
    ctx.check((server_depletion - depletion).abs() < 1e-6, format!("so the tank will be empty {burn_time:.3} s after ignition, at UT {depletion:.3}"))?;

    let now = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&now, id)?.clone();
    ctx.check(f(&v["thrust"]) == BOOSTER_THRUST && f(&v["applied_thrust"]) == BOOSTER_THRUST, format!("KSP applies the server's thrust, {BOOSTER_THRUST} N, to the booster engine"))?;
    let engine_only = v["parts"].as_array().is_some_and(|a| a.iter().all(|p| (f(&p["applied_thrust"]) > 0.0) == (f(&p["id"]) as u32 == booster_engine)));
    ctx.check(engine_only, "and to no other part")?;
    check_stock_off(ctx, &v)?;

    ctx.step("mid-burn: mass follows the server's ramp between its messages");
    let mid = sample_at(ctx, t0 + 10.0)?;
    let expected = wet_mass() - flow * (f(&mid["ut"]) - t0);
    ctx.check((f(&mid["mass"]) - expected).abs() < 0.5, format!("10 s in, KSP's mass is {:.2} kg; the analytic value is {expected:.2}", f(&mid["mass"])))?;
    ctx.check(f(&mid["vertical_speed"]) > 50.0 && mid["situation"] == "FLYING", format!("the vessel is climbing ({:.1} m/s)", f(&mid["vertical_speed"])))?;
    let s = status(ctx)?;
    ctx.check(f(&s["part_outputs"]) < 200.0, format!("a steady burn sends almost nothing ({} part outputs since launch)", s["part_outputs"]))?;

    ctx.step("to burn-out");
    let after = sample_at(ctx, depletion + 1.0)?;
    let changes = nova(ctx, "thrust_changes", json!({}))?;
    let burnout = changes
        .as_array()
        .and_then(|a| a.iter().rev().find(|c| f(&c["part"]) as u32 == booster_engine && f(&c["thrust"]) == 0.0))
        .cloned()
        .ok_or_else(|| anyhow!("the booster engine never stopped: {changes}"))?;
    let late = f(&burnout["ut"]) - depletion;
    ctx.metric("burnout_after_analytic_depletion_s", format!("{late:.3}"));
    ctx.check((0.0..=4.0 * DT).contains(&late), format!("KSP stopped applying thrust within a few frames of the analytic depletion time ({late:.3} s after)"))?;
    let ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    let ut = f(&after["ut"]);
    let left = sample(&ui.slice(id, booster_tank, 0).and_then(|s| s.amount.clone()).unwrap_or_default(), ut)
        + sample(&ui.slice(id, booster_tank, 1).and_then(|s| s.amount.clone()).unwrap_or_default(), ut);
    ctx.check(left == 0.0, "the server's booster tank is exactly empty")?;
    ctx.check(ui.amount(id, "LiquidFuel", ut) == 45.0 && ui.amount(id, "Oxidizer", ut) == 55.0, "and the upper stage's tank is untouched: a tank feeds its own stage")?;
    let end = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&end, id)?.clone();
    ctx.check(f(&v["thrust"]) == 0.0 && f(&v["applied_thrust"]) == 0.0, "after burn-out thrust is zero on both sides")?;
    check_mass(ctx, &v, wet_mass() - BOOSTER_PROPELLANT_KG, "after burn-out")?;

    let s = status(ctx)?;
    ctx.metric("flight_frame_cost_mean_us", format!("{:.1}", f(&s["frame_cost_mean_us"])));
    ctx.metric("flight_frame_cost_max_us", format!("{:.1}", f(&s["frame_cost_max_us"])));
    ctx.metric("flight_frame_cost_samples", s["frame_cost_samples"].to_string());
    ctx.metric("flight_lag_frames_mean", format!("{:.2}", f(&s["lag_mean_frames"])));
    ctx.metric("flight_lag_frames_max", s["lag_max_frames"].to_string());
    ctx.check(f(&s["lag_max_frames"]) <= 5.0, "outputs never lagged inputs by more than a few frames")?;
    finish(ctx, log_from, warnings)
}

// ---- (e): staging -----------------------------------------------------------

fn stage(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let before = nova(ctx, "vessels", json!({}))?;
    let whole = vessel(&before, id)?.clone();
    let ids = part_ids(&whole);
    let objects = part_objects(&whole);
    let (decoupler, upper_engine) = (ids[4], ids[3]);
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;

    ctx.step("first stage: the booster, for a few seconds");
    let t0 = ignite(ctx, &mut ui, id, ids[5])?;
    drop(ui);
    let s = sample_at(ctx, t0 + 4.0)?;
    ctx.check(s["situation"] == "FLYING", "the vessel has left the pad")?;
    set_throttle(ctx, 0.0)?;
    wait_vessels(ctx, "the engine to stop with the throttle", 10, |v| vessel(v, id).is_ok_and(|x| f(&x["applied_thrust"]) == 0.0))?;
    let coasting = nova(ctx, "vessels", json!({}))?;
    let mass_before = f(&vessel(&coasting, id)?["mass"]);

    ctx.step("second stage: the decoupler, with KSP held still so that the window stays open");
    // A paused game runs no physics frame, so the directive waits. That is
    // the window every staging has for a frame or so, held open.
    ctx.call("pause", json!({"on": true}))?;
    let frames_before = status(ctx)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let s = status(ctx)?;
    ctx.check(s["separations_received"] == 1 && s["separations_waiting"] == 1 && s["separations_applied"] == 0, "the Stage command was answered; its Separate directive has arrived and KSP has not carried it out")?;
    let held = nova(ctx, "vessels", json!({}))?;
    ctx.check(held["ksp_vessel_count"] == 1 && held["vessels"].as_array().is_some_and(|a| a.len() == 1), "KSP still has one vessel, and has reported no split")?;
    ctx.check(s["splits"] == 0 && s["events_awaiting"] == 0, "no structure event has been sent")?;
    let ui = topics(ctx, &[(tp::TopicKind::Vessels, 0)])?;
    let announced: Vec<u32> = ui.vessels.keys().copied().collect();
    ctx.check(announced.len() == 2 && announced[0] == id, format!("the server's world is already two vessels ({announced:?}): it split before KSP did or said anything"))?;
    let announced_lower = announced[1];
    let mut ui = ui;
    ui.subscribe(tp::TopicKind::VesselStructure, announced_lower)?;
    ui.sync()?;
    let announced_parts: Vec<u32> = ui.structures.get(&announced_lower).map(|s| s.parts.iter().map(|p| p.id).collect()).unwrap_or_default();
    ctx.check(announced_parts == ids[4..], "the new vessel is the decoupler and everything below it")?;
    drop(ui);

    ctx.step("a quicksave in the window: KSP's snapshot has one vessel, the server saves two");
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    let save = read_save(ctx, "quicksave")?;
    ctx.check(save.vessels.len() == 2, "the save holds both vessels")?;
    let (saved_upper, upper_velocity) = saved_kinematics(&save, id)?;
    let (saved_lower, lower_velocity) = saved_kinematics(&save, announced_lower)?;
    let saved_gap = dist(saved_upper, saved_lower);
    ctx.check((saved_gap - 1.8920818).abs() < 0.01, format!("the new vessel is saved at its root's rest pose below the upper stage's root ({saved_gap:.4} m; the attach nodes say 1.8921)"))?;
    ctx.check(dist(upper_velocity, lower_velocity) == 0.0, "still joined: the two are saved moving as one")?;
    let s = status(ctx)?;
    ctx.check(s["separations_waiting"] == 1 && f(&s["frames"]) - f(&frames_before["frames"]) <= 3.0, "the save did not wait for the separation, and took a frame or two")?;

    ctx.step("resume: KSP breaks the joint and takes the identities the directive carries");
    ctx.call("pause", json!({"on": false}))?;
    let after = wait_vessels(ctx, "two vessels, both with server ids and masses", 20, |v| {
        v["limbo"] == 0 && v["vessels"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["exists"] == true && x["server_mass"].is_number()))
    })?;
    let s = status(ctx)?;
    ctx.check(s["separations_executed"] == 1 && s["separations_applied"] == 1 && s["separations_waiting"] == 0, "one Separate directive, carried out")?;
    ctx.check(s["splits"] == 0 && s["superseded"] == 0 && s["event_failures"] == 0, "and KSP did not report it back as a split it found: no structure event was sent")?;
    let directives = nova(ctx, "separations", json!({}))?;
    let d = directives.as_array().and_then(|a| a.first()).cloned().ok_or_else(|| anyhow!("no separation recorded"))?;
    ctx.check(d["executed"] == true && d["vessel"] == id && f(&d["part"]) as u32 == decoupler, "it named the vessel and the decoupler, and the joint was there to break")?;
    ctx.check(f(&d["impulse"]) == 1000.0, "with the TD-12's ejection impulse, from the server's reading of its config (100 kN for one frame, half each way)")?;
    let result = d["result"].as_array().cloned().unwrap_or_default();
    ctx.check(result.len() == 2 && result[0]["vessel"] == id && f(&result[1]["vessel"]) as u32 == announced_lower, "its result is the two vessels the server already had")?;
    ctx.check(result.iter().all(|r| r["ksp_id"] == r["vessel"]), format!("KSP's vessels carry exactly the ids the directive announced ({} and {})", result[0]["ksp_id"], result[1]["ksp_id"]))?;
    // Where KSP itself had the two roots at the moment it broke the joint,
    // against where the server had held the new vessel.
    let ksp_offset = [0, 1, 2].map(|i| f(&result[1]["position"][i]) - f(&result[0]["position"][i]));
    let saved_offset = [0, 1, 2].map(|i| saved_lower[i] - saved_upper[i]);
    let off = dist(ksp_offset, saved_offset);
    ctx.metric("separated_root_server_vs_ksp_m", format!("{off:.4}"));
    ctx.check(off < 0.05, format!("the server held the new vessel where KSP then found its root ({off:.4} m apart)"))?;
    let upper = vessel(&after, id)?.clone();
    let lower = after["vessels"].as_array().and_then(|a| a.iter().find(|x| x["id"] != id)).cloned().ok_or_else(|| anyhow!("no second vessel"))?;
    let lower_id = f(&lower["id"]) as u32;
    ctx.check(lower_id == announced_lower, "the same id a moment later")?;
    let hashes: Vec<&Value> = result.iter().map(|r| &r["hash"]).collect();
    ctx.check(hashes[0] == &upper["hash"] && hashes[1] == &lower["hash"], "and the structure hashes the directive gave")?;
    ctx.check(upper["ksp_object"] == whole["ksp_object"] && upper["ksp_id"] == id && upper["active"] == true, format!("the root side keeps its identity: vessel {id}, the same KSP vessel, still active"))?;
    ctx.check(lower["ksp_id"] == lower_id && lower_id != id, format!("the other side has the id the server minted for it ({lower_id}), in KSP too"))?;
    let (up, low) = (part_ids(&upper), part_ids(&lower));
    ctx.check(up == ids[..4] && low == ids[4..], "parts are conserved: the decoupler and everything below it left, nothing else")?;
    ctx.check(low[0] == decoupler, "the new vessel's root is the decoupler")?;
    let same_objects = part_objects(&upper).iter().chain(part_objects(&lower).iter()).copied().collect::<BTreeSet<_>>() == objects.iter().copied().collect::<BTreeSet<_>>();
    ctx.check(same_objects, "and they are the same KSP part objects with the same ids")?;
    let (m_up, m_low) = (f(&upper["mass"]), f(&lower["mass"]));
    ctx.check((m_up + m_low - mass_before).abs() < 0.5, format!("mass is conserved ({m_up:.1} + {m_low:.1} = {mass_before:.1} kg)"))?;
    let upper_expected: f64 = CRAFT[..4].iter().map(|c| c.1).sum::<f64>() + UPPER_PROPELLANT_KG;
    check_mass(ctx, &upper, upper_expected, "the upper stage")?;
    ctx.check((f(&lower["server_mass"]) - m_low).abs() < 0.5, "the lower stage's mass is the server's too")?;

    let ui = topics(ctx, &[(tp::TopicKind::Vessels, 0), (tp::TopicKind::VesselStructure, id), (tp::TopicKind::VesselStructure, lower_id)])?;
    ctx.check(ui.vessels.len() == 2 && ui.vessels.contains_key(&id) && ui.vessels.contains_key(&lower_id), "the server's vessel list has both")?;
    let server_up: Vec<u32> = ui.structures.get(&id).map(|s| s.parts.iter().map(|p| p.id).collect()).unwrap_or_default();
    let server_low: Vec<u32> = ui.structures.get(&lower_id).map(|s| s.parts.iter().map(|p| p.id).collect()).unwrap_or_default();
    ctx.check(server_up == up && server_low == low, "and the same parts in each as KSP")?;

    ctx.step("third stage: the upper engine");
    drop(ui);
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let burning = wait_vessels(ctx, "thrust on the upper engine", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["applied_thrust"]) > 0.0))?;
    let v = vessel(&burning, id)?;
    let on_engine = v["parts"].as_array().is_some_and(|a| a.iter().all(|p| (f(&p["applied_thrust"]) == UPPER_THRUST) == (f(&p["id"]) as u32 == upper_engine)));
    ctx.check(on_engine, format!("the server's {UPPER_THRUST} N is applied to the upper engine only"))?;
    ctx.check(f(&vessel(&burning, lower_id)?["applied_thrust"]) == 0.0, "the spent stage has none")?;
    // Coasting in the lower atmosphere the heavy spent stage stays pressed
    // against the light upper one; under thrust they part.
    std::thread::sleep(Duration::from_secs(3));
    let apart = nova(ctx, "vessels", json!({}))?;
    let gap = dist(vec3(&vessel(&apart, id)?["position"]), vec3(&vessel(&apart, lower_id)?["position"]));
    ctx.check(gap > 10.0, format!("the joint is broken: under thrust the upper stage leaves the spent one behind ({gap:.1} m between their roots)"))?;
    let refused = command(ctx, "stage", "stage", json!({}))?;
    ctx.check(refused["status"] == "StatusRefused", "with nothing left to stage, the server refuses and nothing happens")?;

    // The refusal is logged by the mod as a warning; it is the one expected.
    finish(ctx, log_from, warnings + 1.0)
}

// ---- Breakage ---------------------------------------------------------------

fn crash(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let before = nova(ctx, "vessels", json!({}))?;
    let ids = part_ids(vessel(&before, id)?);
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;

    ctx.step("a short hop, engine off, and back down onto the pad");
    let t0 = ignite(ctx, &mut ui, id, ids[5])?;
    drop(ui);
    sample_at(ctx, t0 + 2.5)?;
    set_throttle(ctx, 0.0)?;
    let top = wait_vessels(ctx, "the top of the hop", 60, |v| vessel(v, id).is_ok_and(|x| f(&x["velocity"][0]).is_finite()) && {
        let d = v["vessels"].as_array().map_or(0, Vec::len);
        d >= 1
    })?;
    ctx.step(format!("  climbing at altitude {:.0} m", f(&vessel(&top, id)?["altitude"])));
    // Wait for the wreckage to come to rest: the structure stops changing.
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut last = (0usize, 0usize, Instant::now());
    let settled = loop {
        ctx.ksp.check_alive()?;
        let v = nova(ctx, "vessels", json!({}))?;
        let s = status(ctx)?;
        let alive: Vec<&Value> = v["vessels"].as_array().map(|a| a.iter().filter(|x| x["exists"] == true).collect()).unwrap_or_default();
        let parts: usize = alive.iter().map(|x| x["parts"].as_array().map_or(0, Vec::len)).sum();
        let shape = (alive.len(), parts);
        if shape != (last.0, last.1) {
            last = (shape.0, shape.1, Instant::now());
        }
        let quiet = last.2.elapsed() > Duration::from_secs(4) && s["events_awaiting"] == 0 && v["limbo"] == 0;
        let changed = parts < ids.len() || alive.len() != 1;
        if quiet && changed {
            break v;
        }
        if Instant::now() > deadline {
            bail!("the vessel never broke up; nova vessels: {v}");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let s = status(ctx)?;
    ctx.metric("wreckage_vessels", settled["vessels"].as_array().map_or(0, |a| a.iter().filter(|x| x["exists"] == true).count()));
    ctx.metric("structure_events_splits", s["splits"].to_string());

    ctx.step("both sides hold the same wreckage");
    let ksp: std::collections::BTreeMap<u32, Vec<u32>> = settled["vessels"]
        .as_array()
        .map(|a| a.iter().filter(|x| x["exists"] == true).map(|x| (f(&x["id"]) as u32, part_ids(x))).collect())
        .unwrap_or_default();
    let mut ui = topics(ctx, &[(tp::TopicKind::Vessels, 0)])?;
    let server_ids: Vec<u32> = ui.vessels.keys().copied().collect();
    for v in &server_ids {
        ui.subscribe(tp::TopicKind::VesselStructure, *v)?;
    }
    ui.sync()?;
    let server: std::collections::BTreeMap<u32, Vec<u32>> = server_ids.iter().map(|v| (*v, ui.structures.get(v).map(|s| s.parts.iter().map(|p| p.id).collect()).unwrap_or_default())).collect();
    let sorted = |m: &std::collections::BTreeMap<u32, Vec<u32>>| -> std::collections::BTreeMap<u32, BTreeSet<u32>> { m.iter().map(|(k, v)| (*k, v.iter().copied().collect())).collect() };
    ctx.step(format!("  KSP:    {ksp:?}"));
    ctx.step(format!("  server: {server:?}"));
    ctx.check(sorted(&ksp) == sorted(&server), "the server's vessels and their parts are exactly KSP's surviving vessels and parts, under the same ids")?;
    let survivors: usize = ksp.values().map(Vec::len).sum();
    ctx.check(survivors < ids.len(), format!("parts were destroyed ({} of {} survive)", survivors, ids.len()))?;
    let all: BTreeSet<u32> = ksp.values().flatten().copied().collect();
    ctx.check(all.len() == survivors && all.iter().all(|p| ids.contains(p)), "no part is in two vessels, and none is new")?;
    for x in settled["vessels"].as_array().into_iter().flatten().filter(|x| x["exists"] == true) {
        ctx.check(x["ksp_id"] == x["id"], format!("vessel {}: KSP's id is the server's", x["id"]))?;
    }
    finish(ctx, log_from, warnings)
}

/// What each side holds: vessel id -> its parts, sorted.
fn both_sides(ctx: &mut Ctx) -> Result<(std::collections::BTreeMap<u32, BTreeSet<u32>>, std::collections::BTreeMap<u32, BTreeSet<u32>>)> {
    let v = nova(ctx, "vessels", json!({}))?;
    let ksp = v["vessels"]
        .as_array()
        .map(|a| a.iter().filter(|x| x["exists"] == true).map(|x| (f(&x["id"]) as u32, part_ids(x).into_iter().collect())).collect())
        .unwrap_or_default();
    let mut ui = topics(ctx, &[(tp::TopicKind::Vessels, 0)])?;
    let ids: Vec<u32> = ui.vessels.keys().copied().collect();
    for id in &ids {
        ui.subscribe(tp::TopicKind::VesselStructure, *id)?;
    }
    ui.sync()?;
    let server = ids.iter().map(|id| (*id, ui.structures.get(id).map(|s| s.parts.iter().map(|p| p.id).collect()).unwrap_or_default())).collect();
    Ok((ksp, server))
}

/// Destroy one part as KSP's physics would, and wait until both sides have
/// settled on the same pieces.
fn destroy(ctx: &mut Ctx, part: u32, what: &str) -> Result<std::collections::BTreeMap<u32, BTreeSet<u32>>> {
    nova(ctx, "explode", json!({"part": part}))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        ctx.ksp.check_alive()?;
        std::thread::sleep(Duration::from_millis(300));
        let s = status(ctx)?;
        let v = nova(ctx, "vessels", json!({}))?;
        let (ksp, server) = both_sides(ctx)?;
        let gone = ksp.values().all(|parts| !parts.contains(&part));
        let every_ksp_vessel_known = f(&v["ksp_vessel_count"]) as usize == ksp.len();
        if gone && s["events_awaiting"] == 0 && v["limbo"] == 0 && every_ksp_vessel_known && ksp == server {
            ctx.step(format!("  {what}: {ksp:?}"));
            return Ok(ksp);
        }
        if Instant::now() > deadline {
            bail!("{what}: the two sides did not settle on the same pieces. KSP: {ksp:?}; server: {server:?}; nova vessels: {v}");
        }
    }
}

fn breakage(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let before = nova(ctx, "vessels", json!({}))?;
    let ids = part_ids(vessel(&before, id)?);
    let set = |parts: &[u32]| -> BTreeSet<u32> { parts.iter().copied().collect() };

    ctx.step("on the pad, engines cold: decouple, so that the booster is a vessel that is not the active one");
    command_ok(ctx, "stage", "stage", json!({}))?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let two = wait_vessels(ctx, "two vessels", 20, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["exists"] == true && x["server_mass"].is_number())))?;
    let lower_id = two["vessels"].as_array().and_then(|a| a.iter().find(|x| x["id"] != id)).map(|x| f(&x["id"]) as u32).ok_or_else(|| anyhow!("no second vessel"))?;
    let splits_before = f(&status(ctx)?["splits"]);

    ctx.step("a leaf: the booster's engine");
    let pieces = destroy(ctx, ids[6], "after the engine")?;
    ctx.check(pieces.len() == 2 && pieces[&lower_id] == set(&ids[4..6]) && pieces[&id] == set(&ids[..4]), "the part is gone from its vessel on both sides; nothing else changed")?;

    ctx.step("a root: the booster's decoupler, with the tank still on it");
    let pieces = destroy(ctx, ids[4], "after the booster's root")?;
    ctx.check(!pieces.contains_key(&lower_id), format!("the vessel ended with its root part: id {lower_id} is gone on both sides"))?;
    let survivor = pieces.iter().find(|(k, _)| **k != id).map(|(k, v)| (*k, v.clone())).ok_or_else(|| anyhow!("no surviving piece"))?;
    ctx.check(pieces.len() == 2 && survivor.1 == set(&ids[5..6]) && survivor.0 > lower_id, format!("what was attached to it is a new vessel with a new id ({}): nothing inherited the old one", survivor.0))?;
    let v = nova(ctx, "vessels", json!({}))?;
    ctx.check(vessel(&v, survivor.0)?["ksp_id"] == survivor.0, "and KSP's vessel carries that id")?;
    let splits = f(&status(ctx)?["splits"]);
    ctx.check(splits == splits_before + 1.0, "reported as one explicit split of the survivor, then the root alone")?;

    ctx.step("mid-tree: the battery of the active vessel, between the probe core and the tank");
    let pieces = destroy(ctx, ids[1], "after the battery")?;
    ctx.check(pieces.len() == 3 && pieces[&id] == set(&ids[..1]), "the active vessel is its root part alone, under the same id")?;
    ctx.check(pieces.values().any(|p| *p == set(&ids[2..4])), "the tank and engine that hung from the battery are a new vessel")?;
    let all: BTreeSet<u32> = pieces.values().flatten().copied().collect();
    ctx.check(all == set(&[ids[0], ids[2], ids[3], ids[5]]), "every surviving part is in exactly one vessel, and no destroyed part is in any")?;
    let v = nova(ctx, "vessels", json!({}))?;
    for x in v["vessels"].as_array().into_iter().flatten().filter(|x| x["exists"] == true) {
        ctx.check(x["ksp_id"] == x["id"], format!("vessel {}: KSP's id is the server's", x["id"]))?;
    }
    let s = status(ctx)?;
    ctx.check(s["superseded"] == 0, "none of it crossed a directive")?;
    finish(ctx, log_from, warnings)
}

fn mismatch(ctx: &mut Ctx) -> Result<()> {
    let s = wait_status_any(ctx, "the install check to be answered", 90, |s| s["state"] == "Failed" || s["active"] == true)?;
    ctx.check(s["state"] == "Failed" && s["install_refused"] == true && s["active"] == false, "the server refused this install, and Nova is not in charge")?;
    ctx.check(s["server_running"] == true, "the server itself is up: this is a refusal, not a lost link")?;
    let why = s["failure"].as_str().unwrap_or("").to_string();
    ctx.step(format!("  failure: {why}"));
    ctx.check(why.contains("do not match what KSP loaded"), "the failure says the part definitions do not match")?;
    ctx.check(why.contains("fuelTankT400.cfg") && why.contains("\"fuelTank\""), "and names the file and the part")?;
    let mismatches = s["install_mismatches"].as_array().cloned().unwrap_or_default();
    ctx.check(mismatches.len() == 1, format!("exactly the one edited file differs ({mismatches:?})"))?;
    ctx.check(s["simulated_parts"] == json!([]), "no prefab was touched: stock parts keep their stock modules")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while nova(ctx, "failure_dialog", json!({}))? != true {
        if Instant::now() > deadline {
            bail!("no dialog was shown");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let dialogs = ctx.call("dialogs", json!({}))?;
    ctx.check(dialogs.as_array().is_some_and(|a| a.iter().any(|d| d == "Nova")), format!("the player is shown a dialog ({dialogs})"))?;
    let errors = logged_errors(ctx, &json!(0))?;
    ctx.check(errors.len() == 1 && errors[0].starts_with("[Nova] Nova cannot run on this install:"), format!("and it is in KSP.log, once: {errors:?}"))?;
    let log = std::fs::read_to_string(s["server_log"].as_str().unwrap_or("")).unwrap_or_default();
    let warned = log.lines().filter(|l| l.contains("\"WARN\"") && l.contains("fuelTankT400.cfg")).count();
    ctx.check(warned == 1, "the server's log has the difference too")?;

    ctx.step("a Nova game cannot be started; stock still works");
    nova(ctx, "new_game", json!({"title": "Harness"}))?;
    std::thread::sleep(Duration::from_secs(1));
    let s = status(ctx)?;
    ctx.check(s["commands"]["new_game"].is_null() && f(&s["epoch"]) == 0.0, "the mod sends no command on a refused install")?;
    ctx.call("new_game", json!({"name": "nova-harness-stock", "mode": "SANDBOX"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    ctx.check(ctx.ksp.ksp_dir.join("saves/nova-harness-stock/persistent.sfs").exists(), "KSP's own save path is untouched when Nova is not in charge")?;
    Ok(())
}

// ---- The link failing ---------------------------------------------------------

/// The errors the driver captured since `since`, first lines only.
fn logged_errors(ctx: &mut Ctx, since: &Value) -> Result<Vec<String>> {
    let log = ctx.call("log", json!({"since": since, "limit": 100}))?;
    Ok(log["entries"].as_array().map(|a| a.iter().map(|e| e["message"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string()).collect()).unwrap_or_default())
}

fn no_server(ctx: &mut Ctx) -> Result<()> {
    let s = wait_status_any(ctx, "the mod to give up on the server", 60, |s| s["state"] != "Starting")?;
    ctx.check(s["state"] == "Failed" && s["active"] == false, "with no server to start, the link is failed and Nova is not in charge")?;
    let why = s["failure"].as_str().unwrap_or("").to_string();
    ctx.step(format!("  failure: {why}"));
    ctx.check(why.contains("nova-server is not installed at"), "the failure says what is wrong")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while nova(ctx, "failure_dialog", json!({}))? != true {
        if Instant::now() > deadline {
            bail!("no dialog was shown");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let dialogs = ctx.call("dialogs", json!({}))?;
    ctx.check(dialogs.as_array().is_some_and(|a| a.iter().any(|d| d == "Nova")), format!("the player is shown a dialog ({dialogs})"))?;
    let errors = logged_errors(ctx, &json!(0))?;
    ctx.check(errors.len() == 1 && errors[0].starts_with("[Nova] nova-server is not available:"), format!("and it is in KSP.log, once: {errors:?}"))?;
    ctx.check(s["simulated_parts"] == json!([]), "stock parts keep their stock modules: the game is plain stock")?;

    ctx.step("stock still works: a stock save is written");
    ctx.call("new_game", json!({"name": "nova-harness-stock", "mode": "SANDBOX"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    ctx.check(ctx.ksp.ksp_dir.join("saves/nova-harness-stock/persistent.sfs").exists(), "KSP's own save path is untouched when Nova is not in charge")?;
    Ok(())
}

fn server_lost(ctx: &mut Ctx) -> Result<()> {
    to_pad(ctx)?;
    let s = status(ctx)?;
    let pid = f(&s["server_pid"]) as i32;
    let baseline = ctx.call("log", json!({"since": 0, "limit": 0}))?["counts"]["seq"].clone();
    ctx.step(format!("killing nova-server (pid {pid})"));
    let killed = std::process::Command::new("kill").arg("-9").arg(pid.to_string()).status()?;
    ctx.check(killed.success(), "the server process was killed")?;
    let s = wait_status_any(ctx, "the mod to notice", 20, |s| s["state"] == "Failed")?;
    ctx.step(format!("  failure: {}", s["failure"]));
    ctx.check(s["server_running"] == false, "the mod knows the server process is gone")?;
    let d = ctx.driver.status()?;
    ctx.check(d["paused"] == true, "the game is paused: no silent continuation")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while nova(ctx, "failure_dialog", json!({}))? != true {
        if Instant::now() > deadline {
            bail!("no dialog was shown");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let dialogs = ctx.call("dialogs", json!({}))?;
    ctx.check(dialogs.as_array().is_some_and(|a| a.iter().any(|d| d == "Nova")), "the player is shown a dialog")?;
    let errors = logged_errors(ctx, &baseline)?;
    ctx.check(errors.len() == 1 && errors[0].starts_with("[Nova] nova-server is not available:"), format!("and it is in KSP.log, once: {errors:?}"))?;
    Ok(())
}

// ---- (f): quicksave, quickload, revert --------------------------------------

fn saves(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let pad = nova(ctx, "vessels", json!({}))?;
    let on_pad = vessel(&pad, id)?.clone();
    let ids = part_ids(&on_pad);
    let objects = part_objects(&on_pad);
    let launch_epoch = f(&status(ctx)?["epoch"]);
    let _ = std::fs::remove_file(save_path(ctx, "quicksave")?);

    ctx.step("quicksave on the pad, through stock's own quicksave entry point (F5)");
    command_ok(ctx, "stock_quicksave", "quicksave", json!({}))?;
    let save = read_save(ctx, "quicksave")?;
    ctx.check(save.vessels.len() == 1 && save.active_vessel_id == id, "the server wrote the save, with the vessel in it")?;
    ctx.check(files_under(&ctx.ksp.ksp_dir.join("saves").join("Nova")).is_empty(), "KSP wrote no quicksave.sfs")?;
    let (saved_pos, _) = saved_kinematics(&save, id)?;
    ctx.check(saved_pos.iter().all(|x| x.is_finite()) && (dist(saved_pos, [0.0; 3]) - 600_000.0).abs() < 200.0, "it holds the kinematic snapshot only KSP has")?;

    ctx.step("quickload on the pad: a new epoch and a Reconcile; the part tree is kept");
    std::thread::sleep(Duration::from_secs(2));
    let wall = Instant::now();
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    let s = wait_status(ctx, "the quickload's world to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > launch_epoch)?;
    ctx.metric("pad_quickload_command_to_applied_s", format!("{:.2}", wall.elapsed().as_secs_f64()));
    ctx.metric("pad_quickload_reconcile_ms", format!("{:.2}", f(&s["reconcile"]["last_ms"])));
    let r = &s["reconcile"];
    ctx.check(r["last_kept"] == 1 && r["last_parts_reused"] == 7 && r["last_parts_built"] == 0 && r["last_rebuilt"] == 0, "1 vessel kept, 7 parts reused, 0 built")?;
    ctx.check((f(&s["placed"][0]["ut"]) - save.universal_time).abs() < 1e-6, format!("KSP's UT was set to the save's ({:.2})", save.universal_time))?;
    ctx.wait(&["flight_ready==true"], 60)?;
    let back = wait_vessels(ctx, "the vessel under physics with the server's mass", 30, |v| vessel(v, id).is_ok_and(|x| x["packed"] == false && x["server_mass"].is_number()))?;
    let v = vessel(&back, id)?.clone();
    ctx.check(part_objects(&v) == objects && v["ksp_object"] == on_pad["ksp_object"], "the KSP vessel and every part object are the ones from before the load")?;
    let moved = (f(&v["latitude"]) - f(&on_pad["latitude"])).abs() * 10_471.0 + (f(&v["longitude"]) - f(&on_pad["longitude"])).abs() * 10_471.0 + (f(&v["altitude"]) - f(&on_pad["altitude"])).abs();
    ctx.check(moved < 0.5 && v["situation"] == "PRELAUNCH" && f(&v["tilt_deg"]) < 2.0, format!("it stands where it stood ({moved:.3} m off)"))?;
    check_mass(ctx, &v, wet_mass(), "after the pad quickload")?;

    ctx.step("launch, and quicksave mid-burn");
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    let t0 = ignite(ctx, &mut ui, id, ids[5])?;
    drop(ui);
    sample_at(ctx, t0 + 3.0)?;
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    let save = read_save(ctx, "quicksave")?;
    let save_ut = save.universal_time;
    let (saved_pos, saved_vel) = saved_kinematics(&save, id)?;
    ctx.step(format!("  saved at UT {save_ut:.2}, {:.1} s into the burn, speed {:.1} m/s", save_ut - t0, dist(saved_vel, [0.0; 3])));
    let (saved_rot, saved_spin) = saved_attitude(&save, id)?;
    let original = sample_at(ctx, save_ut + 2.0)?;
    sample_at(ctx, save_ut + 7.0)?;
    let epoch = f(&status(ctx)?["epoch"]);

    ctx.step("quickload mid-flight");
    let wall = Instant::now();
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    let s = wait_status(ctx, "the quickload's world to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    ctx.metric("flight_quickload_command_to_applied_s", format!("{:.3}", wall.elapsed().as_secs_f64()));
    ctx.metric("flight_quickload_reconcile_ms", format!("{:.2}", f(&s["reconcile"]["last_ms"])));
    ctx.metric("flight_quickload_parts_rebuilt", s["reconcile"]["last_parts_built"].to_string());
    let r = &s["reconcile"];
    ctx.check(r["last_kept"] == 1 && r["last_parts_reused"] == 7 && r["last_parts_built"] == 0 && r["last_rebuilt"] == 0 && r["last_torn_down"] == 0, "1 vessel kept, 7 parts reused, 0 built")?;
    let placed = s["placed"][0].clone();
    ctx.check((f(&placed["ut"]) - save_ut).abs() < 1e-6, "KSP's UT is the save's")?;
    let (dp, dv) = (dist(vec3(&placed["position"]), saved_pos), dist(vec3(&placed["velocity"]), saved_vel));
    ctx.check(dp < 0.05 && dv < 0.05, format!("the vessel is where the save says it was, moving as it was ({dp:.4} m, {dv:.4} m/s off)"))?;
    let s = wait_status(ctx, "the end of the frame the vessel was placed in", 10, |s| s["placed_at_frame_end"].as_array().is_some_and(|a| !a.is_empty()))?;
    let sent = s["placed_at_frame_end"][0].clone();
    let (dp, dv) = (dist(vec3(&sent["position"]), saved_pos), dist(vec3(&sent["velocity"]), saved_vel));
    ctx.check(
        (f(&sent["ut"]) - save_ut).abs() < 1e-9 && dp < 0.05 && dv < 0.05,
        format!("the first frame of the new timeline reports the saved state at the saved UT (UT off by {:.6} s, {dp:.4} m, {dv:.4} m/s)", f(&sent["ut"]) - save_ut),
    )?;
    let q: Vec<f64> = placed["rotation"].as_array().map(|a| a.iter().map(f).collect()).unwrap_or_default();
    let turned = 1.0 - (q[0] * saved_rot[0] + q[1] * saved_rot[1] + q[2] * saved_rot[2] + q[3] * saved_rot[3]).abs();
    let dw = dist(vec3(&placed["angular_velocity"]), saved_spin);
    ctx.check(turned < 1e-6 && dw < 1e-4, format!("with the attitude and the rotation rate it had ({dw:.6} rad/s off)"))?;
    ctx.check(placed["packed"] == false && f(&placed["throttle"]) == 1.0, "still under physics, throttle restored")?;
    let now = nova(ctx, "vessels", json!({}))?;
    ctx.check(part_objects(vessel(&now, id)?) == objects, "every part object is the one from before the load")?;

    ctx.step("the reloaded flight repeats the original one");
    // The craft has no fins and no attitude control, so its flight is
    // unstable and any error in what was restored grows quickly; and a
    // restored vessel is rigid where the saved one was flexing. Two seconds
    // on, the two flights should still be within a metre of each other.
    let replay = sample_at(ctx, save_ut + 2.0)?;
    let (a, b) = (altitude_at_wanted(&original), altitude_at_wanted(&replay));
    let apart = dist(vec3(&original["position"]), vec3(&replay["position"]));
    ctx.metric("replay_position_difference_after_2s_m", format!("{apart:.2}"));
    ctx.metric("replay_spin_original_vs_replay_rad_s", format!("{:.3} vs {:.3}", dist(vec3(&original["angular_velocity"]), [0.0; 3]), dist(vec3(&replay["angular_velocity"]), [0.0; 3])));
    ctx.check(apart < 1.0 && (a - b).abs() < 0.5, format!("2 s after the save point the vessel is in the same place in both timelines ({apart:.2} m apart; altitudes {a:.2} m, {b:.2} m)"))?;
    let (ma, mb) = (f(&original["mass"]) - booster_mass_flow() * (f(&original["wanted_ut"]) - f(&original["ut"])), f(&replay["mass"]) - booster_mass_flow() * (f(&replay["wanted_ut"]) - f(&replay["ut"])));
    ctx.check((ma - mb).abs() < 0.5, format!("and so is the mass ({ma:.2} kg, {mb:.2} kg): the burn resumed from the saved segment"))?;
    let v = nova(ctx, "vessels", json!({}))?;
    ctx.check(f(&vessel(&v, id)?["applied_thrust"]) == BOOSTER_THRUST, "the engine is burning again")?;

    ctx.step("stage after the save point, then quickload: the structure differs, so the vessel is rebuilt");
    set_throttle(ctx, 0.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "the separation", 20, |v| v["limbo"] == 0 && v["vessels"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["exists"] == true && x["server_mass"].is_number())))?;
    let epoch = f(&status(ctx)?["epoch"]);
    let wall = Instant::now();
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    let s = wait_status(ctx, "the quickload's world to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    ctx.metric("staged_quickload_reconcile_ms", format!("{:.2}", f(&s["reconcile"]["last_ms"])));
    let r = &s["reconcile"];
    ctx.check(r["last_kept"] == 0 && r["last_rebuilt"] == 1 && r["last_torn_down"] == 1 && r["last_parts_built"] == 7, "1 vessel rebuilt (7 parts built), the spent stage torn down")?;
    ctx.wait(&["flight_ready==true"], 60)?;
    let rebuilt = wait_vessels(ctx, "the rebuilt vessel under physics", 60, |v| {
        v["ksp_vessel_count"] == 1 && v["vessels"].as_array().is_some_and(|a| a.len() == 1 && a[0]["packed"] == false && a[0]["server_mass"].is_number())
    })?;
    ctx.metric("staged_quickload_command_to_physics_s", format!("{:.2}", wall.elapsed().as_secs_f64()));
    let v = vessel(&rebuilt, id)?.clone();
    ctx.check(v["ksp_id"] == id && part_ids(&v) == ids && v["active"] == true, "the whole vessel is back, with the same server ids, and active")?;
    ctx.check(part_objects(&v).iter().all(|o| !objects.contains(o)), "built from new part objects")?;
    check_stock_off(ctx, &v)?;
    ctx.check(v["situation"] == "FLYING" || v["situation"] == "SUB_ORBITAL", "it is in flight")?;
    let ut = f(&rebuilt["ut"]);
    check_mass(ctx, &v, wet_mass() - booster_mass_flow() * (ut - t0), "the rebuilt vessel, mid-burn")?;
    ctx.check(f(&v["applied_thrust"]) == BOOSTER_THRUST, "and burning, as it was at the save")?;
    let ui = topics(ctx, &[(tp::TopicKind::Vessels, 0)])?;
    ctx.check(ui.vessels.len() == 1, "the server has one vessel again")?;
    drop(ui);
    let objects = part_objects(&v);

    ctx.step("revert to launch, through stock's own entry point (the pause menu's button)");
    let epoch = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "stock_revert", "revert_to_launch", json!({}))?;
    let s = wait_status(ctx, "the launch state to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    ctx.metric("revert_reconcile_ms", format!("{:.2}", f(&s["reconcile"]["last_ms"])));
    let r = &s["reconcile"];
    ctx.check(r["last_kept"] == 1 && r["last_parts_reused"] == 7 && r["last_parts_built"] == 0, "the vessel is kept: its structure is the launch structure")?;
    ctx.wait(&["flight_ready==true", "vessel.situation==PRELAUNCH"], 60)?;
    let reverted = wait_vessels(ctx, "the vessel back on the pad under physics", 60, |v| vessel(v, id).is_ok_and(|x| x["packed"] == false && x["server_mass"].is_number()))?;
    let v = vessel(&reverted, id)?.clone();
    ctx.check(part_objects(&v) == objects, "the same part objects")?;
    let moved = (f(&v["latitude"]) - f(&on_pad["latitude"])).abs() * 10_471.0 + (f(&v["longitude"]) - f(&on_pad["longitude"])).abs() * 10_471.0 + (f(&v["altitude"]) - f(&on_pad["altitude"])).abs();
    ctx.check(moved < 1.0 && f(&v["tilt_deg"]) < 2.0, format!("back on the pad, upright ({moved:.3} m from where it was launched)"))?;
    check_mass(ctx, &v, wet_mass(), "after the revert")?;
    ctx.check(f(&v["thrust"]) == 0.0 && f(&v["applied_thrust"]) == 0.0, "no thrust")?;
    let d = ctx.driver.status()?;
    ctx.check(d["vessel"]["throttle"] == 0.0, "throttle back at zero")?;
    ctx.check(f(&d["ut"]) < t0, format!("UT is back before the launch ({:.2})", f(&d["ut"])))?;
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    ctx.check(ui.amount(id, "LiquidFuel", f(&d["ut"])) == 225.0, "the server's tanks are full")?;

    ctx.step("and it flies again");
    ignite(ctx, &mut ui, id, ids[5])?;
    let v = wait_vessels(ctx, "lift-off", 30, |v| vessel(v, id).is_ok_and(|x| x["situation"] == "FLYING"))?;
    ctx.check(f(&vessel(&v, id)?["applied_thrust"]) == BOOSTER_THRUST, "the reverted vessel launches under the server's thrust")?;

    finish(ctx, log_from, warnings)
}
