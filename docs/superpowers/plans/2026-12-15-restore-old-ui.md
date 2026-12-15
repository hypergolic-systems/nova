# Restore Nova's Old UI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put Nova's UI back to the design it had before commit `70cd545` (the old look, the old flight top bar, the old vessel rack, the old editor rack and tank loadout editor, Nova's own KSP-style staging stack), keep the server-fed features built since by rewiring them into the old components, and remove the redesign's spike (fleet panel, annunciator, status tiles, horizon, notices, the one-vessel-view, hover cards, mission control).

**Architecture:** "Old" means the tree at `70cd545^` (2026-12-10, the last commit before the redesign); every old file is restored with `git show 70cd545^:<path> > <path>` and then changed only where its data source moved to nova-server. The old code's own pattern is the model for that rewiring: a presentational view fed a model by one adapter per source (`components/tanks/tanks-model.ts`, `TanksViewLegacy`, `TanksViewServer`). Non-visual logic written since that is correct and tested (the craft-document models in `staging/`, `loadout/`, `craft/`, the power mapping in `vessel/adapters/server-power.ts`) is kept and moved behind the old views; visual components of the redesign are deleted.

**Tech Stack:** Svelte 5, TypeScript, Vite, vitest; `@nova/topic-client` (server topics); `@dragonglass/telemetry` and `@dragonglass/instruments` (unchanged: this plan makes no Dragonglass change); Rust (`server/nova-server`, `proto/nova_topics.proto`) for Task 6; C# (`plugins/Nova.Client`, `plugins/Nova.Client.Dragonglass`) for Task 8.

**Spec:** this conversation's decisions (2026-12-15), recorded in Task 11 as the reformed `specs/ui-design.md`:
- The old bar and the old vessel panel come back in flight; the redesign's features (alerts, fleet view, notices) are future designs, not canon.
- The editor gets the old rack (Tanks, Power). Staging is **not** in the rack: it is a KSP-style stack at the side of the editor, the look the old mod had there, hooked to the server's staging. The stack is **Nova's own** component; Dragonglass is not involved and is not changed. The old tank loadout editor comes back. Nova replaces stock's whole editor toolbar at the top with its own; craft open and save are dialogs opened from it, not part of the rack.
- The staging stack is shared: the same Nova stack in the editor (design) and in flight (live), on the server's staging, in stock's place (the right edge, where stock's stager is).
- Hover cards over the tracking station and map view are removed for now (the mod's `Pointer.cs` and `NovaVesselPointer` topic stay), recorded as a design issue.
- The orange Hypergolic Systems / NOVA logo is back (done, uncommitted on `main`: `MainMenuStatus.svelte`, `theme/fonts.ts`, `theme/fonts/`, `theme/nova-tokens.css` font lines).

## Decisions (settled 2026-12-15)

1. **The editor toolbar (Task 8).** Nova hides stock's entire top toolbar and draws its own in its place. Every action the toolbar takes goes to nova-server's WebSocket: craft operations are the server's own commands; what only KSP can do (tool mode, symmetry, snap, panels, exit, launch) is a command the server passes to KSP as a control-channel directive. KSP's editor state (current tool, panel, symmetry) is visual state and may reach the UI through Dragonglass, read-only.
4. **Layering (owner, 2026-12-15).** The UI never takes an action in the game through Dragonglass: every action goes to nova-server's WebSocket, and the server directs KSP. Dragonglass carries only what KSP owns visually (pointer, attitude, editor tool state, part highlights) to the UI, plus host configuration (scene routes, capabilities).
2. **Where the staging stack sits (Task 7).** Where stock puts it: the right edge, bottom-anchored, in the editor and in flight. The rack docks right above it, its height capped to clear the stack.
3. **Flight's staging stack (tasks 6, 7).** In scope: flight uses Nova's stack too (live mode), fed by a new `VESSEL_STAGING` topic, which closes porting issues #64 (STAGE-40) and #65 (STAGE-41).

## Global Constraints

- Work in a worktree: `git worktree add .worktrees/restore-ui -b restore-ui main`; merge to `main` when done (CLAUDE.md "Where work happens").
- Restore old files byte-for-byte first and commit that, then make the rewiring changes in separate commits, so each diff against `70cd545^` shows only the rewiring.
- The look is the old theme: Dragonglass's tokens plus `theme/nova-overrides.css` (translucent teal-dark panels, IBM Plex Sans/Mono, the mint accent, the `.nova-surface` grain, per-resource colours from `resource-codes.ts`). Fonts are bundled (`theme/fonts.ts`), never fetched.
- No new visual language. A control the old UI never had (a feed mark, a light switch, a refusal line) is drawn with the old components (`Chip`, `Subheading`, `SegmentGauge`, `Modal`, the old `AccordionSection`) in the old tokens.
- The UI never sends an action to the game through Dragonglass (Decision 4); actions go to nova-server, which directs KSP.
- No change to Dragonglass. Nova's UI may import from `@dragonglass/instruments` what it imports today (navball, tapes, `ContextMenu`), but the staging stack is Nova's code, in both scenes.
- Text a player reads names things by title, never by id. Commands keep their pending state until the server answers.
- Commit messages end with the HAPI credit and the `Co-Authored-By` line.

## Review Focus

1. **No server, or a server that drops:** in flight, the rack and the top bar fall back to the legacy topics (empty under Nova.Client) and show vacant sections, never throw. Test: `TanksViewServer`/`PowerViewServer`/top-bar adapter unit tests with `status: 'idle'` and with a topic that goes absent after data (owning tasks 2, 3, 4).
2. **Vessel switch and scene reload:** subscriptions are keyed on the vessel id; a switch never shows the previous vessel's figures. Test: each server adapter test switches id and asserts the old rows are gone before the new frame (tasks 2, 4).
3. **Refused commands in the editor:** `SetTankLoadout`, `SetTankFeeds`, `SetPartStage` refused by the server show the refusal message in the old UI (the old UI had none) and the control leaves pending. Test: e2e against the real server (tasks 5, 7, 8).
4. **Empty or single-stage craft in the editor:** the staging stack, the Tanks section and the power section are empty or vacant, never broken (tasks 5, 7).
5. **Stored rack disposition from older builds:** `localStorage` keys `nova.rack.sections` / `nova.editor.rack.sections` may be missing, corrupt, or hold section ids that no longer exist (`staging`); the restored code's try/catch must keep defaults. Test in Task 3.

---

### Task 1: Worktree, carry the logo, restore the theme

**Files:**
- Modify: `ui/apps/nova/src/init.ts`, `ui/apps/nova/src/theme/nova-tokens.css`
- Restore: `ui/apps/nova/src/theme/nova-overrides.css` (from `70cd545^`)
- Carry: `MainMenuStatus.svelte`, `theme/fonts.ts`, `theme/fonts/*` (uncommitted on `main`)

**Interfaces:** Produces: the old Dragonglass token values (`--bg-panel`, `--fg`, `--fg-dim`, `--fg-mute`, `--accent`, `--font-display`, `--font-mono`, `--font-tab`) in effect on every scene; `.nova-surface`. `--nv-*` tokens still defined (for components not yet replaced) but no longer re-point Dragonglass's tokens.

- [ ] Create the worktree; `git stash` the logo/font changes on `main` and `git stash pop` them in the worktree; commit ("feat(ui): the Hypergolic Systems / NOVA logo back; IBM Plex bundled").
- [ ] Restore `nova-overrides.css`; in `init.ts` adopt it after `nova-tokens.css` (old order: after Dragonglass's runtime.css) and call `loadNovaFonts()` instead of the old Google Fonts `<link>`.
- [ ] In `nova-tokens.css` delete the "Dragonglass tokens, re-pointed" block, the `body` rule and the `.hud` accent override, so Dragonglass's and the override sheet's values win.
- [ ] Run `just ui-typecheck && just ui-build`; expect 0 errors. `just ui-dev`, open `?scene=mainmenu` and `?scene=rnd`: the logo is orange in Plex; R&D panels are teal-translucent. Commit.

### Task 2: The old flight top bar, fed by the server

**Files:**
- Restore: `components/FlightTopBar.svelte`, `FlightHud.svelte` (from `70cd545^`)
- Create: `components/topbar/server-source.svelte.ts`, `components/topbar/topbar-model.ts`, `components/topbar/topbar-model.test.ts`
- Modify: `components/FlightTopBar.svelte` (read a `TopBarModel` instead of the three hooks directly)

**Interfaces:**
- Produces: `interface TopBarModel { missionTime?: number; warp?: { rate: number; mode: 'rails' | 'physics' }; orbit?: { apA: number; peA: number; period: number; inclinationDeg: number; eccentricity: number }; comms?: { linkUp: boolean; rateBps: number; maxRateBps: number; snr: number } }`; `topBarFromLegacy(tw, orbit, comms): TopBarModel`; `topBarFromServer(clock: Clock, vessel: VesselEntry, orbit: VesselOrbit): TopBarModel` (mission time = clock UT − the vessel's launch UT; comms left undefined: the server does not serve comms yet).
- Consumes: `useTopic(ClockTopic)`, `useTopic(VesselsTopic)`, `useTopic(VesselOrbitTopic, id)` from `@nova/topic-client/svelte`; the flown vessel's server id as `vessel/adapters/legacy.svelte.ts` finds it today.

- [ ] Restore both files byte-for-byte; commit ("restore: the old flight top bar and HUD").
- [ ] Tests in `topbar-model.test.ts`: `topBarFromServer` gives `missionTime = 125` for UT 1125 and launch UT 1000; Ap/Pe/period/inclination copied in the old bar's units (m, s, degrees); `comms` undefined; `orbit` undefined when the orbit topic is absent (Review Focus 1); a changed vessel id yields no orbit until its own frame arrives (Review Focus 2).
- [ ] Implement the model and the server source; `FlightTopBar` uses the server source when `useNovaConnection().current.status !== 'idle'` (the old `VesselPanel`'s switch), else the legacy hooks. A missing cell shows the old bar's dashes.
- [ ] `just ui-test`, `just ui-typecheck`; screenshot `?scene=flight` against `specs/ui-design/before/crop-topbar.png`. Commit.

### Task 3: The old flight rack, restored

**Files (restore from `70cd545^`):** `components/VesselPanel.svelte`, `SideRack.svelte`, `ComponentIcon.svelte`, `SegmentGauge.svelte`, `Modal.svelte`, `common/{Accordion,AccordionSection,Chip,Subheading,Subsection}.svelte`, `vessel/VesselHeader.svelte`, `system/SystemView.svelte`, `crew/CrewView.svelte`, `thermal/ThermalView.svelte`, `prp/PrpView.svelte`, `science/*.svelte`, `tanks/{TanksView,TanksViewLegacy,TanksViewServer}.svelte`, `tanks/tanks-model.ts`, `resource/resource-codes.ts`, `util/units.ts`, `rnd/*.svelte`, `telemetry/*` (any file whose old version differs), `sim/nova-sim.ts`, `dev.ts`.
- Modify: `tanks/TanksViewServer.svelte` (protocol 11 `VesselTanks`); `vessel/VesselHeader.svelte` (name, situation and orbit from `VESSELS` + `VESSEL_ORBIT` when the server is connected, same switch as Task 2).
- Create: `tanks/tanks-server.test.ts`, `components/rack-storage.test.ts`

**Interfaces:** Produces: `<VesselPanel />` (no props, as old); `buildTankModel(parts: PartTanks[], clock: SimClock): TankPartModel[]` extracted from `TanksViewServer` into `tanks-model.ts`.

- [ ] Restore every listed file byte-for-byte (for files changed since, the old version wins; for files deleted since, recreate them). Commit ("restore: the old vessel rack and its views").
- [ ] `tanks-server.test.ts`: from the fixture `VesselTanks` used by today's `vessel/adapters/adapters.test.ts`, `buildTankModel` lists each tank part with its resources, levels in litres and rates in L/s; an absent topic gives `[]`.
- [ ] `rack-storage.test.ts` (Review Focus 5): `nova.rack.sections` holding `"{bad"`, `{"staging":true}` or nothing leaves the defaults (Power open, the rest closed).
- [ ] Fix `TanksViewServer` and `VesselHeader` to the current protocol until the tests pass and `just ui-typecheck` is clean.
- [ ] Screenshot `?scene=flight` against `specs/ui-design/before/flight-kerbin.png`. Commit.

### Task 4: Power in the old view, from the server

**Files:**
- Create: `components/power/power-model.ts`, `components/power/PowerViewLegacy.svelte`, `components/power/PowerViewServer.svelte`, `components/power/power-model.test.ts`, `components/power/power-server-e2e.test.ts`
- Modify: `components/power/PowerView.svelte` (restored in Task 3) to draw a `PowerModel` and emit commands through a callback; `VesselPanel.svelte` (server or legacy, as for tanks)
- Move: the mapping in `vessel/adapters/server-power.ts` into `power-model.ts`; its tests (`vessel/adapters/power.test.ts`, `vessel/power-server-e2e.test.ts`) into the new test files, asserting on `PowerModel`

**Interfaces:**
- Produces: `interface PowerModel` with exactly the groups and rows the old `PowerView` draws (generation, consumption, storage; each row: part title, kind, value W, rating W, state, deploy state, gauge level, available commands); `powerFromLegacy(parts: NovaPartHandle[]): PowerModel` (the old view's code moved out of the component); `powerFromServer(power: VesselPower, clock: SimClock): PowerModel`; `type PowerCommand = { op: 'deploy'; partId: number; deployed: boolean } | { op: 'light'; partId: number; on: boolean } | { op: 'coolerStage'; partId: number; stage: number }`.
- Consumes: `SetSolarDeployed` and the light and cooler commands from `@nova/topic-client` as today's `server-power.ts` sends them.

- [ ] Tests first, on `powerFromServer`: carry over every assertion of today's `power.test.ts` (POW-26 groups, POW-27 controls, POW-61 order of service, POW-62 producer levels, POW-7 low-charge caution) re-expressed on `PowerModel`; add a light row with its switch (POW-23, issue #113).
- [ ] Extract `powerFromLegacy` from the old `PowerView` without changing what it draws (a legacy fixture renders the same rows before and after).
- [ ] Implement `powerFromServer` from `server-power.ts`; the e2e test drives the real server (`vessel/test/flight-server.ts`), deploys a panel, and sees the row pending, then moving, then out.
- [ ] Where the old view cannot show a POW rule's figure, add it in the old components; list anything left undone for Task 11's issues. Commit.

### Task 5: The old editor rack and tank loadout editor, on the craft document

**Files:**
- Restore: `EditorHud.svelte`, `components/editor/{EditorVesselPanel,TanksView,TankRowEditor,PartInfoPopup}.svelte` (from `70cd545^`)
- Modify: `EditorVesselPanel.svelte` (sections Tanks and Power only, no Staging); `editor/TanksView.svelte` and `TankRowEditor.svelte` (data from the `EDITOR_CRAFT` document, writes through the server's loadout commands)
- Keep: `loadout/model.ts`, `loadout/build.ts` and their tests; `craft/part-info.ts`
- Create: `components/editor/editor-tanks.test.ts`

**Interfaces:**
- Consumes: `loadout/build.ts` (the craft document → per-tank loadout model; the commands `SetTankLoadout` with `automatic`, starting `amount`, emptied tanks, `SetTankFeeds`, insulation, Balance) exactly as `components/loadout/TankEditor.svelte` uses it today; `powerFromServer`'s editor counterpart for the document's power budget (`preview.rs`'s figures on `EDITOR_CRAFT`) giving a `PowerModel` (add `powerFromPreview(craft: EditorCraft): PowerModel` to `power-model.ts`).
- Produces: `TankRowEditor` props unchanged in spirit: one tank's slices, insulation tier, `onApply(payload)`; the payload is now the server command.

- [ ] Restore byte-for-byte; commit.
- [ ] Tests (`editor-tanks.test.ts`, and the e2e cases of today's `loadout/server-e2e.test.ts` moved to drive the old components): a new tank shows "automatic" and its engine's loadout; editing a slice sends `SetTankLoadout`; emptying a tank sends no slices and shows empty, distinct from automatic; feed marks by stage number; a refused command shows the server's message in the row and the control leaves pending (Review Focus 3); an empty craft shows a vacant Tanks section (Review Focus 4).
- [ ] Implement, adding to the old row editor only the controls the server's document needs that the old one lacked (starting amount, automatic, feed marks), drawn with `Chip`/`SegmentGauge`. The right-click part menu restores the old `focusPartId` behaviour and keeps "Part information" (opens the old `PartInfoPopup` fed from the catalogue by `craft/part-info.ts`).
- [ ] Screenshot `?scene=editor` against `specs/ui-design/before/editor.png`. Commit.

### Task 6: The server serves the flown vessel's staging (`VESSEL_STAGING`)

**Files:**
- Modify: `proto/nova_topics.proto` (add `TOPIC_KIND_VESSEL_STAGING = 24`, payload `VesselStaging`; bump `PROTOCOL_VERSION_CURRENT` to 12); `server/nova-server/src/topics.rs`, `core.rs` (serve it, and accept the reorder commands for a vessel in flight); `ui/packages/topic-client` (the topic and the commands; `just ui-proto`); `ui/packages/topic-client/mock/` (the mock server serves it); `specs/topic-protocol.md` (§5: the topic)
- Test: `server/nova-server/tests/topics.rs` (or a new `tests/staging_live.rs`, through the protocol: the core in-process)

**Interfaces:**
- Produces: `message VesselStaging { uint32 vessel = 1; repeated CraftStage stages = 2; uint32 next = 3; }`, reusing `CraftStage` and `StagePreview` from the editor's document (stages still to fire, in firing order, STAGE-40; `next` the id of the one that fires next; each stage's parts and its figures for the conditions STAGE-62 names, vacuum until #114 is built). Sent when the vessel's stages change: on staging, separation, breakage, a reorder. The reorder commands are the editor's (`SetPartStage`, `MoveStage`, `AddStage`, `RemoveStage`) addressed to a vessel instead of the editor's craft, refused with a message by title when the vessel is not one the player can command.
- Consumes: the server's world staging order (`world.rs`) and the solver-based preview (`preview.rs`, the one rule for reach and drain order; never a second one).

- [ ] Tests first (cite STAGE-40, STAGE-41): a launched three-stage craft serves three stages with `next` the first; after `Stage` it serves two with `next` the second, and the figures of the remaining stages change only by what was dropped; `MoveStage` in flight reorders and the next `Stage` fires the new first stage; a reorder addressed to an unknown vessel is refused with a message and changes nothing; a vessel that breaks up serves each piece's own stages.
- [ ] Implement; `just server-test` passes; `just ui-test` passes with the mock serving the topic. Commit.

### Task 7: Nova's own staging stack, in the editor and in flight

The look is the KSP-style stack the old mod showed in the editor: the cards, part icons, Δv/TWR rows, drag of parts and stages and insertion hints of Dragonglass's `StagingStack` as it was used there (`$DRAGONGLASS_PATH/ui/packages/instruments/src/flight/{StagingStack,StageCard,StagingIcon,EngineIcon}.svelte`, `stage-render.ts`, `staging-actions.ts`, `engine-map.ts`, `engine-groups.ts`). Nova takes a copy of that presentation into its own tree and owns it from then on; the data and every operation come from the server's craft document through Nova's existing staging logic. Dragonglass's files are read, never edited.

**Files:**
- Create (copied from Dragonglass, then rewired): `components/staging/StagingStack.svelte`, `components/staging/StageCard.svelte`, `components/staging/StagingIcon.svelte`, `components/staging/EngineIcon.svelte`, `staging/stage-render.ts`, `staging/engine-map.ts`, `staging/engine-groups.ts`; a header comment in each names the Dragonglass file and commit it was copied from
- Replace: today's `components/staging/StagingStack.svelte` and `StageGlyph.svelte` (the redesign's drawing) and `staging/stack.test.ts`, `staging/test/StackHost.svelte`, `design/sandbox/StagingSandbox.svelte`
- Keep: `staging/{model,build,wire,drop,editor.svelte}.ts` and their tests (`staging.test.ts`, `server-e2e.test.ts`)
- Modify: `EditorHud.svelte` and `FlightHud.svelte` (mount the stack at the right edge, bottom-anchored, where stock's stager is; flight drops Dragonglass's `StagingStack` and its `.staging-stack` slot, keeps the navball cluster and Dragonglass's `Propulsion` panel); `init.ts` (keep `CAP_EDITOR_STAGING`, which hides stock's stager in the editor; check that stock's flight stager stays hidden by `CAP_FLIGHT_UI`); `staging/build.ts` (a `live` model from `VESSEL_STAGING`)
- Test: `staging/stack.test.ts` (new, on the copied components)

**Interfaces:**
- Consumes: `VESSEL_STAGING` (Task 6) for flight; the `StagingModel` that `staging/build.ts` makes from `EDITOR_CRAFT` (stages in firing order, stage 1 first, DEC-49; each stage's parts by server id; detached parts); the operations of `staging/editor.svelte.ts` (`SetPartStage`, `MoveStage`, `AddStage`, `RemoveStage`, with their pending and refused states); per-stage Δv and TWR from the document's preview (`EDITOR_CRAFT`, `preview.rs`); part titles and kinds from `CATALOG` for the icons.
- Produces: `<StagingStack model={StagingModel} ops={StagingOps} />`, where the copied components read their cards from the model instead of `useStageData()` and call `ops` instead of `useStageOps()`; the card's order on screen is the old one (next to fire at the bottom); highlight of a stage's parts in the scene goes through Dragonglass's existing `StageTopic` `setHighlightParts` op (a read-only use of Dragonglass, as today's editor does), or is dropped if the server's part ids cannot be mapped to KSP's `persistentId` there.

- [ ] Copy the files and commit them unchanged ("copy: the KSP-style staging stack from Dragonglass <sha>").
- [ ] Tests in `stack.test.ts`: a three-stage document renders three cards, next to fire at the bottom, each with the server's Δv and TWR; dropping a part on a card calls `SetPartStage` with that card's server stage number; dropping between cards calls `AddStage` then `SetPartStage`; dragging a stage calls `MoveStage`; a refused command shows the server's message and the order returns to the document's (Review Focus 3); an empty or one-stage document renders without error (Review Focus 4); in flight, a `VESSEL_STAGING` frame renders the stages still to fire with the next one marked, and after a `Stage` frame the fired card is gone (STAGE-40); dragging a stage in flight sends `MoveStage` addressed to the vessel (STAGE-41).
- [ ] Rewire the copies to `model`/`ops`; delete the redesign's stack; run the `staging/server-e2e.test.ts` cases through the new stack. Screenshot the editor and flight with the stack at the right edge under the rack. Commit.

### Task 8: Nova's editor toolbar, replacing stock's, with the craft dialogs

**Files:**
- Create: `components/editor/EditorToolbar.svelte` (the bar across the top, drawn in the old look); `components/craft/OpenCraftDialog.svelte`, `components/craft/SaveCraftDialog.svelte` (the old `Modal` chassis; contents from today's `CraftBrowser` and `CraftBar`: the list from `CRAFT_FILES` with open, rename and delete; the name and description with save); `components/editor/toolbar.test.ts`
- Modify: `proto/nova_topics.proto` (a command `EditorAction { kind, arg }` for panel / tool / symmetry / snap / coordinate space / exit / launch; bump the protocol) and `proto/nova_control.proto` (a directive carrying it to KSP; bump the protocol); `server/nova-server/src/core.rs` (accept the command while KSP is in the editor, refuse it with a message otherwise, pass it on as the directive; tests through the protocol); `ui/packages/topic-client` and its mock; `specs/topic-protocol.md`
- Create: `plugins/Nova.Client/EditorActions.cs` (carries out the directive with stock's own editor actions, as `EditorHooks.cs` does); `plugins/Nova.Client.Dragonglass/EditorStateTopic.cs` (read-only: the current panel, tool, symmetry count, snap and coordinate space, published when they change; no ops); modify `plugins/Nova.Client/Patches.cs` (hide stock's top toolbar, keeping stock's undo keys patched into commands as today)
- Delete: `components/craft/CraftBar.svelte`, `components/craft/CraftBrowser.svelte`
- Keep: `craft/model.ts`, `craft/craft.test.ts`, `craft/server-e2e.test.ts` (retargeted to the dialogs)

**Interfaces:**
- Consumes: the craft commands and `EditorCraft.unsaved` as `CraftBar` uses them today; Launch as stock's Launch button does under Nova.Client today (`Patches.cs`).
- Produces: the topic command `EditorAction` (to nova-server) and its control-channel directive (to KSP); the Dragonglass topic `NovaEditorState` (KSP → UI, read-only: panel, tool, symmetry count, snap, coordinate space).

- [ ] First step: list every control on stock's editor top toolbar from `~/dev/ksp-src/Assembly-CSharp/EditorLogic.cs` (`partPanelBtn`, `actionPanelBtn`, `crewPanelBtn`, `cargoPanelBtn`, `switchEditorBtn`, `editorBtnStateToggle`, `newBtn`, `loadBtn`, `saveBtn`, `launchBtn`, `exitBtn`, `steamBtn`, `coordSpaceBtn`, `radialSymmetryBtn`, `flagBrowserButton`, the craft name field) and where each goes: a Nova button, a server command, or dropped with a reason (for example `steamBtn`, `switchEditorBtn`). Put the list at the top of `EditorToolbar.svelte` and in the task report.
- [ ] Tests: the e2e cases of `craft/server-e2e.test.ts` (save, new, open, rename, delete, unsaved) pass through the toolbar and dialogs; a refused save shows the server's message in the dialog (Review Focus 3); `toolbar.test.ts`: each button sends its command to nova-server once (nothing through Dragonglass), and the state from `NovaEditorState` lights the current panel, tool and symmetry; server tests: `EditorAction` in the editor becomes the directive, outside the editor it is refused with a message and nothing is sent.
- [ ] Implement the server, the UI, then the C#: `just server-test`; `just client-build`; `just harness-nova-editor` passes (its hooks drive stock's editor events directly and must keep working with the toolbar hidden). Commit.

### Task 9: Remove the redesign

**Files (delete):** `components/flight/*`, `components/fleet/*`, `components/mission-control/*`, `components/tracking/*`, `components/vessel/{VesselView,VesselSection,VesselViewLayer}.svelte`, `components/vessel/instruments/*`, `components/loadout/*`, `components/editor/PartInfoCard.svelte`, `ui/*` (every primitive no longer imported), `vessel/*` (view model, adapters, their tests: anything not moved in tasks 4–8), `design/{hud.svelte,fleet,fixtures,place,pointer.svelte,server-world.svelte,summary}.ts` and their tests, `design/sandbox/*`, `theme/nova-tokens.css`.
- Modify: `tracking.ts` (an empty scene entry, as before the hover cards), `dev.ts` (the old dev entry restored in Task 3, minus fixtures that no longer exist), `init.ts` (drop `nova-tokens.css`).
- Keep `design/model.ts` only if something outside `ui/` still cites it (`plugins/Nova.Client/Pointer.cs` and `Nova.Client.Dragonglass/VesselPointerTopic.cs` cite it for the pointer shape: move that shape's comment into `VesselPointerTopic.cs` and delete the file).

- [ ] Delete; `grep -rn "nv-\|--nv" ui/apps/nova/src` finds nothing; `just ui-typecheck`, `just ui-test`, `just ui-build` clean. Commit.

### Task 10: Look check against the old screenshots

- [ ] With `just ui-dev`, screenshot flight, editor, R&D and main menu at 1920×1080 into `specs/ui-design/restored/` (untracked) and compare each with `specs/ui-design/before/`: same panels, colours, type and layout, differing only where the data source or a carried feature (feed marks, light switch, dialogs, staging source) adds something.
- [ ] `just laptop`: the user checks the main menu, flight and editor in KSP on the Mac against a `just laptop-server`. Fix what they find.

### Task 11: Reform the UI spec, CLAUDE.md and the issues

**Files:** `specs/ui-design.md`, `CLAUDE.md` (the "UI" section and the lines on the vessel view, the staging stack, the editor's previews, craft files), `specs/design/*.md` where they cite `ui-design §16`–`§21`.

- [ ] Rewrite `ui-design.md` to state the restored design, in the present tense, as intent: the old look (from `nova-overrides.css` and Dragonglass's tokens: panels, Plex, the mint accent, per-resource colours, the orange mark); the flight top bar; the vessel rack and its sections; the editor rack; the tank loadout editor (§18 kept where it states behaviour: tanks that start empty, automatic, starting amounts, feed marks, insulation, Balance); Nova's KSP-style staging stack on the server's staging (§17 reduced to what is staged and how it is edited, in both scenes); Nova's editor toolbar and the craft dialogs (§19); power (§21.1 rules kept). Delete §1, §2, §3, §5 (replaced), §6, §7, §8, §9, §13, §14, §15, §16 (replaced by the rack).
- [ ] Issues: file a `porting` issue for each rule the code does not meet after tasks 2–8 (at least: the rack's System, Crew, Thermal, Propulsion and Science sections and the top bar's comms cell are fed only by the old mod's topics, so they are vacant against nova-server); file `design` issues for the future work the spike sketched: alerts and notices, a fleet view for background missions, hover cards over the tracking station and map view, UI scale; close #64 and #65; update or close the existing `porting` issues that cite the deleted sections (`gh issue list --label porting`, e.g. #57 POW-26, #75 TANK-48, #39 EDIT-36, #40 EDIT-37).
- [ ] Update CLAUDE.md to match (one vessel view → the rack and its views; Nova's staging stack → Nova's KSP-style stack at the right edge, shared by editor and flight, on `EDITOR_CRAFT` and `VESSEL_STAGING`; the craft bar → Nova's editor toolbar and dialogs; stock's toolbar hidden; hover cards removed). Commit, merge `restore-ui` into `main`, remove the worktree.
