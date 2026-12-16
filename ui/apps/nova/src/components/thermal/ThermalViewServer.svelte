<script lang="ts">
  // NEW DATA PATH. The flight Thermal section from nova-server's
  // VESSEL_THERMAL (specs/design/thermal.md THERM-6), titled from
  // VESSEL_STRUCTURE: RTGs with their temperature and headroom, radiators
  // with what they reject and EXT / RET where they fold, cryocoolers'
  // heat. EXT / RET send SetRadiatorDeployed; a chip waits, dashed, until
  // the server answers, and a refusal is shown in the server's words.

  import { SessionTopic, VesselStructureTopic, VesselThermalTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useSimClock, useTopic } from '@nova/topic-client/svelte';
  import { useStageOps } from '@dragonglass/telemetry/svelte';
  import { onDestroy } from 'svelte';
  import Subheading from '../common/Subheading.svelte';
  import Chip from '../common/Chip.svelte';
  import ComponentIcon from '../ComponentIcon.svelte';
  import SegmentGauge from '../SegmentGauge.svelte';
  import { siPrefix, fmtMag } from '../../util/units';
  import { thermalFromServer } from './thermal-model';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const clock = useSimClock();
  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const thermal = useTopic(VesselThermalTopic, () => vesselId);

  const model = $derived(
    thermalFromServer(thermal.data && thermal.data.vessel === vesselId ? thermal.data : undefined, structure.data, clock.utAt(2)),
  );

  $effect(() => {
    hasContent = model.rtgs.length + model.radiators.length + model.coolers.length > 0;
  });

  const commands = useCommands();
  const key = (part: number) => `radiator:${part}`;
  function setDeployed(part: number, extended: boolean): void {
    void commands.run(key(part), { case: 'setRadiatorDeployed', value: { parts: [part], extended } });
  }
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);

  const stageOps = useStageOps();
  const highlightOn = (id: number): void => stageOps.setHighlightParts([String(id)]);
  const highlightOff = (): void => stageOps.setHighlightParts([]);
  onDestroy(() => stageOps.setHighlightParts([]));

  function w(v: number): { mag: string; unit: string } {
    const p = siPrefix(Math.abs(v));
    return { mag: fmtMag(Math.abs(v) / p.div), unit: p.letter + 'W' };
  }
  function eta(s: number): string {
    const t = Math.round(s);
    if (t < 60) return `${t}s`;
    if (t < 3600) return `${Math.floor(t / 60)}m ${String(t % 60).padStart(2, '0')}s`;
    if (t < 86400) return `${Math.floor(t / 3600)}h ${String(Math.floor((t % 3600) / 60)).padStart(2, '0')}m`;
    return `${Math.floor(t / 86400)}d ${Math.floor((t % 86400) / 3600)}h`;
  }
</script>

{#snippet watts(v: number, cls = '')}
  {@const x = w(v)}
  <span class="thm__w {cls}" class:thm__w--zero={Math.abs(v) < 0.005}>{x.mag}<em>{x.unit}</em></span>
{/snippet}

<section class="thm" class:thm--stale={thermal.stale}>
  {#if model.rtgs.length + model.coolers.length > 0}
    <Subheading title="Heat sources">
      {#snippet summary()}{@render watts(model.made)}{/snippet}
      <ul class="thm__rows">
        {#each model.rtgs as r (r.part)}
          <li class="thm__row thm__row--stack" onmouseenter={() => highlightOn(r.part)} onmouseleave={highlightOff}>
            <div class="thm__line">
              <span class="thm__icon"><ComponentIcon kind="rtg" /></span>
              <span class="thm__name">{r.title}</span>
              {@render watts(r.heat)}
            </div>
            <div class="thm__line thm__line--gauge" title="Headroom to its temperature limit">
              <SegmentGauge fraction={r.headroom} />
              <span class="thm__temp" class:thm__temp--warn={r.headroom < 0.3} class:thm__temp--alert={r.headroom < 0.1}>
                {r.tempC.toFixed(0)}<em>/{r.maxC.toFixed(0)} °C</em>
              </span>
            </div>
            <div class="thm__detail">
              sheds {w(r.passive).mag} {w(r.passive).unit}, passes {w(r.outlet).mag} {w(r.outlet).unit}
              {#if r.toLimit !== undefined} · at its limit in {eta(r.toLimit)}{:else if r.headroom <= 0} · at its limit{/if}
            </div>
          </li>
        {/each}
        {#each model.coolers as c (`${c.part}/${c.tank}`)}
          <li class="thm__row" onmouseenter={() => highlightOn(c.part)} onmouseleave={highlightOff}>
            <span class="thm__icon"><ComponentIcon kind="tank" /></span>
            <span class="thm__name">{c.title} <em>cooler</em></span>
            {#if c.heldBack}<span class="thm__note" title="Runs at less than its stage asks: too little radiator capacity or power">held back</span>{/if}
            {@render watts(c.heat)}
          </li>
        {/each}
      </ul>
    </Subheading>
  {/if}

  {#if model.radiators.length > 0}
    <Subheading title="Radiators">
      {#snippet summary()}
        <span class="thm__w">{w(model.rejecting).mag}<em>/{w(model.capacity).mag} {w(model.capacity).unit}</em></span>
      {/snippet}
      <ul class="thm__rows">
        {#each model.radiators as r (r.part)}
          <li class="thm__row" class:thm__row--in={!r.out} onmouseenter={() => highlightOn(r.part)} onmouseleave={highlightOff}>
            <span class="thm__icon"><ComponentIcon kind="radiator" /></span>
            <span class="thm__name">{r.title}</span>
            {#if r.state && r.state !== 'extended'}<span class="thm__note">{r.state}</span>{/if}
            {#if r.control}
              {@const ctl = r.control}
              <Chip
                kind="action"
                intent={ctl.extend ? 'ok' : 'idle'}
                pending={commands.isPending(key(r.part))}
                label={ctl.label}
                aria-label={ctl.extend ? 'Extend radiator' : 'Retract radiator'}
                title={ctl.extend ? 'Extend radiator' : 'Retract radiator'}
                onclick={(e) => { e.stopPropagation(); setDeployed(r.part, ctl.extend); }}
              />
            {/if}
            <span class="thm__w">{w(r.rejecting).mag}<em>/{w(r.capacity).mag} {w(r.capacity).unit}</em></span>
          </li>
        {/each}
      </ul>
    </Subheading>
  {/if}

  {#if refusal}
    <div class="thm__refusal" role="alert">
      <span>{refusal}</span>
      <Chip kind="action" intent="idle" label="DISMISS" aria-label="Dismiss" title="Dismiss" onclick={() => commands.dismiss()} />
    </div>
  {/if}
</section>

<style>
  .thm { display: flex; flex-direction: column; }
  .thm--stale { opacity: 0.55; }
  .thm :global(.sh ~ .sh) { margin-top: 10px; }
  .thm__rows { list-style: none; margin: 0; padding: 0; }
  .thm__row {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 5px 10px 5px 14px;
    border-top: 1px solid var(--line);
    font-size: 11px;
    min-width: 0;
  }
  .thm__row:first-child { border-top: 0; }
  .thm__row--stack { flex-direction: column; align-items: stretch; gap: 3px; }
  .thm__row--in .thm__name { color: var(--fg-dim); font-style: italic; }
  .thm__line { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .thm__line--gauge { padding-left: 18px; }
  .thm__line--gauge > :global(.sg) { flex: 1 1 auto; }
  .thm__icon { flex: 0 0 auto; width: 12px; height: 12px; color: var(--fg-dim); }
  .thm__name {
    flex: 1 1 auto;
    min-width: 0;
    color: var(--fg);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .thm__name em { font-style: normal; color: var(--fg-mute); }
  .thm__note { flex: 0 0 auto; font-size: 10px; color: var(--fg-mute); }
  .thm__w {
    flex: 0 0 auto;
    font-variant-numeric: tabular-nums;
    color: var(--fg);
    white-space: nowrap;
  }
  .thm__w--zero { color: var(--fg-dim); }
  .thm__w em, .thm__temp em {
    font-style: normal;
    font-size: 0.85em;
    color: var(--fg-mute);
    margin-left: 2px;
  }
  .thm__temp { flex: 0 0 auto; font-variant-numeric: tabular-nums; white-space: nowrap; }
  .thm__temp--warn { color: var(--warn); }
  .thm__temp--alert { color: var(--alert); }
  .thm__detail { padding-left: 18px; font-size: 10px; color: var(--fg-dim); }
  .thm__refusal {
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
