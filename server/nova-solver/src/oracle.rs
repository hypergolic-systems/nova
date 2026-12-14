//! The reference solver. Correctness first, speed second.
//!
//! It computes the result of spec §4 literally, as a lexicographic sequence
//! of optimisations over one persistent LP:
//!
//! 1. **R1, R2 and R3 (activities).** The stages of [`Problem::stages`] are
//!    taken in order: load classes, then producers by curtail rank. Each stage
//!    is made lexicographically max-min fair by progressive filling:
//!    maximise the common satisfaction `t` of the stage's unfrozen processes;
//!    find which of them cannot exceed `t` in any solution; freeze those;
//!    repeat. Earlier stages stay frozen as lower bounds; later stages are
//!    free variables, so a later-stage producer can run to feed an
//!    earlier-stage load.
//! 2. **R4 (circulation).** With activities fixed, minimise total store
//!    discharge. (With activities fixed the resources are independent, and
//!    total charge differs from total discharge by a constant.)
//! 3. **R5 step 1 (drain rank).** With total discharge fixed, maximise the
//!    discharge of the highest-ranked stores, fix it, then the next rank, and
//!    so on. Then the same for charge, lowest rank first.
//! 4. **R5 steps 2 and 3 (split).** Per resource, with every rank group's
//!    total fixed, the quadratic "closest to proportional" objective is
//!    minimised, again by progressive filling. See [`crate::split`].
//!
//! ## Blocked-process test
//!
//! After maximising `t` to `t*`, a process is *blocked* if no solution with
//! every unfrozen process at `≥ t*` has it above `t*`. The set of blocked
//! processes is found with primal witnesses rather than dual signs: maximise
//! `Σ δ_p` over candidates with `δ_p ≤ s_p − t*`, `δ_p ≤ 1`. Any candidate
//! with `δ_p > 0` in the answer is not blocked and is dropped; repeat until
//! none is dropped. By convexity, if any candidate could exceed `t*` the sum
//! would be positive, so the loop ends exactly at the blocked set.
//!
//! ## Scaling and tolerances
//!
//! The LP is built in dimensionless variables, so that tolerances have one
//! meaning for every problem and rescaling a resource's unit changes nothing
//! (invariant 11):
//!
//! - a process is represented by its satisfaction `s = a / d` in `[0, 1]`;
//! - flows of resource `r` are divided by `σ_r`, the largest flow any single
//!   port of `r` asks for at full demand ([`Problem::flow_scales`]).
//!
//! All tolerances are absolute in those units:
//!
//! | constant | value | meaning |
//! |---|---|---|
//! | [`LP_TOL`] | 1e-9 | HiGHS primal and dual feasibility |
//! | [`BLOCKED_TOL`] | 1e-7 | a process that cannot exceed `t*` by this is blocked |
//!
//! ## Feasible starts
//!
//! A lexicographic sequence imposes each optimum on the LPs after it. The
//! usual way is with a little slack (`≥ optimum − ε`), but that makes the
//! feasible region a sliver whose width is `ε`, later stages spend the slack,
//! and a simplex method that has to *find* a feasible point in a sliver will
//! now and then report the LP infeasible. (An earlier version of this file
//! did that; the 5,023rd problem of the random suite was reported
//! infeasible.)
//!
//! Instead every optimum is imposed exactly, using the values of the vertex
//! that attained it, and the sequence is arranged so that each change to the
//! LP — a new floor, a row switched on or off, a new objective — leaves that
//! vertex feasible. HiGHS is told to use the primal simplex method, which
//! then continues from that vertex and never has to search for feasibility.
//! Concretely: a stage's `t` and `δ` columns are opened only when the stage
//! starts and are not closed again until the next solve; a frozen process's
//! floor is its own value in the last vertex; activities are pinned to their
//! values in the last vertex before R4.
//!
//! Tolerances are never used to decide whether a store is empty or full
//! (spec §6.2): that is an exact comparison in [`Store::can_discharge`].
//!
//! **Known limit.** A flow tolerance of `ε·σ_r` is a satisfaction error of
//! `ε·σ_r / (rate·demand)` for a small process: one whose flow is a
//! millionth of the largest on its resource has its satisfaction determined
//! only to about 1e-3 by step 1. HiGHS also discards matrix coefficients
//! below 1e-9, so a port smaller than `1e-9·σ_r` is invisible. A specialised
//! solver would not have this limit.
//!
//! ## Re-solving
//!
//! The LP is built once in [`Oracle::new`]. [`Oracle::set_demand`] and
//! [`Oracle::set_level`] touch a few bounds and coefficients. The next
//! [`Oracle::solve`] replays the whole sequence, but starts each LP from the
//! basis at which the same LP ended last time, so after a small change most
//! LPs need no simplex iterations. What remains is the fixed cost of each
//! HiGHS call, and the split LPs, which are rebuilt every time. `σ_r` is
//! fixed at construction.

use std::time::{Duration, Instant};

use nova_highs::{Basis, ColIdx, Highs, RowIdx, Sense, INFINITY};

use crate::model::*;
use crate::split;

/// HiGHS primal and dual feasibility tolerance.
pub const LP_TOL: f64 = 1e-9;
/// Margin below which a process counts as unable to exceed the fair level.
pub const BLOCKED_TOL: f64 = 1e-7;


/// A solve that did not produce a result (spec §6.6).
#[derive(Clone, Debug, PartialEq)]
pub enum SolveError {
    /// An LP in the named phase was not solved to optimality.
    Lp { phase: &'static str, status: nova_highs::SolveError },
    /// The R5 split for the named resource failed.
    Split { resource: String, status: String },
}

impl std::fmt::Display for SolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SolveError::Lp { phase, status } => write!(f, "LP failed in {phase}: {status:?}"),
            SolveError::Split { resource, status } => {
                write!(f, "split failed for {resource}: {status}")
            }
        }
    }
}
impl std::error::Error for SolveError {}

/// Counters and timings of the most recent [`Oracle::solve`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SolveStats {
    pub lp_solves: usize,
    pub simplex_iterations: i64,
    /// Number of "maximise t" LPs across all stages.
    pub fill_rounds: usize,
    /// Number of blocked-set LPs across all stages.
    pub blocked_lps: usize,
    /// Number of drain-rank LPs.
    pub rank_lps: usize,
    /// Resources whose split needed solving (R5 steps 2 and 3).
    pub split_resources: usize,
    /// LPs solved for those splits. Not included in `lp_solves`.
    pub split_lps: usize,
    /// "Minimise the largest fractional rate" LPs among `split_lps`.
    pub split_rounds: usize,
    pub split_simplex_iterations: i64,
    /// 1 if a replayed solve failed and was redone cold.
    pub cold_retries: usize,
    pub time_loads: Duration,
    pub time_producers: Duration,
    pub time_circulation: Duration,
    pub time_rank: Duration,
    pub time_split: Duration,
    pub time_total: Duration,
}

/// Size of the persistent LP.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ModelSize {
    pub columns: usize,
    pub rows: usize,
    pub nonzeros: usize,
}

struct RankGroup {
    resource: usize,
    rank: i32,
    stores: Vec<usize>,
    /// Row `Σ discharge` over the group; `None` when the resource has one rank.
    row_discharge: Option<RowIdx>,
    row_charge: Option<RowIdx>,
}

/// The reference solver, holding one problem and its LP.
pub struct Oracle {
    problem: Problem,
    h: Highs,
    scale: Vec<f64>,
    roles: Vec<Role>,
    role_of: Vec<usize>,
    col_s: Vec<ColIdx>,
    col_delta: Vec<ColIdx>,
    col_t: Vec<ColIdx>,
    col_x: Vec<ColIdx>,
    col_y: Vec<ColIdx>,
    col_e: Vec<Option<ColIdx>>,
    row_node: Vec<RowIdx>,
    row_fair: Vec<RowIdx>,
    row_limit: Vec<RowIdx>,
    limit_scale: Vec<f64>,
    row_total: Vec<RowIdx>,
    /// Rank groups, by resource, ordered by descending rank.
    groups: Vec<Vec<RankGroup>>,
    costed: Vec<ColIdx>,
    stats: SolveStats,
    /// Print each step to stderr (`NOVA_ORACLE_TRACE` set).
    trace: bool,
    /// The optimal basis of each LP of the previous solve, in sequence.
    bases: Vec<Basis>,
    /// Bases collected by the solve in progress.
    new_bases: Vec<Basis>,
    /// Whether the solve in progress starts each LP from `bases`.
    replay: bool,
}

/// Solve once with a fresh [`Oracle`].
pub fn solve(problem: &Problem) -> Result<Solution, SolveError> {
    Oracle::new(problem).solve()
}

fn hi(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        INFINITY
    }
}

impl Oracle {
    /// Build the LP. Panics if the problem is not valid
    /// ([`Problem::validate`]).
    pub fn new(problem: &Problem) -> Self {
        if let Err(e) = problem.validate() {
            panic!("{e}");
        }
        let problem = problem.clone();
        let scale = problem.flow_scales();
        let mut h = Highs::new();
        h.set_option_f64("primal_feasibility_tolerance", LP_TOL);
        h.set_option_f64("dual_feasibility_tolerance", LP_TOL);
        h.set_option_str("parallel", "off");
        // One thread: these LPs are tiny, and waking HiGHS's worker pool costs
        // ten times the solve.
        h.set_option_int("threads", 1);
        // Primal simplex: every LP in the sequence starts from the previous
        // LP's vertex, which the sequence keeps primal feasible (see
        // "Feasible starts"), so no LP needs a phase 1.
        h.set_option_int("simplex_strategy", 4);

        let mut roles: Vec<Role> = problem.processes.iter().map(|p| p.role).collect();
        roles.sort();
        roles.dedup();
        let role_of: Vec<usize> = problem
            .processes
            .iter()
            .map(|p| roles.binary_search(&p.role).unwrap())
            .collect();

        let np = problem.processes.len();
        let ns = problem.stores.len();
        let col_s: Vec<ColIdx> = problem
            .processes
            .iter()
            .map(|p| h.add_column(0.0, 0.0, if p.demand > 0.0 { 1.0 } else { 0.0 }))
            .collect();
        let col_delta: Vec<ColIdx> = (0..np).map(|_| h.add_column(0.0, 0.0, 0.0)).collect();
        let col_t: Vec<ColIdx> = roles.iter().map(|_| h.add_column(0.0, 0.0, 0.0)).collect();
        let mut col_x = Vec::with_capacity(ns);
        let mut col_y = Vec::with_capacity(ns);
        for s in &problem.stores {
            let sc = scale[problem.nodes[s.node.0].resource.0];
            let xmax = if s.can_discharge() { hi(s.max_discharge / sc) } else { 0.0 };
            let ymax = if s.can_charge() { hi(s.max_charge / sc) } else { 0.0 };
            col_x.push(h.add_column(0.0, 0.0, xmax));
            col_y.push(h.add_column(0.0, 0.0, ymax));
        }
        let col_e: Vec<Option<ColIdx>> = problem
            .edges
            .iter()
            .map(|e| {
                if e.capacity > 0.0 {
                    let sc = scale[problem.nodes[e.from.0].resource.0];
                    Some(h.add_column(0.0, 0.0, hi(e.capacity / sc)))
                } else {
                    None
                }
            })
            .collect();

        // Node balance: production + discharge + inflow = consumption + charge + outflow.
        let mut node_terms: Vec<Vec<(ColIdx, f64)>> = vec![Vec::new(); problem.nodes.len()];
        for (i, p) in problem.processes.iter().enumerate() {
            let d = if p.demand > 0.0 { p.demand } else { 1.0 };
            for (n, net) in p.net_by_node() {
                if net != 0.0 {
                    let sc = scale[problem.nodes[n.0].resource.0];
                    node_terms[n.0].push((col_s[i], net * d / sc));
                }
            }
        }
        for (i, s) in problem.stores.iter().enumerate() {
            node_terms[s.node.0].push((col_x[i], 1.0));
            node_terms[s.node.0].push((col_y[i], -1.0));
        }
        for (i, e) in problem.edges.iter().enumerate() {
            if let Some(c) = col_e[i] {
                node_terms[e.from.0].push((c, -1.0));
                node_terms[e.to.0].push((c, 1.0));
            }
        }
        let row_node: Vec<RowIdx> = node_terms.iter().map(|t| h.add_row(0.0, 0.0, t)).collect();

        // Fairness rows s_p − t_stage − δ_p ≥ 0, inactive until their stage.
        let row_fair: Vec<RowIdx> = (0..np)
            .map(|i| {
                h.add_row(
                    -INFINITY,
                    INFINITY,
                    &[(col_s[i], 1.0), (col_t[role_of[i]], -1.0), (col_delta[i], -1.0)],
                )
            })
            .collect();

        let mut row_limit = Vec::new();
        let mut limit_scale = Vec::new();
        for l in &problem.limits {
            let mut terms: Vec<(usize, f64)> = Vec::new();
            for &(p, c) in &l.terms {
                match terms.iter_mut().find(|(q, _)| *q == p.0) {
                    Some(t) => t.1 += c,
                    None => terms.push((p.0, c)),
                }
            }
            terms.retain(|t| t.1 > 0.0);
            let eff = |p: usize| {
                let d = problem.processes[p].demand;
                if d > 0.0 {
                    d
                } else {
                    1.0
                }
            };
            let m = terms.iter().map(|&(p, c)| c * eff(p)).fold(0.0f64, f64::max);
            let m = if m > 0.0 { m } else { 1.0 };
            let coeffs: Vec<(ColIdx, f64)> =
                terms.iter().map(|&(p, c)| (col_s[p], c * eff(p) / m)).collect();
            row_limit.push(h.add_row(-INFINITY, hi(l.max / m), &coeffs));
            limit_scale.push(m);
        }

        // Per-resource total discharge, and per-rank groups.
        let nr = problem.resources.len();
        let mut by_resource: Vec<Vec<usize>> = vec![Vec::new(); nr];
        for (i, s) in problem.stores.iter().enumerate() {
            by_resource[problem.nodes[s.node.0].resource.0].push(i);
        }
        let row_total: Vec<RowIdx> = by_resource
            .iter()
            .map(|stores| {
                let t: Vec<(ColIdx, f64)> = stores.iter().map(|&i| (col_x[i], 1.0)).collect();
                h.add_row(-INFINITY, INFINITY, &t)
            })
            .collect();
        let mut groups: Vec<Vec<RankGroup>> = Vec::with_capacity(nr);
        for (r, stores) in by_resource.iter().enumerate() {
            let mut ranks: Vec<i32> = stores.iter().map(|&i| problem.stores[i].drain_rank).collect();
            ranks.sort_by(|a, b| b.cmp(a));
            ranks.dedup();
            let multi = ranks.len() > 1;
            let mut gs = Vec::new();
            for rank in ranks {
                let members: Vec<usize> = stores
                    .iter()
                    .copied()
                    .filter(|&i| problem.stores[i].drain_rank == rank)
                    .collect();
                let (row_discharge, row_charge) = if multi {
                    let tx: Vec<(ColIdx, f64)> = members.iter().map(|&i| (col_x[i], 1.0)).collect();
                    let ty: Vec<(ColIdx, f64)> = members.iter().map(|&i| (col_y[i], 1.0)).collect();
                    (
                        Some(h.add_row(-INFINITY, INFINITY, &tx)),
                        Some(h.add_row(-INFINITY, INFINITY, &ty)),
                    )
                } else {
                    (None, None)
                };
                gs.push(RankGroup { resource: r, rank, stores: members, row_discharge, row_charge });
            }
            groups.push(gs);
        }

        Oracle {
            problem,
            h,
            scale,
            roles,
            role_of,
            col_s,
            col_delta,
            col_t,
            col_x,
            col_y,
            col_e,
            row_node,
            row_fair,
            row_limit,
            limit_scale,
            row_total,
            groups,
            costed: Vec::new(),
            stats: SolveStats::default(),
            trace: std::env::var_os("NOVA_ORACLE_TRACE").is_some(),
            bases: Vec::new(),
            new_bases: Vec::new(),
            replay: false,
        }
    }

    /// The problem as last modified.
    pub fn problem(&self) -> &Problem {
        &self.problem
    }

    /// Statistics of the most recent solve.
    pub fn stats(&self) -> &SolveStats {
        &self.stats
    }

    pub fn size(&self) -> ModelSize {
        ModelSize {
            columns: self.h.num_cols(),
            rows: self.h.num_rows(),
            nonzeros: self.h.num_nonzeros(),
        }
    }

    /// Change one process's demand. Cheap: a few coefficients.
    pub fn set_demand(&mut self, process: ProcessId, demand: f64) {
        assert!(demand.is_finite() && demand >= 0.0, "demand {demand}");
        let i = process.0;
        self.problem.processes[i].demand = demand;
        if demand > 0.0 {
            self.h.set_col_bounds(self.col_s[i], 0.0, 1.0);
            for (n, net) in self.problem.processes[i].net_by_node() {
                if net != 0.0 {
                    let sc = self.scale[self.problem.nodes[n.0].resource.0];
                    self.h.set_coefficient(self.row_node[n.0], self.col_s[i], net * demand / sc);
                }
            }
            for (li, l) in self.problem.limits.iter().enumerate() {
                let c: f64 = l.terms.iter().filter(|t| t.0 == process).map(|t| t.1).sum();
                if c > 0.0 {
                    self.h.set_coefficient(
                        self.row_limit[li],
                        self.col_s[i],
                        c * demand / self.limit_scale[li],
                    );
                }
            }
        } else {
            self.h.set_col_bounds(self.col_s[i], 0.0, 0.0);
        }
    }

    /// Change one store's level (for example to exactly zero when it
    /// empties). Cheap: two bounds.
    pub fn set_level(&mut self, store: StoreId, level: f64) {
        let i = store.0;
        let s = &mut self.problem.stores[i];
        assert!(level >= 0.0 && level <= s.capacity, "level {level}");
        s.level = level;
        let sc = self.scale[self.problem.nodes[s.node.0].resource.0];
        let xmax = if s.can_discharge() { hi(s.max_discharge / sc) } else { 0.0 };
        let ymax = if s.can_charge() { hi(s.max_charge / sc) } else { 0.0 };
        self.h.set_col_bounds(self.col_x[i], 0.0, xmax);
        self.h.set_col_bounds(self.col_y[i], 0.0, ymax);
    }

    /// Diagnostic for benchmarks: run the LP once more exactly as the last
    /// solve left it and return how long that took. Nothing changes, so the
    /// simplex method has no iterations to do; what is measured is the fixed
    /// cost of one HiGHS call at this model size.
    pub fn time_unchanged_lp(&mut self) -> Duration {
        let t = Instant::now();
        let _ = self.h.try_solve();
        t.elapsed()
    }

    fn objective(&mut self, sense: Sense, cols: &[ColIdx]) {
        for c in std::mem::take(&mut self.costed) {
            self.h.set_col_cost(c, 0.0);
        }
        for &c in cols {
            self.h.set_col_cost(c, 1.0);
        }
        self.costed = cols.to_vec();
        self.h.set_sense(sense);
    }

    fn lp(&mut self, phase: &'static str) -> Result<Vec<f64>, SolveError> {
        if self.replay {
            // Start from where this LP ended last time. After a small change
            // most LPs of the sequence end at the same vertex as before.
            if let Some(basis) = self.bases.get(self.stats.lp_solves) {
                self.h.set_basis(basis);
            }
        }
        let r = self.h.try_solve().map_err(|status| SolveError::Lp { phase, status })?;
        if let Some(basis) = self.h.basis() {
            self.new_bases.push(basis);
        }
        self.stats.lp_solves += 1;
        self.stats.simplex_iterations += self.h.last_simplex_iterations().unwrap_or(0);
        Ok(r)
    }

    /// Undo everything a previous solve imposed.
    fn reset(&mut self) {
        self.objective(Sense::Minimize, &[]);
        for (i, p) in self.problem.processes.iter().enumerate() {
            self.h.set_col_bounds(self.col_s[i], 0.0, if p.demand > 0.0 { 1.0 } else { 0.0 });
            self.h.set_col_bounds(self.col_delta[i], 0.0, 0.0);
            self.h.set_row_bounds(self.row_fair[i], -INFINITY, INFINITY);
        }
        for &t in &self.col_t {
            self.h.set_col_bounds(t, 0.0, 0.0);
        }
        for &r in &self.row_total {
            self.h.set_row_bounds(r, -INFINITY, INFINITY);
        }
        for g in self.groups.iter().flatten() {
            for row in [g.row_discharge, g.row_charge].into_iter().flatten() {
                self.h.set_row_bounds(row, -INFINITY, INFINITY);
            }
        }
    }

    /// Solve the current problem.
    ///
    /// The first solve is cold. Later solves on the same `Oracle` replay the
    /// sequence, starting each LP from the basis at which the same LP ended
    /// last time. A replayed LP does not have the feasible start described in
    /// the module notes, so if any LP of a replay fails the whole solve is
    /// redone cold before a failure is reported.
    pub fn solve(&mut self) -> Result<Solution, SolveError> {
        let start = Instant::now();
        let replay = !self.bases.is_empty();
        let result = match self.solve_sequence(replay) {
            Err(SolveError::Lp { .. }) if replay => {
                let trace = self.trace;
                *self = Oracle::new(&self.problem);
                self.trace = trace;
                let r = self.solve_sequence(false);
                self.stats.cold_retries = 1;
                r
            }
            r => r,
        };
        self.bases = std::mem::take(&mut self.new_bases);
        self.stats.time_total = start.elapsed();
        result
    }

    fn solve_sequence(&mut self, replay: bool) -> Result<Solution, SolveError> {
        self.stats = SolveStats::default();
        self.new_bases.clear();
        self.replay = replay;
        self.reset();

        let np = self.problem.processes.len();
        let ns = self.problem.stores.len();
        let mut sat = vec![0.0f64; np];
        let mut last: Option<Vec<f64>> = None;

        // ---- R1, R2, R3: activities --------------------------------------
        for k in 0..self.roles.len() {
            let stage_start = Instant::now();
            let members: Vec<usize> = (0..np)
                .filter(|&i| self.role_of[i] == k && self.problem.processes[i].demand > 0.0)
                .collect();
            if members.is_empty() {
                continue;
            }
            let sol = self.fill_stage(k, &members)?;
            last = Some(sol);
            let spent = stage_start.elapsed();
            match self.roles[k] {
                Role::Load { .. } => self.stats.time_loads += spent,
                Role::Producer { .. } => self.stats.time_producers += spent,
            }
        }
        if let Some(sol) = &last {
            for i in 0..np {
                if self.problem.processes[i].demand > 0.0 {
                    sat[i] = sol[self.col_s[i].raw() as usize].clamp(0.0, 1.0);
                    self.h.set_col_bounds(self.col_s[i], sat[i], sat[i]);
                }
            }
        }

        let mut x = vec![0.0f64; ns];
        let mut y = vec![0.0f64; ns];
        let mut e = vec![0.0f64; self.problem.edges.len()];

        if last.is_some() {
            // ---- R4: minimal circulation ----------------------------------
            let t0 = Instant::now();
            let cols = self.col_x.clone();
            self.objective(Sense::Minimize, &cols);
            let mut sol = self.lp("R4 circulation")?;
            let nr = self.problem.resources.len();
            let mut total_x = vec![0.0f64; nr];
            let mut total_y = vec![0.0f64; nr];
            for (i, s) in self.problem.stores.iter().enumerate() {
                let r = self.problem.nodes[s.node.0].resource.0;
                total_x[r] += sol[self.col_x[i].raw() as usize];
                total_y[r] += sol[self.col_y[i].raw() as usize];
            }
            for r in 0..nr {
                self.h.set_row_bounds(self.row_total[r], -INFINITY, total_x[r]);
            }
            self.stats.time_circulation = t0.elapsed();

            // ---- R5 step 1: drain rank ------------------------------------
            let t0 = Instant::now();
            let max_groups = self.groups.iter().map(|g| g.len()).max().unwrap_or(0);
            for charge in [false, true] {
                for level in 0..max_groups.saturating_sub(1) {
                    let mut cols: Vec<ColIdx> = Vec::new();
                    let mut touched: Vec<(usize, usize)> = Vec::new();
                    for (r, gs) in self.groups.iter().enumerate() {
                        let total = if charge { total_y[r] } else { total_x[r] };
                        if gs.len() < level + 2 || total <= LP_TOL {
                            continue;
                        }
                        // Discharge takes the highest rank first; charge the lowest.
                        let gi = if charge { gs.len() - 1 - level } else { level };
                        for &s in &gs[gi].stores {
                            cols.push(if charge { self.col_y[s] } else { self.col_x[s] });
                        }
                        touched.push((r, gi));
                    }
                    if cols.is_empty() {
                        continue;
                    }
                    self.objective(Sense::Maximize, &cols);
                    sol = self.lp("R5 drain rank")?;
                    self.stats.rank_lps += 1;
                    for (r, gi) in touched {
                        let g = &self.groups[r][gi];
                        let (row, cs) = if charge {
                            (g.row_charge, &self.col_y)
                        } else {
                            (g.row_discharge, &self.col_x)
                        };
                        let v: f64 = g.stores.iter().map(|&s| sol[cs[s].raw() as usize]).sum();
                        self.h.set_row_bounds(row.unwrap(), v, INFINITY);
                    }
                }
            }
            self.stats.time_rank = t0.elapsed();

            for i in 0..ns {
                x[i] = sol[self.col_x[i].raw() as usize].max(0.0);
                y[i] = sol[self.col_y[i].raw() as usize].max(0.0);
            }
            for (i, c) in self.col_e.iter().enumerate() {
                if let Some(c) = c {
                    e[i] = sol[c.raw() as usize].max(0.0);
                }
            }

            // ---- R5 steps 2, 3: split within rank -------------------------
            let t0 = Instant::now();
            for r in 0..nr {
                let groups: Vec<(i32, Vec<usize>)> =
                    self.groups[r].iter().map(|g| (g.rank, g.stores.clone())).collect();
                debug_assert!(self.groups[r].iter().all(|g| g.resource == r));
                let outcome = split::split_resource(
                    &self.problem,
                    ResourceId(r),
                    self.scale[r],
                    &groups,
                    &mut x,
                    &mut y,
                    &mut e,
                )
                .map_err(|status| SolveError::Split {
                    resource: self.problem.resources[r].name.clone(),
                    status,
                })?;
                if let Some(outcome) = outcome {
                    self.stats.split_resources += 1;
                    self.stats.split_lps += outcome.lps;
                    self.stats.split_rounds += outcome.rounds;
                    self.stats.split_simplex_iterations += outcome.simplex_iterations;
                }
            }
            self.stats.time_split = t0.elapsed();
        }

        let mut solution = Solution {
            // `+ 0.0` turns a negative zero from the LP into a plain zero.
            activity: (0..np).map(|i| sat[i] * self.problem.processes[i].demand + 0.0).collect(),
            discharge: vec![0.0; ns],
            charge: vec![0.0; ns],
            edge_flow: Some(vec![0.0; self.problem.edges.len()]),
        };
        for (i, s) in self.problem.stores.iter().enumerate() {
            let sc = self.scale[self.problem.nodes[s.node.0].resource.0];
            if s.can_discharge() {
                solution.discharge[i] = (x[i] * sc).min(s.max_discharge);
            }
            if s.can_charge() {
                solution.charge[i] = (y[i] * sc).min(s.max_charge);
            }
        }
        let flows = solution.edge_flow.as_mut().unwrap();
        for (i, ed) in self.problem.edges.iter().enumerate() {
            let sc = self.scale[self.problem.nodes[ed.from.0].resource.0];
            flows[i] = (e[i] * sc).min(ed.capacity);
        }
        Ok(solution)
    }

    /// Progressive filling of one stage. Returns the last LP solution, which
    /// satisfies every bound left in place.
    fn fill_stage(&mut self, k: usize, members: &[usize]) -> Result<Vec<f64>, SolveError> {
        let tcol = self.col_t[k];
        let ti = tcol.raw() as usize;
        let value = |sol: &[f64], c: ColIdx| sol[c.raw() as usize];
        for &i in members {
            self.h.set_row_bounds(self.row_fair[i], 0.0, INFINITY);
            self.h.set_col_bounds(self.col_delta[i], 0.0, 1.0);
        }
        self.h.set_col_bounds(tcol, 0.0, 1.0);
        let mut unfrozen: Vec<usize> = members.to_vec();
        let mut previous_t = -1.0f64;
        let mut froze_nothing = false;
        let mut sol;
        let mut rounds = 0usize;
        loop {
            self.objective(Sense::Maximize, &[tcol]);
            sol = self.lp("progressive filling: maximise t")?;
            self.stats.fill_rounds += 1;
            rounds += 1;
            let t = value(&sol, tcol).clamp(0.0, 1.0);
            if self.trace {
                let s: Vec<String> = unfrozen
                    .iter()
                    .map(|&i| format!("{}={:.9}", i, value(&sol, self.col_s[i])))
                    .collect();
                eprintln!("stage {k} round {rounds}: t={t:.12} unfrozen {}", s.join(" "));
            }
            // No progress after a round that froze nothing means the blocked
            // test and the LP disagree at the level of rounding; stop there.
            let stalled = (froze_nothing && t - previous_t < BLOCKED_TOL)
                || rounds > members.len() + 1;
            previous_t = t;

            let blocked: Vec<usize> = if t >= 1.0 - LP_TOL || stalled {
                // Everything left is at demand (or no further progress is
                // numerically possible): freeze all of it.
                std::mem::take(&mut unfrozen)
            } else {
                // Hold the level reached. The LP's own value of t is used, so
                // the vertex just found stays feasible.
                self.h.set_col_bounds(tcol, sol[ti].clamp(0.0, 1.0), 1.0);
                let mut candidates: Vec<usize> = unfrozen
                    .iter()
                    .copied()
                    .filter(|&i| value(&sol, self.col_s[i]) <= t + BLOCKED_TOL)
                    .collect();
                loop {
                    let cols: Vec<ColIdx> =
                        candidates.iter().map(|&i| self.col_delta[i]).collect();
                    self.objective(Sense::Maximize, &cols);
                    sol = self.lp("progressive filling: blocked set")?;
                    self.stats.blocked_lps += 1;
                    let before = candidates.len();
                    candidates.retain(|&i| value(&sol, self.col_delta[i]) <= BLOCKED_TOL);
                    if candidates.len() == before || candidates.is_empty() {
                        break;
                    }
                }
                unfrozen.retain(|i| !candidates.contains(i));
                candidates
            };
            froze_nothing = blocked.is_empty();
            if self.trace {
                eprintln!("stage {k} round {rounds}: freeze {blocked:?}");
            }
            for &i in &blocked {
                // The floor is what the process has in the vertex just found,
                // capped at the fair level: exact, and satisfied by that vertex.
                let floor = value(&sol, self.col_s[i]).min(t).clamp(0.0, 1.0);
                self.h.set_row_bounds(self.row_fair[i], -INFINITY, INFINITY);
                self.h.set_col_bounds(self.col_s[i], floor, 1.0);
            }
            if unfrozen.is_empty() {
                break;
            }
        }
        self.objective(Sense::Maximize, &[]);
        Ok(sol)
    }
}
