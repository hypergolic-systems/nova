//! The cases in which the old solvers are known to be wrong (spec §8,
//! GitHub issues #1 to #3), with the numbers from the issue reports.
//!
//! Each test requires every invariant of spec §8, states the property the old
//! solver broke, and shows that the old solver's reported answer is rejected
//! by the checker for that property.

mod common;
use common::{close, solve_checked};
use nova_solver::verify::{self, Invariant};
use nova_solver::{Builder, Process, Solution, Store};

fn has(violations: &[verify::Violation], invariant: Invariant) -> bool {
    violations.iter().any(|v| v.invariant == invariant)
}

/// Issue #1. Parent tank 1000 L, child tank 10 L, an up-only edge (the child
/// tank can feed the parent's consumer, not the reverse), one 10 L/s consumer
/// on each node.
///
/// Property: the child consumer reaches only the child tank, so that tank
/// drains at no less than the child consumer burns. The old solver drained
/// it at 0.198 L/s.
#[test]
fn issue_1_consumer_cannot_drain_a_tank_it_does_not_reach() {
    let mut b = Builder::new();
    let rp1 = b.resource("RP-1");
    let parent = b.node_named(rp1, "A");
    let child = b.node_named(rp1, "B");
    b.edge(child, parent);
    let parent_tank = b.store(parent, Store::new(1000.0, 1000.0));
    let child_tank = b.store(child, Store::new(10.0, 10.0));
    let on_parent = b.process(Process::load(0).input(parent, 10.0));
    let on_child = b.process(Process::load(0).input(child, 10.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[on_parent.0], 1.0);
    close(s.activity[on_child.0], 1.0);
    assert!(s.discharge[child_tank.0] >= 10.0 * s.activity[on_child.0] - 1e-6);
    // Proportional would be 19.8 / 0.2; reach forces 10 / 10.
    close(s.discharge[child_tank.0], 10.0);
    close(s.discharge[parent_tank.0], 10.0);

    let old = Solution {
        activity: vec![1.0, 1.0],
        discharge: vec![19.802, 0.198],
        charge: vec![0.0, 0.0],
        edge_flow: None,
    };
    assert!(has(&verify::reach(&p, &old), Invariant::Reach), "old answer must fail the reach check");
}

/// Issue #1, three-node variant: a root with two side nodes behind up-only
/// edges, side tanks of 100 L and 900 L, a 10 L/s engine on each node. The
/// old solver drained the sides at 3 and 27 L/s.
#[test]
fn issue_1_three_node_variant() {
    let mut b = Builder::new();
    let rp1 = b.resource("RP-1");
    let root = b.node_named(rp1, "root");
    let left = b.node_named(rp1, "L");
    let right = b.node_named(rp1, "R");
    b.edge(left, root);
    b.edge(right, root);
    let left_tank = b.store(left, Store::new(100.0, 100.0));
    let right_tank = b.store(right, Store::new(900.0, 900.0));
    b.process(Process::load(0).input(root, 10.0));
    b.process(Process::load(0).input(left, 10.0));
    b.process(Process::load(0).input(right, 10.0));
    let p = b.build();
    let s = solve_checked(&p);
    // Each side tank at least feeds its own engine; the root engine's draw
    // goes where it brings the split nearest proportional: all to the right.
    close(s.discharge[left_tank.0], 10.0);
    close(s.discharge[right_tank.0], 20.0);

    let old = Solution {
        activity: vec![1.0; 3],
        discharge: vec![3.0, 27.0],
        charge: vec![0.0; 2],
        edge_flow: None,
    };
    assert!(has(&verify::reach(&p, &old), Invariant::Reach));
}

/// Issue #2, first row. LOX capped at 15 L/s, RP-1 at 5 L/s. X needs 10 of
/// each, Y needs 10 LOX.
///
/// Property: work conservation. X is held to 0.5 by RP-1; the LOX it cannot
/// use goes to Y. The old solver left 2.5 L/s of LOX idle (Y = 0.75).
#[test]
fn issue_2_supply_freed_by_a_starved_consumer_is_used() {
    let mut b = Builder::new();
    let lox = b.resource("LOX");
    let rp1 = b.resource("RP-1");
    let nl = b.node(lox);
    let nr = b.node(rp1);
    let lox_tank = b.store(nl, Store::new(1000.0, 1000.0).max_discharge(15.0));
    b.store(nr, Store::new(1000.0, 1000.0).max_discharge(5.0));
    let x = b.process(Process::load(0).named("X").input(nl, 10.0).input(nr, 10.0));
    let y = b.process(Process::load(0).named("Y").input(nl, 10.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[x.0], 0.5);
    close(s.activity[y.0], 1.0);
    close(s.discharge[lox_tank.0], 15.0);

    let old = Solution {
        activity: vec![0.5, 0.75],
        discharge: vec![12.5, 5.0],
        charge: vec![0.0; 2],
        edge_flow: None,
    };
    assert!(has(&verify::work_conservation(&p, &old), Invariant::WorkConservation));
    assert!(has(&verify::fairness(&p, &old), Invariant::Fairness));
}

/// Issue #2, second row. LOX capped at 10 L/s and no RP-1 at all: X cannot
/// run, so Y has all the LOX. The old solver gave Y 0.5.
#[test]
fn issue_2_consumer_with_a_missing_input_frees_everything() {
    let mut b = Builder::new();
    let lox = b.resource("LOX");
    let rp1 = b.resource("RP-1");
    let nl = b.node(lox);
    let nr = b.node(rp1);
    b.store(nl, Store::new(1000.0, 1000.0).max_discharge(10.0));
    b.store(nr, Store::new(0.0, 1000.0));
    let x = b.process(Process::load(0).input(nl, 10.0).input(nr, 10.0));
    let y = b.process(Process::load(0).input(nl, 10.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[x.0], 0.0);
    close(s.activity[y.0], 1.0);
}

/// Issue #2, third row, as far as the report specifies it: a chain of seven
/// consumers, each sharing one resource with the next, the first resource
/// capped at 2. The other caps are not given in the report; with 15 L/s, the
/// max-min fair answer is 0.2 then 0.75 for all the rest, and raising the
/// second consumer to 1.0 (as the report expects) would lower the third.
/// Whatever the caps, the invariants must hold; that is what is tested.
#[test]
fn issue_2_chain_of_coupled_consumers() {
    let mut b = Builder::new();
    let nodes: Vec<_> = (0..8)
        .map(|i| {
            let r = b.resource(&format!("R{i}"));
            let n = b.node(r);
            b.store(n, Store::new(1000.0, 1000.0).max_discharge(if i == 0 { 2.0 } else { 15.0 }));
            n
        })
        .collect();
    let consumers: Vec<_> = (0..7)
        .map(|i| b.process(Process::load(0).input(nodes[i], 10.0).input(nodes[i + 1], 10.0)))
        .collect();
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[consumers[0].0], 0.2);
    for c in &consumers[1..] {
        close(s.activity[c.0], 0.75);
    }
}

/// Issue #3. Two buffers on one node: 900 L capped at 1 L/s and 100 L capped
/// at 100 L/s, demand 50 L/s.
///
/// Property: each store obeys its own limit. The old solver drained the
/// capped buffer at 45 L/s.
#[test]
fn issue_3_rate_limit_is_per_store() {
    let mut b = Builder::new();
    let rp1 = b.resource("RP-1");
    let n = b.node(rp1);
    let capped = b.store(n, Store::new(900.0, 900.0).max_discharge(1.0));
    let open = b.store(n, Store::new(100.0, 100.0).max_discharge(100.0));
    let engine = b.process(Process::load(0).input(n, 50.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[engine.0], 1.0);
    close(s.discharge[capped.0], 1.0);
    close(s.discharge[open.0], 49.0);

    let old = Solution {
        activity: vec![1.0],
        discharge: vec![45.0, 5.0],
        charge: vec![0.0; 2],
        edge_flow: None,
    };
    assert!(has(&verify::store_limits(&p, &old), Invariant::StoreLimits));
}

/// Found by the time layer (stage 3): a tank a moment before it runs dry,
/// beside a tank of the same rank that is not. The oracle panicked inside
/// HiGHS (`Highs_addRow failed`) for any level below 1e-12 of its
/// neighbour's, because the weight it clamped to was exactly the threshold
/// at which HiGHS drops a coefficient. First seen at `random_network` seed
/// 1595 with a store at 8.5e-14 of 100.
#[test]
fn a_store_a_moment_before_empty_beside_a_fuller_one() {
    for level in [1e-9, 1e-11, 1e-12, 8.5e-14] {
        let mut b = Builder::new();
        let r = b.resource("R");
        let n = b.node(r);
        let nearly = b.store(n, Store::new(level, 100.0).max_rate(0.5));
        let other = b.store(n, Store::new(41.0, 100.0).max_discharge(2.0));
        let load = b.process(Process::load(0).demand(0.5).input(n, 0.5));
        let s = solve_checked(&b.build());
        close(s.activity[load.0], 0.5);
        close(s.discharge[other.0], 0.25);
        assert!(s.discharge[nearly.0] <= 1e-9);
    }
}
