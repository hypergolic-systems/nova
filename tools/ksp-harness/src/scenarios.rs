//! The scenario registry. Add a scenario by writing a `fn(&mut Ctx) ->
//! Result<()>` (for a flight a `fn(&mut Flight) -> Result<()>`, for a mission
//! a `fn(&mut Mission) -> Result<()>`) and listing it, with what it needs, in its module's `ALL`. One that runs in
//! KSP starts at the main menu of a freshly booted (or freshly
//! returned-to-menu) KSP.

use crate::scenario::{delta, Ctx, Needs, Scenario};
use anyhow::Result;
use serde_json::json;

/// Save folder used by harness scenarios. The driver only overwrites save
/// folders it created itself, so player saves are never touched.
pub const HARNESS_SAVE: &str = "nova-harness";

pub const ALL: &[Scenario] = &[
    Scenario { name: "stock/boot", about: "boot to the main menu and quit (startup-time measurement)", ..Scenario::ksp(Needs::STOCK, boot) },
    Scenario { name: "stock/cycle", about: "per-test cost of reusing one KSP: reset through the main menu, and revert to launch", ..Scenario::ksp(Needs::STOCK, cycle) },
    Scenario { name: "stock/pad", about: "new sandbox game and a stock craft on the pad, nothing else (startup-time measurement)", ..Scenario::ksp(Needs::STOCK, pad) },
    Scenario {
        name: "stock/smoke",
        about: "new sandbox game, stock craft on the pad, rails warp, launch, physics warp",
        ..Scenario::ksp(Needs::STOCK, smoke)
    },
    Scenario {
        name: "stock/reload",
        about: "save from the space centre, return to main menu, load the save back",
        ..Scenario::ksp(Needs::STOCK, reload)
    },
];

/// Every scenario, in the order they are run in.
pub fn all() -> impl Iterator<Item = &'static Scenario> {
    let suites = [
        ALL,
        crate::nova::ALL,
        crate::nova_debug::ALL,
        crate::nova_viewer::ALL,
        crate::nova_camera::ALL,
        crate::nova_scenery::ALL,
        crate::nova_fleet::ALL,
        crate::nova_aero::ALL,
        crate::nova_editor::ALL,
        crate::nova_thermal::ALL,
        crate::flight::landing::ALL,
        crate::flight::mission::proof::ALL,
        crate::flight::mission::ascent::ALL,
        crate::flight::mission::orbit::ALL,
        crate::flight::mission::landing::ALL,
        crate::flight::mission::home::ALL,
    ];
    suites.into_iter().flatten()
}

pub fn find(name: &str) -> Option<&'static Scenario> {
    all().find(|s| s.name == name)
}

/// (game seconds per wall second, FixedUpdate seconds per wall second,
/// frames per wall second) over `secs` of wall-clock time.
fn rates(ctx: &mut Ctx, secs: f64) -> Result<(f64, f64, f64)> {
    let (a, b) = ctx.sample_over(secs)?;
    let wall = delta(&a, &b, "realtime");
    Ok((delta(&a, &b, "ut") / wall, delta(&a, &b, "fixed_time") / wall, delta(&a, &b, "frame") / wall))
}

fn boot(_ctx: &mut Ctx) -> Result<()> {
    Ok(())
}

fn pad(ctx: &mut Ctx) -> Result<()> {
    let t = std::time::Instant::now();
    ctx.call("new_game", json!({"name": HARNESS_SAVE, "mode": "SANDBOX"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    ctx.metric("mainmenu_to_spacecenter_s", format!("{:.1}", t.elapsed().as_secs_f64()));
    let t = std::time::Instant::now();
    ctx.call("launch", json!({"craft": "Jumping Flea"}))?;
    let on_pad = ctx.wait(&["scene==FLIGHT", "flight_ready==true", "vessel.situation==PRELAUNCH"], 240)?;
    ctx.metric("spacecenter_to_flight_s", format!("{:.1}", t.elapsed().as_secs_f64()));
    ctx.check(on_pad["vessel"]["parts"] == 8, "the craft file's 8 parts were all instantiated")?;
    Ok(())
}

/// Fresh game + craft on the pad without visiting the space centre (only
/// possible once this KSP process has been there). Returns the status once
/// the vessel is settled.
fn fresh_pad_direct(ctx: &mut Ctx) -> Result<serde_json::Value> {
    ctx.call("new_game", json!({"name": HARNESS_SAVE, "mode": "SANDBOX", "start": false}))?;
    ctx.call("launch", json!({"craft": "Jumping Flea"}))?;
    ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true", "vessel.situation==PRELAUNCH", "vessel.mission_time==0"], 240)
}

fn check_fresh(ctx: &mut Ctx, status: &serde_json::Value, how: &str) -> Result<()> {
    let v = &status["vessel"];
    ctx.check(v["parts"] == 8 && v["crew"] == 1, format!("{how}: a whole, crewed vessel is on the pad"))?;
    let detail = ctx.call("vessel", json!({}))?;
    let fuel = &detail["resources"]["SolidFuel"];
    ctx.check(fuel["amount"] == fuel["max"], format!("{how}: the booster is full again"))?;
    let vessels = ctx.call("vessels", json!({}))?;
    let ships = vessels.as_array().map(|a| a.iter().filter(|v| v["type"] == "Ship" || v["type"] == "Debris").count()).unwrap_or(0);
    ctx.check(ships == 1, format!("{how}: no vessel or debris left over from the previous flight ({ships} found)"))?;
    Ok(())
}

/// Fly for a moment so there is state to leak: burnt fuel, a non-zero
/// mission clock, a vessel off the pad.
fn dirty_the_flight(ctx: &mut Ctx) -> Result<()> {
    ctx.call("stage", json!({}))?;
    ctx.wait(&["vessel.situation==FLYING", "vessel.mission_time>1"], 60)?;
    Ok(())
}

fn cycle(ctx: &mut Ctx) -> Result<()> {
    // The first flight of a process has to go through the space centre:
    // that visit is what instantiates the launch-site facilities.
    let t = std::time::Instant::now();
    pad(ctx)?;
    ctx.metric("first_pad_via_spacecenter_s", format!("{:.1}", t.elapsed().as_secs_f64()));

    for round in 1..=3 {
        dirty_the_flight(ctx)?;
        let t = std::time::Instant::now();
        ctx.call("scene", json!({"name": "MAINMENU"}))?;
        ctx.wait(&["scene==MAINMENU", "transitioning==false"], 120)?;
        let menu = t.elapsed().as_secs_f64();
        let status = fresh_pad_direct(ctx)?;
        ctx.metric(&format!("reset_via_mainmenu_s_{round}"), format!("{:.1} (to menu {menu:.1})", t.elapsed().as_secs_f64()));
        check_fresh(ctx, &status, "reset via main menu")?;
    }
    // Not offered: new_game + launch straight from FLIGHT. Launching saves
    // the live scene first, so the previous flight's vessels and clock end
    // up in the new game. The driver refuses it.
    dirty_the_flight(ctx)?;
    ctx.call("new_game", json!({"name": HARNESS_SAVE, "mode": "SANDBOX", "start": false}))?;
    let refused = ctx.call("launch", json!({"craft": "Jumping Flea"}));
    ctx.check(refused.is_err(), "the driver refuses to launch a new game's first vessel from inside another flight")?;
    ctx.call("scene", json!({"name": "MAINMENU"}))?;
    ctx.wait(&["scene==MAINMENU", "transitioning==false"], 120)?;
    fresh_pad_direct(ctx)?;

    for round in 1..=3 {
        dirty_the_flight(ctx)?;
        let t = std::time::Instant::now();
        ctx.call("revert", json!({"to": "launch"}))?;
        let status = ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true", "vessel.situation==PRELAUNCH", "vessel.mission_time==0"], 120)?;
        ctx.metric(&format!("reset_revert_to_launch_s_{round}"), format!("{:.1}", t.elapsed().as_secs_f64()));
        check_fresh(ctx, &status, "revert to launch")?;
    }
    ctx.memory_metric("after_resets");
    Ok(())
}

fn smoke(ctx: &mut Ctx) -> Result<()> {
    let t = std::time::Instant::now();
    ctx.step("starting a new sandbox game");
    ctx.call("new_game", json!({"name": HARNESS_SAVE, "mode": "SANDBOX"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    ctx.metric("mainmenu_to_spacecenter_s", format!("{:.1}", t.elapsed().as_secs_f64()));

    let t = std::time::Instant::now();
    ctx.step("launching stock 'Jumping Flea' to the launchpad");
    let launched = ctx.call("launch", json!({"craft": "Jumping Flea"}))?;
    ctx.check(launched["crew"] == 1, "default crew manifest seats one kerbal in the Mk1 pod")?;
    let on_pad = ctx.wait(&["scene==FLIGHT", "flight_ready==true", "vessel.situation==PRELAUNCH"], 240)?;
    ctx.metric("spacecenter_to_flight_s", format!("{:.1}", t.elapsed().as_secs_f64()));
    ctx.memory_metric("flight");

    let vessel = &on_pad["vessel"];
    ctx.step(format!("on the pad: {vessel}"));
    ctx.check(vessel["name"] == "Jumping Flea", "vessel carries the craft's (localised) name")?;
    ctx.check(vessel["parts"] == 8, "the craft file's 8 parts were all instantiated")?;
    ctx.check(vessel["body"] == "Kerbin", "vessel is on Kerbin")?;
    ctx.check(vessel["crew"] == 1, "vessel is crewed")?;
    let pad_altitude = vessel["altitude"].as_f64().unwrap_or(f64::NAN);
    ctx.check((50.0..120.0).contains(&pad_altitude), format!("pad altitude {pad_altitude:.1} m is launchpad height"))?;

    ctx.step("measuring simulation rate at 1x on the pad");
    let (ut_rate, fixed_rate, fps) = rates(ctx, 5.0)?;
    ctx.metric("pad_1x_game_s_per_wall_s", format!("{ut_rate:.3}"));
    ctx.metric("pad_1x_fixed_s_per_wall_s", format!("{fixed_rate:.3}"));
    ctx.metric("pad_1x_fps", format!("{fps:.1}"));
    ctx.check(ut_rate > 0.2, "universal time advances at 1x")?;
    ctx.check(fixed_rate > 0.2, "FixedUpdate (physics) time advances at 1x")?;
    let settled = ctx.driver.status()?;
    let drift = (settled["vessel"]["altitude"].as_f64().unwrap_or(f64::NAN) - pad_altitude).abs();
    ctx.check(drift < 1.0, format!("vessel rests on the pad under physics (drift {drift:.3} m)"))?;
    ctx.check(settled["vessel"]["situation"] == "PRELAUNCH", "vessel is still PRELAUNCH after settling")?;

    ctx.step("faster than realtime: Unity time scale 10 at the normal physics step");
    ctx.call("unity_time", json!({"time_scale": 10}))?;
    let (ut_rate, fixed_rate, fps) = rates(ctx, 3.0)?;
    ctx.call("unity_time", json!({"time_scale": 1}))?;
    ctx.metric("pad_timescale10_game_s_per_wall_s", format!("{ut_rate:.2}"));
    ctx.metric("pad_timescale10_fixed_s_per_wall_s", format!("{fixed_rate:.2}"));
    ctx.metric("pad_timescale10_fps", format!("{fps:.1}"));
    ctx.check(fixed_rate > 3.0, "physics runs several times faster than realtime under time scale 10")?;
    let scaled = ctx.driver.status()?;
    ctx.check(scaled["vessel"]["situation"] == "PRELAUNCH", "vessel is undisturbed by the time scale change")?;

    ctx.step("rails warp on the pad");
    let warp = ctx.call("warp", json!({"index": 4}))?;
    ctx.step(format!("  warp reply: {warp}"));
    ctx.wait(&["warp.index==4", "warp.rate>=99"], 30)?;
    let (ut_rate, _, _) = rates(ctx, 3.0)?;
    ctx.metric("rails_warp_100x_game_s_per_wall_s", format!("{ut_rate:.1}"));
    ctx.check(ut_rate > 20.0, "rails warp advances universal time much faster than realtime")?;
    ctx.call("warp", json!({"index": 0}))?;
    // flight_ready covers "off rails, gravity eased in, ground contact
    // re-established"; staging before that strands stock KSP's situation
    // at LANDED (see Settled in plugins/Nova.TestDriver/Commands.cs).
    ctx.wait(&["warp.rate==1", "flight_ready==true", "vessel.situation==PRELAUNCH"], 30)?;

    ctx.step("staging (solid booster ignition)");
    let before = ctx.call("vessel", json!({}))?;
    let fuel_before = before["resources"]["SolidFuel"]["amount"].as_f64().unwrap_or(f64::NAN);
    ctx.check(fuel_before > 0.0, "booster starts with solid fuel")?;
    let wall = std::time::Instant::now();
    ctx.call("stage", json!({}))?;
    let climb_target = format!("vessel.altitude>{}", pad_altitude + 200.0);
    let flying = ctx.wait(&[&climb_target, "vessel.vertical_speed>10"], 60)?;
    let game_s = flying["vessel"]["mission_time"].as_f64().unwrap_or(f64::NAN);
    ctx.metric("liftoff_to_plus_200m_wall_s", format!("{:.1}", wall.elapsed().as_secs_f64()));
    ctx.metric("liftoff_to_plus_200m_mission_s", format!("{game_s:.1}"));
    // KSP's situation update lags liftoff by a moment, so wait for it
    // rather than sampling it at the instant the altitude target is met.
    let airborne = ctx.wait(&["vessel.situation==FLYING"], 20)?;
    ctx.check(airborne["vessel"]["ground_contacts"] == 0, "vessel is FLYING with no part touching the ground")?;
    let after = ctx.call("vessel", json!({}))?;
    let fuel_after = after["resources"]["SolidFuel"]["amount"].as_f64().unwrap_or(f64::NAN);
    ctx.check(fuel_after < fuel_before, format!("booster consumed solid fuel ({fuel_before:.1} -> {fuel_after:.1})"))?;

    ctx.step("measuring simulation rate in flight at 1x, then 4x physics warp");
    let (ut_rate, fixed_rate, fps) = rates(ctx, 3.0)?;
    ctx.metric("flight_1x_game_s_per_wall_s", format!("{ut_rate:.3}"));
    ctx.metric("flight_1x_fixed_s_per_wall_s", format!("{fixed_rate:.3}"));
    ctx.metric("flight_1x_fps", format!("{fps:.1}"));
    let warp = ctx.call("warp", json!({"index": 3}))?;
    ctx.check(warp["mode"] == "LOW", "KSP selects physics warp while flying in atmosphere")?;
    ctx.wait(&["warp.index==3", "warp.rate>=3.9"], 30)?;
    let (ut_rate, fixed_rate, fps) = rates(ctx, 3.0)?;
    ctx.metric("physwarp_4x_game_s_per_wall_s", format!("{ut_rate:.3}"));
    ctx.metric("physwarp_4x_fixed_s_per_wall_s", format!("{fixed_rate:.3}"));
    ctx.metric("physwarp_4x_fps", format!("{fps:.1}"));
    ctx.check(ut_rate > 1.5, "physics warp advances universal time faster than realtime")?;
    ctx.call("warp", json!({"index": 0}))?;

    let end = ctx.driver.status()?;
    ctx.step(format!("final vessel state: {}", end["vessel"]));
    ctx.memory_metric("end");
    Ok(())
}

fn reload(ctx: &mut Ctx) -> Result<()> {
    ctx.step("starting a new sandbox game");
    ctx.call("new_game", json!({"name": HARNESS_SAVE, "mode": "SANDBOX"}))?;
    ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    let saved = ctx.call("save_game", json!({}))?;
    ctx.step(format!("saved: {saved}"));

    ctx.call("scene", json!({"name": "MAINMENU"}))?;
    ctx.wait(&["scene==MAINMENU", "transitioning==false"], 120)?;

    ctx.step("loading the save back");
    let loads_before = ctx.driver.status()?["scene_loads"].as_i64().unwrap_or(0);
    ctx.call("load_game", json!({"name": HARNESS_SAVE}))?;
    let status = ctx.wait(&["scene==SPACECENTER", "transitioning==false"], 180)?;
    ctx.check(status["game"] == HARNESS_SAVE, "the loaded game is the harness save")?;
    ctx.check(status["scene_loads"].as_i64().unwrap_or(0) > loads_before, "a scene load actually happened")?;
    Ok(())
}
