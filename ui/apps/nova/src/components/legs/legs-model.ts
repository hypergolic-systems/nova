// The flight rack's Landing legs section from nova-server's VESSEL_LEGS
// (specs/design/landing-legs.md LEG-1, LEG-17), titled from
// VESSEL_STRUCTURE. Pure: the view draws what this returns.

import { LegState, type VesselLegs, type VesselStructure } from '@nova/topic-client/proto';

export interface LegRow {
  part: number;
  title: string;
  /** What it is doing, in words; undefined for one out and standing by. */
  note?: string;
  stalled: boolean;
  /** What it bears against its strength, 0 to 1, and in newtons. */
  loaded: number;
  load: number;
  /** How much of its travel is used, 0 to 1. */
  used: number;
  /** What its chip asks for: the other end of its way from the one asked last. */
  control: { extend: boolean; label: 'EXT' | 'RET' };
}

export interface LegsModel {
  legs: LegRow[];
  /** What the chip for all asks for: out, unless every leg was asked out. */
  all: { extend: boolean; label: 'EXT' | 'RET' };
}

const control = (extend: boolean): LegRow['control'] => ({ extend, label: extend ? 'EXT' : 'RET' });
const share = (x: number, of: number): number => (of > 0 ? Math.min(1, Math.max(0, x / of)) : 0);

export function legsFromServer(l: VesselLegs | undefined, structure: VesselStructure | undefined): LegsModel {
  const legs = l?.legs ?? [];
  const titles = new Map<number, string>();
  if (l && structure?.vessel === l.vessel) for (const p of structure.parts) titles.set(p.id, p.title || p.name);
  return {
    legs: legs.map((x): LegRow => {
      const way = `${Math.round(x.position * 100)} %`;
      const note =
        x.state === LegState.FOLDED ? 'folded'
        : x.state === LegState.EXTENDING ? `extending ${way}`
        : x.state === LegState.RETRACTING ? `retracting ${way}`
        : x.state === LegState.STALLED ? `stalled ${way}`
        : x.down ? 'on the ground' : undefined;
      return {
        part: x.part,
        title: titles.get(x.part) ?? 'Landing leg',
        note,
        stalled: x.state === LegState.STALLED,
        loaded: share(x.load, x.strength),
        load: x.load,
        used: share(x.pressed, x.travel),
        control: control(!x.extended),
      };
    }),
    all: control(!legs.every((x) => x.extended)),
  };
}
