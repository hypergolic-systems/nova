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
  //      do not merit a row of the view. Its items come from the craft
  //      document. Today there are none: the one the old editor had, a
  //      decoupler's full separation (STAGE-12), needs decoupler options
  //      on the document, which the server does not have. With no item
  //      the menu does not open.
  //
  // The parts list's hover popup (ENG-22) is not mounted: it read the old
  // mod's NovaPartInfo topic, which nothing serves under the new client,
  // and the server's catalogue has no part definitions yet
  // (docs/ui-design.md §20). `components/editor/PartInfoPopup.svelte` is
  // kept as the old design of what it showed.

  import { onDestroy } from 'svelte';
  import { getKsp } from '@dragonglass/telemetry/svelte';
  import { PawTopic } from '@dragonglass/telemetry/core';
  import { ContextMenu, type MenuItem } from '@dragonglass/instruments';
  import SideRack from './components/SideRack.svelte';
  import CraftBar from './components/craft/CraftBar.svelte';
  import VesselView from './components/vessel/VesselView.svelte';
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

  /** One-shot actions on a part, from the document. None yet: see the
   *  note at the top (STAGE-12 waits on decoupler options). */
  function itemsFor(_part: DocPart): MenuItem[] {
    return [];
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
    {/snippet}
  </VesselView>
</SideRack>

{#if menu}
  <ContextMenu items={menu.items} x={menu.x} y={menu.y} onDismiss={() => (menu = null)} />
{/if}
