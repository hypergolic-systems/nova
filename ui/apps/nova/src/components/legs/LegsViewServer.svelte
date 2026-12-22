<script lang="ts">
  // The flight rack's Landing legs section from nova-server's VESSEL_LEGS
  // (specs/design/landing-legs.md LEG-17): one chip for all the vessel's
  // legs, as the gear key (LEG-1); under it each leg with what it is
  // doing, what it bears against its strength, how much of its travel is
  // used, and a chip of its own. The chips send SetLegs, which names the
  // state wanted; a chip waits, dashed, until the server answers, and a
  // refusal is shown in the server's words.

  import { SessionTopic, VesselLegsTopic, VesselStructureTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useTopic } from '@nova/topic-client/svelte';
  import { useStageOps } from '@dragonglass/telemetry/svelte';
  import { onDestroy } from 'svelte';
  import Subheading from '../common/Subheading.svelte';
  import Chip from '../common/Chip.svelte';
  import ComponentIcon from '../ComponentIcon.svelte';
  import SegmentGauge from '../SegmentGauge.svelte';
  import { siPrefix, fmtMag } from '../../util/units';
  import { legsFromServer } from './legs-model';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const topic = useTopic(VesselLegsTopic, () => vesselId);
  const model = $derived(legsFromServer(topic.data && topic.data.vessel === vesselId ? topic.data : undefined, structure.data));

  $effect(() => {
    hasContent = model.legs.length > 0;
  });

  const commands = useCommands();
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);
  // No parts: all of them.
  function setLegs(key: string, extended: boolean, parts: number[]): void {
    if (vesselId === undefined) return;
    void commands.run(key, { case: 'setLegs', value: { vessel: vesselId, extended, parts } });
  }

  const stageOps = useStageOps();
  const highlightOn = (id: number): void => stageOps.setHighlightParts([String(id)]);
  const highlightOff = (): void => stageOps.setHighlightParts([]);
  onDestroy(() => stageOps.setHighlightParts([]));

  function newtons(v: number): { mag: string; unit: string } {
    const p = siPrefix(Math.abs(v));
    return { mag: fmtMag(Math.abs(v) / p.div), unit: p.letter + 'N' };
  }
</script>

<section class="leg" class:leg--stale={topic.stale}>
  <Subheading title="All legs">
    {#snippet summary()}
      <Chip
        kind="action"
        intent={model.all.extend ? 'ok' : 'idle'}
        pending={commands.isPending('legs')}
        label={model.all.label}
        aria-label={model.all.extend ? 'Extend all landing legs' : 'Retract all landing legs'}
        title={model.all.extend ? 'Extend all landing legs' : 'Retract all landing legs'}
        onclick={() => setLegs('legs', model.all.extend, [])}
      />
    {/snippet}
    <ul class="leg__rows">
      {#each model.legs as l (l.part)}
        {@const n = newtons(l.load)}
        <li class="leg__row" onmouseenter={() => highlightOn(l.part)} onmouseleave={highlightOff}>
          <div class="leg__line">
            <span class="leg__icon"><ComponentIcon kind="leg" /></span>
            <span class="leg__name">{l.title}</span>
            {#if l.note}<span class="leg__note" class:leg__note--warn={l.stalled}>{l.note}</span>{/if}
            <Chip
              kind="action"
              intent={l.control.extend ? 'ok' : 'idle'}
              pending={commands.isPending(`leg:${l.part}`)}
              label={l.control.label}
              aria-label={l.control.extend ? 'Extend landing leg' : 'Retract landing leg'}
              title={l.control.extend ? 'Extend landing leg' : 'Retract landing leg'}
              onclick={() => setLegs(`leg:${l.part}`, l.control.extend, [l.part])}
            />
          </div>
          <div class="leg__line leg__line--gauge" title="What it bears, of its strength; how much of its travel is used">
            <SegmentGauge fraction={1 - l.loaded} />
            <span class="leg__fig" class:leg__fig--warn={l.loaded > 0.7} class:leg__fig--alert={l.loaded > 0.9}>{n.mag}<em>{n.unit}</em></span>
            <span class="leg__fig" class:leg__fig--warn={l.used > 0.7}>{Math.round(l.used * 100)}<em>% in</em></span>
          </div>
        </li>
      {/each}
    </ul>
  </Subheading>

  {#if refusal}
    <div class="leg__refusal" role="alert">
      <span>{refusal}</span>
      <Chip kind="action" intent="idle" label="DISMISS" aria-label="Dismiss" title="Dismiss" onclick={() => commands.dismiss()} />
    </div>
  {/if}
</section>

<style>
  .leg { display: flex; flex-direction: column; }
  .leg--stale { opacity: 0.55; }
  .leg__rows { list-style: none; margin: 0; padding: 0; }
  .leg__row {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 5px 10px 5px 14px;
    border-top: 1px solid var(--line);
    font-size: 11px;
    min-width: 0;
  }
  .leg__row:first-child { border-top: 0; }
  .leg__line { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .leg__line--gauge { padding-left: 18px; }
  .leg__line--gauge > :global(.sg) { flex: 1 1 auto; }
  .leg__icon { flex: 0 0 auto; width: 12px; height: 12px; color: var(--fg-dim); }
  .leg__name {
    flex: 1 1 auto;
    min-width: 0;
    color: var(--fg);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .leg__note { flex: 0 0 auto; font-size: 10px; color: var(--fg-mute); }
  .leg__note--warn, .leg__fig--warn { color: var(--warn); }
  .leg__fig--alert { color: var(--alert); }
  .leg__fig { flex: 0 0 auto; min-width: 44px; text-align: right; font-variant-numeric: tabular-nums; white-space: nowrap; }
  .leg__fig em { font-style: normal; font-size: 0.85em; color: var(--fg-mute); margin-left: 2px; }
  .leg__refusal {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 6px;
    padding: 4px 6px;
    font-size: 11px;
    color: var(--warn);
    border-left: 2px solid var(--warn);
  }
</style>
