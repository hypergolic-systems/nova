//! Store rates for one connected part of a resource's node graph, with every
//! activity already fixed: R4 (minimal circulation), R5 step 1 (drain rank)
//! and R5 steps 2 and 3 (the split), without any LP.
//!
//! With activities fixed, each node has a known surplus or deficit and what
//! remains is a single-commodity flow problem:
//!
//! ```text
//! source ──surplus──▶ node ──deficit──▶ sink
//! source ──discharge of a store──▶ node ──charge of a store──▶ sink
//! node ──edge──▶ node
//! ```
//!
//! Surplus and deficit arcs must be saturated; the rules of spec §4 choose
//! among the flows that do so.
//!
//! ## One node
//!
//! Everything is closed form. A node in deficit discharges and does not
//! charge (R4); rank groups are taken in order until the deficit is met
//! (R5.1); within a group the rates are `min(limit, τ·level)` for the one `τ`
//! that meets the group's share (R5.2 and R5.3: water-filling).
//!
//! ## Several nodes
//!
//! Stores on the same node with the same rank are merged into one
//! *super-store*, whose capacity at fractional rate `τ` is
//! `Σ min(limit, τ·level)`: given its total, the split among its members is
//! again water-filling.
//!
//! - **R4 and drain rank (discharge).** Augmenting-path maximum flow never
//!   lowers the flow on an arc out of the source or into the sink. So a
//!   sequence of maximum flows in which arcs are opened in priority order is
//!   lexicographically optimal in that order: first surplus to deficits only
//!   (the most that can avoid stores altogether), then surplus to charge,
//!   then — with total charge held at what that needed — discharge arcs one
//!   rank at a time, highest first.
//! - **Drain rank (charge).** The same on the sink side of a second network
//!   in which each discharge rank's total is a capacity: deficits first, then
//!   charge hubs one rank at a time, lowest first.
//! - **Split.** The lexicographically smallest sorted fractional rates
//!   (see [`crate::split`]) by progressive filling, as the oracle does, but
//!   with a flow computation in place of each LP: the smallest common `τ` is
//!   found by Newton's method on minimum cuts (a cut's capacity is concave
//!   piecewise linear in `τ`, so the iteration is monotone and finite), and
//!   the super-stores that cannot go below `τ` are those whose arc lies in a
//!   minimum cut, read off residual reachability.
//!
//! All quantities here are in the caller's scaled flow units (flows divided
//! by the resource's `σ`).

/// Residual capacity at or below this is "none".
pub(crate) const EPS: f64 = 1e-12;
/// Group totals at or below this need no split.
const TINY: f64 = 1e-12;

/// One store's part in a super-store, for one direction.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Member {
    pub store: usize,
    /// Level (discharge) or free capacity (charge). Positive.
    pub weight: f64,
    /// Rate limit in scaled flow; may be infinite. Positive.
    pub cap: f64,
}

/// The stores of one rank on one node that can move in one direction.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Super {
    pub rank: i32,
    /// Local node index within the part.
    pub node: usize,
    pub members: Vec<Member>,
    /// Sum of member limits; may be infinite.
    pub cap: f64,
}

/// One connected part, as the router sees it.
pub(crate) struct Part<'a> {
    pub nodes: usize,
    /// `(from, to, capacity)` in local node indices and scaled flow.
    pub edges: &'a [(usize, usize, f64)],
    /// Discharge super-stores, highest rank first.
    pub discharge: &'a [Super],
    /// Charge super-stores, lowest rank first.
    pub charge: &'a [Super],
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RouteError {
    /// The activities cannot be routed: this much flow has nowhere to come
    /// from or go to.
    Infeasible(f64),
    /// The computation did not behave as exact arithmetic says it must.
    Numeric(&'static str),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RouteStats {
    pub closed_form: usize,
    pub flow_parts: usize,
    pub max_flows: usize,
    pub split_rounds: usize,
}

// ---------------------------------------------------------------------------
// Water-filling
// ---------------------------------------------------------------------------

/// The `τ` at which `Σ min(cap, τ·weight)` over `items` equals `target`, or
/// `None` if the items cannot carry `target` at any `τ`. Sorts `items`.
fn level_for(items: &mut [(f64, f64)], target: f64) -> Option<f64> {
    if !(target > 0.0) {
        return Some(0.0);
    }
    if items.is_empty() {
        return None;
    }
    items.sort_by(|a, b| (a.1 / a.0).total_cmp(&(b.1 / b.0)));
    // Suffix sums of weight, added from the small end so nothing cancels.
    let mut suffix = vec![0.0f64; items.len() + 1];
    for k in (0..items.len()).rev() {
        suffix[k] = suffix[k + 1] + items[k].0;
    }
    let mut left = target;
    for (k, &(weight, cap)) in items.iter().enumerate() {
        let tau = left / suffix[k];
        if cap / weight < tau {
            left -= cap;
        } else {
            return Some(tau);
        }
    }
    // Every item is at its limit. That carries the target only if nothing
    // is left over (up to rounding).
    if left <= 1e-12 * target.max(1.0) {
        let last = items[items.len() - 1];
        Some(last.1 / last.0)
    } else {
        None
    }
}

/// Split `total` across `members` as `min(cap, τ·weight)`.
fn water_fill(members: &[Member], total: f64, out: &mut [f64]) {
    if !(total > 0.0) {
        for m in members {
            out[m.store] = 0.0;
        }
        return;
    }
    if let [only] = members {
        out[only.store] = total.min(only.cap);
        return;
    }
    let mut items: Vec<(f64, f64)> = members.iter().map(|m| (m.weight, m.cap)).collect();
    match level_for(&mut items, total) {
        Some(tau) => {
            for m in members {
                out[m.store] = (tau * m.weight).min(m.cap);
            }
        }
        None => {
            for m in members {
                out[m.store] = m.cap;
            }
        }
    }
}

/// Capacity of a super-store at fractional rate `tau`.
fn capacity_at(members: &[Member], tau: f64) -> f64 {
    members.iter().map(|m| (tau * m.weight).min(m.cap)).sum()
}

// ---------------------------------------------------------------------------
// Dinic's maximum flow on f64, with capacities that can be raised in place
// ---------------------------------------------------------------------------

struct Net {
    out: Vec<Vec<u32>>,
    from: Vec<u32>,
    to: Vec<u32>,
    /// Residual capacity. Arc `a ^ 1` is the reverse of arc `a`.
    res: Vec<f64>,
    level: Vec<i32>,
    next: Vec<usize>,
    queue: Vec<u32>,
}

const S: usize = 0;
const T: usize = 1;

impl Net {
    fn new(vertices: usize) -> Self {
        Net {
            out: vec![Vec::new(); vertices],
            from: Vec::new(),
            to: Vec::new(),
            res: Vec::new(),
            level: vec![-1; vertices],
            next: vec![0; vertices],
            queue: Vec::with_capacity(vertices),
        }
    }
    fn add(&mut self, from: usize, to: usize, cap: f64) -> usize {
        let a = self.to.len();
        self.out[from].push(a as u32);
        self.from.push(from as u32);
        self.to.push(to as u32);
        self.res.push(cap);
        self.out[to].push(a as u32 + 1);
        self.from.push(to as u32);
        self.to.push(from as u32);
        self.res.push(0.0);
        a
    }
    fn flow(&self, a: usize) -> f64 {
        self.res[a ^ 1]
    }
    fn cap(&self, a: usize) -> f64 {
        self.res[a] + self.res[a ^ 1]
    }
    /// Raise an arc's capacity to `cap`, keeping its flow.
    fn raise_to(&mut self, a: usize, cap: f64) {
        let now = self.cap(a);
        if cap > now {
            self.res[a] += cap - now;
        }
    }
    /// Set an arc's capacity; its flow must be zero.
    fn set_fresh(&mut self, a: usize, cap: f64) {
        self.res[a] = cap;
        self.res[a ^ 1] = 0.0;
    }
    /// Lower an arc's capacity to the flow it carries.
    fn clamp(&mut self, a: usize) {
        self.res[a] = 0.0;
    }
    /// Remove all flow, keeping capacities.
    fn reset(&mut self) {
        for a in (0..self.res.len()).step_by(2) {
            self.res[a] += self.res[a + 1];
            self.res[a + 1] = 0.0;
        }
    }
    fn bfs(&mut self) -> bool {
        self.level.iter_mut().for_each(|l| *l = -1);
        self.level[S] = 0;
        self.queue.clear();
        self.queue.push(S as u32);
        let mut i = 0;
        while i < self.queue.len() {
            let u = self.queue[i] as usize;
            i += 1;
            for &a in &self.out[u] {
                let v = self.to[a as usize] as usize;
                if self.res[a as usize] > EPS && self.level[v] < 0 {
                    self.level[v] = self.level[u] + 1;
                    self.queue.push(v as u32);
                }
            }
        }
        self.level[T] >= 0
    }
    fn dfs(&mut self, u: usize, limit: f64) -> f64 {
        if u == T {
            return limit;
        }
        while self.next[u] < self.out[u].len() {
            let a = self.out[u][self.next[u]] as usize;
            let v = self.to[a] as usize;
            if self.res[a] > EPS && self.level[v] == self.level[u] + 1 {
                let pushed = self.dfs(v, limit.min(self.res[a]));
                if pushed > 0.0 {
                    self.res[a] -= pushed;
                    self.res[a ^ 1] += pushed;
                    return pushed;
                }
            }
            self.next[u] += 1;
        }
        0.0
    }
    /// Augment from the current flow to a maximum flow. Returns what was
    /// added. Every arc out of the source and into the sink is finite, so no
    /// path has unbounded capacity.
    fn max_flow(&mut self, stats: &mut RouteStats) -> f64 {
        stats.max_flows += 1;
        let mut total = 0.0;
        while self.bfs() {
            self.next.iter_mut().for_each(|n| *n = 0);
            loop {
                let pushed = self.dfs(S, f64::INFINITY);
                if !(pushed > 0.0) {
                    break;
                }
                total += pushed;
            }
        }
        total
    }
    /// Vertices reachable from `start` in the residual graph (`forward`), or
    /// from which `start` is reachable (`!forward`), never passing through
    /// the vertices in `skip`.
    fn reach(&self, start: usize, forward: bool, skip: &[usize]) -> Vec<bool> {
        let mut seen = vec![false; self.out.len()];
        seen[start] = true;
        let mut stack = vec![start];
        while let Some(u) = stack.pop() {
            for &a in &self.out[u] {
                let a = a as usize;
                let v = self.to[a] as usize;
                let open = if forward { self.res[a] } else { self.res[a ^ 1] };
                if open > EPS && !seen[v] && !skip.contains(&v) {
                    seen[v] = true;
                    stack.push(v);
                }
            }
        }
        seen
    }
}

// ---------------------------------------------------------------------------
// Routing one part
// ---------------------------------------------------------------------------

/// Compute the rate of every store of `part` given the net production `b` of
/// each node (scaled flow; negative is a deficit). Writes scaled rates into
/// `x` (discharge) and `y` (charge), indexed by store; the caller has zeroed
/// the part's entries. A shortfall of at most `tol` is accepted and left as
/// a conservation error of that size.
pub(crate) fn route(
    part: &Part,
    b: &[f64],
    tol: f64,
    x: &mut [f64],
    y: &mut [f64],
    stats: &mut RouteStats,
) -> Result<(), RouteError> {
    if part.nodes == 1 {
        stats.closed_form += 1;
        return if b[0] < 0.0 {
            greedy(part.discharge, -b[0], tol, x)
        } else if b[0] > 0.0 {
            greedy(part.charge, b[0], tol, y)
        } else {
            Ok(())
        };
    }
    let surplus: f64 = b.iter().map(|v| v.max(0.0)).sum();
    let deficit: f64 = b.iter().map(|v| (-v).max(0.0)).sum();
    if !(surplus > 0.0) && !(deficit > 0.0) {
        stats.closed_form += 1;
        return Ok(());
    }
    stats.flow_parts += 1;
    route_graph(part, b, surplus, deficit, tol, x, y, stats)
}

/// One node: take rank groups in order, water-filling within each.
fn greedy(supers: &[Super], need: f64, tol: f64, out: &mut [f64]) -> Result<(), RouteError> {
    let mut left = need;
    for s in supers {
        if !(left > 0.0) {
            break;
        }
        let take = left.min(s.cap);
        water_fill(&s.members, take, out);
        left -= take;
    }
    if left > tol {
        return Err(RouteError::Infeasible(left));
    }
    Ok(())
}

/// Consecutive runs of equal rank in a sorted list of super-stores.
fn rank_runs(supers: &[Super]) -> Vec<std::ops::Range<usize>> {
    let mut runs = Vec::new();
    let mut start = 0;
    for i in 1..=supers.len() {
        if i == supers.len() || supers[i].rank != supers[start].rank {
            runs.push(start..i);
            start = i;
        }
    }
    runs
}

/// A super-store's arc in the split network.
struct ParamArc {
    arc: usize,
    /// Index of its rank group's hub in the fill's hub list.
    hub: usize,
    /// Network vertex of its node.
    vertex: usize,
    frozen: bool,
    cap: f64,
}

#[allow(clippy::too_many_arguments)]
fn route_graph(
    part: &Part,
    b: &[f64],
    surplus: f64,
    deficit: f64,
    tol: f64,
    x: &mut [f64],
    y: &mut [f64],
    stats: &mut RouteStats,
) -> Result<(), RouteError> {
    let n = part.nodes;
    // No routing without cycles moves more than this over any arc.
    let big = 2.0 * (surplus + deficit) + 1.0;
    let vertex = |node: usize| 2 + node;
    let dis_runs = rank_runs(part.discharge);
    let chg_runs = rank_runs(part.charge);

    // ---- Network 1: R4, then discharge by rank ---------------------------
    let hub = 2 + n;
    let mut net = Net::new(3 + n);
    let mut sur: Vec<(usize, usize)> = Vec::new();
    let mut def: Vec<(usize, usize)> = Vec::new();
    for (i, &v) in b.iter().enumerate() {
        if v > 0.0 {
            sur.push((i, net.add(S, vertex(i), v)));
        } else if v < 0.0 {
            def.push((i, net.add(vertex(i), T, -v)));
        }
    }
    for &(from, to, cap) in part.edges {
        net.add(vertex(from), vertex(to), cap.min(big));
    }
    for s in part.charge {
        net.add(vertex(s.node), hub, s.cap.min(big));
    }
    let hub_out = net.add(hub, T, 0.0);
    let dis_arcs: Vec<usize> =
        part.discharge.iter().map(|s| net.add(S, vertex(s.node), 0.0)).collect();

    if surplus > 0.0 {
        // Surplus to deficits: everything that need not touch a store.
        if deficit > 0.0 {
            net.max_flow(stats);
        }
        // What is left of the surplus must be stored.
        if !part.charge.is_empty() {
            net.raise_to(hub_out, big);
            net.max_flow(stats);
        }
        let placed: f64 = sur.iter().map(|&(_, a)| net.flow(a)).sum();
        if surplus - placed > tol {
            return Err(RouteError::Infeasible(surplus - placed));
        }
    }
    let charged = net.flow(hub_out);
    net.clamp(hub_out);
    if deficit > 0.0 {
        for run in &dis_runs {
            for k in run.clone() {
                net.raise_to(dis_arcs[k], part.discharge[k].cap.min(big));
            }
            net.max_flow(stats);
        }
        let met: f64 = def.iter().map(|&(_, a)| net.flow(a)).sum();
        if deficit - met > tol {
            return Err(RouteError::Infeasible(deficit - met));
        }
    }
    // What was routed is the consistent problem from here on.
    let sur: Vec<(usize, f64)> = sur.iter().map(|&(i, a)| (i, net.flow(a))).collect();
    let def: Vec<(usize, f64)> = def.iter().map(|&(i, a)| (i, net.flow(a))).collect();
    let dis_flow: Vec<f64> = dis_arcs.iter().map(|&a| net.flow(a)).collect();
    let dis_total: Vec<f64> =
        dis_runs.iter().map(|run| run.clone().map(|k| dis_flow[k]).sum()).collect();
    let discharged: f64 = dis_total.iter().sum();

    let dis_fill = dis_runs.iter().zip(&dis_total).any(|(run, &t)| run.len() > 1 && t > TINY);
    let charging = charged > TINY && !part.charge.is_empty();
    let chg_ranked = charging && chg_runs.len() > 1;
    let chg_fill_possible = charging && chg_runs.iter().any(|run| run.len() > 1);

    if !dis_fill && !chg_ranked && !chg_fill_possible {
        // Every rank group is one super-store: its total is its rate.
        for (k, s) in part.discharge.iter().enumerate() {
            water_fill(&s.members, dis_flow[k], x);
        }
        if charging {
            water_fill(&part.charge[0].members, charged, y);
        }
        return Ok(());
    }

    // ---- Network 2: charge by rank, then the split -----------------------
    let use_dis = discharged > TINY;
    let d_hub = |g: usize| 2 + n + g;
    let c_hub = |g: usize| 2 + n + dis_runs.len() + g;
    let mut net = Net::new(2 + n + dis_runs.len() + chg_runs.len());
    for &(i, v) in &sur {
        net.add(S, vertex(i), v);
    }
    for &(i, v) in &def {
        net.add(vertex(i), T, v);
    }
    for &(from, to, cap) in part.edges {
        net.add(vertex(from), vertex(to), cap.min(big));
    }
    let mut dis_param: Vec<ParamArc> = Vec::new();
    if use_dis {
        for (g, run) in dis_runs.iter().enumerate() {
            net.add(S, d_hub(g), dis_total[g]);
            for k in run.clone() {
                let s = &part.discharge[k];
                let cap = s.cap.min(big);
                let arc = net.add(d_hub(g), vertex(s.node), cap);
                dis_param.push(ParamArc { arc, hub: g, vertex: vertex(s.node), frozen: false, cap });
            }
        }
    }
    let mut chg_param: Vec<ParamArc> = Vec::new();
    let mut chg_out: Vec<usize> = Vec::new();
    if charging {
        for (g, run) in chg_runs.iter().enumerate() {
            for k in run.clone() {
                let s = &part.charge[k];
                let cap = s.cap.min(big);
                let arc = net.add(vertex(s.node), c_hub(g), cap);
                chg_param.push(ParamArc { arc, hub: g, vertex: vertex(s.node), frozen: false, cap });
            }
            chg_out.push(net.add(c_hub(g), T, 0.0));
        }
    }
    let from_source: f64 =
        sur.iter().map(|s| s.1).sum::<f64>() + if use_dis { discharged } else { 0.0 };

    // Charge totals by rank, lowest rank first.
    let mut chg_total = vec![0.0f64; chg_runs.len()];
    if chg_ranked {
        // Deficits first (every hub is still closed), then one rank at a time.
        let mut flow = net.max_flow(stats);
        for &a in &chg_out {
            net.raise_to(a, big);
            flow += net.max_flow(stats);
        }
        if from_source - flow > tol.max(1e-9 * from_source) {
            return Err(RouteError::Numeric("charge ranking left sources unsaturated"));
        }
        for (g, &a) in chg_out.iter().enumerate() {
            chg_total[g] = net.flow(a);
        }
        net.reset();
    } else if charging {
        chg_total[0] = charged;
    }
    for (g, &a) in chg_out.iter().enumerate() {
        net.set_fresh(a, chg_total[g]);
    }
    let into_sink: f64 = def.iter().map(|d| d.1).sum::<f64>() + chg_total.iter().sum::<f64>();
    let required = from_source.min(into_sink);

    // Discharge split.
    let mut dis_value: Vec<f64> = vec![0.0; part.discharge.len()];
    if use_dis {
        if dis_fill {
            let hubs: Vec<(usize, f64)> =
                dis_total.iter().enumerate().map(|(g, &t)| (d_hub(g), t)).collect();
            fill(&mut net, &mut dis_param, part.discharge, &hubs, true, required, stats)?;
            for (k, p) in dis_param.iter().enumerate() {
                dis_value[k] = net.flow(p.arc);
            }
        } else {
            for (k, p) in dis_param.iter().enumerate() {
                dis_value[k] = dis_total[p.hub];
            }
        }
        // Capped at the final value from here on.
        net.reset();
        for (k, p) in dis_param.iter_mut().enumerate() {
            p.cap = dis_value[k];
            net.set_fresh(p.arc, p.cap);
        }
    }
    for (k, s) in part.discharge.iter().enumerate() {
        water_fill(&s.members, dis_value[k], x);
    }

    // Charge split.
    if charging {
        let needs = chg_runs.iter().zip(&chg_total).any(|(run, &t)| run.len() > 1 && t > TINY);
        if needs {
            let hubs: Vec<(usize, f64)> =
                chg_total.iter().enumerate().map(|(g, &t)| (c_hub(g), t)).collect();
            fill(&mut net, &mut chg_param, part.charge, &hubs, false, required, stats)?;
            for (k, p) in chg_param.iter().enumerate() {
                water_fill(&part.charge[k].members, net.flow(p.arc), y);
            }
        } else {
            for (k, p) in chg_param.iter().enumerate() {
                water_fill(&part.charge[k].members, chg_total[p.hub], y);
            }
        }
    }
    Ok(())
}

/// Lexicographic min-max of the fractional rates of one direction's
/// super-stores by progressive filling. `forward` arcs run hub → node
/// (discharge); the others node → hub (charge). On return the network holds
/// a flow that realises the result.
fn fill(
    net: &mut Net,
    arcs: &mut [ParamArc],
    supers: &[Super],
    hubs: &[(usize, f64)],
    forward: bool,
    required: f64,
    stats: &mut RouteStats,
) -> Result<(), RouteError> {
    let accept = 1e-10 * (1.0 + required);
    let mut param_of_arc: Vec<usize> = vec![usize::MAX; net.res.len()];
    for (k, p) in arcs.iter().enumerate() {
        param_of_arc[p.arc] = k;
    }
    let mut rounds = 0usize;
    while arcs.iter().any(|p| !p.frozen) {
        rounds += 1;
        stats.split_rounds += 1;
        if rounds > arcs.len() + 1 {
            return Err(RouteError::Numeric("split did not terminate"));
        }
        // A lower bound on the level: each hub's unfrozen arcs must carry
        // what its frozen arcs cannot.
        let mut tau = 0.0f64;
        for (h, &(_, total)) in hubs.iter().enumerate() {
            let frozen: f64 = arcs.iter().filter(|p| p.hub == h && p.frozen).map(|p| p.cap).sum();
            let need = total - frozen;
            if need > TINY {
                let mut items: Vec<(f64, f64)> = arcs
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.hub == h && !p.frozen)
                    .flat_map(|(k, _)| supers[k].members.iter().map(|m| (m.weight, m.cap)))
                    .collect();
                match level_for(&mut items, need) {
                    Some(t) => tau = tau.max(t),
                    None => {
                        if need > accept {
                            return Err(RouteError::Numeric("split: a rank group cannot carry its total"));
                        }
                    }
                }
            }
        }
        net.reset();
        for (k, p) in arcs.iter_mut().enumerate() {
            if !p.frozen {
                p.cap = capacity_at(&supers[k].members, tau);
            }
            net.set_fresh(p.arc, p.cap);
        }
        let mut flow = net.max_flow(stats);
        // Newton's method on minimum cuts.
        let mut steps = 0usize;
        while required - flow > accept {
            steps += 1;
            if steps > 4 * arcs.len() + 8 {
                return Err(RouteError::Numeric("split level search did not terminate"));
            }
            let side = net.reach(S, true, &[]);
            let mut fixed = 0.0f64;
            let mut items: Vec<(f64, f64)> = Vec::new();
            for a in (0..net.res.len()).step_by(2) {
                if side[net.from[a] as usize] && !side[net.to[a] as usize] {
                    let k = param_of_arc[a];
                    if k != usize::MAX && !arcs[k].frozen {
                        items.extend(supers[k].members.iter().map(|m| (m.weight, m.cap)));
                    } else {
                        fixed += net.cap(a);
                    }
                }
            }
            let next = match level_for(&mut items, required - fixed) {
                Some(t) => t,
                None => return Err(RouteError::Numeric("split: a cut cannot carry the flow")),
            };
            if !(next > tau * (1.0 + 1e-14)) {
                return Err(RouteError::Numeric("split level search stalled"));
            }
            tau = next;
            for (k, p) in arcs.iter_mut().enumerate() {
                if !p.frozen {
                    p.cap = capacity_at(&supers[k].members, tau);
                    net.raise_to(p.arc, p.cap);
                }
            }
            flow += net.max_flow(stats);
        }
        if !(tau > 0.0) {
            // Nothing more is needed from the unfrozen arcs.
            for p in arcs.iter_mut() {
                p.frozen = true;
            }
            break;
        }
        // An arc that limits the level is one at the level that lies in a
        // minimum cut: its node is not reachable from its hub (discharge) or
        // cannot reach its hub (charge) in the residual graph.
        let mut froze = false;
        for (h, &(hub, _)) in hubs.iter().enumerate() {
            if !arcs.iter().any(|p| p.hub == h && !p.frozen) {
                continue;
            }
            let seen = net.reach(hub, forward, &[S, T]);
            for (k, p) in arcs.iter_mut().enumerate() {
                if p.hub != h || p.frozen || seen[p.vertex] {
                    continue;
                }
                let at_level =
                    supers[k].members.iter().any(|m| tau * m.weight <= m.cap * (1.0 + 1e-12));
                if at_level {
                    p.frozen = true;
                    froze = true;
                }
            }
        }
        if !froze {
            return Err(RouteError::Numeric("split froze nothing"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(store: usize, weight: f64, cap: f64) -> Member {
        Member { store, weight, cap }
    }

    #[test]
    fn level_for_handles_limits() {
        // 100 and 300 units, the second limited to 3: a draw of 8 puts the
        // first at 5 (τ = 0.05).
        let mut items = vec![(100.0, f64::INFINITY), (300.0, 3.0)];
        let tau = level_for(&mut items, 8.0).unwrap();
        assert!((tau - 0.05).abs() < 1e-15);
        let mut items = vec![(100.0, 1.0), (300.0, 3.0)];
        assert!(level_for(&mut items, 5.0).is_none());
        assert!(level_for(&mut items, 4.0).is_some());
    }

    #[test]
    fn water_fill_is_proportional_until_a_limit_binds() {
        let members = [member(0, 100.0, f64::INFINITY), member(1, 300.0, f64::INFINITY)];
        let mut out = [0.0; 2];
        water_fill(&members, 8.0, &mut out);
        assert!((out[0] - 2.0).abs() < 1e-12 && (out[1] - 6.0).abs() < 1e-12);
        let members = [member(0, 100.0, f64::INFINITY), member(1, 300.0, 3.0)];
        water_fill(&members, 8.0, &mut out);
        assert!((out[0] - 5.0).abs() < 1e-12 && (out[1] - 3.0).abs() < 1e-12);
    }

    /// The graph algorithm on a single node agrees with the closed form.
    #[test]
    fn graph_route_agrees_with_closed_form_on_two_linked_nodes() {
        // Two nodes joined both ways behave as one node.
        let discharge = vec![
            Super { rank: 1, node: 0, members: vec![member(0, 50.0, 2.0)], cap: 2.0 },
            Super {
                rank: 0,
                node: 0,
                members: vec![member(1, 100.0, f64::INFINITY)],
                cap: f64::INFINITY,
            },
            Super { rank: 0, node: 1, members: vec![member(2, 300.0, 4.0)], cap: 4.0 },
        ];
        let edges = [(0, 1, f64::INFINITY), (1, 0, f64::INFINITY)];
        let part = Part { nodes: 2, edges: &edges, discharge: &discharge, charge: &[] };
        let (mut x, mut y) = (vec![0.0; 3], vec![0.0; 3]);
        let mut stats = RouteStats::default();
        route(&part, &[-3.0, -7.0], 1e-9, &mut x, &mut y, &mut stats).unwrap();
        // Rank 1 gives its 2; the other 8 split 100:300 with the second
        // limited to 4.
        assert!((x[0] - 2.0).abs() < 1e-9, "{x:?}");
        assert!((x[1] - 4.0).abs() < 1e-9, "{x:?}");
        assert!((x[2] - 4.0).abs() < 1e-9, "{x:?}");
    }
}
