//! Drain rank derived from staging (spec §9 question 2, decided): a tank
//! that staging discards earlier drains before a tank discarded later,
//! wherever the consumer can reach both.

mod common;
use common::{close, solve_checked};
use nova_solver::fast::{Options, Solver};
use nova_solver::gen::{self, drain_rank_from_staging};
use nova_solver::{Builder, Problem, Process, Solution, Store, StoreId};

/// A three-stage stack with cross-feed and two asparagus boosters, flown
/// through its staging sequence.
///
/// ```text
/// stage 2 tank ──▶ stage 1 tank ──▶ stage 0 core ◀── booster A, booster B
///   (never)         (event 2)        (event 1)         (event 0)
///                                    engine, 10 L/s
/// ```
///
/// The engine can reach every tank. At each point of the flight it draws on
/// the tanks that leave soonest and touches nothing that leaves later while
/// they can supply it.
#[test]
fn tanks_drain_in_the_order_staging_discards_them() {
    let events = 3;
    let mut b = Builder::new();
    let lf = b.resource("LiquidFuel");
    let core = b.node_named(lf, "stage 0 core");
    let side_a = b.node_named(lf, "booster A");
    let side_b = b.node_named(lf, "booster B");
    let mid = b.node_named(lf, "stage 1");
    let top = b.node_named(lf, "stage 2");
    b.edge(side_a, core);
    b.edge(side_b, core);
    b.edge(mid, core);
    b.edge(top, mid);
    let rank = |event| drain_rank_from_staging(event, events);
    let booster_a =
        b.store(side_a, Store::new(100.0, 100.0).rank(rank(Some(0))).max_discharge(3.0));
    let booster_b =
        b.store(side_b, Store::new(300.0, 300.0).rank(rank(Some(0))).max_discharge(3.0));
    let core_tank = b.store(core, Store::new(400.0, 400.0).rank(rank(Some(1))));
    let mid_tank = b.store(mid, Store::new(200.0, 200.0).rank(rank(Some(2))));
    let top_tank = b.store(top, Store::new(100.0, 100.0).rank(rank(None)));
    let engine = b.process(Process::load(0).named("engine").input(core, 10.0));
    let problem = b.build();
    assert!(rank(Some(0)) > rank(Some(1)) && rank(Some(1)) > rank(Some(2)));
    assert!(rank(Some(2)) > rank(None), "a tank that is never discarded ranks last");

    let mut solver =
        Solver::with_options(&problem, Options { fallback: false, ..Options::default() });
    let mut step = |empty: &[StoreId], expected: [f64; 5]| {
        for &s in empty {
            solver.set_level(s, 0.0);
        }
        let s = solver.solve().unwrap();
        // The same state solved from scratch by the oracle and the fast
        // solver, with every invariant checked.
        let reference = solve_checked(solver.problem());
        close(s.activity[engine.0], 1.0);
        for (store, want) in [booster_a, booster_b, core_tank, mid_tank, top_tank].iter().zip(expected) {
            close(s.discharge[store.0], want);
            close(reference.discharge[store.0], want);
        }
    };
    // Boosters first, as fast as their limits allow; the core makes up the
    // rest; the upper stages are not touched.
    step(&[], [3.0, 3.0, 4.0, 0.0, 0.0]);
    // One booster runs dry: the other is still limited to 3.
    step(&[booster_a], [0.0, 3.0, 7.0, 0.0, 0.0]);
    // Boosters gone: the core alone.
    step(&[booster_b], [0.0, 0.0, 10.0, 0.0, 0.0]);
    // Core dry: stage 1 feeds the engine across the decoupler, stage 2 waits.
    step(&[core_tank], [0.0, 0.0, 0.0, 10.0, 0.0]);
    // Stage 1 dry: only now does the tank that is never discarded drain.
    step(&[mid_tank], [0.0, 0.0, 0.0, 0.0, 10.0]);
}

/// Which stage a generated rocket's node belongs to and whether it is a
/// booster, from its name.
fn stage_of(node_name: &str) -> (usize, bool) {
    let rest = node_name.strip_prefix("stage").unwrap();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    (digits.parse().unwrap(), rest.contains("booster"))
}

/// The property on generated multi-stage rockets with cross-feed, for every
/// pair of propellant tanks:
///
/// if tank A is discarded before tank B, and every consumer that B can feed
/// A can feed too, then B drains only if A is empty or at its rate limit.
///
/// (If B's flow could go anywhere A's can, moving it to A would use the
/// earlier-discarded tank more; the rule says that must already have
/// happened.)
#[test]
fn generated_rockets_drain_by_staging_order() {
    let mut cross_feed_pairs = 0usize;
    let mut held_back = 0usize;
    for (parts, seed) in [(60, 1), (60, 2), (120, 3), (120, 4), (200, 5), (300, 5), (300, 6)] {
        let problem = gen::staged_rocket(parts, seed);
        let stages = problem.nodes.iter().filter(|n| n.name.ends_with("core LF")).count();
        assert!(stages >= 3, "{parts} parts gives {stages} stages");
        let propellant = |s: &Store| {
            let name = &problem.resources[problem.nodes[s.node.0].resource.0].name;
            name == "LiquidFuel" || name == "Oxidizer"
        };

        // The generator's ranks are the staging order.
        let events = 2 * (stages - 1);
        for s in problem.stores.iter().filter(|s| propellant(s)) {
            let (stage, booster) = stage_of(&problem.nodes[s.node.0].name);
            let event = match (booster, stage + 1 == stages) {
                (true, _) => Some(2 * stage),
                (false, false) => Some(2 * stage + 1),
                (false, true) => None,
            };
            assert_eq!(s.drain_rank, drain_rank_from_staging(event, events), "{}", s.name);
        }

        let oracle = solve_checked(&problem);
        let fast = common::fast_strict(&problem);
        for solution in [&oracle, &fast] {
            let (pairs, held) = check_staging_order(&problem, solution, &propellant);
            cross_feed_pairs += pairs;
            held_back += held;
        }
    }
    // The test is not vacuous: there are pairs across a cross-feed edge, and
    // upper-stage tanks that are held back while a lower stage drains.
    assert!(cross_feed_pairs > 0, "no cross-fed pair of tanks in any rocket");
    assert!(held_back > 0, "no tank was held back by an earlier-discarded one");
}

/// Checks the pairwise property; returns the number of pairs in different
/// stages to which it applied, and the number of those in which the
/// later-discarded tank was idle while the earlier one drained.
fn check_staging_order(
    problem: &Problem,
    s: &Solution,
    propellant: &dyn Fn(&Store) -> bool,
) -> (usize, usize) {
    let tol = 1e-6;
    // For each node, the active consumers that resource leaving it can reach.
    let consumers: Vec<Vec<usize>> = (0..problem.nodes.len())
        .map(|n| {
            let reach = problem.reachable_from(nova_solver::NodeId(n));
            (0..problem.processes.len())
                .filter(|&p| {
                    let process = &problem.processes[p];
                    process.demand > 0.0 && process.inputs.iter().any(|port| reach[port.node.0])
                })
                .collect()
        })
        .collect();
    let (mut pairs, mut held) = (0, 0);
    for (a, sa) in problem.stores.iter().enumerate() {
        for (b, sb) in problem.stores.iter().enumerate() {
            if !propellant(sa)
                || problem.nodes[sa.node.0].resource != problem.nodes[sb.node.0].resource
                || sa.drain_rank <= sb.drain_rank
            {
                continue;
            }
            let (ca, cb) = (&consumers[sa.node.0], &consumers[sb.node.0]);
            if cb.is_empty() || !cb.iter().all(|p| ca.contains(p)) {
                continue;
            }
            // A is discarded first and can feed everything B can.
            let a_exhausted = sa.level == 0.0 || s.discharge[a] >= sa.max_discharge * (1.0 - tol);
            assert!(
                s.discharge[b] <= tol || a_exhausted,
                "{} (rank {}) drains at {} while {} (rank {}) has more to give: {} of {}",
                sb.name,
                sb.drain_rank,
                s.discharge[b],
                sa.name,
                sa.drain_rank,
                s.discharge[a],
                sa.max_discharge
            );
            let different_stage = stage_of(&problem.nodes[sa.node.0].name).0
                != stage_of(&problem.nodes[sb.node.0].name).0;
            if different_stage {
                pairs += 1;
                if s.discharge[a] > tol && s.discharge[b] <= tol && sb.level > 0.0 {
                    held += 1;
                }
            }
        }
    }
    (pairs, held)
}
