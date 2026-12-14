//! Long spans (spec §6.5, invariant 13) on a small orbiting vessel: cycle
//! skipping against event-by-event simulation, the ways the pattern can
//! break, and the precision of event times over a year of orbits.

mod common;
use common::strict_sim;
use nova_solver::sim::{Action, Cause, ConditionId, Direction, Drive, Event, Options, Sim, Tolerance, Trajectory};
use nova_solver::{Builder, Process, ProcessId, Store, StoreId};

/// Low orbit: 92.56 minutes, 38% of it in shadow.
const PERIOD: f64 = 5553.6;
const NIGHT: f64 = 0.38;

struct Vessel {
    sim: Sim,
    sun: ConditionId,
    batteries: [StoreId; 2],
    water: Vec<StoreId>,
    hydrogen: StoreId,
    crew: ProcessId,
    heater: ProcessId,
    cell: ProcessId,
    rtg: ProcessId,
}

/// Two batteries (1.4 kJ) on a bus with 3 W of load and a 6 W array: they
/// empty every night and fill every day. A crew draining `water`. A fuel
/// cell and an RTG, both off unless a test turns them on.
fn vessel(water: &[(f64, f64)], crew_rate: f64, skipping: bool) -> Vessel {
    let mut b = Builder::new();
    let (ec, w, h2) = (b.resource("EC"), b.resource("Water"), b.resource("H2"));
    let (bus, nw, nh) = (b.node(ec), b.node(w), b.node(h2));
    let batteries = [
        b.store(bus, Store::new(600.0, 1000.0).max_rate(50.0)),
        b.store(bus, Store::new(100.0, 400.0)),
    ];
    let water: Vec<StoreId> =
        water.iter().map(|&(level, limit)| b.store(nw, Store::new(level, 1000.0).max_discharge(limit))).collect();
    let hydrogen = b.store(nh, Store::new(50.0, 50.0));
    b.process(Process::load(0).named("avionics").input(bus, 1.0));
    let heater = b.process(Process::load(1).named("heater").input(bus, 2.0));
    let crew = if crew_rate > 0.0 {
        b.process(Process::load(0).named("crew").input(nw, crew_rate))
    } else {
        b.process(Process::load(0).named("crew").demand(0.0).input(nw, 1.0))
    };
    let array = b.process(Process::producer(0).named("array").output(bus, 6.0));
    let cell = b.process(Process::producer(1).named("cell").demand(0.0).input(nh, 0.001).output(bus, 3.0));
    let rtg = b.process(Process::producer(0).named("rtg").demand(0.0).output(bus, 0.5));
    let options = Options { cycle_skipping: skipping, ..strict_sim() };
    let mut sim = Sim::with_options(&b.build(), 0.0, options).unwrap();
    let sun = sim.add_condition(1.0);
    sim.bind(array, sun).unwrap();
    // Sunset at 0.3 P into each orbit, sunrise 0.38 P later.
    sim.schedule_periodic(0.3 * PERIOD, PERIOD, Action::SetCondition(sun, 0.0)).unwrap();
    sim.schedule_periodic((0.3 + NIGHT) * PERIOD, PERIOD, Action::SetCondition(sun, 1.0)).unwrap();
    Vessel { sim, sun, batteries, water, hydrogen, crew, heater, cell, rtg }
}

fn run(v: &mut Vessel, t: f64) -> Vec<Event> {
    let mut out = Vec::new();
    v.sim.advance_with(t, &mut |e| out.push(e.clone())).unwrap();
    out
}

/// The largest difference in any store's level, as a fraction of capacity,
/// and a check that rates and activities agree.
#[track_caller]
fn compare(a: &Vessel, b: &Vessel) -> f64 {
    assert_eq!(a.sim.time(), b.sim.time());
    let problem = a.sim.problem_now();
    let mut worst = 0.0f64;
    for s in 0..a.sim.stores() {
        let id = StoreId(s);
        let cap = problem.stores[s].capacity;
        let gap = (a.sim.level(id) - b.sim.level(id)).abs() / cap;
        assert!(gap <= 1e-6, "store {s}: {} against {}", a.sim.level(id), b.sim.level(id));
        assert!((a.sim.rate(id) - b.sim.rate(id)).abs() <= 1e-9, "store {s} rate");
        worst = worst.max(gap);
    }
    for p in 0..a.sim.processes() {
        let id = ProcessId(p);
        assert!((a.sim.activity(id) - b.sim.activity(id)).abs() <= 1e-9, "process {p}");
    }
    worst
}

fn time_of(events: &[Event], cause: Cause) -> f64 {
    events.iter().find(|e| e.causes.contains(&cause)).map(|e| e.time).expect("the event happened")
}

#[test]
fn a_year_of_orbits_with_batteries_that_cycle() {
    let end = 5800.37 * PERIOD;
    let mut plain = vessel(&[(1000.0, f64::INFINITY)], 0.0, false);
    let mut skipping = vessel(&[(1000.0, f64::INFINITY)], 0.0, true);
    run(&mut plain, end);
    let events = run(&mut skipping, end);
    let worst = compare(&plain, &skipping);
    let (a, b) = (plain.sim.stats(), skipping.sim.stats());
    eprintln!(
        "year of orbits: {} events without skipping; with: {} events, {} periods recorded, {} skipped in {} skips; \
         worst level difference {worst:.2e} of capacity",
        a.events, b.events, b.recorded_periods, b.skipped_periods, b.skips
    );
    // Four events an orbit (sunset, batteries empty, sunrise, batteries
    // full) without skipping; with it, two orbits to see the pattern and
    // one skip.
    assert!(a.events > 4 * 5800);
    assert_eq!(b.skips, 1);
    assert!(b.skipped_periods >= 5790 && b.events < 60, "{b:?}");
    let skip = events.iter().find(|e| matches!(e.causes[0], Cause::CycleSkip { .. })).unwrap();
    assert!(skip.stores.is_empty(), "nothing drifts: {skip:?}");
}

#[test]
fn a_tank_that_runs_out_in_period_40_of_1000_is_caught() {
    // Water for 40.5 orbits. The pattern holds for 40 orbits, breaks when
    // the tank empties (the crew stop), and a new pattern follows.
    let rate = 1000.0 / (40.5 * PERIOD);
    let end = 1000.0 * PERIOD;
    let mut plain = vessel(&[(1000.0, f64::INFINITY)], rate, false);
    let mut skipping = vessel(&[(1000.0, f64::INFINITY)], rate, true);
    let water = plain.water[0];
    let (ea, eb) = (run(&mut plain, end), run(&mut skipping, end));
    compare(&plain, &skipping);
    let (dry_a, dry_b) = (time_of(&ea, Cause::StoreEmpty(water)), time_of(&eb, Cause::StoreEmpty(water)));
    assert!((dry_a - 40.5 * PERIOD).abs() < 1e-6);
    assert!((dry_a - dry_b).abs() < 1e-6, "{dry_a} against {dry_b}");
    let skips: Vec<(f64, u64)> = eb
        .iter()
        .filter_map(|e| match e.causes[0] {
            Cause::CycleSkip { periods, .. } => Some((e.time / PERIOD, periods)),
            _ => None,
        })
        .collect();
    eprintln!("tank dry at orbit {:.3}; skips (ending at orbit, periods): {skips:?}", dry_b / PERIOD);
    // One skip before the tank runs dry, stopping short of it; one after.
    assert_eq!(skips.len(), 2, "{skips:?}");
    assert!(skips[0].0 < 40.0 && skips[0].1 >= 35);
    assert!(skips[1].0 > 41.0 && skips[1].1 >= 950);
    // The skip event reports the drifting store's new segment.
    let first = eb.iter().find(|e| matches!(e.causes[0], Cause::CycleSkip { .. })).unwrap();
    assert_eq!(first.stores.len(), 1);
    assert_eq!(first.stores[0].store, water);
    assert!((first.stores[0].level - (1000.0 - rate * first.time)).abs() < 1e-6);
    assert_eq!(skipping.sim.activity(skipping.crew), 0.0);
}

#[test]
fn two_tanks_drained_in_proportion_drift_at_a_constant_rate() {
    let rate = 1000.0 / (300.5 * PERIOD);
    let tanks = [(300.0, f64::INFINITY), (700.0, f64::INFINITY)];
    let end = 400.0 * PERIOD;
    let mut plain = vessel(&tanks, rate, false);
    let mut skipping = vessel(&tanks, rate, true);
    let (ea, eb) = (run(&mut plain, end), run(&mut skipping, end));
    compare(&plain, &skipping);
    // Both tanks empty in the same instant, in both runs.
    let dry = time_of(&ea, Cause::StoreEmpty(plain.water[0]));
    assert_eq!(dry, time_of(&ea, Cause::StoreEmpty(plain.water[1])));
    assert!((dry - time_of(&eb, Cause::StoreEmpty(plain.water[1]))).abs() < 1e-6);
    assert!(skipping.sim.stats().skipped_periods > 380, "{:?}", skipping.sim.stats());
}

#[test]
fn a_split_that_is_not_proportional_blocks_the_skip_but_not_the_answer() {
    // One of the two tanks is held at its rate limit, so the pair does not
    // drain in proportion and the detector cannot show the split will stay
    // put. It declines; the result is event-by-event simulation.
    let rate = 1000.0 / (300.5 * PERIOD);
    let tanks = [(300.0, rate / 10.0), (700.0, f64::INFINITY)];
    let end = 100.0 * PERIOD;
    let mut plain = vessel(&tanks, rate, false);
    let mut skipping = vessel(&tanks, rate, true);
    run(&mut plain, end);
    run(&mut skipping, end);
    assert_eq!(compare(&plain, &skipping), 0.0);
    assert_eq!(skipping.sim.stats().skipped_periods, 0);
    assert!(skipping.sim.stats().recorded_periods > 90);
}

#[test]
fn batteries_still_converging_are_not_skipped_until_they_repeat() {
    // A much larger battery bank: 4 kJ a day more comes in than goes out,
    // so for the first orbits the batteries neither fill nor empty. Their
    // charge split follows free capacity and their discharge split follows
    // level, so the change per orbit is not constant. No skip until they
    // start filling every day.
    let build = |skipping: bool| {
        let mut b = Builder::new();
        let ec = b.resource("EC");
        let bus = b.node(ec);
        let x = b.store(bus, Store::new(20_000.0, 100_000.0));
        let y = b.store(bus, Store::new(30_000.0, 60_000.0));
        b.process(Process::load(0).input(bus, 3.0));
        let array = b.process(Process::producer(0).output(bus, 6.0));
        let mut sim =
            Sim::with_options(&b.build(), 0.0, Options { cycle_skipping: skipping, ..strict_sim() }).unwrap();
        let sun = sim.add_condition(1.0);
        sim.bind(array, sun).unwrap();
        sim.schedule_periodic(0.3 * PERIOD, PERIOD, Action::SetCondition(sun, 0.0)).unwrap();
        sim.schedule_periodic(0.68 * PERIOD, PERIOD, Action::SetCondition(sun, 1.0)).unwrap();
        (sim, x, y)
    };
    let end = 500.0 * PERIOD;
    let (mut plain, x, y) = build(false);
    let (mut skipping, ..) = build(true);
    let mut full = f64::INFINITY;
    plain
        .advance_with(end, &mut |e| {
            if e.causes.contains(&Cause::StoreFull(x)) || e.causes.contains(&Cause::StoreFull(y)) {
                full = full.min(e.time);
            }
        })
        .unwrap();
    let mut first_skip = f64::INFINITY;
    skipping
        .advance_with(end, &mut |e| {
            if let Cause::CycleSkip { periods, .. } = e.causes[0] {
                first_skip = first_skip.min(e.time - periods as f64 * PERIOD);
            }
        })
        .unwrap();
    assert!(full > 10.0 * PERIOD && full.is_finite());
    assert!(first_skip > full, "skipped from {first_skip} but the pattern began at {full}");
    for s in [x, y] {
        assert!((plain.level(s) - skipping.level(s)).abs() <= 1e-6 * 100_000.0);
    }
    assert!(skipping.stats().skipped_periods > 400);
}

#[test]
fn a_hysteresis_controller_inside_the_pattern_and_its_fuel_running_out() {
    // The fuel cell runs on the controller every night; its hydrogen drifts
    // down by the same amount each orbit until there is none.
    let end = 600.0 * PERIOD;
    let make = |skipping: bool| {
        let mut v = vessel(&[(1000.0, f64::INFINITY)], 0.0, skipping);
        v.sim.hysteresis(v.batteries[0], 200.0, 800.0, v.cell, 1.0, 0.0).unwrap();
        v
    };
    let (mut plain, mut skipping) = (make(false), make(true));
    let (ea, eb) = (run(&mut plain, end), run(&mut skipping, end));
    compare(&plain, &skipping);
    let h2 = plain.hydrogen;
    let (dry_a, dry_b) = (time_of(&ea, Cause::StoreEmpty(h2)), time_of(&eb, Cause::StoreEmpty(h2)));
    assert!((dry_a - dry_b).abs() < 1e-6, "{dry_a} against {dry_b}");
    let s = skipping.sim.stats();
    eprintln!(
        "hysteresis: hydrogen out at orbit {:.2}; {} events without skipping, {} with ({} periods skipped in {} skips)",
        dry_a / PERIOD,
        plain.sim.stats().events,
        s.events,
        s.skipped_periods,
        s.skips
    );
    assert!(dry_a > 20.0 * PERIOD && dry_a < 580.0 * PERIOD);
    assert!(s.skips >= 2 && s.skipped_periods > 500, "{s:?}");
}

#[test]
fn a_controller_on_a_total_inside_the_pattern_skips_and_equals_event_by_event() {
    // As above, with the controller on the two batteries together (a fuel
    // cell on the vessel's total charge: specs/design/power.md POW-15).
    let end = 600.0 * PERIOD;
    let make = |skipping: bool| {
        let mut v = vessel(&[(1000.0, f64::INFINITY)], 0.0, skipping);
        let both = v.batteries;
        v.sim.watch_total(&both, 0.2 * 1400.0, Direction::Falling, vec![Action::SetDemand(v.cell, 1.0)]).unwrap();
        v.sim.watch_total(&both, 0.8 * 1400.0, Direction::Rising, vec![Action::SetDemand(v.cell, 0.0)]).unwrap();
        v
    };
    let (mut plain, mut skipping) = (make(false), make(true));
    let (ea, eb) = (run(&mut plain, end), run(&mut skipping, end));
    let worst = compare(&plain, &skipping);
    let h2 = plain.hydrogen;
    let (dry_a, dry_b) = (time_of(&ea, Cause::StoreEmpty(h2)), time_of(&eb, Cause::StoreEmpty(h2)));
    assert!((dry_a - dry_b).abs() < 1e-6, "{dry_a} against {dry_b}");
    let s = skipping.sim.stats();
    eprintln!(
        "controller on a total: hydrogen out at orbit {:.2}; {} events without skipping, {} with ({} periods skipped in {} skips); worst {worst:.2e}",
        dry_a / PERIOD,
        plain.sim.stats().events,
        s.events,
        s.skipped_periods,
        s.skips
    );
    assert!(dry_a > 20.0 * PERIOD && dry_a < 580.0 * PERIOD);
    assert!(s.skips >= 2 && s.skipped_periods > 500, "{s:?}");
}

#[test]
fn one_off_changes_and_trajectories_bound_the_skip() {
    // The heater is switched off at orbit 500.3 (a one-off), and an RTG
    // with a short half-life hands over a new output every 1%: about every
    // 29 orbits. Skips run between those and never across them.
    let end = 1000.0 * PERIOD;
    let make = |skipping: bool| {
        let mut v = vessel(&[(1000.0, f64::INFINITY)], 0.0, skipping);
        v.sim.schedule(500.3 * PERIOD, Action::SetDemand(v.heater, 0.0)).unwrap();
        let decay = Trajectory::decay(0.0, 1.0, 2000.0 * PERIOD);
        v.sim.drive(v.rtg, Drive::new(decay, Tolerance::Relative(0.01))).unwrap();
        v
    };
    let (mut plain, mut skipping) = (make(false), make(true));
    let (ea, eb) = (run(&mut plain, end), run(&mut skipping, end));
    compare(&plain, &skipping);
    let aperiodic = |events: &[Event]| -> Vec<f64> {
        events
            .iter()
            .filter(|e| e.causes.iter().any(|c| matches!(c, Cause::Trajectory { .. } | Cause::Scheduled(nova_solver::sim::ScheduleId(2)))))
            .map(|e| e.time)
            .collect()
    };
    // Every one-off and trajectory event happened, at the same time, in both.
    assert_eq!(aperiodic(&ea), aperiodic(&eb));
    assert!(aperiodic(&ea).len() > 30);
    for e in &eb {
        if let Cause::CycleSkip { periods, .. } = e.causes[0] {
            let from = e.time - periods as f64 * PERIOD;
            assert!(aperiodic(&ea).iter().all(|&t| t <= from || t >= e.time), "skip {from}..{} crosses an event", e.time);
        }
    }
    let s = skipping.sim.stats();
    assert!(s.skipped_periods > 700, "{s:?}");
    assert_eq!(skipping.sim.demand(skipping.heater), 0.0);
    let _ = skipping.sun;
}

#[test]
fn event_times_do_not_drift_over_a_year_of_orbits() {
    // Event by event for 5,800 orbits. Sunsets are at exactly
    // `first + k·period`. The batteries empty a fixed time after each
    // sunset and fill a fixed time after each sunrise; over the year those
    // offsets must not wander.
    let mut v = vessel(&[(1000.0, f64::INFINITY)], 0.0, false);
    let events = run(&mut v, 5800.0 * PERIOD);
    let (mut sunset, mut sunrise) = (f64::NAN, f64::NAN);
    let (mut k_set, mut k_rise) = (0u64, 0u64);
    let mut empties: Vec<f64> = Vec::new();
    let mut fills: Vec<f64> = Vec::new();
    for e in &events {
        for c in &e.causes {
            match c {
                Cause::Scheduled(id) if id.0 == 0 => {
                    assert_eq!(e.time, 0.3 * PERIOD + k_set as f64 * PERIOD, "sunset {k_set}");
                    k_set += 1;
                    sunset = e.time;
                }
                Cause::Scheduled(_) => {
                    assert_eq!(e.time, (0.3 + NIGHT) * PERIOD + k_rise as f64 * PERIOD, "sunrise {k_rise}");
                    k_rise += 1;
                    sunrise = e.time;
                }
                Cause::StoreEmpty(s) if *s == v.batteries[0] => empties.push(e.time - sunset),
                Cause::StoreFull(s) if *s == v.batteries[0] => fills.push(e.time - sunrise),
                _ => {}
            }
        }
    }
    assert_eq!(k_set, 5800);
    // The first orbit starts from the initial charge; from the second on
    // the pattern is the same.
    let spread = |v: &[f64]| {
        let v = &v[2..];
        let (lo, hi) = v.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), &x| (lo.min(x), hi.max(x)));
        (hi - lo, lo)
    };
    let ((spread_e, empty_after), (spread_f, full_after)) = (spread(&empties), spread(&fills));
    eprintln!(
        "over 5,800 orbits (t up to {:.2e} s): batteries empty {empty_after:.6} s after sunset (spread {spread_e:.2e} s), \
         full {full_after:.6} s after sunrise (spread {spread_f:.2e} s)",
        5800.0 * PERIOD
    );
    // 1400 J at 3 W; 1400 J at 3 W of surplus.
    assert!((empty_after - 1400.0 / 3.0).abs() < 1e-6 && (full_after - 1400.0 / 3.0).abs() < 1e-6);
    // Within a few units in the last place of t = 3.2e7 s (ulp 3.7e-9 s).
    assert!(spread_e < 5e-8 && spread_f < 5e-8);
}
