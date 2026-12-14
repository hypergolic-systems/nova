<script lang="ts">
  import { useFlightData, useFlightOps } from '@dragonglass/telemetry/svelte';
  import {
    Navball,
    CurvedTape,
    NavballIndicator,
    Propulsion,
    StagingStack,
    formatSurfaceSpeed,
    formatAltitude,
    SPEED_SCALE,
    ALTITUDE_SCALE,
  } from '@dragonglass/instruments';
  import SideRack from './components/SideRack.svelte';
  import TopBar from './components/flight/TopBar.svelte';
  import FleetButton from './components/flight/FleetButton.svelte';
  import Annunciator from './components/flight/Annunciator.svelte';
  import WatchPanel from './components/flight/WatchPanel.svelte';
  import VesselView from './components/vessel/VesselView.svelte';
  import VesselViewLayer from './components/vessel/VesselViewLayer.svelte';
  import { commandKey, flyVessel, hud, isRemote, selectVessel, shownVessel } from './design/hud.svelte';
  import type { Rect } from './design/model';
  import { followVesselPointer } from './design/pointer.svelte';
  import { useTimewarp } from './telemetry/use-timewarp.svelte';
  import { useOrbit } from './telemetry/use-orbit.svelte';
  import Button from './ui/Button.svelte';
  import { fmtMet } from './ui/format';
  import { useLegacyVesselModel } from './vessel/adapters/legacy.svelte';
  import { useWorldVesselModel } from './vessel/adapters/world.svelte';

  // Layout classes (.hud, .navslot, .staging-stack, .navball-cluster)
  // and per-instrument SVG styling come from @dragonglass/instruments/
  // flight.css. Dragonglass's runtime.css no longer ships them (those
  // styles moved out with the stock-UI removal in dragonglass@f1339cc1),
  // so Nova adopts the sheet itself in `flight.ts` via the CSS Module
  // import pattern from docs/mod-ui.md. No CSS import needed here.

  // The map view: the vessel view for the vessel pointed at there. Idle
  // until the mod publishes a hover.
  followVesselPointer();

  const s = useFlightData();
  const ops = useFlightOps();

  const speedVector = $derived(
    s.speedDisplayMode === 'orbit' ? s.orbitalVelocity
    : s.speedDisplayMode === 'target' ? s.targetVelocity
    : s.surfaceVelocity,
  );
  const speed = $derived(speedVector.length());
  // Two data situations, one rack. With a fleet state (today: the dev
  // fixtures; later: nova-server) the HUD has the fleet, notices and a UT
  // clock, and the rack shows any vessel of it. Without one (today: in
  // the game) the rack shows the vessel being flown from what the mod
  // publishes. Both are the same VesselView; only the adapter differs.
  const tw = useTimewarp();
  const orbit = useOrbit(() => s.vesselId);
  const activeVessel = $derived(hud.world ? hud.world.vessels[hud.world.activeId] : undefined);
  const shownId = $derived(hud.world ? shownVessel()?.id : undefined);
  const fromWorld = useWorldVesselModel(() => shownId, { detail: () => true });
  const fromMod = useLegacyVesselModel(() => (hud.world ? undefined : s.vesselId || undefined));
  const model = $derived(fromWorld.current ?? fromMod.current);
  const remote = $derived(isRemote());

  const speedLabel = $derived(
    s.speedDisplayMode === 'orbit' ? 'Orbit'
    : s.speedDisplayMode === 'target' ? 'Target'
    : 'Surface',
  );

  /** What is already on the flight screen, as furniture a map-view card
   *  must not cover: the rack, the time bar, the annunciator, the fleet
   *  panel, and Dragonglass's staging stack and navball. Panels are 92%
   *  opaque, so one over another shows both. Read when a card is placed. */
  const FURNITURE = 'aside.sr, .tb, .an, .wp, .staging-stack, .navball-cluster';
  function furniture(): Rect[] {
    const out: Rect[] = [];
    for (const el of document.querySelectorAll(FURNITURE)) {
      const r = el.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) out.push({ x: r.left, y: r.top, w: r.width, h: r.height });
    }
    return out;
  }
</script>

{#if hud.world}
  <TopBar
    ut={hud.ut}
    rate={hud.rate}
    paused={hud.paused}
    met={activeVessel ? fmtMet(hud.ut - activeVessel.launchedUt) : undefined}
  >
    <FleetButton />
  </TopBar>
  <Annunciator />
  <WatchPanel />
{:else if s.vesselId}
  <TopBar
    rate={tw.current?.rate ?? 1}
    physicsWarp={tw.current?.mode === 'physics'}
    met={orbit.current ? fmtMet(orbit.current.missionTime) : undefined}
  />
{/if}

<div class="hud hud--navball-only">
  <div class="navslot navslot--bottom-left">
    <div class="staging-stack">
      <Propulsion />
      <StagingStack />
    </div>
    <div class="navball-cluster">
      <Navball />
      <CurvedTape
        side="left"
        value={speed}
        modeLabel={speedLabel}
        scale={SPEED_SCALE}
        formatReadout={formatSurfaceSpeed}
      />
      <CurvedTape
        side="right"
        value={s.altitudeAsl}
        modeLabel="Alt"
        scale={ALTITUDE_SCALE}
        formatReadout={formatAltitude}
      />
      <NavballIndicator
        kind="rcs"
        active={s.rcs}
        onclick={() => ops.setRcs(!s.rcs)}
      />
      <NavballIndicator
        kind="sas"
        active={s.sas}
        onclick={() => ops.setSas(!s.sas)}
      />
    </div>
  </div>
</div>

<!-- Map view: a glance at the vessel pointed at, a summary of the one
     selected there. The rack keeps the full view. -->
<VesselViewLayer dock="summary" avoid={furniture} exclude={shownId} />

{#if model}
  <SideRack>
    <VesselView {model} depth="full">
      {#snippet banner()}
        {#if remote}
          <div class="remote">
            <span class="remote__text">You are flying {activeVessel?.name}.</span>
            <Button label="Back" onclick={() => selectVessel(null)} />
            <Button
              primary
              label="Fly this"
              pending={!!hud.pending[commandKey({ op: 'fly', vessel: model.vessel.id })]}
              onclick={() => flyVessel(model.vessel.id)}
            />
          </div>
        {/if}
      {/snippet}
    </VesselView>
  </SideRack>
{/if}

<style>
  .remote {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 6px;
    padding: 5px 0 0;
    border-top: 1px solid var(--nv-rule);
  }
  .remote__text { flex: 1 1 auto; min-width: 0; color: var(--nv-fg-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
</style>
