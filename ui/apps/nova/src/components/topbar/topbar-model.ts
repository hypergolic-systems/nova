// What the flight top bar shows, from whichever source feeds it: the
// server's topics (CLOCK, VESSELS, VESSEL_ORBIT) or the old mod's
// (NovaTimewarp, NovaOrbit, NovaComms). The bar draws a missing cell
// as its dashes.

import type { Clock, OrbitPatch, VesselComms, VesselOrbit, VesselSummary } from '@nova/topic-client/proto';
import type { NovaComms, NovaOrbit, NovaTimewarp } from '../../telemetry/nova-topics';

export interface TopBarModel {
  /** Seconds since launch. */
  missionTime?: number;
  warp?: { rate: number; mode: 'rails' | 'physics' };
  /** Metres above the body's radius, seconds, degrees. `apA` and
   *  `period` are NaN for an orbit that does not come back. */
  orbit?: { body?: string; apA: number; peA: number; period: number; inclinationDeg: number; eccentricity: number };
  comms?: { linkUp: boolean; rateBps: number; maxRateBps: number; snr: number };
}

export function topBarFromLegacy(
  tw: NovaTimewarp | undefined,
  orbit: NovaOrbit | undefined,
  comms: NovaComms | undefined,
): TopBarModel {
  const m: TopBarModel = {};
  if (orbit) {
    m.missionTime = orbit.missionTime;
    m.orbit = {
      body: orbit.bodyName,
      apA: orbit.apA,
      peA: orbit.peA,
      period: orbit.period,
      inclinationDeg: orbit.inclination,
      eccentricity: orbit.eccentricity,
    };
  }
  if (tw) m.warp = { rate: tw.rate, mode: tw.mode };
  if (comms) {
    m.comms = {
      linkUp: comms.hasPathToKsc,
      rateBps: comms.linkRateBps,
      maxRateBps: comms.linkMaxRateBps,
      snr: comms.linkSnr,
    };
  }
  return m;
}

const PHYSICS_RATES = [2, 3, 4];

/** The patch the vessel is on at `ut`: the last one that has started. */
function patchAt(patches: readonly OrbitPatch[], ut: number): OrbitPatch | undefined {
  let at = patches[0];
  if (Number.isFinite(ut)) for (const p of patches) if (p.startUt <= ut) at = p;
  return at;
}

export function topBarFromServer(
  clock: Pick<Clock, 'ut' | 'rate' | 'paused'>,
  vessel: VesselSummary | undefined,
  orbit: VesselOrbit | undefined,
  comms?: VesselComms,
): TopBarModel {
  const m: TopBarModel = {};
  if (vessel && Number.isFinite(clock.ut)) m.missionTime = clock.ut - vessel.launchedUt;
  // The clock does not say rails or physics; only physics warp has rates 2, 3 and 4.
  if (Number.isFinite(clock.rate)) {
    m.warp = { rate: clock.rate, mode: PHYSICS_RATES.includes(clock.rate) ? 'physics' : 'rails' };
  }
  // An orbit frame of another vessel (the one flown before a switch) is not this one's.
  const mine = orbit && (!vessel || orbit.vessel === vessel.id) ? orbit : undefined;
  const patch = mine ? patchAt(mine.patches, clock.ut) : undefined;
  if (patch) {
    m.orbit = {
      body: vessel?.bodyName || undefined,
      apA: patch.apoapsis ?? NaN,
      peA: patch.periapsis,
      period: patch.period ?? NaN,
      inclinationDeg: ((patch.elements?.inclination ?? NaN) * 180) / Math.PI,
      eccentricity: patch.elements?.eccentricity ?? NaN,
    };
  }
  const myComms = comms && (!vessel || comms.vessel === vessel.id) ? comms : undefined;
  if (myComms && myComms.antennas.length > 0) {
    m.comms = {
      linkUp: myComms.hasPath,
      rateBps: myComms.linkRateBps,
      maxRateBps: myComms.linkMaxRateBps,
      snr: myComms.linkSnr,
    };
  }
  return m;
}
