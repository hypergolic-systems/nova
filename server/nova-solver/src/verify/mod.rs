//! Invariant checkers for `specs/solver-spec.md` §8, numbers 1 to 11.
//!
//! Every checker takes a [`Problem`] and a [`Solution`] and returns the
//! violations it finds; an empty list is a pass. None of them looks at how the
//! solution was produced, so they can judge any solver.
//!
//! | # | function | how it decides |
//! |---|---|---|
//! | 1 | [`feasibility`] | direct arithmetic |
//! | 2 | [`conservation`] | direct arithmetic |
//! | 3 | [`reach`] | graph search and a max-flow routing test |
//! | 4 | [`store_limits`] | direct arithmetic |
//! | 5 | [`priority`] | one LP per process below demand |
//! | 6 | [`fairness`] | one LP per process below demand |
//! | 7 | [`work_conservation`] | one LP per process below demand |
//! | 8 | [`no_circulation`] | one LP |
//! | 9 | [`symmetry`] | direct comparison |
//! | 10 | [`determinism`] | re-solve a shuffled copy with the solver under test |
//! | 11 | [`scale_invariance`] | re-solve a rescaled copy with the solver under test |
//!
//! Three further checkers cover R5, which §8 only tests through symmetry:
//! [`drain_rank`], [`proportional_split`] and [`split_optimality`].
//!
//! ## How 5, 6 and 7 are read
//!
//! The spec states them in words that do not hold literally (see the crate
//! notes). They are implemented as three nested "could `p` have had more?"
//! questions over the feasible set, for each process `p` below its demand.
//! Stages are those of [`Problem::stages`].
//!
//! - **7, work conservation:** `p` cannot rise while every other process
//!   keeps at least what it has. (A violation is supply nobody is using.)
//! - **5, priority:** `p` cannot rise while every process in its own or an
//!   earlier stage keeps at least what it has. (A violation is `p` held back
//!   only by later-stage processes.)
//! - **6, fairness:** `p` cannot rise while every earlier-stage process, and
//!   every same-stage process that is no more satisfied than `p`, keeps at
//!   least what it has. (This is the definition of max-min fairness on a
//!   convex set.)
//!
//! Each allows strictly more trades than the one before, so a solution that
//! passes 6 passes 5 and 7. [`check_static`] uses that to skip work.
//!
//! ## Tolerances
//!
//! [`TOL`] is relative: to demand for satisfactions, to the resource's flow
//! scale `σ_r` ([`Problem::flow_scales`]) for rates. For the LP-backed
//! checkers a process's allowance is widened to `TOL / w_p`, where `w_p` is
//! the process's smallest port flow as a fraction of `σ_r`: an LP cannot
//! resolve the satisfaction of a process whose flows are lost in the
//! rounding of a much larger one.

mod maxflow;
mod probe;

use std::fmt;

use nova_highs::Sense;

use crate::model::*;
use maxflow::MaxFlow;
use probe::Probe;

/// Relative tolerance of every checker.
pub const TOL: f64 = 1e-6;

/// Relative first-order gap above which [`split_optimality`] reports.
pub const SPLIT_GAP: f64 = 1e-5;

/// How far, in flow as a fraction of the resource's scale, a value taken
/// from the solution is relaxed when it is imposed as a constraint on a
/// probe LP. Ten times the LP feasibility tolerance.
const FLOOR_RELAX: f64 = 1e-8;

/// Which invariant a violation is of. Numbers follow spec §8.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Invariant {
    Feasibility,
    Conservation,
    Reach,
    StoreLimits,
    Priority,
    Fairness,
    WorkConservation,
    NoCirculation,
    Symmetry,
    Determinism,
    ScaleInvariance,
    /// R5 step 1; not numbered in §8.
    DrainRank,
    /// R5 step 2; not numbered in §8.
    ProportionalSplit,
}

/// One failed check.
#[derive(Clone, Debug, PartialEq)]
pub struct Violation {
    pub invariant: Invariant,
    /// The entity concerned, by kind and name.
    pub subject: String,
    /// What was expected and what was found.
    pub detail: String,
    /// Size of the violation in the checker's own units (satisfaction, or
    /// flow as a fraction of the resource's scale).
    pub amount: f64,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} [{}]: {} (by {:.3e})", self.invariant, self.subject, self.detail, self.amount)
    }
}

fn violation(invariant: Invariant, subject: String, detail: String, amount: f64) -> Violation {
    Violation { invariant, subject, detail, amount }
}

fn shape(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = Vec::new();
    let mut bad = |what: &str, got: usize, want: usize| {
        if got != want {
            v.push(violation(
                Invariant::Feasibility,
                "solution".into(),
                format!("{what} has {got} entries, problem has {want}"),
                f64::INFINITY,
            ));
        }
    };
    bad("activity", s.activity.len(), problem.processes.len());
    bad("discharge", s.discharge.len(), problem.stores.len());
    bad("charge", s.charge.len(), problem.stores.len());
    if let Some(f) = &s.edge_flow {
        bad("edge_flow", f.len(), problem.edges.len());
    }
    if v.is_empty() {
        let all = s.activity.iter().chain(&s.discharge).chain(&s.charge);
        if all.chain(s.edge_flow.iter().flatten()).any(|x| !x.is_finite()) {
            v.push(violation(
                Invariant::Feasibility,
                "solution".into(),
                "contains a non-finite number".into(),
                f64::INFINITY,
            ));
        }
    }
    v
}

fn store_scale(problem: &Problem, scale: &[f64], store: usize) -> f64 {
    scale[problem.nodes[problem.stores[store].node.0].resource.0]
}

/// Net supply (positive) or demand (negative) the solution places at each
/// node: production − consumption + discharge − charge.
fn node_net(problem: &Problem, s: &Solution) -> Vec<f64> {
    let mut net = vec![0.0; problem.nodes.len()];
    for (i, p) in problem.processes.iter().enumerate() {
        for (n, per_unit) in p.net_by_node() {
            net[n.0] += per_unit * s.activity[i];
        }
    }
    for (i, st) in problem.stores.iter().enumerate() {
        net[st.node.0] += s.discharge[i] - s.charge[i];
    }
    net
}

/// Gross supply and demand at each node (not netted against each other
/// across entities, but a process that both draws and delivers at one node is
/// netted, as in the model).
fn node_gross(problem: &Problem, s: &Solution) -> (Vec<f64>, Vec<f64>) {
    let mut supply = vec![0.0; problem.nodes.len()];
    let mut demand = vec![0.0; problem.nodes.len()];
    for (i, p) in problem.processes.iter().enumerate() {
        for (n, per_unit) in p.net_by_node() {
            let v = per_unit * s.activity[i];
            if v > 0.0 {
                supply[n.0] += v;
            } else {
                demand[n.0] -= v;
            }
        }
    }
    for (i, st) in problem.stores.iter().enumerate() {
        supply[st.node.0] += s.discharge[i].max(0.0);
        demand[st.node.0] += s.charge[i].max(0.0);
    }
    (supply, demand)
}

/// **Invariant 1.** Activity bounds, store state (an empty store does not
/// discharge, a full one does not charge), non-negative rates, and activity
/// limits. Routing and rate limits are invariants 2 to 4.
pub fn feasibility(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let scale = problem.flow_scales();
    for (i, p) in problem.processes.iter().enumerate() {
        let a = s.activity[i];
        let slack = TOL * p.demand;
        if a < -slack || a > p.demand + slack {
            v.push(violation(
                Invariant::Feasibility,
                format!("process {}", p.name),
                format!("activity {a} outside [0, {}]", p.demand),
                if p.demand > 0.0 { (a - p.demand).max(-a) / p.demand } else { a.abs() },
            ));
        }
    }
    for (i, st) in problem.stores.iter().enumerate() {
        let sc = store_scale(problem, &scale, i);
        for (what, rate, allowed) in [
            ("discharge", s.discharge[i], st.level > 0.0),
            ("charge", s.charge[i], st.level < st.capacity),
        ] {
            if rate < -TOL * sc {
                v.push(violation(
                    Invariant::Feasibility,
                    format!("store {}", st.name),
                    format!("{what} rate {rate} is negative"),
                    -rate / sc,
                ));
            }
            if !allowed && rate > TOL * sc {
                v.push(violation(
                    Invariant::Feasibility,
                    format!("store {}", st.name),
                    format!(
                        "{what}s at {rate} with level {} of {} ({})",
                        st.level,
                        st.capacity,
                        if what == "charge" { "full" } else { "empty" }
                    ),
                    rate / sc,
                ));
            }
        }
    }
    for l in &problem.limits {
        let used: f64 = l.terms.iter().map(|&(p, c)| c * s.activity[p.0]).sum();
        let size: f64 = l.terms.iter().map(|&(p, c)| c * problem.processes[p.0].demand).sum();
        if used > l.max + TOL * size.max(l.max) {
            v.push(violation(
                Invariant::Feasibility,
                format!("limit {}", l.name),
                format!("uses {used} of {}", l.max),
                (used - l.max) / size.max(l.max).max(f64::MIN_POSITIVE),
            ));
        }
    }
    v
}

/// **Invariant 2.** Per resource, discharge plus production equals charge
/// plus consumption.
pub fn conservation(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let scale = problem.flow_scales();
    let net = node_net(problem, s);
    let mut by_resource = vec![0.0; problem.resources.len()];
    for (n, node) in problem.nodes.iter().enumerate() {
        by_resource[node.resource.0] += net[n];
    }
    for (r, &imbalance) in by_resource.iter().enumerate() {
        if imbalance.abs() > TOL * scale[r] {
            v.push(violation(
                Invariant::Conservation,
                format!("resource {}", problem.resources[r].name),
                format!(
                    "{} {} per second unaccounted for",
                    imbalance.abs(),
                    if imbalance > 0.0 { "produced or discharged" } else { "consumed or charged" }
                ),
                imbalance.abs() / scale[r],
            ));
        }
    }
    v
}

/// **Invariant 3.** Flows can be routed over the reach relation.
///
/// Two tests. First the direct one named in the spec: a store's discharge
/// does not exceed what the consumers and charging stores it reaches take
/// (and likewise for charge). Second, the complete one: per resource, a
/// max-flow over the edges delivers every supply to a demand. If the
/// solution carries edge flows, those are also checked against node balance
/// and edge capacity.
pub fn reach(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let scale = problem.flow_scales();
    let (supply, demand) = node_gross(problem, s);

    // Direct test, store by store.
    let reach_from: Vec<Vec<bool>> =
        (0..problem.nodes.len()).map(|n| problem.reachable_from(NodeId(n))).collect();
    for (i, st) in problem.stores.iter().enumerate() {
        let sc = store_scale(problem, &scale, i);
        let n = st.node.0;
        if s.discharge[i] > TOL * sc {
            let takers: f64 = (0..problem.nodes.len())
                .filter(|&m| reach_from[n][m])
                .map(|m| demand[m])
                .sum::<f64>()
                - s.charge[i].max(0.0);
            if s.discharge[i] > takers + TOL * sc {
                v.push(violation(
                    Invariant::Reach,
                    format!("store {}", st.name),
                    format!(
                        "discharges {} but everything it reaches takes only {takers}",
                        s.discharge[i]
                    ),
                    (s.discharge[i] - takers) / sc,
                ));
            }
        }
        if s.charge[i] > TOL * sc {
            let givers: f64 = (0..problem.nodes.len())
                .filter(|&m| reach_from[m][n])
                .map(|m| supply[m])
                .sum::<f64>()
                - s.discharge[i].max(0.0);
            if s.charge[i] > givers + TOL * sc {
                v.push(violation(
                    Invariant::Reach,
                    format!("store {}", st.name),
                    format!(
                        "charges at {} but everything that reaches it gives only {givers}",
                        s.charge[i]
                    ),
                    (s.charge[i] - givers) / sc,
                ));
            }
        }
    }

    // Complete test, resource by resource.
    for r in 0..problem.resources.len() {
        let nodes: Vec<usize> =
            (0..problem.nodes.len()).filter(|&n| problem.nodes[n].resource.0 == r).collect();
        if nodes.is_empty() {
            continue;
        }
        let total_supply: f64 = nodes.iter().map(|&n| supply[n]).sum();
        let total_demand: f64 = nodes.iter().map(|&n| demand[n]).sum();
        let sc = scale[r];
        let local: std::collections::HashMap<usize, usize> =
            nodes.iter().enumerate().map(|(k, &n)| (n, k)).collect();
        let src = nodes.len();
        let dst = nodes.len() + 1;
        let mut mf = MaxFlow::new(nodes.len() + 2, 1e-12 * sc.max(total_supply));
        for (&n, &k) in &local {
            if supply[n] > 0.0 {
                mf.add(src, k, supply[n]);
            }
            if demand[n] > 0.0 {
                mf.add(k, dst, demand[n]);
            }
        }
        for ed in &problem.edges {
            if let (Some(&a), Some(&b)) = (local.get(&ed.from.0), local.get(&ed.to.0)) {
                if ed.capacity > 0.0 {
                    mf.add(a, b, ed.capacity.min(total_supply + sc));
                }
            }
        }
        let routed = mf.run(src, dst);
        let stuck = total_supply.max(total_demand) - routed;
        if stuck > TOL * sc * (nodes.len() as f64).max(1.0) {
            let side = mf.source_side(src);
            let mut names: Vec<&str> = nodes
                .iter()
                .filter(|&&n| side[local[&n]])
                .map(|&n| problem.nodes[n].name.as_str())
                .collect();
            names.sort();
            v.push(violation(
                Invariant::Reach,
                format!("resource {}", problem.resources[r].name),
                format!(
                    "supply {total_supply}, demand {total_demand}, only {routed} can be routed; \
                     surplus is stuck at nodes {names:?}"
                ),
                stuck / sc,
            ));
        }
    }

    // The solver's own routing, if it gave one.
    if let Some(flow) = &s.edge_flow {
        let mut net = node_net(problem, s);
        for (i, ed) in problem.edges.iter().enumerate() {
            let sc = scale[problem.nodes[ed.from.0].resource.0];
            if flow[i] < -TOL * sc || flow[i] > ed.capacity + TOL * sc {
                v.push(violation(
                    Invariant::Reach,
                    format!("edge {} -> {}", problem.nodes[ed.from.0].name, problem.nodes[ed.to.0].name),
                    format!("flow {} outside [0, {}]", flow[i], ed.capacity),
                    (flow[i] - ed.capacity).max(-flow[i]) / sc,
                ));
            }
            net[ed.from.0] -= flow[i];
            net[ed.to.0] += flow[i];
        }
        for (n, node) in problem.nodes.iter().enumerate() {
            let sc = scale[node.resource.0];
            if net[n].abs() > TOL * sc {
                v.push(violation(
                    Invariant::Reach,
                    format!("node {}", node.name),
                    format!("reported edge flows leave {} unbalanced", net[n]),
                    net[n].abs() / sc,
                ));
            }
        }
    }
    v
}

/// **Invariant 4.** No store exceeds its own discharge or charge limit.
pub fn store_limits(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let scale = problem.flow_scales();
    for (i, st) in problem.stores.iter().enumerate() {
        let sc = store_scale(problem, &scale, i);
        for (what, rate, max) in
            [("discharge", s.discharge[i], st.max_discharge), ("charge", s.charge[i], st.max_charge)]
        {
            if rate > max + TOL * sc {
                v.push(violation(
                    Invariant::StoreLimits,
                    format!("store {}", st.name),
                    format!("{what} {rate} exceeds limit {max}"),
                    (rate - max) / sc,
                ));
            }
        }
    }
    v
}

#[derive(Copy, Clone, PartialEq)]
enum Question {
    WorkConservation,
    Priority,
    Fairness,
}

/// Relative size of each process on its resources: smallest port flow at
/// demand over the resource's scale. 1 for a process with no ports.
fn weights(problem: &Problem, scale: &[f64]) -> Vec<f64> {
    problem
        .processes
        .iter()
        .map(|p| {
            p.net_by_node()
                .iter()
                .filter(|(_, r)| *r != 0.0)
                .map(|(n, r)| r.abs() * p.demand / scale[problem.nodes[n.0].resource.0])
                .fold(1.0f64, f64::min)
        })
        .collect()
}

fn could_have_more(problem: &Problem, s: &Solution, question: Question) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let np = problem.processes.len();
    let sat: Vec<f64> = (0..np).map(|i| s.satisfaction(problem, ProcessId(i)).clamp(0.0, 1.0)).collect();
    let stages = problem.stages();
    let mut stage_of = vec![usize::MAX; np];
    for (k, members) in stages.iter().enumerate() {
        for p in members {
            stage_of[p.0] = k;
        }
    }
    let scale = problem.flow_scales();
    let w = weights(problem, &scale);
    // A solution carries rounding noise of about the LP tolerance in flow,
    // which is `relax[q]` in the satisfaction of process q; floors are
    // lowered by that much so that noise cannot make them contradictory. All
    // floors together then free at most `np × FLOOR_RELAX` of flow, and the
    // gain that counts as a violation is set above that.
    let relax: Vec<f64> = w.iter().map(|w| FLOOR_RELAX / w.max(FLOOR_RELAX)).collect();
    let budget = TOL + 2.0 * np as f64 * FLOOR_RELAX;
    let allow: Vec<f64> = w.iter().map(|w| budget / w.max(budget)).collect();
    let invariant = match question {
        Question::WorkConservation => Invariant::WorkConservation,
        Question::Priority => Invariant::Priority,
        Question::Fairness => Invariant::Fairness,
    };
    let mut probe = Probe::new(problem);
    for p in 0..np {
        if problem.processes[p].demand <= 0.0 || sat[p] >= 1.0 - allow[p] {
            continue;
        }
        let k = stage_of[p];
        let floors = |times: f64| -> Vec<f64> {
            (0..np)
                .map(|q| {
                    let holds = q == p
                        || match question {
                            Question::WorkConservation => true,
                            Question::Priority => stage_of[q] <= k,
                            Question::Fairness => {
                                stage_of[q] < k
                                    || (stage_of[q] == k
                                        && sat[q] <= sat[p] + allow[p] + allow[q])
                            }
                        };
                    if holds && stage_of[q] != usize::MAX {
                        sat[q] - times * relax[q]
                    } else {
                        0.0
                    }
                })
                .collect()
        };
        probe.set_floors(problem, &floors(1.0));
        let name = &problem.processes[p].name;
        let Some(best) = probe.max_sat(p) else {
            v.push(violation(
                invariant,
                format!("process {name}"),
                "the solution's own activities are not feasible together".into(),
                f64::INFINITY,
            ));
            continue;
        };
        let mut gain = best - sat[p];
        if gain > allow[p] {
            // Lowering the floors frees a little supply, and a chain of
            // converters can multiply that into a visible gain. The best
            // value is concave in the amount of lowering, so extrapolating
            // from two amounts back to none never understates the true gain.
            probe.set_floors(problem, &floors(2.0));
            if let Some(best2) = probe.max_sat(p) {
                gain = 2.0 * best - best2 - sat[p];
            }
        }
        if gain > allow[p] {
            let cost = match question {
                Question::WorkConservation => "with no other process giving anything up",
                Question::Priority => "at the expense of later stages only",
                Question::Fairness => {
                    "at the expense only of later stages and of better-satisfied \
                     processes in its own stage"
                }
            };
            v.push(violation(
                invariant,
                format!("process {name}"),
                format!(
                    "satisfaction is {:.9} but {:.9} is possible {cost}",
                    sat[p],
                    sat[p] + gain
                ),
                gain,
            ));
        }
    }
    v
}

/// **Invariant 5** (R1, and R3's order of producers). No process is held
/// back only by processes in later stages.
///
/// The spec's wording ("lowering every lower-class demand to zero does not
/// change any higher-class activity") is false whenever a lower-class
/// process supplies or relieves a higher-class one, so it is not used here.
pub fn priority(problem: &Problem, s: &Solution) -> Vec<Violation> {
    could_have_more(problem, s, Question::Priority)
}

/// **Invariant 6** (R2). Within a stage, no process's satisfaction can be
/// raised without lowering that of a process whose satisfaction is equal or
/// lower, or of a process in an earlier stage.
pub fn fairness(problem: &Problem, s: &Solution) -> Vec<Violation> {
    could_have_more(problem, s, Question::Fairness)
}

/// **Invariant 7.** No process below demand could run harder with every
/// other process keeping what it has.
///
/// The spec's wording ("at least one of its inputs has no spare feasible
/// supply") does not cover a process held back by an output with nowhere to
/// go or by an activity limit; this form does.
pub fn work_conservation(problem: &Problem, s: &Solution) -> Vec<Violation> {
    could_have_more(problem, s, Question::WorkConservation)
}

/// **Invariant 8** (R4). With the solution's activities, no routing
/// discharges less in total. (Activities are fixed by R1 to R3, so this is
/// "removing any discharge-and-charge pair would violate R1 to R3".)
pub fn no_circulation(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let np = problem.processes.len();
    let nr = problem.resources.len();
    let sat: Vec<f64> = (0..np).map(|i| s.satisfaction(problem, ProcessId(i))).collect();
    let scale = problem.flow_scales();
    let relax: Vec<f64> =
        weights(problem, &scale).iter().map(|w| FLOOR_RELAX / w.max(FLOOR_RELAX)).collect();
    // Least total discharge per resource, with activities pinned to within
    // `times × relax` of the solution's.
    let least = |times: f64| -> Option<Vec<f64>> {
        let band: Vec<f64> = relax.iter().map(|r| r * times).collect();
        let mut probe = Probe::new(problem);
        probe.fix_sat(problem, &sat, &band);
        let all: Vec<usize> = (0..problem.stores.len()).collect();
        let best = probe.optimise_stores(Sense::Minimize, &all, false)?;
        let mut out = vec![0.0; nr];
        for (i, st) in problem.stores.iter().enumerate() {
            out[problem.nodes[st.node.0].resource.0] += best[i];
        }
        Some(out)
    };
    let Some(mut floor) = least(1.0) else {
        v.push(violation(
            Invariant::NoCirculation,
            "solution".into(),
            "the solution's activities admit no routing at all".into(),
            f64::INFINITY,
        ));
        return v;
    };
    let mut actual = vec![0.0; nr];
    for (i, st) in problem.stores.iter().enumerate() {
        let r = problem.nodes[st.node.0].resource.0;
        actual[r] += s.discharge[i] / scale[r];
    }
    if (0..nr).any(|r| actual[r] > floor[r] + TOL) {
        // The band on activities lowers what is needed; the least discharge
        // is convex in the band, so extrapolating back to no band never
        // understates it by more than the true excess.
        if let Some(wider) = least(2.0) {
            for r in 0..nr {
                floor[r] = 2.0 * floor[r] - wider[r];
            }
        }
    }
    for r in 0..nr {
        if actual[r] > floor[r] + TOL {
            v.push(violation(
                Invariant::NoCirculation,
                format!("resource {}", problem.resources[r].name),
                format!(
                    "stores discharge {} in total where {} suffices; the excess only recharges other stores",
                    actual[r] * scale[r],
                    floor[r] * scale[r]
                ),
                actual[r] - floor[r],
            ));
        }
    }
    v
}

/// **Invariant 9.** Identical stores on the same node get identical rates,
/// and identical processes get identical activities.
pub fn symmetry(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let scale = problem.flow_scales();
    for i in 0..problem.stores.len() {
        for j in i + 1..problem.stores.len() {
            let (a, b) = (&problem.stores[i], &problem.stores[j]);
            let same = a.node == b.node
                && a.level == b.level
                && a.capacity == b.capacity
                && a.max_discharge == b.max_discharge
                && a.max_charge == b.max_charge
                && a.drain_rank == b.drain_rank;
            if !same {
                continue;
            }
            let sc = store_scale(problem, &scale, i);
            let gap = (s.discharge[i] - s.discharge[j]).abs().max((s.charge[i] - s.charge[j]).abs());
            if gap > TOL * sc {
                v.push(violation(
                    Invariant::Symmetry,
                    format!("stores {} and {}", a.name, b.name),
                    format!(
                        "identical, but discharge {} vs {} and charge {} vs {}",
                        s.discharge[i], s.discharge[j], s.charge[i], s.charge[j]
                    ),
                    gap / sc,
                ));
            }
        }
    }
    let w = weights(problem, &scale);
    for i in 0..problem.processes.len() {
        for j in i + 1..problem.processes.len() {
            let (a, b) = (&problem.processes[i], &problem.processes[j]);
            if a.role != b.role || a.demand != b.demand || a.net_by_node() != b.net_by_node() {
                continue;
            }
            // A shared activity limit with unequal coefficients breaks the symmetry.
            let same_limits = problem.limits.iter().all(|l| {
                let c = |p: usize| l.terms.iter().filter(|t| t.0 .0 == p).map(|t| t.1).sum::<f64>();
                c(i) == c(j)
            });
            if !same_limits || a.demand <= 0.0 {
                continue;
            }
            let gap = (s.activity[i] - s.activity[j]).abs() / a.demand;
            if gap > 2.0 * TOL / w[i].max(TOL) {
                v.push(violation(
                    Invariant::Symmetry,
                    format!("processes {} and {}", a.name, b.name),
                    format!("identical, but activity {} vs {}", s.activity[i], s.activity[j]),
                    gap,
                ));
            }
        }
    }
    v
}

/// Differences between two solutions of the same problem, reported under
/// `invariant`. `rate_factor[r]` is what the second solution's store rates of
/// resource `r` must be divided by before comparing.
fn differences(
    problem: &Problem,
    a: &Solution,
    b: &Solution,
    rate_factor: &[f64],
    invariant: Invariant,
    what: &str,
) -> Vec<Violation> {
    let mut v = Vec::new();
    let scale = problem.flow_scales();
    let w = weights(problem, &scale);
    for (i, p) in problem.processes.iter().enumerate() {
        if p.demand <= 0.0 {
            continue;
        }
        let gap = (a.activity[i] - b.activity[i]).abs() / p.demand;
        if gap > 2.0 * TOL / w[i].max(TOL) {
            v.push(violation(
                invariant,
                format!("process {}", p.name),
                format!("activity {} became {} {what}", a.activity[i], b.activity[i]),
                gap,
            ));
        }
    }
    for (i, st) in problem.stores.iter().enumerate() {
        let r = problem.nodes[st.node.0].resource.0;
        for (name, x, y) in [
            ("discharge", a.discharge[i], b.discharge[i] / rate_factor[r]),
            ("charge", a.charge[i], b.charge[i] / rate_factor[r]),
        ] {
            let gap = (x - y).abs() / scale[r];
            if gap > 10.0 * TOL {
                v.push(violation(
                    invariant,
                    format!("store {}", st.name),
                    format!("{name} {x} became {y} {what}"),
                    gap,
                ));
            }
        }
    }
    v
}

/// **Invariant 10.** The solver under test gives the same activities and
/// store rates for a copy of the problem with every list shuffled.
pub fn determinism(
    problem: &Problem,
    s: &Solution,
    solver: &mut dyn FnMut(&Problem) -> Option<Solution>,
    seed: u64,
) -> Vec<Violation> {
    let (shuffled, perm) = problem.permuted(seed);
    let Some(other) = solver(&shuffled) else {
        return vec![violation(
            Invariant::Determinism,
            "solution".into(),
            format!("solver failed on the problem shuffled with seed {seed}"),
            f64::INFINITY,
        )];
    };
    let ones = vec![1.0; problem.resources.len()];
    differences(
        problem,
        s,
        &perm.restore(&other),
        &ones,
        Invariant::Determinism,
        &format!("when entities were added in another order (seed {seed})"),
    )
}

/// **Invariant 11.** The solver under test gives the same activities (and
/// store rates scaled accordingly) when one resource's unit is rescaled.
pub fn scale_invariance(
    problem: &Problem,
    s: &Solution,
    solver: &mut dyn FnMut(&Problem) -> Option<Solution>,
    resource: ResourceId,
    factor: f64,
) -> Vec<Violation> {
    let rescaled = problem.rescaled(resource, factor);
    let name = &problem.resources[resource.0].name;
    let Some(other) = solver(&rescaled) else {
        return vec![violation(
            Invariant::ScaleInvariance,
            format!("resource {name}"),
            format!("solver failed with the unit scaled by {factor}"),
            f64::INFINITY,
        )];
    };
    let mut factors = vec![1.0; problem.resources.len()];
    factors[resource.0] = factor;
    differences(
        problem,
        s,
        &other,
        &factors,
        Invariant::ScaleInvariance,
        &format!("when the unit of {name} was scaled by {factor}"),
    )
}

/// **R5 step 1.** With the solution's activities and no more total discharge
/// than the solution uses, no routing takes more from a higher drain rank
/// (given what the ranks above it give), nor puts more charge into a lower
/// rank (given the ranks below it).
pub fn drain_rank(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let Some(first) = rank_bests(problem, s, 1.0) else {
        return vec![violation(
            Invariant::DrainRank,
            "solution".into(),
            "the solution's rates admit no routing".into(),
            f64::INFINITY,
        )];
    };
    let mut bests: Vec<f64> = first.iter().map(|g| g.best).collect();
    if first.iter().any(|g| g.best > g.actual + TOL) {
        // As in `no_circulation`: remove the part of the gain that is only
        // the activity band, by extrapolating from two band widths.
        if let Some(wider) = rank_bests(problem, s, 2.0) {
            for (b, w) in bests.iter_mut().zip(&wider) {
                *b = 2.0 * *b - w.best;
            }
        }
    }
    let scale = problem.flow_scales();
    let mut out = Vec::new();
    for (g, best) in first.iter().zip(bests) {
        if best > g.actual + TOL {
            let sc = scale[g.resource];
            out.push(violation(
                Invariant::DrainRank,
                format!("resource {} rank {}", problem.resources[g.resource].name, g.rank),
                format!(
                    "{} {} where {} is possible before using {} ranks",
                    if g.charge { "charges" } else { "discharges" },
                    g.actual * sc,
                    best * sc,
                    if g.charge { "higher" } else { "lower" }
                ),
                best - g.actual,
            ));
        }
    }
    out
}

struct RankBest {
    resource: usize,
    rank: i32,
    charge: bool,
    /// What the solution moves through this rank, in units of the scale.
    actual: f64,
    /// The most that could move through it, given the ranks before it.
    best: f64,
}

/// For every rank group but the last of every resource with several ranks,
/// in the order R5 takes them: what the solution does and what is possible.
/// Activities are pinned to within `times` the noise allowance.
fn rank_bests(problem: &Problem, s: &Solution, times: f64) -> Option<Vec<RankBest>> {
    let scale = problem.flow_scales();
    let np = problem.processes.len();
    let sat: Vec<f64> = (0..np).map(|i| s.satisfaction(problem, ProcessId(i))).collect();
    let band: Vec<f64> = weights(problem, &scale)
        .iter()
        .map(|w| times * FLOOR_RELAX / w.max(FLOOR_RELAX))
        .collect();
    // Constraints taken from the solution get a slack well inside TOL, so
    // that a handful of them cannot add up to a reportable gain.
    let slack = TOL / 50.0;
    let mut probe: Option<Probe> = None;
    let mut out = Vec::new();
    for r in 0..problem.resources.len() {
        let stores: Vec<usize> = (0..problem.stores.len())
            .filter(|&i| problem.nodes[problem.stores[i].node.0].resource.0 == r)
            .collect();
        let mut ranks: Vec<i32> = stores.iter().map(|&i| problem.stores[i].drain_rank).collect();
        ranks.sort();
        ranks.dedup();
        if ranks.len() < 2 {
            continue;
        }
        let probe = probe.get_or_insert_with(|| {
            let mut p = Probe::new(problem);
            p.fix_sat(problem, &sat, &band);
            p
        });
        let total: f64 = stores.iter().map(|&i| s.discharge[i]).sum::<f64>() / scale[r];
        probe.cap_total_discharge(r, total + slack);
        for charge in [false, true] {
            // Discharge: highest rank first. Charge: lowest rank first.
            let order: Vec<i32> =
                if charge { ranks.clone() } else { ranks.iter().rev().copied().collect() };
            for &rank in &order[..order.len() - 1] {
                let group: Vec<usize> = stores
                    .iter()
                    .copied()
                    .filter(|&i| problem.stores[i].drain_rank == rank)
                    .collect();
                let actual: f64 = group
                    .iter()
                    .map(|&i| if charge { s.charge[i] } else { s.discharge[i] })
                    .sum::<f64>()
                    / scale[r];
                let best: f64 =
                    probe.optimise_stores(Sense::Maximize, &group, charge)?.iter().sum();
                out.push(RankBest { resource: r, rank, charge, actual, best });
                probe.hold_group(&group, charge, actual - slack);
            }
        }
    }
    Some(out)
}

/// **R5 step 2**, for stores that share a node and a rank (so that reach
/// cannot be what separates them): every such store drains at the same
/// fraction of its level per second, except stores held below that by their
/// own rate limit. Likewise for charge and free capacity.
///
/// This is the exact optimality condition of the R5 objective for such a
/// group. It does not test the split between stores on different nodes.
pub fn proportional_split(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let scale = problem.flow_scales();
    let mut groups: std::collections::BTreeMap<(usize, i32), Vec<usize>> = Default::default();
    for (i, st) in problem.stores.iter().enumerate() {
        groups.entry((st.node.0, st.drain_rank)).or_default().push(i);
    }
    for ((node, rank), members) in groups {
        let sc = scale[problem.nodes[node].resource.0];
        for charge in [false, true] {
            // (store, rate, amount the split is proportional to, limit)
            let rows: Vec<(usize, f64, f64, f64)> = members
                .iter()
                .map(|&i| {
                    let st = &problem.stores[i];
                    if charge {
                        (i, s.charge[i], st.free(), st.max_charge)
                    } else {
                        (i, s.discharge[i], st.level, st.max_discharge)
                    }
                })
                .filter(|r| r.2 > 0.0 && r.3 > 0.0)
                .collect();
            if rows.len() < 2 {
                continue;
            }
            // The stores not at their limit must share one fractional rate;
            // a store at its limit must not be above it.
            let at_limit = |r: &(usize, f64, f64, f64)| r.1 >= r.3 - TOL * sc;
            let (moved, amount): (f64, f64) = rows
                .iter()
                .filter(|r| !at_limit(r))
                .fold((0.0, 0.0), |acc, r| (acc.0 + r.1, acc.1 + r.2));
            if amount <= 0.0 {
                continue;
            }
            let common = moved / amount;
            for row in &rows {
                let &(i, rate, basis, limit) = row;
                let off = rate - common * basis;
                let wrong = if at_limit(row) { off > TOL * sc } else { off.abs() > TOL * sc };
                if wrong {
                    v.push(violation(
                        Invariant::ProportionalSplit,
                        format!(
                            "store {} (node {}, rank {rank})",
                            problem.stores[i].name, problem.nodes[node].name
                        ),
                        format!(
                            "{} at {rate}, but its share at the group's common rate of {common:.6} \
                             of {} per second is {}; its limit is {limit}",
                            if charge { "charges" } else { "discharges" },
                            if charge { "free capacity" } else { "level" },
                            common * basis,
                        ),
                        off.abs() / sc,
                    ));
                }
            }
        }
    }
    v
}

/// **R5 steps 2 and 3**, in general: with the solution's activities and each
/// rank group's total held, the store rates minimise
/// `Σ discharge²/level + Σ charge²/free`.
///
/// Tested by the first-order condition, which for a convex objective is
/// sufficient: no feasible set of rates has a smaller inner product with the
/// objective's gradient at the solution. The shortfall (the "Frank–Wolfe
/// gap") bounds how far the objective is above its minimum. One LP.
///
/// This is a coarser test than the others: it reports a gap above
/// [`SPLIT_GAP`] of the objective, which bounds the rates' error only by
/// the square root of that. An LP cannot certify a quadratic optimum more
/// finely. It catches a split made by the wrong rule;
/// [`proportional_split`] tests the common case to full precision.
pub fn split_optimality(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = shape(problem, s);
    if !v.is_empty() {
        return v;
    }
    let scale = problem.flow_scales();
    let np = problem.processes.len();
    let nr = problem.resources.len();
    let sat: Vec<f64> = (0..np).map(|i| s.satisfaction(problem, ProcessId(i))).collect();
    let relax: Vec<f64> =
        weights(problem, &scale).iter().map(|w| FLOOR_RELAX / w.max(FLOOR_RELAX)).collect();

    // Gradient of the objective at the solution, in scaled units, and the
    // rank groups whose totals are to be held.
    let mut terms: Vec<(usize, bool, f64)> = Vec::new();
    let mut objective = vec![0.0; nr];
    let mut by_group: std::collections::BTreeMap<(usize, i32), Vec<usize>> = Default::default();
    let mut reference = vec![0.0f64; nr];
    for st in &problem.stores {
        let r = problem.nodes[st.node.0].resource.0;
        if st.can_discharge() {
            reference[r] = reference[r].max(st.level);
        }
        if st.can_charge() {
            reference[r] = reference[r].max(st.free());
        }
    }
    for (i, st) in problem.stores.iter().enumerate() {
        let r = problem.nodes[st.node.0].resource.0;
        by_group.entry((r, st.drain_rank)).or_default().push(i);
        for (charge, rate, basis, able) in [
            (false, s.discharge[i], st.level, st.can_discharge()),
            (true, s.charge[i], st.free(), st.can_charge()),
        ] {
            if able {
                let rate = rate.max(0.0) / scale[r];
                let basis = basis / reference[r];
                terms.push((i, charge, 2.0 * rate / basis));
                objective[r] += rate * rate / basis;
            }
        }
    }

    // The gap per resource, with the solution's activities and group totals
    // held to within `times` a slack. The totals are held on both sides,
    // which leaves the LP a thin feasible region, and a simplex method will
    // now and then call a region thinner than about ten times its tolerance
    // infeasible; hence a slack well above the LP tolerance.
    let gap_with = |times: f64| -> Option<Vec<f64>> {
        let slack = times * TOL / 10.0;
        let band: Vec<f64> = relax.iter().map(|r| r * times).collect();
        let mut probe = Probe::new(problem);
        probe.fix_sat(problem, &sat, &band);
        for ((r, _), members) in &by_group {
            for charge in [false, true] {
                let total: f64 = members
                    .iter()
                    .map(|&i| if charge { s.charge[i] } else { s.discharge[i] })
                    .sum::<f64>()
                    / scale[*r];
                probe.hold_group_within(members, charge, total - slack, total + slack);
            }
        }
        let (x, y) = probe.minimise_weighted(&terms)?;
        let mut gap = vec![0.0; nr];
        for &(i, charge, weight) in &terms {
            let r = problem.nodes[problem.stores[i].node.0].resource.0;
            let (actual, best) = if charge { (s.charge[i], y[i]) } else { (s.discharge[i], x[i]) };
            gap[r] += weight * (actual.max(0.0) / scale[r] - best);
        }
        Some(gap)
    };
    let Some(mut gap) = gap_with(1.0) else {
        v.push(violation(
            Invariant::ProportionalSplit,
            "solution".into(),
            "the solution's rates admit no routing".into(),
            f64::INFINITY,
        ));
        return v;
    };
    let threshold = |r: usize| SPLIT_GAP * 2.0 * objective[r] + TOL * TOL;
    if (0..nr).any(|r| gap[r] > threshold(r)) {
        // The slack itself lets the LP do a little better. The LP's optimum
        // is convex in the slack, so extrapolating from two slacks back to
        // none never understates the true gap.
        if let Some(wider) = gap_with(2.0) {
            for r in 0..nr {
                gap[r] = 2.0 * gap[r] - wider[r];
            }
        }
    }
    for r in 0..nr {
        if gap[r] > threshold(r) {
            v.push(violation(
                Invariant::ProportionalSplit,
                format!("resource {}", problem.resources[r].name),
                format!(
                    "the split is not the closest to proportional: the objective \
                     Σ rate²/level is {:.6e} (scaled) and can be lowered by up to {:.3e}",
                    objective[r], gap[r]
                ),
                gap[r] / (2.0 * objective[r]).max(f64::MIN_POSITIVE),
            ));
        }
    }
    v
}

/// Invariants 1 to 9 and the R5 checks.
///
/// Fairness (6) is run first among the LP-backed three; if it passes, 5 and
/// 7 are implied and are not run.
pub fn check_static(problem: &Problem, s: &Solution) -> Vec<Violation> {
    let mut v = feasibility(problem, s);
    if v.iter().any(|x| x.subject == "solution") {
        return v;
    }
    v.extend(conservation(problem, s));
    v.extend(reach(problem, s));
    v.extend(store_limits(problem, s));
    if !v.is_empty() {
        // The remaining checks assume a feasible solution.
        return v;
    }
    let fair = fairness(problem, s);
    if !fair.is_empty() {
        v.extend(priority(problem, s));
        v.extend(work_conservation(problem, s));
        v.extend(fair);
    }
    v.extend(no_circulation(problem, s));
    v.extend(symmetry(problem, s));
    v.extend(drain_rank(problem, s));
    v.extend(proportional_split(problem, s));
    v.extend(split_optimality(problem, s));
    v
}

/// Invariants 1 to 11 and the R5 checks, re-solving with `solver` for 10
/// and 11 (every resource is rescaled in turn, by factors far from 1).
pub fn check_all(
    problem: &Problem,
    s: &Solution,
    solver: &mut dyn FnMut(&Problem) -> Option<Solution>,
    seed: u64,
) -> Vec<Violation> {
    let mut v = check_static(problem, s);
    v.extend(determinism(problem, s, solver, seed));
    for r in 0..problem.resources.len() {
        let factor = if r % 2 == 0 { 1.0e4 } else { 1.0e-3 };
        v.extend(scale_invariance(problem, s, solver, ResourceId(r), factor));
    }
    v
}
