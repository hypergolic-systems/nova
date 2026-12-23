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
//
// A third, powerFromPreview, is the editor's: the craft document's rated
// figures and the budget the server summed (PowerViewEditor).

import { rampRate, sampleRamp } from '@nova/topic-client/core';
import {
  ChargeGauge,
  DeployState,
  PowerDeviceKind,
  type BusCharge,
  type PartPower,
  type PartTanks,
  type PowerDevice,
} from '@nova/topic-client/proto';
import type { NovaPartHandle } from '../../telemetry/use-nova-parts.svelte';
import type { CraftDoc } from '../../staging/model';
import { IonTripReason } from '../../telemetry/nova-topics';
import { fmtEta } from '../../util/format';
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
  /** `volume` is the old mod's tank volume on the part (0 for the server, whose
   *  parts have one); `tank` the tank's index within it (Tank.index). */
  | { op: 'coolerStage'; partId: number; volume: number; tank: number; stage: number };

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
  /** A panel that is out and unfolds: the command that folds it, whether
   *  or not it retracts. No chip offers it for one that does not; the
   *  server is the one that says no (POW-27). */
  retract?: PowerCommand;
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
export type LoadIcon = 'command' | 'wheel' | 'light' | 'radiator' | 'ion' | 'leg' | 'tank' | 'antenna';

export interface LoadRow {
  key: string;
  kind: 'command' | 'probe' | 'wheel' | 'light' | 'radiator' | 'ion' | 'leg' | 'cooler' | 'testLoad' | 'antenna' | 'other';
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
  /** Its own charge gauge (30 % and 10 %; issue #111). */
  severity?: 'caution' | 'warning';
}

export interface PowerFact {
  label: string;
  /** Watts. */
  watts: number;
  /** Said instead of the watts: a figure that is not a rate. */
  text?: string;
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
    /** The alarms raised on the charge (POW-7; the gauges, issue #111), in words. */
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
      return `cooler/${c.partId}:${c.volume}:${c.tank}/stage/${c.stage}`;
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

function coolerChip(partId: number, volume: number, tank: number, stage: number, maxStage: number, pending: Pending): PowerControl {
  return chip({
    kind: 'stepper', intent: stage > 0 ? 'ok' : 'idle', label: coolerStageLabel(stage, maxStage), minWidth: '44px',
    aria: 'Cycle cryocooler stage',
    title: maxStage === 1 ? 'Toggle cryocooler (OFF / ON)' : 'Cycle cryocooler (OFF / S1 / S2)',
    command: { op: 'coolerStage', partId, volume, tank, stage: (stage + 1) % (maxStage + 1) },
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
    s.tank.forEach((volume, vi) => {
      volume.tanks.forEach((sl, i) => {
        if (sl.maxStage <= 0) return;
        const meta = resourceMeta(sl.resource);
        coolers.push({
          ...row, key: `${partId}:t${i}`, kind: 'cooler', icon: 'tank',
          subname: { text: meta.code, color: meta.color },
          rate: sl.coolerEcW,
          rateTitle: 'EC drawn from the bus by this cryocooler',
          closed: sl.stage === 0,
          control: editor ? undefined : coolerChip(Number(partId), vi, i, sl.stage, sl.maxStage, pending),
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
    for (const volume of s.tank) for (const sl of volume.tanks) consumeTotal += sl.coolerEcW;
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

// ---- From nova-server's VESSEL_POWER ----------------------------------------

/** What the server serves for one vessel's power. */
export interface ServerPowerInput {
  /** VESSEL_POWER, by part; undefined while the topic is absent. */
  power: ReadonlyMap<number, PartPower> | undefined;
  /** The vessel's batteries together (VesselPower.bus). */
  bus?: BusCharge;
  /** Part order and titles (VESSEL_STRUCTURE); undefined until it has
   *  arrived, and then nothing is shown: a part is never named by its id. */
  parts: readonly { id: number; title: string }[] | undefined;
  /** VESSEL_TANKS: which tank each part's cryocooler cools. */
  tanks?: ReadonlyMap<number, PartTanks>;
  /** Which commands are on their way, by `commandKey`. */
  pending?: Pending;
  /** The commands the caller can send; a control for any other is left
   *  off. All of them when absent. */
  ops?: ReadonlySet<PowerCommand['op']>;
}

/** Below this many watts a difference is the solver's rounding. */
const EPS = 0.005;

const severityOf = (g: ChargeGauge | undefined): 'caution' | 'warning' | undefined =>
  g === ChargeGauge.ALERT ? 'warning' : g === ChargeGauge.CAUTION ? 'caution' : undefined;

interface RampWire { ut: number; value: number; rate: number; min?: number; max?: number }
const rampOf = (r: RampWire, max: number) => ({ ut: r.ut, value: r.value, rate: r.rate, min: r.min ?? 0, max: r.max ?? max });

/** Time for a ramp to reach its bound, as "<below> in 4m 12s" or "<above>
 *  in ..."; undefined while it stands still. */
function etaOf(r: ReturnType<typeof rampOf>, ut: number, below: string, above: string): string | undefined {
  const v = sampleRamp(r, ut);
  const rate = rampRate(r, ut);
  if (rate < -1e-12) return `${below} in ${fmtEta((v - r.min) / -rate)}`;
  if (rate > 1e-12) return `${above} in ${fmtEta((r.max - v) / rate)}`;
  return undefined;
}

const percent = (f: number): string => `${Math.round(f * 100)}%`;

const litres = (v: number): string => `${fmtMag(v)} L`;

/**
 * The power section from nova-server, at `ut` (the simulation clock; the
 * server's ramps are sampled on it, so levels move between frames).
 * Panels and every device are in the structure's order; loads are in the
 * order they are served (POW-61): avionics and cryocoolers first, then
 * lights and test loads. Nothing is optimistic: a control's state is the
 * one the last frame said, and it is `pending` while its command is on its
 * way.
 */
export function powerFromServer(input: ServerPowerInput, ut: number): PowerModel {
  const { power, parts } = input;
  if (!power || !parts) return { ...EMPTY_POWER };
  const pending = input.pending ?? (() => false);
  // Before the clock is known, the newest frame's time.
  let at = ut;
  if (!Number.isFinite(at)) {
    at = 0;
    for (const e of power.values()) {
      at = Math.max(at, e.battery?.charge?.ut ?? 0);
      for (const d of e.devices) at = Math.max(at, d.deploy?.position?.ut ?? 0, d.manifold?.level?.ut ?? 0);
    }
  }

  const solar: GenRow[] = [];
  const rtgs: GenRow[] = [];
  const cells: GenRow[] = [];
  const firstClass: LoadRow[] = [];
  const coolers: LoadRow[] = [];
  const lights: LoadRow[] = [];
  const testLoads: LoadRow[] = [];
  const others: LoadRow[] = [];
  const batteries: BatteryRow[] = [];
  const folded: number[] = [];
  const retractable: number[] = [];
  let genTotal = 0;
  let consumeTotal = 0;
  let shortW = 0;
  let maxRate = 0;
  let low = false;

  for (const { id: part, title } of parts) {
    const entry = power.get(part);
    if (!entry) continue;
    const pid = String(part);
    const b = entry.battery;
    if (b?.charge) {
      const r = rampOf(b.charge, b.capacity);
      batteries.push({
        key: pid, title, partIds: [pid],
        stored: sampleRamp(r, at), capacity: b.capacity, rate: rampRate(r, at),
        severity: severityOf(b.gauge),
      });
      maxRate += b.maxRate;
      if (b.low) low = true;
    }
    entry.devices.forEach((d, i) => {
      const key = `${pid}:${i}`;
      const magnitude = Math.abs(d.power);
      switch (d.kind) {
        case PowerDeviceKind.SOLAR_PANEL:
          genTotal += magnitude;
          solar.push(panelRow(key, part, title, d, at, pending, folded, retractable));
          return;
        case PowerDeviceKind.RTG:
        case PowerDeviceKind.GENERATOR: {
          genTotal += magnitude;
          const row: GenRow = { key, kind: 'rtg', title, partIds: [pid], current: magnitude, max: d.rtg?.newPower || d.ratedPower };
          // What is left of its output when new (POW-13).
          if (d.rtg && d.rtg.newPower > 0) {
            const f = d.ratedPower / d.rtg.newPower;
            row.level = { fraction: f, text: percent(f), title: 'Output against new' };
            row.decline = d.rtg.yearLoss;
          }
          if (magnitude < d.availablePower - EPS) row.detail = `turned down, ${watts(d.availablePower)} available`;
          rtgs.push(row);
          return;
        }
        case PowerDeviceKind.FUEL_CELL:
          genTotal += magnitude;
          cells.push(fuelCellRow(key, part, title, d, input.bus, at));
          return;
      }

      // A consumer. Short of power it gets less than it asks (POW-18, POW-61).
      consumeTotal += magnitude;
      const short = d.on && d.ratedPower - magnitude > EPS;
      if (short) shortW += d.ratedPower - magnitude;
      const gets = short ? `gets ${watts(magnitude)} of ${watts(d.ratedPower)}` : undefined;
      const base = { key, title, partIds: [pid], rate: magnitude, detail: gets };
      switch (d.kind) {
        case PowerDeviceKind.LOAD:
          firstClass.push({ ...base, kind: 'command', icon: 'command', served: 'first' });
          return;
        case PowerDeviceKind.CRYOCOOLER:
          coolers.push(coolerRow(base, part, input.tanks, gets, pending));
          return;
        case PowerDeviceKind.LIGHT:
          lights.push({
            ...base, kind: 'light', icon: 'light', served: 'after',
            control: chip({
              kind: 'latch', intent: d.on ? 'ok' : 'idle', pressed: d.on, label: 'LIGHT',
              aria: d.on ? 'Switch the light off' : 'Switch the light on', title: `Switch the ${watts(d.ratedPower)} light ${d.on ? 'off' : 'on'}`,
              command: { op: 'light', partId: part, on: !d.on },
            }, pending),
          });
          return;
        case PowerDeviceKind.TEST_LOAD:
          // A debugging aid, not a player feature (POW-21 deleted, issue
          // #115): shown only while something switched it on.
          if (!d.on) return;
          testLoads.push({
            ...base, kind: 'testLoad', icon: 'command', served: 'after',
            subname: { text: 'test load' },
            rate: d.on ? magnitude : 0,
            control: testLoadChip(part, d.on, d.ratedPower, pending),
          });
          return;
        case PowerDeviceKind.ANTENNA:
          // Shown when drawing power (relay mode or originating, COMM-5/6).
          if (!d.on && magnitude <= EPS) return;
          others.push({
            ...base, kind: 'antenna', icon: 'antenna', served: 'after',
            rateTitle: 'Transmit power drawn by this antenna',
          });
          return;
        default:
          others.push({ ...base, kind: 'other', icon: 'command' });
      }
    });
  }

  // A control for a command the caller cannot send is left off.
  const ops = input.ops;
  const sendable = (c: PowerControl | undefined): PowerControl | undefined => (c && ops && !ops.has(c.command.op) ? undefined : c);
  const keep = <T extends { control?: PowerControl }>(r: T): T => ({ ...r, control: sendable(r.control) });
  const panels = solar.map(keep);
  const solarGroup = groupSolar(panels, false, sendable(bulkChip(folded, retractable, pending)));
  const genRows = [...(solarGroup ? [] : panels), ...rtgs, ...cells];
  const loadRows = [...firstClass, ...coolers, ...lights, ...testLoads, ...others].map(keep);

  const consumptionFacts: PowerFact[] = shortW > EPS ? [{ label: 'Not served: loads served after are shed first', watts: shortW }] : [];
  let storage: PowerModel['storage'];
  if (batteries.length > 0) {
    const stored = batteries.reduce((a, x) => a + x.stored, 0);
    const capacity = batteries.reduce((a, x) => a + x.capacity, 0);
    const rate = batteries.reduce((a, x) => a + x.rate, 0);
    // One alarm for one condition (issue #152): the batteries' total
    // against 30 % and 10 % (issue #111) and the server's own low-charge
    // watch (POW-7) say the same thing, so only the most severe is shown.
    const alarms: { text: string; severity: 'caution' | 'warning' }[] = [];
    const gauge = input.bus?.gauge ?? ChargeGauge.NOMINAL;
    if (gauge === ChargeGauge.ALERT) alarms.push({ text: 'Battery charge low', severity: 'warning' });
    else if (low) alarms.push({ text: 'Battery charge low', severity: 'caution' });
    else if (gauge === ChargeGauge.CAUTION) alarms.push({ text: 'Charge below 30 %', severity: 'caution' });
    storage = {
      stored, capacity, rate,
      eta: rate < -EPS ? `empty in ${fmtEta(stored / -rate)}` : rate > EPS ? `full in ${fmtEta((capacity - stored) / rate)}` : undefined,
      alarms,
      // POW-4: what the batteries can give or take at most.
      facts: maxRate > 0 ? [{ label: batteries.length > 1 ? 'Batteries charge or give at most' : 'Battery charges or gives at most', watts: maxRate }] : [],
      batteries,
    };
  }

  return {
    editor: false,
    generation: solar.length + rtgs.length + cells.length > 0 ? { total: genTotal, solar: solarGroup, rows: genRows } : undefined,
    consumption: loadRows.length > 0 ? { total: consumeTotal, rows: loadRows, facts: consumptionFacts } : undefined,
    storage,
  };
}

/** A solar panel: what it gives over what it could give now, its state in
 *  a word, its position while it moves, and EXT or RET (POW-10, -11, -12). */
function panelRow(
  key: string, part: number, title: string, d: PowerDevice, ut: number, pending: Pending,
  folded: number[], retractable: number[],
): GenRow {
  const pid = String(part);
  const magnitude = Math.abs(d.power);
  const dep = d.deploy;
  const state = dep?.state ?? DeployState.FIXED;
  const row: GenRow = { key, kind: 'solar', title, partIds: [pid], current: magnitude, max: d.availablePower };
  const details: string[] = [];
  switch (state) {
    case DeployState.FOLDED:
      row.state = 'folded';
      row.closed = true;
      folded.push(part);
      row.control = extendChip(part, pending);
      break;
    case DeployState.EXTENDING:
      row.state = 'extending';
      break;
    case DeployState.RETRACTING:
      row.state = 'retracting';
      // POW-12: it goes on making power until it is folded.
      details.push('still giving power');
      break;
    case DeployState.EXTENDED:
      row.retract = { op: 'deploy', partId: part, deployed: false };
      if (dep?.retractable) {
        retractable.push(part);
        row.control = retractChip(part, pending);
      } else {
        details.push('does not retract');
      }
      break;
  }
  if (dep?.position && (state === DeployState.EXTENDING || state === DeployState.RETRACTING)) {
    const r = rampOf(dep.position, 1);
    row.level = { fraction: sampleRamp(r, ut), eta: etaOf(r, ut, 'folded', 'out'), title: 'Unfolded' };
  }
  const generating = state === DeployState.EXTENDED || state === DeployState.FIXED || state === DeployState.RETRACTING;
  if (generating && d.availablePower <= EPS) row.state = 'in shadow';
  else if (generating && magnitude < d.availablePower - EPS) details.push(`turned down, ${watts(d.availablePower)} available`);
  if (details.length > 0) row.detail = details.join('; ');
  return row;
}

/** A fuel cell: running or standing by and why (POW-15), its reactant
 *  store and when it runs dry or is full (POW-16, POW-62). */
function fuelCellRow(key: string, part: number, title: string, d: PowerDevice, bus: BusCharge | undefined, ut: number): GenRow {
  const magnitude = Math.abs(d.power);
  const noBattery = !bus || bus.capacity <= 0;
  const m = d.manifold;
  const level = m?.level && m.capacity > 0 ? rampOf(m.level, m.capacity) : undefined;
  const why = noBattery
    ? 'no battery: always on'
    : d.on
      ? `running, stops above ${percent(d.stopAbove)}`
      : `starts below ${percent(d.startBelow)}`;
  // Short of its rating while running: there is no room for its heat, which
  // the server says (POW-14); its store is dry; or what it could give is not
  // all taken (POW-41: panels and RTGs are used first).
  const dry = !!level && sampleRamp(level, ut) <= 1e-9;
  const down = !d.on || magnitude >= d.ratedPower - EPS ? undefined
    : d.heldBack ? 'held back, no room for its heat'
      : dry ? 'out of reactants' : 'turned down';
  return {
    key, kind: 'fuelCell', title, partIds: [String(part)],
    current: magnitude, max: d.ratedPower,
    tag: { label: d.on ? 'ON' : 'OFF', on: d.on, title: why },
    detail: down ? `${why}; ${down}` : why,
    level: level
      ? {
          fraction: sampleRamp(level, ut) / level.max,
          refilling: m!.refilling,
          text: litres(sampleRamp(level, ut)),
          eta: etaOf(level, ut, 'empty', 'full'),
          title: m!.refilling ? 'Reactants, refilling' : 'Reactants',
        }
      : undefined,
  };
}

/** A part's cryocooler: the cooled tank's resource, its stage chip, its
 *  heat and boil-off (TANK-53). */
function coolerRow(
  base: { key: string; title: string; partIds: string[]; rate: number },
  part: number, tanks: ReadonlyMap<number, PartTanks> | undefined, gets: string | undefined, pending: Pending,
): LoadRow {
  const entry = tanks?.get(part);
  const s = entry?.tanks.find((x) => x.coolingMaxStage > 0) ?? entry?.tanks.find((x) => x.tier > 0);
  const row: LoadRow = { ...base, kind: 'cooler', icon: 'tank', served: 'first', rateTitle: 'EC drawn from the bus by this cryocooler' };
  if (!s) {
    row.detail = gets ?? 'cryocooler';
    return row;
  }
  const meta = resourceMeta(s.resource);
  const perDay = s.capacity > 0 ? (s.boiloffRate * 86_400) / s.capacity : 0;
  row.subname = { text: meta.code, color: meta.color };
  row.closed = s.coolingStage === 0;
  row.detail = [gets, boilText(s.coolerHeat, perDay)].filter(Boolean).join('; ');
  if (s.coolingMaxStage > 0) row.control = coolerChip(part, 0, s.index, s.coolingStage, s.coolingMaxStage, pending);
  return row;
}

// ---- From the server's preview of the craft in the editor --------------------

/** What each rated device is in the old view's rows. */
const PREVIEW_LOAD: Partial<Record<number, { kind: LoadRow['kind']; icon: LoadIcon }>> = {
  [PowerDeviceKind.LOAD]: { kind: 'command', icon: 'command' },
  [PowerDeviceKind.REACTION_WHEEL]: { kind: 'wheel', icon: 'wheel' },
  [PowerDeviceKind.LIGHT]: { kind: 'light', icon: 'light' },
  [PowerDeviceKind.ION_ENGINE]: { kind: 'ion', icon: 'ion' },
  [PowerDeviceKind.RADIATOR_PUMP]: { kind: 'radiator', icon: 'radiator' },
  [PowerDeviceKind.ANTENNA]: { kind: 'antenna', icon: 'antenna' },
};

/**
 * The editor's power section from the server's preview on EDITOR_CRAFT
 * (POW-28): each part's rated figures as rows, in the old editor view's
 * order, under the totals the server summed, and the batteries'
 * capacities. POW-60's two facts close the consumption: the balance at
 * rated figures, and how long the batteries alone carry the rated loads.
 * Nothing until the server has a budget for the document. A test load is
 * a debugging aid (issue #115): no row.
 */
export function powerFromPreview(craft: { doc: CraftDoc | undefined }): PowerModel {
  const doc = craft.doc;
  const budget = doc?.powerBudget;
  if (!doc || !budget) return { editor: true };

  const solar: GenRow[] = [];
  const other: GenRow[] = [];
  const loads: LoadRow[] = [];
  const coolers: LoadRow[] = [];
  const batteries: BatteryRow[] = [];
  const legParts: string[] = [];
  let legWatts = 0;
  for (const p of doc.parts) {
    const pid = String(p.id);
    p.ratedPower.forEach((r, i) => {
      const key = `${pid}:${i}`;
      const watts = Math.abs(r.watts);
      const base = { key, title: p.title, partIds: [pid] };
      switch (r.kind) {
        case PowerDeviceKind.SOLAR_PANEL:
          solar.push({ ...base, kind: 'solar', current: watts });
          return;
        case PowerDeviceKind.RTG:
        case PowerDeviceKind.GENERATOR:
          other.push({ ...base, kind: 'rtg', current: watts });
          return;
        case PowerDeviceKind.FUEL_CELL:
          other.push({ ...base, kind: 'fuelCell', current: watts });
          return;
        case PowerDeviceKind.TEST_LOAD:
          return;
        case PowerDeviceKind.LANDING_LEG:
          legParts.push(pid);
          legWatts += watts;
          return;
        case PowerDeviceKind.CRYOCOOLER:
          coolers.push({ ...base, kind: 'cooler', icon: 'tank', rate: watts, rateTitle: 'At its highest stage' });
          return;
      }
      const what = PREVIEW_LOAD[r.kind] ?? { kind: 'other' as const, icon: 'command' as const };
      if (r.watts < 0) loads.push({ ...base, ...what, rate: watts });
      else other.push({ ...base, kind: 'rtg', current: watts });
    });
    if (p.batteryCapacity > 0) {
      batteries.push({ key: pid, title: p.title, partIds: [pid], stored: p.batteryCapacity, capacity: p.batteryCapacity, rate: 0 });
    }
  }
  if (legParts.length > 0) {
    loads.push({
      key: 'legs-aggregate', kind: 'leg', icon: 'leg',
      title: legParts.length > 1 ? `Landing Legs (${legParts.length})` : 'Landing Leg',
      partIds: legParts, rate: legWatts,
      legs: { count: legParts.length, moving: 0 },
    });
  }

  const solarGroup = groupSolar(solar, true, undefined);
  const net = budget.generation - budget.consumption;
  const facts: PowerFact[] = [
    { label: net >= 0 ? 'Surplus at rated figures' : 'Deficit at rated figures', watts: Math.abs(net) },
    {
      label: 'Batteries alone carry the loads for', watts: 0,
      text: budget.storage > 0 ? fmtEta(budget.storage / budget.consumption) : 'no battery',
    },
  ];
  const loadRows = [...loads, ...coolers];
  return {
    editor: true,
    generation: solar.length + other.length > 0
      ? { total: budget.generation, solar: solarGroup, rows: solarGroup ? other : [...solar, ...other] }
      : undefined,
    consumption: loadRows.length > 0 ? { total: budget.consumption, rows: loadRows, facts } : undefined,
    storage: batteries.length > 0
      ? { stored: budget.storage, capacity: budget.storage, rate: 0, alarms: [], facts: [], batteries }
      : undefined,
  };
}
