// The flight Thermal section from nova-server's VESSEL_THERMAL
// (specs/design/thermal.md THERM-6), titled from VESSEL_STRUCTURE. Pure:
// the view draws what this returns, at the UT it is given.

import { rampRate, sampleRamp } from '@nova/topic-client/core';
import { DeployState, type VesselStructure, type VesselThermal } from '@nova/topic-client/proto';

export interface RtgRow {
  part: number;
  title: string;
  /** Watts made, shed by itself, passed to the radiators. */
  heat: number;
  passive: number;
  outlet: number;
  tempC: number;
  maxC: number;
  /** Degrees a second, + warming. */
  rateCps: number;
  /** Seconds until it reaches its limit while warming; undefined otherwise. */
  toLimit?: number;
  /** What is left before its limit, 0 to 1: the gauge (low is the alarm). */
  headroom: number;
}

export interface RadiatorRow {
  part: number;
  title: string;
  rejecting: number;
  capacity: number;
  pump: number;
  out: boolean;
  /** A folding one: its state in words, and the chip it offers. */
  state?: 'folded' | 'extending' | 'extended' | 'retracting';
  control?: { extend: boolean; label: 'EXT' | 'RET' };
}

export interface CoolerRow {
  part: number;
  tank: number;
  title: string;
  heat: number;
  wanted: number;
  /** Runs at less than its stage asks, for want of radiator capacity or power (TANK-14). */
  heldBack: boolean;
}

export interface ThermalModel {
  rtgs: RtgRow[];
  radiators: RadiatorRow[];
  coolers: CoolerRow[];
  made: number;
  rejecting: number;
  capacity: number;
}

const EMPTY: ThermalModel = { rtgs: [], radiators: [], coolers: [], made: 0, rejecting: 0, capacity: 0 };

const STATES: Record<number, RadiatorRow['state']> = {
  [DeployState.FOLDED]: 'folded',
  [DeployState.EXTENDING]: 'extending',
  [DeployState.EXTENDED]: 'extended',
  [DeployState.RETRACTING]: 'retracting',
};

export function thermalFromServer(t: VesselThermal | undefined, structure: VesselStructure | undefined, ut: number): ThermalModel {
  if (!t) return EMPTY;
  const titles = new Map<number, string>();
  if (structure && structure.vessel === t.vessel) for (const p of structure.parts) titles.set(p.id, p.title || p.name);
  const title = (part: number, what: string) => titles.get(part) ?? what;
  const rtgs = t.rtgs.map((r): RtgRow => {
    const cap = r.thermalMass * r.maxTempC;
    const held = r.held ? sampleRamp(r.held, ut) : 0;
    const rate = r.held ? rampRate(r.held, ut) : 0;
    const tempC = r.thermalMass > 0 ? held / r.thermalMass : 0;
    return {
      part: r.part,
      title: title(r.part, 'RTG'),
      heat: r.heat,
      passive: r.passive,
      outlet: r.outlet,
      tempC,
      maxC: r.maxTempC,
      rateCps: r.thermalMass > 0 ? rate / r.thermalMass : 0,
      toLimit: rate > 0 && held < cap ? (cap - held) / rate : undefined,
      headroom: cap > 0 ? Math.max(0, 1 - held / cap) : 1,
    };
  });
  const radiators = t.radiators.map((r): RadiatorRow => {
    const state = r.deploy ? STATES[r.deploy.state] : undefined;
    const moving = state === 'extending' || state === 'retracting';
    const control = !r.deploy || moving
      ? undefined
      : state === 'folded'
        ? { extend: true, label: 'EXT' as const }
        : r.deploy.retractable ? { extend: false, label: 'RET' as const } : undefined;
    return { part: r.part, title: title(r.part, 'Radiator'), rejecting: r.rejecting, capacity: r.capacity, pump: r.pump, out: r.out, state, control };
  });
  const coolers = t.coolers.map((c): CoolerRow => ({
    part: c.part,
    tank: c.tank,
    title: title(c.part, 'Tank'),
    heat: c.heat,
    wanted: c.wanted,
    heldBack: c.wanted > 0 && c.heat < c.wanted * (1 - 1e-6),
  }));
  return { rtgs, radiators, coolers, made: t.made, rejecting: t.rejecting, capacity: t.capacity };
}
