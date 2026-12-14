// NOVA-SERVER DATA PATH, as a pure function: what the server serves per
// vessel today (VESSEL_TANKS, VESSEL_POWER, part titles from
// VESSEL_STRUCTURE) as the subsystems the view draws.
//
// The server sends ramps, so nothing here is resampled as time passes:
// the result changes only when a frame arrives, and the view moves the
// numbers from the clock.
//
// Thermal, life support, comms, crew and science have no topic yet. The
// adapter names them as unserved; it does not guess at them.

import type { PartPower, PartTanks } from '@nova/topic-client/proto';
import type { BusCharge } from '@nova/topic-client/proto';
import { buildServerPower, type CoolerCommand, type SolarCommand, type TestLoadCommand } from './server-power';
import {
  type Notice,
  type Ramp,
  type SubsystemId,
  type VesselSummary,
} from '../../design/model';
import { fmtPercent } from '../../ui/format';
import {
  fraction,
  lowestStore,
  nextCoolerStage,
  tankStores,
  type TankRow,
} from '../build';
import type { SectionExtras } from '../view-model';

export interface ServerInput {
  vesselId: string;
  /** Part order and titles, when the structure has arrived. */
  parts?: { id: number; title: string }[];
  tanks?: ReadonlyMap<number, PartTanks>;
  power?: ReadonlyMap<number, PartPower>;
  /** The vessel's batteries together (VesselPower.bus). */
  bus?: BusCharge;
}

export type { SolarCommand, TestLoadCommand, CoolerCommand };

export interface ServerBuilt {
  subsystems: VesselSummary['subsystems'];
  extras: Partial<Record<SubsystemId, SectionExtras>>;
  notices: Notice[];
  /** Control id to the SetTankCooling command it sends. */
  coolers: Map<string, CoolerCommand>;
  /** Control id to the SetSolarDeployed command it sends. */
  solar: Map<string, SolarCommand>;
  /** Control id to the SetTestLoad command it sends. */
  testLoads: Map<string, TestLoadCommand>;
  /** What the server has no topic for. */
  unserved: SubsystemId[];
}

interface RampWire {
  ut: number;
  value: number;
  rate: number;
  min?: number;
  max?: number;
}

const ramp = (r: RampWire, capacity: number): Ramp => ({ ut: r.ut, value: r.value, rate: r.rate, min: r.min ?? 0, max: r.max ?? capacity });

export function buildServer(input: ServerInput, opts: { pending?: (controlId: string) => boolean } = {}): ServerBuilt {
  // Sums are anchored at the newest frame, not at the clock: the result
  // then changes only when the server says something.
  let ut = 0;
  for (const entry of input.tanks?.values() ?? []) for (const s of entry.slices) ut = Math.max(ut, s.amount?.ut ?? 0);
  for (const entry of input.power?.values() ?? []) ut = Math.max(ut, entry.battery?.charge?.ut ?? 0);
  const subsystems: ServerBuilt['subsystems'] = {};
  const extras: ServerBuilt['extras'] = {};
  const notices: Notice[] = [];
  const coolers: ServerBuilt['coolers'] = new Map();
  const titles = new Map(input.parts?.map((p) => [p.id, p.title]));
  const title = (id: number): string => titles.get(id) ?? `Part ${id}`;
  // Structure order where there is one; the topic's own order until then.
  const ordered = <T,>(m: ReadonlyMap<number, T>): [number, T][] => {
    const ids = input.parts ? input.parts.map((p) => p.id).filter((id) => m.has(id)) : [...m.keys()];
    return ids.map((id) => [id, m.get(id)!]);
  };

  if (input.tanks) {
    const rows: TankRow[] = [];
    for (const [part, entry] of ordered(input.tanks)) {
      const byResource = new Map<string, { row: TankRow; ramps: Ramp[] }>();
      for (const s of entry.slices) {
        if (!s.amount) continue;
        let g = byResource.get(s.resource);
        if (!g) {
          let controlId: string | undefined;
          if (s.coolingMaxStage > 0) {
            const stage = nextCoolerStage({ stage: s.coolingStage, maxStage: s.coolingMaxStage });
            controlId = `cooler/${part}:${s.tank}:${s.slice}/stage/${stage}`;
            coolers.set(controlId, { part, tank: s.tank, slice: s.slice, stage });
          }
          g = {
            row: {
              partId: String(part),
              title: title(part),
              resource: s.resource,
              amount: ramp(s.amount, s.capacity),
              boiloff: 0,
              // With several slices of one resource, the first one's
              // cooler is the one shown and switched.
              cooler:
                s.tier > 0
                  ? {
                      tier: s.tier, stage: s.coolingStage, maxStage: s.coolingMaxStage, controlId, pending: controlId ? opts.pending?.(controlId) : false,
                      power: s.coolerPower, ratedPower: s.coolerRatedPower,
                    }
                  : undefined,
            },
            ramps: [],
          };
          byResource.set(s.resource, g);
          rows.push(g.row);
        }
        g.ramps.push(ramp(s.amount, s.capacity));
        g.row.boiloff += s.boiloffRate;
      }
      for (const g of byResource.values()) {
        if (g.ramps.length > 1) {
          // Slices of one resource on one part are one tank to the player.
          const at = Math.max(...g.ramps.map((r) => r.ut));
          g.row.amount = {
            ut: at,
            value: g.ramps.reduce((a, r) => a + Math.max(r.min, Math.min(r.max, r.value + r.rate * Math.max(0, at - r.ut))), 0),
            rate: g.ramps.reduce((a, r) => a + r.rate, 0),
            min: 0,
            max: g.ramps.reduce((a, r) => a + r.max, 0),
          };
        }
      }
    }
    if (rows.length > 0) {
      const tanks = tankStores(rows, ut);
      subsystems.prp = {
        id: 'prp',
        headline: (t, self) => {
          const low = lowestStore(self.stores, t);
          return low ? `${low.code} ${fmtPercent(fraction(low, t))}` : '';
        },
        tile: (t, self) => {
          const low = lowestStore(self.stores, t);
          return low ? fmtPercent(fraction(low, t)) : '';
        },
        stores: tanks.stores,
        flows: [],
        facts: [],
      };
      extras.prp = { storeActions: tanks.actions, parts: tanks.parts };
    }
  }

  let solarCommands: ServerBuilt['solar'] = new Map();
  let testLoads: ServerBuilt['testLoads'] = new Map();
  if (input.power) {
    const built = buildServerPower({
      vesselId: input.vesselId,
      power: input.power,
      tanks: input.tanks,
      bus: input.bus,
      order: ordered(input.power).map(([id]) => id),
      title,
      ut,
      pending: opts.pending,
      coolers,
    });
    solarCommands = built.solar;
    testLoads = built.testLoads;
    if (built.subsystem) {
      subsystems.pwr = built.subsystem;
      extras.pwr = { parts: built.parts };
      notices.push(...built.notices);
    }
  }

  return { subsystems, extras, notices, coolers, solar: solarCommands, testLoads, unserved: ['thm', 'lss', 'com', 'crw', 'sci'] };
}
