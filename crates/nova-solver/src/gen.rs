//! Deterministic problem generators for tests and benchmarks.
//!
//! Everything here is a pure function of its arguments: the random number
//! generator is local (SplitMix64) so results do not depend on any crate
//! version.

use crate::model::*;

/// SplitMix64. Small, fast, and stable across platforms.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Uniform in `[lo, hi)`.
    pub fn uniform(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
    /// Uniform integer in `lo..=hi`.
    pub fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() % (hi - lo + 1) as u64) as usize
    }
    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.range(0, items.len() - 1)]
    }
    /// One of `items`, exactly if `round`, otherwise scaled by a random
    /// factor so that no two values tie.
    pub fn nice(&mut self, round: bool, items: &[f64]) -> f64 {
        let v = self.pick(items);
        if round {
            v
        } else {
            v * self.uniform(0.6, 1.7)
        }
    }
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.range(0, i));
        }
    }
}

/// A small adversarial problem: a few resources, nodes, stores and processes
/// with every awkward feature turned on at random — empty and full stores,
/// zero demands, one-way and capacitated edges, resources with no store,
/// processes that both consume and produce, loops, activity limits, and
/// "nice" numbers that make ties and degenerate LPs common.
pub fn random_problem(seed: u64) -> Problem {
    let mut rng = Rng::new(seed);
    let mut b = Builder::new();
    // Half the problems use round numbers (ties everywhere), half do not.
    let round = rng.chance(0.5);

    let mut nodes_by_resource: Vec<Vec<NodeId>> = Vec::new();
    for r in 0..rng.range(1, 3) {
        let res = b.resource(&format!("R{r}"));
        let nodes: Vec<NodeId> = (0..rng.range(1, 3)).map(|_| b.node(res)).collect();
        for &from in &nodes {
            for &to in &nodes {
                if from != to && rng.chance(0.35) {
                    if rng.chance(0.8) {
                        b.edge(from, to);
                    } else {
                        let cap = rng.nice(round, &[0.5, 1.0, 3.0]);
                        b.edge_limited(from, to, cap);
                    }
                }
            }
        }
        for _ in 0..rng.range(0, 4) {
            let node = rng.pick(&nodes);
            let capacity = rng.nice(round, &[10.0, 100.0, 1000.0]);
            let fill = match rng.range(0, 6) {
                0 => 0.0,
                1 => 1.0,
                2 => 0.5,
                3 => 0.25,
                _ => rng.unit(),
            };
            let mut store = Store::new(capacity * fill, capacity).rank(rng.pick(&[0, 0, 0, 1, 2]));
            if rng.chance(0.5) {
                store = store.max_discharge(rng.nice(round, &[0.5, 1.0, 2.0, 5.0]));
            }
            if rng.chance(0.5) {
                store = store.max_charge(rng.nice(round, &[0.5, 1.0, 2.0, 5.0]));
            }
            b.store(node, store);
        }
        nodes_by_resource.push(nodes);
    }
    let all_nodes: Vec<NodeId> = nodes_by_resource.iter().flatten().copied().collect();

    let n_processes = rng.range(1, 7);
    let mut ids = Vec::new();
    for _ in 0..n_processes {
        let producer = rng.chance(0.35);
        let mut p = if producer {
            Process::producer(rng.range(0, 1) as i32)
        } else {
            Process::load(rng.range(0, 2) as i32)
        };
        let demand = if rng.chance(0.1) { 0.0 } else { rng.nice(round, &[0.5, 1.0, 2.0]) };
        p = p.demand(demand);
        let n_in = if producer { usize::from(rng.chance(0.4)) } else { rng.range(1, 2) };
        let n_out = if producer { rng.range(1, 2) } else { usize::from(rng.chance(0.25)) };
        let mut used: Vec<NodeId> = Vec::new();
        for k in 0..n_in + n_out {
            let node = rng.pick(&all_nodes);
            if used.contains(&node) {
                continue;
            }
            used.push(node);
            let rate = rng.nice(round, &[0.5, 1.0, 2.0, 3.0, 10.0]);
            p = if k < n_in { p.input(node, rate) } else { p.output(node, rate) };
        }
        ids.push(b.process(p));
    }
    if ids.len() >= 2 && rng.chance(0.25) {
        let mut members = ids.clone();
        rng.shuffle(&mut members);
        members.truncate(rng.range(2, 3.min(members.len())));
        let terms: Vec<(ProcessId, f64)> = members.iter().map(|&p| (p, 1.0)).collect();
        let max = rng.nice(round, &[0.5, 1.0, 2.0]);
        b.limit("limit", &terms, max);
    }
    b.build()
}

/// A problem in which every process is a pure consumer drawing on stores.
/// For such problems the spec's literal wording of invariant 5 is valid
/// (no process can supply or relieve another), so it can be tested as
/// written.
pub fn random_consumers(seed: u64) -> Problem {
    let mut rng = Rng::new(seed ^ 0xC0FFEE);
    let mut b = Builder::new();
    let mut all_nodes = Vec::new();
    for r in 0..rng.range(1, 3) {
        let res = b.resource(&format!("R{r}"));
        let nodes: Vec<NodeId> = (0..rng.range(1, 3)).map(|_| b.node(res)).collect();
        for w in nodes.windows(2) {
            if rng.chance(0.7) {
                b.edge(w[0], w[1]);
            }
        }
        for &n in &nodes {
            for _ in 0..rng.range(1, 2) {
                let cap = rng.pick(&[10.0, 100.0]);
                let mut s = Store::new(cap * rng.pick(&[0.0, 0.5, 1.0, 0.3]), cap);
                if rng.chance(0.7) {
                    s = s.max_discharge(rng.pick(&[0.5, 1.0, 2.0, 4.0]));
                }
                b.store(n, s);
            }
        }
        all_nodes.extend(nodes);
    }
    for _ in 0..rng.range(2, 8) {
        let mut p = Process::load(rng.range(0, 2) as i32).demand(rng.pick(&[0.5, 1.0, 2.0]));
        let mut used: Vec<NodeId> = Vec::new();
        for _ in 0..rng.range(1, 2) {
            let node = rng.pick(&all_nodes);
            if !used.contains(&node) {
                used.push(node);
                p = p.input(node, rng.pick(&[0.5, 1.0, 2.0, 3.0]));
            }
        }
        b.process(p);
    }
    b.build()
}

/// Drain rank from staging (spec §9 question 2): a tank that staging
/// discards earlier outranks a tank discarded later, and a tank that is
/// never discarded ranks last.
///
/// `event` is the position, in firing order, of the staging event at which
/// the tank leaves the vessel (0 is the first), or `None` if it never does;
/// `events` is the number of staging events.
pub fn drain_rank_from_staging(event: Option<usize>, events: usize) -> i32 {
    match event {
        Some(k) => -(k as i32),
        None => -(events as i32),
    }
}

/// A staged rocket of roughly `parts` parts.
///
/// - Propellants `LF` and `OX` have one node per stage core and one per
///   radial booster. Boosters feed their core one way (asparagus); with
///   probability one half an upper stage is marked as also feeding the stage
///   below (one-way edge across the decoupler).
/// - Staging fires from the bottom: stage `s` drops its boosters (event
///   `2s`), then its core (event `2s + 1`); the top core is never dropped.
///   Every tank's drain rank is [`drain_rank_from_staging`] of the event at
///   which it leaves.
/// - The two lowest stages are burning; upper engines have zero demand.
/// - `EC` and `MP` are vessel-wide: batteries, a probe core, reaction
///   wheels, lights, solar panels, a fuel cell fed from the top stage, and
///   alternators on the running engines.
pub fn staged_rocket(parts: usize, seed: u64) -> Problem {
    let mut rng = Rng::new(seed ^ 0x0052_0CE7);
    let mut b = Builder::new();
    let lf = b.resource("LiquidFuel");
    let ox = b.resource("Oxidizer");
    let ec = b.resource("ElectricCharge");
    let mp = b.resource("MonoPropellant");
    let bus = b.node_named(ec, "EC bus");
    let mp_bus = b.node_named(mp, "MP bus");

    let stages = (parts / 18).clamp(2, 8);
    let budget = parts.max(20);
    let mut used = 0usize;
    // Stage 0 is the lowest (burning first).
    let mut core_nodes: Vec<(NodeId, NodeId)> = Vec::new();
    let per_stage = (budget * 7 / 10) / stages;
    let events = 2 * (stages - 1);
    for st in 0..stages {
        let burning = st < 2;
        let core_rank =
            drain_rank_from_staging(if st + 1 < stages { Some(2 * st + 1) } else { None }, events);
        let booster_rank = drain_rank_from_staging(Some(2 * st), events);
        let nlf = b.node_named(lf, &format!("stage{st} core LF"));
        let nox = b.node_named(ox, &format!("stage{st} core OX"));
        core_nodes.push((nlf, nox));
        let size = 1.0 + (stages - st) as f64;
        let tanks = (per_stage / 6).clamp(1, 6);
        for t in 0..tanks {
            let cap = 400.0 * size * rng.pick(&[0.5, 1.0, 1.0, 2.0]);
            let fill = if burning { rng.uniform(0.2, 1.0) } else { 1.0 };
            b.store(nlf, Store::new(cap * 0.45 * fill, cap * 0.45).rank(core_rank).named(&format!("s{st}t{t}LF")));
            b.store(nox, Store::new(cap * 0.55 * fill, cap * 0.55).rank(core_rank).named(&format!("s{st}t{t}OX")));
            used += 1;
        }
        let engines = (per_stage / 8).clamp(1, 5);
        for e in 0..engines {
            let flow = 10.0 * size * rng.pick(&[0.5, 1.0, 2.0]);
            let throttle = if burning { 1.0 } else { 0.0 };
            b.process(
                Process::load(1)
                    .named(&format!("s{st}engine{e}"))
                    .demand(throttle)
                    .input(nlf, 0.9 * flow)
                    .input(nox, 1.1 * flow)
                    .output(bus, 0.05 * flow),
            );
            used += 1;
        }
        // Radial boosters, asparagus-fed into the core.
        let boosters = if st + 1 < stages { (per_stage / 5).min(6) } else { 0 };
        for k in 0..boosters {
            let blf = b.node_named(lf, &format!("stage{st} booster{k} LF"));
            let box_ = b.node_named(ox, &format!("stage{st} booster{k} OX"));
            b.edge(blf, nlf);
            b.edge(box_, nox);
            let cap = 300.0 * size;
            let fill = if burning { rng.uniform(0.0, 1.0) } else { 1.0 };
            let fill = if fill < 0.15 { 0.0 } else { fill };
            b.store(blf, Store::new(cap * 0.45 * fill, cap * 0.45).rank(booster_rank).max_discharge(40.0 * size));
            b.store(box_, Store::new(cap * 0.55 * fill, cap * 0.55).rank(booster_rank).max_discharge(50.0 * size));
            let flow = 8.0 * size;
            b.process(
                Process::load(1)
                    .named(&format!("s{st}booster{k}"))
                    .demand(if burning { 1.0 } else { 0.0 })
                    .input(blf, 0.9 * flow)
                    .input(box_, 1.1 * flow)
                    .output(bus, 0.05 * flow),
            );
            used += 3; // tank, engine, decoupler
        }
        used += 1; // stack decoupler
    }
    // Tanks marked as feeding the stage below.
    for st in 1..stages {
        if rng.chance(0.5) {
            b.edge(core_nodes[st].0, core_nodes[st - 1].0);
            b.edge(core_nodes[st].1, core_nodes[st - 1].1);
        }
    }

    // Vessel-wide systems share what is left of the part budget.
    let rest = budget.saturating_sub(used).max(8);
    b.process(Process::load(0).named("probe core").input(bus, 0.05));
    for i in 0..(rest / 8).max(1) {
        b.process(Process::load(1).named(&format!("reaction wheel {i}")).demand(rng.uniform(0.0, 1.0)).input(bus, 0.6));
    }
    for i in 0..(rest / 6).max(1) {
        b.process(Process::load(2).named(&format!("light {i}")).input(bus, 0.04));
    }
    for i in 0..(rest / 6).max(1) {
        let cap = rng.pick(&[100.0, 400.0, 1000.0]);
        b.store(bus, Store::new(cap * rng.uniform(0.0, 1.0), cap).max_rate(cap / 20.0).named(&format!("battery {i}")));
    }
    for i in 0..(rest / 8).max(1) {
        b.process(Process::producer(0).named(&format!("solar {i}")).demand(rng.uniform(0.0, 1.0)).output(bus, 1.6));
    }
    let top = core_nodes[stages - 1];
    b.process(
        Process::producer(1).named("fuel cell").input(top.0, 0.0016).input(top.1, 0.002).output(bus, 1.5),
    );
    for i in 0..(rest / 8).max(1) {
        b.store(mp_bus, Store::new(rng.uniform(1.0, 30.0), 30.0).named(&format!("monoprop {i}")));
    }
    for i in 0..(rest / 5).max(2) {
        b.process(Process::load(1).named(&format!("rcs {i}")).demand(rng.pick(&[0.0, 0.3, 1.0])).input(mp_bus, 0.2));
    }
    b.build()
}

/// A station of roughly `parts` parts: about a dozen vessel-wide resources,
/// several hundred processes, closed life-support loops, and heat, which has
/// no store and must balance exactly between the processes that make it and
/// the radiators that reject it.
///
/// `sunlight` scales solar output: 1 is full sun (surplus, batteries
/// charging), 0 is eclipse (batteries discharging against their rate limits,
/// loads shed by priority).
pub fn station(parts: usize, sunlight: f64, seed: u64) -> Problem {
    let mut rng = Rng::new(seed ^ 0x57A7_1011);
    let mut b = Builder::new();
    let names = [
        "ElectricCharge", "Oxygen", "CarbonDioxide", "Water", "WasteWater", "Food", "Waste",
        "Hydrogen", "Methane", "Heat", "MonoPropellant", "Xenon",
    ];
    let n: Vec<NodeId> = names
        .iter()
        .map(|name| {
            let r = b.resource(name);
            b.node_named(r, &format!("{name} bus"))
        })
        .collect();
    let (ec, o2, co2, h2o, ww, food, waste, h2, ch4, heat, mp, xe) =
        (n[0], n[1], n[2], n[3], n[4], n[5], n[6], n[7], n[8], n[9], n[10], n[11]);
    let k = |per_thousand: usize| (parts * per_thousand / 1000).max(1);

    // Stores: about 45% of parts.
    for i in 0..k(200) {
        let cap = rng.pick(&[100.0, 400.0, 1000.0, 4000.0]);
        let fill = match rng.range(0, 9) {
            0 => 0.0,
            1 => 1.0,
            _ => rng.uniform(0.05, 0.95),
        };
        b.store(ec, Store::new(cap * fill, cap).max_rate(cap / rng.pick(&[10.0, 20.0, 40.0])).named(&format!("battery {i}")));
    }
    let tank = |b: &mut Builder, rng: &mut Rng, node: NodeId, name: &str, count: usize, cap: f64| {
        for i in 0..count {
            let fill = match rng.range(0, 7) {
                0 => 0.0,
                1 => 1.0,
                _ => rng.uniform(0.1, 0.9),
            };
            let rank = if rng.chance(0.2) { 1 } else { 0 };
            b.store(node, Store::new(cap * fill, cap).rank(rank).named(&format!("{name} {i}")));
        }
    };
    tank(&mut b, &mut rng, o2, "oxygen tank", k(30), 500.0);
    tank(&mut b, &mut rng, co2, "CO2 tank", k(20), 300.0);
    tank(&mut b, &mut rng, h2o, "water tank", k(30), 400.0);
    tank(&mut b, &mut rng, ww, "waste water tank", k(20), 400.0);
    tank(&mut b, &mut rng, food, "food locker", k(30), 300.0);
    tank(&mut b, &mut rng, waste, "waste bin", k(20), 300.0);
    tank(&mut b, &mut rng, h2, "hydrogen tank", k(25), 2000.0);
    tank(&mut b, &mut rng, ch4, "methane tank", k(15), 1000.0);
    tank(&mut b, &mut rng, mp, "monoprop tank", k(40), 750.0);
    tank(&mut b, &mut rng, xe, "xenon tank", k(20), 700.0);

    // Processes: about 35% of parts.
    for i in 0..k(25) {
        b.process(
            Process::load(0)
                .named(&format!("crew {i}"))
                .input(o2, 0.010)
                .input(food, 0.004)
                .input(h2o, 0.003)
                .output(co2, 0.009)
                .output(waste, 0.003)
                .output(ww, 0.003),
        );
    }
    for i in 0..k(8) {
        b.process(Process::load(0).named(&format!("command pod {i}")).input(ec, 0.2));
    }
    for i in 0..k(10) {
        b.process(
            Process::load(1)
                .named(&format!("scrubber {i}"))
                .demand(rng.pick(&[1.0, 1.0, 0.5]))
                .input(co2, 0.03)
                .input(ec, 2.0)
                .output(o2, 0.025)
                .output(heat, 0.5),
        );
    }
    for i in 0..k(8) {
        b.process(
            Process::load(1)
                .named(&format!("water recycler {i}"))
                .input(ww, 0.012)
                .input(ec, 1.5)
                .output(h2o, 0.011),
        );
    }
    for i in 0..k(6) {
        b.process(
            Process::load(2)
                .named(&format!("electrolyser {i}"))
                .demand(rng.pick(&[0.0, 1.0, 1.0]))
                .input(h2o, 0.02)
                .input(ec, 6.0)
                .output(h2, 0.02)
                .output(o2, 0.01)
                .output(heat, 1.0),
        );
    }
    for i in 0..k(4) {
        b.process(
            Process::load(2)
                .named(&format!("sabatier {i}"))
                .input(co2, 0.02)
                .input(h2, 0.04)
                .input(ec, 1.0)
                .output(ch4, 0.02)
                .output(h2o, 0.02),
        );
    }
    for i in 0..k(8) {
        b.process(
            Process::load(2)
                .named(&format!("greenhouse {i}"))
                .input(co2, 0.004)
                .input(h2o, 0.002)
                .input(waste, 0.001)
                .input(ec, 4.0)
                .output(food, 0.003)
                .output(o2, 0.003),
        );
    }
    for i in 0..k(15) {
        b.process(
            Process::load(1).named(&format!("reaction wheel {i}")).demand(rng.uniform(0.0, 1.0)).input(ec, 0.8),
        );
    }
    for i in 0..k(10) {
        b.process(Process::load(1).named(&format!("cryocooler {i}")).input(ec, 3.0).output(heat, 0.6));
    }
    for i in 0..k(12) {
        b.process(
            Process::load(2)
                .named(&format!("lab {i}"))
                .demand(rng.pick(&[0.0, 1.0, 1.0, 1.0]))
                .input(ec, 5.0)
                .output(heat, 2.5),
        );
    }
    for i in 0..k(10) {
        b.process(Process::load(2).named(&format!("antenna {i}")).demand(rng.uniform(0.0, 1.0)).input(ec, 6.0));
    }
    for i in 0..k(6) {
        b.process(
            Process::load(2).named(&format!("ion thruster {i}")).demand(rng.pick(&[0.0, 0.0, 1.0])).input(ec, 9.0).input(xe, 0.05),
        );
    }
    for i in 0..k(30) {
        b.process(
            Process::load(2).named(&format!("rcs {i}")).demand(rng.pick(&[0.0, 0.0, 0.2, 1.0])).input(mp, 0.3),
        );
    }
    for i in 0..k(60) {
        b.process(Process::load(3).named(&format!("light {i}")).input(ec, rng.pick(&[0.02, 0.04, 0.1])));
    }
    // Radiators reject heat; there is no heat store, so they run exactly as
    // hard as heat is produced, and heat producers cannot outrun them.
    for i in 0..k(40) {
        b.process(
            Process::load(3).named(&format!("radiator {i}")).input(heat, rng.pick(&[0.5, 1.0, 2.0])).input(ec, 0.05),
        );
    }
    for i in 0..k(70) {
        let exposure = rng.uniform(0.3, 1.0) * sunlight;
        b.process(Process::producer(0).named(&format!("solar array {i}")).demand(exposure).output(ec, rng.pick(&[1.6, 6.0, 24.0])));
    }
    for i in 0..k(6) {
        b.process(Process::producer(0).named(&format!("rtg {i}")).output(ec, 0.75).output(heat, 0.1));
    }
    for i in 0..k(8) {
        b.process(
            Process::producer(1)
                .named(&format!("fuel cell {i}"))
                .demand(rng.pick(&[0.0, 1.0]))
                .input(h2, 0.02)
                .input(o2, 0.01)
                .output(ec, 18.0)
                .output(h2o, 0.018),
        );
    }
    b.build()
}

/// `vessels` vessels coupled only by comms (spec §5).
///
/// Vessel 0 is the hub. Every other vessel relays through a parent chosen at
/// random among lower-numbered vessels, so links form a tree. Each vessel has
/// its own power bus, battery, solar panel and base load. A transmission is
/// one process drawing transmit power on every vessel along its path; every
/// link has a capacity shared by the transmissions routed over it.
pub fn comms_network(vessels: usize, seed: u64) -> Problem {
    let mut rng = Rng::new(seed ^ 0xC0_4455);
    let mut b = Builder::new();
    let ec = b.resource("ElectricCharge");
    let vessels = vessels.max(2);
    let buses: Vec<NodeId> = (0..vessels).map(|v| b.node_named(ec, &format!("vessel{v} EC"))).collect();
    let mut parent = vec![0usize; vessels];
    for (v, p) in parent.iter_mut().enumerate().skip(1) {
        *p = rng.range(0, v - 1);
    }
    for (v, &bus) in buses.iter().enumerate() {
        let lit = rng.chance(0.6);
        let cap = rng.pick(&[200.0, 1000.0]);
        let level = if rng.chance(0.15) { 0.0 } else { cap * rng.uniform(0.1, 1.0) };
        b.store(bus, Store::new(level, cap).max_rate(rng.pick(&[2.0, 5.0, 20.0])).named(&format!("vessel{v} battery")));
        b.process(
            Process::producer(0)
                .named(&format!("vessel{v} solar"))
                .demand(if lit { rng.uniform(0.3, 1.0) } else { 0.0 })
                .output(bus, rng.pick(&[3.0, 8.0])),
        );
        b.process(Process::load(0).named(&format!("vessel{v} avionics")).input(bus, rng.pick(&[0.5, 1.0, 2.0])));
        b.process(Process::load(2).named(&format!("vessel{v} heater")).input(bus, rng.pick(&[1.0, 3.0])));
    }
    // Transmissions and the links they load.
    let mut on_link: Vec<Vec<(ProcessId, f64)>> = vec![Vec::new(); vessels];
    for v in 1..vessels {
        for j in 0..rng.range(1, 2) {
            let data_rate = rng.pick(&[1.0, 2.0, 5.0]);
            let mut p = Process::load(1).named(&format!("vessel{v} transmission {j}"));
            let mut hop = v;
            let mut path = Vec::new();
            while hop != 0 {
                p = p.input(buses[hop], data_rate * rng.pick(&[0.5, 1.0, 1.5]));
                path.push(hop);
                hop = parent[hop];
            }
            let id = b.process(p);
            for hop in path {
                on_link[hop].push((id, data_rate));
            }
        }
    }
    for v in 1..vessels {
        let load: f64 = on_link[v].iter().map(|t| t.1).sum();
        let capacity = if rng.chance(0.4) { load * rng.uniform(0.3, 0.9) } else { load * 2.0 };
        b.limit(&format!("link {v}->{}", parent[v]), &on_link[v], capacity);
    }
    b.build()
}

/// A small problem that is mostly graph: one or two resources of three to
/// seven nodes each with many one-way and capacitated edges, several stores
/// per node in up to four ranks with rate limits, and loads and producers
/// scattered over the nodes. Where [`random_problem`] stresses every feature
/// a little, this stresses routing, drain rank and the split across nodes.
pub fn random_network(seed: u64) -> Problem {
    let mut rng = Rng::new(seed ^ 0x6E65_7477);
    let mut b = Builder::new();
    let round = rng.chance(0.5);
    let mut all_nodes: Vec<NodeId> = Vec::new();
    for r in 0..rng.range(1, 2) {
        let res = b.resource(&format!("R{r}"));
        let nodes: Vec<NodeId> = (0..rng.range(3, 7)).map(|_| b.node(res)).collect();
        // A forest (as staging gives) or an arbitrary graph.
        let forest = rng.chance(0.5);
        for (i, &from) in nodes.iter().enumerate() {
            if forest {
                if i > 0 && rng.chance(0.85) {
                    let to = nodes[rng.range(0, i - 1)];
                    if rng.chance(0.8) {
                        b.edge(from, to);
                    } else {
                        b.edge_limited(from, to, rng.nice(round, &[0.5, 1.0, 3.0]));
                    }
                }
            } else {
                for &to in &nodes {
                    if from != to && rng.chance(0.3) {
                        if rng.chance(0.7) {
                            b.edge(from, to);
                        } else {
                            b.edge_limited(from, to, rng.nice(round, &[0.5, 1.0, 3.0]));
                        }
                    }
                }
            }
        }
        for &node in &nodes {
            for _ in 0..rng.range(0, 3) {
                let capacity = rng.nice(round, &[10.0, 100.0, 1000.0]);
                let fill = match rng.range(0, 7) {
                    0 | 1 => 0.0,
                    2 => 1.0,
                    3 => 0.5,
                    _ => rng.unit(),
                };
                let mut store =
                    Store::new(capacity * fill, capacity).rank(rng.pick(&[0, 0, 1, 2, 3]));
                if rng.chance(0.7) {
                    store = store.max_discharge(rng.nice(round, &[0.5, 1.0, 2.0, 5.0]));
                }
                if rng.chance(0.7) {
                    store = store.max_charge(rng.nice(round, &[0.5, 1.0, 2.0, 5.0]));
                }
                b.store(node, store);
            }
        }
        all_nodes.extend(nodes);
    }
    for _ in 0..rng.range(2, 9) {
        let producer = rng.chance(0.3);
        let mut p = if producer {
            Process::producer(rng.range(0, 1) as i32)
        } else {
            Process::load(rng.range(0, 1) as i32)
        };
        p = p.demand(rng.nice(round, &[0.5, 1.0, 2.0]));
        let ports = if rng.chance(0.25) { 2 } else { 1 };
        let mut used: Vec<NodeId> = Vec::new();
        for k in 0..ports {
            let node = rng.pick(&all_nodes);
            if used.contains(&node) {
                continue;
            }
            used.push(node);
            let rate = rng.nice(round, &[0.5, 1.0, 2.0, 3.0, 10.0]);
            // A producer's first port is an output, a load's an input; a
            // second port goes the other way (a converter).
            p = if (k == 0) == producer { p.output(node, rate) } else { p.input(node, rate) };
        }
        b.process(p);
    }
    b.build()
}
