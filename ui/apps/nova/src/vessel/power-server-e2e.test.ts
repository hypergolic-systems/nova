// @vitest-environment happy-dom
// The flight power section against the real nova-server, over a real
// WebSocket (docs/design/power.md).
//
// `nova-server` runs on the shipped definitions with no KSP, and
// `nova-scripted-client --flight power` stands in for KSP: it launches an
// OKTO with two panels that unfold (one retracts, one does not), a fixed
// panel, a Z-100, a fuel cell and an RTG, and moves time only when told
// (vessel/test/flight-server.ts). This test is the player: it mounts the
// vessel view on the topic client, presses its buttons and reads what it
// shows. A second, bare subscription to VESSEL_POWER is the check that what
// is shown is the server's state and nothing else.
//
// The steps follow one flight and depend on each other, in order.

import { VesselPowerTopic } from '@nova/topic-client/core';
import { ChargeGauge, DeployState, PowerDeviceKind, type VesselPower } from '@nova/topic-client/proto';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { until } from '../staging/test/driver';
import { mountVessel, type MountedVessel } from './test/driver';
import { serverAvailable, startFlight, type FlightSession } from './test/flight-server';

const SPW = 'SP-W 3x2 Photovoltaic Panels';
const OX4 = 'OX-4L 1x6 Photovoltaic Panels';
const STAT = 'OX-STAT Photovoltaic Panels';
const CELL = 'Fuel Cell';
const OKTO = 'Probodobodyne OKTO';

describe.skipIf(!serverAvailable)('the flight power view against the real nova-server', { timeout: 30_000 }, () => {
  let flight: FlightSession;
  let view: MountedVessel;
  let power: VesselPower | undefined;
  let ids: Record<string, number>;

  /** The server's own word on a part's first device of a kind. */
  const device = (part: string, kind: PowerDeviceKind) => power?.parts.find((p) => p.part === ids[part])?.devices.find((d) => d.kind === kind);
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
    view = mountVessel(flight.client, flight.vesselId);
    await until('the power section, with the parts\' titles', () => view.all().includes('Supply') && view.all().includes(OKTO) && !!power, 15_000);
  }, 30_000);

  afterAll(async () => {
    view?.destroy();
    await flight?.stop();
  });

  it('POW-12, POW-26: at launch every panel is folded and offers Extend; the cell stands by and says when it starts', async () => {
    view.toggle('Solar panels');
    for (const name of [SPW, OX4]) {
      expect(view.unit(name)).toMatch(/folded/);
      expect(view.buttons(name).map((b) => b.label)).toEqual(['Extend']);
    }
    expect(view.buttons('Solar panels').map((b) => b.label)).toEqual(['Extend all']);
    expect(view.unit(CELL)).toMatch(/standing by/);
    expect(view.sub(CELL)).toMatch(/^reactants .*1\.4\d L.*starts when charge falls below 20%/);
    expect(device('FuelCell', PowerDeviceKind.FUEL_CELL)?.on).toBe(false);
    // The OKTO's avionics, served first (POW-18, POW-19).
    expect(view.units().find((u) => u.startsWith(OKTO) && /avionics/.test(u))).toMatch(/5\.00 ?W$/);
  });

  it('POW-10: at night the fixed panel is in shadow; at sunrise it gives power', async () => {
    expect(view.unit(STAT)).toMatch(/in shadow/);
    await step('until sun');
    await until('the fixed panel in the sun', () => !/in shadow/.test(view.unit(STAT)));
    expect(device('solarPanels5', PowerDeviceKind.SOLAR_PANEL)!.availablePower).toBeGreaterThan(0);
  });

  it('POW-12, POW-27: Extend is held until the server answers, then the panel unfolds over its animation and offers Retract', async () => {
    view.press(SPW, 'Extend');
    // Nothing optimistic: the button waits for the answer, and the state
    // shown is the one the frame before it carried.
    await until('the panel extending', () => /extending/.test(view.unit(SPW)));
    expect(device('solarPanels1', PowerDeviceKind.SOLAR_PANEL)!.deploy!.state).toBe(DeployState.EXTENDING);
    expect(view.sub(SPW)).toMatch(/^unfolded .*% out \d+s$/);
    expect(view.buttons(SPW)).toEqual([]);
    await step('run 4.5');
    await until('the panel out', () => view.buttons(SPW).some((b) => b.label === 'Retract'));
    expect(device('solarPanels1', PowerDeviceKind.SOLAR_PANEL)!.deploy!.state).toBe(DeployState.EXTENDED);
    expect(view.unit(SPW)).not.toMatch(/folded|extending/);
  });

  it('POW-27: Extend all takes out the folded panel; one that does not retract offers no Retract', async () => {
    expect(view.buttons('Solar panels').map((b) => b.label)).toEqual(['Extend all']);
    view.press('Solar panels', 'Extend all');
    await until('the OX-4L extending', () => /extending/.test(view.unit(OX4)));
    await step('run 6.5');
    await until('the OX-4L out', () => /does not retract/.test(view.unit(OX4)));
    expect(view.buttons(OX4)).toEqual([]);
    // Retract all now names only the panel that retracts.
    expect(view.buttons('Solar panels').map((b) => b.label)).toEqual(['Retract all']);
  });

  it('POW-27: a retract the server refuses is said in its words, and nothing changes', async () => {
    // No button offers it; this is the path a button takes, for the panel
    // the server will not fold.
    view.model()!.control(`solar/${ids.solarPanels4}/retract`);
    await until('the refusal', () => view.refusal() !== '');
    expect(view.refusal()).toBe('Not done. OX-4L 1x6 Photovoltaic Panels cannot be retracted once extended.');
    expect(device('solarPanels4', PowerDeviceKind.SOLAR_PANEL)!.deploy!.state).toBe(DeployState.EXTENDED);
    expect(view.unit(OX4)).toMatch(/does not retract/);
  });

  it('POW-12: a retracting panel goes on giving power until it is folded', async () => {
    view.press(SPW, 'Retract');
    await until('the panel retracting', () => /retracting, still giving power/.test(view.unit(SPW)));
    // A new command answers the old complaint.
    expect(view.refusal()).toBe('');
    expect(device('solarPanels1', PowerDeviceKind.SOLAR_PANEL)!.availablePower).toBeGreaterThan(0);
    await step('run 4.5');
    await until('the panel folded', () => /folded/.test(view.unit(SPW)) && !/retracting/.test(view.unit(SPW)));
    expect(view.buttons(SPW).map((b) => b.label)).toEqual(['Extend']);
  });

  it('POW-21: the test load is a switch; on, it draws and the batteries run down', async () => {
    const load = (): string => view.units().find((u) => u.startsWith(OKTO) && /Switch (on|off)/.test(u)) ?? '';
    expect(load()).toMatch(/off, 1\.00 kW.*Switch on/);
    view.press(OKTO, 'Switch on');
    await until('the test load on', () => /Switch off/.test(load()));
    expect(device('probeCoreOcto.v2', PowerDeviceKind.TEST_LOAD)!.on).toBe(true);
    // The charge row now says when it will be empty (POW-8).
    expect(view.stores()[0].text).toMatch(/^EC ×2 .* −\d+(\.\d+)? ?W/);
    expect(view.model()!.vessel.subsystems.pwr!.headline(view.model()!.ut, view.model()!.vessel.subsystems.pwr!)).toMatch(/empty \d/);
  });

  it('POW-8: the charge row turns to caution below 30 %', async () => {
    expect(view.stores()[0].severity).toBe('nominal');
    await step('until bus-below 0.3');
    await until('the caution', () => view.stores()[0].severity === 'caution');
    expect(power!.bus!.gauge).toBe(ChargeGauge.CAUTION);
    expect(view.all()).toContain('Charge below 30 %');
  });

  it('POW-15: the fuel cell starts below 20 % and stops above 80 %, and says why', async () => {
    await step('until cell-on');
    await until('the cell running', () => /running/.test(view.unit(CELL)));
    expect(view.sub(CELL)).toMatch(/charge fell below 20%; stops above 80%/);
    expect(device('FuelCell', PowerDeviceKind.FUEL_CELL)!.on).toBe(true);
    // Running, it carries the test load: the batteries charge again.
    view.press(OKTO, 'Switch off');
    await until('the test load off', () => view.units().some((u) => u.startsWith(OKTO) && /Switch on/.test(u)));
    await step('until cell-off');
    await until('the cell standing by', () => /standing by/.test(view.unit(CELL)));
    expect(view.sub(CELL)).toMatch(/starts when charge falls below 20%/);
    expect(view.stores()[0].severity).toBe('nominal');
  });

  it('POW-8, POW-16: once the cell\'s store runs dry the charge falls to an alert below 10 %', async () => {
    view.press(OKTO, 'Switch on');
    await until('the test load on', () => view.units().some((u) => u.startsWith(OKTO) && /Switch off/.test(u)));
    await step('until cell-dry');
    await step('until bus-below 0.1');
    await until('the alert', () => view.stores()[0].severity === 'warning');
    expect(power!.bus!.gauge).toBe(ChargeGauge.ALERT);
    expect(view.all()).toContain('Charge below 10 %');
    // Short of power, the test load (served after) is what is shed (POW-18).
    expect(view.units().find((u) => u.startsWith(OKTO) && /Switch off/.test(u))).toMatch(/gets .* of 1\.00 kW/);
  }, 20_000);
});
