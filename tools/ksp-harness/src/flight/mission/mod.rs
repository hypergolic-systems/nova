//! A mission to the Mun and back
//! (docs/superpowers/specs/2026-12-30-mun-mission-design.md), and what flies
//! any part of one: [`Mission`]. It is flown on a `nova-server` of its own,
//! on Nova's ground, in lockstep with the scripted client, so a run repeated
//! is the same run. Nothing here steers (`nova-autopilot` does), and nothing
//! here touches the vessel but as a player can: throttle, stick, stage, warp,
//! save and load.
//!
//! A phase is a `fn(&mut Mission) -> Result<()>` in [`WRITTEN`]. It starts
//! with [`Mission::begin`], which saves the world it begins from, flies with
//! [`Mission::fly`] and [`Mission::coast`], judges where it got to, and ends
//! with [`Mission::held`], what must hold in every phase.

pub mod judge;
pub mod phase;
pub mod proof;
pub mod rules;
pub mod site;

use super::lockstep::{extracted_nodes, Lockstep};
use crate::install::repository;
use crate::scenario::{Job, Report, Scenario};
use anyhow::{bail, Context, Result};
use judge::{Aboard, Account, Burn};
use nova_autopilot::{Autopilot, Body, Command, Doing, Limits, Place, Program, Status, Vec3d, VesselState};
use nova_proto::topics::TopicKind;
use nova_proto::{control as cp, realtime as rp, topics as tp};
use nova_scripted_client::autopilot::{standing_foot, vessel_state, Site};
use nova_scripted_client::client::DT;
use nova_scripted_client::{geometry, ground, ScriptedClient};
use nova_server::catalog::{Catalog, G0};
use nova_server::made_ground;
use nova_server::trajectory::Trajectory;
use nova_server::world::atmosphere_depth;
use nova_sim::kepler;
use nova_sim::orbit::OrbitalElements;
use nova_sim::Ephemeris;
use nova_terrain::Terrain;
use phase::{Found, Phase, Where};
use rules::{Now, Stager};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// How a phase is flown, from a world it can begin in.
type Fly = fn(&mut Mission) -> Result<()>;

/// The phases written so far, in the order they are flown.
const WRITTEN: &[(Phase, Fly)] = &[];

/// The vessel points where it is to burn, and may be left to coast there:
/// the stick asks for less than this share of its authority and it turns
/// slower than this, rad/s, for this long, s. On rails it does not turn, and
/// off them it has [`rules::REAL_TIME_S`] to drift in: at this rate 3°,
/// which it takes back in less.
const STEADY_STICK: f64 = 0.05;
const STEADY_TURN: f64 = 0.005;
const STEADY_S: f64 = 3.0;
/// A burn shorter than this is not held to the rocket equation, s: the tick
/// it begins or ends in counts whole or not at all, and one tick in this is
/// half of what the judge allows.
const JUDGED_S: f64 = 2.0;
/// What touches the ground slower than this over it, m/s, stands: a vessel at
/// rest creeps by a thousandth of it, and one that rolls or slides is faster.
const STANDS_BELOW: f64 = 0.1;
/// Coming off its rails, or out of a load, a vessel is back in the server's
/// physics within a tick or two; this is long past that, s.
const HELD_WITHIN_S: f64 = 20.0;

pub struct Mission<'a> {
    pub report: &'a mut Report,
    flown: Lockstep,
    /// The bodies as the server has them: Nova's planets, their air.
    bodies: Ephemeris,
    grounds: BTreeMap<u32, Arc<Terrain>>,
    catalog: Catalog,
    /// The vessel's foot, measured as it stands. Unknown once anything has
    /// left the vessel, or after a load in flight.
    foot: Option<Vec3d>,
    /// How long each tick was waited for: its UT, and s.
    took: Vec<(f64, f64)>,
    burns: Vec<Burn>,
    /// The one going on.
    burning: Option<Burn>,
    /// What was aboard when the phase began, and how many separations there
    /// had been.
    began: (Aboard, usize),
}

impl<'a> Mission<'a> {
    /// A new server, with nothing in its world yet: [`Mission::to_pad`] or
    /// [`Mission::load`] next.
    pub(super) fn start(report: &'a mut Report, data: &Path) -> Result<Mission<'a>> {
        let flown = Lockstep::on_novas_ground(data, &[])?;
        let catalog = Catalog::from_dirs(None, &[repository().join("data"), extracted_nodes()]);
        let mut bodies = flown.client.bodies.bodies().to_vec();
        nova_server::catalog::with_air(&mut bodies, &catalog);
        let grounds = made_ground::planets(&mut bodies);
        Ok(Mission { report, flown, bodies: Ephemeris::new(bodies), grounds, catalog, foot: None, took: Vec::new(), burns: Vec::new(), burning: None, began: Default::default() })
    }

    pub(super) fn server(&self) -> PathBuf {
        self.flown.server.clone()
    }

    fn client(&mut self) -> &mut ScriptedClient {
        &mut self.flown.client
    }

    /// `craft` on the launch pad of a new game, standing still.
    pub fn to_pad(&mut self, craft: &str) -> Result<()> {
        self.report.step(format!("{craft} to the pad, on Nova's ground"));
        let c = self.client();
        c.new_game()?;
        c.command_ok(cp::command::Op::ReportPartGeometry(geometry::attitude_stock_report()))?;
        c.launch(craft)?;
        until_held(c)?;
        self.stand()
    }

    /// The world of `save`, which `phase` is to begin from. Refused if it
    /// cannot, before anything is flown.
    pub fn load(&mut self, phase: Phase, save: &Path) -> Result<()> {
        load_into(&mut self.flown, save, &phase.save())?;
        self.found()?.fits(phase).map_err(|why| anyhow::anyhow!("{}: {why}", save.display()))?;
        if self.state()?.contact {
            self.stand()?;
        }
        Ok(())
    }

    /// Wait until the vessel stands still, and measure its foot.
    fn stand(&mut self) -> Result<()> {
        let mut last = f64::NAN;
        // Its legs settle in seconds; a minute is a vessel that does not.
        for _ in 0..120 {
            for _ in 0..(0.5 / DT) as usize {
                self.tick(&Command::HANDS_OFF)?;
            }
            let s = self.state()?;
            let radius = s.position.norm();
            if s.contact && (radius - last).abs() < 1e-3 {
                self.foot = Some(standing_foot(&s.body, [s.position.x, s.position.y, s.position.z], s.ground));
                return Ok(());
            }
            last = radius;
        }
        bail!("the vessel does not come to rest within a minute");
    }

    pub fn ut(&self) -> Result<f64> {
        Ok(self.snapshot()?.ut)
    }

    fn snapshot(&self) -> Result<&rp::Snapshot> {
        self.flown.client.last_snapshot.as_ref().context("the server has sent no snapshot")
    }

    fn vessel(&self) -> u32 {
        self.flown.client.active_vessel
    }

    /// The vessel's motion now, on rails or off them, and its body.
    fn motion(&self) -> Result<(&rp::VesselMotion, &nova_sim::Body)> {
        let s = self.snapshot()?;
        let m = s.vessels.iter().find(|m| m.vessel == self.vessel()).with_context(|| format!("at {:.1} s the vessel is gone", s.ut))?;
        let body = self.bodies.bodies().iter().find(|b| b.id.0 == m.body).with_context(|| format!("there is no body {}", m.body))?;
        Ok((m, body))
    }

    /// What the autopilot flies on: in the frame of the body the vessel is
    /// at now, whichever that is.
    fn state(&self) -> Result<VesselState> {
        let (m, body) = self.motion()?;
        let s = self.snapshot()?;
        let turning = Body::of(body);
        let at = m.position.as_ref().map(|p| Vec3d::new(p.x, p.y, p.z)).context("a vessel with no place")?;
        let place = Place::under(&turning, at, s.ut);
        let site = Site {
            body: turning,
            // It is controlled from its root part.
            control: [0.0, 0.0, 0.0, 1.0],
            foot: self.foot.unwrap_or(Vec3d::ZERO),
            ground: self.ground(body, place),
        };
        vessel_state(s, m.vessel, &site).context("the vessel is on rails: the server's physics does not hold it")
    }

    /// The top of what is under `place`, m above the body's radius: the
    /// launch pad's, else the ground's or the sea's.
    fn ground(&self, body: &nova_sim::Body, place: Place) -> f64 {
        let dir = ground::up(place.latitude, place.longitude);
        let land = self.grounds.get(&body.id.0).map_or(0.0, |t| made_ground::surface_height(t, dir));
        ground::pad_top(body, &self.flown.client.sites, dir).map_or(land, |pad| pad.max(land))
    }

    /// The body the vessel is at, and its orbit of it.
    pub fn orbit(&self) -> Result<(u32, OrbitalElements)> {
        let (s, body) = (self.state()?, self.motion()?.1);
        let (r, v) = (s.mass_position(), s.mass_velocity());
        let orbit = kepler::from_state(body.mu, [r.x, r.y, r.z], [v.x, v.y, v.z], s.ut).context("the vessel is on no orbit")?;
        Ok((body.id.0, orbit))
    }

    fn in_air(&self) -> Result<bool> {
        let (m, body) = self.motion()?;
        let p = m.position.as_ref().context("a vessel with no place")?;
        Ok(Vec3d::new(p.x, p.y, p.z).norm() < body.radius + atmosphere_depth(body))
    }

    /// One tick with `command` in force, timed.
    fn tick(&mut self, command: &Command) -> Result<()> {
        let before = self.state().ok();
        let separations = self.flown.client.separations.len();
        let c = self.client();
        c.input = [command.pitch, command.yaw, command.roll, command.x, command.y, command.z];
        c.throttle = command.throttle;
        let started = Instant::now();
        c.step()?;
        let took = started.elapsed().as_secs_f64();
        if self.flown.client.separations.len() != separations {
            self.foot = None;
        }
        self.took.push((self.ut()?, took));
        let after = self.state().ok();
        self.follow_burn(before, after, command.throttle, self.flown.client.separations.len() == separations)
    }

    /// Add a tick to the burn that is going on, or end it.
    fn follow_burn(&mut self, before: Option<VesselState>, after: Option<VesselState>, throttle: f64, same: bool) -> Result<()> {
        let exhaust = self.exhaust_velocity();
        let burning = match (before, after, exhaust) {
            (Some(a), Some(b), Some(exhaust)) if throttle > 0.0 && same && !a.contact && !b.contact && a.body == b.body && !self.in_air()? => Some((a, b, exhaust)),
            _ => None,
        };
        // Another engine, or another mixture of them: another burn.
        if self.burning.is_some_and(|b| burning.is_none_or(|(_, _, e)| (e - b.exhaust_velocity).abs() > 1e-6 * e)) {
            self.burns.extend(self.burning.take());
        }
        if let Some((a, b, exhaust_velocity)) = burning {
            let (from, to) = (a.mass_position(), b.mass_position());
            let fell = (a.body.gravity(from) + b.body.gravity(to)) * ((b.ut - a.ut) / 2.0);
            let change = (b.mass_velocity() - a.mass_velocity() - fell).norm();
            let burn = self.burning.get_or_insert(Burn { from: a.ut, before: a.mass, exhaust_velocity, ..Burn::default() });
            burn.to = b.ut;
            burn.after = b.mass;
            burn.change += change;
        }
        Ok(())
    }

    /// The exhaust velocity of the engines that push now, together; `None`
    /// with none.
    fn exhaust_velocity(&self) -> Option<f64> {
        let c = &self.flown.client;
        let (mut push, mut flow) = (0.0, 0.0);
        for p in &c.active()?.parts {
            let thrust = c.outputs.get(&p.id).map_or(0.0, |o| o.thrust);
            if let Some(engine) = self.catalog.part(&p.name).and_then(|d| d.engine.as_ref()).filter(|_| thrust > 0.0) {
                push += thrust;
                flow += thrust / (engine.isp * G0);
            }
        }
        (flow > 0.0).then(|| push / flow)
    }

    /// Fly `programs` to their end. Whenever a stage has run dry the next one
    /// that gives thrust is fired, and none is before then but when a burn is
    /// to begin on a stage nearly dry ([`rules::stage_first`]): that is
    /// looked at once for each maneuver or braking, as it begins to wait. A
    /// long wait is warped through once the vessel points where it should.
    pub fn fly(&mut self, programs: Vec<Program>, limits: Limits) -> Result<Status> {
        self.fly_until(programs, limits, |_| false)
    }

    /// The same, up to the first state `there` is true of if that is sooner:
    /// hands off from then on.
    pub fn fly_until(&mut self, programs: Vec<Program>, limits: Limits, there: impl Fn(&VesselState) -> bool) -> Result<Status> {
        let mut autopilot = Autopilot::new(programs.clone(), limits);
        let mut stager = Stager::default();
        let (started, home) = (self.ut()?, self.state()?.body);
        let (mut said, mut looked, mut steady) = (0.0, None, 0.0);
        loop {
            let state = self.state()?;
            if state.body != home {
                bail!("at {:.1} s the vessel came to {} while it was being flown at another body: end the flight before, and coast there", state.ut, self.motion()?.1.name);
            }
            let running = programs.get(autopilot.status().program);
            if self.foot.is_none() && matches!(running, Some(Program::Climb { .. } | Program::Translate { .. } | Program::Descend { .. } | Program::Brake { .. })) {
                bail!("{running:?} is flown by the height of the vessel's foot, which is not known: it was not measured standing, or something has left the vessel since");
            }
            let command = autopilot.step(&state, DT);
            let status = *autopilot.status();
            if state.ut - started >= said {
                self.report.step(format!("  {:6.1} s {:?}: {:.1} km up, climbing {:.0} m/s, sideways {:.0} m/s, lean {:.1} degrees, {:.0} kg", state.ut - started, status.doing, status.height / 1e3, status.climbing, status.sideways, status.lean.to_degrees(), state.mass));
                said = state.ut - started + 20.0;
            }
            if let Some(fault) = status.fault {
                bail!("at {:.1} s the autopilot is in trouble, {fault:?}: {status:?}", state.ut);
            }
            if status.finished || there(&state) {
                self.tick(&Command::HANDS_OFF)?;
                return Ok(status);
            }
            let mut dry = status.spent;
            let mut wait = None;
            if let Doing::Waiting { burn_at } = status.doing {
                let program = &programs[status.program];
                dry |= state.thrust == Vec3d::ZERO;
                if looked != Some(status.program) {
                    looked = Some(status.program);
                    dry |= self.nearly_dry_for(program, &state)?;
                }
                let stick = [command.pitch, command.yaw, command.roll].into_iter().fold(0.0, |m: f64, x| m.max(x.abs()));
                steady = if stick < STEADY_STICK && state.angular_velocity.norm() < STEADY_TURN { steady + DT } else { 0.0 };
                // A braking's moment moves with the ground beneath: go half
                // the way there, and look again.
                let to = if matches!(program, Program::Brake { .. }) { state.ut + (burn_at - state.ut) / 2.0 } else { burn_at };
                wait = Some(to).filter(|to| steady >= STEADY_S && to - state.ut > 2.0 * rules::REAL_TIME_S);
            }
            match stager.step(state.ut, dry) {
                Now::Nothing => {}
                Now::Stage => self.stage()?,
                Now::NothingLit => bail!("at {:.1} s nothing burns, {} s after the vessel staged: {status:?}", state.ut, rules::LIGHTS_WITHIN_S),
            }
            match wait {
                Some(to) if !dry => {
                    self.coast(to)?;
                    steady = 0.0;
                }
                _ => self.tick(&command)?,
            }
        }
    }

    /// Whether to stage before `program` burns, by the server's own figures
    /// of what the stages have left.
    fn nearly_dry_for(&self, program: &Program, state: &VesselState) -> Result<bool> {
        let needed = match program {
            Program::Execute { maneuver: m, .. } => Vec3d::new(m.prograde, m.normal, m.radial).norm(),
            // It takes at least the speed it has.
            Program::Brake { .. } => state.ground_velocity().norm(),
            _ => return Ok(false),
        };
        let staging = self.staging()?;
        let left = staging.burning.as_ref().map(|b| b.delta_v);
        let first = rules::stage_first(left, needed, rules::stages_to_fire(&thrusts(&staging)).is_some());
        if first {
            self.report.step(format!("  the stage that burns has {:.0} m/s left, of {needed:.0} m/s to come: the next one first", left.unwrap_or(0.0)));
        }
        Ok(first)
    }

    fn staging(&self) -> Result<tp::VesselStaging> {
        let vessel = self.vessel();
        let mut probe = self.flown.probe()?;
        probe.subscribe(TopicKind::VesselStaging, vessel)?;
        probe.sync()?;
        let staging = probe.staging.remove(&vessel).context("the server says nothing of the vessel's stages")?;
        if !staging.preview_problem.is_empty() {
            bail!("the server cannot say what the stages give: {}", staging.preview_problem);
        }
        Ok(staging)
    }

    /// Fire the next stage that gives thrust, and those before it.
    pub fn stage(&mut self) -> Result<()> {
        let ut = self.ut()?;
        let staging = self.staging()?;
        let Some(count) = rules::stages_to_fire(&thrusts(&staging)) else {
            bail!("at {ut:.1} s there is no thrust, and none of the {} stages left gives any", staging.stages.len());
        };
        for _ in 0..count {
            self.client().stage()?;
        }
        self.report.step(format!("  {count} stage(s) fired at {ut:.2} s, {} left", staging.stages.len() - count));
        Ok(())
    }

    /// Hands off to 10 s before `until`, at whatever warp gets there: at real
    /// time while it flies in the air, which rails would leave out, and from
    /// the end on, in the server's physics. The vessel may be at another body then.
    pub fn coast(&mut self, until: f64) -> Result<()> {
        let from = self.ut()?;
        if until < from {
            bail!("the coast is to end at {until:.1} s, and it is {from:.1} s already");
        }
        self.tick(&Command::HANDS_OFF)?;
        let s = self.state()?;
        let standing = s.contact && s.ground_velocity().norm() < STANDS_BELOW;
        let (mut fastest, mut rate) = (1.0f64, 1.0);
        loop {
            let left = until - rules::REAL_TIME_S - self.ut()?;
            if left < DT / 2.0 {
                break;
            }
            let wanted = if !standing && self.in_air()? { 1.0 } else { rules::rate(left, DT) };
            if wanted != rate {
                self.client().set_warp(wanted)?;
                (rate, fastest) = (wanted, fastest.max(wanted));
            }
            self.tick(&Command::HANDS_OFF)?;
        }
        if rate != 1.0 {
            self.client().set_warp(1.0)?;
        }
        let back = self.ut()?;
        while self.state().is_err() || self.snapshot()?.warp_rate != 1.0 {
            self.motion()?;
            if self.ut()? > back + HELD_WITHIN_S {
                bail!("the vessel is not back in the server's physics {HELD_WITHIN_S} s after a warp");
            }
            self.tick(&Command::HANDS_OFF)?;
        }
        self.report.step(format!("  coasted from {from:.1} to {:.1} s, at up to {fastest}x, near {}", self.ut()?, self.motion()?.1.name));
        Ok(())
    }

    /// Begin `phase`: refused if the vessel is not where it begins, else the
    /// world is saved as `mission-<phase>`, a copy left in the run's
    /// directory, and the save judged by loading it again.
    pub fn begin(&mut self, phase: Phase) -> Result<()> {
        self.found()?.fits(phase).map_err(anyhow::Error::msg)?;
        self.report.step(format!("--- the {}", phase.name()));
        self.save_and_reload(&phase.save())?;
        self.began = (self.aboard()?, self.flown.client.separations.len());
        self.took.clear();
        self.burns.clear();
        self.burning = None;
        Ok(())
    }

    /// Judge what must hold in every phase, since it began: the propellant of
    /// each burn, the vessel whole, no tick a stall. (Where it got to is the
    /// phase's own to judge; its save was judged as it began.)
    pub fn held(&mut self) -> Result<()> {
        self.burns.extend(self.burning.take());
        for burn in self.burns.iter().filter(|b| b.to - b.from >= JUDGED_S) {
            let (ok, what) = judge::propellant(burn);
            self.report.judge(ok, what);
        }
        let staged: BTreeSet<u32> = self.flown.client.separations[self.began.1..]
            .iter()
            .filter(|s| s.reason() == cp::SeparationReason::Staged)
            .flat_map(|s| s.result.iter().filter(|v| v.vessel != s.vessel).flat_map(|v| v.parts.iter().copied()))
            .collect();
        let (ok, what) = judge::whole(&self.began.0, &staged, &self.aboard()?);
        self.report.judge(ok, what);
        let (ok, what) = judge::ticks(&self.took);
        self.report.judge(ok, what);
        Ok(())
    }

    /// Save the world as `name`, load it in another server, and judge that it
    /// is the same. This one flies on, so that a flight is one journal.
    pub fn save_and_reload(&mut self, name: &str) -> Result<()> {
        // What is saved is the world with nobody at the controls, as a load
        // leaves it.
        self.tick(&Command::HANDS_OFF)?;
        self.client().command_ok(cp::command::Op::SaveAs(cp::SaveAs { name: name.into() }))?;
        let save = self.report.dir.join(format!("{name}.nvs"));
        std::fs::copy(self.flown.saves().join(format!("{name}.nvs")), &save).with_context(|| format!("keeping {}", save.display()))?;
        let aside = self.report.dir.join("reload");
        let loaded = {
            let mut other = Lockstep::on_novas_ground(&aside, &["--journal", "off"])?;
            load_into(&mut other, &save, name)?;
            // The same questions, of the other server.
            std::mem::swap(&mut self.flown, &mut other);
            let loaded = self.account();
            std::mem::swap(&mut self.flown, &mut other);
            loaded.context("the world loaded again")?
        };
        std::fs::remove_dir_all(&aside)?;
        // The load took a tick or two to be flown: the same ones here.
        while self.ut()? < loaded.ut - DT / 2.0 {
            self.tick(&Command::HANDS_OFF)?;
        }
        let (ok, what) = judge::reloaded(&self.account()?, &loaded);
        self.report.judge(ok, format!("{name}: {what}"));
        Ok(())
    }

    fn account(&self) -> Result<Account> {
        let aboard = self.aboard()?;
        let s = self.state()?;
        let body = self.motion()?.1.id.0;
        let orbit = if s.contact { None } else { Some(self.orbit()?.1) };
        Ok(Account { ut: s.ut, vessel: self.vessel(), aboard, mass: s.mass, body, position: s.mass_position(), orbit })
    }

    /// What the vessel is made of, and the pilots in it.
    fn aboard(&self) -> Result<Aboard> {
        let vessel = self.vessel();
        let mut probe = self.flown.probe()?;
        probe.subscribe(TopicKind::VesselCrew, vessel)?;
        probe.sync()?;
        let crew = probe.crew.get(&vessel).map_or(&[][..], |c| &c.parts);
        let pilots = crew.iter().flat_map(|p| &p.seats).filter_map(|s| s.kerbal.as_ref()).filter(|k| k.r#trait == "Pilot").map(|k| k.name.clone()).collect();
        let parts = self.flown.client.active().context("no vessel is flown")?.parts.iter().map(|p| p.id).collect();
        Ok(Aboard { parts, pilots })
    }

    /// Where the vessel is and where that takes it, on the server's own
    /// trajectories.
    fn found(&self) -> Result<Found> {
        let (state, body) = (self.state()?, self.motion()?.1);
        let vessel = self.flown.client.active().context("no vessel is flown")?;
        let is = if state.contact { Where::Standing } else { flying(&self.bodies, body, state.mass_position(), state.mass_velocity(), state.ut)? };
        Ok(Found { vessel: self.flown.vessel_name(vessel.id)?, body: body.name.clone(), is })
    }
}

/// Where a vessel at `r` and `v` about `body` is going, m and m/s.
fn flying(bodies: &Ephemeris, body: &nova_sim::Body, r: Vec3d, v: Vec3d, ut: f64) -> Result<Where> {
    let named = |name: &str| bodies.bodies().iter().find(|b| b.name == name).with_context(|| format!("there is no {name}"));
    let (kerbin, mun) = (named("Kerbin")?, named("Mun")?);
    let orbit = kepler::from_state(body.mu, [r.x, r.y, r.z], [v.x, v.y, v.z], ut).context("the vessel is on no orbit")?;
    let mut path = Trajectory::new(bodies, nova_server::world::Orbit { body: body.id.0, elements: orbit }, ut);
    path.extend(bodies, ut);
    let falls_to_mun = body.id == mun.id && !kepler::closed(&orbit) && r.dot(v) < 0.0;
    let air = kerbin.radius + atmosphere_depth(kerbin);
    Ok(Where::Flying {
        periapsis: kepler::periapsis(&orbit) - body.radius,
        apoapsis: kepler::apoapsis(&orbit) - body.radius,
        meets_mun: falls_to_mun || path.patches.iter().skip(1).any(|p| p.orbit.body == mun.id.0),
        meets_air: path.patches.iter().any(|p| p.orbit.body == kerbin.id.0 && kepler::periapsis(&p.orbit.elements) < air),
    })
}

fn thrusts(staging: &tp::VesselStaging) -> Vec<f64> {
    staging.stages.iter().map(|s| s.preview.as_ref().map_or(0.0, |p| p.thrust)).collect()
}

/// Let the clock run until the server's physics holds the vessel flown.
fn until_held(c: &mut ScriptedClient) -> Result<()> {
    c.run_until(HELD_WITHIN_S, |c| c.active_vessel != 0 && c.last_snapshot.as_ref().and_then(|s| s.response.as_ref()).is_some_and(|r| r.vessel == c.active_vessel))
        .context("waiting for the server's physics to hold the vessel")
}

/// Load `save` as `name` into a server that has flown nothing yet.
fn load_into(server: &mut Lockstep, save: &Path, name: &str) -> Result<()> {
    let to = server.saves();
    std::fs::create_dir_all(&to)?;
    std::fs::copy(save, to.join(format!("{name}.nvs"))).with_context(|| format!("reading {}", save.display()))?;
    let c = &mut server.client;
    c.command_ok(cp::command::Op::ReportPartGeometry(geometry::attitude_stock_report()))?;
    c.command_ok(cp::command::Op::LoadGame(cp::LoadGame { name: name.into() })).with_context(|| format!("loading {}", save.display()))?;
    until_held(c)
}

/// The phases to fly from `from` on, or why there are none.
fn written(from: Phase, all: &[(Phase, Fly)]) -> Result<Vec<(Phase, Fly)>, String> {
    let rest: Vec<(Phase, Fly)> = all.iter().copied().filter(|(p, _)| *p >= from).collect();
    if rest.first().is_some_and(|(p, _)| *p == from) {
        return Ok(rest);
    }
    let names: Vec<&str> = all.iter().map(|(p, _)| p.name()).collect();
    Err(format!("the {} is not written yet: {}", from.name(), if names.is_empty() { "no phase of the mission is".to_string() } else { format!("only the {} can be flown", names.join(", the ")) }))
}

/// Fly the mission on from `save`, which `from` begins with, through every
/// phase there is. Whether everything held.
pub fn fly_from(from: Phase, save: &Path) -> Result<bool> {
    let phases = written(from, WRITTEN).map_err(anyhow::Error::msg)?;
    static FROM_A_SAVE: Scenario = Scenario { name: "mission/from-a-save", about: "the mission flown on from a phase's save", ..Scenario::mission(|_| bail!("it needs a save: `ksp-harness mission`")) };
    let job = Job { scenario: &FROM_A_SAVE, repeat: 1, dir: crate::runner::results_dir()?.join(FROM_A_SAVE.name) };
    let finished = super::alone(&job, |report, data, server| {
        let mut mission = Mission::start(report, data)?;
        *server = Some(mission.server());
        mission.load(from, save)?;
        phases.iter().try_for_each(|(_, fly)| fly(&mut mission))
    });
    Ok(crate::scenario::summarise(&[job], &[finished]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn begins(body: &str, r: Vec3d, v: Vec3d) -> &'static [Phase] {
        let bodies = Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let at = bodies.bodies().iter().find(|b| b.name == body).unwrap();
        Found { vessel: "It".into(), body: body.into(), is: flying(&bodies, at, r, v, 0.0).unwrap() }.begins()
    }

    /// From low orbit to the Mun's distance: which way it leaves decides
    /// whether the Mun is there, and that alone tells the transfer from the
    /// capture.
    #[test]
    fn only_a_path_that_meets_the_mun_begins_the_capture() {
        let bodies = Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let get = |name: &str| bodies.bodies().iter().find(|b| b.name == name).unwrap().clone();
        let (mu, far) = (get("Kerbin").mu, get("Mun").orbit.unwrap().semi_major_axis);
        let low = 700e3;
        let speed = (mu * (2.0 / low - 2.0 / (low + far))).sqrt();
        let ways = (0..36).map(|i| {
            let (s, c) = (f64::from(i) * std::f64::consts::TAU / 36.0).sin_cos();
            begins("Kerbin", Vec3d::new(c, s, 0.0) * low, Vec3d::new(-s, c, 0.0) * speed)
        });
        let ways: Vec<_> = ways.collect();
        assert!(ways.contains(&&[Phase::Capture][..]) && ways.contains(&&[Phase::Transfer][..]), "{ways:?}");
        let round = (mu / low).sqrt();
        assert_eq!(begins("Kerbin", Vec3d::new(low, 0.0, 0.0), Vec3d::new(0.0, round, 0.0)), [Phase::Transfer]);
    }

    #[test]
    fn at_the_mun_it_is_captured_coming_and_goes_home_leaving() {
        let bodies = Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        let mun = bodies.bodies().iter().find(|b| b.name == "Mun").unwrap();
        let low = mun.radius + 20e3;
        assert_eq!(begins("Mun", Vec3d::new(low, 0.0, 0.0), Vec3d::new(0.0, (mun.mu / low).sqrt(), 0.0)), [Phase::Landing]);
        // Near its edge, against the Mun's own way round Kerbin and as fast,
        // it stops over Kerbin and falls.
        let (at, way) = nova_server::trajectory::body_state(&bodies, mun, 0.0);
        let (at, way) = (Vec3d::new(at[0], at[1], at[2]).normalize(), Vec3d::new(way[0], way[1], way[2]));
        let edge = way.normalize() * (-0.9 * mun.soi_radius) + at * 10e3;
        assert_eq!(begins("Mun", edge, way * -1.0), [Phase::Home]);
        assert_eq!(begins("Mun", edge, way), [Phase::Capture]);
    }

    #[test]
    fn a_phase_nobody_has_written_is_refused_plainly() {
        let fly: Fly = |_| Ok(());
        let some = [(Phase::Ascent, fly), (Phase::Transfer, fly)];
        let flown = |from| written(from, &some).map(|all| all.into_iter().map(|(p, _)| p).collect::<Vec<_>>());
        assert_eq!(flown(Phase::Ascent).unwrap(), [Phase::Ascent, Phase::Transfer]);
        assert_eq!(flown(Phase::Transfer).unwrap(), [Phase::Transfer]);
        let why = flown(Phase::Landing).unwrap_err();
        assert!(why.contains("the landing is not written yet") && why.contains("the ascent, the transfer"), "{why}");
        assert!(written(Phase::Ascent, &[]).unwrap_err().contains("the ascent is not written yet"));
    }
}
