// CraftDoc -> the tanks of the loadout editor, and the arithmetic of a
// loadout: what it takes of the tank volume, what is free, what it weighs, and
// each change a player can make to it. Pure.

import type { Ramp } from '../design/model';
import type { CraftDoc, DocPart } from '../staging/model';
import type { TankRow } from '../vessel/build';
import type { CatalogDoc, CatalogResource, EngineGroup, LoadoutTank, TankGroup } from './model';

const sameIds = (a: number[], b: number[]): boolean => a.length === b.length && a.every((x, i) => x === b[i]);
const sameLoadout = (a: LoadoutTank[], b: LoadoutTank[]): boolean =>
  a.length === b.length && a.every((s, i) => s.resource === b[i].resource && s.capacity === b[i].capacity && s.tier === b[i].tier && s.amount === b[i].amount);

/**
 * The craft's tanks, in craft order. Members of a symmetry group that are
 * the same definition and loaded alike are one row; a member loaded
 * differently is a row of its own, so nothing is changed that is not shown.
 */
export function tankGroups(doc: CraftDoc): TankGroup[] {
  const byId = new Map(doc.parts.map((p) => [p.id, p]));
  const done = new Set<number>();
  const out: TankGroup[] = [];
  for (const p of doc.parts) {
    if (p.tankVolume <= 0 || done.has(p.id)) continue;
    const mates = p.symmetry
      .map((id) => byId.get(id))
      .filter((o): o is DocPart => !!o && !done.has(o.id) && o.id !== p.id && o.name === p.name && o.tankVolume === p.tankVolume && o.tanksUninitialised === p.tanksUninitialised && sameLoadout(o.tanks, p.tanks) && sameIds(o.tankEngines, p.tankEngines) && o.tankLoadedFor === p.tankLoadedFor && o.tankFixed === p.tankFixed && o.leavesWith === p.leavesWith && sameIds(o.tankFeeds, p.tankFeeds));
    const parts = [p.id, ...mates.map((o) => o.id)].sort((a, b) => a - b);
    for (const id of parts) done.add(id);
    out.push({
      key: `t${parts[0]}`,
      parts,
      title: p.title,
      of: p.symmetry.length + 1,
      volume: p.tankVolume,
      holds: p.tankHolds,
      dryMass: p.dryMass,
      tanks: p.tanks.map((t) => ({ ...t })),
      uninitialised: p.tanksUninitialised,
      emptied: !p.tanksUninitialised && p.tanks.length === 0,
      engines: p.tankEngines,
      loadedFor: p.tankLoadedFor,
      fixed: p.tankFixed,
      leavesWith: p.leavesWith,
      feeds: p.tankFeeds,
    });
  }
  return out;
}

/** The group that holds a part, for "show me this tank". */
export function tankOf(tanks: TankGroup[], part: number): TankGroup | undefined {
  return tanks.find((t) => t.parts.includes(part));
}

// ---- The arithmetic -----------------------------------------------------------

export function penalty(tier: number, catalog: CatalogDoc | undefined): number {
  return catalog?.tiers.find((t) => t.tier === tier)?.volumePenalty ?? 0;
}

/** What one tank takes of its tank volume: its capacity and its insulation. */
export function tankFootprint(s: LoadoutTank, catalog: CatalogDoc | undefined): number {
  return s.capacity * (1 + penalty(s.tier, catalog));
}

export function footprint(tanks: LoadoutTank[], catalog: CatalogDoc | undefined): number {
  return tanks.reduce((a, s) => a + tankFootprint(s, catalog), 0);
}

/** Litres of the tank volume no tank or insulation takes. Negative: over. */
export function freeVolume(group: Pick<TankGroup, 'volume'>, tanks: LoadoutTank[], catalog: CatalogDoc | undefined): number {
  return group.volume - footprint(tanks, catalog);
}

export function resourceOf(name: string, catalog: CatalogDoc | undefined): CatalogResource | undefined {
  return catalog?.resources.find((r) => r.name === name);
}

/** Kilograms of what the tanks hold at launch: their starting amounts. */
export function propellantMass(tanks: LoadoutTank[], catalog: CatalogDoc | undefined): number {
  return tanks.reduce((a, s) => a + s.amount * (resourceOf(s.resource, catalog)?.density ?? 0), 0);
}

/** How full a tank starts, 0 to 1. A tank of no capacity is empty. */
export function fillFraction(s: LoadoutTank): number {
  return s.capacity > 0 ? Math.min(1, Math.max(0, s.amount / s.capacity)) : 0;
}

/** How full a tank volume starts, over all its tanks: litres in them over
 *  litres it could hold (TANK-34, TANK-41). 0 with no tanks. */
export function tankFill(tanks: LoadoutTank[]): number {
  const room = tanks.reduce((a, s) => a + s.capacity, 0);
  return room > 0 ? Math.min(1, tanks.reduce((a, s) => a + s.amount, 0) / room) : 0;
}

/** A starting amount on a slider's scale: kept to a tenth of a litre, and
 *  snapped to empty and full within half a percent, so a drag to either
 *  end lands there exactly. */
export function amountAt(capacity: number, fraction: number): number {
  const f = Math.min(1, Math.max(0, fraction));
  if (f <= 0.005) return 0;
  if (f >= 0.995) return capacity;
  return Math.min(capacity, Math.round(capacity * f * 10) / 10);
}

/** A tank at another capacity, as full as it was (TANK-41: resizing a
 *  tank, or changing its tier, keeps its fill fraction). */
function resized(s: LoadoutTank, capacity: number): LoadoutTank {
  return { ...s, capacity, amount: capacity * fillFraction(s) };
}

/** Tank `at` starting with `amount` litres, held to what it can hold. */
export function withAmount(tanks: LoadoutTank[], at: number, amount: number): LoadoutTank[] {
  return tanks.map((s, i) => (i === at ? { ...s, amount: Math.min(s.capacity, Math.max(0, amount)) } : s));
}

/** Capacities are kept to a tenth of a litre, rounded down, so a tank
 *  made to fit a space does fit it. */
const tenth = (litres: number): number => Math.max(0, Math.floor(litres * 10 + 1e-6) / 10);

/**
 * The resources this tank volume could be given that it does not hold yet: what
 * the definition allows, of what the catalogue says a tank can hold (not
 * electric charge).
 */
export function addable(group: TankGroup, tanks: LoadoutTank[], catalog: CatalogDoc | undefined): CatalogResource[] {
  if (!catalog || group.fixed) return [];
  const held = new Set(tanks.map((s) => s.resource));
  return catalog.resources.filter((r) => r.fluid && !held.has(r.name) && (group.holds.length === 0 || group.holds.includes(r.name)));
}

// ---- The changes ---------------------------------------------------------------
// Each returns the whole loadout to send. None checks that it fits: the
// server decides, and says why not.

export function withCapacity(tanks: LoadoutTank[], at: number, capacity: number): LoadoutTank[] {
  return tanks.map((s, i) => (i === at ? resized(s, capacity) : s));
}

/**
 * Tank `at` under another insulation tier, in the room it already takes:
 * its footprint stays and its capacity becomes what that footprint holds
 * under the new tier. No other tank moves and nothing is carved out of
 * what is free, so a change of tier always fits.
 */
export function withTier(tanks: LoadoutTank[], at: number, tier: number, catalog: CatalogDoc | undefined): LoadoutTank[] {
  return tanks.map((s, i) => (i === at ? { ...resized(s, capacityUnder(s, tier, catalog)), tier } : s));
}

/** What a tank would hold under another tier, in the room it takes now. */
export function capacityUnder(s: LoadoutTank, tier: number, catalog: CatalogDoc | undefined): number {
  if (tier === s.tier) return s.capacity;
  // Exact, not rounded: there and back again is where it started, and
  // the room taken is the same to well within the server's slack.
  return tankFootprint(s, catalog) / (1 + penalty(tier, catalog));
}

/**
 * Tank `at` given to another resource: the litres it was allotted, what
 * it starts with and its insulation tier are all kept, whatever the new
 * resource is (TANK-38: the old editor's `changeSliceResource`).
 */
export function withResource(tanks: LoadoutTank[], at: number, resource: string, _catalog?: CatalogDoc | undefined): LoadoutTank[] {
  return tanks.map((s, i) => (i === at ? { ...s, resource } : s));
}

export function without(tanks: LoadoutTank[], at: number): LoadoutTank[] {
  return tanks.filter((_, i) => i !== at);
}

/** A new tank of `resource` taking all that is free, under plain
 *  insulation. Null when nothing is free. */
export function withAdded(group: TankGroup, tanks: LoadoutTank[], resource: string, catalog: CatalogDoc | undefined): LoadoutTank[] | null {
  const capacity = tenth(freeVolume(group, tanks, catalog));
  return capacity > 0 ? [...tanks, { resource, capacity, tier: 0, amount: capacity }] : null;
}

/** Tank `at` grown into all that is free. Null when nothing is free. */
export function filled(group: TankGroup, tanks: LoadoutTank[], at: number, catalog: CatalogDoc | undefined): LoadoutTank[] | null {
  const more = tenth(freeVolume(group, tanks, catalog) / (1 + penalty(tanks[at].tier, catalog)));
  return more > 0 ? withCapacity(tanks, at, tenth(tanks[at].capacity + more)) : null;
}

/**
 * The right edge of tank `at` moved so that the tank's footprint is
 * `litres` of the tank volume. Only that tank changes: it grows into what is
 * free and gives back to it, and the tanks after it shift along. It
 * never goes below `least` litres of footprint nor past what is free.
 */
export function withFootprint(group: TankGroup, tanks: LoadoutTank[], at: number, litres: number, catalog: CatalogDoc | undefined, least = 1): LoadoutTank[] {
  const mine = tankFootprint(tanks[at], catalog);
  const room = Math.max(0, freeVolume(group, tanks, catalog));
  const target = Math.max(least, Math.min(mine + room, litres));
  return withCapacity(tanks, at, tenth(target / (1 + penalty(tanks[at].tier, catalog))));
}

// ---- Engines ---------------------------------------------------------------------

/**
 * The craft's liquid engines as the choices a tank can be loaded for:
 * engines of one definition that fire in the same stage are one choice.
 * First to fire first (the server's own order of preference), then craft
 * order; engines in no stage last. Solid motors are not choices.
 */
export function engineGroups(doc: CraftDoc): EngineGroup[] {
  const place = new Map(doc.stages.map((s, i) => [s.id, i + 1]));
  const groups = new Map<string, EngineGroup>();
  for (const p of doc.parts) {
    if (!p.engine || p.solidMotor || p.propellants.length === 0) continue;
    const stage = place.get(p.stage) ?? 0;
    const key = `${p.name}@${stage}`;
    const g = groups.get(key);
    if (g) g.parts.push(p.id);
    else groups.set(key, { key, engine: p.id, parts: [p.id], title: p.title, stage, propellants: p.propellants });
  }
  // Stable: craft order within a stage.
  const order = (g: EngineGroup): number => g.stage || Number.MAX_SAFE_INTEGER;
  return [...groups.values()].sort((a, b) => order(a) - order(b));
}

/** The loadout that fills a tank for an engine: its propellants in their
 *  proportions, under plain insulation. What the server would make. */
export function engineLoadout(volume: number, propellants: EngineGroup['propellants']): LoadoutTank[] {
  return propellants.map((x) => ({ resource: x.resource, capacity: volume * x.fraction, tier: 0, amount: volume * x.fraction }));
}

/** An engine a tank can be balanced for, as a row of its editor. */
export interface TankEngine {
  group: EngineGroup;
  /** The part to name in the command: one of the group that draws from
   *  this tank. */
  engine: number;
  /** The one automatic loading would take: the server's first choice. */
  automatic: boolean;
  /** The tank was last balanced for an engine of this row, and has not
   *  been changed by hand since. */
  balanced: boolean;
}

/**
 * The engines that draw from a tank, in the server's order of preference
 * (`tank.engines`): one row per definition and stage. Engines that do not
 * draw from it are not offered: the server would refuse them.
 */
export function tankEngines(tank: Pick<TankGroup, 'engines' | 'loadedFor'>, groups: EngineGroup[]): TankEngine[] {
  const out: TankEngine[] = [];
  for (const id of tank.engines) {
    const group = groups.find((g) => g.parts.includes(id));
    if (!group || out.some((x) => x.group === group)) continue;
    out.push({ group, engine: id, automatic: out.length === 0, balanced: tank.loadedFor !== 0 && group.parts.includes(tank.loadedFor) });
  }
  return out;
}

// ---- Insulation -------------------------------------------------------------------

export interface TierStage {
  /** 0: the cooler off (the insulation alone). */
  stage: number;
  /** Fraction of the tank's capacity lost a day (86 400 s). */
  boiloffPerDay: number;
  /** What the cooler draws and the heat it gives off, watts, for a tank
   *  of the capacity asked about. Zero at stage 0. */
  power: number;
  heat: number;
}

export interface TierPreview {
  tier: number;
  /** Litres the tank would hold under this tier, in the room it takes. */
  capacity: number;
  /** Litres of that room the insulation takes. */
  hardware: number;
  /** One per cooler stage the tank could be set to, off first. Empty
   *  when the catalogue says nothing of this resource under this tier. */
  stages: TierStage[];
}

/**
 * What a tank would be under a tier: what it would hold, and what it
 * would lose and its cooler draw at each stage. Every figure is the
 * catalogue's (per litre) times the capacity; nothing is estimated here.
 */
export function tierPreview(s: LoadoutTank, tier: number, catalog: CatalogDoc | undefined): TierPreview {
  const capacity = capacityUnder(s, tier, catalog);
  const stages = resourceOf(s.resource, catalog)?.insulation.find((i) => i.tier === tier)?.stages ?? [];
  return {
    tier,
    capacity,
    hardware: capacity * penalty(tier, catalog),
    stages: stages.map((x, stage) => ({ stage, boiloffPerDay: x.boiloffPerDay, power: x.powerPerLitre * capacity, heat: x.heatPerLitre * capacity })),
  };
}

// ---- For the vessel view --------------------------------------------------------

/** The document's tanks as the propulsion section's rows: one per
 *  resource per part, at its starting amount, nothing flowing. */
export function designTankRows(doc: CraftDoc): TankRow[] {
  const rows: TankRow[] = [];
  for (const p of doc.parts) {
    const byResource = new Map<string, TankRow>();
    for (const t of p.tanks) {
      let row = byResource.get(t.resource);
      if (!row) {
        const amount: Ramp = { ut: 0, value: 0, rate: 0, min: 0, max: 0 };
        row = { partId: String(p.id), title: p.title, resource: t.resource, amount, boiloff: 0 };
        byResource.set(t.resource, row);
        rows.push(row);
      }
      row.amount.value += t.amount;
      row.amount.max += t.capacity;
    }
  }
  return rows;
}
