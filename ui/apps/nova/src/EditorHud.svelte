<script lang="ts">
  // Editor-scene HUD root: Nova's toolbar across the top (in place of
  // stock's, which the mod hides) and its tools bar across the bottom,
  // Nova's parts browser at the left edge
  // under it (in place of stock's parts list, also hidden; its card opens
  // beside it) and the rack (EditorVesselPanel) under the toolbar at the
  // right, whose first section is Nova's staging stack (STAGE-63). Two
  // things share the right-click PAW pulse:
  //
  //   1. EditorVesselPanel uses it as a `focusPartId` signal — the
  //      panel's TANKS view scrolls + auto-expands the matching tank
  //      row. Tank-loadout editing lives there, so the menu doesn't
  //      duplicate that surface.
  //
  //   2. The right-click ContextMenu (this file) handles per-part
  //      one-shot actions that don't merit a panel row: "Part
  //      information" today, which opens the part's card from the
  //      server's catalogue (EDIT-36, ENG-22), and "Shape…" on a
  //      procedural part (the Payload, the Payload Adapter), which opens
  //      its dimensions (ShapePopup, SetPartShape), and "Seats…" on a part
  //      with seats, which opens their consoles and titles (SeatsPopup,
  //      SetSeatTitle; EDIT-69). The old menu's other
  //      item, a decoupler's "Full Separation" (STAGE-12), needs
  //      decoupler options on the craft document, which the server does
  //      not have: it is not offered.
  //
  // Everything here is nova-server's craft document (EDITOR_CRAFT,
  // CATALOG, through `staging/editor.svelte`); nothing reads the old
  // mod's topics. Part ids are the server's, which are also KSP's
  // `persistentId` (D18), so Dragonglass lights the same parts.
  //
  // Dragonglass's UIPartActionController patch vetoes the stock PAW
  // when Nova declares `editor/paw`, so right-clicks fan out via
  // PawTopic without a stock window opening underneath. The menu is
  // anchored at the most recent mousedown (a capture-phase listener):
  // each PawTopic pulse arrives shortly after the click that produced it.

  import { onDestroy } from 'svelte';
  import { getKsp, useStageOps } from '@dragonglass/telemetry/svelte';
  import { PawTopic } from '@dragonglass/telemetry/core';
  import { ContextMenu, type MenuItem } from '@dragonglass/instruments';
  import EditorToolbar from './components/editor/EditorToolbar.svelte';
  import EditorToolsBar from './components/editor/EditorToolsBar.svelte';
  import { useEditorActions } from './components/editor/editor-actions.svelte';
  import { useEditorState } from './components/editor/editor-state.svelte';
  import { decodeEditorState, type EditorStateWire, type EditorToolState } from './components/editor/editor-state';
  import EditorVesselPanel from './components/editor/EditorVesselPanel.svelte';
  import PartInfoPopup from './components/editor/PartInfoPopup.svelte';
  import SeatsPopup from './components/editor/SeatsPopup.svelte';
  import { useCommands } from '@nova/topic-client/svelte';
  import ShapePopup from './components/editor/ShapePopup.svelte';
  import PartsBrowser from './components/editor/parts/PartsBrowser.svelte';
  import type { DocPart } from './staging/model';
  import { useEditorCraft } from './staging/editor.svelte';

  const ksp = getKsp();
  const stageOps = useStageOps();
  onDestroy(() => stageOps.setHighlightParts([]));
  const craft = useEditorCraft({ highlight: (ids) => stageOps.setHighlightParts(ids.map(String)) });
  // What KSP's editor shows (read-only), for the toolbar to light.
  const editorState = useEditorState();
  // KSP's editor's actions: one model for both bars, one action at a time.
  const actions = useEditorActions();
  // Dev only: what KSP's editor would show, set by hand (the browser has
  // no KSP). __novaEditorState([2, 4, 0, 1, 2, null])
  let devEditorState = $state<EditorToolState | null>(null);
  if (import.meta.env.DEV) {
    (window as unknown as { __novaEditorState: (f: EditorStateWire) => void }).__novaEditorState = (f) => (devEditorState = decodeEditorState(f));
  }

  // ----- focusPartId (TANKS row focus) ---------------------------

  // Most recent right-clicked part id. Re-clicking the same part is a
  // new pulse: it goes through null so the panel's effect runs again.
  let focusPartId = $state<string | null>(null);

  // ----- ContextMenu state ---------------------------------------

  let menu = $state<{ items: MenuItem[]; x: number; y: number } | null>(null);

  let cursorX = 0;
  let cursorY = 0;
  $effect(() => {
    const onDown = (e: MouseEvent) => {
      cursorX = e.clientX;
      cursorY = e.clientY;
    };
    document.addEventListener('mousedown', onDown, true);
    return () => document.removeEventListener('mousedown', onDown, true);
  });

  // The part whose information is open (its definition name) and where.
  let info = $state<{ name: string; x: number; y: number } | null>(null);
  const infoDef = $derived(info ? craft.loadout.catalog?.parts?.get(info.name) : undefined);

  // Dev only: open a part's card by definition name, as the part menu does
  // (the browser has no KSP to right-click in). __novaPartInfo('rtg')
  if (import.meta.env.DEV) {
    (window as unknown as { __novaPartInfo: (n: string) => void }).__novaPartInfo = (n) => (info = { name: n, x: 200, y: 120 });
  }

  // The procedural part whose dimensions are open (its id) and where; the
  // part is read from the document as it changes.
  let shaping = $state<{ id: number; x: number; y: number } | null>(null);
  const shapePart = $derived(shaping ? craft.doc?.parts.find((p) => p.id === shaping!.id) : undefined);
  const shapeDef = $derived(shapePart ? craft.loadout.catalog?.parts?.get(shapePart.name) : undefined);

  // Dev only: open a part's dimensions by its id, as the part menu does.
  // __novaShape(3)
  if (import.meta.env.DEV) {
    (window as unknown as { __novaShape: (id: number) => void }).__novaShape = (id) => (shaping = { id, x: 320, y: 140 });
  }

  const commands = useCommands();

  // The crewed part whose seats are open (its id) and where.
  let seating = $state<{ id: number; x: number; y: number } | null>(null);
  const seatPart = $derived(seating ? craft.doc?.parts.find((p) => p.id === seating!.id) : undefined);
  const seatDef = $derived(seatPart ? craft.loadout.catalog?.parts?.get(seatPart.name) : undefined);

  // Dev only: open a part's seats by its id, as the part menu does.
  // __novaSeats(1)
  if (import.meta.env.DEV) {
    (window as unknown as { __novaSeats: (id: number) => void }).__novaSeats = (id) => (seating = { id, x: 320, y: 140 });
  }

  // ----- Item factory --------------------------------------------

  /** One-shot actions on a part, from the document and the catalogue. */
  function buildItems(part: DocPart, x: number, y: number): MenuItem[] {
    const items: MenuItem[] = [];
    if (craft.loadout.catalog?.parts?.has(part.name)) {
      items.push({ label: 'Part information', onSelect: () => (info = { name: part.name, x, y }) });
    }
    if (craft.loadout.catalog?.parts?.get(part.name)?.shape) {
      items.push({ label: 'Shape…', onSelect: () => (shaping = { id: part.id, x, y }) });
    }
    if ((craft.loadout.catalog?.parts?.get(part.name)?.seats.length ?? 0) > 0) {
      items.push({ label: 'Seats…', onSelect: () => (seating = { id: part.id, x, y }) });
    }
    if (part.hasLeg) {
      // The leg and its symmetry counterparts, as they were placed.
      const extended = !part.legsExtended;
      const parts = [part.id, ...part.symmetry.filter((id) => id !== part.id && craft.doc?.parts.find((p) => p.id === id)?.hasLeg)];
      items.push({
        label: extended ? 'Launch extended' : 'Launch folded',
        onSelect: () => void commands.run(`legs:${part.id}`, { case: 'setLegsAtLaunch', value: { parts, extended } }),
      });
    }
    return items;
  }

  // ----- PawTopic subscription -----------------------------------

  const unsubPaw = ksp.subscribe(PawTopic, (raw) => {
    const partId = Array.isArray(raw) && typeof raw[0] === 'string' ? raw[0] : null;
    if (!partId) return;

    // Focus pulse for the vessel panel — toggle through null so
    // re-clicking the same part fires the $effect again.
    focusPartId = null;
    queueMicrotask(() => { focusPartId = partId; });

    const x = cursorX;
    const y = cursorY;
    const part = craft.doc?.parts.find((p) => String(p.id) === partId);
    const items = part ? buildItems(part, x, y) : [];
    menu = items.length > 0 ? { x, y, items } : null;
  });
  onDestroy(unsubPaw);
</script>

<!-- Every action of the toolbar goes to nova-server; only what KSP's
     editor shows (its tool, symmetry, snap) comes from Dragonglass. -->
<EditorToolbar files={craft.files} status={craft.status} {actions} />
<EditorToolsBar {actions} ready={craft.files.status === 'ready' && craft.files.pending === null} shows={editorState.current ?? devEditorState} />

<!-- Nova's parts list, where stock's was: picks and throw-aways go to
     nova-server; the pictures and the turning part come from Dragonglass. -->
<PartsBrowser />

<EditorVesselPanel {craft} {focusPartId} />


{#if infoDef && info}
  <PartInfoPopup def={infoDef} x={info.x} y={info.y} onclose={() => (info = null)} />
{/if}

{#if shaping && shapePart && shapeDef?.shape}
  <ShapePopup part={shapePart} def={shapeDef} x={shaping.x} y={shaping.y} onclose={() => (shaping = null)} />
{/if}

{#if seating && seatPart && seatDef && seatDef.seats.length > 0}
  <SeatsPopup part={seatPart} def={seatDef} x={seating.x} y={seating.y} onclose={() => (seating = null)} />
{/if}

{#if menu}
  <ContextMenu items={menu.items} x={menu.x} y={menu.y} onDismiss={() => (menu = null)} />
{/if}
