// CraftDoc -> the tanks of the loadout editor, and the arithmetic of a
// loadout: what it takes of the tank, what is free, what it weighs, and
// each change a player can make to it. Pure.

import type { Ramp } from '../design/model';
import type { CraftDoc, DocPart } from '../staging/model';
import type { TankRow } from '../vessel/build';
import type { CatalogDoc, CatalogResource, LoadoutSlice, TankGroup } from './model';

const sameLoadout = (a: LoadoutSlice[], b: LoadoutSlice[]): boolean =>
  a.length === b.length && a.every((s, i) => s.resource === b[i].resource && s.capacity === b[i].capacity && s.tier === b[i].tier);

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
      .filter((o): o is DocPart => !!o && !done.has(o.id) && o.id !== p.id && o.name === p.name && o.tankVolume === p.tankVolume && o.tanksUninitialised === p.tanksUninitialised && sameLoadout(o.tanks, p.tanks));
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
      slices: p.tanks.map((t) => ({ ...t })),
      uninitialised: p.tanksUninitialised,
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

/** What one slice takes of the tank: its capacity and its insulation. */
export function sliceFootprint(s: LoadoutSlice, catalog: CatalogDoc | undefined): number {
  return s.capacity * (1 + penalty(s.tier, catalog));
}

export function footprint(slices: LoadoutSlice[], catalog: CatalogDoc | undefined): number {
  return slices.reduce((a, s) => a + sliceFootprint(s, catalog), 0);
}

/** Litres of the tank no slice or insulation takes. Negative: over. */
export function freeVolume(tank: Pick<TankGroup, 'volume'>, slices: LoadoutSlice[], catalog: CatalogDoc | undefined): number {
  return tank.volume - footprint(slices, catalog);
}

export function resourceOf(name: string, catalog: CatalogDoc | undefined): CatalogResource | undefined {
  return catalog?.resources.find((r) => r.name === name);
}

/** Kilograms of what the slices hold, full. */
export function propellantMass(slices: LoadoutSlice[], catalog: CatalogDoc | undefined): number {
  return slices.reduce((a, s) => a + s.capacity * (resourceOf(s.resource, catalog)?.density ?? 0), 0);
}

/** Capacities are kept to a tenth of a litre, rounded down, so a slice
 *  made to fit a space does fit it. */
const tenth = (litres: number): number => Math.max(0, Math.floor(litres * 10 + 1e-6) / 10);

/**
 * The resources this tank could be given that it does not hold yet: what
 * the definition allows, of what the catalogue says a tank can hold (not
 * electric charge).
 */
export function addable(tank: TankGroup, slices: LoadoutSlice[], catalog: CatalogDoc | undefined): CatalogResource[] {
  if (!catalog) return [];
  const held = new Set(slices.map((s) => s.resource));
  return catalog.resources.filter((r) => r.fluid && !held.has(r.name) && (tank.holds.length === 0 || tank.holds.includes(r.name)));
}

// ---- The changes ---------------------------------------------------------------
// Each returns the whole loadout to send. None checks that it fits: the
// server decides, and says why not.

export function withCapacity(slices: LoadoutSlice[], at: number, capacity: number): LoadoutSlice[] {
  return slices.map((s, i) => (i === at ? { ...s, capacity } : s));
}

export function withTier(slices: LoadoutSlice[], at: number, tier: number): LoadoutSlice[] {
  return slices.map((s, i) => (i === at ? { ...s, tier } : s));
}

export function without(slices: LoadoutSlice[], at: number): LoadoutSlice[] {
  return slices.filter((_, i) => i !== at);
}

/** A new slice of `resource` taking all that is free, under plain
 *  insulation. Null when nothing is free. */
export function withAdded(tank: TankGroup, slices: LoadoutSlice[], resource: string, catalog: CatalogDoc | undefined): LoadoutSlice[] | null {
  const capacity = tenth(freeVolume(tank, slices, catalog));
  return capacity > 0 ? [...slices, { resource, capacity, tier: 0 }] : null;
}

/** Slice `at` grown into all that is free. Null when nothing is free. */
export function filled(tank: TankGroup, slices: LoadoutSlice[], at: number, catalog: CatalogDoc | undefined): LoadoutSlice[] | null {
  const more = tenth(freeVolume(tank, slices, catalog) / (1 + penalty(slices[at].tier, catalog)));
  return more > 0 ? withCapacity(slices, at, tenth(slices[at].capacity + more)) : null;
}

/**
 * The boundary after slice `at` moved so that the slice's footprint is
 * `litres` of the tank. The next slice gives or takes the difference; the
 * last slice trades with what is free. Neither slice goes below
 * `least` litres of footprint, and nothing goes past the tank.
 */
export function withBoundary(tank: TankGroup, slices: LoadoutSlice[], at: number, litres: number, catalog: CatalogDoc | undefined, least = 1): LoadoutSlice[] {
  const mine = sliceFootprint(slices[at], catalog);
  const next = slices[at + 1];
  const room = next ? sliceFootprint(next, catalog) - least : Math.max(0, freeVolume(tank, slices, catalog));
  const target = Math.max(least, Math.min(mine + room, litres));
  const out = withCapacity(slices, at, tenth(target / (1 + penalty(slices[at].tier, catalog))));
  if (!next) return out;
  const theirs = sliceFootprint(next, catalog) - (sliceFootprint(out[at], catalog) - mine);
  return withCapacity(out, at + 1, tenth(theirs / (1 + penalty(next.tier, catalog))));
}

// ---- For the vessel view --------------------------------------------------------

/** The document's tanks as the propulsion section's rows: one per
 *  resource per part, loaded full, nothing flowing. */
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
      row.amount.value += t.capacity;
      row.amount.max += t.capacity;
    }
  }
  return rows;
}
