// A vessel's stores of commands, from nova-server's VESSEL_COMMS
// (specs/design/command.md CMD-8). Pure.

import { rampRate, sampleRamp } from '@nova/topic-client/core';
import type { VesselComms, VesselStructure } from '@nova/topic-client/proto';

export interface StoreRow {
  part: number;
  title: string;
  bytes: number;
  capacity: number;
  fraction: number;
  /** Bytes a second: arriving, lost, and the net now. */
  receive: number;
  decay: number;
  net: number;
  /** Seconds to empty (net < 0) or full (net > 0); undefined when it holds. */
  eta?: { to: 'empty' | 'full'; seconds: number };
  primary: boolean;
}

export interface CommandModel {
  stores: StoreRow[];
  /** False while the vessel's store is empty (CMD-5). */
  authority: boolean;
}

export function commandFromServer(c: VesselComms | undefined, structure: VesselStructure | undefined, ut: number): CommandModel {
  if (!c) return { stores: [], authority: true };
  const titles = new Map<number, string>();
  if (structure && structure.vessel === c.vessel) for (const p of structure.parts) titles.set(p.id, p.title || p.name);
  const stores = c.stores.map((s): StoreRow => {
    const bytes = s.held ? sampleRamp(s.held, ut) : 0;
    const net = s.held ? rampRate(s.held, ut) : 0;
    const eta = net < 0 && bytes > 0
      ? { to: 'empty' as const, seconds: bytes / -net }
      : net > 0 && bytes < s.capacity
        ? { to: 'full' as const, seconds: (s.capacity - bytes) / net }
        : undefined;
    return {
      part: s.part,
      title: titles.get(s.part) ?? 'Probe core',
      bytes,
      capacity: s.capacity,
      fraction: s.capacity > 0 ? bytes / s.capacity : 0,
      receive: s.refill,
      decay: s.decay,
      net,
      eta,
      primary: s.primary,
    };
  });
  return { stores, authority: c.authority };
}
