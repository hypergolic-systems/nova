// What the part information popup shows, from a part's catalogue entry:
// each test names the rule it holds (specs/design/editor.md, engines.md).

import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { PartInfoSchema, PowerDeviceKind } from '@nova/topic-client/proto';
import { partDefFromWire, partSheet } from './part-info';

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

  it('an antenna reads its radio figures from CATALOG (COMM-18)', () => {
    const sheet = partSheet(partDefFromWire(create(PartInfoSchema, {
      name: 'mediumDishAntenna', title: 'Communotron DTS-M1', dryMass: 50,
      antenna: { txPowerW: 50, gain: 40, maxRateBps: 2_000, refDistanceM: 40_000_000, deployable: true, retractable: true },
    })));
    expect(sheet.kind).toBe('Antenna');
    expect(sheet.headline.map((f) => f.label)).toEqual(['Max rate', 'Ref dist', 'Tx']);
    expect(sheet.groups[0].label).toBe('Antenna');
    expect(sheet.groups[0].hint).toBe('deployable');
    expect(sheet.groups[0].figures.map((f) => f.label)).toEqual(['Max rate', 'Ref distance', 'Tx power', 'Gain']);
  });
});
