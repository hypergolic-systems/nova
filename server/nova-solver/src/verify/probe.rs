//! The feasible set of spec §3.3 as an LP, for the checkers that have to ask
//! "could this have been better?". Built independently of the oracle's model
//! so that a mistake in one is not silently shared by the other.

use nova_highs::{ColIdx, Highs, RowIdx, Sense, INFINITY};

use crate::model::*;

pub(crate) struct Probe {
    h: Highs,
    s: Vec<ColIdx>,
    x: Vec<ColIdx>,
    y: Vec<ColIdx>,
    costed: Vec<ColIdx>,
    /// Σ discharge per resource.
    total: Vec<RowIdx>,
    np: usize,
}

fn cap(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        INFINITY
    }
}

impl Probe {
    pub fn new(problem: &Problem) -> Self {
        let scale = problem.flow_scales();
        let mut h = Highs::new();
        h.set_option_f64("primal_feasibility_tolerance", 1e-9);
        h.set_option_f64("dual_feasibility_tolerance", 1e-9);
        h.set_option_str("parallel", "off");
        // One thread: these LPs are tiny, and waking HiGHS's worker pool costs
        // ten times the solve.
        h.set_option_int("threads", 1);
        let unit = |n: NodeId| scale[problem.nodes[n.0].resource.0];

        // One row of terms per node, filled entity by entity.
        let mut rows: Vec<Vec<(ColIdx, f64)>> = vec![Vec::new(); problem.nodes.len()];
        let mut s = Vec::new();
        for p in &problem.processes {
            let active = p.demand > 0.0;
            let col = h.add_column(0.0, 0.0, if active { 1.0 } else { 0.0 });
            s.push(col);
            if !active {
                continue;
            }
            for (node, per_unit) in p.net_by_node() {
                if per_unit != 0.0 {
                    rows[node.0].push((col, per_unit * p.demand / unit(node)));
                }
            }
        }
        let mut x = Vec::new();
        let mut y = Vec::new();
        for st in &problem.stores {
            let u = unit(st.node);
            let cx = h.add_column(0.0, 0.0, if st.can_discharge() { cap(st.max_discharge / u) } else { 0.0 });
            let cy = h.add_column(0.0, 0.0, if st.can_charge() { cap(st.max_charge / u) } else { 0.0 });
            rows[st.node.0].push((cx, 1.0));
            rows[st.node.0].push((cy, -1.0));
            x.push(cx);
            y.push(cy);
        }
        for ed in &problem.edges {
            if ed.capacity > 0.0 {
                let c = h.add_column(0.0, 0.0, cap(ed.capacity / unit(ed.from)));
                rows[ed.from.0].push((c, -1.0));
                rows[ed.to.0].push((c, 1.0));
            }
        }
        for terms in &rows {
            h.add_row(0.0, 0.0, terms);
        }
        for l in &problem.limits {
            let mut terms: Vec<(ColIdx, f64)> = Vec::new();
            for &(p, c) in &l.terms {
                let v = c * problem.processes[p.0].demand;
                if v > 0.0 {
                    match terms.iter_mut().find(|t| t.0 == s[p.0]) {
                        Some(t) => t.1 += v,
                        None => terms.push((s[p.0], v)),
                    }
                }
            }
            let big = terms.iter().map(|t| t.1).fold(0.0f64, f64::max);
            if big > 0.0 {
                for t in terms.iter_mut() {
                    t.1 /= big;
                }
                h.add_row(-INFINITY, cap(l.max / big), &terms);
            }
        }
        let mut total = Vec::new();
        for r in 0..problem.resources.len() {
            let terms: Vec<(ColIdx, f64)> = problem
                .stores
                .iter()
                .enumerate()
                .filter(|(_, st)| problem.nodes[st.node.0].resource.0 == r)
                .map(|(i, _)| (x[i], 1.0))
                .collect();
            total.push(h.add_row(-INFINITY, INFINITY, &terms));
        }
        Probe { h, s, x, y, costed: Vec::new(), total, np: problem.processes.len() }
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

    /// Lower bounds on every satisfaction (upper stays 1, or 0 for an
    /// inactive process).
    pub fn set_floors(&mut self, problem: &Problem, floors: &[f64]) {
        for i in 0..self.np {
            if problem.processes[i].demand > 0.0 {
                self.h.set_col_bounds(self.s[i], floors[i].clamp(0.0, 1.0), 1.0);
            }
        }
    }

    /// Pin every satisfaction to within `±band`.
    pub fn fix_sat(&mut self, problem: &Problem, sat: &[f64], band: &[f64]) {
        for i in 0..self.np {
            if problem.processes[i].demand > 0.0 {
                let lo = (sat[i] - band[i]).clamp(0.0, 1.0);
                let hi = (sat[i] + band[i]).clamp(0.0, 1.0);
                self.h.set_col_bounds(self.s[i], lo, hi);
            }
        }
    }

    /// The highest satisfaction process `p` can reach under the current
    /// bounds, or `None` if the bounds are infeasible.
    pub fn max_sat(&mut self, p: usize) -> Option<f64> {
        let col = self.s[p];
        self.objective(Sense::Maximize, &[col]);
        self.h.try_solve().ok().map(|v| v[col.raw() as usize])
    }

    /// Optimise the summed discharge (or charge) of the given stores, in flow
    /// units of each store's resource. Returns the per-store values.
    pub fn optimise_stores(&mut self, sense: Sense, stores: &[usize], charge: bool) -> Option<Vec<f64>> {
        let cols: Vec<ColIdx> = stores.iter().map(|&i| if charge { self.y[i] } else { self.x[i] }).collect();
        self.objective(sense, &cols);
        self.h.try_solve().ok().map(|v| cols.iter().map(|c| v[c.raw() as usize]).collect())
    }

    /// Minimise `Σ weight × rate` over the given store rates (`charge` selects
    /// which rate of the store). Returns every store's discharge and charge
    /// at the optimum, in flow units of each store's resource.
    pub fn minimise_weighted(&mut self, terms: &[(usize, bool, f64)]) -> Option<(Vec<f64>, Vec<f64>)> {
        for c in std::mem::take(&mut self.costed) {
            self.h.set_col_cost(c, 0.0);
        }
        for &(store, charge, weight) in terms {
            let col = if charge { self.y[store] } else { self.x[store] };
            self.h.set_col_cost(col, weight);
            self.costed.push(col);
        }
        self.h.set_sense(Sense::Minimize);
        let v = self.h.try_solve().ok()?;
        let pick = |cols: &[ColIdx]| cols.iter().map(|c| v[c.raw() as usize]).collect();
        Some((pick(&self.x), pick(&self.y)))
    }

    /// Add a row holding the summed discharge (or charge) of `stores` within
    /// `[min, max]`.
    pub fn hold_group_within(&mut self, stores: &[usize], charge: bool, min: f64, max: f64) {
        let terms: Vec<(ColIdx, f64)> =
            stores.iter().map(|&i| (if charge { self.y[i] } else { self.x[i] }, 1.0)).collect();
        self.h.add_row(min, max, &terms);
    }

    /// Cap a resource's total discharge (in units of its scale).
    pub fn cap_total_discharge(&mut self, resource: usize, max: f64) {
        self.h.set_row_bounds(self.total[resource], -INFINITY, max);
    }

    /// Add a row holding the summed discharge (or charge) of `stores` at or
    /// above `min`.
    pub fn hold_group(&mut self, stores: &[usize], charge: bool, min: f64) {
        let terms: Vec<(ColIdx, f64)> =
            stores.iter().map(|&i| (if charge { self.y[i] } else { self.x[i] }, 1.0)).collect();
        self.h.add_row(min, INFINITY, &terms);
    }
}
