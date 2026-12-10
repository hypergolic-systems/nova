<script lang="ts">
  // The inside of any subsystem section. Every subsystem is the same
  // three things in the same order: what is stored, who produces and
  // consumes (supply and demand drawn on one scale), and the loose
  // facts. What needs action is not repeated here: the section header
  // says it, and the flagged row is coloured. A section that lacks one of them simply skips it.

  import { hud, sendControl } from '../../design/hud.svelte';
  import { noticeSeverity, type Notice, type Severity, type Store, type Subsystem } from '../../design/model';
  import Facts from '../../ui/Facts.svelte';
  import FlowList from '../../ui/FlowList.svelte';
  import StoreList from '../../ui/StoreList.svelte';

  interface Props {
    vesselId: string;
    subsystem: Subsystem;
    notices: Notice[];
  }
  let { vesselId, subsystem, notices }: Props = $props();

  function severityOf(store: Store): Severity {
    let w: Severity = 'nominal';
    for (const n of notices) {
      if (n.ref !== store.id) continue;
      const s = noticeSeverity(n, hud.ut);
      if (s === 'warning') return s;
      if (s === 'caution') w = s;
    }
    return w;
  }

  const balanced = $derived(subsystem.flows.length === 2 && subsystem.supplyCapacity !== undefined);
  const total = (i: number): number => subsystem.flows[i].units.reduce((a, u) => a + u.value, 0);
  // Supply and demand share one scale, so the longer bar is the larger.
  const scale = $derived(balanced ? Math.max(subsystem.supplyCapacity ?? 0, total(0), total(1)) : 0);
</script>

<div class="sb">
  {#if subsystem.stores.length > 0}
    <StoreList stores={subsystem.stores} ut={hud.ut} {severityOf} />
  {/if}
  {#each subsystem.flows as flow, i (flow.label)}
    <FlowList
      {flow}
      scale={balanced ? scale : undefined}
      capacity={balanced && i === 0 ? subsystem.supplyCapacity : undefined}
      against={balanced && i === 1 ? total(0) : undefined}
      oncontrol={(id) => sendControl(vesselId, id)}
    />
  {/each}
  {#if subsystem.facts.length > 0}
    <Facts facts={subsystem.facts} />
  {/if}
</div>

<style>
  .sb { display: flex; flex-direction: column; gap: var(--nv-s2); }
</style>
