<script lang="ts">
  // NEW DATA PATH. The flight Thermal section from nova-server's
  // VESSEL_THERMAL (specs/design/thermal.md THERM-6), titled from
  // VESSEL_STRUCTURE: heat made against heat rejected, the coolant and the
  // evaporators that spend it; RTGs with their temperature and headroom,
  // fuel cells' and cryocoolers' heat; radiators with what they reject and
  // EXT / RET where they fold. EXT / RET send SetRadiatorDeployed, an
  // evaporator's switch SetEvaporator; a chip waits, dashed, until the
  // server answers, and a refusal is shown in the server's words.

  import { SessionTopic, VesselStructureTopic, VesselThermalTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useSimClock, useTopic } from '@nova/topic-client/svelte';
  import { useStageOps } from '@dragonglass/telemetry/svelte';
  import { onDestroy } from 'svelte';
  import Subheading from '../common/Subheading.svelte';
  import Chip from '../common/Chip.svelte';
  import ComponentIcon from '../ComponentIcon.svelte';
  import SegmentGauge from '../SegmentGauge.svelte';
  import { siPrefix, fmtMag } from '../../util/units';
  import { fmtEta } from '../../util/format';
  import { resourceMeta } from '../resource/resource-codes';
  import { hasThermal, thermalFromServer, type CoolantRow, type EvaporatorRow } from './thermal-model';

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
    hasContent = hasThermal(model);
  });

  const commands = useCommands();
  const key = (part: number) => `radiator:${part}`;
  function setDeployed(part: number, extended: boolean): void {
    void commands.run(key(part), { case: 'setRadiatorDeployed', value: { parts: [part], extended } });
  }
  const switchKey = (part: number) => `evaporator:${part}`;
  function setEvaporator(e: EvaporatorRow): void {
    void commands.run(switchKey(e.part), { case: 'setEvaporator', value: e.control });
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
  const NH3 = resourceMeta('Ammonia');
  function coolantText(c: CoolantRow): string {
    if (c.eta !== undefined) return `${c.state}, ${c.state === 'warming' ? 'full' : 'cold'} in ${fmtEta(c.eta)}`;
    if (c.warm >= 1) return 'full: it takes no more heat';
    return c.warm <= 0 ? 'cold' : 'steady';
  }
</script>

{#snippet watts(v: number, cls = '')}
  {@const x = w(v)}
  <span class="thm__w {cls}" class:thm__w--zero={Math.abs(v) < 0.005}>{x.mag}<em>{x.unit}</em></span>
{/snippet}

<!-- What something does over what it can, on one prefix. -->
{#snippet pair(now: number, most: number)}
  {@const p = siPrefix(Math.max(Math.abs(now), Math.abs(most)))}
  <span class="thm__w">{fmtMag(now / p.div)}<em>/{fmtMag(most / p.div)} {p.letter}W</em></span>
{/snippet}

<section class="thm" class:thm--stale={thermal.stale}>
  {#if hasThermal(model)}
    <Subheading title="Heat">
      {#snippet summary()}
        <span class="thm__total">{@render watts(model.made)} made · {@render watts(model.rejecting)} rejected{#if model.evaporating > 0}{' · '}{@render watts(model.evaporating)} evaporated{/if}</span>
      {/snippet}
      {#if model.coolant || model.evaporators.length > 0}
        <ul class="thm__rows">
          {#if model.coolant}
            {@const c = model.coolant}
            <li class="thm__row thm__row--stack">
              <div class="thm__line">
                <span class="thm__icon"><ComponentIcon kind="tank" /></span>
                <span class="thm__name">Coolant<em style:color={NH3.color}>{' · '}{NH3.code}</em></span>
                <span class="thm__w">{fmtMag(c.litres)}<em>L</em></span>
              </div>
              <div class="thm__line thm__line--gauge" title="Cold left in the coolant: the room it has for heat">
                <SegmentGauge fraction={1 - c.warm} />
                <span class="thm__temp" class:thm__temp--warn={c.warm > 0.7} class:thm__temp--alert={c.warm > 0.9}>
                  {(c.warm * 100).toFixed(0)}<em>% warm</em>
                </span>
              </div>
              <div class="thm__detail">{coolantText(c)}</div>
            </li>
          {/if}
          {#each model.evaporators as e (e.part)}
            <li class="thm__row thm__row--stack" onmouseenter={() => highlightOn(e.part)} onmouseleave={highlightOff}>
              <div class="thm__line">
                <span class="thm__icon"><ComponentIcon kind="radiator" /></span>
                <span class="thm__name">{e.title}</span>
                <Chip
                  kind="latch"
                  intent={e.on ? 'ok' : 'idle'}
                  pressed={e.on}
                  pending={commands.isPending(switchKey(e.part))}
                  label={e.on ? 'ON' : 'OFF'}
                  aria-label={e.on ? 'Switch the evaporator off' : 'Switch the evaporator on'}
                  title={e.on ? 'Switch off' : 'Switch on: boils ammonia overboard to take the heat the radiators leave'}
                  onclick={(ev) => { ev.stopPropagation(); setEvaporator(e); }}
                />
                {@render pair(e.cooling, e.rated)}
              </div>
              {#if e.dry}
                <div class="thm__detail">no ammonia</div>
              {:else if e.on}
                <div class="thm__detail">spends {fmtMag(e.litresPerHour)} L/h of {NH3.code}</div>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </Subheading>
  {/if}

  {#if model.rtgs.length + model.cells.length + model.coolers.length > 0}
    <Subheading title="Heat sources">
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
              {#if r.toLimit !== undefined} · at its limit in {fmtEta(r.toLimit)}{:else if r.headroom <= 0} · at its limit{/if}
            </div>
          </li>
        {/each}
        {#each model.cells as c (c.part)}
          <li class="thm__row thm__row--stack" onmouseenter={() => highlightOn(c.part)} onmouseleave={highlightOff}>
            <div class="thm__line">
              <span class="thm__icon"><ComponentIcon kind="fuelCell" /></span>
              <span class="thm__name">{c.title}</span>
              {@render watts(c.heat)}
            </div>
            {#if c.heldBack}
              <div class="thm__detail" title="It would give more power if the radiators, the coolant or an evaporator could take its heat">held back, no room for its heat</div>
            {/if}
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
      {#snippet summary()}{@render pair(model.rejecting, model.capacity)}{/snippet}
      <ul class="thm__rows">
        {#each model.radiators as r (r.part)}
          <li class="thm__row thm__row--stack" class:thm__row--in={!r.out} onmouseenter={() => highlightOn(r.part)} onmouseleave={highlightOff}>
            <div class="thm__line">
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
              {@render pair(r.rejecting, r.capacity)}
            </div>
            {#if r.out && r.best !== undefined}
              <div class="thm__detail" title="Sunlight on its face and the air about it change its rating">at most {w(r.capacity).mag} {w(r.capacity).unit} here, {w(r.best).mag} {w(r.best).unit} at its best</div>
            {/if}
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
  /* The heading's figures keep the rows' case and spacing. */
  .thm__total { text-transform: none; letter-spacing: 0; color: var(--fg-dim); }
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
