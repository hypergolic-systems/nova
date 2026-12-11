<script lang="ts">
  // Docked vertical instrument rack. Pins to the right edge of the
  // viewport, top-to-bottom. A drawer-pull-style tab on the left
  // edge — vertically centred — doubles as a click-to-collapse and
  // drag-to-resize handle:
  //
  //   • click (no movement)    → toggle collapsed
  //   • drag past threshold    → resize to follow pointer
  //   • drag from collapsed    → expand + resize in one motion
  //
  // Width and collapsed state both persist to localStorage, so the
  // player's rack disposition survives scene reloads.
  //
  // Animation model: the whole chassis (col + body) slides as a
  // single unit. `transform: translateX(width - TAB_W)` when
  // collapsed parks the body off-screen to the right while leaving
  // the tab column visible at the viewport's right edge. That way
  // the close gesture reads as a drawer being pushed in — body
  // content slides off with the chassis — rather than the body
  // popping out of existence while the tab flies separately.
  //
  // `--nova-rack-w` on <html> reports the effective visible width
  // (TAB_W when collapsed) for any future external consumers.

  import type { Snippet } from 'svelte';
  import { onMount } from 'svelte';

  interface Props {
    children: Snippet;
    /** Inset from the viewport top, in px. Flight docks below its
     *  48-px FlightTopBar; the editor passes a larger value to clear
     *  KSP's launch/save/load button row in the top-right. */
    top?: number;
    /** localStorage key prefix for width + collapsed state. Distinct
     *  per scene so the editor rack's disposition is independent of
     *  the flight rack's. Section open-state is persisted separately
     *  by the panel that fills the rack. */
    storageKey?: string;
  }

  let { children, top = 44, storageKey = 'nova.rack' }: Props = $props();

  const DEFAULT_W = 400;
  const MIN_W = 360;
  /** Width of `.sr__col` — the strip that stays in-view when collapsed. */
  const TAB_W = 12;
  /** Gap between the rack and the viewport's right edge. */
  const MARGIN = 8;
  const DRAG_THRESHOLD = 4;
  const STORAGE_W = $derived(`${storageKey}.w`);
  const STORAGE_C = $derived(`${storageKey}.collapsed`);

  let width = $state(DEFAULT_W);
  let collapsed = $state(false);
  let dragging = $state(false);

  function maxW(): number {
    return 640;
  }

  function clamp(w: number): number {
    return Math.max(MIN_W, Math.min(maxW(), w));
  }

  function publish(): void {
    document.documentElement.style.setProperty(
      '--nova-rack-w',
      collapsed ? `${TAB_W}px` : `${width}px`,
    );
  }

  onMount(() => {
    const rawW = localStorage.getItem(STORAGE_W);
    const parsedW = rawW ? Number(rawW) : NaN;
    width = clamp(Number.isFinite(parsedW) ? parsedW : DEFAULT_W);
    collapsed = localStorage.getItem(STORAGE_C) === '1';
    publish();
  });

  // ---- Tab pointer handling --------------------------------------

  let active = false;
  let moved = false;
  let downX = 0;
  let startW = 0;

  function onPointerDown(e: PointerEvent): void {
    if (e.button !== 0) return;
    active = true;
    moved = false;
    downX = e.clientX;
    startW = width;
    (e.target as Element).setPointerCapture?.(e.pointerId);
    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('pointerup', onPointerUp);
    e.preventDefault();
  }

  function onPointerMove(e: PointerEvent): void {
    if (!active) return;
    const delta = downX - e.clientX;
    if (!moved && Math.abs(delta) < DRAG_THRESHOLD) return;
    moved = true;
    dragging = true;
    if (collapsed) {
      collapsed = false;
    }
    width = clamp(startW + delta);
    publish();
  }

  function onPointerUp(): void {
    if (!active) return;
    active = false;
    window.removeEventListener('pointermove', onPointerMove);
    window.removeEventListener('pointerup', onPointerUp);

    if (!moved) {
      collapsed = !collapsed;
      publish();
    }
    dragging = false;
    try {
      localStorage.setItem(STORAGE_W, String(width));
      localStorage.setItem(STORAGE_C, collapsed ? '1' : '0');
    } catch {
      /* quota / disabled storage — silently ignore */
    }
  }

  // Transform value is set inline so the initial paint snaps to the
  // hydrated collapsed state instead of animating from open to
  // closed on first mount.
  const transform = $derived(
    collapsed ? `translateX(${width + MARGIN - TAB_W}px)` : 'translateX(0)',
  );
</script>

<aside
  class="sr nv"
  class:sr--collapsed={collapsed}
  class:sr--dragging={dragging}
  style:width="{width}px"
  style:top="{top}px"
  style:--sr-top="{top}px"
  style:transform={transform}
  aria-label="Vessel rack"
>
  <!-- Tab column: holds the drawer-pull tab. 32-px wide strip that
       remains in the viewport when the rest of the chassis has
       slid off to the right. The tab itself is absolutely
       positioned and vertically centred relative to the full rack
       height. -->
  <div class="sr__col">
    <button
      type="button"
      class="sr__tab"
      aria-label={collapsed ? 'Expand vessel rack' : 'Collapse vessel rack'}
      aria-expanded={!collapsed}
      aria-controls="sr-body"
      title={collapsed ? 'Expand (drag to resize)' : 'Collapse (drag to resize)'}
      onpointerdown={onPointerDown}
    >
      <svg class="sr__tab-chev" viewBox="0 0 8 12" aria-hidden="true">
        <path
          d="M5.5 1 L1.5 6 L5.5 11"
          fill="none"
          stroke="currentColor"
          stroke-width="1.3"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </button>
  </div>

  <div id="sr-body" class="sr__body nv-panel nv-scroll">
    {@render children()}
  </div>
</aside>

<style>
  /* The rack floats: it is as tall as its content, up to the viewport,
     and no taller. A probe's rack is a short card and the game shows
     through below it; a station's fills the edge and scrolls. The
     collapse animation rides on `transform`, so the body slides with
     the chassis as one unit. */
  .sr {
    position: fixed;
    /* top inset set inline via style:top */
    right: 8px;
    z-index: 50;
    /* Lengths inside a zoomed element are multiplied by the zoom; vh is
       not. Divide so the rack ends 8px above the real viewport bottom. */
    max-height: calc(100vh / var(--nv-scale, 1) - var(--sr-top) - 8px);
    display: flex;
    flex-direction: row;
    transition: transform var(--nv-slow) var(--nv-ease);
  }
  .sr--collapsed { pointer-events: none; }
  .sr--collapsed .sr__col,
  .sr--collapsed .sr__tab { pointer-events: auto; }
  .sr--dragging { transition: none; cursor: ew-resize; }
  :global(body:has(.sr--dragging)) { cursor: ew-resize; }

  /* Handle column: click to collapse, drag to resize. */
  .sr__col {
    flex: 0 0 12px;
    width: 12px;
    position: relative;
  }
  .sr__tab {
    position: absolute;
    top: 0;
    left: 0;
    width: 10px;
    height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--nv-radius) 0 0 var(--nv-radius);
    background: var(--nv-panel);
    box-shadow: var(--nv-edge);
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    color: var(--nv-fg-2);
    transition: color var(--nv-fast) var(--nv-ease);
  }
  .sr--dragging .sr__tab { cursor: ew-resize; }
  .sr__tab:hover { color: var(--nv-select); }
  .sr__tab-chev {
    width: 6px;
    height: 10px;
    /* The path draws "<". Open: rotate to ">" (push the rack away). */
    transform: rotate(180deg);
    transition: transform var(--nv-slow) var(--nv-ease);
  }
  .sr--collapsed .sr__tab-chev { transform: rotate(0deg); }

  .sr__body {
    flex: 1 1 0;
    min-width: 0;
    min-height: 0;
  }
</style>
