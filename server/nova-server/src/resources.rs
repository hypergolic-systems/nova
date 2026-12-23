//! Resource simulation: one [`nova_solver::sim::Sim`] per resource group.
//!
//! This is the only module that knows about `nova_solver`. It does three
//! things:
//!
//! - turns a vessel into a solver problem ([`Layout`]): which stores and
//!   processes it has, and what reaches what;
//! - keeps a persistent simulation of that problem and moves it through
//!   time: [`Sims::advance`] to the UT KSP reports, [`Sims::sync`] after
//!   anything else changed (a demand, the structure, the orbit, a load);
//! - mirrors what the simulation says into the world, and reports exactly
//!   which parts changed ([`Changes`]) so that the server sends frames for
//!   those and nothing else.
//!
//! ## One simulation per resource group
//!
//! A *resource group* ([`GroupId`]) is the set of vessels joined by
//! logistics links: anything that lets a resource flow from one vessel to
//! another. A group is one solver problem, one simulation and one clock.
//! Being near each other does not make vessels a group: the physics bubble
//! couples rigid bodies, not resources.
//!
//! **There are no links yet, so every group has exactly one vessel**, and a
//! group's id is its vessel's. What exists is the indirection: simulations
//! are kept by group ([`Sims::group_of`] says which group a vessel is in),
//! are advanced by group, and fail by group. Linking two vessels will then
//! be a merge of two simulations into one, the same kind of rebuild as
//! docking ([`Sim::rebuild`] with a remap, the stores put back on the
//! segments the mirror holds), and unlinking a split; neither is built.
//!
//! Groups with no resource flow between them are independent (solver-spec
//! §5). That keeps a structure change in one group from rebuilding the
//! others, lets groups outside the physics bubble lag behind (architecture
//! §6), is what lets cycle skipping work at all (it needs every periodic
//! input of a simulation to share one period, and two vessels in different
//! orbits do not), and is what lets groups be advanced on different threads.
//!
//! ## Threads
//!
//! Advancing is a fork-join over groups ([`Sims::advance`]). The calling
//! thread gives each group that has events to process to a worker of a
//! fixed pool ([`crate::pool`]), waits, and then merges what the groups
//! report in group-id order. A task has exclusive use of its group's
//! simulation and of its member vessels in the world, and reads the body
//! table; nothing mutable is shared, and no group reads another's vessels.
//! The result is therefore the same, bit for bit, as advancing the groups
//! one after another, whatever the number of workers and however the tasks
//! are scheduled: the serial path is the same code run in a loop.
//!
//! The simulations stay owned by [`Sims`] on the calling thread; a worker
//! borrows one for the length of a task. A group with nothing due before
//! the target time only has its clock moved, and that is done on the
//! calling thread. Nothing is handed out unless at least two groups have
//! events and there is enough work between them to repay the hand-over
//! (`FAN_OUT_LOAD`), so a frame that only advances the flown vessel, or in
//! which a couple of small vessels each have one event, starts no task.
//!
//! ## The mirror
//!
//! The simulation is the authority; the world holds a copy of everything it
//! computes ([`Level`] segments, thrust fractions, device activities,
//! controller and alarm states). The copy is refreshed from the
//! simulation's *current state* for exactly the stores and processes its
//! events name, never from the events' own numbers. A save is the mirror.
//! Loading builds a new simulation from the mirror and has it adopt the
//! saved segments ([`Sim::adopt`]), so a loaded world is on the same
//! segments as the saved one. Watches, the sunlight schedule and demands
//! are all derived from the vessel and are registered again.
//!
//! ## How a vessel becomes a problem
//!
//! - Electric charge is one vessel-wide node; batteries are stores on it.
//! - A propellant has one node per *stage*: the parts that the same staging
//!   event discards ([`Vessel::discard_stages`]). A consumer (engine, fuel
//!   cell) draws from its own stage's node. A tank sits on its own stage's
//!   node, or, when it is marked as feeding other stages, on a node of its
//!   own with a one-way edge to each stage it feeds (decision D8,
//!   solver-spec §3.5). No fuel lines.
//! - Drain rank is the staging order: a store discarded earlier is drawn
//!   first and refilled last, wherever a consumer reaches both.
//! - Loads are served by class (power.md POW-18): avionics and the boil-off
//!   nothing prevents in [`CLASS_HIGH`]; cryocoolers, the boil-off they can
//!   prevent, and landing legs' motors in [`CLASS_SECOND`]; engines in
//!   [`CLASS_ENGINE`], whose demand is the throttle; the test load, lights
//!   and the refilling of a fuel cell's manifold in [`CLASS_LOW`] (the old
//!   `Priority.Low`, the default). Boil-off sits on a private node of its
//!   tank, so that it drains that tank and no other; its demand is the
//!   fraction the cryocooler leaves.
//! - Solar panels, RTGs and fuel cells are producers; a fuel cell is
//!   curtailed before panels and RTGs (POW-41).
//! - The heat bus carries *cold*, the room there is for heat (thermal.md
//!   THERM-1): what makes heat consumes cold, and a radiator is a producer
//!   of it, curtailed before anything that makes power. With heat on the
//!   bus a radiator would be a load, and a fuel cell would run only to give
//!   it something to reject (solver-spec §3.3 point 7).
//! - Coolant is a store of cold on that bus, full when it is cold, of a
//!   capacity by what the vessel's tanks of it held when the capacity was
//!   last worked out (THERM-7, [`crate::thermal::Coolant`]). Those tanks sit
//!   on one node of the vessel's, whatever stage they are in.
//! - An evaporator is a producer of cold after the radiators, fed from
//!   those tanks (THERM-8). A store's capacity is part of the problem, so
//!   the coolant's follows what the tanks hold in steps
//!   ([`GroupSim::step_coolant`]), each at the instant their total has
//!   fallen by [`COOLANT_STEP`] of their size, found by a watch on it. It
//!   does not come from the mirror's rates, which are those the advance
//!   began with.
//! - A battery charges and discharges at most at its rate (POW-4).
//! - A solar panel's demand is the fraction of its rating its vessel's
//!   layout gives ([`crate::thermal::layout`], POW-11), zero while it
//!   is folded or unfolding (POW-12), and is bound to the vessel's sunlight
//!   condition, which a periodic schedule switches at shadow entry and exit
//!   while the vessel is on rails. The condition's value in sunlight is the
//!   strength of sunlight at the vessel's distance ([`sun_strength`],
//!   POW-10): inside Kerbin's orbit a panel's activity passes 1.
//! - A radiator's demand is its rating where the vessel is against its
//!   vacuum figure (THERM-2), so in air it may pass 1. Sunlight costs a
//!   fixed radiator some of it, by the attitude the panels are rated at
//!   too. What it has in shadow beyond that is a second producer, bound to
//!   a `dark` condition which the sunlight schedule switches against the
//!   panels' own.
//! - An RTG's demand is what its decay has left of it, a step every 46
//!   days ([`catalog::rtg_decay`], POW-13).
//! - A fuel cell is switched by watches on the vessel's batteries together
//!   ([`Sim::watch_total`], POW-15), and runs all the time on a vessel with
//!   no battery. It draws from its manifold, a store of its own, which a
//!   load refills from the tanks of its stage when the manifold falls to a
//!   tenth, until it is full (POW-16). It uses cold for the heat it gives
//!   off, so it runs no further than its heat has somewhere to go (POW-14).
//! - An RCS part is an engine-class load on the propellant nodes of its
//!   stage, as an engine is (ENG-19); its demand is the mean of the
//!   nozzle throttles of the answer KSP applied (CTL-22).
//! - A reaction wheel draws from a store of its own, for the torque of the
//!   answer KSP applied, its rating for each axis at full torque; a load in
//!   the third class recharges the store from the bus at its rating from
//!   when it falls to a tenth until it is full (POW-22).
//! - A battery's low-charge alarm is a pair of watches; its charge gauge,
//!   and the gauge of the batteries together, are told by watches at the
//!   gauge's thresholds (POW-7, POW-8).
//! - Panels that unfold and RTGs change on their own at known times (a
//!   move ending, a decay step). Those times bound each advance like the
//!   end of a sunlight window, and the vessel is brought in line there.
//!
//! Sunlight follows the vessel's rails ([`sunlight`]): day and night in a
//! cycle for a closed orbit (the shadow of the body orbited) and for a
//! vessel on the ground (the horizon), with the Sun's direction moving as
//! the body goes round the star; the schedule is worked out again every
//! five degrees of that motion. Its strength is handed over in steps of
//! 1 %, each at a time worked out ahead ([`sun_strength_until`]).
//!
//! Not modelled: the heat of anything but RTGs, cryocoolers and fuel
//! cells, Isp against pressure, decoupler crossfeed rules, pipe rate
//! limits, eclipses by daughter bodies (decision D9) or by the parent body,
//! terrain.

use std::collections::{BTreeMap, BTreeSet};

use nova_sim::Ephemeris;
use nova_solver::gen::drain_rank_from_staging;
use nova_solver::sim::{
    window, Action, Cause, ConditionId, Direction, Event, Options, Remap, Sample, ScheduleId, Sim, SimError, WatchId,
};
use nova_solver::{Builder, NodeId, Problem, Process, ProcessId, ResourceId, Role, Store, StoreId};

use crate::catalog::{self, ELECTRIC_CHARGE};
use crate::pool::Pool;
use crate::thermal::{self, Mounting, Shares};
use crate::trace::{Subsystem, TraceRecord};
use crate::trajectory;
use crate::world::{Kerbal, Level, Orbit, PartId, SurfaceFix, Vessel, VesselId, World, NEVER_DISCARDED};

/// A boil-off rate below this, litres per second, is solver noise.
const RATE_EPS: f64 = 1e-9;
/// Priority classes of loads (power.md POW-18): lower is served first.
/// An RTG's heat leaves it first (thermal.md THERM-5): by itself, and to the
/// radiators ahead of every other heat source, as in the old design's
/// `Critical` class.
pub const CLASS_THERMAL: i32 = -1;
/// What an RTG sheds by itself comes before what it passes to the
/// radiators, so that it takes no radiator capacity it does not need.
pub const CLASS_PASSIVE: i32 = -2;
pub const CLASS_HIGH: i32 = 0;
/// The second class of power (POW-18): what goes on moving or running
/// after the avionics have theirs. Cryocoolers and landing legs' motors.
pub const CLASS_SECOND: i32 = 1;
/// Engines: they draw propellant, never power, so they meet the power
/// classes only where propellant is shared with a fuel cell's manifold.
pub const CLASS_ENGINE: i32 = 2;
pub const CLASS_LOW: i32 = 3;
/// Curtail ranks of generators: a fuel cell is turned down before solar
/// panels and RTGs, which turn down only once it is at nothing, so that
/// reactants are not burnt while free power is thrown away (solver-spec
/// R3; power.md POW-41). The old design turned every generator down by the
/// same fraction.
const GENERATOR_RANK: i32 = 0;
const FUEL_CELL_RANK: i32 = 1;
/// Radiators are producers of cold (thermal.md THERM-1), turned down before
/// anything that makes power: they take what heat there is and no more, and
/// no fuel cell runs to give them some.
const RADIATOR_RANK: i32 = 2;
/// An evaporator does only what the radiators leave (THERM-8).
const EVAPORATOR_RANK: i32 = 3;
/// How much coolant is evaporated before the capacity of what is left is
/// worked out again, as a share of the vessel's tanks of it: at most a
/// hundred times for a whole load (THERM-8).
const COOLANT_STEP: f64 = 0.01;
/// What adding up the tanks may be off by, as a share of their size.
const COOLANT_ROUNDING: f64 = 1e-12;
/// How close the batteries' total must be to a gauge's threshold to count
/// as on it: the total is not set at a crossing (`Sim::watch_total`), so
/// it is off by up to its rate times the time resolution.
const TOTAL_ON_THRESHOLD: f64 = 1e-9;
/// An activity this close to 0, 1 or its demand is that value.
const ACTIVITY_EPS: f64 = 1e-9;
/// A process this much below its demand, as a share of it, gets less than it
/// asks for; closer is what the solver's tolerance leaves.
const SHORT_EPS: f64 = 1e-6;
/// Events one vessel may produce in one advance before the server stops and
/// carries on at the next frame: a bound on the work one frame can ask for.
/// A vessel that hits it lags behind the world's UT and catches up over the
/// following frames (architecture §6).
const MAX_EVENTS: u64 = 10_000;
/// Groups are handed to the worker threads when at least two have events to
/// process and their loads ([`GroupSim::load_before`]) add up to this:
/// about eight small satellites with one event each, or two with a few
/// orbits to catch up, or any two vessels of fifty parts. Below it the
/// hand-over (tens of microseconds, `benches/threads.rs`) costs more than
/// the work.
const FAN_OUT_LOAD: f64 = 64.0;
/// The most events one group is taken to have waiting, for that estimate.
const MAX_EXPECTED_EVENTS: f64 = 1_000.0;
/// The step in which the strength of sunlight is handed over (power.md
/// POW-10): it is always a whole power of this.
const SUN_STEP: f64 = 1.01;
/// The strengths handed over at all. The Sun's surface has 2,700 times
/// Kerbin's sunlight and Eeloo a seventieth; beyond these a vessel is
/// inside the star, or a thousand times as far out as Kerbin, and the
/// strength stays at the bound, so that it is finite wherever a vessel is.
const SUN_STRENGTHS: (f64, f64) = (1.0e-6, 1.0e4);
/// Kerbin's semi-major axis, m: POW-10's reference where the bodies KSP
/// reported include no Kerbin.
const REFERENCE_SUN_DISTANCE: f64 = 13_599_840_256.0;
/// Samples of an orbit taken to find where its shadow begins and ends.
const SHADOW_SAMPLES: usize = 720;

fn options() -> Options {
    Options { cycle_skipping: true, max_events: Some(MAX_EVENTS), ..Options::default() }
}

/// The parts of one vessel whose reported state changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Changes {
    /// Tank levels, rates or boil-off.
    pub tanks: BTreeSet<PartId>,
    /// Battery, alarm or electrical device state.
    pub power: BTreeSet<PartId>,
    /// What the KSP client is told per part: mass ramp, thrust.
    pub output: BTreeSet<PartId>,
    /// The vessel's fault state.
    pub summary: bool,
    /// An antenna deployed, retracted, tripped or recovered (COMM-3, COMM-7).
    pub comms: bool,
    /// Heat: an RTG's temperature, a radiator's or an RTG's flows, a
    /// cooler held back by heat, a fuel cell's, the coolant's, an
    /// evaporator's (thermal.md).
    pub thermal: BTreeSet<PartId>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.tanks.is_empty() && self.power.is_empty() && self.output.is_empty() && !self.summary && !self.comms && self.thermal.is_empty()
    }

    /// Add what `other` names.
    pub fn merge(&mut self, other: Changes) {
        self.tanks.extend(other.tanks);
        self.power.extend(other.power);
        self.output.extend(other.output);
        self.summary |= other.summary;
        self.comms |= other.comms;
        self.thermal.extend(other.thermal);
    }
}

pub type ChangeSet = BTreeMap<VesselId, Changes>;

/// A resource group: the vessels joined by logistics links, simulated as
/// one problem on one clock (see the module notes).
///
/// The id is that of the group's lowest-numbered vessel. Today that is its
/// only vessel. It is not saved: groups are derived from the world.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupId(pub VesselId);

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum StoreKey {
    Tank(PartId, usize),
    Battery(PartId),
    /// A fuel cell's own store of reactants.
    Manifold(PartId),
    /// Where the boil-off a cooler stage could have kept goes when it is
    /// not kept: part, tank, stage (from 1).
    Vent(PartId, usize, u32),
    /// The heat an RTG's own mass holds (THERM-4).
    RtgHeat(PartId),
    /// Where an RTG's heat goes once it is at its limit (THERM-4).
    HeatVent(PartId),
    /// A reaction wheel's own store of energy (POW-22).
    Wheel(PartId),
    /// The cold in the vessel's coolant, all its tanks of it together
    /// (THERM-7).
    Coolant,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ProcessKey {
    Engine(PartId),
    /// What a tank loses whatever its cooler does.
    Boiloff(PartId, usize),
    /// What a tank loses unless stage `n` (from 1) of its cooler keeps it.
    Leak(PartId, usize, u32),
    /// Stage `n` of a tank's cryocooler.
    Cooler(PartId, usize, u32),
    Avionics(PartId),
    Generator(PartId),
    Solar(PartId),
    FuelCell(PartId),
    /// Refilling a fuel cell's manifold from the tanks.
    Refill(PartId),
    TestLoad(PartId),
    Light(PartId),
    /// An antenna drawing transmit power in relay mode or while originating (COMM-5, COMM-6).
    Antenna(PartId),
    /// A radiator taking heat from the bus, its pump drawing power (THERM-2).
    Radiator(PartId),
    /// An evaporator boiling coolant overboard (THERM-8).
    Evaporator(PartId),
    /// What a fixed radiator rejects in shadow beyond what sunlight leaves
    /// it (THERM-2).
    RadiatorShade(PartId),
    /// A thermometer observing (science.md SCI-4).
    Thermometer(PartId),
    /// An RTG's decay heat into its own mass (THERM-4).
    RtgHeat(PartId),
    /// What an RTG sheds by itself, and what it passes to the bus (THERM-4).
    RtgPassive(PartId),
    RtgOutlet(PartId),
    /// An RCS part's nozzles burning what KSP applied (ENG-19, CTL-22).
    Rcs(PartId),
    /// A reaction wheel drawing from its store for the torque KSP applied
    /// (POW-22, CTL-22).
    Wheel(PartId),
    /// Recharging a wheel's store from the bus (POW-22).
    WheelRefill(PartId),
    /// A landing leg's motor (LEG-2).
    Leg(PartId),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum WatchKey {
    /// A fuel cell's controller, on the total of these batteries.
    CellStart { cell: PartId, batteries: Vec<PartId> },
    CellStop { cell: PartId, batteries: Vec<PartId> },
    /// Tripped antenna auto-recovery on total battery charge rising above
    /// [`catalog::ANTENNA_RECOVERY_FRACTION`] (COMM-7).
    AntennaRecover { batteries: Vec<PartId> },
    RefillStart(PartId),
    RefillStop(PartId),
    /// A wheel's store falling to a tenth, and reaching full (POW-22).
    WheelRefillStart(PartId),
    WheelRefillStop(PartId),
    /// The vessel's tanks of coolant together, a step below what its
    /// capacity was last worked out from (THERM-8).
    CoolantStep,
    LowRaise(PartId),
    LowClear(PartId),
    /// A gauge threshold (POW-8), crossed either way, on one battery or
    /// (`None`) on these batteries together; `alert` for the lower one.
    Gauge { battery: Option<PartId>, batteries: Vec<PartId>, alert: bool, rising: bool },
}

/// The coolant's store in a problem, and what it takes to follow the tanks
/// (THERM-7, THERM-8). The simulation's own, not the mirror's: a vessel
/// that came apart while its simulation was behind has another amount.
#[derive(Clone, Debug)]
struct CoolantStore {
    store: usize,
    /// What its capacity was last worked out from.
    litres: f64,
    held_j_per_l: f64,
    /// The tanks, and what they hold when full.
    tanks: Vec<StoreId>,
    size_l: f64,
    /// The most that leaves them, litres per second.
    drain: f64,
}

impl CoolantStore {
    /// What the tanks hold when the next step is due; zero for the last.
    fn next(&self) -> f64 {
        (self.litres - COOLANT_STEP * self.size_l).max(0.0)
    }

    fn held(&self, sim: &Sim) -> f64 {
        self.tanks.iter().map(|t| sim.level(*t)).sum()
    }

    /// The tanks are down to the next step. A watch on a total fires within
    /// the time resolution of its level, not on it; the last step waits for
    /// the tanks to be empty, which is exact.
    fn due(&self, sim: &Sim) -> bool {
        let (next, held) = (self.next(), self.held(sim));
        if next > 0.0 {
            held <= next + self.drain * 2.0 * window(sim.time()) + COOLANT_ROUNDING * self.size_l
        } else {
            held <= 0.0
        }
    }
}

/// A vessel as a solver problem, and which solver entity is which.
#[derive(Debug)]
struct Layout {
    problem: Problem,
    stores: Vec<StoreKey>,
    /// With the process's rated flow where the mirror needs it (boil-off,
    /// litres per second).
    processes: Vec<(ProcessKey, f64)>,
    part_index: BTreeMap<PartId, usize>,
    /// The heat bus's node.
    cold_bus: NodeId,
    /// `None` with no coolant aboard.
    coolant: Option<CoolantStore>,
}

/// Solver resources and nodes for staged fluids, created on first use.
#[derive(Default)]
struct Fluids {
    resources: BTreeMap<String, ResourceId>,
    /// Where the consumers of one stage draw a resource.
    stage_nodes: BTreeMap<(i32, String), NodeId>,
    /// Where tanks of one stage with one set of feed marks sit.
    feed_nodes: BTreeMap<(i32, Vec<i32>, String), NodeId>,
}

impl Fluids {
    fn resource(&mut self, b: &mut Builder, name: &str) -> ResourceId {
        *self.resources.entry(name.to_string()).or_insert_with(|| b.resource(name))
    }

    fn stage(&mut self, b: &mut Builder, stage: i32, name: &str) -> NodeId {
        let r = self.resource(b, name);
        *self
            .stage_nodes
            .entry((stage, name.to_string()))
            .or_insert_with(|| b.node_named(r, &format!("{name} stage {stage}")))
    }

    /// The node for a tank of `stage` marked as also feeding `feeds`.
    fn tank(&mut self, b: &mut Builder, stage: i32, feeds: &[i32], name: &str) -> NodeId {
        if feeds.is_empty() {
            return self.stage(b, stage, name);
        }
        if let Some(n) = self.feed_nodes.get(&(stage, feeds.to_vec(), name.to_string())) {
            return *n;
        }
        let r = self.resource(b, name);
        let node = b.node_named(r, &format!("{name} stage {stage} feeding {feeds:?}"));
        let own = self.stage(b, stage, name);
        b.edge(node, own);
        for f in feeds {
            let to = self.stage(b, *f, name);
            b.edge(node, to);
        }
        self.feed_nodes.insert((stage, feeds.to_vec(), name.to_string()), node);
        node
    }
}

impl Layout {
    /// The vessel's problem with store levels as the mirror has them at
    /// `ut`, its panels and radiators giving `shares`.
    fn build(vessel: &Vessel, roster: &[Kerbal], shares: &Shares, ut: f64) -> Layout {
        let stage_of = vessel.discard_stages();
        let present: BTreeSet<i32> = stage_of.values().copied().collect();
        let events = vessel.stages.len();
        let rank_of = |stage: i32| -> i32 {
            if stage == NEVER_DISCARDED {
                drain_rank_from_staging(None, events)
            } else {
                drain_rank_from_staging(Some(events.saturating_sub(1).saturating_sub(stage as usize)), events)
            }
        };

        let mut b = Builder::new();
        let ec = b.resource(ELECTRIC_CHARGE);
        let bus = b.node_named(ec, "bus");
        // The vessel's heat bus (thermal.md THERM-1): it carries cold, the
        // room there is for heat, which radiators make and what gives off
        // heat uses up.
        let cold = b.resource(catalog::COLD);
        let cold_bus = b.node_named(cold, "cold bus");
        // Heat itself is held only in an RTG's own mass.
        let heat = b.resource(catalog::HEAT);
        let mut fluids = Fluids::default();
        let mut stores = Vec::new();
        let mut processes = Vec::new();
        let mut part_index = BTreeMap::new();
        // Coolant is the one store on it (THERM-7), full when it is cold.
        let coolant_def = thermal::coolant_def(&vessel.parts);
        let mut coolant = None;
        if let (Some(c), Some(def)) = (&vessel.coolant, coolant_def) {
            coolant = Some(CoolantStore { store: stores.len(), litres: c.litres, held_j_per_l: def.held_j_per_l, tanks: Vec::new(), size_l: 0.0, drain: 0.0 });
            b.store(cold_bus, Store::new(c.cold.at(ut, c.capacity_j), c.capacity_j).named("coolant"));
            stores.push(StoreKey::Coolant);
        }
        // Where every tank of coolant sits, whatever its stage and marks.
        let mut coolant_node: Option<NodeId> = None;

        for (pi, part) in vessel.parts.iter().enumerate() {
            part_index.insert(part.id, pi);
            let stage = stage_of.get(&part.id).copied().unwrap_or(NEVER_DISCARDED);
            let rank = rank_of(stage);
            // Marks naming the tank's own stage, or a stage this vessel
            // does not have, add nothing.
            let feeds: Vec<i32> = present
                .iter()
                .copied()
                .filter(|s| *s != stage && crate::world::tank_feeds_stage(stage, &part.feeds, *s))
                .collect();

            for (ti, tank) in part.tanks.iter().enumerate() {
                if !(tank.capacity > 0.0) || tank.resource == ELECTRIC_CHARGE {
                    continue;
                }
                // All the coolant aboard is the heat bus's: one node and one
                // rank for the vessel, not a propellant's by stage.
                let (shared, rank) = if tank.coolant.is_some() {
                    let node = *coolant_node.get_or_insert_with(|| {
                        let r = fluids.resource(&mut b, &tank.resource);
                        b.node_named(r, "coolant tanks")
                    });
                    (node, 0)
                } else {
                    (fluids.tank(&mut b, stage, &feeds, &tank.resource), rank)
                };
                let store = Store::new(tank.level.at(ut, tank.capacity), tank.capacity)
                    .named(&format!("tank {}/{ti}", part.id))
                    .rank(rank);
                let boiloff = tank.boiloff_per_second * tank.capacity;
                if let Some(c) = coolant.as_mut().filter(|_| tank.coolant.is_some()) {
                    c.tanks.push(StoreId(stores.len()));
                    c.size_l += tank.capacity;
                    c.drain += boiloff.max(0.0);
                }
                if boiloff > 0.0 {
                    // Boil-off and the cryocooler (the old design's
                    // `TankVolume`). The tank sits on a node of its own.
                    // What the insulation alone lets through, less what
                    // the cooler's stages can keep, always boils off. For
                    // each stage the share it can keep boils off into a
                    // vent, unless the stage is running: it takes that
                    // vapour, and electrical power, and returns the
                    // liquid. A stage short of power returns less, and the
                    // rest is lost: the loss goes from the tier's active
                    // share to its passive share as the cooler is starved.
                    let r = fluids.resource(&mut b, &tank.resource);
                    let own = b.node_named(r, &format!("tank {}/{ti}", part.id));
                    b.edge(own, shared);
                    b.store(own, store);
                    stores.push(StoreKey::Tank(part.id, ti));
                    let stages = tank.cooler_stages.len() as u32;
                    let floor = catalog::boiloff_fraction(tank.tier, stages);
                    if floor > 0.0 {
                        b.process(Process::load(CLASS_HIGH).named("boiloff").input(own, boiloff * floor));
                        processes.push((ProcessKey::Boiloff(part.id, ti), boiloff * floor));
                    }
                    for stage in 1..=stages {
                        let kept = boiloff * catalog::stage_removal(tank.tier, stage);
                        let Some(cooler) = tank.cooler_stages.get(stage as usize - 1) else { continue };
                        if !(kept > 0.0) {
                            continue;
                        }
                        let vapour = b.resource(&format!("{} vapour {}/{ti}/{stage}", tank.resource, part.id));
                        let boiled = b.node_named(vapour, &format!("vapour {}/{ti}/{stage}", part.id));
                        b.vent(boiled);
                        stores.push(StoreKey::Vent(part.id, ti, stage));
                        // In the cooler's class, not the avionics': in an
                        // empty tank it has only what the cooler returns,
                        // and would pull the cooler up to its own class.
                        b.process(Process::load(CLASS_SECOND).named("boiloff").input(own, kept).output(boiled, kept));
                        processes.push((ProcessKey::Leak(part.id, ti, stage), kept));
                        let demand = if stage <= tank.cooling_stage { 1.0 } else { 0.0 };
                        // It uses cold for the heat it gives off, and runs
                        // only as far as there is some (TANK-14).
                        let mut p = Process::load(CLASS_SECOND).named("cryocooler").demand(demand).input(bus, cooler.watts).input(boiled, kept).output(own, kept);
                        if cooler.heat > 0.0 {
                            p = p.input(cold_bus, cooler.heat);
                        }
                        b.process(p);
                        processes.push((ProcessKey::Cooler(part.id, ti, stage), kept));
                    }
                    continue;
                }
                b.store(shared, store);
                stores.push(StoreKey::Tank(part.id, ti));
            }
            if let Some(battery) = part.battery.as_ref().filter(|x| x.capacity > 0.0) {
                let level = battery.level.at(ut, battery.capacity);
                let mut store = Store::new(level, battery.capacity).named(&format!("battery {}", part.id)).rank(rank);
                if let Some(rate) = part.def().and_then(|d| d.battery_max_rate) {
                    store = store.max_rate(rate);
                }
                b.store(bus, store);
                stores.push(StoreKey::Battery(part.id));
            }
            let Some(def) = part.def() else { continue };
            if def.load_watts > 0.0 {
                b.process(Process::load(CLASS_HIGH).named("avionics").input(bus, def.load_watts));
                processes.push((ProcessKey::Avionics(part.id), def.load_watts));
            }
            if def.test_load_watts > 0.0 {
                let demand = if part.test_load { 1.0 } else { 0.0 };
                b.process(Process::load(CLASS_LOW).named("test load").demand(demand).input(bus, def.test_load_watts));
                processes.push((ProcessKey::TestLoad(part.id), def.test_load_watts));
            }
            if def.light_watts > 0.0 {
                b.process(Process::load(CLASS_LOW).named("light").input(bus, def.light_watts));
                processes.push((ProcessKey::Light(part.id), def.light_watts));
            }
            if let Some(watts) = def.thermometer_watts.filter(|w| *w > 0.0) {
                let demand = if part.thermometer.as_ref().is_some_and(|t| t.atm_enabled) { 1.0 } else { 0.0 };
                b.process(Process::load(CLASS_LOW).named("thermometer").demand(demand).input(bus, watts));
                processes.push((ProcessKey::Thermometer(part.id), watts));
            }
            if let Some(antenna) = def.antenna.as_ref().filter(|a| a.tx_power_w > 0.0) {
                let demand = if part.antenna_wants_power() { 1.0 } else { 0.0 };
                b.process(Process::load(CLASS_LOW).named("antenna").demand(demand).input(bus, antenna.tx_power_w));
                processes.push((ProcessKey::Antenna(part.id), antenna.tx_power_w));
            }
            if let Some(leg) = &def.leg {
                // It asks for all of its power while it has way to go; its
                // pace is the share of it that it gets.
                b.process(Process::load(CLASS_SECOND).named("landing leg").demand(leg_demand(vessel, part)).input(bus, leg.motor_power_w));
                processes.push((ProcessKey::Leg(part.id), leg.motor_power_w));
            }
            if def.generator_watts > 0.0 {
                let demand = generator_demand(part, ut);
                b.process(Process::producer(GENERATOR_RANK).named("generator").demand(demand).output(bus, def.generator_watts));
                processes.push((ProcessKey::Generator(part.id), def.generator_watts));
            }
            if let (Some(rtg), Some(held)) = (&def.rtg_heat, part.rtg_heat) {
                // An RTG's heat (THERM-4): decay heat into its own mass, a
                // store whose level over its thermal mass is its
                // temperature; it sheds some by itself, passes up to its
                // outlet's limit to the radiators, and at its limit the
                // rest is lost.
                let waste = rtg.waste_w(def.generator_watts);
                let node = b.node_named(heat, &format!("rtg {}", part.id));
                let capacity = rtg.capacity_j();
                b.store(node, Store::new(held.at(ut, capacity), capacity).named(&format!("rtg heat {}", part.id)));
                stores.push(StoreKey::RtgHeat(part.id));
                b.vent(node);
                stores.push(StoreKey::HeatVent(part.id));
                if waste > 0.0 {
                    b.process(Process::producer(GENERATOR_RANK).named("rtg heat").demand(generator_demand(part, ut)).output(node, waste));
                    processes.push((ProcessKey::RtgHeat(part.id), waste));
                }
                if rtg.vacuum_rejection_w > 0.0 {
                    b.process(Process::load(CLASS_PASSIVE).named("rtg passive").demand(passive_demand(vessel, part)).input(node, rtg.vacuum_rejection_w));
                    processes.push((ProcessKey::RtgPassive(part.id), rtg.vacuum_rejection_w));
                }
                if rtg.max_heat_out_w > 0.0 {
                    b.process(Process::load(CLASS_THERMAL).named("rtg outlet").input(node, rtg.max_heat_out_w).input(cold_bus, rtg.max_heat_out_w));
                    processes.push((ProcessKey::RtgOutlet(part.id), rtg.max_heat_out_w));
                }
            }
            if let Some(radiator) = def.radiator.as_ref().filter(|r| r.vacuum_w > 0.0) {
                // A radiator takes heat off the bus up to its rating, its
                // pump drawing in proportion (THERM-2), while it is out
                // (THERM-3). It is a producer of cold, so it runs only for
                // a source of heat that wants it.
                let (sunlit, shade) = radiator_demands(vessel, part, shares);
                let mut producer = |name: &str, demand: f64| {
                    let mut p = Process::producer(RADIATOR_RANK).named(name).demand(demand).output(cold_bus, radiator.vacuum_w);
                    if radiator.pump_w_per_w > 0.0 {
                        p = p.input(bus, radiator.vacuum_w * radiator.pump_w_per_w);
                    }
                    b.process(p);
                };
                producer("radiator", sunlit);
                processes.push((ProcessKey::Radiator(part.id), radiator.vacuum_w));
                if radiator.deploy.is_none() {
                    // What it has only in shadow.
                    producer("radiator in shadow", shade);
                    processes.push((ProcessKey::RadiatorShade(part.id), radiator.vacuum_w));
                }
            }
            if let Some(solar) = def.solar.as_ref().filter(|s| s.watts > 0.0) {
                b.process(Process::producer(GENERATOR_RANK).named("solar").demand(solar_demand(part, shares)).output(bus, solar.watts));
                processes.push((ProcessKey::Solar(part.id), solar.watts));
            }
            if let Some(cell) = &def.fuel_cell {
                let demand = if part.fuel_cell_running { 1.0 } else { 0.0 };
                let mut p = Process::producer(FUEL_CELL_RANK).named("fuel cell").demand(demand).output(bus, cell.watts);
                if cell.waste_heat_w > 0.0 {
                    // With nowhere for its heat to go it does not run
                    // (POW-14).
                    p = p.input(cold_bus, cell.waste_heat_w);
                }
                match (&part.manifold, cell.manifold) {
                    (Some(m), Some(md)) if m.capacity > 0.0 && cell.reactants.iter().map(|r| r.1).sum::<f64>() > 0.0 => {
                        // The cell burns from its manifold; a load fills
                        // the manifold from the tanks of its stage, the
                        // reactants in the proportions the cell burns them
                        // (the old `FuelCell.OnBuildSystems`).
                        let mix = b.resource(&format!("fuel cell reactants {}", part.id));
                        let node = b.node_named(mix, &format!("manifold {}", part.id));
                        b.store(node, Store::new(m.level.at(ut, m.capacity), m.capacity).named(&format!("manifold {}", part.id)));
                        stores.push(StoreKey::Manifold(part.id));
                        let burn: f64 = cell.reactants.iter().map(|(_, flow)| flow).sum();
                        p = p.input(node, burn);
                        let mut refill = Process::load(CLASS_LOW)
                            .named("manifold refill")
                            .demand(if m.refilling { 1.0 } else { 0.0 })
                            .output(node, md.refill_rate);
                        for (name, flow) in &cell.reactants {
                            refill = refill.input(fluids.stage(&mut b, stage, name), md.refill_rate * flow / burn);
                        }
                        b.process(refill);
                        processes.push((ProcessKey::Refill(part.id), md.refill_rate));
                    }
                    _ => {
                        for (name, flow) in &cell.reactants {
                            p = p.input(fluids.stage(&mut b, stage, name), *flow);
                        }
                    }
                }
                // The refill, when there is one, comes before the cell, so
                // that the cell's process index follows it.
                b.process(p);
                processes.push((ProcessKey::FuelCell(part.id), cell.watts));
            }
            if let Some(engine) = &def.engine {
                let demand = crate::world::engine_demand(vessel, part, roster, ut);
                let mut p = Process::load(CLASS_ENGINE).named("engine").demand(demand);
                for (name, flow) in engine.max_volume_flows() {
                    p = p.input(fluids.stage(&mut b, stage, name), flow);
                }
                b.process(p);
                processes.push((ProcessKey::Engine(part.id), 1.0));
            }
            if let Some(rcs) = &def.rcs {
                // Its nozzles together, from its stage's tanks (ENG-19).
                let nozzles = def.geometry.rcs_nozzles.len() as f64;
                if nozzles > 0.0 && rcs.thrust_n > 0.0 && rcs.isp_s > 0.0 && !rcs.propellants.is_empty() {
                    let mut p = Process::load(CLASS_ENGINE).named("rcs").demand(rcs_demand(vessel, part));
                    for (name, flow) in rcs.max_volume_flows() {
                        p = p.input(fluids.stage(&mut b, stage, &name), flow * nozzles);
                    }
                    b.process(p);
                    processes.push((ProcessKey::Rcs(part.id), 1.0));
                }
            }
            if let (Some(wheel), Some(state)) = (&def.wheel, &part.wheel) {
                // Its own store, which it runs from, and its recharge from
                // the bus (POW-22). The draw is in the recharge's class, so
                // that a wheel whose store is empty takes from the bus no
                // sooner than its recharge would.
                let charge = b.resource(&format!("wheel charge {}", part.id));
                let node = b.node_named(charge, &format!("wheel {}", part.id));
                b.store(node, Store::new(state.level.at(ut, state.capacity), state.capacity).named(&format!("wheel {}", part.id)));
                stores.push(StoreKey::Wheel(part.id));
                b.process(
                    Process::load(CLASS_LOW)
                        .named("wheel recharge")
                        .demand(if state.refilling { 1.0 } else { 0.0 })
                        .input(bus, wheel.power_w)
                        .output(node, wheel.power_w),
                );
                processes.push((ProcessKey::WheelRefill(part.id), wheel.power_w));
                b.process(Process::load(CLASS_LOW).named("wheel").demand(wheel_demand(vessel, part)).input(node, wheel.power_w));
                processes.push((ProcessKey::Wheel(part.id), wheel.power_w));
            }
        }
        // Evaporators, now that the coolant's tanks are all found. With none
        // aboard each is still there, with nothing to boil.
        for part in &vessel.parts {
            let Some(evaporator) = part.def().and_then(|d| d.evaporator) else { continue };
            let node = *coolant_node.get_or_insert_with(|| {
                let r = b.resource("no coolant");
                b.node_named(r, "coolant tanks")
            });
            let flow = coolant_def.map_or(1.0, |c| evaporator.cooling_w / c.evaporation_j_per_l);
            if let Some(c) = coolant.as_mut() {
                c.drain += flow;
            }
            let demand = if part.evaporator_on { 1.0 } else { 0.0 };
            b.process(Process::producer(EVAPORATOR_RANK).named("evaporator").demand(demand).input(node, flow).output(cold_bus, evaporator.cooling_w));
            processes.push((ProcessKey::Evaporator(part.id), evaporator.cooling_w));
        }
        // The builder is not `build()`: an invalid problem is reported by the
        // simulation, not by a panic.
        Layout { problem: b.problem().clone(), stores, processes, part_index, cold_bus, coolant }
    }
}

/// What an RCS part's nozzles ask of its tanks (ENG-19, CTL-22): the mean
/// of the throttles KSP applied, each 0 to 1, over the nozzles KSP
/// measured.
pub(crate) fn rcs_demand(vessel: &Vessel, part: &crate::world::Part) -> f64 {
    let nozzles = part.def().map_or(0, |d| d.geometry.rcs_nozzles.len());
    let Some(setting) = vessel.attitude.applied.parts.get(&part.id) else { return 0.0 };
    if nozzles == 0 {
        return 0.0;
    }
    let sum: f64 = setting.rcs.iter().take(nozzles).map(|t| if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 }).sum();
    sum / nozzles as f64
}

/// What a reaction wheel asks of its store, in units of its rating
/// (POW-22, CTL-22): its rating for each axis at full torque, for the
/// torque KSP applied about each control axis; up to 3.
fn wheel_demand(vessel: &Vessel, part: &crate::world::Part) -> f64 {
    let Some(wheel) = part.def().and_then(|d| d.wheel.as_ref()) else { return 0.0 };
    let Some(setting) = vessel.attitude.applied.parts.get(&part.id) else { return 0.0 };
    (0..3)
        .map(|axis| {
            let rated = wheel.torque_nm[axis];
            let torque = setting.wheel[axis].abs();
            if rated > 0.0 && rated.is_finite() && torque.is_finite() {
                (torque / rated).min(1.0)
            } else {
                0.0
            }
        })
        .sum()
}

/// What a generator is asked for at `ut`: all of it, or what an RTG's
/// decay has left (POW-13).
fn generator_demand(part: &crate::world::Part, ut: f64) -> f64 {
    match (part.def().and_then(|d| d.rtg_half_life), part.rtg_since) {
        (Some(half_life), Some(since)) => catalog::rtg_decay(half_life, since, ut).0,
        _ => 1.0,
    }
}

/// A solar panel's setpoint, before sunlight: the fraction of its rating
/// its vessel's layout gives, while it is making power (POW-11, POW-12).
fn solar_demand(part: &crate::world::Part, shares: &Shares) -> f64 {
    if part.deploy.as_ref().is_some_and(|d| !d.generating()) {
        return 0.0;
    }
    shares.solar
}

/// A radiator's setpoints, in units of its vacuum figure (THERM-2): its
/// rating in sunlight, and what it has beyond that in shadow. Nothing while
/// it is not out (THERM-3).
fn radiator_demands(vessel: &Vessel, part: &crate::world::Part, shares: &Shares) -> (f64, f64) {
    let Some(r) = part.def().and_then(|d| d.radiator.as_ref()).filter(|r| r.vacuum_w > 0.0 && part.radiator_out()) else {
        return (0.0, 0.0);
    };
    let (sunlit, shaded) = thermal::radiator_ratings(r, shares.radiator(part.id), vessel.ambient_atm);
    (sunlit / r.vacuum_w, (shaded - sunlit).max(0.0) / r.vacuum_w)
}

/// What an RTG can shed by itself in the air about it, in units of its
/// vacuum figure (THERM-4).
fn passive_demand(vessel: &Vessel, part: &crate::world::Part) -> f64 {
    part.def()
        .and_then(|d| d.rtg_heat.as_ref())
        .filter(|h| h.vacuum_rejection_w > 0.0)
        .map_or(0.0, |h| thermal::rating_w(h.vacuum_rejection_w, h.atm_rejection_w, 1.0, vessel.ambient_atm) / h.vacuum_rejection_w)
}

/// The shares of `vessel`'s panels and radiators in sunlight of strength
/// `s`, with what they were worked out from.
fn shares_of(vessel: &Vessel, s: f64) -> (Mounting, f64, Shares) {
    let mounting = Mounting::of(vessel);
    let shares = mounting.shares(s);
    (mounting, s, shares)
}

/// An activity, 0 or 1 where it is that but for rounding.
fn snap(a: f64) -> f64 {
    if a < ACTIVITY_EPS {
        0.0
    } else if (a - 1.0).abs() < ACTIVITY_EPS {
        1.0
    } else {
        a
    }
}

/// What a landing leg's motor asks for: all of its power while it has way
/// to go (LEG-2), except on rails on the ground, where legs wait (LEG-5).
fn leg_demand(vessel: &Vessel, part: &crate::world::Part) -> f64 {
    let waits = vessel.on_rails() && vessel.landed();
    if part.leg.is_some_and(|l| l.wants()) && !waits {
        1.0
    } else {
        0.0
    }
}

/// The next time a part of `vessel` changes on its own after `ut`: a panel
/// or antenna ends a move, an RTG takes a step of decay.
fn next_local_change(vessel: &Vessel, ut: f64) -> f64 {
    let mut next = f64::INFINITY;
    for p in &vessel.parts {
        if let Some(end) = p.deploy.as_ref().and_then(|d| d.ends()) {
            next = next.min(end);
        }
        if let Some(end) = p.antenna_deploy.as_ref().and_then(|d| d.ends()) {
            next = next.min(end);
        }
        if let Some(end) = p.leg.as_ref().and_then(|l| l.deploy.ends()) {
            next = next.min(end);
        }
        if let (Some(half_life), Some(since), true) =
            (p.def().and_then(|d| d.rtg_half_life), p.rtg_since, p.def().is_some_and(|d| d.generator_watts > 0.0))
        {
            next = next.min(catalog::rtg_decay(half_life, since, ut).1);
        }
        // A store of commands reaching empty or full: emptied, the vessel
        // loses its authority (CMD-5).
        if let Some(end) = p.commands.and_then(|l| l.bound()).filter(|t| *t > ut) {
            next = next.min(end);
        }
    }
    next
}

/// Settle the moves of `vessel`'s panels and antennas that have ended by
/// `ut`. Returns `(all_settled, any_antenna_settled)`.
fn settle_deploys(vessel: &mut Vessel, ut: f64) -> (Vec<PartId>, bool) {
    let mut settled = Vec::new();
    let mut antenna_settled = false;
    for p in &mut vessel.parts {
        let mut hit = false;
        // A store of commands at a bound stays there (CMD-3).
        if let Some(l) = p.commands.as_mut().filter(|l| l.bound().is_some_and(|t| t <= ut)) {
            l.rebase(ut);
            hit = true;
            antenna_settled = true;
        }
        if p.deploy.as_mut().is_some_and(|d| d.settle(ut)) {
            hit = true;
        }
        if p.leg.as_mut().is_some_and(|l| l.settle(ut)) {
            hit = true;
        }
        if p.antenna_deploy.as_mut().is_some_and(|d| d.settle(ut)) {
            hit = true;
            antenna_settled = true;
        }
        if hit {
            settled.push(p.id);
        }
    }
    (settled, antenna_settled)
}

/// When a vessel on rails is in shadow: from `sunset + k·period` to
/// `sunrise + k·period`, with `sunset < sunrise < sunset + period`, for
/// UTs in `[from, until)`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Daylight {
    /// From one sunset to the next: the orbit's period as the Sun sees it
    /// (the Sun's direction moves while the vessel goes round), or the
    /// length of a day on the ground.
    pub period: f64,
    pub sunset: f64,
    pub sunrise: f64,
    /// The window of UT this schedule was worked out for.
    pub from: f64,
    pub until: f64,
}

impl Daylight {
    pub fn lit(&self, ut: f64) -> bool {
        (ut - self.sunset).rem_euclid(self.period) >= self.sunrise - self.sunset
    }
}

/// What the sunlight on a vessel does over a window of UT.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Sunlight {
    /// The same throughout.
    Steady { lit: bool, until: f64 },
    /// Day and night in a cycle.
    Cycle(Daylight),
    /// One change in the window (an open orbit passing behind its body).
    Once { lit: bool, changes_at: f64, until: f64 },
}

impl Sunlight {
    pub fn lit(&self, ut: f64) -> bool {
        match self {
            Sunlight::Steady { lit, .. } => *lit,
            Sunlight::Cycle(d) => d.lit(ut),
            Sunlight::Once { lit, changes_at, .. } => *lit != (ut >= *changes_at),
        }
    }

    pub fn until(&self) -> f64 {
        match self {
            Sunlight::Steady { until, .. } | Sunlight::Once { until, .. } => *until,
            Sunlight::Cycle(d) => d.until,
        }
    }
}

/// Whether a point at `position` from the centre of `body` is in the
/// body's shadow, taken as a cylinder behind it, with the Sun in direction
/// `sun`.
fn in_shadow(position: [f64; 3], sun: [f64; 3], radius: f64) -> bool {
    let along = position[0] * sun[0] + position[1] * sun[1] + position[2] * sun[2];
    let r2 = position[0] * position[0] + position[1] * position[1] + position[2] * position[2];
    along < 0.0 && r2 - along * along < radius * radius
}

/// The window of UT that holds `ut`, for vessels at `body`: the time in
/// which the Sun's direction there turns by five degrees. A sunlight
/// schedule is worked out once for each window, from the window's start,
/// so that it is a function of the orbit and the UT alone: a loaded world
/// gets the schedule the saved one had.
fn sun_window(bodies: &Ephemeris, body: u32, ut: f64) -> (f64, f64) {
    // The body's ancestor that goes round the star.
    let mut at = trajectory::body(bodies, body);
    let mut year = f64::INFINITY;
    for _ in 0..64 {
        let Some(b) = at else { break };
        let Some(parent) = b.parent.and_then(|p| trajectory::body(bodies, p.0)) else { break };
        if parent.parent.is_none() {
            if let Some(el) = &b.orbit {
                year = crate::orbit::period(parent.mu, el);
            }
            break;
        }
        at = Some(parent);
    }
    let length = (year / 72.0).clamp(600.0, 1.0e7);
    let k = (ut / length).floor();
    (k * length, (k + 1.0) * length)
}

/// Day and night for something that is dark when `dark(t)` holds and goes
/// round about once every `period`: the first sunset and sunrise at or
/// after `from`, and the time from that sunset to the next. `None` if it
/// does not change within a period.
fn day_cycle(dark: &dyn Fn(f64) -> bool, from: f64, period: f64) -> Option<(f64, f64, f64)> {
    // The instant in (a, b) at which `dark` changes, given that it does.
    let crossing = |mut a: f64, mut b: f64| {
        let start = dark(a);
        for _ in 0..60 {
            let mid = 0.5 * (a + b);
            if dark(mid) == start {
                a = mid;
            } else {
                b = mid;
            }
        }
        b
    };
    let step = period / SHADOW_SAMPLES as f64;
    let at = |k: usize| from + k as f64 * step;
    let (mut sunset, mut sunrise) = (None, None);
    let mut before = dark(at(0));
    // A little more than once round: the cycle is not exactly `period`
    // long, and a change just before `from` comes again just after
    // `from + period`.
    for k in 0..SHADOW_SAMPLES + SHADOW_SAMPLES / 4 {
        let after = dark(at(k + 1));
        match (before, after) {
            (false, true) if sunset.is_none() => sunset = Some(crossing(at(k), at(k + 1))),
            (true, false) if sunrise.is_none() => sunrise = Some(crossing(at(k), at(k + 1))),
            _ => {}
        }
        before = after;
    }
    let (sunset, mut sunrise) = (sunset?, sunrise?);
    // The sunset after that one: about a period on.
    let mut next = None;
    let begin = sunset + 0.5 * period;
    let mut before = dark(begin);
    for k in 0..SHADOW_SAMPLES {
        let (a, b) = (begin + k as f64 * step, begin + (k + 1) as f64 * step);
        let after = dark(b);
        if !before && after {
            next = Some(crossing(a, b));
            break;
        }
        before = after;
    }
    let cycle = next.map_or(period, |n| n - sunset);
    if sunrise < sunset {
        sunrise += cycle;
    }
    (cycle > 0.0 && sunrise > sunset && sunrise < sunset + cycle).then_some((sunset, sunrise, cycle))
}

/// Shadow entry and exit for a closed orbit, by the cylinder behind the
/// body being orbited, in the window of UT that holds `ut`. `None` when the
/// orbit is never in shadow there, is not a closed orbit above the surface,
/// or is about the star.
///
/// The Sun's direction is the body's own at each instant, so the shadow
/// goes round the orbit with the year: the cycle's period is the time from
/// one sunset to the next, a little longer than the orbit's for a prograde
/// one. Within a window the night's length is taken as constant.
///
/// Not modelled: eclipses by the body's daughters (decision D9), and by
/// its parent; the penumbra.
pub fn daylight(bodies: &Ephemeris, orbit: &Orbit, ut: f64) -> Option<Daylight> {
    let body = trajectory::body(bodies, orbit.body)?;
    body.parent?;
    let e = &orbit.elements;
    let period = crate::orbit::period(body.mu, e);
    let closed = crate::orbit::closed(e) && period.is_finite() && period > 1.0;
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !closed || !(crate::orbit::periapsis(e) > body.radius) || !(e.epoch.abs() <= crate::core::MAX_UT) || !ut.is_finite() {
        return None;
    }
    let (from, until) = sun_window(bodies, orbit.body, ut);
    let dark = |t: f64| match (crate::orbit::state_at(body.mu, e, t), trajectory::sun_direction(bodies, orbit.body, t)) {
        (Some((p, _)), Some(s)) => in_shadow(p, s, body.radius),
        _ => false,
    };
    let (sunset, sunrise, period) = day_cycle(&dark, from, period)?;
    Some(Daylight { period, sunset, sunrise, from, until })
}

/// Whether a vessel that KSP's physics holds is in sunlight at `ut`, from
/// where it was last reported: on the ground, by the Sun being above the
/// horizon (no terrain); otherwise by its body's shadow.
pub fn lit_at(bodies: &Ephemeris, vessel: &Vessel, ut: f64) -> bool {
    let (body, position) = vessel.position_at(bodies, ut);
    let (Some(b), Some(sun)) = (trajectory::body(bodies, body), trajectory::sun_direction(bodies, body, ut)) else {
        return true;
    };
    if vessel.landed() {
        position[0] * sun[0] + position[1] * sun[1] + position[2] * sun[2] >= 0.0
    } else {
        !in_shadow(position, sun, b.radius)
    }
}

/// The sunlight on `vessel` from `ut` on, as far as [`Sunlight::until`].
pub fn sunlight(bodies: &Ephemeris, vessel: &Vessel, ut: f64) -> Sunlight {
    let body = vessel.orbit.map(|o| o.body).or(vessel.surface.map(|s| s.body)).unwrap_or(vessel.kinematics.body);
    let (from, until) = sun_window(bodies, body, ut);
    let steady = |lit: bool| Sunlight::Steady { lit, until };
    let Some(b) = trajectory::body(bodies, body) else { return steady(true) };
    if b.parent.is_none() {
        return steady(true);
    }
    if let Some(orbit) = &vessel.orbit {
        if let Some(d) = daylight(bodies, orbit, ut) {
            return Sunlight::Cycle(d);
        }
        let dark = |t: f64| match (trajectory::state_at(bodies, orbit, t), trajectory::sun_direction(bodies, body, t)) {
            (Some((p, _)), Some(s)) => in_shadow(p, s, b.radius),
            _ => false,
        };
        if crate::orbit::closed(&orbit.elements) && crate::orbit::periapsis(&orbit.elements) > b.radius {
            // A closed orbit that the shadow does not reach in this window.
            return steady(!dark(ut));
        }
        // An open orbit, or one that meets the surface: at most one change
        // is looked for, in the next few hours.
        let horizon = (ut + 21_600.0).min(until);
        let now = dark(ut);
        let step = 30.0;
        let mut t = ut;
        while t < horizon {
            let next = (t + step).min(horizon);
            if dark(next) != now {
                let (mut lo, mut hi) = (t, next);
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    if dark(mid) == now {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                // Looked at again straight after the change.
                return Sunlight::Once { lit: !now, changes_at: hi, until: hi + 1.0 };
            }
            t = next;
        }
        return Sunlight::Steady { lit: !now, until: horizon.max(ut + 1.0) };
    }
    if let Some(s) = &vessel.surface {
        // On the ground: day while the Sun is above the horizon there.
        let day = if b.rotation.rotates { b.rotation.period_seconds.abs() } else { 0.0 };
        let dark = |t: f64| {
            let angle = crate::world::meridian(b, t);
            let (sin, cos) = angle.sin_cos();
            let p = [cos * s.position[0] - sin * s.position[1], sin * s.position[0] + cos * s.position[1], s.position[2]];
            trajectory::sun_direction(bodies, body, t).is_some_and(|sun| p[0] * sun[0] + p[1] * sun[1] + p[2] * sun[2] < 0.0)
        };
        if day > 1.0 {
            if let Some((sunset, sunrise, period)) = day_cycle(&dark, from, day) {
                return Sunlight::Cycle(Daylight { period, sunset, sunrise, from, until });
            }
        }
        return steady(!dark(ut));
    }
    // Held by KSP's physics: as it is now, until something changes it (the
    // core looks every frame and marks the vessel when it does).
    Sunlight::Steady { lit: lit_at(bodies, vessel, ut), until: f64::INFINITY }
}

/// Where a vessel's distance from the star comes from.
enum SunDistance<'a> {
    /// An orbit about the star, whose gravitational parameter is the
    /// first: the vessel's own, or that of the planet whose system it is in.
    Orbit(f64, &'a nova_sim::OrbitalElements),
    /// Not moving on rails about the star: held by the server's physics
    /// there, or standing on it. Metres.
    Fixed(f64),
    /// The bodies do not say.
    Unknown,
}

impl<'a> SunDistance<'a> {
    fn of(bodies: &'a Ephemeris, vessel: &'a Vessel) -> SunDistance<'a> {
        let id = vessel.orbit.map(|o| o.body).or(vessel.surface.map(|s| s.body)).unwrap_or(vessel.kinematics.body);
        let Some(mut at) = trajectory::body(bodies, id) else { return SunDistance::Unknown };
        if at.parent.is_none() {
            return match (&vessel.orbit, &vessel.surface) {
                (Some(o), _) => SunDistance::Orbit(at.mu, &o.elements),
                (None, Some(s)) => SunDistance::Fixed(norm(s.position)),
                (None, None) => SunDistance::Fixed(norm(vessel.kinematics.position)),
            };
        }
        // The body's ancestor that goes round the star. The bound only
        // keeps a broken body table from looping.
        for _ in 0..64 {
            let Some(parent) = at.parent.and_then(|p| trajectory::body(bodies, p.0)) else { break };
            if parent.parent.is_none() {
                return at.orbit.as_ref().map_or(SunDistance::Unknown, |el| SunDistance::Orbit(parent.mu, el));
            }
            at = parent;
        }
        SunDistance::Unknown
    }

    fn at(&self, ut: f64) -> Option<f64> {
        match self {
            SunDistance::Orbit(mu, el) => crate::orbit::distance_at(*mu, el, ut),
            SunDistance::Fixed(r) => Some(*r),
            SunDistance::Unknown => None,
        }
    }
}

fn norm(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// The strength of sunlight at `distance` from the star against that at
/// Kerbin's mean distance: the inverse square, within [`SUN_STRENGTHS`].
/// Full where the distance is not known.
fn true_sun_strength(reference: f64, distance: Option<f64>) -> f64 {
    let Some(d) = distance.filter(|d| !d.is_nan()) else { return 1.0 };
    let ratio = reference / d.max(1.0);
    (ratio * ratio).clamp(SUN_STRENGTHS.0, SUN_STRENGTHS.1)
}

/// Kerbin's semi-major axis, the distance panels are rated at (POW-10).
fn reference_sun_distance(bodies: &Ephemeris) -> f64 {
    let kerbin = bodies.bodies().iter().find(|b| b.name.eq_ignore_ascii_case("Kerbin"));
    kerbin.and_then(|b| b.orbit.as_ref()).map(|o| o.semi_major_axis).filter(|a| a.is_finite() && *a > 0.0).unwrap_or(REFERENCE_SUN_DISTANCE)
}

/// Which power of [`SUN_STEP`] sunlight has at `ut`: the nearest to the
/// inverse square at the start of that second of UT. It is a function of
/// the time and the rails alone, never of what was held before, and it
/// changes at whole seconds only, so that a load, a replay and advances of
/// any length change it at the same times to the bit.
fn sun_exponent(reference: f64, distance: &SunDistance, ut: f64) -> f64 {
    (true_sun_strength(reference, distance.at(ut.floor())).ln() / SUN_STEP.ln()).round()
}

/// The strength of sunlight on `vessel` at `ut` as it is handed to the
/// simulation (power.md POW-10), whether or not it is in shadow: the
/// nearest whole power of 1.01 to (Kerbin's semi-major axis ÷ distance)²,
/// so within 0.5 % of it, and exactly 1 at Kerbin's distance. The distance
/// is the vessel's own when it goes round the star, else that of the
/// planet whose system it is in. Always finite and above zero.
pub fn sun_strength(bodies: &Ephemeris, vessel: &Vessel, ut: f64) -> f64 {
    let k = sun_exponent(reference_sun_distance(bodies), &SunDistance::of(bodies, vessel), ut);
    (k * SUN_STEP.ln()).exp()
}

/// The first UT after `from` at which [`sun_strength`] of `vessel` differs
/// from what it is at `from`; infinity if it never does on these rails.
///
/// Between two apsides the distance only grows or only shrinks, so the end
/// of each such arc says whether the strength changes on it, and halving
/// finds where: at most a few arcs of some forty looks each, whatever the
/// orbit.
pub fn sun_strength_until(bodies: &Ephemeris, vessel: &Vessel, from: f64) -> f64 {
    let distance = SunDistance::of(bodies, vessel);
    let SunDistance::Orbit(mu, el) = distance else { return f64::INFINITY };
    let latest = crate::core::MAX_UT;
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    if !(from.abs() < latest) || distance.at(from).is_none() {
        return f64::INFINITY;
    }
    let reference = reference_sun_distance(bodies);
    let mut lo = from.floor();
    let held = sun_exponent(reference, &distance, lo);
    let changed = |t: f64| sun_exponent(reference, &distance, t) != held;
    // The apsides after `from`: enough to go once round. An open orbit has
    // one, and then leaves for good.
    let periapsis = crate::orbit::periapsis_time(mu, el, from);
    let half = 0.5 * crate::orbit::period(mu, el);
    let apsides = if half.is_finite() { [1.0, 2.0, 3.0].map(|k| periapsis + k * half) } else { [periapsis, latest, latest] };
    for apsis in apsides {
        // The whole seconds either side of it: the one before ends this
        // arc, the one after begins the next.
        for end in [apsis.floor(), apsis.ceil()] {
            let end = end.min(latest);
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            if !(end > lo) {
                continue;
            }
            if !changed(end) {
                lo = end;
                continue;
            }
            let mut hi = end;
            while hi - lo > 1.0 {
                let mid = (0.5 * (lo + hi)).floor();
                if changed(mid) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return hi;
        }
    }
    f64::INFINITY
}

/// What the events of one or more instants named.
#[derive(Default)]
struct Touched {
    stores: BTreeSet<usize>,
    processes: BTreeSet<usize>,
    /// Watches that fired, in order.
    watches: Vec<usize>,
    /// Every store's segment may have moved (a rebuild, a cycle skip).
    all: bool,
}

impl Touched {
    fn everything() -> Self {
        Touched { all: true, ..Touched::default() }
    }

    fn note(&mut self, event: &Event) {
        self.stores.extend(event.stores.iter().map(|s| s.store.0));
        self.processes.extend(event.processes.iter().map(|p| p.process.0));
        for cause in &event.causes {
            match cause {
                Cause::Threshold { watch, .. } => self.watches.push(watch.0),
                // A skip re-anchors every moving store, and lists only the
                // ones whose level differs from before the skip.
                Cause::CycleSkip { .. } | Cause::Started => self.all = true,
                _ => {}
            }
        }
    }
}

/// One group's simulation and the bookkeeping that ties it to the world.
///
/// Everything in here is the group's own, so a `&mut GroupSim` can be given
/// to a worker thread (it is `Send`: see `nova_highs` for the solver handle).
#[derive(Debug)]
struct GroupSim {
    /// The group's one member. With links this becomes the member list, and
    /// the layout below is built from all of them.
    vessel: VesselId,
    sim: Sim,
    /// The vessel revision the layout was built from; `None` once its
    /// staging order changed without its structure ([`Sims::restructure`]).
    revision: Option<u64>,
    layout: Layout,
    watches: BTreeMap<WatchKey, WatchId>,
    watch_keys: BTreeMap<usize, WatchKey>,
    /// The watch for the coolant's next step, made anew at each; not in
    /// `watches`, which follow the vessel.
    coolant_watch: Option<WatchId>,
    sun: ConditionId,
    /// 1 in shadow and 0 in sunlight, for what a fixed radiator has only in
    /// shadow. Scheduled with `sun`, only on a vessel that has one
    /// (`shades`).
    dark: ConditionId,
    shades: bool,
    sun_schedules: Vec<ScheduleId>,
    /// The rails the sunlight schedule was made for, and the UT it is good
    /// until, the end of its window ([`sun_window`]) or the next step of
    /// the sunlight's strength: then it is made again.
    rails: (Option<Orbit>, Option<SurfaceFix>),
    sun_until: f64,
    /// The schedule itself, and the end of its window: a step of the
    /// sunlight's strength inside the window keeps it. `None` until there
    /// is one.
    sun_plan: Option<(Sunlight, f64)>,
    /// The strength of sunlight as handed over ([`sun_strength`]): what the
    /// `sun` condition is while the vessel is lit.
    sun_strength: f64,
    /// What the panels and radiators give, with the mounting and strength of
    /// sunlight it was worked out from: a flown vessel is solved again every
    /// tick, and looking for its best attitude is 200 looks at each of them.
    shares: (Mounting, f64, Shares),
}

impl GroupSim {
    fn start(
        vessel: &Vessel,
        roster: &[Kerbal],
        ut: f64,
        bodies: &Ephemeris,
        options: Options,
        touched: &mut Touched,
    ) -> Result<GroupSim, SimError> {
        let shares = shares_of(vessel, sun_strength(bodies, vessel, ut));
        let layout = Layout::build(vessel, roster, &shares.2, ut);
        let mut sim = Sim::with_options(&layout.problem, ut, options)?;
        let sun = sim.add_condition(1.0);
        let dark = sim.add_condition(0.0);
        let mut vs = GroupSim {
            vessel: vessel.id,
            sim,
            revision: Some(vessel.revision),
            layout,
            watches: BTreeMap::new(),
            watch_keys: BTreeMap::new(),
            coolant_watch: None,
            sun,
            dark,
            shades: false,
            sun_schedules: Vec::new(),
            rails: (None, None),
            sun_until: f64::INFINITY,
            sun_plan: None,
            sun_strength: 1.0,
            shares,
        };
        vs.settle(vessel, roster, bodies, touched)?;
        // Stores that were already on their way (a load, a split) carry on
        // from the segments the mirror holds.
        vs.adopt_mirror(vessel);
        *touched = Touched::everything();
        Ok(vs)
    }

    /// The vessel's part set or tree changed: rebuild the problem, carrying
    /// over everything that survives.
    fn restructure(&mut self, vessel: &Vessel, roster: &[Kerbal], bodies: &Ephemeris, touched: &mut Touched) -> Result<(), SimError> {
        self.sync_shares(vessel, sun_strength(bodies, vessel, self.sim.time()));
        let layout = Layout::build(vessel, roster, &self.shares.2, self.sim.time());
        let new_store: BTreeMap<StoreKey, usize> = layout.stores.iter().enumerate().map(|(i, k)| (*k, i)).collect();
        let new_process: BTreeMap<ProcessKey, usize> =
            layout.processes.iter().enumerate().map(|(i, (k, _))| (*k, i)).collect();
        let remap = Remap {
            stores: self.layout.stores.iter().map(|k| new_store.get(k).map(|i| StoreId(*i))).collect(),
            processes: self.layout.processes.iter().map(|(k, _)| new_process.get(k).map(|i| ProcessId(*i))).collect(),
            limits: Vec::new(),
        };
        self.sim.rebuild(&layout.problem, &remap)?;
        self.layout = layout;
        self.revision = Some(vessel.revision);
        self.settle(vessel, roster, bodies, touched)?;
        // A rebuild re-anchors every store. Those the change did not affect
        // go back on the segments they had, which the mirror holds; so do
        // the stores of a vessel that has just docked.
        self.adopt_mirror(vessel);
        *touched = Touched::everything();
        Ok(())
    }

    /// Put every store back on the segment the mirror holds for it, where
    /// that is still the line the store is on.
    fn adopt_mirror(&mut self, vessel: &Vessel) {
        for (i, key) in self.layout.stores.iter().enumerate() {
            let level = match *key {
                StoreKey::Tank(part, ti) => vessel.part(part).and_then(|p| p.tanks.get(ti)).map(|t| t.level),
                StoreKey::Battery(part) => vessel.part(part).and_then(|p| p.battery.as_ref()).map(|b| b.level),
                StoreKey::Manifold(part) => vessel.part(part).and_then(|p| p.manifold.as_ref()).map(|m| m.level),
                StoreKey::RtgHeat(part) => vessel.part(part).and_then(|p| p.rtg_heat),
                StoreKey::Wheel(part) => vessel.part(part).and_then(|p| p.wheel.as_ref()).map(|w| w.level),
                StoreKey::Coolant => vessel.coolant.map(|c| c.cold),
                StoreKey::Vent(..) | StoreKey::HeatVent(_) => None,
            };
            if let Some(level) = level {
                self.sim.adopt(StoreId(i), Sample { value: level.value, rate: level.rate, time: level.ut });
            }
        }
    }

    /// Everything that is derived from the vessel and registered with the
    /// simulation: bindings, watches, the sunlight schedule, demands.
    fn settle(&mut self, vessel: &Vessel, roster: &[Kerbal], bodies: &Ephemeris, touched: &mut Touched) -> Result<(), SimError> {
        for (i, (key, _)) in self.layout.processes.iter().enumerate() {
            let condition = match key {
                ProcessKey::Solar(_) => self.sun,
                ProcessKey::RadiatorShade(_) => self.dark,
                _ => continue,
            };
            touched.note(&self.sim.bind(ProcessId(i), condition)?);
        }
        self.sync_sun(vessel, bodies, touched)?;
        self.sync_demands(vessel, roster, touched)?;
        self.sync_watches(vessel, touched)
    }

    fn sync_watches(&mut self, vessel: &Vessel, touched: &mut Touched) -> Result<(), SimError> {
        let store_of: BTreeMap<StoreKey, usize> = self.layout.stores.iter().enumerate().map(|(i, k)| (*k, i)).collect();
        let process_of: BTreeMap<ProcessKey, usize> =
            self.layout.processes.iter().enumerate().map(|(i, (k, _))| (*k, i)).collect();
        // What each watch is on: one store, or the total of several.
        struct Wanted {
            stores: Vec<StoreId>,
            level: f64,
            direction: Direction,
            actions: Vec<Action>,
        }
        let mut wanted: BTreeMap<WatchKey, Wanted> = BTreeMap::new();
        let one = |store: StoreId, level: f64, direction: Direction, actions: Vec<Action>| Wanted { stores: vec![store], level, direction, actions };
        let mut batteries: Vec<(PartId, StoreId, f64)> = Vec::new();
        for part in &vessel.parts {
            let Some(battery) = &part.battery else { continue };
            let Some(store) = store_of.get(&StoreKey::Battery(part.id)).map(|i| StoreId(*i)) else { continue };
            let cap = battery.capacity;
            batteries.push((part.id, store, cap));
            wanted.insert(WatchKey::LowRaise(part.id), one(store, catalog::BATTERY_LOW * cap, Direction::Falling, vec![]));
            wanted.insert(WatchKey::LowClear(part.id), one(store, catalog::BATTERY_OK * cap, Direction::Rising, vec![]));
            for (alert, fraction) in [(false, catalog::GAUGE_CAUTION), (true, catalog::GAUGE_ALERT)] {
                for (rising, direction) in [(false, Direction::Falling), (true, Direction::Rising)] {
                    let key = WatchKey::Gauge { battery: Some(part.id), batteries: vec![], alert, rising };
                    wanted.insert(key, one(store, fraction * cap, direction, vec![]));
                }
            }
        }
        let members: Vec<PartId> = batteries.iter().map(|b| b.0).collect();
        let stores: Vec<StoreId> = batteries.iter().map(|b| b.1).collect();
        let total: f64 = batteries.iter().map(|b| b.2).sum();
        let total_watch = |level: f64, direction: Direction, actions: Vec<Action>| Wanted { stores: stores.clone(), level, direction, actions };
        if !stores.is_empty() {
            for (alert, fraction) in [(false, catalog::GAUGE_CAUTION), (true, catalog::GAUGE_ALERT)] {
                for (rising, direction) in [(false, Direction::Falling), (true, Direction::Rising)] {
                    let key = WatchKey::Gauge { battery: None, batteries: members.clone(), alert, rising };
                    wanted.insert(key, total_watch(fraction * total, direction, vec![]));
                }
            }
            if self.layout.processes.iter().any(|(k, _)| matches!(k, ProcessKey::Antenna(_))) {
                wanted.insert(
                    WatchKey::AntennaRecover { batteries: members.clone() },
                    total_watch(catalog::ANTENNA_RECOVERY_FRACTION * total, Direction::Rising, vec![]),
                );
            }
        }
        for (i, (key, _)) in self.layout.processes.iter().enumerate() {
            let ProcessKey::FuelCell(cell) = *key else { continue };
            let Some(def) = vessel.part(cell).and_then(|p| p.def()).and_then(|d| d.fuel_cell.as_ref()) else {
                continue;
            };
            // The vessel's batteries together (POW-15). With none there is
            // nothing to watch: the cell runs all the time (`sync_demands`).
            if !stores.is_empty() {
                wanted.insert(
                    WatchKey::CellStart { cell, batteries: members.clone() },
                    total_watch(def.start_below * total, Direction::Falling, vec![Action::SetDemand(ProcessId(i), 1.0)]),
                );
                wanted.insert(
                    WatchKey::CellStop { cell, batteries: members.clone() },
                    total_watch(def.stop_above * total, Direction::Rising, vec![Action::SetDemand(ProcessId(i), 0.0)]),
                );
            }
            let (Some(manifold), Some(refill)) =
                (store_of.get(&StoreKey::Manifold(cell)), process_of.get(&ProcessKey::Refill(cell)))
            else {
                continue;
            };
            let cap = vessel.part(cell).and_then(|p| p.manifold.as_ref()).map_or(0.0, |m| m.capacity);
            let (manifold, refill) = (StoreId(*manifold), ProcessId(*refill));
            wanted.insert(
                WatchKey::RefillStart(cell),
                one(manifold, catalog::MANIFOLD_REFILL_BELOW * cap, Direction::Falling, vec![Action::SetDemand(refill, 1.0)]),
            );
            wanted.insert(WatchKey::RefillStop(cell), one(manifold, cap, Direction::Rising, vec![Action::SetDemand(refill, 0.0)]));
        }
        for (key, _) in &self.layout.processes {
            let ProcessKey::WheelRefill(wheel) = *key else { continue };
            let (Some(store), Some(refill)) = (store_of.get(&StoreKey::Wheel(wheel)), process_of.get(&ProcessKey::WheelRefill(wheel))) else {
                continue;
            };
            let cap = vessel.part(wheel).and_then(|p| p.wheel.as_ref()).map_or(0.0, |w| w.capacity);
            let (store, refill) = (StoreId(*store), ProcessId(*refill));
            wanted.insert(
                WatchKey::WheelRefillStart(wheel),
                one(store, catalog::WHEEL_REFILL_BELOW * cap, Direction::Falling, vec![Action::SetDemand(refill, 1.0)]),
            );
            wanted.insert(WatchKey::WheelRefillStop(wheel), one(store, cap, Direction::Rising, vec![Action::SetDemand(refill, 0.0)]));
        }
        let stale: Vec<WatchKey> = self.watches.keys().filter(|k| !wanted.contains_key(k)).cloned().collect();
        for key in stale {
            if let Some(id) = self.watches.remove(&key) {
                self.sim.unwatch(id);
                self.watch_keys.remove(&id.0);
            }
        }
        // A controller that is new (a new vessel, a structure change, a
        // loaded game) is first set as the old design's set it on every
        // solve: on below its low level, off above its high one.
        let mut settle: Vec<(ProcessId, f64)> = Vec::new();
        for (key, w) in wanted {
            if self.watches.contains_key(&key) {
                continue;
            }
            let level: f64 = w.stores.iter().map(|s| self.sim.level(*s)).sum();
            match &key {
                WatchKey::CellStart { .. } | WatchKey::RefillStart(_) | WatchKey::WheelRefillStart(_) if level < w.level => {
                    settle.extend(w.actions.iter().filter_map(|a| match a {
                        Action::SetDemand(p, d) => Some((*p, *d)),
                        _ => None,
                    }));
                }
                WatchKey::CellStop { .. } if level > w.level => {
                    settle.extend(w.actions.iter().filter_map(|a| match a {
                        Action::SetDemand(p, d) => Some((*p, *d)),
                        _ => None,
                    }));
                }
                _ => {}
            }
            let id = if w.stores.len() == 1
                && !matches!(
                    key,
                    WatchKey::CellStart { .. }
                        | WatchKey::CellStop { .. }
                        | WatchKey::AntennaRecover { .. }
                        | WatchKey::Gauge { battery: None, .. }
                )
            {
                self.sim.watch(w.stores[0], w.level, w.direction, w.actions)?
            } else {
                self.sim.watch_total(&w.stores, w.level, w.direction, w.actions)?
            };
            self.watches.insert(key.clone(), id);
            self.watch_keys.insert(id.0, key);
        }
        for (process, demand) in settle {
            if self.sim.setpoint(process) != demand {
                touched.note(&self.sim.set_demand(process, demand)?);
            }
        }
        self.watch_coolant()
    }

    /// Watch for the coolant's next step; the last is the tanks running
    /// empty, which needs no watch.
    fn watch_coolant(&mut self) -> Result<(), SimError> {
        if let Some(id) = self.coolant_watch.take() {
            self.sim.unwatch(id);
            self.watch_keys.remove(&id.0);
        }
        let Some(c) = self.layout.coolant.as_ref().filter(|c| c.next() > 0.0) else { return Ok(()) };
        let id = self.sim.watch_total(&c.tanks, c.next(), Direction::Falling, vec![])?;
        self.watch_keys.insert(id.0, WatchKey::CoolantStep);
        self.coolant_watch = Some(id);
        Ok(())
    }

    /// The coolant's capacity follows what its tanks hold now, its cold in
    /// the same proportion, so that it is as warm as it was (THERM-8). With
    /// none left it has no store.
    ///
    /// Only that store of the problem changes. The vessel is not looked at:
    /// it may have come apart while this simulation was behind, and what it
    /// is now begins only when the simulation has caught up.
    fn step_coolant(&mut self, touched: &mut Touched) -> Result<(), SimError> {
        let Some(c) = &self.layout.coolant else { return Ok(()) };
        let (at, litres) = (c.store, c.held(&self.sim));
        let capacity = litres * c.held_j_per_l;
        let kept = capacity > 0.0 && capacity.is_finite();
        let before: Vec<Sample> = (0..self.sim.stores()).map(|i| self.sim.sample(StoreId(i))).collect();
        let mut problem = self.sim.problem_now();
        let mut remap = Remap::identity(&problem);
        if kept {
            let store = &mut problem.stores[at];
            let left = store.level / store.capacity;
            (store.capacity, store.level) = (capacity, (left * capacity).min(capacity));
        } else {
            problem.stores.remove(at);
            for (i, to) in remap.stores.iter_mut().enumerate().skip(at) {
                *to = (i > at).then(|| StoreId(i - 1));
            }
        }
        let event = self.sim.rebuild(&problem, &remap)?;
        self.layout.problem = problem;
        if kept {
            if let Some(c) = &mut self.layout.coolant {
                c.litres = litres;
            }
        } else {
            self.layout.stores.remove(at);
            self.layout.coolant = None;
        }
        // Every other store goes on where it was.
        for (i, sample) in before.into_iter().enumerate().filter(|(i, _)| *i != at) {
            if let Some(to) = remap.stores[i] {
                self.sim.adopt(to, sample);
            }
        }
        touched.watches.extend(event.causes.iter().filter_map(|c| match c {
            Cause::Threshold { watch, .. } => Some(watch.0),
            _ => None,
        }));
        // What was touched before is still told of; the stores named may
        // have moved up one.
        touched.all = true;
        self.watch_coolant()
    }

    fn sync_sun(&mut self, vessel: &Vessel, bodies: &Ephemeris, touched: &mut Touched) -> Result<(), SimError> {
        let rails = (vessel.orbit, vessel.surface);
        let now = self.sim.time();
        let held = !vessel.on_rails();
        let shades = self.layout.processes.iter().any(|(k, _)| matches!(k, ProcessKey::RadiatorShade(_)));
        let standing = self.sun_plan.filter(|_| self.rails == rails && self.shades == shades && !held);
        if standing.is_some() && now < self.sun_until {
            return Ok(());
        }
        for id in std::mem::take(&mut self.sun_schedules) {
            self.sim.cancel(id);
        }
        self.rails = rails;
        self.shades = shades;
        // Working out the shadow is hundreds of looks at the orbit, so a
        // step of strength alone does not do it again.
        let (plan, plan_until) = standing.filter(|(_, until)| now < *until).unwrap_or_else(|| {
            let plan = sunlight(bodies, vessel, now);
            (plan, plan.until().max(now + 1.0))
        });
        self.sun_plan = Some((plan, plan_until));
        self.sun_strength = sun_strength(bodies, vessel, now);
        self.sun_until = plan_until.min(sun_strength_until(bodies, vessel, now));
        let strength = self.sun_strength;
        match plan {
            Sunlight::Cycle(d) => {
                // The schedule takes occurrences from its first one on: start
                // each a whole number of periods back, at or before the
                // window's start (not "now": the times must be the same
                // whenever in the window the schedule is made).
                let back = |t: f64| t - ((t - d.from) / d.period).ceil().max(0.0) * d.period;
                self.sun_schedules = vec![
                    self.sim.schedule_periodic(back(d.sunset), d.period, Action::SetCondition(self.sun, 0.0))?,
                    self.sim.schedule_periodic(back(d.sunrise), d.period, Action::SetCondition(self.sun, strength))?,
                ];
                if shades {
                    self.sun_schedules.push(self.sim.schedule_periodic(back(d.sunset), d.period, Action::SetCondition(self.dark, 1.0))?);
                    self.sun_schedules.push(self.sim.schedule_periodic(back(d.sunrise), d.period, Action::SetCondition(self.dark, 0.0))?);
                }
            }
            Sunlight::Once { lit, changes_at, .. } if changes_at > now => {
                let after = if lit { 0.0 } else { strength };
                self.sun_schedules = vec![self.sim.schedule(changes_at, Action::SetCondition(self.sun, after))?];
                if shades {
                    let after = if lit { 1.0 } else { 0.0 };
                    self.sun_schedules.push(self.sim.schedule(changes_at, Action::SetCondition(self.dark, after))?);
                }
            }
            Sunlight::Once { .. } | Sunlight::Steady { .. } => {}
        }
        let (value, dark) = if plan.lit(now) { (strength, 0.0) } else { (0.0, 1.0) };
        if self.sim.condition(self.sun) != value {
            touched.note(&self.sim.set_condition(self.sun, value)?);
        }
        if shades && self.sim.condition(self.dark) != dark {
            touched.note(&self.sim.set_condition(self.dark, dark)?);
        }
        Ok(())
    }

    /// The shares of the panels and radiators as they are mounted now, in
    /// sunlight of strength `s`: looked for again only when either changed.
    fn sync_shares(&mut self, vessel: &Vessel, s: f64) {
        if self.shares.1 != s || self.shares.0 != Mounting::of(vessel) {
            self.shares = shares_of(vessel, s);
        }
    }

    /// Bring the demands the player and the world set in line with the
    /// vessel. Fuel cells are left alone: their controller owns them. After
    /// [`Self::sync_sun`]: the attitude depends on the strength of sunlight.
    fn sync_demands(&mut self, vessel: &Vessel, roster: &[Kerbal], touched: &mut Touched) -> Result<(), SimError> {
        let now = self.sim.time();
        let batteries = self.layout.stores.iter().any(|k| matches!(k, StoreKey::Battery(_)));
        self.sync_shares(vessel, self.sun_strength);
        for i in 0..self.layout.processes.len() {
            let wanted = match self.layout.processes[i].0 {
                ProcessKey::Engine(part) => vessel.part(part).map_or(0.0, |p| crate::world::engine_demand(vessel, p, roster, now)),
                ProcessKey::Generator(part) => vessel.part(part).map_or(0.0, |p| generator_demand(p, now)),
                ProcessKey::Solar(part) => vessel.part(part).map_or(0.0, |p| solar_demand(p, &self.shares.2)),
                ProcessKey::TestLoad(part) => {
                    if vessel.part(part).is_some_and(|p| p.test_load) {
                        1.0
                    } else {
                        0.0
                    }
                }
                ProcessKey::Thermometer(part) => {
                    if vessel.part(part).and_then(|p| p.thermometer.as_ref()).is_some_and(|t| t.atm_enabled) {
                        1.0
                    } else {
                        0.0
                    }
                }
                ProcessKey::Antenna(part) => {
                    if vessel.part(part).is_some_and(|p| p.antenna_wants_power()) {
                        1.0
                    } else {
                        0.0
                    }
                }
                // With no battery a fuel cell runs all the time (POW-15);
                // otherwise its controller owns it, and the manifold's
                // refill is its watches'.
                ProcessKey::FuelCell(_) if !batteries => 1.0,
                ProcessKey::FuelCell(_) | ProcessKey::Refill(_) | ProcessKey::WheelRefill(_) => continue,
                ProcessKey::Leg(part) => vessel.part(part).map_or(0.0, |p| leg_demand(vessel, p)),
                ProcessKey::Rcs(part) => vessel.part(part).map_or(0.0, |p| rcs_demand(vessel, p)),
                ProcessKey::Wheel(part) => vessel.part(part).map_or(0.0, |p| wheel_demand(vessel, p)),
                ProcessKey::Cooler(part, ti, stage) => {
                    let set = vessel.part(part).and_then(|p| p.tanks.get(ti)).map_or(0, |t| t.cooling_stage);
                    if stage <= set {
                        1.0
                    } else {
                        0.0
                    }
                }
                ProcessKey::Boiloff(..) | ProcessKey::Leak(..) | ProcessKey::Avionics(_) | ProcessKey::Light(_) => 1.0,
                ProcessKey::RtgHeat(part) => vessel.part(part).map_or(0.0, |p| generator_demand(p, now)),
                ProcessKey::RtgPassive(part) => vessel.part(part).map_or(0.0, |p| passive_demand(vessel, p)),
                ProcessKey::RtgOutlet(_) => 1.0,
                ProcessKey::Radiator(part) => vessel.part(part).map_or(0.0, |p| radiator_demands(vessel, p, &self.shares.2).0),
                ProcessKey::RadiatorShade(part) => vessel.part(part).map_or(0.0, |p| radiator_demands(vessel, p, &self.shares.2).1),
                ProcessKey::Evaporator(part) => {
                    if vessel.part(part).is_some_and(|p| p.evaporator_on) {
                        1.0
                    } else {
                        0.0
                    }
                }
            };
            if self.sim.setpoint(ProcessId(i)) != wanted {
                touched.note(&self.sim.set_demand(ProcessId(i), wanted)?);
            }
        }
        Ok(())
    }

    /// Copy the simulation's current state into the vessel for everything
    /// `touched` names.
    fn refresh(&self, vessel: &mut Vessel, touched: &Touched, changes: &mut Changes) {
        // Gauges to work out again: of these batteries, and of the total.
        let mut gauges: BTreeSet<PartId> = BTreeSet::new();
        let mut bus_gauge = touched.all;
        for w in &touched.watches {
            let (part, low) = match self.watch_keys.get(w) {
                Some(WatchKey::LowRaise(part)) => (*part, true),
                Some(WatchKey::LowClear(part)) => (*part, false),
                Some(WatchKey::Gauge { battery: Some(part), .. }) => {
                    gauges.insert(*part);
                    continue;
                }
                Some(WatchKey::Gauge { battery: None, .. }) => {
                    bus_gauge = true;
                    continue;
                }
                _ => continue,
            };
            if let Some(battery) = vessel.part_mut(part).and_then(|p| p.battery.as_mut()) {
                if battery.low != low {
                    battery.low = low;
                    changes.power.insert(part);
                }
            }
        }

        // Its last coolant is gone (THERM-8).
        if self.layout.coolant.is_none() && vessel.coolant.take().is_some() {
            changes.thermal.extend(thermal::coolant_tanks(&vessel.parts).map(|(part, _)| part));
        }

        let stores: Box<dyn Iterator<Item = usize>> = if touched.all {
            Box::new(0..self.layout.stores.len())
        } else {
            Box::new(touched.stores.iter().copied())
        };
        for i in stores {
            let Some(key) = self.layout.stores.get(i) else { continue };
            let s = self.sim.sample(StoreId(i));
            let level = Level { ut: s.time, value: s.value, rate: s.rate };
            match *key {
                StoreKey::Tank(part, ti) => {
                    let Some(tank) = self.part_mut(vessel, part).and_then(|p| p.tanks.get_mut(ti)) else { continue };
                    if tank.level != level {
                        tank.level = level;
                        changes.tanks.insert(part);
                        changes.output.insert(part);
                    }
                }
                StoreKey::Battery(part) => {
                    gauges.insert(part);
                    bus_gauge = true;
                    let Some(battery) = self.part_mut(vessel, part).and_then(|p| p.battery.as_mut()) else { continue };
                    if battery.level != level {
                        battery.level = level;
                        changes.power.insert(part);
                    }
                }
                StoreKey::Manifold(part) => {
                    let Some(m) = self.part_mut(vessel, part).and_then(|p| p.manifold.as_mut()) else { continue };
                    if m.level != level {
                        m.level = level;
                        changes.power.insert(part);
                    }
                }
                StoreKey::RtgHeat(part) => {
                    let Some(held) = self.part_mut(vessel, part).and_then(|p| p.rtg_heat.as_mut()) else { continue };
                    if *held != level {
                        *held = level;
                        changes.thermal.insert(part);
                    }
                }
                StoreKey::Wheel(part) => {
                    let Some(w) = self.part_mut(vessel, part).and_then(|p| p.wheel.as_mut()) else { continue };
                    if w.level != level {
                        w.level = level;
                        changes.power.insert(part);
                    }
                }
                StoreKey::Coolant => {
                    let simulated = self.layout.problem.stores[i].capacity;
                    let (Some(c), Some(own)) = (vessel.coolant.as_mut(), &self.layout.coolant) else { continue };
                    let now = if self.revision == Some(vessel.revision) || c.capacity_j == simulated {
                        thermal::Coolant { litres: own.litres, capacity_j: simulated, cold: level }
                    } else {
                        // A simulation that was behind when its vessel came
                        // apart still has the coolant of the whole: the
                        // vessel has its share of it, as warm.
                        let share = c.capacity_j / simulated;
                        thermal::Coolant { cold: Level { ut: level.ut, value: (level.value * share).min(c.capacity_j), rate: level.rate * share }, ..*c }
                    };
                    if *c != now {
                        *c = now;
                        changes.thermal.extend(thermal::coolant_tanks(&vessel.parts).map(|(part, _)| part));
                    }
                }
                StoreKey::Vent(..) | StoreKey::HeatVent(_) => {}
            }
        }

        let processes: Box<dyn Iterator<Item = usize>> = if touched.all {
            Box::new(0..self.layout.processes.len())
        } else {
            Box::new(touched.processes.iter().copied())
        };
        let mut cooled: BTreeSet<(PartId, usize)> = BTreeSet::new();
        let mut radiators: BTreeSet<PartId> = BTreeSet::new();
        for i in processes {
            let Some(&(key, rated)) = self.layout.processes.get(i) else { continue };
            let id = ProcessId(i);
            let activity = self.sim.activity(id);
            // An event names a process for a change of its demand as well.
            // What these ask for is what their part could give, which is
            // told with what it gives and may change without it.
            if touched.processes.contains(&i) {
                match key {
                    ProcessKey::Evaporator(part) | ProcessKey::Radiator(part) | ProcessKey::RadiatorShade(part) | ProcessKey::RtgPassive(part) => {
                        changes.thermal.insert(part);
                    }
                    ProcessKey::Solar(part) => {
                        changes.power.insert(part);
                    }
                    _ => {}
                }
            }
            match key {
                ProcessKey::Engine(part) => {
                    let demand = self.sim.demand(id);
                    // Activity within solver tolerance of the demand is the
                    // demand.
                    let fraction = if activity < ACTIVITY_EPS {
                        0.0
                    } else if (activity - demand).abs() < ACTIVITY_EPS {
                        demand
                    } else {
                        activity.min(1.0)
                    };
                    let Some(p) = self.part_mut(vessel, part) else { continue };
                    if p.thrust_fraction != fraction {
                        p.thrust_fraction = fraction;
                        changes.output.insert(part);
                    }
                }
                ProcessKey::Rcs(part) | ProcessKey::Wheel(part) => {
                    // What the nozzles burn, as the mean throttle the tanks
                    // give them; what the wheel draws, in its ratings.
                    let given = snap(activity);
                    let Some(p) = self.part_mut(vessel, part) else { continue };
                    let mut devices = p.devices;
                    if matches!(key, ProcessKey::Rcs(_)) {
                        devices.rcs = given;
                    } else {
                        devices.wheel = given;
                    }
                    if p.devices != devices {
                        p.devices = devices;
                        // A wheel is an electrical load; what RCS burns is
                        // seen in its tanks.
                        if matches!(key, ProcessKey::Wheel(_)) {
                            changes.power.insert(part);
                        }
                    }
                }
                ProcessKey::WheelRefill(part) => {
                    let running = self.sim.setpoint(id) > 0.0;
                    let given = snap(activity);
                    let Some(p) = self.part_mut(vessel, part) else { continue };
                    if let Some(w) = p.wheel.as_mut().filter(|w| w.refilling != running) {
                        w.refilling = running;
                        changes.power.insert(part);
                    }
                    if p.devices.wheel_refill != given {
                        p.devices.wheel_refill = given;
                        changes.power.insert(part);
                    }
                }
                ProcessKey::Boiloff(part, ti) | ProcessKey::Leak(part, ti, _) | ProcessKey::Cooler(part, ti, _) => {
                    let _ = (activity, rated);
                    cooled.insert((part, ti));
                }
                ProcessKey::Radiator(part) | ProcessKey::RadiatorShade(part) => {
                    radiators.insert(part);
                }
                ProcessKey::Evaporator(part) => {
                    let Some(p) = self.part_mut(vessel, part) else { continue };
                    if p.devices.evaporator != snap(activity) {
                        p.devices.evaporator = snap(activity);
                        changes.thermal.insert(part);
                    }
                }
                ProcessKey::RtgPassive(part) | ProcessKey::RtgOutlet(part) | ProcessKey::RtgHeat(part) => {
                    let Some(p) = self.part_mut(vessel, part) else { continue };
                    let mut devices = p.devices;
                    match key {
                        ProcessKey::RtgPassive(_) => devices.rtg_passive = snap(activity),
                        ProcessKey::RtgOutlet(_) => devices.rtg_outlet = snap(activity),
                        _ => {}
                    }
                    if p.devices != devices {
                        p.devices = devices;
                        changes.thermal.insert(part);
                    }
                }
                ProcessKey::Avionics(part)
                | ProcessKey::Generator(part)
                | ProcessKey::Solar(part)
                | ProcessKey::FuelCell(part)
                | ProcessKey::Refill(part)
                | ProcessKey::TestLoad(part)
                | ProcessKey::Light(part)
                | ProcessKey::Thermometer(part)
                | ProcessKey::Leg(part)
                | ProcessKey::Antenna(part) => {
                    let running = self.sim.setpoint(id) > 0.0;
                    let Some(p) = self.part_mut(vessel, part) else { continue };
                    let mut devices = p.devices;
                    match key {
                        ProcessKey::Avionics(_) => devices.load = snap(activity),
                        ProcessKey::Generator(_) => devices.generator = snap(activity),
                        ProcessKey::Solar(_) => devices.solar = snap(activity),
                        ProcessKey::Refill(_) => devices.refill = snap(activity),
                        ProcessKey::TestLoad(_) => devices.test_load = snap(activity),
                        ProcessKey::Light(_) => devices.light = snap(activity),
                        ProcessKey::Leg(_) => devices.leg = snap(activity),
                        ProcessKey::Antenna(_) => devices.antenna = snap(activity),
                        ProcessKey::Thermometer(_) => devices.thermometer = snap(activity),
                        _ => devices.fuel_cell = snap(activity),
                    }
                    let mut changed = false;
                    if matches!(key, ProcessKey::FuelCell(_)) && p.fuel_cell_running != running {
                        p.fuel_cell_running = running;
                        changed = true;
                    }
                    if let (ProcessKey::Refill(_), Some(m)) = (key, p.manifold.as_mut()) {
                        if m.refilling != running {
                            m.refilling = running;
                            changed = true;
                        }
                    }
                    let cell_changed = changed;
                    if p.devices != devices || cell_changed {
                        p.devices = devices;
                        changes.power.insert(part);
                        if matches!(key, ProcessKey::FuelCell(_)) {
                            // What it gives off goes with its output (POW-14).
                            changes.thermal.insert(part);
                        }
                    }
                }
            }
        }

        // A fixed radiator is two processes, what it rejects in sunlight or
        // shadow and what it rejects in shadow alone.
        for part in radiators {
            let rejecting = self
                .layout
                .processes
                .iter()
                .enumerate()
                .filter(|(_, (k, _))| matches!(*k, ProcessKey::Radiator(p) | ProcessKey::RadiatorShade(p) if p == part))
                .map(|(i, _)| self.sim.activity(ProcessId(i)))
                .sum::<f64>();
            let Some(p) = self.part_mut(vessel, part) else { continue };
            if p.devices.radiator != snap(rejecting) {
                p.devices.radiator = snap(rejecting);
                changes.thermal.insert(part);
                // Its pump is an electrical load.
                changes.power.insert(part);
            }
        }

        // A tank's boil-off and its cooler are several processes: what it
        // loses is what boils off less what the cooler returns.
        for (part, ti) in cooled {
            let mut lost = 0.0;
            let mut running: Vec<(u32, f64)> = Vec::new();
            for (i, (key, rated)) in self.layout.processes.iter().enumerate() {
                let activity = self.sim.activity(ProcessId(i));
                match *key {
                    ProcessKey::Boiloff(p, t) | ProcessKey::Leak(p, t, _) if (p, t) == (part, ti) => lost += activity * rated,
                    ProcessKey::Cooler(p, t, stage) if (p, t) == (part, ti) => {
                        lost -= activity * rated;
                        running.push((stage, snap(activity)));
                    }
                    _ => {}
                }
            }
            let rate = if lost < RATE_EPS { 0.0 } else { lost };
            let Some(tank) = self.part_mut(vessel, part).and_then(|p| p.tanks.get_mut(ti)) else { continue };
            if tank.boiloff_rate != rate {
                tank.boiloff_rate = rate;
                changes.tanks.insert(part);
            }
            for (stage, activity) in running {
                let Some(cooler) = tank.cooler_stages.get_mut(stage as usize - 1) else { continue };
                if cooler.activity != activity {
                    cooler.activity = activity;
                    changes.tanks.insert(part);
                    changes.power.insert(part);
                }
            }
        }

        // Looked at at every refresh: it depends on what everything else on
        // the two buses does, whatever the events named.
        for i in 0..self.layout.processes.len() {
            let ProcessKey::FuelCell(part) = self.layout.processes[i].0 else { continue };
            let held_back = self.held_back_by_heat(vessel, i);
            let Some(p) = self.part_mut(vessel, part) else { continue };
            if p.devices.fuel_cell_held_back != held_back {
                p.devices.fuel_cell_held_back = held_back;
                changes.power.insert(part);
                changes.thermal.insert(part);
            }
        }

        let now = self.sim.time();
        for part in gauges {
            let Some(battery) = self.part_mut(vessel, part).and_then(|p| p.battery.as_mut()) else { continue };
            let gauge = crate::world::Gauge::of(battery.level.at(now, battery.capacity), battery.level.rate, battery.capacity);
            // The level is the store's exactly at the watch's instant.
            if battery.gauge != gauge {
                battery.gauge = gauge;
                changes.power.insert(part);
            }
        }
        if bus_gauge {
            let (mut level, mut rate, mut capacity) = (0.0, 0.0, 0.0);
            let mut members = Vec::new();
            for p in &vessel.parts {
                if let Some(b) = &p.battery {
                    level += b.level.at(now, b.capacity);
                    rate += b.level.rate;
                    capacity += b.capacity;
                    members.push(p.id);
                }
            }
            // A total is not set at its watch's instant: within a hair of a
            // threshold it is on it.
            for fraction in [catalog::GAUGE_CAUTION, catalog::GAUGE_ALERT] {
                let at = fraction * capacity;
                if (level - at).abs() <= TOTAL_ON_THRESHOLD * capacity {
                    level = at;
                }
            }
            let gauge = crate::world::Gauge::of(level, rate, capacity);
            if vessel.bus_gauge != gauge {
                vessel.bus_gauge = gauge;
                changes.power.extend(members);
            }
        }

        let sunlit = self.sim.condition(self.sun) > 0.0;
        // A step of strength changes what a panel or a fixed radiator could
        // give even where it is turned down and goes on giving the same.
        if vessel.sunlit != sunlit || vessel.sunlight != self.sun_strength {
            vessel.sunlit = sunlit;
            vessel.sunlight = self.sun_strength;
            for (key, _) in &self.layout.processes {
                match key {
                    ProcessKey::Solar(part) => {
                        changes.power.insert(*part);
                    }
                    ProcessKey::RadiatorShade(part) => {
                        changes.thermal.insert(*part);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Whether process `i`, a fuel cell, is held back by its heat alone
    /// (POW-14, THERM-6): it would give more if the heat bus had more room.
    /// Read off the solution, where each of these is something with nothing
    /// left to give or take:
    /// - it is switched on, gives less than its rating and has reactants;
    /// - its power is wanted. The panels and RTGs, which go first, give all
    ///   they can, and a load gets less than it asks or a battery would
    ///   take more;
    /// - the bus has no room: no cold in the coolant, and every radiator
    ///   and evaporator at what it can do.
    fn held_back_by_heat(&self, vessel: &Vessel, i: usize) -> bool {
        let problem = &self.layout.problem;
        let short = |p: usize| {
            let demand = self.sim.demand(ProcessId(p));
            self.sim.activity(ProcessId(p)) < demand * (1.0 - SHORT_EPS)
        };
        let cell = &problem.processes[i];
        if !short(i) || !cell.inputs.iter().any(|port| port.node == self.layout.cold_bus) {
            return false;
        }
        // Whether a store that reaches `node` has anything in it.
        let supplied = |node: NodeId| {
            problem.stores.iter().enumerate().any(|(s, store)| {
                store.max_discharge > 0.0 && self.sim.level(StoreId(s)) > 0.0 && (store.node == node || problem.reachable_from(store.node)[node.0])
            })
        };
        if !cell.inputs.iter().all(|port| port.node == self.layout.cold_bus || supplied(port.node)) {
            return false;
        }
        // The bus's room.
        if supplied(self.layout.cold_bus) {
            return false;
        }
        let processes = || self.layout.processes.iter().enumerate().map(|(p, (key, _))| (p, key));
        let room = processes().any(|(p, key)| match key {
            ProcessKey::Radiator(_) | ProcessKey::RadiatorShade(_) => short(p),
            ProcessKey::Evaporator(_) => short(p) && problem.processes[p].inputs.iter().all(|port| supplied(port.node)),
            _ => false,
        });
        // What else there is to give.
        if room || processes().any(|(p, key)| matches!(key, ProcessKey::Solar(_) | ProcessKey::Generator(_)) && short(p)) {
            return false;
        }
        let Some(bus) = cell.outputs.first().map(|port| port.node) else { return false };
        let battery = problem.stores.iter().enumerate().filter(|(_, store)| store.node == bus).any(|(s, store)| {
            let s = StoreId(s);
            let most = if self.sim.level(s) < store.capacity { store.max_charge } else { 0.0 };
            // A tolerance on the flow of either, the cell's or its own.
            let scale = if most.is_finite() { most.max(cell.outputs[0].rate) } else { 0.0 };
            self.sim.charge(s) - self.sim.discharge(s) < most - SHORT_EPS * scale
        });
        battery
            || processes().any(|(p, key)| match key {
                // One that has tripped asks for nothing, for want of power.
                ProcessKey::Antenna(part) if vessel.part(*part).is_some_and(|x| x.antenna_tripped && (x.antenna_relay || x.antenna_originating)) => true,
                _ => matches!(problem.processes[p].role, Role::Load { .. }) && problem.processes[p].inputs.iter().any(|port| port.node == bus) && short(p),
            })
    }

    fn part_mut<'a>(&self, vessel: &'a mut Vessel, part: PartId) -> Option<&'a mut crate::world::Part> {
        let at = *self.layout.part_index.get(&part)?;
        if vessel.parts.get(at).is_some_and(|p| p.id == part) {
            return vessel.parts.get_mut(at);
        }
        // The vessel came apart while its simulation was behind: what is
        // left of it has moved up.
        vessel.part_mut(part)
    }
}

/// Stop everything on a vessel at `ut`: what is left when its simulation
/// cannot produce a result (solver-spec §6.6).
fn freeze(vessel: &mut Vessel, ut: f64, reason: String, changes: &mut Changes) {
    log::error!(target: "resources", "vessel {} at UT {ut}: {reason}; nothing flows on it until its structure changes or the game is loaded", vessel.id);
    for part in &mut vessel.parts {
        for tank in &mut part.tanks {
            tank.level = Level::constant(ut, tank.level.at(ut, tank.capacity));
            tank.boiloff_rate = 0.0;
        }
        if let Some(b) = &mut part.battery {
            b.level = Level::constant(ut, b.level.at(ut, b.capacity));
        }
        if let Some(w) = &mut part.wheel {
            w.level = Level::constant(ut, w.level.at(ut, w.capacity));
        }
        part.thrust_fraction = 0.0;
        part.devices = Default::default();
        changes.thermal.insert(part.id);
        changes.tanks.insert(part.id);
        changes.power.insert(part.id);
        changes.output.insert(part.id);
    }
    if let Some(c) = &mut vessel.coolant {
        c.cold = Level::constant(ut, c.cold.at(ut, c.capacity_j));
        changes.thermal.extend(thermal::coolant_tanks(&vessel.parts).map(|(part, _)| part));
    }
    vessel.fault = Some(reason);
    changes.summary = true;
}

/// What advancing one group reported, for the calling thread to merge.
struct Outcome {
    /// The group's member, and its parts whose mirrored state changed.
    vessel: VesselId,
    changes: Changes,
    /// The simulation stopped: at what time, and why. The group is to be
    /// dropped and its vessels frozen.
    failure: Option<(f64, SimError)>,
    /// The event budget ran out: the time reached and the events processed.
    out_of_budget: Option<(f64, u64)>,
}

impl GroupSim {
    /// A rough measure of the work advancing to `ut` is: zero when nothing
    /// is due before `ut` (advancing then only moves the clock), otherwise
    /// the size of the problem times the number of events to expect, taking
    /// the wait for the first as typical of the rest. A function of the
    /// simulation's state alone, so the decision it feeds is the same on
    /// every run; it only decides where a group is advanced, never what the
    /// result is.
    fn load_before(&self, ut: f64) -> f64 {
        let now = self.sim.time();
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(ut > now) {
            return 0.0;
        }
        let first = self.sim.next_event_time().unwrap_or(f64::INFINITY).min(self.sun_until).max(now);
        if first > ut {
            return 0.0;
        }
        let events = 1.0 + ((ut - first) / (first - now).max(1.0)).min(MAX_EXPECTED_EVENTS);
        (self.sim.stores() + self.sim.processes()) as f64 * events
    }

    /// Enforce `COMM-7` on every antenna of `vessel`: an antenna asking for
    /// power that gets less than its full draw trips offline (demand -> 0)
    /// rather than derating; a tripped antenna recovers automatically once
    /// batteries reach [`catalog::ANTENNA_RECOVERY_FRACTION`] (or with no
    /// battery) and the bus can sustain its full draw.
    fn reconcile_antennas(
        &mut self,
        vessel: &mut Vessel,
        touched: &mut Touched,
        changes: &mut Changes,
    ) -> Result<(), SimError> {
        let antennas: Vec<(usize, PartId)> = self
            .layout
            .processes
            .iter()
            .enumerate()
            .filter_map(|(i, (k, _))| match *k {
                ProcessKey::Antenna(p) => Some((i, p)),
                _ => None,
            })
            .collect();
        if antennas.is_empty() {
            return Ok(());
        }

        // Clear trip flag if the antenna was retracted: a folded antenna
        // draws no power and resets its breaker.
        for &(_, part_id) in &antennas {
            if let Some(p) = self.part_mut(vessel, part_id) {
                if p.antenna_tripped && !p.antenna_deployed() {
                    p.antenna_tripped = false;
                    changes.comms = true;
                    changes.power.insert(part_id);
                }
            }
        }

        // Trip pass: any active antenna receiving less than full power trips.
        let mut just_tripped: BTreeSet<PartId> = BTreeSet::new();
        let mut to_trip: Vec<(usize, PartId)> = Vec::new();
        for &(pi, part_id) in &antennas {
            let id = ProcessId(pi);
            if self.sim.setpoint(id) > 0.0 && self.sim.activity(id) < 1.0 - ACTIVITY_EPS {
                to_trip.push((pi, part_id));
            }
        }
        for (pi, part_id) in to_trip {
            if let Some(p) = self.part_mut(vessel, part_id) {
                p.antenna_tripped = true;
            }
            just_tripped.insert(part_id);
            touched.note(&self.sim.set_demand(ProcessId(pi), 0.0)?);
            changes.power.insert(part_id);
            changes.comms = true;
        }

        // Recovery pass: tripped deployed antennas probe the bus once total
        // battery charge is at/above the recovery threshold (or on a
        // batteryless vessel). If the bus sustains full draw without starving
        // any active antenna, the breaker resets; if the antenna is not
        // currently demanding power (e.g. a non-relay antenna whose flow was
        // dropped while tripped), its demand returns to 0 until comms uses it.
        let candidates: Vec<(usize, PartId)> = antennas
            .iter()
            .copied()
            .filter(|&(_, part_id)| {
                !just_tripped.contains(&part_id)
                    && vessel.part(part_id).is_some_and(|p| p.antenna_tripped && p.antenna_deployed())
            })
            .collect();
        if candidates.is_empty() {
            return Ok(());
        }

        let (mut bat_level, mut bat_cap) = (0.0, 0.0);
        for (i, key) in self.layout.stores.iter().enumerate() {
            if let StoreKey::Battery(part_id) = *key {
                if let Some(b) = vessel.part(part_id).and_then(|p| p.battery.as_ref()) {
                    bat_level += self.sim.level(StoreId(i));
                    bat_cap += b.capacity;
                }
            }
        }
        if bat_cap > 0.0 && bat_level < catalog::ANTENNA_RECOVERY_FRACTION * bat_cap - TOTAL_ON_THRESHOLD * bat_cap {
            return Ok(());
        }

        for (pi, part_id) in candidates {
            let ev = self.sim.set_demand(ProcessId(pi), 1.0)?;
            let all_full = antennas.iter().all(|&(ai, _)| {
                let id = ProcessId(ai);
                self.sim.setpoint(id) == 0.0 || self.sim.activity(id) >= 1.0 - ACTIVITY_EPS
            });
            if all_full {
                let wants_now = vessel.part(part_id).is_some_and(|p| p.antenna_relay || p.antenna_originating);
                if let Some(p) = self.part_mut(vessel, part_id) {
                    p.antenna_tripped = false;
                }
                if wants_now {
                    touched.note(&ev);
                } else {
                    let _ = self.sim.set_demand(ProcessId(pi), 0.0)?;
                }
                changes.power.insert(part_id);
                changes.comms = true;
            } else {
                let _ = self.sim.set_demand(ProcessId(pi), 0.0)?;
            }
        }
        Ok(())
    }

    /// The landing legs' motors go at the power they get from now on
    /// (LEG-2). On rails in space nothing bears on a leg (LEG-5).
    fn drive_legs(&self, vessel: &mut Vessel, changes: &mut Changes) {
        let free = vessel.on_rails() && !vessel.landed();
        for (i, (key, _)) in self.layout.processes.iter().enumerate() {
            let ProcessKey::Leg(id) = *key else { continue };
            let power = snap(self.sim.activity(ProcessId(i)));
            let Some(p) = self.part_mut(vessel, id) else { continue };
            let Some(deploy_s) = p.def().and_then(|d| d.leg.as_ref()).map(|l| l.deploy_s) else { continue };
            let Some(leg) = p.leg.as_mut() else { continue };
            let (was, moving) = (leg.power, leg.deploy.moving());
            leg.power = power;
            if free {
                leg.pace = 1.0;
            }
            leg.drive(deploy_s, self.sim.time());
            if leg.power != was || leg.deploy.moving() != moving {
                changes.output.insert(id);
            }
        }
    }

    /// Advance to `ut` and refresh the mirror in `vessel`. Touches nothing
    /// but the group's own simulation and vessel: this is what a worker
    /// thread runs.
    ///
    /// With `trace`, each stretch it advances at constant rates is
    /// recorded there ([`Stretches`], [`GroupSim::stretch_record`]).
    fn advance(&mut self, vessel: &mut Vessel, roster: &[Kerbal], bodies: &Ephemeris, ut: f64, mut trace: Option<&mut Vec<TraceRecord>>) -> Outcome {
        let mut touched = Touched::default();
        let mut out = Outcome { vessel: vessel.id, changes: Changes::default(), failure: None, out_of_budget: None };
        let antenna_procs: Vec<usize> = self
            .layout
            .processes
            .iter()
            .enumerate()
            .filter_map(|(i, (k, _))| matches!(k, ProcessKey::Antenna(_)).then_some(i))
            .collect();
        let leg_procs: Vec<usize> = self.layout.processes.iter().enumerate().filter_map(|(i, (k, _))| matches!(k, ProcessKey::Leg(_)).then_some(i)).collect();
        // One sunlight window at a time: at the end of each the schedule is
        // worked out again for the next.
        for _ in 0..100_000 {
            // A step of the coolant that fell due stopped the advance there
            // (or fell due outside one). What it leaves may be less cold
            // than there was, so what runs is looked at again.
            if self.layout.coolant.as_ref().is_some_and(|c| c.due(&self.sim)) {
                let stepped = self.step_coolant(&mut touched).and_then(|()| self.reconcile_antennas(vessel, &mut touched, &mut out.changes));
                if let Err(e) = stepped {
                    out.failure = Some((self.sim.time(), e));
                    break;
                }
            }
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            if !(ut > self.sim.time()) {
                break;
            }
            // Parts that change on their own (a panel or antenna ending a
            // move, an RTG's decay) are brought in line at the time they do.
            let now = self.sim.time();
            if !leg_procs.is_empty() {
                self.drive_legs(vessel, &mut out.changes);
            }
            let local = next_local_change(vessel, now);
            let target = ut.min(self.sun_until.max(now)).min(local.max(now));
            let skips = self.sim.stats().skips;
            let any_tripped = vessel.parts.iter().any(|p| p.antenna_tripped);
            let watch_keys = &self.watch_keys;
            let mut antenna_stop = false;
            let mut stretches = trace.is_some().then(|| Stretches::start(&self.sim, &self.layout.problem));
            let mut leg_stop = false;
            let mut coolant_stop = false;
            let coolant_watch = self.coolant_watch;
            let last_coolant: &[StoreId] = self.layout.coolant.as_ref().filter(|c| c.next() == 0.0).map_or(&[], |c| &c.tanks);
            let result = if antenna_procs.is_empty() && leg_procs.is_empty() && self.layout.coolant.is_none() {
                self.sim.advance_with(target, &mut |e| {
                    touched.note(e);
                    if let Some(s) = stretches.as_mut() {
                        s.event(e);
                    }
                })
            } else {
                self.sim.advance_while(target, &mut |e| {
                    touched.note(e);
                    if let Some(s) = stretches.as_mut() {
                        s.event(e);
                    }
                    let tripped = e.processes.iter().any(|p| {
                        antenna_procs.contains(&p.process.0) && p.demand > 0.0 && p.activity < 1.0 - ACTIVITY_EPS
                    });
                    let recover = any_tripped
                        && e.causes.iter().any(|c| match c {
                            Cause::Threshold { watch, .. } => {
                                matches!(watch_keys.get(&watch.0), Some(WatchKey::AntennaRecover { .. }))
                            }
                            Cause::Scheduled { .. } => true,
                            _ => false,
                        });
                    // A leg goes on at the power it gets from here.
                    leg_stop = e.processes.iter().any(|p| leg_procs.contains(&p.process.0));
                    antenna_stop = tripped || recover;
                    coolant_stop = e.causes.iter().any(|c| match c {
                        Cause::Threshold { watch, .. } => Some(*watch) == coolant_watch,
                        Cause::StoreEmpty(s) => last_coolant.contains(s),
                        _ => false,
                    });
                    !(antenna_stop || leg_stop || coolant_stop)
                })
            };
            if self.sim.stats().skips != skips {
                // Whole cycles were skipped: every store is on a segment
                // anchored after the skip, and no event said so.
                touched = Touched::everything();
            }
            if let (Some(mut s), Some(records)) = (stretches, trace.as_deref_mut()) {
                let end = match &result {
                    Ok(_) if target < ut && target == self.sun_until => End::Until("sunlight"),
                    Ok(_) if target < ut => End::Until("local_change"),
                    Ok(_) => End::Until("ut"),
                    Err(SimError::EventLimit { .. }) => End::EventLimit,
                    Err(e) => End::Failed(e.to_string()),
                };
                s.finish(&self.sim, end);
                records.extend(s.pieces.iter().map(|p| self.stretch_record(p)));
            }
            let result = match result {
                Ok(_) if antenna_stop => self.reconcile_antennas(vessel, &mut touched, &mut out.changes).map(|()| true),
                Ok(_) if leg_stop || coolant_stop => Ok(true),
                Ok(_) if target < ut => {
                    let (settled, antenna_settled) = settle_deploys(vessel, self.sim.time());
                    if antenna_settled {
                        out.changes.comms = true;
                    }
                    out.changes.power.extend(settled.iter().copied());
                    out.changes.output.extend(settled);
                    self.sync_sun(vessel, bodies, &mut touched)
                        .and_then(|()| self.sync_demands(vessel, roster, &mut touched))
                        .and_then(|()| self.reconcile_antennas(vessel, &mut touched, &mut out.changes))
                        .map(|()| true)
                }
                Ok(_) => self.reconcile_antennas(vessel, &mut touched, &mut out.changes).map(|()| false),
                Err(e) => Err(e),
            };
            match result {
                Ok(true) => continue,
                Ok(false) => break,
                Err(SimError::EventLimit { time, events }) => {
                    // The state is valid at `time`; the group lags and
                    // carries on at the next frame.
                    out.out_of_budget = Some((time, events));
                    break;
                }
                Err(e) => {
                    out.failure = Some((self.sim.time(), e));
                    break;
                }
            }
        }
        self.refresh(vessel, &touched, &mut out.changes);
        out
    }
}

/// What ended a stretch of an advance.
enum End {
    /// An instant of the simulation, with its causes.
    Event(Vec<Cause>),
    /// The time the advance was asked to reach: the frame's UT, the end of
    /// a sunlight window, or a part that changes on its own.
    Until(&'static str),
    /// The event budget ran out.
    EventLimit,
    /// The simulation failed.
    Failed(String),
}

/// One stretch of an advance at constant rates (solver-spec §6.1): from
/// one instant to the next, or to the end of the advance.
struct Stretch {
    from: f64,
    to: f64,
    end: End,
    /// Whole periods skipped in it, and the period (§6.5): not a stretch at
    /// constant rates.
    skipped: Option<(u64, f64)>,
    level: Vec<f64>,
    level_end: Vec<f64>,
    charge: Vec<f64>,
    discharge: Vec<f64>,
    activity: Vec<f64>,
    demand: Vec<f64>,
}

/// The stretches of one call that advances a group's simulation, built
/// from the state at its start and the events it hands out (each names
/// exactly the stores and processes that changed). Only made while
/// tracing; it reads the simulation and changes nothing.
struct Stretches {
    from: f64,
    level: Vec<f64>,
    charge: Vec<f64>,
    discharge: Vec<f64>,
    activity: Vec<f64>,
    demand: Vec<f64>,
    capacity: Vec<f64>,
    vent: Vec<bool>,
    pieces: Vec<Stretch>,
}

impl Stretches {
    fn start(sim: &Sim, problem: &Problem) -> Stretches {
        let stores = 0..sim.stores();
        let processes = 0..sim.processes();
        Stretches {
            from: sim.time(),
            level: stores.clone().map(|i| sim.level(StoreId(i))).collect(),
            charge: stores.clone().map(|i| sim.charge(StoreId(i))).collect(),
            discharge: stores.clone().map(|i| sim.discharge(StoreId(i))).collect(),
            activity: processes.clone().map(|i| sim.activity(ProcessId(i))).collect(),
            demand: processes.map(|i| sim.demand(ProcessId(i))).collect(),
            capacity: problem.stores.iter().map(|s| s.capacity).collect(),
            vent: problem.stores.iter().map(|s| s.vent).collect(),
            pieces: Vec::new(),
        }
    }

    /// Each store's level at `t` on the rates in force (a vent holds
    /// nothing).
    fn levels_at(&self, t: f64) -> Vec<f64> {
        (0..self.level.len())
            .map(|i| {
                let net = self.charge[i] - self.discharge[i];
                if self.vent[i] {
                    0.0
                } else if net == 0.0 {
                    self.level[i]
                } else {
                    (self.level[i] + net * (t - self.from)).clamp(0.0, self.capacity[i])
                }
            })
            .collect()
    }

    fn event(&mut self, e: &Event) {
        let skipped = e.causes.iter().find_map(|c| match c {
            Cause::CycleSkip { periods, period } => Some((*periods, *period)),
            _ => None,
        });
        // A skip leaves a store it does not list where it was when the
        // skip began, whole periods before its end.
        let mut level_end = self.levels_at(match skipped {
            Some((n, period)) => e.time - n as f64 * period,
            None => e.time,
        });
        for s in &e.stores {
            level_end[s.store.0] = s.level;
        }
        if e.time > self.from {
            self.pieces.push(Stretch {
                from: self.from,
                to: e.time,
                end: End::Event(e.causes.clone()),
                skipped,
                level: self.level.clone(),
                level_end: level_end.clone(),
                charge: self.charge.clone(),
                discharge: self.discharge.clone(),
                activity: self.activity.clone(),
                demand: self.demand.clone(),
            });
        }
        self.from = self.from.max(e.time);
        self.level = level_end;
        for s in &e.stores {
            self.charge[s.store.0] = s.charge;
            self.discharge[s.store.0] = s.discharge;
        }
        for p in &e.processes {
            self.activity[p.process.0] = p.activity;
            self.demand[p.process.0] = p.demand;
        }
    }

    /// The last stretch, to where the simulation stopped.
    fn finish(&mut self, sim: &Sim, end: End) {
        let to = sim.time();
        if to > self.from {
            self.pieces.push(Stretch {
                from: self.from,
                to,
                end,
                skipped: None,
                level: std::mem::take(&mut self.level),
                level_end: (0..sim.stores()).map(|i| sim.level(StoreId(i))).collect(),
                charge: std::mem::take(&mut self.charge),
                discharge: std::mem::take(&mut self.discharge),
                activity: std::mem::take(&mut self.activity),
                demand: std::mem::take(&mut self.demand),
            });
        }
    }
}

impl GroupSim {
    /// What store `i` is: its kind and part, and the tank's index.
    fn store_json(&self, i: usize) -> serde_json::Map<String, serde_json::Value> {
        use serde_json::json;
        let (kind, part, tank) = match self.layout.stores.get(i) {
            Some(StoreKey::Tank(p, t)) => ("tank", Some(*p), Some(*t)),
            Some(StoreKey::Battery(p)) => ("battery", Some(*p), None),
            Some(StoreKey::Manifold(p)) => ("manifold", Some(*p), None),
            Some(StoreKey::Vent(p, t, _)) => ("vent", Some(*p), Some(*t)),
            Some(StoreKey::RtgHeat(p)) => ("rtg_heat", Some(*p), None),
            Some(StoreKey::HeatVent(p)) => ("heat_vent", Some(*p), None),
            Some(StoreKey::Wheel(p)) => ("wheel", Some(*p), None),
            Some(StoreKey::Coolant) => ("coolant", None, None),
            None => ("unknown", None, None),
        };
        let mut m = serde_json::Map::new();
        m.insert("store".into(), json!(i));
        m.insert("kind".into(), json!(kind));
        m.insert("part".into(), json!(part));
        if let Some(t) = tank {
            m.insert("tank".into(), json!(t));
        }
        m
    }

    fn node_resource(&self, node: NodeId) -> (&str, &str) {
        let p = &self.layout.problem;
        let n = &p.nodes[node.0];
        (p.resources.get(n.resource.0).map_or("", |r| r.name.as_str()), n.name.as_str())
    }

    /// The part a process is for.
    fn process_part(&self, i: usize) -> Option<PartId> {
        self.layout.processes.get(i).map(|(k, _)| match *k {
            ProcessKey::Engine(p)
            | ProcessKey::Boiloff(p, _)
            | ProcessKey::Leak(p, _, _)
            | ProcessKey::Cooler(p, _, _)
            | ProcessKey::Avionics(p)
            | ProcessKey::Generator(p)
            | ProcessKey::Solar(p)
            | ProcessKey::FuelCell(p)
            | ProcessKey::Refill(p)
            | ProcessKey::TestLoad(p)
            | ProcessKey::Light(p)
            | ProcessKey::Antenna(p)
            | ProcessKey::Radiator(p)
            | ProcessKey::RadiatorShade(p)
            | ProcessKey::Evaporator(p)
            | ProcessKey::Thermometer(p)
            | ProcessKey::RtgHeat(p)
            | ProcessKey::RtgPassive(p)
            | ProcessKey::RtgOutlet(p)
            | ProcessKey::Rcs(p)
            | ProcessKey::Wheel(p)
            | ProcessKey::WheelRefill(p)
            | ProcessKey::Leg(p) => p,
        })
    }

    fn cause_json(&self, c: &Cause) -> serde_json::Value {
        use serde_json::{json, Value};
        let with_store = |cause: &str, s: StoreId| {
            let mut m = self.store_json(s.0);
            m.insert("cause".into(), json!(cause));
            Value::Object(m)
        };
        match c {
            Cause::Started => json!({ "cause": "started" }),
            Cause::StoreEmpty(s) => with_store("empty", *s),
            Cause::StoreFull(s) => with_store("full", *s),
            Cause::Threshold { watch, store } => {
                let mut v = with_store("threshold", *store);
                v["watch"] = json!(self.watch_keys.get(&watch.0).map(|k| format!("{k:?}")));
                v
            }
            Cause::Scheduled(id) => json!({ "cause": if self.sun_schedules.contains(id) { "sunlight" } else { "scheduled" } }),
            Cause::Trajectory { process, kind } => json!({ "cause": "trajectory", "process": process.0, "part": self.process_part(process.0), "change": format!("{kind:?}") }),
            Cause::External => json!({ "cause": "external" }),
            Cause::CycleSkip { periods, period } => json!({ "cause": "cycle_skip", "periods": periods, "period_s": period }),
        }
    }

    /// A stretch as the `resources` trace's `advance` record: the
    /// interval, what ended it, the problem's size, each store's level and
    /// flows, each process's activity and flows, and the shortages by
    /// consumer and by class.
    fn stretch_record(&self, s: &Stretch) -> TraceRecord {
        use serde_json::{json, Value};
        let p = &self.layout.problem;
        let bounded_by: Vec<Value> = match &s.end {
            End::Event(causes) => causes.iter().map(|c| self.cause_json(c)).collect(),
            End::Until(what) => vec![json!({ "cause": "until", "limit": what })],
            End::EventLimit => vec![json!({ "cause": "event_limit" })],
            End::Failed(e) => vec![json!({ "cause": "failed", "error": e })],
        };
        // The flow problem's size: an activity per process, a flow per
        // edge, a charge and a discharge per store; conservation at each
        // node, and each limit.
        let problem = json!({
            "variables": p.processes.len() + p.edges.len() + 2 * p.stores.len(),
            "constraints": p.nodes.len() + p.limits.len(),
            "processes": p.processes.len(),
            "stores": p.stores.len(),
            "edges": p.edges.len(),
            "nodes": p.nodes.len(),
            "limits": p.limits.len(),
        });
        let stores: Vec<Value> = (0..s.level.len().min(p.stores.len()))
            .map(|i| {
                let mut m = self.store_json(i);
                m.insert("resource".into(), json!(self.node_resource(p.stores[i].node).0));
                m.insert("capacity".into(), json!(p.stores[i].capacity));
                m.insert("level".into(), json!(s.level[i]));
                m.insert("level_end".into(), json!(s.level_end[i]));
                m.insert("charge".into(), json!(s.charge[i]));
                m.insert("discharge".into(), json!(s.discharge[i]));
                Value::Object(m)
            })
            .collect();
        let mut processes = Vec::new();
        let mut shortages = Vec::new();
        // Class -> (consumers short, missing rate by resource).
        let mut by_class: BTreeMap<i32, (usize, BTreeMap<String, f64>)> = BTreeMap::new();
        for (i, process) in p.processes.iter().enumerate().take(s.activity.len()) {
            let (activity, demand) = (s.activity[i], s.demand[i]);
            let ports = |ports: &[nova_solver::Port], sign: f64, scale: f64| -> Vec<Value> {
                ports
                    .iter()
                    .map(|port| {
                        let (resource, node) = self.node_resource(port.node);
                        json!({ "resource": resource, "node": node, "rate": sign * port.rate * scale })
                    })
                    .collect()
            };
            let mut flows = ports(&process.inputs, -1.0, activity);
            flows.extend(ports(&process.outputs, 1.0, activity));
            let role = match process.role {
                Role::Load { class } => json!({ "role": "load", "class": class }),
                Role::Producer { curtail_rank } => json!({ "role": "producer", "curtail_rank": curtail_rank }),
            };
            let part = self.process_part(i);
            let mut entry = json!({ "process": i, "name": process.name, "part": part, "demand": demand, "activity": activity, "flows": flows });
            if let (Value::Object(e), Value::Object(r)) = (&mut entry, &role) {
                e.extend(r.clone());
            }
            processes.push(entry);
            if let Role::Load { class } = process.role {
                if demand > 0.0 && activity < demand * (1.0 - ACTIVITY_EPS) {
                    let missing = ports(&process.inputs, 1.0, demand - activity);
                    let slot = by_class.entry(class).or_default();
                    slot.0 += 1;
                    for port in &process.inputs {
                        *slot.1.entry(self.node_resource(port.node).0.to_string()).or_default() += port.rate * (demand - activity);
                    }
                    shortages.push(json!({ "process": i, "name": process.name, "part": part, "class": class, "demand": demand, "activity": activity, "missing": missing }));
                }
            }
        }
        let shortages_by_class: Vec<Value> = by_class
            .into_iter()
            .map(|(class, (consumers, missing))| {
                let missing: Vec<Value> = missing.into_iter().map(|(resource, rate)| json!({ "resource": resource, "rate": rate })).collect();
                json!({ "class": class, "consumers": consumers, "missing": missing })
            })
            .collect();
        let mut data = json!({
            "from_ut": s.from,
            "to_ut": s.to,
            "interval_s": s.to - s.from,
            "bounded_by": bounded_by,
            "problem": problem,
            "stores": stores,
            "processes": processes,
            "shortages": shortages,
            "shortages_by_class": shortages_by_class,
        });
        if let Some((periods, period)) = s.skipped {
            data["skipped"] = json!({ "periods": periods, "period_s": period });
        }
        // The group is the task's to say (`Sims::advance_groups`): a group
        // does not hold its own id.
        TraceRecord { subsystem: Subsystem::Resources, tick: 0, ut: s.to, vessel: Some(self.vessel), group: None, kind: "advance", data }
    }
}

/// Every resource group's simulation.
#[derive(Debug)]
pub struct Sims {
    groups: BTreeMap<GroupId, GroupSim>,
    /// The group each simulated vessel is in.
    group_of: BTreeMap<VesselId, GroupId>,
    /// Vessels whose simulation failed, with the revision it failed at. They
    /// are tried again when their structure changes.
    failed: BTreeMap<VesselId, u64>,
    options: Options,
    /// The workers groups are advanced on.
    pool: Pool,
    /// Advances that handed groups to the workers, for tests and
    /// diagnostics.
    fan_outs: u64,
    /// The `resources` trace records of the advances since they were last
    /// taken, group by group in group-id order ([`Sims::set_tracing`]);
    /// `None` while nothing is traced, and then none is made.
    traced: Option<Vec<TraceRecord>>,
}

/// What crosses to a worker thread: a group's simulation (which owns its
/// solver), a vessel, the body table by reference, and the outcome back.
const _: () = {
    const fn send<T: Send>() {}
    const fn sync<T: Sync>() {}
    send::<GroupSim>();
    send::<Vessel>();
    send::<Outcome>();
    sync::<Ephemeris>();
};

impl Default for Sims {
    fn default() -> Self {
        Sims::new()
    }
}

impl Sims {
    /// Simulations advanced on one worker thread per core.
    pub fn new() -> Self {
        Sims::with_workers(0)
    }

    /// Simulations advanced on `workers` threads; 0 for one per core, 1 for
    /// the calling thread alone. The results do not depend on the number.
    pub fn with_workers(workers: usize) -> Self {
        Sims {
            groups: BTreeMap::new(),
            group_of: BTreeMap::new(),
            failed: BTreeMap::new(),
            options: options(),
            pool: Pool::new(workers),
            fan_outs: 0,
            traced: None,
        }
    }

    /// Record what each group's advances compute, for the replay's tracer
    /// (`resources`, [`crate::trace`]), or stop. Write-only: what is
    /// simulated is the same either way.
    pub fn set_tracing(&mut self, on: bool) {
        match (on, self.traced.is_some()) {
            (true, false) => self.traced = Some(Vec::new()),
            (false, true) => self.traced = None,
            _ => {}
        }
    }

    /// The trace records made since they were last taken, in group-id
    /// order within each advance. Their tick and UT are the caller's to
    /// stamp.
    pub fn take_traced(&mut self) -> Vec<TraceRecord> {
        self.traced.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Change the number of worker threads (as [`Sims::with_workers`]).
    /// Threads already started for the old number are stopped.
    pub fn set_workers(&mut self, workers: usize) {
        self.pool = Pool::new(workers);
    }

    pub fn workers(&self) -> usize {
        self.pool.workers()
    }

    /// The worker pool, for other work fanned out the same way (the
    /// vessels' aerodynamic models, [`crate::aero::AeroModels`]).
    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    /// How many advances have handed groups to the worker threads.
    pub fn fan_outs(&self) -> u64 {
        self.fan_outs
    }

    /// Forget every simulation: the world was replaced. The next
    /// [`Sims::sync`] builds them again from the world.
    pub fn clear(&mut self) {
        self.groups.clear();
        self.group_of.clear();
        self.failed.clear();
    }

    /// The group `vessel` is simulated in, if it is simulated.
    pub fn group_of(&self, vessel: VesselId) -> Option<GroupId> {
        self.group_of.get(&vessel).copied()
    }

    /// The vessels of `group`, in id order.
    pub fn members(&self, group: GroupId) -> Vec<VesselId> {
        self.groups.get(&group).map(|g| vec![g.vessel]).unwrap_or_default()
    }

    /// The groups that are simulated now, in id order.
    pub fn groups(&self) -> Vec<GroupId> {
        self.groups.keys().copied().collect()
    }

    fn sim_of(&self, vessel: VesselId) -> Option<&GroupSim> {
        self.groups.get(self.group_of.get(&vessel)?)
    }

    fn sim_of_mut(&mut self, vessel: VesselId) -> Option<&mut GroupSim> {
        self.groups.get_mut(self.group_of.get(&vessel)?)
    }

    /// A new group for a vessel that is in none: the vessel alone.
    fn found(&mut self, vessel: VesselId, group: GroupSim) {
        let id = GroupId(vessel);
        self.groups.insert(id, group);
        self.group_of.insert(vessel, id);
    }

    /// Drop the group `vessel` is in.
    fn disband(&mut self, vessel: VesselId) {
        if let Some(id) = self.group_of.remove(&vessel) {
            self.groups.remove(&id);
            self.group_of.retain(|_, g| *g != id);
        }
    }

    /// One group's simulation as text: its members, the solver problem
    /// it was built from, the `Sim`'s state and clock (the debug channel).
    pub fn describe_group(&self, group: GroupId) -> Option<String> {
        self.groups.get(&group).map(|g| format!("{g:#?}"))
    }

    /// The UT every running simulation has reached, if any is running.
    pub fn simulated_through(&self) -> Option<f64> {
        self.groups.values().map(|s| s.sim.time()).min_by(f64::total_cmp)
    }

    /// The time of the next resource event in `vessel`'s group, for tests
    /// and diagnostics.
    pub fn next_event(&self, vessel: VesselId) -> Option<f64> {
        self.sim_of(vessel)?.sim.next_event_time()
    }

    /// Events processed, periods skipped and solver calls, summed over the
    /// simulations that exist now.
    pub fn stats(&self) -> (u64, u64, u64) {
        self.groups.values().fold((0, 0, 0), |a, s| {
            let st = s.sim.stats();
            (a.0 + st.events, a.1 + st.skipped_periods, a.2 + st.solves)
        })
    }

    fn fail(&mut self, vessel: &mut Vessel, ut: f64, error: &SimError, changes: &mut Changes) {
        self.disband(vessel.id);
        self.failed.insert(vessel.id, vessel.revision);
        freeze(vessel, ut, format!("resource simulation stopped: {error}"), changes);
    }

    /// Bring every simulation in line with the world at its current UT:
    /// start the ones that are missing, rebuild the ones whose vessel
    /// changed structure, and apply changed demands and orbits. Clears
    /// `dirty`.
    pub fn sync(&mut self, world: &mut World, bodies: &Ephemeris) -> ChangeSet {
        let ut = world.ut;
        self.groups.retain(|_, g| world.vessels.contains_key(&g.vessel));
        let groups = &self.groups;
        self.group_of.retain(|_, g| groups.contains_key(g));
        self.failed.retain(|id, _| world.vessels.contains_key(id));
        // A change is made at the world's UT: a simulation that is behind
        // (architecture §6) is brought there first.
        let behind: BTreeSet<GroupId> = world
            .vessels
            .values()
            .filter(|v| self.sim_of(v.id).is_some_and(|vs| (v.dirty || vs.revision != Some(v.revision)) && vs.sim.time() < ut))
            .filter_map(|v| self.group_of(v.id))
            .collect();
        let mut out = self.advance_groups(world, bodies, &behind, ut);
        let roster = &world.roster;
        for vessel in world.vessels.values_mut() {
            let mut changes = Changes::default();
            let mut touched = Touched::default();
            let dirty = std::mem::take(&mut vessel.dirty);
            let group = self.group_of.get(&vessel.id).copied();
            // Between steps the coolant's capacity is of a little more than
            // the tanks hold. A vessel that came apart, or on which nothing
            // evaporates any more, has exactly what they hold (THERM-8); one
            // loaded in mid-step goes on where it was.
            let (changed, at) = match group.and_then(|g| self.groups.get(&g)) {
                Some(vs) => (vs.revision != Some(vessel.revision), vs.sim.time()),
                None => (false, ut),
            };
            let mut stepped = false;
            if changed || (dirty && !vessel.parts.iter().any(|p| p.evaporating())) {
                let now = match vessel.coolant {
                    Some(c) => c.piece(&vessel.parts, at),
                    // One that came apart while its simulation was behind
                    // may have been taken to have boiled its last, on rates
                    // that had since changed.
                    None if changed => thermal::Coolant::warm(&vessel.parts, at),
                    None => None,
                };
                if vessel.coolant != now {
                    vessel.coolant = now;
                    stepped = true;
                    changes.thermal.extend(thermal::coolant_tanks(&vessel.parts).map(|(part, _)| part));
                }
            }
            let result = match group.and_then(|g| self.groups.get_mut(&g)) {
                None if self.failed.get(&vessel.id) == Some(&vessel.revision) => continue,
                None => GroupSim::start(vessel, roster, ut, bodies, self.options, &mut touched).map(|vs| {
                    self.found(vessel.id, vs);
                    self.failed.remove(&vessel.id);
                    if vessel.fault.take().is_some() {
                        changes.summary = true;
                    }
                }),
                Some(vs) if changed || stepped => vs.restructure(vessel, roster, bodies, &mut touched),
                Some(vs) if dirty => {
                    vs.sync_sun(vessel, bodies, &mut touched).and_then(|()| vs.sync_demands(vessel, roster, &mut touched))
                }
                Some(_) => continue,
            };
            match result {
                Ok(()) => {
                    let ant_res = if let Some(vs) = self.sim_of_mut(vessel.id) {
                        vs.reconcile_antennas(vessel, &mut touched, &mut changes)
                    } else {
                        Ok(())
                    };
                    match ant_res {
                        Ok(()) => {
                            if let Some(vs) = self.sim_of(vessel.id) {
                                vs.refresh(vessel, &touched, &mut changes);
                            }
                        }
                        Err(e) => self.fail(vessel, ut, &e, &mut changes),
                    }
                }
                Err(e) => self.fail(vessel, ut, &e, &mut changes),
            }
            if !changes.is_empty() {
                // Added to what catching up changed, not in place of it.
                out.entry(vessel.id).or_default().merge(changes);
            }
        }
        out
    }

    /// Advance every simulation to `ut` and move the world's clock there.
    pub fn advance(&mut self, world: &mut World, bodies: &Ephemeris, ut: f64) -> ChangeSet {
        let all: BTreeSet<GroupId> = self.groups.keys().copied().collect();
        let out = self.advance_groups(world, bodies, &all, ut);
        world.ut = ut;
        out
    }

    /// Advance to `ut` the simulations of the groups that have a vessel in
    /// `only`, each group as a whole, leaving the others where they are,
    /// and move the world's clock there. The others catch up when they are
    /// next advanced: each group has its own clock.
    pub fn advance_some(&mut self, world: &mut World, bodies: &Ephemeris, ut: f64, only: &BTreeSet<VesselId>) -> ChangeSet {
        let some: BTreeSet<GroupId> = only.iter().filter_map(|v| self.group_of(*v)).collect();
        let out = self.advance_groups(world, bodies, &some, ut);
        world.ut = ut;
        out
    }

    /// Bound the events one simulation may process in one advance.
    pub fn set_event_budget(&mut self, events: u64) {
        self.options.max_events = Some(events);
        for vs in self.groups.values_mut() {
            let o = Options { max_events: Some(events), ..*vs.sim.options() };
            vs.sim.set_options(o);
        }
    }

    /// Rebuild `vessel`'s problem at the next [`Self::sync`], as for a
    /// change of structure: its staging order changed, which decides
    /// reach and drain order (solver-spec §3.5).
    pub fn restructure(&mut self, vessel: VesselId) {
        if let Some(vs) = self.sim_of_mut(vessel) {
            vs.revision = None;
        }
    }

    /// The UT the simulation of `vessel`'s group has reached.
    pub fn time_of(&self, vessel: VesselId) -> Option<f64> {
        self.sim_of(vessel).map(|s| s.sim.time())
    }

    /// Advance the groups in `ids` to `ut`: fork, join, merge.
    fn advance_groups(&mut self, world: &mut World, bodies: &Ephemeris, ids: &BTreeSet<GroupId>, ut: f64) -> ChangeSet {
        let mut out = ChangeSet::new();
        if ids.is_empty() {
            return out;
        }
        // Fork. One task per group, in group-id order, each with exclusive
        // use of its simulation and of its vessel in the world. A group
        // whose vessel is gone is left for the next `sync` to drop.
        struct Task<'a> {
            id: GroupId,
            group: &'a mut GroupSim,
            vessel: &'a mut Vessel,
            /// The group's own trace records, while tracing.
            trace: Option<Vec<TraceRecord>>,
        }
        let tracing = self.traced.is_some();
        let mut vessels: BTreeMap<VesselId, &mut Vessel> = if ids.len() == 1 {
            let only = ids.iter().next().and_then(|id| self.groups.get(id)).map(|g| g.vessel);
            only.and_then(|v| world.vessels.get_mut(&v)).map(|v| (v.id, v)).into_iter().collect()
        } else {
            let wanted: BTreeSet<VesselId> = ids.iter().filter_map(|id| self.groups.get(id)).map(|g| g.vessel).collect();
            world.vessels.iter_mut().filter(|(id, _)| wanted.contains(id)).map(|(id, v)| (*id, v)).collect()
        };
        let mut tasks: Vec<Task> = self
            .groups
            .iter_mut()
            .filter(|(id, _)| ids.contains(id))
            .filter_map(|(id, group)| vessels.remove(&group.vessel).map(|vessel| Task { id: *id, group, vessel, trace: tracing.then(Vec::new) }))
            .collect();
        // Groups with events to process go to the workers, if there are at
        // least two and enough work between them to be worth the hand-over;
        // the rest only have their clocks moved, here. Which thread runs a
        // task makes no difference to what it computes.
        let roster = &world.roster;
        let run = |t: &mut Task| t.group.advance(t.vessel, roster, bodies, ut, t.trace.as_mut());
        let loads: Vec<f64> = if self.pool.fans_out(tasks.len()) {
            tasks.iter().map(|t| t.group.load_before(ut)).collect()
        } else {
            Vec::new()
        };
        let busy = loads.iter().filter(|l| **l > 0.0).count();
        let outcomes: Vec<Outcome> = if busy >= 2 && loads.iter().sum::<f64>() >= FAN_OUT_LOAD {
            self.fan_outs += 1;
            let mut outcomes: Vec<Option<Outcome>> = Vec::with_capacity(tasks.len());
            let mut handed: Vec<&mut Task> = Vec::with_capacity(busy);
            for (task, load) in tasks.iter_mut().zip(&loads) {
                if *load > 0.0 {
                    outcomes.push(None);
                    handed.push(task);
                } else {
                    outcomes.push(Some(run(task)));
                }
            }
            let mut worked = self.pool.map(&mut handed, |t| run(t)).into_iter();
            outcomes.into_iter().filter_map(|o| o.or_else(|| worked.next())).collect()
        } else {
            tasks.iter_mut().map(run).collect()
        };
        // Each group's trace, in group-id order (the order of the tasks),
        // as the outcomes are merged: the same on any number of workers.
        // Each record names the group it was made in.
        let traced: Vec<Vec<TraceRecord>> = tasks
            .iter_mut()
            .filter_map(|t| {
                let id = t.id;
                t.trace.take().map(|mut records| {
                    for r in &mut records {
                        r.group = Some(id.0);
                    }
                    records
                })
            })
            .collect();
        drop(tasks);
        if let Some(all) = self.traced.as_mut() {
            all.extend(traced.into_iter().flatten());
        }
        // Merge, in group-id order (the order of the tasks).
        for Outcome { vessel, mut changes, failure, out_of_budget } in outcomes {
            if let Some((time, events)) = out_of_budget {
                log::debug!(target: "resources", "vessel {vessel}: {events} resource events in one advance; simulated to UT {time} of {ut}");
            }
            if let (Some((at, error)), Some(v)) = (failure, world.vessels.get_mut(&vessel)) {
                self.fail(v, at, &error, &mut changes);
            }
            if !changes.is_empty() {
                out.insert(vessel, changes);
            }
        }
        out
    }

    /// Make the next solve on `vessel` fail, to exercise the failure path.
    #[doc(hidden)]
    pub fn fail_next_solve(&mut self, vessel: VesselId) {
        if let Some(vs) = self.sim_of_mut(vessel) {
            vs.sim.fail_next_solve();
        }
    }
}

#[cfg(test)]
impl Sims {
    /// Switch cycle skipping on or off for the simulations that exist now.
    pub(crate) fn set_cycle_skipping(&mut self, on: bool) {
        for vs in self.groups.values_mut() {
            let o = Options { cycle_skipping: on, ..*vs.sim.options() };
            vs.sim.set_options(o);
        }
    }

    /// With the oracle as fallback a failure of the fast solver alone is
    /// not a failure of the simulation. This switches the fallback off.
    pub(crate) fn strict() -> Sims {
        let solver = nova_solver::fast::Options { fallback: false, ..Default::default() };
        Sims { options: Options { solver, ..options() }, ..Sims::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Kinematics, Situation};
    use nova_sim::OrbitalElements;

    const KERBIN: u32 = 1;
    const KERBIN_MU: f64 = 3.5316e12;
    const KERBIN_RADIUS: f64 = 600_000.0;

    fn bodies() -> Ephemeris {
        Ephemeris::new(nova_sim::fixtures::kerbol_bodies())
    }

    fn kin() -> Kinematics {
        Kinematics {
            body: KERBIN,
            position: [700_000.0, 0.0, 0.0],
            velocity: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            angular_velocity: [0.0; 3],
            situation: Situation::Prelaunch,
        }
    }

    /// A world with one craft launched at UT 0, not yet simulated.
    fn launched(craft: &str) -> (World, VesselId) {
        let mut w = World::new("t");
        let id = w.launch(craft, kin()).unwrap();
        (w, id)
    }

    /// The same, with its simulation started.
    fn running(craft: &str) -> (World, Sims, VesselId) {
        let (mut w, id) = launched(craft);
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        (w, sims, id)
    }

    /// What the cryocooler of the fixture's 2000 L hydrogen tank draws at
    /// full (broad-area cooling; about 4 W): the leak plain insulation
    /// lets in, the nine hundredths of it this tier's cooler removes, over
    /// a fifth of the Carnot coefficient between 20.3 K and 280 K.
    fn cooler_watts() -> f64 {
        let leak = 2000.0 * 5.0e-6 * 0.07 * 1000.0;
        let cop = 0.20 * 20.3 / (280.0 - 20.3);
        leak * (0.10 - 0.01) / cop
    }

    fn part<'a>(w: &'a World, v: VesselId, name: &str) -> &'a crate::world::Part {
        w.vessels[&v].parts.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no {name}"))
    }

    fn part_mut<'a>(w: &'a mut World, v: VesselId, name: &str) -> &'a mut crate::world::Part {
        w.vessels.get_mut(&v).unwrap().parts.iter_mut().find(|p| p.name == name).unwrap()
    }

    fn total(w: &World, v: VesselId, resource: &str, ut: f64) -> f64 {
        w.vessels[&v]
            .parts
            .iter()
            .flat_map(|p| &p.tanks)
            .filter(|t| t.resource == resource)
            .map(|t| t.level.at(ut, t.capacity))
            .sum()
    }

    fn ignite(w: &mut World, v: VesselId, name: &str, throttle: f64) {
        part_mut(w, v, name).ignited = true;
        let vessel = w.vessels.get_mut(&v).unwrap();
        vessel.throttle = throttle;
        vessel.dirty = true;
    }

    fn flows(name: &str) -> Vec<(&'static str, f64)> {
        catalog::part_def(name).unwrap().engine.as_ref().unwrap().max_volume_flows()
    }

    fn low_orbit() -> Orbit {
        Orbit { body: KERBIN, elements: OrbitalElements::circular(700_000.0) }
    }

    fn put_on_rails(w: &mut World, v: VesselId) {
        let vessel = w.vessels.get_mut(&v).unwrap();
        vessel.orbit = Some(low_orbit());
        vessel.dirty = true;
    }

    /// A world of `n` vessels of mixed crafts, each on rails in its own
    /// orbit, simulated from UT 0.
    fn fleet(n: usize, mut sims: Sims) -> (World, Sims, Vec<VesselId>) {
        let mut w = World::new("fleet");
        let crafts = ["power-sat", "probe", "power-sat", "two-stage", "power-sat", "hot-sat"];
        let mut ids = Vec::new();
        for i in 0..n {
            let id = w.launch(crafts[i % crafts.len()], kin()).unwrap();
            let vessel = w.vessels.get_mut(&id).unwrap();
            let mut elements = OrbitalElements::circular(680_000.0 + 9_000.0 * (i % 37) as f64);
            elements.inclination = 0.04 * (i % 11) as f64;
            elements.lan = 0.3 * (i % 17) as f64;
            elements.mean_anomaly_at_epoch = 0.5 * i as f64;
            vessel.orbit = Some(Orbit { body: KERBIN, elements });
            for p in vessel.parts.iter_mut().filter(|p| p.name == "evaporator") {
                p.evaporator_on = true;
            }
            vessel.dirty = true;
            ids.push(id);
        }
        sims.sync(&mut w, &bodies());
        (w, sims, ids)
    }

    #[test]
    fn every_simulated_vessel_is_in_exactly_one_group_and_a_group_is_one_vessel() {
        // Strict: without the oracle to fall back on, a failed solve is a
        // failed simulation.
        let (mut w, mut sims, ids) = fleet(7, Sims::strict());
        let groups = sims.groups();
        assert_eq!(groups.len(), ids.len());
        let mut seen = BTreeSet::new();
        for g in &groups {
            let members = sims.members(*g);
            assert_eq!(members.len(), 1, "no links yet: {g:?}");
            for m in members {
                assert_eq!(sims.group_of(m), Some(*g));
                assert!(seen.insert(m), "vessel {m} is in two groups");
            }
        }
        assert_eq!(seen, ids.iter().copied().collect());
        // A vessel that is gone takes its group with it; the rest keep theirs.
        let gone = ids[0];
        let kept: Vec<Option<GroupId>> = ids.iter().filter(|v| **v != gone).map(|v| sims.group_of(*v)).collect();
        w.vessels.remove(&gone);
        sims.sync(&mut w, &bodies());
        assert_eq!(sims.group_of(gone), None);
        assert_eq!(sims.groups().len(), ids.len() - 1);
        assert_eq!(ids.iter().filter(|v| **v != gone).map(|v| sims.group_of(*v)).collect::<Vec<_>>(), kept);
        // A group whose simulation failed is no group, until its vessel is
        // simulated again.
        let failing = ids[3];
        let group = sims.group_of(failing).unwrap();
        ignite(&mut w, failing, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        sims.fail_next_solve(failing);
        ignite(&mut w, failing, "boosterEngine", 0.5);
        sims.sync(&mut w, &bodies());
        assert!(w.vessels[&failing].fault.is_some());
        assert_eq!(sims.group_of(failing), None);
        assert!(!sims.groups().contains(&group));
        assert_eq!(sims.groups().len(), ids.len() - 2);
        sims.clear();
        assert!(sims.groups().is_empty());
        assert!(ids.iter().all(|v| sims.group_of(*v).is_none()));
    }

    #[test]
    fn advancing_some_vessels_advances_their_groups_whole_and_leaves_the_other_clocks_alone() {
        let (mut w, mut sims, ids) = fleet(6, Sims::new());
        let some: BTreeSet<VesselId> = [ids[1], ids[4]].into_iter().collect();
        sims.advance_some(&mut w, &bodies(), 5_000.0, &some);
        assert_eq!(w.ut, 5_000.0);
        for id in &ids {
            let group = sims.group_of(*id).unwrap();
            let expected = if some.contains(id) { 5_000.0 } else { 0.0 };
            for member in sims.members(group) {
                assert_eq!(sims.time_of(member), Some(expected), "vessel {member} of {group:?}");
            }
        }
        assert_eq!(sims.simulated_through(), Some(0.0));
        // Everything catches up, each group in one span.
        sims.advance(&mut w, &bodies(), 5_000.0);
        assert_eq!(sims.simulated_through(), Some(5_000.0));
    }

    // ---- Threads: the same result on any number of workers ------------------

    /// Everything a run leaves that anyone could observe, as exact text and
    /// bytes: after every step the change set, the encoded world (the save)
    /// and the world in full (floats print exactly), each group's clock, and
    /// the simulations' counters.
    #[derive(PartialEq)]
    struct Trace(Vec<(String, ChangeSet, Vec<u8>, String, Vec<(GroupId, u64)>, (u64, u64, u64))>);

    impl Trace {
        fn note(&mut self, label: &str, changes: ChangeSet, w: &World, sims: &Sims) {
            let clocks = sims.groups().into_iter().map(|g| (g, sims.groups[&g].sim.time().to_bits())).collect();
            self.0.push((label.to_string(), changes, crate::save::encode(w), format!("{w:?}"), clocks, sims.stats()));
        }

        /// The first step at which two traces differ, for the message.
        fn first_difference(&self, other: &Trace) -> Option<String> {
            if self.0.len() != other.0.len() {
                return Some(format!("{} steps against {}", self.0.len(), other.0.len()));
            }
            self.0.iter().zip(&other.0).find(|(a, b)| a != b).map(|(a, b)| {
                let what = if a.1 != b.1 {
                    "change sets"
                } else if a.2 != b.2 {
                    "saves"
                } else if a.3 != b.3 {
                    "worlds"
                } else if a.4 != b.4 {
                    "clocks"
                } else {
                    "counters"
                };
                format!("step {:?}: {what} differ", a.0)
            })
        }
    }

    /// A fleet of `n` put through everything the server does to its
    /// simulations, on `workers` threads:
    /// frames at ordinary rates; a player's change; spans long enough to
    /// skip cycles and to cross sunlight windows; some groups kept at the
    /// clock while the rest lag, then a change on a lagging vessel and a
    /// catch-up of everything (as before a save); an event budget too small
    /// for the span (backpressure) and the catch-up after it; failed solves.
    fn drive(n: usize, workers: usize, days: f64) -> (Trace, u64) {
        let (mut w, mut sims, ids) = fleet(n, Sims { pool: Pool::new(workers), ..Sims::strict() });
        let bodies = bodies();
        let mut trace = Trace(Vec::new());
        trace.note("start", ChangeSet::new(), &w, &sims);
        let mut ut = 0.0;
        // Frames.
        for _ in 0..30 {
            ut += 40.0;
            let c = sims.advance(&mut w, &bodies, ut);
            trace.note("frame", c, &w, &sims);
        }
        // The player lights the engines of the rockets among them.
        for id in &ids {
            if w.vessels[id].parts.iter().any(|p| p.name == "boosterEngine") {
                ignite(&mut w, *id, "boosterEngine", 0.3 + 0.05 * (*id % 7) as f64);
            }
        }
        let c = sims.sync(&mut w, &bodies);
        trace.note("ignite", c, &w, &sims);
        // Long spans: whole cycles skipped, sunlight windows crossed.
        for _ in 0..4 {
            ut += days * 21_600.0 / 8.0;
            let c = sims.advance(&mut w, &bodies, ut);
            trace.note("span", c, &w, &sims);
        }
        for coolant in w.vessels.values().filter_map(|v| v.coolant) {
            assert!(coolant.litres < 95.0, "its evaporator was meant to spend it in steps: {} L", coolant.litres);
        }
        // Every third vessel is watched; the rest lag.
        let watched: BTreeSet<VesselId> = ids.iter().copied().step_by(3).collect();
        for _ in 0..3 {
            ut += days * 21_600.0 / 12.0;
            let c = sims.advance_some(&mut w, &bodies, ut, &watched);
            trace.note("watched", c, &w, &sims);
        }
        // A change to vessels that are behind brings them to the clock first.
        for id in ids.iter().skip(1).step_by(4) {
            w.vessels.get_mut(id).unwrap().dirty = true;
        }
        let c = sims.sync(&mut w, &bodies);
        trace.note("change behind", c, &w, &sims);
        // A catch-up of everything, as before a save.
        let c = sims.advance(&mut w, &bodies, ut);
        trace.note("catch up", c, &w, &sims);
        assert_eq!(sims.simulated_through(), Some(ut));
        // Too few events allowed for the span: groups fall behind, each as
        // far as its own budget takes it.
        sims.set_event_budget(3);
        for _ in 0..3 {
            ut += 40_000.0;
            let c = sims.advance(&mut w, &bodies, ut);
            trace.note("out of budget", c, &w, &sims);
        }
        assert!(sims.simulated_through().unwrap() < ut, "the budget was meant to be too small");
        sims.set_event_budget(MAX_EVENTS);
        let c = sims.advance(&mut w, &bodies, ut);
        trace.note("budget restored", c, &w, &sims);
        // Solves fail on some groups while the others carry on.
        for id in ids.iter().skip(2).step_by(5) {
            sims.fail_next_solve(*id);
        }
        ut += 30_000.0;
        let c = sims.advance(&mut w, &bodies, ut);
        trace.note("failures", c, &w, &sims);
        assert!(n < 3 || w.vessels.values().any(|v| v.fault.is_some()), "a solve was meant to fail");
        ut += 30_000.0;
        let c = sims.advance(&mut w, &bodies, ut);
        trace.note("after failures", c, &w, &sims);
        assert!(sims.stats().1 > 0, "cycles were meant to be skipped");
        (trace, sims.fan_outs())
    }

    fn assert_same(a: &Trace, b: &Trace, what: &str) {
        if let Some(d) = a.first_difference(b) {
            panic!("{what}: {d}");
        }
    }

    #[test]
    fn any_number_of_workers_leaves_the_same_stores_changes_and_clocks_as_one_thread_bit_for_bit() {
        let (serial, fan_outs) = drive(23, 1, 40.0);
        assert_eq!(fan_outs, 0, "one worker is the calling thread");
        for workers in [2, 5, 0] {
            let (parallel, fan_outs) = drive(23, workers, 40.0);
            assert!(fan_outs > 10, "{workers} workers: the groups were meant to be fanned out ({fan_outs})");
            assert_same(&serial, &parallel, &format!("1 worker against {workers}"));
        }
    }

    #[test]
    fn a_run_on_many_workers_is_the_same_every_time() {
        let (first, _) = drive(17, 6, 25.0);
        for again in 0..3 {
            let (next, _) = drive(17, 6, 25.0);
            assert_same(&first, &next, &format!("run {again}"));
        }
    }

    #[test]
    fn many_more_groups_than_workers_are_all_advanced_and_match_one_thread() {
        let n = 300;
        let (serial, _) = drive(n, 1, 6.0);
        let (few, fan_outs) = drive(n, 3, 6.0);
        assert!(fan_outs > 10);
        assert_same(&serial, &few, "1 worker against 3");
        let (many, _) = drive(n, 0, 6.0);
        assert_same(&serial, &many, "1 worker against one per core");
        // Nothing was left out: every group reached the clock at the
        // catch-up, on any number of workers (asserted in `drive`), and the
        // traces hold every group's clock at every step.
        assert_eq!(serial.0.last().unwrap().4.len() + serial.0.last().unwrap().3.matches("fault: Some").count(), n);
    }

    #[test]
    fn a_frame_in_which_fewer_than_two_groups_have_events_stays_on_the_calling_thread() {
        // Probes that KSP's physics holds run their batteries down and then
        // have no events at all (their sunlight is looked at by the core,
        // every frame); one power satellite on rails has its day and night.
        let mut w = World::new("quiet");
        let mut sims = Sims::with_workers(8);
        for i in 0..40 {
            let id = w.launch(if i == 7 { "power-sat" } else { "probe" }, kin()).unwrap();
            if i == 7 {
                put_on_rails(&mut w, id);
            }
        }
        sims.sync(&mut w, &bodies());
        let mut ut = 5_000.0;
        sims.advance(&mut w, &bodies(), ut);
        assert_eq!(sims.fan_outs(), 1, "the probes' batteries all ran down in that span: work for the pool");
        let before = sims.stats().0;
        for _ in 0..200 {
            ut += 500.0;
            sims.advance(&mut w, &bodies(), ut);
        }
        assert!(sims.stats().0 > before + 50, "the satellite had its events: {:?}", sims.stats());
        assert_eq!(sims.fan_outs(), 1, "one busy group is not handed out");
        assert_eq!(sims.simulated_through(), Some(ut));
    }

    #[test]
    fn a_change_to_a_vessel_that_is_behind_reports_what_catching_up_changed_as_well() {
        let (mut w, mut sims, v) = running("power-sat");
        put_on_rails(&mut w, v);
        sims.sync(&mut w, &bodies());
        // The clock moves on without this vessel, through a night.
        let nobody = BTreeSet::new();
        sims.advance_some(&mut w, &bodies(), 4_000.0, &nobody);
        assert_eq!(sims.time_of(v), Some(0.0));
        // What catching up alone reports.
        let caught_up = {
            let (mut w, mut sims, v2) = running("power-sat");
            put_on_rails(&mut w, v2);
            sims.sync(&mut w, &bodies());
            sims.advance(&mut w, &bodies(), 4_000.0).remove(&v2).unwrap_or_default()
        };
        assert!(!caught_up.power.is_empty(), "day and night changed the power parts");
        // The player changes the tank's cooling: the simulation is brought
        // to the clock, then changed.
        let tank = part_mut(&mut w, v, "cryoTank");
        tank.tanks[0].cooling_stage = 1;
        let tank = tank.id;
        w.vessels.get_mut(&v).unwrap().dirty = true;
        let changes = sims.sync(&mut w, &bodies());
        assert_eq!(sims.time_of(v), Some(4_000.0));
        assert!(changes[&v].tanks.contains(&tank));
        assert!(caught_up.power.is_subset(&changes[&v].power), "{:?} of {:?}", changes[&v].power, caught_up.power);
        assert!(caught_up.tanks.is_subset(&changes[&v].tanks));
        assert!(caught_up.output.is_subset(&changes[&v].output));
    }

    #[test]
    fn at_rest_only_boil_off_moves_and_the_generator_covers_the_avionics() {
        let (w, _sims, v) = running("two-stage");
        for p in &w.vessels[&v].parts {
            assert_eq!(p.thrust_fraction, 0.0);
            if let Some(b) = &p.battery {
                assert_eq!(b.level.rate, 0.0, "a full battery with surplus generation holds");
                assert!(!b.low);
            }
            for t in &p.tanks {
                if t.resource == "Liquid Hydrogen" {
                    // Broad-area cooling, its cooler running: a hundredth
                    // of what plain insulation would lose.
                    assert!((t.level.rate + 2000.0 * 5.0e-6 * 0.01).abs() < 1e-12, "{}", t.level.rate);
                    assert!((t.boiloff_rate + t.level.rate).abs() < 1e-15);
                    assert_eq!(t.cooler_stages.iter().map(|c| c.activity).collect::<Vec<_>>(), vec![1.0]);
                } else {
                    assert_eq!(t.level.rate, 0.0, "{}", t.resource);
                }
            }
        }
        // The RTG is curtailed to what the avionics and the cooler take:
        // 30 W and about 4 W of its 40 W.
        assert_eq!(part(&w, v, "probeCore").devices.load, 1.0);
        assert!((part(&w, v, "rtg").devices.generator - (30.0 + cooler_watts()) / 40.0).abs() < 1e-9);
    }

    #[test]
    fn a_burning_engine_drains_only_its_own_stage_at_its_mass_flow() {
        let (mut w, mut sims, v) = running("two-stage");
        ignite(&mut w, v, "boosterEngine", 1.0);
        let changes = sims.sync(&mut w, &bodies());
        let engine = part(&w, v, "boosterEngine");
        assert_eq!(engine.thrust_fraction, 1.0);
        let def = engine.def().unwrap().engine.as_ref().unwrap();

        // Propellant mass leaves the booster tank at exactly thrust / (Isp g0).
        let tank = part(&w, v, "boosterTank");
        assert!((tank.mass(0.0, 0.0).rate + def.max_mass_flow()).abs() < 1e-9);
        // The upper stage shares "Liquid Oxygen" by name but not by reach.
        assert_eq!(part(&w, v, "cryoTank").tanks[1].level.rate, 0.0);
        // Exactly the tank and the engine are reported changed.
        let c = &changes[&v];
        assert_eq!(c.tanks, BTreeSet::from([tank.id]));
        assert_eq!(c.output, BTreeSet::from([tank.id, engine.id]));
        assert!(c.power.is_empty() && !c.summary);
    }

    #[test]
    fn burn_out_is_an_exact_event_and_consumption_matches_the_integrated_flow() {
        let (mut w, v) = launched("two-stage");
        let mut sims = Sims::new();
        w.ut = 100.0;
        sims.sync(&mut w, &bodies());
        ignite(&mut w, v, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        let rp1_flow = flows("boosterEngine").iter().find(|(n, _)| *n == "RP-1").unwrap().1;
        let burn_out = 100.0 + 1350.0 / rp1_flow;
        assert!((sims.next_event(v).unwrap() - burn_out).abs() < 1e-9);

        // Step in awkward increments; at every step the level is what a
        // constant flow from ignition would have left, and nothing is
        // reported changed except at the event.
        let mut ut: f64 = 100.0;
        let mut flamed_out_at = None;
        while ut < burn_out + 5.0 {
            ut += 0.37;
            let changes = sims.advance(&mut w, &bodies(), ut);
            let expect = (1350.0 - rp1_flow * (ut - 100.0)).max(0.0);
            assert!((total(&w, v, "RP-1", ut) - expect).abs() < 1e-6, "ut {ut}");
            if !changes.is_empty() {
                assert!(flamed_out_at.is_none(), "one event, reported once");
                flamed_out_at = Some(ut);
            }
        }
        assert!(flamed_out_at.is_some_and(|t| t >= burn_out && t < burn_out + 0.37));
        for t in &part(&w, v, "boosterTank").tanks {
            assert_eq!(t.level.value, 0.0, "{} is exactly empty", t.resource);
            assert_eq!(t.level.rate, 0.0);
            assert!((t.level.ut - burn_out).abs() < 1e-9, "anchored at the event, not at a step");
        }
        assert_eq!(part(&w, v, "boosterEngine").thrust_fraction, 0.0);
        assert_eq!(sims.next_event(v).map(|t| t > ut), Some(true), "only boil-off is left");
    }

    #[test]
    fn a_battery_runs_down_through_its_alarm_to_exactly_empty_and_charges_to_exactly_full() {
        // No generator: 18 kJ at 30 W lasts 600 s; the alarm is at 10%.
        let (mut w, mut sims, v) = running("probe");
        assert!((w.vessels[&v].parts[0].battery.as_ref().unwrap().level.rate + 30.0).abs() < 1e-9);
        // POW-8: the gauge turns to a caution at 30 % (t=420) and to an
        // alert at 10 % (t=540), with the alarm (POW-7).
        assert!(sims.advance(&mut w, &bodies(), 419.0).is_empty());
        let changes = sims.advance(&mut w, &bodies(), 421.0);
        assert_eq!(changes[&v].power.len(), 1);
        let b = w.vessels[&v].parts[0].battery.clone().unwrap();
        assert_eq!((b.gauge, w.vessels[&v].bus_gauge, b.low), (crate::world::Gauge::Caution, crate::world::Gauge::Caution, false));
        assert_eq!((b.level.ut, b.level.value), (420.0, 0.3 * 18_000.0));
        assert!(sims.advance(&mut w, &bodies(), 539.0).is_empty());
        let changes = sims.advance(&mut w, &bodies(), 541.0);
        assert_eq!(w.vessels[&v].parts[0].battery.as_ref().unwrap().gauge, crate::world::Gauge::Alert);
        assert_eq!(w.vessels[&v].bus_gauge, crate::world::Gauge::Alert);
        let b = w.vessels[&v].parts[0].battery.clone().unwrap();
        assert!(b.low, "the alarm is raised");
        assert_eq!((b.level.ut, b.level.value), (540.0, 1800.0), "at exactly the threshold, at the instant it was crossed");
        assert_eq!(changes[&v].power.len(), 1);
        assert!(changes[&v].tanks.is_empty() && changes[&v].output.is_empty());
        sims.advance(&mut w, &bodies(), 1000.0);
        let core = &w.vessels[&v].parts[0];
        let b = core.battery.as_ref().unwrap();
        assert_eq!((b.level.value, b.level.rate, b.low), (0.0, 0.0, true));
        assert!((b.level.ut - 600.0).abs() < 1e-9);
        assert_eq!(core.devices.load, 0.0, "the avionics are starved");

        // With a generator and a half-empty battery: the 40 W less the
        // avionics' 30 W and the cryocooler's 4 W, until full.
        let (mut w, v) = launched("two-stage");
        w.vessels.get_mut(&v).unwrap().parts[0].battery.as_mut().unwrap().level = Level::constant(0.0, 9_000.0);
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        let surplus = 10.0 - cooler_watts();
        assert!((w.vessels[&v].parts[0].battery.as_ref().unwrap().level.rate - surplus).abs() < 1e-9);
        sims.advance(&mut w, &bodies(), 2000.0);
        let b = w.vessels[&v].parts[0].battery.as_ref().unwrap();
        assert_eq!((b.level.value, b.level.rate), (18_000.0, 0.0));
        assert!((b.level.ut - 9_000.0 / surplus).abs() < 1e-6);
    }

    /// The boil-off of the fixture's hydrogen tank (2000 L, broad-area
    /// cooling) at a share of what plain insulation would lose.
    fn lh2_boiloff(share: f64) -> f64 {
        2000.0 * 5.0e-6 * share
    }

    #[test]
    fn a_cooler_takes_boil_off_from_its_tiers_passive_share_to_its_active_share_for_its_power() {
        // Launched with the cooler at its highest stage: the active share.
        let (mut w, mut sims, v) = running("two-stage");
        sims.advance(&mut w, &bodies(), 50.0);
        let cryo = part(&w, v, "cryoTank").id;
        let lh2 = &part(&w, v, "cryoTank").tanks[0];
        assert_eq!((lh2.cooling_max_stage(), lh2.cooling_stage), (1, 1));
        assert!((lh2.boiloff_rate - lh2_boiloff(0.01)).abs() < 1e-15, "{}", lh2.boiloff_rate);
        assert!((lh2.cooler_power().0 - cooler_watts()).abs() < 1e-12 && lh2.cooler_power().1 == lh2.cooler_power().0);
        // Heat out is the power in and the heat lifted out of the tank.
        let lifted = 2000.0 * 5.0e-6 * 0.07 * 1000.0 * 0.09;
        assert!((lh2.cooler_heat() - (cooler_watts() + lifted)).abs() < 1e-12);

        // Switched off: the insulation alone, a tenth of plain insulation's
        // loss; no power; and the level does not jump.
        let before = total(&w, v, "Liquid Hydrogen", 50.0);
        part_mut(&mut w, v, "cryoTank").tanks[0].cooling_stage = 0;
        w.vessels.get_mut(&v).unwrap().dirty = true;
        let changes = sims.sync(&mut w, &bodies());
        assert_eq!(changes[&v].tanks, BTreeSet::from([cryo]));
        assert!(changes[&v].power.contains(&cryo), "what the part draws changed");
        assert!((total(&w, v, "Liquid Hydrogen", 50.0) - before).abs() < 1e-12);
        let lh2 = &part(&w, v, "cryoTank").tanks[0];
        assert!((lh2.boiloff_rate - lh2_boiloff(0.10)).abs() < 1e-15 && (lh2.level.rate + lh2.boiloff_rate).abs() < 1e-15);
        assert_eq!(lh2.cooler_power(), (0.0, 0.0));
        assert!((part(&w, v, "rtg").devices.generator - 0.75).abs() < 1e-9, "the generator is back to the avionics alone");
    }

    #[test]
    fn boil_off_at_every_tier_and_stage_is_the_old_designs_table() {
        // One 2000 L hydrogen tank under each tier, on a craft with power
        // to spare, with its cooler at each stage it has.
        let table: [(i32, &[f64]); 4] = [
            (catalog::TIER_MLI, &[1.00]),
            (catalog::TIER_HEAVY_MLI, &[0.10]),
            (catalog::TIER_BAC, &[0.10, 0.01]),
            (catalog::TIER_ZBO, &[0.10, 0.01, 0.00]),
        ];
        let leak = 2000.0 * 5.0e-6 * 0.07 * 1000.0;
        let cop = |carnot: f64| carnot * 20.3 / (280.0 - 20.3);
        // Power with every stage up to this one running: the first stage of
        // either cooled tier is the broad-area cooler; zero boil-off's
        // second removes everything the insulation lets in, at half the
        // efficiency.
        let power = |tier: i32, stage: usize| match (tier, stage) {
            (_, 0) => 0.0,
            (catalog::TIER_ZBO, 2) => leak * 0.10 / cop(0.10),
            _ => leak * 0.09 / cop(0.20),
        };
        for (tier, shares) in table {
            let craft = catalog::CraftDef {
                name: String::new(),
                title: "Tiers".to_string(),
                root_height: 0.0,
                parts: ["probeCore", "rtg", "cryoTank"]
                    .iter()
                    .enumerate()
                    .map(|(i, name)| catalog::CraftPart {
                        part: name.to_string(),
                        parent: i.checked_sub(1).map(|_| 0),
                        stage: None,
                        feeds: Vec::new(),
                        placement: Default::default(),
                        tanks: (*name == "cryoTank").then(|| vec![catalog::TankDef::full("Liquid Hydrogen".to_string(), 2000.0, tier)]),
                        antenna_relay: false, legs_extended: false,
                        shape: Default::default(),
                        seat_titles: Vec::new(), source: (0, 0),
                    })
                    .collect(),
            };
            let mut w = World::new("tiers");
            let v = w.launch_craft(catalog::Catalog::builtin(), &craft, kin()).unwrap();
            assert_eq!(part(&w, v, "cryoTank").tanks[0].cooling_stage as usize, shares.len() - 1, "launched with the cooler at its highest stage");
            for (stage, share) in shares.iter().enumerate().rev() {
                part_mut(&mut w, v, "cryoTank").tanks[0].cooling_stage = stage as u32;
                w.vessels.get_mut(&v).unwrap().dirty = true;
                let mut sims = Sims::new();
                sims.sync(&mut w, &bodies());
                let lh2 = &part(&w, v, "cryoTank").tanks[0];
                assert!((lh2.boiloff_rate - lh2_boiloff(*share)).abs() < 1e-15, "tier {tier} stage {stage}: {}", lh2.boiloff_rate);
                assert!((lh2.level.rate + lh2.boiloff_rate).abs() < 1e-15);
                assert!((lh2.cooler_power().0 - power(tier, stage)).abs() < 1e-12, "tier {tier} stage {stage}: {} W", lh2.cooler_power().0);
                // The bus balances: the generator makes what the avionics
                // and the cooler take.
                let made = part(&w, v, "rtg").devices.generator * 40.0;
                assert!((made - 30.0 - lh2.cooler_power().0).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn a_cooler_short_of_power_keeps_less_and_the_loss_goes_toward_the_passive_share() {
        // The generator is gone and the battery is flat: nothing powers
        // the cooler, and the tank loses what its insulation lets through.
        let (mut w, v) = launched("two-stage");
        let rtg = part(&w, v, "rtg").id;
        w.destroy_parts(v, &[rtg]).unwrap();
        part_mut(&mut w, v, "probeCore").battery.as_mut().unwrap().level = Level::constant(0.0, 0.0);
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        let lh2 = &part(&w, v, "cryoTank").tanks[0];
        assert_eq!(lh2.cooling_stage, 1, "it is still asked to run");
        assert_eq!(lh2.cooler_power().0, 0.0);
        assert!((lh2.boiloff_rate - lh2_boiloff(0.10)).abs() < 1e-15, "{}", lh2.boiloff_rate);

        // POW-18: coolers are served after the avionics. A generator that
        // makes the avionics' 30 W and half of what the cooler wants, and a
        // flat battery: the avionics have theirs, the cooler gets its half,
        // and the loss lies that far between the two shares (it is linear
        // in what the cooler gets).
        let (mut w, v) = launched("two-stage");
        part_mut(&mut w, v, "probeCore").battery.as_mut().unwrap().level = Level::constant(0.0, 0.0);
        let rtg = part_mut(&mut w, v, "rtg");
        let mut weaker = (**rtg.def.as_ref().unwrap()).clone();
        weaker.generator_watts = 30.0 + cooler_watts() / 2.0;
        rtg.def = Some(std::sync::Arc::new(weaker));
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        let served = 0.5;
        assert_eq!(part(&w, v, "probeCore").devices.load, 1.0);
        let lh2 = &part(&w, v, "cryoTank").tanks[0];
        assert!((lh2.cooler_stages[0].activity - served).abs() < 1e-9, "{}", lh2.cooler_stages[0].activity);
        assert!((lh2.cooler_power().0 - cooler_watts() * served).abs() < 1e-9 && (lh2.cooler_power().1 - cooler_watts()).abs() < 1e-12);
        let loss = lh2_boiloff(0.10) - (lh2_boiloff(0.10) - lh2_boiloff(0.01)) * served;
        assert!((lh2.boiloff_rate - loss).abs() < 1e-12, "{}", lh2.boiloff_rate);
        // Conservation: what the tank loses is what boils off, and nothing
        // is made by the cooler; over time the level falls by exactly that.
        let (mut w, mut sims, v) = running("two-stage");
        let start = total(&w, v, "Liquid Hydrogen", 0.0);
        sims.advance(&mut w, &bodies(), 10_000.0);
        let lost = start - total(&w, v, "Liquid Hydrogen", 10_000.0);
        assert!((lost - lh2_boiloff(0.01) * 10_000.0).abs() < 1e-9, "{lost}");
        assert_eq!(total(&w, v, "Liquid Oxygen", 10_000.0), total(&w, v, "Liquid Oxygen", 0.0));
    }

    #[test]
    fn pow_18_avionics_keep_their_power_before_a_cooler_keeps_its_cold() {
        // A flat battery and a generator that makes less than the two of
        // them ask: the avionics have theirs in full, whatever is short.
        for short in [0.25, 0.5, 0.9] {
            let (mut w, v) = short_of_power(1.0 - short);
            let mut sims = Sims::new();
            sims.sync(&mut w, &bodies());
            let avionics = part(&w, v, "probeCore").devices.load;
            assert_eq!(avionics, 1.0, "the avionics keep their power");
            let cooler = part(&w, v, "cryoTank").tanks[0].cooler_stages[0].activity;
            assert!((cooler - (1.0 - short)).abs() < 1e-9, "the cooler bears the whole shortage: {cooler}");
        }
    }

    /// `two-stage` with a flat battery and a generator that makes the
    /// avionics' 30 W and `share` of what the cooler asks.
    fn short_of_power(share: f64) -> (World, VesselId) {
        let (mut w, v) = launched("two-stage");
        part_mut(&mut w, v, "probeCore").battery.as_mut().unwrap().level = Level::constant(0.0, 0.0);
        let rtg = part_mut(&mut w, v, "rtg");
        let mut weaker = (**rtg.def.as_ref().unwrap()).clone();
        weaker.generator_watts = 30.0 + cooler_watts() * share;
        rtg.def = Some(std::sync::Arc::new(weaker));
        (w, v)
    }

    #[test]
    fn pow_18_the_cooler_of_an_empty_tank_takes_no_power_from_the_avionics() {
        // With no liquid the only thing left to boil off is what the cooler
        // returns; that must not lift the cooler into the avionics' class.
        let (mut w, v) = short_of_power(0.5);
        part_mut(&mut w, v, "cryoTank").tanks[0].level = Level::constant(0.0, 0.0);
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        assert_eq!(part(&w, v, "probeCore").devices.load, 1.0, "the avionics keep their power");
        let tank = &part(&w, v, "cryoTank").tanks[0];
        assert!(tank.cooler_stages[0].activity < 1.0, "the cooler bears the shortage: {}", tank.cooler_stages[0].activity);
        assert!(tank.boiloff_rate.abs() < 1e-12, "an empty tank loses nothing: {}", tank.boiloff_rate);
    }

    #[test]
    fn tank_14_an_engine_on_the_same_tank_does_not_change_what_boils_off() {
        // Whatever the cooler gets, the loss lies that far between the
        // tier's two shares, with the engine burning or not.
        for share in [0.0, 0.5, 1.0] {
            let (mut w, v) = short_of_power(share);
            let mut sims = Sims::new();
            sims.sync(&mut w, &bodies());
            let loss = lh2_boiloff(0.10) - (lh2_boiloff(0.10) - lh2_boiloff(0.01)) * share;
            let idle = part(&w, v, "cryoTank").tanks[0].clone();
            assert!((idle.boiloff_rate - loss).abs() < 1e-12, "{} against {loss}", idle.boiloff_rate);
            ignite(&mut w, v, "vacEngine", 1.0);
            sims.sync(&mut w, &bodies());
            assert_eq!(part(&w, v, "vacEngine").thrust_fraction, 1.0);
            let burning = part(&w, v, "cryoTank").tanks[0].clone();
            assert!(burning.level.rate < idle.level.rate, "the engine draws on this tank");
            assert!((burning.boiloff_rate - loss).abs() < 1e-12, "{} against {loss}", burning.boiloff_rate);
        }
    }

    #[test]
    fn throttle_scales_consumption_linearly() {
        let (mut w, mut sims, v) = running("two-stage");
        ignite(&mut w, v, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        let full = part(&w, v, "boosterTank").mass(0.0, 0.0).rate;
        ignite(&mut w, v, "boosterEngine", 0.25);
        sims.sync(&mut w, &bodies());
        let quarter = part(&w, v, "boosterTank").mass(0.0, 0.0).rate;
        assert!((quarter - 0.25 * full).abs() < 1e-9);
        assert_eq!(part(&w, v, "boosterEngine").thrust_fraction, 0.25);
    }

    // ---- Reach and drain rank from staging (decision D8) -------------------

    #[test]
    fn a_stage_is_what_one_staging_event_discards_and_ranks_follow_the_staging_order() {
        let (w, v) = launched("two-stage");
        let vessel = &w.vessels[&v];
        let stage = vessel.discard_stages();
        let of = |name: &str| stage[&part(&w, v, name).id];
        // Firing order: booster engine (2), decoupler (1), upper engine (0).
        assert_eq!(of("boosterTank"), 1);
        assert_eq!(of("boosterEngine"), 1);
        assert_eq!(of("decoupler"), 1);
        assert_eq!(of("cryoTank"), NEVER_DISCARDED);
        assert_eq!(of("vacEngine"), NEVER_DISCARDED);

        // Drain rank is the staging order, as `drain_rank_from_staging`
        // gives it: the decoupler's stage is the second of three events.
        let layout = Layout::build(vessel, &w.roster, &thermal::layout(vessel, 1.0), 0.0);
        for (i, key) in layout.stores.iter().enumerate() {
            let StoreKey::Tank(p, _) = key else { continue };
            let expect = if *p == part(&w, v, "boosterTank").id {
                drain_rank_from_staging(Some(1), 3)
            } else {
                drain_rank_from_staging(None, 3)
            };
            assert_eq!(layout.problem.stores[i].drain_rank, expect);
        }
        assert!(drain_rank_from_staging(Some(1), 3) > drain_rank_from_staging(None, 3));
    }

    #[test]
    fn stage_numbers_do_not_move_when_a_stage_fires_and_a_separation_leaves_two_whole_vessels() {
        let (mut w, v) = launched("two-stage");
        let before = w.vessels[&v].discard_stages();
        let decoupler = part(&w, v, "decoupler").id;
        {
            let vessel = w.vessels.get_mut(&v).unwrap();
            vessel.stages.remove(0); // booster ignition
            assert_eq!(vessel.discard_stages(), before);
            vessel.stages.remove(0); // the decoupler
        }
        // The server separates in the step in which the stage fires: there
        // is no vessel with a fired decoupler still in it. Each half is
        // then one stage of its own, with nothing left to discard.
        let new = w.separate(v, decoupler).unwrap();
        assert!(w.vessels[&v].discard_stages().values().all(|s| *s == NEVER_DISCARDED));
        assert!(w.vessels[&new].discard_stages().values().all(|s| *s == NEVER_DISCARDED));
        // So the booster engine cannot reach the upper stage's oxygen: it
        // is not in the same vessel.
        assert!(w.vessels[&new].parts.iter().all(|p| p.name != "cryoTank"));
    }

    /// Rates of the three kerolox tanks of `drop-tanks`: core, then the two
    /// drop tanks.
    fn rp1_rates(w: &World, v: VesselId) -> Vec<f64> {
        w.vessels[&v].parts.iter().filter(|p| p.name == "boosterTank").map(|p| p.tanks[0].level.rate).collect()
    }

    #[test]
    fn tanks_marked_as_feeding_a_stage_feed_it_and_drain_before_the_tanks_that_stay() {
        let (mut w, mut sims, v) = running("drop-tanks");
        let stage = w.vessels[&v].discard_stages();
        let tanks: Vec<PartId> = w.vessels[&v].parts.iter().filter(|p| p.name == "boosterTank").map(|p| p.id).collect();
        assert_eq!(tanks.iter().map(|t| stage[t]).collect::<Vec<_>>(), vec![NEVER_DISCARDED, 0, 0]);

        ignite(&mut w, v, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        assert_eq!(part(&w, v, "boosterEngine").thrust_fraction, 1.0);
        let rp1 = flows("boosterEngine")[0].1;
        // The drop tanks leave first, so they drain first, sharing the
        // engine's flow equally; the core tank is not touched.
        let rates = rp1_rates(&w, v);
        assert_eq!(rates[0], 0.0);
        assert!((rates[1] + rp1 / 2.0).abs() < 1e-9 && (rates[2] + rp1 / 2.0).abs() < 1e-9, "{rates:?}");

        // Both drop tanks run dry in the same instant; the core takes over
        // with no gap in thrust.
        let dry = 2.0 * 1350.0 / rp1;
        assert!((sims.next_event(v).unwrap() - dry).abs() < 1e-9);
        sims.advance(&mut w, &bodies(), dry + 1.0);
        let rates = rp1_rates(&w, v);
        assert!((rates[0] + rp1).abs() < 1e-9 && rates[1] == 0.0 && rates[2] == 0.0, "{rates:?}");
        assert_eq!(part(&w, v, "boosterEngine").thrust_fraction, 1.0);
        assert!((total(&w, v, "RP-1", dry + 1.0) - (1350.0 - rp1)).abs() < 1e-6);
    }

    #[test]
    fn without_a_mark_a_tank_feeds_only_its_own_stage() {
        let (mut w, v) = launched("drop-tanks");
        for p in &mut w.vessels.get_mut(&v).unwrap().parts {
            p.feeds.clear();
        }
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        ignite(&mut w, v, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        let rp1 = flows("boosterEngine")[0].1;
        let rates = rp1_rates(&w, v);
        assert!((rates[0] + rp1).abs() < 1e-9 && rates[1] == 0.0 && rates[2] == 0.0, "{rates:?}");
        // When the core runs dry the engine stops, with two full tanks
        // hanging beside it.
        sims.advance(&mut w, &bodies(), 1350.0 / rp1 + 1.0);
        assert_eq!(part(&w, v, "boosterEngine").thrust_fraction, 0.0);
        assert_eq!(total(&w, v, "RP-1", w.ut), 2.0 * 1350.0);
    }

    #[test]
    fn a_mark_is_one_way_and_names_a_stage_not_a_tank() {
        // Mark the core tank as feeding the drop tanks' stage instead: no
        // consumer there, so nothing changes for the engine, and the drop
        // tanks (unmarked now) cannot reach it.
        let (mut w, v) = launched("drop-tanks");
        for p in &mut w.vessels.get_mut(&v).unwrap().parts {
            p.feeds = if p.name == "boosterTank" && p.feeds.is_empty() { vec![0, 7] } else { vec![] };
        }
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        assert!(w.vessels[&v].fault.is_none(), "a mark naming a stage the vessel does not have is ignored");
        ignite(&mut w, v, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        let rates = rp1_rates(&w, v);
        assert!(rates[0] < 0.0 && rates[1] == 0.0 && rates[2] == 0.0, "{rates:?}");
    }

    // ---- Structure changes -------------------------------------------------

    #[test]
    fn a_structure_change_rebuilds_the_simulation_and_leaves_unaffected_stores_on_their_segments() {
        let (mut w, mut sims, v) = running("two-stage");
        ignite(&mut w, v, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 10.0);
        let before = w.vessels[&v].clone();
        let mass_before: f64 = w.vessels[&v].mass(10.0, 0.0);

        // The RTG is knocked off. Tanks and engine are unaffected: their
        // segments are the same to the bit and nothing is reported for them.
        let rtg = part(&w, v, "rtg").id;
        w.destroy_parts(v, &[rtg]).unwrap();
        let changes = sims.sync(&mut w, &bodies());
        let c = &changes[&v];
        assert!(c.tanks.is_empty() && c.output.is_empty(), "{c:?}");
        for p in &w.vessels[&v].parts {
            assert_eq!(p.tanks, before.part(p.id).unwrap().tanks);
        }
        assert_eq!(part(&w, v, "boosterEngine").thrust_fraction, 1.0);
        // The battery now carries the avionics.
        let core = part(&w, v, "probeCore");
        assert_eq!(c.power, BTreeSet::from([core.id]));
        let b = core.battery.as_ref().unwrap();
        assert_eq!((b.level.ut, b.level.value), (10.0, 18_000.0));
        assert!((b.level.rate + 30.0 + cooler_watts()).abs() < 1e-9, "the avionics and the cooler: {}", b.level.rate);
        assert!((w.vessels[&v].mass(10.0, 0.0) - (mass_before - 80.0)).abs() < 1e-9);

        // Staging: the booster leaves, still burning. Each half has its own
        // simulation; the booster's tank carries on along its segment.
        let decoupler = part(&w, v, "decoupler").id;
        let set = crate::world::subtree(&w.vessels[&v], decoupler);
        let tank_before = part(&w, v, "boosterTank").tanks.clone();
        let debris = w.split(v, &[(set, None)]).unwrap()[0];
        w.vessels.get_mut(&debris).unwrap().throttle = 1.0;
        let changes = sims.sync(&mut w, &bodies());
        assert!(!changes.contains_key(&v), "nothing on the upper stage changed: {changes:?}");
        assert_eq!(part(&w, debris, "boosterTank").tanks, tank_before);
        assert_eq!(part(&w, debris, "boosterEngine").thrust_fraction, 1.0);
        let rp1 = flows("boosterEngine")[0].1;
        sims.advance(&mut w, &bodies(), 20.0);
        assert!((total(&w, debris, "RP-1", 20.0) - (1350.0 - 20.0 * rp1)).abs() < 1e-9);
    }

    // ---- Sunlight, the fuel cell and long spans ----------------------------

    #[test]
    fn daylight_is_the_cylinder_shadow_of_the_body_being_orbited() {
        let d = daylight(&bodies(), &low_orbit(), 0.0).unwrap();
        let period = std::f64::consts::TAU * (700_000.0f64.powi(3) / KERBIN_MU).sqrt();
        // From one sunset to the next the Sun's direction has moved on with
        // Kerbin's year: the cycle is the orbit's period as the Sun sees it.
        let year = std::f64::consts::TAU * (13_599_840_256.0f64.powi(3) / 1.1723328e18).sqrt();
        let synodic = 1.0 / (1.0 / period - 1.0 / year);
        let night = synodic * (KERBIN_RADIUS / 700_000.0).asin() / std::f64::consts::PI;
        assert!((d.period - synodic).abs() < 1e-6, "{} against {synodic}", d.period);
        assert!(d.period > period + 0.3);
        assert!(d.from <= 0.0 && d.until > 0.0 && (d.until - d.from - year / 72.0).abs() < 1e-6);
        assert!(((d.sunrise - d.sunset) - night).abs() < 1e-3, "{d:?} against a night of {night}");
        // A year on the shadow has gone once round the orbit and is back.
        let later = daylight(&bodies(), &low_orbit(), year).unwrap();
        assert!(((later.sunrise - later.sunset) - night).abs() < 1e-3);
        let half = daylight(&bodies(), &low_orbit(), year / 2.0).unwrap();
        let phase = |d: &Daylight| (d.sunset / period).rem_euclid(1.0);
        assert!(((phase(&half) - phase(&d)).rem_euclid(1.0) - 0.5).abs() < 0.02, "half a year on, the night is on the other side of the orbit");
        assert!(d.lit(d.sunset - 1.0) && !d.lit(d.sunset + 1.0) && !d.lit(d.sunrise - 1.0) && d.lit(d.sunrise + 1.0));
        assert!(!d.lit(d.sunset + 1.0 + 4000.0 * d.period));

        // Too high for the shadow to matter is not the case anywhere on an
        // equatorial orbit; an escape trajectory, a sub-surface orbit, an
        // orbit about the star and an unknown body have no cycle.
        let with = |f: &dyn Fn(&mut Orbit)| {
            let mut o = low_orbit();
            f(&mut o);
            daylight(&bodies(), &o, 0.0)
        };
        assert!(with(&|o| o.elements.eccentricity = 1.5).is_none());
        assert!(with(&|o| o.elements.semi_major_axis = 500_000.0).is_none());
        assert!(with(&|o| o.body = 0).is_none());
        assert!(with(&|o| o.body = 99).is_none());
        assert!(with(&|o| o.elements.semi_major_axis = f64::NAN).is_none());
    }

    #[test]
    fn a_vessel_on_the_ground_has_a_day_as_long_as_the_sun_takes_to_come_round() {
        let b = bodies();
        let (mut w, v) = launched("power-sat");
        let vessel = w.vessels.get_mut(&v).unwrap();
        // On Kerbin's equator.
        vessel.kinematics = Kinematics { body: 1, position: [600_000.0, 0.0, 0.0], situation: crate::world::Situation::Landed, ..vessel.kinematics };
        vessel.set_surface(&b, 0.0).unwrap();
        let Sunlight::Cycle(d) = sunlight(&b, vessel, 0.0) else { panic!("a rotating body has days") };
        // Kerbin turns once in 21,549.425 s and goes round the Sun the same
        // way: the Sun comes round a little later each day.
        let year = std::f64::consts::TAU * (13_599_840_256.0f64.powi(3) / 1.1723328e18).sqrt();
        let solar_day = 1.0 / (1.0 / 21_549.425 - 1.0 / year);
        assert!((d.period - solar_day).abs() < 1e-3, "{} against {solar_day}", d.period);
        assert!(((d.sunrise - d.sunset) - solar_day / 2.0).abs() < 1.0, "half of it is night, on the equator: {d:?}");
        // And what the schedule says is what the geometry says, at any time
        // in its window.
        for k in 0..200 {
            let ut = d.from + (d.until - d.from) * k as f64 / 200.0 + 13.0;
            let mut at = vessel.clone();
            at.kinematics = at.rails_kinematics(&b, ut).unwrap();
            let near_edge = ((ut - d.sunset).rem_euclid(d.period)).min((ut - d.sunrise).rem_euclid(d.period)) < 30.0
                || (d.period - (ut - d.sunset).rem_euclid(d.period)) < 30.0
                || (d.period - (ut - d.sunrise).rem_euclid(d.period)) < 30.0;
            if !near_edge {
                assert_eq!(d.lit(ut), lit_at(&b, &at, ut), "at UT {ut}");
            }
        }
        // The simulation follows it: the panel is on by day and off by night.
        let mut sims = Sims::new();
        sims.sync(&mut w, &b);
        sims.advance(&mut w, &b, d.sunset + 100.0);
        assert!(!w.vessels[&v].sunlit);
        sims.advance(&mut w, &b, d.sunrise + 100.0);
        assert!(w.vessels[&v].sunlit);
    }

    #[test]
    fn a_vessel_under_physics_is_lit_by_where_it_was_last_reported() {
        let b = bodies();
        let (mut w, v) = launched("power-sat");
        let sun = trajectory::sun_direction(&b, 1, 0.0).unwrap();
        let vessel = w.vessels.get_mut(&v).unwrap();
        vessel.kinematics.situation = crate::world::Situation::Orbiting;
        let at = |k: f64| [sun[0] * k, sun[1] * k, sun[2] * k];
        vessel.kinematics.position = at(700_000.0);
        assert!(lit_at(&b, vessel, 0.0), "on the sunward side");
        vessel.kinematics.position = at(-700_000.0);
        assert!(!lit_at(&b, vessel, 0.0), "behind the body");
        vessel.kinematics.position = at(-7.0e9);
        assert!(!lit_at(&b, vessel, 0.0), "the shadow is a cylinder: it does not end");
        vessel.kinematics.position = [-sun[1] * 700_000.0, sun[0] * 700_000.0, 0.0];
        assert!(lit_at(&b, vessel, 0.0), "beside the body");
        // The simulation takes it when the vessel is marked.
        let mut sims = Sims::new();
        vessel.kinematics.position = at(-700_000.0);
        sims.sync(&mut w, &b);
        assert!(!w.vessels[&v].sunlit);
        let vessel = w.vessels.get_mut(&v).unwrap();
        vessel.kinematics.position = at(700_000.0);
        vessel.dirty = true;
        sims.sync(&mut w, &b);
        assert!(w.vessels[&v].sunlit);
    }

    /// `power-sat` in low orbit with its cryocooler on, and the shadow
    /// cycle of its third orbit (by when the battery has seen a whole day).
    fn satellite() -> (World, Sims, VesselId, Daylight) {
        let (mut w, v) = launched("power-sat");
        part_mut(&mut w, v, "cryoTank").tanks[0].cooling_stage = 1;
        put_on_rails(&mut w, v);
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        let d = daylight(&bodies(), &low_orbit(), 0.0).unwrap();
        let d = Daylight { sunset: d.sunset + 2.0 * d.period, sunrise: d.sunrise + 2.0 * d.period, ..d };
        (w, sims, v, d)
    }

    #[test]
    fn the_fuel_cell_carries_the_battery_through_the_night_on_its_controller() {
        let (mut w, mut sims, v, d) = satellite();
        let battery = |w: &World| part(w, v, "probeCore").battery.clone().unwrap();
        let cell = |w: &World| (part(w, v, "fuelCell").fuel_cell_running, part(w, v, "fuelCell").devices.fuel_cell);
        // What the vessel draws: the avionics' 30 W and the 4 W of the
        // hydrogen's cryocooler, which keeps boil-off to a hundredth.
        let load = 30.0 + cooler_watts();
        let boiloff = lh2_boiloff(0.01);
        // Late in the day: the battery is full and the panel is curtailed to
        // what they take.
        sims.advance(&mut w, &bodies(), d.sunset - 1.0);
        assert!(w.vessels[&v].sunlit);
        assert_eq!(battery(&w).level.value, 18_000.0);
        assert!((part(&w, v, "solarPanel").devices.solar - load / 60.0).abs() < 1e-9);
        assert_eq!(cell(&w), (false, 0.0));

        let (lh2_at_sunset, measured_at) = (total(&w, v, "Liquid Hydrogen", w.ut), w.ut);

        // Sunset: 30 W from the battery.
        sims.advance(&mut w, &bodies(), d.sunset + 1.0);
        assert!(!w.vessels[&v].sunlit);
        assert_eq!(part(&w, v, "solarPanel").devices.solar, 0.0);
        let b = battery(&w);
        assert!((b.level.ut - d.sunset).abs() < 1e-9 && (b.level.rate + load).abs() < 1e-9);

        // At 20% the controller starts the cell: 50 W against 30 W.
        let start = d.sunset + 0.8 * 18_000.0 / load;
        assert!(start < d.sunrise, "the night is long enough to need the cell");
        // First the gauge's caution at 30 % (POW-8), then the controller.
        let caution = d.sunset + 0.7 * 18_000.0 / load;
        assert!((sims.next_event(v).unwrap() - caution).abs() < 1e-6);
        sims.advance(&mut w, &bodies(), caution + 1.0);
        assert!((sims.next_event(v).unwrap() - start).abs() < 1e-6);
        sims.advance(&mut w, &bodies(), start + 1.0);
        let b = battery(&w);
        // The controller is on the batteries' total (POW-15), which is not
        // set at the crossing: it is there to the time resolution.
        assert!((b.level.value - 0.2 * 18_000.0).abs() < 1e-6, "at the threshold");
        assert!((b.level.rate - (50.0 - load)).abs() < 1e-9);
        assert_eq!(cell(&w), (true, 1.0));
        assert!(!b.low, "the alarm level is never reached");
        let lh2 = &part(&w, v, "cryoTank").tanks[0];
        assert!((lh2.level.rate + 1.25e-5 + boiloff).abs() < 1e-12, "the cell burns hydrogen");

        // Sunrise: panel and cell together until 80%, then the cell stops.
        sims.advance(&mut w, &bodies(), d.sunrise + 1.0);
        assert!((battery(&w).level.rate - (110.0 - load)).abs() < 1e-9);
        let at_sunrise = 3600.0 + (50.0 - load) * (d.sunrise - start);
        let stop = d.sunrise + (0.8 * 18_000.0 - at_sunrise) / (110.0 - load);
        sims.advance(&mut w, &bodies(), stop + 1.0);
        let b = battery(&w);
        assert!((b.level.value - 0.8 * 18_000.0).abs() < 1e-6);
        assert!((b.level.ut - stop).abs() < 1e-6 && (b.level.rate - (60.0 - load)).abs() < 1e-9);
        assert_eq!(cell(&w), (false, 0.0));
        assert!((part(&w, v, "cryoTank").tanks[0].level.rate + boiloff).abs() < 1e-15);
        // Hydrogen gone: the cell's rate for exactly the time it ran, and
        // the boil-off of the whole span.
        let gone = lh2_at_sunset - total(&w, v, "Liquid Hydrogen", w.ut);
        assert!((gone - 1.25e-5 * (stop - start) - boiloff * (w.ut - measured_at)).abs() < 1e-9);
    }

    #[test]
    fn a_long_span_is_skipped_in_whole_orbits_and_equals_event_by_event_simulation() {
        let (mut skipped, mut sims_a, v, d) = satellite();
        let (mut plain, mut sims_b, _, _) = satellite();
        sims_b.set_cycle_skipping(false);
        let end = 300.25 * d.period;
        sims_a.advance(&mut skipped, &bodies(), end);
        sims_b.advance(&mut plain, &bodies(), end);
        let (events_a, periods_a, _) = sims_a.stats();
        let (events_b, periods_b, _) = sims_b.stats();
        // Skipping starts again in each sunlight window (five in this span).
        assert!(periods_a > 270 && events_a < 150, "{events_a} events, {periods_a} orbits skipped");
        assert!(periods_b == 0 && events_b > 5 * 300, "{events_b} events");

        // Invariant 13: every store as event-by-event simulation leaves it,
        // to a millionth of its capacity, on the same rate.
        for (a, b) in skipped.vessels[&v].parts.iter().zip(&plain.vessels[&v].parts) {
            let stores_a = a.tanks.iter().map(|t| (t.level, t.capacity)).chain(a.battery.iter().map(|x| (x.level, x.capacity)));
            let stores_b = b.tanks.iter().map(|t| (t.level, t.capacity)).chain(b.battery.iter().map(|x| (x.level, x.capacity)));
            for ((la, cap), (lb, _)) in stores_a.zip(stores_b) {
                assert!((la.at(end, cap) - lb.at(end, cap)).abs() <= 1e-6 * cap, "{la:?} against {lb:?}");
                assert!((la.rate - lb.rate).abs() <= 1e-9, "{la:?} against {lb:?}");
                assert!(la.ut <= end && la.ut > end - d.period, "the mirror is anchored in the last orbit: {la:?}");
            }
            assert_eq!((a.devices, a.fuel_cell_running), (b.devices, b.fuel_cell_running));
        }
        assert_eq!(skipped.vessels[&v].sunlit, plain.vessels[&v].sunlit);
        // The cell ran every night: hydrogen fell by the same amount each orbit.
        let burned = 2000.0 - total(&skipped, v, "Liquid Hydrogen", end);
        assert!(burned > 300.0 * 1.25e-5 * 100.0, "{burned} L");
    }

    #[test]
    fn a_vessel_with_more_events_than_one_frame_allows_lags_and_catches_up_to_the_same_state() {
        let (mut reference, mut sims_ref, v, d) = satellite();
        sims_ref.set_cycle_skipping(false);
        let (mut w, v2) = launched("power-sat");
        assert_eq!(v, v2);
        part_mut(&mut w, v, "cryoTank").tanks[0].cooling_stage = 1;
        put_on_rails(&mut w, v);
        // Seven events a frame, and no skipping: forty orbits take many frames.
        let mut sims = Sims { options: Options { cycle_skipping: false, max_events: Some(7), ..options() }, ..Sims::new() };
        sims.sync(&mut w, &bodies());

        let end = 40.0 * d.period;
        sims_ref.advance(&mut reference, &bodies(), end);
        sims.advance(&mut w, &bodies(), end);
        assert_eq!(w.ut, end, "the world's clock is KSP's");
        let reached = sims.simulated_through().unwrap();
        assert!(reached < 3.0 * d.period, "the vessel is behind: {reached}");
        assert!(w.vessels[&v].fault.is_none(), "lagging is not a failure");
        // What is reported is true as far as it goes: segments anchored no
        // later than the UT reached.
        let b = part(&w, v, "probeCore").battery.as_ref().unwrap();
        assert!(b.level.ut <= reached);

        let mut frames = 1;
        while sims.simulated_through().unwrap() < end {
            sims.advance(&mut w, &bodies(), end);
            frames += 1;
            assert!(frames < 1000);
        }
        assert!(frames > 20, "{frames}");
        assert_eq!(w, reference, "the same state as a vessel that was never behind");
    }

    // ---- Saves -------------------------------------------------------------

    #[test]
    fn a_loaded_world_continues_exactly_as_the_saved_one_does() {
        // Save mid-flight with everything in motion: a burn, boil-off, a
        // battery on its way down with the fuel cell about to start.
        for (craft, save_at, end) in [("two-stage", 20.0, 400.0), ("power-sat", 0.0, 0.0)] {
            let (mut w, v) = launched(craft);
            let mut sims = Sims::new();
            let (save_at, end) = if craft == "power-sat" {
                put_on_rails(&mut w, v);
                let d = daylight(&bodies(), &low_orbit(), 0.0).unwrap();
                (d.sunset + 500.0, d.sunset + 6.3 * d.period)
            } else {
                sims.sync(&mut w, &bodies());
                ignite(&mut w, v, "boosterEngine", 0.7);
                (save_at, end)
            };
            sims.sync(&mut w, &bodies());
            sims.advance(&mut w, &bodies(), save_at);
            let bytes = crate::save::encode(&w);

            let mut loaded = crate::save::decode(&bytes).unwrap();
            let mut loaded_sims = Sims::new();
            let changes = loaded_sims.sync(&mut loaded, &bodies());
            // Loading changes nothing: the mirror the save held is the
            // state the new simulation is in, segment for segment.
            let mut expect = w.clone();
            for vessel in expect.vessels.values_mut() {
                vessel.revision = 1;
            }
            assert_eq!(loaded, expect, "{craft}");
            assert!(changes.values().all(|c| !c.summary), "{craft}: {changes:?}");

            // And from there the two worlds are the same world.
            let mut ut = save_at;
            while ut < end {
                ut += (end - save_at) / 97.0;
                let a = sims.advance(&mut w, &bodies(), ut);
                let b = loaded_sims.advance(&mut loaded, &bodies(), ut);
                assert_eq!(a, b, "{craft} at UT {ut}: the same parts change at the same frames");
                let mut expect = w.clone();
                for vessel in expect.vessels.values_mut() {
                    vessel.revision = 1;
                }
                assert_eq!(loaded, expect, "{craft} at UT {ut}");
            }
            assert!(sims.stats().0 >= 3, "{craft}: something happened");
        }
    }

    // ---- Failure (solver-spec §6.6) ----------------------------------------

    #[test]
    fn a_failed_solve_stops_the_vessel_visibly_and_a_structure_change_starts_it_again() {
        let (mut w, v) = launched("two-stage");
        let mut sims = Sims::strict();
        sims.sync(&mut w, &bodies());
        ignite(&mut w, v, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 5.0);
        let rp1_at_failure = total(&w, v, "RP-1", 5.0);

        sims.fail_next_solve(v);
        ignite(&mut w, v, "boosterEngine", 0.5);
        let changes = sims.sync(&mut w, &bodies());
        let vessel = &w.vessels[&v];
        assert!(vessel.fault.as_ref().is_some_and(|f| f.contains("resource simulation stopped")), "{:?}", vessel.fault);
        assert!(changes[&v].summary);
        assert_eq!(changes[&v].output.len(), vessel.parts.len(), "the client is told about every part");
        for p in &vessel.parts {
            assert_eq!(p.thrust_fraction, 0.0);
            for t in &p.tanks {
                assert_eq!((t.level.rate, t.boiloff_rate, t.level.ut), (0.0, 0.0, 5.0));
            }
        }
        // It does not continue on stale rates, and it is not retried every
        // frame.
        assert!(sims.advance(&mut w, &bodies(), 50.0).is_empty());
        assert!(sims.sync(&mut w, &bodies()).is_empty());
        assert_eq!(total(&w, v, "RP-1", 50.0), rp1_at_failure);

        // A structure change builds a new simulation from what is left.
        let rtg = part(&w, v, "rtg").id;
        w.destroy_parts(v, &[rtg]).unwrap();
        let changes = sims.sync(&mut w, &bodies());
        assert!(w.vessels[&v].fault.is_none());
        assert!(changes[&v].summary);
        assert_eq!(part(&w, v, "boosterEngine").thrust_fraction, 0.5);
        sims.advance(&mut w, &bodies(), 60.0);
        assert!(total(&w, v, "RP-1", 60.0) < rp1_at_failure);
    }

    // ---- Heat (thermal.md) ---------------------------------------------------

    /// A craft of fixture parts, each on the root but the root.
    fn craft_of(names: &[&str]) -> catalog::CraftDef {
        catalog::CraftDef {
            name: String::new(),
            title: "Heat".to_string(),
            root_height: 0.0,
            parts: names
                .iter()
                .enumerate()
                .map(|(i, name)| catalog::CraftPart {
                    part: name.to_string(),
                    parent: i.checked_sub(1).map(|_| 0),
                    stage: None,
                    feeds: Vec::new(),
                    placement: Default::default(),
                    tanks: None,
                    antenna_relay: false, legs_extended: false,
                    shape: Default::default(),
                    seat_titles: Vec::new(), source: (0, 0),
                })
                .collect(),
        }
    }

    fn launch_of(names: &[&str]) -> (World, Sims, VesselId) {
        let mut w = World::new("heat");
        let v = w.launch_craft(catalog::Catalog::builtin(), &craft_of(names), kin()).unwrap();
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        (w, sims, v)
    }

    fn rtg_def() -> catalog::RtgHeatDef {
        catalog::Catalog::builtin().part("hotRtg").unwrap().rtg_heat.clone().unwrap()
    }

    /// Joules in the RTG's mass at `ut`.
    fn held(w: &World, v: VesselId, ut: f64) -> f64 {
        part(w, v, "hotRtg").rtg_heat.unwrap().at(ut, rtg_def().capacity_j())
    }

    #[test]
    fn therm_4_an_rtg_that_cannot_shed_its_heat_grows_hot_to_its_limit_and_no_further() {
        let (mut w, mut sims, v) = launch_of(&["probeCore", "hotRtg"]);
        let h = rtg_def();
        // What it makes beyond what it sheds by itself warms its own mass.
        let surplus = h.waste_w(125.0) - h.vacuum_rejection_w;
        assert!(surplus > 0.0);
        sims.advance(&mut w, &bodies(), 1000.0);
        assert!((held(&w, v, 1000.0) - surplus * 1000.0).abs() < 1e-6, "{} J", held(&w, v, 1000.0));
        assert_eq!(part(&w, v, "hotRtg").devices.rtg_passive, 1.0, "it sheds all it can by itself");
        // At its limit it holds there: the rest is lost.
        let full = h.capacity_j() / surplus;
        sims.advance(&mut w, &bodies(), full + 1000.0);
        assert!((held(&w, v, full + 1000.0) - h.capacity_j()).abs() < 1e-6);
        assert_eq!(part(&w, v, "hotRtg").rtg_heat.unwrap().rate, 0.0);
    }

    #[test]
    fn therm_2_5_a_radiator_takes_the_rtgs_surplus_and_it_stays_cold() {
        let (mut w, mut sims, v) = launch_of(&["probeCore", "hotRtg", "radiator"]);
        let h = rtg_def();
        let surplus = h.waste_w(125.0) - h.vacuum_rejection_w;
        sims.advance(&mut w, &bodies(), 1000.0);
        assert_eq!(held(&w, v, 1000.0), 0.0, "nothing is left to warm it");
        let r = part(&w, v, "radiator");
        let rejecting = 500.0 * r.devices.radiator;
        assert!((rejecting - surplus).abs() < 1e-9, "the radiator rejects what the RTG passes it: {rejecting} W");
        assert!((h.max_heat_out_w * part(&w, v, "hotRtg").devices.rtg_outlet - surplus).abs() < 1e-9);
    }

    /// A part's definition with its radiator taken off.
    fn without_radiator(w: &mut World, v: VesselId, name: &str) {
        let mut def = (**part(w, v, name).def.as_ref().unwrap()).clone();
        def.radiator = None;
        part_mut(w, v, name).def = Some(std::sync::Arc::new(def));
        let vessel = w.vessels.get_mut(&v).unwrap();
        vessel.revision += 1;
        vessel.dirty = true;
    }

    #[test]
    fn tank_14_a_cooler_with_nowhere_to_put_its_heat_does_not_run_and_its_tank_loses_the_passive_share() {
        let (mut w, mut sims, v) = running("two-stage");
        let cooled = part(&w, v, "cryoTank").tanks[0].clone();
        assert_eq!(cooled.cooler_stages[0].activity, 1.0, "its own radiator takes its heat");
        // Without a radiator its heat has nowhere to go.
        without_radiator(&mut w, v, "cryoTank");
        sims.sync(&mut w, &bodies());
        let bare = part(&w, v, "cryoTank").tanks[0].clone();
        assert_eq!(bare.cooler_stages[0].activity, 0.0, "its heat has nowhere to go");
        assert!(bare.boiloff_rate > cooled.boiloff_rate, "it loses more uncooled");
        assert_eq!(bare.cooler_power().0, 0.0, "and draws nothing");
    }

    #[test]
    fn therm_5_the_rtgs_heat_takes_the_radiators_before_a_coolers_and_heat_is_conserved() {
        let (mut w, mut sims, v) = launch_of(&["probeCore", "hotRtg", "cryoTank", "radiator"]);
        without_radiator(&mut w, v, "cryoTank");
        let h = rtg_def();
        let surplus = h.waste_w(125.0) - h.vacuum_rejection_w;
        // A radiator that can take the RTG's surplus and one watt more.
        let mut def = (**part(&w, v, "radiator").def.as_ref().unwrap()).clone();
        def.radiator.as_mut().unwrap().vacuum_w = surplus + 1.0;
        part_mut(&mut w, v, "radiator").def = Some(std::sync::Arc::new(def));
        w.vessels.get_mut(&v).unwrap().revision += 1;
        w.vessels.get_mut(&v).unwrap().dirty = true;
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 10.0);
        let outlet = h.max_heat_out_w * part(&w, v, "hotRtg").devices.rtg_outlet;
        assert!((outlet - surplus).abs() < 1e-9, "the RTG passes all its surplus: {outlet} W");
        let cooler_heat: f64 = part(&w, v, "cryoTank").tanks.iter().map(|t| t.cooler_heat()).sum();
        assert!((cooler_heat - 1.0).abs() < 1e-9, "the cooler gets the watt that is left: {cooler_heat} W");
        let rejecting = (surplus + 1.0) * part(&w, v, "radiator").devices.radiator;
        assert!((rejecting - (outlet + cooler_heat)).abs() < 1e-9, "what the radiator rejects is what is put on the bus");
        assert_eq!(held(&w, v, 10.0), 0.0);
    }

    /// Change a part's definition on the vessel it is on.
    fn redefine(w: &mut World, v: VesselId, name: &str, f: impl FnOnce(&mut catalog::PartDef)) {
        let mut def = (**part(w, v, name).def.as_ref().unwrap()).clone();
        f(&mut def);
        part_mut(w, v, name).def = Some(std::sync::Arc::new(def));
        let vessel = w.vessels.get_mut(&v).unwrap();
        vessel.revision += 1;
        vessel.dirty = true;
    }

    /// An RTG that sheds nothing by itself, a panel and a fixed radiator
    /// facing the same way: the RTG has 1875 W for a radiator of 500 W.
    fn facing_the_sun() -> (World, Sims, VesselId) {
        let (mut w, sims, v) = launch_of(&["probeCore", "hotRtg", "solarPanel", "radiator"]);
        redefine(&mut w, v, "hotRtg", |d| d.rtg_heat.as_mut().unwrap().vacuum_rejection_w = 0.0);
        redefine(&mut w, v, "solarPanel", |d| d.solar.as_mut().unwrap().axis = Some([1.0, 0.0, 0.0]));
        redefine(&mut w, v, "radiator", |d| d.radiator.as_mut().unwrap().normal = Some([1.0, 0.0, 0.0]));
        put_on_rails(&mut w, v);
        (w, sims, v)
    }

    /// What the vessel's radiator rejects, W, checked against what its RTG
    /// puts on the bus.
    #[track_caller]
    fn rejecting(w: &World, v: VesselId) -> f64 {
        let r = part(w, v, "radiator");
        let rejecting = r.def().unwrap().radiator.as_ref().unwrap().vacuum_w * r.devices.radiator;
        let made = rtg_def().max_heat_out_w * part(w, v, "hotRtg").devices.rtg_outlet;
        assert!((rejecting - made).abs() < 1e-6, "{rejecting} W rejected of {made} W put on the bus");
        rejecting
    }

    #[test]
    fn therm_2_a_radiator_facing_with_its_panel_loses_to_the_sun_and_has_its_whole_rating_in_shadow() {
        let (mut w, mut sims, v) = facing_the_sun();
        sims.sync(&mut w, &bodies());
        let share = thermal::layout(&w.vessels[&v], 1.0).radiator(part(&w, v, "radiator").id);
        assert!(share < 0.7, "the sun is on it: {share}");
        let day = daylight(&bodies(), &low_orbit(), 0.0).unwrap();
        // Over three orbits, in and out of the shadow.
        let mut seen = (false, false);
        for k in 1..90 {
            let ut = 3.0 * day.period * k as f64 / 90.0;
            sims.advance(&mut w, &bodies(), ut);
            let lit = day.lit(ut);
            assert_eq!(w.vessels[&v].sunlit, lit);
            let expected = if lit { 500.0 * share } else { 500.0 };
            assert!((rejecting(&w, v) - expected).abs() < 1e-6, "at {ut}, lit {lit}: {} W, not {expected}", rejecting(&w, v));
            seen = (seen.0 | lit, seen.1 | !lit);
        }
        assert_eq!(seen, (true, true));
        // The same after a rebuild, and with the whole cycles of a year
        // skipped, as on a simulation started where it is.
        let year = 9_203_545.0;
        sims.advance(&mut w, &bodies(), year);
        let mut fresh = w.clone();
        Sims::new().sync(&mut fresh, &bodies());
        assert_eq!(part(&w, v, "radiator").devices, part(&fresh, v, "radiator").devices);
        let ran = rejecting(&w, v);
        w.vessels.get_mut(&v).unwrap().revision += 1;
        sims.sync(&mut w, &bodies());
        assert_eq!(rejecting(&w, v), ran);
    }

    #[test]
    fn therm_2_the_attitude_is_chosen_again_when_the_strength_of_sunlight_steps() {
        // Falling from Kerbin's distance to a fifth of it: the shares are
        // those for the sunlight there is, whatever the length of the steps.
        let (mut w, mut sims, v) = facing_the_sun();
        let mut elements = OrbitalElements::circular(0.6 * 13_599_840_256.0);
        elements.eccentricity = 2.0 / 3.0;
        elements.mean_anomaly_at_epoch = std::f64::consts::PI;
        w.vessels.get_mut(&v).unwrap().orbit = Some(Orbit { body: 0, elements });
        sims.sync(&mut w, &bodies());
        let radiator = part(&w, v, "radiator").id;
        // The first is what the vessel starts with.
        let mut shares = BTreeSet::from([thermal::layout(&w.vessels[&v], w.vessels[&v].sunlight).radiator(radiator).to_bits()]);
        let half = 0.5 * crate::orbit::period(bodies().bodies()[0].mu, &elements);
        for k in 1..=20 {
            let changes = sims.advance(&mut w, &bodies(), half * k as f64 / 20.0);
            let s = w.vessels[&v].sunlight;
            let share = thermal::layout(&w.vessels[&v], s).radiator(radiator);
            assert!((rejecting(&w, v) - 500.0 * share).abs() < 1e-6, "at {s}: {} W, not {}", rejecting(&w, v), 500.0 * share);
            if shares.insert(share.to_bits()) {
                assert!(changes[&v].thermal.contains(&radiator), "a rating that changed is told");
            }
        }
        assert!(shares.len() > 5, "the attitude changed on the way in");
    }

    #[test]
    fn therm_2_pressure_moves_a_radiators_rating_to_its_figure_at_one_atmosphere() {
        let (mut w, mut sims, v) = facing_the_sun();
        redefine(&mut w, v, "radiator", |d| {
            let r = d.radiator.as_mut().unwrap();
            (r.vacuum_w, r.atm_w, r.pump_w_per_w) = (1500.0, 2100.0, 0.01);
            (r.faces, r.normal) = (thermal::Faces::EdgeOn, None);
            r.deploy = Some(Default::default());
        });
        // Room for all it can take.
        redefine(&mut w, v, "hotRtg", |d| d.rtg_heat.as_mut().unwrap().thermal_w = 4000.0);
        part_mut(&mut w, v, "radiator").deploy = Some(crate::world::Deploy::extended(0.0));
        let radiator = part(&w, v, "radiator").id;
        for (ambient, expected) in [(0.0, 1500.0), (0.5, 1800.0), (1.0, 2100.0)] {
            let vessel = w.vessels.get_mut(&v).unwrap();
            vessel.ambient_atm = ambient;
            vessel.dirty = true;
            let changes = sims.sync(&mut w, &bodies());
            assert!((rejecting(&w, v) - expected).abs() < 1e-6, "at {ambient} atm: {} W, not {expected}", rejecting(&w, v));
            assert!(changes[&v].thermal.contains(&radiator));
        }
        // Folded it rejects nothing in any air (THERM-3).
        part_mut(&mut w, v, "radiator").deploy = Some(crate::world::Deploy::folded(0.0));
        w.vessels.get_mut(&v).unwrap().dirty = true;
        sims.sync(&mut w, &bodies());
        assert_eq!(rejecting(&w, v), 0.0);
    }

    #[test]
    fn therm_2_sunlight_costs_a_fixed_radiator_nothing_at_one_atmosphere() {
        let (mut w, mut sims, v) = facing_the_sun();
        w.vessels.get_mut(&v).unwrap().ambient_atm = 1.0;
        sims.sync(&mut w, &bodies());
        let day = daylight(&bodies(), &low_orbit(), 0.0).unwrap();
        for (ut, lit) in [(day.sunrise + day.period - 1.0, false), (day.sunrise + day.period + 1.0, true)] {
            sims.advance(&mut w, &bodies(), ut);
            assert_eq!(w.vessels[&v].sunlit, lit);
            assert_eq!(rejecting(&w, v), 500.0);
        }
    }

    #[test]
    fn therm_4_an_rtg_in_kerbins_air_stays_below_its_limit() {
        // By itself: what it makes is more than it sheds in vacuum and less
        // than it sheds at one atmosphere.
        let (mut w, mut sims, v) = launch_of(&["probeCore", "hotRtg"]);
        let h = rtg_def();
        let waste = h.waste_w(125.0);
        assert!(h.vacuum_rejection_w < waste && waste < h.atm_rejection_w);
        let set = |w: &mut World, atm: f64| {
            let vessel = w.vessels.get_mut(&v).unwrap();
            vessel.ambient_atm = atm;
            vessel.dirty = true;
        };
        set(&mut w, 1.0);
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 1.0e6);
        assert_eq!(held(&w, v, 1.0e6), 0.0);
        // Carried up into vacuum it warms; brought back down it cools.
        set(&mut w, 0.0);
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 1.001e6);
        let hot = held(&w, v, 1.001e6);
        assert!((hot - 1000.0 * (waste - h.vacuum_rejection_w)).abs() < 1.0, "{hot} J");
        set(&mut w, 1.0);
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 1.0011e6);
        assert!((hot - held(&w, v, 1.0011e6) - 100.0 * (h.atm_rejection_w - waste)).abs() < 1.0);
    }

    // ---- Coolant (thermal.md THERM-7) ----------------------------------------

    /// What the fixture's radiator rejects, watts.
    const RADIATOR_W: f64 = 500.0;

    fn held_per_litre() -> f64 {
        catalog::Catalog::builtin().resource("Ammonia").unwrap().coolant.unwrap().held_j_per_l
    }

    /// The heat an RTG that sheds nothing by itself has for the bus.
    fn set_heat(w: &mut World, v: VesselId, watts: f64) {
        redefine(w, v, "hotRtg", |d| {
            let electric = d.generator_watts;
            let h = d.rtg_heat.as_mut().unwrap();
            (h.vacuum_rejection_w, h.thermal_w) = (0.0, electric + watts);
        });
    }

    /// An RTG with `watts` of heat for a radiator of 500 W, and a tank of
    /// 100 L with `litres` of ammonia in it.
    fn with_coolant(watts: f64, litres: f64) -> (World, Sims, VesselId) {
        use crate::power_tests::{coolant_tank, part};
        let craft = vec![part("probeCore", None), part("hotRtg", Some(0)), part("radiator", Some(0)), coolant_tank(0, 100.0, litres)];
        let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
        set_heat(&mut w, v, watts);
        let mut sims = Sims::strict();
        sims.sync(&mut w, &bodies());
        (w, sims, v)
    }

    fn coolant(w: &World, v: VesselId) -> thermal::Coolant {
        w.vessels[&v].coolant.expect("coolant aboard")
    }

    fn warm(w: &World, v: VesselId) -> f64 {
        thermal::warm_share(&coolant(w, v), w.ut)
    }

    /// What the RTG puts on the bus, watts.
    fn outlet(w: &World, v: VesselId) -> f64 {
        rtg_def().max_heat_out_w * part(w, v, "hotRtg").devices.rtg_outlet
    }

    #[test]
    fn therm_7_coolant_takes_the_excess_until_it_is_warm() {
        let (mut w, mut sims, v) = with_coolant(RADIATOR_W + 1000.0, 100.0);
        assert_eq!(warm(&w, v), 0.0, "launched cold");
        let full = 100.0 * held_per_litre() / 1000.0;
        assert!((full - 11_280.0).abs() < 1e-6, "the design's figures: {full} s");
        assert!((sims.next_event(v).unwrap() - full).abs() < 1e-6, "{:?}", sims.next_event(v));
        for k in 1..=10 {
            let ut = full * k as f64 / 10.0 - 1e-3;
            sims.advance(&mut w, &bodies(), ut);
            assert!((outlet(&w, v) - 1500.0).abs() < 1e-6, "the source is at full at {ut}: {} W", outlet(&w, v));
            assert!((warm(&w, v) - ut / full).abs() < 1e-9, "at {ut}: {}", warm(&w, v));
        }
        assert_eq!(held(&w, v, w.ut), 0.0, "the RTG itself stays cold");
        // Warm, it takes no more: the source is held to the radiator.
        let changes = sims.advance(&mut w, &bodies(), full + 100.0);
        assert!(changes[&v].thermal.contains(&part(&w, v, "serviceTank").id), "the coolant's change is told");
        assert_eq!((warm(&w, v), coolant(&w, v).cold.rate), (1.0, 0.0));
        assert!((outlet(&w, v) - RADIATOR_W).abs() < 1e-6, "{} W", outlet(&w, v));
    }

    #[test]
    fn therm_7_coolant_recools_at_the_spare_capacity() {
        let (mut w, mut sims, v) = with_coolant(RADIATOR_W + 1000.0, 100.0);
        sims.advance(&mut w, &bodies(), 5640.0);
        assert!((warm(&w, v) - 0.5).abs() < 1e-9);
        // With the source off the radiator runs at full until it is cold.
        set_heat(&mut w, v, 0.0);
        sims.sync(&mut w, &bodies());
        let cools = coolant(&w, v).capacity_j / 2.0 / RADIATOR_W;
        sims.advance(&mut w, &bodies(), 5640.0 + cools / 2.0);
        assert!((warm(&w, v) - 0.25).abs() < 1e-9, "{}", warm(&w, v));
        assert_eq!(part(&w, v, "radiator").devices.radiator, 1.0);
        sims.advance(&mut w, &bodies(), 5640.0 + cools + 1.0);
        assert_eq!((warm(&w, v), coolant(&w, v).cold.rate), (0.0, 0.0));
        assert_eq!(part(&w, v, "radiator").devices.radiator, 0.0);
    }

    #[test]
    fn therm_7_a_load_below_the_rating_leaves_the_coolant_cold_and_makes_no_events() {
        let (mut w, mut sims, v) = with_coolant(RADIATOR_W - 100.0, 100.0);
        let before = sims.stats().0;
        for day in 1..=10 {
            sims.advance(&mut w, &bodies(), 86_400.0 * day as f64);
            assert_eq!(warm(&w, v), 0.0);
        }
        assert_eq!(sims.stats().0, before);
        assert!((outlet(&w, v) - (RADIATOR_W - 100.0)).abs() < 1e-6);
    }

    #[test]
    fn therm_7_capacity_follows_what_the_tanks_hold() {
        let (w, _, v) = with_coolant(1500.0, 40.0);
        let c = coolant(&w, v);
        assert_eq!((c.litres, c.capacity_j), (40.0, 40.0 * held_per_litre()));
        assert_eq!(c.cold.at(0.0, c.capacity_j), c.capacity_j);
        // Launched empty it has none, and heat goes no further than the
        // radiator takes it (THERM-1).
        let (mut w, mut sims, v) = with_coolant(1500.0, 0.0);
        sims.advance(&mut w, &bodies(), 100.0);
        assert_eq!(w.vessels[&v].coolant, None);
        assert!((outlet(&w, v) - RADIATOR_W).abs() < 1e-6);
    }

    #[test]
    fn therm_7_every_tank_of_ammonia_is_one_store_whatever_its_stage() {
        // Two tanks either side of a decoupler, one part full.
        use crate::power_tests::{coolant_tank, part};
        let decoupler = catalog::CraftPart { stage: Some(0), ..part("decoupler", Some(0)) };
        let craft = vec![part("probeCore", None), part("hotRtg", Some(0)), part("radiator", Some(0)), coolant_tank(0, 100.0, 100.0), decoupler, coolant_tank(4, 50.0, 20.0)];
        let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
        set_heat(&mut w, v, RADIATOR_W + 1000.0);
        let stages: BTreeSet<i32> = w.vessels[&v].discard_stages().into_values().collect();
        assert!(stages.len() > 1, "they are in different stages");
        let mut sims = Sims::strict();
        sims.sync(&mut w, &bodies());
        assert!((sims.next_event(v).unwrap() - 120.0 * held_per_litre() / 1000.0).abs() < 1e-6);
        assert_eq!(total(&w, v, "Ammonia", 0.0), 120.0);
        // Warming spends none of it.
        sims.advance(&mut w, &bodies(), 20_000.0);
        assert_eq!(total(&w, v, "Ammonia", 20_000.0), 120.0);
    }

    #[test]
    fn therm_7_a_failed_simulation_leaves_the_coolant_where_it_was() {
        let (mut w, mut sims, v) = with_coolant(RADIATOR_W + 1000.0, 100.0);
        redefine(&mut w, v, "radiator", |d| d.radiator.as_mut().unwrap().atm_w = 900.0);
        sims.sync(&mut w, &bodies());
        sims.advance(&mut w, &bodies(), 1000.0);
        let before = warm(&w, v);
        sims.fail_next_solve(v);
        let vessel = w.vessels.get_mut(&v).unwrap();
        (vessel.ambient_atm, vessel.dirty) = (0.5, true);
        let changes = sims.sync(&mut w, &bodies());
        assert!(w.vessels[&v].fault.is_some());
        assert!(changes[&v].thermal.contains(&part(&w, v, "serviceTank").id));
        w.ut = 5000.0;
        assert!((warm(&w, v) - before).abs() < 1e-12);
    }

    #[test]
    fn therm_7_a_split_of_a_vessel_whose_simulation_is_behind_keeps_the_warm_share() {
        use crate::power_tests::{coolant_tank, part};
        let craft = vec![part("probeCore", None), part("hotRtg", Some(0)), part("radiator", Some(0)), coolant_tank(0, 100.0, 100.0), coolant_tank(0, 100.0, 60.0)];
        let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
        set_heat(&mut w, v, RADIATOR_W + 1000.0);
        // Its decay steps within the gap, so that catching up moves the
        // coolant onto another segment.
        let half_life = 500_000.0;
        redefine(&mut w, v, "hotRtg", |d| d.rtg_half_life = Some(half_life));
        assert!(catalog::rtg_decay(half_life, 0.0, 0.0).1 < 3000.0);
        let mut sims = Sims::strict();
        sims.sync(&mut w, &bodies());
        // The same vessel, whole and never behind.
        let mut control = w.clone();
        control.vessels.get_mut(&v).unwrap().dirty = true;
        let mut control_sims = Sims::strict();
        control_sims.sync(&mut control, &bodies());
        control_sims.advance(&mut control, &bodies(), 3000.0);
        // The world's clock moves on without the vessel's simulation.
        sims.advance_some(&mut w, &bodies(), 3000.0, &BTreeSet::new());
        assert_eq!(sims.time_of(v), Some(0.0));
        let whole = coolant(&w, v);
        let before = warm(&w, v);
        assert!(before > 0.1);
        let dropped = *w.vessels[&v].part_ids().last().unwrap();
        let new = w.split(v, &[(vec![dropped], None)]).unwrap()[0];
        sims.sync(&mut w, &bodies());
        let (a, b) = (coolant(&w, v), coolant(&w, new));
        let truth = warm(&control, v);
        assert!((warm(&w, v) - truth).abs() < 1e-9, "{} not the unsplit vessel's {truth}", warm(&w, v));
        assert!((warm(&w, new) - before).abs() < 1e-9);
        assert_eq!((a.litres, b.litres), (100.0, 60.0));
        assert!((a.capacity_j + b.capacity_j - whole.capacity_j).abs() < 1e-6 * whole.capacity_j);
    }

    // ---- The evaporator (thermal.md THERM-8) ---------------------------------

    fn evaporated_per_litre() -> f64 {
        catalog::Catalog::builtin().resource("Ammonia").unwrap().coolant.unwrap().evaporation_j_per_l
    }

    /// What the fixture's evaporator takes at most, watts.
    fn evaporator_w() -> f64 {
        catalog::part_def("evaporator").unwrap().evaporator.unwrap().cooling_w
    }

    fn ammonia(w: &World, v: VesselId) -> f64 {
        total(w, v, "Ammonia", w.ut)
    }

    /// [`with_coolant`] and an evaporator that is on.
    fn with_evaporator(watts: f64, litres: f64) -> (World, Sims, VesselId) {
        use crate::power_tests::{coolant_tank, part as craft_part};
        let craft = vec![craft_part("probeCore", None), craft_part("hotRtg", Some(0)), craft_part("radiator", Some(0)), coolant_tank(0, 100.0, litres), craft_part("evaporator", Some(0))];
        let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
        set_heat(&mut w, v, watts);
        assert!(!part(&w, v, "evaporator").evaporator_on, "launched off");
        part_mut(&mut w, v, "evaporator").evaporator_on = true;
        let mut sims = Sims::strict();
        sims.sync(&mut w, &bodies());
        (w, sims, v)
    }

    fn switch(w: &mut World, v: VesselId, on: bool) {
        part_mut(w, v, "evaporator").evaporator_on = on;
        w.vessels.get_mut(&v).unwrap().dirty = true;
    }

    fn make_warm(w: &mut World, sims: &mut Sims, v: VesselId, share: f64) {
        let (vessel, ut) = (w.vessels.get_mut(&v).unwrap(), w.ut);
        let c = vessel.coolant.as_mut().unwrap();
        c.cold = Level::constant(ut, (1.0 - share) * c.capacity_j);
        vessel.revision += 1;
        vessel.dirty = true;
        sims.sync(w, &bodies());
    }

    #[test]
    fn therm_8_evaporating_resets_the_coolant() {
        let (mut w, mut sims, v) = with_evaporator(0.0, 100.0);
        redefine(&mut w, v, "radiator", |d| d.radiator = None);
        make_warm(&mut w, &mut sims, v, 1.0);
        let whole = 100.0 * evaporated_per_litre() / evaporator_w();
        let before = sims.stats().0;
        sims.advance(&mut w, &bodies(), whole);
        assert_eq!(warm(&w, v), 0.0);
        // Each litre boiled takes its heat of evaporation from what is left
        // and its own warmth with it, so the warm share falls by the ratio
        // of the two figures for each share of the coolant boiled.
        let left = 100.0 * (-held_per_litre() / evaporated_per_litre()).exp();
        assert!((ammonia(&w, v) - left).abs() < 0.005 * left, "{} L, not {left}", ammonia(&w, v));
        // Cold with nothing to cool, it spends no more.
        assert_eq!(part(&w, v, "evaporator").devices.evaporator, 0.0);
        let spent = ammonia(&w, v);
        sims.advance(&mut w, &bodies(), 10.0 * whole);
        assert_eq!(ammonia(&w, v), spent);
        // Fifteen steps, each the crossing and the capacity's change.
        assert!(sims.stats().0 - before <= 2 * 15 + 4, "{} events", sims.stats().0 - before);
    }

    #[test]
    fn therm_8_it_spends_nothing_when_the_radiators_cope() {
        let (mut w, mut sims, v) = with_evaporator(RADIATOR_W - 100.0, 100.0);
        let before = sims.stats().0;
        sims.advance(&mut w, &bodies(), 86_400.0);
        assert_eq!((ammonia(&w, v), warm(&w, v)), (100.0, 0.0));
        assert_eq!(sims.stats().0, before, "and makes no events");
    }

    #[test]
    fn therm_8_it_does_only_what_the_radiators_leave() {
        let (mut w, mut sims, v) = with_evaporator(RADIATOR_W + 1000.0, 100.0);
        for k in 1..=20 {
            sims.advance(&mut w, &bodies(), 500.0 * k as f64);
            let rate: f64 = w.vessels[&v].parts.iter().flat_map(|p| &p.tanks).filter(|t| t.resource == "Ammonia").map(|t| t.level.rate).sum();
            assert!((rate + 1000.0 / evaporated_per_litre()).abs() < 1e-12, "{rate} L/s");
            assert!((ammonia(&w, v) - (100.0 - w.ut * 1000.0 / evaporated_per_litre())).abs() < 1e-6);
            assert_eq!((warm(&w, v), part(&w, v, "radiator").devices.radiator), (0.0, 1.0));
            assert!((outlet(&w, v) - 1500.0).abs() < 1e-6);
        }
    }

    #[test]
    fn therm_8_the_warm_share_never_jumps() {
        let (mut w, mut sims, v) = with_evaporator(RADIATOR_W, 100.0);
        make_warm(&mut w, &mut sims, v, 1.0);
        let mut steps = 0;
        while warm(&w, v) > 0.0 {
            let was = coolant(&w, v);
            let at = sims.next_event(v).unwrap();
            sims.advance(&mut w, &bodies(), at);
            let now = coolant(&w, v);
            let (a, b) = (thermal::warm_share(&was, at), thermal::warm_share(&now, at));
            assert!((a - b).abs() < 1e-9, "from {a} to {b} at {at}");
            if now.litres != was.litres {
                steps += 1;
                assert!((was.litres - now.litres - 1.0).abs() < 1e-6, "a hundredth of the tanks: {} to {}", was.litres, now.litres);
                assert_eq!(now.capacity_j, now.litres * held_per_litre());
                assert_eq!(now.litres, ammonia(&w, v));
            }
            assert!(steps < 100);
        }
        assert!(steps > 10, "{steps}");
    }

    #[test]
    fn therm_8_run_dry_leaves_the_radiators_alone() {
        // In one advance far beyond the end, and in many.
        for spans in [1, 400] {
            let (mut w, mut sims, v) = with_evaporator(RADIATOR_W + 1000.0, 30.0);
            let before = sims.stats().0;
            let dry = 30.0 * evaporated_per_litre() / 1000.0;
            // Off the boil the coolant would last this much longer; on it,
            // it is cold to the last of it.
            sims.advance(&mut w, &bodies(), dry - 1.0);
            assert_eq!(warm(&w, v), 0.0);
            for k in 1..=spans {
                sims.advance(&mut w, &bodies(), dry + 1.0e7 * k as f64 / spans as f64);
                assert_eq!(w.vessels[&v].fault, None);
                for p in &w.vessels[&v].parts {
                    assert!(p.tanks.iter().all(|t| t.level.value.is_finite() && t.level.rate.is_finite()));
                    assert!(p.devices.evaporator.is_finite());
                }
            }
            assert_eq!((w.vessels[&v].coolant, ammonia(&w, v)), (None, 0.0));
            assert!((outlet(&w, v) - RADIATOR_W).abs() < 1e-6, "{} W", outlet(&w, v));
            assert_eq!(part(&w, v, "evaporator").devices.evaporator, 0.0);
            let vs = sims.sim_of(v).unwrap();
            assert!(vs.coolant_watch.is_none() && !vs.watch_keys.values().any(|k| *k == WatchKey::CoolantStep));
            // Thirty steps, each the crossing and the capacity's change,
            // and nothing once it is dry, however long that is.
            assert!(sims.stats().0 - before <= 2 * 30 + 10, "{} events", sims.stats().0 - before);
            // Switched off and on it is still nothing.
            for on in [false, true] {
                switch(&mut w, v, on);
                sims.sync(&mut w, &bodies());
                assert_eq!((w.vessels[&v].coolant, part(&w, v, "evaporator").devices.evaporator), (None, 0.0));
            }
        }
    }

    #[test]
    fn therm_8_however_an_advance_is_cut_the_coolant_is_the_same() {
        let run = |spans: usize| {
            let (mut w, mut sims, v) = with_evaporator(RADIATOR_W + 1000.0, 100.0);
            make_warm(&mut w, &mut sims, v, 0.7);
            for k in 1..=spans {
                sims.advance(&mut w, &bodies(), 9_000.0 * k as f64 / spans as f64);
            }
            w
        };
        let whole = run(1);
        assert!(whole.vessels.values().all(|v| v.coolant.unwrap().litres < 95.0), "steps were taken");
        for spans in [2, 9, 450] {
            assert_eq!(run(spans), whole, "{spans} spans");
        }
    }

    #[test]
    fn therm_8_saved_in_mid_step_continues_as_unsaved() {
        let (mut w, mut sims, v) = with_evaporator(RADIATOR_W + 1000.0, 100.0);
        // The saved world has the catalogue's own definitions.
        let own = catalog::part_def("hotRtg").unwrap().clone();
        redefine(&mut w, v, "hotRtg", |d| *d = own);
        redefine(&mut w, v, "radiator", |d| d.radiator = d.radiator.clone());
        make_warm(&mut w, &mut sims, v, 0.7);
        sims.advance(&mut w, &bodies(), 100.0);
        let c = coolant(&w, v);
        assert!(c.litres - ammonia(&w, v) > 0.1 && c.litres < 100.0, "between two steps: {} and {} L", c.litres, ammonia(&w, v));
        let mut loaded = crate::save::decode(&crate::save::encode(&w)).unwrap();
        let mut loaded_sims = Sims::strict();
        loaded_sims.sync(&mut loaded, &bodies());
        for k in 0..60 {
            let ut = 100.0 + 20.0 * k as f64;
            if k > 0 {
                assert_eq!(sims.advance(&mut w, &bodies(), ut), loaded_sims.advance(&mut loaded, &bodies(), ut), "at {ut}");
            }
            let mut expect = w.clone();
            expect.vessels.get_mut(&v).unwrap().revision = 1;
            assert_eq!(loaded, expect, "at {ut}");
        }
        assert!(coolant(&w, v).litres < c.litres - 5.0, "steps were taken since");
    }

    #[test]
    fn therm_8_switched_off_or_come_apart_the_capacity_is_what_the_tanks_hold() {
        use crate::power_tests::{coolant_tank, part};
        let craft = vec![part("probeCore", None), part("hotRtg", Some(0)), part("evaporator", Some(0)), coolant_tank(0, 100.0, 100.0), coolant_tank(0, 100.0, 60.0)];
        for lagging in [false, true] {
            let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft.clone(), true);
            set_heat(&mut w, v, 2000.0);
            switch(&mut w, v, true);
            let mut sims = Sims::strict();
            sims.sync(&mut w, &bodies());
            make_warm(&mut w, &mut sims, v, 0.9);
            sims.advance(&mut w, &bodies(), 110.0);
            assert!(coolant(&w, v).litres > ammonia(&w, v));
            // The same vessel, whole and never behind.
            let (mut control, mut control_sims) = (w.clone(), Sims::strict());
            control.vessels.get_mut(&v).unwrap().dirty = true;
            control_sims.sync(&mut control, &bodies());
            if lagging {
                sims.advance_some(&mut w, &bodies(), 300.0, &BTreeSet::new());
                control_sims.advance(&mut control, &bodies(), 300.0);
                assert!(coolant(&control, v).litres < coolant(&w, v).litres, "a step in the gap");
            }
            let truth = warm(&control, v);
            let dropped = *w.vessels[&v].part_ids().last().unwrap();
            let new = w.split(v, &[(vec![dropped], None)]).unwrap()[0];
            sims.sync(&mut w, &bodies());
            for id in [v, new] {
                assert_eq!(coolant(&w, id).litres, ammonia(&w, id), "vessel {id}, lagging: {lagging}");
            }
            assert!((warm(&w, v) - truth).abs() < 1e-9, "{} not {truth}, lagging: {lagging}", warm(&w, v));
            let ut = w.ut + 110.0;
            sims.advance(&mut w, &bodies(), ut);
            assert!(coolant(&w, v).litres > ammonia(&w, v));
            let before = warm(&w, v);
            switch(&mut w, v, false);
            sims.sync(&mut w, &bodies());
            assert_eq!(coolant(&w, v).litres, ammonia(&w, v));
            assert!((warm(&w, v) - before).abs() < 1e-9);
            assert_eq!(w.vessels[&v].parts.iter().find(|p| p.name == "evaporator").unwrap().devices.evaporator, 0.0);
        }
    }

    #[test]
    fn therm_7_a_vessel_that_comes_apart_while_its_simulation_is_behind_has_coolant_while_its_tanks_do() {
        // Boiling cools the last 20 L in a few minutes and then spends
        // nothing, but the mirror of a simulation 2000 s behind has them
        // boiled away.
        for destroyed in [false, true] {
            let (mut w, mut sims, v) = with_evaporator(0.0, 20.0);
            make_warm(&mut w, &mut sims, v, 1.0);
            sims.advance_some(&mut w, &bodies(), 2000.0, &BTreeSet::new());
            assert_eq!((sims.time_of(v), ammonia(&w, v)), (Some(0.0), 0.0), "behind");
            let lost = part(&w, v, "radiator").id;
            if destroyed {
                w.destroy_parts(v, &[lost]).unwrap();
            } else {
                w.split(v, &[(vec![lost], None)]).unwrap();
            }
            assert_eq!(w.vessels[&v].coolant, None);
            sims.sync(&mut w, &bodies());
            let left = ammonia(&w, v);
            assert!(left > 15.0, "{left} L");
            let c = coolant(&w, v);
            assert_eq!((c.litres, c.capacity_j), (left, left * held_per_litre()), "destroyed: {destroyed}");
            // How warm it was is not known, and no cooling is given away.
            assert_eq!(warm(&w, v), 1.0);
            // It is a store like any other: boiling cools it.
            let ut = w.ut + 100.0;
            sims.advance(&mut w, &bodies(), ut);
            assert!(warm(&w, v) < 1.0 && ammonia(&w, v) < left);
        }
    }

    #[test]
    fn therm_8_a_fuel_cell_does_not_run_for_an_evaporator() {
        // The RTG covers the core's load; the cell is switched on, and the
        // coolant is all warm, so that a radiator takes the cell's heat. Then
        // the RTG gives less than the load.
        use crate::power_tests::{coolant_tank, part as craft_part};
        for (electric, cell) in [(125.0, 0.0), (10.0, (30.0 - 10.0) / 50.0)] {
            for on in [false, true] {
                let reactants = ["Liquid Hydrogen", "Liquid Oxygen"].map(|r| catalog::TankDef::full(r.to_string(), 100.0, catalog::TIER_MLI));
                let craft = vec![
                    craft_part("probeCore", None),
                    craft_part("hotRtg", Some(0)),
                    craft_part("fuelCell", Some(0)),
                    craft_part("evaporator", Some(0)),
                    craft_part("radiator", Some(0)),
                    coolant_tank(0, 100.0, 100.0),
                    catalog::CraftPart { tanks: Some(reactants.to_vec()), ..craft_part("serviceTank", Some(0)) },
                ];
                let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
                redefine(&mut w, v, "hotRtg", |d| d.generator_watts = electric);
                part_mut(&mut w, v, "probeCore").battery = None;
                part_mut(&mut w, v, "fuelCell").fuel_cell_running = true;
                part_mut(&mut w, v, "evaporator").evaporator_on = on;
                let mut sims = Sims::strict();
                sims.sync(&mut w, &bodies());
                make_warm(&mut w, &mut sims, v, 1.0);
                assert!(part(&w, v, "fuelCell").fuel_cell_running, "switched on");
                assert_eq!(part(&w, v, "evaporator").devices.evaporator, if on { 1.0 } else { 0.0 });
                assert!((part(&w, v, "fuelCell").devices.fuel_cell - cell).abs() < 1e-9, "{electric} W, evaporator {on}: {}", part(&w, v, "fuelCell").devices.fuel_cell);
            }
        }
    }

    // ---- Fuel cells' heat (power.md POW-14) ---------------------------------

    fn cell_def() -> catalog::FuelCellDef {
        catalog::Catalog::builtin().part("fuelCell").unwrap().fuel_cell.clone().unwrap()
    }

    /// A core that draws `load` watts, with a flat battery or none, so that
    /// its fuel cell is on; a radiator of `radiator` watts (none at 0) and
    /// `litres` of ammonia.
    fn on_a_cell(load: f64, battery: bool, radiator: f64, litres: f64) -> (World, Sims, VesselId) {
        use crate::power_tests::{coolant_tank, part as craft_part};
        let reactants = ["Liquid Hydrogen", "Liquid Oxygen"].map(|r| catalog::TankDef::full(r.to_string(), 100.0, catalog::TIER_MLI));
        let craft = vec![
            craft_part("probeCore", None),
            craft_part("fuelCell", Some(0)),
            craft_part("radiator", Some(0)),
            catalog::CraftPart { tanks: Some(reactants.to_vec()), ..craft_part("serviceTank", Some(0)) },
            coolant_tank(0, 100.0, litres),
        ];
        let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
        let core = part_mut(&mut w, v, "probeCore");
        match battery {
            true => core.battery.as_mut().unwrap().level = Level::constant(0.0, 0.0),
            false => core.battery = None,
        }
        redefine(&mut w, v, "probeCore", |d| d.load_watts = load);
        redefine(&mut w, v, "radiator", |d| match radiator > 0.0 {
            true => d.radiator.as_mut().unwrap().vacuum_w = radiator,
            false => d.radiator = None,
        });
        let mut sims = Sims::strict();
        sims.sync(&mut w, &bodies());
        (w, sims, v)
    }

    /// The fuel cell's output as a share of its rating.
    fn cell_share(w: &World, v: VesselId) -> f64 {
        part(w, v, "fuelCell").devices.fuel_cell
    }

    #[test]
    fn pow_14_a_cell_gives_heat_in_proportion_to_its_output() {
        let cell = cell_def();
        for load in [0.0, 5.0, 20.0, 35.0, cell.watts] {
            let (w, _, v) = on_a_cell(load, false, 500.0, 0.0);
            assert!((cell_share(&w, v) - load / cell.watts).abs() < 1e-9, "{load} W: {}", cell_share(&w, v));
            let rejected = 500.0 * part(&w, v, "radiator").devices.radiator;
            assert!((rejected - cell.waste_heat_w * load / cell.watts).abs() < 1e-9, "{load} W: the radiator takes {rejected} W");
        }
    }

    #[test]
    fn pow_14_pow_24_a_cell_also_powers_the_pump_of_the_radiator_that_cools_it() {
        // With no battery to start either: the load is served whole, and the
        // cell gives it and the pump's draw for the cell's own heat.
        let cell = cell_def();
        for pump in [0.01, 0.1] {
            for load in [5.0, 20.0, 40.0] {
                let (mut w, mut sims, v) = on_a_cell(load, false, 500.0, 0.0);
                redefine(&mut w, v, "radiator", |d| d.radiator.as_mut().unwrap().pump_w_per_w = pump);
                sims.sync(&mut w, &bodies());
                assert_eq!(part(&w, v, "probeCore").devices.load, 1.0, "{load} W, pump {pump}");
                let (given, rejected) = (cell.watts * cell_share(&w, v), 500.0 * part(&w, v, "radiator").devices.radiator);
                assert!((rejected - cell.waste_heat_w * cell_share(&w, v)).abs() < 1e-9, "{load} W, pump {pump}: {rejected} W rejected");
                assert!((given - (load + pump * rejected)).abs() < 1e-9, "{load} W, pump {pump}: the cell gives {given} W");
            }
        }
    }

    #[test]
    fn a_cell_whose_heat_has_nowhere_to_go_is_turned_down() {
        // POW-14: to nothing with no cooling at all, and it burns nothing;
        // otherwise to the output whose heat the radiators take.
        let cell = cell_def();
        for share in [0.0, 0.25, 0.6, 1.0] {
            let (mut w, mut sims, v) = on_a_cell(cell.watts, false, share * cell.waste_heat_w, 0.0);
            assert!((cell_share(&w, v) - share).abs() < 1e-9, "{share}: {}", cell_share(&w, v));
            assert!((part(&w, v, "probeCore").devices.load - share).abs() < 1e-9);
            let (before, boiled) = (total(&w, v, "Liquid Hydrogen", 0.0), hydrogen_boiled(&w, v));
            sims.advance(&mut w, &bodies(), 1000.0);
            let burnt = before - total(&w, v, "Liquid Hydrogen", 1000.0) - 1000.0 * boiled;
            assert!((burnt - 1000.0 * share * cell.reactants[0].1).abs() < 1e-9, "{share}: {burnt} L");
        }
    }

    /// Litres of hydrogen a second that boil off.
    fn hydrogen_boiled(w: &World, v: VesselId) -> f64 {
        w.vessels[&v].parts.iter().flat_map(|p| &p.tanks).filter(|t| t.resource == "Liquid Hydrogen").map(|t| t.boiloff_rate).sum()
    }

    #[test]
    fn pow_14_a_cell_runs_on_cold_coolant_until_it_is_warm_and_then_on_the_radiators() {
        // For a load, and for a battery that is charging.
        let cell = cell_def();
        for battery in [false, true] {
            let load = if battery { 0.0 } else { cell.watts };
            let radiator = 0.2 * cell.waste_heat_w;
            let (mut w, mut sims, v) = on_a_cell(load, battery, radiator, 0.1);
            let full = 0.1 * held_per_litre() / (cell.waste_heat_w - radiator);
            assert!((cell_share(&w, v) - 1.0).abs() < 1e-9, "battery {battery}: {}", cell_share(&w, v));
            sims.advance(&mut w, &bodies(), full - 1e-3);
            assert!((cell_share(&w, v) - 1.0).abs() < 1e-9, "at full until the coolant is warm");
            assert!((warm(&w, v) - 1.0).abs() < 1e-4, "{}", warm(&w, v));
            sims.advance(&mut w, &bodies(), full + 1.0);
            assert!((cell_share(&w, v) - 0.2).abs() < 1e-9, "battery {battery}: {}", cell_share(&w, v));
            assert_eq!(warm(&w, v), 1.0);
        }
    }

    fn held_back(w: &World, v: VesselId) -> bool {
        part(w, v, "fuelCell").devices.fuel_cell_held_back
    }

    #[test]
    fn therm_6_a_cell_says_when_its_heat_is_what_holds_it_back() {
        let cell = cell_def();
        // For want of room it gives less than its load asks, or than a
        // battery would take; with room for all its heat it is not held back.
        for battery in [false, true] {
            for share in [0.0, 0.25, 0.6, 1.0] {
                let (w, _, v) = on_a_cell(if battery { 0.0 } else { cell.watts }, battery, share * cell.waste_heat_w, 0.0);
                assert_eq!(held_back(&w, v), share < 1.0, "battery {battery}, room for {share}: gives {}", cell_share(&w, v));
            }
        }
        // Turned down because no more is wanted, though the radiator is
        // just enough for that.
        for radiator in [0.4 * cell.waste_heat_w, 500.0] {
            let (w, _, v) = on_a_cell(0.4 * cell.watts, false, radiator, 0.0);
            assert!((cell_share(&w, v) - 0.4).abs() < 1e-9 && !held_back(&w, v), "{radiator} W");
        }
        // Coolant that is not yet warm has room, and one all warm none.
        let (mut w, mut sims, v) = on_a_cell(cell.watts, false, 0.2 * cell.waste_heat_w, 0.1);
        let full = 0.1 * held_per_litre() / (0.8 * cell.waste_heat_w);
        sims.advance(&mut w, &bodies(), full - 1e-3);
        assert!(!held_back(&w, v));
        let changes = sims.advance(&mut w, &bodies(), full + 1.0);
        let id = part(&w, v, "fuelCell").id;
        assert!(held_back(&w, v) && changes[&v].thermal.contains(&id) && changes[&v].power.contains(&id), "{changes:?}");
        // Told once, not at every advance.
        for k in 2..100 {
            let changes = sims.advance(&mut w, &bodies(), full + k as f64);
            assert!(!changes.contains_key(&v), "{changes:?}");
        }
        // And taken back when there is room again.
        part_mut(&mut w, v, "probeCore").battery = None;
        redefine(&mut w, v, "radiator", |d| d.radiator.as_mut().unwrap().vacuum_w = 500.0);
        let changes = sims.sync(&mut w, &bodies());
        assert!(!held_back(&w, v) && changes[&v].thermal.contains(&id) && changes[&v].power.contains(&id));
        // Told also when nothing else about the cell changes: it gives
        // nothing with a load to serve and nothing without one.
        let (mut w, _, v) = on_a_cell(0.0, false, 0.0, 0.0);
        redefine(&mut w, v, "probeCore", |d| d.test_load_watts = cell.watts);
        let mut sims = Sims::strict();
        sims.sync(&mut w, &bodies());
        let id = part(&w, v, "fuelCell").id;
        for wanted in [true, false] {
            part_mut(&mut w, v, "probeCore").test_load = wanted;
            w.vessels.get_mut(&v).unwrap().dirty = true;
            let changes = sims.sync(&mut w, &bodies());
            assert!(cell_share(&w, v) == 0.0 && held_back(&w, v) == wanted, "wanted {wanted}");
            assert!(changes[&v].thermal.contains(&id) && changes[&v].power.contains(&id), "{changes:?}");
        }
    }

    #[test]
    fn therm_6_a_cell_that_is_off_or_out_of_reactants_is_not_held_back_by_heat() {
        let cell = cell_def();
        // Off: its battery is full when the simulation starts.
        let (mut w, _, v) = on_a_cell(0.0, true, 0.0, 0.0);
        assert!(held_back(&w, v), "on, with nowhere for its heat");
        let core = part_mut(&mut w, v, "probeCore").battery.as_mut().unwrap();
        core.level = Level::constant(0.0, core.capacity);
        Sims::strict().sync(&mut w, &bodies());
        assert!(!part(&w, v, "fuelCell").fuel_cell_running && !held_back(&w, v));
        // With neither reactants nor cooling, the reactants are named.
        let (mut w, mut sims, v) = on_a_cell(cell.watts, false, 0.0, 0.0);
        assert!(held_back(&w, v));
        for p in &mut w.vessels.get_mut(&v).unwrap().parts {
            for t in &mut p.tanks {
                t.level = Level::constant(0.0, 0.0);
            }
            if let Some(m) = &mut p.manifold {
                m.level = Level::constant(0.0, 0.0);
            }
        }
        w.vessels.get_mut(&v).unwrap().revision += 1;
        sims.sync(&mut w, &bodies());
        assert!(part(&w, v, "fuelCell").fuel_cell_running && !held_back(&w, v));
    }

    #[test]
    fn therm_6_a_cell_is_held_back_by_heat_exactly_when_more_radiator_would_have_it_give_more() {
        // Whatever else is aboard: batteries, an RTG that covers the loads
        // or does not, a cooler that is itself short of room, an evaporator
        // on or off, with ammonia or without.
        use crate::power_tests::{coolant_tank, part as craft_part};
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let (mut held, mut free) = (0, 0);
        for run in 0..300 {
            let craft = vec![
                craft_part("probeCore", None),
                craft_part("fuelCell", Some(0)),
                craft_part("radiator", Some(0)),
                craft_part("cryoTank", Some(0)),
                craft_part("evaporator", Some(0)),
                craft_part("rtg", Some(0)),
                coolant_tank(0, 1.0, if random() < 0.7 { 0.0 } else { 1.0 }),
            ];
            let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
            let core = part_mut(&mut w, v, "probeCore");
            match (random() * 3.0) as usize {
                0 => core.battery = None,
                n => {
                    let b = core.battery.as_mut().unwrap();
                    b.level = Level::constant(0.0, if n == 1 { 0.0 } else { b.capacity });
                }
            }
            part_mut(&mut w, v, "cryoTank").tanks[0].cooling_stage = (random() * 2.0) as u32;
            without_radiator(&mut w, v, "cryoTank");
            part_mut(&mut w, v, "evaporator").evaporator_on = random() < 0.3;
            let (load, watts, room, warm) = (60.0 * random(), 80.0 * random() * (random() * 2.0).floor(), 40.0 * random(), random() < 0.5);
            redefine(&mut w, v, "probeCore", |d| d.load_watts = load);
            redefine(&mut w, v, "rtg", |d| (d.generator_watts, d.rtg_heat) = (watts, None));
            redefine(&mut w, v, "radiator", |d| d.radiator.as_mut().unwrap().vacuum_w = room);
            let vessel = w.vessels.get_mut(&v).unwrap();
            if let Some(c) = vessel.coolant.as_mut().filter(|_| warm) {
                c.cold = Level::constant(0.0, 0.0);
            }
            let mut roomy = w.clone();
            let mut sims = Sims::strict();
            sims.sync(&mut w, &bodies());
            redefine(&mut roomy, v, "radiator", |d| d.radiator.as_mut().unwrap().vacuum_w = 1.0e5);
            Sims::strict().sync(&mut roomy, &bodies());
            let more = cell_share(&roomy, v) > cell_share(&w, v) + 1e-6;
            assert_eq!(held_back(&w, v), more, "run {run}: gives {} and with room {}", cell_share(&w, v), cell_share(&roomy, v));
            assert!(!held_back(&roomy, v), "run {run}");
            *if more { &mut held } else { &mut free } += 1;
        }
        assert!(held > 30 && free > 30, "{held} held back, {free} not");
    }

    #[test]
    fn therm_5_short_of_cooling_avionics_outlast_coolers() {
        // A cooler and the avionics on a cell, with too few radiators for
        // the heat of both: first come the avionics, and the cooler has
        // cold only once they have all their power.
        use crate::power_tests::part as craft_part;
        let cell = cell_def();
        let avionics = 30.0 / cell.watts * cell.waste_heat_w;
        let mut last = 0.0;
        for room in [0.5 * avionics, avionics, avionics + 1.0, avionics + 2.0, 500.0] {
            let craft = vec![craft_part("probeCore", None), craft_part("fuelCell", Some(0)), craft_part("radiator", Some(0)), craft_part("cryoTank", Some(0))];
            let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
            part_mut(&mut w, v, "probeCore").battery = None;
            part_mut(&mut w, v, "cryoTank").tanks[0].cooling_stage = 1;
            without_radiator(&mut w, v, "cryoTank");
            redefine(&mut w, v, "radiator", |d| d.radiator.as_mut().unwrap().vacuum_w = room);
            let mut sims = Sims::strict();
            sims.sync(&mut w, &bodies());
            let load = part(&w, v, "probeCore").devices.load;
            let cooler = part(&w, v, "cryoTank").tanks[0].cooler_stages[0].activity;
            assert!((load - (room / avionics).min(1.0)).abs() < 1e-9, "{room} W: avionics at {load}");
            assert!(cooler < 1e-9 || load > 1.0 - 1e-9, "{room} W: the cooler runs at {cooler} with the avionics at {load}");
            assert!(cooler >= last, "{room} W: more room, no less cooling");
            if room > avionics + 0.5 && room < 500.0 {
                assert!(cooler > 0.0 && cooler < 1.0, "{room} W: the cooler has what is left: {cooler}");
                assert!((part(&w, v, "radiator").devices.radiator - 1.0).abs() < 1e-9, "every watt of room is used");
            }
            last = cooler;
        }
        assert!((last - 1.0).abs() < 1e-9, "with room for both, both run");
    }

    #[test]
    fn heat_is_conserved_with_and_without_coolant() {
        // THERM-1, THERM-7, THERM-8, POW-14: whatever is aboard and whatever is
        // switched, what is made less what is rejected and evaporated is
        // what the coolant and the RTGs come to hold, and the warmth that
        // leaves with the litres taken off at each step.
        use crate::power_tests::{coolant_tank, part as craft_part};
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let (mut warmed, mut without, mut stepped, mut dried, mut on_cells) = (0, 0, 0, 0, 0);
        for run in 0..40 {
            let mut craft = vec![craft_part("probeCore", None), craft_part("cryoTank", Some(0))];
            for _ in 0..1 + (random() * 3.0) as usize {
                craft.push(craft_part("hotRtg", Some(0)));
            }
            for _ in 0..(random() * 4.0) as usize {
                craft.push(craft_part("radiator", Some(0)));
            }
            for _ in 0..(random() * 3.0) as usize {
                let litres = 20.0 * random();
                craft.push(coolant_tank(0, 20.0, litres));
            }
            for _ in 0..(random() * 3.0) as usize {
                craft.push(craft_part("evaporator", Some(0)));
            }
            // Every other craft has fuel cells, on the cryogenic tank's
            // hydrogen and oxygen.
            for _ in 0..2 * (run % 2) {
                craft.push(craft_part("fuelCell", Some(0)));
            }
            let (mut w, v) = crate::power_tests::launch(catalog::Catalog::builtin(), craft, true);
            put_on_rails(&mut w, v);
            let mut sims = Sims::strict();
            sims.sync(&mut w, &bodies());
            let holds = |w: &World| -> f64 {
                let vessel = &w.vessels[&v];
                let coolant = vessel.coolant.map_or(0.0, |c| c.capacity_j - c.cold.at(w.ut, c.capacity_j));
                coolant + vessel.parts.iter().filter_map(|p| Some(p.rtg_heat?.at(w.ut, p.def()?.rtg_heat.as_ref()?.capacity_j()))).sum::<f64>()
            };
            // Watts put on the bus and taken off it; an RTG's own mass has
            // its waste heat in, and what it sheds and passes on out. What
            // it loses at its limit is not a flow of the mirror's: it is
            // left out by keeping each RTG on its way there.
            let net = |w: &World| -> f64 {
                w.vessels[&v]
                    .parts
                    .iter()
                    .map(|p| {
                        let d = p.def().unwrap();
                        let rtg = d.rtg_heat.as_ref().map_or(0.0, |h| {
                            h.waste_w(d.generator_watts) * catalog::rtg_decay(d.rtg_half_life.unwrap(), p.rtg_since.unwrap(), w.ut).0 - h.vacuum_rejection_w * p.devices.rtg_passive
                        });
                        let cooler: f64 = p.tanks.iter().map(|t| t.cooler_heat()).sum();
                        let cell = d.fuel_cell.as_ref().map_or(0.0, |c| c.waste_heat_w * p.devices.fuel_cell);
                        rtg + cooler + cell - d.radiator.as_ref().map_or(0.0, |r| r.vacuum_w) * p.devices.radiator - d.evaporator.map_or(0.0, |e| e.cooling_w) * p.devices.evaporator
                    })
                    .sum()
            };
            let evaporating = |w: &World| -> f64 { w.vessels[&v].parts.iter().filter_map(|p| Some(p.def()?.evaporator?.cooling_w * p.devices.evaporator)).sum() };
            // The warmth of what a step took off, the share held as it was.
            let taken = |was: Option<thermal::Coolant>, w: &World| -> f64 {
                let Some(was) = was else { return 0.0 };
                let left = w.vessels[&v].coolant.map_or(0.0, |c| c.litres);
                (was.capacity_j - was.cold.at(w.ut, was.capacity_j)) * (1.0 - left / was.litres)
            };
            let (start, mut flowed, mut moved) = (holds(&w), 0.0, 0.0);
            let (ammonia_at_start, mut evaporated) = (ammonia(&w, v), 0.0);
            if w.vessels[&v].coolant.is_none() {
                without += 1;
            }
            for _ in 0..4 {
                // Heat the radiators may or may not cope with; a mass so
                // great that no RTG reaches its limit.
                let vessel = w.vessels.get_mut(&v).unwrap();
                for p in vessel.parts.iter_mut().filter(|p| p.rtg_heat.is_some()) {
                    let mut def = (**p.def.as_ref().unwrap()).clone();
                    let h = def.rtg_heat.as_mut().unwrap();
                    h.thermal_w = 125.0 + 3000.0 * random();
                    h.vacuum_rejection_w = 1000.0 * random();
                    h.thermal_mass_j_per_k = 1.0e6;
                    p.def = Some(std::sync::Arc::new(def));
                }
                // More than the RTGs can power, or less.
                if let Some(core) = vessel.parts.iter_mut().find(|p| p.name == "probeCore" && run % 2 == 1) {
                    let mut def = (**core.def.as_ref().unwrap()).clone();
                    def.load_watts = 500.0 * random();
                    core.def = Some(std::sync::Arc::new(def));
                }
                for t in vessel.parts.iter_mut().flat_map(|p| &mut p.tanks) {
                    t.cooling_stage = if random() < 0.5 { 0 } else { t.cooling_max_stage() };
                }
                for p in vessel.parts.iter_mut().filter(|p| p.name == "evaporator") {
                    p.evaporator_on = random() < 0.6;
                }
                vessel.revision += 1;
                vessel.dirty = true;
                let was = vessel.coolant;
                sims.sync(&mut w, &bodies());
                flowed -= taken(was, &w);
                let end = w.ut + 5000.0 * random();
                while w.ut < end {
                    let from = w.ut;
                    let (watts, boiling, was) = (net(&w), evaporating(&w), w.vessels[&v].coolant);
                    let next = sims.next_event(v).unwrap_or(end).clamp(from + 1e-6, end);
                    sims.advance(&mut w, &bodies(), next);
                    flowed += watts * (next - from) - taken(was, &w);
                    evaporated += boiling * (next - from);
                    if let Some(was) = was {
                        match w.vessels[&v].coolant {
                            Some(c) if c.litres != was.litres => stepped += 1,
                            Some(_) => {}
                            None => dried += 1,
                        }
                    }
                    moved += watts.abs() * (next - from);
                    if w.vessels[&v].parts.iter().any(|p| p.devices.fuel_cell > 0.0) {
                        on_cells += 1;
                    }
                }
            }
            let gained = holds(&w) - start;
            assert!((gained - flowed).abs() <= 1e-6 * moved.max(1.0), "run {run}: {gained} J held, {flowed} J made and not rejected");
            let boiled = (ammonia_at_start - ammonia(&w, v)) * evaporated_per_litre();
            assert!((boiled - evaporated).abs() <= 1e-6 * evaporated.max(1.0), "run {run}: {boiled} J of ammonia for {evaporated} J of cooling");
            if w.vessels[&v].coolant.is_some_and(|c| thermal::warm_share(&c, w.ut) > 0.0) {
                warmed += 1;
            }
        }
        assert!(warmed > 0 && without > 0, "{warmed} runs warmed their coolant, {without} had none");
        assert!(stepped > 0 && dried > 0, "{stepped} steps, {dried} runs dry");
        assert!(on_cells > 0, "no fuel cell ran");
    }
}
