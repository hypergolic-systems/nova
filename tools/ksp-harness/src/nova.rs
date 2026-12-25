//! Scenarios for Nova.Client: KSP as a client of nova-server
//! (specs/architecture.md, milestone 4).
//!
//! They need an install with Nova.Client in it, which the runner makes
//! (`just scenario client`; install.rs). Each
//! asserts on both sides: KSP's, through the driver's `nova` command
//! (plugins/Nova.Client/TestHooks.cs) and its stock commands; and the server's,
//! through the topic channel as the UI sees it and through the save file it
//! writes.
//!
//! The expected numbers are Nova's design for the slice's parts, written
//! out here rather than read from the game or from Nova's definition files
//! (data/Parts/Stock), so that a wrong value there, or a mistake in reading
//! it, shows up as a failed check.

use crate::nova_viewer::{drawn_motion, Tracked};
use crate::scenario::{Before, Ctx, Needs, Scenario};
use anyhow::{anyhow, bail, Context, Result};
use nova_proto::control as cp;
use nova_proto::save as pb;
use nova_proto::topics as tp;
use nova_scripted_client::topics::{sample, TopicProbe};
use prost::Message as _;
use serde_json::{json, Value};
use nova_server::catalog::{AttachNode, NodeKind};
use nova_server::defs::NodeSet;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "client/connect",
        about: "the mod starts nova-server on Nova's definition files, handshakes, reports what KSP loaded (part names and attach nodes), and exchanges frames; KSP's save path writes nothing",
        ..Scenario::ksp(Needs::PRUNED, connect)
    },
    Scenario {
        name: "client/scenes",
        about: "every scene change is granted by the server, and KSP moves between scenes on a Game that exists only in memory",
        ..Scenario::ksp(Needs::PRUNED, scenes)
    },
    Scenario {
        name: "client/launch",
        about: "launch through the server: the craft is materialised from the server's definition with the server's ids, stock behaviour off",
        ..Scenario::ksp(Needs::PRUNED, launch)
    },
    Scenario {
        name: "flight/burn",
        about: "fly under server-computed thrust and mass; burn the booster tank to exact depletion",
        ..Scenario::ksp(Needs::PRUNED, burn)
    },
    Scenario {
        name: "flight/sound",
        about: "an engine's sounds from the server's state (ENG-23): silent until lit, ignition once, a loop that follows the thrust and the player's volume, still through a pause; shutdown and flameout told apart; no false ignition and no stuck loop after a quickload, a revert or leaving the scene",
        ..Scenario::ksp(Needs::PRUNED, sound)
    },
    Scenario {
        name: "flight/stage",
        about: "stage: the server splits its world and sends Separate with the result; KSP carries it out and takes the ids; a quicksave in the window; parts and mass conserved",
        ..Scenario::ksp(Needs::PRUNED, stage)
    },
    Scenario {
        name: "flight/break",
        about: "which vessel is flown is the server's choice (a stock switch is a request it grants; stock's own pick does nothing); a joint overloaded in flight (DevOverloadJoint) is broken by the server's physics and KSP shows the two vessels it sends, under its ids, neither piece jumping as it is drawn",
        ..Scenario::ksp(Needs::PRUNED, breakage)
    },
    Scenario {
        name: "flight/crash",
        about: "a hard landing: destroyed parts and broken joints reach the server as events, and both sides end with the same wreckage, flying the vessel the server chose",
        ..Scenario::ksp(Needs::PRUNED, crash)
    },
    Scenario {
        name: "flight/saves",
        about: "quicksave, quickload (part trees reused), quickload across a staging (rebuilt), revert to launch",
        ..Scenario::ksp(Needs::PRUNED, saves)
    },
    Scenario {
        name: "flight/attitude",
        about: "attitude control (specs/design/control.md), the server's and drawn by KSP: a stock craft in orbit turned by its wheel, then by wheel and RCS, translated by RCS alone, held by SAS switched through stock's action group, and steered by its engine's gimbal; the server's axes are stock's",
        ..Scenario::ksp(Needs::PRUNED, attitude)
    },
    Scenario {
        name: "flight/frame",
        about: "the reference frame SAS and the navball share (control.md CTL-25) is the server's: stock's speed display, which the navballs read, follows it at launch and through the switch with altitude each way; a click on it is a command, shown when the server has carried it out; nothing in KSP changes it by itself",
        ..Scenario::ksp(Needs::PRUNED, frame)
    },
    Scenario {
        name: "flight/map",
        about: "a flight left with its map open, running or paused, for the space centre, the tracking station, the editor and the main menu, or reverted to its launch or to the editor: the map is up only where there is one, so what is drawn near the camera is drawn (Nova's ground in flight and at the space centre too); a quickload in the map leaves it open, and it still closes",
        ..Scenario::ksp(Needs::PRUNED, map)
    },
    Scenario {
        name: "failures/no-server",
        about: "(with NOVA_SERVER_BIN pointing nowhere) a server that cannot start is reported to the player, and the game stays stock",
        ..Scenario::ksp(Needs { env: &[("NOVA_SERVER_BIN", "/nonexistent/nova-server")], own_ksp: true, log_errors: true, ..Needs::PRUNED }, no_server)
    },
    Scenario {
        name: "failures/no-terrain",
        about: "Nova's terrain library missing: no Nova game starts and the player is told what is missing, how to get it and how to play on stock's ground; nothing falls back to it, and KSP without Nova is plain stock",
        ..Scenario::ksp(Needs { env: &[], own_ksp: true, log_errors: true, before: Before::NoTerrainLibrary, ..Needs::PRUNED }, no_terrain)
    },
    Scenario {
        name: "failures/other-ground",
        about: "KSP on Nova's ground, as it is with nothing set, attached to a server on stock's: refused, both settings named, and KSP without Nova is plain stock, its ground too",
        ..Scenario::ksp(Needs { env: &[], own_ksp: true, log_errors: true, before: Before::AttachedServerOnStocksGround, ..Needs::PRUNED }, other_ground)
    },
    Scenario {
        name: "failures/missing-part",
        about: "(with NOVA_DEFINITIONS pointing at definitions with one more file, for a part KSP does not have) the definition is reported as a warning naming the part and the file, on both sides, and the game goes on: the craft launches",
        ..Scenario::ksp(Needs { env: &[], own_ksp: true, before: Before::MissingPartDefinitions, ..Needs::PRUNED }, missing_part)
    },
    Scenario {
        name: "failures/damaged-save",
        about: "a saved game that does not open: Start Game starts a new one, and the player has a dialog on the screen, until they close it, that names the files the old game and its quicksave are kept as; the game can be played under it",
        ..Scenario::ksp(Needs { env: &[], own_ksp: true, ..Needs::PRUNED }, damaged_save)
    },
    Scenario {
        name: "full/install",
        about: "(on an install with every stock part and all of Nova's definitions) every stock part that has a definition is taken over and no other; the only warnings are for definitions of parts this install lacks (ReStock Plus's); the craft launches and flies among them",
        ..Scenario::ksp(Needs::FULL, full_install)
    },
    Scenario {
        name: "full/scenes",
        about: "client/scenes on that install",
        ..Scenario::ksp(Needs::FULL, scenes)
    },
    Scenario {
        name: "attach/connect",
        about: "client/connect with the mod attached to a server the harness runs (NOVA_SERVER_ATTACH, as GameData/Nova/attach.txt does on the laptop)",
        ..Scenario::ksp(ATTACHED, connect)
    },
    Scenario {
        name: "attach/launch",
        about: "client/launch against that server, and KSP's log streamed to its data directory",
        ..Scenario::ksp(ATTACHED, attached_launch)
    },
    Scenario {
        name: "attach/unreachable",
        about: "(with NOVA_SERVER_ATTACH at an address nothing listens on) a server that cannot be reached is reported to the player, and the game stays stock",
        ..Scenario::ksp(Needs { env: &[("NOVA_SERVER_ATTACH", "127.0.0.1:47619"), ("NOVA_SERVER_TOKEN", "attachtest")], own_ksp: true, log_errors: true, ..Needs::PRUNED }, no_server)
    },
    Scenario {
        name: "attach/bad-setting",
        about: "(with a NOVA_SERVER_ATTACH that has no port) the setting is reported to the player, and the game stays stock",
        ..Scenario::ksp(Needs { env: &[("NOVA_SERVER_ATTACH", "localhost")], own_ksp: true, log_errors: true, ..Needs::PRUNED }, no_server)
    },
    Scenario {
        name: "tool/extract-nodes",
        about: "(with NOVA_EXTRACT_OUT=<file> in the harness's environment) write the attach nodes KSP compiled, for the parts the server simulates (NOVA_EXTRACT_PARTS=all: every part), as a Nova definition file for servers that run with no KSP",
        ..Scenario::ksp(Needs { env: &[], ..Needs::PRUNED }, extract_nodes)
    },
    Scenario {
        name: "failures/server-lost",
        about: "the server dies in flight: the game is paused and the player is told",
        ..Scenario::ksp(Needs { env: &[], own_ksp: true, log_errors: true, ..Needs::PRUNED }, server_lost)
    },
];

const ATTACHED: Needs = Needs { env: &[], before: Before::AttachedServer, ..Needs::PRUNED };

// ---- What Nova's definitions say about the slice's craft -------------------
// (data/Parts/Stock, data/Resources: the old design's data for these parts.)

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
/// kg per litre.
const RP1: f64 = 0.8;
const LOX: f64 = 1.2;
const METHANE: f64 = 0.42;
/// FL-T400, its default loadout: litres of RP-1 and of Liquid Oxygen, at
/// the LV-T45's 2:3 by volume.
const BOOSTER_RP1: f64 = 800.0;
const BOOSTER_LOX: f64 = 1200.0;
/// FL-T100 as the slice craft fills it: litres of Methane and of Liquid
/// Oxygen, at the LV-909's 4:5 (server/nova-server/src/crafts.rs).
const UPPER_METHANE: f64 = 220.0;
const UPPER_LOX: f64 = 275.0;
/// The TD-12's ejection impulse to each side, N s (data/Parts/Stock/Decoupler.1.toml).
const TD12_IMPULSE_NS: f64 = 1000.0;
const UPPER_PROPELLANT_KG: f64 = UPPER_METHANE * METHANE + UPPER_LOX * LOX;
const BOOSTER_PROPELLANT_KG: f64 = BOOSTER_RP1 * RP1 + BOOSTER_LOX * LOX;
/// Fraction of a tank's capacity that boils off each second under the
/// plain insulation a tank has by default: 1 % a day of oxygen, 0.5 % a
/// day of methane. A few grams over a scenario: masses are checked to
/// half a kilogram and do not see it; tank levels and rates do.
const LOX_BOILOFF: f64 = 0.01 / 86_400.0;
const METHANE_BOILOFF: f64 = 0.005 / 86_400.0;
/// The longest a craft is taken to have stood since launch when a level is
/// checked against its boil-off, seconds.
const LONGEST_STAND: f64 = 3600.0;
/// LV-T45: newtons and vacuum Isp. LV-909: 60 kN.
const BOOSTER_THRUST: f64 = 215_000.0;
const BOOSTER_ISP: f64 = 315.0;
const UPPER_THRUST: f64 = 60_000.0;
const G0: f64 = 9.80665;
const PAD_LATITUDE: f64 = -0.0972;
const PAD_LONGITUDE: f64 = -74.5577;
/// KSP's physics step, seconds.
pub(crate) const DT: f64 = 0.02;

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

pub(crate) fn nova(ctx: &mut Ctx, op: &str, mut args: Value) -> Result<Value> {
    args["op"] = json!(op);
    ctx.call("nova", args)
}

pub(crate) fn status(ctx: &mut Ctx) -> Result<Value> {
    nova(ctx, "status", json!({}))
}

pub(crate) fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

pub(crate) fn vec3(v: &Value) -> [f64; 3] {
    [f(&v[0]), f(&v[1]), f(&v[2])]
}

pub(crate) fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Poll `nova status` until `done`.
pub(crate) fn wait_status(ctx: &mut Ctx, what: &str, secs: u64, mut done: impl FnMut(&Value) -> bool) -> Result<Value> {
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
pub(crate) fn wait_vessels(ctx: &mut Ctx, what: &str, secs: u64, mut done: impl FnMut(&Value) -> bool) -> Result<Value> {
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
pub(crate) fn command(ctx: &mut Ctx, op: &str, record: &str, args: Value) -> Result<Value> {
    let before = f(&status(ctx)?["commands"][record]["id"]);
    nova(ctx, op, args)?;
    let s = wait_status(ctx, &format!("the result of {record}"), 30, |s| {
        let c = &s["commands"][record];
        c["done"] == true && f(&c["id"]) != before
    })?;
    Ok(s["commands"][record].clone())
}

pub(crate) fn command_ok(ctx: &mut Ctx, op: &str, record: &str, args: Value) -> Result<Value> {
    let result = command(ctx, op, record, args)?;
    if result["ok"] != true {
        bail!("{record} was refused: {result}");
    }
    Ok(result)
}

pub(crate) fn probe(ctx: &mut Ctx) -> Result<TopicProbe> {
    let s = status(ctx)?;
    let url = s["topics_url"].as_str().ok_or_else(|| anyhow!("no topic URL in nova status"))?;
    let token = s["topics_token"].as_str().unwrap_or("");
    TopicProbe::connect(url, token).context("connecting to the topic channel")
}

/// A fresh connection to the topic channel with these topics subscribed and
/// up to date. A probe is not kept across a long wait: the server drops a
/// topic connection it has heard nothing from for 30 s.
pub(crate) fn topics(ctx: &mut Ctx, subscriptions: &[(tp::TopicKind, u32)]) -> Result<TopicProbe> {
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
pub(crate) fn server_log_problems(ctx: &mut Ctx, from_line: usize) -> Result<Vec<String>> {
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

/// Every line of the server log from `from_line` on, as written.
pub(crate) fn server_log_since(ctx: &mut Ctx, from_line: usize) -> Result<Vec<String>> {
    let s = status(ctx)?;
    let path = s["server_log"].as_str().ok_or_else(|| anyhow!("no server log path"))?;
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
    Ok(text.lines().skip(from_line).map(str::to_string).collect())
}

pub(crate) fn server_log_lines(ctx: &mut Ctx) -> Result<usize> {
    let s = status(ctx)?;
    let path = s["server_log"].as_str().ok_or_else(|| anyhow!("no server log path"))?;
    Ok(std::fs::read_to_string(path).map(|t| t.lines().count()).unwrap_or(0))
}

/// The line of the server log this KSP's own server began at: the KSPs run on
/// an install one after another write to one log.
fn server_log_start(ctx: &mut Ctx) -> Result<usize> {
    let lines = server_log_since(ctx, 0)?;
    lines.iter().rposition(|l| l.contains(" started: listening on ")).ok_or_else(|| anyhow!("the server log does not say that a server started"))
}

/// What every scenario ends with: neither side complained.
pub(crate) fn finish(ctx: &mut Ctx, log_from: usize, warnings_before: f64) -> Result<()> {
    finish_expecting(ctx, log_from, warnings_before, &[])
}

/// As [`finish`], with the server's WARN lines whose message contains one
/// of `expected` (what the scenario does on purpose) allowed.
pub(crate) fn finish_expecting(ctx: &mut Ctx, log_from: usize, warnings_before: f64, expected: &[&str]) -> Result<()> {
    let s = status(ctx)?;
    ctx.check(s["errors"] == 0, "the mod logged no errors")?;
    let warnings = f(&s["warnings"]) - warnings_before;
    ctx.check(warnings == 0.0, format!("the mod logged no warnings ({warnings} found)"))?;
    let problems: Vec<String> = server_log_problems(ctx, log_from)?.into_iter().filter(|p| !expected.iter().any(|e| p.contains(e))).collect();
    for p in &problems {
        println!("    server log: {p}");
    }
    ctx.check(problems.is_empty(), "no WARN or ERROR in the server log")?;
    Ok(())
}

/// Main menu, Nova in charge.
pub(crate) fn ready(ctx: &mut Ctx) -> Result<Value> {
    wait_status(ctx, "Nova to take charge (handshake and install check)", 60, |s| s["active"] == true)
}

/// A new game on the server, and KSP in the space centre it asks for.
pub(crate) fn new_game(ctx: &mut Ctx) -> Result<()> {
    ready(ctx)?;
    // Nothing a scenario before left held stands for the player's input.
    nova(ctx, "input", json!({"clear": true}))?;
    command_ok(ctx, "new_game", "new_game", json!({"title": "Harness"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    wait_status(ctx, "the space centre's desired world to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > 0.0)?;
    Ok(())
}

/// The slice craft on the pad, under physics. Returns the server's vessel id.
pub(crate) fn to_pad(ctx: &mut Ctx) -> Result<u32> {
    new_game(ctx)?;
    let result = command_ok(ctx, "launch", "launch", json!({"craft": "slice"}))?;
    let id = f(&result["vessel"]) as u32;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
    wait_status(ctx, "the flight scene's desired world to be applied", 30, |s| s["desired_applied"] == true)?;
    wait_vessels(ctx, "the server's mass for every part", 30, |v| {
        v["vessels"].as_array().is_some_and(|a| a.len() == 1 && a[0]["server_mass"].is_number() && in_physics(&a[0]))
    })?;
    stands_on_scenery(ctx)?;
    Ok(id)
}

/// Wait until KSP has offered the launch site's scenery.
pub(crate) fn stands_on_scenery(ctx: &mut Ctx) -> Result<()> {
    // The pad's own scenery is offered from the space centre on (two looks a
    // second apart must agree: Terrain.cs); until the server has it the
    // vessel stands on the server's stand-in pad, and it settles onto the
    // real one when it comes.
    let deadline = Instant::now() + Duration::from_secs(30);
    while f(&nova(ctx, "terrain", json!({}))?["scenery_offered"]) < 1.0 {
        if Instant::now() > deadline {
            bail!("KSP offered no scenery for the launch site");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

/// A vessel of `op=vessels` drawn as the server has it: placed from the
/// server's stream at the structure KSP holds and, for the flown vessel,
/// held by the server's physics (D31). KSP's own `packed` says nothing
/// now: every vessel is a packed puppet.
pub(crate) fn in_physics(v: &Value) -> bool {
    v["placed"] == true && (v["active"] != true || v["in_physics"] == true)
}

/// Wait until vessel `id`, standing, has come to rest: where KSP draws its
/// root, on average over a second, within 5 mm of the second before (a
/// launch eases gravity in over a second and lets the vessel settle onto
/// its ground; once settled it may still rock a little where it stands,
/// #223). Returns it as `op=vessels` has it then.
pub(crate) fn settled(ctx: &mut Ctx, id: u32) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mean_over_a_second = |ctx: &mut Ctx| -> Result<(Value, Value)> {
        let mut readings = Vec::new();
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(200));
            readings.push(vessel(&nova(ctx, "vessels", json!({}))?, id)?.clone());
        }
        let avg = |key: &str| readings.iter().map(|v| f(&v[key])).sum::<f64>() / readings.len() as f64;
        let mean = json!({"latitude": avg("latitude"), "longitude": avg("longitude"), "altitude": avg("altitude")});
        Ok((mean, readings.pop().unwrap_or(Value::Null)))
    };
    let (mut last, _) = mean_over_a_second(ctx)?;
    loop {
        let (mean, now) = mean_over_a_second(ctx)?;
        if surface_distance(&mean, &last) < 5e-3 {
            return Ok(now);
        }
        if Instant::now() > deadline {
            bail!("vessel {id} did not come to rest: {now}");
        }
        last = mean;
    }
}

/// Metres between where two readings of `op=vessels` draw a vessel's root
/// on Kerbin's surface (latitude, longitude, altitude), to first order.
pub(crate) fn surface_distance(a: &Value, b: &Value) -> f64 {
    let r = 600_000.0 + f(&a["altitude"]);
    let lat = f(&a["latitude"]).to_radians();
    let dn = (f(&a["latitude"]) - f(&b["latitude"])).to_radians() * r;
    let de = (f(&a["longitude"]) - f(&b["longitude"])).to_radians() * r * lat.cos();
    let du = f(&a["altitude"]) - f(&b["altitude"]);
    (dn * dn + de * de + du * du).sqrt()
}

/// What `op=track` recorded, kept with the run as `drawn-<what>.json` and
/// `frames-<what>.json`.
pub(crate) fn tracked(ctx: &mut Ctx, what: &str) -> Result<Tracked> {
    let t = Tracked { poses: nova(ctx, "tracked", json!({}))?, frames: nova(ctx, "frames", json!({}))? };
    std::fs::create_dir_all(&ctx.report.dir)?;
    std::fs::write(ctx.report.dir.join(format!("drawn-{what}.json")), t.poses.to_string())?;
    std::fs::write(ctx.report.dir.join(format!("frames-{what}.json")), t.frames.to_string())?;
    Ok(t)
}

/// The largest change of acceleration the splits of `flight/stage` and
/// `flight/break` make, m/s²: the upper stage that breaks loses 52 of thrust,
/// and its pieces are braked by 20 to 30 where the whole was by 10; the one
/// staged, coasting, goes from 10 to 60.
const UNFORESEEN_M_S2: f64 = 70.0;

/// Neither piece of a split may jump as KSP draws it, from `from_ut` on
/// (`op=track`'s frames). Both are drawn at the flown one's instant, ahead
/// of the stream, and what that had wrong is eased away.
fn pieces_drawn_smoothly(ctx: &mut Ctx, what: &str, tracked: &Tracked, flown: u32, other: u32, from_ut: f64) -> Result<()> {
    let pieces = [("flown", flown), ("other", other)].map(|(name, vessel)| (name, drawn_motion(tracked, vessel, from_ut)));
    for (name, m) in &pieces {
        ctx.metric(&format!("{what}_{name}_piece_worst_jump_m"), format!("{:.4}", m.path_m));
        ctx.metric(&format!("{what}_{name}_piece_ahead_s"), format!("{:.3}", m.ahead_s));
    }
    for (name, m) in &pieces {
        ctx.check(m.every_frame() && m.back_s < 1e-6, format!("the {name} piece is drawn in every frame KSP draws, its time never going back ({} frames, {} missed, {:.1e} s)", m.frames, m.missed, m.back_s))?;
        ctx.check(
            m.path_m < m.may_be_off(UNFORESEEN_M_S2),
            format!("the {name} piece is on a smooth path from the {what} on: no frame more than {:.4} m off the path of the one before (limit {:.3} m, the picture up to {:.3} s past the stream)", m.path_m, m.may_be_off(UNFORESEEN_M_S2), m.ahead_s),
        )?;
    }
    Ok(())
}

/// The server's situation for a vessel (VESSELS): KSP draws a puppet and
/// does not judge its situation.
pub(crate) fn server_situation(ctx: &mut Ctx, id: u32) -> Result<tp::Situation> {
    let ui = topics(ctx, &[(tp::TopicKind::Vessels, 0)])?;
    let v = ui.vessels.get(&id).ok_or_else(|| anyhow!("no vessel {id} on VESSELS"))?;
    Ok(tp::Situation::try_from(v.situation).unwrap_or(tp::Situation::Unspecified))
}

pub(crate) fn vessel<'a>(vessels: &'a Value, id: u32) -> Result<&'a Value> {
    vessels["vessels"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["id"] == id))
        .ok_or_else(|| anyhow!("no vessel {id} in {vessels}"))
}

pub(crate) fn part_ids(vessel: &Value) -> Vec<u32> {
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
    // Stock refreshes a puppet's mass from the server's ramp once a
    // physics frame: up to a few frames of a burn behind.
    let rate: f64 = v["parts"].as_array().map_or(0.0, |a| a.iter().map(|p| f(&p["server_mass_rate"]).abs()).sum());
    ctx.check((ksp - server).abs() < 0.5 + rate * 3.0 * DT, format!("{what}: KSP's mass is the server's ({ksp:.2} kg, {server:.2} kg)"))?;
    ctx.check((server - expected).abs() < 0.5, format!("{what}: the mass is {expected:.1} kg ({server:.2})"))?;
    Ok(())
}

/// The mass of a vessel whose engines have stopped, once KSP has it from the
/// server. The thrust drawn is gone a frame or two before stock has the mass
/// of the burn's end: until no part's mass runs any more (a cryogen's
/// boil-off is far below 0.01 kg/s), KSP's is the server's ramp's, and that
/// the mass the server's physics moves.
fn mass_at_rest(ctx: &mut Ctx, id: u32) -> Result<f64> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        ctx.ksp.check_alive()?;
        let v = nova(ctx, "vessels", json!({}))?;
        let v = vessel(&v, id)?;
        let snap = nova(ctx, "snapshot", json!({}))?;
        let r = &snap["response"];
        let (ksp, ramp, physics) = (f(&v["mass"]), f(&v["server_mass"]), f(&r["mass"]));
        let rate: f64 = v["parts"].as_array().map_or(f64::NAN, |a| a.iter().map(|p| f(&p["server_mass_rate"]).abs()).sum());
        if rate < 0.01 && (ksp - ramp).abs() < 0.05 && f(&r["vessel"]) as u32 == id && (ramp - physics).abs() < 0.05 {
            return Ok(ksp);
        }
        if Instant::now() > deadline {
            bail!("vessel {id}'s mass did not settle after its burn: KSP {ksp:.2} kg, the server's ramp {ramp:.2} kg at {rate:.3} kg/s, its physics {physics:.2} kg");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Stock behaviour is off: one Nova module per part, no stock resources.
/// Waterfall's module stays where an effects pack put one (architecture
/// §5.12); nothing else of stock's or another mod's does.
fn check_stock_off(ctx: &mut Ctx, v: &Value) -> Result<()> {
    let parts = v["parts"].as_array().cloned().unwrap_or_default();
    let only_nova = |p: &Value| {
        let modules: Vec<&str> = p["modules"].as_array().map(|a| a.iter().filter_map(|m| m.as_str()).collect()).unwrap_or_default();
        modules.iter().filter(|m| **m == "NovaPartModule").count() == 1 && modules.iter().all(|m| *m == "NovaPartModule" || *m == "ModuleWaterfallFX")
    };
    let clean = parts.iter().all(|p| only_nova(p) && p["resources"] == 0 && p["state"] != "ACTIVE");
    ctx.check(clean, "every part has the Nova module and nothing else but Waterfall's: no stock module, no stock resource, never activated by stock staging")
}

pub(crate) fn set_throttle(ctx: &mut Ctx, value: f64) -> Result<()> {
    ctx.call("throttle", json!({"value": value}))?;
    Ok(())
}

/// Sample the active vessel at the first physics frame at or after `ut`.
pub(crate) fn sample_at(ctx: &mut Ctx, ut: f64) -> Result<Value> {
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

/// Where a sample's vessel was at exactly `wanted_ut`, to first order.
fn position_at_wanted(s: &Value) -> [f64; 3] {
    let (p, v, dt) = (vec3(&s["drawn_position"]), vec3(&s["drawn_velocity"]), f(&s["drawn_ut"]) - f(&s["wanted_ut"]));
    [p[0] - v[0] * dt, p[1] - v[1] * dt, p[2] - v[2] * dt]
}

/// Altitude the vessel had at exactly `wanted_ut`, to first order.
fn altitude_at_wanted(s: &Value) -> f64 {
    f(&s["altitude"]) - f(&s["vertical_speed"]) * (f(&s["drawn_ut"]) - f(&s["wanted_ut"]))
}

pub(crate) fn save_path(ctx: &mut Ctx, name: &str) -> Result<PathBuf> {
    let s = status(ctx)?;
    // Attached to a server it did not start, the mod does not know the
    // server's data directory; the server keeps its log there
    // (runner.rs gives it no other log file).
    let dir = match (s["data_dir"].as_str(), s["attach"].is_string(), s["server_log"].as_str()) {
        (Some(dir), _, _) => PathBuf::from(dir),
        (None, true, Some(log)) => PathBuf::from(log).parent().map(PathBuf::from).ok_or_else(|| anyhow!("the server's log {log} is in no directory"))?,
        _ => bail!("no data directory in nova status"),
    };
    Ok(dir.join("saves").join(format!("{name}.nvs")))
}

pub(crate) fn read_save(ctx: &mut Ctx, name: &str) -> Result<pb::SaveFile> {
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

/// A vessel's saved angular velocity.
fn saved_spin(save: &pb::SaveFile, vessel: u32) -> Result<[f64; 3]> {
    let v = save
        .vessels
        .iter()
        .find(|v| v.structure.as_ref().is_some_and(|s| s.persistent_id == vessel))
        .ok_or_else(|| anyhow!("vessel {vessel} is not in the save"))?;
    let k = v.state.as_ref().and_then(|s| s.flight.as_ref()).and_then(|f| f.kinematics.as_ref()).ok_or_else(|| anyhow!("no kinematics saved"))?;
    Ok(k.angular_velocity.as_ref().map_or([f64::NAN; 3], |v| [v.x, v.y, v.z]))
}

// ---- (a) and (b): lifecycle, catalogue, frames, saves a no-op ---------------

fn connect(ctx: &mut Ctx) -> Result<()> {
    ctx.step("waiting for Nova to take charge");
    let s = ready(ctx)?;
    let log_from = 0;
    // Attached (NOVA_SERVER_ATTACH, attach/connect), the server
    // is one the mod did not start: it has no process of its own, and the
    // server's own log says which definitions it was given.
    let attached = s["attach"].as_str().map(str::to_string);
    if let Some(control) = &attached {
        ctx.check(s["state"] == "Up" && s["server_running"] == false && f(&s["server_pid"]) == 0.0, format!("the mod attached to nova-server at {control} ({}), started none of its own, and completed the handshake", s["attach_source"]))?;
        ctx.check(s["control"] == control.as_str() && s["topics_url"].as_str().is_some_and(|u| u.starts_with("ws://127.0.0.1:")), "the control channel is the attach setting's, and the server named its topic channel")?;
    } else {
        ctx.check(s["state"] == "Up" && s["server_running"] == true, "the mod started nova-server and completed the handshake")?;
        ctx.check(f(&s["server_pid"]) > 0.0 && s["topics_url"].as_str().is_some_and(|u| u.starts_with("ws://127.0.0.1:")), "the server announced itself and its topic channel")?;
    }
    ctx.step(format!("  server pid {} control {} topics {} build {}", s["server_pid"], s["control"], s["topics_url"], s["server_build"]));
    ctx.check(s["install_accepted"] == true && s["install_warnings"] == json!([]) && s["install_problems"] == json!([]), "the server took what KSP reported: every definition names a part KSP loaded, and none is wrong")?;
    let definitions = ctx.ksp.ksp_dir.join("GameData/Nova/Data");
    if attached.is_none() {
        ctx.check(s["definitions"].as_str().is_some_and(|d| std::path::Path::new(d) == definitions), format!("the server was given Nova's own definition files ({})", definitions.display()))?;
    }
    let mut simulated: Vec<String> = s["simulated_parts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    simulated.sort();
    let own = own_parts(ctx)?;
    // What the install was given definitions for (install.rs, and Nova's own): the slice's parts and attitude-stock's
    // among them.
    let expected: Vec<String> = defined_parts(&definitions.join("Parts"))?.into_values().collect::<BTreeSet<_>>().into_iter().collect();
    let crafts_defined = CRAFT.iter().map(|c| c.0).chain(ATTITUDE_CRAFT.iter().copied()).all(|p| expected.iter().any(|e| e == p));
    ctx.check(!own.is_empty() && crafts_defined && simulated == expected, format!("the server named the parts it simulates, every part the install has a definition for (the slice's, attitude-stock's and Nova's own), and stock modules were removed from exactly those prefabs ({})", simulated.len()))?;
    let log = std::fs::read_to_string(s["server_log"].as_str().unwrap_or("")).unwrap_or_default();
    let read = log.lines().find(|l| l.contains("KSP reported")).map(str::to_string);
    ctx.step(format!("  server: {}", read.as_deref().unwrap_or("(no install line in the server log)")));
    let count = format!(": {} simulated", expected.len());
    ctx.check(read.is_some_and(|l| l.contains(&count) && l.contains("(0 stand-ins, 0 not in use)") && l.contains("bodies from KSP")), "the server simulates the parts its definition files name, none a stand-in: they are Nova's design; KSP sent it names, attach nodes and bodies")?;
    let started = log.lines().find(|l| l.contains("read the definitions in")).map(str::to_string);
    ctx.step(format!("  server: {}", started.as_deref().unwrap_or("(no start line in the server log)")));
    if attached.is_some() {
        let named = started.as_deref().is_some_and(|l| l.contains(&definitions.display().to_string()));
        ctx.check(named, format!("the server read Nova's own definition files ({})", definitions.display()))?;
    }
    let mut resources = 0;
    for file in std::fs::read_dir(definitions.join("Resources"))? {
        resources += std::fs::read_to_string(file?.path())?.lines().filter(|l| l.trim() == "[[resource]]").count();
    }
    let read_at_start = format!("{} parts simulated (0 stand-ins), {resources} resources, 0 crafts", expected.len());
    ctx.check(started.is_some_and(|l| l.contains(&read_at_start)), "before KSP reported, the server had the definitions and no attach nodes: no craft could be stacked")?;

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

    ctx.step("the server's clock with no vessels: snapshots flow and KSP's UT follows them (D30, D31)");
    let a = nova(ctx, "placement", json!({}))?;
    let ut_a = f(&status(ctx)?["ut"]);
    std::thread::sleep(Duration::from_secs(3));
    let b = nova(ctx, "placement", json!({}))?;
    let ut_b = f(&status(ctx)?["ut"]);
    let received = f(&b["received"]) - f(&a["received"]);
    ctx.check(received >= 3.0 / DT * 0.8, format!("a snapshot every tick of the server's clock reaches KSP ({received} in 3 s)"))?;
    ctx.check(b["malformed"] == 0, "none of them malformed")?;
    ctx.check((ut_b - ut_a - 3.0).abs() < 0.5, format!("KSP's UT runs at the server's real-time rate ({:.2} s in 3 s)", ut_b - ut_a))?;
    let now = ui.sync()?;
    let ksp_ut = f(&status(ctx)?["ut"]);
    let server_ut = ui.ut_at(now).unwrap_or(f64::NAN);
    ctx.check((server_ut - ksp_ut).abs() < 0.5, format!("the clock topic's UT is KSP's ({server_ut:.2} vs {ksp_ut:.2})"))?;
    ctx.metric("ksc_playout_delay_ms", format!("{:.1}", f(&b["delay_ms"])));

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
        let received = f(&nova(ctx, "placement", json!({}))?["received"]);
        std::thread::sleep(Duration::from_millis(500));
        let later = status(ctx)?;
        let flowing = f(&nova(ctx, "placement", json!({}))?["received"]) > received;
        ctx.check(f(&later["ut"]) > f(&before["ut"]) && flowing, format!("{driver_scene}: UT carries on from {:.2} and the server's snapshots flow", f(&before["ut"])))?;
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

    ctx.step("Start Game on the main menu skips KSP's save submenu and enters the server's save directly");
    nova(ctx, "stock_main_menu_start", json!({}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    wait_status(ctx, "the space centre's desired world to be applied", 30, |s| s["desired_applied"] == true && s["server_scene"] == "SceneSpaceCenter")?;
    ui.sync()?;
    ctx.check(ui.session.is_some_and(|x| x.scene == tp::Scene::SpaceCenter as i32), "Start Game jumped straight to SPACECENTER")?;
    ctx.check(ui.vessels.contains_key(&id), "the server's vessel is still in the world")?;

    ctx.check(files_under(&ctx.ksp.ksp_dir.join("saves").join("Nova")).is_empty(), "through all of it KSP wrote no file to its save folder")?;
    finish(ctx, log_from, warnings)
}

/// Stock's flag that the map is up (static, read by whatever draws near the
/// camera) against whether the scene has a map open; and Nova's own ground,
/// where KSP runs with it: patches in the list, and frames in which they were
/// drawn (the list alone outlives a map opened over it).
fn map_is(ctx: &mut Ctx, up: bool, place: &str) -> Result<()> {
    let says = nova(ctx, "map", json!({}))?;
    ctx.check(says == up, format!("{place}: the map is {} (stock says {says})", if up { "up" } else { "not up" }))?;
    let scene = nova(ctx, "status", json!({}))?["scene"].clone();
    let on = scene == "SPACECENTER" || (scene == "FLIGHT" && !up);
    let planet = nova(ctx, "planet", json!({}))?;
    if on && !planet.is_null() {
        let mut frames = f(&planet["frames"]);
        let deadline = Instant::now() + Duration::from_secs(20);
        let drawn = loop {
            std::thread::sleep(Duration::from_millis(200));
            let now = nova(ctx, "planet", json!({}))?;
            let drawn = if f(&now["frames"]) > frames { f(&now["drawn"]) } else { 0.0 };
            if drawn > 0.0 || Instant::now() > deadline {
                break drawn;
            }
            frames = f(&now["frames"]);
        };
        ctx.check(drawn > 0.0, format!("{place}: Nova's ground is drawn ({drawn} patches)"))?;
    }
    Ok(())
}

fn map(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let open = |ctx: &mut Ctx, place: &str| -> Result<()> {
        nova(ctx, "map", json!({"open": true}))?;
        // Stock's own opening takes a moment more than its flag.
        std::thread::sleep(Duration::from_secs(1));
        map_is(ctx, true, place)
    };
    let launch = |ctx: &mut Ctx| -> Result<()> {
        command_ok(ctx, "launch", "launch", json!({"craft": "slice"}))?;
        crate::nova_fleet::arrive(ctx, "FLIGHT")?;
        map_is(ctx, false, "a new flight")
    };

    ctx.step("to the space centre from the map");
    to_pad(ctx)?;
    open(ctx, "the first flight")?;
    crate::nova_fleet::enter(ctx, "SPACECENTER")?;
    map_is(ctx, false, "the space centre")?;

    ctx.step("a quickload in the map, then to the space centre from the paused map");
    launch(ctx)?;
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    open(ctx, "the second flight")?;
    let epoch = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    wait_status(ctx, "the quickload's world to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    ctx.wait(&["flight_ready==true"], 60)?;
    map_is(ctx, true, "after the quickload")?;
    nova(ctx, "map", json!({"open": false}))?;
    map_is(ctx, false, "closed by the player")?;
    open(ctx, "opened again")?;
    nova(ctx, "eval", json!({"code": "FlightDriver.SetPause(true, true);"}))?;
    crate::nova_fleet::enter(ctx, "SPACECENTER")?;
    map_is(ctx, false, "the space centre")?;

    ctx.step("to the tracking station, whose map is always up, and from it");
    launch(ctx)?;
    open(ctx, "the third flight")?;
    crate::nova_fleet::enter(ctx, "TRACKSTATION")?;
    map_is(ctx, true, "the tracking station")?;
    crate::nova_fleet::enter(ctx, "SPACECENTER")?;
    map_is(ctx, false, "the space centre")?;

    ctx.step("a revert to launch in the map, then to the editor from the map");
    launch(ctx)?;
    open(ctx, "the fourth flight")?;
    let epoch = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "stock_revert", "revert_to_launch", json!({}))?;
    wait_status(ctx, "the launch state to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    ctx.wait(&["flight_ready==true"], 60)?;
    map_is(ctx, false, "after the revert to launch")?;
    open(ctx, "opened after the revert")?;
    crate::nova_fleet::enter(ctx, "EDITOR")?;
    map_is(ctx, false, "the editor")?;
    crate::nova_fleet::enter(ctx, "SPACECENTER")?;
    map_is(ctx, false, "the space centre after the editor")?;

    ctx.step("a revert to the editor in the map");
    launch(ctx)?;
    open(ctx, "the fifth flight")?;
    nova(ctx, "stock_revert_to_editor", json!({}))?;
    crate::nova_fleet::arrive(ctx, "EDITOR")?;
    map_is(ctx, false, "the editor after the revert")?;
    crate::nova_fleet::enter(ctx, "SPACECENTER")?;
    map_is(ctx, false, "the space centre after the revert")?;

    ctx.step("to the main menu, and into a game from it");
    launch(ctx)?;
    open(ctx, "the sixth flight")?;
    crate::nova_fleet::enter(ctx, "MAINMENU")?;
    map_is(ctx, false, "the main menu")?;
    new_game(ctx)?;
    map_is(ctx, false, "the new game's space centre")?;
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
    let per_part_ok = v["parts"].as_array().is_some_and(|a| a.iter().all(|p| (f(&p["mass"]) - f(&p["server_mass"])).abs() < 0.05));
    ctx.check(per_part_ok, "every part's mass is the server's for that part")?;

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

    ctx.step("the attach nodes checked in for servers with no KSP are the ones this KSP reported");
    let reported = reported_nodes(ctx, false)?;
    let checked_in = checked_in_nodes()?;
    for (name, set) in &reported {
        if checked_in.get(name) != Some(set) {
            bail!("the extracted attach nodes of {name} are stale: run `just extract-attach-nodes`. KSP has {set:?}; the file has {:?}", checked_in.get(name));
        }
    }
    let slice_reported = CRAFT.iter().all(|(name, _)| reported.contains_key(*name));
    ctx.check(slice_reported && checked_in.len() == reported.len(), format!("server/nova-server/fixtures/extracted/attach-nodes.toml holds exactly the {} simulated parts KSP reported, the slice's among them, node for node", reported.len()))?;

    ctx.step("the server's assembly from configs agrees with KSP's report for the slice's parts (AERO-2)");
    check_mesh_assembly(ctx)?;

    ctx.step("it rests on the pad in the server's physics, and KSP draws it there (D30, D31)");
    let v = settled(ctx, id)?;
    std::thread::sleep(Duration::from_secs(3));
    let later = nova(ctx, "vessels", json!({}))?;
    let w = vessel(&later, id)?;
    let moved = surface_distance(w, &v);
    ctx.check(moved < 0.05 && f(&w["tilt_deg"]) < 2.0, format!("it has not moved ({moved:.4} m in 3 s; viewer/pad measures its rest)"))?;
    let situation = server_situation(ctx, id)?;
    ctx.check(situation == tp::Situation::Prelaunch, format!("the server has it PRELAUNCH ({situation:?})"))?;
    ctx.check(f(&w["thrust"]) == 0.0 && f(&w["drawn_thrust"]) == 0.0, "no thrust before staging")?;
    ctx.check(w["packed"] == true && in_physics(w), "KSP holds it as a packed puppet, placed from the stream; the server's physics holds it")?;
    let snap = nova(ctx, "snapshot", json!({}))?;
    ctx.check(snap["response"]["contact"] == true, "and the server's physics has it touching the ground")?;
    finish(ctx, log_from, warnings)
}

// ---- (d): thrust and mass from the server ----------------------------------

/// Throttle up and fire the first stage; returns the UT the booster's tank
/// began to drain, from the server.
pub(crate) fn ignite(ctx: &mut Ctx, ui: &mut TopicProbe, id: u32, booster_tank: u32) -> Result<f64> {
    // The slice has no fins: in the server's air it is unstable and
    // tumbles within seconds unless SAS holds it, the gimbal steering.
    switch(ctx, id, "SAS", true)?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "thrust on the booster engine", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) > 0.0))?;
    ui.sync()?;
    let rp1 = ui.tank(id, booster_tank, 0).ok_or_else(|| anyhow!("no tank topic for the booster tank"))?;
    let ramp = rp1.amount.as_ref().ok_or_else(|| anyhow!("no amount"))?;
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

    ctx.step("Waterfall's controllers on the engine are Nova's, fed from the server");
    eval_numbers(ctx, &waterfall_module(booster_engine))?;
    // Its Start, a frame later, loads the controllers: read once it has.
    let mut idle = waterfall_values(ctx, booster_engine);
    for _ in 0..50 {
        if idle.is_ok() {
            break;
        }
        idle = waterfall_values(ctx, booster_engine);
    }
    let idle = idle?;
    ctx.check(idle.nova, format!("every controller Waterfall made on a part Nova draws is Nova's ({})", idle.kinds))?;
    ctx.check(idle.throttle == 0.0 && idle.thrust == 0.0 && idle.on == 0.0, format!("before ignition the engine draws as off ({idle:?})"))?;

    ctx.step("throttle up and stage: the Stage command, not stock staging");
    let t0 = ignite(ctx, &mut ui, id, booster_tank)?;
    let rp1 = ui.tank(id, booster_tank, 0).and_then(|s| s.amount.clone()).ok_or_else(|| anyhow!("no RP-1 tank"))?;
    let lox = ui.tank(id, booster_tank, 1).and_then(|s| s.amount.clone()).ok_or_else(|| anyhow!("no Liquid Oxygen tank"))?;
    // The engine draws kerosene and oxygen at 2:3 by volume, which is how
    // the tank holds them; the oxygen also boils off, and has since launch.
    let flow = booster_mass_flow();
    let litres = flow / ((2.0 * RP1 + 3.0 * LOX) / 5.0);
    let lox_boiling = BOOSTER_LOX * LOX_BOILOFF;
    let (rp1_rate, lox_rate) = (-litres * 2.0 / 5.0, -litres * 3.0 / 5.0 - lox_boiling);
    ctx.check((rp1.rate - rp1_rate).abs() < 1e-6 && (lox.rate - lox_rate).abs() < 1e-9, format!("the server drains the tank at the engine's mass flow ({flow:.4} kg/s: RP-1 {:.5}, Liquid Oxygen {:.5} L/s, {lox_boiling:.6} of that boil-off)", rp1.rate, lox.rate))?;
    let (rp1_lit, lox_lit) = (sample(&rp1, t0), sample(&lox, t0));
    let boiled = BOOSTER_LOX - lox_lit;
    ctx.check(rp1_lit == BOOSTER_RP1 && (0.0..=lox_boiling * LONGEST_STAND).contains(&boiled), format!("at ignition the tank held all its RP-1 and its oxygen less what boiled off on the pad ({boiled:.6} L)"))?;
    // So the oxygen runs out first, by a hair, and that ends the burn.
    let burn_time = lox_lit / -lox_rate;
    let depletion = t0 + burn_time;
    let server_depletion = lox.ut + lox.value / -lox.rate;
    ctx.check((server_depletion - depletion).abs() < 1e-6 && (burn_time - 29.885).abs() < 0.01, format!("so the oxygen will be gone {burn_time:.3} s after ignition, at UT {depletion:.3}"))?;
    let rp1_left = BOOSTER_RP1 + rp1_rate * burn_time;

    let now = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&now, id)?.clone();
    ctx.check(f(&v["thrust"]) == BOOSTER_THRUST && f(&v["drawn_thrust"]) == BOOSTER_THRUST, format!("KSP draws the server's thrust, {BOOSTER_THRUST} N, on the booster engine"))?;
    let engine_only = v["parts"].as_array().is_some_and(|a| a.iter().all(|p| (f(&p["drawn_thrust"]) > 0.0) == (f(&p["id"]) as u32 == booster_engine)));
    ctx.check(engine_only, "and on no other part")?;
    check_stock_off(ctx, &v)?;

    ctx.step("mid-burn: mass follows the server's ramp between its messages");
    let mid = sample_at(ctx, t0 + 10.0)?;
    let lit = waterfall_values(ctx, booster_engine)?;
    ctx.check(lit.throttle == 1.0 && lit.thrust == 1.0 && lit.on == 1.0, format!("Waterfall draws the engine at the server's full thrust ({lit:?})"))?;
    // The controllers update once a frame, from the newest snapshot then;
    // the read here may be a snapshot later.
    let near = |a: f64, b: f64| (a - b).abs() <= 0.01 * b.abs() + 1e-4;
    ctx.check(lit.density > 0.0 && lit.density < idle.density && near(lit.air, lit.density.powf(lit.exponent)), format!("its air is the server's, thinner as it climbs ({:.4} kg/m³ from {:.4} on the pad; the controller {:.4})", lit.density, idle.density, lit.air))?;
    ctx.check(lit.mach > 0.0 && near(lit.mach, lit.served_mach), format!("its Mach number is the server's ({:.3}; the controller {:.3})", lit.served_mach, lit.mach))?;
    let expected = wet_mass() - flow * (f(&mid["ut"]) - t0);
    ctx.check((f(&mid["server_mass"]) - expected).abs() < 0.5, format!("10 s in, the server's mass is {:.2} kg; the analytic value is {expected:.2}", f(&mid["server_mass"])))?;
    // Stock refreshes a puppet's mass from the server's ramp once a
    // physics frame: a frame or two of the burn behind.
    ctx.check((f(&mid["mass"]) - expected).abs() < flow * 3.0 * DT, format!("and KSP's is {:.2} kg, within a few frames' flow of it", f(&mid["mass"])))?;
    let situation = server_situation(ctx, id)?;
    ctx.check(f(&mid["vertical_speed"]) > 50.0 && situation == tp::Situation::Flying, format!("the vessel is climbing ({:.1} m/s), flying by the server's say ({situation:?})", f(&mid["vertical_speed"])))?;
    let s = status(ctx)?;
    let ticks = (f(&mid["ut"]) - t0) / DT;
    ctx.check(f(&s["part_outputs"]) < ticks / 2.0, format!("a steady burn sends little: {} part outputs since launch, in {ticks:.0} ticks (SAS steering the gimbal among them)", s["part_outputs"]))?;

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
    ctx.check(late.abs() <= 4.0 * DT, format!("KSP stopped drawing thrust within a few frames of the analytic depletion time ({late:.3} s after)"))?;
    let ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    let ut = f(&after["ut"]);
    let left = sample(&ui.tank(id, booster_tank, 0).and_then(|s| s.amount.clone()).unwrap_or_default(), ut)
        + sample(&ui.tank(id, booster_tank, 1).and_then(|s| s.amount.clone()).unwrap_or_default(), ut);
    ctx.check((left - rp1_left).abs() < 1e-6 && (0.0..0.01).contains(&rp1_left), format!("the server's booster tank is out of oxygen, with the {rp1_left:.4} L of RP-1 left that the boiled oxygen would have burnt"))?;
    let oxygen_left = sample(&ui.tank(id, booster_tank, 1).and_then(|s| s.amount.clone()).unwrap_or_default(), ut);
    ctx.check(oxygen_left == 0.0, "its oxygen is exactly gone")?;
    let upper_tank = ids[2];
    let methane = ui.tank(id, upper_tank, 0).and_then(|s| s.amount.clone()).ok_or_else(|| anyhow!("no Methane tank in the upper tank volume"))?;
    let upper_lox = ui.tank(id, upper_tank, 1).and_then(|s| s.amount.clone()).ok_or_else(|| anyhow!("no Liquid Oxygen tank in the upper tank volume"))?;
    let untouched = (methane.rate + UPPER_METHANE * METHANE_BOILOFF).abs() < 1e-12
        && (upper_lox.rate + UPPER_LOX * LOX_BOILOFF).abs() < 1e-12
        && (0.0..=UPPER_METHANE * METHANE_BOILOFF * LONGEST_STAND).contains(&(UPPER_METHANE - sample(&methane, ut)))
        && (0.0..=UPPER_LOX * LOX_BOILOFF * LONGEST_STAND).contains(&(UPPER_LOX - sample(&upper_lox, ut)));
    ctx.check(untouched, format!("and the upper stage's tank is untouched but for its own boil-off ({:.5} L of Methane, {:.5} L of Liquid Oxygen): a tank feeds its own stage", sample(&methane, ut), sample(&upper_lox, ut)))?;
    let end = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&end, id)?.clone();
    ctx.check(f(&v["thrust"]) == 0.0 && f(&v["drawn_thrust"]) == 0.0, "after burn-out thrust is zero on both sides")?;
    check_mass(ctx, &v, wet_mass() - BOOSTER_PROPELLANT_KG, "after burn-out")?;
    finish(ctx, log_from, warnings)
}

// ---- An engine's sounds -----------------------------------------------------

/// A part's AudioSources in one role (plugins/Nova.Client/Sounds.cs):
/// whether any plays, the loudest volume and its pitch, and how often one
/// was started.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Heard {
    pub playing: bool,
    pub volume: f64,
    pub pitch: f64,
    pub at_full: f64,
    pub starts: f64,
}

/// The sound of `role` on part `id`, wherever the part is now.
pub(crate) fn heard(ctx: &mut Ctx, id: u32, role: &str) -> Result<Heard> {
    let vessels = nova(ctx, "vessels", json!({}))?;
    heard_in(&vessels, id, role)
}

pub(crate) fn heard_in(vessels: &Value, id: u32, role: &str) -> Result<Heard> {
    let part = vessels["vessels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v["parts"].as_array())
        .flatten()
        .find(|p| f(&p["id"]) as u32 == id)
        .ok_or_else(|| anyhow!("no part {id} in KSP"))?;
    let voices: Vec<&Value> = part["sounds"].as_array().into_iter().flatten().filter(|s| s["role"] == role).collect();
    if voices.is_empty() {
        bail!("{} has no {role} sound: {}", part["name"], part["sounds"]);
    }
    let mut h = Heard::default();
    for s in voices {
        h.playing |= s["playing"] == true;
        h.starts += f(&s["starts"]);
        h.at_full = h.at_full.max(f(&s["volume_at_full"]).min(1.0));
        if s["playing"] == true && f(&s["volume"]) >= h.volume {
            (h.volume, h.pitch) = (f(&s["volume"]), f(&s["pitch"]));
        }
    }
    Ok(h)
}

/// Wait until the sound of `role` on part `id` satisfies `done`.
fn wait_heard(ctx: &mut Ctx, id: u32, role: &str, what: &str, mut done: impl FnMut(&Heard) -> bool) -> Result<Heard> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let h = heard(ctx, id, role)?;
        if done(&h) {
            return Ok(h);
        }
        if Instant::now() > deadline {
            bail!("timed out waiting for {what}: {role} is {h:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// How often `part` has been heard igniting, shutting down, flaming out;
/// 0 for one its config has no sound for (ReStock's LV-909 has none for a
/// shutdown).
fn events(ctx: &mut Ctx, part: u32) -> Result<[f64; 3]> {
    let v = nova(ctx, "vessels", json!({}))?;
    Ok(["ignition", "shutdown", "flameout"].map(|role| heard_in(&v, part, role).map_or(0.0, |h| h.starts)))
}

fn set_running(ctx: &mut Ctx, part: u32, running: bool) -> Result<()> {
    let (result, _) = probe(ctx)?.command(tp::command::Op::SetEngineRunning(tp::SetEngineRunning { part, running }))?;
    ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("SetEngineRunning {running}: {}", result.message))
}

fn sound(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let before = nova(ctx, "vessels", json!({}))?;
    let ids = part_ids(vessel(&before, id)?);
    let (engine, upper) = (ids[6], ids[3]);
    for part in vessel(&before, id)?["parts"].as_array().into_iter().flatten().filter(|p| p["sounds"].is_array()) {
        let clips: Vec<String> = part["sounds"].as_array().into_iter().flatten().map(|s| format!("{} {}", s["role"].as_str().unwrap_or("?"), s["clip"].as_str().unwrap_or("?"))).collect();
        println!("    {}: {}", part["name"].as_str().unwrap_or("?"), clips.join(", "));
    }

    ctx.step("on the pad: silent");
    let quiet = heard(ctx, engine, "thrust")?;
    let ok = !quiet.playing && quiet.starts == 0.0 && events(ctx, engine)? == [0.0; 3];
    ctx.check(ok, format!("no sound before the stage fires ({quiet:?})"))?;

    ctx.step("staged with the throttle shut: it ignites (ENG-9) and gives no thrust");
    switch(ctx, id, "SAS", true)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let lit = wait_heard(ctx, engine, "ignition", "the ignition sound", |h| h.starts > 0.0)?;
    ctx.check(lit.playing && lit.volume > 0.0, format!("the ignition sound plays ({lit:?})"))?;
    let ok = !heard(ctx, engine, "thrust")?.playing;
    ctx.check(ok, "and no running sound, the engine giving nothing")?;
    let ok = events(ctx, upper)? == [0.0; 3];
    ctx.check(ok, "the upper engine, not staged, is silent")?;

    ctx.step("the running sound follows the thrust");
    set_throttle(ctx, 0.3)?;
    let low = wait_heard(ctx, engine, "thrust", "the running sound at 30 %", |h| h.playing && h.volume > 0.0)?;
    set_throttle(ctx, 1.0)?;
    let full = wait_heard(ctx, engine, "thrust", "the running sound at full thrust", |h| (h.volume - h.at_full).abs() < 1e-3)?;
    ctx.check(low.volume < full.volume && low.pitch < full.pitch, format!("quieter and lower at 30 % than at full thrust ({low:?}, {full:?})"))?;
    let ok = events(ctx, engine)? == [1.0, 0.0, 0.0];
    ctx.check(ok, "opening the throttle is not another ignition")?;

    ctx.step("the player's volume setting applies, at once");
    let set = eval_numbers(ctx, "var was = GameSettings.SHIP_VOLUME; GameSettings.SHIP_VOLUME = was * 0.1f; new double[] { was }")?;
    let was = set.first().copied().ok_or_else(|| anyhow!("no SHIP_VOLUME"))?;
    let hushed = wait_heard(ctx, engine, "thrust", "the running sound at a tenth of the volume", |h| h.volume < 0.2 * full.volume)?;
    ctx.check(hushed.playing && hushed.volume > 0.0, format!("a tenth of the ship volume ({hushed:?})"))?;
    eval_numbers(ctx, &format!("GameSettings.SHIP_VOLUME = {was}f; new double[] {{ 0 }}"))?;

    ctx.step("a quicksave as it burns; a pause holds the sound and lets it go on");
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    ctx.call("pause", json!({"on": true}))?;
    wait_heard(ctx, engine, "thrust", "silence in the pause", |h| !h.playing)?;
    ctx.call("pause", json!({"on": false}))?;
    let resumed = wait_heard(ctx, engine, "thrust", "the running sound after the pause", |h| h.playing)?;
    ctx.check(resumed.starts == full.starts, format!("it goes on where it was, not from its start ({resumed:?})"))?;

    ctx.step("shut down with the throttle up (ENG-11): a shutdown, not a flameout");
    set_running(ctx, engine, false)?;
    wait_heard(ctx, engine, "shutdown", "the shutdown sound", |h| h.starts > 0.0)?;
    wait_heard(ctx, engine, "thrust", "the running sound to stop", |h| !h.playing)?;
    let ok = events(ctx, engine)? == [1.0, 1.0, 0.0];
    ctx.check(ok, "one ignition, one shutdown, no flameout")?;

    ctx.step("quickload to the burn: the running sound is back, and nothing is heard igniting");
    let epoch = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    wait_status(ctx, "the quicksave's timeline", 60, |s| f(&s["epoch"]) > epoch && s["desired_applied"] == true)?;
    set_throttle(ctx, 1.0)?;
    wait_heard(ctx, engine, "thrust", "the running sound after the quickload", |h| h.playing && h.volume > 0.0)?;
    let after = events(ctx, engine)?;
    ctx.check(after[0] <= 1.0 && after[1] <= 1.0 && after[2] == 0.0, format!("no ignition, shutdown or flameout sound from the jump ({after:?})"))?;

    ctx.step("to burn-out: it flames out, once (ENG-16)");
    let deadline = Instant::now() + Duration::from_secs(60);
    while heard(ctx, engine, "flameout")?.starts == 0.0 {
        if Instant::now() > deadline {
            bail!("no flameout sound: {:?}", events(ctx, engine)?);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(1));
    let burnt = heard(ctx, engine, "thrust")?;
    ctx.check(!burnt.playing, format!("the running sound has stopped ({burnt:?})"))?;
    set_throttle(ctx, 0.0)?;
    std::thread::sleep(Duration::from_millis(500));
    let end = events(ctx, engine)?;
    ctx.check(end == [after[0], after[1], 1.0], format!("one flameout, and shutting the throttle adds nothing ({end:?})"))?;

    ctx.step("the upper engine lights in its turn");
    command_ok(ctx, "stage", "stage", json!({}))?;
    set_throttle(ctx, 1.0)?;
    wait_status(ctx, "the booster gone", 20, |s| f(&s["separations_executed"]) >= 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_heard(ctx, upper, "thrust", "the upper engine's running sound", |h| h.playing && h.volume > 0.0)?;
    let ok = heard(ctx, upper, "ignition")?.starts == 1.0;
    ctx.check(ok, "with one ignition")?;

    ctx.step("revert as it burns: silence on the pad");
    let epoch = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "revert", "revert_to_launch", json!({}))?;
    wait_status(ctx, "the launch's timeline", 60, |s| f(&s["epoch"]) > epoch && s["desired_applied"] == true)?;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 120)?;
    std::thread::sleep(Duration::from_millis(500));
    let ok = sounding(ctx)? == 0;
    ctx.check(ok, "no engine is heard")?;

    ctx.step("another vessel is flown: the engine left burning is heard until it goes on rails");
    let placed = command_ok(ctx, "dev_place", "dev_place", json!({"craft": "slice", "name": "Bystander", "lat": -0.0486, "lon": -74.7244, "alt": 69.0}))?;
    let bystander = f(&placed["vessel"]) as u32;
    wait_vessels(ctx, "the bystander in KSP", 30, |v| vessel(v, bystander).is_ok_and(|x| x["exists"] == true && x["placed"] == true))?;
    switch(ctx, id, "SAS", true)?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_heard(ctx, engine, "thrust", "the running sound", |h| h.playing && h.volume > 0.0)?;
    command_ok(ctx, "switch_to", "switch_to", json!({"vessel": bystander}))?;
    wait_status(ctx, "KSP to fly the bystander", 20, |s| f(&s["server_active"]) as u32 == bystander)?;
    let left = heard(ctx, engine, "thrust")?;
    ctx.check(left.playing && left.starts == 1.0, format!("its running sound goes on through the switch ({left:?})"))?;
    command_ok(ctx, "dev_set_motion", "dev_set_motion", json!({"vessel": id, "px": 800_000.0, "vy": 2_000.0, "translation_only": "true"}))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while sounding(ctx)? > 0 {
        if Instant::now() > deadline {
            bail!("an engine is still heard with its vessel out of range: {}", nova(ctx, "vessels", json!({}))?);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let gone = heard(ctx, engine, "thrust").is_err();
    ctx.check(gone, "out of physics range the vessel is a ghost with no parts, and its sound went with them")?;

    ctx.step("leave the scene with the engine burning: no loop is left behind");
    let epoch = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "revert", "revert_to_launch", json!({}))?;
    wait_status(ctx, "the launch's timeline", 60, |s| f(&s["epoch"]) > epoch && s["desired_applied"] == true)?;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 120)?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_heard(ctx, engine, "thrust", "the running sound", |h| h.playing && h.volume > 0.0)?;
    let ok = sounding(ctx)? > 0;
    ctx.check(ok, "the engine is heard in the scene")?;
    command_ok(ctx, "request_scene", "request_scene", json!({"scene": "SPACECENTER"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    let ok = sounding(ctx)? == 0;
    ctx.check(ok, "and not at the space centre")?;
    finish(ctx, log_from, warnings)
}

/// How many AudioSources anywhere in KSP play a clip of an engine's or a
/// thruster's.
fn sounding(ctx: &mut Ctx) -> Result<usize> {
    let code = "var sets = (System.Collections.IDictionary)typeof(Nova.Client.Sounds).GetField(\"sets\", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Static).GetValue(null); \
        var clips = new HashSet<string>(); foreach (Nova.Client.Sounds.Set s in sets.Values) foreach (var c in s.Thrust.Concat(s.Rcs)) clips.Add(c.Audio.name); \
        new double[] { UnityEngine.Object.FindObjectsOfType<AudioSource>().Count(a => a.isPlaying && a.volume > 0f && a.clip != null && clips.Contains(a.clip.name)) }";
    Ok(eval_numbers(ctx, code)?.first().copied().ok_or_else(|| anyhow!("KSP did not count its AudioSources"))? as usize)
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
    // The craft's own geometry: how far the decoupler's origin is from the
    // root's, as KSP assembled the vessel from its attach nodes.
    let code = format!("var v = FlightGlobals.ActiveVessel; Part d = null; foreach (Part p in v.parts) if (p.persistentId == {decoupler}u) d = p; new double[] {{ (d.transform.position - v.rootPart.transform.position).magnitude }}");
    let rest_gap = crate::nova::eval_numbers(ctx, &code)?.first().copied().ok_or_else(|| anyhow!("KSP did not say where the decoupler is"))?;
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;

    ctx.step("first stage: the booster, for a few seconds");
    let t0 = ignite(ctx, &mut ui, id, ids[5])?;
    drop(ui);
    let s = sample_at(ctx, t0 + 4.0)?;
    ctx.check(f(&s["altitude"]) > 100.0, format!("the vessel has left the pad ({:.0} m up)", f(&s["altitude"])))?;
    set_throttle(ctx, 0.0)?;
    wait_vessels(ctx, "the engine to stop with the throttle", 10, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) == 0.0))?;
    let mass_before = mass_at_rest(ctx, id)?;

    ctx.step("second stage, the game paused: the decoupler; the server splits its world and sends Separate with the result (D19, §5.5)");
    nova(ctx, "track", json!({"on": true}))?;
    // Paused, the server's clock stops (SetPaused, sent before the stage on
    // the same channel): the split and the save below are at one instant.
    ctx.call("pause", json!({"on": true}))?;
    // (The mod's counts are of the whole KSP process: other scenarios may
    // have staged before this one.)
    let earlier = status(ctx)?;
    let split_ut = f(&earlier["ut"]);
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "two vessels, both with server ids and masses, while paused", 20, |v| {
        v["vessels"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["exists"] == true && x["server_mass"].is_number()))
    })?;
    let s = status(ctx)?;
    let one_more = |key: &str| f(&s[key]) == f(&earlier[key]) + 1.0;
    ctx.check(one_more("separations_received") && one_more("separations_executed"), "one Separate directive, carried out by KSP on its packed puppet")?;
    let directives = nova(ctx, "separations", json!({}))?;
    let d = directives.as_array().and_then(|a| a.last()).cloned().ok_or_else(|| anyhow!("no separation recorded"))?;
    ctx.check(d["executed"] == true && d["vessel"] == id && d["kind"] == "separate", "it named the vessel, and the joint was there to break")?;
    let result = d["result"].as_array().cloned().unwrap_or_default();
    let lower_id = result.get(1).map(|r| f(&r["vessel"]) as u32).unwrap_or(0);
    ctx.check(result.len() == 2 && result[0]["vessel"] == id && lower_id != id && lower_id != 0, "its result is two vessels: the root side under its id, and a new one")?;
    ctx.check(result.iter().all(|r| r["ksp_id"] == r["vessel"]), format!("KSP's vessels carry exactly the ids the directive announced ({} and {})", result[0]["ksp_id"], result[1]["ksp_id"]))?;
    ctx.check(f(&result[1]["root_part"]) as u32 == decoupler, "the new vessel's root is the decoupler")?;

    ctx.step("a quicksave at the instant of the split: the server saves the two vessels");
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    let save = read_save(ctx, "quicksave")?;
    ctx.check(save.vessels.len() == 2, "the save holds both vessels")?;
    let (saved_upper, upper_velocity) = saved_kinematics(&save, id)?;
    let (saved_lower, lower_velocity) = saved_kinematics(&save, lower_id)?;
    let saved_gap = dist(saved_upper, saved_lower);
    ctx.check(
        (saved_gap - rest_gap).abs() < 0.01,
        format!("each piece is saved where its parts were in the whole: the new vessel's root {saved_gap:.4} m from the upper stage's, as KSP's assembly has the decoupler ({rest_gap:.4} m)"),
    )?;
    // The decoupler's push (Decoupler.1.toml, ejection_impulse_ns), equal
    // and opposite on the two pieces, parts them at J (1/m1 + 1/m2); the
    // rest of their relative motion is the whole's slow turn across the
    // gap.
    let paused = nova(ctx, "vessels", json!({}))?;
    let (m1, m2) = (f(&vessel(&paused, id)?["server_mass"]), f(&vessel(&paused, lower_id)?["server_mass"]));
    let w = saved_spin(&save, id)?;
    let gap = [0, 1, 2].map(|i| saved_lower[i] - saved_upper[i]);
    let turn = [w[1] * gap[2] - w[2] * gap[1], w[2] * gap[0] - w[0] * gap[2], w[0] * gap[1] - w[1] * gap[0]];
    let parting = dist([0, 1, 2].map(|i| lower_velocity[i] - turn[i]), upper_velocity);
    let expected = TD12_IMPULSE_NS * (1.0 / m1 + 1.0 / m2);
    ctx.check((parting - expected).abs() < 0.01 * expected, format!("they part at {parting:.4} m/s: the TD-12's {TD12_IMPULSE_NS} N s on {m1:.1} and {m2:.1} kg gives {expected:.4} m/s"))?;
    ctx.call("pause", json!({"on": false}))?;
    let after = wait_vessels(ctx, "both placed from the stream once the game runs again", 20, |v| {
        v["vessels"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["exists"] == true && x["server_mass"].is_number() && x["placed"] == true))
    })?;

    ctx.step("neither piece jumps as KSP draws the split (Review Focus 4: the cut flag)");
    std::thread::sleep(Duration::from_secs(2));
    nova(ctx, "track", json!({"on": false}))?;
    let frames_drawn = tracked(ctx, "split")?;
    pieces_drawn_smoothly(ctx, "split", &frames_drawn, id, lower_id, split_ut)?;
    let upper = vessel(&after, id)?.clone();
    let lower = vessel(&after, lower_id)?.clone();
    ctx.check(upper["ksp_object"] == whole["ksp_object"] && upper["ksp_id"] == id && upper["active"] == true, format!("the root side keeps its identity: vessel {id}, the same KSP vessel, still active"))?;
    ctx.check(lower["ksp_id"] == lower_id && lower_id != id, format!("the other side has the id the server minted for it ({lower_id}), in KSP too"))?;
    let (up, low) = (part_ids(&upper), part_ids(&lower));
    ctx.check(up == ids[..4] && low == ids[4..], "parts are conserved: the decoupler and everything below it left, nothing else")?;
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
    let burning = wait_vessels(ctx, "thrust on the upper engine", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) > 0.0))?;
    let v = vessel(&burning, id)?;
    let on_engine = v["parts"].as_array().is_some_and(|a| a.iter().all(|p| (f(&p["drawn_thrust"]) == UPPER_THRUST) == (f(&p["id"]) as u32 == upper_engine)));
    ctx.check(on_engine, format!("the server's {UPPER_THRUST} N is drawn on the upper engine only"))?;
    ctx.check(f(&vessel(&burning, lower_id)?["drawn_thrust"]) == 0.0, "the spent stage has none")?;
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
        let quiet = last.2.elapsed() > Duration::from_secs(4) && s["directives_waiting"] == 0;
        let changed = parts < ids.len() || alive.len() != 1;
        if (quiet && changed) || s["scene"] != "FLIGHT" {
            break v;
        }
        if Instant::now() > deadline {
            bail!("the vessel never broke up; nova vessels: {v}");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let s = status(ctx)?;
    ctx.metric("wreckage_vessels", settled["vessels"].as_array().map_or(0, |a| a.iter().filter(|x| x["exists"] == true).count()));
    ctx.metric("parts_destroyed", s["parts_destroyed"].to_string());

    if status(ctx)?["scene"] == "TRACKSTATION" {
        // The root part went, and nothing that was left could be
        // controlled: the server does not fly wreckage. It ended the flight.
        ctx.step("the vessel's root was destroyed: the server ended the flight at the tracking station");
        ctx.wait(&["scene==TRACKSTATION", "transitioning==false"], 120)?;
        let s = wait_status(ctx, "the tracking station's desired world", 30, |s| s["desired_applied"] == true)?;
        ctx.check(s["server_scene"] == "SceneTrackingStation" && s["server_active"] == 0, "by the server's say, with no vessel active")?;
        let mut ui = topics(ctx, &[(tp::TopicKind::Vessels, 0), (tp::TopicKind::Session, 0)])?;
        ctx.check(ui.session.is_some_and(|x| x.active_vessel == 0 && x.scene == tp::Scene::TrackingStation as i32), "the server's session says so")?;
        ctx.check(!ui.vessels.contains_key(&id) && ui.vessels.values().all(|v| v.kind == tp::VesselKind::Debris as i32 && v.on_rails), format!("vessel {id} is gone; what is left of it ({} piece(s)) is debris on rails", ui.vessels.len()))?;
        let server_ids: Vec<u32> = ui.vessels.keys().copied().collect();
        for v in &server_ids {
            ui.subscribe(tp::TopicKind::VesselStructure, *v)?;
        }
        ui.sync()?;
        let parts: Vec<u32> = server_ids.iter().flat_map(|v| ui.structures.get(v).map(|s| s.parts.iter().map(|p| p.id).collect::<Vec<_>>()).unwrap_or_default()).collect();
        let distinct: BTreeSet<u32> = parts.iter().copied().collect();
        ctx.check(distinct.len() == parts.len() && parts.len() < ids.len() && parts.iter().all(|p| ids.contains(p)), format!("parts were destroyed ({} of {} survive), none is in two vessels and none is new", parts.len(), ids.len()))?;
        let all = nova(ctx, "ksp_vessels", json!({}))?;
        let ksp: BTreeSet<u32> = all["vessels"].as_array().into_iter().flatten().map(|v| f(&v["id"]) as u32).collect();
        ctx.check(ksp == server_ids.iter().copied().collect() && all["vessels"].as_array().is_some_and(|a| a.iter().all(|v| v["ghost"] == true && v["part_objects"] == 0)), format!("KSP holds exactly those, as ghosts under the server's ids: {ksp:?}"))?;
        let notes = nova(ctx, "notices", json!({}))?;
        let last = notes.as_array().and_then(|a| a.last()).and_then(|n| n["text"].as_str()).unwrap_or("").to_string();
        ctx.check(last.contains("was destroyed") && last.contains("flight has ended"), format!("and the player was told why: {last}"))?;
        let dialogs = ctx.call("dialogs", json!({}))?;
        ctx.check(!dialogs.to_string().contains("Flight") || dialogs.as_array().is_some_and(|d| d.iter().all(|x| !x.to_string().contains("Flight Results"))), format!("stock's own end-of-flight dialog did not appear ({dialogs})"))?;
        return finish(ctx, log_from, warnings);
    }

    ctx.step("the root part survived: both sides hold the same wreckage");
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

    ctx.step("and both fly the same vessel: the one the server says");
    let active = check_active(ctx)?;
    ctx.check(active == id && ksp.contains_key(&id), "the launched vessel's root survived, and it is still the one flown")?;
    finish(ctx, log_from, warnings)
}

/// The vessel the server says is flown, once KSP is flying it too.
fn check_active(ctx: &mut Ctx) -> Result<u32> {
    let mut ui = topics(ctx, &[(tp::TopicKind::Session, 0)])?;
    let server = ui.session.as_ref().map_or(0, |x| x.active_vessel);
    if server == 0 {
        ui.subscribe(tp::TopicKind::Vessels, 0)?;
        ui.sync()?;
        ctx.check(ui.vessels.is_empty(), "the server flies no vessel, and that is because it has none")?;
        return Ok(0);
    }
    let v = wait_vessels(ctx, "KSP to fly the vessel the server chose", 20, |v| f(&v["ksp_active"]) as u32 == server && f(&v["server_active"]) as u32 == server)?;
    ctx.check(vessel(&v, server)?["active"] == true, format!("KSP flies vessel {server}, the one the server's session names"))?;
    Ok(server)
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

/// Overload the joint that holds `part` to its parent in the server's
/// physics (DevOverloadJoint) and wait until both sides hold the same
/// pieces, every one placed from the stream.
fn overload(ctx: &mut Ctx, vessel_id: u32, part: u32, what: &str) -> Result<std::collections::BTreeMap<u32, BTreeSet<u32>>> {
    let before = f(&status(ctx)?["separations_received"]);
    command_ok(ctx, "dev_overload_joint", "dev_overload_joint", json!({"vessel": vessel_id, "part": part, "factor": 1e-12}))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        ctx.ksp.check_alive()?;
        std::thread::sleep(Duration::from_millis(300));
        let s = status(ctx)?;
        let v = nova(ctx, "vessels", json!({}))?;
        let (ksp, server) = both_sides(ctx)?;
        let every_ksp_vessel_known = f(&v["ksp_vessel_count"]) as usize == ksp.len();
        let placed = v["vessels"].as_array().is_some_and(|a| a.iter().all(|x| x["exists"] != true || x["placed"] == true));
        if f(&s["separations_received"]) > before && s["directives_waiting"] == 0 && every_ksp_vessel_known && placed && ksp == server {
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
    let flown = check_active(ctx)?;
    ctx.check(flown == id, "the root side of the separation is still the vessel flown")?;

    ctx.step("stock's vessel switch (the [ and ] keys, the map view) is a request, which the server grants");
    let before = status(ctx)?;
    let switched = nova(ctx, "stock_switch", json!({"vessel": lower_id}))?;
    ctx.check(switched == false, "FlightGlobals.SetActiveVessel did not switch by itself")?;
    let s = wait_status(ctx, "the server's answer to the switch", 20, |s| s["commands"]["switch_to"]["done"] == true)?;
    ctx.check(s["commands"]["switch_to"]["ok"] == true, "it became a SwitchTo command, and the server granted it")?;
    let flown = check_active(ctx)?;
    ctx.check(flown == lower_id, "KSP then followed the server to the booster")?;
    let s = status(ctx)?;
    ctx.check(f(&s["active_directives"]) == f(&before["active_directives"]) + 1.0 && f(&s["reconcile"]["count"]) == f(&before["reconcile"]["count"]), "told by one SetActiveVessel directive; no desired world was restated")?;

    ctx.step("stock's own choice of the next vessel does nothing");
    // What stock runs half a second after an active vessel's root is
    // destroyed: it would take the nearest controllable vessel, the probe.
    let asked = f(&s["commands"]["switch_to"]["id"]);
    nova(ctx, "stock_attempt_switch", json!({}))?;
    std::thread::sleep(Duration::from_millis(500));
    let s = status(ctx)?;
    let flown = check_active(ctx)?;
    ctx.check(f(&s["commands"]["switch_to"]["id"]) == asked && flown == lower_id, "KSP stays on the server's vessel, and asked for nothing")?;

    ctx.step("a switch the server refuses leaves KSP where it is; and back, through stock's forced switch");
    let refused = command(ctx, "switch_to", "switch_to", json!({"vessel": 999_999}))?;
    let flown = check_active(ctx)?;
    ctx.check(refused["status"] == "StatusUnknownTarget" && flown == lower_id, "no such vessel: refused, nothing changed")?;
    let switched = nova(ctx, "stock_switch", json!({"vessel": id, "force": "true"}))?;
    ctx.check(switched == false, "FlightGlobals.ForceSetActiveVessel did not switch by itself either")?;
    wait_status(ctx, "the server's answer to the switch back", 20, |s| s["commands"]["switch_to"]["done"] == true && s["commands"]["switch_to"]["ok"] == true)?;
    let flown = check_active(ctx)?;
    ctx.check(flown == id, "the probe is flown again")?;
    ctx.wait(&["flight_ready==true"], 60)?;

    ctx.step("up on the upper engine, pitching on the wheel: the joints carry bending, not pure compression");
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "thrust on the upper engine", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) > 0.0))?;
    let lit = f(&status(ctx)?["ut"]);
    until_ut(ctx, lit + 2.0)?;
    nova(ctx, "input", json!({"pitch": 1.0}))?;
    until_ut(ctx, lit + 2.5)?;

    ctx.step("a joint overloaded in flight (DevOverloadJoint): the server breaks it, and KSP shows two vessels (VES-1, D34)");
    nova(ctx, "track", json!({"on": true}))?;
    let whole = status(ctx)?;
    let broke_at = f(&whole["ut"]);
    let pieces = overload(ctx, id, ids[2], "after the tank's joint to the battery")?;
    nova(ctx, "input", json!({"clear": true}))?;
    ctx.check(pieces.len() == 3 && pieces[&id] == set(&ids[..2]) && pieces[&lower_id] == set(&ids[4..]), "the vessel flown is its probe core and battery, under the same id; the booster on the pad is untouched")?;
    let new_piece = pieces.iter().find(|(k, _)| **k != id && **k != lower_id).map(|(k, v)| (*k, v.clone())).ok_or_else(|| anyhow!("no new piece"))?;
    ctx.check(new_piece.1 == set(&ids[2..4]) && new_piece.0 > lower_id, format!("the tank and engine below the joint are a new vessel with a new id ({})", new_piece.0))?;
    let v = nova(ctx, "vessels", json!({}))?;
    for x in v["vessels"].as_array().into_iter().flatten().filter(|x| x["exists"] == true) {
        ctx.check(x["ksp_id"] == x["id"], format!("vessel {}: KSP's id is the server's", x["id"]))?;
    }
    let s = status(ctx)?;
    ctx.check(f(&s["separations_received"]) == f(&whole["separations_received"]) + 1.0 && s["parts_destroyed"] == whole["parts_destroyed"], "the break came as a Separate the client carried out; nothing was destroyed")?;
    std::thread::sleep(Duration::from_secs(2));
    nova(ctx, "track", json!({"on": false}))?;
    let frames_drawn = tracked(ctx, "break")?;
    pieces_drawn_smoothly(ctx, "break", &frames_drawn, id, new_piece.0, broke_at)?;
    let flown = check_active(ctx)?;
    ctx.check(flown == id, "the probe core is still the vessel flown: its root never went")?;

    ctx.step("the stress gauges: the server's loads reach KSP on every joint of the vessel flown (VES-2)");
    let ui = topics(ctx, &[(tp::TopicKind::VesselStress, id)])?;
    ctx.check(ui.stress.contains_key(&id), "VESSEL_STRESS is served for the vessel flown")?;

    // The refused switch is logged by the mod as a warning; it is the one expected.
    finish(ctx, log_from, warnings + 1.0)
}

// ---- Definitions and what KSP has --------------------------------------------

/// The attach nodes the mod reported to the server, by part name: every
/// part's, or only those of the parts the server simulates.
fn reported_nodes(ctx: &mut Ctx, all: bool) -> Result<BTreeMap<String, NodeSet>> {
    let mut simulated: BTreeSet<String> =
        status(ctx)?["simulated_parts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    // Nova's own parts' nodes are their shapes': nothing is extracted for them.
    for own in own_parts(ctx)? {
        simulated.remove(&own);
    }
    let parts = nova(ctx, "reported_parts", json!({}))?;
    let node = |n: &Value| -> Result<AttachNode> {
        let kind = match n["kind"].as_str() {
            Some("stack") => NodeKind::Stack,
            Some("dock") => NodeKind::Dock,
            Some("surface") => NodeKind::Surface,
            other => bail!("an attach node of kind {other:?}"),
        };
        let id = if kind == NodeKind::Surface { nova_server::defs::SURFACE_NODE_ID } else { n["id"].as_str().unwrap_or("") };
        Ok(nova_server::defs::attach_node(id, kind, vec3(&n["position"]), vec3(&n["orientation"]), n["size"].as_i64().unwrap_or(0) as i32))
    };
    let list = |nodes: &Value| nodes.as_array().into_iter().flatten().map(&node).collect::<Result<Vec<_>>>();
    let mut sets = BTreeMap::new();
    for part in parts.as_array().into_iter().flatten() {
        let name = part["name"].as_str().unwrap_or("").to_string();
        if !all && !simulated.contains(&name) {
            continue;
        }
        let mut set = NodeSet { nodes: list(&part["nodes"])?, surface: None, variants: BTreeMap::new(), bounds: None };
        if !part["surface"].is_null() {
            set.surface = Some(node(&part["surface"])?);
        }
        for variant in part["variants"].as_array().into_iter().flatten() {
            // A variant reported only for its bounding box says nothing here:
            // nothing extracted carries bounds.
            let nodes = list(&variant["nodes"])?;
            if nodes != set.nodes {
                set.variants.insert(variant["name"].as_str().unwrap_or("").to_string(), nodes);
            }
        }
        sets.insert(name, set);
    }
    Ok(sets)
}

/// The mod's mesh reports (the `part_meshes` hook), by part and state
/// (`ShapeStateFixed`, ...), decoded.
fn reported_meshes(ctx: &mut Ctx) -> Result<BTreeMap<(String, String), cp::PartMeshes>> {
    let reports = nova(ctx, "part_meshes", json!({}))?;
    let mut out = BTreeMap::new();
    for r in reports.as_array().into_iter().flatten() {
        let bytes = base64(r["proto"].as_str().unwrap_or_default())?;
        let pm = cp::PartMeshes::decode(bytes.as_slice()).context("a mesh report does not decode")?;
        out.insert((r["name"].as_str().unwrap_or_default().to_string(), r["state"].as_str().unwrap_or_default().to_string()), pm);
    }
    Ok(out)
}

/// Standard base64, padded (C#'s `Convert.ToBase64String`).
pub(crate) fn base64(text: &str) -> Result<Vec<u8>> {
    let value = |c: u8| -> Result<u32> {
        Ok(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => bail!("{:?} is not base64", c as char),
        } as u32)
    };
    let bytes = text.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= value(c)? << (18 - 6 * i);
        }
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    Ok(out)
}

/// AERO-2: what KSP reports of each of the slice's parts' meshes (`FIXED`)
/// is what the server assembles from the part's `PART` config with no
/// KSP (`meshes::assemble_from_config` on the clone's GameData): the same
/// placements by kind, file, object and component (a mesh KSP sends as
/// triangles: the same triangles, to 1e-4 m), each placed by the same map
/// (to 1e-5), and FAR's choice of either giving the same vertices (to
/// 1e-4 m). Then the server's catalogue holds KSP's shape for each.
fn check_mesh_assembly(ctx: &mut Ctx) -> Result<()> {
    use nova_server::meshes::{self, MeshLibrary, MeshSource, Placement, Resolved};
    let reports = reported_meshes(ctx)?;
    let gamedata = ctx.ksp.ksp_dir.join("GameData");
    let files = ksp_cfg::read_gamedata(&gamedata).context("reading the clone's GameData")?;
    let mut library = MeshLibrary::new(Some(&gamedata));
    let (mut worst_matrix, mut worst_triangles, mut worst_shape) = (0.0f64, 0.0f64, 0.0f64);
    let vertex_gap = |a: &[[f64; 3]], b: &[[f64; 3]]| -> f64 {
        if a.len() != b.len() {
            return f64::INFINITY;
        }
        a.iter().zip(b).flat_map(|(p, q)| (0..3).map(move |i| (p[i] - q[i]).abs())).fold(0.0, f64::max)
    };
    for (part, _) in CRAFT {
        let pm = reports.get(&(part.to_string(), "ShapeStateFixed".to_string())).ok_or_else(|| anyhow!("the mod reported no FIXED meshes for {part}"))?;
        let (_, ksp) = meshes::from_proto(pm).map_err(|e| anyhow!("the mod's report of {part}'s meshes is not sound: {e}"))?;
        let (file, node) = files
            .iter()
            .find_map(|f| f.parsed.root.nodes_named("PART").find(|n| n.get("name").is_some_and(|n| n.replace('_', ".") == *part)).map(|n| (f, n)))
            .ok_or_else(|| anyhow!("no PART config for {part} in the clone's GameData"))?;
        let dir = file.path.rsplit_once('/').map_or("", |(dir, _)| dir).to_string();
        let dir_models = library.models_in(&dir);
        // The slice has no parachute: no canopy to leave out.
        let (config, warnings) = meshes::assemble_from_config(node, &dir, &dir_models, &mut library, None);
        ctx.check(warnings.is_empty(), format!("{part}: the server assembles its config with no warning ({warnings:?})"))?;
        let describe = |p: &Placement| match &p.source {
            MeshSource::File { model, path, component } => format!("{:?} {model} {path:?} #{component} ({})", p.kind, p.object),
            MeshSource::Triangles(t) => format!("{:?} triangles ×{} ({})", p.kind, t.triangles.len(), p.object),
        };
        // Pair each of KSP's placements with the config's.
        let mut unpaired: Vec<&Placement> = config.iter().collect();
        let (mut from_ksp, mut from_config): (Vec<Resolved>, Vec<Resolved>) = (Vec::new(), Vec::new());
        for k in &ksp {
            let at = unpaired.iter().position(|c| {
                c.kind == k.kind
                    && match (&k.source, &c.source) {
                        (MeshSource::File { .. }, _) => k.source == c.source,
                        // A mesh with no file in KSP: the config's mesh on the object of that name.
                        (MeshSource::Triangles(_), _) => c.object == k.object,
                    }
            });
            let Some(at) = at else {
                bail!(
                    "{part}: KSP reports {}, which the server's assembly does not have; the server has {:?}",
                    describe(k),
                    config.iter().map(describe).collect::<Vec<_>>()
                );
            };
            let c = unpaired.remove(at);
            if k.layer != c.layer || k.trigger != c.trigger {
                bail!("{part}: {} is on layer {} (trigger {}) in KSP and layer {} (trigger {}) in the server's assembly", describe(k), k.layer, k.trigger, c.layer, c.trigger);
            }
            let rk = library.resolve(k).map_err(|e| anyhow!("{part}: KSP's {}: {e}", describe(k)))?;
            let rc = library.resolve(c).map_err(|e| anyhow!("{part}: the server's {}: {e}", describe(c)))?;
            match &k.source {
                MeshSource::File { .. } => {
                    let gap = (0..3).flat_map(|r| (0..4).map(move |col| (r, col))).map(|(r, col)| (k.to_part.m[r][col] - c.to_part.m[r][col]).abs()).fold(0.0, f64::max);
                    worst_matrix = worst_matrix.max(gap);
                    if gap > 1e-5 {
                        bail!("{part}: {} is placed by {:?} in KSP and {:?} by the server", describe(k), k.to_part.m, c.to_part.m);
                    }
                }
                MeshSource::Triangles(_) => {
                    let gap = vertex_gap(&rk.shape.vertices, &rc.shape.vertices);
                    worst_triangles = worst_triangles.max(gap);
                    if gap > 1e-4 {
                        bail!("{part}: KSP's triangles of {} are not the file's as the server places them (worst {gap} m)", describe(k));
                    }
                }
            }
            from_ksp.push(rk);
            from_config.push(rc);
        }
        if !unpaired.is_empty() {
            bail!("{part}: the server's assembly has {:?}, which KSP does not report", unpaired.iter().map(|p| describe(p)).collect::<Vec<_>>());
        }
        // What the mod answers SendMeshes with: every mesh as triangles,
        // the file's own as the server places them (a sphere or capsule
        // collider, which KSP has no triangles for, empty).
        let answer = nova(ctx, "part_meshes_answer", json!({"part": part}))?;
        let answered: Vec<cp::PartMeshes> = answer.as_array().into_iter().flatten().map(|a| Ok(cp::PartMeshes::decode(base64(a.as_str().unwrap_or_default())?.as_slice())?)).collect::<Result<_>>()?;
        let answered = answered.iter().find(|a| a.state == cp::ShapeState::Fixed as i32).ok_or_else(|| anyhow!("{part}: no answer for FIXED"))?;
        let (_, given) = meshes::from_proto(answered).map_err(|e| anyhow!("{part}: the mod's answer is not sound: {e}"))?;
        ctx.check(given.len() == ksp.len(), format!("{part}: the mod answers SendMeshes with the whole report again ({} placements)", given.len()))?;
        for (g, k) in given.iter().zip(&ksp) {
            let MeshSource::Triangles(t) = &g.source else { bail!("{part}: {} was answered as a file reference", describe(g)) };
            if t.is_empty() && matches!(k.kind, meshes::MeshKind::SphereCollider | meshes::MeshKind::CapsuleCollider) {
                continue;
            }
            let file = library.resolve(k).map_err(|e| anyhow!("{part}: {e}"))?;
            let mine = meshes::resolve_given(g).map_err(|e| anyhow!("{part}: {e}"))?;
            let gap = vertex_gap(&mine.shape.vertices, &file.shape.vertices);
            worst_triangles = worst_triangles.max(gap);
            if gap > 1e-4 || mine.shape.triangles != file.shape.triangles {
                bail!("{part}: the mod's triangles for {} are not the file's as the server places them (worst {gap} m)", describe(k));
            }
        }

        let a = meshes::choose(&from_ksp).map_err(|e| anyhow!("{part}: {e}"))?;
        let b = meshes::choose(&from_config).map_err(|e| anyhow!("{part}: {e}"))?;
        let gap = vertex_gap(&a.vertices, &b.vertices);
        worst_shape = worst_shape.max(gap);
        ctx.check(!a.is_empty() && gap <= 1e-4, format!("{part}: {} placements alike (layers and triggers too); FAR's choice gives {} triangles either way, vertices within {gap:.2e} m", ksp.len(), a.triangles.len()))?;
    }
    ctx.step(format!("  worst: matrix entry {worst_matrix:.2e}, triangles sent or answered {worst_triangles:.2e} m, chosen shape {worst_shape:.2e} m"));

    let shapes = crate::nova_debug::inspect(ctx, "shapes", 0)?;
    for (part, _) in CRAFT {
        let line = shapes.split(&format!("{part} (")).nth(1).and_then(|rest| rest.lines().nth(1)).unwrap_or_default();
        let triangles: usize = line.split(", ").find_map(|w| w.strip_suffix(" triangles")).and_then(|n| n.parse().ok()).unwrap_or(0);
        ctx.check(line.trim_start().starts_with("Fixed: from KSP") && triangles > 0, format!("the server's catalogue holds KSP's shape for {part} ({})", line.trim()))?;
    }
    Ok(())
}

/// The extracted attach nodes checked in for servers that run with no KSP.
fn checked_in_nodes() -> Result<BTreeMap<String, NodeSet>> {
    let file = nova_server::defs::SourceFile {
        path: "server/nova-server/fixtures/extracted/attach-nodes.toml".into(),
        text: include_str!("../../../server/nova-server/fixtures/extracted/attach-nodes.toml").into(),
    };
    let read = nova_server::defs::read(&[file]);
    if !read.problems.is_empty() {
        bail!("the checked-in attach nodes do not read: {:?}", read.problems);
    }
    Ok(read.attach_nodes)
}

/// Write out the attach nodes KSP compiled: `just extract-attach-nodes`.
fn extract_nodes(ctx: &mut Ctx) -> Result<()> {
    let out = std::env::var("NOVA_EXTRACT_OUT").context("set NOVA_EXTRACT_OUT to the file to write")?;
    let all = std::env::var("NOVA_EXTRACT_PARTS").is_ok_and(|v| v == "all");
    ready(ctx)?;
    let sets = reported_nodes(ctx, all)?;
    ctx.check(!sets.is_empty(), format!("KSP reported attach nodes for {} part(s)", sets.len()))?;
    let version = ctx.call("info", json!({}))?["ksp_version"].as_str().unwrap_or("1.12.5").to_string();
    let header = format!(
        "Attach nodes as KSP {version} compiled them, by part: what a connected KSP reports to\nnova-server at start, written out for servers that run with no KSP.\n\nGENERATED by `just extract-attach-nodes`. Do not edit: run that again.\nThe format is documented in server/nova-server/src/defs.rs."
    );
    let text = nova_server::defs::write_attach_nodes(&header, &sets);
    // What was written must be what the server will read.
    let back = nova_server::defs::read(&[nova_server::defs::SourceFile { path: out.clone(), text: text.clone() }]);
    ctx.check(back.problems.is_empty() && back.attach_nodes == sets, "the file reads back as exactly the nodes KSP reported")?;
    std::fs::write(&out, &text).with_context(|| format!("writing {out}"))?;
    let (nodes, variants): (usize, usize) = sets.values().fold((0, 0), |(n, v), s| (n + s.nodes.len(), v + s.variants.len()));
    ctx.step(format!("  wrote {out}: {} parts, {nodes} nodes, {variants} variant node sets, {} bytes", sets.len(), text.len()));
    Ok(())
}

/// The name of the part the extra definition is for, and its file.
const MISSING_PART: &str = "novaHarnessNoSuchPart";
const MISSING_FILE: &str = "Parts/noSuchPart.toml";

fn missing_part(ctx: &mut Ctx) -> Result<()> {
    let s = ready(ctx)?;
    ctx.check(s["state"] == "Up" && s["active"] == true && s["install_accepted"] == true, "a definition for a part KSP does not have refuses nothing: Nova is in charge")?;
    let warnings: Vec<String> = s["install_warnings"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    ctx.step(format!("  warnings: {warnings:?}"));
    ctx.check(warnings.len() == 1, "the server answered the report with exactly one warning")?;
    ctx.check(warnings[0].contains(&format!("{MISSING_PART:?}")) && warnings[0].contains(MISSING_FILE) && warnings[0].contains("which KSP did not load"), "it names the part and the definition file, and says KSP did not load it")?;
    ctx.check(s["install_problems"] == json!([]), "and it is not a problem")?;
    ctx.check(s["warnings"] == 1 && s["errors"] == 0, "the mod logged it as a warning, once, and no error")?;
    let simulated = s["simulated_parts"].as_array().map_or(0, Vec::len);
    // The install's own definitions (the parts `NOVA_PARTS` keeps, and
    // Nova's), without the extra one.
    let defined = defined_parts(&ctx.ksp.ksp_dir.join("GameData/Nova/Data/Parts"))?.into_values().collect::<BTreeSet<_>>().len();
    ctx.check(simulated == defined && !s["simulated_parts"].as_array().is_some_and(|a| a.iter().any(|p| p == MISSING_PART)), "the parts the install has definitions for, which KSP does have, are simulated; the missing one is not")?;
    let from = server_log_start(ctx)?;
    let problems = server_log_problems(ctx, from)?;
    for p in &problems {
        println!("    server log: {p}");
    }
    ctx.check(
        problems.len() == 1 && problems[0].contains("\"WARN\"") && problems[0].contains(MISSING_PART) && problems[0].contains(MISSING_FILE),
        "the server's log has that one warning, naming the part and the file, and nothing else at WARN or ERROR",
    )?;
    let dialogs = ctx.call("dialogs", json!({}))?;
    ctx.check(dialogs.as_array().is_some_and(|a| !a.iter().any(|d| d == "Nova")), "the player is not stopped by a dialog")?;

    ctx.step("the game goes on: the craft launches and flies");
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let id = to_pad(ctx)?;
    let vessels = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&vessels, id)?.clone();
    check_stock_off(ctx, &v)?;
    check_mass(ctx, &v, wet_mass(), "on the pad")?;
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    ignite(ctx, &mut ui, id, part_ids(&v)[5])?;
    let up = wait_vessels(ctx, "lift-off", 30, |v| vessel(v, id).is_ok_and(|x| f(&x["altitude"]) > 120.0))?;
    ctx.check(f(&vessel(&up, id)?["drawn_thrust"]) == BOOSTER_THRUST, "under the server's thrust")?;
    finish(ctx, log_from, 1.0)
}

// ---- The whole of stock, with every definition Nova ships ---------------------

/// The parts named by the definition files under `dir`, by file (relative
/// to `dir`). Read here line by line, not with the server's reader, so that
/// what the server says it took over is checked against the files.
fn defined_parts(dir: &std::path::Path) -> Result<BTreeMap<String, String>> {
    let mut parts = BTreeMap::new();
    for path in files_under(dir) {
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let name = text.lines().find_map(|l| l.strip_prefix("part = \"").and_then(|r| r.split('"').next()));
        if let Some(name) = name {
            parts.insert(path.strip_prefix(dir).unwrap_or(&path).to_string_lossy().into_owned(), name.to_string());
        }
    }
    Ok(parts)
}

/// Nova's own parts, as the install's definitions name them
/// (GameData/Nova/Data/Parts/Nova). Their PART configs are installed with
/// the mod, so every test install loads them; their attach nodes are their
/// shapes', not KSP's.
fn own_parts(ctx: &Ctx) -> Result<BTreeSet<String>> {
    Ok(defined_parts(&ctx.ksp.ksp_dir.join("GameData/Nova/Data/Parts/Nova"))?.into_values().collect())
}

fn full_install(ctx: &mut Ctx) -> Result<()> {
    let s = ready(ctx)?;
    ctx.check(s["state"] == "Up" && s["active"] == true && s["install_accepted"] == true && s["install_problems"] == json!([]), "Nova is in charge: the server read every definition it ships and took KSP's report, with no problem")?;
    let data = ctx.ksp.ksp_dir.join("GameData/Nova/Data/Parts");
    let stock: BTreeSet<String> = defined_parts(&data.join("Stock"))?.into_values().collect();
    // Nova's own parts: their PART configs are installed with the mod
    // (GameData/Nova/Parts), so KSP loads them and nothing warns.
    let own: BTreeSet<String> = defined_parts(&data.join("Nova"))?.into_values().collect();
    let own_shapes: BTreeSet<String> = defined_parts(&data.join("Nova"))?
        .into_iter()
        .filter(|(file, _)| {
            std::fs::read_to_string(data.join("Nova").join(file))
                .map(|s| s.contains("[shape]"))
                .unwrap_or(false)
        })
        .map(|(_, part)| part)
        .collect();
    let elsewhere: BTreeMap<String, String> = defined_parts(&data)?.into_iter().filter(|(file, _)| !file.starts_with("Stock/") && !file.starts_with("Nova/")).collect();
    ctx.check(stock.len() > CRAFT.len() && !own.is_empty(), format!("the install has Nova's definitions for {} stock parts, {} of Nova's own and {} others", stock.len(), own.len(), elsewhere.len()))?;

    let simulated: BTreeSet<String> = s["simulated_parts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let defined: BTreeSet<String> = stock.union(&own).cloned().collect();
    let not_taken: Vec<&String> = defined.difference(&simulated).collect();
    let undefined: Vec<&String> = simulated.difference(&defined).collect();
    ctx.check(not_taken.is_empty() && undefined.is_empty(), format!("the server simulates exactly the {} stock parts and the {} of Nova's own that have a definition (defined and not simulated: {not_taken:?}; simulated with no definition: {undefined:?})", stock.len(), own.len()))?;

    let warnings: Vec<String> = s["install_warnings"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
    let unexplained: Vec<&String> = warnings
        .iter()
        .filter(|w| !elsewhere.iter().any(|(file, part)| w.contains(&format!("Parts/{file}")) && w.contains(&format!("{part:?}")) && w.contains("which KSP did not load")))
        .collect();
    ctx.check(unexplained.is_empty() && warnings.len() == elsewhere.len(), format!("the server's {} warnings are one for each definition of a part this install does not have, and nothing else ({unexplained:?})", warnings.len()))?;
    ctx.check(f(&s["warnings"]) == warnings.len() as f64 && s["errors"] == 0, "the mod logged each as a warning, once, and no error")?;
    let from = server_log_start(ctx)?;
    let problems = server_log_problems(ctx, from)?;
    let other: Vec<&String> = problems.iter().filter(|p| !(p.contains("\"WARN\"") && p.contains("which KSP did not load"))).collect();
    for p in &other {
        println!("    server log: {p}");
    }
    ctx.check(other.is_empty() && problems.len() == warnings.len(), "the server's log has those warnings and nothing else at WARN or ERROR")?;
    let about_own: Vec<&String> = problems.iter().filter(|p| own.iter().any(|part| p.contains(part.as_str()))).collect();
    ctx.check(about_own.is_empty(), format!("none of them is about a part of Nova's own ({about_own:?})"))?;

    ctx.step("each stock part taken over has its meshes reported (AERO-2)");
    let meshes = reported_meshes(ctx)?;
    let unreported: Vec<&String> = stock.iter().filter(|p| !meshes.keys().any(|(name, _)| name == *p)).collect();
    ctx.check(unreported.is_empty(), format!("the mod reported the mesh assembly of every one of the {} stock parts ({} part states; none for {unreported:?})", stock.len(), meshes.len()))?;
    let unsound: Vec<String> = meshes
        .iter()
        .filter_map(|((name, state), pm)| nova_server::meshes::from_proto(pm).err().map(|e| format!("{name} {state}: {e}")))
        .collect();
    ctx.check(unsound.is_empty(), format!("every report is sound and within the limits ({unsound:?})"))?;
    // A part that deploys: its two ends are not the same pose.
    let mut deployable = 0;
    let mut still = Vec::new();
    for ((name, state), folded) in &meshes {
        if state != "ShapeStateFolded" {
            continue;
        }
        deployable += 1;
        let Some(extended) = meshes.get(&(name.clone(), "ShapeStateExtended".to_string())) else {
            still.push(format!("{name}: no EXTENDED"));
            continue;
        };
        let differs = folded.meshes.len() != extended.meshes.len()
            || folded.meshes.iter().zip(&extended.meshes).any(|(a, b)| a.to_part.iter().zip(&b.to_part).any(|(x, y)| (x - y).abs() > 1e-6) || a.triangles != b.triangles);
        if !differs {
            still.push(name.clone());
        }
    }
    ctx.check(deployable > 0 && still.is_empty(), format!("each of the {deployable} parts that deploy is reported in two different poses ({still:?})"))?;

    ctx.step("the prefabs of the parts taken over, and of Nova's own");
    let prefabs = nova(ctx, "prefabs", json!({}))?;
    let prefabs = prefabs.as_array().cloned().unwrap_or_default();
    let unclean: Vec<String> = prefabs
        .iter()
        .filter(|p| {
            let modules = if p["name"].as_str().is_some_and(|n| own_shapes.contains(n)) { json!(["NovaPartModule", "NovaShapeModule"]) } else { json!(["NovaPartModule"]) };
            p["loaded"] != true || p["modules"] != modules || p["resources"] != 0 || p["staging_icon"] != ""
        })
        .map(|p| format!("{}: modules {} resources {}", p["name"], p["modules"], p["resources"]))
        .collect();
    ctx.check(prefabs.len() == defined.len() && unclean.is_empty(), format!("each of the {} has the Nova module and nothing else (procedural parts: and their shape module): no stock module, no stock resource, no staging icon ({unclean:?})", prefabs.len()))?;
    let dialogs = ctx.call("dialogs", json!({}))?;
    ctx.check(dialogs.as_array().is_some_and(|a| !a.iter().any(|d| d == "Nova")), "the player is not stopped by a dialog")?;

    ctx.step("the game goes on: the craft launches and flies");
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let id = to_pad(ctx)?;
    let vessels = nova(ctx, "vessels", json!({}))?;
    let v = vessel(&vessels, id)?.clone();
    check_stock_off(ctx, &v)?;
    check_mass(ctx, &v, wet_mass(), "on the pad")?;
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    ignite(ctx, &mut ui, id, part_ids(&v)[5])?;
    let up = wait_vessels(ctx, "lift-off", 30, |v| vessel(v, id).is_ok_and(|x| f(&x["altitude"]) > 120.0))?;
    ctx.check(f(&vessel(&up, id)?["drawn_thrust"]) == BOOSTER_THRUST, "under the server's thrust")?;
    finish(ctx, log_from, warnings.len() as f64)
}

// ---- The link failing ---------------------------------------------------------

/// The errors the driver captured since `since`, first lines only.
/// [`launch`] on an attached server, and KSP's log as that server wrote it.
fn attached_launch(ctx: &mut Ctx) -> Result<()> {
    launch(ctx)?;
    let s = status(ctx)?;
    let server_log = PathBuf::from(s["server_log"].as_str().ok_or_else(|| anyhow!("no server log path"))?);
    let path = server_log.with_file_name("ksp.log");
    let text = std::fs::read_to_string(&path).with_context(|| format!("KSP's log did not reach the server: {}", path.display()))?;
    ctx.check(text.contains(&format!("attaching to nova-server at {}", s["control"].as_str().unwrap_or("?"))), "KSP's log, streamed to the server, says the mod attached")?;
    ctx.check(text.contains("connected to nova-server"), "and that it connected")?;
    ctx.check(text.lines().any(|l| l.contains("[HighLogic]: =") && l.contains("Scene Change")), "and has stock's own lines")
}

fn logged_errors(ctx: &mut Ctx, since: &Value) -> Result<Vec<String>> {
    let log = ctx.call("log", json!({"since": since, "limit": 100}))?;
    Ok(log["entries"].as_array().map(|a| a.iter().map(|e| e["message"].as_str().unwrap_or("").lines().next().unwrap_or("").to_string()).collect()).unwrap_or_default())
}

fn no_server(ctx: &mut Ctx) -> Result<()> {
    let s = wait_status_any(ctx, "the mod to give up on the server", 60, |s| s["state"] != "Starting")?;
    ctx.check(s["state"] == "Failed" && s["active"] == false, "with no server to start, the link is failed and Nova is not in charge")?;
    let why = s["failure"].as_str().unwrap_or("").to_string();
    ctx.step(format!("  failure: {why}"));
    // Attached (attach/unreachable), nothing listens at the address,
    // or the setting is wrong (attach/bad-setting).
    match (s["attach"].as_str(), s["attach_setting"] == true) {
        (Some(control), _) => ctx.check(why.contains(&format!("could not reach nova-server at {control}")), "the failure names the address the mod could not reach")?,
        (None, true) => ctx.check(why.contains("environment NOVA_SERVER_ATTACH") && why.contains("is not <host>:<port>"), "the failure names the attach setting and what is wrong with it, and no server was started")?,
        (None, false) => ctx.check(why.contains("nova-server is not installed at"), "the failure says what is wrong")?,
    }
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
    ctx.check(errors.len() == 1 && errors[0].starts_with("[Nova] nova-server is not available:"), format!("and it is logged once (the driver's log hook): {errors:?}"))?;
    ctx.check(s["simulated_parts"] == json!([]), "stock parts keep their stock modules: the game is plain stock")?;

    ctx.step("stock still works: a stock save is written");
    ctx.call("new_game", json!({"name": "nova-harness-stock", "mode": "SANDBOX"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    ctx.check(ctx.ksp.ksp_dir.join("saves/nova-harness-stock/persistent.sfs").exists(), "KSP's own save path is untouched when Nova is not in charge")?;
    Ok(())
}

/// The mod refuses to run for whose ground this is: `why` in what it says is
/// wrong, `fix` in what it says to do, the server left with no game.
fn ground_refused(ctx: &mut Ctx, why: &[&str], fix: &[&str]) -> Result<()> {
    let s = wait_status_any(ctx, "the mod to refuse", 60, |s| s["state"] == "Failed")?;
    ctx.check(s["active"] == false && s["install_accepted"] == false && s["install_refused"] == true, "Nova refuses to run, and is not in charge")?;
    for (field, says) in [("failure", why), ("failure_fix", fix)] {
        let text = s[field].as_str().unwrap_or("").to_string();
        ctx.step(format!("  {field}: {text}"));
        for part in says {
            ctx.check(text.contains(part), format!("the {field} says {part:?}"))?;
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while nova(ctx, "failure_dialog", json!({}))? != true {
        if Instant::now() > deadline {
            bail!("no dialog was shown");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let errors = logged_errors(ctx, &json!(0))?;
    ctx.check(errors.iter().filter(|e| e.starts_with("[Nova] Nova cannot run on this install:")).count() == 1, format!("the player is shown a dialog, and it is logged once: {errors:?}"))?;

    ctx.step("a game all the same is stock's, on stock's ground");
    ctx.call("new_game", json!({"name": "nova-harness-stock", "mode": "SANDBOX"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    let s = status(ctx)?;
    ctx.check(s["epoch"] == 0 && s["simulated_parts"] == json!([]), "the server has started no game, and stock's parts keep their modules")?;
    let planet = nova(ctx, "planet", json!({}))?;
    ctx.check(planet.get("body").is_none_or(Value::is_null), "none of Nova's ground is drawn")
}

fn no_terrain(ctx: &mut Ctx) -> Result<()> {
    ground_refused(ctx, &["terrain library", "missing"], &["Install", "NOVA_TERRAIN=ksp", "stock's ground"])
}

fn other_ground(ctx: &mut Ctx) -> Result<()> {
    ground_refused(ctx, &["NOVA_TERRAIN is not set", "--terrain ksp"], &["NOVA_TERRAIN=ksp", "--terrain ksp", "without"])
}

/// The files of the server's saves directory that hold exactly `bytes`.
fn saves_holding(saves: &Path, bytes: &[u8]) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(saves)? {
        let entry = entry?;
        if std::fs::read(entry.path()).is_ok_and(|b| b == bytes) {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    Ok(names)
}

/// The server's saves directory of an install this harness made, and of no
/// other: what is in another's is somebody's games.
fn harness_saves(ksp_dir: &Path) -> Result<PathBuf> {
    if !ksp_dir.join(crate::clone::MARKER).is_file() {
        bail!("{} is not an install the harness made: this scenario puts damaged saves in the place of its games", ksp_dir.display());
    }
    let saves = ksp_dir.join("NovaData/saves");
    std::fs::create_dir_all(&saves)?;
    Ok(saves)
}

/// Move what is at `path`, if anything is, to a free name beside it.
fn keep_aside(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let to = (1..).map(|n| PathBuf::from(format!("{}.harness-{n}", path.display()))).find(|p| !p.exists()).context("no free name")?;
    std::fs::rename(path, to)?;
    Ok(())
}

fn damaged_save(ctx: &mut Ctx) -> Result<()> {
    const DIALOG: &str = "Nothing of the old one was deleted";
    let shown = |ctx: &mut Ctx| -> Result<Option<String>> {
        let screen = nova(ctx, "on_screen", json!({}))?;
        Ok(screen["dialogs"].as_array().and_then(|a| a.iter().filter_map(Value::as_str).find(|t| t.contains(DIALOG)).map(str::to_string)))
    };
    ready(ctx)?;
    let saves = harness_saves(&ctx.ksp.ksp_dir)?;
    // This run's own bytes: what an earlier one left is not taken for them.
    let run = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let (game, quick) = (format!("not a save {run}").into_bytes(), format!("nor this {run}").into_bytes());
    for (file, bytes) in [("persistent.nvs", &game), ("quicksave.nvs", &quick)] {
        keep_aside(&saves.join(file))?;
        std::fs::write(saves.join(file), bytes)?;
    }

    ctx.step("Start Game, as the main menu's button does it");
    nova(ctx, "start_game", json!({}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    wait_status(ctx, "the space centre's desired world to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > 0.0)?;
    let text = shown(ctx)?.unwrap_or_default();
    ctx.check(!text.is_empty(), format!("the player has the news before them in the space centre: {text:?}"))?;
    for (what, bytes) in [("game", &game), ("quicksave", &quick)] {
        let kept = saves_holding(&saves, bytes)?;
        ctx.check(kept.len() == 1 && text.contains(&kept[0]), format!("the old {what} is kept, and the dialog names its file: {kept:?}"))?;
    }
    let modal = nova(ctx, "on_screen", json!({}))?["modal"].clone();
    ctx.check(modal == false, "it locks none of the game's controls")?;
    std::thread::sleep(Duration::from_secs(10));
    let up = shown(ctx)?;
    ctx.check(up.is_some(), "it does not go away by itself")?;

    ctx.step("a launch with the dialog still up");
    command_ok(ctx, "launch", "launch", json!({"craft": "slice"}))?;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
    let up = shown(ctx)?;
    ctx.check(up.is_some(), "it is still there in flight")?;
    nova(ctx, "dismiss_dialogs", json!({}))?;
    std::thread::sleep(Duration::from_secs(1));
    let up = shown(ctx)?;
    ctx.check(up.is_none(), "closed, it is gone")?;
    command_ok(ctx, "request_scene", "request_scene", json!({"scene": "SPACECENTER"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    let up = shown(ctx)?;
    ctx.check(up.is_none(), "and does not come back in the next scene")?;
    for file in saves_holding(&saves, &game)?.into_iter().chain(saves_holding(&saves, &quick)?) {
        std::fs::remove_file(saves.join(file))?;
    }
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
    ctx.check(errors.len() == 1 && errors[0].starts_with("[Nova] nova-server is not available:"), format!("and it is logged once (the driver's log hook): {errors:?}"))?;
    Ok(())
}

// ---- (f): quicksave, quickload, revert --------------------------------------

fn saves(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let on_pad = settled(ctx, id)?;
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
    ctx.check(saved_pos.iter().all(|x| x.is_finite()) && (dist(saved_pos, [0.0; 3]) - 600_000.0).abs() < 200.0, "it holds the vessel's state, the server's own")?;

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
    let back = wait_vessels(ctx, "the vessel under physics with the server's mass", 30, |v| vessel(v, id).is_ok_and(|x| in_physics(x) && x["server_mass"].is_number()))?;
    let v = vessel(&back, id)?.clone();
    ctx.check(part_objects(&v) == objects && v["ksp_object"] == on_pad["ksp_object"], "the KSP vessel and every part object are the ones from before the load")?;
    let moved = surface_distance(&v, &on_pad);
    ctx.check(moved < 0.01 && f(&v["tilt_deg"]) < 2.0, format!("it stands where it stood ({moved:.4} m off; Review Focus 1)"))?;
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
    let q: Vec<f64> = placed["rotation"].as_array().map(|a| a.iter().map(f).collect()).unwrap_or_default();
    let turned = 1.0 - (q[0] * saved_rot[0] + q[1] * saved_rot[1] + q[2] * saved_rot[2] + q[3] * saved_rot[3]).abs();
    ctx.check(turned < 1e-6, "with the attitude it had")?;
    ctx.check(f(&placed["throttle"]) == 1.0, "throttle restored")?;
    ctx.wait(&["flight_ready==true"], 60)?;
    let first = nova(ctx, "snapshot", json!({}))?;
    let m = first["vessels"].as_array().and_then(|a| a.iter().find(|m| m["vessel"] == id)).cloned().ok_or_else(|| anyhow!("no snapshot of vessel {id}"))?;
    let spun = dist(vec3(&m["angular_velocity"]), saved_spin);
    ctx.check(first["epoch"] == first["current_epoch"] && spun < 0.05, format!("the server's physics took it up at the rotation rate it was saved with ({spun:.4} rad/s apart, {:.2} s on)", f(&first["ut"]) - save_ut))?;
    let now = nova(ctx, "vessels", json!({}))?;
    ctx.check(part_objects(vessel(&now, id)?) == objects, "every part object is the one from before the load")?;

    ctx.step("the reloaded flight repeats the original one");
    // The craft has no fins and no attitude control, so its flight is
    // unstable and any error in what was restored grows quickly; and a
    // restored vessel is rigid where the saved one was flexing. Two seconds
    // on, the two flights should still be within a metre of each other.
    let replay = sample_at(ctx, save_ut + 2.0)?;
    let (a, b) = (altitude_at_wanted(&original), altitude_at_wanted(&replay));
    let apart = dist(position_at_wanted(&original), position_at_wanted(&replay));
    ctx.metric("replay_position_difference_after_2s_m", format!("{apart:.2}"));
    ctx.metric("replay_spin_original_vs_replay_rad_s", format!("{:.3} vs {:.3}", dist(vec3(&original["angular_velocity"]), [0.0; 3]), dist(vec3(&replay["angular_velocity"]), [0.0; 3])));
    ctx.check(apart < 1.0 && (a - b).abs() < 0.5, format!("2 s after the save point the vessel is in the same place in both timelines ({apart:.2} m apart; altitudes {a:.2} m, {b:.2} m)"))?;
    let (ma, mb) = (f(&original["server_mass"]) - booster_mass_flow() * (f(&original["wanted_ut"]) - f(&original["ut"])), f(&replay["server_mass"]) - booster_mass_flow() * (f(&replay["wanted_ut"]) - f(&replay["ut"])));
    ctx.check((ma - mb).abs() < 0.5, format!("and so is the mass ({ma:.2} kg, {mb:.2} kg): the burn resumed from the saved segment"))?;
    let v = nova(ctx, "vessels", json!({}))?;
    ctx.check(f(&vessel(&v, id)?["drawn_thrust"]) == BOOSTER_THRUST, "the engine is burning again")?;

    ctx.step("stage after the save point, then quickload: the structure differs, so the vessel is rebuilt");
    set_throttle(ctx, 0.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    if let Err(e) = wait_vessels(ctx, "the separation", 20, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["exists"] == true && x["server_mass"].is_number()))) {
        let s = status(ctx)?;
        let keys = ["epoch", "desired_applied", "scene_loading", "separations_received", "separations_executed", "directives_waiting", "directives_applied", "flight_ready"];
        let shown: Vec<String> = keys.iter().map(|k| format!("{k}={}", s[*k])).collect();
        bail!("{e}\nthe mod: {}; separations: {}; KSP's vessels: {}", shown.join(" "), nova(ctx, "separations", json!({}))?, nova(ctx, "ksp_vessels", json!({}))?);
    }
    let epoch = f(&status(ctx)?["epoch"]);
    let wall = Instant::now();
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    let s = wait_status(ctx, "the quickload's world to be applied", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    ctx.metric("staged_quickload_reconcile_ms", format!("{:.2}", f(&s["reconcile"]["last_ms"])));
    let r = &s["reconcile"];
    ctx.check(r["last_kept"] == 0 && r["last_rebuilt"] == 1 && r["last_torn_down"] == 1 && r["last_parts_built"] == 7, "1 vessel rebuilt (7 parts built), the spent stage torn down")?;
    ctx.wait(&["flight_ready==true"], 60)?;
    let rebuilt = wait_vessels(ctx, "the rebuilt vessel under physics", 60, |v| {
        v["ksp_vessel_count"] == 1 && v["vessels"].as_array().is_some_and(|a| a.len() == 1 && in_physics(&a[0]) && a[0]["server_mass"].is_number())
    })?;
    ctx.metric("staged_quickload_command_to_physics_s", format!("{:.2}", wall.elapsed().as_secs_f64()));
    let v = vessel(&rebuilt, id)?.clone();
    ctx.check(v["ksp_id"] == id && part_ids(&v) == ids && v["active"] == true, "the whole vessel is back, with the same server ids, and active")?;
    ctx.check(part_objects(&v).iter().all(|o| !objects.contains(o)), "built from new part objects")?;
    check_stock_off(ctx, &v)?;
    let situation = server_situation(ctx, id)?;
    ctx.check(situation == tp::Situation::Flying || situation == tp::Situation::SubOrbital, format!("it is in flight ({situation:?})"))?;
    let ut = f(&rebuilt["ut"]);
    check_mass(ctx, &v, wet_mass() - booster_mass_flow() * (ut - t0), "the rebuilt vessel, mid-burn")?;
    ctx.check(f(&v["drawn_thrust"]) == BOOSTER_THRUST, "and burning, as it was at the save")?;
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
    // KSP does not judge a puppet's situation: the server's.
    ctx.wait(&["flight_ready==true"], 60)?;
    let situation = crate::nova::server_situation(ctx, id)?;
    ctx.check(situation == tp::Situation::Prelaunch, format!("before its launch again, by the server's say ({situation:?})"))?;
    wait_vessels(ctx, "the vessel back on the pad under physics", 60, |v| vessel(v, id).is_ok_and(|x| in_physics(x) && x["server_mass"].is_number()))?;
    let v = settled(ctx, id)?;
    ctx.check(part_objects(&v) == objects, "the same part objects")?;
    let moved = surface_distance(&v, &on_pad);
    ctx.check(moved < 0.05 && f(&v["tilt_deg"]) < 2.0, format!("back on the pad, upright ({moved:.4} m from where it stood after launch)"))?;
    check_mass(ctx, &v, wet_mass(), "after the revert")?;
    ctx.check(f(&v["thrust"]) == 0.0 && f(&v["drawn_thrust"]) == 0.0, "no thrust")?;
    let d = ctx.driver.status()?;
    ctx.check(d["paused"] == false && f(&d["time_scale"]) > 0.0, format!("the pause menu the revert was chosen from is closed, and the game runs (time scale {})", d["time_scale"]))?;
    ctx.check(d["vessel"]["throttle"] == 0.0, "throttle back at zero")?;
    ctx.check(f(&d["ut"]) < t0, format!("UT is back before the launch ({:.2})", f(&d["ut"])))?;
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    ctx.check(ui.amount(id, "RP-1", f(&d["ut"])) == BOOSTER_RP1 && ui.amount(id, "Methane", f(&d["ut"])) > UPPER_METHANE - 0.01, "the server's tanks are full")?;

    ctx.step("and it flies again");
    ignite(ctx, &mut ui, id, ids[5])?;
    let v = wait_vessels(ctx, "lift-off", 30, |v| vessel(v, id).is_ok_and(|x| f(&x["altitude"]) > f(&on_pad["altitude"]) + 10.0))?;
    ctx.check(f(&vessel(&v, id)?["drawn_thrust"]) == BOOSTER_THRUST, "the reverted vessel launches under the server's thrust")?;

    finish(ctx, log_from, warnings)
}

// ---- flight/frame: the reference frame (specs/design/control.md CTL-25) -----

/// C# evaluated in KSP, its value a string.
pub(crate) fn eval_text(ctx: &mut Ctx, code: &str) -> Result<String> {
    let out = nova(ctx, "eval", json!({"code": code, "depth": 2}))?;
    if out["error"].as_str().is_some_and(|e| !e.is_empty()) {
        bail!("the evaluation failed: {}", out["error"]);
    }
    let v: Value = serde_json::from_str(out["json"].as_str().unwrap_or("null"))?;
    v.as_str().map(str::to_string).ok_or_else(|| anyhow!("not a string: {v}"))
}

/// What a navball reads (Dragonglass's flight topic and stock's NavBall),
/// and what stock's speed display has on it.
const SHOWN: &str = "FlightGlobals.speedDisplayMode + \"/\" + KSP.UI.Screens.Flight.SpeedDisplay.Instance.textTitle.text";

/// Wait until the server has vessel `id` in `frame` (VESSEL_CONTROL) and
/// KSP shows it.
fn shows_frame(ctx: &mut Ctx, ui: &mut TopicProbe, id: u32, frame: tp::ReferenceFrame, what: &str) -> Result<()> {
    let name = if frame == tp::ReferenceFrame::Orbit { "Orbit" } else { "Surface" };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        ui.sync()?;
        let server = ui.control.get(&id).map(|c| c.frame);
        let shown = eval_text(ctx, SHOWN)?;
        if server == Some(frame as i32) && shown == format!("{name}/{name}") {
            return ctx.check(true, format!("{what}: {name} on the server, FlightGlobals.speedDisplayMode and the display's title say so ({shown})"));
        }
        if Instant::now() > deadline {
            return ctx.check(false, format!("{what}: {name} is not what the server has ({server:?}) and KSP shows ({shown})"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Click stock's speed display, as the player's mouse does, and say what
/// KSP shows in the same frame.
fn click_speed_display(ctx: &mut Ctx) -> Result<String> {
    eval_text(ctx, &format!("KSP.UI.Screens.Flight.SpeedDisplay.Instance.button.onClick.Invoke(); {SHOWN}"))
}

/// Put `id` over where it is, `altitude` m up and moving up at `rise` m/s
/// over the turning ground, its attitude its own.
fn throw(ctx: &mut Ctx, id: u32, altitude: f64, rise: f64) -> Result<()> {
    let s = nova(ctx, "snapshot", json!({}))?;
    let m = s["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).cloned().ok_or_else(|| anyhow!("no snapshot of vessel {id}"))?;
    let p = vec3(&m["position"]);
    let up = p.map(|x| x / norm3(p));
    let p = up.map(|x| x * (600_000.0 + altitude));
    let w = 2.0 * std::f64::consts::PI / 21_549.425;
    let v = [rise * up[0] - w * p[1], rise * up[1] + w * p[0], rise * up[2]];
    command_ok(ctx, "dev_set_motion", "dev_set_motion", json!({"vessel": id, "px": p[0], "py": p[1], "pz": p[2], "vx": v[0], "vy": v[1], "vz": v[2], "translation_only": "true"}))?;
    Ok(())
}

/// Follow the flown vessel until the server puts it in `to`: where the
/// server had it when that was seen, m up.
fn crosses(ctx: &mut Ctx, ui: &mut TopicProbe, id: u32, to: tp::ReferenceFrame) -> Result<f64> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        ui.sync()?;
        let there = ui.control.get(&id).is_some_and(|c| c.frame == to as i32);
        let s = nova(ctx, "snapshot", json!({}))?;
        let at = s["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).map(|m| norm3(vec3(&m["position"])) - 600_000.0);
        if let (true, Some(at)) = (there, at) {
            return Ok(at);
        }
        if Instant::now() > deadline {
            bail!("the server never put it in {to:?}; it is at {at:?} m");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn frame(ctx: &mut Ctx) -> Result<()> {
    use tp::ReferenceFrame::{Orbit, Surface};
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselControl, id)])?;
    shows_frame(ctx, &mut ui, id, Surface, "on the pad")?;

    ctx.step("a click on the speed display is a command, and what it shows is the server's answer");
    let at_once = click_speed_display(ctx)?;
    ctx.check(at_once == "Surface/Surface", format!("in the frame of the click nothing has changed yet ({at_once})"))?;
    shows_frame(ctx, &mut ui, id, Orbit, "after a click")?;
    click_speed_display(ctx)?;
    shows_frame(ctx, &mut ui, id, Surface, "after another")?;

    // Before the server can have answered the first: Orbit, then Surface.
    eval_text(ctx, &format!("KSP.UI.Screens.Flight.SpeedDisplay.Instance.button.onClick.Invoke(); KSP.UI.Screens.Flight.SpeedDisplay.Instance.button.onClick.Invoke(); {SHOWN}"))?;
    std::thread::sleep(Duration::from_millis(500));
    shows_frame(ctx, &mut ui, id, Surface, "after two in one frame")?;

    ctx.step("nothing in KSP changes it by itself: a mode set behind the server's back is put right");
    eval_text(ctx, &format!("FlightGlobals.SetSpeedMode(FlightGlobals.SpeedDisplayModes.Target); {SHOWN}"))?;
    shows_frame(ctx, &mut ui, id, Surface, "a mode the server did not choose")?;

    ctx.step("through the switch with altitude, up and down");
    throw(ctx, id, 35_800.0, 100.0)?;
    shows_frame(ctx, &mut ui, id, Surface, "at 35.8 km, rising")?;
    let up = crosses(ctx, &mut ui, id, Orbit)?;
    ctx.metric("orbit_seen_at_m", format!("{up:.0}"));
    ctx.check((36_000.0..36_200.0).contains(&up), format!("the server went to orbit past 36 km (seen at {up:.0} m)"))?;
    shows_frame(ctx, &mut ui, id, Orbit, "past 36 km")?;

    ctx.step("the player's choice stands on its side of the switch");
    click_speed_display(ctx)?;
    shows_frame(ctx, &mut ui, id, Surface, "surface chosen high up")?;
    throw(ctx, id, 60_000.0, 0.0)?;
    std::thread::sleep(Duration::from_secs(2));
    shows_frame(ctx, &mut ui, id, Surface, "two seconds later, at 60 km")?;
    click_speed_display(ctx)?;
    shows_frame(ctx, &mut ui, id, Orbit, "and back")?;

    throw(ctx, id, 33_200.0, -100.0)?;
    shows_frame(ctx, &mut ui, id, Orbit, "at 33.2 km, falling")?;
    let down = crosses(ctx, &mut ui, id, Surface)?;
    ctx.metric("surface_seen_at_m", format!("{down:.0}"));
    ctx.check((32_700.0..33_000.0).contains(&down), format!("the server went to surface past 33 km (seen at {down:.0} m)"))?;
    shows_frame(ctx, &mut ui, id, Surface, "past 33 km")?;
    finish(ctx, log_from, warnings)
}

// ---- flight/attitude: wheels, RCS and gimbal (specs/design/control.md) -------

/// The `attitude-stock` craft (server/nova-server/src/crafts.rs): OKTO,
/// FL-T400, LV-T45, four RV-105 blocks and a Stratus-V, in that order.
const ATTITUDE_CRAFT: &[&str] = &[
    "probeCoreOcto.v2",
    "fuelTank",
    "liquidEngine2.v2",
    "RCSblock.01.small",
    "RCSblock.01.small",
    "RCSblock.01.small",
    "RCSblock.01.small",
    "radialRCSTank",
];
/// The OKTO's wheel, N m about each axis (data/Parts/Stock/probeCoreOcto.v2.toml).
const OKTO_WHEEL: f64 = 300.0;
/// An RV-105 block's nozzle, N (data/Parts/Stock/RCSblock.01.small.toml).
const RCS_NOZZLE: f64 = 100.0;
/// The Stratus-V's hydrazine, litres (data/Parts/Stock/radialRCSTank.toml).
const STRATUS_HYDRAZINE: f64 = 80.0;
/// The LV-T45's gimbal range, degrees (data/Parts/Stock/liquidEngine2.v2.toml).
const LVT45_GIMBAL_DEG: f64 = 3.0;

/// The flown vessel's motion as the server has it, from one snapshot. Never
/// KSP's drawing of it, which runs ahead of the newest snapshot by a changing
/// amount and at another UT than KSP's clock: `Record::check_drawn` compares
/// that with the snapshots.
#[derive(Debug, Clone)]
struct Motion {
    ut: f64,
    /// The root part's axes in the server's inertial frame (x, y, z, w). The
    /// control point here is the root, whose axes are the input's: +x is
    /// positive pitch, +y yaw, +z roll.
    rotation: [f64; 4],
    /// Its angular velocity in those axes, rad/s: pitch, yaw, roll.
    turn: [f64; 3],
    /// Acceleration other than gravity, m/s², in the same axes: +x right, +y
    /// ventral (KSP's "down"), +z forward.
    push: [f64; 3],
    /// The input the server applied last: pitch, yaw, roll, x, y, z.
    controls: [f64; 6],
    /// Principal moments of inertia, kg m², and the rotation taking their
    /// axes into the root's.
    inertia: [f64; 3],
    inertia_axes: [f64; 4],
}

impl Motion {
    fn of(snap: &Value, id: u32) -> Result<Motion> {
        let m = snap["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).ok_or_else(|| anyhow!("no snapshot of the vessel flown"))?;
        let r = &snap["response"];
        if f(&r["vessel"]) as u32 != id {
            bail!("no response model for the vessel flown: {snap}");
        }
        let four = |v: &Value| [f(&v[0]), f(&v[1]), f(&v[2]), f(&v[3])];
        let q = four(&m["rotation"]);
        let mass = f(&r["mass"]);
        Ok(Motion {
            ut: f(&snap["ut"]),
            rotation: q,
            turn: quat_rotate(quat_conj(q), vec3(&m["angular_velocity"])),
            push: quat_rotate(quat_conj(q), vec3(&r["force"]).map(|x| x / mass)),
            controls: std::array::from_fn(|i| f(&r["controls"][i])),
            inertia: vec3(&r["inertia"]),
            inertia_axes: four(&r["inertia_axes"]),
        })
    }

    /// The angular acceleration `torque` (N m, the root's axes) gives a body
    /// of this inertia turning at `w`: Euler's equations.
    fn acceleration(&self, w: [f64; 3], torque: [f64; 3]) -> [f64; 3] {
        let (into, back) = (self.inertia_axes, quat_conj(self.inertia_axes));
        let (w, t) = (quat_rotate(back, w), quat_rotate(back, torque));
        let j = self.inertia;
        let a = [(t[0] - (j[2] - j[1]) * w[1] * w[2]) / j[0], (t[1] - (j[0] - j[2]) * w[2] * w[0]) / j[1], (t[2] - (j[1] - j[0]) * w[0] * w[1]) / j[2]];
        quat_rotate(into, a)
    }

    /// The turn it has `secs` later under `torque` alone.
    fn turned_by(&self, torque: [f64; 3], secs: f64) -> [f64; 3] {
        let steps = (secs / 0.002).ceil().max(1.0);
        let h = secs / steps;
        let mut w = self.turn;
        for _ in 0..steps as usize {
            let a = self.acceleration(w, torque);
            let b = self.acceleration([0, 1, 2].map(|i| w[i] + a[i] * h / 2.0), torque);
            w = [0, 1, 2].map(|i| w[i] + b[i] * h);
        }
        w
    }
}

fn motion(ctx: &mut Ctx) -> Result<Motion> {
    let id = f(&status(ctx)?["server_active"]) as u32;
    Motion::of(&nova(ctx, "snapshot", json!({}))?, id)
}

/// The server's snapshots and what KSP drew while `op=track` was on.
struct Record {
    served: Vec<Motion>,
    drawn: Vec<Frame>,
}

/// A frame of the flown vessel as KSP drew it.
struct Frame {
    ut: f64,
    /// Its attitude, server's inertial frame, as the root part's transform
    /// has it.
    rotation: [f64; 4],
    /// The same without the client's correction (Playout.cs): where new data
    /// moves a pose already drawn, or the vessel goes from being predicted to
    /// being drawn from the snapshots or back, it is not jumped there but
    /// moved, by a correction that halves every 0.06 s.
    settled: [f64; 4],
    /// The attitude of stock's `ReferenceTransform` as Unity has it.
    reference: [f64; 4],
}

/// How far KSP drew the flown vessel's attitude from the snapshots' at the
/// same UT, degrees.
struct DrawnOff {
    /// At most, corrections aside.
    worst: f64,
    /// On half the frames or more, corrections included.
    usual: f64,
    frames: usize,
}

impl DrawnOff {
    /// KSP draws what the snapshots say: on every frame but for a
    /// correction, and the corrections are passing.
    fn check(&self, ctx: &mut Ctx, name: &str) -> Result<()> {
        ctx.metric(&format!("{name}_drawn_off_deg"), format!("{:.5}", self.worst));
        ctx.metric(&format!("{name}_drawn_off_usual_deg"), format!("{:.5}", self.usual));
        ctx.check(
            self.frames >= 3 && self.worst < DRAWN_OFF_DEG && self.usual < DRAWN_OFF_DEG,
            format!("KSP draws the attitude the server's snapshots say: {:.5}° off at most in {} frames, corrections aside, and {:.5}° on half of them with those in", self.worst, self.frames, self.usual),
        )
    }
}

impl Record {
    fn start(ctx: &mut Ctx) -> Result<()> {
        nova(ctx, "track", json!({"on": true})).map(drop)
    }

    fn stop(ctx: &mut Ctx, id: u32) -> Result<Record> {
        nova(ctx, "track", json!({"on": false}))?;
        let (drawn, heard) = (nova(ctx, "tracked", json!({}))?, nova(ctx, "heard", json!({}))?);
        let served = heard.as_array().into_iter().flatten().map(|s| Motion::of(s, id)).collect::<Result<Vec<_>>>()?;
        let drawn = drawn.as_array().into_iter().flatten().filter(|t| f(&t["vessel"]) as u32 == id && t["rotation"].is_array());
        let drawn = drawn
            .map(|t| {
                let four = |v: &Value| [0, 1, 2, 3].map(|i| f(&v[i]));
                let rotation = four(&t["rotation"]);
                let c = vec3(&t["correction"]);
                let angle = norm3(c);
                let k = if angle > 1e-12 { (angle / 2.0).sin() / angle } else { 0.5 };
                let back = [-c[0] * k, -c[1] * k, -c[2] * k, (angle / 2.0).cos()];
                Frame { ut: f(&t["ut"]), rotation, settled: quat_mul(back, rotation), reference: four(&t["reference"]) }
            })
            .collect();
        Ok(Record { served, drawn })
    }

    /// KSP's drawing against the snapshots between two UTs. Not to be asked
    /// for the first moments of an input: frames are drawn ahead of the
    /// newest snapshot, some before the input was given.
    fn drawn_off(&self, from: f64, to: f64) -> DrawnOff {
        let (mut worst, mut all) = (0.0f64, Vec::new());
        for d in self.drawn.iter().filter(|d| d.ut >= from && d.ut <= to) {
            let i = self.served.partition_point(|m| m.ut <= d.ut);
            // The snapshots either side, one tick apart: none lost.
            let Some((a, b)) = i.checked_sub(1).and_then(|k| Some((&self.served[k], self.served.get(i)?))).filter(|(a, b)| b.ut - a.ut < 1.5 * DT) else { continue };
            let t = (d.ut - a.ut) / (b.ut - a.ut);
            let near = if (0..4).map(|k| a.rotation[k] * b.rotation[k]).sum::<f64>() < 0.0 { -1.0 } else { 1.0 };
            let at: [f64; 4] = std::array::from_fn(|k| a.rotation[k] * (1.0 - t) + near * b.rotation[k] * t);
            worst = worst.max(degrees_between(d.settled, at));
            all.push(degrees_between(d.rotation, at));
        }
        all.sort_by(f64::total_cmp);
        DrawnOff { worst, usual: all.get(all.len() / 2).copied().unwrap_or(f64::INFINITY), frames: all.len() }
    }
}

/// The turn from one attitude to another, in the first's axes: a rotation
/// vector, radians.
fn turn_between(a: [f64; 4], b: [f64; 4]) -> [f64; 3] {
    let d = quat_mul(quat_conj(a), b);
    let v = if d[3] < 0.0 { [-d[0], -d[1], -d[2]] } else { [d[0], d[1], d[2]] };
    let sin = norm3(v);
    let k = if sin > 1e-12 { 2.0 * sin.atan2(d[3].abs()) / sin } else { 2.0 };
    v.map(|x| x * k)
}

pub(crate) fn quat_conj(q: [f64; 4]) -> [f64; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

pub(crate) fn quat_mul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

pub(crate) fn quat_rotate(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let p = quat_mul(quat_mul(q, [v[0], v[1], v[2], 0.0]), quat_conj(q));
    [p[0], p[1], p[2]]
}

/// C# that gives part `id` of the flown vessel Waterfall's module with one
/// controller of each kind Nova replaces and no effects, as an effects pack
/// would (the harness's installs have none). The module is added bare and
/// handed its config, which an effects pack's module takes from the part's
/// prefab: its own Start loads the controllers, as on any part.
fn waterfall_module(id: u32) -> String {
    format!(
        r#"var p = FlightGlobals.ActiveVessel.parts.Find(x => x.persistentId == {id}u);
var n = new ConfigNode("MODULE");
n.AddValue("name", "ModuleWaterfallFX");
n.AddValue("moduleID", "novaHarness");
foreach (var k in new [] {{ "THROTTLECONTROLLER:throttle", "THRUSTCONTROLLER:thrust", "ENGINEONOFFCONTROLLER:on", "ATMOSPHEREDENSITYCONTROLLER:air", "MACHCONTROLLER:mach" }}) {{
  var c = n.AddNode(k.Split(':')[0]);
  c.AddValue("name", k.Split(':')[1]);
}}
var w = (Waterfall.ModuleWaterfallFX)p.AddModule("ModuleWaterfallFX", true);
w.moduleID = "novaHarness";
typeof(Waterfall.ModuleWaterfallFX).GetField("config", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance).SetValue(w, n);
new double[] {{ 1 }}"#
    )
}

/// What Waterfall's controllers on part `id` read, with what Nova serves.
#[derive(Debug)]
struct WaterfallValues {
    throttle: f64,
    thrust: f64,
    on: f64,
    air: f64,
    mach: f64,
    density: f64,
    served_mach: f64,
    exponent: f64,
    nova: bool,
    kinds: String,
}

fn waterfall_values(ctx: &mut Ctx, id: u32) -> Result<WaterfallValues> {
    let module = format!(
        r#"((Waterfall.ModuleWaterfallFX)FlightGlobals.ActiveVessel.parts.Find(x => x.persistentId == {id}u).Modules.GetModule<Waterfall.ModuleWaterfallFX>())"#
    );
    let get = |name: &str| format!(r#"(double){module}.FindController("{name}").Get()[0]"#);
    let code = format!(
        r#"float d, m; Nova.Client.Effects.Air(FlightGlobals.ActiveVessel, out d, out m);
new double[] {{ {}, {}, {}, {}, {}, d, m, Waterfall.Settings.AtmosphereDensityExponent, {module}.Controllers.TrueForAll(c => c.GetType().Name.StartsWith("Nova")) ? 1 : 0, {module}.Controllers.Count }}"#,
        get("throttle"),
        get("thrust"),
        get("on"),
        get("air"),
        get("mach")
    );
    let n = eval_numbers(ctx, &code)?;
    if n.len() != 10 {
        bail!("the Waterfall controllers could not be read: {n:?}");
    }
    Ok(WaterfallValues {
        throttle: n[0],
        thrust: n[1],
        on: n[2],
        air: n[3],
        mach: n[4],
        density: n[5],
        served_mach: n[6],
        exponent: n[7],
        nova: n[8] == 1.0 && n[9] == 5.0,
        kinds: format!("{} controllers", n[9]),
    })
}

/// A C# expression evaluated in KSP (`nova op=eval`), as numbers.
pub(crate) fn eval_numbers(ctx: &mut Ctx, code: &str) -> Result<Vec<f64>> {
    let out = nova(ctx, "eval", json!({"code": code, "depth": 2}))?;
    if out["error"].as_str().is_some_and(|e| !e.is_empty()) {
        bail!("the evaluation failed: {}", out["error"]);
    }
    let v: Value = serde_json::from_str(out["json"].as_str().unwrap_or("null"))?;
    Ok(v.as_array().map(|a| a.iter().map(f).collect()).unwrap_or_default())
}

/// Degrees between two rotations.
pub(crate) fn degrees_between(a: [f64; 4], b: [f64; 4]) -> f64 {
    let d = quat_mul(quat_conj(a), b);
    (2.0 * norm3([d[0], d[1], d[2]]).atan2(d[3].abs())).to_degrees()
}

pub(crate) fn norm3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Wait for KSP's clock to reach `ut`.
pub(crate) fn until_ut(ctx: &mut Ctx, ut: f64) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    while f(&ctx.driver.status()?["ut"]) < ut {
        ctx.ksp.check_alive()?;
        if Instant::now() > deadline {
            bail!("KSP's clock did not reach UT {ut}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// The player's input held for a while.
struct Held {
    /// The server's: the last before the input, the first with it applied,
    /// and the one `secs` later, still with it.
    before: Motion,
    from: Motion,
    to: Motion,
    /// KSP's vessels meanwhile.
    vessels: Value,
    record: Record,
}

/// Hold `input` (Controls, as the wire carries it) for `secs` of the
/// server's time, from half a second after the last was let go. The readings
/// are taken from the record of the snapshots, at the ticks meant however
/// late this program reads them.
fn hold(ctx: &mut Ctx, id: u32, input: Value, secs: f64) -> Result<Held> {
    // A KSP that stalls (a loaded machine) sends nothing, and the server
    // lets the stick go: not what is tested here.
    for _ in 0..3 {
        if let Some(held) = try_hold(ctx, id, &input, secs)? {
            return Ok(held);
        }
    }
    bail!("the input {input} was not held for {secs} s in three tries");
}

fn try_hold(ctx: &mut Ctx, id: u32, input: &Value, secs: f64) -> Result<Option<Held>> {
    let wanted = ["pitch", "yaw", "roll", "x", "y", "z"].map(|k| input[k].as_f64().unwrap_or(0.0));
    let wait = |ctx: &mut Ctx, what: &str, done: &dyn Fn(&Motion) -> bool| -> Result<Motion> {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let m = motion(ctx)?;
            if done(&m) {
                return Ok(m);
            }
            if Instant::now() > deadline {
                bail!("{what}: not within a minute; the server's last word: {m:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let idle = wait(ctx, "the controls let go", &|m| m.controls == [0.0; 6])?;
    wait(ctx, "the controls let go", &|m| m.ut >= idle.ut + 0.5)?;
    Record::start(ctx)?;
    // One snapshot at least from before the input.
    let start = motion(ctx)?.ut;
    wait(ctx, "the record begun", &|m| m.ut > start + DT)?;
    nova(ctx, "input", input.clone())?;
    let applied = wait(ctx, "the input applied by the server", &|m| m.controls == wanted)?;
    // A moment for what the parts do to be drawn.
    wait(ctx, "the input held", &|m| m.ut >= applied.ut + secs / 2.0)?;
    let vessels = nova(ctx, "vessels", json!({}))?;
    wait(ctx, "the input held", &|m| m.ut >= applied.ut + secs)?;
    nova(ctx, "input", json!({"clear": true}))?;
    let record = Record::stop(ctx, id)?;
    let i = record.served.iter().position(|m| m.controls == wanted).filter(|i| *i > 0).ok_or_else(|| anyhow!("no snapshot from before the input"))?;
    let (before, from) = (record.served[i - 1].clone(), record.served[i].clone());
    let k = record.served.iter().position(|m| m.ut >= from.ut + secs - DT / 2.0).ok_or_else(|| anyhow!("no snapshot {secs} s into the input"))?;
    if let Some(m) = record.served[i..=k].iter().find(|m| m.controls != wanted) {
        ctx.step(format!("  KSP's input did not reach the server for a while: the stick was let go at UT {:.2}", m.ut));
        return Ok(None);
    }
    let to = record.served[k].clone();
    Ok(Some(Held { before, from, to, vessels, record }))
}

impl Held {
    /// Angular acceleration, rad/s²: pitch, yaw, roll.
    fn acceleration(&self) -> [f64; 3] {
        minus(self.to.turn, self.from.turn).map(|d| d / (self.to.ut - self.from.ut))
    }

    /// The vessel turned as `torque` N m about control axis `axis` and
    /// nothing else turns it (CTL-16).
    ///
    /// That is not a turn about the axis alone. A torque about one axis
    /// turns a lopsided body about the others too, by its products of
    /// inertia, and the more the faster it already turns: on this craft,
    /// whose hydrazine hangs on one side, full pitch is some 5 % roll. So
    /// what is right is worked out from its inertia (Euler's equations), and
    /// the limit is on what is left over, for a torque nobody asked for: 1 %
    /// of the turn asked for. What there is of that by right is the inertia's
    /// change as hydrazine is spent and the server's 0.02 s steps, each a
    /// tenth of it or less.
    fn check_turn(&self, ctx: &mut Ctx, axis: usize, torque: f64, name: &str) -> Result<()> {
        let mut asked = [0.0; 3];
        asked[axis] = torque;
        let secs = self.to.ut - self.from.ut;
        let right = minus(self.from.turned_by(asked, secs), self.from.turn);
        let turned = minus(self.to.turn, self.from.turn);
        let stray = minus(turned, right);
        let share = |d: [f64; 3]| [0, 1, 2].map(|i| (1000.0 * d[i] / d[axis]).round() / 10.0);
        ctx.metric(&format!("{name}_stray_turn_percent"), format!("{:.3}", 100.0 * norm3(stray) / right[axis].abs()));
        ctx.check(
            norm3(stray) < 0.01 * right[axis].abs(),
            format!("in {secs:.2} s it turns as {torque:.1} N m of {name} alone turns it: by {turned:.5?} rad/s, {right:.5?} by its inertia ({:?} % of the {name}; {:?} % expected; CTL-16)", share(turned), share(right)),
        )
    }

    /// KSP draws the attitude the snapshots say, and draws it turning the way
    /// stock turns a vessel for that input: stock's own wheel and RCS push
    /// the angular velocity `ReferenceTransform.rotation * -(pitch, roll,
    /// yaw)` in Unity's axes (ModuleReactionWheel, ModuleRCS).
    fn check_drawn(&self, ctx: &mut Ctx, name: &str) -> Result<()> {
        let mut frames = self.record.drawn.iter().filter(|d| d.ut >= self.from.ut && d.ut <= self.to.ut);
        let (Some(a), Some(b)) = (frames.next(), frames.next_back()) else { bail!("KSP drew no two frames of it") };
        let [pitch, yaw, roll] = turn_between(a.rotation, b.rotation);
        let unity = turn_between(a.reference, b.reference);
        let stock = [-pitch, -roll, -yaw];
        ctx.check(
            norm3(stock).to_degrees() > 1.0 && norm3(minus(unity, stock)).to_degrees() < 0.1,
            format!("KSP draws it turning the way stock does: {:.3?}° about Unity's axes, {:.3?}° for that much pitch, roll and yaw", unity.map(f64::to_degrees), stock.map(f64::to_degrees)),
        )?;
        self.record.drawn_off(self.from.ut + 0.2, self.to.ut).check(ctx, name)
    }
}

/// How far KSP may draw the flown vessel's attitude from the snapshot of the
/// same UT, degrees: some 3 cm at the end of a 30 m craft.
const DRAWN_OFF_DEG: f64 = 0.05;

/// Switch SAS or RCS as the player does, through stock's action group
/// (the client turns it into SetSas / SetRcs), and wait for the
/// server to say so on VESSEL_CONTROL and KSP to mirror it.
pub(crate) fn switch(ctx: &mut Ctx, id: u32, group: &str, on: bool) -> Result<tp::VesselControl> {
    ctx.call("action_group", json!({"group": group, "on": on}))?;
    let field = group.to_lowercase();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselControl, id)])?;
    loop {
        ui.sync()?;
        let c = ui.control.get(&id).cloned().ok_or_else(|| anyhow!("no VESSEL_CONTROL for vessel {id}"))?;
        let server = if group == "SAS" { c.sas } else { c.rcs };
        let ksp = vessel(&nova(ctx, "vessels", json!({}))?, id)?[field.as_str()] == on;
        if server == on && ksp {
            return Ok(c);
        }
        if Instant::now() > deadline {
            bail!("{group} did not go {} on the server and in KSP: {c:?}", if on { "on" } else { "off" });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// With SAS on, wait until the vessel has stopped turning.
fn settle(ctx: &mut Ctx, what: &str) -> Result<Motion> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let m = motion(ctx)?;
        if norm3(m.turn) < 0.002 {
            return Ok(m);
        }
        if Instant::now() > deadline {
            bail!("{what}: still turning at {:?} rad/s", m.turn);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Burn for `secs` of game time at the throttle set: the largest gimbal
/// deflection the server sent (either axis, radians), the largest turn
/// away from `from` (degrees), and the largest rate of turn (rad/s).
fn burn_for(ctx: &mut Ctx, id: u32, engine: u32, from: [f64; 4], secs: f64) -> Result<(f64, f64, f64)> {
    let lit = motion(ctx)?;
    let (mut deflection, mut drift, mut turn): (f64, f64, f64) = (0.0, 0.0, 0.0);
    loop {
        let m = motion(ctx)?;
        drift = drift.max(degrees_between(m.rotation, from));
        turn = turn.max(norm3(m.turn));
        let v = nova(ctx, "vessels", json!({}))?;
        let v = vessel(&v, id)?;
        if !(f(&v["drawn_thrust"]) > 0.0) {
            bail!("the LV-T45 stopped mid-burn: {v}");
        }
        let g = numbers(&part(v, engine)?["gimbal"]);
        deflection = deflection.max(g.iter().fold(0.0, |a, x| a.max(x.abs())));
        if m.ut >= lit.ut + secs {
            return Ok((deflection, drift, turn));
        }
    }
}

pub(crate) fn part<'a>(v: &'a Value, id: u32) -> Result<&'a Value> {
    v["parts"].as_array().and_then(|a| a.iter().find(|p| f(&p["id"]) as u32 == id)).ok_or_else(|| anyhow!("no part {id} in {v}"))
}

pub(crate) fn numbers(v: &Value) -> Vec<f64> {
    v.as_array().map(|a| a.iter().map(f).collect()).unwrap_or_default()
}

fn attitude(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    // In orbit, where nothing but its own actuators turns it.
    let placed = command_ok(
        ctx,
        "dev_place",
        "dev_place",
        json!({"craft": "attitude-stock", "name": "Attitude", "activate": true, "body": 1, "sma": 700_000.0, "epoch": 0.0}),
    )?;
    let id = f(&placed["vessel"]) as u32;
    command_ok(ctx, "request_scene", "request_scene", json!({"scene": "FLIGHT"}))?;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
    let start = wait_vessels(ctx, "the vessel under physics with the server's mass", 60, |v| {
        vessel(v, id).is_ok_and(|x| in_physics(x) && x["server_mass"].is_number())
    })?;
    let v = vessel(&start, id)?.clone();
    let names: Vec<&str> = v["parts"].as_array().map(|a| a.iter().map(|p| p["name"].as_str().unwrap_or("")).collect()).unwrap_or_default();
    ctx.check(names == ATTITUDE_CRAFT, format!("KSP flies the attitude-stock craft ({} parts)", names.len()))?;
    let ids = part_ids(&v);
    let (core, engine, blocks) = (ids[0], ids[2], ids[3..7].to_vec());
    ctx.check(v["situation"] == "ORBITING" && v["control_point"] == core && v["reference_part"] == core, "in orbit, controlled from the probe core, which is KSP's reference part")?;

    let mut ui = topics(ctx, &[(tp::TopicKind::VesselControl, id), (tp::TopicKind::VesselTanks, id)])?;
    let c = ui.control.get(&id).cloned().ok_or_else(|| anyhow!("no VESSEL_CONTROL"))?;
    let full = |v: &tp::Vec3d| [v.x, v.y, v.z];
    ctx.check(c.in_control && !c.sas && !c.rcs && c.control_point == core, format!("VESSEL_CONTROL: in control, SAS and RCS off, controlled from the probe core (CTL-1, CTL-12): {c:?}"))?;
    let wheel_only = c.torque_pos.as_ref().map(full).unwrap_or_default();
    ctx.check(
        wheel_only.iter().all(|t| (t - OKTO_WHEEL).abs() < 1e-6) && c.force_pos.as_ref().map(full).is_some_and(|f| f == [0.0; 3]),
        format!("with RCS off its authority is its wheel's, {OKTO_WHEEL} N m on each axis, and it can push nothing (CTL-5, CTL-11): {wheel_only:?}"),
    )?;
    let ut = f(&ctx.driver.status()?["ut"]);
    let full_tank = ui.amount(id, "Hydrazine", ut);
    ctx.check((full_tank - STRATUS_HYDRAZINE).abs() < 1e-6, format!("the Stratus-V holds its {STRATUS_HYDRAZINE} L of hydrazine from the start ({full_tank} L)"))?;

    ctx.step("the client hands stock's input to the server in the server's axes");
    // Stock's own state for the keys (FlightInputHandler): S, pitch up, is
    // pitch +1 (as are yaw right, roll right); translate right is X = -1,
    // up Y = +1, forward Z = -1. The client's conversion, read straight off
    // that state.
    let code = "var s = FlightInputHandler.state; var keep = new FlightCtrlState(); keep.CopyFrom(s); \
        s.pitch = 1f; s.yaw = 0.5f; s.roll = -0.25f; s.pitchTrim = 0f; s.yawTrim = 0f; s.rollTrim = 0f; s.X = -1f; s.Y = 1f; s.Z = -1f; \
        var c = (Nova.Protocol.Realtime.ControlSample)typeof(Nova.Client.NovaClient).GetMethod(\"ReadInput\", System.Reflection.BindingFlags.NonPublic | System.Reflection.BindingFlags.Instance).Invoke(Nova.Client.NovaClient.Instance, new object[] { (ulong)0, FlightGlobals.ActiveVessel.persistentId }); \
        s.CopyFrom(keep); new double[] { c.Pitch, c.Yaw, c.Roll, c.X, c.Y, c.Z }";
    let sent = eval_numbers(ctx, code)?;
    ctx.check(sent == [1.0, 0.5, -0.25, 1.0, -1.0, 1.0], format!("pitch, yaw and roll as stock has them; right, up and forward as protocol +x, -y and +z ({sent:?})"))?;

    ctx.step("RCS off: full pitch turns the vessel on its wheel alone (CTL-6, CTL-11, CTL-18)");
    let on_wheel = hold(ctx, id, json!({"pitch": 1.0}), 1.0)?;
    let dv = vessel(&on_wheel.vessels, id)?;
    let wheel = numbers(&part(dv, core)?["wheel_torque"]);
    ctx.check((wheel[0] - OKTO_WHEEL).abs() < 1e-3 && wheel[1].abs() < 1e-3 && wheel[2].abs() < 1e-3, format!("the wheel gives all its pitch torque and nothing else: {wheel:?} N m"))?;
    let silent = blocks.iter().all(|b| part(dv, *b).is_ok_and(|p| numbers(&p["rcs_throttles"]).iter().all(|t| *t == 0.0)));
    ctx.check(silent, "every RCS nozzle is at zero")?;
    on_wheel.check_turn(ctx, 0, OKTO_WHEEL, "pitch")?;
    on_wheel.check_drawn(ctx, "pitch")?;
    ctx.metric("wheel_pitch_acceleration_rad_s2", format!("{:.4}", on_wheel.acceleration()[0]));
    ctx.check(on_wheel.to.turn[0] - on_wheel.before.turn[0] > 0.05, format!("and is left turning ({:.4} rad/s)", on_wheel.to.turn[0]))?;
    // Yaw and roll: each about its own axis, stock's way.
    for (axis, name) in [(1, "yaw"), (2, "roll")] {
        let held = hold(ctx, id, json!({name: 1.0}), 0.5)?;
        held.check_turn(ctx, axis, OKTO_WHEEL, name)?;
        held.check_drawn(ctx, name)?;
    }
    let ut = f(&ctx.driver.status()?["ut"]);
    ui.sync()?;
    let left = ui.amount(id, "Hydrazine", ut);
    ctx.check(left == full_tank, format!("no hydrazine spent ({left} L)"))?;

    ctx.step("SAS on through stock's action group: the server holds the vessel (CTL-7, CTL-9)");
    let c = switch(ctx, id, "SAS", true)?;
    ctx.check(c.sas && c.sas_mode == tp::SasMode::Hold as i32, "VESSEL_CONTROL says SAS is on, holding")?;
    let still = settle(ctx, "SAS stopping the turn")?;
    ctx.step(format!("  stopped by UT {:.2}", still.ut));

    ctx.step("RCS on: full pitch asks for the wheel and the thrusters together (CTL-6, CTL-18)");
    switch(ctx, id, "RCS", true)?;
    // The authority VESSEL_CONTROL serves is worked out in the tick after
    // the switch: wait for it.
    let deadline = Instant::now() + Duration::from_secs(10);
    let c = loop {
        let ui = topics(ctx, &[(tp::TopicKind::VesselControl, id)])?;
        let c = ui.control.get(&id).cloned().ok_or_else(|| anyhow!("no VESSEL_CONTROL"))?;
        if c.force_pos.as_ref().is_some_and(|f| f.x > 0.0) || Instant::now() > deadline {
            break c;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let with_rcs = c.torque_pos.as_ref().map(full).unwrap_or_default();
    let force = c.force_pos.as_ref().map(full).unwrap_or_default();
    let force_back = c.force_neg.as_ref().map(full).unwrap_or_default();
    ctx.check(with_rcs[0] > OKTO_WHEEL && force.iter().chain(&force_back).all(|f| *f > 0.0), format!("RCS adds to its authority: torque {with_rcs:?} N m, force {force:?} N, {force_back:?} N the other way (CTL-5)"))?;
    switch(ctx, id, "SAS", false)?;
    let ut0 = f(&ctx.driver.status()?["ut"]);
    let on_both = hold(ctx, id, json!({"pitch": 1.0}), 1.0)?;
    let dv = vessel(&on_both.vessels, id)?;
    let thrusts: Vec<f64> = blocks.iter().filter_map(|b| part(dv, *b).ok()).flat_map(|p| numbers(&p["rcs_thrust"])).collect();
    ctx.check(thrusts.iter().any(|t| *t > 0.0) && thrusts.iter().all(|t| (0.0..=RCS_NOZZLE + 1e-6).contains(t)), format!("nozzles fire, none past its {RCS_NOZZLE} N: {thrusts:?}"))?;
    let firing: Vec<(u32, bool)> = blocks.iter().filter_map(|b| part(dv, *b).ok().map(|p| (*b, numbers(&p["rcs_throttles"]).iter().any(|t| *t > 0.5)))).collect();
    let loud: Vec<bool> = firing.iter().map(|(b, _)| heard_in(&on_both.vessels, *b, "rcs").map(|h| h.playing && h.volume > 0.0)).collect::<Result<_>>()?;
    ctx.check(firing.iter().any(|b| b.1) && firing.iter().zip(&loud).all(|(b, l)| !b.1 || *l), format!("a block whose nozzle fires hard is heard ({loud:?})"))?;
    let wheel = numbers(&part(dv, core)?["wheel_torque"]);
    ctx.check((wheel[0] - OKTO_WHEEL).abs() < 1e-3, format!("the wheel still gives all its pitch ({wheel:?} N m)"))?;
    ctx.metric("rcs_to_wheel_pitch_acceleration", format!("{:.3}", on_both.acceleration()[0] / on_wheel.acceleration()[0]));
    ctx.step("  full input asks for all its authority, thrusters included, and for pitch alone");
    on_both.check_turn(ctx, 0, with_rcs[0], "pitch_with_rcs")?;
    on_both.check_drawn(ctx, "pitch_with_rcs")?;
    // A moment for the answer that lets go to be applied and booked.
    until_ut(ctx, on_both.to.ut + 0.5)?;
    let ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    let ut = f(&ctx.driver.status()?["ut"]);
    let spent = full_tank - ui.amount(id, "Hydrazine", ut);
    ctx.metric("hydrazine_for_one_second_of_pitch_l", format!("{spent:.4}"));
    let silent = nova(ctx, "vessels", json!({}))?;
    let silent = blocks.iter().map(|b| heard_in(&silent, *b, "rcs")).collect::<Result<Vec<_>>>()?.iter().all(|h| !h.playing);
    ctx.check(silent, "the blocks are silent once the nozzles stop")?;
    ctx.check(spent > 0.0, format!("VESSEL_TANKS: the Stratus-V's hydrazine fell by {spent:.4} L since UT {ut0:.2} (ENG-19)"))?;
    ctx.check(ui.amount(id, "Hydrazine", ut + 10.0) == ui.amount(id, "Hydrazine", ut), "and stops falling when the nozzles stop")?;
    switch(ctx, id, "SAS", true)?;
    settle(ctx, "SAS stopping the turn")?;

    ctx.step("translation: RCS pushes the vessel and turns it by nothing (CTL-16, CTL-19)");
    switch(ctx, id, "SAS", false)?;
    let mass = f(&vessel(&nova(ctx, "vessels", json!({}))?, id)?["server_mass"]);
    // Right (+x), KSP's up (-y: the dorsal side), forward (+z).
    for (axis, sign, input, name) in [(0, 1.0, json!({"x": 1.0}), "right"), (1, -1.0, json!({"y": -1.0}), "up (stock's translate-up key)"), (2, 1.0, json!({"z": 1.0}), "forward")] {
        let Held { before, from: a, to: b, .. } = hold(ctx, id, input, 1.0)?;
        let wanted = if sign > 0.0 { force[axis] } else { -force_back[axis] } / mass;
        let push = minus(b.push, before.push);
        let along = push[axis];
        let across = (0..3).filter(|i| *i != axis).map(|i| push[i].abs()).fold(0.0, f64::max);
        ctx.check(
            (along / wanted - 1.0).abs() < 0.1 && across < 0.1 * wanted.abs(),
            format!("{name}: the server accelerates it {along:+.4} m/s² that way ({wanted:+.4}: the authority over the mass), {across:.4} across ({push:?}; {:?} at the start)", before.push),
        )?;
        let spin = norm3(b.turn);
        ctx.check(spin < 0.02, format!("{name}: it does not turn ({spin:.4} rad/s; {:.4} at the start)", norm3(a.turn)))?;
    }

    ctx.step("a kick under SAS: let go, and it settles on the attitude it has then (CTL-9, CTL-10)");
    switch(ctx, id, "SAS", true)?;
    settle(ctx, "SAS stopping the drift")?;
    Record::start(ctx)?;
    nova(ctx, "input", json!({"pitch": 1.0}))?;
    let t0 = f(&ctx.driver.status()?["ut"]);
    until_ut(ctx, t0 + 0.5)?;
    nova(ctx, "input", json!({"clear": true}))?;
    let t1 = f(&ctx.driver.status()?["ut"]);
    until_ut(ctx, t1 + 4.5)?;
    let record = Record::stop(ctx, id)?;
    // The attitude at the last tick the stick was held in: what SAS holds.
    let last = record.served.iter().rposition(|m| m.controls[0] != 0.0).ok_or_else(|| anyhow!("no snapshot with the stick held"))?;
    let (released, after) = (&record.served[last], &record.served[last + 1..]);
    ctx.check(after.last().is_some_and(|m| m.ut >= released.ut + 4.0), format!("four seconds of snapshots follow the release ({})", after.len()))?;
    let off = |m: &Motion| degrees_between(m.rotation, released.rotation);
    let peak = after.iter().map(off).fold(0.0, f64::max);
    let worst = after.iter().filter(|m| m.ut >= released.ut + 2.0).map(off).fold(0.0, f64::max);
    ctx.metric("kick_rate_rad_s", format!("{:.4}", norm3(released.turn)));
    ctx.metric("kick_peak_deg", format!("{peak:.3}"));
    ctx.metric("kick_after_2s_worst_deg", format!("{worst:.3}"));
    ctx.check(peak > 0.5, format!("the kick turned it ({:.4} rad/s at release, {peak:.3}° at most)", norm3(released.turn)))?;
    ctx.check(worst < 0.5, format!("from 2 s after release it stays within 0.5° of the attitude it was let go at ({worst:.3}° at worst)"))?;
    record.drawn_off(released.ut + 2.0, released.ut + 4.0).check(ctx, "kick")?;
    let end = settle(ctx, "SAS holding")?;
    ctx.check(norm3(end.turn) < 0.002, "and is still")?;

    ctx.step("the engine burns under SAS: its gimbal steers and the heading holds (CTL-15, ENG-17)");
    let held = motion(ctx)?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_vessels(ctx, "thrust on the LV-T45", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) > 0.0))?;
    let (deflection, drift, _) = burn_for(ctx, id, engine, held.rotation, 3.0)?;
    ctx.metric("gimbal_deflection_max_rad", format!("{deflection:.5}"));
    ctx.metric("burn_heading_drift_deg", format!("{drift:.3}"));
    ctx.check(deflection > 0.0 && deflection <= LVT45_GIMBAL_DEG.to_radians() + 1e-9, format!("the gimbal stands off centre, within its {LVT45_GIMBAL_DEG}° ({deflection:.5} rad at most)"))?;
    ctx.check(drift < 0.5, format!("and the heading holds through 3 s at full thrust ({drift:.3}° at most)"))?;

    // The craft's centre of mass is off the engine's thrust line (the
    // Stratus-V hangs on one side), so the engine leans it, by more than
    // the wheel can hold. With SAS off only the gimbal can cancel that
    // (CTL-15), and only a deflection turned the right way does: one
    // turned the wrong way would double the lean.
    ctx.step("with SAS off the gimbal alone cancels the engine's lean: the gimbal's sign is the server's");
    set_throttle(ctx, 0.0)?;
    wait_vessels(ctx, "the LV-T45 to stop with the throttle", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) == 0.0))?;
    switch(ctx, id, "SAS", false)?;
    let start = motion(ctx)?;
    set_throttle(ctx, 1.0)?;
    wait_vessels(ctx, "thrust on the LV-T45 again", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["drawn_thrust"]) > 0.0))?;
    let (deflection, _, turn) = burn_for(ctx, id, engine, start.rotation, 2.0)?;
    set_throttle(ctx, 0.0)?;
    ctx.metric("unheld_burn_turn_rad_s", format!("{turn:.4}"));
    let end = motion(ctx)?;
    ctx.check(deflection > 0.0 && turn < 0.02, format!("2 s at full thrust leave it turning at {turn:.4} rad/s at most (gimbal {deflection:.5} rad at most; {:.4} rad/s before, {:?} after)", norm3(start.turn), end.turn))?;
    let ut = f(&ctx.driver.status()?["ut"]);
    let ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    ctx.check(ui.amount(id, "Hydrazine", ut) <= full_tank - spent, "hydrazine never comes back")?;
    finish(ctx, log_from, warnings)
}
