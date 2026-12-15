// What the power section draws, independent of where the numbers come from
// (the pattern of tanks/tanks-model.ts). Two adapters produce it:
// PowerViewLegacy (the old mod's per-part NovaPart topics through
// Dragonglass) and PowerViewServer (nova-server's VESSEL_POWER). PowerView
// renders it and knows about neither; a click on a control hands its
// `PowerCommand` back to the adapter, which sends it.
//
// Three groups, each with its total (specs/design/power.md POW-26):
//   Generation    solar panels (gathered when there is more than one),
//                 RTGs, fuel cells
//   Consumption   every load, with its rate; in flight on the server, in
//                 the order they are served (POW-61)
//   Storage       the vessel's charge and each battery
//
// Rates are watts and are unsigned: the view colours them by direction.

import type { NovaPartHandle } from '../../telemetry/use-nova-parts.svelte';
import { IonTripReason } from '../../telemetry/nova-topics';
import { fmtMag, siPrefix } from '../../util/units';
import { resourceMeta } from '../resource/resource-codes';

// ---- The model ---------------------------------------------------------------

/** What a control asks for. The adapter that built the model sends it. */
export type PowerCommand =
  | { op: 'deploy'; partId: number; deployed: boolean }
  /** Every panel named, in one command (the solar group's EXT ALL / RET ALL). */
  | { op: 'deployAll'; partIds: number[]; deployed: boolean }
  | { op: 'light'; partId: number; on: boolean }
  | { op: 'testLoad'; partId: number; on: boolean }
  | { op: 'coolerStage'; partId: number; tank: number; slice: number; stage: number };

/** A chip on a row, as the old view drew it. */
export interface PowerControl {
  kind: 'action' | 'latch' | 'stepper';
  label: string;
  intent: 'idle' | 'ok' | 'warn';
  pressed?: boolean;
  /** What a click does, in words. */
  aria: string;
  title: string;
  minWidth?: string;
  /** Sent, and not yet answered: the chip is dashed and takes no click. */
  pending: boolean;
  command: PowerCommand;
}

/** A gauge on the line under a row. */
export interface PowerLevel {
  /** 0..1. */
  fraction: number;
  /** Lit while the store refills (a fuel cell's manifold). */
  refilling?: boolean;
  /** The amount beside the gauge ("1.47 L", "96%"). */
  text?: string;
  /** Time to its bound ("empty in 4m 12s", "out in 2s"). */
  eta?: string;
  title?: string;
}

export interface GenRow {
  key: string;
  kind: 'solar' | 'rtg' | 'fuelCell';
  title: string;
  /** Lit up in the scene while the row is pointed at. */
  partIds: string[];
  /** Watts given now (in the editor: the rated figure). */
  current: number;
  /** Watts it could give now (a panel) or its rating (an RTG new, a fuel
   *  cell); absent: one figure. */
  max?: number;
  /** A folded panel: the row is dimmed. */
  closed?: boolean;
  /** A fuel cell's ON / OFF. */
  tag?: { label: string; on: boolean; title: string };
  /** Why it gives nothing, in a word (folded, extending, in shadow). */
  state?: string;
  /** The rest, on the line under the row. */
  detail?: string;
  level?: PowerLevel;
  /** An RTG's loss over the next Kerbin year, watts. */
  decline?: number;
  control?: PowerControl;
}

export interface SolarGroup {
  count: number;
  current: number;
  max?: number;
  partIds: string[];
  control?: PowerControl;
  rows: GenRow[];
}

/** The icons a load row may carry (ComponentIcon's kinds). */
export type LoadIcon = 'command' | 'wheel' | 'light' | 'radiator' | 'ion' | 'leg' | 'tank';

export interface LoadRow {
  key: string;
  kind: 'command' | 'probe' | 'wheel' | 'light' | 'radiator' | 'ion' | 'leg' | 'cooler' | 'testLoad' | 'other';
  icon: LoadIcon;
  title: string;
  /** After the title, dimmed: what on the part this row is ("LH2"). */
  subname?: { text: string; color?: string };
  partIds: string[];
  /** Watts drawn now (in the editor: the rated figure). */
  rate: number;
  rateTitle?: string;
  /** The class it is served in (POW-61); a heading opens each class. */
  served?: 'first' | 'after';
  control?: PowerControl;
  /** The line under the row: a cooler's heat and boil-off, what a starved
   *  load gets. */
  detail?: string;
  /** A switched-off cooler: the row is dimmed. */
  closed?: boolean;
  /** A probe's stored-commands ledger, inline. */
  gauge?: { fraction: number; segments: number; title: string };
  /** A reaction wheel: opens to its torque and its energy store. */
  wheel?: { motorRate: number; bufferRate: number; bufferFraction: number; refilling: boolean };
  /** An ion engine that tripped. */
  trip?: { label: string; title: string };
  /** The landing legs as one row. */
  legs?: { count: number; moving: number };
}

export interface BatteryRow {
  key: string;
  title: string;
  partIds: string[];
  /** Joules. */
  stored: number;
  capacity: number;
  /** Watts, positive while charging. */
  rate: number;
}

export interface PowerFact {
  label: string;
  /** Watts. */
  watts: number;
}

export interface PowerModel {
  /** Rated figures only: no gauges, no controls, no live rates. */
  editor: boolean;
  generation?: { total: number; solar?: SolarGroup; rows: GenRow[] };
  consumption?: { total: number; rows: LoadRow[]; facts: PowerFact[] };
  storage?: {
    stored: number;
    capacity: number;
    rate: number;
    /** Time to empty or to full. */
    eta?: string;
    /** The alarms raised on the charge (POW-7, POW-8), in words. */
    alarms: { text: string; severity: 'caution' | 'warning' }[];
    facts: PowerFact[];
    batteries: BatteryRow[];
  };
}

export const EMPTY_POWER: PowerModel = { editor: false };

export function hasPower(m: PowerModel): boolean {
  return !!(m.generation || m.consumption || m.storage);
}

/** A key per control, for the commands it is pending under. */
export function commandKey(c: PowerCommand): string {
  switch (c.op) {
    case 'deploy':
      return `solar/${c.partId}/${c.deployed ? 'extend' : 'retract'}`;
    case 'deployAll':
      return `solar/all/${c.deployed ? 'extend' : 'retract'}`;
    case 'light':
      return `light/${c.partId}/${c.on ? 'on' : 'off'}`;
    case 'testLoad':
      return `testload/${c.partId}/${c.on ? 'on' : 'off'}`;
    case 'coolerStage':
      return `cooler/${c.partId}:${c.tank}:${c.slice}/stage/${c.stage}`;
  }
}

/** "325 W", "1.00 kW". */
export function watts(v: number): string {
  const p = siPrefix(Math.abs(v));
  return `${fmtMag(Math.abs(v) / p.div)} ${p.letter}W`;
}

// ---- Shared chips ------------------------------------------------------------

type Pending = (key: string) => boolean;

function chip(c: Omit<PowerControl, 'pending'>, pending: Pending): PowerControl {
  return { ...c, pending: pending(commandKey(c.command)) };
}

function extendChip(partId: number, pending: Pending): PowerControl {
  return chip({ kind: 'action', intent: 'ok', label: 'EXT', aria: 'Extend solar panel', title: 'Extend solar panel', command: { op: 'deploy', partId, deployed: true } }, pending);
}

function retractChip(partId: number, pending: Pending): PowerControl {
  return chip({ kind: 'action', intent: 'idle', label: 'RET', aria: 'Retract solar panel', title: 'Retract solar panel', command: { op: 'deploy', partId, deployed: false } }, pending);
}

/** EXT ALL while any panel is folded, else RET ALL while any that retracts
 *  is out: finishing the deploy first is what a player short of power wants. */
function bulkChip(folded: number[], retractable: number[], pending: Pending): PowerControl | undefined {
  if (folded.length > 0) {
    return chip({
      kind: 'action', intent: 'ok', label: 'EXT ALL', minWidth: '56px',
      aria: 'Extend all retracted solar panels', title: 'Extend all retracted solar panels',
      command: { op: 'deployAll', partIds: folded, deployed: true },
    }, pending);
  }
  if (retractable.length > 0) {
    return chip({
      kind: 'action', intent: 'idle', label: 'RET ALL', minWidth: '56px',
      aria: 'Retract all retractable solar panels', title: 'Retract all retractable solar panels',
      command: { op: 'deployAll', partIds: retractable, deployed: false },
    }, pending);
  }
  return undefined;
}

function testLoadChip(partId: number, on: boolean, ratedW: number, pending: Pending): PowerControl {
  return chip({
    kind: 'latch', intent: on ? 'warn' : 'idle', pressed: on, label: 'LOAD',
    aria: on ? 'Disable test load' : 'Enable test load', title: `Toggle ${ratedW} W debug load`,
    command: { op: 'testLoad', partId, on: !on },
  }, pending);
}

function coolerStageLabel(stage: number, maxStage: number): string {
  if (stage === 0) return 'OFF';
  if (maxStage === 1) return 'ON';
  return 'S' + stage;
}

function coolerChip(partId: number, tank: number, slice: number, stage: number, maxStage: number, pending: Pending): PowerControl {
  return chip({
    kind: 'stepper', intent: stage > 0 ? 'ok' : 'idle', label: coolerStageLabel(stage, maxStage), minWidth: '44px',
    aria: 'Cycle cryocooler stage',
    title: maxStage === 1 ? 'Toggle cryocooler (OFF / ON)' : 'Cycle cryocooler (OFF / S1 / S2)',
    command: { op: 'coolerStage', partId, tank, slice, stage: (stage + 1) % (maxStage + 1) },
  }, pending);
}

const boilText = (heatW: number, fracPerDay: number): string => {
  const p = siPrefix(Math.abs(heatW));
  return `heat ${fmtMag(Math.abs(heatW) / p.div)}${p.letter}W · boil ${(fracPerDay * 100).toFixed(3)}%/d`;
};

function groupSolar(rows: GenRow[], editor: boolean, control: PowerControl | undefined): SolarGroup | undefined {
  if (rows.length <= 1) return undefined;
  return {
    count: rows.length,
    current: rows.reduce((a, r) => a + r.current, 0),
    max: editor ? undefined : rows.reduce((a, r) => a + (r.max ?? 0), 0),
    partIds: rows.flatMap((r) => r.partIds),
    control,
    rows,
  };
}

// ---- From the old mod's per-part topics ---------------------------------------

function ionTrip(reason: IonTripReason): { label: string; title: string } {
  switch (reason) {
    case IonTripReason.XeStarvation:
      return {
        label: 'TRIP·XE',
        title: 'Xenon supply collapsed — the accelerator was firing into vacuum. Clear the trip in PRP and refuel before relighting.',
      };
    case IonTripReason.Overtemp:
      return {
        label: 'TRIP·HOT',
        title: 'Core temperature exceeded the operating envelope — radiator headroom is short. Clear the trip in PRP and add cooling.',
      };
    default:
      return { label: 'TRIP', title: 'Engine tripped — clear in PRP' };
  }
}

/**
 * The power section from the old mod's NovaPart topics: what the old view
 * worked out inside itself. In the editor (`mode: 'editor'`) the figures are
 * the design ratings, since no solver runs there. `pending` says which
 * controls were clicked and have not yet been seen to take (the old mod's
 * topics answer no command).
 */
export function powerFromLegacy(
  parts: readonly NovaPartHandle[],
  opts: { mode?: 'flight' | 'editor'; pending?: Pending } = {},
): PowerModel {
  const editor = opts.mode === 'editor';
  const pending = opts.pending ?? (() => false);

  // Generation.
  const solar: GenRow[] = [];
  const other: GenRow[] = [];
  const folded: number[] = [];
  const retractable: number[] = [];
  let genTotal = 0;
  for (const p of parts) {
    const s = p.state;
    if (!s || (s.solar.length === 0 && s.fuelCell.length === 0 && s.rtg.length === 0)) continue;
    const id = p.struct.id;
    const base = { key: id, title: p.struct.title, partIds: [id] };
    if (editor) {
      for (const x of s.solar) genTotal += x.ratedRate;
      for (const x of s.fuelCell) genTotal += x.maxOutput;
      for (const x of s.rtg) genTotal += x.referencePower;
    } else {
      for (const x of s.solar) genTotal += x.rate;
      for (const x of s.fuelCell) genTotal += x.currentOutput;
      for (const x of s.rtg) genTotal += x.currentRate;
    }
    if (s.solar.length > 0) {
      let current = 0;
      let max = 0;
      for (const x of s.solar) {
        current += editor ? x.ratedRate : x.rate;
        max += editor ? x.ratedRate : x.maxRate;
      }
      const first = s.solar[0];
      let control: PowerControl | undefined;
      if (!editor) {
        if (!first.deployed) {
          folded.push(Number(id));
          control = extendChip(Number(id), pending);
        } else if (first.retractable) {
          retractable.push(Number(id));
          control = retractChip(Number(id), pending);
        }
      }
      solar.push({ ...base, kind: 'solar', current, max: editor ? undefined : max, closed: !editor && !first.deployed, control });
    } else if (s.rtg.length > 0) {
      let current = 0, now = 0, reference = 0, decline = 0;
      for (const r of s.rtg) {
        current += editor ? r.referencePower : r.currentRate;
        now += r.currentPower;
        reference += r.referencePower;
        decline += r.declineWattsPerKerbinYear;
      }
      other.push(editor
        ? { ...base, kind: 'rtg', current: reference }
        : {
            ...base, kind: 'rtg', current, max: reference, decline,
            level: { fraction: reference > 0 ? now / reference : 0, title: 'Predicted output loss over the next Kerbin year' },
          });
    } else {
      const fc = s.fuelCell[0];
      let current = 0;
      let max = 0;
      for (const x of s.fuelCell) {
        current += editor ? x.maxOutput : x.currentOutput;
        max += x.maxOutput;
      }
      other.push(editor
        ? { ...base, kind: 'fuelCell', current: max }
        : {
            ...base, kind: 'fuelCell', current, max,
            tag: { label: fc.isActive ? 'ON' : 'OFF', on: fc.isActive, title: fc.isActive ? 'Producing — battery SoC below 80%' : 'Standby — battery SoC above 20%' },
            level: { fraction: fc.manifoldFraction, refilling: fc.refillActive, title: 'Fuel-cell manifold (LH₂ + LOx mix)' },
          });
    }
  }
  const solarGroup = groupSolar(solar, editor, editor ? undefined : bulkChip(folded, retractable, pending));
  const generation = solar.length + other.length > 0
    ? { total: genTotal, solar: solarGroup, rows: solarGroup ? other : [...solar, ...other] }
    : undefined;

  // Consumption: each device on each part, then the legs as one row, then
  // the cryocoolers.
  const loads: LoadRow[] = [];
  const coolers: LoadRow[] = [];
  let consumeTotal = 0;
  let legs = 0, moving = 0, legNow = 0, legMax = 0;
  const legParts: string[] = [];
  for (const p of parts) {
    const s = p.state;
    if (!s) continue;
    const partId = p.struct.id;
    const row = { title: p.struct.title, partIds: [partId] };
    s.command.forEach((c, i) => {
      loads.push({
        ...row, key: `${partId}:c${i}`, kind: 'command', icon: 'command',
        rate: editor ? c.idleRated : c.idleRate + c.testLoadRate,
        control: !editor && c.testLoadRate > 0 ? testLoadChip(Number(partId), c.testLoadActive, c.testLoadRate, pending) : undefined,
      });
    });
    s.probe.forEach((pr, i) => {
      loads.push({
        ...row, key: `${partId}:p${i}`, kind: 'probe', icon: 'command',
        rate: editor ? pr.idleRated : pr.idleRate + pr.testLoadRate,
        control: !editor && pr.testLoadRate > 0 ? testLoadChip(Number(partId), pr.testLoadActive, pr.testLoadRate, pending) : undefined,
        gauge: !editor && pr.commandCapacityBytes > 0
          ? {
              fraction: pr.commandBytes / pr.commandCapacityBytes,
              segments: 6,
              title: `StoredCommands: ${pr.commandBytes.toFixed(0)} / ${pr.commandCapacityBytes.toFixed(0)} B`
                + ` · refill ${pr.commandRefillBps.toFixed(2)} B/s`
                + ` · decay ${pr.commandDecayBps.toFixed(3)} B/s`,
            }
          : undefined,
      });
    });
    s.wheel.forEach((w, i) => {
      loads.push({
        ...row, key: `${partId}:w${i}`, kind: 'wheel', icon: 'wheel',
        rate: editor ? w.busRated : w.busRate,
        wheel: editor ? undefined : { motorRate: w.motorRate, bufferRate: w.busRate - w.motorRate, bufferFraction: w.bufferFraction, refilling: w.refillActive },
      });
    });
    s.light.forEach((l, i) => {
      loads.push({ ...row, key: `${partId}:l${i}`, kind: 'light', icon: 'light', rate: editor ? l.ratedRate : l.rate });
    });
    s.ion.forEach((ion, i) => {
      loads.push({
        ...row, key: `${partId}:i${i}`, kind: 'ion', icon: 'ion',
        rate: editor ? ion.ratedPowerW : ion.currentEcW,
        trip: !editor && ion.tripped ? ionTrip(ion.tripReason) : undefined,
      });
    });
    s.radiator.forEach((r, i) => {
      if (r.maxEcW <= 0) return;
      loads.push({ ...row, key: `${partId}:r${i}`, kind: 'radiator', icon: 'radiator', rate: editor ? r.maxEcW : r.currentEcW });
    });
    if (s.landingLeg.length > 0) {
      legParts.push(partId);
      for (const leg of s.landingLeg) {
        legs += 1;
        if (leg.isMoving) moving += 1;
        legNow += leg.currentEcW;
        legMax += leg.motorPowerW;
      }
    }
    s.tank.forEach((tank, ti) => {
      tank.slices.forEach((sl, i) => {
        if (sl.maxStage <= 0) return;
        const meta = resourceMeta(sl.resource);
        coolers.push({
          ...row, key: `${partId}:t${i}`, kind: 'cooler', icon: 'tank',
          subname: { text: meta.code, color: meta.color },
          rate: sl.coolerEcW,
          rateTitle: 'EC drawn from the bus by this cryocooler',
          closed: sl.stage === 0,
          control: editor ? undefined : coolerChip(Number(partId), ti, i, sl.stage, sl.maxStage, pending),
          detail: boilText(sl.coolerHeatW, sl.boiloffFractionPerDay),
        });
      });
    });
    // The part's whole draw, as the old view summed it.
    if (editor) {
      for (const w of s.wheel) consumeTotal += w.busRated;
      for (const l of s.light) consumeTotal += l.ratedRate;
      for (const c of s.command) consumeTotal += c.idleRated;
      for (const pr of s.probe) consumeTotal += pr.idleRated;
    } else {
      for (const w of s.wheel) consumeTotal += w.busRate;
      for (const l of s.light) consumeTotal += l.rate;
      for (const c of s.command) consumeTotal += c.idleRate + c.testLoadRate;
      for (const pr of s.probe) consumeTotal += pr.idleRate + pr.testLoadRate;
    }
    for (const ion of s.ion) consumeTotal += editor ? ion.ratedPowerW : ion.currentEcW;
    for (const tank of s.tank) for (const sl of tank.slices) consumeTotal += sl.coolerEcW;
    for (const r of s.radiator) consumeTotal += editor ? r.maxEcW : r.currentEcW;
    for (const leg of s.landingLeg) consumeTotal += editor ? leg.motorPowerW : leg.currentEcW;
  }
  if (legs > 0) {
    const now = editor ? legMax : legNow;
    loads.push({
      key: 'legs-aggregate', kind: 'leg', icon: 'leg',
      title: legs > 1 ? `Landing Legs (${legs})` : 'Landing Leg',
      partIds: legParts,
      rate: now,
      rateTitle: `Current draw: ${watts(now)} · Motor peak: ${watts(legMax)}`,
      legs: { count: legs, moving },
    });
  }
  const consumption = loads.length + coolers.length > 0 ? { total: consumeTotal, rows: [...loads, ...coolers], facts: [] } : undefined;

  // Storage.
  const batteries: BatteryRow[] = [];
  for (const p of parts) {
    const s = p.state;
    if (!s || s.battery.length === 0) continue;
    let stored = 0, capacity = 0, rate = 0;
    for (const b of s.battery) {
      stored += b.soc * b.capacity;
      capacity += b.capacity;
      rate += b.rate;
    }
    batteries.push({ key: p.struct.id, title: p.struct.title, partIds: [p.struct.id], stored, capacity, rate });
  }
  const storage = batteries.length > 0
    ? {
        stored: batteries.reduce((a, b) => a + b.stored, 0),
        capacity: batteries.reduce((a, b) => a + b.capacity, 0),
        rate: batteries.reduce((a, b) => a + b.rate, 0),
        alarms: [],
        facts: [],
        batteries,
      }
    : undefined;

  return { editor, generation, consumption, storage };
}
