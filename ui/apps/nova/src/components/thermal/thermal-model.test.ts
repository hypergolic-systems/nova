import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
  CoolantStatusSchema,
  CoolerHeatSchema,
  DeploySchema,
  DeployState,
  EditorCraftSchema,
  EvaporatorStatusSchema,
  FuelCellHeatSchema,
  PartNodeSchema,
  RadiatorStatusSchema,
  RampSchema,
  RtgThermalSchema,
  VesselStructureSchema,
  VesselThermalSchema,
} from '@nova/topic-client/proto';
import { craftFromWire } from '../../staging/wire';
import { thermalFromPreview, thermalFromServer } from './thermal-model';

const structure = create(VesselStructureSchema, {
  vessel: 3,
  parts: [
    create(PartNodeSchema, { id: 1, name: 'rtg', title: 'PB-NUK' }),
    create(PartNodeSchema, { id: 2, name: 'rad', title: 'Folding Radiator' }),
    create(PartNodeSchema, { id: 4, name: 'tank', title: 'CT-2 Cryogenic Tank' }),
    create(PartNodeSchema, { id: 5, name: 'evaporator', title: 'Coolant Evaporator' }),
    create(PartNodeSchema, { id: 6, name: 'cell', title: 'Fuel Cell' }),
  ],
});

const rtg = (held: number, rate: number) =>
  create(RtgThermalSchema, {
    part: 1, heat: 1875, passive: 1800, outlet: 0, thermalMass: 2000, maxTempC: 525,
    held: create(RampSchema, { ut: 100, value: held, rate, min: 0, max: 2000 * 525 }),
  });

describe('the Thermal section from the server (THERM-6)', () => {
  it('THERM-4: an RTG warming shows its temperature, rate and time to its limit; its gauge is the headroom left', () => {
    const m = thermalFromServer(create(VesselThermalSchema, { vessel: 3, rtgs: [rtg(100_000, 75)] }), structure, 200);
    const r = m.rtgs[0];
    expect(r.title).toBe('PB-NUK');
    expect(r.tempC).toBeCloseTo((100_000 + 75 * 100) / 2000);
    expect(r.rateCps).toBeCloseTo(75 / 2000);
    expect(r.toLimit).toBeCloseTo((2000 * 525 - 107_500) / 75);
    expect(r.headroom).toBeCloseTo(1 - 107_500 / (2000 * 525));
  });

  it('THERM-4: an RTG at its limit or cooling has no time to its limit', () => {
    expect(thermalFromServer(create(VesselThermalSchema, { vessel: 3, rtgs: [rtg(2000 * 525, 0)] }), structure, 200).rtgs[0]).toMatchObject({ toLimit: undefined, headroom: 0 });
  });

  it('THERM-3: a folded radiator offers EXT, an extended retractable one RET, a moving or fixed one nothing', () => {
    const rad = (part: number, state?: DeployState, retractable = true) =>
      create(RadiatorStatusSchema, { part, capacity: 500, deploy: state === undefined ? undefined : create(DeploySchema, { state, retractable }) });
    const m = thermalFromServer(create(VesselThermalSchema, {
      vessel: 3,
      radiators: [rad(2, DeployState.FOLDED), rad(2, DeployState.EXTENDED), rad(2, DeployState.EXTENDING), rad(2), rad(2, DeployState.EXTENDED, false)],
    }), structure, 0);
    expect(m.radiators.map((r) => r.control?.label)).toEqual(['EXT', 'RET', undefined, undefined, undefined]);
  });

  it('TANK-14: a cooler giving less heat than its stage asks is held back', () => {
    const m = thermalFromServer(create(VesselThermalSchema, {
      vessel: 3,
      coolers: [create(CoolerHeatSchema, { part: 4, heat: 1, wanted: 4.09 }), create(CoolerHeatSchema, { part: 4, heat: 4.09, wanted: 4.09 })],
    }), structure, 0);
    expect(m.coolers.map((c) => [c.title, c.heldBack])).toEqual([['CT-2 Cryogenic Tank', true], ['CT-2 Cryogenic Tank', false]]);
  });
});

/** 100 L of ammonia, `warm` of the way to its limit at UT 100. */
const CAPACITY = 11_280_000;
const coolant = (warm: number, rate: number) =>
  create(CoolantStatusSchema, {
    litres: 100, capacity: CAPACITY,
    cold: create(RampSchema, { ut: 100, value: (1 - warm) * CAPACITY, rate, min: 0, max: CAPACITY }),
  });
const withCoolant = (warm: number, rate: number, ut = 100) =>
  thermalFromServer(create(VesselThermalSchema, { vessel: 3, coolant: coolant(warm, rate) }), structure, ut).coolant!;

describe('the coolant and what cools it (THERM-6, THERM-7, THERM-8)', () => {
  it('THERM-7: coolant taking heat in is warming, with the time until it is all warm', () => {
    const c = withCoolant(0.41, -500);
    expect(c).toMatchObject({ litres: 100, state: 'warming' });
    expect(c.warm).toBeCloseTo(0.41);
    expect(c.eta).toBeCloseTo((0.59 * CAPACITY) / 500); // 13 310 s
    // The same frame, later: warmer, and that much less time left.
    const later = withCoolant(0.41, -500, 1100);
    expect(later.warm).toBeCloseTo(0.41 + 500_000 / CAPACITY);
    expect(later.eta).toBeCloseTo(c.eta! - 1000);
  });

  it('THERM-7: coolant giving heat back is cooling, with the time until it is cold', () => {
    const c = withCoolant(0.41, 500);
    expect(c.state).toBe('cooling');
    expect(c.eta).toBeCloseTo((0.41 * CAPACITY) / 500);
  });

  it('THERM-7: at either end, or at a standstill, it is steady and has no time', () => {
    for (const [warm, rate, ut] of [[0, 0, 100], [1, 0, 100], [0.4, 0, 100], [0.41, -500, 1e9], [0.41, 500, 1e9]] as const) {
      const c = withCoolant(warm, rate, ut);
      expect([c.state, c.eta]).toEqual(['steady', undefined]);
    }
  });

  it('THERM-1: with no ammonia aboard there is no coolant to show', () => {
    expect(thermalFromServer(create(VesselThermalSchema, { vessel: 3 }), structure, 0).coolant).toBeUndefined();
  });

  it('THERM-8: an evaporator asks to be switched the other way, and says what it spends', () => {
    const evaporator = (on: boolean) => create(EvaporatorStatusSchema, { part: 5, on, cooling: on ? 7200 : 0, rated: 25_000, litresPerS: on ? 0.01 : 0 });
    const row = (on: boolean) => thermalFromServer(create(VesselThermalSchema, { vessel: 3, evaporators: [evaporator(on)] }), structure, 0).evaporators[0];
    expect(row(false)).toMatchObject({ title: 'Coolant Evaporator', on: false, cooling: 0, rated: 25_000, control: { parts: [5], on: true } });
    expect(row(true)).toMatchObject({ on: true, cooling: 7200, control: { parts: [5], on: false } });
    expect(row(true).litresPerHour).toBeCloseTo(36);
  });

  it('POW-14: a fuel cell is a heat source by its title', () => {
    const m = thermalFromServer(create(VesselThermalSchema, { vessel: 3, fuelCells: [create(FuelCellHeatSchema, { part: 6, heat: 1667 })], made: 1667 }), structure, 0);
    expect(m.cells).toEqual([{ part: 6, title: 'Fuel Cell', heat: 1667, heldBack: false }]);
  });

  it('THERM-6: a cell is held back when the server says so, never by its figures', () => {
    const cell = (heat: number, heldBack: boolean) => create(FuelCellHeatSchema, { part: 6, heat, heldBack });
    const m = thermalFromServer(create(VesselThermalSchema, { vessel: 3, fuelCells: [cell(0, true), cell(0, false)] }), structure, 0);
    expect(m.cells.map((c) => c.heldBack)).toEqual([true, false]);
  });

  it('THERM-6: what the evaporators take is totalled by itself, neither made nor rejected', () => {
    const evaporator = (cooling: number) => create(EvaporatorStatusSchema, { part: 5, on: true, cooling, rated: 25_000 });
    const m = thermalFromServer(create(VesselThermalSchema, { vessel: 3, made: 30_000, rejecting: 5000, evaporators: [evaporator(20_000), evaporator(5000)] }), structure, 0);
    expect([m.made, m.rejecting, m.evaporating]).toEqual([30_000, 5000, 25_000]);
    expect(thermalFromServer(create(VesselThermalSchema, { vessel: 3 }), structure, 0).evaporating).toBe(0);
  });

  it('THERM-8: an evaporator with no ammonia aboard is dry, on or off', () => {
    const rows = (withAmmonia: boolean) => [true, false].map((on) => thermalFromServer(create(VesselThermalSchema, {
      vessel: 3, coolant: withAmmonia ? coolant(0.5, 0) : undefined, evaporators: [create(EvaporatorStatusSchema, { part: 5, on, rated: 25_000 })],
    }), structure, 0).evaporators[0].dry);
    expect(rows(false)).toEqual([true, true]);
    expect(rows(true)).toEqual([false, false]);
  });

  it('THERM-2: a radiator that sunlight costs something shows what it would do at its best', () => {
    const rad = (capacity: number, rated: number) => create(RadiatorStatusSchema, { part: 2, capacity, rated, out: true });
    const m = thermalFromServer(create(VesselThermalSchema, { vessel: 3, radiators: [rad(623, 1000), rad(1000, 1000)] }), structure, 0);
    expect(m.radiators.map((r) => [r.capacity, r.best])).toEqual([[623, 1000], [1000, undefined]]);
  });
});

describe('the editor\'s thermal budget (THERM-9)', () => {
  const craft = (thermalBudget?: { made: number; rejectedVacuum: number; rejectedSunlit: number; coolantJ: number; evaporators: number }) =>
    thermalFromPreview({ doc: craftFromWire(create(EditorCraftSchema, { revision: 1n, name: 'Kettle', root: 1, parts: [], stages: [], thermalBudget })) });
  const none = { made: 0, rejectedVacuum: 0, rejectedSunlit: 0, coolantJ: 0, evaporators: 0 };

  it('says how long the coolant takes what the radiators leave, by the worse of their two figures', () => {
    const b = craft({ ...none, made: 1667, rejectedVacuum: 1000, rejectedSunlit: 623, coolantJ: CAPACITY })!;
    expect(b.short).toBeCloseTo(1044);
    expect(b.lasts).toBeCloseTo(CAPACITY / 1044);
  });

  it('has nothing to last when the radiators cope', () => {
    const b = craft({ ...none, made: 600, rejectedVacuum: 1000, rejectedSunlit: 623, coolantJ: CAPACITY })!;
    expect(b.short).toBeCloseTo(-23);
    expect(b.lasts).toBeUndefined();
  });

  it('radiators that match the heat but for rounding are not short of it', () => {
    const made = 0.1 + 0.2; // 0.30000000000000004
    const b = craft({ ...none, made: made * 1000, rejectedVacuum: 300, rejectedSunlit: 300, coolantJ: CAPACITY })!;
    expect(b.short).toBe(0);
    expect(b.lasts).toBeUndefined();
  });

  it('without coolant a shortfall lasts no time', () => {
    expect(craft({ ...none, made: 1667 })!.lasts).toBe(0);
  });

  it('is nothing for a craft with no heat, no cooling and no coolant, or before the server has one', () => {
    expect(craft(none)).toBeUndefined();
    expect(craft()).toBeUndefined();
  });
});
