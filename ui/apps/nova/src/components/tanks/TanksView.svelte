<script lang="ts">
  // Tanks: what the vessel is carrying in tank hardware.
  //
  // One row per resource, summed over the vessel, in the same columns as
  // every other stored quantity in the UI (ui/StoreRow): level, amount,
  // rate, time left. A resource opens to its tanks, emptiest first. On a
  // vessel with forty tanks the closed panel is still four or five rows.
  // A tank with a cryocooler has its control on a line under it.
  //
  // Time left is exact, not an estimate: between solver events a level
  // is linear in time (topic-protocol §6.2), so amount over rate is the
  // moment the simulation will itself report the tank empty.
  //
  // Presentation only. The rows arrive as a TankPartModel[] (see
  // tanks-model.ts) from one of two adapters: TanksViewLegacy (topics
  // published by the KSP mod) or TanksViewServer (nova-server).

  import type { TankCooling, TankPartModel } from './tanks-model';
  import { useStageOps } from '@dragonglass/telemetry/svelte';
  import { onDestroy } from 'svelte';
  import type { Store } from '../../design/model';
  import Button from '../../ui/Button.svelte';
  import StoreList from '../../ui/StoreList.svelte';
  import { fmtQty } from '../../ui/format';
  import { resourceMeta, resourceSortKey } from '../resource/resource-codes';

  const TIER_LABELS = ['MLI', 'HVY', 'BAC', 'ZBO'] as const;
  const RATE_EPSILON = 1e-6;

  interface Props {
    /** Tank-bearing parts, in display order. Data source is the caller's concern. */
    parts: TankPartModel[];
    /** The numbers are from a lost connection and are not advancing. */
    stale?: boolean;
    /** Bound out: true when the vessel has at least one tank. */
    hasContent?: boolean;
  }
  let { parts, stale = false, hasContent = $bindable(true) }: Props = $props();

  $effect(() => {
    hasContent = parts.length > 0;
  });

  // Member store id -> what the row needs beyond the Store shape.
  interface Member {
    partId: string;
    cooling?: TankCooling;
  }

  // The adapters hand over levels already sampled at the current UT, so
  // each ramp is anchored at 0 and the list is asked for UT 0: the list
  // then derives time left from the level and rate as given.
  const model = $derived.by(() => {
    const groups = new Map<string, Store>();
    const members = new Map<string, Member>();
    const boiloff = new Map<string, number>();
    for (const p of parts) {
      for (const row of p.resources) {
        const meta = resourceMeta(row.resourceId);
        let g = groups.get(row.resourceId);
        if (!g) {
          g = {
            id: row.resourceId,
            code: meta.code,
            name: row.resourceId,
            unit: meta.unit,
            count: 0,
            amount: { ut: 0, value: 0, rate: 0, min: 0, max: 0 },
            children: [],
          };
          groups.set(row.resourceId, g);
        }
        const rate = Math.abs(row.rate) < RATE_EPSILON ? 0 : row.rate;
        const id = `${p.id}/${row.resourceId}`;
        g.children!.push({
          id,
          code: meta.code,
          name: p.title,
          unit: meta.unit,
          count: 1,
          amount: { ut: 0, value: row.contents, rate, min: 0, max: row.capacity },
        });
        members.set(id, { partId: p.id, cooling: row.cooling });
        g.count += 1;
        g.amount.value += row.contents;
        g.amount.max += row.capacity;
        g.amount.rate += rate;
        if (row.boiloffLitresPerDay > 0) {
          boiloff.set(row.resourceId, (boiloff.get(row.resourceId) ?? 0) + row.boiloffLitresPerDay);
        }
      }
    }
    const stores = [...groups.values()].sort((a, b) => {
      const [ka, na] = resourceSortKey(a.id);
      const [kb, nb] = resourceSortKey(b.id);
      return ka !== kb ? ka - kb : na.localeCompare(nb);
    });
    for (const g of stores) {
      const perDay = boiloff.get(g.id);
      if (perDay) {
        // Both data sources report boil-off per 24 hours. Shown per hour:
        // "day" would be read as the six-hour Kerbin day the rest of the
        // UI counts in.
        const perHour = perDay / 24;
        const q = fmtQty(perHour, g.unit);
        const pct = g.amount.max > 0 ? ((perHour / g.amount.max) * 100).toFixed(2) : '0';
        g.note = `boil-off ${q.text} ${q.unit}/h, ${pct}% of capacity an hour`;
      }
    }
    return { stores, members };
  });

  /** The button says what a click does: the next cooler stage. */
  function coolerAction(c: TankCooling): string {
    const next = (c.stage + 1) % (c.maxStage + 1);
    if (next === 0) return 'Stop cooler';
    return c.maxStage === 1 ? 'Start cooler' : `Cooler to stage ${next}`;
  }
  function coolerState(c: TankCooling): string {
    const tier = TIER_LABELS[c.tier] ?? '';
    if (c.maxStage === 0) return `${tier} insulation`;
    if (c.stage === 0) return `${tier} cooler off`;
    return c.maxStage === 1 ? `${tier} cooler running` : `${tier} cooler at stage ${c.stage}`;
  }

  // Highlighting a part in the scene is the game's job, whatever the
  // data source: this goes to KSP through Dragonglass.
  const stageOps = useStageOps();
  onDestroy(() => stageOps.setHighlightParts([]));
</script>

{#snippet memberAction(store: Store)}
  {@const cooling = model.members.get(store.id)?.cooling}
  {#if cooling}
    <div class="tnk__cool">
      <span class="tnk__lamp" class:tnk__lamp--on={cooling.stage > 0}></span>
      <span class="tnk__cool-state">{coolerState(cooling)}</span>
      {#if cooling.maxStage > 0}
        <span class="tnk__cool-btn">
          <Button
            label={coolerAction(cooling)}
            title="Cycle cryocooler stage"
            onclick={(e) => {
              e.stopPropagation();
              cooling.cycle();
            }}
          />
        </span>
      {/if}
    </div>
  {/if}
{/snippet}

<section class="tnk" class:tnk--stale={stale}>
  {#if stale}
    <div class="tnk__stale-note">Connection lost. Levels are as last reported.</div>
  {/if}
  <StoreList
    stores={model.stores}
    ut={0}
    {memberAction}
    onmemberenter={(s) => {
      const m = model.members.get(s.id);
      if (m) stageOps.setHighlightParts([m.partId]);
    }}
    onmemberleave={() => stageOps.setHighlightParts([])}
  />
</section>

<style>
  .tnk { display: flex; flex-direction: column; }
  /* Stale: the numbers are not advancing. Dim them and say why. */
  .tnk--stale :global(.sl) { opacity: 0.55; }
  .tnk__stale-note { color: var(--nv-caution); margin-bottom: var(--nv-s1); }

  .tnk__cool {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: var(--nv-row);
    padding-left: 10px;
    color: var(--nv-fg-2);
    font-size: var(--nv-t-micro);
  }
  .tnk__lamp { width: 7px; height: 7px; border-radius: 50%; border: 1px solid var(--nv-fg-3); }
  .tnk__lamp--on { background: var(--nv-on); border-color: var(--nv-on); }
  .tnk__cool-state { flex: 1 1 auto; }
</style>
