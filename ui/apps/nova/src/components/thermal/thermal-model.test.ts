import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
  CoolerHeatSchema,
  DeploySchema,
  DeployState,
  PartNodeSchema,
  RadiatorStatusSchema,
  RampSchema,
  RtgThermalSchema,
  VesselStructureSchema,
  VesselThermalSchema,
} from '@nova/topic-client/proto';
import { thermalFromServer } from './thermal-model';

const structure = create(VesselStructureSchema, {
  vessel: 3,
  parts: [
    create(PartNodeSchema, { id: 1, name: 'rtg', title: 'PB-NUK' }),
    create(PartNodeSchema, { id: 2, name: 'rad', title: 'Folding Radiator' }),
    create(PartNodeSchema, { id: 4, name: 'tank', title: 'CT-2 Cryogenic Tank' }),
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
