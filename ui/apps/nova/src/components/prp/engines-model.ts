// The Propulsion section's engine rows, from nova-server's VESSEL_PROPULSION
// (specs/design/engines.md ENG-20, ENG-16) and the vessel's structure for
// titles. Pure: the view draws what this returns.

import { EngineState, type VesselPropulsion, type VesselStructure } from '@nova/topic-client/proto';

/** How a row is coloured: muted, working, caution, alarm. */
export type EngineZone = 'cool' | 'normal' | 'caution' | 'danger';

export interface EngineRowModel {
  part: number;
  title: string;
  /** The state in a word (ENG-20). */
  label: 'BURN' | 'IDLE' | 'FLAME' | 'OFF';
  zone: EngineZone;
  /** Not ignited: drawn dim. */
  off: boolean;
  thrustKn: number;
  ratedKn: number;
  /** What the state means, for the row's title. */
  meaning: string;
  /** STOP or START (ENG-11): offered on an ignited liquid engine, never on
   *  a solid motor or one whose stage has not fired. `running` is what the
   *  engine is now; the chip asks for the other. */
  control?: { running: boolean };
}

export interface EnginesModel {
  rows: EngineRowModel[];
  /** Engines burning, for the section's summary. */
  burning: number;
  /** Engines flamed out: the section's summary says so in caution. */
  flamedOut: number;
}

const STATES: Record<number, Pick<EngineRowModel, 'label' | 'zone' | 'meaning'>> = {
  [EngineState.BURNING]: { label: 'BURN', zone: 'normal', meaning: 'Burning' },
  [EngineState.IDLE]: { label: 'IDLE', zone: 'cool', meaning: 'Ignited, throttle at zero' },
  [EngineState.FLAMED_OUT]: { label: 'FLAME', zone: 'caution', meaning: 'Flamed out: no propellant reaches it' },
  [EngineState.OFF]: { label: 'OFF', zone: 'cool', meaning: 'Not ignited: its stage has not fired' },
};

export function enginesFromServer(p: VesselPropulsion | undefined, structure: VesselStructure | undefined): EnginesModel {
  if (!p) return { rows: [], burning: 0, flamedOut: 0 };
  const titles = new Map<number, string>();
  if (structure && structure.vessel === p.vessel) for (const part of structure.parts) titles.set(part.id, part.title || part.name);
  const rows = p.engines.map((e): EngineRowModel => {
    const s = STATES[e.state] ?? STATES[EngineState.OFF];
    return {
      part: e.part,
      title: titles.get(e.part) ?? 'Engine',
      ...s,
      off: e.state === EngineState.OFF,
      thrustKn: e.thrust / 1000,
      ratedKn: e.ratedThrust / 1000,
      meaning: e.shutDown
        ? 'Shut down: ignores the throttle until started again'
        : e.solid && e.state === EngineState.BURNING ? 'Burning until its propellant is gone (solid motor)' : s.meaning,
      control: e.solid || (e.state === EngineState.OFF && !e.shutDown) ? undefined : { running: !e.shutDown },
    };
  });
  return {
    rows,
    burning: rows.filter((r) => r.label === 'BURN').length,
    flamedOut: rows.filter((r) => r.label === 'FLAME').length,
  };
}

/** Thrust in kN, to three significant places or so. */
export function fmtThrust(kn: number): string {
  if (Math.abs(kn) < 0.001) return '0.000';
  if (Math.abs(kn) < 0.1) return kn.toFixed(3);
  if (Math.abs(kn) < 10) return kn.toFixed(2);
  return kn.toFixed(0);
}
