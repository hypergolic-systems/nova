<script lang="ts">
  // PARKED (2026-12-10). A full replacement for the tracking station:
  // mission control for the whole programme. Not shipped: no scene entry
  // imports it. What ships is the vessel view over the stock tracking
  // station (components/tracking). Runs in `vite dev` as
  // ?scene=mission-control; specs/ui-design.md §15 has the design and what
  // it would take.
  //
  //
  //   ┌────────────────────────────────────────────────────────────────────┐
  //   │[UT │ warp │ Space centre]      [▲ annunciator]                     │
  //   │┌ Fleet ───────────────┐                        ┌ rack ───────────┐ │
  //   ││ search, scope, groups │                        │ selected vessel  │ │
  //   ││ ⌄ Kerbin 12   ■1      │      the game's map    │ Fly Rename …     │ │
  //   ││   rows on a time axis │                        │ the vessel view  │ │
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

  import { commandKey, hud, sendFleet, shownVessel } from '../../design/hud.svelte';
  import type { Notice } from '../../design/model';
  import { useServerWorld } from '../../design/server-world.svelte';
  import Button from '../../ui/Button.svelte';
  import { useWorldVesselModel } from '../../vessel/adapters/world.svelte';
  import SideRack from '../SideRack.svelte';
  import Annunciator from '../flight/Annunciator.svelte';
  import TopBar from '../flight/TopBar.svelte';
  import VesselView from '../vessel/VesselView.svelte';
  import FleetPanel from './FleetPanel.svelte';
  import TimeDeck from './TimeDeck.svelte';
  import VesselActions from './VesselActions.svelte';

  if (hud.world === null || hud.source === 'server') useServerWorld();

  const leaveOff = $derived(hud.unavailable.requestScene);

  // The selected vessel: the one vessel view, in full, with what this
  // scene adds to it (the fleet actions, and an alarm on each notice).
  const selected = useWorldVesselModel(() => shownVessel()?.id, { detail: () => true });

  function toggleAlarm(n: Notice): void {
    sendFleet({ op: 'setAlarm', notice: n.id, on: !n.alarm }).catch(() => {});
  }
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
  {#if selected.current}
    {@const model = selected.current}
    <SideRack storageKey="nova.tracking.rack">
      <VesselView {model} depth="full" storageKey="nova.tracking.rack.open">
        {#snippet banner()}
          <VesselActions vessel={model.vessel} />
        {/snippet}
        {#snippet noticeAction(n)}
          {#if n.ut !== null && n.ut > hud.ut}
            <Button
              engaged={!!n.alarm}
              pending={!!hud.pending[commandKey({ op: 'setAlarm', notice: n.id })]}
              disabled={!!hud.unavailable.setAlarm}
              title={hud.unavailable.setAlarm ?? (n.alarm ? 'Alarm set: warp stops for this. Click to clear.' : 'Set an alarm: warp will stop for this')}
              onclick={() => toggleAlarm(n)}
            >
              <svg viewBox="0 0 10 10" width="9" height="9" aria-label={n.alarm ? 'Alarm set' : 'Set alarm'}>
                <path d="M5 1 C3.2 1 2.4 2.4 2.4 4 L2.4 6 L1.3 7.4 L8.7 7.4 L7.6 6 L7.6 4 C7.6 2.4 6.8 1 5 1 Z" fill={n.alarm ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="1" />
                <path d="M4 8.6 h2" stroke="currentColor" stroke-width="1.2" />
              </svg>
            </Button>
          {/if}
        {/snippet}
      </VesselView>
    </SideRack>
  {/if}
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
