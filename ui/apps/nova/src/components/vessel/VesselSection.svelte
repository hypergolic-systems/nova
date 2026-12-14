<script lang="ts">
  // The inside of any subsystem section. Every subsystem is the same
  // things in the same order: what is stored, who supplies and who
  // demands (drawn on one scale when both exist), the loose facts, and
  // then any instrument the subsystem has. A section that lacks one of
  // them skips it. What needs action is not repeated here: the section
  // header says it, and the flagged row is coloured.

  import { onDestroy } from 'svelte';
  import { noticeSeverity, type Notice, type Severity, type Store, type Subsystem } from '../../design/model';
  import Facts from '../../ui/Facts.svelte';
  import FlowList from '../../ui/FlowList.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import Button from '../../ui/Button.svelte';
  import StoreList from '../../ui/StoreList.svelte';
  import type { SectionExtras } from '../../vessel/view-model';
  import Instruments from './instruments/Instruments.svelte';

  interface Props {
    subsystem: Subsystem;
    /** This subsystem's notices. */
    notices: Notice[];
    ut: number;
    extras?: SectionExtras;
    /** A craft in the editor: nothing flows, so no rate or time columns. */
    design?: boolean;
    oncontrol: (controlId: string, value?: number) => void;
    onhighlight: (partIds: string[]) => void;
  }
  let { subsystem, notices, ut, extras, design = false, oncontrol, onhighlight }: Props = $props();

  function severityOf(store: Store): Severity {
    if (store.severity === 'warning') return 'warning';
    let w: Severity = store.severity === 'caution' ? 'caution' : 'nominal';
    for (const n of notices) {
      if (n.ref !== store.id) continue;
      const s = noticeSeverity(n, ut);
      if (s === 'warning') return s;
      if (s === 'caution') w = s;
    }
    return w;
  }

  // Supply first, then demand: when the source says what supply could
  // reach, the two share one scale and the longer bar is the larger.
  const balanced = $derived(subsystem.flows.length >= 2 && subsystem.supplyCapacity !== undefined);
  const total = (i: number): number => subsystem.flows[i].units.reduce((a, u) => a + u.value, 0);
  const scale = $derived(balanced ? Math.max(subsystem.supplyCapacity ?? 0, total(0), total(1)) : 0);

  const parts = $derived(extras?.parts);
  const light = (rowId: string | null): void => onhighlight(rowId && parts ? (parts[rowId] ?? []) : []);
  // A section closed under the pointer must not leave its parts lit.
  onDestroy(() => onhighlight([]));
</script>

<div class="vs" class:vs--stale={extras?.stale}>
  {#if extras?.stale}
    <div class="vs__stale">Connection lost. Levels are as last reported.</div>
  {/if}
  {#if subsystem.stores.length > 0}
    <StoreList
      stores={subsystem.stores}
      {ut}
      {severityOf}
      captions={design ? 'amount' : true}
      actions={extras?.storeActions}
      {oncontrol}
      onrowenter={parts ? (s) => light(s.id) : undefined}
      onrowleave={parts ? () => light(null) : undefined}
    />
  {/if}
  {#each subsystem.flows as flow, i (flow.label)}
    <FlowList
      {flow}
      scale={balanced && i < 2 ? scale : undefined}
      capacity={balanced && i === 0 ? subsystem.supplyCapacity : undefined}
      against={balanced && i === 1 ? total(0) : undefined}
      peer={balanced && i < 2 ? subsystem.flows[1 - i].label : undefined}
      {ut}
      {oncontrol}
      onhover={parts ? light : undefined}
    />
  {/each}
  {#if extras?.refusal}
    <div class="vs__refusal">
      <Refusal message={extras.refusal.message} />
      <Button label="Dismiss" onclick={extras.refusal.dismiss} />
    </div>
  {/if}
  {#if subsystem.facts.length > 0}
    <Facts facts={subsystem.facts} />
  {/if}
  {#if extras?.instruments?.length}
    <Instruments instruments={extras.instruments} {oncontrol} />
  {/if}
</div>

<style>
  .vs { display: flex; flex-direction: column; gap: var(--nv-s2); }
  /* Stale: the numbers are not advancing. Dim them and say why. */
  .vs--stale :global(.sl) { opacity: 0.55; }
  .vs__stale { color: var(--nv-caution); }
  .vs__refusal { display: flex; align-items: flex-start; gap: var(--nv-s2); }
  .vs__refusal :global(.rf) { flex: 1 1 auto; }
</style>
