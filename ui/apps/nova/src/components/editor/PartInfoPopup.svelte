<script lang="ts">
  // What a part is (PartSheet, on nova-server's catalogue; EDIT-36,
  // ENG-22, ENG-26), opened from the part menu ("Part information") on a
  // part of the craft: it stands where the right-click was and closes from
  // its title bar. The parts browser's card (parts/PartCard) is the same
  // sheet, with the part's picture.

  import type { PartDef } from '../../craft/part-info';
  import PartSheet from './PartSheet.svelte';

  interface Props {
    def: PartDef;
    /** Where the right-click was, in CSS pixels. */
    x: number;
    y: number;
    onclose: () => void;
  }
  let { def, x, y, onclose }: Props = $props();

  // ----- Placement ------------------------------------------------

  const VIEWPORT_MARGIN = 12;
  const POINTER_GAP = 10;

  let popupEl: HTMLDivElement | null = $state(null);
  let placed = $state<{ x: number; y: number; flipped: boolean } | null>(null);

  // Beside the pointer, flipped to its left if the right side would clip
  // the viewport, and held inside it vertically.
  $effect(() => {
    if (!popupEl) {
      placed = null;
      return;
    }
    void def;
    const rect = popupEl.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let px = x + POINTER_GAP;
    let flipped = false;
    if (px + rect.width + VIEWPORT_MARGIN > vw) {
      px = x - rect.width - POINTER_GAP;
      flipped = true;
    }
    px = Math.max(VIEWPORT_MARGIN, px);
    let py = y;
    if (py + rect.height + VIEWPORT_MARGIN > vh) py = vh - rect.height - VIEWPORT_MARGIN;
    py = Math.max(VIEWPORT_MARGIN, py);
    placed = { x: px, y: py, flipped };
  });
</script>

<div
  bind:this={popupEl}
  class="pip-at"
  class:pip-at--placed={placed !== null}
  style:left="{(placed?.x ?? -9999)}px"
  style:top="{(placed?.y ?? -9999)}px"
>
  <PartSheet {def} flipped={placed?.flipped} {onclose} />
</div>

<style>
  .pip-at {
    position: fixed;
    z-index: 1200;
    pointer-events: auto;
    opacity: 0;
    transform: translateY(-4px);
    transition: opacity 160ms cubic-bezier(0.2, 0.8, 0.25, 1),
                transform 200ms cubic-bezier(0.16, 1, 0.3, 1);
  }
  .pip-at--placed {
    opacity: 1;
    transform: translateY(0);
  }
</style>
