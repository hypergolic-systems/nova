//! The stand-in for the KSP mod as a viewer (architecture §5.11; design
//! §5.7).
//!
//! [`ScriptedClient`] holds what KSP would hold: the vessels it has
//! materialised (part trees, placed from the server's snapshots), the last
//! `PartOutput` the server sent for each part, the UT, and the player's
//! controls. It simulates nothing: every vessel's motion is the server's.
//! It answers the server's requests for ground with a synthetic world
//! ([`crate::ground`]) and sends its launch sites' pads as scenery.
//!
//! Each [`ScriptedClient::step`] sends the controls on the real-time
//! channel, tagged with the tick they are for, takes the snapshots that
//! come back, and reads the control channel up to what each snapshot says
//! came before it (`Snapshot.control_messages`), so that directives and
//! PartUpdates are applied in the order the server made them.
//!
//! Two ways to run the clock:
//! - **Lockstep** (tests; `nova-server --lockstep`): the server ticks only
//!   for the client's samples, so a step is a tick (or `run_for` several at
//!   once), and what a test does between steps lands between the same ticks
//!   on every run.
//! - **Wall time** (the binary against `nova-server --dev`): the server's
//!   pacer runs the clock and a sample is tagged by the design's formula,
//!   `ceil((wall + baseline + lead) / dt) + 1` ([`crate::viewer`]), each
//!   packet repeating the three before it; a step is one 20 ms frame.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{SocketAddr, UdpSocket};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use nova_aero::model::Model;
use nova_proto::control as cp;
use nova_proto::control::{client_to_server, command, server_to_client};
use nova_proto::realtime as rp;
use prost::Message as _;

use crate::control::Connection;
use crate::math::{self, Body, Quat, V3, KERBIN};
use crate::viewer::{Viewer, MAX_PHYSICS_WARP};

/// The server's tick.
pub const DT: f64 = 0.02;

/// How long a step waits for the snapshot it asked for once snapshots stop
/// coming (the clock holds: paused, or nothing to tick for).
const STALL: Duration = Duration::from_millis(300);
/// The most ticks one lockstep request asks for.
const CHUNK: u64 = 50;

#[derive(Clone, Debug)]
pub struct SimPart {
    pub id: u32,
    pub parent: u32,
    pub name: String,
    /// Its rest pose as the craft gives it (stock `orgPos`, `orgRot`: KSP
    /// part axes, relative to the craft's original root).
    pub org_pos: V3,
    pub org_rot: Quat,
}

/// A materialised vessel: its part tree and where the server has it.
#[derive(Clone, Debug)]
pub struct SimVessel {
    /// Zero until the server has answered the split that created it.
    pub id: u32,
    pub structure_hash: Vec<u8>,
    pub parts: Vec<SimPart>,
    /// The root part's origin and its velocity, body-centred inertial, at
    /// the newest snapshot (or the Reconcile that placed it).
    pub position: V3,
    pub velocity: V3,
    /// The change of velocity over the last tick, per second (the
    /// snapshot's: gravity included).
    pub acceleration: V3,
    /// The root part's attitude: root axes into the inertial frame.
    pub rotation: Quat,
    /// Inertial, rad/s.
    pub angular_velocity: V3,
    /// The last snapshot marked its motion discontinuous.
    pub cut: bool,
    /// The situation the server last placed it in (Reconcile).
    pub situation: cp::Situation,
    /// The orbit the server last set for it.
    pub orbit: Option<cp::Orbit>,
    /// The body its position is relative to.
    pub body: u32,
    /// On rails: the clock is above physics warp.
    pub packed: bool,
}

impl SimVessel {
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

    /// `part`'s rest pose relative to this vessel's root part, root axes
    /// (protocol).
    pub fn rest_pose(&self, part: &SimPart) -> (V3, Quat) {
        math::relative_pose(self.root_rest_pose(), (part.org_pos, part.org_rot))
    }

    /// The root part's rest pose as the craft gives it.
    fn root_rest_pose(&self) -> (V3, Quat) {
        self.parts.first().map_or(([0.0; 3], math::IDENTITY), |r| (r.org_pos, r.org_rot))
    }

    /// The vessel `parts` (taken from this one, the first its root) make,
    /// where this one is until the server's next snapshot places it.
    fn piece(&self, parts: Vec<SimPart>) -> SimVessel {
        SimVessel { id: 0, structure_hash: Vec::new(), parts, orbit: None, cut: true, ..self.clone() }
    }
}

fn quat(q: &Option<cp::Quatd>) -> Quat {
    q.as_ref().map_or(math::IDENTITY, |q| math::quat_unit([q.x, q.y, q.z, q.w]))
}

fn arr(v: &Option<cp::Vec3d>) -> V3 {
    v.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z])
}

/// A vessel's aerodynamic model as the server last sent it (AERO-2;
/// proto/nova_control.proto AeroModel), read by the server's own decoder
/// (`aero::model_from_proto`). The client applies no force with it: it is
/// kept as KSP keeps it, for tests of what is sent.
#[derive(Clone, Debug)]
pub struct HeldModel {
    pub serial: u64,
    pub model: Arc<Model>,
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

/// The real-time channel: the socket, the server's address on it, and the
/// snapshots a receive thread has stamped as they arrived.
struct Realtime {
    socket: UdpSocket,
    to: SocketAddr,
    arrivals: Receiver<(rp::Snapshot, f64)>,
}

pub struct ScriptedClient {
    conn: Connection,
    pub welcome: cp::Welcome,
    pub body: Body,
    pub ut: f64,
    pub epoch: u32,
    pub scene: cp::Scene,
    pub active_vessel: u32,
    /// Every SetActiveVessel directive received, in order.
    pub active_directives: Vec<u32>,
    /// Every SetEditorCraft directive received, in order: what the editor
    /// was told to hold ([`crate::editor::Editor::follow`] carries them
    /// out).
    pub editor_crafts: Vec<cp::SetEditorCraft>,
    /// The craft's name and description each time the server gave them,
    /// in order: with a SetEditorCraft, or by themselves (SetCraftInfo).
    pub craft_infos: Vec<cp::SetCraftInfo>,
    /// Every DevEval received, in order.
    pub dev_evals: Vec<cp::DevEval>,
    /// Leave DevEval and DevScreenshot unanswered, as a KSP that hangs
    /// would: for tests of the relay's timeout.
    pub ignore_dev_requests: bool,
    /// Every EditorAction directive received, in order: what a button of
    /// stock's editor toolbar would have done. The stand-in has no tools
    /// to carry them out with.
    pub editor_actions: Vec<cp::EditorAction>,
    /// Every EditorShapes directive received, in order: the dimensions
    /// procedural parts of the editor's craft were given.
    pub editor_shapes: Vec<cp::EditorShapes>,
    /// Every SendMeshes directive received, in order: the meshes the
    /// server could not read from their files. The scripted client has
    /// none of its own to send.
    pub send_meshes: Vec<cp::SendMeshes>,
    /// Every TerrainWanted received, in order.
    pub terrain_wanted: Vec<cp::TerrainWanted>,
    /// Answer TerrainWanted with the synthetic ground (on by default; off,
    /// for a test of what waits for its ground).
    pub answer_terrain: bool,
    /// Ground and scenery the server refused, with why.
    pub ground_refused: Vec<String>,
    /// Each body's air, by body index, from the latest SetAtmospheres: a
    /// table the server's reader would refuse is left out
    /// (`aero::atmosphere_from_proto`).
    pub atmospheres: BTreeMap<u32, nova_sim::Atmosphere>,
    /// How many SetAtmospheres directives have been received.
    pub atmosphere_directives: u32,
    /// Each vessel's latest aerodynamic model, by vessel id, adopted as KSP
    /// adopts them: from a Reconcile, a Separate or a DestroyParts, a
    /// SetAeroModel on arrival; one of a serial not above the one held is
    /// ignored.
    pub models: BTreeMap<u32, HeldModel>,
    /// Models the decoder refused, (vessel, serial): each is noted once.
    pub refused_models: BTreeSet<(u32, u64)>,
    pub throttle: f64,
    /// The player's attitude input for the active vessel, each -1..1:
    /// pitch, yaw, roll, then translation along the control reference's
    /// +x (right), +y (ventral: KSP's "down"), +z (forward).
    pub input: [f64; 6],
    /// Materialised vessels by server id.
    pub vessels: BTreeMap<u32, SimVessel>,
    /// Last output per part.
    pub outputs: BTreeMap<u32, cp::PartOutput>,
    /// Each vessel's SAS, RCS and control point, as last sent.
    pub controls: BTreeMap<u32, cp::VesselControlState>,
    /// The clock's rate, from the newest snapshot.
    pub warp_rate: f64,
    /// The client asked the server to pause (SetPaused): steps do not wait
    /// for ticks.
    pub paused: bool,
    /// The server ticks only for this client's samples (`--lockstep`).
    pub lockstep: bool,

    next_command: u32,
    /// Commands the client sent without waiting (terrain, scenery), whose
    /// results are checked as they come.
    unwaited: BTreeMap<u32, &'static str>,
    realtime: Option<Realtime>,
    /// The client's clock's origin: every wall time is seconds since it.
    start: Instant,
    /// The playout, the lead and the samples sent.
    pub viewer: Viewer,
    /// A wall-time frame's length, seconds (one tick by default).
    pub frame_period: f64,
    /// When set, every snapshot as it arrived and every packet as it was
    /// sent is kept here ([`crate::recording`]).
    pub recording: Option<crate::recording::Recording>,
    /// The newest snapshot of the client's timeline.
    pub last_snapshot: Option<rp::Snapshot>,
    /// Snapshots received, every one.
    pub snapshots: u64,
    /// The server's tick as the client last knew it (Welcome, then each
    /// snapshot).
    pub tick: u64,
    /// Control messages read since the Welcome (it the first), DevEval and
    /// DevScreenshot not counted.
    control_read: u64,
    results: BTreeMap<u32, cp::CommandResult>,

    // ---- Records for tests ----
    pub stats: ReconcileStats,
    /// Every Reconcile received, in order.
    pub reconciles: Vec<cp::Reconcile>,
    /// Every Separate directive received, in order.
    pub separations: Vec<cp::Separate>,
    /// Every DestroyParts directive received, in order.
    pub destructions: Vec<cp::DestroyParts>,
    /// PartUpdates from another timeline than the client's, ignored.
    pub stale_frames: u32,
    /// Steps taken.
    pub frames: u64,
    /// Number of PartOutput entries received, over all PartUpdates.
    pub part_outputs_received: u64,
    /// The latest `simulated_through_ut`.
    pub simulated_through_ut: f64,
    /// Vessels a DestroyParts ended (id, the client's UT then).
    pub crashes: Vec<(u32, f64)>,
    /// The vessels of the last desired world that are not materialised.
    pub ghosts: BTreeMap<u32, cp::GhostVessel>,
    /// Every Notice, WarpLimit and SetOrbit received, in order.
    pub notices: Vec<String>,
    pub warp_limits: Vec<cp::WarpLimit>,
    pub set_orbits: Vec<cp::SetOrbit>,
    /// The bodies, as the server has them with no KSP: the fixture.
    pub bodies: nova_sim::Ephemeris,
    /// The launch sites, as the server has them with no KSP.
    pub sites: Vec<nova_server::catalog::LaunchSite>,
}

impl ScriptedClient {
    /// Connect in wall time: the server's pacer runs the clock.
    pub fn connect(addr: &str, token: &str) -> Result<Self> {
        Self::connect_with(addr, token, false)
    }

    /// Connect to a server started with `--lockstep`: the client moves the
    /// clock.
    pub fn connect_lockstep(addr: &str, token: &str) -> Result<Self> {
        Self::connect_with(addr, token, true)
    }

    fn connect_with(addr: &str, token: &str, lockstep: bool) -> Result<Self> {
        let (conn, welcome) = Connection::connect(addr, token, "")?;
        let mut client = ScriptedClient {
            conn,
            body: KERBIN,
            ut: 0.0,
            epoch: 0,
            scene: cp::Scene::Unspecified,
            active_vessel: 0,
            active_directives: Vec::new(),
            editor_crafts: Vec::new(),
            craft_infos: Vec::new(),
            dev_evals: Vec::new(),
            ignore_dev_requests: false,
            editor_actions: Vec::new(),
            editor_shapes: Vec::new(),
            send_meshes: Vec::new(),
            terrain_wanted: Vec::new(),
            answer_terrain: true,
            ground_refused: Vec::new(),
            atmospheres: BTreeMap::new(),
            atmosphere_directives: 0,
            models: BTreeMap::new(),
            refused_models: BTreeSet::new(),
            throttle: 0.0,
            input: [0.0; 6],
            vessels: BTreeMap::new(),
            outputs: BTreeMap::new(),
            controls: BTreeMap::new(),
            warp_rate: 1.0,
            paused: false,
            lockstep,
            next_command: 1,
            unwaited: BTreeMap::new(),
            realtime: None,
            start: Instant::now(),
            viewer: Viewer::default(),
            frame_period: DT,
            recording: None,
            last_snapshot: None,
            snapshots: 0,
            tick: welcome.tick,
            control_read: 1,
            results: BTreeMap::new(),
            stats: ReconcileStats::default(),
            reconciles: Vec::new(),
            separations: Vec::new(),
            destructions: Vec::new(),
            stale_frames: 0,
            frames: 0,
            part_outputs_received: 0,
            simulated_through_ut: 0.0,
            crashes: Vec::new(),
            ghosts: BTreeMap::new(),
            notices: Vec::new(),
            warp_limits: Vec::new(),
            set_orbits: Vec::new(),
            bodies: nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies()),
            sites: nova_server::catalog::Catalog::builtin().sites().to_vec(),
            welcome,
        };
        // The real-time channel: the server's address is the control
        // connection's host at the port Welcome gives. Snapshots are
        // stamped as they arrive, on a thread of their own.
        if client.welcome.realtime_port != 0 {
            if let Ok(server) = client.conn.peer_addr() {
                let local = client.conn.local_addr()?;
                let socket = UdpSocket::bind((local.ip(), 0))?;
                let to = SocketAddr::new(server.ip(), client.welcome.realtime_port as u16);
                let rx = socket.try_clone()?;
                rx.set_read_timeout(Some(Duration::from_millis(200)))?;
                let (tx, arrivals) = std::sync::mpsc::channel();
                let start = client.start;
                std::thread::spawn(move || {
                    let mut buf = vec![0u8; 65_536];
                    loop {
                        match rx.recv(&mut buf) {
                            Ok(n) => {
                                let at = start.elapsed().as_secs_f64();
                                let Ok(s) = rp::Snapshot::decode(&buf[..n]) else { continue };
                                if tx.send((s, at)).is_err() {
                                    return;
                                }
                            }
                            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                                // The client is gone when nobody listens.
                                if tx.send((rp::Snapshot { epoch: u32::MAX, tick: u64::MAX, ..Default::default() }, -1.0)).is_err() {
                                    return;
                                }
                            }
                            Err(_) => return,
                        }
                    }
                });
                client.realtime = Some(Realtime { socket, to, arrivals });
                // Where to send snapshots: the server learns it from the
                // first datagram.
                client.send_packet(Vec::new());
            }
        }
        // The server follows Welcome with the scene and the desired world.
        while client.reconciles.is_empty() {
            let msg = client.conn.recv()?;
            client.on_message(msg)?;
        }
        // KSP measures its parts' actuators at install, and sends each
        // launch site's colliders once it is in a game.
        client.send_unwaited(command::Op::ReportPartGeometry(crate::geometry::geometry_report()), "geometry")?;
        for site in client.sites.clone() {
            let Some(body) = client.bodies.bodies().iter().find(|b| b.id.0 == site.body) else { continue };
            let scenery = crate::ground::site_scenery(body, &site);
            client.send_unwaited(command::Op::Scenery(scenery), "scenery")?;
        }
        Ok(client)
    }

    /// The client's clock: seconds since it connected.
    pub fn wall(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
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

    /// Height above the body's radius (the sea).
    pub fn altitude(&self, vessel: &SimVessel) -> f64 {
        math::norm(vessel.position) - self.body.radius
    }

    /// μ of body `index`, from the fixture.
    pub fn mu(&self, index: u32) -> f64 {
        self.bodies.bodies().iter().find(|b| b.id.0 == index).map_or(0.0, |b| b.mu)
    }

    // ---- Directives --------------------------------------------------------

    fn on_message(&mut self, msg: cp::ServerToClient) -> Result<()> {
        use server_to_client::Kind;
        if !matches!(msg.kind, Some(Kind::DevEval(_)) | Some(Kind::DevScreenshot(_))) {
            self.control_read += 1;
        }
        match msg.kind {
            Some(Kind::PartUpdates(u)) => {
                if u.epoch != self.epoch && self.epoch != 0 {
                    self.stale_frames += 1;
                } else {
                    self.apply_output(u);
                }
            }
            Some(Kind::Result(r)) => {
                if let Some(what) = self.unwaited.remove(&r.id) {
                    if r.status != cp::Status::Ok as i32 {
                        self.ground_refused.push(format!("{what}: status {} ({})", r.status, r.message));
                    }
                } else {
                    self.results.insert(r.id, r);
                }
            }
            Some(Kind::EnterScene(s)) => {
                self.scene = cp::Scene::try_from(s.scene).unwrap_or(cp::Scene::Unspecified);
            }
            Some(Kind::Reconcile(r)) => self.reconcile(r),
            Some(Kind::SetOrbit(s)) => {
                if let Some(v) = self.vessels.get_mut(&s.vessel) {
                    v.orbit = s.orbit;
                }
                if let Some(g) = self.ghosts.get_mut(&s.vessel) {
                    g.orbit = s.orbit;
                }
                self.set_orbits.push(s);
            }
            Some(Kind::Notice(n)) => self.notices.push(n.text),
            Some(Kind::Separate(d)) => {
                self.separations.push(d.clone());
                self.separate(d);
            }
            Some(Kind::DestroyParts(d)) => {
                self.destroy_parts(&d);
                self.destructions.push(d);
            }
            Some(Kind::WarpLimit(w)) => self.warp_limits.push(w),
            Some(Kind::SetActiveVessel(a)) => {
                // The server's choice; the client follows.
                self.active_vessel = a.vessel;
                self.active_directives.push(a.vessel);
            }
            Some(Kind::SetEditorCraft(c)) => {
                self.craft_infos.push(cp::SetCraftInfo { name: c.name.clone(), description: c.description.clone() });
                self.editor_crafts.push(c);
            }
            Some(Kind::SetCraftInfo(i)) => self.craft_infos.push(i),
            // The debug channel's relays (proto/nova_debug.proto). The
            // scripted client evaluates no C#: it answers with the code it
            // was given, as JSON, so that the relay can be tested end to
            // end; it has no screen either.
            Some(Kind::DevEval(e)) => {
                self.dev_evals.push(e.clone());
                if !self.ignore_dev_requests {
                    let outcome = if !self.welcome.dev_commands {
                        cp::dev_eval_result::Outcome::Error("the server did not say development commands are on".into())
                    } else {
                        cp::dev_eval_result::Outcome::Json(
                            serde_json::json!({ "scripted_client": true, "code": e.code, "depth": e.depth }).to_string(),
                        )
                    };
                    self.conn.send(client_to_server::Kind::DevEvalResult(cp::DevEvalResult { id: e.id, outcome: Some(outcome) }))?;
                }
            }
            Some(Kind::DevScreenshot(s)) => {
                if !self.ignore_dev_requests {
                    let outcome = cp::dev_screenshot_result::Outcome::Error("no graphics device: the scripted client has no screen".into());
                    self.conn.send(client_to_server::Kind::DevScreenshotResult(cp::DevScreenshotResult { id: s.id, outcome: Some(outcome) }))?;
                }
            }
            Some(Kind::EditorAction(a)) => self.editor_actions.push(a),
            Some(Kind::EditorShapes(s)) => self.editor_shapes.push(s),
            Some(Kind::SendMeshes(s)) => self.send_meshes.push(s),
            Some(Kind::TerrainWanted(w)) => {
                if self.answer_terrain {
                    if let Some(p) = crate::ground::patch(&w, &self.bodies, &self.sites) {
                        self.send_unwaited(command::Op::TerrainPatch(p), "terrain")?;
                    }
                }
                self.terrain_wanted.push(w);
            }
            Some(Kind::SetAtmospheres(a)) => {
                // The latest replaces the last whole.
                self.atmospheres = a
                    .bodies
                    .iter()
                    .filter_map(|b| nova_server::aero::atmosphere_from_proto(b).map(|air| (b.body, air)))
                    .collect();
                self.atmosphere_directives += 1;
            }
            Some(Kind::SetAeroModel(m)) => {
                if let Some(model) = &m.model {
                    self.adopt_model(model);
                }
            }
            Some(Kind::Welcome(_)) | Some(Kind::Reject(_)) => bail!("unexpected handshake message"),
            None => bail!("empty message from nova-server"),
        }
        Ok(())
    }

    /// Architecture §7: compare the desired world with the live scene.
    fn reconcile(&mut self, r: cp::Reconcile) {
        self.stats.reconciles += 1;
        let new_timeline = r.epoch != self.epoch;
        if new_timeline {
            // A new timeline: UT comes from the server this once. Anything
            // in flight belonged to the old one.
            self.epoch = r.epoch;
            self.ut = r.ut;
            self.outputs.clear();
            self.models.clear();
            self.last_snapshot = None;
        }
        self.active_vessel = r.active_vessel;
        self.ghosts = r.ghosts.iter().map(|g| (g.vessel, g.clone())).collect();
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
            let placed = |v: &mut SimVessel| {
                v.position = arr(&k.position);
                v.velocity = arr(&k.velocity);
                v.rotation = quat(&k.rotation);
                v.angular_velocity = arr(&k.angular_velocity);
                v.acceleration = [0.0; 3];
                v.situation = situation;
                v.orbit = d.orbit;
                v.body = k.body;
            };
            match self.vessels.get_mut(&d.vessel) {
                Some(live) if live.structure_hash == d.structure_hash => {
                    // Keep the part tree; the stream places it.
                    if new_timeline || r.fresh_scene {
                        placed(live);
                    }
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
                                    org_pos: p.org_pos.as_ref().map_or([0.0; 3], |v| [v.x as f64, v.y as f64, v.z as f64]),
                                    org_rot: p
                                        .org_rot
                                        .as_ref()
                                        .map_or(math::IDENTITY, |q| [q.x as f64, q.y as f64, q.z as f64, q.w as f64]),
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut v = SimVessel {
                        id: d.vessel,
                        structure_hash: d.structure_hash.clone(),
                        parts,
                        position: [0.0; 3],
                        velocity: [0.0; 3],
                        acceleration: [0.0; 3],
                        rotation: math::IDENTITY,
                        angular_velocity: [0.0; 3],
                        cut: true,
                        situation,
                        orbit: None,
                        body: k.body,
                        packed: self.warp_rate > MAX_PHYSICS_WARP,
                    };
                    placed(&mut v);
                    self.vessels.insert(d.vessel, v);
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
            if let Some(model) = &d.aero {
                self.adopt_model(model);
            }
        }
        // A vessel that is not materialised (torn down, or a ghost) keeps
        // no model.
        self.models.retain(|id, _| desired.contains(id));
        self.reconciles.push(r);
    }

    /// Carry out a Separate directive: divide the part tree at the joint
    /// between `part` and its parent and take the identities the server
    /// gives. Where each piece is comes with the next snapshot. If the
    /// joint is not there to break, the identities are taken from whichever
    /// parts still exist.
    fn separate(&mut self, d: cp::Separate) {
        let mut piece = None;
        if let Some(v) = self.vessels.get_mut(&d.vessel).filter(|v| v.has_part(d.part) && v.parts.first().is_some_and(|p| p.id != d.part)) {
            let set = v.subtree(d.part);
            let (gone, kept): (Vec<SimPart>, Vec<SimPart>) = std::mem::take(&mut v.parts).into_iter().partition(|p| set.contains(&p.id));
            v.parts = kept;
            piece = Some(v.piece(gone));
        }
        self.regroup(d.vessel, piece.into_iter().collect(), &d.result);
        for model in &d.aero {
            self.adopt_model(model);
        }
    }

    /// Carry out a DestroyParts directive: the parts are gone, and what
    /// hung from them is in the vessels the server names.
    fn destroy_parts(&mut self, d: &cp::DestroyParts) {
        let mut pieces = Vec::new();
        if let Some(v) = self.vessels.get_mut(&d.vessel) {
            v.parts.retain(|p| !d.parts.contains(&p.id));
            // Each surviving part on a destroyed one, with all below it.
            let heads: Vec<u32> = v.parts.iter().filter(|p| p.parent != 0 && !v.has_part(p.parent)).map(|p| p.id).collect();
            for head in heads {
                let set = v.subtree(head);
                let (gone, kept): (Vec<SimPart>, Vec<SimPart>) = std::mem::take(&mut v.parts).into_iter().partition(|p| set.contains(&p.id));
                v.parts = kept;
                pieces.push(v.piece(gone));
            }
        }
        for part in &d.parts {
            self.outputs.remove(part);
        }
        self.regroup(d.vessel, pieces, &d.result);
        if !d.result.iter().any(|i| i.vessel == d.vessel) {
            self.vessels.remove(&d.vessel);
            self.models.remove(&d.vessel);
            self.crashes.push((d.vessel, self.ut));
        }
        for model in &d.aero {
            self.adopt_model(model);
        }
    }

    /// Give `vessel` and the `pieces` that came off it the identities the
    /// server sent: each identity is whichever of them holds its root part.
    fn regroup(&mut self, vessel: u32, pieces: Vec<SimVessel>, result: &[cp::VesselIdentity]) {
        let mut all: Vec<SimVessel> = self.vessels.remove(&vessel).into_iter().chain(pieces).collect();
        for identity in result {
            let Some(i) = all.iter().position(|v| v.has_part(identity.root_part)) else { continue };
            let mut v = all.remove(i);
            v.parts.retain(|p| identity.parts.contains(&p.id));
            v.id = identity.vessel;
            v.structure_hash = identity.structure_hash.clone();
            self.vessels.insert(v.id, v);
        }
    }

    /// Take a vessel's model unless one of the same or a higher serial is
    /// held for it. A model the server's decoder refuses is noted once in
    /// [`Self::refused_models`] and dropped.
    fn adopt_model(&mut self, p: &cp::AeroModel) {
        if self.models.get(&p.vessel).is_some_and(|h| h.serial >= p.serial) || self.refused_models.contains(&(p.vessel, p.serial)) {
            return;
        }
        let Some(model) = nova_server::aero::model_from_proto(p) else {
            eprintln!("scripted client: the aerodynamic model {} of vessel {} cannot be read", p.serial, p.vessel);
            self.refused_models.insert((p.vessel, p.serial));
            return;
        };
        self.models.insert(p.vessel, HeldModel { serial: p.serial, model: Arc::new(model) });
    }

    fn apply_output(&mut self, output: cp::PartUpdates) {
        self.simulated_through_ut = output.simulated_through_ut;
        for vo in output.vessels {
            if vo.full {
                if let Some(v) = self.vessels.get(&vo.vessel) {
                    for p in &v.parts {
                        self.outputs.remove(&p.id);
                    }
                }
            }
            if let Some(c) = vo.control {
                self.viewer.sas.insert(vo.vessel, c.sas);
                self.controls.insert(vo.vessel, c);
            }
            for po in vo.parts {
                self.part_outputs_received += 1;
                self.outputs.insert(po.part, po);
            }
        }
    }

    // ---- The real-time channel ---------------------------------------------

    /// A sample of the player's controls for `tick`, for the vessel flown.
    fn sample(&self, tick: u64) -> rp::ControlSample {
        let f = |x: f64| x as f32;
        rp::ControlSample {
            tick,
            pitch: f(self.input[0]),
            yaw: f(self.input[1]),
            roll: f(self.input[2]),
            x: f(self.input[3]),
            y: f(self.input[4]),
            z: f(self.input[5]),
            throttle: f(self.throttle),
            vessel: self.active_vessel,
        }
    }

    fn send_packet(&mut self, samples: Vec<rp::ControlSample>) {
        let wall = self.wall();
        let Some(rt) = &self.realtime else { return };
        let packet = rp::ClientPacket { session_key: self.welcome.session_key, epoch: self.epoch, samples, client_time: wall };
        let bytes = packet.encode_to_vec();
        let _ = rt.socket.send_to(&bytes, rt.to);
        if let Some(r) = &mut self.recording {
            r.push(crate::recording::Kind::Sent, wall, bytes);
        }
    }

    /// Send the real-time channel's datagrams to `to` from now on (a proxy
    /// in front of the server, for tests of the network), and tell the
    /// server where its snapshots go by sending one there at once.
    pub fn route_realtime(&mut self, to: SocketAddr) {
        if let Some(rt) = &mut self.realtime {
            rt.to = to;
        }
        self.send_packet(Vec::new());
    }

    /// Take a snapshot that arrived at `at`: the viewer's statistics, and
    /// every vessel placed where it says.
    fn take_snapshot(&mut self, s: rp::Snapshot, at: f64) {
        self.snapshots += 1;
        if let Some(r) = &mut self.recording {
            r.push(crate::recording::Kind::Received, at, s.encode_to_vec());
        }
        self.viewer.observe(s.clone(), at);
        if s.epoch != self.epoch || self.last_snapshot.as_ref().is_some_and(|l| s.tick <= l.tick) {
            return;
        }
        self.tick = s.tick;
        self.ut = s.ut;
        self.warp_rate = s.warp_rate;
        let packed = s.warp_rate > MAX_PHYSICS_WARP;
        let f = |v: &Option<rp::Vec3f>| v.as_ref().map_or([0.0; 3], |v| [v.x as f64, v.y as f64, v.z as f64]);
        for m in &s.vessels {
            let Some(v) = self.vessels.get_mut(&m.vessel) else { continue };
            let d = |v: &Option<rp::Vec3d>| v.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z]);
            v.position = d(&m.position);
            v.velocity = d(&m.velocity);
            v.acceleration = f(&m.acceleration);
            v.rotation = m.rotation.as_ref().map_or(math::IDENTITY, |q| math::quat_unit([q.x, q.y, q.z, q.w]));
            v.angular_velocity = f(&m.angular_velocity);
            v.body = m.body;
            v.cut = m.cut;
            v.packed = packed;
        }
        for v in self.vessels.values_mut() {
            v.packed = packed;
        }
        self.last_snapshot = Some(s);
    }

    /// Read the control channel until `count` messages have been read since
    /// the Welcome, or for at most `wait`.
    fn read_control_to(&mut self, count: u64, wait: Duration) -> Result<()> {
        let deadline = Instant::now() + wait;
        loop {
            while let Some(msg) = self.conn.try_recv()? {
                self.on_message(msg)?;
            }
            if self.control_read >= count || Instant::now() > deadline {
                return Ok(());
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// Take what has arrived on both channels without waiting.
    pub fn poll(&mut self) -> Result<()> {
        while let Some(msg) = self.conn.try_recv()? {
            self.on_message(msg)?;
        }
        let arrived: Vec<(rp::Snapshot, f64)> = match &self.realtime {
            Some(rt) => rt.arrivals.try_iter().filter(|(_, at)| *at >= 0.0).collect(),
            None => Vec::new(),
        };
        for (s, at) in arrived {
            self.take_snapshot(s, at);
        }
        Ok(())
    }

    /// One step: in lockstep one tick; in wall time one 20 ms frame.
    pub fn step(&mut self) -> Result<()> {
        self.frames += 1;
        if self.lockstep {
            self.ticks(1)
        } else {
            self.frame()
        }
    }

    /// Lockstep: ask for `n` ticks (the controls as they are now from the
    /// next tick on) and take everything they made, snapshot by snapshot,
    /// each with the control messages that came before it.
    fn ticks(&mut self, n: u64) -> Result<()> {
        // Anything that changed which vessel is flown or the timeline.
        self.poll()?;
        if self.paused || self.realtime.is_none() {
            std::thread::sleep(Duration::from_millis(5));
            return self.poll();
        }
        let target = self.tick + n.max(1);
        let mut samples = vec![self.sample(self.tick + 1)];
        if target > self.tick + 1 {
            samples.insert(0, self.sample(target));
        }
        for s in samples.iter().rev() {
            self.viewer.sent.insert(s.tick, *s);
        }
        self.send_packet(samples);
        let mut last_progress = Instant::now();
        while self.tick < target {
            let got = match &self.realtime {
                Some(rt) => rt.arrivals.recv_timeout(Duration::from_millis(20)),
                None => break,
            };
            match got {
                Ok((s, at)) if at >= 0.0 => {
                    // What the server sent before the snapshot first (the
                    // directives that made the vessels it places), then the
                    // snapshot.
                    if s.epoch >= self.epoch {
                        self.read_control_to(s.control_messages, Duration::from_secs(5))?;
                    }
                    if s.epoch == self.epoch && s.tick > self.tick {
                        last_progress = Instant::now();
                    }
                    self.take_snapshot(s, at);
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {
                    while let Some(msg) = self.conn.try_recv()? {
                        self.on_message(msg)?;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if last_progress.elapsed() > STALL {
                // The clock holds (paused, or a sample was dropped: another
                // vessel flown, another timeline); the next step asks again.
                break;
            }
        }
        Ok(())
    }

    /// Wall time: one frame of [`Self::frame_period`], the sample tagged by
    /// the design's formula and sent with the three before it.
    fn frame(&mut self) -> Result<()> {
        let begin = Instant::now();
        self.poll()?;
        let wall = self.wall();
        // While paused nothing is tagged: there is no tick to tag for.
        match self.viewer.tag(wall).filter(|_| !self.paused) {
            Some(tick) => {
                let samples = self.viewer.send(self.sample(tick));
                self.send_packet(samples);
            }
            None => self.send_packet(Vec::new()),
        }
        let end = begin + Duration::from_secs_f64(self.frame_period);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let got = match &self.realtime {
                Some(rt) => rt.arrivals.recv_timeout(left.min(Duration::from_millis(5))),
                None => {
                    std::thread::sleep(left);
                    break;
                }
            };
            if let Ok((s, at)) = got {
                if at >= 0.0 {
                    self.take_snapshot(s, at);
                }
            }
            while let Some(msg) = self.conn.try_recv()? {
                self.on_message(msg)?;
            }
        }
        Ok(())
    }

    /// Report KSP's measure of the fixture parts' actuators
    /// ([`crate::geometry::actuators`]), as the mod does at install.
    pub fn report_geometry(&mut self) -> Result<()> {
        self.command_ok(command::Op::ReportPartGeometry(crate::geometry::geometry_report())).map(drop)
    }

    /// Run `seconds` of UT: in lockstep in requests of up to [`CHUNK`]
    /// ticks.
    pub fn run_for(&mut self, seconds: f64) -> Result<()> {
        let until = self.ut + seconds;
        let mut stalls = 0;
        while self.ut < until - DT / 2.0 {
            let before = (self.ut, self.tick);
            if self.lockstep {
                let per_tick = if self.warp_rate > MAX_PHYSICS_WARP { DT * self.warp_rate } else { DT };
                let ticks = (((until - self.ut) / per_tick) - 0.5).ceil().clamp(1.0, CHUNK as f64) as u64;
                self.frames += 1;
                self.ticks(ticks)?;
            } else {
                self.step()?;
            }
            if (self.ut, self.tick) == before {
                stalls += 1;
                if stalls > 20 {
                    bail!("the clock does not move (UT {})", self.ut);
                }
            } else {
                stalls = 0;
            }
        }
        Ok(())
    }

    /// Step until `done` holds. Fails if it does not within `max_seconds` of
    /// UT.
    pub fn run_until(&mut self, max_seconds: f64, mut done: impl FnMut(&Self) -> bool) -> Result<()> {
        let limit = self.ut + max_seconds;
        let mut stalls = 0;
        while !done(self) {
            if self.ut > limit {
                bail!("condition not met within {max_seconds} s of UT (now {})", self.ut);
            }
            let before = self.tick;
            self.step()?;
            if self.tick == before {
                stalls += 1;
                if stalls > 20 {
                    bail!("condition not met and the clock does not move (UT {})", self.ut);
                }
            } else {
                stalls = 0;
            }
        }
        Ok(())
    }

    /// Ask the server to run its clock at `rate` (SetWarp).
    pub fn set_warp(&mut self, rate: f64) -> Result<cp::CommandResult> {
        self.command(command::Op::SetWarp(cp::SetWarp { rate }))
    }

    /// Time warp on rails at `rate`; 0 ends it (back to real time).
    pub fn set_rails_warp(&mut self, rate: f64) {
        let _ = self.set_warp(if rate > 0.0 { rate } else { 1.0 });
    }

    /// Stop or restart the clock (SetPaused).
    pub fn set_paused(&mut self, paused: bool) -> Result<cp::CommandResult> {
        let resumed = self.paused && !paused;
        self.paused = paused;
        let r = self.command(command::Op::SetPaused(cp::SetPaused { paused }))?;
        if resumed {
            // The server's time stood while the wall ran on.
            self.viewer.restart();
        }
        Ok(r)
    }

    /// Send a command whose result is checked when it comes, not waited for.
    fn send_unwaited(&mut self, op: command::Op, what: &'static str) -> Result<()> {
        let id = self.send_command(op)?;
        self.unwaited.insert(id, what);
        Ok(())
    }

    // ---- Commands ----------------------------------------------------------

    /// Send a command without waiting for its result.
    ///
    /// A StructureChanged that does not say which directive it is based on
    /// (`based_on` 0) is based on the last SetEditorCraft received: the
    /// mod holds every directive it is sent, so that is what its editor
    /// held. A test of a stale report says otherwise.
    pub fn send_command(&mut self, mut op: command::Op) -> Result<u32> {
        if let command::Op::StructureChanged(r) = &mut op {
            if r.based_on == 0 {
                r.based_on = self.last_directive();
            }
        }
        let install = matches!(op, command::Op::ReportInstall(_));
        let id = self.next_command;
        self.next_command += 1;
        self.conn.send(client_to_server::Kind::Command(cp::Command { id, op: Some(op) }))?;
        if install {
            // KSP measures its parts' actuators after it reports what it
            // loaded: the report replaces what the server knew of them.
            self.send_unwaited(command::Op::ReportPartGeometry(crate::geometry::geometry_report()), "geometry")?;
        }
        Ok(id)
    }

    /// Send a command and wait for its result.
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
            let msg = self.conn.recv()?;
            self.on_message(msg)?;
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

    /// Launch the craft document open in the editor.
    pub fn launch_document(&mut self) -> Result<u32> {
        self.launch("")
    }

    /// Start a new, empty craft document. Returns its revision.
    pub fn new_craft(&mut self) -> Result<u64> {
        let r = self.command_ok(command::Op::NewCraft(cp::NewCraft {}))?;
        Ok(r.editor.map_or(0, |e| e.revision))
    }

    /// The id of the last SetEditorCraft directive received (0: none).
    pub fn last_directive(&self) -> u32 {
        self.editor_crafts.last().map_or(0, |c| c.directive)
    }

    /// Report what the editor holds; the answer carries every part's id.
    pub fn structure_changed(&mut self, report: cp::StructureChanged) -> Result<cp::EditorAnswer> {
        let r = self.command_ok(command::Op::StructureChanged(report))?;
        r.editor.ok_or_else(|| anyhow!("StructureChanged was answered without ids"))
    }

    /// Read everything the server has sent so far: directives caused by
    /// another client (a UI's undo). One round trip of a command that
    /// changes nothing; the connection is ordered, so what was sent before
    /// its answer has been read when it returns.
    pub fn catch_up(&mut self) -> Result<()> {
        self.command(command::Op::ListCrafts(cp::ListCrafts {})).map(drop)
    }

    /// One step back in the open document's history.
    pub fn undo(&mut self) -> Result<cp::CommandResult> {
        self.command(command::Op::Undo(cp::Undo {}))
    }

    /// One step forward again.
    pub fn redo(&mut self) -> Result<cp::CommandResult> {
        self.command(command::Op::Redo(cp::Redo {}))
    }

    pub fn save_craft(&mut self, name: &str) -> Result<cp::CommandResult> {
        self.command(command::Op::SaveCraft(cp::SaveCraft { name: name.to_string() }))
    }

    pub fn open_craft(&mut self, name: &str) -> Result<cp::CommandResult> {
        self.command(command::Op::OpenCraft(cp::OpenCraft { name: name.to_string() }))
    }

    pub fn list_crafts(&mut self) -> Result<Vec<cp::CraftSummary>> {
        Ok(self.command_ok(command::Op::ListCrafts(cp::ListCrafts {}))?.crafts.unwrap_or_default().crafts)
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

    pub fn request_scene(&mut self, scene: cp::Scene) -> Result<cp::CommandResult> {
        self.command(command::Op::RequestScene(cp::RequestScene { scene: scene as i32 }))
    }

    pub fn switch_to(&mut self, vessel: u32) -> Result<cp::CommandResult> {
        self.command(command::Op::SwitchTo(cp::SwitchTo { vessel }))
    }

    pub fn recover(&mut self, vessel: u32) -> Result<cp::CommandResult> {
        self.command(command::Op::Recover(cp::Recover { vessel }))
    }

    pub fn terminate(&mut self, vessel: u32) -> Result<cp::CommandResult> {
        self.command(command::Op::Terminate(cp::Terminate { vessel }))
    }

    /// DEVELOPMENT AND TESTS ONLY: a new vessel of `craft` straight into
    /// `orbit` (cp::DevPlace). Returns its id.
    pub fn place_in_orbit(&mut self, craft: &str, name: &str, orbit: cp::Orbit, activate: bool) -> Result<u32> {
        let r = self.command_ok(command::Op::DevPlace(cp::DevPlace {
            craft: craft.into(),
            name: name.into(),
            place: Some(cp::dev_place::Place::Orbit(orbit)),
            activate,
        }))?;
        Ok(r.vessel)
    }

    /// DEVELOPMENT AND TESTS ONLY: a new vessel of `craft` standing on a
    /// launch site.
    pub fn place_on_site(&mut self, craft: &str, name: &str, site: &str, activate: bool) -> Result<u32> {
        let r = self.command_ok(command::Op::DevPlace(cp::DevPlace {
            craft: craft.into(),
            name: name.into(),
            place: Some(cp::dev_place::Place::Surface(cp::SurfacePlace { site: site.into(), ..Default::default() })),
            activate,
        }))?;
        Ok(r.vessel)
    }

    pub fn goodbye(&mut self) -> Result<()> {
        self.conn.send(client_to_server::Kind::Goodbye(cp::Goodbye {}))
    }
}
