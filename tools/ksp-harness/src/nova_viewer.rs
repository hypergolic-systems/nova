//! KSP as a viewer of the server's physics (specs/architecture.md D30,
//! D31; design 2026-12-17 server physics §5.7, §8): every vessel a packed
//! puppet placed from the server's snapshots, the ground and the pad's
//! scenery KSP's own, sent to the server (D33).
//!
//! The server's truth is what it sends: the newest snapshot (`nova
//! op=snapshot`), the topics. What KSP draws is read back from stock after
//! each frame (`nova op=placement`, `op=vessels`, `op=track`).

use crate::nova::{finish, in_physics, nova, ready, server_log_lines, server_situation, set_throttle, settled, status, surface_distance, to_pad, until_ut, vessel, wait_vessels, command_ok, f, vec3};
use crate::scenario::{Ctx, Scenario};
use anyhow::{anyhow, bail, Result};
use nova_proto::topics as tp;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "nova-pad",
        about: "launch from KSP's real pad scenery: the vessel stands still on it in the server's physics (no creep, no bounce) for a minute, through a physics-warp change and a quicksave and quickload, then lifts off (Review Focus 1)",
        run: pad,
    },
    Scenario {
        name: "nova-placement",
        about: "every frame of an ascent, through floating-origin shifts, physics warp included, stock has the puppet's root within a centimetre of the server's pose it was placed from (design §8)",
        run: placement,
    },
];

const KERBIN_MU: f64 = 3.5316e12;
/// Kerbin's sidereal day, s: its spin, in which a vessel at rest moves.
const KERBIN_DAY: f64 = 21_549.425;

/// The flown vessel's motion in the server's newest snapshot.
fn truth(ctx: &mut Ctx, id: u32) -> Result<Value> {
    let s = nova(ctx, "snapshot", json!({}))?;
    let mut m = s["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).cloned().ok_or_else(|| anyhow!("no snapshot of vessel {id}: {s}"))?;
    m["ut"] = s["ut"].clone();
    m["response"] = s["response"].clone();
    m["warp_rate"] = s["warp_rate"].clone();
    Ok(m)
}

fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// How a vessel standing on the turning ground moves against it, from a
/// snapshot: its velocity's radial part (a bounce), and its velocity
/// against the ground's under it (a creep), m/s.
fn against_ground(m: &Value) -> (f64, f64) {
    let (r, v) = (vec3(&m["position"]), vec3(&m["velocity"]));
    let n = norm(r);
    let radial = (r[0] * v[0] + r[1] * v[1] + r[2] * v[2]) / n;
    let w = 2.0 * std::f64::consts::PI / KERBIN_DAY;
    // The ground's velocity: ω ẑ × r (+Z north, the body's axis).
    let ground = [-w * r[1], w * r[0], 0.0];
    (radial, norm([v[0] - ground[0], v[1] - ground[1], v[2] - ground[2]]))
}

/// Watch the vessel stand for `secs` of game time: the largest bounce
/// (radial speed of its root) and speed against the ground the server's
/// snapshots show, and how far KSP draws it to have crept: between where
/// its root stood on average over the first and the last few seconds
/// (the rocking of #223 averages out of that).
fn stand(ctx: &mut Ctx, id: u32, secs: f64) -> Result<(f64, f64, f64, usize)> {
    let t0 = f(&status(ctx)?["ut"]);
    let (mut bounce, mut rocking, mut n) = (0.0f64, 0.0f64, 0);
    let mut drawn: Vec<(f64, Value)> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs((secs * 2.0) as u64 + 60);
    loop {
        ctx.ksp.check_alive()?;
        let m = truth(ctx, id)?;
        let (radial, against) = against_ground(&m);
        bounce = bounce.max(radial.abs());
        rocking = rocking.max(against);
        let ut = f(&m["ut"]);
        drawn.push((ut, vessel(&nova(ctx, "vessels", json!({}))?, id)?.clone()));
        n += 1;
        if ut >= t0 + secs {
            break;
        }
        if Instant::now() > deadline {
            bail!("the clock did not run {secs} s");
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let window = (secs / 6.0).min(5.0);
    let mean = |from: f64, to: f64| -> Value {
        let picked: Vec<&Value> = drawn.iter().filter(|(t, _)| *t >= from && *t <= to).map(|(_, v)| v).collect();
        let k = picked.len().max(1) as f64;
        let avg = |key: &str| picked.iter().map(|v| f(&v[key])).sum::<f64>() / k;
        json!({"latitude": avg("latitude"), "longitude": avg("longitude"), "altitude": avg("altitude")})
    };
    let last = drawn.last().map_or(t0, |d| d.0);
    let crept = surface_distance(&mean(t0, t0 + window), &mean(last - window, last));
    Ok((bounce, rocking, crept, n))
}

/// The player's warp, as stock's warp keys set it (Patches.cs 40): physics
/// warp (`physics`) or rails, at stock's `index`. Waits until the server's
/// snapshots carry the rate.
pub(crate) fn player_warp(ctx: &mut Ctx, physics: bool, index: u32, rate: f64) -> Result<Value> {
    let asked = nova(ctx, "player_warp", json!({"mode": if physics { "LOW" } else { "HIGH" }, "index": index}))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let s = nova(ctx, "snapshot", json!({}))?;
        if (f(&s["warp_rate"]) - rate).abs() < 1e-9 {
            return Ok(asked);
        }
        if Instant::now() > deadline {
            bail!("the server's clock did not go to {rate}x: {}", s["warp_rate"]);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn pad(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;

    ctx.step("the pad is KSP's own scenery, sent to the server (D33)");
    let terrain = nova(ctx, "terrain", json!({}))?;
    ctx.check(f(&terrain["scenery_sent"]) >= 1.0 && f(&terrain["below_terrain_sent"]) == 0.0, format!("KSP sent the launch site's scenery ({} look(s), {} sent) and found no vessel below its ground", terrain["scenery_looks"], terrain["scenery_sent"]))?;
    let on_pad = settled(ctx, id)?;
    let pqs = nova(ctx, "terrain", json!({"body": 1, "lat": f(&on_pad["latitude"]), "lon": f(&on_pad["longitude"])}))?;
    let above = f(&on_pad["altitude"]) - f(&pqs["pqs_m"]);
    ctx.check(above > 5.0, format!("the vessel stands on the pad, {above:.2} m above the terrain under it, not on the terrain"))?;
    let m = truth(ctx, id)?;
    ctx.check(m["response"]["contact"] == true, "the server's physics has it touching")?;

    ctx.step("a minute at rest: support equals weight, no creep, no bounce (Review Focus 1)");
    let (bounce, creep, drift, n) = stand(ctx, id, 60.0)?;
    ctx.metric("pad_rest_bounce_m_s", format!("{bounce:.2e}"));
    ctx.metric("pad_rest_creep_m_s", format!("{creep:.2e}"));
    ctx.metric("pad_rest_drift_m", format!("{drift:.4}"));
    // A rocking of cm/s at the root, 8 m up the stack (#223, the contact
    // solve), is allowed until that issue is closed.
    ctx.check(bounce < 2e-3 && creep < 0.05, format!("over {n} snapshots it never moves up or down faster than 2 mm/s ({bounce:.2e} m/s), nor against the ground faster than #223's rocking ({creep:.2e} m/s)"))?;
    ctx.check(drift < 0.01, format!("and does not creep: KSP draws its root, on average, where it stood a minute before, within a centimetre ({drift:.4} m)"))?;
    // Over two seconds the vessel's centre of mass gains the ground's
    // turning and nothing more: what holds it up is its weight. (A single
    // tick's acceleration of the root carries the rocking of #223.)
    let com = |ctx: &mut Ctx| -> Result<(f64, [f64; 3], [f64; 3])> {
        let s = nova(ctx, "snapshot", json!({}))?;
        let m = s["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).cloned().ok_or_else(|| anyhow!("no snapshot of vessel {id}"))?;
        let q = [f(&m["rotation"][0]), f(&m["rotation"][1]), f(&m["rotation"][2]), f(&m["rotation"][3])];
        let c = crate::nova::quat_rotate(q, vec3(&s["response"]["centre_of_mass"]));
        let (p, v, w) = (vec3(&m["position"]), vec3(&m["velocity"]), vec3(&m["angular_velocity"]));
        let spin = [w[1] * c[2] - w[2] * c[1], w[2] * c[0] - w[0] * c[2], w[0] * c[1] - w[1] * c[0]];
        Ok((f(&s["ut"]), [0, 1, 2].map(|i| p[i] + c[i]), [0, 1, 2].map(|i| v[i] + spin[i])))
    };
    let (t0, p0, v0) = com(ctx)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let (t1, p1, v1) = loop {
        std::thread::sleep(Duration::from_millis(100));
        let c = com(ctx)?;
        if c.0 >= t0 + 2.0 {
            break c;
        }
        if Instant::now() > deadline {
            bail!("the clock did not run two seconds");
        }
    };
    let w = 2.0 * std::f64::consts::PI / KERBIN_DAY;
    let mid = [0, 1, 2].map(|i| (p0[i] + p1[i]) / 2.0);
    let centripetal = [-w * w * mid[0], -w * w * mid[1], 0.0];
    let a = [0, 1, 2].map(|i| (v1[i] - v0[i]) / (t1 - t0));
    let off = norm([a[0] - centripetal[0], a[1] - centripetal[1], a[2] - centripetal[2]]);
    let g = KERBIN_MU / norm(mid).powi(2);
    ctx.check(off < 0.01 * g, format!("its centre of mass gains over two seconds only the ground's turning ({off:.2e} m/s² off it; gravity is {g:.2}): support equals weight"))?;

    ctx.step("physics warp at 4x and back, asked as the player asks (SetWarp)");
    let before = f(&status(ctx)?["set_warps_sent"]);
    let asked = player_warp(ctx, true, 3, 4.0)?;
    ctx.check(asked["asked"] == 1, "the warp key asked the server once")?;
    let (bounce, creep, drift, _) = stand(ctx, id, 40.0)?;
    ctx.metric("pad_warp_creep_m_s", format!("{creep:.2e}"));
    ctx.check(bounce < 2e-3 && creep < 0.05 && drift < 0.01, format!("at 4x it stands as still ({bounce:.2e} m/s up or down, {creep:.2e} m/s at all, drawn {drift:.4} m from where it stood)"))?;
    player_warp(ctx, true, 0, 1.0)?;
    let sent = f(&status(ctx)?["set_warps_sent"]) - before;
    ctx.check(sent == 2.0, format!("two warp changes, two SetWarp commands ({sent})"))?;
    let (bounce, creep, drift, _) = stand(ctx, id, 5.0)?;
    ctx.check(bounce < 2e-3 && creep < 0.05 && drift < 0.01, format!("and back at 1x, still ({bounce:.2e} m/s, {creep:.2e} m/s, {drift:.4} m)"))?;

    ctx.step("a quicksave and a quickload on the pad");
    let saved = vessel(&nova(ctx, "vessels", json!({}))?, id)?.clone();
    let epoch = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    std::thread::sleep(Duration::from_secs(2));
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    crate::nova::wait_status(ctx, "the quickload's world", 30, |s| s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    ctx.wait(&["flight_ready==true"], 60)?;
    let back = vessel(&nova(ctx, "vessels", json!({}))?, id)?.clone();
    let moved = surface_distance(&back, &saved);
    ctx.check(moved < 0.01, format!("it comes back where it was saved ({moved:.4} m)"))?;
    let (bounce, creep, drift, _) = stand(ctx, id, 20.0)?;
    ctx.metric("pad_after_quickload_creep_m_s", format!("{creep:.2e}"));
    ctx.check(bounce < 2e-3 && creep < 0.05 && drift < 0.01, format!("and stands as still after it: its ground came back with the world ({bounce:.2e} m/s, {creep:.2e} m/s, {drift:.4} m)"))?;

    ctx.step("lift-off from the pad");
    crate::nova::switch(ctx, id, "SAS", true)?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let t0 = f(&status(ctx)?["ut"]);
    until_ut(ctx, t0 + 8.0)?;
    let up = vessel(&nova(ctx, "vessels", json!({}))?, id)?.clone();
    let climbed = f(&up["altitude"]) - f(&back["altitude"]);
    let situation = server_situation(ctx, id)?;
    ctx.check(climbed > 50.0 && situation == tp::Situation::Flying, format!("it climbs off the pad: {climbed:.1} m in 8 s, flying ({situation:?})"))?;
    finish(ctx, log_from, warnings)
}

fn placement(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    settled(ctx, id)?;

    ctx.step("an ascent under SAS: the booster, then the upper stage at 4x physics warp, straight up");
    crate::nova::switch(ctx, id, "SAS", true)?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let code = "var o = FloatingOrigin.Offset; new double[] { o.x, o.y, o.z, Krakensbane.GetFrameVelocity().magnitude }";
    let (mut worst, mut readings, mut shifts, mut frame_speed, mut height) = (0.0f64, 0usize, 0usize, 0.0f64, 0.0f64);
    let mut last_offset: Option<[f64; 3]> = None;
    let mut stage = 1;
    let t0 = f(&status(ctx)?["ut"]);
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut modes = std::collections::BTreeMap::<String, usize>::new();
    loop {
        ctx.ksp.check_alive()?;
        let p = nova(ctx, "placement", json!({}))?;
        if let Some(r) = p["vessels"].as_array().and_then(|a| a.iter().find(|r| f(&r["vessel"]) as u32 == id)) {
            worst = worst.max(f(&r["error_m"]));
            readings += 1;
            height = height.max(f(&r["altitude"]));
            *modes.entry(r["mode"].as_str().unwrap_or("").to_string()).or_default() += 1;
        }
        let o = crate::nova::eval_numbers(ctx, code)?;
        if o.len() == 4 {
            let offset = [o[0], o[1], o[2]];
            if last_offset.is_some_and(|l| l != offset) {
                shifts += 1;
            }
            last_offset = Some(offset);
            frame_speed = frame_speed.max(o[3]);
        }
        let ut = f(&status(ctx)?["ut"]);
        // The booster is spent after about 30 s: the decoupler, then the
        // upper engine, at 4x.
        if stage == 1 && ut > t0 + 31.0 {
            command_ok(ctx, "stage", "stage", json!({}))?;
            command_ok(ctx, "stage", "stage", json!({}))?;
            player_warp(ctx, true, 3, 4.0)?;
            stage = 3;
        }
        if stage == 3 && ut > t0 + 31.0 + 30.0 {
            break;
        }
        if Instant::now() > deadline {
            bail!("the ascent took too long");
        }
    }
    player_warp(ctx, true, 0, 1.0)?;
    ctx.metric("placement_worst_error_m", format!("{worst:.4}"));
    ctx.metric("placement_readings", readings);
    ctx.metric("placement_origin_shifts", shifts);
    ctx.metric("placement_frame_velocity_max_m_s", format!("{frame_speed:.0}"));
    ctx.metric("placement_height_m", format!("{height:.0}"));
    ctx.metric("placement_modes", format!("{modes:?}"));
    ctx.check(height > 15_000.0, format!("the ascent reached {height:.0} m"))?;
    ctx.check(shifts >= 10, format!("through {shifts} shifts of KSP's floating origin"))?;
    ctx.check(readings > 200 && worst <= 0.01, format!("in {readings} frames read back after stock's own updates, the flown vessel's root is at most {worst:.4} m from the server's pose it was placed from"))?;
    let v = wait_vessels(ctx, "the flown vessel in the server's physics", 30, |v| vessel(v, id).is_ok_and(in_physics))?;
    ctx.check(vessel(&v, id)?["packed"] == true, "a packed puppet throughout")?;
    finish(ctx, log_from, warnings)
}
