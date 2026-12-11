<script lang="ts">
  // The few drawings that sit beside the shared rows, each where its
  // subsystem's section puts it. One place decides which component
  // draws which instrument, so a section never imports one by name.
  //
  //   reactor        core temperature and the throttle the player drags
  //   atmosphere     the layer diagram and temperature plot of a profile
  //   long-term      the year ring of a long-term study
  //   goo            the sample chamber
  //   tank-loadout   editor: what each tank is filled with
  //   staging        editor: Dragonglass's staging stack

  import { StagingStack } from '@dragonglass/instruments';
  import Facts from '../../../ui/Facts.svelte';
  import type { Instrument } from '../../../vessel/view-model';
  import TankLoadout from '../../editor/TanksView.svelte';
  import AtmProfileIndicator from '../../science/AtmProfileIndicator.svelte';
  import AtmTempPlot from '../../science/AtmTempPlot.svelte';
  import LtsOrbitIndicator from '../../science/LtsOrbitIndicator.svelte';
  import MysteryGooChamber from '../../science/MysteryGooChamber.svelte';
  import ReactorInstrument from './ReactorInstrument.svelte';

  interface Props {
    instruments: Instrument[];
    oncontrol: (controlId: string, value?: number) => void;
  }
  let { instruments, oncontrol }: Props = $props();
</script>

{#each instruments as inst (inst.id)}
  {#if inst.kind === 'reactor'}
    <ReactorInstrument title={inst.title} reading={inst.reading} facts={inst.facts} onthrottle={(f) => oncontrol(inst.throttleControl, f)} />
  {:else if inst.kind === 'atmosphere' || inst.kind === 'long-term'}
    <div class="xi">
      <div class="xi__title">{inst.title}</div>
      <div class="xi__viz">
        {#if inst.kind === 'atmosphere'}
          <AtmProfileIndicator state={inst.state} />
          <AtmTempPlot atm={inst.state} />
        {:else}
          <LtsOrbitIndicator state={inst.state} />
        {/if}
      </div>
      {#if inst.facts.length > 0}<Facts facts={inst.facts} />{/if}
    </div>
  {:else if inst.kind === 'goo'}
    <ul class="xi__list">
      <MysteryGooChamber partId={inst.partId} title={inst.title} goo={inst.goo} onToggle={() => oncontrol(inst.coverControl)} />
    </ul>
  {:else if inst.kind === 'tank-loadout'}
    <TankLoadout focusPartId={inst.focusPartId} />
  {:else if inst.kind === 'staging'}
    <!-- StagingStack authors at its own size and left-aligns. -->
    <div class="xi__staging"><StagingStack /></div>
  {/if}
{/each}

<style>
  .xi { display: flex; flex-direction: column; gap: 4px; }
  .xi__title { color: var(--nv-fg-2); line-height: var(--nv-row); border-bottom: 1px solid var(--nv-rule); }
  .xi__viz { display: flex; align-items: flex-start; gap: 8px; }
  .xi__list { list-style: none; margin: 0; padding: 0; }
  .xi__staging { display: flex; justify-content: flex-start; }
</style>
