//! The stand-in for the KSP mod.
//!
//! [`ScriptedClient`] holds what KSP would hold: the vessels it has
//! materialised (as point masses that also turn as rigid bodies), the last
//! `PartOutput` the server sent for each part, the UT, and the player's
//! controls. Each [`ScriptedClient::step`] is one physics frame: integrate,
//! send `FrameInput`, receive `FrameOutput`. It applies directives the way
//! the architecture describes them; in particular
//! [`ScriptedClient::reconcile`] is the table in §7.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use nova_aero::eval::{evaluate_part, PartFlow, WingState};
use nova_aero::frame::Pose;
use nova_aero::model::Model;
use nova_proto::control as cp;
use nova_proto::control::{client_to_server, command, event, server_to_client};

use crate::control::Connection;
use crate::physics::{self, Body, Quat, V3, KERBIN};

/// KSP's fixed physics step.
pub const DT: f64 = 0.02;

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

/// What KSP holds of an actuator's setting: the last one applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    /// Radians about the gimbal's x and y.
    pub gimbal: [f64; 2],
    /// Newtons per nozzle, in the order reported.
    pub rcs: Vec<f64>,
    /// N m, root axes.
    pub wheel: V3,
}

impl Setting {
    fn of(o: &cp::PartOutput) -> Setting {
        let g = o.gimbal.unwrap_or_default();
        let w = o.wheel_torque.unwrap_or_default();
        Setting { gimbal: [g.x, g.y], rcs: o.rcs_thrust.clone(), wheel: [w.x, w.y, w.z] }
    }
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
    /// The root part's attitude: root axes into the inertial frame.
    pub rotation: Quat,
    /// Inertial, rad/s.
    pub angular_velocity: V3,
    pub situation: cp::Situation,
    /// The orbit the server last set for it (after `OnRails`).
    pub orbit: Option<cp::Orbit>,
    /// The body its position is relative to.
    pub body: u32,
    /// On rails: where it is comes from `orbit` (or the ground), not from
    /// the physics.
    pub packed: bool,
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

    fn kinematics(&self, _body: &Body) -> cp::Kinematics {
        let q = self.rotation;
        cp::Kinematics {
            body: self.body,
            position: Some(v3(self.position)),
            velocity: Some(v3(self.velocity)),
            rotation: Some(cp::Quatd { x: q[0], y: q[1], z: q[2], w: q[3] }),
            angular_velocity: Some(v3(self.angular_velocity)),
            situation: self.situation as i32,
        }
    }

    /// `part`'s rest pose relative to this vessel's root part, root axes
    /// (protocol).
    pub fn rest_pose(&self, part: &SimPart) -> (V3, Quat) {
        physics::relative_pose(self.root_rest_pose(), (part.org_pos, part.org_rot))
    }

    /// The root part's rest pose as the craft gives it.
    fn root_rest_pose(&self) -> (V3, Quat) {
        self.parts.first().map_or(([0.0; 3], physics::IDENTITY), |r| (r.org_pos, r.org_rot))
    }

    /// The vessel `parts` (taken from this one, the first its root) make,
    /// turning as this one does, at `velocity`. `root` is this vessel's
    /// root's rest pose ([`Self::root_rest_pose`]) from before they were
    /// taken.
    fn piece(&self, root: (V3, Quat), parts: Vec<SimPart>, velocity: V3) -> SimVessel {
        let rotation = parts.first().map_or(self.rotation, |r| {
            physics::quat_unit(physics::quat_mul(self.rotation, physics::relative_pose(root, (r.org_pos, r.org_rot)).1))
        });
        SimVessel {
            id: 0,
            structure_hash: Vec::new(),
            parts,
            position: self.position,
            velocity,
            rotation,
            angular_velocity: self.angular_velocity,
            situation: self.situation,
            orbit: None,
            body: self.body,
            packed: false,
        }
    }
}

/// A part's rest pose as the craft gives it (stock `orgPos`, `orgRot`), as
/// the aerodynamic model takes it: KSP's part axes, not swapped; the
/// rotation of unit length, as the server's `aero::rest_pose` makes it.
fn ksp_pose(position: V3, rotation: Quat) -> Pose {
    Pose { position, rotation: physics::quat_unit(rotation) }
}

fn quat(q: &Option<cp::Quatd>) -> Quat {
    q.as_ref().map_or(physics::IDENTITY, |q| physics::quat_unit([q.x, q.y, q.z, q.w]))
}

fn v3(a: V3) -> cp::Vec3d {
    cp::Vec3d { x: a[0], y: a[1], z: a[2] }
}

fn arr(v: &Option<cp::Vec3d>) -> V3 {
    v.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z])
}

/// A vessel's aerodynamic model as the server last sent it (AERO-2;
/// proto/nova_control.proto AeroModel), read by the server's own decoder
/// (`aero::model_from_proto`).
#[derive(Clone, Debug)]
pub struct HeldModel {
    pub serial: u64,
    pub model: Arc<Model>,
}

/// The model a part flies on: the latest that holds it, which may be
/// another vessel's (a piece broken off, before its own arrives).
#[derive(Clone, Debug)]
struct HeldPart {
    vessel: u32,
    serial: u64,
    model: Arc<Model>,
    /// Its index in `model.parts`.
    index: usize,
    /// Its canopy's strength (`Canopy.max_deploy_q_pa`), Pa; 0 for none.
    max_deploy_q_pa: f64,
}

/// What turns a vessel and pushes it besides its engines' thrust, in root
/// axes ([`ScriptedClient::actuation`]).
struct Actuation {
    mass: f64,
    inertia: physics::Mat,
    torque: V3,
    force: V3,
    /// Parachutes whose canopy is out above its strength (AERO-17).
    breaks: Vec<u32>,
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
    /// Each body's air, by body index, from the latest SetAtmospheres: a
    /// table the server's reader would refuse is left out
    /// (`aero::atmosphere_from_proto`). The air every aerodynamic force is
    /// evaluated in; none before the first.
    pub atmospheres: BTreeMap<u32, nova_sim::Atmosphere>,
    /// How many SetAtmospheres directives have been received.
    pub atmosphere_directives: u32,
    /// Fly on the server's aerodynamic models (AERO-2): on by default; off
    /// for a test of vacuum figures, as `--no-aero` for the binary.
    pub aero: bool,
    /// Each vessel's latest aerodynamic model, by vessel id, adopted as KSP
    /// adopts them (`plugins/Nova.Client/Aero/Models.cs`): from a
    /// Reconcile when it is applied, a Separate when it is carried out, a
    /// SetAeroModel on arrival; one of a serial not above the one held is
    /// ignored.
    pub models: BTreeMap<u32, HeldModel>,
    /// The model each part flies on, by part id: a part keeps the latest
    /// model that held it until its own vessel's arrives.
    aero_parts: BTreeMap<u32, HeldPart>,
    /// Models the decoder refused, (vessel, serial): each is noted once.
    pub refused_models: BTreeSet<(u32, u64)>,
    /// Each wing's stall, by part id, kept between steps.
    pub wings: BTreeMap<u32, WingState>,
    /// Chutes that broke off (AERO-17), until their canopy is stowed again:
    /// a chute breaks once, as KSP's `AeroForces.BreakUnderLoad` latches it,
    /// so the piece that broke away, rooted at the chute, is not broken
    /// again.
    broken_chutes: BTreeSet<u32>,
    pub throttle: f64,
    /// The player's attitude input for the active vessel, each -1..1:
    /// pitch, yaw, roll, then translation along the control reference's
    /// +x (right), +y (ventral: KSP's "down"), +z (forward).
    pub input: [f64; 6],
    /// How many physics steps after it arrives an answer's actuator
    /// settings are applied (0: the next step, as in lockstep). KSP applies
    /// an answer in the first step after it arrives, which comes a step or
    /// more late when Unity runs steps back to back or the server is far.
    pub answer_delay: usize,
    /// The actuator settings applied now, per part.
    pub settings: BTreeMap<u32, Setting>,
    /// Answers received and not applied yet: each FrameOutput's seq and
    /// the settings it changed.
    waiting: VecDeque<(u64, Vec<(u32, Setting)>)>,
    /// The seq of the last answer applied (`FrameInput.applied`).
    applied: u64,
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
    /// Vessels created by a breakage the server has not answered yet.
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
    /// Separate directives received and not yet carried out, in order.
    pending_separations: Vec<cp::Separate>,
    /// The id of the last Separate directive carried out.
    pub separations_applied: u32,
    separation_notes: Vec<cp::SeparationNote>,
    /// For tests of the window between a directive and its execution: while
    /// set, directives are received and not carried out, as in a KSP that
    /// is paused or has not reached its next physics frame.
    pub hold_separations: bool,
    results: BTreeMap<u32, cp::CommandResult>,

    // ---- Records for tests ----
    pub stats: ReconcileStats,
    /// Every Reconcile received, in order.
    pub reconciles: Vec<cp::Reconcile>,
    /// Every event result that is neither OK nor superseded.
    pub event_failures: Vec<cp::EventResult>,
    /// Events answered STATUS_SUPERSEDED: they crossed a directive.
    pub superseded: Vec<cp::EventResult>,
    /// Every Separate directive received, in order.
    pub separations: Vec<cp::Separate>,
    /// Every event sent, with its result, in order.
    pub event_log: Vec<(cp::Event, cp::EventResult)>,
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
    /// The vessels of the last desired world that are not materialised.
    pub ghosts: BTreeMap<u32, cp::GhostVessel>,
    /// Every Notice, WarpLimit and SetOrbit received, in order.
    pub notices: Vec<String>,
    pub warp_limits: Vec<cp::WarpLimit>,
    pub set_orbits: Vec<cp::SetOrbit>,
    /// Time warp on rails: this many seconds of UT per frame, with every
    /// vessel on rails. 0: off.
    pub rails_warp: f64,
    /// The bodies, as the server has them with no KSP: the fixture.
    pub bodies: nova_sim::Ephemeris,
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
            active_directives: Vec::new(),
            editor_crafts: Vec::new(),
            craft_infos: Vec::new(),
            dev_evals: Vec::new(),
            ignore_dev_requests: false,
            editor_actions: Vec::new(),
            editor_shapes: Vec::new(),
            send_meshes: Vec::new(),
            atmospheres: BTreeMap::new(),
            atmosphere_directives: 0,
            aero: true,
            models: BTreeMap::new(),
            aero_parts: BTreeMap::new(),
            refused_models: BTreeSet::new(),
            wings: BTreeMap::new(),
            broken_chutes: BTreeSet::new(),
            throttle: 0.0,
            input: [0.0; 6],
            answer_delay: 0,
            settings: BTreeMap::new(),
            waiting: VecDeque::new(),
            applied: 0,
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
            pending_separations: Vec::new(),
            separations_applied: 0,
            separation_notes: Vec::new(),
            hold_separations: false,
            results: BTreeMap::new(),
            stats: ReconcileStats::default(),
            reconciles: Vec::new(),
            event_failures: Vec::new(),
            superseded: Vec::new(),
            separations: Vec::new(),
            event_log: Vec::new(),
            stale_frames: 0,
            frames: 0,
            part_outputs_received: 0,
            impulse: BTreeMap::new(),
            simulated_through_ut: 0.0,
            crashes: Vec::new(),
            ghosts: BTreeMap::new(),
            notices: Vec::new(),
            warp_limits: Vec::new(),
            set_orbits: Vec::new(),
            rails_warp: 0.0,
            bodies: nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies()),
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
                    if let Some(o) = &s.orbit {
                        v.body = o.body;
                    }
                }
                if let Some(g) = self.ghosts.get_mut(&s.vessel) {
                    g.orbit = s.orbit;
                }
                self.set_orbits.push(s);
            }
            Some(Kind::Notice(n)) => self.notices.push(n.text),
            Some(Kind::Separate(d)) => {
                self.separations.push(d.clone());
                self.pending_separations.push(d);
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
            self.pending_separations.clear();
            self.limbo.clear();
            self.outputs.clear();
            self.waiting.clear();
            self.settings.clear();
            self.models.clear();
            self.aero_parts.clear();
            self.wings.clear();
            self.broken_chutes.clear();
        } else if !self.hold_separations {
            // Directives and desired worlds are applied in the order they
            // were sent: this world includes these separations.
            while self.pending_separations.first().is_some_and(|d| d.id <= r.last_separation) {
                let d = self.pending_separations.remove(0);
                self.separate(d);
            }
        }
        let new_timeline = self.needs_sync;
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
            match self.vessels.get_mut(&d.vessel) {
                Some(live) if live.structure_hash == d.structure_hash => {
                    // Keep the part tree. On a new timeline it is placed;
                    // on the same one it is where the physics has it.
                    if new_timeline || r.fresh_scene {
                        live.position = arr(&k.position);
                        live.velocity = arr(&k.velocity);
                        live.rotation = quat(&k.rotation);
                        live.angular_velocity = arr(&k.angular_velocity);
                        live.situation = situation;
                        live.orbit = d.orbit;
                        live.body = k.body;
                        live.packed = true;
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
                                        .map_or(physics::IDENTITY, |q| [q.x as f64, q.y as f64, q.z as f64, q.w as f64]),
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
                            rotation: quat(&k.rotation),
                            angular_velocity: arr(&k.angular_velocity),
                            situation,
                            orbit: d.orbit,
                            body: k.body,
                            // Built on rails, as KSP builds a vessel; the
                            // physics takes it at the next frame.
                            packed: true,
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
                self.settings.insert(o.part, Setting::of(o));
            }
            if let Some(model) = &d.aero {
                self.adopt_model(model);
            }
        }
        // A vessel that is not materialised (torn down, or a ghost) keeps
        // no model.
        self.models.retain(|id, _| desired.contains(id));
        self.aero_parts.retain(|_, h| desired.contains(&h.vessel));
        self.reconciles.push(r);
    }

    /// Carry out a Separate directive: break the joint between `part` and
    /// its parent, push the two sides apart, and take the identities the
    /// server gives. Nothing is reported back as a split.
    ///
    /// If the joint is not there to break (the part is gone, or already in
    /// another vessel), the identities are taken all the same, from
    /// whichever parts still exist; what is missing is then reported as
    /// events against those identities.
    fn separate(&mut self, d: cp::Separate) {
        let body = self.body;
        let whole = self.vessels.get(&d.vessel).filter(|v| v.has_part(d.part) && v.parts.first().is_some_and(|p| p.id != d.part));
        if let Some(v) = whole {
            let set = v.subtree(d.part);
            let mass_of = |ids: &dyn Fn(u32) -> bool| -> f64 {
                v.parts
                    .iter()
                    .filter(|p| ids(p.id))
                    .filter_map(|p| self.outputs.get(&p.id).and_then(|o| o.mass.as_ref()))
                    .map(|m| m.value + m.rate * (self.ut - m.ut))
                    .sum()
            };
            let (piece_mass, rest_mass) = (mass_of(&|id| set.contains(&id)), mass_of(&|id| !set.contains(&id)));
            // The piece is pushed back along the velocity, the rest forward.
            let along = physics::unit(v.velocity);
            let kick = |mass: f64, sign: f64| if mass > 0.0 { physics::scale(along, sign * d.impulse / mass) } else { [0.0; 3] };
            let piece_velocity = physics::add(v.velocity, kick(piece_mass, -1.0));
            let rest_velocity = physics::add(v.velocity, kick(rest_mass, 1.0));
            let Some(v) = self.vessels.get_mut(&d.vessel) else { return };
            let root = v.root_rest_pose();
            let (gone, kept): (Vec<SimPart>, Vec<SimPart>) =
                std::mem::take(&mut v.parts).into_iter().partition(|p| set.contains(&p.id));
            let piece = v.piece(root, gone, piece_velocity);
            v.parts = kept;
            v.velocity = rest_velocity;
            let _ = body;
            self.adopt(&d, Some(piece));
        } else {
            self.separation_notes.push(cp::SeparationNote {
                id: d.id,
                note: format!("part {} was not attached within vessel {} any more", d.part, d.vessel),
            });
            self.adopt(&d, None);
        }
        for model in &d.aero {
            self.adopt_model(model);
        }
        self.separations_applied = d.id;
    }

    /// Give the scene the identities a Separate directive carries. `piece`
    /// is the vessel the client has just made by breaking the joint.
    ///
    /// Each identity is then compared with what the scene actually holds of
    /// it, which differs when physics got there first: parts that no longer
    /// exist are reported destroyed, and pieces that have come off (waiting
    /// in limbo, their own report having crossed the directive) are
    /// reported as a split, all against the identity just given.
    fn adopt(&mut self, d: &cp::Separate, piece: Option<SimVessel>) {
        let body = self.body;
        let mut piece = piece;
        for identity in &d.result {
            let of_it = |v: &SimVessel| v.parts.iter().any(|p| identity.parts.contains(&p.id));
            // Pieces of it that a breakage made.
            let mut pieces: Vec<SimVessel> = Vec::new();
            let mut rest = Vec::new();
            for l in std::mem::take(&mut self.limbo) {
                if of_it(&l) {
                    pieces.push(l);
                } else {
                    rest.push(l);
                }
            }
            self.limbo = rest;
            // The vessel itself is the one holding its root part.
            let mut main = if identity.vessel == d.vessel {
                self.vessels.remove(&identity.vessel)
            } else {
                piece.take()
            };
            if let Some(m) = &mut main {
                // Parts the server has put in the other vessel.
                m.parts.retain(|p| identity.parts.contains(&p.id));
            }
            if !main.as_ref().is_some_and(|m| m.has_part(identity.root_part)) {
                if let Some(m) = main.take().filter(|m| !m.parts.is_empty()) {
                    pieces.push(m);
                }
                main = pieces.iter().position(|l| l.has_part(identity.root_part)).map(|i| pieces.remove(i));
            }
            let exists = |id: u32| main.as_ref().is_some_and(|m| m.has_part(id)) || pieces.iter().any(|l| l.has_part(id));
            let missing: Vec<u32> = identity.parts.iter().rev().copied().filter(|id| !exists(*id)).collect();
            if main.is_none() && pieces.is_empty() {
                self.push_event(event::Kind::VesselDestroyed(cp::VesselDestroyed { vessel: identity.vessel }));
                continue;
            }
            if !pieces.is_empty() {
                let sets = pieces
                    .iter()
                    .map(|l| cp::PartSet { parts: l.parts.iter().map(|p| p.id).collect(), kinematics: Some(l.kinematics(&body)) })
                    .collect();
                self.push_event(event::Kind::VesselSplit(cp::VesselSplit { vessel: identity.vessel, new_vessels: sets }));
                self.limbo.append(&mut pieces);
            }
            // Children before parents: each has nothing beyond it by then.
            for part in missing {
                self.outputs.remove(&part);
                self.push_event(event::Kind::PartDestroyed(cp::PartDestroyed { vessel: identity.vessel, part }));
            }
            if let Some(mut m) = main {
                m.id = identity.vessel;
                m.structure_hash = identity.structure_hash.clone();
                self.vessels.insert(m.id, m);
            }
        }
    }

    /// A joint breaks by itself (a stand-in for KSP's physics): everything
    /// from `part` down becomes a new vessel, reported to the server as a
    /// VesselSplit, with no id until the server answers.
    pub fn break_joint(&mut self, vessel: u32, part: u32) {
        let body = self.body;
        let Some(v) = self.vessels.get_mut(&vessel) else { return };
        if !v.has_part(part) || v.parts.first().is_some_and(|p| p.id == part) {
            return;
        }
        let set = v.subtree(part);
        let root = v.root_rest_pose();
        let (gone, kept): (Vec<SimPart>, Vec<SimPart>) =
            std::mem::take(&mut v.parts).into_iter().partition(|p| set.contains(&p.id));
        let new = v.piece(root, gone, v.velocity);
        v.parts = kept;
        self.pending_events.push(cp::Event {
            kind: Some(event::Kind::VesselSplit(cp::VesselSplit {
                vessel,
                new_vessels: vec![cp::PartSet { parts: set, kinematics: Some(new.kinematics(&body)) }],
            })),
        });
        self.limbo.push(new);
    }

    /// A part is destroyed (a stand-in for a collision), as KSP does it:
    /// each part attached to it becomes the root of a vessel of its own,
    /// and then the part is gone. Reported as that: one VesselSplit naming
    /// every such piece, then PartDestroyed. For a root part that ends the
    /// vessel, and every survivor is a new one.
    pub fn destroy_part(&mut self, vessel: u32, part: u32) {
        let body = self.body;
        let Some(v) = self.vessels.get_mut(&vessel) else { return };
        if !v.has_part(part) {
            return;
        }
        let children: Vec<u32> = v.parts.iter().filter(|p| p.parent == part).map(|p| p.id).collect();
        let mut sets = Vec::new();
        for child in children {
            let set = v.subtree(child);
            let root = v.root_rest_pose();
            let (gone, kept): (Vec<SimPart>, Vec<SimPart>) =
                std::mem::take(&mut v.parts).into_iter().partition(|p| set.contains(&p.id));
            let new = v.piece(root, gone, v.velocity);
            v.parts = kept;
            sets.push(cp::PartSet { parts: set, kinematics: Some(new.kinematics(&body)) });
            self.limbo.push(new);
        }
        v.parts.retain(|p| p.id != part);
        self.outputs.remove(&part);
        if !sets.is_empty() {
            self.pending_events
                .push(cp::Event { kind: Some(event::Kind::VesselSplit(cp::VesselSplit { vessel, new_vessels: sets })) });
        }
        self.push_event(event::Kind::PartDestroyed(cp::PartDestroyed { vessel, part }));
    }

    // ---- Aerodynamics ------------------------------------------------------

    /// Take a vessel's model unless one of the same or a higher serial is
    /// held for it. A model the server's decoder refuses is not flown: it
    /// is noted once in [`Self::refused_models`] and dropped whole.
    fn adopt_model(&mut self, p: &cp::AeroModel) {
        if self.models.get(&p.vessel).is_some_and(|h| h.serial >= p.serial) || self.refused_models.contains(&(p.vessel, p.serial)) {
            return;
        }
        let Some(model) = nova_server::aero::model_from_proto(p) else {
            eprintln!("scripted client: the aerodynamic model {} of vessel {} cannot be read; it is not flown", p.serial, p.vessel);
            self.refused_models.insert((p.vessel, p.serial));
            return;
        };
        let model = Arc::new(model);
        for (index, part) in model.parts.iter().enumerate() {
            if self.aero_parts.get(&part.id).is_some_and(|h| h.serial >= p.serial) {
                continue;
            }
            let max_deploy_q_pa = p.parts.get(index).and_then(|a| a.canopy.as_ref()).map_or(0.0, |c| c.max_deploy_q_pa);
            self.aero_parts
                .insert(part.id, HeldPart { vessel: p.vessel, serial: p.serial, model: model.clone(), index, max_deploy_q_pa });
        }
        self.models.insert(p.vessel, HeldModel { serial: p.serial, model });
    }

    /// How far a part's canopy is out at the client's UT, 0 to 1: its
    /// `chute` ramp from the server, 0 for a part with none.
    fn chute_share(&self, part: u32) -> f64 {
        self.outputs.get(&part).and_then(|o| o.chute.as_ref()).map_or(0.0, |r| {
            let c = r.value + r.rate * (self.ut - r.ut);
            if c > 0.0 {
                c.min(1.0)
            } else {
                0.0
            }
        })
    }

    /// A vessel has ended: its models go.
    fn drop_models(&mut self, vessel: u32) {
        self.models.remove(&vessel);
        self.aero_parts.retain(|_, h| h.vessel != vessel);
    }

    /// The aerodynamic force and moment on `v` about `com` (root protocol
    /// axes), from the models its parts fly on, in the server's air at the
    /// vessel's altitude (AERO-2), with the chutes whose canopy is out
    /// above its strength (AERO-17). Each part is evaluated as KSP
    /// evaluates it (`plugins/Nova.Client/Aero/AeroForces.cs`): at its
    /// rest pose relative to the vessel's first part in KSP's axes (the
    /// model's frame, unswapped), in the flow at its origin, on its
    /// `alone` body where its model is another vessel's (Decision 11); its
    /// forces are summed in KSP's axes and turned into the protocol's at
    /// the end. `exhaust` is the part's `thrust_fraction` (AERO-7), the
    /// chute its `chute` ramp at the client's UT. Nothing with aerodynamics
    /// off or no air; a packed vessel is never flown here (AERO-5).
    fn aero_load(&self, v: &SimVessel, com: V3, wings: &mut BTreeMap<u32, WingState>) -> (V3, V3, Vec<u32>) {
        let nothing = ([0.0; 3], [0.0; 3], Vec::new());
        if !self.aero || v.packed {
            return nothing;
        }
        let air = nova_server::aero::air(self.atmospheres.get(&v.body), self.altitude(v));
        // The vessel's velocity through the air and its spin, in the
        // root's axes, then KSP's.
        let back = physics::quat_conj(physics::quat_unit(v.rotation));
        let through_air = physics::sub(v.velocity, self.body.surface_velocity(v.position));
        let velocity = physics::to_ksp(physics::quat_rotate(back, through_air));
        let spin = physics::from_ksp_axial(physics::quat_rotate(back, v.angular_velocity));
        let com = physics::to_ksp(com);
        let root = v.parts.first().map_or(Pose::IDENTITY, |r| ksp_pose(r.org_pos, r.org_rot)).inverse();
        let (mut force, mut moment, mut breaks) = nothing;
        let mut no_wing = WingState::default();
        for p in &v.parts {
            let Some(held) = self.aero_parts.get(&p.id) else { continue };
            let Some(part) = held.model.parts.get(held.index) else { continue };
            let pose = root.then(&ksp_pose(p.org_pos, p.org_rot));
            let inv = pose.inverse();
            let at_origin = physics::add(velocity, physics::cross(spin, physics::sub(pose.position, com)));
            let output = self.outputs.get(&p.id);
            let chute = self.chute_share(p.id);
            let alone = held.vessel != v.id;
            let flow = PartFlow {
                velocity: inv.rotate(at_origin),
                angular_velocity: inv.rotate(spin),
                exhaust: output.map_or(0.0, |o| o.thrust_fraction),
                chute,
                alone,
            };
            let length = if alone { part.alone.reference_length_m } else { held.model.reference_length_m };
            let state = if part.wing.is_some() { wings.entry(p.id).or_default() } else { &mut no_wing };
            for a in evaluate_part(part, &air, &flow, length, state, false) {
                let (at, f) = (pose.apply(a.point), pose.rotate(a.force));
                force = physics::add(force, f);
                moment = physics::add(moment, physics::cross(physics::sub(at, com), f));
            }
            // AERO-17: a canopy out in dynamic pressure above its strength
            // (none where it is not a positive number) breaks off.
            let q = 0.5 * air.density_kg_m3 * physics::dot(flow.velocity, flow.velocity);
            if chute > 0.0 && !self.broken_chutes.contains(&p.id) && part.canopy.is_some() && held.max_deploy_q_pa > 0.0 && q > held.max_deploy_q_pa {
                breaks.push(p.id);
            }
        }
        (physics::from_ksp_polar(force), physics::from_ksp_axial(moment), breaks)
    }

    // ---- The frame ---------------------------------------------------------

    /// What turns `v` and pushes it besides its engines' thrust, from the
    /// settings applied now: its mass, inertia about its centre of mass,
    /// and the torque and RCS force on it, root axes. Wheels give their
    /// torque; each RCS nozzle pushes opposite its exhaust with the thrust
    /// the server sent for it;
    /// each engine's thrust acts along its thrust lines turned by its
    /// gimbal's deflection about the pivot; the aerodynamic force and
    /// moment are added ([`Self::aero_load`]). `None` until the server has
    /// stated every part's mass.
    fn actuation(&self, v: &SimVessel, wings: &mut BTreeMap<u32, WingState>) -> Option<Actuation> {
        let table = physics::actuators();
        let mut masses = Vec::with_capacity(v.parts.len());
        for p in &v.parts {
            let m = self.outputs.get(&p.id)?.mass.as_ref()?;
            masses.push(physics::Mass { kg: m.value + m.rate * (self.ut - m.ut), position: v.rest_pose(p).0 });
        }
        let (mass, com, inertia) = physics::mass_properties(&masses);
        let (mut torque, mut force) = ([0.0; 3], [0.0; 3]);
        for p in &v.parts {
            let Some(a) = table.iter().find(|a| a.part == p.name) else { continue };
            let (at, rotation) = v.rest_pose(p);
            let point = |x: V3| physics::add(at, physics::quat_rotate(rotation, x));
            let setting = self.settings.get(&p.id).cloned().unwrap_or_default();
            let moment = |position: V3, f: V3| physics::cross(physics::sub(position, com), f);
            if a.wheel {
                torque = physics::add(torque, setting.wheel.map(|x| if x.is_finite() { x } else { 0.0 }));
            }
            for (n, thrust) in a.rcs_nozzles.iter().zip(&setting.rcs) {
                let thrust = if thrust.is_finite() { thrust.max(0.0) } else { 0.0 };
                let f = physics::scale(physics::unit(physics::quat_rotate(rotation, n.direction)), -thrust);
                torque = physics::add(torque, moment(point(n.position), f));
                force = physics::add(force, f);
            }
            let thrust = self.outputs.get(&p.id).map_or(0.0, |o| o.thrust);
            if thrust > 0.0 && !a.thrusts.is_empty() {
                let deflection = match a.gimbal {
                    Some(g) => physics::quat_mul(
                        physics::quat_exp(physics::scale(physics::unit(g.x), setting.gimbal[0])),
                        physics::quat_exp(physics::scale(physics::unit(g.y), setting.gimbal[1])),
                    ),
                    None => physics::IDENTITY,
                };
                let pivot = a.gimbal.map_or([0.0; 3], |g| g.pivot);
                let each = thrust / a.thrusts.len() as f64;
                for n in &a.thrusts {
                    let position = physics::add(pivot, physics::quat_rotate(deflection, physics::sub(n.position, pivot)));
                    let exhaust = physics::quat_rotate(rotation, physics::quat_rotate(deflection, n.direction));
                    torque = physics::add(torque, moment(point(position), physics::scale(physics::unit(exhaust), -each)));
                }
            }
        }
        let (aero_force, aero_moment, breaks) = self.aero_load(v, com, wings);
        Some(Actuation { mass, inertia, torque: physics::add(torque, aero_moment), force: physics::add(force, aero_force), breaks })
    }

    fn integrate(&mut self, dt: f64) {
        let body = self.body;
        let ids: Vec<u32> = self.vessels.keys().copied().collect();
        let mut new_events = Vec::new();
        let mut wings = std::mem::take(&mut self.wings);
        let mut breaks = Vec::new();
        for id in ids {
            let Some(v) = self.vessels.get(&id) else { continue };
            if v.packed {
                continue;
            }
            // A vessel whose mass the server has not stated yet is held.
            let Some(Actuation { mass, inertia, torque, force, breaks: broken }) = self.actuation(v, &mut wings) else { continue };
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
                // Clamped to the pad: carried round with the ground, the
                // air's force on it taken by the clamps.
                v.position = body.rotate_with_surface(v.position, dt);
                v.velocity = body.surface_velocity(v.position);
                v.angular_velocity = [0.0, 0.0, body.omega()];
                v.rotation = physics::quat_unit(physics::quat_mul(physics::quat_exp([0.0, 0.0, body.omega() * dt]), v.rotation));
                continue;
            }
            breaks.extend(broken.into_iter().map(|part| (id, part)));
            if landed {
                v.situation = cp::Situation::Flying;
                new_events.push(cp::Event {
                    kind: Some(event::Kind::SituationChanged(cp::SituationChanged {
                        vessel: id,
                        situation: cp::Situation::Flying as i32,
                    })),
                });
            }
            // The scripted pilot holds the engines' thrust straight up,
            // whichever way the vessel turns; RCS and the air push the way
            // the vessel is turned.
            let a = physics::add(physics::scale(up, thrust / mass), physics::scale(physics::quat_rotate(v.rotation, force), 1.0 / mass));
            (v.position, v.velocity) = physics::step(&body, v.position, v.velocity, a, dt);
            (v.rotation, v.angular_velocity) = physics::turn(v.rotation, v.angular_velocity, &inertia, torque, dt);
        }
        self.wings = wings;
        for v in &mut self.limbo {
            (v.position, v.velocity) = physics::step(&body, v.position, v.velocity, [0.0; 3], dt);
            v.rotation = physics::quat_unit(physics::quat_mul(physics::quat_exp(physics::scale(v.angular_velocity, dt)), v.rotation));
        }
        self.pending_events.append(&mut new_events);
        // AERO-17: an overloaded canopy breaks its part off, reported as any
        // break-up; a chute that is its vessel's root breaks off everything
        // attached to it. Once, until the canopy is stowed again.
        let stowed: Vec<u32> = self.broken_chutes.iter().copied().filter(|&c| self.chute_share(c) <= 0.0).collect();
        for c in stowed {
            self.broken_chutes.remove(&c);
        }
        for (vessel, part) in breaks {
            self.broken_chutes.insert(part);
            let Some(v) = self.vessels.get(&vessel) else { continue };
            if v.parts.first().is_some_and(|r| r.id == part) {
                let children: Vec<u32> = v.parts.iter().filter(|p| p.parent == part).map(|p| p.id).collect();
                for child in children {
                    self.break_joint(vessel, child);
                }
            } else {
                self.break_joint(vessel, part);
            }
        }

        // No collision: a vessel below the surface has crashed.
        let crashed: Vec<u32> = self
            .vessels
            .values()
            .filter(|v| !v.landed() && !v.packed && v.body == body.index && physics::norm(v.position) < body.radius)
            .map(|v| v.id)
            .collect();
        for id in crashed {
            self.vessels.remove(&id);
            self.drop_models(id);
            self.crashes.push((id, self.ut + dt));
            self.pending_events
                .push(cp::Event { kind: Some(event::Kind::VesselDestroyed(cp::VesselDestroyed { vessel: id })) });
        }
    }

    /// Where the rails have a packed vessel at the client's UT: on the
    /// orbit the server set, or carried round with the ground.
    fn ride_rails(&mut self, dt: f64) {
        let body = self.body;
        let ut = self.ut;
        for v in self.vessels.values_mut().filter(|v| v.packed) {
            if v.landed() {
                v.position = body.rotate_with_surface(v.position, dt);
                v.velocity = body.surface_velocity(v.position);
                continue;
            }
            let Some(o) = &v.orbit else { continue };
            let Some(mu) = self.bodies.bodies().iter().find(|b| b.id.0 == o.body).map(|b| b.mu) else { continue };
            let el = nova_sim::OrbitalElements {
                semi_major_axis: o.semi_major_axis,
                eccentricity: o.eccentricity,
                inclination: o.inclination,
                lan: o.lan,
                arg_periapsis: o.argument_of_periapsis,
                mean_anomaly_at_epoch: o.mean_anomaly_at_epoch,
                epoch: o.epoch,
            };
            if let Some((r, vel)) = nova_server::orbit::state_at(mu, &el, ut) {
                v.position = r;
                v.velocity = vel;
                v.body = o.body;
            }
        }
    }

    /// Vessels go on and off rails as KSP's do: all of them on while time
    /// is warped on rails, and off again (placed from the server's orbit)
    /// when it is not.
    fn pack_and_unpack(&mut self) {
        let body = self.body;
        let warping = self.rails_warp > 0.0;
        let mut events = Vec::new();
        for v in self.vessels.values_mut() {
            if warping && !v.packed {
                v.packed = true;
                // On rails a vessel keeps its attitude and stops turning.
                v.angular_velocity = [0.0; 3];
                let k = v.kinematics(&body);
                let (position, velocity) = if v.landed() { (None, None) } else { (k.position, k.velocity) };
                events.push(event::Kind::OnRails(cp::OnRails {
                    vessel: v.id,
                    kinematics: Some(k),
                    orbit_position: position,
                    orbit_velocity: velocity,
                }));
            } else if !warping && v.packed {
                v.packed = false;
                events.push(event::Kind::OffRails(cp::OffRails { vessel: v.id }));
            }
        }
        for e in events {
            self.push_event(e);
        }
    }

    /// Apply the answers whose time has come: each `answer_delay` steps
    /// after the step it arrived before.
    fn apply_answers(&mut self) {
        while self.waiting.front().is_some_and(|(seq, _)| seq + self.answer_delay as u64 <= self.seq) {
            let Some((seq, changes)) = self.waiting.pop_front() else { break };
            for (part, setting) in changes {
                self.settings.insert(part, setting);
            }
            self.applied = seq;
        }
    }

    /// One physics frame.
    pub fn step(&mut self) -> Result<()> {
        self.apply_answers();
        if self.needs_sync {
            self.needs_sync = false;
        } else if !self.paused && self.rails_warp > 0.0 {
            let dt = DT * self.rails_warp;
            self.ut += dt;
            self.ride_rails(dt);
        } else if !self.paused {
            for _ in 0..self.warp.max(1) {
                self.integrate(DT);
                self.ut += DT;
            }
        }
        if self.scene == cp::Scene::Flight {
            self.ride_rails(0.0);
            self.pack_and_unpack();
        }
        let body = self.body;
        let actuated = physics::actuators();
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
            // The server's clock is its own (architecture §6); this frame
            // loop is rewritten for it with the real-time channel.
            vessels: self
                .vessels
                .values()
                .map(|v| cp::VesselInput {
                    vessel: v.id,
                    kinematics: Some(v.kinematics(&body)),
                    packed: v.packed,
                    // The actuators' poses: at rest, nothing flexes here.
                    poses: v
                        .parts
                        .iter()
                        .filter(|p| actuated.iter().any(|a| a.part == p.name))
                        .map(|p| {
                            let (at, q) = v.rest_pose(p);
                            cp::PartPose { part: p.id, position: Some(v3(at)), rotation: Some(cp::Quatd { x: q[0], y: q[1], z: q[2], w: q[3] }) }
                        })
                        .collect(),
                })
                .collect(),
            controls: Some(cp::Controls {
                vessel: self.active_vessel,
                throttle: self.throttle,
                pitch: self.input[0],
                yaw: self.input[1],
                roll: self.input[2],
                rcs_translation: Some(v3([self.input[3], self.input[4], self.input[5]])),
            }),
            events: events.clone(),
            snapshots,
            separations_applied: self.separations_applied,
            separation_notes: std::mem::take(&mut self.separation_notes),
            applied: self.applied,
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
        // KSP carries a directive out in the physics frame after the one it
        // arrived during: the frame just sent still described the vessel as
        // it was.
        if !self.hold_separations {
            for d in std::mem::take(&mut self.pending_separations) {
                self.separate(d);
            }
        }
        Ok(())
    }

    fn apply_output(&mut self, events: &[cp::Event], output: cp::FrameOutput) {
        self.simulated_through_ut = output.simulated_through_ut;
        debug_assert_eq!(events.len(), output.event_results.len(), "one result per event");
        for (event, result) in events.iter().zip(&output.event_results) {
            self.event_log.push((event.clone(), result.clone()));
            if result.status == cp::Status::Superseded as i32 {
                // It crossed a Separate directive. The pieces it made are
                // given their identities by that directive, or reported
                // again.
                self.superseded.push(result.clone());
                continue;
            }
            if result.status != cp::Status::Ok as i32 {
                self.event_failures.push(result.clone());
                continue;
            }
            // The last part of a vessel: the vessel is gone.
            if let Some(event::Kind::PartDestroyed(e)) = &event.kind {
                if !result.vessels.iter().any(|i| i.vessel == e.vessel) {
                    self.vessels.remove(&e.vessel);
                }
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
        let mut settings = Vec::new();
        for vo in output.vessels {
            if vo.full {
                if let Some(v) = self.vessels.get(&vo.vessel) {
                    for p in &v.parts {
                        self.outputs.remove(&p.id);
                        settings.push((p.id, Setting::default()));
                    }
                }
            }
            for po in vo.parts {
                self.part_outputs_received += 1;
                settings.push((po.part, Setting::of(&po)));
                self.outputs.insert(po.part, po);
            }
        }
        self.waiting.push_back((output.seq, settings));
    }

    /// Report KSP's measure of the fixture parts' actuators
    /// ([`physics::actuators`]), as the mod does at install.
    pub fn report_geometry(&mut self) -> Result<()> {
        self.command_ok(command::Op::ReportPartGeometry(physics::geometry_report())).map(drop)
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

    /// A part with nothing attached below it is destroyed.
    pub fn destroy_leaf_part(&mut self, vessel: u32, part: u32) {
        self.destroy_part(vessel, part);
    }

    /// Whether a Separate directive has been received and not carried out.
    pub fn separations_waiting(&self) -> usize {
        self.pending_separations.len()
    }

    /// A whole vessel is destroyed.
    pub fn destroy_vessel(&mut self, vessel: u32) {
        self.vessels.remove(&vessel);
        self.drop_models(vessel);
        self.push_event(event::Kind::VesselDestroyed(cp::VesselDestroyed { vessel }));
    }

    /// Queue an event for the next frame.
    pub fn push_event(&mut self, kind: event::Kind) {
        self.pending_events.push(cp::Event { kind: Some(kind) });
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

    /// Time warp on rails at `rate` seconds of UT per frame step of
    /// [`DT`]; 0 ends it.
    pub fn set_rails_warp(&mut self, rate: f64) {
        self.rails_warp = rate.max(0.0);
        self.warp_rate = if rate > 0.0 { rate } else { 1.0 };
    }

    pub fn goodbye(&mut self) -> Result<()> {
        self.conn.send(client_to_server::Kind::Goodbye(cp::Goodbye {}))
    }
}
