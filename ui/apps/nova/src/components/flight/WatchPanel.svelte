<script lang="ts">
  // The fleet panel: every vessel, the most urgent first, each with what
  // happens to it next on a shared time axis.
  //
  //   Fleet                    now 1m  10m  1h   1d  10d 100d
  //   ▲ Dres Surveyor 2  Probe, Dres orbit   ▲
  //       4m 12s  Battery empty
  //   ■ Tumbleweed       Rover, Duna            ■     ○
  //       22m 00s  Relay sets, no link for 6h
  //   ...
  //   7 quiet vessels
  //
  // This is the answer to "what needs me next?" across a programme. A
  // vessel with a caution or warning gets a second line saying what and
  // when. A vessel with only advisories or plans gets one line and its
  // marks. A vessel with nothing coming is folded into a count at the
  // bottom, so a fleet of forty relays and depots costs one row.
  //
  // Clicking a row shows that vessel in the rack. It does not switch to
  // it: looking is free, flying is a decision.

  import { hud, noticesFor, selectVessel } from '../../design/hud.svelte';
  import { SEVERITY_RANK, noticeDue, noticeSeverity, type Notice, type Severity, type VesselSummary } from '../../design/model';
  import Horizon from '../../ui/Horizon.svelte';
  import StatusMark from '../../ui/StatusMark.svelte';
  import { fmtEta } from '../../ui/format';

  interface Row {
    vessel: VesselSummary;
    notices: Notice[];
    severity: Severity;
    /** The notice the second line reports, when there is one to act on. */
    lead: Notice | undefined;
    nextUt: number;
  }

  const rows = $derived.by<Row[]>(() => {
    const w = hud.world;
    if (!w) return [];
    const out: Row[] = [];
    for (const vessel of Object.values(w.vessels)) {
      const notices = noticesFor(vessel.id);
      const first = notices[0];
      const severity = first ? noticeSeverity(first, hud.ut) : 'nominal';
      out.push({
        vessel,
        notices,
        severity,
        lead: SEVERITY_RANK[severity] >= SEVERITY_RANK.caution ? first : undefined,
        nextUt: notices.reduce((a, n) => Math.min(a, n.ut ?? hud.ut), Infinity),
      });
    }
    return out.sort(
      (a, b) =>
        SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity] ||
        a.nextUt - b.nextUt ||
        a.vessel.name.localeCompare(b.vessel.name),
    );
  });
  const busy = $derived(rows.filter((r) => r.notices.length > 0));
  const quiet = $derived(rows.filter((r) => r.notices.length === 0));
  let quietOpen = $state(false);

  const shownId = $derived(hud.selectedId ?? hud.world?.activeId);
</script>

{#snippet row(r: Row)}
  <button
    type="button"
    class="wp__row"
    class:wp__row--shown={r.vessel.id === shownId}
    onclick={() => selectVessel(r.vessel.id)}
  >
    <span class="wp__mark">
      {#if r.lead}<StatusMark level={r.severity} />{/if}
    </span>
    <span class="wp__id">
      <span class="wp__name">{r.vessel.name}</span>
      {#if r.vessel.id === hud.world?.activeId}<span class="wp__flying">flying</span>{/if}
      <span class="wp__where">{r.vessel.situation}</span>
    </span>
    <span class="wp__strip">
      {#if r.notices.length > 0}<Horizon notices={r.notices} ut={hud.ut} axis={false} />{/if}
    </span>
    {#if r.lead}
      <span class="wp__lead wp__lead--{r.severity}">
        <span class="wp__eta">{noticeDue(r.lead, hud.ut) ? 'now' : fmtEta(r.lead.ut! - hud.ut)}</span>
        <span class="wp__title">{r.lead.title}</span>
      </span>
    {/if}
  </button>
{/snippet}

{#if hud.world && hud.watchOpen}
  <aside class="wp nv nv-panel" aria-label="Fleet">
    <div class="wp__head">
      <span class="wp__heading">Fleet</span>
      <span class="wp__axis"><Horizon notices={[]} ut={hud.ut} axisOnly /></span>
    </div>
    <div class="wp__list nv-scroll">
      {#each busy as r (r.vessel.id)}
        {@render row(r)}
      {/each}
      {#if quiet.length > 0}
        <button type="button" class="wp__quiet" aria-expanded={quietOpen} onclick={() => (quietOpen = !quietOpen)}>
          <svg class="wp__chev" class:wp__chev--open={quietOpen} viewBox="0 0 8 8" aria-hidden="true">
            <path d="M2.5 1.5 L5.5 4 L2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" />
          </svg>
          {quiet.length} quiet {quiet.length === 1 ? 'vessel' : 'vessels'}
        </button>
        {#if quietOpen}
          {#each quiet as r (r.vessel.id)}
            {@render row(r)}
          {/each}
        {/if}
      {/if}
    </div>
  </aside>
{/if}

<style>
  .wp {
    position: fixed;
    top: 44px;
    left: 8px;
    z-index: 55;
    width: 520px;
    /* Stops above the navball and staging cluster in the bottom-left,
       which is about 390 real pixels tall and does not scale. */
    max-height: calc((100vh - 400px) / var(--nv-scale, 1) - 44px);
    display: flex;
    flex-direction: column;
    --wp-cols: 12px minmax(0, 1fr) 230px;
  }
  .wp__head {
    display: grid;
    grid-template-columns: var(--wp-cols);
    column-gap: 6px;
    align-items: end;
    padding: 6px var(--nv-s3) 2px;
    border-bottom: 1px solid var(--nv-rule);
  }
  .wp__heading { grid-column: 1 / 3; font-size: var(--nv-t-title); font-weight: 700; }
  .wp__list { display: flex; flex-direction: column; padding: 2px 0 4px; }

  .wp__row {
    display: grid;
    grid-template-columns: var(--wp-cols);
    column-gap: 6px;
    align-items: center;
    padding: 2px var(--nv-s3);
    min-height: var(--nv-row);
    border: 0;
    border-left: 2px solid transparent;
    padding-left: calc(var(--nv-s3) - 2px);
    background: none;
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .wp__row:hover { background: var(--nv-raise); }
  /* Cyan bar: this is the vessel the rack is showing. */
  .wp__row--shown { border-left-color: var(--nv-select); background: var(--nv-raise); }

  .wp__id { display: flex; align-items: baseline; gap: 6px; min-width: 0; white-space: nowrap; }
  .wp__name { font-weight: 700; flex: 0 0 auto; }
  .wp__flying { flex: 0 0 auto; color: var(--nv-on); font-size: var(--nv-t-micro); }
  .wp__where { color: var(--nv-fg-2); overflow: hidden; text-overflow: ellipsis; }
  .wp__lead {
    grid-column: 2 / 4;
    display: flex;
    gap: 8px;
    min-width: 0;
    white-space: nowrap;
    padding-bottom: 2px;
  }
  .wp__eta { font-weight: 700; }
  .wp__lead--warning .wp__eta { color: var(--nv-warning); }
  .wp__lead--caution .wp__eta { color: var(--nv-caution); }
  .wp__title { overflow: hidden; text-overflow: ellipsis; }

  .wp__quiet {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: var(--nv-row);
    margin-top: 2px;
    padding: 0 var(--nv-s3);
    border: 0;
    border-top: 1px solid var(--nv-rule);
    background: none;
    color: var(--nv-fg-2);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .wp__quiet:hover { background: var(--nv-raise); }
  .wp__chev { width: 8px; height: 8px; color: var(--nv-fg-3); transition: transform var(--nv-fast) var(--nv-ease); }
  .wp__chev--open { transform: rotate(90deg); }
</style>
