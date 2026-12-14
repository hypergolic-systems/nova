//! Nova resource-flow solver: the static problem, and its advance through
//! time.
//!
//! This crate implements `specs/solver-spec.md` §3 to §5 — given levels,
//! demands, reach, rates and limits at one instant, compute every process's
//! activity and every store's rate — and §6, time: [`sim`] advances a
//! problem from event to event on the fast solver.
//!
//! - [`model`]: the problem as data, with a [`Builder`], and the [`Solution`]
//!   type.
//! - [`verify`]: one independent checker per invariant 1 to 11 of spec §8,
//!   usable on the output of any solver.
//! - [`oracle`]: the reference solver, a lexicographic sequence of LPs
//!   solved by HiGHS. It is the yardstick for faster algorithms, not the
//!   production solver.
//! - [`fast`]: the production-candidate solver. Same result as the oracle,
//!   from independent blocks, a reduced LP for activities, and flow
//!   computations for store rates; cheap re-solve after a small change.
//! - [`sim`]: time (§6). Exact events, watches (thresholds and hysteresis),
//!   schedules, closed-form local trajectories, and cycle skipping.
//! - [`compare`]: direct comparison of two solutions, with the tolerance at
//!   which the fast solver is required to match the oracle.
//! - [`gen`]: deterministic generators — small adversarial problems, a staged
//!   rocket, a large station, a comms network, small graph-heavy networks.
//!
//! ## Where this crate departs from the letter of the spec
//!
//! The spec was written before any implementation. Building to it showed
//! places where it is incomplete or wrong; this crate takes a definite
//! position on each so that the result is well defined. Each is documented
//! where it is implemented:
//!
//! - reach is a graph of nodes and one-way edges, not a process-store
//!   relation ([`model`]);
//! - a process is explicitly a load (R1, R2) or a producer (R3)
//!   ([`Role`]);
//! - R3 is "producers run as hard as their outputs can be absorbed, in
//!   curtail-rank order, max-min fair within a rank" ([`Problem::stages`]);
//! - the R5 objective is `Σ discharge²/level`, not `Σ (discharge/level)²`,
//!   and is computed as a lexicographic fairness problem, not a QP
//!   ([`split`]);
//! - drain rank orders charging in reverse ([`oracle`]);
//! - invariants 5 and 7 are restated ([`verify`]).

// `!(x >= 0.0)` is written that way on purpose throughout: it is also true
// for NaN, which `x < 0.0` is not.
#![allow(clippy::neg_cmp_op_on_partial_ord)]
// Parallel arrays indexed by entity id are the natural form here.
#![allow(clippy::needless_range_loop)]

pub mod compare;
pub mod fast;
pub mod gen;
pub mod model;
pub mod oracle;
pub mod sim;
pub mod split;
pub mod verify;

pub use model::{
    Builder, Edge, EdgeId, Limit, LimitId, ModelError, Node, NodeId, Permutation, Port, Problem,
    Process, ProcessId, Resource, ResourceId, Role, Solution, Store, StoreId,
};
pub use oracle::{solve, ModelSize, Oracle, SolveError, SolveStats};
