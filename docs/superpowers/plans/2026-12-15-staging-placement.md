# Staging placement Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move the editor's staging stack into the vessel rack as a STAGING section with full-width cards, and cap the flight stack at the next stage plus two with a "+N more" toggle.

**Architecture:** One `StagingStack`/`StageCard` pair gains a `layout` prop (`'compact'`, today's zoomed 120-px column, or `'wide'`, full width at 1:1) and an optional flight `cap`. The decisions are pure functions (`stackShown`, `capStages`, `edgeScrollSpeed`) tested without a DOM. The editor mounts the wide stack in its rack and drops `StagerDock`. Flight keeps `StagerDock` with a capped compact stack.

**Tech Stack:** Svelte 5 (runes), TypeScript, vitest + happy-dom, in `ui/apps/nova`.

**Spec:** `docs/superpowers/specs/2026-12-15-staging-placement-design.md`; the player-facing rules go into `specs/ui-design.md` §6, §7, §7.4.

## Global Constraints

- Editor rack section order: STAGING, TANKS, POWER. STAGING opens by default, and its open state persists in `nova.editor.rack.sections` like the others.
- Flight cap: the stage that fires next plus at most two after it (3 cards). Whether it is expanded persists in localStorage under `nova.flight.stager.expanded` (`'1'`/`'0'`).
- Expanded flight stack keeps today's limit: half the screen, scrolling beyond.
- No server, proto or topic change.
- `StagingStack` and `StageCard` remain the only stack implementation; the scenes differ by props.
- The test driver's selectors keep working in both layouts: `[data-stage-id]`, `[data-unstaged]`, `.stage-card__num`, `.stage-card__row`, `.stage-card__label`, `.stage-card__num-text`, `.stage-card__note`, `.staging-icon-btn`, `.nova-stager[aria-busy]`, `.staging-stack-inner`.
- New rule ids: **STAGE-63** (where the stack is, per scene) and **STAGE-64** (the flight cap). Tests cite them.
- Specs state intent only, present tense, with no implementation status.

## Review Focus

1. **Scrolling the rack mid-drag** (wheel, or the auto-scroll) must not make a drop land on the card that was under the pointer at the start. The drop goes where the pointer is now. Test in Task 2.
2. **The next stage is never hidden by the cap**, including when `next` is undefined (nothing left to fire, or the editor) or names a stage not in the list. Test in Task 1.
3. **A new stage added in flight while the stack is capped** (+ STAGE fires last, so it goes on top) leaves the next stage on show and raises the "+N more" count. Test in Task 4.
4. **The editor rack does not jump** when the stage count changes (an engine placed in the scene). The keep-in-view scroll is live-mode only. Test in Task 2.
5. **An empty craft:** the STAGING section is vacant, not an empty titled box. Test in Task 1 (`stackShown`) and Task 3.

---

### Task 1: The pure rules: what shows, what the cap keeps, how fast the edge scrolls

**Files:**
- Modify: `ui/apps/nova/src/staging/model.ts` (add `stackShown`)
- Create: `ui/apps/nova/src/staging/cap.ts`
- Create: `ui/apps/nova/src/util/edge-scroll.ts`
- Test: `ui/apps/nova/src/staging/staging.test.ts` (append), `ui/apps/nova/src/util/edge-scroll.test.ts`

**Interfaces:**
- Produces:
  - `stackShown(model: StagingModel): boolean`: `status === 'ready' && (stages.length > 0 || unstaged.length > 0 || stageableCount > 0)`, the condition `StagingStack` uses today at its top-level `{#if}`.
  - `capStages(stages: readonly StageRow[], next: number | undefined, cap: number, expanded: boolean): { shown: StageRow[]; hidden: number; collapsible: boolean }`. `shown` is in firing order. Start = the index of `next` in `stages`, or 0 if it is undefined or absent. Collapsed: `shown = stages.slice(start, start + cap)`. Expanded: `shown = stages`. `hidden = stages.length - shown.length`. `collapsible = expanded && stages.length - start > cap`.
  - `EDGE_PX = 40`, `EDGE_MAX_STEP = 14`, `edgeScrollSpeed(y: number, top: number, bottom: number): number`: pixels to scroll this frame. Negative near the top, positive near the bottom, 0 elsewhere. The speed rises linearly from 0 at `EDGE_PX` inside the edge to `EDGE_MAX_STEP` at the edge and beyond. 0 when `bottom - top < 2 * EDGE_PX`. Rounded to whole pixels.

- [ ] **Step 1: Write the failing tests**

In `staging.test.ts`, `describe('what the stack shows (STAGE-63, STAGE-64)')`:
- `stackShown` is false for status not `'ready'`, and for a ready model with no stages, no unstaged parts and `stageableCount 0`. It is true when any of the three is non-zero.
- `capStages`, on five rows with ids 11..15 (build them with the existing helpers in that file, or minimal `StageRow` literals):
  - `(rows, 11, 3, false)` → ids `[11,12,13]`, `hidden 2`, `collapsible false`
  - `(rows, 13, 3, false)` → `[13,14,15]`, `hidden 2`
  - `(rows, 14, 3, false)` → `[14,15]`, `hidden 3`
  - `(rows, undefined, 3, false)` → `[11,12,13]`
  - `(rows, 99, 3, false)` → `[11,12,13]`
  - `(rows, 11, 3, true)` → all five, `hidden 0`, `collapsible true`
  - `(rows.slice(0,3), 11, 3, true)` → `collapsible false`
  - `([], undefined, 3, false)` → `[]`, `hidden 0`

In `edge-scroll.test.ts`, with top 0 and bottom 400:
- `edgeScrollSpeed(200, 0, 400) === 0`
- `edgeScrollSpeed(0, 0, 400) === -14`, `edgeScrollSpeed(-30, 0, 400) === -14`
- `edgeScrollSpeed(400, 0, 400) === 14`, `edgeScrollSpeed(420, 0, 400) === 14`
- `edgeScrollSpeed(20, 0, 400) === -7`, `edgeScrollSpeed(380, 0, 400) === 7`
- `edgeScrollSpeed(40, 0, 400) === 0`
- `edgeScrollSpeed(0, 0, 60) === 0` (too short a scroller)

- [ ] **Step 2: Run them to see them fail**

Run: `cd ui && npm -w @nova/app run test -- src/staging/staging.test.ts src/util/edge-scroll.test.ts`
Expected: FAIL (imports not found).

- [ ] **Step 3: Implement the three functions** with the signatures above. Then use `stackShown` in place of the inline condition at the top of `StagingStack.svelte`.

- [ ] **Step 4: Run the tests to see them pass**

Same command; expected PASS. Then run `cd ui && npm -w @nova/app run test -- src/staging/stack.test.ts`: still PASS.

- [ ] **Step 5: Commit**

```bash
git add ui/apps/nova/src/staging/model.ts ui/apps/nova/src/staging/cap.ts ui/apps/nova/src/util/edge-scroll.ts ui/apps/nova/src/staging/staging.test.ts ui/apps/nova/src/util/edge-scroll.test.ts ui/apps/nova/src/components/staging/StagingStack.svelte
git commit -m "feat(ui): the staging stack's pure rules for its placement: shown, capped, edge scroll"
```

---

### Task 2: The wide layout, and drags that survive scrolling

**Files:**
- Modify: `ui/apps/nova/src/components/staging/StagingStack.svelte`
- Modify: `ui/apps/nova/src/components/staging/StageCard.svelte`
- Modify: `ui/apps/nova/src/staging/test/EditorHost.svelte`, `ui/apps/nova/src/staging/test/driver.ts`
- Test: `ui/apps/nova/src/staging/stack.test.ts`

**Interfaces:**
- Consumes: `edgeScrollSpeed` (Task 1).
- Produces:
  - `StagingStack` prop `layout?: 'compact' | 'wide'` (default `'compact'`). `StageCard` prop `layout?: 'compact' | 'wide'`, passed through.
  - The scroll root contract: the stack's nearest ancestor `[data-scroll-root]` is the element it compensates for and auto-scrolls during a drag. `SideRack`'s `.sr__body` gets this attribute in Task 3.
  - Driver: `Stack.scroll(dy: number): void` sets the test host's scroll root `scrollTop += dy` and dispatches `scroll`.

Behaviour:
- **`compact`** is today's look exactly: `zoom: 0.67`, 120-px cards, `align-items: flex-end`, inner column `max-height: calc(50vh / 0.67)`.
- **`wide`**: no zoom. The stack, its head, + STAGE, the cards and "Not staged" are all 100 % of the section's width. The inner column has no max-height and no overflow of its own (the rack scrolls). Card: the badge, the three figures and the icons share one header row where they fit, with the "drops ..." note under them. Keep every class the driver reads. No text renders below 9 CSS px. Use only the existing tokens and the card's existing treatment (`specs/ui-design.md` §1 to §3).
- `ZOOM_FACTOR` becomes `layout === 'wide' ? 1 : 0.67` everywhere it is used.
- The keep-in-view effect (`scrollIntoView` of the bottom card) runs only when `model.mode === 'live'`.
- **Drag compensation:** at drag start, record the scroll root (`container.closest('[data-scroll-root]')`) and its `scrollTop`. Wherever a drag reads the pointer's y against the start snapshot (`targetAt`, `stageDragTranslate`), use `y + (root.scrollTop - startScrollTop)`. With no root, the offset is 0.
- **Auto-scroll:** while a drag is active and a root exists, run a `requestAnimationFrame` loop. Each frame it adds `edgeScrollSpeed(lastPointerY, rootRect.top, rootRect.bottom)` to `root.scrollTop`, then recomputes the target as on a move. Stop the loop on drag end and on component destroy.

- [ ] **Step 1: Write the failing tests**

`EditorHost.svelte`: wrap the stack in `<div data-test="stack" data-scroll-root>` and pass `layout="wide"`. Add `scroll(dy)` to the driver (above).

In `stack.test.ts`, `describe('in the editor\'s rack (STAGE-63)')`, on the `editor('three-stage')` helper already in the file:
- `'draws the wide cards with the same contents'`: `stack.rows()` and `stack.figures()` equal what the existing STAGE-27 test expects for the same fixture, and the `.nova-stager` element has class `nova-stager--wide`.
- `'drops where the pointer is after the rack scrolled under it (Review Focus 1)'`: start a part drag on the top stage's icon. Call `stack.scroll(110)` (one card plus gap in the driver's layout) mid-drag, then drop at the y of `{ into: 2 }` measured before the scroll. Expect the sent `SetPartStage` to name the stage one card further down (stage 1's id). The driver's `drag` needs a variant taking a mid-drag hook: add `drag(what, to, opts?: { midway?: () => void })`.
- `'does not scroll itself when the stage count changes (Review Focus 4)'`: spy on `Element.prototype.scrollIntoView` (define it on the prototype first if happy-dom lacks it). Add a stage through + STAGE, wait for the new row, and expect the spy not to have been called.

- [ ] **Step 2: Run them to see them fail**

Run: `cd ui && npm -w @nova/app run test -- src/staging/stack.test.ts`
Expected: the three new tests FAIL. The existing tests still pass, or fail only where the host change bites; fix the driver, not the assertions.

- [ ] **Step 3: Implement the layout prop, the live-only keep-in-view, the compensation and the auto-scroll** as described above.

- [ ] **Step 4: Run the stack tests and the server e2e**

Run: `cd ui && npm -w @nova/app run test -- src/staging/`
Expected: PASS (the server e2e skips without built binaries). Then `just ui-typecheck`: no errors.

- [ ] **Step 5: Commit**

```bash
git add ui/apps/nova/src/components/staging ui/apps/nova/src/staging/test ui/apps/nova/src/staging/stack.test.ts
git commit -m "feat(ui): the staging stack's wide layout, drags that survive a scrolling parent"
```

---

### Task 3: STAGING in the editor's rack

**Files:**
- Modify: `ui/apps/nova/src/components/editor/EditorVesselPanel.svelte`
- Modify: `ui/apps/nova/src/EditorHud.svelte` (remove `StagerDock` and the stack; update the header comment)
- Modify: `ui/apps/nova/src/components/SideRack.svelte` (`data-scroll-root` on `.sr__body`; comment: the stager dock is flight's)
- Modify: `specs/ui-design.md` (§6 placement paragraph, §7 diagram and intro, §7.4)

**Interfaces:**
- Consumes: `StagingStack` `layout="wide"` (Task 2), `stackShown` (Task 1), `craft.staging`, `craft.stagingOps` (existing `EditorCraft`).

- [ ] **Step 1: Add the section**

In `EditorVesselPanel`, `SectionId` becomes `'staging' | 'tanks' | 'power'`. Defaults are all open. STAGING comes first, `vacant={!stackShown(craft.staging)}`, holding `<StagingStack model={craft.staging} ops={craft.stagingOps} layout="wide" />`. Persist it with the other two. Update the file's header comment: staging is in the rack.

- [ ] **Step 2: Remove the editor's dock** from `EditorHud.svelte`.

- [ ] **Step 3: Write the spec**

In §6, replace "It sits where stock's stager is: ... The rack docks above it." with a **STAGE-63** rule. In the editor the stack is the first section of the rack, STAGING, drawn at the rack's width. In flight it sits where stock's stager is, at the right edge, bottom-anchored and drawn at two-thirds of its authored size, with the rack docked above it. In §7 the diagram shows `▾ STAGING` above `▾ TANKS` and no stack under the rack, and the intro sentence drops "and the staging stack (§6) under the rack". In §7.4: "the craft's name, then three sections, STAGING (the staging stack, §6), TANKS (...) and POWER (...)".

- [ ] **Step 4: Verify**

Run: `just ui-typecheck && cd ui && npm -w @nova/app run test`
Expected: no type errors; all tests PASS.

Then look at it. Run `just ui-dev` (in the background) and open `http://localhost:5273/?scene=editor&doc=large` with the chrome tools. Screenshot. Expected: STAGING first in the rack, cards full-width and legible, nothing at the bottom right, the rack running to the screen's bottom. Repeat with `doc=empty`: no STAGING header. Drag a card near the rack's bottom edge with the rack scrolled: the rack scrolls.

- [ ] **Step 5: Commit**

```bash
git add ui/apps/nova/src/components/editor/EditorVesselPanel.svelte ui/apps/nova/src/EditorHud.svelte ui/apps/nova/src/components/SideRack.svelte specs/ui-design.md
git commit -m "feat(ui): staging is a section of the editor's rack (STAGE-63)"
```

---

### Task 4: The capped flight stack

**Files:**
- Modify: `ui/apps/nova/src/components/staging/StagingStack.svelte`
- Modify: `ui/apps/nova/src/FlightHud.svelte`, `ui/apps/nova/src/staging/test/FlightHost.svelte`, `ui/apps/nova/src/staging/test/driver.ts`
- Modify: `specs/ui-design.md` §6 (STAGE-64)
- Test: `ui/apps/nova/src/staging/stack.test.ts`

**Interfaces:**
- Consumes: `capStages` (Task 1).
- Produces:
  - `StagingStack` prop `cap?: { count: number; storageKey: string }`. Absent means no cap (the editor). The stack reads and writes its expanded state at `storageKey`.
  - A toggle row (`<button data-test="stager-more">`, styled like `.stager-add`) between + STAGE and the cards. It reads `+${hidden} more` when collapsed with `hidden > 0`, `Show fewer` when `collapsible`, and is absent otherwise.
  - Driver: `Stack.more(): string` (the toggle's text, `''` if none) and `Stack.toggleMore(): void`.

Rules: the cards drawn are `capStages(stages, model.next, cap.count, expanded).shown` (top-down, reversed as today). Drop targets and the sibling shift use the drawn rows only. `targetAt`/`intentFor` still receive the full `stages`, so a gap past the top drawn card means "after that stage". Check that `drop.ts` handles a row set that is a subset, and add a case to `staging.test.ts` if it does not.

- [ ] **Step 1: Write the failing tests**

`FlightHost.svelte` passes `cap={{ count: 3, storageKey: 'nova.flight.stager.expanded' }}`. In `stack.test.ts`, `describe('the capped flight stack (STAGE-64)')`, using the `flight()` helper. Clear localStorage in a `beforeEach`. At `tick(1)` the vessel has 2 stages; press + STAGE twice (wait for each answer) to reach 4.
- `'shows the next stage and the two after it, and how many more'`: `stack.rows()` has 3 entries, its last (bottom) is the stage with `stack.next()`, and `stack.more() === '+1 more'`.
- `'opens to every stage and closes again'`: `toggleMore()` → 4 rows, `more() === 'Show fewer'`. `toggleMore()` → 3 rows.
- `'keeps its expanded state'`: expand, destroy the stack, mount a new one on the same client: 4 rows.
- `'a stage added while capped raises the count, and the next stage stays on show (Review Focus 3)'`: from 4 stages collapsed, press + STAGE → `more() === '+2 more'`, and `stack.next()` is still the bottom row.
- `'has no toggle with three stages or fewer'`: at 2 stages, `more() === ''`.
- The existing `'in flight (STAGE-40, STAGE-41)'` tests pass unchanged.

- [ ] **Step 2: Run them to see them fail**

Run: `cd ui && npm -w @nova/app run test -- src/staging/stack.test.ts`
Expected: the new tests FAIL.

- [ ] **Step 3: Implement the cap prop and toggle row; pass the cap in `FlightHud.svelte`**

- [ ] **Step 4: Write STAGE-64 into §6**

> **STAGE-64.** In flight the stack shows the stage that fires next and at most the two after it; above them, "+N more" opens it to every stage still to fire, and "Show fewer" closes it again. Whether it is open is kept.

Amend STAGE-41 to: "...except that a part is never taken out of staging; a stage hidden by STAGE-64 is reached by opening the stack."

- [ ] **Step 5: Verify**

Run: `just ui-typecheck && cd ui && npm -w @nova/app run test`
Expected: PASS. Then with `just ui-dev`, open `?scene=flight` and screenshot: three cards at most, the toggle, and the rack above it, clear of the stack.

- [ ] **Step 6: Commit**

```bash
git add ui/apps/nova/src/components/staging/StagingStack.svelte ui/apps/nova/src/FlightHud.svelte ui/apps/nova/src/staging/test ui/apps/nova/src/staging/stack.test.ts specs/ui-design.md
git commit -m "feat(ui): the flight stack shows the next stage and two after it (STAGE-64)"
```

---

### Task 5: Whole-branch check

- [ ] **Step 1:** `just ui-typecheck && just ui-test && just ui-build`. Expected: all pass.
- [ ] **Step 2:** `just ui-test-server` (builds the server). Expected: the staging and editor e2e suites PASS against the real server.
- [ ] **Step 3:** `gh issue list --label porting --search STAGE` and check whether any open issue is about the stack's placement. If one is, close it with a reference to the commits. The spec and code land together, so there should be no new gap to file.
- [ ] **Step 4:** Screenshots of the editor (`doc=large`, a tank open) and of flight, shown to the user.
