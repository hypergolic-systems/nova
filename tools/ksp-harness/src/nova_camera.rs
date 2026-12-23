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

use crate::nova::{command_ok, eval_numbers, f, finish, new_game, nova, ready, server_log_lines, status, vec3};
use crate::nova_fleet::{arrive, enter};
use crate::scenario::{Ctx, Needs, Scenario};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "camera/nova",
        about: "over Nova's own ground the flight camera is never under it, nor in the rock round a cave: a crash at 180 m/s and one at 700, all round a craft standing beside a slope with the camera pitched as low as it goes, and a crash in the Mun's cave; from the crash on it looks at one place, out of the ground (with `--rtt-ms 80` the craft is drawn farther ahead of the server, and deeper)",
        ..Scenario::ksp(Needs { env: &[("NOVA_DEV_COMMANDS", "1"), ("NOVA_TERRAIN", "nova")], ..Needs::PRUNED }, on_novas)
    },
    Scenario {
        name: "camera/stock",
        about: "the same crashes on KSP's own ground: the camera stays above it and looks at one place, though the craft is drawn metres into it",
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

/// Watch a craft that is about to crash until the flight has ended.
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
    // From when KSP draws it in the ground, or gone.
    let hit = all
        .iter()
        .position(|x| x["alive"] == false || x["target"] == "None" || (f(&x["vessel_above"]) < 0.0 && x["vessel_in_cave"] != true))
        .filter(|i| *i > 0)
        .ok_or_else(|| anyhow!("the craft was never drawn in the ground, nor gone"))?;
    let at = f(&all[hit]["real"]);
    let shown: Vec<usize> = (hit.saturating_sub(4)..all.len()).collect();
    for i in shown.iter().copied().filter(|i| *i < hit + 6 || *i + 3 > all.len() || (i - hit) % 8 == 0) {
        ctx.step(line(&all[i], at));
    }
    let deepest = all[hit..].iter().filter_map(|x| x["vessel_above"].as_f64()).fold(f64::INFINITY, f64::min);
    ctx.metric(&format!("{what}_craft_drawn_lowest_m"), format!("{deepest:.2}"));
    ctx.metric(&format!("{what}_watched_after_s"), format!("{:.2}", f(&all[all.len() - 1]["real"]) - at));
    judge_above(ctx, what, &all);

    let before = &all[hit - 1];
    let (mut moved, mut turned, mut under) = (0.0f64, 0.0f64, 0.0f64);
    for x in &all[hit..] {
        moved = moved.max(crate::nova::dist(vec3(&x["pivot"]), vec3(&all[hit]["pivot"])));
        let (a, b) = (vec3(&x["ahead"]), vec3(&before["ahead"]));
        turned = turned.max((0..3).map(|i| a[i] * b[i]).sum::<f64>().clamp(-1.0, 1.0).acos().to_degrees());
        if x["pivot_in_cave"] != true {
            under = under.max(-f(&x["pivot_above"]));
        }
    }
    ctx.report.judge(moved < STEADY_M && turned < STEADY_DEG, format!("{what}: from the crash on it looks at one place ({moved:.2} m) one way ({turned:.2} degrees)"));
    ctx.report.judge(under < EXACT_M, format!("{what}: which is not under the ground ({under:.2} m)"));
    arrive(ctx, "TRACKSTATION")
}

/// Height, m; along and down, m/s.
const CRASHES: [(&str, f64, f64, f64); 2] = [("owners", 250.0, 130.0, 120.0), ("fast", 1500.0, 350.0, 600.0)];
const KERBIN_DAY_S: f64 = 21_549.425;
const MUN_DAY_S: f64 = 138_984.38;

/// Dive a craft standing on Kerbin into the ground.
fn dive(ctx: &mut Ctx, id: u32, (what, height, along, down): (&str, f64, f64, f64)) -> Result<()> {
    ctx.step(format!("{what}: {along} m/s along and {down} m/s down, from {height} m, the camera 20 m off"));
    let at = motion(ctx, id)?;
    let r = at.iter().map(|x| x * x).sum::<f64>().sqrt();
    point(ctx, 0.2, 0.0, 20.0)?;
    frames(ctx, what, true)?;
    set_moving(ctx, id, at.map(|x| x * (r + height) / r), KERBIN_DAY_S, along, down)?;
    crash(ctx, what)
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
    // 45 m to the north, and steeper than any camera's fall towards it.
    command_ok(ctx, "terrain_edit", "terrain_edit", json!({"body": 1, "latitude": PLAIN.0 + (45.0f64 / 600_000.0).to_degrees(), "longitude": PLAIN.1, "shape": "mound", "radius": 35.0, "height": 30.0}))?;
    ctx.sample_over(1.0)?;
    let all = look_round(ctx, "slope", 32)?;
    judge_above(ctx, "slope", &all);
    dive(ctx, id, CRASHES[0])?;
    let id = fly_at(ctx, 1, PLAIN, 0.0)?;
    dive(ctx, id, CRASHES[1])?;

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
    finish(ctx, log_from, warnings)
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
    let all = look_round(ctx, "cave-round", 12)?;
    judge_above(ctx, "cave-round", &all);
    let inside = all.iter().filter(|x| x["pivot_in_cave"] == true).count();
    ctx.check(inside == all.len(), format!("the craft is in the cave ({inside} of {} frames)", all.len()))?;
    ctx.step("cave: at 40 m/s onto its floor");
    point(ctx, 0.2, 0.0, 20.0)?;
    frames(ctx, "cave", true)?;
    set_moving(ctx, id, place, MUN_DAY_S, 0.0, 40.0)?;
    crash(ctx, "cave")
}
