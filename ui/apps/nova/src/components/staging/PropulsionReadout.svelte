<script lang="ts">
  // The flight propulsion readout, bottom left beside the navball: what is
  // burning now (or, with nothing burning, the stage that fires next) with
  // its delta-v, burn time and thrust-to-weight, the delta-v left in all,
  // and the throttle. The figures are
  // the server's (VESSEL_STAGING, through the same model as the staging
  // stack, so the two always agree), and so is the throttle: the one the
  // server holds and burns by (VESSEL_PROPULSION); KSP's own input, read
  // through Dragonglass, only with no server. Stock's delta-v, engine and
  // fuel figures are not used: under Nova they are not the vessel's.

  import { useFlightData } from '@dragonglass/telemetry/svelte';
  import { SessionTopic, VesselPropulsionTopic } from '@nova/topic-client/core';
  import { useNovaConnection, useTopic } from '@nova/topic-client/svelte';
  import { fromNovaServer } from '../../util/server-mode';
  import type { StagingModel } from '../../staging/model';
  import { readoutFigures } from '../../staging/readout';

  interface Props {
    model: StagingModel;
  }
  let { model }: Props = $props();

  const flight = useFlightData();
  const f = $derived(readoutFigures(model));
  const nova = useNovaConnection();
  const session = useTopic(SessionTopic);
  const vessel = $derived(session.data?.activeVessel || undefined);
  const propulsion = useTopic(VesselPropulsionTopic, () => vessel);
  const held = $derived(
    propulsion.data && propulsion.data.vessel === vessel ? propulsion.data.throttle : undefined,
  );
  const throttle = $derived(
    Math.max(0, Math.min(1, (fromNovaServer(nova.current.status) ? held : flight.throttle) ?? 0)),
  );
</script>

<div class="pro nova-surface" class:pro--stale={model.stale} title={f.problem || undefined}>
  <div class="pro__row" title={f.of === 'burning' ? 'What is burning now, until the next stage fires' : 'The stage that fires next'}>
    <span class="pro__label">Δv {f.of === 'next' ? 'next' : 'stage'}</span><span class="pro__value">{f.stage}<em>m/s</em></span>
  </div>
  <div class="pro__row" title="Burn time at full throttle"><span class="pro__label">Burn</span><span class="pro__value">{f.burnTime}</span></div>
  <div class="pro__row"><span class="pro__label">Δv left</span><span class="pro__value">{f.total}<em>m/s</em></span></div>
  <div class="pro__row"><span class="pro__label">TWR</span><span class="pro__value">{f.twr}</span></div>
  <div class="pro__row pro__row--throttle">
    <span class="pro__label">Throttle</span>
    <span class="pro__value">{Math.round(throttle * 100)}<em>%</em></span>
  </div>
  <div class="pro__bar" role="meter" aria-label="Throttle" aria-valuemin={0} aria-valuemax={1} aria-valuenow={throttle}>
    <span style:width="{throttle * 100}%"></span>
  </div>
</div>

<style>
  .pro {
    width: 150px;
    padding: 8px 10px 9px;
    background: var(--bg-panel);
    border: 1px solid var(--line-accent);
    color: var(--fg);
    font-variant-numeric: tabular-nums;
    align-self: flex-end;
  }
  .pro--stale { opacity: 0.55; }
  .pro__row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
    padding: 1px 0;
  }
  .pro__row--throttle { margin-top: 5px; }
  .pro__label {
    font-size: 10px;
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--fg-dim);
  }
  .pro__value {
    font-size: 13px;
    white-space: nowrap;
  }
  .pro__value em {
    font-style: normal;
    font-size: 10px;
    color: var(--fg-mute);
    margin-left: 2px;
  }
  .pro__bar {
    height: 5px;
    margin-top: 3px;
    background: rgba(0, 0, 0, 0.4);
    border: 1px solid var(--line);
  }
  .pro__bar span {
    display: block;
    height: 100%;
    background: var(--fg-dim);
  }
</style>
