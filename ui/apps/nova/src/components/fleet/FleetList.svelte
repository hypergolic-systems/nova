<script lang="ts">
  // The fleet as a list on a shared time axis. One component for both
  // places the fleet appears: the flight HUD's panel (a glance: no
  // groups, quiet vessels folded) and the tracking station (the whole
  // programme: grouped, searched, filtered). Same rows, same order, same
  // marks; only how much is around them differs.
  //
  //   Fleet                           1m  10m  1h   1d  10d 100d
  //   ⌄ Kerbin  14        ■ 1
  //     ■ KSS Meridian  Low Kerbin orbit   ■  ○ ◇■ ○      ○
  //         now  CO₂ scrubber B saturated
  //       Mule 3  Low Kerbin orbit              ◇
  //     › 9 quiet
  //   › Duna  5           ▲ 1   ■      ○              ◇
  //     ▲ Tumbleweed  Landed on Duna        ▲   ○
  //         8m 12s  Relay sets, no link for 6h
  //
  // Three levels of presence, the same in every group:
  //   urgent     (caution or warning) two lines, shown even while its
  //              group is closed: exceptions are named.
  //   scheduled  (advisories, plans) one line, shown while the group is
  //              open.
  //   quiet      (nothing coming) folded to a count. A group of nothing
  //              but quiet vessels is a single line until opened.
  // A closed group keeps its place on the timeline: its strip carries
  // every mark of every vessel in it.
  //
  // Clicking a row shows that vessel. It does not switch to it: looking
  // is free, flying is a decision (double-click, or the rack's button).

  import type { Snippet } from 'svelte';
  import { tick, untrack } from 'svelte';
  import type { FleetGroup, FleetRow } from '../../design/fleet';
  import { noticeDue } from '../../design/model';
  import Horizon from '../../ui/Horizon.svelte';
  import StatusMark from '../../ui/StatusMark.svelte';
  import { fmtEta } from '../../ui/format';

  interface Props {
    groups: FleetGroup[];
    ut: number;
    /** The vessel the rack is showing. */
    shownId?: string | null;
    /** The vessel being flown, if any. */
    activeId?: string;
    /** Left of the axis in the header row: the panel's title. */
    heading?: Snippet;
    /** Whether groups start open. The player's own choices override. */
    defaultOpen?: boolean;
    /** Group id → open, as the player left them. */
    openGroups?: Record<string, boolean>;
    /** Shown when there is nothing to list. */
    empty?: Snippet;
    onselect?: (id: string) => void;
    onfly?: (id: string) => void;
  }
  let {
    groups,
    ut,
    shownId = null,
    activeId = '',
    heading,
    defaultOpen = true,
    openGroups = $bindable({}),
    empty,
    onselect,
    onfly,
  }: Props = $props();

  let quietOpen = $state<Record<string, boolean>>({});
  let list = $state<HTMLElement | null>(null);

  /** Nothing in the group is coming up: it is one line until opened, and
   *  opening it lists its vessels directly. */
  const allQuiet = (g: FleetGroup): boolean => g.urgent.length === 0 && g.scheduled.length === 0;
  const isOpen = (g: FleetGroup): boolean =>
    g.title === '' || (openGroups[g.id] ?? (defaultOpen && !allQuiet(g)));

  // When the selection changes from outside (the map, the annunciator),
  // open whatever hides the row and bring it into view.
  $effect(() => {
    const id = shownId;
    if (!id) return;
    untrack(() => {
      for (const g of groups) {
        if (g.quiet.some((r) => r.vessel.id === id)) {
          if (!allQuiet(g)) quietOpen[g.id] = true;
          if (!isOpen(g)) openGroups[g.id] = true;
        } else if (g.scheduled.some((r) => r.vessel.id === id) && !isOpen(g)) {
          openGroups[g.id] = true;
        }
      }
      void tick().then(() => {
        list?.querySelector(`[data-vessel="${CSS.escape(id)}"]`)?.scrollIntoView({ block: 'nearest' });
      });
    });
  });
</script>

{#snippet row(r: FleetRow)}
  <button
    type="button"
    class="fl__row"
    class:fl__row--shown={r.vessel.id === shownId}
    data-vessel={r.vessel.id}
    onclick={() => onselect?.(r.vessel.id)}
    ondblclick={() => onfly?.(r.vessel.id)}
  >
    <span class="fl__mark">
      {#if r.lead}<StatusMark level={r.severity} />{/if}
    </span>
    <span class="fl__id">
      <span class="fl__name">{r.vessel.name}</span>
      {#if r.vessel.id === activeId}<span class="fl__flying">flying</span>{/if}
      <span class="fl__where">{r.vessel.situation}</span>
    </span>
    <span class="fl__strip">
      {#if r.notices.length > 0}<Horizon notices={r.notices} {ut} axis={false} />{/if}
    </span>
    {#if r.lead}
      <span class="fl__lead fl__lead--{r.severity}">
        <span class="fl__eta">{noticeDue(r.lead, ut) ? 'now' : fmtEta(r.lead.ut! - ut)}</span>
        <span class="fl__title">{r.lead.title}</span>
      </span>
    {/if}
  </button>
{/snippet}

{#snippet chevron(open: boolean)}
  <svg class="fl__chev" class:fl__chev--open={open} viewBox="0 0 8 8" aria-hidden="true">
    <path d="M2.5 1.5 L5.5 4 L2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" />
  </svg>
{/snippet}

<div class="fl">
  <div class="fl__head">
    <span class="fl__heading">{#if heading}{@render heading()}{/if}</span>
    <span class="fl__axis"><Horizon notices={[]} {ut} axisOnly /></span>
  </div>
  <div class="fl__list nv-scroll" bind:this={list}>
    {#each groups as g (g.id)}
      {@const open = isOpen(g)}
      {#if g.title !== ''}
        <button
          type="button"
          class="fl__group"
          class:fl__group--sub={g.depth > 0}
          aria-expanded={open}
          data-group={g.id}
          onclick={() => (openGroups[g.id] = !open)}
        >
          {@render chevron(open)}
          <span class="fl__gid">
            <span class="fl__gname">{g.title}</span>
            <span class="fl__gcount">{g.total}</span>
            {#if g.warning > 0}<span class="fl__gsev"><StatusMark level="warning" size={9} />{g.warning}</span>{/if}
            {#if g.caution > 0}<span class="fl__gsev"><StatusMark level="caution" size={9} />{g.caution}</span>{/if}
          </span>
          <span class="fl__strip">
            {#if !open && g.notices.length > 0}<Horizon notices={g.notices} {ut} axis={false} merge />{/if}
          </span>
        </button>
      {/if}
      {#each g.urgent as r (r.vessel.id)}
        {@render row(r)}
      {/each}
      {#if open}
        {#each g.scheduled as r (r.vessel.id)}
          {@render row(r)}
        {/each}
        {#if g.title !== '' && allQuiet(g)}
          {#each g.quiet as r (r.vessel.id)}
            {@render row(r)}
          {/each}
        {:else if g.quiet.length > 0}
          <button
            type="button"
            class="fl__quiet"
            class:fl__quiet--rule={g.title === ''}
            aria-expanded={!!quietOpen[g.id]}
            onclick={() => (quietOpen[g.id] = !quietOpen[g.id])}
          >
            {@render chevron(!!quietOpen[g.id])}
            {g.quiet.length} quiet{g.title === '' ? (g.quiet.length === 1 ? ' vessel' : ' vessels') : ''}
          </button>
          {#if quietOpen[g.id]}
            {#each g.quiet as r (r.vessel.id)}
              {@render row(r)}
            {/each}
          {/if}
        {/if}
      {/if}
    {:else}
      {#if empty}{@render empty()}{/if}
    {/each}
  </div>
</div>

<style>
  .fl {
    display: flex;
    flex-direction: column;
    min-height: 0;
    /* mark | identity | timeline. The owner sets --fl-strip. */
    --fl-cols: 12px minmax(0, 1fr) var(--fl-strip, 230px);
  }
  .fl__head {
    display: grid;
    grid-template-columns: var(--fl-cols);
    column-gap: 6px;
    align-items: end;
    /* The list reserves a scrollbar gutter; match it so the axis and the
       strips under it share one scale. */
    padding: 6px calc(var(--nv-s3) + 8px) 2px var(--nv-s3);
    border-bottom: 1px solid var(--nv-rule);
  }
  .fl__heading { grid-column: 1 / 3; min-width: 0; }
  .fl__list { display: flex; flex-direction: column; padding: 2px 0 4px; min-height: 0; }

  .fl__row, .fl__group {
    display: grid;
    grid-template-columns: var(--fl-cols);
    column-gap: 6px;
    align-items: center;
    flex: 0 0 auto;
    min-height: var(--nv-row);
    padding: 2px var(--nv-s3) 2px calc(var(--nv-s3) - 2px);
    border: 0;
    border-left: 2px solid transparent;
    background: none;
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .fl__row:hover, .fl__group:hover, .fl__quiet:hover { background: var(--nv-raise); }
  /* Cyan bar: this is the vessel the rack is showing. */
  .fl__row--shown { border-left-color: var(--nv-select); background: var(--nv-raise); }

  .fl__id { display: flex; align-items: baseline; gap: 6px; min-width: 0; white-space: nowrap; }
  .fl__name { font-weight: 700; flex: 0 1 auto; min-width: 3em; overflow: hidden; text-overflow: ellipsis; }
  .fl__flying { flex: 0 0 auto; color: var(--nv-on); font-size: var(--nv-t-micro); }
  .fl__where { flex: 1 100 auto; color: var(--nv-fg-2); overflow: hidden; text-overflow: ellipsis; }
  .fl__lead {
    grid-column: 2 / 4;
    display: flex;
    gap: 8px;
    min-width: 0;
    white-space: nowrap;
    padding-bottom: 2px;
  }
  .fl__eta { font-weight: 700; }
  .fl__lead--warning .fl__eta { color: var(--nv-warning); }
  .fl__lead--caution .fl__eta { color: var(--nv-caution); }
  .fl__title { overflow: hidden; text-overflow: ellipsis; }

  /* A group heading: a place, not a vessel. Ruled above, labels dim. */
  .fl__group { border-top: 1px solid var(--nv-rule); }
  .fl__list > .fl__group:first-child { border-top: 0; }
  .fl__group--sub { border-top-color: transparent; }
  .fl__group--sub .fl__gid { padding-left: 10px; }
  .fl__gid { display: flex; align-items: baseline; gap: 8px; min-width: 0; white-space: nowrap; }
  .fl__gname { color: var(--nv-fg-2); font-weight: 700; }
  .fl__gcount { color: var(--nv-fg-3); }
  .fl__gsev { display: inline-flex; align-items: center; gap: 3px; font-weight: 700; }

  .fl__quiet {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 0 0 auto;
    min-height: var(--nv-row);
    padding: 0 var(--nv-s3) 0 calc(var(--nv-s3) + 18px);
    border: 0;
    background: none;
    color: var(--nv-fg-3);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .fl__quiet--rule {
    margin-top: 2px;
    padding-left: var(--nv-s3);
    border-top: 1px solid var(--nv-rule);
    color: var(--nv-fg-2);
  }
  .fl__chev { width: 8px; height: 8px; color: var(--nv-fg-3); transition: transform var(--nv-fast) var(--nv-ease); }
  .fl__chev--open { transform: rotate(90deg); }
</style>
