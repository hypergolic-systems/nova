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
  import VesselPanel from './components/VesselPanel.svelte';
  import TopBar from './components/flight/TopBar.svelte';
  import FleetButton from './components/flight/FleetButton.svelte';
  import Annunciator from './components/flight/Annunciator.svelte';
  import WatchPanel from './components/flight/WatchPanel.svelte';
  import SummaryRack from './components/flight/SummaryRack.svelte';
  import { hud } from './design/hud.svelte';
  import { followVesselPointer } from './design/pointer.svelte';
  import VesselCardLayer from './components/vessel/VesselCardLayer.svelte';
  import { useTimewarp } from './telemetry/use-timewarp.svelte';
  import { useOrbit } from './telemetry/use-orbit.svelte';
  import { fmtMet } from './ui/format';

  // Layout classes (.hud, .navslot, .staging-stack, .navball-cluster)
  // and per-instrument SVG styling come from @dragonglass/instruments/
  // flight.css. Dragonglass's runtime.css no longer ships them (those
  // styles moved out with the stock-UI removal in dragonglass@f1339cc1),
  // so Nova adopts the sheet itself in `flight.ts` via the CSS Module
  // import pattern from docs/mod-ui.md. No CSS import needed here.

  // The map view: a card for the vessel pointed at there. Idle until the
  // mod publishes a hover.
  followVesselPointer();

  const s = useFlightData();
  const ops = useFlightOps();

  const speedVector = $derived(
    s.speedDisplayMode === 'orbit' ? s.orbitalVelocity
    : s.speedDisplayMode === 'target' ? s.targetVelocity
    : s.surfaceVelocity,
  );
  const speed = $derived(speedVector.length());
  // Two data situations. With a world summary (today: the dev fixtures;
  // later: nova-server) the HUD has the fleet, notices and a UT clock.
  // Without one (today: in the game) it has what the mod publishes for
  // the active vessel, and draws the same frame with less in it.
  const tw = useTimewarp();
  const orbit = useOrbit(() => s.vesselId);
  const activeVessel = $derived(hud.world ? hud.world.vessels[hud.world.activeId] : undefined);

  const speedLabel = $derived(
    s.speedDisplayMode === 'orbit' ? 'Orbit'
    : s.speedDisplayMode === 'target' ? 'Target'
    : 'Surface',
  );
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

<VesselCardLayer />

{#if hud.world}
  <SummaryRack />
{:else}
  <VesselPanel />
{/if}
