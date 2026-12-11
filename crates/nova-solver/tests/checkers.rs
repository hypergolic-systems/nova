//! The checkers must reject wrong answers, not only accept right ones. Each
//! test takes a small problem, hand-writes a solution that breaks exactly one
//! rule, and requires the checker for that rule to say so.

mod common;
use common::solve_checked;
use nova_solver::verify::{self, Invariant, Violation};
use nova_solver::{Builder, Problem, Process, ResourceId, Solution, Store};

fn sol(activity: &[f64], discharge: &[f64], charge: &[f64]) -> Solution {
    Solution {
        activity: activity.to_vec(),
        discharge: discharge.to_vec(),
        charge: charge.to_vec(),
        edge_flow: None,
    }
}

#[track_caller]
fn only(violations: Vec<Violation>, invariant: Invariant) {
    assert!(!violations.is_empty(), "expected a {invariant:?} violation, found none");
    for v in &violations {
        assert_eq!(v.invariant, invariant, "unexpected: {v}");
    }
}

/// One bus, two batteries, one or two lamps.
fn bus(lamps: &[(i32, f64)], batteries: &[Store]) -> Problem {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let n = b.node(ec);
    for s in batteries {
        b.store(n, s.clone());
    }
    for &(class, power) in lamps {
        b.process(Process::load(class).input(n, power));
    }
    b.build()
}

#[test]
fn feasibility_rejects_activity_above_demand_and_discharge_from_empty() {
    let p = bus(&[(0, 4.0)], &[Store::new(0.0, 100.0), Store::new(50.0, 100.0)]);
    only(verify::feasibility(&p, &sol(&[1.5], &[0.0, 6.0], &[0.0, 0.0])), Invariant::Feasibility);
    only(verify::feasibility(&p, &sol(&[1.0], &[4.0, 0.0], &[0.0, 0.0])), Invariant::Feasibility);
    assert!(verify::feasibility(&p, &sol(&[1.0], &[0.0, 4.0], &[0.0, 0.0])).is_empty());
}

#[test]
fn feasibility_rejects_charging_a_full_store_and_a_broken_limit() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let n = b.node(ec);
    b.store(n, Store::new(100.0, 100.0));
    let panel = b.process(Process::producer(0).output(n, 5.0));
    b.limit("cap", &[(panel, 1.0)], 0.5);
    let p = b.build();
    let v = verify::feasibility(&p, &sol(&[1.0], &[0.0], &[5.0]));
    assert_eq!(v.len(), 2, "{v:?}");
    only(v, Invariant::Feasibility);
}

#[test]
fn conservation_rejects_consumption_from_nowhere() {
    let p = bus(&[(0, 4.0)], &[Store::new(50.0, 100.0)]);
    only(verify::conservation(&p, &sol(&[1.0], &[3.0], &[0.0])), Invariant::Conservation);
}

#[test]
fn reach_rejects_flow_against_a_one_way_edge() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let up = b.node(lf);
    let down = b.node(lf);
    b.edge(up, down);
    b.store(up, Store::new(100.0, 100.0));
    b.store(down, Store::new(100.0, 100.0));
    b.process(Process::load(0).input(up, 2.0));
    let p = b.build();
    // Conserved in total, but the lower tank cannot feed the upper consumer.
    let wrong = sol(&[1.0], &[1.0, 1.0], &[0.0, 0.0]);
    assert!(verify::conservation(&p, &wrong).is_empty());
    only(verify::reach(&p, &wrong), Invariant::Reach);
    assert!(verify::reach(&p, &sol(&[1.0], &[2.0, 0.0], &[0.0, 0.0])).is_empty());
}

#[test]
fn reach_rejects_flow_over_an_edge_capacity() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let up = b.node(lf);
    let down = b.node(lf);
    b.edge_limited(up, down, 1.0);
    b.store(up, Store::new(100.0, 100.0));
    b.process(Process::load(0).input(down, 2.0));
    let p = b.build();
    only(verify::reach(&p, &sol(&[1.0], &[2.0], &[0.0])), Invariant::Reach);
    let s = solve_checked(&p);
    assert!((s.activity[0] - 0.5).abs() < 1e-6, "edge capacity limits the consumer");
}

#[test]
fn store_limits_rejects_a_store_over_its_limit() {
    let p = bus(&[(0, 4.0)], &[Store::new(50.0, 100.0).max_discharge(1.0), Store::new(50.0, 100.0)]);
    only(verify::store_limits(&p, &sol(&[1.0], &[2.0, 2.0], &[0.0, 0.0])), Invariant::StoreLimits);
}

#[test]
fn priority_rejects_a_low_class_served_ahead_of_a_high_class() {
    let p = bus(&[(0, 4.0), (1, 4.0)], &[Store::new(50.0, 100.0).max_discharge(4.0)]);
    let wrong = sol(&[0.5, 0.5], &[4.0], &[0.0]);
    only(verify::priority(&p, &wrong), Invariant::Priority);
    // Nothing is idle, so this is not a work-conservation failure.
    assert!(verify::work_conservation(&p, &wrong).is_empty());
}

#[test]
fn fairness_rejects_an_uneven_split_within_a_class() {
    let p = bus(&[(0, 4.0), (0, 4.0)], &[Store::new(50.0, 100.0).max_discharge(4.0)]);
    let wrong = sol(&[0.75, 0.25], &[4.0], &[0.0]);
    only(verify::fairness(&p, &wrong), Invariant::Fairness);
    assert!(verify::priority(&p, &wrong).is_empty());
    assert!(verify::work_conservation(&p, &wrong).is_empty());
}

#[test]
fn work_conservation_rejects_idle_supply() {
    let p = bus(&[(0, 4.0)], &[Store::new(50.0, 100.0)]);
    only(verify::work_conservation(&p, &sol(&[0.5], &[2.0], &[0.0])), Invariant::WorkConservation);
}

#[test]
fn work_conservation_accepts_a_producer_blocked_only_by_its_output() {
    // The spec's wording of invariant 7 ("one of its inputs has no spare
    // supply") would flag this panel, which has no inputs at all.
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let n = b.node(ec);
    b.store(n, Store::new(100.0, 100.0));
    b.process(Process::producer(0).output(n, 10.0));
    b.process(Process::load(0).input(n, 4.0));
    let p = b.build();
    assert!(verify::work_conservation(&p, &sol(&[0.4, 1.0], &[0.0], &[0.0])).is_empty());
}

#[test]
fn no_circulation_rejects_sloshing() {
    let p = bus(&[(0, 1.0)], &[Store::new(50.0, 100.0), Store::new(50.0, 100.0)]);
    let wrong = sol(&[1.0], &[3.0, 0.0], &[0.0, 2.0]);
    assert!(verify::feasibility(&p, &wrong).is_empty());
    assert!(verify::conservation(&p, &wrong).is_empty());
    only(verify::no_circulation(&p, &wrong), Invariant::NoCirculation);
}

#[test]
fn symmetry_rejects_unequal_rates_for_identical_stores() {
    let p = bus(&[(0, 2.0)], &[Store::new(50.0, 100.0), Store::new(50.0, 100.0)]);
    only(verify::symmetry(&p, &sol(&[1.0], &[1.5, 0.5], &[0.0, 0.0])), Invariant::Symmetry);
}

#[test]
fn drain_rank_rejects_drawing_a_lower_rank_first() {
    let p = bus(&[(0, 2.0)], &[Store::new(50.0, 100.0).rank(1), Store::new(50.0, 100.0)]);
    only(verify::drain_rank(&p, &sol(&[1.0], &[0.5, 1.5], &[0.0, 0.0])), Invariant::DrainRank);
    assert!(verify::drain_rank(&p, &sol(&[1.0], &[2.0, 0.0], &[0.0, 0.0])).is_empty());
}

#[test]
fn proportional_split_rejects_an_equal_split_of_unequal_tanks() {
    let p = bus(&[(0, 3.0)], &[Store::new(100.0, 400.0), Store::new(200.0, 400.0)]);
    only(
        verify::proportional_split(&p, &sol(&[1.0], &[1.5, 1.5], &[0.0, 0.0])),
        Invariant::ProportionalSplit,
    );
    // The split the spec's written objective, Σ(discharge/level)², produces.
    only(
        verify::proportional_split(&p, &sol(&[1.0], &[0.6, 2.4], &[0.0, 0.0])),
        Invariant::ProportionalSplit,
    );
    assert!(verify::proportional_split(&p, &sol(&[1.0], &[1.0, 2.0], &[0.0, 0.0])).is_empty());
}

/// A solver whose answer depends on entity order: the first store listed
/// pays for everything.
fn first_store_pays(p: &Problem) -> Option<Solution> {
    let draw: f64 = p.processes.iter().map(|q| q.demand * q.inputs[0].rate).sum();
    let mut discharge = vec![0.0; p.stores.len()];
    discharge[0] = draw;
    Some(Solution {
        activity: p.processes.iter().map(|q| q.demand).collect(),
        discharge,
        charge: vec![0.0; p.stores.len()],
        edge_flow: None,
    })
}

#[test]
fn determinism_rejects_an_order_dependent_solver() {
    let p = bus(&[(0, 2.0)], &[Store::new(50.0, 100.0), Store::new(50.0, 100.0)]);
    let s = first_store_pays(&p).unwrap();
    // Some shuffles leave two stores in place; one of a few seeds must not.
    let caught = (0..8).any(|seed| !verify::determinism(&p, &s, &mut first_store_pays, seed).is_empty());
    assert!(caught);
}

/// A solver with an absolute threshold: flows under 0.01 units per second
/// are treated as nothing.
fn absolute_threshold(p: &Problem) -> Option<Solution> {
    let mut s = nova_solver::solve(p).ok()?;
    for (i, q) in p.processes.iter().enumerate() {
        if q.inputs.iter().any(|port| port.rate * q.demand < 0.01) {
            s.activity[i] = 0.0;
        }
    }
    Some(s)
}

#[test]
fn scale_invariance_rejects_an_absolute_threshold() {
    let p = bus(&[(0, 2.0)], &[Store::new(50.0, 100.0)]);
    let s = absolute_threshold(&p).unwrap();
    assert!(verify::scale_invariance(&p, &s, &mut absolute_threshold, ResourceId(0), 1e4).is_empty());
    let v = verify::scale_invariance(&p, &s, &mut absolute_threshold, ResourceId(0), 1e-3);
    assert!(v.iter().any(|x| x.invariant == Invariant::ScaleInvariance), "{v:?}");
}

/// The general R5 test: stores on different nodes, so the same-node
/// proportionality test has nothing to say, and reach leaves a choice.
#[test]
fn split_optimality_rejects_a_lopsided_split_across_nodes() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let left = b.node(lf);
    let right = b.node(lf);
    let engine = b.node(lf);
    b.edge(left, engine);
    b.edge(right, engine);
    b.store(left, Store::new(100.0, 100.0));
    b.store(right, Store::new(300.0, 300.0));
    b.process(Process::load(0).input(engine, 4.0));
    let p = b.build();
    let right_answer = solve_checked(&p);
    assert!((right_answer.discharge[0] - 1.0).abs() < 1e-6);
    assert!((right_answer.discharge[1] - 3.0).abs() < 1e-6);
    // Feasible, conserved, no circulation — but not proportional.
    let lopsided = sol(&[1.0], &[2.0, 2.0], &[0.0, 0.0]);
    assert!(verify::proportional_split(&p, &lopsided).is_empty(), "different nodes: not its case");
    only(verify::split_optimality(&p, &lopsided), Invariant::ProportionalSplit);
    assert!(verify::split_optimality(&p, &right_answer).is_empty());
}
