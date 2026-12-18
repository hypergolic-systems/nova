# Server-owned physics Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** nova-server simulates every materialised vessel's rigid-body physics on Rapier and owns the clock; KSP becomes a predicting viewer over a UDP real-time channel.

**Architecture:** A pure crate `server/nova-physics` (Rapier fork, one rigid body per vessel, joint loads, breakage, crash, terrain colliders) is driven from the core's tick (`Input::Tick`, paced at 50 Hz by `net.rs`). Snapshots and the flown vessel's response model go out on a new UDP channel (`proto/nova_realtime.proto`); everything reliable stays on the TCP control channel. `Nova.Client` places every materialised vessel as a packed puppet from a playout clock and predicts the flown one.

**Tech Stack:** Rust (Rapier 0.36 / parry 0.31 forks, vendored, `enhanced-determinism`, f64), protobuf (prost / protobuf-net), C# .NET 4.8 for KSP 1.12.5.

**Spec:** `docs/superpowers/specs/2026-12-17-server-physics-design.md` (read it whole first). Prior work: branch `rapier-spike` (`server/rapier-spike/FINDINGS.md`, `src/rigid.rs`, `src/compliance.rs`, `src/flight.rs`, `src/lander.rs`, `src/hull_probe.rs`, `vendor/`), branch `viewer-spike` (`plugins/Nova.ViewerSpike/Core/*.cs`, `Addon/ViewerSpikeAddon.cs`), `docs/research/2026-12-17-ksp-as-networked-viewer.md`. Longeron (`~/dev/longeron/mod`) already implements the strain gauges drawn as thermal-style bars: reuse its approach for Task 15.

## Global Constraints

- The core (`core.rs`) stays synchronous and deterministic: no IO, no wall clock; nothing a peer sends may panic it; same bytes on any worker count (D26).
- Rapier and parry only from the vendored forks under `server/vendor/` (pristine copy commit, then each fix as its own commit); `rapier3d-f64` with `enhanced-determinism`.
- Physics: dt 0.02 s; `num_solver_iterations = 8`; `normalized_max_linear_velocity = f64::MAX`; physics warp ≤ 4x by more ticks per second, never a larger dt.
- Physics frame: body-centred, non-rotating, f64, +Z north (Nova's protocol frame); terrain and scenery are kinematic bodies turned with the planet.
- Strength: `max(1500·area^1.5 or 6000·MOI^1.5, min stock breakingForce) × 50 × 1000` N (KJR); break when the 40 ms-smoothed load exceeds strength; gauge smoothing 0.1 s; compression excluded; gravity eased in over 1 s at spawn on the ground.
- Playout: Hermite position and rotation-vector attitude; delay = one snapshot interval + p99 lateness over 3 s + 1 ms; rate trim ±2 % at gain 2/s, snap past 250 ms; extrapolation cap 0.5 s; drawn-only corrections, 60 ms half-life.
- Input: tick-tagged `ceil((wall + baseline + lead)/dt) + 1`, each packet repeats the previous three samples; the latest input wins; discrete acts are TCP commands.
- No backwards compatibility, no migration code, no mode switch back to KSP physics (delete, don't hide).
- Specs state intent only; spec changes file/close `porting` issues in the same work (CLAUDE.md).
- Tests state invariants, never snapshots (no change-detector tests); cite rule ids where they exist.
- Commits end with the HAPI and Claude attribution lines.
- One merge at the end: `server-physics` merges when the Rust tests and the rewritten harness suites pass.

## Review Focus

1. A vessel resting on the pad for minutes, through physics warp changes and a quicksave/quickload: no creep, no bounce, support = weight (Task 2, Task 7 tests).
2. A vessel whose terrain patch has not arrived (fast descent, a far-from-camera landing): held or untouched, never falling through (Task 9 test `vessel_waits_for_ground`; Task 14 backstop).
3. UDP packets from a stale epoch, a wrong session key, malformed bytes, or out of order: ignored, never a panic (Task 10 tests).
4. Staging or a break while the client is mid-prediction: the `cut` flag stops interpolation and prediction across it, no visible jump of the other piece (Task 8, Task 13 tests).
5. Warp up to rails warp and back with vessels in flight and landed: bodies leave and re-enter the physics world at the trajectory's state, no energy jump (Task 7 test `rails_round_trip_keeps_state`).

---

## Phase A: foundations

### Task 1: Forks into the workspace; specs and issues

**Files:**
- Create: `server/vendor/parry3d-f64/`, `server/vendor/rapier3d-f64/` (copied from the `rapier-spike` branch's `server/rapier-spike/vendor/`, history recreated as: pristine 0.31.1 / 0.36.1 commit, then each fix commit, cherry-picked or re-applied: parry largest-quad support face `2d597a3`, rapier `min_force` `606aba9`)
- Modify: `Cargo.toml` (`[patch.crates-io]` for both; exclude `server/vendor/*` from `members` if the glob picks them up)
- Modify: `specs/architecture.md` (§1 summary, §2 D3/D19/D27/D28 rewritten and new D30–D34 per design §5.1, §3 ownership table, §5.1–5.5 per-frame exchange → tick, real-time channel, structure changes, §6 Time, §8 Saves, §13), `specs/design/control.md` (CTL-10 prediction across delay and CTL-22 `applied` booking no longer apply; the response model), `specs/design/aero.md` (the server evaluates the model; AERO-17 break by the server), `CLAUDE.md` (the settled-decision bullets, the attitude and aerodynamics bullets, the scripted client's description)
- Create: GitHub issues (label `porting` for spec gaps; plain for deferred work) per design §9, each with pointers into the spikes' FINDINGS/notes.

- [ ] **Step 1:** Recreate the vendor commits; `cargo build -p nova-server` passes with the patch section (no crate uses them yet: add `rapier3d-f64` as a dependency of nothing in this task, only check `cargo metadata` resolves).
- [ ] **Step 2:** Rewrite the spec sections listed, in the present tense, intent only. Spec text for the new decisions comes from design §5.1–5.9.
- [ ] **Step 3:** `gh issue create` for each design §9 item and for every porting gap the spec change opens (the code still has KSP physics until later tasks: one issue per rule now unmet, e.g. "D30: the server owns physics"); close issues made moot (search `gh issue list --label porting` for CTL-10/CTL-22/D27/D28-related ones). Record the issue numbers in the SDD ledger.
- [ ] **Step 4:** Commit (two commits: vendor; specs).

### Task 2: `nova-physics` crate: rigid vessel, forces, kinematic ground

**Files:**
- Create: `server/nova-physics/Cargo.toml` (deps: `rapier3d-f64` with `enhanced-determinism`; nothing from nova-server), `src/lib.rs`, `src/world.rs`, `src/vessel.rs`
- Test: `server/nova-physics/tests/rest.rs`, `tests/orbit.rs`, `tests/determinism.rs`

**Interfaces (Produces):**
```rust
pub type V3 = glam::DVec3; pub type Q = glam::DQuat; // as rapier re-exports
pub struct Params { pub dt: f64 /*0.02*/, pub solver_iterations: usize /*8*/ }
pub struct World;               // one per body; Rapier's sets inside
pub struct VesselHandle(u32);   // stable within a World
pub struct PartSpec {
    pub id: u32,                          // Nova part id
    pub parent: Option<usize>,            // index into parts
    pub pose: (V3, Q),                    // in the vessel root's frame
    pub hulls: Vec<Vec<V3>>,              // convex hull points, part frame; empty = not collidable
    pub mass_kg: f64,
    pub joint: Option<JointSpec>,         // to parent
    pub crash_tolerance_m_s: f64,
}
pub struct JointSpec { pub at: V3, pub axis: V3 /*child→parent, root frame*/, pub node_size: u8, pub breaking_force_kn: f64, pub breaking_torque_knm: f64, pub surface: bool }
pub struct RigidState { pub position: V3, pub velocity: V3, pub rotation: Q, pub angular_velocity: V3 } // of the root part's frame, world (body-centred inertial)
pub struct PartLoad { pub part: usize, pub force: V3, pub at: V3 /*world*/, pub torque: V3 }
pub struct VesselInput { pub handle: VesselHandle, pub loads: Vec<PartLoad>, pub gravity: V3 /*m/s² at CoM*/ }
impl World {
    pub fn new(params: Params) -> World;
    pub fn add_vessel(&mut self, parts: Vec<PartSpec>, state: RigidState, on_ground: bool) -> VesselHandle; // on_ground: ease gravity over 1 s
    pub fn remove_vessel(&mut self, h: VesselHandle);
    pub fn set_part_masses(&mut self, h: VesselHandle, kg: &[f64]);
    pub fn state(&self, h: VesselHandle) -> RigidState;
    pub fn centre_of_mass(&self, h: VesselHandle) -> V3;
    pub fn set_planet_rotation(&mut self, rotation: Q, angular_velocity: V3); // turns every kinematic ground body
    pub fn add_scenery(&mut self, id: u64, vertices: Vec<V3>, triangles: Vec<[u32; 3]>); // body-fixed
    pub fn add_heightfield(&mut self, id: u64, origin_body_fixed: (V3, Q), heights: Vec<f64>, nx: usize, nz: usize, spacing_m: f64);
    pub fn remove_ground(&mut self, id: u64);
    pub fn step(&mut self, inputs: &[VesselInput]) -> StepReport; // loads + gravity applied, one dt
}
pub struct StepReport { pub vessels: Vec<VesselReport> }
pub struct VesselReport { pub handle: VesselHandle, pub touching: Vec<usize>, pub cut: bool /*contact impulse jump*/ }
```
Port from the spike's `rigid.rs` (`build`, `apply_forces`, `touches`) and `rocket.rs` collider settings; part inertia from its hulls at uniform density scaled to `mass_kg` (parry `ConvexPolyhedron` mass properties).

- [ ] **Step 1: Failing tests:**
  - `rest.rs::rests_on_turning_pad`: a 4-part stack of hulls (spike `small()` dimensions; 16-sided hulls) set on a scenery box turning with Kerbin (`set_planet_rotation` each step, angular speed 2π/21549.425 rad/s, pad on the equator at R = 600 km) for 60 s: tilt < 0.01°, velocity relative to the pad < 1 mm/s after 5 s, and the support (mass × (acceleration − gravity)) within 0.5 % of the weight.
  - `orbit.rs::coasts_like_kepler`: one body in a 100 km circular orbit of Kerbin (μ = 3.5316e12), gravity passed each step, 10 orbits: radius within 1 m of Kepler's, specific energy drift < 1e-6 relative.
  - `determinism.rs::same_inputs_same_bytes`: two worlds, same inputs for 500 steps with contact: `state()` bit-identical.
- [ ] **Step 2:** Run `cargo test -p nova-physics` — fails (no crate).
- [ ] **Step 3:** Implement. If `rests_on_turning_pad` fails, follow the design's exit (fork fix first; body-fixed frame for landed/slow vessels only as last resort) and record what was done in the ledger.
- [ ] **Step 4:** Tests pass; commit.

### Task 3: Joint loads, contact split, breakage, crash

**Files:**
- Create: `server/nova-physics/src/loads.rs` (spike `rigid.rs` `loads`/`subtree_sums`/`gauge`/`kjr_strength`), `src/compliance.rs` (spike's, with the grouped assembly)
- Modify: `src/world.rs` (step computes loads per vessel; smoothing state per joint)
- Test: `tests/loads.rs`

**Interfaces (Produces):** `VesselReport` gains
```rust
pub joints: Vec<JointGauge>,   // one per part with a joint, index = part
pub broken: Vec<usize>,        // parts whose joint to their parent broke this step
pub crashed: Vec<usize>,       // parts destroyed by first-contact speed > crash tolerance
pub struct JointGauge { pub part: usize, pub force: f32, pub torque: f32 } // share of strength, 0.1 s smoothed
```
Contact total from motion minus known loads and gravity (never solver impulses); split by `compliance::split` with patches from part surface samples and `k_ground()` 1e10 N/m per m².

- [ ] **Step 1: Failing tests** (`tests/loads.rs`):
  - `free_fall_carries_nothing`: stack under gravity only, no contact: every gauge < 1e-6.
  - `stack_at_rest_carries_weight_above`: on the pad, each joint's axial force = weight of the parts above it within 0.5 %.
  - `winkler_split_matches_closed_form`: the spike's `winkler_check` (lying rocket, closed-form rigid beam on an elastic foundation) within 0.1 kN·m.
  - `hard_landing_breaks_and_crashes`: spike `heavy()` dropped at 15 m/s: some joint in `broken` or a part in `crashed`; at 2 m/s neither.
  - `gravity_turn_breaks_nothing`: spike `lifter()` with thrust and a 25 m/s crosswind as loads for 60 s: `broken` always empty, max gauge < 1.
- [ ] **Step 2:** Run; fail.
- [ ] **Step 3:** Implement (port, keep the spike's numbers).
- [ ] **Step 4:** Pass; commit.

### Task 4: Part strength data

**Files:**
- Modify: `server/nova-server/src/defs.rs` (strict keys in a `[structure]` table: `breaking_force_kn`, `breaking_torque_knm`, `crash_tolerance_m_s`; documented in the format doc), every file under `data/Parts/Stock/`, `data/Parts/Restock/`, `data/Parts/Nova/`, and the fixture definitions under `server/nova-server/fixtures/GameData/Nova/Data/`
- Create: `tools/stock-census` subcommand or a one-off script under `tools/` that reads each part's `PART` config (`./game/GameData`, ReStock from `~/games/KSP-restock`) with `ksp-cfg` and writes the three values into the definitions once (owner's decision: transcribe stock's, as designed data); the script is committed, its output reviewed in the diff
- Test: `server/nova-server/tests/definitions.rs`

- [ ] **Step 1: Failing test** `every_shipped_part_has_structure`: for each of `shipped_part_files()`, `breaking_force_kn > 0`, `breaking_torque_knm > 0`, `crash_tolerance_m_s > 0`.
- [ ] **Step 2:** Run; fail.
- [ ] **Step 3:** Add the keys; run the transcription; Nova's own parts (Payload, Adapter) get values stated in their files with a comment that they never fly.
- [ ] **Step 4:** Pass (whole `definitions.rs`); commit.

## Phase B: the server owns the step

### Task 5: The clock: ticks, pause, warp, pacer

**Files:**
- Modify: `server/nova-server/src/core.rs` (`Input::Tick` advances one tick always, not only for the debug clock; tick counter; `on_frame`'s world-advance moves to `on_tick`), `src/net.rs` (pacer: 50 Hz × physics warp from the wall clock, a dev option to run as fast as possible), `proto/nova_control.proto` (commands `SetWarp { double rate }`, `SetPaused { bool paused }`; `FrameInput` loses `ut`, `warp_rate`, `paused`; bump `PROTOCOL_VERSION_CURRENT`)
- Test: `server/nova-server/tests/core.rs`

**Interfaces (Produces):** `Core::tick(&self) -> u64`; server time = tick × 0.02; `Core::ut()`; tick semantics: physics warp (rate ≤ 4) advances UT 0.02 per tick and the pacer sends `rate × 50` ticks/s; rails warp (rate > 4) advances UT `0.02 × rate` per tick with every vessel on rails.

- [ ] **Step 1: Failing tests:** `clock_advances_only_on_ticks` (1000 ticks at rate 1 → UT +20 s exactly; a control message alone moves nothing), `paused_ticks_move_nothing`, `rails_warp_tick_moves_ut_by_rate`, `warp_command_clamped_by_warp_limit` (an announced `WarpLimit` caps `SetWarp`).
- [ ] **Step 2:** Run; fail.
- [ ] **Step 3:** Implement; existing tests that drove the clock through `FrameInput.ut` are moved to ticks (the scripted client's frame loop is rewritten in Task 11; until then gate its end-to-end tests by `#[ignore = "Task 11"]` and list them in the ledger).
- [ ] **Step 4:** `cargo test -p nova-server` passes (minus the listed ignores); commit.

### Task 6: Physics adapter: vessels into the world, forces, booking

**Files:**
- Create: `server/nova-server/src/physics.rs` (one `nova_physics::World` per body with materialised vessels; `PartSpec`s from `world::Vessel` + catalog + `meshes` collider set + attach nodes; per-tick `VesselInput` from engine thrust, gimbal, RCS, wheels (the allocation), aero (`nova_aero::evaluate_part` per part at its state, the server's air), parachute canopies, gravity from the ephemeris)
- Modify: `src/core.rs` (`on_tick` calls physics after resource booking and before outputs; SAS/allocation run with zero delay on the vessel's rate from angular momentum; `applied`/in-flight answers removed), `src/attitude/sas.rs` (prediction across delay kept only for the response model), `src/attitude/mass.rs` (poses from the server's own rest layout, not KSP's report), `world.rs` (each materialised vessel's `RigidState`, situation derived from contact/altitude)
- Test: `server/nova-server/tests/physics.rs`

- [ ] **Step 1: Failing tests** (core in-process, fixture catalogue, a flat synthetic scenery patch for the pad):
  - `launch_stands_on_pad`: launch `slice`, 10 s of ticks: altitude above the pad constant within 1 cm, situation landed.
  - `burn_lifts_off_and_books_propellant`: full throttle: vertical speed rises; the propellant the resource sim booked × exhaust velocity equals the impulse the body received within 0.5 %.
  - `sas_holds_attitude_in_crosswind_free_space`: placed in orbit (`DevPlace`), SAS on, an impulse: rate back below 0.01 rad/s within 5 s.
  - `aero_drag_matches_evaluator`: placed at 5 km at 200 m/s: body acceleration minus gravity equals the Rust evaluator's sum over parts / mass within 0.1 %.
- [ ] **Step 2:** Run; fail.
- [ ] **Step 3:** Implement. Delete the per-frame kinematics/pose ingestion paths in `on_frame` they replace.
- [ ] **Step 4:** Pass; commit.

### Task 7: Rails ⇄ physics inside the server; saves without snapshots

**Files:**
- Modify: `src/core.rs`, `src/trajectory.rs` (on-rails/off-rails decided by the server: warp > 4 or leaving range → trajectory from `RigidState`; back → body from the trajectory's state), `src/save.rs` (kinematics saved from the world; `SnapshotRequest` path deleted), `proto/nova_control.proto` (remove `OnRails`, `OffRails`, `SnapshotRequest`, `Snapshot`, `SetOrbit` for materialised vessels' handoff)
- Test: `tests/physics.rs`, `tests/core.rs`

- [ ] **Step 1: Failing tests:** `rails_round_trip_keeps_state` (orbiting vessel: warp 100x for 1000 s and back: position/velocity equal Kepler's within 1 m and 1 mm/s; landed vessel: same place on the turning ground within 1 cm), `quicksave_quickload_restores_motion` (mid-ascent: after quickload, the next 100 ticks equal the run without the save, bitwise).
- [ ] **Step 2–4:** Run/fail, implement, pass; commit.

### Task 8: Structure changes: staging, breakage, crash as directives

**Files:**
- Modify: `src/core.rs`, `src/physics.rs` (split a body: new pieces at the parent's velocity at their CoM and its angular velocity; `cut`), `proto/nova_control.proto` (`Separate` gains `reason` {STAGED, BROKE} and the joint; new directive `DestroyParts { vessel, parts }`; remove events `VesselSplit`, `PartDestroyed`, `VesselDestroyed`, `SituationChanged`)
- Test: `tests/structure.rs`, `tests/physics.rs`

- [ ] **Step 1: Failing tests:** `staging_splits_bodies_and_conserves_momentum` (sum of momenta before/after within 1e-9 relative), `overload_breaks_into_two_vessels` (a crafted load breaks a joint: two vessels, a `Separate{BROKE}` sent, the server's ids), `crash_destroys_parts_and_kills_crew` (a crewed pod dropped beyond tolerance: `DestroyParts`, kerbals dead), `split_marks_cut`.
- [ ] **Step 2–4:** Run/fail, implement, pass; commit.

### Task 9: Terrain and scenery on the server

**Files:**
- Modify: `src/physics.rs` (patch store per body, the wanted region per materialised vessel: bounds swept by velocity and `a_max·T²/2` over a horizon of RTT + margin, default 0.5 s locally), `src/core.rs`, `proto/nova_control.proto` (directive `TerrainWanted { body, centre_body_fixed, radius_m, spacing_m, request_id }`; client messages `TerrainPatch { request_id, body, origin, rotation, nx, nz, spacing_m, heights }`, `Scenery { site, vertices, triangles }`, `BelowTerrain { vessel }`)
- Test: `tests/physics.rs`

- [ ] **Step 1: Failing tests:** `asks_for_ground_ahead_of_descent` (descending vessel: a `TerrainWanted` covering where it will be in the horizon), `vessel_waits_for_ground` (a landed vessel with no patch is held, not falling; once the patch arrives it is released), `below_terrain_destroys`, `malformed_patch_refused` (nx·nz ≠ heights.len(), NaN heights, spacing ≤ 0: refused with a status, no panic).
- [ ] **Step 2–4:** Run/fail, implement, pass; commit.

## Phase C: the real-time channel

### Task 10: `nova_realtime.proto`, UDP in `net.rs`, input buffer, snapshots, response model

**Files:**
- Create: `proto/nova_realtime.proto` (`Snapshot { tick, server_time, ut, epoch, warp_rate, last_input_tick, repeated VesselMotion vessels, ResponseModel response }`, `VesselMotion { vessel, structure_revision, position (3×f64), velocity, acceleration, rotation (xyzw), angular_velocity (f32s), cut }`, `ResponseModel { vessel, mass, inertia (principal, f32×3), inertia_axes (quat), centre_of_mass (root frame), force, torque (world), d_force_d_control (7×3), d_torque_d_control (7×3), d_force_d_velocity (3×3), d_torque_d_attitude (3×3), contact }`, `ClientPacket { session_key, epoch, repeated ControlSample samples }`, `ControlSample { tick, pitch, yaw, roll, x, y, z, throttle }`)
- Modify: `server/nova-proto` (build the new schema), `src/net.rs` (UDP socket bound beside control; datagrams → `Input::Realtime(ClientPacket)` after key check; snapshots sent each tick to the client's last address), `src/core.rs` (input buffer per tick; the response model from the allocation (finite differences on the LP are acceptable) and the aero linearisation), `proto/nova_control.proto` (`Welcome.realtime_port`, `Welcome.session_key`; `FrameOutput` → `PartUpdates` keyed by tick, sent on change; `FrameInput` removed or reduced to TCP-only items; bump version)
- Test: `tests/realtime.rs`

- [ ] **Step 1: Failing tests:** `input_applies_on_its_tick` (a sample for tick t changes the force at t, not t−1 or t+1), `repeated_samples_are_idempotent`, `late_sample_dropped`, `bad_key_or_epoch_or_garbage_ignored` (no panic, no effect), `response_model_predicts_next_tick` (integrating the model one tick from the snapshot matches the next snapshot's angular velocity within 1e-6 rad/s under a stick step, no contact).
- [ ] **Step 2–4:** Run/fail, implement, pass; commit.

### Task 11: Scripted client as a viewer stand-in; end-to-end flights; prediction accuracy

**Files:**
- Delete: `tools/scripted-client/src/physics.rs`
- Modify: `tools/scripted-client/src/{client.rs,flight_session.rs,scenario.rs,main.rs}` (UDP channel, snapshots, tick-tagged input with repeats; a Rust port of the playout and prediction for measurement), `server/nova-server/tests/flight.rs` (un-ignore Task 5's list)
- Test: `server/nova-server/tests/flight.rs`, `tools/scripted-client/tests/prediction.rs`

- [ ] **Step 1: Failing tests:** `flight.rs`: launch from a flat synthetic pad patch, ascend, stage, coast, a forced break (a dev command to overload a joint), a crash; existing flight tests pass on ticks. `prediction.rs::predicted_attitude_within_bound` (viewer spike's key program through a proxy at 100 and 200 ms RTT, 1 % loss: predicted vs later truth ≤ 0.01° and ≤ 5 cm while not in contact).
- [ ] **Step 2–4:** Run/fail, implement, pass; commit. Also `just server-demo` and `ui-dev-server` still work.

## Phase D: the KSP client

### Task 12: Client real-time channel and playout

**Files:**
- Create: `plugins/Nova.Client/Viewer/{Realtime.cs (UDP + receive thread, arrival stamps), Playout.cs (clock, Hermite, extrapolation, corrections), Math.cs}` ported from `viewer-spike` `Core/`
- Modify: `plugins/Nova.Client/Nova.Client.csproj`, `just client-build` (generate C# for `nova_realtime.proto`)
- Create: `plugins/Nova.ViewerCases/` (net8.0 console like `Nova.AeroCases`) + `just viewer-cases`: replays a recorded snapshot stream written by the Rust test of Task 11 and checks interpolation error < 1 mm and pacing < 0.35 ms
- [ ] Steps: failing case → implement → `just viewer-cases` passes → commit.

### Task 13: Puppets, UT following, prediction, warp/pause commands

**Files:**
- Create: `plugins/Nova.Client/Viewer/Puppet.cs` (packed posture, placement in `Update` at `[DefaultExecutionOrder(-10000)]` by the frame rule, orbit/orbitDriver for map and navball, `CheckKill` kept off), `Viewer/Prediction.cs` (Euler's equations + translation with the response model and client gravity; off when `contact`)
- Modify: `NovaClient.cs`, `FrameExchange.cs` (becomes TCP part updates only), `Patches.cs` (stock warp UI → `SetWarp`/`SetPaused`; `CheckKill`), `TestHooks.cs` (`op=placement` read-back in `LateUpdate`: stock lat/lon/alt vs the server's truth at the drawn UT)
- Test: harness check in Task 16; `just viewer-cases` gains prediction replay vs truth (≤ 0.01°).
- [ ] Steps: failing case → implement → pass → commit.

### Task 14: Remove KSP physics; terrain and scenery streaming; backstop

**Files:**
- Delete: `plugins/Nova.Client/Aero/{AeroForces.cs,AeroEval.cs,Models.cs}` and force uses of `Air.cs` (keep what the display/chute drawing still needs), `plugins/Nova.AeroCases/`, `just aero-cases` (and its CI step), every `AddForce*`/`AddTorque` in `FrameExchange.cs`/`NovaPartModule.cs`, kinematics/pose reports, breakage/crash event code, stock drag/lift patches that only served live vessels
- Create: `plugins/Nova.Client/Terrain.cs` (answer `TerrainWanted` by sampling `body.pqsController` surface height on the grid; send launch-site/KSC static colliders as `Scenery` once per site; `BelowTerrain` when a drawn vessel is more than 2 m below PQS height)
- [ ] Steps: build passes with no reference to removed types (`grep -r "AddForce\|AeroEval" plugins/Nova.Client` empty) → commit.

### Task 15: Joint stress: topic and bars

**Files:**
- Modify: `proto/nova_topics.proto` (`VESSEL_STRESS`: per joint `{part, force, torque}` share, only ≥ 0.1, capped rate), `server/nova-server/src/topics.rs`, `specs/topic-protocol.md`
- Create: `plugins/Nova.Client/StressGauges.cs` (stock thermal-style bars per part, two bars, hidden below 0.1, following Longeron's implementation in `~/dev/longeron/mod`), fed from the TCP part updates (gauges also ride `PartUpdates`, not the UI topic, so KSP needs no topic client)
- Test: `server/nova-server/tests/topics.rs::stress_topic_only_loaded_joints`
- [ ] Steps: failing test → implement → pass → commit.

### Task 14b: The ground is KSP's PQS quads, cached by vessel (owner, 2026-12-18)

Design §5.8 as amended in f47e69c; issue #227. Replaces the height samples of Tasks 9 and 14.

**Files:**
- Modify: `proto/nova_control.proto` (`TerrainWanted` asks for a region; the answer carries the finest-level quads covering it, each keyed by its place in the body's quad lattice (cube face, level, x, y), with vertices body-fixed f64 and the triangle indices stock uses; bump the protocol), `server/nova-server/src/ground.rs` (what is needed becomes the set of lattice quads under each vessel's swept region; a quad is asked for once and kept while any vessel's region covers it, whatever the camera does; held-until-ground unchanged; sea unchanged), `server/nova-physics` (the ground's colliders become triangle meshes per quad on the kinematic ground body, replacing heightfields; contact and the ground-height ray work on them), `plugins/Nova.Client/Terrain.cs` and `Viewer/TerrainGrid.cs` (answer with stock's quads: those stock has built at the finest level, else built by stock's rule at that level: `PQ` placement on the cube-sphere, vertex heights from the PQS, stock's triangulation), `tools/scripted-client/src/ground.rs` (synthetic quads in the same lattice), `specs/architecture.md` D33 and §5.10, CLAUDE.md
- Test: the server keeps a vessel's quads while the camera (no request from KSP) is elsewhere, and asks for nothing it holds; contact on a triangle mesh rests a vessel as the heightfield did (no creep, support = weight, Review Focus 1); a quad built by the client's rule matches the one stock built at the same place (ViewerCases with a recorded stock quad, or a KSP-in-the-loop check recorded in the report); the vessel on the pad and off it rests on the drawn surface within 1 cm (KSP-in-the-loop, recorded).
- Saved (owner, 2026-12-18): the kept quads go into the save (`proto/nova.proto`, `save.rs`) and come back on load, quickload and revert; a landed vessel loaded from a save is in physics at once, not held for ground. Test: save a landed vessel, load into a fresh server with no client answering ground requests, and it rests settled from its first tick (no hold, no creep, support = weight).
- [ ] Steps: failing tests → implement → pass → commit. Close #227.

## Phase E: KSP-in-the-loop

### Task 16: Harness suites rewritten

**Files:**
- Modify: `tools/ksp-harness/src/{nova.rs,nova_fleet.rs,nova_editor.rs,nova_aero.rs,scenarios.rs}`, `justfile`, `CLAUDE.md` (harness descriptions)
- New checks: `nova-placement` (puppet read-back ≤ 1 cm through floating-origin shifts on an ascent to orbit), `nova-pad` (launch from KSP's real pad scenery: stands, lifts off), `nova-break` (a dev command overloads a joint in flight: two vessels in KSP), `nova-attitude` (now: SAS hold in the server, KSP draws), `nova-aero-*` (server forces; KSP only draws), fleet warp in the tracking station through `SetWarp`.
- [ ] Steps: each suite run green: `just harness-nova`, `-fleet`, `-editor`, `-aero`, `-full`, `-failures`, `-attach`; commit; then the final whole-branch review and merge (single merge, owner's decision).
