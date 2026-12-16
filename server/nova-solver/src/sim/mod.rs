//! Time (spec §6): a problem advanced from event to event on
//! [`crate::fast::Solver`].
//!
//! ## What the simulation is
//!
//! Between events every rate is constant (§6.1). Each store therefore has a
//! *segment*: an anchor time, the level at the anchor, and a discharge and a
//! charge rate. Its level at any time is `level + (charge − discharge)·(t −
//! anchor)`, evaluated when read. Nothing is stepped: advancing the clock
//! over a span with no event changes no stored number, so simulating to `T`
//! in one call and in a thousand calls leaves bit-identical state (invariant
//! 12).
//!
//! An *instant* is a time at which something happens. [`Sim`] finds the next
//! one, moves the clock exactly there, applies everything that is due,
//! re-solves the blocks that are affected, and re-anchors the segments whose
//! rates changed. What is due at an instant:
//!
//! - a store reaches empty or full: its level is set to exactly `0` or
//!   exactly its capacity (§6.2). Nothing but the forecast decides this;
//! - a watched level is crossed ([`Sim::watch`]): the store is set to
//!   exactly that level and the watch's actions are applied. Hysteresis
//!   controllers and hazards are watches. A watch on the total of several
//!   stores ([`Sim::watch_total`]) fires on the sum and sets nothing;
//! - a scheduled action falls due ([`Sim::schedule`],
//!   [`Sim::schedule_periodic`]): a demand, an external condition such as
//!   sunlight, a link capacity;
//! - a trajectory (§6.3) has moved its process's demand by more than its
//!   tolerance, or reached its clamp ([`Sim::drive`]).
//!
//! ## Time
//!
//! Time is `f64` seconds and absolute. Every forecast is computed from its
//! segment's anchor (`anchor + level / rate`), every periodic action from
//! `first + k·period` with an integer `k`, every trajectory from its own
//! anchor. No time is a running sum of steps, so error does not accumulate:
//! an event time is good to a few units in the last place of the absolute
//! time (4e-9 s after one year, 4e-8 s after ten).
//!
//! Events closer together than [`window`] (1 ns plus that rounding) are one
//! instant: a store forecast to empty within the window of the instant
//! being processed is emptied in it. This is a tolerance on *time*, not on
//! whether a store is alive; the amount it misplaces is at most a rate
//! times the window and is reported in [`Stats::snapped`].
//!
//! ## Why this cannot stall
//!
//! - *Zero-length steps.* After an instant at `t`, everything forecast at or
//!   before `t + window` has been applied, so the next instant is later than
//!   `t + window`. Time strictly increases.
//! - *Spinning inside an instant.* An instant is processed in rounds (apply
//!   what is due, re-solve, look again). Levels do not move within an
//!   instant, so a round can only add stores to the set that sits on a
//!   boundary, fire a watch that has not fired in this instant, or consume a
//!   scheduled action. The number of rounds is bounded by the number of
//!   stores, watches and drivers. If the bound is ever exceeded the
//!   simulation fails with [`SimError::Stalled`]; it is not forced on.
//! - *A store oscillating between empty and not empty.* A store on a
//!   boundary whose inflow equals its outflow has net rate zero and simply
//!   stays; rates below the solver's own accuracy are zero
//!   ([`RATE_NOISE`]), so rounding cannot lift it off. A store on a
//!   boundary with a net rate *inward* leaves it, and leaving is not an
//!   event, because it changes nothing. The argument: let `S0` be the
//!   solution while the store is empty and suppose `S0` charges it; let
//!   `S1` be the solution once it may also discharge. `S0` is feasible for
//!   the second problem. If `S1` discharged the store, a mix of mostly `S0`
//!   and a little `S1`, with the store's small discharge cancelled against
//!   its charge, would be feasible for the *first* problem — and since each
//!   rule of spec §4 prefers `S1` to `S0` on the larger feasible set and
//!   the rules are of max-min kind (a mix with something better is
//!   better), it would beat `S0` there. So `S1` does not discharge the
//!   store, is feasible for the first problem, and equals `S0`. This is an
//!   argument, not a machine-checked proof; the randomised tests check its
//!   consequence directly (the rates in force equal a fresh solve at
//!   arbitrary times). If it ever failed, the effect would be a short-lived
//!   wrong split after an unrelated event, corrected by the store's next
//!   emptying, not a stall: the solver is only told that a store has left
//!   a boundary the next time its block is solved for another reason.
//! - *Zeno.* Infinitely many events in finite time would have to be at
//!   least a window apart, so they show up as an enormous but finite event
//!   count; [`Options::max_events`] turns that into
//!   [`SimError::EventLimit`], with the state valid at the time reached.
//!
//! ## Failure (§6.6)
//!
//! Every operation returns `Result`. After a failed solve the simulation is
//! *failed*: the clock and levels are those of the instant that failed, and
//! every later call returns the same error until [`Sim::rebuild`] replaces
//! the problem. It never continues on stale rates.
//!
//! ## What a reader gets
//!
//! At any time: [`Sim::level`], [`Sim::rate`], [`Sim::activity`],
//! [`Sim::time_to_empty`], [`Sim::time_to_full`], [`Sim::next_event_time`].
//! Each instant produces an [`Event`] listing exactly the stores whose
//! segment changed — as `(level, rates)` at the event's time, which with the
//! time is the `(value, rate, timestamp)` triple a client interpolates from
//! — and the processes whose activity or demand changed.
//!
//! ## Long spans (§6.5)
//!
//! See [`cycle`] for cycle skipping, switched on by [`Options::cycle_skipping`].

pub mod cycle;
pub mod trajectory;

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::time::{Duration, Instant};

use crate::fast::{Solver, Totals};
use crate::model::*;
pub use trajectory::{Change, ChangeKind, Tolerance, Trajectory};

/// Events closer than this, in seconds, are one instant.
pub const TIME_RESOLUTION: f64 = 1e-9;

/// The span after `t` that is treated as "at `t`": [`TIME_RESOLUTION`] plus
/// the rounding of an absolute time of that size.
pub fn window(t: f64) -> f64 {
    TIME_RESOLUTION + 8.0 * f64::EPSILON * t.abs()
}

/// Two rates this close (relative) are the same rate: the segment is not
/// re-anchored and no change is reported.
const SAME_RATE: f64 = 1e-12;

/// A store rate below this fraction of its resource's flow scale
/// ([`Problem::flow_scales`]) is zero. The solver's activities are good to
/// about `1e-9` in those units ([`crate::oracle::LP_TOL`]), and the
/// imbalance that leaves at a node is handed to a store as a rate of that
/// size. Left in, it would lift an empty store off zero by rounding alone.
pub const RATE_NOISE: f64 = 1e-9;

/// How closely a saved segment must describe a store's current line for
/// [`Sim::adopt`] to take it: relative for the rate, a fraction of capacity
/// for the level. This is the solver's accuracy, not the time layer's.
pub const ADOPT_MATCH: f64 = 1e-9;

fn differs(a: f64, b: f64) -> bool {
    a != b && (a - b).abs() > SAME_RATE * a.abs().max(b.abs())
}

macro_rules! sim_id {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub usize);
    };
}
sim_id!(
    /// An external condition: a factor on the demand of the processes bound
    /// to it (sunlight on solar arrays, a link being up).
    ConditionId
);
sim_id!(
    /// A watched level on a store.
    WatchId
);
sim_id!(
    /// A scheduled action.
    ScheduleId
);

/// Why a simulation call produced no result.
#[derive(Clone, Debug, PartialEq)]
pub enum SimError {
    /// The solver failed at `time` (spec §6.6). The simulation stays failed
    /// until [`Sim::rebuild`].
    Solve { time: f64, error: String },
    /// An instant did not reach a fixed point within its bound. Not expected
    /// to be possible; reported rather than forced past.
    Stalled { time: f64, rounds: usize },
    /// More than [`Options::max_events`] events in one call. The state is
    /// valid at `time`; calling again continues.
    EventLimit { time: f64, events: u64 },
    /// A bad argument. The simulation is unchanged.
    Invalid(String),
}

impl std::fmt::Display for SimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SimError::Solve { time, error } => write!(f, "solve failed at t={time}: {error}"),
            SimError::Stalled { time, rounds } => {
                write!(f, "no fixed point at t={time} after {rounds} rounds")
            }
            SimError::EventLimit { time, events } => {
                write!(f, "{events} events in one call, stopped at t={time}")
            }
            SimError::Invalid(s) => write!(f, "invalid request: {s}"),
        }
    }
}
impl std::error::Error for SimError {}

fn invalid<T>(s: impl Into<String>) -> Result<T, SimError> {
    Err(SimError::Invalid(s.into()))
}

/// A trajectory feeding one process's demand: `demand = max(0, offset +
/// gain·value)`, re-solved when the value has moved by `tolerance`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Drive {
    pub trajectory: Trajectory,
    pub offset: f64,
    pub gain: f64,
    pub tolerance: Tolerance,
}

impl Drive {
    /// Demand equal to the trajectory's value.
    pub fn new(trajectory: Trajectory, tolerance: Tolerance) -> Self {
        Drive { trajectory, offset: 0.0, gain: 1.0, tolerance }
    }
    /// Demand `offset + gain·value`.
    pub fn affine(mut self, offset: f64, gain: f64) -> Self {
        self.offset = offset;
        self.gain = gain;
        self
    }
    fn demand(&self, value: f64) -> f64 {
        (self.offset + self.gain * value).max(0.0)
    }
}

/// A change to the problem, applied now ([`Sim::apply`]), at a time
/// ([`Sim::schedule`]) or when a level is crossed ([`Sim::watch`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Set a process's demand setpoint. Ends any trajectory driving it.
    SetDemand(ProcessId, f64),
    /// Set an external condition; every bound process's demand becomes
    /// `setpoint × value`.
    SetCondition(ConditionId, f64),
    /// Set an activity limit's maximum (a link's capacity).
    SetLimit(LimitId, f64),
    /// Start a trajectory driving a process's demand setpoint, replacing any
    /// already driving it.
    Drive(ProcessId, Drive),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Fires when the level comes down to the watched level.
    Falling,
    /// Fires when the level comes up to the watched level.
    Rising,
}

/// What happened at an instant.
#[derive(Clone, Debug, PartialEq)]
pub enum Cause {
    /// The first solve of a new or rebuilt simulation.
    Started,
    StoreEmpty(StoreId),
    StoreFull(StoreId),
    /// A watched level was reached.
    Threshold { watch: WatchId, store: StoreId },
    Scheduled(ScheduleId),
    /// A trajectory handed its process a new demand.
    Trajectory { process: ProcessId, kind: ChangeKind },
    /// A direct call ([`Sim::apply`], [`Sim::set_level`]).
    External,
    /// Whole periods were skipped (§6.5). The event's stores are those
    /// whose level moved over the skipped span.
    CycleSkip { periods: u64, period: f64 },
}

/// A store's new segment: from the event's time, `level` changing at
/// `charge − discharge`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct StoreChange {
    pub store: StoreId,
    pub level: f64,
    pub discharge: f64,
    pub charge: f64,
}

impl StoreChange {
    pub fn rate(&self) -> f64 {
        self.charge - self.discharge
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ProcessChange {
    pub process: ProcessId,
    pub demand: f64,
    pub activity: f64,
}

/// One instant: when, why, and exactly what changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub time: f64,
    pub causes: Vec<Cause>,
    /// Stores whose rates changed or whose level was set, in id order.
    pub stores: Vec<StoreChange>,
    /// Processes whose activity or demand changed, in id order.
    pub processes: Vec<ProcessChange>,
}

/// `(value, rate, timestamp)`: what a client needs to interpolate a store.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Sample {
    pub value: f64,
    pub rate: f64,
    pub time: f64,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Options {
    /// Skip whole periods when the pattern repeats (§6.5).
    pub cycle_skipping: bool,
    /// Fail a single advance call after this many events.
    pub max_events: Option<u64>,
    /// Time the three phases of each event into [`Stats`].
    pub profile: bool,
    /// Options of the underlying solver. With `fallback` off, a failure of
    /// the fast path is a failure of the simulation instead of a silent
    /// hand-over to the oracle.
    pub solver: crate::fast::Options,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            cycle_skipping: false,
            max_events: Some(100_000_000),
            profile: false,
            solver: crate::fast::Options::default(),
        }
    }
}

/// Counters since the simulation was built.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Instants processed.
    pub events: u64,
    /// Solver calls (an instant may need none, or more than one round).
    pub solves: u64,
    /// Periods passed over by cycle skipping, and the number of skips.
    pub skipped_periods: u64,
    pub skips: u64,
    /// Periods simulated in full while looking for a repeating pattern.
    pub recorded_periods: u64,
    /// The largest amount of time by which a store event was moved to
    /// coincide with the instant being processed, in seconds.
    pub snapped: f64,
    /// With [`Options::profile`]: finding the next event; applying what is
    /// due and updating segments; solving.
    pub time_forecast: Duration,
    pub time_update: Duration,
    pub time_solve: Duration,
}

/// What one advance call did.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Advance {
    pub events: u64,
    pub skipped_periods: u64,
}

/// Old ids to new ids across [`Sim::rebuild`]. `None` means the entity is
/// gone; watches, schedules and trajectories that refer to it are dropped.
#[derive(Clone, Debug, PartialEq)]
pub struct Remap {
    pub stores: Vec<Option<StoreId>>,
    pub processes: Vec<Option<ProcessId>>,
    pub limits: Vec<Option<LimitId>>,
}

impl Remap {
    /// Every entity keeps its id (same structure, or entities only added at
    /// the end).
    pub fn identity(old: &Problem) -> Self {
        Remap {
            stores: (0..old.stores.len()).map(|i| Some(StoreId(i))).collect(),
            processes: (0..old.processes.len()).map(|i| Some(ProcessId(i))).collect(),
            limits: (0..old.limits.len()).map(|i| Some(LimitId(i))).collect(),
        }
    }
    fn action(&self, a: &Action) -> Option<Action> {
        Some(match a {
            Action::SetDemand(p, d) => Action::SetDemand((*self.processes.get(p.0)?)?, *d),
            Action::SetCondition(c, v) => Action::SetCondition(*c, *v),
            Action::SetLimit(l, m) => Action::SetLimit((*self.limits.get(l.0)?)?, *m),
            Action::Drive(p, d) => Action::Drive((*self.processes.get(p.0)?)?, *d),
        })
    }
}

#[derive(Copy, Clone, Debug)]
struct Seg {
    t0: f64,
    level: f64,
    discharge: f64,
    charge: f64,
}

impl Seg {
    fn net(&self) -> f64 {
        self.charge - self.discharge
    }
}

#[derive(Clone, Debug)]
struct Condition {
    value: f64,
    members: Vec<usize>,
}

#[derive(Clone, Debug)]
struct Watch {
    /// The store watched; for a watch on a total, the first of its members.
    store: usize,
    /// A watch on the total level of several stores ([`Sim::watch_total`]):
    /// every member, `store` among them. Empty for a watch on one store.
    members: Vec<usize>,
    level: f64,
    direction: Direction,
    actions: Vec<Action>,
    due: f64,
    alive: bool,
    /// A watch on a total has fired and the total has not yet turned away
    /// from its level. (A watch on one store needs no flag: the store is
    /// set to exactly the level, and is not forecast to reach it again
    /// until it has moved away.)
    spent: bool,
}

#[derive(Clone, Debug)]
struct Driver {
    process: usize,
    drive: Drive,
    held: f64,
    next: Option<Change>,
}

#[derive(Clone, Debug)]
enum When {
    Once(f64),
    Periodic { first: f64, period: f64, k: u64 },
}

#[derive(Clone, Debug)]
struct Sched {
    action: Action,
    when: When,
    alive: bool,
}

impl Sched {
    fn time(&self) -> f64 {
        match self.when {
            When::Once(t) => t,
            When::Periodic { first, period, k } => first + k as f64 * period,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
struct Entry {
    time: f64,
    id: usize,
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Entry {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.time.total_cmp(&other.time).then(self.id.cmp(&other.id))
    }
}

const NONE: usize = usize::MAX;

/// What one instant has touched so far.
#[derive(Default)]
struct Touched {
    causes: Vec<Cause>,
    stores: Vec<usize>,
    processes: Vec<usize>,
}

/// A problem moving through time. See the [module notes](self).
pub struct Sim {
    solver: Solver,
    options: Options,
    now: f64,
    failed: Option<SimError>,

    seg: Vec<Seg>,
    cap: Vec<f64>,
    vent: Vec<bool>,
    vented: Vec<f64>,
    /// Forecast time of each store's next empty or full.
    due: Vec<f64>,
    block_of_store: Vec<usize>,
    stores_of_block: Vec<Vec<usize>>,
    watches_of_store: Vec<Vec<usize>>,

    /// Demand setpoint of each process, before its condition.
    base: Vec<f64>,
    cond_of: Vec<usize>,
    activity: Vec<f64>,

    conditions: Vec<Condition>,
    watches: Vec<Watch>,
    drivers: Vec<Driver>,
    schedules: Vec<Sched>,
    heap: BinaryHeap<Reverse<Entry>>,

    block_dirty: Vec<bool>,
    dirty_blocks: Vec<usize>,
    need_solve: bool,
    stats: Stats,
    rec: Option<cycle::Recorder>,
}

/// What the simulation holds now, for a person reading it (the server's
/// debug channel): the clock, each store's level and rate, each process's
/// activity, and what is pending. Reads only.
impl std::fmt::Debug for Sim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        struct Stores<'a>(&'a Sim);
        impl std::fmt::Debug for Stores<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let sim = self.0;
                let problem = sim.solver.problem();
                let mut list = f.debug_list();
                for i in 0..sim.seg.len() {
                    let name = problem.stores.get(i).map_or("", |s| s.name.as_str());
                    list.entry(&format_args!(
                        "{i} {name:?}: level {} of {}, rate {}{}",
                        sim.level_at_unchecked(i, sim.now),
                        sim.cap[i],
                        if sim.vent[i] { 0.0 } else { sim.seg[i].net() },
                        if sim.vent[i] { format!(", vent (taken {})", sim.vented(StoreId(i))) } else { String::new() }
                    ));
                }
                list.finish()
            }
        }
        struct Processes<'a>(&'a Sim);
        impl std::fmt::Debug for Processes<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let sim = self.0;
                let problem = sim.solver.problem();
                let mut list = f.debug_list();
                for (i, p) in problem.processes.iter().enumerate() {
                    list.entry(&format_args!(
                        "{i} {:?}: activity {} of demand {} (setpoint {})",
                        p.name,
                        sim.activity.get(i).copied().unwrap_or(f64::NAN),
                        p.demand,
                        sim.base.get(i).copied().unwrap_or(f64::NAN)
                    ));
                }
                list.finish()
            }
        }
        f.debug_struct("Sim")
            .field("now", &self.now)
            .field("failed", &self.failed)
            .field("next_event", &self.next_event_time())
            .field("stores", &Stores(self))
            .field("processes", &Processes(self))
            .field("conditions", &self.conditions.iter().map(|c| c.value).collect::<Vec<_>>())
            .field("watches", &self.watches.len())
            .field("drivers", &self.drivers.len())
            .field("schedules", &self.schedules.len())
            .field("queued", &self.heap.len())
            .field("stats", &self.stats)
            .finish_non_exhaustive()
    }
}

impl Sim {
    /// Start a simulation of `problem` at time `t0`.
    pub fn new(problem: &Problem, t0: f64) -> Result<Sim, SimError> {
        Self::with_options(problem, t0, Options::default())
    }

    pub fn with_options(problem: &Problem, t0: f64, options: Options) -> Result<Sim, SimError> {
        if !t0.is_finite() {
            return invalid(format!("start time {t0}"));
        }
        problem.validate().map_err(|e| SimError::Invalid(e.to_string()))?;
        let solver = Solver::with_options(problem, options.solver);
        let mut sim = Sim {
            solver,
            options,
            now: t0,
            failed: None,
            seg: Vec::new(),
            cap: Vec::new(),
            vent: Vec::new(),
            vented: Vec::new(),
            due: Vec::new(),
            block_of_store: Vec::new(),
            stores_of_block: Vec::new(),
            watches_of_store: Vec::new(),
            base: problem.processes.iter().map(|p| p.demand).collect(),
            cond_of: vec![NONE; problem.processes.len()],
            activity: vec![0.0; problem.processes.len()],
            conditions: Vec::new(),
            watches: Vec::new(),
            drivers: Vec::new(),
            schedules: Vec::new(),
            heap: BinaryHeap::new(),
            block_dirty: Vec::new(),
            dirty_blocks: Vec::new(),
            need_solve: true,
            stats: Stats::default(),
            rec: None,
        };
        sim.index_stores();
        sim.instant(t0, Touched { causes: vec![Cause::Started], ..Touched::default() })?;
        Ok(sim)
    }

    /// Per-store arrays from the solver's problem.
    fn index_stores(&mut self) {
        let problem = self.solver.problem();
        let ns = problem.stores.len();
        self.seg = problem
            .stores
            .iter()
            .map(|s| Seg { t0: self.now, level: s.level, discharge: 0.0, charge: 0.0 })
            .collect();
        self.cap = problem.stores.iter().map(|s| s.capacity).collect();
        self.vent = problem.stores.iter().map(|s| s.vent).collect();
        self.vented = vec![0.0; ns];
        self.due = vec![f64::INFINITY; ns];
        self.block_of_store =
            (0..ns).map(|i| self.solver.block_of_store(StoreId(i)).unwrap_or(NONE)).collect();
        self.stores_of_block = vec![Vec::new(); self.solver.blocks()];
        for (i, &b) in self.block_of_store.iter().enumerate() {
            if b != NONE {
                self.stores_of_block[b].push(i);
            }
        }
        self.watches_of_store = vec![Vec::new(); ns];
        self.block_dirty = vec![false; self.solver.blocks()];
        self.dirty_blocks.clear();
    }

    // -----------------------------------------------------------------
    // Reading
    // -----------------------------------------------------------------

    /// The current time.
    pub fn time(&self) -> f64 {
        self.now
    }
    pub fn options(&self) -> &Options {
        &self.options
    }
    pub fn set_options(&mut self, options: Options) {
        self.options = options;
    }
    pub fn stats(&self) -> &Stats {
        &self.stats
    }
    /// The solver's own counters (fallbacks to the oracle, rebuilds).
    pub fn solver_totals(&self) -> &Totals {
        self.solver.totals()
    }
    /// What the solver's most recent solve did (blocks, LPs, flows).
    pub fn solver_stats(&self) -> &crate::fast::Stats {
        self.solver.stats()
    }
    /// Make the next solve's fast path fail, to exercise the failure path.
    #[doc(hidden)]
    pub fn fail_next_solve(&mut self) {
        self.solver.fail_next_solve();
    }
    /// The error that stopped the simulation, if it is failed.
    pub fn failure(&self) -> Option<&SimError> {
        self.failed.as_ref()
    }
    pub fn stores(&self) -> usize {
        self.seg.len()
    }
    pub fn processes(&self) -> usize {
        self.base.len()
    }

    fn level_at_unchecked(&self, i: usize, t: f64) -> f64 {
        let s = &self.seg[i];
        if self.vent[i] {
            return 0.0;
        }
        let net = s.net();
        if net == 0.0 {
            s.level
        } else {
            (s.level + net * (t - s.t0)).clamp(0.0, self.cap[i])
        }
    }

    /// A store's level now.
    pub fn level(&self, store: StoreId) -> f64 {
        self.level_at_unchecked(store.0, self.now)
    }
    /// A store's level at `t`, at current rates. Exact for `t` between now
    /// and [`Sim::next_event_time`]; beyond that it is an extrapolation.
    pub fn level_at(&self, store: StoreId, t: f64) -> f64 {
        self.level_at_unchecked(store.0, t)
    }
    /// Net rate of change of a store's level.
    pub fn rate(&self, store: StoreId) -> f64 {
        if self.vent[store.0] {
            0.0
        } else {
            self.seg[store.0].net()
        }
    }
    pub fn discharge(&self, store: StoreId) -> f64 {
        self.seg[store.0].discharge
    }
    pub fn charge(&self, store: StoreId) -> f64 {
        self.seg[store.0].charge
    }
    /// The store's segment as `(value, rate, timestamp)`.
    pub fn sample(&self, store: StoreId) -> Sample {
        let s = &self.seg[store.0];
        Sample { value: s.level, rate: self.rate(store), time: s.t0 }
    }
    /// Total a vent has taken so far. Zero for a store that is not a vent.
    pub fn vented(&self, store: StoreId) -> f64 {
        let s = &self.seg[store.0];
        if self.vent[store.0] {
            self.vented[store.0] + s.charge * (self.now - s.t0)
        } else {
            0.0
        }
    }
    pub fn activity(&self, process: ProcessId) -> f64 {
        self.activity[process.0]
    }
    /// The demand the flow problem currently holds for a process (setpoint
    /// times condition).
    pub fn demand(&self, process: ProcessId) -> f64 {
        self.solver.problem().processes[process.0].demand
    }
    /// The process's demand setpoint, before its condition.
    pub fn setpoint(&self, process: ProcessId) -> f64 {
        self.base[process.0]
    }
    pub fn condition(&self, condition: ConditionId) -> f64 {
        self.conditions[condition.0].value
    }
    /// Seconds until the store is empty at current rates; `None` if it is
    /// not draining.
    pub fn time_to_empty(&self, store: StoreId) -> Option<f64> {
        let s = &self.seg[store.0];
        let net = self.rate(store);
        (net < 0.0).then(|| (s.t0 + s.level / -net - self.now).max(0.0))
    }
    /// Seconds until the store is full at current rates; `None` if it is not
    /// filling.
    pub fn time_to_full(&self, store: StoreId) -> Option<f64> {
        let s = &self.seg[store.0];
        let net = self.rate(store);
        (net > 0.0).then(|| (s.t0 + (self.cap[store.0] - s.level) / net - self.now).max(0.0))
    }
    /// The trajectory driving a process, and the value the flow problem
    /// holds for it. Evaluate the trajectory at any time for the true value.
    pub fn driver(&self, process: ProcessId) -> Option<(Trajectory, f64)> {
        self.drivers.iter().find(|d| d.process == process.0).map(|d| (d.drive.trajectory, d.held))
    }

    /// The time of the next instant, if anything is pending.
    pub fn next_event_time(&self) -> Option<f64> {
        let t = self.next_time();
        t.is_finite().then_some(t.max(self.now))
    }

    fn next_time(&self) -> f64 {
        let mut t = f64::INFINITY;
        for &d in &self.due {
            t = t.min(d);
        }
        for w in &self.watches {
            t = t.min(w.due);
        }
        for d in &self.drivers {
            if let Some(c) = d.next {
                t = t.min(c.time);
            }
        }
        if let Some(Reverse(e)) = self.heap.peek() {
            t = t.min(e.time);
        }
        t
    }

    /// The problem as it stands now: current levels and demands. Vents are
    /// empty. The starting point for a structural change ([`Sim::rebuild`]).
    pub fn problem_now(&self) -> Problem {
        let mut p = self.solver.problem().clone();
        for (i, s) in p.stores.iter_mut().enumerate() {
            s.level = self.level_at_unchecked(i, self.now);
        }
        p
    }

    // -----------------------------------------------------------------
    // Setting up
    // -----------------------------------------------------------------

    /// A new external condition with the given starting value.
    pub fn add_condition(&mut self, value: f64) -> ConditionId {
        self.conditions.push(Condition { value, members: Vec::new() });
        ConditionId(self.conditions.len() - 1)
    }

    /// Make a process's demand `setpoint × condition`. Takes effect at once.
    pub fn bind(&mut self, process: ProcessId, condition: ConditionId) -> Result<Event, SimError> {
        self.check()?;
        if process.0 >= self.base.len() || condition.0 >= self.conditions.len() {
            return invalid("bind: no such process or condition");
        }
        let old = self.cond_of[process.0];
        if old != NONE {
            self.conditions[old].members.retain(|&p| p != process.0);
        }
        self.cond_of[process.0] = condition.0;
        self.conditions[condition.0].members.push(process.0);
        let mut touched = Touched { causes: vec![Cause::External], ..Touched::default() };
        self.refresh_demand(process.0, &mut touched);
        self.instant(self.now, touched)
    }

    /// Watch a level on a store. When the level reaches `level` moving in
    /// `direction`, the store is set to exactly `level`, the instant's
    /// [`Event`] carries [`Cause::Threshold`], and `actions` are applied
    /// before the re-solve. A watch fires again only after the level has
    /// moved away and come back.
    pub fn watch(
        &mut self,
        store: StoreId,
        level: f64,
        direction: Direction,
        actions: Vec<Action>,
    ) -> Result<WatchId, SimError> {
        if store.0 >= self.seg.len() || !level.is_finite() {
            return invalid("watch: no such store, or a level that is not finite");
        }
        for a in &actions {
            self.check_action(a)?;
        }
        let id = self.watches.len();
        self.watches.push(Watch {
            store: store.0,
            members: Vec::new(),
            level,
            direction,
            actions,
            due: f64::INFINITY,
            alive: true,
            spent: false,
        });
        self.watches_of_store[store.0].push(id);
        self.refresh_due(store.0);
        Ok(WatchId(id))
    }

    /// Watch the total level of several stores of one resource: when the
    /// sum of their levels reaches `level` moving in `direction`, the
    /// instant's [`Event`] carries [`Cause::Threshold`] (naming the first
    /// member) and `actions` are applied before the re-solve. A fuel cell
    /// that starts when a vessel's batteries together fall to a fifth of
    /// what they hold (spec §9 question 16).
    ///
    /// Unlike [`Sim::watch`] no store is set to anything: the total is a
    /// sum, and which member would carry the difference is not defined.
    /// The instant is exact to the time resolution, so the total is off its
    /// level by at most its rate times [`window`]. The watch fires again
    /// only after the total has turned back from its level (for a falling
    /// watch: after it has been rising).
    ///
    /// Members are distinct, not vents. With one member this is the same
    /// as [`Sim::watch`] but for the setting of the store.
    pub fn watch_total(
        &mut self,
        stores: &[StoreId],
        level: f64,
        direction: Direction,
        actions: Vec<Action>,
    ) -> Result<WatchId, SimError> {
        let mut members: Vec<usize> = stores.iter().map(|s| s.0).collect();
        members.sort_unstable();
        members.dedup();
        if members.is_empty()
            || members.len() != stores.len()
            || members.iter().any(|&i| i >= self.seg.len() || self.vent[i])
            || !level.is_finite()
        {
            return invalid("watch_total: no stores, a store twice, no such store, a vent, or a level that is not finite");
        }
        let resource = self.solver.problem().resource_of_store(StoreId(members[0]));
        if members.iter().any(|&i| self.solver.problem().resource_of_store(StoreId(i)) != resource) {
            return invalid("watch_total: stores of different resources");
        }
        for a in &actions {
            self.check_action(a)?;
        }
        let id = self.watches.len();
        self.watches.push(Watch {
            store: members[0],
            members: members.clone(),
            level,
            direction,
            actions,
            due: f64::INFINITY,
            alive: true,
            spent: false,
        });
        for &i in &members {
            self.watches_of_store[i].push(id);
        }
        self.refresh_total(id);
        Ok(WatchId(id))
    }

    /// The total level of a watch's members at `t`, and its rate.
    fn total_at(&self, members: &[usize], t: f64) -> (f64, f64) {
        let mut level = 0.0;
        let mut net = 0.0;
        for &i in members {
            level += self.level_at_unchecked(i, t);
            net += self.seg[i].net();
        }
        (level, net)
    }

    /// Forecast a watch on a total from its members' segments.
    fn refresh_total(&mut self, w: usize) {
        let watch = &self.watches[w];
        if !watch.alive {
            self.watches[w].due = f64::INFINITY;
            return;
        }
        // From the latest anchor among the members: every member is on its
        // segment from there on, and nothing is extrapolated backwards.
        let t = watch.members.iter().map(|&i| self.seg[i].t0).fold(f64::NEG_INFINITY, f64::max);
        let (total, net) = self.total_at(&watch.members, t);
        let (level, direction, spent) = (watch.level, watch.direction, watch.spent);
        let turned = match direction {
            Direction::Falling => net > 0.0,
            Direction::Rising => net < 0.0,
        };
        let spent = spent && !turned;
        let due = if spent {
            f64::INFINITY
        } else {
            match direction {
                Direction::Falling if net < 0.0 && total > level => t + (total - level) / -net,
                Direction::Rising if net > 0.0 && total < level => t + (level - total) / net,
                _ => f64::INFINITY,
            }
        };
        let watch = &mut self.watches[w];
        watch.spent = spent;
        watch.due = due;
    }

    pub fn unwatch(&mut self, watch: WatchId) {
        if let Some(w) = self.watches.get_mut(watch.0) {
            w.alive = false;
            w.due = f64::INFINITY;
        }
    }

    /// A two-level controller: when `store` falls to `low`, `process` gets
    /// demand `on`; when it rises to `high`, demand `off`. (A fuel cell that
    /// starts below 20% battery and stops above 80%.) The process's current
    /// demand is left as it is.
    pub fn hysteresis(
        &mut self,
        store: StoreId,
        low: f64,
        high: f64,
        process: ProcessId,
        on: f64,
        off: f64,
    ) -> Result<[WatchId; 2], SimError> {
        if !(low < high) {
            return invalid("hysteresis: low must be below high");
        }
        let a = self.watch(store, low, Direction::Falling, vec![Action::SetDemand(process, on)])?;
        let b = self.watch(store, high, Direction::Rising, vec![Action::SetDemand(process, off)])?;
        Ok([a, b])
    }

    /// Apply `action` at time `at` (not before now).
    pub fn schedule(&mut self, at: f64, action: Action) -> Result<ScheduleId, SimError> {
        if !(at >= self.now) || !at.is_finite() {
            return invalid(format!("schedule at {at}, before now ({})", self.now));
        }
        self.check_action(&action)?;
        Ok(self.push_schedule(Sched { action, when: When::Once(at), alive: true }))
    }

    /// Apply `action` at `first`, `first + period`, `first + 2·period`, …
    /// Each time is computed as `first + k·period`, not by adding. `first`
    /// may be in the past; the occurrences before now are skipped.
    pub fn schedule_periodic(
        &mut self,
        first: f64,
        period: f64,
        action: Action,
    ) -> Result<ScheduleId, SimError> {
        if !first.is_finite() || !period.is_finite() || !(period > 4.0 * window(self.now.abs() + period)) {
            return invalid(format!("periodic schedule with first {first}, period {period}"));
        }
        self.check_action(&action)?;
        // Occurrences are counted in a u64 and placed as `first + k·period`:
        // beyond 2^53 of them neither is exact.
        let behind = ((self.now - first) / period).ceil();
        if behind >= 9.0e15 {
            return invalid(format!("periodic schedule with first {first}, period {period}: too far in the past"));
        }
        let k = if first >= self.now { 0 } else { behind as u64 };
        let mut s = Sched { action, when: When::Periodic { first, period, k }, alive: true };
        if s.time() < self.now {
            s.when = When::Periodic { first, period, k: k + 1 };
        }
        Ok(self.push_schedule(s))
    }

    fn push_schedule(&mut self, s: Sched) -> ScheduleId {
        let id = self.schedules.len();
        self.heap.push(Reverse(Entry { time: s.time(), id }));
        self.schedules.push(s);
        ScheduleId(id)
    }

    pub fn cancel(&mut self, schedule: ScheduleId) {
        if let Some(s) = self.schedules.get_mut(schedule.0) {
            s.alive = false;
        }
        self.rebuild_heap();
    }

    fn rebuild_heap(&mut self) {
        self.heap.clear();
        for (id, s) in self.schedules.iter().enumerate() {
            if s.alive {
                self.heap.push(Reverse(Entry { time: s.time(), id }));
            }
        }
    }

    fn check(&self) -> Result<(), SimError> {
        match &self.failed {
            Some(e) => Err(e.clone()),
            None => Ok(()),
        }
    }

    fn check_action(&self, action: &Action) -> Result<(), SimError> {
        let ok = match action {
            Action::SetDemand(p, d) => p.0 < self.base.len() && d.is_finite() && *d >= 0.0,
            Action::SetCondition(c, v) => c.0 < self.conditions.len() && v.is_finite() && *v >= 0.0,
            Action::SetLimit(l, m) => l.0 < self.solver.problem().limits.len() && *m >= 0.0,
            Action::Drive(p, d) => {
                p.0 < self.base.len()
                    && d.trajectory.is_valid()
                    && d.offset.is_finite()
                    && d.gain.is_finite()
            }
        };
        if ok {
            Ok(())
        } else {
            invalid(format!("{action:?}"))
        }
    }

    // -----------------------------------------------------------------
    // Changing things now
    // -----------------------------------------------------------------

    /// Apply an action at the current time and re-solve.
    pub fn apply(&mut self, action: Action) -> Result<Event, SimError> {
        self.check()?;
        self.check_action(&action)?;
        let mut touched = Touched { causes: vec![Cause::External], ..Touched::default() };
        self.apply_action(&action, self.now, &mut touched);
        self.instant(self.now, touched)
    }
    pub fn set_demand(&mut self, process: ProcessId, demand: f64) -> Result<Event, SimError> {
        self.apply(Action::SetDemand(process, demand))
    }
    pub fn set_condition(&mut self, condition: ConditionId, value: f64) -> Result<Event, SimError> {
        self.apply(Action::SetCondition(condition, value))
    }
    pub fn set_limit(&mut self, limit: LimitId, max: f64) -> Result<Event, SimError> {
        self.apply(Action::SetLimit(limit, max))
    }
    pub fn drive(&mut self, process: ProcessId, drive: Drive) -> Result<Event, SimError> {
        self.apply(Action::Drive(process, drive))
    }

    /// Set a store's level from outside the flow problem (a transfer by
    /// hand, a delivery) and re-solve.
    pub fn set_level(&mut self, store: StoreId, level: f64) -> Result<Event, SimError> {
        self.check()?;
        let i = store.0;
        if i >= self.seg.len() || self.vent[i] || !(level >= 0.0 && level <= self.cap[i]) {
            return invalid(format!("set_level({store:?}, {level})"));
        }
        let mut touched = Touched { causes: vec![Cause::External], ..Touched::default() };
        self.reanchor(i, self.now, level);
        touched.stores.push(i);
        self.mark_block(self.block_of_store[i]);
        self.instant(self.now, touched)
    }

    /// Take up a store's segment where an earlier simulation left it.
    ///
    /// A new or rebuilt simulation anchors every store at the current time.
    /// That is the same line the store was on before only up to rounding,
    /// and to a client it looks like a change. `adopt` puts the earlier
    /// anchor back: if `sample` describes the line the store is on now (its
    /// rate is the store's net rate to [`ADOPT_MATCH`], and it gives the
    /// store's current level to [`ADOPT_MATCH`] of capacity), the store's
    /// segment becomes exactly `sample` and `true` is returned. Otherwise
    /// nothing changes: a sample from a save is checked, not trusted.
    ///
    /// Used after loading a save (so that the loaded world's stores are on
    /// bit-identical segments to the saved one's) and after
    /// [`Sim::rebuild`] (so that stores a structural change did not affect
    /// keep their segments).
    pub fn adopt(&mut self, store: StoreId, sample: Sample) -> bool {
        let i = store.0;
        if self.failed.is_some() || i >= self.seg.len() || self.vent[i] {
            return false;
        }
        let s = self.seg[i];
        let finite = sample.value.is_finite() && sample.rate.is_finite() && sample.time.is_finite();
        // One-sided segments only: a net rate cannot be split back into a
        // discharge and a charge.
        if !finite || !(sample.time <= self.now) || (s.discharge != 0.0 && s.charge != 0.0) {
            return false;
        }
        if !(sample.value >= 0.0 && sample.value <= self.cap[i]) {
            return false;
        }
        let net = s.net();
        let same_rate =
            sample.rate == net || (sample.rate - net).abs() <= ADOPT_MATCH * sample.rate.abs().max(net.abs());
        let predicted = if sample.rate == 0.0 {
            sample.value
        } else {
            (sample.value + sample.rate * (self.now - sample.time)).clamp(0.0, self.cap[i])
        };
        let level = self.level_at_unchecked(i, self.now);
        if !same_rate || (predicted - level).abs() > ADOPT_MATCH * self.cap[i] {
            return false;
        }
        // A store that has arrived at a boundary is anchored at its
        // arrival; a sample that is still on its way there is stale.
        if predicted != level && (level == 0.0 || level == self.cap[i]) {
            return false;
        }
        let seg = &mut self.seg[i];
        seg.t0 = sample.time;
        seg.level = sample.value;
        if sample.rate < 0.0 {
            seg.discharge = -sample.rate;
            seg.charge = 0.0;
        } else {
            seg.charge = sample.rate;
            seg.discharge = 0.0;
        }
        self.refresh_due(i);
        true
    }

    /// Replace the problem (staging, docking, part loss) at the current
    /// time. `problem` carries the new levels; start from
    /// [`Sim::problem_now`]. For processes that `remap` carries over, the
    /// simulation keeps its own setpoint and condition and ignores the
    /// demand in `problem`; new processes start at the demand given.
    /// Watches, schedules and trajectories follow `remap`; those whose
    /// subject is gone are dropped. Clears a failure.
    pub fn rebuild(&mut self, problem: &Problem, remap: &Remap) -> Result<Event, SimError> {
        problem.validate().map_err(|e| SimError::Invalid(e.to_string()))?;
        let (ns, np) = (problem.stores.len(), problem.processes.len());
        let in_range = remap.stores.iter().flatten().all(|s| s.0 < ns)
            && remap.processes.iter().flatten().all(|p| p.0 < np)
            && remap.limits.iter().flatten().all(|l| l.0 < problem.limits.len());
        if !in_range {
            return invalid("rebuild: remap names an entity the new problem does not have");
        }
        let mut base: Vec<f64> = problem.processes.iter().map(|p| p.demand).collect();
        let mut cond_of = vec![NONE; np];
        for c in self.conditions.iter_mut() {
            c.members.clear();
        }
        for (old, new) in remap.processes.iter().enumerate() {
            if let (Some(new), true) = (new, old < self.base.len()) {
                base[new.0] = self.base[old];
                cond_of[new.0] = self.cond_of[old];
            }
        }
        let mut q = problem.clone();
        for p in 0..np {
            if cond_of[p] != NONE {
                self.conditions[cond_of[p]].members.push(p);
                q.processes[p].demand = base[p] * self.conditions[cond_of[p]].value;
            } else {
                q.processes[p].demand = base[p];
            }
        }
        let mut vented = vec![0.0; ns];
        for (old, new) in remap.stores.iter().enumerate() {
            if let (Some(new), true) = (new, old < self.seg.len()) {
                vented[new.0] = self.vented(StoreId(old));
            }
        }
        self.solver = Solver::with_options(&q, self.options.solver);
        self.base = base;
        self.cond_of = cond_of;
        self.activity = vec![0.0; np];
        self.index_stores();
        self.vented = vented;
        let mut watches = std::mem::take(&mut self.watches);
        for (id, w) in watches.iter_mut().enumerate() {
            if !w.members.is_empty() {
                // A watch on a total keeps going only if every member does:
                // a total of fewer stores is another total.
                let moved: Option<Vec<usize>> =
                    w.members.iter().map(|&m| remap.stores.get(m).copied().flatten().map(|s| s.0)).collect();
                match moved {
                    Some(mut members) if w.alive => {
                        members.sort_unstable();
                        w.store = members[0];
                        for &m in &members {
                            self.watches_of_store[m].push(id);
                        }
                        w.members = members;
                        w.actions = w.actions.iter().filter_map(|a| remap.action(a)).collect();
                    }
                    _ => {
                        w.alive = false;
                        w.due = f64::INFINITY;
                    }
                }
                continue;
            }
            match remap.stores.get(w.store).copied().flatten() {
                Some(s) if w.alive => {
                    w.store = s.0;
                    w.actions = w.actions.iter().filter_map(|a| remap.action(a)).collect();
                    self.watches_of_store[s.0].push(id);
                }
                _ => {
                    w.alive = false;
                    w.due = f64::INFINITY;
                }
            }
        }
        self.watches = watches;
        for s in self.schedules.iter_mut() {
            match remap.action(&s.action) {
                Some(a) => s.action = a,
                None => s.alive = false,
            }
        }
        self.rebuild_heap();
        let mut drivers = std::mem::take(&mut self.drivers);
        drivers.retain_mut(|d| match remap.processes.get(d.process).copied().flatten() {
            Some(p) => {
                d.process = p.0;
                true
            }
            None => false,
        });
        self.drivers = drivers;
        for i in 0..ns {
            self.refresh_due(i);
        }
        self.failed = None;
        self.need_solve = true;
        let touched = Touched {
            causes: vec![Cause::Started],
            stores: (0..ns).collect(),
            processes: (0..np).collect(),
        };
        self.instant(self.now, touched)
    }

    // -----------------------------------------------------------------
    // Advancing
    // -----------------------------------------------------------------

    /// Advance to `t`, discarding the events.
    pub fn advance_to(&mut self, t: f64) -> Result<Advance, SimError> {
        self.advance_with(t, &mut |_| {})
    }

    /// Advance to `t`, handing every event to `sink` in time order.
    pub fn advance_with(
        &mut self,
        t: f64,
        sink: &mut dyn FnMut(&Event),
    ) -> Result<Advance, SimError> {
        self.advance_while(t, &mut |e| {
            sink(e);
            true
        })
    }

    /// Advance to `t`, handing every event to `sink` in time order and
    /// stopping immediately after any event for which `sink` returns `false`.
    pub fn advance_while(
        &mut self,
        t: f64,
        sink: &mut dyn FnMut(&Event) -> bool,
    ) -> Result<Advance, SimError> {
        self.check()?;
        if !(t >= self.now) || !t.is_finite() {
            return invalid(format!("advance to {t} from {}", self.now));
        }
        let mut out = Advance::default();
        if self.options.cycle_skipping {
            if !self.advance_cycles(t, sink, &mut out)? {
                return Ok(out);
            }
        }
        let _ = self.run_until(t, sink, &mut out)?;
        Ok(out)
    }

    /// Advance to the next instant if it is at or before `limit` and return
    /// its event; otherwise advance to `limit` and return `None`.
    pub fn step(&mut self, limit: f64) -> Result<Option<Event>, SimError> {
        self.check()?;
        if !(limit >= self.now) {
            return invalid(format!("step to {limit} from {}", self.now));
        }
        let start = self.options.profile.then(Instant::now);
        let next = self.next_time();
        if let Some(s) = start {
            self.stats.time_forecast += s.elapsed();
        }
        if next > limit {
            if limit.is_finite() {
                self.now = limit;
            }
            return Ok(None);
        }
        self.instant(next.max(self.now), Touched::default()).map(Some)
    }

    fn run_until(
        &mut self,
        t: f64,
        sink: &mut dyn FnMut(&Event) -> bool,
        out: &mut Advance,
    ) -> Result<bool, SimError> {
        while let Some(event) = self.step(t)? {
            out.events += 1;
            if !sink(&event) {
                return Ok(false);
            }
            if let Some(max) = self.options.max_events {
                if out.events > max {
                    // Not a failure of the state: the caller may go on.
                    return Err(SimError::EventLimit { time: self.now, events: out.events });
                }
            }
        }
        Ok(true)
    }

    // -----------------------------------------------------------------
    // Internals
    // -----------------------------------------------------------------

    fn fail<T>(&mut self, e: SimError) -> Result<T, SimError> {
        self.failed = Some(e.clone());
        Err(e)
    }

    fn mark_block(&mut self, block: usize) {
        self.need_solve = true;
        if block != NONE && !self.block_dirty[block] {
            self.block_dirty[block] = true;
            self.dirty_blocks.push(block);
        }
    }

    fn forecast(&self, i: usize) -> f64 {
        if self.vent[i] {
            return f64::INFINITY;
        }
        let s = &self.seg[i];
        let net = s.net();
        if net < 0.0 && s.level > 0.0 {
            s.t0 + s.level / -net
        } else if net > 0.0 && s.level < self.cap[i] {
            s.t0 + (self.cap[i] - s.level) / net
        } else {
            f64::INFINITY
        }
    }

    fn refresh_due(&mut self, i: usize) {
        self.due[i] = self.forecast(i);
        let s = self.seg[i];
        let net = if self.vent[i] { 0.0 } else { s.net() };
        for k in 0..self.watches_of_store[i].len() {
            let w = self.watches_of_store[i][k];
            if !self.watches[w].members.is_empty() {
                self.refresh_total(w);
                continue;
            }
            let watch = &mut self.watches[w];
            watch.due = if !watch.alive {
                f64::INFINITY
            } else {
                match watch.direction {
                    Direction::Falling if net < 0.0 && s.level > watch.level => {
                        s.t0 + (s.level - watch.level) / -net
                    }
                    Direction::Rising if net > 0.0 && s.level < watch.level => {
                        s.t0 + (watch.level - s.level) / net
                    }
                    _ => f64::INFINITY,
                }
            };
        }
    }

    /// Restart store `i`'s segment at `t` with the given level and its
    /// current rates.
    fn reanchor(&mut self, i: usize, t: f64, level: f64) {
        let s = &mut self.seg[i];
        if self.vent[i] {
            self.vented[i] += s.charge * (t - s.t0);
            s.t0 = t;
            return;
        }
        s.level = level;
        s.t0 = t;
        if let Some(rec) = self.rec.as_mut() {
            rec.level(i, level);
        }
        self.refresh_due(i);
    }

    /// Bring one process's demand in the solver in line with its setpoint
    /// and condition.
    fn refresh_demand(&mut self, p: usize, touched: &mut Touched) {
        let c = self.cond_of[p];
        let demand = if c == NONE { self.base[p] } else { self.base[p] * self.conditions[c].value };
        if demand != self.solver.problem().processes[p].demand {
            self.solver.set_demand(ProcessId(p), demand);
            let block = self.solver.block_of(ProcessId(p)).unwrap_or(NONE);
            self.mark_block(block);
            touched.processes.push(p);
        }
    }

    fn apply_action(&mut self, action: &Action, t: f64, touched: &mut Touched) {
        match *action {
            Action::SetDemand(p, d) => {
                self.drivers.retain(|x| x.process != p.0);
                self.base[p.0] = d;
                self.refresh_demand(p.0, touched);
            }
            Action::SetCondition(c, v) => {
                self.conditions[c.0].value = v;
                for k in 0..self.conditions[c.0].members.len() {
                    let p = self.conditions[c.0].members[k];
                    self.refresh_demand(p, touched);
                }
            }
            Action::SetLimit(l, max) => {
                if self.solver.problem().limits[l.0].max != max {
                    let block = self.solver.problem().limits[l.0]
                        .terms
                        .iter()
                        .find(|t| t.1 > 0.0)
                        .and_then(|t| self.solver.block_of(t.0))
                        .unwrap_or(NONE);
                    self.solver.set_limit(l, max);
                    self.mark_block(block);
                }
            }
            Action::Drive(p, drive) => {
                self.drivers.retain(|x| x.process != p.0);
                let held = drive.trajectory.value(t);
                let mut next = drive.trajectory.next_change(t, held, drive.tolerance);
                if let Some(c) = next.as_mut() {
                    c.time = c.time.max(t + 2.0 * window(t));
                }
                self.drivers.push(Driver { process: p.0, drive, held, next });
                self.base[p.0] = drive.demand(held);
                self.refresh_demand(p.0, touched);
            }
        }
    }

    /// Apply everything due at `t`. Returns whether anything was.
    fn collect_due(&mut self, t: f64, touched: &mut Touched) -> bool {
        let horizon = t + window(t);
        let mut progressed = false;

        while let Some(&Reverse(e)) = self.heap.peek() {
            if e.time > horizon {
                break;
            }
            self.heap.pop();
            let s = &mut self.schedules[e.id];
            if !s.alive {
                continue;
            }
            match &mut s.when {
                When::Once(_) => s.alive = false,
                When::Periodic { k, .. } => {
                    *k += 1;
                    let time = s.time();
                    self.heap.push(Reverse(Entry { time, id: e.id }));
                }
            }
            let action = self.schedules[e.id].action.clone();
            touched.causes.push(Cause::Scheduled(ScheduleId(e.id)));
            self.apply_action(&action, t, touched);
            progressed = true;
        }

        for d in 0..self.drivers.len() {
            let Some(c) = self.drivers[d].next else { continue };
            if c.time > horizon {
                continue;
            }
            let driver = &mut self.drivers[d];
            driver.held = c.value;
            driver.next = match c.kind {
                ChangeKind::Moved => {
                    let mut n = driver.drive.trajectory.next_change(c.time, c.value, driver.drive.tolerance);
                    if let Some(n) = n.as_mut() {
                        // Never twice in one instant, however tight the
                        // tolerance.
                        n.time = n.time.max(t + 2.0 * window(t));
                    }
                    n
                }
                ChangeKind::Clamped | ChangeKind::Settled => None,
            };
            let p = driver.process;
            self.base[p] = driver.drive.demand(c.value);
            touched.causes.push(Cause::Trajectory { process: ProcessId(p), kind: c.kind });
            self.refresh_demand(p, touched);
            progressed = true;
        }

        // Watches are gathered before stores are moved: emptying a store
        // re-anchors it, which would hide a watch at the same level.
        let due_watches: Vec<usize> = (0..self.watches.len())
            .filter(|&w| self.watches[w].alive && self.watches[w].due <= horizon)
            .collect();
        for i in 0..self.due.len() {
            if self.due[i] <= horizon {
                self.stats.snapped = self.stats.snapped.max(self.due[i] - t);
                let rising = self.seg[i].net() > 0.0;
                self.arrive(i, t, rising, touched);
                progressed = true;
            }
        }
        for w in due_watches {
            let (i, level) = (self.watches[w].store, self.watches[w].level);
            self.stats.snapped = self.stats.snapped.max(self.watches[w].due - t);
            let total = !self.watches[w].members.is_empty();
            let on_boundary =
                self.seg[i].t0 == t && (self.seg[i].level == 0.0 || self.seg[i].level == self.cap[i]);
            if total {
                // Nothing is set (see `watch_total`); the watch is spent
                // until the total turns back.
                self.watches[w].spent = true;
            } else if !on_boundary {
                self.reanchor(i, t, level.clamp(0.0, self.cap[i]));
                if let Some(rec) = self.rec.as_mut() {
                    rec.pin(i);
                }
                touched.stores.push(i);
            }
            self.watches[w].due = f64::INFINITY;
            touched.causes.push(Cause::Threshold { watch: WatchId(w), store: StoreId(i) });
            let actions = self.watches[w].actions.clone();
            for a in &actions {
                self.apply_action(a, t, touched);
            }
            progressed = true;
        }
        progressed
    }

    /// Store `i` has reached full (`rising`) or empty at `t`: set it there
    /// exactly.
    fn arrive(&mut self, i: usize, t: f64, rising: bool, touched: &mut Touched) {
        let level = if rising { self.cap[i] } else { 0.0 };
        self.reanchor(i, t, level);
        if let Some(rec) = self.rec.as_mut() {
            rec.pin(i);
        }
        touched.causes.push(if rising {
            Cause::StoreFull(StoreId(i))
        } else {
            Cause::StoreEmpty(StoreId(i))
        });
        touched.stores.push(i);
        self.mark_block(self.block_of_store[i]);
    }

    /// Give the solver the current level of every store in a block that is
    /// about to be solved, solve, and re-anchor what changed.
    fn resolve(&mut self, t: f64, touched: &mut Touched) -> Result<(), SimError> {
        let blocks = std::mem::take(&mut self.dirty_blocks);
        for &b in &blocks {
            self.block_dirty[b] = false;
            for k in 0..self.stores_of_block[b].len() {
                let i = self.stores_of_block[b][k];
                if self.vent[i] {
                    continue;
                }
                let level = self.level_at_unchecked(i, t);
                if level == self.solver.problem().stores[i].level {
                    continue;
                }
                // Rounding can land a moving store on its boundary a hair
                // before its forecast: then this is its event.
                let net = self.seg[i].net();
                if self.seg[i].level != level
                    && ((level == 0.0 && net < 0.0) || (level == self.cap[i] && net > 0.0))
                {
                    self.arrive(i, t, net > 0.0, touched);
                }
                self.solver.set_level(StoreId(i), level);
            }
        }
        // `arrive` may have marked blocks again; they are being solved now.
        for b in self.dirty_blocks.drain(..) {
            self.block_dirty[b] = false;
        }
        self.dirty_blocks = blocks;
        self.dirty_blocks.clear();

        let start = self.options.profile.then(Instant::now);
        let result = self.solver.solve();
        if let Some(s) = start {
            self.stats.time_solve += s.elapsed();
        }
        self.stats.solves += 1;
        self.need_solve = false;
        let solution = match result {
            Ok(s) => s,
            Err(e) => return self.fail(SimError::Solve { time: t, error: e.to_string() }),
        };
        let scale = self.solver.problem().flow_scales();
        for i in 0..self.seg.len() {
            let floor = RATE_NOISE * scale[self.solver.problem().resource_of_store(StoreId(i)).0];
            let clean = |rate: f64| if rate > floor { rate } else { 0.0 };
            let (d, c) = (clean(solution.discharge[i]), clean(solution.charge[i]));
            if differs(d, self.seg[i].discharge) || differs(c, self.seg[i].charge) {
                let level = self.level_at_unchecked(i, t);
                self.reanchor(i, t, level);
                self.seg[i].discharge = d;
                self.seg[i].charge = c;
                self.refresh_due(i);
                touched.stores.push(i);
            }
        }
        for p in 0..self.activity.len() {
            if differs(solution.activity[p], self.activity[p]) {
                self.activity[p] = solution.activity[p];
                touched.processes.push(p);
            }
        }
        if let Some(mut rec) = self.rec.take() {
            rec.rates(self);
            self.rec = Some(rec);
        }
        Ok(())
    }

    /// Process the instant at `t` to its fixed point.
    fn instant(&mut self, t: f64, mut touched: Touched) -> Result<Event, SimError> {
        let start = self.options.profile.then(Instant::now);
        let solve_before = self.stats.time_solve;
        self.now = t;
        let bound = 2 * (self.seg.len() + self.watches.len() + self.drivers.len()) + 8;
        let mut rounds = 0;
        loop {
            rounds += 1;
            if rounds > bound {
                return self.fail(SimError::Stalled { time: t, rounds });
            }
            let progressed = self.collect_due(t, &mut touched);
            if self.need_solve {
                self.resolve(t, &mut touched)?;
            } else if !progressed {
                break;
            }
        }
        touched.stores.sort_unstable();
        touched.stores.dedup();
        touched.processes.sort_unstable();
        touched.processes.dedup();
        let event = Event {
            time: t,
            causes: touched.causes,
            stores: touched
                .stores
                .iter()
                .map(|&i| StoreChange {
                    store: StoreId(i),
                    level: self.level_at_unchecked(i, t),
                    discharge: self.seg[i].discharge,
                    charge: self.seg[i].charge,
                })
                .collect(),
            processes: touched
                .processes
                .iter()
                .map(|&p| ProcessChange {
                    process: ProcessId(p),
                    demand: self.solver.problem().processes[p].demand,
                    activity: self.activity[p],
                })
                .collect(),
        };
        self.stats.events += 1;
        if let Some(rec) = self.rec.as_mut() {
            rec.event(&event);
        }
        if let Some(s) = start {
            self.stats.time_update += s.elapsed() - (self.stats.time_solve - solve_before);
        }
        Ok(event)
    }
}
