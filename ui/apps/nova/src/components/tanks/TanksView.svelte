<script lang="ts">
  // Tanks panel — what the vessel is physically carrying in TankVolume
  // hardware. Scoped to tanks only; Battery EC, FuelCell I/O
  // buffers, and other part-level Buffers live on the panels that own
  // them (PWR / THM). Two modes share the same visual rhythm:
  //
  //   BY PART (default): each tank-bearing part is a collapsible node
  //     with a leading tank icon. Rows beneath aggregate the part's
  //     tanks per resource: code-tile · stored/cap·unit · rate.
  //
  //   BY RESOURCE: each resource is a collapsible node with a leading
  //     code tile and a full-width aggregate gauge. The aggregate rate
  //     sits on the gauge line so the title row stays calm. Per-part
  //     rows beneath show tank icon · part name · gauge · stored/cap.
  //
  // Per-resource tinting: each resource has a curated hue (LF amber,
  // OX cyan, LH2 ice-blue, N2H4 magenta, etc.) applied to the code
  // tile and the gauge's OK colour via CSS custom properties. Severity
  // (low fill) flips to warn/alert across all resources — identity hues
  // never override safety tints.
  //
  // Presentation only. The rows arrive as a TankPartModel[] (see
  // tanks-model.ts) from one of two adapters: TanksViewLegacy (topics
  // published by the KSP mod) or TanksViewServer (nova-server).

  import type { TankPartModel, TankResourceRow } from './tanks-model';
  import { useStageOps } from '@dragonglass/telemetry/svelte';
  import { onDestroy } from 'svelte';
  import SegmentGauge from '../SegmentGauge.svelte';
  import ComponentIcon from '../ComponentIcon.svelte';
  import Chip from '../common/Chip.svelte';
  import { resourceMeta, resourceSortKey } from '../resource/resource-codes';
  import { siPrefix, fmtMag } from '../../util/units';

  // Tier index → short label; matches the codes used in TankRowEditor
  // and the THM/PWR views.
  const TIER_LABELS = ['MLI', 'HVY', 'BAC', 'ZBO'] as const;
  function tierLabel(tier: number): string {
    return TIER_LABELS[tier] ?? '?';
  }
  function tankStageLabel(stage: number, maxStage: number): string {
    if (stage === 0) return 'OFF';
    if (maxStage === 1) return 'ON';
    return 'S' + stage;
  }

  const RATE_EPSILON = 0.005;
  const isZero = (v: number): boolean => Math.abs(v) < RATE_EPSILON;

  interface Props {
    /** Tank-bearing parts, in display order. Data source is the caller's concern. */
    parts: TankPartModel[];
    /** The numbers are from a lost connection and are not advancing. */
    stale?: boolean;
    /** Bound out: true when the vessel has at least one tank. */
    hasContent?: boolean;
    /** The server's answer to the last command it did not carry out. */
    refusal?: { message: string; dismiss: () => void };
  }
  let { parts, stale = false, hasContent = $bindable(true), refusal }: Props = $props();

  let byResource = $state(false);

  // Collapse state. A key absent from the record reads as "expanded"
  // — that way new parts/resources arrive expanded by default without
  // needing to seed entries on each frame.
  let partCollapsed = $state<Record<string, boolean>>({});
  let resCollapsed = $state<Record<string, boolean>>({});
  const isPartExpanded = (id: string): boolean => !partCollapsed[id];
  const isResExpanded = (id: string): boolean => !resCollapsed[id];
  const togglePart = (id: string): void => {
    partCollapsed[id] = !partCollapsed[id];
  };
  const toggleRes = (id: string): void => {
    resCollapsed[id] = !resCollapsed[id];
  };

  function sortedRows(p: TankPartModel): TankResourceRow[] {
    return [...p.resources].sort((a, b) => {
      const [ka, na] = resourceSortKey(a.resourceId);
      const [kb, nb] = resourceSortKey(b.resourceId);
      return ka !== kb ? ka - kb : na.localeCompare(nb);
    });
  }

  interface ResourceGroupEntry {
    part: TankPartModel;
    row: TankResourceRow;
  }
  interface ResourceGroup {
    resourceId: string;
    entries: ResourceGroupEntry[];
    totalAmount: number;
    totalCapacity: number;
    totalRate: number;
    boiloffLitresPerDay: number;
    boiloffCapacity: number;
  }
  const resourceGroups = $derived.by<ResourceGroup[]>(() => {
    const groups = new Map<string, ResourceGroup>();
    for (const p of parts) {
      for (const row of p.resources) {
        let g = groups.get(row.resourceId);
        if (!g) {
          g = {
            resourceId: row.resourceId,
            entries: [],
            totalAmount: 0,
            totalCapacity: 0,
            totalRate: 0,
            boiloffLitresPerDay: 0,
            boiloffCapacity: 0,
          };
          groups.set(row.resourceId, g);
        }
        g.entries.push({ part: p, row });
        g.totalAmount += row.contents;
        g.totalCapacity += row.capacity;
        g.totalRate += row.rate;
        g.boiloffLitresPerDay += row.boiloffLitresPerDay;
        g.boiloffCapacity += row.boiloffCapacity;
      }
    }
    return Array.from(groups.values()).sort((a, b) => {
      const [ka, na] = resourceSortKey(a.resourceId);
      const [kb, nb] = resourceSortKey(b.resourceId);
      return ka !== kb ? ka - kb : na.localeCompare(nb);
    });
  });

  $effect(() => {
    hasContent = parts.length > 0;
  });

  // Stored / capacity pair, in the resource's SI-prefixed base unit.
  // Both values share the prefix selected from the larger absolute
  // value so the divisor and dividend stay commensurable
  // ("0.05/1.50 kJ" rather than "50 J/1.50 kJ").
  function fmtAmountPair(stored: number, capacity: number, baseUnit: string):
      { sMag: string; cMag: string; unit: string } {
    const p = siPrefix(Math.max(Math.abs(stored), Math.abs(capacity)));
    return {
      sMag: fmtMag(stored / p.div),
      cMag: fmtMag(capacity / p.div),
      unit: p.letter + baseUnit,
    };
  }

  // Sign-free flow-rate readout — direction is encoded by the row's
  // accent (filling) / warn (draining) tint, so the magnitude alone
  // tells the user how fast.
  function fmtRate(value: number, baseUnit: string): { mag: string; unit: string } {
    const p = siPrefix(value);
    return { mag: fmtMag(Math.abs(value) / p.div), unit: p.letter + baseUnit };
  }

  // Boiloff formatting: L/d (absolute drain) and %/d (drain as a
  // fraction of the capacity it comes from). The two are independent
  // observables: a small tank with bad insulation can have a high %/d
  // but low absolute L/d, and the user wants both. The L/d magnitude
  // uses the same SI-prefix ladder as everything else; the %/d is
  // rounded to three decimals so 3 %/d, 0.300 %/d, and 0.030 %/d sit
  // on the same visual column.
  function fmtBoiloff(litresPerDay: number, capacity: number, baseUnit: string):
      { mag: string; unit: string; pct: string } {
    const p = siPrefix(litresPerDay);
    const fractionPerDay = capacity > 0 ? litresPerDay / capacity : 0;
    return {
      mag: fmtMag(litresPerDay / p.div),
      unit: p.letter + baseUnit + '/d',
      pct: (fractionPerDay * 100).toFixed(3) + ' %/d',
    };
  }

  const fillFraction = (amount: number, capacity: number): number =>
    capacity > 0 ? amount / capacity : 0;

  // Severity-aware fill color. Below 10% we tint the underline alert
  // red, below 30% warn amber — matches the SegmentGauge palette so a
  // resource that's running low reads the same way regardless of which
  // visualisation we're using. Otherwise the per-resource hue carries.
  function fillColor(fraction: number, baseColor: string): string {
    if (fraction < 0.10) return 'var(--alert)';
    if (fraction < 0.30) return 'var(--warn)';
    return baseColor;
  }

  // Hover highlight forwards to the same StageTopic channel Power uses.
  // This one goes to KSP through Dragonglass whatever the data source:
  // highlighting a part in the scene is the game's job.
  const stageOps = useStageOps();
  const highlightOn = (ids: readonly string[]): void =>
    stageOps.setHighlightParts(ids);
  const highlightOff = (): void => stageOps.setHighlightParts([]);
  onDestroy(() => stageOps.setHighlightParts([]));
</script>

{#snippet chev(open: boolean)}
  <svg class="tnk__chev" class:tnk__chev--open={open}
       viewBox="0 0 8 8" aria-hidden="true">
    <path d="M2.2 1.4 L5.8 4 L2.2 6.6" fill="none" stroke="currentColor"
          stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" />
  </svg>
{/snippet}

<!-- Cooling-system sub-line. Renders only when the tank's tier is
     above the MLI baseline (i.e. there's real cooling hardware
     installed worth telling the player about). For BAC/ZBO it
     additionally exposes the stage cycle button so the player can
     toggle from this view without flipping to PWR or THM. -->
{#snippet coolingSubLine(row: TankResourceRow, nested: boolean)}
  {@const cooling = row.cooling}
  {#if cooling}
    <li class="tnk__sub" class:tnk__sub--nested={nested}
        aria-label="cryocooler stage">
      <span class="tnk__sub-label">cooling</span>
      <span class="tnk__sub-sep">·</span>
      <span class="tnk__cool-tier">{tierLabel(cooling.tier)}</span>
      {#if cooling.maxStage > 0}
        <Chip
          kind="stepper"
          intent={cooling.stage > 0 ? 'ok' : 'idle'}
          size="sm"
          label={tankStageLabel(cooling.stage, cooling.maxStage)}
          pending={cooling.pending}
          minWidth="38px"
          aria-label="Cycle cryocooler stage"
          title={cooling.maxStage === 1
            ? 'Toggle cryocooler (OFF / ON)'
            : 'Cycle cryocooler (OFF / S1 / S2)'}
          onclick={(e) => { e.stopPropagation(); cooling.cycle(); }}
        />
      {/if}
    </li>
  {/if}
{/snippet}

{#snippet codeTile(name: string, lead: boolean = false)}
  {@const m = resourceMeta(name)}
  <span
    class="tnk__code"
    class:tnk__code--lead={lead}
    style:--tnk-tile-color={m.color}
    style:--tnk-tile-tint={m.tint}
  >{m.code}</span>
{/snippet}

{#snippet amountReadout(amount: number, capacity: number, baseUnit: string)}
  {@const ap = fmtAmountPair(amount, capacity, baseUnit)}
  <span class="tnk__amount">
    <span class="tnk__amount-val">{ap.sMag}</span><span
      class="tnk__amount-cap">/{ap.cMag}</span><span
      class="tnk__amount-unit">{ap.unit}</span>
  </span>
{/snippet}

<section class="tnk" class:tnk--stale={stale}>
  <!-- Mode toggle. A single click target — the LED indicator and the
       label both flip together. -->
  <button
    type="button"
    class="tnk__opt"
    class:tnk__opt--on={byResource}
    aria-pressed={byResource}
    onclick={() => (byResource = !byResource)}
  >
    <span class="tnk__opt-led"></span>
    <span class="tnk__opt-label">BY RESOURCE</span>
  </button>

  {#if !byResource}
    <!-- ===== BY PART ============================================== -->
      {#each parts as p (p.id)}
        {@const open = isPartExpanded(p.id)}
        {@const aggs = sortedRows(p)}
        <div class="tnk__node">
          <button
            type="button"
            class="tnk__node-head"
            aria-expanded={open}
            onclick={() => togglePart(p.id)}
            onmouseenter={() => highlightOn([p.id])}
            onmouseleave={highlightOff}
          >
            {@render chev(open)}
            <span class="tnk__node-icon">
              <ComponentIcon kind="tank" />
            </span>
            <span class="tnk__node-title">{p.title}</span>
            <span class="tnk__node-summary">
              {#each aggs as a, i (a.resourceId)}
                {#if i > 0}<span class="tnk__node-summary-sep">·</span>{/if}
                <span
                  class="tnk__node-summary-code"
                  style:color={resourceMeta(a.resourceId).color}
                >{resourceMeta(a.resourceId).code}</span>
              {/each}
            </span>
          </button>
          {#if open}
            <ul class="tnk__rows">
              {#each aggs as a (a.resourceId)}
                {@const m = resourceMeta(a.resourceId)}
                {@const frac = fillFraction(a.contents, a.capacity)}
                {@const ap = fmtAmountPair(a.contents, a.capacity, m.unit)}
                {@const rp = fmtRate(a.rate, m.rateUnit)}
                <li class="tnk__row"
                    style:--tnk-fill={frac}
                    style:--tnk-fill-color={fillColor(frac, 'var(--gauge)')}>
                  {@render codeTile(a.resourceId)}
                  <span class="tnk__row-spacer"></span>
                  <!-- Self-contained readout: each BY-PART row is its
                       own resource, so units stay attached to amount
                       and rate. -->
                  <span class="tnk__row-readout">
                    <span class="tnk__row-readout-val">{ap.sMag}</span><span
                      class="tnk__row-readout-cap">/{ap.cMag}</span><span
                      class="tnk__row-readout-unit">{ap.unit}</span>
                    <!-- A rate is shown only when something flows (issue #153). -->
                    {#if !isZero(a.rate)}
                      <span class="tnk__row-readout-sep">·</span><span class="tnk__row-readout-rate"
                            class:tnk__row-readout-rate--neg={a.rate < -RATE_EPSILON}>{rp.mag}<em
                        class="tnk__row-readout-rate-unit">{rp.unit}</em></span>
                    {/if}
                  </span>
                </li>
                {@render coolingSubLine(a, false)}
                {#if a.boiloffLitresPerDay > 0}
                  {@const bp = fmtBoiloff(a.boiloffLitresPerDay, a.boiloffCapacity, m.unit)}
                  <li class="tnk__sub" aria-label="boil-off rate">
                    <span class="tnk__sub-label">boil-off</span>
                    <span class="tnk__sub-sep">·</span>
                    <span class="tnk__sub-val">{bp.mag}<em class="tnk__sub-unit">{bp.unit}</em></span>
                    <span class="tnk__sub-sep">·</span>
                    <span class="tnk__sub-pct">{bp.pct}</span>
                  </li>
                {/if}
              {/each}
            </ul>
          {/if}
        </div>
      {/each}
  {:else}
    <!-- ===== BY RESOURCE ========================================== -->
      {#each resourceGroups as g (g.resourceId)}
        {@const open = isResExpanded(g.resourceId)}
        {@const m = resourceMeta(g.resourceId)}
        {@const frac = fillFraction(g.totalAmount, g.totalCapacity)}
        {@const groupIds = g.entries.map((e) => e.part.id)}
        {@const grp = fmtRate(g.totalRate, m.rateUnit)}
        <div class="tnk__node">
          <button
            type="button"
            class="tnk__node-head tnk__node-head--res"
            aria-expanded={open}
            onclick={() => toggleRes(g.resourceId)}
            onmouseenter={() => highlightOn(groupIds)}
            onmouseleave={highlightOff}
          >
            {@render chev(open)}
            {@render codeTile(g.resourceId, true)}
            <span class="tnk__node-title">{g.resourceId}</span>
            {@render amountReadout(g.totalAmount, g.totalCapacity, m.unit)}
          </button>
          <!-- Aggregate gauge gets its own line with the rate readout
               beside it. Keeps the head row's title from competing
               with the rate; pairs the gauge (which IS the live-flow
               visualisation) directly with the rate it shows. -->
          <div class="tnk__node-gauge-line">
            <div
              class="tnk__node-gauge"
            >
              <SegmentGauge fraction={frac} />
            </div>
            <span class="tnk__rate"
                  class:tnk__rate--neg={g.totalRate < -RATE_EPSILON}
                  class:tnk__rate--zero={isZero(g.totalRate)}>
              {grp.mag}<em>{grp.unit}</em>
            </span>
          </div>
          {#if g.boiloffLitresPerDay > 0}
            {@const gbp = fmtBoiloff(g.boiloffLitresPerDay, g.boiloffCapacity, m.unit)}
            <div class="tnk__sub tnk__sub--group" aria-label="boil-off rate">
              <span class="tnk__sub-label">boil-off</span>
              <span class="tnk__sub-sep">·</span>
              <span class="tnk__sub-val">{gbp.mag}<em class="tnk__sub-unit">{gbp.unit}</em></span>
              <span class="tnk__sub-sep">·</span>
              <span class="tnk__sub-pct">{gbp.pct}</span>
            </div>
          {/if}
          {#if open}
            <ul class="tnk__rows tnk__rows--nested">
              {#each g.entries as e (e.part.id)}
                {@const efrac = fillFraction(e.row.contents, e.row.capacity)}
                {@const eap = fmtAmountPair(e.row.contents, e.row.capacity, m.unit)}
                {@const erp = fmtRate(e.row.rate, m.rateUnit)}
                <li class="tnk__row tnk__row--nested"
                    style:--tnk-fill={efrac}
                    style:--tnk-fill-color={fillColor(efrac, 'var(--gauge)')}
                    onmouseenter={() => highlightOn([e.part.id])}
                    onmouseleave={highlightOff}>
                  <span class="tnk__row-icon">
                    <ComponentIcon kind="tank" />
                  </span>
                  <span class="tnk__row-name">{e.part.title}</span>
                  <!-- Unit is implicit from the parent resource header
                       (already shows "LIQUID HYDROGEN 250/250 L · 0.00 L/s")
                       so per-part rows omit it. -->
                  <span class="tnk__row-readout">
                    <span class="tnk__row-readout-val">{eap.sMag}</span><span
                      class="tnk__row-readout-cap">/{eap.cMag}</span>
                    {#if !isZero(e.row.rate)}
                      <span class="tnk__row-readout-sep">·</span><span class="tnk__row-readout-rate"
                            class:tnk__row-readout-rate--neg={e.row.rate < -RATE_EPSILON}>{erp.mag}</span>
                    {/if}
                  </span>
                </li>
                {@render coolingSubLine(e.row, true)}
                {#if e.row.boiloffLitresPerDay > 0}
                  {@const ebp = fmtBoiloff(e.row.boiloffLitresPerDay, e.row.boiloffCapacity, m.unit)}
                  <li class="tnk__sub tnk__sub--nested" aria-label="boil-off rate">
                    <span class="tnk__sub-label">boil-off</span>
                    <span class="tnk__sub-sep">·</span>
                    <span class="tnk__sub-val">{ebp.mag}<em class="tnk__sub-unit">{ebp.unit}</em></span>
                    <span class="tnk__sub-sep">·</span>
                    <span class="tnk__sub-pct">{ebp.pct}</span>
                  </li>
                {/if}
              {/each}
            </ul>
          {/if}
        </div>
      {/each}
  {/if}
  {#if refusal}
    <div class="tnk__refusal" role="alert">
      <span class="tnk__refusal-text">{refusal.message}</span>
      <Chip kind="action" intent="idle" label="DISMISS" aria-label="Dismiss" title="Dismiss" onclick={() => refusal.dismiss()} />
    </div>
  {/if}
</section>

<style>
  /* Numbers held over from a lost connection. */
  .tnk--stale { opacity: 0.55; }
  /* A refused command, as the Power section draws one. */
  .tnk__refusal {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
    padding: 4px 6px;
    border: 1px solid var(--warn);
    color: var(--warn);
    font-size: 10px;
  }
  .tnk__refusal-text {
    flex: 1 1 auto;
  }

  .tnk {
    display: flex;
    flex-direction: column;
    gap: 0;
    padding-left: 4px;
    margin-left: -4px;
  }

  /* ----- Toggle ---------------------------------------------------- */
  .tnk__opt {
    appearance: none;
    background: transparent;
    border: none;
    padding: 4px 6px;
    margin: 0 -6px 6px;
    width: 100%;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--fg-dim);
    font: inherit;
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.20em;
    border-bottom: 1px solid var(--line);
    transition:
      color 220ms cubic-bezier(0.4, 0, 0.2, 1),
      border-color 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__opt:hover {
    color: var(--accent);
    border-bottom-color: var(--accent-dim);
  }
  .tnk__opt:focus-visible {
    outline: none;
    border-bottom-color: var(--accent);
  }
  .tnk__opt--on {
    color: var(--accent);
    text-shadow: 0 0 6px var(--accent-glow);
  }
  .tnk__opt-led {
    flex: 0 0 8px;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: rgba(0, 0, 0, 0.55);
    border: 1px solid var(--line);
    box-shadow:
      inset 0 1px 0 rgba(0, 0, 0, 0.5),
      inset 0 -1px 0 rgba(255, 255, 255, 0.02);
    transition:
      background 240ms cubic-bezier(0.4, 0, 0.2, 1),
      border-color 240ms cubic-bezier(0.4, 0, 0.2, 1),
      box-shadow 240ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__opt:hover .tnk__opt-led { border-color: var(--accent-dim); }
  .tnk__opt--on .tnk__opt-led {
    background:
      radial-gradient(circle at 35% 30%,
        color-mix(in srgb, var(--accent) 40%, white 60%) 0%,
        var(--accent) 60%,
        color-mix(in srgb, var(--accent) 70%, black 30%) 100%);
    border-color: color-mix(in srgb, var(--accent) 70%, white 30%);
    box-shadow:
      0 0 8px var(--accent-glow),
      inset 0 0 0 1px rgba(255, 255, 255, 0.15);
  }
  .tnk__opt-label {
    flex: 1 1 auto;
    text-align: left;
  }

  /* ----- Tree node ------------------------------------------------- */
  .tnk__node {
    margin-top: 12px;
  }
  .tnk__node:first-of-type { margin-top: 0; }

  .tnk__node-head {
    appearance: none;
    background: transparent;
    border: none;
    padding: 2px 4px 4px 4px;
    margin: 0 0 4px;
    width: 100%;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 8px;
    position: relative;
    font-family: var(--font-display);
    letter-spacing: 0.18em;
    border-bottom: 1px solid var(--line);
    transition: border-color 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__node-head:not(.tnk__node-head--res) .tnk__node-title {
    font-family: var(--font-mono);
    letter-spacing: 0.04em;
    text-transform: none;
  }
  .tnk__node-head--res .tnk__node-title {
    text-transform: uppercase;
  }

  .tnk__node-head::after {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    bottom: -3px;
    height: 1px;
    background: linear-gradient(90deg,
      transparent 0%,
      rgba(126, 245, 184, 0.06) 18%,
      rgba(126, 245, 184, 0.06) 82%,
      transparent 100%);
    transition: background 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__node-head:hover::after,
  .tnk__node-head:focus-visible::after {
    background: linear-gradient(90deg,
      transparent 0%,
      rgba(126, 245, 184, 0.22) 18%,
      rgba(126, 245, 184, 0.22) 82%,
      transparent 100%);
  }

  .tnk__node-head::before {
    content: '';
    position: absolute;
    left: -4px;
    top: 50%;
    height: 70%;
    width: 2px;
    background: var(--accent);
    opacity: 0;
    transform: translateY(-50%) scaleY(0.4);
    transform-origin: center;
    transition:
      opacity 220ms cubic-bezier(0.4, 0, 0.2, 1),
      transform 320ms cubic-bezier(0.16, 1, 0.3, 1),
      box-shadow 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__node-head[aria-expanded='true']::before {
    opacity: 0.45;
    transform: translateY(-50%) scaleY(1);
    background: var(--accent-dim);
  }
  .tnk__node-head:hover::before,
  .tnk__node-head:focus-visible::before {
    opacity: 1;
    transform: translateY(-50%) scaleY(1);
    background: var(--accent);
    box-shadow: 0 0 6px var(--accent-glow);
  }
  .tnk__node-head:focus-visible { outline: none; }
  .tnk__node-head:hover { border-bottom-color: var(--accent-dim); }
  .tnk__node-head:hover .tnk__node-title,
  .tnk__node-head:focus-visible .tnk__node-title {
    color: var(--accent-soft);
    text-shadow: 0 0 6px var(--accent-glow);
  }

  /* Leading kind-icon column on BY-PART node-heads. */
  .tnk__node-icon {
    flex: 0 0 12px;
    display: inline-flex;
    align-items: center;
    color: var(--fg-mute);
    transition: color 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__node-head:hover .tnk__node-icon { color: var(--fg-dim); }

  .tnk__node-title {
    flex: 1 1 auto;
    min-width: 0;
    font-size: 11px;
    color: var(--fg-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    transition:
      color 220ms cubic-bezier(0.4, 0, 0.2, 1),
      text-shadow 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }

  /* Trailing summary on BY-PART heads — the part's resource codes,
     each tinted with its resource hue. Reads as a faint metadata
     stamp so collapsed parts still tell you what's inside. */
  .tnk__node-summary {
    flex: 0 0 auto;
    display: inline-flex;
    align-items: center;
    color: var(--fg-mute);
    font-family: var(--font-mono);
    font-size: 9px;
    letter-spacing: 0.10em;
  }
  .tnk__node-summary-code {
    padding: 0 3px;
    opacity: 0.85;
  }
  .tnk__node-summary-sep {
    color: var(--line);
    margin: 0 1px;
  }

  .tnk__chev {
    flex: 0 0 8px;
    width: 8px;
    height: 8px;
    color: var(--fg-mute);
    transition:
      transform 280ms cubic-bezier(0.16, 1, 0.3, 1),
      color 220ms cubic-bezier(0.4, 0, 0.2, 1),
      filter 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__chev--open { transform: rotate(90deg); }
  .tnk__node-head:hover .tnk__chev {
    color: var(--accent);
    filter: drop-shadow(0 0 3px var(--accent-glow));
  }
  .tnk__node-head:hover .tnk__chev--open {
    transform: rotate(90deg) scale(1.18);
  }
  .tnk__node-head:hover .tnk__chev:not(.tnk__chev--open) {
    transform: scale(1.18);
  }

  /* ----- Aggregate gauge line (BY-RESOURCE) ----------------------- */
  /* Flow-rate readout sits right of the gauge. The gauge stretches to
     fill remaining width; the rate column has a fixed slot so the
     gauge ends at the same x across resources. */
  .tnk__node-gauge-line {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 4px 0 8px;
    padding: 0 2px;
  }
  .tnk__node-gauge {
    flex: 1 1 auto;
    min-width: 0;
  }
  .tnk__node-gauge :global(.sg) {
    height: 12px;
  }
  .tnk__rate {
    flex: 0 0 76px;
    text-align: right;
    color: var(--accent);
    font-family: var(--font-mono);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .tnk__rate--neg  { color: var(--flow-out); }
  .tnk__rate:not(.tnk__rate--zero)::before,
  .tnk__row-readout-rate::before {
    content: '▲';
    font-size: 0.7em;
    margin-right: 3px;
    position: relative;
    top: -1px;
  }
  .tnk__rate--neg::before,
  .tnk__row-readout-rate--neg::before { content: '▼' !important; }
  .tnk__rate--zero { color: var(--fg-dim); }
  .tnk__rate em {
    font-style: normal;
    font-size: 9px;
    color: var(--fg-dim);
    margin-left: 3px;
    letter-spacing: 0.10em;
  }

  /* ----- Rows ------------------------------------------------------ */
  .tnk__rows {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
  }
  .tnk__row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
    margin: 0 -6px;
    position: relative;
    border-bottom: 1px solid rgba(26, 35, 53, 0.55);
    transition: background 200ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__row:last-child { border-bottom: 0; }
  .tnk__row::before {
    content: '';
    position: absolute;
    left: 0;
    top: 2px;
    bottom: 2px;
    width: 2px;
    background: var(--accent);
    opacity: 0;
    transform: scaleY(0);
    transform-origin: top;
    transition:
      opacity 220ms cubic-bezier(0.4, 0, 0.2, 1),
      transform 280ms cubic-bezier(0.16, 1, 0.3, 1);
  }
  .tnk__row:hover { background: rgba(126, 245, 184, 0.04); }
  .tnk__row:hover::before { opacity: 0.7; transform: scaleY(1); }

  /* Fill underline: a 2 px bar at the row's bottom edge whose width
     scales with `--tnk-fill` (0..1) and whose colour comes from
     `--tnk-fill-color` (per-resource hue, with severity overrides for
     low-fill rows). Replaces the per-row segment gauge — the row IS
     the gauge now. Width transitions smoothly so a draining tank
     animates rather than steps. */
  .tnk__row::after {
    content: '';
    position: absolute;
    left: 0;
    bottom: -1px;
    height: 2px;
    width: calc(var(--tnk-fill, 0) * 100%);
    max-width: 100%;
    background: var(--tnk-fill-color, var(--accent));
    opacity: 0.85;
    pointer-events: none;
    transition:
      width 360ms cubic-bezier(0.16, 1, 0.3, 1),
      background 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__row:hover::after { opacity: 1; }

  /* Pushes the readout to the right edge of BY-PART rows (no name
     column, just code + readout). */
  .tnk__row-spacer {
    flex: 1 1 auto;
    min-width: 0;
  }

  /* Code tile. Locked to a uniform 36 px width so 2-char (EC) and
     4-char (N2H4) codes align across rows. The fill colour and
     subtle background tint come from --tnk-tile-color /
     --tnk-tile-tint custom props the parent sets per resource. */
  .tnk__code {
    flex: 0 0 36px;
    width: 36px;
    padding: 1px 0;
    text-align: center;
    color: var(--tnk-tile-color, var(--accent));
    background: var(--tnk-tile-tint, rgba(126, 245, 184, 0.04));
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.12em;
    line-height: 12px;
    border: 1px solid var(--line);
    box-shadow: inset 0 1px 0 rgba(0, 0, 0, 0.35);
    border-radius: 1px;
    font-variant-numeric: tabular-nums;
    transition: border-color 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__row:hover .tnk__code,
  .tnk__node-head:hover .tnk__code {
    border-color: color-mix(in srgb, var(--tnk-tile-color, var(--accent)) 40%, transparent);
  }
  /* Lead variant: a touch more presence at rest, since it's headlining
     a section rather than riding inside a row. */
  .tnk__code--lead {
    border-color: color-mix(in srgb, var(--tnk-tile-color, var(--accent)) 35%, transparent);
  }

  /* Leading icon column for BY-RESOURCE part rows. */
  .tnk__row-icon {
    flex: 0 0 12px;
    display: inline-flex;
    align-items: center;
    color: var(--fg-mute);
    transition: color 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tnk__row:hover .tnk__row-icon { color: var(--fg-dim); }

  .tnk__row-name {
    flex: 1 1 auto;
    min-width: 0;
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Amount readout (used by the BY-RESOURCE node-head aggregate row).
     Locked to 96 px right-aligned so totals across resources line up
     to the same edge. Per-part rows use `.tnk__row-readout` instead,
     which can split rate from amount. */
  .tnk__amount {
    flex: 0 0 96px;
    text-align: right;
    font-family: var(--font-mono);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .tnk__amount-val {
    color: var(--accent);
  }
  .tnk__amount-cap {
    color: var(--fg-dim);
  }
  .tnk__amount-unit {
    margin-left: 4px;
    font-size: 9px;
    color: var(--fg-dim);
    letter-spacing: 0.10em;
  }

  /* Nested rows under BY-RESOURCE node-heads. Same indentation as
     Power's solar sub-group, so the tree hierarchy reads identically
     across panels. */
  .tnk__rows--nested {
    padding-left: 14px;
    border-left: 1px solid rgba(126, 245, 184, 0.10);
    margin: 0 0 2px 7px;
  }
  .tnk__row--nested {
    padding-left: 4px;
  }
  .tnk__row--nested .tnk__row-name {
    color: var(--fg-dim);
  }

  /* Per-part readout (stored / cap · rate). Three semantic atoms,
     each carrying its own colour: stored value (accent), capacity
     (dim), rate (green with ▲ when filling, sky blue with ▼ when
     draining, dim at zero: specs/ui-design.md §2). Mirrors Power's storage-row rate splits. */
  .tnk__row-readout {
    flex: 0 0 auto;
    color: var(--accent);
    font-family: var(--font-mono);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .tnk__row-readout-val { color: var(--fg); }
  .tnk__row-readout-cap { color: var(--fg-dim); }
  .tnk__row-readout-sep {
    color: var(--fg-dim);
    margin: 0 4px 0 6px;
    letter-spacing: 0;
  }
  .tnk__row-readout-rate { color: var(--flow-in); }
  .tnk__row-readout-rate--neg { color: var(--flow-out); }
  /* Unit subordinates inside the readout. Used by BY-PART rows where
     the row stands alone; BY-RESOURCE per-part rows omit unit because
     the parent header already declares it. */
  .tnk__row-readout-unit {
    margin-left: 4px;
    font-size: 9px;
    color: var(--fg-dim);
    letter-spacing: 0.10em;
  }
  .tnk__row-readout-rate-unit {
    font-style: normal;
    margin-left: 3px;
    font-size: 9px;
    color: var(--fg-dim);
    letter-spacing: 0.10em;
  }

  /* Boil-off sub-line. Tucked under the relevant resource row (or
     group head); intentionally calm — small, dim, no fill underline,
     no hover affordance — so it reads as a diagnostic annotation
     rather than a tappable row. Only renders when the tank has a
     non-zero boiloffFractionPerDay. */
  .tnk__sub {
    list-style: none;
    display: flex;
    align-items: baseline;
    gap: 4px;
    padding: 1px 6px 3px 44px;       /* 44 px = code-tile (36) + gap (8) — lines the label up under the readout column */
    margin: 0 -6px;
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--fg-dim);
    font-variant-numeric: tabular-nums;
  }
  .tnk__sub--nested {
    padding-left: 26px;              /* matches `.tnk__row-icon` indent under the BY-RESOURCE nested rows */
  }
  .tnk__sub--group {
    padding: 0 6px 4px 50px;         /* under the chevron + code-tile head, just below the gauge line */
  }
  .tnk__sub-label {
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.16em;
    text-transform: uppercase;
    color: var(--fg-dim);
    opacity: 0.85;
  }
  .tnk__sub-val { color: var(--fg); opacity: 0.78; }
  .tnk__sub-unit {
    font-style: normal;
    margin-left: 3px;
    font-size: 9px;
    color: var(--fg-dim);
    letter-spacing: 0.10em;
  }
  .tnk__sub-sep { color: var(--fg-dim); opacity: 0.5; margin: 0 2px; }
  .tnk__sub-pct { color: var(--fg-dim); font-size: 10px; }

  /* Cooling-tier label — installed hardware identifier (HVY/BAC/ZBO).
     Always-on (not a hot signal), so neutral fg + display font. */
  .tnk__cool-tier {
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.14em;
    color: var(--fg);
  }
  /* The inline cooler chip needs a small left margin so it sits
     clear of the "cooling · S1" label that precedes it. */
  :global(.tnk__sub .nv-chip) {
    margin-left: 6px;
  }

</style>
