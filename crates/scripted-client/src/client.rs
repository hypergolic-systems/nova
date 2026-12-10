//! The stand-in for the KSP mod.
//!
//! [`ScriptedClient`] holds what KSP would hold: the vessels it has
//! materialised (as point masses), the last `PartOutput` the server sent for
//! each part, the UT, and the player's controls. Each [`ScriptedClient::step`]
//! is one physics frame: integrate, send `FrameInput`, receive `FrameOutput`.
//! It applies directives the way the architecture describes them; in
//! particular [`ScriptedClient::reconcile`] is the table in §7.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use nova_proto::control as cp;
use nova_proto::control::{client_to_server, command, event, server_to_client};

use crate::control::Connection;
use crate::physics::{self, Body, V3, KERBIN};

/// KSP's fixed physics step.
pub const DT: f64 = 0.02;

#[derive(Clone, Debug)]
pub struct SimPart {
    pub id: u32,
    pub parent: u32,
    pub name: String,
}

/// A materialised vessel: its part tree and its state as a point mass.
#[derive(Clone, Debug)]
pub struct SimVessel {
    /// Zero until the server has answered the split that created it.
    pub id: u32,
    pub structure_hash: Vec<u8>,
    pub parts: Vec<SimPart>,
    pub position: V3,
    pub velocity: V3,
    pub situation: cp::Situation,
    /// The orbit the server last set for it (after `OnRails`).
    pub orbit: Option<cp::Orbit>,
}

impl SimVessel {
    pub fn landed(&self) -> bool {
        matches!(self.situation, cp::Situation::Prelaunch | cp::Situation::Landed)
    }

    pub fn has_part(&self, id: u32) -> bool {
        self.parts.iter().any(|p| p.id == id)
    }

    fn subtree(&self, root: u32) -> Vec<u32> {
        let mut out = vec![root];
        let mut grew = true;
        while grew {
            grew = false;
            for p in &self.parts {
                if out.contains(&p.parent) && !out.contains(&p.id) {
                    out.push(p.id);
                    grew = true;
                }
            }
        }
        out
    }

    fn kinematics(&self, body: &Body) -> cp::Kinematics {
        cp::Kinematics {
            body: body.index,
            position: Some(v3(self.position)),
            velocity: Some(v3(self.velocity)),
            rotation: Some(cp::Quatd { x: 0.0, y: 0.0, z: 0.0, w: 1.0 }),
            angular_velocity: None,
            situation: self.situation as i32,
        }
    }
}

fn v3(a: V3) -> cp::Vec3d {
    cp::Vec3d { x: a[0], y: a[1], z: a[2] }
}

fn arr(v: &Option<cp::Vec3d>) -> V3 {
    v.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z])
}

/// What happened to the live scene in reconciles, for tests of §7.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReconcileStats {
    pub reconciles: u32,
    /// Same id, same structure hash: part tree kept.
    pub kept: u32,
    /// Same id, different hash: torn down and materialised again.
    pub rebuilt: u32,
    /// Desired, not live.
    pub materialised: u32,
    /// Live, not desired.
    pub torn_down: u32,
}

pub struct ScriptedClient {
    conn: Connection,
    pub welcome: cp::Welcome,
    pub body: Body,
    pub ut: f64,
    pub epoch: u32,
    pub scene: cp::Scene,
    pub active_vessel: u32,
    pub throttle: f64,
    /// Reported in every frame as the rate being attempted (UT seconds per
    /// real second); the binary sets it from its pace and `warp`.
    pub warp_rate: f64,
    /// Physics warp: this many physics steps, and so this many [`DT`] of UT,
    /// per frame. At least 1.
    pub warp: u32,
    /// The game is paused: frames are still sent, reporting it, and UT and
    /// the physics hold.
    pub paused: bool,
    /// Materialised vessels by server id.
    pub vessels: BTreeMap<u32, SimVessel>,
    /// Vessels created by a split the server has not answered yet.
    limbo: Vec<SimVessel>,
    /// Last output per part.
    pub outputs: BTreeMap<u32, cp::PartOutput>,

    seq: u64,
    next_command: u32,
    /// The world was replaced: the next frame reports state without
    /// integrating, as KSP's first frame after a load does.
    needs_sync: bool,
    pending_events: Vec<cp::Event>,
    pending_snapshots: Vec<u32>,
    pending_decouples: Vec<(u32, u32)>,
    results: BTreeMap<u32, cp::CommandResult>,

    // ---- Records for tests ----
    pub stats: ReconcileStats,
    /// Every Reconcile received, in order.
    pub reconciles: Vec<cp::Reconcile>,
    /// Every non-OK event result.
    pub event_failures: Vec<cp::EventResult>,
    /// Frames the server answered as stale.
    pub stale_frames: u32,
    pub frames: u64,
    /// Number of PartOutput entries received, over all frames.
    pub part_outputs_received: u64,
    /// ∫ thrust dt per engine part, N·s, as applied by the physics.
    pub impulse: BTreeMap<u32, f64>,
    /// The latest `simulated_through_ut`.
    pub simulated_through_ut: f64,
    /// Vessels that hit the ground (id, UT).
    pub crashes: Vec<(u32, f64)>,
}

impl ScriptedClient {
    pub fn connect(addr: &str, token: &str) -> Result<Self> {
        let (conn, welcome) = Connection::connect(addr, token, "")?;
        let mut client = ScriptedClient {
            conn,
            welcome,
            body: KERBIN,
            ut: 0.0,
            epoch: 0,
            scene: cp::Scene::Unspecified,
            active_vessel: 0,
            throttle: 0.0,
            warp_rate: 1.0,
            warp: 1,
            paused: false,
            vessels: BTreeMap::new(),
            limbo: Vec::new(),
            outputs: BTreeMap::new(),
            seq: 0,
            next_command: 1,
            needs_sync: true,
            pending_events: Vec::new(),
            pending_snapshots: Vec::new(),
            pending_decouples: Vec::new(),
            results: BTreeMap::new(),
            stats: ReconcileStats::default(),
            reconciles: Vec::new(),
            event_failures: Vec::new(),
            stale_frames: 0,
            frames: 0,
            part_outputs_received: 0,
            impulse: BTreeMap::new(),
            simulated_through_ut: 0.0,
            crashes: Vec::new(),
        };
        // The server follows Welcome with the scene and the desired world.
        while client.reconciles.is_empty() {
            let msg = client.conn.recv()?;
            client.on_message(msg)?;
        }
        Ok(client)
    }

    /// The underlying connection, for tests that need to misbehave.
    pub fn connection(&mut self) -> &mut Connection {
        &mut self.conn
    }

    pub fn active(&self) -> Option<&SimVessel> {
        self.vessels.get(&self.active_vessel)
    }

    /// Wet mass of a vessel at the client's UT, from the server's ramps.
    pub fn mass(&self, vessel: &SimVessel) -> Option<f64> {
        let mut total = 0.0;
        for p in &vessel.parts {
            let m = self.outputs.get(&p.id)?.mass.as_ref()?;
            total += m.value + m.rate * (self.ut - m.ut);
        }
        Some(total)
    }

    /// Thrust of a vessel in newtons, from the server's last outputs.
    pub fn thrust(&self, vessel: &SimVessel) -> f64 {
        vessel.parts.iter().filter_map(|p| self.outputs.get(&p.id)).map(|o| o.thrust).sum()
    }

    pub fn altitude(&self, vessel: &SimVessel) -> f64 {
        physics::norm(vessel.position) - self.body.radius
    }

    // ---- Directives --------------------------------------------------------

    fn on_message(&mut self, msg: cp::ServerToClient) -> Result<Option<cp::FrameOutput>> {
        use server_to_client::Kind;
        match msg.kind {
            Some(Kind::Frame(f)) => return Ok(Some(f)),
            Some(Kind::Result(r)) => {
                self.results.insert(r.id, r);
            }
            Some(Kind::EnterScene(s)) => {
                self.scene = cp::Scene::try_from(s.scene).unwrap_or(cp::Scene::Unspecified);
            }
            Some(Kind::Reconcile(r)) => self.reconcile(r),
            Some(Kind::SnapshotRequest(s)) => self.pending_snapshots.push(s.id),
            Some(Kind::SetOrbit(s)) => {
                if let Some(v) = self.vessels.get_mut(&s.vessel) {
                    v.orbit = s.orbit;
                }
            }
            Some(Kind::Decouple(d)) => self.pending_decouples.push((d.vessel, d.part)),
            Some(Kind::WarpLimit(_)) => {}
            Some(Kind::Welcome(_)) | Some(Kind::Reject(_)) => bail!("unexpected handshake message"),
            None => bail!("empty message from nova-server"),
        }
        Ok(None)
    }

    /// Architecture §7: compare the desired world with the live scene.
    fn reconcile(&mut self, r: cp::Reconcile) {
        self.stats.reconciles += 1;
        if r.epoch != self.epoch {
            // A new timeline: UT comes from the server this once. Anything
            // in flight belonged to the old one.
            self.epoch = r.epoch;
            self.ut = r.ut;
            self.needs_sync = true;
            self.pending_events.clear();
            self.pending_snapshots.clear();
            self.pending_decouples.clear();
            self.limbo.clear();
            self.outputs.clear();
        }
        self.active_vessel = r.active_vessel;
        let desired: BTreeSet<u32> = r.vessels.iter().map(|d| d.vessel).collect();
        let live: Vec<u32> = self.vessels.keys().copied().collect();
        for id in live {
            if !desired.contains(&id) {
                self.vessels.remove(&id);
                self.stats.torn_down += 1;
            }
        }
        for d in &r.vessels {
            let k = d.kinematics.unwrap_or_default();
            let situation = cp::Situation::try_from(k.situation).unwrap_or(cp::Situation::Flying);
            match self.vessels.get_mut(&d.vessel) {
                Some(live) if live.structure_hash == d.structure_hash => {
                    // Keep the part tree; apply kinematic state.
                    live.position = arr(&k.position);
                    live.velocity = arr(&k.velocity);
                    live.situation = situation;
                    live.orbit = d.orbit;
                    self.stats.kept += 1;
                }
                existing => {
                    if existing.is_some() {
                        self.stats.rebuilt += 1;
                    } else {
                        self.stats.materialised += 1;
                    }
                    let parts = d
                        .definition
                        .as_ref()
                        .and_then(|def| def.structure.as_ref())
                        .map(|s| {
                            s.parts
                                .iter()
                                .map(|p| SimPart {
                                    id: p.id,
                                    parent: if p.parent_index < 0 {
                                        0
                                    } else {
                                        s.parts.get(p.parent_index as usize).map_or(0, |x| x.id)
                                    },
                                    name: p.part_name.clone(),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    self.vessels.insert(
                        d.vessel,
                        SimVessel {
                            id: d.vessel,
                            structure_hash: d.structure_hash.clone(),
                            parts,
                            position: arr(&k.position),
                            velocity: arr(&k.velocity),
                            situation,
                            orbit: d.orbit,
                        },
                    );
                }
            }
            if d.vessel == r.active_vessel {
                self.throttle = d.throttle;
            }
            // The outputs as of the Reconcile's UT: mass and thrust are known
            // from the frame the vessel is placed in.
            for o in &d.outputs {
                self.outputs.insert(o.part, o.clone());
            }
        }
        self.reconciles.push(r);
    }

    /// Break the joint above `part`: everything from `part` down becomes a
    /// new vessel, reported to the server as a VesselSplit.
    fn decouple(&mut self, vessel: u32, part: u32) {
        let body = self.body;
        let Some(v) = self.vessels.get_mut(&vessel) else { return };
        if !v.has_part(part) || v.parts.first().is_some_and(|p| p.id == part) {
            return;
        }
        let set = v.subtree(part);
        let (gone, kept): (Vec<SimPart>, Vec<SimPart>) =
            std::mem::take(&mut v.parts).into_iter().partition(|p| set.contains(&p.id));
        v.parts = kept;
        // The spent stage is pushed back along the velocity at 1 m/s.
        let back = physics::scale(physics::unit(v.velocity), -1.0);
        let new = SimVessel {
            id: 0,
            structure_hash: Vec::new(),
            parts: gone,
            position: v.position,
            velocity: physics::add(v.velocity, back),
            situation: v.situation,
            orbit: None,
        };
        self.pending_events.push(cp::Event {
            kind: Some(event::Kind::VesselSplit(cp::VesselSplit {
                vessel,
                new_vessels: vec![cp::PartSet { parts: set, kinematics: Some(new.kinematics(&body)) }],
            })),
        });
        self.limbo.push(new);
    }

    // ---- The frame ---------------------------------------------------------

    fn integrate(&mut self, dt: f64) {
        let body = self.body;
        let ids: Vec<u32> = self.vessels.keys().copied().collect();
        let mut new_events = Vec::new();
        for id in ids {
            let Some(v) = self.vessels.get(&id) else { continue };
            // A vessel whose mass the server has not stated yet is held.
            let Some(mass) = self.mass(v) else { continue };
            let thrust = self.thrust(v);
            for p in &v.parts {
                if let Some(o) = self.outputs.get(&p.id) {
                    if o.thrust != 0.0 {
                        *self.impulse.entry(p.id).or_default() += o.thrust * dt;
                    }
                }
            }
            let up = physics::unit(v.position);
            let weight = mass * physics::norm(body.gravity(v.position));
            let landed = v.landed();
            let Some(v) = self.vessels.get_mut(&id) else { continue };
            if landed && thrust <= weight {
                // Clamped to the pad: carried round with the ground.
                v.position = body.rotate_with_surface(v.position, dt);
                v.velocity = body.surface_velocity(v.position);
                continue;
            }
            if landed {
                v.situation = cp::Situation::Flying;
                new_events.push(cp::Event {
                    kind: Some(event::Kind::SituationChanged(cp::SituationChanged {
                        vessel: id,
                        situation: cp::Situation::Flying as i32,
                    })),
                });
            }
            // The scripted pilot holds the vessel pointing straight up.
            let a = physics::scale(up, thrust / mass);
            (v.position, v.velocity) = physics::step(&body, v.position, v.velocity, a, dt);
        }
        for v in &mut self.limbo {
            (v.position, v.velocity) = physics::step(&body, v.position, v.velocity, [0.0; 3], dt);
        }
        self.pending_events.append(&mut new_events);

        // No collision: a vessel below the surface has crashed.
        let crashed: Vec<u32> = self
            .vessels
            .values()
            .filter(|v| !v.landed() && physics::norm(v.position) < body.radius)
            .map(|v| v.id)
            .collect();
        for id in crashed {
            self.vessels.remove(&id);
            self.crashes.push((id, self.ut + dt));
            self.pending_events
                .push(cp::Event { kind: Some(event::Kind::VesselDestroyed(cp::VesselDestroyed { vessel: id })) });
        }
    }

    /// One physics frame.
    pub fn step(&mut self) -> Result<()> {
        if self.needs_sync {
            self.needs_sync = false;
        } else if !self.paused {
            for _ in 0..self.warp.max(1) {
                self.integrate(DT);
                self.ut += DT;
            }
        }
        let body = self.body;
        self.seq += 1;
        let seq = self.seq;
        let events = std::mem::take(&mut self.pending_events);
        let snapshots = std::mem::take(&mut self.pending_snapshots)
            .into_iter()
            .map(|id| cp::Snapshot {
                id,
                vessels: self
                    .vessels
                    .values()
                    .map(|v| cp::VesselSnapshot { vessel: v.id, kinematics: Some(v.kinematics(&body)), parts: vec![] })
                    .collect(),
            })
            .collect();
        let frame = cp::FrameInput {
            seq,
            epoch: self.epoch,
            ut: self.ut,
            warp_rate: self.warp_rate,
            paused: self.paused,
            vessels: self
                .vessels
                .values()
                .map(|v| cp::VesselInput {
                    vessel: v.id,
                    kinematics: Some(v.kinematics(&body)),
                    static_pressure_kpa: 0.0,
                    packed: false,
                })
                .collect(),
            controls: Some(cp::Controls { vessel: self.active_vessel, throttle: self.throttle, ..Default::default() }),
            events: events.clone(),
            snapshots,
        };
        self.conn.send(client_to_server::Kind::Frame(frame))?;
        self.frames += 1;

        // Lockstep: wait for this frame's output, applying whatever else
        // arrives first.
        let output = loop {
            let msg = self.conn.recv()?;
            if let Some(f) = self.on_message(msg)? {
                if f.seq == seq {
                    break f;
                }
            }
        };
        if output.stale {
            self.stale_frames += 1;
        } else {
            self.apply_output(&events, output);
        }
        for (vessel, part) in std::mem::take(&mut self.pending_decouples) {
            self.decouple(vessel, part);
        }
        Ok(())
    }

    fn apply_output(&mut self, events: &[cp::Event], output: cp::FrameOutput) {
        self.simulated_through_ut = output.simulated_through_ut;
        debug_assert_eq!(events.len(), output.event_results.len(), "one result per event");
        for result in &output.event_results {
            if result.status != cp::Status::Ok as i32 {
                self.event_failures.push(result.clone());
                continue;
            }
            // The answer names the vessels that now exist in place of the
            // one the event named, with their new structure hashes. A vessel
            // waiting in limbo (created by a split) gets its id here.
            for identity in &result.vessels {
                if let Some(v) = self.vessels.get_mut(&identity.vessel) {
                    v.structure_hash = identity.structure_hash.clone();
                } else if let Some(i) = self.limbo.iter().position(|l| l.has_part(identity.root_part)) {
                    let mut v = self.limbo.remove(i);
                    v.id = identity.vessel;
                    v.structure_hash = identity.structure_hash.clone();
                    self.vessels.insert(v.id, v);
                }
            }
        }
        for vo in output.vessels {
            if vo.full {
                if let Some(v) = self.vessels.get(&vo.vessel) {
                    for p in &v.parts {
                        self.outputs.remove(&p.id);
                    }
                }
            }
            for po in vo.parts {
                self.part_outputs_received += 1;
                self.outputs.insert(po.part, po);
            }
        }
    }

    pub fn run_for(&mut self, seconds: f64) -> Result<()> {
        let until = self.ut + seconds;
        while self.ut < until - DT / 2.0 {
            self.step()?;
        }
        Ok(())
    }

    /// Step until `done` holds. Fails if it does not within `max_seconds` of
    /// UT.
    pub fn run_until(&mut self, max_seconds: f64, mut done: impl FnMut(&Self) -> bool) -> Result<()> {
        let limit = self.ut + max_seconds;
        while !done(self) {
            if self.ut > limit {
                bail!("condition not met within {max_seconds} s of UT (now {})", self.ut);
            }
            self.step()?;
        }
        Ok(())
    }

    /// A part with nothing attached below it is destroyed (a stand-in for a
    /// collision): remove it locally and tell the server.
    pub fn destroy_leaf_part(&mut self, vessel: u32, part: u32) {
        if let Some(v) = self.vessels.get_mut(&vessel) {
            v.parts.retain(|p| p.id != part);
        }
        self.outputs.remove(&part);
        self.push_event(event::Kind::PartDestroyed(cp::PartDestroyed { vessel, part }));
    }

    /// A whole vessel is destroyed.
    pub fn destroy_vessel(&mut self, vessel: u32) {
        self.vessels.remove(&vessel);
        self.push_event(event::Kind::VesselDestroyed(cp::VesselDestroyed { vessel }));
    }

    /// Queue an event for the next frame.
    pub fn push_event(&mut self, kind: event::Kind) {
        self.pending_events.push(cp::Event { kind: Some(kind) });
    }

    // ---- Commands ----------------------------------------------------------

    /// Send a command without waiting for its result.
    pub fn send_command(&mut self, op: command::Op) -> Result<u32> {
        let id = self.next_command;
        self.next_command += 1;
        self.conn.send(client_to_server::Kind::Command(cp::Command { id, op: Some(op) }))?;
        Ok(id)
    }

    /// Send a command and wait for its result, running frames if the server
    /// needs one to finish (a save waits for a snapshot).
    pub fn command(&mut self, op: command::Op) -> Result<cp::CommandResult> {
        let id = self.send_command(op)?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(r) = self.results.remove(&id) {
                return Ok(r);
            }
            if Instant::now() > deadline {
                bail!("no result for command {id}");
            }
            if !self.pending_snapshots.is_empty() {
                self.step()?;
                continue;
            }
            let msg = self.conn.recv()?;
            if self.on_message(msg)?.is_some() {
                bail!("unexpected FrameOutput while waiting for a command result");
            }
        }
    }

    /// As [`Self::command`], failing unless the status is OK.
    pub fn command_ok(&mut self, op: command::Op) -> Result<cp::CommandResult> {
        let r = self.command(op)?;
        if r.status != cp::Status::Ok as i32 {
            return Err(anyhow!("command failed: status {} ({})", r.status, r.message));
        }
        Ok(r)
    }

    pub fn new_game(&mut self) -> Result<()> {
        self.command_ok(command::Op::NewGame(cp::NewGame { title: "Scripted".into() })).map(drop)
    }

    pub fn launch(&mut self, craft: &str) -> Result<u32> {
        let r = self.command_ok(command::Op::Launch(cp::Launch {
            craft: craft.into(),
            site: "LaunchPad".into(),
            crew: vec![],
        }))?;
        Ok(r.vessel)
    }

    pub fn stage(&mut self) -> Result<()> {
        self.command_ok(command::Op::Stage(cp::Stage {})).map(drop)
    }

    pub fn quicksave(&mut self) -> Result<()> {
        self.command_ok(command::Op::Quicksave(cp::Quicksave {})).map(drop)
    }

    pub fn quickload(&mut self) -> Result<()> {
        self.command_ok(command::Op::Quickload(cp::Quickload {})).map(drop)
    }

    pub fn revert_to_launch(&mut self) -> Result<()> {
        self.command_ok(command::Op::RevertToLaunch(cp::RevertToLaunch {})).map(drop)
    }

    pub fn goodbye(&mut self) -> Result<()> {
        self.conn.send(client_to_server::Kind::Goodbye(cp::Goodbye {}))
    }
}
