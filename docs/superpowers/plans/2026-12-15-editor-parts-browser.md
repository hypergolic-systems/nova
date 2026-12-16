# Editor Parts Browser Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Nova's editor gets its own parts list, a left-edge column drawn by Nova's UI from the server's catalogue in a designed category tree, with a hover card where the part turns and click-to-pick through nova-server, replacing stock's list and tooltip.

**Architecture:** The category tree is designed data (`data/Parts/groups.toml` plus a `group` key per definition) served on `CATALOG`. Picking and throwing away are two new `EditorAction` kinds that the server checks and passes to KSP. Pictures (still icons, the turning part) are rendered by `Nova.Client.Dragonglass` and reach the UI over Dragonglass: icons as a topic, the turning part as a punch-through stream that the UI asks for by part name. The browser UI is copied from KAD and restyled in Nova's restored theme.

**Tech Stack:** Rust (nova-server, serde/toml, prost), C# .NET 4.8 (KSP plugins, Harmony-free stock calls), Svelte 5 + TypeScript (vitest), protobuf.

**Spec:** `docs/superpowers/specs/2026-12-15-editor-parts-browser-design.md` (read it first; this plan argues from it). Also CLAUDE.md.

## Global Constraints

- Layering: a game action goes UI → nova-server WebSocket → KSP (`EditorAction`). Pictures and "which part the card shows" go UI ↔ `Nova.Client.Dragonglass` over Dragonglass topics, never through the server.
- The plugin never knows what a part is: no categories, figures or text worked out in C#.
- No new look: restored theme only (`theme/nova-overrides.css` tokens, IBM Plex, `components/common/`). Do not copy the mockup's B612/white styling; do not copy KAD's CSS values blindly — map them onto Nova's tokens.
- No stock categories, `PartClassifier` or stock `GetInfo` text.
- Proto: bump `PROTOCOL_VERSION_CURRENT` in `nova_topics.proto` (14 → 15) and `nova_control.proto` (12 → 13). No compatibility code.
- A definition file that is wrong refuses the game with file, line and column.
- Text a player reads names parts by title, never by id.
- A change to player-visible behaviour updates its spec in the same commit; spec gaps are `porting` issues.
- Clicking while something is held throws it away and picks nothing up (stock's `OnPartListIconTap`), never KAD's one-click replace.

## Review Focus

1. A search that matches nothing, or a category whose parts all fail the search: the browser shows an empty state, no crash, no blank category selected. (Task 7 test `buildTree drops empty nodes and keeps the selection valid`.)
2. Clicking a tile while a part or a carried subtree is held: one throw-away, no pick. (Task 7 `clickCommand` tests; Task 5 harness step.)
3. A pick arriving when not in the editor, with KSP disconnected, or for a part not in the catalogue: refused with a message naming the part by title or the name given, nothing sent to KSP. (Task 4 tests.)
4. Moving quickly across tiles and leaving the browser: at most one preview stream; it stops when the card closes and when the scene changes. (Task 6 `PreviewRequest` logic test in TS, Task 8 hover debounce test.)
5. No pictures at all (headless, `just ui-dev`, Dragonglass missing): tiles and card show a placeholder and everything else works. (Task 8 test with the icons topic absent.)

---

### Task 1: Retire the part converter and delete the old patches

**Files:**
- Delete: `legacy/configs/overrides/` (whole directory), `tools/stock-census/src/port.rs`
- Modify: `tools/stock-census/src/main.rs` (remove the `port` subcommand, the `ported(...)` call at ~line 273, the tests `the_checked_in_definitions_are_what_the_converter_writes_and_it_writes_the_same_twice`, `what_the_port_changes_is_in_its_two_tables_and_said_in_the_file`, and the converter-header/`# Hand-ported` requirement inside `every_ported_definition_reads_strictly_beside_the_shipped_resources` — keep that test's strict read of every shipped definition, renamed `every_shipped_definition_reads_strictly_beside_the_shipped_resources`), `tools/stock-census/src/designed.rs` and `tables.rs` (drop the tables built from the port: removed, dropped, patch-file counts), `tools/stock-census/README.md` (regenerate; drop prose about the port), `justfile` (delete the `port-parts` recipe and its comment), `CLAUDE.md` (Working rules: definitions are hand-maintained; drop `just port-parts`, `DROPPED`/`CORRECTIONS`, `legacy/configs/overrides`, the "Part data" convention's `# Hand-ported` marker; layout block), `specs/part-data.md`, `specs/superpowers/2026-12-14-monorepo-layout-design.md` only if it states current fact (otherwise leave history alone).

**Interfaces:**
- Produces: `data/Parts/**/*.toml` editable by hand with no test holding them to a converter. Later tasks add keys to every file.

- [ ] **Step 1:** `grep -rn "configs/overrides\|port-parts\|Hand-ported\|port::" --include=*.rs --include=*.md --include=justfile --include=*.yml . | grep -v "^./target\|^./.worktrees\|docs/superpowers"` and list every hit; each is removed or reworded in this task.
- [ ] **Step 2:** Make the deletions and edits above. The first-line comments in `data/Parts` files that say "ported from legacy/configs/overrides/... by `stock-census port`" stay as history of where the numbers came from (no file contents change in this task).
- [ ] **Step 3:** Run `cargo test -p stock-census` → PASS; `cargo build --workspace` → OK; `just stock-census` with a KSP at `./game` → README regenerates with no port tables (if no KSP, say so in the report).
- [ ] **Step 4:** Commit `chore: retire the part converter; delete the old patches (data/Parts is hand-maintained)`.

### Task 2: Categories and groups in the definitions

**Files:**
- Modify: `server/nova-server/src/defs.rs` (format docs section `# Groups: groups.toml`, `GroupsDoc`, `Definitions.groups`, `PartDoc.group`, `is_data` recognises a top-level `category`), `server/nova-server/src/catalog.rs` (`PartDef.group: String`; `Catalog.groups: Vec<GroupNode>`; the compiled-in fixture file list gains `Nova/Data/Parts/groups.toml`)
- Create: `data/Parts/groups.toml`, `server/nova-server/fixtures/GameData/Nova/Data/Parts/groups.toml`
- Modify: every `data/Parts/**/*.toml` (223) and every fixture definition (12): add `group = "..."` after `part = ...`
- Modify: `server/nova-server/tests/common/mod.rs` (`slice_definitions` symlinks `Parts/groups.toml` too), `justfile` (wherever the pruned harness clone copies the seven `nova_parts` definitions, copy `Parts/groups.toml` too)
- Test: `server/nova-server/tests/definitions.rs`

**Interfaces:**
- Produces (Rust, `catalog.rs`):
  ```rust
  #[derive(Clone, Debug, PartialEq)]
  pub struct GroupNode { pub key: String, pub title: String, pub children: Vec<GroupNode> }
  // Catalog: pub groups: Vec<GroupNode>   (categories in declared order)
  // PartDef: pub group: String            ("avionics.communication", "tanks.methalox.1-25m")
  ```
- File format (`groups.toml`, documented in `defs.rs`):
  ```toml
  [[category]]
  key = "tanks"
  title = "Tanks"
  [[category.section]]
  key = "methalox"
  title = "Methalox"
  [[category.section.subsection]]
  key = "1-25m"
  title = "1.25 m"
  ```
  Keys: `[a-z0-9-]+`. A path is keys joined by `.`. A part names a section that has no subsections, or a subsection; naming a category, or a section that has subsections, is a problem.

- [ ] **Step 1: Write failing tests** in `tests/definitions.rs`:
  - `a_part_with_no_group_is_refused_naming_its_file` — definitions dir with groups + one part lacking `group`: problems contain `<file>:<line>:<col>` and "group".
  - `a_part_naming_an_undeclared_group_is_refused` — `group = "tanks.nope"`: problem names the file and `"tanks.nope"`.
  - `a_part_naming_a_category_or_a_section_with_subsections_is_refused`.
  - `groups_declared_twice_or_with_a_bad_key_are_refused` — a second `groups.toml`, a key `"1.25m"`, a duplicate key among siblings.
  - `the_catalogue_keeps_the_declared_order` — `Catalog.groups` keys equal the file's order at every level.
  - `every_shipped_definition_has_a_declared_group` — reading `data/` gives no problems (extend the existing shipped-data test if one already asserts no problems).
- [ ] **Step 2:** `cargo test -p nova-server --test definitions` → the new tests FAIL.
- [ ] **Step 3:** Implement the reading in `defs.rs` and the fields in `catalog.rs`.
- [ ] **Step 4:** Write `data/Parts/groups.toml` with the design's taxonomy (Avionics: probe-cores, attitude, communication; Crew: command, living, airlocks; Propulsion: booster, sustainer, vacuum, solid, ion, each with propellant subsections as the parts need; Tanks: kerolox, methalox, hydrolox, hypergolic, monopropellant, xenon, each with size subsections as the parts need; Power: storage, generation, heat; Aeronautics: one section `wings`, empty; Structural: coupling, landing, lights; Science: instruments, data-storage). Place all 223 definitions: put the tank of an engine+tank part under Propulsion by its engine; a command pod with crew under Crew/command, a probe under Avionics/probe-cores; RCS under Avionics/attitude; `Size2LFB` and `HighGainAntenna5` like any other. Write the placement as a table in the task report (part → path) for the owner's correction. Fixtures get a small `groups.toml` of their own covering their 12 parts.
- [ ] **Step 5:** `just server-test` → PASS (all existing tests, plus Step 1's).
- [ ] **Step 6:** Commit `feat(server): parts belong to a designed category tree (groups.toml, group = ...)`.

### Task 3: The tree on CATALOG

**Files:**
- Modify: `proto/nova_topics.proto` (version 15; `Catalog.groups`; `PartInfo.group`), `server/nova-server/src/topics.rs` (`part_info`, the `Payload::Catalog` build ~line 637), `ui/packages/topic-client` mock (serve the fixture-shaped tree and a group on each mock part; find the mock with `grep -rn "Catalog" ui/packages/topic-client/src`), `specs/topic-protocol.md` (CATALOG section)
- Test: `server/nova-server/tests/topics.rs` (or wherever CATALOG is asserted today: `grep -rn "Payload::Catalog\|catalog" server/nova-server/tests | head`)

**Interfaces:**
- Produces (proto):
  ```proto
  message Catalog { ... repeated PartGroup groups = 4; }  // categories, in display order
  message PartGroup { string key = 1; /* full path */ string title = 2; repeated PartGroup children = 3; }
  message PartInfo { ... string group = 10; }  // full path of a leaf in Catalog.groups
  ```
  `PartGroup.key` carries the full path (`"tanks.methalox"`), so the UI never joins keys.

- [ ] **Step 1: Failing test** `catalog_serves_the_tree_in_order_and_each_parts_leaf`: subscribe to CATALOG on the fixture server; `groups` keys/titles/children match the fixture `groups.toml` in order; every `PartInfo.group` equals the key of a node with no children.
- [ ] **Step 2:** Run it → FAIL. **Step 3:** Implement. **Step 4:** `just server-test`, `just ui-proto`, `just ui-typecheck`, `just ui-test` → PASS.
- [ ] **Step 5:** Commit `feat(topics): CATALOG serves the parts' category tree`.

### Task 4: Pick and throw away as editor actions

**Files:**
- Modify: `proto/nova_topics.proto` (`EditorAction.part = 3`, kinds `EDITOR_ACTION_KIND_PICK_PART = 8`, `EDITOR_ACTION_KIND_DISCARD_HELD = 9`), `proto/nova_control.proto` (version 13; the same field and kinds, same numbers), `server/nova-server/src/core.rs` (`op_editor_action`), `specs/topic-protocol.md`
- Test: `server/nova-server/tests/editor.rs`

**Interfaces:**
- Produces: topic op `{ case: 'editorAction', value: { kind: PICK_PART, arg: 0, part: '<KSP part name>' } }` and `{ kind: DISCARD_HELD }`; the control directive `EditorAction { kind, arg: 0, part }` (part empty except for PICK_PART).

- [ ] **Step 1: Failing tests** in `tests/editor.rs`:
  - `a_pick_names_a_catalogue_part_and_reaches_ksp` — in the editor with the scripted client: op PICK_PART `part = <a fixture part>` → OK, and the client receives `EditorAction { kind: PICK_PART, part }`.
  - `a_pick_of_a_part_not_in_the_catalogue_is_refused` — `part = "noSuchPart"` → `InvalidArgument`, message contains `noSuchPart`, nothing reaches the client. Empty `part` → `InvalidArgument`.
  - `pick_and_discard_are_refused_outside_the_editor_and_without_ksp` — same refusals the other kinds give (`not_in_editor`, `Unavailable` "KSP is not connected").
  - `discard_reaches_ksp_with_no_part` — DISCARD_HELD with a stray `part` → passed on with `part` empty.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement in `op_editor_action`: PICK_PART requires `self.catalog` to have the part (by name); every other kind passes `part: String::new()`. **Step 4:** `just server-test` → PASS; `just ui-proto && just ui-typecheck` → OK.
- [ ] **Step 5:** Commit `feat(server): pick a part up and throw the held one away, as editor actions`.

### Task 5: KSP carries out pick and discard; stock's list hidden; the held part reported

**Files:**
- Modify: `plugins/Nova.Client/EditorActions.cs` (`CarryOut` cases; hide stock's parts list, category bar and tooltip where `NovaClient.NovaUiPresent`, next to `HideStockToolbar`; `EditorToolState.Values.Held` string, the frame's sixth element), `plugins/Nova.Client/TestHooks.cs` (status reports `held_part`), `ui/apps/nova/src/components/editor/editor-state.ts` (decode the sixth element: `held: string | null`) and its test, `tools/ksp-harness/src/nova_editor.rs` (new scenario `nova-editor-parts`), `justfile` (`harness-nova-editor` scenario list and its comment)
- Reference: `~/dev/kad/mod/Kad/src/Catalog/KadPartCatalogTopic.cs` (`HandlePickPart`, `HandleDropHeldPart`), `~/dev/kad/mod/Kad/src/EditorUiHider.cs`, `~/dev/ksp-src/Assembly-CSharp/EditorLogic.cs` (~8008 `OnPartListIconTap`), `legacy/Nova/Patches/PartListTooltipPatches.cs`

**Interfaces:**
- Consumes: Task 4's directive.
- Produces: `NovaEditorState` frame `[tool, symmetry, mirror, snap, space, held]`, `held` the held part's KSP name (`EditorLogic.SelectedPart.partInfo.name`) or `null`. UI type `EditorToolState.held: string | null`.

- [ ] **Step 1: Failing UI test** in the editor-state test file: `decodeEditorState([0,1,0,1,0,'fuelTank'])` → `held === 'fuelTank'`; with `null` sixth → `held === null`; a five-element frame → `null` overall (no compatibility).
- [ ] **Step 2:** Run `just ui-test` → FAIL. **Step 3:** Implement decode. → PASS.
- [ ] **Step 4:** Implement the C#: PICK_PART when nothing is held → stock's icon tap for `PartLoader.getPartInfoByName(part)`; when something is held → stock's background tap only (throw away). DISCARD_HELD → background tap if something is held, else nothing. Hide the list where `NovaUiPresent`, leaving `EditorPartList.Instance` alive (the `NovaDefined` filter refers to it). `just client-build` → 0 warnings.
- [ ] **Step 5: Harness scenario** `nova-editor-parts` (NOVA_UI=1 as the recipe already sets): `parts_list_shown == false`; UI op PICK_PART of a slice part → wait `held_part == <name>`; attach it with the existing hooks and wait `synced`; the document has the part; PICK_PART of another part → `held_part` null and the document unchanged (throw-away only); PICK_PART again then DISCARD_HELD → `held_part` null; PICK_PART `"noSuchPart"` → refused.
- [ ] **Step 6:** `just harness-nova-editor nova-editor-parts nova-editor-files` → PASS.
- [ ] **Step 7:** Commit `feat(client): KSP picks up and throws away parts for Nova's browser; stock's parts list hidden`.

### Task 6: Pictures from KSP (still icons and the turning part)

**Files:**
- Create: `plugins/Nova.Client.Dragonglass/PartIconCapture.cs` (copied from Dragonglass's internal `mod/Dragonglass.Telemetry/src/Topics/PartIconCapture.cs`, as KAD's `KadPartIconCapture.cs`), `plugins/Nova.Client.Dragonglass/PartIconsTopic.cs`, `plugins/Nova.Client.Dragonglass/PartPreviewTopic.cs`, `ui/apps/nova/src/components/editor/parts/pictures.ts` (+ test)
- Modify: `plugins/Nova.Client.Dragonglass/Nova.Client.Dragonglass.csproj` (reference `$(DragonglassPath)/mod/Dragonglass.Hud/build/Dragonglass.Hud.dll`, `Private=False`; confirm the build path with `ls`), the justfile recipe that builds it if it needs Dragonglass.Hud built first
- Reference: `legacy/Nova/Telemetry/NovaPartPreviewCapture.cs` (the old turning part: camera, framing, `NativeBridge` push, stream lifecycle), `~/dev/dragonglass/mod/Dragonglass.Hud/src/PortraitCapture.cs` (stream registration/removal, FNV-1a)

**Interfaces:**
- Produces (Dragonglass topics, positional JSON like the others):
  - `NovaPartIcons`: `{ "<part name>": "<base64 PNG>", ... }` for every part KSP offers that has a Nova definition (`Editor.cs`'s defined set), 128 px, captured on first editor entry, cached for the process; `{}` outside the editor before the first capture.
  - `NovaPartPreview`: data `"<part name>" | null` = what the stream currently shows. Op `show` with `[name]` starts or switches; `[""]` stops. One stream, id `nova-part-preview` (FNV-1a hashed as Dragonglass does); stopped on scene change and when the topic is disabled. Frames at 30 Hz, 256 px, turning about the part's vertical axis.
- Produces (TS, `pictures.ts`): `PART_ICONS_TOPIC = 'NovaPartIcons'`, `PART_PREVIEW_TOPIC = 'NovaPartPreview'`, `PREVIEW_STREAM_ID = 'nova-part-preview'`, `decodeIcons(frame: unknown): ReadonlyMap<string, string>` (bad frame → empty map), `decodePreview(frame: unknown): string | null`.

- [ ] **Step 1: Failing TS tests** for `decodeIcons` (object of strings → map with `data:image/png;base64,` prefixed values; non-object, array, non-string values dropped) and `decodePreview`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement → PASS.
- [ ] **Step 4:** Implement the three C# files. Nothing here may throw on the null graphics device (headless): guard on `SystemInfo.graphicsDeviceType == Null` and publish `{}` / `null`. `just client-dragonglass-build` → 0 warnings.
- [ ] **Step 5:** Commit `feat(client-dragonglass): part icons and the turning part for the parts browser`.

### Task 7: The browser's model (pure functions)

**Files:**
- Create: `ui/apps/nova/src/components/editor/parts/browser-model.ts`, `browser-model.test.ts`
- Reference: `~/dev/kad/ui/apps/kad/src/catalog/groups.ts`

**Interfaces:**
- Consumes: proto `Catalog`, `PartInfo`, `PartGroup` (Task 3); `CommandOp` and `editorActionCommand` from `components/editor/editor-actions.svelte.ts` (extend `editorActionCommand(kind, arg = 0, part = '')`).
- Produces:
  ```ts
  export interface PartNode { key: string; title: string; count: number; parts: PartInfo[]; children: PartNode[] }
  export function buildTree(catalog: Catalog, search: string): PartNode[]   // categories; empty nodes dropped
  export function pickCategory(tree: PartNode[], selected: string | null): string | null
  export function clickCommand(held: string | null, tile: string | null): CommandOp | null
  ```
  `parts` sorted by title within a leaf; search is case-insensitive over title, KSP name and every ancestor's title; `pickCategory` keeps `selected` if it is still in the tree, else the first category, else null.

- [ ] **Step 1: Failing tests:** `buildTree keeps the catalogue's order and counts` (fixture-shaped catalogue), `buildTree drops empty nodes and keeps the selection valid` (search with no hits → `[]`, `pickCategory([], 'tanks') === null`; search hitting one category → that category only), `search matches a group's title` ("methalox" finds every part under it), `clickCommand(null, 'fuelTank')` → PICK_PART fuelTank, `clickCommand('fuelTank', 'mk1pod')` → DISCARD_HELD, `clickCommand('fuelTank', null)` → DISCARD_HELD, `clickCommand(null, null)` → null.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** `just ui-test` → PASS.
- [ ] **Step 5:** Commit `feat(ui): the parts browser's tree, search and click rules`.

### Task 8: The browser and its card in the editor

**Files:**
- Create: `ui/apps/nova/src/components/editor/parts/PartsBrowser.svelte`, `PartTile.svelte`, `PartCard.svelte`, a component test using the repo's existing Svelte test setup (find an existing `*.test.ts` that mounts a component, e.g. `grep -rln "mount(" ui/apps/nova/src --include=*.test.ts`)
- Modify: `ui/apps/nova/src/EditorHud.svelte` (browser at the left edge under the toolbar), `ui/apps/nova/src/components/editor/PartInfoPopup.svelte` (extract its body into something `PartCard` reuses, so the right-click menu and the hover card show the same sheet), `ui/apps/nova/src/dev.ts` (editor scene shows the browser against the mock)
- Reference: `~/dev/kad/ui/apps/kad/src/PartBrowser.svelte`, `palette/PartCard.svelte`, `palette/PartInfoPopover.svelte`; `~/dev/dragonglass/ui/packages/instruments/src/flight/PunchThrough.svelte` (import from `@dragonglass/instruments` as the bundle externalises it)

**Interfaces:**
- Consumes: Task 7's model, Task 6's `pictures.ts`, Task 5's `held`, `CATALOG` from the topic client, the editor's command sender (as `EditorToolbar` sends `editorActionCommand`).
- Produces: `<PartsBrowser />` with no props, self-wired.

Behaviour: category list down the side; sections and subsections collapsible (KAD's chevrons); tiles = icon (placeholder when `NovaPartIcons` has none) + title; search field at the top. Pointing at a tile for 150 ms opens `PartCard` beside the browser and sends `show [name]`; leaving the browser sends `show [""]`. The card mounts `<PunchThrough id={PREVIEW_STREAM_ID}>` only while `decodePreview` equals the card's part, otherwise shows the still icon. Clicks go through `clickCommand`: on a tile with `held`, and on the browser's background. Styling: restored theme tokens and `components/common/` only.

- [ ] **Step 1: Failing component tests:** with no icons topic data, every tile renders a placeholder and a click on a tile sends PICK_PART; with `held = 'x'` a tile click sends DISCARD_HELD; hovering A then B within 150 ms sends at most one `show` (for B); leaving sends `show [""]`.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** `just ui-typecheck && just ui-test && just ui-build` → PASS.
- [ ] **Step 5:** `just ui-dev`, open `?scene=editor`, screenshot the browser (closed and with a card open) into `specs/ui-design/restored/` (untracked) for the owner.
- [ ] **Step 6:** Commit `feat(ui): Nova's parts browser in the editor`.

### Task 9: Specs, docs, issues

**Files:**
- Modify: `specs/ui-design.md` (the editor's layout sketch and text: Nova's browser at the left, KSP's list hidden; EDIT-4 and EDIT-36 restated for Nova's browser), `specs/architecture.md` (§9 "What the editor offers"), `CLAUDE.md` (UI → Editor: the browser; Layering: visual composition UI ↔ C# over Dragonglass, e.g. the part preview; the `NovaEditorState` frame's held part; layout block for `Nova.Client.Dragonglass`'s new topics; harness-nova-editor scenario list)

- [ ] **Step 1:** Edit the specs (intent only, present tense) and CLAUDE.md.
- [ ] **Step 2:** `gh issue view 39` and `gh issue view 50`: close each whose rule is now met, with a comment naming the commit; otherwise update it with what is left. File a `porting` issue for anything in the specs the code still does not do (e.g. facts the card cannot show yet).
- [ ] **Step 3:** Commit `docs: Nova's parts browser in the specs and CLAUDE.md`.
