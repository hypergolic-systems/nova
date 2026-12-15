// @vitest-environment happy-dom
// The flight power section against the real nova-server, over a real
// WebSocket (specs/design/power.md, specs/ui-design.md §21.1).
//
// `nova-server` runs on the shipped definitions with no KSP, and
// `nova-scripted-client --flight power` stands in for KSP: it launches an
// OKTO with two panels that unfold (one retracts, one does not), a fixed
// panel, a Z-100, a fuel cell and an RTG, and moves time only when told
// (vessel/test/flight-server.ts). This test is the player: it mounts the
// rack's power section (PowerViewServer) on the topic client, presses its
// chips and reads what it shows. A second, bare subscription to
// VESSEL_POWER is the check that what is shown is the server's state and
// nothing else.
//
// The steps follow one flight and depend on each other, in order.

import { VesselPowerTopic } from '@nova/topic-client/core';
import { ChargeGauge, DeployState, PowerDeviceKind, type VesselPower } from '@nova/topic-client/proto';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { until } from '../../staging/test/driver';
import { serverAvailable, startFlight, type FlightSession } from '../../vessel/test/flight-server';
import { mountPower, type MountedPower } from './test/driver';

// The view lights parts up through Dragonglass, which is not under test.
vi.mock('@dragonglass/telemetry/svelte', () => ({ useStageOps: () => ({ setHighlightParts: () => {} }) }));

const SPW = 'SP-W 3x2 Photovoltaic Panels';
const OX4 = 'OX-4L 1x6 Photovoltaic Panels';
const STAT = 'OX-STAT Photovoltaic Panels';
const CELL = 'Fuel Cell';
const OKTO = 'Probodobodyne OKTO';
// The old row's subname follows the title with no space before its dot.
const LOAD = `${OKTO}· test load`;
const SOLAR = 'SOLAR · 3';

describe.skipIf(!serverAvailable)('the flight power section against the real nova-server', { timeout: 30_000 }, () => {
  let flight: FlightSession;
  let view: MountedPower;
  let power: VesselPower | undefined;
  let ids: Record<string, number>;

  /** The server's own word on a part's first device of a kind. */
  const device = (part: string, kind: PowerDeviceKind) => power?.parts.find((p) => p.part === ids[part])?.devices.find((d) => d.kind === kind);
  const labels = (name: string): string[] => view.chips(name).map((c) => c.label);
  /** Switch the test load as a debugging aid does (issue #115): no chip offers it. */
  const testLoad = (on: boolean): void => view.command({ op: 'testLoad', partId: ids['probeCoreOcto.v2'], on });
  /** Advance the flight and wait for the view to have the frame. */
  const step = async (line: string): Promise<void> => {
    await flight.send(line);
    // One more round trip: everything the server sent for that UT is in.
    await flight.send('state');
    await new Promise((r) => setTimeout(r, 30));
  };

  beforeAll(async () => {
    flight = await startFlight('power');
    ids = flight.parts;
    flight.client.subscribe(VesselPowerTopic, flight.vesselId, (s) => {
      power = s.data ? ({ parts: [...s.data.values()], bus: s.data.bus } as VesselPower) : undefined;
    });
    view = mountPower(flight.client);
    await until('the power section, with the parts\' titles', () => view.all().includes('GENERATION') && view.all().includes(OKTO) && !!power, 15_000);
  }, 30_000);

  afterAll(async () => {
    view?.destroy();
    await flight?.stop();
  });

  it('POW-12, POW-26: at launch every panel is folded and offers EXT; the cell stands by and says when it starts', async () => {
    for (const name of [SPW, OX4]) {
      expect(view.row(name)).toMatch(/folded/);
      expect(labels(name)).toEqual(['EXT']);
    }
    expect(labels(SOLAR)).toEqual(['EXT ALL']);
    expect(view.row(CELL)).toMatch(/OFF/);
    expect(view.under(CELL)).toMatch(/1\.4\d L/);
    expect(view.under(CELL)).toMatch(/starts below 20%/);
    expect(device('FuelCell', PowerDeviceKind.FUEL_CELL)?.on).toBe(false);
    // The OKTO's avionics, served first (POW-18, POW-61).
    expect(view.row(OKTO)).toMatch(/5\.00 ?W$/);
    expect(view.all()).toMatch(/Served first.*Probodobodyne OKTO/);
    // The test load is off, so it has no row (issue #115).
    expect(view.row(LOAD)).toBe('');
  });

  it('POW-10: at night the fixed panel is in shadow; at sunrise it gives power', async () => {
    expect(view.row(STAT)).toMatch(/in shadow/);
    await step('until sun');
    await until('the fixed panel in the sun', () => !/in shadow/.test(view.row(STAT)));
    expect(device('solarPanels5', PowerDeviceKind.SOLAR_PANEL)!.availablePower).toBeGreaterThan(0);
  });

  it('POW-12, POW-27, POW-62: EXT is held pending until the server answers, then the panel unfolds over its animation and offers RET', async () => {
    view.press(SPW, 'EXT');
    // Nothing optimistic: the chip waits for the answer, and the state
    // shown is the one the frame before it carried.
    expect(view.chips(SPW)).toEqual([{ label: '···', pending: true }]);
    expect(view.row(SPW)).toMatch(/folded/);
    await until('the panel extending', () => /extending/.test(view.row(SPW)));
    expect(device('solarPanels1', PowerDeviceKind.SOLAR_PANEL)!.deploy!.state).toBe(DeployState.EXTENDING);
    expect(view.under(SPW)).toMatch(/^out in \d+s$/);
    expect(view.chips(SPW)).toEqual([]);
    await step('run 4.5');
    await until('the panel out', () => labels(SPW).includes('RET'));
    expect(device('solarPanels1', PowerDeviceKind.SOLAR_PANEL)!.deploy!.state).toBe(DeployState.EXTENDED);
    expect(view.row(SPW)).not.toMatch(/folded|extending/);
  });

  it('POW-27: EXT ALL takes out the folded panel; one that does not retract offers no RET', async () => {
    expect(labels(SOLAR)).toEqual(['EXT ALL']);
    view.press(SOLAR, 'EXT ALL');
    await until('the OX-4L extending', () => /extending/.test(view.row(OX4)));
    await step('run 6.5');
    await until('the OX-4L out', () => /does not retract/.test(view.under(OX4)));
    expect(view.chips(OX4)).toEqual([]);
    // RET ALL now names only the panel that retracts.
    expect(labels(SOLAR)).toEqual(['RET ALL']);
    expect(view.model().generation!.solar!.control!.command).toEqual({ op: 'deployAll', partIds: [ids.solarPanels1], deployed: false });
  });

  it('POW-27: a retract the server refuses is said in its words, and nothing changes', async () => {
    // No chip offers it, but the model has the command; this is the path a
    // chip takes, for the panel the server will not fold.
    const retract = view.model().generation!.solar!.rows.find((r) => r.title === OX4)!.retract!;
    expect(retract).toEqual({ op: 'deploy', partId: ids.solarPanels4, deployed: false });
    view.command(retract);
    await until('the refusal', () => view.refusal() !== '');
    expect(view.refusal()).toBe('OX-4L 1x6 Photovoltaic Panels cannot be retracted once extended.');
    expect(device('solarPanels4', PowerDeviceKind.SOLAR_PANEL)!.deploy!.state).toBe(DeployState.EXTENDED);
    expect(view.under(OX4)).toMatch(/does not retract/);
  });

  it('POW-12: a retracting panel goes on giving power until it is folded', async () => {
    view.press(SPW, 'RET');
    await until('the panel retracting', () => /retracting/.test(view.row(SPW)) && /still giving power/.test(view.under(SPW)));
    // A new command answers the old complaint.
    expect(view.refusal()).toBe('');
    expect(device('solarPanels1', PowerDeviceKind.SOLAR_PANEL)!.availablePower).toBeGreaterThan(0);
    expect(view.under(SPW)).toMatch(/folded in \d+s/);
    await step('run 4.5');
    await until('the panel folded', () => /folded/.test(view.row(SPW)) && !/retracting/.test(view.row(SPW)));
    expect(labels(SPW)).toEqual(['EXT']);
  });

  it('issue #115: the test load is no player feature: no row while off, no chip; switched on (a debugging aid), it draws and the batteries run down', async () => {
    expect(view.row(LOAD)).toBe('');
    testLoad(true);
    await until('the test load on', () => device('probeCoreOcto.v2', PowerDeviceKind.TEST_LOAD)?.on === true && /[1-9][\d.]* ?k?W$/.test(view.row(LOAD)));
    expect(view.chips(LOAD)).toEqual([]);
    // The charge says when it will be empty (issue #111).
    expect(view.all()).toMatch(/empty in \d/);
  });

  it('the charge turns to caution below 30 % (issue #111)', async () => {
    expect(view.alarms()).toEqual([]);
    await step('until bus-below 0.3');
    await until('the caution', () => view.alarms().includes('Charge below 30 %'));
    expect(power!.bus!.gauge).toBe(ChargeGauge.CAUTION);
  });

  it('POW-15: the fuel cell starts below 20 % and stops above 80 %, and says why', async () => {
    await step('until cell-on');
    await until('the cell running', () => /ON/.test(view.row(CELL)));
    expect(view.under(CELL)).toMatch(/running, stops above 80%/);
    expect(device('FuelCell', PowerDeviceKind.FUEL_CELL)!.on).toBe(true);
    // Running, it carries the test load: the batteries charge again.
    testLoad(false);
    await until('the test load off', () => device('probeCoreOcto.v2', PowerDeviceKind.TEST_LOAD)?.on === false);
    await step('until cell-off');
    await until('the cell standing by', () => /starts below 20%/.test(view.under(CELL)));
    expect(view.alarms()).toEqual([]);
    expect(view.row(LOAD)).toBe('');
  });

  it('POW-16, POW-61: once the cell\'s store runs dry the charge falls to an alert below 10 % (issue #111), and the load served after is shed', async () => {
    testLoad(true);
    await until('the test load on', () => device('probeCoreOcto.v2', PowerDeviceKind.TEST_LOAD)?.on === true);
    await step('until cell-dry');
    await step('until bus-below 0.1');
    await until('the alert', () => view.alarms().includes('Charge below 10 %'));
    expect(power!.bus!.gauge).toBe(ChargeGauge.ALERT);
    expect(view.under(LOAD)).toMatch(/gets [\d.]+ ?W of 1\.00 ?kW/);
    expect(view.all()).toMatch(/Not served/);
  }, 20_000);
});
