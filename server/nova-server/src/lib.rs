//! nova-server: the simulation server at the centre of Nova
//! (specs/architecture.md).
//!
//! The simulation core is synchronous and deterministic: [`core::Core`]
//! takes one input at a time (a control-channel message, a topic-channel
//! message, a connection opening or closing) together with the server's
//! monotonic time, and returns the messages to send. It never touches a
//! socket or a clock. [`net`] is the IO at the edge: it owns the sockets and
//! feeds the core from one task.
//!
//! - [`world`]: vessels, parts, stores; structural operations.
//! - [`catalog`]: what parts and resources are, put together from Nova's
//!   definitions and what KSP says of its parts.
//! - [`defs`]: Nova's definition files (TOML): parts, resources, extracted
//!   attach nodes.
//! - [`meshes`]: part meshes from KSP's model files; FAR's choice of colliders or renderers.
//! - [`aero`]: the air the clients are sent, and the evaluator's air at an altitude.
//! - [`craft`]: the craft document open in the editor: structure, staging, configuration.
//! - [`staging`]: a firing order and the commands that change it, for the editor and a flight.
//! - [`crafts`]: fixture crafts, for tests and development.
//! - [`compose`]: a launcher and its payload crafts made into one craft.
//! - [`resources`]: TEMPORARY seam to `nova_solver`: one simulation per resource group.
//! - [`pool`]: the worker threads the resource groups are advanced on.
//! - [`orbit`]: Kepler orbits: state vectors to elements and back, at any time.
//! - [`trajectory`]: patched conics: where a vessel on rails goes, and what ends each patch.
//! - [`save`]: the world to and from `.nvs`.
//! - [`topics`]: topic-channel payloads and per-connection subscriptions.
//! - [`core`]: the two protocols.
//! - [`journal`]: the black box: journals of the core's inputs from each
//!   load on, and their replay (`nova-server replay`); [`trace`]: the
//!   replay's tracer.
//! - [`net`], [`logging`]: sockets, process lifecycle, the log file.

pub mod aero;
pub mod attitude;
pub mod catalog;
pub mod compose;
pub mod comms;
pub mod core;
pub mod craft;
pub mod crafts;
pub mod crew;
pub mod defs;
pub mod ksp_log;
pub mod logging;
pub mod meshes;
pub mod net;
pub mod orbit;
pub mod ground;
pub mod ground_edits;
pub mod made_ground;
pub mod journal;
pub mod physics;
pub mod pieces;
pub mod pool;
pub mod preview;
pub mod resources;
pub mod rules;
pub mod save;
pub mod scenery_cache;
pub mod science;
pub mod shape;
pub mod staging;
pub mod thermal;
pub mod topics;
pub mod trace;
pub mod trajectory;
pub mod world;

#[cfg(test)]
mod power_tests;

/// Build id: stamped by the release process through `NOVA_BUILD_ID` at
/// compile time, otherwise the crate version marked as a development build.
pub const BUILD: &str = match option_env!("NOVA_BUILD_ID") {
    Some(id) => id,
    None => concat!(env!("CARGO_PKG_VERSION"), "-dev"),
};
