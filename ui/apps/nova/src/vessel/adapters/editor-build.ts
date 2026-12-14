// The editor's propulsion section from nova-server's craft document, and
// nothing else: what is in the tanks (at their starting amounts), the
// engines with their rated thrust and specific impulse, the craft's mass,
// and the tank loadout editor as its instrument. Pure.
//
// What the document cannot say yet is not filled in from anywhere else
// (the old mod's part topics are not served under the new client):
// docs/ui-design.md §20 lists what each missing piece needs from the server.

import { PowerDeviceKind } from '@nova/topic-client/proto';
import { sampleRamp, type Fact, type Store, type Subsystem, type SubsystemId, type Unit } from '../../design/model';
import { designTankRows, propellantMass } from '../../loadout/build';
import type { CatalogDoc, LoadoutModel } from '../../loadout/model';
import type { CraftDoc } from '../../staging/model';
import { fmtMass } from '../../components/loadout/codes';
import { fmtPercent } from '../../ui/format';
import { batteryStore, groupUnits, powerSubsystem, qty, tankStores, totalOf } from '../build';
import type { Instrument, SectionExtras } from '../view-model';

export interface DesignPropulsion {
  /** Undefined: the craft has neither tanks nor engines. */
  subsystem: Subsystem | undefined;
  extras: SectionExtras;
}

/** The subsystems of a craft in the editor that the document does not
 *  describe yet, named so their absence is not read as "none". */
export const EDITOR_UNSERVED: SubsystemId[] = ['com'];

/** What each rated device is, as the power view names it. */
const RATED_KIND: Record<number, string> = {
  [PowerDeviceKind.LOAD]: 'avionics',
  [PowerDeviceKind.SOLAR_PANEL]: 'solar panel',
  [PowerDeviceKind.FUEL_CELL]: 'fuel cell',
  [PowerDeviceKind.RTG]: 'RTG, when new',
  [PowerDeviceKind.GENERATOR]: 'generator',
  [PowerDeviceKind.CRYOCOOLER]: 'cryocoolers at full',
  [PowerDeviceKind.LIGHT]: 'light',
  [PowerDeviceKind.REACTION_WHEEL]: 'reaction wheel, recharging',
  [PowerDeviceKind.ION_ENGINE]: 'ion engine at full',
  [PowerDeviceKind.RADIATOR_PUMP]: 'radiator pump at full',
  [PowerDeviceKind.LANDING_LEG]: 'landing-leg motor',
};

/** The editor's power section from the server's rated figures (POW-28):
 *  each part's generation and consumption, the batteries' capacity, and
 *  the server's sums. Nothing is worked out here but grouping. */
export function designPower(doc: CraftDoc | undefined): { subsystem: Subsystem | undefined; extras: SectionExtras } {
  if (!doc?.powerBudget) return { subsystem: undefined, extras: {} };
  const supply: Unit[] = [];
  const demand: Unit[] = [];
  const batteries: Store[] = [];
  const parts: Record<string, string[]> = {};
  for (const p of doc.parts) {
    p.ratedPower.forEach((r, i) => {
      const id = `pwr/rated/${p.id}:${i}`;
      const u: Unit = { id, name: p.title, count: 1, active: 1, state: 'on', value: Math.abs(r.watts), note: RATED_KIND[r.kind] };
      parts[id] = [String(p.id)];
      (r.watts > 0 ? supply : demand).push(u);
    });
    if (p.batteryCapacity > 0) {
      const id = `pwr/ec/${p.id}`;
      batteries.push({ id, code: 'EC', name: p.title, unit: 'J', count: 1, amount: { ut: 0, value: p.batteryCapacity, rate: 0, min: 0, max: p.batteryCapacity } });
      parts[id] = [String(p.id)];
    }
  }
  const sub = powerSubsystem(batteryStore(batteries, 0), supply, demand, doc.powerBudget.generation, 'design');
  return { subsystem: sub, extras: sub ? { parts } : {} };
}

/** The engines of the craft as rated-thrust rows: one row per engine,
 *  engines of one definition as one group that opens to them. A solid
 *  motor says so (ENG-13, ENG-14). */
export function designEngines(doc: CraftDoc): { units: Unit[]; parts: Record<string, string[]> } {
  const byTitle = new Map<string, Unit[]>();
  const parts: Record<string, string[]> = {};
  for (const p of doc.parts) {
    if (!p.engine || p.maxThrust <= 0) continue;
    const id = `prp/engine/${p.id}`;
    const note = `${p.solidMotor ? 'solid motor, ' : ''}${Math.round(p.isp)} s`;
    const u: Unit = { id, name: p.title, count: 1, active: 1, state: 'on', value: p.maxThrust, note };
    parts[id] = [String(p.id)];
    const list = byTitle.get(p.title);
    if (list) list.push(u);
    else byTitle.set(p.title, [u]);
  }
  const units: Unit[] = [];
  for (const [title, list] of byTitle) {
    const group = groupUnits(`prp/engines/${title}`, title, list);
    if (group[0]?.children) {
      group[0].note = list[0].note;
      parts[group[0].id] = list.flatMap((u) => parts[u.id]);
    }
    units.push(...group);
  }
  return { units, parts };
}

/** The craft's mass with its tanks empty and at launch, kilograms. The
 *  second is undefined until the catalogue gives densities. */
export function craftMass(doc: CraftDoc, catalog: CatalogDoc | undefined): { dry: number; loaded: number | undefined } {
  const dry = doc.parts.reduce((a, p) => a + p.dryMass, 0);
  if (!catalog) return { dry, loaded: undefined };
  return { dry, loaded: dry + doc.parts.reduce((a, p) => a + propellantMass(p.tanks, catalog), 0) };
}

export function designPropulsion(doc: CraftDoc | undefined, loadout: LoadoutModel, focusPart: number | null): DesignPropulsion {
  const editor: Instrument = { kind: 'tank-loadout', id: 'prp/loadout', model: loadout, focusPart };
  // No document: nothing to describe, and the instrument says why.
  if (!doc) return { subsystem: undefined, extras: {} };
  const rows = designTankRows(doc);
  const tanks = tankStores(rows, 0);
  // A tank's slices are litres, whatever the resource (the app's table
  // of units knows only the resources it has met).
  for (const s of tanks.stores) {
    s.unit = 'L';
    for (const c of s.children ?? []) c.unit = 'L';
  }
  const engines = designEngines(doc);
  const flows = engines.units.length > 0 ? [{ label: 'Rated thrust', unit: 'N', units: engines.units }] : [];
  if (tanks.stores.length === 0 && flows.length === 0) return { subsystem: undefined, extras: {} };
  const tankParts = new Set(rows.map((r) => r.partId)).size;
  const mass = craftMass(doc, loadout.catalog);
  const facts: Fact[] = [
    { label: 'Dry mass', value: fmtMass(mass.dry) },
    ...(mass.loaded !== undefined ? [{ label: 'Mass at launch', value: fmtMass(mass.loaded) }] : []),
  ];
  return {
    subsystem: {
      id: 'prp',
      headline: (_t, self) => {
        const volume = self.stores.reduce((a, s) => a + s.amount.max, 0);
        const n = self.flows[0]?.unit === 'N' ? totalOf(self.flows[0].units) : 0;
        return self.stores.length > 0 ? `${qty(volume, 'L')} in ${tankParts} ${tankParts === 1 ? 'tank' : 'tanks'}` : `${qty(n, 'N')} rated`;
      },
      // How full the craft starts, over all its tanks (TANK-41).
      tile: (t, self) => {
        const held = self.stores.reduce((a, s) => a + sampleRamp(s.amount, t), 0);
        const room = self.stores.reduce((a, s) => a + s.amount.max, 0);
        return room > 0 ? fmtPercent(held / room) : '';
      },
      stores: tanks.stores,
      flows,
      facts,
    },
    extras: {
      storeActions: {},
      parts: { ...tanks.parts, ...engines.parts },
      instruments: [editor],
    },
  };
}
