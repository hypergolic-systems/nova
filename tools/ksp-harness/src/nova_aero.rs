//! Scenarios for aerodynamics in KSP (specs/design/aero.md): KSP flies on
//! the server's model as the server and the Rust evaluator say it should.
//!
//! `just harness-nova-aero` runs them on a clone of its own: the pruned
//! parts of `just harness-nova` with stock's Mk16 parachute added, given a
//! stand-in definition (`tools/ksp-harness/fixtures/aero/parachuteSingle.toml`,
//! never in `data/`). `nova-launch` compares the checked-in attach nodes
//! with every simulated part KSP reports, so it is not run on that clone.
//!
//! The Rust side of each comparison is the server's own code: the model
//! KSP holds, sent back by the `aero` test hook as the protobuf it came in,
//! read with `aero::model_from_proto` and evaluated with
//! `nova_aero::eval::evaluate_part`; the air from Nova's body files in the
//! clone (`aero::air`).

use crate::nova::{
    base64, norm3, command_ok, degrees_between, eval_numbers, f, finish, motion, new_game, nova, numbers, part, ready, server_log_lines, set_throttle, switch, to_pad,
    until_ut, vessel, wait_vessels, Motion,
};
use crate::nova_fleet::{enter, ephemeris_of};
use crate::scenario::{Ctx, Scenario};
use anyhow::{anyhow, bail, Context, Result};
use nova_aero::eval::{evaluate_part, Air, AppliedForce, PartFlow, WingState};
use nova_aero::model::Model;
use nova_proto::control as cp;
use nova_server::{aero, orbit, trajectory};
use nova_sim::Atmosphere;
use prost::Message as _;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "nova-aero-drag",
        about: "the slice climbs under SAS and coasts: every part's force in KSP is the Rust evaluator's on the same model, flow and air; the vessel's acceleration less gravity is the sum of those forces over the server's mass (stock adds none); the air is Nova's (AERO-2, AERO-5); stock's air heats no part (AERO-18)",
        run: drag,
    },
    Scenario {
        name: "nova-aero-chute",
        about: "a probe on a Mk16 placed by DevPlace falling through 8 km: staged, its chute opens semi-deployed above 1,000 m and fully below, KSP shows the canopy, and it comes down at the speed where the model's drag equals its weight (AERO-16); dropped again faster, the chute breaks off (AERO-17)",
        run: chute,
    },
];

const KERBIN: u32 = 1;
/// The slice is burnt to this speed, m/s, and left to coast.
const COAST_SPEED: f64 = 250.0;
/// Each part's force, KSP's against Rust's, relative (the C# port in situ).
const FORCE_TOLERANCE: f64 = 1e-6;
/// Each part's air, KSP's against Rust's, relative (the C# atmosphere in
/// situ; aero plan Decision 21).
const AIR_TOLERANCE: f64 = 1e-12;
/// The vessel's acceleration less gravity against the aerodynamic force
/// over the mass.
const ACCELERATION_TOLERANCE: f64 = 0.05;
/// A sanity bound on SAS through the climb, degrees: not a design number.
const SAS_BOUND_DEG: f64 = 10.0;
/// The stand-in Mk16's (tools/ksp-harness/fixtures/aero/parachuteSingle.toml):
/// fully out below this altitude, m.
const DEPLOY_ALTITUDE: f64 = 1000.0;
/// Its strength, Pa (AERO-17).
const MAX_DEPLOY_Q: f64 = 20_000.0;
/// Where the descent speed is compared with the terminal speed, m.
const TERMINAL_CHECK_ALTITUDE: f64 = 300.0;
const TERMINAL_TOLERANCE: f64 = 0.05;
/// The drops: through 8 km on the way down, at these speeds (m/s, straight
/// down relative to the ground), over the sea east of the space centre.
const DROP_ALTITUDE: f64 = 8_000.0;
const SLOW_DROP: f64 = 150.0;
const FAST_DROP: f64 = 450.0;
const DROP_LONGITUDE_DEG: f64 = -65.0;
/// Seconds from placing the slow drop to its passing through 8 km: KSP
/// flies it about 5 s after the placing, and from the top of its arc it
/// takes about 15 s to fall to 8 km at 150 m/s, so it comes under physics
/// near the top.
const SLOW_LEAD: f64 = 20.0;
/// The fast drop passes through 8 km this long after KSP is seen to fly
/// it, s.
const FAST_MARGIN: f64 = 2.0;

/// The air in Nova's body files in the clone, for one body.
fn atmosphere(ctx: &Ctx, body: &str) -> Result<Atmosphere> {
    let catalog = nova_server::catalog::Catalog::from_dirs(None, &[ctx.ksp.ksp_dir.join("GameData/Nova/Data")]);
    catalog.atmospheres().get(body).cloned().ok_or_else(|| anyhow!("no atmosphere for {body} in the clone's definitions"))
}

/// The `aero` hook's models, decoded as the server reads them, by the
/// vessel they are of.
fn hook_models(aero_hook: &Value) -> Result<BTreeMap<u32, Model>> {
    let mut out = BTreeMap::new();
    for (vessel, text) in aero_hook["models"].as_object().into_iter().flatten() {
        let bytes = base64(text.as_str().unwrap_or(""))?;
        let proto = cp::AeroModel::decode(bytes.as_slice()).context("decoding the model KSP holds")?;
        let model = aero::model_from_proto(&proto).ok_or_else(|| anyhow!("the model of vessel {vessel} KSP holds is not one the server would send"))?;
        out.insert(vessel.parse()?, model);
    }
    Ok(out)
}

/// A number that must be there and be finite: a missing field or a NaN
/// read as NaN would pass every comparison folded with `f64::max`.
fn finite(v: &Value, what: &str) -> Result<f64> {
    let x = f(v);
    if !x.is_finite() {
        bail!("{what} is not a finite number: {v}");
    }
    Ok(x)
}

fn finite3(v: &Value, what: &str) -> Result<[f64; 3]> {
    Ok([finite(&v[0], what)?, finite(&v[1], what)?, finite(&v[2], what)?])
}

fn finite_all(xs: &[f64], what: &str) -> Result<()> {
    if xs.iter().all(|x| x.is_finite()) {
        Ok(())
    } else {
        bail!("{what} is not finite: {xs:?}")
    }
}

/// The larger of two, NaN if either is: a worst case that cannot hide one.
fn worst(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn air_of(v: &Value, what: &str) -> Result<Air> {
    Ok(Air {
        density_kg_m3: finite(&v["density"], &format!("{what}: the density"))?,
        speed_of_sound_m_s: finite(&v["speed_of_sound"], &format!("{what}: the speed of sound"))?,
        temperature_k: finite(&v["temperature"], &format!("{what}: the temperature"))?,
        adiabatic_index: finite(&v["adiabatic_index"], &format!("{what}: the adiabatic index"))?,
    })
}

fn flow_of(entry: &Value) -> Result<PartFlow> {
    let flow = &entry["flow"];
    let what = format!("part {}'s flow", entry["id"]);
    Ok(PartFlow {
        velocity: finite3(&flow["velocity"], &what)?,
        angular_velocity: finite3(&flow["angular_velocity"], &what)?,
        exhaust: finite(&flow["exhaust"], &what)?,
        chute: finite(&flow["chute"], &what)?,
        alone: entry["alone"] == true,
    })
}

/// The Rust evaluator on a hook entry's model in `air` and `flow`. A wing's
/// stall is not reported; the parts flown here have no wing.
fn rust_forces(models: &BTreeMap<u32, Model>, entry: &Value, air: &Air, flow: &PartFlow) -> Result<Vec<AppliedForce>> {
    let id = f(&entry["id"]) as u32;
    let model = models.get(&(f(&entry["model_vessel"]) as u32)).ok_or_else(|| anyhow!("part {id}: no model of vessel {}", entry["model_vessel"]))?;
    let p = model.parts.iter().find(|p| p.id == id).ok_or_else(|| anyhow!("part {id} is not in its vessel's model"))?;
    if p.wing.is_some() {
        bail!("part {id} has a wing: its stall is not reported, and these scenarios fly none");
    }
    let length = if flow.alone { p.alone.reference_length_m } else { model.reference_length_m };
    let forces = evaluate_part(p, air, flow, length, &mut WingState::default(), false);
    for a in &forces {
        finite_all(&[a.point, a.force].concat(), &format!("part {id}: the Rust evaluator's force"))?;
    }
    Ok(forces)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `v` turned by the inverse of the unit quaternion `q` (x, y, z, w).
fn unrotate(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let (u, w) = ([-q[0], -q[1], -q[2]], q[3]);
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let t = cross(u, v).map(|x| 2.0 * x);
    let c = cross(u, t);
    [v[0] + w * t[0] + c[0], v[1] + w * t[1] + c[1], v[2] + w * t[2] + c[2]]
}

fn relative(a: f64, b: f64) -> f64 {
    if a == b {
        0.0
    } else {
        (a - b).abs() / a.abs().max(b.abs())
    }
}

/// The `aero` hook and the active vessel's motion read in the same frame
/// (one evaluation in KSP): the forces applied in the last physics step,
/// and the acceleration less gravity over that step (stock's
/// `acceleration_immediate`, not its smoothed `acceleration`, which lags
/// a drag that changes by tens of percent a second through the transonic
/// fall-off), in the control reference's protocol axes as [`motion`] has
/// them. `turn` is not read.
fn aero_and_motion(ctx: &mut Ctx) -> Result<(Value, Motion)> {
    let code = "var v = FlightGlobals.ActiveVessel; var r = v.ReferenceTransform.rotation; var q = Quaternion.Inverse(r); \
        var a = q * (Vector3)(v.acceleration_immediate - v.graviticAcceleration); \
        new object[] { new double[] { Planetarium.GetUniversalTime(), r.x, r.y, r.z, r.w, a.x, a.y, a.z }, Nova.Client.TestHooks.Call(\"aero\", null) }";
    let out = nova(ctx, "eval", json!({"code": code, "depth": 10}))?;
    if out["error"].as_str().is_some_and(|e| !e.is_empty()) {
        bail!("the evaluation failed: {}", out["error"]);
    }
    let v: Value = serde_json::from_str(out["json"].as_str().unwrap_or("null"))?;
    let x = numbers(&v[0]);
    if x.len() != 8 || !v[1].is_object() {
        bail!("the evaluator gave {v} for the vessel's motion and aerodynamics");
    }
    finite_all(&x, "the vessel's motion")?;
    Ok((v[1].clone(), Motion { ut: x[0], rotation: [x[1], x[2], x[3], x[4]], turn: [0.0; 3], push: [x[5], x[7], x[6]] }))
}

/// The active vessel's speed over the ground, its vertical speed and its
/// altitude, as KSP has them.
fn surface_motion(ctx: &mut Ctx) -> Result<(f64, f64, f64)> {
    let x = eval_numbers(ctx, "var v = FlightGlobals.ActiveVessel; new double[] { v.srfSpeed, v.verticalSpeed, v.altitude }")?;
    if x.len() != 3 {
        bail!("the evaluator gave {x:?} for the vessel's speed");
    }
    Ok((x[0], x[1], x[2]))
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
    coefficient_w_m2k: f64,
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
    finite_all(&x, "the vessel's convection")?;
    Ok(Convection { flux_kw: x[0], temp_multiplier: x[1], coefficient_w_m2k: x[2], enabled: x[3] == 1.0 })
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

// ---- nova-aero-drag --------------------------------------------------------

fn drag(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let kerbin = atmosphere(ctx, "Kerbin")?;
    let id = to_pad(ctx)?;

    ctx.step("SAS on, then the LV-T45 burns the slice straight up");
    // The slice has no fins: with stock's drag off it is not stable by
    // itself, and SAS holds it (CTL-10, the aerodynamic moment foreseen).
    switch(ctx, id, "SAS", true)?;
    let held = motion(ctx)?;
    // `degrees_between` reads a NaN rotation as no turn at all.
    finite_all(&held.rotation, "the attitude SAS took hold of")?;
    set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    let mut off: f64 = 0.0;
    let track = |ctx: &mut Ctx, off: &mut f64| -> Result<()> {
        let m = motion(ctx)?;
        finite_all(&m.rotation, "the vessel's attitude")?;
        *off = worst(*off, degrees_between(m.rotation, held.rotation));
        Ok(())
    };
    wait_until(ctx, &format!("{COAST_SPEED} m/s"), 120, |ctx| {
        track(ctx, &mut off)?;
        let (speed, _, _) = surface_motion(ctx)?;
        Ok((speed >= COAST_SPEED).then_some(()))
    })?;
    set_throttle(ctx, 0.0)?;
    wait_vessels(ctx, "the engine to stop", 20, |v| vessel(v, id).is_ok_and(|x| f(&x["applied_thrust"]) == 0.0))?;
    let (speed, _, altitude) = surface_motion(ctx)?;
    ctx.step(format!("  throttle cut at {speed:.1} m/s, {altitude:.0} m"));

    ctx.step("coasting: KSP's forces against the Rust evaluator's, the vessel's acceleration against their sum (AERO-2, AERO-5)");
    let start = f(&ctx.driver.status()?["ut"]) + 1.0;
    let (mut worst_force, mut worst_air, mut worst_accel, mut parts_seen): (f64, f64, f64, usize) = (0.0, 0.0, 0.0, 0);
    let (mut worst_convection, mut worst_multiplier, mut least_coefficient, mut convection_on): (f64, f64, f64, bool) = (0.0, 0.0, f64::INFINITY, true);
    for i in 0..5 {
        until_ut(ctx, start + i as f64)?;
        let (hook, m) = aero_and_motion(ctx)?;
        let heat = convection(ctx)?;
        worst_convection = worst(worst_convection, heat.flux_kw);
        worst_multiplier = worst(worst_multiplier, heat.temp_multiplier);
        least_coefficient = least_coefficient.min(heat.coefficient_w_m2k);
        convection_on &= heat.enabled;
        off = worst(off, degrees_between(m.rotation, held.rotation));
        let vessels = nova(ctx, "vessels", json!({}))?;
        let sv = vessel(&vessels, id)?;
        let mass = finite(&sv["server_mass"], "the server's mass of the slice")?;
        ctx.check(hook["vessel"] == id && hook["atmospheres_ready"] == true, format!("sample {i}: the hook reads the slice, and KSP holds the server's atmospheres"))?;
        let models = hook_models(&hook)?;
        let mut world = [0.0; 3];
        let entries = hook["parts"].as_array().cloned().unwrap_or_default();
        // Every part of the vessel is in the hook: none is left out of (a)
        // or (b) for want of Nova's module.
        let ids = |list: &Value| -> BTreeSet<u64> { list.as_array().into_iter().flatten().filter_map(|p| p["id"].as_u64()).collect() };
        let (hooked, held_parts) = (ids(&hook["parts"]), ids(&sv["parts"]));
        if i == 0 {
            ctx.check(!held_parts.is_empty() && hooked == held_parts, format!("the hook reports every part of the vessel ({hooked:?}; the vessel's {held_parts:?})"))?;
        } else if hooked != held_parts {
            bail!("sample {i}: the hook reports parts {hooked:?}, the vessel has {held_parts:?}");
        }
        for e in &entries {
            let pid = f(&e["id"]) as u32;
            if e["evaluated"] != true {
                bail!("sample {i}: part {pid} ({}) was not evaluated in the last step: {e}", e["name"]);
            }
            parts_seen += 1;
            // (a) the C# evaluator in situ.
            let what = format!("sample {i}: part {pid}");
            let ksp_air = air_of(&e["air"], &what)?;
            let ours = rust_forces(&models, e, &ksp_air, &flow_of(e)?)?;
            let theirs = e["forces"].as_array().cloned().unwrap_or_default();
            if ours.len() != theirs.len() {
                bail!("sample {i}: part {pid}: KSP applied {} forces, Rust makes {}", theirs.len(), ours.len());
            }
            let scale = ours.iter().map(|a| norm3(a.force)).fold(0.0, f64::max).max(1e-9);
            for (a, b) in ours.iter().zip(&theirs) {
                let force = finite3(&b["force"], &format!("{what}: KSP's force"))?;
                let point = finite3(&b["point"], &format!("{what}: KSP's point"))?;
                let df = norm3([a.force[0] - force[0], a.force[1] - force[1], a.force[2] - force[2]]) / scale;
                let dp = norm3([a.point[0] - point[0], a.point[1] - point[1], a.point[2] - point[2]]) / norm3(a.point).max(1.0);
                worst_force = worst(worst_force, worst(df, dp));
            }
            // (c) the C# atmosphere in situ.
            let rust_air = aero::air(Some(&kerbin), finite(&e["altitude"], &format!("{what}: the altitude"))?);
            for (a, b) in [
                (rust_air.density_kg_m3, ksp_air.density_kg_m3),
                (rust_air.speed_of_sound_m_s, ksp_air.speed_of_sound_m_s),
                (rust_air.temperature_k, ksp_air.temperature_k),
                (rust_air.adiabatic_index, ksp_air.adiabatic_index),
            ] {
                worst_air = worst(worst_air, relative(a, b));
            }
            let applied = e["world_forces"].as_array().cloned().unwrap_or_default();
            if applied.len() != theirs.len() {
                bail!("{what}: {} forces in the part's axes, {} in the world", theirs.len(), applied.len());
            }
            for w in &applied {
                let force = finite3(&w["force"], &format!("{what}: KSP's force in the world"))?;
                for k in 0..3 {
                    world[k] += force[k] * 1000.0;
                }
            }
        }
        // (b) in the control reference's protocol axes, as `motion` reads
        // the acceleration: Unity's (x, z, y).
        let local = unrotate(m.rotation, world);
        let expected = [local[0] / mass, local[2] / mass, local[1] / mass];
        let miss = norm3([m.push[0] - expected[0], m.push[1] - expected[1], m.push[2] - expected[2]]) / norm3(expected);
        ctx.step(format!("  sample {i}: KSP {:?} m/s², the forces over {mass:.1} kg {:?} m/s² ({:.2} %)", m.push.map(|x| (x * 1000.0).round() / 1000.0), expected.map(|x| (x * 1000.0).round() / 1000.0), 100.0 * miss));
        worst_accel = worst(worst_accel, miss);
    }
    ctx.metric("aero_force_ksp_vs_rust_relative", format!("{worst_force:.3e}"));
    ctx.metric("aero_air_ksp_vs_rust_relative", format!("{worst_air:.3e}"));
    ctx.metric("aero_acceleration_vs_forces_relative", format!("{worst_accel:.3e}"));
    ctx.metric("sas_climb_worst_deg", format!("{off:.3}"));
    ctx.check(parts_seen > 0 && worst_force <= FORCE_TOLERANCE, format!("(a) every part's force and point in KSP are the Rust evaluator's on the same model, flow and air, to {FORCE_TOLERANCE:e} ({worst_force:.3e} at worst, {parts_seen} part samples)"))?;
    ctx.check(worst_accel <= ACCELERATION_TOLERANCE, format!("(b) the vessel's acceleration less gravity is the aerodynamic force over the server's mass within {} % ({:.3e} % at worst): stock adds no force of its own", ACCELERATION_TOLERANCE * 100.0, worst_accel * 100.0))?;
    ctx.check(worst_air <= AIR_TOLERANCE, format!("(c) each part's air is Nova's at its altitude, to {AIR_TOLERANCE:e} ({worst_air:.3e} at worst)"))?;
    ctx.check(off < SAS_BOUND_DEG, format!("(d) SAS kept it within {SAS_BOUND_DEG}° of where it took hold through the climb and the coast ({off:.3}° at most)"))?;
    ctx.check(
        convection_on && least_coefficient > 0.0 && worst_convection == 0.0 && worst_multiplier == 0.0,
        format!("(e) the air heats no part: with stock's convection on ({convection_on}), its convective flux is zero on every part ({worst_convection:e} kW at most) and so is the shock's share of each skin's background ({worst_multiplier:e} at most) where stock's convective coefficient is {least_coefficient:.3e} W/m²K at least (AERO-18 is the server's)"),
    )?;
    finish(ctx, log_from, warnings)
}

// ---- nova-aero-chute -------------------------------------------------------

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

/// Fly the drop just placed: into the flight scene, under physics.
/// Returns the chute's and the probe's part ids and the UT it came under
/// physics at.
fn fly_drop(ctx: &mut Ctx, id: u32) -> Result<(u32, u32, f64)> {
    enter(ctx, "FLIGHT")?;
    let v = wait_vessels(ctx, "the drop under physics with the server's mass", 60, |v| vessel(v, id).is_ok_and(|x| x["packed"] == false && x["server_mass"].is_number()))?;
    let v = vessel(&v, id)?;
    let named = |name: &str| v["parts"].as_array().and_then(|a| a.iter().find(|p| p["name"] == name)).map(|p| f(&p["id"]) as u32);
    let (chute, probe) = (named("parachuteSingle"), named("probeCoreOcto.v2"));
    let (Some(chute), Some(probe)) = (chute, probe) else { bail!("the drop is not a Mk16 on an OKTO: {v}") };
    let (speed, vertical, altitude) = surface_motion(ctx)?;
    ctx.step(format!("  under physics at {altitude:.0} m, {speed:.1} m/s over the ground, {vertical:.1} m/s up"));
    Ok((chute, probe, f(&ctx.driver.status()?["ut"])))
}

/// Whether KSP shows the chute's canopy.
fn canopy_shown(ctx: &mut Ctx, chute: u32) -> Result<bool> {
    let code = format!(
        "var p = FlightGlobals.ActiveVessel.parts.Find(x => x.persistentId == {chute}u); var t = p == null ? null : p.FindModelTransform(\"canopy\"); \
         new double[] {{ t == null ? -1 : (t.gameObject.activeInHierarchy ? 1 : 0) }}"
    );
    let x = eval_numbers(ctx, &code)?;
    match x.first() {
        Some(v) if *v >= 0.0 => Ok(*v == 1.0),
        _ => bail!("KSP's chute {chute} has no canopy transform ({x:?})"),
    }
}

/// The speed at which the model's drag on the vessel equals `weight`, N:
/// every part's flow from the hook turned to `speed` along its own
/// direction, without its spin, in Nova's air at the part's altitude.
fn terminal_speed(models: &BTreeMap<u32, Model>, hook: &Value, atmosphere: &Atmosphere, weight: f64) -> Result<f64> {
    let entries: Vec<Value> = hook["parts"].as_array().cloned().unwrap_or_default().into_iter().filter(|e| e["evaluated"] == true).collect();
    let drag_at = |speed: f64| -> Result<f64> {
        let mut total = 0.0;
        for e in &entries {
            let mut flow = flow_of(e)?;
            let v = flow.velocity;
            let n = norm3(v);
            if n == 0.0 {
                continue;
            }
            let air = aero::air(Some(atmosphere), finite(&e["altitude"], &format!("part {}'s altitude", e["id"]))?);
            let along = [v[0] / n, v[1] / n, v[2] / n];
            flow.velocity = along.map(|x| x * speed);
            flow.angular_velocity = [0.0; 3];
            for a in rust_forces(models, e, &air, &flow)? {
                total -= dot(a.force, along);
            }
        }
        Ok(total)
    };
    let (mut lo, mut hi) = (0.0, 1000.0);
    if drag_at(hi)? < weight {
        bail!("the model's drag at {hi} m/s is less than the weight");
    }
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if drag_at(mid)? < weight {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(0.5 * (lo + hi))
}

fn chute_part(ctx: &mut Ctx, id: u32, chute: u32) -> Result<Value> {
    let v = nova(ctx, "vessels", json!({}))?;
    Ok(part(vessel(&v, id)?, chute)?.clone())
}

fn chute(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let kerbin = atmosphere(ctx, "Kerbin")?;
    new_game(ctx)?;

    ctx.step(format!("a probe on a Mk16 placed falling through {DROP_ALTITUDE} m at {SLOW_DROP} m/s, flown"));
    let (id, placed) = place_drop(ctx, "Slow Drop", SLOW_DROP, DROP_LONGITUDE_DEG, SLOW_LEAD)?;
    let (chute, _, flown) = fly_drop(ctx, id)?;
    // How long KSP takes from a placing to flying it, for the next drop.
    let delay = flown - placed;
    ctx.metric("drop_placed_to_flown_s", format!("{delay:.2}"));
    let s = chute_part(ctx, id, chute)?;
    ctx.check(s["chute_state"] == "ChuteStateStowed" && f(&s["chute"]) == 0.0, format!("the chute is stowed until staged ({})", s["chute_state"]))?;
    let shown = canopy_shown(ctx, chute)?;
    ctx.check(!shown, "and KSP shows no canopy")?;

    ctx.step("staged: semi-deployed above 1,000 m, fully below, the canopy shown (AERO-16)");
    command_ok(ctx, "stage", "stage", json!({}))?;
    let (mut wrong, mut samples, mut semi_seen, mut full_seen, mut hidden) = (Vec::new(), 0, false, false, 0);
    let mut seen_open = false;
    let hook = wait_until(ctx, &format!("the drop to come down to {TERMINAL_CHECK_ALTITUDE} m"), 600, |ctx| {
        let (_, _, altitude) = surface_motion(ctx)?;
        let p = chute_part(ctx, id, chute)?;
        let state = p["chute_state"].as_str().unwrap_or("").to_string();
        samples += 1;
        let open = state == "ChuteStateSemi" || state == "ChuteStateFull";
        seen_open |= open;
        if seen_open {
            // A frame's fall either side of the deploy altitude may read
            // either state.
            let near = (altitude - DEPLOY_ALTITUDE).abs() < 20.0;
            match state.as_str() {
                "ChuteStateSemi" if altitude > DEPLOY_ALTITUDE || near => semi_seen = true,
                "ChuteStateFull" if altitude < DEPLOY_ALTITUDE || near => full_seen = true,
                _ => wrong.push(format!("{state} at {altitude:.0} m")),
            }
            if !canopy_shown(ctx, chute)? {
                hidden += 1;
            }
        }
        if altitude <= TERMINAL_CHECK_ALTITUDE {
            return Ok(Some(nova(ctx, "aero", json!({}))?));
        }
        Ok(None)
    })?;
    let (speed, vertical, altitude) = surface_motion(ctx)?;
    ctx.check(semi_seen && full_seen && wrong.is_empty(), format!("SEMI above {DEPLOY_ALTITUDE} m and FULL below at every one of {samples} readings {wrong:?}"))?;
    ctx.check(hidden == 0, format!("the canopy is shown in KSP from SEMI on ({hidden} readings without it)"))?;

    ctx.step(format!("at {TERMINAL_CHECK_ALTITUDE} m: the descent speed is where the model's drag equals the weight"));
    let mass = finite(&vessel(&nova(ctx, "vessels", json!({}))?, id)?["server_mass"], "the server's mass of the drop")?;
    finite_all(&[speed, vertical, altitude], "the descent")?;
    let bodies = nova(ctx, "bodies", json!({"uts": []}))?;
    let eph = ephemeris_of(&bodies)?;
    let body = trajectory::body(&eph, KERBIN).ok_or_else(|| anyhow!("no Kerbin"))?;
    let r = body.radius + altitude;
    // Gravity less the ground's turning, on the equator: the weight in
    // the frame the descent is measured in.
    let g = body.mu / (r * r) - nova_server::world::spin(body).powi(2) * r;
    let models = hook_models(&hook)?;
    let air_here = aero::air(Some(&kerbin), altitude);
    let terminal = terminal_speed(&models, &hook, &kerbin, mass * g)?;
    finite_all(&[g, terminal], "the weight and the terminal speed")?;
    ctx.metric("chute_descent_m_s", format!("{speed:.3}"));
    ctx.metric("chute_terminal_m_s", format!("{terminal:.3}"));
    ctx.check(
        (speed / terminal - 1.0).abs() < TERMINAL_TOLERANCE,
        format!("{speed:.2} m/s ({vertical:.2} up) at {altitude:.0} m against {terminal:.2} m/s, where the drag in Nova's air ({:.4} kg/m³) equals {mass:.1} kg's weight", air_here.density_kg_m3),
    )?;

    ctx.step("down; back to the space centre");
    wait_vessels(ctx, "the drop to land", 300, |v| vessel(v, id).is_ok_and(|x| x["situation"] == "LANDED" || x["situation"] == "SPLASHED"))?;
    enter(ctx, "SPACECENTER")?;

    ctx.step(format!("a second drop through {DROP_ALTITUDE} m at {FAST_DROP} m/s: staged, the chute breaks off (AERO-17)"));
    // Under physics just before it reaches 8 km: its fall through thinner
    // air has not slowed it yet. At terminal speed the dynamic pressure is
    // the weight over the drag area (a few kPa for this probe), whatever
    // the height, so only a probe well above it can break the chute.
    let at_8km = 0.5 * aero::air(Some(&kerbin), DROP_ALTITUDE).density_kg_m3 * FAST_DROP * FAST_DROP;
    ctx.metric("fast_drop_q_at_8km_pa", format!("{at_8km:.0}"));
    let (fast, _) = place_drop(ctx, "Fast Drop", FAST_DROP, DROP_LONGITUDE_DEG + 1.0, delay + FAST_MARGIN)?;
    let (chute, probe, _) = fly_drop(ctx, fast)?;
    // Staged once the air is thick enough to break it.
    let q = wait_until(ctx, &format!("dynamic pressure above {MAX_DEPLOY_Q} Pa"), 30, |ctx| {
        let hook = nova(ctx, "aero", json!({}))?;
        let q = hook["parts"].as_array().and_then(|a| a.iter().find(|e| f(&e["id"]) as u32 == chute)).map_or(0.0, |e| f(&e["dynamic_pressure"]));
        Ok((q > 1.1 * MAX_DEPLOY_Q).then_some(q))
    })?;
    ctx.step(format!("  staged at {q:.0} Pa"));
    command_ok(ctx, "stage", "stage", json!({}))?;
    let v = wait_vessels(ctx, "the chute to break off", 30, |v| {
        let holding = |p: u32| v["vessels"].as_array().and_then(|a| a.iter().find(|x| numbers_of_parts(x).contains(&p))).map(|x| f(&x["id"]) as u32);
        matches!((holding(chute), holding(probe)), (Some(a), Some(b)) if a != b)
    })?;
    let of = |p: u32| v["vessels"].as_array().and_then(|a| a.iter().find(|x| numbers_of_parts(x).contains(&p))).cloned().unwrap_or(Value::Null);
    let (cv, pv) = (of(chute), of(probe));
    ctx.check(numbers_of_parts(&cv) == vec![chute], format!("the chute is a vessel of its own on the server (vessel {})", cv["id"]))?;
    ctx.check(numbers_of_parts(&pv) == vec![probe], format!("the probe flies on without it (vessel {})", pv["id"]))?;
    ctx.check(v["server_active"] == pv["id"] && v["ksp_active"] == pv["id"], format!("and is the vessel flown (server {}, KSP {})", v["server_active"], v["ksp_active"]))?;
    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}

fn numbers_of_parts(v: &Value) -> Vec<u32> {
    numbers(&Value::Array(v["parts"].as_array().map(|a| a.iter().map(|p| p["id"].clone()).collect()).unwrap_or_default())).into_iter().map(|x| x as u32).collect()
}
