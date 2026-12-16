//! The fast solver against the oracle and against every invariant checker.
//!
//! The hand-written rule and regression tests (`rules.rs`, `regressions.rs`)
//! and the shape tests (`shapes.rs`) already put the fast solver through
//! `common::solve_checked`. This file adds the randomised suites, the fast
//! solver's own features (re-solve, blocks, the everything-at-demand
//! shortcut) and its failure path.
//!
//! In every test the fast solver runs with falling back to the oracle
//! disabled, unless the test is about falling back: a fast-path failure is a
//! test failure, not a silent pass.

mod common;
use common::{assert_clean, assert_same, fast_checked, fast_strict};
use nova_solver::fast::{self, Options, Solver};
use nova_solver::{compare, gen, verify};
use nova_solver::{Builder, Problem, Process, ProcessId, Store, StoreId};

/// Seeds checked by default. `NOVA_SOLVER_SEEDS=20000` runs a soak; set
/// `NOVA_SOLVER_FIRST_SEED` to move the window.
fn seeds() -> std::ops::Range<u64> {
    let get = |name: &str, default: u64| {
        std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
    };
    let first = get("NOVA_SOLVER_FIRST_SEED", 0);
    first..first + get("NOVA_SOLVER_SEEDS", 600)
}

const NO_SHORTCUT: Options = Options { demand_shortcut: false, fallback: false };
const STRICT: Options = Options { demand_shortcut: true, fallback: false };

/// One generator's seeds: the fast solver passes every checker (with itself
/// as the solver under test for determinism and scale invariance) and agrees
/// with the oracle, with the shortcut on and with it off.
fn equivalence(name: &str, make: fn(u64) -> Problem) {
    let mut worst = 0.0f64;
    let (mut count, mut at_demand) = (0usize, 0usize);
    for seed in seeds() {
        let problem = make(seed);
        let result = std::panic::catch_unwind(|| {
            let oracle = nova_solver::solve(&problem).expect("oracle solves");
            let (_, gap) = fast_checked(&problem, &oracle);
            let mut solver = Solver::with_options(&problem, NO_SHORTCUT);
            let lp = solver.solve().unwrap_or_else(|e| panic!("{e}"));
            assert_same(&problem, &lp, &oracle, "fast solver without the shortcut against oracle");
            assert_clean(&verify::check_static(&problem, &lp), &problem, &lp);
            common::note_retries(&solver);
            let mut solver = Solver::with_options(&problem, STRICT);
            solver.solve().unwrap();
            let all = solver.stats().blocks_at_demand == solver.stats().blocks_solved;
            (gap.max(compare::worst(&problem, &lp, &oracle)), all)
        });
        match result {
            Ok((gap, all)) => {
                worst = worst.max(gap);
                count += 1;
                at_demand += usize::from(all);
            }
            Err(e) => {
                eprintln!("{name} seed {seed} failed");
                std::panic::resume_unwind(e);
            }
        }
    }
    eprintln!(
        "{name}: {count} problems, largest difference from the oracle {worst:.1e} (tolerance {:.0e}); {at_demand} ran entirely at demand; cautious LP retries in this test binary so far: {}",
        compare::TOL,
        common::cautious_retries()
    );
}

#[test]
fn matches_the_oracle_on_random_problems() {
    equivalence("random_problem", gen::random_problem);
}

#[test]
fn matches_the_oracle_on_random_networks() {
    equivalence("random_network", gen::random_network);
}

#[test]
fn matches_the_oracle_on_random_consumers() {
    equivalence("random_consumers", gen::random_consumers);
}

/// Realistic shapes over many seeds and sizes: agreement with the oracle with
/// and without the shortcut, and the static invariants. (The fixed cases of
/// `shapes.rs` also run invariants 10 and 11.) One problem of each shape per
/// hundred seeds of [`seeds`].
#[test]
fn matches_the_oracle_on_generated_shapes() {
    let all = seeds();
    let count = ((all.end - all.start) / 100).max(6);
    let mut worst = 0.0f64;
    let mut problems = 0usize;
    for seed in all.start..all.start + count {
        let mut rng = gen::Rng::new(seed ^ 0x5A4E);
        let cases = [
            ("rocket", gen::staged_rocket(rng.range(20, 320), seed)),
            ("station", gen::station(rng.range(60, 600), rng.pick(&[0.0, 0.1, 0.5, 1.0]), seed)),
            ("comms", gen::comms_network(rng.range(2, 30), seed)),
        ];
        for (name, problem) in cases {
            let oracle = nova_solver::solve(&problem).expect("oracle solves");
            for options in [STRICT, NO_SHORTCUT] {
                let mut solver = Solver::with_options(&problem, options);
                let s = solver.solve().unwrap_or_else(|e| panic!("{name} seed {seed}: {e}"));
                common::note_retries(&solver);
                assert_same(&problem, &s, &oracle, &format!("{name} seed {seed} {options:?}"));
                assert_clean(&verify::check_static(&problem, &s), &problem, &s);
                worst = worst.max(compare::worst(&problem, &s, &oracle));
            }
            problems += 1;
        }
    }
    eprintln!(
        "shapes: {problems} problems, largest difference from the oracle {worst:.1e} (tolerance {:.0e})",
        compare::TOL
    );
}

/// Solving is a pure function of the problem: bit-identical on a second run.
#[test]
fn solving_is_reproducible() {
    for seed in 0..40 {
        let p = gen::random_network(seed);
        assert_eq!(fast_strict(&p), fast_strict(&p));
    }
}

/// Apply `steps` random small changes to a solver, checking after each that
/// the re-solve equals a fresh fast solve and the oracle's fresh solve, and
/// satisfies the static invariants. Returns the number of re-solves.
fn resolve_sequence(problem: &Problem, seed: u64, steps: usize, options: Options) -> usize {
    let mut rng = gen::Rng::new(seed ^ 0x5E501);
    let mut solver = Solver::with_options(problem, options);
    solver.solve().unwrap_or_else(|e| panic!("{e}"));
    for step in 0..steps {
        if !problem.stores.is_empty() && rng.chance(0.5) {
            let s = rng.range(0, problem.stores.len() - 1);
            let cap = problem.stores[s].capacity;
            let level = solver.problem().stores[s].level;
            // Empty, full, half, or a small move that changes no limit.
            let to = rng.pick(&[0.0, cap, cap * 0.5, level * 0.99]);
            solver.set_level(StoreId(s), to);
        } else {
            let p = rng.range(0, problem.processes.len() - 1);
            solver.set_demand(ProcessId(p), rng.pick(&[0.0, 0.25, 1.0, 3.0]));
        }
        let warm = solver.solve().unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}"));
        let changed = solver.problem().clone();
        let what = format!("seed {seed} step {step}");
        assert_same(&changed, &warm, &fast_strict(&changed), &format!("{what}: re-solve against fresh"));
        let oracle = nova_solver::solve(&changed).expect("oracle solves");
        assert_same(&changed, &warm, &oracle, &format!("{what}: re-solve against oracle"));
        assert_clean(&verify::check_static(&changed, &warm), &changed, &warm);
    }
    assert_eq!(solver.totals().fallbacks, 0);
    common::note_retries(&solver);
    steps
}

/// Re-solving after a small change through `set_demand` and `set_level`
/// gives what a fresh solve gives.
#[test]
fn resolve_after_a_change_equals_a_fresh_solve() {
    let all = seeds();
    let mut resolves = 0;
    for seed in all.start..all.start + (all.end - all.start) / 3 {
        for (problem, options) in [
            (gen::random_problem(seed), STRICT),
            (gen::random_network(seed), STRICT),
            (gen::random_network(seed), NO_SHORTCUT),
        ] {
            resolves += resolve_sequence(&problem, seed, 4, options);
        }
    }
    eprintln!(
        "{resolves} re-solves checked; cautious LP retries in this test binary so far: {}",
        common::cautious_retries()
    );
}

/// The same on the realistic shapes, with longer sequences.
#[test]
fn resolve_on_shapes() {
    resolve_sequence(&gen::staged_rocket(50, 2), 1, 12, STRICT);
    resolve_sequence(&gen::staged_rocket(120, 4), 2, 12, NO_SHORTCUT);
    resolve_sequence(&gen::station(300, 0.0, 22), 3, 8, STRICT);
    resolve_sequence(&gen::station(300, 1.0, 23), 4, 8, STRICT);
    resolve_sequence(&gen::comms_network(12, 33), 5, 12, STRICT);
}

/// Stores emptying one after another, as events would have it: each event
/// sets the store that runs out first to exactly zero and re-solves.
#[test]
fn resolve_through_a_run_of_store_events() {
    for (problem, events) in
        [(gen::staged_rocket(50, 3), 25), (gen::station(120, 0.0, 42), 15)]
    {
        let mut solver = Solver::with_options(&problem, STRICT);
        let mut s = solver.solve().unwrap();
        for event in 0..events {
            // The store with the least time left at its current rate.
            let next = (0..problem.stores.len())
                .filter(|&i| s.discharge[i] - s.charge[i] > 1e-9)
                .min_by(|&a, &b| {
                    let left = |i: usize| {
                        solver.problem().stores[i].level / (s.discharge[i] - s.charge[i])
                    };
                    left(a).partial_cmp(&left(b)).unwrap()
                });
            let Some(next) = next else { break };
            solver.set_level(StoreId(next), 0.0);
            s = solver.solve().unwrap_or_else(|e| panic!("event {event}: {e}"));
            let changed = solver.problem().clone();
            let oracle = nova_solver::solve(&changed).expect("oracle solves");
            assert_same(&changed, &s, &oracle, &format!("event {event}"));
            assert_eq!(s.discharge[next], 0.0, "an empty store discharges");
        }
        assert_eq!(solver.totals().fallbacks, 0);
    }
}

fn two_vessels() -> (Problem, usize) {
    let a = gen::staged_rocket(40, 41);
    let b = gen::station(120, 0.3, 42);
    let mut both = a.clone();
    let (r0, n0) = (a.resources.len(), a.nodes.len());
    both.resources.extend(b.resources.iter().cloned());
    for mut n in b.nodes.iter().cloned() {
        n.resource.0 += r0;
        both.nodes.push(n);
    }
    for mut s in b.stores.iter().cloned() {
        s.node.0 += n0;
        both.stores.push(s);
    }
    for mut p in b.processes.iter().cloned() {
        for port in p.inputs.iter_mut().chain(p.outputs.iter_mut()) {
            port.node.0 += n0;
        }
        both.processes.push(p);
    }
    (both, a.processes.len())
}

/// Vessels that share nothing are separate blocks, and a change on one does
/// not cause any work on the other (spec §5, last sentence; §2 "no cost for
/// a vessel with no pending event").
#[test]
fn a_change_on_one_vessel_leaves_the_other_alone() {
    let (both, first_station_process) = two_vessels();
    let mut solver = Solver::with_options(&both, STRICT);
    solver.solve().unwrap();
    assert!(solver.blocks() >= 2);
    assert_eq!(solver.stats().blocks_solved, solver.blocks());

    // Nothing changed: nothing is recomputed.
    let again = solver.solve().unwrap();
    assert_eq!(solver.stats().blocks_solved, 0);
    assert_eq!(solver.stats().parts_routed, 0);
    assert_eq!(solver.stats().lp_solves, 0);
    assert_same(&both, &again, &fast_strict(&both), "unchanged re-solve");

    // A station load changes: only the station's block is recomputed.
    let lab = (first_station_process..both.processes.len())
        .find(|&i| both.processes[i].name.starts_with("lab") && both.processes[i].demand > 0.0)
        .unwrap();
    let rocket_block = solver.block_of(ProcessId(0)).unwrap();
    let station_block = solver.block_of(ProcessId(lab)).unwrap();
    assert_ne!(rocket_block, station_block);
    solver.set_demand(ProcessId(lab), 0.0);
    let s = solver.solve().unwrap();
    assert_eq!(solver.stats().blocks_solved, 1);
    let changed = solver.problem().clone();
    assert_same(&changed, &s, &nova_solver::solve(&changed).unwrap(), "after the lab stops");
}

/// A level change that neither empties nor fills a store changes only that
/// resource's split: no LP is solved and one part is recomputed.
#[test]
fn a_small_level_change_costs_one_split() {
    let problem = gen::station(300, 0.0, 22);
    let mut solver = Solver::with_options(&problem, STRICT);
    let first = solver.solve().unwrap();
    // The busiest store that is not full (a full store that drops below
    // full becomes chargeable, which is a change of limits).
    let busiest = (0..problem.stores.len())
        .filter(|&i| problem.stores[i].level < problem.stores[i].capacity)
        .max_by(|&a, &b| first.discharge[a].partial_cmp(&first.discharge[b]).unwrap())
        .unwrap();
    assert!(first.discharge[busiest] > 0.0);
    solver.set_level(StoreId(busiest), problem.stores[busiest].level * 0.9);
    let s = solver.solve().unwrap();
    assert_eq!(solver.stats().lp_solves, 0);
    assert_eq!(solver.stats().blocks_solved, 0);
    assert_eq!(solver.stats().parts_routed, 1);
    let changed = solver.problem().clone();
    assert_same(&changed, &s, &nova_solver::solve(&changed).unwrap(), "after a small level change");
    assert!(s.discharge[busiest] < first.discharge[busiest]);
}

/// When everything can run at demand no LP is solved, and the answer is the
/// one the LP path gives.
#[test]
fn everything_at_demand_needs_no_lp() {
    let problem = gen::staged_rocket(50, 2);
    let mut solver = Solver::with_options(&problem, STRICT);
    let s = solver.solve().unwrap();
    assert_eq!(solver.stats().lp_solves, 0);
    assert_eq!(solver.stats().blocks_at_demand, solver.stats().blocks_solved);
    for (i, p) in problem.processes.iter().enumerate() {
        assert_eq!(s.activity[i], p.demand);
    }
    let mut lp = Solver::with_options(&problem, NO_SHORTCUT);
    let t = lp.solve().unwrap();
    assert!(lp.stats().lp_solves > 0);
    assert_same(&problem, &s, &t, "shortcut against LP path");
}

/// The reduced LP really is reduced: a thousand-part station needs a few
/// dozen columns, not thousands.
#[test]
fn station_lp_is_small() {
    let problem = gen::station(1000, 0.0, 12);
    let mut solver = Solver::with_options(&problem, NO_SHORTCUT);
    solver.solve().unwrap();
    let (columns, rows) = solver.largest_lp();
    assert!(columns <= 60 && rows <= 60, "{columns} columns, {rows} rows");
    assert!(nova_solver::Oracle::new(&problem).size().columns > 1000);
}

/// Spec §6.6: a failed solve is reported. With falling back enabled the
/// oracle answers and the fallback is counted; with it disabled the error is
/// returned. Either way the next solve starts clean.
#[test]
fn failure_is_reported_and_counted() {
    let problem = gen::station(100, 0.5, 21);
    let expected = nova_solver::solve(&problem).unwrap();

    let mut solver = Solver::new(&problem);
    solver.fail_next_solve();
    let s = solver.solve().expect("the oracle answers");
    assert_eq!(s, expected, "a fallback returns the oracle's solution");
    assert!(solver.stats().fallback.is_some());
    assert_eq!(solver.totals().fallbacks, 1);
    let s = solver.solve().unwrap();
    assert!(solver.stats().fallback.is_none());
    assert_eq!(solver.totals().fallbacks, 1);
    assert_same(&problem, &s, &expected, "solve after a fallback");

    let mut solver = Solver::with_options(&problem, STRICT);
    solver.solve().unwrap();
    solver.set_demand(ProcessId(0), 0.5);
    solver.fail_next_solve();
    assert!(matches!(solver.solve(), Err(fast::Error::Fast(_))));
    // No stale answer: the next solve recomputes everything.
    let s = solver.solve().unwrap();
    assert_eq!(solver.stats().blocks_solved, solver.blocks());
    let changed = solver.problem().clone();
    assert_same(&changed, &s, &nova_solver::solve(&changed).unwrap(), "solve after a failure");
}

/// Demands that move a resource's flow scale a long way make the solver
/// rebuild rather than run on stale scaling.
#[test]
fn a_large_demand_change_rebuilds() {
    let mut b = Builder::new();
    let ec = b.resource("EC");
    let bus = b.node(ec);
    b.store(bus, Store::new(500.0, 1000.0).max_discharge(10.0));
    let small = b.process(Process::load(0).input(bus, 1.0).demand(1e-3));
    let other = b.process(Process::load(0).input(bus, 2.0).demand(1e-3));
    let problem = b.build();
    let mut solver = Solver::with_options(&problem, STRICT);
    solver.solve().unwrap();
    solver.set_demand(small, 1e3);
    solver.set_demand(other, 2e3);
    let s = solver.solve().unwrap();
    assert_eq!(solver.totals().rebuilds, 1);
    let changed = solver.problem().clone();
    assert_same(&changed, &s, &nova_solver::solve(&changed).unwrap(), "after rebuilding");
    // 10 units a second shared in proportion to demand: 1000 + 4000 wanted.
    common::close(s.activity[small.0], 2.0);
    common::close(s.activity[other.0], 4.0);
}

/// Issue #139: toggling a demand or emptying a store in a multi-stage block
/// shifts the number of fill rounds / witness LPs. Replaying cached bases by
/// logical LP identity instead of a flat call counter must keep warm re-solves
/// from spiking simplex iterations above a cold solve.
#[test]
fn warm_resolve_does_not_desync_bases_when_lp_count_shifts() {
    for (label, problem, empty_store) in [
        ("comms(100,35) demand*", gen::comms_network(100, 35), false),
        ("comms(100,27) empty", gen::comms_network(100, 27), true),
        ("comms(200,36) demand*", gen::comms_network(200, 36), false),
    ] {
        let mut solver = Solver::with_options(&problem, STRICT);
        let t0 = std::time::Instant::now();
        let ref_sol = solver.solve().expect("cold solve");
        let cold_ms = t0.elapsed().as_secs_f64() * 1e3;
        let cold_iters = solver.stats().simplex_iterations;
        let cold_lps = solver.stats().lp_solves;

        let mut worst_iters = 0i64;
        let mut worst_ms = 0.0f64;
        let mut lp_counts = Vec::new();
        if empty_store {
            let busiest = (0..problem.stores.len())
                .max_by(|&a, &b| ref_sol.discharge[a].partial_cmp(&ref_sol.discharge[b]).unwrap())
                .unwrap();
            let level = problem.stores[busiest].level;
            for i in 0..4 {
                let value = if i % 2 == 0 { 0.0 } else { level };
                solver.set_level(StoreId(busiest), value);
                let t = std::time::Instant::now();
                let s = solver.solve().expect("warm solve");
                let ms = t.elapsed().as_secs_f64() * 1e3;
                worst_iters = worst_iters.max(solver.stats().simplex_iterations);
                worst_ms = worst_ms.max(ms);
                lp_counts.push((solver.stats().lp_solves, solver.stats().simplex_iterations, ms));
                let changed = solver.problem().clone();
                assert_same(&changed, &s, &fast_strict(&changed), label);
            }
        } else {
            let largest = (0..solver.blocks()).max_by_key(|&b| solver.block_len(b));
            let p = (0..problem.processes.len())
                .find(|&p| {
                    let q = &problem.processes[p];
                    q.demand > 0.0 && !q.inputs.is_empty() && solver.block_of(ProcessId(p)) == largest
                })
                .unwrap();
            let d = problem.processes[p].demand;
            for i in 0..4 {
                let value = if i % 2 == 0 { 0.0 } else { d };
                solver.set_demand(ProcessId(p), value);
                let t = std::time::Instant::now();
                let s = solver.solve().expect("warm solve");
                let ms = t.elapsed().as_secs_f64() * 1e3;
                worst_iters = worst_iters.max(solver.stats().simplex_iterations);
                worst_ms = worst_ms.max(ms);
                lp_counts.push((solver.stats().lp_solves, solver.stats().simplex_iterations, ms));
                let changed = solver.problem().clone();
                assert_same(&changed, &s, &fast_strict(&changed), label);
            }
        }
        eprintln!(
            "{label}: cold={cold_lps} LPs, {cold_iters} iters ({cold_ms:.2} ms); warm steps={lp_counts:?}"
        );
        assert!(
            worst_iters <= cold_iters,
            "{label}: warm simplex iterations ({worst_iters}) exceeded cold ({cold_iters}); steps={lp_counts:?}"
        );
        let _ = worst_ms;
    }
}
