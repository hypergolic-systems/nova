<script lang="ts">
  // NEW DATA PATH. The flight Propulsion section's engines from nova-server
  // (VESSEL_PROPULSION; specs/design/engines.md ENG-20, ENG-16), titled
  // from VESSEL_STRUCTURE. Reactors and ion drives are not simulated by the
  // server yet, and shutting an engine down (ENG-11) is not a command yet:
  // the rows have no STOP / START.

  import { SessionTopic, VesselPropulsionTopic, VesselStructureTopic } from '@nova/topic-client/core';
  import { useTopic } from '@nova/topic-client/svelte';
  import { useStageOps } from '@dragonglass/telemetry/svelte';
  import { onDestroy } from 'svelte';
  import Subheading from '../common/Subheading.svelte';
  import EngineRow from './EngineRow.svelte';
  import { enginesFromServer } from './engines-model';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const propulsion = useTopic(VesselPropulsionTopic, () => vesselId);

  const model = $derived(
    enginesFromServer(propulsion.data && propulsion.data.vessel === vesselId ? propulsion.data : undefined, structure.data),
  );

  $effect(() => {
    hasContent = model.rows.length > 0;
  });

  const stageOps = useStageOps();
  function highlightOn(ids: readonly string[]): void { stageOps.setHighlightParts(ids); }
  function highlightOff(): void { stageOps.setHighlightParts([]); }
  onDestroy(() => stageOps.setHighlightParts([]));
</script>

<section class="prp" class:prp--stale={propulsion.stale}>
  {#if model.rows.length > 0}
    <Subheading title="Engines">
      {#snippet summary()}
        <span class="prp__head-count">{model.rows.length}</span>
      {/snippet}
      <ul class="prp__rows">
        {#each model.rows as r (r.part)}
          <EngineRow
            title={r.title}
            label={r.label}
            zone={r.zone}
            off={r.off}
            thrustKn={r.thrustKn}
            ratedKn={r.ratedKn}
            stateTitle={r.meaning}
            onenter={() => highlightOn([String(r.part)])}
            onleave={highlightOff}
          />
        {/each}
      </ul>
    </Subheading>
  {/if}
</section>

<style>
  .prp { display: flex; flex-direction: column; }
  .prp--stale { opacity: 0.55; }
  .prp__rows { list-style: none; margin: 0; padding: 0; }
  .prp__head-count {
    padding: 0 5px;
    color: var(--fg-mute);
    font-family: var(--font-mono);
    font-size: 10px;
    border: 1px solid var(--line);
    line-height: 1.4;
  }
</style>
