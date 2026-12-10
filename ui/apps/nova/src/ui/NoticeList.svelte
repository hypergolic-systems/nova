<script lang="ts">
  // Notices as lines: mark, time, what happens. Most urgent first.
  //
  //   ■      now  CO₂ scrubber B saturated
  //   ■   2h 04m  Cabin CO₂ reaches hazard level
  //   ○  11m 20s  Eclipse begins
  //
  // The time is right-aligned in a fixed column so a stack of them reads
  // as a countdown list. Detail (what to do) shows for the notices that
  // need action, and for all of them when `detail` is 'all'.

  import { noticeDue, noticeSeverity, type Notice } from '../design/model';
  import StatusMark from './StatusMark.svelte';
  import { fmtEta } from './format';

  interface Props {
    notices: Notice[];
    ut: number;
    limit?: number;
    detail?: 'actionable' | 'all' | 'none';
    /** Prefix each line with its vessel's name (fleet-wide lists). */
    vesselName?: (id: string) => string;
    onpick?: (n: Notice) => void;
  }
  let { notices, ut, limit = 4, detail = 'actionable', vesselName, onpick }: Props = $props();

  let expanded = $state(false);
  const shown = $derived(expanded ? notices : notices.slice(0, limit));
</script>

<ul class="nl">
  {#each shown as n (n.id)}
    {@const sev = noticeSeverity(n, ut)}
    {@const level = n.kind === 'plan' ? 'plan' : sev}
    <li>
      <button type="button" class="nl__row nl__row--{level}" onclick={() => onpick?.(n)}>
        <span class="nl__mark"><StatusMark {level} /></span>
        <span class="nl__eta">{noticeDue(n, ut) ? 'now' : fmtEta(n.ut! - ut)}</span>
        <span class="nl__text">
          <span class="nl__title">{#if vesselName}<span class="nl__vessel">{vesselName(n.vesselId)}</span>{/if}{n.title}</span>
          {#if n.detail && (detail === 'all' || (detail === 'actionable' && (sev === 'warning' || sev === 'caution')))}
            <span class="nl__detail">{n.detail}</span>
          {/if}
        </span>
      </button>
    </li>
  {/each}
</ul>
{#if notices.length > limit}
  <button type="button" class="nl__more" onclick={() => (expanded = !expanded)}>
    {expanded ? 'Show fewer' : `${notices.length - limit} more`}
  </button>
{/if}

<style>
  .nl { list-style: none; margin: 0; padding: 0; }
  .nl__row {
    display: grid;
    grid-template-columns: 12px 54px 1fr;
    column-gap: 6px;
    align-items: baseline;
    width: 100%;
    padding: 2px 0;
    border: 0;
    background: none;
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .nl__row:hover { background: var(--nv-raise); }
  .nl__mark { align-self: start; padding-top: 3px; }
  .nl__eta { text-align: right; font-weight: 700; white-space: nowrap; }
  .nl__row--warning .nl__eta { color: var(--nv-warning); }
  .nl__row--caution .nl__eta { color: var(--nv-caution); }
  .nl__row--advisory .nl__eta, .nl__row--plan .nl__eta { font-weight: 400; }
  .nl__row--advisory .nl__title, .nl__row--plan .nl__title { color: var(--nv-fg-2); }
  .nl__text { display: flex; flex-direction: column; min-width: 0; }
  .nl__vessel { font-weight: 700; margin-right: 6px; color: var(--nv-fg); }
  .nl__detail { color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
  .nl__more {
    margin: 2px 0 0 18px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--nv-select);
    font: inherit;
    font-size: var(--nv-t-micro);
    cursor: pointer;
  }
  .nl__more:hover { text-decoration: underline; }
</style>
