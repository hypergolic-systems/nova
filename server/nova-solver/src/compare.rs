//! Direct comparison of two solutions of one problem: the test that a
//! solver returns what the oracle returns.
//!
//! ## Measure and tolerance
//!
//! Activities are compared as satisfactions (`|Δa| / demand`), store rates
//! as flow relative to the resource's scale `σ` ([`Problem::flow_scales`]).
//! Both are the dimensionless units in which the oracle and the fast solver
//! state their own tolerances, so one number serves every problem.
//!
//! [`TOL`] is `1e-6`, the tolerance of the invariant checkers
//! ([`crate::verify::TOL`]). It is not tighter because neither solver is
//! exact to more than that in the worst case: each decides which processes
//! are held at a fairness level with a margin of `1e-7`
//! ([`crate::oracle::BLOCKED_TOL`]), on LPs solved to `1e-9`, and the two
//! run different LPs. It is not looser because nothing observed needs it:
//! the largest difference between the two solvers over the random suites is
//! reported by the tests and is orders of magnitude smaller.

use crate::model::*;

/// Largest accepted difference, in satisfaction and in scaled flow.
pub const TOL: f64 = 1e-6;

/// Every process and store on which `a` and `b` differ by more than `tol`.
pub fn differences(problem: &Problem, a: &Solution, b: &Solution, tol: f64) -> Vec<String> {
    let mut out = Vec::new();
    for (i, p) in problem.processes.iter().enumerate() {
        let d = if p.demand > 0.0 { p.demand } else { 1.0 };
        let gap = (a.activity[i] - b.activity[i]).abs() / d;
        if !(gap <= tol) {
            out.push(format!(
                "process {i} ({}): activity {} against {} (demand {})",
                p.name, a.activity[i], b.activity[i], p.demand
            ));
        }
    }
    let scale = problem.flow_scales();
    for (i, s) in problem.stores.iter().enumerate() {
        let sigma = scale[problem.nodes[s.node.0].resource.0];
        let gap = (a.discharge[i] - b.discharge[i])
            .abs()
            .max((a.charge[i] - b.charge[i]).abs())
            / sigma;
        if !(gap <= tol) {
            out.push(format!(
                "store {i} ({}): discharge/charge {}/{} against {}/{}",
                s.name, a.discharge[i], a.charge[i], b.discharge[i], b.charge[i]
            ));
        }
    }
    out
}

/// The largest difference between `a` and `b` in the measure of
/// [`differences`].
pub fn worst(problem: &Problem, a: &Solution, b: &Solution) -> f64 {
    let mut worst = 0.0f64;
    for (i, p) in problem.processes.iter().enumerate() {
        let d = if p.demand > 0.0 { p.demand } else { 1.0 };
        worst = worst.max((a.activity[i] - b.activity[i]).abs() / d);
    }
    let scale = problem.flow_scales();
    for (i, s) in problem.stores.iter().enumerate() {
        let sigma = scale[problem.nodes[s.node.0].resource.0];
        worst = worst.max((a.discharge[i] - b.discharge[i]).abs() / sigma);
        worst = worst.max((a.charge[i] - b.charge[i]).abs() / sigma);
    }
    worst
}
