//! Nova's autopilot: what flies a vessel with nobody at the stick, and what
//! plans where it goes. Pure functions of what they are given: no IO, no
//! clock, no socket, no `nova-server`. The same inputs give the same bytes,
//! and numbers that are not numbers are a [`Fault`], never a panic.
//!
//! # Flying
//!
//! ```text
//! VesselState ──> Guidance ──> Aim ──> Pilot ──> Command
//!                 (where the thrust    (stick and throttle, allowing for
//!                  points, how much)    the delay before they act)
//! ```
//!
//! [`Autopilot`] is the two together, for a caller with only a player's
//! stick and throttle: build it with a list of [`Program`]s, call
//! [`Autopilot::step`] with each new [`VesselState`], send the [`Command`]
//! on, and read [`Autopilot::status`]. A caller that turns the vessel
//! itself (an autopilot in the server, whose attitude control takes a
//! direction, CTL-8) uses [`Guidance`] alone, and its [`Aim`].
//!
//! ```
//! use nova_autopilot::{Autopilot, Body, Limits, Place, Program};
//! let there = Place { latitude: -0.0017, longitude: -1.3010 };
//! let mut autopilot = Autopilot::new(
//!     vec![Program::Climb { height: 100.0 }, Program::Translate { to: there }, Program::Descend { speed: 0.5, onto: Some(there) }],
//!     Limits::default(),
//! );
//! // each new state: let command = autopilot.step(&state, delay);
//! // until autopilot.status().finished or .fault is some
//! ```
//!
//! # What the caller sees to
//!
//! - **SAS off** while the autopilot flies, from before lift-off. The pilot
//!   steers and steadies all three axes itself; with SAS on, the server
//!   holds whatever attitude the vessel has each time the stick is centred
//!   (CTL-9), against the pilot. RCS may be on or off; the authority given
//!   in the state must be what the vessel has either way.
//! - The engine lit (staged) before the first program that needs thrust.
//!   The throttle does the rest. Staging again whenever
//!   [`Status::spent`] says the stage has nothing left.
//! - Switching off, at touchdown, whatever else could hold the vessel.
//!   After contact the autopilot's command is [`Command::HANDS_OFF`], for
//!   good.
//!
//! # Frames, units, signs
//!
//! SI: m, s, kg, N, N m, rad. Right-handed.
//! - *Inertial*: centred on the vessel's body, not rotating, +Z north: the
//!   snapshot's frame (`proto/nova_realtime.proto`).
//! - *Root*: the root part's axes, +Z up the stack (forward), +X right, +Y
//!   ventral. A rotation `[x, y, z, w]` takes root axes into the inertial
//!   frame.
//! - *Control*: the control point's axes (CTL-12), which the stick is in.
//!   A positive pitch, yaw or roll is a right-handed torque about control
//!   +X, +Y, +Z.
//! - A *height* is above the ground under the vessel, and is that of its
//!   [foot](VesselState::foot).
//! - Speeds "against the ground" are relative to the turning body.

// `!(x > 0.0)` is how a NaN is refused along with what is too small.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

mod flight;
mod guidance;
pub mod moon;
mod pilot;
pub mod plan;
mod state;

pub use flight::{Aim, Autopilot, Command, Doing, Fault, Limits, Place, Program, Status, Touchdown};
pub use guidance::Guidance;
pub use pilot::Pilot;
pub use state::{Body, Inertia, Torque, VesselState};

pub use nova_sim::Vec3d;
