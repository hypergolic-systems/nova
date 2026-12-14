// Pieces every adapter builds a vessel from, so that the same hardware
// comes out as the same rows whichever source described it: batteries
// are one EC row, tanks are one row per resource, identical units are
// one group, and the power headline is worded once.
//
// Pure: no Svelte, no transport.

import {
  effectiveRate,
  sampleRamp,
  timeToBound,
  type Control,
  type Flow,
  type Ramp,
  type Store,
  type Subsystem,
  type Unit,
  type UnitState,
} from '../design/model';
import { fmtEta, fmtPercent, fmtQty, fmtSigned } from '../ui/format';
import { resourceMeta, resourceSortKey } from '../components/resource/resource-codes';
import type { StoreAction, ViewMode } from './view-model';

/** Below this a rate is noise from the solver, not a flow. */
const RATE_EPSILON = 1e-6;

const TIER_LABELS = ['MLI', 'HVY', 'BAC', 'ZBO'] as const;

export function rampAt(ut: number, value: number, rate: number, max: number): Ramp {
  return { ut, value, rate: Math.abs(rate) < RATE_EPSILON ? 0 : rate, min: 0, max };
}

/** Several ramps as one. Exact until one of them reaches a bound, which
 *  is an event the source reports with new ramps. */
export function sumRamps(ramps: Ramp[], ut: number): Ramp {
  let value = 0;
  let rate = 0;
  let max = 0;
  for (const r of ramps) {
    value += sampleRamp(r, ut);
    rate += effectiveRate(r, ut);
    max += r.max;
  }
  return rampAt(ut, value, rate, max);
}

export function qty(value: number, unit: string): string {
  const q = fmtQty(value, unit);
  return `${q.text} ${q.unit}`;
}

export function signedWatts(w: number): string {
  const q = fmtQty(w, 'W');
  return `${fmtSigned(q)} ${q.unit}`;
}

export function fraction(s: Store, ut: number): number {
  return s.amount.max > 0 ? sampleRamp(s.amount, ut) / s.amount.max : 0;
}

export const totalOf = (units: Unit[]): number => units.reduce((a, u) => a + u.value, 0);

// --- units ------------------------------------------------------------

const STATE_ORDER: UnitState[] = ['fault', 'on', 'standby', 'off'];

/**
 * Identical units as one row. One unit stays itself, named as it is;
 * several become a group named for their kind, which opens to them. The
 * group says how many are running and names the exception, so nothing
 * has to be opened to learn that one of four is off.
 */
export function groupUnits(id: string, name: string, units: Unit[], control?: Control): Unit[] {
  if (units.length === 0) return [];
  if (units.length === 1) return units;
  const state = STATE_ORDER.find((s) => units.some((u) => u.state === s)) ?? 'off';
  const off = units.filter((u) => u.state !== 'on');
  // The commonest reason among the members that are not running.
  const reasons = new Map<string, number>();
  for (const u of off) if (u.note) reasons.set(u.note, (reasons.get(u.note) ?? 0) + 1);
  const top = [...reasons.entries()].sort((a, b) => b[1] - a[1])[0];
  return [
    {
      id,
      name,
      count: units.length,
      active: units.length - off.length,
      state,
      value: totalOf(units),
      note: top ? `${top[1]} ${top[0]}` : undefined,
      control,
      children: units,
    },
  ];
}

// --- tanks ------------------------------------------------------------

export interface TankCooler {
  /** Insulation tier index: 0 MLI, 1 HVY, 2 BAC, 3 ZBO. */
  tier: number;
  stage: number;
  /** 0 when there is no cryocooler to switch. */
  maxStage: number;
  /** The control that moves it to the next stage. Absent: not
   *  switchable here (the editor). */
  controlId?: string;
  pending?: boolean;
  /** What the cooler draws now and what it draws at full at the stage it
   *  is set to, watts. Absent: the source does not say. Less than rated:
   *  the vessel cannot power it, and the slice loses more. */
  power?: number;
  ratedPower?: number;
}

/** One resource on one part. */
export interface TankRow {
  partId: string;
  title: string;
  resource: string;
  /** Litres. */
  amount: Ramp;
  /** Part of the rate that is boil-off: litres per second, >= 0. */
  boiloff: number;
  cooler?: TankCooler;
}

/** The button says what a click does: the next cooler stage. */
export function coolerAction(c: { stage: number; maxStage: number }): string {
  const next = (c.stage + 1) % (c.maxStage + 1);
  if (next === 0) return 'Stop cooler';
  return c.maxStage === 1 ? 'Start cooler' : `Cooler to stage ${next}`;
}

export function coolerState(c: { tier: number; stage: number; maxStage: number; power?: number; ratedPower?: number }): string {
  const tier = TIER_LABELS[c.tier] ?? '';
  if (c.maxStage === 0) return `${tier} insulation`;
  if (c.stage === 0) return `${tier} cooler off`;
  const state = c.maxStage === 1 ? `${tier} cooler running` : `${tier} cooler at stage ${c.stage}`;
  if (c.ratedPower === undefined || c.ratedPower <= 0) return state;
  // What it draws against what it needs: short of power it cools less.
  const drawn = c.power ?? 0;
  return drawn < c.ratedPower - 0.005 ? `${state}, ${qty(drawn, 'W')} of ${qty(c.ratedPower, 'W')}` : `${state}, ${qty(c.ratedPower, 'W')}`;
}

export function nextCoolerStage(c: { stage: number; maxStage: number }): number {
  return (c.stage + 1) % (c.maxStage + 1);
}

export interface TankStores {
  stores: Store[];
  actions: Record<string, StoreAction>;
  parts: Record<string, string[]>;
}

/**
 * Tank contents as store rows: one per resource, summed over the vessel,
 * opening to its tanks. A vessel with forty tanks is four or five rows.
 */
export function tankStores(rows: TankRow[], ut: number): TankStores {
  const groups = new Map<string, { store: Store; ramps: Ramp[]; boiloff: number }>();
  const actions: Record<string, StoreAction> = {};
  const parts: Record<string, string[]> = {};
  for (const row of rows) {
    const meta = resourceMeta(row.resource);
    let g = groups.get(row.resource);
    if (!g) {
      g = {
        store: {
          id: `prp/${row.resource}`,
          code: meta.code,
          name: row.resource,
          unit: meta.unit,
          count: 0,
          amount: rampAt(ut, 0, 0, 0),
          children: [],
        },
        ramps: [],
        boiloff: 0,
      };
      groups.set(row.resource, g);
    }
    const id = `prp/${row.resource}/${row.partId}`;
    g.store.children!.push({ id, code: meta.code, name: row.title, unit: meta.unit, count: 1, amount: row.amount });
    g.store.count += 1;
    g.ramps.push(row.amount);
    g.boiloff += row.boiloff;
    parts[id] = [row.partId];
    if (row.cooler) {
      const c = row.cooler;
      actions[id] = {
        lamp: c.maxStage > 0 ? c.stage > 0 : undefined,
        state: coolerState(c),
        control:
          c.maxStage > 0 && c.controlId
            ? { id: c.controlId, label: coolerAction(c), pending: c.pending ?? false }
            : undefined,
      };
    }
  }
  const stores: Store[] = [];
  for (const g of groups.values()) {
    g.store.amount = sumRamps(g.ramps, ut);
    if (g.boiloff > 0) {
      // As the old tanks view wrote it: litres and percent of capacity a
      // day of 86 400 s, three decimals so 3.000, 0.300 and 0.030 line up.
      const perDay = g.boiloff * 86_400;
      const pct = g.store.amount.max > 0 ? ((perDay / g.store.amount.max) * 100).toFixed(3) : '0.000';
      g.store.note = `boil-off ${qty(perDay, g.store.unit)}/d, ${pct} %/d`;
    }
    parts[g.store.id] = g.store.children!.map((c) => parts[c.id][0]);
    stores.push(g.store);
  }
  stores.sort((a, b) => {
    const [ka, na] = resourceSortKey(a.name);
    const [kb, nb] = resourceSortKey(b.name);
    return ka !== kb ? ka - kb : na.localeCompare(nb);
  });
  return { stores, actions, parts };
}

/** The emptiest of a set of stores: what a propellant tile reports. */
export function lowestStore(stores: Store[], ut: number): Store | undefined {
  let low: Store | undefined;
  for (const s of stores) if (!low || fraction(s, ut) < fraction(low, ut)) low = s;
  return low;
}

// --- power ------------------------------------------------------------

/** Batteries as the one EC row. `members` are single batteries. */
export function batteryStore(members: Store[], ut: number): Store | undefined {
  if (members.length === 0) return undefined;
  return {
    id: 'pwr/ec',
    code: 'EC',
    name: members.length > 1 ? 'Batteries' : 'Battery',
    unit: 'J',
    count: members.length,
    amount: sumRamps(members.map((m) => m.amount), ut),
    children: members,
  };
}

/**
 * The power subsystem, worded once for every source. Live: net flow and
 * state of charge. Design: what the craft can supply against what it
 * draws, since nothing is flowing yet.
 */
export function powerSubsystem(
  battery: Store | undefined,
  supply: Unit[],
  demand: Unit[],
  supplyCapacity: number,
  mode: ViewMode,
): Subsystem | undefined {
  if (!battery && supply.length === 0 && demand.length === 0) return undefined;
  const flows: Flow[] = [
    { label: 'Supply', unit: 'W', units: supply },
    { label: 'Demand', unit: 'W', units: demand },
  ];
  const net = (self: Subsystem): number => totalOf(self.flows[0].units) - totalOf(self.flows[1].units);
  return {
    id: 'pwr',
    headline: (ut, self) => {
      const s = self.stores[0];
      if (mode === 'design') {
        const cap = s ? `  ${qty(s.amount.max, 'J')} stored` : '';
        return `${qty(totalOf(self.flows[0].units), 'W')} against ${qty(totalOf(self.flows[1].units), 'W')}${cap}`;
      }
      // With a battery, its rate is the net the solver arrived at.
      const flow = s ? effectiveRate(s.amount, ut) : net(self);
      if (!s) return signedWatts(flow);
      // Time is first-class: when the charge reaches empty or full.
      const t = timeToBound(s.amount, ut);
      const when = t === null ? '' : `  ${flow < 0 ? 'empty' : 'full'} ${fmtEta(t)}`;
      return `${signedWatts(flow)}  ${fmtPercent(fraction(s, ut))}${when}`;
    },
    // The same question in both modes: how charged. A craft launches full.
    tile: (ut, self) => {
      const s = self.stores[0];
      return s ? fmtPercent(fraction(s, ut)) : qtyShort(net(self));
    },
    stores: battery ? [battery] : [],
    flows,
    supplyCapacity,
    facts: [],
  };
}

/** At most four characters, for a tile: "412", "1.2k", "38M". */
export function qtyShort(value: number): string {
  const a = Math.abs(value);
  const sign = value < 0 ? '−' : '';
  const step = (div: number, letter: string): string => {
    const v = a / div;
    return `${sign}${v >= 10 ? v.toFixed(0) : v.toFixed(1)}${letter}`;
  };
  if (a >= 1e9) return step(1e9, 'G');
  if (a >= 1e6) return step(1e6, 'M');
  if (a >= 1e3) return step(1e3, 'k');
  return `${sign}${a.toFixed(0)}`;
}
