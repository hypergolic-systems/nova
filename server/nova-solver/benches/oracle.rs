//! Oracle timings. Run with `cargo bench -p nova-solver`.
//!
//! Not a statistical harness: each case is solved a fixed number of times and
//! the median is printed, with problem and LP sizes and where the time goes.
//! Pass a substring to run matching cases only:
//! `cargo bench -p nova-solver -- station`.

use std::time::{Duration, Instant};

use nova_solver::{gen, Oracle, Problem, ProcessId, SolveStats, StoreId};

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn ms(d: Duration) -> String {
    format!("{:8.3} ms", d.as_secs_f64() * 1e3)
}

fn median_stats(runs: &[SolveStats]) -> SolveStats {
    let pick = |f: &dyn Fn(&SolveStats) -> Duration| median(runs.iter().map(f).collect());
    let mut s = runs[runs.len() - 1].clone();
    s.time_loads = pick(&|r| r.time_loads);
    s.time_producers = pick(&|r| r.time_producers);
    s.time_circulation = pick(&|r| r.time_circulation);
    s.time_rank = pick(&|r| r.time_rank);
    s.time_split = pick(&|r| r.time_split);
    s.time_total = pick(&|r| r.time_total);
    s
}

fn warm_line(label: &str, times: Vec<Duration>, stats: &[SolveStats]) {
    let s = median_stats(stats);
    println!(
        "   {label:<22}{}  ({} LPs, {} simplex iterations, {} split LPs, {} cold retries; main {}, split {})",
        ms(median(times)),
        s.lp_solves,
        s.simplex_iterations,
        s.split_lps,
        stats.iter().map(|r| r.cold_retries).sum::<usize>(),
        ms(s.time_total.saturating_sub(s.time_split)).trim(),
        ms(s.time_split).trim()
    );
}

fn case(name: &str, problem: &Problem, reps: usize) {
    let active = problem.processes.iter().filter(|p| p.demand > 0.0).count();
    println!("\n== {name}");
    println!(
        "   problem: {} resources, {} nodes, {} edges, {} stores, {} processes ({} active), {} limits",
        problem.resources.len(),
        problem.nodes.len(),
        problem.edges.len(),
        problem.stores.len(),
        problem.processes.len(),
        active,
        problem.limits.len()
    );

    // Cold: build the LP and solve it.
    let mut build = Vec::new();
    let mut cold = Vec::new();
    let mut cold_stats = Vec::new();
    let mut last = None;
    for _ in 0..reps {
        let t = Instant::now();
        let mut oracle = Oracle::new(problem);
        build.push(t.elapsed());
        let solution = oracle.solve().expect("solves");
        cold.push(t.elapsed());
        cold_stats.push(oracle.stats().clone());
        last = Some((oracle, solution));
    }
    let (mut oracle, solution) = last.unwrap();
    let size = oracle.size();
    let short = problem
        .processes
        .iter()
        .zip(&solution.activity)
        .filter(|(p, a)| p.demand > 0.0 && **a < p.demand * (1.0 - 1e-6))
        .count();
    let stats = median_stats(&cold_stats);
    println!(
        "   LP: {} columns, {} rows, {} non-zeros; {} of {} active processes end below demand",
        size.columns, size.rows, size.nonzeros, short, active
    );
    println!(
        "   cold                  {}  (build {}, solve {})",
        ms(median(cold)),
        ms(median(build)).trim(),
        ms(stats.time_total).trim()
    );
    println!(
        "         {} LPs ({} fill rounds, {} blocked-set, 1 circulation, {} rank), {} simplex iterations; split: {} resources, {} LPs ({} rounds), {} simplex iterations",
        stats.lp_solves,
        stats.fill_rounds,
        stats.blocked_lps,
        stats.rank_lps,
        stats.simplex_iterations,
        stats.split_resources,
        stats.split_lps,
        stats.split_rounds,
        stats.split_simplex_iterations
    );
    println!(
        "         time: loads (R1,R2) {} | producers (R3) {} | circulation (R4) {} | rank (R5.1) {} | split (R5.2-3) {}",
        ms(stats.time_loads).trim(),
        ms(stats.time_producers).trim(),
        ms(stats.time_circulation).trim(),
        ms(stats.time_rank).trim(),
        ms(stats.time_split).trim()
    );

    // Warm: same Oracle, nothing changed.
    let mut times = Vec::new();
    let mut st = Vec::new();
    for _ in 0..reps {
        let t = Instant::now();
        oracle.solve().expect("solves");
        times.push(t.elapsed());
        st.push(oracle.stats().clone());
    }
    warm_line("warm, no change", times, &st);

    let noop = median((0..reps).map(|_| oracle.time_unchanged_lp()).collect());
    println!("   one LP call, nothing to do {}", ms(noop));

    // Warm: one demand toggled each time (an active load switched off and on).
    if let Some(p) = problem.processes.iter().position(|p| p.demand > 0.0 && !p.inputs.is_empty()) {
        let d = problem.processes[p].demand;
        let mut times = Vec::new();
        let mut st = Vec::new();
        for i in 0..reps.max(2) {
            oracle.set_demand(ProcessId(p), if i % 2 == 0 { 0.0 } else { d });
            let t = Instant::now();
            oracle.solve().expect("solves");
            times.push(t.elapsed());
            st.push(oracle.stats().clone());
        }
        oracle.set_demand(ProcessId(p), d);
        warm_line("warm, one demand", times, &st);
    }

    // Warm: one store emptied and restored each time (the busiest one).
    let busiest = (0..problem.stores.len())
        .max_by(|&a, &b| solution.discharge[a].partial_cmp(&solution.discharge[b]).unwrap());
    if let Some(sidx) = busiest {
        let level = problem.stores[sidx].level;
        let mut times = Vec::new();
        let mut st = Vec::new();
        for i in 0..reps.max(2) {
            oracle.set_level(StoreId(sidx), if i % 2 == 0 { 0.0 } else { level });
            let t = Instant::now();
            oracle.solve().expect("solves");
            times.push(t.elapsed());
            st.push(oracle.stats().clone());
        }
        warm_line("warm, one store", times, &st);
    }
}

fn main() {
    let filter: Option<String> = std::env::args().skip(1).find(|a| !a.starts_with('-'));
    let run = |name: &str| filter.as_ref().is_none_or(|f| name.contains(f.as_str()));

    type Make = Box<dyn Fn() -> Problem>;
    let cases: Vec<(&str, Make, usize)> = vec![
        ("rocket, 50 parts", Box::new(|| gen::staged_rocket(50, 2)), 201),
        ("rocket, 300 parts", Box::new(|| gen::staged_rocket(300, 5)), 101),
        ("station, 300 parts, full sun", Box::new(|| gen::station(300, 1.0, 23)), 101),
        ("station, 300 parts, eclipse", Box::new(|| gen::station(300, 0.0, 22)), 101),
        ("station, 1000 parts, full sun", Box::new(|| gen::station(1000, 1.0, 11)), 51),
        ("station, 1000 parts, 15% sun", Box::new(|| gen::station(1000, 0.15, 13)), 51),
        ("station, 1000 parts, eclipse", Box::new(|| gen::station(1000, 0.0, 12)), 51),
        ("comms, 12 vessels", Box::new(|| gen::comms_network(12, 33)), 101),
        ("comms, 100 vessels", Box::new(|| gen::comms_network(100, 35)), 21),
        ("scaling: station, 250 parts, eclipse", Box::new(|| gen::station(250, 0.0, 12)), 51),
        ("scaling: station, 500 parts, eclipse", Box::new(|| gen::station(500, 0.0, 12)), 51),
        ("scaling: station, 2000 parts, eclipse", Box::new(|| gen::station(2000, 0.0, 12)), 21),
        ("scaling: station, 4000 parts, eclipse", Box::new(|| gen::station(4000, 0.0, 12)), 11),
    ];
    for (name, make, reps) in &cases {
        if run(name) {
            case(name, &make(), *reps);
        }
    }
}
