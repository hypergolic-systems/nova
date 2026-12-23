//! The flight camera and the ground, as KSP draws both: on ground of Nova's
//! (NOVA_TERRAIN=nova), which has no colliders for stock's camera to find,
//! and on stock's.
//!
//! Where the camera was in every frame, and what it looked at, is read after
//! all that moves it (`nova op=camera_frames`) and kept with the run as
//! `camera-<what>.json`.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use nova_terrain::{recipe, Terrain};
use serde_json::{json, Value};

use crate::nova::{command_ok, dist, eval_numbers, f, finish, new_game, nova, ready, server_log_lines, status, vec3, wait_status, wait_vessels};
use crate::nova_fleet::{arrive, enter};
use crate::scenario::{Ctx, Needs, Scenario};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "camera/nova",
        about: "over Nova's own ground the flight camera is never under it, nor in the rock round a cave: a crash at 180 m/s and one at 700, one into a ridge and one onto the plain over the Mun's cave, both drawn through and out the other side, all round a craft standing beside a slope with the camera pitched as low as it goes, and a crash in the cave; from the crash on it looks at one place, out of the ground, without a jolt; it stays with a craft that outlives its crash, and is on another that is flown next and on one a quickload brings back, and at the crash when the map was open until then (with `--rtt-ms 80` the craft is drawn farther ahead of the server, and deeper)",
        ..Scenario::ksp(Needs { env: &[("NOVA_DEV_COMMANDS", "1"), ("NOVA_TERRAIN", "nova")], ..Needs::PRUNED }, on_novas)
    },
    Scenario {
        name: "camera/stock",
        about: "the same crashes on KSP's own ground, the switch, the quickload and the map: the camera stays above it and looks at one place, though the craft is drawn metres into it",
        ..Scenario::ksp(Needs::PRUNED, on_stocks)
    },
];

/// Plain ground some 4 km west of the launch pad, degrees.
const PLAIN: (f64, f64) = (0.0, -74.9);
/// Radians below the horizon, as far as stock lets its camera be asked for.
const LOWEST: f64 = -0.95;
/// Measured heights are of single-precision places and, of stock's ground, a
/// ray's: this much under is not under, m.
const EXACT_M: f64 = 0.05;
/// From the crash on nothing moves what the camera looks at, m, and it looks
/// the same way, degrees.
const STEADY_M: f64 = 0.5;
const STEADY_DEG: f64 = 3.0;
/// Nor does the camera itself jump, m from one frame to the next.
const STEP_M: f64 = 0.25;
/// Stock's camera is this near the centre of a craft it follows, m: it takes
/// seconds over a change of it.
const FOLLOWS_M: f64 = 5.0;
/// Deeper than this in the ground a craft is not followed (GroundLook.Deep), m.
const DEEP_M: f64 = 2.0;
/// The camera goes back to a craft that is out again by halves, one in this
/// long (GroundLook.HalfLife), s; and is there after this long.
const HALF_LIFE_S: f64 = 0.06;
const BACK_WITHIN_S: f64 = 0.4;
/// More than this and a craft is off the middle of the picture, degrees.
const OFF_CENTRE_DEG: f64 = 15.0;

/// A craft standing at a place, flown: `height_m` is of the ground there, above
/// the radius, or above the ground where the server makes it.
fn fly_at(ctx: &mut Ctx, body: u32, (latitude, longitude): (f64, f64), height_m: f64) -> Result<u32> {
    let placed = command_ok(ctx, "dev_place", "dev_place", json!({"craft": "slice", "name": "Doomed", "activate": true, "body": body, "lat": latitude, "lon": longitude, "alt": height_m}))?;
    enter(ctx, "FLIGHT")?;
    Ok(f(&placed["vessel"]) as u32)
}

fn point(ctx: &mut Ctx, pitch: f64, heading: f64, distance: f64) -> Result<Value> {
    nova(ctx, "camera", json!({"pitch": pitch, "heading": heading, "distance": distance}))
}

fn motion(ctx: &mut Ctx, id: u32) -> Result<[f64; 3]> {
    let s = nova(ctx, "snapshot", json!({}))?;
    let m = s["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).ok_or_else(|| anyhow!("no snapshot of vessel {id}"))?;
    Ok(vec3(&m["position"]))
}

/// Set the craft moving against the ground, `along` to the east and `down`,
/// from `at` (the server's inertial frame).
fn set_moving(ctx: &mut Ctx, id: u32, at: [f64; 3], day_s: f64, along: f64, down: f64) -> Result<()> {
    let r = at.iter().map(|x| x * x).sum::<f64>().sqrt();
    let up = at.map(|x| x / r);
    let flat = up[0].hypot(up[1]);
    let east = [-up[1] / flat, up[0] / flat, 0.0];
    let turning = 2.0 * std::f64::consts::PI / day_s * at[0].hypot(at[1]);
    let v = [0, 1, 2].map(|i| east[i] * (along + turning) - up[i] * down);
    command_ok(ctx, "dev_set_motion", "dev_set_motion", json!({"vessel": id, "px": at[0], "py": at[1], "pz": at[2], "vx": v[0], "vy": v[1], "vz": v[2], "translation_only": "true"}))?;
    Ok(())
}

/// What was recorded since the last call, kept with the run.
fn frames(ctx: &mut Ctx, what: &str, on: bool) -> Result<Vec<Value>> {
    let all = nova(ctx, "camera_frames", json!({"on": if on { "true" } else { "false" }}))?;
    std::fs::create_dir_all(&ctx.report.dir)?;
    std::fs::write(ctx.report.dir.join(format!("camera-{what}.json")), all.to_string())?;
    all.as_array().cloned().ok_or_else(|| anyhow!("no frames: {all}"))
}

fn line(x: &Value, crashed: f64) -> String {
    let place = |what: &str| format!("{:7.2} m{}", f(&x[format!("{what}_above")]), if x[format!("{what}_in_cave")] == true { " (cave)" } else { "" });
    format!("  {:+.3} s: camera {}, looking at {}, craft {:7.2} m", f(&x["real"]) - crashed, place("camera"), place("pivot"), x["vessel_above"].as_f64().unwrap_or(f64::NAN))
}

/// The least the camera was above the ground, m; under the plain in a cave.
fn lowest(all: &[Value]) -> f64 {
    all.iter().map(|x| f(&x["camera_above"])).fold(f64::INFINITY, f64::min)
}

/// The camera out of the ground in every frame.
fn judge_above(ctx: &mut Ctx, what: &str, all: &[Value]) {
    let height = |x: &Value| if x["camera_in_cave"] == true { f64::INFINITY } else { f(&x["camera_above"]) };
    let under = all.iter().filter(|x| !(height(x) >= -EXACT_M)).count();
    ctx.metric(&format!("{what}_frames"), all.len());
    ctx.metric(&format!("{what}_frames_under"), under);
    ctx.metric(&format!("{what}_camera_lowest_m"), format!("{:.2}", lowest(all)));
    ctx.report.judge(!all.is_empty() && under == 0, format!("{what}: the camera is out of the ground in every frame ({under} of {} under it)", all.len()));
}

/// The frame a craft that crashes is drawn deep in the ground from, or gone,
/// for good. At a touch the server may put it back over the ground; one that
/// is out of it far ahead of the server has come there through it, and is not
/// back.
fn deep_for_good(all: &[Value]) -> Option<usize> {
    const BACK_M: f64 = 10.0;
    // Heights are the plain's: how deep it is in a cave's floor only the hold
    // says.
    let deep = |x: &Value| x["alive"] == false || if x["pivot_in_cave"] == true { x["held"] == true } else { f(&x["vessel_above"]) < -DEEP_M };
    let back = all.iter().rposition(|x| !deep(x) && f(&x["ahead_m"]) < BACK_M).map_or(0, |i| i + 1);
    all[back..].iter().position(deep).map(|i| back + i).filter(|i| *i > 0)
}

/// Watch a craft that is about to crash until the flight has ended. The camera
/// has to stand still from when it is deep in the ground for good.
fn crash(ctx: &mut Ctx, what: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(40);
    while status(ctx)?["scene"] == "FLIGHT" {
        ctx.ksp.check_alive()?;
        if Instant::now() > deadline {
            bail!("the craft never crashed");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let all = frames(ctx, what, false)?;
    let hit = deep_for_good(&all);
    ctx.metric(&format!("{what}_drawn_in_the_ground"), hit.is_some());
    let Some(hit) = hit else {
        // A loaded machine draws behind the server.
        ctx.step(format!("{what}: word that the craft was gone came before it was drawn at the ground: no more to judge"));
        judge_above(ctx, what, &all);
        return arrive(ctx, "TRACKSTATION");
    };
    let at = f(&all[hit]["real"]);
    let shown: Vec<usize> = (hit.saturating_sub(4)..all.len()).collect();
    for i in shown.iter().copied().filter(|i| *i < hit + 6 || *i + 3 > all.len() || (i - hit) % 8 == 0) {
        ctx.step(line(&all[i], at));
    }
    let deepest = all[hit..].iter().filter_map(|x| x["vessel_above"].as_f64()).fold(f64::INFINITY, f64::min);
    ctx.metric(&format!("{what}_craft_drawn_lowest_m"), format!("{deepest:.2}"));
    ctx.metric(&format!("{what}_watched_after_s"), format!("{:.2}", f(&all[all.len() - 1]["real"]) - at));
    judge_above(ctx, what, &all);

    judge_steady(ctx, what, &all, hit);
    arrive(ctx, "TRACKSTATION")
}

/// The camera from frame `hit` on, the first the craft is drawn in the
/// ground in: at one place, looking one way, at one place out of the ground.
fn judge_steady(ctx: &mut Ctx, what: &str, all: &[Value], hit: usize) {
    let before = &all[hit - 1];
    let (mut moved, mut turned, mut under, mut stepped, mut off) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (i, x) in all.iter().enumerate().skip(hit) {
        let (camera, pivot, last) = (vec3(&x["camera"]), vec3(&x["pivot"]), &all[i - 1]);
        moved = moved.max(dist(pivot, vec3(&all[hit]["pivot"])));
        turned = turned.max(degrees(vec3(&x["ahead"]), vec3(&before["ahead"])));
        off = off.max(degrees(vec3(&x["ahead"]), [0, 1, 2].map(|k| pivot[k] - camera[k])));
        if i > hit {
            // With the craft gone stock draws back from the place, and only
            // back.
            let step = if x["alive"] == true { dist(camera, vec3(&last["camera"])) } else { dist(vec3(&last["camera"]), vec3(&last["pivot"])) - dist(camera, pivot) };
            stepped = stepped.max(step);
        }
        if x["pivot_in_cave"] != true {
            under = under.max(-f(&x["pivot_above"]));
        }
    }
    ctx.metric(&format!("{what}_largest_step_m"), format!("{stepped:.3}"));
    ctx.metric(&format!("{what}_off_centre_deg"), format!("{off:.2}"));
    ctx.report.judge(moved < STEADY_M && turned < STEADY_DEG, format!("{what}: from the crash on it looks at one place ({moved:.2} m) one way ({turned:.2} degrees)"));
    ctx.report.judge(stepped < STEP_M && off < STEADY_DEG, format!("{what}: the camera itself does not jolt ({stepped:.3} m from one frame to the next, the place {off:.2} degrees off the middle)"));
    ctx.report.judge(under < EXACT_M, format!("{what}: which is not under the ground ({under:.2} m)"));
}

fn degrees(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    (dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Poll the camera until it is so.
fn until(ctx: &mut Ctx, what: &str, done: impl Fn(&Value) -> bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done(&nova(ctx, "camera", json!({}))?) {
        ctx.ksp.check_alive()?;
        if Instant::now() > deadline {
            bail!("never {what}");
        }
    }
    Ok(())
}

/// The camera at the end of `all` is on the flown craft again.
fn judge_follows(ctx: &mut Ctx, what: &str, all: &[Value]) {
    let last = &all[all.len() - 1];
    let away = if last["alive"] == true { dist(vec3(&last["pivot"]), vec3(&last["craft"])) } else { f64::NAN };
    ctx.metric(&format!("{what}_looks_from_craft_m"), format!("{away:.2}"));
    ctx.report.judge(away < FOLLOWS_M && last["held"] == false, format!("{what}: the camera is on the living craft again ({away:.2} m from its centre, held: {})", last["held"]));
}

/// The camera with a craft that lives, frame by frame: every hold, and every
/// step the camera makes that the craft does not. One is allowed on the way
/// back after a hold, a share of the way that is left.
fn judge_stays(ctx: &mut Ctx, what: &str, all: &[Value]) {
    let craft = |x: &Value| vec3(&x["craft"]);
    let angle = |x: &Value| degrees(vec3(&x["ahead"]), [0, 1, 2].map(|k| craft(x)[k] - vec3(&x["camera"])[k]));
    let (mut holds, mut since): (Vec<[f64; 4]>, Option<usize>) = (Vec::new(), None);
    let (mut largest, mut over, mut off_s, mut held_s, mut late_deg, mut back) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, f64::NEG_INFINITY);
    for (i, pair) in all.windows(2).enumerate() {
        let (last, x) = (&pair[0], &pair[1]);
        let (now, dt) = (f(&x["real"]), f(&x["dt"]));
        let jump = dist(vec3(&x["camera"]), vec3(&last["camera"])) - dist(craft(x), craft(last));
        let to_go = dist(vec3(&last["pivot"]), craft(x));
        largest = largest.max(jump);
        over = over.max(jump - (1.0 - 0.5f64.powf(dt / HALF_LIFE_S)) * to_go);
        if angle(x) > OFF_CENTRE_DEG {
            off_s += dt;
        }
        if x["held"] == true {
            held_s += dt;
            back = now;
            let start = *since.get_or_insert(i + 1);
            if start == i + 1 {
                holds.push([0.0; 4]);
            }
            if let Some(h) = holds.last_mut() {
                h[0] = now - f(&all[start]["real"]);
                h[1] = h[1].max(angle(x));
                h[2] = h[2].min(f(&x["vessel_above"]));
            }
        } else {
            since = None;
            if now < back + BACK_WITHIN_S {
                if let Some(h) = holds.last_mut() {
                    h[1] = h[1].max(angle(x));
                    h[3] = h[3].max(jump);
                }
            } else {
                late_deg = late_deg.max(angle(x));
            }
        }
    }
    for h in &holds {
        ctx.step(format!("  {what}: held {:.3} s, the craft {:.0} degrees off at most and {:.2} m in the ground; the largest jump after it {:.2} m", h[0], h[1], -h[2], h[3]));
    }
    ctx.metric(&format!("{what}_holds"), holds.len());
    ctx.metric(&format!("{what}_held_s"), format!("{held_s:.3}"));
    ctx.metric(&format!("{what}_largest_jump_m"), format!("{largest:.2}"));
    ctx.metric(&format!("{what}_off_centre_s"), format!("{off_s:.3}"));
    ctx.metric(&format!("{what}_off_centre_deg"), format!("{:.1}", all.iter().map(angle).fold(0.0, f64::max)));
    let mut cost: Vec<f64> = all.iter().map(|x| f(&x["rule_us"])).collect();
    cost.sort_by(f64::total_cmp);
    ctx.metric(&format!("{what}_rule_us"), format!("{:.0} median, {:.0} at 99 %, {:.0} most", cost[cost.len() / 2], cost[cost.len() * 99 / 100], cost[cost.len() - 1]));
    ctx.report.judge(over < 1.0, format!("{what}: the camera does not jump, but for a share of the way back to the craft ({over:.2} m more than that; {largest:.2} m in all)"));
    ctx.report.judge(late_deg < OFF_CENTRE_DEG, format!("{what}: the craft is in the middle of the picture but in a hold and {BACK_WITHIN_S} s after one ({late_deg:.0} degrees off)"));
}

/// A landing too hard for all but the root, sideways, which goes on along the
/// ground, now drawn in it and now over it. Whether the root lives turns on
/// how it tumbles; the rule itself is tried by `just viewer-cases`.
fn survivor(ctx: &mut Ctx, id: u32, day_s: f64) -> Result<()> {
    ctx.step("survivor: 100 m/s along and 9 m/s down onto its engine, from 1 m");
    let at = motion(ctx, id)?;
    let r = at.iter().map(|x| x * x).sum::<f64>().sqrt();
    point(ctx, 0.2, 0.0, 20.0)?;
    frames(ctx, "survivor", true)?;
    set_moving(ctx, id, at.map(|x| x * (r + 1.0) / r), day_s, 100.0, 9.0)?;
    ctx.sample_over(7.0)?;
    let all = frames(ctx, "survivor", false)?;
    judge_above(ctx, "survivor", &all);
    let lived: Vec<Value> = all.iter().filter(|x| x["alive"] == true && f(&x["vessel"]) as u32 == id).skip(1).cloned().collect();
    ctx.metric("survivor_lived", lived.len() + 1 == all.len());
    if lived.len() + 1 == all.len() {
        judge_stays(ctx, "survivor", &lived);
    }
    if status(ctx)?["scene"] == "FLIGHT" { enter(ctx, "TRACKSTATION") } else { arrive(ctx, "TRACKSTATION") }
}

/// The flown craft crashes with another standing by, which is flown next.
fn switched(ctx: &mut Ctx, height_m: f64) -> Result<u32> {
    let place = command_ok(ctx, "dev_place", "dev_place", json!({"craft": "slice", "name": "Bystander", "body": 1, "lat": PLAIN.0 - 0.03, "lon": PLAIN.1, "alt": height_m}))?;
    let bystander = f(&place["vessel"]) as u32;
    let id = fly_at(ctx, 1, PLAIN, height_m)?;
    wait_vessels(ctx, "the bystander to be there", 60, |v| v["vessels"].as_array().is_some_and(|a| a.len() >= 2 && a.iter().all(|x| x["exists"] == true)))?;
    ctx.step("switched: a crash with another craft standing by");
    start_dive(ctx, id, "switched", CRASHES[0])?;
    wait_vessels(ctx, "the bystander to be flown", 40, |v| v["ksp_active"] == bystander)?;
    ctx.sample_over(1.5)?;
    let all = frames(ctx, "switched", false)?;
    let next = all.iter().position(|x| f(&x["vessel"]) as u32 == bystander).ok_or_else(|| anyhow!("no frame of the bystander"))?;
    judge_above(ctx, "switched", &all);
    // It may break up without ever being drawn deep.
    let doomed: Vec<Value> = all[..next].iter().filter(|x| x["alive"] == true).cloned().collect();
    match deep_for_good(&doomed) {
        Some(hit) => judge_steady(ctx, "switched", &doomed, hit),
        None => judge_stays(ctx, "switched", &doomed),
    }
    judge_follows(ctx, "switched", &all);
    Ok(bystander)
}

/// A quickload while what the camera looks at is held.
fn quickloaded(ctx: &mut Ctx, id: u32) -> Result<()> {
    ctx.step("quickloaded: a quickload with the craft in the ground");
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    let epoch = f(&status(ctx)?["epoch"]);
    start_dive(ctx, id, "quickloaded", CRASHES[0])?;
    until(ctx, "held", |c| c["held"] == true)?;
    nova(ctx, "quickload", json!({}))?;
    wait_status(ctx, "the quickload to be applied", 60, |s| s["scene"] == "FLIGHT" && s["desired_applied"] == true && f(&s["epoch"]) > epoch)?;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 120)?;
    ctx.sample_over(1.5)?;
    let all = frames(ctx, "quickloaded", false)?;
    judge_above(ctx, "quickloaded", &all);
    judge_follows(ctx, "quickloaded", &all);
    Ok(())
}

/// The map open while the craft goes 2 km and down into the ground there.
fn from_the_map(ctx: &mut Ctx, id: u32) -> Result<()> {
    ctx.step("map: the map is open until the craft is in the ground, 2 km from where the camera last had it");
    let at = motion(ctx, id)?;
    let (s, c) = (2_000.0 / 600_000.0f64).sin_cos();
    let r = at.iter().map(|x| x * x).sum::<f64>().sqrt();
    let there = [at[0] * c - at[1] * s, at[0] * s + at[1] * c, at[2]].map(|x| x * (r + 250.0) / r);
    frames(ctx, "map", true)?;
    nova(ctx, "map", json!({"open": "true"}))?;
    set_moving(ctx, id, there, KERBIN_DAY_S, 130.0, 120.0)?;
    until(ctx, "in the ground", |c| f(&c["craft_above"]) < -DEEP_M)?;
    nova(ctx, "map", json!({"open": "false"}))?;
    let deadline = Instant::now() + Duration::from_secs(40);
    while status(ctx)?["scene"] == "FLIGHT" && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let all = frames(ctx, "map", false)?;
    let back = all.iter().rposition(|x| x["map"] == true).ok_or_else(|| anyhow!("the map was never open"))? + 1;
    let held: Vec<&Value> = all[back..].iter().filter(|x| x["alive"] == true && x["held"] == true).collect();
    let away = held.iter().map(|x| dist(vec3(&x["pivot"]), vec3(&x["craft"]))).fold(0.0, f64::max);
    ctx.metric("map_frames_held_after", held.len());
    ctx.check(!held.is_empty(), "the craft was still in the ground when the map was shut")?;
    ctx.report.judge(away < 400.0, format!("map: it looks at the crash, not where it last had the craft ({away:.0} m from it)"));
    arrive(ctx, "TRACKSTATION")
}

/// Height, m; along and down, m/s.
const CRASHES: [(&str, f64, f64, f64); 2] = [("owners", 250.0, 130.0, 120.0), ("fast", 1500.0, 350.0, 600.0)];
const KERBIN_DAY_S: f64 = 21_549.425;
const MUN_DAY_S: f64 = 138_984.38;

/// Dive a craft standing on Kerbin into the ground.
fn dive(ctx: &mut Ctx, id: u32, c: (&str, f64, f64, f64)) -> Result<()> {
    start_dive(ctx, id, c.0, c)?;
    crash(ctx, c.0)
}

fn start_dive(ctx: &mut Ctx, id: u32, what: &str, (_, height, along, down): (&str, f64, f64, f64)) -> Result<()> {
    ctx.step(format!("{what}: {along} m/s along and {down} m/s down, from {height} m, the camera 20 m off"));
    let at = motion(ctx, id)?;
    let r = at.iter().map(|x| x * x).sum::<f64>().sqrt();
    point(ctx, 0.2, 0.0, 20.0)?;
    frames(ctx, what, true)?;
    set_moving(ctx, id, at.map(|x| x * (r + height) / r), KERBIN_DAY_S, along, down)
}

/// All round the craft in `steps` steps, asked to look from as low as stock
/// allows.
fn look_round(ctx: &mut Ctx, what: &str, steps: u32) -> Result<Vec<Value>> {
    let limits = point(ctx, LOWEST, 0.0, 60.0)?;
    ctx.step(format!("{what}: all round the craft, pitched as low as it goes ({limits})"));
    ctx.sample_over(0.5)?;
    frames(ctx, what, true)?;
    for i in 0..steps {
        point(ctx, LOWEST, i as f64 / steps as f64 * std::f64::consts::TAU, f64::NAN)?;
        std::thread::sleep(Duration::from_millis(150));
    }
    frames(ctx, what, false)
}

fn on_novas(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;

    let id = fly_at(ctx, 1, PLAIN, 0.0)?;
    // 45 m to the east, and steeper than any camera's fall towards it.
    command_ok(ctx, "terrain_edit", "terrain_edit", json!({"body": 1, "latitude": PLAIN.0, "longitude": PLAIN.1 + (45.0f64 / 600_000.0).to_degrees(), "shape": "mound", "radius": 35.0, "height": 30.0}))?;
    ctx.sample_over(1.0)?;
    let all = look_round(ctx, "slope", 32)?;
    judge_above(ctx, "slope", &all);
    // Into the mound: KSP draws it through and out of the far side.
    dive(ctx, id, ("ridge", 6.0, 200.0, 0.0))?;
    for c in CRASHES {
        let id = fly_at(ctx, 1, PLAIN, 0.0)?;
        dive(ctx, id, c)?;
    }
    others(ctx, 0.0)?;
    let id = fly_at(ctx, 1, (PLAIN.0 + 0.06, PLAIN.1), 0.0)?;
    survivor(ctx, id, KERBIN_DAY_S)?;
    in_the_cave(ctx)?;
    finish(ctx, log_from, warnings)
}

fn on_stocks(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    let ground = |ctx: &mut Ctx| -> Result<f64> {
        let n = eval_numbers(ctx, &format!("var home = FlightGlobals.GetHomeBody(); new double[] {{ home.pqsController.GetSurfaceHeight(home.GetRelSurfaceNVector({}, {})) - home.Radius }};", PLAIN.0, PLAIN.1))?;
        n.first().copied().ok_or_else(|| anyhow!("no height"))
    };
    let height = ground(ctx)?;
    for (i, c) in CRASHES.into_iter().enumerate() {
        let id = fly_at(ctx, 1, PLAIN, height)?;
        if i == 0 {
            // Stock's own, and not judged: at its lowest it is a metre or two
            // under the ground round it, which stock does not look at.
            let all = look_round(ctx, "level", 32)?;
            ctx.metric("level_camera_lowest_m", format!("{:.2}", lowest(&all)));
        }
        dive(ctx, id, c)?;
    }
    others(ctx, height)?;
    finish(ctx, log_from, warnings)
}

/// What becomes of the camera when the craft in the ground is not the end of
/// the flight, and with the map open.
fn others(ctx: &mut Ctx, height_m: f64) -> Result<()> {
    let bystander = switched(ctx, height_m)?;
    quickloaded(ctx, bystander)?;
    from_the_map(ctx, bystander)
}

/// A craft set down in the Mun's cave, looked round, and dropped on its floor.
fn in_the_cave(ctx: &mut Ctx) -> Result<()> {
    let mun = Terrain::new(recipe::by_name("Mun").ok_or_else(|| anyhow!("Nova has no Mun"))?, Vec::new());
    let radius = mun.planet().radius_m;
    let (sky, plain) = ((nova_terrain::MUN_CAVE_LATITUDE, nova_terrain::MUN_CAVE_LONGITUDE), 0.012);
    // Down the tube, which goes nearly east from its skylight and winds.
    let east = 100.0f64;
    let (dir, floor) = (-30..=30)
        .filter_map(|north| {
            let (la, lo) = ((sky.0 + (2.0 * north as f64 / radius).to_degrees()).to_radians(), (sky.1 + (east / radius).to_degrees()).to_radians());
            let dir = [la.cos() * lo.cos(), la.cos() * lo.sin(), la.sin()];
            let air = |h: f64| mun.is_in_volume(dir.map(|x| x * (radius + h)), 0.0);
            let top = mun.height(dir);
            let heights: Vec<f64> = (0..200).map(|i| top - 0.5 * i as f64).filter(|h| air(*h)).collect();
            Some((dir, *heights.last()?, heights.len()))
        })
        .max_by_key(|(_, _, open)| *open)
        .map(|(dir, floor, _)| (dir, floor))
        .ok_or_else(|| anyhow!("no cave there"))?;
    let id = fly_at(ctx, 2, (sky.0 + plain * 5.0, sky.1), 0.0)?;

    // Where the ground at the skylight's meridian is in the inertial frame
    // now, from where the craft stands.
    let at = motion(ctx, id)?;
    let turn = at[1].atan2(at[0]) - sky.1.to_radians();
    let place = [dir[0] * turn.cos() - dir[1] * turn.sin(), dir[0] * turn.sin() + dir[1] * turn.cos(), dir[2]].map(|x| x * (radius + floor + 15.0));
    ctx.step(format!("cave: let fall 15 m over its floor, {:.0} m under the plain", mun.height(dir) - floor));
    set_moving(ctx, id, place, MUN_DAY_S, 0.0, 0.0)?;
    until(ctx, "drawn in the cave", |c| f(&c["craft_above"]) < -10.0)?;
    let all = look_round(ctx, "cave-round", 12)?;
    judge_above(ctx, "cave-round", &all);
    let inside = all.iter().filter(|x| x["pivot_in_cave"] == true).count();
    ctx.check(inside == all.len(), format!("the craft is in the cave ({inside} of {} frames)", all.len()))?;
    ctx.step("cave: at 40 m/s onto its floor");
    point(ctx, 0.2, 0.0, 20.0)?;
    frames(ctx, "cave", true)?;
    set_moving(ctx, id, place, MUN_DAY_S, 0.0, 40.0)?;
    crash(ctx, "cave")?;

    let id = fly_at(ctx, 2, (sky.0 + plain * 5.0, sky.1), 0.0)?;
    let at = motion(ctx, id)?;
    let turn = at[1].atan2(at[0]) - sky.1.to_radians();
    let place = [dir[0] * turn.cos() - dir[1] * turn.sin(), dir[0] * turn.sin() + dir[1] * turn.cos(), dir[2]].map(|x| x * (radius + mun.height(dir) + 450.0));
    ctx.step("roof: at 600 m/s onto the plain over the cave");
    point(ctx, 0.2, 0.0, 20.0)?;
    frames(ctx, "roof", true)?;
    set_moving(ctx, id, place, MUN_DAY_S, 0.0, 600.0)?;
    crash(ctx, "roof")
}
