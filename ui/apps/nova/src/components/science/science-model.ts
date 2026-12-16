// The flight Science section from nova-server's VESSEL_SCIENCE
// (specs/design/science.md SCI-9), titled from VESSEL_STRUCTURE. Pure.

import { sampleRamp } from '@nova/topic-client/core';
import type { VesselScience, VesselStructure } from '@nova/topic-client/proto';

export interface LayerRow {
  name: string;
  bottomKm: number;
  topKm: number;
  /** Fidelity aboard and at home, 0 to 1. */
  stored: number;
  archived: number;
  /** The vessel is in it now. */
  here: boolean;
}

export interface InstrumentRow {
  part: number;
  title: string;
  experiment: string;
  enabled: boolean;
  body: string;
  /** "" when in no layer: below the floor, above the atmosphere, or none. */
  layer: string;
  layers: LayerRow[];
  /** Layers complete aboard or at home, of all. */
  sealed: number;
}

export interface StorageRow {
  part: number;
  title: string;
  used: number;
  capacity: number;
  files: number;
}

export interface ScienceModel {
  instruments: InstrumentRow[];
  storages: StorageRow[];
  /** The file on its way home: what, and how much of it has gone. */
  sending?: { subject: string; fraction: number };
}

const COMPLETE = 0.999;

export function scienceFromServer(s: VesselScience | undefined, structure: VesselStructure | undefined, ut: number): ScienceModel {
  if (!s) return { instruments: [], storages: [] };
  const titles = new Map<number, string>();
  if (structure && structure.vessel === s.vessel) for (const p of structure.parts) titles.set(p.id, p.title || p.name);
  const instruments = s.instruments.map((i): InstrumentRow => {
    const layers = i.layers.map((l) => ({
      name: l.name,
      bottomKm: l.bottom / 1000,
      topKm: l.top / 1000,
      stored: l.stored,
      archived: l.archived,
      here: l.name === i.layer,
    }));
    return {
      part: i.part,
      title: titles.get(i.part) ?? 'Thermometer',
      experiment: i.experiment,
      enabled: i.enabled,
      body: i.body,
      layer: i.layer,
      layers,
      sealed: layers.filter((l) => Math.max(l.stored, l.archived) >= COMPLETE).length,
    };
  });
  const storages = s.storages.map((st): StorageRow => ({
    part: st.part,
    title: titles.get(st.part) ?? 'Data storage',
    used: st.used,
    capacity: st.capacity,
    files: st.files.length,
  }));
  const sending = s.sending && s.sending.sent && s.sending.bytes > 0
    ? { subject: s.sending.subject, fraction: Math.min(1, sampleRamp(s.sending.sent, ut) / s.sending.bytes) }
    : undefined;
  return { instruments, storages, sending };
}

/** "atm-profile@Kerbin:troposphere" as the player reads it. */
export function subjectTitle(subject: string): string {
  const [exp, rest] = subject.split('@');
  const [body, variant] = (rest ?? '').split(':');
  const what = exp === 'atm-profile' ? 'Atmospheric profile' : exp;
  return [what, body, variant].filter(Boolean).join(' · ');
}
