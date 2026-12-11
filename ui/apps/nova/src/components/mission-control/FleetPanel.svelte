<script lang="ts">
  // The tracking station's fleet panel: where everything is.
  //
  //   [⌕ Search name, kind, body, mission    ]  Needs action 3 | Scheduled 21 | All 44
  //   Group by  Body | Mission | Urgency                              [Debris 6]
  //   Fleet 44  ▲1 ■3                              1m  10m  1h   1d  10d  100d
  //   ⌄ Kerbin  12  ■ 1
  //     ...
  //
  // It is the flight HUD's fleet panel with the folds undone: the same
  // FleetList over the same rows, plus the three things a programme of
  // two hundred vessels needs and a flight does not: search, a scope,
  // and groups.

  import { fleetRows, hud, selectVessel, sendFleet } from '../../design/hud.svelte';
  import { DEFAULT_QUERY, fleetCounts, filterRows, groupRows, type FleetQuery, type GroupBy, type Scope } from '../../design/fleet';
  import FleetList from '../fleet/FleetList.svelte';
  import Button from '../../ui/Button.svelte';
  import Segmented from '../../ui/Segmented.svelte';
  import StatusMark from '../../ui/StatusMark.svelte';
  import TextField from '../../ui/TextField.svelte';

  const STORAGE_KEY = 'nova.tracking.fleet';

  let query = $state<FleetQuery>({ ...DEFAULT_QUERY });
  let openGroups = $state<Record<string, boolean>>({});
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const saved = JSON.parse(raw);
      // The search is not remembered: a list silently filtered by
      // something typed last week looks like missing vessels.
      Object.assign(query, { scope: saved.scope, groupBy: saved.groupBy, debris: saved.debris });
      openGroups = saved.openGroups ?? {};
    }
  } catch {
    /* unreadable: keep defaults */
  }
  $effect(() => {
    try {
      localStorage.setItem(
        STORAGE_KEY,
        JSON.stringify({ scope: query.scope, groupBy: query.groupBy, debris: query.debris, openGroups }),
      );
    } catch {
      /* storage unavailable */
    }
  });

  const bodies = $derived(hud.world?.bodies ?? []);
  const rows = $derived(fleetRows());
  const fleet = $derived(fleetCounts(rows));
  const filtered = $derived(filterRows(rows, query, bodies));
  // Without a body catalogue there is nothing to group by place with.
  const groupBy = $derived<GroupBy>(query.groupBy === 'body' && bodies.length === 0 ? 'none' : query.groupBy);
  const groups = $derived(groupRows(filtered.rows, groupBy, bodies));
  // A programme that fits on the screen is shown open. Past that, groups
  // start closed: a dozen lines, each with its strip, and urgent vessels
  // still named under them.
  const defaultOpen = $derived(filtered.rows.length <= 48 || query.search !== '' || query.scope === 'attention');

  const scopes = $derived<{ id: Scope; label: string; count: number }[]>([
    { id: 'attention', label: 'Needs action', count: filtered.counts.attention },
    { id: 'scheduled', label: 'Scheduled', count: filtered.counts.scheduled },
    { id: 'all', label: 'All', count: filtered.counts.all },
  ]);
  const groupings: { id: GroupBy; label: string; title: string }[] = [
    { id: 'body', label: 'Body', title: 'By the body each vessel is at' },
    { id: 'mission', label: 'Mission', title: 'By the mission each vessel belongs to' },
    { id: 'none', label: 'Urgency', title: 'One list, most urgent first' },
  ];

  let search = $state<HTMLInputElement | null>(null);
  let panel = $state<HTMLElement | null>(null);

  // "/" finds; arrows walk the rows as they are on screen; Escape lets go.
  function onkeydown(e: KeyboardEvent): void {
    if (e.target instanceof HTMLInputElement || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === '/') {
      e.preventDefault();
      search?.focus();
    } else if (e.key === 'Escape') {
      selectVessel(null);
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const ids = [...(panel?.querySelectorAll<HTMLElement>('[data-vessel]') ?? [])].map((el) => el.dataset.vessel!);
      if (ids.length === 0) return;
      e.preventDefault();
      const at = hud.selectedId ? ids.indexOf(hud.selectedId) : -1;
      const next = e.key === 'ArrowDown' ? Math.min(ids.length - 1, at + 1) : Math.max(0, at - 1);
      selectVessel(ids[next]);
    }
  }
</script>

<svelte:window {onkeydown} />

<aside class="fp nv nv-panel" class:fp--first={fleet.total === 0} aria-label="Fleet" bind:this={panel}>
  {#if fleet.total === 0}
    <div class="fp__first">
      <h2 class="fp__first-title">No vessels yet</h2>
      <p>
        Every vessel the programme launches is listed here from the moment it leaves the pad,
        with what happens to it next and when.
      </p>
      <p>The first one starts in the Vehicle Assembly Building.</p>
      <div>
        <Button
          primary
          label="Open the Vehicle Assembly Building"
          title={hud.unavailable.requestScene}
          disabled={!!hud.unavailable.requestScene}
          pending={!!hud.pending['requestScene:']}
          onclick={() => sendFleet({ op: 'requestScene', scene: 'editor' }).catch(() => {})}
        />
      </div>
    </div>
  {:else}
    <div class="fp__tools">
      <div class="fp__line">
        <span class="fp__search">
          <TextField bind:value={query.search} bind:el={search} label="Search vessels" placeholder="Search name, kind, body, mission" clearable>
            {#snippet lead()}
              <svg viewBox="0 0 12 12" width="11" height="11" aria-hidden="true">
                <circle cx="5" cy="5" r="3.6" fill="none" stroke="currentColor" stroke-width="1.3" />
                <path d="M7.8 7.8 L11 11" stroke="currentColor" stroke-width="1.3" />
              </svg>
            {/snippet}
          </TextField>
        </span>
        <Segmented options={scopes} bind:value={query.scope} label="Which vessels" />
      </div>
      <div class="fp__line">
        <span class="fp__label">Group by</span>
        <Segmented options={groupings} bind:value={query.groupBy} label="Group by" />
        <span class="fp__grow"></span>
        {#if filtered.debris > 0}
          <Button
            engaged={query.debris}
            title={query.debris ? 'Debris is listed. Click to leave it out.' : 'Debris is left out. Click to list it.'}
            onclick={() => (query.debris = !query.debris)}
          >
            {query.debris ? 'Hide' : 'Show'} debris <span class="fp__n">{filtered.debris}</span>
          </Button>
        {/if}
      </div>
    </div>
    <FleetList
      {groups}
      ut={hud.ut}
      shownId={hud.selectedId}
      {defaultOpen}
      bind:openGroups
      onselect={selectVessel}
      onfly={(id) => sendFleet({ op: 'fly', vessel: id }).catch(() => {})}
    >
      {#snippet heading()}
        <span class="fp__heading">
          <span class="fp__title">Fleet</span>
          <span class="fp__total">{fleet.total}</span>
          {#if fleet.warning > 0}<span class="fp__sev"><StatusMark level="warning" size={9} />{fleet.warning}</span>{/if}
          {#if fleet.caution > 0}<span class="fp__sev"><StatusMark level="caution" size={9} />{fleet.caution}</span>{/if}
        </span>
      {/snippet}
      {#snippet empty()}
        <div class="fp__none">
          {#if query.search !== ''}
            <span>No vessel matches “{query.search}”.</span>
            <Button label="Clear search" onclick={() => (query.search = '')} />
          {:else if query.scope === 'attention'}
            <span>Nothing needs action.</span>
          {:else}
            <span>Nothing is scheduled.</span>
          {/if}
        </div>
      {/snippet}
    </FleetList>
  {/if}
</aside>

<style>
  .fp {
    position: fixed;
    top: 44px;
    left: 8px;
    z-index: 55;
    width: 592px;
    max-height: calc(100vh / var(--nv-scale, 1) - 52px);
    display: flex;
    flex-direction: column;
    --fl-strip: 252px;
  }
  .fp--first { width: auto; }
  .fp__tools { display: flex; flex-direction: column; gap: 4px; padding: 8px var(--nv-s3) 2px; }
  .fp__line { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .fp__search { flex: 1 1 auto; min-width: 0; }
  .fp__label { color: var(--nv-fg-2); }
  .fp__grow { flex: 1 1 auto; }
  .fp__n { margin-left: 3px; color: var(--nv-fg); }

  .fp__heading { display: flex; align-items: baseline; gap: 8px; }
  .fp__title { font-size: var(--nv-t-title); font-weight: 700; }
  .fp__total { font-weight: 700; }
  .fp__sev { display: inline-flex; align-items: center; gap: 3px; font-weight: 700; }

  .fp__none { display: flex; align-items: center; gap: 10px; padding: 8px var(--nv-s3); color: var(--nv-fg-2); }

  .fp__first { display: flex; flex-direction: column; gap: 8px; padding: 14px var(--nv-s4) 16px; max-width: 46ch; }
  .fp__first-title { margin: 0; font-size: var(--nv-t-name); line-height: 20px; font-weight: 700; }
  .fp__first p { margin: 0; color: var(--nv-fg-2); line-height: 1.4; }
  .fp__first div { margin-top: 4px; }
  .fp__first :global(.b) { height: 22px; padding: 0 10px; font-size: var(--nv-t-body); line-height: 20px; }
</style>
