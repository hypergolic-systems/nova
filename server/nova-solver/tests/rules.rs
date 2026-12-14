//! One small problem per rule of spec §4, each pinning that rule alone.
//!
//! Every test goes through `solve_checked`, which requires all invariants of
//! spec §8 (1 to 11) to hold, and then asserts the property the rule exists
//! to produce.

mod common;
use common::{close, solve_checked};
use nova_solver::{Builder, Process, Store};

// ---------------------------------------------------------------- R1 ------

/// A higher class takes everything it can use before a lower class gets any.
#[test]
fn r1_higher_class_is_served_first() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    b.store(bus, Store::new(500.0, 1000.0).max_discharge(10.0));
    let vital = b.process(Process::load(0).input(bus, 8.0));
    let comfort = b.process(Process::load(1).input(bus, 8.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[vital.0], 1.0);
    close(s.activity[comfort.0], 0.25);
}

/// Priority is strict, not weighted: a tiny high-class load is fully served
/// even when that costs a large low-class load far more activity.
#[test]
fn r1_is_strict_regardless_of_size() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let ox = b.resource("OX");
    let nlf = b.node(lf);
    let nox = b.node(ox);
    b.store(nlf, Store::new(100.0, 100.0).max_discharge(1.0));
    b.store(nox, Store::new(100.0, 100.0));
    let small = b.process(Process::load(0).input(nlf, 1.0));
    let big = b.process(Process::load(1).input(nlf, 1.0).input(nox, 1000.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[small.0], 1.0);
    close(s.activity[big.0], 0.0);
}

/// A later-stage process runs when an earlier-stage one needs it: the class
/// order decides whose satisfaction is maximised first, not who may run.
/// (This is the case in which the spec's wording of invariant 5 is false:
/// zeroing the generator's demand stops the higher-class lamp.)
#[test]
fn r1_lower_stage_supplier_still_feeds_higher_class() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let lf = b.resource("LF");
    let bus = b.node(ec);
    let tank = b.node(lf);
    b.store(tank, Store::new(50.0, 100.0));
    let lamp = b.process(Process::load(0).input(bus, 4.0));
    let generator = b.process(Process::load(5).input(tank, 0.1).output(bus, 10.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[lamp.0], 1.0);
    // No store for EC: the generator can only run as hard as the lamp draws.
    close(s.activity[generator.0], 0.4);

    let mut q = p.clone();
    q.processes[generator.0].demand = 0.0;
    let s0 = solve_checked(&q);
    close(s0.activity[lamp.0], 0.0);
}

// ---------------------------------------------------------------- R2 ------

/// Scarce supply is shared so that satisfactions, not rates, are equal.
#[test]
fn r2_equal_satisfaction_not_equal_rate() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    b.store(bus, Store::new(500.0, 1000.0).max_discharge(6.0));
    let small = b.process(Process::load(0).input(bus, 4.0));
    let large = b.process(Process::load(0).input(bus, 8.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[small.0], 0.5);
    close(s.activity[large.0], 0.5);
}

/// Satisfaction is activity over demand: the same device at half throttle
/// asks for half and is treated as a smaller consumer.
#[test]
fn r2_demand_scales_the_share() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    b.store(bus, Store::new(500.0, 1000.0).max_discharge(3.0));
    let full = b.process(Process::load(0).demand(1.0).input(bus, 4.0));
    let half = b.process(Process::load(0).demand(0.5).input(bus, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[full.0] / 1.0, 0.5);
    close(s.activity[half.0] / 0.5, 0.5);
}

/// Lexicographic, not just max-min: once the worst-off process is as well
/// off as it can be, the others keep rising.
#[test]
fn r2_second_level_keeps_filling() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let a = b.node(ec);
    let c = b.node(ec);
    // `starved` can only use the weak store; `lucky` has its own strong one.
    b.store(a, Store::new(10.0, 10.0).max_discharge(1.0));
    b.store(c, Store::new(10.0, 10.0).max_discharge(100.0));
    let starved = b.process(Process::load(0).input(a, 4.0));
    let lucky = b.process(Process::load(0).input(c, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[starved.0], 0.25);
    close(s.activity[lucky.0], 1.0);
}

/// A process with zero demand takes no part: it neither runs nor drags the
/// fair level of its class to zero.
#[test]
fn r2_zero_demand_is_ignored() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    b.store(bus, Store::new(500.0, 1000.0).max_discharge(2.0));
    let off = b.process(Process::load(0).demand(0.0).input(bus, 4.0));
    let on = b.process(Process::load(0).input(bus, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    assert_eq!(s.activity[off.0], 0.0);
    close(s.activity[on.0], 0.5);
}

/// Fairness spans resources: two loads that share nothing directly are still
/// coupled through a third that needs both of their resources.
#[test]
fn r2_fairness_couples_through_shared_inputs() {
    let mut b = Builder::new();
    let x = b.resource("X");
    let y = b.resource("Y");
    let nx = b.node(x);
    let ny = b.node(y);
    b.store(nx, Store::new(10.0, 10.0).max_discharge(3.0));
    b.store(ny, Store::new(10.0, 10.0).max_discharge(6.0));
    let only_x = b.process(Process::load(0).input(nx, 2.0));
    let both = b.process(Process::load(0).input(nx, 2.0).input(ny, 2.0));
    let only_y = b.process(Process::load(0).input(ny, 8.0));
    let p = b.build();
    let s = solve_checked(&p);
    // Y is the tighter resource: 2t + 8t = 6 gives t = 0.6 for `both` and
    // `only_y`. `only_x` then takes what X has left: (3 − 1.2) / 2 = 0.9.
    close(s.activity[both.0], 0.6);
    close(s.activity[only_y.0], 0.6);
    close(s.activity[only_x.0], 0.9);
}

// ---------------------------------------------------------------- R3 ------

/// Producer supply is used before any store is discharged, and the surplus
/// charges the store.
#[test]
fn r3_producer_before_store() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(500.0, 1000.0));
    let panel = b.process(Process::producer(0).output(bus, 10.0));
    let lamp = b.process(Process::load(0).input(bus, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[lamp.0], 1.0);
    close(s.activity[panel.0], 1.0);
    close(s.discharge[battery.0], 0.0);
    close(s.charge[battery.0], 6.0);
}

/// With nowhere to put the surplus a producer is curtailed to exactly what
/// is drawn (spec §3.3 item 7 leaves it no alternative).
#[test]
fn r3_producer_is_curtailed_when_stores_are_full() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(1000.0, 1000.0));
    let panel = b.process(Process::producer(0).output(bus, 10.0));
    let lamp = b.process(Process::load(0).input(bus, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[lamp.0], 1.0);
    close(s.activity[panel.0], 0.4);
    close(s.discharge[battery.0], 0.0);
    close(s.charge[battery.0], 0.0);
}

/// Higher curtail rank is curtailed first: the fuel cell only makes up what
/// the solar panel cannot supply.
#[test]
fn r3_curtail_rank_orders_producers() {
    for (solar_power, expect_solar, expect_cell) in [(3.0, 1.0, 0.1), (10.0, 0.4, 0.0)] {
        let mut b = Builder::new();
        let ec = b.resource("EC");
        let h2 = b.resource("H2");
        let bus = b.node(ec);
        let tank = b.node(h2);
        b.store(bus, Store::new(1000.0, 1000.0));
        b.store(tank, Store::new(50.0, 100.0));
        let solar = b.process(Process::producer(0).output(bus, solar_power));
        let cell = b.process(Process::producer(1).input(tank, 0.01).output(bus, 10.0));
        let lamp = b.process(Process::load(0).input(bus, 4.0));
        let p = b.build();
        let s = solve_checked(&p);
        close(s.activity[lamp.0], 1.0);
        close(s.activity[solar.0], expect_solar);
        close(s.activity[cell.0], expect_cell);
    }
}

/// Producers of equal curtail rank are curtailed to equal satisfaction. The
/// spec does not say this; without some such rule activities are not unique.
#[test]
fn r3_equal_rank_producers_are_curtailed_fairly() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    b.store(bus, Store::new(1000.0, 1000.0));
    let big = b.process(Process::producer(0).output(bus, 6.0));
    let small = b.process(Process::producer(0).output(bus, 2.0));
    b.process(Process::load(0).input(bus, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[big.0], 0.5);
    close(s.activity[small.0], 0.5);
}

/// A producer that also consumes competes for its input after every load:
/// the engine gets the fuel, the fuel cell gets what is left.
#[test]
fn r3_fuelled_producer_yields_its_input_to_loads() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let ec = b.resource("EC");
    let tank = b.node(lf);
    let bus = b.node(ec);
    b.store(tank, Store::new(100.0, 100.0).max_discharge(1.0));
    b.store(bus, Store::new(0.0, 1000.0));
    let engine = b.process(Process::load(3).input(tank, 0.9));
    let cell = b.process(Process::producer(0).input(tank, 0.5).output(bus, 10.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[engine.0], 1.0);
    close(s.activity[cell.0], 0.2);
}

/// Heat has no store, so it balances exactly: the lab cannot make more heat
/// than the radiator rejects (spec §3.3 item 7).
#[test]
fn resource_without_store_balances_exactly() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let heat = b.resource("Heat");
    let bus = b.node(ec);
    let loop_ = b.node(heat);
    b.store(bus, Store::new(500.0, 1000.0));
    let lab = b.process(Process::load(0).input(bus, 5.0).output(loop_, 2.0));
    let radiator = b.process(Process::load(1).input(loop_, 1.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[lab.0], 0.5);
    close(s.activity[radiator.0], 1.0);
}

// ---------------------------------------------------------------- R4 ------

/// Nothing moves between stores when no process needs it to.
#[test]
fn r4_no_sloshing_on_one_bus() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let a = b.store(bus, Store::new(900.0, 1000.0));
    let c = b.store(bus, Store::new(100.0, 1000.0));
    b.process(Process::load(0).input(bus, 1.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.discharge[a.0] + s.discharge[c.0], 1.0);
    close(s.charge[a.0] + s.charge[c.0], 0.0);
}

/// A producer feeds a consumer it can reach rather than a store, even when
/// the store could take everything: otherwise another store would have to
/// discharge to cover the consumer.
#[test]
fn r4_producer_feeds_consumer_across_an_edge() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let n1 = b.node(ec);
    let n2 = b.node(ec);
    b.edge(n1, n2);
    let s1 = b.store(n1, Store::new(0.0, 1000.0));
    let s2 = b.store(n2, Store::new(500.0, 1000.0));
    b.process(Process::producer(0).output(n1, 10.0));
    b.process(Process::load(0).input(n2, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.discharge[s2.0], 0.0);
    // The surplus of 6 is then split by R5 in proportion to free capacity
    // (1000 and 500), which reach allows here.
    close(s.charge[s1.0], 4.0);
    close(s.charge[s2.0], 2.0);
}

/// Circulation that R1 to R3 require is kept: with no path between them, one
/// store charges from the producer while another feeds the consumer.
#[test]
fn r4_keeps_circulation_that_is_required() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let n1 = b.node(ec);
    let n2 = b.node(ec);
    let s1 = b.store(n1, Store::new(0.0, 1000.0));
    let s2 = b.store(n2, Store::new(500.0, 1000.0));
    b.process(Process::producer(0).output(n1, 10.0));
    b.process(Process::load(0).input(n2, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.charge[s1.0], 10.0);
    close(s.discharge[s2.0], 4.0);
}

// ---------------------------------------------------------------- R5 ------

/// Equal-rank stores discharge in proportion to level. (The objective as
/// written in the spec, Σ(discharge/level)², would give 0.6 and 2.4 here.)
#[test]
fn r5_discharge_is_proportional_to_level() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let n = b.node(lf);
    let small = b.store(n, Store::new(100.0, 400.0));
    let large = b.store(n, Store::new(200.0, 400.0));
    b.process(Process::load(0).input(n, 3.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.discharge[small.0], 1.0);
    close(s.discharge[large.0], 2.0);
    // The purpose of the rule: both empty at the same moment.
    close(100.0 / s.discharge[small.0], 200.0 / s.discharge[large.0]);
}

/// Equal-rank stores charge in proportion to free capacity, so they fill at
/// the same moment.
#[test]
fn r5_charge_is_proportional_to_free_capacity() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let nearly_full = b.store(bus, Store::new(900.0, 1000.0));
    let nearly_empty = b.store(bus, Store::new(700.0, 1000.0));
    b.process(Process::producer(0).output(bus, 4.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.charge[nearly_full.0], 1.0);
    close(s.charge[nearly_empty.0], 3.0);
}

/// Higher drain rank is used first, as far as its rate limit allows; the
/// remainder comes from the next rank.
#[test]
fn r5_drain_rank_first_then_overflow() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let n = b.node(lf);
    let drop_tank = b.store(n, Store::new(50.0, 100.0).rank(1).max_discharge(2.0));
    let core_a = b.store(n, Store::new(100.0, 100.0));
    let core_b = b.store(n, Store::new(300.0, 300.0));
    let engine = b.process(Process::load(0).input(n, 1.5));
    let mut p = b.build();
    let s = solve_checked(&p);
    close(s.discharge[drop_tank.0], 1.5);
    close(s.discharge[core_a.0] + s.discharge[core_b.0], 0.0);

    p.processes[engine.0].inputs[0].rate = 6.0;
    let s = solve_checked(&p);
    close(s.discharge[drop_tank.0], 2.0);
    close(s.discharge[core_a.0], 1.0);
    close(s.discharge[core_b.0], 3.0);
}

/// Charging takes drain rank in reverse: the store drained first is refilled
/// last. (The spec says only "the same rule"; this is this crate's reading.)
#[test]
fn r5_charge_uses_drain_rank_in_reverse() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let first_out = b.store(bus, Store::new(0.0, 100.0).rank(1));
    let reserve = b.store(bus, Store::new(0.0, 100.0).rank(0).max_charge(3.0));
    b.process(Process::producer(0).output(bus, 5.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.charge[reserve.0], 3.0);
    close(s.charge[first_out.0], 2.0);
}

/// Where a rate limit prevents the proportional split, the capped store
/// gives its limit and the rest stay proportional among themselves.
#[test]
fn r5_closest_to_proportional_under_a_rate_limit() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let n = b.node(lf);
    let capped = b.store(n, Store::new(100.0, 100.0).max_discharge(1.0));
    let free_a = b.store(n, Store::new(100.0, 100.0));
    let free_b = b.store(n, Store::new(300.0, 300.0));
    b.process(Process::load(0).input(n, 9.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.discharge[capped.0], 1.0);
    close(s.discharge[free_a.0], 2.0);
    close(s.discharge[free_b.0], 6.0);
}

/// The split is well behaved as a level goes to zero: a nearly empty store
/// gives a proportionally tiny rate, an empty one gives none, and neither
/// disturbs the others.
#[test]
fn r5_tiny_and_zero_levels() {
    for tiny in [0.0, 1e-9, 1e-3] {
        let mut b = Builder::new();
        let lf = b.resource("LF");
        let n = b.node(lf);
        let dregs = b.store(n, Store::new(tiny, 100.0));
        let a = b.store(n, Store::new(100.0, 100.0));
        let c = b.store(n, Store::new(300.0, 300.0));
        b.process(Process::load(0).input(n, 4.0));
        let p = b.build();
        let s = solve_checked(&p);
        let total = 400.0 + tiny;
        close(s.discharge[dregs.0], 4.0 * tiny / total);
        close(s.discharge[a.0], 4.0 * 100.0 / total);
        close(s.discharge[c.0], 4.0 * 300.0 / total);
        if tiny == 0.0 {
            assert_eq!(s.discharge[dregs.0], 0.0, "an empty store does not discharge at all");
        }
    }
}

/// Differing reach: a store that is the only source for some consumer gives
/// at least that, and the split is otherwise as near proportional as reach
/// allows.
#[test]
fn r5_split_respects_reach() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let upper = b.node(lf);
    let lower = b.node(lf);
    b.edge(upper, lower);
    let upper_tank = b.store(upper, Store::new(100.0, 100.0));
    let lower_tank = b.store(lower, Store::new(300.0, 300.0));
    // Draws 3 and can only reach the upper tank.
    b.process(Process::load(0).input(upper, 3.0));
    // Draws 1 and can reach both.
    b.process(Process::load(0).input(lower, 1.0));
    let p = b.build();
    let s = solve_checked(&p);
    // Proportional would be 1 and 3; reach forces the upper tank to 3.
    close(s.discharge[upper_tank.0], 3.0);
    close(s.discharge[lower_tank.0], 1.0);
}

// ---------------------------------------------------------- §5 comms ------

/// A transmission draws power on every vessel on its path and runs at the
/// rate its weakest hop allows. Fairness spans vessels: the heater on the
/// strong vessel, in the same class, is not held to the transmission's level.
#[test]
fn cross_vessel_transmission_is_limited_by_its_weakest_hop() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let probe = b.node(ec);
    let relay = b.node(ec);
    b.store(probe, Store::new(100.0, 100.0).max_discharge(1.0));
    b.store(relay, Store::new(100.0, 100.0).max_discharge(10.0));
    let tx = b.process(Process::load(1).input(probe, 4.0).input(relay, 4.0));
    let heater = b.process(Process::load(1).input(relay, 9.0));
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[tx.0], 0.25);
    close(s.activity[heater.0], 1.0);
}

/// A link's capacity is shared max-min fairly between the transmissions
/// routed over it, in satisfaction.
#[test]
fn link_capacity_is_shared_fairly() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let v1 = b.node(ec);
    let v2 = b.node(ec);
    b.store(v1, Store::new(100.0, 100.0));
    b.store(v2, Store::new(100.0, 100.0));
    let small = b.process(Process::load(1).input(v1, 1.0));
    let large = b.process(Process::load(1).input(v2, 1.0));
    // Data rates 2 and 6 over a link that carries 4.
    b.limit("link", &[(small, 2.0), (large, 6.0)], 4.0);
    let p = b.build();
    let s = solve_checked(&p);
    close(s.activity[small.0], 0.5);
    close(s.activity[large.0], 0.5);
}
