// The Launch dialog's rules (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md
// §5, §6): which crafts it offers, how a slot reads and what is said of its
// checks, and the draft the player's changes make. The checks and the
// composed vehicle's figures are the server's (LAUNCH_SETUP); this words
// them and computes nothing of its own.
//
// Pure: no Svelte, no transport. Wire types only as far as their fields.

import type { LaunchSeat, LaunchSlot, RosterKerbal } from '@nova/topic-client/proto';
import { fmtDeltaV, fmtTwr, type CraftFileEntry } from '../../staging/model';
import { seatConsole, seatTitle, traitGlyph, type SeatConsole } from '../crew/seats';

/** What the dialog reads of a LaunchSlot. */
export type SlotView = Pick<LaunchSlot, 'slot' | 'position' | 'diameter' | 'length' | 'ratingKg' | 'craft' | 'massKg' | 'adapterDiameter' | 'interfaceMismatch' | 'nodeDiameter'> & {
  outside: { part: string; metres: number }[];
};

/** What the dialog reads of a LaunchSeat. */
export type SeatView = Pick<LaunchSeat, 'slot' | 'part' | 'seat' | 'partTitle' | 'payload' | 'title' | 'console' | 'kerbal' | 'warnings'>;

/** What the dialog reads of a RosterKerbal. */
export type KerbalView = Pick<RosterKerbal, 'name' | 'trait' | 'veteran'>;

/** What the dialog reads of a LaunchSetup. */
export interface SetupView {
  slots: SlotView[];
  /** In firing order, as LaunchSetup.stages. */
  stages: { preview?: { deltaV: number; twr: number } }[];
  /** kg. */
  mass: number;
  /** One per seat, titled first, as the server orders them. */
  seats: SeatView[];
  /** Who can be picked: alive and in no vessel, in roster order. */
  available: KerbalView[];
}

/** A kerbal in a seat, as LaunchDraft.crew names one. */
export interface SeatPickView {
  slot: number;
  part: number;
  seat: number;
  /** '' for nobody. */
  kerbal: string;
}

/** The draft the dialog sends (LaunchDraft). `crew` is read only with
 *  `setCrew`: until the player picks, the server's pre-fill stands. */
export interface Draft {
  launcher: string;
  payloads: string[];
  name: string;
  crew?: SeatPickView[];
  setCrew?: boolean;
}

/** A length in metres as a dimension is written: as many decimals as it
 *  has, up to three, and at least one ("2.5", "0.625", "5.0"). */
export function fmtDimension(m: number): string {
  const s = m.toFixed(3).replace(/0+$/, '');
  return s.endsWith('.') ? `${s}0` : s;
}

/** Tonnes to one decimal, for a slot's masses. */
const tonnes = (kg: number): string => (kg / 1000).toFixed(1);

/** What is said under a slot: one line per check the craft chosen for it
 *  fails. The server's checks never refuse a launch. */
export function warnings(slot: SlotView): string[] {
  const out: string[] = [];
  if (slot.craft && slot.massKg > slot.ratingKg) {
    out.push(`${tonnes(slot.massKg)} t: ${tonnes(slot.massKg - slot.ratingKg)} t over this payload's mass`);
  }
  for (const o of slot.outside) out.push(`${o.part} sticks out ${o.metres.toFixed(2)} m`);
  if (slot.interfaceMismatch) {
    out.push(`Adapter Ø ${fmtDimension(slot.adapterDiameter)} m on a ${fmtDimension(slot.nodeDiameter)} m node`);
  }
  return out;
}

export interface SlotRow {
  slot: number;
  /** "Payload 1": slots are counted from one where the player reads them. */
  label: string;
  /** "top, Ø 2.5 m × 6.0 m, ≤ 4.2 t": where it is and what it takes. */
  contract: string;
  craft: string;
  warnings: string[];
}

export function slotRows(setup: SetupView): SlotRow[] {
  return setup.slots.map((s) => ({
    slot: s.slot,
    label: `Payload ${s.slot + 1}`,
    contract: `${s.position}, Ø ${fmtDimension(s.diameter)} m × ${fmtDimension(s.length)} m, ≤ ${tonnes(s.ratingKg)} t`,
    craft: s.craft,
    warnings: warnings(s),
  }));
}

export interface CraftChoice {
  name: string;
  /** kg as launched. */
  mass: number;
  /** The slot's choice, which is no longer a payload craft file (deleted,
   *  renamed or rebuilt since it was chosen). */
  missing: boolean;
}

/** The crafts a slot may hold: payload crafts, those with exactly one
 *  Payload Adapter and no Payload part; and the slot's choice, whatever it
 *  is now, so that the picker shows it. */
export function payloadChoices(files: readonly CraftFileEntry[], slot: Pick<SlotView, 'craft' | 'massKg'>): CraftChoice[] {
  const choices = files
    .filter((f) => f.adapters === 1 && f.payloadSlots === 0)
    .map((f) => ({ name: f.name, mass: f.loadedMass, missing: false }));
  if (slot.craft && !choices.some((c) => c.name === slot.craft)) choices.push({ name: slot.craft, mass: slot.massKg, missing: true });
  return choices;
}

export interface VehicleChoice {
  name: string;
  mass: number;
  /** "2 payloads", "payload craft", or '' for a craft with neither. */
  kind: string;
}

/** The crafts a mission may be launched on, from the space centre: every
 *  craft file. A payload craft is launched alone, without its adapter. */
export function vehicleChoices(files: readonly CraftFileEntry[]): VehicleChoice[] {
  return files.map((f) => ({
    name: f.name,
    mass: f.loadedMass,
    kind: f.payloadSlots > 0 ? `${f.payloadSlots} ${f.payloadSlots === 1 ? 'payload' : 'payloads'}` : f.adapters > 0 ? 'payload craft' : '',
  }));
}

export interface StageFigures {
  /** The stage number as the staging stack shows it: the last to fire is 0. */
  stage: number;
  deltaV: string;
  twr: string;
}

/** The composed vehicle's stages as the staging stack lists them, the
 *  first to fire at the top with the highest number, written as it writes
 *  them. */
export function vehicleStages(setup: SetupView): StageFigures[] {
  const n = setup.stages.length;
  return setup.stages.map((s, i) => ({ stage: n - 1 - i, deltaV: fmtDeltaV(s.preview?.deltaV), twr: fmtTwr(s.preview?.twr) }));
}

/** The draft with `craft` in slot `slot` ('' for none); the other slots
 *  keep theirs. */
export function draftWithPayload(draft: Draft, slot: number, craft: string): Draft {
  const payloads = [...draft.payloads];
  while (payloads.length <= slot) payloads.push('');
  payloads[slot] = craft;
  return { ...copy(draft), payloads };
}

export function draftWithName(draft: Draft, name: string): Draft {
  return { ...copy(draft), name };
}

/** A draft that shares nothing with `draft`. The server drops the picks
 *  of a slot whose payload changed and pre-fills its seats again. */
function copy(draft: Draft): Draft {
  const out: Draft = { launcher: draft.launcher, payloads: [...draft.payloads], name: draft.name };
  if (draft.crew) out.crew = draft.crew.map((p) => ({ ...p }));
  if (draft.setCrew !== undefined) out.setCrew = draft.setCrew;
  return out;
}

// ---- The Crew tab (crew seats design §3) ------------------------------------

export interface CrewRow {
  slot: number;
  part: number;
  seat: number;
  partTitle: string;
  /** The payload craft's title; '' for the launcher's seats. */
  payload: string;
  /** As the player reads it: an untitled seat is "Passenger". */
  title: string;
  console: SeatConsole;
  /** '' for nobody. */
  kerbal: string;
  warnings: string[];
}

/** One row per seat, in the server's order (titled seats first). */
export function crewRows(setup: SetupView): CrewRow[] {
  return setup.seats.map((s) => ({
    slot: s.slot,
    part: s.part,
    seat: s.seat,
    partTitle: s.partTitle,
    payload: s.payload,
    title: seatTitle(s.title),
    console: seatConsole(s.console),
    kerbal: s.kerbal,
    warnings: [...s.warnings],
  }));
}

const sameSeat = (a: Pick<CrewRow, 'slot' | 'part' | 'seat'>, b: Pick<CrewRow, 'slot' | 'part' | 'seat'>): boolean =>
  a.slot === b.slot && a.part === b.part && a.seat === b.seat;

export interface KerbalChoice {
  /** '' for an empty seat. */
  name: string;
  trait: string;
  /** "Jebediah Kerman · P", or "— empty —". */
  label: string;
}

/** What a seat's picker offers: empty first, then the available kerbals no
 *  other seat holds, and the seat's own kerbal wherever they are. */
export function crewChoices(setup: SetupView, row: CrewRow): KerbalChoice[] {
  const elsewhere = new Set(setup.seats.filter((s) => !sameSeat(s, row) && s.kerbal).map((s) => s.kerbal));
  const out: KerbalChoice[] = [{ name: '', trait: '', label: '— empty —' }];
  for (const k of setup.available) {
    if (!elsewhere.has(k.name)) out.push({ name: k.name, trait: k.trait, label: `${k.name} · ${traitGlyph(k.trait)}` });
  }
  if (row.kerbal && !out.some((c) => c.name === row.kerbal)) out.push({ name: row.kerbal, trait: '', label: row.kerbal });
  return out;
}

export interface CrewGroup {
  /** "Mk1-3 Command Pod", or "Mun Lander II · Mk2 Lander Can" for a
   *  payload's part. */
  heading: string;
  rows: CrewRow[];
}

/** The rows under their parts: each run of rows of one part under one
 *  heading. Titled seats come first, so a part with titled and untitled
 *  seats is headed twice. */
export function crewGroups(rows: readonly CrewRow[]): CrewGroup[] {
  const out: CrewGroup[] = [];
  let last: CrewRow | undefined;
  for (const r of rows) {
    if (!last || last.slot !== r.slot || last.part !== r.part) {
      out.push({ heading: r.payload ? `${r.payload} · ${r.partTitle}` : r.partTitle, rows: [] });
    }
    out[out.length - 1].rows.push(r);
    last = r;
  }
  return out;
}

/** The draft with `kerbal` in `row`'s seat: the player has chosen, so every
 *  seat's kerbal is sent, and a kerbal who sat elsewhere leaves that seat. */
export function draftWithCrew(draft: Draft, setup: SetupView, row: CrewRow, kerbal: string): Draft {
  const crew = setup.seats.map((s) => ({
    slot: s.slot,
    part: s.part,
    seat: s.seat,
    kerbal: sameSeat(s, row) ? kerbal : kerbal && s.kerbal === kerbal ? '' : s.kerbal,
  }));
  return { ...copy(draft), crew, setCrew: true };
}

// ---- A procedural part's dimensions (PartInfo.shape) ------------------------

/** "Diameter", "Top taper end": the key without its unit, as words. */
export function dimLabel(key: string): string {
  const words = key.replace(/_(m|kg|fraction)$/, '').split('_').join(' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** The unit in the key. A fraction is of another dimension: a taper's
 *  length of the part's length, a taper's end of the part's diameter. */
export function dimUnit(key: string): string {
  if (key.endsWith('_kg')) return 'kg';
  if (key.endsWith('_m')) return 'm';
  if (key.endsWith('_end_fraction')) return '× Ø';
  if (key.endsWith('_fraction')) return '× length';
  return '';
}
