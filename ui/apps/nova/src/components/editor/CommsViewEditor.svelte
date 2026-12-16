<script lang="ts">
  // NEW DATA PATH, in the editor. Lists the craft's antennas from
  // EDITOR_CRAFT + CATALOG so the player can toggle relay mode at launch
  // (specs/design/comms.md COMM-4, COMM-18; power.md POW-28).

  import { CatalogTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useTopic } from '@nova/topic-client/svelte';
  import type { EditorCraft } from '../../staging/editor.svelte';
  import { setAntennaRelayCommand } from '../../staging/wire';
  import ComponentIcon from '../ComponentIcon.svelte';
  import Chip from '../common/Chip.svelte';
  import { siPrefix, fmtMag } from '../../util/units';

  interface Props {
    craft: Pick<EditorCraft, 'doc'>;
    hasContent?: boolean;
  }
  let { craft, hasContent = $bindable(true) }: Props = $props();

  const commands = useCommands();
  const catalog = useTopic(CatalogTopic);

  const infoByName = $derived.by(() => {
    const map = new Map<string, { txPowerW: number; maxRateBps: number; refDistanceM: number; gain: number }>();
    for (const p of catalog.data?.parts ?? []) {
      if (p.antenna) {
        map.set(p.name, {
          txPowerW: p.antenna.txPowerW,
          maxRateBps: p.antenna.maxRateBps,
          refDistanceM: p.antenna.refDistanceM,
          gain: p.antenna.gain,
        });
      }
    }
    return map;
  });

  // Group symmetry counterparts into one row so toggling relay mode acts on
  // the symmetry group together.
  const entries = $derived.by(() => {
    const doc = craft.doc;
    if (!doc) return [];
    const seen = new Set<number>();
    const out: {
      key: string;
      parts: number[];
      title: string;
      relay: boolean;
      txPowerW: number;
      maxRateBps: number;
      refDistanceM: number;
    }[] = [];
    for (const p of doc.parts) {
      if (!p.hasAntenna || seen.has(p.id)) continue;
      const group = [p.id, ...p.symmetry.filter((s) => doc.parts.some((x) => x.id === s && x.hasAntenna))];
      for (const id of group) seen.add(id);
      const spec = infoByName.get(p.name);
      out.push({
        key: String(p.id),
        parts: group,
        title: group.length > 1 ? `${p.title} (×${group.length})` : p.title,
        relay: Boolean(p.antennaRelay),
        txPowerW: spec?.txPowerW ?? 0,
        maxRateBps: spec?.maxRateBps ?? 0,
        refDistanceM: spec?.refDistanceM ?? 0,
      });
    }
    return out;
  });

  function fmtRate(value: number): { mag: string; unit: string } {
    const p = siPrefix(value);
    return { mag: fmtMag(value / p.div), unit: p.letter + 'bps' };
  }
  function fmtDist(value: number): { mag: string; unit: string } {
    const p = siPrefix(value);
    return { mag: fmtMag(value / p.div), unit: p.letter + 'm' };
  }
  function fmtWatts(value: number): { mag: string; unit: string } {
    const p = siPrefix(value);
    return { mag: fmtMag(value / p.div), unit: p.letter + 'W' };
  }

  function toggleRelay(parts: number[], relay: boolean): void {
    void commands.run(`ed-relay:${parts[0]}`, setAntennaRelayCommand(parts, relay, 0));
  }

  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);

  $effect(() => {
    hasContent = entries.length > 0;
  });
</script>

{#if entries.length > 0}
<div class="ec">
  {#if refusal}
    <p class="ec__refusal">
      <span>{refusal}</span>
      <button type="button" class="ec__dismiss" onclick={() => commands.dismiss()} aria-label="Dismiss">×</button>
    </p>
  {/if}
  <ul class="ec__list">
    {#each entries as e (e.key)}
      {@const rate = fmtRate(e.maxRateBps)}
      {@const dist = fmtDist(e.refDistanceM)}
      {@const pow = fmtWatts(e.txPowerW)}
      <li class="ec__row">
        <span class="ec__icon"><ComponentIcon kind="antenna" /></span>
        <div class="ec__stack">
          <span class="ec__name" title={e.title}>{e.title}</span>
          {#if e.txPowerW > 0}
            <span class="ec__stats">
              <span>{rate.mag}<em>{rate.unit}</em></span>
              <span class="ec__sep">·</span>
              <span>{dist.mag}<em>{dist.unit}</em></span>
              <span class="ec__sep">·</span>
              <span>{pow.mag}<em>{pow.unit}</em></span>
            </span>
          {/if}
        </div>
        <Chip
          kind="latch"
          intent={e.relay ? 'ok' : 'idle'}
          pressed={e.relay}
          pending={commands.isPending(`ed-relay:${e.parts[0]}`)}
          label="RELAY"
          minWidth="50px"
          aria-label={e.relay ? `Disable relay mode on ${e.title}` : `Enable relay mode on ${e.title}`}
          title={e.relay
            ? `Relay mode enabled at launch (counts ${pow.mag} ${pow.unit} in power budget)`
            : `Relay mode off at launch — click to relay for other vessels`}
          onclick={() => toggleRelay(e.parts, !e.relay)}
        />
      </li>
    {/each}
  </ul>
</div>
{/if}

<style>
  .ec {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 6px 8px 8px;
  }
  .ec__refusal {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin: 0;
    padding: 4px 6px;
    font-size: 11px;
    color: var(--warn);
    background: rgba(255, 179, 71, 0.08);
    border-left: 2px solid var(--warn);
  }
  .ec__dismiss {
    background: none;
    border: none;
    color: inherit;
    cursor: pointer;
    font-size: 13px;
    line-height: 1;
    padding: 0 2px;
  }
  .ec__list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .ec__row {
    display: grid;
    grid-template-columns: 14px minmax(0, 1fr) auto;
    align-items: center;
    gap: 6px;
    padding: 4px 6px;
    background: rgba(255, 255, 255, 0.02);
    border: 1px solid var(--line-subtle);
  }
  .ec__icon {
    color: var(--accent);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .ec__stack {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .ec__name {
    font-size: 11px;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ec__stats {
    display: flex;
    align-items: baseline;
    gap: 4px;
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }
  .ec__stats em {
    font-style: normal;
    color: var(--text-muted);
    margin-left: 1px;
  }
  .ec__sep { color: var(--line-strong); }
</style>
