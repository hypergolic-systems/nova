// The tank loadout's pure logic: the tanks drawn from a craft document,
// the arithmetic of a loadout, and each change a player can make.
// Invariants, checked over the mock fixtures and over generated loadouts.

import { create } from '@bufbuild/protobuf';
import { CatalogSchema, EditorCraftSchema } from '@nova/topic-client/proto';
import { describe, expect, it } from 'vitest';
import { CRAFT_FIXTURES, MOCK_CATALOG, buildCraftFixture } from '../../../../packages/topic-client/mock/craft';
import type { CraftDoc } from '../staging/model';
import { catalogFromWire, craftFromWire } from '../staging/wire';
import { EDITOR_UNSERVED, craftMass, designEngines, designPropulsion } from '../vessel/adapters/editor-build';
import { feedStages } from '../staging/build';
import {
  addable, capacityUnder, designTankRows, engineGroups, filled, footprint, freeVolume, propellantMass, sliceFootprint, tankEngines, tankGroups, tankOf, tierPreview,
  withAdded, withAmount, withCapacity, withFootprint, withResource, withTier, without,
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
    // A tank whose contents its definition fixes is offered nothing else.
    expect(addable(named('PB-X150'), [], catalog)).toEqual([]);
    expect(addable({ ...cryo, holds: ['Xenon', 'Methane'] }, cryo.slices, catalog).map((r) => r.name)).toEqual(['Methane', 'Xenon']);
    expect(addable(cryo, cryo.slices, undefined)).toEqual([]);
  });
});

describe('the changes a player can make', () => {
  const cryo = named('CT-2');

  it('each returns the whole loadout, changed in one place and nowhere else', () => {
    // TANK-41: a slice resized stays as full as it was (here: full).
    expect(withCapacity(cryo.slices, 1, 500)).toEqual([cryo.slices[0], { ...cryo.slices[1], capacity: 500, amount: 500 }]);
    const half = withAmount(cryo.slices, 1, cryo.slices[1].capacity / 2);
    expect(half).toEqual([cryo.slices[0], { ...cryo.slices[1], amount: cryo.slices[1].capacity / 2 }]);
    expect(withCapacity(half, 1, 500)[1]).toMatchObject({ capacity: 500, amount: 250 });
    expect(withTier(half, 1, 3, catalog)[1].amount / withTier(half, 1, 3, catalog)[1].capacity).toBeCloseTo(0.5, 12);
    // An amount is held to what the slice can hold.
    expect(withAmount(cryo.slices, 1, 1e9)[1].amount).toBe(cryo.slices[1].capacity);
    expect(withAmount(cryo.slices, 1, -5)[1].amount).toBe(0);
    expect(propellantMass(half, catalog)).toBeCloseTo(propellantMass(cryo.slices, catalog) - (cryo.slices[1].capacity / 2) * 1.2, 9);
    expect(without(cryo.slices, 0)).toEqual([cryo.slices[1]]);
    // The tank's own slices are never touched.
    expect(cryo.slices).toEqual(named('CT-2').slices);
  });

  it('adding and filling take what is free, and what they make always fits', () => {
    const added = withAdded(cryo, cryo.slices, 'RP-1', catalog)!;
    expect(added[2]).toEqual({ resource: 'RP-1', capacity: 150, tier: 0, amount: 150 });
    expect(freeVolume(cryo, added, catalog)).toBeCloseTo(0, 9);
    expect(withAdded(cryo, added, 'Xenon', catalog)).toBeNull();

    // Filling a slice under insulation leaves room for the insulation.
    const hydrogen = filled(cryo, cryo.slices, 0, catalog)!;
    expect(hydrogen[0].capacity).toBe(1942.8);
    expect(freeVolume(cryo, hydrogen, catalog)).toBeGreaterThanOrEqual(0);
    expect(freeVolume(cryo, hydrogen, catalog)).toBeLessThan(0.2);
    expect(filled(cryo, added, 0, catalog)).toBeNull();
  });

  it('a change of tier keeps the room the slice takes, so it always fits and no other slice moves', () => {
    for (const slices of [cryo.slices, withAdded(cryo, cryo.slices, 'RP-1', catalog)!]) {
      const before = footprint(slices, catalog);
      for (let at = 0; at < slices.length; at++) {
        for (const tier of [0, 1, 2, 3]) {
          const out = withTier(slices, at, tier, catalog);
          expect(out[at].tier).toBe(tier);
          expect(out.filter((_, i) => i !== at)).toEqual(slices.filter((_, i) => i !== at));
          // The same room, to the tenth of a litre capacities are kept to.
          expect(footprint(out, catalog)).toBeCloseTo(before, 9);
          expect(out[at].capacity).toBe(capacityUnder(slices[at], tier, catalog));
        }
      }
    }
    // 1 800 L under BAC takes 1 890 L: that room holds 1 890 L under MLI and 1 718.1 L under ZBO.
    expect([0, 1, 2, 3].map((t) => Math.round(capacityUnder(cryo.slices[0], t, catalog) * 10) / 10)).toEqual([1890, 1800, 1800, 1718.2]);
    // There and back again is where it started.
    for (const via of [0, 1, 3]) expect(withTier(withTier(cryo.slices, 0, via, catalog), 0, 2, catalog)[0].capacity).toBeCloseTo(1800, 9);
  });

  it('TANK-38: another resource takes a slice\'s litres, what it starts with and its insulation tier, whatever it is', () => {
    expect(withResource(cryo.slices, 0, 'Methane', catalog)).toEqual([{ resource: 'Methane', capacity: 1800, tier: 2, amount: 1800 }, cryo.slices[1]]);
    expect(withResource(cryo.slices, 0, 'RP-1', catalog)).toEqual([{ resource: 'RP-1', capacity: 1800, tier: 2, amount: 1800 }, cryo.slices[1]]);
  });

  it('the edge of a slice moved anywhere changes that slice alone, against what is free, and always fits', () => {
    const loadouts: LoadoutSlice[][] = [
      cryo.slices,
      withAdded(cryo, cryo.slices, 'RP-1', catalog)!,
      [{ resource: 'Liquid Hydrogen', capacity: 900, tier: 3, amount: 900 }, { resource: 'Methane', capacity: 600, tier: 1, amount: 600 }, { resource: 'Liquid Oxygen', capacity: 700, tier: 0, amount: 700 }],
    ];
    for (const slices of loadouts) {
      const room = Math.max(0, freeVolume(cryo, slices, catalog));
      for (let at = 0; at < slices.length; at++) {
        const mine = sliceFootprint(slices[at], catalog);
        for (const litres of [-500, 0, 1, 137.3, 900, 1890, 2650, 2800, 9999]) {
          const out = withFootprint(cryo, slices, at, litres, catalog);
          const label = `${slices.length} slices, edge ${at} to ${litres}`;
          expect(out.filter((_, i) => i !== at), label).toEqual(slices.filter((_, i) => i !== at));
          expect([out[at].resource, out[at].tier], label).toEqual([slices[at].resource, slices[at].tier]);
          expect(out[at].capacity, label).toBeGreaterThan(0);
          expect(footprint(out, catalog), label).toBeLessThanOrEqual(cryo.volume + 1e-6);
          // It takes at most what was free, and gives back at most itself.
          expect(sliceFootprint(out[at], catalog), label).toBeLessThanOrEqual(mine + room + 1e-6);
        }
      }
    }
  });
});

describe('engines a tank can be balanced for', () => {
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
    expect(engineGroups(fixture('no-engine'))).toEqual([]);
  });

  it('offers a tank exactly the engines that draw from it, in the server\'s order, the first as automatic\'s choice', () => {
    for (const name of CRAFT_FIXTURES) {
      const doc = fixture(name);
      const groups = engineGroups(doc);
      for (const tank of tankGroups(doc)) {
        const rows = tankEngines(tank, groups);
        // Every engine that draws from it is in one row, and no row holds one that does not head a group of drawing engines.
        for (const id of tank.engines) expect(rows.some((r) => r.group.parts.includes(id)), `${name} ${tank.title}`).toBe(true);
        for (const r of rows) expect(tank.engines).toContain(r.engine);
        expect(rows.filter((r) => r.automatic).length).toBe(rows.length > 0 ? 1 : 0);
        if (rows.length > 0) expect(rows[0].engine).toBe(tank.engines[0]);
        expect(rows.filter((r) => r.balanced).length).toBe(tank.loadedFor !== 0 && tank.engines.includes(tank.loadedFor) ? 1 : 0);
      }
    }
    const doc = fixture('engines');
    const groups = engineGroups(doc);
    const [fuel, , , unloaded] = tankGroups(doc);
    expect(tankEngines(fuel, groups).map((r) => [r.group.title, r.automatic, r.balanced])).toEqual([
      ['LV-909 "Terrier" Liquid Fuel Engine', true, true],
      ['LV-T45 "Swivel" Liquid Fuel Engine', false, false],
    ]);
    // Below a decoupler with no engine of its own: nothing draws from it.
    expect(unloaded.uninitialised).toBe(true);
    expect(tankEngines(unloaded, groups)).toEqual([]);
  });

  it('knows a tank whose contents are fixed from the document, and offers it nothing', () => {
    const tanks = tanker();
    expect(tanks.filter((t) => t.fixed).map((t) => t.title)).toEqual(['FL-R25 RCS Fuel Tank', 'PB-X150 Xenon Container']);
    for (const t of tanks.filter((x) => x.fixed)) expect(addable(t, [], catalog)).toEqual([]);
  });
});

describe('what insulation does, before it is chosen', () => {
  const hydrogen = named('CT-2').slices[0];

  it('is the catalogue\'s figures for the resource and tier, per litre, times what the slice would hold', () => {
    const r = catalog.resources.find((x) => x.name === 'Liquid Hydrogen')!;
    for (const t of catalog.tiers) {
      const view = tierPreview(hydrogen, t.tier, catalog);
      const table = r.insulation.find((x) => x.tier === t.tier)!;
      expect(view.capacity).toBe(capacityUnder(hydrogen, t.tier, catalog));
      expect(view.hardware).toBeCloseTo(view.capacity * t.volumePenalty, 9);
      expect(view.stages).toHaveLength(table.stages.length);
      view.stages.forEach((st, i) => {
        expect(st.stage).toBe(i);
        expect(st.boiloffPerDay).toBe(table.stages[i].boiloffPerDay);
        expect(st.power).toBeCloseTo(table.stages[i].powerPerLitre * view.capacity, 9);
        expect(st.heat).toBeCloseTo(table.stages[i].heatPerLitre * view.capacity, 9);
      });
      // The cooler off draws nothing; each stage loses no more than the one before.
      expect([view.stages[0].power, view.stages[0].heat]).toEqual([0, 0]);
      for (let i = 1; i < view.stages.length; i++) expect(view.stages[i].boiloffPerDay).toBeLessThanOrEqual(view.stages[i - 1].boiloffPerDay);
    }
    // The old design's table: heavy insulation a tenth of plain; a cooler a tenth of that again; zero boil-off, none.
    const off = (tier: number) => tierPreview(hydrogen, tier, catalog).stages[0].boiloffPerDay;
    expect(off(1) / off(0)).toBeCloseTo(0.1, 9);
    expect(tierPreview(hydrogen, 2, catalog).stages[1].boiloffPerDay / off(0)).toBeCloseTo(0.01, 9);
    expect(tierPreview(hydrogen, 3, catalog).stages.at(-1)!.boiloffPerDay).toBe(0);
  });

  it('has no stages to show for a resource the catalogue says nothing of, or without the catalogue', () => {
    expect(tierPreview({ resource: 'RP-1', capacity: 100, tier: 0, amount: 100 }, 2, catalog).stages).toEqual([]);
    expect(tierPreview(hydrogen, 2, undefined)).toMatchObject({ capacity: 1800, hardware: 0, stages: [] });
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

  it('is absent for a craft with neither tanks nor engines, and with no document: no other source fills it in', () => {
    expect(designPropulsion(fixture('probe'), model, null).subsystem).toBeUndefined();
    expect(designPropulsion(undefined, model, 7).subsystem).toBeUndefined();
  });
});

describe('the editor\'s view from the document alone', () => {
  it('ENG-6, ENG-14: lists the engines at rated thrust with their specific impulse, a solid motor said to be one, one group per definition', () => {
    const doc = fixture('three-stage');
    const { units, parts } = designEngines(doc);
    expect(units.map((u) => [u.name, u.count, u.value, u.note])).toEqual([
      ['LV-909 "Terrier" Liquid Fuel Engine', 1, 60_000, '360 s'],
      ['LV-T45 "Swivel" Liquid Fuel Engine', 1, 215_000, '315 s'],
      ['RT-10 "Hammer" Solid Fuel Booster', 4, 4 * 227_000, 'solid motor, 235 s'],
    ]);
    // Pointing at a group lights its parts.
    expect(parts[units[2].id]).toHaveLength(4);
    const prp = designPropulsion(doc, { status: 'ready' } as LoadoutModel, null).subsystem!;
    expect(prp.flows).toEqual([{ label: 'Rated thrust', unit: 'N', units }]);
  });

  it('TANK-10, TANK-41: gives the craft\'s mass dry and at launch, from the starting amounts', () => {
    const doc = fixture('amounts');
    const catalog = catalogFromWire(create(CatalogSchema, MOCK_CATALOG));
    const { dry, loaded } = craftMass(doc, catalog);
    expect(dry).toBe(doc.parts.reduce((a, p) => a + p.dryMass, 0));
    const density = (r: string) => catalog.resources.find((x) => x.name === r)!.density;
    const fuel = doc.parts.flatMap((p) => p.tanks).reduce((a, t) => a + t.amount * density(t.resource), 0);
    expect(loaded).toBeCloseTo(dry + fuel, 9);
    expect(fuel).toBeLessThan(doc.parts.flatMap((p) => p.tanks).reduce((a, t) => a + t.capacity * density(t.resource), 0));
    expect(craftMass(doc, undefined).loaded).toBeUndefined();
    // Power comes from the server's budget (POW-28); comms is not served yet.
    expect(EDITOR_UNSERVED).toEqual(['com']);
  });

  it('STAGE-16, STAGE-23: names the stages for propellant by what drops them, in drain order, with their engines', () => {
    expect(feedStages(fixture('boosters')).map((f) => [f.number, f.droppedAt, f.engines.map((e) => `${e.title} ×${e.count}`), f.tanks])).toEqual([
      [2, 2, ['LV-T30 "Reliant" Liquid Fuel Engine ×4'], 4],
      [1, 3, ['RE-M3 "Mainsail" Liquid Fuel Engine ×1'], 1],
      [-1, 0, ['LV-909 "Terrier" Liquid Fuel Engine ×1'], 1],
    ]);
  });
});

