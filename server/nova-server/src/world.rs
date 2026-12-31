//! The world the server owns: a clock, vessels, parts, their stores.
//!
//! Plain data and structural operations (launch, split, dock, destroy). No
//! IO, no wall clock.
//!
//! Everything the resource simulation computes is mirrored here by
//! [`crate::resources`]: store segments ([`Level`]), thrust fractions,
//! device activities, controller and alarm states. Topics, frame outputs
//! and saves are built from this mirror, never from the simulation
//! directly, so a world is plain comparable data.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::attitude::{Allocation, Authority};
use crate::catalog::{self, Catalog, CraftDef, ExplosiveNode, LaunchSite, PartDef, Placement};
use crate::craft::CraftDoc;
use crate::rules::Rules;
pub use crate::staging::{Stage, StageId};
use crate::thermal::Coolant;
use crate::trajectory::{self, Trajectory};

pub type VesselId = u32;
pub type PartId = u32;

/// The stage number of the part of a vessel that staging never discards.
pub const NEVER_DISCARDED: i32 = -1;

/// A feed mark that names no stage: the stage it named has gone
/// (specs/design/staging.md STAGE-42). It feeds nothing.
pub const NO_STAGE: i32 = i32::MIN;

/// A quantity linear in UT between solver events: `value` at `ut`, changing
/// at `rate` per second. For a store this is exactly the simulation's
/// segment.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Level {
    pub ut: f64,
    pub value: f64,
    pub rate: f64,
}

impl Level {
    pub fn constant(ut: f64, value: f64) -> Self {
        Level { ut, value, rate: 0.0 }
    }

    /// Value at `ut`, clamped to `[0, capacity]`.
    pub fn at(&self, ut: f64, capacity: f64) -> f64 {
        (self.value + self.rate * (ut - self.ut)).clamp(0.0, capacity)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tank {
    pub resource: String,
    /// Litres.
    pub capacity: f64,
    pub tier: i32,
    pub cooling_stage: u32,
    pub level: Level,
    /// Part of `-level.rate` that is boil-off, litres per second.
    pub boiloff_rate: f64,
    /// Of the resource, from the catalogue: kg per litre, and the fraction
    /// of capacity that boils off per second under plain insulation.
    pub density: f64,
    pub boiloff_per_second: f64,
    /// Set for a tank of coolant, from the catalogue (thermal.md THERM-7).
    pub coolant: Option<catalog::CoolantDef>,
    /// The cryocooler, one entry per stage it has: what that stage draws
    /// and gives off as heat at full, watts, on top of the stage below.
    /// Empty where the tank cannot run one ([`catalog::cooler_watts_per_litre`]).
    pub cooler_stages: Vec<CoolerStage>,
}

/// One stage of a tank's cryocooler.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CoolerStage {
    /// Electrical power at full, watts.
    pub watts: f64,
    /// Heat given off at full, watts. Reported; nothing takes it yet.
    pub heat: f64,
    /// How hard it is running, 0 to 1, from the solver: less than it is
    /// asked to when the vessel cannot power it.
    pub activity: f64,
}

impl Tank {
    /// A tank as a vessel is given it: full, its cooler at its
    /// highest stage (a player who picks a cooled tier wants the cooling).
    pub fn new(catalog: &Catalog, resource: &str, capacity: f64, tier: i32, ut: f64) -> Tank {
        let r = catalog.resource(resource);
        let mut cooler_stages = Vec::new();
        if let Some(r) = r {
            let mut below = (0.0, 0.0);
            for stage in 1..=catalog::cooling_max_stage(tier) {
                let upto = catalog::cooler_watts_per_litre(r, tier, stage);
                if !(upto.0 > below.0) {
                    break;
                }
                cooler_stages.push(CoolerStage { watts: (upto.0 - below.0) * capacity, heat: (upto.1 - below.1) * capacity, activity: 0.0 });
                below = upto;
            }
        }
        Tank {
            resource: resource.to_string(),
            capacity,
            tier,
            cooling_stage: cooler_stages.len() as u32,
            level: Level::constant(ut, capacity),
            boiloff_rate: 0.0,
            density: r.map_or(0.0, |r| r.density),
            boiloff_per_second: r.map_or(0.0, |r| r.boiloff_per_second),
            coolant: r.and_then(|r| r.coolant),
            cooler_stages,
        }
    }

    /// The highest stage its cooler can be set to: 0 with no cooler.
    pub fn cooling_max_stage(&self) -> u32 {
        self.cooler_stages.len() as u32
    }

    /// What its cooler draws now, and what it would at full at the stage
    /// it is set to, watts.
    pub fn cooler_power(&self) -> (f64, f64) {
        let on = self.cooler_stages.iter().take(self.cooling_stage as usize);
        (on.clone().map(|s| s.watts * s.activity).sum(), on.map(|s| s.watts).sum())
    }

    /// The heat its cooler gives off now, watts.
    pub fn cooler_heat(&self) -> f64 {
        self.cooler_stages.iter().take(self.cooling_stage as usize).map(|s| s.heat * s.activity).sum()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    /// Joules.
    pub capacity: f64,
    pub level: Level,
    /// The low-charge alarm is raised (see [`catalog::BATTERY_LOW`]).
    pub low: bool,
    /// Its charge gauge (power.md POW-8).
    pub gauge: Gauge,
}

/// A charge gauge (power.md POW-8): below [`catalog::GAUGE_CAUTION`] of
/// capacity a caution, below [`catalog::GAUGE_ALERT`] an alert.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gauge {
    #[default]
    Nominal,
    Caution,
    Alert,
}

impl Gauge {
    /// For a charge `level` of `capacity` changing at `rate`. A level
    /// exactly on a threshold is below it while it is falling.
    pub fn of(level: f64, rate: f64, capacity: f64) -> Gauge {
        let below = |fraction: f64| {
            let at = fraction * capacity;
            level < at || (level == at && rate < 0.0)
        };
        if !(capacity > 0.0) {
            Gauge::Nominal
        } else if below(catalog::GAUGE_ALERT) {
            Gauge::Alert
        } else if below(catalog::GAUGE_CAUTION) {
            Gauge::Caution
        } else {
            Gauge::Nominal
        }
    }
}

/// A fuel cell's own store of reactants (power.md POW-16): litres of the
/// mix, launched full, refilled from the tanks.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifold {
    pub capacity: f64,
    pub level: Level,
    /// Being refilled: from when it fell to a tenth until it is full.
    pub refilling: bool,
}

/// A reaction wheel's own store of energy (power.md POW-22): joules,
/// launched full, recharged from the bus.
#[derive(Clone, Debug, PartialEq)]
pub struct WheelState {
    pub capacity: f64,
    pub level: Level,
    /// Being recharged: from when it fell to a tenth until it is full.
    pub refilling: bool,
    /// Run out (POW-22): from when it falls to nothing until it holds a
    /// hundredth again ([`crate::attitude::actuators::note_wheel_stores`]).
    pub empty: bool,
}

/// How far a panel that unfolds is unfolded (power.md POW-12): 0 folded,
/// 1 extended, moving at `±1 / seconds` while it unfolds or folds.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Deploy {
    pub position: Level,
}

impl Deploy {
    pub fn folded(ut: f64) -> Deploy {
        Deploy { position: Level::constant(ut, 0.0) }
    }

    pub fn extended(ut: f64) -> Deploy {
        Deploy { position: Level::constant(ut, 1.0) }
    }

    pub fn moving(&self) -> bool {
        self.position.rate != 0.0
    }

    /// It makes power: extended, or folding and not yet folded (the old
    /// design's `IsDeployed`, which turned false when the animation
    /// ended).
    pub fn generating(&self) -> bool {
        self.position.rate < 0.0 || (self.position.rate == 0.0 && self.position.value >= 1.0)
    }

    /// When the move under way ends, if one is.
    pub fn ends(&self) -> Option<f64> {
        let p = &self.position;
        if p.rate > 0.0 {
            Some(p.ut + (1.0 - p.value) / p.rate)
        } else if p.rate < 0.0 {
            Some(p.ut + p.value / -p.rate)
        } else {
            None
        }
    }

    /// Start moving towards `extended` at `ut`, taking `seconds` for the
    /// whole way; at once if `seconds` is zero.
    pub fn start(&mut self, extended: bool, seconds: f64, ut: f64) {
        let from = self.position.at(ut, 1.0);
        let to = if extended { 1.0 } else { 0.0 };
        self.position = if seconds > 0.0 && from != to {
            Level { ut, value: from, rate: if extended { 1.0 / seconds } else { -1.0 / seconds } }
        } else {
            Level::constant(ut, to)
        };
    }

    /// Settle a move that has ended by `ut`. Whether it did.
    pub fn settle(&mut self, ut: f64) -> bool {
        match self.ends() {
            Some(end) if end <= ut => {
                let to = if self.position.rate > 0.0 { 1.0 } else { 0.0 };
                self.position = Level::constant(end, to);
                true
            }
            _ => false,
        }
    }
}

/// What a part's electrical devices are doing: fraction of rated power,
/// from the solver. Zero for a device the part does not have.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Devices {
    pub load: f64,
    pub generator: f64,
    pub solar: f64,
    pub fuel_cell: f64,
    /// A fuel cell gives less than its rating, and less than is wanted of
    /// it, because the loop has no room for its heat (POW-14).
    pub fuel_cell_held_back: bool,
    pub test_load: f64,
    pub light: f64,
    pub antenna: f64,
    /// A fuel cell's manifold being refilled, as a fraction of its rate.
    pub refill: f64,
    /// A radiator: what it is rejecting, as a share of its vacuum figure;
    /// above 1 where air lets it reject more (THERM-2).
    pub radiator: f64,
    /// An evaporator: the share of its rating it is cooling at (THERM-8).
    pub evaporator: f64,
    /// An RTG: the share of its passive rejection it is shedding, and of
    /// its outlet it is passing to the radiators (THERM-4).
    pub rtg_passive: f64,
    pub rtg_outlet: f64,
    /// A thermometer observing (SCI-4).
    pub thermometer: f64,
    /// RCS: the mean throttle of its nozzles that the tanks give (ENG-19).
    pub rcs: f64,
    /// A reaction wheel: what it draws, in its ratings (one axis at full
    /// torque is 1; POW-22).
    pub wheel: f64,
    /// A reaction wheel's recharge: the share of its rating the bus gives
    /// it while it runs (POW-22). With its store empty, what the wheel can
    /// draw, whatever it was asked for.
    pub wheel_refill: f64,
    /// A landing leg's motor (LEG-2).
    pub leg: f64,
}

/// A probe core's store of commands, bytes (command.md CMD-1 to CMD-4):
/// a level that refills at what the network delivers and decays, never
/// below empty or above its capacity.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Ledger {
    pub level: Level,
    pub capacity: f64,
    /// Bytes a second the network delivers now (CMD-2).
    pub refill: f64,
    /// Bytes a second a Remote Console on the same vessel puts in directly,
    /// off the network (CMD-9). Derived, never saved:
    /// `Core::sync_command_jobs` works it out.
    pub onboard: f64,
    pub decay: f64,
}

impl Ledger {
    pub fn full(ut: f64, capacity: f64, decay: f64) -> Ledger {
        let mut l = Ledger { level: Level::constant(ut, capacity), capacity, refill: 0.0, onboard: 0.0, decay };
        l.rebase(ut);
        l
    }

    pub fn at(&self, ut: f64) -> f64 {
        self.level.at(ut, self.capacity)
    }

    /// Start a new segment at `ut` from what it holds then: changing at
    /// what arrives (over the network and on board) less decay, unless it
    /// is at a bound it would pass.
    pub fn rebase(&mut self, ut: f64) {
        let value = self.at(ut);
        let net = self.refill + self.onboard - self.decay;
        let rate = if (value >= self.capacity && net > 0.0) || (value <= 0.0 && net < 0.0) { 0.0 } else { net };
        self.level = Level { ut, value, rate };
    }

    /// When it reaches a bound on its present segment, if it does.
    pub fn bound(&self) -> Option<f64> {
        let l = &self.level;
        if l.rate > 0.0 {
            Some(l.ut + (self.capacity - l.value) / l.rate)
        } else if l.rate < 0.0 {
            Some(l.ut + l.value / -l.rate)
        } else {
            None
        }
    }

    /// If its present segment has reached a bound by `ut` (or reads a
    /// hair short of it), put it at that bound from `ut`, so that it never
    /// runs on past one (CMD-3). Whether it did.
    pub fn settle(&mut self, ut: f64) -> bool {
        if !self.bound().is_some_and(|t| t <= ut + 1e-9) {
            return false;
        }
        let value = if self.level.rate > 0.0 { self.capacity } else { 0.0 };
        self.level = Level { ut, value, rate: 0.0 };
        self.rebase(ut);
        true
    }

    /// Spend `bytes` at `ut`, all of them or, short, what there is
    /// (CMD-4). Whether there were enough.
    pub fn spend(&mut self, ut: f64, bytes: f64) -> bool {
        let value = self.at(ut);
        let enough = value >= bytes;
        self.level = Level { ut, value: (value - bytes).max(0.0), rate: 0.0 };
        self.rebase(ut);
        enough
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub id: PartId,
    /// Zero for the root.
    pub parent: PartId,
    /// Key into the part catalogue.
    pub name: String,
    /// What the catalogue says this part is; `None` if it does not know the
    /// name (then the part has no mass and does nothing).
    pub def: Option<Arc<PartDef>>,
    /// For a part with no `def`: its state as the save it was loaded from
    /// has it, saved again as it was, so that nothing is lost by the time
    /// the definition is back.
    pub unknown_state: Option<Box<nova_proto::save::PartState>>,
    /// Rest pose and attachment, carried for the client.
    pub placement: Placement,
    pub tanks: Vec<Tank>,
    pub battery: Option<Battery>,
    /// Stages this part's tanks are marked as feeding, besides their own
    /// (decision D8). A stage is named by the number of the staging event
    /// that discards it: the number of stages still to fire after that
    /// event, so the last stage is 0, and [`NEVER_DISCARDED`] names what is
    /// left at the end. See [`Vessel::discard_stages`]. Configuration: part
    /// of the structure hash.
    pub feeds: Vec<i32>,
    /// Engines: staged, so the throttle applies.
    pub ignited: bool,
    /// Engines: shut down by the player (specs/design/engines.md ENG-11);
    /// ignited still, but asks nothing until started again.
    pub shut_down: bool,
    /// Its stage has fired (an engine lit, a decoupler released): it is
    /// in no stage still to fire, and cannot be put back in one
    /// (specs/design/staging.md STAGE-40).
    pub fired: bool,
    /// Fuel cells: switched on by the controller.
    pub fuel_cell_running: bool,
    /// Fuel cells: their own store of reactants.
    pub manifold: Option<Manifold>,
    /// Reaction wheels that draw power: their own store (POW-22).
    pub wheel: Option<WheelState>,
    /// RTGs: the UT their decay counts from, the first moment they flew.
    pub rtg_since: Option<f64>,
    /// RTGs: the heat their own mass holds, joules (THERM-4); its
    /// temperature is this over the thermal mass.
    pub rtg_heat: Option<Level>,
    /// Probe cores with a store of commands (command.md).
    pub commands: Option<Ledger>,
    /// The kerbals in its seats, by name: one entry per seat of its
    /// definition, in seat order, `None` for an empty seat (crew.md CREW-3,
    /// CREW-8). They go where the part goes.
    pub crew: Vec<Option<String>>,
    /// Each seat's title, as the craft gave it: one per seat of its
    /// definition, in seat order; empty is untitled, a Passenger (CREW-13).
    pub seat_titles: Vec<String>,
    /// A data storage's files (science.md SCI-2).
    pub files: Vec<crate::science::ScienceFile>,
    /// A thermometer (SCI-4).
    pub thermometer: Option<crate::science::Thermometer>,
    /// Panels and radiators that unfold.
    pub deploy: Option<Deploy>,
    /// Antennas that unfold (COMM-3).
    pub antenna_deploy: Option<Deploy>,
    /// Parachutes: where it is in its deployment (aero.md AERO-16).
    pub chute: Option<ChuteState>,
    /// Landing legs.
    pub leg: Option<LegState>,
    /// Antenna relay mode on/off (COMM-4).
    pub antenna_relay: bool,
    /// Antenna tripped offline due to power shortage (COMM-7).
    pub antenna_tripped: bool,
    /// Antenna actively originating outgoing traffic (COMM-6), set by comms.
    pub antenna_originating: bool,
    /// Evaporators: switched on (thermal.md THERM-8); off at launch.
    pub evaporator_on: bool,
    /// Command parts: the test load is switched on. Never saved.
    pub test_load: bool,
    /// Engines: fraction of maximum thrust being delivered, from the solver.
    pub thrust_fraction: f64,
    pub devices: Devices,
}

/// A landing leg (landing-legs.md LEG-18): what the player asked of it, how
/// far its motor has it, and what its strut does.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LegState {
    pub deploy: Deploy,
    /// What was asked for last (LEG-1).
    pub extend: bool,
    /// The shape it last came to rest in: out, or folded.
    pub settled_out: bool,
    /// It has swung out and stands on what it meets (LEG-3).
    pub out: bool,
    /// How far up its axis from fully extended its strut would be with no
    /// load, and is, m.
    pub short_m: f64,
    pub up_m: f64,
    /// The share of its motor's pace its load lets it have (LEG-4), and the
    /// share of its power it gets (LEG-2).
    pub pace: f64,
    pub power: f64,
    /// What it bore along its axis in the last step, N, and whether its foot
    /// is on the ground.
    pub load_n: f64,
    pub down: bool,
}

impl LegState {
    /// At rest, folded or out.
    pub fn at_rest(ut: f64, out: bool) -> LegState {
        LegState {
            deploy: if out { Deploy::extended(ut) } else { Deploy::folded(ut) },
            extend: out,
            settled_out: out,
            out,
            short_m: 0.0,
            up_m: 0.0,
            pace: 1.0,
            power: 0.0,
            load_n: 0.0,
            down: false,
        }
    }

    /// It has way to go, whether or not it moves: its motor draws (LEG-2).
    pub fn wants(&self) -> bool {
        let p = &self.deploy.position;
        p.rate != 0.0 || p.value != if self.extend { 1.0 } else { 0.0 }
    }

    /// Its motor's speed from `ut` on, `deploy_s` the whole way at full pace.
    pub fn drive(&mut self, deploy_s: f64, ut: f64) {
        let way = if !self.wants() {
            0.0
        } else if self.extend {
            1.0
        } else {
            -1.0
        };
        let rate = way * self.pace * self.power / deploy_s;
        if self.deploy.position.rate != rate {
            self.deploy.position = Level { ut, value: self.deploy.position.at(ut, 1.0), rate };
        }
    }

    /// It rests as it was asked to be at the end of its way.
    pub fn settle(&mut self, ut: f64) -> bool {
        let done = self.deploy.settle(ut);
        if done {
            self.settled_out = self.extend;
        }
        done
    }
}

/// Where a parachute is in its deployment (aero.md AERO-16).
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ChuteState {
    /// Packed; its stage has not fired.
    Stowed,
    /// Its stage has fired: it waits for air at its `min_pressure_atm`.
    Armed,
    /// Semi-deploying from `since` (UT), over `deploy_s`, to
    /// `semi_deployed_fraction` of the canopy's drag.
    Semi { since: f64 },
    /// Fully deploying from `since` (UT), over `deploy_s`, from the share
    /// `from` it had then to all of the canopy's drag.
    Full { since: f64, from: f64 },
}

impl Part {
    pub fn def(&self) -> Option<&PartDef> {
        self.def.as_deref()
    }

    /// A parachute's share of its canopy's full drag at `ut` (AERO-16).
    /// `None` for a part with no parachute.
    pub fn chute_share(&self, ut: f64) -> Option<f64> {
        let (ramp, end) = self.chute_ramp(ut)?;
        Some(ramp.at(ut, end))
    }

    /// That share as a ramp in UT, and the share it ends at: past that the
    /// ramp says nothing, so it is to be clamped to 0 and the end. Stowed or
    /// armed it is 0, from `ut` on.
    pub fn chute_ramp(&self, ut: f64) -> Option<(Level, f64)> {
        let def = self.def()?.parachute.as_ref()?;
        Some(match self.chute? {
            ChuteState::Stowed | ChuteState::Armed => (Level::constant(ut, 0.0), 0.0),
            ChuteState::Semi { since } => (Level { ut: since, value: 0.0, rate: def.semi_deployed_fraction / def.deploy_s }, def.semi_deployed_fraction),
            ChuteState::Full { since, from } => (Level { ut: since, value: from, rate: (1.0 - from) / def.deploy_s }, 1.0),
        })
    }

    pub fn title(&self) -> &str {
        self.def().map_or(self.name.as_str(), |d| d.title.as_str())
    }

    pub fn is_decoupler(&self) -> bool {
        self.def().is_some_and(|d| d.decoupler.is_some())
    }

    /// A radiator that is out: a fixed panel always, a folding one once
    /// fully extended (THERM-3).
    pub fn radiator_out(&self) -> bool {
        self.def().is_some_and(|d| d.radiator.is_some()) && self.deploy.as_ref().is_none_or(|d| d.generating())
    }

    /// An evaporator that is switched on (THERM-8).
    pub fn evaporating(&self) -> bool {
        self.evaporator_on && self.def().is_some_and(|d| d.evaporator.is_some())
    }

    pub fn has_antenna(&self) -> bool {
        self.def().is_some_and(|d| d.antenna.is_some())
    }

    /// True when the part has an antenna that is deployed (extended, or
    /// retracting and not yet folded; fixed/internal antennas are always
    /// deployed; COMM-3).
    pub fn antenna_deployed(&self) -> bool {
        self.has_antenna() && self.antenna_deploy.as_ref().is_none_or(|d| d.generating())
    }

    /// True when the antenna wants electrical power on the bus right now:
    /// deployed, untripped, and either in relay mode or actively originating
    /// (COMM-5, COMM-6, COMM-7).
    pub fn antenna_wants_power(&self) -> bool {
        self.antenna_deployed() && !self.antenna_tripped && (self.antenna_relay || self.antenna_originating)
    }

    /// The deploy ramp to report to KSP for animation posing (solar panel,
    /// deployable antenna or landing leg).
    pub fn deploy_ramp(&self) -> Option<&Deploy> {
        self.deploy.as_ref().or(self.antenna_deploy.as_ref()).or(self.leg.as_ref().map(|l| &l.deploy))
    }

    /// Thrust in newtons.
    pub fn thrust(&self) -> f64 {
        self.def().and_then(|d| d.engine.as_ref()).map_or(0.0, |e| e.max_thrust * self.thrust_fraction)
    }

    /// Mass in kg as a ramp anchored at `ut`: dry, what its tanks hold, and
    /// `kerbal_kg` for each kerbal in its seats (crew.md CREW-16). The one
    /// place crew mass is added.
    pub fn mass(&self, ut: f64, kerbal_kg: f64) -> Level {
        let mut value = self.def().map_or(0.0, |d| d.dry_mass) + self.crew.iter().flatten().count() as f64 * kerbal_kg;
        let mut rate = 0.0;
        for t in &self.tanks {
            value += t.level.at(ut, t.capacity) * t.density;
            rate += t.level.rate * t.density;
        }
        Level { ut, value, rate }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Situation {
    Prelaunch,
    Landed,
    Splashed,
    Flying,
    SubOrbital,
    Orbiting,
    Escaping,
}

/// Position and motion of a vessel as a whole: body-centred inertial frame,
/// +Z north (see `proto/nova_control.proto`).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Kinematics {
    pub body: u32,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub rotation: [f64; 4],
    pub angular_velocity: [f64; 3],
    pub situation: Situation,
}

/// Keplerian elements about `body`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Orbit {
    pub body: u32,
    pub elements: nova_sim::OrbitalElements,
}

/// What a vessel is, for the player: how it is listed and drawn. The
/// server's to say (the client's vessel type follows it).
///
/// STAND-IN: decided by rule from the parts ([`Vessel::classify`]) until
/// crew, docking ports and the player's own choice exist.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum VesselKind {
    /// It can be controlled and has no crew.
    Probe,
    /// Crewed.
    Ship,
    /// No crew, and nothing on it can be controlled.
    Debris,
}

/// Where a vessel that stands on the ground is, in the frame that turns
/// with its body: fixed for as long as it stands there.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SurfaceFix {
    pub body: u32,
    /// Of the root part, from the body's centre, body-fixed axes (+X
    /// through the prime meridian at the equator, +Z north), metres.
    pub position: [f64; 3],
    /// Of the root part, relative to the body-fixed axes.
    pub rotation: [f64; 4],
    pub situation: Situation,
}

/// What SAS does (CTL-8). Only hold is built.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SasMode {
    #[default]
    Hold,
}

/// What a vessel's attitude and motion are measured against, by SAS and by
/// the navball alike (CTL-25). *Target* waits for targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReferenceFrame {
    /// Turns with the body below.
    #[default]
    Surface,
    /// Does not turn.
    Orbit,
}

/// How a vessel is flown: what the player set (saved) and what attitude
/// control works out each step (not saved).
#[derive(Clone, Debug, PartialEq)]
pub struct Attitude {
    /// CTL-7.
    pub sas: bool,
    pub sas_mode: SasMode,
    /// CTL-11.
    pub rcs: bool,
    /// The part it is controlled from, if the player chose one; `None`:
    /// the default (CTL-12).
    pub control_point: Option<PartId>,
    /// CTL-25: the switch with altitude's or the player's choice.
    pub frame: ReferenceFrame,
    /// The side of the switch with altitude it is on: close to the ground.
    /// Passing to the other sets `frame` ([`crate::attitude::frame`]).
    pub low: bool,
    /// The attitude SAS holds (CTL-9), in the axes that turn with
    /// `hold_body`; inertial for none. Set when SAS is switched on.
    pub hold: Option<[f64; 4]>,
    /// Kept by [`crate::attitude::frame::settle`], with or without a hold.
    pub hold_body: Option<u32>,
    // Not saved.
    /// The answer the server's physics applies in the step being advanced,
    /// and the resource simulation books for it (control.md CTL-22).
    pub applied: Allocation,
    /// What KSP was last told of it (it draws the settings and applies
    /// none): `applied` where that moved past the deadbands
    /// ([`crate::attitude::to_tell`]).
    pub told: Allocation,
    pub authority: Authority,
    /// `authority` with what it was worked out from, kept until that moves.
    pub authority_kept: Option<crate::attitude::allocate::KeptAuthority>,
    pub integral: [f64; 3],
    /// Whether it stands on the ground by itself, or SAS holds it there
    /// (CTL-9).
    pub rest: crate::attitude::rest::Rest,
    /// What SAS's hold asked for in the last step, all of it, root axes,
    /// N m.
    pub sas_torque: [f64; 3],
    /// The vessel's `revision` the answers above were worked out for: a
    /// change of structure drops them.
    pub revision: u64,
    /// The control point `integral` was gathered about.
    pub controlled_from: Option<PartId>,
}

/// A new vessel's, standing on the ground.
impl Default for Attitude {
    fn default() -> Attitude {
        Attitude {
            sas: false,
            sas_mode: SasMode::Hold,
            rcs: false,
            control_point: None,
            frame: ReferenceFrame::Surface,
            low: true,
            hold: None,
            hold_body: None,
            applied: Allocation::default(),
            told: Allocation::default(),
            authority: Authority::default(),
            authority_kept: None,
            integral: [0.0; 3],
            rest: Default::default(),
            sas_torque: [0.0; 3],
            revision: 0,
            controlled_from: None,
        }
    }
}

impl Attitude {
    /// What is saved of it (the player's settings); what attitude control
    /// works out frame by frame is left at its default. Every field is
    /// named here, so a new one has to be put on one side or the other.
    pub fn saved(&self) -> Attitude {
        let Attitude {
            sas,
            sas_mode,
            rcs,
            control_point,
            frame,
            low,
            hold,
            hold_body,
            applied: _,
            told: _,
            authority: _,
            authority_kept: _,
            integral: _,
            rest: _,
            sas_torque: _,
            revision: _,
            controlled_from: _,
        } = self;
        Attitude {
            sas: *sas,
            sas_mode: *sas_mode,
            rcs: *rcs,
            control_point: *control_point,
            frame: *frame,
            low: *low,
            hold: *hold,
            hold_body: *hold_body,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Vessel {
    pub id: VesselId,
    pub name: String,
    /// Changes exactly when the part set or tree changes.
    pub revision: u64,
    /// Root first, parents before children.
    pub parts: Vec<Part>,
    /// Remaining stages in firing order; the first fires next. A stage
    /// keeps its id while it exists; one that has fired is gone.
    pub stages: Vec<Stage>,
    /// The id the next stage made on this vessel will have.
    pub next_stage_id: StageId,
    /// 0..1, from the client's controls.
    pub throttle: f64,
    pub kinematics: Kinematics,
    /// Set while the vessel is on rails in orbit: the patch it is on.
    /// Then the server's orbit is where the vessel is, and `kinematics` is
    /// only as fresh as the last [`World::settle`].
    pub orbit: Option<Orbit>,
    /// The patch it is on and the ones that follow; empty unless `orbit`
    /// is set. Derived from `orbit` and the bodies, never saved.
    pub trajectory: Trajectory,
    /// Set while the vessel is on rails on the ground.
    pub surface: Option<SurfaceFix>,
    pub kind: VesselKind,
    /// UT at which it was launched; a piece keeps its parent's.
    pub launched_ut: f64,
    /// Something the simulation depends on changed (a demand, the orbit);
    /// bring it in line before reporting. Structure changes are detected by
    /// `revision`.
    pub dirty: bool,
    /// Solar arrays are lit. From the simulation.
    pub sunlit: bool,
    /// The strength of sunlight where it is, against that at Kerbin's mean
    /// distance from the Sun (power.md POW-10), whether or not it is in
    /// shadow there. From the simulation; derived, never saved.
    pub sunlight: f64,
    /// The pressure of the air about it, atmospheres, in the steps it is
    /// handed to the simulation in ([`crate::thermal::ambient_atm`],
    /// thermal.md THERM-2). The core sets it from where the vessel is before
    /// every solve; derived, never saved.
    pub ambient_atm: f64,
    /// The gauge of its batteries together (power.md POW-8).
    pub bus_gauge: Gauge,
    /// The coolant in its tanks as a store of cold, from the simulation
    /// (thermal.md THERM-7); `None` with none aboard.
    pub coolant: Option<Coolant>,
    /// Why the resource simulation of this vessel has stopped, if it has
    /// (solver-spec §6.6). Nothing flows on a vessel in this state.
    pub fault: Option<String>,
    /// Burn it as flown: its liquid engines follow the throttle whether or
    /// not it has authority ([`engine_demand`]). Set only on the copy a
    /// preview burns (STAGE-29: authority never enters the figures); every
    /// vessel of a game has it false. Never saved; a piece keeps its
    /// parent's.
    pub assume_flown: bool,
    /// Held where it is until the ground ahead of it arrives (architecture
    /// §5.10): it is still, and nothing on it pushes it: no engine burns
    /// ([`engine_demand`], a solid motor's included) and no attitude
    /// actuator is applied. Set by the core from the physics each tick;
    /// never saved; a piece starts without it.
    pub held_for_ground: bool,
    /// SAS, RCS and the control point (control.md).
    pub attitude: Attitude,
    /// What its body in the server's physics carries from step to step
    /// beyond `kinematics`, while it is the body's (architecture §8).
    pub carried: Option<Carried>,
    /// Placed by the server (a launch, a development placement) and not yet
    /// in its physics: when it first enters, it is stood on the ground by
    /// its colliders (it was placed by its attach nodes, which a collider
    /// such as an engine's bell can reach below). Every other vessel on the
    /// ground resumes exactly where it stood.
    pub placed: bool,
    /// Where a launch was stood on its ground, before its launch, until its
    /// structure changes, as its landing legs have moved it since: a vessel
    /// still there has not moved otherwise
    /// (`stands_as_launched` in physics.rs).
    pub stood: Option<Stood>,
}

/// Where a vessel was stood on the ground: its root's place and attitude in
/// the body's turning frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stood {
    pub position: [f64; 3],
    pub rotation: [f64; 4],
}

/// What a vessel in the server's physics carries from step to step beyond
/// its [`Kinematics`] (`nova_physics::Carried`, and each wing's stall), as
/// of the kinematics it was taken with: with them, enough to make its body
/// again and have it take the same steps (a save and its load). Used only
/// with the kinematics and structure it was taken with (`with`), never
/// after either has changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Carried {
    pub with: (Kinematics, u64),
    /// The centre of mass's velocity, world.
    pub com_velocity: [f64; 3],
    pub last_gravity: Option<[f64; 3]>,
    pub age: u64,
    pub on_ground: bool,
    /// Per part, in part order: each joint's gauges, shown and held.
    pub gauges: Vec<[f64; 4]>,
    /// Each wing's stall, by its part's index in the aerodynamic model.
    pub wings: BTreeMap<u32, f64>,
}

impl Carried {
    /// Whether it goes with the vessel as it is now.
    pub fn fits(&self, v: &Vessel) -> bool {
        self.with == (v.kinematics, v.revision) && self.gauges.len() == v.parts.len()
    }
}

/// Whether a kerbal who can fly sits in one of this part's seats at
/// `console`; `crew` is its seats' occupants, in seat order.
pub fn pilot_at(def: &PartDef, crew: &[Option<String>], roster: &[Kerbal], console: catalog::Console) -> bool {
    flown_seats(def, crew, roster).any(|seat| seat.console == Some(console))
}

/// This part's seats a kerbal who can fly sits in; `crew` is its seats'
/// occupants, in seat order.
fn flown_seats<'a>(def: &'a PartDef, crew: &'a [Option<String>], roster: &'a [Kerbal]) -> impl Iterator<Item = &'a catalog::SeatDef> {
    def.seats.iter().zip(crew).filter(|(_, name)| name.as_ref().is_some_and(|n| roster.iter().any(|k| &k.name == n && k.can_fly()))).map(|(seat, _)| seat)
}

/// Whether the part is a core: a command part with no seats, commanded
/// with a store or without one.
pub fn is_core(def: &PartDef) -> bool {
    def.command && def.seats.is_empty()
}

/// Whether the part is something to command from: a command part, or one
/// with a seat at a console.
pub fn has_command_hardware(def: &PartDef) -> bool {
    def.command || def.seats.iter().any(|s| s.console.is_some())
}

/// Whether parts crewed so could have authority: a kerbal who can fly at
/// Flight Controls, or a core (CMD-10). The one rule behind
/// [`Vessel::controllable`] and the Launch dialog's warning
/// ([`crate::crew::authority_warning`]).
pub fn controllable<'a>(mut parts: impl Iterator<Item = (&'a PartDef, &'a [Option<String>])>, roster: &[Kerbal]) -> bool {
    parts.any(|(def, crew)| part_can_control(def, crew, roster))
}

/// Whether this one part could control the vessel (CMD-10): a kerbal who
/// can fly at its Flight Controls, or a core. The per-part rule behind
/// [`controllable`] and [`Vessel::in_control`].
pub fn part_can_control(def: &PartDef, crew: &[Option<String>], roster: &[Kerbal]) -> bool {
    pilot_at(def, crew, roster, catalog::Console::Flight) || is_core(def)
}

impl Vessel {
    /// The vessel without what attitude control works out frame by frame
    /// ([`Attitude::saved`]): as the save and the simulation see it.
    pub fn without_frame_state(&self) -> Vessel {
        Vessel { attitude: self.attitude.saved(), ..self.clone() }
    }

    pub fn part(&self, id: PartId) -> Option<&Part> {
        self.parts.iter().find(|p| p.id == id)
    }

    pub fn part_mut(&mut self, id: PartId) -> Option<&mut Part> {
        self.parts.iter_mut().find(|p| p.id == id)
    }

    /// The probe core whose store of commands is the vessel's: the one
    /// with the largest store (CMD-6). `None`: no core has one.
    pub fn primary_probe(&self) -> Option<&Part> {
        self.parts
            .iter()
            .filter(|p| p.commands.is_some())
            .max_by(|a, b| a.commands.unwrap().capacity.total_cmp(&b.commands.unwrap().capacity).then(b.id.cmp(&a.id)))
    }

    pub fn primary_probe_mut(&mut self) -> Option<&mut Part> {
        let id = self.primary_probe()?.id;
        self.part_mut(id)
    }

    /// Its parts' definitions with the crew in their seats: what the
    /// command rules ([`pilot_at`], [`is_core`], [`controllable`]) read.
    fn crewed_parts(&self) -> impl Iterator<Item = (&PartDef, &[Option<String>])> {
        self.parts.iter().filter_map(|p| p.def().map(|d| (d, p.crew.as_slice())))
    }

    /// Whether a kerbal who can fly sits in a seat at `console`.
    pub fn pilot_at(&self, roster: &[Kerbal], console: catalog::Console) -> bool {
        self.crewed_parts().any(|(def, crew)| pilot_at(def, crew, roster, console))
    }

    /// Its cores: command parts with no seats, commanded with a store or
    /// without one.
    fn cores(&self) -> impl Iterator<Item = &Part> {
        self.parts.iter().filter(|p| p.def().is_some_and(is_core))
    }

    /// Whether it has anything to command it from: a command part, or a
    /// seat at a console. Wreckage and a dropped stage have neither.
    pub fn has_command_hardware(&self) -> bool {
        self.parts.iter().any(|p| p.def().is_some_and(has_command_hardware))
    }

    /// Where the vessel's authority comes from at `ut` (CMD-5, crew seats
    /// design §4): a pilot at Flight Controls; else its primary store, if
    /// it holds commands; else a core with no seats and no store.
    pub fn authority_source(&self, roster: &[Kerbal], ut: f64) -> AuthoritySource {
        if self.pilot_at(roster, catalog::Console::Flight) {
            return AuthoritySource::Pilot;
        }
        // A store holds commands, or they are arriving: authority returns
        // as soon as they do (CMD-5).
        if self.primary_probe().and_then(|p| p.commands).is_some_and(|l| l.at(ut) > 0.0 || l.level.rate > 0.0) {
            return AuthoritySource::Store;
        }
        if self.cores().any(|p| p.commands.is_none()) {
            AuthoritySource::Unlimited
        } else {
            AuthoritySource::None
        }
    }

    /// Whether the vessel can be commanded at `ut` (CMD-5).
    pub fn authority(&self, roster: &[Kerbal], ut: f64) -> bool {
        self.authority_source(roster, ut) != AuthoritySource::None
    }

    /// What its Remote Consoles generate, bytes a second (crew seats
    /// design §5): the sum of the remote seats a kerbal who can fly sits
    /// at. It gives no authority by itself.
    pub fn remote_budget(&self, roster: &[Kerbal]) -> f64 {
        self.crewed_parts()
            .flat_map(|(def, crew)| flown_seats(def, crew, roster))
            .filter(|seat| seat.console == Some(catalog::Console::Remote))
            .map(|seat| seat.remote_command_bytes_per_s)
            .sum()
    }

    /// Whether it could have authority: a kerbal who can fly at Flight
    /// Controls, or a core (CMD-10). An empty crewed pod
    /// cannot be controlled.
    pub fn controllable(&self, roster: &[Kerbal]) -> bool {
        controllable(self.crewed_parts(), roster)
    }

    /// Whether the vessel is in control (CTL-1, POW-20): some part it can
    /// be controlled from (CMD-10) has its avionics fully powered. A part
    /// with no avionics load is always powered. A vessel with no such part
    /// is never in control.
    pub fn in_control(&self, roster: &[Kerbal]) -> bool {
        self.parts.iter().any(|p| {
            p.def().is_some_and(|def| part_can_control(def, &p.crew, roster) && (def.load_watts == 0.0 || p.devices.load >= 1.0 - 1e-9))
        })
    }

    /// The part the vessel is controlled from (CTL-12): the player's
    /// choice while it is still a part that can control the vessel
    /// (CMD-10), else the first such part in part order. `None`: there is
    /// none, and the vessel is not controlled.
    pub fn control_point(&self, roster: &[Kerbal]) -> Option<PartId> {
        let can = |p: &Part| p.def().is_some_and(|def| part_can_control(def, &p.crew, roster));
        self.attitude
            .control_point
            .and_then(|id| self.part(id))
            .filter(|p| can(p))
            .or_else(|| self.parts.iter().find(|p| can(p)))
            .map(|p| p.id)
    }

    pub fn root(&self) -> PartId {
        self.parts.first().map_or(0, |p| p.id)
    }

    /// What kind of vessel its parts make it.
    pub fn classify(&self, roster: &[Kerbal]) -> VesselKind {
        if self.crew_count() > 0 {
            VesselKind::Ship
        } else if self.controllable(roster) {
            VesselKind::Probe
        } else {
            VesselKind::Debris
        }
    }

    /// Kerbals aboard (crew.md CREW-3).
    pub fn crew_count(&self) -> usize {
        self.parts.iter().map(|p| p.crew.iter().flatten().count()).sum()
    }

    /// On rails: the server has its trajectory (an orbit, or a place on
    /// the ground) and its physics does not hold it.
    pub fn on_rails(&self) -> bool {
        self.orbit.is_some() || self.surface.is_some()
    }

    /// Put the vessel on rails on `orbit` from `ut`.
    pub fn set_orbit(&mut self, bodies: &nova_sim::Ephemeris, orbit: Orbit, ut: f64) {
        self.trajectory = Trajectory::new(bodies, orbit, ut);
        self.orbit = Some(orbit);
        self.surface = None;
        self.kinematics.body = orbit.body;
        self.kinematics.situation = orbit_situation(bodies, &orbit);
        crate::attitude::frame::settle(self, bodies, ut);
        self.dirty = true;
    }

    /// Put the vessel on rails where it stands at `ut`, from its
    /// kinematics. `None` if its body is unknown.
    pub fn set_surface(&mut self, bodies: &nova_sim::Ephemeris, ut: f64) -> Option<()> {
        let b = trajectory::body(bodies, self.kinematics.body)?;
        let turn = quat_about_z(-meridian(b, ut));
        let situation = match self.kinematics.situation {
            s @ (Situation::Prelaunch | Situation::Landed | Situation::Splashed) => s,
            _ => Situation::Landed,
        };
        self.surface = Some(SurfaceFix {
            body: self.kinematics.body,
            position: quat_rotate(turn, self.kinematics.position),
            rotation: quat_unit(quat_mul(turn, quat_unit(self.kinematics.rotation))),
            situation,
        });
        self.kinematics.situation = situation;
        self.orbit = None;
        self.trajectory = Trajectory::default();
        self.dirty = true;
        Some(())
    }

    /// The server's physics has the vessel: no trajectory holds it.
    pub fn off_rails(&mut self) {
        if self.on_rails() {
            self.orbit = None;
            self.surface = None;
            self.trajectory = Trajectory::default();
            self.dirty = true;
        }
    }

    /// Where the rails have the vessel at `ut`: in orbit the centre of
    /// mass's state (D16), on the ground the root's; `None` if it is not
    /// on rails (then `kinematics` is its body's in the server's physics).
    pub fn rails_kinematics(&self, bodies: &nova_sim::Ephemeris, ut: f64) -> Option<Kinematics> {
        if let Some(o) = &self.orbit {
            let (position, velocity) = trajectory::state_at(bodies, o, ut)?;
            return Some(Kinematics {
                body: o.body,
                position,
                velocity,
                rotation: self.kinematics.rotation,
                angular_velocity: [0.0; 3],
                situation: orbit_situation(bodies, o),
            });
        }
        let s = self.surface.as_ref()?;
        let b = trajectory::body(bodies, s.body)?;
        let turn = quat_about_z(meridian(b, ut));
        let omega = spin(b);
        let position = quat_rotate(turn, s.position);
        Some(Kinematics {
            body: s.body,
            position,
            velocity: [-omega * position[1], omega * position[0], 0.0],
            rotation: quat_unit(quat_mul(turn, s.rotation)),
            angular_velocity: [0.0, 0.0, omega],
            situation: s.situation,
        })
    }

    /// Where the vessel is at `ut`, relative to its body: from its rails,
    /// or where the server's physics has it.
    pub fn position_at(&self, bodies: &nova_sim::Ephemeris, ut: f64) -> (u32, [f64; 3]) {
        match self.rails_kinematics(bodies, ut) {
            Some(k) => (k.body, k.position),
            None => (self.kinematics.body, self.kinematics.position),
        }
    }

    /// Standing on the ground.
    pub fn landed(&self) -> bool {
        matches!(self.kinematics.situation, Situation::Prelaunch | Situation::Landed | Situation::Splashed)
    }

    pub fn part_ids(&self) -> Vec<PartId> {
        self.parts.iter().map(|p| p.id).collect()
    }

    /// Total mass at `ut`, kg, its crew included ([`Part::mass`]).
    pub fn mass(&self, ut: f64, kerbal_kg: f64) -> f64 {
        self.parts.iter().map(|p| p.mass(ut, kerbal_kg).value).sum()
    }

    /// The number of a remaining stage: how many stages are still to fire
    /// after it. Stable while earlier stages fire.
    pub fn stage_number(&self, index: usize) -> i32 {
        self.stages.len().saturating_sub(1).saturating_sub(index) as i32
    }

    /// For every part, the number of the stage whose firing separates it
    /// from the root, or [`NEVER_DISCARDED`]. Parts with the same number
    /// leave together and are one *stage* for propellant reach and drain
    /// order (decision D8, solver-spec §3.5).
    ///
    /// A decoupler takes what hangs from the joint it cuts
    /// ([`decoupler_cuts`]). A decoupler in no stage never fires. (One that has fired is not here to ask about: the server
    /// separates the vessel in the same step as it fires the stage.)
    pub fn discard_stages(&self) -> BTreeMap<PartId, i32> {
        let mut own: BTreeMap<PartId, i32> = BTreeMap::new();
        for (i, stage) in self.stages.iter().enumerate() {
            for id in &stage.parts {
                own.insert(*id, self.stage_number(i));
            }
        }
        discard_stages_of(self.parts.iter().map(|p| (p.id, p.parent)), &self.decoupler_cuts(), &own)
    }

    /// What each of the vessel's decouplers cuts loose ([`decoupler_cuts`]).
    pub fn decoupler_cuts(&self) -> BTreeMap<PartId, PartId> {
        decoupler_cuts(&self.parts.iter().map(|p| Joint { id: p.id, parent: p.parent, placement: &p.placement, def: p.def() }).collect::<Vec<_>>())
    }

    /// Restores the "root first, parents before children" order, keeping
    /// siblings in their current relative order, and drops stage entries for
    /// parts that are gone. A stage that loses its last part goes; an empty
    /// stage the player added stays until it is removed or filled and
    /// emptied (specs/topic-protocol.md §5.7).
    fn normalise(&mut self) {
        self.normalise_keeping(true);
    }

    /// [`Self::normalise`]; `keep_added: false` drops every stage left
    /// empty, as for a piece that has just come off a vessel: the empty
    /// stages are the vessel's, not the piece's.
    fn normalise_keeping(&mut self, keep_added: bool) {
        let ids: BTreeSet<PartId> = self.parts.iter().map(|p| p.id).collect();
        let mut placed: BTreeSet<PartId> = BTreeSet::new();
        let mut rest = std::mem::take(&mut self.parts);
        while !rest.is_empty() {
            let before = rest.len();
            let mut later = Vec::new();
            for p in rest {
                if p.parent == 0 || !ids.contains(&p.parent) || placed.contains(&p.parent) {
                    placed.insert(p.id);
                    self.parts.push(p);
                } else {
                    later.push(p);
                }
            }
            rest = later;
            if rest.len() == before {
                // A cycle; cannot happen with the operations below, but do not
                // loop forever if it does.
                self.parts.append(&mut rest);
            }
        }
        let before = self.stage_numbers();
        self.stages.retain_mut(|stage| {
            let held = stage.parts.len();
            stage.parts.retain(|id| ids.contains(id));
            !stage.parts.is_empty() || (keep_added && held == 0)
        });
        self.keep_marks(&before);
    }

    /// The number each remaining stage has ([`Self::stage_number`]), by id.
    pub fn stage_numbers(&self) -> BTreeMap<StageId, i32> {
        self.stages.iter().enumerate().map(|(i, s)| (s.id, self.stage_number(i))).collect()
    }

    /// Keep every feed mark on the stage it named when the stages had the
    /// numbers `before` (specs/design/staging.md STAGE-21): after the
    /// order changed, a mark names that stage by its new number. A mark
    /// whose stage is gone, or that named none, names no stage
    /// ([`NO_STAGE`], STAGE-42). The parts nothing drops keep their
    /// number.
    pub fn keep_marks(&mut self, before: &BTreeMap<StageId, i32>) {
        let after = self.stage_numbers();
        if before == &after {
            return;
        }
        let renumber: BTreeMap<i32, i32> = before.iter().filter_map(|(id, old)| after.get(id).map(|new| (*old, *new))).collect();
        for p in &mut self.parts {
            if p.feeds.is_empty() {
                continue;
            }
            let mut feeds: Vec<i32> = p
                .feeds
                .iter()
                .map(|n| if *n == NEVER_DISCARDED { *n } else { renumber.get(n).copied().unwrap_or(NO_STAGE) })
                .collect();
            feeds.sort_unstable();
            feeds.dedup();
            p.feeds = feeds;
        }
    }

    /// Change the stages still to fire by one of the staging commands
    /// (specs/design/staging.md STAGE-41; [`crate::staging`]), feed marks
    /// staying with their stages (STAGE-21). On an error nothing changed.
    pub fn restage<R>(&mut self, change: impl FnOnce(&mut Vec<Stage>, &mut StageId) -> Result<R, crate::craft::DocError>) -> Result<R, crate::craft::DocError> {
        let before = self.stage_numbers();
        let r = change(&mut self.stages, &mut self.next_stage_id)?;
        self.keep_marks(&before);
        self.dirty = true;
        Ok(r)
    }
}

/// A part as the separation rule sees it: a vessel's, or one of the craft
/// in the editor's document.
pub struct Joint<'a> {
    pub id: PartId,
    /// Zero for the root.
    pub parent: PartId,
    pub placement: &'a Placement,
    pub def: Option<&'a PartDef>,
}

/// For each decoupler, the part whose joint to its parent the decoupler's
/// firing cuts: that part and everything below it leave (the old design's
/// `NovaDecouplerModule.DecoupleSingle`; specs/design/staging.md STAGE-10).
///
/// A decoupler releases at its explosive node. If its parent is attached
/// there, the joint to the parent goes and the decoupler leaves with what
/// is below it. If a child is attached there, that child's joint goes and
/// the decoupler stays. If nothing is attached there the decoupler is not
/// listed: staging it separates nothing.
///
/// Which node a joint is on is the craft's to say (`Attachment`, with the
/// part's attach nodes from KSP). Where a craft does not say how the
/// decoupler is attached, or the definition has no node list to find the
/// node in, the joint to the parent is the one that goes: a craft stacked
/// without attach nodes (a test's) separates as a decoupler placed the
/// usual way does.
pub fn decoupler_cuts(parts: &[Joint<'_>]) -> BTreeMap<PartId, PartId> {
    let mut cuts = BTreeMap::new();
    for d in parts {
        let Some(decoupler) = d.def.and_then(|def| def.decoupler.as_ref()) else { continue };
        let own = d.placement.attachment.as_ref();
        let node = match decoupler.explosive_node {
            ExplosiveNode::Surface => {
                // The face it is surface-attached by: only ever its parent's.
                match own {
                    Some(a) if a.child_node_index >= 0 => {}
                    _ if d.parent != 0 => {
                        cuts.insert(d.id, d.id);
                    }
                    _ => {}
                }
                continue;
            }
            ExplosiveNode::Stack(id) => d.def.and_then(|def| def.attach_nodes.iter().position(|n| n.id == id)),
        };
        let (Some(node), true) = (node, own.is_some() || d.parent == 0) else {
            // Not said: the joint to the parent.
            if d.parent != 0 {
                cuts.insert(d.id, d.id);
            }
            continue;
        };
        if own.is_some_and(|a| a.child_node_index == node as i32) {
            cuts.insert(d.id, d.id);
        } else if let Some(child) =
            parts.iter().find(|c| c.parent == d.id && c.placement.attachment.as_ref().is_some_and(|a| a.child_node_index >= 0 && a.parent_node_index == node as i32))
        {
            cuts.insert(d.id, child.id);
        }
    }
    cuts
}

/// [`Vessel::discard_stages`] for any tree of parts: a vessel's, or the
/// craft in the editor's document, so that the editor and a flight have one
/// rule for which stage a part leaves with. `parts` is `(id, parent)`,
/// parents before children; `cuts` is [`decoupler_cuts`] of the same tree;
/// `own` gives a staged part the number of its stage (the stages still to
/// fire after it).
pub fn discard_stages_of(parts: impl Iterator<Item = (PartId, PartId)>, cuts: &BTreeMap<PartId, PartId>, own: &BTreeMap<PartId, i32>) -> BTreeMap<PartId, i32> {
    // For each part cut loose, the latest stage that does it.
    let mut cut_at: BTreeMap<PartId, i32> = BTreeMap::new();
    for (decoupler, cut) in cuts {
        if let Some(n) = own.get(decoupler) {
            let at = cut_at.entry(*cut).or_insert(NEVER_DISCARDED);
            *at = (*at).max(*n);
        }
    }
    let mut out: BTreeMap<PartId, i32> = BTreeMap::new();
    for (id, parent) in parts {
        let inherited = out.get(&parent).copied().unwrap_or(NEVER_DISCARDED);
        let here = if parent != 0 { cut_at.get(&id).copied().unwrap_or(NEVER_DISCARDED) } else { NEVER_DISCARDED };
        out.insert(id, inherited.max(here));
    }
    out
}

/// Whether a tank feeds the consumers of a stage (solver-spec §3.5): it
/// feeds its own stage and the stages it is marked for. Stages are named as
/// [`Vessel::discard_stages`] names them. The one statement of the rule:
/// the solver problem is built from it ([`crate::resources`]), and the
/// editor's document asks it which engine draws from which tank
/// ([`crate::craft`]).
pub fn tank_feeds_stage(tank_stage: i32, feeds: &[i32], consumer_stage: i32) -> bool {
    tank_stage == consumer_stage || feeds.contains(&consumer_stage)
}

/// Whether propellant reaches an RCS part at `ut` (ENG-19): every
/// propellant of its nozzles is held above zero by some tank that feeds the
/// stage the part is discarded with ([`tank_feeds_stage`], the engines' rule;
/// the stage a tank on that part would have).
pub fn rcs_has_propellant(vessel: &Vessel, part: &Part, ut: f64) -> bool {
    let Some(rcs) = part.def().and_then(|d| d.rcs.as_ref()) else { return false };
    propellants_reach(vessel, part, rcs.propellants.iter().map(|p| p.resource.as_str()), ut)
}

/// Whether propellant reaches an engine at `ut`, by the same rule as
/// [`rcs_has_propellant`]: what it would burn if its throttle opened.
pub fn engine_has_propellant(vessel: &Vessel, part: &Part, ut: f64) -> bool {
    let Some(engine) = part.def().and_then(|d| d.engine.as_ref()) else { return false };
    propellants_reach(vessel, part, engine.propellants.iter().map(|p| p.resource.as_str()), ut)
}

/// Whether each of `resources` is held above zero by some tank that feeds
/// the stage `part` is discarded with ([`tank_feeds_stage`]).
fn propellants_reach<'a>(vessel: &Vessel, part: &Part, mut resources: impl Iterator<Item = &'a str>, ut: f64) -> bool {
    let stages = vessel.discard_stages();
    let Some(&stage) = stages.get(&part.id) else { return false };
    resources.all(|resource| {
        vessel.parts.iter().any(|tank_part| {
            stages.get(&tank_part.id).is_some_and(|&tank_stage| tank_feeds_stage(tank_stage, &tank_part.feeds, stage))
                && tank_part.tanks.iter().any(|t| t.resource == resource && t.level.at(ut, t.capacity) > 0.0)
        })
    })
}

/// The demand an engine puts on its propellants, 0 to 1. A liquid engine
/// that has been staged follows its vessel's throttle. A solid motor burns
/// at full from the moment it is staged until its propellant is gone,
/// whatever the throttle says and whichever vessel it ends up on, except
/// while its vessel is held for its ground (none burns then).
pub fn engine_demand(vessel: &Vessel, part: &Part, roster: &[Kerbal], ut: f64) -> f64 {
    // A vessel held for its ground is still: nothing burns on it, a solid
    // motor included, until it is released (architecture §5.10).
    if !part.ignited || part.shut_down || vessel.held_for_ground {
        return 0.0;
    }
    match part.def().and_then(|d| d.engine.as_ref()) {
        Some(e) if e.solid => 1.0,
        // A vessel with no authority cannot throttle (ENG-12, CMD-5),
        // except in a preview's burn, which is of the craft as flown
        // (STAGE-29). Wreckage and a dropped stage have nothing to command
        // them from: their engines stay ignited at the throttle they had
        // (ENG-9).
        Some(_) if !vessel.assume_flown && vessel.has_command_hardware() && !vessel.authority(roster, ut) => 0.0,
        Some(_) => vessel.throttle.clamp(0.0, 1.0),
        None => 0.0,
    }
}

/// What an engine is doing (specs/design/engines.md ENG-20).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EngineState {
    /// Not ignited (its stage has not fired), or shut down (ENG-11).
    Off,
    /// Ignited, no thrust asked: the throttle is at zero.
    Idle,
    /// Giving thrust.
    Burning,
    /// Thrust asked and none given: no propellant reaches it (ENG-16).
    FlamedOut,
}

/// An engine's state, from [`engine_demand`] and the thrust the solver
/// gives it: the one rule for it.
pub fn engine_state(vessel: &Vessel, part: &Part, roster: &[Kerbal], ut: f64) -> EngineState {
    if !part.ignited || part.shut_down {
        EngineState::Off
    } else if part.thrust_fraction > 0.0 {
        EngineState::Burning
    } else if engine_demand(vessel, part, roster, ut) > 0.0 {
        EngineState::FlamedOut
    } else {
        EngineState::Idle
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Scene {
    MainMenu,
    SpaceCenter,
    Editor,
    Flight,
    TrackingStation,
}

/// What [`World::destroy_parts`] left (VES-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakUp {
    /// The vessel is still there (its root part survived, with something).
    pub survives: bool,
    /// The new vessels, one per piece that came off.
    pub new: Vec<VesselId>,
}

/// Why a structural operation was refused.
#[derive(Clone, Debug, PartialEq)]
pub enum WorldError {
    UnknownVessel(VesselId),
    UnknownPart(PartId),
    UnknownCraft(String),
    Invalid(String),
}

impl std::fmt::Display for WorldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorldError::UnknownVessel(v) => write!(f, "no vessel {v}"),
            WorldError::UnknownPart(p) => write!(f, "no part {p}"),
            WorldError::UnknownCraft(c) => write!(f, "no craft named {c:?}"),
            WorldError::Invalid(m) => f.write_str(m),
        }
    }
}

/// What a kerbal does (crew.md CREW-1).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Trait {
    Pilot,
    Engineer,
    Scientist,
    Tourist,
}

impl Trait {
    pub fn name(self) -> &'static str {
        match self {
            Trait::Pilot => "Pilot",
            Trait::Engineer => "Engineer",
            Trait::Scientist => "Scientist",
            Trait::Tourist => "Tourist",
        }
    }
    pub fn from_name(name: &str) -> Trait {
        match name {
            "Pilot" => Trait::Pilot,
            "Engineer" => Trait::Engineer,
            "Scientist" => Trait::Scientist,
            _ => Trait::Tourist,
        }
    }
}

/// Whether a kerbal can fly (crew.md CREW-5). Where a living kerbal is is
/// the part whose seats name them ([`Part::crew`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Fate {
    Alive,
    Dead,
}

/// Where a vessel's authority comes from (CMD-5).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AuthoritySource {
    /// A kerbal who can fly, at Flight Controls: the player's inputs
    /// spend nothing.
    Pilot,
    /// The primary store, which holds commands: inputs spend it (CMD-4).
    Store,
    /// A core with no seats and no store: commanded without limit.
    Unlimited,
    /// None: the vessel cannot be commanded.
    None,
}

impl AuthoritySource {
    /// The name VESSEL_COMMS gives it: "" for none.
    pub fn key(self) -> &'static str {
        match self {
            AuthoritySource::Pilot => "pilot",
            AuthoritySource::Store => "store",
            AuthoritySource::Unlimited => "unlimited",
            AuthoritySource::None => "",
        }
    }
}

/// One of the space programme's kerbals (crew.md CREW-1).
#[derive(Clone, Debug, PartialEq)]
pub struct Kerbal {
    pub name: String,
    pub r#trait: Trait,
    /// 0 male, 1 female, as KSP counts.
    pub gender: i32,
    pub veteran: bool,
    pub fate: Fate,
}

impl Kerbal {
    /// Whether this kerbal can fly a vessel from Flight Controls (CREW-9): a living pilot.
    pub fn can_fly(&self) -> bool {
        self.r#trait == Trait::Pilot && self.fate == Fate::Alive
    }

    fn new(name: &str, t: Trait, gender: i32) -> Kerbal {
        Kerbal { name: name.to_string(), r#trait: t, gender, veteran: true, fate: Fate::Alive }
    }
}

/// The roster a new game starts with (CREW-1): stock's four.
pub fn starting_roster() -> Vec<Kerbal> {
    vec![
        Kerbal::new("Jebediah Kerman", Trait::Pilot, 0),
        Kerbal::new("Bill Kerman", Trait::Engineer, 0),
        Kerbal::new("Bob Kerman", Trait::Scientist, 0),
        Kerbal::new("Valentina Kerman", Trait::Pilot, 1),
    ]
}

#[derive(Clone, Debug, PartialEq)]
pub struct World {
    pub title: String,
    pub ut: f64,
    pub scene: Scene,
    pub vessels: BTreeMap<VesselId, Vessel>,
    /// Zero for none.
    pub active_vessel: VesselId,
    pub next_vessel_id: u32,
    pub next_part_id: u32,
    /// The craft document open in the editor, if one is
    /// ([`crate::craft`]). Part of the world so that it is rewound with it:
    /// reverting to the editor gives back the document as it was launched.
    /// Its part ids come from `next_part_id` like every other part's.
    pub editor: Option<CraftDoc>,
    /// The space programme's kerbals (crew.md CREW-1).
    pub roster: Vec<Kerbal>,
    /// What has been received at home, the best of each subject
    /// (science.md SCI-8).
    pub archive: BTreeMap<String, crate::science::ArchiveRecord>,
    /// What one kerbal weighs, kg: the catalogue's
    /// ([`crate::catalog::Catalog::kerbal_mass_kg`]), set by whoever builds
    /// the world from one. Not saved: it is data, not state.
    pub kerbal_mass_kg: f64,
    /// The rules it is played by ([`World::play_by`]). Not saved: they are
    /// the server's, and a save is the same whatever they were.
    pub rules: Rules,
    /// Where the clock counts UT from: `ut` is the first plus the second
    /// number of ticks' steps (architecture §6). Kept by the core as it
    /// ticks and saved, so that a load counts on as the saved game did.
    pub clock_anchor: (f64, u64),
    /// The ground kept for the vessels (architecture §5.10): each body's
    /// quads KSP sent, by lattice key, as it sent them; kept while a
    /// vessel needs them and saved with the world, so that a vessel on the
    /// ground is on it again at once after a load.
    pub terrain: BTreeMap<(u32, crate::ground::QuadKey), std::sync::Arc<crate::ground::TerrainQuad>>,
    /// The collider pairs of a split's pieces kept from colliding (design
    /// §5.5: their hulls overlapped in the whole), as the physics has them
    /// after its last step or split; saved, so that a load within the 2 s
    /// they last keeps them apart as the unsaved game would.
    pub kept_apart: Vec<KeptApart>,
    /// The changes made to the ground the server makes, by body, each
    /// body's in id order, which is the order they were made in
    /// (`crate::ground_edits`). Kept, and without effect, by a server that
    /// makes no ground.
    pub terrain_edits: BTreeMap<u32, Vec<nova_terrain::Edit>>,
    /// It is a world on the ground of Nova's own planets, not KSP's
    /// (`Config::nova_terrain` of the core it is in): what stands on the
    /// one would be under the other, or in the air above it.
    pub nova_terrain: bool,
}

/// A collider pair of two vessels kept apart after a split (design §5.5;
/// `nova_physics::KeptPair`): each collider by its place among its
/// vessel's body's colliders, the shallowest the pair has overlapped, m,
/// and the physics steps left before it ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeptApart {
    pub vessels: (VesselId, VesselId),
    pub colliders: (u32, u32),
    pub depth_m: f64,
    pub steps_left: u64,
}

impl World {
    /// The world of a new game: its kerbals (CREW-1) and nothing flying.
    /// The one place that says what a new game starts with, whether the
    /// player asks for one or enters a game with no save to resume. What
    /// comes from the server's configuration (the rules, whose ground, a
    /// kerbal's mass) is the core's to set, as for a world it loads.
    pub fn new_game(title: &str) -> Self {
        World { roster: starting_roster(), ..World::new(title) }
    }

    /// A world with nothing in it, not even a kerbal.
    pub fn new(title: &str) -> Self {
        World {
            title: title.to_string(),
            ut: 0.0,
            scene: Scene::SpaceCenter,
            vessels: BTreeMap::new(),
            active_vessel: 0,
            next_vessel_id: 1,
            next_part_id: 1,
            editor: None,
            roster: Vec::new(),
            archive: BTreeMap::new(),
            kerbal_mass_kg: 0.0,
            rules: Rules::default(),
            clock_anchor: (0.0, 0),
            terrain: BTreeMap::new(),
            kept_apart: Vec::new(),
            terrain_edits: BTreeMap::new(),
            nova_terrain: false,
        }
    }

    /// A vessel's mass now, kg, its crew included; 0 for no such vessel.
    pub fn vessel_mass(&self, vessel: VesselId) -> f64 {
        self.vessels.get(&vessel).map_or(0.0, |v| v.mass(self.ut, self.kerbal_mass_kg))
    }

    fn mint_vessel_id(&mut self) -> VesselId {
        let id = self.next_vessel_id;
        self.next_vessel_id += 1;
        id
    }

    pub(crate) fn mint_part_id(&mut self) -> PartId {
        let id = self.next_part_id;
        self.next_part_id += 1;
        id
    }

    /// [`Self::launch_from`] the built-in fixture catalogue.
    pub fn launch(&mut self, craft: &str, kinematics: Kinematics) -> Result<VesselId, WorldError> {
        self.launch_from(Catalog::builtin(), craft, kinematics)
    }

    /// Creates a vessel from one of the catalogue's crafts, tanks and
    /// batteries full.
    pub fn launch_from(&mut self, catalog: &Catalog, craft: &str, kinematics: Kinematics) -> Result<VesselId, WorldError> {
        let def = catalog.craft(craft).ok_or_else(|| WorldError::UnknownCraft(craft.to_string()))?.clone();
        self.launch_craft(catalog, &def, kinematics)
    }

    /// Creates a vessel from a craft, tanks and batteries full: a fixture,
    /// or what the editor's document is at launch
    /// ([`crate::craft::CraftDoc::to_craft`]). The vessel's parts are new
    /// parts with new ids; the craft is unchanged.
    pub fn launch_craft(&mut self, catalog: &Catalog, def: &CraftDef, kinematics: Kinematics) -> Result<VesselId, WorldError> {
        let craft = if def.name.is_empty() { def.title.as_str() } else { def.name.as_str() };
        if def.parts.is_empty() || def.parts[0].parent.is_some() {
            return Err(WorldError::Invalid(format!("craft {craft} has no root part")));
        }
        if def.parts.iter().enumerate().skip(1).any(|(i, p)| !p.parent.is_some_and(|parent| parent < i)) {
            return Err(WorldError::Invalid(format!("craft {craft} is not one tree, parents first")));
        }
        let ut = self.ut;
        let ids: Vec<PartId> = def.parts.iter().map(|_| self.mint_part_id()).collect();
        let mut parts = Vec::new();
        let mut stages: Vec<Vec<PartId>> = Vec::new();
        for (i, cp) in def.parts.iter().enumerate() {
            let pd = catalog
                .part(&cp.part)
                .ok_or_else(|| WorldError::Invalid(format!("craft {craft} uses part {}, which has no Nova definition", cp.part)))?;
            // A Payload weighs what the craft says it does: its own copy
            // of the definition carries that mass.
            let mass = crate::craft::dry_mass_of(pd, &cp.shape);
            let pd = if mass != pd.dry_mass {
                Arc::new(PartDef { dry_mass: mass, ..(**pd).clone() })
            } else {
                pd.clone()
            };
            let pd = &pd;
            parts.push(Part {
                id: ids[i],
                parent: cp.parent.map_or(0, |p| ids[p]),
                name: pd.name.to_string(),
                def: Some(pd.clone()),
                placement: cp.placement.clone(),
                tanks: cp
                    .launch_tanks(pd)
                    .iter()
                    .map(|t| {
                        // Filled to what the craft says: a definition's
                        // loadout is full, a document's states its amounts.
                        let mut tank = Tank::new(catalog, &t.resource, t.capacity, t.tier, ut);
                        tank.level = Level::constant(ut, t.launch_amount());
                        tank
                    })
                    .collect(),
                battery: pd.battery.map(|capacity| Battery { capacity, level: Level::constant(ut, capacity), low: false, gauge: Gauge::Nominal }),
                feeds: cp.feeds.to_vec(),
                ignited: false,
                shut_down: false,
                fired: false,
                fuel_cell_running: false,
                // Primed (the old `ComponentFactory.CreateFuelCell`).
                manifold: pd.fuel_cell.as_ref().and_then(|c| c.manifold).map(|m| Manifold {
                    capacity: m.capacity,
                    level: Level::constant(ut, m.capacity),
                    refilling: false,
                }),
                // Full at launch (POW-22).
                wheel: pd.wheel.as_ref().map(|w| w.store_j()).filter(|c| *c > 0.0).map(|capacity| WheelState {
                    capacity,
                    level: Level::constant(ut, capacity),
                    refilling: false,
                    empty: false,
                }),
                // Its age counts from its first moment in flight.
                unknown_state: None,
                rtg_since: pd.rtg_half_life.map(|_| ut),
                // It starts cold (THERM-4).
                rtg_heat: pd.rtg_heat.as_ref().map(|_| Level::constant(ut, 0.0)),
                // Full at launch (CMD-7).
                commands: pd.probe.as_ref().map(|p| Ledger::full(ut, p.capacity_bytes, p.decay_bytes_per_s)),
                crew: vec![None; pd.seats.len()],
                seat_titles: cp.launch_seat_titles(pd),
                files: Vec::new(),
                thermometer: pd.thermometer_watts.map(|_| crate::science::Thermometer::default()),
                // A fresh flight starts with every panel, folding radiator
                // and deployable antenna folded (POW-12, THERM-3, COMM-3):
                // every part `PartDef::deployable` names, which is the
                // shape the editor's aerodynamics gives it
                // (`aero::doc_shape`, AERO-15).
                deploy: pd.panel_deploy().map(|_| Deploy::folded(ut)),
                antenna_deploy: pd.antenna_deploy().map(|_| Deploy::folded(ut)),
                // Packed until its stage fires (AERO-16).
                chute: pd.parachute.as_ref().map(|_| ChuteState::Stowed),
                // Folded, or as the craft asks (EDIT-38).
                leg: pd.leg.as_ref().map(|_| LegState::at_rest(ut, cp.legs_extended)),
                antenna_relay: pd.antenna.is_some() && cp.antenna_relay,
                antenna_tripped: false,
                antenna_originating: false,
                evaporator_on: false,
                test_load: false,
                thrust_fraction: 0.0,
                devices: Devices::default(),
            });
            if let Some(stage) = cp.stage {
                if stages.len() <= stage {
                    stages.resize(stage + 1, Vec::new());
                }
                stages[stage].push(ids[i]);
            }
        }
        let id = self.mint_vessel_id();
        let coolant = Coolant::launched(&parts, ut);
        self.vessels.insert(
            id,
            Vessel {
                id,
                name: def.title.to_string(),
                revision: 1,
                parts,
                next_stage_id: stages.len() as StageId + 1,
                stages: stages.into_iter().enumerate().map(|(i, parts)| Stage { id: i as StageId + 1, parts }).collect(),
                throttle: 0.0,
                kinematics,
                orbit: None,
                trajectory: Trajectory::default(),
                surface: None,
                kind: VesselKind::Debris,
                launched_ut: ut,
                dirty: true,
                sunlit: true,
                sunlight: 1.0,
                ambient_atm: 0.0,
                bus_gauge: Gauge::Nominal,
                coolant,
                fault: None,
                assume_flown: false,
                held_for_ground: false,
                carried: None,
                placed: true,
                stood: None,
                attitude: Default::default(),
            },
        );
        if let Some(v) = self.vessels.get_mut(&id) {
            v.kind = v.classify(&self.roster);
        }
        Ok(id)
    }

    /// Splits `sets` off `vessel` into new vessels, one per set. Each set
    /// must be a connected subtree that does not contain the vessel's root.
    /// Returns the new vessel ids, in the order of `sets`.
    pub fn split(
        &mut self,
        vessel: VesselId,
        sets: &[(Vec<PartId>, Option<Kinematics>)],
    ) -> Result<Vec<VesselId>, WorldError> {
        let v = self.vessels.get(&vessel).ok_or(WorldError::UnknownVessel(vessel))?;
        // Validate everything before changing anything.
        let mut taken: BTreeSet<PartId> = BTreeSet::new();
        for (set, _) in sets {
            if set.is_empty() {
                return Err(WorldError::Invalid("empty part set".into()));
            }
            let members: BTreeSet<PartId> = set.iter().copied().collect();
            if members.len() != set.len() {
                return Err(WorldError::Invalid("a part is listed twice in one set".into()));
            }
            let mut roots = 0;
            for id in set {
                let part = v.part(*id).ok_or(WorldError::UnknownPart(*id))?;
                if !taken.insert(*id) {
                    return Err(WorldError::Invalid(format!("part {id} is in more than one set")));
                }
                if part.parent == 0 {
                    return Err(WorldError::Invalid(format!("part {id} is the root of vessel {vessel}")));
                }
                if !members.contains(&part.parent) {
                    roots += 1;
                }
            }
            if roots != 1 {
                return Err(WorldError::Invalid(format!(
                    "a part set must be one connected subtree; this one has {roots} roots"
                )));
            }
        }
        // What is left must be connected too: no remaining part may hang
        // below a departing one.
        for p in &v.parts {
            if !taken.contains(&p.id) && taken.contains(&p.parent) {
                return Err(WorldError::Invalid(format!(
                    "part {} would be left attached to departing part {}",
                    p.id, p.parent
                )));
            }
        }

        // Each piece takes its share of the coolant, as warm as it is now
        // (thermal.md THERM-7).
        let ut = self.ut;
        let coolant = v.coolant;

        let mut new_ids = Vec::new();
        for (set, kin) in sets {
            let id = self.mint_vessel_id();
            new_ids.push(id);
            let members: BTreeSet<PartId> = set.iter().copied().collect();
            let Some(v) = self.vessels.get_mut(&vessel) else { continue };
            let (mut gone, kept): (Vec<Part>, Vec<Part>) =
                std::mem::take(&mut v.parts).into_iter().partition(|p| members.contains(&p.id));
            v.parts = kept;
            for p in &mut gone {
                if !members.contains(&p.parent) {
                    p.parent = 0;
                }
            }
            // Its stages are the vessel's with its own parts in them
            // (`normalise_keeping` takes the others out).
            let stages = v.stages.clone();
            let next_stage_id = v.next_stage_id;
            let mut new = Vessel {
                bus_gauge: Default::default(),
                coolant: coolant.and_then(|c| c.piece(&gone, ut)),
                id,
                name: format!("{} Debris", v.name),
                revision: 1,
                parts: gone,
                stages,
                next_stage_id,
                throttle: 0.0,
                kinematics: kin.unwrap_or(v.kinematics),
                // A piece starts where physics has it; if the vessel was on
                // rails the caller puts the piece on rails too.
                orbit: None,
                trajectory: Trajectory::default(),
                surface: None,
                kind: VesselKind::Debris,
                launched_ut: v.launched_ut,
                dirty: true,
                sunlit: v.sunlit,
                sunlight: v.sunlight,
                ambient_atm: v.ambient_atm,
                fault: None,
                assume_flown: v.assume_flown,
                held_for_ground: false,
                carried: None,
                placed: false,
                stood: None,
                // A vessel that separates keeps the switches (CTL-7) and
                // the frame (CTL-25); SAS holds what the piece has at its
                // first controlled frame.
                attitude: Attitude {
                    sas: v.attitude.sas,
                    sas_mode: v.attitude.sas_mode,
                    rcs: v.attitude.rcs,
                    frame: v.attitude.frame,
                    low: v.attitude.low,
                    ..Default::default()
                },
            };
            new.normalise_keeping(false);
            new.kind = new.classify(&self.roster);
            self.vessels.insert(id, new);
        }
        if let Some(v) = self.vessels.get_mut(&vessel) {
            v.coolant = coolant.and_then(|c| c.piece(&v.parts, ut));
            v.revision += 1;
            v.stood = None;
            v.dirty = true;
            v.normalise();
            v.kind = v.classify(&self.roster);
        }
        Ok(new_ids)
    }

    /// Separates `vessel` at the joint between `part` and its parent: `part`
    /// and everything below it become a new vessel, placed where they
    /// rigidly are ([`separated_kinematics`]). The server's own decision
    /// (staging a decoupler; undocking later). Returns the new vessel's id.
    pub fn separate(&mut self, vessel: VesselId, part: PartId) -> Result<VesselId, WorldError> {
        let v = self.vessels.get(&vessel).ok_or(WorldError::UnknownVessel(vessel))?;
        let kinematics = separated_kinematics(v, part).ok_or(WorldError::UnknownPart(part))?;
        let set = subtree(v, part);
        let new = self.split(vessel, &[(set, Some(kinematics))])?;
        new.first().copied().ok_or_else(|| WorldError::Invalid("the separation made no vessel".into()))
    }

    /// Destroys `parts` of `vessel` (a crash, VES-1): their kerbals die
    /// (CREW-5), and what hung from a destroyed part becomes a vessel of
    /// its own, placed where it was and moving as that piece of the whole
    /// did ([`separated_kinematics`]). The piece holding the root part, if
    /// the root survives, stays `vessel`; if the root is destroyed every
    /// piece is a new vessel and `vessel` ends, as it does when nothing is
    /// left. Ids not of `vessel`'s parts are ignored; none of them is
    /// refused.
    pub fn destroy_parts(&mut self, vessel: VesselId, parts: &[PartId]) -> Result<BreakUp, WorldError> {
        let v = self.vessels.get(&vessel).ok_or(WorldError::UnknownVessel(vessel))?;
        let gone: BTreeSet<PartId> = parts.iter().copied().filter(|p| v.part(*p).is_some()).collect();
        if gone.is_empty() {
            return Err(WorldError::Invalid(format!("none of the parts is of vessel {vessel}")));
        }
        let root_survives = !gone.contains(&v.root());
        let aboard: Vec<String> = v.parts.iter().filter(|p| gone.contains(&p.id)).flat_map(|p| p.crew.iter().flatten().cloned()).collect();
        // Each surviving part on a destroyed one heads a piece; where it is
        // is worked out while the vessel is whole.
        let heads: Vec<(PartId, Option<Kinematics>)> = v
            .parts
            .iter()
            .filter(|p| !gone.contains(&p.id) && p.parent != 0 && gone.contains(&p.parent))
            .map(|p| (p.id, separated_kinematics(v, p.id)))
            .collect();
        self.crew_lost(&aboard);
        let ut = self.ut;
        let v = self.vessels.get_mut(&vessel).ok_or(WorldError::UnknownVessel(vessel))?;
        // A destroyed tank's share of the coolant is lost with it (THERM-7).
        v.parts.retain(|p| !gone.contains(&p.id));
        v.coolant = v.coolant.and_then(|c| c.piece(&v.parts, ut));
        v.stood = None;
        let sets: Vec<(Vec<PartId>, Option<Kinematics>)> = heads.into_iter().map(|(head, k)| (subtree(v, head), k)).collect();
        v.revision += 1;
        v.dirty = true;
        v.normalise();
        v.kind = v.classify(&self.roster);
        let new = if sets.is_empty() { Vec::new() } else { self.split(vessel, &sets)? };
        let survives = root_survives && self.vessels.get(&vessel).is_some_and(|v| !v.parts.is_empty());
        if !survives {
            self.vessels.remove(&vessel);
            if self.active_vessel == vessel {
                self.active_vessel = 0;
            }
        }
        Ok(BreakUp { survives, new })
    }

    /// Living kerbals in no part's seats (CREW-2).
    pub fn available_crew(&self) -> Vec<&Kerbal> {
        let aboard: BTreeSet<&str> = self.vessels.values().flat_map(|v| &v.parts).flat_map(|p| p.crew.iter().flatten()).map(String::as_str).collect();
        self.roster.iter().filter(|k| k.fate == Fate::Alive && !aboard.contains(k.name.as_str())).collect()
    }

    /// Seat kerbals in a vessel just launched (CREW-2): each `(part,
    /// seat, name)` puts the kerbal in that seat of the vessel's part at
    /// that index of the craft it was launched from (its parts are in craft
    /// order). Who goes where is chosen before ([`crate::crew`]); each must
    /// be available and in one seat. Nothing changes unless all are seated.
    pub fn seat_crew(&mut self, vessel: VesselId, seated: &[(usize, u32, String)]) -> Result<(), WorldError> {
        let available: BTreeSet<String> = self.available_crew().iter().map(|k| k.name.clone()).collect();
        let v = self.vessels.get(&vessel).ok_or(WorldError::UnknownVessel(vessel))?;
        let mut names = BTreeSet::new();
        for (part, seat, name) in seated {
            let seats = v.parts.get(*part).and_then(|p| p.def()).map_or(0, |d| d.seats.len());
            if *seat as usize >= seats {
                let title = v.parts.get(*part).and_then(|p| p.def()).map_or("part", |d| d.title.as_str());
                return Err(WorldError::Invalid(format!("{}'s {title} has no seat {}", v.name, seat + 1)));
            }
            if !available.contains(name) {
                return Err(WorldError::Invalid(format!("{name} is not available")));
            }
            if !names.insert(name) {
                return Err(WorldError::Invalid(format!("{name} is in two seats")));
            }
        }
        let v = self.vessels.get_mut(&vessel).ok_or(WorldError::UnknownVessel(vessel))?;
        for (part, seat, name) in seated {
            let crew = &mut v.parts[*part].crew;
            let seat = *seat as usize;
            if crew.len() <= seat {
                crew.resize(seat + 1, None);
            }
            crew[seat] = Some(name.clone());
        }
        v.kind = v.classify(&self.roster);
        Ok(())
    }

    /// Play this world by `rules` from now on. Under immortal crew the
    /// dead of a world played by others live again, and are available.
    pub fn play_by(&mut self, rules: Rules) {
        self.rules = rules;
        if rules.immortal_crew {
            for k in &mut self.roster {
                k.fate = Fate::Alive;
            }
        }
    }

    /// `vessel` is lost with all aboard (terminated, or it reached the
    /// ground on rails); taking it out of the world is the caller's.
    pub fn lose_crew(&mut self, vessel: VesselId) {
        let Some(v) = self.vessels.get(&vessel) else { return };
        let aboard: Vec<String> = v.parts.iter().flat_map(|p| p.crew.iter().flatten().cloned()).collect();
        self.crew_lost(&aboard);
    }

    /// What becomes of kerbals whose seats are lost: the one place that
    /// decides it. They die with their parts (CREW-5); immortal, they are
    /// available as soon as those are gone.
    fn crew_lost(&mut self, names: &[String]) {
        if self.rules.immortal_crew {
            return;
        }
        for k in self.roster.iter_mut().filter(|k| names.contains(&k.name)) {
            k.fate = Fate::Dead;
        }
    }

    pub fn remove_vessel(&mut self, vessel: VesselId) -> Result<Vessel, WorldError> {
        let v = self.vessels.remove(&vessel).ok_or(WorldError::UnknownVessel(vessel))?;
        if self.active_vessel == vessel {
            self.active_vessel = 0;
        }
        Ok(v)
    }

    /// Bring the kinematics of every vessel on rails to the world's UT:
    /// what a desired world and a save are made from.
    pub fn settle(&mut self, bodies: &nova_sim::Ephemeris) {
        let ut = self.ut;
        for v in self.vessels.values_mut() {
            if let Some(k) = v.rails_kinematics(bodies, ut) {
                v.kinematics = k;
            }
        }
    }

    /// The vessel holding the part with this id.
    pub fn find_part(&self, part: PartId) -> Option<VesselId> {
        self.vessels.values().find(|v| v.part(part).is_some()).map(|v| v.id)
    }
}

/// The vessel the player flies once the active one has ended (its root
/// part was destroyed, or it was recovered or terminated). The server's
/// choice, never KSP's (proto/nova_control.proto, SetActiveVessel).
///
/// 1. A piece of the break-up that ended it, if one can be controlled (it
///    has a command part): the most massive, then the lowest id. `pieces`
///    are the vessels that break-up made, and nothing shed earlier.
/// 2. Otherwise the nearest of `nearby` that can be controlled: the caller
///    lists the vessels that are materialised and stable, each with its
///    distance from where the ended vessel was.
/// 3. Otherwise none (0). Wreckage that cannot be controlled is never
///    flown: the caller ends the flight.
pub fn choose_active(world: &World, pieces: &BTreeSet<VesselId>, nearby: &BTreeMap<VesselId, f64>) -> VesselId {
    let ut = world.ut;
    let piece = world
        .vessels
        .values()
        .filter(|v| pieces.contains(&v.id) && v.controllable(&world.roster))
        // max_by keeps the last of equals: the lower id is the greater.
        .max_by(|a, b| a.mass(ut, world.kerbal_mass_kg).total_cmp(&b.mass(ut, world.kerbal_mass_kg)).then(b.id.cmp(&a.id)));
    if let Some(v) = piece {
        return v.id;
    }
    nearby
        .iter()
        .filter(|(id, d)| d.is_finite() && world.vessels.get(id).is_some_and(|v| v.controllable(&world.roster)))
        .min_by(|a, b| a.1.total_cmp(b.1).then(a.0.cmp(b.0)))
        .map_or(0, |(id, _)| *id)
}

/// Angle of a body's prime meridian from inertial +X at `ut`, radians.
pub fn meridian(b: &nova_sim::Body, ut: f64) -> f64 {
    b.rotation.initial_rotation_rad + spin(b) * ut
}

/// A body's rotation rate about +Z, rad/s.
pub fn spin(b: &nova_sim::Body) -> f64 {
    if b.rotation.rotates && b.rotation.period_seconds != 0.0 {
        std::f64::consts::TAU / b.rotation.period_seconds
    } else {
        0.0
    }
}

pub(crate) fn quat_about_z(angle: f64) -> [f64; 4] {
    [0.0, 0.0, (0.5 * angle).sin(), (0.5 * angle).cos()]
}

/// The depth of a body's atmosphere, metres; 0 for none.
pub fn atmosphere_depth(b: &nova_sim::Body) -> f64 {
    b.atmosphere.as_ref().map_or(0.0, |a| a.depth_m.max(0.0))
}

/// The situation of a vessel on rails on `orbit`, in KSP's terms: escaping
/// if the orbit leaves the body's sphere of influence, sub-orbital if it
/// meets the surface or the atmosphere, orbiting otherwise.
pub fn orbit_situation(bodies: &nova_sim::Ephemeris, orbit: &Orbit) -> Situation {
    let Some(b) = trajectory::body(bodies, orbit.body) else { return Situation::Orbiting };
    let el = &orbit.elements;
    if crate::orbit::periapsis(el) < b.radius + atmosphere_depth(b) {
        Situation::SubOrbital
    } else if b.parent.is_some() && crate::orbit::apoapsis(el) > b.soi_radius {
        Situation::Escaping
    } else if b.parent.is_none() && !crate::orbit::closed(el) {
        Situation::Escaping
    } else {
        Situation::Orbiting
    }
}

/// `root` and everything below it.
pub fn subtree(v: &Vessel, root: PartId) -> Vec<PartId> {
    let mut out = vec![root];
    let mut members: BTreeSet<PartId> = BTreeSet::from([root]);
    // Parts are ordered parents-first, so one pass finds every descendant.
    for p in &v.parts {
        if members.contains(&p.parent) && members.insert(p.id) {
            out.push(p.id);
        }
    }
    out
}

pub(crate) fn quat_mul(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

pub(crate) fn quat_conj(q: [f64; 4]) -> [f64; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

pub(crate) fn quat_rotate(q: [f64; 4], v: [f64; 3]) -> [f64; 3] {
    let r = quat_mul(quat_mul(q, [v[0], v[1], v[2], 0.0]), quat_conj(q));
    [r[0], r[1], r[2]]
}

pub(crate) fn quat_unit(q: [f64; 4]) -> [f64; 4] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n > 0.0 && n.is_finite() {
        [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// A part's rest pose, in KSP's part axes: position, and rotation as a
/// Unity quaternion. The identity where the craft gave none.
fn rest_pose(p: &Part) -> ([f64; 3], [f64; 4]) {
    let position = p.placement.org_pos.as_ref().map_or([0.0; 3], |v| [v.x as f64, v.y as f64, v.z as f64]);
    let rotation = match &p.placement.org_rot {
        Some(q) if [q.x, q.y, q.z, q.w].iter().any(|x| *x != 0.0) => quat_unit([q.x as f64, q.y as f64, q.z as f64, q.w as f64]),
        _ => [0.0, 0.0, 0.0, 1.0],
    };
    (position, rotation)
}

/// Where a part is relative to its vessel's root part, from the two rest
/// poses: `offset` in the root's own axes (the protocol's), metres, and the
/// part's attitude relative to the root's.
///
/// Rest poses are in KSP's part axes and the craft's frame; the protocol's
/// part axes have Y and Z swapped, which also turns a Unity quaternion
/// `(x, y, z, w)` into `(-x, -z, -y, w)`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RelativePose {
    pub offset: [f64; 3],
    pub rotation: [f64; 4],
}

pub fn relative_pose(v: &Vessel, part: PartId) -> Option<RelativePose> {
    let root = v.parts.first()?;
    let part = v.part(part)?;
    let (root_position, root_rotation) = rest_pose(root);
    let (position, rotation) = rest_pose(part);
    let in_craft = [position[0] - root_position[0], position[1] - root_position[1], position[2] - root_position[2]];
    let in_root = quat_rotate(quat_conj(root_rotation), in_craft);
    let relative = quat_mul(quat_conj(root_rotation), rotation);
    Some(RelativePose {
        offset: [in_root[0], in_root[2], in_root[1]],
        rotation: [-relative[0], -relative[2], -relative[1], relative[3]],
    })
}

/// The kinematics of something held rigidly at `pose` from a vessel root
/// that is at `k`: the position and attitude exactly, and the motion of
/// that point of the rigid whole (the root's velocity plus the rate crossed
/// with the offset; the same rate).
pub fn carried(k: &Kinematics, pose: &RelativePose) -> Kinematics {
    let offset = quat_rotate(k.rotation, pose.offset);
    let w = k.angular_velocity;
    let lever = [w[1] * offset[2] - w[2] * offset[1], w[2] * offset[0] - w[0] * offset[2], w[0] * offset[1] - w[1] * offset[0]];
    Kinematics {
        position: [k.position[0] + offset[0], k.position[1] + offset[1], k.position[2] + offset[2]],
        velocity: [k.velocity[0] + lever[0], k.velocity[1] + lever[1], k.velocity[2] + lever[2]],
        rotation: quat_unit(quat_mul(k.rotation, pose.rotation)),
        ..*k
    }
}

/// Where the vessel that `part` and everything below it would form is,
/// and how it moves, at the moment it leaves `v`: the piece of the rigid
/// whole. A vessel the server's physics holds is placed from its body
/// instead (`physics::Physics::split`).
pub fn separated_kinematics(v: &Vessel, part: PartId) -> Option<Kinematics> {
    Some(carried(&v.kinematics, &relative_pose(v, part)?))
}

/// The attitude of a part whose rest rotation (a Unity quaternion, in the
/// craft's frame) is `placement`'s, when the craft's frame stands at
/// `frame`. The identity where the craft gave no rotation.
pub fn turned_by_rest_rotation(frame: [f64; 4], placement: &Placement) -> [f64; 4] {
    match &placement.org_rot {
        Some(q) if [q.x, q.y, q.z, q.w].iter().any(|x| *x != 0.0) && !(q.x == 0.0 && q.y == 0.0 && q.z == 0.0) => {
            let r = quat_unit([q.x as f64, q.y as f64, q.z as f64, q.w as f64]);
            // To the protocol's part axes (Y and Z swapped): see RelativePose.
            quat_unit(quat_mul(frame, [-r[0], -r[2], -r[1], r[3]]))
        }
        _ => frame,
    }
}

/// The quaternion (x, y, z, w) of the rotation whose matrix has these
/// columns, which must be orthonormal and right-handed.
fn quat_from_columns(x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> [f64; 4] {
    let (m00, m10, m20) = (x[0], x[1], x[2]);
    let (m01, m11, m21) = (y[0], y[1], y[2]);
    let (m02, m12, m22) = (z[0], z[1], z[2]);
    let trace = m00 + m11 + m22;
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, 0.25 * s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [0.25 * s, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(m01 + m10) / s, 0.25 * s, (m12 + m21) / s, (m02 - m20) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(m02 + m20) / s, (m12 + m21) / s, 0.25 * s, (m10 - m01) / s]
    };
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
}

/// Where a craft whose root part is `root_height` above its lowest point
/// stands on `site` at `ut`: on the surface, moving with the ground, its
/// root part's axes along east, north and up (`LaunchSite` in
/// proto/nova_control.proto). `None` if the site's body is not in `bodies`.
pub fn launch_site(bodies: &nova_sim::Ephemeris, site: &LaunchSite, root_height: f64, ut: f64) -> Option<Kinematics> {
    let b = bodies.bodies().iter().find(|b| b.id.0 == site.body)?;
    let omega = spin(b);
    let theta = meridian(b, ut) + site.longitude;
    let lat = site.latitude;
    let r = b.radius + site.altitude + root_height;
    let up = [lat.cos() * theta.cos(), lat.cos() * theta.sin(), lat.sin()];
    let east = [-theta.sin(), theta.cos(), 0.0];
    let north = [-lat.sin() * theta.cos(), -lat.sin() * theta.sin(), lat.cos()];
    let position = [r * up[0], r * up[1], r * up[2]];
    // omega × r, with omega along +Z.
    let velocity = [-omega * position[1], omega * position[0], 0.0];
    Some(Kinematics {
        body: site.body,
        position,
        velocity,
        rotation: quat_from_columns(east, north, up),
        angular_velocity: [0.0, 0.0, omega],
        situation: Situation::Prelaunch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kin() -> Kinematics {
        Kinematics {
            body: 1,
            position: [700_000.0, 0.0, 0.0],
            velocity: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            angular_velocity: [0.0; 3],
            situation: Situation::Prelaunch,
        }
    }

    fn launched() -> (World, VesselId) {
        let mut w = World::new("t");
        let v = w.launch("two-stage", kin()).unwrap();
        (w, v)
    }

    /// Every part has a unique id, exactly one root per vessel, and parents
    /// come before children.
    fn assert_well_formed(w: &World) {
        let mut seen = BTreeSet::new();
        for v in w.vessels.values() {
            assert!(!v.parts.is_empty());
            let mut placed = BTreeSet::new();
            for (i, p) in v.parts.iter().enumerate() {
                assert!(seen.insert(p.id), "part {} appears twice", p.id);
                assert_eq!(p.parent == 0, i == 0, "vessel {} part {}", v.id, p.id);
                if p.parent != 0 {
                    assert!(placed.contains(&p.parent), "part {} before its parent", p.id);
                }
                placed.insert(p.id);
            }
            for s in &v.stages {
                for id in &s.parts {
                    assert!(placed.contains(id));
                }
            }
        }
    }

    fn all_parts(w: &World) -> BTreeSet<PartId> {
        w.vessels.values().flat_map(|v| v.part_ids()).collect()
    }

    #[test]
    fn an_empty_command_pod_has_no_authority_and_is_debris() {
        // CMD-5: a crewed command part gives no authority by itself.
        let catalog = Catalog::builtin();
        let craft = crate::catalog::CraftDef {
            name: "pod".into(),
            title: "Pod".into(),
            root_height: 0.0,
            parts: vec![crate::catalog::CraftPart {
                part: "crewPod".into(),
                parent: None,
                stage: None,
                feeds: vec![],
                placement: Default::default(),
                tanks: None,
                antenna_relay: false, legs_extended: false,
                shape: Default::default(),
                seat_titles: Vec::new(), source: (0, 0),
            }],
        };
        let mut w = World::new("t");
        w.roster = starting_roster();
        let v = w.launch_craft(catalog, &craft, kin()).unwrap();
        let vessel = &w.vessels[&v];
        assert_eq!(vessel.parts[0].crew, vec![None, None], "one empty entry per seat");
        assert_eq!(vessel.authority_source(&w.roster, w.ut), AuthoritySource::None);
        assert!(!vessel.authority(&w.roster, w.ut));
        assert!(!vessel.controllable(&w.roster));
        assert_eq!(vessel.classify(&w.roster), VesselKind::Debris);
        assert_eq!(vessel.kind, VesselKind::Debris);

        // A pilot at Flight Controls: authority without limit of a store.
        w.vessels.get_mut(&v).unwrap().parts[0].crew[0] = Some("Jebediah Kerman".into());
        let vessel = &w.vessels[&v];
        assert_eq!(vessel.authority_source(&w.roster, w.ut), AuthoritySource::Pilot);
        assert!(vessel.controllable(&w.roster) && vessel.pilot_at(&w.roster, catalog::Console::Flight));
        assert!(!vessel.pilot_at(&w.roster, catalog::Console::Remote));
        assert_eq!(vessel.classify(&w.roster), VesselKind::Ship);
        // A pilot who has died flies nothing.
        w.crew_lost(&["Jebediah Kerman".to_string()]);
        assert_eq!(w.vessels[&v].authority_source(&w.roster, w.ut), AuthoritySource::None);
    }

    #[test]
    fn the_next_active_vessel_is_a_controllable_piece_then_the_nearest_controllable_vessel_and_never_wreckage() {
        let k = Kinematics { body: 1, position: [700_000.0, 0.0, 0.0], velocity: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], angular_velocity: [0.0; 3], situation: Situation::Orbiting };
        let mut w = World::new("t");
        let none = BTreeMap::new();
        assert_eq!(choose_active(&w, &BTreeSet::new(), &none), 0, "no vessel: none is active");

        // A two-stage craft broken in two: the core with its RTG (it can be
        // controlled, and is light) and everything else (heavy, and not).
        let core = w.launch("two-stage", k).unwrap();
        let ids = w.vessels[&core].part_ids();
        let wreck = w.split(core, &[(ids[2..].to_vec(), None)]).unwrap()[0];
        let (a, b) = (w.launch("probe", k).unwrap(), w.launch("probe", k).unwrap());
        let mass = |w: &World, id: VesselId| w.vessel_mass(id);
        assert!(w.vessels[&core].controllable(&w.roster) && !w.vessels[&wreck].controllable(&w.roster));
        assert!(mass(&w, wreck) > mass(&w, core) && mass(&w, core) > mass(&w, a) && mass(&w, a) == mass(&w, b));
        assert_eq!((w.vessels[&core].kind, w.vessels[&wreck].kind), (VesselKind::Probe, VesselKind::Debris));

        let pieces = |ids: &[VesselId]| ids.iter().copied().collect::<BTreeSet<_>>();
        let near = |list: &[(VesselId, f64)]| list.iter().copied().collect::<BTreeMap<_, _>>();
        assert_eq!(choose_active(&w, &pieces(&[core, wreck]), &none), core, "among the pieces, the one that can be controlled, light as it is");
        assert_eq!(choose_active(&w, &pieces(&[wreck]), &none), 0, "wreckage is not flown: a piece that cannot be controlled is no choice");
        assert_eq!(choose_active(&w, &pieces(&[wreck]), &near(&[(a, 900.0), (b, 20.0)])), b, "no controllable piece: the nearest controllable vessel");
        assert_eq!(choose_active(&w, &pieces(&[]), &near(&[(wreck, 1.0), (a, 900.0)])), a, "the nearest that can be controlled, not the nearest");
        assert_eq!(choose_active(&w, &pieces(&[a, b]), &none), a, "equal in everything: the lowest id");
        assert_eq!(choose_active(&w, &pieces(&[]), &near(&[(a, 5.0), (b, 5.0)])), a, "equally near: the lowest id");
        assert_eq!(choose_active(&w, &pieces(&[9999]), &near(&[(9998, 1.0)])), 0, "vessels that no longer exist are not chosen");
        assert_eq!(choose_active(&w, &pieces(&[core]), &near(&[(a, 1.0)])), core, "a controllable piece before any other vessel, however near");
        // Vessels that are neither pieces nor listed as near are not
        // considered at all, controllable or not.
        assert_eq!(choose_active(&w, &pieces(&[]), &none), 0);
        // It only answers; setting the active vessel is the core's.
        assert_eq!(w.active_vessel, 0);
    }

    #[test]
    fn split_conserves_parts_and_mass_and_keeps_the_root_side_identity() {
        let (mut w, v) = launched();
        let before_parts = all_parts(&w);
        let before_mass = w.vessels[&v].mass(0.0, 0.0);
        let root = w.vessels[&v].root();
        let decoupler = w.vessels[&v].parts.iter().find(|p| p.is_decoupler()).unwrap().id;
        let set = subtree(&w.vessels[&v], decoupler);
        assert_eq!(set.len(), 3);

        let new = w.split(v, &[(set.clone(), None)]).unwrap();
        assert_well_formed(&w);
        assert_eq!(all_parts(&w), before_parts);
        assert_eq!(w.vessels[&v].root(), root);
        assert_eq!(w.vessels[&v].revision, 2);
        assert_eq!(w.vessels[&new[0]].root(), decoupler);
        let after_mass: f64 = w.vessels.values().map(|x| x.mass(0.0, 0.0)).sum();
        assert!((after_mass - before_mass).abs() < 1e-9);
        // Stages follow their parts.
        assert_eq!(w.vessels[&v].stages.len(), 1);
        assert_eq!(w.vessels[&new[0]].stages.len(), 2);
    }

    /// Two tanks of ammonia, 100 L and 60 L, on a core, the second with a
    /// panel on it, launched with half its cold spent.
    fn half_warm() -> (World, VesselId, [PartId; 3]) {
        use crate::power_tests::{coolant_tank, part};
        let craft = vec![part("probeCore", None), coolant_tank(0, 100.0, 100.0), coolant_tank(0, 100.0, 60.0), part("radiator", Some(2))];
        let (mut w, v) = crate::power_tests::launch(Catalog::builtin(), craft, true);
        w.ut = 50.0;
        let vessel = w.vessels.get_mut(&v).unwrap();
        let c = vessel.coolant.as_mut().unwrap();
        assert_eq!(c.litres, 160.0);
        // On its way: half of it is left at the world's time.
        c.cold = Level { ut: 0.0, value: 0.5 * c.capacity_j + 50.0 * 1000.0, rate: -1000.0 };
        let ids = vessel.part_ids();
        (w, v, [ids[1], ids[2], ids[3]])
    }

    #[test]
    fn therm_7_split_leaves_both_pieces_at_the_same_warm_share() {
        let (mut w, v, [_, second, panel]) = half_warm();
        let whole = w.vessels[&v].coolant.unwrap();
        assert!((crate::thermal::warm_share(&whole, w.ut) - 0.5).abs() < 1e-12);
        let new = w.split(v, &[(vec![second, panel], None)]).unwrap()[0];
        let (a, b) = (w.vessels[&v].coolant.unwrap(), w.vessels[&new].coolant.unwrap());
        assert!((a.litres - 100.0).abs() < 1e-9 && (b.litres - 60.0).abs() < 1e-9, "each the litres in its tanks: {a:?} {b:?}");
        for c in [&a, &b] {
            assert!((crate::thermal::warm_share(c, w.ut) - 0.5).abs() < 1e-12, "{c:?}");
        }
        assert!((a.capacity_j + b.capacity_j - whole.capacity_j).abs() < 1e-6);
        assert!((a.cold.at(w.ut, a.capacity_j) + b.cold.at(w.ut, b.capacity_j) - whole.cold.at(w.ut, whole.capacity_j)).abs() < 1e-6);
    }

    #[test]
    fn therm_7_a_piece_with_no_ammonia_has_no_coolant_and_the_rest_keeps_all_of_it() {
        let (mut w, v, [.., panel]) = half_warm();
        let whole = w.vessels[&v].coolant;
        let new = w.split(v, &[(vec![panel], None)]).unwrap()[0];
        assert_eq!(w.vessels[&new].coolant, None);
        assert_eq!(w.vessels[&v].coolant, whole, "to the bit, on the segment it was on");
    }

    #[test]
    fn therm_7_staging_away_the_only_coolant_leaves_none() {
        let (mut w, v, [first, second, _]) = half_warm();
        let mut sims = crate::resources::Sims::strict();
        let bodies = nova_sim::Ephemeris::new(nova_sim::fixtures::kerbol_bodies());
        sims.sync(&mut w, &bodies);
        w.separate(v, first).unwrap();
        w.separate(v, second).unwrap();
        assert_eq!(w.vessels[&v].coolant, None);
        sims.sync(&mut w, &bodies);
        sims.advance(&mut w, &bodies, 1000.0);
        assert!(w.vessels.values().all(|v| v.fault.is_none()));
        assert_eq!(w.vessels[&v].coolant, None);
    }

    #[test]
    fn therm_7_a_destroyed_tank_takes_its_share_of_the_coolant_with_it() {
        let (mut w, v, [first, second, _]) = half_warm();
        // The panel on the destroyed tank comes off with none.
        let broke = w.destroy_parts(v, &[second]).unwrap();
        assert_eq!(broke.new.iter().map(|p| w.vessels[p].coolant).collect::<Vec<_>>(), vec![None]);
        let left = w.vessels[&v].coolant.unwrap();
        assert!((left.litres - 100.0).abs() < 1e-9);
        assert!((crate::thermal::warm_share(&left, w.ut) - 0.5).abs() < 1e-12);
        w.destroy_parts(v, &[first]).unwrap();
        assert_eq!(w.vessels[&v].coolant, None);
        // With the root goes the vessel; its tanks are vessels of their
        // own, each as warm as it was.
        let (mut w, v, _) = half_warm();
        let root = w.vessels[&v].root();
        let broke = w.destroy_parts(v, &[root]).unwrap();
        let litres: Vec<f64> = broke.new.iter().map(|p| w.vessels[p].coolant.unwrap().litres).collect();
        assert!((litres[0] - 100.0).abs() < 1e-9 && (litres[1] - 60.0).abs() < 1e-9, "{litres:?}");
        for p in &broke.new {
            assert!((crate::thermal::warm_share(&w.vessels[p].coolant.unwrap(), w.ut) - 0.5).abs() < 1e-12);
        }
    }

    #[test]
    fn split_refuses_sets_that_are_not_a_subtree_and_changes_nothing() {
        let (mut w, v) = launched();
        let ids = w.vessels[&v].part_ids();
        let before = w.clone();
        // The root.
        assert!(w.split(v, &[(vec![ids[0]], None)]).is_err());
        // Two unconnected parts.
        assert!(w.split(v, &[(vec![ids[1], ids[7]], None)]).is_err());
        // A part with its child left behind.
        assert!(w.split(v, &[(vec![ids[5]], None)]).is_err());
        // The same part in two sets.
        assert!(w.split(v, &[(vec![ids[7]], None), (vec![ids[7]], None)]).is_err());
        // Unknown part, empty set, unknown vessel.
        assert!(w.split(v, &[(vec![999], None)]).is_err());
        assert!(w.split(v, &[(vec![], None)]).is_err());
        assert!(w.split(99, &[(vec![ids[7]], None)]).is_err());
        assert_eq!(w, before);
    }

    /// VES-1: a crash destroying a part with parts beyond it leaves each
    /// part that hung from it heading a vessel of its own, with all below
    /// it; the vessel keeps its id and the rest. Nothing else is lost.
    #[test]
    fn destroying_a_part_makes_a_vessel_of_each_piece_that_hung_from_it() {
        let (mut w, v) = launched();
        let ids = w.vessels[&v].part_ids();
        // ids[2] is the cryo tank: the mono tank and the engine (which
        // carries the whole booster) hang from it.
        let hanging: Vec<PartId> = w.vessels[&v].parts.iter().filter(|p| p.parent == ids[2]).map(|p| p.id).collect();
        assert!(hanging.len() >= 2);
        let below: Vec<Vec<PartId>> = hanging.iter().map(|h| subtree(&w.vessels[&v], *h)).collect();
        let r = w.destroy_parts(v, &[ids[2]]).unwrap();
        assert_well_formed(&w);
        assert!(r.survives);
        assert_eq!(r.new.len(), hanging.len());
        for (new, parts) in r.new.iter().zip(&below) {
            assert_eq!(&w.vessels[new].part_ids(), parts, "a piece is the part that hung there and all below it");
        }
        assert_eq!(w.vessels[&v].part_ids(), vec![ids[0], ids[1]], "the root's side keeps the id");
        let left: BTreeSet<PartId> = ids.iter().copied().filter(|p| *p != ids[2]).collect();
        assert_eq!(all_parts(&w), left);
    }

    /// VES-1: the root destroyed, every piece is a new vessel and the
    /// vessel ends; with nothing left, it ends too.
    #[test]
    fn destroying_the_root_ends_the_vessel_and_every_piece_is_new() {
        let (mut w, v) = launched();
        w.active_vessel = v;
        let ids = w.vessels[&v].part_ids();
        let next = w.next_vessel_id;
        let r = w.destroy_parts(v, &[ids[0]]).unwrap();
        assert_well_formed(&w);
        assert!(!r.survives && !w.vessels.contains_key(&v));
        assert_eq!(w.active_vessel, 0);
        assert!(!r.new.is_empty() && r.new.iter().all(|id| *id >= next), "every piece has a new id: {:?}", r.new);
        assert_eq!(all_parts(&w), ids[1..].iter().copied().collect());

        let (mut w, v) = launched();
        let ids = w.vessels[&v].part_ids();
        let r = w.destroy_parts(v, &ids).unwrap();
        assert_eq!(r, BreakUp { survives: false, new: vec![] });
        assert!(w.vessels.is_empty());
    }

    #[test]
    fn destroying_nothing_of_the_vessel_is_refused_and_changes_nothing() {
        let (mut w, v) = launched();
        let ids = w.vessels[&v].part_ids();
        let before = w.clone();
        assert!(matches!(w.destroy_parts(v, &[999]), Err(WorldError::Invalid(_))));
        assert!(matches!(w.destroy_parts(99, &[ids[1]]), Err(WorldError::UnknownVessel(99))));
        assert_eq!(w, before);
    }

    fn close3(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-6)
    }

    #[test]
    fn a_separated_vessel_is_where_its_root_part_rigidly_was() {
        let mut w = World::new("t");
        let catalog = Catalog::builtin();
        let v = w.launch_from(catalog, "two-stage", kin()).unwrap();
        // Give the stack rest poses: 1 m apart down KSP's -Y.
        let ids = w.vessels[&v].part_ids();
        {
            let vessel = w.vessels.get_mut(&v).unwrap();
            for (i, p) in vessel.parts.iter_mut().enumerate() {
                p.placement.org_pos = Some(nova_proto::save::Vec3 { x: 0.0, y: -(i as f32), z: 0.0 });
            }
            // Root axes: protocol +Z (KSP +Y, the stack axis) along inertial
            // +X, by a quarter turn about +Y.
            let h = std::f64::consts::FRAC_1_SQRT_2;
            vessel.kinematics.rotation = [0.0, h, 0.0, h];
            vessel.kinematics.velocity = [1.0, 2.0, 3.0];
        }
        let decoupler = ids[5];
        let k = separated_kinematics(&w.vessels[&v], decoupler).unwrap();
        // 5 m down the stack is 5 m along inertial -X.
        assert!(close3(k.position, [700_000.0 - 5.0, 0.0, 0.0]), "{:?}", k.position);
        assert_eq!(k.velocity, [1.0, 2.0, 3.0]);
        assert_eq!(k.rotation, w.vessels[&v].kinematics.rotation);

        // The root itself is where the vessel is.
        let k0 = separated_kinematics(&w.vessels[&v], ids[0]).unwrap();
        assert!(close3(k0.position, w.vessels[&v].kinematics.position));

        let new = w.separate(v, decoupler).unwrap();
        assert_well_formed(&w);
        assert_eq!(w.vessels[&new].root(), decoupler);
        assert_eq!(w.vessels[&new].part_ids(), ids[5..].to_vec());
        assert!(close3(w.vessels[&new].kinematics.position, k.position));
        // Rest poses are kept as launched, so a piece of the piece is placed
        // relative to the piece's own root: 2 m further down.
        let k2 = separated_kinematics(&w.vessels[&new], ids[7]).unwrap();
        assert!(close3(k2.position, [700_000.0 - 7.0, 0.0, 0.0]), "{:?}", k2.position);
        assert!(w.separate(v, ids[0]).is_err(), "a vessel is not separated from its own root");
    }

    #[test]
    fn a_separated_vessels_attitude_follows_rest_rotations() {
        let (mut w, v) = launched();
        let ids = w.vessels[&v].part_ids();
        let h = std::f32::consts::FRAC_1_SQRT_2;
        {
            let vessel = w.vessels.get_mut(&v).unwrap();
            // The decoupler is mounted turned a quarter about KSP's +X.
            vessel.part_mut(ids[5]).unwrap().placement.org_rot = Some(nova_proto::save::Quat { x: h, y: 0.0, z: 0.0, w: h });
            // The root is mounted turned the same way, and the part hangs
            // 1 m along the craft's +Z.
            vessel.parts[0].placement.org_rot = Some(nova_proto::save::Quat { x: h, y: 0.0, z: 0.0, w: h });
            vessel.part_mut(ids[5]).unwrap().placement.org_pos = Some(nova_proto::save::Vec3 { x: 0.0, y: 0.0, z: 1.0 });
        }
        let k = separated_kinematics(&w.vessels[&v], ids[5]).unwrap();
        // Same rest rotation as the root: the same attitude as the vessel.
        assert!(k.rotation.iter().zip(&[0.0, 0.0, 0.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{:?}", k.rotation);
        // Craft +Z seen from a root turned a quarter about +X (Unity:
        // +Y goes to +Z) is the root's own +Y, which is the protocol's +Z.
        assert!(close3([k.position[0] - 700_000.0, k.position[1], k.position[2]], [0.0, 0.0, 1.0]), "{:?}", k.position);
    }

    #[test]
    fn ids_are_never_reused() {
        let (mut w, v) = launched();
        let first = all_parts(&w);
        w.remove_vessel(v).unwrap();
        let v2 = w.launch("two-stage", kin()).unwrap();
        assert_ne!(v, v2);
        assert!(all_parts(&w).is_disjoint(&first));
    }

    /// STAGE-21: a feed mark names a stage, and stays with it when the
    /// stages still to fire are reordered in flight; STAGE-42: a mark
    /// whose stage goes names none and feeds nothing.
    #[test]
    fn stage_21_a_mark_stays_with_its_stage_when_the_order_changes_in_flight() {
        let mut w = World::new("t");
        let v = w.launch("two-stage", kin()).unwrap();
        let vessel = w.vessels.get_mut(&v).unwrap();
        let id = |vessel: &Vessel, name: &str| vessel.parts.iter().find(|p| p.name == name).unwrap().id;
        let (tank, booster) = (id(vessel, "cryoTank"), id(vessel, "boosterEngine"));
        // The upper tank marked as feeding what the decoupler's stage
        // drops: the booster engine.
        let dropped = vessel.discard_stages()[&booster];
        vessel.part_mut(tank).unwrap().feeds = vec![dropped];
        let feeds = |vessel: &Vessel| {
            let stages = vessel.discard_stages();
            crate::world::tank_feeds_stage(stages[&tank], &vessel.part(tank).unwrap().feeds, stages[&booster])
        };
        assert!(feeds(vessel));

        // Every order of the three stages: the mark follows the decoupler's
        // stage, whatever its number.
        let decoupler_stage = vessel.stages[1].id;
        for to in [0, 2, 1, 0] {
            vessel.restage(|stages, _| crate::staging::move_stage(stages, decoupler_stage, to)).unwrap();
            let number = vessel.stage_numbers()[&decoupler_stage];
            assert_eq!(vessel.part(tank).unwrap().feeds, vec![number]);
            assert!(feeds(vessel), "the tank still feeds the booster after moving its stage to {to}");
        }
        // An empty stage added last renumbers every stage before it.
        let added = vessel.restage(|stages, next| crate::staging::add_stage(stages, next, 3)).unwrap();
        assert!(feeds(vessel));

        // A mark on a stage that is then removed names no stage.
        let number = vessel.stage_numbers()[&added];
        vessel.part_mut(tank).unwrap().feeds = vec![number, NEVER_DISCARDED];
        vessel.restage(|stages, _| crate::staging::remove_stage(stages, added, |_| String::new())).unwrap();
        assert_eq!(vessel.part(tank).unwrap().feeds, vec![NO_STAGE, NEVER_DISCARDED]);
        assert!(!vessel.discard_stages().values().any(|s| *s == NO_STAGE), "it names nothing a part leaves with");
    }
}
