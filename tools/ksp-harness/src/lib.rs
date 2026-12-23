//! Headless KSP-in-the-loop test harness.
//!
//! Three layers:
//! - [`process`]: launch and reap a headless KSP (`-batchmode -nographics`),
//!   one instance per install directory, with its logs captured.
//! - [`driver`]: client for the in-game `Nova.TestDriver` addon
//!   (line-delimited JSON over TCP on 127.0.0.1) plus client-side waits.
//! - [`scenario`]: scripted checks built from the two; [`plan`] and
//!   [`runner`] pick them, make the [`install`]s they need and share KSPs
//!   among them. A [`flight`] needs no KSP.
//!
//! The in-game half lives in `plugins/Nova.TestDriver` and depends on stock KSP
//! only.

pub mod clone;
pub mod cond;
pub mod distant;
pub mod driver;
pub mod flight;
pub mod install;
pub mod nova;
pub mod nova_debug;
pub mod nova_editor;
pub mod nova_aero;
pub mod nova_camera;
pub mod nova_fleet;
pub mod nova_scenery;
pub mod nova_thermal;
pub mod nova_viewer;
pub mod plan;
pub mod process;
pub mod runner;
pub mod scenario;
pub mod scenarios;

/// `--port` value meaning "pick a free port". The port actually used is
/// recorded in the run directory's instance.json.
pub const AUTO_PORT: u16 = 0;
