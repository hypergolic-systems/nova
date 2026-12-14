<script lang="ts">
  // The vessel view for what the player points at in KSP's own UI: the
  // stock tracking station, and the map view in flight.
  //
  //   pointed at   the view at a glance, beside the thing hovered: to the
  //                right of the stock list for a list row, beside the
  //                cursor for a map icon. Placed ONCE, when the hover
  //                starts, and then still. Nova never follows a moving
  //                icon: the page is composited a frame or more behind the
  //                game's camera, and anything pinned to the 3D scene
  //                would swim.
  //   selected     the same view, deeper, docked.
  //                `dock="full"` (tracking station): the whole view, with
  //                its controls, in a fixed column on the right edge clear
  //                of stock's widgets. It scrolls inside that column.
  //                `dock="summary"` (flight): headlines only and no input,
  //                beside the rack, which already holds a full view.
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
  // Cost: nothing while nothing is hovered or selected. Numbers follow
  // the clock at 4 Hz like the rest of the UI. Placement runs when a
  // hover starts or a card's size changes, never per frame.

  import { placeBeside, placeDockSlot, placeDocked, type Slot } from '../../design/place';
  import { pointer } from '../../design/pointer.svelte';
  import type { PointerTarget, Rect } from '../../design/model';
  import { uiSettings } from '../../ui/settings.svelte';
  import { useWorldVesselModel } from '../../vessel/adapters/world.svelte';
  import VesselView from './VesselView.svelte';

  interface Props {
    /** How deep the selected vessel's view goes. */
    dock: 'full' | 'summary';
    /** Other Nova furniture a card must not cover (the flight rack), in
     *  page pixels. Read when a card is placed. */
    avoid?: () => Rect[];
    /** A vessel some other surface already shows in full: no card for it. */
    exclude?: string;
    storageKey?: string;
  }
  let { dock, avoid, exclude, storageKey = 'nova.tracking.open' }: Props = $props();

  const APPEAR_MS = 70;
  const LINGER_MS = 120;
  /** The view's width, in its own (scaled) pixels: the rack's. */
  const WIDTH = 400;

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

  const selectedId = $derived(pointer.selectedId && pointer.selectedId !== exclude ? pointer.selectedId : undefined);
  // Pointing at a vessel whose view is already up adds nothing.
  const hoverId = $derived(shown && shown.vesselId !== pointer.selectedId && shown.vesselId !== exclude ? shown.vesselId : undefined);
  const selected = useWorldVesselModel(() => selectedId, { detail: () => dock === 'full' });
  const hover = useWorldVesselModel(() => hoverId);

  let hoverEl = $state<HTMLElement | null>(null);
  let dockEl = $state<HTMLElement | null>(null);
  let hoverAt = $state.raw<Rect | null>(null);
  let view = $state.raw({ w: window.innerWidth, h: window.innerHeight });
  /** Card sizes as laid out, in page pixels (after the UI scale). */
  let hoverSize = $state.raw<{ w: number; h: number } | null>(null);
  let dockSize = $state.raw<{ w: number; h: number } | null>(null);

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
  $effect(() => watch(dockEl, (s) => (dockSize = s)));
  $effect(() => watch(hoverEl, (s) => (hoverSize = s)));

  const scale = $derived(uiSettings.effectiveScale || 1);
  const furniture = (): Rect[] => [...pointer.keepOut, ...(avoid?.() ?? [])];

  // Full: a slot that depends on the screen only, so it is known before
  // the view is laid out and does not move as the view grows.
  const slot = $derived<Slot | null>(dock === 'full' ? placeDockSlot(Math.ceil(WIDTH * scale), view, pointer.keepOut) : null);
  // Summary: a card, placed by its size like the hover card.
  const cardAt = $derived<Rect | null>(dock === 'summary' && dockSize ? placeDocked(dockSize, view, furniture()) : null);
  const dockAt = $derived<Rect | null>(
    slot ? (dockSize ? { x: slot.x, y: slot.y, w: dockSize.w, h: dockSize.h } : null) : cardAt,
  );
  const dockXY = $derived(slot ?? cardAt);

  $effect(() => {
    const target = shown;
    if (!target || !hoverSize) {
      hoverAt = null;
      return;
    }
    // The docked view is furniture too.
    const keepOut = dockAt ? [...furniture(), dockAt] : furniture();
    hoverAt = placeBeside(target.anchor, target.source, hoverSize, view, keepOut);
  });
</script>

<svelte:window onresize={() => (view = { w: window.innerWidth, h: window.innerHeight })} />

{#if selected.current}
  <div
    class="vvl"
    class:vvl--placed={dockXY !== null}
    class:vvl--live={dock === 'full'}
    style:transform={dockXY ? `translate(${dockXY.x}px, ${dockXY.y}px)` : undefined}
    bind:this={dockEl}
  >
    <article
      class="vvl__card vvl__card--selected nv nv-panel"
      class:nv-scroll={dock === 'full'}
      style:max-height={slot ? `${Math.floor(slot.maxH / scale)}px` : undefined}
      aria-label={selected.current.vessel.name}
    >
      <VesselView model={selected.current} depth={dock} {storageKey} />
    </article>
  </div>
{/if}
{#if hover.current}
  <div
    class="vvl vvl--hover"
    class:vvl--placed={hoverAt !== null}
    style:transform={hoverAt ? `translate(${hoverAt.x}px, ${hoverAt.y}px)` : undefined}
    bind:this={hoverEl}
  >
    <article class="vvl__card nv nv-panel" aria-label={hover.current.vessel.name}>
      <VesselView model={hover.current} depth="glance" />
    </article>
  </div>
{/if}

<style>
  /* Positioned in page pixels, the units the mod reports anchors in; the
     card inside carries the UI scale. Hidden until placed, so it is never
     seen at the origin. */
  .vvl {
    position: fixed;
    top: 0;
    left: 0;
    z-index: 70;
    visibility: hidden;
    pointer-events: none;
  }
  .vvl--placed { visibility: visible; }
  /* The full view is used, not just read: it takes the pointer. */
  .vvl--live { pointer-events: auto; }
  .vvl--hover { z-index: 71; }
  .vvl__card { width: 400px; border-left: 2px solid transparent; }
  /* Cyan bar: this is the vessel selected in the game. */
  .vvl__card--selected { border-left-color: var(--nv-select); }
</style>
