//! Compare the fast solver with the oracle over a range of generated
//! problems:
//!
//! ```text
//! cargo run --release -p nova-solver --example fastcmp -- <first seed> <count> [random|network|consumers]
//! ```
//!
//! With a count of 1 the problem, both solutions and the fast solver's
//! statistics are printed. `CHECK=1` also runs the static invariant checkers
//! on the fast solution; `NOSHORT=1` disables the everything-at-demand
//! shortcut so that the LP path is exercised.

use nova_solver::{compare, fast, gen, verify};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let first: u64 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let count: u64 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(1000);
    let kind = args.get(3).map(|s| s.as_str()).unwrap_or("random");
    let check = std::env::var_os("CHECK").is_some();
    let options = fast::Options {
        demand_shortcut: std::env::var_os("NOSHORT").is_none(),
        fallback: true,
    };
    let (mut bad, mut fallbacks, mut retries, mut worst) = (0, 0, 0, 0.0f64);
    for seed in first..first + count {
        let problem = match kind {
            "random" => gen::random_problem(seed),
            "consumers" => gen::random_consumers(seed),
            "network" => gen::random_network(seed),
            other => panic!("unknown generator {other}"),
        };
        let mut solver = fast::Solver::with_options(&problem, options);
        let f = match solver.solve() {
            Ok(f) => f,
            Err(e) => {
                println!("seed {seed}: {e}");
                bad += 1;
                continue;
            }
        };
        if let Some(reason) = &solver.stats().fallback {
            println!("seed {seed}: fell back to the oracle: {reason}");
            fallbacks += 1;
        }
        retries += solver.totals().cold_retries;
        let o = nova_solver::solve(&problem).expect("oracle solves");
        worst = worst.max(compare::worst(&problem, &f, &o));
        let mut d = compare::differences(&problem, &f, &o, compare::TOL);
        if check {
            d.extend(verify::check_static(&problem, &f).iter().map(|v| format!("VIOLATION {v}")));
        }
        if !d.is_empty() {
            bad += 1;
            println!("seed {seed}: {}", d.join("; "));
        }
        if count == 1 {
            print!("{problem}");
            println!("fast   {f:?}\noracle {o:?}\nstats  {:?}", solver.stats());
        }
    }
    println!(
        "{count} seeds from {first} ({kind}): {bad} differ, {fallbacks} fallbacks, {retries} cautious LP retries, largest difference {worst:.1e}"
    );
}
