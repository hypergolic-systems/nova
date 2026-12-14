//! The static resource-flow problem of `specs/solver-spec.md` §3 and §5, as
//! plain data, plus the [`Solution`] type every solver returns.
//!
//! ## How this model relates to the spec
//!
//! The spec writes reach as a relation between processes and stores and gives
//! one flow variable per reachable pair. That form has two gaps (see the
//! crate-level notes): it does not say which producers can feed which
//! consumers directly, and it needs a number of variables quadratic in vessel
//! size for vessel-wide resources. This model states reach as a small directed
//! graph instead:
//!
//! - a [`Node`] is a junction for one resource. It stores nothing; what flows
//!   in flows out;
//! - a [`Store`] sits on one node;
//! - each input or output of a [`Process`] (a [`Port`]) sits on one node;
//! - an [`Edge`] lets the resource move from one node to another, one way,
//!   optionally with a capacity.
//!
//! Process `p` reaches store `s` exactly when there is a directed path between
//! their nodes. A vessel-wide resource is one node. A staging tree is one node
//! per stage with one-way edges. An arbitrary process-to-store relation is
//! expressible by giving every store and port its own node and adding one edge
//! per pair. A process whose ports sit on nodes of several vessels is a
//! cross-vessel process (§5).
//!
//! Units are whatever the caller uses, as long as each resource is consistent:
//! levels and capacities in units, rates in units per second.

use std::fmt;

macro_rules! id_type {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(pub usize);
        impl $name {
            pub fn index(self) -> usize {
                self.0
            }
        }
    };
}

id_type!(
    /// Index of a resource in [`Problem::resources`].
    ResourceId
);
id_type!(
    /// Index of a node in [`Problem::nodes`].
    NodeId
);
id_type!(
    /// Index of an edge in [`Problem::edges`].
    EdgeId
);
id_type!(
    /// Index of a store in [`Problem::stores`].
    StoreId
);
id_type!(
    /// Index of a process in [`Problem::processes`].
    ProcessId
);
id_type!(
    /// Index of an activity limit in [`Problem::limits`].
    LimitId
);

/// A conserved quantity.
#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub name: String,
}

/// A junction for one resource. Conservation holds at every node.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub resource: ResourceId,
    pub name: String,
}

/// A one-way connection between two nodes of the same resource.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: NodeId,
    pub to: NodeId,
    /// Maximum flow, units per second. `f64::INFINITY` for none.
    pub capacity: f64,
}

/// A tank, battery or buffer (spec §3.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Store {
    pub name: String,
    pub node: NodeId,
    pub level: f64,
    pub capacity: f64,
    /// Units per second; `f64::INFINITY` for unbounded.
    pub max_discharge: f64,
    /// Units per second; `f64::INFINITY` for unbounded.
    pub max_charge: f64,
    /// Higher ranks are discharged first, and charged last.
    pub drain_rank: i32,
    /// A vent: somewhere a discardable output can always go (spec §3.4).
    /// Statically it is an empty store that cannot discharge and is charged
    /// after every other store ([`Store::vent`]); the solvers need no special
    /// case. The flag tells the time layer ([`crate::sim`]) that what it
    /// takes is gone: its level stays at zero and it never fills.
    pub vent: bool,
}

impl Store {
    /// A store with the given level and capacity, unbounded rates, rank 0.
    /// The node is assigned by [`Builder::store`].
    pub fn new(level: f64, capacity: f64) -> Self {
        Store {
            name: String::new(),
            node: NodeId(usize::MAX),
            level,
            capacity,
            max_discharge: f64::INFINITY,
            max_charge: f64::INFINITY,
            drain_rank: 0,
            vent: false,
        }
    }
    /// A vent (spec §3.4, "may be discarded"): takes any amount, gives
    /// nothing back, and is used only for what no other store or consumer
    /// can take (drain rank `i32::MAX`, so it is charged last).
    pub fn vent() -> Self {
        Store {
            name: String::new(),
            node: NodeId(usize::MAX),
            level: 0.0,
            capacity: 1.0,
            max_discharge: 0.0,
            max_charge: f64::INFINITY,
            drain_rank: i32::MAX,
            vent: true,
        }
    }
    pub fn named(mut self, name: &str) -> Self {
        self.name = name.to_string();
        self
    }
    pub fn max_discharge(mut self, rate: f64) -> Self {
        self.max_discharge = rate;
        self
    }
    pub fn max_charge(mut self, rate: f64) -> Self {
        self.max_charge = rate;
        self
    }
    /// Sets both rate limits.
    pub fn max_rate(mut self, rate: f64) -> Self {
        self.max_discharge = rate;
        self.max_charge = rate;
        self
    }
    pub fn rank(mut self, drain_rank: i32) -> Self {
        self.drain_rank = drain_rank;
        self
    }
    /// Spec §3.3 item 4, decided exactly (§6.2): no tolerance.
    pub fn can_discharge(&self) -> bool {
        self.level > 0.0 && self.max_discharge > 0.0
    }
    /// Spec §3.3 item 4, decided exactly (§6.2): no tolerance.
    pub fn can_charge(&self) -> bool {
        self.level < self.capacity && self.max_charge > 0.0
    }
    pub fn free(&self) -> f64 {
        self.capacity - self.level
    }
}

/// One input or output of a process: `rate` units per second per unit of
/// activity, exchanged at `node`.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub node: NodeId,
    pub rate: f64,
}

/// Where a process sits in the lexicographic order of spec §4.
///
/// The spec gives every process a priority class and speaks separately of
/// "producers" that are curtailed in an order (R3). It does not say how to
/// tell the two apart for a process that both consumes and produces. Here the
/// caller says so explicitly.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    /// Wanted for its own sake: R1 and R2 apply. Lower `class` is more
    /// important (class 0 is served first).
    Load { class: i32 },
    /// Wanted only as far as its output has somewhere to go: R3 applies.
    /// Producers are served after every load class. Higher `curtail_rank` is
    /// curtailed first.
    Producer { curtail_rank: i32 },
}

/// An engine, fuel cell, solar array, transmission, … (spec §3.1).
#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub name: String,
    /// The activity wanted now. Activity is bounded by `0 ≤ a ≤ demand`.
    pub demand: f64,
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    pub role: Role,
}

impl Process {
    /// A load in the given priority class (0 is the most important) with
    /// demand 1.
    pub fn load(class: i32) -> Self {
        Process {
            name: String::new(),
            demand: 1.0,
            inputs: Vec::new(),
            outputs: Vec::new(),
            role: Role::Load { class },
        }
    }
    /// A producer with the given curtail rank (higher is curtailed first) and
    /// demand 1.
    pub fn producer(curtail_rank: i32) -> Self {
        Process {
            name: String::new(),
            demand: 1.0,
            inputs: Vec::new(),
            outputs: Vec::new(),
            role: Role::Producer { curtail_rank },
        }
    }
    pub fn named(mut self, name: &str) -> Self {
        self.name = name.to_string();
        self
    }
    pub fn demand(mut self, demand: f64) -> Self {
        self.demand = demand;
        self
    }
    /// Consumes `rate` per unit activity at `node`.
    pub fn input(mut self, node: NodeId, rate: f64) -> Self {
        self.inputs.push(Port { node, rate });
        self
    }
    /// Produces `rate` per unit activity at `node`.
    pub fn output(mut self, node: NodeId, rate: f64) -> Self {
        self.outputs.push(Port { node, rate });
        self
    }
    /// Net production per unit activity at each node this process touches
    /// (outputs positive, inputs negative), with duplicate nodes merged and
    /// in ascending node order.
    pub fn net_by_node(&self) -> Vec<(NodeId, f64)> {
        let mut v: Vec<(NodeId, f64)> = Vec::new();
        for (sign, ports) in [(-1.0, &self.inputs), (1.0, &self.outputs)] {
            for p in ports.iter() {
                match v.iter_mut().find(|(n, _)| *n == p.node) {
                    Some(e) => e.1 += sign * p.rate,
                    None => v.push((p.node, sign * p.rate)),
                }
            }
        }
        v.sort_by_key(|(n, _)| *n);
        v
    }
}

/// A linear limit on activities: `Σ coefficient × activity ≤ max`. This is
/// the "link capacity" of spec §5: for a link, the terms are the data rates of
/// the transmissions routed over it.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub name: String,
    pub terms: Vec<(ProcessId, f64)>,
    pub max: f64,
}

/// A complete static problem. Build one with [`Builder`].
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Problem {
    pub resources: Vec<Resource>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub stores: Vec<Store>,
    pub processes: Vec<Process>,
    pub limits: Vec<Limit>,
}

/// Why a [`Problem`] is not well formed.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelError(pub String);

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid problem: {}", self.0)
    }
}
impl std::error::Error for ModelError {}

/// Incremental construction of a [`Problem`].
///
/// ```
/// use nova_solver::{Builder, Process, Store};
/// let mut b = Builder::new();
/// let ec = b.resource("EC");
/// let bus = b.node(ec);
/// let battery = b.store(bus, Store::new(500.0, 1000.0).max_rate(50.0));
/// let panel = b.process(Process::producer(0).output(bus, 30.0));
/// let lamp = b.process(Process::load(0).input(bus, 20.0));
/// let problem = b.build();
/// # let _ = (battery, panel, lamp, problem);
/// ```
#[derive(Clone, Debug, Default)]
pub struct Builder {
    p: Problem,
}

impl Builder {
    pub fn new() -> Self {
        Builder::default()
    }
    pub fn resource(&mut self, name: &str) -> ResourceId {
        self.p.resources.push(Resource { name: name.to_string() });
        ResourceId(self.p.resources.len() - 1)
    }
    /// A junction for `resource`. A vessel-wide resource needs exactly one.
    pub fn node(&mut self, resource: ResourceId) -> NodeId {
        let name = format!("{}#{}", self.p.resources[resource.0].name, self.p.nodes.len());
        self.node_named(resource, &name)
    }
    pub fn node_named(&mut self, resource: ResourceId, name: &str) -> NodeId {
        self.p.nodes.push(Node { resource, name: name.to_string() });
        NodeId(self.p.nodes.len() - 1)
    }
    /// One-way, unlimited: the resource may move from `from` to `to`.
    pub fn edge(&mut self, from: NodeId, to: NodeId) -> EdgeId {
        self.edge_limited(from, to, f64::INFINITY)
    }
    /// One-way with a maximum rate.
    pub fn edge_limited(&mut self, from: NodeId, to: NodeId, capacity: f64) -> EdgeId {
        self.p.edges.push(Edge { from, to, capacity });
        EdgeId(self.p.edges.len() - 1)
    }
    /// Two-way, unlimited.
    pub fn link(&mut self, a: NodeId, b: NodeId) {
        self.edge(a, b);
        self.edge(b, a);
    }
    pub fn store(&mut self, node: NodeId, mut store: Store) -> StoreId {
        store.node = node;
        if store.name.is_empty() {
            store.name = format!("store{}", self.p.stores.len());
        }
        self.p.stores.push(store);
        StoreId(self.p.stores.len() - 1)
    }
    pub fn process(&mut self, mut process: Process) -> ProcessId {
        if process.name.is_empty() {
            process.name = format!("process{}", self.p.processes.len());
        }
        self.p.processes.push(process);
        ProcessId(self.p.processes.len() - 1)
    }
    /// `Σ coefficient × activity ≤ max`.
    pub fn limit(&mut self, name: &str, terms: &[(ProcessId, f64)], max: f64) -> LimitId {
        self.p.limits.push(Limit { name: name.to_string(), terms: terms.to_vec(), max });
        LimitId(self.p.limits.len() - 1)
    }
    /// A vent on `node`: every output delivered to `node` (or to a node that
    /// can send to it) becomes discardable. Cheap: the node stays a single
    /// junction. Use [`Builder::vented_port`] when only one output of several
    /// on a node may be discarded.
    pub fn vent(&mut self, node: NodeId) -> StoreId {
        let name = format!("vent@{}", self.p.nodes[node.0].name);
        self.store(node, Store::vent().named(&name))
    }
    /// A private junction that feeds `node` one way and has its own vent.
    /// An output attached to the returned node is "may be discarded" (spec
    /// §3.4): it goes to `node` as far as anything there can take it and
    /// overboard otherwise, and never throttles its process. Other outputs
    /// on `node` are unaffected (they still "must be absorbed").
    pub fn vented_port(&mut self, node: NodeId) -> NodeId {
        let resource = self.p.nodes[node.0].resource;
        let name = format!("{} (discardable)", self.p.nodes[node.0].name);
        let private = self.node_named(resource, &name);
        self.edge(private, node);
        self.vent(private);
        private
    }
    /// Access to what has been built so far.
    pub fn problem(&self) -> &Problem {
        &self.p
    }
    pub fn try_build(self) -> Result<Problem, ModelError> {
        self.p.validate()?;
        Ok(self.p)
    }
    /// Panics on an invalid problem. Use [`Builder::try_build`] to handle it.
    pub fn build(self) -> Problem {
        match self.try_build() {
            Ok(p) => p,
            Err(e) => panic!("{e}"),
        }
    }
}

impl Problem {
    pub fn builder() -> Builder {
        Builder::new()
    }

    pub fn validate(&self) -> Result<(), ModelError> {
        let err = |s: String| Err(ModelError(s));
        for (i, n) in self.nodes.iter().enumerate() {
            if n.resource.0 >= self.resources.len() {
                return err(format!("node {i} names a missing resource"));
            }
        }
        for (i, e) in self.edges.iter().enumerate() {
            if e.from.0 >= self.nodes.len() || e.to.0 >= self.nodes.len() {
                return err(format!("edge {i} names a missing node"));
            }
            if self.nodes[e.from.0].resource != self.nodes[e.to.0].resource {
                return err(format!("edge {i} joins nodes of different resources"));
            }
            if e.from == e.to {
                return err(format!("edge {i} is a self-loop"));
            }
            if !(e.capacity >= 0.0) {
                return err(format!("edge {i} has capacity {}", e.capacity));
            }
        }
        for (i, s) in self.stores.iter().enumerate() {
            let name = &s.name;
            if s.node.0 >= self.nodes.len() {
                return err(format!("store {i} ({name}) names a missing node"));
            }
            if !(s.capacity.is_finite() && s.capacity >= 0.0) {
                return err(format!("store {i} ({name}) has capacity {}", s.capacity));
            }
            if !(s.level >= 0.0 && s.level <= s.capacity) {
                return err(format!(
                    "store {i} ({name}) has level {} outside [0, {}]",
                    s.level, s.capacity
                ));
            }
            if !(s.max_discharge >= 0.0) || !(s.max_charge >= 0.0) {
                return err(format!("store {i} ({name}) has a negative or NaN rate limit"));
            }
            if s.vent && !(s.level == 0.0 && s.capacity > 0.0 && s.max_discharge == 0.0) {
                return err(format!(
                    "store {i} ({name}) is a vent but is not empty with no discharge"
                ));
            }
        }
        for (i, p) in self.processes.iter().enumerate() {
            let name = &p.name;
            if !(p.demand.is_finite() && p.demand >= 0.0) {
                return err(format!("process {i} ({name}) has demand {}", p.demand));
            }
            for port in p.inputs.iter().chain(p.outputs.iter()) {
                if port.node.0 >= self.nodes.len() {
                    return err(format!("process {i} ({name}) names a missing node"));
                }
                if !(port.rate.is_finite() && port.rate > 0.0) {
                    return err(format!("process {i} ({name}) has port rate {}", port.rate));
                }
            }
        }
        for (i, l) in self.limits.iter().enumerate() {
            if !(l.max >= 0.0) {
                return err(format!("limit {i} ({}) has max {}", l.name, l.max));
            }
            for (p, c) in &l.terms {
                if p.0 >= self.processes.len() {
                    return err(format!("limit {i} ({}) names a missing process", l.name));
                }
                if !(c.is_finite() && *c >= 0.0) {
                    return err(format!("limit {i} ({}) has coefficient {c}", l.name));
                }
            }
        }
        Ok(())
    }

    pub fn resource_of_node(&self, node: NodeId) -> ResourceId {
        self.nodes[node.0].resource
    }
    pub fn resource_of_store(&self, store: StoreId) -> ResourceId {
        self.nodes[self.stores[store.0].node.0].resource
    }

    /// The lexicographic order of spec §4 as this crate reads it: load
    /// classes in ascending class number, then producers in ascending curtail
    /// rank. Each inner list is one group that is max-min fair internally.
    /// Processes with zero demand are in no stage.
    pub fn stages(&self) -> Vec<Vec<ProcessId>> {
        let mut keyed: Vec<(Role, ProcessId)> = self
            .processes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.demand > 0.0)
            .map(|(i, p)| (p.role, ProcessId(i)))
            .collect();
        // `Role` orders every `Load` before every `Producer`, then by number.
        keyed.sort();
        let mut out: Vec<Vec<ProcessId>> = Vec::new();
        let mut last: Option<Role> = None;
        for (role, id) in keyed {
            if last != Some(role) {
                out.push(Vec::new());
                last = Some(role);
            }
            out.last_mut().unwrap().push(id);
        }
        out
    }

    /// For each node, whether resource leaving `from` can arrive there
    /// (including `from` itself). Edges of zero capacity do not count.
    pub fn reachable_from(&self, from: NodeId) -> Vec<bool> {
        let mut seen = vec![false; self.nodes.len()];
        let mut stack = vec![from];
        seen[from.0] = true;
        while let Some(n) = stack.pop() {
            for e in &self.edges {
                if e.from == n && e.capacity > 0.0 && !seen[e.to.0] {
                    seen[e.to.0] = true;
                    stack.push(e.to);
                }
            }
        }
        seen
    }

    /// The largest flow any single port asks for at full demand, per
    /// resource. This is the natural unit of flow for a resource and the
    /// basis of every tolerance in this crate (see `oracle` docs). A resource
    /// no active process touches gets 1.
    pub fn flow_scales(&self) -> Vec<f64> {
        let mut scale = vec![0.0f64; self.resources.len()];
        for p in &self.processes {
            for port in p.inputs.iter().chain(p.outputs.iter()) {
                let r = self.nodes[port.node.0].resource.0;
                scale[r] = scale[r].max(port.rate * p.demand);
            }
        }
        for s in scale.iter_mut() {
            if !(*s > 0.0) {
                *s = 1.0;
            }
        }
        scale
    }

    /// The same problem with one resource measured in a unit `factor` times
    /// smaller (so every amount and rate of it is multiplied by `factor`).
    /// Used for invariant 11.
    pub fn rescaled(&self, resource: ResourceId, factor: f64) -> Problem {
        let mut q = self.clone();
        let on = |n: NodeId| self.nodes[n.0].resource == resource;
        for e in q.edges.iter_mut() {
            if on(e.from) {
                e.capacity *= factor;
            }
        }
        for s in q.stores.iter_mut() {
            if on(s.node) {
                s.level *= factor;
                s.capacity *= factor;
                s.max_discharge *= factor;
                s.max_charge *= factor;
            }
        }
        for p in q.processes.iter_mut() {
            for port in p.inputs.iter_mut().chain(p.outputs.iter_mut()) {
                if on(port.node) {
                    port.rate *= factor;
                }
            }
        }
        q
    }

    /// The same problem with every entity list shuffled. Returns the shuffled
    /// problem and the maps needed to carry a solution back. Used for
    /// invariant 10.
    pub fn permuted(&self, seed: u64) -> (Problem, Permutation) {
        let mut rng = crate::gen::Rng::new(seed);
        let mut perm = |n: usize| -> Vec<usize> {
            // new_index_of[old]
            let mut order: Vec<usize> = (0..n).collect();
            rng.shuffle(&mut order);
            let mut new_of = vec![0; n];
            for (new, &old) in order.iter().enumerate() {
                new_of[old] = new;
            }
            new_of
        };
        let r = perm(self.resources.len());
        let n = perm(self.nodes.len());
        let e = perm(self.edges.len());
        let s = perm(self.stores.len());
        let p = perm(self.processes.len());
        let l = perm(self.limits.len());
        fn place<T: Clone>(items: &[T], new_of: &[usize]) -> Vec<T> {
            let mut out: Vec<Option<T>> = vec![None; items.len()];
            for (old, item) in items.iter().enumerate() {
                out[new_of[old]] = Some(item.clone());
            }
            out.into_iter().map(|x| x.unwrap()).collect()
        }
        let mut q = Problem {
            resources: place(&self.resources, &r),
            nodes: place(&self.nodes, &n),
            edges: place(&self.edges, &e),
            stores: place(&self.stores, &s),
            processes: place(&self.processes, &p),
            limits: place(&self.limits, &l),
        };
        for node in q.nodes.iter_mut() {
            node.resource = ResourceId(r[node.resource.0]);
        }
        for edge in q.edges.iter_mut() {
            edge.from = NodeId(n[edge.from.0]);
            edge.to = NodeId(n[edge.to.0]);
        }
        for store in q.stores.iter_mut() {
            store.node = NodeId(n[store.node.0]);
        }
        for (i, process) in q.processes.iter_mut().enumerate() {
            for port in process.inputs.iter_mut().chain(process.outputs.iter_mut()) {
                port.node = NodeId(n[port.node.0]);
            }
            // Port order within a process is also "order added".
            if i % 2 == 0 {
                process.inputs.reverse();
                process.outputs.reverse();
            }
        }
        for limit in q.limits.iter_mut() {
            for t in limit.terms.iter_mut() {
                t.0 = ProcessId(p[t.0 .0]);
            }
            limit.terms.reverse();
        }
        (q, Permutation { store: s, process: p, edge: e })
    }
}

/// Maps from indices in an original problem to indices in its permutation.
#[derive(Clone, Debug)]
pub struct Permutation {
    pub store: Vec<usize>,
    pub process: Vec<usize>,
    pub edge: Vec<usize>,
}

impl Permutation {
    /// Re-express a solution of the permuted problem in the original order.
    pub fn restore(&self, permuted: &Solution) -> Solution {
        Solution {
            activity: self.process.iter().map(|&i| permuted.activity[i]).collect(),
            discharge: self.store.iter().map(|&i| permuted.discharge[i]).collect(),
            charge: self.store.iter().map(|&i| permuted.charge[i]).collect(),
            edge_flow: permuted
                .edge_flow
                .as_ref()
                .map(|f| self.edge.iter().map(|&i| f[i]).collect()),
        }
    }
}

/// What a solver returns. Indexed like the problem's lists.
///
/// The spec's uniqueness claim covers `activity`, `discharge` and `charge`.
/// `edge_flow` is one routing that realises them; it is not unique and a
/// solver need not report it.
#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    /// Activity of each process, `0 ≤ a ≤ demand`.
    pub activity: Vec<f64>,
    /// Rate leaving each store, ≥ 0.
    pub discharge: Vec<f64>,
    /// Rate entering each store, ≥ 0.
    pub charge: Vec<f64>,
    /// Flow on each edge, if the solver has one.
    pub edge_flow: Option<Vec<f64>>,
}

impl Solution {
    /// Satisfaction `a / d`. A process with zero demand counts as satisfied.
    pub fn satisfaction(&self, problem: &Problem, p: ProcessId) -> f64 {
        let d = problem.processes[p.0].demand;
        if d > 0.0 {
            self.activity[p.0] / d
        } else {
            1.0
        }
    }
    /// Rate of change of a store's level.
    pub fn net_charge(&self, s: StoreId) -> f64 {
        self.charge[s.0] - self.discharge[s.0]
    }
}

/// One line per entity; much easier to read in a failing test than `{:#?}`.
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let node = |n: NodeId| &self.nodes[n.0].name;
        for e in &self.edges {
            writeln!(f, "edge {} -> {} cap {}", node(e.from), node(e.to), e.capacity)?;
        }
        for (i, s) in self.stores.iter().enumerate() {
            writeln!(
                f,
                "store {i} {} @{} level {}/{} out<={} in<={} rank {}",
                s.name,
                node(s.node),
                s.level,
                s.capacity,
                s.max_discharge,
                s.max_charge,
                s.drain_rank
            )?;
        }
        for (i, p) in self.processes.iter().enumerate() {
            write!(f, "process {i} {} {:?} demand {}", p.name, p.role, p.demand)?;
            for port in &p.inputs {
                write!(f, " in {}@{}", port.rate, node(port.node))?;
            }
            for port in &p.outputs {
                write!(f, " out {}@{}", port.rate, node(port.node))?;
            }
            writeln!(f)?;
        }
        for l in &self.limits {
            let terms: Vec<String> =
                l.terms.iter().map(|(p, c)| format!("{c}*{}", self.processes[p.0].name)).collect();
            writeln!(f, "limit {}: {} <= {}", l.name, terms.join(" + "), l.max)?;
        }
        Ok(())
    }
}
