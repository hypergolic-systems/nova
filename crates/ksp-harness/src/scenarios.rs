//! The scenario registry. Add a scenario by writing a `fn(&mut Ctx) ->
//! Result<()>` and listing it in [`ALL`]. Each scenario starts at the main
//! menu of a freshly booted (or freshly returned-to-menu) KSP.

use crate::scenario::{delta, Ctx, Scenario};
use anyhow::Result;
use serde_json::json;

/// Save folder used by harness scenarios. The driver only overwrites save
/// folders it created itself, so player saves are never touched.
pub const HARNESS_SAVE: &str = "nova-harness";

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "smoke",
        about: "new sandbox game, stock craft on the pad, rails warp, launch, physics warp",
        run: smoke,
    },
    Scenario {
        name: "reload",
        about: "save from the space centre, return to main menu, load the save back",
        run: reload,
    },
];

pub fn find(name: &str) -> Option<&'static Scenario> {
    ALL.iter().find(|s| s.name == name)
}

/// (game seconds per wall second, FixedUpdate seconds per wall second,
/// frames per wall second) over `secs` of wall-clock time.
fn rates(ctx: &mut Ctx, secs: f64) -> Result<(f64, f64, f64)> {
    let (a, b) = ctx.sample_over(secs)?;
    let wall = delta(&a, &b, "realtime");
    Ok((delta(&a, &b, "ut") / wall, delta(&a, &b, "fixed_time") / wall, delta(&a, &b, "frame") / wall))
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
    // at LANDED (see Settled in mod/Nova.TestDriver/Commands.cs).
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
