// The Launch dialog's rules (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md
// §5, §6): which crafts it offers, how a slot reads and what is said of its
// checks, and the draft the player's changes make. The checks and the
// composed vehicle's figures are the server's (LAUNCH_SETUP); this words
// them and computes nothing of its own.
//
// Pure: no Svelte, no transport. Wire types only as far as their fields.

import type { LaunchDraft as LaunchDraftWire, LaunchSlot } from '@nova/topic-client/proto';
import { fmtDeltaV, fmtTwr, type CraftFileEntry } from '../../staging/model';

/** What the dialog reads of a LaunchSlot. */
export type SlotView = Pick<LaunchSlot, 'slot' | 'position' | 'diameter' | 'length' | 'ratingKg' | 'craft' | 'massKg' | 'adapterDiameter' | 'interfaceMismatch'> & {
  outside: { part: string; metres: number }[];
};

/** What the dialog reads of a LaunchSetup. */
export interface SetupView {
  slots: SlotView[];
  /** In firing order, as LaunchSetup.stages. */
  stages: { preview?: { deltaV: number; twr: number } }[];
  /** kg. */
  mass: number;
}

export type Draft = Pick<LaunchDraftWire, 'launcher' | 'payloads' | 'name'>;

/** KSP's node sizes by their stock diameters, metres, as the player reads
 *  them. A diameter's node size is the nearest (shape.rs `node_size`). */
const NODE_DIAMETERS = [0.625, 1.25, 2.5, 3.75, 5.0, 7.5, 10.0];

function nodeSize(diameter: number): number {
  let best = 0;
  for (let i = 1; i < NODE_DIAMETERS.length; i++) {
    if (Math.abs(NODE_DIAMETERS[i] - diameter) < Math.abs(NODE_DIAMETERS[best] - diameter)) best = i;
  }
  return best;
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
    out.push(`Adapter Ø ${fmtDimension(slot.adapterDiameter)} m on a ${fmtDimension(NODE_DIAMETERS[nodeSize(slot.diameter)])} m node`);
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
  return { launcher: draft.launcher, payloads, name: draft.name };
}

export function draftWithName(draft: Draft, name: string): Draft {
  return { launcher: draft.launcher, payloads: [...draft.payloads], name };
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
