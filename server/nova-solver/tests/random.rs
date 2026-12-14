//! Randomised problems, seeded and deterministic, each checked against every
//! invariant of spec §8 (1 to 11) and the R5 checks.

mod common;
use common::{assert_clean, solve_checked};
use nova_solver::gen;
use nova_solver::verify;
use nova_solver::{Oracle, ProcessId, Role, StoreId};

/// Seeds checked by default. `NOVA_SOLVER_SEEDS=20000` runs a soak; set
/// `NOVA_SOLVER_FIRST_SEED` to move the window.
fn seeds() -> std::ops::Range<u64> {
    let get = |name: &str, default: u64| {
        std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
    };
    let first = get("NOVA_SOLVER_FIRST_SEED", 0);
    first..first + get("NOVA_SOLVER_SEEDS", 600)
}

/// Every invariant holds on small adversarial problems: empty and full
/// stores, zero demands, one-way and capacitated edges, resources with no
/// store, converters, loops, activity limits, exact ties.
#[test]
fn invariants_hold_on_random_problems() {
    for seed in seeds() {
        let problem = gen::random_problem(seed);
        let result = std::panic::catch_unwind(|| solve_checked(&problem));
        if let Err(e) = result {
            eprintln!("random_problem seed {seed} failed");
            std::panic::resume_unwind(e);
        }
    }
}

/// The generator is a pure function of its seed, and so is the solver:
/// bit-identical results on a second run.
#[test]
fn generation_and_solving_are_reproducible() {
    for seed in 0..40 {
        let a = gen::random_problem(seed);
        let b = gen::random_problem(seed);
        assert_eq!(a, b);
        assert_eq!(nova_solver::solve(&a).unwrap(), nova_solver::solve(&b).unwrap());
    }
}

/// Invariant 5 exactly as the spec words it — "lowering every lower-class
/// demand to zero does not change any higher-class activity" — on the family
/// of problems where it is true: every process a pure consumer drawing on
/// stores, so that no process can supply or relieve another.
#[test]
fn literal_priority_invariant_holds_for_pure_consumers() {
    for seed in 0..200 {
        let problem = gen::random_consumers(seed);
        let full = solve_checked(&problem);
        let mut classes: Vec<i32> = problem
            .processes
            .iter()
            .map(|p| match p.role {
                Role::Load { class } => class,
                Role::Producer { .. } => unreachable!(),
            })
            .collect();
        classes.sort();
        classes.dedup();
        for &cut in &classes {
            let mut reduced = problem.clone();
            for p in reduced.processes.iter_mut() {
                if matches!(p.role, Role::Load { class } if class > cut) {
                    p.demand = 0.0;
                }
            }
            let s = nova_solver::solve(&reduced).unwrap();
            for (i, p) in problem.processes.iter().enumerate() {
                if matches!(p.role, Role::Load { class } if class <= cut) {
                    assert!(
                        (s.activity[i] - full.activity[i]).abs() <= 1e-6 * p.demand.max(1.0),
                        "seed {seed}: {} ran at {} with lower classes present, {} without",
                        p.name,
                        full.activity[i],
                        s.activity[i]
                    );
                }
            }
        }
    }
}

/// Re-solving after a small change through `Oracle::set_demand` and
/// `Oracle::set_level` gives the same answer as solving the changed problem
/// from scratch, and that answer satisfies every invariant.
#[test]
fn resolve_after_a_change_equals_a_fresh_solve() {
    let all = seeds();
    let (mut resolves, mut cold_retries) = (0usize, 0usize);
    for seed in all.start..all.start + (all.end - all.start) / 4 {
        let problem = gen::random_problem(seed);
        let mut rng = gen::Rng::new(seed);
        let mut oracle = Oracle::new(&problem);
        oracle.solve().unwrap();
        for _ in 0..3 {
            if !problem.stores.is_empty() && rng.chance(0.5) {
                let s = rng.range(0, problem.stores.len() - 1);
                let cap = problem.stores[s].capacity;
                oracle.set_level(StoreId(s), rng.pick(&[0.0, cap, cap * 0.5]));
            } else {
                let p = rng.range(0, problem.processes.len() - 1);
                oracle.set_demand(ProcessId(p), rng.pick(&[0.0, 0.25, 1.0, 3.0]));
            }
            let warm = oracle.solve().unwrap();
            cold_retries += oracle.stats().cold_retries;
            resolves += 1;
            let changed = oracle.problem().clone();
            let cold = nova_solver::solve(&changed).unwrap();
            let v = verify::check_static(&changed, &warm);
            assert_clean(&v, &changed, &warm);
            for i in 0..changed.processes.len() {
                let d = changed.processes[i].demand.max(1e-12);
                assert!(
                    (warm.activity[i] - cold.activity[i]).abs() / d < 1e-5,
                    "seed {seed}: process {i} warm {} cold {}",
                    warm.activity[i],
                    cold.activity[i]
                );
            }
            let scale = changed.flow_scales();
            for i in 0..changed.stores.len() {
                let sc = scale[changed.resource_of_store(StoreId(i)).0];
                assert!(
                    (warm.discharge[i] - cold.discharge[i]).abs() / sc < 1e-5
                        && (warm.charge[i] - cold.charge[i]).abs() / sc < 1e-5,
                    "seed {seed}: store {i} warm {}/{} cold {}/{}",
                    warm.discharge[i],
                    warm.charge[i],
                    cold.discharge[i],
                    cold.charge[i]
                );
            }
        }
    }
    eprintln!("{resolves} re-solves, {cold_retries} needed a cold retry");
}
