//! A flight session for UI tests of the power view: a craft of Nova's
//! shipped stock parts is built in the editor stand-in, launched to the pad,
//! and then held there, frames stepped only when asked, so a test can act
//! through the UI with the simulation standing still and move time on
//! between its checks.
//!
//! The server must run on the shipped definitions with no KSP, and for
//! stock's titles on a GameData directory with the craft's PART configs:
//! `nova-server --gamedata tools/scripted-client/fixtures/power/GameData
//! --definitions data`. (With `--definitions` alone every part is taken on
//! trust and titled by its name.)
//!
//! ```text
//! nova-server --dev --lockstep --gamedata tools/scripted-client/fixtures/power/GameData --definitions data &
//! nova-scripted-client --lockstep --flight power
//! flight craft=power vessel=3 parts=probeCoreOcto.v2:1,solarPanels1:2,...
//! until bus-below 0.3          # after switching on the test load in the UI
//! ok ut=2412.38 bus=0.2994 cell=off
//! ```
//!
//! Lines on standard input, each answered `ok ut=<ut> bus=<fraction>
//! cell=<on|off|none>` or `error: ...`:
//!
//! - `run <seconds>`: advance UT by that much (the server's warp, up to 20 s
//!   of UT a tick, the last ticks at one step each so the end is exact).
//! - `until <condition> [<max seconds>]`: advance, at most 20 s of UT a
//!   frame, until the condition holds as the UI would see it on the power
//!   topic. Fails if it does not within `max` (default a Kerbin year).
//!   Conditions: `sun` and `shade` (the fixed OX-STAT can give power, or
//!   not), `bus-below <f>` and `bus-above <f>` (the batteries together, as
//!   a fraction of their capacity), `cell-on` and `cell-off` (the fuel
//!   cell's controller), `cell-dry` (the cell is on and gives nothing: its
//!   store of reactants is empty).
//! - `state`: the answer only. `devices`: a line per electrical device
//!   (part, kind, on, power, rated, available, deploy state), then the answer.
//! - `quit`.

use std::io::{BufRead, Write};

use anyhow::{anyhow, bail, Result};
use nova_proto::control as cp;
use nova_proto::topics as tp;

use crate::client::{ScriptedClient, DT};
use crate::editor::Editor;
use crate::topics::{sample, TopicProbe};

/// The crafts [`open`] can fly.
pub const CRAFTS: &[&str] = &["power"];

/// The parts of `power`, all on the OKTO: its battery, avionics and test
/// load; a retractable SP-W 3x2, an OX-4L that does not retract, a fixed
/// OX-STAT; a Z-100; a fuel cell with no tank (it runs on its own store of
/// reactants); a PB-NUK; a large radiator panel for the cell's heat
/// (power.md POW-14).
pub const POWER_PARTS: &[&str] =
    &["probeCoreOcto.v2", "solarPanels1", "solarPanels4", "solarPanels5", "batteryPack", "FuelCell", "rtg", "radPanelLg"];

/// What KSP would say of the panels' models: each faces, or turns about,
/// its part's +Y; the SP-W takes 4 s to unfold and the OX-4L 6 s.
fn geometry() -> cp::ReportPartGeometry {
    let g = |name: &str, seconds: f64| cp::PartGeometry {
        name: name.into(),
        sun_axis: Some(cp::Vec3d { x: 0.0, y: 1.0, z: 0.0 }),
        deploy_seconds: seconds,
        ..Default::default()
    };
    cp::ReportPartGeometry { parts: vec![g("solarPanels1", 4.0), g("solarPanels4", 6.0), g("solarPanels5", 0.0)], meshes: vec![] }
}

/// Most UT one frame may cover while looking for a condition.
const MAX_FRAME: f64 = 20.0;
/// The most warp a frame asks for: [`MAX_FRAME`] in one tick.
const MAX_RATE: f64 = MAX_FRAME / DT;

pub struct Session {
    pub craft: String,
    pub vessel: u32,
    /// Part name to the server's id, in the order they were built.
    pub parts: Vec<(String, u32)>,
    probe: TopicProbe,
    /// The warp last asked for.
    rate: f64,
}

/// Start a new game, build `craft` in the editor, launch it to the pad and
/// wait until the UI's power topic shows it.
pub fn open(c: &mut ScriptedClient, token: &str, craft: &str) -> Result<Session> {
    if !CRAFTS.contains(&craft) {
        bail!("no flight craft {craft:?}; there are: {}", CRAFTS.join(", "));
    }
    c.new_game()?;
    c.command_ok(cp::command::Op::ReportPartGeometry(geometry()))?;
    c.request_scene(cp::Scene::Editor)?;
    c.new_craft()?;
    let mut editor = Editor::new("Power Test");
    let root = editor.pick(POWER_PARTS[0]);
    editor.sync(c)?;
    for name in &POWER_PARTS[1..] {
        editor.add(name, root);
        editor.sync(c)?;
    }
    let vessel = c.launch_document()?;
    // The first frames: KSP materialises the vessel.
    for _ in 0..5 {
        c.step()?;
    }
    let mut probe = TopicProbe::connect(&c.welcome.topics_url, token)?;
    probe.subscribe(tp::TopicKind::VesselPower, vessel)?;
    probe.sync()?;
    if probe.power.get(&vessel).is_none_or(|p| p.is_empty()) {
        bail!("the power topic shows nothing for vessel {vessel}");
    }
    // The vessel's parts have ids of their own, not the document's.
    let flown = c.vessels.get(&vessel).ok_or_else(|| anyhow!("vessel {vessel} was not materialised"))?;
    let parts = POWER_PARTS
        .iter()
        .map(|name| {
            let id = flown.parts.iter().find(|p| p.name == *name).map(|p| p.id);
            id.map(|id| (name.to_string(), id)).ok_or_else(|| anyhow!("the vessel has no {name}"))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Session { craft: craft.to_string(), vessel, parts, probe, rate: 1.0 })
}

impl Session {
    /// The line a test waits for.
    pub fn announce(&self) -> String {
        let parts: Vec<String> = self.parts.iter().map(|(n, id)| format!("{n}:{id}")).collect();
        format!("flight craft={} vessel={} parts={}", self.craft, self.vessel, parts.join(","))
    }

    fn devices(&self) -> impl Iterator<Item = &tp::PowerDevice> {
        self.probe.power.get(&self.vessel).into_iter().flat_map(|m| m.values()).flat_map(|p| &p.devices)
    }

    /// The batteries together, as a fraction of their capacity, at `ut`.
    pub fn bus(&self, ut: f64) -> f64 {
        let (mut level, mut capacity) = (0.0, 0.0);
        for p in self.probe.power.get(&self.vessel).into_iter().flat_map(|m| m.values()) {
            if let Some(b) = &p.battery {
                capacity += b.capacity;
                level += b.charge.as_ref().map_or(0.0, |r| sample(r, ut));
            }
        }
        if capacity > 0.0 { level / capacity } else { 0.0 }
    }

    fn cell(&self) -> Option<&tp::PowerDevice> {
        self.devices().find(|d| d.kind == tp::PowerDeviceKind::FuelCell as i32)
    }

    fn sun(&self) -> bool {
        let fixed = self.parts.iter().find(|(n, _)| n == "solarPanels5").map(|(_, id)| *id);
        let Some(entry) = fixed.and_then(|id| self.probe.power.get(&self.vessel)?.get(&id)) else { return false };
        entry.devices.iter().any(|d| d.kind == tp::PowerDeviceKind::SolarPanel as i32 && d.available_power > 0.0)
    }

    fn holds(&self, cond: &[&str], ut: f64) -> Result<bool> {
        let fraction = |s: Option<&&str>| -> Result<f64> {
            s.ok_or_else(|| anyhow!("a fraction is wanted"))?.parse::<f64>().map_err(|_| anyhow!("not a fraction"))
        };
        Ok(match cond {
            ["sun", ..] => self.sun(),
            ["shade", ..] => !self.sun(),
            ["bus-below", rest @ ..] => self.bus(ut) < fraction(rest.first())?,
            ["bus-above", rest @ ..] => self.bus(ut) > fraction(rest.first())?,
            ["cell-on", ..] => self.cell().is_some_and(|d| d.on),
            ["cell-off", ..] => self.cell().is_some_and(|d| !d.on),
            ["cell-dry", ..] => self.cell().is_some_and(|d| d.on && d.power.abs() < 1e-6),
            _ => bail!("conditions: sun | shade | bus-below <f> | bus-above <f> | cell-on | cell-off | cell-dry"),
        })
    }

    pub fn state(&self, c: &ScriptedClient) -> String {
        let cell = match self.cell() {
            Some(d) if d.on => "on",
            Some(_) => "off",
            None => "none",
        };
        format!("ut={:.2} bus={:.4} cell={cell}", c.ut, self.bus(c.ut))
    }

    /// One frame covering at most `max` seconds of UT, then what the UI
    /// would now see.
    fn frame(&mut self, c: &mut ScriptedClient, max: f64) -> Result<()> {
        let rate = (max / DT).floor().clamp(1.0, MAX_RATE);
        if rate != self.rate {
            c.set_warp(rate)?;
            self.rate = rate;
        }
        c.step()?;
        self.probe.sync()?;
        Ok(())
    }

    pub fn run(&mut self, c: &mut ScriptedClient, seconds: f64) -> Result<()> {
        let until = c.ut + seconds;
        while c.ut < until - DT / 2.0 {
            // Big frames first, single steps at the end, so the end is exact.
            let left = until - c.ut;
            self.frame(c, (left / 4.0).clamp(DT, MAX_FRAME))?;
        }
        Ok(())
    }

    pub fn until(&mut self, c: &mut ScriptedClient, cond: &[&str], max: f64) -> Result<()> {
        let limit = c.ut + max;
        self.holds(cond, c.ut)?; // a malformed condition fails at once
        while !self.holds(cond, c.ut)? {
            if c.ut > limit {
                bail!("{} did not happen within {max} s of UT", cond.join(" "));
            }
            self.frame(c, MAX_FRAME)?;
        }
        Ok(())
    }

    /// Take lines until `quit` or the end of the input.
    pub fn serve(&mut self, c: &mut ScriptedClient, input: impl BufRead, mut out: impl Write) -> Result<()> {
        const YEAR: f64 = 9_203_545.0;
        for line in input.lines() {
            let line = line?;
            let words: Vec<&str> = line.split_whitespace().collect();
            let result = match words.as_slice() {
                [] => continue,
                ["quit"] => return Ok(()),
                ["state"] => Ok(()),
                ["devices"] => {
                    for (part, entry) in self.probe.power.get(&self.vessel).into_iter().flat_map(|m| m.iter()) {
                        for d in &entry.devices {
                            writeln!(out, "part={part} kind={} on={} power={:.3} rated={:.3} available={:.3} deploy={:?}", d.kind, d.on, d.power, d.rated_power, d.available_power, d.deploy.as_ref().map(|x| x.state))?;
                        }
                    }
                    Ok(())
                }
                ["run", s] => match s.parse::<f64>() {
                    Ok(s) if s.is_finite() && s >= 0.0 => self.run(c, s),
                    _ => Err(anyhow!("{s:?} is not a number of seconds")),
                },
                ["until", cond @ ..] if !cond.is_empty() => {
                    // A trailing number after a condition that takes none,
                    // or after the fraction, is the limit.
                    let takes = matches!(cond[0], "bus-below" | "bus-above") as usize;
                    let (cond, max) = match cond.get(1 + takes).map(|m| m.parse::<f64>()) {
                        Some(Ok(m)) => (&cond[..1 + takes], m),
                        Some(Err(_)) => (cond, f64::NAN),
                        None => (cond, YEAR),
                    };
                    if max.is_nan() {
                        Err(anyhow!("the limit is not a number of seconds"))
                    } else {
                        self.until(c, cond, max)
                    }
                }
                _ => Err(anyhow!("{:?}: commands are run <s> | until <condition> [<max s>] | state | quit", line.trim())),
            };
            match result {
                Ok(()) => writeln!(out, "ok {}", self.state(c))?,
                Err(e) => writeln!(out, "error: {e}")?,
            }
            out.flush()?;
        }
        Ok(())
    }
}
