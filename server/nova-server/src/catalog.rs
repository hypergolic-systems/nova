//! The catalogue: what a part *is* (dry mass, attach nodes, engine
//! performance, default tanks), what the resources weigh, which crafts can
//! be launched and from where.
//!
//! It is put together from three sources, each the only one for its facts:
//!
//! | Fact | Source |
//! |---|---|
//! | Which parts are simulated; dry mass; command; tanks, battery, loads, generators, engine, fuel cell, decoupler; resources | Nova's definition files ([`crate::defs`], TOML) |
//! | A part's title | KSP's `PART` config (`title`, through stock's localisation dictionary), read with `ksp-cfg` |
//! | That a part exists | KSP: its report of what it loaded; before one, the `PART` configs the server read |
//! | Attach nodes, per variant | KSP: reported from the compiled prefabs; before a report, the extracted file ([`crate::defs`]) |
//! | Bodies, launch sites | KSP's report ([`bodies_from_proto`]); before one, fixtures |
//! | Atmospheres | Nova's definition files ([`crate::defs`], `Bodies/`), attached to the bodies by [`with_air`] |
//! | A part's shape for the air | KSP's `.mu` model files; which meshes and where: KSP's report, before one the `PART` config's `MODEL` nodes, `rescaleFactor`, base variant and shrouds, as KSP's loader reads them ([`crate::meshes`]) |
//!
//! Nothing else is read from a `PART`: in particular not its `mass`, which
//! KSP no longer uses either once the server states every part's mass.
//!
//! A definition naming a part that does not exist is not used and is a
//! *warning* ([`Catalog::warnings`]); games proceed. A definition file
//! that is wrong is a *problem* ([`Catalog::problems`]) and no game starts.
//!
//! **Crafts** are the server's ([`crate::crafts`]): fixtures until the
//! editor exists.
//!
//! With no directories the server runs on [`Catalog::builtin`]: the fixture
//! compiled into it (`fixtures/GameData`: twenty-two parts of its own) and two
//! launch sites on the fixture Kerbin. That is what `--dev` and most tests
//! use.
//!
//! A world's parts hold their definition (`Arc<PartDef>`), resolved when the
//! part is created or loaded, so nothing below the core looks a name up.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use nova_aero::geometry::PartShape;
use nova_proto::control as cp;
use nova_proto::save as pb;

use crate::meshes::{MeshLibrary, Resolved, ShapeKey};

use crate::defs::{self, NodeSet, SourceFile};
use crate::journal::pj;
use crate::thermal::Faces;

/// Standard gravity used to turn specific impulse into mass flow, m/s².
pub const G0: f64 = 9.80665;

pub const ELECTRIC_CHARGE: &str = "Electric Charge";
/// The heat an RTG's own mass holds, joules (thermal.md THERM-4). Not a
/// resource of the definition files.
pub const HEAT: &str = "Heat";
/// What a vessel's heat bus carries, joules: the room there is for heat,
/// which radiators make and heat sources use up (thermal.md THERM-1). Not a
/// resource of the definition files.
pub const COLD: &str = "Cold";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResourceDef {
    pub name: String,
    /// As short as a readout needs (`LH2`); empty where none is given.
    pub abbreviation: String,
    /// kg per litre. Zero for electric charge (joules).
    pub density: f64,
    /// Fraction of a tank's capacity that boils off per second with no
    /// cooling. Zero for storables.
    pub boiloff_per_second: f64,
    /// Kelvin, at storage pressure; zero for storables. Not used yet.
    pub boiling_point_k: f64,
    /// Of vaporisation; zero for storables. Not used yet.
    pub latent_heat_j_per_kg: f64,
    /// A tank that takes any fluid can be loaded with it. Declared
    /// (`fluid = false`); by default, whatever is measured in litres and
    /// has mass. Not electric charge (joules, in a battery), and not solid
    /// propellant, which only a tank built for it holds (`holds`).
    pub fluid: bool,
    /// What it does for the heat bus of a vessel that carries it, for the
    /// one resource that is coolant (thermal.md THERM-7).
    pub coolant: Option<CoolantDef>,
}

/// What a litre of coolant does with heat (thermal.md THERM-7), worked out
/// from its definition's figures.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct CoolantDef {
    /// The heat that takes it from cold to warm.
    pub held_j_per_l: f64,
    /// The heat that boils it away.
    pub evaporation_j_per_l: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Propellant {
    pub resource: String,
    /// Proportion by volume.
    pub ratio: f64,
    /// kg per litre, from the resource definition.
    pub density: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EngineDef {
    /// Newtons at full throttle.
    pub max_thrust: f64,
    /// Seconds. Vacuum only: static pressure is not modelled yet.
    pub isp: f64,
    pub propellants: Vec<Propellant>,
    /// A solid motor (`chemistry = "srb"`): staging lights it, the throttle
    /// does not reach it, and it burns until its propellant is gone
    /// ([`crate::world::engine_demand`]).
    pub solid: bool,
    /// The definition's name for the propellant mixture, as written; empty
    /// where it gives none. Only [`SOLID_CHEMISTRY`] means anything to the
    /// server.
    pub chemistry: String,
    /// Name of the model transform(s) thrust acts along. Not used by the
    /// simulation: handed to the client, which applies the force.
    pub thrust_transform: String,
    /// The nozzle's swivel, where the definition gives one (control.md).
    pub gimbal: Option<GimbalDef>,
}

/// An engine's gimbal: how far the nozzle swings, either way, about each
/// axis, and the model transform KSP swings.
#[derive(Clone, Debug, PartialEq)]
pub struct GimbalDef {
    pub range_deg: f64,
    /// Defaults to the engine's `thrust_transform`.
    pub transform: String,
}

/// A part's RCS nozzles: what each one gives, and what it burns.
#[derive(Clone, Debug, PartialEq)]
pub struct RcsDef {
    /// Newtons per nozzle at full throttle, vacuum.
    pub thrust_n: f64,
    /// Seconds, vacuum.
    pub isp_s: f64,
    pub propellants: Vec<Propellant>,
    /// Name of the model transform(s) of the nozzles; defaults to
    /// `RCSthruster`.
    pub thruster_transform: String,
}

impl RcsDef {
    /// Mass flow of one nozzle at full throttle, kg/s.
    pub fn max_mass_flow(&self) -> f64 {
        self.thrust_n / (self.isp_s * G0)
    }

    /// Volume flow of each propellant through one nozzle at full throttle,
    /// litres per second (as [`EngineDef::max_volume_flows`] for an engine).
    pub fn max_volume_flows(&self) -> Vec<(String, f64)> {
        let total_ratio: f64 = self.propellants.iter().map(|p| p.ratio).sum();
        let mix_density: f64 = self.propellants.iter().map(|p| p.ratio * p.density).sum::<f64>() / total_ratio;
        let total_flow = self.max_mass_flow() / mix_density;
        self.propellants.iter().map(|p| (p.resource.clone(), total_flow * p.ratio / total_ratio)).collect()
    }
}

/// A reaction wheel: torque about each axis of the part, and what it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct WheelDef {
    /// N m about pitch, yaw and roll.
    pub torque_nm: [f64; 3],
    /// Watts with one axis at full torque.
    pub power_w: f64,
}

/// A reaction wheel's own store holds this many seconds at its rating
/// (POW-22).
pub const WHEEL_STORE_SECONDS: f64 = 10.0;
/// A wheel's store is recharged from the bus from when it falls to this
/// share of its capacity until it is full (POW-22).
pub const WHEEL_REFILL_BELOW: f64 = 0.10;

impl WheelDef {
    /// Joules its own store holds (POW-22); zero for a wheel that draws
    /// nothing.
    pub fn store_j(&self) -> f64 {
        if self.power_w > 0.0 && self.power_w.is_finite() {
            WHEEL_STORE_SECONDS * self.power_w
        } else {
            0.0
        }
    }
}

impl EngineDef {
    /// Mass flow at full throttle, kg/s.
    pub fn max_mass_flow(&self) -> f64 {
        self.max_thrust / (self.isp * G0)
    }

    /// Volume flow of each propellant at full throttle, litres per second.
    pub fn max_volume_flows(&self) -> Vec<(&str, f64)> {
        let total_ratio: f64 = self.propellants.iter().map(|p| p.ratio).sum();
        let mix_density: f64 = self.propellants.iter().map(|p| p.ratio * p.density).sum::<f64>() / total_ratio;
        let total_flow = self.max_mass_flow() / mix_density;
        self.propellants.iter().map(|p| (p.resource.as_str(), total_flow * p.ratio / total_ratio)).collect()
    }
}

/// The `chemistry` of a solid motor.
pub const SOLID_CHEMISTRY: &str = "srb";

/// Insulation tiers, as `nova.v1.InsulationTier` and the topic schema's.
pub const TIER_MLI: i32 = 0;
pub const TIER_HEAVY_MLI: i32 = 1;
pub const TIER_BAC: i32 = 2;
pub const TIER_ZBO: i32 = 3;

/// What an insulation tier does, per tank
/// (`legacy/Nova.Core/Components/Propulsion/InsulationTier.cs`, whose numbers
/// these are). A tank loses `passive` of its resource's boil-off under
/// the insulation alone and `active` with its cryocooler at full; the
/// cooler reaches `carnot` of the Carnot coefficient of performance; the
/// insulation and the cooler's plumbing take `penalty` of the tank's
/// capacity out of the tank's volume, on top of the capacity.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TierData {
    pub passive: f64,
    pub active: f64,
    pub carnot: f64,
    pub penalty: f64,
}

pub fn tier_data(tier: i32) -> TierData {
    match tier {
        TIER_HEAVY_MLI => TierData { passive: 0.10, active: 0.10, carnot: 0.0, penalty: 0.05 },
        TIER_BAC => TierData { passive: 0.10, active: 0.01, carnot: 0.20, penalty: 0.05 },
        TIER_ZBO => TierData { passive: 0.10, active: 0.00, carnot: 0.10, penalty: 0.10 },
        _ => TierData { passive: 1.0, active: 1.0, carnot: 0.0, penalty: 0.0 },
    }
}

/// What a cryocooler rejects its heat against, kelvin: a flat constant,
/// as in the old design.
pub const AMBIENT_K: f64 = 280.0;

/// The cooler a tank of `tier` runs at `stage` (1 and up): zero boil-off's
/// first stage is the broad-area cooler, its second its own cold finger.
/// `None`: no such stage.
pub fn active_profile(tier: i32, stage: u32) -> Option<TierData> {
    if stage == 0 || stage > cooling_max_stage(tier) {
        return None;
    }
    match (tier, stage) {
        (TIER_BAC, _) | (TIER_ZBO, 1) => Some(tier_data(TIER_BAC)),
        (TIER_ZBO, _) => Some(tier_data(TIER_ZBO)),
        _ => None,
    }
}

/// The share of a resource's boil-off a tank of `tier` loses with its
/// cooler running fully at `stage` (0: off, the insulation alone).
pub fn boiloff_fraction(tier: i32, stage: u32) -> f64 {
    active_profile(tier, stage.min(cooling_max_stage(tier))).map_or(tier_data(tier).passive, |p| p.active)
}

/// The share of a resource's boil-off that stage `stage` of a tank's
/// cooler removes on top of the stage below it.
pub fn stage_removal(tier: i32, stage: u32) -> f64 {
    if stage == 0 || stage > cooling_max_stage(tier) {
        return 0.0;
    }
    boiloff_fraction(tier, stage - 1) - boiloff_fraction(tier, stage)
}

/// Electrical power a tank's cooler draws with every stage up to `stage`
/// at full, watts per litre of the tank's capacity; and the heat it then
/// gives off. Zero where the tank cannot run a cooler: a passive tier, a
/// resource that does not boil, or one whose definition gives no boiling
/// point and latent heat.
///
/// The leak through plain insulation is what boils the resource off:
/// `Q = boil-off × density × latent heat`. The cooler removes the part
/// between the tier's passive and active shares, at `carnot` of the Carnot
/// coefficient between the resource's boiling point and [`AMBIENT_K`].
pub fn cooler_watts_per_litre(r: &ResourceDef, tier: i32, stage: u32) -> (f64, f64) {
    let Some(profile) = active_profile(tier, stage) else { return (0.0, 0.0) };
    let lift = AMBIENT_K - r.boiling_point_k;
    if !(r.boiloff_per_second > 0.0 && r.latent_heat_j_per_kg > 0.0 && r.boiling_point_k > 0.0 && lift > 0.0) {
        return (0.0, 0.0);
    }
    let leak = r.boiloff_per_second * r.density * r.latent_heat_j_per_kg;
    let cop = profile.carnot * r.boiling_point_k / lift;
    if !(cop > 0.0) {
        return (0.0, 0.0);
    }
    let power = leak * (profile.passive - profile.active) / cop;
    (power, power * (1.0 + cop))
}

/// Highest cryocooler stage a tank of this tier can run.
pub fn cooling_max_stage(tier: i32) -> u32 {
    match tier {
        2 => 1,
        3 => 2,
        _ => 0,
    }
}

/// What a player calls an insulation tier, and the short form.
pub fn insulation_name(tier: i32) -> (&'static str, &'static str) {
    match tier {
        TIER_HEAVY_MLI => ("Heavy multi-layer insulation", "Heavy MLI"),
        TIER_BAC => ("Broad-area cooling", "BAC"),
        TIER_ZBO => ("Zero boil-off", "ZBO"),
        _ => ("Multi-layer insulation", "MLI"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TankDef {
    pub resource: String,
    /// Litres.
    pub capacity: f64,
    pub tier: i32,
    /// Litres in it when the craft is launched: 0 to `capacity`. A
    /// definition's loadout is full; a craft's says for itself.
    pub amount: f64,
}

impl TankDef {
    /// A tank that is launched full.
    pub fn full(resource: impl Into<String>, capacity: f64, tier: i32) -> TankDef {
        TankDef { resource: resource.into(), capacity, tier, amount: capacity }
    }

    /// Litres in it when it is launched: its `amount`, within its capacity.
    pub fn launch_amount(&self) -> f64 {
        self.amount.clamp(0.0, self.capacity)
    }
}

/// What a part's tanks share: a volume that a craft can divide
/// between resources as it likes. Declared; the server does not let a
/// craft reconfigure it yet, nor limit flow by `max_rate`.
#[derive(Clone, Debug, PartialEq)]
pub struct TankVolumeDef {
    /// Litres, insulation included.
    pub volume: f64,
    /// Litres per second in or out, shared by the tanks in proportion to
    /// their capacity.
    pub max_rate: f64,
    /// The only resources it may be configured to hold; `None`: any fluid.
    pub holds: Option<Vec<String>>,
    /// The part is built for what its tanks list: in the editor it holds
    /// that from the start and is never loaded for an engine. Otherwise
    /// it is a tank the player fills, which joins a craft empty.
    pub fixed_contents: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Stack,
    Dock,
    Surface,
}

/// Where another part can be attached, in the part's own axes (KSP's: +Y
/// along the stack), metres, as KSP's part loader compiled it.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachNode {
    /// `top`, `bottom`, ...; `srfAttach` for the surface node.
    pub id: String,
    pub kind: NodeKind,
    pub position: [f64; 3],
    pub orientation: [f64; 3],
    pub size: i32,
}

/// A decoupler: staging it separates the vessel at the joint on its
/// explosive node ([`crate::world::decoupler_cuts`]).
#[derive(Clone, Debug, PartialEq)]
pub struct DecouplerDef {
    /// Newton-seconds applied to each side, pushing them apart.
    pub ejection_impulse: f64,
    /// The face it releases at: stock's `explosiveNodeID`.
    pub explosive_node: ExplosiveNode,
}

/// Which face of a decoupler lets go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplosiveNode {
    /// The attach node of this id (`top`, `bottom`).
    Stack(&'static str),
    /// The face it is surface-attached by: a radial decoupler.
    Surface,
}

/// One nozzle in the part's own axes (protocol convention): where it is and
/// the way the exhaust leaves; its thrust is opposite.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Nozzle {
    pub position: [f64; 3],
    pub direction: [f64; 3],
}

/// A gimbal's pivot and the axes KSP rotates the transform about, in the
/// part's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GimbalGeometry {
    pub pivot: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
}

/// What KSP's models say of a part's actuators (`ReportPartGeometry`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActuatorGeometry {
    pub rcs_nozzles: Vec<Nozzle>,
    pub thrusts: Vec<Nozzle>,
    pub gimbal: Option<GimbalGeometry>,
    /// The part's control reference orientation (x, y, z, w) relative to
    /// the part; `None` when it has no control point of its own.
    pub control_rotation: Option<[f64; 4]>,
}

/// A part the server simulates: its Nova definition, with the title and
/// attach nodes KSP has for the part it names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartDef {
    /// What KSP measured of the part's actuators; empty until it says.
    pub geometry: ActuatorGeometry,
    /// KSP's name for the part (`AvailablePart.name`).
    pub name: String,
    /// From KSP's config; the name where no config was read.
    pub title: String,
    /// The definition file, for messages.
    pub file: String,
    /// Where the part sits in the editor's tree: the keys of its category,
    /// section and any subsection, joined by `.` (`avionics.communication`,
    /// `propulsion.vacuum.hydrolox`). Always a declared section with no
    /// subsections, or a subsection ([`crate::defs`], groups.toml).
    pub group: String,
    /// Provisional values standing in for a part of Nova's own.
    pub stand_in: bool,
    /// kg.
    pub dry_mass: f64,
    /// Stack and dock nodes, in KSP's order: the index is KSP's index into
    /// `Part.attachNodes`, which is what `nova.v1.Attachment` holds. Empty
    /// where KSP has not said and nothing was extracted.
    pub attach_nodes: Vec<AttachNode>,
    pub surface_node: Option<AttachNode>,
    /// For each variant that moves a node: the whole list under it.
    pub variant_nodes: BTreeMap<String, Vec<AttachNode>>,
    /// The prefab's bounding box, `(min, max)` in the part's axes, metres,
    /// as KSP reports it; `None` where KSP has not said or the part is
    /// procedural (its prefab's box is not its shape's).
    pub bounds: Option<([f64; 3], [f64; 3])>,
    /// A command part: the vessel can be controlled from it.
    pub command: bool,
    pub engine: Option<EngineDef>,
    /// Default loadout: one tank volume, these tanks, all full.
    pub tanks: Vec<TankDef>,
    /// The volume the tanks divide, where the definition gives one.
    pub tank_volume: Option<TankVolumeDef>,
    /// The part's seats, in the order of its definition's tables: a seat is
    /// addressed by its index here (CREW-8).
    pub seats: Vec<SeatDef>,
    /// Components the definition declares that the server does not
    /// simulate yet, by table name, as written ([`crate::defs`]). The part
    /// is simulated without them.
    pub inert: BTreeMap<String, toml::Value>,
    /// Attributes of simulated components that are read and checked but
    /// that nothing acts on yet, by path (`engine.gimbal`), as written.
    pub unused: BTreeMap<String, toml::Value>,
    /// Joules.
    pub battery: Option<f64>,
    /// The most a battery charges or discharges at, watts: its definition's
    /// (power.md POW-4); `None`: no limit.
    pub battery_max_rate: Option<f64>,
    /// Constant electrical load, watts (a probe core's avionics).
    pub load_watts: f64,
    /// A load the player switches on in flight to exercise the bus, watts
    /// (power.md POW-21); zero for none.
    pub test_load_watts: f64,
    /// Constant electrical generation, watts (an RTG: its output when new).
    pub generator_watts: f64,
    /// An RTG's half-life, seconds: its output falls in steps (POW-13).
    pub rtg_half_life: Option<f64>,
    /// An RTG's heat and how it sheds it (POW-67, thermal.md THERM-4).
    pub rtg_heat: Option<RtgHeatDef>,
    /// A radiator (thermal.md THERM-2, THERM-3).
    pub radiator: Option<RadiatorDef>,
    /// An evaporator (thermal.md THERM-8).
    pub evaporator: Option<EvaporatorDef>,
    /// A probe core's store of commands (command.md CMD-1).
    pub probe: Option<ProbeDef>,
    /// RCS nozzles (control.md).
    pub rcs: Option<RcsDef>,
    /// A reaction wheel (control.md).
    pub wheel: Option<WheelDef>,
    /// Where science files are kept, bytes (science.md SCI-2).
    pub data_storage_bytes: Option<f64>,
    /// A thermometer and what it draws while it observes, watts (SCI-4).
    pub thermometer_watts: Option<f64>,
    /// A solar panel (POW-10 to POW-12).
    pub solar: Option<SolarDef>,
    /// A light's constant draw, watts (POW-23); zero for none.
    pub light_watts: f64,
    /// A communications antenna (COMM-2).
    pub antenna: Option<AntennaDef>,
    pub fuel_cell: Option<FuelCellDef>,
    pub decoupler: Option<DecouplerDef>,
    /// A procedural part: the dimensions the player sets, their ranges and
    /// defaults ([`crate::shape`]). Its attach nodes are the shape's.
    pub shape: Option<crate::shape::ShapeDef>,
    /// A lifting panel (aero.md AERO-10 to AERO-12).
    pub wing: Option<WingDef>,
    /// A landing leg (landing-legs.md).
    pub leg: Option<LandingLegDef>,
    /// A parachute (aero.md AERO-16).
    pub parachute: Option<ParachuteDef>,
    /// The part's shape for the air, in its own axes, by state ([`crate::meshes`]):
    /// what KSP reported of its meshes, else what its `PART` config
    /// assembles to. An empty entry: KSP's report left the part with no
    /// shape in that state, which no other state stands in for
    /// ([`Catalog::shape`]). A procedural part's
    /// shape is its dimensions' ([`crate::shape::aero_mesh`]), never this.
    pub shapes: BTreeMap<ShapeKey, Arc<PartShape>>,
    /// The part's colliders for the physics, by state, each in its own axes
    /// ([`crate::meshes::colliders`]): from the same report or config as
    /// `shapes`, independent of FAR's choice for the air. An empty entry:
    /// no collider in that state (the part does not collide).
    pub colliders: BTreeMap<ShapeKey, Arc<Vec<PartShape>>>,
    /// What the part stands: its joints' strength and its crash tolerance
    /// (`[structure]`; architecture.md D34).
    pub structure: StructureDef,
}

/// A part's strength, stock's figures transcribed into its definition
/// (architecture.md D34, §5.6): the joint rule in `nova_physics::loads`
/// takes the weaker of a joint's two parts' as the least it stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StructureDef {
    /// Stock's `breakingForce`, kN as KSP reads it (before PhysX's ×50).
    pub breaking_force_kn: f64,
    /// Stock's `breakingTorque`, kN·m as KSP reads it.
    pub breaking_torque_knm: f64,
    /// Stock's `crashTolerance`: the fastest contact the part survives, m/s.
    pub crash_tolerance_m_s: f64,
}

/// A wing panel's planform, in the part's axes: the panel lies in the
/// part's X–Y plane, span along its −X, leading edge toward +Y
/// (aero.md AERO-10). The section's thickness is not used: the wing model
/// has a fixed 4.8 % section.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WingDef {
    /// Root to tip, metres.
    pub span_m: f64,
    pub root_chord_m: f64,
    /// Zero for a pointed tip.
    pub tip_chord_m: f64,
    /// Of the quarter-chord line, degrees; negative is swept forward.
    pub sweep_deg: f64,
    /// Of the chord to the part's Y axis, about the span, degrees.
    pub incidence_deg: f64,
    /// The root chord's middle, part axes, metres.
    pub root_offset_m: [f64; 3],
}

/// A parachute: a canopy's drag, and when it opens (aero.md AERO-16).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParachuteDef {
    /// It semi-deploys, once armed, in air at this pressure or more.
    pub min_pressure_atm: f64,
    /// It deploys fully below this height above the ground or the sea
    /// beneath it, metres.
    pub deploy_altitude_m: f64,
    /// Fully deployed.
    pub canopy_area_m2: f64,
    pub drag_coefficient: f64,
    /// The share of the full drag it makes semi-deployed, in (0, 1].
    pub semi_deployed_fraction: f64,
    /// Seconds each opening takes: to semi-deployed, and to full.
    pub deploy_s: f64,
    /// Out (semi or fully deployed) above this dynamic pressure, pascals,
    /// it breaks off (AERO-17); `None` for no limit.
    pub max_deploy_q_pa: Option<f64>,
    /// Animations and the transform KSP poses to draw the canopy; empty
    /// where the definition names none. The canopy's object is also left
    /// out of the part's shape (aero Decision 14).
    pub semi_animation: String,
    pub full_animation: String,
    pub canopy_transform: String,
}

/// What a seat faces (CREW-8).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Console {
    /// Flight Controls.
    Flight,
    /// An Engineering Console. Declared; it has no effect yet.
    Engineering,
    /// A Remote Console: commands for other craft, over the network.
    Remote,
}

impl Console {
    /// The value of `console` in a definition.
    pub fn key(self) -> &'static str {
        match self {
            Console::Flight => "flight",
            Console::Engineering => "engineering",
            Console::Remote => "remote",
        }
    }

    /// The title a new part's seat at this console is given.
    pub fn default_title(self) -> &'static str {
        match self {
            Console::Flight | Console::Remote => "Pilot",
            Console::Engineering => "Engineer",
        }
    }
}

/// One seat of a crewed part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeatDef {
    /// `None`: a plain seat.
    pub console: Option<Console>,
    /// What a pilot at a Remote Console sends, bytes per second; 0 for any
    /// other seat.
    pub remote_command_bytes_per_s: f64,
}

/// An RTG's decay heat and its own thermal mass (thermal.md THERM-4).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RtgHeatDef {
    /// Heat when new, watts, before what becomes electricity; it decays as
    /// the electrical output does (POW-67).
    pub thermal_w: f64,
    /// The temperature its heat cannot raise it above, °C: excess heat is
    /// lost at it.
    pub max_temp_c: f64,
    /// Joules per kelvin.
    pub thermal_mass_j_per_k: f64,
    /// The most heat it passes to the vessel's radiators, watts.
    pub max_heat_out_w: f64,
    /// What it sheds by itself, watts, in vacuum and at one atmosphere.
    pub vacuum_rejection_w: f64,
    pub atm_rejection_w: f64,
}

impl RtgHeatDef {
    /// Waste heat when new: decay heat less the electricity made of it.
    pub fn waste_w(&self, electric_w: f64) -> f64 {
        (self.thermal_w - electric_w).max(0.0)
    }
    /// The heat its buffer holds at its temperature limit, joules.
    pub fn capacity_j(&self) -> f64 {
        self.thermal_mass_j_per_k * self.max_temp_c
    }
}

/// A probe core's store of commands (command.md CMD-1 to CMD-4).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProbeDef {
    pub capacity_bytes: f64,
    /// Lost all the time, bytes a second.
    pub decay_bytes_per_s: f64,
    /// The most it takes from the network, bytes a second.
    pub receive_bytes_per_s: f64,
    /// What a whole unit of control input costs: a full throttle change.
    pub input_cost_bytes: f64,
}

/// A radiator (thermal.md THERM-2, THERM-3).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadiatorDef {
    /// The most heat it rejects, watts, in vacuum and at one atmosphere.
    pub vacuum_w: f64,
    pub atm_w: f64,
    /// Watts of electricity its pump draws per watt rejected.
    pub pump_w_per_w: f64,
    /// A radiator that unfolds; `None` for a fixed panel, always out.
    pub deploy: Option<DeployDef>,
    /// Which of its sides the sun can fall on.
    pub faces: Faces,
    /// Which way its face looks, a unit vector in the part's own axes, from
    /// the box KSP reports ([`crate::thermal::facing`]). `None` for a
    /// folding one and until KSP has said: sunlight costs it nothing.
    pub normal: Option<[f64; 3]>,
}

impl RadiatorDef {
    /// What its pump draws with the radiator at full, watts: at the greater
    /// of its two figures (POW-24, POW-28).
    pub fn pump_w(&self) -> f64 {
        self.pump_w_per_w * self.vacuum_w.max(self.atm_w)
    }
}

/// A part that boils coolant overboard (thermal.md THERM-8).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct EvaporatorDef {
    /// The most heat it takes off the heat bus, watts.
    pub cooling_w: f64,
}

/// A communications antenna as its definition and KSP describe it (COMM-2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AntennaDef {
    /// Transmit power, watts — both the link budget and the antenna's local
    /// electrical draw while relaying or originating (COMM-5, COMM-6).
    pub tx_power_w: f64,
    /// Dimensionless antenna gain.
    pub gain: f64,
    /// Hardware ceiling on data rate, bits per second.
    pub max_rate_bps: f64,
    /// Design distance, metres.
    pub ref_distance_m: f64,
    /// An antenna that unfolds; `None` for a fixed or internal one (COMM-3).
    pub deploy: Option<DeployDef>,
}

/// A solar panel as its definition and KSP describe it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SolarDef {
    /// In full sun, watts.
    pub watts: f64,
    /// It turns about an axis to face the sun as well as it can.
    pub tracking: bool,
    /// The model transform that must see the sun (as written; the old
    /// design measured a tracking panel's axis on [`TRACKING_PIVOT`]).
    pub sun_transform: String,
    /// A panel that unfolds; `None` for a fixed one.
    pub deploy: Option<DeployDef>,
    /// From KSP: in the part's own axes, the face of a fixed panel or the
    /// axis a tracking panel turns about (`ReportPartGeometry`). `None`
    /// until KSP has said. The zero vector where the model has no such
    /// transform, as the old design took it.
    pub axis: Option<[f64; 3]>,
}

/// A landing leg (landing-legs.md): its motor, its strut's suspension and
/// its strength.
#[derive(Clone, Debug, PartialEq)]
pub struct LandingLegDef {
    pub deploy: DeployDef,
    pub motor_power_w: f64,
    /// The whole way, unloaded and at full power (LEG-2).
    pub deploy_s: f64,
    /// The load along the leg its motor stalls at (LEG-4).
    pub lift_n: f64,
    pub travel_m: f64,
    pub preload_n: f64,
    pub spring_n_per_m: f64,
    pub damping_in_n_s_per_m: f64,
    pub damping_out_n_s_per_m: f64,
    pub strength_n: f64,
    pub stop_m: f64,
    /// From KSP's model (`PartGeometry.leg`): until it says, the leg moves
    /// and bears as a solid part.
    pub geometry: Option<Arc<LegGeometry>>,
}

impl LandingLegDef {
    /// The weight a leg is for: two thirds of its preload (LEG-12), so
    /// that a craft standing on it leans on something stiff.
    pub fn rated_load_n(&self) -> f64 {
        self.preload_n * 2.0 / 3.0
    }
}

/// Where a leg's strut is on its part, part axes (KSP's).
#[derive(Clone, Debug, PartialEq)]
pub struct LegGeometry {
    /// What the foot turns about, the leg fully out, and how far below it
    /// the sole of a level foot is, m.
    pub foot: [f64; 3],
    pub sole: f64,
    /// The way the strut is pushed in, unit.
    pub axis: [f64; 3],
    /// How far up the axis the foot is from there, m, at even shares of the
    /// leg's way, the last (0) fully out; it never grows.
    drawn: Vec<f64>,
    /// The first share at which the foot is on its axis.
    from: f64,
}

impl LegGeometry {
    /// `drawn` as KSP reports it: negative where the foot is off its axis.
    pub fn new(foot: [f64; 3], sole: f64, axis: [f64; 3], drawn: &[f64]) -> Result<LegGeometry, String> {
        let size = axis.iter().map(|x| x * x).sum::<f64>().sqrt();
        if !(foot.iter().chain(&axis).chain(drawn).chain([&sole]).all(|x| x.is_finite() && x.abs() < 1e3)) {
            return Err("a value that is not a number".into());
        }
        if !(size > 0.5) || drawn.len() < 2 || drawn.len() > 4096 {
            return Err("no axis, or no way out".into());
        }
        let mut drawn = drawn.to_vec();
        *drawn.last_mut().expect("two at least") = 0.0;
        let first = drawn.iter().rposition(|d| *d < 0.0).map_or(0, |i| i + 1);
        for i in (first..drawn.len() - 1).rev() {
            drawn[i] = drawn[i].max(drawn[i + 1]);
        }
        let from = first as f64 / (drawn.len() - 1) as f64;
        Ok(LegGeometry { foot, sole: sole.max(0.0), axis: axis.map(|x| x / size), drawn, from })
    }

    /// How far the strut of a leg `position` of its way out is up its axis
    /// with no load; `None` while it swings (LEG-3).
    pub fn drawn_at(&self, position: f64) -> Option<f64> {
        if position < self.from {
            return None;
        }
        let x = position.clamp(0.0, 1.0) * (self.drawn.len() - 1) as f64;
        let i = (x as usize).min(self.drawn.len() - 2);
        Some(self.drawn[i] + (self.drawn[i + 1] - self.drawn[i]) * (x - i as f64)).map(|d| d.max(0.0))
    }

    /// How far the strut slides for a whole way at the pace it has at
    /// `position`, m.
    pub fn slide_at(&self, position: f64) -> f64 {
        let last = (self.drawn.len() - 1) as f64;
        let i = ((position.clamp(0.0, 1.0) * last) as usize).min(self.drawn.len() - 2);
        (self.drawn[i] - self.drawn[i + 1]).max(0.0) * last
    }
}

/// The unfolding of a panel, a radiator, an antenna or a landing leg.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeployDef {
    /// The model's animation, by name.
    pub animation: String,
    /// It can be folded again in flight.
    pub retractable: bool,
    /// From KSP: how long the animation takes, seconds (`None` until KSP
    /// has said; zero where the model has no animation, which unfolds the
    /// part at once, as the old design did). A landing leg's is its
    /// definition's.
    pub seconds: Option<f64>,
}

/// The transform whose up axis a tracking panel turns about: the old
/// design's `NovaSolarModule.pivotName`, which no part's configuration set.
pub const TRACKING_PIVOT: &str = "sunPivot";

/// A fuel cell's own store of reactants (POW-16): mixed litres, refilled
/// from the tanks when it falls to [`MANIFOLD_REFILL_BELOW`] of its
/// capacity until it is full.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ManifoldDef {
    pub capacity: f64,
    /// Litres per second of mix, drawn in the reactants' proportions.
    pub refill_rate: f64,
}

/// The old design's `Accumulator.RefillOnFraction`; it refilled to full
/// (`RefillOffFraction` 1.00).
pub const MANIFOLD_REFILL_BELOW: f64 = 0.10;

/// A tripped antenna resets automatically once total battery charge rises to
/// this share of capacity and the bus can sustain its draw (COMM-7).
pub const ANTENNA_RECOVERY_FRACTION: f64 = 0.20;

impl PartDef {
    /// The stack or dock node with this id, and its index.
    pub fn node(&self, id: &str) -> Option<(usize, &AttachNode)> {
        self.attach_nodes.iter().enumerate().find(|(_, n)| n.id == id)
    }

    /// Its shape in a state: that state's, else (no report for that state)
    /// its `Fixed` one. `None`: no shape in that state (KSP's report left
    /// it empty, or there is no `Fixed` shape to stand in).
    pub fn shape(&self, key: ShapeKey) -> Option<&Arc<PartShape>> {
        self.shapes.get(&key).or_else(|| self.shapes.get(&ShapeKey::Fixed)).filter(|s| !s.is_empty())
    }

    /// Its colliders in a state: that state's, else (no report for that
    /// state) its `Fixed` ones. Empty: it does not collide.
    pub fn colliders(&self, key: ShapeKey) -> &[PartShape] {
        self.colliders.get(&key).or_else(|| self.colliders.get(&ShapeKey::Fixed)).map_or(&[], |c| c.as_slice())
    }

    /// It has a deploy animation (a panel, a folding radiator, an antenna
    /// that unfolds): its shape is `Folded` or `Extended`, never `Fixed`
    /// (aero Decision 12). A landing leg's does too.
    pub fn deployable(&self) -> bool {
        self.panel_deploy().is_some() || self.antenna_deploy().is_some() || self.leg.is_some()
    }

    /// The deploy animation of its solar panel or folding radiator.
    pub fn panel_deploy(&self) -> Option<&DeployDef> {
        self.solar.as_ref().and_then(|s| s.deploy.as_ref()).or(self.radiator.as_ref().and_then(|r| r.deploy.as_ref()))
    }

    /// The deploy animation of its antenna.
    pub fn antenna_deploy(&self) -> Option<&DeployDef> {
        self.antenna.as_ref().and_then(|a| a.deploy.as_ref())
    }

    /// KSP's model has something to say of how it faces the sun or unfolds
    /// ([`Self::set_solar_geometry`]): a solar panel, a folding radiator or
    /// a deployable antenna. How long a landing leg takes is its
    /// definition's.
    pub fn measured_unfolding(&self) -> bool {
        self.solar.is_some() || self.panel_deploy().is_some() || self.antenna_deploy().is_some()
    }

    /// Take the sun axis of its panel and the length of its deploy
    /// animation, s, as KSP measured them.
    fn set_solar_geometry(&mut self, axis: [f64; 3], deploy_seconds: f64) {
        if let Some(solar) = self.solar.as_mut() {
            solar.axis = Some(axis);
        }
        let panel = self.solar.as_mut().and_then(|s| s.deploy.as_mut());
        let radiator = self.radiator.as_mut().and_then(|r| r.deploy.as_mut());
        let antenna = self.antenna.as_mut().and_then(|a| a.deploy.as_mut());
        for deploy in [panel, radiator, antenna].into_iter().flatten() {
            deploy.seconds = Some(deploy_seconds);
        }
    }
}

/// Whether parts with these definitions have something to command them
/// from ([`crate::world::has_command_hardware`]), whoever is aboard: the
/// voxel budget of a vessel's aerodynamic model, for a vessel in flight
/// ([`crate::aero::vessel_shape`]) and for the editor's document
/// ([`crate::aero::doc_shape`]) alike, so that the two build the same model.
pub fn has_command_part<'a>(defs: impl IntoIterator<Item = Option<&'a PartDef>>) -> bool {
    defs.into_iter().any(|d| d.is_some_and(crate::world::has_command_hardware))
}

/// A fuel cell on a two-level controller: it starts when the vessel's
/// batteries together fall to `start_below` of what they hold and stops
/// when they rise to `stop_above` (POW-15); on a vessel with no battery it
/// runs all the time.
#[derive(Clone, Debug, PartialEq)]
pub struct FuelCellDef {
    /// Electrical output at full activity, watts.
    pub watts: f64,
    /// Heat it gives off at full activity, watts, for the vessel's cooling
    /// to take (POW-14).
    pub waste_heat_w: f64,
    /// Reactants and their consumption at full activity, litres per second.
    pub reactants: Vec<(String, f64)>,
    pub start_below: f64,
    pub stop_above: f64,
    /// Its own store of reactants; `None`: it draws on the tanks directly.
    pub manifold: Option<ManifoldDef>,
}

/// A battery raises its low-charge alarm when it falls to this fraction of
/// its capacity, and clears it when it has risen back to [`BATTERY_OK`].
pub const BATTERY_LOW: f64 = 0.10;
pub const BATTERY_OK: f64 = 0.15;

/// Charge gauges (POW-8): a battery, or the vessel's batteries together,
/// below this fraction of capacity is a caution, and below
/// [`GAUGE_ALERT`] an alert (the old UI's `SegmentGauge`).
pub const GAUGE_CAUTION: f64 = 0.30;
pub const GAUGE_ALERT: f64 = 0.10;

/// What an RTG gives at `ut`, as a fraction of its output when new, and
/// when that next changes (POW-13): steps of 0.1 % of its output, one
/// every `half_life × log2(1 / 0.999)`, counted from `since` (the old
/// design's `Rtg.DecayFactor`, `StepDurationSeconds`). Before `since` it
/// is new.
pub fn rtg_decay(half_life: f64, since: f64, ut: f64) -> (f64, f64) {
    let step = rtg_step_seconds(half_life);
    if !(step > 0.0 && step.is_finite()) || !(ut > since) {
        return (1.0, if step > 0.0 && step.is_finite() { since + step } else { f64::INFINITY });
    }
    let mut k = ((ut - since) / step).floor();
    // The boundary is `since + k·step`, computed the same way wherever it
    // is asked for, so that at a boundary the step has been taken.
    if since + (k + 1.0) * step <= ut {
        k += 1.0;
    }
    (RTG_STEP_KEEP.powf(k), since + (k + 1.0) * step)
}

/// What one step of an RTG's decay keeps of its output.
pub const RTG_STEP_KEEP: f64 = 0.999;

/// Seconds between two steps of an RTG's decay.
pub fn rtg_step_seconds(half_life: f64) -> f64 {
    half_life * (1.0 / RTG_STEP_KEEP).ln() / std::f64::consts::LN_2
}

/// The length of a Kerbin year, seconds: the old power view's unit for an
/// RTG's expected loss (`PartFormatter.KerbinYearSeconds`).
pub const KERBIN_YEAR_SECONDS: f64 = 9_203_545.0;

/// One part of a craft.
#[derive(Clone, Debug, PartialEq)]
pub struct CraftPart {
    pub part: String,
    /// Index of the parent within the craft; `None` for the root.
    pub parent: Option<usize>,
    /// Index into the firing order (0 fires first); `None` if not staged.
    pub stage: Option<usize>,
    /// Stages this part's tanks are marked as also feeding (see
    /// [`crate::world::Part::feeds`]).
    pub feeds: Vec<i32>,
    /// Where the part sits; the server carries it for the client.
    pub placement: Placement,
    /// How the craft divides the part's tank volume, where that is not the
    /// definition's default loadout: what the editor's tank configuration
    /// will state, each tank filled to its `amount`.
    pub tanks: Option<Vec<TankDef>>,
    /// Antenna relay mode at launch (COMM-4, COMM-18).
    pub antenna_relay: bool,
    /// A landing leg is out at launch (EDIT-38).
    pub legs_extended: bool,
    /// A procedural part's dimensions, by key: those the craft sets; the
    /// rest are its definition's defaults ([`crate::shape`]).
    pub shape: crate::shape::ShapeValues,
    /// Each seat's title, one per seat of the definition in seat order;
    /// empty is untitled (CREW-13). A craft made outside a
    /// document gives a new part's ([`crate::craft::default_seat_titles`]).
    pub seat_titles: Vec<String>,
    /// Where the part comes from, as the Launch dialog names it (CREW-2):
    /// the craft (0 the launcher, n payload slot n-1)
    /// and the part's id in that craft's document or file; a fixture's
    /// part, its index + 1.
    pub source: (u32, crate::world::PartId),
}

impl CraftPart {
    /// Its seats' titles at launch: the craft's
    /// ([`crate::craft::normalise_seat_titles`]), or a new part's where the
    /// craft never titled any (a fixture's or a test's, an empty list).
    pub fn launch_seat_titles(&self, def: &PartDef) -> Vec<String> {
        if self.seat_titles.is_empty() {
            crate::craft::default_seat_titles(def)
        } else {
            crate::craft::normalise_seat_titles(def, &self.seat_titles)
        }
    }

    /// The tanks a part of this definition is launched with: the craft's,
    /// or the definition's default loadout where the craft says nothing.
    pub fn launch_tanks<'a>(&'a self, def: &'a PartDef) -> &'a [TankDef] {
        self.tanks.as_deref().unwrap_or(&def.tanks)
    }
}

/// A part's rest pose and how it is attached to its parent
/// (`nova.v1.PartStructure`), in KSP's part axes. It is part of the
/// structure, and so of the structure hash, and is handed to the client in
/// every definition. The server reads it for one thing: where the root of a
/// vessel it has just separated is ([`crate::world::separated_kinematics`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placement {
    pub org_pos: Option<pb::Vec3>,
    pub org_rot: Option<pb::Quat>,
    pub attachment: Option<pb::Attachment>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CraftDef {
    pub name: String,
    pub title: String,
    pub parts: Vec<CraftPart>,
    /// Height of the root part's origin above the craft's lowest point, m.
    pub root_height: f64,
}

/// Where `Launch` puts a craft.
#[derive(Clone, Debug, PartialEq)]
pub struct LaunchSite {
    pub name: String,
    pub body: u32,
    /// Radians.
    pub latitude: f64,
    pub longitude: f64,
    /// Of the ground, metres above the body's radius.
    pub altitude: f64,
}

/// A node of the editor's tree of parts, as groups.toml declares it: a
/// category, a section of one, or a subsection of a section. `key` is the
/// node's own; a part names the path of keys down to its node.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupNode {
    pub key: String,
    pub title: String,
    /// In the order declared.
    pub children: Vec<GroupNode>,
}

/// What KSP's own config says about a part.
#[derive(Clone, Debug, PartialEq)]
struct ConfigPart {
    title: String,
}

/// Each defined part's `Fixed` shape as its `PART` config assembles, what
/// was wrong with it, and its colliders ([`config_shapes`]).
type ConfigShapes = BTreeMap<String, (Option<Arc<PartShape>>, Vec<String>, Arc<Vec<PartShape>>)>;

/// The meshes asked of KSP with `SendMeshes` since its install report, by
/// part, state and placement: one asked for again is no mesh.
type AskedMeshes = BTreeSet<(String, ShapeKey, u32)>;

/// What a catalogue was built from, in order (the black box's journal,
/// [`Catalog::sources`]). Shared, not copied, by a clone: the core clones
/// the catalogue for every geometry report.
#[derive(Clone, Default)]
struct Sources {
    definitions: Arc<Vec<SourceFile>>,
    /// KSP's `PART` config files, path and bytes; `None`: none were read.
    configs: Option<Arc<Vec<(String, Vec<u8>)>>>,
    /// The directories that could not be read ([`Catalog::from_dirs_keeping`]).
    unreadable: Vec<String>,
    /// [`Catalog::config_shapes`] as built, before any report replaced one.
    config_shapes: Arc<ConfigShapes>,
    /// KSP's reports taken, in order.
    changes: Vec<Arc<pj::CatalogChange>>,
}

/// Said in outline: a catalogue's own fields say what came of its sources.
impl std::fmt::Debug for Sources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sources")
            .field("definitions", &self.definitions.len())
            .field("configs", &self.configs.as_ref().map(|c| c.len()))
            .field("unreadable", &self.unreadable)
            .field("config_shapes", &self.config_shapes.len())
            .field("changes", &self.changes.len())
            .finish()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// The editor's tree of parts: the categories, in the order declared.
    pub groups: Vec<GroupNode>,
    resources: BTreeMap<String, Arc<ResourceDef>>,
    /// Each body's air, by body name.
    atmospheres: BTreeMap<String, nova_sim::Atmosphere>,
    /// The file each atmosphere was read from, by body name, for warnings.
    atmosphere_files: BTreeMap<String, String>,
    /// The parts in use: every sound definition whose part exists.
    parts: BTreeMap<String, Arc<PartDef>>,
    crafts: BTreeMap<String, Arc<CraftDef>>,
    sites: Vec<LaunchSite>,

    /// Every sound part definition read, as the file gives it.
    definitions: Vec<PartDef>,
    /// Attach nodes extracted from a KSP earlier, by part name.
    extracted: BTreeMap<String, NodeSet>,
    /// KSP's `PART` configs, by part name. `None`: none were read.
    configs: Option<BTreeMap<String, ConfigPart>>,
    /// What a connected KSP reported: its parts and their attach nodes.
    reported: Option<BTreeMap<String, NodeSet>>,
    /// What KSP's models say of solar panels, folding radiators and
    /// deployable antennas: a panel's axis, in part axes, and how long the
    /// deploy animation takes (`ReportPartGeometry`).
    solar_geometry: BTreeMap<String, ([f64; 3], f64)>,
    /// Each defined part's `Fixed` shape as its `PART` config assembles
    /// ([`crate::meshes::assemble_from_config`]), and what was wrong with it.
    config_shapes: ConfigShapes,
    /// The shapes KSP reported, by part and state ([`Self::set_part_meshes`]);
    /// an empty one: KSP has no mesh for the part in that state.
    reported_shapes: BTreeMap<String, BTreeMap<ShapeKey, Arc<PartShape>>>,
    /// The colliders KSP reported, by part and state.
    reported_colliders: BTreeMap<String, BTreeMap<ShapeKey, Arc<Vec<PartShape>>>>,
    /// What KSP's models say of actuators (`ReportPartGeometry`), by part.
    actuator_geometry: BTreeMap<String, ActuatorGeometry>,
    /// What KSP's models say of landing legs, by part.
    leg_geometry: BTreeMap<String, Arc<LegGeometry>>,

    /// What a kerbal weighs, kg (`Crew/kerbal.toml`); `None` when no file
    /// says.
    kerbal_mass: Option<f64>,

    /// What is wrong with the definition files. Not empty: no game starts.
    problems: Vec<String>,
    /// Definitions that are not in use because their part does not exist,
    /// then what is wrong with the shapes of the parts in use, and a
    /// kerbal's mass that no file gives.
    warnings: Vec<String>,
    /// How many definitions are not in use.
    not_in_use: usize,
    /// Where it was read from, for messages.
    origin: String,
    /// The meshes asked of KSP since its install report.
    asked_meshes: AskedMeshes,
    /// What it was built from.
    sources: Sources,
}

impl Catalog {
    pub fn resource(&self, name: &str) -> Option<&ResourceDef> {
        self.resources.get(name).map(Arc::as_ref)
    }

    /// Each body's air, by body name: the definition files' `Bodies/`.
    pub fn atmospheres(&self) -> &BTreeMap<String, nova_sim::Atmosphere> {
        &self.atmospheres
    }

    /// Take what KSP's model says of a solar panel, folding radiator or
    /// deployable antenna: the sun axis (panels) and how long the deploy
    /// animation takes. Returns whether the part is one of them.
    pub fn set_solar_geometry(&mut self, name: &str, axis: [f64; 3], deploy_seconds: f64) -> bool {
        let Some(part) = self.parts.get(name).filter(|p| p.measured_unfolding()) else {
            return false;
        };
        let mut part = PartDef::clone(part);
        part.set_solar_geometry(axis, deploy_seconds);
        self.solar_geometry.insert(name.to_string(), (axis, deploy_seconds));
        self.parts.insert(name.to_string(), Arc::new(part));
        true
    }

    /// Take what KSP reported of a part's meshes in one state, resolved to
    /// triangles: from here on the part's shape in that state is FAR's
    /// choice of them ([`crate::meshes::choose`]), not what its config
    /// assembles to. `Ok(false)` for a part that is not simulated; `Err`
    /// (nothing changed) for meshes over Decision 19's limit, naming the
    /// part by title.
    pub fn set_part_meshes(&mut self, name: &str, key: ShapeKey, meshes: &[Resolved]) -> Result<bool, String> {
        let Some(part) = self.parts.get(name) else { return Ok(false) };
        let shape = Arc::new(crate::meshes::choose(meshes).map_err(|e| format!("{}: {e}", part.title))?);
        self.reported_shapes.entry(name.to_string()).or_default().insert(key, shape.clone());
        let colliders = Arc::new(crate::meshes::colliders(meshes));
        self.reported_colliders.entry(name.to_string()).or_default().insert(key, colliders.clone());
        let mut part = PartDef::clone(part);
        part.colliders.insert(key, colliders);
        if key == ShapeKey::Fixed {
            // KSP's word replaces the config's, warnings and all.
            part.shapes.remove(&ShapeKey::Fixed);
            self.config_shapes.remove(name);
        }
        // Kept when empty: no shape in that state, not the `Fixed` one.
        part.shapes.insert(key, shape);
        self.parts.insert(name.to_string(), Arc::new(part));
        Ok(true)
    }

    /// A part's shape in a state: that state's, else (no report for that
    /// state) its `Fixed` one. `None`: the part is not simulated, or has no
    /// shape in that state (KSP's report left it empty, or there is no
    /// `Fixed` shape to stand in).
    pub fn shape(&self, name: &str, key: ShapeKey) -> Option<&Arc<PartShape>> {
        self.parts.get(name)?.shape(key)
    }

    /// Whether the part's shape in this state is the one KSP reported
    /// ([`Self::set_part_meshes`]), not the one its config assembles to.
    pub fn shape_reported(&self, name: &str, key: ShapeKey) -> bool {
        self.reported_shapes.get(name).is_some_and(|s| s.contains_key(&key))
    }

    /// Take what KSP's model says of a part's actuators. Returns whether
    /// the catalogue has the part.
    pub fn set_actuator_geometry(&mut self, name: &str, g: ActuatorGeometry) -> bool {
        let Some(part) = self.parts.get(name) else {
            return false;
        };
        let mut part = PartDef::clone(part);
        part.geometry = g.clone();
        self.actuator_geometry.insert(name.to_string(), g);
        self.parts.insert(name.to_string(), Arc::new(part));
        true
    }

    /// What one kerbal adds to the part they sit in, kg (crew.md CREW-16):
    /// Nova's data, or nothing if no file gives it.
    pub fn kerbal_mass_kg(&self) -> f64 {
        self.kerbal_mass.unwrap_or(0.0)
    }

    /// The simulated part with this KSP name.
    pub fn part(&self, name: &str) -> Option<&Arc<PartDef>> {
        self.parts.get(name)
    }

    #[doc(hidden)]
    pub fn insert_part_for_test(&mut self, def: Arc<PartDef>) {
        self.parts.insert(def.name.clone(), def);
    }

    /// What to call a part where a player will read it: the definition's
    /// title, else the title KSP's config gives the part, else its name.
    pub fn title_of(&self, name: &str) -> String {
        if let Some(def) = self.parts.get(name) {
            return def.title.clone();
        }
        self.configs.as_ref().and_then(|c| c.get(name)).map_or_else(|| name.to_string(), |c| c.title.clone())
    }

    pub fn craft(&self, name: &str) -> Option<&Arc<CraftDef>> {
        self.crafts.get(name)
    }

    /// The parts the server simulates.
    pub fn parts(&self) -> impl Iterator<Item = &Arc<PartDef>> {
        self.parts.values()
    }

    pub fn resources(&self) -> impl Iterator<Item = &Arc<ResourceDef>> {
        self.resources.values()
    }

    pub fn crafts(&self) -> impl Iterator<Item = &Arc<CraftDef>> {
        self.crafts.values()
    }

    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// How many definitions are not in use because their part does not
    /// exist (each one of [`Self::warnings`]).
    pub fn not_in_use(&self) -> usize {
        self.not_in_use
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Whether a connected KSP has said what it loaded.
    pub fn reported(&self) -> bool {
        self.reported.is_some()
    }

    /// The site with this name, or the first one: an unknown name launches
    /// from the default site.
    /// Every launch site, in the order KSP reported them.
    pub fn sites(&self) -> &[LaunchSite] {
        &self.sites
    }

    pub fn site(&self, name: &str) -> Option<&LaunchSite> {
        self.sites.iter().find(|s| s.name == name).or(self.sites.first())
    }

    /// A craft for a test to launch by name.
    pub fn insert_craft_for_test(&mut self, craft: CraftDef) {
        self.insert_craft(craft);
    }

    pub(crate) fn insert_craft(&mut self, mut craft: CraftDef) {
        // A fixture's parts are named by their place in it.
        for (i, p) in craft.parts.iter_mut().enumerate() {
            p.source = (0, i as crate::world::PartId + 1);
        }
        self.crafts.insert(craft.name.clone(), Arc::new(craft));
    }

    /// The catalogue of a set of definition files and, if any were read,
    /// KSP's config files. Never fails: what is wrong is in
    /// [`Self::problems`]. Launch sites are the fixture's until KSP reports
    /// its own.
    pub fn from_sources(configs: Option<&[ksp_cfg::File]>, definitions: &[SourceFile], origin: &str) -> Catalog {
        Catalog::from_sources_with(configs, definitions, origin, |files, defs| config_shapes(files, defs, &mut MeshLibrary::new(None)))
    }

    /// [`Self::from_sources`], each defined part's `Fixed` shape from
    /// `shapes`: assembled from its `PART` config with the models in a
    /// library, or as a journal recorded them.
    fn from_sources_with(
        configs: Option<&[ksp_cfg::File]>,
        definitions: &[SourceFile],
        origin: &str,
        shapes: impl FnOnce(&[ksp_cfg::File], &[PartDef]) -> ConfigShapes,
    ) -> Catalog {
        let read = defs::read(definitions);
        let mut c = Catalog {
            definitions: read.parts,
            extracted: read.attach_nodes,
            groups: read.groups,
            kerbal_mass: read.kerbal_mass_kg,
            problems: read.problems,
            origin: origin.to_string(),
            ..Default::default()
        };
        for r in read.resources {
            c.resources.insert(r.name.clone(), Arc::new(r));
        }
        for b in read.bodies {
            c.atmosphere_files.insert(b.name.clone(), b.file);
            c.atmospheres.insert(b.name, b.atmosphere);
        }
        c.configs = configs.map(config_parts);
        if let Some(files) = configs {
            c.config_shapes = shapes(files, &c.definitions);
        }
        c.sources = Sources {
            definitions: Arc::new(definitions.to_vec()),
            configs: configs.map(|files| Arc::new(files.iter().map(|f| (f.path.clone(), f.bytes.clone())).collect())),
            unreadable: Vec::new(),
            config_shapes: Arc::new(c.config_shapes.clone()),
            changes: Vec::new(),
        };
        c.sites = fixture_sites();
        c.rebuild();
        c
    }

    /// The catalogue of directories on disk: KSP's GameData (for the `PART`
    /// configs; optional) and Nova's definitions. A directory that cannot
    /// be read is a problem, not a failure.
    pub fn from_dirs(gamedata: Option<&Path>, definitions: &[PathBuf]) -> Catalog {
        Catalog::from_dirs_keeping(gamedata, definitions).0
    }

    /// [`Catalog::from_dirs`], and the model files it read, parsed, for the
    /// network's edge to resolve KSP's reports from without reading them
    /// again (`net::run`).
    pub fn from_dirs_keeping(gamedata: Option<&Path>, definitions: &[PathBuf]) -> (Catalog, MeshLibrary) {
        let mut unreadable = Vec::new();
        let configs = gamedata.and_then(|dir| match ksp_cfg::read_gamedata(dir) {
            Ok(files) => Some(files),
            Err(e) => {
                unreadable.push(format!("cannot read KSP's GameData at {}: {e}", dir.display()));
                None
            }
        });
        let mut sources = Vec::new();
        for dir in definitions {
            // Paths in messages are relative to GameData where the
            // definitions are inside it, as in an install.
            let label = gamedata
                .and_then(|g| dir.strip_prefix(g).ok())
                .map_or_else(|| dir.display().to_string(), |inside| inside.display().to_string());
            match defs::read_dir(dir, &label) {
                Ok(files) => sources.extend(files),
                Err(e) => unreadable.push(format!("cannot read Nova's definitions at {}: {e}", dir.display())),
            }
        }
        let origin = definitions.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ");
        // The models are read from the same GameData; with none, there are
        // no configs to assemble them from either.
        let mut library = MeshLibrary::new(gamedata);
        let mut c = Catalog::from_sources_with(configs.as_deref(), &sources, &origin, |files, defs| config_shapes(files, defs, &mut library));
        c.unreadable(unreadable);
        (c, library)
    }

    /// What could not be read, ahead of what is wrong with what was.
    fn unreadable(&mut self, mut unreadable: Vec<String>) {
        self.sources.unreadable = unreadable.clone();
        unreadable.append(&mut self.problems);
        self.problems = unreadable;
    }

    /// The catalogue of the fixture compiled into the server
    /// (`fixtures/GameData`): twenty-two parts of its own, the crafts built from
    /// them ([`crate::crafts`]), and two launch sites on the fixture Kerbin.
    pub fn builtin() -> &'static Catalog {
        static BUILTIN: OnceLock<Catalog> = OnceLock::new();
        BUILTIN.get_or_init(|| {
            let configs: Vec<ksp_cfg::File> = FIXTURE_CONFIGS
                .iter()
                .map(|(path, text)| ksp_cfg::File {
                    path: path.to_string(),
                    bytes: text.as_bytes().to_vec(),
                    parsed: ksp_cfg::parse(text),
                })
                .collect();
            let definitions: Vec<SourceFile> =
                FIXTURE_DEFINITIONS.iter().map(|(path, text)| SourceFile { path: path.to_string(), text: text.to_string() }).collect();
            Catalog::from_sources(Some(&configs), &definitions, "the built-in fixture")
        })
    }

    /// Work out the parts in use, and the crafts that can be built of them,
    /// from the definitions and what is known of KSP's parts.
    fn rebuild(&mut self) {
        self.parts.clear();
        self.warnings.clear();
        let mut shape_warnings = Vec::new();
        self.not_in_use = 0;
        if self.kerbal_mass.is_none() && self.problems.is_empty() {
            self.warnings.push(format!("no file gives a kerbal's mass ([kerbal], in Crew/kerbal.toml, under {}): kerbals weigh nothing", self.origin));
        }
        for def in &self.definitions {
            let exists = match (&self.reported, &self.configs) {
                (Some(loaded), _) => loaded.contains_key(&def.name),
                (None, Some(configs)) => configs.contains_key(&def.name),
                // Nothing to check against: taken on trust until KSP says.
                (None, None) => true,
            };
            if !exists {
                let who = if self.reported.is_some() {
                    "KSP did not load".to_string()
                } else {
                    "no PART config defines".to_string()
                };
                // The usual slip: a config's `name` with its underscore.
                let dotted = def.name.replace('_', ".");
                let known = |name: &str| match (&self.reported, &self.configs) {
                    (Some(loaded), _) => loaded.contains_key(name),
                    (None, Some(configs)) => configs.contains_key(name),
                    (None, None) => false,
                };
                let hint = if dotted != def.name && known(&dotted) { format!(" (KSP's name for it is {dotted:?})") } else { String::new() };
                self.warnings.push(format!("{}: defines part {:?}, which {who}{hint}; the definition is not used", def.file, def.name));
                self.not_in_use += 1;
                continue;
            }
            let mut part = def.clone();
            if let Some(config) = self.configs.as_ref().and_then(|c| c.get(&def.name)) {
                part.title = config.title.clone();
            }
            let nodes = match &self.reported {
                Some(loaded) => loaded.get(&def.name),
                None => self.extracted.get(&def.name),
            };
            if let Some(nodes) = nodes {
                part.attach_nodes = nodes.nodes.clone();
                part.surface_node = nodes.surface.clone();
                part.variant_nodes = nodes.variants.clone();
                part.bounds = nodes.bounds;
            }
            // A procedural part's nodes are its shape's, at its origin:
            // what KSP or an extracted file says of them does not count.
            if let Some(shape) = &part.shape {
                (part.attach_nodes, part.surface_node) = crate::shape::nodes(shape);
                part.variant_nodes.clear();
                part.bounds = None;
            }
            if let Some(r) = part.radiator.as_mut() {
                r.normal = crate::thermal::facing(r.faces, part.bounds, part.surface_node.as_ref());
            }
            if let Some((axis, seconds)) = self.solar_geometry.get(&def.name) {
                part.set_solar_geometry(*axis, *seconds);
            }
            if let Some(leg) = part.leg.as_mut() {
                leg.geometry = self.leg_geometry.get(&def.name).cloned();
            }
            part.shapes = self.reported_shapes.get(&def.name).cloned().unwrap_or_default();
            part.colliders = self.reported_colliders.get(&def.name).cloned().unwrap_or_default();
            if let std::collections::btree_map::Entry::Vacant(fixed) = part.colliders.entry(ShapeKey::Fixed) {
                if let Some((_, _, colliders)) = self.config_shapes.get(&def.name) {
                    fixed.insert(colliders.clone());
                }
            }
            // What KSP reported of the part's fixed state replaces its config's.
            if let std::collections::btree_map::Entry::Vacant(fixed) = part.shapes.entry(ShapeKey::Fixed) {
                if let Some((shape, warnings, _)) = self.config_shapes.get(&def.name) {
                    shape_warnings.extend(warnings.iter().cloned());
                    if let Some(shape) = shape {
                        fixed.insert(shape.clone());
                    }
                }
            }
            // An empty config assembly is no shape; an empty reported one
            // stays, so that the state does not fall back to `Fixed`.
            if part.shapes.get(&ShapeKey::Fixed).is_some_and(|s| s.is_empty())
                && !self.reported_shapes.get(&def.name).is_some_and(|r| r.contains_key(&ShapeKey::Fixed))
            {
                part.shapes.remove(&ShapeKey::Fixed);
            }
            if let Some(g) = self.actuator_geometry.get(&def.name) {
                part.geometry = g.clone();
            }
            self.parts.insert(part.name.clone(), Arc::new(part));
        }
        // What is wrong with the shapes of the parts in use, after what is
        // wrong with the definitions.
        self.warnings.append(&mut shape_warnings);
        // Crafts are built from the parts in use.
        self.crafts.clear();
        crate::crafts::add_known(self);
    }

    /// Take what a connected KSP reports it loaded: its parts with their
    /// attach nodes, and its launch sites. From here on these, not the
    /// config files or the extracted nodes, say which parts exist and where
    /// their nodes are.
    ///
    /// `Err` lists what makes the report unusable, or what is wrong with
    /// the definitions ([`Self::problems`]), and changes nothing.
    /// Definitions whose part KSP did not load are not that: they are
    /// [`Self::warnings`] afterwards.
    pub fn accept_report(
        &mut self,
        loaded: &[cp::LoadedPart],
        sites: &[cp::LaunchSite],
        bodies: &BTreeSet<u32>,
    ) -> Result<(), Vec<String>> {
        let report = cp::ReportInstall { parts: loaded.to_vec(), bodies: vec![], launch_sites: sites.to_vec() };
        self.accept_install(&report, bodies)
    }

    /// [`Self::accept_report`] of KSP's whole install report, its launch
    /// sites checked against `bodies` (the indices of the bodies the core
    /// takes from it). Taken, it is kept with the catalogue's sources and
    /// the meshes asked for since the last one are forgotten.
    pub fn accept_install(&mut self, report: &cp::ReportInstall, bodies: &BTreeSet<u32>) -> Result<(), Vec<String>> {
        let (loaded, sites) = (&report.parts, &report.launch_sites);
        let mut wrong = self.problems.clone();
        let mut reported: BTreeMap<String, NodeSet> = BTreeMap::new();
        for l in loaded {
            match node_set_from_proto(l) {
                Ok(set) => {
                    // KSP holds one part per name; a repeat says nothing new.
                    reported.entry(l.name.clone()).or_insert(set);
                }
                Err(why) => wrong.push(format!("KSP reported part {:?} with {why}", l.name)),
            }
        }
        let mut new_sites = Vec::new();
        for s in sites {
            if !bodies.contains(&s.body) {
                wrong.push(format!("launch site {:?} is on unknown body {}", s.name, s.body));
            }
            if ![s.latitude, s.longitude, s.altitude].iter().all(|x| x.is_finite()) {
                wrong.push(format!("launch site {:?} has a coordinate that is not a number", s.name));
            }
            new_sites.push(LaunchSite {
                name: s.name.clone(),
                body: s.body,
                latitude: s.latitude,
                longitude: s.longitude,
                altitude: s.altitude,
            });
        }
        if !wrong.is_empty() {
            return Err(wrong);
        }
        self.reported = Some(reported);
        self.sites = new_sites;
        self.rebuild();
        self.asked_meshes.clear();
        self.sources.changes.push(Arc::new(pj::CatalogChange {
            kind: Some(pj::catalog_change::Kind::Install(pj::InstallTaken { report: Some(report.clone()), bodies: bodies.iter().copied().collect() })),
        }));
        Ok(())
    }

    /// Take what KSP's models say of the parts the server named in its
    /// answer to the install report (`ReportPartGeometry`): where each solar
    /// panel faces and how long a panel, radiator or antenna takes to unfold
    /// (`parts`), what its actuators are, and each simulated part's meshes
    /// per state (`meshes`; Decisions 2, 12, 19, 20).
    ///
    /// The meshes reach the core resolved to triangles where `net.rs` could
    /// read their files. A part whose meshes are all triangles takes FAR's
    /// choice of them as its shape in that state. One with a placement still
    /// a file reference keeps its shape, and is asked for
    /// ([`GeometryTaken::wanted`], which the core sends as `SendMeshes`); a
    /// placement asked for once and sent as a reference again, or answered
    /// with no triangles, is no mesh (dropped, and logged), never asked for
    /// again. A part over the triangle limit is left with no shape in that
    /// state, with a warning naming its title, and the rest is taken. A
    /// report that is not sound (a value that is not a number, an index out
    /// of range, a matrix that is not one, a state the part does not have, a
    /// part and state twice) is refused whole (`Err`, the message naming the
    /// part by title), with nothing taken. Taken, it is kept with the
    /// catalogue's sources.
    pub fn take_geometry(&mut self, report: &cp::ReportPartGeometry) -> Result<GeometryTaken, String> {
        use crate::meshes::{MeshSource, MeshesRefused};
        // Checked first: a refused report changes nothing.
        for g in &report.parts {
            let axis = g.sun_axis.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z]);
            if axis.iter().any(|x| !x.is_finite()) || !(g.deploy_seconds.is_finite() && g.deploy_seconds >= 0.0) {
                return Err(format!("the geometry of {} is not a number", g.name));
            }
        }
        let mut next = self.clone();
        let mut taken = GeometryTaken::default();
        let mut seen = BTreeSet::new();
        for pm in &report.meshes {
            // A part the server does not simulate has no shape to take.
            let Some(def) = next.part(&pm.name).cloned() else { continue };
            let title = &def.title;
            let refuse = |e: &str| format!("the meshes of {title}: {e}");
            let Some(key) = crate::meshes::shape_key(pm.state) else {
                return Err(refuse(&format!("shape state {} is not one", pm.state)));
            };
            let deployable = crate::meshes::deploy_animation(&def).is_some();
            if deployable == (key == ShapeKey::Fixed) {
                return Err(refuse(&format!("a {key:?} shape, which it does not have")));
            }
            if !seen.insert((pm.name.clone(), key)) {
                return Err(refuse(&format!("its {key:?} shape twice in one report")));
            }
            let placements = match crate::meshes::from_proto(pm) {
                Ok((_, placements)) => placements,
                Err(MeshesRefused::Malformed(e)) => return Err(refuse(&e)),
                Err(MeshesRefused::OverLimit(e)) => {
                    log::warn!(target: "install", "the meshes of {title}: {e}; it has no {key:?} shape");
                    let _ = next.set_part_meshes(&pm.name, key, &[]);
                    taken.changed.insert(pm.name.clone());
                    continue;
                }
            };
            let mut given = Vec::new();
            let mut ask = Vec::new();
            for (i, p) in (0u32..).zip(placements) {
                match &p.source {
                    MeshSource::Triangles(shape) => {
                        if shape.is_empty() {
                            log::info!(target: "install", "KSP has no triangles for {title}'s mesh {:?} ({key:?})", p.object);
                        }
                        given.push(p);
                    }
                    MeshSource::File { model, .. } if next.asked_meshes.contains(&(pm.name.clone(), key, i)) => {
                        log::warn!(target: "install", "KSP did not send {title}'s mesh {:?} of {model}.mu ({key:?}): left out", p.object);
                    }
                    MeshSource::File { .. } => ask.push(i),
                }
            }
            if !ask.is_empty() {
                let state = crate::meshes::shape_state(key) as i32;
                for mesh in ask {
                    next.asked_meshes.insert((pm.name.clone(), key, mesh));
                    taken.wanted.push(cp::MeshWanted { part: pm.name.clone(), state, mesh });
                }
                continue;
            }
            let resolved = given.iter().map(crate::meshes::resolve_given).collect::<Result<Vec<_>, _>>().map_err(|e| refuse(&e))?;
            if let Err(e) = next.set_part_meshes(&pm.name, key, &resolved) {
                log::warn!(target: "install", "the meshes of {e}; it has no {key:?} shape");
                let _ = next.set_part_meshes(&pm.name, key, &[]);
            }
            taken.changed.insert(pm.name.clone());
            taken.shapes += 1;
        }
        for g in &report.parts {
            match actuator_geometry(g) {
                Some(a) => {
                    if next.set_actuator_geometry(&g.name, a) {
                        taken.actuated.insert(g.name.clone());
                    }
                }
                None => log::warn!(target: "install", "the actuator geometry of {} is not a number: ignored", g.name),
            }
            if let Some(part) = next.parts.get(&g.name).filter(|p| p.leg.is_some()).cloned() {
                let v = |v: &Option<cp::Vec3d>| v.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z]);
                let geometry = match g.leg.as_ref().map(|l| LegGeometry::new(v(&l.foot), l.sole, v(&l.axis), &l.drawn)) {
                    Some(Ok(l)) => Some(Arc::new(l)),
                    why => {
                        let why = why.map_or("KSP found no strut on its model".to_string(), |e| e.err().unwrap_or_default());
                        log::warn!(target: "install", "{}: {why}: it has no suspension", part.title);
                        None
                    }
                };
                match &geometry {
                    Some(l) => next.leg_geometry.insert(g.name.clone(), l.clone()),
                    None => next.leg_geometry.remove(&g.name),
                };
                let mut part = PartDef::clone(&part);
                part.leg.as_mut().expect("a leg").geometry = geometry;
                next.parts.insert(g.name.clone(), Arc::new(part));
                taken.legs.insert(g.name.clone());
            }
            let axis = g.sun_axis.as_ref().map_or([0.0; 3], |v| [v.x, v.y, v.z]);
            if next.set_solar_geometry(&g.name, axis, g.deploy_seconds) {
                taken.deployable += 1;
            }
        }
        next.sources.changes.push(Arc::new(pj::CatalogChange { kind: Some(pj::catalog_change::Kind::Geometry(report.clone())) }));
        *self = next;
        Ok(taken)
    }

    /// What the catalogue was built from, in order: the definition files,
    /// KSP's `PART` configs, the shapes those assembled to, and each of
    /// KSP's reports it took. [`Self::from_sources_journal`] builds the same
    /// catalogue from them.
    pub fn sources(&self) -> pj::CatalogSources {
        let s = &self.sources;
        let shape = |p: &PartShape| pj::Shape {
            vertices: p.vertices.iter().flatten().copied().collect(),
            indices: p.triangles.iter().flatten().copied().collect(),
        };
        pj::CatalogSources {
            origin: self.origin.clone(),
            definitions: s.definitions.iter().map(|f| pj::SourceText { path: f.path.clone(), text: f.text.clone() }).collect(),
            has_configs: s.configs.is_some(),
            configs: s.configs.iter().flat_map(|c| c.iter()).map(|(path, bytes)| pj::ConfigText { path: path.clone(), bytes: bytes.clone() }).collect(),
            unreadable: s.unreadable.clone(),
            config_shapes: s
                .config_shapes
                .iter()
                .map(|(part, (fixed, warnings, colliders))| pj::ConfigShape {
                    part: part.clone(),
                    shape: fixed.as_deref().map(shape),
                    warnings: warnings.clone(),
                    colliders: colliders.iter().map(shape).collect(),
                })
                .collect(),
            changes: s.changes.iter().map(|c| pj::CatalogChange::clone(c)).collect(),
        }
    }

    /// The catalogue built from what [`Self::sources`] gave: through
    /// [`Self::from_sources`]'s construction with the recorded shapes, then
    /// each recorded report taken again ([`Self::accept_install`],
    /// [`Self::take_geometry`]) in order. Reads no file. `Err` for sources
    /// that are not sound or a report that is not taken again.
    pub fn from_sources_journal(s: &pj::CatalogSources) -> Result<Catalog, String> {
        let shape = |p: &pj::Shape| -> Result<PartShape, String> {
            let (vertices, rest) = p.vertices.as_chunks::<3>();
            let (triangles, left) = p.indices.as_chunks::<3>();
            if !rest.is_empty() || !left.is_empty() {
                return Err("a shape's vertices or indices do not come in threes".to_string());
            }
            if triangles.iter().flatten().any(|&i| i as usize >= vertices.len()) {
                return Err("a shape's index is out of range".to_string());
            }
            Ok(PartShape { vertices: vertices.to_vec(), triangles: triangles.to_vec() })
        };
        let mut shapes = ConfigShapes::new();
        for c in &s.config_shapes {
            let fixed = c.shape.as_ref().map(shape).transpose()?.map(Arc::new);
            let colliders = c.colliders.iter().map(shape).collect::<Result<Vec<_>, _>>()?;
            shapes.insert(c.part.clone(), (fixed, c.warnings.clone(), Arc::new(colliders)));
        }
        let configs: Option<Vec<ksp_cfg::File>> = s.has_configs.then(|| {
            s.configs.iter().map(|c| ksp_cfg::File { path: c.path.clone(), bytes: c.bytes.clone(), parsed: ksp_cfg::parse_bytes(&c.bytes) }).collect()
        });
        let definitions: Vec<SourceFile> = s.definitions.iter().map(|d| SourceFile { path: d.path.clone(), text: d.text.clone() }).collect();
        let mut c = Catalog::from_sources_with(configs.as_deref(), &definitions, &s.origin, |_, _| shapes);
        if !s.unreadable.is_empty() {
            c.unreadable(s.unreadable.clone());
        }
        for (i, change) in s.changes.iter().enumerate() {
            match &change.kind {
                Some(pj::catalog_change::Kind::Install(taken)) => {
                    let report = taken.report.clone().unwrap_or_default();
                    let bodies = taken.bodies.iter().copied().collect();
                    c.accept_install(&report, &bodies).map_err(|wrong| format!("change {i}, KSP's install report, is not taken again: {}", wrong.join("; ")))?;
                }
                Some(pj::catalog_change::Kind::Geometry(report)) => {
                    c.take_geometry(report).map_err(|why| format!("change {i}, a geometry report, is not taken again: {why}"))?;
                }
                None => return Err(format!("change {i} is empty")),
            }
        }
        Ok(c)
    }
}

/// What the catalogue took of a geometry report ([`Catalog::take_geometry`]).
#[derive(Clone, Debug, Default)]
pub struct GeometryTaken {
    /// The parts whose meshes changed in some state.
    pub changed: BTreeSet<String>,
    /// How many part states took a shape.
    pub shapes: usize,
    /// The meshes to ask KSP for (`SendMeshes`).
    pub wanted: Vec<cp::MeshWanted>,
    /// The parts whose actuators KSP described.
    pub actuated: BTreeSet<String>,
    /// The landing legs KSP described.
    pub legs: BTreeSet<String>,
    /// How many deployable parts KSP described.
    pub deployable: usize,
}

/// What KSP's report says of a part's actuators, in part axes; `None` for
/// one with a value that is not a number.
fn actuator_geometry(g: &cp::PartGeometry) -> Option<ActuatorGeometry> {
    let v = |v: &cp::Vec3d| [v.x, v.y, v.z];
    let nozzle = |n: &cp::Nozzle| Nozzle { position: n.position.as_ref().map_or([0.0; 3], v), direction: n.direction.as_ref().map_or([0.0; 3], v) };
    let finite = |n: &Nozzle| n.position.iter().chain(&n.direction).all(|x| x.is_finite());
    let rcs_nozzles: Vec<Nozzle> = g.rcs_nozzles.iter().map(nozzle).collect();
    let thrusts: Vec<Nozzle> = g.thrusts.iter().map(nozzle).collect();
    let gimbal = g.has_gimbal.then(|| GimbalGeometry {
        pivot: g.gimbal_pivot.as_ref().map_or([0.0; 3], v),
        x: g.gimbal_x.as_ref().map_or([0.0; 3], v),
        y: g.gimbal_y.as_ref().map_or([0.0; 3], v),
    });
    let control_rotation = g.has_control.then(|| g.control_rotation.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |q| [q.x, q.y, q.z, q.w]));
    let ok = rcs_nozzles.iter().chain(&thrusts).all(finite)
        && gimbal.iter().all(|b| b.pivot.iter().chain(&b.x).chain(&b.y).all(|x| x.is_finite()))
        && control_rotation.iter().all(|q| q.iter().all(|x| x.is_finite()));
    ok.then_some(ActuatorGeometry { rcs_nozzles, thrusts, gimbal, control_rotation })
}

/// Name and title of every `PART` in KSP's config files. Titles are
/// stock's localisation tags, and the dictionary is a config file like any
/// other. Where a name is defined more than once (stock defines its
/// kerbals in each expansion) the first is taken.
fn config_parts(files: &[ksp_cfg::File]) -> BTreeMap<String, ConfigPart> {
    let mut english: BTreeMap<&str, &str> = BTreeMap::new();
    for f in files {
        for node in f.parsed.root.nodes_named("Localization") {
            for (tag, text) in node.node("en-us").map(|n| n.values.as_slice()).unwrap_or_default() {
                english.entry(tag).or_insert(text);
            }
        }
    }
    let mut parts = BTreeMap::new();
    for f in files {
        for node in f.parsed.root.nodes_named("PART") {
            let Some(name) = node.get("name").filter(|n| !n.is_empty()) else { continue };
            // KSP's part name: `_` becomes `.`.
            let name = name.replace('_', ".");
            let title = match node.get("title") {
                Some(tag) if tag.starts_with('#') => english.get(tag).copied().unwrap_or(tag).to_string(),
                Some(text) => text.to_string(),
                None => name.clone(),
            };
            parts.entry(name).or_insert(ConfigPart { title });
        }
    }
    parts
}

/// The `Fixed` shape of each defined part that has a `PART` config, as the
/// config assembles ([`crate::meshes::assemble_from_config`]), with the
/// warnings that name what could not be placed (each names the config
/// file and the part), and its colliders ([`crate::meshes::colliders`]).
/// A procedural part (one with a `[shape]`) is left out: its shape is its
/// dimensions'.
fn config_shapes(files: &[ksp_cfg::File], definitions: &[PartDef], library: &mut MeshLibrary) -> ConfigShapes {
    // The first config of each name, as `config_parts` takes it.
    let mut nodes: BTreeMap<String, (&ksp_cfg::File, &ksp_cfg::Node)> = BTreeMap::new();
    for f in files {
        for node in f.parsed.root.nodes_named("PART") {
            let Some(name) = node.get("name").filter(|n| !n.is_empty()) else { continue };
            nodes.entry(name.replace('_', ".")).or_insert((f, node));
        }
    }
    let mut out = BTreeMap::new();
    for def in definitions.iter().filter(|d| d.shape.is_none()) {
        if out.contains_key(&def.name) {
            continue;
        }
        let Some((file, node)) = nodes.get(&def.name) else { continue };
        let dir = file.path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let dir_models = library.models_in(dir);
        let (placements, mut reasons) = crate::meshes::assemble_from_config(node, dir, &dir_models, library, def.parachute.as_ref().map(|c| c.canopy_transform.as_str()));
        let mut resolved = Vec::new();
        for p in &placements {
            match library.resolve(p) {
                Ok(r) => resolved.push(r),
                Err(e) => reasons.push(format!("part {:?}: a mesh is left out: {e}", def.name)),
            }
        }
        let shape = crate::meshes::choose(&resolved).unwrap_or_else(|e| {
            reasons.push(format!("part {:?}: {e}", def.name));
            PartShape::default()
        });
        // One warning for a part with no shape, saying why; else one for
        // each thing left out of it.
        let warnings = if shape.is_empty() {
            let why = if reasons.is_empty() { format!("part {:?}: its model has no meshes", def.name) } else { reasons.join("; ") };
            vec![format!("{}: {why}; so part {:?} has no shape for the air", file.path, def.name)]
        } else {
            reasons.into_iter().map(|w| format!("{}: {w}", file.path)).collect()
        };
        let colliders = Arc::new(crate::meshes::colliders(&resolved));
        out.insert(def.name.clone(), ((!shape.is_empty()).then(|| Arc::new(shape)), warnings, colliders));
    }
    out
}

/// The attach nodes a client reports for one part, checked.
fn node_set_from_proto(part: &cp::LoadedPart) -> Result<NodeSet, String> {
    const MAX_NODES: usize = 1000;
    fn node(n: &cp::AttachNode, surface: bool) -> Result<AttachNode, String> {
        let v = |v: &Option<cp::Vec3d>| v.as_ref().map(|v| [v.x, v.y, v.z]).filter(|v| v.iter().all(|x| x.is_finite()));
        let (Some(position), Some(orientation)) = (v(&n.position), v(&n.orientation)) else {
            return Err(format!("attach node {:?} without a finite position and orientation", n.id));
        };
        let kind = match cp::NodeKind::try_from(n.kind) {
            _ if surface => NodeKind::Surface,
            Ok(cp::NodeKind::Stack) => NodeKind::Stack,
            Ok(cp::NodeKind::Dock) => NodeKind::Dock,
            _ => return Err(format!("attach node {:?} of no known kind", n.id)),
        };
        let id = if surface { defs::SURFACE_NODE_ID } else { n.id.as_str() };
        Ok(defs::attach_node(id, kind, position, orientation, n.size))
    }
    fn bounds(b: &cp::Bounds) -> Result<([f64; 3], [f64; 3]), String> {
        let v = |v: &Option<cp::Vec3d>| v.as_ref().map(|v| [v.x, v.y, v.z]).filter(|v| v.iter().all(|x| x.is_finite()));
        match (v(&b.min), v(&b.max)) {
            (Some(min), Some(max)) if (0..3).all(|i| min[i] <= max[i]) => Ok((min, max)),
            _ => Err("a bounding box that is not a finite box, min below max".into()),
        }
    }
    if part.attach_nodes.len() > MAX_NODES || part.variants.len() > MAX_NODES {
        return Err("too many attach nodes".into());
    }
    let list = |nodes: &[cp::AttachNode]| nodes.iter().map(|n| node(n, false)).collect::<Result<Vec<_>, _>>();
    let mut set = NodeSet {
        nodes: list(&part.attach_nodes)?,
        surface: part.surface_node.as_ref().map(|n| node(n, true)).transpose()?,
        variants: BTreeMap::new(),
        bounds: part.bounds.as_ref().map(bounds).transpose()?,
    };
    for v in &part.variants {
        // A variant's box is checked, and kept by nothing yet: a craft
        // records no variant, so checks use the prefab's.
        v.bounds.as_ref().map(bounds).transpose().map_err(|why| format!("variant {:?} with {why}", v.variant))?;
        let nodes = list(&v.attach_nodes)?;
        if nodes.len() != set.nodes.len() || nodes.iter().zip(&set.nodes).any(|(a, b)| a.id != b.id) {
            return Err(format!("variant {:?} that does not have the part's own nodes, in order", v.variant));
        }
        set.variants.insert(v.variant.clone(), nodes);
    }
    Ok(set)
}

/// The fixture's KSP side, compiled in: the `PART` configs of its twenty-two
/// parts. A test checks both lists against the directory.
pub const FIXTURE_CONFIGS: &[(&str, &str)] = &[
    ("NovaFixture/Parts/boosterEngine.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/boosterEngine.cfg")),
    ("NovaFixture/Parts/boosterTank.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/boosterTank.cfg")),
    ("NovaFixture/Parts/crewPod.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/crewPod.cfg")),
    ("NovaFixture/Parts/cryoTank.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/cryoTank.cfg")),
    ("NovaFixture/Parts/decoupler.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/decoupler.cfg")),
    ("NovaFixture/Parts/evaporator.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/evaporator.cfg")),
    ("NovaFixture/Parts/fixtureChute.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/fixtureChute.cfg")),
    ("NovaFixture/Parts/fixtureFin.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/fixtureFin.cfg")),
    ("NovaFixture/Parts/fixtureNoseCone.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/fixtureNoseCone.cfg")),
    ("NovaFixture/Parts/fuelCell.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/fuelCell.cfg")),
    ("NovaFixture/Parts/gimbalEngine.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/gimbalEngine.cfg")),
    ("NovaFixture/Parts/hotRtg.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/hotRtg.cfg")),
    ("NovaFixture/Parts/monoTank.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/monoTank.cfg")),
    ("NovaFixture/Parts/probeCore.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/probeCore.cfg")),
    ("NovaFixture/Parts/radiator.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/radiator.cfg")),
    ("NovaFixture/Parts/rcsBlock.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/rcsBlock.cfg")),
    ("NovaFixture/Parts/rtg.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/rtg.cfg")),
    ("NovaFixture/Parts/serviceTank.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/serviceTank.cfg")),
    ("NovaFixture/Parts/solarPanel.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/solarPanel.cfg")),
    ("NovaFixture/Parts/solidBooster.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/solidBooster.cfg")),
    ("NovaFixture/Parts/vacEngine.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/vacEngine.cfg")),
    ("NovaFixture/Parts/wheelCore.cfg", include_str!("../fixtures/GameData/NovaFixture/Parts/wheelCore.cfg")),
];

/// The fixture's models, compiled in: what [`crate::meshes::MeshLibrary`]
/// reads with no GameData. Written by `fixtures/make_models.py`; a test
/// checks the list against the directory.
pub const FIXTURE_MODELS: &[(&str, &[u8])] = &[
    ("NovaFixture/Models/boosterEngine.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/boosterEngine.mu")),
    ("NovaFixture/Models/boosterTank.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/boosterTank.mu")),
    ("NovaFixture/Models/crewPod.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/crewPod.mu")),
    ("NovaFixture/Models/cryoTank.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/cryoTank.mu")),
    ("NovaFixture/Models/decoupler.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/decoupler.mu")),
    ("NovaFixture/Models/evaporator.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/evaporator.mu")),
    ("NovaFixture/Models/fixtureChute.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/fixtureChute.mu")),
    ("NovaFixture/Models/fixtureFin.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/fixtureFin.mu")),
    ("NovaFixture/Models/fixtureNoseCone.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/fixtureNoseCone.mu")),
    ("NovaFixture/Models/fuelCell.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/fuelCell.mu")),
    ("NovaFixture/Models/gimbalEngine.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/gimbalEngine.mu")),
    ("NovaFixture/Models/hotRtg.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/hotRtg.mu")),
    ("NovaFixture/Models/monoTank.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/monoTank.mu")),
    ("NovaFixture/Models/probeCore.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/probeCore.mu")),
    ("NovaFixture/Models/radiator.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/radiator.mu")),
    ("NovaFixture/Models/rcsBlock.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/rcsBlock.mu")),
    ("NovaFixture/Models/rtg.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/rtg.mu")),
    ("NovaFixture/Models/serviceTank.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/serviceTank.mu")),
    ("NovaFixture/Models/solarPanel.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/solarPanel.mu")),
    ("NovaFixture/Models/solidBooster.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/solidBooster.mu")),
    ("NovaFixture/Models/vacEngine.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/vacEngine.mu")),
    ("NovaFixture/Models/wheelCore.mu", include_bytes!("../fixtures/GameData/NovaFixture/Models/wheelCore.mu")),
];

/// The fixture's Nova side, compiled in: its definition files, at the
/// paths they have below the fixture GameData.
pub const FIXTURE_DEFINITIONS: &[(&str, &str)] = &[
    ("Nova/Data/Bodies/Kerbin.toml", include_str!("../fixtures/GameData/Nova/Data/Bodies/Kerbin.toml")),
    ("Nova/Data/Crew/kerbal.toml", include_str!("../fixtures/GameData/Nova/Data/Crew/kerbal.toml")),
    ("Nova/Data/Parts/boosterEngine.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/boosterEngine.toml")),
    ("Nova/Data/Parts/boosterTank.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/boosterTank.toml")),
    ("Nova/Data/Parts/crewPod.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/crewPod.toml")),
    ("Nova/Data/Parts/cryoTank.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/cryoTank.toml")),
    ("Nova/Data/Parts/decoupler.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/decoupler.toml")),
    ("Nova/Data/Parts/evaporator.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/evaporator.toml")),
    ("Nova/Data/Parts/fixtureChute.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/fixtureChute.toml")),
    ("Nova/Data/Parts/fixtureFin.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/fixtureFin.toml")),
    ("Nova/Data/Parts/fixtureNoseCone.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/fixtureNoseCone.toml")),
    ("Nova/Data/Parts/fuelCell.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/fuelCell.toml")),
    ("Nova/Data/Parts/gimbalEngine.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/gimbalEngine.toml")),
    ("Nova/Data/Parts/groups.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/groups.toml")),
    ("Nova/Data/Parts/hotRtg.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/hotRtg.toml")),
    ("Nova/Data/Parts/monoTank.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/monoTank.toml")),
    ("Nova/Data/Parts/probeCore.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/probeCore.toml")),
    ("Nova/Data/Parts/radiator.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/radiator.toml")),
    ("Nova/Data/Parts/rcsBlock.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/rcsBlock.toml")),
    ("Nova/Data/Parts/rtg.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/rtg.toml")),
    ("Nova/Data/Parts/serviceTank.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/serviceTank.toml")),
    ("Nova/Data/Parts/solarPanel.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/solarPanel.toml")),
    ("Nova/Data/Parts/solidBooster.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/solidBooster.toml")),
    ("Nova/Data/Parts/vacEngine.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/vacEngine.toml")),
    ("Nova/Data/Parts/wheelCore.toml", include_str!("../fixtures/GameData/Nova/Data/Parts/wheelCore.toml")),
    ("Nova/Data/Resources.toml", include_str!("../fixtures/GameData/Nova/Data/Resources.toml")),
];

/// STUB: launch pad and runway of the stock KSC, on the fixture's Kerbin.
/// In the game KSP reports its own.
fn fixture_sites() -> Vec<LaunchSite> {
    let kerbin = nova_sim::fixtures::ids::KERBIN.0;
    let site = |name: &str, lat: f64, lon: f64, altitude: f64| LaunchSite {
        name: name.to_string(),
        body: kerbin,
        latitude: lat.to_radians(),
        longitude: lon.to_radians(),
        altitude,
    };
    vec![site("LaunchPad", -0.0972, -74.5577, 75.0), site("Runway", -0.0486, -74.7244, 70.0)]
}

/// The body table from a client's report, checked: every number is finite
/// and in range and the bodies form one tree. `Err` says what is wrong.
pub fn bodies_from_proto(defs: &[cp::BodyDef]) -> Result<Vec<nova_sim::Body>, String> {
    fn num(x: f64, what: &str, min: f64) -> Result<f64, String> {
        if x.is_finite() && x >= min {
            Ok(x)
        } else {
            Err(format!("{what} is {x}"))
        }
    }
    fn positive(x: f64, what: &str) -> Result<f64, String> {
        if x.is_finite() && x > 0.0 {
            Ok(x)
        } else {
            Err(format!("{what} is {x}"))
        }
    }
    // Bodies: one tree, every parent present.
    if defs.is_empty() || defs.len() > 10_000 {
        return Err(format!("{} bodies", defs.len()));
    }
    let indices: BTreeSet<u32> = defs.iter().map(|b| b.index).collect();
    if indices.len() != defs.len() || indices.iter().next_back().is_some_and(|m| *m as usize >= defs.len()) {
        return Err("body indices must be 0..n, each once".into());
    }
    let parent_of: BTreeMap<u32, i32> = defs.iter().map(|b| (b.index, b.parent)).collect();
    if parent_of.values().filter(|p| **p < 0).count() != 1 {
        return Err("exactly one body must have no parent".into());
    }
    let mut bodies = Vec::new();
    for b in defs {
        let what = |field: &str| format!("{field} of body {:?}", b.name);
        let parent = match b.parent {
            p if p < 0 => None,
            p if indices.contains(&(p as u32)) && p as u32 != b.index => Some(nova_sim::BodyId(p as u32)),
            p => return Err(format!("body {:?} has parent {p}", b.name)),
        };
        // No cycles: walking up must reach the root within n steps.
        let mut at = b.index;
        let mut steps = 0;
        while let Some(p) = parent_of.get(&at).copied().filter(|p| *p >= 0) {
            at = p as u32;
            steps += 1;
            if steps > defs.len() {
                return Err(format!("body {:?} is its own ancestor", b.name));
            }
        }
        let orbit = match (&b.orbit, parent) {
            (_, None) => None,
            (None, Some(_)) => return Err(format!("body {:?} has a parent but no orbit", b.name)),
            (Some(o), Some(_)) => {
                let e = num(o.eccentricity, &what("eccentricity"), 0.0)?;
                if e >= 1.0 {
                    return Err(format!("body {:?} is not on a closed orbit", b.name));
                }
                for (x, field) in [
                    (o.inclination, "inclination"),
                    (o.lan, "LAN"),
                    (o.argument_of_periapsis, "argument of periapsis"),
                    (o.mean_anomaly_at_epoch, "mean anomaly"),
                    (o.epoch, "epoch"),
                ] {
                    if !x.is_finite() {
                        return Err(format!("{} is {x}", what(field)));
                    }
                }
                Some(nova_sim::OrbitalElements {
                    semi_major_axis: positive(o.semi_major_axis, &what("semi-major axis"))?,
                    eccentricity: e,
                    inclination: o.inclination,
                    lan: o.lan,
                    arg_periapsis: o.argument_of_periapsis,
                    mean_anomaly_at_epoch: o.mean_anomaly_at_epoch,
                    epoch: o.epoch,
                })
            }
        };
        if !b.initial_rotation.is_finite() {
            return Err(format!("{} is {}", what("initial rotation"), b.initial_rotation));
        }
        let rotates = b.rotates && b.rotation_period.is_finite() && b.rotation_period != 0.0;
        // The surface is required: without it the server could not tell
        // where to ask for ground, or whether there is a sea.
        let Some(ocean) = b.ocean else {
            return Err(format!("{} is not given", what("whether there is a sea")));
        };
        let Some(highest) = b.highest_terrain_m else {
            return Err(format!("{} is not given", what("highest terrain")));
        };
        if !(highest.is_finite() && highest >= 0.0 && highest < b.radius) {
            return Err(format!("{} is {highest}", what("highest terrain")));
        }
        // How its ground is divided into quads: six faces of unit vectors
        // (architecture §5.10); none for a body with no terrain.
        let lattice = match &b.lattice {
            None => None,
            Some(l) => {
                let unit = |v: &Option<cp::Vec3d>, field: &str| -> Result<[f64; 3], String> {
                    let v = v.as_ref().map(|v| [v.x, v.y, v.z]).ok_or_else(|| format!("{} has no {field}", what("quad lattice")))?;
                    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    if !((n - 1.0).abs() < 1e-6) {
                        return Err(format!("{}'s {field} is not a unit vector: {v:?}", what("quad lattice")));
                    }
                    Ok(v)
                };
                if l.faces.len() != 6 || l.max_level > crate::ground::MAX_LEVEL {
                    return Err(format!("{} has {} faces and {} levels (6, at most {})", what("quad lattice"), l.faces.len(), l.max_level, crate::ground::MAX_LEVEL));
                }
                let mut faces = [nova_sim::LatticeFace { centre: [0.0; 3], axis_x: [0.0; 3], axis_z: [0.0; 3] }; 6];
                for (f, out) in l.faces.iter().zip(faces.iter_mut()) {
                    *out = nova_sim::LatticeFace { centre: unit(&f.centre, "face centre")?, axis_x: unit(&f.axis_x, "face x axis")?, axis_z: unit(&f.axis_z, "face z axis")? };
                }
                let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                for (i, f) in faces.iter().enumerate() {
                    if dot(f.axis_x, f.axis_z).abs() > 1e-6 || dot(f.axis_x, f.centre).abs() > 1e-6 || dot(f.axis_z, f.centre).abs() > 1e-6 {
                        return Err(format!("{}'s face {i} has axes that are not square to each other and its centre", what("quad lattice")));
                    }
                    if faces[..i].iter().any(|g| dot(g.centre, f.centre) > 1.0 - 1e-6) {
                        return Err(format!("{}'s face {i} has the centre of another face", what("quad lattice")));
                    }
                }
                Some(nova_sim::QuadLattice { max_level: l.max_level, faces })
            }
        };
        bodies.push(nova_sim::Body {
            id: nova_sim::BodyId(b.index),
            name: b.name.clone(),
            parent,
            mu: positive(b.mu, &what("mu"))?,
            radius: positive(b.radius, &what("radius"))?,
            soi_radius: if parent.is_none() { f64::INFINITY } else { positive(b.soi_radius, &what("sphere of influence"))? },
            // KSP's report has no air: it is Nova's ([`with_air`]).
            atmosphere: None,
            surface: nova_sim::Surface { ocean, highest_m: highest, lowest_m: 0.0, lattice },
            rotation: nova_sim::BodyRotation {
                rotates,
                period_seconds: if rotates { b.rotation_period } else { 0.0 },
                initial_rotation_rad: b.initial_rotation,
                tidally_locked: b.tidally_locked,
            },
            orbit,
        });
    }
    bodies.sort_by_key(|b| b.id.0);
    Ok(bodies)
}

/// Give each body the catalogue's air for its name, or none: KSP's air is
/// never read. Returns a warning for each body file that names no body in
/// `bodies` (the game goes on without it).
pub fn with_air(bodies: &mut [nova_sim::Body], catalog: &Catalog) -> Vec<String> {
    for b in bodies.iter_mut() {
        b.atmosphere = catalog.atmospheres.get(&b.name).cloned();
    }
    catalog
        .atmosphere_files
        .iter()
        .filter(|(name, _)| !bodies.iter().any(|b| &b.name == *name))
        .map(|(name, file)| format!("{file}: KSP has no body {name}"))
        .collect()
}

/// A part of the built-in fixture. For tests.
pub fn part_def(name: &str) -> Option<&'static PartDef> {
    Catalog::builtin().part(name).map(Arc::as_ref)
}

/// A resource of the built-in fixture. For tests.
pub fn resource(name: &str) -> Option<&'static ResourceDef> {
    Catalog::builtin().resource(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_volume_flows_carry_exactly_the_engine_mass_flow() {
        let mut engines = 0;
        for p in Catalog::builtin().parts() {
            let Some(e) = &p.engine else { continue };
            engines += 1;
            let mass: f64 = e
                .max_volume_flows()
                .iter()
                .map(|(name, flow)| flow * resource(name).unwrap().density)
                .sum();
            assert!((mass - e.max_mass_flow()).abs() < 1e-9 * e.max_mass_flow(), "{}", p.name);
        }
        assert_eq!(engines, 4);
        // And an RCS nozzle's, the same way.
        let rcs = Catalog::builtin().part("rcsBlock").and_then(|p| p.rcs.clone()).unwrap();
        let mass: f64 = rcs.max_volume_flows().iter().map(|(name, flow)| flow * resource(name).unwrap().density).sum();
        assert!((mass - rcs.max_mass_flow()).abs() < 1e-9 * rcs.max_mass_flow());
    }

    #[test]
    fn every_built_in_craft_refers_to_simulated_parts_and_earlier_parents() {
        assert!(Catalog::builtin().crafts().count() > 0);
        for c in Catalog::builtin().crafts() {
            for (i, p) in c.parts.iter().enumerate() {
                assert!(part_def(&p.part).is_some(), "{}: {}", c.name, p.part);
                match p.parent {
                    None => assert_eq!(i, 0),
                    Some(parent) => assert!(parent < i),
                }
            }
        }
    }
}
