//! The server's behaviour, with no IO: both protocols as one synchronous
//! state machine over the world.
//!
//! [`Core::handle`] takes one [`Input`] and the server's monotonic time and
//! returns everything to send. Given the same inputs and times it produces
//! the same outputs. The only side effect outside the struct is reading and
//! writing save files under the configured data directory.
//!
//! Nothing a peer sends can make this panic: every id is looked up, every
//! number is checked, and a message that breaks the protocol closes that
//! peer's connection and nothing else.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use nova_proto::control as cp;
use nova_proto::topics as tp;

use crate::resources::{self, Sims};
use crate::save;
use crate::topics::{self, ClockFrame, ConnId, Pending, TopicConn};
use crate::world::{
    self, Kinematics, Orbit, PartId, PartKinematics, RelativePose, Scene, Situation, VesselId, World, WorldError,
};
use crate::catalog::Catalog;
use crate::orbit;

/// Clock drift, in seconds of real time, tolerated before a correction is
/// sent (docs/topic-protocol.md §12, question 2).
const CLOCK_TOLERANCE: f64 = 0.02;

pub const QUICKSAVE: &str = "quicksave";

/// The latest UT a frame may report, seconds: about 3,000 years. Beyond it
/// absolute times are too coarse to place events, and a frame claiming it is
/// a fault in the client, not a long warp.
pub const MAX_UT: f64 = 1.0e11;

#[derive(Clone, Debug)]
pub struct Config {
    pub data_dir: PathBuf,
    /// Development mode: tokens and build ids are not checked.
    pub dev: bool,
    pub token: String,
    pub build: String,
    pub instance: String,
    /// Told to the control client in Welcome.
    pub topics_url: String,
    pub log_path: String,
}

#[derive(Debug)]
pub enum Input {
    ControlOpened(ConnId),
    Control(ConnId, cp::ClientToServer),
    ControlClosed(ConnId),
    TopicOpened(ConnId),
    Topic(ConnId, tp::ClientMessage),
    TopicClosed(ConnId),
}

#[derive(Debug, Default)]
pub struct Output {
    pub control: Vec<(ConnId, cp::ServerToClient)>,
    /// Close these control connections once their messages are written.
    pub close_control: Vec<ConnId>,
    pub topics: Vec<(ConnId, tp::ServerMessage)>,
    pub close_topics: Vec<ConnId>,
    /// The control client said Goodbye: the server should exit.
    pub goodbye: bool,
}

/// Who asked for something whose answer may come later.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Origin {
    Control(ConnId, u32),
    Topic(ConnId, u32),
}

struct PendingSave {
    snapshot: u32,
    name: String,
    origin: Origin,
}

/// A separation the server has made and the client has not yet said it
/// carried out (proto/nova_control.proto, Separate): the client's frames
/// still describe `original` as one vessel.
struct PendingSeparation {
    id: u32,
    original: VesselId,
    new: VesselId,
    /// Where `new`'s root is held relative to `original`'s.
    pose: RelativePose,
}

struct Clock {
    /// `ut` held at server time `time`, moving at `rate` unless paused.
    ut: f64,
    time: f64,
    rate: f64,
    /// The rate the client last said it was attempting.
    nominal: f64,
    paused: bool,
}

/// The result of an operation, in the control channel's vocabulary.
struct Outcome {
    status: cp::Status,
    message: String,
    vessel: u32,
    install: Option<cp::InstallCheck>,
}

impl Outcome {
    fn ok() -> Self {
        Outcome { status: cp::Status::Ok, message: String::new(), vessel: 0, install: None }
    }
    fn new(status: cp::Status, message: impl Into<String>) -> Self {
        Outcome { status, message: message.into(), vessel: 0, install: None }
    }
}

impl From<WorldError> for Outcome {
    fn from(e: WorldError) -> Self {
        let status = match e {
            WorldError::UnknownVessel(_) | WorldError::UnknownPart(_) | WorldError::UnknownCraft(_) => {
                cp::Status::UnknownTarget
            }
            WorldError::Invalid(_) => cp::Status::InvalidArgument,
        };
        Outcome::new(status, e.to_string())
    }
}

fn topic_status(s: cp::Status) -> tp::CommandStatus {
    match s {
        cp::Status::Ok => tp::CommandStatus::Ok,
        cp::Status::UnknownTarget => tp::CommandStatus::UnknownTarget,
        cp::Status::InvalidArgument => tp::CommandStatus::InvalidArgument,
        cp::Status::Refused => tp::CommandStatus::Refused,
        cp::Status::Unavailable | cp::Status::Unimplemented | cp::Status::Superseded => tp::CommandStatus::Unavailable,
        cp::Status::Internal | cp::Status::Unspecified => tp::CommandStatus::Internal,
    }
}

fn s2c(kind: cp::server_to_client::Kind) -> cp::ServerToClient {
    cp::ServerToClient { kind: Some(kind) }
}

fn vec3(v: [f64; 3]) -> Option<cp::Vec3d> {
    Some(cp::Vec3d { x: v[0], y: v[1], z: v[2] })
}

fn arr3(v: &Option<cp::Vec3d>) -> Option<[f64; 3]> {
    let v = v.as_ref()?;
    [v.x, v.y, v.z].iter().all(|x| x.is_finite()).then_some([v.x, v.y, v.z])
}

fn situation_to_proto(s: Situation) -> cp::Situation {
    match s {
        Situation::Prelaunch => cp::Situation::Prelaunch,
        Situation::Landed => cp::Situation::Landed,
        Situation::Splashed => cp::Situation::Splashed,
        Situation::Flying => cp::Situation::Flying,
        Situation::SubOrbital => cp::Situation::SubOrbital,
        Situation::Orbiting => cp::Situation::Orbiting,
        Situation::Escaping => cp::Situation::Escaping,
    }
}

fn situation_from_proto(s: i32) -> Option<Situation> {
    Some(match cp::Situation::try_from(s).ok()? {
        cp::Situation::Unspecified => return None,
        cp::Situation::Prelaunch => Situation::Prelaunch,
        cp::Situation::Landed => Situation::Landed,
        cp::Situation::Splashed => Situation::Splashed,
        cp::Situation::Flying => Situation::Flying,
        cp::Situation::SubOrbital => Situation::SubOrbital,
        cp::Situation::Orbiting => Situation::Orbiting,
        cp::Situation::Escaping => Situation::Escaping,
    })
}

fn kinematics_to_proto(k: &Kinematics) -> cp::Kinematics {
    cp::Kinematics {
        body: k.body,
        position: vec3(k.position),
        velocity: vec3(k.velocity),
        rotation: Some(cp::Quatd { x: k.rotation[0], y: k.rotation[1], z: k.rotation[2], w: k.rotation[3] }),
        angular_velocity: vec3(k.angular_velocity),
        situation: situation_to_proto(k.situation) as i32,
    }
}

/// `None` if any part of it is missing or not finite. `fallback` supplies the
/// situation when the client leaves it unspecified.
fn kinematics_from_proto(k: &cp::Kinematics, fallback: Situation) -> Option<Kinematics> {
    let rotation = match &k.rotation {
        Some(q) if [q.x, q.y, q.z, q.w].iter().all(|x| x.is_finite()) => [q.x, q.y, q.z, q.w],
        Some(_) => return None,
        None => [0.0, 0.0, 0.0, 1.0],
    };
    Some(Kinematics {
        body: k.body,
        position: arr3(&k.position)?,
        velocity: arr3(&k.velocity)?,
        rotation,
        angular_velocity: match &k.angular_velocity {
            Some(_) => arr3(&k.angular_velocity)?,
            None => [0.0; 3],
        },
        situation: situation_from_proto(k.situation).unwrap_or(fallback),
    })
}

/// What the client applies to a part: its mass ramp anchored at `ut`, and
/// its thrust.
fn part_output(p: &world::Part, ut: f64) -> cp::PartOutput {
    let mass = p.mass(ut);
    cp::PartOutput {
        part: p.id,
        mass: Some(cp::Ramp { ut: mass.ut, value: mass.value, rate: mass.rate }),
        thrust_fraction: p.thrust_fraction,
        thrust: p.thrust(),
        ..Default::default()
    }
}

fn orbit_to_proto(o: &Orbit) -> cp::Orbit {
    cp::Orbit {
        body: o.body,
        semi_major_axis: o.elements.semi_major_axis,
        eccentricity: o.elements.eccentricity,
        inclination: o.elements.inclination,
        lan: o.elements.lan,
        argument_of_periapsis: o.elements.arg_periapsis,
        mean_anomaly_at_epoch: o.elements.mean_anomaly_at_epoch,
        epoch: o.elements.epoch,
    }
}

fn scene_to_control(s: Scene) -> cp::Scene {
    match s {
        Scene::MainMenu => cp::Scene::MainMenu,
        Scene::SpaceCenter => cp::Scene::SpaceCenter,
        Scene::Editor => cp::Scene::Editor,
        Scene::Flight => cp::Scene::Flight,
        Scene::TrackingStation => cp::Scene::TrackingStation,
    }
}

fn scene_from_control(s: i32) -> Option<Scene> {
    Some(match cp::Scene::try_from(s).ok()? {
        cp::Scene::Unspecified => return None,
        cp::Scene::MainMenu => Scene::MainMenu,
        cp::Scene::SpaceCenter => Scene::SpaceCenter,
        cp::Scene::Editor => Scene::Editor,
        cp::Scene::Flight => Scene::Flight,
        cp::Scene::TrackingStation => Scene::TrackingStation,
    })
}

pub struct Core {
    cfg: Config,
    /// Part, resource and craft definitions: read from Nova's definition
    /// files, or the built-in fixture (`crate::catalog`).
    catalog: Catalog,
    /// STUB: the fixture's until the client reports KSP's (ReportInstall).
    bodies: nova_sim::Ephemeris,
    /// Why no game may start although the definitions are sound: the
    /// client's last report could not be used (its body table, a site).
    install_failure: Option<String>,
    world: World,
    /// The resource simulations of `world`'s vessels.
    sims: Sims,
    /// Timeline epoch: changes whenever the world is replaced.
    epoch: u32,
    clock: Clock,
    /// The world was replaced and the control client has not yet sent a frame
    /// on the new timeline: UT is held.
    awaiting_frame: bool,
    now: f64,

    /// Control connections that have opened but not said Hello.
    control_unwelcomed: BTreeSet<ConnId>,
    /// The control client.
    control: Option<ConnId>,
    /// The scene the control client was last told to be in.
    client_scene: Option<Scene>,
    /// The active vessel the control client was last told of.
    client_active: Option<VesselId>,
    /// Which vessel each vessel was split from, on this timeline: what a
    /// vessel's pieces are when it ends ([`world::choose_active`]).
    split_from: BTreeMap<VesselId, VesselId>,

    topic_conns: BTreeMap<ConnId, TopicConn>,
    pending: Pending,
    /// Command results to append to a topic connection's next message.
    topic_results: Vec<(ConnId, tp::CommandResult)>,

    /// FrameOutput bookkeeping: vessels owed a full restatement, and parts
    /// whose output changed since the last FrameOutput.
    out_full: BTreeSet<VesselId>,
    out_parts: BTreeMap<VesselId, BTreeSet<PartId>>,

    /// Encoded worlds to rewind to. Held in memory for this session only.
    launch_snapshot: Option<Vec<u8>>,
    prelaunch_snapshot: Option<Vec<u8>>,
    pending_saves: Vec<PendingSave>,
    next_snapshot: u32,

    /// Separations the client has not yet carried out, oldest first.
    pending_separations: Vec<PendingSeparation>,
    /// The id of the last Separate directive sent; ids are never reused.
    last_separation: u32,

    out: Output,
}

impl Core {
    /// A server on the built-in fixture catalogue.
    pub fn new(cfg: Config) -> Self {
        Core::with_catalog(cfg, Catalog::builtin().clone())
    }

    /// A server on `catalog`: the definitions read from directories on
    /// disk. Reading them is the caller's; the core does no such IO.
    pub fn with_catalog(cfg: Config, catalog: Catalog) -> Self {
        // No game yet: the client is at its main menu, and stays there until
        // a game is started or loaded.
        let mut world = World::new("Nova");
        world.scene = Scene::MainMenu;
        Core {
            cfg,
            catalog,
            bodies: nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies()),
            install_failure: None,
            world,
            sims: Sims::new(),
            epoch: 1,
            clock: Clock { ut: 0.0, time: 0.0, rate: 1.0, nominal: 1.0, paused: true },
            awaiting_frame: false,
            now: 0.0,
            control_unwelcomed: BTreeSet::new(),
            control: None,
            client_scene: None,
            client_active: None,
            split_from: BTreeMap::new(),
            topic_conns: BTreeMap::new(),
            pending: Pending::default(),
            topic_results: Vec::new(),
            out_full: BTreeSet::new(),
            out_parts: BTreeMap::new(),
            launch_snapshot: None,
            prelaunch_snapshot: None,
            pending_saves: Vec::new(),
            next_snapshot: 1,
            pending_separations: Vec::new(),
            last_separation: 0,
            out: Output::default(),
        }
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn epoch(&self) -> u32 {
        self.epoch
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Separate directives the client has not yet said it carried out.
    pub fn separations_pending(&self) -> usize {
        self.pending_separations.len()
    }

    /// Whether a control client has completed the handshake and is connected.
    pub fn has_control(&self) -> bool {
        self.control.is_some()
    }

    /// Process one input at server time `now` (monotonic seconds).
    pub fn handle(&mut self, now: f64, input: Input) -> Output {
        self.now = now;
        match input {
            Input::ControlOpened(conn) => {
                self.control_unwelcomed.insert(conn);
            }
            Input::Control(conn, msg) => self.on_control(conn, msg),
            Input::ControlClosed(conn) => self.on_control_closed(conn),
            Input::TopicOpened(conn) => {
                self.topic_conns.insert(conn, TopicConn::default());
            }
            Input::Topic(conn, msg) => self.on_topic(conn, msg),
            Input::TopicClosed(conn) => {
                self.topic_conns.remove(&conn);
            }
        }
        self.solve_dirty();
        // After everything else this input caused: a vessel named here is
        // one the client has already been told of.
        self.tell_active();
        self.flush_topics();
        std::mem::take(&mut self.out)
    }

    // ---- Shared machinery --------------------------------------------------

    fn clock_frame(&self) -> ClockFrame {
        ClockFrame {
            ut: self.clock.ut,
            rate: self.clock.rate,
            paused: self.clock.paused || self.awaiting_frame || self.control.is_none(),
            server_time: self.clock.time,
            epoch: self.epoch,
        }
    }

    fn hold_clock(&mut self) {
        self.clock.ut = self.world.ut;
        self.clock.time = self.now;
        self.pending.clock = true;
    }

    /// Record what the resource simulation changed, for both channels.
    fn note_changed(&mut self, changes: resources::ChangeSet) {
        for (vessel, c) in changes {
            if !c.tanks.is_empty() {
                self.pending.tanks_changed(vessel, c.tanks);
            }
            if !c.power.is_empty() {
                self.pending.power_changed(vessel, c.power);
            }
            if !c.output.is_empty() {
                self.out_parts.entry(vessel).or_default().extend(c.output);
            }
            if c.summary {
                self.pending.summary.insert(vessel);
            }
        }
    }

    /// Bring the resource simulations in line with the world: new and
    /// restructured vessels, changed demands and orbits.
    fn solve_dirty(&mut self) {
        let changes = self.sims.sync(&mut self.world, &self.bodies);
        self.note_changed(changes);
    }

    fn flush_topics(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        let mut results = std::mem::take(&mut self.topic_results);
        if pending.is_empty() && results.is_empty() {
            return;
        }
        let clock = self.clock_frame();
        for (&conn, state) in &self.topic_conns {
            let mut events = topics::frames(&self.world, &clock, state, &pending);
            // §8: a command's effect comes before its result.
            for (_, r) in results.iter().filter(|(c, _)| *c == conn) {
                events.push(tp::ServerEvent { kind: Some(tp::server_event::Kind::Result(r.clone())) });
            }
            if !events.is_empty() {
                self.out.topics.push((conn, tp::ServerMessage { events }));
            }
        }
        results.clear();
    }

    fn reply(&mut self, origin: Origin, outcome: Outcome) {
        match origin {
            Origin::Control(conn, id) => self.out.control.push((
                conn,
                s2c(cp::server_to_client::Kind::Result(cp::CommandResult {
                    id,
                    status: outcome.status as i32,
                    message: outcome.message,
                    vessel: outcome.vessel,
                    install: outcome.install,
                })),
            )),
            Origin::Topic(conn, id) => self.topic_results.push((
                conn,
                tp::CommandResult { id, status: topic_status(outcome.status) as i32, message: outcome.message },
            )),
        }
    }

    fn send_control(&mut self, kind: cp::server_to_client::Kind) {
        if let Some(conn) = self.control {
            self.out.control.push((conn, s2c(kind)));
        }
    }

    /// Tell the control client the scene (if it changed, or `force`) and the
    /// desired world for it (architecture §7).
    fn send_desired_world(&mut self, force_scene: bool) {
        if self.control.is_none() {
            return;
        }
        let scene = self.world.scene;
        if force_scene || self.client_scene != Some(scene) {
            self.client_scene = Some(scene);
            self.send_control(cp::server_to_client::Kind::EnterScene(cp::EnterScene {
                scene: scene_to_control(scene) as i32,
            }));
        }
        let ut = self.world.ut;
        let mut reconcile = cp::Reconcile {
            epoch: self.epoch,
            ut,
            active_vessel: self.world.active_vessel,
            last_separation: self.last_separation,
            ..Default::default()
        };
        self.client_active = Some(self.world.active_vessel);
        if scene != Scene::Flight {
            // Nothing is materialised outside flight: there is no joint
            // left for the client to break.
            self.pending_separations.clear();
        }
        // STUB: every vessel is in the bubble while in flight, and none is
        // otherwise. Proximity is not computed.
        for v in self.world.vessels.values() {
            if scene == Scene::Flight {
                let definition = save::vessel_to_proto(v, ut);
                reconcile.vessels.push(cp::DesiredVessel {
                    vessel: v.id,
                    structure_hash: definition.structure_hash.clone(),
                    definition: Some(definition),
                    kinematics: Some(kinematics_to_proto(&v.kinematics)),
                    orbit: v.orbit.as_ref().map(orbit_to_proto),
                    throttle: v.throttle,
                    outputs: v.parts.iter().map(|p| part_output(p, ut)).collect(),
                });
                self.out_full.insert(v.id);
            } else {
                reconcile.ghosts.push(cp::GhostVessel {
                    vessel: v.id,
                    name: v.name.clone(),
                    orbit: v.orbit.as_ref().map(orbit_to_proto),
                });
            }
        }
        self.send_control(cp::server_to_client::Kind::Reconcile(reconcile));
    }

    /// Replace the world with one from another timeline: load, quickload,
    /// revert, new game.
    fn replace_world(&mut self, world: World) {
        self.world = world;
        self.sims.clear();
        self.epoch = self.epoch.wrapping_add(1).max(1);
        self.pending = Pending { reset: true, ..Default::default() };
        self.out_full.clear();
        self.out_parts.clear();
        // Directives of the timeline that is gone; the client drops them too.
        self.pending_separations.clear();
        self.split_from.clear();
        self.awaiting_frame = self.control.is_some();
        self.clock.ut = self.world.ut;
        self.clock.time = self.now;
        // A save waiting for a snapshot was a save of the world that is gone.
        for s in std::mem::take(&mut self.pending_saves) {
            self.reply(s.origin, Outcome::new(cp::Status::Unavailable, "the game was reloaded before the save completed"));
        }
        self.solve_dirty();
        self.send_desired_world(true);
    }

    fn save_path(&self, name: &str) -> PathBuf {
        self.cfg.data_dir.join("saves").join(format!("{name}.nvs"))
    }

    fn write_save(&self, name: &str) -> Outcome {
        let path = self.save_path(name);
        match save::write_atomic(&path, &save::encode(&self.world)) {
            Ok(()) => {
                log::info!(target: "save", "saved {} at UT {:.3}", path.display(), self.world.ut);
                Outcome::ok()
            }
            Err(e) => {
                log::error!(target: "save", "saving {} failed: {e}", path.display());
                Outcome::new(cp::Status::Internal, format!("could not save: {e}"))
            }
        }
    }

    // ---- Game operations, shared by both channels --------------------------

    /// Save now, or ask the client for the kinematic snapshot first
    /// (architecture §8) and answer when it arrives.
    fn op_save(&mut self, name: &str, origin: Origin) {
        if !save::valid_name(name) {
            self.reply(origin, Outcome::new(cp::Status::InvalidArgument, "save names are letters, digits, spaces, - and _"));
            return;
        }
        let needs_snapshot =
            self.control.is_some() && self.world.scene == Scene::Flight && !self.world.vessels.is_empty();
        if !needs_snapshot {
            let outcome = self.write_save(name);
            self.reply(origin, outcome);
            return;
        }
        let snapshot = self.next_snapshot;
        self.next_snapshot = self.next_snapshot.wrapping_add(1).max(1);
        self.pending_saves.push(PendingSave { snapshot, name: name.to_string(), origin });
        self.send_control(cp::server_to_client::Kind::SnapshotRequest(cp::SnapshotRequest { id: snapshot }));
    }

    fn op_load(&mut self, name: &str) -> Outcome {
        if !save::valid_name(name) {
            return Outcome::new(cp::Status::InvalidArgument, "save names are letters, digits, spaces, - and _");
        }
        let path = self.save_path(name);
        match save::read_with(&self.catalog, &path) {
            Ok(world) => {
                log::info!(target: "save", "loaded {} (UT {:.3}, {} vessels)", path.display(), world.ut, world.vessels.len());
                self.replace_world(world);
                Outcome::ok()
            }
            Err(save::SaveError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                Outcome::new(cp::Status::Unavailable, format!("there is no save named {name:?}"))
            }
            Err(e) => {
                log::error!(target: "save", "loading {} failed: {e}", path.display());
                Outcome::new(cp::Status::Internal, format!("could not load {name:?}: {e}"))
            }
        }
    }

    fn op_restore(&mut self, snapshot: Option<Vec<u8>>, what: &str, scene: Option<Scene>) -> Outcome {
        let Some(bytes) = snapshot else {
            return Outcome::new(cp::Status::Unavailable, format!("there is no {what} to revert to"));
        };
        match save::decode_with(&self.catalog, &bytes) {
            Ok(mut world) => {
                if let Some(scene) = scene {
                    world.scene = scene;
                }
                self.replace_world(world);
                Outcome::ok()
            }
            Err(e) => Outcome::new(cp::Status::Internal, format!("could not revert: {e}")),
        }
    }

    /// The player asked to fly `vessel`, from KSP or from the UI. The
    /// server grants it: the choice of active vessel is its own.
    fn op_switch_to(&mut self, vessel: VesselId) -> Outcome {
        if !self.world.vessels.contains_key(&vessel) {
            return Outcome::new(cp::Status::UnknownTarget, format!("no vessel {vessel}"));
        }
        if self.world.active_vessel != vessel {
            self.world.active_vessel = vessel;
            self.pending.session = true;
            // STUB: every vessel is in the bubble while in flight, so the
            // desired world does not change and the directive is enough.
            // With proximity, a switch to a vessel outside the bubble sends
            // the new desired world first.
            self.tell_active();
        }
        Outcome::ok()
    }

    /// Tell the control client which vessel is active, if that is not what
    /// it was last told (proto/nova_control.proto, SetActiveVessel). Only
    /// in flight: elsewhere nothing is flown, and the desired world for the
    /// flight scene will say.
    fn tell_active(&mut self) {
        let active = self.world.active_vessel;
        if self.control.is_none() || self.world.scene != Scene::Flight || self.client_active == Some(active) {
            return;
        }
        self.client_active = Some(active);
        self.send_control(cp::server_to_client::Kind::SetActiveVessel(cp::SetActiveVessel { vessel: active }));
    }

    /// The active vessel `ended`: choose the one the player flies now.
    fn choose_active_after(&mut self, ended: VesselId) {
        let pieces: BTreeSet<VesselId> = self
            .world
            .vessels
            .keys()
            .copied()
            .filter(|id| {
                // Walk up the splits; a vessel is split from an older one,
                // so the walk ends.
                let mut at = *id;
                while let Some(from) = self.split_from.get(&at).copied() {
                    if from == ended {
                        return true;
                    }
                    at = from;
                }
                false
            })
            .collect();
        let chosen = world::choose_active(&self.world, &pieces);
        self.world.active_vessel = chosen;
        self.pending.session = true;
        match self.world.vessels.get(&chosen) {
            Some(v) => log::info!(
                target: "control",
                "active vessel {ended} ended; vessel {chosen} is active now ({}, {}, {:.0} kg)",
                if pieces.contains(&chosen) { "a piece of it" } else { "another vessel" },
                if v.controllable() { "controllable" } else { "not controllable" },
                v.mass(self.world.ut)
            ),
            None => log::info!(target: "control", "active vessel {ended} ended and no vessel is left: none is active"),
        }
    }

    fn op_remove_vessel(&mut self, vessel: VesselId) -> Outcome {
        let was_active = self.world.active_vessel == vessel;
        match self.world.remove_vessel(vessel) {
            Ok(_) => {
                self.forget_vessel(vessel, tp::AbsentReason::Destroyed, 0);
                if was_active {
                    self.choose_active_after(vessel);
                }
                self.send_desired_world(false);
                Outcome::ok()
            }
            Err(e) => e.into(),
        }
    }

    fn forget_vessel(&mut self, vessel: VesselId, reason: tp::AbsentReason, successor: VesselId) {
        self.pending.removed.insert(vessel, (reason, successor));
        self.pending.upserted.remove(&vessel);
        self.out_full.remove(&vessel);
        self.out_parts.remove(&vessel);
    }

    // ---- Control channel ---------------------------------------------------

    fn reject_control(&mut self, conn: ConnId, reason: cp::RejectReason, message: String) {
        log::warn!(target: "control", "rejecting connection {conn}: {message}");
        self.out.control.push((
            conn,
            s2c(cp::server_to_client::Kind::Reject(cp::Reject {
                reason: reason as i32,
                message,
                protocol: cp::PROTOCOL,
                build: self.cfg.build.clone(),
            })),
        ));
        self.drop_control(conn);
    }

    fn drop_control(&mut self, conn: ConnId) {
        self.control_unwelcomed.remove(&conn);
        self.out.close_control.push(conn);
        if self.control == Some(conn) {
            self.on_control_closed(conn);
        }
    }

    fn on_control_closed(&mut self, conn: ConnId) {
        self.control_unwelcomed.remove(&conn);
        if self.control != Some(conn) {
            return;
        }
        log::info!(target: "control", "control client {conn} disconnected");
        self.control = None;
        self.client_scene = None;
        self.client_active = None;
        self.awaiting_frame = false;
        self.pending_separations.clear();
        self.hold_clock();
        for s in std::mem::take(&mut self.pending_saves) {
            self.reply(s.origin, Outcome::new(cp::Status::Unavailable, "KSP disconnected before the save completed"));
        }
    }

    fn on_control(&mut self, conn: ConnId, msg: cp::ClientToServer) {
        use cp::client_to_server::Kind;
        let Some(kind) = msg.kind else {
            log::warn!(target: "control", "connection {conn} sent an empty message; closing it");
            self.drop_control(conn);
            return;
        };
        if let Kind::Hello(hello) = kind {
            self.on_control_hello(conn, hello);
            return;
        }
        if self.control != Some(conn) {
            log::warn!(target: "control", "connection {conn} sent a message before Hello; closing it");
            self.drop_control(conn);
            return;
        }
        match kind {
            Kind::Hello(_) => {}
            Kind::Frame(frame) => self.on_frame(conn, frame),
            Kind::Command(cmd) => self.on_control_command(conn, cmd),
            Kind::Goodbye(_) => {
                log::info!(target: "control", "control client said goodbye");
                self.out.goodbye = true;
                self.drop_control(conn);
            }
        }
    }

    fn on_control_hello(&mut self, conn: ConnId, hello: cp::Hello) {
        if !self.control_unwelcomed.contains(&conn) {
            log::warn!(target: "control", "connection {conn} sent a second Hello; closing it");
            self.drop_control(conn);
            return;
        }
        if hello.protocol != cp::PROTOCOL {
            let message = format!(
                "nova-server speaks control protocol {}, the mod speaks {}. Reinstall Nova.",
                cp::PROTOCOL,
                hello.protocol
            );
            return self.reject_control(conn, cp::RejectReason::ProtocolMismatch, message);
        }
        if !self.cfg.dev && hello.token != self.cfg.token {
            return self.reject_control(conn, cp::RejectReason::BadToken, "wrong token".into());
        }
        if !self.cfg.dev && !hello.build.is_empty() && !self.cfg.build.is_empty() && hello.build != self.cfg.build {
            let message = format!(
                "nova-server is build {}, the mod is build {}. Reinstall Nova.",
                self.cfg.build, hello.build
            );
            return self.reject_control(conn, cp::RejectReason::BuildMismatch, message);
        }
        if self.control.is_some() {
            return self.reject_control(conn, cp::RejectReason::Busy, "another KSP client is connected".into());
        }
        log::info!(target: "control", "control client {conn} connected: {:?} build {:?}", hello.client, hello.build);
        self.control_unwelcomed.remove(&conn);
        self.control = Some(conn);
        self.client_scene = None;
        self.client_active = None;
        // UT is held until the client's first frame says where it is.
        self.awaiting_frame = true;
        self.hold_clock();
        self.send_control(cp::server_to_client::Kind::Welcome(cp::Welcome {
            protocol: cp::PROTOCOL,
            build: self.cfg.build.clone(),
            instance: self.cfg.instance.clone(),
            topics_url: self.cfg.topics_url.clone(),
            topics_token: self.cfg.token.clone(),
            log_path: self.cfg.log_path.clone(),
        }));
        self.send_desired_world(true);
    }

    fn observe_clock(&mut self, ut: f64, nominal: f64, paused: bool) {
        let nominal = if nominal.is_finite() && nominal >= 0.0 { nominal } else { self.clock.nominal };
        let c = &mut self.clock;
        let mut changed = self.awaiting_frame || c.paused != paused || c.nominal != nominal;
        self.awaiting_frame = false;
        if c.nominal != nominal {
            c.nominal = nominal;
            c.rate = nominal;
        }
        if !changed {
            let elapsed = self.now - c.time;
            let predicted = if c.paused { c.ut } else { c.ut + c.rate * elapsed };
            if (predicted - ut).abs() > CLOCK_TOLERANCE * c.rate.max(1.0) {
                changed = true;
                // KSP does not hold its nominal rate under load: report the
                // rate actually observed, once there is enough to measure.
                if !paused && elapsed >= 0.5 {
                    let observed = (ut - c.ut) / elapsed;
                    if observed.is_finite() && observed > 0.0 {
                        c.rate = observed;
                    }
                }
            }
        }
        if changed {
            c.ut = ut;
            c.time = self.now;
            c.paused = paused;
            self.pending.clock = true;
        }
    }

    fn on_frame(&mut self, conn: ConnId, frame: cp::FrameInput) {
        if frame.epoch != self.epoch {
            // From before a load or revert the client has not caught up with.
            self.out.control.push((
                conn,
                s2c(cp::server_to_client::Kind::Frame(cp::FrameOutput {
                    seq: frame.seq,
                    epoch: self.epoch,
                    stale: true,
                    simulated_through_ut: self.world.ut,
                    ..Default::default()
                })),
            ));
            return;
        }

        // KSP is the time master: advance the world to the frame's UT.
        let from = self.world.ut;
        if frame.ut.is_finite() && frame.ut >= from && frame.ut <= MAX_UT {
            let changes = self.sims.advance(&mut self.world, frame.ut);
            self.note_changed(changes);
        } else {
            log::warn!(target: "control", "frame {} has UT {} but the world is at {from}; not advancing", frame.seq, frame.ut);
        }
        self.observe_clock(self.world.ut, frame.warp_rate, frame.paused);

        for vi in &frame.vessels {
            let Some(v) = self.world.vessels.get_mut(&vi.vessel) else {
                log::debug!(target: "control", "frame {} reports unknown vessel {}", frame.seq, vi.vessel);
                continue;
            };
            if let Some(k) = vi.kinematics.as_ref().and_then(|k| kinematics_from_proto(k, v.kinematics.situation)) {
                v.kinematics = k;
            }
            if vi.static_pressure_kpa.is_finite() {
                v.static_pressure_kpa = vi.static_pressure_kpa.max(0.0);
            }
        }

        // Separations the client had not carried out when it sent this
        // frame: it described the vessel as one, so the piece is still
        // where it rigidly was.
        for note in &frame.separation_notes {
            log::info!(target: "control", "separation {}: {}", note.id, note.note.chars().take(300).collect::<String>());
        }
        self.pending_separations.retain(|p| p.id > frame.separations_applied);
        self.hold_separated();

        if let Some(controls) = &frame.controls {
            let target = if controls.vessel != 0 { controls.vessel } else { self.world.active_vessel };
            if let Some(v) = self.world.vessels.get_mut(&target) {
                if controls.throttle.is_finite() {
                    let throttle = controls.throttle.clamp(0.0, 1.0);
                    if throttle != v.throttle {
                        v.throttle = throttle;
                        v.dirty = true;
                    }
                }
            }
        }

        let event_results: Vec<cp::EventResult> = frame.events.iter().map(|e| self.on_event(e)).collect();

        for snapshot in &frame.snapshots {
            self.on_snapshot(snapshot);
        }
        // A snapshot from before a separation was carried out has no entry
        // for the new vessel either.
        self.hold_separated();

        self.solve_dirty();

        // What changed for the client since the last FrameOutput.
        let ut = self.world.ut;
        let full = std::mem::take(&mut self.out_full);
        let parts = std::mem::take(&mut self.out_parts);
        let mut vessels = Vec::new();
        for v in self.world.vessels.values() {
            let is_full = full.contains(&v.id);
            let changed = parts.get(&v.id);
            if !is_full && changed.is_none() {
                continue;
            }
            vessels.push(cp::VesselOutput {
                vessel: v.id,
                full: is_full,
                parts: v
                    .parts
                    .iter()
                    .filter(|p| is_full || changed.is_some_and(|c| c.contains(&p.id)))
                    .map(|p| part_output(p, ut))
                    .collect(),
            });
        }
        self.out.control.push((
            conn,
            s2c(cp::server_to_client::Kind::Frame(cp::FrameOutput {
                seq: frame.seq,
                epoch: self.epoch,
                stale: false,
                simulated_through_ut: self.sims.simulated_through().map_or(ut, |t| t.min(ut)),
                vessels,
                event_results,
            })),
        ));
    }

    /// Keep every vessel of a pending separation at its rest pose relative
    /// to the vessel it was separated from, oldest first (a piece of a
    /// piece follows its own parent).
    fn hold_separated(&mut self) {
        for p in &self.pending_separations {
            let Some(k) = self.world.vessels.get(&p.original).map(|v| world::carried(&v.kinematics, &p.pose)) else {
                continue;
            };
            if let Some(v) = self.world.vessels.get_mut(&p.new) {
                v.kinematics = k;
            }
        }
    }

    /// Whether `vessel` is one the server has separated by a directive the
    /// client has not yet carried out: what the client says about its
    /// structure is about a vessel that is no longer that.
    fn superseded(&self, vessel: VesselId) -> Option<u32> {
        self.pending_separations.iter().find(|p| p.original == vessel || p.new == vessel).map(|p| p.id)
    }

    fn identity(&self, vessel: VesselId) -> Option<cp::VesselIdentity> {
        let v = self.world.vessels.get(&vessel)?;
        Some(cp::VesselIdentity {
            vessel,
            structure_hash: save::structure_hash(v),
            root_part: v.root(),
            parts: v.part_ids(),
        })
    }

    /// Bookkeeping after `original` shed parts into `new` vessels.
    fn after_split(&mut self, original: VesselId, before: &[PartId], new: &[VesselId]) -> Vec<cp::VesselIdentity> {
        let mut identities = Vec::new();
        if let Some(v) = self.world.vessels.get(&original) {
            let departed: Vec<PartId> = before.iter().copied().filter(|p| v.part(*p).is_none()).collect();
            self.pending.structure.insert(original);
            self.pending.parts_removed(original, &departed);
            self.out_full.insert(original);
            identities.extend(self.identity(original));
        }
        for &id in new {
            self.split_from.insert(id, original);
            self.pending.upserted.insert(id);
            self.out_full.insert(id);
            identities.extend(self.identity(id));
        }
        identities
    }

    fn on_event(&mut self, event: &cp::Event) -> cp::EventResult {
        use cp::event::Kind;
        let fail = |o: Outcome| cp::EventResult { status: o.status as i32, message: o.message, vessels: vec![] };
        let ok = |vessels: Vec<cp::VesselIdentity>| cp::EventResult {
            status: cp::Status::Ok as i32,
            message: String::new(),
            vessels,
        };
        let Some(kind) = &event.kind else {
            return fail(Outcome::new(cp::Status::InvalidArgument, "empty event"));
        };
        // Structure events and directives can cross on the wire: see "Who
        // changes a vessel's structure" in proto/nova_control.proto.
        let named: &[VesselId] = match kind {
            Kind::PartDestroyed(e) => &[e.vessel],
            Kind::VesselSplit(e) => &[e.vessel],
            Kind::VesselsDocked(e) => &[e.a, e.b],
            Kind::VesselDestroyed(e) => &[e.vessel],
            _ => &[],
        };
        if let Some((vessel, id)) = named.iter().find_map(|v| self.superseded(*v).map(|id| (*v, id))) {
            log::info!(target: "control", "an event about vessel {vessel} crossed separation {id}; not applied");
            return fail(Outcome::new(
                cp::Status::Superseded,
                format!("vessel {vessel} was separated by directive {id}, which this event does not know of"),
            ));
        }
        match kind {
            Kind::PartDestroyed(e) => {
                let before = self.world.vessels.get(&e.vessel).map(|v| v.part_ids()).unwrap_or_default();
                let was_active = self.world.active_vessel == e.vessel;
                match self.world.destroy_part(e.vessel, e.part) {
                    Ok(true) => ok(self.after_split(e.vessel, &before, &[])),
                    Ok(false) => {
                        self.forget_vessel(e.vessel, tp::AbsentReason::Destroyed, 0);
                        if was_active {
                            self.choose_active_after(e.vessel);
                        }
                        ok(vec![])
                    }
                    Err(err) => {
                        // A protocol error for this event: the client is to
                        // say where every surviving piece went.
                        log::warn!(target: "control", "PartDestroyed(vessel {}, part {}) refused: {err}", e.vessel, e.part);
                        fail(err.into())
                    }
                }
            }
            Kind::VesselSplit(e) => {
                let before = self.world.vessels.get(&e.vessel).map(|v| v.part_ids()).unwrap_or_default();
                let fallback =
                    self.world.vessels.get(&e.vessel).map_or(Situation::Flying, |v| v.kinematics.situation);
                let sets: Vec<(Vec<PartId>, Option<Kinematics>)> = e
                    .new_vessels
                    .iter()
                    .map(|s| (s.parts.clone(), s.kinematics.as_ref().and_then(|k| kinematics_from_proto(k, fallback))))
                    .collect();
                if sets.is_empty() {
                    return fail(Outcome::new(cp::Status::InvalidArgument, "a split with no part sets"));
                }
                match self.world.split(e.vessel, &sets) {
                    Ok(new) => ok(self.after_split(e.vessel, &before, &new)),
                    Err(err) => fail(err.into()),
                }
            }
            Kind::VesselsDocked(e) => {
                let arriving = self.world.vessels.get(&e.b).map(|v| v.part_ids()).unwrap_or_default();
                let active_before = self.world.active_vessel;
                match self.world.dock(e.a, e.port_a, e.b, e.port_b) {
                    Ok(()) => {
                        self.forget_vessel(e.b, tp::AbsentReason::Merged, e.a);
                        self.pending.structure.insert(e.a);
                        self.pending.tanks_changed(e.a, arriving.iter().copied());
                        self.pending.power_changed(e.a, arriving);
                        self.out_full.insert(e.a);
                        if self.world.active_vessel != active_before {
                            self.pending.session = true;
                        }
                        ok(self.identity(e.a).into_iter().collect())
                    }
                    Err(err) => fail(err.into()),
                }
            }
            Kind::OnRails(e) => {
                let ut = self.world.ut;
                let Some(v) = self.world.vessels.get_mut(&e.vessel) else {
                    return fail(WorldError::UnknownVessel(e.vessel).into());
                };
                let Some(k) = e.kinematics.as_ref().and_then(|k| kinematics_from_proto(k, v.kinematics.situation))
                else {
                    return fail(Outcome::new(cp::Status::InvalidArgument, "OnRails without a finite state vector"));
                };
                v.kinematics = k;
                let mu = self.bodies.bodies().iter().find(|b| b.id.0 == k.body).map(|b| b.mu);
                let Some(mu) = mu else {
                    return fail(Outcome::new(cp::Status::InvalidArgument, format!("no body {}", k.body)));
                };
                // A vessel sitting on the ground has no orbit worth the name;
                // it is on rails all the same.
                let Some(elements) = orbit::from_state(mu, k.position, k.velocity, ut) else {
                    return fail(Outcome::new(cp::Status::InvalidArgument, "the state vector has no orbit"));
                };
                let o = Orbit { body: k.body, elements };
                v.orbit = Some(o);
                v.dirty = true;
                let msg = cp::SetOrbit { vessel: e.vessel, orbit: Some(orbit_to_proto(&o)) };
                self.send_control(cp::server_to_client::Kind::SetOrbit(msg));
                ok(vec![])
            }
            Kind::OffRails(e) => match self.world.vessels.get_mut(&e.vessel) {
                Some(v) => {
                    v.orbit = None;
                    v.dirty = true;
                    ok(vec![])
                }
                None => fail(WorldError::UnknownVessel(e.vessel).into()),
            },
            Kind::SituationChanged(e) => {
                let Some(s) = situation_from_proto(e.situation) else {
                    return fail(Outcome::new(cp::Status::InvalidArgument, "unknown situation"));
                };
                match self.world.vessels.get_mut(&e.vessel) {
                    Some(v) => {
                        v.kinematics.situation = s;
                        ok(vec![])
                    }
                    None => fail(WorldError::UnknownVessel(e.vessel).into()),
                }
            }
            Kind::VesselDestroyed(e) => {
                let was_active = self.world.active_vessel == e.vessel;
                match self.world.remove_vessel(e.vessel) {
                    Ok(_) => {
                        self.forget_vessel(e.vessel, tp::AbsentReason::Destroyed, 0);
                        if was_active {
                            self.choose_active_after(e.vessel);
                        }
                        ok(vec![])
                    }
                    Err(err) => fail(err.into()),
                }
            }
            Kind::CrewEva(_) | Kind::CrewBoard(_) | Kind::CrewTransfer(_) => {
                fail(Outcome::new(cp::Status::Unimplemented, "crew events are not implemented"))
            }
        }
    }

    fn on_snapshot(&mut self, snapshot: &cp::Snapshot) {
        for vs in &snapshot.vessels {
            let Some(v) = self.world.vessels.get_mut(&vs.vessel) else { continue };
            if let Some(k) = vs.kinematics.as_ref().and_then(|k| kinematics_from_proto(k, v.kinematics.situation)) {
                v.kinematics = k;
            }
            v.part_kinematics = vs
                .parts
                .iter()
                .filter(|p| v.parts.iter().any(|x| x.id == p.part))
                .filter_map(|p| {
                    Some(PartKinematics {
                        part: p.part,
                        position: arr3(&p.position)?,
                        velocity: arr3(&p.velocity)?,
                        rotation: p.rotation.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |q| [q.x, q.y, q.z, q.w]),
                    })
                })
                .collect();
        }
        let (ready, waiting): (Vec<PendingSave>, Vec<PendingSave>) =
            std::mem::take(&mut self.pending_saves).into_iter().partition(|s| s.snapshot == snapshot.id);
        self.pending_saves = waiting;
        for s in ready {
            let outcome = self.write_save(&s.name);
            self.reply(s.origin, outcome);
        }
    }

    fn on_control_command(&mut self, conn: ConnId, cmd: cp::Command) {
        use cp::command::Op;
        let origin = Origin::Control(conn, cmd.id);
        let Some(op) = cmd.op else {
            self.reply(origin, Outcome::new(cp::Status::InvalidArgument, "command without an operation"));
            return;
        };
        let outcome = match op {
            Op::NewGame(_) | Op::LoadGame(_) | Op::Launch(_) if self.refusal().is_some() => {
                Outcome::new(cp::Status::Refused, self.refusal().unwrap_or_default())
            }
            Op::NewGame(g) => {
                self.launch_snapshot = None;
                self.prelaunch_snapshot = None;
                let title = if g.title.is_empty() { "Nova" } else { g.title.as_str() };
                self.replace_world(World::new(title));
                Outcome::ok()
            }
            Op::LoadGame(g) => {
                let outcome = self.op_load(&g.name);
                if outcome.status == cp::Status::Ok {
                    self.launch_snapshot = None;
                    self.prelaunch_snapshot = None;
                }
                outcome
            }
            Op::Quicksave(_) => return self.op_save(QUICKSAVE, origin),
            Op::SaveAs(s) => return self.op_save(&s.name, origin),
            Op::Quickload(_) => self.op_load(QUICKSAVE),
            Op::RequestScene(r) => match scene_from_control(r.scene) {
                Some(scene) => {
                    if self.world.scene != scene {
                        self.world.scene = scene;
                        self.pending.session = true;
                    }
                    self.send_desired_world(true);
                    Outcome::ok()
                }
                None => Outcome::new(cp::Status::InvalidArgument, "unknown scene"),
            },
            Op::Launch(l) => self.op_launch(&l),
            Op::RevertToLaunch(_) => self.op_restore(self.launch_snapshot.clone(), "launch", None),
            Op::RevertToEditor(_) => self.op_restore(self.prelaunch_snapshot.clone(), "editor session", Some(Scene::Editor)),
            Op::Recover(r) => self.op_remove_vessel(r.vessel),
            Op::Terminate(t) => self.op_remove_vessel(t.vessel),
            Op::SwitchTo(s) => self.op_switch_to(s.vessel),
            Op::Stage(_) => self.op_stage(),
            Op::ReportInstall(r) => self.op_report_install(r),
            Op::OpenCraft(_)
            | Op::NewCraft(_)
            | Op::StructureChanged(_)
            | Op::Undo(_)
            | Op::Redo(_)
            | Op::SaveCraft(_)
            | Op::ListCrafts(_) => Outcome::new(cp::Status::Unimplemented, "the editor is not implemented"),
        };
        self.reply(origin, outcome);
    }

    fn op_launch(&mut self, launch: &cp::Launch) -> Outcome {
        let Some(craft) = self.catalog.craft(&launch.craft) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no craft named {:?}", launch.craft));
        };
        let kinematics = self
            .catalog
            .site(&launch.site)
            .and_then(|site| world::launch_site(&self.bodies, site, craft.root_height, self.world.ut));
        let Some(kinematics) = kinematics else {
            return Outcome::new(cp::Status::Unavailable, "the catalogue has no launch site");
        };
        let prelaunch = save::encode(&self.world);
        let id = match self.world.launch_from(&self.catalog, &launch.craft, kinematics) {
            Ok(id) => id,
            Err(e) => return e.into(),
        };
        self.prelaunch_snapshot = Some(prelaunch);
        self.world.active_vessel = id;
        self.world.scene = Scene::Flight;
        self.launch_snapshot = Some(save::encode(&self.world));
        self.pending.upserted.insert(id);
        self.pending.session = true;
        self.send_desired_world(false);
        Outcome { vessel: id, ..Outcome::ok() }
    }

    /// Why no game may start, if none may: a definition file is wrong, or
    /// the client's last report could not be used.
    fn refusal(&self) -> Option<String> {
        const SHOWN: usize = 4;
        let problems = self.catalog.problems();
        if problems.is_empty() {
            return self.install_failure.clone();
        }
        let mut message =
            format!("Nova's definitions ({}) are wrong: {}", self.catalog.origin(), problems.iter().take(SHOWN).cloned().collect::<Vec<_>>().join("; "));
        if problems.len() > SHOWN {
            message.push_str(&format!("; and {} more (see the server log)", problems.len() - SHOWN));
        }
        Some(message)
    }

    /// The client's report of what KSP loaded (proto/nova_control.proto,
    /// "What a part is"): its parts and their attach nodes, the bodies and
    /// the launch sites. The answer names the parts the server simulates.
    fn op_report_install(&mut self, report: cp::ReportInstall) -> Outcome {
        if !self.world.vessels.is_empty() {
            return Outcome::new(cp::Status::Refused, "the install cannot be reported while the world holds vessels");
        }
        let failed = |core: &mut Core, status: cp::Status, what: &str, problems: Vec<String>| -> Outcome {
            for p in &problems {
                log::error!(target: "install", "{p}");
            }
            const SHOWN: usize = 4;
            let mut message = format!("{what}: {}", problems.iter().take(SHOWN).cloned().collect::<Vec<_>>().join("; "));
            if problems.len() > SHOWN {
                message.push_str(&format!("; and {} more (see the server log)", problems.len() - SHOWN));
            }
            core.install_failure = Some(message.clone());
            Outcome { install: Some(cp::InstallCheck { problems, ..Default::default() }), ..Outcome::new(status, message) }
        };
        const MAX_PARTS: usize = 100_000;
        if report.parts.len() > MAX_PARTS || report.launch_sites.len() > MAX_PARTS {
            return failed(self, cp::Status::InvalidArgument, "KSP's report is not usable", vec!["the report is too large".into()]);
        }
        let bodies = match crate::catalog::bodies_from_proto(&report.bodies) {
            Ok(bodies) => bodies,
            Err(why) => return failed(self, cp::Status::InvalidArgument, "KSP's report is not usable", vec![format!("KSP's body table is not usable: {why}")]),
        };
        let indices = bodies.iter().map(|b| b.id.0).collect();
        if let Err(problems) = self.catalog.accept_report(&report.parts, &report.launch_sites, &indices) {
            let what = if self.catalog.problems().is_empty() {
                "KSP's report is not usable".to_string()
            } else {
                format!("Nova's definitions ({}) are wrong", self.catalog.origin())
            };
            return failed(self, cp::Status::Refused, &what, problems);
        }
        let simulated: Vec<cp::SimulatedPart> = self
            .catalog
            .parts()
            .map(|p| cp::SimulatedPart {
                name: p.name.clone(),
                command: p.command,
                thrust_transform: p.engine.as_ref().map(|e| e.thrust_transform.clone()).unwrap_or_default(),
            })
            .collect();
        // Not a refusal: the definition is left out and the game goes on.
        for warning in self.catalog.warnings() {
            log::warn!(target: "install", "{warning}");
        }
        log::info!(
            target: "install",
            "KSP reported {} parts with their attach nodes: {} simulated from the definitions in {} ({} stand-ins, {} not in use), {} crafts; {} bodies from KSP",
            report.parts.len(),
            simulated.len(),
            self.catalog.origin(),
            self.catalog.parts().filter(|p| p.stand_in).count(),
            self.catalog.warnings().len(),
            self.catalog.crafts().count(),
            bodies.len()
        );
        self.bodies = nova_sim::Ephemeris::new(bodies);
        self.install_failure = None;
        // Snapshots to revert to were built on the old bodies.
        self.launch_snapshot = None;
        self.prelaunch_snapshot = None;
        Outcome {
            install: Some(cp::InstallCheck { parts: simulated, warnings: self.catalog.warnings().to_vec(), problems: vec![] }),
            ..Outcome::ok()
        }
    }

    /// Fire the active vessel's next stage. Engines ignite; for each
    /// decoupler the server separates the vessel here and now, and tells
    /// the client what to do and what the result is.
    fn op_stage(&mut self) -> Outcome {
        let id = self.world.active_vessel;
        let Some(v) = self.world.vessels.get_mut(&id) else {
            return Outcome::new(cp::Status::Refused, "there is no active vessel");
        };
        if v.stages.is_empty() {
            return Outcome::new(cp::Status::Refused, "nothing left to stage");
        }
        let stage = v.stages.remove(0);
        let mut decouplers = Vec::new();
        for part_id in stage {
            let Some(part) = v.part_mut(part_id) else { continue };
            if part.is_decoupler() {
                decouplers.push(part_id);
            }
            if part.def().is_some_and(|d| d.engine.is_some()) && !part.ignited {
                part.ignited = true;
                v.dirty = true;
            }
        }
        for part in decouplers {
            self.separate_at(part);
        }
        Outcome::ok()
    }

    /// Separate the vessel holding `part` at the joint between `part` and
    /// its parent: the server's own decision (staging now; undocking and
    /// action groups later come through here too). The world is split
    /// before anything is sent, and the directive carries the result.
    fn separate_at(&mut self, part: PartId) {
        // An earlier separation in the same stage may have moved it.
        let Some(vessel) = self.world.find_part(part) else { return };
        let Some(v) = self.world.vessels.get(&vessel) else { return };
        if v.root() == part {
            log::info!(target: "control", "decoupler {part} is the root of vessel {vessel}: nothing to separate it from");
            return;
        }
        let impulse = v.part(part).and_then(|p| p.def()).and_then(|d| d.decoupler.as_ref()).map_or(0.0, |d| d.ejection_impulse);
        let Some(pose) = world::relative_pose(v, part) else { return };
        let before = v.part_ids();
        let new = match self.world.separate(vessel, part) {
            Ok(new) => new,
            Err(e) => {
                log::error!(target: "control", "could not separate vessel {vessel} at part {part}: {e}");
                return;
            }
        };
        let result = self.after_split(vessel, &before, &[new]);
        self.last_separation = self.last_separation.wrapping_add(1).max(1);
        let id = self.last_separation;
        log::info!(target: "control", "separation {id}: vessel {vessel} at part {part}; the piece is vessel {new}");
        if self.control.is_some() && self.world.scene == Scene::Flight {
            self.pending_separations.push(PendingSeparation { id, original: vessel, new, pose });
            self.send_control(cp::server_to_client::Kind::Separate(cp::Separate { id, vessel, part, impulse, result }));
        }
    }

    // ---- Topic channel -----------------------------------------------------

    fn send_topic(&mut self, conn: ConnId, kind: tp::server_event::Kind) {
        self.out.topics.push((conn, tp::ServerMessage { events: vec![tp::ServerEvent { kind: Some(kind) }] }));
    }

    fn drop_topic(&mut self, conn: ConnId, why: &str) {
        log::warn!(target: "topics", "closing topic connection {conn}: {why}");
        self.topic_conns.remove(&conn);
        self.out.close_topics.push(conn);
    }

    fn on_topic(&mut self, conn: ConnId, msg: tp::ClientMessage) {
        use tp::client_message::Kind;
        let Some(welcomed) = self.topic_conns.get(&conn).map(|c| c.welcomed) else { return };
        let Some(kind) = msg.kind else {
            return self.drop_topic(conn, "empty message");
        };
        if let Kind::Hello(hello) = kind {
            if welcomed {
                return self.drop_topic(conn, "second Hello");
            }
            let reject = if hello.protocol != tp::PROTOCOL {
                Some((
                    tp::RejectReason::ProtocolMismatch,
                    format!("nova-server speaks topic protocol {}, this UI speaks {}", tp::PROTOCOL, hello.protocol),
                ))
            } else if !self.cfg.dev && hello.token != self.cfg.token {
                Some((tp::RejectReason::BadToken, "wrong token".to_string()))
            } else {
                None
            };
            if let Some((reason, message)) = reject {
                self.send_topic(
                    conn,
                    tp::server_event::Kind::Reject(tp::Reject {
                        reason: reason as i32,
                        message: message.clone(),
                        protocol: tp::PROTOCOL,
                        build: self.cfg.build.clone(),
                    }),
                );
                return self.drop_topic(conn, &message);
            }
            log::info!(target: "topics", "topic client {conn} connected: {:?}", hello.client);
            if let Some(c) = self.topic_conns.get_mut(&conn) {
                c.welcomed = true;
            }
            self.send_topic(
                conn,
                tp::server_event::Kind::Welcome(tp::Welcome {
                    protocol: tp::PROTOCOL,
                    build: self.cfg.build.clone(),
                    instance: self.cfg.instance.clone(),
                    server_time: self.now,
                }),
            );
            return;
        }
        if !welcomed {
            return self.drop_topic(conn, "message before Hello");
        }
        match kind {
            Kind::Hello(_) => {}
            Kind::Subscribe(s) => {
                let Some(topic) = s.topic else {
                    return self.drop_topic(conn, "Subscribe without a topic");
                };
                if s.sub == 0 {
                    return self.drop_topic(conn, "subscription id 0");
                }
                let kind = tp::TopicKind::try_from(topic.kind).unwrap_or(tp::TopicKind::Unspecified);
                let clock = self.clock_frame();
                let Some(c) = self.topic_conns.get_mut(&conn) else { return };
                if c.subs.len() >= topics::MAX_SUBSCRIPTIONS && !c.subs.contains_key(&s.sub) {
                    return self.drop_topic(conn, "too many subscriptions");
                }
                c.subs.insert(s.sub, (kind, topic.id));
                let event = topics::snapshot(&self.world, &clock, s.sub, kind, topic.id);
                self.out.topics.push((conn, tp::ServerMessage { events: vec![event] }));
            }
            Kind::Unsubscribe(u) => {
                if let Some(c) = self.topic_conns.get_mut(&conn) {
                    c.subs.remove(&u.sub);
                }
            }
            Kind::Ping(p) => {
                self.send_topic(conn, tp::server_event::Kind::Pong(tp::Pong { nonce: p.nonce, server_time: self.now }));
            }
            Kind::Command(cmd) => self.on_topic_command(conn, cmd),
        }
    }

    fn on_topic_command(&mut self, conn: ConnId, cmd: tp::Command) {
        use tp::command::Op;
        let origin = Origin::Topic(conn, cmd.id);
        let Some(op) = cmd.op else {
            self.reply(origin, Outcome::new(cp::Status::InvalidArgument, "command without an operation"));
            return;
        };
        let outcome = match op {
            Op::SetTankCooling(c) => self.op_set_tank_cooling(&c),
            Op::Quicksave(_) => return self.op_save(QUICKSAVE, origin),
            Op::Quickload(_) => self.op_load(QUICKSAVE),
            Op::LoadGame(_) if self.refusal().is_some() => {
                Outcome::new(cp::Status::Refused, self.refusal().unwrap_or_default())
            }
            Op::LoadGame(g) => {
                let outcome = self.op_load(&g.name);
                if outcome.status == cp::Status::Ok {
                    self.launch_snapshot = None;
                    self.prelaunch_snapshot = None;
                }
                outcome
            }
            Op::RevertToLaunch(_) => self.op_restore(self.launch_snapshot.clone(), "launch", None),
            Op::RevertToEditor(_) => self.op_restore(self.prelaunch_snapshot.clone(), "editor session", Some(Scene::Editor)),
            Op::SwitchVessel(s) => self.op_switch_to(s.vessel),
        };
        self.reply(origin, outcome);
    }

    fn op_set_tank_cooling(&mut self, c: &tp::SetTankCooling) -> Outcome {
        let Some(vessel) = self.world.find_part(c.part) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let Some(v) = self.world.vessels.get_mut(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let tank = if c.tank == 0 {
            v.part_mut(c.part).and_then(|p| p.tanks.get_mut(c.slice as usize))
        } else {
            None
        };
        let Some(tank) = tank else {
            return Outcome::new(cp::Status::UnknownTarget, format!("part {} has no tank {}/{}", c.part, c.tank, c.slice));
        };
        if c.stage > tank.cooling_max_stage() {
            return Outcome::new(
                cp::Status::InvalidArgument,
                format!("cooling stage {} is above this tank's maximum of {}", c.stage, tank.cooling_max_stage()),
            );
        }
        if tank.cooling_stage != c.stage {
            tank.cooling_stage = c.stage;
            v.dirty = true;
            // The stage is part of the topic's state even if no rate moves.
            self.pending.tanks_changed(vessel, [c.part]);
        }
        Outcome::ok()
    }
}
