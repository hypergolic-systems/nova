//! Aerodynamics with KSP as the viewer (specs/design/aero.md; architecture
//! D28, D31): the server's model acts in the server's physics; KSP applies
//! no force and only draws. Each check reads the server's truth: its
//! snapshots (`nova op=snapshot`: the flown vessel's motion, and its response
//! model's force, the air's among it), the parts' state it sends (a
//! parachute's), and Nova's air from the body files in the clone.
//!
//! They run on an install of their own (`Install::Aero`), of the pruned
//! install's parts. What a parachute is held to is its definition's, read
//! from the clone.

use crate::nova::{command_ok, eval_numbers, f, finish, new_game, nova, part, ready, server_log_lines, set_throttle, switch, to_pad, vec3, vessel, wait_vessels};
use crate::nova_fleet::{enter, ephemeris_of};
use crate::nova_viewer::player_warp;
use crate::scenario::{Ctx, Needs, Scenario};
use anyhow::{anyhow, bail, Result};
use nova_physics::{Q, V3};
use nova_server::catalog::Catalog;
use nova_server::made_ground::surface_height;
use nova_server::{aero, orbit, trajectory};
use nova_sim::Atmosphere;
use nova_terrain::Terrain;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "aero/drag",
        about: "the slice climbs under SAS and coasts: the air is the server's (its force on the vessel opposes the vessel's motion through the air and is what accelerates it beyond gravity, AERO-3, D28); KSP applies no force and draws the vessel where the server has it; stock's air heats no part (AERO-18)",
        ..Scenario::ksp(Needs::AERO, drag)
    },
    Scenario {
        name: "aero/chute",
        about: "a probe on a Mk16 placed by DevPlace falling through 8 km: staged, the server opens its chute semi-deployed above its definition's height over the ground and fully below, KSP shows the canopy opening, and it comes down at the speed where the air's drag equals its weight (AERO-16); dropped again faster, the server breaks the chute off (AERO-17)",
        ..Scenario::ksp(Needs::AERO, chute)
    },
];

const KERBIN: u32 = 1;
/// The slice is burnt to this speed through the air, m/s, and left to coast.
const COAST_SPEED: f64 = 250.0;
/// The vessel's acceleration beyond gravity against the server's force
/// over its mass, relative to that force.
const ACCELERATION_TOLERANCE: f64 = 0.05;
/// The drop's parachute.
const CHUTE: &str = "parachuteSingle";
/// Where the descent is compared with the terminal speed, m.
const TERMINAL_CHECK_ALTITUDE: f64 = 300.0;
const TERMINAL_TOLERANCE: f64 = 0.05;
/// How far the open canopy may point from straight behind: its sway, 5
/// degrees about each of two axes across it, and a degree for the frame.
const CANOPY_ASTRAY_DEG: f64 = 8.1;
/// The drops: through 8 km on the way down, at these speeds (m/s, straight
/// down relative to the ground), over the sea east of the space centre.
const DROP_ALTITUDE: f64 = 8_000.0;
const SLOW_DROP: f64 = 150.0;
const FAST_DROP: f64 = 450.0;
const DROP_LONGITUDE_DEG: f64 = -65.0;
/// Seconds from placing the slow drop to its passing through 8 km.
const SLOW_LEAD: f64 = 20.0;
/// The fast drop passes through 8 km this long after KSP is seen to fly
/// it, s: the server's physics holds it from when the flight is asked for,
/// before KSP flies it, and the thick air low down slows it below the
/// chute's strength within a few seconds.
const FAST_MARGIN: f64 = 8.0;

/// Nova's definitions in the clone.
fn definitions(ctx: &Ctx) -> Catalog {
    Catalog::from_dirs(None, &[ctx.ksp.ksp_dir.join("GameData/Nova/Data")])
}

/// The air in Nova's body files in the clone, for one body.
fn atmosphere(ctx: &Ctx, body: &str) -> Result<Atmosphere> {
    definitions(ctx).atmospheres().get(body).cloned().ok_or_else(|| anyhow!("no atmosphere for {body} in the clone's definitions"))
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The flown vessel as the server's newest snapshot has it: its root's
/// position and velocity, its acceleration over the last tick (gravity in
/// it), and its response model (mass, and the force on it beyond gravity
/// for the next tick).
struct Truth {
    ut: f64,
    position: [f64; 3],
    velocity: [f64; 3],
    /// Its centre of mass's position and velocity (the root's motion and
    /// the centre of mass the response model gives, turned with it).
    com: [f64; 3],
    com_velocity: [f64; 3],
    mass: f64,
    force: [f64; 3],
}

fn truth(ctx: &mut Ctx, id: u32) -> Result<Truth> {
    let s = nova(ctx, "snapshot", json!({}))?;
    let m = s["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).cloned().ok_or_else(|| anyhow!("no snapshot of vessel {id}"))?;
    let r = &s["response"];
    if f(&r["vessel"]) as u32 != id {
        bail!("vessel {id} is not flown in the server's physics: {s}");
    }
    let q = [f(&m["rotation"][0]), f(&m["rotation"][1]), f(&m["rotation"][2]), f(&m["rotation"][3])];
    let c = crate::nova::quat_rotate(q, vec3(&r["centre_of_mass"]));
    let (p, v, w) = (vec3(&m["position"]), vec3(&m["velocity"]), vec3(&m["angular_velocity"]));
    let spin = [w[1] * c[2] - w[2] * c[1], w[2] * c[0] - w[0] * c[2], w[0] * c[1] - w[1] * c[0]];
    Ok(Truth {
        ut: f(&s["ut"]),
        position: p,
        velocity: v,
        com: [0, 1, 2].map(|i| p[i] + c[i]),
        com_velocity: [0, 1, 2].map(|i| v[i] + spin[i]),
        mass: f(&r["mass"]),
        force: vec3(&r["force"]),
    })
}

/// Kerbin as the server's ephemeris has it (KSP's body table).
fn kerbin(ctx: &mut Ctx) -> Result<nova_sim::Body> {
    let bodies = nova(ctx, "bodies", json!({"uts": []}))?;
    let eph = ephemeris_of(&bodies)?;
    trajectory::body(&eph, KERBIN).cloned().ok_or_else(|| anyhow!("no Kerbin"))
}

/// The vessel's velocity through the air, which turns with Kerbin (+Z its
/// axis), and its altitude.
fn through_air(b: &nova_sim::Body, t: &Truth) -> ([f64; 3], f64) {
    let w = nova_server::world::spin(b);
    let r = t.position;
    ([t.velocity[0] + w * r[1], t.velocity[1] - w * r[0], t.velocity[2]], norm(r) - b.radius)
}

/// The vessel's height above Nova's ground beneath it, or the sea.
fn above_ground(b: &nova_sim::Body, ground: &Terrain, t: &Truth) -> f64 {
    let at = Q::from_rotation_z(-nova_server::world::meridian(b, t.ut)) * V3::from_array(t.position);
    at.length() - b.radius - surface_height(ground, at.normalize())
}

fn wait_until<T>(ctx: &mut Ctx, what: &str, secs: u64, mut done: impl FnMut(&mut Ctx) -> Result<Option<T>>) -> Result<T> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        ctx.ksp.check_alive()?;
        if let Some(x) = done(ctx)? {
            return Ok(x);
        }
        if Instant::now() > deadline {
            bail!("timed out after {secs} s waiting for {what}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// What stock's convection does to the active vessel (every part of it is
/// simulated): the largest convective flux it put into any part in the last
/// thermal step, kW; the largest `ptd.convectionTempMultiplier` of any part
/// (the shock's share of the background its skin sees, which the patch
/// holds at zero); stock's convective coefficient for the vessel, which is
/// not zero while the air would heat it, W/m²K (FlightIntegrator.cs 5549
/// multiplies it by a part's area and 0.001 to give kW/K); and
/// whether stock's convection is on at all (`PhysicsGlobals
/// .ThermalConvectionEnabled`, 1 or 0), so that no figure is zero only
/// because it is off.
struct Convection {
    flux_kw: f64,
    temp_multiplier: f64,
    _coefficient_w_m2k: f64,
    enabled: bool,
}

fn convection(ctx: &mut Ctx) -> Result<Convection> {
    let x = eval_numbers(
        ctx,
        "var v = FlightGlobals.ActiveVessel; double w = 0, t = 0; foreach (var p in v.parts) { w = System.Math.Max(w, System.Math.Abs(p.thermalConvectionFlux)); if (p.ptd != null) t = System.Math.Max(t, System.Math.Abs(p.ptd.convectionTempMultiplier)); } new double[] { w, t, v.convectiveCoefficient, PhysicsGlobals.ThermalConvectionEnabled ? 1 : 0 }",
    )?;
    if x.len() != 4 {
        bail!("the evaluator gave {x:?} for the vessel's convection");
    }
    if !x.iter().all(|v| v.is_finite()) {
        bail!("the vessel's convection is not finite: {x:?}");
    }
    Ok(Convection { flux_kw: x[0], temp_multiplier: x[1], _coefficient_w_m2k: x[2], enabled: x[3] == 1.0 })
}

// ---- aero/drag --------------------------------------------------------

fn drag(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let id = to_pad(ctx)?;
    let b = kerbin(ctx)?;

    ctx.step("SAS on, then the LV-T45 burns the slice straight up");
    // The slice has no fins: in the server's air it is not stable by
    // itself, and SAS holds it (CTL-10, the aerodynamic moment foreseen).
    switch(ctx, id, "SAS", true)?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    wait_until(ctx, &format!("{COAST_SPEED} m/s through the air"), 120, |ctx| {
        let t = truth(ctx, id)?;
        Ok((norm(through_air(&b, &t).0) >= COAST_SPEED).then_some(()))
    })?;
    set_throttle(ctx, 0.0)?;
    wait_vessels(ctx, "the engine to stop", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["thrust"]) == 0.0 && f(&x["drawn_thrust"]) == 0.0))?;

    ctx.step("coasting: the server's air pushes against the vessel's motion and is what accelerates it beyond gravity; KSP only draws (AERO-3, D28, D31)");
    let (mut worst_accel, mut least_drag, mut worst_placement, mut samples) = (0.0f64, f64::INFINITY, 0.0f64, 0);
    let (mut worst_convection, mut worst_multiplier, mut convection_on) = (0.0f64, 0.0f64, true);
    let deadline = Instant::now() + Duration::from_secs(60);
    let gravity = |at: [f64; 3]| -> [f64; 3] {
        let r = norm(at);
        at.map(|x| -b.mu * x / (r * r * r))
    };
    let mut last = truth(ctx, id)?;
    while samples < 30 {
        if Instant::now() > deadline {
            bail!("only {samples} readings of the coast");
        }
        std::thread::sleep(Duration::from_millis(100));
        let t = truth(ctx, id)?;
        if t.ut - last.ut < 0.05 {
            continue;
        }
        let (air_velocity, altitude) = through_air(&b, &t);
        // The centre of mass's change of velocity since the last reading,
        // less gravity, against the server's force over the mass, each the
        // mean of the two ends, a few ticks apart (the drag falls by tens
        // of percent a second through the transonic: the mean of the ends
        // is its mean between them only over a short span).
        let dt = t.ut - last.ut;
        let (g0, g1) = (gravity(last.com), gravity(t.com));
        let beyond = [0, 1, 2].map(|i| (t.com_velocity[i] - last.com_velocity[i]) / dt - (g0[i] + g1[i]) / 2.0);
        let per_kg = [0, 1, 2].map(|i| (t.force[i] / t.mass + last.force[i] / last.mass) / 2.0);
        let scale = norm(per_kg);
        if !(scale > 0.0 && dt > 0.0) {
            bail!("no force on the slice coasting through the air at {altitude:.0} m");
        }
        let off = norm([beyond[0] - per_kg[0], beyond[1] - per_kg[1], beyond[2] - per_kg[2]]) / scale;
        worst_accel = worst_accel.max(off);
        last = t;
        let t = &last;
        // The share of the force against the motion through the air.
        let now_kg = t.force.map(|x| x / t.mass);
        least_drag = least_drag.min(-dot(now_kg, air_velocity) / (norm(now_kg) * norm(air_velocity)));
        let p = nova(ctx, "placement", json!({}))?;
        if let Some(v) = p["vessels"].as_array().and_then(|a| a.iter().find(|v| f(&v["vessel"]) as u32 == id)) {
            worst_placement = worst_placement.max(f(&v["error_m"]));
        }
        let heat = convection(ctx)?;
        worst_convection = worst_convection.max(heat.flux_kw);
        worst_multiplier = worst_multiplier.max(heat.temp_multiplier);
        convection_on &= heat.enabled;
        samples += 1;
    }
    ctx.metric("coast_acceleration_against_force", format!("{worst_accel:.2e}"));
    ctx.metric("coast_least_drag_share", format!("{least_drag:.4}"));
    ctx.metric("coast_placement_worst_m", format!("{worst_placement:.4}"));
    ctx.check(least_drag > 0.9, format!("in each of {samples} readings the air's force on the slice is drag: at least {least_drag:.3} of it against its motion through the air"))?;
    ctx.check(worst_accel < ACCELERATION_TOLERANCE, format!("and it is what accelerates the slice beyond gravity, within {:.1} % ({worst_accel:.2e})", ACCELERATION_TOLERANCE * 100.0))?;
    ctx.check(worst_placement <= 0.01, format!("KSP applies none of it, and draws the slice where the server has it ({worst_placement:.4} m at worst)"))?;
    ctx.metric("stock_convection_worst_kw", format!("{worst_convection:.3e}"));
    // A packed puppet gets stock's analytic temperatures, not its
    // convection: no flux of stock's air reaches a part.
    ctx.metric("stock_shock_share_worst", format!("{worst_multiplier:.3e}"));
    ctx.check(!convection_on || worst_convection == 0.0, format!("stock's air heats no part (AERO-18): convective flux {worst_convection:.3e} kW"))?;
    finish(ctx, log_from, warnings)
}

// ---- aero/chute -------------------------------------------------------

/// Place the `drop` craft, made active, on rails on the orbit that has it
/// fall through `DROP_ALTITUDE` at `speed` (straight down over the ground,
/// on the equator at `longitude_deg`) `lead` seconds after KSP's clock now.
/// Returns its id and the UT it was placed at.
fn place_drop(ctx: &mut Ctx, name: &str, speed: f64, longitude_deg: f64, lead: f64) -> Result<(u32, f64)> {
    let bodies = nova(ctx, "bodies", json!({"uts": []}))?;
    let eph = ephemeris_of(&bodies)?;
    let kerbin = trajectory::body(&eph, KERBIN).ok_or_else(|| anyhow!("no Kerbin"))?;
    let at = f(&bodies["ut"]) + lead;
    let theta = nova_server::world::meridian(kerbin, at) + longitude_deg.to_radians();
    let r = kerbin.radius + DROP_ALTITUDE;
    let up = [theta.cos(), theta.sin(), 0.0];
    let omega = nova_server::world::spin(kerbin);
    let position = [r * up[0], r * up[1], 0.0];
    // The ground's own motion there, and the fall.
    let velocity = [-omega * position[1] - speed * up[0], omega * position[0] - speed * up[1], 0.0];
    let el = orbit::from_state(kerbin.mu, position, velocity, at).ok_or_else(|| anyhow!("no orbit for the drop"))?;
    let r = command_ok(
        ctx,
        "dev_place",
        "dev_place",
        json!({
            "craft": "drop", "name": name, "body": KERBIN, "activate": true,
            "sma": el.semi_major_axis, "ecc": el.eccentricity, "inc": el.inclination, "lan": el.lan,
            "argp": el.arg_periapsis, "mna": el.mean_anomaly_at_epoch, "epoch": el.epoch,
        }),
    )?;
    Ok((f(&r["vessel"]) as u32, at - lead))
}

/// Fly the drop just placed: into the flight scene, placed from the
/// server's stream and in its physics. Returns the chute's and the probe's
/// part ids and the UT it was flown at.
fn fly_drop(ctx: &mut Ctx, id: u32) -> Result<(u32, u32, f64)> {
    enter(ctx, "FLIGHT")?;
    let v = wait_vessels(ctx, "the drop in the server's physics with the server's mass", 60, |v| vessel(v, id).is_ok_and(|x| crate::nova::in_physics(x) && x["server_mass"].is_number()))?;
    let v = vessel(&v, id)?;
    let named = |name: &str| v["parts"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).map(|p| f(&p["id"]) as u32);
    let (chute, probe) = (named(CHUTE), named("probeCoreOcto.v2"));
    let (Some(chute), Some(probe)) = (chute, probe) else { bail!("the drop is not a Mk16 on an OKTO: {v}") };
    Ok((chute, probe, f(&ctx.driver.status()?["ut"])))
}

/// How large KSP draws the chute's canopy, as its transform's scales
/// multiplied; `None` while it is hidden.
fn canopy_drawn(ctx: &mut Ctx, chute: u32) -> Result<Option<f64>> {
    let code = format!(
        "var p = FlightGlobals.ActiveVessel.parts.Find(x => x.persistentId == {chute}u); var t = p == null ? null : p.FindModelTransform(\"canopy\"); \
         new double[] {{ t == null ? -1 : (t.gameObject.activeInHierarchy ? 1 : 0), t == null ? 0 : t.lossyScale.x * t.lossyScale.y * t.lossyScale.z }}"
    );
    let x = eval_numbers(ctx, &code)?;
    match x[..] {
        [shown, size] if shown >= 0.0 => Ok((shown == 1.0).then_some(size.abs())),
        _ => bail!("KSP's chute {chute} has no canopy transform ({x:?})"),
    }
}

/// How far from straight behind KSP draws the open canopy, degrees: the angle
/// between its forward axis and the way opposite to stock's own velocity of
/// the vessel over the ground.
fn canopy_astray(ctx: &mut Ctx, chute: u32) -> Result<f64> {
    let code = format!(
        "var v = FlightGlobals.ActiveVessel; var t = v.parts.Find(x => x.persistentId == {chute}u).FindModelTransform(\"canopy\"); \
         new double[] {{ Vector3d.Angle(t.forward, -(v.orbitDriver.vel - v.mainBody.getRFrmVel(v.GetWorldPos3D()))) }}"
    );
    eval_numbers(ctx, &code)?.first().copied().ok_or_else(|| anyhow!("KSP gave no angle for the canopy of {chute}"))
}

fn chute_part(ctx: &mut Ctx, id: u32, chute: u32) -> Result<Value> {
    let v = nova(ctx, "vessels", json!({}))?;
    Ok(part(vessel(&v, id)?, chute)?.clone())
}

fn parts_of(v: &Value) -> Vec<u32> {
    v["parts"].as_array().map(|a| a.iter().map(|p| f(&p["id"]) as u32).collect()).unwrap_or_default()
}

fn chute(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let air = atmosphere(ctx, "Kerbin")?;
    let def = definitions(ctx).part(CHUTE).and_then(|p| p.parachute.clone()).ok_or_else(|| anyhow!("no definition of {CHUTE} in the clone"))?;
    let strength = def.max_deploy_q_pa.ok_or_else(|| anyhow!("{CHUTE} has no strength"))?;
    let ground = Terrain::new(nova_terrain::recipe::by_name("Kerbin").ok_or_else(|| anyhow!("Nova makes no Kerbin"))?, Vec::new());
    new_game(ctx)?;
    let b = kerbin(ctx)?;

    ctx.step(format!("a probe on a Mk16 placed falling through {DROP_ALTITUDE} m at {SLOW_DROP} m/s, flown"));
    let (id, placed) = place_drop(ctx, "Slow Drop", SLOW_DROP, DROP_LONGITUDE_DEG, SLOW_LEAD)?;
    let (chute, _, flown) = fly_drop(ctx, id)?;
    let delay = flown - placed;
    ctx.metric("drop_placed_to_flown_s", format!("{delay:.2}"));
    let s = chute_part(ctx, id, chute)?;
    ctx.check(s["chute_state"] == "ChuteStateStowed" && f(&s["chute"]) == 0.0, format!("the chute is stowed until staged ({})", s["chute_state"]))?;
    let drawn = canopy_drawn(ctx, chute)?;
    ctx.check(drawn.is_none(), "and KSP shows no canopy")?;

    ctx.step(format!("staged: the server opens it semi-deployed above {} m, fully below; KSP shows the canopy opening (AERO-16)", def.deploy_altitude_m));
    command_ok(ctx, "stage", "stage", json!({}))?;
    // Under this canopy a probe falls slowly.
    player_warp(ctx, true, 3, 4.0)?;
    // The chute's share as KSP has it and the canopy's size as it draws it,
    // at each reading with the canopy out.
    let mut openings: Vec<(f64, f64)> = Vec::new();
    let (mut wrong, mut samples, mut semi_seen, mut full_seen, mut hidden, mut seen_open) = (Vec::new(), 0, false, false, 0, false);
    let at_check = wait_until(ctx, &format!("the drop to come down to {TERMINAL_CHECK_ALTITUDE} m"), 600, |ctx| {
        let t = truth(ctx, id)?;
        let height = above_ground(&b, &ground, &t);
        let p = chute_part(ctx, id, chute)?;
        let state = p["chute_state"].as_str().unwrap_or("").to_string();
        samples += 1;
        let open = state == "ChuteStateSemi" || state == "ChuteStateFull";
        seen_open |= open;
        if seen_open {
            // A reading's fall either side of the deploy height may read
            // either state (the state and the snapshot are read a moment
            // apart).
            let near = (height - def.deploy_altitude_m).abs() < 20.0;
            match state.as_str() {
                "ChuteStateSemi" if height > def.deploy_altitude_m || near => semi_seen = true,
                "ChuteStateFull" if height < def.deploy_altitude_m || near => full_seen = true,
                _ => wrong.push(format!("{state} at {height:.0} m")),
            }
            match canopy_drawn(ctx, chute)? {
                Some(size) => openings.push((f(&p["chute"]), size)),
                None => hidden += 1,
            }
        }
        Ok((height <= TERMINAL_CHECK_ALTITUDE).then_some(t))
    })?;
    ctx.check(semi_seen && full_seen && wrong.is_empty(), format!("SEMI above {} m and FULL below at every one of {samples} readings {wrong:?}", def.deploy_altitude_m))?;
    ctx.check(hidden == 0, format!("the canopy is shown in KSP from SEMI on ({hidden} readings without it)"))?;
    player_warp(ctx, true, 0, 1.0)?;
    let semi = def.semi_deployed_fraction;
    ctx.check(openings.windows(2).all(|w| w[1].0 >= w[0].0) && openings.last().is_some_and(|o| o.0 == 1.0), "KSP has its share only ever growing, to all of it")?;
    ctx.check(openings.iter().any(|o| o.0 == semi), format!("resting semi-deployed at {semi} on the way"))?;
    let size = |share: f64| openings.iter().find(|o| o.0 == share).map_or(f64::NAN, |o| o.1);
    ctx.metric("canopy_semi_size", format!("{:.3e}", size(semi)));
    ctx.metric("canopy_full_size", format!("{:.3e}", size(1.0)));
    ctx.metric("canopy_first_size", format!("{:.3e} at a share of {:.4}", openings[0].1, openings[0].0));
    // A thousandth: the scales are single precision and turn with the part.
    let shrank = openings.windows(2).filter(|w| w[1].1 < 0.999 * w[0].1).count();
    ctx.check(shrank == 0 && openings[0].1 < size(semi) && size(semi) < size(1.0), format!("and KSP draws the canopy growing through both openings, never smaller ({shrank} times)"))?;

    let astray = canopy_astray(ctx, chute)?;
    ctx.metric("canopy_astray_deg", format!("{astray:.1}"));
    ctx.check(astray < CANOPY_ASTRAY_DEG, format!("and the open canopy trails straight behind in the air ({astray:.1} degrees off)"))?;

    ctx.step(format!("at {TERMINAL_CHECK_ALTITUDE} m: it falls at the speed where the air's drag equals its weight"));
    let (air_velocity, altitude) = through_air(&b, &at_check);
    let speed = norm(air_velocity);
    let r = b.radius + altitude;
    // Gravity less the ground's turning, on the equator: the weight in the
    // frame the descent is measured in.
    let weight = at_check.mass * (b.mu / (r * r) - nova_server::world::spin(&b).powi(2) * r);
    let drag = -dot(at_check.force, air_velocity) / speed;
    // Drag goes as the square of the speed: the speed at which it would
    // equal the weight, from the drag now.
    let terminal = speed * (weight / drag).sqrt();
    ctx.metric("chute_descent_m_s", format!("{speed:.3}"));
    ctx.metric("chute_terminal_m_s", format!("{terminal:.3}"));
    ctx.check(
        drag > 0.0 && (speed / terminal - 1.0).abs() < TERMINAL_TOLERANCE,
        format!("{speed:.2} m/s at {altitude:.0} m against {terminal:.2} m/s, where the drag ({drag:.0} N now, in the server's air of {:.4} kg/m³) equals its {weight:.0} N weight", aero::air(Some(&air), altitude).density_kg_m3),
    )?;

    ctx.step("down; back to the space centre");
    wait_until(ctx, "the drop to land", 300, |ctx| {
        let s = crate::nova::server_situation(ctx, id)?;
        Ok(matches!(s, nova_proto::topics::Situation::Landed | nova_proto::topics::Situation::Splashed).then_some(()))
    })?;
    enter(ctx, "SPACECENTER")?;

    ctx.step(format!("a second drop through {DROP_ALTITUDE} m at {FAST_DROP} m/s: staged, the server breaks the chute off (AERO-17)"));
    // At terminal speed the dynamic pressure is the weight over the drag
    // area (a few kPa for this probe), whatever the height, so only a probe
    // well above it can break the chute.
    let at_8km = 0.5 * aero::air(Some(&air), DROP_ALTITUDE).density_kg_m3 * FAST_DROP * FAST_DROP;
    ctx.metric("fast_drop_q_at_8km_pa", format!("{at_8km:.0}"));
    let (fast, _) = place_drop(ctx, "Fast Drop", FAST_DROP, DROP_LONGITUDE_DEG + 1.0, delay + FAST_MARGIN)?;
    let (chute, probe, _) = fly_drop(ctx, fast)?;
    // The server's physics holds it from when the flight is asked for, and
    // the high air slows it on the way down before KSP flies it: it is put
    // back at 8 km, falling at the drop's speed through the air there
    // (DevSetMotion), its attitude its own.
    let t = truth(ctx, fast)?;
    let n = norm(t.position);
    let up = t.position.map(|x| x / n);
    let r = b.radius + DROP_ALTITUDE;
    let p = up.map(|x| x * r);
    let w = nova_server::world::spin(&b);
    let v = [-w * p[1] - FAST_DROP * up[0], w * p[0] - FAST_DROP * up[1], -FAST_DROP * up[2]];
    command_ok(
        ctx,
        "dev_set_motion",
        "dev_set_motion",
        json!({"vessel": fast, "px": p[0], "py": p[1], "pz": p[2], "vx": v[0], "vy": v[1], "vz": v[2], "translation_only": "true"}),
    )?;
    // Staged once the air is thick enough to break it: the dynamic
    // pressure in the server's air at the server's motion.
    let mut seen = Vec::new();
    let q = wait_until(ctx, &format!("dynamic pressure above {strength} Pa"), 60, |ctx| {
        // Held a moment while the ground under its new place is asked for
        // (architecture §5.10): not yet in the physics, no response model.
        let Ok(t) = truth(ctx, fast) else { return Ok(None) };
        let (v, altitude) = through_air(&b, &t);
        let q = 0.5 * aero::air(Some(&air), altitude).density_kg_m3 * dot(v, v);
        if seen.len() < 400 {
            seen.push((altitude.round(), norm(v).round(), q.round()));
        }
        Ok((q > 1.1 * strength).then_some(q))
    });
    let q = match q {
        Ok(q) => q,
        Err(e) => bail!("{e}: (altitude, speed through the air, q) seen: {:?}", seen.iter().step_by(10).collect::<Vec<_>>()),
    };
    ctx.step(format!("  staged at {q:.0} Pa"));
    command_ok(ctx, "stage", "stage", json!({}))?;
    let v = wait_vessels(ctx, "the chute to break off", 30, |v| {
        let holding = |p: u32| v["vessels"].as_array().and_then(|a| a.iter().find(|x| parts_of(x).contains(&p))).map(|x| f(&x["id"]) as u32);
        matches!((holding(chute), holding(probe)), (Some(a), Some(b)) if a != b)
    })?;
    let of = |p: u32| v["vessels"].as_array().and_then(|a| a.iter().find(|x| parts_of(x).contains(&p))).cloned().unwrap_or(Value::Null);
    let (cv, pv) = (of(chute), of(probe));
    ctx.check(parts_of(&cv) == vec![chute], format!("the chute is a vessel of its own (vessel {})", cv["id"]))?;
    ctx.check(parts_of(&pv) == vec![probe], format!("the probe falls on without it (vessel {})", pv["id"]))?;
    ctx.check(v["server_active"] == pv["id"] && v["ksp_active"] == pv["id"], format!("and is the vessel flown (server {}, KSP {})", v["server_active"], v["ksp_active"]))?;
    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}
