// @vitest-environment happy-dom
// Tanks that start empty and are loaded for their engine, against the
// real nova-server (topic protocol 8): the engines a tank lists, Balance,
// insulation that is kept, and the insulation table from the server's
// catalogue.
//
// The craft is `workshop`: an upper stage of two tanks with no engine yet,
// over a decoupler and a first stage with its engine and two solid motors.
// The stand-in for KSP's editor attaches the upper stage's engines during
// the test (`add <part> <parent key>`). The test is the player: it only
// reads what the mounted editor shows and presses what it offers. A
// second, bare subscription is the check that what is shown is the
// server's document.
//
// Needs the two binaries (`just ui-test-server` builds them).

import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { until } from '../staging/test/driver';
import { serverAvailable, startEditor, type EditorSession } from '../staging/test/server';

describe.skipIf(!serverAvailable)('tank loadouts and engines against the real nova-server', () => {
  let s: EditorSession;
  const tanks = () => s.stack.tanks;
  /** What the server's document holds for the parts of a title, in craft order. */
  const loaded = (title: string): string[] =>
    s.doc().parts.filter((p) => p.title === title).map((p) => (p.tanksUninitialised ? 'uninitialised' : p.tanks.map((t) => `${t.resource} ${Math.round(t.capacity * 10) / 10} ${t.tier}`).join(', ')));
  const done = (tank: string, what: string, cond: () => boolean) => until(what, () => !tanks().busy(tank) && cond());

  // Rows are named by how they start. The upper stage's tank and the first
  // stage's are the same part; while the upper one is empty its row says so.
  const UPPER_EMPTY = 'FL-T800 Booster Tank no engine';
  const UPPER = 'FL-T800 Booster Tank';
  const SERVICE = 'SM-2 Service Tank';
  const SOLID = 'RT-10 Solid Booster';

  beforeAll(async () => {
    s = await startEditor('workshop');
  }, 30_000);
  afterAll(() => s?.stop());

  it('shows the tanks no engine draws from as empty, and passes on what the server says of them', () => {
    expect(tanks().rows()).toEqual([
      'FL-T800 Booster Tank no engine draws from it empty',
      'SM-2 Service Tank no engine draws from it empty',
      // The first stage's tank met its engine as the craft was built.
      'FL-T800 Booster Tank RP1 + LOX 100%',
      'RT-10 Solid Booster ×2 SP 100%',
    ]);
    expect(loaded('FL-T800 Booster Tank')).toEqual(['uninitialised', 'RP-1 1350 0, Liquid Oxygen 1650 0']);
    expect(loaded('SM-2 Service Tank')).toEqual(['uninitialised']);
    expect(tanks().all()).toContain('2 not loaded: they launch empty');
    // Not a reason the craft cannot launch.
    expect(s.stack.text('[data-test=launch]')).toBe('launchable');
  });

  it('draws the solid motors apart from the engine fed by tanks', () => {
    // First to fire at the bottom: the engine and the two solid motors.
    // The last stage is the upper stage's, which has nothing to fire yet.
    expect(s.stack.rows()).toEqual(['3: Empty', '2: TD-25 Decoupler', '1: LV-T45 Engine | RT-10 Solid Booster ×2']);
    const kinds = [...document.querySelectorAll('.stk__part svg')].map((g) => g.getAttribute('aria-label'));
    expect(kinds).toEqual(['Decoupler', 'Engine', 'Solid motor']);
  });

  it('says why an empty tank is empty, and lists no engine for it: the craft\'s one engine does not draw from it', async () => {
    tanks().open(UPPER_EMPTY);
    const text = tanks().text(UPPER_EMPTY);
    expect(text).toContain('Nothing in it yet');
    expect(text).toContain('No engine draws from this tank: none leaves the craft in the same stage.');
    expect(text).toContain('Left like this it launches empty.');
    // The first stage's engine is on the craft and is not offered here:
    // the tank's own list (tank_engines) is what is shown.
    expect(tanks().engines(UPPER_EMPTY)).toEqual([]);
    expect(s.doc().parts.filter((p) => p.title === 'FL-T800 Booster Tank').map((p) => p.tankEngines.length)).toEqual([0, 1]);
    expect(text).toContain('Automatic is on');
  });

  it('is balanced by the server the moment an engine is attached to its stage, and says for which', async () => {
    await s.editor('add vacEngine 2');
    await until('the tanks to be loaded', () => !tanks().all().includes('not loaded'));
    // Hydrogen and oxygen 60 : 21 by volume, filling each tank.
    expect(loaded('FL-T800 Booster Tank')).toEqual(['Liquid Hydrogen 2222.2 0, Liquid Oxygen 777.8 0', 'RP-1 1350 0, Liquid Oxygen 1650 0']);
    expect(loaded('SM-2 Service Tank')).toEqual(['Liquid Hydrogen 296.3 0, Liquid Oxygen 103.7 0']);
    expect(tanks().rows().slice(0, 2)).toEqual(['FL-T800 Booster Tank LH₂ + LOX 100%', 'SM-2 Service Tank LH₂ + LOX 100%']);
    expect(tanks().all()).toContain('every tank launches full');
    // The open editor followed. Only the engine that draws from it is listed.
    expect(tanks().slices(UPPER)).toEqual(['LH₂ 2222.2 MLI', 'LOX 777.8']);
    expect(tanks().engines(UPPER)).toEqual(['LV-H Vacuum Engine stage 3 LH₂ 74% + LOX 26% balanced for this']);
    expect(tanks().text(UPPER)).toContain('Automatic leaves it to the server: balanced for LV-H Vacuum Engine, the first of its engines to fire.');
  });

  it('shows what each insulation tier would do, from the server\'s catalogue: percent a day, and the cooler\'s power and heat for this slice', () => {
    const hydrogen = s.catalog().resources.find((r) => r.name === 'Liquid Hydrogen')!;
    const stage = (tier: number, n: number) => hydrogen.insulation.find((i) => i.tier === tier)!.stages[n];
    const day = (f: number) => `${(f * 100).toFixed(3)} %/d`;
    const watts = (w: number) => (w < 100 ? w.toFixed(1) : w.toFixed(0));
    // The tier it has: plain insulation, no cooler.
    expect(tanks().thermal(UPPER, 'LH₂')).toEqual(['Multi-layer insulation holds 2222.2 L', `no cooler | ${day(stage(0, 0).boiloffPerDay)}`]);

    // Pointed at, not chosen: heavy insulation loses a tenth, in the same room.
    tanks().point(UPPER, 'LH₂', 'Heavy MLI');
    expect(tanks().thermal(UPPER, 'LH₂')).toEqual(['Heavy multi-layer insulation holds 2116.4 L, hardware 105.8 L', `no cooler | ${day(stage(1, 0).boiloffPerDay)}`]);
    expect(stage(1, 0).boiloffPerDay / stage(0, 0).boiloffPerDay).toBeCloseTo(0.1, 9);

    // Zero boil-off: three stages, each with what its cooler draws for the 2 020.2 L the slice would hold.
    tanks().point(UPPER, 'LH₂', 'ZBO');
    const held = 2222.2222222222 / 1.1;
    expect(tanks().thermal(UPPER, 'LH₂')).toEqual([
      'Zero boil-off holds 2020.2 L, hardware 202 L',
      `cooler off | ${day(stage(3, 0).boiloffPerDay)}`,
      `stage 1 | ${day(stage(3, 1).boiloffPerDay)} | EC ${watts(stage(3, 1).powerPerLitre * held)} W | heat ${watts(stage(3, 1).heatPerLitre * held)} W`,
      `stage 2 | ${day(stage(3, 2).boiloffPerDay)} | EC ${watts(stage(3, 2).powerPerLitre * held)} W | heat ${watts(stage(3, 2).heatPerLitre * held)} W`,
    ]);
    expect(stage(3, 2).boiloffPerDay).toBe(0);
    expect(stage(3, 2).powerPerLitre).toBeGreaterThan(0);
    tanks().point(UPPER, 'LH₂', null);
    expect(tanks().slices(UPPER)[0]).toBe('LH₂ 2222.2 MLI');
  });

  it('is not balanced again when a second engine, burning something else, joins the stage; both are then listed, the server\'s choice first', async () => {
    const before = loaded('FL-T800 Booster Tank');
    await s.editor('add boosterEngine 3');
    await until('the new engine to be listed', () => tanks().engines(UPPER).length === 2);
    expect(loaded('FL-T800 Booster Tank')).toEqual(before);
    // The first stage's LV-T45 still does not draw from it and is not here.
    expect(tanks().engines(UPPER)).toEqual([
      'LV-T45 Engine stage 3 RP1 45% + LOX 55% Balance',
      'LV-H Vacuum Engine stage 3 LH₂ 74% + LOX 26% balanced for this',
    ]);
    expect(tanks().text(UPPER)).toContain('Automatic leaves it to the server: balanced for LV-T45 Engine, the first of these to fire.');
  });

  it('is handed back to the server with Automatic, which takes the engine it named, and balanced for the other on request', async () => {
    tanks().click(UPPER, 'Automatic');
    await done(UPPER, 'the kerosene', () => tanks().slices(UPPER)[0]?.startsWith('RP1'));
    expect(loaded('FL-T800 Booster Tank')[0]).toBe('RP-1 1350 0, Liquid Oxygen 1650 0');
    expect(tanks().engines(UPPER).map((e) => e.replace(/^.*% /, ''))).toEqual(['balanced for this', 'Balance']);

    tanks().balance(UPPER, 'LV-H Vacuum Engine');
    await done(UPPER, 'the hydrogen', () => tanks().slices(UPPER)[0]?.startsWith('LH₂'));
    expect(loaded('FL-T800 Booster Tank')[0]).toBe('Liquid Hydrogen 2222.2 0, Liquid Oxygen 777.8 0');
    expect(tanks().engines(UPPER).map((e) => e.replace(/^.*% /, ''))).toEqual(['Balance', 'balanced for this']);
  });

  it('keeps a chosen tier through Balance, with the capacities fitted to it', async () => {
    tanks().open(SERVICE);
    // Zero boil-off for the hydrogen, in the room it has.
    tanks().click(SERVICE, 'ZBO', 'LH₂');
    await done(SERVICE, 'the tier', () => tanks().slices(SERVICE)[0] === 'LH₂ 269.4 ZBO');
    // Changed by hand: balanced for no engine now, and nothing warns of losing the tier.
    expect(tanks().engines(SERVICE).every((e) => e.endsWith('Balance'))).toBe(true);
    expect(tanks().text(SERVICE)).not.toMatch(/dropped|discard/i);

    // Balanced for the kerosene engine and back for the hydrogen one: the
    // hydrogen that returns is new to the tank and plain; so first prove
    // the tier survives a balance that keeps the resource.
    tanks().type(SERVICE, 'LH₂', '200');
    await done(SERVICE, 'the capacity', () => tanks().slices(SERVICE)[0] === 'LH₂ 200 ZBO');
    expect(tanks().text(SERVICE)).toContain('76.3 L free of 400 L');
    tanks().balance(SERVICE, 'LV-H Vacuum Engine');
    await done(SERVICE, 'the balance', () => tanks().engines(SERVICE).some((e) => e.endsWith('balanced for this')));
    const [hydrogen, oxygen] = s.doc().parts.find((p) => p.title === 'SM-2 Service Tank')!.tanks;
    expect([hydrogen.resource, hydrogen.tier, oxygen.resource, oxygen.tier]).toEqual(['Liquid Hydrogen', 3, 'Liquid Oxygen', 0]);
    // The engine's proportions, and the tank full with the insulation counted.
    expect(hydrogen.capacity / oxygen.capacity).toBeCloseTo(60 / 21, 6);
    expect(hydrogen.capacity * 1.1 + oxygen.capacity).toBeCloseTo(400, 6);
    expect(tanks().slices(SERVICE)[0]).toMatch(/^LH₂ 275\.9 ZBO$/);
    expect(tanks().text(SERVICE)).toContain('0 L free of 400 L');
  });

  it('offers a solid motor\'s grain no engine, no other resource and nothing to add', () => {
    tanks().open(SOLID);
    expect(tanks().slices(SOLID)).toEqual(['SP 1565']);
    expect(tanks().engines(SOLID)).toEqual([]);
    const text = tanks().text(SOLID);
    expect(text).toContain('This part\'s contents are fixed');
    expect(text).not.toContain('Add');
    expect(text).not.toContain('Change');
    expect(text).not.toContain('Balance for');
    expect(loaded('RT-10 Solid Booster')).toEqual(Array(2).fill('Solid Propellant 1565 0'));
  });

  it('TANK-41, TANK-39: sets a starting amount, empties a tank by hand, and hands it back', async () => {
    const grain = () => s.doc().parts.filter((p) => p.title === 'RT-10 Solid Booster').map((p) => p.tanks.map((t) => t.amount));
    tanks().click(SOLID, 'Empty', 'SP');
    await done(SOLID, 'the empty grain', () => grain().every((g) => g[0] === 0));
    expect(tanks().text(SOLID)).toMatch(/Propellant 0 kg/);
    tanks().click(SOLID, 'Full', 'SP');
    await done(SOLID, 'the full grain', () => grain().every((g) => g[0] === 1565));
    // The last slice removed: nothing in it, by the player's choice, and
    // the server does not call it unloaded.
    tanks().click(SERVICE, 'Remove', 'LH₂');
    await done(SERVICE, 'one slice', () => tanks().slices(SERVICE).length === 1);
    tanks().click(SERVICE, 'Remove', 'LOX');
    await done(SERVICE, 'no slice', () => tanks().slices(SERVICE).length === 0);
    const service = () => s.doc().parts.find((p) => p.title === 'SM-2 Service Tank')!;
    expect([service().tanks.length, service().tanksUninitialised]).toEqual([0, false]);
    expect(tanks().text(SERVICE)).toContain('emptied by hand');
    tanks().click(SERVICE, 'Automatic');
    await done(SERVICE, 'the server\'s loading', () => tanks().slices(SERVICE).length === 2);
    expect(service().tanks.every((t) => t.amount === t.capacity)).toBe(true);
  });

  it('STAGE-20: marks a tank as feeding another stage', async () => {
    // The first stage's tank leaves with the decoupler; the upper stage is never dropped.
    const lower = () => s.doc().parts.filter((p) => p.title === 'FL-T800 Booster Tank')[1];
    // One stage (the upper engine's) fires after the decoupler that drops it.
    expect([lower().leavesWith, lower().tankFeeds]).toEqual([1, []]);
    const row = [...document.querySelectorAll<HTMLElement>('.tl__tank')].filter((t) => t.textContent!.includes('FL-T800 Booster Tank'))[1];
    if (!row.querySelector('.te')) row.querySelector<HTMLElement>('.tl__row')!.click();
    await until('the row to open', () => !!row.querySelector('.te__feed input'));
    row.querySelector<HTMLInputElement>('.te__feed input')!.click();
    await until('the mark', () => lower().tankFeeds.length === 1);
    expect(lower().tankFeeds).toEqual([-1]);
    // Its own stage's engine, and now the upper stage's too.
    expect(lower().tankEngines.length).toBeGreaterThan(1);
  });
});
