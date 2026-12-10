//! Resource simulation: one [`nova_solver::sim::Sim`] per vessel.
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
//! ## One simulation per vessel
//!
//! Vessels with no resource flow between them are independent (solver-spec
//! §5), so each has its own simulation and its own clock. That keeps a
//! structure change on one vessel from rebuilding the others, lets vessels
//! outside the physics bubble lag behind (architecture §6), and is what
//! lets cycle skipping work at all: it needs every periodic input of a
//! simulation to share one period, and two vessels in different orbits do
//! not. When comms couples vessels, the coupled ones will have to share a
//! simulation for as long as the coupling is active.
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
//! - An engine is a load in class 1 whose demand is the throttle; avionics
//!   are a load in class 0; an RTG and a solar panel are producers; a fuel
//!   cell is a producer that is curtailed before them. Boil-off is a class 0
//!   load on a private node of its tank, so that it drains that tank and no
//!   other; its demand is the fraction the cryocooler leaves.
//! - A solar panel's demand is bound to the vessel's sunlight condition,
//!   which a periodic schedule switches at shadow entry and exit while the
//!   vessel is on rails.
//! - A fuel cell is switched by watches on every battery (provisional: the
//!   time layer has no watch on a sum of stores); a battery's low-charge
//!   alarm is a pair of watches.
//!
//! Not modelled: cooler power draw, Isp against pressure, anything thermal,
//! decoupler crossfeed rules, pipe rate limits, eclipses by daughter bodies
//! (decision D9), the motion of the Sun's direction over a year.

use std::collections::{BTreeMap, BTreeSet};

use nova_sim::Ephemeris;
use nova_solver::gen::drain_rank_from_staging;
use nova_solver::sim::{
    Action, Cause, ConditionId, Direction, Event, Options, Remap, Sample, ScheduleId, Sim, SimError, WatchId,
};
use nova_solver::{Builder, NodeId, Problem, Process, ProcessId, ResourceId, Store, StoreId};

use crate::catalog::{self, ELECTRIC_CHARGE};
use crate::world::{Level, Orbit, PartId, Vessel, VesselId, World, NEVER_DISCARDED};

/// A boil-off rate below this, litres per second, is solver noise.
const RATE_EPS: f64 = 1e-9;
/// An activity this close to 0, 1 or its demand is that value.
const ACTIVITY_EPS: f64 = 1e-9;
/// Events one vessel may produce in one advance before the server stops and
/// carries on at the next frame: a bound on the work one frame can ask for.
/// A vessel that hits it lags behind the world's UT and catches up over the
/// following frames (architecture §6).
const MAX_EVENTS: u64 = 10_000;
/// Samples of an orbit taken to find where its shadow begins and ends.
const SHADOW_SAMPLES: usize = 720;

/// Fraction of the uncooled boil-off rate left at a cooling stage.
fn boiloff_factor(stage: u32, max_stage: u32) -> f64 {
    if stage == 0 {
        1.0
    } else if stage >= max_stage {
        0.0
    } else {
        0.25
    }
}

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
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.tanks.is_empty() && self.power.is_empty() && self.output.is_empty() && !self.summary
    }
}

pub type ChangeSet = BTreeMap<VesselId, Changes>;

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum StoreKey {
    Tank(PartId, usize),
    Battery(PartId),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum ProcessKey {
    Engine(PartId),
    Boiloff(PartId, usize),
    Avionics(PartId),
    Generator(PartId),
    Solar(PartId),
    FuelCell(PartId),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum WatchKey {
    CellStart { cell: PartId, battery: PartId },
    CellStop { cell: PartId, battery: PartId },
    LowRaise(PartId),
    LowClear(PartId),
}

/// A vessel as a solver problem, and which solver entity is which.
struct Layout {
    problem: Problem,
    stores: Vec<StoreKey>,
    /// With the process's rated flow where the mirror needs it (boil-off,
    /// litres per second).
    processes: Vec<(ProcessKey, f64)>,
    part_index: BTreeMap<PartId, usize>,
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
    /// The vessel's problem with store levels as the mirror has them at `ut`.
    fn build(vessel: &Vessel, ut: f64) -> Layout {
        let stage_of = vessel.discard_stages();
        let present: BTreeSet<i32> = stage_of.values().copied().collect();
        let events = vessel.stages.len();
        let rank_of = |stage: i32| -> i32 {
            if stage == NEVER_DISCARDED {
                drain_rank_from_staging(None, events)
            } else if (stage as usize) < events {
                drain_rank_from_staging(Some(events - 1 - stage as usize), events)
            } else {
                // Fired, waiting for the client to report the separation.
                1
            }
        };

        let mut b = Builder::new();
        let ec = b.resource(ELECTRIC_CHARGE);
        let bus = b.node_named(ec, "bus");
        let mut fluids = Fluids::default();
        let mut stores = Vec::new();
        let mut processes = Vec::new();
        let mut part_index = BTreeMap::new();

        for (pi, part) in vessel.parts.iter().enumerate() {
            part_index.insert(part.id, pi);
            let stage = stage_of.get(&part.id).copied().unwrap_or(NEVER_DISCARDED);
            let rank = rank_of(stage);
            // Marks naming the tank's own stage, or a stage this vessel
            // does not have, add nothing.
            let mut feeds: Vec<i32> =
                part.feeds.iter().copied().filter(|f| *f != stage && present.contains(f)).collect();
            feeds.sort_unstable();
            feeds.dedup();

            for (ti, tank) in part.tanks.iter().enumerate() {
                if !(tank.capacity > 0.0) || tank.resource == ELECTRIC_CHARGE {
                    continue;
                }
                let shared = fluids.tank(&mut b, stage, &feeds, &tank.resource);
                let store = Store::new(tank.level.at(ut, tank.capacity), tank.capacity)
                    .named(&format!("tank {}/{ti}", part.id))
                    .rank(rank);
                let per_second = catalog::resource(&tank.resource).map_or(0.0, |r| r.boiloff_per_second);
                let boiloff = per_second * tank.capacity;
                if boiloff > 0.0 {
                    let r = fluids.resource(&mut b, &tank.resource);
                    let own = b.node_named(r, &format!("tank {}/{ti}", part.id));
                    b.edge(own, shared);
                    b.store(own, store);
                    let demand = boiloff_factor(tank.cooling_stage, tank.cooling_max_stage());
                    b.process(Process::load(0).named("boiloff").demand(demand).input(own, boiloff));
                    processes.push((ProcessKey::Boiloff(part.id, ti), boiloff));
                } else {
                    b.store(shared, store);
                }
                stores.push(StoreKey::Tank(part.id, ti));
            }
            if let Some(battery) = part.battery.as_ref().filter(|x| x.capacity > 0.0) {
                let level = battery.level.at(ut, battery.capacity);
                b.store(bus, Store::new(level, battery.capacity).named(&format!("battery {}", part.id)).rank(rank));
                stores.push(StoreKey::Battery(part.id));
            }
            let Some(def) = part.def() else { continue };
            if def.load_watts > 0.0 {
                b.process(Process::load(0).named("avionics").input(bus, def.load_watts));
                processes.push((ProcessKey::Avionics(part.id), def.load_watts));
            }
            if def.generator_watts > 0.0 {
                b.process(Process::producer(0).named("generator").output(bus, def.generator_watts));
                processes.push((ProcessKey::Generator(part.id), def.generator_watts));
            }
            if def.solar_watts > 0.0 {
                b.process(Process::producer(0).named("solar").output(bus, def.solar_watts));
                processes.push((ProcessKey::Solar(part.id), def.solar_watts));
            }
            if let Some(cell) = &def.fuel_cell {
                let demand = if part.fuel_cell_running { 1.0 } else { 0.0 };
                let mut p = Process::producer(1).named("fuel cell").demand(demand).output(bus, cell.watts);
                for (name, flow) in cell.reactants {
                    p = p.input(fluids.stage(&mut b, stage, name), *flow);
                }
                b.process(p);
                processes.push((ProcessKey::FuelCell(part.id), cell.watts));
            }
            if let Some(engine) = &def.engine {
                let demand = if part.ignited { vessel.throttle.clamp(0.0, 1.0) } else { 0.0 };
                let mut p = Process::load(1).named("engine").demand(demand);
                for (name, flow) in engine.max_volume_flows() {
                    p = p.input(fluids.stage(&mut b, stage, name), flow);
                }
                b.process(p);
                processes.push((ProcessKey::Engine(part.id), 1.0));
            }
        }
        // The builder is not `build()`: an invalid problem is reported by the
        // simulation, not by a panic.
        Layout { problem: b.problem().clone(), stores, processes, part_index }
    }
}

/// When a vessel on rails is in shadow: from `sunset + k·period` to
/// `sunrise + k·period`, with `sunset < sunrise < sunset + period`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Daylight {
    pub period: f64,
    pub sunset: f64,
    pub sunrise: f64,
}

impl Daylight {
    pub fn lit(&self, ut: f64) -> bool {
        (ut - self.sunset).rem_euclid(self.period) >= self.sunrise - self.sunset
    }
}

/// Shadow entry and exit for a closed orbit, by the cylinder behind the
/// body being orbited. `None` when the orbit is never in shadow, is not a
/// closed orbit above the surface, or is about the star.
///
/// STUB: the direction to the star is taken at the orbit's epoch and held,
/// so the shadow does not move round the orbit over a year, and daughter
/// bodies do not occlude (decision D9). It depends on the orbit alone, so a
/// loaded world gets the same schedule the saved one had.
pub fn daylight(bodies: &Ephemeris, orbit: &Orbit) -> Option<Daylight> {
    let body = bodies.bodies().iter().find(|b| b.id.0 == orbit.body)?;
    body.parent?;
    let e = &orbit.elements;
    let period = e.period(body.mu);
    let closed = e.eccentricity >= 0.0 && e.eccentricity < 1.0 && period.is_finite() && period > 1.0;
    if !closed || !(e.periapsis() > body.radius) || !(e.epoch.abs() <= crate::core::MAX_UT) {
        return None;
    }
    let star = bodies.root(body.id);
    let to_star = bodies.body_position_absolute(star, e.epoch) - bodies.body_position_absolute(body.id, e.epoch);
    if !(to_star.norm() > 0.0) {
        return None;
    }
    let s = to_star.normalize();
    let dark = |t: f64| {
        let p = e.position_at(body.mu, t);
        let along = p.dot(s);
        along < 0.0 && p.norm_squared() - along * along < body.radius * body.radius
    };
    // The instant in (a, b) at which `dark` changes, given that it does.
    let crossing = |mut a: f64, mut b: f64| {
        let from = dark(a);
        for _ in 0..60 {
            let mid = 0.5 * (a + b);
            if dark(mid) == from {
                a = mid;
            } else {
                b = mid;
            }
        }
        b
    };
    let step = period / SHADOW_SAMPLES as f64;
    let at = |k: usize| e.epoch + k as f64 * step;
    let (mut sunset, mut sunrise) = (None, None);
    for k in 0..SHADOW_SAMPLES {
        match (dark(at(k)), dark(at(k + 1))) {
            (false, true) if sunset.is_none() => sunset = Some(crossing(at(k), at(k + 1))),
            (true, false) if sunrise.is_none() => sunrise = Some(crossing(at(k), at(k + 1))),
            _ => {}
        }
    }
    let (sunset, mut sunrise) = (sunset?, sunrise?);
    if sunrise < sunset {
        sunrise += period;
    }
    (sunrise > sunset && sunrise < sunset + period).then_some(Daylight { period, sunset, sunrise })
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

/// One vessel's simulation and the bookkeeping that ties it to the world.
struct VesselSim {
    sim: Sim,
    /// The vessel revision the layout was built from.
    revision: u64,
    layout: Layout,
    watches: BTreeMap<WatchKey, WatchId>,
    watch_keys: BTreeMap<usize, WatchKey>,
    sun: ConditionId,
    sun_schedules: Vec<ScheduleId>,
    /// The orbit the sunlight schedule was made for.
    orbit: Option<Orbit>,
    sun_set_up: bool,
}

impl VesselSim {
    fn start(
        vessel: &Vessel,
        ut: f64,
        bodies: &Ephemeris,
        options: Options,
        touched: &mut Touched,
    ) -> Result<VesselSim, SimError> {
        let layout = Layout::build(vessel, ut);
        let mut sim = Sim::with_options(&layout.problem, ut, options)?;
        let sun = sim.add_condition(1.0);
        let mut vs = VesselSim {
            sim,
            revision: vessel.revision,
            layout,
            watches: BTreeMap::new(),
            watch_keys: BTreeMap::new(),
            sun,
            sun_schedules: Vec::new(),
            orbit: None,
            sun_set_up: false,
        };
        vs.settle(vessel, bodies, touched)?;
        // Stores that were already on their way (a load, a split) carry on
        // from the segments the mirror holds.
        vs.adopt_mirror(vessel);
        *touched = Touched::everything();
        Ok(vs)
    }

    /// The vessel's part set or tree changed: rebuild the problem, carrying
    /// over everything that survives.
    fn restructure(&mut self, vessel: &Vessel, bodies: &Ephemeris, touched: &mut Touched) -> Result<(), SimError> {
        let layout = Layout::build(vessel, self.sim.time());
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
        self.revision = vessel.revision;
        self.settle(vessel, bodies, touched)?;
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
            };
            if let Some(level) = level {
                self.sim.adopt(StoreId(i), Sample { value: level.value, rate: level.rate, time: level.ut });
            }
        }
    }

    /// Everything that is derived from the vessel and registered with the
    /// simulation: bindings, watches, the sunlight schedule, demands.
    fn settle(&mut self, vessel: &Vessel, bodies: &Ephemeris, touched: &mut Touched) -> Result<(), SimError> {
        for (i, (key, _)) in self.layout.processes.iter().enumerate() {
            if matches!(key, ProcessKey::Solar(_)) {
                touched.note(&self.sim.bind(ProcessId(i), self.sun)?);
            }
        }
        self.sync_watches(vessel)?;
        self.sync_sun(vessel, bodies, touched)?;
        self.sync_demands(vessel, touched)
    }

    fn sync_watches(&mut self, vessel: &Vessel) -> Result<(), SimError> {
        let store_of: BTreeMap<StoreKey, usize> = self.layout.stores.iter().enumerate().map(|(i, k)| (*k, i)).collect();
        let mut wanted: BTreeMap<WatchKey, (StoreId, f64, Direction, Vec<Action>)> = BTreeMap::new();
        for part in &vessel.parts {
            let Some(battery) = &part.battery else { continue };
            let Some(store) = store_of.get(&StoreKey::Battery(part.id)).map(|i| StoreId(*i)) else { continue };
            let cap = battery.capacity;
            wanted.insert(WatchKey::LowRaise(part.id), (store, catalog::BATTERY_LOW * cap, Direction::Falling, vec![]));
            wanted.insert(WatchKey::LowClear(part.id), (store, catalog::BATTERY_OK * cap, Direction::Rising, vec![]));
            for (i, (key, _)) in self.layout.processes.iter().enumerate() {
                let ProcessKey::FuelCell(cell) = *key else { continue };
                let Some(def) = vessel.part(cell).and_then(|p| p.def()).and_then(|d| d.fuel_cell.as_ref()) else {
                    continue;
                };
                wanted.insert(
                    WatchKey::CellStart { cell, battery: part.id },
                    (store, def.start_below * cap, Direction::Falling, vec![Action::SetDemand(ProcessId(i), 1.0)]),
                );
                wanted.insert(
                    WatchKey::CellStop { cell, battery: part.id },
                    (store, def.stop_above * cap, Direction::Rising, vec![Action::SetDemand(ProcessId(i), 0.0)]),
                );
            }
        }
        let stale: Vec<WatchKey> = self.watches.keys().copied().filter(|k| !wanted.contains_key(k)).collect();
        for key in stale {
            if let Some(id) = self.watches.remove(&key) {
                self.sim.unwatch(id);
                self.watch_keys.remove(&id.0);
            }
        }
        for (key, (store, level, direction, actions)) in wanted {
            if !self.watches.contains_key(&key) {
                let id = self.sim.watch(store, level, direction, actions)?;
                self.watches.insert(key, id);
                self.watch_keys.insert(id.0, key);
            }
        }
        Ok(())
    }

    fn sync_sun(&mut self, vessel: &Vessel, bodies: &Ephemeris, touched: &mut Touched) -> Result<(), SimError> {
        if self.sun_set_up && self.orbit == vessel.orbit {
            return Ok(());
        }
        for id in std::mem::take(&mut self.sun_schedules) {
            self.sim.cancel(id);
        }
        self.orbit = vessel.orbit;
        self.sun_set_up = true;
        // STUB: a vessel that is not on rails is taken to be in sunlight.
        let cycle = vessel.orbit.as_ref().and_then(|o| daylight(bodies, o));
        let lit = match cycle {
            Some(d) => {
                self.sun_schedules = vec![
                    self.sim.schedule_periodic(d.sunset, d.period, Action::SetCondition(self.sun, 0.0))?,
                    self.sim.schedule_periodic(d.sunrise, d.period, Action::SetCondition(self.sun, 1.0))?,
                ];
                d.lit(self.sim.time())
            }
            None => true,
        };
        let value = if lit { 1.0 } else { 0.0 };
        if self.sim.condition(self.sun) != value {
            touched.note(&self.sim.set_condition(self.sun, value)?);
        }
        Ok(())
    }

    /// Bring the demands the player and the world set in line with the
    /// vessel. Fuel cells are left alone: their controller owns them.
    fn sync_demands(&mut self, vessel: &Vessel, touched: &mut Touched) -> Result<(), SimError> {
        for i in 0..self.layout.processes.len() {
            let wanted = match self.layout.processes[i].0 {
                ProcessKey::Engine(part) => {
                    if vessel.part(part).is_some_and(|p| p.ignited) {
                        vessel.throttle.clamp(0.0, 1.0)
                    } else {
                        0.0
                    }
                }
                ProcessKey::Boiloff(part, ti) => vessel
                    .part(part)
                    .and_then(|p| p.tanks.get(ti))
                    .map_or(0.0, |t| boiloff_factor(t.cooling_stage, t.cooling_max_stage())),
                ProcessKey::Avionics(_) | ProcessKey::Generator(_) | ProcessKey::Solar(_) => 1.0,
                ProcessKey::FuelCell(_) => continue,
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
        for w in &touched.watches {
            let (part, low) = match self.watch_keys.get(w) {
                Some(WatchKey::LowRaise(part)) => (*part, true),
                Some(WatchKey::LowClear(part)) => (*part, false),
                _ => continue,
            };
            if let Some(battery) = vessel.part_mut(part).and_then(|p| p.battery.as_mut()) {
                if battery.low != low {
                    battery.low = low;
                    changes.power.insert(part);
                }
            }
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
                    let Some(battery) = self.part_mut(vessel, part).and_then(|p| p.battery.as_mut()) else { continue };
                    if battery.level != level {
                        battery.level = level;
                        changes.power.insert(part);
                    }
                }
            }
        }

        let processes: Box<dyn Iterator<Item = usize>> = if touched.all {
            Box::new(0..self.layout.processes.len())
        } else {
            Box::new(touched.processes.iter().copied())
        };
        let snap = |a: f64| {
            if a < ACTIVITY_EPS {
                0.0
            } else if (a - 1.0).abs() < ACTIVITY_EPS {
                1.0
            } else {
                a
            }
        };
        for i in processes {
            let Some(&(key, rated)) = self.layout.processes.get(i) else { continue };
            let id = ProcessId(i);
            let activity = self.sim.activity(id);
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
                ProcessKey::Boiloff(part, ti) => {
                    let rate = activity * rated;
                    let rate = if rate < RATE_EPS { 0.0 } else { rate };
                    let Some(tank) = self.part_mut(vessel, part).and_then(|p| p.tanks.get_mut(ti)) else { continue };
                    if tank.boiloff_rate != rate {
                        tank.boiloff_rate = rate;
                        changes.tanks.insert(part);
                    }
                }
                ProcessKey::Avionics(part) | ProcessKey::Generator(part) | ProcessKey::Solar(part) | ProcessKey::FuelCell(part) => {
                    let running = self.sim.setpoint(id) > 0.0;
                    let Some(p) = self.part_mut(vessel, part) else { continue };
                    let mut devices = p.devices;
                    match key {
                        ProcessKey::Avionics(_) => devices.load = snap(activity),
                        ProcessKey::Generator(_) => devices.generator = snap(activity),
                        ProcessKey::Solar(_) => devices.solar = snap(activity),
                        _ => devices.fuel_cell = snap(activity),
                    }
                    let cell_changed = matches!(key, ProcessKey::FuelCell(_)) && p.fuel_cell_running != running;
                    if cell_changed {
                        p.fuel_cell_running = running;
                    }
                    if p.devices != devices || cell_changed {
                        p.devices = devices;
                        changes.power.insert(part);
                    }
                }
            }
        }

        let sunlit = self.sim.condition(self.sun) > 0.0;
        if vessel.sunlit != sunlit {
            vessel.sunlit = sunlit;
            for (key, _) in &self.layout.processes {
                if let ProcessKey::Solar(part) = key {
                    changes.power.insert(*part);
                }
            }
        }
    }

    fn part_mut<'a>(&self, vessel: &'a mut Vessel, part: PartId) -> Option<&'a mut crate::world::Part> {
        let p = vessel.parts.get_mut(*self.layout.part_index.get(&part)?)?;
        (p.id == part).then_some(p)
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
        part.thrust_fraction = 0.0;
        part.devices = Default::default();
        changes.tanks.insert(part.id);
        changes.power.insert(part.id);
        changes.output.insert(part.id);
    }
    vessel.fault = Some(reason);
    changes.summary = true;
}

/// Every vessel's simulation.
pub struct Sims {
    sims: BTreeMap<VesselId, VesselSim>,
    /// Vessels whose simulation failed, with the revision it failed at. They
    /// are tried again when their structure changes.
    failed: BTreeMap<VesselId, u64>,
    options: Options,
}

impl Default for Sims {
    fn default() -> Self {
        Sims::new()
    }
}

impl Sims {
    pub fn new() -> Self {
        Sims { sims: BTreeMap::new(), failed: BTreeMap::new(), options: options() }
    }

    /// Forget every simulation: the world was replaced. The next
    /// [`Sims::sync`] builds them again from the world.
    pub fn clear(&mut self) {
        self.sims.clear();
        self.failed.clear();
    }

    /// The UT every running simulation has reached, if any is running.
    pub fn simulated_through(&self) -> Option<f64> {
        self.sims.values().map(|s| s.sim.time()).min_by(f64::total_cmp)
    }

    /// The time of the next resource event on any vessel, for tests and
    /// diagnostics.
    pub fn next_event(&self, vessel: VesselId) -> Option<f64> {
        self.sims.get(&vessel)?.sim.next_event_time()
    }

    /// Events processed, periods skipped and solver calls, summed over the
    /// simulations that exist now.
    pub fn stats(&self) -> (u64, u64, u64) {
        self.sims.values().fold((0, 0, 0), |a, s| {
            let st = s.sim.stats();
            (a.0 + st.events, a.1 + st.skipped_periods, a.2 + st.solves)
        })
    }

    fn fail(&mut self, vessel: &mut Vessel, ut: f64, error: &SimError, changes: &mut Changes) {
        self.sims.remove(&vessel.id);
        self.failed.insert(vessel.id, vessel.revision);
        freeze(vessel, ut, format!("resource simulation stopped: {error}"), changes);
    }

    /// Bring every simulation in line with the world at its current UT:
    /// start the ones that are missing, rebuild the ones whose vessel
    /// changed structure, and apply changed demands and orbits. Clears
    /// `dirty`.
    pub fn sync(&mut self, world: &mut World, bodies: &Ephemeris) -> ChangeSet {
        let ut = world.ut;
        self.sims.retain(|id, _| world.vessels.contains_key(id));
        self.failed.retain(|id, _| world.vessels.contains_key(id));
        let mut out = ChangeSet::new();
        for vessel in world.vessels.values_mut() {
            let mut changes = Changes::default();
            let mut touched = Touched::default();
            let dirty = std::mem::take(&mut vessel.dirty);
            let result = match self.sims.get_mut(&vessel.id) {
                None if self.failed.get(&vessel.id) == Some(&vessel.revision) => continue,
                None => VesselSim::start(vessel, ut, bodies, self.options, &mut touched).map(|vs| {
                    self.sims.insert(vessel.id, vs);
                    self.failed.remove(&vessel.id);
                    if vessel.fault.take().is_some() {
                        changes.summary = true;
                    }
                }),
                Some(vs) if vs.revision != vessel.revision => vs.restructure(vessel, bodies, &mut touched),
                Some(vs) if dirty => {
                    vs.sync_sun(vessel, bodies, &mut touched).and_then(|()| vs.sync_demands(vessel, &mut touched))
                }
                Some(_) => continue,
            };
            match result {
                Ok(()) => {
                    if let Some(vs) = self.sims.get(&vessel.id) {
                        vs.refresh(vessel, &touched, &mut changes);
                    }
                }
                Err(e) => self.fail(vessel, ut, &e, &mut changes),
            }
            if !changes.is_empty() {
                out.insert(vessel.id, changes);
            }
        }
        out
    }

    /// Advance every simulation to `ut` and move the world's clock there.
    pub fn advance(&mut self, world: &mut World, ut: f64) -> ChangeSet {
        let mut out = ChangeSet::new();
        let ids: Vec<VesselId> = self.sims.keys().copied().collect();
        for id in ids {
            let (Some(vs), Some(vessel)) = (self.sims.get_mut(&id), world.vessels.get_mut(&id)) else { continue };
            if !(ut > vs.sim.time()) {
                continue;
            }
            let mut touched = Touched::default();
            let mut changes = Changes::default();
            let result = vs.sim.advance_with(ut, &mut |e| touched.note(e));
            vs.refresh(vessel, &touched, &mut changes);
            match result {
                Ok(_) => {}
                Err(SimError::EventLimit { time, events }) => {
                    // The state is valid at `time`; the vessel lags and
                    // carries on at the next frame.
                    log::debug!(target: "resources", "vessel {id}: {events} resource events in one advance; simulated to UT {time} of {ut}");
                }
                Err(e) => {
                    let at = vs.sim.time();
                    self.fail(vessel, at, &e, &mut changes);
                }
            }
            if !changes.is_empty() {
                out.insert(id, changes);
            }
        }
        world.ut = ut;
        out
    }

    /// Make the next solve on `vessel` fail, to exercise the failure path.
    #[doc(hidden)]
    pub fn fail_next_solve(&mut self, vessel: VesselId) {
        if let Some(vs) = self.sims.get_mut(&vessel) {
            vs.sim.fail_next_solve();
        }
    }
}

#[cfg(test)]
impl Sims {
    /// Switch cycle skipping on or off for the simulations that exist now.
    fn set_cycle_skipping(&mut self, on: bool) {
        for vs in self.sims.values_mut() {
            let o = Options { cycle_skipping: on, ..*vs.sim.options() };
            vs.sim.set_options(o);
        }
    }

    /// With the oracle as fallback a failure of the fast solver alone is
    /// not a failure of the simulation. This switches the fallback off.
    fn strict() -> Sims {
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
                    assert!((t.level.rate + 2000.0 * 5.0e-6).abs() < 1e-12);
                    assert_eq!(t.boiloff_rate, -t.level.rate);
                } else {
                    assert_eq!(t.level.rate, 0.0, "{}", t.resource);
                }
            }
        }
        // The RTG is curtailed to what the avionics take: 30 of its 40 W.
        assert_eq!(part(&w, v, "probeCore").devices.load, 1.0);
        assert!((part(&w, v, "rtg").devices.generator - 0.75).abs() < 1e-9);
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
        assert!((tank.mass(0.0).rate + def.max_mass_flow()).abs() < 1e-9);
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
            let changes = sims.advance(&mut w, ut);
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
        assert!(sims.advance(&mut w, 539.0).is_empty());
        let changes = sims.advance(&mut w, 541.0);
        let b = w.vessels[&v].parts[0].battery.clone().unwrap();
        assert!(b.low, "the alarm is raised");
        assert_eq!((b.level.ut, b.level.value), (540.0, 1800.0), "at exactly the threshold, at the instant it was crossed");
        assert_eq!(changes[&v].power.len(), 1);
        assert!(changes[&v].tanks.is_empty() && changes[&v].output.is_empty());
        sims.advance(&mut w, 1000.0);
        let core = &w.vessels[&v].parts[0];
        let b = core.battery.as_ref().unwrap();
        assert_eq!((b.level.value, b.level.rate, b.low), (0.0, 0.0, true));
        assert!((b.level.ut - 600.0).abs() < 1e-9);
        assert_eq!(core.devices.load, 0.0, "the avionics are starved");

        // With a generator and a half-empty battery: +10 W until full.
        let (mut w, v) = launched("two-stage");
        w.vessels.get_mut(&v).unwrap().parts[0].battery.as_mut().unwrap().level = Level::constant(0.0, 9_000.0);
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        assert!((w.vessels[&v].parts[0].battery.as_ref().unwrap().level.rate - 10.0).abs() < 1e-9);
        sims.advance(&mut w, 2000.0);
        let b = w.vessels[&v].parts[0].battery.as_ref().unwrap();
        assert_eq!((b.level.value, b.level.rate), (18_000.0, 0.0));
        assert!((b.level.ut - 900.0).abs() < 1e-9);
    }

    #[test]
    fn cooling_reduces_boil_off_and_the_level_is_continuous_across_the_change() {
        let (mut w, mut sims, v) = running("two-stage");
        sims.advance(&mut w, 50.0);
        let before = total(&w, v, "Liquid Hydrogen", 50.0);
        let cryo = part(&w, v, "cryoTank").id;
        let lh2 = &mut part_mut(&mut w, v, "cryoTank").tanks[0];
        assert_eq!(lh2.cooling_max_stage(), 1);
        lh2.cooling_stage = 1;
        w.vessels.get_mut(&v).unwrap().dirty = true;
        let changes = sims.sync(&mut w, &bodies());
        assert_eq!(changes[&v].tanks, BTreeSet::from([cryo]));
        assert!((total(&w, v, "Liquid Hydrogen", 50.0) - before).abs() < 1e-12);
        let lh2 = &part(&w, v, "cryoTank").tanks[0];
        assert_eq!((lh2.level.rate, lh2.boiloff_rate), (0.0, 0.0));
    }

    #[test]
    fn throttle_scales_consumption_linearly() {
        let (mut w, mut sims, v) = running("two-stage");
        ignite(&mut w, v, "boosterEngine", 1.0);
        sims.sync(&mut w, &bodies());
        let full = part(&w, v, "boosterTank").mass(0.0).rate;
        ignite(&mut w, v, "boosterEngine", 0.25);
        sims.sync(&mut w, &bodies());
        let quarter = part(&w, v, "boosterTank").mass(0.0).rate;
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
        let layout = Layout::build(vessel, 0.0);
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
    fn a_fired_decoupler_still_divides_the_vessel_until_the_split_is_reported() {
        let (mut w, v) = launched("two-stage");
        let before = w.vessels[&v].discard_stages();
        {
            let vessel = w.vessels.get_mut(&v).unwrap();
            vessel.stages.remove(0); // booster ignition
            assert_eq!(vessel.discard_stages(), before, "stage numbers do not move when a stage fires");
            let fired = vessel.stages.remove(0); // the decoupler
            vessel.part_mut(fired[0]).unwrap().fired = true;
            assert_eq!(vessel.discard_stages(), before);
        }
        // Without the flag the two halves would be one stage, and the
        // booster engine would reach the upper stage's oxygen.
        let vessel = w.vessels.get_mut(&v).unwrap();
        vessel.parts.iter_mut().for_each(|p| p.fired = false);
        assert!(vessel.discard_stages().values().all(|s| *s == NEVER_DISCARDED));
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
        sims.advance(&mut w, dry + 1.0);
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
        sims.advance(&mut w, 1350.0 / rp1 + 1.0);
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
        sims.advance(&mut w, 10.0);
        let before = w.vessels[&v].clone();
        let mass_before: f64 = w.vessels[&v].mass(10.0);

        // The RTG is knocked off. Tanks and engine are unaffected: their
        // segments are the same to the bit and nothing is reported for them.
        let rtg = part(&w, v, "rtg").id;
        w.destroy_part(v, rtg).unwrap();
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
        assert_eq!((b.level.ut, b.level.value, b.level.rate), (10.0, 18_000.0, -30.0));
        assert!((w.vessels[&v].mass(10.0) - (mass_before - 80.0)).abs() < 1e-9);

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
        sims.advance(&mut w, 20.0);
        assert!((total(&w, debris, "RP-1", 20.0) - (1350.0 - 20.0 * rp1)).abs() < 1e-9);
    }

    // ---- Sunlight, the fuel cell and long spans ----------------------------

    #[test]
    fn daylight_is_the_cylinder_shadow_of_the_body_being_orbited() {
        let d = daylight(&bodies(), &low_orbit()).unwrap();
        let period = std::f64::consts::TAU * (700_000.0f64.powi(3) / KERBIN_MU).sqrt();
        assert!((d.period - period).abs() < 1e-9);
        let night = period * (KERBIN_RADIUS / 700_000.0).asin() / std::f64::consts::PI;
        assert!(((d.sunrise - d.sunset) - night).abs() < 1e-3, "{d:?} against a night of {night}");
        assert!(d.lit(d.sunset - 1.0) && !d.lit(d.sunset + 1.0) && !d.lit(d.sunrise - 1.0) && d.lit(d.sunrise + 1.0));
        assert!(!d.lit(d.sunset + 1.0 + 4000.0 * d.period));

        // Too high for the shadow to matter is not the case anywhere on an
        // equatorial orbit; an escape trajectory, a sub-surface orbit, an
        // orbit about the star and an unknown body have no cycle.
        let with = |f: &dyn Fn(&mut Orbit)| {
            let mut o = low_orbit();
            f(&mut o);
            daylight(&bodies(), &o)
        };
        assert!(with(&|o| o.elements.eccentricity = 1.5).is_none());
        assert!(with(&|o| o.elements.semi_major_axis = 500_000.0).is_none());
        assert!(with(&|o| o.body = 0).is_none());
        assert!(with(&|o| o.body = 99).is_none());
        assert!(with(&|o| o.elements.semi_major_axis = f64::NAN).is_none());
    }

    /// `power-sat` in low orbit with its cryocooler on, and the shadow
    /// cycle of its third orbit (by when the battery has seen a whole day).
    fn satellite() -> (World, Sims, VesselId, Daylight) {
        let (mut w, v) = launched("power-sat");
        part_mut(&mut w, v, "cryoTank").tanks[0].cooling_stage = 1;
        put_on_rails(&mut w, v);
        let mut sims = Sims::new();
        sims.sync(&mut w, &bodies());
        let d = daylight(&bodies(), &low_orbit()).unwrap();
        let d = Daylight { sunset: d.sunset + 2.0 * d.period, sunrise: d.sunrise + 2.0 * d.period, ..d };
        (w, sims, v, d)
    }

    #[test]
    fn the_fuel_cell_carries_the_battery_through_the_night_on_its_controller() {
        let (mut w, mut sims, v, d) = satellite();
        let battery = |w: &World| part(w, v, "probeCore").battery.clone().unwrap();
        let cell = |w: &World| (part(w, v, "fuelCell").fuel_cell_running, part(w, v, "fuelCell").devices.fuel_cell);
        // Late in the day: the battery is full and the panel is curtailed to
        // the 30 W the avionics take.
        sims.advance(&mut w, d.sunset - 1.0);
        assert!(w.vessels[&v].sunlit);
        assert_eq!(battery(&w).level.value, 18_000.0);
        assert!((part(&w, v, "solarPanel").devices.solar - 0.5).abs() < 1e-9);
        assert_eq!(cell(&w), (false, 0.0));

        let lh2_at_sunset = total(&w, v, "Liquid Hydrogen", w.ut);

        // Sunset: 30 W from the battery.
        sims.advance(&mut w, d.sunset + 1.0);
        assert!(!w.vessels[&v].sunlit);
        assert_eq!(part(&w, v, "solarPanel").devices.solar, 0.0);
        let b = battery(&w);
        assert!((b.level.ut - d.sunset).abs() < 1e-9 && (b.level.rate + 30.0).abs() < 1e-9);

        // At 20% the controller starts the cell: 50 W against 30 W.
        let start = d.sunset + 0.8 * 18_000.0 / 30.0;
        assert!(start < d.sunrise, "the night is long enough to need the cell");
        assert!((sims.next_event(v).unwrap() - start).abs() < 1e-6);
        sims.advance(&mut w, start + 1.0);
        let b = battery(&w);
        assert_eq!(b.level.value, 0.2 * 18_000.0, "exactly at the threshold");
        assert!((b.level.rate - 20.0).abs() < 1e-9);
        assert_eq!(cell(&w), (true, 1.0));
        assert!(!b.low, "the alarm level is never reached");
        let lh2 = &part(&w, v, "cryoTank").tanks[0];
        assert!((lh2.level.rate + 1.25e-5).abs() < 1e-12, "the cell burns hydrogen");

        // Sunrise: panel and cell together until 80%, then the cell stops.
        sims.advance(&mut w, d.sunrise + 1.0);
        assert!((battery(&w).level.rate - 80.0).abs() < 1e-9);
        let at_sunrise = 3600.0 + 20.0 * (d.sunrise - start);
        let stop = d.sunrise + (0.8 * 18_000.0 - at_sunrise) / 80.0;
        sims.advance(&mut w, stop + 1.0);
        let b = battery(&w);
        assert_eq!(b.level.value, 0.8 * 18_000.0);
        assert!((b.level.ut - stop).abs() < 1e-6 && (b.level.rate - 30.0).abs() < 1e-9);
        assert_eq!(cell(&w), (false, 0.0));
        assert_eq!(part(&w, v, "cryoTank").tanks[0].level.rate, 0.0);
        // Hydrogen burned: the cell's rate for exactly the time it ran.
        let burned = lh2_at_sunset - total(&w, v, "Liquid Hydrogen", w.ut);
        assert!((burned - 1.25e-5 * (stop - start)).abs() < 1e-9);
    }

    #[test]
    fn a_long_span_is_skipped_in_whole_orbits_and_equals_event_by_event_simulation() {
        let (mut skipped, mut sims_a, v, d) = satellite();
        let (mut plain, mut sims_b, _, _) = satellite();
        sims_b.set_cycle_skipping(false);
        let end = 300.25 * d.period;
        sims_a.advance(&mut skipped, end);
        sims_b.advance(&mut plain, end);
        let (events_a, periods_a, _) = sims_a.stats();
        let (events_b, periods_b, _) = sims_b.stats();
        assert!(periods_a > 290 && events_a < 100, "{events_a} events, {periods_a} orbits skipped");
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
        sims_ref.advance(&mut reference, end);
        sims.advance(&mut w, end);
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
            sims.advance(&mut w, end);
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
                let d = daylight(&bodies(), &low_orbit()).unwrap();
                (d.sunset + 500.0, d.sunset + 6.3 * d.period)
            } else {
                sims.sync(&mut w, &bodies());
                ignite(&mut w, v, "boosterEngine", 0.7);
                (save_at, end)
            };
            sims.sync(&mut w, &bodies());
            sims.advance(&mut w, save_at);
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
                let a = sims.advance(&mut w, ut);
                let b = loaded_sims.advance(&mut loaded, ut);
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
        sims.advance(&mut w, 5.0);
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
        assert!(sims.advance(&mut w, 50.0).is_empty());
        assert!(sims.sync(&mut w, &bodies()).is_empty());
        assert_eq!(total(&w, v, "RP-1", 50.0), rp1_at_failure);

        // A structure change builds a new simulation from what is left.
        let rtg = part(&w, v, "rtg").id;
        w.destroy_part(v, rtg).unwrap();
        let changes = sims.sync(&mut w, &bodies());
        assert!(w.vessels[&v].fault.is_none());
        assert!(changes[&v].summary);
        assert_eq!(part(&w, v, "boosterEngine").thrust_fraction, 0.5);
        sims.advance(&mut w, 60.0);
        assert!(total(&w, v, "RP-1", 60.0) < rp1_at_failure);
    }
}
