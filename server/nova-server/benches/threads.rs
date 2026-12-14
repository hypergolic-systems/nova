//! Resource groups on worker threads: what it buys and what it costs
//! (architecture §6, D26). Run with
//! `cargo bench -p nova-server --bench threads`; name sections to run only
//! those (`overhead`, `catchup`, `server`, `frames`), and pass `quick` to
//! leave out the slowest catch-up.
//!
//! - **overhead**: the cost of handing out tasks that do nothing, against
//!   a loop on the calling thread and against starting threads per call.
//! - **catchup**: N independent simulations of generated problems
//!   (`nova_solver::gen`) each advanced through a year of low-orbit day and
//!   night in one span, as the server's background catch-up does, on 1 to
//!   all workers. Includes the station that cycle skipping does worst on.
//! - **server**: the same through `Sims::advance` on a world of fixture
//!   vessels: the server's real path, with the mirror refreshed.
//! - **frames**: frame-sized advances, where there is little or nothing
//!   to hand out.

use std::collections::BTreeSet;
use std::time::Instant;

use nova_server::pool::{cores, Pool};
use nova_server::resources::Sims;
use nova_server::world::{Kinematics, Orbit, Situation, VesselId, World};
use nova_sim::{Ephemeris, OrbitalElements};
use nova_solver::sim::{Action, Options, Sim};
use nova_solver::{gen, Problem, ProcessId, StoreId};

const PERIOD: f64 = 5553.6;
const YEAR_ORBITS: f64 = 5800.0;

fn worker_counts() -> Vec<usize> {
    let all = cores();
    let mut w: Vec<usize> = [1, 2, 4, 8, 16, 32].into_iter().filter(|w| *w < all).collect();
    w.push(all);
    w
}

fn secs(f: impl FnOnce()) -> f64 {
    let t = Instant::now();
    f();
    t.elapsed().as_secs_f64()
}

fn fmt(s: f64) -> String {
    if s >= 1.0 {
        format!("{s:.2} s")
    } else if s >= 1e-3 {
        format!("{:.1} ms", s * 1e3)
    } else {
        format!("{:.1} µs", s * 1e6)
    }
}

// ---- overhead ---------------------------------------------------------------

fn overhead() {
    println!("\n## Handing out tasks that do nothing ({} cores)\n", cores());
    println!("| tasks | loop on the caller | pool, {} workers | std::thread::scope, one thread per task (max {}) |", cores(), cores());
    println!("|---|---|---|---|");
    let pool = Pool::new(0);
    let mut warm = vec![0u64; 64];
    pool.map(&mut warm, |t| *t += 1);
    for n in [2usize, 8, 42, 200, 1000] {
        let reps = 2_000;
        let mut tasks = vec![0u64; n];
        let inline = secs(|| {
            for _ in 0..reps {
                for t in tasks.iter_mut() {
                    *t = std::hint::black_box(*t + 1);
                }
            }
        }) / reps as f64;
        let pooled = secs(|| {
            for _ in 0..reps {
                pool.map(&mut tasks, |t| *t = std::hint::black_box(*t + 1));
            }
        }) / reps as f64;
        let threads = n.min(cores());
        let reps_scope = 200;
        let scoped = secs(|| {
            for _ in 0..reps_scope {
                let per = n.div_ceil(threads);
                std::thread::scope(|s| {
                    for chunk in tasks.chunks_mut(per) {
                        s.spawn(move || {
                            for t in chunk {
                                *t = std::hint::black_box(*t + 1);
                            }
                        });
                    }
                });
            }
        }) / reps_scope as f64;
        println!("| {n} | {} | {} | {} |", fmt(inline), fmt(pooled), fmt(scoped));
    }
}

// ---- catch-up on generated problems ------------------------------------------

/// Bind every solar array to a sun that sets and rises once an orbit. Each
/// simulation gets its own period and phase, as vessels in different orbits
/// have.
fn orbiting(problem: &Problem, i: usize) -> Sim {
    let options = Options { cycle_skipping: true, ..Options::default() };
    let mut sim = Sim::with_options(problem, 0.0, options).expect("solves");
    let sun = sim.add_condition(1.0);
    for (p, process) in problem.processes.iter().enumerate() {
        if process.name.starts_with("solar") {
            sim.bind(ProcessId(p), sun).expect("binds");
        }
    }
    let period = PERIOD * (1.0 + 0.003 * (i % 40) as f64);
    let phase = 0.01 * (i % 25) as f64;
    sim.schedule_periodic((0.30 + phase) * period, period, Action::SetCondition(sun, 0.0)).unwrap();
    sim.schedule_periodic((0.68 + phase) * period, period, Action::SetCondition(sun, 1.0)).unwrap();
    sim
}

fn fingerprint(sims: &[Sim]) -> Vec<u64> {
    sims.iter().flat_map(|s| (0..s.stores()).map(|i| s.level(StoreId(i)).to_bits()).chain([s.time().to_bits(), s.stats().events])).collect()
}

fn catchup_case(name: &str, problems: &[Problem], until: f64, workers: &[usize]) {
    let n = problems.len();
    let mut serial = 0.0;
    let mut expected = Vec::new();
    for &w in workers {
        let pool = Pool::new(w);
        // Threads started before the clock is.
        let mut warm = vec![0u8; 2 * w];
        pool.map(&mut warm, |t| *t += 1);
        let mut sims: Vec<Sim> = problems.iter().enumerate().map(|(i, p)| orbiting(p, i)).collect();
        let mut longest = vec![0.0f64; n];
        let mut tasks: Vec<(&mut Sim, &mut f64)> = sims.iter_mut().zip(longest.iter_mut()).collect();
        let wall = secs(|| {
            pool.map(&mut tasks, |(sim, own)| {
                let t = Instant::now();
                sim.advance_to(until).expect("advances");
                **own = t.elapsed().as_secs_f64();
            });
        });
        drop(tasks);
        let print = fingerprint(&sims);
        if w == 1 {
            serial = wall;
            expected = print;
        } else {
            assert!(print == expected, "{name}: {w} workers gave different levels from one");
        }
        let (events, skipped) = sims.iter().fold((0, 0), |a, s| (a.0 + s.stats().events, a.1 + s.stats().skipped_periods));
        let work: f64 = longest.iter().sum();
        let slowest = longest.iter().cloned().fold(0.0, f64::max);
        println!(
            "| {name} | {n} | {w} | {} | {:.1}x | {} | {} | {events} | {skipped} |",
            fmt(wall),
            serial / wall,
            fmt(work),
            fmt(slowest),
        );
    }
}

fn catchup(quick: bool) {
    println!("\n## Background catch-up: N simulations, one year (5,800 orbits) each in one span\n");
    println!("Speed-up is against one worker (the calling thread). \"Work\" is the sum of the tasks' own times: above the one-worker wall time it shows the tasks slowing each other down. \"Longest\" is the longest single task: the floor for any number of workers.\n");
    println!("| case | N | workers | wall | speed-up | work | longest task | events | periods skipped |");
    println!("|---|---|---|---|---|---|---|---|---|");
    let until = YEAR_ORBITS * PERIOD;
    let all = worker_counts();
    let stations = |parts: usize, n: usize, cells: bool| -> Vec<Problem> {
        (0..n)
            .map(|_| {
                let mut p = gen::station(parts, 1.0, 1);
                if !cells {
                    for process in p.processes.iter_mut().filter(|p| p.name.starts_with("fuel cell")) {
                        process.demand = 0.0;
                    }
                }
                p
            })
            .collect()
    };
    catchup_case("one station, 100 parts", &stations(100, 1, true), until, &[1, cores()]);
    catchup_case("stations, 100 parts", &stations(100, 12, true), until, &all);
    catchup_case("stations, 100 parts", &stations(100, 168, true), until, &all);
    catchup_case("stations, 1,000 parts, fuel cells off", &stations(1000, 84, false), until, &all);
    let rockets: Vec<Problem> = (0..168).map(|i| gen::staged_rocket(300, i as u64)).collect();
    catchup_case("rockets, 300 parts, burn to depletion", &rockets, 1e7, &all);
    // One slow group among many quick ones: the slow one sets the wall time.
    let mut mixed = stations(100, 83, true);
    mixed.insert(40, gen::station(1000, 1.0, 1));
    catchup_case("83 stations of 100 parts and one of 1,000 as generated", &mixed, until, &[1, 8, cores()]);
    if !quick {
        // As generated: fuel cells and electrolysers on tanks at unequal fill
        // fractions, the case cycle skipping does worst on (solver-spec
        // §6.5): periods rarely match the last, and far more events are
        // simulated one by one.
        let slow = [1, 8, cores()];
        catchup_case("stations, 1,000 parts, as generated", &stations(1000, 42, true), until, &slow);
    }
}

// ---- the server's path --------------------------------------------------------

fn bodies() -> Ephemeris {
    Ephemeris::new(nova_sim::fixtures::kerbol_bodies())
}

fn fleet(n: usize, craft: impl Fn(usize) -> &'static str, workers: usize) -> (World, Sims, Vec<VesselId>) {
    let kin = Kinematics {
        body: 1,
        position: [700_000.0, 0.0, 0.0],
        velocity: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        angular_velocity: [0.0; 3],
        situation: Situation::Prelaunch,
    };
    let mut w = World::new("bench");
    let mut ids = Vec::new();
    for i in 0..n {
        let id = w.launch(craft(i), kin).expect("a fixture craft");
        let vessel = w.vessels.get_mut(&id).unwrap();
        let mut elements = OrbitalElements::circular(680_000.0 + 2_000.0 * (i % 150) as f64);
        elements.inclination = 0.04 * (i % 11) as f64;
        elements.lan = 0.3 * (i % 17) as f64;
        elements.mean_anomaly_at_epoch = 0.5 * i as f64;
        vessel.orbit = Some(Orbit { body: 1, elements });
        vessel.dirty = true;
        ids.push(id);
    }
    let mut sims = Sims::with_workers(workers);
    sims.sync(&mut w, &bodies());
    (w, sims, ids)
}

fn server() {
    println!("\n## The server's catch-up: `Sims::advance` over a world of power satellites, one year in one span\n");
    println!("(Four parts each: probe core, solar panel, cryogenic tank, fuel cell. The sunlight schedule is worked out again every five degrees of the Sun's motion, 72 times in the year, on the worker.)\n");
    println!("| vessels | workers | wall | speed-up | events | periods skipped | fan-outs |");
    println!("|---|---|---|---|---|---|---|");
    let year = 9_203_545.0;
    let bodies = bodies();
    for n in [1usize, 2, 12, 100, 1000] {
        let mut serial = 0.0;
        let mut expected = Vec::new();
        let counts = if n == 1 { vec![1, cores()] } else { worker_counts() };
        for w in counts {
            let (mut world, mut sims, _) = fleet(n, |_| "power-sat", w);
            // Threads started before the clock is.
            let mut warm = vec![0u8; 2 * w];
            Pool::new(w).map(&mut warm, |t| *t += 1);
            let (mut warm_world, mut warm_sims, _) = fleet(2.min(n), |_| "power-sat", w);
            warm_sims.advance(&mut warm_world, &bodies, 20_000.0);
            drop((warm_world, warm_sims));
            let wall = secs(|| {
                sims.advance(&mut world, &bodies, year);
            });
            // The first fan-out starts the pool's threads; measured apart
            // below, so advance once more for a wall time without it.
            let save = nova_server::save::encode(&world);
            if w == 1 {
                serial = wall;
                expected = save;
            } else {
                assert!(save == expected, "{n} vessels: {w} workers left a different world from one");
            }
            let (events, skipped, _) = sims.stats();
            println!("| {n} | {w} | {} | {:.1}x | {events} | {skipped} | {} |", fmt(wall), serial / wall, sims.fan_outs());
        }
    }
    let start = secs(|| {
        let pool = Pool::new(0);
        let mut tasks = vec![0u8; 2];
        pool.map(&mut tasks, |t| *t += 1);
    });
    println!("\nStarting the pool's {} threads, once, at the first fan-out (included in the multi-worker rows above): {}.", cores(), fmt(start));
}

fn frames() {
    println!("\n## Frame-sized advances: where there is little to hand out\n");
    println!("| case | workers | frames | wall per frame | fan-outs |");
    println!("|---|---|---|---|---|");
    let bodies = bodies();
    let cases: [(&str, usize, f64, usize); 4] = [
        ("100 satellites, 0.02 s of UT a frame (1x)", 100, 0.02, 20_000),
        ("100 satellites, 1 s of UT a frame (50x)", 100, 1.0, 20_000),
        ("1,000 satellites, 1 s of UT a frame (50x)", 1000, 1.0, 5_000),
        ("1,000 satellites, 20 s of UT a frame (1,000x, every vessel every frame)", 1000, 20.0, 2_000),
    ];
    for (name, n, step, count) in cases {
        for w in [1, cores()] {
            let (mut world, mut sims, _) = fleet(n, |_| "power-sat", w);
            let mut warm = vec![0u8; 2 * w];
            Pool::new(w).map(&mut warm, |t| *t += 1);
            // Past the start, with the pool's threads running.
            sims.advance(&mut world, &bodies, 10_000.0);
            let before = sims.fan_outs();
            let mut ut = 10_000.0;
            let wall = secs(|| {
                for _ in 0..count {
                    ut += step;
                    sims.advance(&mut world, &bodies, ut);
                }
            });
            println!("| {name} | {w} | {count} | {} | {} |", fmt(wall / count as f64), sims.fan_outs() - before);
        }
    }
    // The flown vessel alone, every frame, among many that lag.
    for w in [1, cores()] {
        let (mut world, mut sims, ids) = fleet(1000, |_| "power-sat", w);
        sims.advance(&mut world, &bodies, 10_000.0);
        let only: BTreeSet<VesselId> = [ids[0]].into_iter().collect();
        let before = sims.fan_outs();
        let mut ut = 10_000.0;
        let count = 20_000;
        let wall = secs(|| {
            for _ in 0..count {
                ut += 2_000.0;
                sims.advance_some(&mut world, &bodies, ut, &only);
            }
        });
        println!(
            "| one watched satellite of 1,000, 2,000 s of UT a frame (100,000x) | {w} | {count} | {} | {} |",
            fmt(wall / count as f64),
            sims.fan_outs() - before
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    let quick = args.iter().any(|a| a == "quick");
    let only = |name: &str| args.iter().all(|a| a == "quick") || args.iter().any(|a| a == name);
    println!("# nova-server threads benchmark: {} cores", cores());
    if only("overhead") {
        overhead();
    }
    if only("frames") {
        frames();
    }
    if only("server") {
        server();
    }
    if only("catchup") {
        catchup(quick);
    }
}
