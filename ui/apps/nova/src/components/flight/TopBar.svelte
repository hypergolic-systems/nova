<script lang="ts">
  // Top-left: time. Universal time, warp, and the mission clock of the
  // vessel being flown, on one line. Presentation only.
  //
  // The old bar ran the full width of the screen at 48px to hold three
  // readouts. This one is as wide as its content, and the rest of the
  // top edge belongs to the game unless something needs saying, in which
  // case the annunciator (top centre) says it.

  import type { Snippet } from 'svelte';
  import { fmtUtClock } from '../../ui/format';

  interface Props {
    /** Universal time. Undefined when no source has one. */
    ut?: number;
    /** UT seconds per real second. */
    rate: number;
    paused?: boolean;
    physicsWarp?: boolean;
    /** Formatted mission elapsed time of the flown vessel. */
    met?: string;
    /** Extra cells to the right (the fleet button). */
    children?: Snippet;
  }
  let { ut, rate, paused = false, physicsWarp = false, met, children }: Props = $props();

  const clock = $derived(ut === undefined ? null : fmtUtClock(ut));
  const warping = $derived(!paused && Math.abs(rate - 1) > 0.01);
  const rateText = $derived(
    rate >= 1 ? `${Math.round(rate).toLocaleString('en-US')}×` : `${rate.toFixed(2)}×`,
  );
</script>

<div class="tb nv nv-panel">
  {#if clock}
    <div class="tb__cell" title="Universal time">
      <span class="tb__date">{clock.date}</span>
      <span class="tb__time">{clock.time}</span>
    </div>
  {/if}
  <div class="tb__cell tb__warp" class:tb__warp--on={warping} class:tb__warp--paused={paused} title="Time warp">
    {#if paused}
      <svg viewBox="0 0 10 10" width="10" height="10" aria-hidden="true"><path d="M2 1h2v8H2zM6 1h2v8H6z" fill="currentColor" /></svg>
      <span>Paused</span>
    {:else}
      <svg viewBox="0 0 14 10" width="14" height="10" aria-hidden="true">
        <path d="M1 1l5 4-5 4z" fill="currentColor" />
        {#if warping}<path d="M7 1l5 4-5 4z" fill="currentColor" />{/if}
      </svg>
      <span>{rateText}{physicsWarp && warping ? ' physics' : ''}</span>
    {/if}
  </div>
  {#if met}
    <div class="tb__cell" title="Mission elapsed time">
      <span class="tb__met">{met}</span>
    </div>
  {/if}
  {#if children}{@render children()}{/if}
</div>

<style>
  .tb {
    position: fixed;
    top: 8px;
    left: 8px;
    z-index: 60;
    display: flex;
    align-items: stretch;
    height: 28px;
  }
  .tb__cell {
    display: flex;
    align-items: baseline;
    gap: 6px;
    padding: 0 10px;
    line-height: 28px;
    white-space: nowrap;
  }
  .tb__cell + .tb__cell { border-left: 1px solid var(--nv-rule); }
  .tb__date { color: var(--nv-fg-2); }
  .tb__time { font-size: var(--nv-t-clock); font-weight: 700; }
  .tb__met { font-size: var(--nv-t-title); }
  .tb__warp { align-items: center; color: var(--nv-fg-2); }
  /* Warp is a state the player set and must not forget: lit while on. */
  .tb__warp--on { color: var(--nv-on-ink); background: var(--nv-plan); font-weight: 700; }
  .tb__warp--paused { color: var(--nv-on-ink); background: var(--nv-fg-2); font-weight: 700; }
</style>
