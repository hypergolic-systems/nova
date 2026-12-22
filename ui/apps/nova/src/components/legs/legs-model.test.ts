import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { LegSchema, LegState, PartNodeSchema, VesselLegsSchema, VesselStructureSchema } from '@nova/topic-client/proto';
import { legsFromServer } from './legs-model';

const structure = create(VesselStructureSchema, { vessel: 3, parts: [create(PartNodeSchema, { id: 1, name: 'leg', title: 'LT-1' })] });
const leg = (part: number, x: Partial<{ state: LegState; extended: boolean; position: number; down: boolean; load: number; pressed: number }>) =>
  create(LegSchema, { part, strength: 100_000, travel: 0.8, ...x });
const of = (...legs: ReturnType<typeof leg>[]) => legsFromServer(create(VesselLegsSchema, { vessel: 3, legs }), structure);

describe('the Landing legs section from the server', () => {
  it('LEG-1: the chip for all asks for out until every leg was asked out, then for in', () => {
    expect(of(leg(1, { extended: false }), leg(2, { extended: true })).all).toEqual({ extend: true, label: 'EXT' });
    expect(of(leg(1, { extended: true }), leg(2, { extended: true })).all).toEqual({ extend: false, label: 'RET' });
  });

  it('LEG-1: a leg on its way can be turned back', () => {
    expect(of(leg(1, { state: LegState.EXTENDING, extended: true, position: 0.4 })).legs[0]).toMatchObject({ note: 'extending 40 %', control: { extend: false, label: 'RET' } });
  });

  it('LEG-17: what it bears against its strength, how much of its travel is used, and that it is stalled', () => {
    const row = of(leg(1, { state: LegState.STALLED, extended: true, position: 0.75, down: true, load: 25_000, pressed: 0.2 })).legs[0];
    expect(row).toMatchObject({ title: 'LT-1', stalled: true, note: 'stalled 75 %', loaded: 0.25 });
    expect(row.used).toBeCloseTo(0.25);
    expect(of(leg(1, { state: LegState.OUT, extended: true, down: true })).legs[0].note).toBe('on the ground');
  });

  it('has nothing to show for a vessel with no legs', () => {
    expect(legsFromServer(undefined, structure).legs).toEqual([]);
  });
});
