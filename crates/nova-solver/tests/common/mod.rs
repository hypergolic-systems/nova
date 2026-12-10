//! Shared helpers for the integration tests.
#![allow(dead_code)]

use nova_solver::verify::{self, Violation};
use std::sync::atomic::{AtomicUsize, Ordering};

use nova_solver::compare;
use nova_solver::fast::{Options, Solver};
use nova_solver::{Problem, Solution};

/// Solve with the oracle and require every invariant of spec §8 (1 to 11)
/// and the R5 checks to hold. Then solve with the fast solver and require
/// the same of it, that it did not fall back to the oracle, and that the two
/// solutions agree ([`nova_solver::compare`]). Returns the oracle's solution.
pub fn solve_checked(problem: &Problem) -> Solution {
    let solution = nova_solver::solve(problem).expect("oracle solves");
    let violations =
        verify::check_all(problem, &solution, &mut |p| nova_solver::solve(p).ok(), 0xA11CE);
    assert_clean(&violations, problem, &solution);
    fast_checked(problem, &solution);
    solution
}

/// Solve with the fast solver (no fallback allowed), require every invariant
/// of spec §8 (1 to 11) and the R5 checks, and require agreement with
/// `reference`. Returns the fast solution and its largest difference from
/// the reference.
pub fn fast_checked(problem: &Problem, reference: &Solution) -> (Solution, f64) {
    let solution = fast_strict(problem);
    let violations = verify::check_all(problem, &solution, &mut |p| Some(fast_strict(p)), 0xA11CE);
    assert_clean(&violations, problem, &solution);
    assert_same(problem, &solution, reference, "fast solver against oracle");
    (solution.clone(), compare::worst(problem, &solution, reference))
}

/// The fast solver with falling back to the oracle disabled, so that a
/// failure of the fast path is a test failure.
pub fn fast_strict(problem: &Problem) -> Solution {
    let options = Options { fallback: false, ..Options::default() };
    let mut solver = Solver::with_options(problem, options);
    let result = solver.solve();
    note_retries(&solver);
    match result {
        Ok(s) => s,
        Err(e) => panic!("{e}\nproblem:\n{problem}"),
    }
}

/// LP sequences, over every fast solve in this test binary, that failed in
/// HiGHS and were redone on a cautiously rebuilt LP (see `fast::lp`).
pub static CAUTIOUS_RETRIES: AtomicUsize = AtomicUsize::new(0);

/// Add a finished solver's retries to [`CAUTIOUS_RETRIES`].
pub fn note_retries(solver: &Solver) {
    CAUTIOUS_RETRIES.fetch_add(solver.totals().cold_retries, Ordering::Relaxed);
}

pub fn cautious_retries() -> usize {
    CAUTIOUS_RETRIES.load(Ordering::Relaxed)
}

#[track_caller]
pub fn assert_same(problem: &Problem, actual: &Solution, expected: &Solution, what: &str) {
    let d = compare::differences(problem, actual, expected, compare::TOL);
    if !d.is_empty() {
        panic!(
            "{what}: {} difference(s):\n  {}\nproblem:\n{problem}actual: {actual:?}\nexpected: {expected:?}",
            d.len(),
            d.join("\n  ")
        );
    }
}

pub fn assert_clean(violations: &[Violation], problem: &Problem, solution: &Solution) {
    if !violations.is_empty() {
        let list: Vec<String> = violations.iter().map(|v| format!("  {v}")).collect();
        panic!(
            "{} invariant violation(s):\n{}\nproblem:\n{problem}solution: {solution:?}",
            violations.len(),
            list.join("\n")
        );
    }
}

#[track_caller]
pub fn close(actual: f64, expected: f64) {
    let tol = 2e-6 * expected.abs().max(1.0);
    assert!((actual - expected).abs() <= tol, "expected {expected}, got {actual}");
}

pub mod stepper;

/// Simulation options for tests: the fast solver may not fall back to the
/// oracle, and a runaway event count is an error.
pub fn strict_sim() -> nova_solver::sim::Options {
    nova_solver::sim::Options {
        max_events: Some(2_000_000),
        solver: Options { fallback: false, ..Options::default() },
        ..nova_solver::sim::Options::default()
    }
}
