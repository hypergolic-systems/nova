//! KSP as a viewer of the server's physics (specs/architecture.md D30,
//! D31; design 2026-12-17 server physics §5.7, §8): every vessel a packed
//! puppet placed from the server's snapshots, the ground and the pad's
//! scenery KSP's own, sent to the server (D33).
//!
//! The server's truth is what it sends: the newest snapshot (`nova
//! op=snapshot`), the topics. What KSP draws is read back from stock after
//! each frame (`nova op=placement`, `op=vessels`, `op=track`).

use crate::nova::{dist, eval_numbers, finish, ignite, part_ids, topics, tracked, in_physics, nova, ready, server_log_lines, server_situation, set_throttle, settled, status, surface_distance, to_pad, until_ut, vessel, wait_vessels, command_ok, f, vec3};
use crate::scenario::{Ctx, Needs, Scenario};
use anyhow::{anyhow, bail, Result};
use nova_proto::topics as tp;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "viewer/pad",
        about: "launch from KSP's real pad scenery: the vessel stands still on it in the server's physics (no creep, no bounce) for a minute, through a physics-warp change and a quicksave and quickload, then lifts off (Review Focus 1)",
        ..Scenario::ksp(Needs::PRUNED, pad)
    },
    Scenario {
        name: "viewer/placement",
        about: "every frame of an ascent, through floating-origin shifts, physics warp included, stock has the puppet's root within 2 mm of the server's pose it was placed from, beyond a constant of the read-back (design §8)",
        ..Scenario::ksp(Needs::PRUNED, placement)
    },
    Scenario {
        name: "flight/stage-hold",
        about: "staged in flight at speed, engine burning, not paused: the picture stands until the split has arrived and goes on from there, both pieces from one instant and where they were in the whole, nothing drawn going back or leaping; the same for a short pause and for lighting the next engine (architecture §5.11; with `run --rtt-ms 80` the server is a network away)",
        ..Scenario::ksp(Needs::PRUNED, stage_flight)
    },
];

const KERBIN_MU: f64 = 3.5316e12;
/// How far a vessel standing on the pad may creep in a minute, m, in the
/// server's physics and as KSP draws it. At rest it does not move at all;
/// the drawn samples scatter by 0.1 to 0.8 mm about their means.
const CREEP_M: f64 = 0.001;
/// The read-back of a puppet's root differs from the server's pose by a
/// constant: at rest on the pad, and through an ascent to 35 km and 98
/// floating-origin shifts, 9.1 to 9.7 mm due east, which is one fixed
/// angle of longitude (1.5e-8 rad) at the root's radius. It is the same
/// in every frame (the ascent's read-back less the pad's is at most 0.5
/// mm), so it is not the frame rule's: a fixed offset between the
/// meridian the puppet is placed by and the one stock's GetLongitude reads
/// it back by (#249). The frame rule is judged on what is left
/// ([`PLACEMENT_M`]); the constant is bounded on its own.
const READ_BACK_CONSTANT_M: f64 = 0.02;
/// The frame rule's own error: the read-back less its constant, m
/// (measured 0.5 mm at worst over 1498 frames).
const PLACEMENT_M: f64 = 0.002;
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

/// How a vessel stood, watched for a while ([`stand`]).
struct Stood {
    /// The largest radial speed of its root, m/s (a bounce).
    bounce: f64,
    /// The largest speed of its root against the ground, m/s (#223's
    /// rocking, or a creep).
    rocking: f64,
    /// How far KSP draws it to have crept: between where its root was
    /// drawn on average over the first and over the last few seconds, m.
    drawn: f64,
    /// The same of the server's own root positions (its snapshots, turned
    /// back with the ground to the first one's UT), m: the creep itself,
    /// with nothing of the drawing in it.
    truth: f64,
    /// The farthest one drawn sample is from its window's mean, m: how
    /// much the sampled rocking and the drawing scatter a mean of samples.
    scatter: f64,
    /// Snapshots read.
    n: usize,
}

/// Watch the vessel stand for `secs` of game time: its bounce and speed
/// against the ground from the server's snapshots, and how far it crept
/// between the first and the last few seconds, as KSP draws it and as the
/// server has it (the rocking of #223 averages out of both).
fn stand(ctx: &mut Ctx, id: u32, secs: f64) -> Result<Stood> {
    let t0 = f(&status(ctx)?["ut"]);
    let (mut bounce, mut rocking, mut n) = (0.0f64, 0.0f64, 0);
    let mut drawn: Vec<(f64, Value)> = Vec::new();
    let mut server: Vec<(f64, [f64; 3])> = Vec::new();
    let w = 2.0 * std::f64::consts::PI / KERBIN_DAY;
    let deadline = Instant::now() + Duration::from_secs((secs * 2.0) as u64 + 60);
    loop {
        ctx.ksp.check_alive()?;
        let m = truth(ctx, id)?;
        let (radial, against) = against_ground(&m);
        bounce = bounce.max(radial.abs());
        rocking = rocking.max(against);
        let ut = f(&m["ut"]);
        // Turned back about the body's axis to t0: where it stood on the
        // ground, in one frame.
        let (p, a) = (vec3(&m["position"]), -w * (ut - t0));
        server.push((ut, [a.cos() * p[0] - a.sin() * p[1], a.sin() * p[0] + a.cos() * p[1], p[2]]));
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
    let last = drawn.last().map_or(t0, |d| d.0);
    let picked = |from: f64, to: f64| -> Vec<&Value> { drawn.iter().filter(|(t, _)| *t >= from && *t <= to).map(|(_, v)| v).collect() };
    let mean = |picked: &[&Value]| -> Value {
        let k = picked.len().max(1) as f64;
        let avg = |key: &str| picked.iter().map(|v| f(&v[key])).sum::<f64>() / k;
        json!({"latitude": avg("latitude"), "longitude": avg("longitude"), "altitude": avg("altitude")})
    };
    let (first, end) = (picked(t0, t0 + window), picked(last - window, last));
    let (m0, m1) = (mean(&first), mean(&end));
    let scatter = first.iter().map(|v| surface_distance(v, &m0)).chain(end.iter().map(|v| surface_distance(v, &m1))).fold(0.0f64, f64::max);
    let server_mean = |from: f64, to: f64| -> [f64; 3] {
        let picked: Vec<[f64; 3]> = server.iter().filter(|(t, _)| *t >= from && *t <= to).map(|(_, p)| *p).collect();
        let k = picked.len().max(1) as f64;
        [0, 1, 2].map(|i| picked.iter().map(|p| p[i]).sum::<f64>() / k)
    };
    let (s0, s1) = (server_mean(t0, t0 + window), server_mean(last - window, last));
    Ok(Stood { bounce, rocking, drawn: surface_distance(&m0, &m1), truth: norm([s1[0] - s0[0], s1[1] - s0[1], s1[2] - s0[2]]), scatter, n })
}

fn stood_metrics(ctx: &mut Ctx, what: &str, st: &Stood) {
    ctx.metric(&format!("{what}_bounce_m_s"), format!("{:.2e}", st.bounce));
    ctx.metric(&format!("{what}_rocking_m_s"), format!("{:.2e}", st.rocking));
    ctx.metric(&format!("{what}_creep_m"), format!("{:.4}", st.truth));
    ctx.metric(&format!("{what}_drawn_drift_m"), format!("{:.4}", st.drawn));
    ctx.metric(&format!("{what}_drawn_scatter_m"), format!("{:.4}", st.scatter));
}

/// It did not creep: the server's own root, on average, within
/// [`CREEP_M`] of where it stood (Review Focus 1), and KSP draws what the
/// server has.
fn still(ctx: &mut Ctx, st: &Stood, what: &str) -> Result<()> {
    ctx.check(st.truth < CREEP_M, format!("{what}: in the server's physics within {CREEP_M} m ({:.4} m)", st.truth))?;
    ctx.check(st.drawn < CREEP_M && (st.drawn - st.truth).abs() < 0.002, format!("{what}: as KSP draws it, {:.4} m, which is the server's within 2 mm (samples scattered {:.4} m about their means)", st.drawn, st.scatter))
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
    ctx.check(f(&terrain["scenery_offered"]) >= 1.0 && f(&terrain["below_terrain_sent"]) == 0.0, format!("KSP offered the launch site's scenery ({} look(s), {} sent) and found no vessel below its ground", terrain["scenery_looks"], terrain["scenery_sent"]))?;
    let on_pad = settled(ctx, id)?;
    let pqs = nova(ctx, "terrain", json!({"body": 1, "lat": f(&on_pad["latitude"]), "lon": f(&on_pad["longitude"])}))?;
    let above = f(&on_pad["altitude"]) - f(&pqs["pqs_m"]);
    ctx.check(above > 5.0, format!("the vessel stands on the pad, {above:.2} m above the terrain under it, not on the terrain"))?;
    let m = truth(ctx, id)?;
    ctx.check(m["response"]["contact"] == true, "the server's physics has it touching")?;

    ctx.step("a minute at rest: support equals weight, no creep, no bounce (Review Focus 1)");
    let st = stand(ctx, id, 60.0)?;
    stood_metrics(ctx, "pad_rest", &st);
    // A rocking of cm/s at the root, 8 m up the stack (#223, the contact
    // solve), is allowed until that issue is closed.
    ctx.check(st.bounce < 2e-3 && st.rocking < 0.05, format!("over {} snapshots it never moves up or down faster than 2 mm/s ({:.2e} m/s), nor against the ground faster than #223's rocking ({:.2e} m/s)", st.n, st.bounce, st.rocking))?;
    still(ctx, &st, "and does not creep: on average its root stands where it stood a minute before")?;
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
    let st = stand(ctx, id, 40.0)?;
    stood_metrics(ctx, "pad_warp", &st);
    ctx.check(st.bounce < 2e-3 && st.rocking < 0.05, format!("at 4x it stands as still ({:.2e} m/s up or down, {:.2e} m/s at all)", st.bounce, st.rocking))?;
    still(ctx, &st, "and where it stood")?;
    player_warp(ctx, true, 0, 1.0)?;
    let sent = f(&status(ctx)?["set_warps_sent"]) - before;
    ctx.check(sent == 2.0, format!("two warp changes, two SetWarp commands ({sent})"))?;
    let st = stand(ctx, id, 5.0)?;
    stood_metrics(ctx, "pad_back", &st);
    ctx.check(st.bounce < 2e-3 && st.rocking < 0.05, format!("and back at 1x, still ({:.2e} m/s, {:.2e} m/s)", st.bounce, st.rocking))?;
    still(ctx, &st, "and where it stood")?;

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
    let st = stand(ctx, id, 20.0)?;
    stood_metrics(ctx, "pad_after_quickload", &st);
    ctx.check(st.bounce < 2e-3 && st.rocking < 0.05, format!("and stands as still after it: its ground came back with the world ({:.2e} m/s, {:.2e} m/s)", st.bounce, st.rocking))?;
    still(ctx, &st, "and where it stood")?;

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

    ctx.step("on the pad: stock's read-back against the placed pose, at rest");
    let mut rest: Vec<[f64; 3]> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while rest.len() < 50 {
        if let Some(r) = placement_of(&nova(ctx, "placement", json!({}))?, id) {
            rest.push(read_back_error(&r));
        }
        if Instant::now() > deadline {
            bail!("no read-back on the pad");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let k = rest.len() as f64;
    let base = [0, 1, 2].map(|i| rest.iter().map(|e| e[i]).sum::<f64>() / k);
    let rest_worst = rest.iter().map(|e| norm(*e)).fold(0.0f64, f64::max);
    ctx.metric("placement_pad_error_mean_neu_m", format!("{:.4} {:.4} {:.4}", base[0], base[1], base[2]));
    ctx.metric("placement_pad_error_worst_m", format!("{rest_worst:.4}"));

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
    let mut errors: Vec<(f64, [f64; 3], String)> = Vec::new();
    loop {
        ctx.ksp.check_alive()?;
        let p = nova(ctx, "placement", json!({}))?;
        if let Some(r) = placement_of(&p, id) {
            worst = worst.max(f(&r["error_m"]));
            readings += 1;
            height = height.max(f(&r["altitude"]));
            let mode = r["mode"].as_str().unwrap_or("").to_string();
            errors.push((f(&r["altitude"]), read_back_error(&r), mode.clone()));
            *modes.entry(mode).or_default() += 1;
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
    // The read-back's error, less its mean at rest on the pad (a constant
    // of stock's read-back, not of the placing), over the ascent.
    let mut off: Vec<f64> = errors.iter().map(|(_, e, _)| norm([e[0] - base[0], e[1] - base[1], e[2] - base[2]])).collect();
    off.sort_by(f64::total_cmp);
    let pct = |q: f64| off.get(((off.len() as f64 - 1.0) * q).round() as usize).copied().unwrap_or(f64::NAN);
    ctx.metric("placement_less_rest_p50_p99_max_m", format!("{:.4} {:.4} {:.4}", pct(0.5), pct(0.99), pct(1.0)));
    let mut raw: Vec<f64> = errors.iter().map(|(_, e, _)| norm(*e)).collect();
    raw.sort_by(f64::total_cmp);
    let rpct = |q: f64| raw.get(((raw.len() as f64 - 1.0) * q).round() as usize).copied().unwrap_or(f64::NAN);
    ctx.metric("placement_p50_p99_max_m", format!("{:.4} {:.4} {:.4}", rpct(0.5), rpct(0.99), rpct(1.0)));
    for band in [0.0, 1_000.0, 5_000.0, 15_000.0] {
        let worst_in = errors.iter().filter(|(a, _, _)| *a >= band).map(|(_, e, _)| norm(*e)).fold(0.0f64, f64::max);
        ctx.metric(&format!("placement_worst_above_{band:.0}_m"), format!("{worst_in:.4}"));
    }
    let worst_neu = errors.iter().max_by(|a, b| norm(a.1).total_cmp(&norm(b.1))).map(|(a, e, m)| format!("{:.4} {:.4} {:.4} at {a:.0} m, {m}", e[0], e[1], e[2])).unwrap_or_default();
    ctx.metric("placement_worst_neu", worst_neu);
    ctx.check(height > 15_000.0, format!("the ascent reached {height:.0} m"))?;
    ctx.check(shifts >= 10, format!("through {shifts} shifts of KSP's floating origin"))?;
    ctx.check(norm(base) < READ_BACK_CONSTANT_M, format!("at rest on the pad stock reads the root back {:.4} m from the server's pose (north, east, up: {:.4} {:.4} {:.4}): a constant of the read-back (#249), within {READ_BACK_CONSTANT_M} m", norm(base), base[0], base[1], base[2]))?;
    ctx.check(readings > 200 && pct(1.0) <= PLACEMENT_M, format!("in {readings} frames read back after stock's own updates, the flown vessel's root is at most {:.4} m from the server's pose it was placed from beyond that constant ({worst:.4} m with it)", pct(1.0)))?;
    let v = wait_vessels(ctx, "the flown vessel in the server's physics", 30, |v| vessel(v, id).is_ok_and(in_physics))?;
    ctx.check(vessel(&v, id)?["packed"] == true, "a packed puppet throughout")?;
    finish(ctx, log_from, warnings)
}

/// A vessel's row of `op=placement`.
pub(crate) fn placement_of(p: &Value, id: u32) -> Option<Value> {
    p["vessels"].as_array().and_then(|a| a.iter().find(|r| f(&r["vessel"]) as u32 == id)).cloned()
}

/// Stock's read-back of a puppet's root less where the server's pose it
/// was placed from is: north, east and up, m.
pub(crate) fn read_back_error(r: &Value) -> [f64; 3] {
    let radius = 600_000.0 + f(&r["altitude"]);
    let lat = f(&r["latitude"]).to_radians();
    let mut dlon = f(&r["longitude"]) - f(&r["server_longitude"]);
    dlon -= 360.0 * (dlon / 360.0).round();
    [
        (f(&r["latitude"]) - f(&r["server_latitude"])).to_radians() * radius,
        dlon.to_radians() * radius * lat.cos(),
        f(&r["altitude"]) - f(&r["server_altitude"]),
    ]
}

// ---- Staging in flight --------------------------------------------------------

/// How one vessel was drawn, frame by frame (`op=track`).
#[derive(Debug, Default)]
pub(crate) struct DrawnMotion {
    pub frames: usize,
    /// Frames KSP drew after its first without placing it, those in which
    /// the picture stood left out.
    pub missed: usize,
    /// The farthest a frame drew it back along its velocity, m, and the
    /// largest step back of the time it was drawn at, s.
    back_m: f64,
    pub back_s: f64,
    /// The farthest a frame carried it beyond what its velocity makes of
    /// the real time since the last, m.
    leap_m: f64,
    /// The farthest a frame drew it off where it can have come from the
    /// last in the time between the two as drawn, m: from where the last
    /// one's velocity carries it to where its own does. (A piece braked by
    /// the air at 14 g changes by 7 m/s in a loaded machine's frame.) In a
    /// frame longer than a 60th of a second, per 60th: what is eased away
    /// goes by the wall, so a long frame shows more of it at once.
    pub path_m: f64,
    /// The farthest anything was drawn past the newest snapshot there had
    /// been the frame before, s: what a frame's arrivals can contradict. Of
    /// every vessel, since a new piece takes over what the whole it was part
    /// of had wrong.
    pub ahead_s: f64,
    /// The longest it stood, ms.
    stood_ms: f64,
}

/// What `op=track` recorded: every pose a puppet was placed at, and every
/// frame KSP drew with whether the picture stood in it.
pub(crate) struct Tracked {
    pub poses: Value,
    pub frames: Value,
}

impl DrawnMotion {
    /// Drawn in every frame KSP drew from its first on, however few those
    /// were: a machine short of time draws fewer and leaves none out.
    pub fn every_frame(&self) -> bool {
        self.frames > 1 && self.missed == 0
    }

    /// How far off its path a frame may draw it, m (as `path_m`). What is
    /// drawn past the newest snapshot cannot know that an engine has gone
    /// or that a piece alone is braked by the air: it is wrong by half
    /// that change of acceleration times the square of how far it is past,
    /// and that is eased away with a half-life of 60 ms, a sixth of it in a
    /// 60th of a second. 5 cm more for the rest.
    pub fn may_be_off(&self, unforeseen_m_s2: f64) -> f64 {
        let eased = 1.0 - 0.5f64.powf(1.0 / 60.0 / 0.06);
        0.05 + eased * 0.5 * unforeseen_m_s2 * self.ahead_s * self.ahead_s
    }
}

/// The change of acceleration `flight/stage-hold` makes, m/s²: staged at 330
/// m/s with the engine burning, the light upper piece goes from the whole's
/// 10 to 145, its share of the air's drag no longer the whole's.
const UNFORESEEN_M_S2: f64 = 140.0;

/// `vessel`'s frames from `from_ut` on. Frames about different bodies are
/// not compared.
pub(crate) fn drawn_motion(tracked: &Tracked, vessel: u32, from_ut: f64) -> DrawnMotion {
    let Tracked { poses: tracked, frames } = tracked;
    let path: Vec<&Value> = tracked.as_array().into_iter().flatten().filter(|t| f(&t["vessel"]) as u32 == vessel && f(&t["ut"]) >= from_ut).collect();
    let mut m = DrawnMotion { frames: path.len(), ..Default::default() };
    let drawn: std::collections::BTreeSet<i64> = path.iter().filter_map(|t| t["frame"].as_i64()).collect();
    let first = drawn.first().copied().unwrap_or(i64::MAX);
    m.missed = frames.as_array().into_iter().flatten().filter(|k| k["stands"] == false).filter_map(|k| k["frame"].as_i64()).filter(|k| *k > first && !drawn.contains(k)).count();
    let all: Vec<&Value> = tracked.as_array().into_iter().flatten().filter(|t| f(&t["ut"]) >= from_ut).collect();
    for t in &all {
        // The frame before's: frames are in order, a frame's vessels together.
        let known = all.iter().rev().find(|k| f(&k["frame"]) < f(&t["frame"]));
        m.ahead_s = m.ahead_s.max(f(&t["ut"]) - f(&known.unwrap_or(t)["newest_ut"]));
    }
    let mut stood_since = path.first().map_or(0.0, |t| f(&t["real"]));
    for w in path.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a["body"] != b["body"] {
            continue;
        }
        let (p, q, v) = (vec3(&a["position"]), vec3(&b["position"]), vec3(&a["velocity"]));
        let (dt, real, speed) = (f(&b["ut"]) - f(&a["ut"]), f(&b["real"]) - f(&a["real"]), norm(v));
        let along = (0..3).map(|i| (q[i] - p[i]) * v[i]).sum::<f64>() / speed.max(1e-9);
        m.back_m = m.back_m.max(-along);
        m.back_s = m.back_s.max(-dt);
        m.leap_m = m.leap_m.max(along - speed * real);
        let u = vec3(&b["velocity"]);
        let (from, to) = ([0, 1, 2].map(|i| p[i] + v[i] * dt), [0, 1, 2].map(|i| p[i] + u[i] * dt));
        let reach = dist(from, to);
        let part = (0..3).map(|i| (q[i] - from[i]) * (to[i] - from[i])).sum::<f64>() / (reach * reach).max(1e-12);
        let off = dist(q, [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * part.clamp(0.0, 1.0)));
        m.path_m = m.path_m.max(off / (real * 60.0).max(1.0));
        if dt.abs() > 1e-9 {
            stood_since = f(&b["real"]);
        }
        m.stood_ms = m.stood_ms.max((f(&b["real"]) - stood_since) * 1e3);
    }
    m
}

/// The largest step back of KSP's UT between two frames, s.
fn scene_back(tracked: &Tracked) -> f64 {
    let uts: Vec<f64> = tracked.poses.as_array().into_iter().flatten().map(|t| f(&t["scene_ut"])).collect();
    uts.windows(2).map(|w| w[0] - w[1]).fold(0.0, f64::max)
}

/// A drawn step back that is no jump of the staging, m.
/// The stage left behind presses on the piece the air brakes, a knock every
/// tick, which nothing drawn ahead of the stream foresees; what it had wrong
/// is eased away over several frames.
const DRAWN_STEP_M: f64 = 0.25;
/// Instants ease at up to one and a half times real time: beyond real time
/// by half a frame's way, and the frames of a loaded machine are uneven.
const EASED_LEAP_FRAMES_S: f64 = 0.05;
/// How much nearer or farther apart two pieces that touch may be drawn than
/// the server has them, m. The air presses the upper one on the stage below
/// it by [`PRESSED_M_S2`], which comes as knocks, one a tick: a snapshot may
/// be a knock short, 1.8 m/s, and a picture goes on from it for about 0.06 s.
const PIECES_OFF_M: f64 = 0.12;
/// How much harder the air brakes the upper piece than the stage it has just
/// left, m/s², until they meet.
const PRESSED_M_S2: f64 = 92.0;
/// How fast they close as they meet, m/s: the 0.10 m the joint left between
/// them, at that acceleration.
const MEETING_M_S: f64 = 4.3;

/// A frame that drew both pieces.
struct Apart {
    drawn_m: f64,
    /// As the server had them at the UT they are drawn at.
    server_m: f64,
    /// How far this frame, or one since the first, was drawn past a snapshot
    /// from before they met, s. (The first may not be at all: the hold lasts
    /// until its instant is known.)
    past_s: f64,
}

impl Apart {
    fn off_m(&self) -> f64 {
        (self.drawn_m - self.server_m).abs()
    }

    /// How far off it may be: what goes on from a snapshot before they met
    /// goes on closing, for the stream has not yet said that they stop.
    fn may_be_off(&self) -> f64 {
        PIECES_OFF_M + MEETING_M_S * self.past_s + 0.5 * PRESSED_M_S2 * self.past_s * self.past_s
    }
}

/// The frames that drew both pieces, how far apart as drawn and as the
/// server had them at that UT, between the two snapshots around it
/// (`op=heard`). Frames past the last snapshot heard are left out.
fn pieces_apart(tracked: &Value, heard: &Value, a: u32, b: u32) -> Vec<Apart> {
    let gap = |x: &Value, y: &Value| dist(vec3(&x["position"]), vec3(&y["position"]));
    let server: Vec<(f64, f64)> = heard
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let of = |id: u32| s["vessels"].as_array()?.iter().find(|m| f(&m["vessel"]) as u32 == id);
            Some((f(&s["ut"]), gap(of(a)?, of(b)?)))
        })
        .collect();
    // They meet within the first tenths of a second, where they are nearest.
    let start = server.first().map_or(0.0, |s| s.0);
    let met = server.iter().filter(|s| s.0 < start + 0.25).min_by(|x, y| x.1.total_cmp(&y.1)).map_or(0.0, |s| s.0);
    let frames: Vec<&Value> = tracked.as_array().into_iter().flatten().collect();
    let of = |id: u32| frames.iter().filter(move |t| f(&t["vessel"]) as u32 == id);
    let (mut known, mut past_s) = (None, 0.0f64);
    of(b)
        .filter_map(|y| {
            let x = of(a).find(|x| x["frame"] == y["frame"])?;
            let ut = f(&y["ut"]);
            // What it goes on from is what the frame before had.
            let from = known.replace(f(&y["newest_ut"]));
            if let Some(from) = from.filter(|k| *k <= met + 1e-6) {
                past_s = past_s.max(ut - from);
            }
            let w = server.windows(2).find(|w| w[0].0 <= ut && ut <= w[1].0 && w[0].0 < w[1].0)?;
            let part = (ut - w[0].0) / (w[1].0 - w[0].0);
            Some(Apart { drawn_m: gap(x, y), server_m: w[0].1 + (w[1].1 - w[0].1) * part, past_s })
        })
        .collect()
}

fn motion_metrics(ctx: &mut Ctx, what: &str, m: &DrawnMotion) {
    ctx.metric(&format!("{what}_back_m"), format!("{:.3}", m.back_m));
    ctx.metric(&format!("{what}_back_ms"), format!("{:.1}", m.back_s * 1e3));
    ctx.metric(&format!("{what}_leap_m"), format!("{:.3}", m.leap_m));
    ctx.metric(&format!("{what}_off_path_m"), format!("{:.4}", m.path_m));
    ctx.metric(&format!("{what}_stood_ms"), format!("{:.1} ({} frames)", m.stood_ms, m.frames));
}

fn smooth(ctx: &mut Ctx, what: &str, m: &DrawnMotion, speed: f64) -> Result<()> {
    ctx.check(m.every_frame(), format!("{what}: drawn in every frame KSP draws ({}, {} missed)", m.frames, m.missed))?;
    ctx.check(m.back_s < 1e-6 && m.back_m < DRAWN_STEP_M, format!("{what}: never drawn back ({:.4} m, {:.1e} s)", m.back_m, m.back_s))?;
    ctx.check(m.leap_m < EASED_LEAP_FRAMES_S * speed, format!("{what}: no leap ahead of real time ({:.2} m at {speed:.0} m/s)", m.leap_m))?;
    ctx.check(m.path_m < m.may_be_off(UNFORESEEN_M_S2), format!("{what}: every frame on the path of the last ({:.4} m; {:.3} m for a picture {:.3} s past the stream)", m.path_m, m.may_be_off(UNFORESEEN_M_S2), m.ahead_s))
}

/// Track what is drawn while `act` is done and for two seconds after.
fn watched(ctx: &mut Ctx, what: &str, act: impl FnOnce(&mut Ctx) -> Result<()>) -> Result<Tracked> {
    nova(ctx, "track", json!({"on": true}))?;
    std::thread::sleep(Duration::from_millis(300));
    act(ctx)?;
    std::thread::sleep(Duration::from_secs(2));
    nova(ctx, "track", json!({"on": false}))?;
    tracked(ctx, what)
}

fn stage_flight(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let before = nova(ctx, "vessels", json!({}))?;
    let ids = part_ids(vessel(&before, id)?);
    let (decoupler, booster_tank) = (ids[4], ids[5]);
    let code = format!("var v = FlightGlobals.ActiveVessel; Part d = null; foreach (Part p in v.parts) if (p.persistentId == {decoupler}u) d = p; new double[] {{ (d.transform.position - v.rootPart.transform.position).magnitude }}");
    let rest_gap = eval_numbers(ctx, &code)?.first().copied().ok_or_else(|| anyhow!("KSP did not say where the decoupler is"))?;

    ctx.step("climb on the booster to a few hundred m/s");
    let mut ui = topics(ctx, &[(tp::TopicKind::VesselTanks, id)])?;
    ignite(ctx, &mut ui, id, booster_tank)?;
    drop(ui);
    let deadline = Instant::now() + Duration::from_secs(120);
    let speed = loop {
        ctx.ksp.check_alive()?;
        let m = truth(ctx, id)?;
        if against_ground(&m).1 > 250.0 {
            break norm(vec3(&m["velocity"]));
        }
        if Instant::now() > deadline {
            bail!("the vessel did not reach 250 m/s: {m}");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    ctx.metric("speed_m_s", format!("{speed:.0}"));

    ctx.step("a short pause: everything goes on from where it stood");
    let paused = watched(ctx, "pause", |ctx| {
        ctx.call("pause", json!({"on": true}))?;
        std::thread::sleep(Duration::from_millis(150));
        ctx.call("pause", json!({"on": false}))?;
        Ok(())
    })?;
    let m = drawn_motion(&paused, id, 0.0);
    motion_metrics(ctx, "pause_flown", &m);
    ctx.metric("pause_ksp_ut_back_ms", format!("{:.2}", scene_back(&paused) * 1e3));

    ctx.step("the decoupler staged with the booster burning");
    let split = watched(ctx, "split", |ctx| command_ok(ctx, "stage", "stage", json!({})).map(drop))?;
    let heard = nova(ctx, "heard", json!({}))?;
    std::fs::write(ctx.report.dir.join("heard-split.json"), heard.to_string())?;
    let v = nova(ctx, "vessels", json!({}))?;
    let piece = v["vessels"].as_array().into_iter().flatten().find(|x| x["id"] != id).map(|x| f(&x["id"]) as u32).ok_or_else(|| anyhow!("no second vessel: {v}"))?;
    let (upper, lower) = (drawn_motion(&split, id, 0.0), drawn_motion(&split, piece, 0.0));
    motion_metrics(ctx, "split_flown", &upper);
    motion_metrics(ctx, "split_other", &lower);
    ctx.metric("split_ksp_ut_back_ms", format!("{:.2}", scene_back(&split) * 1e3));
    let hold = nova(ctx, "placement", json!({}))?;
    ctx.metric("split_hold_ms", format!("{:.1}", f(&hold["last_hold_ms"])));
    // The first frame that drew both, and the last.
    let entries: Vec<&Value> = split.poses.as_array().into_iter().flatten().collect();
    let pair = |e: &&&Value| entries.iter().find(|o| o["frame"] == e["frame"] && f(&o["vessel"]) as u32 == id).copied();
    let apart = |e: &Value, o: &Value| (dist(vec3(&e["position"]), vec3(&o["position"])), (f(&e["ut"]) - f(&o["ut"])).abs() * 1e3);
    let mut both = entries.iter().filter(|e| f(&e["vessel"]) as u32 == piece).filter_map(|e| pair(&e).map(|o| apart(e, o)));
    let first = both.next().ok_or_else(|| anyhow!("no frame drew both pieces"))?;
    let last = both.last().unwrap_or(first);
    ctx.metric("split_first_frame_gap_m", format!("{:.4} (in the whole {rest_gap:.4})", first.0));
    let gaps = pieces_apart(&split.poses, &heard, id, piece);
    let gap = gaps.first().ok_or_else(|| anyhow!("no frame drew both pieces between two snapshots of them"))?;
    let worst = gaps.iter().max_by(|x, y| (x.off_m() / x.may_be_off()).total_cmp(&(y.off_m() / y.may_be_off()))).unwrap_or(gap);
    ctx.metric("split_first_frame_off_server_m", format!("{:.4} (the server's {:.4})", gap.off_m(), gap.server_m));
    ctx.metric("split_worst_off_server_m", format!("{:.4} (limit {:.3}, {:.3} s past the stream; {} frames)", worst.off_m(), worst.may_be_off(), worst.past_s, gaps.len()));
    ctx.metric("split_first_frame_ut_apart_ms", format!("{:.3}", first.1));
    ctx.metric("split_after_2s_ut_apart_ms", format!("{:.3}", last.1));

    ctx.step("the upper engine lit");
    let lit = watched(ctx, "engine", |ctx| command_ok(ctx, "stage", "stage", json!({})).map(drop))?;
    let engine = drawn_motion(&lit, id, 0.0);
    motion_metrics(ctx, "light_flown", &engine);
    let after = nova(ctx, "placement", json!({}))?;
    ctx.metric("light_hold_ms", format!("{:.1}", f(&after["last_hold_ms"])));
    smooth(ctx, "the vessel through a pause", &m, speed)?;
    smooth(ctx, "the flown piece of the split", &upper, speed)?;
    smooth(ctx, "the stage left behind", &lower, speed)?;
    smooth(ctx, "the vessel as its engine lights", &engine, speed)?;
    for (what, tracked) in [("a pause", &paused), ("a split", &split), ("an engine lit", &lit)] {
        ctx.check(scene_back(tracked) < 1e-6, format!("KSP's UT never went back through {what}"))?;
    }
    ctx.check(first.1 < 1e-3 && gap.off_m() < PIECES_OFF_M, format!("both pieces are first drawn at one instant, as far apart as the server has them then ({:.3} m, {:.3} m)", gap.drawn_m, gap.server_m))?;
    ctx.check(worst.off_m() < worst.may_be_off(), format!("and as far apart as the server has them in every frame after, as far as the stream had said ({:.3} m off; limit {:.3} m, {:.3} s past a snapshot from before they met)", worst.off_m(), worst.may_be_off(), worst.past_s))?;
    ctx.check(last.1 < 1e-3, "and are still drawn at one instant two seconds later")?;
    ctx.check(f(&after["holds"]) - f(&hold["holds"]) == 1.0 && after["holds_timed_out"] == hold["holds_timed_out"], "each stage was held once, and ended by its answer")?;
    set_throttle(ctx, 0.0)?;
    finish(ctx, log_from, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames (real s, position, velocity) along x, drawn as fast as real time.
    fn frames(path: &[(f64, f64, f64)]) -> Tracked {
        let poses = path.iter().enumerate().map(|(i, &(t, x, v))| json!({"frame": i, "vessel": 1, "body": 1, "ut": t, "newest_ut": t, "real": t, "position": [x, 0.0, 0.0], "velocity": [v, 0.0, 0.0]})).collect();
        Tracked { frames: (0..path.len()).map(|i| json!({"frame": i, "stands": false})).collect(), poses }
    }

    /// Few frames are no fault of what is drawn in them; one KSP drew
    /// without the vessel is, unless the picture stood.
    #[test]
    fn a_frame_drawn_without_the_vessel_is_missed_however_many_there_are() {
        let slow = |without: &[usize], stood: &[usize]| {
            let mut t = frames(&[0.0, 0.25, 0.5, 0.75, 1.0].map(|t| (t, 300.0 * t, 300.0)));
            t.poses = t.poses.as_array().unwrap().iter().filter(|p| !without.contains(&(f(&p["frame"]) as usize))).cloned().collect();
            t.frames = (0..5).map(|i| json!({"frame": i, "stands": stood.contains(&i)})).collect();
            drawn_motion(&t, 1, 0.0)
        };
        assert!(slow(&[], &[]).every_frame());
        assert!(slow(&[0, 1], &[]).every_frame(), "before it first appears");
        assert!(slow(&[2], &[2]).every_frame(), "the picture stands");
        assert_eq!(slow(&[2, 3], &[2]).missed, 1);
        assert!(!slow(&[4], &[]).every_frame(), "gone at the end");
        assert!(!slow(&[0, 1, 2, 3, 4], &[]).every_frame(), "never drawn");
    }

    /// However fast, however hard braked and however long its frames, a
    /// piece that is where its motion has it is on its path.
    #[test]
    fn uneven_frames_of_a_braked_piece_are_no_jump() {
        let (v0, a) = (300.0, -140.0);
        let times = [0.0, 0.008, 0.016, 0.166, 0.172, 0.4, 0.41, 0.7];
        let path: Vec<_> = times.iter().map(|&t| (t, v0 * t + 0.5 * a * t * t, v0 + a * t)).collect();
        assert!(drawn_motion(&frames(&path), 1, 0.0).path_m < 1e-9);
    }

    /// A jump shows whole at an ordinary frame rate.
    #[test]
    fn a_jump_is_off_the_path() {
        let path: Vec<_> = (0..20).map(|i| i as f64 / 60.0).map(|t| (t, 300.0 * t + if t > 0.15 { 0.4 } else { 0.0 }, 300.0)).collect();
        let m = drawn_motion(&frames(&path), 1, 0.0);
        assert!((m.path_m - 0.4).abs() < 1e-6, "{m:?}");
        assert!(drawn_motion(&frames(&path), 1, 0.2).path_m < 1e-9, "before `from_ut`");
    }

    /// A picture that goes on closing while the stream is silent is excused
    /// by how long it was, and only up to the snapshot that has them meet.
    #[test]
    fn pieces_may_be_off_by_what_the_stream_had_not_said() {
        let gap = |t: f64| 1.9 - (46.0 * t * t).min(0.1);
        let motion = |id: u32, x: f64| json!({"vessel": id, "position": [x, 0.0, 0.0]});
        let heard: Value = (0..20).map(|i| i as f64 * 0.02).map(|t| json!({"ut": t, "vessels": [motion(1, 0.0), motion(2, gap(t))]})).collect();
        let tracked: Value = [(0.02, 0.02), (0.06, 0.06), (0.10, 0.06), (0.30, 0.30), (0.34, 0.30)]
            .iter()
            .enumerate()
            .flat_map(|(i, &(t, newest))| [(1, 0.0), (2, gap(t))].map(|(id, x)| json!({"frame": i, "vessel": id, "ut": t, "newest_ut": newest, "position": [x, 0.0, 0.0]})))
            .collect();
        let past: Vec<f64> = pieces_apart(&tracked, &heard, 1, 2).iter().map(|g| g.past_s).collect();
        // They meet at 0.047 s, in the snapshot at 0.06.
        for (got, expected) in past.iter().zip([0.0, 0.04, 0.04, 0.24, 0.24]) {
            assert!((got - expected).abs() < 1e-9, "{past:?}");
        }
    }

    /// Pieces are held against the server's at the UT they are drawn at,
    /// not at the split's: what has truly parted since is no fault.
    #[test]
    fn pieces_are_compared_at_the_instant_they_are_drawn_at() {
        let motion = |id: u32, x: f64| json!({"vessel": id, "position": [x, 0.0, 0.0]});
        let heard: Value = (0..10).map(|i| i as f64 * 0.02).map(|t| json!({"ut": t, "vessels": [motion(1, 300.0 * t), motion(2, 290.0 * t - 2.0)]})).collect();
        let tracked: Value = [0.05, 0.11, 0.3].iter().enumerate().flat_map(|(i, &t)| [(1, 300.0 * t), (2, 290.0 * t - 2.5)].map(|(id, x)| json!({"frame": i, "vessel": id, "ut": t, "newest_ut": t, "position": [x, 0.0, 0.0]}))).collect();
        let gaps = pieces_apart(&tracked, &heard, 1, 2);
        assert_eq!(gaps.len(), 2, "the last is past what was heard");
        for (Apart { drawn_m: drawn, server_m: server, .. }, t) in gaps.into_iter().zip([0.05, 0.11]) {
            assert!((server - (2.0 + 10.0 * t)).abs() < 1e-9 && (drawn - server - 0.5).abs() < 1e-9);
        }
    }
}
