<script lang="ts">
  // The level bar. One bar for every stored quantity in the UI.
  //
  // The fill is white when nothing is wrong: colour on a gauge always
  // means the simulation has flagged it, never "this is the oxygen one".
  // Quarter marks are cut into the track so a level can be read to about
  // 5% without the number. `reserve` draws the line the player wants to
  // stay above.
  //
  // The fill is a transform, so a changing level costs no layout.

  import type { Severity } from '../design/model';

  interface Props {
    /** 0..1. */
    fraction: number;
    severity?: Severity;
    reserve?: number;
    /** Thinner, for member rows. */
    slim?: boolean;
  }
  let { fraction, severity = 'nominal', reserve, slim = false }: Props = $props();

  const f = $derived(Number.isFinite(fraction) ? Math.max(0, Math.min(1, fraction)) : 0);
  // Three decimals is a tenth of a pixel on the widest gauge: the DOM is
  // only touched when the bar would visibly move.
  const scale = $derived(f.toFixed(3));
</script>

<div
  class="g g--{severity}"
  class:g--slim={slim}
  role="meter"
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={Math.round(f * 100)}
>
  <div class="g__fill" style:transform="scaleX({scale})"></div>
  {#if reserve !== undefined}
    <div class="g__reserve" style:left="{reserve * 100}%"></div>
  {/if}
</div>

<style>
  .g {
    position: relative;
    height: 8px;
    min-width: 24px;
    background: var(--nv-well);
    /* Quarter marks: 1px gaps punched through track and fill alike. */
    -webkit-mask-image: linear-gradient(90deg, #000 calc(100% - 1px), transparent 0);
    -webkit-mask-size: 25% 100%;
    mask-image: linear-gradient(90deg, #000 calc(100% - 1px), transparent 0);
    mask-size: 25% 100%;
  }
  .g--slim { height: 4px; }
  .g__fill {
    position: absolute;
    inset: 0;
    transform-origin: left center;
    background: var(--nv-fg);
  }
  .g--caution .g__fill { background: var(--nv-caution); }
  .g--warning .g__fill { background: var(--nv-warning); }
  .g__reserve {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 2px;
    margin-left: -1px;
    background: var(--nv-select);
  }
</style>
