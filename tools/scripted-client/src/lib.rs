//! A scripted client for `nova-server` (specs/architecture.md §11).
//!
//! It plays the KSP mod's part on the control channel, message for message:
//! handshake, one `FrameInput` per physics frame, events, commands, and the
//! directives (`Reconcile`, `SnapshotRequest`, `Decouple`, …). In place of
//! Unity it has [`physics`]: each vessel is a point mass under one body's
//! gravity plus the thrust the server reports, and a rigid body that turns
//! under the torques of the actuator settings the server sends (wheels,
//! RCS nozzles, gimballed thrust), applied `answer_delay` steps after they
//! arrive. The aerodynamic force and moment come from the server's models
//! and air, evaluated by the server's own evaluator (`nova_aero::eval`)
//! as KSP evaluates them; `ScriptedClient::aero` turns them off. It
//! reports the fixture parts' actuator geometry from a table
//! (`ScriptedClient::report_geometry`) and sends the player's attitude
//! input (`ScriptedClient::input`). No collision.
//!
//! - [`server`]: start a real `nova-server` process and read its
//!   announcement.
//! - [`control`]: the control channel's transport.
//! - [`debug`]: [`DebugPeer`], a client of the debug channel
//!   (proto/nova_debug.proto), for tests of it.
//! - [`client`]: [`ScriptedClient`], the stand-in for KSP.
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
//!
//! Unlike KSP, the scripted client runs in lockstep: it waits for the
//! `FrameOutput` of each frame before integrating the next. That makes a
//! flight deterministic, and it is the worst case the protocol allows for
//! lag (exactly one frame).

pub mod client;
pub mod control;
pub mod debug;
pub mod editor;
pub mod editor_session;
pub mod flight_session;
pub mod physics;
pub mod scenario;
pub mod server;
pub mod topics;

pub use client::{ScriptedClient, SimVessel};
pub use debug::DebugPeer;
pub use editor::Editor;
pub use server::ServerProcess;
pub use topics::TopicProbe;
