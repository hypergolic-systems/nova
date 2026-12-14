<script lang="ts">
  // The status glyph. Shape carries the meaning as well as colour, so it
  // survives colour-blindness and a tinted backdrop:
  //   warning   filled triangle, red     act now
  //   caution   filled square, amber     act soon
  //   advisory  ring, grey               worth knowing
  //   plan      hollow diamond, magenta  something the player scheduled
  //   nominal   nothing (the slot keeps its width so rows align)

  import type { Severity } from '../design/model';

  interface Props {
    level: Severity | 'plan';
    size?: number;
    /** Blink three times on mount. For a notice the player has not seen. */
    attention?: boolean;
  }
  let { level, size = 10, attention = false }: Props = $props();
</script>

<svg
  class="sm sm--{level}"
  class:nv-attention={attention}
  width={size}
  height={size}
  viewBox="0 0 10 10"
  aria-hidden={level === 'nominal'}
  role={level === 'nominal' ? undefined : 'img'}
  aria-label={level === 'nominal' ? undefined : level}
>
  {#if level === 'warning'}
    <path d="M5 0.6 L9.7 9.2 L0.3 9.2 Z" fill="currentColor" />
  {:else if level === 'caution'}
    <rect x="1" y="1" width="8" height="8" fill="currentColor" />
  {:else if level === 'advisory'}
    <circle cx="5" cy="5" r="3.3" fill="none" stroke="currentColor" stroke-width="1.4" />
  {:else if level === 'plan'}
    <path d="M5 0.9 L9.1 5 L5 9.1 L0.9 5 Z" fill="none" stroke="currentColor" stroke-width="1.4" />
  {/if}
</svg>

<style>
  .sm { flex: 0 0 auto; display: block; }
  .sm--warning { color: var(--nv-warning); }
  .sm--caution { color: var(--nv-caution); }
  .sm--advisory { color: var(--nv-fg-2); }
  .sm--plan { color: var(--nv-plan); }
</style>
