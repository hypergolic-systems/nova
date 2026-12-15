// The editor's power section, drawn by the old PowerView in its editor
// mode, from the server's preview on EDITOR_CRAFT: each part's rated
// figures and the budget the server summed (specs/design/power.md POW-28,
// POW-60). Nothing here is worked out from a table of the UI's own.

import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { EditorCraftSchema, PowerDeviceKind } from '@nova/topic-client/proto';
import { craftFromWire } from '../../staging/wire';
import { hasPower, powerFromPreview } from './power-model';

const budget = (parts: object[], powerBudget?: { generation: number; consumption: number; storage: number }) =>
  craftFromWire(create(EditorCraftSchema, { revision: 1n, name: 'Budget', root: 1, parts, stages: [], powerBudget }));

describe('the editor\'s power section from the server\'s preview (POW-28)', () => {
  const doc = budget(
    [
      { id: 1, title: 'OKTO', ratedPower: [{ kind: PowerDeviceKind.LOAD, watts: -5 }], batteryCapacity: 360_000 },
      { id: 2, parent: 1, title: 'SP-W', ratedPower: [{ kind: PowerDeviceKind.SOLAR_PANEL, watts: 150 }] },
      { id: 3, parent: 1, title: 'SP-W', ratedPower: [{ kind: PowerDeviceKind.SOLAR_PANEL, watts: 150 }] },
      { id: 4, parent: 1, title: 'PB-NUK', ratedPower: [{ kind: PowerDeviceKind.RTG, watts: 75 }] },
      { id: 5, parent: 1, title: 'Fuel Cell', ratedPower: [{ kind: PowerDeviceKind.FUEL_CELL, watts: 300 }] },
      { id: 6, parent: 1, title: 'Wheel', ratedPower: [{ kind: PowerDeviceKind.REACTION_WHEEL, watts: -25 }] },
      { id: 7, parent: 1, title: 'CT-2', ratedPower: [{ kind: PowerDeviceKind.CRYOCOOLER, watts: -12 }] },
      { id: 8, parent: 1, title: 'Lamp', ratedPower: [{ kind: PowerDeviceKind.LIGHT, watts: -3 }] },
      { id: 9, parent: 1, title: 'Leg', ratedPower: [{ kind: PowerDeviceKind.LANDING_LEG, watts: -20 }] },
      { id: 10, parent: 1, title: 'Leg', ratedPower: [{ kind: PowerDeviceKind.LANDING_LEG, watts: -20 }] },
      { id: 11, parent: 1, title: 'Z-100', batteryCapacity: 900_000 },
      // A debugging aid, not part of the budget (issue #115).
      { id: 12, parent: 1, title: 'Probe', ratedPower: [{ kind: PowerDeviceKind.TEST_LOAD, watts: -50 }] },
    ],
    { generation: 675, consumption: 85, storage: 1_260_000 },
  );
  const m = powerFromPreview({ doc });

  it('is the editor\'s: rated figures, no gauges and no controls', () => {
    expect(m.editor).toBe(true);
    const rows = [...(m.generation?.rows ?? []), ...(m.generation?.solar?.rows ?? []), ...(m.consumption?.rows ?? [])];
    expect(rows.every((r) => r.control === undefined)).toBe(true);
  });

  it('POW-28: generation is each panel\'s rating, each RTG new and each fuel cell at full, under the server\'s total', () => {
    expect(m.generation!.total).toBe(675);
    expect(m.generation!.solar!.rows.map((r) => [r.title, r.current, r.partIds])).toEqual([['SP-W', 150, ['2']], ['SP-W', 150, ['3']]]);
    expect(m.generation!.solar!.current).toBe(300);
    expect(m.generation!.rows.map((r) => [r.kind, r.title, r.current])).toEqual([['rtg', 'PB-NUK', 75], ['fuelCell', 'Fuel Cell', 300]]);
  });

  it('POW-28: consumption is each load at its rating, the legs as one row, the coolers last, under the server\'s total', () => {
    expect(m.consumption!.total).toBe(85);
    expect(m.consumption!.rows.map((r) => [r.kind, r.title, r.rate])).toEqual([
      ['command', 'OKTO', 5],
      ['wheel', 'Wheel', 25],
      ['light', 'Lamp', 3],
      ['leg', 'Landing Legs (2)', 40],
      ['cooler', 'CT-2', 12],
    ]);
    // The test load is not a player's device: not a row, not counted.
    expect(m.consumption!.rows.some((r) => r.title === 'Probe')).toBe(false);
  });

  it('POW-28: storage is each battery\'s capacity and their total', () => {
    expect(m.storage!.capacity).toBe(1_260_000);
    expect(m.storage!.batteries.map((b) => [b.title, b.capacity])).toEqual([['OKTO', 360_000], ['Z-100', 900_000]]);
  });

  it('POW-60: the balance at rated figures and how long the batteries alone carry the loads', () => {
    expect(m.consumption!.facts).toEqual([
      { label: 'Surplus at rated figures', watts: 590 },
      // 1.26 MJ over 85 W.
      { label: 'Batteries alone carry the loads for', watts: 0, text: '4h 07m' },
    ]);
    const poor = powerFromPreview({ doc: budget([{ id: 1, title: 'OKTO', ratedPower: [{ kind: PowerDeviceKind.LOAD, watts: -5 }] }], { generation: 0, consumption: 5, storage: 0 }) });
    expect(poor.consumption!.facts).toEqual([
      { label: 'Deficit at rated figures', watts: 5 },
      { label: 'Batteries alone carry the loads for', watts: 0, text: 'no battery' },
    ]);
  });

  it('is vacant with no document, no budget yet, or a craft with nothing electrical (Review Focus 4)', () => {
    expect(hasPower(powerFromPreview({ doc: undefined }))).toBe(false);
    expect(hasPower(powerFromPreview({ doc: budget([{ id: 1, title: 'OKTO', ratedPower: [{ kind: PowerDeviceKind.LOAD, watts: -5 }] }]) }))).toBe(false);
    expect(hasPower(powerFromPreview({ doc: budget([], { generation: 0, consumption: 0, storage: 0 }) }))).toBe(false);
    expect(hasPower(powerFromPreview({ doc: budget([{ id: 1, title: 'Strut' }], { generation: 0, consumption: 0, storage: 0 }) }))).toBe(false);
  });
});
