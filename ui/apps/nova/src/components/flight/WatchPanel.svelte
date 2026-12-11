<script lang="ts">
  // The fleet panel of the flight HUD: every vessel, the most urgent
  // first, each with what happens to it next on a shared time axis.
  //
  // This is the fleet at the depth of a glance: one flat list, quiet
  // vessels folded into a count, so a fleet of forty relays and depots
  // costs one row. The tracking station shows the same list at full
  // depth (components/tracking); both draw it with FleetList from the
  // rows design/fleet.ts builds, so they cannot disagree.

  import { fleetRows, flyVessel, hud, selectVessel } from '../../design/hud.svelte';
  import { DEFAULT_QUERY, filterRows, groupRows } from '../../design/fleet';
  import FleetList from '../fleet/FleetList.svelte';

  const groups = $derived(
    groupRows(filterRows(fleetRows(), { ...DEFAULT_QUERY, groupBy: 'none' }, hud.world?.bodies).rows, 'none'),
  );
  const shownId = $derived(hud.selectedId ?? hud.world?.activeId);
</script>

{#if hud.world && hud.watchOpen}
  <aside class="wp nv nv-panel" aria-label="Fleet">
    <FleetList
      {groups}
      ut={hud.ut}
      {shownId}
      activeId={hud.world.activeId}
      onselect={selectVessel}
      onfly={flyVessel}
    >
      {#snippet heading()}<span class="wp__heading">Fleet</span>{/snippet}
    </FleetList>
  </aside>
{/if}

<style>
  .wp {
    position: fixed;
    top: 44px;
    left: 8px;
    z-index: 55;
    width: 520px;
    /* Stops above the navball and staging cluster in the bottom-left,
       which is about 390 real pixels tall and does not scale. */
    max-height: calc((100vh - 400px) / var(--nv-scale, 1) - 44px);
    display: flex;
    flex-direction: column;
    --fl-strip: 222px;
  }
  .wp__heading { font-size: var(--nv-t-title); font-weight: 700; }
</style>
