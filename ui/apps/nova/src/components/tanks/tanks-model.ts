// What the tanks panel draws, independent of where the numbers come from.
// Two adapters produce it: TanksViewLegacy (per-part topics published by the
// KSP mod through Dragonglass) and TanksViewServer (nova-server's topic
// channel). TanksView renders it and knows about neither.

import { rampRate, sampleRamp } from '@nova/topic-client/core';
import type { PartTanks } from '@nova/topic-client/proto';

export interface TankCooling {
  /** Insulation tier index: 0 MLI, 1 HVY, 2 BAC, 3 ZBO. */
  tier: number;
  stage: number;
  /** 0 when there is no cryocooler to switch. */
  maxStage: number;
  /** Advance to the next stage, wrapping to off. */
  cycle(): void;
  /** A stage change is on its way: the chip holds still until the server answers. */
  pending: boolean;
}

/** One resource on one part, summed over that part's tank slices. */
export interface TankResourceRow {
  resourceId: string;
  /** Litres. */
  contents: number;
  capacity: number;
  /** Litres per second, negative when draining. */
  rate: number;
  /** Boil-off, litres per day, and the capacity of the slices it comes from. */
  boiloffLitresPerDay: number;
  boiloffCapacity: number;
  /** Present when the slice has insulation above the MLI baseline. */
  cooling?: TankCooling;
}

export interface TankPartModel {
  id: string;
  title: string;
  resources: TankResourceRow[];
}

// ---- From nova-server's VESSEL_TANKS topic ---------------------------------

/** Boil-off is shown per 24-hour day, as the old path did. */
const SECONDS_PER_DAY = 86_400;

/** A part as the vessel's structure names it. */
export interface TankPartName {
  id: number;
  title: string;
}

/** Sets a slice's cryocooler stage (`SetTankCooling`). */
export type CycleCooling = (part: number, tank: number, slice: number, stage: number) => void;

/** Whether a cooler's command is on its way, by `coolingKey`. */
export type CoolingPending = (key: string) => boolean;

/** The key a slice's cryocooler chip is pending under. */
export function coolingKey(part: number, tank: number, slice: number): string {
  return `cooler/${part}:${tank}:${slice}`;
}

function rowsFor(entry: PartTanks, ut: number, cycle: CycleCooling | undefined, pending: CoolingPending | undefined): TankResourceRow[] {
  const rows = new Map<string, TankResourceRow>();
  for (const s of entry.slices) {
    const amount = s.amount;
    if (!amount) continue;
    let row = rows.get(s.resource);
    if (!row) {
      row = {
        resourceId: s.resource,
        contents: 0,
        capacity: 0,
        rate: 0,
        boiloffLitresPerDay: 0,
        boiloffCapacity: 0,
        // With several slices of one resource, the first one's cooler
        // is the one shown and switched.
        cooling: s.tier > 0
          ? {
              tier: s.tier,
              stage: s.coolingStage,
              maxStage: s.coolingMaxStage,
              cycle: () => cycle?.(entry.part, s.tank, s.slice, (s.coolingStage + 1) % (s.coolingMaxStage + 1)),
              pending: pending?.(coolingKey(entry.part, s.tank, s.slice)) ?? false,
            }
          : undefined,
      };
      rows.set(s.resource, row);
    }
    row.contents += sampleRamp(amount, ut);
    row.capacity += s.capacity;
    row.rate += rampRate(amount, ut);
    if (s.boiloffRate > 0) {
      row.boiloffLitresPerDay += s.boiloffRate * SECONDS_PER_DAY;
      row.boiloffCapacity += s.capacity;
    }
  }
  return [...rows.values()];
}

/**
 * The Tanks section from nova-server: each tank part in the structure's
 * order, named by its title, with its resources summed over its slices at
 * `ut` (litres, litres per second). Nothing while the tanks topic is absent
 * or before the structure has named the parts.
 */
export function buildTankModel(
  tanks: ReadonlyMap<number, PartTanks> | undefined,
  ut: number,
  parts: readonly TankPartName[] | undefined,
  cycle?: CycleCooling,
  pending?: CoolingPending,
): TankPartModel[] {
  if (!tanks || !parts) return [];
  return parts
    .filter((p) => tanks.has(p.id))
    .map((p) => ({ id: String(p.id), title: p.title, resources: rowsFor(tanks.get(p.id)!, ut, cycle, pending) }));
}
