//! R1, R2 and R3 for one independent block, on a reduced LP.
//!
//! The method is the oracle's (progressive filling stage by stage, blocked
//! sets by primal witnesses, every optimum imposed exactly at the vertex that
//! attained it; see [`crate::oracle`]). What differs is the LP it runs on:
//!
//! - **Processes are merged into classes.** Processes with the same role
//!   whose LP columns are proportional end with equal satisfaction in the
//!   max-min fair result (the feasible set depends only on the weighted sum
//!   of their satisfactions, and levelling them never lowers the smaller), so
//!   one column stands for all of them.
//! - **Stores are merged per node.** Which store on a node supplies a flow
//!   does not affect what activities are feasible, only the node's total
//!   discharge and charge limits do. A resource part with a single node needs
//!   no store column at all: its balance row becomes
//!   `−discharge limit ≤ net production ≤ charge limit`.
//! - Rank rows, total rows and per-store columns are gone: R4 and R5 are
//!   computed afterwards by [`super::flow`].
//!
//! The fairness rows are `s − t ≥ 0` with no slack column: the blocked-set
//! LP maximises the candidates' own satisfactions, each capped a little
//! above `t` ([`WITNESS_CAP`]) so that the room there is gets spread over all
//! of them and most are cleared in one pass.
//!
//! ## Presolve, and a cautious second attempt
//!
//! Presolve is off: on LPs this small it costs more than the solve. Without
//! it HiGHS 1.14.2's primal simplex occasionally gives up on a trivially
//! small LP started from the slack basis (first seen on a shuffled copy of
//! `gen::random_consumers(9510)`, thirteen columns: it rejects a basis
//! change as numerically bad, has no other, and returns model status
//! "unknown"; its dual simplex fails on the same LP). The caller therefore
//! rebuilds the LP with presolve on, as the oracle runs, and solves again
//! before treating the failure as real. Such retries are counted.
//!
//! Two shortcuts cut the number of LPs: a stage with a single class needs no
//! blocked-set LP, and when there are several load (or producer) stages, one
//! LP first finds a leading run of them that can all be at demand at once.

use std::collections::HashMap;

use nova_highs::{Basis, ColIdx, Highs, RowIdx, Sense, INFINITY};

use crate::model::*;
use crate::oracle::{BLOCKED_TOL, LP_TOL};

/// Processes of one role with proportional columns.
#[derive(Clone, Debug)]
pub(crate) struct Class {
    pub role: Role,
    /// `(process, size)`: the process's column is `demand × size ×` the unit
    /// column below.
    pub members: Vec<(usize, f64)>,
    /// `(node, net production per unit)`.
    pub nodes: Vec<(usize, f64)>,
    /// `(limit, coefficient per unit)`.
    pub limits: Vec<(usize, f64)>,
}

/// One node's balance row.
pub(crate) struct NodeRow {
    pub node: usize,
    row: RowIdx,
    /// Aggregate discharge and charge columns; `None` when the node is a
    /// part on its own and the row is a range.
    cols: Option<(ColIdx, ColIdx)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LpStats {
    pub lp_solves: usize,
    pub simplex_iterations: i64,
    pub fill_rounds: usize,
    pub blocked_lps: usize,
    pub optimistic_lps: usize,
}

/// Logical identity of one LP inside a [`BlockLp::solve`] sequence.
///
/// Keying saved bases by logical identity and active class set (rather than by
/// a flat call counter) keeps a shift in the number of fill rounds or witness
/// passes from handing mismatched bases to later rounds or stages (issue #139).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
enum BasisKey {
    /// Leading-run optimistic LP for loads (`true`) or producers (`false`).
    Optimistic(bool),
    /// Entry LP (round 0) of progressive filling for `role`, used as fallback
    /// when a demand change alters the initial active set of `role`.
    StageEntry(usize),
    /// Progressive filling LP maximizing `t` for `role` with exact `unfrozen`
    /// class set hash.
    FillSet { role: usize, hash: u64 },
    /// Blocked-set witness LP for `role` with exact `candidates` class set hash.
    WitnessSet { role: usize, hash: u64 },
}

/// Deterministic FNV-1a hash of a sorted slice of class indices.
fn hash_classes(classes: &[usize]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &c in classes {
        h ^= c as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub(crate) struct BlockLp {
    h: Highs,
    pub classes: Vec<Class>,
    roles: Vec<Role>,
    role_of: Vec<usize>,
    /// Current `Σ demand × size` of each class, as built into the LP.
    weight: Vec<f64>,
    col_s: Vec<ColIdx>,
    col_t: Vec<ColIdx>,
    row_fair: Vec<RowIdx>,
    node_rows: Vec<NodeRow>,
    node_row_of_class: Vec<Vec<(RowIdx, f64)>>,
    limit_row_of_class: Vec<Vec<(RowIdx, f64)>>,
    costed: Vec<ColIdx>,
    bases: Vec<Basis>,
    basis_map: HashMap<BasisKey, usize>,
    new_bases: Vec<Basis>,
    new_basis_map: HashMap<BasisKey, usize>,
    /// Whether HiGHS's live basis matches `new_bases.last().or(bases.last())`.
    live_valid: bool,
    replay: bool,
    pub stats: LpStats,
    /// Lower bound currently imposed on each class's satisfaction.
    floor: Vec<f64>,
    /// Satisfaction of each class after the last successful solve.
    pub sat: Vec<f64>,
}

/// How far above the fair level a class is allowed to rise while the
/// blocked set is being found.
const WITNESS_CAP: f64 = 1e-3;

fn hi(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        INFINITY
    }
}

fn class_weight(problem: &Problem, class: &Class) -> f64 {
    class.members.iter().map(|&(p, size)| problem.processes[p].demand * size).sum()
}

/// What the block's LP is built from.
pub(crate) struct BlockShape<'a> {
    pub classes: Vec<Class>,
    /// `(node, alone, discharge limit, charge limit)`, limits in scaled flow.
    pub nodes: &'a [(usize, bool, f64, f64)],
    /// Edge indices with positive capacity among the block's nodes.
    pub edges: &'a [usize],
    pub limits: &'a [usize],
}

impl BlockLp {
    /// `cautious` leaves presolve on (see the module notes).
    pub fn new(problem: &Problem, scale: &[f64], shape: BlockShape, cautious: bool) -> Self {
        let mut h = Highs::new();
        h.set_option_f64("primal_feasibility_tolerance", LP_TOL);
        h.set_option_f64("dual_feasibility_tolerance", LP_TOL);
        h.set_option_str("parallel", "off");
        h.set_option_int("threads", 1);
        h.set_option_int("simplex_strategy", 4);
        if !cautious {
            // These LPs are too small for presolve to pay for itself.
            h.set_option_str("presolve", "off");
        }

        let classes = shape.classes;
        let mut roles: Vec<Role> = classes.iter().map(|c| c.role).collect();
        roles.sort();
        roles.dedup();
        let role_of: Vec<usize> =
            classes.iter().map(|c| roles.binary_search(&c.role).unwrap()).collect();
        let sigma = |node: usize| scale[problem.nodes[node].resource.0];

        // A class with no demand keeps the column it would have at demand 1,
        // fixed at zero.
        let weight: Vec<f64> = classes.iter().map(|c| class_weight(problem, c)).collect();
        let built = |c: usize| {
            if weight[c] > 0.0 {
                weight[c]
            } else {
                classes[c].members.iter().map(|m| m.1).sum::<f64>()
            }
        };
        let col_s: Vec<ColIdx> = (0..classes.len())
            .map(|c| h.add_column(0.0, 0.0, if weight[c] > 0.0 { 1.0 } else { 0.0 }))
            .collect();
        let col_t: Vec<ColIdx> = roles.iter().map(|_| h.add_column(0.0, 0.0, 0.0)).collect();

        let mut terms: Vec<Vec<(ColIdx, f64)>> = vec![Vec::new(); shape.nodes.len()];
        let mut local = std::collections::HashMap::new();
        for (i, n) in shape.nodes.iter().enumerate() {
            local.insert(n.0, i);
        }
        let mut class_nodes: Vec<Vec<(usize, f64)>> = vec![Vec::new(); classes.len()];
        for (c, class) in classes.iter().enumerate() {
            for &(node, unit) in &class.nodes {
                let i = local[&node];
                terms[i].push((col_s[c], unit * built(c) / sigma(node)));
                class_nodes[c].push((i, unit / sigma(node)));
            }
        }
        let mut store_cols: Vec<Option<(ColIdx, ColIdx)>> = Vec::with_capacity(shape.nodes.len());
        for (i, &(_, alone, xmax, ymax)) in shape.nodes.iter().enumerate() {
            if alone {
                store_cols.push(None);
            } else {
                let cx = h.add_column(0.0, 0.0, hi(xmax));
                let cy = h.add_column(0.0, 0.0, hi(ymax));
                terms[i].push((cx, 1.0));
                terms[i].push((cy, -1.0));
                store_cols.push(Some((cx, cy)));
            }
        }
        for &e in shape.edges {
            let edge = &problem.edges[e];
            let c = h.add_column(0.0, 0.0, hi(edge.capacity / sigma(edge.from.0)));
            terms[local[&edge.from.0]].push((c, -1.0));
            terms[local[&edge.to.0]].push((c, 1.0));
        }
        let mut node_rows = Vec::with_capacity(shape.nodes.len());
        for (i, &(node, alone, xmax, ymax)) in shape.nodes.iter().enumerate() {
            let row = if alone {
                h.add_row(-hi(xmax), hi(ymax), &terms[i])
            } else {
                h.add_row(0.0, 0.0, &terms[i])
            };
            node_rows.push(NodeRow { node, row, cols: store_cols[i] });
        }
        let node_row_of_class: Vec<Vec<(RowIdx, f64)>> = class_nodes
            .iter()
            .map(|list| list.iter().map(|&(i, unit)| (node_rows[i].row, unit)).collect())
            .collect();

        let row_fair: Vec<RowIdx> = (0..classes.len())
            .map(|c| {
                h.add_row(
                    -INFINITY,
                    INFINITY,
                    &[(col_s[c], 1.0), (col_t[role_of[c]], -1.0)],
                )
            })
            .collect();

        let mut limit_row_of_class: Vec<Vec<(RowIdx, f64)>> = vec![Vec::new(); classes.len()];
        for &l in shape.limits {
            let limit = &problem.limits[l];
            // Scale the row by its largest term at demand, as the oracle does.
            let mut m = 0.0f64;
            for &(p, c) in &limit.terms {
                let d = problem.processes[p.0].demand;
                m = m.max(c * if d > 0.0 { d } else { 1.0 });
            }
            let m = if m > 0.0 { m } else { 1.0 };
            let mut coeffs: Vec<(ColIdx, f64)> = Vec::new();
            let mut rows: Vec<(usize, f64)> = Vec::new();
            for (c, class) in classes.iter().enumerate() {
                if let Some(&(_, unit)) = class.limits.iter().find(|t| t.0 == l) {
                    coeffs.push((col_s[c], unit * built(c) / m));
                    rows.push((c, unit / m));
                }
            }
            let row = h.add_row(-INFINITY, hi(limit.max / m), &coeffs);
            for (c, unit) in rows {
                limit_row_of_class[c].push((row, unit));
            }
        }

        let n = classes.len();
        BlockLp {
            h,
            classes,
            roles,
            role_of,
            weight,
            col_s,
            col_t,
            row_fair,
            node_rows,
            node_row_of_class,
            limit_row_of_class,
            costed: Vec::new(),
            bases: Vec::new(),
            basis_map: HashMap::new(),
            new_bases: Vec::new(),
            new_basis_map: HashMap::new(),
            live_valid: false,
            replay: false,
            stats: LpStats::default(),
            floor: vec![0.0; n],
            sat: vec![0.0; n],
        }
    }

    pub fn columns(&self) -> usize {
        self.h.num_cols()
    }
    pub fn rows(&self) -> usize {
        self.h.num_rows()
    }

    /// Bring class columns in line with the problem's current demands.
    pub fn update_demands(&mut self, problem: &Problem) {
        for c in 0..self.classes.len() {
            let w = class_weight(problem, &self.classes[c]);
            if w == self.weight[c] {
                continue;
            }
            self.weight[c] = w;
            if w > 0.0 {
                for &(row, unit) in &self.node_row_of_class[c] {
                    self.h.set_coefficient(row, self.col_s[c], unit * w);
                }
                for &(row, unit) in &self.limit_row_of_class[c] {
                    self.h.set_coefficient(row, self.col_s[c], unit * w);
                }
            }
        }
    }

    /// Set one node's aggregate store limits (scaled flow).
    pub fn set_node_limits(&mut self, node: usize, xmax: f64, ymax: f64) {
        if let Some(r) = self.node_rows.iter().find(|r| r.node == node) {
            match r.cols {
                None => self.h.set_row_bounds(r.row, -hi(xmax), hi(ymax)),
                Some((cx, cy)) => {
                    self.h.set_col_bounds(cx, 0.0, hi(xmax));
                    self.h.set_col_bounds(cy, 0.0, hi(ymax));
                }
            }
        }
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

    fn lp(
        &mut self,
        primary: BasisKey,
        fallback: Option<BasisKey>,
    ) -> Result<Vec<f64>, nova_highs::SolveError> {
        if self.replay {
            let idx = self
                .basis_map
                .get(&primary)
                .or_else(|| fallback.and_then(|k| self.basis_map.get(&k)))
                .copied();
            if let Some(i) = idx {
                let basis = &self.bases[i];
                let live = self
                    .live_valid
                    .then(|| self.new_bases.last().or_else(|| self.bases.last()))
                    .flatten();
                if live != Some(basis) {
                    self.h.set_basis(basis);
                }
            }
        }
        let r = self.h.try_solve()?;
        if let Some(basis) = self.h.basis() {
            let idx = self.new_bases.len();
            self.new_bases.push(basis);
            self.new_basis_map.insert(primary, idx);
            if let Some(fb) = fallback {
                self.new_basis_map.insert(fb, idx);
            }
            self.live_valid = true;
        } else {
            self.live_valid = false;
        }
        self.stats.lp_solves += 1;
        self.stats.simplex_iterations += self.h.last_simplex_iterations().unwrap_or(0);
        Ok(r)
    }

    fn reset(&mut self) {
        self.objective(Sense::Minimize, &[]);
        for c in 0..self.classes.len() {
            let top = if self.weight[c] > 0.0 { 1.0 } else { 0.0 };
            self.h.set_col_bounds(self.col_s[c], 0.0, top);
            self.floor[c] = 0.0;
            self.h.set_row_bounds(self.row_fair[c], -INFINITY, INFINITY);
        }
        for &t in &self.col_t {
            self.h.set_col_bounds(t, 0.0, 0.0);
        }
    }

    /// Solve R1 to R3 for the block. On success `self.sat` holds every
    /// class's satisfaction.
    pub fn solve(&mut self) -> Result<(), nova_highs::SolveError> {
        self.stats = LpStats::default();
        self.new_bases.clear();
        self.new_basis_map.clear();
        self.replay = !self.bases.is_empty();
        let result = self.sequence();
        self.bases = std::mem::take(&mut self.new_bases);
        self.basis_map = std::mem::take(&mut self.new_basis_map);
        if result.is_err() {
            self.bases.clear();
            self.basis_map.clear();
            self.live_valid = false;
        }
        result
    }

    fn sequence(&mut self) -> Result<(), nova_highs::SolveError> {
        self.reset();
        let n = self.classes.len();
        let active: Vec<bool> = (0..n).map(|c| self.weight[c] > 0.0).collect();
        let mut done = vec![false; n];
        let mut last: Option<Vec<f64>> = None;
        let is_load = |r: &Role| matches!(r, Role::Load { .. });

        for loads in [true, false] {
            let stages: Vec<usize> = (0..self.roles.len())
                .filter(|&k| is_load(&self.roles[k]) == loads)
                .filter(|&k| (0..n).any(|c| self.role_of[c] == k && active[c]))
                .collect();
            // Several stages of one kind: one LP that pushes all of them
            // towards demand, earlier stages weighted more. Whatever leading
            // run of stages is entirely at demand in its solution is settled:
            // that vertex shows the run can be at demand together, and at
            // demand is the max-min fair answer whenever it is feasible.
            if stages.len() > 1 {
                let members: Vec<usize> =
                    (0..n).filter(|&c| active[c] && stages.contains(&self.role_of[c])).collect();
                let cols: Vec<ColIdx> = members.iter().map(|&c| self.col_s[c]).collect();
                self.objective(Sense::Maximize, &cols);
                for &c in &members {
                    let place = stages.iter().position(|&k| k == self.role_of[c]).unwrap();
                    let weight = f64::from(1u32 << (stages.len() - 1 - place).min(20));
                    self.h.set_col_cost(self.col_s[c], weight);
                }
                let sol = self.lp(BasisKey::Optimistic(loads), None)?;
                self.stats.optimistic_lps += 1;
                self.objective(Sense::Maximize, &[]);
                let at_demand = |c: usize| sol[self.col_s[c].raw() as usize] >= 1.0 - LP_TOL;
                let settled = stages
                    .iter()
                    .position(|&k| !members.iter().all(|&c| self.role_of[c] != k || at_demand(c)))
                    .unwrap_or(stages.len());
                for &c in &members {
                    if stages[..settled].contains(&self.role_of[c]) {
                        let v = sol[self.col_s[c].raw() as usize].clamp(0.0, 1.0);
                        self.h.set_col_bounds(self.col_s[c], v, 1.0);
                        self.floor[c] = v;
                        done[c] = true;
                    }
                }
                if settled > 0 {
                    last = Some(sol);
                }
            }
            for k in stages {
                let members: Vec<usize> =
                    (0..n).filter(|&c| self.role_of[c] == k && active[c] && !done[c]).collect();
                if members.is_empty() {
                    continue;
                }
                last = Some(self.fill_stage(k, &members)?);
            }
        }
        for c in 0..n {
            self.sat[c] = match (&last, active[c]) {
                (Some(sol), true) => sol[self.col_s[c].raw() as usize].clamp(0.0, 1.0),
                _ => 0.0,
            };
        }
        Ok(())
    }

    /// Progressive filling of one stage; the oracle's `fill_stage` on class
    /// columns.
    fn fill_stage(
        &mut self,
        k: usize,
        members: &[usize],
    ) -> Result<Vec<f64>, nova_highs::SolveError> {
        let tcol = self.col_t[k];
        let ti = tcol.raw() as usize;
        let value = |sol: &[f64], c: ColIdx| sol[c.raw() as usize];
        for &i in members {
            self.h.set_row_bounds(self.row_fair[i], 0.0, INFINITY);
        }
        self.h.set_col_bounds(tcol, 0.0, 1.0);
        let mut unfrozen: Vec<usize> = members.to_vec();
        let mut previous_t = -1.0f64;
        let mut froze_nothing = false;
        let mut sol;
        let mut rounds = 0usize;
        loop {
            let round = rounds;
            self.objective(Sense::Maximize, &[tcol]);
            let primary = BasisKey::FillSet { role: k, hash: hash_classes(&unfrozen) };
            let fallback = (round == 0).then_some(BasisKey::StageEntry(k));
            sol = self.lp(primary, fallback)?;
            self.stats.fill_rounds += 1;
            rounds += 1;
            let t = value(&sol, tcol).clamp(0.0, 1.0);
            let stalled =
                (froze_nothing && t - previous_t < BLOCKED_TOL) || rounds > members.len() + 1;
            previous_t = t;

            let blocked: Vec<usize> = if t >= 1.0 - LP_TOL || stalled || unfrozen.len() == 1 {
                // At demand, or a single class left: whatever limits `t`
                // limits everything that is left.
                std::mem::take(&mut unfrozen)
            } else {
                self.h.set_col_bounds(tcol, sol[ti].clamp(0.0, 1.0), 1.0);
                let mut candidates: Vec<usize> = unfrozen
                    .iter()
                    .copied()
                    .filter(|&i| value(&sol, self.col_s[i]) <= t + BLOCKED_TOL)
                    .collect();
                // At least one class is blocked. A lone candidate is it.
                // Otherwise ask how far the candidates can rise together
                // above `t`, each by at most `WITNESS_CAP`: one that rises
                // is not blocked. The cap spreads what room there is over
                // all of them, so that most are cleared in one pass.
                let top = (t + WITNESS_CAP).min(1.0);
                for &i in &candidates {
                    let lo = self.floor[i];
                    self.h.set_col_bounds(self.col_s[i], lo, top);
                }
                let all = candidates.clone();
                while candidates.len() > 1 {
                    let cols: Vec<ColIdx> = candidates.iter().map(|&i| self.col_s[i]).collect();
                    self.objective(Sense::Maximize, &cols);
                    let key = BasisKey::WitnessSet { role: k, hash: hash_classes(&candidates) };
                    sol = self.lp(key, None)?;
                    self.stats.blocked_lps += 1;
                    let before = candidates.len();
                    candidates.retain(|&i| value(&sol, self.col_s[i]) - t <= BLOCKED_TOL);
                    if candidates.len() == before {
                        break;
                    }
                }
                for &i in &all {
                    let lo = self.floor[i];
                    self.h.set_col_bounds(self.col_s[i], lo, 1.0);
                }
                unfrozen.retain(|i| !candidates.contains(i));
                candidates
            };
            froze_nothing = blocked.is_empty();
            for &i in &blocked {
                let floor = value(&sol, self.col_s[i]).min(t).clamp(0.0, 1.0);
                self.h.set_row_bounds(self.row_fair[i], -INFINITY, INFINITY);
                self.h.set_col_bounds(self.col_s[i], floor, 1.0);
                self.floor[i] = floor;
            }
            if unfrozen.is_empty() {
                break;
            }
        }
        self.objective(Sense::Maximize, &[]);
        Ok(sol)
    }
}
