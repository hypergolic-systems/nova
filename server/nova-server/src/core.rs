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
use nova_proto::debug as dp;
use nova_proto::realtime as rp;
use nova_proto::topics as tp;

use crate::resources::{self, Sims};
use crate::rules::Rules;
use crate::save;
use crate::staging;
use crate::topics::{self, ClockFrame, ConnId, Pending, TopicConn};
use crate::attitude::{self, Allocation, Authority, PartSetting};
use crate::world::{
    self, Kerbal, Kinematics, Orbit, PartId, ReferenceFrame, Scene, Situation, Vessel, VesselId, VesselKind, World,
    WorldError,
};
use crate::catalog::{self, Catalog};
use crate::compose;
use crate::crew;
use crate::preview;
use crate::craft::{self, CraftDoc};
use crate::orbit;
use crate::trace::{Subsystem, TraceRecord, Tracer};
use crate::trajectory::{self, Advanced, EventKind, PatchEnd};

/// What a journal carries of the core across a load, and back.
#[path = "core/carry.rs"]
mod carry;

/// One tick of the clock: one step of physics, seconds (D30).
pub const TICK_STEP: f64 = 0.02;
/// Ticks a second at real time (architecture §6).
pub const TICKS_PER_SECOND: f64 = 50.0;
/// The fastest physics warp: up to it, warp is more ticks a second, each
/// one step; above it every vessel is on rails and a tick moves UT by the
/// step times the rate (D30).
pub const MAX_PHYSICS_WARP: f64 = 4.0;
/// Trajectories searched in a tick for the ground they end at, at most, at
/// rates of flight: some milliseconds each.
const SEARCHES: usize = 1;
/// The slowest warp the server takes, times real time: below it the
/// pacer's period between ticks (20 s at this rate) means nothing.
pub const MIN_WARP: f64 = 1.0e-3;
/// How far, in seconds of real time, the UI's clock may run from the
/// world's UT before it is sent again (a game that runs slower than its
/// rate: a late pacer, or ticks fed faster or slower than real time).
const CLOCK_TOLERANCE: f64 = 0.02;
/// The fastest warp the server takes, times real time: a guard against
/// nonsense, far above any rate a player picks (a year in a tick is 4.6e8).
pub const MAX_WARP: f64 = 1.0e9;
/// The rate at which the clock passes an event on a materialised vessel's
/// trajectory, at most (architecture §6, "Events that limit warp").
const EVENT_WARP: f64 = 50.0;
/// The real time, seconds, the clock is given to reach the next event at
/// whatever rate it runs: above [`EVENT_WARP`] the rate is held to the UT
/// left divided by this, so that warp steps down as the event nears.
const EVENT_LEAD: f64 = 2.0;

pub const QUICKSAVE: &str = "quicksave";
/// The single persistent save (`<data_dir>/saves/persistent.nvs`), auto-saved
/// on scene changes and exit, and resumed when entering the game from the main
/// menu if present. Proper named saves are tracked in issue #137.
pub const PERSISTENT: &str = "persistent";
/// The saves that are of the game being played, and no other's: a new game
/// takes their places, and keeps the old game's aside.
const GAME_SAVES: [&str; 2] = [PERSISTENT, QUICKSAVE];

/// The latest UT the clock reaches, seconds: about 3,000 years. Beyond it
/// absolute times are too coarse to place events.
pub const MAX_UT: f64 = 1.0e11;

/// A vessel that is not materialised is, once it is within this distance of
/// the active vessel, metres (proto/nova_control.proto, Reconcile).
pub const BUBBLE_ENTER: f64 = 2_300.0;
/// A materialised vessel stays so until it is this far from the active
/// vessel, metres; `BUBBLE_LEAVE_FLYING` while it flies in an atmosphere,
/// where only physics knows its path.
pub const BUBBLE_LEAVE: f64 = 2_500.0;
pub const BUBBLE_LEAVE_FLYING: f64 = 22_500.0;
/// Splits physics reported this long before the active vessel ended, in
/// seconds of UT, are the break-up that ended it.
pub const BREAKUP_WINDOW: f64 = 2.0;
/// How far from a launch site its scenery reaches, m: KSP gathers it
/// within 3 km of the site (Terrain.cs).
const SCENERY_REACH_M: f64 = 3_000.0;
/// At a warp rate above this, the resource simulations of vessels that are
/// neither materialised nor watched are advanced once a second of real
/// time, not once a frame, so that each advance spans many orbits and
/// whole cycles are skipped (architecture §6).
const LAZY_ABOVE_RATE: f64 = 50.0;
const LAZY_INTERVAL: f64 = 1.0;
/// The background has fallen behind when a simulation is this many seconds
/// of real time behind the clock at the current rate; it has caught up
/// when it is within `LAG_CLEAR`.
const LAG_LIMIT: f64 = 3.0;
const LAG_CLEAR: f64 = 1.5;

/// The real-time channel (proto/nova_realtime.proto): samples taken from
/// one packet, and the furthest ahead of the clock a sample may be, ticks
/// (10 s).
const MAX_SAMPLES_PER_PACKET: usize = 8;
const MAX_SAMPLE_LEAD_TICKS: u64 = 500;
/// A joint's gauge is shown from this share of its strength, and told
/// again when it moves by more than the deadband (design §5.6).
const GAUGE_SHOWN: f32 = 0.1;
const GAUGE_DEADBAND: f32 = 0.02;
/// The step the response model's control derivatives are taken over, in
/// the control's units (design §5.4).
const CONTROL_STEP: f64 = 0.01;

/// How far past a snapshot the client predicts the flown vessel at most
/// (its extrapolation cap, design §5.7), seconds: an actuator whose supply
/// may give out within it is supply-limited (`ResponseModel.supply_limited`).
const PREDICTION_HORIZON_S: f64 = 0.5;
/// A share of what an actuator asked that it is not given, past the
/// solver's tolerance.
const SUPPLY_SHORT: f64 = 1e-6;

/// Whether an actuator of `v`'s supply limits, or may limit within
/// [`PREDICTION_HORIZON_S`], what it gives (proto nova_realtime.proto
/// `ResponseModel.supply_limited`; issue #222): a reaction wheel whose store
/// is empty or holds less than that long at full torque on each of its
/// axes (POW-22); RCS given less of its nozzles' throttle than asked, or an
/// engine less than its demand (ENG-19: a tank running dry). Beyond these
/// the response model is linear in the controls.
fn supply_limited(v: &Vessel, roster: &[world::Kerbal], ut: f64) -> bool {
    v.parts.iter().any(|p| {
        let Some(def) = p.def() else { return false };
        if let (Some(w), Some(store)) = (&def.wheel, &p.wheel) {
            let axes = w.torque_nm.iter().filter(|t| **t > 0.0 && t.is_finite()).count() as f64;
            let most = axes * w.power_w.max(0.0) * PREDICTION_HORIZON_S;
            if store.empty || store.level.at(ut, store.capacity) < most {
                return true;
            }
        }
        if def.rcs.is_some() {
            let asked = resources::rcs_demand(v, p);
            if p.devices.rcs < asked - SUPPLY_SHORT {
                return true;
            }
        }
        if def.engine.is_some() {
            let demand = world::engine_demand(v, p, roster, ut);
            if demand > 0.0 && p.thrust_fraction < demand - SUPPLY_SHORT {
                return true;
            }
        }
        false
    })
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(bytes).into()
}

/// The real-time channel's session key for the `n`th Welcome of this
/// server: from its instance (random at each start) and token, so that
/// nobody who cannot read the Welcome can guess it, and the same inputs
/// give the same key.
fn session_key(instance: &str, token: &str, n: u64) -> u64 {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"nova realtime session\0");
    h.update(instance.as_bytes());
    h.update(b"\0");
    h.update(token.as_bytes());
    h.update(n.to_le_bytes());
    let d = h.finalize();
    u64::from_le_bytes(d[..8].try_into().expect("8 bytes")).max(1)
}

/// How often the orbit of a vessel under physics is looked at for the
/// topic channel, seconds of real time.
const OSCULATING_INTERVAL: f64 = 1.0;

#[derive(Clone, Debug)]
pub struct Config {
    pub data_dir: PathBuf,
    /// Development mode: tokens and build ids are not checked.
    pub dev: bool,
    /// The development and test commands (DevPlace) are accepted. Always so
    /// in development mode.
    pub dev_commands: bool,
    pub token: String,
    pub build: String,
    pub instance: String,
    /// Told to the control client in Welcome.
    pub topics_url: String,
    pub log_path: String,
    /// The black box records (docs/superpowers/specs/2026-12-19-black-box-design.md):
    /// each load that goes ahead sets [`Output::journal`].
    pub journal: bool,
    /// The server makes the ground of the bodies Nova has planets for
    /// (unless `--terrain ksp`; `crate::made_ground`): KSP is asked for none.
    pub nova_terrain: bool,
    /// The game's rules relaxed (`--debug`), whatever `dev` and
    /// `dev_commands` say.
    pub rules: Rules,
}

#[derive(Clone, Debug)]
pub enum Input {
    ControlOpened(ConnId),
    Control(ConnId, cp::ClientToServer),
    ControlClosed(ConnId),
    TopicOpened(ConnId),
    Topic(ConnId, tp::ClientMessage),
    TopicClosed(ConnId),
    /// The debug channel (proto/nova_debug.proto), development only.
    DebugOpened(ConnId),
    Debug(ConnId, dp::DebugRequest),
    DebugClosed(ConnId),
    /// The clock a debug peer runs (`Run`): advance the world to where
    /// that clock is at this input's server time.
    Tick,
    /// A datagram of the real-time channel (proto/nova_realtime.proto),
    /// decoded and its key checked by the network layer (checked again
    /// here, with its epoch).
    Realtime(rp::ClientPacket),
}

#[derive(Debug, Default)]
pub struct Output {
    pub control: Vec<(ConnId, cp::ServerToClient)>,
    /// Close these control connections once their messages are written.
    pub close_control: Vec<ConnId>,
    pub topics: Vec<(ConnId, tp::ServerMessage)>,
    pub close_topics: Vec<ConnId>,
    pub debug: Vec<(ConnId, dp::DebugResponse)>,
    /// Close these debug connections once their messages are written.
    pub close_debug: Vec<ConnId>,
    /// The control client said Goodbye: the server should exit.
    pub goodbye: bool,
    /// Snapshots for the real-time channel's peer, one per tick, oldest
    /// first: the network layer sends them to the address of the last
    /// datagram that carried the session key.
    pub realtime: Vec<rp::Snapshot>,
    /// Launch sites' scenery taken from KSP that differs from what the
    /// server had: the network layer writes each to the cache in the data
    /// directory (`crate::scenery_cache`).
    pub scenery: Vec<crate::scenery_cache::SceneryRecord>,
    /// A load went ahead in this input, with [`Config::journal`] on: a new
    /// journal starts with this header (all but the executable's hash and
    /// path, which the recorder fills), its first input this one.
    pub journal: Option<crate::journal::pj::Header>,
    /// What the tracer recorded in this input ([`Core::set_tracer`]),
    /// oldest first; empty without one.
    pub trace: Vec<crate::trace::TraceRecord>,
}

/// Who asked for something whose answer may come later.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Origin {
    Control(ConnId, u32),
    Topic(ConnId, u32),
    /// A debug peer's request id.
    Debug(ConnId, u32),
}

/// The launch site the editor's craft is analysed at (its body's air and
/// gravity): the one a craft launched from the editor goes to.
const EDITOR_SITE: &str = "LaunchPad";
/// The most DevSetMotion takes: a position (from the body's centre), a
/// velocity and a spin beyond these are no state a test means.
const DEV_MAX_POSITION_M: f64 = 1e12;
const DEV_MAX_VELOCITY_M_S: f64 = 1e6;
const DEV_MAX_SPIN_RAD_S: f64 = 1e3;

/// Which document something worked out from the editor's document is of
/// (the previews, EDITOR_AERO). Not its revision alone: a new or opened
/// document starts its revisions again. The document is kept without its
/// parts' definitions, which are compared by identity: a definition is
/// replaced, never changed in place, when the catalogue changes (a part's
/// shape reported by KSP).
#[derive(Debug)]
struct DocOf {
    doc: CraftDoc,
    defs: Vec<Option<std::sync::Arc<catalog::PartDef>>>,
}

impl DocOf {
    fn bare(doc: &CraftDoc) -> CraftDoc {
        let mut bare = doc.clone();
        for p in &mut bare.parts {
            p.def = None;
        }
        bare
    }

    fn new(doc: &CraftDoc) -> DocOf {
        DocOf { doc: Self::bare(doc), defs: doc.parts.iter().map(|p| p.def.clone()).collect() }
    }

    fn is(&self, doc: &CraftDoc) -> bool {
        self.defs.len() == doc.parts.len()
            && self.defs.iter().zip(&doc.parts).all(|(a, p)| match (a, &p.def) {
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            })
            && self.doc == Self::bare(doc)
    }
}

/// EDITOR_AERO as last worked out, and what it is of: the document, the
/// condition and the site's body.
#[derive(Debug)]
struct EditorAeroOf {
    of: DocOf,
    condition: tp::AeroCondition,
    site: Option<u32>,
    frame: tp::EditorAero,
}

impl EditorAeroOf {
    fn is_of(&self, doc: &CraftDoc, condition: &tp::AeroCondition, site: Option<u32>) -> bool {
        self.condition == *condition && self.site == site && self.of.is(doc)
    }
}

/// The open document as a craft file holds it (see `Core::saved`).
#[derive(Clone, Debug)]
struct SavedCraft {
    /// The file's name ([`craft::file_stem`] of it is the file).
    file: String,
    /// [`CraftDoc::craft_only`] of the document then.
    craft: CraftDoc,
    name: String,
    description: String,
}

impl SavedCraft {
    fn of(doc: &CraftDoc, file: &str) -> SavedCraft {
        SavedCraft { file: file.to_string(), craft: doc.craft_only(), name: doc.name.clone(), description: doc.description.clone() }
    }

    /// Whether `doc` is still what was saved: the same craft (parts,
    /// configuration, staging order), name and description.
    fn is(&self, doc: &CraftDoc) -> bool {
        self.name == doc.name && self.description == doc.description && self.craft == doc.craft_only()
    }
}

/// A mission as a LaunchDraft names it, worked out ([`Core::mission`]).
struct Mission {
    launcher_title: String,
    /// The launcher's craft file, when it is one.
    launcher_file: Option<nova_proto::save::CraftFile>,
    slots: Vec<tp::LaunchSlot>,
    default_name: String,
    /// The craft that would go up, under the mission's name; or the first
    /// reason it cannot, as the player reads it.
    craft: Result<catalog::CraftDef, String>,
    /// The seats of that craft ([`crew::seat_rows`]); empty while it
    /// cannot go up.
    seats: Vec<crew::SeatRow>,
    /// Who sits in each seat (the draft's picks, or the pre-fill), or why
    /// the picks cannot go up.
    crew: Result<Vec<Option<String>>, String>,
}

/// A draft's picks of seats.
fn draft_picks(draft: &tp::LaunchDraft) -> Vec<crew::SeatPick> {
    draft.crew.iter().map(crew::SeatPick::from).collect()
}

/// The seats taken, as [`World::seat_crew`] takes them: (part index, seat,
/// name).
fn crew_places(rows: &[crew::SeatRow], seated: &[Option<String>]) -> Vec<(usize, u32, String)> {
    rows.iter().zip(seated).filter_map(|(r, name)| name.clone().map(|n| (r.index, r.seat, n))).collect()
}

/// The server's clock (architecture §6, D30): the core counts ticks, the
/// network layer paces them.
struct Clock {
    /// What the UI is told: `ut` held at server time `time`, moving at
    /// `rate` unless paused.
    ut: f64,
    time: f64,
    /// The rate the clock runs at: what the player asked for, held below
    /// it by the warp limits.
    rate: f64,
    /// The rate the player asked for (`SetWarp`).
    nominal: f64,
    /// The player's pause (`SetPaused`).
    paused: bool,
    /// Ticks run (server time is this times [`TICK_STEP`]).
    tick: u64,
    /// UT at tick `anchor_tick`, from which each tick's UT is worked out
    /// at the current rate, as a product, so that it never drifts. Ticks
    /// since the anchor are `tick.wrapping_sub(anchor_tick)`: after a load
    /// the anchor may be a tick this server never ran.
    anchor_ut: f64,
    anchor_tick: u64,
}

/// The result of an operation, in the control channel's vocabulary.
struct Outcome {
    status: cp::Status,
    message: String,
    vessel: u32,
    install: Option<cp::InstallCheck>,
    editor: Option<cp::EditorAnswer>,
    crafts: Option<cp::CraftList>,
}

impl Outcome {
    fn ok() -> Self {
        Outcome { status: cp::Status::Ok, message: String::new(), vessel: 0, install: None, editor: None, crafts: None }
    }
    fn new(status: cp::Status, message: impl Into<String>) -> Self {
        Outcome { status, message: message.into(), vessel: 0, install: None, editor: None, crafts: None }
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

/// What the client draws of a part's configuration: a procedural part's
/// every dimension, defaults included, or how a landing leg launches
/// (EDIT-38). `None` for any other part.
fn part_shape(p: &craft::DocPart) -> Option<cp::PartShape> {
    let def = p.def.as_deref()?;
    if def.leg.is_some() {
        let extended = if p.config.legs_extended { 1.0 } else { 0.0 };
        return Some(cp::PartShape { part: p.id, kind: "leg".into(), dims: [("extended".to_string(), extended)].into() });
    }
    let def = def.shape.as_ref()?;
    Some(cp::PartShape { part: p.id, kind: def.kind.name().to_string(), dims: crate::shape::resolved_values(def, &p.config.shape) })
}

fn s2c(kind: cp::server_to_client::Kind) -> cp::ServerToClient {
    cp::ServerToClient { kind: Some(kind) }
}

fn vec3(v: [f64; 3]) -> Option<cp::Vec3d> {
    Some(cp::Vec3d { x: v[0], y: v[1], z: v[2] })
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

fn rp_vec3d(v: [f64; 3]) -> rp::Vec3d {
    rp::Vec3d { x: v[0], y: v[1], z: v[2] }
}

fn rp_vec3f(v: [f64; 3]) -> rp::Vec3f {
    rp::Vec3f { x: v[0] as f32, y: v[1] as f32, z: v[2] as f32 }
}

fn arr3(v: nova_physics::V3) -> [f64; 3] {
    [v.x, v.y, v.z]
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

/// What the client applies to a part: its mass ramp anchored at `ut`, its
/// crew's included (`kerbal_kg` each), its thrust, and what attitude
/// control last asked of it (`setting`; `axes` the vessel's control axes,
/// to turn a wheel's torque into the root's axes).
fn part_output(v: &Vessel, p: &world::Part, roster: &[Kerbal], ut: f64, kerbal_kg: f64, setting: Option<&PartSetting>, axes: &[[f64; 3]; 3]) -> cp::PartOutput {
    let mass = p.mass(ut, kerbal_kg);
    let (gimbal, rcs_throttles, wheel_torque) = match setting.map(|s| on_the_wire(s, axes)) {
        Some(s) => (cp::Vec3d { x: s.gimbal[0], y: s.gimbal[1], z: 0.0 }, s.rcs, cp::Vec3d { x: s.wheel[0], y: s.wheel[1], z: s.wheel[2] }),
        None => (cp::Vec3d::default(), Vec::new(), cp::Vec3d::default()),
    };
    // Newtons per nozzle, as an engine's thrust is sent: KSP never reads
    // Nova's numbers.
    let per_nozzle = p.def().and_then(|d| d.rcs.as_ref()).map_or(0.0, |r| r.thrust_n);
    let rcs_thrust = rcs_throttles.iter().map(|t| t * per_nozzle).collect();
    cp::PartOutput {
        part: p.id,
        mass: Some(cp::Ramp { ut: mass.ut, value: mass.value, rate: mass.rate }),
        thrust_fraction: p.thrust_fraction,
        thrust: p.thrust(),
        gimbal: Some(gimbal),
        rcs_throttles,
        rcs_thrust,
        wheel_torque: Some(wheel_torque),
        deploy: p.deploy_ramp().map(|d| cp::Ramp { ut: d.position.ut, value: d.position.value, rate: d.position.rate }),
        chute: p.chute_ramp(ut).map(|(l, _)| cp::Ramp { ut: l.ut, value: l.value, rate: l.rate }),
        chute_state: match p.chute {
            None => cp::ChuteState::Unspecified,
            Some(world::ChuteState::Stowed) => cp::ChuteState::Stowed,
            Some(world::ChuteState::Armed) => cp::ChuteState::Armed,
            Some(world::ChuteState::Semi { .. }) => cp::ChuteState::Semi,
            Some(world::ChuteState::Full { .. }) => cp::ChuteState::Full,
        } as i32,
        // Joint gauges are the caller's (`Core::send_part_updates`).
        gauge: None,
        engine_state: engine_state(v, p, roster, ut) as i32,
    }
}

/// What the client is told a part's engine is doing (engines.md ENG-20);
/// unspecified for a part with none.
fn engine_state(v: &Vessel, p: &world::Part, roster: &[Kerbal], ut: f64) -> cp::EngineState {
    if p.def().is_none_or(|d| d.engine.is_none()) {
        return cp::EngineState::Unspecified;
    }
    match world::engine_state(v, p, roster, ut) {
        world::EngineState::Off => cp::EngineState::Off,
        world::EngineState::Idle => cp::EngineState::Idle,
        world::EngineState::Burning => cp::EngineState::Burning,
        world::EngineState::FlamedOut => cp::EngineState::FlamedOut,
    }
}

/// A setting as KSP is sent it: the wheel's torque turned from the control
/// axes (`axes`, rows pitch, yaw, roll in root axes) into the root's axes.
fn on_the_wire(s: &PartSetting, axes: &[[f64; 3]; 3]) -> PartSetting {
    let wheel = (0..3).fold([0.0; 3], |sum, i| [sum[0] + s.wheel[i] * axes[i][0], sum[1] + s.wheel[i] * axes[i][1], sum[2] + s.wheel[i] * axes[i][2]]);
    PartSetting { gimbal: s.gimbal, wheel, rcs: s.rcs.clone() }
}

/// A setting as sent back in the form the allocator works in: the wheel's
/// torque about the control axes (`axes` orthonormal rows), the inverse of
/// [`on_the_wire`].
fn off_the_wire(s: &PartSetting, axes: &[[f64; 3]; 3]) -> PartSetting {
    let wheel = axes.map(|a| a[0] * s.wheel[0] + a[1] * s.wheel[1] + a[2] * s.wheel[2]);
    PartSetting { gimbal: s.gimbal, wheel, rcs: s.rcs.clone() }
}

/// Every part's output for `v` (or those `only` names), with the settings
/// attitude control last told KSP.
fn vessel_part_outputs(v: &Vessel, roster: &[Kerbal], ut: f64, kerbal_kg: f64, only: Option<&BTreeSet<PartId>>) -> Vec<cp::PartOutput> {
    let axes = attitude::actuators::control_axes(v, roster);
    v.parts
        .iter()
        .filter(|p| only.is_none_or(|o| o.contains(&p.id)))
        .map(|p| part_output(v, p, roster, ut, kerbal_kg, v.attitude.told.parts.get(&p.id), &axes))
        .collect()
}

/// Whether authority moved by more than 2 % on any axis either way: what
/// VESSEL_CONTROL is resent for.
fn authority_moved(a: &Authority, b: &Authority) -> bool {
    let pairs = [(a.torque_pos, b.torque_pos), (a.torque_neg, b.torque_neg), (a.force_pos, b.force_pos), (a.force_neg, b.force_neg)];
    pairs.iter().any(|(x, y)| (0..3).any(|i| (x[i] - y[i]).abs() > 0.02 * x[i].abs().max(y[i].abs())))
}

/// The aerodynamic moment SAS foresees for `v`
/// ([`crate::aero::prediction_torque`]): of the model `models` holds for
/// it, if that is of its parts, in the air at its altitude, with each
/// engine's exhaust and each canopy's share at `ut`. `None` with no model
/// or no air (above the atmosphere, or a body with none).
fn aero_moment<'a>(
    models: &'a crate::aero::AeroModels,
    bodies: &nova_sim::Ephemeris,
    v: &Vessel,
    ut: f64,
) -> Option<impl Fn(&attitude::sas::State, [f64; 3]) -> [f64; 3] + 'a> {
    let (model, _) = models.get(v.id)?;
    if !crate::aero::model_is_of(model, v) {
        return None;
    }
    let body = trajectory::body(bodies, v.kinematics.body)?;
    let p = v.kinematics.position;
    let altitude = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - body.radius;
    let air = crate::aero::air(body.atmosphere.as_ref(), altitude);
    if air.density_kg_m3.is_nan() || air.density_kg_m3 <= 0.0 {
        return None;
    }
    let exhaust = v.parts.iter().filter(|p| p.def().is_some_and(|d| d.engine.is_some())).map(|p| (p.id, p.thrust_fraction)).collect();
    let chutes = v.parts.iter().filter_map(|p| p.chute_share(ut).map(|x| (p.id, x))).collect();
    Some(crate::aero::prediction_torque(model, air, crate::aero::air_velocity(body, &v.kinematics), exhaust, chutes))
}

/// The answer worked out for a structure the vessel no longer has is
/// dropped (control.md CTL-22: nothing is booked for a part that left), and
/// the loop's memory with it.
fn drop_stale_answers(v: &mut Vessel) {
    if v.attitude.revision == v.revision {
        return;
    }
    let a = &mut v.attitude;
    a.revision = v.revision;
    a.integral = [0.0; 3];
    a.rest = Default::default();
    a.told = Allocation::default();
    if std::mem::take(&mut a.applied) != Allocation::default() {
        v.dirty = true;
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

fn kind_to_proto(k: VesselKind) -> cp::VesselKind {
    match k {
        VesselKind::Debris => cp::VesselKind::Debris,
        VesselKind::Probe => cp::VesselKind::Probe,
        VesselKind::Ship => cp::VesselKind::Ship,
    }
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn orbit_from_proto(o: &cp::Orbit) -> Orbit {
    Orbit {
        body: o.body,
        elements: nova_sim::OrbitalElements {
            semi_major_axis: o.semi_major_axis,
            eccentricity: o.eccentricity,
            inclination: o.inclination,
            lan: o.lan,
            arg_periapsis: o.argument_of_periapsis,
            mean_anomaly_at_epoch: o.mean_anomaly_at_epoch,
            epoch: o.epoch,
        },
    }
}

/// Whether two sets of elements are the same orbit for display: what a
/// coasting vessel's reported state gives from one second to the next.
fn same_orbit(a: &nova_sim::OrbitalElements, b: &nova_sim::OrbitalElements) -> bool {
    let near = |x: f64, y: f64, tol: f64| (x - y).abs() <= tol;
    near(a.semi_major_axis, b.semi_major_axis, 2e-4 * a.semi_major_axis.abs().max(1.0))
        && near(a.eccentricity, b.eccentricity, 2e-4)
        && near(a.inclination, b.inclination, 2e-4)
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

/// How often, in seconds of server time, a burning stage's figures are
/// worked out again (topic-protocol §5.7).
const FIGURES_REFRESH: f64 = 1.0;
/// `VESSEL_STRESS` is a player-driven quantity (topic-protocol §6.4,
/// §5.15): a frame at most every this many seconds of real time.
const STRESS_INTERVAL: f64 = 1.0 / 20.0;

/// The network topic stored commands travel on (command.md CMD-2).
pub(crate) const COMMAND_TOPIC: &str = "StoredCommands";

/// The server's state. A new field must be classified in `core/carry.rs`:
/// carried across a load in a journal's header, or why it need not be.
pub struct Core {
    cfg: Config,
    /// Each launch site's scenery as the server last took it (from KSP, or
    /// the cache at startup: `crate::scenery_cache`), by site name.
    scenery: BTreeMap<String, crate::scenery_cache::SceneryRecord>,
    /// Part, resource and craft definitions: read from Nova's definition
    /// files, or the built-in fixture (`crate::catalog`).
    catalog: Catalog,
    /// STUB: the fixture's until the client reports KSP's (ReportInstall).
    bodies: nova_sim::Ephemeris,
    /// Why no game may start although the definitions are sound: the
    /// client's last report could not be used (its body table, a site).
    install_failure: Option<String>,
    world: World,
    /// The resource simulations of `world`'s vessels, one per resource
    /// group, and the worker threads they are advanced on.
    sims: Sims,
    /// World-level communications network (COMM-1..COMM-16).
    comms: crate::comms::CommsNetwork,
    /// Stored commands' traffic on the network (command.md CMD-2): home's
    /// broadcast, and a vessel's receive job for its store.
    command_broadcast: Option<crate::comms::JobId>,
    command_jobs: BTreeMap<VesselId, crate::comms::JobId>,
    /// Each vessel's broadcast of what its Remote Consoles generate beyond
    /// what its own store takes on board (CMD-9): the job,
    /// its target rate and the rate last delivered, bits a second.
    remote_broadcasts: BTreeMap<VesselId, (crate::comms::JobId, f64, f64)>,
    /// The file each vessel is sending home, as its packet (science.md SCI-7).
    science_packets: BTreeMap<VesselId, (crate::comms::JobId, String)>,
    /// Timeline epoch: changes whenever the world is replaced.
    epoch: u32,
    clock: Clock,
    /// The client steps the clock (`set_lockstep`).
    lockstep: bool,
    now: f64,

    /// Control connections that have opened but not said Hello.
    control_unwelcomed: BTreeSet<ConnId>,
    /// The control client.
    control: Option<ConnId>,
    /// The scene the control client was last told to be in.
    client_scene: Option<Scene>,
    /// The active vessel the control client was last told of.
    client_active: Option<VesselId>,
    /// Which vessel each vessel was broken off by physics, and at what UT,
    /// on this timeline: what a vessel's pieces are when it ends
    /// ([`world::choose_active`]). Not the server's own separations.
    split_from: BTreeMap<VesselId, (VesselId, f64)>,
    /// The vessels the control client has materialised, as the last desired
    /// world told it (architecture §7). Empty outside flight.
    bubble: BTreeSet<VesselId>,
    /// Where the active vessel last was: its body and position.
    active_position: Option<(u32, [f64; 3])>,
    /// The flight is to end once this frame has been answered: why.
    end_flight: Option<String>,
    /// The warp limit the client was last told: the event's UT and the
    /// greatest rate.
    warp_limit: (f64, f64),
    /// Server time at which the background's resource simulations were
    /// last advanced.
    background_advanced: f64,
    /// Per vessel whose staging a UI watches: when its figures were last
    /// worked out (server time) and whether an engine was burning then. A
    /// burning stage's figures are worked out again while it burns
    /// (topic-protocol §5.7), at most every [`FIGURES_REFRESH`] seconds.
    figures_at: BTreeMap<VesselId, (f64, bool)>,
    /// Events one vessel's simulation may process in one advance; for
    /// tests of the lag it causes.
    lagging: bool,
    /// The osculating orbit last shown for each vessel under physics, and
    /// the server time it was looked at.
    osculating: BTreeMap<VesselId, Orbit>,
    osculating_checked: f64,

    topic_conns: BTreeMap<ConnId, TopicConn>,
    pending: Pending,
    /// Command results to append to a topic connection's next message.
    topic_results: Vec<(ConnId, tp::CommandResult)>,

    /// PartUpdates bookkeeping: vessels owed a full restatement, and parts
    /// whose output changed since the last PartUpdates.
    out_full: BTreeSet<VesselId>,
    out_parts: BTreeMap<VesselId, BTreeSet<PartId>>,
    /// What each vessel's `VesselOutput.control` last said, so that it is
    /// sent when it changes.
    out_control: BTreeMap<VesselId, cp::VesselControlState>,
    /// The state each engine was last told in (`PartOutput.engine_state`),
    /// by vessel, so that it is sent when it changes; one not here is off.
    out_engines: BTreeMap<VesselId, BTreeMap<PartId, cp::EngineState>>,
    /// The rigid-body physics of the vessels the server holds in it
    /// (architecture D30).
    physics: crate::physics::Physics,
    /// Changes to the ground accepted and not in the world yet, soonest
    /// first (`crate::ground_edits`).
    ground_changes: std::collections::VecDeque<crate::ground_edits::Pending>,
    /// Counts the lists of them sent (`TerrainEdits.revision`).
    terrain_revision: u64,
    /// The player's attitude input for the vessel flown, as the last
    /// sample applied gave it, `[pitch, yaw, roll, x, y, z]`: held for
    /// every step until the next (control.md CTL-6).
    input: [f64; 6],
    /// The real-time channel (architecture §4, §5.1): its UDP port, told
    /// in Welcome; the key of the current session (a new one with every
    /// Welcome; `None` with no control client); how many Welcomes there
    /// have been, which the key is made from.
    realtime_port: u16,
    session_key: Option<u64>,
    welcomes: u64,
    /// Control samples by the tick they are for, not yet applied: the
    /// latest to arrive for a tick wins.
    samples: BTreeMap<u64, rp::ControlSample>,
    /// The last sample applied, which stays in force, and its tick.
    sample: rp::ControlSample,
    /// The newest client packet taken: its `client_time`, and the ticks run
    /// when it came (echoed in every snapshot, for the client's lead).
    echo: (f64, u64),
    /// Control messages sent to the welcomed client, its Welcome the first.
    control_sent: u64,
    /// The vessel the held input and the buffered samples are for: the
    /// active vessel when they came. Another active vessel starts with none.
    input_vessel: VesselId,
    /// Each vessel's body and root velocity in the last snapshot: its
    /// acceleration over the next tick is the change.
    last_velocity: BTreeMap<VesselId, (u32, [f64; 3])>,
    /// The joint gauge each part was last told (design §5.6), where one
    /// was shown.
    gauges: BTreeMap<PartId, (f32, f32)>,
    /// The joint gauges the last step gave, by part.
    gauges_now: BTreeMap<PartId, (f32, f32)>,
    /// Per vessel watched on `VESSEL_STRESS`: when its last frame went
    /// (server time) and the joints it listed (topic-protocol §5.15).
    stress_sent: BTreeMap<VesselId, (f64, Vec<(PartId, (f32, f32))>)>,
    /// The last `VESSEL_LEGS` frame of each watched vessel, and when.
    legs_sent: BTreeMap<VesselId, (f64, tp::VesselLegs)>,
    /// The UT of the last snapshot.
    last_snapshot_ut: f64,
    /// What each part was last told to do by attitude control, as it was
    /// sent ([`on_the_wire`]), where that was not idle: what a new answer is
    /// compared with.
    told: BTreeMap<PartId, PartSetting>,

    /// Encoded worlds to rewind to. Held in memory for this session only.
    launch_snapshot: Option<Vec<u8>>,
    prelaunch_snapshot: Option<Vec<u8>>,
    /// The ground under the launched vessel while it stood where it was
    /// launched (architecture §5.10): a revert to the launch brings it
    /// back with the vessel, which then stands on it at once (the
    /// snapshot is taken before KSP sends it).
    launch_terrain: BTreeMap<(u32, crate::ground::QuadKey), std::sync::Arc<crate::ground::TerrainQuad>>,
    /// The open document's history as it was at that launch: a revert to
    /// the editor gives the document back with it.
    prelaunch_history: craft::History,
    /// Whether this server has entered or loaded a game yet. While false (still
    /// at the initial main menu after boot), exiting never overwrites
    /// `persistent.nvs`, and entering the game from the main menu resumes
    /// `persistent.nvs` if it exists on disk.
    in_game: bool,
    /// The history of the open craft document (architecture §9). Of this
    /// session and this timeline: not saved, and started afresh by a new
    /// document, an opened file and a new world.
    history: craft::History,
    /// The editor's previews of the open document (`refresh_preview`).
    preview: Option<crate::preview::Preview>,
    /// The document `preview` is of.
    preview_of: Option<DocOf>,
    /// What the open document was when it was last saved to a craft file
    /// or opened from one, and which file: what "unsaved" is measured
    /// against. `None`: nothing was saved or opened since the document
    /// began, or that file has been deleted. Of this session, like the
    /// history; unlike it, a revert to the editor leaves it alone, since
    /// the files are not rewound.
    saved: Option<SavedCraft>,
    /// `unsaved()` as last worked out, and the document revision it was
    /// worked out for. Emptied whenever `saved` or the world is replaced.
    unsaved_at: std::cell::Cell<Option<(u64, bool)>>,
    /// The craft files there are, as last read from the data directory:
    /// what the CRAFT_FILES topic serves.
    craft_files: Vec<cp::CraftSummary>,

    /// The id of the last structure directive (Separate, DestroyParts)
    /// sent; ids are never reused.
    last_separation: u32,

    /// Debug connections (proto/nova_debug.proto): whether each has said
    /// Hello, and what it called itself.
    debug_conns: BTreeMap<ConnId, DebugConn>,
    /// The server's announcement (`set_announcement`), for Status.
    announcement: String,
    /// The journal being written (`set_journal_file`), for Status.
    journal_file: String,
    /// What the control client called itself in its Hello.
    control_client: String,
    /// A debug peer runs the clock at this rate (`Run`): only while no KSP
    /// is attached.
    run: Option<f64>,
    /// The id of the last SetEditorCraft directive minted; never reused.
    last_directive: u32,
    /// The last SetEditorCraft directive sent to the control client in
    /// this stay in the editor: a StructureChanged based on any other is
    /// stale. `None` before the first.
    directive_sent: Option<u32>,
    /// Shapes of the editor's parts that changed in this input, sent as
    /// one EditorShapes after its replies: the client holds the ids a
    /// report's answer gives new parts by then.
    editor_shapes: BTreeMap<PartId, cp::PartShape>,

    /// The launch the Launch dialog is setting up (SetLaunchDraft), until a
    /// mission is launched.
    launch_draft: Option<tp::LaunchDraft>,
    /// What LAUNCH_SETUP serves: [`Core::launch_setup`] of the draft, as of
    /// the last change of the draft, of the craft files or of the roster.
    launch_setup: Option<tp::LaunchSetup>,
    /// The roster as `launch_setup` was worked out with it
    /// ([`Core::roster_state`]).
    launch_roster: Vec<(String, bool, bool)>,
    /// The payloads last launched from each launcher in this session, slot
    /// by slot: by its craft file's name, or the document's name for the
    /// editor's document. Not saved.
    last_payloads: BTreeMap<String, Vec<String>>,

    /// Each materialised vessel's aerodynamic model (aero.md AERO-3,
    /// AERO-4): derived, never saved.
    aero: crate::aero::AeroModels,
    /// The condition the editor's aerodynamic analysis is at
    /// (`SetAeroCondition`): of this server session, not saved.
    aero_condition: tp::AeroCondition,
    /// EDITOR_AERO as last worked out (`refresh_editor_aero`).
    editor_aero: Option<EditorAeroOf>,

    out: Output,
    /// What a restored core's first input, the load, reads in place of the
    /// file ([`Core::restore`]).
    held_save: Option<HeldSave>,
    /// The saves of the game being played: those this server has loaded or
    /// written, by name, and their files' stamps then
    /// ([`Core::is_own_save`]).
    own_saves: BTreeMap<String, save::Stamp>,
    /// The game as it was last saved without being asked for, by the hash
    /// of its save: whether it is safe as it stands
    /// ([`Core::leave_the_save_put_there`]). `None` from a load on.
    saved_as: Option<[u8; 32]>,
    /// The replay's tracer (`nova-server replay --trace`): absent in a live
    /// server. Write-only: nothing the core does reads it.
    trace: Option<Box<Tracer>>,
}

/// No new game: the old one's files cannot be kept ([`Core::keep_old_game`]).
fn cannot_keep((path, e): &(PathBuf, std::io::Error)) -> Outcome {
    Outcome::new(
        cp::Status::Refused,
        format!(
            "A new game would take the place of {}, which could not be kept under another name first ({e}). Nothing has been changed. Try again, or move the file away yourself.",
            path.display()
        ),
    )
}

/// How the player gets a sound save kept aside back.
fn how_to_go_back(file: &str) -> String {
    format!("To go back to it: with KSP at its main menu, put {file} in the place of persistent.nvs (keep that one too, if you want the game it holds) and start the game.")
}

/// What a restored core's load reads in place of the file: the bytes the
/// recorded load read, or no file at all.
#[derive(Debug)]
enum HeldSave {
    Bytes(Vec<u8>),
    Absent,
}

#[derive(Debug, Default)]
struct DebugConn {
    welcomed: bool,
    client: String,
}

/// The largest jump a debug peer may advance the clock by at once,
/// seconds: about thirty years.
const MAX_DEBUG_ADVANCE: f64 = 1.0e9;
/// The fastest a debug peer may run the clock, times real time.
const MAX_DEBUG_RATE: f64 = 1.0e7;

impl Core {
    /// A server on the built-in fixture catalogue.
    pub fn new(cfg: Config) -> Self {
        Core::with_catalog(cfg, Catalog::builtin().clone())
    }

    /// A server on `catalog`: the definitions read from directories on
    /// disk. Reading them is the caller's; the core does no such IO.
    pub fn with_catalog(cfg: Config, catalog: Catalog) -> Self {
        // No game yet: the client is at its main menu, and stays there until
        // a game is started or loaded. A game entered with nothing to resume
        // keeps this world, so it is a new game's.
        let mut world = World::new_game("Nova");
        world.scene = Scene::MainMenu;
        world.kerbal_mass_kg = catalog.kerbal_mass_kg();
        world.play_by(cfg.rules);
        world.nova_terrain = cfg.nova_terrain;
        // The fixture's bodies until KSP reports its own, with Nova's air; a
        // body file naming none of them is simply unused until then.
        let mut bodies = nova_sim::fixtures::kerbol_bodies();
        crate::catalog::with_air(&mut bodies, &catalog);
        let made = if cfg.nova_terrain { crate::made_ground::planets(&mut bodies) } else { BTreeMap::new() };
        let bodies = nova_sim::Ephemeris::new(bodies);
        let mut physics = crate::physics::Physics::default();
        physics.set_terrains(made);
        let comms = crate::comms::CommsNetwork::new(&catalog, &bodies);
        Core {
            cfg,
            catalog,
            bodies,
            install_failure: None,
            world,
            sims: Sims::new(),
            comms,
            command_broadcast: None,
            command_jobs: BTreeMap::new(),
            remote_broadcasts: BTreeMap::new(),
            science_packets: BTreeMap::new(),
            epoch: 1,
            clock: Clock { ut: 0.0, time: 0.0, rate: 1.0, nominal: 1.0, paused: false, tick: 0, anchor_ut: 0.0, anchor_tick: 0 },
            lockstep: false,
            now: 0.0,
            control_unwelcomed: BTreeSet::new(),
            control: None,
            client_scene: None,
            client_active: None,
            split_from: BTreeMap::new(),
            bubble: BTreeSet::new(),
            active_position: None,
            end_flight: None,
            warp_limit: (0.0, 0.0),
            background_advanced: 0.0,
            figures_at: BTreeMap::new(),
            lagging: false,
            osculating: BTreeMap::new(),
            osculating_checked: 0.0,
            topic_conns: BTreeMap::new(),
            pending: Pending::default(),
            topic_results: Vec::new(),
            out_full: BTreeSet::new(),
            out_parts: BTreeMap::new(),
            out_control: BTreeMap::new(),
            out_engines: BTreeMap::new(),
            physics,
            ground_changes: Default::default(),
            terrain_revision: 0,
            scenery: BTreeMap::new(),
            input: [0.0; 6],
            realtime_port: 0,
            session_key: None,
            welcomes: 0,
            samples: BTreeMap::new(),
            sample: rp::ControlSample::default(),
            echo: (0.0, 0),
            control_sent: 0,
            input_vessel: 0,
            last_velocity: BTreeMap::new(),
            gauges: BTreeMap::new(),
            gauges_now: BTreeMap::new(),
            stress_sent: BTreeMap::new(),
            legs_sent: BTreeMap::new(),
            last_snapshot_ut: 0.0,
            told: BTreeMap::new(),
            launch_snapshot: None,
            prelaunch_snapshot: None,
            launch_terrain: BTreeMap::new(),
            prelaunch_history: craft::History::default(),
            in_game: false,
            history: craft::History::default(),
            preview: None,
            preview_of: None,
            trace: None,
            saved: None,
            unsaved_at: std::cell::Cell::new(None),
            craft_files: Vec::new(),
            last_separation: 0,
            debug_conns: BTreeMap::new(),
            announcement: String::new(),
            journal_file: String::new(),
            control_client: String::new(),
            run: None,
            last_directive: 0,
            directive_sent: None,
            editor_shapes: BTreeMap::new(),
            launch_draft: None,
            launch_setup: None,
            launch_roster: Vec::new(),
            last_payloads: BTreeMap::new(),
            aero: crate::aero::AeroModels::default(),
            aero_condition: crate::aero::default_condition(),
            editor_aero: None,
            out: Output::default(),
            held_save: None,
            own_saves: BTreeMap::new(),
            saved_as: None,
        }
    }

    /// A core restored from a journal's header (Black box): the catalogue
    /// from its sources, the bodies as KSP's install report gave them, and
    /// the state the header carried. The header's save is what the
    /// journal's first input, the load, reads.
    pub fn restore(cfg: Config, header: &crate::journal::pj::Header) -> Result<Core, String> {
        let sources = header.catalog.as_ref().ok_or("the header has no catalogue")?;
        let catalog = Catalog::from_sources_journal(sources)?;
        let mut core = Core::with_catalog(cfg, catalog);
        // The bodies of the last install report the catalogue took, as
        // `op_report_install` takes them; none reported: the fixture's.
        let install = sources.changes.iter().rev().find_map(|c| match &c.kind {
            Some(crate::journal::pj::catalog_change::Kind::Install(i)) => i.report.as_ref(),
            _ => None,
        });
        if let Some(report) = install.filter(|r| !r.bodies.is_empty()) {
            let bodies = crate::catalog::bodies_from_proto(&report.bodies)?;
            core.take_bodies(bodies);
        }
        let carried = header.carried.as_ref().ok_or("the header carries no state")?;
        core.apply_carried(carried)?;
        // What the load reads: the bytes it read, or no file at all (a game
        // entered with nothing to resume). A revert reads its snapshot.
        use crate::journal::pj::LoadKind;
        core.held_save = match header.kind() {
            LoadKind::Resume | LoadKind::Load | LoadKind::Quickload => Some(HeldSave::Bytes(header.save.clone())),
            LoadKind::NewGame => Some(HeldSave::Absent),
            LoadKind::RevertLaunch | LoadKind::RevertEditor | LoadKind::Unspecified => None,
        };
        Ok(core)
    }

    /// Start a journal at this load ([`Output::journal`]), when recording:
    /// the state the load does not reset, as it is before the load, and the
    /// bytes it read. `keeps_world`: the start keeps the world it has (a
    /// game entered with no save to resume, or with one that did not open),
    /// which is carried too.
    fn begin_journal(&mut self, kind: crate::journal::pj::LoadKind, save: Vec<u8>, keeps_world: bool) {
        let saves = self.saves_for_journal(false);
        self.begin_journal_with(kind, save, keeps_world, saves);
    }

    /// The files a header is to carry of the saves directory, when
    /// recording ([`Core::save_files_carried`]).
    fn saves_for_journal(&self, new_game: bool) -> Vec<crate::journal::pj::SaveFileCarried> {
        if self.cfg.journal { self.save_files_carried(new_game) } else { Vec::new() }
    }

    /// [`Core::begin_journal`], with the `saves` directory as it was before
    /// the load changed it.
    fn begin_journal_with(&mut self, kind: crate::journal::pj::LoadKind, save: Vec<u8>, keeps_world: bool, saves: Vec<crate::journal::pj::SaveFileCarried>) {
        // A restored core's save is for its first input, this load, alone
        // (a revert or a new game reads none).
        self.held_save = None;
        if !self.cfg.journal {
            return;
        }
        let c = &self.cfg;
        self.out.journal = Some(crate::journal::pj::Header {
            executable_sha256: Vec::new(),
            executable_path: String::new(),
            build: crate::BUILD.to_string(),
            kind: kind as i32,
            config: Some(crate::journal::config_to_proto(c)),
            save,
            catalog: Some(self.catalog.sources()),
            carried: Some(crate::journal::pj::Carried { world: keeps_world.then(|| save::encode(&self.world)), crafts: self.craft_files_carried(), saves, ..self.carry() }),
        });
    }

    /// The bytes of the save at `path`; a restored core's held save in place
    /// of the file, once.
    fn read_save(&mut self, path: &std::path::Path) -> Result<Vec<u8>, save::SaveError> {
        match self.held_save.take() {
            Some(HeldSave::Bytes(bytes)) => Ok(bytes),
            Some(HeldSave::Absent) => Err(save::SaveError::Io(std::io::Error::from(std::io::ErrorKind::NotFound))),
            None => std::fs::read(path).map_err(save::SaveError::Io),
        }
    }

    /// The bodies KSP reported, with Nova's air, made the server's: the
    /// warnings of air for bodies it lacks.
    fn take_bodies(&mut self, mut bodies: Vec<nova_sim::Body>) -> Vec<String> {
        let warnings = crate::catalog::with_air(&mut bodies, &self.catalog);
        if self.cfg.nova_terrain {
            self.physics.set_terrains(crate::made_ground::planets(&mut bodies));
        }
        self.follow_edits();
        self.bodies = nova_sim::Ephemeris::new(bodies);
        self.comms.reconfigure_ground(&self.catalog, &self.bodies);
        warnings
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

    pub fn bodies(&self) -> &nova_sim::Ephemeris {
        &self.bodies
    }

    pub fn comms(&self) -> &crate::comms::CommsNetwork {
        &self.comms
    }

    pub fn comms_mut(&mut self) -> &mut crate::comms::CommsNetwork {
        &mut self.comms
    }

    /// The vessels the control client has been told to materialise.
    pub fn bubble(&self) -> &BTreeSet<VesselId> {
        &self.bubble
    }

    /// The server's rigid-body physics: the vessels it holds and the ground.
    pub fn physics(&self) -> &crate::physics::Physics {
        &self.physics
    }

    /// Ask KSP, as the server would, for every quad of `body` within
    /// `radius_m` of the point under `position` (world, body-centred) now:
    /// for a test that puts a vessel low over open ground and answers at
    /// once. The request is returned, not sent.
    #[doc(hidden)]
    pub fn ask_ground_for_test(&mut self, body: u32, position: [f64; 3], radius_m: f64) -> Option<cp::TerrainWanted> {
        let b = crate::trajectory::body(&self.bodies, body)?.clone();
        let turn = nova_physics::Q::from_rotation_z(world::meridian(&b, self.world.ut));
        let centre = (turn.inverse() * nova_physics::V3::from_array(position)).normalize_or_zero();
        let w = self.physics.ask_for_test(&b, crate::ground::Disc { body, centre, radius_m })?;
        Some(cp::TerrainWanted { request_id: w.request_id, body, quads: w.quads.iter().map(|k| cp::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y }).collect() })
    }

    /// Put a vessel at `kinematics`, as if something had moved it there:
    /// the server's physics builds its body again from them at the next
    /// step. For tests that need a vessel at a given state (a spin, a
    /// place in the air); nothing a peer sends reaches it.
    #[doc(hidden)]
    pub fn set_motion_for_test(&mut self, vessel: VesselId, kinematics: Kinematics) {
        if let Some(v) = self.world.vessels.get_mut(&vessel) {
            v.kinematics = kinematics;
            self.physics.forget(vessel);
        }
    }

    /// `body`'s ground is `terrain` from the next tick on, in place of what
    /// it was, within `within` of a body-fixed direction or everywhere
    /// ([`crate::physics::Physics::set_terrain`]). Where a trajectory that
    /// comes down to where ground can be on `body` ends was found from the
    /// ground there was: it is worked out anew, and looked at against the
    /// new ground in the ticks that follow. A vessel the ground rises into
    /// is lifted out of it ([`crate::physics::Physics::settle_ground`]).
    pub fn set_terrain(&mut self, body: u32, terrain: std::sync::Arc<nova_terrain::Terrain>, within: Option<(nova_physics::V3, f64)>) {
        self.settle_terrain(body, terrain, within, None);
    }

    /// [`Core::set_terrain`], with what was `made` ready of the new ground:
    /// the vessels lifted that are on rails.
    fn settle_terrain(
        &mut self,
        body: u32,
        terrain: std::sync::Arc<nova_terrain::Terrain>,
        within: Option<(nova_physics::V3, f64)>,
        made: Option<crate::made_ground::Prepared>,
    ) -> Vec<VesselId> {
        let was = self.physics.terrain(body).cloned();
        self.physics.set_terrain(body, terrain, within);
        let (ut, bodies) = (self.world.ut, &self.bodies);
        let low = |p: &trajectory::Patch| {
            p.orbit.body == body && trajectory::body(bodies, body).is_some_and(|b| crate::orbit::periapsis(&p.orbit.elements) <= b.radius + b.surface.highest_m)
        };
        for v in self.world.vessels.values_mut() {
            let Some(orbit) = v.orbit.filter(|_| v.trajectory.patches.iter().any(low)) else { continue };
            v.trajectory = trajectory::Trajectory::new(bodies, orbit, ut);
            self.pending.orbit.insert(v.id);
        }
        let Some(was) = was else { return Vec::new() };
        self.physics.settle_ground(&mut self.world, &self.bodies, body, &was, within, made, self.sims.pool())
    }

    // ---- Changes to the ground (`crate::ground_edits`) ----------------------

    /// DEVELOPMENT AND TESTS ONLY (proto/nova_control.proto,
    /// DevTerrainEdit): the ground changed, in some ticks' time.
    fn op_dev_terrain_edit(&mut self, e: &cp::DevTerrainEdit) -> Outcome {
        use cp::dev_terrain_edit::Shape;
        use nova_terrain::EditShape;
        let refused = |why: &str| Outcome::new(cp::Status::Refused, why);
        if !(self.cfg.dev || self.cfg.dev_commands) {
            return refused("development commands are off: start nova-server with --dev-commands");
        }
        if !self.cfg.nova_terrain {
            return refused("The ground is KSP's and cannot be changed: start nova-server without --terrain ksp");
        }
        if !self.in_game {
            return refused("There is no game whose ground could be changed");
        }
        let Some(terrain) = self.physics.terrain(e.body).cloned() else {
            let name = trajectory::body(&self.bodies, e.body).map_or("There is no such body", |b| b.name.as_str());
            return Outcome::new(cp::Status::UnknownTarget, format!("{name}: only ground that Nova makes can be changed"));
        };
        let shape = match e.shape {
            Some(Shape::Crater(s)) => EditShape::Crater { radius_m: s.radius_m, depth_m: s.depth_m },
            Some(Shape::Flatten(s)) => EditShape::Flatten { radius_m: s.radius_m, height_m: s.height_m },
            Some(Shape::Mound(s)) => EditShape::Mound { radius_m: s.radius_m, height_m: s.height_m },
            None => return Outcome::new(cp::Status::InvalidArgument, "A change to the ground without a shape"),
        };
        // Before it is judged, which is costly over a cave.
        if self.ground_changes.len() >= crate::ground_edits::MAX_PENDING {
            return refused("The ground is still being changed: try again in a moment");
        }
        let (lat, lon) = (e.latitude, e.longitude);
        // Those there will be when this one comes.
        let mut edits = self.world.terrain_edits.get(&e.body).cloned().unwrap_or_default();
        edits.extend(self.ground_changes.iter().filter(|c| c.body == e.body).map(|c| c.edit));
        let edit = nova_terrain::Edit { id: edits.last().map_or(1, |last| last.id + 1), dir: [lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin()], shape };
        match crate::ground_edits::check(&terrain, &edits, &edit) {
            Ok(()) => {}
            Err(crate::ground_edits::Refusal::Invalid(why)) => return Outcome::new(cp::Status::InvalidArgument, why),
            Err(crate::ground_edits::Refusal::TooMuch(why)) => return refused(&why),
        }
        edits.push(edit);
        let Some(making) = self.physics.prepare_ground(&self.world, &self.bodies, e.body, edits, &edit) else { return refused("the ground is not made here") };
        // In the order they were asked for.
        let last = self.ground_changes.back().map_or(0, |c| c.due);
        let due = self.clock.tick.max(last) + crate::ground_edits::delay(making.patches, making.cave);
        let pool = self.sims.pool();
        let ground = if making.cave { pool.start_long(making.work) } else { pool.start(making.work) };
        log::info!(target: "physics", "the ground of {} changes at tick {due} (now {}): {edit:?}", terrain.planet().name, self.clock.tick);
        self.ground_changes.push_back(crate::ground_edits::Pending { due, body: e.body, edit, ground });
        self.send_terrain_edits();
        Outcome::ok()
    }

    /// The making of the change to the ground last accepted fails, as a bug
    /// in it would have it fail.
    #[doc(hidden)]
    pub fn spoil_ground_change_for_test(&mut self) {
        if let Some(c) = self.ground_changes.back_mut() {
            c.ground = self.sims.pool().start(|| panic!("the ground of a change"));
        }
    }

    /// The ground made so far on `body` is as if its making had panicked
    /// (`crate::made_ground`).
    #[doc(hidden)]
    pub fn bare_ground_for_test(&mut self, body: u32) {
        self.physics.bare_for_test(body);
    }

    /// The changes to the ground that are due come into the world, and their
    /// ground with them; or every one there is (`all`: what follows needs
    /// the whole world), waited for.
    fn change_ground(&mut self, all: bool) {
        let tick = self.clock.tick;
        let (mut resend, mut moved) = (false, false);
        let mut sooner = BTreeSet::new();
        while let Some(c) = self.ground_changes.pop_front() {
            if !all && c.due > tick {
                self.ground_changes.push_front(c);
                break;
            }
            if c.due > tick {
                resend = true;
                sooner.insert((c.body, c.edit.id));
            }
            let Some(made) = c.ground.wait() else {
                log::error!(target: "physics", "the ground could not be made with {:?}: it is left out", c.edit);
                resend = true;
                continue;
            };
            let edits = self.world.terrain_edits.entry(c.body).or_default();
            edits.push(c.edit);
            // Not what was reckoned with, if one before it was left out.
            let good = made.terrain.edits() == &edits[..];
            let terrain = if good { made.terrain.clone() } else { std::sync::Arc::new(nova_terrain::Terrain::new(made.terrain.planet().clone(), edits.clone())) };
            moved |= !self.settle_terrain(c.body, terrain, crate::made_ground::within(&c.edit), good.then_some(made)).is_empty();
        }
        if resend {
            self.send_terrain_edits_with(&sooner);
        }
        if moved {
            self.send_desired_world(false);
        }
    }

    /// The ground is what the world's changes make of it (a replaced world,
    /// bodies newly reported).
    fn follow_edits(&mut self) {
        for (body, terrain) in self.physics.terrains() {
            let edits = self.world.terrain_edits.get(&body).cloned().unwrap_or_default();
            if terrain.edits() == &edits[..] {
                continue;
            }
            let new = std::sync::Arc::new(nova_terrain::Terrain::new(terrain.planet().clone(), edits.clone()));
            let differ = terrain.edits().iter().filter(|e| !edits.contains(e)).chain(edits.iter().filter(|e| !terrain.edits().contains(e)));
            for e in differ {
                self.physics.set_terrain(body, new.clone(), crate::made_ground::within(e));
            }
        }
    }

    /// Tell the client of every change to the ground there is, those on
    /// their way too.
    fn send_terrain_edits(&mut self) {
        self.send_terrain_edits_with(&BTreeSet::new());
    }

    /// [`Core::send_terrain_edits`], of which `sooner` (by body and id) have
    /// just come into the world before the tick told of them.
    fn send_terrain_edits_with(&mut self, sooner: &BTreeSet<(u32, u64)>) {
        if !self.cfg.nova_terrain {
            return;
        }
        self.terrain_revision += 1;
        let mut all: BTreeMap<u32, Vec<(nova_terrain::Edit, u64)>> = BTreeMap::new();
        for (body, edits) in &self.world.terrain_edits {
            // The next tick is the first that steps on it.
            let tick = |e: &nova_terrain::Edit| if sooner.contains(&(*body, e.id)) { self.clock.tick + 1 } else { 0 };
            all.insert(*body, edits.iter().map(|e| (*e, tick(e))).collect());
        }
        for c in &self.ground_changes {
            all.entry(c.body).or_default().push((c.edit, c.due));
        }
        let edits = all.iter().flat_map(|(body, edits)| edits.iter().map(|(e, tick)| cp::GroundChange { body: *body, edit: e.to_bytes().to_vec(), tick: *tick })).collect();
        self.send_control(cp::server_to_client::Kind::TerrainEdits(cp::TerrainEdits { revision: self.terrain_revision, edits }));
    }

    /// The materialised vessels' aerodynamic models.
    pub fn aero_models(&self) -> &crate::aero::AeroModels {
        &self.aero
    }

    /// Bound the events one vessel's resource simulation may process in one
    /// advance, to exercise the lag that causes.
    #[doc(hidden)]
    pub fn set_event_budget(&mut self, events: u64) {
        self.sims.set_event_budget(events);
    }

    /// Events processed, periods skipped and solver calls, over every
    /// resource simulation.
    pub fn sim_stats(&self) -> (u64, u64, u64) {
        self.sims.stats()
    }

    /// Advance the resource simulations on `workers` threads: 0 for one
    /// per core (the default), 1 for this thread alone. What the server
    /// computes does not depend on the number (architecture §6).
    pub fn set_sim_workers(&mut self, workers: usize) {
        self.sims.set_workers(workers);
    }

    /// Trace what the subsystems compute from the next input on (`None`:
    /// stop). Records come out in [`Output::trace`]; what the core does is
    /// the same with a tracer or without.
    pub fn set_tracer(&mut self, t: Option<Tracer>) {
        self.trace = t.map(Box::new);
    }

    /// Whether the tracer wants records of `s` about `vessel`: for a record
    /// whose making costs something beyond its value.
    fn tracing(&self, s: Subsystem, vessel: Option<u32>) -> bool {
        self.trace.as_ref().is_some_and(|t| t.wants(s, vessel))
    }

    /// A record of `s`, stamped with the tick and UT, if the tracer wants
    /// it: `data` is built only then.
    fn trace(&mut self, s: Subsystem, vessel: Option<u32>, kind: &'static str, data: impl FnOnce() -> serde_json::Value) {
        let Some(t) = self.trace.as_mut() else { return };
        if !t.wants(s, vessel) {
            return;
        }
        let data = data();
        t.push(TraceRecord { subsystem: s, tick: self.clock.tick, ut: self.world.ut, vessel, group: None, kind, data });
    }

    /// The resource simulations brought in line with the world
    /// ([`Sims::sync`]), traced.
    ///
    /// The air about each vessel is looked at first, here and nowhere else:
    /// a load, a launch and a split are so given the pressure where the
    /// vessel is before their first solve, by the rule every tick goes by.
    fn sims_sync(&mut self) -> resources::ChangeSet {
        let ut = self.world.ut;
        for v in self.world.vessels.values_mut() {
            let ambient = crate::thermal::ambient_atm(&self.bodies, v, ut);
            if v.ambient_atm != ambient {
                v.ambient_atm = ambient;
                v.dirty = true;
            }
        }
        self.sims.set_tracing(self.tracing(Subsystem::Resources, None));
        let changes = self.sims.sync(&mut self.world, &self.bodies);
        self.take_resource_trace();
        changes
    }

    /// Every resource simulation advanced to `ut` ([`Sims::advance`]),
    /// traced.
    fn sims_advance(&mut self, ut: f64) -> resources::ChangeSet {
        self.sims.set_tracing(self.tracing(Subsystem::Resources, None));
        let changes = self.sims.advance(&mut self.world, &self.bodies, ut);
        self.take_resource_trace();
        changes
    }

    /// The groups of the vessels in `only` advanced to `ut`
    /// ([`Sims::advance_some`]), traced.
    fn sims_advance_some(&mut self, ut: f64, only: &BTreeSet<VesselId>) -> resources::ChangeSet {
        self.sims.set_tracing(self.tracing(Subsystem::Resources, None));
        let changes = self.sims.advance_some(&mut self.world, &self.bodies, ut, only);
        self.take_resource_trace();
        changes
    }

    /// The `resources` records the groups made on the workers, already in
    /// group-id order, stamped with the tick and filtered as the tracer
    /// asks. Each keeps its own UT: the end of the stretch it is about,
    /// which an advance in the background need not share with the world.
    fn take_resource_trace(&mut self) {
        let Some(t) = self.trace.as_mut() else { return };
        for mut r in self.sims.take_traced() {
            if t.wants(r.subsystem, r.vessel) {
                r.tick = self.clock.tick;
                t.push(r);
            }
        }
    }

    /// A `patch` record (and an `impact` record for one that ends at the
    /// surface) for each patch of `id`'s trajectory not among `before`:
    /// the patches made since.
    fn trace_patches(&mut self, id: VesselId, before: &[trajectory::Patch]) {
        if !self.tracing(Subsystem::Trajectory, Some(id)) {
            return;
        }
        let Some(v) = self.world.vessels.get(&id) else { return };
        let new: Vec<trajectory::Patch> = v.trajectory.patches.iter().filter(|p| !before.contains(p)).copied().collect();
        for p in new {
            self.trace(Subsystem::Trajectory, Some(id), "patch", || patch_json(&p));
            if p.end_kind == PatchEnd::Impact {
                self.trace(Subsystem::Trajectory, Some(id), "impact", || serde_json::json!({ "predicted": true, "body": p.orbit.body, "at_ut": p.end }));
            }
        }
    }

    /// The patches of `id`'s trajectory, where the tracer wants them: what
    /// [`Core::trace_patches`] compares with.
    fn patches_before(&self, id: VesselId) -> Vec<trajectory::Patch> {
        if !self.tracing(Subsystem::Trajectory, Some(id)) {
            return Vec::new();
        }
        self.world.vessels.get(&id).map(|v| v.trajectory.patches.clone()).unwrap_or_default()
    }

    pub fn sim_workers(&self) -> usize {
        self.sims.workers()
    }

    /// How many advances handed resource groups to the worker threads.
    #[doc(hidden)]
    pub fn sim_fan_outs(&self) -> u64 {
        self.sims.fan_outs()
    }

    /// TESTS ONLY: break `part`'s joint to its parent as the physics does
    /// when the joint's load passes its strength (VES-1): the split and its
    /// `Separate` directive, as from a step. For tests of what follows a
    /// break-up that need no load to cause it.
    #[doc(hidden)]
    pub fn break_joint_for_test(&mut self, part: PartId) {
        self.separate_at(part, 0.0, cp::SeparationReason::Broke);
    }

    /// TESTS ONLY: destroy `parts` of `vessel` as the physics does in a
    /// crash (VES-1, CREW-5), with its `DestroyParts` directive.
    #[doc(hidden)]
    pub fn destroy_parts_for_test(&mut self, vessel: VesselId, parts: &[PartId]) {
        self.destroy_parts(vessel, parts, "test");
        self.finish_flight();
    }

    /// The real-time channel's UDP port, which Welcome tells the client
    /// (architecture §4).
    pub fn set_realtime_port(&mut self, port: u16) {
        self.realtime_port = port;
    }

    /// The real-time channel's session key the last Welcome gave, while
    /// that control client is connected.
    pub fn session_key(&self) -> Option<u64> {
        self.session_key
    }

    /// Each joint's gauge after the last physics step (design §5.6), by
    /// the part on its child's side: force and torque, shares of its
    /// strength. Empty off the physics.
    pub fn joint_gauges(&self) -> &BTreeMap<PartId, (f32, f32)> {
        &self.gauges_now
    }

    /// The announcement the server made of itself (JSON), which a debug
    /// peer's Status repeats.
    pub fn set_announcement(&mut self, announcement: String) {
        self.announcement = announcement;
    }

    /// The journal the network layer is writing, which a debug peer's
    /// Status names.
    pub fn set_journal_file(&mut self, path: &str) {
        self.journal_file = path.to_string();
    }

    /// Ticks run so far: server time is this times [`TICK_STEP`].
    pub fn tick(&self) -> u64 {
        self.clock.tick
    }

    /// The clock's UT, where the world is.
    pub fn ut(&self) -> f64 {
        self.world.ut
    }

    /// The rate the clock runs at, UT seconds a second: the player's, held
    /// below it by the warp limits.
    pub fn warp_rate(&self) -> f64 {
        self.clock.rate
    }

    /// How many [`Input::Tick`]s a second of real time the network layer is
    /// to feed; `None` while the clock holds (paused, or no one to run it
    /// for). 50 at real time, 50 times the rate at physics warp, 50 above
    /// it (architecture §6).
    pub fn ticks_per_second(&self) -> Option<f64> {
        self.clock_runs().then(|| {
            let rate = self.clock.rate;
            TICKS_PER_SECOND * if rate > MAX_PHYSICS_WARP { 1.0 } else { rate }
        })
    }

    /// Whether the lockstep clock ticks now (`net::Options::lockstep`): a
    /// sample is held for a tick not yet run, and no ground the server asked
    /// for is outstanding, so that where an answer lands among the ticks
    /// does not depend on how fast it came.
    pub fn input_waiting(&self) -> bool {
        self.samples.keys().next_back().is_some_and(|t| *t > self.clock.tick) && !self.physics.awaiting_ground()
    }

    /// The client moves the clock, tick by tick (`net::Options::lockstep`),
    /// and not real time: what the UI is told of it is that it stands, and
    /// where, after each step.
    pub fn set_lockstep(&mut self, lockstep: bool) {
        self.lockstep = lockstep;
    }

    /// Whether the clock is moved by the client's samples. With no KSP it is
    /// not, lockstep or no: a debug peer's clock runs at its rate.
    fn clock_stepped(&self) -> bool {
        self.lockstep && self.control.is_some()
    }

    /// Whether ticks move the clock: a control client is connected (or,
    /// with none, a debug peer runs it) and the game is not paused.
    fn clock_runs(&self) -> bool {
        !self.clock.paused && (self.control.is_some() || self.run.is_some())
    }

    /// Whether a control client has completed the handshake and is connected.
    pub fn has_control(&self) -> bool {
        self.control.is_some()
    }

    /// Process one input at server time `now` (monotonic seconds).
    pub fn handle(&mut self, now: f64, input: Input) -> Output {
        self.now = now;
        let realtime = matches!(input, Input::Realtime(_));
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
            Input::DebugOpened(conn) => {
                self.debug_conns.insert(conn, DebugConn::default());
            }
            Input::Debug(conn, req) => self.on_debug(conn, req),
            Input::DebugClosed(conn) => {
                self.debug_conns.remove(&conn);
            }
            Input::Tick => self.on_tick(),
            Input::Realtime(packet) => self.on_realtime(packet),
        }
        self.solve_dirty();
        self.send_editor_shapes();
        // After everything else this input caused: a vessel named here is
        // one the client has already been told of.
        self.tell_active();
        // A datagram changes nothing the parts show (its sample acts at
        // its tick).
        if !realtime {
            self.tell_gauges();
            self.send_part_updates();
        }
        self.flush_topics();
        // How many control messages the client has been sent: a snapshot
        // says so, so that the client knows which directives came before it.
        let sent = self.out.control.iter().filter(|(c, _)| Some(*c) == self.control).count() as u64;
        self.control_sent += sent;
        for s in &mut self.out.realtime {
            s.control_messages = self.control_sent;
        }
        if let Some(t) = self.trace.as_mut() {
            self.out.trace = t.take();
        }
        std::mem::take(&mut self.out)
    }

    // ---- Shared machinery --------------------------------------------------

    fn clock_frame(&self) -> ClockFrame {
        ClockFrame {
            ut: self.clock.ut,
            rate: self.clock.rate,
            // With no KSP the clock stands, unless a debug peer runs it. One
            // the client steps stands between its steps, however long they
            // are apart, so nothing may be extrapolated from it.
            paused: !self.clock_runs() || self.clock_stepped(),
            server_time: self.clock.time,
            epoch: self.epoch,
        }
    }

    /// The clock starts again from where the world is: what the UI is
    /// told, and where the ticks count from.
    fn hold_clock(&mut self) {
        self.clock.ut = self.world.ut;
        self.clock.time = self.now;
        self.clock.anchor_ut = self.world.ut;
        self.clock.anchor_tick = self.clock.tick;
        self.pending.clock = true;
    }

    /// Record what the resource simulation changed, for both channels.
    fn note_changed(&mut self, changes: resources::ChangeSet) {
        for (vessel, c) in changes {
            if !c.tanks.is_empty() {
                // A cooler's activity is its heat (thermal.md).
                self.pending.thermal.insert(vessel);
                self.pending.tanks_changed(vessel, c.tanks);
            }
            if !c.thermal.is_empty() {
                self.pending.thermal.insert(vessel);
            }
            if !c.power.is_empty() {
                self.pending.power_changed(vessel, c.power);
            }
            if !c.output.is_empty() {
                // An engine's thrust changed: what it is doing may have too.
                let engine = |id: &PartId| {
                    self.world.vessels.get(&vessel).and_then(|v| v.part(*id)).is_some_and(|p| p.def().is_some_and(|d| d.engine.is_some()))
                };
                if c.output.iter().any(engine) {
                    self.pending.propulsion.insert(vessel);
                }
                self.out_parts.entry(vessel).or_default().extend(c.output);
            }
            if c.summary {
                self.pending.summary.insert(vessel);
            }
            if c.comms {
                self.pending.comms.insert(vessel);
                self.comms.invalidate();
            }
        }
    }

    /// Bring the resource simulations in line with the world: new and
    /// restructured vessels, changed demands and orbits.
    fn solve_dirty(&mut self) {
        let changes = self.sims_sync();
        self.note_changed(changes);
        if !self.pending.upserted.is_empty()
            || !self.pending.removed.is_empty()
            || !self.pending.structure.is_empty()
            || !self.pending.orbit.is_empty()
        {
            self.comms.invalidate();
        }
        self.sync_comms();
    }

    /// Bring the communications network in line with the world at its current
    /// UT, feeding any originating transmit-power changes back into each
    /// vessel's local electrical simulation (COMM-6, COMM-7, COMM-8).
    fn sync_comms(&mut self) {
        let ut = self.world.ut;
        self.sync_command_jobs();
        for _ in 0..16 {
            if !self.comms.needs_solve_at(&self.world, &self.bodies, ut, &self.bubble) {
                break;
            }
            let step = self.comms.solve(&mut self.world, &self.bodies, ut);
            for v in &step.comms_changed {
                self.pending.comms.insert(*v);
            }
            if step.power_dirty.is_empty() {
                break;
            }
            for &vid in &step.power_dirty {
                if let Some(v) = self.world.vessels.get(&vid) {
                    let parts: Vec<PartId> = v.parts.iter().filter(|p| p.has_antenna()).map(|p| p.id).collect();
                    self.pending.power_changed(vid, parts);
                }
            }
            let changes = self.sims_sync();
            self.note_changed(changes);
        }
        self.apply_command_refill();
        self.sync_science();
    }

    /// Each thermometer that is on, on a vessel the server's physics holds, takes
    /// its profile where the vessel is now (science.md SCI-5).
    fn observe_science(&mut self) {
        let ut = self.world.ut;
        let ids: Vec<VesselId> = self
            .world
            .vessels
            .values()
            .filter(|v| self.bubble.contains(&v.id) && v.parts.iter().any(|p| p.thermometer.as_ref().is_some_and(|t| t.atm_enabled)))
            .map(|v| v.id)
            .collect();
        for id in ids {
            let Some(v) = self.world.vessels.get_mut(&id) else { continue };
            let Some(body) = trajectory::body(&self.bodies, v.kinematics.body) else { continue };
            let p = v.kinematics.position;
            let altitude = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - body.radius;
            let name = body.name.clone();
            if crate::science::observe(v, &name, altitude, ut) {
                self.pending.science.insert(id);
            }
        }
    }

    /// Each armed or semi-deployed parachute on a vessel the physics holds
    /// (AERO-5) meets the air where the vessel is now (AERO-16): armed, it
    /// semi-deploys in air at its `min_pressure_atm` or more; semi-deployed,
    /// or on the way there, it deploys fully from the share it has at or
    /// below its `deploy_altitude_m` above the ground
    /// ([`Core::height_above_ground`]). A change is sent.
    fn update_chutes(&mut self, unpacked: &BTreeSet<VesselId>) {
        let ut = self.world.ut;
        for id in unpacked {
            if !self.world.vessels.get(id).is_some_and(|v| v.parts.iter().any(|p| matches!(p.chute, Some(world::ChuteState::Armed | world::ChuteState::Semi { .. })))) {
                continue;
            }
            let Some(height) = self.height_above_ground(*id) else { continue };
            let Some(v) = self.world.vessels.get_mut(id) else { continue };
            let Some(body) = trajectory::body(&self.bodies, v.kinematics.body) else { continue };
            let p = v.kinematics.position;
            let altitude = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - body.radius;
            // No air, or no altitude: nothing opens.
            let pressure_atm = body.atmosphere.as_ref().map_or(0.0, |a| a.pressure_atm(altitude));
            for part in &mut v.parts {
                let Some(def) = part.def.as_deref().and_then(|d| d.parachute.as_ref()) else { continue };
                let share = part.chute_share(ut).unwrap_or(0.0);
                let mut state = part.chute;
                if state == Some(world::ChuteState::Armed) && pressure_atm >= def.min_pressure_atm {
                    state = Some(world::ChuteState::Semi { since: ut });
                }
                if matches!(state, Some(world::ChuteState::Semi { .. })) && height <= def.deploy_altitude_m {
                    state = Some(world::ChuteState::Full { since: ut, from: share });
                }
                if state != part.chute {
                    part.chute = state;
                    self.out_parts.entry(*id).or_default().insert(part.id);
                }
            }
        }
    }

    /// Complete files go home, one at a time per vessel, as packets on the
    /// network (SCI-7); one delivered is archived, the best of its subject
    /// kept (SCI-8), and leaves its storage.
    fn sync_science(&mut self) {
        use crate::comms::{CommsJob, EndpointId, JobStatus};
        let ut = self.world.ut;
        // Packets that have ended.
        let ended: Vec<(VesselId, JobStatus)> = self
            .science_packets
            .iter()
            .filter_map(|(v, (id, _))| {
                let status = self.comms.job(*id).map_or(JobStatus::Cancelled, |j| j.status());
                (status != JobStatus::Active).then_some((*v, status))
            })
            .collect();
        for (vid, status) in ended {
            let Some((_, subject)) = self.science_packets.remove(&vid) else { continue };
            if status != JobStatus::Completed {
                continue;
            }
            let Some(v) = self.world.vessels.get_mut(&vid) else { continue };
            let name = v.name.clone();
            let mut sent = None;
            for p in &mut v.parts {
                if let Some(i) = p.files.iter().position(|f| f.subject == subject && f.complete) {
                    sent = Some(p.files.remove(i));
                    break;
                }
            }
            if let Some(file) = sent {
                let better = self.world.archive.get(&subject).is_none_or(|r| file.fidelity > r.file.fidelity);
                if better {
                    self.world.archive.insert(subject.clone(), crate::science::ArchiveRecord { file, received_at: ut, vessel: vid, vessel_name: name });
                }
                log::info!(target: "science", "{subject} received at home from vessel {vid}");
                self.pending.science.insert(vid);
            }
        }
        // A packet for each vessel with a complete file and none on its way.
        let Some(home) = self.comms.home() else { return };
        let waiting: Vec<(VesselId, String, f64)> = self
            .world
            .vessels
            .values()
            .filter(|v| !self.science_packets.contains_key(&v.id))
            .filter_map(|v| v.parts.iter().flat_map(|p| &p.files).find(|f| f.complete).map(|f| (v.id, f.subject.clone(), f.bytes)))
            .collect();
        for (vid, subject, bytes) in waiting {
            let id = self.comms.submit(CommsJob::packet(EndpointId::Vessel(vid), home, bytes as u64));
            self.science_packets.insert(vid, (id, subject));
            self.pending.science.insert(vid);
        }
    }

    /// The network's jobs for stored commands, in line with the vessels
    /// that have a store or a manned Remote Console (CMD-2, crew seats
    /// design §5): one broadcast from home; per vessel, what its consoles
    /// put into its own store on board (`Ledger::onboard`, never through
    /// the network), a broadcast of the rest of their budget, and a receive
    /// job for what its core's ceiling leaves, unless it broadcasts.
    fn sync_command_jobs(&mut self) {
        use crate::comms::{CommsJob, EndpointId};
        // Home's broadcast needs home; the receive jobs, what a console puts
        // in its own store, and its broadcast, do not.
        if let Some(home) = self.comms.home() {
            if self.command_broadcast.is_none_or(|id| !self.job_active(id)) {
                self.command_broadcast = Some(self.comms.submit(CommsJob::broadcast(home, COMMAND_TOPIC, 1e12)));
            }
        }
        let ut = self.world.ut;
        // Per vessel: (receive cap, broadcast target), bits a second.
        let mut wanted: BTreeMap<VesselId, (f64, f64)> = BTreeMap::new();
        for v in self.world.vessels.values_mut() {
            let budget = v.remote_budget(&self.world.roster);
            let ceiling = v.primary_probe().and_then(|p| p.def()).and_then(|d| d.probe.as_ref()).map_or(0.0, |d| d.receive_bytes_per_s.max(0.0));
            let mut onboard = 0.0;
            let mut changed = false;
            if let Some(l) = v.primary_probe_mut().and_then(|p| p.commands.as_mut()) {
                // A store that has reached full or empty stays there: never
                // on past a bound, which would also leave that bound behind
                // the clock (`next_console_bound`).
                changed = l.settle(ut);
                // Below capacity it takes up to its ceiling; full, only what
                // keeps it full against its decay, so that it does not fall
                // back below at once.
                let take = if l.at(ut) < l.capacity { ceiling } else { ceiling.min(l.decay) };
                onboard = budget.min(take).max(0.0);
                if (l.onboard - onboard).abs() > 1e-9 {
                    l.onboard = onboard;
                    l.rebase(ut);
                    changed = true;
                }
            }
            if changed {
                v.dirty = true;
                self.pending.comms.insert(v.id);
                self.pending.propulsion.insert(v.id);
            }
            let broadcast = (budget - onboard).max(0.0) * 8.0;
            // Without home there is no home broadcast, but another
            // vessel's console may still be heard (CMD-9).
            let receive = if broadcast > 0.0 { 0.0 } else { (ceiling - onboard).max(0.0) * 8.0 };
            if broadcast > 0.0 || receive > 0.0 {
                wanted.insert(v.id, (receive, broadcast));
            }
        }
        // Receive jobs: one per vessel, its cap changed in place; a job no
        // longer wanted leaves the network.
        let receives: Vec<(VesselId, crate::comms::JobId)> = self.command_jobs.iter().map(|(v, id)| (*v, *id)).collect();
        for (v, id) in receives {
            let cap = wanted.get(&v).map_or(0.0, |w| w.0);
            if !(cap > 0.0 && self.comms.set_rate(id, cap)) {
                self.comms.cancel(id);
                self.command_jobs.remove(&v);
            }
        }
        // Broadcasts from consoles: the same, their target changed in place.
        let broadcasts: Vec<(VesselId, crate::comms::JobId, f64)> = self.remote_broadcasts.iter().map(|(v, b)| (*v, b.0, b.1)).collect();
        for (v, id, target) in broadcasts {
            let want = wanted.get(&v).map_or(0.0, |w| w.1);
            if want > 0.0 && self.comms.set_rate(id, want) {
                if (want - target).abs() > 1e-9 {
                    if let Some(b) = self.remote_broadcasts.get_mut(&v) {
                        b.1 = want;
                    }
                    self.pending.comms.insert(v);
                }
            } else {
                self.comms.cancel(id);
                self.remote_broadcasts.remove(&v);
                self.pending.comms.insert(v);
            }
        }
        for (v, (receive, broadcast)) in wanted {
            if receive > 0.0 && !self.command_jobs.contains_key(&v) {
                let id = self.comms.submit(CommsJob::receive(EndpointId::Vessel(v), COMMAND_TOPIC, receive));
                self.command_jobs.insert(v, id);
            }
            if broadcast > 0.0 && !self.remote_broadcasts.contains_key(&v) {
                let id = self.comms.submit(CommsJob::broadcast(EndpointId::Vessel(v), COMMAND_TOPIC, broadcast));
                self.remote_broadcasts.insert(v, (id, broadcast, 0.0));
                self.pending.comms.insert(v);
            }
        }
    }

    /// When a store a Remote Console fills on board next reaches full,
    /// after the world's UT (one at or before it is settled by
    /// `sync_command_jobs`, and would end an advance's landing early): its
    /// share then moves to the broadcast (CMD-9), so an
    /// advance lands there like on a network event.
    fn next_console_bound(&self) -> f64 {
        self.world
            .vessels
            .values()
            .filter_map(|v| v.primary_probe()?.commands)
            .filter(|l| l.onboard > 0.0 && l.level.rate > 0.0)
            .filter_map(|l| l.bound())
            .filter(|t| *t > self.world.ut)
            .fold(f64::INFINITY, f64::min)
    }

    fn job_active(&self, id: crate::comms::JobId) -> bool {
        self.comms.job(id).is_some_and(|j| j.status() == crate::comms::JobStatus::Active)
    }

    /// What the network delivers to each store, as its refill (CMD-2): its
    /// receive job's rate, or nothing without one. A change in what a
    /// console's broadcast delivers is news for its vessel too.
    fn apply_command_refill(&mut self) {
        let ut = self.world.ut;
        let ids: Vec<VesselId> = self.world.vessels.keys().copied().collect();
        for vid in ids {
            let refill = self.command_jobs.get(&vid).and_then(|id| self.comms.job(*id)).map_or(0.0, |j| j.allocated_rate_bps()) / 8.0;
            let Some(v) = self.world.vessels.get_mut(&vid) else { continue };
            let Some(l) = v.primary_probe_mut().and_then(|p| p.commands.as_mut()) else { continue };
            if (l.refill - refill).abs() > 1e-9 {
                l.refill = refill;
                l.rebase(ut);
                v.dirty = true;
                self.pending.comms.insert(vid);
                self.pending.propulsion.insert(vid);
            }
        }
        for (vid, (id, _, last)) in self.remote_broadcasts.iter_mut() {
            let rate = self.comms.job(*id).map_or(0.0, |j| j.allocated_rate_bps());
            if (*last - rate).abs() > 1e-9 {
                *last = rate;
                self.pending.comms.insert(*vid);
            }
        }
    }

    /// Bring every resource simulation to the world's UT: before anything
    /// that reads the whole world (a save, a desired world).
    fn catch_up(&mut self) {
        let ut = self.world.ut;
        let changes = self.sims_advance(ut);
        self.note_changed(changes);
        self.background_advanced = self.now;
    }

    /// The vessels some topic connection is watching: their simulations are
    /// kept at the clock like those of materialised vessels.
    fn watched(&self) -> BTreeSet<VesselId> {
        use tp::TopicKind as K;
        self.topic_conns
            .values()
            .flat_map(|c| c.subs.values())
            .filter(|(kind, _)| {
                matches!(
                    kind,
                    K::VesselStructure
                        | K::VesselTanks
                        | K::VesselPower
                        | K::VesselOrbit
                        | K::VesselStaging
                        | K::VesselComms
                        | K::VesselPropulsion
                        | K::VesselThermal
                        | K::VesselCrew
                        | K::VesselControl
                        | K::VesselScience
                        | K::VesselLegs
                )
            })
            .map(|(_, id)| *id)
            .collect()
    }

    /// Tell the player something: on the control client's screen, for a
    /// while, and in the log.
    fn notice(&mut self, text: String) {
        self.tell(text, false);
    }

    /// Tell the player something they must close to be rid of.
    fn must_read(&mut self, text: String) {
        self.tell(text, true);
    }

    fn tell(&mut self, text: String, must_read: bool) {
        log::info!(target: "notice", "{text}");
        self.send_control(cp::server_to_client::Kind::Notice(cp::Notice { text, must_read }));
    }

    /// The launch site's body, which the editor's craft is analysed over.
    fn site_body(&self) -> Option<&nova_sim::Body> {
        let site = self.catalog.site(EDITOR_SITE)?;
        self.bodies.bodies().iter().find(|b| b.id.0 == site.body)
    }

    /// Whether a UI watches a world topic of this kind.
    fn watches(&self, kind: tp::TopicKind) -> bool {
        self.topic_conns.values().filter(|c| c.welcomed).flat_map(|c| c.subs.values()).any(|(k, _)| *k == kind)
    }

    /// The editor's aerodynamic analysis (`aero::editor_analysis`), worked
    /// out again when a UI watches it and the open document, the
    /// condition or the site's body is not what it is of: on a change,
    /// never per frame (AERO-19). `true` if it changed, or went with the
    /// document.
    fn refresh_editor_aero(&mut self) -> bool {
        let Some(doc) = &self.world.editor else {
            return self.editor_aero.take().is_some();
        };
        if !self.watches(tp::TopicKind::EditorAero) {
            return false;
        }
        let site = self.site_body().map(|b| b.id.0);
        if self.editor_aero.as_ref().is_some_and(|a| a.is_of(doc, &self.aero_condition, site)) {
            return false;
        }
        let frame = crate::aero::editor_analysis(doc, &self.catalog, &self.bodies, site, &self.aero_condition, self.sims.pool());
        self.editor_aero = Some(EditorAeroOf { of: DocOf::new(doc), condition: self.aero_condition, site, frame });
        true
    }

    /// Set the condition the editor's analysis is at (topic-protocol.md
    /// §5.14).
    fn op_set_aero_condition(&mut self, c: &tp::SetAeroCondition) -> Outcome {
        let Some(condition) = c.condition else {
            return Outcome::new(cp::Status::InvalidArgument, "the command gives no condition");
        };
        let body = self.site_body().map(|b| (b.name.as_str(), b.atmosphere.as_ref()));
        if let Err(why) = crate::aero::check_condition(&condition, body) {
            return Outcome::new(cp::Status::InvalidArgument, why);
        }
        self.aero_condition = condition;
        self.pending.editor_aero = true;
        Outcome::ok()
    }

    /// The editor's previews, worked out again when the open document is
    /// not the one they are of (`preview::Preview::of`): on a change, never
    /// per frame.
    fn refresh_preview(&mut self) {
        let Some(doc) = &self.world.editor else {
            self.preview = None;
            return;
        };
        if self.preview.is_some() && self.preview_of.as_ref().is_some_and(|of| of.is(doc)) {
            return;
        }
        self.preview = Some(crate::preview::Preview::of(doc, &self.catalog));
        self.preview_of = Some(DocOf::new(doc));
    }

    /// The figures of the stages still to fire of `vessels`
    /// (`preview::vessel_stages`), for the `VESSEL_STAGING` frames about to
    /// be sent: worked out when a vessel's stages change or a UI
    /// subscribes, never per frame.
    fn vessel_previews(&self, vessels: BTreeSet<VesselId>) -> BTreeMap<VesselId, topics::VesselPreview> {
        vessels
            .into_iter()
            .filter(|v| self.world.vessels.contains_key(v))
            .map(|v| (v, crate::preview::vessel_stages(&self.world, v)))
            .collect()
    }

    /// Whether an engine on the vessel is giving thrust.
    fn burning(&self, vessel: VesselId) -> bool {
        self.world.vessels.get(&vessel).is_some_and(|v| {
            v.parts.iter().any(|p| world::engine_state(v, p, &self.world.roster, self.world.ut) == world::EngineState::Burning)
        })
    }

    /// Owe a `VESSEL_STRESS` frame for every watched vessel whose loaded
    /// joints differ from its last frame's, once [`STRESS_INTERVAL`] has
    /// passed since that frame (topic-protocol §5.15). A change held back is
    /// sent with the first input after the interval: while the clock ticks,
    /// a tick's; while it holds (paused, or a lockstep clock waiting), not
    /// until some input comes, which is when the core next runs.
    fn refresh_stress(&mut self, pending: &mut topics::Pending) {
        let watched: BTreeSet<VesselId> = self
            .topic_conns
            .values()
            .filter(|c| c.welcomed)
            .flat_map(|c| c.subs.values())
            .filter(|(kind, _)| *kind == tp::TopicKind::VesselStress)
            .map(|(_, id)| *id)
            .collect();
        self.stress_sent.retain(|v, _| watched.contains(v));
        for id in watched {
            let Some(v) = self.world.vessels.get(&id) else {
                self.stress_sent.remove(&id);
                continue;
            };
            let joints = topics::stress_joints(v, &self.gauges);
            // Sent whole by `frames` anyway (a new timeline, the vessel
            // come into being, its joints changed).
            let answered = pending.reset || pending.upserted.contains(&id) || pending.structure.contains(&id);
            let owed = match self.stress_sent.get(&id) {
                _ if answered => false,
                Some((_, sent)) if *sent == joints => continue,
                Some((at, _)) if self.now - at < STRESS_INTERVAL => continue,
                _ => true,
            };
            if owed {
                pending.stress.insert(id);
            }
            self.stress_sent.insert(id, (self.now, joints));
        }
    }

    /// Owe a `VESSEL_STAGING` frame for every watched vessel whose burning
    /// stage's figures are stale: an engine started or stopped burning, or
    /// one has burnt for [`FIGURES_REFRESH`] since they were worked out.
    /// The same for `VESSEL_LEGS` (landing-legs.md LEG-17), at the same
    /// most.
    fn refresh_legs(&mut self, pending: &mut topics::Pending) {
        let watched: BTreeSet<VesselId> = self
            .topic_conns
            .values()
            .filter(|c| c.welcomed)
            .flat_map(|c| c.subs.values())
            .filter(|(kind, _)| *kind == tp::TopicKind::VesselLegs)
            .map(|(_, id)| *id)
            .collect();
        self.legs_sent.retain(|v, _| watched.contains(v));
        for id in watched {
            let Some(v) = self.world.vessels.get(&id) else {
                self.legs_sent.remove(&id);
                continue;
            };
            let legs = topics::vessel_legs(v, self.world.ut);
            let answered = pending.reset || pending.upserted.contains(&id) || pending.structure.contains(&id);
            let owed = match self.legs_sent.get(&id) {
                _ if answered => false,
                Some((_, sent)) if *sent == legs => continue,
                Some((at, _)) if self.now - at < STRESS_INTERVAL => continue,
                _ => true,
            };
            if owed {
                pending.legs.insert(id);
            }
            self.legs_sent.insert(id, (self.now, legs));
        }
    }

    fn refresh_burning_figures(&mut self, pending: &mut topics::Pending) {
        let watched: BTreeSet<VesselId> = self
            .topic_conns
            .values()
            .filter(|c| c.welcomed)
            .flat_map(|c| c.subs.values())
            .filter(|(kind, _)| *kind == tp::TopicKind::VesselStaging)
            .map(|(_, id)| *id)
            .collect();
        self.figures_at.retain(|v, _| watched.contains(v));
        for v in watched {
            let burning = self.burning(v);
            let stale = match self.figures_at.get(&v) {
                Some(&(at, was)) => burning != was || (burning && self.now - at >= FIGURES_REFRESH),
                None => false,
            };
            if stale {
                pending.figures.insert(v);
            }
        }
    }

    fn flush_topics(&mut self) {
        let mut pending = std::mem::take(&mut self.pending);
        self.refresh_burning_figures(&mut pending);
        self.refresh_stress(&mut pending);
        self.refresh_legs(&mut pending);
        let mut results = std::mem::take(&mut self.topic_results);
        if pending.is_empty() && results.is_empty() {
            return;
        }
        if pending.editor || pending.editor_aero || pending.reset {
            pending.editor_aero = self.refresh_editor_aero();
        }
        if pending.editor {
            self.refresh_preview();
            // The dialog over the editor shows the document as it is now.
            if self.launch_draft.as_ref().is_some_and(|d| d.launcher.is_empty()) {
                self.refresh_launch_setup();
            }
        }
        // A kerbal launched, lost or recovered: who can be picked changed.
        if self.launch_draft.is_some() && self.launch_roster != self.roster_state() {
            self.refresh_launch_setup();
        }
        pending.launch_setup |= std::mem::take(&mut self.pending.launch_setup);
        let owed = topics::staging_owed(self.topic_conns.values(), &pending);
        for v in &owed {
            let burning = self.burning(*v);
            self.figures_at.insert(*v, (self.now, burning));
        }
        let staging = self.vessel_previews(owed);
        let clock = self.clock_frame();
        let view = topics::View {
            world: &self.world,
            catalog: &self.catalog,
            bodies: &self.bodies,
            bubble: &self.bubble,
            osculating: &self.osculating,
            history: (self.history.undo_steps(), self.history.redo_steps()),
            unsaved: self.unsaved(),
            saved_file: self.saved.as_ref().map_or("", |s| s.file.as_str()),
            craft_files: &self.craft_files,
            launch_setup: self.launch_setup.as_ref(),
            preview: self.preview.as_ref(),
            editor_aero: self.editor_aero.as_ref().map(|a| &a.frame),
            staging: &staging,
            comms: &self.comms,
            science_packets: &self.science_packets,
            gauges: &self.gauges,
        };
        for (&conn, state) in &self.topic_conns {
            let mut events = topics::frames(&view, &clock, state, &pending);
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
                    editor: outcome.editor,
                    crafts: outcome.crafts,
                })),
            )),
            Origin::Topic(conn, id) => self.topic_results.push((
                conn,
                tp::CommandResult { id, status: topic_status(outcome.status) as i32, message: outcome.message },
            )),
            Origin::Debug(conn, id) => {
                if self.debug_conns.contains_key(&conn) {
                    let result = cp::CommandResult {
                        id,
                        status: outcome.status as i32,
                        message: outcome.message,
                        vessel: outcome.vessel,
                        install: outcome.install,
                        editor: outcome.editor,
                        crafts: outcome.crafts,
                    };
                    self.out.debug.push((conn, dp::DebugResponse { id, kind: Some(dp::debug_response::Kind::Control(result)) }));
                }
            }
        }
    }

    fn send_control(&mut self, kind: cp::server_to_client::Kind) {
        if let Some(conn) = self.control {
            self.trace_directive(&kind);
            self.out.control.push((conn, s2c(kind)));
        }
    }

    /// A `directive` record for a structure directive or a desired world
    /// being sent, summarised by vessel and part counts.
    fn trace_directive(&mut self, kind: &cp::server_to_client::Kind) {
        use cp::server_to_client::Kind as K;
        if !self.tracing(Subsystem::Structure, None) {
            return;
        }
        let pieces = |result: &[cp::VesselIdentity]| -> Vec<serde_json::Value> {
            result.iter().map(|r| serde_json::json!({ "vessel": r.vessel, "parts": r.parts.len() })).collect()
        };
        let (vessel, data) = match kind {
            K::Separate(s) => (Some(s.vessel), serde_json::json!({ "directive": "separate", "id": s.id, "part": s.part, "pieces": pieces(&s.result) })),
            K::DestroyParts(d) => {
                (Some(d.vessel), serde_json::json!({ "directive": "destroy_parts", "id": d.id, "parts": d.parts.len(), "pieces": pieces(&d.result) }))
            }
            K::Reconcile(r) => {
                let materialised: Vec<serde_json::Value> = r
                    .vessels
                    .iter()
                    .map(|v| serde_json::json!({ "vessel": v.vessel, "parts": v.definition.as_ref().map_or(0, |d| d.structure.as_ref().map_or(0, |s| s.parts.len())) }))
                    .collect();
                let ghosts: Vec<serde_json::Value> = r.ghosts.iter().map(|g| serde_json::json!({ "vessel": g.vessel, "parts": g.part_count })).collect();
                (
                    None,
                    serde_json::json!({
                        "directive": "reconcile",
                        "epoch": r.epoch,
                        "active_vessel": r.active_vessel,
                        "fresh_scene": r.fresh_scene,
                        "last_separation": r.last_separation,
                        "materialised": materialised,
                        "ghosts": ghosts,
                    }),
                )
            }
            _ => return,
        };
        self.trace(Subsystem::Structure, vessel, "directive", || data);
    }

    /// The vessels to materialise when the flight scene is entered: the
    /// active vessel and those within range of it.
    fn reset_bubble(&mut self) {
        self.bubble.clear();
        self.active_position = None;
        if self.world.scene != Scene::Flight {
            return;
        }
        let ut = self.world.ut;
        let Some(active) = self.world.vessels.get(&self.world.active_vessel) else { return };
        let (body, at) = active.position_at(&self.bodies, ut);
        self.active_position = Some((body, at));
        for v in self.world.vessels.values() {
            let (b, p) = v.position_at(&self.bodies, ut);
            if v.id == active.id || (b == body && distance(p, at) < BUBBLE_ENTER) {
                self.bubble.insert(v.id);
            }
        }
    }

    /// Put a vessel on rails inside the server (rails warp, out of physics
    /// range, out of flight; design §5.2): on the ground if it stands
    /// there, otherwise on the orbit of its state, its centre of mass's
    /// (D16) where the physics holds it. The physics lets go of it.
    fn put_on_rails(&mut self, id: VesselId) {
        let ut = self.world.ut;
        let com = self.physics.centre_of_mass_motion(id);
        self.physics.forget(id);
        let Some(v) = self.world.vessels.get_mut(&id) else { return };
        if v.on_rails() {
            return;
        }
        v.carried = None;
        // On rails nothing acts and nothing is booked (CTL-4).
        if std::mem::take(&mut v.attitude.applied) != Allocation::default() {
            v.dirty = true;
        }
        v.attitude.authority = Authority::default();
        // And KSP draws nothing working on it.
        for part in std::mem::take(&mut v.attitude.told).parts.into_keys() {
            self.told.remove(&part);
            self.out_parts.entry(id).or_default().insert(part);
        }
        if !v.landed() {
            let k = v.kinematics;
            let (position, velocity) = com.unwrap_or((k.position, k.velocity));
            let orbit = trajectory::body(&self.bodies, k.body)
                .and_then(|b| orbit::from_state(b.mu, position, velocity, ut))
                .map(|elements| Orbit { body: k.body, elements });
            if let Some(o) = orbit {
                v.set_orbit(&self.bodies, o, ut);
                self.pending.orbit.insert(id);
                self.pending.summary.insert(id);
                self.trace(Subsystem::Trajectory, Some(id), "rails_on", || {
                    serde_json::json!({ "on": "orbit", "state": state_json(k.body, position, velocity, k.situation), "orbit": orbit_json(&o) })
                });
                self.trace_patches(id, &[]);
                return;
            }
            log::warn!(target: "orbit", "vessel {id} has no orbit where it was left (body {}, {:?}, {:?}); it is held there", k.body, k.position, k.velocity);
        }
        if v.set_surface(&self.bodies, ut).is_none() {
            log::warn!(target: "orbit", "vessel {id} is at body {}, which is not known", v.kinematics.body);
        }
        let k = v.kinematics;
        self.pending.orbit.insert(id);
        self.pending.summary.insert(id);
        self.trace(Subsystem::Trajectory, Some(id), "rails_on", || {
            serde_json::json!({ "on": "surface", "state": state_json(k.body, k.position, k.velocity, k.situation) })
        });
    }

    /// Tell the control client the scene (if it changed, or `force`) and the
    /// desired world for it (architecture §7): the vessels of the bubble to
    /// materialise, every other vessel as a ghost.
    fn send_desired_world(&mut self, force_scene: bool) {
        self.send_world(force_scene, false);
    }

    fn send_world(&mut self, force_scene: bool, fresh_scene: bool) {
        if self.control.is_none() {
            return;
        }
        let scene = self.world.scene;
        if force_scene || self.client_scene != Some(scene) {
            self.client_scene = Some(scene);
            self.send_control(cp::server_to_client::Kind::EnterScene(cp::EnterScene {
                scene: scene_to_control(scene) as i32,
            }));
            // The editor is told what it is to hold as it is entered.
            self.send_editor_craft(true);
        }
        if scene != Scene::Editor {
            // Out of the editor: what it was told there is over.
            self.directive_sent = None;
        }
        if scene != Scene::Flight {
            // Nothing is materialised outside flight.
            self.bubble.clear();
        }
        self.bubble.retain(|id| self.world.vessels.contains_key(id));
        // What is not materialised is on rails; and the state the client is
        // given is the state at this UT.
        let outside: Vec<VesselId> =
            self.world.vessels.keys().copied().filter(|id| !self.bubble.contains(id)).collect();
        for id in outside {
            self.put_on_rails(id);
        }
        self.catch_up();
        self.solve_dirty();
        self.world.settle(&self.bodies);
        let ut = self.world.ut;
        // Every vessel materialised has its model, built at once if it has
        // none of its shape as it is now (aero Decision 11).
        self.aero.retain(&self.bubble);
        let stale: Vec<VesselId> = self
            .bubble
            .iter()
            .copied()
            .filter(|id| self.world.vessels.get(id).is_some_and(|v| !self.aero.is_current(v)))
            .collect();
        if !stale.is_empty() {
            self.build_models(&stale, "reconcile");
        }
        let mut reconcile = cp::Reconcile {
            epoch: self.epoch,
            ut,
            active_vessel: self.world.active_vessel,
            last_separation: self.last_separation,
            fresh_scene,
            crew: save::crew_to_proto(&self.world),
            ..Default::default()
        };
        self.client_active = Some(self.world.active_vessel);
        for v in self.world.vessels.values() {
            if self.bubble.contains(&v.id) {
                let definition = save::vessel_to_proto(v, ut);
                reconcile.vessels.push(cp::DesiredVessel {
                    vessel: v.id,
                    structure_hash: definition.structure_hash.clone(),
                    structure_revision: v.revision,
                    definition: Some(definition),
                    kinematics: Some(kinematics_to_proto(&v.kinematics)),
                    orbit: v.orbit.as_ref().map(orbit_to_proto),
                    throttle: v.throttle,
                    outputs: vessel_part_outputs(v, &self.world.roster, ut, self.world.kerbal_mass_kg, None),
                    kind: kind_to_proto(v.kind) as i32,
                });
                self.out_full.insert(v.id);
            } else {
                reconcile.ghosts.push(cp::GhostVessel {
                    vessel: v.id,
                    name: v.name.clone(),
                    orbit: v.orbit.as_ref().map(orbit_to_proto),
                    kind: kind_to_proto(v.kind) as i32,
                    kinematics: Some(kinematics_to_proto(&v.kinematics)),
                    part_count: v.parts.len() as u32,
                    root_part: v.parts.first().map(|p| p.name.clone()).unwrap_or_default(),
                });
            }
        }
        self.pending.summary.extend(self.world.vessels.keys().copied());
        self.send_control(cp::server_to_client::Kind::Reconcile(reconcile));
        self.update_warp();
    }

    /// Replace the world with one from another timeline: load, quickload,
    /// revert, new game.
    fn replace_world(&mut self, world: World) {
        // The ground is the same on every timeline: what this one kept
        // stays, with what the new one brings.
        let kept = std::mem::take(&mut self.world.terrain);
        self.world = world;
        self.saved_as = None;
        self.ground_changes.clear();
        self.follow_edits();
        for (k, q) in kept {
            self.world.terrain.entry(k).or_insert(q);
        }
        // Of both, only what the new world's vessels on the ground need
        // (its vessels in the physics are built at the next step, and keep
        // what their sweep covers then).
        self.physics.prune_terrain(&mut self.world, &self.bodies);
        self.world.kerbal_mass_kg = self.catalog.kerbal_mass_kg();
        self.world.play_by(self.cfg.rules);
        self.world.nova_terrain = self.cfg.nova_terrain;
        self.in_game = true;
        self.history.clear();
        self.set_saved(None);
        self.sims.clear();
        self.aero.clear();
        self.comms.reset(&self.catalog, &self.bodies);
        // The network's jobs went with it, science's packets among them
        // (a file not yet home is sent again from the new timeline).
        self.command_broadcast = None;
        self.command_jobs.clear();
        self.remote_broadcasts.clear();
        self.science_packets.clear();
        self.epoch = self.epoch.wrapping_add(1).max(1);
        self.pending = Pending { reset: true, ..Default::default() };
        self.out_full.clear();
        self.out_parts.clear();
        self.out_control.clear();
        self.out_engines.clear();
        // Bodies and answers of the timeline that is gone: each vessel
        // held is built again from the world's kinematics.
        self.physics.clear(&self.bodies, &self.scenery);
        // Samples of the old timeline are not applied to the new one.
        self.drop_input();
        self.last_velocity.clear();
        self.gauges.clear();
        self.gauges_now.clear();
        self.told.clear();
        for v in self.world.vessels.values_mut() {
            v.attitude.told = Allocation::default();
            v.attitude.applied = Allocation::default();
        }
        self.split_from.clear();
        self.osculating.clear();
        self.end_flight = None;
        self.warp_limit = (0.0, 0.0);
        self.lagging = false;
        // A new timeline (a new game, a load, a quickload, a revert) starts
        // at real time, as stock's does: the warp the player had asked for
        // was of the world that is gone.
        self.clock.nominal = 1.0;
        // Trajectories are not saved: they follow from each orbit.
        let ut = self.world.ut;
        for v in self.world.vessels.values_mut() {
            if let Some(o) = v.orbit {
                v.trajectory = trajectory::Trajectory::new(&self.bodies, o, ut);
            }
        }
        if self.trace.is_some() {
            let ids: Vec<VesselId> = self.world.vessels.values().filter(|v| v.orbit.is_some()).map(|v| v.id).collect();
            for id in ids {
                self.trace_patches(id, &[]);
            }
        }
        self.physics.ready_caves(&self.world, &self.bodies, self.sims.pool(), true);
        self.reset_bubble();
        // The rate the new timeline runs at (real time, or below it where an
        // event on it is near), before the anchor is checked at it.
        self.update_warp();
        self.clock.ut = self.world.ut;
        self.clock.time = self.now;
        // UT counted on from where the saved game counted it, if that is
        // where it is at this rate (the same steps give the same bits).
        let (anchor, ticks) = self.world.clock_anchor;
        let step = if self.clock.rate > MAX_PHYSICS_WARP { TICK_STEP * self.clock.rate } else { TICK_STEP };
        // (Ticks are counted modulo 2^64: a fresh server, its tick behind
        // the save's anchor, counts on as the saved one did.)
        if anchor + ticks as f64 * step == self.world.ut {
            self.clock.anchor_ut = anchor;
            self.clock.anchor_tick = self.clock.tick.wrapping_sub(ticks);
        } else {
            self.clock.anchor_ut = self.world.ut;
            self.clock.anchor_tick = self.clock.tick;
        }
        self.solve_dirty();
        self.send_terrain_edits();
        self.send_desired_world(true);
    }

    fn save_dir(&self) -> PathBuf {
        self.cfg.data_dir.join("saves")
    }

    fn save_path(&self, name: &str) -> PathBuf {
        self.save_dir().join(format!("{name}.nvs"))
    }

    /// Every file in the saves directory, in name order.
    fn save_files(&self) -> Vec<String> {
        let mut files: Vec<String> = match std::fs::read_dir(self.save_dir()) {
            Ok(dir) => dir.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect(),
            Err(_) => Vec::new(),
        };
        files.sort();
        files
    }

    /// Whether anything is there under this save's name.
    fn save_exists(&self, name: &str) -> bool {
        // (A look that fails is not a save that is not there.)
        !matches!(std::fs::symlink_metadata(self.save_path(name)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    }

    /// Whether the file of this name is as this server last loaded or wrote
    /// it, which its size and time tell. That costs one look at the file
    /// system: an ordinary save opens nothing, and a file another program
    /// has put there is noticed.
    fn is_own_save(&self, name: &str) -> bool {
        let stamp = save::stamp(&self.save_path(name));
        stamp.is_some() && self.own_saves.get(name) == Some(&stamp)
    }

    /// Why this server cannot open the save of this name; nothing is wrong
    /// with one that is not there.
    fn save_opens(&self, name: &str) -> Result<(), save::SaveError> {
        match std::fs::read(self.save_path(name)) {
            Ok(bytes) => save::decode_on(&self.catalog, &bytes, self.cfg.nova_terrain).map(|_| ()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(save::SaveError::Io(e)),
        }
    }

    /// Make way for the save of this name. A file this server cannot open is
    /// set aside and the player told; so is a sound `persistent` that is not
    /// this game's own, which nobody asked to have replaced (a save the
    /// player asks for by name does replace a sound one). The other ground's
    /// is not touched. `Err`: nothing may be written, and why. (What the
    /// player is told in play holds no path: a replay's is another.)
    fn make_way_for_save(&mut self, name: &str) -> Result<(), Outcome> {
        if self.is_own_save(name) || !self.save_exists(name) {
            return Ok(());
        }
        let path = self.save_path(name);
        let (aside, what) = match self.save_opens(name) {
            Ok(()) if name == PERSISTENT => (save::Aside::Old, "was not written by the game you are playing"),
            Ok(()) => return Ok(()),
            Err(why @ save::SaveError::OtherGround { nova }) => {
                log::warn!(target: "save", "{} is not written over: {why}", path.display());
                let made = if nova { "Nova's" } else { "KSP's" };
                return Err(Outcome::new(
                    cp::Status::Refused,
                    format!("The game was not saved: {name}.nvs in Nova's saves folder is a game made on {made} terrain, which this one would replace. Move that file away, then save again (a quicksave, or any change of scene)."),
                ));
            }
            Err(why) => {
                log::error!(target: "save", "{} cannot be opened: {why}", path.display());
                (save::Aside::Unreadable, "could not be opened")
            }
        };
        match save::set_aside(&path, aside) {
            Ok(kept) => {
                log::warn!(target: "save", "{} is kept as {kept}", path.display());
                let mut text = format!("The save {name}.nvs {what}. It was not replaced: it is kept as {kept} in Nova's saves folder, and your game is saved beside it.");
                if aside == save::Aside::Old {
                    text.push_str(&format!("\n\n{}", how_to_go_back(&kept)));
                }
                self.must_read(text);
                Ok(())
            }
            Err(e) => {
                log::error!(target: "save", "{} cannot be set aside: {e}", path.display());
                Err(Outcome::new(
                    cp::Status::Refused,
                    format!("The game was not saved: {name}.nvs in Nova's saves folder {what}, and it could not be kept under another name to make room ({e}). Move that file away, then save again (a quicksave, or any change of scene)."),
                ))
            }
        }
    }

    /// A new game begins: keep the saves of the one before it aside, which
    /// its own would replace. What the player is to be told, if there were
    /// any. `Err`: one cannot be kept (its file, and why), and all are where
    /// they were.
    fn keep_old_game(&mut self) -> Result<Option<String>, (PathBuf, std::io::Error)> {
        // Each with what is said of it, and whether this server opens it.
        let mut kept: Vec<(&str, String, &str, bool)> = Vec::new();
        for name in GAME_SAVES {
            if !self.save_exists(name) {
                continue;
            }
            let path = self.save_path(name);
            let (aside, state, opens) = match self.save_opens(name) {
                Ok(()) => (save::Aside::Old, "is kept as", true),
                // As sound a game, but not one to go back to from here.
                Err(save::SaveError::OtherGround { nova: true }) => (save::Aside::Old, "was made on Nova's terrain, and is kept as", false),
                Err(save::SaveError::OtherGround { nova: false }) => (save::Aside::Old, "was made on KSP's terrain, and is kept as", false),
                Err(why) => {
                    log::error!(target: "save", "{} cannot be opened: {why}", path.display());
                    (save::Aside::Unreadable, "could not be opened, and is kept as", false)
                }
            };
            match save::set_aside(&path, aside) {
                Ok(file) => {
                    log::info!(target: "save", "a new game: {} is kept as {file}", path.display());
                    kept.push((name, file, state, opens));
                }
                Err(e) => {
                    log::error!(target: "save", "{} cannot be set aside: {e}", path.display());
                    for (name, file, ..) in kept {
                        if let Err(e) = std::fs::rename(self.save_dir().join(&file), self.save_path(name)) {
                            log::error!(target: "save", "{file} could not be given its name back: {e}");
                        }
                    }
                    return Err((path, e));
                }
            }
        }
        if kept.is_empty() {
            return Ok(None);
        }
        let mut text = "A new game was started. Nothing of the old one was deleted; in Nova's saves folder:".to_string();
        for (name, file, state, _) in &kept {
            let what = if *name == PERSISTENT { "The saved game" } else { "Its quicksave" };
            text.push_str(&format!("\n\n{what} {state} {file}."));
        }
        // The later of the two states first.
        if let Some((_, file, ..)) = kept.iter().find(|(.., opens)| *opens) {
            text.push_str(&format!("\n\n{}", how_to_go_back(file)));
        }
        Ok(Some(text))
    }

    /// What the player who enters a game and finds none is told of those
    /// kept aside before, the last kept first.
    fn games_kept_before(&self) -> Option<String> {
        const SHOWN: usize = 4;
        let mut kept: Vec<(u32, String)> = self.save_files().into_iter().filter(|f| f.starts_with("persistent.nvs.")).filter_map(|f| Some((save::aside_number(&f, "nvs")?, f))).collect();
        kept.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        if kept.is_empty() {
            return None;
        }
        let names: Vec<&str> = kept.iter().take(SHOWN).map(|(_, f)| f.as_str()).collect();
        let more = if kept.len() > SHOWN { format!(" (and {} more)", kept.len() - SHOWN) } else { String::new() };
        Some(format!(
            "There was no saved game (persistent.nvs), so a new one was started. Games kept aside earlier are still in Nova's saves folder: {}{more}.\n\nTo go back to one: with KSP at its main menu, put it in the place of persistent.nvs and start the game. One marked unreadable opens only in a Nova that can read it.",
            names.join(", ")
        ))
    }

    /// Why no vessel is put into a world nobody has entered: there is a game
    /// to resume, which entering it does (`op_request_scene`).
    fn game_to_enter_first(&self) -> Option<Outcome> {
        (!self.in_game && GAME_SAVES.iter().any(|name| self.save_exists(name)))
            .then(|| Outcome::new(cp::Status::Refused, "There is a saved game: enter it from the main menu first."))
    }

    /// The game's save as it stands: the whole world at one UT.
    fn encode_save(&mut self) -> Vec<u8> {
        self.change_ground(true);
        self.catch_up();
        self.solve_dirty();
        self.world.settle(&self.bodies);
        self.physics.prune_terrain(&mut self.world, &self.bodies);
        save::encode(&self.world)
    }

    /// The one way a save is written in its place. It never replaces a file this server
    /// could not open ([`Core::make_way_for_save`]), however the game being
    /// saved was come to.
    fn write_save(&mut self, name: &str) -> Outcome {
        if let Err(refused) = self.make_way_for_save(name) {
            return refused;
        }
        let bytes = self.encode_save();
        let path = self.save_path(name);
        match save::write_atomic(&path, &bytes) {
            Ok(()) => {
                if name == PERSISTENT {
                    self.saved_as = Some(sha256(&bytes));
                }
                log::info!(target: "save", "saved {} at UT {:.3}", path.display(), self.world.ut);
                self.own_saves.insert(name.to_string(), save::stamp(&path));
                Outcome::ok()
            }
            Err(e) => {
                log::error!(target: "save", "saving {} failed: {e}", path.display());
                Outcome::new(
                    cp::Status::Internal,
                    format!("The game was not saved: {name}.nvs could not be written in Nova's saves folder ({e}). See that the disk has room and the folder can be written to, then save again (a quicksave, or any change of scene)."),
                )
            }
        }
    }

    /// Write the single persistent save (`persistent.nvs`) if a game has been
    /// entered or loaded on this server. Replaced by named saves in issue #137.
    pub fn save_persistent(&mut self) {
        if self.in_game && !(self.world.scene == Scene::MainMenu && self.leave_the_save_put_there()) {
            self.autosave();
        }
    }

    /// With KSP at its main menu, a sound `persistent` that is not the
    /// server's is the game the player is about to enter, in this session
    /// or the next: it stays, and nothing is saved over it. The game that
    /// was being played was saved on the way to the menu, in the place the
    /// player has put the other; if it was not, or has changed since, it is
    /// kept under another name. Whether there is such a file.
    fn leave_the_save_put_there(&mut self) -> bool {
        if self.is_own_save(PERSISTENT) || !self.save_exists(PERSISTENT) || !matches!(self.save_opens(PERSISTENT), Ok(()) | Err(save::SaveError::OtherGround { .. })) {
            return false;
        }
        let path = self.save_path(PERSISTENT);
        log::info!(target: "save", "{} was put there by another program, and is left as it is", path.display());
        let bytes = self.encode_save();
        let hash = sha256(&bytes);
        if self.saved_as == Some(hash) {
            return true;
        }
        match save::write_beside(&path, save::Aside::Old, &bytes) {
            Ok(kept) => {
                log::info!(target: "save", "the game that was being played is kept as {kept}");
                self.saved_as = Some(hash);
                self.must_read(format!(
                    "The save persistent.nvs was not written by the game you were playing, and was left as it is. The game you were playing is kept as {kept} in Nova's saves folder.\n\n{}",
                    how_to_go_back(&kept)
                ));
            }
            Err(e) => {
                log::error!(target: "save", "the game that was being played could not be kept beside {}: {e}", path.display());
                self.must_read(format!(
                    "The game you were playing was not saved: persistent.nvs in Nova's saves folder is another game, which was left as it is, and yours could not be written beside it ({e}). See that the disk has room and the folder can be written to; it is tried again when KSP is closed."
                ));
            }
        }
        true
    }

    /// Save the game being played, or the one that has just taken its
    /// place, as `persistent`.
    fn autosave(&mut self) {
        // Nobody asked for this one, so nobody is answered: a player whose
        // game is not being saved is told.
        let outcome = self.write_save(PERSISTENT);
        if outcome.status != cp::Status::Ok {
            self.must_read(format!("{}\n\nWhat has happened since the last save is lost if KSP is closed before that.", outcome.message));
        }
    }

    // ---- Game operations, shared by both channels --------------------------

    /// Save now: the world holds every vessel's state, the motion of those
    /// in the physics included (architecture §8).
    fn op_save(&mut self, name: &str, origin: Origin) {
        if !save::valid_name(name) {
            self.reply(origin, Outcome::new(cp::Status::InvalidArgument, "save names are letters, digits, spaces, - and _"));
            return;
        }
        if !self.in_game {
            self.reply(origin, Outcome::new(cp::Status::Refused, "There is no game to save: none has been entered."));
            return;
        }
        let outcome = self.write_save(name);
        self.reply(origin, outcome);
    }

    fn op_load(&mut self, name: &str) -> Outcome {
        if !save::valid_name(name) {
            return Outcome::new(cp::Status::InvalidArgument, "save names are letters, digits, spaces, - and _");
        }
        let path = self.save_path(name);
        let stamp = save::stamp(&path);
        match self.read_save(&path).and_then(|bytes| Ok((save::decode_on(&self.catalog, &bytes, self.cfg.nova_terrain)?, bytes))) {
            Ok((world, bytes)) => {
                log::info!(target: "save", "loaded {} (UT {:.3}, {} vessels)", path.display(), world.ut, world.vessels.len());
                self.own_saves.insert(name.to_string(), stamp);
                let kind = if name == QUICKSAVE { crate::journal::pj::LoadKind::Quickload } else { crate::journal::pj::LoadKind::Load };
                self.begin_journal(kind, bytes, false);
                self.replace_world(world);
                if name != PERSISTENT {
                    self.autosave();
                }
                Outcome::ok()
            }
            Err(save::SaveError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                Outcome::new(cp::Status::Unavailable, format!("there is no save named {name:?}"))
            }
            Err(e @ save::SaveError::OtherGround { .. }) => {
                log::warn!(target: "save", "{} is refused: {e}", path.display());
                Outcome::new(cp::Status::Refused, e.to_string())
            }
            Err(e) => {
                log::error!(target: "save", "loading {} failed: {e}", path.display());
                Outcome::new(cp::Status::Internal, format!("could not load {name:?}: {e}"))
            }
        }
    }

    /// Back to the editor as it was when the craft was launched: the
    /// world, the document in it, and the document's history.
    fn op_revert_to_editor(&mut self) -> Outcome {
        // The files are not rewound: what was saved stays what was saved.
        let saved = self.saved.clone();
        let outcome = self.op_restore(self.prelaunch_snapshot.clone(), "editor session", Some(Scene::Editor), crate::journal::pj::LoadKind::RevertEditor);
        if outcome.status == cp::Status::Ok {
            self.history = self.prelaunch_history.clone();
            self.set_saved(saved);
        }
        outcome
    }

    fn op_restore(&mut self, snapshot: Option<Vec<u8>>, what: &str, scene: Option<Scene>, kind: crate::journal::pj::LoadKind) -> Outcome {
        let Some(bytes) = snapshot else {
            return Outcome::new(cp::Status::Unavailable, format!("there is no {what} to revert to"));
        };
        match save::decode_on(&self.catalog, &bytes, self.cfg.nova_terrain) {
            Ok(mut world) => {
                self.begin_journal(kind, bytes, false);
                if let Some(scene) = scene {
                    world.scene = scene;
                }
                for (k, q) in &self.launch_terrain {
                    world.terrain.entry(*k).or_insert_with(|| q.clone());
                }
                self.replace_world(world);
                self.autosave();
                Outcome::ok()
            }
            Err(e @ save::SaveError::OtherGround { .. }) => Outcome::new(cp::Status::Refused, e.to_string()),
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
            if self.world.scene == Scene::Flight && !self.bubble.contains(&vessel) {
                // Out of physics range: the scene is loaded anew around it,
                // and what was materialised goes on rails.
                self.reset_bubble();
                self.send_world(false, true);
            } else {
                self.tell_active();
            }
        }
        Outcome::ok()
    }

    /// Fly `vessel` from outside the flight scene.
    fn op_fly(&mut self, vessel: VesselId) -> Outcome {
        let outcome = self.op_switch_to(vessel);
        if outcome.status != cp::Status::Ok {
            return outcome;
        }
        self.op_request_scene(Scene::Flight)
    }

    /// The player asked for a scene; the server grants it with EnterScene
    /// and the desired world for it.
    fn op_request_scene(&mut self, scene: Scene) -> Outcome {
        // Leaving the main menu into a game scene for the first time on this
        // server resumes the single persistent save if it exists, or starts
        // fresh (issue #137 tracks proper named saves). Later the game goes
        // on, unless the save is no longer the one this server left there:
        // the player has put another in its place, and enters that.
        // Entering with nothing resumed still begins a journal (the world it
        // keeps carried): as a new game when there is no save, as a resume
        // of the bytes that did not open when it is damaged.
        let mut fresh_start = None;
        let replaced = self.in_game && (self.held_save.is_some() || (self.save_exists(PERSISTENT) && !self.is_own_save(PERSISTENT)));
        if (!self.in_game || replaced) && self.world.scene == Scene::MainMenu && scene != Scene::MainMenu {
            if let Some(why) = self.refusal() {
                return Outcome::new(cp::Status::Refused, why);
            }
            let path = self.save_path(PERSISTENT);
            let stamp = save::stamp(&path);
            let read = self.read_save(&path).map(|bytes| (save::decode_on(&self.catalog, &bytes, self.cfg.nova_terrain), bytes));
            match read {
                Ok((Ok(mut world), bytes)) => {
                    if scene == Scene::Flight && !world.vessels.contains_key(&world.active_vessel) {
                        return Outcome::new(cp::Status::Refused, "there is no vessel to fly");
                    }
                    self.own_saves.insert(PERSISTENT.to_string(), stamp);
                    self.begin_journal(crate::journal::pj::LoadKind::Resume, bytes, false);
                    log::info!(
                        target: "save",
                        "resumed {} (UT {:.3}, {} vessels)",
                        path.display(),
                        world.ut,
                        world.vessels.len(),
                    );
                    world.scene = scene;
                    self.launch_snapshot = None;
                    self.prelaunch_snapshot = None;
                    self.replace_world(world);
                    return Outcome::ok();
                }
                // Nothing to enter in the place of the game there is; what
                // does not open is set aside as that one is saved.
                Err(save::SaveError::Io(e)) if replaced && e.kind() == std::io::ErrorKind::NotFound => {}
                Ok((Err(save::SaveError::Decode(_) | save::SaveError::Invalid(_)), _)) if replaced => {}
                Err(save::SaveError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    fresh_start = Some((crate::journal::pj::LoadKind::NewGame, Vec::new()));
                }
                // This says nothing of the save, which the next attempt may
                // well open: no fresh game takes its place.
                Err(e) => {
                    log::error!(target: "save", "could not read {}: {e}", path.display());
                    if replaced {
                        return Outcome::new(
                            cp::Status::Refused,
                            format!("{} is no longer the save of the game you were playing, and could not be read ({e}). Nothing has been changed. Try again, or go on with the game you were playing: move that file away and start the game.", path.display()),
                        );
                    }
                    return Outcome::new(
                        cp::Status::Refused,
                        format!("Your game could not be read from {} ({e}). Nothing has been changed. Try again; if it goes on, see that the file can be read.", path.display()),
                    );
                }
                // Nor for this one: it is sound.
                Ok((Err(e @ save::SaveError::OtherGround { .. }), _)) => {
                    log::warn!(target: "save", "{} is refused: {e}", path.display());
                    if replaced {
                        return Outcome::new(cp::Status::Refused, format!("{e}\n\nTo go on with the game you were playing instead, move the file {} away and start the game.", path.display()));
                    }
                    // The whole folder: the new game would write its quicksave over the old one's.
                    let saves = path.parent().unwrap_or(&path);
                    return Outcome::new(cp::Status::Refused, format!("{e}\n\nTo start a new game instead, move the folder {} away.", saves.display()));
                }
                Ok((Err(e), bytes)) => {
                    log::error!(target: "save", "could not load {}: {e}; starting a fresh game", path.display());
                    fresh_start = Some((crate::journal::pj::LoadKind::Resume, bytes));
                }
            }
        }
        if scene == Scene::Flight && !self.world.vessels.contains_key(&self.world.active_vessel) {
            return Outcome::new(cp::Status::Refused, "there is no vessel to fly");
        }
        let mut news = None;
        if let Some((kind, bytes)) = fresh_start {
            // What the journal carries is what a replay is to find.
            let saves = self.saves_for_journal(true);
            let before = if kind == crate::journal::pj::LoadKind::NewGame { self.games_kept_before() } else { None };
            news = match self.keep_old_game() {
                Ok(kept) => match (before, kept) {
                    (Some(before), Some(kept)) => Some(format!("{before}\n\n{kept}")),
                    (before, kept) => before.or(kept),
                },
                Err(cannot) => return cannot_keep(&cannot),
            };
            self.begin_journal_with(kind, bytes, true, saves);
        }
        let entering = !self.in_game && scene != Scene::MainMenu;
        if entering {
            self.in_game = true;
        }
        let changed = self.world.scene != scene;
        if changed {
            self.world.scene = scene;
            self.pending.session = true;
            // Entering the editor from elsewhere starts a new craft. (A
            // revert or a load that ends in the editor brings its own.)
            if scene == Scene::Editor {
                self.world.editor = Some(CraftDoc::new());
                self.history.clear();
                self.set_saved(None);
                self.pending.editor = true;
            }
        }
        self.reset_bubble();
        self.send_desired_world(true);
        if let Some(news) = news {
            self.must_read(news);
        }
        if entering || changed {
            self.autosave();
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

    /// Whether a vessel is somewhere it will stay: standing on the ground,
    /// or on an orbit clear of the surface and the atmosphere.
    fn stable(&self, v: &world::Vessel) -> bool {
        if v.landed() {
            return true;
        }
        let orbit = v.orbit.or_else(|| {
            let k = &v.kinematics;
            let b = trajectory::body(&self.bodies, k.body)?;
            Some(Orbit { body: k.body, elements: orbit::from_state(b.mu, k.position, k.velocity, self.world.ut)? })
        });
        let Some(o) = orbit else { return false };
        let Some(b) = trajectory::body(&self.bodies, o.body) else { return false };
        orbit::periapsis(&o.elements) > b.radius + world::atmosphere_depth(b)
    }

    /// The active vessel `ended`: choose the one the player flies now
    /// ([`world::choose_active`]), or end the flight if there is none.
    fn choose_active_after(&mut self, ended: VesselId, how: &str) {
        let ut = self.world.ut;
        // The break-up that ended it: what physics split off it, or off a
        // piece of it, in the last moments.
        let pieces: BTreeSet<VesselId> = self
            .world
            .vessels
            .keys()
            .copied()
            .filter(|id| {
                // Walk up the splits; a vessel is split from an older one,
                // so the walk ends.
                let mut at = *id;
                while let Some((from, when)) = self.split_from.get(&at).copied() {
                    if ut - when > BREAKUP_WINDOW {
                        return false;
                    }
                    if from == ended {
                        return true;
                    }
                    at = from;
                }
                false
            })
            .collect();
        let nearby: BTreeMap<VesselId, f64> = match self.active_position {
            Some((body, at)) if self.world.scene == Scene::Flight => self
                .world
                .vessels
                .values()
                .filter(|v| self.bubble.contains(&v.id) && self.stable(v))
                .filter_map(|v| {
                    let (b, p) = v.position_at(&self.bodies, ut);
                    (b == body).then(|| (v.id, distance(p, at)))
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        let chosen = world::choose_active(&self.world, &pieces, &nearby);
        self.trace(Subsystem::Structure, Some(ended), "active", || {
            let nearby: Vec<serde_json::Value> = nearby.iter().map(|(v, d)| serde_json::json!({ "vessel": v, "distance_m": d })).collect();
            serde_json::json!({ "ended": ended, "how": how, "chosen": chosen, "pieces": pieces, "nearby": nearby })
        });
        self.world.active_vessel = chosen;
        self.pending.session = true;
        match self.world.vessels.get(&chosen) {
            Some(v) => {
                let what = if pieces.contains(&chosen) { "a piece of it" } else { "the nearest vessel that can be controlled" };
                log::info!(
                    target: "control",
                    "active vessel {ended} {how}; vessel {chosen} ({}) is active now: {what}, {:.0} kg",
                    v.name,
                    v.mass(ut, self.world.kerbal_mass_kg)
                );
                if self.world.scene == Scene::Flight {
                    self.notice(format!("Now flying {}.", v.name));
                }
            }
            None => {
                log::info!(
                    target: "control",
                    "active vessel {ended} {how} and nothing that can be controlled is left nearby ({} piece(s) of wreckage): no vessel is active",
                    pieces.len()
                );
                if self.world.scene == Scene::Flight {
                    self.end_flight = Some(how.to_string());
                }
            }
        }
    }

    /// Leave the flight scene for the tracking station: the active vessel
    /// ended and there is nothing to fly. What is left of the scene goes on
    /// rails where it was last seen.
    fn finish_flight(&mut self) {
        let Some(how) = self.end_flight.take() else { return };
        if self.world.scene != Scene::Flight || self.world.active_vessel != 0 {
            return;
        }
        self.notice(format!("The vessel {how}. Nothing that can be controlled is left nearby: the flight has ended."));
        self.world.scene = Scene::TrackingStation;
        self.pending.session = true;
        self.reset_bubble();
        self.send_desired_world(true);
    }

    /// Take `vessel` out of the world: `how` it ended, for the log.
    fn remove_vessel(&mut self, vessel: VesselId, how: &str) -> Outcome {
        let was_active = self.world.active_vessel == vessel;
        match self.world.remove_vessel(vessel) {
            Ok(_) => {
                self.forget_vessel(vessel, tp::AbsentReason::Destroyed, 0);
                if was_active {
                    self.choose_active_after(vessel, how);
                }
                if self.end_flight.is_some() {
                    self.finish_flight();
                } else {
                    self.send_desired_world(false);
                }
                Outcome::ok()
            }
            Err(e) => e.into(),
        }
    }

    /// Recover (proto/nova_control.proto): only a vessel standing on the
    /// body the launch sites are on; the answer says what came back.
    fn op_recover(&mut self, vessel: VesselId) -> Outcome {
        let ut = self.world.ut;
        let Some(v) = self.world.vessels.get(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no vessel {vessel}"));
        };
        let home = self.catalog.site("LaunchPad").map(|s| s.body);
        let home_name = home.and_then(|b| trajectory::body(&self.bodies, b)).map_or("the home body".to_string(), |b| b.name.clone());
        if !v.landed() || home.is_some_and(|b| b != v.kinematics.body) {
            return Outcome::new(
                cp::Status::Refused,
                format!("{} cannot be recovered: only a vessel that has landed or splashed down on {home_name} can be", v.name),
            );
        }
        let dry: f64 = v.parts.iter().map(|p| p.def().map_or(0.0, |d| d.dry_mass)).sum();
        let mut resources: BTreeMap<&str, f64> = BTreeMap::new();
        for t in v.parts.iter().flat_map(|p| &p.tanks) {
            *resources.entry(t.resource.as_str()).or_default() += t.level.at(ut, t.capacity);
        }
        let mut message = format!("recovered {}: {} part(s), {dry:.0} kg dry", v.name, v.parts.len());
        for (name, litres) in resources {
            message.push_str(&format!(", {litres:.1} L of {name}"));
        }
        log::info!(target: "control", "{message}");
        let outcome = self.remove_vessel(vessel, "was recovered");
        if outcome.status == cp::Status::Ok {
            self.save_persistent();
            Outcome { message, ..outcome }
        } else {
            outcome
        }
    }

    fn op_terminate(&mut self, vessel: VesselId) -> Outcome {
        if let Some(v) = self.world.vessels.get(&vessel) {
            log::info!(target: "control", "terminated {} (vessel {vessel})", v.name);
            // Its kerbals are lost with it (CREW-5).
            self.world.lose_crew(vessel);
        }
        let outcome = self.remove_vessel(vessel, "was terminated");
        if outcome.status == cp::Status::Ok {
            self.save_persistent();
        }
        outcome
    }

    /// DEVELOPMENT AND TESTS ONLY (proto/nova_control.proto, DevPlace): a
    /// new vessel straight onto rails.
    fn op_dev_place(&mut self, place: &cp::DevPlace) -> Outcome {
        if !(self.cfg.dev || self.cfg.dev_commands) {
            return Outcome::new(cp::Status::Refused, "development commands are off: start nova-server with --dev-commands");
        }
        if let Some(refused) = self.game_to_enter_first() {
            return refused;
        }
        // The craft: a named fixture, or with no name the document open in
        // the editor, as `Launch` takes it.
        let craft: std::sync::Arc<catalog::CraftDef> = if place.craft.is_empty() {
            if self.world.editor.is_none() {
                return Outcome::new(cp::Status::Unavailable, "no craft is open in the editor");
            }
            match self.mission(&tp::LaunchDraft::default()).craft {
                Ok(craft) => std::sync::Arc::new(craft),
                Err(why) => return Outcome::new(cp::Status::Refused, why),
            }
        } else {
            match self.catalog.craft(&place.craft) {
                Some(craft) => craft.clone(),
                None => return Outcome::new(cp::Status::UnknownTarget, format!("no craft named {:?}", place.craft)),
            }
        };
        let ut = self.world.ut;
        let root_height = craft.root_height;
        let identity = [0.0, 0.0, 0.0, 1.0];
        let (kinematics, orbit) = match &place.place {
            Some(cp::dev_place::Place::Orbit(o)) => {
                let orbit = orbit_from_proto(o);
                let el = &orbit.elements;
                let sound = [el.semi_major_axis, el.eccentricity, el.inclination, el.lan, el.arg_periapsis, el.mean_anomaly_at_epoch, el.epoch]
                    .iter()
                    .all(|x| x.is_finite())
                    && el.epoch.abs() <= MAX_UT;
                let Some((position, velocity)) = sound.then(|| trajectory::state_at(&self.bodies, &orbit, ut)).flatten() else {
                    return Outcome::new(cp::Status::InvalidArgument, "that is not an orbit about a body the server knows");
                };
                let situation = world::orbit_situation(&self.bodies, &orbit);
                (Kinematics { body: orbit.body, position, velocity, rotation: identity, angular_velocity: [0.0; 3], situation }, Some(orbit))
            }
            Some(cp::dev_place::Place::Surface(sp)) => {
                let site = if sp.site.is_empty() {
                    if ![sp.latitude, sp.longitude, sp.altitude].iter().all(|x| x.is_finite()) {
                        return Outcome::new(cp::Status::InvalidArgument, "the place is not finite");
                    }
                    Some(crate::catalog::LaunchSite {
                        name: String::new(),
                        body: sp.body,
                        latitude: sp.latitude,
                        longitude: sp.longitude,
                        altitude: sp.altitude + self.made_height(sp.body, sp.latitude, sp.longitude),
                    })
                } else {
                    // Exactly the site named (Launch falls back to the first).
                    self.catalog.site(&sp.site).filter(|s| s.name == sp.site).cloned()
                };
                let Some(k) = site.and_then(|site| world::launch_site(&self.bodies, &site, root_height, ut)) else {
                    return Outcome::new(cp::Status::UnknownTarget, "no such launch site or body");
                };
                (Kinematics { situation: Situation::Landed, ..k }, None)
            }
            None => return Outcome::new(cp::Status::InvalidArgument, "DevPlace without a place"),
        };
        let id = match self.world.launch_craft(&self.catalog, &craft, kinematics) {
            Ok(id) => id,
            Err(e) => return e.into(),
        };
        if let Some(v) = self.world.vessels.get_mut(&id) {
            if !place.name.is_empty() {
                v.name = place.name.chars().take(100).collect();
            }
            match orbit {
                Some(o) => v.set_orbit(&self.bodies, o, ut),
                None => {
                    v.set_surface(&self.bodies, ut);
                }
            }
            attitude::frame::follow_altitude(v, &self.bodies, ut);
            log::info!(target: "control", "DEV: placed {} (vessel {id}, craft {}) on rails: {:?}", v.name, place.craft, v.kinematics.situation);
        }
        self.physics.ready_caves(&self.world, &self.bodies, self.sims.pool(), true);
        self.trace_patches(id, &[]);
        if place.activate {
            self.world.active_vessel = id;
            self.pending.session = true;
        }
        self.in_game = true;
        self.pending.upserted.insert(id);
        self.send_desired_world(false);
        Outcome { vessel: id, ..Outcome::ok() }
    }

    /// How high `vessel` is above the ground beneath it now, m, or above the
    /// sea where that is over the ground: the ground the server makes, else
    /// the quads of KSP's it holds there; above the body's radius where it
    /// has neither. KSP's quads are held only for a vessel that may come as
    /// low as the body's highest ground, so over ground near that high a
    /// vessel above it is given its height over the radius, and a parachute
    /// there opens late. `None` for no such vessel.
    pub fn height_above_ground(&self, vessel: VesselId) -> Option<f64> {
        use nova_physics::{Q, V3};
        let v = self.world.vessels.get(&vessel)?;
        let ut = self.world.ut;
        let k = v.rails_kinematics(&self.bodies, ut).unwrap_or(v.kinematics);
        let b = trajectory::body(&self.bodies, k.body)?;
        let at = Q::from_rotation_z(-world::meridian(b, ut)) * V3::from_array(k.position);
        let dir = at.normalize_or_zero();
        let ground = match self.physics.terrain(k.body) {
            Some(made) => crate::made_ground::surface_height(made, dir),
            None => b
                .surface
                .lattice
                .as_ref()
                .and_then(|l| crate::ground::quad_of(l, dir))
                .and_then(|key| self.world.terrain.get(&(k.body, key)))
                .and_then(|q| crate::ground::quad_height(q, b.radius, b.surface.ocean, dir))
                .unwrap_or(0.0),
        };
        Some(at.length() - b.radius - ground)
    }

    /// How high the ground the server makes is above the radius of `body` at
    /// a latitude and longitude, m; 0 where it makes none.
    fn made_height(&self, body: u32, lat: f64, lon: f64) -> f64 {
        let dir = nova_physics::V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
        self.physics.terrain(body).map_or(0.0, |t| crate::made_ground::surface_height(t, dir))
    }

    fn forget_vessel(&mut self, vessel: VesselId, reason: tp::AbsentReason, successor: VesselId) {
        self.pending.removed.insert(vessel, (reason, successor));
        self.pending.upserted.remove(&vessel);
        self.pending.orbit.remove(&vessel);
        self.pending.summary.remove(&vessel);
        self.pending.comms.remove(&vessel);
        self.comms.forget_vessel(vessel);
        self.out_full.remove(&vessel);
        self.out_parts.remove(&vessel);
        self.out_control.remove(&vessel);
        self.out_engines.remove(&vessel);
        self.bubble.remove(&vessel);
        self.osculating.remove(&vessel);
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
        self.session_key = None;
        self.echo = (0.0, 0);
        self.drop_input();
        self.control_client.clear();
        self.directive_sent = None;
        self.client_scene = None;
        self.client_active = None;
        self.hold_clock();
        // On a normal non-dev Goodbye, net::run saves right after exiting the loop.
        // Save immediately on unexpected disconnects or in dev mode where the server stays up.
        if !self.out.goodbye || self.cfg.dev {
            self.save_persistent();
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
            Kind::Command(cmd) => self.on_control_command(conn, cmd),
            // KSP's log is IO: the network layer writes it and does not pass
            // it on (net.rs). One that reaches the core changes nothing.
            // So are the answers to the debug channel's relays.
            Kind::KspLog(_) | Kind::DevEvalResult(_) | Kind::DevScreenshotResult(_) => {}
            // The network layer puts pieces together (pieces.rs).
            Kind::Piece(_) => {}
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
        self.control_client = hello.client.chars().take(200).collect();
        self.directive_sent = None;
        // What the last client was asked for of the ground, this one never was.
        self.physics.forget_requests();
        if self.run.take().is_some() {
            log::info!(target: "debug", "KSP attached: the debug channel's clock stops; the clock runs for KSP");
        }
        self.client_scene = None;
        self.client_active = None;
        // A KSP session starts at real time; the clock runs from now.
        self.clock.nominal = 1.0;
        self.clock.paused = false;
        self.update_warp();
        self.hold_clock();
        self.welcomes += 1;
        let key = session_key(&self.cfg.instance, &self.cfg.token, self.welcomes);
        self.session_key = Some(key);
        self.echo = (0.0, 0);
        self.control_sent = 0;
        self.drop_input();
        self.send_control(cp::server_to_client::Kind::Welcome(cp::Welcome {
            protocol: cp::PROTOCOL,
            build: self.cfg.build.clone(),
            instance: self.cfg.instance.clone(),
            topics_url: self.cfg.topics_url.clone(),
            topics_token: self.cfg.token.clone(),
            log_path: self.cfg.log_path.clone(),
            dev_commands: self.cfg.dev || self.cfg.dev_commands,
            realtime_port: self.realtime_port.into(),
            session_key: key,
            tick: self.clock.tick,
            made_ground: if self.cfg.nova_terrain { nova_terrain::recipe::all().iter().map(|p| p.name.to_string()).collect() } else { Vec::new() },
        }));
        self.send_terrain_edits();
        self.send_desired_world(true);
    }

    /// A datagram of the real-time channel (architecture §5.1): its
    /// samples kept by the tick each is for. One with another key, from
    /// another timeline, or with no control client is dropped; so is a
    /// sample for a tick already run (the last applied stays in force) or
    /// one too far ahead.
    fn on_realtime(&mut self, packet: rp::ClientPacket) {
        if self.control.is_none() || Some(packet.session_key) != self.session_key || packet.epoch != self.epoch {
            return;
        }
        self.follow_active();
        let now = self.clock.tick;
        self.echo = (packet.client_time, now);
        for sample in packet.samples.into_iter().take(MAX_SAMPLES_PER_PACKET) {
            if sample.tick <= now || sample.tick - now > MAX_SAMPLE_LEAD_TICKS {
                continue;
            }
            // Read for another vessel than the one flown: it is not this
            // one's input (a switch the client had not seen yet).
            if sample.vessel != self.world.active_vessel {
                continue;
            }
            // The latest to arrive for its tick wins.
            self.samples.insert(sample.tick, sample);
        }
    }

    /// Let go of the player's input: the held sample, the stick and the
    /// buffered samples (a new session, another vessel flown).
    fn drop_input(&mut self) {
        self.input = [0.0; 6];
        self.sample = rp::ControlSample::default();
        self.samples.clear();
        self.input_vessel = self.world.active_vessel;
    }

    /// The input is for the vessel flown when it came: when another is
    /// flown (SwitchTo, SetActiveVessel, a break-up choosing another),
    /// what was held and buffered for the last one is dropped.
    fn follow_active(&mut self) {
        if self.input_vessel != self.world.active_vessel {
            self.drop_input();
        }
    }

    /// The sample for the tick being run, if one came in time: it becomes
    /// the player's input for the vessel flown, held until the next
    /// (CTL-6), and sets its throttle. Samples for earlier ticks are gone.
    fn take_sample(&mut self) {
        let tick = self.clock.tick;
        let Some(sample) = self.samples.remove(&tick) else {
            self.samples = self.samples.split_off(&tick);
            return;
        };
        self.samples = self.samples.split_off(&tick);
        let f = |x: f32| f64::from(x);
        self.input = attitude::clamp_input([f(sample.pitch), f(sample.yaw), f(sample.roll), f(sample.x), f(sample.y), f(sample.z)]);
        let throttle = f(sample.throttle);
        self.sample = rp::ControlSample { tick, ..sample };
        let target = self.world.active_vessel;
        let Some(v) = self.world.vessels.get_mut(&target) else { return };
        if !throttle.is_finite() {
            return;
        }
        let throttle = throttle.clamp(0.0, 1.0);
        if throttle == v.throttle {
            return;
        }
        // A change of throttle costs stored commands (CMD-4); with too few
        // the store empties and the vessel cannot throttle (CMD-5). A pilot
        // at Flight Controls spends nothing (CMD-4).
        let ut = self.world.ut;
        let delta = (throttle - v.throttle).abs();
        let from_store = v.authority_source(&self.world.roster, ut) == world::AuthoritySource::Store;
        if let Some(p) = v.primary_probe_mut().filter(|_| from_store) {
            let cost = p.def().and_then(|d| d.probe.as_ref()).map_or(0.0, |d| d.input_cost_bytes) * delta;
            if let Some(l) = p.commands.as_mut().filter(|_| cost > 0.0) {
                l.spend(ut, cost);
                self.pending.comms.insert(target);
            }
        }
        v.throttle = throttle;
        v.dirty = true;
        self.pending.propulsion.insert(target);
    }

    /// The joint gauges that moved (design §5.6): shown from 0.1, told
    /// again past the deadband, and unset once when they drop under it.
    /// What is told is what KSP's bars show (PartUpdates) and what
    /// `VESSEL_STRESS` lists. Only the parts with a gauge shown, or one
    /// told: few.
    fn tell_gauges(&mut self) {
        let shown: BTreeMap<PartId, (f32, f32)> =
            self.gauges_now.iter().filter(|(_, g)| g.0.max(g.1) >= GAUGE_SHOWN).map(|(p, g)| (*p, *g)).collect();
        let named: BTreeSet<PartId> = shown.keys().chain(self.gauges.keys()).copied().collect();
        for part in named {
            let (old, new) = (self.gauges.get(&part), shown.get(&part));
            let moved = match (old, new) {
                (None, None) => false,
                (Some(a), Some(b)) => (a.0 - b.0).abs() > GAUGE_DEADBAND || (a.1 - b.1).abs() > GAUGE_DEADBAND,
                _ => true,
            };
            if !moved {
                continue;
            }
            match new {
                Some(g) => self.gauges.insert(part, *g),
                None => self.gauges.remove(&part),
            };
            // A part no vessel has any more is told nothing.
            if let Some(vessel) = self.world.find_part(part) {
                self.out_parts.entry(vessel).or_default().insert(part);
            }
        }
    }

    /// The engines whose state changed since it was last told (engines.md
    /// ENG-20): a state may change with the thrust where it was, as when
    /// an engine is staged with the throttle shut.
    fn tell_engines(&mut self) {
        let ut = self.world.ut;
        for v in self.world.vessels.values() {
            for p in &v.parts {
                let state = engine_state(v, p, &self.world.roster, ut);
                if state == cp::EngineState::Unspecified {
                    continue;
                }
                let told = self.out_engines.get(&v.id).and_then(|t| t.get(&p.id)).copied().unwrap_or(cp::EngineState::Off);
                if state != told {
                    self.out_engines.entry(v.id).or_default().insert(p.id, state);
                    self.out_parts.entry(v.id).or_default().insert(p.id);
                }
            }
        }
    }

    /// What changed in the parts' state since it was last sent, as one
    /// PartUpdates keyed by the tick (architecture §5.1); nothing if
    /// nothing did. Then each aerodynamic model built since it was last
    /// sent, ascending id.
    fn send_part_updates(&mut self) {
        let Some(conn) = self.control else { return };
        if self.control_unwelcomed.contains(&conn) {
            return;
        }
        self.tell_engines();
        let ut = self.world.ut;
        let full = std::mem::take(&mut self.out_full);
        let parts = std::mem::take(&mut self.out_parts);
        let nothing = BTreeSet::new();
        let mut vessels = Vec::new();
        for v in self.world.vessels.values() {
            let is_full = full.contains(&v.id);
            let changed = parts.get(&v.id);
            let state = cp::VesselControlState {
                sas: v.attitude.sas,
                rcs: v.attitude.rcs,
                control_point: v.control_point(&self.world.roster).unwrap_or(0),
                legs: v.parts.iter().any(|p| p.leg.is_some()) && v.parts.iter().filter_map(|p| p.leg.as_ref()).all(|l| l.extend),
                frame: match v.attitude.frame {
                    ReferenceFrame::Surface => cp::ReferenceFrame::Surface,
                    ReferenceFrame::Orbit => cp::ReferenceFrame::Orbit,
                } as i32,
            };
            let control_changed = self.out_control.get(&v.id) != Some(&state);
            if !is_full && changed.is_none() && !control_changed {
                continue;
            }
            let control = (is_full || control_changed).then(|| state.clone());
            if let Some(s) = &control {
                self.out_control.insert(v.id, s.clone());
            }
            let mut outputs = vessel_part_outputs(v, &self.world.roster, ut, self.world.kerbal_mass_kg, if is_full { None } else { Some(changed.unwrap_or(&nothing)) });
            for o in &mut outputs {
                o.gauge = self.gauges.get(&o.part).map(|g| cp::JointGauge { force: g.0, torque: g.1 });
            }
            vessels.push(cp::VesselOutput { vessel: v.id, full: is_full, control, parts: outputs });
        }
        if !vessels.is_empty() {
            self.out.control.push((
                conn,
                s2c(cp::server_to_client::Kind::PartUpdates(cp::PartUpdates {
                    tick: self.clock.tick,
                    epoch: self.epoch,
                    simulated_through_ut: self.sims.simulated_through().map_or(ut, |t| t.min(ut)),
                    vessels,
                })),
            ));
        }
    }

    /// Build the models of the materialised vessels that are due (aero
    /// Decision 11), on the worker pool. Models of vessels no longer
    /// materialised are dropped.
    fn build_aero(&mut self) {
        self.aero.retain(&self.bubble);
        let ut = self.world.ut;
        let due = self.aero.due(&self.world, &self.bubble, ut);
        if due.is_empty() {
            return;
        }
        self.build_models(&due, "changed");
    }

    /// Build the models of `vessels` ([`AeroModels::build_now`]), and log
    /// each: why (`new` for a vessel that had none, else `why`), its key
    /// and its part count.
    fn build_models(&mut self, vessels: &[VesselId], why: &'static str) {
        let ut = self.world.ut;
        let had: Vec<bool> = match self.trace {
            Some(_) => vessels.iter().map(|id| self.aero.get(*id).is_some()).collect(),
            None => Vec::new(),
        };
        let built = self.aero.build_now(self.sims.pool(), &self.world, vessels, ut);
        if self.trace.is_none() {
            return;
        }
        for id in built {
            if !self.tracing(Subsystem::Aero, Some(id)) {
                continue;
            }
            let (Some(v), Some((model, serial))) = (self.world.vessels.get(&id), self.aero.get(id)) else { continue };
            let reason = if vessels.iter().position(|x| *x == id).is_some_and(|i| had.get(i) == Some(&true)) { why } else { "new" };
            let key = crate::aero::aero_key(v);
            let (parts, kept) = (model.parts.len(), self.aero.was_kept(id));
            self.trace(Subsystem::Aero, Some(id), "build", || {
                let states: Vec<serde_json::Value> = key.states.iter().map(|(p, k)| serde_json::json!({ "part": p, "state": format!("{k:?}") })).collect();
                serde_json::json!({ "reason": reason, "key": { "revision": key.revision, "states": states }, "parts": parts, "serial": serial, "kept": kept })
            });
        }
    }

    /// The physics and aero logs of a step: each vessel described, then
    /// the joints it broke and the parts it destroyed.
    fn trace_step(&mut self, stepped: &crate::physics::Stepped) {
        if self.trace.is_none() {
            return;
        }
        for (id, d) in &stepped.details {
            self.trace(Subsystem::Physics, Some(*id), "step", || step_json(d));
            if let Some(parts) = &d.air {
                self.trace(Subsystem::Aero, Some(*id), "eval", || {
                    let parts: Vec<serde_json::Value> = parts
                        .iter()
                        .map(|p| {
                            serde_json::json!({
                                "part": p.part, "mach": p.mach, "alpha_deg": p.alpha_deg, "sideslip_deg": p.sideslip_deg, "q_pa": p.q_pa,
                                "force": p.wrench.force, "moment": p.wrench.moment,
                            })
                        })
                        .collect();
                    serde_json::json!({ "step": d.step, "parts": parts })
                });
            }
        }
        for (vessel, parts) in &stepped.broken {
            if !self.tracing(Subsystem::Physics, Some(*vessel)) {
                continue;
            }
            let joints = self.physics.joints(*vessel);
            for part in parts {
                let Some((_, load, strength)) = joints.iter().find(|(p, _, _)| p == part) else { continue };
                let (load, strength) = (*load, *strength);
                self.trace(Subsystem::Physics, Some(*vessel), "break", || {
                    let mut j = joint_json(*part, &load, &strength);
                    j["held_force"] = strength.held.0.into();
                    j["held_torque"] = strength.held.1.into();
                    j
                });
            }
        }
        for (vessel, parts) in &stepped.crashed {
            for part in parts {
                let speed = stepped.impact_speeds.get(part).copied();
                let tolerance = self.world.vessels.get(vessel).and_then(|v| v.parts.iter().find(|p| p.id == *part)).and_then(|p| p.def()).map(|d| d.structure.crash_tolerance_m_s);
                self.trace(Subsystem::Physics, Some(*vessel), "crash", || serde_json::json!({ "part": part, "speed_m_s": speed, "tolerance_m_s": tolerance }));
            }
        }
    }

    /// The player's attitude input spends stored commands (command.md
    /// CMD-4): the input cost times its largest axis for each second held,
    /// only while authority comes from the store, and only for input that
    /// acts (CTL-1). Without authority it is dropped (CMD-5).
    fn spend_on_input(&mut self, vessel: VesselId, input: &mut [f64; 6], dt: f64) {
        let ut = self.world.ut;
        let roster = &self.world.roster;
        let Some(v) = self.world.vessels.get_mut(&vessel) else { return };
        if !v.authority(roster, ut) {
            *input = [0.0; 6];
            return;
        }
        let magnitude = input.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        if magnitude == 0.0 || !v.in_control(roster) || v.authority_source(roster, ut) != world::AuthoritySource::Store {
            return;
        }
        if let Some(p) = v.primary_probe_mut() {
            let cost = p.def().and_then(|d| d.probe.as_ref()).map_or(0.0, |d| d.input_cost_bytes) * magnitude * dt;
            if let Some(l) = p.commands.as_mut().filter(|_| cost > 0.0) {
                l.spend(ut, cost);
                self.pending.comms.insert(vessel);
            }
        }
    }

    /// Work out the answer for every vessel over the step about to be
    /// taken (control.md CTL-1 to CTL-4, CTL-22): the flown vessel in
    /// control takes the player's `input` and SAS; any other vessel physics
    /// holds, in control with SAS on, SAS; the rest are idle. Each answer
    /// is what physics applies in the step and what the resource solver
    /// books for it (`attitude.applied`); the parts whose settings moved
    /// past the deadbands are told to KSP, which draws them; a change of
    /// authority is told to the UI.
    ///
    /// For the replay's trace, what each traced vessel's allocation was
    /// worked out from, with the allocation: [`Core::trace_attitude`]
    /// writes it once the resource solver has booked it.
    fn control_attitude(&mut self, held: &BTreeSet<VesselId>, input: &[f64; 6], dt: f64) -> Vec<(VesselId, attitude::Explained, Allocation)> {
        let masses: BTreeMap<VesselId, attitude::mass::MassProps> =
            held.iter().filter_map(|id| self.physics.attitude_mass(&self.world, *id, self.world.ut).map(|m| (*id, m))).collect();
        let World { vessels, roster, kerbal_mass_kg, active_vessel, ut, .. } = &mut self.world;
        let (models, bodies) = (&self.aero, &self.bodies);
        let tracer = self.trace.as_deref();
        let mut traced: Vec<(VesselId, attitude::Explained, Allocation)> = Vec::new();
        let mut told = BTreeMap::new();
        for (id, v) in vessels.iter_mut() {
            drop_stale_answers(v);
            let before = v.attitude.authority;
            // What the allocation was worked out from, for the replay's
            // trace only.
            let mut explained = None;
            let explain = tracer.is_some_and(|t| t.wants(Subsystem::Attitude, Some(*id))).then_some(&mut explained);
            let allocation = if held.contains(id) {
                let input = (*id == *active_vessel).then_some(input);
                // The moment its model gives in the air where it is, which
                // SAS takes out (CTL-10).
                let mass = masses.get(id).copied();
                let frame = attitude::frame::axes(v, bodies, *ut);
                match aero_moment(models, bodies, v, *ut) {
                    Some(moment) => attitude::control_vessel_explained(v, roster, *kerbal_mass_kg, input, *ut, dt, &frame, &moment, mass, explain),
                    None => attitude::control_vessel_explained(v, roster, *kerbal_mass_kg, input, *ut, dt, &frame, &|_, _| [0.0; 3], mass, explain),
                }
            } else {
                v.attitude.authority = Authority::default();
                None
            }
            .unwrap_or_default();
            if authority_moved(&before, &v.attitude.authority) {
                self.pending.control.insert(*id);
            }
            if allocation != v.attitude.applied {
                v.attitude.applied = allocation.clone();
                v.dirty = true;
            }
            if let Some(e) = explained {
                traced.push((*id, e, allocation.clone()));
            }
            // Against what KSP was last told, as it was told it: a wheel's
            // torque in the root's axes, so a turn of the control axes
            // resends it. A setting within the deadbands of that is not
            // told again (`attitude::to_tell`).
            let axes = attitude::actuators::control_axes(v, roster);
            let mut kept = Allocation::default();
            for p in &v.parts {
                let new = allocation.parts.get(&p.id).map(|s| on_the_wire(s, &axes));
                let last = self.told.get(&p.id);
                let rated = p.def().and_then(|d| d.wheel.as_ref()).map_or([0.0; 3], |w| w.torque_nm);
                let tell = attitude::to_tell(new.as_ref(), last, rated);
                if !attitude::same_setting(tell.as_ref(), last) {
                    self.out_parts.entry(*id).or_default().insert(p.id);
                }
                if let Some(s) = tell {
                    match allocation.parts.get(&p.id).filter(|_| new.as_ref() == Some(&s)) {
                        Some(own) => {
                            kept.parts.insert(p.id, own.clone());
                        }
                        None => {
                            kept.parts.insert(p.id, off_the_wire(&s, &axes));
                        }
                    }
                    if !s.is_idle() {
                        told.insert(p.id, s);
                    }
                }
            }
            v.attitude.told = kept;
        }
        self.told = told;
        traced
    }

    /// Every vessel's reference frame in line with its height now (CTL-25),
    /// and the attitude SAS holds in the axes of its frame.
    fn follow_frames(&mut self) {
        let ut = self.world.ut;
        for (id, v) in self.world.vessels.iter_mut() {
            if attitude::frame::follow_altitude(v, &self.bodies, ut) {
                self.pending.control.insert(*id);
            }
        }
    }

    /// The `allocate` records of [`Core::control_attitude`], each with what
    /// the resource solver booked for each part in the same tick (CTL-22).
    fn trace_attitude(&mut self, traced: Vec<(VesselId, attitude::Explained, Allocation)>) {
        for (id, e, allocation) in traced {
            let Some(v) = self.world.vessels.get(&id) else { continue };
            let result = allocation_json(v, &self.world.roster, &allocation, e.mass.com);
            let rotation = Some(v.kinematics.rotation);
            self.trace(Subsystem::Attitude, Some(id), "allocate", || explained_json(&e, result, rotation));
        }
    }

    /// The vessels the server's physics is to hold this step (architecture
    /// D30, §5.9, CTL-4): every one materialised in the flight scene, at
    /// physics warp with a client. One on rails comes off them.
    fn in_physics(&self) -> BTreeSet<VesselId> {
        if self.world.scene != Scene::Flight || self.control.is_none() || self.clock.rate > MAX_PHYSICS_WARP {
            return BTreeSet::new();
        }
        self.bubble.iter().copied().filter(|id| self.world.vessels.contains_key(id)).collect()
    }

    /// One tick at physics warp (architecture §6, D30; design §5.2): the
    /// answer for every vessel held worked out on its state now and booked
    /// (CTL-22), the resource simulations advanced to `to`, then one step
    /// of the physics with the forces of that answer and that booking, and
    /// what follows from where the vessels now are.
    fn physics_tick(&mut self, to: f64) {
        let dt = to - self.world.ut;
        self.build_aero();
        let held = self.in_physics();
        // The ground the server knows: every launch site's pad, whatever
        // brought a vessel there (a launch, a load, a switch), until KSP
        // sends the site's scenery.
        if !held.is_empty() {
            for site in self.catalog.sites() {
                self.physics.add_site_pad(&self.bodies, site);
            }
        }
        // What physics cannot hold (nothing to collide with) stays on rails
        // (D30); what would reach ground the server does not have yet waits
        // for it where it is, and the ground ahead is asked for (D33).
        let synced = self.physics.sync(&mut self.world, &self.bodies, &held, crate::ground::HORIZON_S, self.sims.pool());
        for w in &synced.wanted {
            self.send_control(cp::server_to_client::Kind::TerrainWanted(cp::TerrainWanted {
                request_id: w.request_id,
                body: w.body,
                quads: w.quads.iter().map(|k| cp::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y }).collect(),
            }));
        }
        // While the launched vessel stands where it was launched, its
        // ground is kept for a revert to the launch.
        if self.launch_snapshot.is_some() && self.world.vessels.get(&self.world.active_vessel).is_some_and(|v| v.kinematics.situation == Situation::Prelaunch) {
            for (k, q) in &self.world.terrain {
                self.launch_terrain.entry(*k).or_insert_with(|| q.clone());
            }
        }
        let refused: BTreeSet<VesselId> = synced.refused.iter().chain(&synced.waiting).copied().collect();
        for id in &synced.refused {
            self.put_on_rails(*id);
        }
        self.hold_for_ground(&synced.waiting.iter().copied().collect());
        for id in synced.entered {
            if let Some(k) = self.world.vessels.get(&id).map(|v| v.kinematics) {
                self.trace(Subsystem::Trajectory, Some(id), "rails_off", || serde_json::json!({ "state": state_json(k.body, k.position, k.velocity, k.situation) }));
            }
            self.osculating.remove(&id);
            self.pending.orbit.insert(id);
            self.pending.summary.insert(id);
        }
        let held: BTreeSet<VesselId> = held.into_iter().filter(|id| !refused.contains(id)).collect();
        let mut input = [0.0; 6];
        if held.contains(&self.world.active_vessel) {
            input = self.input;
            let active = self.world.active_vessel;
            self.spend_on_input(active, &mut input, dt);
        }
        self.update_chutes(&held);
        // The engines' thrust this tick will have (a throttle the tick's
        // sample changed, an engine just lit), before the allocation cancels
        // their lean with it (CTL-15); then what the allocation asks for.
        self.solve_dirty();
        self.follow_frames();
        let traced = self.control_attitude(&held, &input, dt);
        self.solve_dirty();
        self.trace_attitude(traced);
        let ut = self.world.ut;
        self.advance_to(to);
        self.propagate(ut);
        // The vessels the replay's trace describes; none in a live server.
        let detail: BTreeSet<VesselId> = match self.trace {
            Some(_) => held.iter().copied().filter(|id| self.tracing(Subsystem::Physics, Some(*id)) || self.tracing(Subsystem::Aero, Some(*id))).collect(),
            None => BTreeSet::new(),
        };
        let stepped = self.physics.step(&mut self.world, &self.bodies, &self.aero, ut, &detail);
        self.trace_step(&stepped);
        self.gauges_now = stepped.gauges.clone();
        for id in &stepped.situation {
            self.pending.summary.insert(*id);
            self.pending.orbit.insert(*id);
            if let Some(v) = self.world.vessels.get_mut(id) {
                v.dirty = true;
            }
        }
        // After the step's other news: a vessel that ends here is forgotten
        // last.
        self.carry_out_breakage(&stepped);
        self.observe_science();
        self.proximity();
        self.watch_physics();
        self.solve_dirty();
        // Models due at the step's end, for the next.
        self.build_aero();
    }

    /// Mark exactly the vessels of `waiting` as held for their ground
    /// (architecture §5.10): nothing on them pushes them, so a vessel that
    /// starts waiting has its attitude actuators let go (as on rails) and
    /// its demands solved again (no engine burns, [`world::engine_demand`]).
    fn hold_for_ground(&mut self, waiting: &BTreeSet<VesselId>) {
        for (id, v) in self.world.vessels.iter_mut() {
            let now = waiting.contains(id);
            if v.held_for_ground == now {
                continue;
            }
            v.held_for_ground = now;
            v.dirty = true;
            if now {
                v.attitude.applied = Allocation::default();
                v.attitude.authority = Authority::default();
                for part in std::mem::take(&mut v.attitude.told).parts.into_keys() {
                    self.told.remove(&part);
                    self.out_parts.entry(*id).or_default().insert(part);
                }
            }
        }
    }

    /// Advance the resource simulations to `ut` and move the clock there.
    /// The groups of materialised and watched vessels every frame; the rest
    /// every frame too at ordinary rates, and at high warp once a second of
    /// real time, in one span each, so that whole orbits are skipped
    /// (architecture §6). Groups with events to process are advanced on the
    /// worker threads, and this waits for them.
    fn advance_to(&mut self, ut: f64) {
        // When active comms jobs are running, land on intermediate comms
        // events (packet completions, bucket/occlusion crossings) so job
        // integration and originating transmit power cutoffs stay exact.
        let has_active_jobs = self.comms.jobs().iter().any(|j| j.status() == crate::comms::JobStatus::Active);
        if has_active_jobs {
            for _ in 0..256 {
                let next = self.comms.next_event_ut().min(self.next_console_bound());
                if !(next < ut && next > self.world.ut) {
                    break;
                }
                let changes = self.sims_advance(next);
                self.note_changed(changes);
                self.sync_comms();
                if !self.comms.jobs().iter().any(|j| j.status() == crate::comms::JobStatus::Active) {
                    break;
                }
            }
        }
        let lazy = self.clock.rate > LAZY_ABOVE_RATE && self.now - self.background_advanced < LAZY_INTERVAL;
        let changes = if lazy {
            let mut now: BTreeSet<VesselId> = self.bubble.clone();
            now.extend(self.watched());
            self.sims_advance_some(ut, &now)
        } else {
            self.background_advanced = self.now;
            self.sims_advance(ut)
        };
        self.note_changed(changes);
        if !lazy {
            // Backpressure: a simulation that could not reach the clock.
            let behind = self.sims.simulated_through().map_or(0.0, |t| ut - t);
            let rate = self.clock.rate.max(1.0);
            if !self.lagging && behind > LAG_LIMIT * rate {
                self.lagging = true;
                log::warn!(target: "resources", "the background is {behind:.0} s of UT behind the clock at {rate:.0}x; asking KSP to slow down");
            } else if self.lagging && behind < LAG_CLEAR * rate {
                self.lagging = false;
                log::info!(target: "resources", "the background has caught up with the clock");
            }
        }
    }

    /// Move every vessel on rails along its trajectory to the world's UT:
    /// sphere-of-influence changes and impacts that have happened by now,
    /// having last been moved to `from`.
    fn propagate(&mut self, from: f64) {
        /// Looks for made ground along what one vessel flew in a tick, at
        /// most (some 2 ms). At a rate that takes more, a ridge may be
        /// passed over; it is met on another time round.
        const MOST_LOOKS: usize = 64;
        // Each costs milliseconds: after a change to the ground, one a tick.
        // At a rate whose warp must stop for what is foretold, all of them.
        let mut searches = if self.clock.rate > MAX_PHYSICS_WARP { usize::MAX } else { SEARCHES };
        let ut = self.world.ut;
        let ids: Vec<VesselId> = self.world.vessels.values().filter(|v| v.orbit.is_some()).map(|v| v.id).collect();
        let mut crashed = Vec::new();
        for id in ids {
            let before = self.patches_before(id);
            let mut crossings = Vec::new();
            let Some(v) = self.world.vessels.get_mut(&id) else { continue };
            let known = v.trajectory.patches.len();
            let last = v.trajectory.patches.last().map(|p| (p.end, p.end_kind));
            v.trajectory.seek_ground(&self.bodies, from, &mut searches, |b| self.physics.terrain(b).map(|t| &**t));
            v.trajectory.meet_ground(&self.bodies, from, ut, MOST_LOOKS, |b| self.physics.terrain(b).map(|t| &**t));
            let happened = v.trajectory.advance(&self.bodies, ut);
            if v.trajectory.patches.len() != known || v.trajectory.patches.last().map(|p| (p.end, p.end_kind)) != last {
                self.pending.orbit.insert(id);
            }
            for h in happened {
                match h {
                    Advanced::Crossed { ut: at, orbit, kind } => {
                        crossings.push((v.kinematics.body, at, orbit, kind));
                        let name = trajectory::body(&self.bodies, orbit.body).map_or("?", |b| b.name.as_str());
                        log::info!(
                            target: "orbit",
                            "vessel {id} ({}) {} the sphere of influence of {name} at UT {at:.3}",
                            v.name,
                            if matches!(kind, PatchEnd::Encounter { .. }) { "entered" } else { "left its body for" }
                        );
                        v.orbit = Some(orbit);
                        v.kinematics.body = orbit.body;
                        v.kinematics.situation = world::orbit_situation(&self.bodies, &orbit);
                        v.dirty = true;
                        self.pending.orbit.insert(id);
                        self.pending.summary.insert(id);
                        // A ghost's orbit is KSP's to draw; a materialised
                        // vessel is placed from the server's stream.
                        if let Some(conn) = self.control.filter(|_| !self.bubble.contains(&id)) {
                            let msg = cp::SetOrbit { vessel: id, orbit: Some(orbit_to_proto(&orbit)) };
                            self.out.control.push((conn, s2c(cp::server_to_client::Kind::SetOrbit(msg))));
                        }
                    }
                    Advanced::Impact { ut: at } => {
                        // On rails, materialised or not (rails warp): the
                        // server's physics is not there to meet the ground.
                        crashed.push((id, at));
                    }
                }
            }
            if self.trace.is_some() {
                for (from, at, orbit, kind) in crossings {
                    self.trace(Subsystem::Trajectory, Some(id), "soi", || {
                        serde_json::json!({
                            "from": from,
                            "to": orbit.body,
                            "at_ut": at,
                            "how": if matches!(kind, PatchEnd::Encounter { .. }) { "encounter" } else { "escape" },
                            "orbit": orbit_json(&orbit),
                        })
                    });
                }
                for (_, at) in crashed.iter().filter(|(c, _)| *c == id) {
                    let at = *at;
                    self.trace(Subsystem::Trajectory, Some(id), "impact", || serde_json::json!({ "predicted": false, "at_ut": at }));
                }
                self.trace_patches(id, &before);
            }
        }
        for (id, at) in crashed {
            let (name, body) = match self.world.vessels.get(&id) {
                Some(v) => (v.name.clone(), v.kinematics.body),
                None => continue,
            };
            let body = trajectory::body(&self.bodies, body).map_or("the ground".to_string(), |b| b.name.clone());
            let was_active = self.world.active_vessel == id;
            // Its kerbals are lost with it (CREW-5).
            self.world.lose_crew(id);
            let _ = self.world.remove_vessel(id);
            self.forget_vessel(id, tp::AbsentReason::Destroyed, 0);
            self.pending.session = true;
            self.notice(format!("{name} crashed into {body} at UT {at:.0}."));
            if was_active {
                self.choose_active_after(id, "crashed");
            }
            self.send_desired_world(false);
        }
    }

    /// Which vessels are materialised, as the active vessel moves: the
    /// server's decision (proto/nova_control.proto, Reconcile). A change is
    /// a new desired world.
    fn proximity(&mut self) {
        if self.world.scene != Scene::Flight || self.control.is_none() {
            return;
        }
        let ut = self.world.ut;
        let Some(active) = self.world.vessels.get(&self.world.active_vessel) else { return };
        if !self.bubble.contains(&active.id) {
            return;
        }
        let (body, at) = active.position_at(&self.bodies, ut);
        self.active_position = Some((body, at));
        let mut enter = Vec::new();
        let mut leave = Vec::new();
        for v in self.world.vessels.values() {
            if v.id == active.id {
                continue;
            }
            let (b, p) = v.position_at(&self.bodies, ut);
            let d = if b == body { distance(p, at) } else { f64::INFINITY };
            if self.bubble.contains(&v.id) {
                let flying = v.kinematics.situation == Situation::Flying && !v.on_rails();
                if d > if flying { BUBBLE_LEAVE_FLYING } else { BUBBLE_LEAVE } {
                    leave.push((v.id, d));
                }
            } else if d < BUBBLE_ENTER {
                enter.push((v.id, d));
            }
        }
        if enter.is_empty() && leave.is_empty() {
            return;
        }
        let active = active.id;
        for (id, d) in &leave {
            log::info!(target: "control", "vessel {id} is {d:.0} m from the active vessel: out of physics range, on rails from here");
            self.bubble.remove(id);
            self.trace(Subsystem::Structure, Some(*id), "dematerialise", || serde_json::json!({ "active": active, "distance_m": d }));
        }
        for (id, d) in &enter {
            log::info!(target: "control", "vessel {id} is {d:.0} m from the active vessel: in physics range, to be materialised");
            self.bubble.insert(*id);
            self.trace(Subsystem::Structure, Some(*id), "materialise", || serde_json::json!({ "active": active, "distance_m": d }));
        }
        self.send_desired_world(false);
    }

    /// The vessels the server's physics holds: whether each is in sunlight,
    /// every frame, and how strong it is, once a second; and its osculating
    /// orbit, for the topic channel, once a second while it changes.
    fn watch_physics(&mut self) {
        let ut = self.world.ut;
        let look = self.now - self.osculating_checked >= OSCULATING_INTERVAL;
        if look {
            self.osculating_checked = self.now;
        }
        for id in self.bubble.clone() {
            let Some(v) = self.world.vessels.get_mut(&id) else { continue };
            if v.on_rails() {
                continue;
            }
            if v.fault.is_none() && resources::lit_at(&self.bodies, v, ut) != v.sunlit {
                v.dirty = true;
            }
            // Once a second is enough for the strength of sunlight, and it
            // bounds what a vessel turning about on the edge of a step
            // costs: a step is a new solve. A planet's own steps come at
            // their times (`GroupSim::sync_sun`); it is a vessel in orbit of
            // the Sun, whose distance is the physics', that may so take a
            // step up to a second later than it would on rails or just
            // after a load.
            if look && v.fault.is_none() && resources::sun_strength(&self.bodies, v, ut) != v.sunlight {
                v.dirty = true;
            }
            // Once a second; and at once for a vessel not looked at yet.
            if !look && (self.osculating.contains_key(&id) || v.landed()) {
                continue;
            }
            let k = &v.kinematics;
            let orbit = if v.landed() {
                None
            } else {
                trajectory::body(&self.bodies, k.body)
                    .and_then(|b| orbit::from_state(b.mu, k.position, k.velocity, ut))
                    .map(|elements| Orbit { body: k.body, elements })
            };
            let same = match (self.osculating.get(&id), &orbit) {
                (None, None) => true,
                (Some(a), Some(b)) => a.body == b.body && same_orbit(&a.elements, &b.elements),
                _ => false,
            };
            if !same {
                match orbit {
                    Some(o) => self.osculating.insert(id, o),
                    None => self.osculating.remove(&id),
                };
                self.pending.orbit.insert(id);
                self.pending.summary.insert(id);
            }
        }
    }

    /// The next event on the trajectory of a materialised vessel, and the
    /// greatest rate the background can keep up with: told to the client
    /// when either changes (proto/nova_control.proto, WarpLimit), and the
    /// clock's own rate held to them (architecture §6): below the rate
    /// asked for while the background lags, stepped down as the event
    /// nears so that it is passed at no more than [`EVENT_WARP`].
    fn update_warp(&mut self) {
        let ut = self.world.ut;
        let mut next: Option<(f64, String)> = None;
        if self.world.scene == Scene::Flight {
            for id in &self.bubble {
                let Some(v) = self.world.vessels.get(id) else { continue };
                let Some(patch) = v.trajectory.current() else { continue };
                let Some(b) = trajectory::body(&self.bodies, patch.orbit.body) else { continue };
                for e in trajectory::events(&self.bodies, patch, ut, world::atmosphere_depth(b)) {
                    let what = match e.kind {
                        EventKind::Escape { to } | EventKind::Encounter { to } => format!(
                            "{} enters the sphere of influence of {}",
                            v.name,
                            trajectory::body(&self.bodies, to).map_or("?", |b| b.name.as_str())
                        ),
                        EventKind::AtmosphereEntry => format!("{} enters the atmosphere of {}", v.name, b.name),
                        EventKind::Impact => format!("{} reaches the surface of {}", v.name, b.name),
                        EventKind::Periapsis | EventKind::Apoapsis => continue,
                    };
                    if next.as_ref().is_none_or(|(t, _)| e.ut < *t) {
                        next = Some((e.ut, what));
                    }
                    break;
                }
            }
        }
        let (at, reason) = next.unwrap_or((0.0, String::new()));
        let max_rate = if self.lagging { (self.clock.rate * 0.1).max(1.0) } else { 0.0 };
        let max_rate = if self.lagging && self.warp_limit.1 > 0.0 { self.warp_limit.1 } else { max_rate };
        if (at, max_rate) != self.warp_limit {
            self.warp_limit = (at, max_rate);
            if self.control.is_some() {
                let reason = if max_rate > 0.0 && reason.is_empty() { "the simulation of vessels in the background is behind".to_string() } else { reason };
                self.send_control(cp::server_to_client::Kind::WarpLimit(cp::WarpLimit { ut: at, reason, max_rate }));
            }
        }
        let mut rate = self.clock.nominal;
        if max_rate > 0.0 {
            rate = rate.min(max_rate);
        }
        if at > ut {
            rate = rate.min(EVENT_WARP.max((at - ut) / EVENT_LEAD));
        }
        if rate != self.clock.rate {
            self.clock.rate = rate;
            self.hold_clock();
        }
    }

    fn identity(&self, vessel: VesselId) -> Option<cp::VesselIdentity> {
        let v = self.world.vessels.get(&vessel)?;
        Some(cp::VesselIdentity {
            vessel,
            structure_hash: save::structure_hash(v),
            structure_revision: v.revision,
            root_part: v.root(),
            parts: v.part_ids(),
        })
    }

    /// Bookkeeping after `original` shed parts into `new` vessels.
    fn after_split(&mut self, original: VesselId, before: &[PartId], new: &[VesselId], physics: bool) -> Vec<cp::VesselIdentity> {
        let mut identities = Vec::new();
        if let Some(v) = self.world.vessels.get(&original) {
            let departed: Vec<PartId> = before.iter().copied().filter(|p| v.part(*p).is_none()).collect();
            self.pending.structure.insert(original);
            self.pending.parts_removed(original, &departed);
            self.out_full.insert(original);
            identities.extend(self.identity(original));
        }
        for &id in new {
            if physics {
                self.split_from.insert(id, (original, self.world.ut));
            }
            // A piece of a materialised vessel is in the scene with it.
            if self.bubble.contains(&original) {
                self.bubble.insert(id);
            }
            self.pending.upserted.insert(id);
            self.out_full.insert(id);
            identities.extend(self.identity(id));
        }
        identities
    }

    fn on_control_command(&mut self, conn: ConnId, cmd: cp::Command) {
        self.control_command(Origin::Control(conn, cmd.id), cmd.op);
    }

    /// A control-channel command, from KSP or from a debug peer: one path
    /// for both, the answer to `origin`.
    fn control_command(&mut self, origin: Origin, op: Option<cp::command::Op>) {
        use cp::command::Op;
        let Some(op) = op else {
            self.reply(origin, Outcome::new(cp::Status::InvalidArgument, "command without an operation"));
            return;
        };
        let outcome = match op {
            Op::NewGame(_) | Op::LoadGame(_) | Op::Launch(_) if self.refusal().is_some() => {
                Outcome::new(cp::Status::Refused, self.refusal().unwrap_or_default())
            }
            Op::NewGame(g) => 'new_game: {
                let saves = self.saves_for_journal(true);
                let news = match self.keep_old_game() {
                    Ok(news) => news,
                    Err(cannot) => break 'new_game cannot_keep(&cannot),
                };
                self.begin_journal_with(crate::journal::pj::LoadKind::NewGame, Vec::new(), false, saves);
                self.launch_snapshot = None;
                self.prelaunch_snapshot = None;
                let title = if g.title.is_empty() { "Nova" } else { g.title.as_str() };
                self.replace_world(World::new_game(title));
                if let Some(news) = news {
                    self.must_read(news);
                }
                self.autosave();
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
                Some(scene) => self.op_request_scene(scene),
                None => Outcome::new(cp::Status::InvalidArgument, "unknown scene"),
            },
            Op::Launch(l) => self.op_launch(&l),
            Op::RevertToLaunch(_) => self.op_restore(self.launch_snapshot.clone(), "launch", None, crate::journal::pj::LoadKind::RevertLaunch),
            Op::RevertToEditor(_) => self.op_revert_to_editor(),
            Op::Recover(r) => self.op_recover(r.vessel),
            Op::Terminate(t) => self.op_terminate(t.vessel),
            Op::DevPlace(p) if self.refusal().is_some() => {
                let _ = p;
                Outcome::new(cp::Status::Refused, self.refusal().unwrap_or_default())
            }
            Op::DevPlace(p) => self.op_dev_place(&p),
            Op::DevOverloadJoint(o) => self.op_dev_overload_joint(&o),
            Op::DevSetMotion(m) => self.op_dev_set_motion(&m),
            Op::DevTerrainEdit(e) => self.op_dev_terrain_edit(&e),
            Op::TerrainQuads(t) => self.op_terrain_quads(&t),
            Op::Scenery(s) => self.op_scenery(&s),
            Op::OfferScenery(o) => self.op_offer_scenery(&o),
            Op::BelowTerrain(b) => self.op_below_terrain(b.vessel),
            Op::SwitchTo(s) => self.op_switch_to(s.vessel),
            Op::Stage(_) => self.op_stage(),
            Op::SetWarp(w) => {
                if !(w.rate.is_finite() && (MIN_WARP..=MAX_WARP).contains(&w.rate)) {
                    Outcome::new(cp::Status::InvalidArgument, format!("cannot warp at {}x: give a rate from {MIN_WARP} to {MAX_WARP}", w.rate))
                } else {
                    self.clock.nominal = w.rate;
                    self.update_warp();
                    self.pending.clock = true;
                    Outcome::ok()
                }
            }
            Op::SetPaused(p) => {
                if self.clock.paused != p.paused {
                    self.clock.paused = p.paused;
                    self.hold_clock();
                    // Samples were tagged by the client's wall clock for
                    // ticks a running clock would have reached: across a
                    // pause they are for no tick the player meant, and
                    // the client tags afresh when it resumes.
                    self.samples.clear();
                }
                Outcome::ok()
            }
            Op::SetSas(c) => self.op_set_sas(self.control_target_id(c.vessel), c.on),
            Op::SetRcs(c) => self.op_set_rcs(self.control_target_id(c.vessel), c.on),
            // The gear key, on a vessel with legs or without.
            Op::SetLegs(c) => self.op_set_legs(self.control_target_id(c.vessel), c.extended, &[]),
            Op::SetReferenceFrame(c) => match cp::ReferenceFrame::try_from(c.frame) {
                Ok(cp::ReferenceFrame::Surface) => self.op_set_reference_frame(self.control_target_id(c.vessel), ReferenceFrame::Surface),
                Ok(cp::ReferenceFrame::Orbit) => self.op_set_reference_frame(self.control_target_id(c.vessel), ReferenceFrame::Orbit),
                Err(_) => Outcome::new(cp::Status::InvalidArgument, "there is no such reference frame"),
            },
            Op::ReportInstall(r) => self.op_report_install(r),
            Op::ReportPartGeometry(r) => self.op_report_part_geometry(&r),
            Op::NewCraft(_) => self.op_new_craft(),
            Op::StructureChanged(s) => self.op_structure_changed(&s),
            Op::OpenCraft(o) => self.op_open_craft(&o.name),
            Op::Undo(_) => self.op_history(true),
            Op::Redo(_) => self.op_history(false),
            Op::SaveCraft(c) => self.op_save_craft(&c.name),
            Op::CrewEva(_) | Op::CrewBoard(_) | Op::CrewTransfer(_) => Outcome::new(cp::Status::Unimplemented, "crew commands are not implemented"),
            Op::ListCrafts(_) => {
                self.read_craft_files();
                Outcome { crafts: Some(cp::CraftList { crafts: self.craft_files.clone() }), ..Outcome::ok() }
            }
        };
        self.reply(origin, outcome);
    }

    // ---- The editor (architecture §9; proto/nova_control.proto, "The editor") ----

    fn editor_answer(&self, part_ids: Vec<PartId>) -> Option<cp::EditorAnswer> {
        Some(cp::EditorAnswer { part_ids, revision: self.world.editor.as_ref().map_or(0, |d| d.revision) })
    }

    fn not_in_editor(&self) -> Option<Outcome> {
        (self.world.scene != Scene::Editor).then(|| Outcome::new(cp::Status::Unavailable, "the game is not in the editor"))
    }

    fn op_new_craft(&mut self) -> Outcome {
        if let Some(refused) = self.not_in_editor() {
            return refused;
        }
        self.world.editor = Some(CraftDoc::new());
        self.history.clear();
        self.set_saved(None);
        self.pending.editor = true;
        self.send_editor_craft(true);
        Outcome { editor: self.editor_answer(Vec::new()), ..Outcome::ok() }
    }

    /// Tell the control client what its editor is to hold: the craft of
    /// the open document (proto/nova_control.proto, SetEditorCraft). Only
    /// in the editor; elsewhere the client is told when it gets there.
    fn send_editor_craft(&mut self, fresh: bool) {
        if self.control.is_none() || self.world.scene != Scene::Editor {
            return;
        }
        let Some(doc) = self.world.editor.as_ref() else { return };
        let index: BTreeMap<PartId, usize> = doc.craft_parts().enumerate().map(|(i, p)| (p.id, i)).collect();
        self.last_directive = self.last_directive.wrapping_add(1).max(1);
        self.directive_sent = Some(self.last_directive);
        let directive = cp::SetEditorCraft {
            directive: self.last_directive,
            revision: doc.revision,
            name: doc.name.clone(),
            parts: doc
                .craft_parts()
                .map(|p| cp::EditorPart {
                    id: p.id,
                    part_name: p.name.clone(),
                    parent: index.get(&p.parent).map_or(-1, |i| *i as i32),
                    loose: false,
                    position: p.placement.org_pos.clone(),
                    rotation: p.placement.org_rot.clone(),
                    attachment: p.placement.attachment.clone(),
                    symmetry: p.symmetry.iter().filter_map(|s| index.get(s)).map(|i| *i as u32).collect(),
                    mirror: p.mirror,
                    editor: p.editor.clone(),
                    copy_of: 0,
                    shape: part_shape(p),
                })
                .collect(),
            root_position: doc.root_position.clone(),
            fresh,
            description: doc.description.clone(),
        };
        self.send_control(cp::server_to_client::Kind::SetEditorCraft(directive));
    }

    /// Note the shapes of the editor's parts that are new or whose
    /// dimensions changed since `before`, for EditorShapes
    /// (proto/nova_control.proto). Only in the editor, like SetEditorCraft.
    fn note_editor_shapes(&mut self, before: &CraftDoc) {
        if self.control.is_none() || self.world.scene != Scene::Editor {
            return;
        }
        let Some(doc) = self.world.editor.as_ref() else { return };
        for p in &doc.parts {
            if before.part(p.id).is_none_or(|old| old.config.shape != p.config.shape || old.config.legs_extended != p.config.legs_extended || old.name != p.name) {
                if let Some(shape) = part_shape(p) {
                    self.editor_shapes.insert(p.id, shape);
                }
            }
        }
    }

    /// Send what [`Self::note_editor_shapes`] noted in this input, after
    /// its replies.
    fn send_editor_shapes(&mut self) {
        if self.editor_shapes.is_empty() {
            return;
        }
        let shapes = std::mem::take(&mut self.editor_shapes).into_values().collect();
        if self.world.scene == Scene::Editor {
            self.send_control(cp::server_to_client::Kind::EditorShapes(cp::EditorShapes { shapes }));
        }
    }

    /// One step along the open document's history: back, or forward again.
    fn op_history(&mut self, back: bool) -> Outcome {
        let Some(doc) = self.world.editor.as_ref() else {
            return Outcome::new(cp::Status::Unavailable, "no craft is open in the editor");
        };
        let stepped = if back { self.history.undo(doc) } else { self.history.redo(doc) };
        let Some(doc) = stepped else {
            return Outcome::new(cp::Status::Refused, if back { "there is nothing to undo" } else { "there is nothing to redo" });
        };
        debug_assert_eq!(doc.check(), Ok(()));
        self.world.editor = Some(doc);
        self.pending.editor = true;
        self.send_editor_craft(false);
        Outcome { editor: self.editor_answer(Vec::new()), ..Outcome::ok() }
    }

    // ---- Craft files (architecture §9) ---------------------------------------

    fn craft_dir(&self) -> PathBuf {
        self.cfg.data_dir.join("crafts")
    }

    /// Read what craft files there are. A file that cannot be read is left
    /// out and logged; it is not this server's, or it is damaged.
    fn read_craft_files(&mut self) {
        use prost::Message;
        let mut crafts: Vec<cp::CraftSummary> = Vec::new();
        let mut files: Vec<PathBuf> = match std::fs::read_dir(self.craft_dir()) {
            Ok(dir) => dir.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "nvc")).collect(),
            Err(_) => Vec::new(),
        };
        files.sort();
        for path in files {
            let file = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| nova_proto::save::CraftFile::decode(bytes.as_slice()).map_err(|e| e.to_string()));
            match file {
                Ok(file) if file.document.is_some() => {
                    let m = file.metadata.unwrap_or_default();
                    // When it was written is the file system's to say.
                    let saved_at = std::fs::metadata(&path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs());
                    crafts.push(cp::CraftSummary {
                        name: m.name,
                        parts: m.part_count.max(0) as u32,
                        stages: m.stage_count.max(0) as u32,
                        dry_mass: f64::from(m.dry_mass),
                        loaded_mass: f64::from(m.total_mass),
                        description: m.description,
                        saved_at,
                        payload_slots: m.payload_slots,
                        adapters: m.adapters,
                        adapter_diameter: m.adapter_diameter,
                    });
                }
                Ok(_) => log::warn!(target: "craft", "{} is not a craft file of this server's; it is not listed", path.display()),
                Err(e) => log::warn!(target: "craft", "{} cannot be read ({e}); it is not listed", path.display()),
            }
        }
        crafts.sort_by(|a, b| a.name.cmp(&b.name));
        if crafts != self.craft_files {
            self.craft_files = crafts;
            self.pending.craft_files = true;
            // What the launch being set up names may have come or gone.
            self.refresh_launch_setup();
        }
    }

    /// Whether the craft file at `path` may be written over: there is none,
    /// or it opens; else why it does not.
    fn craft_file_opens(&self, path: &std::path::Path) -> Result<(), String> {
        use prost::Message;
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        let file = nova_proto::save::CraftFile::decode(bytes.as_slice()).map_err(|e| e.to_string())?;
        // Ids of its own: the world's are not spent on a look.
        let mut next: PartId = 0;
        CraftDoc::from_file(&self.catalog, &file, || {
            next = next.saturating_add(1);
            next
        })
        .map(|_| ())
    }

    /// Save the craft of the open document as a craft file.
    fn op_save_craft(&mut self, name: &str) -> Outcome {
        use prost::Message;
        let Some(doc) = self.world.editor.as_ref() else {
            return Outcome::new(cp::Status::Unavailable, "no craft is open in the editor");
        };
        let name = if name.is_empty() { doc.name.clone() } else { name.to_string() };
        let stem = match craft::file_stem(&name) {
            Ok(stem) => stem,
            Err(why) => return Outcome::new(cp::Status::InvalidArgument, why),
        };
        if doc.root().is_none() {
            return Outcome::new(cp::Status::Refused, "there is no craft to save: the editor is empty");
        }
        let mut file = doc.to_file(&self.catalog);
        if let Some(m) = file.metadata.as_mut() {
            m.name = name.clone();
        }
        if let Some(d) = file.document.as_mut() {
            d.name = name.clone();
        }
        let saved = SavedCraft::of(doc, &name);
        let path = self.craft_dir().join(format!("{stem}.nvc"));
        // As a save does ([`Core::write_save`]), but looked at every time: a
        // craft file is small, and saved when the player says so.
        if let Err(why) = self.craft_file_opens(&path) {
            log::error!(target: "craft", "{} cannot be opened: {why}", path.display());
            match save::set_aside(&path, save::Aside::Unreadable) {
                Ok(kept) => {
                    log::warn!(target: "craft", "{} is kept as {kept}", path.display());
                    self.must_read(format!("There was already a file for a craft named {name}, which could not be opened. It was not replaced: it is kept as {kept} in Nova's crafts folder."));
                }
                Err(e) => {
                    log::error!(target: "craft", "{} cannot be set aside: {e}", path.display());
                    return Outcome::new(
                        cp::Status::Refused,
                        format!("The craft was not saved: there is already a file for a craft named {name}, which cannot be opened and could not be kept under another name ({e})."),
                    );
                }
            }
        }
        match save::write_atomic(&path, &file.encode_to_vec()) {
            Ok(()) => {
                log::info!(target: "craft", "saved craft {name:?} as {}", path.display());
                // The document, as it is and under its own name, is what
                // that file now holds.
                self.set_saved(Some(saved));
                self.pending.editor = true;
                self.read_craft_files();
                Outcome::ok()
            }
            Err(e) => {
                log::error!(target: "craft", "saving craft {name:?} as {} failed: {e}", path.display());
                Outcome::new(cp::Status::Internal, format!("could not save the craft: {e}"))
            }
        }
    }

    /// Open a craft file as the document: its parts under new ids.
    fn op_open_craft(&mut self, name: &str) -> Outcome {
        use prost::Message;
        if let Some(refused) = self.not_in_editor() {
            return refused;
        }
        let stem = match craft::file_stem(name) {
            Ok(stem) => stem,
            Err(why) => return Outcome::new(cp::Status::InvalidArgument, why),
        };
        let path = self.craft_dir().join(format!("{stem}.nvc"));
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Outcome::new(cp::Status::Unavailable, format!("there is no craft named {name:?}"));
            }
            Err(e) => {
                log::error!(target: "craft", "reading {} failed: {e}", path.display());
                return Outcome::new(cp::Status::Internal, format!("could not read the craft {name:?}: {e}"));
            }
        };
        // Ids come from the world's counter, and only if the file is sound.
        let mut next = self.world.next_part_id;
        let opened = nova_proto::save::CraftFile::decode(bytes.as_slice()).map_err(|e| e.to_string()).and_then(|file| {
            CraftDoc::from_file(&self.catalog, &file, || {
                let id = next;
                next = next.saturating_add(1);
                id
            })
        });
        match opened {
            Ok(doc) => {
                log::info!(target: "craft", "opened craft {name:?} ({} parts) from {}", doc.parts.len(), path.display());
                let ids: Vec<PartId> = doc.parts.iter().map(|p| p.id).collect();
                self.world.next_part_id = next;
                self.set_saved(Some(SavedCraft::of(&doc, name)));
                self.world.editor = Some(doc);
                self.history.clear();
                self.pending.editor = true;
                self.send_editor_craft(true);
                Outcome { editor: self.editor_answer(ids), ..Outcome::ok() }
            }
            Err(why) => {
                log::error!(target: "craft", "{} is not a usable craft file: {why}", path.display());
                Outcome::new(cp::Status::Internal, format!("the craft {name:?} cannot be opened: {why}"))
            }
        }
    }

    /// The path of the craft file of this name; or the refusal, if it is
    /// not a name a craft file can have.
    fn craft_path(&self, name: &str) -> Result<PathBuf, Outcome> {
        match craft::file_stem(name) {
            Ok(stem) => Ok(self.craft_dir().join(format!("{stem}.nvc"))),
            Err(why) => Err(Outcome::new(cp::Status::InvalidArgument, why)),
        }
    }

    /// Delete a craft file. The open document is not touched; it is
    /// unsaved from now on if that was its file.
    fn op_delete_craft_file(&mut self, name: &str) -> Outcome {
        let path = match self.craft_path(name) {
            Ok(path) => path,
            Err(refused) => return refused,
        };
        match std::fs::remove_file(&path) {
            Ok(()) => {
                log::info!(target: "craft", "deleted craft {name:?} ({})", path.display());
                if self.saved.as_ref().is_some_and(|s| s.file == name) {
                    self.set_saved(None);
                    self.pending.editor = true;
                }
                self.read_craft_files();
                Outcome::ok()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Outcome::new(cp::Status::UnknownTarget, format!("there is no craft named {name:?}")),
            Err(e) => {
                log::error!(target: "craft", "deleting {} failed: {e}", path.display());
                Outcome::new(cp::Status::Internal, format!("could not delete the craft {name:?}: {e}"))
            }
        }
    }

    /// Give a craft file another name. The file's name is in the file
    /// (its metadata and its document), so it is written again under the
    /// new name, with the time the old one was written, and the old one
    /// removed. Nothing is replaced.
    fn op_rename_craft_file(&mut self, name: &str, to: &str) -> Outcome {
        use prost::Message;
        let (from, into) = match (self.craft_path(name), self.craft_path(to)) {
            (Ok(from), Ok(into)) => (from, into),
            (Err(refused), _) | (_, Err(refused)) => return refused,
        };
        let bytes = match std::fs::read(&from) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Outcome::new(cp::Status::UnknownTarget, format!("there is no craft named {name:?}"));
            }
            Err(e) => {
                log::error!(target: "craft", "reading {} failed: {e}", from.display());
                return Outcome::new(cp::Status::Internal, format!("could not read the craft {name:?}: {e}"));
            }
        };
        if name == to {
            return Outcome::ok();
        }
        if into.exists() {
            return Outcome::new(cp::Status::Refused, format!("there is already a craft named {to:?}"));
        }
        let mut file = match nova_proto::save::CraftFile::decode(bytes.as_slice()) {
            Ok(file) if file.document.is_some() => file,
            Ok(_) => return Outcome::new(cp::Status::Internal, format!("the craft {name:?} cannot be renamed: it is not one of this server's")),
            Err(e) => return Outcome::new(cp::Status::Internal, format!("the craft {name:?} cannot be renamed: {e}")),
        };
        file.metadata.get_or_insert_with(Default::default).name = to.to_string();
        if let Some(d) = file.document.as_mut() {
            d.name = to.to_string();
        }
        let written_at = std::fs::metadata(&from).and_then(|m| m.modified()).ok();
        if let Err(e) = save::write_atomic(&into, &file.encode_to_vec()) {
            log::error!(target: "craft", "writing {} failed: {e}", into.display());
            return Outcome::new(cp::Status::Internal, format!("could not rename the craft {name:?}: {e}"));
        }
        // The craft was saved when it was saved, whatever its file is called.
        if let Some(at) = written_at {
            let kept = std::fs::File::options().write(true).open(&into).and_then(|f| f.set_modified(at));
            if let Err(e) = kept {
                log::warn!(target: "craft", "{} could not be given the time it was saved: {e}", into.display());
            }
        }
        if let Err(e) = std::fs::remove_file(&from) {
            log::error!(target: "craft", "removing {} failed: {e}", from.display());
        }
        log::info!(target: "craft", "renamed craft {name:?} to {to:?} ({})", into.display());
        if let Some(saved) = self.saved.as_mut().filter(|s| s.file == name) {
            saved.file = to.to_string();
            self.pending.editor = true;
        }
        self.read_craft_files();
        Outcome::ok()
    }

    /// The craft's name or description changed on the server's side: the
    /// control client is told, so that stock's editor shows them and its
    /// next report restates them.
    fn op_craft_info(&mut self, change: impl FnOnce(&mut CraftDoc) -> Result<(), craft::DocError>) -> Outcome {
        let outcome = self.op_document(|doc, _| change(doc));
        if outcome.status == cp::Status::Ok && self.control.is_some() && self.world.scene == Scene::Editor {
            if let Some(doc) = self.world.editor.as_ref() {
                let info = cp::SetCraftInfo { name: doc.name.clone(), description: doc.description.clone() };
                self.send_control(cp::server_to_client::Kind::SetCraftInfo(info));
            }
        }
        outcome
    }

    /// Whether the open document's craft differs from what was last saved
    /// or opened (proto/nova_topics.proto, EditorCraft.unsaved).
    fn unsaved(&self) -> bool {
        let Some(doc) = self.world.editor.as_ref() else { return false };
        if let Some((revision, unsaved)) = self.unsaved_at.get() {
            if revision == doc.revision {
                return unsaved;
            }
        }
        let unsaved = doc.root().is_some() && !self.saved.as_ref().is_some_and(|s| s.is(doc));
        self.unsaved_at.set(Some((doc.revision, unsaved)));
        unsaved
    }

    fn set_saved(&mut self, saved: Option<SavedCraft>) {
        self.saved = saved;
        self.unsaved_at.set(None);
    }

    /// What KSP's editor holds, whole, after a change.
    fn op_structure_changed(&mut self, changed: &cp::StructureChanged) -> Outcome {
        if let Some(refused) = self.not_in_editor() {
            return refused;
        }
        // A report from an editor that has since been told to hold
        // something else (another peer changed the document) describes
        // what is no longer the document: it changes nothing.
        if let Some(last) = self.directive_sent {
            if changed.based_on != last {
                log::info!(target: "craft", "a structure report based on directive {} crossed directive {last}; it changes nothing", changed.based_on);
                return Outcome::new(
                    cp::Status::Superseded,
                    format!("the editor was told to hold directive {last} after this report (based on {})", changed.based_on),
                );
            }
        }
        let report = craft::Report {
            name: changed.name.clone(),
            description: changed.description.clone(),
            root_height: changed.root_height,
            root_position: changed.root_position.clone(),
            parts: changed
                .parts
                .iter()
                .map(|p| craft::ReportedPart {
                    id: p.id,
                    name: p.part_name.clone(),
                    parent: usize::try_from(p.parent).ok(),
                    loose: p.loose,
                    placement: catalog::Placement {
                        org_pos: p.position.clone(),
                        org_rot: p.rotation.clone(),
                        attachment: p.attachment.clone(),
                    },
                    symmetry: p.symmetry.iter().map(|s| *s as usize).collect(),
                    mirror: p.mirror,
                    editor: p.editor.clone(),
                    copy_of: p.copy_of,
                })
                .collect(),
        };
        if let Some(bad) = changed.parts.iter().position(|p| p.parent < -1) {
            return Outcome::new(cp::Status::InvalidArgument, format!("part {bad} has parent index {}", changed.parts[bad].parent));
        }
        let mut doc = self.world.editor.take().unwrap_or_default();
        let before = doc.clone();
        // Ids come from the world's counter: a part of a document and a part
        // of a vessel never share one. Minted only if the report is sound.
        let mut next = self.world.next_part_id;
        let applied = doc.apply(&self.catalog, &report, || {
            let id = next;
            next = next.saturating_add(1);
            id
        });
        let outcome = match applied {
            Ok(ids) => {
                self.world.next_part_id = next;
                // A report that restates the document changes nothing and
                // is no step of its history.
                self.pending.editor |= doc.revision != before.revision;
                self.history.record(&before, &doc);
                self.world.editor = Some(doc);
                self.note_editor_shapes(&before);
                return Outcome { editor: self.editor_answer(ids), ..Outcome::ok() };
            }
            Err(e) => Outcome::new(cp::Status::InvalidArgument, e.to_string()),
        };
        self.world.editor = Some(doc);
        outcome
    }

    /// A command on the open craft document, from the UI.
    fn op_document(&mut self, change: impl FnOnce(&mut CraftDoc, &Catalog) -> Result<(), craft::DocError>) -> Outcome {
        let Some(doc) = self.world.editor.as_mut() else {
            return Outcome::new(cp::Status::Unavailable, "no craft is open in the editor");
        };
        let before = doc.clone();
        match change(doc, &self.catalog) {
            Ok(()) => {
                self.pending.editor |= doc.revision != before.revision;
                self.history.record(&before, doc);
                self.note_editor_shapes(&before);
                Outcome::ok()
            }
            Err(e) => {
                let status = match e {
                    craft::DocError::UnknownPart(_) | craft::DocError::UnknownStage(_) => cp::Status::UnknownTarget,
                    craft::DocError::Invalid(_) => cp::Status::InvalidArgument,
                    craft::DocError::Refused(_) => cp::Status::Refused,
                };
                Outcome::new(status, e.to_string())
            }
        }
    }

    fn op_set_part_stage(&mut self, c: &tp::SetPartStage) -> Outcome {
        use tp::set_part_stage::To;
        let target = match c.to {
            Some(To::Stage(id)) => craft::StageTarget::Stage(id),
            Some(To::NewStageAt(at)) => craft::StageTarget::NewAt(at as usize),
            Some(To::Unstaged(_)) => craft::StageTarget::Unstaged,
            None => return Outcome::new(cp::Status::InvalidArgument, "SetPartStage does not say where to"),
        };
        if c.vessel != 0 {
            return self.op_restage(c.vessel, |stages, next, parts| {
                // A part whose stage has fired is in no stage still to fire
                // and goes in none (STAGE-40): firing it again would do
                // nothing, but it would leave with another stage.
                if let Some(p) = c.parts.iter().filter_map(|id| parts.iter().find(|p| p.id == *id)).find(|p| p.fired || p.ignited) {
                    return Err(craft::DocError::Refused(format!("{} has already fired", p.title())));
                }
                staging::set_stage(stages, next, &c.parts, target, |id| {
                    parts.iter().find(|p| p.id == id).map(|p| staging::Named { title: p.title(), stageable: p.def().is_some_and(craft::stageable) })
                })
                .map(drop)
            });
        }
        self.op_document(|doc, _| doc.set_stage(&c.parts, target))
    }

    /// A staging command addressed to a vessel in flight
    /// (specs/design/staging.md STAGE-41): the editor's rule on the
    /// vessel's stages still to fire, its feed marks staying with their
    /// stages (STAGE-21). Only a vessel the player can command (it has a
    /// command part). The resource simulation is rebuilt on the new order:
    /// drain order follows it.
    fn op_restage(
        &mut self,
        vessel: VesselId,
        change: impl FnOnce(&mut Vec<world::Stage>, &mut world::StageId, &[world::Part]) -> Result<(), craft::DocError>,
    ) -> Outcome {
        let Some(v) = self.world.vessels.get_mut(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, "that vessel no longer exists");
        };
        if !v.controllable(&self.world.roster) {
            return Outcome::new(cp::Status::Refused, format!("{} has no core and no pilot at its controls: its staging cannot be changed", v.name));
        }
        let name = v.name.clone();
        let parts = v.parts.clone();
        match v.restage(|stages, next| change(stages, next, &parts)) {
            Ok(()) => {
                self.sims.restructure(vessel);
                self.pending.staging.insert(vessel);
                Outcome::ok()
            }
            Err(e) => {
                let (status, message) = match e {
                    craft::DocError::UnknownPart(_) => (cp::Status::UnknownTarget, format!("that part is no longer on {name}")),
                    craft::DocError::UnknownStage(_) => (cp::Status::UnknownTarget, format!("that stage is no longer in the staging order of {name}")),
                    craft::DocError::Invalid(m) => (cp::Status::InvalidArgument, m),
                    craft::DocError::Refused(m) => (cp::Status::Refused, m),
                };
                Outcome::new(status, message)
            }
        }
    }

    fn op_set_tank_loadout(&mut self, c: &tp::SetTankLoadout) -> Outcome {
        let tanks: Vec<catalog::TankDef> =
            c.tanks.iter().map(|t| catalog::TankDef { resource: t.resource.clone(), capacity: t.capacity, tier: t.tier, amount: t.amount }).collect();
        self.op_document(|doc, catalog| doc.set_tank_loadout(catalog, &c.parts, &tanks, c.automatic))
    }

    fn op_load_tanks_for_engine(&mut self, c: &tp::LoadTanksForEngine) -> Outcome {
        self.op_document(|doc, catalog| doc.load_tanks_for_engine(catalog, &c.parts, (c.engine != 0).then_some(c.engine)))
    }

    fn op_launch(&mut self, launch: &cp::Launch) -> Outcome {
        // The craft: the document open in the editor, or a named fixture.
        let craft: catalog::CraftDef = if launch.craft.is_empty() {
            if self.world.editor.is_none() {
                return Outcome::new(cp::Status::Unavailable, "no craft is open in the editor");
            }
            // As the Launch dialog would launch it with no payload chosen:
            // a launcher is refused, a payload craft goes without its
            // adapter.
            match self.mission(&tp::LaunchDraft::default()).craft {
                Ok(craft) => craft,
                Err(why) => return Outcome::new(cp::Status::Refused, why),
            }
        } else {
            match self.catalog.craft(&launch.craft) {
                Some(craft) => (**craft).clone(),
                None => return Outcome::new(cp::Status::UnknownTarget, format!("no craft named {:?}", launch.craft)),
            }
        };
        // Its crew (CREW-2, CREW-14): the seats named, or the
        // server's pre-fill.
        let rows = crew::seat_rows(&self.catalog, &craft, &[]);
        let picks: Vec<crew::SeatPick> = launch.crew.iter().map(crew::SeatPick::from).collect();
        let seated = match self.choose_crew(&rows, (!picks.is_empty()).then_some(picks.as_slice())) {
            Ok(seated) => seated,
            Err(why) => return Outcome::new(cp::Status::Refused, why),
        };
        self.launch_def(craft, &launch.site, &crew_places(&rows, &seated))
    }

    /// Who sits in each of `rows`: the picks checked, or with none the
    /// server's pre-fill.
    fn choose_crew(&self, rows: &[crew::SeatRow], picks: Option<&[crew::SeatPick]>) -> Result<Vec<Option<String>>, String> {
        let available = self.world.available_crew();
        match picks {
            None => Ok(crew::prefill(rows, &available)),
            Some(picks) => crew::resolve(rows, picks, &available, &self.world.roster),
        }
    }

    /// Launch `craft` at `site` with `crew` seated ((part index, seat,
    /// name), checked by [`crew::resolve`] or chosen by [`crew::prefill`])
    /// and go to flight: the one way a vessel is launched, for `Launch` and
    /// `LaunchMission`. Nothing changes unless it is launched.
    fn launch_def(&mut self, craft: catalog::CraftDef, site: &str, crew: &[(usize, u32, String)]) -> Outcome {
        if let Some(refused) = self.game_to_enter_first() {
            return refused;
        }
        if let Some(site) = self.catalog.site(site) {
            self.physics.add_site_pad(&self.bodies, site);
        }
        let kinematics = self.catalog.site(site).and_then(|site| world::launch_site(&self.bodies, site, craft.root_height, self.world.ut));
        let Some(mut kinematics) = kinematics else {
            return Outcome::new(cp::Status::Unavailable, "the catalogue has no launch site");
        };
        // A craft stands on the site as it stood in the editor: a root part
        // that was turned there is turned here.
        if let Some(root) = craft.parts.first() {
            kinematics.rotation = world::turned_by_rest_rotation(kinematics.rotation, &root.placement);
        }
        // What the world is reverted to has its ground.
        self.change_ground(true);
        let prelaunch = save::encode(&self.world);
        let id = match self.world.launch_craft(&self.catalog, &craft, kinematics) {
            Ok(id) => id,
            Err(e) => return e.into(),
        };
        if let Err(e) = self.world.seat_crew(id, crew) {
            let _ = self.world.remove_vessel(id);
            return e.into();
        }
        self.in_game = true;
        self.prelaunch_snapshot = Some(prelaunch);
        self.prelaunch_history = self.history.clone();
        self.world.active_vessel = id;
        self.world.scene = Scene::Flight;
        self.launch_snapshot = Some(save::encode(&self.world));
        self.launch_terrain.clear();
        self.pending.upserted.insert(id);
        self.pending.session = true;
        self.reset_bubble();
        self.send_desired_world(false);
        self.save_persistent();
        Outcome { vessel: id, ..Outcome::ok() }
    }

    // ---- Launching a mission (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md §4-§6) ----

    /// A craft file, read and decoded. `Err` says why, naming the file.
    fn read_craft_file(&self, name: &str) -> Result<nova_proto::save::CraftFile, String> {
        use prost::Message;
        let stem = craft::file_stem(name)?;
        let path = self.craft_dir().join(format!("{stem}.nvc"));
        match std::fs::read(&path) {
            Ok(bytes) => nova_proto::save::CraftFile::decode(bytes.as_slice()).map_err(|e| format!("The craft file {name} cannot be read: {e}")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("No craft file named {name}")),
            Err(e) => Err(format!("The craft file {name} cannot be read: {e}")),
        }
    }

    /// The craft a craft file holds, as it would be launched. Its parts get
    /// ids of their own: the world's are not spent on a look.
    fn file_craft(&self, name: &str, file: &nova_proto::save::CraftFile) -> Result<catalog::CraftDef, String> {
        let mut next: PartId = 0;
        let doc = CraftDoc::from_file(&self.catalog, file, || {
            next = next.saturating_add(1);
            next
        })
        .map_err(|why| format!("The craft file {name} cannot be read: {why}"))?;
        doc.to_craft(&self.catalog).map_err(|why| format!("{name} cannot be launched: {why}"))
    }

    /// Whose last payloads a launcher is offered: its file's, or the
    /// document's, by name.
    fn launcher_key(&self, launcher: &str) -> String {
        let name = if launcher.is_empty() { self.world.editor.as_ref().map_or("", |d| d.name.as_str()) } else { launcher };
        // The file a name means: spellings of the same file share a key.
        craft::file_stem(name).unwrap_or_else(|_| name.to_string())
    }

    /// The mission a draft names, worked out: the launcher, each slot's
    /// contract and checks, and the craft that would go up, or the first
    /// reason it cannot.
    fn mission(&self, draft: &tp::LaunchDraft) -> Mission {
        let mut m = Mission {
            launcher_title: String::new(),
            launcher_file: None,
            slots: Vec::new(),
            default_name: String::new(),
            craft: Err(String::new()),
            seats: Vec::new(),
            crew: Ok(Vec::new()),
        };
        let launcher = if draft.launcher.is_empty() {
            match self.world.editor.as_ref() {
                None => Err("no craft is open in the editor".to_string()),
                Some(doc) => doc.to_craft(&self.catalog).map_err(|why| format!("the craft cannot be launched: {why}")),
            }
        } else {
            match self.read_craft_file(&draft.launcher) {
                Ok(file) => {
                    let craft = self.file_craft(&draft.launcher, &file);
                    m.launcher_file = Some(file);
                    craft
                }
                Err(why) => Err(why),
            }
        };
        let launcher = match launcher {
            Ok(craft) => craft,
            Err(why) => {
                m.craft = Err(why);
                return m;
            }
        };
        m.launcher_title = launcher.title.clone();

        let contracts = compose::slot_contracts(&self.catalog, &launcher);
        let mut problem: Option<String> = None;
        let mut payloads = Vec::with_capacity(contracts.len());
        // The titles of the payloads chosen, for the mission's name.
        let mut chosen: Vec<String> = Vec::new();
        for (i, contract) in contracts.iter().enumerate() {
            let name = draft.payloads.get(i).cloned().unwrap_or_default();
            let mut slot = tp::LaunchSlot {
                slot: i as u32,
                position: if contract.side { "side" } else { "top" }.to_string(),
                diameter: contract.dims.diameter,
                length: contract.dims.length,
                rating_kg: contract.dims.mass,
                craft: name.clone(),
                ..Default::default()
            };
            if name.is_empty() {
                problem.get_or_insert(format!("Payload {} has no craft", i + 1));
                m.slots.push(slot);
                continue;
            }
            match self.read_craft_file(&name).and_then(|file| self.file_craft(&name, &file)) {
                Err(why) => {
                    chosen.push(name.clone());
                    problem.get_or_insert(why);
                }
                Ok(craft) => {
                    chosen.push(craft.title.clone());
                    slot.adapter_diameter = compose::adapters(&self.catalog, &craft).1.unwrap_or(0.0);
                    match compose::check_slot_at(&self.catalog, &launcher, i, &craft) {
                        Ok(check) => {
                            slot.mass_kg = check.mass_kg;
                            slot.outside = check.outside.into_iter().map(|(part, metres)| tp::Outside { part, metres }).collect();
                            slot.interface_mismatch = check.interface.is_some();
                            slot.node_diameter = check.node_diameter.unwrap_or(0.0);
                            payloads.push(craft);
                        }
                        Err(why) => {
                            problem.get_or_insert(why);
                        }
                    }
                }
            }
            m.slots.push(slot);
        }
        m.default_name = match chosen.as_slice() {
            [one] => format!("{one} on {}", m.launcher_title),
            _ => m.launcher_title.clone(),
        };
        let name = if draft.name.trim().is_empty() { m.default_name.clone() } else { draft.name.clone() };
        m.craft = match problem {
            Some(why) => Err(why),
            None if !contracts.is_empty() => compose::compose(&self.catalog, &launcher, &payloads, &name),
            // A payload craft goes up alone, without its adapter.
            None if compose::adapters(&self.catalog, &launcher).0 > 0 => compose::solo(&self.catalog, &launcher).map(|c| catalog::CraftDef { title: name, ..c }),
            None => Ok(catalog::CraftDef { title: name, ..launcher }),
        };
        // Neither stand-in ever flies: one left in the craft that would go
        // up is the launcher's own (a payload's are refused or stripped).
        if let Ok(craft) = &m.craft {
            if let Some(part) = compose::stand_in(&self.catalog, craft) {
                m.craft = Err(format!("{} carries a {part}", m.launcher_title));
            }
        }
        // Its crew, seat by seat (CREW-14, CREW-15).
        if let Ok(craft) = &m.craft {
            let payload_titles: Vec<String> = payloads.iter().map(|p| p.title.clone()).collect();
            m.seats = crew::seat_rows(&self.catalog, craft, &payload_titles);
            m.crew = self.choose_crew(&m.seats, draft.set_crew.then_some(draft_picks(draft).as_slice()));
        }
        m
    }

    /// LAUNCH_SETUP for the draft (an empty draft if there is none): the
    /// mission worked out, and the composed vehicle's figures from the
    /// editor's burn ([`preview::craft_stages`]).
    fn launch_setup(&self) -> tp::LaunchSetup {
        let draft = self.launch_draft.clone().unwrap_or_default();
        let m = self.mission(&draft);
        // Who sits where: as chosen, or as picked where the picks are
        // refused (the refusal is the problem).
        let shown = match &m.crew {
            Ok(seated) => seated.clone(),
            Err(_) => crew::placed(&m.seats, &draft_picks(&draft)),
        };
        // The editor's preview rule, on the craft as composed and crewed as
        // shown (CREW-16): it follows the root's piece at each separation,
        // which piece "the vessel" is being a design question (issue #167).
        let aboard: Vec<(usize, u32)> = crew_places(&m.seats, &shown).into_iter().map(|(part, seat, _)| (part, seat)).collect();
        let (stages, mass, problem) = match &m.craft {
            Ok(craft) => match preview::craft_stages(&self.catalog, craft, &aboard) {
                Ok((stages, mass)) => (stages, mass, String::new()),
                // No figures; it can still be launched.
                Err(why) => {
                    log::warn!(target: "craft", "the figures of the mission {:?} cannot be worked out: {why}", craft.title);
                    (Vec::new(), 0.0, String::new())
                }
            },
            Err(why) => (Vec::new(), 0.0, why.clone()),
        };
        let problem = match &m.crew {
            Err(why) if problem.is_empty() => why.clone(),
            _ => problem,
        };
        let roster = &self.world.roster;
        let kerbal = |name: &Option<String>| name.as_ref().and_then(|n| roster.iter().find(|k| &k.name == n));
        let vehicle = m.craft.as_ref().ok().and_then(|craft| crew::authority_warning(&self.catalog, craft, &shown, &m.seats, roster));
        let seats: Vec<tp::LaunchSeat> = m
            .seats
            .iter()
            .zip(&shown)
            .enumerate()
            .map(|(i, (row, name))| {
                let mut warnings = crew::warnings(row, kerbal(name));
                if i == 0 {
                    warnings.extend(vehicle.clone());
                }
                tp::LaunchSeat {
                    slot: row.source.0,
                    part: row.source.1,
                    seat: row.seat,
                    part_title: row.part_title.clone(),
                    payload: row.payload.clone(),
                    title: row.title.clone(),
                    console: row.console.map_or("", |c| c.key()).to_string(),
                    kerbal: name.clone().unwrap_or_default(),
                    warnings,
                }
            })
            .collect();
        let available = self
            .world
            .available_crew()
            .iter()
            .map(|k| tp::RosterKerbal { name: k.name.clone(), r#trait: k.r#trait.name().to_string(), veteran: k.veteran })
            .collect();
        tp::LaunchSetup {
            draft: Some(draft),
            launcher_title: m.launcher_title,
            slots: m.slots,
            default_name: m.default_name,
            stages: stages
                .iter()
                .enumerate()
                .map(|(i, p)| tp::CraftStage { id: i as u32 + 1, parts: Vec::new(), loose_parts: 0, preview: Some(topics::stage_preview(p)) })
                .collect(),
            mass,
            launchable: problem.is_empty(),
            problem,
            seats,
            available,
        }
    }

    /// Work LAUNCH_SETUP out again, if a launch is being set up.
    fn refresh_launch_setup(&mut self) {
        if self.launch_draft.is_some() {
            self.launch_setup = Some(self.launch_setup());
            self.launch_roster = self.roster_state();
            self.pending.launch_setup = true;
        }
    }

    /// What the Launch dialog depends on of the roster: each kerbal's
    /// name, whether alive, whether available.
    fn roster_state(&self) -> Vec<(String, bool, bool)> {
        let available: BTreeSet<&str> = self.world.available_crew().iter().map(|k| k.name.as_str()).collect();
        self.world.roster.iter().map(|k| (k.name.clone(), k.fate == world::Fate::Alive, available.contains(k.name.as_str()))).collect()
    }

    fn op_set_launch_draft(&mut self, mut draft: tp::LaunchDraft) -> Outcome {
        const MAX_SLOTS: usize = 1024;
        if draft.payloads.len() > MAX_SLOTS {
            return Outcome::new(cp::Status::InvalidArgument, format!("a launch has at most {MAX_SLOTS} payloads"));
        }
        // Another launcher: each slot left empty is offered what went up in
        // it last time.
        if self.launch_draft.as_ref().is_none_or(|old| old.launcher != draft.launcher) {
            if let Some(last) = self.last_payloads.get(&self.launcher_key(&draft.launcher)) {
                if draft.payloads.len() < last.len() {
                    draft.payloads.resize(last.len(), String::new());
                }
                for (chosen, last) in draft.payloads.iter_mut().zip(last) {
                    if chosen.is_empty() {
                        chosen.clone_from(last);
                    }
                }
            }
        }
        self.keep_crew(&mut draft);
        self.launch_draft = Some(draft);
        self.refresh_launch_setup();
        Outcome::ok()
    }

    /// The player's picks carried into a new draft (CREW-14).
    /// Another launcher: the pre-fill again. Otherwise each pick of a seat
    /// the vehicle still has is kept; the seats of a payload that changed
    /// are pre-filled from the kerbals no pick has taken.
    fn keep_crew(&self, draft: &mut tp::LaunchDraft) {
        let Some(old) = self.launch_draft.as_ref() else { return };
        if old.launcher != draft.launcher {
            draft.crew.clear();
            draft.set_crew = false;
            return;
        }
        if !draft.set_crew {
            return;
        }
        let changed: BTreeSet<u32> =
            (0..old.payloads.len().max(draft.payloads.len())).filter(|&i| old.payloads.get(i) != draft.payloads.get(i)).map(|i| i as u32 + 1).collect();
        draft.crew.retain(|p| !changed.contains(&p.slot));
        let probe = tp::LaunchDraft { set_crew: false, crew: Vec::new(), ..draft.clone() };
        let m = self.mission(&probe);
        draft.crew.retain(|p| m.seats.iter().any(|r| r.source == (p.slot, p.part) && r.seat == p.seat));
        if changed.is_empty() {
            return;
        }
        let taken: BTreeSet<&str> = draft.crew.iter().map(|p| p.kerbal.as_str()).collect();
        let available: Vec<&world::Kerbal> = self.world.available_crew().into_iter().filter(|k| !taken.contains(k.name.as_str())).collect();
        let rows: Vec<crew::SeatRow> = m.seats.into_iter().filter(|r| changed.contains(&r.source.0)).collect();
        let filled = crew::prefill(&rows, &available);
        for (row, name) in rows.iter().zip(filled) {
            if let Some(kerbal) = name {
                draft.crew.push(tp::SeatPick { slot: row.source.0, part: row.source.1, seat: row.seat, kerbal });
            }
        }
    }

    /// The dialog closed: nothing is being set up, and LAUNCH_SETUP goes
    /// absent, so that no change is worked out for it.
    fn op_clear_launch_draft(&mut self) -> Outcome {
        if self.launch_draft.take().is_some() || self.launch_setup.is_some() {
            self.launch_setup = None;
            self.pending.launch_setup = true;
        }
        Outcome::ok()
    }

    fn op_launch_mission(&mut self, draft: &tp::LaunchDraft) -> Outcome {
        if let Some(why) = self.refusal() {
            return Outcome::new(cp::Status::Refused, why);
        }
        if !matches!(self.world.scene, Scene::SpaceCenter | Scene::Editor) {
            return Outcome::new(cp::Status::Unavailable, "a mission is launched from the space centre or the editor");
        }
        let mission = self.mission(draft);
        let craft = match mission.craft {
            Ok(craft) => craft,
            Err(why) => return Outcome::new(cp::Status::Refused, why),
        };
        let crew = match &mission.crew {
            Ok(seated) => crew_places(&mission.seats, seated),
            Err(why) => return Outcome::new(cp::Status::Refused, why.clone()),
        };
        let key = self.launcher_key(&draft.launcher);
        let kept = (self.world.editor.clone(), self.history.clone(), self.saved.clone(), self.world.next_part_id);
        // From the space centre the launcher's file becomes the editor's
        // document, as OpenCraft opens it: reverting to the editor opens
        // the launcher the mission came from.
        if let (Some(file), Scene::SpaceCenter) = (&mission.launcher_file, self.world.scene) {
            let mut next = self.world.next_part_id;
            let opened = CraftDoc::from_file(&self.catalog, file, || {
                let id = next;
                next = next.saturating_add(1);
                id
            });
            match opened {
                Ok(doc) => {
                    self.world.next_part_id = next;
                    self.set_saved(Some(SavedCraft::of(&doc, &draft.launcher)));
                    self.world.editor = Some(doc);
                    self.history.clear();
                    self.pending.editor = true;
                }
                Err(why) => return Outcome::new(cp::Status::Refused, format!("The craft file {} cannot be read: {why}", draft.launcher)),
            }
        }
        let outcome = self.launch_def(craft, "LaunchPad", &crew);
        if outcome.status != cp::Status::Ok {
            let (editor, history, saved, next) = kept;
            self.world.editor = editor;
            self.history = history;
            self.set_saved(saved);
            self.world.next_part_id = next;
            return outcome;
        }
        log::info!(target: "craft", "launched the mission {:?}", self.world.vessels.get(&outcome.vessel).map_or("", |v| v.name.as_str()));
        self.last_payloads.insert(key, draft.payloads.iter().take(mission.slots.len()).cloned().collect());
        self.launch_draft = None;
        self.launch_setup = None;
        self.pending.launch_setup = true;
        outcome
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
        if let Err(problems) = self.catalog.accept_install(&report, &indices) {
            let what = if self.catalog.problems().is_empty() {
                "KSP's report is not usable".to_string()
            } else {
                format!("Nova's definitions ({}) are wrong", self.catalog.origin())
            };
            return failed(self, cp::Status::Refused, &what, problems);
        }
        self.pending.catalog = true;
        let simulated: Vec<cp::SimulatedPart> = self
            .catalog
            .parts()
            .map(|p| cp::SimulatedPart {
                name: p.name.clone(),
                leg_animation: p.leg.as_ref().map(|l| l.deploy.animation.clone()).unwrap_or_default(),
                command: p.command,
                thrust_transform: p.engine.as_ref().map(|e| e.thrust_transform.clone()).unwrap_or_default(),
                solar: p.solar.as_ref().map(|s| cp::SolarModel {
                    // The old design measured a tracking panel on its
                    // pivot, a fixed one on its face (`NovaSolarModule`).
                    axis_transform: if s.tracking { crate::catalog::TRACKING_PIVOT.to_string() } else { s.sun_transform.clone() },
                    tracking: s.tracking,
                    deploy_animation: s.deploy.as_ref().map(|d| d.animation.clone()).unwrap_or_default(),
                }),
                rcs_transform: p.rcs.as_ref().map(|r| r.thruster_transform.clone()).unwrap_or_default(),
                gimbal_transform: p.engine.as_ref().and_then(|e| e.gimbal.as_ref()).map(|g| g.transform.clone()).unwrap_or_default(),
                gimbal_range_deg: p.engine.as_ref().and_then(|e| e.gimbal.as_ref()).map_or(0.0, |g| g.range_deg),
                antenna_deploy_animation: p
                    .antenna
                    .as_ref()
                    .and_then(|a| a.deploy.as_ref())
                    .map(|d| d.animation.clone())
                    .unwrap_or_default(),
                // Every simulated part's meshes (Decision 2), at both ends
                // of the animation that unfolds it where it has one.
                shape: Some(cp::ShapeRequest {
                    deploy_animation: crate::meshes::deploy_animation(p).unwrap_or_default().to_string(),
                }),
                parachute: p.parachute.as_ref().map(|c| cp::ParachuteDrawing {
                    semi_animation: c.semi_animation.clone(),
                    full_animation: c.full_animation.clone(),
                    canopy_transform: c.canopy_transform.clone(),
                    semi_deployed_fraction: c.semi_deployed_fraction,
                }),
            })
            .collect();
        let mut warnings = self.catalog.warnings().to_vec();
        let reported_bodies = bodies.len();
        // The air is Nova's, by body name.
        warnings.extend(self.take_bodies(bodies));
        // Not a refusal: the definition is left out and the game goes on.
        for warning in &warnings {
            log::warn!(target: "install", "{warning}");
        }
        log::info!(
            target: "install",
            "KSP reported {} parts with their attach nodes: {} simulated from the definitions in {} ({} stand-ins, {} not in use), {} crafts; {} bodies from KSP",
            report.parts.len(),
            simulated.len(),
            self.catalog.origin(),
            self.catalog.parts().filter(|p| p.stand_in).count(),
            self.catalog.not_in_use(),
            self.catalog.crafts().count(),
            reported_bodies
        );
        self.install_failure = None;
        // Snapshots to revert to were built on the old bodies.
        self.launch_snapshot = None;
        self.prelaunch_snapshot = None;
        Outcome {
            install: Some(cp::InstallCheck { parts: simulated, warnings, problems: vec![] }),
            ..Outcome::ok()
        }
    }

    /// What KSP's models say of the parts the server named in its answer
    /// to the install report, taken by the catalogue
    /// ([`Catalog::take_geometry`], which says what is taken and what
    /// refused). Parts of the world and of the editor's document take the
    /// new definitions up at once, and the meshes the catalogue could not
    /// take from the report are asked of KSP with `SendMeshes`.
    fn op_report_part_geometry(&mut self, report: &cp::ReportPartGeometry) -> Outcome {
        let taken = match self.catalog.take_geometry(report) {
            Ok(taken) => taken,
            Err(why) => return Outcome::new(cp::Status::InvalidArgument, why),
        };
        if !report.meshes.is_empty() {
            self.physics.forget_shapes();
            // A shape changes nothing the resources simulate.
            self.redefine(&taken.changed, false);
        }
        if !report.parts.is_empty() {
            // Parts hold their definition: the deployable ones and those
            // whose actuators KSP described take the new one.
            let mut redefined: BTreeSet<String> = self
                .catalog
                .parts()
                .filter(|d| d.measured_unfolding())
                .map(|d| d.name.clone())
                .collect();
            redefined.extend(taken.actuated);
            redefined.extend(taken.legs);
            self.redefine(&redefined, true);
            self.comms.invalidate();
        }
        // A report of meshes only describes no part's geometry: said only
        // for one that does.
        if !report.parts.is_empty() {
            log::info!(target: "install", "KSP described {} deployable part(s) of {}", taken.deployable, report.parts.len());
        }
        if !report.meshes.is_empty() {
            log::info!(
                target: "install",
                "KSP described the meshes of {} part state(s): {} taken, {} mesh(es) asked for",
                report.meshes.len(),
                taken.shapes,
                taken.wanted.len()
            );
        }
        if !taken.wanted.is_empty() {
            self.send_control(cp::server_to_client::Kind::SendMeshes(cp::SendMeshes { wanted: taken.wanted }));
        }
        Outcome::ok()
    }

    /// Give every part named in `names`, in the world and in the editor's
    /// document, its definition as the catalogue now has it. `dirty`: the
    /// vessels holding one rebuild their resource problem. The document's
    /// previews are worked out again (AERO-15: the editor sees what flight
    /// does). The snapshots a revert goes back to (`launch_snapshot`,
    /// `prelaunch_snapshot`) need nothing: they are saves, which name parts
    /// and take their definitions from the catalogue as it is when they are
    /// restored (`save::decode_with`).
    fn redefine(&mut self, names: &BTreeSet<String>, dirty: bool) {
        if names.is_empty() {
            return;
        }
        let catalog = &self.catalog;
        let mut reshaped = Vec::new();
        for v in self.world.vessels.values_mut() {
            for p in v.parts.iter_mut().filter(|p| names.contains(&p.name)) {
                p.def = catalog.part(&p.name).cloned();
                v.dirty |= dirty;
            }
            if v.parts.iter().any(|p| names.contains(&p.name)) {
                reshaped.push(v.id);
            }
        }
        // A definition's shape may have changed with no change of key: the
        // model is built again.
        self.aero.forget(reshaped.into_iter());
        let mut document = false;
        if let Some(doc) = self.world.editor.as_mut() {
            for p in doc.parts.iter_mut().filter(|p| names.contains(&p.name)) {
                p.def = catalog.part(&p.name).cloned();
                document = true;
            }
        }
        if document {
            self.preview = None;
            self.pending.editor = true;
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
        self.pending.staging.insert(id);
        let mut decouplers = Vec::new();
        let mut armed = Vec::new();
        for part_id in stage.parts {
            let Some(part) = v.part_mut(part_id) else { continue };
            part.fired = true;
            // A parachute is armed by its stage (AERO-16).
            if part.chute == Some(world::ChuteState::Stowed) {
                part.chute = Some(world::ChuteState::Armed);
                armed.push(part_id);
            }
            if part.is_decoupler() {
                decouplers.push(part_id);
            }
            if part.def().is_some_and(|d| d.engine.is_some()) && !part.ignited {
                part.ignited = true;
                v.dirty = true;
            }
        }
        if !armed.is_empty() {
            self.out_parts.entry(id).or_default().extend(armed);
        }
        // Each releases at its explosive node (STAGE-10): the joint there
        // may be a child's, and then the decoupler stays. Worked out
        // before anything is cut, as the stage found the vessel.
        let cuts = self.world.vessels.get(&id).map(|v| v.decoupler_cuts()).unwrap_or_default();
        for decoupler in decouplers {
            let impulse = self
                .world
                .find_part(decoupler)
                .and_then(|v| self.world.vessels.get(&v))
                .and_then(|v| v.part(decoupler))
                .and_then(|p| p.def())
                .and_then(|d| d.decoupler.as_ref())
                .map_or(0.0, |d| d.ejection_impulse);
            match cuts.get(&decoupler) {
                Some(part) => self.separate_at(*part, impulse, cp::SeparationReason::Staged),
                None => log::info!(target: "control", "decoupler {decoupler} has nothing attached where it releases: nothing separates"),
            }
        }
        Outcome::ok()
    }

    /// Separate the vessel holding `part` at the joint between `part` and
    /// its parent: a decoupler staged (undocking and action groups later
    /// come through here too), or a joint physics broke (VES-1, AERO-17).
    /// The world and its physics are split before anything is sent, and
    /// the directive carries the result (design §5.5).
    fn separate_at(&mut self, part: PartId, impulse: f64, reason: cp::SeparationReason) {
        // An earlier separation in the same stage or step may have moved it.
        let Some(vessel) = self.world.find_part(part) else { return };
        let Some(v) = self.world.vessels.get(&vessel) else { return };
        if v.root() == part {
            log::info!(target: "control", "part {part} is the root of vessel {vessel}: nothing to separate it from");
            return;
        }
        let before = v.part_ids();
        let new = match self.world.separate(vessel, part) {
            Ok(new) => new,
            Err(e) => {
                log::error!(target: "control", "could not separate vessel {vessel} at part {part}: {e}");
                return;
            }
        };
        let broke = reason == cp::SeparationReason::Broke;
        self.physics.split(&mut self.world, vessel, &[new], if broke { 0.0 } else { impulse });
        let result = self.after_split(vessel, &before, &[new], broke);
        self.last_separation = self.last_separation.wrapping_add(1).max(1);
        let id = self.last_separation;
        log::info!(target: "control", "separation {id} ({reason:?}): vessel {vessel} at part {part}; the piece is vessel {new}");
        self.trace(Subsystem::Structure, Some(vessel), "separate", || {
            serde_json::json!({
                "reason": if broke { "broke" } else { "staged" },
                "part": part,
                "impulse": impulse,
                "new_vessel": new,
                "pieces": pieces_json(&result),
            })
        });
        self.models_now(&[vessel, new]);
        if self.control.is_some() && self.world.scene == Scene::Flight {
            let impulse = if broke { 0.0 } else { impulse };
            self.send_control(cp::server_to_client::Kind::Separate(cp::Separate { id, vessel, part, impulse, result, reason: reason as i32 }));
        }
    }

    /// Physics destroyed `parts` of `vessel` (VES-1): the world and its
    /// physics lose them, their kerbals die, what hung from them is a
    /// vessel of its own, and the client is told the result
    /// (`DestroyParts`). The active vessel ending, the server chooses the
    /// next.
    fn destroy_parts(&mut self, vessel: VesselId, parts: &[PartId], why: &'static str) {
        let Some(v) = self.world.vessels.get(&vessel) else { return };
        let before = v.part_ids();
        let names: Vec<String> = parts.iter().filter_map(|p| v.part(*p)).map(|p| p.def().map_or(p.name.clone(), |d| d.title.clone())).collect();
        let was_active = self.world.active_vessel == vessel;
        let broke = match self.world.destroy_parts(vessel, parts) {
            Ok(b) => b,
            Err(e) => {
                log::error!(target: "physics", "could not destroy parts {parts:?} of vessel {vessel}: {e}");
                return;
            }
        };
        log::info!(target: "physics", "vessel {vessel}: {} destroyed; {} piece(s) came off{}", names.join(", "), broke.new.len(), if broke.survives { "" } else { "; the vessel has ended" });
        self.physics.split(&mut self.world, vessel, &broke.new, 0.0);
        let result = self.after_split(vessel, &before, &broke.new, true);
        self.trace(Subsystem::Structure, Some(vessel), "destroy", || {
            serde_json::json!({
                "why": why,
                "parts": parts,
                "names": names,
                "survives": broke.survives,
                "pieces": pieces_json(&result),
            })
        });
        if !broke.survives {
            self.physics.forget(vessel);
            self.forget_vessel(vessel, tp::AbsentReason::Destroyed, 0);
        }
        self.pending.session = true;
        let mut of: Vec<VesselId> = broke.new.clone();
        if broke.survives {
            of.insert(0, vessel);
        }
        self.models_now(&of);
        if self.control.is_some() && self.world.scene == Scene::Flight {
            self.last_separation = self.last_separation.wrapping_add(1).max(1);
            let id = self.last_separation;
            self.send_control(cp::server_to_client::Kind::DestroyParts(cp::DestroyParts { id, vessel, parts: parts.to_vec(), result }));
        }
        if was_active && !broke.survives {
            // With nothing left to fly the flight ends, once all that was
            // destroyed with it is carried out: the caller's to finish.
            self.choose_active_after(vessel, "was destroyed");
        }
    }

    /// The aerodynamic models of `vessels` (the pieces of a split), built
    /// at once whatever the interval (aero Decision 11; what has been built
    /// before is kept), so that each flies on its own shape from the step
    /// after the split.
    fn models_now(&mut self, vessels: &[VesselId]) {
        self.build_models(vessels, "split");
    }

    /// What the step just taken broke, destroyed or tore off, carried out
    /// (design §5.5): parts destroyed first (a joint of a destroyed part
    /// has nothing left to break), then broken joints, then each parachute
    /// out in air too fast for its canopy (AERO-17).
    fn carry_out_breakage(&mut self, stepped: &crate::physics::Stepped) {
        for (vessel, parts) in &stepped.crashed {
            self.destroy_parts(*vessel, parts, "crashed");
        }
        for (_, parts) in &stepped.broken {
            for part in parts {
                self.separate_at(*part, 0.0, cp::SeparationReason::Broke);
            }
        }
        for part in self.overloaded_chutes() {
            log::info!(target: "physics", "parachute {part} is out in air too fast for its canopy: it breaks off (AERO-17)");
            self.separate_at(part, 0.0, cp::SeparationReason::Broke);
        }
        // Only now: what other wreckage lost in the same step is in pieces
        // too, which go on rails with the rest.
        if self.end_flight.is_some() {
            self.destroy_moving_wreckage();
        }
        self.finish_flight();
    }

    /// A crash ends the flight (VES-4): of the wreckage on the ground (or water),
    /// which rails would hold still from here on, what moves over it faster
    /// than its crash tolerance is destroyed. Each part is judged by its own
    /// motion, which a piece left of the vessel keeps, so once is enough.
    fn destroy_moving_wreckage(&mut self) {
        let mut moving: Vec<(VesselId, Vec<PartId>)> = Vec::new();
        for v in self.world.vessels.values() {
            if v.on_rails() || !v.landed() || v.controllable(&self.world.roster) {
                continue;
            }
            let Some(b) = trajectory::body(&self.bodies, v.kinematics.body) else { continue };
            let spin = nova_physics::V3::new(0.0, 0.0, world::spin(b));
            let too_fast = |p: &&world::Part| {
                let k = world::separated_kinematics(v, p.id).unwrap_or(v.kinematics);
                let over_ground = nova_physics::V3::from_array(k.velocity) - spin.cross(nova_physics::V3::from_array(k.position));
                p.def().is_some_and(|d| over_ground.length() > d.structure.crash_tolerance_m_s)
            };
            let parts: Vec<PartId> = v.parts.iter().filter(too_fast).map(|p| p.id).collect();
            if !parts.is_empty() {
                moving.push((v.id, parts));
            }
        }
        for (vessel, parts) in moving {
            self.destroy_parts(vessel, &parts, "moving as the flight ended");
        }
    }

    /// Each parachute out (semi- or fully deployed) on a vessel the
    /// physics holds, in dynamic pressure above its canopy's
    /// `max_deploy_q_pa` (AERO-17), that is not its vessel's root. The
    /// pressure is the vessel's centre of mass's, not each canopy's own
    /// flow: on a vessel that turns fast the two differ by its rate times
    /// the canopy's distance from the centre of mass.
    fn overloaded_chutes(&self) -> Vec<PartId> {
        let mut out = Vec::new();
        for v in self.world.vessels.values() {
            let open = |p: &world::Part| matches!(p.chute, Some(world::ChuteState::Semi { .. } | world::ChuteState::Full { .. }));
            if !v.parts.iter().skip(1).any(open) {
                continue;
            }
            let Some(q) = self.physics.dynamic_pressure(v.id, &self.bodies) else { continue };
            for p in v.parts.iter().skip(1).filter(|p| open(p)) {
                let limit = p.def().and_then(|d| d.parachute.as_ref()).and_then(|c| c.max_deploy_q_pa);
                if limit.is_some_and(|l| q > l) {
                    out.push(p.id);
                }
            }
        }
        out
    }

    /// DEVELOPMENT AND TESTS ONLY (proto/nova_control.proto,
    /// DevOverloadJoint): a joint made weak enough to break.
    fn op_dev_overload_joint(&mut self, o: &cp::DevOverloadJoint) -> Outcome {
        if !(self.cfg.dev || self.cfg.dev_commands) {
            return Outcome::new(cp::Status::Refused, "development commands are off: start nova-server with --dev-commands");
        }
        if !(o.factor.is_finite() && o.factor > 0.0) {
            return Outcome::new(cp::Status::InvalidArgument, "the factor must be a number above 0");
        }
        if !self.physics.overload_joint(o.vessel, o.part, o.factor) {
            return Outcome::new(cp::Status::InvalidArgument, format!("vessel {} is not in the server's physics, or part {} has no joint in it", o.vessel, o.part));
        }
        log::info!(target: "physics", "development: vessel {}'s joint above part {} scaled to {} of its strength", o.vessel, o.part, o.factor);
        Outcome { vessel: o.vessel, ..Outcome::ok() }
    }

    /// A vessel put where a test wants it (development and tests,
    /// DevSetMotion): its body made again from that state.
    fn op_dev_set_motion(&mut self, m: &cp::DevSetMotion) -> Outcome {
        if !(self.cfg.dev || self.cfg.dev_commands) {
            return Outcome::new(cp::Status::Refused, "development commands are off: start nova-server with --dev-commands");
        }
        let v = |v: &Option<cp::Vec3d>| v.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z]);
        let (position, velocity, angular_velocity) = (v(&m.position), v(&m.velocity), v(&m.angular_velocity));
        let r = m.rotation.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |q| [q.x, q.y, q.z, q.w]);
        let n = (r.iter().map(|x| x * x).sum::<f64>()).sqrt();
        if !(position.iter().chain(&velocity).chain(&angular_velocity).chain(&r).all(|x| x.is_finite()) && n > 0.0) {
            return Outcome::new(cp::Status::InvalidArgument, "every number must be one, and the rotation not zero");
        }
        let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if length(position) > DEV_MAX_POSITION_M || length(velocity) > DEV_MAX_VELOCITY_M_S || length(angular_velocity) > DEV_MAX_SPIN_RAD_S {
            return Outcome::new(
                cp::Status::InvalidArgument,
                format!("a position within {DEV_MAX_POSITION_M:e} m, a velocity within {DEV_MAX_VELOCITY_M_S:e} m/s and a spin within {DEV_MAX_SPIN_RAD_S:e} rad/s"),
            );
        }
        if self.world.scene != Scene::Flight || !self.bubble.contains(&m.vessel) {
            return Outcome::new(cp::Status::UnknownTarget, format!("vessel {} is not materialised in flight", m.vessel));
        }
        let Some(vessel) = self.world.vessels.get_mut(&m.vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("there is no vessel {}", m.vessel));
        };
        vessel.kinematics.position = position;
        vessel.kinematics.velocity = velocity;
        if !m.translation_only {
            vessel.kinematics.rotation = r.map(|x| x / n);
            vessel.kinematics.angular_velocity = angular_velocity;
        }
        vessel.kinematics.situation = world::Situation::Flying;
        // Its trajectory, if it had one, is not where it is now.
        vessel.off_rails();
        vessel.dirty = true;
        self.physics.forget(m.vessel);
        self.physics.ready_caves(&self.world, &self.bodies, self.sims.pool(), true);
        self.osculating.remove(&m.vessel);
        self.pending.orbit.insert(m.vessel);
        log::info!(target: "physics", "development: vessel {} put at {position:?}", m.vessel);
        Outcome { vessel: m.vessel, ..Outcome::ok() }
    }

    // ---- The ground (architecture §5.10, D33) -------------------------------

    fn ground_refused(r: crate::ground::Refusal) -> Outcome {
        match r {
            crate::ground::Refusal::Unknown(why) => Outcome::new(cp::Status::UnknownTarget, why),
            crate::ground::Refusal::Invalid(why) => Outcome::new(cp::Status::InvalidArgument, why),
            crate::ground::Refusal::Superseded(why) => Outcome::new(cp::Status::Superseded, why),
        }
    }

    fn op_terrain_quads(&mut self, t: &cp::TerrainQuads) -> Outcome {
        let quads: Vec<crate::ground::QuadIn> = t
            .quads
            .iter()
            .map(|q| crate::ground::QuadIn {
                key: q.key.as_ref().map(|k| crate::ground::QuadKey { face: k.face, level: k.level, x: k.x, y: k.y }),
                vertices: q.vertices.iter().map(|v| [v.x, v.y, v.z]).collect(),
                triangles: q.triangles.clone(),
            })
            .collect();
        match self.physics.terrain_quads(&mut self.world, &self.bodies, t.request_id, t.body, &quads) {
            Ok(()) => Outcome::ok(),
            Err(r) => Core::ground_refused(r),
        }
    }

    /// The client has a site's scenery (`OfferScenery`): asked for unless
    /// it is what the server holds.
    fn op_offer_scenery(&mut self, o: &cp::OfferScenery) -> Outcome {
        if self.catalog.site(&o.site).is_none_or(|site| site.name != o.site) {
            return Outcome::new(cp::Status::UnknownTarget, format!("there is no launch site {:?}", o.site));
        }
        if !crate::scenery_cache::is_name(&o.name) {
            return Outcome::new(cp::Status::InvalidArgument, format!("scenery named by {} bytes", o.name.len()));
        }
        if self.scenery.get(&o.site).is_none_or(|r| r.name != o.name) {
            log::info!(target: "ground", "the scenery of {} is asked for", o.site);
            self.send_control(cp::server_to_client::Kind::SceneryWanted(cp::SceneryWanted { site: o.site.clone(), name: o.name.clone() }));
        }
        Outcome::ok()
    }

    fn op_scenery(&mut self, s: &cp::Scenery) -> Outcome {
        let Some(site) = self.catalog.site(&s.site).filter(|site| site.name == s.site).cloned() else {
            return Outcome::new(cp::Status::UnknownTarget, format!("there is no launch site {:?}", s.site));
        };
        if !crate::scenery_cache::is_name(&s.name) {
            return Outcome::new(cp::Status::InvalidArgument, format!("scenery named by {} bytes", s.name.len()));
        }
        let vertices: Vec<[f64; 3]> = s.vertices.iter().map(|v| [v.x, v.y, v.z]).collect();
        match self.physics.scenery(&site, &vertices, &s.triangles) {
            Ok(()) => {
                self.settle_at(&site);
                let record = crate::scenery_cache::SceneryRecord { site: site.name.clone(), body: site.body, facilities: s.facilities.clone(), vertices, triangles: s.triangles.clone(), name: s.name.clone() };
                if self.scenery.get(&site.name) != Some(&record) {
                    self.scenery.insert(site.name.clone(), record.clone());
                    self.out.scenery.push(record);
                }
                Outcome::ok()
            }
            Err(r) => Core::ground_refused(r),
        }
    }

    /// A launch site's scenery from the cache, as a new server starts
    /// (`crate::scenery_cache::load_into`; architecture §5.10): taken as
    /// KSP's would be, before any vessel is in the physics. The site is
    /// named by the cache, with its body: KSP may not have reported its
    /// sites yet. The name of the site on success.
    pub fn restore_scenery(&mut self, r: crate::scenery_cache::SceneryRecord) -> Result<String, String> {
        let site = crate::catalog::LaunchSite { name: r.site.clone(), body: r.body, latitude: 0.0, longitude: 0.0, altitude: 0.0 };
        match self.physics.scenery(&site, &r.vertices, &r.triangles) {
            Ok(()) => {
                let name = r.site.clone();
                self.scenery.insert(name.clone(), r);
                Ok(name)
            }
            Err(e) => Err(format!("{}: {e:?}", r.site)),
        }
    }

    /// The data directory the server keeps saves, crafts and caches in.
    pub fn data_dir(&self) -> &std::path::Path {
        &self.cfg.data_dir
    }

    /// A site's scenery replaced what stood for it (the stand-in pad, or
    /// older scenery): every vessel off rails within its reach is settled
    /// on it by the rule of architecture §5.10
    /// ([`crate::physics::Physics::scenery_came`]). A launch still standing
    /// as it was launched is stood on it again, not let fall onto it or
    /// pushed out of it; anything changed since (staged, broken, moved)
    /// keeps its place, and is lifted only out of scenery it is in,
    /// together with what it stands on or in and what stands on it.
    fn settle_at(&mut self, site: &crate::catalog::LaunchSite) {
        let Some(b) = crate::trajectory::body(&self.bodies, site.body) else { return };
        let (lat, lon) = (site.latitude, site.longitude);
        let site_up = nova_physics::V3::new(lat.cos() * lon.cos(), lat.cos() * lon.sin(), lat.sin());
        let back = nova_physics::Q::from_rotation_z(world::meridian(b, self.world.ut)).inverse();
        let near: Vec<VesselId> = self
            .world
            .vessels
            .values()
            .filter(|v| v.kinematics.body == site.body && !v.on_rails())
            .filter(|v| (back * nova_physics::V3::from_array(v.kinematics.position)).normalize_or_zero().angle_between(site_up) * b.radius < SCENERY_REACH_M)
            .map(|v| v.id)
            .collect();
        self.physics.scenery_came(&mut self.world, &self.bodies, &near);
    }

    /// KSP found `vessel` deep below its ground (architecture §5.10): it is
    /// destroyed whole, as a high-speed penetration, its crew with it.
    fn op_below_terrain(&mut self, vessel: VesselId) -> Outcome {
        let Some(v) = self.world.vessels.get(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, "there is no such vessel");
        };
        // Only what the server's physics moves can have gone through the
        // ground: a vessel on rails, or held for its ground, is where the
        // server put it.
        if self.physics.terrain(v.kinematics.body).is_some() {
            // The server's own ground: KSP's is not the one to judge by.
            return Outcome::ok();
        }
        if !self.physics.holds(vessel) {
            return Outcome::new(cp::Status::Refused, format!("{} is not in the server's physics", v.name));
        }
        let parts = v.part_ids();
        log::warn!(target: "physics", "vessel {vessel} ({}) is below its ground: destroyed", v.name);
        self.destroy_parts(vessel, &parts, "below the ground");
        self.finish_flight();
        Outcome::ok()
    }

    // ---- Debug channel (proto/nova_debug.proto; development only) ----------

    fn debug_send(&mut self, conn: ConnId, id: u32, kind: dp::debug_response::Kind) {
        self.out.debug.push((conn, dp::DebugResponse { id, kind: Some(kind) }));
    }

    fn debug_error(&mut self, conn: ConnId, id: u32, message: impl Into<String>) {
        self.debug_send(conn, id, dp::debug_response::Kind::Error(message.into()));
    }

    fn debug_reject(&mut self, conn: ConnId, id: u32, message: String) {
        log::warn!(target: "debug", "rejecting debug connection {conn}: {message}");
        self.debug_send(conn, id, dp::debug_response::Kind::Reject(dp::Reject { message }));
        self.debug_conns.remove(&conn);
        self.out.close_debug.push(conn);
    }

    fn on_debug(&mut self, conn: ConnId, req: dp::DebugRequest) {
        use dp::debug_request::Kind;
        let Some(welcomed) = self.debug_conns.get(&conn).map(|c| c.welcomed) else { return };
        let id = req.id;
        let Some(kind) = req.kind else {
            if !welcomed {
                return self.debug_reject(conn, id, "the first request must be Hello".into());
            }
            return self.debug_error(conn, id, "a request with nothing in it");
        };
        if let Kind::Hello(hello) = kind {
            if welcomed {
                return self.debug_error(conn, id, "this connection has already said Hello");
            }
            if !(self.cfg.dev || self.cfg.dev_commands) {
                return self.debug_reject(conn, id, "development commands are off".into());
            }
            if hello.protocol != dp::PROTOCOL {
                let message = format!("nova-server speaks debug protocol {}, this peer speaks {}", dp::PROTOCOL, hello.protocol);
                return self.debug_reject(conn, id, message);
            }
            if !(self.cfg.dev && hello.token.is_empty()) && hello.token != self.cfg.token {
                return self.debug_reject(conn, id, "wrong token".into());
            }
            let client: String = hello.client.chars().take(200).collect();
            log::info!(target: "debug", "debug peer {conn} connected: {client:?}");
            if let Some(c) = self.debug_conns.get_mut(&conn) {
                c.welcomed = true;
                c.client = client;
            }
            let welcome = dp::Welcome { protocol: dp::PROTOCOL, build: self.cfg.build.clone(), instance: self.cfg.instance.clone() };
            return self.debug_send(conn, id, dp::debug_response::Kind::Welcome(welcome));
        }
        if !welcomed {
            return self.debug_reject(conn, id, "the first request must be Hello".into());
        }
        match kind {
            Kind::Hello(_) => {}
            Kind::Status(_) => {
                let reply = self.debug_status();
                self.debug_send(conn, id, dp::debug_response::Kind::Status(reply));
            }
            Kind::Inspect(i) => match self.inspect(&i.root, i.id) {
                Ok(text) => self.debug_send(conn, id, dp::debug_response::Kind::Text(text)),
                Err(why) => self.debug_error(conn, id, why),
            },
            Kind::Control(cmd) => {
                use cp::command::Op;
                // KSP's reports of its own state are KSP's to make.
                let ksp_only = match &cmd.op {
                    Some(Op::ReportInstall(_)) => Some("ReportInstall"),
                    Some(Op::ReportPartGeometry(_)) => Some("ReportPartGeometry"),
                    Some(Op::StructureChanged(_)) => Some("StructureChanged"),
                    _ => None,
                };
                match ksp_only {
                    Some(what) => self.debug_error(conn, id, format!("{what} is KSP's report of its own state; only KSP sends it")),
                    None => self.control_command(Origin::Debug(conn, id), cmd.op),
                }
            }
            // Relayed to KSP by the network layer, which answers them; one
            // that reaches the core has no KSP to go to.
            Kind::Eval(_) | Kind::Screenshot(_) => self.debug_error(conn, id, "this server has no relay to KSP"),
            Kind::Advance(a) => {
                let outcome = self.debug_advance(a.seconds);
                self.debug_clock_answer(conn, id, outcome);
            }
            Kind::Run(r) => {
                let outcome = self.debug_run(r.rate);
                self.debug_clock_answer(conn, id, outcome);
            }
            Kind::Stop(_) => {
                if self.run.is_some() {
                    self.run = None;
                    self.hold_clock();
                    log::info!(target: "debug", "the debug channel's clock stopped at UT {:.3}", self.world.ut);
                }
                self.debug_clock_answer(conn, id, Ok(()));
            }
            Kind::AeroModelOf(of) => {
                match (self.world.vessels.get(&of.vessel), self.aero.get(of.vessel)) {
                    (Some(v), Some((model, serial))) => {
                        let model = crate::aero::model_to_proto(v, serial, model);
                        self.debug_send(conn, id, dp::debug_response::Kind::AeroModel(model));
                    }
                    (None, _) => self.debug_error(conn, id, format!("no vessel {}", of.vessel)),
                    (Some(v), None) => self.debug_error(conn, id, format!("no aerodynamic model for {} (vessel {})", v.name, of.vessel)),
                }
            }
        }
    }

    fn debug_clock_answer(&mut self, conn: ConnId, id: u32, outcome: Result<(), String>) {
        match outcome {
            Ok(()) => {
                let clock = self.clock_reply();
                self.debug_send(conn, id, dp::debug_response::Kind::Clock(clock));
            }
            Err(why) => self.debug_error(conn, id, why),
        }
    }

    fn clock_reply(&self) -> dp::ClockReply {
        let c = self.clock_frame();
        dp::ClockReply {
            ut: self.world.ut,
            rate: c.rate,
            paused: c.paused,
            simulated_through_ut: self.sims.simulated_through().map_or(self.world.ut, |t| t.min(self.world.ut)),
            running: self.run.is_some(),
        }
    }

    /// What the debug channel's `Status` answers, from the core's side (a
    /// replay's debug loop answers it from this too).
    pub fn debug_status(&self) -> dp::StatusReply {
        dp::StatusReply {
            announcement: self.announcement.clone(),
            ksp_attached: self.control.is_some(),
            ksp_client: self.control_client.clone(),
            scene: format!("{:?}", self.world.scene),
            active_vessel: self.world.active_vessel,
            vessels: self.world.vessels.len() as u32,
            clock: Some(self.clock_reply()),
            topic_connections: self.topic_conns.values().filter(|c| c.welcomed).count() as u32,
            debug_connections: self.debug_conns.values().filter(|c| c.welcomed).count() as u32,
            journal: self.journal_file.clone(),
            off_record: false,
        }
    }

    /// The debug channel's clock is for a server with no KSP: with one
    /// attached the clock runs for it, and warp and pause are its commands.
    fn debug_clock_refusal(&self) -> Option<String> {
        self.control.is_some().then(|| "a KSP is attached: the clock runs for it (SetWarp, SetPaused)".to_string())
    }

    fn debug_advance(&mut self, seconds: f64) -> Result<(), String> {
        if let Some(why) = self.debug_clock_refusal() {
            return Err(why);
        }
        if !(0.0..=MAX_DEBUG_ADVANCE).contains(&seconds) {
            return Err(format!("cannot advance by {seconds} s: give 0 to {MAX_DEBUG_ADVANCE} s"));
        }
        // At once, as one tick of rails warp would: with no KSP every
        // vessel is on rails.
        let to = (self.world.ut + seconds).min(MAX_UT);
        self.advance_without_ksp(to);
        // A running clock carries on from here.
        self.hold_clock();
        Ok(())
    }

    fn debug_run(&mut self, rate: f64) -> Result<(), String> {
        if let Some(why) = self.debug_clock_refusal() {
            return Err(why);
        }
        if !(rate.is_finite() && (MIN_WARP..=MAX_DEBUG_RATE).contains(&rate)) {
            return Err(format!("cannot run at {rate}x: give a rate from {MIN_WARP} to {MAX_DEBUG_RATE}"));
        }
        self.run = Some(rate);
        self.clock.nominal = rate;
        self.clock.paused = false;
        self.update_warp();
        self.hold_clock();
        log::info!(target: "debug", "the debug channel runs the clock at {rate}x from UT {:.3}", self.world.ut);
        Ok(())
    }

    /// One tick of the clock (architecture §6, D30): one step of 0.02 s,
    /// or above physics warp the step times the rate with every vessel on
    /// rails. Nothing moves while the clock holds; outside a game (the
    /// main menu) the tick is counted and UT stays.
    fn on_tick(&mut self) {
        if !self.clock_runs() {
            return;
        }
        self.clock.tick += 1;
        self.change_ground(false);
        self.follow_active();
        self.take_sample();
        if self.world.scene == Scene::MainMenu {
            self.clock.anchor_ut = self.world.ut;
            self.clock.anchor_tick = self.clock.tick;
            self.send_snapshot();
            return;
        }
        self.physics.ready_caves(&self.world, &self.bodies, self.sims.pool(), false);
        let rails = self.clock.rate > MAX_PHYSICS_WARP;
        let step = if rails { TICK_STEP * self.clock.rate } else { TICK_STEP };
        let mut to = self.clock.anchor_ut + self.clock.tick.wrapping_sub(self.clock.anchor_tick) as f64 * step;
        if !(to > self.world.ut) {
            // The world was moved without the clock (it cannot go back).
            self.clock.anchor_ut = self.world.ut;
            self.clock.anchor_tick = self.clock.tick.wrapping_sub(1);
            to = self.world.ut + step;
        }
        let to = to.min(MAX_UT);
        if rails || self.control.is_none() {
            // Out of the physics, nothing waits for its ground.
            self.hold_for_ground(&BTreeSet::new());
            // No joint carries a load off the physics.
            self.gauges_now.clear();
            self.advance_without_ksp(to);
        } else {
            self.physics_tick(to);
        }
        if self.world.ut == to {
            self.world.clock_anchor = (self.clock.anchor_ut, self.clock.tick.wrapping_sub(self.clock.anchor_tick));
        }
        // A flight the tick ended (nothing left to fly) goes to the
        // tracking station.
        self.finish_flight();
        self.update_warp();
        // The UI extrapolates the clock at its rate from where it was last
        // told; a game that runs slower (or faster) than that is told again.
        // A clock the client steps it does not extrapolate: it is told where
        // each step leaves it, since any of them may be the last for a while.
        let stepped = self.clock_stepped();
        let c = &mut self.clock;
        let predicted = c.ut + c.rate * (self.now - c.time);
        if stepped || (predicted - self.world.ut).abs() > CLOCK_TOLERANCE * c.rate.max(1.0) {
            c.ut = self.world.ut;
            c.time = self.now;
            self.pending.clock = true;
        }
        self.send_snapshot();
    }

    /// The tick's snapshot for the real-time channel (architecture §5.1):
    /// the clock, every materialised vessel's motion, and the flown
    /// vessel's response model.
    fn send_snapshot(&mut self) {
        if self.control.is_none() || self.session_key.is_none() {
            return;
        }
        let ut = self.world.ut;
        let mut vessels = Vec::new();
        let mut velocities = BTreeMap::new();
        if self.world.scene == Scene::Flight {
            for id in &self.bubble {
                let Some(v) = self.world.vessels.get(id) else { continue };
                let Some(k) = self.root_motion(v) else { continue };
                let cut = self.physics.cut(*id);
                // Not across a cut, nor from one body's frame to another's.
                let acceleration = match self.last_velocity.get(id).filter(|(body, _)| !cut && *body == k.body).map(|(_, v)| v) {
                    Some(prev) if self.last_snapshot_ut < ut => {
                        let dt = ut - self.last_snapshot_ut;
                        [(k.velocity[0] - prev[0]) / dt, (k.velocity[1] - prev[1]) / dt, (k.velocity[2] - prev[2]) / dt]
                    }
                    _ => [0.0; 3],
                };
                velocities.insert(*id, (k.body, k.velocity));
                let (air_density, mach) = trajectory::body(&self.bodies, k.body).map_or((0.0, 0.0), |b| crate::aero::ambient(b, &k));
                vessels.push(rp::VesselMotion {
                    vessel: *id,
                    structure_revision: v.revision,
                    body: k.body,
                    position: Some(rp_vec3d(k.position)),
                    velocity: Some(rp_vec3d(k.velocity)),
                    acceleration: Some(rp_vec3f(acceleration)),
                    rotation: Some(rp::Quatd { x: k.rotation[0], y: k.rotation[1], z: k.rotation[2], w: k.rotation[3] }),
                    angular_velocity: Some(rp_vec3f(k.angular_velocity)),
                    cut,
                    air_density: air_density as f32,
                    mach: mach as f32,
                    legs: v
                        .parts
                        .iter()
                        .filter_map(|p| {
                            let l = p.leg.as_ref()?;
                            let pressed = if l.out { l.up_m - l.short_m } else { 0.0 };
                            (l.wants() || pressed.abs() > 1e-4).then(|| rp::LegMotion { part: p.id, position: l.deploy.position.at(ut, 1.0) as f32, pressed: pressed as f32 })
                        })
                        .collect(),
                });
            }
        }
        self.last_velocity = velocities;
        self.last_snapshot_ut = ut;
        let response = self.response_model();
        self.out.realtime.push(rp::Snapshot {
            tick: self.clock.tick,
            server_time: self.clock.tick as f64 * TICK_STEP,
            ut,
            epoch: self.epoch,
            warp_rate: self.clock.rate,
            last_input_tick: self.sample.tick,
            vessels,
            response,
            echo_client_time: self.echo.0,
            echo_arrived_tick: self.echo.1,
            // Set once the whole input's control messages are counted.
            control_messages: 0,
        });
    }

    /// Where `v`'s root part is now: from the server's physics, or from its
    /// rails (in orbit those have its centre of mass, D16, which its mass
    /// properties put back at the root).
    fn root_motion(&self, v: &Vessel) -> Option<Kinematics> {
        let ut = self.world.ut;
        let mut k = match v.rails_kinematics(&self.bodies, ut) {
            Some(k) => k,
            None => return Some(v.kinematics),
        };
        if v.orbit.is_some() {
            let com = attitude::mass::mass_props(v, ut, self.world.kerbal_mass_kg).com;
            let off = world::quat_rotate(k.rotation, com);
            if off.iter().all(|x| x.is_finite()) {
                k.position = [k.position[0] - off[0], k.position[1] - off[1], k.position[2] - off[2]];
            }
        }
        Some(k)
    }

    /// The flown vessel's response model (design §5.4; proto
    /// nova_realtime.proto `ResponseModel`): how its next tick answers its
    /// controls, worked out from the state that tick starts from. Its
    /// control derivatives are differences of the allocation the tick
    /// would solve (on a copy of the vessel, its loop's memory with it),
    /// each actuator's supply taken as the solver gives it now where that
    /// limits it and as unlimited where it does not; the throttle's is
    /// the thrust of the engines that follow it, at the share of their
    /// asked thrust they get now. `None` unless the vessel is in the
    /// server's physics.
    fn response_model(&self) -> Option<rp::ResponseModel> {
        let id = self.world.active_vessel;
        let v = self.world.vessels.get(&id)?;
        if self.world.scene != Scene::Flight || !self.physics.holds(id) || v.held_for_ground {
            return None;
        }
        let ut = self.world.ut;
        let roster = &self.world.roster;
        let kerbal_kg = self.world.kerbal_mass_kg;
        let rigid = self.physics.rigid(&self.world, id, ut)?;
        let s = rigid.state;
        // The vessel as the tick's allocation sees it.
        let mut base = v.clone();
        drop_stale_answers(&mut base);
        for p in &mut base.parts {
            let Some(def) = p.def() else { continue };
            let applied = v.attitude.applied.parts.get(&p.id);
            let wheel_asked = def.wheel.as_ref().map(|w| {
                applied.map_or(0.0, |a| (0..3).map(|i| if w.torque_nm[i] > 0.0 { (a.wheel[i].abs() / w.torque_nm[i]).min(1.0) } else { 0.0 }).sum::<f64>())
            });
            let rcs_asked = def.rcs.as_ref().map(|_| resources::rcs_demand(v, p));
            if wheel_asked.is_some_and(|asked| !(p.devices.wheel < asked)) {
                p.devices.wheel = 3.0;
            }
            if rcs_asked.is_some_and(|asked| !(p.devices.rcs < asked)) {
                p.devices.rcs = 1.0;
            }
        }
        let authority = v.authority(roster, ut);
        let u0 = if authority { self.input } else { [0.0; 6] };
        let (models, bodies) = (&self.aero, &self.bodies);
        let mass = self.physics.attitude_mass(&self.world, id, ut);
        let frame = attitude::frame::axes(v, bodies, ut);
        let wrench = |u: &[f64; 6]| -> (nova_physics::V3, nova_physics::V3) {
            let mut c = base.clone();
            let alloc = match aero_moment(models, bodies, &c, ut) {
                Some(moment) => attitude::control_vessel_with(&mut c, roster, kerbal_kg, Some(u), ut, TICK_STEP, &frame, &moment, mass),
                None => attitude::control_vessel_with(&mut c, roster, kerbal_kg, Some(u), ut, TICK_STEP, &frame, &|_, _| [0.0; 3], mass),
            };
            c.attitude.applied = alloc.unwrap_or_default();
            let axes = attitude::actuators::control_axes(&c, roster);
            crate::physics::world_wrench(&s, rigid.com, &attitude::actuators::applied_loads(&c, &axes))
        };
        let (force, torque) = wrench(&u0);
        let mut d_force = Vec::with_capacity(7);
        let mut d_torque = Vec::with_capacity(7);
        for i in 0..6 {
            if !authority {
                d_force.push(rp_vec3f([0.0; 3]));
                d_torque.push(rp_vec3f([0.0; 3]));
                continue;
            }
            // Central where the control has room either side, else inward.
            let (lo, hi) = ((u0[i] - CONTROL_STEP).max(-1.0), (u0[i] + CONTROL_STEP).min(1.0));
            let (mut a, mut b) = (u0, u0);
            a[i] = lo;
            b[i] = hi;
            let ((fa, ta), (fb, tb)) = (wrench(&a), wrench(&b));
            let h = hi - lo;
            d_force.push(rp_vec3f(arr3((fb - fa) / h)));
            d_torque.push(rp_vec3f(arr3((tb - ta) / h)));
        }
        // The throttle: the engines that follow it, per unit of it.
        let mut engines = base.clone();
        let throttle = v.throttle;
        let liquid = authority || !v.has_command_hardware();
        for p in &mut engines.parts {
            let follows = liquid
                && p.ignited
                && !p.shut_down
                && p.def().and_then(|d| d.engine.as_ref()).is_some_and(|e| !e.solid);
            p.thrust_fraction = if !follows {
                0.0
            } else if throttle > 1e-9 {
                (p.thrust_fraction / throttle).clamp(0.0, 1.0)
            } else if world::engine_has_propellant(v, p, ut) {
                1.0
            } else {
                0.0
            };
        }
        engines.attitude.applied = Allocation {
            parts: v.attitude.applied.parts.iter().map(|(id, a)| (*id, PartSetting { gimbal: a.gimbal, ..PartSetting::default() })).collect(),
        };
        let axes = attitude::actuators::control_axes(&engines, roster);
        let (ft, tt) = crate::physics::world_wrench(&s, rigid.com, &attitude::actuators::applied_loads(&engines, &axes));
        d_force.push(rp_vec3f(arr3(ft)));
        d_torque.push(rp_vec3f(arr3(tt)));
        let air = self.physics.air_response(&self.world, bodies, models, id, &rigid, ut);
        let total_f = [force.x + air.force[0], force.y + air.force[1], force.z + air.force[2]];
        let total_t = [torque.x + air.torque[0], torque.y + air.torque[1], torque.z + air.torque[2]];
        let m = &rigid.mass;
        let f = |x: f64| x as f32;
        Some(rp::ResponseModel {
            vessel: id,
            mass: m.mass,
            inertia: Some(rp_vec3f(arr3(m.principal))),
            inertia_axes: Some(rp::Quatf { x: f(m.principal_frame.x), y: f(m.principal_frame.y), z: f(m.principal_frame.z), w: f(m.principal_frame.w) }),
            centre_of_mass: Some(rp_vec3f(arr3(m.local_com))),
            force: Some(rp_vec3f(total_f)),
            torque: Some(rp_vec3f(total_t)),
            d_force_d_control: d_force,
            d_torque_d_control: d_torque,
            d_force_d_velocity: air.d_force_d_velocity.iter().map(|r| rp_vec3f(*r)).collect(),
            d_torque_d_attitude: air.d_torque_d_attitude.iter().map(|r| rp_vec3f(*r)).collect(),
            contact: rigid.contact,
            supply_limited: supply_limited(v, roster, ut),
            controls: Some(rp::ControlSample {
                tick: self.sample.tick,
                pitch: f(u0[0]),
                yaw: f(u0[1]),
                roll: f(u0[2]),
                x: f(u0[3]),
                y: f(u0[4]),
                z: f(u0[5]),
                throttle: f(throttle),
                vessel: id,
            }),
        })
    }

    /// Above physics warp, or with no KSP: every vessel rides its rails
    /// (put there from the server's physics, design §5.2); the resource
    /// simulations, trajectories and their events advance.
    fn advance_without_ksp(&mut self, ut: f64) {
        if !(ut.is_finite() && ut >= self.world.ut) {
            return;
        }
        let ids: Vec<VesselId> = self.world.vessels.keys().copied().collect();
        for id in ids {
            self.put_on_rails(id);
        }
        self.solve_dirty();
        let from = self.world.ut;
        self.advance_to(ut);
        self.propagate(from);
        self.follow_frames();
        // In flight, what is materialised still follows the active
        // vessel's distance, on rails as off them (D22).
        self.proximity();
        self.solve_dirty();
    }

    /// The debug channel's `Inspect`, for a peer outside [`Core::handle`]
    /// (a stopped replay): reads only, so it changes nothing that follows.
    pub fn debug_inspect(&self, root: &str, id: u32) -> Result<String, String> {
        self.inspect(root, id)
    }

    /// A part of the server's state as text (proto/nova_debug.proto,
    /// Inspect). Reads only.
    fn inspect(&self, root: &str, id: u32) -> Result<String, String> {
        let ut = self.world.ut;
        Ok(match root {
            "world" => format!("{:#?}", self.world),
            "vessel" => {
                let v = self.world.vessels.get(&id).ok_or_else(|| format!("no vessel {id}"))?;
                format!("{v:#?}")
            }
            "group" => {
                let group = resources::GroupId(id);
                let members = self.sims.members(group);
                let sim = self.sims.describe_group(group).ok_or_else(|| {
                    match self.sims.group_of(id) {
                        Some(g) => format!("no group {id}; vessel {id} is in group {}", g.0),
                        None => format!("no group {id} (simulated groups: {:?})", self.sims.groups().iter().map(|g| g.0).collect::<Vec<_>>()),
                    }
                })?;
                format!("group {id}\nmembers: {members:?}\nworld UT: {ut}\n{sim}")
            }
            "ground" => {
                let v = self.world.vessels.get(&id).ok_or_else(|| format!("no vessel {id}"))?;
                match self.physics.ground_clearance(&self.world, &self.bodies, id) {
                    Some((c, n)) => format!("vessel {id} ({}): lowest collider point {c:.4} m above the server's ground under it ({n} hull points over ground)\nquads kept: {}", v.name, self.physics.terrain_quads_held()),
                    None => format!("vessel {id} ({}): not in the physics, or no ground under it", v.name),
                }
            }
            "trajectory" => {
                let v = self.world.vessels.get(&id).ok_or_else(|| format!("no vessel {id}"))?;
                format!("vessel {id} ({})\norbit: {:#?}\nsurface: {:#?}\ntrajectory: {:#?}", v.name, v.orbit, v.surface, v.trajectory)
            }
            "proximity" => {
                let mut text = format!(
                    "scene: {:?}\nactive vessel: {}\nactive position: {:?}\nmaterialised (bubble): {:?}\nenter below {BUBBLE_ENTER} m, leave above {BUBBLE_LEAVE} m ({BUBBLE_LEAVE_FLYING} m flying)\n",
                    self.world.scene, self.world.active_vessel, self.active_position, self.bubble
                );
                let active = self.world.vessels.get(&self.world.active_vessel).map(|a| a.position_at(&self.bodies, ut));
                for v in self.world.vessels.values() {
                    let (b, p) = v.position_at(&self.bodies, ut);
                    let d = match active {
                        Some((ab, ap)) if ab == b => format!("{:.1} m", distance(p, ap)),
                        Some(_) => "another body".to_string(),
                        None => "-".to_string(),
                    };
                    text.push_str(&format!(
                        "vessel {} {:?}: body {b}, {d} from the active vessel, {}, {:?}, {}\n",
                        v.id,
                        v.name,
                        if self.bubble.contains(&v.id) { "materialised" } else { "ghost" },
                        v.kinematics.situation,
                        if v.on_rails() { "on rails" } else { "under physics" },
                    ));
                }
                text
            }
            "craft" => format!(
                "document: {:#?}\nhistory: {} undo, {} redo\nsaved as: {:?}\nunsaved: {}\nlast directive sent: {:?} (minted {})\ncraft files: {:#?}",
                self.world.editor,
                self.history.undo_steps(),
                self.history.redo_steps(),
                self.saved.as_ref().map(|s| s.file.as_str()),
                self.unsaved(),
                self.directive_sent,
                self.last_directive,
                self.craft_files
            ),
            "clients" => {
                let mut text = format!(
                    "control: {:?} ({:?})\ncontrol connections not yet welcomed: {:?}\nscene told: {:?}\nactive told: {:?}\nclock: tick {}, UT {}, {}x (asked {}x){}\n",
                    self.control, self.control_client, self.control_unwelcomed, self.client_scene, self.client_active,
                    self.clock.tick, self.world.ut, self.clock.rate, self.clock.nominal, if self.clock_runs() { "" } else { ", holding" }
                );
                text.push_str(&format!("topic connections: {:#?}\n", self.topic_conns));
                text.push_str(&format!("debug connections: {:#?}\n", self.debug_conns));
                text
            }
            "config" => {
                let mut cfg = self.cfg.clone();
                if !cfg.token.is_empty() {
                    cfg.token = "(set)".into();
                }
                format!(
                    "{cfg:#?}\ncatalogue: {}\n  parts: {} ({} stand-ins)\n  resources: {}\n  crafts: {:?}\n  problems: {:#?}\n  warnings: {:#?}\ninstall failure: {:?}\nbodies: {}\nsimulation workers: {}",
                    self.catalog.origin(),
                    self.catalog.parts().count(),
                    self.catalog.parts().filter(|p| p.stand_in).count(),
                    self.catalog.resources().count(),
                    self.catalog.crafts().map(|c| c.name.clone()).collect::<Vec<_>>(),
                    self.catalog.problems(),
                    self.catalog.warnings(),
                    self.install_failure,
                    self.bodies.bodies().len(),
                    self.sims.workers(),
                )
            }
            "shapes" => {
                let mut text = String::new();
                for p in self.catalog.parts() {
                    text.push_str(&format!("{} ({:?})\n", p.name, p.title));
                    if let Some(r) = &p.radiator {
                        text.push_str(&format!("  radiator: {:?}, facing {:?}\n", r.faces, r.normal));
                    }
                    if p.shapes.is_empty() {
                        text.push_str("  no shape\n");
                    }
                    for (key, shape) in &p.shapes {
                        let source = if self.catalog.shape_reported(&p.name, *key) { "KSP" } else { "config" };
                        text.push_str(&format!(
                            "  {key:?}: from {source}, {} triangles, {} vertices, bounds {:?}\n",
                            shape.triangles.len(),
                            shape.vertices.len(),
                            shape.bounds()
                        ));
                    }
                }
                text
            }
            other => return Err(format!("no root {other:?}: world, vessel <id>, group <id>, trajectory <id>, ground <id>, proximity, craft, clients, config, shapes")),
        })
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
                // The list of craft files is read when somebody asks for it.
                if kind == tp::TopicKind::CraftFiles {
                    self.read_craft_files();
                }
                // What is watched is kept at the clock; bring it there.
                if self.world.vessels.contains_key(&topic.id) && self.sims.time_of(topic.id).is_some_and(|t| t < self.world.ut) {
                    self.catch_up();
                }
                if kind == tp::TopicKind::EditorCraft {
                    self.refresh_preview();
                }
                if kind == tp::TopicKind::EditorAero {
                    self.refresh_editor_aero();
                }
                // The answer is a frame: the next is at most 20 a second on.
                if kind == tp::TopicKind::VesselStress && !self.stress_sent.contains_key(&topic.id) {
                    if let Some(v) = self.world.vessels.get(&topic.id) {
                        self.stress_sent.insert(topic.id, (self.now, topics::stress_joints(v, &self.gauges)));
                    }
                }
                if kind == tp::TopicKind::VesselLegs && !self.legs_sent.contains_key(&topic.id) {
                    if let Some(v) = self.world.vessels.get(&topic.id) {
                        self.legs_sent.insert(topic.id, (self.now, topics::vessel_legs(v, self.world.ut)));
                    }
                }
                let staging = if kind == tp::TopicKind::VesselStaging {
                    let burning = self.burning(topic.id);
                    self.figures_at.insert(topic.id, (self.now, burning));
                    self.vessel_previews([topic.id].into())
                } else {
                    BTreeMap::new()
                };
                let view = topics::View {
            world: &self.world,
            catalog: &self.catalog,
            bodies: &self.bodies,
            bubble: &self.bubble,
            osculating: &self.osculating,
            history: (self.history.undo_steps(), self.history.redo_steps()),
            unsaved: self.unsaved(),
            saved_file: self.saved.as_ref().map_or("", |s| s.file.as_str()),
            craft_files: &self.craft_files,
            launch_setup: self.launch_setup.as_ref(),
            preview: self.preview.as_ref(),
            editor_aero: self.editor_aero.as_ref().map(|a| &a.frame),
            staging: &staging,
            comms: &self.comms,
            science_packets: &self.science_packets,
            gauges: &self.gauges,
        };
                let event = topics::snapshot(&view, &clock, s.sub, kind, topic.id);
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
            Op::SetSolarDeployed(c) => self.op_set_solar_deployed(&c),
            Op::SetEngineRunning(c) => self.op_set_engine_running(&c),
            Op::SetRadiatorDeployed(c) => self.op_set_radiator_deployed(&c),
            Op::SetEvaporator(c) => self.op_set_evaporator(&c),
            Op::SetSas(c) => self.op_set_sas(c.vessel, c.on),
            Op::SetRcs(c) => self.op_set_rcs(c.vessel, c.on),
            Op::SetLegs(c) => self.op_set_legs(c.vessel, c.extended, &c.parts),
            Op::SetLegsAtLaunch(c) => self.op_document(|doc, _| doc.set_legs_at_launch(&c.parts, c.extended)),
            Op::SetReferenceFrame(c) => match tp::ReferenceFrame::try_from(c.frame) {
                Ok(tp::ReferenceFrame::Surface) => self.op_set_reference_frame(c.vessel, ReferenceFrame::Surface),
                Ok(tp::ReferenceFrame::Orbit) => self.op_set_reference_frame(c.vessel, ReferenceFrame::Orbit),
                Err(_) => Outcome::new(cp::Status::InvalidArgument, "there is no such reference frame"),
            },
            Op::SetExperimentEnabled(c) => self.op_set_experiment_enabled(&c),
            Op::SetTestLoad(c) => self.op_set_test_load(&c),
            Op::SetAntennaDeployed(c) => self.op_set_antenna_deployed(&c),
            Op::SetAntennaRelay(c) => self.op_set_antenna_relay(&c),
            Op::SetPartShape(c) => self.op_document(|doc, _| doc.set_part_shape(c.part, &c.dims)),
            Op::SetSeatTitle(c) => self.op_document(|doc, _| doc.set_seat_title(c.part, c.seat, &c.title)),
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
            Op::RevertToLaunch(_) => self.op_restore(self.launch_snapshot.clone(), "launch", None, crate::journal::pj::LoadKind::RevertLaunch),
            Op::RevertToEditor(_) => self.op_revert_to_editor(),
            Op::SwitchVessel(s) => self.op_switch_to(s.vessel),
            Op::FlyVessel(f) => self.op_fly(f.vessel),
            Op::RecoverVessel(r) => self.op_recover(r.vessel),
            Op::TerminateVessel(t) => self.op_terminate(t.vessel),
            Op::SetPartStage(c) => self.op_set_part_stage(&c),
            Op::MoveStage(c) if c.vessel != 0 => self.op_restage(c.vessel, |stages, _, _| staging::move_stage(stages, c.stage, c.to as usize).map(drop)),
            Op::MoveStage(c) => self.op_document(|doc, _| doc.move_stage(c.stage, c.to as usize)),
            Op::AddStage(c) if c.vessel != 0 => self.op_restage(c.vessel, |stages, next, _| staging::add_stage(stages, next, c.at as usize).map(drop)),
            Op::AddStage(c) => self.op_document(|doc, _| doc.add_stage(c.at as usize).map(drop)),
            Op::RemoveStage(c) if c.vessel != 0 => self.op_restage(c.vessel, |stages, _, _| {
                staging::remove_stage(stages, c.stage, |held| {
                    format!("the stage still holds {}; move {} to another stage first", staging::count(held.len()), staging::them(held.len()))
                })
            }),
            Op::RemoveStage(c) => self.op_document(|doc, _| doc.remove_stage(c.stage)),
            Op::SetTankLoadout(c) => self.op_set_tank_loadout(&c),
            Op::LoadTanksForEngine(c) => self.op_load_tanks_for_engine(&c),
            Op::UndoCraft(_) => self.op_history(true),
            Op::RedoCraft(_) => self.op_history(false),
            Op::NewCraft(_) => self.op_new_craft(),
            Op::SaveCraft(c) => self.op_save_craft(&c.name),
            Op::OpenCraft(c) => self.op_open_craft(&c.name),
            Op::DeleteCraftFile(c) => self.op_delete_craft_file(&c.name),
            Op::RenameCraftFile(c) => self.op_rename_craft_file(&c.name, &c.to),
            Op::RenameCraft(c) => self.op_craft_info(|doc| doc.rename(&c.name)),
            Op::SetCraftDescription(c) => self.op_craft_info(|doc| doc.describe(&c.description)),
            Op::SetTankFeeds(c) => self.op_document(|doc, _| doc.set_tank_feeds(&c.parts, &c.stages)),
            Op::EditorAction(a) => self.op_editor_action(&a),
            Op::SetLaunchDraft(d) => match d.draft {
                Some(draft) => self.op_set_launch_draft(draft),
                None => self.op_clear_launch_draft(),
            },
            Op::LaunchMission(m) => self.op_launch_mission(&m.draft.unwrap_or_default()),
            Op::SetAeroCondition(c) => self.op_set_aero_condition(&c),
        };
        self.reply(origin, outcome);
    }

    /// What only KSP's editor does (proto/nova_topics.proto, EditorAction):
    /// checked here and passed on to KSP as a directive of the same kind
    /// and argument. The server keeps nothing of it: what the editor then
    /// shows is KSP's.
    fn op_editor_action(&mut self, a: &tp::EditorAction) -> Outcome {
        use tp::EditorActionKind as K;
        let Ok(kind) = K::try_from(a.kind) else {
            return Outcome::new(cp::Status::InvalidArgument, format!("there is no editor action {}", a.kind));
        };
        let wrong_arg = match kind {
            K::Unspecified => return Outcome::new(cp::Status::InvalidArgument, "the editor action says nothing to do"),
            K::Tool => i32::try_from(a.arg).ok().and_then(|v| tp::EditorTool::try_from(v).ok()).is_none(),
            K::Symmetry => a.arg > 1,
            _ => false,
        };
        if wrong_arg {
            return Outcome::new(cp::Status::InvalidArgument, format!("{} is not an argument of the editor action {}", a.arg, kind.as_str_name()));
        }
        if kind == K::PickPart {
            if a.part.is_empty() {
                return Outcome::new(cp::Status::InvalidArgument, "the pick names no part");
            }
            if self.catalog.part(&a.part).is_none() {
                // Named by title where KSP's config has one, else as given.
                return Outcome::new(cp::Status::InvalidArgument, format!("{} is not a part that can be picked up", self.catalog.title_of(&a.part)));
            }
        }
        if let Some(refused) = self.not_in_editor() {
            return refused;
        }
        if self.control.is_none() {
            return Outcome::new(cp::Status::Unavailable, "KSP is not connected");
        }
        if kind == K::Launch {
            if self.world.editor.is_none() {
                return Outcome::new(cp::Status::Unavailable, "no craft is open in the editor");
            }
            // As the Launch dialog would launch the document alone.
            if let Err(why) = self.mission(&tp::LaunchDraft::default()).craft {
                return Outcome::new(cp::Status::Refused, why);
            }
        }
        // The two enums have the same numbers (nova_control.proto).
        let directive = cp::EditorAction {
            kind: a.kind,
            arg: if kind == K::Tool || kind == K::Symmetry { a.arg } else { 0 },
            part: if kind == K::PickPart { a.part.clone() } else { String::new() },
        };
        self.send_control(cp::server_to_client::Kind::EditorAction(directive));
        Outcome::ok()
    }

    /// Switch a thermometer's atmospheric profile on or off (science.md
    /// SCI-6). Switched on, what was stored of the subject it is in now,
    /// not yet complete, is discarded: a profile is one unbroken
    /// observation.
    fn op_set_experiment_enabled(&mut self, c: &tp::SetExperimentEnabled) -> Outcome {
        let Some(vid) = self.world.find_part(c.part) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        if c.experiment != crate::science::ATM_PROFILE {
            return Outcome::new(cp::Status::UnknownTarget, format!("no experiment {:?}", c.experiment));
        }
        let ut = self.world.ut;
        let place = self.world.vessels.get(&vid).and_then(|v| {
            let body = trajectory::body(&self.bodies, v.kinematics.body)?;
            let p = v.kinematics.position;
            Some((body.name.clone(), (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - body.radius))
        });
        let Some(v) = self.world.vessels.get_mut(&vid) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let Some(t) = v.part_mut(c.part).and_then(|p| p.thermometer.as_mut()) else {
            let title = v.part(c.part).map_or("that part", |p| p.title()).to_string();
            return Outcome::new(cp::Status::UnknownTarget, format!("{title} has no thermometer"));
        };
        if t.atm_enabled == c.enabled {
            return Outcome::ok();
        }
        t.atm_enabled = c.enabled;
        t.last = None;
        if c.enabled {
            if let Some(subject) = place.and_then(|(body, alt)| crate::science::atm_subject(&body, alt)) {
                crate::science::discard(v, &subject);
            }
        }
        v.dirty = true;
        let _ = ut;
        self.pending.science.insert(vid);
        self.pending.power_changed(vid, [c.part]);
        Outcome::ok()
    }

    /// The vessel a switch is for: `vessel`, or the active one for 0.
    fn control_target_id(&self, vessel: VesselId) -> VesselId {
        if vessel == 0 { self.world.active_vessel } else { vessel }
    }

    /// Switch SAS on or off (control.md CTL-7). On, it holds the attitude
    /// the vessel has now, fixed in its reference frame (CTL-9).
    fn op_set_sas(&mut self, vessel: VesselId, on: bool) -> Outcome {
        let ut = self.world.ut;
        let Some(v) = self.world.vessels.get_mut(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, "there is no such vessel");
        };
        if v.attitude.sas == on {
            return Outcome::ok();
        }
        v.attitude.sas = on;
        // On the ground on rails it has turned with the body since its
        // kinematics were last brought up to date.
        let rotation = v.rails_kinematics(&self.bodies, ut).map_or(v.kinematics.rotation, |k| k.rotation);
        attitude::frame::settle(v, &self.bodies, ut);
        v.attitude.hold = on.then(|| attitude::frame::axes(v, &self.bodies, ut).within(rotation));
        v.attitude.integral = [0.0; 3];
        v.attitude.rest = Default::default();
        v.dirty = true;
        self.pending.control.insert(vessel);
        Outcome::ok()
    }

    /// Switch RCS on or off (control.md CTL-11).
    fn op_set_rcs(&mut self, vessel: VesselId, on: bool) -> Outcome {
        let Some(v) = self.world.vessels.get_mut(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, "there is no such vessel");
        };
        if v.attitude.rcs != on {
            v.attitude.rcs = on;
            v.dirty = true;
            self.pending.control.insert(vessel);
        }
        Outcome::ok()
    }

    /// Extend or retract landing legs, all of `vessel`'s or `parts` alone
    /// (landing-legs.md LEG-1). One on its way the other way turns back.
    fn op_set_legs(&mut self, vessel: VesselId, extended: bool, parts: &[PartId]) -> Outcome {
        let ut = self.world.ut;
        let Some(v) = self.world.vessels.get_mut(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, "there is no such vessel");
        };
        for id in parts {
            match v.part(*id) {
                Some(p) if p.leg.is_some() => {}
                Some(p) => return Outcome::new(cp::Status::UnknownTarget, format!("{} is not a landing leg", p.title())),
                None => return Outcome::new(cp::Status::UnknownTarget, format!("no part {id} on the vessel")),
            }
        }
        if v.parts.iter().all(|p| p.leg.is_none()) {
            return Outcome::new(cp::Status::UnknownTarget, format!("{} has no landing legs", v.name));
        }
        let mut turned = Vec::new();
        for p in v.parts.iter_mut().filter(|p| parts.is_empty() || parts.contains(&p.id)) {
            let Some(leg) = p.leg.as_mut().filter(|l| l.extend != extended) else { continue };
            // Its motor starts with the power the next advance gives it.
            leg.deploy.position = world::Level { ut, value: leg.deploy.position.at(ut, 1.0), rate: 0.0 };
            leg.extend = extended;
            leg.pace = 1.0;
            leg.power = 0.0;
            turned.push(p.id);
        }
        if !turned.is_empty() {
            v.dirty = true;
            self.pending.power_changed(vessel, turned.iter().copied());
            self.out_parts.entry(vessel).or_default().extend(turned);
        }
        Outcome::ok()
    }

    /// Put a vessel in the reference frame the player chose (CTL-25).
    fn op_set_reference_frame(&mut self, vessel: VesselId, frame: ReferenceFrame) -> Outcome {
        let ut = self.world.ut;
        let Some(v) = self.world.vessels.get_mut(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, "there is no such vessel");
        };
        if v.attitude.frame != frame {
            attitude::frame::choose(v, &self.bodies, ut, frame);
            self.pending.control.insert(vessel);
        }
        Outcome::ok()
    }

    /// Extend or retract folding radiators (thermal.md THERM-3).
    fn op_set_radiator_deployed(&mut self, c: &tp::SetRadiatorDeployed) -> Outcome {
        if c.parts.is_empty() {
            return Outcome::new(cp::Status::InvalidArgument, "no radiator named");
        }
        let mut found: Vec<(VesselId, PartId, f64)> = Vec::new();
        for &part in &c.parts {
            let Some(v) = self.world.find_part(part).and_then(|id| self.world.vessels.get(&id)) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("no part {part}"));
            };
            let Some(p) = v.part(part) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("no part {part}"));
            };
            let Some(deploy) = p.def().and_then(|d| d.radiator.as_ref()).and_then(|r| r.deploy.as_ref()) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("{} is not a radiator that unfolds", p.title()));
            };
            if !c.extended && !deploy.retractable {
                return Outcome::new(cp::Status::Refused, format!("{} cannot be retracted once extended", p.title()));
            }
            found.push((v.id, part, deploy.seconds.unwrap_or(0.0)));
        }
        let ut = self.world.ut;
        for (vessel, part, seconds) in found {
            let Some(v) = self.world.vessels.get_mut(&vessel) else { continue };
            let Some(d) = v.part_mut(part).and_then(|p| p.deploy.as_mut()) else { continue };
            let at = d.position.at(ut, 1.0);
            if d.moving() || at == if c.extended { 1.0 } else { 0.0 } {
                continue;
            }
            d.start(c.extended, seconds, ut);
            v.dirty = true;
            self.pending.thermal.insert(vessel);
            self.pending.power_changed(vessel, [part]);
            self.out_parts.entry(vessel).or_default().insert(part);
        }
        Outcome::ok()
    }

    /// Switch evaporators on or off (thermal.md THERM-8).
    fn op_set_evaporator(&mut self, c: &tp::SetEvaporator) -> Outcome {
        if c.parts.is_empty() {
            return Outcome::new(cp::Status::InvalidArgument, "no evaporator named");
        }
        // Check everything before changing anything.
        let mut found: Vec<(VesselId, PartId)> = Vec::new();
        for &part in &c.parts {
            let Some((v, p)) = self.world.find_part(part).and_then(|id| self.world.vessels.get(&id)).and_then(|v| Some((v, v.part(part)?))) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("no part {part}"));
            };
            if p.def().is_none_or(|d| d.evaporator.is_none()) {
                return Outcome::new(cp::Status::UnknownTarget, format!("{} is not an evaporator", p.title()));
            }
            found.push((v.id, part));
        }
        for (vessel, part) in found {
            let Some(v) = self.world.vessels.get_mut(&vessel) else { continue };
            let Some(p) = v.part_mut(part).filter(|p| p.evaporator_on != c.on) else { continue };
            p.evaporator_on = c.on;
            v.dirty = true;
            self.pending.thermal.insert(vessel);
        }
        Outcome::ok()
    }

    /// Shut an ignited engine down or start it again (engines.md ENG-11).
    fn op_set_engine_running(&mut self, c: &tp::SetEngineRunning) -> Outcome {
        let Some(vid) = self.world.find_part(c.part) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let Some(v) = self.world.vessels.get_mut(&vid) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let controllable = v.controllable(&self.world.roster);
        let name = v.name.clone();
        let Some(p) = v.part_mut(c.part) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let Some(engine) = p.def().and_then(|d| d.engine.as_ref()) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("{} is not an engine", p.title()));
        };
        if engine.solid {
            return Outcome::new(cp::Status::Refused, format!("{} is a solid motor: it burns until its propellant is gone", p.title()));
        }
        if !p.ignited {
            return Outcome::new(cp::Status::Refused, format!("{} has not been staged", p.title()));
        }
        if !controllable {
            return Outcome::new(cp::Status::Refused, format!("{name} has no core and no pilot at its controls: its engines cannot be commanded"));
        }
        if p.shut_down == !c.running {
            return Outcome::ok();
        }
        p.shut_down = !c.running;
        v.dirty = true;
        self.pending.propulsion.insert(vid);
        Outcome::ok()
    }

    /// Extend or retract panels that unfold (power.md POW-12, POW-27).
    fn op_set_solar_deployed(&mut self, c: &tp::SetSolarDeployed) -> Outcome {
        if c.parts.is_empty() {
            return Outcome::new(cp::Status::InvalidArgument, "no panel named");
        }
        // Check everything before changing anything.
        let mut found: Vec<(VesselId, PartId, f64)> = Vec::new();
        for &part in &c.parts {
            let Some(v) = self.world.find_part(part).and_then(|id| self.world.vessels.get(&id)) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("no part {part}"));
            };
            let Some(p) = v.part(part) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("no part {part}"));
            };
            let Some(deploy) = p.def().and_then(|d| d.solar.as_ref()).and_then(|s| s.deploy.as_ref()) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("{} is not a solar panel that unfolds", p.title()));
            };
            if !c.extended && !deploy.retractable {
                return Outcome::new(cp::Status::Refused, format!("{} cannot be retracted once extended", p.title()));
            }
            found.push((v.id, part, deploy.seconds.unwrap_or(0.0)));
        }
        let ut = self.world.ut;
        for (vessel, part, seconds) in found {
            let Some(v) = self.world.vessels.get_mut(&vessel) else { continue };
            let Some(d) = v.part_mut(part).and_then(|p| p.deploy.as_mut()) else { continue };
            // The old module ignored a panel that was moving.
            let at = d.position.at(ut, 1.0);
            if d.moving() || at == if c.extended { 1.0 } else { 0.0 } {
                continue;
            }
            d.start(c.extended, seconds, ut);
            v.dirty = true;
            self.pending.power_changed(vessel, [part]);
            self.out_parts.entry(vessel).or_default().insert(part);
        }
        Outcome::ok()
    }

    /// Extend or retract deployable antennas (comms.md COMM-3, COMM-17).
    fn op_set_antenna_deployed(&mut self, c: &tp::SetAntennaDeployed) -> Outcome {
        if c.parts.is_empty() {
            return Outcome::new(cp::Status::InvalidArgument, "no antenna named");
        }
        let mut found: Vec<(VesselId, PartId, f64)> = Vec::new();
        for &part in &c.parts {
            let Some(v) = self.world.find_part(part).and_then(|id| self.world.vessels.get(&id)) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("no part {part}"));
            };
            let Some(p) = v.part(part) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("no part {part}"));
            };
            let Some(deploy) = p.def().and_then(|d| d.antenna.as_ref()).and_then(|a| a.deploy.as_ref()) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("{} is not an antenna that unfolds", p.title()));
            };
            if !c.extended && !deploy.retractable {
                return Outcome::new(cp::Status::Refused, format!("{} cannot be retracted once extended", p.title()));
            }
            found.push((v.id, part, deploy.seconds.unwrap_or(0.0)));
        }
        let ut = self.world.ut;
        for (vessel, part, seconds) in found {
            let Some(v) = self.world.vessels.get_mut(&vessel) else { continue };
            let Some(d) = v.part_mut(part).and_then(|p| p.antenna_deploy.as_mut()) else { continue };
            let at = d.position.at(ut, 1.0);
            if d.moving() || at == if c.extended { 1.0 } else { 0.0 } {
                continue;
            }
            d.start(c.extended, seconds, ut);
            v.dirty = true;
            self.pending.comms.insert(vessel);
            self.pending.power_changed(vessel, [part]);
            self.out_parts.entry(vessel).or_default().insert(part);
            self.comms.invalidate();
        }
        Outcome::ok()
    }

    /// Switch relay mode on or off per antenna (comms.md COMM-4, COMM-17,
    /// COMM-18). `vessel == 0` acts on the editor's open craft document.
    fn op_set_antenna_relay(&mut self, c: &tp::SetAntennaRelay) -> Outcome {
        if c.vessel == 0 {
            return self.op_document(|doc, _| doc.set_antenna_relay(&c.parts, c.relay));
        }
        if c.parts.is_empty() {
            return Outcome::new(cp::Status::InvalidArgument, "no antenna named");
        }
        let Some(v) = self.world.vessels.get(&c.vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no vessel {}", c.vessel));
        };
        for &part in &c.parts {
            let Some(p) = v.part(part) else {
                return Outcome::new(cp::Status::UnknownTarget, format!("no part {part}"));
            };
            if !p.has_antenna() {
                return Outcome::new(cp::Status::UnknownTarget, format!("{} is not an antenna", p.title()));
            }
        }
        let Some(v) = self.world.vessels.get_mut(&c.vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no vessel {}", c.vessel));
        };
        let mut changed_parts = Vec::new();
        for &part in &c.parts {
            if let Some(p) = v.part_mut(part) {
                if p.antenna_relay != c.relay {
                    p.antenna_relay = c.relay;
                    if !c.relay && !p.antenna_originating {
                        p.antenna_tripped = false;
                    }
                    changed_parts.push(part);
                }
            }
        }
        if !changed_parts.is_empty() {
            v.dirty = true;
            self.pending.comms.insert(c.vessel);
            self.pending.power_changed(c.vessel, changed_parts);
            self.comms.invalidate();
        }
        Outcome::ok()
    }

    /// Switch a command part's test load (power.md POW-21).
    fn op_set_test_load(&mut self, c: &tp::SetTestLoad) -> Outcome {
        let Some(v) = self.world.find_part(c.part).and_then(|id| self.world.vessels.get_mut(&id)) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let Some(p) = v.part_mut(c.part) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        if !p.def().is_some_and(|d| d.test_load_watts > 0.0) {
            return Outcome::new(cp::Status::UnknownTarget, format!("{} has no test load", p.title()));
        }
        if p.test_load != c.on {
            p.test_load = c.on;
            v.dirty = true;
            let vessel = v.id;
            self.pending.power_changed(vessel, [c.part]);
        }
        Outcome::ok()
    }

    fn op_set_tank_cooling(&mut self, c: &tp::SetTankCooling) -> Outcome {
        let Some(vessel) = self.world.find_part(c.part) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let Some(v) = self.world.vessels.get_mut(&vessel) else {
            return Outcome::new(cp::Status::UnknownTarget, format!("no part {}", c.part));
        };
        let tank = v.part_mut(c.part).and_then(|p| p.tanks.get_mut(c.tank as usize));
        let Some(tank) = tank else {
            return Outcome::new(cp::Status::UnknownTarget, format!("part {} has no tank {}", c.part, c.tank));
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
            // The stage is part of the topic's state even if no rate moves,
            // and what the cooler is rated to draw at it.
            self.pending.tanks_changed(vessel, [c.part]);
            self.pending.power_changed(vessel, [c.part]);
        }
        Outcome::ok()
    }
}


/// The pieces of a split as trace records give them: each vessel and its
/// parts, root first.
fn pieces_json(result: &[cp::VesselIdentity]) -> serde_json::Value {
    result.iter().map(|r| serde_json::json!({ "vessel": r.vessel, "root": r.root_part, "parts": r.parts })).collect()
}

fn orbit_json(o: &Orbit) -> serde_json::Value {
    let e = &o.elements;
    serde_json::json!({
        "body": o.body,
        "semi_major_axis_m": e.semi_major_axis,
        "eccentricity": e.eccentricity,
        "inclination_rad": e.inclination,
        "lan_rad": e.lan,
        "arg_periapsis_rad": e.arg_periapsis,
        "mean_anomaly_at_epoch_rad": e.mean_anomaly_at_epoch,
        "epoch": e.epoch,
    })
}

/// A trajectory patch for the trace: its body, elements, start and end
/// (null for none) and what ends it.
fn patch_json(p: &trajectory::Patch) -> serde_json::Value {
    let end_kind = match p.end_kind {
        PatchEnd::Final => "final".to_string(),
        PatchEnd::Escape { to } => format!("escape to {to}"),
        PatchEnd::Encounter { to } => format!("encounter with {to}"),
        PatchEnd::Impact => "impact".to_string(),
        PatchEnd::Horizon => "horizon".to_string(),
    };
    let end = if p.end.is_finite() { serde_json::json!(p.end) } else { serde_json::Value::Null };
    serde_json::json!({ "body": p.orbit.body, "start_ut": p.start, "end_ut": end, "end": end_kind, "orbit": orbit_json(&p.orbit) })
}

/// A joint's load in a step against its strength, for the trace.
fn joint_json(part: PartId, l: &nova_physics::JointLoad, s: &nova_physics::JointStrength) -> serde_json::Value {
    serde_json::json!({
        "part": part, "axial_n": l.axial_n, "shear_n": l.shear_n, "bending_n_m": l.bending_n_m, "torsion_n_m": l.torsion_n_m,
        "force_limit_n": s.force_n, "torque_limit_n_m": s.torque_n_m,
    })
}

/// A physics step of one vessel, for the trace: its motion after the
/// step, its mass, its forces by source (world axes, moments about the
/// centre of mass at the step's start), its contacts and its joints.
fn step_json(d: &crate::physics::StepDetail) -> serde_json::Value {
    let v = |x: nova_physics::V3| [x.x, x.y, x.z];
    let w = |w: &crate::physics::Wrench| serde_json::json!({ "force": w.force, "moment": w.moment });
    let r = d.state.rotation;
    let contacts: Vec<serde_json::Value> = d
        .contacts
        .iter()
        .map(|(part, c)| serde_json::json!({ "part": part, "point": v(c.point), "normal": v(c.normal), "depth_m": c.depth_m, "impulse_n_s": c.impulse_n_s }))
        .collect();
    let joints: Vec<serde_json::Value> = d.joints.iter().map(|(p, l, s)| joint_json(*p, l, s)).collect();
    serde_json::json!({
        "step": d.step,
        "cut": d.cut,
        "position": v(d.state.position),
        "rotation": [r.x, r.y, r.z, r.w],
        "velocity": v(d.state.velocity),
        "spin": v(d.state.angular_velocity),
        "mass_kg": d.mass_kg,
        "com": d.com,
        "com_velocity": d.com_velocity,
        "forces": { "gravity": w(&d.gravity), "thrust": w(&d.thrust), "aero": w(&d.aero), "contact": w(&d.contact) },
        "contacts": contacts,
        "joints": joints,
    })
}

/// The attitude log's account of one step's allocation (control.md CTL-14
/// to CTL-22): root axes, about the centre of mass; `rotation` takes them
/// to the physics' frame.
fn explained_json(e: &attitude::Explained, result: serde_json::Value, rotation: Option<[f64; 4]>) -> serde_json::Value {
    use attitude::actuators::Kind;
    let columns: Vec<serde_json::Value> = e
        .actuators
        .columns
        .iter()
        .map(|c| {
            let (kind, index) = match c.kind {
                Kind::Gimbal { axis } => ("gimbal", axis),
                Kind::Wheel { axis } => ("wheel", axis),
                Kind::Nozzle { index } => ("nozzle", index),
            };
            serde_json::json!({
                "kind": kind, "index": index, "part": c.part, "tier": c.tier,
                "torque": c.torque, "force": c.force, "lo": c.lo, "hi": c.hi, "base": c.base,
            })
        })
        .collect();
    let supply: Vec<serde_json::Value> = e.actuators.wheel_supply.iter().map(|(p, s)| serde_json::json!({ "part": p, "supply": s })).collect();
    let levels: Vec<serde_json::Value> = e
        .levels
        .iter()
        .map(|l| match l.stray {
            Some(stray) => serde_json::json!({ "level": l.level, "objective": l.objective, "stray_n": stray }),
            None => serde_json::json!({ "level": l.level, "objective": l.objective }),
        })
        .collect();
    let sas = match &e.sas {
        Some(s) => serde_json::json!({ "mode": s.mode, "rest": s.rest, "target": s.target, "error": s.error, "foreseen_moment": s.foreseen }),
        None => serde_json::json!({ "mode": "off", "rest": null, "target": null, "error": null, "foreseen_moment": null }),
    };
    serde_json::json!({
        "rotation": rotation,
        "mass": { "mass_kg": e.mass.mass, "com": e.mass.com, "inertia": e.mass.inertia },
        "columns": columns,
        "wheel_supply": supply,
        "engine_torque": e.engine_torque,
        "demand": { "torque": e.demand.torque, "force": e.demand.force },
        "levels": levels,
        "result": result,
        "sas": sas,
    })
}

/// The allocation a vessel was given: each part's setting with what the
/// resource solver booked for it (`booked_rcs`, the mean throttle its tanks
/// give its nozzles; `booked_wheel`, what its wheel draws in its ratings),
/// and the force and moment about `com` its actuators give at it as asked,
/// in full (engines' thrust included), root axes.
fn allocation_json(v: &Vessel, roster: &[Kerbal], allocation: &Allocation, com: [f64; 3]) -> serde_json::Value {
    let axes = attitude::actuators::control_axes(v, roster);
    let (mut force, mut moment) = ([0.0; 3], [0.0; 3]);
    for l in attitude::actuators::asked_loads(v, &axes) {
        let r = [l.at[0] - com[0], l.at[1] - com[1], l.at[2] - com[2]];
        let f = l.force;
        let lever = [r[1] * f[2] - r[2] * f[1], r[2] * f[0] - r[0] * f[2], r[0] * f[1] - r[1] * f[0]];
        for k in 0..3 {
            force[k] += f[k];
            moment[k] += lever[k] + l.torque[k];
        }
    }
    let parts: Vec<serde_json::Value> = allocation
        .parts
        .iter()
        .map(|(p, s)| {
            let booked = v.parts.iter().find(|part| part.id == *p).map(|part| part.devices);
            serde_json::json!({
                "part": p, "gimbal": s.gimbal, "wheel": s.wheel, "rcs": s.rcs,
                "booked_rcs": booked.map(|d| d.rcs), "booked_wheel": booked.map(|d| d.wheel),
            })
        })
        .collect();
    serde_json::json!({ "parts": parts, "asked_force": force, "asked_moment": moment })
}

/// A vessel's state for the trace.
fn state_json(body: u32, position: [f64; 3], velocity: [f64; 3], situation: Situation) -> serde_json::Value {
    serde_json::json!({ "body": body, "position_m": position, "velocity_m_s": velocity, "situation": format!("{situation:?}") })
}
