<script lang="ts">
  // Editor-scene HUD root: the craft being built, as the vessel view in
  // design mode, from nova-server's craft document (vessel/adapters/editor).
  //
  // A right-click on a part in KSP's editor arrives as Dragonglass's
  // PawTopic pulse (stock's part action window is vetoed). It does two
  // things:
  //
  //   1. The vessel view takes it as a part to show: the propulsion
  //      section opens and the tank loadout editor scrolls to that part's
  //      tank and opens it.
  //   2. The part menu at the pointer: one-shot actions on that part that
  //      do not merit a row of the view. "Part information" opens what the
  //      part is, from the server's catalogue (EDIT-36, ENG-22), in the
  //      rack under the craft bar. The old menu's other item, a
  //      decoupler's full separation (STAGE-12), needs decoupler options
  //      on the document, which the server does not have.
  //
  // The parts list's hover popup shows the same card once the client
  // reports which entry of stock's parts list is pointed at; it does not
  // yet (EDIT-36). `components/editor/PartInfoPopup.svelte` is kept as the
  // old design of what it showed.

  import { onDestroy } from 'svelte';
  import { getKsp } from '@dragonglass/telemetry/svelte';
  import { PawTopic } from '@dragonglass/telemetry/core';
  import { ContextMenu, type MenuItem } from '@dragonglass/instruments';
  import SideRack from './components/SideRack.svelte';
  import CraftBar from './components/craft/CraftBar.svelte';
  import VesselView from './components/vessel/VesselView.svelte';
  import PartInfoCard from './components/editor/PartInfoCard.svelte';
  import { partSheet } from './craft/part-info';
  import type { DocPart } from './staging/model';
  import { useEditorCraftModel } from './vessel/adapters/editor.svelte';

  const ksp = getKsp();

  // The part last right-clicked. Re-clicking the same part is a new
  // pulse: it goes through null so the view's effect runs again.
  let focusPartId = $state<string | null>(null);

  const editor = useEditorCraftModel(() => focusPartId);

  // Clears KSP's editor button row (New / Load / Save / Launch) in the
  // top-right, which is taller than flight's top bar.
  const EDITOR_RACK_TOP = 56;

  // ----- The part menu --------------------------------------------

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

  // The part whose information is open, by definition name.
  let infoOf = $state<string | null>(null);
  const info = $derived.by(() => {
    const def = infoOf ? editor.craft.loadout.catalog?.parts?.get(infoOf) : undefined;
    return def ? partSheet(def) : undefined;
  });

  // Dev only: open a part's card by definition name, as the part menu does
  // (the browser has no KSP to right-click in). __novaPartInfo('rtg')
  if (import.meta.env.DEV) (window as unknown as { __novaPartInfo: (n: string) => void }).__novaPartInfo = (n) => (infoOf = n);

  /** One-shot actions on a part, from the document and the catalogue.
   *  STAGE-12 (full separation) waits on decoupler options. */
  function itemsFor(part: DocPart): MenuItem[] {
    const items: MenuItem[] = [];
    if (editor.craft.loadout.catalog?.parts?.has(part.name)) {
      items.push({ label: 'Part information', onSelect: () => (infoOf = part.name) });
    }
    return items;
  }

  const unsubPaw = ksp.subscribe(PawTopic, (raw) => {
    const partId = Array.isArray(raw) && typeof raw[0] === 'string' ? raw[0] : null;
    if (!partId) return;
    focusPartId = null;
    queueMicrotask(() => {
      focusPartId = partId;
    });
    const part = editor.craft.doc?.parts.find((p) => String(p.id) === partId);
    const items = part ? itemsFor(part) : [];
    menu = items.length > 0 ? { x: cursorX, y: cursorY, items } : null;
  });
  onDestroy(unsubPaw);
</script>

<SideRack top={EDITOR_RACK_TOP} storageKey="nova.editor.rack">
  <VesselView
    model={editor.current}
    depth="full"
    storageKey="nova.editor.rack.open"
    defaultOpen={['prp', 'staging']}
    focus={focusPartId ? 'prp' : null}
  >
    {#snippet banner()}
      <CraftBar model={editor.files} />
      {#if info}<PartInfoCard sheet={info} onclose={() => (infoOf = null)} />{/if}
    {/snippet}
  </VesselView>
</SideRack>

{#if menu}
  <ContextMenu items={menu.items} x={menu.x} y={menu.y} onDismiss={() => (menu = null)} />
{/if}
