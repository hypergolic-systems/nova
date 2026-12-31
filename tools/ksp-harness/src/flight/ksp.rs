//! A flight with KSP in the loop: the same server started by the mod, its
//! snapshots and input passing through KSP (`nova op=fly`), and what KSP
//! draws read back.

use super::{DrawnLeg, Helper, Leg, Link};
use crate::nova::{base64, command_ok, f, new_game, nova, stands_on_scenery, status, vessel, wait_status, wait_vessels, in_physics};
use crate::nova_viewer::{placement_of, read_back_error};
use crate::scenario::Ctx;
use anyhow::{bail, Context, Result};
use nova_autopilot::{Command, Place};
use nova_proto::{control as cp, realtime as rp};
use nova_scripted_client::client::DT;
use nova_scripted_client::kept::KeptGround;
use prost::Message as _;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct InKsp<'a, 'b> {
    ctx: &'a mut Ctx<'b>,
    vessel: u32,
    /// The newest snapshot, and the delay of a command given on it.
    newest: Option<(rp::Snapshot, f64)>,
    /// What this KSP has sent of its world.
    world: Option<KeptGround>,
}

impl<'a, 'b> InKsp<'a, 'b> {
    pub fn new(ctx: &'a mut Ctx<'b>) -> Self {
        InKsp { ctx, vessel: 0, newest: None, world: None }
    }

    /// One exchange with the mod's pilot hook.
    fn exchange(&mut self, args: Value) -> Result<()> {
        let r = nova(self.ctx, "fly", args)?;
        let s = rp::Snapshot::decode(base64(r["snapshot"].as_str().context("no snapshot from the mod")?)?.as_slice())?;
        // The next sample is for the tick after the last one sent, or later,
        // and acts in the step that ends in it: from the last one's tick on.
        let delay = (f(&r["tag"]) - s.tick as f64) * DT;
        self.newest = Some((s, delay.max(0.0)));
        Ok(())
    }

    fn world(&mut self) -> Result<&KeptGround> {
        if self.world.is_none() {
            // The journal of this game holds what KSP reported and sent.
            std::thread::sleep(Duration::from_millis(1500));
            let journal = super::newest(&self.files()?.0.join("journal"), "nvj")?;
            let mut world = KeptGround::default();
            world.take(&nova_server::journal::file::read_journal(&std::fs::read(&journal)?).0);
            if !world.usable() {
                bail!("{} lacks KSP's world: its reports, scenery or terrain", journal.display());
            }
            self.world = Some(world);
        }
        self.world.as_ref().context("no world")
    }
}

impl Link for InKsp<'_, '_> {
    fn ground(&self) -> String {
        "KSP's own".into()
    }

    fn to_pad(&mut self, craft: &str) -> Result<u32> {
        let ctx = &mut *self.ctx;
        crate::nova::ready(ctx)?;
        new_game(ctx)?;
        let result = command_ok(ctx, "launch", "launch", json!({"craft": craft}))?;
        let id = f(&result["vessel"]) as u32;
        ctx.wait(&["scene==FLIGHT", "transitioning==false", "flight_ready==true"], 240)?;
        wait_status(ctx, "the flight scene's desired world to be applied", 30, |s| s["desired_applied"] == true)?;
        wait_vessels(ctx, "the vessel in the server's physics", 30, |v| vessel(v, id).is_ok_and(in_physics))?;
        stands_on_scenery(ctx)?;
        self.vessel = id;
        self.exchange(hands_off())?;
        Ok(id)
    }

    fn home(&mut self) -> Result<(nova_sim::Body, Place)> {
        let world = self.world()?;
        let site = world.install.as_ref().and_then(|i| i.launch_sites.iter().find(|s| s.name == "LaunchPad")).cloned().context("KSP reported no launch pad")?;
        let home = world.bodies()?.into_iter().find(|b| b.id.0 == site.body).context("the launch pad's body is unknown")?;
        Ok((home, Place { latitude: site.latitude, longitude: site.longitude }))
    }

    fn scenery(&mut self) -> Result<Vec<cp::Scenery>> {
        Ok(self.world()?.scenery.values().cloned().collect())
    }

    fn quad(&mut self, key: &cp::QuadKey) -> Result<Option<cp::TerrainQuad>> {
        let body = self.home()?.0.id.0;
        let wanted = cp::TerrainWanted { request_id: 0, body, quads: vec![key.clone()] };
        if let Ok(a) = self.world()?.answer(&wanted) {
            return Ok(a.quads.into_iter().next());
        }
        // Not sent yet: as the mod would send it now.
        let r = nova(self.ctx, "terrain_quad", json!({"body": body, "face": key.face, "level": key.level, "x": key.x, "y": key.y}))?;
        let quad = cp::TerrainQuad::decode(base64(r.as_str().context("no quad from the mod")?)?.as_slice())?;
        if let Some(w) = &mut self.world {
            w.add_quad(body, quad.clone());
        }
        Ok(Some(quad))
    }

    fn stage(&mut self) -> Result<()> {
        command_ok(self.ctx, "stage", "stage", json!({})).map(drop)
    }

    fn switch(&mut self, what: Helper, on: bool) -> Result<()> {
        let group = match what {
            Helper::Sas => "SAS",
            Helper::Rcs => "RCS",
        };
        crate::nova::switch(self.ctx, self.vessel, group, on).map(drop)
    }

    fn legs(&mut self, out: bool) -> Result<()> {
        self.ctx.call("action_group", json!({"group": "Gear", "on": out})).map(drop)
    }

    fn legs_now(&mut self) -> Result<Vec<Leg>> {
        let v = nova(self.ctx, "vessels", json!({}))?;
        let parts = vessel(&v, self.vessel)?["parts"].as_array().cloned().unwrap_or_default();
        Ok(parts
            .iter()
            .filter(|p| !p["leg_pressed"].is_null())
            .map(|p| {
                let sounds = p["sounds"].as_array().cloned().unwrap_or_default();
                let sounds = sounds.iter().map(|s| (s["role"].as_str().unwrap_or("").to_string(), f(&s["starts"]) as u64, s["playing"] == true)).collect();
                let drawn = DrawnLeg { out: f(&p["deploy"]), pressed: f(&p["leg_pressed"]), gap: p["leg_gap"].as_f64(), sounds };
                Leg { out: f(&p["leg_out"]), drawn: Some(drawn) }
            })
            .collect())
    }

    fn put(&mut self, _: cp::DevSetMotion) -> Result<()> {
        bail!("probes are flown without KSP")
    }

    fn helpers(&mut self) -> Result<(bool, bool)> {
        let v = nova(self.ctx, "vessels", json!({}))?;
        let v = vessel(&v, self.vessel)?;
        Ok((v["sas"] == true, v["rcs"] == true))
    }

    fn parts(&mut self) -> Result<usize> {
        let v = nova(self.ctx, "vessels", json!({}))?;
        Ok(vessel(&v, self.vessel)?["parts"].as_array().map_or(0, Vec::len))
    }

    fn snapshot(&mut self) -> Result<(rp::Snapshot, f64)> {
        self.newest.clone().context("the mod has passed on no snapshot")
    }

    fn give(&mut self, c: &Command) -> Result<()> {
        let seen = self.newest.as_ref().map_or(0, |(s, _)| s.tick);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.exchange(json!({"pitch": c.pitch, "yaw": c.yaw, "roll": c.roll, "x": c.x, "y": c.y, "z": c.z, "throttle": c.throttle}))?;
            if self.newest.as_ref().is_some_and(|(s, _)| s.tick > seen) {
                return Ok(());
            }
            if Instant::now() > deadline {
                self.ctx.ksp.check_alive()?;
                bail!("the server's snapshots stopped at tick {seen}");
            }
        }
    }

    fn drawn_off(&mut self) -> Result<Option<[f64; 3]>> {
        let p = nova(self.ctx, "placement", json!({}))?;
        Ok(placement_of(&p, self.vessel).map(|r| read_back_error(&r)))
    }

    fn files(&mut self) -> Result<(PathBuf, PathBuf)> {
        let s = status(self.ctx)?;
        let log = PathBuf::from(s["server_log"].as_str().context("the mod names no server log")?);
        let server = self.ctx.ksp.ksp_dir.join("GameData/Nova/bin/nova-server");
        Ok((log.parent().context("a log with no directory")?.to_path_buf(), server))
    }
}

fn hands_off() -> Value {
    json!({"pitch": 0, "yaw": 0, "roll": 0, "x": 0, "y": 0, "z": 0, "throttle": 0})
}
