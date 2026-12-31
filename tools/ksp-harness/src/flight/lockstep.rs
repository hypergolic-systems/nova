//! A flight with no KSP: a `nova-server` of its own in lockstep with the
//! scripted client, over ground kept from a real KSP or the synthetic one.

use super::{kept_dir, Helper, Kept, Leg, Link, Over, Settings};
use crate::install::repository;
use anyhow::{bail, Context, Result};
use nova_autopilot::{Command, Place};
use nova_proto::topics::TopicKind;
use nova_proto::{control as cp, realtime as rp};
use nova_scripted_client::kept::KeptGround;
use nova_scripted_client::{geometry, ground, ScriptedClient, ServerProcess, TopicProbe};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Lockstep {
    pub(super) client: ScriptedClient,
    process: ServerProcess,
    pub server: PathBuf,
    data: PathBuf,
}

impl Lockstep {
    pub fn start(settings: &Settings, data: &Path) -> Result<Lockstep> {
        let gamedata = settings.base.join("GameData");
        let kept = match settings.over {
            Over::Synthetic => None,
            over => {
                let kept = KeptGround::load(&kept_dir())?.filter(|k| k.usable() && gamedata.join("Squad").is_dir());
                if kept.is_none() && over == Over::Kept {
                    bail!("no real ground is kept in {} (or KSP's models are not at {}): fly with --ksp, then `ksp-harness keep-ground` its journal", kept_dir().display(), gamedata.display());
                }
                kept
            }
        };
        let kept = kept.map(|mut k| {
            for w in &settings.without {
                match w {
                    Kept::Quads => k.quads.clear(),
                    Kept::Scenery => k.scenery.clear(),
                    Kept::Shapes => k.geometry = None,
                }
            }
            k
        });
        // KSP's ground: the client answers with kept or synthetic quads.
        let mut args = vec!["--terrain".to_string(), "ksp".into()];
        if kept.is_some() {
            // The parts' shapes are read from KSP's own models.
            args.extend(["--gamedata".into(), text(&gamedata)?]);
        } else {
            args.extend(["--definitions".into(), text(&extracted_nodes())?]);
        }
        Lockstep::spawn(data, args, kept)
    }

    /// The server's data directory.
    pub(super) fn data(&self) -> &Path {
        &self.data
    }

    /// On the ground the server makes itself, as a player's is: nothing of a
    /// KSP is used, and the launch pad is the client's slab. `args`: more of
    /// the server's.
    pub(super) fn on_novas_ground(data: &Path, args: &[&str]) -> Result<Lockstep> {
        let mut all = vec!["--definitions".to_string(), text(&extracted_nodes())?];
        all.extend(args.iter().map(|a| a.to_string()));
        Lockstep::spawn(data, all, None)
    }

    fn spawn(data: &Path, more: Vec<String>, kept: Option<KeptGround>) -> Result<Lockstep> {
        let root = repository();
        let server = root.join("target/release/nova-server");
        std::fs::create_dir_all(data)?;
        let mut args = vec!["--lockstep".to_string(), "--dev-commands".into(), "--data-dir".into(), text(data)?, "--definitions".into(), text(&root.join("data"))?];
        args.extend(more);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        // Whose ground is said here, not by the shell.
        let process = ServerProcess::spawn_without(&server, &args, &["NOVA_DEV_COMMANDS", "NOVA_TERRAIN"])?;
        let a = &process.announcement;
        let client = match kept {
            Some(k) => ScriptedClient::connect_on(&a.control, &a.token, Arc::new(k))?,
            None => ScriptedClient::connect_lockstep(&a.control, &a.token)?,
        };
        Ok(Lockstep { client, process, server, data: data.to_path_buf() })
    }

    /// The topics, as the UI has them. The server drops a probe it has not
    /// heard for 30 s: make one for each look.
    pub(super) fn probe(&self) -> Result<TopicProbe> {
        TopicProbe::connect(&self.process.announcement.topics, &self.process.announcement.token)
    }

    /// The name the server has for a vessel.
    pub(super) fn vessel_name(&self, vessel: u32) -> Result<String> {
        let mut probe = self.probe()?;
        probe.subscribe(TopicKind::Vessels, 0)?;
        probe.sync()?;
        Ok(probe.vessels.get(&vessel).context("the server has no such vessel")?.name.clone())
    }

    /// Where the server keeps its saves.
    pub(super) fn saves(&self) -> PathBuf {
        self.data.join("saves")
    }
}

/// The attach nodes read from a KSP once, for a server with none.
pub(super) fn extracted_nodes() -> PathBuf {
    repository().join("server/nova-server/fixtures/extracted")
}

fn text(p: &Path) -> Result<String> {
    p.to_str().map(str::to_string).context("a path that is not UTF-8")
}

impl Link for Lockstep {
    fn ground(&self) -> String {
        match &self.client.kept {
            Some(k) => {
                let of = |none: bool| if none { "synthetic" } else { "KSP's own" };
                format!("kept from a KSP run: {} terrain, {} scenery, {} part shapes", of(k.quads.is_empty()), of(k.scenery.is_empty()), of(k.geometry.is_none()))
            }
            None => "synthetic: a plateau and a slab for a pad, with stand-in part shapes".into(),
        }
    }

    fn to_pad(&mut self, craft: &str) -> Result<u32> {
        let c = &mut self.client;
        c.new_game()?;
        if c.kept.as_ref().is_none_or(|k| k.geometry.is_none()) && [nova_server::crafts::ATTITUDE_STOCK, nova_server::crafts::POD_HOPPER, nova_server::crafts::POD_LANDER].contains(&craft) {
            c.command_ok(cp::command::Op::ReportPartGeometry(geometry::attitude_stock_report()))?;
        }
        // A server knows a craft only if KSP had its parts.
        let kept = c.kept.is_some();
        let v = c.launch(craft).with_context(|| if kept { format!("{craft} over the ground kept in {}: it may be kept from a KSP that lacked the craft's parts (keep one's of the full install)", kept_dir().display()) } else { craft.to_string() })?;
        c.run_until(20.0, |c| c.last_snapshot.as_ref().and_then(|s| s.response.as_ref()).is_some_and(|r| r.vessel == v))?;
        c.run_for(1.0)?;
        // On what this flight says it is over, not the server's stand-in.
        if !c.ground_refused.is_empty() || c.scenery_wanted.iter().all(|w| w.site != "LaunchPad") {
            bail!("the server has not taken the launch pad's scenery: refused {:?}, asked for {:?}", c.ground_refused, c.scenery_wanted);
        }
        Ok(v)
    }

    fn home(&mut self) -> Result<(nova_sim::Body, Place)> {
        let site = match self.client.kept.as_ref().and_then(|k| k.install.as_ref()) {
            Some(i) => i.launch_sites.iter().find(|s| s.name == "LaunchPad").map(|s| (s.body, s.latitude, s.longitude)),
            None => self.client.sites.iter().find(|s| s.name == "LaunchPad").map(|s| (s.body, s.latitude, s.longitude)),
        };
        let (body, latitude, longitude) = site.context("no launch pad")?;
        let home = self.client.bodies.bodies().iter().find(|b| b.id.0 == body).cloned().context("the launch pad's body is unknown")?;
        Ok((home, Place { latitude, longitude }))
    }

    fn scenery(&mut self) -> Result<Vec<cp::Scenery>> {
        let c = &self.client;
        Ok(match &c.kept {
            Some(k) if !k.scenery.is_empty() => k.scenery.values().cloned().collect(),
            _ => c.sites.iter().filter_map(|s| c.bodies.bodies().iter().find(|b| b.id.0 == s.body).map(|b| ground::site_scenery(b, s))).collect(),
        })
    }

    fn quad(&mut self, key: &cp::QuadKey) -> Result<Option<cp::TerrainQuad>> {
        let body = self.home()?.0.id.0;
        let wanted = cp::TerrainWanted { request_id: 0, body, quads: vec![key.clone()] };
        let c = &self.client;
        let answer = match &c.kept {
            Some(k) if !k.quads.is_empty() => k.answer(&wanted).ok(),
            _ => ground::quads(&wanted, &c.bodies, &c.sites),
        };
        Ok(answer.and_then(|a| a.quads.into_iter().next()))
    }

    fn stage(&mut self) -> Result<()> {
        self.client.stage()
    }

    fn switch(&mut self, what: Helper, on: bool) -> Result<()> {
        let vessel = self.client.active_vessel;
        let op = match what {
            Helper::Sas => cp::command::Op::SetSas(cp::SetSas { vessel, on }),
            Helper::Rcs => cp::command::Op::SetRcs(cp::SetRcs { vessel, on }),
        };
        self.client.command_ok(op).map(drop)
    }

    fn legs(&mut self, extended: bool) -> Result<()> {
        let vessel = self.client.active_vessel;
        self.client.command_ok(cp::command::Op::SetLegs(cp::SetLegs { vessel, extended })).map(drop)
    }

    fn legs_now(&mut self) -> Result<Vec<Leg>> {
        let c = &self.client;
        let ut = c.last_snapshot.as_ref().map_or(0.0, |s| s.ut);
        let parts = &c.active().context("no vessel is flown")?.parts;
        let ramps = parts.iter().filter(|p| p.name.to_lowercase().contains("landingleg")).filter_map(|p| c.outputs.get(&p.id)?.deploy.as_ref());
        Ok(ramps.map(|r| Leg { out: (r.value + r.rate * (ut - r.ut)).clamp(0.0, 1.0), drawn: None }).collect())
    }

    fn put(&mut self, m: cp::DevSetMotion) -> Result<()> {
        self.client.command_ok(cp::command::Op::DevSetMotion(m)).map(drop)
    }

    fn helpers(&mut self) -> Result<(bool, bool)> {
        Ok(self.client.controls.get(&self.client.active_vessel).map_or((false, false), |c| (c.sas, c.rcs)))
    }

    fn parts(&mut self) -> Result<usize> {
        Ok(self.client.active().map_or(0, |v| v.parts.len()))
    }

    /// A command given now is for the next tick: it acts from the state on.
    fn snapshot(&mut self) -> Result<(rp::Snapshot, f64)> {
        Ok((self.client.last_snapshot.clone().context("the server has sent no snapshot")?, 0.0))
    }

    fn give(&mut self, c: &Command) -> Result<()> {
        self.client.input = [c.pitch, c.yaw, c.roll, c.x, c.y, c.z];
        self.client.throttle = c.throttle;
        self.client.step()?;
        if let Some(why) = self.client.ground_refused.first() {
            bail!("the server refused the ground: {why}");
        }
        Ok(())
    }

    fn drawn_off(&mut self) -> Result<Option<[f64; 3]>> {
        Ok(None)
    }

    fn files(&mut self) -> Result<(PathBuf, PathBuf)> {
        if !self.process.is_running() {
            bail!("nova-server died in the flight");
        }
        Ok((self.data.clone(), self.server.clone()))
    }
}
