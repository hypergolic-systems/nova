//! Discardable outputs (spec §3.4): a vent is a store that is always empty,
//! never discharges and is charged last. Both solvers handle it as any other
//! store; these tests check that this gives the §3.4 behaviour and that
//! every invariant still holds with vents present.

mod common;
use common::{close, solve_checked};
use nova_solver::gen::{self, Rng};
use nova_solver::{Builder, NodeId, Process, Store, StoreId};

#[test]
fn a_discardable_output_does_not_throttle_its_process() {
    for discardable in [false, true] {
        let mut b = Builder::new();
        let (cabin, tanked, ec) = (b.resource("cabin CO2"), b.resource("tanked CO2"), b.resource("EC"));
        let (nc, nt, bus) = (b.node(cabin), b.node(tanked), b.node(ec));
        b.store(nc, Store::new(5.0, 100.0));
        let tank = b.store(nt, Store::new(300.0, 300.0));
        b.store(bus, Store::new(100.0, 100.0));
        let out = if discardable { b.vented_port(nt) } else { nt };
        let scrubber = b.process(Process::load(0).input(nc, 0.03).input(bus, 2.0).output(out, 0.03));
        let problem = b.build();
        let s = solve_checked(&problem);
        if discardable {
            let vent = StoreId(problem.stores.len() - 1);
            assert!(problem.stores[vent.0].vent);
            close(s.activity[scrubber.0], 1.0);
            close(s.charge[vent.0], 0.03);
            assert_eq!(s.charge[tank.0], 0.0);
        } else {
            // Must be absorbed, and the tank is full.
            close(s.activity[scrubber.0], 0.0);
        }
    }
}

#[test]
fn a_vent_takes_only_what_nothing_else_can() {
    let mut b = Builder::new();
    let w = b.resource("waste water");
    let n = b.node(w);
    // Two tanks: one slow to fill, one nearly full but unrestricted.
    let slow = b.store(n, Store::new(0.0, 100.0).max_charge(0.01));
    let fast = b.store(n, Store::new(10.0, 100.0).rank(3));
    let out = b.vented_port(n);
    let vent = StoreId(2);
    let maker = b.process(Process::load(0).output(out, 0.05));
    let user = b.process(Process::load(1).input(n, 0.02));
    let mut problem = b.build();
    let s = solve_checked(&problem);
    // The user is fed directly, the tanks take the rest, nothing is vented.
    close(s.activity[maker.0], 1.0);
    close(s.activity[user.0], 1.0);
    close(s.charge[slow.0], 0.01);
    close(s.charge[fast.0], 0.02);
    assert_eq!(s.charge[vent.0], 0.0);
    // With the unrestricted tank full, the slow one takes what it can and
    // the vent takes the rest.
    problem.stores[fast.0].level = 100.0;
    let s = solve_checked(&problem);
    close(s.activity[maker.0], 1.0);
    close(s.charge[slow.0], 0.01);
    close(s.charge[vent.0], 0.02);
    // A vent gives nothing back.
    problem.processes[maker.0].demand = 0.0;
    problem.stores[fast.0].level = 0.0;
    let s = solve_checked(&problem);
    close(s.activity[user.0], 0.0);
    assert_eq!(s.discharge[vent.0], 0.0);
}

#[test]
fn a_vented_port_leaves_other_outputs_on_the_node_as_must_be_absorbed() {
    let mut b = Builder::new();
    let (co2, ec) = (b.resource("tanked CO2"), b.resource("EC"));
    let (n, bus) = (b.node(co2), b.node(ec));
    b.store(n, Store::new(50.0, 50.0));
    b.store(bus, Store::new(10.0, 10.0));
    let port = b.vented_port(n);
    let scrubber = b.process(Process::load(0).input(bus, 1.0).output(port, 0.03));
    // A second process whose CO2 output is not discardable.
    let reactor = b.process(Process::load(0).input(bus, 1.0).output(n, 0.01));
    let s = solve_checked(&b.build());
    close(s.activity[scrubber.0], 1.0);
    close(s.activity[reactor.0], 0.0);

    // A vent on the node itself makes everything delivered there
    // discardable.
    let mut b = Builder::new();
    let (co2, ec) = (b.resource("tanked CO2"), b.resource("EC"));
    let (n, bus) = (b.node(co2), b.node(ec));
    b.store(n, Store::new(50.0, 50.0));
    b.store(bus, Store::new(10.0, 10.0));
    let vent = b.vent(n);
    let scrubber = b.process(Process::load(0).input(bus, 1.0).output(n, 0.03));
    let reactor = b.process(Process::load(0).input(bus, 1.0).output(n, 0.01));
    let s = solve_checked(&b.build());
    close(s.activity[scrubber.0], 1.0);
    close(s.activity[reactor.0], 1.0);
    close(s.charge[vent.0], 0.04);
}

#[test]
fn a_vent_must_be_empty_and_unable_to_discharge() {
    let mut b = Builder::new();
    let r = b.resource("R");
    let n = b.node(r);
    let mut bad = Store::vent();
    bad.max_discharge = 1.0;
    b.store(n, bad);
    assert!(b.try_build().is_err());
}

/// Every invariant, and agreement of the two solvers, on random problems
/// with vents added at random.
#[test]
fn random_problems_with_vents_pass_every_invariant() {
    let mut vented = 0;
    for seed in 0..250u64 {
        let mut problem = if seed % 2 == 0 { gen::random_problem(seed) } else { gen::random_network(seed) };
        let mut rng = Rng::new(seed ^ 0xFE47);
        for _ in 0..rng.range(1, 2) {
            let node = NodeId(rng.range(0, problem.nodes.len() - 1));
            let mut vent = Store::vent().named("vent");
            vent.node = node;
            problem.stores.push(vent);
        }
        let s = solve_checked(&problem);
        vented += usize::from(problem.stores.iter().zip(&s.charge).any(|(st, &c)| st.vent && c > 0.0));
    }
    assert!(vented > 25, "vents hardly used: {vented}");
}
