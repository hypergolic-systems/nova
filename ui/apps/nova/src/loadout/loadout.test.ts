// The tank loadout's pure logic: the tanks drawn from a craft document,
// the arithmetic of a loadout, and each change a player can make.
// Invariants, checked over the mock fixtures and over generated loadouts.

import { create } from '@bufbuild/protobuf';
import { CatalogSchema, EditorCraftSchema } from '@nova/topic-client/proto';
import { describe, expect, it } from 'vitest';
import { CRAFT_FIXTURES, MOCK_CATALOG, buildCraftFixture } from '../../../../packages/topic-client/mock/craft';
import type { CraftDoc } from '../staging/model';
import { catalogFromWire, craftFromWire } from '../staging/wire';
import { designPropulsion } from '../vessel/adapters/editor-build';
import {
  addable, cannotHold, chosenInsulation, designTankRows, engineGroups, engineLoadout, mixtureMatches, tierLosses, filled, footprint, freeVolume, propellantMass, sliceFootprint, tankGroups, tankOf,
  withAdded, withBoundary, withCapacity, withTier, without,
} from './build';
import type { LoadoutModel, LoadoutSlice, TankGroup } from './model';

const fixture = (name: string): CraftDoc => craftFromWire(create(EditorCraftSchema, buildCraftFixture(name)!.payload()));
const catalog = catalogFromWire(create(CatalogSchema, MOCK_CATALOG));
const tanker = (): TankGroup[] => tankGroups(fixture('tanks'));
const named = (title: string, nth = 0): TankGroup => tanker().filter((t) => t.title.startsWith(title))[nth];

describe('tankGroups', () => {
  it('lists every part with a tank exactly once, and no part without one', () => {
    for (const name of CRAFT_FIXTURES) {
      const doc = fixture(name);
      const groups = tankGroups(doc);
      const listed = groups.flatMap((g) => g.parts).sort((a, b) => a - b);
      expect(listed, name).toEqual(doc.parts.filter((p) => p.tankVolume > 0).map((p) => p.id).sort((a, b) => a - b));
      expect(new Set(groups.map((g) => g.key)).size, name).toBe(groups.length);
      for (const g of groups) {
        for (const id of g.parts) {
          const p = doc.parts.find((x) => x.id === id)!;
          // Every member is loaded exactly as the row says: a change to
          // the row changes nothing that is not shown.
          expect(p.tanks, name).toEqual(g.slices);
          expect([p.tankVolume, p.title]).toEqual([g.volume, g.title]);
        }
      }
    }
  });

  it('shows a symmetry group loaded alike as one row, and members loaded differently apart', () => {
    const rows = tanker().map((t) => [t.title, t.parts.length, t.of, t.slices.map((s) => s.resource).join('+')]);
    expect(rows).toEqual([
      ['CT-2 Cryogenic Tank', 1, 1, 'Liquid Hydrogen+Liquid Oxygen'],
      ['FL-R25 RCS Fuel Tank', 1, 1, 'Hydrazine'],
      ['PB-X150 Xenon Container', 1, 1, 'Xenon'],
      ['FL-T400 Fuel Tank', 2, 2, 'RP-1+Liquid Oxygen'],
      ['CT-2 Cryogenic Tank', 1, 2, 'Liquid Hydrogen+Liquid Oxygen'],
      ['CT-2 Cryogenic Tank', 1, 2, 'Methane+Liquid Oxygen'],
      // Below a decoupler with no engine: not loaded yet.
      ['FL-T400 Fuel Tank', 1, 1, ''],
    ]);
    expect(tanker().filter((t) => t.uninitialised).map((t) => t.title)).toEqual(['FL-T400 Fuel Tank']);
    const pair = named('FL-T400');
    expect(tankOf(tanker(), pair.parts[1])?.key).toBe(pair.key);
    expect(tankOf(tanker(), 1)).toBeUndefined();
  });
});

describe('the arithmetic of a loadout', () => {
  it('counts insulation against the tank, by the catalogue\'s penalties', () => {
    const cryo = named('CT-2');
    // 1 800 L of hydrogen under BAC (5%) and 760 L of oxygen under MLI.
    expect(cryo.slices.map((s) => sliceFootprint(s, catalog))).toEqual([1890, 760]);
    expect(footprint(cryo.slices, catalog)).toBe(2650);
    expect(freeVolume(cryo, cryo.slices, catalog)).toBe(150);
    // Without the catalogue nothing is known of penalties: capacities alone.
    expect(footprint(cryo.slices, undefined)).toBe(2560);
  });

  it('weighs what the slices hold', () => {
    const cryo = named('CT-2');
    expect(propellantMass(cryo.slices, catalog)).toBeCloseTo(1800 * 0.07 + 760 * 1.2, 9);
    expect(propellantMass([], catalog)).toBe(0);
  });

  it('offers only what the tank may hold, can be stored by the litre, and is not there already', () => {
    const cryo = named('CT-2');
    expect(addable(cryo, cryo.slices, catalog).map((r) => r.name)).toEqual(['Methane', 'RP-1', 'Hydrazine', 'Xenon']);
    expect(addable(named('PB-X150'), [], catalog).map((r) => r.name)).toEqual(['Xenon']);
    expect(addable(named('PB-X150'), named('PB-X150').slices, catalog)).toEqual([]);
    expect(addable(cryo, cryo.slices, undefined)).toEqual([]);
  });
});

describe('the changes a player can make', () => {
  const cryo = named('CT-2');

  it('each returns the whole loadout, changed in one place and nowhere else', () => {
    expect(withCapacity(cryo.slices, 1, 500)).toEqual([cryo.slices[0], { ...cryo.slices[1], capacity: 500 }]);
    expect(withTier(cryo.slices, 0, 3)).toEqual([{ ...cryo.slices[0], tier: 3 }, cryo.slices[1]]);
    expect(without(cryo.slices, 0)).toEqual([cryo.slices[1]]);
    // The tank's own slices are never touched.
    expect(cryo.slices).toEqual(named('CT-2').slices);
  });

  it('adding and filling take what is free, and what they make always fits', () => {
    const added = withAdded(cryo, cryo.slices, 'RP-1', catalog)!;
    expect(added[2]).toEqual({ resource: 'RP-1', capacity: 150, tier: 0 });
    expect(freeVolume(cryo, added, catalog)).toBeCloseTo(0, 9);
    expect(withAdded(cryo, added, 'Xenon', catalog)).toBeNull();

    // Filling a slice under insulation leaves room for the insulation.
    const hydrogen = filled(cryo, cryo.slices, 0, catalog)!;
    expect(hydrogen[0].capacity).toBe(1942.8);
    expect(freeVolume(cryo, hydrogen, catalog)).toBeGreaterThanOrEqual(0);
    expect(freeVolume(cryo, hydrogen, catalog)).toBeLessThan(0.2);
    expect(filled(cryo, added, 0, catalog)).toBeNull();
  });

  it('a boundary moved anywhere leaves a loadout that fits, with every slice still there', () => {
    const loadouts: LoadoutSlice[][] = [
      cryo.slices,
      withAdded(cryo, cryo.slices, 'RP-1', catalog)!,
      [{ resource: 'Liquid Hydrogen', capacity: 900, tier: 3 }, { resource: 'Methane', capacity: 600, tier: 1 }, { resource: 'Liquid Oxygen', capacity: 700, tier: 0 }],
    ];
    for (const slices of loadouts) {
      const before = footprint(slices, catalog);
      for (let at = 0; at < slices.length; at++) {
        for (const litres of [-500, 0, 1, 137.3, 900, 1890, 2650, 2800, 9999]) {
          const out = withBoundary(cryo, slices, at, litres, catalog);
          const label = `${slices.length} slices, boundary ${at} to ${litres}`;
          expect(out.map((s) => [s.resource, s.tier]), label).toEqual(slices.map((s) => [s.resource, s.tier]));
          for (const s of out) expect(s.capacity, label).toBeGreaterThan(0);
          expect(footprint(out, catalog), label).toBeLessThanOrEqual(cryo.volume + 1e-6);
          // Only the slice and its neighbour change.
          out.forEach((s, i) => {
            if (i !== at && i !== at + 1) expect(s, label).toEqual(slices[i]);
          });
          // Between two slices nothing is gained (a rounding's worth may be lost).
          if (at < slices.length - 1) {
            expect(footprint(out, catalog), label).toBeLessThanOrEqual(before + 1e-6);
            expect(footprint(out, catalog), label).toBeGreaterThan(before - 0.3);
          }
        }
      }
    }
  });
});

describe('engines a tank can be loaded for', () => {
  it('lists the craft\'s liquid engines once per definition and stage, first to fire first, and no solid motor', () => {
    for (const name of CRAFT_FIXTURES) {
      const doc = fixture(name);
      const groups = engineGroups(doc);
      const listed = groups.flatMap((g) => g.parts).sort((a, b) => a - b);
      const liquid = doc.parts.filter((p) => p.engine && !p.solidMotor && p.propellants.length > 0).map((p) => p.id).sort((a, b) => a - b);
      expect(listed, name).toEqual(liquid);
      const order = groups.map((g) => g.stage || Infinity);
      expect([...order].sort((a, b) => a - b), `${name}: firing order`).toEqual(order);
      for (const g of groups) {
        expect(g.engine).toBe(g.parts[0]);
        expect(g.propellants.reduce((a, x) => a + x.fraction, 0), name).toBeCloseTo(1, 9);
      }
    }
    expect(engineGroups(fixture('engines')).map((g) => [g.title, g.parts.length, g.stage])).toEqual([
      ['LV-909 "Terrier" Liquid Fuel Engine', 1, 3],
      ['LV-T45 "Swivel" Liquid Fuel Engine', 1, 3],
    ]);
    expect(engineGroups(fixture('no-engine'))).toEqual([]);
  });

  it('an engine\'s loadout fills the tank in its proportions under plain insulation, and is recognised as its mixture', () => {
    const [terrier, swivel] = engineGroups(fixture('engines'));
    const made = engineLoadout(2000, swivel.propellants);
    expect(made).toEqual([{ resource: 'RP-1', capacity: 800, tier: 0 }, { resource: 'Liquid Oxygen', capacity: 1200, tier: 0 }]);
    expect(footprint(made, catalog)).toBe(2000);
    expect(mixtureMatches(made, swivel.propellants)).toBe(true);
    expect(mixtureMatches(made, terrier.propellants)).toBe(false);
    // The same mixture, half as much, insulated: still that engine's.
    expect(mixtureMatches(made.map((s) => ({ ...s, capacity: s.capacity / 2, tier: 3 })), swivel.propellants)).toBe(true);
    expect(mixtureMatches([made[0]], swivel.propellants)).toBe(false);
    expect(mixtureMatches([], swivel.propellants)).toBe(false);
  });

  it('knows from the definition alone when a tank cannot hold what an engine burns', () => {
    const [terrier] = engineGroups(fixture('engines'));
    expect(cannotHold({ holds: [] }, terrier.propellants)).toEqual([]);
    expect(cannotHold({ holds: ['Hydrazine'] }, terrier.propellants)).toEqual(['Methane', 'Liquid Oxygen']);
    expect(cannotHold({ holds: ['Liquid Oxygen', 'Methane'] }, terrier.propellants)).toEqual([]);
  });

  it('names the insulation a loading for an engine would drop', () => {
    expect(chosenInsulation(named('CT-2').slices).map((s) => [s.resource, s.tier])).toEqual([['Liquid Hydrogen', 2]]);
    expect(chosenInsulation(named('FL-T400').slices)).toEqual([]);
  });
});

describe('what insulation saves', () => {
  it('is the resource\'s uncooled loss times the share each tier leaves, and nothing else', () => {
    const hydrogen = tierLosses('Liquid Hydrogen', catalog);
    const perHour = 5.0e-6 * 3600;
    expect(hydrogen.map((l) => l.tier)).toEqual([0, 1, 2, 3]);
    for (const l of hydrogen) {
      const t = catalog.tiers.find((x) => x.tier === l.tier)!;
      expect(l.off).toBeCloseTo(perHour * t.boiloffFraction[0], 12);
      expect(l.cooled).toBeCloseTo(perHour * t.boiloffFraction[t.boiloffFraction.length - 1], 12);
      expect(l.cooler).toBe(t.coolingMaxStage > 0);
      expect(l.cooled).toBeLessThanOrEqual(l.off);
    }
    // Heavier insulation alone leaves a tenth of what plain insulation loses.
    expect(hydrogen[1].off).toBeCloseTo(hydrogen[0].off * 0.1, 12);
  });

  it('has nothing to say of a resource that does not boil off, or without the catalogue', () => {
    expect(tierLosses('RP-1', catalog)).toEqual([]);
    expect(tierLosses('Liquid Hydrogen', undefined)).toEqual([]);
    expect(tierLosses('Unobtainium', catalog)).toEqual([]);
  });
});

describe('the editor\'s propulsion section from the document', () => {
  const model = { status: 'ready' } as LoadoutModel;

  it('has one row per resource summed over the craft, every tank full', () => {
    const doc = fixture('tanks');
    const rows = designTankRows(doc);
    for (const r of rows) expect([r.amount.value, r.amount.rate]).toEqual([r.amount.max, 0]);
    const total = doc.parts.reduce((a, p) => a + p.tanks.reduce((b, t) => b + t.capacity, 0), 0);
    expect(rows.reduce((a, r) => a + r.amount.max, 0)).toBe(total);

    const prp = designPropulsion(doc, model, null);
    expect(prp.subsystem!.stores.map((s) => [s.name, s.count, s.amount.max])).toEqual([
      ['Hydrazine', 1, 250], ['Liquid Hydrogen', 2, 3600], ['Liquid Oxygen', 5, 5170], ['Methane', 1, 1000], ['RP-1', 2, 1600], ['Xenon', 1, 400],
    ]);
    expect(prp.subsystem!.tile(0, prp.subsystem!)).toBe('100%');
    expect(prp.subsystem!.headline(0, prp.subsystem!)).toBe('12.0 kL in 7 tanks');
    expect(prp.extras.instruments).toEqual([{ kind: 'tank-loadout', id: 'prp/loadout', model, focusPart: null }]);
  });

  it('is absent for a craft with neither tanks nor engines, and keeps the other source\'s rows with no document', () => {
    expect(designPropulsion(fixture('probe'), model, null).subsystem).toBeUndefined();
    const other = designPropulsion(fixture('tanks'), model, null).subsystem!;
    const offline = designPropulsion(undefined, model, 7, { subsystem: other, extras: {} });
    expect(offline.subsystem).toBe(other);
    expect(offline.extras.instruments?.map((i) => i.kind)).toEqual(['tank-loadout']);
    expect(designPropulsion(undefined, model, null).subsystem).toBeUndefined();
  });
});
