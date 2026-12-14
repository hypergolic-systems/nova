//! The time layer (spec §6) on hand-written cases: exact events,
//! simultaneous events, the cases that could stall, watches and hysteresis,
//! schedules and conditions, the three local trajectories, life support,
//! structural change, and failure.

mod common;
use common::strict_sim;
use nova_solver::sim::{
    Action, Cause, ChangeKind, Direction, Drive, Event, Options, Remap, Sample, Sim, SimError,
    Tolerance, Trajectory,
};
use nova_solver::{Builder, LimitId, Process, ProcessId, Store, StoreId};

fn sim(b: Builder) -> Sim {
    Sim::with_options(&b.build(), 0.0, strict_sim()).unwrap()
}

fn events(sim: &mut Sim, t: f64) -> Vec<Event> {
    let mut out = Vec::new();
    sim.advance_with(t, &mut |e| out.push(e.clone())).unwrap();
    out
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0),
        "expected {expected}, got {actual}"
    );
}

// ---------------------------------------------------------------------------
// Exact events (§6.1, §6.2)
// ---------------------------------------------------------------------------

#[test]
fn a_battery_empties_at_the_forecast_time_and_is_exactly_zero() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(100.0, 400.0));
    let lamp = b.process(Process::load(0).input(bus, 10.0));
    let mut sim = sim(b);
    assert_eq!(sim.rate(battery), -10.0);
    assert_eq!(sim.time_to_empty(battery), Some(10.0));
    assert_eq!(sim.time_to_full(battery), None);
    assert_eq!(sim.next_event_time(), Some(10.0));
    // Reading between events is closed form and changes nothing.
    assert_eq!(sim.level_at(battery, 2.5), 75.0);
    sim.advance_to(4.0).unwrap();
    assert_eq!(sim.level(battery), 60.0);
    assert_eq!(sim.time_to_empty(battery), Some(6.0));
    let sample = sim.sample(battery);
    assert_eq!((sample.value, sample.rate, sample.time), (100.0, -10.0, 0.0));

    let ev = events(&mut sim, 25.0);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].time, 10.0);
    assert_eq!(ev[0].causes, vec![Cause::StoreEmpty(battery)]);
    // The event says exactly what changed: the store's segment and the
    // lamp's activity.
    assert_eq!(ev[0].stores.len(), 1);
    assert_eq!((ev[0].stores[0].level, ev[0].stores[0].rate()), (0.0, 0.0));
    assert_eq!(ev[0].processes.len(), 1);
    assert_eq!((ev[0].processes[0].process, ev[0].processes[0].activity), (lamp, 0.0));
    assert_eq!(sim.level(battery), 0.0);
    assert_eq!(sim.activity(lamp), 0.0);
    assert_eq!(sim.next_event_time(), None);
    assert_eq!(sim.time(), 25.0);
}

#[test]
fn unequal_tanks_of_one_rank_empty_in_one_instant() {
    // Proportional discharge: they reach zero together (spec R5). With
    // awkward numbers the three forecasts differ in the last place; it must
    // still be one event and one re-solve, with every tank exactly zero.
    for (levels, flow) in [([10.0, 20.0, 30.0], 6.0), ([1.0 / 3.0, 0.1, 0.7], 0.3), ([1e-3, 977.0, 3.3], 0.123)] {
        let mut b = Builder::new();
        let lf = b.resource("LF");
        let n = b.node(lf);
        let tanks: Vec<StoreId> = levels.iter().map(|&l| b.store(n, Store::new(l, 1000.0))).collect();
        let engine = b.process(Process::load(0).input(n, flow));
        let mut sim = sim(b);
        let ev = events(&mut sim, 1e6);
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!(ev[0].causes.len(), 3);
        near(ev[0].time, levels.iter().sum::<f64>() / flow);
        for &t in &tanks {
            assert_eq!(sim.level(t), 0.0);
        }
        assert_eq!(sim.activity(engine), 0.0);
        assert_eq!(sim.stats().solves, 2);
    }
}

#[test]
fn fifty_rate_limited_batteries_empty_in_one_instant() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let mut rng = nova_solver::gen::Rng::new(7);
    let batteries: Vec<StoreId> = (0..50)
        .map(|_| {
            let level = rng.uniform(10.0, 500.0);
            b.store(bus, Store::new(level, 1000.0).max_rate(level))
        })
        .collect();
    b.process(Process::load(0).input(bus, 37.0));
    b.process(Process::load(1).input(bus, 11.0));
    let mut sim = sim(b);
    let ev = events(&mut sim, 1e9);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].causes.len(), 50);
    assert!(batteries.iter().all(|&s| sim.level(s) == 0.0));
}

#[test]
fn everything_at_once_is_one_event() {
    // At t = 10: a tank empties, a battery fills, a watch fires, and a
    // scheduled demand change falls due.
    let mut b = Builder::new();
    let (lf, ec) = (b.resource("LF"), b.resource("EC"));
    let (nl, bus) = (b.node(lf), b.node(ec));
    let tank = b.store(nl, Store::new(20.0, 100.0));
    let battery = b.store(bus, Store::new(70.0, 100.0));
    let other = b.store(bus, Store::new(0.0, 1e6).rank(5));
    let engine = b.process(Process::load(0).input(nl, 2.0).output(bus, 3.0));
    let lamp = b.process(Process::load(1).demand(0.0).input(bus, 1.0));
    let _ = other;
    let mut sim = sim(b);
    // The alternator's 3 W goes to the rank-0 battery first (charged first).
    assert_eq!(sim.rate(battery), 3.0);
    let watch = sim.watch(battery, 100.0, Direction::Rising, vec![]).unwrap();
    let job = sim.schedule(10.0, Action::SetDemand(lamp, 1.0)).unwrap();
    let ev = events(&mut sim, 100.0);
    assert_eq!(ev[0].time, 10.0);
    let c = &ev[0].causes;
    assert!(c.contains(&Cause::StoreEmpty(tank)), "{c:?}");
    assert!(c.contains(&Cause::StoreFull(battery)));
    assert!(c.contains(&Cause::Threshold { watch, store: battery }));
    assert!(c.contains(&Cause::Scheduled(job)));
    assert_eq!(c.len(), 4);
    assert_eq!(sim.activity(engine), 0.0);
    assert_eq!(sim.rate(battery), -1.0);
    assert_eq!(ev.len(), 1);
}

// ---------------------------------------------------------------------------
// The cases that could stall or spin
// ---------------------------------------------------------------------------

#[test]
fn an_empty_store_with_inflow_equal_to_outflow_stays_put() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(0.0, 100.0));
    let panel = b.process(Process::producer(0).output(bus, 5.0));
    let lamp = b.process(Process::load(0).input(bus, 5.0));
    let mut sim = sim(b);
    assert_eq!(sim.rate(battery), 0.0);
    assert_eq!(sim.next_event_time(), None);
    assert_eq!(sim.advance_to(1e9).unwrap().events, 0);
    // Outflow above inflow: the lamp is cut back, the store still does not
    // move, and there is still nothing to do.
    sim.set_demand(lamp, 2.0).unwrap();
    near(sim.activity(lamp), 1.0);
    assert_eq!(sim.rate(battery), 0.0);
    assert_eq!(sim.advance_to(2e9).unwrap().events, 0);
    let _ = panel;
}

#[test]
fn a_store_that_runs_dry_under_partial_supply_settles_in_one_event() {
    // Draining at 5 W net; at empty the lamp falls to half and the battery
    // sits at zero with 5 W passing by. No oscillation between "empty" and
    // "not empty".
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(50.0, 100.0));
    b.process(Process::producer(0).output(bus, 5.0));
    let lamp = b.process(Process::load(0).input(bus, 10.0));
    let mut sim = sim(b);
    let ev = events(&mut sim, 1e9);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].time, 10.0);
    assert_eq!(sim.level(battery), 0.0);
    near(sim.activity(lamp), 0.5);
    assert_eq!(sim.stats().solves, 2);
}

#[test]
fn a_store_that_left_empty_is_known_to_the_solver_when_it_matters() {
    // Empty battery, 10 W of sun, 4 W of load: it charges. Leaving empty is
    // not an event and costs no solve. When the sun goes at t = 100 the
    // solver must know the battery holds 600 J.
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(0.0, 10_000.0));
    let panel = b.process(Process::producer(0).output(bus, 10.0));
    let lamp = b.process(Process::load(0).input(bus, 4.0));
    let mut sim = sim(b);
    assert_eq!(sim.rate(battery), 6.0);
    sim.schedule(100.0, Action::SetDemand(panel, 0.0)).unwrap();
    let ev = events(&mut sim, 1000.0);
    assert_eq!(ev.len(), 2);
    assert_eq!(ev[0].time, 100.0);
    assert_eq!(ev[0].stores[0].level, 600.0);
    assert_eq!(ev[1].time, 250.0);
    assert_eq!(ev[1].causes, vec![Cause::StoreEmpty(battery)]);
    assert_eq!(sim.activity(lamp), 0.0);
    assert_eq!(sim.stats().solves, 3);
}

#[test]
fn a_full_store_with_surplus_stays_full_and_a_zero_capacity_store_is_inert() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(90.0, 100.0));
    let nothing = b.store(bus, Store::new(0.0, 0.0));
    b.process(Process::producer(0).output(bus, 10.0));
    b.process(Process::load(0).input(bus, 5.0));
    let mut sim = sim(b);
    let ev = events(&mut sim, 1e6);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].time, 2.0);
    assert_eq!(sim.level(battery), 100.0);
    assert_eq!(sim.rate(battery), 0.0);
    assert_eq!(sim.level(nothing), 0.0);
}

#[test]
fn a_store_far_smaller_than_the_time_resolution_fills_within_the_instant() {
    // A 1e-9 J buffer on a 1 W surplus fills in a nanosecond: inside the
    // window of the instant it started in. The instant must reach its fixed
    // point (buffer full, the big battery takes the surplus), not step by
    // nanoseconds or spin.
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let buffer = b.store(bus, Store::new(0.0, 1e-10));
    let battery = b.store(bus, Store::new(0.0, 100.0).rank(1));
    let panel = b.process(Process::producer(0).demand(0.0).output(bus, 1.0));
    let mut sim = sim(b);
    let e = sim.set_demand(panel, 1.0).unwrap();
    assert!(e.causes.contains(&Cause::StoreFull(buffer)), "{e:?}");
    assert_eq!(sim.level(buffer), 1e-10);
    assert_eq!(sim.rate(battery), 1.0);
    let ev = events(&mut sim, 1e6);
    assert_eq!(ev.len(), 1);
    near(ev[0].time, 100.0);
}

#[test]
fn a_cascade_through_coupled_resources_terminates() {
    // The fuel cell's hydrogen runs out; that starves the bus; the battery
    // takes over, then empties; the pump stops; the water tank it was
    // filling stops rising. Each step is one event, and the run ends.
    let mut b = Builder::new();
    let (h2, ec, w) = (b.resource("H2"), b.resource("EC"), b.resource("W"));
    let (nh, bus, nw) = (b.node(h2), b.node(ec), b.node(w));
    let hydrogen = b.store(nh, Store::new(1.0, 10.0));
    let battery = b.store(bus, Store::new(100.0, 100.0));
    let source = b.store(nw, Store::new(1000.0, 1000.0).rank(1));
    let sink = b.store(nw, Store::new(0.0, 1e6));
    b.process(Process::producer(0).input(nh, 0.1).output(bus, 10.0));
    let pump = b.process(Process::load(0).input(bus, 10.0).input(nw, 1.0));
    let _ = (source, sink);
    let mut sim = sim(b);
    let ev = events(&mut sim, 1e6);
    let times: Vec<f64> = ev.iter().map(|e| e.time).collect();
    assert_eq!(times, vec![10.0, 20.0]);
    assert_eq!(ev[0].causes, vec![Cause::StoreEmpty(hydrogen)]);
    assert_eq!(ev[1].causes, vec![Cause::StoreEmpty(battery)]);
    assert_eq!(sim.activity(pump), 0.0);
}

#[test]
fn a_controller_with_one_threshold_does_not_chatter() {
    // "On when the battery falls to 500, off when it rises to 500" is a bad
    // controller. It must still not loop within an instant: a watch fires
    // only after the level has moved away and come back.
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(600.0, 1000.0));
    b.process(Process::load(0).input(bus, 10.0));
    let cell = b.process(Process::producer(0).demand(0.0).output(bus, 30.0));
    let mut sim = sim(b);
    sim.watch(battery, 500.0, Direction::Falling, vec![Action::SetDemand(cell, 1.0)]).unwrap();
    sim.watch(battery, 500.0, Direction::Rising, vec![Action::SetDemand(cell, 0.0)]).unwrap();
    assert!(sim.hysteresis(battery, 500.0, 500.0, cell, 1.0, 0.0).is_err());
    let ev = events(&mut sim, 1000.0);
    // Falls to 500 at t = 10, cell on, rises to full at t = 35. The rising
    // watch never fires: the level was never below 500.
    assert_eq!(ev.iter().map(|e| e.time).collect::<Vec<_>>(), vec![10.0, 35.0]);
    assert_eq!(sim.level(battery), 1000.0);
}

#[test]
fn an_event_limit_is_an_error_and_the_run_can_continue() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(500.0, 1000.0));
    b.process(Process::load(0).input(bus, 10.0));
    let cell = b.process(Process::producer(0).demand(0.0).output(bus, 30.0));
    let problem = b.build();
    let run = |max: Option<u64>| {
        let mut sim = Sim::with_options(&problem, 0.0, Options { max_events: max, ..strict_sim() }).unwrap();
        sim.hysteresis(battery, 200.0, 800.0, cell, 1.0, 0.0).unwrap();
        let mut errors = 0;
        loop {
            match sim.advance_to(10_000.0) {
                Ok(_) => break,
                Err(SimError::EventLimit { time, events }) => {
                    assert_eq!(events, 6);
                    assert_eq!(time, sim.time());
                    assert!(sim.failure().is_none());
                    errors += 1;
                }
                Err(e) => panic!("{e}"),
            }
        }
        (sim.level(battery), sim.rate(battery), sim.stats().events, errors)
    };
    let (a, b) = (run(None), run(Some(5)));
    assert_eq!((a.0, a.1, a.2), (b.0, b.1, b.2));
    assert!(b.3 > 10);
}

// ---------------------------------------------------------------------------
// Watches and hysteresis
// ---------------------------------------------------------------------------

#[test]
fn a_fuel_cell_on_a_hysteresis_controller() {
    // On below 20% battery, off above 80%. 10 W load, 30 W cell.
    let mut b = Builder::new();
    let (ec, h2) = (b.resource("EC"), b.resource("H2"));
    let (bus, nh) = (b.node(ec), b.node(h2));
    let battery = b.store(bus, Store::new(500.0, 1000.0));
    let hydrogen = b.store(nh, Store::new(10.0, 10.0));
    let lamp = b.process(Process::load(0).input(bus, 10.0));
    let cell = b.process(Process::producer(1).demand(0.0).input(nh, 0.01).output(bus, 30.0));
    let mut sim = sim(b);
    let [on, off] = sim.hysteresis(battery, 200.0, 800.0, cell, 1.0, 0.0).unwrap();
    let ev = events(&mut sim, 5000.0);

    // The battery saws between exactly 200 and exactly 800 with a 90 s
    // period: 30 s charging at +20 W, 60 s draining at −10 W.
    let fired: Vec<(f64, bool, f64)> = ev
        .iter()
        .filter_map(|e| {
            e.causes.iter().find_map(|c| match c {
                Cause::Threshold { watch, .. } => Some((e.time, *watch == on, e.stores[0].level)),
                _ => None,
            })
        })
        .collect();
    assert_eq!(&fired[..4], &[(30.0, true, 200.0), (60.0, false, 800.0), (120.0, true, 200.0), (150.0, false, 800.0)]);
    for (k, f) in fired.iter().enumerate().take(66) {
        let cycle = (k / 2) as f64;
        near(f.0, 30.0 + 90.0 * cycle + if k % 2 == 0 { 0.0 } else { 30.0 });
        assert_eq!(f.2, if f.1 { 200.0 } else { 800.0 });
    }
    // Each cycle burns 0.3 of hydrogen; 10 units last 33 cycles and 10 s.
    let dry = ev.iter().find(|e| e.causes.contains(&Cause::StoreEmpty(hydrogen))).unwrap();
    near(dry.time, 30.0 + 90.0 * 33.0 + 10.0);
    // Then nothing can save the battery: it passes 200 again (the
    // controller asks for the cell, which has no fuel) and empties.
    let last = ev.last().unwrap();
    near(last.time, dry.time + 40.0);
    assert_eq!(last.causes, vec![Cause::StoreEmpty(battery)]);
    assert_eq!(sim.activity(lamp), 0.0);
    assert_eq!(sim.demand(cell), 1.0);
    assert_eq!(sim.activity(cell), 0.0);
    let _ = off;
}

#[test]
fn a_watch_at_zero_fires_with_the_emptying_and_rearms_only_after_leaving() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(30.0, 100.0));
    let lamp = b.process(Process::load(0).input(bus, 10.0));
    let panel = b.process(Process::producer(0).demand(0.0).output(bus, 30.0));
    let mut sim = sim(b);
    // A watch placed exactly at the current level does not fire by itself.
    let here = sim.watch(battery, 30.0, Direction::Falling, vec![]).unwrap();
    let w = sim.watch(battery, 0.0, Direction::Falling, vec![Action::SetDemand(lamp, 0.5)]).unwrap();
    sim.schedule(5.0, Action::SetDemand(panel, 1.0)).unwrap();
    sim.schedule(6.0, Action::SetDemand(panel, 0.0)).unwrap();
    let ev = events(&mut sim, 100.0);
    let times: Vec<f64> = ev.iter().map(|e| e.time).collect();
    // t=3 empty (+watch; lamp to 5 W). t=5 sun: +25 W. t=6 sun off: 25 J
    // left, −5 W. t=11: empty again, and the watch fires again.
    assert_eq!(times, vec![3.0, 5.0, 6.0, 11.0]);
    for k in [0, 3] {
        assert!(ev[k].causes.contains(&Cause::StoreEmpty(battery)));
        assert!(ev[k].causes.contains(&Cause::Threshold { watch: w, store: battery }));
    }
    assert!(ev.iter().all(|e| !e.causes.contains(&Cause::Threshold { watch: here, store: battery })));
}

#[test]
fn a_controller_on_the_total_of_two_batteries_switches_on_the_sum_and_sets_nothing() {
    // Spec §9 question 16 (specs/design/power.md POW-15): a fuel cell on
    // when two batteries together fall to 20 % of what they hold, off
    // when they rise to 80 %. The booster battery (rank 1) drains first
    // and charges last, so the two are never at the same fraction and no
    // watch on either alone gives the controller.
    let mut b = Builder::new();
    let (ec, h2) = (b.resource("EC"), b.resource("H2"));
    let (bus, nh) = (b.node(ec), b.node(h2));
    let booster = b.store(bus, Store::new(500.0, 1000.0).rank(1));
    let core = b.store(bus, Store::new(500.0, 1000.0));
    b.store(nh, Store::new(1000.0, 1000.0));
    b.process(Process::load(0).input(bus, 10.0));
    let cell = b.process(Process::producer(0).demand(0.0).input(nh, 0.01).output(bus, 30.0));
    let mut sim = sim(b);
    let on = sim.watch_total(&[booster, core], 400.0, Direction::Falling, vec![Action::SetDemand(cell, 1.0)]).unwrap();
    let off = sim.watch_total(&[core, booster], 1600.0, Direction::Rising, vec![Action::SetDemand(cell, 0.0)]).unwrap();
    assert!(sim.watch_total(&[core, core], 1.0, Direction::Rising, vec![]).is_err());
    assert!(sim.watch_total(&[], 1.0, Direction::Rising, vec![]).is_err());
    let ev = events(&mut sim, 1000.0);
    let fired: Vec<(f64, bool)> = ev
        .iter()
        .filter_map(|e| {
            e.causes.iter().find_map(|c| match c {
                Cause::Threshold { watch, .. } => Some((e.time, *watch == on)),
                _ => None,
            })
        })
        .collect();
    // t=50 the booster battery is empty; t=60 the core has 400 J: on. The
    // core fills first (t=90), the booster to 600 by t=120: off. The
    // booster's 600 J go by t=180 and the core's 600 by t=240: on.
    let expected = [(60.0, true), (120.0, false), (240.0, true), (300.0, false), (420.0, true), (480.0, false)];
    for (k, (t, which)) in expected.iter().enumerate() {
        near(fired[k].0, *t);
        assert_eq!(fired[k].1, *which, "{k}");
    }
    let _ = off;
    // t=1000: on at 960 (every 180 s from 240) at 400 J, then +20 W.
    let total = sim.level(booster) + sim.level(core);
    assert!((total - (400.0 + 20.0 * 40.0)).abs() < 1e-6, "{total}");
}

#[test]
fn a_watch_on_a_total_fires_once_per_crossing_and_dies_with_a_member() {
    // The total goes on falling past the level after the watch fires,
    // which must not fire it again; it fires again after the total has
    // turned and come back.
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let a = b.store(bus, Store::new(100.0, 100.0));
    let c = b.store(bus, Store::new(100.0, 100.0));
    let lamp = b.process(Process::load(0).input(bus, 5.0));
    let panel = b.process(Process::producer(0).demand(0.0).output(bus, 40.0));
    let mut sim = sim(b);
    let w = sim.watch_total(&[a, c], 150.0, Direction::Falling, vec![]).unwrap();
    sim.schedule(20.0, Action::SetDemand(panel, 1.0)).unwrap();
    sim.schedule(22.0, Action::SetDemand(panel, 0.0)).unwrap();
    let ev = events(&mut sim, 40.0);
    let fires: Vec<f64> =
        ev.iter().filter(|e| e.causes.contains(&Cause::Threshold { watch: w, store: a })).map(|e| e.time).collect();
    // 200 → 150 at t=10; 100 at t=20; +35 W for 2 s to 170; 150 again at
    // t=26.
    assert_eq!(fires.len(), 2, "{fires:?}");
    near(fires[0], 10.0);
    near(fires[1], 26.0);
    // A rebuild without one member ends the watch.
    let mut q = sim.problem_now();
    q.stores.remove(c.0);
    let remap = Remap { stores: vec![Some(a), None], processes: vec![Some(lamp), Some(panel)], limits: vec![] };
    sim.rebuild(&q, &remap).unwrap();
    let ev = events(&mut sim, 60.0);
    assert!(ev.iter().all(|e| e.causes.iter().all(|c| !matches!(c, Cause::Threshold { .. }))));
}

// ---------------------------------------------------------------------------
// Conditions, limits, structure
// ---------------------------------------------------------------------------

#[test]
fn sunlight_is_a_condition_on_the_arrays_bound_to_it() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(500.0, 1000.0));
    let a = b.process(Process::producer(0).demand(1.0).output(bus, 6.0));
    let c = b.process(Process::producer(0).demand(0.5).output(bus, 4.0));
    b.process(Process::load(0).input(bus, 3.0));
    let mut sim = sim(b);
    let sun = sim.add_condition(1.0);
    sim.bind(a, sun).unwrap();
    sim.bind(c, sun).unwrap();
    assert_eq!(sim.rate(battery), 5.0);
    // Eclipse from t = 10 to t = 30, a partial (penumbra) value in between.
    sim.schedule(10.0, Action::SetCondition(sun, 0.0)).unwrap();
    sim.schedule(30.0, Action::SetCondition(sun, 0.25)).unwrap();
    sim.schedule(31.0, Action::SetCondition(sun, 1.0)).unwrap();
    sim.advance_to(20.0).unwrap();
    assert_eq!((sim.demand(a), sim.setpoint(a), sim.rate(battery)), (0.0, 1.0, -3.0));
    sim.advance_to(30.5).unwrap();
    assert_eq!(sim.demand(c), 0.125);
    assert_eq!(sim.rate(battery), 0.25 * 8.0 - 3.0);
    sim.advance_to(40.0).unwrap();
    assert_eq!(sim.level(battery), 500.0 + 50.0 - 60.0 - 1.0 + 45.0);
}

#[test]
fn a_link_is_lost_and_regained() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(1000.0, 1000.0));
    let t1 = b.process(Process::load(0).input(bus, 2.0));
    let t2 = b.process(Process::load(0).input(bus, 6.0));
    let link = b.limit("link", &[(t1, 1.0), (t2, 3.0)], 2.0);
    let mut sim = sim(b);
    assert_eq!(link, LimitId(0));
    // Capacity 2 of the 4 wanted: both transmissions at half.
    near(sim.activity(t1), 0.5);
    near(sim.rate(battery), -4.0);
    sim.schedule(10.0, Action::SetLimit(link, 0.0)).unwrap();
    sim.schedule(20.0, Action::SetLimit(link, 4.0)).unwrap();
    sim.advance_to(15.0).unwrap();
    assert_eq!((sim.activity(t1), sim.activity(t2), sim.rate(battery)), (0.0, 0.0, 0.0));
    sim.advance_to(25.0).unwrap();
    near(sim.activity(t2), 1.0);
    near(sim.level(battery), 1000.0 - 40.0 - 40.0);
}

#[test]
fn staging_rebuilds_the_problem_and_keeps_watches_that_still_apply() {
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let n = b.node(lf);
    let booster = b.store(n, Store::new(10.0, 10.0).rank(1));
    let core = b.store(n, Store::new(20.0, 20.0));
    let engine = b.process(Process::load(0).input(n, 1.0));
    let dropped = b.process(Process::load(0).demand(0.0).input(n, 5.0));
    let mut sim = sim(b);
    let low = sim.watch(core, 5.0, Direction::Falling, vec![Action::SetDemand(engine, 0.5)]).unwrap();
    let gone = sim.watch(booster, 0.0, Direction::Falling, vec![]).unwrap();
    sim.schedule(100.0, Action::SetDemand(dropped, 1.0)).unwrap();
    sim.advance_to(12.0).unwrap();
    assert_eq!((sim.level(booster), sim.level(core)), (0.0, 18.0));

    // Stage: the booster tank and the second engine leave.
    let now = sim.problem_now();
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let n = b.node(lf);
    let core2 = b.store(n, Store::new(now.stores[core.0].level, 20.0));
    let engine2 = b.process(Process::load(0).input(n, 1.0));
    let remap = Remap {
        stores: vec![None, Some(core2)],
        processes: vec![Some(engine2), None],
        limits: vec![],
    };
    let e = sim.rebuild(&b.build(), &remap).unwrap();
    assert_eq!(e.causes, vec![Cause::Started]);
    assert_eq!(sim.stores(), 1);
    let ev = events(&mut sim, 1000.0);
    // 18 units at 1/s: 5 left at t = 25; then half throttle: empty at 35.
    // The schedule for the dropped engine and the booster's watch are gone.
    assert_eq!(ev.iter().map(|e| e.time).collect::<Vec<_>>(), vec![25.0, 35.0]);
    assert_eq!(ev[0].causes, vec![Cause::Threshold { watch: low, store: core2 }]);
    assert_eq!(ev[0].stores[0].level, 5.0);
    let _ = gone;
}

// ---------------------------------------------------------------------------
// Local trajectories (§6.3)
// ---------------------------------------------------------------------------

#[test]
fn throttle_slew_feeds_demand_as_a_ramp() {
    // Throttle 0 → 1 at 0.5/s; the flow problem is told every 0.1 of
    // throttle and when the ramp reaches its clamp.
    let mut b = Builder::new();
    let lf = b.resource("LF");
    let n = b.node(lf);
    let tank = b.store(n, Store::new(1000.0, 1000.0));
    let engine = b.process(Process::load(0).demand(0.0).input(n, 2.0));
    let mut sim = sim(b);
    let ramp = Trajectory::ramp_to(0.0, 0.0, 1.0, 0.5);
    sim.drive(engine, Drive::new(ramp, Tolerance::Absolute(0.1))).unwrap();
    let ev = events(&mut sim, 5.0);
    assert_eq!(ev.len(), 10);
    for (k, e) in ev.iter().enumerate() {
        near(e.time, 0.2 * (k + 1) as f64);
        let kind = if k == 9 { ChangeKind::Clamped } else { ChangeKind::Moved };
        assert_eq!(e.causes, vec![Cause::Trajectory { process: engine, kind }]);
        near(e.processes[0].demand, 0.1 * (k + 1) as f64);
    }
    // At the clamp the demand is exactly the target.
    assert_eq!(sim.demand(engine), 1.0);
    // Read at any time, the throttle itself is closed form and exact; only
    // the value fed to the flow problem is a staircase.
    let (trajectory, held) = sim.driver(engine).unwrap();
    assert_eq!(trajectory.value(1.0), 0.5);
    assert_eq!(held, 1.0);
    // Fuel burned over the slew: exactly 2.0 for the true ramp, 1.8 for the
    // staircase. The difference is within tolerance × flow × duration.
    let burned = 1000.0 - sim.level_at(tank, 2.0);
    near(burned, 1.8);
    assert!((burned - 2.0).abs() <= 0.1 * 2.0 * 2.0);
    // A mode change: throttle back before anything else happens.
    sim.drive(engine, Drive::new(trajectory.retarget(5.0, 0.0), Tolerance::Absolute(0.1))).unwrap();
    let ev = events(&mut sim, 10.0);
    assert_eq!(ev.len(), 10);
    assert_eq!(sim.demand(engine), 0.0);
    near(ev[9].time, 7.0);
    // The player grabbing the throttle ends the trajectory.
    sim.set_demand(engine, 0.3).unwrap();
    assert!(sim.driver(engine).is_none());
}

#[test]
fn thermal_lag_feeds_a_coolers_demand_as_a_first_order_approach() {
    // A tank's skin temperature approaches 300 K from 100 K with a 600 s
    // time constant. The cryocooler's duty is 0 at 100 K and 1 at 300 K.
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(1e9, 1e9));
    let cooler = b.process(Process::load(0).demand(0.0).input(bus, 100.0));
    let mut sim = sim(b);
    let temperature = Trajectory::approach(0.0, 100.0, 300.0, 600.0);
    let drive = Drive::new(temperature, Tolerance::Absolute(20.0)).affine(-0.5, 0.005);
    sim.drive(cooler, drive).unwrap();
    let ev = events(&mut sim, 1e5);
    // Nine steps of 20 K, then one last event that lands on the target.
    assert_eq!(ev.len(), 10);
    for (k, e) in ev.iter().enumerate().take(9) {
        let t = 600.0 * (200.0 / (200.0 - 20.0 * (k + 1) as f64)).ln();
        near(e.time, t);
        near(e.processes[0].demand, 0.1 * (k + 1) as f64);
        // The closed form agrees at the event.
        near(temperature.value(e.time), 100.0 + 20.0 * (k + 1) as f64);
    }
    assert_eq!(ev[9].causes, vec![Cause::Trajectory { process: cooler, kind: ChangeKind::Settled }]);
    near(ev[9].time, 600.0 * (200.0f64 / 0.02).ln());
    assert_eq!(sim.demand(cooler), 1.0);
    // Nothing further from the trajectory: the next event is the battery.
    near(sim.next_event_time().unwrap(), 1e5 + sim.time_to_empty(battery).unwrap());
    // Energy used against the exact integral of 100 W × duty: the staircase
    // lags by at most one step (10 W) for the time the approach takes.
    let t_end = 1e5;
    let exact = 100.0 * (t_end - 600.0 * (1.0 - (-t_end / 600.0f64).exp()));
    let used = 1e9 - sim.level(battery);
    assert!(used <= exact && exact - used <= 10.0 * ev[9].time, "{used} against {exact}");
}

#[test]
fn an_rtg_decays_exponentially() {
    // 100 W at the start, half-life 87.7 years, re-solved each time output
    // has fallen by 1%. Twenty years is fifteen events, not a staircase of
    // daily ticks.
    let year = 365.25 * 86400.0;
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(0.0, 1e12));
    let rtg = b.process(Process::producer(0).output(bus, 100.0));
    let mut sim = sim(b);
    let decay = Trajectory::decay(0.0, 1.0, 87.7 * year);
    sim.drive(rtg, Drive::new(decay, Tolerance::Relative(0.01))).unwrap();
    let t_end = 20.0 * year;
    let ev = events(&mut sim, t_end);
    let tau = 87.7 * year / std::f64::consts::LN_2;
    assert_eq!(ev.len(), ((t_end / tau) / -(0.99f64.ln())).floor() as usize);
    assert_eq!(ev.len(), 15);
    for (k, e) in ev.iter().enumerate() {
        near(e.processes[0].demand, 0.99f64.powi(k as i32 + 1));
        near(e.time, -tau * 0.99f64.ln() * (k + 1) as f64);
    }
    // The value read at any time is exact.
    near(sim.driver(rtg).unwrap().0.value(87.7 * year), 0.5);
    // Energy delivered: within the 1% tolerance of the exact integral, and
    // on the high side (the held value is the start of each step).
    let exact = 100.0 * tau * (1.0 - (-t_end / tau).exp());
    let got = sim.level(battery);
    assert!(got >= exact && got <= exact * 1.01, "{got} against {exact}");
}

// ---------------------------------------------------------------------------
// Life support (§3.4): cabin atmosphere is stores plus thresholds
// ---------------------------------------------------------------------------

#[test]
fn cabin_atmosphere_with_a_scrubber_a_regulator_and_a_co2_alarm() {
    let mut b = Builder::new();
    let cabin_o2_r = b.resource("cabin O2");
    let cabin_co2_r = b.resource("cabin CO2");
    let tank_o2_r = b.resource("tanked O2");
    let tank_co2_r = b.resource("tanked CO2");
    let ec = b.resource("EC");
    let (co, cc, to, tc, bus) =
        (b.node(cabin_o2_r), b.node(cabin_co2_r), b.node(tank_o2_r), b.node(tank_co2_r), b.node(ec));
    let cabin_o2 = b.store(co, Store::new(20.0, 25.0));
    // Cabin CO2 is a hazard level, not a capacity (§3.4): the store must be
    // far larger than any level the crew survive, or the solver would
    // throttle their breathing when it "fills".
    let cabin_co2 = b.store(cc, Store::new(0.5, 1000.0));
    let tank_o2 = b.store(to, Store::new(100.0, 100.0));
    let tank_co2 = b.store(tc, Store::new(2.5, 3.0));
    let battery = b.store(bus, Store::new(1000.0, 1000.0));
    // Crew breathe the cabin. Their demand is never throttled by design:
    // class 0, and the cabin always has room for what they exhale.
    let crew = b.process(Process::load(0).input(co, 0.010).output(cc, 0.009));
    // The regulator tops the cabin up from the tank, as fast as the cabin
    // can take it and no faster.
    let regulator = b.process(Process::producer(0).demand(0.05).input(to, 1.0).output(co, 1.0));
    // The scrubber's product is discardable: with the CO2 tank full it
    // vents rather than stops.
    let scrubbed = b.vented_port(tc);
    let scrubber = b.process(Process::load(1).input(cc, 0.03).input(bus, 2.0).output(scrubbed, 0.03));
    let vent = StoreId(5);
    let mut sim = sim(b);
    assert!(sim.problem_now().stores[vent.0].vent);
    let alarm = sim.watch(cabin_co2, 2.0, Direction::Rising, vec![]).unwrap();
    let hypoxia = sim.watch(cabin_o2, 20.0, Direction::Falling, vec![]).unwrap();

    // Start: cabin O2 rising at 0.05 − 0.01, cabin CO2 falling at 0.03 − 0.009.
    near(sim.rate(cabin_o2), 0.04);
    near(sim.rate(cabin_co2), -0.021);
    let ev = events(&mut sim, 30_000.0);
    let at = |cause: Cause| match ev.iter().find(|e| e.causes.contains(&cause)) {
        Some(e) => e.time,
        None => panic!("no {cause:?} in {:#?}", ev.iter().map(|e| (e.time, &e.causes)).collect::<Vec<_>>()),
    };

    // The CO2 tank fills first; the scrubber carries on, venting.
    let tank_full = at(Cause::StoreFull(tank_co2));
    near(tank_full, 0.5 / 0.03);
    let e = ev.iter().find(|e| e.time == tank_full).unwrap();
    assert!(e.processes.iter().all(|p| p.process != scrubber), "the scrubber must not be throttled: {e:?}");
    // Cabin CO2 is scrubbed down to nothing; from then on the scrubber
    // keeps pace with the crew (0.009 of its 0.03).
    let clean = at(Cause::StoreEmpty(cabin_co2));
    near(clean, 0.5 / 0.021);
    // The cabin fills with O2 and the regulator falls back to what the crew
    // use.
    let topped = at(Cause::StoreFull(cabin_o2));
    near(topped, 125.0);
    // The battery runs out: the scrubber stops and CO2 builds at the crew's
    // rate until the alarm.
    let dead = at(Cause::StoreEmpty(battery));
    near(dead, clean + (1000.0 - 2.0 * clean) / 0.6);
    let alarmed = at(Cause::Threshold { watch: alarm, store: cabin_co2 });
    near(alarmed, dead + 2.0 / 0.009);
    let e = ev.iter().find(|e| e.time == alarmed).unwrap();
    assert_eq!(e.stores[0].level, 2.0);
    // Everything the scrubber made after the tank filled went overboard.
    near(sim.vented(vent), 0.03 * (clean - tank_full) + 0.009 * (dead - clean));
    assert_eq!(sim.level(vent), 0.0);
    // The O2 tank lasts 125 s at 0.05 and then 0.01/s; when it is empty the
    // cabin O2 falls and the second alarm fires at once on the way down
    // through 20.
    let o2_out = at(Cause::StoreEmpty(tank_o2));
    near(o2_out, 125.0 + (100.0 - 6.25) / 0.01);
    near(at(Cause::Threshold { watch: hypoxia, store: cabin_o2 }), o2_out + 5.0 / 0.01);
    // The crew were never throttled until the cabin itself ran out.
    let first_cut = ev.iter().find(|e| e.processes.iter().any(|p| p.process == crew)).unwrap();
    assert!(first_cut.causes.contains(&Cause::StoreEmpty(cabin_o2)));
    let _ = regulator;
}

// ---------------------------------------------------------------------------
// Failure (§6.6)
// ---------------------------------------------------------------------------

#[test]
fn a_failed_solve_is_reported_and_the_simulation_does_not_continue() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(100.0, 100.0));
    let lamp = b.process(Process::load(0).input(bus, 10.0));
    let problem = b.build();
    let mut sim = Sim::with_options(&problem, 0.0, strict_sim()).unwrap();
    sim.fail_next_solve();
    let e = sim.advance_to(50.0).unwrap_err();
    assert!(matches!(e, SimError::Solve { time, .. } if time == 10.0), "{e}");
    // Stopped at the instant that failed, with the state it had reached;
    // every further call reports the same failure.
    assert_eq!(sim.time(), 10.0);
    assert_eq!(sim.level(battery), 0.0);
    assert_eq!(sim.failure(), Some(&e));
    assert_eq!(sim.advance_to(60.0).unwrap_err(), e);
    assert_eq!(sim.set_demand(lamp, 0.0).unwrap_err(), e);
    assert_eq!(sim.step(60.0).unwrap_err(), e);
    // A rebuild is the way out.
    let now = sim.problem_now();
    sim.rebuild(&now, &Remap::identity(&problem)).unwrap();
    assert!(sim.failure().is_none());
    assert_eq!(sim.activity(lamp), 0.0);
    sim.advance_to(60.0).unwrap();

    // With the oracle allowed as a fallback the same fault is absorbed.
    let mut sim = Sim::new(&problem, 0.0).unwrap();
    sim.fail_next_solve();
    sim.advance_to(50.0).unwrap();
    assert_eq!(sim.solver_totals().fallbacks, 1);
    assert_eq!(sim.activity(lamp), 0.0);
}

#[test]
fn bad_requests_are_errors_and_change_nothing() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    let battery = b.store(bus, Store::new(100.0, 100.0));
    let lamp = b.process(Process::load(0).input(bus, 10.0));
    let mut sim = sim(b);
    sim.advance_to(1.0).unwrap();
    assert!(matches!(sim.advance_to(0.5), Err(SimError::Invalid(_))));
    assert!(matches!(sim.schedule(0.5, Action::SetDemand(lamp, 1.0)), Err(SimError::Invalid(_))));
    assert!(matches!(sim.set_demand(lamp, -1.0), Err(SimError::Invalid(_))));
    assert!(matches!(sim.set_demand(ProcessId(9), 1.0), Err(SimError::Invalid(_))));
    assert!(matches!(sim.set_level(battery, 101.0), Err(SimError::Invalid(_))));
    assert!(matches!(sim.schedule_periodic(0.0, 0.0, Action::SetDemand(lamp, 1.0)), Err(SimError::Invalid(_))));
    assert!(sim.failure().is_none());
    assert_eq!(sim.level(battery), 90.0);
    sim.set_level(battery, 20.0).unwrap();
    assert_eq!(sim.time_to_empty(battery), Some(2.0));
}

// ---------------------------------------------------------------------------
// Taking up a saved segment
// ---------------------------------------------------------------------------

#[test]
fn a_new_simulation_adopts_the_segments_an_earlier_one_was_on_and_then_runs_identically() {
    // A battery charging through a fuel cell's hysteresis band and a tank
    // draining: save at an arbitrary instant, build a new simulation from
    // the levels, adopt the saved segments, and run both on.
    let build = |battery: f64, hydrogen: f64, cell_on: bool| {
        let mut b = Builder::new();
        let (ec, h2) = (b.resource("EC"), b.resource("H2"));
        let (bus, nh) = (b.node(ec), b.node(h2));
        let bat = b.store(bus, Store::new(battery, 1000.0));
        let tank = b.store(nh, Store::new(hydrogen, 10.0));
        b.process(Process::load(0).input(bus, 7.0));
        let cell = b.process(
            Process::producer(1).demand(if cell_on { 1.0 } else { 0.0 }).input(nh, 0.003).output(bus, 31.0),
        );
        (b.build(), bat, tank, cell)
    };
    let (problem, bat, tank, cell) = build(431.0, 10.0, false);
    let mut a = Sim::with_options(&problem, 0.0, strict_sim()).unwrap();
    a.hysteresis(bat, 200.0, 800.0, cell, 1.0, 0.0).unwrap();
    a.advance_to(47.25).unwrap();
    assert!(a.setpoint(cell) > 0.0, "saved with the cell running");
    let saved = [a.sample(bat), a.sample(tank)];
    assert!(saved.iter().all(|s| s.time < 47.25 && s.rate != 0.0));

    let (problem, ..) = build(a.level(bat), a.level(tank), true);
    let mut b = Sim::with_options(&problem, 47.25, strict_sim()).unwrap();
    b.hysteresis(bat, 200.0, 800.0, cell, 1.0, 0.0).unwrap();
    // Before adoption the new simulation is on the same lines, anchored now.
    assert_eq!(b.sample(bat).time, 47.25);
    assert!(b.adopt(bat, saved[0]) && b.adopt(tank, saved[1]));
    assert_eq!([b.sample(bat), b.sample(tank)], saved);
    assert_eq!(b.next_event_time(), a.next_event_time());

    let (mut ea, mut eb) = (Vec::new(), Vec::new());
    a.advance_with(5000.0, &mut |e| ea.push(e.clone())).unwrap();
    b.advance_with(5000.0, &mut |e| eb.push(e.clone())).unwrap();
    assert!(ea.len() > 10);
    assert_eq!(ea, eb, "the same events at the same instants, to the bit");
    assert_eq!((a.level(bat), a.level(tank)), (b.level(bat), b.level(tank)));

    // A sample that is not the line the store is on is refused and changes
    // nothing: wrong rate, wrong level, from the future, out of range.
    let now = b.sample(bat);
    for bad in [
        Sample { rate: now.rate * 1.01, ..now },
        Sample { value: now.value + 1.0, ..now },
        Sample { time: 6000.0, ..now },
        Sample { value: -1.0, ..now },
        Sample { value: f64::NAN, ..now },
    ] {
        assert!(!b.adopt(bat, bad), "{bad:?}");
        assert_eq!(b.sample(bat), now);
    }
    assert!(!b.adopt(StoreId(99), now));
}

#[test]
fn a_periodic_schedule_that_began_unrepresentably_long_ago_is_refused() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    b.store(bus, Store::new(1.0, 1.0));
    let lamp = b.process(Process::load(0).input(bus, 1.0));
    let mut sim = sim(b);
    let action = Action::SetDemand(lamp, 0.0);
    assert!(matches!(sim.schedule_periodic(-1.0e300, 2000.0, action.clone()), Err(SimError::Invalid(_))));
    assert!(matches!(sim.schedule_periodic(-1.0e20, 2000.0, action.clone()), Err(SimError::Invalid(_))));
    // A long time ago is fine: the next occurrence is found directly.
    sim.schedule_periodic(-1.0e12 + 0.5, 2000.0, action).unwrap();
    assert_eq!(sim.next_event_time(), Some(0.5));
}
