<script lang="ts">
  // One section of the vessel view: a head that answers the section's
  // question in one line while it is closed, and a body.
  //
  //   › Power                      +6.20 kW  71%
  //   › Life support ■    CO₂ scrubber B saturated  now
  //
  // Owns no persistence: the parent holds the open state (bind it, or
  // pass it and listen to `ontoggle`).

  import type { Snippet } from 'svelte';
  import type { Severity } from '../../design/model';
  import StatusMark from '../../ui/StatusMark.svelte';

  interface Props {
    /** Stable id, for accessibility and for scrolling to the section. */
    id: string;
    /** Title, sentence case: "Power", "Life support". */
    title: string;
    open?: boolean;
    /** Called with the new state when the player opens or closes it. */
    ontoggle?: (open: boolean) => void;
    /** Status of what the section covers. Shown as a mark beside the
     *  title and as the colour of the headline. Nominal shows nothing. */
    severity?: Severity;
    /** The section's answer while it is closed: "+6.20 kW  71%". */
    headline?: string;
    /** Mount the body only while open. */
    lazy?: boolean;
    children?: Snippet;
  }

  let { id, title, open = $bindable(true), ontoggle, severity = 'nominal', headline, lazy = false, children }: Props = $props();

  const bodyId = $derived(`acs-${id}-body`);
  const headId = $derived(`acs-${id}-head`);

  function toggle(): void {
    open = !open;
    ontoggle?.(open);
  }
</script>

<section class="acs acs--{severity}" class:acs--open={open} data-section={id}>
  <button type="button" id={headId} class="acs__head" aria-expanded={open} aria-controls={bodyId} onclick={toggle}>
    <svg class="acs__chev" class:acs__chev--open={open} viewBox="0 0 8 8" aria-hidden="true">
      <path d="M2.5 1.5 L5.5 4 L2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" />
    </svg>
    <span class="acs__title">{title}</span>
    {#if severity === 'warning' || severity === 'caution'}
      <StatusMark level={severity} size={9} />
    {/if}
    <span class="acs__spacer"></span>
    {#if headline}<span class="acs__summary">{headline}</span>{/if}
  </button>

  {#if children && (!lazy || open)}
    <div id={bodyId} class="acs__body" role="region" aria-labelledby={headId} hidden={!open}>
      {@render children()}
    </div>
  {/if}
</section>

<style>
  .acs {
    display: flex;
    flex-direction: column;
    border-top: 1px solid var(--nv-rule);
  }

  .acs__head {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 var(--nv-s3);
    border: 0;
    background: transparent;
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background var(--nv-fast) var(--nv-ease);
  }
  .acs__head:hover { background: var(--nv-raise); }
  .acs__head:focus-visible { outline: 1px solid var(--nv-select); outline-offset: -1px; }

  .acs__chev {
    flex: 0 0 8px;
    width: 8px;
    height: 8px;
    color: var(--nv-fg-3);
    transition: transform var(--nv-fast) var(--nv-ease);
  }
  .acs__chev--open { transform: rotate(90deg); }

  .acs__title { flex: 0 0 auto; font-size: var(--nv-t-title); font-weight: 700; }
  .acs__spacer { flex: 1 1 auto; }

  /* The headline: the section's answer while it is closed. */
  .acs__summary {
    flex: 0 1 auto;
    min-width: 0;
    color: var(--nv-fg-2);
    white-space: pre;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .acs--caution .acs__summary { color: var(--nv-caution); }
  .acs--warning .acs__summary { color: var(--nv-warning); }

  .acs__body {
    padding: 2px var(--nv-s3) var(--nv-s3);
    color: var(--nv-fg);
    font-size: var(--nv-t-body);
  }
</style>
