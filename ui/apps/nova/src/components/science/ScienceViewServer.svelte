<script lang="ts">
  // NEW DATA PATH. The flight Science section from nova-server's
  // VESSEL_SCIENCE (specs/design/science.md SCI-9), titled from
  // VESSEL_STRUCTURE: each thermometer's atmospheric profile with ON / OFF
  // and its layers (aboard, at home), each data storage, and the file on
  // its way home. The switch sends SetExperimentEnabled; it waits, dashed,
  // until the server answers, and a refusal is shown in the server's words.

  import { SessionTopic, VesselScienceTopic, VesselStructureTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useSimClock, useTopic } from '@nova/topic-client/svelte';
  import Subheading from '../common/Subheading.svelte';
  import Chip from '../common/Chip.svelte';
  import ComponentIcon from '../ComponentIcon.svelte';
  import { scienceFromServer, subjectTitle } from './science-model';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const clock = useSimClock();
  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const science = useTopic(VesselScienceTopic, () => vesselId);

  const model = $derived(
    scienceFromServer(science.data && science.data.vessel === vesselId ? science.data : undefined, structure.data, clock.utAt(4)),
  );

  $effect(() => {
    hasContent = model.instruments.length + model.storages.length > 0;
  });

  const commands = useCommands();
  const key = (part: number) => `experiment:${part}`;
  function setEnabled(part: number, experiment: string, enabled: boolean): void {
    void commands.run(key(part), { case: 'setExperimentEnabled', value: { part, experiment, enabled } });
  }
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);

  const pct = (f: number) => `${Math.round(f * 100)}%`;
  function bytes(b: number): string {
    return b >= 10_000 ? `${(b / 1000).toFixed(1)} kB` : `${Math.round(b)} B`;
  }
</script>

<section class="sci" class:sci--stale={science.stale}>
  {#each model.instruments as ins (ins.part)}
    <Subheading title="Atmospheric profile">
      {#snippet summary()}
        <span class="sci__count">{ins.sealed}/{ins.layers.length} sealed</span>
      {/snippet}
      <div class="sci__row">
        <span class="sci__icon"><ComponentIcon kind="thermometer" /></span>
        <span class="sci__name">{ins.title}</span>
        <Chip
          kind="latch"
          intent={ins.enabled ? 'ok' : 'idle'}
          pressed={ins.enabled}
          pending={commands.isPending(key(ins.part))}
          label={ins.enabled ? 'ON' : 'OFF'}
          aria-label={ins.enabled ? 'Switch the profile off' : 'Switch the profile on'}
          title={ins.enabled ? 'Switch off' : 'Switch on: what was begun of this layer starts again'}
          onclick={() => setEnabled(ins.part, ins.experiment, !ins.enabled)}
        />
      </div>
      {#if ins.layers.length === 0}
        <div class="sci__note">{ins.body ? `${ins.body} has no atmosphere to profile` : 'Not over a body'}</div>
      {:else}
        <ul class="sci__layers">
          {#each ins.layers as l (l.name)}
            <li class="sci__layer" class:sci__layer--here={l.here}>
              <span class="sci__lname">{l.name}</span>
              <span class="sci__span">{l.bottomKm.toFixed(0)}–{l.topKm.toFixed(0)} km</span>
              <span class="sci__bar" title="Aboard / at home">
                <span class="sci__bar-home" style:width="{l.archived * 100}%"></span>
                <span class="sci__bar-aboard" style:width="{l.stored * 100}%"></span>
              </span>
              <span class="sci__pct">{pct(Math.max(l.stored, l.archived))}</span>
            </li>
          {/each}
        </ul>
      {/if}
    </Subheading>
  {/each}

  {#if model.storages.length > 0}
    <Subheading title="Data storage">
      {#snippet summary()}
        {#if model.sending}<span class="sci__count">sending {pct(model.sending.fraction)}</span>{/if}
      {/snippet}
      {#each model.storages as st (st.part)}
        <div class="sci__row">
          <span class="sci__icon"><ComponentIcon kind="dataStorage" /></span>
          <span class="sci__name">{st.title}</span>
          <span class="sci__amt">{bytes(st.used)}<em>/{bytes(st.capacity)}</em> · {st.files} {st.files === 1 ? 'file' : 'files'}</span>
        </div>
      {/each}
      {#if model.sending}
        <div class="sci__note">sending {subjectTitle(model.sending.subject)} home</div>
      {/if}
    </Subheading>
  {/if}

  {#if refusal}
    <div class="sci__refusal" role="alert">
      <span>{refusal}</span>
      <Chip kind="action" intent="idle" label="DISMISS" aria-label="Dismiss" title="Dismiss" onclick={() => commands.dismiss()} />
    </div>
  {/if}
</section>

<style>
  .sci { display: flex; flex-direction: column; }
  .sci--stale { opacity: 0.55; }
  .sci :global(.sh ~ .sh) { margin-top: 10px; }
  .sci__row { display: flex; align-items: center; gap: 6px; padding: 5px 10px 5px 14px; font-size: 11px; min-width: 0; }
  .sci__icon { flex: 0 0 auto; width: 12px; height: 12px; color: var(--fg-dim); }
  .sci__name { flex: 1 1 auto; min-width: 0; color: var(--fg); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sci__amt { flex: 0 0 auto; font-variant-numeric: tabular-nums; color: var(--fg); white-space: nowrap; }
  .sci__amt em { font-style: normal; color: var(--fg-mute); }
  .sci__count { font-size: 10px; color: var(--fg-dim); font-variant-numeric: tabular-nums; }
  .sci__note { padding: 0 10px 6px 32px; font-size: 10px; color: var(--fg-dim); }
  .sci__layers { list-style: none; margin: 0; padding: 0 10px 6px 32px; }
  .sci__layer {
    display: grid;
    grid-template-columns: 1fr auto 70px 34px;
    align-items: center;
    gap: 6px;
    padding: 2px 0;
    font-size: 10.5px;
    color: var(--fg-dim);
  }
  .sci__layer--here .sci__lname { color: var(--accent); }
  .sci__span, .sci__pct { font-variant-numeric: tabular-nums; text-align: right; }
  .sci__pct { color: var(--fg); }
  .sci__bar { position: relative; height: 5px; background: rgba(0, 0, 0, 0.4); border: 1px solid var(--line); }
  .sci__bar-home, .sci__bar-aboard { position: absolute; left: 0; top: 0; bottom: 0; }
  .sci__bar-home { background: var(--fg-mute); }
  .sci__bar-aboard { background: var(--gauge, #c3cfdf); }
  .sci__refusal {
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
