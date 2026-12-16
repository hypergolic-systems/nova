// The flight top bar's model, from the server's topics and from the
// old mod's: mission time, warp, orbit and link, in the units the old bar
// shows (metres, seconds, degrees).

import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
  AntennaStatusSchema,
  ClockSchema,
  ElementsSchema,
  OrbitPatchSchema,
  Situation,
  SurfacePositionSchema,
  VesselCommsSchema,
  VesselOrbitSchema,
  VesselSummarySchema,
} from '@nova/topic-client/proto';
import { topBarFromLegacy, topBarFromServer } from './topbar-model';

const clock = (ut: number, rate = 1, paused = false) => create(ClockSchema, { ut, rate, paused });

const vessel = (id: number, launchedUt: number) =>
  create(VesselSummarySchema, { id, name: 'Slice', bodyName: 'Kerbin', launchedUt });

const patch = (startUt: number, peri: number, apo: number | undefined, period: number | undefined, incRad: number, ecc: number) =>
  create(OrbitPatchSchema, {
    body: 1,
    startUt,
    periapsis: peri,
    apoapsis: apo,
    period,
    elements: create(ElementsSchema, { eccentricity: ecc, inclination: incRad }),
  });

const orbitOf = (id: number, ...patches: ReturnType<typeof patch>[]) =>
  create(VesselOrbitSchema, { vessel: id, patches });

describe('topBarFromServer', () => {
  it('gives mission time as clock UT less the launch UT', () => {
    const m = topBarFromServer(clock(1125), vessel(7, 1000), undefined);
    expect(m.missionTime).toBe(125);
  });

  it('has no mission time without the vessel or before the clock', () => {
    expect(topBarFromServer(clock(1125), undefined, undefined).missionTime).toBeUndefined();
    expect(topBarFromServer(clock(NaN), vessel(7, 1000), undefined).missionTime).toBeUndefined();
  });

  it('copies apoapsis, periapsis, period and inclination in metres, seconds and degrees', () => {
    const m = topBarFromServer(clock(1125), vessel(7, 1000), orbitOf(7, patch(900, 80_000, 120_000, 2_100, Math.PI / 4, 0.0035)));
    expect(m.orbit).toBeDefined();
    expect(m.orbit!.peA).toBe(80_000);
    expect(m.orbit!.apA).toBe(120_000);
    expect(m.orbit!.period).toBe(2_100);
    expect(m.orbit!.inclinationDeg).toBeCloseTo(45, 10);
    expect(m.orbit!.eccentricity).toBe(0.0035);
    expect(m.orbit!.body).toBe('Kerbin');
  });

  it('reads the patch the clock is on, not one that has ended', () => {
    const o = orbitOf(7, patch(900, 80_000, 120_000, 2_100, 0, 0.01), patch(1100, 10_000, undefined, undefined, 0, 1.4));
    const m = topBarFromServer(clock(1125), vessel(7, 1000), o);
    expect(m.orbit!.peA).toBe(10_000);
    expect(m.orbit!.apA).toBeNaN();
    expect(m.orbit!.period).toBeNaN();
  });

  it('says nothing of the link until the server has (COMM-16)', () => {
    const m = topBarFromServer(clock(1125), vessel(7, 1000), orbitOf(7, patch(900, 1, 2, 3, 0, 0)));
    expect(m.comms).toBeUndefined();
    expect(topBarFromServer(clock(1125), vessel(7, 1000), undefined, undefined, 'pending').comms).toBeUndefined();
  });

  it('a vessel with no antenna has no link, and the bar says so (COMM-16)', () => {
    const empty = create(VesselCommsSchema, { vessel: 7, hasPath: false, antennas: [] });
    expect(topBarFromServer(clock(1125), vessel(7, 1000), undefined, empty).comms).toMatchObject({ linkUp: false, noAntenna: true });
    expect(topBarFromServer(clock(1125), vessel(7, 1000), undefined, undefined, 'absent').comms).toMatchObject({ linkUp: false, noAntenna: true });
  });

  it('names where the path goes, as the server does', () => {
    const c = create(VesselCommsSchema, {
      vessel: 7, hasPath: true, peerLabel: 'KSC (via Relay 1)',
      antennas: [create(AntennaStatusSchema, { part: 2, txPowerW: 100 })],
    });
    expect(topBarFromServer(clock(1125), vessel(7, 1000), undefined, c).comms!.peer).toBe('KSC (via Relay 1)');
  });

  it('says where the vessel is, from the server\'s situation', () => {
    expect(topBarFromServer(clock(1125), create(VesselSummarySchema, { id: 7, launchedUt: 1000, situation: Situation.SUB_ORBITAL }), undefined).situation).toBe('SUB-ORBITAL');
    expect(topBarFromServer(clock(1125), create(VesselSummarySchema, { id: 7, launchedUt: 1000, situation: Situation.LANDED }), undefined).situation).toBe('LANDED');
  });

  it('populates comms from VesselComms for the active vessel (COMM-16)', () => {
    const c = create(VesselCommsSchema, {
      vessel: 7,
      hasPath: true,
      linkRateBps: 4_000,
      linkMaxRateBps: 5_000,
      linkSnr: 120,
      antennas: [create(AntennaStatusSchema, { part: 2, txPowerW: 100 })],
    });
    const m = topBarFromServer(clock(1125), vessel(7, 1000), undefined, c);
    expect(m.comms).toEqual({ linkUp: true, rateBps: 4_000, maxRateBps: 5_000, snr: 120, peer: '' });
    // Ignores comms from a previously active vessel during a switch.
    expect(topBarFromServer(clock(1125), vessel(8, 1100), undefined, c).comms).toBeUndefined();
  });

  it('has no orbit while the orbit topic is absent, or for a vessel on the ground', () => {
    expect(topBarFromServer(clock(1125), vessel(7, 1000), undefined).orbit).toBeUndefined();
    const landed = create(VesselOrbitSchema, { vessel: 7, surface: create(SurfacePositionSchema, { body: 1 }) });
    expect(topBarFromServer(clock(1125), vessel(7, 1000), landed).orbit).toBeUndefined();
  });

  it('shows no orbit for a switched-to vessel until its own frame arrives', () => {
    const previous = orbitOf(7, patch(900, 80_000, 120_000, 2_100, 0, 0.01));
    const m = topBarFromServer(clock(1125), vessel(8, 1100), previous);
    expect(m.orbit).toBeUndefined();
    expect(m.missionTime).toBe(25);
  });

  it('infers physics warp from the rates only physics warp has', () => {
    expect(topBarFromServer(clock(0, 3), undefined, undefined).warp).toEqual({ rate: 3, mode: 'physics' });
    expect(topBarFromServer(clock(0, 1), undefined, undefined).warp).toEqual({ rate: 1, mode: 'rails' });
    expect(topBarFromServer(clock(0, 1000), undefined, undefined).warp).toEqual({ rate: 1000, mode: 'rails' });
  });
});

describe('topBarFromLegacy', () => {
  it('passes the mod topics through', () => {
    const m = topBarFromLegacy(
      { rate: 2, mode: 'physics' },
      { vesselId: 'v', bodyName: 'Mun', apA: 5, peA: 4, eccentricity: 0.1, inclination: 12, period: 60, missionTime: 33, launchTime: 0 },
      {
        vesselId: 'v', hasPathToKsc: true, bottleneckBps: 0, linkSnr: 4, linkRateBps: 10, linkMaxRateBps: 20,
        linkSnrFloor: 0, peerLabel: '', txActive: false, txRateBps: 0, txDeliveredBytes: 0, txTotalBytes: 0,
      },
    );
    expect(m).toEqual({
      missionTime: 33,
      warp: { rate: 2, mode: 'physics' },
      orbit: { body: 'Mun', apA: 5, peA: 4, period: 60, inclinationDeg: 12, eccentricity: 0.1 },
      comms: { linkUp: true, rateBps: 10, maxRateBps: 20, snr: 4 },
    });
  });

  it('is empty before any frame', () => {
    expect(topBarFromLegacy(undefined, undefined, undefined)).toEqual({});
  });
});
