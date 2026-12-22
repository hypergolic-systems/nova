//! The debug channel's relay into KSP (proto/nova_debug.proto; design:
//! docs/superpowers/specs/2026-12-15-debug-channel-design.md): C# evaluated
//! by the mod on a debug peer's behalf, and screenshots.
//!
//! The scenario is a debug peer itself: it finds the server the mod started
//! through `server.json` in the server's data directory, says Hello with
//! the server's token, and asks. It needs development commands on, which
//! the pruned install is started with (NOVA_DEV_COMMANDS=1).

use crate::nova::{finish, server_log_lines, status, to_pad};
use crate::scenario::{Ctx, Needs, Scenario};
use anyhow::{anyhow, bail, Context, Result};
use nova_proto::debug as dp;
use nova_proto::framing;
use dp::{debug_request, debug_response};
use serde_json::Value;
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

pub const ALL: &[Scenario] = &[Scenario {
    name: "client/debug",
    about: "the debug channel's relay into KSP: C# evaluated in the flight scene names the vessel the server flies, compile errors and exceptions are errors, a variable lasts from one evaluation to the next, a deep object is written within its limits, and a headless KSP answers a screenshot with \"no graphics device\"",
    ..Scenario::ksp(Needs::PRUNED, debug)
}];

/// A debug peer of the server, blocking.
pub(crate) struct Peer {
    stream: TcpStream,
    next: u32,
}

impl Peer {
    /// From the announcement the server wrote into its data directory.
    pub(crate) fn connect(data_dir: &Path) -> Result<Self> {
        let path = data_dir.join("server.json");
        let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let announcement: Value = serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        let server = &announcement["nova_server"];
        let addr = server["debug"].as_str().ok_or_else(|| anyhow!("{} names no debug channel: are development commands on?", path.display()))?;
        let token = server["token"].as_str().unwrap_or_default();
        let stream = TcpStream::connect(addr).with_context(|| format!("connecting to the debug channel at {addr}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(60)))?;
        let mut peer = Peer { stream, next: 1 };
        let hello = dp::Hello { protocol: dp::PROTOCOL, token: token.to_string(), client: "ksp-harness client/debug".into() };
        match peer.ask(debug_request::Kind::Hello(hello))? {
            debug_response::Kind::Welcome(_) => Ok(peer),
            other => bail!("the debug channel did not welcome the harness: {other:?}"),
        }
    }

    pub(crate) fn ask(&mut self, kind: debug_request::Kind) -> Result<debug_response::Kind> {
        let id = self.next;
        self.next += 1;
        framing::write(&mut self.stream, &dp::DebugRequest { id, kind: Some(kind) })?;
        loop {
            let answer: dp::DebugResponse = framing::read(&mut self.stream)?.ok_or_else(|| anyhow!("the server closed the debug connection"))?;
            if answer.id != id {
                continue;
            }
            return answer.kind.ok_or_else(|| anyhow!("an empty answer to request {id}"));
        }
    }

    /// The JSON of an evaluation, or its error.
    fn eval(&mut self, code: &str, depth: u32, max_bytes: u32) -> Result<std::result::Result<String, String>> {
        let request = dp::Eval { code: code.into(), depth, max_bytes, timeout_ms: 30_000 };
        Ok(match self.ask(debug_request::Kind::Eval(request))? {
            debug_response::Kind::Json(json) => Ok(json),
            debug_response::Kind::Error(e) => Err(e),
            other => bail!("an evaluation of `{code}` was answered with {other:?}"),
        })
    }

    /// The parsed value of an evaluation that must succeed.
    fn value(&mut self, code: &str, depth: u32, max_bytes: u32) -> Result<(Value, usize)> {
        match self.eval(code, depth, max_bytes)? {
            Ok(json) => Ok((serde_json::from_str(&json).with_context(|| format!("`{code}` answered with JSON that does not parse: {json}"))?, json.len())),
            Err(e) => bail!("`{code}` failed: {e}"),
        }
    }
}

/// A part of the server's state as text (`Inspect`), through a debug peer
/// of the server the mod started or attached to.
pub(crate) fn inspect(ctx: &mut Ctx, root: &str, id: u32) -> Result<String> {
    let s = status(ctx)?;
    let log = s["server_log"].as_str().ok_or_else(|| anyhow!("no server log path"))?;
    let data_dir = Path::new(log).parent().ok_or_else(|| anyhow!("the server log {log} is in no directory"))?.to_path_buf();
    let mut peer = Peer::connect(&data_dir)?;
    match peer.ask(debug_request::Kind::Inspect(dp::Inspect { root: root.into(), id }))? {
        debug_response::Kind::Text(t) => Ok(t),
        other => bail!("Inspect {root} {id} was answered with {other:?}"),
    }
}

fn debug(ctx: &mut Ctx) -> Result<()> {
    let log_from = server_log_lines(ctx)?;
    let warnings_before = crate::nova::f(&status(ctx)?["warnings"]);
    let id = to_pad(ctx)?;

    let s = status(ctx)?;
    let log = s["server_log"].as_str().ok_or_else(|| anyhow!("no server log path"))?;
    let data_dir = Path::new(log).parent().ok_or_else(|| anyhow!("the server log {log} is in no directory"))?.to_path_buf();
    let mut peer = Peer::connect(&data_dir)?;

    // What the server flies is what KSP flies.
    let status = match peer.ask(debug_request::Kind::Status(dp::Status {}))? {
        debug_response::Kind::Status(s) => s,
        other => bail!("Status was answered with {other:?}"),
    };
    ctx.check(status.ksp_attached, "the server says KSP is attached")?;
    ctx.check(status.active_vessel == id, format!("the server flies the launched vessel ({} and {id})", status.active_vessel))?;
    let (name, _) = peer.value("FlightGlobals.ActiveVessel.vesselName", 0, 0)?;
    let name = name.as_str().ok_or_else(|| anyhow!("the vessel's name is not a string: {name}"))?.to_string();
    let inspected = match peer.ask(debug_request::Kind::Inspect(dp::Inspect { root: "vessel".into(), id }))? {
        debug_response::Kind::Text(t) => t,
        other => bail!("Inspect vessel {id} was answered with {other:?}"),
    };
    ctx.check(
        !name.is_empty() && inspected.contains(&format!("name: {name:?}")),
        format!("KSP's active vessel is called what the server calls vessel {id} ({name:?})"),
    )?;
    let (scene, _) = peer.value("HighLogic.LoadedScene", 0, 0)?;
    ctx.check(scene == "FLIGHT", format!("an enum is written by name ({scene})"))?;

    // What goes wrong is an error, saying what.
    let compile = peer.eval("FlightGlobals.NoSuchMember", 0, 0)?;
    ctx.check(
        matches!(&compile, Err(e) if e.starts_with("compile error") && e.contains("NoSuchMember")),
        format!("a compile error is an error naming what is wrong ({compile:?})"),
    )?;
    let thrown = peer.eval("((string)null).Length", 0, 0)?;
    ctx.check(
        matches!(&thrown, Err(e) if e.starts_with("exception") && e.contains("NullReferenceException")),
        format!("an exception is an error naming it ({thrown:?})"),
    )?;
    let incomplete = peer.eval("if (true) {", 0, 0)?;
    ctx.check(incomplete.is_err(), format!("incomplete code is an error ({incomplete:?})"))?;

    // The evaluator keeps its variables.
    let (statement, _) = peer.value("var novaHarnessParts = FlightGlobals.ActiveVessel.parts.Count;", 0, 0)?;
    ctx.check(statement["$statement"] == true, format!("a statement answers that it has no value ({statement})"))?;
    let (count, _) = peer.value("novaHarnessParts * 10 + 1", 0, 0)?;
    ctx.check(count == 71, format!("a variable lasts to the next evaluation: the slice's 7 parts ({count})"))?;

    // Values, at the limits.
    let (vector, _) = peer.value("new Vector3(1, 2, 3)", 0, 0)?;
    let components: Vec<f64> = vector.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    ctx.check(components == [1.0, 2.0, 3.0], format!("a vector is an array ({vector})"))?;
    let (parts, _) = peer.value("FlightGlobals.ActiveVessel.parts", 1, 0)?;
    let parts = parts.as_array().cloned().unwrap_or_default();
    ctx.check(
        parts.len() == 7 && parts.iter().all(|p| p["$type"] == "Part" && p["name"].is_string() && p["path"].is_string() && p.as_object().is_some_and(|o| o.len() == 3)),
        "a list of parts is an array of Unity objects, each its type, name and scene path only",
    )?;
    let (vessel, _) = peer.value("FlightGlobals.ActiveVessel", 1, 0)?;
    let members = vessel.as_object().map_or(0, |o| o.len());
    ctx.check(vessel["$type"] == "Vessel" && members > 50, format!("the top-level Unity object has its members ({members})"))?;
    ctx.check(
        vessel["parts"]["$type"] == "List<Part>" && vessel["parts"]["count"] == 7,
        format!("past the depth limit a collection is its type and count ({})", vessel["parts"]),
    )?;
    let max = 20_000;
    let (deep, len) = peer.value("FlightGlobals.ActiveVessel", 6, max)?;
    ctx.check(deep["$type"] == "Vessel", "a deep object is written")?;
    ctx.check(len <= max as usize + 1024, format!("within its byte limit ({len} bytes for {max})"))?;
    ctx.check(deep.to_string().contains("\"$truncated\":true"), "and says where it was cut")?;
    let (cycle, _) = peer.value("var novaHarnessCycle = new List<object>(); novaHarnessCycle.Add(novaHarnessCycle); novaHarnessCycle", 4, 0)?;
    ctx.check(cycle == serde_json::json!([{"$ref": "$"}]), format!("a cycle is cut ({cycle})"))?;

    // No screen to take headless.
    let shot = peer.ask(debug_request::Kind::Screenshot(dp::Screenshot { max_width: 0, timeout_ms: 30_000 }))?;
    ctx.check(
        matches!(&shot, debug_response::Kind::Error(e) if e.contains("no graphics device")),
        format!("a headless KSP answers a screenshot with \"no graphics device\" ({shot:?})"),
    )?;

    finish(ctx, log_from, warnings_before)
}
