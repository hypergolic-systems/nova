//! Print one random problem, the oracle's solution and any invariant
//! violations: `cargo run -p nova-solver --example seed -- 5023`.
//!
//! Set `NOVA_ORACLE_TRACE=1` to see each progressive-filling round.

use nova_solver::{gen, solve, verify};

fn main() {
    let seed: u64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .expect("usage: seed <number>");
    let problem = gen::random_problem(seed);
    print!("{problem}");
    match solve(&problem) {
        Ok(solution) => {
            println!("activity  {:?}", solution.activity);
            println!("discharge {:?}", solution.discharge);
            println!("charge    {:?}", solution.charge);
            let violations =
                verify::check_all(&problem, &solution, &mut |q| solve(q).ok(), 0xA11CE);
            for v in &violations {
                println!("VIOLATION {v}");
            }
            println!("{} violation(s)", violations.len());
        }
        Err(e) => println!("solve failed: {e}"),
    }
}
