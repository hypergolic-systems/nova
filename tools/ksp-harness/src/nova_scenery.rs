//! The launch site's scenery (specs/architecture.md §5.10, D33): sent once
//! to a server's data directory, from the space centre, and drawn by KSP
//! where the server was given it, whatever the time of day
//! (plugins/Nova.Client/HomeFrame.cs, Terrain.cs).
//!
//! Each in a KSP of its own, on one data directory: `just scenario scenery`.

use crate::nova::{command_ok, dist, f, finish, new_game, nova, ready, server_log_lines, settled, status, vec3};
use crate::nova_fleet::{arrive, circular, disagreement, enter, ephemeris_of, place, subscribe_all, warp_until};
use crate::scenario::{Before, Ctx, Needs, Scenario};
use anyhow::{anyhow, bail, Result};
use nova_server::trajectory;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "scenery/once",
        about: "on a data directory with none, the launch site's scenery is sent once, from the space centre, before any flight; it is the same to the bit in every scene, at several times of day, after a warp, a quickload, a revert and a flight that leaves the turning frame and comes back, and sent again only when the pad is another; KSP draws it there, and the bodies, the Sun and a ghost where the server has them",
        ..Scenario::ksp(Needs { before: Before::NoScenery, own_ksp: true, ..Needs::PRUNED }, scenery)
    },
    Scenario {
        name: "scenery/again",
        about: "another KSP on the same data directory offers the same scenery and sends none",
        ..Scenario::ksp(Needs { before: Before::Scenery, own_ksp: true, ..Needs::PRUNED }, again)
    },
];

const KERBIN: u32 = 1;
/// How far KSP may draw a scene's scenery from where the server was given
/// it, mm: what is left of single precision with the body at angle 0.
const DRAWN_MM: f64 = 1.0;

/// How often KSP has offered scenery, and sent it.
fn counts(ctx: &mut Ctx) -> Result<(f64, f64)> {
    let t = nova(ctx, "terrain", json!({}))?;
    Ok((f(&t["scenery_offered"]), f(&t["scenery_sent"])))
}

/// Wait until KSP has offered scenery more than `before` times; what the
/// scenery is against what is drawn.
fn offered(ctx: &mut Ctx, before: f64) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(60);
    while counts(ctx)?.0 <= before {
        if Instant::now() > deadline {
            bail!("KSP offered no scenery in this scene");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    // Sent, if the server asks: it answers at once.
    std::thread::sleep(Duration::from_secs(1));
    nova(ctx, "scenery", json!({}))
}

/// The scenery is drawn where the server has it, and the world around it is
/// where the server's is: every body, the Sun, Kerbin's turn and the ghost.
fn agrees(ctx: &mut Ctx, ghost: u32, what: &str) -> Result<()> {
    let s = nova(ctx, "scenery", json!({}))?;
    let ut = f(&status(ctx)?["ut"]);
    ctx.metric(&format!("drawn_mm {what}"), format!("UT {ut:.0}: worst {:.3}, pad {:.3}, Kerbin at {:.6} deg", f(&s["worst_mm"]), f(&s["pad_mm"]), f(&s["angle_deg"])));
    ctx.check(f(&s["worst_mm"]) < DRAWN_MM && f(&s["colliders"]) > 100.0, format!("{what}: KSP draws the scenery where the server has it, within {:.3} mm ({} colliders)", f(&s["worst_mm"]), s["colliders"]))?;
    world_agrees(ctx, ghost, what)
}

fn world_agrees(ctx: &mut Ctx, ghost: u32, what: &str) -> Result<()> {
    let bodies = nova(ctx, "bodies", json!({"uts": []}))?;
    let eph = ephemeris_of(&bodies)?;
    let now = f(&bodies["ut"]);
    let (mut place_error, mut sun_error) = (0.0f64, 0.0f64);
    for b in bodies["bodies"].as_array().into_iter().flatten() {
        let index = f(&b["index"]) as u32;
        let body = trajectory::body(&eph, index).ok_or_else(|| anyhow!("body {index}"))?;
        if f(&b["parent"]) >= 0.0 {
            let (p, _) = trajectory::body_state(&eph, body, now);
            place_error = place_error.max(dist(p, vec3(&b["scene_position"])) / dist(p, [0.0; 3]));
        }
        if let Some(sun) = trajectory::sun_direction(&eph, index, now) {
            sun_error = sun_error.max(dist(sun, vec3(&b["sun_direction"])));
        }
    }
    let kerbin = trajectory::body(&eph, KERBIN).ok_or_else(|| anyhow!("no Kerbin"))?;
    let angle = nova_server::world::meridian(kerbin, now);
    let turn_error = dist(vec3(&bodies["bodies"][KERBIN as usize]["meridian"]), [angle.cos(), angle.sin(), 0.0]);
    // At the space centre KSP turns the bodies a frame or a few after its
    // clock, on a busy machine up to a second: 3e-4 rad of Kerbin's turn.
    let near = if status(ctx)?["scene"] == "FLIGHT" { 1e-9 } else { 5e-4 };
    ctx.check(place_error < near && sun_error < near, format!("{what}: the bodies and the Sun are where the server has them ({place_error:.1e} of their distance, {sun_error:.1e} rad)"))?;
    ctx.check(turn_error < near, format!("{what}: Kerbin is turned as the server has it ({turn_error:.1e} rad)"))?;
    // KSP has no vessels at the space centre.
    if status(ctx)?["scene"] != "FLIGHT" {
        return Ok(());
    }
    // Asked for anew: the server drops a topic connection that is silent.
    let mut ui = subscribe_all(ctx, &[ghost])?;
    let (ghost_m, _) = disagreement(ctx, &mut ui, ghost)?;
    ctx.check(ghost_m < 1.0, format!("{what}: the ghost is on the server's orbit ({ghost_m:.4} m)"))
}

fn launch(ctx: &mut Ctx) -> Result<u32> {
    let r = command_ok(ctx, "launch", "launch", json!({"craft": "slice"}))?;
    arrive(ctx, "FLIGHT")?;
    Ok(f(&r["vessel"]) as u32)
}

/// Put the flown vessel `height` above Kerbin's radius over the pad as the
/// server has it now, moving with the ground.
fn over_the_pad(ctx: &mut Ctx, id: u32, height: f64) -> Result<()> {
    let bodies = nova(ctx, "bodies", json!({"uts": []}))?;
    let eph = ephemeris_of(&bodies)?;
    let kerbin = trajectory::body(&eph, KERBIN).ok_or_else(|| anyhow!("no Kerbin"))?;
    let lon = nova_server::world::meridian(kerbin, f(&bodies["ut"])) + (-74.5577f64).to_radians();
    let lat = (-0.0972f64).to_radians();
    let r = kerbin.radius + height;
    let p = [r * lat.cos() * lon.cos(), r * lat.cos() * lon.sin(), r * lat.sin()];
    let w = std::f64::consts::TAU / kerbin.rotation.period_seconds;
    command_ok(ctx, "dev_set_motion", "dev_set_motion", json!({"vessel": id, "px": p[0], "py": p[1], "pz": p[2], "vx": -w * p[1], "vy": w * p[0], "vz": 0.0, "translation_only": "true"}))?;
    Ok(())
}

/// Wait until the world turns with Kerbin, or has stopped to.
fn turning(ctx: &mut Ctx, on: bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let s = nova(ctx, "scenery", json!({}))?;
        if s["turning"] == on {
            return Ok(());
        }
        if Instant::now() > deadline {
            bail!("the world does {}turn with Kerbin", if on { "not " } else { "" });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn scenery(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let (offers, sends) = counts(ctx)?;

    ctx.step("the space centre of a new game: the scenery is offered and, the data directory having none, sent");
    new_game(ctx)?;
    let ghost = place(ctx, "Ghost", KERBIN, &circular(900_000.0, 1.0), false)?;
    let s = offered(ctx, offers)?;
    let name = s["name"].as_str().unwrap_or("").to_string();
    ctx.metric("scenery_name", &name);
    let sent = counts(ctx)?.1;
    ctx.check(sent == sends + 1.0 && name.len() == 64, format!("sent once, before any flight ({name})"))?;
    agrees(ctx, ghost, "space centre")?;
    let once = |ctx: &mut Ctx, s: &Value, what: &str| -> Result<()> {
        let sent = counts(ctx)?.1;
        ctx.check(s["name"] == name.as_str() && sent == sends + 1.0, format!("{what}: the same scenery to the bit, not sent again ({})", s["name"]))
    };

    ctx.step("a flight from the pad");
    let (offers, _) = counts(ctx)?;
    let id = launch(ctx)?;
    let s = offered(ctx, offers)?;
    once(ctx, &s, "flight")?;
    settled(ctx, id)?;
    agrees(ctx, ghost, "flight")?;

    ctx.step("a quicksave, a quickload and a revert");
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    settled(ctx, id)?;
    agrees(ctx, ghost, "quickload")?;
    command_ok(ctx, "stock_revert", "revert_to_launch", json!({}))?;
    settled(ctx, id)?;
    agrees(ctx, ghost, "revert")?;
    let s = nova(ctx, "scenery", json!({}))?;
    once(ctx, &s, "after them")?;

    ctx.step("out of the frame that turns with Kerbin, and back over the pad");
    over_the_pad(ctx, id, 250_000.0)?;
    turning(ctx, false)?;
    std::thread::sleep(Duration::from_secs(5));
    world_agrees(ctx, ghost, "above the turning frame")?;
    over_the_pad(ctx, id, 1_500.0)?;
    turning(ctx, true)?;
    std::thread::sleep(Duration::from_secs(1));
    let s = nova(ctx, "scenery", json!({}))?;
    ctx.metric("drawn_mm back over the pad", format!("worst {:.3}, pad {:.3} (up {:.3}), Kerbin at {:.6} deg", f(&s["worst_mm"]), f(&s["pad_mm"]), f(&s["pad_up_mm"]), f(&s["angle_deg"])));
    world_agrees(ctx, ghost, "back over the pad")?;
    once(ctx, &s, "back over the pad")?;

    ctx.step("launches from it, at other times of day");
    for hours in [1.7, 3.1, 40.3] {
        let (offers, _) = counts(ctx)?;
        enter(ctx, "SPACECENTER")?;
        nova(ctx, "dismiss_dialogs", json!({}))?;
        let until = f(&status(ctx)?["ut"]) + hours * 3600.0;
        warp_until(ctx, 6, until, 180)?;
        let s = offered(ctx, offers)?;
        once(ctx, &s, "space centre")?;
        agrees(ctx, ghost, &format!("space centre {hours} h on"))?;
        let (offers, _) = counts(ctx)?;
        // Onto a pad with the last craft still on it: no waiting for this
        // one to come to rest against it.
        launch(ctx)?;
        let s = offered(ctx, offers)?;
        once(ctx, &s, "flight")?;
        agrees(ctx, ghost, &format!("flight {hours} h on"))?;
    }

    ctx.step("a launch pad of another level");
    enter(ctx, "SPACECENTER")?;
    let mut names = Vec::new();
    // Nova has every facility at its highest level, 2.
    for level in [0, 2] {
        let (offers, sent) = counts(ctx)?;
        nova(ctx, "eval", json!({"code": format!("foreach (var pad in ScenarioUpgradeableFacilities.protoUpgradeables[\"SpaceCenter/LaunchPad\"].facilityRefs) pad.SetLevel({level});")}))?;
        std::thread::sleep(Duration::from_secs(1));
        nova(ctx, "scenery", json!({"again": "true"}))?;
        let s = offered(ctx, offers)?;
        names.push(s["name"].as_str().unwrap_or("").to_string());
        let (_, now) = counts(ctx)?;
        ctx.check(now == sent + 1.0, format!("level {level}: sent, once ({})", s["name"]))?;
        ctx.check(f(&s["worst_mm"]) < DRAWN_MM, format!("level {level}: drawn where the server has it, within {:.3} mm", f(&s["worst_mm"])))?;
    }
    ctx.check(names[0] != name && names[1] == name, "another pad is other scenery, and the first one again what it was")?;
    finish(ctx, log_from, warnings)
}

fn again(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let (offers, sends) = counts(ctx)?;
    ctx.step("the space centre of another KSP, two frames a second: what stock builds over frames is waited for");
    let rate = nova(ctx, "eval", json!({"code": "Application.targetFrameRate"}))?;
    let rate: i64 = rate["json"].as_str().and_then(|r| r.trim().parse().ok()).ok_or_else(|| anyhow!("no frame rate: {rate}"))?;
    nova(ctx, "eval", json!({"code": "Application.targetFrameRate = 2;"}))?;
    new_game(ctx)?;
    let ghost = place(ctx, "Ghost", KERBIN, &circular(900_000.0, 1.0), false)?;
    let s = offered(ctx, offers)?;
    ctx.metric("scenery_name", s["name"].as_str().unwrap_or(""));
    nova(ctx, "eval", json!({"code": format!("Application.targetFrameRate = {rate};")}))?;
    std::thread::sleep(Duration::from_secs(2));
    agrees(ctx, ghost, "space centre")?;
    ctx.step("a flight of it");
    let (offers, _) = counts(ctx)?;
    let id = launch(ctx)?;
    offered(ctx, offers)?;
    settled(ctx, id)?;
    agrees(ctx, ghost, "flight")?;
    let sent = counts(ctx)?.1;
    ctx.check(sent == sends, "none sent")?;
    finish(ctx, log_from, warnings)
}
