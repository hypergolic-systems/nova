// What the flight top bar shows, from whichever source feeds it: the
// server's topics (CLOCK, VESSELS, VESSEL_ORBIT) or the old mod's
// (NovaTimewarp, NovaOrbit, NovaComms). The bar draws a missing cell
// as its dashes.

import { Situation, type Clock, type OrbitPatch, type VesselComms, type VesselOrbit, type VesselSummary } from '@nova/topic-client/proto';
import type { NovaComms, NovaOrbit, NovaTimewarp } from '../../telemetry/nova-topics';

export interface TopBarModel {
  /** Seconds since launch. */
  missionTime?: number;
  warp?: { rate: number; mode: 'rails' | 'physics' };
  /** Metres above the body's radius, seconds, degrees. `apA` and
   *  `period` are NaN for an orbit that does not come back. */
  orbit?: { body?: string; apA: number; peA: number; period: number; inclinationDeg: number; eccentricity: number };
  /** What the server says of the link; undefined until it has said. */
  comms?: {
    linkUp: boolean; rateBps: number; maxRateBps: number; snr: number;
    /** Where the path goes ("KSC", "KSC (via Relay 1)"); '' with no path. */
    peer?: string;
    /** The vessel carries no antenna, so it has no link. */
    noAntenna?: boolean;
  };
  /** Where the vessel is, in the bar's words ("ORBITING", "LANDED"). */
  situation?: string;
}

const SITUATIONS: Record<number, string> = {
  [Situation.PRELAUNCH]: 'PRE-LAUNCH',
  [Situation.LANDED]: 'LANDED',
  [Situation.SPLASHED]: 'SPLASHED',
  [Situation.FLYING]: 'FLYING',
  [Situation.SUB_ORBITAL]: 'SUB-ORBITAL',
  [Situation.ORBITING]: 'ORBITING',
  [Situation.ESCAPING]: 'ESCAPING',
};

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
  /** The comms topic's state: 'absent' is a vessel with no antenna. */
  commsStatus?: 'pending' | 'live' | 'absent',
): TopBarModel {
  const m: TopBarModel = {};
  if (vessel) m.situation = SITUATIONS[vessel.situation];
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
  // The link is what the server says (COMM-16). A vessel with no antenna
  // has no link, which is said, not left blank; before the server has
  // said anything the bar shows dashes, never DARK.
  const myComms = comms && (!vessel || comms.vessel === vessel.id) ? comms : undefined;
  if (myComms && myComms.antennas.length > 0) {
    m.comms = {
      linkUp: myComms.hasPath,
      rateBps: myComms.linkRateBps,
      maxRateBps: myComms.linkMaxRateBps,
      snr: myComms.linkSnr,
      peer: myComms.hasPath ? myComms.peerLabel : '',
    };
  } else if (vessel && (commsStatus === 'absent' || (myComms && myComms.antennas.length === 0))) {
    m.comms = { linkUp: false, rateBps: 0, maxRateBps: 0, snr: 0, peer: '', noAntenna: true };
  }
  return m;
}
