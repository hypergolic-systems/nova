<script lang="ts">
  import { onDestroy } from 'svelte';
  import { useFlightData, useFlightOps, useStageOps } from '@dragonglass/telemetry/svelte';
  import {
    Navball,
    CurvedTape,
    NavballIndicator,
    formatSurfaceSpeed,
    formatAltitude,
    SPEED_SCALE,
    ALTITUDE_SCALE,
  } from '@dragonglass/instruments';
  import VesselPanel from './components/VesselPanel.svelte';
  import FlightTopBar from './components/FlightTopBar.svelte';
  import StagerDock from './components/staging/StagerDock.svelte';
  import StagingStack from './components/staging/StagingStack.svelte';
  import PropulsionReadout from './components/staging/PropulsionReadout.svelte';
  import { useVesselStaging } from './staging/flight.svelte';
  import { useControlLamps } from './control/flight.svelte';

  // Layout classes (.hud, .navslot, .navball-cluster)
  // and per-instrument SVG styling come from @dragonglass/instruments/
  // flight.css. Dragonglass's runtime.css no longer ships them (those
  // styles moved out with the stock-UI removal in dragonglass@f1339cc1),
  // so Nova adopts the sheet itself in `flight.ts` via the CSS Module
  // import pattern from docs/mod-ui.md. No CSS import needed here.

  const s = useFlightData();
  const ops = useFlightOps();

  // The SAS and RCS lamps: nova-server's VESSEL_CONTROL where it is the
  // source, Dragonglass's flight state and ops otherwise (CTL-11).
  const lamps = useControlLamps({
    get sas() { return s.sas; },
    get rcs() { return s.rcs; },
    setSas: (on) => ops.setSas(on),
    setRcs: (on) => ops.setRcs(on),
  });

  // Nova's staging stack, live: the flown vessel's stages still to fire,
  // from nova-server (STAGE-40, STAGE-41), at the right edge under the
  // rack where stock's stager is (STAGE-63), capped to the next stage and
  // the two after it (STAGE-64). A stage's parts are lit through
  // Dragonglass's stage topic by the server's part ids, which are KSP's
  // `persistentId` (Nova.Client writes them).
  const stageOps = useStageOps();
  onDestroy(() => stageOps.setHighlightParts([]));
  const staging = useVesselStaging({ highlight: (ids) => stageOps.setHighlightParts(ids.map(String)) });

  const speedVector = $derived(
    s.speedDisplayMode === 'orbit' ? s.orbitalVelocity
    : s.speedDisplayMode === 'target' ? s.targetVelocity
    : s.surfaceVelocity,
  );
  const speed = $derived(speedVector.length());
  const speedLabel = $derived(
    s.speedDisplayMode === 'orbit' ? 'ORBIT'
    : s.speedDisplayMode === 'target' ? 'TARGET'
    : 'SURFACE',
  );
</script>

<FlightTopBar />

<div class="hud hud--navball-only">
  <div class="navslot navslot--bottom-left">
    <PropulsionReadout model={staging.staging} />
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
        modeLabel="ALT"
        scale={ALTITUDE_SCALE}
        formatReadout={formatAltitude}
      />
      <NavballIndicator
        kind="rcs"
        active={lamps.rcs}
        onclick={() => lamps.toggleRcs()}
      />
      <NavballIndicator
        kind="sas"
        active={lamps.sas}
        onclick={() => lamps.toggleSas()}
      />
    </div>
  </div>
</div>

<VesselPanel />

<StagerDock>
  <StagingStack model={staging.staging} ops={staging.ops} cap={{ count: 3, storageKey: 'nova.flight.stager.expanded' }} />
</StagerDock>
