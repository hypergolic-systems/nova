//! The fast solver beside the oracle, on the cases of `benches/oracle.rs`.
//! Run with `cargo bench -p nova-solver --bench fast` (or all benches with
//! `cargo bench -p nova-solver`). Pass a substring to run matching cases.
//!
//! Each figure is the median of a fixed number of runs. Columns:
//!
//! - `cold`: build the solver and solve;
//! - `cold, LP`: the same with the everything-at-demand shortcut disabled,
//!   so the LP path is timed even where the shortcut would answer;
//! - `demand`: re-solve after one active load is switched off or back on
//!   (the same process as in `benches/oracle.rs`: the first active one with
//!   an input);
//! - `demand*`: the same for the first such process in the largest block,
//!   which is the expensive place for a change to land;
//! - `empty`: re-solve after the busiest store is emptied or restored;
//! - `level`: re-solve after the level of the busiest store that is not full
//!   moves by 0.1% (neither emptied nor filled).
//!
//! `fallbacks` counts solves answered by the oracle because the fast path
//! failed; `max diff` is the largest disagreement with the oracle over every
//! solve of the case, in satisfaction for processes and in flow relative to
//! the resource's scale for stores.

use std::time::{Duration, Instant};

use nova_solver::fast::{Options, Solver};
use nova_solver::{gen, Oracle, Problem, ProcessId, Solution, StoreId};

fn median(mut v: Vec<Duration>) -> f64 {
    v.sort();
    v[v.len() / 2].as_secs_f64() * 1e3
}

fn max_diff(problem: &Problem, a: &Solution, b: &Solution) -> f64 {
    let mut worst = 0.0f64;
    for (i, p) in problem.processes.iter().enumerate() {
        if p.demand > 0.0 {
            worst = worst.max((a.activity[i] - b.activity[i]).abs() / p.demand);
        }
    }
    let scale = problem.flow_scales();
    for i in 0..problem.stores.len() {
        let sc = scale[problem.resource_of_store(StoreId(i)).0];
        worst = worst.max((a.discharge[i] - b.discharge[i]).abs() / sc);
        worst = worst.max((a.charge[i] - b.charge[i]).abs() / sc);
    }
    worst
}

struct Row {
    name: String,
    oracle: [f64; 4],
    fast: [f64; 6],
    fallbacks: usize,
    solves: usize,
    diff: f64,
    note: String,
}

fn case(name: &str, problem: &Problem, reps: usize) -> Row {
    let mut diff = 0.0f64;
    let (mut fallbacks, mut solves) = (0usize, 0usize);

    // Cold.
    let mut o_cold = Vec::new();
    let mut oracle = None;
    for _ in 0..reps {
        let t = Instant::now();
        let mut o = Oracle::new(problem);
        let s = o.solve().expect("oracle solves");
        o_cold.push(t.elapsed());
        oracle = Some((o, s));
    }
    let (mut oracle, reference) = oracle.unwrap();

    let mut f_cold = Vec::new();
    let mut fast = None;
    for _ in 0..reps {
        let t = Instant::now();
        let mut f = Solver::new(problem);
        let s = f.solve().expect("fast solves");
        f_cold.push(t.elapsed());
        fallbacks += f.totals().fallbacks;
        solves += 1;
        fast = Some((f, s));
    }
    let (mut fast, first) = fast.unwrap();
    diff = diff.max(max_diff(problem, &first, &reference));
    let cold_stats = fast.stats().clone();

    let mut f_cold_lp = Vec::new();
    let mut lp_stats = None;
    let mut lp_size = (0, 0);
    for _ in 0..reps {
        let t = Instant::now();
        let mut f =
            Solver::with_options(problem, Options { demand_shortcut: false, fallback: true });
        let s = f.solve().expect("fast solves");
        f_cold_lp.push(t.elapsed());
        fallbacks += f.totals().fallbacks;
        solves += 1;
        diff = diff.max(max_diff(problem, &s, &reference));
        lp_size = f.largest_lp();
        lp_stats = Some(f.stats().clone());
    }
    let lp_stats = lp_stats.unwrap();

    // One demand toggled each time (an active load switched off and on).
    let before = fast.totals().fallbacks;
    let (mut o_demand, mut f_demand) = (Vec::new(), Vec::new());
    let mut demand_lps = 0;
    if let Some(p) = problem.processes.iter().position(|p| p.demand > 0.0 && !p.inputs.is_empty()) {
        let d = problem.processes[p].demand;
        for i in 0..reps.max(2) {
            let value = if i % 2 == 0 { 0.0 } else { d };
            oracle.set_demand(ProcessId(p), value);
            let t = Instant::now();
            let o = oracle.solve().expect("oracle solves");
            o_demand.push(t.elapsed());
            fast.set_demand(ProcessId(p), value);
            let t = Instant::now();
            let f = fast.solve().expect("fast solves");
            f_demand.push(t.elapsed());
            demand_lps = demand_lps.max(fast.stats().lp_solves);
            diff = diff.max(max_diff(fast.problem(), &f, &o));
            solves += 1;
        }
    }

    // The same in the largest block, if the process above is not in it.
    let mut f_demand_big = Vec::new();
    let mut o_demand_big = Vec::new();
    let largest = (0..fast.blocks()).max_by_key(|&b| fast.block_len(b));
    let in_largest = |fast: &Solver, p: usize| fast.block_of(ProcessId(p)) == largest;
    if let Some(p) = (0..problem.processes.len()).find(|&p| {
        let q = &problem.processes[p];
        q.demand > 0.0 && !q.inputs.is_empty() && in_largest(&fast, p)
    }) {
        let d = problem.processes[p].demand;
        for i in 0..reps.max(2) {
            let value = if i % 2 == 0 { 0.0 } else { d };
            oracle.set_demand(ProcessId(p), value);
            let t = Instant::now();
            let o = oracle.solve().expect("oracle solves");
            o_demand_big.push(t.elapsed());
            fast.set_demand(ProcessId(p), value);
            let t = Instant::now();
            let f = fast.solve().expect("fast solves");
            f_demand_big.push(t.elapsed());
            demand_lps = demand_lps.max(fast.stats().lp_solves);
            diff = diff.max(max_diff(fast.problem(), &f, &o));
            solves += 1;
        }
    }

    // The busiest store emptied and restored.
    let (mut o_empty, mut f_empty, mut f_level) = (Vec::new(), Vec::new(), Vec::new());
    let busiest = (0..problem.stores.len())
        .max_by(|&a, &b| reference.discharge[a].partial_cmp(&reference.discharge[b]).unwrap());
    if let Some(s) = busiest {
        let level = problem.stores[s].level;
        for i in 0..reps.max(2) {
            let value = if i % 2 == 0 { 0.0 } else { level };
            oracle.set_level(StoreId(s), value);
            let t = Instant::now();
            let o = oracle.solve().expect("oracle solves");
            o_empty.push(t.elapsed());
            fast.set_level(StoreId(s), value);
            let t = Instant::now();
            let f = fast.solve().expect("fast solves");
            f_empty.push(t.elapsed());
            diff = diff.max(max_diff(fast.problem(), &f, &o));
            solves += 1;
        }
    }
    // A level change that neither empties nor fills: the busiest store that
    // is not full.
    let busiest = (0..problem.stores.len())
        .filter(|&i| problem.stores[i].level < problem.stores[i].capacity)
        .max_by(|&a, &b| reference.discharge[a].partial_cmp(&reference.discharge[b]).unwrap());
    if let Some(s) = busiest {
        let level = problem.stores[s].level;
        for i in 0..reps.max(2) {
            let value = if i % 2 == 0 { level * 0.999 } else { level };
            fast.set_level(StoreId(s), value);
            let t = Instant::now();
            let f = fast.solve().expect("fast solves");
            f_level.push(t.elapsed());
            solves += 1;
            if i == 0 {
                oracle.set_level(StoreId(s), value);
                let o = oracle.solve().expect("oracle solves");
                diff = diff.max(max_diff(fast.problem(), &f, &o));
            }
        }
    }
    fallbacks += fast.totals().fallbacks - before;

    let or = |v: Vec<Duration>| if v.is_empty() { f64::NAN } else { median(v) };
    Row {
        name: name.to_string(),
        oracle: [median(o_cold), or(o_demand), or(o_demand_big), or(o_empty)],
        fast: [median(f_cold), median(f_cold_lp), or(f_demand), or(f_demand_big), or(f_empty), or(f_level)],
        fallbacks,
        solves,
        diff,
        note: format!(
            "{} blocks ({} at demand without LP); LP path: {} LPs on at most {}x{} (cols x rows), {} max-flows, {} split rounds; re-solve after demand change: up to {} LPs",
            cold_stats.blocks,
            cold_stats.blocks_at_demand,
            lp_stats.lp_solves,
            lp_size.0,
            lp_size.1,
            lp_stats.max_flows,
            lp_stats.split_rounds,
            demand_lps,
        ),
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
    let rows: Vec<Row> = cases
        .iter()
        .filter(|(name, _, _)| run(name))
        .map(|(name, make, reps)| case(name, &make(), *reps))
        .collect();

    println!("\nAll times in milliseconds (median).\n");
    println!(
        "{:<38} | {:>8} {:>8} {:>8} {:>8} | {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} | {:>10} | {:>9}",
        "", "oracle", "oracle", "oracle", "oracle", "fast", "fast", "fast", "fast", "fast", "fast", "fallbacks", "max diff"
    );
    println!(
        "{:<38} | {:>8} {:>8} {:>8} {:>8} | {:>8} {:>8} {:>8} {:>8} {:>8} {:>8} | {:>10} | {:>9}",
        "case", "cold", "demand", "demand*", "empty", "cold", "cold, LP", "demand", "demand*", "empty", "level", "/ solves", "vs oracle"
    );
    for r in &rows {
        println!(
            "{:<38} | {:>8.3} {:>8.3} {:>8.3} {:>8.3} | {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} {:>8.3} | {:>3} / {:<4} | {:>9.1e}",
            r.name,
            r.oracle[0],
            r.oracle[1],
            r.oracle[2],
            r.oracle[3],
            r.fast[0],
            r.fast[1],
            r.fast[2],
            r.fast[3],
            r.fast[4],
            r.fast[5],
            r.fallbacks,
            r.solves,
            r.diff
        );
    }
    println!();
    for r in &rows {
        println!("{}: {}", r.name, r.note);
    }
}
