<script lang="ts">
  // PARKED (2026-12-10). A full replacement for the tracking station:
  // mission control for the whole programme. Not shipped: no scene entry
  // imports it. What ships is the hover card over the stock tracking
  // station (components/tracking). Runs in `vite dev` as
  // ?scene=mission-control; docs/ui-design.md §15 has the design and what
  // it would take.
  //
  //
  //   ┌────────────────────────────────────────────────────────────────────┐
  //   │[UT │ warp │ Space centre]      [▲ annunciator]                     │
  //   │┌ Fleet ───────────────┐                        ┌ rack ───────────┐ │
  //   ││ search, scope, groups │                        │ selected vessel  │ │
  //   ││ ⌄ Kerbin 12   ■1      │      the game's map    │ Fly Rename …     │ │
  //   ││   rows on a time axis │                        │ tiles, horizon,  │ │
  //   ││ › Duna 6      ▲1      │                        │ sections         │ │
  //   ││ …                     │ ┌ Time ──────────────┐ │                  │ │
  //   │└───────────────────────┘ └────────────────────┘ └──────────────────┘ │
  //   └────────────────────────────────────────────────────────────────────┘
  //
  // Three panels, one question each. Left: where is everything. Bottom:
  // when does it happen, and take me there. Right: what is this one
  // doing, and what can I do with it. The middle is the game's map and
  // Nova draws nothing on it.
  //
  // Data is the same state the flight HUD draws (design/hud.svelte.ts).
  // With a fixture world installed (vite dev) that is the fixtures; with
  // none, it is whatever nova-server serves, mirrored by the adapter.

  import { hud, sendFleet } from '../../design/hud.svelte';
  import { useServerWorld } from '../../design/server-world.svelte';
  import Annunciator from '../flight/Annunciator.svelte';
  import SummaryRack from '../flight/SummaryRack.svelte';
  import TopBar from '../flight/TopBar.svelte';
  import FleetPanel from './FleetPanel.svelte';
  import TimeDeck from './TimeDeck.svelte';
  import VesselActions from './VesselActions.svelte';

  if (hud.world === null || hud.source === 'server') useServerWorld();

  const leaveOff = $derived(hud.unavailable.requestScene);
</script>

{#if hud.world}
  <TopBar ut={hud.ut} rate={hud.rate} paused={hud.paused}>
    <button
      type="button"
      class="ts__leave"
      title={leaveOff ?? 'Back to the space centre'}
      disabled={!!leaveOff}
      onclick={() => sendFleet({ op: 'requestScene', scene: 'spaceCenter' }).catch(() => {})}
    >
      Space centre
    </button>
  </TopBar>
  <Annunciator />
  <FleetPanel />
  <TimeDeck />
  <SummaryRack storageKey="nova.tracking.rack" alarms>
    {#snippet actions(vessel)}
      <VesselActions {vessel} />
    {/snippet}
  </SummaryRack>
{/if}

<style>
  .ts__leave {
    padding: 0 10px;
    border: 0;
    border-left: 1px solid var(--nv-rule);
    background: none;
    color: var(--nv-select);
    font: inherit;
    cursor: pointer;
  }
  .ts__leave:hover:not(:disabled) { background: var(--nv-raise); }
  .ts__leave:disabled { opacity: 0.4; cursor: default; }
</style>
