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
import { ChargeGauge, DeployState, PowerDeviceKind, type BusCharge } from '@nova/topic-client/proto';
import {
  type Notice,
  type Ramp,
  type Store,
  type SubsystemId,
  type Unit,
  type VesselSummary,
} from '../../design/model';
import { fmtPercent } from '../../ui/format';
import {
  batteryStore,
  fraction,
  groupUnits,
  lowestStore,
  nextCoolerStage,
  powerSubsystem,
  qty,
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

/** SetSolarDeployed: these panels, extended or retracted. */
export interface SolarCommand {
  parts: number[];
  extended: boolean;
}

/** SetTestLoad. */
export interface TestLoadCommand {
  part: number;
  on: boolean;
}

export interface CoolerCommand {
  part: number;
  tank: number;
  slice: number;
  stage: number;
}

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
  const solarCommands: ServerBuilt['solar'] = new Map();
  const testLoads: ServerBuilt['testLoads'] = new Map();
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

  if (input.power) {
    const batteries: Store[] = [];
    const solar: Unit[] = [];
    const generators: Unit[] = [];
    const cells: Unit[] = [];
    const loads: Unit[] = [];
    const coolerLoads: Unit[] = [];
    const parts: Record<string, string[]> = {};
    let capacity = 0;
    let low = false;
    // Panels that unfold: the folded ones Extend all takes out, the
    // extended ones that retract, Retract all.
    const folded: number[] = [];
    const retractable: number[] = [];
    const gaugeNote = (g: ChargeGauge): string | undefined =>
      g === ChargeGauge.ALERT ? 'below 10 %' : g === ChargeGauge.CAUTION ? 'below 30 %' : undefined;
    for (const [part, entry] of ordered(input.power)) {
      const b = entry.battery;
      if (b?.charge) {
        const id = `pwr/ec/${part}`;
        batteries.push({ id, code: 'EC', name: title(part), unit: 'J', count: 1, amount: ramp(b.charge, b.capacity), note: gaugeNote(b.gauge) });
        parts[id] = [String(part)];
        if (b.low) low = true;
      }
      entry.devices.forEach((d, i) => {
        const producer =
          d.kind === PowerDeviceKind.SOLAR_PANEL || d.kind === PowerDeviceKind.FUEL_CELL || d.kind === PowerDeviceKind.GENERATOR || d.kind === PowerDeviceKind.RTG;
        const magnitude = Math.abs(d.power);
        const u: Unit = { id: `pwr/dev/${part}:${i}`, name: title(part), count: 1, active: d.on ? 1 : 0, state: d.on ? 'on' : 'off', value: magnitude };
        parts[u.id] = [String(part)];
        // What it could give now: a panel's share of its rating in sun.
        const could = d.kind === PowerDeviceKind.SOLAR_PANEL ? d.availablePower : d.ratedPower;
        if (producer) capacity += d.on ? could : 0;
        if (d.on && magnitude < could - 0.005) u.note = `of ${qty(could, 'W')}`;
        if (d.kind === PowerDeviceKind.SOLAR_PANEL) {
          const deploy = d.deploy;
          const moving = deploy && (deploy.state === DeployState.EXTENDING || deploy.state === DeployState.RETRACTING);
          if (deploy?.state === DeployState.FOLDED) {
            Object.assign(u, { state: 'standby', note: 'folded' });
            folded.push(part);
            const id = `solar/${part}/extend`;
            solarCommands.set(id, { parts: [part], extended: true });
            u.control = { id, label: 'Extend', pending: opts.pending?.(id) };
          } else if (moving) {
            Object.assign(u, { state: deploy.state === DeployState.EXTENDING ? 'standby' : u.state, note: deploy.state === DeployState.EXTENDING ? 'extending' : 'retracting' });
          } else if (!d.on) {
            Object.assign(u, { state: 'standby', note: 'no sun' });
          }
          if (deploy?.state === DeployState.EXTENDED && deploy.retractable) {
            retractable.push(part);
            const id = `solar/${part}/retract`;
            solarCommands.set(id, { parts: [part], extended: false });
            u.control = { id, label: 'Retract', pending: opts.pending?.(id) };
          }
          solar.push(u);
        } else if (d.kind === PowerDeviceKind.FUEL_CELL) {
          if (!d.on) Object.assign(u, { state: 'standby', note: `starts below ${fmtPercent(d.startBelow)}` });
          const m = d.manifold;
          if (m?.level && m.capacity > 0) {
            const store = `store ${fmtPercent(Math.max(0, Math.min(1, (m.level.value + m.level.rate * Math.max(0, ut - m.level.ut)) / m.capacity)))}${m.refilling ? ', refilling' : ''}`;
            u.note = u.note ? `${u.note}, ${store}` : store;
          }
          capacity += d.on ? 0 : d.ratedPower;
          cells.push(u);
        } else if (d.kind === PowerDeviceKind.GENERATOR || d.kind === PowerDeviceKind.RTG) {
          if (d.rtg && d.rtg.newPower > 0) {
            const left = `${fmtPercent(d.ratedPower / d.rtg.newPower)} of new, −${qty(d.rtg.yearLoss, 'W')} a year`;
            u.note = u.note ? `${u.note}, ${left}` : left;
          }
          generators.push(u);
        } else if (d.kind === PowerDeviceKind.CRYOCOOLER) {
          // One per part with cooled tanks. Short of power it runs less:
          // the note says what it would draw. A lone cooler's row is
          // named for its part, so the note says what it is.
          u.note = u.note ? `cryocooler, ${u.note}` : 'cryocooler';
          coolerLoads.push(u);
        } else {
          if (d.kind === PowerDeviceKind.TEST_LOAD) {
            const id = `testload/${part}/${d.on ? 'off' : 'on'}`;
            testLoads.set(id, { part, on: !d.on });
            u.note = u.note ? `test load, ${u.note}` : 'test load';
            u.control = { id, label: 'Load', on: d.on, pending: opts.pending?.(id) };
          } else if (d.kind === PowerDeviceKind.LIGHT) {
            u.note = u.note ? `light, ${u.note}` : 'light';
          }
          loads.push(u);
        }
      });
    }
    let solarGroup: Unit['control'];
    if (folded.length > 0) {
      const id = 'solar/all/extend';
      solarCommands.set(id, { parts: folded, extended: true });
      solarGroup = { id, label: 'Extend all', pending: opts.pending?.(id) };
    } else if (retractable.length > 0) {
      const id = 'solar/all/retract';
      solarCommands.set(id, { parts: retractable, extended: false });
      solarGroup = { id, label: 'Retract all', pending: opts.pending?.(id) };
    }
    const supply = [
      ...groupUnits('pwr/solar', 'Solar arrays', solar, solarGroup),
      ...groupUnits('pwr/rtg', 'RTGs', generators),
      ...groupUnits('pwr/cell', 'Fuel cells', cells),
    ];
    // Cryocoolers have a kind of their own; avionics, test loads and lights
    // are kinds of their own too, and share the Loads group by part.
    const demand = [...groupUnits('pwr/cooler', 'Cryocoolers', coolerLoads), ...groupUnits('pwr/load', 'Loads', loads)];
    const sub = powerSubsystem(batteryStore(batteries, ut), supply, demand, capacity, 'live');
    if (sub) {
      subsystems.pwr = sub;
      extras.pwr = { parts };
      // The charge gauge of the batteries together (power.md POW-8).
      const bus = input.bus?.gauge ?? ChargeGauge.NOMINAL;
      if (bus !== ChargeGauge.NOMINAL) {
        notices.push({
          id: `${input.vesselId}/pwr/gauge`,
          vesselId: input.vesselId,
          subsystem: 'pwr',
          title: bus === ChargeGauge.ALERT ? 'Charge below 10 %' : 'Charge below 30 %',
          kind: 'condition',
          severity: bus === ChargeGauge.ALERT ? 'warning' : 'caution',
          ut: null,
          ref: sub.stores[0]?.id,
        });
      }
      // The server raises this one itself, with its own thresholds.
      if (low) {
        notices.push({
          id: `${input.vesselId}/pwr/low`,
          vesselId: input.vesselId,
          subsystem: 'pwr',
          title: 'Battery charge low',
          kind: 'condition',
          severity: 'caution',
          ut: null,
          ref: sub.stores[0]?.id,
        });
      }
    }
  }

  return { subsystems, extras, notices, coolers, solar: solarCommands, testLoads, unserved: ['thm', 'lss', 'com', 'crw', 'sci'] };
}
