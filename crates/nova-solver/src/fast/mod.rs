//! The production-candidate solver: the same result as [`crate::oracle`],
//! computed by exploiting the structure of the problem.
//!
//! ## Design
//!
//! 1. **Structure, once.** The node graph is cut into *parts* (nodes joined
//!    by edges; a vessel-wide resource is a part of one node). Parts joined
//!    by a process or an activity limit form a *block*. Blocks share nothing,
//!    so each is solved on its own and re-solved only when something in it
//!    changes.
//! 2. **Everything at demand?** If every process of a block can run at its
//!    demand — a matter of arithmetic for one-node parts and of one flow
//!    computation for the others — that is the answer for R1 to R3 and no LP
//!    is solved.
//! 3. **Activities (R1, R2, R3)** otherwise come from the oracle's
//!    progressive filling on a reduced LP ([`lp`]): one column per class of
//!    interchangeable processes, one row per node, no per-store columns.
//! 4. **Store rates (R4, R5)** are then computed per part without any LP
//!    ([`flow`]): closed-form water-filling for one node, maximum flows for a
//!    graph.
//!
//! ## Re-solving
//!
//! [`Solver::set_demand`] and [`Solver::set_level`] mark what they touch.
//! The next [`Solver::solve`] recomputes only the blocks and parts marked:
//! a block's LP sequence is replayed from the bases of its previous solve; a
//! level change that leaves a node's aggregate limits as they were (a store
//! that is neither emptied nor filled) costs one part's split and no LP.
//!
//! ## Failure
//!
//! If any step fails (an LP not solved to optimality, a flow computation
//! that does not behave as exact arithmetic requires) the whole problem is
//! handed to the oracle, and the fallback is counted in [`Totals`]. If the
//! oracle fails too, `solve` returns the error (spec §6.6). With
//! [`Options::fallback`] off the fast path's own failure is returned.
//!
//! ## Tolerances
//!
//! As in the oracle, satisfactions are dimensionless and flows are divided by
//! the resource's `σ` ([`Problem::flow_scales`]). The LP tolerances are the
//! oracle's. Activities from an LP are feasible to about `1e-9`; the routing
//! accepts a shortfall of [`ROUTE_TOL`] and leaves it as a conservation
//! error of that size. The everything-at-demand test accepts
//! [`DEMAND_TOL`], the LP's own feasibility tolerance.
//!
//! `σ` is fixed when the solver is built. If demand changes move any
//! resource's `σ` by more than a factor of four, the next solve rebuilds.

mod flow;
mod lp;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::model::*;
use crate::oracle::{self, SolveError};
use flow::{Member, Part, RouteError, RouteStats, Super};
use lp::{BlockLp, BlockShape, Class};

/// Shortfall, in scaled flow, accepted when routing LP activities.
pub const ROUTE_TOL: f64 = 1e-7;
/// Shortfall, in scaled flow, accepted by the everything-at-demand test.
pub const DEMAND_TOL: f64 = 1e-9;

/// Why a solve produced no result.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The fast path failed and falling back was disabled.
    Fast(String),
    /// The fast path failed and so did the oracle.
    Oracle { fast: String, oracle: SolveError },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Fast(e) => write!(f, "fast solver failed: {e}"),
            Error::Oracle { fast, oracle } => {
                write!(f, "fast solver failed ({fast}) and the oracle failed: {oracle}")
            }
        }
    }
}
impl std::error::Error for Error {}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// Test whether a block can run entirely at demand before using an LP.
    pub demand_shortcut: bool,
    /// Hand the problem to the oracle when the fast path fails.
    pub fallback: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { demand_shortcut: true, fallback: true }
    }
}

/// What the most recent [`Solver::solve`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub blocks: usize,
    /// Blocks recomputed by this solve.
    pub blocks_solved: usize,
    /// Of those, blocks found to run entirely at demand without an LP.
    pub blocks_at_demand: usize,
    pub parts: usize,
    /// Parts whose store rates were recomputed.
    pub parts_routed: usize,
    /// Of those, by closed form (one node, or nothing moving).
    pub parts_closed_form: usize,
    pub lp_solves: usize,
    pub simplex_iterations: i64,
    pub max_flows: usize,
    pub split_rounds: usize,
    /// Blocks whose LP sequence failed and was redone on a freshly built,
    /// presolved LP.
    pub cold_retries: usize,
    /// Set if this solve was answered by the oracle, with the reason.
    pub fallback: Option<String>,
    pub time_total: Duration,
}

/// Counters over the life of a [`Solver`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub solves: usize,
    pub fallbacks: usize,
    pub rebuilds: usize,
    pub cold_retries: usize,
}

struct PartData {
    resource: usize,
    nodes: Vec<usize>,
    edge_ids: Vec<usize>,
    stores: Vec<usize>,
    /// `(process, local node, net production per unit activity)`.
    ports: Vec<(usize, usize, f64)>,
    block: usize,
    discharge: Vec<Super>,
    charge: Vec<Super>,
    /// Aggregate limits per local node, scaled.
    xmax: Vec<f64>,
    ymax: Vec<f64>,
    /// `(local from, local to, capacity in scaled flow)`.
    scaled_edges: Vec<(usize, usize, f64)>,
    stores_dirty: bool,
    dirty: bool,
}

struct Block {
    processes: Vec<usize>,
    parts: Vec<usize>,
    limits: Vec<usize>,
    lp: Option<BlockLp>,
    dirty: bool,
    limits_dirty: bool,
}

const NONE: usize = usize::MAX;

/// The fast solver, holding one problem.
pub struct Solver {
    problem: Problem,
    options: Options,
    scale: Vec<f64>,
    parts: Vec<PartData>,
    part_of_node: Vec<usize>,
    blocks: Vec<Block>,
    block_of_process: Vec<usize>,
    footprints: Vec<Footprint>,
    fail_next: bool,
    activity: Vec<f64>,
    /// Scaled store rates.
    x: Vec<f64>,
    y: Vec<f64>,
    stats: Stats,
    totals: Totals,
}

/// Solve once with a fresh [`Solver`].
pub fn solve(problem: &Problem) -> Result<Solution, Error> {
    Solver::new(problem).solve()
}

fn find(parent: &mut [usize], mut a: usize) -> usize {
    while parent[a] != a {
        parent[a] = parent[parent[a]];
        a = parent[a];
    }
    a
}

/// Each process's net production per node (non-zero entries) and its merged
/// limit coefficients.
type Footprint = (Vec<(usize, f64)>, Vec<(usize, f64)>);

/// What makes two processes one class: the role, and the column divided by
/// its first entry, bit for bit.
type ClassKey = (Role, Vec<(usize, u64)>, Vec<(usize, u64)>);

fn footprints(problem: &Problem) -> Vec<Footprint> {
    let mut out: Vec<Footprint> = problem
        .processes
        .iter()
        .map(|p| {
            let nets = p
                .net_by_node()
                .into_iter()
                .filter(|&(_, v)| v != 0.0)
                .map(|(n, v)| (n.0, v))
                .collect();
            (nets, Vec::new())
        })
        .collect();
    for (l, limit) in problem.limits.iter().enumerate() {
        for &(p, c) in &limit.terms {
            if c > 0.0 {
                let list = &mut out[p.0].1;
                match list.iter_mut().find(|t| t.0 == l) {
                    Some(t) => t.1 += c,
                    None => list.push((l, c)),
                }
            }
        }
    }
    out
}

impl Solver {
    /// Analyse the problem's structure. Panics if the problem is not valid
    /// ([`Problem::validate`]).
    pub fn new(problem: &Problem) -> Self {
        Self::with_options(problem, Options::default())
    }

    pub fn with_options(problem: &Problem, options: Options) -> Self {
        if let Err(e) = problem.validate() {
            panic!("{e}");
        }
        let problem = problem.clone();
        let scale = problem.flow_scales();
        let (nn, np) = (problem.nodes.len(), problem.processes.len());

        // Parts: nodes joined by usable edges.
        let mut parent: Vec<usize> = (0..nn).collect();
        for e in &problem.edges {
            if e.capacity > 0.0 {
                let (a, b) = (find(&mut parent, e.from.0), find(&mut parent, e.to.0));
                parent[a] = b;
            }
        }
        let mut part_of_node = vec![NONE; nn];
        let mut local_of_node = vec![0usize; nn];
        let mut parts: Vec<PartData> = Vec::new();
        for n in 0..nn {
            let root = find(&mut parent, n);
            if part_of_node[root] == NONE {
                part_of_node[root] = parts.len();
                parts.push(PartData {
                    resource: problem.nodes[n].resource.0,
                    nodes: Vec::new(),
                    edge_ids: Vec::new(),
                    stores: Vec::new(),
                    ports: Vec::new(),
                    block: NONE,
                    discharge: Vec::new(),
                    charge: Vec::new(),
                    xmax: Vec::new(),
                    ymax: Vec::new(),
                    scaled_edges: Vec::new(),
                    stores_dirty: true,
                    dirty: true,
                });
            }
            let pi = part_of_node[root];
            part_of_node[n] = pi;
            local_of_node[n] = parts[pi].nodes.len();
            parts[pi].nodes.push(n);
        }
        for (i, e) in problem.edges.iter().enumerate() {
            if e.capacity > 0.0 {
                let part = &mut parts[part_of_node[e.from.0]];
                part.scaled_edges.push((
                    local_of_node[e.from.0],
                    local_of_node[e.to.0],
                    e.capacity / scale[part.resource],
                ));
                part.edge_ids.push(i);
            }
        }
        for (i, s) in problem.stores.iter().enumerate() {
            parts[part_of_node[s.node.0]].stores.push(i);
        }

        // Blocks: parts and processes joined by ports and limits.
        let footprints = footprints(&problem);
        let mut parent: Vec<usize> = (0..parts.len() + np).collect();
        let offset = parts.len();
        let pv = |p: usize| offset + p;
        for (p, (nets, _)) in footprints.iter().enumerate() {
            for &(n, v) in nets {
                let part = part_of_node[n];
                parts[part].ports.push((p, local_of_node[n], v));
                let (a, b) = (find(&mut parent, pv(p)), find(&mut parent, part));
                parent[a] = b;
            }
        }
        for limit in &problem.limits {
            let members: Vec<usize> =
                limit.terms.iter().filter(|t| t.1 > 0.0).map(|t| t.0 .0).collect();
            for w in members.windows(2) {
                let (a, b) = (find(&mut parent, pv(w[0])), find(&mut parent, pv(w[1])));
                parent[a] = b;
            }
        }
        let mut block_of_root: HashMap<usize, usize> = HashMap::new();
        let mut blocks: Vec<Block> = Vec::new();
        let mut block_of_process = vec![NONE; np];
        for p in 0..np {
            let (nets, limits) = &footprints[p];
            if nets.is_empty() && limits.is_empty() {
                // Constrained by nothing: always at demand.
                continue;
            }
            let root = find(&mut parent, pv(p));
            let b = *block_of_root.entry(root).or_insert_with(|| {
                blocks.push(Block {
                    processes: Vec::new(),
                    parts: Vec::new(),
                    limits: Vec::new(),
                    lp: None,
                    dirty: true,
                    limits_dirty: false,
                });
                blocks.len() - 1
            });
            block_of_process[p] = b;
            blocks[b].processes.push(p);
        }
        for (pi, part) in parts.iter_mut().enumerate() {
            let root = find(&mut parent, pi);
            if let Some(&b) = block_of_root.get(&root) {
                part.block = b;
                blocks[b].parts.push(pi);
            }
        }
        for (l, limit) in problem.limits.iter().enumerate() {
            if let Some(t) = limit.terms.iter().find(|t| t.1 > 0.0) {
                blocks[block_of_process[t.0 .0]].limits.push(l);
            }
        }

        let (ns, nparts) = (problem.stores.len(), parts.len());
        let mut solver = Solver {
            problem,
            options,
            scale,
            parts,
            part_of_node,
            blocks,
            block_of_process,
            footprints,
            fail_next: false,
            activity: vec![0.0; np],
            x: vec![0.0; ns],
            y: vec![0.0; ns],
            stats: Stats::default(),
            totals: Totals::default(),
        };
        for pi in 0..nparts {
            solver.refresh_part(pi);
        }
        solver
    }

    /// The problem as last modified.
    pub fn problem(&self) -> &Problem {
        &self.problem
    }
    /// Statistics of the most recent solve.
    pub fn stats(&self) -> &Stats {
        &self.stats
    }
    /// Counters since this solver was built.
    pub fn totals(&self) -> &Totals {
        &self.totals
    }
    /// Number of independent blocks.
    pub fn blocks(&self) -> usize {
        self.blocks.len()
    }
    /// The block a process belongs to, or `None` for a process that nothing
    /// constrains.
    pub fn block_of(&self, process: ProcessId) -> Option<usize> {
        match self.block_of_process[process.0] {
            NONE => None,
            b => Some(b),
        }
    }
    /// Number of processes in a block.
    pub fn block_len(&self, block: usize) -> usize {
        self.blocks[block].processes.len()
    }
    /// Columns and rows of the largest block LP built so far.
    pub fn largest_lp(&self) -> (usize, usize) {
        self.blocks
            .iter()
            .filter_map(|b| b.lp.as_ref())
            .map(|lp| (lp.columns(), lp.rows()))
            .max()
            .unwrap_or((0, 0))
    }

    /// Change one process's demand.
    pub fn set_demand(&mut self, process: ProcessId, demand: f64) {
        assert!(demand.is_finite() && demand >= 0.0, "demand {demand}");
        self.problem.processes[process.0].demand = demand;
        match self.block_of_process[process.0] {
            NONE => {}
            b => self.blocks[b].dirty = true,
        }
    }

    /// Change one store's level (for example to exactly zero when it
    /// empties).
    pub fn set_level(&mut self, store: StoreId, level: f64) {
        let s = &mut self.problem.stores[store.0];
        assert!(level >= 0.0 && level <= s.capacity, "level {level}");
        s.level = level;
        let part = &mut self.parts[self.part_of_node[s.node.0]];
        part.stores_dirty = true;
    }

    /// Change one activity limit's maximum (a link's capacity, spec §5).
    /// The block's LP is rebuilt on the next solve.
    pub fn set_limit(&mut self, limit: LimitId, max: f64) {
        assert!(max >= 0.0, "limit {max}");
        self.problem.limits[limit.0].max = max;
        for b in self.blocks.iter_mut() {
            if b.limits.contains(&limit.0) {
                b.dirty = true;
                b.lp = None;
            }
        }
    }

    /// The block a store belongs to, or `None` for a store on a part that no
    /// process touches (nothing can move it).
    pub fn block_of_store(&self, store: StoreId) -> Option<usize> {
        match self.parts[self.part_of_store(store)].block {
            NONE => None,
            b => Some(b),
        }
    }

    /// The connected part of the node graph a store sits on. Stores of one
    /// part share one split (R5); stores of different parts never do.
    pub fn part_of_store(&self, store: StoreId) -> usize {
        self.part_of_node[self.problem.stores[store.0].node.0]
    }

    /// Number of connected parts of the node graph.
    pub fn parts(&self) -> usize {
        self.parts.len()
    }

    /// Rebuild a part's super-stores and aggregate limits from its stores.
    /// Returns whether the aggregate limits changed.
    fn refresh_part(&mut self, pi: usize) -> bool {
        let problem = &self.problem;
        let part = &mut self.parts[pi];
        let sigma = self.scale[part.resource];
        let n = part.nodes.len();
        let mut xmax = vec![0.0f64; n];
        let mut ymax = vec![0.0f64; n];
        let mut discharge: Vec<Super> = Vec::new();
        let mut charge: Vec<Super> = Vec::new();
        let mut local: HashMap<usize, usize> = HashMap::new();
        for (i, &node) in part.nodes.iter().enumerate() {
            local.insert(node, i);
        }
        fn push(list: &mut Vec<Super>, rank: i32, node: usize, m: Member) {
            match list.iter_mut().find(|s| s.rank == rank && s.node == node) {
                Some(s) => {
                    s.cap += m.cap;
                    s.members.push(m);
                }
                None => list.push(Super { rank, node, cap: m.cap, members: vec![m] }),
            }
        }
        for &si in &part.stores {
            let s = &problem.stores[si];
            let node = local[&s.node.0];
            if s.can_discharge() {
                let cap = s.max_discharge / sigma;
                xmax[node] += cap;
                push(&mut discharge, s.drain_rank, node, Member { store: si, weight: s.level, cap });
            }
            if s.can_charge() {
                let cap = s.max_charge / sigma;
                ymax[node] += cap;
                push(&mut charge, s.drain_rank, node, Member { store: si, weight: s.free(), cap });
            }
        }
        discharge.sort_by(|a, b| b.rank.cmp(&a.rank).then(a.node.cmp(&b.node)));
        charge.sort_by(|a, b| a.rank.cmp(&b.rank).then(a.node.cmp(&b.node)));
        let changed = xmax != part.xmax || ymax != part.ymax;
        part.xmax = xmax;
        part.ymax = ymax;
        part.discharge = discharge;
        part.charge = charge;
        part.stores_dirty = false;
        part.dirty = true;
        changed
    }

    /// Solve the current problem.
    pub fn solve(&mut self) -> Result<Solution, Error> {
        let start = Instant::now();
        self.totals.solves += 1;
        // σ is fixed at construction; start again if it has drifted.
        let now = self.problem.flow_scales();
        if now.iter().zip(&self.scale).any(|(a, b)| a > &(4.0 * b) || a < &(0.25 * b)) {
            let (options, mut totals) = (self.options, self.totals.clone());
            totals.rebuilds += 1;
            *self = Solver::with_options(&self.problem, options);
            self.totals = totals;
        }
        self.stats = Stats { blocks: self.blocks.len(), parts: self.parts.len(), ..Stats::default() };
        let result = match self.solve_fast() {
            Ok(()) => Ok(self.solution()),
            Err(reason) => {
                // Nothing cached can be trusted after a failure.
                for b in self.blocks.iter_mut() {
                    b.dirty = true;
                    b.lp = None;
                }
                for p in self.parts.iter_mut() {
                    p.dirty = true;
                }
                if self.options.fallback {
                    self.totals.fallbacks += 1;
                    self.stats.fallback = Some(reason.clone());
                    oracle::solve(&self.problem)
                        .map_err(|e| Error::Oracle { fast: reason, oracle: e })
                } else {
                    Err(Error::Fast(reason))
                }
            }
        };
        self.stats.time_total = start.elapsed();
        result
    }

    /// Make the next solve's fast path fail, to exercise the failure path.
    #[doc(hidden)]
    pub fn fail_next_solve(&mut self) {
        self.fail_next = true;
    }

    fn solve_fast(&mut self) -> Result<(), String> {
        if std::mem::take(&mut self.fail_next) {
            return Err("failure injected by fail_next_solve".into());
        }
        for pi in 0..self.parts.len() {
            if self.parts[pi].stores_dirty && self.refresh_part(pi) {
                let b = self.parts[pi].block;
                if b != NONE {
                    self.blocks[b].dirty = true;
                    self.blocks[b].limits_dirty = true;
                }
            }
        }
        let mut route_stats = RouteStats::default();
        for b in 0..self.blocks.len() {
            if self.blocks[b].dirty {
                self.stats.blocks_solved += 1;
                self.solve_block(b, &mut route_stats)?;
                self.blocks[b].dirty = false;
            }
        }
        for p in 0..self.problem.processes.len() {
            if self.block_of_process[p] == NONE {
                self.activity[p] = self.problem.processes[p].demand;
            }
        }
        for pi in 0..self.parts.len() {
            if self.parts[pi].dirty {
                self.route_part(pi, ROUTE_TOL, &mut route_stats).map_err(|e| {
                    format!("routing {}: {e:?}", self.problem.resources[self.parts[pi].resource].name)
                })?;
                self.parts[pi].dirty = false;
            }
        }
        self.stats.parts_routed = route_stats.closed_form + route_stats.flow_parts;
        self.stats.parts_closed_form = route_stats.closed_form;
        self.stats.max_flows = route_stats.max_flows;
        self.stats.split_rounds = route_stats.split_rounds;
        Ok(())
    }

    /// Store rates of one part from the current activities.
    fn route_part(&mut self, pi: usize, tol: f64, stats: &mut RouteStats) -> Result<(), RouteError> {
        let part = &self.parts[pi];
        let sigma = self.scale[part.resource];
        for &s in &part.stores {
            self.x[s] = 0.0;
            self.y[s] = 0.0;
        }
        if part.block == NONE {
            // No process touches it: nothing moves.
            return Ok(());
        }
        let mut b = vec![0.0f64; part.nodes.len()];
        for &(p, node, net) in &part.ports {
            b[node] += net * self.activity[p];
        }
        for v in b.iter_mut() {
            *v /= sigma;
        }
        let view = Part {
            nodes: part.nodes.len(),
            edges: &part.scaled_edges,
            discharge: &part.discharge,
            charge: &part.charge,
        };
        flow::route(&view, &b, tol, &mut self.x, &mut self.y, stats)
    }

    fn solve_block(&mut self, b: usize, route_stats: &mut RouteStats) -> Result<(), String> {
        let parts = self.blocks[b].parts.clone();
        for &pi in &parts {
            self.parts[pi].dirty = true;
        }
        let any_demand =
            self.blocks[b].processes.iter().any(|&p| self.problem.processes[p].demand > 0.0);
        if !any_demand {
            for &p in &self.blocks[b].processes {
                self.activity[p] = 0.0;
            }
            return Ok(());
        }
        if self.options.demand_shortcut && self.runs_at_demand(b, &parts, route_stats) {
            self.stats.blocks_at_demand += 1;
            return Ok(());
        }

        // The reduced LP.
        if self.blocks[b].lp.is_none() {
            self.blocks[b].lp = Some(self.build_lp(b, false));
            self.blocks[b].limits_dirty = false;
        } else {
            let limits_dirty = std::mem::take(&mut self.blocks[b].limits_dirty);
            let lp = self.blocks[b].lp.as_mut().unwrap();
            lp.update_demands(&self.problem);
            if limits_dirty {
                for &pi in &parts {
                    let part = &self.parts[pi];
                    for (i, &node) in part.nodes.iter().enumerate() {
                        lp.set_node_limits(node, part.xmax[i], part.ymax[i]);
                    }
                }
            }
        }
        let mut result = self.blocks[b].lp.as_mut().unwrap().solve();
        self.count_lp(b);
        if result.is_err() {
            // A replayed sequence has no feasible-start guarantee, and
            // HiGHS without presolve sometimes fails on a tiny LP: build the
            // LP again, cautiously, and solve it cold.
            self.stats.cold_retries += 1;
            self.totals.cold_retries += 1;
            self.blocks[b].lp = Some(self.build_lp(b, true));
            result = self.blocks[b].lp.as_mut().unwrap().solve();
            self.count_lp(b);
        }
        result.map_err(|e| format!("LP: {e:?}"))?;
        let lp = self.blocks[b].lp.as_ref().unwrap();
        for (c, class) in lp.classes.iter().enumerate() {
            for &(p, _) in &class.members {
                // `+ 0.0` turns a negative zero into a plain zero.
                self.activity[p] = lp.sat[c] * self.problem.processes[p].demand + 0.0;
            }
        }
        Ok(())
    }

    fn count_lp(&mut self, b: usize) {
        let s = &self.blocks[b].lp.as_ref().unwrap().stats;
        self.stats.lp_solves += s.lp_solves;
        self.stats.simplex_iterations += s.simplex_iterations;
    }

    /// Whether every process of the block can run at its demand. If so the
    /// block's activities and its parts' store rates are set.
    fn runs_at_demand(&mut self, b: usize, parts: &[usize], stats: &mut RouteStats) -> bool {
        for &l in &self.blocks[b].limits {
            let limit = &self.problem.limits[l];
            let mut used = 0.0f64;
            let mut largest = 0.0f64;
            for &(p, c) in &limit.terms {
                let d = self.problem.processes[p.0].demand;
                used += c * d;
                largest = largest.max(c * if d > 0.0 { d } else { 1.0 });
            }
            if used - limit.max > DEMAND_TOL * if largest > 0.0 { largest } else { 1.0 } {
                return false;
            }
        }
        for &p in &self.blocks[b].processes {
            self.activity[p] = self.problem.processes[p].demand;
        }
        // One-node parts first: they are the cheap ones to refute.
        for alone in [true, false] {
            for &pi in parts {
                if (self.parts[pi].nodes.len() == 1) == alone
                    && self.route_part(pi, DEMAND_TOL, stats).is_err()
                {
                    return false;
                }
            }
        }
        for &pi in parts {
            self.parts[pi].dirty = false;
        }
        true
    }

    fn build_lp(&self, b: usize, cautious: bool) -> BlockLp {
        let block = &self.blocks[b];
        // Classes of processes with proportional columns, keyed by role and
        // the column divided by its first entry.
        let mut index: HashMap<ClassKey, usize> = HashMap::new();
        let mut classes: Vec<Class> = Vec::new();
        for &p in &block.processes {
            let (nets, limits) = &self.footprints[p];
            let size = nets.first().map(|t| t.1.abs()).unwrap_or_else(|| limits[0].1);
            let nodes: Vec<(usize, f64)> = nets.iter().map(|&(n, v)| (n, v / size)).collect();
            let lims: Vec<(usize, f64)> = limits.iter().map(|&(l, c)| (l, c / size)).collect();
            let key = (
                self.problem.processes[p].role,
                nodes.iter().map(|&(n, v)| (n, v.to_bits())).collect::<Vec<_>>(),
                lims.iter().map(|&(l, c)| (l, c.to_bits())).collect::<Vec<_>>(),
            );
            let c = *index.entry(key).or_insert_with(|| {
                classes.push(Class {
                    role: self.problem.processes[p].role,
                    members: Vec::new(),
                    nodes,
                    limits: lims,
                });
                classes.len() - 1
            });
            classes[c].members.push((p, size));
        }
        let mut nodes: Vec<(usize, bool, f64, f64)> = Vec::new();
        let mut edges: Vec<usize> = Vec::new();
        for &pi in &block.parts {
            let part = &self.parts[pi];
            for (i, &node) in part.nodes.iter().enumerate() {
                nodes.push((node, part.nodes.len() == 1, part.xmax[i], part.ymax[i]));
            }
            edges.extend(&part.edge_ids);
        }
        BlockLp::new(
            &self.problem,
            &self.scale,
            BlockShape { classes, nodes: &nodes, edges: &edges, limits: &block.limits },
            cautious,
        )
    }

    fn solution(&self) -> Solution {
        let ns = self.problem.stores.len();
        let mut solution = Solution {
            activity: self.activity.clone(),
            discharge: vec![0.0; ns],
            charge: vec![0.0; ns],
            edge_flow: None,
        };
        for (i, s) in self.problem.stores.iter().enumerate() {
            let sigma = self.scale[self.problem.nodes[s.node.0].resource.0];
            if s.can_discharge() {
                solution.discharge[i] = (self.x[i] * sigma).min(s.max_discharge);
            }
            if s.can_charge() {
                solution.charge[i] = (self.y[i] * sigma).min(s.max_charge);
            }
        }
        solution
    }
}
