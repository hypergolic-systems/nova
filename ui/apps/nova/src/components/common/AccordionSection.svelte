<script lang="ts">
  // One collapsible section in an Accordion. Owns no persistence —
  // open state is `$bindable` so the parent Accordion (or a sibling
  // store) decides whether to persist to localStorage, sidecar, or
  // memory only.
  //
  // The `summary` snippet is rendered ALWAYS — open or collapsed —
  // sitting in the right edge of the header. That's how a collapsed
  // POWER section can still show "−1.4 kW" without expanding. Pass
  // it `{ open }` if the summary content should differ between
  // states (e.g. hide a long detail string when already open).

  import type { Snippet } from 'svelte';
  import type { Severity } from '../../design/model';
  import StatusMark from '../../ui/StatusMark.svelte';

  interface Props {
    /** Stable id for accessibility + (optional) persistence. */
    id: string;
    /** Title, sentence case: "Power", "Life support". */
    title: string;
    /** Two-way bound open state. Parent reads/writes; defaults open. */
    open?: boolean;
    /** When true, the entire section (head + body) is removed from the
     *  flow. Used by the panel to hide categories that have no hardware
     *  on the current vessel. */
    vacant?: boolean;
    /** Status of what the section covers. Shown as a mark beside the
     *  title and as the colour of the headline. Nominal shows nothing. */
    severity?: Severity;
    /** One line that answers the section's question while it is closed:
     *  "+6.20 kW  71%". Plain text; use `summary` for markup. */
    headline?: string;
    /** Mount the body only while open. For bodies that are expensive and
     *  do not need to report back while closed. */
    lazy?: boolean;
    /** Optional small monogram glyph left of the title. */
    kindIcon?: Snippet;
    /** Right-edge collapsed-state summary; rendered open OR collapsed. */
    summary?: Snippet<[{ open: boolean }]>;
    /** Body slot. Always mounted so the child view's reactive state
     *  (e.g. hasContent) stays current whether the section is open or
     *  collapsed — collapsed only hides via the `hidden` attribute. */
    children?: Snippet;
  }

  let {
    id,
    title,
    open = $bindable(true),
    vacant = false,
    severity = 'nominal',
    headline,
    lazy = false,
    kindIcon,
    summary,
    children,
  }: Props = $props();

  const bodyId = $derived(`acs-${id}-body`);
  const headId = $derived(`acs-${id}-head`);

  function toggle(): void {
    open = !open;
  }
</script>

<!-- The section is ALWAYS rendered (and, unless `lazy`, the child view
     ALWAYS mounted): `vacant` only adds a `display:none` class. If the
     whole `<section>` were gated on `{#if !vacant}`, an empty initial
     parts list would set hasContent=false, unmount the view, and the
     view could never recompute when data arrived. -->
<section
  class="acs acs--{severity}"
  class:acs--open={open}
  class:acs--vacant={vacant}
  data-section={id}
>
  <button
    type="button"
    id={headId}
    class="acs__head"
    aria-expanded={open}
    aria-controls={bodyId}
    onclick={toggle}
  >
    <svg class="acs__chev" class:acs__chev--open={open} viewBox="0 0 8 8" aria-hidden="true">
      <path d="M2.5 1.5 L5.5 4 L2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" />
    </svg>

    {#if kindIcon}
      <span class="acs__kind" aria-hidden="true">{@render kindIcon()}</span>
    {/if}

    <span class="acs__title">{title}</span>
    {#if severity === 'warning' || severity === 'caution'}
      <StatusMark level={severity} size={9} />
    {/if}

    <span class="acs__spacer"></span>

    {#if summary}
      <span class="acs__summary">{@render summary({ open })}</span>
    {:else if headline}
      <span class="acs__summary">{headline}</span>
    {/if}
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
  /* Vacant: the child view reported no content for this vessel. Hidden
     with display:none, not {#if}, so the view stays mounted and the
     section reappears the moment matching hardware does. */
  .acs--vacant { display: none; }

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

  .acs__kind {
    flex: 0 0 12px;
    width: 12px;
    height: 12px;
    color: var(--nv-fg-2);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }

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
