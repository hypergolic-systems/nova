//! Heat in the real game (specs/design/thermal.md): radiators, the coolant
//! and the evaporator as KSP loads and draws them, on an install with the
//! whole of stock and every definition Nova ships.
//!
//! What the loop does with heat is the server's and is tested without KSP;
//! here is what only a KSP can say: how long a radiator's animation is and
//! that it is posed, which way the panels' models face, and what Nova's own
//! part comes out as.

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use nova_proto::topics as tp;
use serde_json::json;

use crate::nova::{eval_text, f, new_game, nova, ready, server_log_lines, server_log_problems, status, topics, vec3};
use crate::nova_editor::{add, enter_editor, id_of, launch, pick, posed, surface, ui_command};
use crate::scenario::{Ctx, Needs, Scenario};

pub const ALL: &[Scenario] = &[Scenario {
    name: "full/radiator",
    about: "heat in the game (specs/design/thermal.md): Nova's evaporator loads with no complaint and at its size; the server takes the flat radiator panels to face away from what they are mounted on and the edge panel to be a fin; a folding radiator on a craft with ammonia unfolds and folds in the time of its own animation, KSP drawing it from the server's ramp; VESSEL_THERMAL serves the coolant, the radiators and the evaporator's switch",
    ..Scenario::ksp(Needs::FULL, radiator)
}];

/// Nova's evaporator, and its size as its design has it (m, its own axes),
/// its mounting face at the bottom.
const EVAPORATOR: &str = "NovaEvaporator";
const EVAPORATOR_SIZE: [f64; 3] = [0.4, 0.11, 0.4];

const FOLDING: &str = "foldingRadSmall";
const FLAT: [&str; 2] = ["radPanelSm", "radPanelLg"];
const FIN: &str = "radPanelEdge";

/// The tank's ammonia, litres.
const AMMONIA_L: f64 = 500.0;

/// Which way the server has a radiator facing, in the part's axes: the
/// `shapes` root's "radiator: <faces>, facing Some([x, y, z])".
fn facing(shapes: &str, part: &str) -> Result<(String, Option<[f64; 3]>)> {
    let block = shapes.split(&format!("{part} (\"")).nth(1).ok_or_else(|| anyhow!("the server has no {part}"))?;
    let line = block.lines().nth(1).and_then(|l| l.trim().strip_prefix("radiator: ")).ok_or_else(|| anyhow!("{part} is no radiator to the server: {block:.200}"))?;
    let (faces, normal) = line.split_once(", facing ").ok_or_else(|| anyhow!("unexpected: {line}"))?;
    let normal = match normal.strip_prefix("Some([").and_then(|n| n.strip_suffix("])")) {
        Some(n) => {
            let n: Vec<f64> = n.split(", ").map(str::parse).collect::<Result<_, _>>().context(line.to_string())?;
            Some([n[0], n[1], n[2]])
        }
        None => None,
    };
    Ok((faces.to_string(), normal))
}

/// The lines of KSP's log, boot included, each with its level
/// (`<data dir>/ksp.log`, which the server writes).
fn ksp_log(ctx: &mut Ctx) -> Result<Vec<String>> {
    let s = status(ctx)?;
    let server = std::path::PathBuf::from(s["server_log"].as_str().ok_or_else(|| anyhow!("no server log path"))?);
    let path = server.with_file_name("ksp.log");
    let text = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    Ok(String::from_utf8_lossy(&text).lines().map(str::to_string).collect())
}

/// How a part's deploy animation stands in KSP: the furthest any object
/// under it is from where the clip's start and its end have it, m. The model
/// is put back at the pose it was found in.
fn drawn_off(ctx: &mut Ctx, part: u32, clip: &str) -> Result<[f64; 2]> {
    let text = eval_text(
        ctx,
        &format!(
            "var p = FlightGlobals.ActiveVessel.parts.Find(x => x.persistentId == {part}u); \
             var a = p.FindModelAnimators(\"{clip}\")[0]; var c = a.GetClip(\"{clip}\"); \
             var ts = a.GetComponentsInChildren<UnityEngine.Transform>(true); \
             var one = UnityEngine.Vector3.one * 0.1f; \
             var lp = System.Array.ConvertAll(ts, t => t.localPosition); var lr = System.Array.ConvertAll(ts, t => t.localRotation); var ls = System.Array.ConvertAll(ts, t => t.localScale); \
             var now = System.Array.ConvertAll(ts, t => p.transform.InverseTransformPoint(t.TransformPoint(one))); \
             c.SampleAnimation(a.gameObject, 0f); \
             var folded = System.Array.ConvertAll(ts, t => p.transform.InverseTransformPoint(t.TransformPoint(one))); \
             c.SampleAnimation(a.gameObject, c.length); \
             var extended = System.Array.ConvertAll(ts, t => p.transform.InverseTransformPoint(t.TransformPoint(one))); \
             float f0 = 0f, f1 = 0f; \
             for (int i = 0; i < ts.Length; i++) {{ f0 = System.Math.Max(f0, (now[i] - folded[i]).magnitude); f1 = System.Math.Max(f1, (now[i] - extended[i]).magnitude); \
               ts[i].localPosition = lp[i]; ts[i].localRotation = lr[i]; ts[i].localScale = ls[i]; }} \
             f0.ToString(\"R\", System.Globalization.CultureInfo.InvariantCulture) + \" \" + f1.ToString(\"R\", System.Globalization.CultureInfo.InvariantCulture)"
        ),
    )?;
    let n: Vec<f64> = text.split(' ').map(str::parse).collect::<Result<_, _>>().context(text.clone())?;
    Ok([n[0], n[1]])
}

/// Wait for KSP's clock, which follows the server's, to pass `ut`.
fn wait_ut(ctx: &mut Ctx, ut: f64, secs: u64) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while f(&status(ctx)?["ut"]) < ut {
        if Instant::now() > deadline {
            bail!("UT {ut:.1} was not reached");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn thermal(ctx: &mut Ctx, id: u32) -> Result<tp::VesselThermal> {
    topics(ctx, &[(tp::TopicKind::VesselThermal, id)])?.thermal.get(&id).cloned().ok_or_else(|| anyhow!("VESSEL_THERMAL serves nothing for vessel {id}"))
}

fn radiator_of(t: &tp::VesselThermal, part: u32) -> Result<tp::RadiatorStatus> {
    t.radiators.iter().find(|r| r.part == part).cloned().ok_or_else(|| anyhow!("no radiator {part} on VESSEL_THERMAL: {t:?}"))
}

/// `None` for a fixed one.
fn deploy_state(r: &tp::RadiatorStatus) -> Option<tp::DeployState> {
    r.deploy.as_ref().map(|d| d.state())
}

fn radiator(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx).unwrap_or(0);
    let warnings = f(&ready(ctx)?["warnings"]);

    ctx.step("Nova's evaporator as KSP loaded it");
    let log = ksp_log(ctx)?;
    let compiling = |l: &str| l.contains("PartLoader: Compiling Part '");
    let from = log.iter().position(|l| compiling(l) && l.contains(EVAPORATOR)).ok_or_else(|| anyhow!("KSP's log does not say it compiled {EVAPORATOR}"))?;
    let to = log[from + 1..].iter().position(|l| compiling(l)).map_or(log.len(), |n| from + 1 + n);
    let complains = |l: &&String| ["[Warning]", "[Error]", "[Exception]", "[Assert]"].iter().any(|level| l.contains(level));
    let about: Vec<&String> = log[from..to].iter().chain(log.iter().filter(|l| l.contains(EVAPORATOR))).filter(complains).collect();
    ctx.check(about.is_empty(), format!("KSP compiled {EVAPORATOR} with no warning or error, and none names it since ({} lines read; {about:?})", log.len()))?;
    let reported = nova(ctx, "reported_parts", json!({}))?;
    let part = reported.as_array().into_iter().flatten().find(|p| p["name"] == EVAPORATOR).cloned().ok_or_else(|| anyhow!("KSP did not report {EVAPORATOR}"))?;
    let (min, max) = (vec3(&part["bounds"][0]), vec3(&part["bounds"][1]));
    let off = (0..3).map(|i| (max[i] - min[i] - EVAPORATOR_SIZE[i]).abs().max((max[i] + min[i]).abs())).fold(0.0, f64::max);
    ctx.check(off < 0.01, format!("its box is {EVAPORATOR_SIZE:?} m about its origin, to a centimetre ({min:.4?} to {max:.4?})"))?;
    let node = &part["surface"];
    let (at, way) = (vec3(&node["position"]), vec3(&node["orientation"]));
    ctx.check(
        part["nodes"].as_array().is_some_and(Vec::is_empty) && (at[1] - min[1]).abs() < 0.01 && at[0].abs() < 1e-6 && at[2].abs() < 1e-6 && way[1] < -0.999,
        format!("it attaches by the middle of its underside and by nothing else ({node})"),
    )?;

    ctx.step("which way the server has the radiators facing, from KSP's report");
    let shapes = crate::nova_debug::inspect(ctx, "shapes", 0)?;
    let mut normals = Vec::new();
    for (part, want) in FLAT.iter().map(|p| (*p, "One")).chain([(FIN, "Two")]) {
        let (faces, normal) = facing(&shapes, part)?;
        let normal = normal.ok_or_else(|| anyhow!("the server does not know which way {part} faces"))?;
        ctx.check(faces == want, format!("{part} has {want} face(s), looking along {normal:?}"))?;
        normals.push((part, normal));
    }
    ctx.check(facing(&shapes, FOLDING)? == ("EdgeOn".to_string(), None), format!("{FOLDING} turns edge-on: it has no way to face"))?;

    ctx.step("build: an OKTO, a tank of ammonia, a folding radiator, one of each fixed panel and an evaporator");
    new_game(ctx)?;
    enter_editor(ctx)?;
    let core = pick(ctx, "probeCoreOcto.v2")?;
    let tank = add(ctx, "fuelTank", core, json!({"node": "bottom", "child_node": "top"}))?[0];
    add(ctx, FOLDING, tank, surface(0.0, 0.0, 1))?;
    add(ctx, FLAT[0], tank, surface(90.0, 0.5, 1))?;
    add(ctx, FLAT[1], tank, surface(180.0, 0.0, 1))?;
    add(ctx, FIN, tank, surface(270.0, 0.0, 1))?;
    add(ctx, EVAPORATOR, tank, surface(90.0, -0.5, 1))?;
    let ammonia = tp::LoadoutTank { resource: "Ammonia".into(), capacity: AMMONIA_L, tier: 0, amount: AMMONIA_L };
    ui_command(ctx, tp::command::Op::SetTankLoadout(tp::SetTankLoadout { parts: vec![tank], tanks: vec![ammonia], automatic: false }), "the tank is given ammonia")?;

    ctx.step("launch");
    let id = launch(ctx)?;
    let all = nova(ctx, "vessels", json!({}))?;
    let parts = crate::nova::vessel(&all, id)?["parts"].as_array().cloned().unwrap_or_default();
    let named = |name: &str| -> Result<u32> { parts.iter().find(|p| p["name"] == name).map(id_of).ok_or_else(|| anyhow!("no {name} in flight")) };
    let (folding, evaporator) = (named(FOLDING)?, named(EVAPORATOR)?);

    // Each part's mounting as KSP has it: the way from the tank's axis to
    // the part (level, the vessel's axes), and a direction of the part's.
    let mounted = |ctx: &mut Ctx, name: &str, way: [f64; 3]| -> Result<(f64, f64)> {
        let text = eval_text(
            ctx,
            &format!(
                "var p = FlightGlobals.ActiveVessel.parts.Find(x => x.persistentId == {}u); \
                 var o = p.orgPos - p.parent.orgPos; o.y = 0f; var n = p.orgRot * new UnityEngine.Vector3({}f, {}f, {}f); \
                 UnityEngine.Vector3.Dot(n, o.normalized).ToString(\"R\", System.Globalization.CultureInfo.InvariantCulture) + \" \" + o.magnitude.ToString(\"R\", System.Globalization.CultureInfo.InvariantCulture)",
                named(name)?, way[0], way[1], way[2]
            ),
        )?;
        let (along, out) = text.split_once(' ').ok_or_else(|| anyhow!("{text}"))?;
        Ok((along.parse()?, out.parse()?))
    };
    for (part, normal) in &normals {
        let (outward, _) = mounted(ctx, part, *normal)?;
        if *part == FIN {
            ctx.check(outward.abs() < 0.1, format!("{part}, mounted, is a fin: its broad faces look along the tank's side ({outward:.3} of outward)"))?;
        } else {
            ctx.check(outward > 0.9, format!("{part}, mounted, faces away from the tank ({outward:.3} of outward)"))?;
        }
    }
    let (up, out) = mounted(ctx, EVAPORATOR, [0.0, 1.0, 0.0])?;
    // An FL-T400 is 1.25 m across, its side a polygon.
    ctx.check(up > 0.9 && (out - 0.5 * EVAPORATOR_SIZE[1] - 0.625).abs() < 0.05, format!("the evaporator sits on the tank's side by its underside ({up:.3} of outward, its middle {out:.3} m from the axis)"))?;

    ctx.step("VESSEL_THERMAL: the coolant, the fixed panels out, the folding radiator folded, the evaporator off");
    let t = thermal(ctx, id)?;
    let coolant = t.coolant.clone().ok_or_else(|| anyhow!("no coolant served: {t:?}"))?;
    ctx.check((coolant.litres - AMMONIA_L).abs() < 1e-6 && coolant.capacity > 0.0, format!("the tank's {} L are the coolant ({} J)", coolant.litres, coolant.capacity))?;
    ctx.check(t.evaporators.len() == 1 && t.evaporators[0].part == evaporator && !t.evaporators[0].on, format!("one evaporator, off ({:?})", t.evaporators))?;
    for (part, _) in &normals {
        let r = radiator_of(&t, named(part)?)?;
        ctx.check(r.out && r.deploy.is_none() && r.capacity > 0.0, format!("{part} is out ({r:?})"))?;
    }
    let r = radiator_of(&t, folding)?;
    ctx.check(!r.out && deploy_state(&r) == Some(tp::DeployState::Folded) && r.rejecting == 0.0, format!("{FOLDING} is folded and rejects nothing ({r:?})"))?;
    let clip = "Deploy";
    let at = posed(ctx, id)?.get(&folding).copied();
    ctx.check(at == Some(0.0), format!("KSP holds its animation folded ({at:?})"))?;
    let [from_folded, from_extended] = drawn_off(ctx, folding, clip)?;
    ctx.check(from_folded < 1e-3 && from_extended > 0.1, format!("its model stands at the animation's start ({from_folded:.4} m off it, {from_extended:.2} m off its end)"))?;

    ctx.step("extend: the server times the move by KSP's animation, and KSP poses it (THERM-3)");
    let length: f64 = eval_text(ctx, &format!("PartLoader.getPartInfoByName(\"{FOLDING}\").partPrefab.FindModelAnimators(\"{clip}\")[0].GetClip(\"{clip}\").length.ToString(\"R\", System.Globalization.CultureInfo.InvariantCulture)"))?.parse()?;
    ctx.metric("folding_rad_animation_s", format!("{length:.3}"));
    for (extended, moving, done, end) in [(true, tp::DeployState::Extending, tp::DeployState::Extended, 1.0), (false, tp::DeployState::Retracting, tp::DeployState::Folded, 0.0)] {
        let what = if extended { "extend" } else { "retract" };
        let mut ui = topics(ctx, &[(tp::TopicKind::VesselThermal, id)])?;
        let (result, _) = ui.command(tp::command::Op::SetRadiatorDeployed(tp::SetRadiatorDeployed { parts: vec![folding], extended }))?;
        ctx.check(result.status == tp::CommandStatus::Ok as i32, format!("{what} ({})", result.message))?;
        let r = radiator_of(ui.thermal.get(&id).ok_or_else(|| anyhow!("no VESSEL_THERMAL"))?, folding)?;
        let ramp = r.deploy.clone().unwrap_or_default().position.unwrap_or_default();
        let takes = 1.0 / ramp.rate.abs();
        ctx.check(
            deploy_state(&r) == Some(moving) && length > 0.0 && (takes - length).abs() < 1e-3 * length,
            format!("{what}: {:?}, and takes {takes:.3} s, the animation's {length:.3} s", deploy_state(&r)),
        )?;
        // Looked at with the clock stopped (SetPaused): the whole move is
        // about a second, less than the looks may take on a busy machine.
        wait_ut(ctx, ramp.ut + 0.25 * length, 60)?;
        ctx.call("pause", json!({"on": true}))?;
        let mid = posed(ctx, id)?.get(&folding).copied().unwrap_or(-1.0);
        ctx.check(mid > 0.05 && mid < 0.95, format!("paused on the way, KSP has it part way ({mid:.2})"))?;
        // Rejecting only once it is out, and until it has folded.
        let r = radiator_of(&thermal(ctx, id)?, folding)?;
        ctx.check(
            deploy_state(&r) == Some(moving) && r.out == !extended,
            format!("while it moves ({:?}) it {}", deploy_state(&r), if extended { "rejects nothing" } else { "goes on rejecting" }),
        )?;
        ctx.call("pause", json!({"on": false}))?;
        wait_ut(ctx, ramp.ut + length + 0.5, 60)?;
        let t = thermal(ctx, id)?;
        let r = radiator_of(&t, folding)?;
        let all: f64 = t.radiators.iter().filter(|r| r.out).map(|r| r.capacity).sum();
        ctx.check(
            deploy_state(&r) == Some(done) && r.out == extended && r.capacity > 0.0 && (t.capacity - all).abs() < 1e-6,
            format!("then it is {done:?}, and the vessel can reject {:.0} W ({r:?})", t.capacity),
        )?;
        let at = posed(ctx, id)?.get(&folding).copied();
        ctx.check(at == Some(end), format!("and KSP holds its animation there ({at:?})"))?;
        let off = drawn_off(ctx, folding, clip)?;
        ctx.check(off[extended as usize] < 1e-3 && off[1 - extended as usize] > 0.1, format!("its model with it ({:.4} m off the animation's {})", off[extended as usize], if extended { "end" } else { "start" }))?;
    }

    ctx.step("the evaporator's switch (THERM-8)");
    for on in [true, false] {
        let mut ui = topics(ctx, &[(tp::TopicKind::VesselThermal, id)])?;
        let (result, _) = ui.command(tp::command::Op::SetEvaporator(tp::SetEvaporator { parts: vec![evaporator], on }))?;
        let served = ui.thermal.get(&id).and_then(|t| t.evaporators.first()).cloned().unwrap_or_default();
        ctx.check(result.status == tp::CommandStatus::Ok as i32 && served.on == on && served.litres_per_s == 0.0, format!("switched {}: served so, and with the coolant cold it spends nothing ({served:?})", if on { "on" } else { "off" }))?;
    }

    let problems: Vec<String> = server_log_problems(ctx, 0)?.into_iter().filter(|p| p.contains(EVAPORATOR) || p.contains(FOLDING)).collect();
    ctx.check(problems.is_empty(), format!("the server has logged no warning about either part ({problems:?})"))?;
    let complaints: Vec<String> = ksp_log(ctx)?.into_iter().filter(|l| complains(&l) && l.contains(EVAPORATOR)).collect();
    ctx.check(complaints.is_empty(), format!("nor KSP about the evaporator in flight ({complaints:?})"))?;
    crate::nova::finish(ctx, log_from, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_radiators_facing_is_read_from_the_shapes_text() {
        let text = "radPanelLg (\"Large\")\n  radiator: One, facing Some([0.0, 0.0, -1.0])\n  no shape\nfold (\"F\")\n  radiator: EdgeOn, facing None\ntank (\"T\")\n  no shape\n";
        assert_eq!(facing(text, "radPanelLg").unwrap(), ("One".into(), Some([0.0, 0.0, -1.0])));
        assert_eq!(facing(text, "fold").unwrap(), ("EdgeOn".into(), None));
        assert!(facing(text, "tank").is_err() && facing(text, "none").is_err());
    }
}
