//! R5 steps 2 and 3: the split of each rank group's total across its stores.
//!
//! ## The objective is not the one written in the spec
//!
//! The spec defines "closest to proportional" as minimising
//! `Σ (discharge / level)²`. With nothing binding, the minimiser of that is
//! `discharge ∝ level²`, not `∝ level`: two tanks at 100 and 200 units split
//! a draw 1 : 4. The objective whose unconstrained minimiser is the
//! proportional split is `Σ discharge² / level`, with `Σ charge² / free` for
//! charging. That is the objective meant here:
//!
//! ```text
//! minimise   Σ x_s² / L_s  +  Σ y_s² / F_s
//! subject to node balance with activities fixed, store and edge limits,
//!            Σ x over each rank group = the total fixed by R4 and step 1,
//!            Σ y over each rank group likewise.
//! ```
//!
//! ## It is solved without a QP solver
//!
//! The store rates that some routing can realise, with the totals fixed, form
//! the base polytope of a submodular function (the cut function of the edge
//! network; a classical fact about flows with several sources). On such a
//! set the minimiser of `Σ x_s²/L_s` is the *lexicographically optimal base*
//! with weights `L` (Megiddo 1974, Fujishige 1980): the rates whose
//! fractional drain rates `x_s / L_s`, sorted from the largest down, are
//! lexicographically smallest. In words: no store drains a larger fraction
//! of itself per second than reach and limits force it to, and so on down.
//!
//! That is the same kind of statement as R2, and it is computed the same way,
//! by progressive filling with LPs: minimise the largest fractional rate `τ`
//! among unfrozen stores; find the stores that cannot go below it; freeze
//! them; repeat. A store's own rate limit only ever caps it from above, so
//! limits do not add rounds; only differing reach does. Discharge is done
//! first, then charge with free capacity in place of level.
//!
//! The equivalence is not taken on trust: `verify::split_optimality` checks
//! the result against the quadratic objective directly, by its first-order
//! optimality condition, on every test problem.
//!
//! ## Why not a QP solver
//!
//! Two were tried and both failed on instances with a handful of variables
//! from the random suite.
//!
//! - Clarabel 0.11.1 (interior point) cycled to its iteration limit on
//!   `gen::random_problem(38012)`, resource R0: minimise `u₀²+u₁²+u₂²`
//!   subject to `0.0769u₀ + 0.5u₁ + 0.5643u₂ = 0.0577`, `u ≥ 0`. Where it did
//!   converge, a rate limit that binds with a zero multiplier (a limit equal
//!   to the proportional share, the common case with round numbers) left the
//!   rates wrong in the sixth digit: an interior-point method resolves such a
//!   minimiser only to the square root of its gap.
//! - HiGHS's active-set QP method (1.13) returned a point it called optimal
//!   that missed an equality by 2e-5 on `gen::random_problem(10176)`,
//!   resource R1 (six variables, three of them edges in a cycle).
//!
//! ## Zero and tiny levels
//!
//! A store at exactly zero level (or exactly full, for charge) has no
//! variable: it cannot move. The LP's variables are the fractional rates
//! themselves, so a nearly empty store is a small coefficient in the balance
//! rows and the fairness rows are well scaled whatever the spread of levels.
//! Levels below 4e-12 of the largest in the resource are treated as 4e-12
//! of it (`MIN_WEIGHT`).

use nova_highs::{ColIdx, Highs, RowIdx, Sense, INFINITY};

use crate::model::*;
use crate::oracle::{BLOCKED_TOL, LP_TOL};

/// What one resource's split cost.
pub(crate) struct SplitOutcome {
    pub lps: usize,
    pub rounds: usize,
    pub simplex_iterations: i64,
}

/// Group totals below this (in flow units of `σ_r`) are treated as zero.
const TINY: f64 = 1e-9;

struct Var {
    store: usize,
    /// Column holding the fractional rate, `rate / weight`.
    col: ColIdx,
    /// Level (or free capacity) over the largest in the resource.
    weight: f64,
    /// The rate the main LP left this store with.
    start: f64,
    /// Slack column and row of the fairness constraint, once added.
    fair: Option<(ColIdx, RowIdx)>,
}

/// The smallest matrix coefficient HiGHS is told to keep (its default
/// threshold is 1e-9, its minimum 1e-12).
const SMALL_MATRIX: f64 = 1e-12;

/// Smallest weight a store is given. A store emptier than this fraction of
/// the fullest in its resource is split as if it held this fraction; its
/// rate is then wrong by at most this fraction of the common fractional
/// rate.
///
/// It must be strictly above [`SMALL_MATRIX`]: HiGHS drops a coefficient
/// *at* its threshold with a warning, which the wrapper treats as an error.
/// (It used to equal it, and the oracle panicked on any problem with a store
/// below 1e-12 of its neighbour — a tank a moment before it runs dry. Found
/// by the time layer; see `tests/regressions.rs`.)
const MIN_WEIGHT: f64 = 4e-12;

/// Replace the LP's store rates for one resource by the R5 split. All rates
/// are in units of `scale`. Returns what it cost, or `None` if the split was
/// already determined and nothing was solved.
///
/// Parts of the resource's node graph that no edge joins cannot affect one
/// another (several vessels' power buses, say), so each connected part is
/// split on its own.
pub(crate) fn split_resource(
    problem: &Problem,
    resource: ResourceId,
    scale: f64,
    groups: &[(i32, Vec<usize>)],
    x: &mut [f64],
    y: &mut [f64],
    e: &mut [f64],
) -> Result<Option<SplitOutcome>, String> {
    // Connected parts, by union-find over the resource's edges.
    let mut parent: Vec<usize> = (0..problem.nodes.len()).collect();
    fn find(parent: &mut [usize], mut a: usize) -> usize {
        while parent[a] != a {
            parent[a] = parent[parent[a]];
            a = parent[a];
        }
        a
    }
    for ed in &problem.edges {
        if problem.nodes[ed.from.0].resource == resource && ed.capacity > 0.0 {
            let (a, b) = (find(&mut parent, ed.from.0), find(&mut parent, ed.to.0));
            parent[a] = b;
        }
    }
    let mut roots: Vec<usize> = Vec::new();
    for (_, stores) in groups {
        for &s in stores {
            let root = find(&mut parent, problem.stores[s].node.0);
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    let mut total: Option<SplitOutcome> = None;
    for root in roots {
        let part: Vec<bool> =
            (0..problem.nodes.len()).map(|n| find(&mut parent, n) == root).collect();
        let part_groups: Vec<(i32, Vec<usize>)> = groups
            .iter()
            .map(|(rank, stores)| {
                let inside =
                    stores.iter().copied().filter(|&s| part[problem.stores[s].node.0]).collect();
                (*rank, inside)
            })
            .collect();
        if let Some(o) = split_part(problem, resource, scale, &part, &part_groups, x, y, e)? {
            let t = total.get_or_insert(SplitOutcome { lps: 0, rounds: 0, simplex_iterations: 0 });
            t.lps += o.lps;
            t.rounds += o.rounds;
            t.simplex_iterations += o.simplex_iterations;
        }
    }
    Ok(total)
}

/// The split for the stores, edges and processes on the nodes marked in
/// `part`.
#[allow(clippy::too_many_arguments)]
fn split_part(
    problem: &Problem,
    resource: ResourceId,
    scale: f64,
    part: &[bool],
    groups: &[(i32, Vec<usize>)],
    x: &mut [f64],
    y: &mut [f64],
    e: &mut [f64],
) -> Result<Option<SplitOutcome>, String> {
    // Which stores get a variable, per direction, and the group equalities.
    let mut movers: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    let mut totals: Vec<(bool, Vec<usize>)> = Vec::new();
    let mut needed = false;
    for charge in [false, true] {
        for (_, stores) in groups {
            let eligible: Vec<usize> = stores
                .iter()
                .copied()
                .filter(|&s| {
                    let st = &problem.stores[s];
                    if charge {
                        st.can_charge()
                    } else {
                        st.can_discharge()
                    }
                })
                .collect();
            let rates: &mut [f64] = if charge { y } else { x };
            let total: f64 = eligible.iter().map(|&s| rates[s]).sum();
            if total <= TINY {
                for &s in &eligible {
                    rates[s] = 0.0;
                }
                continue;
            }
            needed |= eligible.len() > 1;
            movers[usize::from(charge)].extend(&eligible);
            totals.push((charge, eligible));
        }
    }
    if !needed {
        return Ok(None);
    }

    let mut h = Highs::new();
    h.set_option_f64("primal_feasibility_tolerance", LP_TOL);
    h.set_option_f64("dual_feasibility_tolerance", LP_TOL);
    h.set_option_str("parallel", "off");
    h.set_option_int("threads", 1);
    h.set_option_int("simplex_strategy", 4);
    h.set_option_f64("small_matrix_value", SMALL_MATRIX);

    // What a store's rate is proportional to, and its limit.
    let basis_of = |charge: bool, s: usize| {
        let st = &problem.stores[s];
        if charge {
            (st.free(), st.max_charge)
        } else {
            (st.level, st.max_discharge)
        }
    };
    let reference = movers
        .iter()
        .enumerate()
        .flat_map(|(c, list)| list.iter().map(move |&s| (c == 1, s)))
        .map(|(c, s)| basis_of(c, s).0)
        .fold(0.0f64, f64::max);

    // One column per store rate, holding the *fractional* rate
    // `rate / weight`, so that fairness rows have unit coefficients whatever
    // the spread of levels. The right-hand side of every equality is the row
    // applied to the main LP's own solution (clamped into its bounds), so the
    // system is consistent by construction however redundant it is.
    let mut node_terms: Vec<Vec<(ColIdx, f64)>> = vec![Vec::new(); problem.nodes.len()];
    let mut node_rhs = vec![0.0f64; problem.nodes.len()];
    let mut vars: [Vec<Var>; 2] = [Vec::new(), Vec::new()];
    let mut moved = 0.0f64;
    for charge in [false, true] {
        let sign = if charge { -1.0 } else { 1.0 };
        for &s in &movers[usize::from(charge)] {
            let (basis, limit) = basis_of(charge, s);
            let weight = (basis / reference).max(MIN_WEIGHT);
            let limit = if limit.is_finite() { limit / scale } else { INFINITY };
            let rates: &mut [f64] = if charge { y } else { x };
            let start = rates[s].clamp(0.0, limit);
            let col = h.add_column(0.0, 0.0, if limit < INFINITY { limit / weight } else { INFINITY });
            let node = problem.stores[s].node.0;
            node_terms[node].push((col, sign * weight));
            node_rhs[node] += sign * start;
            moved += start;
            vars[usize::from(charge)].push(Var { store: s, col, weight, start, fair: None });
        }
    }
    for p in &problem.processes {
        for (node, rate) in p.net_by_node() {
            if part[node.0] {
                moved += (rate * p.demand / scale).abs();
            }
        }
    }
    // No cycle-free routing puts more than everything that moves on one
    // edge; an LP vertex can carry flow round a cycle, so an edge's bound is
    // widened to whatever the starting point has on it.
    let edges: Vec<usize> = (0..problem.edges.len())
        .filter(|&i| {
            let ed = &problem.edges[i];
            problem.nodes[ed.from.0].resource == resource && part[ed.from.0] && ed.capacity > 0.0
        })
        .collect();
    let mut edge_col = Vec::with_capacity(edges.len());
    for &i in &edges {
        let ed = &problem.edges[i];
        let cap = ed.capacity / scale;
        let start = e[i].clamp(0.0, cap);
        let col = h.add_column(0.0, 0.0, cap.min((moved * 1.5 + 1e-6).max(start)));
        node_terms[ed.from.0].push((col, -1.0));
        node_rhs[ed.from.0] -= start;
        node_terms[ed.to.0].push((col, 1.0));
        node_rhs[ed.to.0] += start;
        edge_col.push(col);
    }
    for (terms, &rhs) in node_terms.iter().zip(&node_rhs) {
        if !terms.is_empty() {
            h.add_row(rhs, rhs, terms);
        }
    }
    for (charge, stores) in &totals {
        let mut terms = Vec::new();
        let mut rhs = 0.0;
        for v in vars[usize::from(*charge)].iter().filter(|v| stores.contains(&v.store)) {
            terms.push((v.col, v.weight));
            rhs += v.start;
        }
        h.add_row(rhs, rhs, &terms);
    }

    let mut outcome = SplitOutcome { lps: 0, rounds: 0, simplex_iterations: 0 };
    // A first LP to stand on a vertex; everything after it starts from a
    // feasible vertex (see "Feasible starts" in `oracle`). Its objective, the
    // sum of fractional rates, keeps flow out of nearly empty stores so that
    // the starting level is not astronomically high.
    for v in vars.iter().flatten() {
        h.set_col_cost(v.col, 1.0);
    }
    h.set_sense(Sense::Minimize);
    let mut sol = solve(&mut h, &mut outcome)?;
    for v in vars.iter().flatten() {
        h.set_col_cost(v.col, 0.0);
    }
    for list in vars.iter_mut() {
        if list.is_empty() {
            continue;
        }
        // The level τ is written as `top − drop`, with `top` the largest
        // fractional rate at the current vertex and `drop ≥ 0`, so that the
        // new rows hold at that vertex with `drop = 0`:
        //     fractional rate + drop + δ ≤ top.
        let top = list.iter().map(|v| sol[v.col.raw() as usize]).fold(0.0f64, f64::max);
        let drop = h.add_column(0.0, 0.0, top);
        for v in list.iter_mut() {
            let delta = h.add_column(0.0, 0.0, INFINITY);
            let row = h.add_row(-INFINITY, top, &[(v.col, 1.0), (drop, 1.0), (delta, 1.0)]);
            v.fair = Some((delta, row));
        }
        sol = fill(&mut h, drop, top, list, &mut outcome)?;
    }
    for charge in [false, true] {
        let rates: &mut [f64] = if charge { y } else { x };
        for v in &vars[usize::from(charge)] {
            rates[v.store] = (v.weight * sol[v.col.raw() as usize]).max(0.0);
        }
    }
    for (&i, col) in edges.iter().zip(&edge_col) {
        e[i] = sol[col.raw() as usize].max(0.0);
    }
    Ok(Some(outcome))
}

fn solve(h: &mut Highs, outcome: &mut SplitOutcome) -> Result<Vec<f64>, String> {
    let r = h.try_solve().map_err(|status| format!("split LP: {status:?}"))?;
    outcome.lps += 1;
    outcome.simplex_iterations += h.last_simplex_iterations().unwrap_or(0);
    Ok(r)
}

/// Lexicographic min-max of the fractional rates of `vars` by progressive
/// filling, with the level expressed as `top − drop`. Leaves every rate
/// capped at its final value and returns the last LP solution.
///
/// Tolerances are in flow: a fractional rate is compared after multiplying
/// by the store's weight.
fn fill(
    h: &mut Highs,
    drop: ColIdx,
    top: f64,
    vars: &[Var],
    outcome: &mut SplitOutcome,
) -> Result<Vec<f64>, String> {
    let value = |sol: &[f64], c: ColIdx| sol[c.raw() as usize];
    let mut unfrozen: Vec<usize> = (0..vars.len()).collect();
    let mut previous = f64::INFINITY;
    let mut froze_nothing = false;
    let mut rounds = 0usize;
    let mut sol;
    loop {
        // Lower the level as far as it goes.
        h.set_col_cost(drop, 1.0);
        h.set_sense(Sense::Maximize);
        sol = solve(h, outcome)?;
        h.set_col_cost(drop, 0.0);
        outcome.rounds += 1;
        rounds += 1;
        let level = (top - value(&sol, drop)).max(0.0);
        let widest = unfrozen.iter().map(|&k| vars[k].weight).fold(0.0f64, f64::max);
        let stalled = (froze_nothing && (previous - level) * widest < BLOCKED_TOL)
            || rounds > vars.len() + 1;
        previous = level;

        let blocked: Vec<usize> = if level * widest <= LP_TOL || stalled {
            std::mem::take(&mut unfrozen)
        } else {
            // Hold the level at the LP's own value, so the vertex just found
            // stays feasible, and ask which stores cannot go below it.
            h.set_col_bounds(drop, value(&sol, drop).clamp(0.0, top), top);
            let mut candidates: Vec<usize> = unfrozen
                .iter()
                .copied()
                .filter(|&k| (level - value(&sol, vars[k].col)) * vars[k].weight <= BLOCKED_TOL)
                .collect();
            loop {
                for &k in &candidates {
                    h.set_col_cost(vars[k].fair.unwrap().0, vars[k].weight);
                }
                sol = solve(h, outcome)?;
                for &k in &candidates {
                    h.set_col_cost(vars[k].fair.unwrap().0, 0.0);
                }
                let before = candidates.len();
                candidates
                    .retain(|&k| value(&sol, vars[k].fair.unwrap().0) * vars[k].weight <= BLOCKED_TOL);
                if candidates.len() == before || candidates.is_empty() {
                    break;
                }
            }
            unfrozen.retain(|k| !candidates.contains(k));
            candidates
        };
        froze_nothing = blocked.is_empty();
        for &k in &blocked {
            // The cap is the store's own value in the vertex just found.
            let v = &vars[k];
            h.set_row_bounds(v.fair.unwrap().1, -INFINITY, INFINITY);
            h.set_col_bounds(v.col, 0.0, value(&sol, v.col).max(0.0));
        }
        if unfrozen.is_empty() {
            break;
        }
    }
    Ok(sol)
}
