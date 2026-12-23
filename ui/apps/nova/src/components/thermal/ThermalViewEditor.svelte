<script lang="ts">
  // NEW DATA PATH, in the editor. The thermal budget of the craft being
  // built, from nova-server's preview on EDITOR_CRAFT (preview.rs;
  // specs/design/thermal.md THERM-9): heat made with everything at full,
  // what the radiators reject, the coolant and the evaporators, and what
  // follows. Rated figures only: no gauges and no controls, as the power
  // section has none here.

  import type { EditorCraft } from '../../staging/editor.svelte';
  import Subheading from '../common/Subheading.svelte';
  import { fmtEta, fmtQty } from '../../util/format';
  import { resourceMeta } from '../resource/resource-codes';
  import { thermalFromPreview } from './thermal-model';

  interface Props {
    craft: Pick<EditorCraft, 'doc'>;
    hasContent?: boolean;
  }
  let { craft, hasContent = $bindable(true) }: Props = $props();

  const budget = $derived(thermalFromPreview(craft));
  $effect(() => {
    hasContent = budget !== undefined;
  });
  const NH3 = resourceMeta('Ammonia');
</script>

{#snippet qty(v: number, unit: string)}
  {@const q = fmtQty(v, unit)}
  <span class="thb__q">{q.text}<em>{q.unit}</em></span>
{/snippet}

{#if budget}
  <section class="thb">
    <Subheading title="Heat made">
      {#snippet summary()}{@render qty(budget.made, 'W')}{/snippet}
    </Subheading>
    <Subheading title="Cooling">
      <ul class="thb__rows">
        <li class="thb__row"><span>Radiators in Kerbin's sunlight</span>{@render qty(budget.rejectedSunlit, 'W')}</li>
        <li class="thb__row"><span>Radiators in shadow</span>{@render qty(budget.rejectedVacuum, 'W')}</li>
        {#if budget.evaporators > 0}
          <li class="thb__row"><span>Evaporators</span>{@render qty(budget.evaporators, 'W')}</li>
        {/if}
        {#if budget.coolantJ > 0}
          <li class="thb__row"><span>Coolant<em style:color={NH3.color}>{' · '}{NH3.code}</em></span>{@render qty(budget.coolantJ, 'J')}</li>
        {/if}
      </ul>
      <div class="thb__fact">
        <span>{budget.short > 0 ? "Beyond the radiators in Kerbin's sunlight" : "Radiators to spare in Kerbin's sunlight"}</span>
        {@render qty(Math.abs(budget.short), 'W')}
      </div>
      {#if budget.lasts !== undefined}
        <div class="thb__fact">
          <span>Coolant alone takes it for</span>
          <span class="thb__q">{budget.coolantJ > 0 ? fmtEta(budget.lasts) : 'no coolant'}</span>
        </div>
      {/if}
      <div class="thb__fact"><span>All figures are for vacuum</span></div>
    </Subheading>
  </section>
{/if}

<style>
  .thb { display: flex; flex-direction: column; }
  .thb :global(.sh ~ .sh) { margin-top: 10px; }
  .thb__rows { list-style: none; margin: 0; padding: 0; }
  .thb__row {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 5px 10px 5px 14px;
    border-top: 1px solid var(--line);
    font-size: 11px;
    color: var(--fg);
  }
  .thb__row:first-child { border-top: 0; }
  .thb__row em { font-style: normal; }
  .thb__q { flex: 0 0 auto; font-variant-numeric: tabular-nums; white-space: nowrap; color: var(--fg); }
  .thb__q em { font-style: normal; font-size: 0.85em; color: var(--fg-mute); margin-left: 2px; }
  .thb__fact {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 3px 10px 3px 14px;
    font-size: 10px;
    color: var(--fg-dim);
  }
</style>
