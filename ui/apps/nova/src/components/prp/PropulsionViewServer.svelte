<script lang="ts">
  // NEW DATA PATH. The flight Propulsion section's engines from nova-server
  // (VESSEL_PROPULSION; specs/design/engines.md ENG-20, ENG-16), titled
  // from VESSEL_STRUCTURE. STOP and START (ENG-11) send SetEngineRunning;
  // a chip waits, dashed, until the server answers, and a refusal is shown
  // under the section in the server's words. Reactors and ion drives are
  // not simulated by the server yet.

  import { SessionTopic, VesselPropulsionTopic, VesselStructureTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useTopic } from '@nova/topic-client/svelte';
  import Chip from '../common/Chip.svelte';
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

  const commands = useCommands();
  const key = (part: number) => `engine-run:${part}`;
  function setRunning(part: number, running: boolean): void {
    void commands.run(key(part), { case: 'setEngineRunning', value: { part, running } });
  }
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);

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
          >
            {#snippet control()}
              {#if r.control}
                {@const running = r.control.running}
                <Chip
                  kind="latch"
                  intent={running ? 'warn' : 'idle'}
                  pressed={running}
                  pending={commands.isPending(key(r.part))}
                  glyph={running ? '■' : '▸'}
                  label={running ? 'STOP' : 'START'}
                  aria-label={running ? 'Shut down engine' : 'Start engine'}
                  title={running ? 'Shut down without un-staging' : 'Start the engine again'}
                  onclick={(ev) => { ev.stopPropagation(); setRunning(r.part, !running); }}
                />
              {/if}
            {/snippet}
          </EngineRow>
        {/each}
      </ul>
    </Subheading>
  {/if}
  {#if refusal}
    <div class="prp__refusal" role="alert">
      <span>{refusal}</span>
      <Chip kind="action" intent="idle" label="DISMISS" aria-label="Dismiss" title="Dismiss" onclick={() => commands.dismiss()} />
    </div>
  {/if}
</section>

<style>
  .prp { display: flex; flex-direction: column; }
  .prp--stale { opacity: 0.55; }
  .prp__rows { list-style: none; margin: 0; padding: 0; }
  .prp__refusal {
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
  .prp__head-count {
    padding: 0 5px;
    color: var(--fg-mute);
    font-family: var(--font-mono);
    font-size: 10px;
    border: 1px solid var(--line);
    line-height: 1.4;
  }
</style>
