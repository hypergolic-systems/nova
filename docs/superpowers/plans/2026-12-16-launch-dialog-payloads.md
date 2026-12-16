# Launch Dialog and Payloads Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Nova's first own parts, a procedural Payload stand-in and a Payload Adapter marker, and a tabbed Launch dialog (from the space centre's pad and the editor's LAUNCH) in which the player chooses a payload craft for each Payload slot; the server composes launcher and payloads into one vessel.

**Architecture:** Dimensions are configuration in the server's craft document (`PartConfig.shape`), checked against a `[shape]` table in the part's definition; geometry is the server's (`shape.rs`). Composition is a pure function over `CraftDef`s (`compose.rs`) run by a new topic command `LaunchMission`; a draft (`SetLaunchDraft`) is evaluated on a new topic `LAUNCH_SETUP` for the dialog. KSP builds the parts' meshes from the dimensions it is sent and never sees either part outside the editor.

**Tech Stack:** Rust (nova-server, prost), protobuf (`proto/`), C# .NET 4.8 + Harmony (Nova.Client, Nova.Client.Dragonglass), Svelte 5 + `@nova/topic-client`, the KSP harness.

**Spec:** `docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md` (read it first; this plan argues from it).

## Global Constraints

- Part names: `NovaPayload`, `NovaPayloadAdapter` (no `_`: KSP turns it into `.`).
- Payload dimensions (key, min, max, default): `diameter_m` 0.625, 10.0, 2.5; `length_m` 0.25, 20.0, 4.0; `top_taper_fraction` 0.0, 0.5, 0.0 (of the length); `top_taper_end_fraction` 0.0, 1.0, 0.5 (end diameter over diameter); `bottom_taper_fraction` 0.0, 0.5, 0.0; `bottom_taper_end_fraction` 0.0, 1.0, 0.5; `mass_kg` 10.0, 200000.0, 2000.0. Tapers as fractions are this plan's encoding of "length 0 to half the part's length, to an end radius ≥ 0": no dimension can then contradict another.
- Adapter: `diameter_m` 0.3125, 10.0, 1.25. `dry_mass_kg = 0`, no components.
- **Origins at the node.** The Payload's origin is the centre of its bottom face, its body extends along +Y; the Adapter's origin is the centre of its top face, its ring (fixed 0.05 m, drawn only) extends along −Y. Each has one stack node, id `"bottom"` (Payload, orientation (0,−1,0)) or `"top"` (Adapter, orientation (0,1,0)), at the origin. The Payload also has a surface node at the origin. A dimension change therefore never moves a node or another part.
- Node size from a diameter: the index of the nearest of [0.625, 1.25, 2.5, 3.75, 5.0, 7.5, 10.0] (0..6).
- A **payload craft** has exactly one `NovaPayloadAdapter` and no `NovaPayload`. A **launcher** has at least one `NovaPayload`. Slots are numbered 0.. by the Payload parts' order in `CraftDef.parts` (tree order, parents first).
- Configuration is the server's, keyed by part id (never a `KSPField`). Proto: bump `PROTOCOL_VERSION_CURRENT` in each `.proto` changed; run `just proto` / `just ui-proto` as CLAUDE.md says.
- Every user-visible message names things by title, never by id.
- Server core stays deterministic and panic-free on any peer input.
- Commit messages end with the HAPI lines and `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **The launcher's root is the Payload part** (the player started building from it). Expected: composition still works (re-root at its neighbour). Test in Task 4: `a_launcher_built_from_its_payload_composes`.
2. **The payload craft was built from its adapter** (adapter is the root, engine its child). Expected: the mounting part becomes the root of the grafted tree. Test in Task 4: `a_payload_rooted_at_its_adapter_mounts_by_its_child`.
3. **A craft file named in `LaunchMission` was deleted or renamed after the draft was set.** Expected: refused naming the file, nothing launched, world unchanged. Test in Task 6: `a_missing_payload_file_refuses_and_changes_nothing`.
4. **Two payloads of different stage counts.** Expected: level-by-level merge and feed marks of the shorter payload shifted so each tank still feeds its own engines. Test in Task 4: `payloads_of_different_depths_merge_level_by_level`.
5. **Undo across a shape change, and a shape value outside its range or for an unknown key.** Expected: undo restores the old dimensions; bad values refused whole, document unchanged. Tests in Task 2.

---

### Task 1: Shape definitions and geometry

**Files:**
- Create: `server/nova-server/src/shape.rs`
- Modify: `server/nova-server/src/defs.rs` (format doc, `PartDoc.shape`, `ShapeDoc`, conversion in `fn part`), `server/nova-server/src/catalog.rs` (`PartDef.shape`, nodes in `rebuild`), `server/nova-server/src/lib.rs` (module)
- Create: `data/Parts/Nova/NovaPayload.toml`, `data/Parts/Nova/NovaPayloadAdapter.toml`; Modify: `data/Parts/groups.toml` (category `payload`, section `payload`, titles "Payload"), the fixture `fixtures/GameData/Nova/Data/Parts/groups.toml` (same)
- Create: `parts/NovaPayload/NovaPayload.cfg`, `parts/NovaPayloadAdapter/NovaPayloadAdapter.cfg` (KSP `PART` configs; content in Task 7, but `name` and `title` now: "Payload", "Payload Adapter")
- Modify: `server/nova-server/tests/common/mod.rs` (`payload_catalog()`)
- Test: `server/nova-server/src/shape.rs` (unit), `server/nova-server/tests/definitions.rs`

**Interfaces:**
- Produces:
  - `pub enum ShapeKind { Payload, Adapter }`
  - `pub struct DimRange { pub min: f64, pub max: f64, pub default: f64 }`
  - `pub struct ShapeDef { pub kind: ShapeKind, pub dims: BTreeMap<String, DimRange> }`; `PartDef.shape: Option<ShapeDef>`
  - `pub type ShapeValues = BTreeMap<String, f64>` (only keys the player set; the rest are defaults)
  - `pub struct PayloadDims { pub diameter: f64, pub length: f64, pub top_taper: f64, pub top_end: f64, pub bottom_taper: f64, pub bottom_end: f64, pub mass: f64 }` (tapers and ends resolved to metres)
  - `pub enum Shape { Payload(PayloadDims), Adapter { diameter: f64 } }`
  - `pub fn check(def: &ShapeDef, values: &ShapeValues) -> Result<(), String>`
  - `pub fn resolve(def: &ShapeDef, values: &ShapeValues) -> Shape`
  - `pub fn node_size(diameter: f64) -> i32`
  - `pub fn nodes(def: &ShapeDef) -> (Vec<AttachNode>, Option<AttachNode>)` (stack nodes, surface node; at defaults)
  - `pub fn radius_at(p: &PayloadDims, y: f64) -> Option<f64>` (`None` outside 0..=length)
  - `pub fn excess(p: &PayloadDims, corner: [f64; 3]) -> f64` (metres a point lies outside the solid, 0 inside)
  - `pub fn payload_catalog() -> Catalog` in tests/common: the built-in fixture catalogue's sources plus `parts/*/*.cfg` and `data/Parts/Nova/*.toml`.

- [ ] **Step 1: Write the failing tests** in `shape.rs`:

```rust
#[test] fn defaults_resolve_to_the_designed_payload() {
    let d = payload_def(); // ShapeDef from data/Parts/Nova/NovaPayload.toml via defs::read
    let Shape::Payload(p) = resolve(&d, &ShapeValues::new()) else { panic!() };
    assert_eq!((p.diameter, p.length, p.mass, p.top_taper, p.bottom_taper), (2.5, 4.0, 2000.0, 0.0, 0.0));
}
#[test] fn a_value_outside_its_range_or_an_unknown_key_is_refused() {
    let d = payload_def();
    assert!(check(&d, &[("length_m".into(), 20.5)].into()).unwrap_err().contains("length_m"));
    assert!(check(&d, &[("radius_m".into(), 1.0)].into()).is_err());
    assert!(check(&d, &[("mass_kg".into(), f64::NAN)].into()).is_err());
}
#[test] fn the_radius_follows_the_tapers() {
    let p = PayloadDims { diameter: 2.0, length: 4.0, top_taper: 1.0, top_end: 1.0, bottom_taper: 0.0, bottom_end: 2.0, mass: 1.0 };
    assert_eq!(radius_at(&p, 0.0), Some(1.0));
    assert_eq!(radius_at(&p, 3.5), Some(0.75));
    assert_eq!(radius_at(&p, 4.0), Some(0.5));
    assert_eq!(radius_at(&p, 4.01), None);
}
#[test] fn excess_is_zero_inside_and_the_distance_outside() {
    let p = PayloadDims { diameter: 2.0, length: 4.0, top_taper: 0.0, top_end: 2.0, bottom_taper: 0.0, bottom_end: 2.0, mass: 1.0 };
    assert_eq!(excess(&p, [0.5, 1.0, 0.5]), 0.0);
    assert!((excess(&p, [1.5, 1.0, 0.0]) - 0.5).abs() < 1e-9);
    assert!((excess(&p, [0.0, 4.25, 0.0]) - 0.25).abs() < 1e-9);
}
#[test] fn node_sizes_are_the_nearest_stock_size() {
    assert_eq!([0.3125, 0.625, 1.25, 2.0, 3.75, 10.0].map(node_size), [0, 0, 1, 2, 3, 6]);
}
```

And in `tests/definitions.rs`: `the_payload_parts_are_defined_with_their_shapes` — `payload_catalog()` has both parts, `NovaPayload` with `ShapeKind::Payload` and the seven ranges of Global Constraints exactly, `NovaPayloadAdapter` with `dry_mass == 0.0` and `diameter_m` 0.3125..10 default 1.25, and `attach_nodes` per Global Constraints (`"bottom"` at the origin, size 2 for the Payload's default 2.5 m; `"top"`, size 1, for the adapter). Plus `a_shape_table_with_an_unknown_kind_or_a_min_above_max_refuses_the_file`, asserting the problem names file, line and column like the other strictness tests.

- [ ] **Step 2: Run them to see them fail.** `cargo test -p nova-server shape definitions` — FAIL (module missing).

- [ ] **Step 3: Implement.** `[shape]` in TOML is `kind = "payload"|"adapter"` and one inline table `{ min, max, default }` per key; the kind fixes which keys must be present (payload: the seven above; adapter: `diameter_m`); `deny_unknown_fields` strictness as every table. Document it in the `defs.rs` module comment beside the other tables. In `Catalog::rebuild`, a part with a shape gets `attach_nodes`/`surface_node` from `shape::nodes`, whatever KSP or the extracted file says. Write both definition files (`group = "payload"`, `dry_mass_kg = 0` for both; the Payload's mass is its `mass_kg`).

- [ ] **Step 4: Run them to see them pass.** `cargo test -p nova-server` — PASS, including `tests/definitions.rs`'s fixture-list checks (`FIXTURE_CONFIGS`/`FIXTURE_DEFINITIONS` unchanged: the new parts are not fixtures).

- [ ] **Step 5: Commit** `feat(server): procedural shapes in part definitions; the Payload and Payload Adapter defined`.

---

### Task 2: Dimensions in the craft document

**Files:**
- Modify: `server/nova-server/src/craft.rs` (`PartConfig.shape`, `CraftDoc::set_part_shape`, `DocPart::dry_mass`, `dry_mass`/`loaded_mass`, `to_proto`/`from_proto`, `to_craft`), `server/nova-server/src/catalog.rs` (`CraftPart.shape`), `server/nova-server/src/world.rs` (`launch_craft` mass), `server/nova-server/src/core.rs` (dispatch, `op_set_part_shape`, sending `EditorShapes`), `server/nova-server/src/topics.rs` (`CraftPart.shape`, `PartInfo.shape`), `crafts.rs` (`shape: Default::default()` in literals)
- Modify: `proto/nova.proto` (`PartConfiguration.shape = 6`, `map<string,double>`), `proto/nova_topics.proto` (`SetPartShape`, `Command.set_part_shape = 67`, `CraftPart.shape = 29`, `PartInfo.shape` as `ShapeInfo { string kind; repeated ShapeDim dims; }`, `ShapeDim { string key; double min; double max; double default_value; }`), `proto/nova_control.proto` (`EditorPart.shape = 12` and directive `EditorShapes { repeated PartShape shapes = 1; }`, `PartShape { uint32 part = 1; string kind = 2; map<string,double> dims = 3; }`, dims resolved, defaults included)
- Test: `server/nova-server/tests/payloads.rs` (new; in-process `Session` like `tests/editor.rs` — move `Session` and `editing` into `tests/common` if it is not reachable, keeping `editor.rs` using it)

**Interfaces:**
- Consumes: Task 1's `ShapeValues`, `check`, `resolve`.
- Produces:
  - `PartConfig.shape: ShapeValues`; `CraftPart.shape: ShapeValues`
  - `pub fn set_part_shape(&mut self, part: PartId, values: &ShapeValues) -> Result<(), DocError>` (merges `values` into the part's; refused whole: unknown part, no shape, `check` fails; `revision += 1` only on change)
  - `impl DocPart { pub fn dry_mass(&self) -> f64 }` (the Payload's `mass_kg`, otherwise the definition's)
  - `launch_craft`: a part with `ShapeKind::Payload` gets a cloned `PartDef` whose `dry_mass` is its resolved mass.
  - topic op `SetPartShape { uint32 part = 1; map<string,double> dims = 2; }` (editor only, `vessel` not needed).
  - control directive `EditorShapes`, sent after any document change that changed a part's shape, and the same `PartShape` on each `EditorPart` of `SetEditorCraft`.

- [ ] **Step 1: Write the failing tests** in `tests/payloads.rs` (`editing` with `payload_catalog()`):
  - `a_payloads_mass_is_its_configured_mass_in_every_figure`: build decoupler + `NovaPayload` on a small launcher; `SetPartShape{mass_kg: 5000}`; assert EDITOR_CRAFT's part `dry_mass == 5000.0`, the document's `dry_mass()` rose by 3000 against the default, and the top stage's preview delta-v fell against the default (same craft, default mass).
  - `an_adapter_counts_in_no_figure`: a probe+tank+engine craft's EDITOR_CRAFT `power_budget`, total mass and every `CraftStage.preview` are equal with and without a `NovaPayloadAdapter` on the engine's bottom node.
  - `a_shape_out_of_range_is_refused_whole`: `SetPartShape{length_m: 4.5, diameter_m: 11.0}` → `INVALID_ARGUMENT`, message names `diameter_m`; document revision unchanged; length still 4.0.
  - `undo_restores_the_dimensions`: set `length_m` 6, then 8; `Undo` → 6; `Redo` → 8.
  - `dimensions_survive_saving_and_opening`: `SaveCraft`, `NewCraft`, `OpenCraft`; the Payload's `shape` map is `{length_m: 8}` and its resolved length 8.
  - `ksp_is_told_the_resolved_shape`: after `SetPartShape{diameter_m: 3.75}` the control channel's last `EditorShapes` holds the part with `kind "payload"` and all seven dims, `diameter_m == 3.75`.

- [ ] **Step 2: Run them to see them fail.** `cargo test -p nova-server --test payloads` — FAIL.

- [ ] **Step 3: Implement** as in Interfaces. Thread `shape` through every place `antenna_relay` goes (the research map: `craft.rs` `apply` default config, `to_proto`/`from_proto`, `to_craft`; `topics.rs` `editor_payload`, `part_info`). `CraftDoc::dry_mass`/`loaded_mass` use `DocPart::dry_mass`, so CRAFT_FILES' masses follow.

- [ ] **Step 4: Run them to see them pass.** `just server-test` — PASS (the rest unchanged).

- [ ] **Step 5: Commit** `feat(server): part dimensions as craft configuration (SetPartShape)`.

---

### Task 3: Which craft files are launchers and payloads

**Files:**
- Modify: `proto/nova.proto` (`CraftMetadata`: `payload_slots = 12` uint32, `adapters = 13` uint32, `adapter_diameter = 14` double), `proto/nova_control.proto` (`CraftSummary` same three), `proto/nova_topics.proto` (`CraftFileSummary`: `payload_slots = 8`, `adapters = 9`, `adapter_diameter = 10`), `craft.rs` (`to_file`), `core.rs` (`read_craft_files`), `topics.rs` (CRAFT_FILES arm)
- Test: `server/nova-server/tests/payloads.rs`

**Interfaces:**
- Produces: CRAFT_FILES rows a dialog filters on: a payload craft is `adapters == 1 && payload_slots == 0`; a launcher `payload_slots > 0`.

- [ ] **Step 1: Failing test** `craft_files_say_what_is_a_launcher_and_what_a_payload`: save a launcher with two Payload parts, a payload craft with an adapter of 1.25 m, a craft with two adapters, and a plain craft; CRAFT_FILES gives `(payload_slots, adapters, adapter_diameter)` = `(2,0,0)`, `(0,1,1.25)`, `(0,2,0)`, `(0,0,0)`.
- [ ] **Step 2: Run** `cargo test -p nova-server --test payloads craft_files` — FAIL.
- [ ] **Step 3: Implement**: `to_file` counts; `adapter_diameter` only when exactly one adapter.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(server): craft files say whether they are launchers or payloads`.

---

### Task 4: Composition

**Files:**
- Create: `server/nova-server/src/compose.rs`
- Modify: `server/nova-server/src/world.rs` (make `quat_mul`, `quat_conj`, `quat_rotate`, `quat_unit` `pub(crate)`), `lib.rs`
- Test: `server/nova-server/src/compose.rs` (unit, on `payload_catalog()`-built `CraftDef`s; build them with `crafts::stack` where a chain suffices)

**Interfaces:**
- Consumes: `CraftDef`, `CraftPart` (with `shape`), `Placement`, `pb::Attachment`, `Catalog::part`, `shape::resolve`.
- Produces:
  - `pub fn reroot(craft: &CraftDef, new_root: usize) -> CraftDef` — parent links on the path to the old root reversed (and each reversed edge's `parent_node_index`/`child_node_index` swapped), parts reordered parents-first with `new_root` first, placements unchanged (they are relative to the craft's frame, which does not change), `stage`/`feeds`/config kept.
  - `pub struct Mount { pub part: usize, pub node: i32 }` (the mounting part's index and its node index that held the adapter)
  - `pub fn strip_adapter(catalog: &Catalog, craft: &CraftDef) -> Result<(CraftDef, Mount), String>` — errors: no adapter, two adapters ("<title> has two payload adapters"), a Payload part present, an adapter with nothing attached. Re-roots at the mounting part when the adapter is the root or between it and the root; removes the adapter.
  - `pub fn slots(catalog: &Catalog, craft: &CraftDef) -> Vec<usize>` (indices of Payload parts, slot order)
  - `pub fn compose(catalog: &Catalog, launcher: &CraftDef, payloads: &[CraftDef], title: &str) -> Result<CraftDef, String>` — `payloads[i]` for slot `i`, each a payload craft as saved (it calls `strip_adapter`); `payloads.len()` must equal `slots().len()`.
  - `pub fn solo(catalog: &Catalog, craft: &CraftDef) -> Result<CraftDef, String>` — a payload craft launched alone: `strip_adapter`, `root_height` recomputed with `crafts::root_height_from_nodes` if re-rooted.

**The placement algorithm** (the one thing signatures do not fix). For slot `i` with Payload part `P` attached to neighbour `N` (after re-rooting the launcher at `N` if `P` is its root), and a stripped payload with mount `M` at node `m`:
  1. `d_m = rot_M · orientation(m)` (the mount node's direction in the payload's frame); `Q` = the shortest-arc rotation taking `d_m` to (0,−1,0) (identity when they agree; any perpendicular axis at 180°).
  2. `R = rot_P · Q`. `T = pos_P − R · (pos_M + rot_M · position(m))` (the Payload's node is at its origin).
  3. Every payload part: `pos' = R · pos + T`, `rot' = R · rot`. `M`'s parent becomes `N`, with the `parent_node_index` `P`'s attachment had (the node of `N` that `P` sat on) and `child_node_index = m`; or, when `P` was surface-attached, `M` is surface-attached with `P`'s `srf_attach_pos`/`srf_attach_normal`.
  4. Remove `P`; append the payload's parts after the launcher's, re-indexed.

**Staging:** launcher stages keep indices `0..S_L`; payload `i`'s stage `j` becomes `S_L + j` (level by level). With `P_max` the deepest payload's stage count: a launcher feed mark `k ≥ 0` becomes `k + P_max`, `NEVER_DISCARDED` stays; payload `i`'s marks `k ≥ 0` become `k + (P_max − P_i)`. `root_height` is the launcher's (unless re-rooted: recompute). `title` and `name` set from `title`.

- [ ] **Step 1: Failing tests:**
  - `the_payload_sits_where_its_stand_in_sat`: launcher = tank, decoupler, `NovaPayload` (stacked); payload = probe, tank, engine, adapter. After `compose`, the engine's bottom node in the craft frame equals the decoupler's top node (within 1e-4 m), no part is `NovaPayload` or `NovaPayloadAdapter`, the engine's parent is the decoupler, and the probe is above the engine.
  - `roll_is_kept_relative_to_the_stand_in`: the same with the Payload part rotated 90° about Y in the launcher: the payload's parts are rotated 90° about Y against the unrotated case.
  - `a_launcher_built_from_its_payload_composes` and `a_payload_rooted_at_its_adapter_mounts_by_its_child` (Review Focus 1, 2): same assertions as the first test.
  - `payload_stages_fire_after_the_launchers`: launcher with 2 stages, payload with 2: composed `stage` indices for launcher parts are 0..1, payload parts 2..3 in their own order.
  - `payloads_of_different_depths_merge_level_by_level` (Review Focus 4): payloads of 2 and 1 stages on one launcher of 1 stage: payload A's stages → 1, 2; payload B's stage → 1; B's tank marked `0` in its own file is `1` composed; a launcher mark `0` becomes `2`.
  - `a_craft_with_two_adapters_is_not_a_payload`: `strip_adapter` errs naming the craft's title.
  - `a_payload_craft_alone_flies_without_its_adapter`: `solo` has no adapter and `World::launch_craft` accepts it.
- [ ] **Step 2: Run** `cargo test -p nova-server compose` — FAIL.
- [ ] **Step 3: Implement** `compose.rs` per Interfaces and the algorithm.
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(server): compose a launcher and its payloads into one craft`.

---

### Task 5: The contract checks

**Files:**
- Modify: `proto/nova_control.proto` (`LoadedPart.bounds = 5`, `VariantNodes.bounds = 3`, `message Bounds { Vec3 min = 1; Vec3 max = 2; }` in part axes), `catalog.rs` (`PartDef.bounds: Option<([f64;3],[f64;3])>`, filled from the report in `accept_report`/`rebuild`), `compose.rs` (`check_slot`), `tests/common/mod.rs` (`loaded_parts` gives bounds for the fixtures it reports)
- Test: `compose.rs` unit

**Interfaces:**
- Consumes: Task 4's composed placement (call it on the composed craft), `shape::excess`, `shape::node_size`.
- Produces:
  - `pub struct SlotCheck { pub mass_kg: f64, pub rating_kg: f64, pub outside: Vec<(String, f64)>, pub interface: Option<(f64, i32)> }` — `outside`: title of each payload part whose bounding box sticks out, and by how many metres (largest corner `excess`); `interface`: `Some((adapter diameter, N's node size))` when `node_size(adapter) != N's node size`. Over mass is `mass_kg > rating_kg`.
  - `pub fn check_slots(catalog: &Catalog, launcher: &CraftDef, payloads: &[CraftDef]) -> Result<Vec<SlotCheck>, String>` — the payload's mass is its loaded mass without the adapter; boxes are each part's base `bounds` (documents record no variant) transformed into the Payload part's frame; a part with no reported bounds is skipped.
- [ ] **Step 1: Failing tests:** `a_payload_inside_and_under_mass_warns_of_nothing`; `a_heavy_payload_says_by_how_much` (`mass_kg` vs `rating_kg` from the Payload's `mass_kg`); `a_part_sticking_out_is_named_with_its_excess` (Payload of diameter 0.625 around a 1.25 m tank: excess ≈ 0.3125 m within 1e-3, the tank's title named); `a_mismatched_interface_is_reported` (adapter 1.25 on a 2.5 m decoupler → `Some((1.25, 2))`).
- [ ] **Step 2: Run** `cargo test -p nova-server compose::` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** — PASS.
- [ ] **Step 5: Commit** `feat(server): payload contract checks (mass, envelope, interface)`.

---

### Task 6: Launching a mission

**Files:**
- Modify: `proto/nova_topics.proto` — `TOPIC_KIND_LAUNCH_SETUP = 8` (payload `LaunchSetup launch_setup = 17`); ops `SetLaunchDraft set_launch_draft = 68`, `LaunchMission launch_mission = 69`; messages:
  - `LaunchDraft { string launcher = 1; repeated string payloads = 2; string name = 3; }` — `launcher` empty = the editor's document; `payloads[i]` a craft file for slot `i`, empty = none. `SetLaunchDraft { LaunchDraft draft = 1; }`, `LaunchMission { LaunchDraft draft = 1; }`.
  - `LaunchSetup { LaunchDraft draft = 1; string launcher_title = 2; repeated LaunchSlot slots = 3; string default_name = 4; repeated CraftStage stages = 5; double mass = 6; bool launchable = 7; string problem = 8; }`, `LaunchSlot { uint32 slot = 1; string position = 2; double diameter = 3; double length = 4; double rating_kg = 5; string craft = 6; double mass_kg = 7; repeated Outside outside = 8; double adapter_diameter = 9; bool interface_mismatch = 10; }`, `Outside { string part = 1; double metres = 2; }`. `position`: `"top"` when the Payload is stack-attached, `"side"` when surface-attached.
- Modify: `core.rs` — `op_launch` split into `fn launch_def(&mut self, craft: CraftDef, site: &str, crew: &[String]) -> Outcome` (steps 2–8 of today's `op_launch`) used by both; `op_set_launch_draft`, `op_launch_mission`, `fn launch_setup(&self) -> tp::LaunchSetup`; fields `launch_draft: Option<tp::LaunchDraft>`, `last_payloads: BTreeMap<String, Vec<String>>` (key: the launcher file's name, or the document's name for `""`; not saved); `topics.rs` (snapshot arm, `Pending.launch_setup`)
- Test: `server/nova-server/tests/payloads.rs`

**Rules** (spec §4, §6):
- `SetLaunchDraft` with a launcher other than the draft's fills `payloads` from `last_payloads[launcher]` where the request leaves them empty. Recomputed on every draft change and on CRAFT_FILES changes; published on `LAUNCH_SETUP` (id 0).
- `stages` and `mass`: the composed craft launched into a scratch `World` (as `preview::burn` does) and read with `preview::vessel_stages`; recomputed only when the draft or CRAFT_FILES change.
- `default_name`: the launcher's title; with exactly one slot filled, "<payload title> on <launcher title>". An empty `name` launches under `default_name`.
- `launchable == false` with `problem`: EDIT-28's reasons, a slot with no craft ("Payload 2 has no craft"), a chosen file that is not a payload craft ("<title> has two payload adapters" / "has payload slots of its own"), a missing file ("No craft file named <name>").
- `LaunchMission`: allowed from the space centre and from the editor (refused elsewhere; `self.refusal()` respected as control `Launch` does). Builds the launcher (`doc.to_craft` or the file via `CraftDoc::from_file` with a throwaway mint, then `to_craft`), then `compose::compose`, or `compose::solo` for a payload craft, or the craft as is; on any problem `REFUSED` with it and nothing changed. When the launcher is a file and the scene is the space centre, the file becomes the editor's document (as `op_open_craft` does, history cleared) before the prelaunch snapshot, so `RevertToEditor` opens the launcher. Records `last_payloads`. Site `"LaunchPad"`, crew empty (automatic).
- [ ] **Step 1: Failing tests** (in-process; craft files written with `SaveCraft` first):
  - `a_mission_launches_the_launcher_with_its_payload`: from the space centre (`RequestScene` SPACE_CENTER), `LaunchMission{launcher:"L", payloads:["P"], name:""}` → OK; the active vessel's name is "P on L"; it holds the payload's parts and no `NovaPayload`/`NovaPayloadAdapter`; staging the launcher's stages then firing the decoupler gives two vessels, the payload's with exactly its own stages.
  - `an_empty_slot_refuses_the_launch`: `payloads:[""]` → REFUSED, message "Payload 1 has no craft"; no vessel; scene unchanged.
  - `a_missing_payload_file_refuses_and_changes_nothing` (Review Focus 3): draft with "P", delete "P", `LaunchMission` → REFUSED naming "P"; `save::encode(world)` byte-equal before and after.
  - `a_payload_craft_launches_alone_without_its_adapter`: `LaunchMission{launcher:"P"}` → one vessel, no adapter.
  - `the_last_payload_is_offered_again`: launch L with P, return to the space centre; `SetLaunchDraft{launcher:"L", payloads:[]}` → `LAUNCH_SETUP.draft.payloads == ["P"]`.
  - `the_setup_warns_without_refusing`: a heavy payload gives `launchable == true` and `mass_kg > rating_kg` on its slot.
  - `the_editors_document_launches_through_the_dialog`: in the editor, `LaunchMission{launcher:""}` launches the document as today's `Launch` did (same vessel as `launch("")` in `launching_a_document_gives_the_same_vessel_as_the_equivalent_fixture`).
  - `reverting_a_pad_launch_opens_the_launcher_in_the_editor`: `RevertToEditor` after a space-centre launch → scene Editor, document name "L".
- [ ] **Step 2: Run** `cargo test -p nova-server --test payloads` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `just server-test` — PASS.
- [ ] **Step 5: Commit** `feat(server): LaunchMission and the LAUNCH_SETUP topic`.

---

### Task 7: The parts in KSP

**Files:**
- Modify: `parts/NovaPayload/NovaPayload.cfg`, `parts/NovaPayloadAdapter/NovaPayloadAdapter.cfg` — `PART` with `MODEL { model = Squad/Parts/Structural/structuralPanel1/model }` (any stock model on every install; hidden by the module), nodes per Global Constraints (`node_stack_bottom = 0,0,0, 0,-1,0, 2` / `node_stack_top = 0,0,0, 0,1,0, 1`), `attachRules` (Payload `1,1,1,0,0`: stack, surface by its own face, nothing on it; Adapter `1,0,1,0,0`), an explicit placeholder `DRAG_CUBE`, `MODULE { name = NovaPartModule }` and `MODULE { name = NovaShapeModule }`, `category = none` (Nova's browser lists it from CATALOG).
- Create: `plugins/Nova.Client/Shapes.cs` — `static class Shapes { static Dictionary<uint, P.PartShape> current; public static event Action Changed; public static void Set(IEnumerable<P.PartShape>); public static P.PartShape Of(uint part); }` and `public class NovaShapeModule : PartModule` (no fields of state; on `Shapes.Changed` and `OnStart` rebuilds a mesh, a `MeshCollider` (convex) and hides the model's renderers; Payload drawn translucent; geometry from the resolved dims; origin and axes per Global Constraints).
- Modify: `plugins/Nova.Client/Editor.cs` (`OnSetEditorCraft` → `Shapes.Set` from each `EditorPart.shape`; new handler for directive `EditorShapes`), `NovaClient.cs` (dispatch the directive), `Install.cs` (skip `TakeOver` for parts that already carry `NovaPartModule` — already so; report `bounds` from `prefab`'s renderer bounds in part axes, base and per variant), `justfile` (`client-install`: `cp -R parts/. GameData/Nova/Parts/`; `harness-nova-install`: copy `data/Parts/Nova/*.toml` with the kept parts' definitions; `laptop`: copy `parts/` too)
- Test: harness, Task 11. Here: `just client-build` succeeds and `just harness-nova-full` still passes (the server warns about no Nova part).

**Interfaces:**
- Consumes: `PartShape` and `EditorShapes` (Task 2), `LoadedPart.bounds` (Task 5).
- [ ] **Step 1:** Build: `just client-build` — PASS.
- [ ] **Step 2:** `just harness-nova-full` — PASS, and its server log has no warning naming `NovaPayload` or `NovaPayloadAdapter`.
- [ ] **Step 3: Commit** `feat(client): the Payload and Payload Adapter as KSP parts drawn from the server's dimensions`.

---

### Task 8: The pad opens the dialog

**Files:**
- Modify: `plugins/Nova.Client/Patches.cs` — `[HarmonyPatch(typeof(LaunchSiteFacility), "OnClicked")] static class LaunchSiteClicked { static bool Prefix(LaunchSiteFacility __instance) }`: when `InCharge`, `SpaceCentre.PadClicked()` if `__instance.launchSiteName == "LaunchPad"`, and `return false` for every site (one site, EDIT-32). Entry in the header's reasons (group B).
- Create: `plugins/Nova.Client/SpaceCentre.cs` — `static class SpaceCentre { public static int PadClicks; public static event Action Changed; public static void PadClicked(); public static void WriteFrame(StringBuilder sb) /* [PadClicks] */ }`
- Create: `plugins/Nova.Client.Dragonglass/SpaceCentreTopic.cs` — `Topic` named `NovaSpaceCentre`, frame `[padClicks]`, registered in `VesselPointerInstaller` beside the others.
- Modify: `plugins/Nova.Client.Dragonglass/SceneRoutes.cs` — `topic.SetOverride("SPACECENTER", "@nova/spacecenter")`.
- Modify: `plugins/Nova.Client/TestHooks.cs` — hook `pad_click` (calls `SpaceCentre.PadClicked()` after the same checks as the patch) and `pad_clicks` (returns the counter).
- [ ] **Step 1:** `just client-build && just client-dragonglass-build` — PASS.
- [ ] **Step 2: Commit** `feat(client): the launch pad opens Nova's Launch dialog`.

---

### Task 9: The UI's channel

**Files:**
- Modify: `ui/packages/topic-client/src/core/topics.ts` (`LaunchSetupTopic = plain(TopicKind.LAUNCH_SETUP, 'world', 'launchSetup')`), mock: `mock/world.ts` (draft state, `launchSetupPayload()` computed from the mock's craft files: slots from a fixture launcher, `launchable`/`problem` as Task 6's rules), `mock/session.ts` (`setLaunchDraft`, `launchMission`, `setPartShape` branches), `mock/craft.ts` (a launcher fixture with one Payload part, files `Kerbal X` (launcher) and `Mun Lander II` (payload) in the mock's list)
- Test: `ui/packages/topic-client/test/` (vitest; mirror an existing topic test)
- [ ] **Step 1: Failing test** `launch setup follows the draft`: subscribe `LaunchSetupTopic`, `command({case:'setLaunchDraft', value:{draft:{launcher:'Kerbal X', payloads:[''], name:''}}})` → `launchable === false`, `problem === 'Payload 1 has no craft'`; then with `['Mun Lander II']` → `launchable === true`, `defaultName === 'Mun Lander II on Kerbal X'`.
- [ ] **Step 2: Run** `just ui-proto && just ui-test` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `just ui-test` — PASS; `just ui-test-server` includes a real-server check of the same test against `nova-server` if built (add it where the real-server tests live).
- [ ] **Step 5: Commit** `feat(ui): LAUNCH_SETUP and the launch commands in the topic client and its mock`.

---

### Task 10: The Launch dialog and the shape editor

**Files:**
- Create: `ui/apps/nova/src/components/launch/LaunchDialog.svelte` (props `open: boolean`, `launcher: string | null` — `null` lets the player choose, `''` the editor's document — `onClose`), `launch/launch-model.ts` (pure: `slotRows(setup)`, `payloadChoices(files: CraftFileEntry[], slot)`: payload crafts only, `vehicleChoices(files)`, `warnings(slot): string[]` with the exact copy below), `launch/launch-model.test.ts`
- Create: `ui/apps/nova/src/spacecenter.ts`, `ui/apps/nova/src/SpaceCentreHud.svelte` (subscribes Dragonglass `NovaSpaceCentre`; opens `LaunchDialog` with `launcher={null}` when `padClicks` grows)
- Modify: `ui/apps/nova/vite.config.ts` (entry `spacecenter`), `src/dev.ts` (`?scene=spacecenter`; a dev button that bumps the mock pad counter), `components/editor/EditorToolbar.svelte` (LAUNCH opens `Dialog = 'launch'` with `launcher=''` instead of `actions.launch()`), `EditorHud.svelte` (`buildItems`: "Shape…" for parts whose CATALOG info has `shape`, opening `components/editor/ShapePopup.svelte`: one number field per `ShapeDim` with its unit from the key, min/max, sending `setPartShape` on commit)
- The dialog (spec §6 sketch): tabs Vehicle, Payloads, Crew. Vehicle: launcher picker (space centre only) and the composed `stages` and `mass`, drawn with the staging figures' existing formatting. Payloads: one row per `LaunchSlot` ("Payload n (top|side, Ø d m × l m, ≤ m t)"), a picker of payload crafts, then warnings. Crew: "Crew is assigned automatically." Footer: mission name field (placeholder `defaultName`), `problem`, LAUNCH (disabled unless `launchable`). Every change sends `setLaunchDraft`; LAUNCH sends `launchMission` with the same draft; the dialog closes on OK and shows the refusal otherwise.
- Warning copy: `"{mass} t: {over} t over this payload's mass"`; `"{part} sticks out {metres} m"`; `"Adapter Ø {a} m on a {node} node"`. Masses to one decimal in tonnes, metres to two decimals.
- [ ] **Step 1: Failing tests** in `launch-model.test.ts`: `payloadChoices` lists only files with `adapters === 1 && payloadSlots === 0`; `warnings` gives exactly the three strings for a slot with mass 4600/4200, `outside [{part:'FL-T400', metres:0.3125}]`, `interfaceMismatch` with 1.25 on node size 2 (`"Adapter Ø 1.25 m on a 2.5 m node"`), and `[]` for a clean slot.
- [ ] **Step 2: Run** `just ui-test` — FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `just ui-test && just ui-typecheck && just ui-build` — PASS. Look at it: `just ui-dev`, `?scene=spacecenter` and `?scene=editor`; screenshots in `tmp/`.
- [ ] **Step 5: Commit** `feat(ui): the Launch dialog, in the space centre and the editor; the shape popup`.

---

### Task 11: KSP in the loop

**Files:**
- Modify: `tools/ksp-harness/src/nova_editor.rs` (scenario `nova-editor-payload` in `ALL`), `justfile` (`harness-nova-editor` scenario list)
- [ ] **Step 1: Write the scenario:** new game; editor: build a payload craft (probe core, small tank, LV-909, `NovaPayloadAdapter` on the engine's bottom node), save as "Lander"; new craft: build the slice's lower half + `Decoupler.1` + `NovaPayload` on its top, `SetPartShape{length_m: 3}` and check `nova op=eval` reports the Payload part's mesh bounds height ≈ 3 m; save as "Launcher"; exit to the space centre; `pad_click` hook; check `pad_clicks` rose; `ui_command` `SetLaunchDraft{launcher:"Launcher", payloads:["Lander"]}` then `LaunchMission` with the same draft; wait `flight_ready`; check KSP's active vessel has no part named `NovaPayload`/`NovaPayloadAdapter` and holds the LV-909; stage down to the decoupler; wait for two vessels; the active one (the server's choice) still answers `stage` and burns.
- [ ] **Step 2: Run** `just harness-nova-editor nova-editor-payload` — PASS. Then the whole `just harness-nova-editor` — PASS.
- [ ] **Step 3: Commit** `test(harness): a launcher and its payload launched from the pad`.

---

### Task 12: Specs, issues, CLAUDE.md

**Files:**
- Create: `specs/design/payloads.md` (rules `PAY-1…`: the two parts, the contract and its three checks, composition, staging, solo launch, the refused empty slot, the remembered payload); add to `specs/design/README.md`.
- Modify: `specs/design/editor.md` §7 (launch goes through the Launch dialog; EDIT-28 adds the empty slot; EDIT-34 points at the Crew tab), `specs/ui-design.md` (the dialog, a "Space centre" section, the shape popup under §7.6), `specs/topic-protocol.md` (`SetPartShape`, `SetLaunchDraft`, `LaunchMission`, `LAUNCH_SETUP`, CRAFT_FILES fields), `specs/architecture.md` §5.6 (a procedural part's nodes and dimensions are the server's), `specs/part-data.md` (the `[shape]` table; Nova's own parts in `data/Parts/Nova` and `parts/`), `CLAUDE.md` (Nova has parts of its own; `parts/` in Layout; the Launch dialog in UI; the attach-node rule's exception).
- Issues: `gh issue create --label porting` for each rule the code does not meet yet (at least: EDIT-34 crew assignment in the Crew tab; the mass simulator, if the user wants it tracked; envelope checks under variants). Close none unless a gap is closed.
- [ ] **Step 1:** Write the specs (intent only, present tense; no status).
- [ ] **Step 2:** `gh issue list --label porting` and file/update as above.
- [ ] **Step 3: Commit** `docs(specs): payloads and the Launch dialog`.
