//! Scenarios for the world beyond one flight: vessels on rails in the
//! server's world, shown by KSP as ghosts (specs/architecture.md D10-D12),
//! the tracking station, time warp, sphere-of-influence changes, physics
//! range, and the active-vessel rule.
//!
//! They need an install with Nova.Client in it and a server that accepts
//! the development placement command (the pruned install is started with
//! NOVA_DEV_COMMANDS=1): the vessels these scenarios work with are put
//! straight into their orbits. Each asserts on both sides: KSP's, through
//! the driver's `nova` command (ksp_vessels, tracking, pointer, bodies,
//! orbit_probe, stock_patch), and the server's, through the topic channel.

use crate::nova::{command_ok, dist, f, finish, new_game, nova, ready, server_log_lines, status, to_pad, topics, vec3, wait_status};
use crate::scenario::{Ctx, Needs, Scenario};
use anyhow::{anyhow, bail, Result};
use nova_proto::control as cp;
use nova_proto::topics as tp;
use nova_scripted_client::topics::TopicProbe;
use nova_server::orbit;
use nova_server::trajectory::{self, PatchEnd, Trajectory};
use nova_server::world::Orbit;
use nova_sim::{Ephemeris, OrbitalElements};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

pub const ALL: &[Scenario] = &[
    Scenario {
        name: "fleet/ephemeris",
        about: "the server's ephemeris and Kepler propagation against KSP's own: body positions over ten years, the Sun's direction, body rotation, a stock-propagated orbit over a thousand turns, and stock's patched conics for a Mun flyby",
        ..Scenario::ksp(Needs::PRUNED, ephemeris)
    },
    Scenario {
        name: "fleet/tracking",
        about: "the tracking station lists exactly the server's vessels, as ghosts with the server's ids, names and orbits; selection and hover report the server's ids; Terminate and Recover go to the server; Fly materialises an orbiting vessel and a landed one where the server has them",
        ..Scenario::ksp(Needs::PRUNED, tracking)
    },
    Scenario {
        name: "fleet/warp",
        about: "time warp on rails: the orbit is handed to the server and back (OnRails, SetOrbit), KSP warps through many orbits with a ghost in the map view, and off rails the vessel is where the server's orbit says",
        ..Scenario::ksp(Needs::PRUNED, warp)
    },
    Scenario {
        name: "fleet/soi",
        about: "a sphere-of-influence change under warp: the server makes it, at the instant its patches said, KSP follows by SetOrbit for the flown vessel and for a ghost, and warp is held down through it",
        ..Scenario::ksp(Needs::PRUNED, soi)
    },
    Scenario {
        name: "fleet/bodies",
        about: "switching between vessels low over different bodies: KSP's world turns with the flown vessel's body and no other, KSP has it over the ground the server has it over, and stock throws nothing",
        ..Scenario::ksp(Needs::PRUNED, bodies)
    },
    Scenario {
        name: "fleet/rendezvous",
        about: "physics range is the server's decision: a ghost that comes within range of the active vessel is materialised where its orbit has it, and torn down to a ghost again when it leaves; the active vessel's part tree is kept throughout",
        ..Scenario::ksp(Needs::PRUNED, rendezvous)
    },
    Scenario {
        name: "fleet/saves",
        about: "quicksave, quickload and revert with several vessels: materialised vessels that match are reused, ghosts come back on their orbits, and a launch among them reverts to the pad",
        ..Scenario::ksp(Needs::PRUNED, fleet_saves)
    },
    Scenario {
        name: "fleet/wreck",
        about: "the active vessel's root is destroyed: with a controllable vessel standing nearby the server flies that; with nothing controllable left it ends the flight at the tracking station, where the wreckage is listed, and says why",
        ..Scenario::ksp(Needs::PRUNED, wreck)
    },
    Scenario {
        name: "fleet/wreck-stock",
        about: "the same on KSP's own ground, where the client is the one to find a vessel below it (BelowTerrain)",
        ..Scenario::ksp(Needs::STOCKS_GROUND, wreck)
    },
];

const KERBIN: u32 = 1;
const MUN: u32 = 2;
const DUNA: u32 = 6;
const KERBIN_MU: f64 = 3.5316000e12;

// ---- Helpers ----------------------------------------------------------------

fn ksp_vessels(ctx: &mut Ctx) -> Result<Value> {
    nova(ctx, "ksp_vessels", json!({}))
}

fn ksp_vessel(all: &Value, id: u32) -> Result<&Value> {
    all["vessels"].as_array().and_then(|a| a.iter().find(|v| v["id"] == id)).ok_or_else(|| anyhow!("KSP has no vessel {id}: {all}"))
}

/// Put a craft straight into an orbit about `body` (DevPlace). Angles in
/// radians. Returns the server's vessel id.
pub(crate) fn place(ctx: &mut Ctx, name: &str, body: u32, el: &OrbitalElements, activate: bool) -> Result<u32> {
    let r = command_ok(
        ctx,
        "dev_place",
        "dev_place",
        json!({
            "craft": "slice", "name": name, "body": body, "activate": activate,
            "sma": el.semi_major_axis, "ecc": el.eccentricity, "inc": el.inclination, "lan": el.lan,
            "argp": el.arg_periapsis, "mna": el.mean_anomaly_at_epoch, "epoch": el.epoch,
        }),
    )?;
    Ok(f(&r["vessel"]) as u32)
}

fn place_on_pad(ctx: &mut Ctx, name: &str) -> Result<u32> {
    let r = command_ok(ctx, "dev_place", "dev_place", json!({"craft": "slice", "name": name, "site": "LaunchPad"}))?;
    Ok(f(&r["vessel"]) as u32)
}

pub(crate) fn circular(radius: f64, phase: f64) -> OrbitalElements {
    OrbitalElements { mean_anomaly_at_epoch: phase, ..OrbitalElements::circular(radius) }
}

/// Ask the server for a scene, as a building click does, and wait for KSP
/// to be in it with the desired world applied.
pub(crate) fn enter(ctx: &mut Ctx, scene: &str) -> Result<()> {
    command_ok(ctx, "request_scene", "request_scene", json!({"scene": scene}))?;
    arrive(ctx, scene)
}

pub(crate) fn arrive(ctx: &mut Ctx, scene: &str) -> Result<()> {
    let mut conds = vec![format!("scene=={scene}"), "transitioning==false".to_string()];
    if scene == "FLIGHT" {
        conds.push("flight_ready==true".into());
    }
    let conds: Vec<&str> = conds.iter().map(String::as_str).collect();
    ctx.wait(&conds, 240)?;
    wait_status(ctx, &format!("the desired world for {scene} to be applied"), 60, |s| s["desired_applied"] == true && s["scene"] == scene)?;
    Ok(())
}

/// Select a vessel in the tracking station and press Fly: stock's own
/// handlers, which the patches turn into SwitchTo and RequestScene.
fn fly_from_station(ctx: &mut Ctx, id: u32) -> Result<()> {
    nova(ctx, "ts_select", json!({"vessel": id}))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let t = nova(ctx, "tracking", json!({}))?;
        if t["selected"] == id && t["fly_enabled"] == true {
            break;
        }
        if Instant::now() > deadline {
            bail!("the tracking station did not select vessel {id}: {t}");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    nova(ctx, "ts_fly", json!({}))?;
    arrive(ctx, "FLIGHT")?;
    wait_status(ctx, "the server's active vessel to be the one flown", 30, |s| s["server_active"] == id)?;
    Ok(())
}

/// The first patch of a vessel's orbit topic, as the server's types.
fn server_patch(ui: &TopicProbe, id: u32) -> Result<(Orbit, f64)> {
    let o = ui.orbits.get(&id).ok_or_else(|| anyhow!("no orbit topic for vessel {id}"))?;
    let p = o.patches.first().ok_or_else(|| anyhow!("vessel {id} has no orbit patch: {o:?}"))?;
    let e = p.elements.ok_or_else(|| anyhow!("a patch without elements"))?;
    Ok((
        Orbit {
            body: p.body,
            elements: OrbitalElements {
                semi_major_axis: e.semi_major_axis,
                eccentricity: e.eccentricity,
                inclination: e.inclination,
                lan: e.lan,
                arg_periapsis: e.argument_of_periapsis,
                mean_anomaly_at_epoch: e.mean_anomaly_at_epoch,
                epoch: e.epoch,
            },
        },
        p.mu,
    ))
}

/// How far KSP has a vessel from where the server's orbit for it says it
/// is at KSP's own UT, metres. Both read at one instant of KSP's clock.
pub(crate) fn disagreement(ctx: &mut Ctx, ui: &mut TopicProbe, id: u32) -> Result<(f64, f64)> {
    ui.sync()?;
    let (orbit, mu) = server_patch(ui, id)?;
    let all = ksp_vessels(ctx)?;
    let v = ksp_vessel(&all, id)?;
    let ut = f(&all["ut"]);
    let (p, _) = orbit::state_at(mu, &orbit.elements, ut).ok_or_else(|| anyhow!("the server's orbit for vessel {id} has no state"))?;
    if v["body"] != orbit.body {
        bail!("vessel {id} is at body {} in KSP and {} on the server", v["body"], orbit.body);
    }
    Ok((dist(vec3(&v["position"]), p), ut))
}

/// [`disagreement`] for a vessel KSP draws from the stream, once the
/// playout has caught up with a change of warp (it restarts its clock and
/// draws from the snapshots it has until new ones come): read until it is
/// within `bound`, for at most 10 s; the last reading.
fn drawn_agreement(ctx: &mut Ctx, ui: &mut TopicProbe, id: u32, bound: f64) -> Result<(f64, f64)> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (d, ut) = disagreement(ctx, ui, id)?;
        if d < bound || Instant::now() > deadline {
            return Ok((d, ut));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Wait until `count` of the materialised vessels are placed from the
/// server's stream, each with the server's mass, the flown one in the
/// server's physics (D31). Returns the mod's status then.
fn unpacked(ctx: &mut Ctx, count: usize) -> Result<Value> {
    crate::nova::wait_vessels(ctx, &format!("{count} vessel(s) placed from the server's stream"), 60, |v| {
        v["vessels"].as_array().is_some_and(|a| a.iter().filter(|x| crate::nova::in_physics(x) && x["server_mass"].is_number()).count() >= count)
    })?;
    status(ctx)
}

/// The flown vessel's specific orbital energy about Kerbin, J/kg, at its
/// centre of mass, from the server's newest snapshot (its root's motion,
/// and the centre of mass its response model gives): the server's truth.
fn orbital_energy(ctx: &mut Ctx, id: u32) -> Result<f64> {
    let s = nova(ctx, "snapshot", json!({}))?;
    let m = s["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).cloned().ok_or_else(|| anyhow!("no snapshot of vessel {id}"))?;
    if f(&s["response"]["vessel"]) as u32 != id {
        bail!("vessel {id} is not flown in the server's physics: {s}");
    }
    let q = [f(&m["rotation"][0]), f(&m["rotation"][1]), f(&m["rotation"][2]), f(&m["rotation"][3])];
    let c = crate::nova::quat_rotate(q, vec3(&s["response"]["centre_of_mass"]));
    let (r, v, w) = (vec3(&m["position"]), vec3(&m["velocity"]), vec3(&m["angular_velocity"]));
    let at = [0, 1, 2].map(|i| r[i] + c[i]);
    let spin = [w[1] * c[2] - w[2] * c[1], w[2] * c[0] - w[0] * c[2], w[0] * c[1] - w[1] * c[0]];
    let speed2 = (0..3).map(|i| (v[i] + spin[i]).powi(2)).sum::<f64>();
    Ok(speed2 / 2.0 - KERBIN_MU / dist(at, [0.0; 3]))
}

/// End a vessel whole: put it 50 m below its ground (DevSetMotion), where
/// the server destroys it, every part with it: on KSP's ground once KSP's
/// backstop has reported it (BelowTerrain, architecture §5.10), on its own by
/// itself.
fn bury(ctx: &mut Ctx, id: u32) -> Result<()> {
    let s = nova(ctx, "snapshot", json!({}))?;
    let m = s["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).cloned().ok_or_else(|| anyhow!("no snapshot of vessel {id}"))?;
    let (r, v) = (vec3(&m["position"]), vec3(&m["velocity"]));
    let n = dist(r, [0.0; 3]);
    let p = [0, 1, 2].map(|i| r[i] - r[i] / n * 50.0);
    command_ok(
        ctx,
        "dev_set_motion",
        "dev_set_motion",
        json!({"vessel": id, "px": p[0], "py": p[1], "pz": p[2], "vx": v[0], "vy": v[1], "vz": v[2], "translation_only": "true"}),
    )?;
    Ok(())
}

pub(crate) fn subscribe_all(ctx: &mut Ctx, ids: &[u32]) -> Result<TopicProbe> {
    let mut subs = vec![(tp::TopicKind::Vessels, 0), (tp::TopicKind::Session, 0), (tp::TopicKind::Clock, 0)];
    subs.extend(ids.iter().map(|id| (tp::TopicKind::VesselOrbit, *id)));
    topics(ctx, &subs)
}

/// KSP's vessels are exactly the server's: the same ids, each with the
/// server's name, kind and situation; the materialised ones are the ones
/// the server says, and no other has a part object.
fn check_same_world(ctx: &mut Ctx, ui: &mut TopicProbe, what: &str) -> Result<Value> {
    ui.sync()?;
    let all = ksp_vessels(ctx)?;
    let ksp: BTreeMap<u32, &Value> = all["vessels"].as_array().into_iter().flatten().map(|v| (f(&v["id"]) as u32, v)).collect();
    let server: BTreeSet<u32> = ui.vessels.keys().copied().collect();
    ctx.check(ksp.keys().copied().collect::<BTreeSet<_>>() == server, format!("{what}: KSP's vessels are exactly the server's ({:?} and {server:?})", ksp.keys().collect::<Vec<_>>()))?;
    let mut wrong = Vec::new();
    for (id, s) in &ui.vessels {
        let Some(k) = ksp.get(id) else { continue };
        let kind = match tp::VesselKind::try_from(s.kind) {
            Ok(tp::VesselKind::Probe) => "Probe",
            Ok(tp::VesselKind::Ship) => "Ship",
            _ => "Debris",
        };
        if k["name"] != s.name.as_str() || k["type"] != kind {
            wrong.push(format!("vessel {id}: KSP {} ({}), server {} ({kind})", k["name"], k["type"], s.name));
        }
        if (k["materialised"] == true) != s.materialised || (k["ghost"] == true) == s.materialised {
            wrong.push(format!("vessel {id}: materialised {} in KSP (ghost {}), {} on the server", k["materialised"], k["ghost"], s.materialised));
        }
        if !s.materialised && (k["part_objects"] != 0 || k["loaded"] == true) {
            wrong.push(format!("vessel {id}: a ghost with {} part objects", k["part_objects"]));
        }
        if k["body"] != s.body {
            wrong.push(format!("vessel {id}: at body {} in KSP, {} on the server", k["body"], s.body));
        }
    }
    ctx.check(wrong.is_empty(), format!("{what}: each with the server's name, kind, body and materialisation {wrong:?}"))?;
    Ok(all.clone())
}

fn elements_of(v: &Value) -> OrbitalElements {
    OrbitalElements {
        semi_major_axis: f(&v["sma"]),
        eccentricity: f(&v["ecc"]),
        inclination: f(&v["inc"]),
        lan: f(&v["lan"]),
        arg_periapsis: f(&v["argp"]),
        mean_anomaly_at_epoch: f(&v["mna"]),
        epoch: f(&v["epoch"]),
    }
}

/// The body table as the mod reports it, as the server takes it.
pub(crate) fn ephemeris_of(bodies: &Value) -> Result<Ephemeris> {
    let defs: Vec<cp::BodyDef> = bodies["bodies"]
        .as_array()
        .ok_or_else(|| anyhow!("no bodies"))?
        .iter()
        .map(|b| {
            let parent = f(&b["parent"]) as i32;
            cp::BodyDef {
                index: f(&b["index"]) as u32,
                name: b["name"].as_str().unwrap_or("").to_string(),
                parent,
                mu: f(&b["mu"]),
                radius: f(&b["radius"]),
                soi_radius: f(&b["soi"]),
                rotates: b["rotates"] == true,
                rotation_period: f(&b["rotation_period"]),
                initial_rotation: f(&b["initial_rotation"]),
                tidally_locked: b["tidally_locked"] == true,
                ocean: b["ocean"].as_bool(),
                highest_terrain_m: b["highest_terrain_m"].as_f64(),
                // The ephemeris check needs no terrain.
                lattice: None,
                orbit: (parent >= 0).then(|| {
                    let e = elements_of(&b["orbit"]);
                    cp::Orbit {
                        body: parent as u32,
                        semi_major_axis: e.semi_major_axis,
                        eccentricity: e.eccentricity,
                        inclination: e.inclination,
                        lan: e.lan,
                        argument_of_periapsis: e.arg_periapsis,
                        mean_anomaly_at_epoch: e.mean_anomaly_at_epoch,
                        epoch: e.epoch,
                    }
                }),
            }
        })
        .collect();
    Ok(Ephemeris::new(nova_server::catalog::bodies_from_proto(&defs).map_err(|e| anyhow!("KSP's body table: {e}"))?))
}

/// A transfer that flies by the Mun (as in the server's own tests): from a
/// 100 km periapsis at UT `start` to the Mun's orbit, aimed so that the Mun
/// is `lead` degrees short of the transfer's apoapsis when the vessel gets
/// there, half an orbit later.
fn mun_transfer(eph: &Ephemeris, lead_deg: f64, start: f64) -> Result<OrbitalElements> {
    let kerbin = trajectory::body(eph, KERBIN).ok_or_else(|| anyhow!("no Kerbin"))?;
    let mun = trajectory::body(eph, MUN).ok_or_else(|| anyhow!("no Mun"))?;
    let mun_el = mun.orbit.ok_or_else(|| anyhow!("the Mun has no orbit"))?;
    let (rp, ra) = (kerbin.radius + 100_000.0, mun_el.semi_major_axis);
    let a = 0.5 * (rp + ra);
    let vp = (kerbin.mu * (2.0 / rp - 1.0 / a)).sqrt();
    let half = std::f64::consts::PI * (a * a * a / kerbin.mu).sqrt();
    // Where the Mun is when the vessel arrives (its orbit is circular and
    // equatorial in stock); the apoapsis is `lead` beyond that, and the
    // periapsis opposite the apoapsis.
    let (p, _) = trajectory::body_state(eph, mun, start + half);
    let periapsis = p[1].atan2(p[0]) + lead_deg.to_radians() - std::f64::consts::PI;
    let (sin, cos) = periapsis.sin_cos();
    orbit::from_state(kerbin.mu, [rp * cos, rp * sin, 0.0], [-vp * sin, vp * cos, 0.0], start).ok_or_else(|| anyhow!("no transfer orbit"))
}

// ---- fleet/ephemeris -----------------------------------------------------------

/// Nova's air (the install's `GameData/Nova/Data/Bodies`, what the server
/// reads) against stock's own at the altitudes the `bodies` hook samples:
/// the transcription's check against the real game (AERO-2). KSP evaluates
/// its curves in `float`: 1e-5 relative, and as near zero as a `float` can
/// say next to the curve's largest value (1 m below the top KSP's pressure
/// is rounding).
fn air(ctx: &mut Ctx, bodies: &Value) -> Result<()> {
    ctx.step("the air: Nova's data against KSP's own");
    let catalog = nova_server::catalog::Catalog::from_dirs(None, &[ctx.ksp.ksp_dir.join("GameData/Nova/Data")]);
    let close = |ours: f64, ksp: f64, scale: f64| (ours - ksp).abs() <= 1e-5 * ksp.abs() + f64::from(f32::EPSILON) * scale;
    let (mut with_air, mut wrong, mut samples) = (Vec::new(), Vec::new(), 0);
    for b in bodies["bodies"].as_array().into_iter().flatten() {
        let name = b["name"].as_str().unwrap_or("");
        if b["air"].is_null() {
            continue;
        }
        with_air.push(name.to_string());
        let Some(a) = catalog.atmospheres().get(name) else { continue };
        if a.depth_m != f(&b["air"]["depth_m"]) {
            wrong.push(format!("{name}: depth {} against KSP's {}", a.depth_m, b["air"]["depth_m"]));
        }
        let (p0, rho0) = (a.pressure_pa(0.0), a.density_kg_m3(0.0));
        for s in b["air"]["samples"].as_array().into_iter().flatten() {
            samples += 1;
            let h = f(&s["altitude_m"]);
            let ours = [a.pressure_pa(h), a.temperature_k(h), a.density_kg_m3(h), a.speed_of_sound_m_s(h)];
            let ksp = [f(&s["pa"]), f(&s["k"]), f(&s["kg_m3"]), f(&s["m_s"])];
            if !(close(ours[0], ksp[0], p0) && close(ours[1], ksp[1], 0.0) && close(ours[2], ksp[2], rho0) && close(ours[3], ksp[3], 0.0)) {
                wrong.push(format!("{name} at {h} m: ours {ours:?}, KSP's {ksp:?}"));
            }
        }
    }
    let missing: Vec<&String> = with_air.iter().filter(|n| !catalog.atmospheres().contains_key(n.as_str())).collect();
    ctx.check(!with_air.is_empty() && missing.is_empty(), format!("every body with air in KSP has a body file ({with_air:?}; missing {missing:?})"))?;
    ctx.check(samples > 0 && wrong.is_empty(), format!("Nova's pressure, temperature, density and speed of sound are stock's at {samples} samples {wrong:?}"))
}

fn ephemeris(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    enter(ctx, "TRACKSTATION")?;

    ctx.step("body positions: the server's ephemeris against KSP's own orbits, over ten years");
    let year = 9_203_545.0;
    let uts: Vec<f64> = (0..400).map(|k| k as f64 * year * 10.0 / 400.0 + 1234.5).collect();
    let bodies = nova(ctx, "bodies", json!({"uts": uts}))?;
    let eph = ephemeris_of(&bodies)?;
    air(ctx, &bodies)?;
    let now = f(&bodies["ut"]);
    let (mut worst_rel, mut worst_abs, mut worst_vel, mut worst_name) = (0.0f64, 0.0f64, 0.0f64, String::new());
    let (mut worst_scene, mut worst_meridian) = (0.0f64, 0.0f64);
    let mut count = 0;
    for b in bodies["bodies"].as_array().into_iter().flatten() {
        let index = f(&b["index"]) as u32;
        let body = trajectory::body(&eph, index).ok_or_else(|| anyhow!("body {index}"))?;
        // Rotation: where the prime meridian points now.
        // Rotation: how far the body has turned by now. (Which way the
        // meridian then points is checked in flight, where stock turns the
        // bodies: fleet/tracking.)
        if body.rotation.rotates {
            let angle = nova_server::world::meridian(body, now);
            let d = (angle - f(&b["rotation_angle"])).rem_euclid(std::f64::consts::TAU);
            worst_meridian = worst_meridian.max(d.min(std::f64::consts::TAU - d));
        }
        if f(&b["parent"]) < 0.0 {
            continue;
        }
        for at in b["at"].as_array().into_iter().flatten() {
            let ut = f(&at["ut"]);
            let (p, v) = trajectory::body_state(&eph, body, ut);
            let (kp, kv) = (vec3(&at["position"]), vec3(&at["velocity"]));
            let r = dist(kp, [0.0; 3]);
            let d = dist(p, kp);
            if d / r > worst_rel {
                worst_rel = d / r;
                worst_abs = d;
                worst_name = format!("{} at UT {ut:.0}", body.name);
            }
            worst_vel = worst_vel.max(dist(v, kv) / dist(kv, [0.0; 3]));
            count += 1;
        }
        // Where the scene has the body now (what is drawn) against the
        // server's position for it at the same UT.
        let (p, _) = trajectory::body_state(&eph, body, now);
        let d = dist(p, vec3(&b["scene_position"])) / dist(p, [0.0; 3]);
        worst_scene = worst_scene.max(d);
    }
    ctx.metric("ephemeris_samples", count);
    ctx.metric("ephemeris_worst_relative_position_error", format!("{worst_rel:.3e}"));
    ctx.metric("ephemeris_worst_position_error_m", format!("{worst_abs:.3}"));
    ctx.metric("ephemeris_worst_relative_velocity_error", format!("{worst_vel:.3e}"));
    ctx.metric("ephemeris_worst_scene_position_relative_error", format!("{worst_scene:.3e}"));
    ctx.metric("body_rotation_worst_meridian_error_rad", format!("{worst_meridian:.3e}"));
    ctx.check(count > 5_000, format!("{count} samples over {} bodies", bodies["bodies"].as_array().map_or(0, Vec::len)))?;
    ctx.check(worst_rel < 1e-9, format!("every body where KSP's orbit has it, to {worst_rel:.2e} of its distance ({worst_abs:.3} m, worst: {worst_name})"))?;
    ctx.check(worst_vel < 1e-9, format!("and moving as KSP has it, to {worst_vel:.2e}"))?;
    // The scene's bodies are placed in single precision about the camera.
    ctx.check(worst_scene < 1e-5, format!("the bodies as drawn now are where the server has them, to {worst_scene:.2e} of their distance"))?;
    ctx.check(worst_meridian < 1e-4, format!("every rotating body has turned as far as the server says, to {worst_meridian:.2e} rad"))?;

    ctx.step("the Sun's direction, which decides day and night");
    let mut worst_sun = 0.0f64;
    for b in bodies["bodies"].as_array().into_iter().flatten() {
        let index = f(&b["index"]) as u32;
        let Some(s) = trajectory::sun_direction(&eph, index, now) else { continue };
        let d = dist(s, vec3(&b["sun_direction"]));
        worst_sun = worst_sun.max(d);
    }
    ctx.metric("sun_direction_worst_error_rad", format!("{worst_sun:.3e}"));
    ctx.check(worst_sun < 1e-5, format!("from every body, to {worst_sun:.2e} rad"))?;

    ctx.step("a stock Orbit against the server's Kepler propagation: an inclined ellipse over a thousand turns, and a hyperbola");
    let ellipse = OrbitalElements { semi_major_axis: 1_100_000.0, eccentricity: 0.35, inclination: 0.6, lan: 1.2, arg_periapsis: 2.3, mean_anomaly_at_epoch: 0.4, epoch: 5_000.0 };
    let hyperbola = orbit::from_state(KERBIN_MU, [700_000.0, 100_000.0, 50_000.0], [-300.0, 3_900.0, 500.0], 2_000.0).ok_or_else(|| anyhow!("no hyperbola"))?;
    for (name, el, span) in [("ellipse", ellipse, 1_000.0 * orbit::period(KERBIN_MU, &ellipse)), ("hyperbola", hyperbola, 20_000.0)] {
        let uts: Vec<f64> = (0..300).map(|k| el.epoch + span * k as f64 / 299.0).collect();
        let probe = nova(ctx, "orbit_probe", json!({"body": KERBIN, "sma": el.semi_major_axis, "ecc": el.eccentricity, "inc": el.inclination, "lan": el.lan, "argp": el.arg_periapsis, "mna": el.mean_anomaly_at_epoch, "epoch": el.epoch, "uts": uts}))?;
        let (mut worst, mut worst_v) = (0.0f64, 0.0f64);
        for at in probe["at"].as_array().into_iter().flatten() {
            let (p, v) = orbit::state_at(KERBIN_MU, &el, f(&at["ut"])).ok_or_else(|| anyhow!("no state"))?;
            worst = worst.max(dist(p, vec3(&at["position"])));
            worst_v = worst_v.max(dist(v, vec3(&at["velocity"])));
        }
        ctx.metric(&format!("kepler_{name}_worst_position_error_m"), format!("{worst:.4}"));
        ctx.metric(&format!("kepler_{name}_worst_velocity_error_m_s"), format!("{worst_v:.6}"));
        ctx.check(worst < 1.0 && worst_v < 1e-2, format!("the {name}: within {worst:.4} m and {worst_v:.2e} m/s of KSP's own orbit over {span:.0} s"))?;
    }

    ctx.step("patched conics: the server's Mun flyby against stock's solver");
    let transfer = mun_transfer(&eph, 14.0, now + 600.0)?;
    let ours = Trajectory::new(&eph, Orbit { body: KERBIN, elements: transfer }, transfer.epoch);
    let stock = nova(ctx, "stock_patch", json!({"body": KERBIN, "sma": transfer.semi_major_axis, "ecc": transfer.eccentricity, "inc": transfer.inclination, "lan": transfer.lan, "argp": transfer.arg_periapsis, "mna": transfer.mean_anomaly_at_epoch, "epoch": transfer.epoch, "ut": transfer.epoch, "patches": 3}))?;
    let stock = stock.as_array().cloned().unwrap_or_default();
    ctx.check(ours.patches.len() >= 3 && matches!(ours.patches[0].end_kind, PatchEnd::Encounter { to: MUN }) && matches!(ours.patches[1].end_kind, PatchEnd::Escape { to: KERBIN }), format!("the server: Kerbin, the Mun, Kerbin again ({:?})", ours.patches.iter().map(|p| p.end_kind).collect::<Vec<_>>()))?;
    ctx.check(stock.len() >= 3 && stock[0]["end"] == "ENCOUNTER" && stock[1]["end"] == "ESCAPE" && stock[1]["body"] == MUN, format!("stock: the same three patches ({:?})", stock.iter().map(|p| p["end"].clone()).collect::<Vec<_>>()))?;
    let enter_error = (f(&stock[0]["end_ut"]) - ours.patches[0].end).abs();
    let leave_error = (f(&stock[1]["end_ut"]) - ours.patches[1].end).abs();
    ctx.metric("soi_entry_time_difference_from_stock_s", format!("{enter_error:.3}"));
    ctx.metric("soi_exit_time_difference_from_stock_s", format!("{leave_error:.3}"));
    let mun_orbit = elements_of(&stock[1]);
    let about_mun = &ours.patches[1].orbit.elements;
    let pe_error = (orbit::periapsis(&mun_orbit) - orbit::periapsis(about_mun)).abs();
    ctx.metric("mun_periapsis_difference_from_stock_m", format!("{pe_error:.1}"));
    // Stock finds the crossing by iteration to a tolerance; the server
    // bisects to the last bit.
    ctx.check(enter_error < 5.0 && leave_error < 30.0, format!("the crossings within {enter_error:.3} s and {leave_error:.3} s of stock's"))?;
    ctx.check(pe_error < 2_000.0 && (mun_orbit.eccentricity - about_mun.eccentricity).abs() < 0.01, format!("and the same hyperbola about the Mun (periapsis within {pe_error:.0} m)"))?;

    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}

// ---- fleet/tracking ---------------------------------------------------------------

fn tracking(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;

    ctx.step("five vessels straight onto rails: three in orbit, two standing at the launch site");
    let alpha = place(ctx, "Alpha Relay", KERBIN, &circular(700_000.0, 0.0), false)?;
    let beta = place(ctx, "Beta", KERBIN, &OrbitalElements { eccentricity: 0.1, inclination: 0.3, lan: 0.5, ..circular(900_000.0, 1.0) }, false)?;
    let gamma = place(ctx, "Gamma", MUN, &circular(260_000.0, 2.0), false)?;
    let pad = place_on_pad(ctx, "Pad Sitter")?;
    let doomed = place_on_pad(ctx, "To Recover")?;
    let ids = [alpha, beta, gamma, pad, doomed];
    let mut ui = subscribe_all(ctx, &ids)?;
    ctx.check(ui.vessels.len() == 5 && ui.vessels.values().all(|v| v.on_rails && !v.materialised), "the server's world: five vessels, all on rails, none materialised")?;
    ctx.check(ui.vessels[&gamma].body_name == "Mun" && ui.vessels[&pad].situation == tp::Situation::Landed as i32 && ui.vessels[&alpha].orbit.is_some_and(|o| (o.periapsis - 100_000.0).abs() < 1.0), "with their bodies, situations and orbits")?;

    ctx.step("the tracking station");
    enter(ctx, "TRACKSTATION")?;
    let all = check_same_world(ctx, &mut ui, "tracking station")?;
    let station = nova(ctx, "tracking", json!({}))?;
    let rows: BTreeMap<u32, String> = station["rows"].as_array().into_iter().flatten().map(|r| (f(&r["id"]) as u32, r["name"].as_str().unwrap_or("").to_string())).collect();
    let expected: BTreeMap<u32, String> = ui.vessels.iter().map(|(id, v)| (*id, v.name.clone())).collect();
    ctx.check(rows == expected, format!("stock's vessel list has exactly the server's vessels, by id and name: {rows:?}"))?;
    ctx.check(all["vessels"].as_array().is_some_and(|a| a.iter().all(|v| v["map_object"] == true && v["orbit_renderer"] == true && v["discovery"] == "Owned")), "every one has a map icon and an orbit line of stock's making, and is owned")?;
    let mut worst = 0.0f64;
    for id in [alpha, beta, gamma] {
        let (d, _) = disagreement(ctx, &mut ui, id)?;
        worst = worst.max(d);
    }
    ctx.metric("ghost_position_error_m", format!("{worst:.4}"));
    ctx.check(worst < 1.0, format!("each orbiting ghost is where the server's orbit has it (within {worst:.4} m)"))?;
    let k = ksp_vessel(&all, pad)?;
    ctx.check(k["situation"] == "LANDED" && (f(&k["latitude"]) + 0.0972).abs() < 0.01 && (f(&k["longitude"]) + 74.5577).abs() < 0.01, format!("the landed ghost is at the launch pad ({}, {})", k["latitude"], k["longitude"]))?;

    ctx.step("warp in the tracking station: stock's warp buttons ask the server (SetWarp), and its clock is the game's (D30)");
    // Stock's welcome to the building holds time warp until it is closed.
    nova(ctx, "dismiss_dialogs", json!({}))?;
    let asked_before = f(&status(ctx)?["set_warps_sent"]);
    let ut0 = f(&status(ctx)?["ut"]);
    let asked = nova(ctx, "player_warp", json!({"index": 5, "button": true}))?;
    ctx.check(asked["asked"] == 1, format!("the button asked once ({asked})"))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while f(&nova(ctx, "snapshot", json!({}))?["warp_rate"]) != 1_000.0 {
        if Instant::now() > deadline {
            bail!("the server's clock did not go to 1000x");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_secs(2));
    let shown = f(&status(ctx)?["warp_shown"]);
    let ut1 = f(&status(ctx)?["ut"]);
    nova(ctx, "player_warp", json!({"index": 0, "button": true}))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while f(&nova(ctx, "snapshot", json!({}))?["warp_rate"]) != 1.0 {
        if Instant::now() > deadline {
            bail!("the server's clock did not come back to real time");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let sent = f(&status(ctx)?["set_warps_sent"]) - asked_before;
    ctx.check(sent == 2.0 && shown == 1_000.0, format!("two clicks, two SetWarp ({sent}); stock's display followed the server's rate ({shown}x)"))?;
    ctx.check(ut1 - ut0 > 1_000.0, format!("and KSP's UT ran with the server's clock ({:.0} s in a few seconds)", ut1 - ut0))?;
    let mut worst = 0.0f64;
    for id in [alpha, beta, gamma] {
        let (d, _) = disagreement(ctx, &mut ui, id)?;
        worst = worst.max(d);
    }
    ctx.check(worst < 1.0, format!("after the warp every orbiting ghost is where the server's orbit has it (within {worst:.4} m)"))?;

    ctx.step("selection and hover report the server's ids");
    nova(ctx, "ts_select", json!({"vessel": beta}))?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let pointer = loop {
        let p = nova(ctx, "pointer", json!({}))?;
        if p["selected"] == beta || Instant::now() > deadline {
            break p;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let station = nova(ctx, "tracking", json!({}))?;
    ctx.check(station["selected"] == beta && station["fly_enabled"] == true && station["map_target"] == beta, format!("stock selected the ghost and focused the map on it: {station}"))?;
    ctx.check(pointer["selected"] == beta && pointer["hovered"] == 0, format!("the pointer reports the selection: {}", pointer["frame"]))?;
    let revision = f(&pointer["revision"]);
    let p = nova(ctx, "pointer_enter", json!({"vessel": alpha, "where": "list"}))?;
    let anchor: Vec<f64> = p["anchor"].as_array().into_iter().flatten().map(f).collect();
    ctx.check(p["hovered"] == alpha && p["source"] == 1 && anchor.len() == 4 && anchor[2] > 20.0 && anchor[3] > 5.0, format!("hovering a row of the list: the server's id, source 1, the row's rectangle: {}", p["frame"]))?;
    ctx.check(p["frame"].as_str().is_some_and(|s| s.starts_with(&format!("[[{alpha},1,")) && s.contains(&format!("],{beta},[["))), "in the UI's wire shape, with the keep-out rectangles of the stock panels")?;
    let p2 = nova(ctx, "pointer", json!({}))?;
    ctx.check(p2["revision"] == p["revision"] && f(&p["revision"]) == revision + 1.0, "one change for the hover, and none while it lasts")?;
    let p = nova(ctx, "pointer_exit", json!({"vessel": alpha, "where": "list"}))?;
    ctx.check(p["hovered"] == 0 && p["frame"].as_str().is_some_and(|s| s.starts_with("[null,")), "and leaving it")?;
    let p = nova(ctx, "pointer_enter", json!({"vessel": gamma, "where": "map"}))?;
    ctx.check(p["hovered"] == gamma && p["source"] == 0, format!("hovering a map icon: source 0: {}", p["frame"]))?;
    nova(ctx, "pointer_exit", json!({"vessel": gamma, "where": "map"}))?;

    ctx.step("Terminate and Recover, by stock's buttons");
    nova(ctx, "ts_terminate", json!({}))?;
    wait_status(ctx, "the server's answer to Terminate", 30, |s| s["commands"]["terminate"]["done"] == true)?;
    ui.sync()?;
    ctx.check(!ui.vessels.contains_key(&beta), "Terminate: the vessel is gone from the server's world")?;
    wait_status(ctx, "the ghost to go", 30, |s| s["ghosts"] == 4)?;
    check_same_world(ctx, &mut ui, "after Terminate")?;
    let pointer = nova(ctx, "pointer", json!({}))?;
    ctx.check(pointer["selected"] == 0, "and nothing is selected")?;
    // An orbiting vessel cannot be recovered: stock does not offer it, and
    // the server refuses it if asked.
    nova(ctx, "ts_select", json!({"vessel": alpha}))?;
    std::thread::sleep(Duration::from_millis(500));
    let station = nova(ctx, "tracking", json!({}))?;
    ctx.check(station["selected"] == alpha && station["recover_enabled"] == false, "stock does not offer to recover a vessel in orbit")?;
    let warned = f(&status(ctx)?["warnings"]);
    nova(ctx, "ts_recover", json!({}))?;
    let s = wait_status(ctx, "the server's answer to Recover", 30, |s| s["commands"]["recover"]["done"] == true)?;
    ctx.check(s["commands"]["recover"]["status"] == "StatusRefused" && s["commands"]["recover"]["message"].as_str().is_some_and(|m| m.contains("Alpha Relay") && m.contains("Kerbin")), format!("and the server refuses it, saying why: {}", s["commands"]["recover"]["message"]))?;
    ui.sync()?;
    ctx.check(ui.vessels.contains_key(&alpha), "the vessel is still there")?;
    // The refusal is logged as a warning by the mod; it is the one expected.
    let warnings = warnings + (f(&status(ctx)?["warnings"]) - warned);
    nova(ctx, "ts_select", json!({"vessel": doomed}))?;
    std::thread::sleep(Duration::from_millis(500));
    let station = nova(ctx, "tracking", json!({}))?;
    ctx.check(station["selected"] == doomed && station["recover_enabled"] == true, "a vessel standing at the launch site can be recovered")?;
    nova(ctx, "ts_recover", json!({}))?;
    let s = wait_status(ctx, "the server's answer to Recover", 30, |s| s["commands"]["recover"]["done"] == true && s["commands"]["recover"]["ok"] == true)?;
    ctx.check(s["commands"]["recover"]["message"].as_str().is_some_and(|m| m.contains("To Recover") && m.contains("7 part(s)") && m.contains("RP-1")), format!("Recover says what came back: {}", s["commands"]["recover"]["message"]))?;
    wait_status(ctx, "the ghost to go", 30, |s| s["ghosts"] == 3)?;
    check_same_world(ctx, &mut ui, "after Recover")?;

    ctx.step("Fly the vessel in orbit");
    let reconciles = f(&status(ctx)?["reconcile"]["count"]);
    fly_from_station(ctx, alpha)?;
    let all = check_same_world(ctx, &mut ui, "flying Alpha")?;
    let k = ksp_vessel(&all, alpha)?;
    ctx.check(k["materialised"] == true && k["part_objects"] == 7 && k["situation"] == "ORBITING", format!("Alpha is materialised in orbit, part for part ({} parts)", k["part_objects"]))?;
    ctx.check(ui.session.is_some_and(|s| s.active_vessel == alpha && s.scene == tp::Scene::Flight as i32), "and is the server's active vessel, in flight")?;
    let count = f(&status(ctx)?["reconcile"]["count"]);
    ctx.check(count > reconciles, "from the server's desired world")?;
    // It was built on rails from the server's orbit; then physics took it.
    unpacked(ctx, 1)?;
    let before = ui.orbits[&alpha].clone();
    ui.sync()?;
    std::thread::sleep(Duration::from_millis(1500));
    ui.sync()?;
    ctx.check(!ui.vessels[&alpha].on_rails && ui.vessels[&alpha].materialised, "the server has it under physics now")?;
    let (shown, _) = server_patch(&ui, alpha)?;
    ctx.check((shown.elements.semi_major_axis - 700_000.0).abs() < 300.0 && shown.elements.eccentricity < 1e-3, format!("on the orbit it was placed in: the osculating orbit from KSP's state is {:.1} m by {:.5} (it was on rails at {:?})", shown.elements.semi_major_axis, shown.elements.eccentricity, before.patches.first().map(|p| p.periapsis)))?;
    let alt = f(&k["altitude"]);
    ctx.check((alt - 100_000.0).abs() < 200.0, format!("at {alt:.1} m"))?;

    ctx.step("back to the tracking station, and fly the one on the pad");
    enter(ctx, "TRACKSTATION")?;
    ui.sync()?;
    ctx.check(ui.vessels[&alpha].on_rails && !ui.vessels[&alpha].materialised && ui.vessels[&alpha].orbit.is_some_and(|o| (o.periapsis - 100_000.0).abs() < 500.0), format!("leaving the flight put Alpha back on rails, on the orbit physics had it on: {:?}", ui.vessels[&alpha].orbit))?;
    check_same_world(ctx, &mut ui, "back at the tracking station")?;
    fly_from_station(ctx, pad)?;
    crate::nova::wait_vessels(ctx, "the vessel on the pad under physics", 60, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 1 && crate::nova::in_physics(&a[0]) && a[0]["server_mass"].is_number()))?;
    let all = check_same_world(ctx, &mut ui, "flying the vessel on the pad")?;
    let k = ksp_vessel(&all, pad)?;
    ctx.check(k["materialised"] == true && (k["situation"] == "LANDED" || k["situation"] == "PRELAUNCH"), format!("it stands on the pad ({})", k["situation"]))?;
    std::thread::sleep(Duration::from_secs(3));
    let v = nova(ctx, "vessels", json!({}))?;
    let pv = crate::nova::vessel(&v, pad)?;
    ctx.check(f(&pv["tilt_deg"]) < 2.0 && (f(&pv["altitude"]) - 78.0).abs() < 5.0 && pv["parts"].as_array().is_some_and(|p| p.len() == 7), format!("upright and whole, {:.2} m up, tilted {:.2} degrees", f(&pv["altitude"]), f(&pv["tilt_deg"])))?;
    ctx.check((f(&pv["mass"]) - f(&pv["server_mass"])).abs() < 1.0, "with the server's mass")?;
    // In flight stock turns the bodies: Kerbin's prime meridian points
    // where the server's rotation has it, and the Sun is where the
    // server's ephemeris has it.
    let bodies = nova(ctx, "bodies", json!({"uts": []}))?;
    let eph = ephemeris_of(&bodies)?;
    let now = f(&bodies["ut"]);
    let kerbin = &bodies["bodies"][KERBIN as usize];
    let angle = nova_server::world::meridian(trajectory::body(&eph, KERBIN).ok_or_else(|| anyhow!("no Kerbin"))?, now);
    let meridian_error = dist(vec3(&kerbin["meridian"]), [angle.cos(), angle.sin(), 0.0]);
    let sun_error = dist(vec3(&kerbin["sun_direction"]), trajectory::sun_direction(&eph, KERBIN, now).unwrap_or([0.0; 3]));
    ctx.metric("kerbin_meridian_direction_error_rad", format!("{meridian_error:.3e}"));
    ctx.metric("kerbin_sun_direction_error_in_flight_rad", format!("{sun_error:.3e}"));
    ctx.check(meridian_error < 1e-4 && sun_error < 1e-4, format!("Kerbin's prime meridian and the Sun are where the server has them ({meridian_error:.2e} and {sun_error:.2e} rad)"))?;

    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}

// ---- fleet/warp -------------------------------------------------------------------

/// Time warp at stock's rails `index` (0: real time), asked as the
/// player's warp keys ask (`SetWarp`, Patches.cs 40): the server's clock is
/// the game's (D30), and the rate it takes may be below the one asked
/// (its warp limits). Waits until the server's snapshots carry a rate of
/// warp (above 1) for an index above 0, or real time for 0.
pub(crate) fn set_warp(ctx: &mut Ctx, index: u32) -> Result<()> {
    let rates = [1.0, 5.0, 10.0, 50.0, 100.0, 1_000.0, 10_000.0, 100_000.0];
    let want = rates.get(index as usize).copied().unwrap_or(1.0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut asked_at: Option<Instant> = None;
    loop {
        if asked_at.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
            nova(ctx, "player_warp", json!({"mode": "HIGH", "index": index}))?;
            asked_at = Some(Instant::now());
        }
        let rate = f(&nova(ctx, "snapshot", json!({}))?["warp_rate"]);
        if (index == 0 && rate == 1.0) || (index > 0 && rate > 1.0 && rate <= want) {
            return Ok(());
        }
        if Instant::now() > deadline {
            bail!("the server's clock did not go to {want}x: at {rate}x");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Warp at `index` until KSP's UT passes `until`, then drop out and wait for
/// physics to have the active vessel again.
pub(crate) fn warp_until(ctx: &mut Ctx, index: u32, until: f64, secs: u64) -> Result<()> {
    set_warp(ctx, index)?;
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let s = status(ctx)?;
        if f(&s["ut"]) >= until {
            break;
        }
        if Instant::now() > deadline {
            bail!("UT {} did not reach {until} in {secs} s of warp", s["ut"]);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    set_warp(ctx, 0)
}

fn warp(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    let flown = place(ctx, "Warper", KERBIN, &OrbitalElements { eccentricity: 0.05, inclination: 0.2, lan: 1.0, arg_periapsis: 0.5, ..circular(760_000.0, 0.3) }, true)?;
    let ghost = place(ctx, "Bystander", KERBIN, &OrbitalElements { eccentricity: 0.2, inclination: 0.4, ..circular(1_500_000.0, 2.0) }, false)?;
    let mut ui = subscribe_all(ctx, &[flown, ghost])?;
    enter(ctx, "FLIGHT")?;
    unpacked(ctx, 1)?;
    check_same_world(ctx, &mut ui, "in flight")?;

    ctx.step("the ghost in the map view: an icon and an orbit line, and it can be targeted");
    let target = nova(ctx, "set_target", json!({"vessel": ghost}))?;
    ctx.check(target == ghost, format!("the ghost is the target ({target})"))?;
    nova(ctx, "map", json!({"open": true}))?;
    std::thread::sleep(Duration::from_millis(1500));
    let all = ksp_vessels(ctx)?;
    let g = ksp_vessel(&all, ghost)?;
    ctx.check(g["map_object"] == true && g["orbit_renderer"] == true && g["target"] == true && g["part_objects"] == 0, format!("with a map icon and an orbit renderer, and no parts: {g}"))?;
    ui.sync()?;
    let pointer = nova(ctx, "pointer", json!({}))?;
    ctx.check(pointer["selected"] == ghost, format!("the pointer reports the targeted vessel in the flight map view: {}", pointer["frame"]))?;
    let (d, _) = disagreement(ctx, &mut ui, ghost)?;
    ctx.check(d < 1.0, format!("it is where the server's orbit has it ({d:.4} m)"))?;

    ctx.step("time warp, asked as the player asks (SetWarp): the server puts the vessel on rails and takes it off again (D30)");
    std::thread::sleep(Duration::from_millis(1200));
    ui.sync()?;
    let (osculating, _) = server_patch(&ui, flown)?;
    let frames_before = ui.orbit_frames[&flown];
    let before = status(ctx)?;
    let start = f(&before["ut"]);
    let energy_before = orbital_energy(ctx, flown)?;
    set_warp(ctx, 4)?;
    let sent = f(&status(ctx)?["set_warps_sent"]) - f(&before["set_warps_sent"]);
    ctx.check(sent == 1.0, format!("the warp key asked the server once ({sent} SetWarp)"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while !{ ui.sync()?; ui.vessels[&flown].on_rails } {
        if Instant::now() > deadline {
            bail!("the server did not put the vessel on rails");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    ctx.check(ui.vessels[&flown].materialised, "the server has the vessel on rails, still materialised")?;
    let (handed, mu) = server_patch(&ui, flown)?;
    ctx.check((handed.elements.semi_major_axis - osculating.elements.semi_major_axis).abs() < 50.0, format!("on the orbit physics had it on ({:.2} m against {:.2} m)", handed.elements.semi_major_axis, osculating.elements.semi_major_axis))?;
    let period = orbit::period(mu, &handed.elements);

    ctx.step("a hundred orbits at 10,000x");
    let until = start + 100.0 * period;
    warp_until(ctx, 6, until, 180)?;
    // Still on rails for a moment: KSP's vessel against the server's orbit.
    // KSP draws it from the snapshots, a cubic through each two: at the
    // rate it warped at, snapshots of its orbit an arc θ apart, which a
    // cubic follows within a·θ⁴/384.
    let rate = f(&nova(ctx, "snapshot", json!({}))?["warp_rate"]).max(10_000.0);
    let theta = 2.0 * std::f64::consts::PI * rate * crate::nova::DT / period;
    let cubic = handed.elements.semi_major_axis * theta.powi(4) / 384.0;
    let (on_rails_error, _) = disagreement(ctx, &mut ui, flown)?;
    unpacked(ctx, 1)?;
    let s = status(ctx)?;
    let warped = f(&s["ut"]) - start;
    let energy_after = orbital_energy(ctx, flown)?;
    let jump = (energy_after - energy_before).abs() / energy_before.abs();
    ctx.metric("warp_round_trip_energy_change", format!("{jump:.2e}"));
    ctx.check(jump < 1e-6, format!("back in the server's physics with the energy it left it with (relative change {jump:.2e}; Review Focus 5)"))?;
    ctx.metric("warp_span_s", format!("{warped:.0}"));
    ctx.metric("warp_orbits", format!("{:.1}", warped / period));
    ctx.metric("warp_on_rails_position_error_m", format!("{on_rails_error:.4}"));
    ctx.check(warped > 99.0 * period, format!("{:.1} orbits passed ({warped:.0} s)", warped / period))?;
    ctx.check(on_rails_error < cubic + 1.0, format!("on rails KSP has the vessel where the server's orbit says: {on_rails_error:.4} m (a cubic through snapshots {:.0} s of orbit apart follows it within {cubic:.1} m)", rate * crate::nova::DT))?;
    ui.sync()?;
    ctx.check(ui.orbit_frames[&flown] - frames_before <= 4, format!("the orbit topic sent {} frames for all of it: on rails, and off again", ui.orbit_frames[&flown] - frames_before))?;

    ctx.step("off rails: where physics has it against where the server's orbit said it would be");
    let v = nova(ctx, "vessels", json!({}))?;
    let k = crate::nova::vessel(&v, flown)?;
    // Where KSP draws it, at the UT of the pose it was placed at (the flown
    // vessel is drawn ahead of KSP's clock).
    let now = f(&k["drawn_ut"]);
    ctx.check(crate::nova::in_physics(k), "the vessel is in the server's physics, and KSP draws it from the stream")?;
    let (p, vel) = orbit::state_at(mu, &handed.elements, now).ok_or_else(|| anyhow!("no state"))?;
    // The root part against the centre of mass's orbit: a few metres apart
    // by construction, plus the frames since it was let go.
    let off_error = dist(vec3(&k["drawn_position"]), p);
    let speed_error = dist(vec3(&k["drawn_velocity"]), vel);
    ctx.metric("off_rails_position_error_m", format!("{off_error:.3}"));
    ctx.metric("off_rails_velocity_error_m_s", format!("{speed_error:.4}"));
    ctx.check(off_error < 25.0 && speed_error < 0.5, format!("within {off_error:.2} m and {speed_error:.3} m/s after {:.0} orbits", warped / period))?;
    std::thread::sleep(Duration::from_millis(1500));
    ui.sync()?;
    let (after, _) = server_patch(&ui, flown)?;
    ctx.check(!ui.vessels[&flown].on_rails && (after.elements.semi_major_axis - handed.elements.semi_major_axis).abs() < 50.0, format!("and on the same orbit: {:.2} m against {:.2} m", after.elements.semi_major_axis, handed.elements.semi_major_axis))?;
    let (d, _) = disagreement(ctx, &mut ui, ghost)?;
    ctx.metric("ghost_position_error_after_warp_m", format!("{d:.4}"));
    ctx.check(d < 1.0, format!("the ghost, a hundred orbits on, is where the server's orbit has it ({d:.4} m)"))?;
    check_same_world(ctx, &mut ui, "after the warp")?;
    nova(ctx, "map", json!({"open": false}))?;

    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}

// ---- fleet/soi --------------------------------------------------------------------

fn soi(ctx: &mut Ctx) -> Result<()> {
    // KSP (headless) logs this native error as the camera follows the flown
    // vessel into another body's sphere of influence, or to another
    // vessel when its own is destroyed: #235.
    ctx.tolerate_log_error("Screen position out of view frustum");
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    enter(ctx, "TRACKSTATION")?;
    let bodies = nova(ctx, "bodies", json!({"uts": []}))?;
    let eph = ephemeris_of(&bodies)?;
    let now = f(&bodies["ut"]);

    ctx.step("two vessels on the way to the Mun: one to fly, one left as a ghost a little behind");
    let transfer = mun_transfer(&eph, 14.0, now + 200.0)?;
    let behind = mun_transfer(&eph, 15.0, now + 200.0)?;
    let flown = place(ctx, "Mun Flyby", KERBIN, &transfer, true)?;
    let ghost = place(ctx, "Follower", KERBIN, &behind, false)?;
    let mut ui = subscribe_all(ctx, &[flown, ghost])?;
    let plan = ui.orbits[&flown].clone();
    ctx.check(plan.patches.len() >= 3 && plan.patches[0].end == tp::PatchEnd::Encounter as i32 && plan.patches[1].body == MUN && plan.patches[1].end == tp::PatchEnd::Escape as i32, format!("the server has the flyby worked out ahead: {:?}", plan.patches.iter().map(|p| (p.body, p.end, p.end_ut)).collect::<Vec<_>>()))?;
    let enter_ut = plan.patches[0].end_ut.unwrap_or(f64::NAN);
    let leave_ut = plan.patches[1].end_ut.unwrap_or(f64::NAN);
    let ghost_enter = ui.orbits[&ghost].patches[0].end_ut.unwrap_or(f64::NAN);
    ctx.check(plan.events.iter().any(|e| e.kind == tp::OrbitEventKind::Encounter as i32 && e.ut == enter_ut && e.body == MUN), "and its events say when")?;

    enter(ctx, "FLIGHT")?;
    let s = unpacked(ctx, 1)?;
    ctx.step("warp towards the Mun at 10,000x");
    let _ = s;
    let asked_before = f(&status(ctx)?["set_warps_sent"]);
    set_warp(ctx, 6)?;
    ui.sync()?;
    let plan = ui.orbits[&flown].clone();
    let enter_ut = plan.patches.first().and_then(|p| p.end_ut).unwrap_or(enter_ut);
    ctx.check(plan.patches.len() >= 2 && plan.patches[0].end == tp::PatchEnd::Encounter as i32, format!("after the handoff the server still has the encounter, at UT {enter_ut:.1}"))?;
    let s = status(ctx)?;
    ctx.check((f(&s["warp_limit_ut"]) - enter_ut).abs() < 1.0 && s["warp_limit_reason"].as_str().is_some_and(|r| r.contains("Mun")), format!("and has told KSP not to warp through it: {} at {}", s["warp_limit_reason"], s["warp_limit_ut"]))?;

    // Full warp was asked for once: the server's limit is what brings it
    // down, and the client does not ask again (only the player's warp is a
    // request, Patches.cs 39).
    let deadline = Instant::now() + Duration::from_secs(240);
    let rate_at_crossing;
    let mut last_rate = 1.0;
    let mut lowest = f64::INFINITY;
    loop {
        let all = ksp_vessels(ctx)?;
        let v = ksp_vessel(&all, flown)?;
        if v["body"] == MUN {
            rate_at_crossing = last_rate;
            break;
        }
        last_rate = f(&nova(ctx, "snapshot", json!({}))?["warp_rate"]);
        lowest = lowest.min(last_rate);
        if Instant::now() > deadline {
            bail!("the vessel did not reach the Mun's sphere of influence: {all}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let asked = f(&status(ctx)?["set_warps_sent"]) - asked_before;
    ctx.metric("warp_rate_at_soi_crossing", rate_at_crossing);
    ctx.check(lowest <= 50.0, format!("the server held its clock to {lowest}x around the crossing (WarpLimit; {rate_at_crossing}x when KSP, behind it, drew the crossing)"))?;
    ctx.check(asked == 1.0, format!("and KSP asked for warp once, the player's key: the limit was not echoed back as a request ({asked} SetWarp)"))?;
    // The rate the player asked for comes back once the limit lifts.
    let deadline = Instant::now() + Duration::from_secs(60);
    let back = loop {
        let rate = f(&nova(ctx, "snapshot", json!({}))?["warp_rate"]);
        if rate > 1_000.0 || Instant::now() > deadline {
            break rate;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    ctx.check(back > 1_000.0, format!("past the crossing the server's clock goes back to the rate the player asked for ({back}x)"))?;
    // Down to 5x: still on rails, so that what is compared is the orbit.
    set_warp(ctx, 1)?;
    // (A topic connection that has been silent for the length of the warp
    // has been dropped by the server: a new one.)
    let mut ui = subscribe_all(ctx, &[flown, ghost])?;
    ctx.check(ui.vessels[&flown].body_name == "Mun" && ui.orbits[&flown].patches[0].body == MUN, "both sides have the vessel at the Mun")?;
    ctx.check((ui.orbits[&flown].patches[0].start_ut - enter_ut).abs() < 1e-6, format!("from the instant the server's patches said: UT {enter_ut:.3}"))?;
    let (d, ut) = drawn_agreement(ctx, &mut ui, flown, 5.0)?;
    ctx.metric("soi_position_error_after_entry_m", format!("{d:.3}"));
    ctx.check(d < 5.0, format!("KSP has it where the server's orbit about the Mun says, {:.0} s after the crossing: {d:.3} m", ut - enter_ut))?;
    let all = ksp_vessels(ctx)?;
    let k = ksp_vessel(&all, flown)?;
    let hyperbola = elements_of(&k["orbit"]);
    ctx.check(hyperbola.eccentricity > 1.0 && k["body_name"] == "Mun", format!("on a hyperbola about the Mun (e = {:.3})", hyperbola.eccentricity))?;

    ctx.step("the ghost follows it in, by the server's say alone");
    if ghost_enter.is_finite() {
        warp_until(ctx, 5, ghost_enter.max(f(&all["ut"])) + 30.0, 120)?;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        ui.sync()?;
        let all = ksp_vessels(ctx)?;
        if ksp_vessel(&all, ghost)?["body"] == MUN && ui.vessels[&ghost].body_name == "Mun" {
            break;
        }
        if Instant::now() > deadline {
            bail!("the ghost did not change body: KSP {}, server {}", ksp_vessel(&all, ghost)?["body_name"], ui.vessels[&ghost].body_name);
        }
        if f(&all["warp_index"]) == 0.0 {
            set_warp(ctx, 4)?;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    set_warp(ctx, 0)?;
    let (d, _) = disagreement(ctx, &mut ui, ghost)?;
    ctx.metric("ghost_position_error_after_soi_change_m", format!("{d:.3}"));
    ctx.check(d < 5.0, format!("the ghost is at the Mun on both sides, {d:.3} m from the server's orbit"))?;

    ctx.step("and out again, back to Kerbin");
    set_warp(ctx, 6)?;
    let deadline = Instant::now() + Duration::from_secs(240);
    loop {
        let all = ksp_vessels(ctx)?;
        if ksp_vessel(&all, flown)?["body"] == KERBIN {
            break;
        }

        if Instant::now() > deadline {
            bail!("the vessel did not leave the Mun's sphere of influence: {all}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    set_warp(ctx, 1)?;
    let mut ui = subscribe_all(ctx, &[flown, ghost])?;
    let left_at = ui.orbits[&flown].patches[0].start_ut;
    ctx.metric("soi_exit_ut_difference_from_first_plan_s", format!("{:.3}", left_at - leave_ut));
    ctx.check(ui.vessels[&flown].body_name == "Kerbin", "both sides have it back at Kerbin")?;
    ctx.check((left_at - leave_ut).abs() < 30.0, format!("{:.3} s from when the first plan, made before the handoff, said it would leave", left_at - leave_ut))?;
    let (d, _) = drawn_agreement(ctx, &mut ui, flown, 5.0)?;
    ctx.metric("soi_position_error_after_exit_m", format!("{d:.3}"));
    ctx.check(d < 5.0, format!("where the server's orbit has it: {d:.3} m"))?;
    set_warp(ctx, 0)?;
    unpacked(ctx, 1)?;
    check_same_world(ctx, &mut ui, "after the flyby")?;

    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}

// ---- fleet/rendezvous ---------------------------------------------------------------

fn rendezvous(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    let r = 700_000.0;
    let chaser = place(ctx, "Chaser", KERBIN, &circular(r, 0.0), true)?;
    // 4 km ahead and 400 m higher: the chaser catches it up and passes
    // under it.
    let target = place(ctx, "Target", KERBIN, &circular(r + 400.0, 4_000.0 / r), false)?;
    let mut ui = subscribe_all(ctx, &[chaser, target])?;
    enter(ctx, "FLIGHT")?;
    unpacked(ctx, 1)?;
    let all = check_same_world(ctx, &mut ui, "at the start")?;
    ctx.check(ksp_vessel(&all, target)?["ghost"] == true && ksp_vessel(&all, chaser)?["materialised"] == true, "the chaser is materialised and the target, 4 km off, is a ghost")?;
    let chaser_object = crate::nova::vessel(&nova(ctx, "vessels", json!({}))?, chaser)?["ksp_object"].clone();
    let separation = |ctx: &mut Ctx| -> Result<f64> {
        let all = ksp_vessels(ctx)?;
        Ok(dist(vec3(&ksp_vessel(&all, chaser)?["position"]), vec3(&ksp_vessel(&all, target)?["position"])))
    };
    // From the server's orbits at one UT: the flown vessel is drawn ahead
    // of KSP's clock (predicted), so KSP's two are not of one instant.
    ui.sync()?;
    let ut = f(&status(ctx)?["ut"]);
    let at = |ui: &TopicProbe, id: u32| -> Result<[f64; 3]> {
        let (o, mu) = server_patch(ui, id)?;
        Ok(orbit::state_at(mu, &o.elements, ut).ok_or_else(|| anyhow!("no state"))?.0)
    };
    let d0 = dist(at(&ui, chaser)?, at(&ui, target)?);
    ctx.check((d0 - 4_000.0).abs() < 300.0, format!("{d0:.0} m apart"))?;

    ctx.step("close in under warp until the server materialises the target");
    let before = status(ctx)?;
    set_warp(ctx, 3)?;
    let deadline = Instant::now() + Duration::from_secs(240);
    let seen_at;
    loop {
        let all = ksp_vessels(ctx)?;
        let t = ksp_vessel(&all, target)?;
        if t["materialised"] == true {
            ui.sync()?;
            let ut = f(&all["ut"]);
            let at = |id: u32| -> Result<[f64; 3]> {
                let (o, mu) = server_patch(&ui, id)?;
                Ok(orbit::state_at(mu, &o.elements, ut).ok_or_else(|| anyhow!("no state"))?.0)
            };
            seen_at = dist(at(chaser)?, at(target)?);
            break;
        }
        if Instant::now() > deadline {
            bail!("the target was not materialised; {:.0} m apart", separation(ctx)?);
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    set_warp(ctx, 0)?;
    ctx.metric("materialised_at_m", format!("{seen_at:.0}"));
    ctx.check(seen_at < nova_server::core::BUBBLE_ENTER + 150.0 && seen_at > 1_500.0, format!("materialised at {seen_at:.0} m: inside the server's range of {} m", nova_server::core::BUBBLE_ENTER))?;
    let s = status(ctx)?;
    ctx.check(f(&s["reconcile"]["last_kept"]) == 1.0 && f(&s["reconcile"]["last_materialised"]) == 1.0 && f(&s["ghosts_removed"]) > f(&before["ghosts_removed"]), format!("by a desired world that kept the chaser and built the target ({} kept, {} materialised)", s["reconcile"]["last_kept"], s["reconcile"]["last_materialised"]))?;
    let all = check_same_world(ctx, &mut ui, "in range")?;
    let t = ksp_vessel(&all, target)?;
    ctx.check(t["part_objects"] == 7 && t["loaded"] == true, "the target has its parts")?;
    let object = crate::nova::vessel(&nova(ctx, "vessels", json!({}))?, chaser)?["ksp_object"].clone();
    ctx.check(object == chaser_object, "the chaser is the same KSP object as before")?;
    // Where the server's orbit had it.
    unpacked(ctx, 2)?;
    std::thread::sleep(Duration::from_millis(1500));
    ui.sync()?;
    let (osc, _) = server_patch(&ui, target)?;
    // Stock holds a vessel more than a few hundred metres from the active
    // one on rails, parts and all: it is materialised, and its orbit is
    // still the server's.
    ctx.check(!ui.vessels[&target].on_rails && ui.vessels[&target].materialised && (osc.elements.semi_major_axis - (r + 400.0)).abs() < 1.0, format!("materialised and in the server's physics, on the orbit it had as a ghost ({:.3} m)", osc.elements.semi_major_axis))?;
    let (d, _) = disagreement(ctx, &mut ui, target)?;
    ctx.metric("materialised_position_error_m", format!("{d:.4}"));
    ctx.check(d < 1.0, format!("where the server's orbit has it ({d:.4} m)"))?;
    let v = nova(ctx, "vessels", json!({}))?;
    let tv = crate::nova::vessel(&v, target)?;
    ctx.check((f(&tv["mass"]) - f(&tv["server_mass"])).abs() < 1.0 && f(&tv["mass"]) > 3_000.0, format!("with the server's mass ({:.1} kg)", f(&tv["mass"])))?;

    ctx.step("and on past it, until the server takes it out of the scene again");
    set_warp(ctx, 3)?;
    let deadline = Instant::now() + Duration::from_secs(300);
    let gone_at;
    loop {
        let all = ksp_vessels(ctx)?;
        let t = ksp_vessel(&all, target)?;
        ui.sync()?;
        let ut = f(&all["ut"]);
        let at = |id: u32| -> Result<[f64; 3]> {
            let (o, mu) = server_patch(&ui, id)?;
            Ok(orbit::state_at(mu, &o.elements, ut).ok_or_else(|| anyhow!("no state"))?.0)
        };
        let d = dist(at(chaser)?, at(target)?);
        if t["ghost"] == true {
            gone_at = d;
            break;
        }
        if Instant::now() > deadline {
            bail!("the target was not torn down; {d:.0} m apart");
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    set_warp(ctx, 0)?;
    ctx.metric("torn_down_at_m", format!("{gone_at:.0}"));
    ctx.check(gone_at > nova_server::core::BUBBLE_LEAVE - 100.0, format!("a ghost again at {gone_at:.0} m: beyond the server's {} m", nova_server::core::BUBBLE_LEAVE))?;
    let s = status(ctx)?;
    ctx.check(f(&s["reconcile"]["last_kept"]) == 1.0 && f(&s["reconcile"]["last_torn_down"]) == 1.0, "by a desired world that kept the chaser and tore the target down")?;
    let mut ui = subscribe_all(ctx, &[chaser, target])?;
    let all = check_same_world(ctx, &mut ui, "out of range")?;
    ctx.check(ksp_vessel(&all, target)?["part_objects"] == 0, "the target has no parts in the scene")?;
    ctx.check(ui.vessels[&target].on_rails && ui.vessels[&target].orbit.is_some_and(|o| (o.periapsis - 100_400.0).abs() < 200.0), format!("and is on rails on the server, on its orbit: {:?}", ui.vessels[&target].orbit))?;
    let (d, _) = disagreement(ctx, &mut ui, target)?;
    ctx.check(d < 1.0, format!("the ghost is where that orbit has it ({d:.4} m)"))?;
    let object = crate::nova::vessel(&nova(ctx, "vessels", json!({}))?, chaser)?["ksp_object"].clone();
    ctx.check(object == chaser_object, "the chaser's part tree was never rebuilt")?;
    unpacked(ctx, 1)?;

    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}

// ---- fleet/saves ----------------------------------------------------------------

fn fleet_saves(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    new_game(ctx)?;
    let r = 720_000.0;
    let lead = place(ctx, "Lead", KERBIN, &circular(r, 0.0), true)?;
    let wing = place(ctx, "Wing", KERBIN, &circular(r, 150.0 / r), false)?;
    let far = place(ctx, "Far", KERBIN, &OrbitalElements { inclination: 0.5, ..circular(1_000_000.0, 2.0) }, false)?;
    let moon = place(ctx, "Mun Orbiter", MUN, &circular(280_000.0, 1.0), false)?;
    let ids = [lead, wing, far, moon];
    let mut ui = subscribe_all(ctx, &ids)?;
    enter(ctx, "FLIGHT")?;
    unpacked(ctx, 2)?;
    let all = check_same_world(ctx, &mut ui, "the fleet")?;
    ctx.check(ksp_vessel(&all, lead)?["materialised"] == true && ksp_vessel(&all, wing)?["materialised"] == true && ksp_vessel(&all, far)?["ghost"] == true && ksp_vessel(&all, moon)?["ghost"] == true, "two vessels 150 m apart are materialised, two elsewhere are ghosts")?;
    let objects = |ctx: &mut Ctx| -> Result<BTreeMap<u32, Value>> {
        let v = nova(ctx, "vessels", json!({}))?;
        Ok(v["vessels"].as_array().into_iter().flatten().map(|x| (f(&x["id"]) as u32, x["ksp_object"].clone())).collect())
    };
    let before = objects(ctx)?;

    ctx.step("quicksave, carry on, quickload");
    command_ok(ctx, "quicksave", "quicksave", json!({}))?;
    let saved = crate::nova::read_save(ctx, "quicksave")?;
    ctx.check(saved.vessels.len() == 4, "the save holds all four vessels")?;
    let saved_ut = saved.universal_time;
    ui.sync()?;
    let far_orbit = server_patch(&ui, far)?;
    std::thread::sleep(Duration::from_secs(3));
    let s0 = status(ctx)?;
    command_ok(ctx, "quickload", "quickload", json!({}))?;
    let s = wait_status(ctx, "the quickload to be applied", 60, |s| s["desired_applied"] == true && f(&s["epoch"]) > f(&s0["epoch"]) && f(&s["reconcile"]["count"]) > f(&s0["reconcile"]["count"]))?;
    ctx.check(f(&s["reconcile"]["last_kept"]) == 2.0 && f(&s["reconcile"]["last_rebuilt"]) == 0.0 && f(&s["reconcile"]["last_materialised"]) == 0.0 && f(&s["reconcile"]["last_parts_reused"]) == 14.0, format!("both materialised vessels were kept, part for part: {}", s["reconcile"]))?;
    let after = objects(ctx)?;
    ctx.check(after == before, "the same KSP objects as before the load")?;
    ctx.check((f(&s["ut"]) - saved_ut).abs() < 2.0, format!("KSP's clock is back at the save's ({:.2} against {saved_ut:.2})", f(&s["ut"])))?;
    let mut ui = subscribe_all(ctx, &ids)?;
    let all = check_same_world(ctx, &mut ui, "after the quickload")?;
    ctx.check(ksp_vessel(&all, far)?["ghost"] == true && ksp_vessel(&all, moon)?["body_name"] == "Mun", "the ghosts are back")?;
    ctx.check(server_patch(&ui, far)? == far_orbit, "on the orbits they had")?;
    for id in [far, moon] {
        let (d, _) = disagreement(ctx, &mut ui, id)?;
        ctx.check(d < 1.0, format!("vessel {id} is where its orbit has it ({d:.4} m)"))?;
    }
    unpacked(ctx, 2)?;
    // From the server's snapshot, which has both at one instant (KSP draws
    // the flown one ahead of its clock).
    let snap = nova(ctx, "snapshot", json!({}))?;
    let root = |id: u32| snap["vessels"].as_array().and_then(|a| a.iter().find(|m| f(&m["vessel"]) as u32 == id)).map(|m| vec3(&m["position"])).ok_or_else(|| anyhow!("no snapshot of vessel {id}"));
    let apart = dist(root(lead)?, root(wing)?);
    ctx.check((apart - 150.0).abs() < 30.0, format!("still {apart:.1} m apart"))?;

    ctx.step("a launch among them, and a revert to it");
    enter(ctx, "SPACECENTER")?;
    let result = command_ok(ctx, "launch", "launch", json!({"craft": "slice"}))?;
    let rocket = f(&result["vessel"]) as u32;
    arrive(ctx, "FLIGHT")?;
    crate::nova::wait_vessels(ctx, "the rocket on the pad under physics", 60, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 1 && crate::nova::in_physics(&a[0]) && a[0]["server_mass"].is_number()))?;
    let mut ui = subscribe_all(ctx, &ids)?;
    let all = check_same_world(ctx, &mut ui, "on the pad with a fleet in orbit")?;
    ctx.check(all["vessels"].as_array().is_some_and(|a| a.len() == 5) && all["ghosts"] == 4, "the rocket is materialised and the four in orbit are ghosts")?;
    ui.sync()?;
    ctx.check(ui.vessels[&lead].on_rails && ui.vessels[&wing].on_rails, "the two that were flown are on rails now, on the orbits physics left them on")?;
    let object = objects(ctx)?[&rocket].clone();
    // Go: throttle up and stage, then revert.
    crate::nova::set_throttle(ctx, 1.0)?;
    command_ok(ctx, "stage", "stage", json!({}))?;
    crate::nova::wait_vessels(ctx, "the rocket to climb", 60, |v| v["vessels"].as_array().is_some_and(|a| a.iter().any(|x| f(&x["altitude"]) > 300.0)))?;
    let s0 = status(ctx)?;
    command_ok(ctx, "revert", "revert_to_launch", json!({}))?;
    let s = wait_status(ctx, "the revert to be applied", 60, |s| s["desired_applied"] == true && f(&s["epoch"]) > f(&s0["epoch"]) && f(&s["reconcile"]["count"]) > f(&s0["reconcile"]["count"]))?;
    ctx.check(f(&s["reconcile"]["last_kept"]) == 1.0 && f(&s["reconcile"]["last_parts_reused"]) == 7.0, format!("the rocket's part tree was reused: {}", s["reconcile"]))?;
    let after = objects(ctx)?;
    ctx.check(after[&rocket] == object, "the same KSP object")?;
    let mut ui = subscribe_all(ctx, &ids)?;
    let all = check_same_world(ctx, &mut ui, "after the revert")?;
    ctx.check(all["vessels"].as_array().is_some_and(|a| a.len() == 5) && all["ghosts"] == 4, "with the fleet around it as it was at launch")?;
    let v = crate::nova::wait_vessels(ctx, "the rocket back on the pad", 60, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 1 && f(&a[0]["altitude"]) < 100.0 && a[0]["server_mass"].is_number()))?;
    ctx.check(crate::nova::vessel(&v, rocket)?["situation"] != "FLYING", "standing on the pad")?;
    for id in [far, moon, lead] {
        let (d, _) = disagreement(ctx, &mut ui, id)?;
        ctx.check(d < 1.0, format!("ghost {id} is where its orbit has it ({d:.4} m)"))?;
    }
    unpacked(ctx, 1)?;

    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}

// ---- fleet/wreck ------------------------------------------------------------------------

fn root_of(ctx: &mut Ctx, id: u32) -> Result<u32> {
    let v = nova(ctx, "vessels", json!({}))?;
    crate::nova::vessel(&v, id)?["server_parts"].as_array().and_then(|p| p.first()).map(|p| f(p) as u32).ok_or_else(|| anyhow!("vessel {id} has no parts"))
}

fn wreck(ctx: &mut Ctx) -> Result<()> {
    // KSP (headless) logs this native error as the camera follows the flown
    // vessel into another body's sphere of influence, or to another
    // vessel when its own is destroyed: #235.
    ctx.tolerate_log_error("Screen position out of view frustum");
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);

    ctx.step("a rocket on the pad, and a probe standing 1.7 km away by the runway");
    let rocket = to_pad(ctx)?;
    // The runway's threshold: within physics range of the pad.
    let r = command_ok(ctx, "dev_place", "dev_place", json!({"craft": "slice", "name": "Bystander", "lat": -0.0486, "lon": -74.7244, "alt": 69.0}))?;
    let bystander = f(&r["vessel"]) as u32;
    let mut ui = subscribe_all(ctx, &[rocket, bystander])?;
    wait_status(ctx, "the bystander to be materialised", 60, |s| f(&s["reconcile"]["last_materialised"]) == 1.0 && s["desired_applied"] == true)?;
    crate::nova::wait_vessels(ctx, "both under physics or standing", 60, |v| v["vessels"].as_array().is_some_and(|a| a.len() == 2 && a.iter().all(|x| x["exists"] == true)))?;
    let all = check_same_world(ctx, &mut ui, "two vessels at the space centre")?;
    let apart = dist(vec3(&ksp_vessel(&all, rocket)?["position"]), vec3(&ksp_vessel(&all, bystander)?["position"]));
    ctx.check(apart > 1_000.0 && apart < nova_server::core::BUBBLE_ENTER, format!("{apart:.0} m apart: in range, so both are materialised"))?;

    // Null where the ground is KSP's.
    let servers_ground = !nova(ctx, "planet", json!({}))?.is_null();
    ctx.step("the rocket is destroyed whole: buried, the server destroys it");
    let root = root_of(ctx, rocket)?;
    let notices_before = f(&status(ctx)?["notices"]);
    let below_before = f(&nova(ctx, "terrain", json!({}))?["below_terrain_sent"]);
    bury(ctx, rocket)?;
    let s = wait_status(ctx, "the server to choose", 30, |s| s["server_active"] == bystander)?;
    ctx.check(s["scene"] == "FLIGHT", "the flight goes on")?;
    let below = f(&nova(ctx, "terrain", json!({}))?["below_terrain_sent"]) - below_before;
    ctx.check((below >= 1.0) != servers_ground, format!("KSP's backstop reported it if the ground is KSP's, and only then ({below} BelowTerrain; the server's own ground: {servers_ground})"))?;
    crate::nova::wait_vessels(ctx, "KSP to fly the bystander", 30, |v| v["ksp_active"] == bystander)?;
    ui.sync()?;
    ctx.check(ui.session.is_some_and(|s| s.active_vessel == bystander) && !ui.vessels.contains_key(&rocket), "no piece of the wreck can be controlled: the server flies the controllable vessel standing nearby, and KSP follows")?;
    let wreckage: Vec<u32> = ui.vessels.keys().copied().filter(|id| *id != bystander).collect();
    ctx.check(wreckage.iter().all(|id| ui.vessels[id].kind == tp::VesselKind::Debris as i32 && !ui.structures.get(id).is_some_and(|s| s.parts.iter().any(|p| p.id == root))), format!("what is left of the rocket ({} piece(s)) is debris, its root gone, and is not flown", wreckage.len()))?;
    let notes = nova(ctx, "notices", json!({}))?;
    let told = f(&status(ctx)?["notices"]);
    ctx.check(told == notices_before + 1.0 && notes.as_array().and_then(|a| a.last()).is_some_and(|n| n["text"].as_str().is_some_and(|t| t.contains("Bystander"))), format!("and the player is told: {}", notes.as_array().and_then(|a| a.last()).map(|n| n["text"].clone()).unwrap_or_default()))?;
    wait_status(ctx, "the break-up to be carried out", 30, |s| s["directives_waiting"] == 0)?;
    check_same_world(ctx, &mut ui, "after the break-up")?;

    ctx.step("then the bystander is destroyed too: nothing controllable is left");
    // (Each burial KSP reports is a warning of the mod's: two, or none.)
    std::thread::sleep(Duration::from_secs(3));
    bury(ctx, bystander)?;
    arrive(ctx, "TRACKSTATION")?;
    let s = status(ctx)?;
    ctx.check(s["server_scene"] == "SceneTrackingStation", "the server ended the flight: KSP is at the tracking station")?;
    ui.sync()?;
    ctx.check(ui.session.is_some_and(|s| s.active_vessel == 0 && s.scene == tp::Scene::TrackingStation as i32), "no vessel is active")?;
    let notes = nova(ctx, "notices", json!({}))?;
    let last = notes.as_array().and_then(|a| a.last()).and_then(|n| n["text"].as_str()).unwrap_or("").to_string();
    ctx.check(last.contains("was destroyed") && last.contains("flight has ended"), format!("and the player is told why: {last}"))?;
    let all = check_same_world(ctx, &mut ui, "the tracking station after the wreck")?;
    ctx.check(ui.vessels.values().all(|v| v.kind == tp::VesselKind::Debris as i32 && v.on_rails && !v.materialised), format!("what is left is listed: {} piece(s) of debris, on rails", ui.vessels.len()))?;
    ctx.check(all["vessels"].as_array().is_some_and(|a| a.iter().all(|v| v["type"] == "Debris" && v["map_object"] == true)), "each a ghost of stock's debris type, with its map icon")?;
    // Stock's list shows the kinds of vessel its filter buttons allow, and
    // debris is off until the player turns it on: the filters work on
    // ghosts as they do on any vessel.
    let rows = |ctx: &mut Ctx, want: usize| -> Result<usize> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let n = nova(ctx, "tracking", json!({}))?["rows"].as_array().map_or(0, Vec::len);
            if n == want || Instant::now() > deadline {
                return Ok(n);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    if !ui.vessels.is_empty() {
        let hidden = rows(ctx, 0)?;
        let filter = nova(ctx, "ts_filter", json!({}))?;
        let shown = rows(ctx, ui.vessels.len())?;
        ctx.check(hidden == 0 && shown == ui.vessels.len(), format!("stock's list leaves debris out until its filter is turned on ({hidden} rows), then lists every piece ({shown} rows)"))?;
        nova(ctx, "ts_filter", json!({"state": filter}))?;
    }

    enter(ctx, "SPACECENTER")?;
    crate::nova::finish_expecting(ctx, log_from, warnings + if servers_ground { 0.0 } else { 2.0 }, &["is below its ground: destroyed"])
}

// ---- fleet/bodies -----------------------------------------------------------------

/// What KSP flies: its body, its longitude over it as KSP has the two, KSP's
/// UT, how far the body is turned about its axis as KSP draws it, degrees
/// (how it stands in KSP's world, and how that is turned), how many bodies
/// KSP turns its world with, and whether this is one.
fn drawn_over(ctx: &mut Ctx) -> Result<[f64; 6]> {
    let answer = nova(ctx, "eval", json!({"code": "new double[] { FlightGlobals.ActiveVessel.mainBody.flightGlobalsIndex, FlightGlobals.ActiveVessel.mainBody.GetLongitude(FlightGlobals.ActiveVessel.GetWorldPos3D()), Planetarium.GetUniversalTime(), FlightGlobals.ActiveVessel.mainBody.directRotAngle + Planetarium.InverseRotAngle, System.Linq.Enumerable.Count(FlightGlobals.Bodies, b => b.inverseRotation), FlightGlobals.ActiveVessel.mainBody.inverseRotation ? 1 : 0 }"}))?;
    let is: Value = serde_json::from_str(answer["json"].as_str().unwrap_or("null"))?;
    let is: Vec<f64> = is.as_array().into_iter().flatten().map(f).collect();
    is.try_into().map_err(|_| anyhow!("KSP's answer: {answer}"))
}

/// KSP turns its world with a body while the flown vessel is low over it
/// (CelestialBody.inverseRotation): with that one and no other, however the
/// flight came from another. The body is then drawn turned as the server
/// has it. A switch out of physics range loads the flight
/// scene anew; a quickload and a revert keep it.
fn bodies(ctx: &mut Ctx) -> Result<()> {
    // As in fleet/soi (#235).
    ctx.tolerate_log_error("Screen position out of view frustum");
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);
    let rocket = to_pad(ctx)?;
    let eph = ephemeris_of(&nova(ctx, "bodies", json!({"uts": []}))?)?;
    let pad = drawn_over(ctx)?;

    ctx.step("from the pad: a vessel low over the Mun, one low over Duna, and two about Kerbin, one low, one high");
    // Each inside or outside the height at which stock turns its world.
    let mut over = BTreeMap::new();
    for (name, body, height, low) in [("Low Mun", MUN, 50_000.0, true), ("Low Duna", DUNA, 70_000.0, true), ("Low Kerbin", KERBIN, 90_000.0, true), ("High Kerbin", KERBIN, 200_000.0, false)] {
        let radius = trajectory::body(&eph, body).ok_or_else(|| anyhow!("body {body}"))?.radius;
        over.insert(name, (place(ctx, name, body, &circular(radius + height, 1.0), false)?, body, low));
    }

    let mut worst = 0.0f64;
    let mut saved = false;
    for (name, quickload) in [("Low Mun", false), ("Low Duna", false), ("Low Mun", true), ("High Kerbin", false), ("Low Mun", true), ("Low Kerbin", false), ("Low Mun", true), ("Low Mun", false), ("High Kerbin", false), ("Low Mun", false)] {
        let (id, body, low) = over[name];
        let how = if quickload { "quickload" } else { "switch" };
        ctx.step(&format!("{how} to {name}"));
        let before = f(&status(ctx)?["epoch"]);
        if quickload {
            command_ok(ctx, "quickload", "quickload", json!({}))?;
        } else {
            command_ok(ctx, "switch_to", "switch_to", json!({"vessel": id}))?;
        }
        wait_status(ctx, "KSP to have the server's world", 60, |s| s["server_active"] == id && s["desired_applied"] == true && (!quickload || f(&s["epoch"]) > before))?;
        crate::nova::wait_vessels(ctx, "KSP to fly it", 60, |v| v["ksp_active"] == id)?;
        ctx.wait(&["flight_ready==true"], 60)?;
        std::thread::sleep(Duration::from_secs(2));
        let [on, _, ut, turned, turns, turning] = drawn_over(ctx)?;
        let ours = nova_server::world::meridian(trajectory::body(&eph, body).ok_or_else(|| anyhow!("body {body}"))?, ut).to_degrees();
        let off = (turned - ours + 180.0).rem_euclid(360.0) - 180.0;
        worst = worst.max(off.abs());
        ctx.report.judge(on == f64::from(body) && turning == f64::from(low) && turns == f64::from(low), format!("KSP's world turns with {}", if low { "its body and no other" } else { "no body" }));
        // Kerbin turns by that much in a tenth of a second.
        ctx.report.judge(off.abs() < 2e-3, format!("KSP draws the body turned as the server has it: {off:.6} degrees off"));
        if !saved {
            command_ok(ctx, "quicksave", "quicksave", json!({}))?;
            saved = true;
        }
    }
    ctx.metric("worst_turned_deg", format!("{worst:.6}"));

    ctx.step("revert to launch from low over the Mun");
    let before = f(&status(ctx)?["epoch"]);
    command_ok(ctx, "revert", "revert_to_launch", json!({}))?;
    wait_status(ctx, "the revert to be applied", 60, |s| s["desired_applied"] == true && f(&s["epoch"]) > before)?;
    crate::nova::wait_vessels(ctx, "KSP to fly the rocket", 60, |v| v["ksp_active"] == rocket)?;
    ctx.wait(&["flight_ready==true"], 60)?;
    std::thread::sleep(Duration::from_secs(2));
    let [on, longitude, _, _, turns, turning] = drawn_over(ctx)?;
    ctx.report.judge(on == pad[0] && turning == 1.0 && turns == 1.0, "KSP's world turns with Kerbin and no other");
    ctx.report.judge((longitude - pad[1]).abs() < 1e-5, format!("the rocket is on the pad it was launched from: {:.7} degrees off", longitude - pad[1]));

    enter(ctx, "SPACECENTER")?;
    finish(ctx, log_from, warnings)
}
