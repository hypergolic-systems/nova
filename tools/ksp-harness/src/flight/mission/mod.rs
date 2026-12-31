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

pub mod approach;
pub mod ascent;
pub mod foot;
pub mod home;
pub mod judge;
pub mod landing;
pub mod orbit;
pub mod phase;
pub mod proof;
pub mod rules;
pub mod site;
pub mod turn;

use super::lockstep::{extracted_nodes, Lockstep};
use super::{Link, Replayed};
use crate::install::repository;
use crate::scenario::{Job, Report, Scenario};
use anyhow::{bail, Context, Result};
use judge::{Aboard, Account, Burn, Charge};
use nova_autopilot::{Autopilot, Body, Command, Doing, Limits, Place, Program, Status, Vec3d, VesselState};
use nova_proto::topics::TopicKind;
use nova_proto::{control as cp, realtime as rp, topics as tp};
use nova_scripted_client::autopilot::{standing_foot, vessel_state, Site};
use nova_scripted_client::client::DT;
use nova_scripted_client::topics::TopicProbe;
use nova_scripted_client::{geometry, ground, ScriptedClient};
use nova_server::catalog::{Catalog, G0};
use nova_server::journal::{pj, read_journal, recorded_config, Replay};
use nova_server::made_ground;
use nova_server::world::atmosphere_depth;
use nova_sim::kepler;
use nova_sim::orbit::OrbitalElements;
use nova_sim::Ephemeris;
use nova_terrain::Terrain;
use phase::{flying, Found, Phase, Where};
use rules::{Lit, Now, Stager};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// How a phase is flown, from a world it can begin in.
type Fly = fn(&mut Mission) -> Result<()>;

/// Every phase, in the order they are flown.
const WRITTEN: &[(Phase, Fly)] = &[(Phase::Ascent, ascent::ascent), (Phase::Transfer, orbit::transfer), (Phase::Capture, orbit::capture), (Phase::Landing, landing::landing), (Phase::Stay, landing::stay), (Phase::Return, home::back), (Phase::Home, home::home)];

/// Which tick after a state's the command that answers it is for, for a
/// player's KSP on the same machine as its server; it acts in the step that
/// ends in that tick, so [`LATE`] - 1 ticks after the state. KSP tags its
/// input for `ceil(now + lead) + 1` (specs/architecture.md §5.11), the lead
/// being a frame and how late its packets are, here next to nothing: the
/// third tick after the newest snapshot. The scripted client on the wall
/// clock, which tags by the same rule, does so at 50 and at 60 frames a
/// second alike.
const LATE: usize = 3;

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
/// What has settled on its legs moves less than this up or down in half a
/// second, m: 2 mm/s, a fiftieth of [`STANDS_BELOW`], so that its foot is
/// measured within about this of where it will be.
const STILL_M: f64 = 1e-3;
/// What touches the ground slower than this over it, m/s, stands: a vessel at
/// rest creeps by a thousandth of it, and one that rolls or slides is faster.
const STANDS_BELOW: f64 = 0.1;
/// Out of a launch or a load a vessel is in the server's physics within a
/// tick or two; this is long past that, s.
const HELD_WITHIN_S: f64 = 20.0;

pub struct Mission<'a> {
    pub report: &'a mut Report,
    flown: Lockstep,
    /// The bodies as the server has them: Nova's planets, their air.
    bodies: Ephemeris,
    grounds: BTreeMap<u32, Arc<Terrain>>,
    catalog: Catalog,
    /// The vessel's foot, measured as it stands. Once anything has left the
    /// vessel, or after a load in flight, it is what its parts' shapes make
    /// it, when it is next flown by its height.
    foot: Option<Vec3d>,
    /// Commands given and not in force yet, oldest first: [`LATE`] less one.
    given: VecDeque<Command>,
    /// How long each tick was waited for: its UT, and s, with the player's
    /// commands given after it (a stage, a warp, the legs). The server does
    /// what those ask before it answers, a split's aerodynamics among it, and
    /// its clock stands meanwhile. What only the harness asks (a save, a
    /// topic) is not counted.
    took: Vec<(f64, f64)>,
    burns: Vec<Burn>,
    /// The one going on.
    burning: Option<Burn>,
    /// The batteries and the Sun as the phase began and ended and as its
    /// coasts passed, and what boiled off in those, kg.
    charge: Vec<Charge>,
    boiled: f64,
    /// The warp the server ran at in the tick a coast last came to another
    /// body.
    crossed: f64,
    /// How long engines pushed in no burn that can be judged, s.
    unjudged: f64,
    /// The phase begun last; until one is, the first.
    phase: Phase,
    /// What was aboard when the phase began, and how many separations there
    /// had been.
    began: (Aboard, usize),
}

impl<'a> Mission<'a> {
    /// A new server, with nothing in its world yet: [`Mission::to_pad`] or
    /// [`Mission::load`] next.
    pub(super) fn start(report: &'a mut Report, data: &Path) -> Result<Mission<'a>> {
        let flown = Lockstep::on_novas_ground(data, &[])?;
        let mut catalog = Catalog::from_dirs(None, &[repository().join("data"), extracted_nodes()]);
        // The parts' shapes, as the server is told of them: by the client as
        // it connects, and then by this.
        for told in [geometry::geometry_report(), geometry::stock_parts_report()] {
            catalog.take_geometry(&told).map_err(|e| anyhow::anyhow!("the parts' shapes: {e}"))?;
        }
        let mut bodies = flown.client.bodies.bodies().to_vec();
        nova_server::catalog::with_air(&mut bodies, &catalog);
        let grounds = made_ground::planets(&mut bodies);
        Ok(Mission { report, flown, bodies: Ephemeris::new(bodies), grounds, catalog, foot: None, given: vec![Command::HANDS_OFF; LATE - 1].into(), took: Vec::new(), burns: Vec::new(), burning: None, charge: Vec::new(), boiled: 0.0, crossed: 0.0, unjudged: 0.0, phase: Phase::Ascent, began: Default::default() })
    }

    pub(super) fn server(&self) -> PathBuf {
        self.flown.server.clone()
    }

    fn client(&mut self) -> &mut ScriptedClient {
        &mut self.flown.client
    }

    /// `craft` on the launch pad of a new game, standing still.
    pub fn to_pad(&mut self, craft: &str) -> Result<()> {
        self.to_pad_with(craft, vec![])
    }

    /// The same with `crew` in its seats; none named, whom the server puts
    /// there.
    fn to_pad_with(&mut self, craft: &str, crew: Vec<cp::LaunchSeatPick>) -> Result<()> {
        self.report.step(format!("{craft} to the pad, on Nova's ground"));
        let c = self.client();
        c.new_game()?;
        c.command_ok(cp::command::Op::ReportPartGeometry(geometry::stock_parts_report()))?;
        c.command_ok(cp::command::Op::Launch(cp::Launch { craft: craft.into(), site: "LaunchPad".into(), crew }))?;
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
            if s.contact && (radius - last).abs() < STILL_M {
                self.foot = Some(standing_foot(&s.body, [s.position.x, s.position.y, s.position.z], s.ground));
                return Ok(());
            }
            last = radius;
        }
        bail!("the vessel does not come to rest within a minute");
    }

    /// The foot by the shapes of the parts the vessel has now, its legs as
    /// the server says they were last asked to be.
    fn shaped_foot(&self) -> Result<Vec3d> {
        let out = self.legs()?.into_iter().filter(|l| l.extended).map(|l| l.part).collect();
        let parts = &self.flown.client.active().context("no vessel is flown")?.parts;
        Ok(Vec3d::new(0.0, 0.0, foot::lowest(&self.catalog, parts, &out)?))
    }

    /// The vessel's landing legs, by the server's account.
    fn legs(&self) -> Result<Vec<tp::Leg>> {
        let vessel = self.vessel();
        let mut probe = self.flown.probe()?;
        probe.subscribe(TopicKind::VesselLegs, vessel)?;
        probe.sync()?;
        Ok(probe.legs.remove(&vessel).map_or(vec![], |l| l.legs))
    }

    /// Ask for the legs out. They take seconds, and it flies on meanwhile.
    fn legs_out(&mut self) -> Result<()> {
        self.set_legs(true)
    }

    fn set_legs(&mut self, extended: bool) -> Result<()> {
        let vessel = self.vessel();
        self.timed(|c| c.command_ok(cp::command::Op::SetLegs(cp::SetLegs { vessel, extended })))?;
        self.foot = None;
        Ok(())
    }

    /// Hands off for `seconds` at real time.
    fn wait(&mut self, seconds: f64) -> Result<()> {
        (0..(seconds / DT).round() as usize).try_for_each(|_| self.tick(&Command::HANDS_OFF))
    }

    /// The server's physics between two UTs, every vessel's, from a replay
    /// of the flight so far.
    fn replayed(&mut self, from: f64, to: f64) -> Result<Replayed> {
        self.report.step("  the journal replayed: every step of the server's physics");
        let (data, server) = self.flown.files()?;
        super::replayed(&server, &data, &self.report.dir.join("replay"), None, Some((from, to)))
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
        let depth = atmosphere_depth(body);
        // Where there is none, ground may lie below the body's radius.
        Ok(depth > 0.0 && Vec3d::new(p.x, p.y, p.z).norm() < body.radius + depth)
    }

    /// Hands off, and the ticks until that is in force.
    fn hands_off(&mut self) -> Result<()> {
        (0..LATE).try_for_each(|_| self.tick(&Command::HANDS_OFF))
    }

    /// Give `command`, for the [`LATE`]th tick from here, and run one tick with
    /// the one that is due, timed.
    fn tick(&mut self, command: &Command) -> Result<()> {
        self.given.push_back(*command);
        let command = self.given.pop_front().unwrap_or(Command::HANDS_OFF);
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
        let ut = self.ut()?;
        count(&mut self.took, ut, took);
        let after = self.state().ok();
        self.follow_burn(before, after, command.throttle, self.flown.client.separations.len() == separations)
    }

    /// Give a player's `command`, its time counted into the tick it comes
    /// after, where a run of the journal counts it too ([`Mission::again`]).
    /// How long it took, s.
    fn timed<T>(&mut self, command: impl FnOnce(&mut ScriptedClient) -> Result<T>) -> Result<f64> {
        let ut = self.ut()?;
        let started = Instant::now();
        command(self.client())?;
        let s = started.elapsed().as_secs_f64();
        count(&mut self.took, ut, s);
        Ok(s)
    }

    fn warp(&mut self, rate: f64) -> Result<()> {
        self.timed(|c| c.set_warp(rate)).map(drop)
    }

    /// Fire the next stage, whatever it is. The foot of what it drops is not
    /// the vessel's any more.
    fn fire(&mut self) -> Result<()> {
        let (ut, separations) = (self.ut()?, self.flown.client.separations.len());
        let s = self.timed(|c| c.stage())?;
        if self.flown.client.separations.len() != separations {
            self.foot = None;
        }
        self.report.step(format!("  a stage fired at {ut:.2} s, answered in {:.1} ms", s * 1e3));
        Ok(())
    }

    /// Add a tick to the burn that is going on, or end it.
    fn follow_burn(&mut self, before: Option<VesselState>, after: Option<VesselState>, throttle: f64, same: bool) -> Result<()> {
        let exhaust = self.exhaust_velocity();
        let burning = match (before, after, exhaust) {
            (Some(a), Some(b), Some(exhaust)) if throttle > 0.0 && same && !a.contact && !b.contact && a.body == b.body && !self.in_air()? => Some((a, b, exhaust)),
            _ => None,
        };
        if burning.is_none() && throttle > 0.0 && exhaust.is_some() {
            self.unjudged += DT;
        }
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

    /// The exhaust velocity of the engines lit, together at full throttle, by
    /// their ratings: what a burn is planned with.
    fn rated_exhaust_velocity(&self) -> Result<f64> {
        let c = &self.flown.client;
        let lit = |id: u32| c.outputs.get(&id).is_some_and(|o| matches!(o.engine_state(), cp::EngineState::Idle | cp::EngineState::Burning));
        let (mut push, mut flow) = (0.0, 0.0);
        for p in c.active().context("no vessel is flown")?.parts.iter().filter(|p| lit(p.id)) {
            let engine = self.catalog.part(&p.name).and_then(|d| d.engine.as_ref()).with_context(|| format!("{} burns, and is no engine", p.name))?;
            push += engine.max_thrust;
            flow += engine.max_thrust / (engine.isp * G0);
        }
        if flow > 0.0 { Ok(push / flow) } else { bail!("no engine is lit") }
    }

    /// Fly `programs` to their end. Whenever a stage has run dry the next one
    /// that gives thrust is fired, and none is before then but when a burn is
    /// to begin on a stage nearly dry ([`rules::stage_first`]): that is
    /// looked at once for each maneuver or braking, as it waits with an
    /// engine lit. A stage that gives no thrust and is not dry
    /// ([`rules::unburnt`]) ends the flight. A long wait is warped through
    /// once the vessel points where it should.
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
            let running = programs.get(autopilot.status().program);
            if self.foot.is_none() && matches!(running, Some(Program::Climb { .. } | Program::Translate { .. } | Program::Descend { .. } | Program::Brake { .. })) {
                self.foot = Some(self.shaped_foot()?);
            }
            let state = self.state()?;
            if state.body != home {
                bail!("at {:.1} s the vessel came to {} while it was being flown at another body: end the flight before, and coast there", state.ut, self.motion()?.1.name);
            }
            let command = autopilot.step(&state, (LATE - 1) as f64 * DT);
            let status = *autopilot.status();
            if state.ut - started >= said {
                self.report.step(format!("  {:6.1} s {:?}: {:.1} km up, climbing {:.0} m/s, sideways {:.0} m/s, lean {:.1} degrees, {:.0} kg", state.ut - started, status.doing, status.height / 1e3, status.climbing, status.sideways, status.lean.to_degrees(), state.mass));
                said = state.ut - started + 20.0;
            }
            if let Some(fault) = status.fault {
                bail!("at {:.1} s the autopilot is in trouble, {fault:?}: {status:?}", state.ut);
            }
            if status.finished || there(&state) {
                self.hands_off()?;
                return Ok(status);
            }
            let thrust = state.thrust != Vec3d::ZERO;
            let mut dry = status.spent && !thrust;
            let mut early = None;
            let mut wait = None;
            if let Doing::Waiting { burn_at } = status.doing {
                let program = &programs[status.program];
                dry = !thrust;
                if thrust && looked != Some(status.program) {
                    looked = Some(status.program);
                    early = self.nearly_dry_for(program, &state)?;
                }
                let stick = [command.pitch, command.yaw, command.roll].into_iter().fold(0.0, |m: f64, x| m.max(x.abs()));
                steady = if stick < STEADY_STICK && state.angular_velocity.norm() < STEADY_TURN { steady + DT } else { 0.0 };
                // A braking's moment moves with the ground beneath: go half
                // the way there, and look again.
                let to = if matches!(program, Program::Brake { .. }) { state.ut + (burn_at - state.ut) / 2.0 } else { burn_at };
                wait = Some(to).filter(|to| steady >= STEADY_S && to - state.ut > 2.0 * rules::REAL_TIME_S);
            }
            let next = dry || early.is_some();
            match stager.step(state.ut, thrust, next) {
                Now::Nothing => {}
                Now::Stage => {
                    if let Some((left, needed)) = early {
                        self.report.judge(left < rules::NEARLY_DRY * needed, format!("the stage dropped at {:.1} s, before a burn of {needed:.0} m/s, had {left:.1} m/s left, under {:.0} % of it", state.ut, rules::NEARLY_DRY * 100.0));
                    } else if let Some(left) = self.unburnt()? {
                        bail!("at {:.1} s there is no thrust, though the engines lit have {left:.0} m/s left (nobody can command them, or the simulation failed): that stage is not dropped: {status:?}", state.ut);
                    }
                    self.stage()?;
                }
                Now::NothingLit => {
                    let left = self.unburnt()?.map_or(String::new(), |left| format!(", though the engines lit have {left:.0} m/s left"));
                    bail!("at {:.1} s nothing burns, {} s after the vessel staged{left}: {status:?}", state.ut, rules::LIGHTS_WITHIN_S);
                }
            }
            match wait {
                Some(to) if !next => {
                    self.coast(to)?;
                    steady = 0.0;
                }
                _ => self.tick(&command)?,
            }
        }
    }

    /// Whether to stage before `program` burns, by the server's own figures
    /// of what the stages have left (with two stages' engines lit together,
    /// what the lower has: what staging would drop): then what the one that burns has, and
    /// what is needed, m/s.
    fn nearly_dry_for(&self, program: &Program, state: &VesselState) -> Result<Option<(f64, f64)>> {
        let needed = match program {
            Program::Execute { maneuver: m, .. } => Vec3d::new(m.prograde, m.normal, m.radial).norm(),
            // It takes at least the speed it has.
            Program::Brake { .. } => state.ground_velocity().norm(),
            _ => return Ok(None),
        };
        let staging = self.staging()?;
        let left = lit(&staging).map(|l| l.delta_v);
        let first = rules::stage_first(left, needed, rules::stages_to_fire(&thrusts(&staging)).is_some());
        Ok(first.then_some((left.unwrap_or(0.0), needed)))
    }

    /// What the engines lit have left, unless they are dry, m/s.
    fn unburnt(&self) -> Result<Option<f64>> {
        Ok(rules::unburnt(lit(&self.staging()?), DT))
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
        (0..count).try_for_each(|_| self.fire())?;
        self.report.step(format!("  {count} stage(s) fired at {ut:.2} s, {} left", staging.stages.len() - count));
        Ok(())
    }

    /// Hands off to 10 s before `until`, at whatever warp gets there: at real
    /// time while it flies in the air, which rails would leave out, and from
    /// the end on, in the server's physics. The vessel may be at another body
    /// then. Never past `until`: a coast that would end later fails.
    pub fn coast(&mut self, until: f64) -> Result<()> {
        let from = self.ut()?;
        if until < from {
            bail!("the coast is to end at {until:.1} s, and it is {from:.1} s already");
        }
        self.hands_off()?;
        let s = self.state()?;
        let standing = s.contact && s.ground_velocity().norm() < STANDS_BELOW;
        let (mut fastest, mut rate) = (1.0f64, 1.0);
        // Kept for the whole coast: it is told of every change on the way.
        let mut power = self.power()?;
        loop {
            let left = until - rules::REAL_TIME_S - self.ut()?;
            if left < DT / 2.0 {
                break;
            }
            let wanted = if !standing && self.in_air()? { 1.0 } else { rules::rate(left, DT) };
            if wanted != rate {
                self.warp(wanted)?;
                (rate, fastest) = (wanted, fastest.max(wanted));
            }
            let body = self.motion()?.0.body;
            self.tick(&Command::HANDS_OFF)?;
            if self.motion()?.0.body != body {
                self.crossed = self.snapshot()?.warp_rate;
            }
            self.see_charge(&mut power)?;
        }
        if rate != 1.0 {
            self.warp(1.0)?;
        }
        self.held_by(until)?;
        self.boiled += s.mass - self.state()?.mass;
        self.report.step(format!("  coasted from {from:.1} to {:.1} s, at up to {fastest}x, near {}", self.ut()?, self.motion()?.1.name));
        Ok(())
    }

    /// A probe that is told of the vessel's batteries and panels.
    fn power(&self) -> Result<TopicProbe> {
        let mut probe = self.flown.probe()?;
        probe.subscribe(TopicKind::VesselPower, self.vessel())?;
        Ok(probe)
    }

    /// Note the batteries as they are now.
    fn see_charge(&mut self, power: &mut TopicProbe) -> Result<()> {
        power.sync()?;
        let ut = self.ut()?;
        self.charge.extend(power.power.get(&self.vessel()).and_then(|parts| Charge::of(parts.values(), ut)));
        Ok(())
    }

    /// Where the server says the vessel is going: its path as far as it is
    /// worked out, body by body. The server foretells it only on rails, so
    /// the clock runs at the slowest rate that puts the vessel there for a
    /// moment.
    pub fn foretold(&mut self) -> Result<Vec<tp::OrbitPatch>> {
        if self.in_air()? {
            bail!("in the air the vessel's path is not one of rails, which leave out drag");
        }
        self.hands_off()?;
        self.warp(rules::SLOWEST_ON_RAILS)?;
        let until = self.ut()? + rules::REAL_TIME_S;
        while self.state().is_ok() {
            if self.ut()? > until {
                bail!("the vessel does not go on rails");
            }
            self.tick(&Command::HANDS_OFF)?;
        }
        let vessel = self.vessel();
        let mut probe = self.flown.probe()?;
        probe.subscribe(TopicKind::VesselOrbit, vessel)?;
        let path = probe.orbits.remove(&vessel).context("the server says nothing of the vessel's path")?.patches;
        self.warp(1.0)?;
        self.held_by(until + rules::REAL_TIME_S)?;
        Ok(path)
    }

    /// Wait for the vessel to be in the server's physics, off its rails, no
    /// longer than `until`.
    fn held_by(&mut self, until: f64) -> Result<()> {
        while self.state().is_err() || self.snapshot()?.warp_rate != 1.0 {
            self.motion()?;
            if self.ut()? >= until {
                bail!("the vessel is not back in the server's physics at {until:.1} s, when it is to be flown: the warp to it was ended {} s before", rules::REAL_TIME_S);
            }
            self.tick(&Command::HANDS_OFF)?;
        }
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
        self.charge.clear();
        self.boiled = 0.0;
        self.crossed = 0.0;
        self.unjudged = 0.0;
        self.phase = phase;
        let mut power = self.power()?;
        self.see_charge(&mut power)
    }

    /// Judge what must hold in every phase, since it began: the propellant of
    /// each burn, and that there was one in a phase that is flown by burning,
    /// the vessel whole, its batteries not low, no tick a stall. (Where it got
    /// to is the phase's own to judge; its save was judged as it began.)
    pub fn held(&mut self) -> Result<()> {
        self.held_with(self.phase.burns())
    }

    /// The same, of a flight that may or `must_burn` where a burn can be
    /// judged.
    fn held_with(&mut self, must_burn: bool) -> Result<()> {
        self.burns.extend(self.burning.take());
        let (judged, short): (Vec<Burn>, Vec<Burn>) = self.burns.iter().partition(|b| b.to - b.from >= JUDGED_S);
        for burn in &judged {
            let (ok, what) = judge::propellant(burn);
            self.report.judge(ok, what);
        }
        if must_burn {
            let (ok, what) = judge::burnt(judged.len());
            self.report.judge(ok, what);
        }
        // Said, so that a phase that judged none does not look as if it had.
        self.report.metric(
            &format!("{}_burns", self.phase.name()),
            format!("{} held to the rocket equation; not: {} shorter than {JUDGED_S} s, and {:.1} s of thrust in air, on the ground or as a stage went", judged.len(), short.len(), self.unjudged),
        );
        let staged: BTreeSet<u32> = self.flown.client.separations[self.began.1..]
            .iter()
            .filter(|s| s.reason() == cp::SeparationReason::Staged)
            .flat_map(|s| s.result.iter().filter(|v| v.vessel != s.vessel).flat_map(|v| v.parts.iter().copied()))
            .collect();
        let (ok, what) = judge::whole(&self.began.0, &staged, &self.aboard()?);
        self.report.judge(ok, what);
        let mut power = self.power()?;
        self.see_charge(&mut power)?;
        let (ok, what) = judge::battery(&self.charge);
        self.report.judge(ok, what);
        if judge::slow(&self.took).is_empty() {
            let (ok, what) = judge::ticks(&self.took, None);
            self.report.judge(ok, what);
            return Ok(());
        }
        // Judged also if it cannot be run again: what was slow is said first.
        let again = self.again("a tick was slow").map(|a| a.0);
        let (ok, what) = judge::ticks(&self.took, again.as_deref().ok());
        self.report.judge(ok, what);
        again.map(drop)
    }

    /// The flight's journal so far fed to a core of this program's own: each
    /// tick's UT, and how long its inputs took it, s; and its last snapshot.
    /// The same work at another moment, so that what the machine did then is
    /// not taken for the server's doing; and the core's alone, without what
    /// the server does round it (its sockets, its files). What the harness
    /// asked at a tick (a save, a topic) counts here with the rest.
    fn again(&self, why: &str) -> Result<(Vec<(f64, f64)>, Option<rp::Snapshot>)> {
        self.report.step(format!("  {why}: the flight's journal, run again"));
        // Its last records may still be on their way to the disk.
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let journal = super::newest(&self.flown.data().join("journal"), "nvj")?;
        let (records, cut_off) = read_journal(&std::fs::read(&journal)?);
        if let Some(why) = cut_off {
            self.report.step(format!("  the journal is cut off: {why}"));
        }
        let config = match records.first().and_then(|r| r.kind.as_ref()) {
            Some(pj::record::Kind::Header(h)) => h.config.as_ref().context("the journal has no configuration")?.clone(),
            _ => bail!("{} has no header", journal.display()),
        };
        let out = self.report.dir.join("again");
        std::fs::create_dir_all(&out)?;
        let mut replay = Replay::open(records, recorded_config(&config, out.clone())).map_err(anyhow::Error::msg)?;
        // A server's own number: one per core.
        replay.core_mut().set_sim_workers(0);
        let (mut took, mut last): (Vec<(f64, f64)>, _) = (Vec::new(), None);
        loop {
            let started = Instant::now();
            let Some(mut out) = replay.step() else { break };
            let s = started.elapsed().as_secs_f64();
            // What came between two ticks counts with the one before it.
            count(&mut took, replay.core().ut(), s);
            last = out.realtime.pop().or(last);
        }
        std::fs::remove_dir_all(&out)?;
        Ok((took, last))
    }

    /// Judge that the flight's journal replays to the end the flight has now.
    fn replays(&mut self) -> Result<()> {
        let last = self.again("where it ends")?.1;
        let (ok, what) = judge::replayed(self.snapshot()?, last.as_ref());
        self.report.judge(ok, what);
        Ok(())
    }

    /// Save the world as `name`, load it in another server, and judge that it
    /// is the same. This one flies on, so that a flight is one journal.
    pub fn save_and_reload(&mut self, name: &str) -> Result<()> {
        // What is saved is the world with nobody at the controls, as a load
        // leaves it.
        self.hands_off()?;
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

/// Count `s` more seconds to the tick at `ut`, the last of `took` or the next.
fn count(took: &mut Vec<(f64, f64)>, ut: f64, s: f64) {
    match took.last_mut() {
        Some(last) if last.0 == ut => last.1 += s,
        _ => took.push((ut, s)),
    }
}

/// What the engines lit have left, up to where the next stage would fire.
fn lit(staging: &tp::VesselStaging) -> Option<Lit> {
    staging.burning.as_ref().map(|b| Lit { delta_v: b.delta_v, acceleration: b.thrust / b.start_mass })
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
    c.command_ok(cp::command::Op::ReportPartGeometry(geometry::stock_parts_report()))?;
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

/// `save` as what it is now, and then a place for the run's results. In that
/// order: a new run takes `target/scenarios/latest` for its own, and `save`
/// may well be named through it.
fn save_and_results(save: &Path, results: impl FnOnce() -> Result<PathBuf>) -> Result<(PathBuf, PathBuf)> {
    let save = save.canonicalize().with_context(|| format!("there is no save {}", save.display()))?;
    Ok((save, results()?))
}

/// Fly the mission on from `save`, which `from` begins with, through every
/// phase there is. Whether everything held.
pub fn fly_from(from: Phase, save: &Path) -> Result<bool> {
    let phases = written(from, WRITTEN).map_err(anyhow::Error::msg)?;
    static FROM_A_SAVE: Scenario = Scenario { name: "mission/from-a-save", about: "the mission flown on from a phase's save", ..Scenario::mission(|_| bail!("it needs a save: `ksp-harness mission`")) };
    let (save, results) = save_and_results(save, crate::runner::results_dir)?;
    let job = Job { scenario: &FROM_A_SAVE, repeat: 1, dir: results.join(FROM_A_SAVE.name) };
    let finished = super::alone(&job, |report, data, server| {
        let mut mission = Mission::start(report, data)?;
        *server = Some(mission.server());
        mission.load(from, &save)?;
        phases.iter().try_for_each(|(_, fly)| fly(&mut mission))
    });
    Ok(crate::scenario::summarise(&[job], &[finished]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stage's time is the tick's it was fired after, and a phase that
    /// begins with one has it all the same.
    #[test]
    fn a_command_is_counted_to_the_tick_before_it() {
        let mut took = Vec::new();
        for (ut, s) in [(1.0, 0.06), (1.02, 0.03), (1.02, 0.05), (1.02, 0.04), (1.04, 0.01)] {
            count(&mut took, ut, s);
        }
        let near = |a: (f64, f64), b: (f64, f64)| a.0 == b.0 && (a.1 - b.1).abs() < 1e-12;
        assert!(took.len() == 3 && near(took[0], (1.0, 0.06)) && near(took[1], (1.02, 0.12)) && near(took[2], (1.04, 0.01)), "{took:?}");
        assert_eq!(judge::slow(&took), [1.02], "none of the three was slow by itself");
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

    /// `--save target/scenarios/latest/...`, whose `latest` the run itself
    /// points at its own directory.
    #[test]
    fn a_save_named_through_the_latest_run_is_still_that_run_s() {
        let root = std::env::temp_dir().join(format!("nova-mission-latest-{}", std::process::id()));
        let (old, new, latest) = (root.join("old"), root.join("new"), root.join("latest"));
        for dir in [&old, &new] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(old.join("a.nvs"), "the save").unwrap();
        std::os::unix::fs::symlink(&old, &latest).unwrap();
        let newest = || -> Result<PathBuf> {
            std::fs::remove_file(&latest)?;
            std::os::unix::fs::symlink(&new, &latest)?;
            Ok(new.clone())
        };
        let (save, results) = save_and_results(&latest.join("a.nvs"), newest).unwrap();
        let read = std::fs::read_to_string(&save);
        let none = save_and_results(&root.join("none.nvs"), || panic!("a run was begun for a save that is not there"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(read.unwrap(), "the save");
        assert_eq!(results, new);
        assert!(format!("{:#}", none.unwrap_err()).contains("none.nvs"));
    }
}
