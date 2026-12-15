// The editor's propulsion section from nova-server's craft document, and
// nothing else: what is in the tanks (at their starting amounts), the
// engines with their rated thrust and specific impulse, the craft's mass,
// and the tank loadout editor as its instrument. Pure.
//
// What the document cannot say yet is not filled in from anywhere else
// (the old mod's part topics are not served under the new client):
// specs/ui-design.md §20 lists what each missing piece needs from the server.

import { PowerDeviceKind } from '@nova/topic-client/proto';
import { sampleRamp, type Fact, type Store, type Subsystem, type SubsystemId, type Unit } from '../../design/model';
import { designTankRows, propellantMass } from '../../loadout/build';
import type { CatalogDoc, LoadoutModel } from '../../loadout/model';
import type { CraftDoc } from '../../staging/model';
import { fmtMass } from '../../components/loadout/codes';
import { fmtEta, fmtPercent, fmtQty } from '../../ui/format';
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

/** What each rated device is, as the power view names it: a group's name
 *  and, for a row standing alone, its note. In the order the old editor's
 *  power view listed them (POW-26, POW-28). */
const RATED_KIND: [PowerDeviceKind, string, string][] = [
  [PowerDeviceKind.SOLAR_PANEL, 'Solar panels', 'solar panel, full rating'],
  [PowerDeviceKind.RTG, 'RTGs', 'RTG, when new'],
  [PowerDeviceKind.GENERATOR, 'Generators', 'generator'],
  [PowerDeviceKind.FUEL_CELL, 'Fuel cells', 'fuel cell, full output'],
  [PowerDeviceKind.LOAD, 'Avionics', 'avionics'],
  [PowerDeviceKind.REACTION_WHEEL, 'Reaction wheels', 'reaction wheel, recharging'],
  [PowerDeviceKind.LIGHT, 'Lights', 'light'],
  [PowerDeviceKind.ION_ENGINE, 'Ion engines', 'ion engine at full'],
  [PowerDeviceKind.CRYOCOOLER, 'Cryocoolers', 'cryocoolers at full'],
  [PowerDeviceKind.RADIATOR_PUMP, 'Radiator pumps', 'radiator pump at full'],
  [PowerDeviceKind.LANDING_LEG, 'Landing-leg motors', 'landing-leg motor'],
];

/** The editor's power section from the server's rated figures (POW-28):
 *  generation, consumption and storage as the old editor's power view
 *  showed them, each kind a group with its total, and the budget the
 *  server summed. The one figure worked out here is how long the
 *  batteries alone carry the rated loads (POW-60). */
export function designPower(doc: CraftDoc | undefined): { subsystem: Subsystem | undefined; extras: SectionExtras } {
  if (!doc?.powerBudget) return { subsystem: undefined, extras: {} };
  const byKind = new Map<number, Unit[]>();
  const batteries: Store[] = [];
  const parts: Record<string, string[]> = {};
  const producing = new Set<number>();
  for (const p of doc.parts) {
    p.ratedPower.forEach((r, i) => {
      const id = `pwr/rated/${p.id}:${i}`;
      const kind = RATED_KIND.find(([k]) => k === r.kind);
      const u: Unit = { id, name: p.title, count: 1, active: 1, state: 'on', value: Math.abs(r.watts), note: kind?.[2] };
      parts[id] = [String(p.id)];
      if (r.watts > 0) producing.add(r.kind);
      byKind.set(r.kind, [...(byKind.get(r.kind) ?? []), u]);
    });
    if (p.batteryCapacity > 0) {
      const id = `pwr/ec/${p.id}`;
      batteries.push({ id, code: 'EC', name: p.title, unit: 'J', count: 1, amount: { ut: 0, value: p.batteryCapacity, rate: 0, min: 0, max: p.batteryCapacity } });
      parts[id] = [String(p.id)];
    }
  }
  const supply: Unit[] = [];
  const demand: Unit[] = [];
  const known = new Set(RATED_KIND.map(([k]) => k));
  for (const [kind, name] of RATED_KIND) {
    const units = byKind.get(kind);
    if (!units) continue;
    const rows = groupUnits(`pwr/rated/${kind}`, name, units);
    // A group is named for its kind: its members need not say it again.
    for (const r of rows) {
      if (!r.children) continue;
      r.note = RATED_KIND.find(([k]) => k === kind)?.[2].split(', ')[1];
      r.children = r.children.map((c) => ({ ...c, note: undefined }));
    }
    (producing.has(kind) ? supply : demand).push(...rows);
    for (const r of rows) if (r.children) parts[r.id] = r.children.flatMap((c) => parts[c.id] ?? []);
  }
  for (const [kind, units] of byKind) {
    if (known.has(kind)) continue;
    (producing.has(kind) ? supply : demand).push(...units);
  }
  const sub = powerSubsystem(batteryStore(batteries, 0), supply, demand, doc.powerBudget.generation, 'design');
  if (sub) {
    sub.flows[0].ordered = true;
    sub.flows[1].ordered = true;
    sub.facts = budgetFacts(doc.powerBudget);
  }
  return { subsystem: sub, extras: sub ? { parts } : {} };
}

/** The budget in words: the server's sums, the balance, and how long the
 *  batteries alone would carry the loads at their rated draw (POW-60).
 *  Test loads are not counted (POW-21). */
export function budgetFacts(b: { generation: number; consumption: number; storage: number }): Fact[] {
  const facts: Fact[] = [];
  const w = (v: number): { value: string; unit: string } => {
    const q = fmtQty(Math.abs(v), 'W');
    return { value: q.text, unit: q.unit };
  };
  const net = b.generation - b.consumption;
  facts.push({ label: net >= 0 ? 'Surplus at rated figures' : 'Deficit at rated figures', ...w(net) });
  if (b.consumption > 0 && b.storage > 0) {
    facts.push({ label: 'Batteries alone carry the loads for', value: fmtEta(b.storage / b.consumption) });
  } else if (b.consumption > 0) {
    facts.push({ label: 'Batteries alone carry the loads for', value: 'no battery' });
  }
  return facts;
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
  // A tank volume's tanks are litres, whatever the resource (the app's table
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
