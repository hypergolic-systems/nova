//! The time layer (`nova_solver::sim`). Run with
//! `cargo bench -p nova-solver --bench sim`; pass `quick` to shorten the
//! year-long cases to 400 orbits.
//!
//! - **events**: event-by-event simulation of the station and rocket
//!   shapes; events per second of wall time and the cost of one event split
//!   into finding the next event (`forecast`), applying it and updating
//!   segments (`update`), and solving (`solve`).
//! - **year**: 5,800 low-orbit day/night cycles (one year) with and without
//!   cycle skipping, and the largest difference between the two end states.

use std::time::Instant;

use nova_solver::sim::{Action, Options, Sim, Stats};
use nova_solver::{gen, Problem, ProcessId, StoreId};

const PERIOD: f64 = 5553.6;

/// Bind every solar array to a sun that sets at 0.3 P and rises at 0.68 P.
fn orbiting(problem: &Problem, options: Options) -> Sim {
    let mut sim = Sim::with_options(problem, 0.0, options).expect("solves");
    let sun = sim.add_condition(1.0);
    for (p, process) in problem.processes.iter().enumerate() {
        if process.name.starts_with("solar") {
            sim.bind(ProcessId(p), sun).expect("binds");
        }
    }
    sim.schedule_periodic(0.3 * PERIOD, PERIOD, Action::SetCondition(sun, 0.0)).unwrap();
    sim.schedule_periodic(0.68 * PERIOD, PERIOD, Action::SetCondition(sun, 1.0)).unwrap();
    sim
}

fn profile() -> Options {
    Options { profile: true, ..Options::default() }
}

fn split(name: &str, stats: &Stats, wall: f64, fallbacks: usize) {
    let n = stats.events.max(1) as f64;
    let us = |d: std::time::Duration| d.as_secs_f64() * 1e6 / n;
    println!(
        "| {name} | {} | {} | {:.0} | {:.1} | {:.1} | {:.1} | {:.1} | {fallbacks} |",
        stats.events,
        stats.solves,
        stats.events as f64 / wall,
        wall * 1e6 / n,
        us(stats.time_forecast),
        us(stats.time_update),
        us(stats.time_solve),
    );
}

fn events() {
    println!("\n## Events per second (event-by-event, profiling on)\n");
    println!("| case | events | solves | events/s | µs/event | forecast | update | solve | fallbacks |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for parts in [100, 1000, 4000] {
        let problem = gen::station(parts, 1.0, 1);
        let mut sim = orbiting(&problem, profile());
        let before = sim.stats().clone();
        let t = Instant::now();
        sim.advance_to(40.0 * PERIOD).expect("advances");
        let wall = t.elapsed().as_secs_f64();
        let mut stats = sim.stats().clone();
        stats.events -= before.events;
        stats.solves -= before.solves;
        stats.time_forecast -= before.time_forecast;
        stats.time_update -= before.time_update;
        stats.time_solve -= before.time_solve;
        split(&format!("station, {parts} parts, 40 orbits"), &stats, wall, sim.solver_totals().fallbacks);
    }
    for parts in [50, 300] {
        // A burn to depletion, over 40 different rockets.
        let mut total = Stats::default();
        let (mut wall, mut fallbacks) = (0.0, 0);
        for seed in 0..40 {
            let problem = gen::staged_rocket(parts, seed);
            let mut sim = Sim::with_options(&problem, 0.0, profile()).expect("solves");
            let before = sim.stats().clone();
            let t = Instant::now();
            sim.advance_to(1e7).expect("advances");
            wall += t.elapsed().as_secs_f64();
            let s = sim.stats();
            total.events += s.events - before.events;
            total.solves += s.solves - before.solves;
            total.time_forecast += s.time_forecast - before.time_forecast;
            total.time_update += s.time_update - before.time_update;
            total.time_solve += s.time_solve - before.time_solve;
            fallbacks += sim.solver_totals().fallbacks;
        }
        split(&format!("rocket, {parts} parts, burn to depletion ×40"), &total, wall, fallbacks);
    }
}

fn year(orbits: f64) {
    println!("\n## {orbits} orbits of day and night, with and without cycle skipping\n");
    println!("| case | mode | wall | events | periods recorded | periods skipped | skips | max level difference (of capacity) |");
    println!("|---|---|---|---|---|---|---|---|");
    let end = orbits * PERIOD;
    // In the station as generated, fuel cells burn hydrogen at night and
    // electrolysers make it by day, in tanks at unequal fill fractions: the
    // change per orbit is not constant and the detector (rightly) declines.
    // With the fuel cells switched off the batteries alone carry the night.
    let mut no_cells = gen::station(1000, 1.0, 1);
    for p in no_cells.processes.iter_mut().filter(|p| p.name.starts_with("fuel cell")) {
        p.demand = 0.0;
    }
    for (name, problem) in [
        ("station, 100 parts", gen::station(100, 1.0, 1)),
        ("station, 1000 parts, fuel cells off", no_cells),
        ("station, 1000 parts", gen::station(1000, 1.0, 1)),
    ] {
        let mut plain = orbiting(&problem, Options::default());
        let t = Instant::now();
        plain.advance_to(end).expect("advances");
        let wall_plain = t.elapsed().as_secs_f64();
        let mut skipping = orbiting(&problem, Options { cycle_skipping: true, ..Options::default() });
        let t = Instant::now();
        skipping.advance_to(end).expect("advances");
        let wall_skip = t.elapsed().as_secs_f64();
        let mut worst = 0.0f64;
        let mut cycling = 0;
        for (s, store) in problem.stores.iter().enumerate() {
            let gap = (plain.level(StoreId(s)) - skipping.level(StoreId(s))).abs() / store.capacity;
            worst = worst.max(gap);
            cycling += usize::from(plain.rate(StoreId(s)) != 0.0);
        }
        let (a, b) = (plain.stats(), skipping.stats());
        println!("| {name} | event by event | {wall_plain:.3} s | {} | | | | |", a.events);
        println!(
            "| {name} | cycle skipping | {wall_skip:.4} s | {} | {} | {} | {} | {worst:.2e} |",
            b.events, b.recorded_periods, b.skipped_periods, b.skips
        );
        println!("| | ({cycling} of {} stores moving at the end; fallbacks {} / {}) | | | | | | |",
            problem.stores.len(), plain.solver_totals().fallbacks, skipping.solver_totals().fallbacks);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    let quick = args.iter().any(|a| a == "quick");
    let only = |name: &str| args.iter().all(|a| a == "quick") || args.iter().any(|a| a == name);
    if only("events") {
        events();
    }
    if only("year") {
        year(if quick { 400.0 } else { 5800.0 });
    }
}
