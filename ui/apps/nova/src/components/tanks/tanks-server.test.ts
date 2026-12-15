// The Tanks section's model from nova-server's VESSEL_TANKS topic: each
// tank part named by its title, with its resources summed over the part's
// slices, levels in litres and rates in litres per second at the clock's
// UT. The fixture is the one `vessel/adapters/adapters.test.ts` serves.

import { describe, expect, it } from 'vitest';
import type { PartTanks } from '@nova/topic-client/proto';
import { buildTankModel } from './tanks-model';

const UT = 5_000;
const TANKS = [
  {
    part: 20,
    title: 'CT-2 Cryogenic Tank',
    slices: [
      { resource: 'Liquid Hydrogen', capacity: 2000, amount: 1310, rate: -0.5, tier: 2, stage: 1, maxStage: 1, boiloff: 0.01 },
      { resource: 'Liquid Oxygen', capacity: 1000, amount: 640, rate: -0.25, tier: 0, stage: 0, maxStage: 0, boiloff: 0 },
    ],
  },
  {
    part: 21,
    title: 'FL-T400 Tank',
    slices: [{ resource: 'Liquid Oxygen', capacity: 400, amount: 100, rate: -0.25, tier: 0, stage: 0, maxStage: 0, boiloff: 0 }],
  },
];

/** As nova-server serves it: tanks keyed by part, amounts as ramps. */
function served(): Map<number, PartTanks> {
  const tanks = new Map<number, PartTanks>();
  for (const t of TANKS) {
    tanks.set(t.part, {
      part: t.part,
      slices: t.slices.map((s, i) => ({
        tank: 0, slice: i, resource: s.resource, capacity: s.capacity, tier: s.tier, coolingStage: s.stage, coolingMaxStage: s.maxStage, boiloffRate: s.boiloff,
        amount: { ut: UT, value: s.amount, rate: s.rate, min: 0, max: s.capacity },
      })),
    } as unknown as PartTanks);
  }
  return tanks;
}

/** The vessel's structure: a pod first, then the tanks in tree order. */
const STRUCTURE = [{ id: 10, title: 'Mk1 Command Pod' }, { id: 21, title: 'FL-T400 Tank' }, { id: 20, title: 'CT-2 Cryogenic Tank' }];

const shape = (m: ReturnType<typeof buildTankModel>) =>
  m.map((p) => ({ id: p.id, title: p.title, resources: p.resources.map((r) => [r.resourceId, r.contents, r.capacity, r.rate]) }));

describe('the Tanks section from nova-server', () => {
  it('lists each tank part by title, in structure order, with its resources in litres and L/s', () => {
    expect(shape(buildTankModel(served(), UT, STRUCTURE))).toEqual([
      { id: '21', title: 'FL-T400 Tank', resources: [['Liquid Oxygen', 100, 400, -0.25]] },
      {
        id: '20',
        title: 'CT-2 Cryogenic Tank',
        resources: [['Liquid Hydrogen', 1310, 2000, -0.5], ['Liquid Oxygen', 640, 1000, -0.25]],
      },
    ]);
  });

  it('moves the levels along their rates between frames, and holds them within the tank', () => {
    const later = buildTankModel(served(), UT + 100, STRUCTURE);
    expect(later[0].resources[0].contents).toBeCloseTo(75);
    expect(later[1].resources[0].contents).toBeCloseTo(1260);
    // Long after the FL-T400 ran dry: empty, not negative, and no longer draining.
    const dry = buildTankModel(served(), UT + 1_000, STRUCTURE);
    expect(dry[0].resources[0].contents).toBe(0);
    expect(dry[0].resources[0].rate).toBe(0);
  });

  it('gives boil-off per day, and a cooler to switch only where the insulation has one', () => {
    const sent: unknown[] = [];
    const m = buildTankModel(served(), UT, STRUCTURE, (part, tank, slice, stage) => sent.push({ part, tank, slice, stage }));
    const lh2 = m[1].resources[0];
    expect(lh2.boiloffLitresPerDay).toBeCloseTo(864);
    expect(lh2.boiloffCapacity).toBe(2000);
    expect(lh2.cooling).toMatchObject({ tier: 2, stage: 1, maxStage: 1 });
    expect(m[1].resources[1].cooling).toBeUndefined();
    // Cycling from the top stage wraps to off.
    lh2.cooling!.cycle();
    expect(sent).toEqual([{ part: 20, tank: 0, slice: 0, stage: 0 }]);
  });

  it('shows nothing while the tanks topic is absent, or before the structure names the parts', () => {
    expect(buildTankModel(undefined, UT, STRUCTURE)).toEqual([]);
    expect(buildTankModel(served(), UT, undefined)).toEqual([]);
  });

  it('leaves out a part with no tanks, and a slice the server sent no amount for', () => {
    const tanks = served();
    tanks.set(30, { part: 30, slices: [{ tank: 0, slice: 0, resource: 'Xenon', capacity: 50 }] } as unknown as PartTanks);
    const m = buildTankModel(tanks, UT, [...STRUCTURE, { id: 30, title: 'PB-X50R Xenon Container' }]);
    expect(m.map((p) => p.title)).toEqual(['FL-T400 Tank', 'CT-2 Cryogenic Tank', 'PB-X50R Xenon Container']);
    expect(m[2].resources).toEqual([]);
  });
});
