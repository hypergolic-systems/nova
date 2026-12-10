//! Shared helpers for the integration tests.
#![allow(dead_code)]

use nova_solver::verify::{self, Violation};
use nova_solver::{Problem, Solution};

/// Solve with the oracle and require every invariant of spec §8 (1 to 11)
/// and the R5 checks to hold.
pub fn solve_checked(problem: &Problem) -> Solution {
    let solution = nova_solver::solve(problem).expect("oracle solves");
    let violations =
        verify::check_all(problem, &solution, &mut |p| nova_solver::solve(p).ok(), 0xA11CE);
    assert_clean(&violations, problem, &solution);
    solution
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
