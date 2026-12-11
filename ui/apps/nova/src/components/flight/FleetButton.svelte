<script lang="ts">
  // The fleet cell in the top bar: how many vessels, and how many of
  // them want attention. Opens the fleet panel.

  import { hud } from '../../design/hud.svelte';
  import { noticeSeverity } from '../../design/model';
  import StatusMark from '../../ui/StatusMark.svelte';

  const counts = $derived.by(() => {
    const warning = new Set<string>();
    const caution = new Set<string>();
    for (const n of hud.world?.notices ?? []) {
      const s = noticeSeverity(n, hud.ut);
      if (s === 'warning') warning.add(n.vesselId);
      else if (s === 'caution') caution.add(n.vesselId);
    }
    for (const id of warning) caution.delete(id);
    return { warning: warning.size, caution: caution.size };
  });
  const total = $derived(Object.keys(hud.world?.vessels ?? {}).length);
</script>

<button type="button" class="fb" aria-pressed={hud.watchOpen} onclick={() => (hud.watchOpen = !hud.watchOpen)}>
  <span>Fleet</span>
  <span class="fb__n">{total}</span>
  {#if counts.warning > 0}
    <span class="fb__c"><StatusMark level="warning" size={9} />{counts.warning}</span>
  {/if}
  {#if counts.caution > 0}
    <span class="fb__c"><StatusMark level="caution" size={9} />{counts.caution}</span>
  {/if}
</button>

<style>
  .fb {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 10px;
    border: 0;
    border-left: 1px solid var(--nv-rule);
    background: none;
    color: var(--nv-select);
    font: inherit;
    cursor: pointer;
  }
  .fb:hover, .fb[aria-pressed='true'] { background: var(--nv-raise); }
  .fb__n { color: var(--nv-fg); font-weight: 700; }
  .fb__c { display: inline-flex; align-items: center; gap: 3px; color: var(--nv-fg); font-weight: 700; }
</style>
