# Attitude Control and Actuator Allocation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** RCS thrusters, reaction wheels and engine gimbals turn and translate Nova vessels through one allocator on the server, with SAS on the server, exact propellant and power accounting, and KSP only reporting and applying.

**Architecture:** A new `attitude` module in `nova-server` (mass properties, actuator model, a lexicographic LP allocator on HiGHS, prediction and SAS hold) runs in `Core::on_frame` for every controlled vessel. Its per-part settings go out in the existing `PartOutput` fields; KSP reports which answer it applied, and the resource solver books RCS and wheel draw for the step from that answer before the world advances. KSP measures actuator geometry at install, reports flexed actuator poses each frame, and applies gimbal, nozzle and wheel settings as they come.

**Tech Stack:** Rust (`nova-server`, `nova-highs`, `nova-solver`, `scripted-client`, `ksp-harness`), C# .NET 4.8 (`plugins/Nova.Client`, Harmony), protobuf (`proto/nova_control.proto`, `nova_topics.proto`, `nova.proto`), Svelte/TypeScript (`ui/apps/nova`).

**Spec:** `docs/superpowers/specs/2026-12-16-attitude-allocation-design.md` (read it first; every task argues from it).

## Global Constraints

- The core stays synchronous and deterministic: no IO, no wall clock; nothing a peer sends may panic it; the same frames give the same bytes on any number of workers (`tests/threads.rs`).
- `highs-sys` stays pinned at `=1.14.2`; every `Highs` handle at `threads = 1` (`Highs::new` does it). Add `nova-highs` as a path dependency of `nova-server`.
- Bump `PROTOCOL_VERSION_CURRENT` in `nova_control.proto` (now 18) and `nova_topics.proto` (now 26) in the task that first changes each; once per file on this branch is enough. Run `just proto`, `just ui-proto` after proto changes. No migration code.
- Units SI; definition keys keep their unit suffixes. Vectors on the wire are protocol axes (right-handed, KSP's Y and Z swapped, a part's stack axis is +Z), as `world::relative_pose` gives them.
- One reach rule: RCS reaches tanks by `world::tank_feeds_stage`. Never a debit outside the solver.
- Tests cite rule ids (`CTL-n` from the new `specs/design/control.md`, ENG-17, ENG-19, POW-20, POW-22, CMD-4, CMD-5). Numbers come from the design and the definitions, never tuned to fixtures.
- Specs state intent only; every gap between spec and code is a `porting` issue.
- Commits end with the HAPI and Claude co-author lines used on this branch.

## Review Focus

1. **A vessel with no actuators, or none available** (all RCS off, engine off, no wheel): authority is zero on every axis; input and SAS demand become zero torque, never NaN or a solver error (Task 8, Task 10).
2. **Malformed or hostile input**: NaN, infinite or out-of-range `Controls` axes, poses for parts the vessel does not have, `applied` greater than any seq sent or from before a quickload: clamped or ignored, never a panic, never booked (Task 10).
3. **Structure changes mid-allocation**: staging, breakage or a `Separate` while answers are in flight: settings for parts that left go nowhere and are not booked on either vessel; the in-flight ring is cleared on restructure (Task 10, Task 11).
4. **Going on rails or into time warp while RCS fires**: a packed vessel gets no allocation, its applied allocation is zero from the step it packs, and nothing keeps draining (Task 10, Task 11).
5. **Running dry inside a step**: a hydrazine tank or wheel store empties partway through a step; the solver gives what it has, nothing goes negative, and the next answer drops the nozzles (Task 11).

---

### Task 1: Specs and issues

**Files:**
- Create: `specs/design/control.md`
- Modify: `specs/design/README.md`, `specs/design/engines.md` (ENG-17, ENG-19), `specs/design/command.md` (CMD-4, CMD-5), `specs/design/power.md` (POW-20 open question), `specs/architecture.md` (§2 D23 revised, new D27; §3 ownership rows; §5.1), `specs/roadmap.md` (command and control), `specs/topic-protocol.md` (new `VESSEL_CONTROL` topic and its operations)

- [ ] **Step 1: Write `control.md`** in the house style (read `specs/design/README.md` and `power.md` first): rules `CTL-1`… stated in the present tense, no UI, no status. Cover, from the design's "Design" section: which vessels are controlled (POW-20 in control; active vs others with SAS on); the player's input as fractions of authority; SAS on/off, mode `hold`, the hold behaviour on input and release; RCS on/off; the control point and its default; the whole-torque target and cancelling with gimbals then wheels, never RCS; serving the demand, rotation before translation, direction kept when saturated; priority gimbal, wheel, RCS; gimbals torque only; authority per axis each way, RCS included while on; engine roles and throttle trim as intent (one rule, marked as such by its wording, not as status). Number the rules so tests can cite them; record the numbering in the commit message.
- [ ] **Step 2: Edit the other specs.** ENG-17 and ENG-19 point at `control.md`. CMD-4: SAS spends nothing; the player's input costs the input cost times the largest axis of rotation and translation, per second held. CMD-5: input dropped, SAS still holds. POW-20: out of control takes away attitude control (SAS, input, allocation); the open question keeps throttle, staging and crewed pods. Architecture: D23 becomes "SAS, its modes and actuator allocation are the server's; KSP reports input, kinematics and actuator poses, applies the settings it is sent, and integrates"; D27 states the force principle from the design; §3 ownership rows for attitude control and actuator forces; §5.1 gains `applied`, actuator poses and booking. Roadmap's command-and-control entry: settled. Topic protocol: `VESSEL_CONTROL` payload (`sas`, `sas_mode`, `rcs`, `control_point`, `in_control`, authority torque and force each axis each way) and ops `SetSas`, `SetRcs`.
- [ ] **Step 3: File issues** with `gh issue create --label porting`: one per `CTL` rule the code will not yet meet when this branch ends (engine roles and throttle trim; SAS modes beyond hold; choosing the control point), and two architecture issues (gravity as a server force; aerodynamics as server forces, with the value-plus-rate-of-change idea). Note #45, #47, #127, #159 to be closed by Task 17.
- [ ] **Step 4: Commit** `docs(attitude): control spec, D23 revised, D27` (paths named explicitly).

---

### Task 2: Typed definitions for RCS, wheels and gimbals; fixture parts

**Files:**
- Modify: `server/nova-server/src/defs.rs`, `server/nova-server/src/catalog.rs`
- Create: fixture parts under `server/nova-server/fixtures/GameData/NovaFixture/` (`PART` configs) and `.../Nova/Data/` (definitions): `rcsBlock`, `wheelCore`, `gimbalEngine`
- Test: `server/nova-server/src/defs.rs` (unit tests), `server/nova-server/tests/definitions.rs`

**Interfaces:**
- Produces (catalog.rs):
  - `pub struct RcsDef { pub thrust_n: f64, pub isp_s: f64, pub propellants: Vec<Propellant>, pub thruster_transform: String }` and `RcsDef::max_volume_flows(&self) -> Vec<(String, f64)>` (litres per second per nozzle at full throttle, as `EngineDef::max_volume_flows` does for engines).
  - `pub struct WheelDef { pub torque_nm: [f64; 3] /* pitch, yaw, roll */, pub power_w: f64 }`
  - `pub struct GimbalDef { pub range_deg: f64, pub transform: String }`
  - New fields: `PartDef.rcs: Option<RcsDef>`, `PartDef.wheel: Option<WheelDef>`, `EngineDef.gimbal: Option<GimbalDef>`.
  - `thruster_transform` defaults to `"RCSthruster"`, gimbal `transform` to the engine's `thrust_transform`.

- [ ] **Step 1: Write failing tests.** In `defs.rs` tests: the existing test at ~:1969 that asserts `p.inert["reaction_wheel"]`, `p.inert["rcs"]` and `p.unused["engine.gimbal"]` becomes assertions on the typed defs (`p.wheel.unwrap().torque_nm == [5000.0; 3]`, `power_w == 250.0`; `p.rcs.unwrap().thrust_n == 1000.0`, `isp_s == 230.0`, `thruster_transform == "RCSthruster"`; `p.engine.unwrap().gimbal.unwrap().range_deg == 3.0`). In `tests/definitions.rs`: every shipped definition still loads (`shipped_catalog()`), and the shipped `probeCoreOcto.v2` has `wheel.torque_nm == [300.0; 3]`, `power_w == 15.0`, `liquidEngine2.v2` has gimbal `range_deg == 3.0`.
- [ ] **Step 2: Run** `cargo test -p nova-server defs` — expect FAIL (fields missing).
- [ ] **Step 3: Implement.** Remove `"reaction_wheel"` and `"rcs"` from `INERT_COMPONENTS` and their entries from the `spans` array (~:1291); remove `"engine.gimbal"` from `UNUSED_ATTRIBUTES`. Convert `RcsDoc`, `ReactionWheelDoc` and `GimbalDoc` in `fn part` following the radiator precedent (commit `d4c3638`). Keep the existing propellant check for RCS.
- [ ] **Step 4: Add the fixture parts** (follow an existing fixture's `PART` config and definition; list them in `catalog.rs`'s fixture file list, ~:1053):
  - `rcsBlock`: `[rcs] thrust_n = 1000, isp_s = 230, Hydrazine ratio 1`, dry mass 50 kg, surface attach node.
  - `wheelCore`: `command = true`, a `[probe]` like the fixture `probeCore`'s, `[reaction_wheel] 5000/5000/5000 N·m, power_w = 250`, an avionics load like `probeCore`'s, and a battery big enough for 10 minutes of the wheel at one axis.
  - `gimbalEngine`: a copy of `vacEngine` with `[engine.gimbal] range_deg = 5`.
- [ ] **Step 5: Run** `cargo test -p nova-server` — expect PASS (and nothing else moved: the existing fixture parts are untouched).
- [ ] **Step 6: Commit** `feat(defs): RCS, reaction wheels and gimbals leave the inert lists`.

---

### Task 3: Actuator geometry on the protocol and in the catalogue

**Files:**
- Modify: `proto/nova_control.proto` (`PartGeometry`, `SimulatedPart`; version → 19), `server/nova-server/src/catalog.rs`, `server/nova-server/src/core.rs` (`op_report_part_geometry` ~:3678; `SimulatedPart` filling ~:3631)
- Test: `server/nova-server/tests/definitions.rs`

**Interfaces:**
- Proto:
  - `message Nozzle { Vec3d position = 1; Vec3d direction = 2; }` (part axes, protocol convention, direction = the way the exhaust leaves; thrust is opposite).
  - `PartGeometry` gains `repeated Nozzle rcs_nozzles = 4; repeated Nozzle thrusts = 5; Vec3d gimbal_pivot = 6; Vec3d gimbal_x = 7; Vec3d gimbal_y = 8; Quatd control_rotation = 9; bool has_gimbal = 10; bool has_control = 11;` `gimbal_x`/`gimbal_y` are the gimbal transform's own x and y axes in part axes (the axes KSP rotates it about); `control_rotation` is the part's control reference orientation relative to the part (identity when the part has no control point of its own).
  - `SimulatedPart` gains `string rcs_transform`, `string gimbal_transform` (from the definition, empty when none).
- Rust (catalog.rs): `pub struct ActuatorGeometry { pub rcs_nozzles: Vec<Nozzle>, pub thrusts: Vec<Nozzle>, pub gimbal: Option<GimbalGeometry>, pub control_rotation: Option<[f64; 4]> }`, `pub struct Nozzle { pub position: [f64; 3], pub direction: [f64; 3] }`, `pub struct GimbalGeometry { pub pivot: [f64; 3], pub x: [f64; 3], pub y: [f64; 3] }`; `PartDef.geometry: ActuatorGeometry` (default empty); `Catalog::set_actuator_geometry(&mut self, name: &str, g: ActuatorGeometry)`, kept and re-applied on catalogue rebuild like `solar_geometry` (~:677, :906).

- [ ] **Step 1: Failing test** in `tests/definitions.rs`: a session reports `ReportPartGeometry` for `rcsBlock` with four nozzles and for `gimbalEngine` with a gimbal and one thrust; the catalogue's `PartDef.geometry` holds them exactly; a second `ReportInstall`-driven rebuild keeps them; a report for a name the catalogue lacks changes nothing and does not fail. Also: `SimulatedPart` for `rcsBlock` carries `rcs_transform == "RCSthruster"`, for `gimbalEngine` `gimbal_transform == "thrustTransform"` (its default).
- [ ] **Step 2: Run** `cargo test -p nova-server --test definitions geometry` — FAIL.
- [ ] **Step 3: Implement** the proto change, `just proto`, catalogue storage, the op, and `SimulatedPart` filling. Non-finite numbers in a report are ignored for that part (logged).
- [ ] **Step 4: Run** — PASS. **Step 5: Commit** `feat(protocol): actuator geometry reported by KSP`.

---

### Task 4: In control (POW-20)

**Files:**
- Modify: `server/nova-server/src/world.rs`
- Test: `server/nova-server/tests/power.rs`

**Interfaces:**
- Produces: `impl Vessel { pub fn in_control(&self) -> bool }`: true when some part with `def.command` has its avionics fully powered: `def.load_watts == 0.0` or `devices.load >= 1.0 - 1e-9`. (Avionics activity is mirrored into `Part::devices.load` from `ProcessKey::Avionics`; confirm in `resources.rs` `refresh`.)

- [ ] **Step 1: Failing test** `pow_20_out_of_control_when_avionics_unpowered` in `power.rs`: launch a craft whose battery can carry its avionics a short time with no generation; `in_control()` (read via the `VESSEL_CONTROL` topic once Task 5 exists; until then through `Rig::core.world()`) is true at launch and false after the battery is flat; a craft with no command part is never in control.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS. **Step 5: Commit** `feat(world): a vessel is in control while a command part is powered (POW-20)`.

---

### Task 5: Vessel control state, switches, save and the `VESSEL_CONTROL` topic

**Files:**
- Modify: `server/nova-server/src/world.rs`, `server/nova-server/src/save.rs`, `proto/nova.proto`, `proto/nova_topics.proto` (version → 27), `proto/nova_control.proto`, `server/nova-server/src/topics.rs`, `server/nova-server/src/core.rs`
- Test: `server/nova-server/tests/attitude.rs` (new; its own `Rig` modelled on `power.rs`'s)

**Interfaces:**
- world.rs:
  ```rust
  pub enum SasMode { Hold }
  pub struct Attitude {
      pub sas: bool, pub sas_mode: SasMode, pub rcs: bool,
      pub control_point: Option<PartId>,      // None: the default
      pub hold: Option<[f64; 4]>,              // target rotation, inertial, set by SAS
      // Not saved (filled by Tasks 9-11):
      pub poses: BTreeMap<PartId, Pose>,       // reported flexed poses, root axes
      pub sent: VecDeque<(u64, Allocation)>,   // answers in flight
      pub applied: Allocation,                 // booked for the step being advanced
      pub authority: Authority,
      pub integral: [f64; 3],
  }
  impl Vessel { pub fn control_point(&self) -> Option<PartId> } // explicit, else the first part with def.command in part order
  ```
  `Vessel.attitude: Attitude` (default: `sas = false`, `rcs = false`). `Pose`, `Allocation`, `Authority` are defined in `attitude/mod.rs` (create the module now with just these types and `Default`):
  ```rust
  pub struct Pose { pub position: [f64; 3], pub rotation: [f64; 4] }
  pub struct PartSetting { pub gimbal: [f64; 2] /* rad about gimbal x, y */, pub wheel: [f64; 3] /* N·m, root axes */, pub rcs: Vec<f64> /* 0..1 per nozzle */ }
  pub struct Allocation { pub parts: BTreeMap<PartId, PartSetting> }
  pub struct Authority { pub torque_pos: [f64; 3], pub torque_neg: [f64; 3], pub force_pos: [f64; 3], pub force_neg: [f64; 3] } // control axes: pitch, yaw, roll / right, up, forward; all >= 0
  ```
- Save: `nova.proto` `message VesselControl { bool sas = 1; uint32 sas_mode = 2; bool rcs = 3; uint32 control_point = 4; Quatd hold = 5; }` in the saved vessel; `save::vessel_to_proto` / `vessel_from_proto` carry it.
- Topic: `TOPIC_KIND_VESSEL_CONTROL` with payload `VesselControl { bool sas; SasMode sas_mode; bool rcs; uint32 control_point; bool in_control; Vec3d torque_pos; Vec3d torque_neg; Vec3d force_pos; Vec3d force_neg; }` (topic messages in `nova_topics.proto`); ops `SetSas { uint32 vessel; bool on; }`, `SetRcs { uint32 vessel; bool on; }`. `topics::Pending.control: BTreeSet<VesselId>`; `topics::control_payload(v: &Vessel, ut: f64)`.
- Control channel: commands `ToggleSas { uint32 vessel = 1; }`, `ToggleRcs { uint32 vessel = 1; }` (from KSP's keys; `vessel` 0 = active) dispatched in `control_command`; `VesselOutput.control: VesselControlState { bool sas; bool rcs; uint32 control_point; }` sent when it changes and on `full`, so KSP can mirror the lamps and set its reference transform.
- Ops: `Core::op_set_sas(&mut self, vessel: VesselId, on: bool) -> Outcome`, `op_set_rcs(...)`. Switching SAS on sets `hold` to the vessel's current rotation and clears `integral`; off clears `hold`. Refused with the vessel's title if unknown.

- [ ] **Step 1: Failing tests** in `tests/attitude.rs`: `ctl_switches_reach_topic_and_ksp` — `SetSas{on:true}` from the UI and `ToggleRcs` from KSP each show on `VESSEL_CONTROL` and in the next `FrameOutput`'s `VesselOutput.control`; `ctl_switches_saved` — quicksave, quickload, switches and control point unchanged, `hold` unchanged; `ctl_default_control_point` — the first command part; `set_sas_unknown_vessel_refused` — status `UNKNOWN_TARGET`, no panic.
- [ ] **Step 2: Run** `cargo test -p nova-server --test attitude` — FAIL.
- [ ] **Step 3: Implement**; `just proto`, `just ui-proto`.
- [ ] **Step 4: Run** — PASS; `cargo test -p nova-server` all green. **Step 5: Commit** `feat(attitude): SAS and RCS switches, saved, on VESSEL_CONTROL`.

---

### Task 6: Mass properties

**Files:**
- Create: `server/nova-server/src/attitude/mass.rs`
- Test: same file (`#[cfg(test)]`)

**Interfaces:**
- `pub struct MassProps { pub mass: f64, pub com: [f64; 3], pub inertia: [[f64; 3]; 3] }` in root axes, about `com`.
- `pub fn pose_of(vessel: &Vessel, part: PartId) -> Option<Pose>`: the reported flexed pose (`attitude.poses`) if any, else the rest pose (`world::relative_pose`).
- `pub fn mass_props(vessel: &Vessel, ut: f64) -> MassProps`: each part a uniform box of its `PartDef.bounds` (a 1.25 m cube when it has none) at its mass `Part::mass(ut)`, placed by `pose_of`; parallel-axis sum.

- [ ] **Step 1: Failing tests:** one part → `com` at its pose, inertia = the box formula; two equal parts 2 m apart on +Z → `com` midway, `I_xx = I_yy` = 2·box + 2·m·1², `I_zz` = 2·box; inertia symmetric and positive definite for a random craft; a reported pose overrides the rest pose; a massless vessel gives `mass == 0` and zero inertia, no NaN.
- [ ] **Step 2: Run** `cargo test -p nova-server attitude::mass` — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS. **Step 5: Commit** `feat(attitude): mass properties from poses`.

---

### Task 7: The actuator model and the engines' own torque

**Files:**
- Create: `server/nova-server/src/attitude/actuators.rs`
- Modify: `server/nova-server/src/world.rs` (`rcs_has_propellant`)
- Test: same file

**Interfaces:**
- `pub enum Kind { Gimbal { axis: usize }, Wheel { axis: usize }, Nozzle { index: usize } }`
- `pub struct Column { pub part: PartId, pub kind: Kind, pub torque: [f64; 3], pub force: [f64; 3], pub lo: f64, pub hi: f64, pub tier: u8 /* 0 gimbal, 1 wheel, 2 RCS */ }` — torque and force per unit of the variable, root axes, about `com`.
- `pub struct Actuators { pub columns: Vec<Column> }`
- `pub fn actuators(vessel: &Vessel, ut: f64, mass: &MassProps) -> Actuators`
- `pub fn engine_torque(vessel: &Vessel, mass: &MassProps) -> [f64; 3]`: each burning engine's `Part::thrust()` split equally over its `geometry.thrusts`, applied opposite each nozzle's direction at its position (through `pose_of`), torque about `com`.
- `pub fn rcs_has_propellant(vessel: &Vessel, part: &Part) -> bool` in world.rs: some tank reached by `tank_feeds_stage` from the part's stage holds every propellant of its `RcsDef` above zero.

Rules (cite ENG-17, ENG-19, POW-22, CTL):
- Gimbal: two columns (axis 0 = gimbal x, 1 = gimbal y), variable in radians, bounds ±`range_deg`·π/180; torque per radian = derivative of the thrust's torque about `com` when the thrust direction is turned about that axis at the pivot (linearised at zero deflection); `force` zero (gimbals are torque only). Absent when the engine is off, shut down or giving no thrust, or the part has no gimbal geometry.
- Wheel: three columns, variable in N·m about the control point's pitch, yaw and roll axes mapped to root axes; bounds ±`torque_nm[axis]`. (Task 11 adds the POW-22 store and scales these bounds by its supply.)
- Nozzle: one column per reported nozzle, variable 0..1; force = `thrust_n` opposite the nozzle's direction (rotated by the part's pose), torque = r × force. Absent when `attitude.rcs` is off or `rcs_has_propellant` is false.
- `pub fn control_axes(vessel: &Vessel) -> [[f64; 3]; 3]` (pitch, yaw, roll unit vectors in root axes) from the control point's pose and `geometry.control_rotation`, mapping KSP's convention (pitch about the reference transform's x, roll about its y, yaw about its z, in KSP axes) through the Y/Z swap. One function; Task 16 checks its signs in KSP.

- [ ] **Step 1: Failing tests:** a nozzle at (1,0,0) firing along −Y (thrust +Y) gives torque (0,0,1000) per unit and force (0,1000,0); RCS off → no nozzle columns; an empty hydrazine tank → no nozzle columns; an engine on the axis at full thrust gives zero `engine_torque`, offset 0.1 m sideways gives thrust × 0.1; a gimbal column's torque equals the finite difference of `engine_torque` for a 1e-6 rad turn (tolerance 1e-6 relative); an engine at zero throttle has no gimbal columns; wheel bounds equal the definition's torques.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS. **Step 5: Commit** `feat(attitude): actuator columns and engine torque`.

---

### Task 8: The allocator and authority

**Files:**
- Create: `server/nova-server/src/attitude/allocate.rs`
- Modify: `server/nova-server/Cargo.toml` (`nova-highs = { path = "../nova-highs" }`)
- Test: same file, plus property tests over random craft (seeded, deterministic)

**Interfaces:**
- `pub struct Demand { pub torque: [f64; 3], pub force: [f64; 3] }` (N·m, N, root axes)
- `pub fn allocate(acts: &Actuators, engine_torque: [f64; 3], demand: &Demand) -> Allocation`
- `pub fn authority(acts: &Actuators, axes: &[[f64; 3]; 3]) -> Authority`

Algorithm (the design's lexicographic LP; build with `nova_highs::Highs`, `add_column`, `add_row`, `set_col_cost`, `set_col_bounds`, `try_solve`; a solve error gives the zero allocation, logged, never a panic):

```
stage 0 (cancel): columns of tier 0 and 1 only; minimise Σ|e_i| (slack pairs) with
                  T_eng + Σ torque·x = e.                      → e0 (what is left)
stage 1 (torque): all columns; maximise s_t in [0,1] with
                  T_eng + Σ torque·x = e0 + s_t·demand.torque.  → fix s_t (minus 1e-9)
stage 2 (force):  add rows Σ force·x = s_f·demand.force, maximise s_f in [0,1],
                  keeping stage 1's rows.                       → fix s_f
stage 3 (cost):   minimise Σ_tier w_tier·|x| with w = (0, 1, 1e3) per unit of each
                  column's torque-or-force magnitude, plus 1e-6·|x| on gimbals
                  so they centre when nothing asks for them.
```
Absolute values use the standard split (x = x⁺ − x⁻) for gimbal and wheel columns; nozzles are already ≥ 0. Stray force from nozzles used for torque is held to `s_f·demand.force` by stage 2's rows, so a pure rotation produces no net RCS force when the vessel can avoid it; if it cannot, stage 2 is infeasible at s_f = 0 — relax with slack in stage 2 minimised instead of failing.

`authority`: for each control axis a and sign, maximise the torque along `±axes[a]` with zero torque on the other two control axes and no net force, all columns; the same for force with nozzles only. Negative results clamp to 0.

- [ ] **Step 1: Failing tests (cite CTL rules):**
  - `within_authority_whole_torque_matches`: random craft and demands at half authority → `T_eng + Σ` = `e0 + demand.torque` within 1e-6·scale.
  - `no_demand_cancels_with_gimbal_and_wheels_not_rcs`: offset engine + gimbal + RCS on, zero demand → net torque ≈ 0, every nozzle 0.
  - `uncancellable_lean_left_for_sas`: offset engine, no gimbal, no wheel, RCS on, zero demand → nozzles 0, net torque = engine torque.
  - `saturated_keeps_direction`: demand 10× authority → delivered torque parallel to demand (angle < 1e-6 rad); same for force.
  - `rotation_before_translation`: torque and force each beyond what nozzles can give together → torque scale ≥ the scale achieved with force alone removed.
  - `priority`: demand a wheel alone can meet → nozzles 0; demand a gimbal alone can meet → wheels 0 and nozzles 0.
  - `pure_translation_no_torque`: symmetric RCS → net torque 0 within 1e-6.
  - `bounds_hold`: every variable within its column bounds on 1000 random cases.
  - `no_actuators`: empty `Actuators` → empty allocation, authority all zero, no NaN.
  - `deterministic`: the same inputs twice → identical bytes (`format!("{:?}")`).
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS. **Step 5: Commit** `feat(attitude): lexicographic allocator and authority`.

---

### Task 9: Prediction and SAS hold

**Files:**
- Create: `server/nova-server/src/attitude/sas.rs`
- Test: same file

**Interfaces:**
- `pub struct State { pub rotation: [f64; 4], pub angular_velocity: [f64; 3] }` (inertial, root part, as `world::Kinematics`)
- `pub fn predict(state: &State, mass: &MassProps, in_flight: &[(f64, [f64; 3])]) -> State`: steps rigid rotation (Euler's equations with the inertia tensor rotated into the inertial frame) through each `(duration, torque in root axes)` in order.
- `pub fn hold_torque(state: &State, target: [f64; 4], mass: &MassProps, authority: &Authority, axes: &[[f64; 3]; 3], integral: &mut [f64; 3], dt: f64) -> [f64; 3]`: a torque demand in root axes, within authority. Control law is the builder's (design: PID or time-to-stop), gains derived from inertia and authority so the same code suits a 1 t probe and a 30 t lander.
- `pub fn released(input: &[f64; 6]) -> bool` and the release rule: while any rotation input is non-zero, SAS gives no torque on the axes with input and damps angular rate on the others; when all rotation input returns to zero, the hold target becomes the current predicted rotation.

- [ ] **Step 1: Failing tests:**
  - `predict_free_rotation_conserves_momentum`: torque-free spin about a principal axis unchanged after 100 steps; angular momentum magnitude conserved within 1e-9 for a non-principal spin.
  - `predict_applies_torque`: constant torque about a principal axis for t gives ω = τt/I.
  - `hold_settles_one_frame` (cite CTL hold rule): a closed loop with a toy rigid body (`predict` used as the plant), dt 0.02, answers applied one step late; from 10° off and 0.2 rad/s → within 0.1° and 0.001 rad/s in 10 s, overshoot below 2°, no sustained oscillation (the error's last 2 s peak-to-peak < 0.05°).
  - `hold_stable_four_frames`: the same with four steps of delay → converges (error at 30 s < 0.5°).
  - `hold_respects_authority`: output within `authority` on every axis.
  - `release_recaptures`: input on pitch for 1 s, then released → target = rotation at release, held.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** — PASS. **Step 5: Commit** `feat(attitude): prediction and SAS hold`.

---

### Task 10: The core: input, which vessels, allocation, outputs, in-flight ring

**Files:**
- Modify: `proto/nova_control.proto` (`FrameInput.applied = 11`; `VesselInput.poses = 5: repeated PartPose { uint32 part; Vec3d position; Quatd rotation; }`; `PartOutput` comments updated), `server/nova-server/src/core.rs` (`on_frame` ~:1990, `part_output` ~:315), `server/nova-server/src/attitude/mod.rs`
- Test: `server/nova-server/tests/attitude.rs`

**Interfaces:**
- `pub fn control_vessel(vessel: &mut Vessel, input: Option<&[f64; 6]>, ut: f64, dt: f64, delay: usize) -> Option<Allocation>` in `attitude/mod.rs`: runs `mass_props`, `actuators`, `authority` (stored in `attitude.authority`), prediction over the in-flight ring, SAS hold if on, demand from input fractions × authority (each sign's own), `allocate`. Returns `None` for a vessel that is not controlled.
- In `on_frame`, in this order:
  1. **Before `advance_to`**: for each vessel in `frame.vessels`, store `poses` (non-finite or unknown parts dropped); set `attitude.applied` = the newest entry of `attitude.sent` with seq ≤ `frame.applied` (zero allocation if none, if the vessel is packed, or after an epoch change); drop older entries; if `applied` changed, `v.dirty = true`. Then `solve_dirty()` so the step (previous UT → frame UT) is booked from it (Task 11 makes the solver use it).
  2. Advance as today.
  3. Controls: read pitch, yaw, roll, translation; non-finite → 0; clamp to −1..1. If `!v.authority(ut)` (CMD-5) the input is zero and costs nothing; else charge `input_cost_bytes × max |axis| × dt` (CMD-4), next to the throttle charge.
  4. Which vessels: the active vessel if `in_control()`; any other unpacked vessel in the bubble if `in_control()` and `attitude.sas`. Others: allocation = zero.
  5. `control_vessel` for each; push `(frame.seq, allocation)` onto `attitude.sent`; parts whose setting changed go into `out_parts`; authority changes beyond 2 % go into `pending.control`.
  6. `part_output` fills `gimbal` (x, y radians), `rcs_throttles`, `wheel_torque` from the newest sent allocation.
  `delay` = `frame.seq − 1 − frame.applied`, clamped to 0..8; `dt` = frame UT − previous frame UT (0 on the first frame: no allocation).
- `attitude.sent` and `applied` are cleared whenever a vessel's structure changes (`restructure`, separation, breakage, dock) and on every new epoch.

- [ ] **Step 1: Failing tests** (drive the core in-process with the `attitude.rs` Rig, crafts built with `World::launch_craft` from `wheelCore`, `monoTank`, `rcsBlock` ×4 placed radially, `gimbalEngine`; geometry sent with `ReportPartGeometry` as KSP would):
  - `ctl_input_pitch_uses_wheel_first`: pitch input 0.5 → `wheel_torque` non-zero on `wheelCore`, every `rcs_throttles` entry 0.
  - `ctl_input_beyond_wheel_fires_rcs`: pitch input 1.0 with RCS on and a wheel weaker than the demand → some nozzle > 0.
  - `ctl_translation_fires_rcs_without_torque`.
  - `eng_17_gimbal_cancels_offset_engine`: `gimbalEngine` offset from the axis, throttle 1, no input → `gimbal` non-zero, nozzles 0.
  - `cmd_4_input_spends_commands_sas_does_not`; `cmd_5_no_authority_drops_input_sas_holds`.
  - `pow_20_out_of_control_does_nothing`: flat battery → every setting zero.
  - `background_vessel_acts_only_with_sas` (two vessels in the bubble).
  - Review Focus 1–4: `no_actuators_no_nan`, `hostile_controls_and_poses_ignored` (NaN axes, poses for missing parts, `applied` = u64::MAX, `applied` from before a quickload), `separation_clears_in_flight`, `packed_vessel_gets_nothing`.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement**; `just proto`. **Step 4: Run** `cargo test -p nova-server` — PASS, including `tests/threads.rs`. **Step 5: Commit** `feat(attitude): SAS and allocation in the frame exchange`.

---

### Task 11: Accounting: RCS propellant and wheel stores

**Files:**
- Modify: `server/nova-server/src/resources.rs` (`Layout::build` ~:352, `sync_demands` ~:1214, `refresh` ~:1280, `ProcessKey` ~:249, `StoreKey` ~:234), `server/nova-server/src/attitude/actuators.rs` (wheel bounds), `server/nova-server/src/world.rs` (`Part.wheel: Option<WheelState>`, `Devices.rcs`, `Devices.wheel`), `server/nova-server/src/save.rs` (wheel store into the existing `ReactionWheelState { refill_active, buffer }`, nova.proto :403)
- Test: `server/nova-server/tests/attitude.rs`, `server/nova-server/tests/power.rs`

**Interfaces:**
- `ProcessKey::Rcs(PartId)`: a load in `CLASS_ENGINE`, one input per propellant from `fluids.stage(&mut b, stage, name)` at `RcsDef::max_volume_flows` × nozzle count; demand = mean of `attitude.applied`'s nozzle throttles for the part (so propellant = Σ throttle × per-nozzle flow).
- `StoreKey::Wheel(PartId)`: a store of `10 s × power_w` (POW-22), launched full; `ProcessKey::Wheel(PartId)`: a load drawing from that store at `power_w × Σ_axis |wheel torque_axis| / torque_nm_axis` (rated power per axis at full torque); `ProcessKey::WheelRefill(PartId)`: a load in `CLASS_LOW` from `bus` into the store at `power_w`, started when the store falls to 10 % and stopped when full (watch pattern of the fuel-cell manifold refill, ~:526–561). `devices.wheel` = the wheel draw's activity. In `attitude/actuators.rs` (Task 7), wheel bounds become ±`torque_nm[axis]` × (1 while the store holds charge, else `devices.wheel`).
- `devices.rcs` = the RCS process's activity (what the solver could give).

- [ ] **Step 1: Failing tests:**
  - `eng_19_rcs_propellant_matches_impulse`: fire a fixed pattern for 10 s through the Rig, reporting `applied` = each frame's own seq − 1 → hydrazine burned (kg) = Σ applied impulse / (230 × 9.80665) within 1e-6 relative.
  - `booking_is_exact_under_delay`: the same with `applied` lagging 3 frames and varying → burned = impulse of what was reported applied.
  - `pow_22_wheel_store_drains_and_refills`: full pitch on a wheel for 15 s → store falls to 10 %, refill starts from the bus at `power_w`; energy drawn = ∫ power dt.
  - `pow_22_wheel_store_empty_bus_short_limits_torque`: no battery, empty store → wheel bound = supply fraction.
  - Review Focus 4–5: `rcs_runs_dry_in_step` (tank emptied mid-step: level never negative, next answer's nozzles 0); `on_rails_stops_draw`.
  - Saves: wheel store level and refill state round-trip.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** `cargo test -p nova-server` — PASS. **Step 5: Commit** `feat(resources): RCS propellant and reaction-wheel stores booked from what KSP applied`.

---

### Task 12: Scripted client rotation and end-to-end flights

**Files:**
- Modify: `tools/scripted-client/src/physics.rs`, `tools/scripted-client/src/client.rs` (`SimVessel::kinematics` ~:73, `integrate` ~:673, `step` ~:794, `apply_output` ~:877), `tools/scripted-client/src/lib.rs` (doc), `server/nova-server/src/crafts.rs` (fixture craft `attitude`)
- Test: `server/nova-server/tests/flight.rs` (or new `tests/attitude_flight.rs`)

**Interfaces:**
- scripted client: per vessel `rotation: [f64; 4]`, `angular_velocity: [f64; 3]`, inertia from the server's craft (the client computes it from part masses and rest poses it already has; a box per part as Task 6, or a fixed inertia per craft passed in tests: the builder's choice, documented); `integrate` applies `wheel_torque`, nozzle forces (geometry it reported), gimbal-deflected thrust, and rotates; sends `rotation`, `angular_velocity`, `poses` (rest poses), `applied`.
- `pub answer_delay: usize` (0..=4): outputs are applied that many steps after they arrive; `pub input: [f64; 6]` sent in `Controls`; `report_geometry()` sends `ReportPartGeometry` for the fixture parts from a table in the scripted client (the same numbers Task 10's tests use).
- crafts.rs: fixture craft `attitude`: `wheelCore` root, `monoTank`, `gimbalEngine`, four `rcsBlock`s placed radially on `monoTank` at 90° (explicit placements; add a helper beside `stack` if needed).

- [ ] **Step 1: Failing tests** (real server process via `TestServer`): `sas_holds_after_kick` (SAS on, a 0.5 rad/s kick, settles within the Task 9 bounds at delay 1, converges at delay 4); `rcs_turn_and_translate` (RCS on, pitch input 1 for 2 s turns the craft; translation input moves it with angular velocity staying below 0.01 rad/s); `gimbal_burn_straight` (offset engine burning with SAS off holds heading within 1°).
- [ ] **Step 2: Run** `just server-test` — FAIL. **Step 3: Implement.** **Step 4: Run** `just server-test` — PASS. **Step 5: Commit** `feat(scripted-client): rigid-body rotation; attitude flights end to end`.

---

### Task 13: Benchmark

**Files:**
- Create: `server/nova-server/benches/attitude.rs` (`harness = false`, add to `Cargo.toml`)

- [ ] **Step 1:** Measure per frame, for the `attitude` craft and for a 40-part craft with 16 RCS blocks: `control_vessel` (all stages) and the group re-solve after an `applied` change. Print median and p99.
- [ ] **Step 2: Run** `cargo bench -p nova-server --bench attitude`. If either p99 exceeds 1 ms per vessel, implement the design's fallback (hold each allocation for a fixed window of N frames, N chosen to bring p99 under 1 ms; record N and the numbers in the commit message); otherwise record the numbers.
- [ ] **Step 3: Commit** `bench(attitude): allocation and booking per frame`.

---

### Task 14: KSP client: geometry, applying settings, reporting

**Files:**
- Modify: `plugins/Nova.Client/Install.cs` (`TakeOver` ~:267: measure before modules are stripped at :320), `plugins/Nova.Client/NovaPartModule.cs`, `plugins/Nova.Client/FrameExchange.cs` (`SendFrame` ~:82, `OnFrameOutput` ~:157), `plugins/Nova.Client/NovaClient.cs` (`Handle` ~:238), `plugins/Nova.Client/Patches.cs`, `plugins/Nova.Client/TestHooks.cs`

**Interfaces:**
- Install: per simulated part, with the base variant applied: RCS nozzles = active transforms named `simulated.RcsTransform` (position, `up` direction like stock `ModuleRCS` unless the old module's `useZaxis`, in which case `forward`), thrust transforms named `ThrustTransform` (direction `forward`), gimbal transform named `GimbalTransform` (pivot, local x, y), control rotation from `ModuleCommand`'s default control point or `ModuleDockingNode.controlTransformName` when present (identity otherwise) — all through the same part-axes conversion as `sun_axis`. Sent in the existing `ReportPartGeometry`.
- `NovaPartModule` gains `rcsTransformName`, `gimbalTransformName` (set in `TakeOver`), caches nozzle and gimbal transforms and the gimbal's initial local rotation. In `FixedUpdate`, before thrust: pose the gimbal (`initial × Euler about local x by gimbal.x, about local y by gimbal.y`, radians → degrees); after thrust: each nozzle `AddForceAtPosition(-dir × thrust_n/1000 × throttle, pos)` (kN), wheel `part.rb.AddTorque(rootRotation × swap(wheel_torque) / 1000)` (kN·m). Unpacked only.
- `SendFrame`: `frame.Applied = lastOutputSeq`; per live vessel, `Poses` for parts with a `NovaPartModule` that has thrust, RCS, gimbal or wheel data, and the control point (root axes, `Frames` conversion as `relative_pose`); `Controls` axes from `FlightInputHandler.state` minus its trims (`pitchTrim`, `yawTrim`, `rollTrim`).
- Switches: `VesselOutput.control` mirrored into `vessel.ActionGroups` SAS and RCS under a guard flag; Harmony prefixes on `ActionGroupList.ToggleGroup` and `SetGroup` for `KSPActionGroup.SAS` and `RCS` (when `InCharge`, in flight, not under the guard) send `ToggleSas` / `ToggleRcs` (`Send(...)`) and return false; `VesselAutopilot.Update` prefixed to return false (stock SAS never acts). Control point: on a change, `vessel.SetReferenceTransform(part)` after `part.SetReferenceTransform(child transform with control_rotation)`.
- TestHooks: `op=input` (`pitch`, `yaw`, `roll`, `x`, `y`, `z`) sets an override that `SendFrame` uses instead of stock's state until cleared; `op=vessels` gains per vessel `sas`, `rcs` and per part `gimbal`, `rcs_throttles`, `wheel_torque`.

- [ ] **Step 1:** Implement; `just client-build` — builds with no warnings new to these files.
- [ ] **Step 2:** `just harness-nova` — every existing scenario still passes (geometry and the new fields change nothing for the slice when SAS and RCS are off and no input is given).
- [ ] **Step 3: Commit** `feat(client): actuator geometry, settings applied, input and poses reported`.

---

### Task 15: UI lamps through the server

**Files:**
- Modify: `ui/apps/nova/src/FlightHud.svelte` (~:75–82), the topic-client bindings for `VESSEL_CONTROL` (`ui/packages/topic-client`), its mock (`ui/packages/topic-client/mock/`)
- Test: topic-client vitest for the new topic and ops

- [ ] **Step 1: Failing test:** the mock serves `VESSEL_CONTROL`; a `setSas(vessel, true)` op through the client reaches the mock and the topic updates.
- [ ] **Step 2: Run** `just ui-test` — FAIL. **Step 3: Implement**: the lamps read `sas`/`rcs` from `VESSEL_CONTROL` in server mode (`util/server-mode.ts`), Dragonglass's state otherwise; clicks send `SetSas` / `SetRcs` in server mode. **Step 4: Run** `just ui-test`, `just ui-typecheck` — PASS. **Step 5: Commit** `feat(ui): SAS and RCS lamps switch through the server`.

---

### Task 16: KSP-in-the-loop scenario `nova-attitude`

**Files:**
- Modify: `server/nova-server/src/crafts.rs` (fixture craft `attitude-stock`: `probeCoreOcto.v2` root (its wheel), `fuelTank`, `liquidEngine2.v2` (gimbal), four `RCSblock.01.small` radial on the tank, one hydrazine tank: `radialRCSTank`), `justfile` (`nova_parts` gains `RCSblock.01.small,radialRCSTank`; `harness-nova` list gains `nova-attitude`), `server/nova-server/fixtures/extracted/attach-nodes.toml` (regenerated), `tools/ksp-harness/src/nova.rs`

- [ ] **Step 1:** `just extract-attach-nodes` after adding the parts; `nova-launch` passes.
- [ ] **Step 2: Write the scenario** `nova-attitude` (pattern of `launch()` ~:612): launch `attitude-stock`; wait `flight_ready`; `op=input pitch=1` for 1 s with RCS off → angular velocity about pitch grows, every `rcs_throttles` 0, `wheel_torque` non-zero; same with RCS on and a larger demand → some nozzle fires and hydrazine on `VESSEL_TANKS` falls; translation `op=input x=1` → velocity changes sideways, angular velocity < 0.02 rad/s; `ToggleSas` via stock's key path (driver `action_group` SAS) → `VESSEL_CONTROL.sas` true, after a kick the rotation settles within 2 s to under 0.5°; positive pitch input pitches the nose the way stock does (checks `control_axes` signs); throttle up with the gimbal engine → `gimbal` non-zero while heading holds.
- [ ] **Step 3: Run** `just harness-nova nova-attitude` — PASS; then the full `just harness-nova` — PASS.
- [ ] **Step 4: Commit** `test(harness): nova-attitude flies wheels, RCS and gimbal in KSP`.

---

### Task 17: Close out

**Files:**
- Modify: `CLAUDE.md` (inert lists; "The client owns SAS…" settled decision → server; a line on attitude like the other subsystem lines; `harness-nova` scenario list), `tools/stock-census/README.md` only if it states RCS or wheels are inert

- [ ] **Step 1:** `just test`, `just server-test`, `just ui-test`, `just plugins-build`, `just harness-nova`, `just harness-nova-full` — all PASS.
- [ ] **Step 2:** Close #45, #47, #127, #159 with a comment naming the commits; confirm Task 1's new issues are open.
- [ ] **Step 3: Commit** `docs: CLAUDE.md for attitude control`.
