//! A scripted client for `nova-server` (specs/architecture.md §11, §5.11).
//!
//! It plays the KSP mod's part as a viewer, message for message: the
//! handshake, the real-time channel (snapshots as they arrive, the player's
//! controls tagged with the tick they are for), commands, and the
//! directives (`Reconcile`, `Separate`, `DestroyParts`, …). It simulates
//! nothing: every vessel is where the server's snapshots put it. It reports
//! what KSP would measure of the fixture parts (`geometry`), answers the
//! server's requests for ground with a synthetic world and sends its launch
//! sites' pads (`ground`).
//!
//! - [`server`]: start a real `nova-server` process and read its
//!   announcement.
//! - [`control`]: the control channel's transport.
//! - [`debug`]: [`DebugPeer`], a client of the debug channel
//!   (proto/nova_debug.proto), for tests of it.
//! - [`client`]: [`ScriptedClient`], the stand-in for KSP, in lockstep with
//!   a `--lockstep` server (tests) or in wall time.
//! - [`viewer`]: the playout clock, the tick tags and the prediction of the
//!   flown vessel, as KSP is to run them.
//! - [`netem`]: a UDP proxy that delays, jitters and drops datagrams;
//!   [`recording`]: the real-time stream written to a file.
//! - [`math`], [`geometry`], [`ground`]: vectors and bodies, the parts'
//!   actuators and meshes as KSP measures them, the synthetic ground.
//! - [`autopilot`]: Nova's autopilot flying the vessel: a snapshot as its
//!   state, its command as a `ControlSample`.
//! - [`editor`]: [`editor::Editor`], the stand-in for KSP's editor: assembly,
//!   reported to the server after each change.
//! - [`editor_session`]: a craft built in that editor and held open, for UI
//!   development and UI tests of the staging stack.
//! - [`flight_session`]: a craft of stock parts launched to the pad and
//!   held there, time moved on only when asked, for UI tests of the power
//!   view.
//! - [`topics`]: [`TopicProbe`], a minimal topic-channel client, so a test
//!   can watch what the UI would see during a scripted flight.
//! - [`scenario`]: the looping demonstration flight the binary plays for UI
//!   development.

pub mod autopilot;
pub mod client;
pub mod control;
pub mod debug;
pub mod editor;
pub mod editor_session;
pub mod flight_session;
pub mod geometry;
pub mod ground;
pub mod kept;
pub mod math;
pub mod netem;
pub mod recording;
pub mod scenario;
pub mod server;
pub mod topics;
pub mod viewer;

pub use client::{ScriptedClient, SimVessel};
pub use debug::DebugPeer;
pub use editor::Editor;
pub use server::ServerProcess;
pub use topics::TopicProbe;
