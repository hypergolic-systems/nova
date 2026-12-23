// The flight Thermal section from nova-server's VESSEL_THERMAL
// (specs/design/thermal.md THERM-6), titled from VESSEL_STRUCTURE, and the
// editor's thermal budget from its preview on EDITOR_CRAFT (THERM-9). Pure:
// a view draws what this returns, at the UT it is given.

import { rampRate, sampleRamp } from '@nova/topic-client/core';
import { DeployState, type CoolantStatus, type VesselStructure, type VesselThermal } from '@nova/topic-client/proto';
import type { CraftDoc } from '../../staging/model';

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
  /** Its rating where the vessel is. */
  capacity: number;
  /** Its rating at its best, where that is more. */
  best?: number;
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

export interface CellRow {
  part: number;
  title: string;
  heat: number;
  /** It would give more power if there were room for its heat (POW-14):
   *  the server's word, since a cell gives less for other reasons too. */
  heldBack: boolean;
}

/** The vessel's coolant, all its ammonia at one temperature (THERM-7). */
export interface CoolantRow {
  /** 0 cold, 1 all warm: it takes no more heat. */
  warm: number;
  litres: number;
  state: 'warming' | 'cooling' | 'steady';
  /** Seconds until it is all warm, or cold; undefined when steady. */
  eta?: number;
}

export interface EvaporatorRow {
  part: number;
  title: string;
  on: boolean;
  cooling: number;
  rated: number;
  /** Ammonia it spends. */
  litresPerHour: number;
  /** There is no ammonia aboard for it to spend. */
  dry: boolean;
  /** What its switch asks for (SetEvaporator). */
  control: { parts: number[]; on: boolean };
}

export interface ThermalModel {
  coolant?: CoolantRow;
  evaporators: EvaporatorRow[];
  cells: CellRow[];
  rtgs: RtgRow[];
  radiators: RadiatorRow[];
  coolers: CoolerRow[];
  /** Put on the loop, and rejected by the radiators, now. */
  made: number;
  rejecting: number;
  /** Taken off it by the evaporators, now. */
  evaporating: number;
  capacity: number;
}

const EMPTY: ThermalModel = { evaporators: [], cells: [], rtgs: [], radiators: [], coolers: [], made: 0, rejecting: 0, evaporating: 0, capacity: 0 };

/** Two of the server's figures that differ by less than this share of them
 *  are the same but for rounding. */
const SAME = 1e-6;

const STATES: Record<number, RadiatorRow['state']> = {
  [DeployState.FOLDED]: 'folded',
  [DeployState.EXTENDING]: 'extending',
  [DeployState.EXTENDED]: 'extended',
  [DeployState.RETRACTING]: 'retracting',
};

/** Whether there is anything to show for the vessel. */
export function hasThermal(m: ThermalModel): boolean {
  return !!m.coolant || m.evaporators.length + m.cells.length + m.rtgs.length + m.radiators.length + m.coolers.length > 0;
}

function coolantRow(c: CoolantStatus | undefined, ut: number): CoolantRow | undefined {
  if (!c?.cold || !(c.capacity > 0)) return undefined;
  const cold = Math.min(Math.max(sampleRamp(c.cold, ut), 0), c.capacity);
  // The rate at which it cools; it has none at the end it is moving to.
  const rate = rampRate(c.cold, ut);
  const row: CoolantRow = { warm: 1 - cold / c.capacity, litres: c.litres, state: 'steady' };
  if (rate < 0 && cold > 0) return { ...row, state: 'warming', eta: cold / -rate };
  if (rate > 0 && cold < c.capacity) return { ...row, state: 'cooling', eta: (c.capacity - cold) / rate };
  return row;
}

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
    return { part: r.part, title: title(r.part, 'Radiator'), rejecting: r.rejecting, capacity: r.capacity, best: r.rated > r.capacity * (1 + SAME) ? r.rated : undefined, pump: r.pump, out: r.out, state, control };
  });
  const coolers = t.coolers.map((c): CoolerRow => ({
    part: c.part,
    tank: c.tank,
    title: title(c.part, 'Tank'),
    heat: c.heat,
    wanted: c.wanted,
    heldBack: c.wanted > 0 && c.heat < c.wanted * (1 - SAME),
  }));
  const coolant = coolantRow(t.coolant, ut);
  const evaporators = t.evaporators.map((e): EvaporatorRow => ({
    part: e.part,
    title: title(e.part, 'Evaporator'),
    on: e.on,
    cooling: e.cooling,
    rated: e.rated,
    litresPerHour: e.litresPerS * 3600,
    dry: !coolant,
    control: { parts: [e.part], on: !e.on },
  }));
  const cells = t.fuelCells.map((c): CellRow => ({ part: c.part, title: title(c.part, 'Fuel cell'), heat: c.heat, heldBack: c.heldBack }));
  const evaporating = evaporators.reduce((sum, e) => sum + e.cooling, 0);
  return { coolant, evaporators, cells, rtgs, radiators, coolers, made: t.made, rejecting: t.rejecting, evaporating, capacity: t.capacity };
}

// ---- From the server's preview of the craft in the editor --------------------

/** The editor's thermal budget (THERM-9): the server's rated figures, and
 *  the two facts that follow from them. */
export interface ThermalBudgetModel {
  made: number;
  rejectedVacuum: number;
  rejectedSunlit: number;
  coolantJ: number;
  evaporators: number;
  /** Heat the radiators leave in Kerbin's sunlight; less than nothing is
   *  what they have to spare. */
  short: number;
  /** Seconds the coolant takes that heat; undefined when nothing is left. */
  lasts?: number;
}

export function thermalFromPreview(craft: { doc: CraftDoc | undefined }): ThermalBudgetModel | undefined {
  const b = craft.doc?.thermalBudget;
  if (!b || Object.values(b).every((x) => x === 0)) return undefined;
  const over = b.made - b.rejectedSunlit;
  const short = Math.abs(over) <= SAME * b.made ? 0 : over;
  return { ...b, short, lasts: short > 0 ? b.coolantJ / short : undefined };
}
