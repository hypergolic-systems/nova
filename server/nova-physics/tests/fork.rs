//! The forks' own regression tests (server/vendor), run here so that they run with the
//! workspace (`just test`, CI): the vendored crates are outside the workspace, and only
//! as its patched dependencies are they built with each other's fixes and its lockfile.
//! The files stay in the forks, beside the fixes they test.

#[path = "../../vendor/rapier3d-f64/tests/kinematic_turning_ground.rs"]
mod kinematic_turning_ground;

#[path = "../../vendor/rapier3d-f64/tests/issue_396_halfspace_broad_phase.rs"]
mod issue_396_halfspace_broad_phase;
