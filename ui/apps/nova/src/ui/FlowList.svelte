<script lang="ts">
  // Producers or consumers, grouped. A group opens to its members; a
  // member that is not doing its job is named in the group row's note, so
  // the exception is visible without opening anything.

  import type { Flow } from '../design/model';
  import UnitRow from './UnitRow.svelte';
  import { fmtQty } from './format';

  interface Props {
    flow: Flow;
    /** Draw the total as a bar on this scale (shared by supply and demand
     *  so the two can be compared by length). */
    scale?: number;
    /** What this side could reach: drawn as the track behind the bar. */
    capacity?: number;
    /** The other side's total. The part of a demand that supply does not
     *  cover is hatched; the part it does cover is solid. */
    against?: number;
    /** The label of the flow this one is compared with. Both heads give
     *  their label the width of the longer, so the two bars start at the
     *  same place and their lengths can be compared. */
    peer?: string;
    oncontrol?: (controlId: string) => void;
    /** Pointer over a row (its unit id), or off it (null). */
    onhover?: (unitId: string | null) => void;
    /** Simulation time, for levels under rows. */
    ut?: number;
  }
  let { flow, scale, capacity, against, peer, oncontrol, onhover, ut = 0 }: Props = $props();

  const PAGE = 8;
  let open = $state<Record<string, boolean>>({});
  let shown = $state<Record<string, number>>({});

  const total = $derived(flow.units.reduce((a, u) => a + u.value, 0));
  const q = $derived(fmtQty(total, flow.unit));
  const covered = $derived(against !== undefined && total > against * 1.0001 ? against : total);
  // Faults first, then by size: what matters floats to the top.
  const units = $derived(
    flow.ordered ? flow.units : [...flow.units].sort((a, b) => Number(b.state === 'fault') - Number(a.state === 'fault') || b.value - a.value),
  );
</script>

<div class="fl">
  <div class="fl__head">
    <span class="fl__label">
      <span>{flow.label}</span>
      {#if peer}<span class="fl__sizer" aria-hidden="true">{peer}</span>{/if}
    </span>
    {#if scale}
      <span class="fl__track">
        {#if capacity}<span class="fl__cap" style:width="{(capacity / scale) * 100}%"></span>{/if}
        <span class="fl__bar" style:width="{(covered / scale) * 100}%"></span>
        {#if total > covered}
          <span
            class="fl__bar fl__bar--short"
            style:left="{(covered / scale) * 100}%"
            style:width="{((total - covered) / scale) * 100}%"
          ></span>
        {/if}
      </span>
    {/if}
    {#if flow.unit !== ''}
      <span class="fl__total">{q.text}<span class="nv-unit"> {q.unit}</span></span>
    {/if}
  </div>
  {#each units as u (u.id)}
    {@const expandable = (u.children?.length ?? 0) > 1}
    <UnitRow
      unit={u}
      flowUnit={flow.unit}
      open={expandable ? !!open[u.id] : undefined}
      ontoggle={() => (open[u.id] = !open[u.id])}
      {ut}
      {oncontrol}
      onenter={onhover ? () => onhover(u.id) : undefined}
      onleave={onhover ? () => onhover(null) : undefined}
    />
    {#if expandable && open[u.id]}
      {@const all = [...u.children!].sort((a, b) => Number(b.state === 'fault') - Number(a.state === 'fault'))}
      {@const n = shown[u.id] ?? PAGE}
      <div class="fl__members">
        {#each all.slice(0, n) as c (c.id)}
          <UnitRow
            unit={c}
            flowUnit={flow.unit}
            member
            {ut}
            {oncontrol}
            onenter={onhover ? () => onhover(c.id) : undefined}
            onleave={onhover ? () => onhover(null) : undefined}
          />
        {/each}
        {#if all.length > n}
          <button type="button" class="fl__more" onclick={() => (shown[u.id] = all.length)}>Show all {all.length}</button>
        {/if}
      </div>
    {/if}
  {/each}
</div>

<style>
  .fl { display: flex; flex-direction: column; }
  .fl__head {
    display: grid;
    grid-template-columns: minmax(52px, auto) 1fr auto;
    column-gap: 6px;
    align-items: center;
    min-height: var(--nv-row);
    border-bottom: 1px solid var(--nv-rule);
    margin-bottom: 2px;
  }
  .fl__label { display: inline-grid; color: var(--nv-fg-2); white-space: nowrap; }
  .fl__label > span { grid-area: 1 / 1; }
  .fl__sizer { visibility: hidden; }
  .fl__total { grid-column: 3; font-weight: 700; text-align: right; }
  .fl__track { position: relative; height: 8px; }
  .fl__cap { position: absolute; left: 0; top: 0; bottom: 0; background: var(--nv-well); }
  .fl__bar { position: absolute; left: 0; top: 0; bottom: 0; background: var(--nv-fg); }
  /* Demand above supply is not a fault by itself (a battery may be
     covering it), so the uncovered part is hatched, not amber. */
  .fl__bar--short { background: repeating-linear-gradient(135deg, var(--nv-fg) 0 3px, transparent 3px 5px); }
  .fl__members { display: flex; flex-direction: column; margin: 0 0 var(--nv-s1) 3px; border-left: 1px solid var(--nv-rule-strong); }
  .fl__more {
    align-self: flex-start;
    margin: 2px 0 2px 10px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--nv-select);
    font: inherit;
    font-size: var(--nv-t-micro);
    cursor: pointer;
  }
  .fl__more:hover { text-decoration: underline; }
</style>
