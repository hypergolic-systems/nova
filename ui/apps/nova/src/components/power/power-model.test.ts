// The power section's model from nova-server's VESSEL_POWER (and
// VESSEL_TANKS for what each cryocooler cools), in flight: each test names
// the rule it holds (specs/design/power.md, specs/ui-design.md §5.2, §7.5).

import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
  BusChargeSchema,
  ChargeGauge,
  DeployState,
  PartPowerSchema,
  PowerDeviceKind,
  type PartPower,
  type PartTanks,
} from '@nova/topic-client/proto';
import { commandKey, powerFromServer, type GenRow, type LoadRow, type PowerModel } from './power-model';

const UT = 100;
const ramp = (value: number, rate: number, max: number) => ({ ut: UT, value, rate, min: 0, max });

const OKTO = 1;
const ZBAT = 2;
const SPW = 3;
const OX4 = 4;
const STAT = 5;
const RTG = 6;
const CELL = 7;
const LIGHT = 8;
const TANK = 9;

const TITLES: Record<number, string> = {
  [OKTO]: 'Probodobodyne OKTO',
  [ZBAT]: 'Z-100 Rechargeable Battery Pack',
  [SPW]: 'SP-W 3x2 Photovoltaic Panels',
  [OX4]: 'OX-4L 1x6 Photovoltaic Panels',
  [STAT]: 'OX-STAT Photovoltaic Panels',
  [RTG]: 'PB-NUK Radioisotope Thermoelectric Generator',
  [CELL]: 'Fuel Cell',
  [LIGHT]: 'Illuminator Mk1',
  [TANK]: 'CT-2 Cryogenic Tank',
};
const STRUCTURE = Object.entries(TITLES).map(([id, title]) => ({ id: Number(id), title }));

interface Opts {
  bus?: ChargeGauge;
  okto?: ChargeGauge;
  low?: boolean;
  spw?: DeployState;
  ox4?: DeployState;
  cellOn?: boolean;
  cellPower?: number;
  cellHeld?: boolean;
  test?: { on: boolean; power: number };
  avionics?: number;
  sun?: boolean;
  light?: boolean;
  cooler?: { stage: number; maxStage: number; power: number };
}

function served(o: Opts = {}) {
  const sun = o.sun ?? true;
  const panel = (state: DeployState, rated: number, retractable: boolean, power: number) => ({
    kind: PowerDeviceKind.SOLAR_PANEL,
    power,
    ratedPower: rated,
    on: sun,
    availablePower: sun && (state === DeployState.EXTENDED || state === DeployState.RETRACTING || state === DeployState.FIXED) ? rated : 0,
    deploy: {
      state,
      position: ramp(state === DeployState.EXTENDED ? 1 : state === DeployState.FOLDED ? 0 : 0.5, state === DeployState.EXTENDING ? 0.25 : state === DeployState.RETRACTING ? -0.25 : 0, 1),
      retractable,
    },
  });
  const light = o.light ?? true;
  const parts: PartPower[] = [
    create(PartPowerSchema, {
      part: OKTO,
      battery: { charge: ramp(180_000, -50, 360_000), capacity: 360_000, gauge: o.okto ?? ChargeGauge.NOMINAL, maxRate: 100, low: o.low ?? false },
      devices: [
        { kind: PowerDeviceKind.LOAD, power: -(o.avionics ?? 5), ratedPower: 5, on: true, availablePower: 5 },
        { kind: PowerDeviceKind.TEST_LOAD, power: o.test ? -o.test.power : 0, ratedPower: 1000, on: o.test?.on ?? false, availablePower: 1000 },
      ],
    }),
    create(PartPowerSchema, { part: ZBAT, battery: { charge: ramp(450_000, -50, 900_000), capacity: 900_000, gauge: ChargeGauge.NOMINAL, maxRate: 250 } }),
    create(PartPowerSchema, { part: SPW, devices: [panel(o.spw ?? DeployState.FOLDED, 150, true, 0)] }),
    create(PartPowerSchema, { part: OX4, devices: [panel(o.ox4 ?? DeployState.EXTENDED, 230, false, sun ? 40 : 0)] }),
    create(PartPowerSchema, {
      part: STAT,
      devices: [{ kind: PowerDeviceKind.SOLAR_PANEL, power: 0, ratedPower: 90, on: sun, availablePower: sun ? 90 : 0, deploy: { state: DeployState.FIXED } }],
    }),
    create(PartPowerSchema, {
      part: RTG,
      devices: [{ kind: PowerDeviceKind.RTG, power: 120, ratedPower: 120, on: true, availablePower: 120, rtg: { newPower: 125, yearLoss: 1.2 } }],
    }),
    create(PartPowerSchema, {
      part: CELL,
      devices: [{
        kind: PowerDeviceKind.FUEL_CELL, power: o.cellPower ?? 0, ratedPower: 2500, on: o.cellOn ?? false, startBelow: 0.2, stopAbove: 0.8, availablePower: 2500, heldBack: o.cellHeld ?? false,
        manifold: { level: ramp(1.2, o.cellOn ? -0.001 : 0, 1.466), capacity: 1.466, refilling: false },
      }],
    }),
    create(PartPowerSchema, { part: LIGHT, devices: [{ kind: PowerDeviceKind.LIGHT, power: light ? -50 : 0, ratedPower: 50, on: light, availablePower: 50 }] }),
  ];
  let tanks: Map<number, PartTanks> | undefined;
  if (o.cooler) {
    parts.push(create(PartPowerSchema, {
      part: TANK,
      devices: [{ kind: PowerDeviceKind.CRYOCOOLER, power: -o.cooler.power, ratedPower: o.cooler.power, on: o.cooler.stage > 0, availablePower: o.cooler.power }],
    }));
    tanks = new Map([[TANK, {
      part: TANK,
      tanks: [{
        index: 1, resource: 'Liquid Hydrogen', capacity: 2000, tier: 3, coolingStage: o.cooler.stage, coolingMaxStage: o.cooler.maxStage,
        boiloffRate: 0.0002, coolerHeat: 300, coolerPower: o.cooler.power, coolerRatedPower: 75,
        amount: ramp(1500, 0, 2000),
      }],
    } as unknown as PartTanks]]);
  }
  return {
    power: new Map(parts.map((p) => [p.part, p])),
    bus: create(BusChargeSchema, { capacity: 1_260_000, gauge: o.bus ?? ChargeGauge.NOMINAL }),
    tanks,
  };
}

function model(o: Opts = {}, at = UT, pending?: (key: string) => boolean): PowerModel {
  return powerFromServer({ ...served(o), parts: STRUCTURE, pending }, at);
}

/** Every generation row, the solar group's first. */
const gen = (m: PowerModel): GenRow[] => [...(m.generation?.solar?.rows ?? []), ...(m.generation?.rows ?? [])];
const genRow = (m: PowerModel, part: number): GenRow => gen(m).find((r) => r.partIds.includes(String(part)))!;
const loads = (m: PowerModel): LoadRow[] => m.consumption?.rows ?? [];

describe('the power section from nova-server (POW-26)', () => {
  it('shows nothing while VESSEL_POWER is absent, or before the structure names the parts', () => {
    expect(powerFromServer({ power: undefined, parts: STRUCTURE }, UT)).toEqual({ editor: false });
    expect(powerFromServer({ ...served(), parts: undefined }, UT)).toEqual({ editor: false });
  });

  it('names every part by its title, in the structure\'s order, never by id', () => {
    const m = model();
    expect(m.generation!.solar!.rows.map((r) => r.title)).toEqual([TITLES[SPW], TITLES[OX4], TITLES[STAT]]);
    expect(m.storage!.batteries.map((b) => b.title)).toEqual([TITLES[OKTO], TITLES[ZBAT]]);
    expect(JSON.stringify(m)).not.toMatch(/Part \d/);
  });

  it('a switch of vessel shows none of the previous vessel\'s rows, whichever topic arrives first', () => {
    // The new vessel: one battery, part 50.
    const next = {
      power: new Map([[50, create(PartPowerSchema, { part: 50, battery: { charge: ramp(10, 0, 20), capacity: 20 } })]]),
      parts: [{ id: 50, title: 'Z-200' }],
    };
    // Its structure has arrived, the power still the old vessel's: no rows.
    const structureFirst = powerFromServer({ ...served(), parts: next.parts }, UT);
    expect(structureFirst).toEqual({ editor: false, generation: undefined, consumption: undefined, storage: undefined });
    // Its power has arrived, the structure still the old vessel's: no rows.
    const powerFirst = powerFromServer({ power: next.power, parts: STRUCTURE }, UT);
    expect(powerFirst).toEqual({ editor: false, generation: undefined, consumption: undefined, storage: undefined });
    // Both: only the new vessel's.
    const both = powerFromServer(next, UT);
    expect(both.generation).toBeUndefined();
    expect(both.consumption).toBeUndefined();
    expect(both.storage!.batteries.map((b) => b.title)).toEqual(['Z-200']);
  });

  it('three groups, each with its total', () => {
    const m = model({ test: { on: true, power: 325 } });
    // What each gives now: the OX-4L 40 W (turned down), the RTG 120 W.
    expect(m.generation!.total).toBeCloseTo(0 + 40 + 0 + 120 + 0);
    expect(m.consumption!.total).toBeCloseTo(5 + 325 + 50);
    expect(m.storage).toMatchObject({ stored: 630_000, capacity: 1_260_000, rate: -100 });
  });

  it('the charge says when it reaches its bound (issue #111)', () => {
    expect(model().storage!.eta).toBe('empty in 1h 45m');
  });

  it('the vessel\'s charge raises a caution below 30 % and an alert below 10 %; each battery has its own gauge (issue #111)', () => {
    expect(model().storage!.alarms).toEqual([]);
    const caution = model({ bus: ChargeGauge.CAUTION, okto: ChargeGauge.ALERT });
    expect(caution.storage!.alarms).toEqual([{ text: 'Charge below 30 %', severity: 'caution' }]);
    expect(caution.storage!.batteries.map((b) => b.severity)).toEqual(['warning', undefined]);
    expect(model({ bus: ChargeGauge.ALERT }).storage!.alarms).toEqual([{ text: 'Battery charge low', severity: 'warning' }]);
  });

  it('one low charge is one alarm, the most severe (issue #152)', () => {
    expect(model({ bus: ChargeGauge.ALERT, low: true }).storage!.alarms).toEqual([{ text: 'Battery charge low', severity: 'warning' }]);
    expect(model({ bus: ChargeGauge.CAUTION, low: true }).storage!.alarms).toEqual([{ text: 'Battery charge low', severity: 'caution' }]);
  });

  it('POW-7: while the low-charge alarm is raised the charge row says "Battery charge low"', () => {
    expect(model({ low: true }).storage!.alarms).toEqual([{ text: 'Battery charge low', severity: 'caution' }]);
  });

  it('POW-4: says how much the batteries can move at most', () => {
    expect(model().storage!.facts).toContainEqual({ label: 'Batteries charge or give at most', watts: 350 });
  });

  it('POW-12, POW-27: a folded panel offers EXT; an extended one RET only if it retracts', () => {
    const m = model({ spw: DeployState.FOLDED, ox4: DeployState.EXTENDED });
    const spw = genRow(m, SPW);
    expect(spw).toMatchObject({ state: 'folded', closed: true, control: { label: 'EXT', command: { op: 'deploy', partId: SPW, deployed: true } } });
    const ox4 = genRow(m, OX4);
    expect(ox4.control).toBeUndefined();
    expect(ox4.detail).toMatch(/^does not retract/);
    // The command exists all the same: the server is the one that refuses it.
    expect(ox4.retract).toEqual({ op: 'deploy', partId: OX4, deployed: false });
    expect(commandKey(ox4.retract!)).toBe(`solar/${OX4}/retract`);
    expect(spw.retract).toBeUndefined();
    // The group extends every folded panel, in one command.
    expect(m.generation!.solar!.control).toMatchObject({ label: 'EXT ALL', command: { op: 'deployAll', partIds: [SPW], deployed: true } });

    const out = model({ spw: DeployState.EXTENDED, ox4: DeployState.EXTENDED });
    expect(genRow(out, SPW).control).toMatchObject({ label: 'RET', command: { op: 'deploy', partId: SPW, deployed: false } });
    // Retract all takes only the panels that retract.
    expect(out.generation!.solar!.control).toMatchObject({ label: 'RET ALL', command: { op: 'deployAll', partIds: [SPW], deployed: false } });
  });

  it('a control is held pending while its command is on its way', () => {
    const key = commandKey({ op: 'deploy', partId: SPW, deployed: true });
    expect(key).toBe(`solar/${SPW}/extend`);
    expect(genRow(model({}, UT, (k) => k === key), SPW).control!.pending).toBe(true);
    expect(genRow(model(), SPW).control!.pending).toBe(false);
  });

  it('POW-12, POW-62: a moving panel shows how far it is unfolded and when it will be out; no control while it moves', () => {
    const spw = genRow(model({ spw: DeployState.EXTENDING }), SPW);
    expect(spw.state).toBe('extending');
    expect(spw.control).toBeUndefined();
    expect(spw.level).toMatchObject({ fraction: 0.5, eta: 'out in 2s' });
    // Between frames the position moves on the clock.
    expect(genRow(model({ spw: DeployState.EXTENDING }, UT + 1), SPW).level!.fraction).toBeCloseTo(0.75);
    const back = genRow(model({ spw: DeployState.RETRACTING }), SPW);
    expect(back.state).toBe('retracting');
    expect(back.detail).toMatch(/^still giving power/);
    expect(back.level!.eta).toBe('folded in 2s');
  });

  it('POW-10, POW-11: a panel in shadow says so; one turned down says what it could give', () => {
    expect(genRow(model({ sun: false }), STAT)).toMatchObject({ state: 'in shadow', current: 0, max: 0 });
    const ox4 = genRow(model(), OX4);
    expect(ox4).toMatchObject({ current: 40, max: 230 });
    expect(ox4.detail).toBe('does not retract; turned down, 230 W available');
  });

  it('POW-13, POW-62: an RTG shows its output against new and its loss over a Kerbin year', () => {
    const rtg = genRow(model(), RTG);
    expect(rtg).toMatchObject({ kind: 'rtg', current: 120, max: 125, decline: 1.2 });
    expect(rtg.level!.fraction).toBeCloseTo(0.96);
    expect(rtg.level!.text).toBe('96%');
  });

  it('POW-15, POW-16, POW-62: a fuel cell says whether it runs and why, with its reactant store and when it runs dry', () => {
    const idle = genRow(model(), CELL);
    expect(idle).toMatchObject({ kind: 'fuelCell', tag: { label: 'OFF', on: false }, detail: 'starts below 20%', current: 0, max: 2500 });
    expect(idle.level).toMatchObject({ text: '1.20 L', refilling: false });
    expect(idle.level!.fraction).toBeCloseTo(1.2 / 1.466);
    expect(idle.level!.eta).toBeUndefined();
    const running = genRow(model({ cellOn: true, cellPower: 2500 }), CELL);
    expect(running).toMatchObject({ tag: { label: 'ON', on: true }, detail: 'running, stops above 80%', current: 2500 });
    expect(running.level!.eta).toBe('empty in 20m 00s');
  });

  it('POW-41, POW-26: a running cell giving less than its rating is turned down, panels first, or held back by its heat', () => {
    expect(genRow(model({ cellOn: true, cellPower: 105 }), CELL).detail).toBe('running, stops above 80%; turned down');
    // Held back by its heat, it says that and not that it is not needed.
    expect(genRow(model({ cellOn: true, cellPower: 0, cellHeld: true }), CELL).detail).toBe('running, stops above 80%; held back, no room for its heat');
    // Sources in the order they are used: panels, RTGs, cells.
    expect(model().generation!.rows.map((r) => r.title)).toEqual([TITLES[RTG], TITLES[CELL]]);
  });

  it('POW-61: loads are listed in the order they are served, and what a shortage sheds is said', () => {
    const m = model({ test: { on: true, power: 325 }, cooler: { stage: 1, maxStage: 2, power: 75 } });
    expect(loads(m).map((r) => [r.title, r.kind, r.served])).toEqual([
      [TITLES[OKTO], 'command', 'first'],
      [TITLES[TANK], 'cooler', 'first'],
      [TITLES[LIGHT], 'light', 'after'],
      [TITLES[OKTO], 'testLoad', 'after'],
    ]);
    // The test load (a debugging aid, issue #115) stands in for a load
    // served after.
    const test = loads(m)[3];
    expect(test.subname?.text).toBe('test load');
    expect(test.detail).toBe('gets 325 W of 1.00 kW');
    expect(m.consumption!.facts).toEqual([{ label: 'Not served: loads served after are shed first', watts: 675 }]);
  });

  it('issue #115: the test load is not a player feature: no row while it is off, no chip where the caller cannot send it', () => {
    expect(loads(model()).find((r) => r.kind === 'testLoad')).toBeUndefined();
    const on = loads(model({ test: { on: true, power: 1000 } })).find((r) => r.kind === 'testLoad')!;
    expect(on).toMatchObject({ rate: 1000, control: { command: { op: 'testLoad', partId: OKTO, on: false } } });
    // The rack sends no SetTestLoad from a chip.
    const rack = powerFromServer({ ...served({ test: { on: true, power: 1000 } }), parts: STRUCTURE, ops: new Set(['deploy', 'deployAll', 'coolerStage']) }, UT);
    expect(loads(rack).find((r) => r.kind === 'testLoad')).toMatchObject({ rate: 1000, control: undefined });
  });

  it('POW-23, POW-27: each light has its switch', () => {
    const lit = loads(model()).find((r) => r.kind === 'light')!;
    expect(lit).toMatchObject({ rate: 50, control: { kind: 'latch', pressed: true, command: { op: 'light', partId: LIGHT, on: false } } });
    const dark = loads(model({ light: false })).find((r) => r.kind === 'light')!;
    expect(dark).toMatchObject({ rate: 0, control: { pressed: false, command: { op: 'light', partId: LIGHT, on: true } } });
  });

  it('a control the server has no command for is not offered (the light switch, issue #113)', () => {
    const m = powerFromServer({ ...served({ cooler: { stage: 1, maxStage: 2, power: 75 } }), parts: STRUCTURE, ops: new Set(['deploy', 'deployAll', 'coolerStage']) }, UT);
    expect(loads(m).find((r) => r.kind === 'light')!.control).toBeUndefined();
    expect(loads(m).find((r) => r.kind === 'cooler')!.control).toBeDefined();
  });

  it('TANK-53, POW-27: a cryocooler shows its stage, heat and boil-off, and steps its stage from its row', () => {
    const cooler = loads(model({ cooler: { stage: 1, maxStage: 2, power: 75 } })).find((r) => r.kind === 'cooler')!;
    expect(cooler).toMatchObject({
      title: TITLES[TANK], subname: { text: 'LH2' }, rate: 75, closed: false,
      detail: 'heat 300W · boil 0.864%/d',
      control: { kind: 'stepper', label: 'S1', command: { op: 'coolerStage', partId: TANK, volume: 0, tank: 1, stage: 2 } },
    });
    const off = loads(model({ cooler: { stage: 0, maxStage: 1, power: 0 } })).find((r) => r.kind === 'cooler')!;
    expect(off).toMatchObject({ closed: true, control: { label: 'OFF', command: { stage: 1 } } });
  });
});
