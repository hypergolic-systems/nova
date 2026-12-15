// The editor's power section and the editor's other previews: each test
// names the rule it holds (specs/design/power.md, staging.md, editor.md,
// engines.md). The flight power section's tests are on its model, in
// components/power/power-model.test.ts.

import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { EditorCraftSchema, PartInfoSchema, PowerDeviceKind } from '@nova/topic-client/proto';
import { partDefFromWire, partSheet } from '../../craft/part-info';
import { buildStaging } from '../../staging/build';
import { fmtDeltaV, fmtTwr, stagingHeadline } from '../../staging/model';
import { craftFromWire } from '../../staging/wire';
import { budgetFacts, designPower } from './editor-build';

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
