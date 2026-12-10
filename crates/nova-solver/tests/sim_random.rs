//! The time layer on randomised problems with random schedules: invariant
//! 12 (one call equals many), invariant 13 (cycle skipping equals
//! event-by-event simulation), conservation over time, agreement of the
//! rates in force with a fresh solve at arbitrary times, and agreement with
//! an independent reference stepper built on the oracle.

mod common;
use common::stepper::Stepper;
use common::strict_sim;
use nova_solver::gen::{self, Rng};
use nova_solver::sim::{Action, Cause, Direction, Options, Sim};
use nova_solver::{compare, verify, Problem, ProcessId, Solution, StoreId};

/// Seeds per generator. `NOVA_SIM_SCALE=5` runs five times as many;
/// `NOVA_SOLVER_FIRST_SEED` moves the window.
fn seeds(default: u64) -> std::ops::Range<u64> {
    let get = |name: &str, default: u64| {
        std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
    };
    let first = get("NOVA_SOLVER_FIRST_SEED", 0);
    first..first + default * get("NOVA_SIM_SCALE", 1)
}

type Generator = (&'static str, fn(u64) -> Problem, f64);

/// Generator, and a horizon long enough for most stores to hit a limit.
const GENERATORS: [Generator; 5] = [
    ("random_problem", gen::random_problem, 400.0),
    ("random_network", gen::random_network, 400.0),
    ("random_consumers", gen::random_consumers, 300.0),
    ("rocket", |s| gen::staged_rocket(40, s), 600.0),
    ("station", |s| gen::station(60, if s % 2 == 0 { 1.0 } else { 0.0 }, s), 20_000.0),
];

/// Random demand changes over `(0, horizon)`.
fn demand_schedule(problem: &Problem, horizon: f64, rng: &mut Rng) -> Vec<(f64, ProcessId, f64)> {
    let mut out = Vec::new();
    for _ in 0..rng.range(0, 5) {
        let p = rng.range(0, problem.processes.len() - 1);
        // Round times make coincidences with store events likely.
        let at = if rng.chance(0.5) {
            (rng.unit() * horizon / 10.0).round() * 10.0
        } else {
            rng.unit() * horizon
        };
        out.push((at, ProcessId(p), rng.pick(&[0.0, 0.25, 1.0, 2.0, 3.0])));
    }
    out
}

/// A simulation of `problem` with a random demand schedule and, if `extras`,
/// random watches with actions.
fn scenario(problem: &Problem, horizon: f64, seed: u64, extras: bool, options: Options) -> Sim {
    let mut rng = Rng::new(seed ^ 0x51D);
    let mut sim = Sim::with_options(problem, 0.0, options).unwrap();
    for (at, p, d) in demand_schedule(problem, horizon, &mut rng) {
        sim.schedule(at, Action::SetDemand(p, d)).unwrap();
    }
    if extras && !problem.stores.is_empty() {
        for _ in 0..rng.range(0, 3) {
            let s = rng.range(0, problem.stores.len() - 1);
            let p = ProcessId(rng.range(0, problem.processes.len() - 1));
            let cap = problem.stores[s].capacity;
            let (lo, hi) = (cap * rng.pick(&[0.0, 0.1, 0.2, 0.5]), cap * rng.pick(&[0.6, 0.8, 1.0]));
            if lo < hi {
                let (on, off) = (rng.pick(&[1.0, 2.0]), rng.pick(&[0.0, 0.5]));
                if rng.chance(0.5) {
                    sim.hysteresis(StoreId(s), lo, hi, p, on, off).unwrap();
                } else {
                    sim.hysteresis(StoreId(s), lo, hi, p, off, on).unwrap();
                }
            }
        }
    }
    sim
}

fn solution_of(sim: &Sim) -> Solution {
    Solution {
        activity: (0..sim.processes()).map(|p| sim.activity(ProcessId(p))).collect(),
        discharge: (0..sim.stores()).map(|s| sim.discharge(StoreId(s))).collect(),
        charge: (0..sim.stores()).map(|s| sim.charge(StoreId(s))).collect(),
        edge_flow: None,
    }
}

fn state(sim: &Sim) -> (f64, Vec<u64>, Vec<u64>, u64) {
    let mut levels = Vec::new();
    for s in 0..sim.stores() {
        levels.push(sim.level(StoreId(s)).to_bits());
        levels.push(sim.discharge(StoreId(s)).to_bits());
        levels.push(sim.charge(StoreId(s)).to_bits());
        levels.push(sim.vented(StoreId(s)).to_bits());
    }
    let acts = (0..sim.processes()).map(|p| sim.activity(ProcessId(p)).to_bits()).collect();
    (sim.time(), levels, acts, sim.stats().events)
}

/// **Invariant 12.** Simulating to `T` in one call leaves exactly the state
/// that any sequence of shorter calls leaves: bit for bit.
#[test]
fn one_call_equals_many_small_calls() {
    let mut cases = 0;
    let mut events = 0;
    for &(name, make, horizon) in &GENERATORS {
        for seed in seeds(if name == "station" { 10 } else { 100 }) {
            let problem = make(seed);
            let mut one = scenario(&problem, horizon, seed, true, strict_sim());
            one.advance_to(horizon).unwrap_or_else(|e| panic!("{name} seed {seed}: {e}"));
            let mut many = scenario(&problem, horizon, seed, true, strict_sim());
            let mut rng = Rng::new(seed ^ 0xABCD);
            let calls = rng.range(2, 60);
            let mut times: Vec<f64> = (0..calls).map(|_| rng.unit() * horizon).collect();
            times.sort_by(f64::total_cmp);
            times.push(horizon);
            for (k, &t) in times.iter().enumerate() {
                match k % 3 {
                    // Event by event up to `t`.
                    0 => while many.step(t).unwrap().is_some() {},
                    // A repeated call to the same time does nothing.
                    1 => {
                        many.advance_to(t).unwrap();
                        assert_eq!(many.advance_to(t).unwrap().events, 0);
                    }
                    _ => {
                        many.advance_to(t).unwrap();
                    }
                }
            }
            assert_eq!(state(&one), state(&many), "{name} seed {seed}");
            cases += 1;
            events += one.stats().events;
        }
    }
    eprintln!("invariant 12: {cases} scenarios, {events} events, bitwise equal");
}

/// Conservation over time: for every resource, what the stores hold plus
/// what has been vented changes only by the integral of what processes made
/// and used. Also: at every event and at random times between events, the
/// rates in force pass the static checkers for the problem as it then
/// stands and equal a fresh solve of it by the oracle. That second part is
/// the test that rates really are constant between events (§6.1) — the
/// simulation does not re-solve between them, and a block it has not
/// re-solved may be working from levels that are long out of date.
#[test]
fn resources_are_conserved_and_rates_hold_between_events() {
    let (mut cases, mut events, mut checks) = (0, 0u64, 0u64);
    let (mut worst, mut worst_at) = (0.0f64, String::new());
    let mut worst_gap = 0.0f64;
    for &(name, make, horizon) in &GENERATORS {
        for seed in seeds(if name == "station" { 4 } else { 60 }) {
            let problem = make(seed);
            if std::env::var_os("NOVA_SIM_TRACE").is_some() {
                eprintln!("{name} seed {seed}");
            }
            let mut sim = scenario(&problem, horizon, seed, true, strict_sim());
            let mut rng = Rng::new(seed ^ 0xC0);
            let nr = problem.resources.len();
            let total = |sim: &Sim| {
                let mut v = vec![0.0f64; nr];
                for s in 0..sim.stores() {
                    let r = problem.resource_of_store(StoreId(s)).0;
                    v[r] += sim.level(StoreId(s)) + sim.vented(StoreId(s));
                }
                v
            };
            let start = total(&sim);
            let mut made = vec![0.0f64; nr];
            let mut moved = vec![0.0f64; nr];
            let mut checkpoints: Vec<f64> = (0..4).map(|_| rng.unit() * horizon).collect();
            checkpoints.sort_by(f64::total_cmp);
            checkpoints.push(horizon);
            let mut check = |sim: &Sim, what: &str| {
                let now = sim.problem_now();
                let solution = solution_of(sim);
                let v = verify::check_static(&now, &solution);
                assert!(v.is_empty(), "{name} seed {seed} {what} t={}: {v:?}\n{now}", sim.time());
                let fresh = nova_solver::solve(&now).expect("oracle solves");
                let d = compare::differences(&now, &solution, &fresh, compare::TOL);
                assert!(d.is_empty(), "{name} seed {seed} {what} t={}: {d:?}\n{now}", sim.time());
                worst_gap = worst_gap.max(compare::worst(&now, &solution, &fresh));
                checks += 1;
            };
            for &limit in &checkpoints {
                loop {
                    let before = sim.time();
                    let activity: Vec<f64> =
                        (0..sim.processes()).map(|p| sim.activity(ProcessId(p))).collect();
                    let event = sim.step(limit).unwrap_or_else(|e| panic!("{name} seed {seed}: {e}"));
                    let dt = sim.time() - before;
                    for (p, process) in problem.processes.iter().enumerate() {
                        for (node, rate) in process.net_by_node() {
                            let r = problem.resource_of_node(node).0;
                            made[r] += activity[p] * rate * dt;
                            moved[r] += (activity[p] * rate * dt).abs();
                        }
                    }
                    match event {
                        Some(_) if name != "station" || rng.chance(0.1) => check(&sim, "after an event"),
                        Some(_) => {}
                        None => break,
                    }
                }
                check(&sim, "between events");
            }
            let end = total(&sim);
            for r in 0..nr {
                let size: f64 = (0..sim.stores())
                    .filter(|&s| problem.resource_of_store(StoreId(s)).0 == r)
                    .map(|s| problem.stores[s].capacity)
                    .sum::<f64>()
                    + moved[r];
                let has_store = (0..sim.stores()).any(|s| problem.resource_of_store(StoreId(s)).0 == r);
                // A resource with no store balances among processes.
                let error = if has_store { end[r] - start[r] - made[r] } else { made[r] };
                let relative = error.abs() / size.max(1e-300);
                if relative > worst {
                    worst = relative;
                    worst_at = format!("{name} seed {seed} resource {}", problem.resources[r].name);
                }
                assert!(
                    relative <= 1e-6,
                    "{name} seed {seed}: {} off by {error} of {size}",
                    problem.resources[r].name
                );
            }
            cases += 1;
            events += sim.stats().events;
        }
    }
    eprintln!(
        "conservation: {cases} scenarios, {events} events; worst relative error {worst:.3e} ({worst_at}); \
         {checks} fresh-solve checks, worst difference {worst_gap:.3e}"
    );
}

/// The simulation against the independent reference stepper: same levels at
/// several times along the way.
#[test]
fn agrees_with_the_reference_stepper() {
    let (mut cases, mut worst, mut steps) = (0, 0.0f64, 0usize);
    let mut worst_at = String::new();
    for &(name, make, horizon) in &GENERATORS {
        for seed in seeds(if name == "station" { 3 } else { 60 }) {
            let problem = make(seed);
            let mut rng = Rng::new(seed ^ 0x51D);
            let schedule = demand_schedule(&problem, horizon, &mut rng);
            let mut sim = scenario(&problem, horizon, seed, false, strict_sim());
            let mut reference = Stepper::new(&problem, 0.0, schedule);
            for k in 1..=4 {
                let t = horizon * k as f64 / 4.0;
                sim.advance_to(t).unwrap_or_else(|e| panic!("{name} seed {seed}: {e}"));
                reference.advance_to(t);
                for (s, store) in problem.stores.iter().enumerate() {
                    if store.vent {
                        continue;
                    }
                    let (a, b) = (sim.level(StoreId(s)), reference.problem.stores[s].level);
                    let gap = (a - b).abs() / store.capacity.max(1e-300);
                    if gap > worst {
                        worst = gap;
                        worst_at = format!("{name} seed {seed}");
                    }
                    assert!(
                        gap <= 1e-6,
                        "{name} seed {seed} t={t}: store {s} ({}) is {a}, reference {b}",
                        store.name
                    );
                }
            }
            cases += 1;
            steps += reference.steps;
        }
    }
    eprintln!(
        "reference stepper: {cases} scenarios, {steps} oracle steps; worst level difference \
         {worst:.3e} of capacity ({worst_at})"
    );
}

/// A random periodic scenario: a condition switched on and off with a
/// period on a random subset of processes, sometimes a hysteresis
/// controller, sometimes a one-off change in the middle.
fn periodic(problem: &Problem, seed: u64, options: Options) -> (Sim, f64) {
    let mut rng = Rng::new(seed ^ 0xCAFE);
    let mut sim = Sim::with_options(problem, 0.0, options).unwrap();
    let period = rng.pick(&[60.0, 100.0, 333.3, 1000.0]);
    let sun = sim.add_condition(1.0);
    let mut bound = 0;
    for (p, process) in problem.processes.iter().enumerate() {
        let source = process.inputs.is_empty();
        if rng.chance(if source { 0.9 } else { 0.2 }) {
            sim.bind(ProcessId(p), sun).unwrap();
            bound += 1;
        }
    }
    if bound == 0 {
        sim.bind(ProcessId(0), sun).unwrap();
    }
    let duty = rng.pick(&[0.3, 0.5, 0.62]);
    let phase = rng.unit() * period;
    sim.schedule_periodic(phase, period, Action::SetCondition(sun, 0.0)).unwrap();
    sim.schedule_periodic(phase + (1.0 - duty) * period, period, Action::SetCondition(sun, 1.0)).unwrap();
    if !problem.stores.is_empty() && rng.chance(0.5) {
        let s = rng.range(0, problem.stores.len() - 1);
        let cap = problem.stores[s].capacity;
        let p = ProcessId(rng.range(0, problem.processes.len() - 1));
        sim.hysteresis(StoreId(s), 0.2 * cap, 0.8 * cap, p, 1.0, 0.0).unwrap();
    }
    let periods = rng.pick(&[20.0, 77.0, 400.0]) + rng.unit();
    let end = periods * period;
    if rng.chance(0.3) {
        let p = ProcessId(rng.range(0, problem.processes.len() - 1));
        sim.schedule(end * rng.uniform(0.2, 0.8), Action::SetDemand(p, rng.pick(&[0.0, 1.0, 2.0]))).unwrap();
    }
    (sim, end)
}

/// **Invariant 13.** With cycle skipping on, the state at the end equals
/// event-by-event simulation to 1e-6 of each store's capacity, and the
/// rates in force are the same.
#[test]
fn cycle_skipping_equals_event_by_event_simulation() {
    let (mut cases, mut skipped_cases, mut skipped, mut simulated) = (0, 0, 0u64, 0u64);
    let (mut drift_cases, mut partial_cases) = (0, 0);
    let (mut worst, mut worst_at) = (0.0f64, String::new());
    for &(name, make, _) in &GENERATORS {
        for seed in seeds(if name == "station" { 4 } else { 80 }) {
            let problem = make(seed);
            let (mut plain, end) = periodic(&problem, seed, strict_sim());
            let (mut skipping, _) =
                periodic(&problem, seed, Options { cycle_skipping: true, ..strict_sim() });
            plain.advance_to(end).unwrap_or_else(|e| panic!("{name} seed {seed}: {e}"));
            let mut skips = Vec::new();
            skipping
                .advance_with(end, &mut |e| {
                    if let Some(Cause::CycleSkip { periods, .. }) = e.causes.first() {
                        skips.push((e.time, *periods, e.stores.len()));
                    }
                })
                .unwrap_or_else(|e| panic!("{name} seed {seed} (skipping): {e}"));
            assert_eq!(plain.time(), skipping.time());
            for (s, store) in problem.stores.iter().enumerate() {
                let (a, b) = (skipping.level(StoreId(s)), plain.level(StoreId(s)));
                let gap = (a - b).abs() / store.capacity.max(1e-300);
                if gap > worst {
                    worst = gap;
                    worst_at = format!("{name} seed {seed}");
                }
                assert!(
                    gap <= 1e-6,
                    "{name} seed {seed}: store {s} ({}) is {a} with skipping, {b} without; skips {skips:?}",
                    store.name
                );
            }
            if std::env::var_os("NOVA_SIM_TRACE").is_some() {
                for (s, store) in problem.stores.iter().enumerate() {
                    let (a, b) = (skipping.level(StoreId(s)), plain.level(StoreId(s)));
                    if (a - b).abs() > 1e-12 * store.capacity {
                        eprintln!(
                            "{name} seed {seed}: store {s} ({}) {a} against {b} of {}; rate {}; skips {skips:?}",
                            store.name, store.capacity, plain.rate(StoreId(s))
                        );
                    }
                }
            }
            let now = plain.problem_now();
            let d = compare::differences(&now, &solution_of(&skipping), &solution_of(&plain), compare::TOL);
            assert!(d.is_empty(), "{name} seed {seed}: {d:?}; skips {skips:?}");
            cases += 1;
            skipped_cases += usize::from(!skips.is_empty());
            // Scenarios in which a skip carried stores along at a constant
            // drift, and scenarios that needed more than one skip (the
            // pattern broke and re-formed).
            drift_cases += usize::from(skips.iter().any(|s| s.2 > 0));
            partial_cases += usize::from(skips.len() > 1);
            skipped += skipping.stats().skipped_periods;
            simulated += skipping.stats().events;
        }
    }
    eprintln!(
        "invariant 13: {cases} scenarios, {skipped_cases} with at least one skip ({drift_cases} with drifting \
         stores, {partial_cases} with more than one skip), {skipped} periods skipped, {simulated} events \
         simulated; worst level difference {worst:.3e} of capacity ({worst_at})"
    );
    assert!(skipped_cases * 2 > cases, "cycle skipping hardly ever applied");
}

/// Invariants 12 and 13 together: several calls with skipping (each call
/// starts its own detection) against one call without.
#[test]
fn cycle_skipping_with_calls_split_at_random_times_is_still_right() {
    for seed in seeds(60) {
        let problem = gen::random_problem(seed);
        let (mut plain, end) = periodic(&problem, seed, strict_sim());
        let (mut skipping, _) = periodic(&problem, seed, Options { cycle_skipping: true, ..strict_sim() });
        plain.advance_to(end).unwrap();
        let mut rng = Rng::new(seed);
        let mut times: Vec<f64> = (0..rng.range(1, 4)).map(|_| rng.unit() * end).collect();
        times.sort_by(f64::total_cmp);
        times.push(end);
        for t in times {
            skipping.advance_to(t).unwrap();
        }
        for (s, store) in problem.stores.iter().enumerate() {
            let (a, b) = (skipping.level(StoreId(s)), plain.level(StoreId(s)));
            assert!(
                (a - b).abs() <= 1e-6 * store.capacity,
                "seed {seed}: store {s} is {a} with skipping, {b} without"
            );
        }
    }
}

#[test]
fn watches_fire_exactly_on_random_problems() {
    // Every threshold event leaves its store at exactly the watched level,
    // and every boundary event at exactly zero or capacity.
    let mut fired = 0;
    for seed in seeds(150) {
        let problem = gen::random_problem(seed);
        if problem.stores.is_empty() {
            continue;
        }
        let mut sim = scenario(&problem, 400.0, seed, false, strict_sim());
        let mut rng = Rng::new(seed ^ 0x77);
        let mut levels = Vec::new();
        for _ in 0..4 {
            let s = rng.range(0, problem.stores.len() - 1);
            let level = problem.stores[s].capacity * rng.pick(&[0.0, 0.1, 1.0 / 3.0, 0.5, 0.9, 1.0]);
            let direction = if rng.chance(0.5) { Direction::Falling } else { Direction::Rising };
            let id = sim.watch(StoreId(s), level, direction, vec![]).unwrap();
            levels.push((id, level));
        }
        sim.advance_with(400.0, &mut |e| {
            for c in &e.causes {
                let (store, want) = match *c {
                    Cause::Threshold { watch, store } => {
                        (store, levels.iter().find(|l| l.0 == watch).unwrap().1)
                    }
                    Cause::StoreEmpty(s) => (s, 0.0),
                    Cause::StoreFull(s) => (s, problem.stores[s.0].capacity),
                    _ => continue,
                };
                let change = e.stores.iter().find(|x| x.store == store).expect("store reported");
                let boundary = change.level == 0.0 || change.level == problem.stores[store.0].capacity;
                assert!(change.level == want || boundary, "seed {seed}: {c:?} left {}", change.level);
                fired += 1;
            }
        })
        .unwrap();
    }
    assert!(fired > 100, "{fired}");
}
