<script lang="ts">
  // The layer that shows vessel cards for what the player points at in
  // KSP's own UI. Mounted by the tracking-station overlay (where it is
  // the whole of Nova's UI) and by the flight HUD (for the map view).
  //
  //   hover card   beside the thing hovered: to the right of the stock
  //                vessel list for a list row, beside the cursor for a
  //                map icon. Placed ONCE, when the hover starts, and then
  //                still. Nova never follows a moving icon: the page is
  //                composited a frame or more behind the game's camera,
  //                and anything pinned to the 3D scene would swim.
  //   pinned card  for the vessel selected in the stock UI, in a fixed
  //                slot clear of stock's widgets. The same card.
  //
  // Timing, tuned for sweeping the pointer across many vessels:
  //   - the first card appears after a 70 ms rest, so crossing an icon
  //     on the way somewhere else shows nothing;
  //   - once a card is up, moving to another vessel swaps it at once,
  //     with no fade: the eye is already there;
  //   - leaving holds the card for 120 ms, so the gap between two list
  //     rows or two neighbouring icons does not blink it.
  // The only motion is the card being there or not.
  //
  // Cost: nothing while nothing is hovered or selected. A card's numbers
  // follow the clock at 4 Hz like the rest of the UI. Placement runs
  // when a hover starts or the card's size changes, never per frame.

  import { hud, noticesFor } from '../../design/hud.svelte';
  import { placeBeside, placeDocked } from '../../design/place';
  import { pointer } from '../../design/pointer.svelte';
  import type { PointerTarget, Rect } from '../../design/model';
  import VesselCard from './VesselCard.svelte';

  const APPEAR_MS = 70;
  const LINGER_MS = 120;

  /** The hover being shown. Lags `pointer.hovered` by the timing above. */
  let shown = $state.raw<PointerTarget | null>(null);
  let timer: ReturnType<typeof setTimeout> | null = null;

  $effect(() => {
    const next = pointer.hovered;
    if (timer !== null) clearTimeout(timer);
    timer = null;
    if (next === null) {
      if (shown !== null) timer = setTimeout(() => (shown = null), LINGER_MS);
    } else if (shown !== null) {
      shown = next;
    } else {
      timer = setTimeout(() => (shown = next), APPEAR_MS);
    }
    return () => {
      if (timer !== null) clearTimeout(timer);
    };
  });

  const world = $derived(hud.world);
  const pinnedVessel = $derived(world && pointer.selectedId ? world.vessels[pointer.selectedId] : undefined);
  // Pointing at the selected vessel adds nothing: its card is already up.
  const hoverVessel = $derived(
    world && shown && shown.vesselId !== pointer.selectedId ? world.vessels[shown.vesselId] : undefined,
  );

  let hoverEl = $state<HTMLElement | null>(null);
  let pinnedEl = $state<HTMLElement | null>(null);
  let hoverAt = $state.raw<Rect | null>(null);
  let pinnedAt = $state.raw<Rect | null>(null);
  let view = $state.raw({ w: window.innerWidth, h: window.innerHeight });
  /** Card sizes as laid out, in page pixels (after the UI scale). */
  let hoverSize = $state.raw<{ w: number; h: number } | null>(null);
  let pinnedSize = $state.raw<{ w: number; h: number } | null>(null);

  function watch(el: HTMLElement | null, set: (s: { w: number; h: number } | null) => void): (() => void) | void {
    if (!el) {
      set(null);
      return;
    }
    const measure = (): void => {
      const r = el.getBoundingClientRect();
      set({ w: Math.ceil(r.width), h: Math.ceil(r.height) });
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }
  $effect(() => watch(pinnedEl, (s) => (pinnedSize = s)));
  $effect(() => watch(hoverEl, (s) => (hoverSize = s)));

  $effect(() => {
    pinnedAt = pinnedSize ? placeDocked(pinnedSize, view, pointer.keepOut) : null;
  });
  $effect(() => {
    const target = shown;
    if (!target || !hoverSize) {
      hoverAt = null;
      return;
    }
    // The pinned card is furniture too.
    const keepOut = pinnedAt ? [...pointer.keepOut, pinnedAt] : pointer.keepOut;
    hoverAt = placeBeside(target.anchor, target.source, hoverSize, view, keepOut);
  });
</script>

<svelte:window onresize={() => (view = { w: window.innerWidth, h: window.innerHeight })} />

{#if world}
  {#if pinnedVessel}
    <div
      class="vcl"
      class:vcl--placed={pinnedAt !== null}
      style:transform={pinnedAt ? `translate(${pinnedAt.x}px, ${pinnedAt.y}px)` : undefined}
      bind:this={pinnedEl}
    >
      <VesselCard vessel={pinnedVessel} summary={pinnedVessel} notices={noticesFor(pinnedVessel.id)} ut={hud.ut} forecasts={world.forecasts !== false} pinned />
    </div>
  {/if}
  {#if hoverVessel}
    <div
      class="vcl vcl--hover"
      class:vcl--placed={hoverAt !== null}
      style:transform={hoverAt ? `translate(${hoverAt.x}px, ${hoverAt.y}px)` : undefined}
      bind:this={hoverEl}
    >
      <VesselCard vessel={hoverVessel} summary={hoverVessel} notices={noticesFor(hoverVessel.id)} ut={hud.ut} forecasts={world.forecasts !== false} />
    </div>
  {/if}
{/if}

<style>
  /* Positioned in page pixels, the units the mod reports anchors in; the
     card inside carries the UI scale. Hidden until placed, so it is never
     seen at the origin. */
  .vcl {
    position: fixed;
    top: 0;
    left: 0;
    z-index: 70;
    visibility: hidden;
    pointer-events: none;
  }
  .vcl--placed { visibility: visible; }
  .vcl--hover { z-index: 71; }
</style>
