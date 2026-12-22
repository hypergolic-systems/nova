//! Headless KSP-in-the-loop test harness.
//!
//! Three layers:
//! - [`process`]: launch and reap a headless KSP (`-batchmode -nographics`),
//!   one instance per install directory, with its logs captured.
//! - [`driver`]: client for the in-game `Nova.TestDriver` addon
//!   (line-delimited JSON over TCP on 127.0.0.1) plus client-side waits.
//! - [`scenario`]: scripted checks built from the two, exiting non-zero on
//!   failure.
//!
//! The in-game half lives in `plugins/Nova.TestDriver` and depends on stock KSP
//! only.

pub mod clone;
pub mod cond;
pub mod driver;
pub mod nova;
pub mod nova_debug;
pub mod nova_editor;
pub mod nova_aero;
pub mod nova_fleet;
pub mod nova_scenery;
pub mod nova_viewer;
pub mod process;
pub mod scenario;
pub mod scenarios;

/// `--port` value meaning "pick a free port". The port actually used is
/// recorded in the run directory's instance.json.
pub const AUTO_PORT: u16 = 0;
