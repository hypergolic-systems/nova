// The power section as the server's data makes it, in flight and in the
// editor, and the editor's other previews: each test names the rule it
// holds (specs/design/power.md, staging.md, editor.md, engines.md).

import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
  BusChargeSchema,
  ChargeGauge,
  DeployState,
  EditorCraftSchema,
  PartInfoSchema,
  PartPowerSchema,
  PowerDeviceKind,
  type PartPower,
} from '@nova/topic-client/proto';
import { sampleRamp, type Unit } from '../../design/model';
import { partDefFromWire, partSheet } from '../../craft/part-info';
import { buildStaging } from '../../staging/build';
import { fmtDeltaV, fmtTwr, stagingHeadline } from '../../staging/model';
import { craftFromWire } from '../../staging/wire';
import { budgetFacts, designPower } from './editor-build';
import { buildServer } from './server-build';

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

const TITLES: Record<number, string> = {
  [OKTO]: 'Probodobodyne OKTO',
  [ZBAT]: 'Z-100 Rechargeable Battery Pack',
  [SPW]: 'SP-W 3x2 Photovoltaic Panels',
  [OX4]: 'OX-4L 1x6 Photovoltaic Panels',
  [STAT]: 'OX-STAT Photovoltaic Panels',
  [RTG]: 'PB-NUK Radioisotope Thermoelectric Generator',
  [CELL]: 'Fuel Cell',
  [LIGHT]: 'Illuminator Mk1',
};

interface Opts {
  bus?: ChargeGauge;
  okto?: ChargeGauge;
  spw?: DeployState;
  ox4?: DeployState;
  cellOn?: boolean;
  cellPower?: number;
  test?: { on: boolean; power: number };
  avionics?: number;
  sun?: boolean;
}

function vessel(o: Opts = {}) {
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
  const parts: PartPower[] = [
    create(PartPowerSchema, {
      part: OKTO,
      battery: { charge: ramp(180_000, -50, 360_000), capacity: 360_000, gauge: o.okto ?? ChargeGauge.NOMINAL, maxRate: 100 },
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
        kind: PowerDeviceKind.FUEL_CELL, power: o.cellPower ?? 0, ratedPower: 2500, on: o.cellOn ?? false, startBelow: 0.2, stopAbove: 0.8, availablePower: 2500,
        manifold: { level: ramp(1.2, o.cellOn ? -0.0001 : 0, 1.466), capacity: 1.466, refilling: false },
      }],
    }),
    create(PartPowerSchema, { part: LIGHT, devices: [{ kind: PowerDeviceKind.LIGHT, power: -50, ratedPower: 50, on: true, availablePower: 50 }] }),
  ];
  return buildServer({
    vesselId: '9',
    parts: Object.entries(TITLES).map(([id, title]) => ({ id: Number(id), title })),
    power: new Map(parts.map((p) => [p.part, p])),
    bus: create(BusChargeSchema, { capacity: 1_260_000, gauge: o.bus ?? ChargeGauge.NOMINAL }),
  });
}

const flatten = (units: Unit[]): Unit[] => units.flatMap((u) => (u.children ? [u, ...u.children] : [u]));
const supply = (b: ReturnType<typeof vessel>) => flatten(b.subsystems.pwr!.flows[0].units);
const demand = (b: ReturnType<typeof vessel>) => flatten(b.subsystems.pwr!.flows[1].units);
const row = (units: Unit[], name: string) => units.find((u) => u.name === name)!;

describe('the flight power section from the server (POW-26)', () => {
  it('POW-8: the bus and each battery carry their own gauge, and the bus\'s is a notice', () => {
    const calm = vessel();
    expect(calm.subsystems.pwr!.stores[0].severity).toBeUndefined();
    expect(calm.notices).toEqual([]);
    const caution = vessel({ bus: ChargeGauge.CAUTION, okto: ChargeGauge.ALERT });
    const ec = caution.subsystems.pwr!.stores[0];
    expect(ec.severity).toBe('caution');
    expect(ec.children!.find((c) => c.name === TITLES[OKTO])!.severity).toBe('warning');
    expect(ec.children!.find((c) => c.name === TITLES[ZBAT])!.severity).toBeUndefined();
    expect(caution.notices).toMatchObject([{ title: 'Charge below 30 %', severity: 'caution', ref: 'pwr/ec' }]);
    expect(vessel({ bus: ChargeGauge.ALERT }).notices).toMatchObject([{ title: 'Charge below 10 %', severity: 'warning' }]);
  });

  it('POW-8: the headline says when the charge reaches its bound', () => {
    const pwr = vessel().subsystems.pwr!;
    expect(pwr.headline(UT, pwr)).toMatch(/^−100 W {2}50% {2}empty 1h 45m$/);
  });

  it('POW-4: says how much the batteries can move at most', () => {
    const facts = vessel().subsystems.pwr!.facts;
    expect(facts.find((f) => /at most/.test(f.label))).toMatchObject({ value: '350', unit: 'W' });
  });

  it('POW-12, POW-27: a folded panel offers Extend; an extended one Retract only if it retracts', () => {
    const b = vessel({ spw: DeployState.FOLDED, ox4: DeployState.EXTENDED });
    const spw = row(supply(b), TITLES[SPW]);
    expect(spw).toMatchObject({ state: 'standby', idle: 'folded', control: { label: 'Extend' } });
    const ox4 = row(supply(b), TITLES[OX4]);
    expect(ox4.control).toBeUndefined();
    expect(ox4.sub?.label).toMatch(/^does not retract/);
    // The server is the one that refuses it: the command exists.
    expect(b.solar.get(`solar/${OX4}/retract`)).toEqual({ parts: [OX4], extended: false });
    // The group extends every folded panel.
    const group = b.subsystems.pwr!.flows[0].units[0];
    expect(group.control).toMatchObject({ id: 'solar/all/extend', label: 'Extend all' });
    expect(b.solar.get('solar/all/extend')).toEqual({ parts: [SPW], extended: true });

    const out = vessel({ spw: DeployState.EXTENDED, ox4: DeployState.EXTENDED });
    expect(row(supply(out), TITLES[SPW]).control).toMatchObject({ label: 'Retract' });
    // Retract all takes only the panels that retract.
    expect(out.solar.get('solar/all/retract')).toEqual({ parts: [SPW], extended: false });
  });

  it('POW-12: a moving panel shows how far it is unfolded and when it will be out; no button while it moves', () => {
    const b = vessel({ spw: DeployState.EXTENDING });
    const spw = row(supply(b), TITLES[SPW]);
    expect(spw.idle).toBe('extending');
    expect(spw.control).toBeUndefined();
    expect(spw.sub).toMatchObject({ label: 'unfolded', unit: '%', heading: 'out' });
    expect(sampleRamp(spw.sub!.level!, UT + 1)).toBeCloseTo(0.75);
    const back = row(supply(vessel({ spw: DeployState.RETRACTING })), TITLES[SPW]);
    expect(back.note).toBe('retracting');
    expect(back.sub?.text).toMatch(/^still giving power/);
    expect(back.sub?.heading).toBe('folded');
  });

  it('POW-10, POW-11: a panel in shadow says so; one turned down says what it could give', () => {
    expect(row(supply(vessel({ sun: false })), TITLES[STAT])).toMatchObject({ state: 'standby', idle: 'in shadow' });
    expect(row(supply(vessel()), TITLES[OX4]).sub?.label).toBe('does not retract; turned down, 230 W available');
  });

  it('POW-13: an RTG shows its output against new and its loss over a Kerbin year', () => {
    const rtg = row(supply(vessel()), TITLES[RTG]);
    expect(rtg.value).toBe(120);
    expect(rtg.sub).toMatchObject({ label: 'output', unit: '%' });
    expect(rtg.sub!.level!.value / rtg.sub!.level!.max).toBeCloseTo(0.96);
    expect(rtg.sub!.text).toBe('of 125 W new, −1.20 W a year');
  });

  it('POW-15, POW-16: a fuel cell says whether it runs and why, with its reactant store', () => {
    const idle = row(supply(vessel()), TITLES[CELL]);
    expect(idle).toMatchObject({ state: 'standby', note: 'starts below 20%' });
    expect(idle.sub).toMatchObject({ label: 'reactants', unit: 'L' });
    const running = row(supply(vessel({ cellOn: true, cellPower: 2500 })), TITLES[CELL]);
    expect(running).toMatchObject({ state: 'on', note: 'running, stops above 80%', value: 2500 });
    expect(running.sub!.text).toBeUndefined();
  });

  it('POW-41: a running cell given less than its rating is turned down, panels first', () => {
    const cell = row(supply(vessel({ cellOn: true, cellPower: 105 })), TITLES[CELL]);
    expect(cell.sub?.text).toBe('turned down');
    // Sources are listed in the order they are used: panels, RTGs, cells.
    expect(vessel().subsystems.pwr!.flows[0].units.map((u) => u.name)).toEqual(['Solar panels', TITLES[RTG], TITLES[CELL]]);
  });

  it('POW-18: loads are listed in the order they are served, and what a shortage sheds is said', () => {
    const b = vessel({ test: { on: true, power: 325 }, avionics: 5 });
    expect(b.subsystems.pwr!.flows[1].ordered).toBe(true);
    expect(b.subsystems.pwr!.flows[1].units.map((u) => u.name)).toEqual([TITLES[OKTO], TITLES[LIGHT], TITLES[OKTO]]);
    expect(demand(b)[0].note).toBe('avionics');
    const test = demand(b)[2];
    expect(test.note).toBe('test load');
    expect(test.sub?.label).toBe('gets 325 W of 1.00 kW');
    expect(b.subsystems.pwr!.facts[0]).toMatchObject({ value: '675', unit: 'W' });
  });

  it('POW-21: each test load is a switch labelled with what a click does', () => {
    const off = vessel();
    const load = demand(off).find((u) => u.control?.id.startsWith('testload/'))!;
    expect(load).toMatchObject({ state: 'off', control: { label: 'Switch on', on: false } });
    expect(off.testLoads.get(load.control!.id)).toEqual({ part: OKTO, on: true });
    const on = demand(vessel({ test: { on: true, power: 1000 } })).find((u) => u.control?.id.startsWith('testload/'))!;
    expect(on).toMatchObject({ state: 'on', value: 1000, control: { label: 'Switch off', on: true } });
  });
});

describe('the editor\'s power section (POW-28)', () => {
  const doc = craftFromWire(create(EditorCraftSchema, {
    revision: 1n,
    name: 'Budget',
    root: 1,
    parts: [
      { id: 1, title: 'OKTO', ratedPower: [{ kind: PowerDeviceKind.LOAD, watts: -5 }], batteryCapacity: 360_000 },
      { id: 2, parent: 1, title: 'SP-W', ratedPower: [{ kind: PowerDeviceKind.SOLAR_PANEL, watts: 150 }] },
      { id: 3, parent: 1, title: 'SP-W', ratedPower: [{ kind: PowerDeviceKind.SOLAR_PANEL, watts: 150 }] },
      { id: 4, parent: 1, title: 'Wheel', ratedPower: [{ kind: PowerDeviceKind.REACTION_WHEEL, watts: -25 }] },
      { id: 5, parent: 1, title: 'Z-100', batteryCapacity: 900_000 },
    ],
    stages: [],
    powerBudget: { generation: 300, consumption: 30, storage: 1_260_000 },
  }));

  it('groups the parts\' rated figures by kind, in the old view\'s order, with the batteries\' capacity', () => {
    const pwr = designPower(doc).subsystem!;
    expect(pwr.flows[0].units.map((u) => [u.name, u.value, u.count])).toEqual([['Solar panels', 300, 2]]);
    expect(pwr.flows[1].units.map((u) => [u.name, u.value])).toEqual([['OKTO', 5], ['Wheel', 25]]);
    expect(pwr.stores[0].amount.max).toBe(1_260_000);
    expect(pwr.headline(0, pwr)).toBe('300 W against 30.0 W  1.26 MJ stored');
  });

  it('POW-60: the budget says the balance and how long the batteries alone carry the loads', () => {
    expect(budgetFacts({ generation: 300, consumption: 30, storage: 1_260_000 })).toEqual([
      { label: 'Surplus at rated figures', value: '270', unit: 'W' },
      { label: 'Batteries alone carry the loads for', value: '1d 5h' },
    ]);
    expect(budgetFacts({ generation: 0, consumption: 30, storage: 0 })[1].value).toBe('no battery');
    expect(budgetFacts({ generation: 10, consumption: 30, storage: 0 })[0].label).toBe('Deficit at rated figures');
  });
});

describe('per-stage delta-v in the stack (STAGE-29, STAGE-52, STAGE-60)', () => {
  const wire = (problem = '') => craftFromWire(create(EditorCraftSchema, {
    revision: 1n,
    name: 'Two',
    root: 1,
    parts: [{ id: 1, title: 'A', stageable: true, engine: true, stage: 7 }, { id: 2, parent: 1, title: 'B', stageable: true, engine: true, stage: 8 }],
    stages: [
      { id: 7, parts: [1], preview: problem ? {} : { deltaV: 1800.4, twr: 1.523, burnTime: 60 } },
      { id: 8, parts: [2], preview: problem ? {} : { deltaV: 2400.6, twr: 12.34, burnTime: 90 } },
    ],
    previewProblem: problem,
  }));

  it('each stage carries what is left from its ignition, and the craft its total', () => {
    const built = buildStaging(wire());
    expect(built.stages.map((s) => s.deltaVFromHere)).toEqual([1800.4 + 2400.6, 2400.6]);
    expect(built.deltaV).toBeCloseTo(4201);
    expect(stagingHeadline({ status: 'ready', ...built })).toBe('2 stages  Δv 4,201 m/s');
  });

  it('STAGE-52: a craft that cannot be burnt has no delta-v anywhere', () => {
    const built = buildStaging(wire('it uses a part with no Nova definition'));
    expect(built.deltaV).toBeUndefined();
    expect(built.stages.every((s) => s.deltaVFromHere === undefined)).toBe(true);
    expect(stagingHeadline({ status: 'ready', ...built })).toBe('2 stages');
  });

  it('writes the figures as the old stack did: whole m/s grouped, TWR to two places, a dash for none', () => {
    expect(fmtDeltaV(12345.6)).toBe('12,346');
    expect(fmtDeltaV(0)).toBe('—');
    expect(fmtTwr(1.523)).toBe('1.52');
    expect(fmtTwr(12.34)).toBe('12.3');
    expect(fmtTwr(123.4)).toBe('123');
    expect(fmtTwr(0)).toBe('—');
  });
});

describe('part information from the catalogue (EDIT-36, ENG-22, ENG-26)', () => {
  it('an engine reads as its class with thrust, specific impulse, gimbal and propellants', () => {
    const sheet = partSheet(partDefFromWire(create(PartInfoSchema, {
      name: 'liquidEngine2.v2', title: 'LV-T45 "Swivel" Liquid Fuel Engine', dryMass: 1500,
      engine: { class: 'booster', maxThrust: 215_000, isp: 310, gimbalRange: 3, propellants: [{ resource: 'RP-1', fraction: 0.4 }, { resource: 'Liquid Oxygen', fraction: 0.6 }] },
    })));
    expect(sheet.kind).toBe('Booster engine');
    expect(sheet.headline.map((f) => f.value)).toEqual(['215 kN', '310 s', expect.stringContaining('LOX')]);
    expect(sheet.groups[0].figures.map((f) => f.label)).toEqual(['Thrust', 'Specific impulse', 'Gimbal', 'Mass flow']);
    expect(sheet.groups[0].figures[3].value).toBe('70.7 kg/s');
    expect(sheet.groups[0].propellants!.map((p) => p.share)).toEqual(['40%', '60%']);
    expect(sheet.dryMass).toBe('1.50 t');
  });

  it('a probe core reads as a command part with its avionics and battery', () => {
    const sheet = partSheet(partDefFromWire(create(PartInfoSchema, {
      name: 'probeCoreOcto.v2', title: 'Probodobodyne OKTO', dryMass: 100, command: true,
      ratedPower: [{ kind: PowerDeviceKind.LOAD, watts: -5 }], batteryCapacity: 360_000,
    })));
    expect(sheet.kind).toBe('Command part');
    expect(sheet.headline).toEqual([{ label: 'Avionics', value: '5.00 W' }, { label: 'Battery', value: '360 kJ' }]);
    expect(sheet.groups.map((g) => g.label)).toEqual(['Battery', 'Avionics', 'Command']);
  });
});
