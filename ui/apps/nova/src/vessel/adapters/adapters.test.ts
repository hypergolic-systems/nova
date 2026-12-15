// One craft, described to each adapter in that adapter's own terms. Where
// two sources describe the same thing, the vessel view must be handed the
// same thing: the same rows, the same numbers, the same tiles. That is
// what makes it one view and not three that happen to look alike.
//
// Also the invariants each adapter owes the view on its own: a button
// always has something to send, a group is the sum of its members, and a
// craft in the editor has no rates and no switches.

import { describe, expect, it } from 'vitest';
import type { PartPower, PartTanks } from '@nova/topic-client/proto';
import { PowerDeviceKind } from '@nova/topic-client/proto';
import { buildFixture } from '../../design/fixtures';
import { effectiveRate, sampleRamp, sortNotices, type Store, type Subsystem, type Unit, type VesselSummary } from '../../design/model';
import { keyStores, tilesFor } from '../../design/summary';
import type { NovaPart } from '../../telemetry/nova-topics';
import { GLANCE_STORES, plainModel } from '../view-model';
import { buildLegacy, type PartEntry } from './legacy-build';
import { buildServer } from './server-build';

// --- the craft --------------------------------------------------------------

const UT = 5_000;
const CRAFT = {
  pod: { part: 10, title: 'Mk1 Command Pod', draw: 22 },
  batteries: [
    { part: 11, title: 'Z-200 Battery', capacity: 720_000, charge: 460_800, rate: 94 },
    { part: 12, title: 'Z-200 Battery', capacity: 720_000, charge: 417_600, rate: 94 },
  ],
  solar: { part: 13, title: 'OX-4L Solar Array', power: 142, rated: 160 },
  rtg: { part: 14, title: 'PB-NUK Generator', power: 68, rated: 75 },
  tanks: [
    {
      part: 20,
      title: 'CT-2 Cryogenic Tank',
      slices: [
        { resource: 'Liquid Hydrogen', capacity: 2000, amount: 1310, rate: -0.5, tier: 2, stage: 1, maxStage: 1 },
        { resource: 'Liquid Oxygen', capacity: 1000, amount: 640, rate: -0.25, tier: 0, stage: 0, maxStage: 0 },
      ],
    },
    {
      part: 21,
      title: 'FL-T400 Tank',
      slices: [{ resource: 'Liquid Oxygen', capacity: 400, amount: 100, rate: -0.25, tier: 0, stage: 0, maxStage: 0 }],
    },
  ],
};

const EMPTY: Omit<NovaPart, 'id'> = {
  resources: [], solar: [], battery: [], wheel: [], light: [], tank: [], command: [], probe: [], fuelCell: [],
  rtg: [], radiator: [], antenna: [], decoupler: [], engine: [], nuclear: [], ion: [], goo: [], landingLeg: [],
};
function part(id: number, title: string, state: Partial<NovaPart>): PartEntry<NovaPart> {
  const sid = String(id);
  return { struct: { id: sid, name: sid, title, parentId: null }, state: { id: sid, ...EMPTY, ...state } };
}

/** As the KSP mod publishes it: one decoded NovaPart per part. */
function asMod(): PartEntry<NovaPart>[] {
  const c = CRAFT;
  return [
    part(c.pod.part, c.pod.title, { command: [{ idleRate: c.pod.draw, testLoadRate: 0, testLoadMaxRate: 1000, testLoadActive: false, idleRated: c.pod.draw }] }),
    ...c.batteries.map((b) => part(b.part, b.title, { battery: [{ soc: b.charge / b.capacity, capacity: b.capacity, rate: b.rate }] })),
    part(c.solar.part, c.solar.title, { solar: [{ rate: c.solar.power, maxRate: c.solar.rated, deployed: true, sunlit: true, retractable: true, ratedRate: c.solar.rated }] }),
    part(c.rtg.part, c.rtg.title, {
      rtg: [{ currentRate: c.rtg.power, currentPower: c.rtg.rated, referencePower: c.rtg.rated, declineWattsPerKerbinYear: 0.6, wasteHeatW: 1180, exportW: 0, rejectionW: 310, currentTempC: 388, maxOperatingTempC: 600, dTdtCps: 0.012 }],
    }),
    ...c.tanks.map((t) =>
      part(t.part, t.title, {
        resources: t.slices.map((s) => ({ resourceId: s.resource, amount: s.amount, capacity: s.capacity, rate: s.rate })),
        tank: [{
          volume: t.slices.reduce((a, s) => a + s.capacity, 0),
          slices: t.slices.map((s) => ({ resource: s.resource, capacity: s.capacity, contents: s.amount, tier: s.tier, stage: s.stage, maxStage: s.maxStage, boiloffFractionPerDay: 0, coolerEcW: s.stage > 0 ? 210 : 0, coolerHeatW: s.stage > 0 ? 260 : 0 })),
        }],
      }),
    ),
  ];
}

/** As nova-server serves it: tanks and power keyed by part, as ramps. */
function asServer(): { parts: { id: number; title: string }[]; tanks: Map<number, PartTanks>; power: Map<number, PartPower> } {
  const c = CRAFT;
  const tanks = new Map<number, PartTanks>();
  for (const t of c.tanks) {
    tanks.set(t.part, {
      part: t.part,
      slices: t.slices.map((s, i) => ({
        tank: 0, slice: i, resource: s.resource, capacity: s.capacity, tier: s.tier, coolingStage: s.stage, coolingMaxStage: s.maxStage, boiloffRate: 0,
        amount: { ut: UT, value: s.amount, rate: s.rate, min: 0, max: s.capacity },
      })),
    } as unknown as PartTanks);
  }
  const power = new Map<number, PartPower>();
  const device = (kind: PowerDeviceKind, watts: number, rated: number): unknown => ({ kind, power: watts, ratedPower: rated, availablePower: rated, on: true, startBelow: 0, stopAbove: 0 });
  power.set(c.pod.part, { part: c.pod.part, devices: [device(PowerDeviceKind.LOAD, -c.pod.draw, c.pod.draw)] } as unknown as PartPower);
  for (const b of c.batteries) {
    power.set(b.part, { part: b.part, devices: [], battery: { capacity: b.capacity, low: false, lowBelow: 0, okAbove: 0, charge: { ut: UT, value: b.charge, rate: b.rate, min: 0, max: b.capacity } } } as unknown as PartPower);
  }
  // The LH2 cooler draws power: on the server it is a load on the tank part.
  power.set(20, { part: 20, devices: [device(PowerDeviceKind.LOAD, -210, 210)] } as unknown as PartPower);
  power.set(c.solar.part, { part: c.solar.part, devices: [device(PowerDeviceKind.SOLAR_PANEL, c.solar.power, c.solar.rated)] } as unknown as PartPower);
  power.set(c.rtg.part, { part: c.rtg.part, devices: [device(PowerDeviceKind.GENERATOR, c.rtg.power, c.rtg.rated)] } as unknown as PartPower);
  const parts = [c.pod, ...c.batteries, c.solar, c.rtg, ...c.tanks].map((p) => ({ id: p.part, title: p.title }));
  return { parts, tanks, power };
}

const mod = buildLegacy({ vesselId: '1', parts: asMod() }, { mode: 'live', ut: UT });
const server = buildServer({ vesselId: '1', ...asServer() });
const editor = buildLegacy({ vesselId: 'editor', name: 'Kestrel', parts: asMod() }, { mode: 'design', ut: 0 });

// --- what "the same" means ---------------------------------------------------

const round = (v: number): number => Math.round(v * 1e6) / 1e6;
function storeShape(s: Store, ut: number): unknown {
  return {
    id: s.id, code: s.code, unit: s.unit, count: s.count,
    value: round(sampleRamp(s.amount, ut)), max: s.amount.max, rate: round(effectiveRate(s.amount, ut)),
    members: (s.children ?? []).map((c) => ({ id: c.id, name: c.name, value: round(sampleRamp(c.amount, ut)), max: c.amount.max })),
  };
}
const flowTotal = (sub: Subsystem, label: string): number => (sub.flows.find((f) => f.label === label)?.units ?? []).reduce((a, u) => a + u.value, 0);
const rows = (sub: Subsystem, label: string): unknown =>
  (sub.flows.find((f) => f.label === label)?.units ?? []).map((u) => ({ name: u.name, count: u.count, value: u.value, state: u.state })).sort((a, b) => a.name.localeCompare(b.name));
const vesselOf = (subsystems: VesselSummary['subsystems']): VesselSummary => ({ ...mod.vessel, subsystems });

function allUnits(v: VesselSummary): Unit[] {
  const out: Unit[] = [];
  const walk = (u: Unit): void => {
    out.push(u);
    u.children?.forEach(walk);
  };
  for (const sub of Object.values(v.subsystems)) for (const f of sub?.flows ?? []) f.units.forEach(walk);
  return out;
}
function allStores(v: VesselSummary): Store[] {
  return Object.values(v.subsystems).flatMap((sub) => (sub?.stores ?? []).flatMap((s) => [s, ...(s.children ?? [])]));
}

describe('the mod and the server describe the same craft the same way', () => {
  const a = mod.vessel.subsystems;
  const b = server.subsystems;

  it('batteries are one EC row with the same members and numbers', () => {
    for (const dt of [0, 60, 100_000]) {
      expect(storeShape(a.pwr!.stores[0], UT + dt)).toEqual(storeShape(b.pwr!.stores[0], UT + dt));
    }
  });

  it('tanks are one row per resource with the same members and numbers', () => {
    expect(a.prp!.stores.map((s) => s.id)).toEqual(['prp/Liquid Hydrogen', 'prp/Liquid Oxygen']);
    for (const dt of [0, 60, 100_000]) {
      expect(a.prp!.stores.map((s) => storeShape(s, UT + dt))).toEqual(b.prp!.stores.map((s) => storeShape(s, UT + dt)));
    }
  });

  it('supply is the same rows; demand is the same loads and total', () => {
    expect(rows(a.pwr!, 'Supply')).toEqual(rows(b.pwr!, 'Supply'));
    for (const label of ['Supply', 'Demand']) expect(flowTotal(a.pwr!, label)).toBe(flowTotal(b.pwr!, label));
    expect(a.pwr!.supplyCapacity).toBe(b.pwr!.supplyCapacity);
    // Demand is the same loads, but not the same rows: the mod says what
    // each consumer is (avionics, a cryocooler), the server's schema has
    // one kind for all of them, so there they are one group named for
    // their parts. Reported as a gap in the schema, not papered over.
    const leaves = (sub: Subsystem): number[] =>
      (sub.flows.find((f) => f.label === 'Demand')?.units ?? []).flatMap((u) => u.children ?? [u]).map((u) => u.value).sort((x, y) => x - y);
    expect(leaves(a.pwr!)).toEqual(leaves(b.pwr!));
    expect(leaves(a.pwr!)).toEqual([22, 210]);
  });

  it('the tiles, headlines and key stores a glance shows are the same', () => {
    // Only what both sources serve: the server has no thermal topic yet.
    const both = (s: VesselSummary['subsystems']): VesselSummary => vesselOf({ pwr: s.pwr, prp: s.prp });
    expect(tilesFor(both(a), [], UT)).toEqual(tilesFor(both(b), [], UT));
    for (const id of ['pwr', 'prp'] as const) {
      expect(a[id]!.headline(UT, a[id]!)).toBe(b[id]!.headline(UT, b[id]!));
    }
    const ids = (s: VesselSummary['subsystems']): string[] => keyStores(both(s), [], UT, GLANCE_STORES).stores.map((x) => x.id);
    expect(ids(a)).toEqual(ids(b));
  });

  it('a tank cooler is the same line and the same button under the same tank', () => {
    const id = 'prp/Liquid Hydrogen/20';
    const mine = mod.extras.prp!.storeActions![id];
    const theirs = server.extras.prp!.storeActions![id];
    expect(mine).toEqual(theirs);
    expect(mine.control?.label).toBe('Stop cooler');
    // And it sends the same change, each in its own protocol.
    expect(mod.ops.get(mine.control!.id)!()).toEqual([{ topic: 'part', partId: '20', op: 'setTankCooler', args: [[0, 0]] }]);
    expect(server.coolers.get(theirs.control!.id)).toEqual({ part: 20, tank: 0, slice: 0, stage: 0 });
  });

  it('the server says what it cannot describe; it does not leave it looking absent', () => {
    expect(Object.keys(b).sort()).toEqual(['prp', 'pwr']);
    expect(server.unserved).toEqual(['thm', 'lss', 'com', 'crw', 'sci']);
  });
});

describe('the editor is the same craft in design mode', () => {
  const live = mod.vessel;
  const design = editor.vessel;

  it('has the same stores with the same capacities', () => {
    const caps = (v: VesselSummary): unknown => allStores(v).filter((s) => !s.hazard).map((s) => [s.id, s.amount.max]);
    expect(caps({ ...design, subsystems: { pwr: design.subsystems.pwr, prp: design.subsystems.prp } })).toEqual(
      caps({ ...live, subsystems: { pwr: live.subsystems.pwr, prp: live.subsystems.prp } }),
    );
  });

  it('has no rates, so no row shows a rate or a time left', () => {
    for (const s of allStores(design)) expect(s.amount.rate).toBe(0);
  });

  it('launches with full batteries and tanks as loaded', () => {
    const ec = design.subsystems.pwr!.stores[0];
    expect(ec.amount.value).toBe(ec.amount.max);
    expect(sampleRamp(design.subsystems.prp!.stores[0].amount, 0)).toBe(1310);
  });

  it('shows rated figures where flight shows live ones', () => {
    expect(flowTotal(design.subsystems.pwr!, 'Supply')).toBe(CRAFT.solar.rated + CRAFT.rtg.rated);
    expect(flowTotal(live.subsystems.pwr!, 'Supply')).toBe(CRAFT.solar.power + CRAFT.rtg.power);
  });

  it('has no switches: a craft is configured, not operated', () => {
    expect(allUnits(design).filter((u) => u.control)).toEqual([]);
    expect(editor.ops.size).toBe(0);
    for (const a of Object.values(editor.extras.prp?.storeActions ?? {})) expect(a.control).toBeUndefined();
  });

  it('adds nothing of its own to a design: the loadout editor and staging are the server\'s', () => {
    expect(editor.extras.prp?.instruments ?? []).toEqual([]);
    expect(editor.extraSections).toEqual([]);
    expect(mod.extraSections).toEqual([]);
  });

  it('describes only what a design can know', () => {
    expect(design.subsystems.thm).toBeUndefined();
    expect(design.subsystems.crw).toBeUndefined();
    expect(design.subsystems.sci).toBeUndefined();
  });
});

describe('what every adapter owes the view', () => {
  it('every button the mod path draws has something to send', () => {
    const ids = [
      ...allUnits(mod.vessel).flatMap((u) => (u.control ? [u.control.id] : [])),
      ...Object.values(mod.extras).flatMap((x) => Object.values(x?.storeActions ?? {}).flatMap((a) => (a.control ? [a.control.id] : []))),
    ];
    expect(ids.length).toBeGreaterThan(0);
    for (const id of ids) {
      expect(mod.ops.has(id) || mod.files.has(id), id).toBe(true);
      if (mod.ops.has(id)) expect(mod.ops.get(id)!().length, id).toBeGreaterThan(0);
    }
  });

  it('a control id names the state it asks for, so it changes when the state does', () => {
    const before = allUnits(mod.vessel).find((u) => u.id === 'pwr/solar/13')!.control!;
    expect(before).toMatchObject({ id: 'pwr/solar/13/retract', label: 'Retract' });
    const parts = asMod();
    parts.find((p) => p.struct.id === '13')!.state!.solar[0].deployed = false;
    const after = buildLegacy({ vesselId: '1', parts }, { mode: 'live', ut: UT, pending: (id) => id === before.id });
    const control = allUnits(after.vessel).find((u) => u.id === 'pwr/solar/13')!.control!;
    expect(control).toMatchObject({ id: 'pwr/solar/13/extend', label: 'Extend', pending: false });
  });

  it('a group is the sum of its members, on every source', () => {
    for (const v of [mod.vessel, vesselOf(server.subsystems), editor.vessel]) {
      for (const u of allUnits(v)) {
        if (!u.children) continue;
        expect(u.count).toBe(u.children.length);
        expect(u.value).toBeCloseTo(u.children.reduce((a, c) => a + c.value, 0), 9);
      }
      for (const sub of Object.values(v.subsystems)) {
        for (const s of sub?.stores ?? []) {
          if (!s.children) continue;
          expect(s.count).toBe(s.children.length);
          for (const dt of [0, 30]) {
            const t = s.amount.ut + dt;
            expect(sampleRamp(s.amount, t)).toBeCloseTo(s.children.reduce((a, c) => a + sampleRamp(c.amount, t), 0), 6);
          }
        }
      }
    }
  });

  it('the server path is anchored at the newest frame, not at the clock', () => {
    for (const s of allStores(vesselOf(server.subsystems))) if (!s.children) expect(s.amount.ut).toBe(UT);
    // Built again a minute later it is the same: nothing depends on now.
    const again = buildServer({ vesselId: '1', ...asServer() });
    const shapes = (b: typeof server): unknown => allStores(vesselOf(b.subsystems)).map((s) => [s.id, s.amount]);
    expect(shapes(again)).toEqual(shapes(server));
  });

  it('a low battery the server reports becomes its notice, with its severity', () => {
    const s = asServer();
    (s.power.get(11)!.battery as { low: boolean }).low = true;
    const built = buildServer({ vesselId: '1', ...s });
    expect(built.notices).toMatchObject([{ kind: 'condition', severity: 'caution', subsystem: 'pwr', ref: 'pwr/ec' }]);
    expect(server.notices).toEqual([]);
  });

  it('a cooler\'s line says what it draws against what it needs, and coolers are their own kind of load', () => {
    const s = asServer();
    const cooled = [...s.tanks.values()].flatMap((t) => t.slices).find((x) => x.coolingStage > 0)!;
    const lineOf = (b: typeof server): string => Object.values(b.extras.prp?.storeActions ?? {}).map((a) => a.state).find((t) => /cooler (running|at stage)/.test(t))!;
    // The server says nothing of power: the state alone.
    expect(lineOf(server)).not.toMatch(/ W/);
    // Fully powered: what it draws.
    Object.assign(cooled, { coolerPower: 210, coolerRatedPower: 210, coolerHeat: 260 });
    expect(lineOf(buildServer({ vesselId: '1', ...s }))).toMatch(/cooler (running|at stage \d), 210 W$/);
    // Short of power: what it gets of what it needs.
    Object.assign(cooled, { coolerPower: 84 });
    expect(lineOf(buildServer({ vesselId: '1', ...s }))).toMatch(/, 84\.0 W of 210 W$/);

    // The cooler's device on the tank part, as the server now kinds it.
    (s.power.get(20)!.devices[0] as { kind: PowerDeviceKind }).kind = PowerDeviceKind.CRYOCOOLER;
    const built = buildServer({ vesselId: '1', ...s });
    const demand = built.subsystems.pwr!.flows.find((f) => f.label === 'Demand')!;
    // Named for its part, saying what it cools and how (POW-26), with the
    // cooler's stage control (TANK-53) and its loss and heat under it.
    const row = demand.units.find((u) => u.name === 'CT-2 Cryogenic Tank')!;
    expect(row).toMatchObject({ value: 210 });
    expect(row.note).toBe('cryocooler');
    expect(row.sub?.label).toMatch(/^LH2 BAC cooler (running|at stage \d)/);
    expect(row.control?.id).toMatch(/^cooler\/20:/);
    expect(row.sub?.text).toMatch(/^LH2 boil-off [\d.]+ %\/d, heat/);
    // A load, not a source: supply is what it was.
    expect(built.subsystems.pwr!.supplyCapacity).toBe(server.subsystems.pwr!.supplyCapacity);
  });

  it('boil-off is written per day of 86 400 s, in litres and in percent of capacity', () => {
    const s = asServer();
    const slice = [...s.tanks.values()].flatMap((t) => t.slices)[0];
    Object.assign(slice, { boiloffRate: slice.capacity * 0.003 / 86_400 });
    const note = allStores(vesselOf(buildServer({ vesselId: '1', ...s }).subsystems)).map((x) => x.note).find((n) => n?.startsWith('boil-off'))!;
    expect(note).toMatch(/^boil-off .* L\/d, 0\.\d{3} %\/d$/);
  });

  it('a fixture vessel passes through untouched: the model is the vessel', () => {
    const world = buildFixture('station').world;
    const vessel = world.vessels[world.activeId];
    const notices = sortNotices(world.notices.filter((n) => n.vesselId === vessel.id), world.ut0);
    const model = plainModel(vessel, notices, world.ut0);
    expect(model.vessel).toBe(vessel);
    expect(model).toMatchObject({ mode: 'live', forecasts: true, loaded: true, unserved: [], extraSections: [] });
    // Every subsystem a fixture has is one the view has a section for.
    expect(Object.keys(tilesFor(model.vessel, model.notices, model.ut)).sort()).toEqual(['com', 'crw', 'lss', 'prp', 'pwr', 'sci', 'thm']);
  });
});

describe('the editor shows the server\'s previews (POW-28, STAGE-29)', () => {
  it('the power section is the parts\' rated figures and the server\'s budget, and each stage carries its delta-v', async () => {
    const { designPower } = await import('./editor-build');
    const { craftFromWire } = await import('../../staging/wire');
    const { buildStaging } = await import('../../staging/build');
    const { create } = await import('@bufbuild/protobuf');
    const { EditorCraftSchema } = await import('@nova/topic-client/proto');
    const wire = create(EditorCraftSchema, {
      revision: 3n,
      name: 'Budget',
      root: 1,
      parts: [
        { id: 1, title: 'OKTO', ratedPower: [{ kind: PowerDeviceKind.LOAD, watts: -5 }], batteryCapacity: 360_000 },
        { id: 2, parent: 1, title: 'OX-STAT', ratedPower: [{ kind: PowerDeviceKind.SOLAR_PANEL, watts: 90 }] },
      ],
      stages: [{ id: 7, parts: [1], preview: { deltaV: 1234.4, twr: 1.52, burnTime: 60 } }],
      powerBudget: { generation: 90, consumption: 5, storage: 360_000 },
    });
    const doc = craftFromWire(wire);
    const pwr = designPower(doc).subsystem!;
    expect(pwr.flows[0].units.map((u) => u.value)).toEqual([90]);
    expect(pwr.flows[1].units.map((u) => u.value)).toEqual([5]);
    expect(pwr.stores[0].amount.max).toBe(360_000);
    expect(buildStaging(doc).stages[0].preview).toEqual({ deltaV: 1234.4, twr: 1.52, burnTime: 60 });
  });
});
