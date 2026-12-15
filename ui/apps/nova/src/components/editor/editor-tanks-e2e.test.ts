// @vitest-environment happy-dom
// The editor rack's Tanks section (the old TanksView and TankRowEditor)
// against the real nova-server: tanks that start empty and are loaded for
// their engine, the engines a tank lists, Balance, insulation that is kept,
// the insulation table from the server's catalogue, starting amounts, feed
// marks, and a change the document overtook, refused in the server's
// words.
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
import { until } from '../../staging/test/driver';
import { serverAvailable, startEditor, type EditorSession } from '../../staging/test/server';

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
    // A solid motor's glyph is filled: it carries its grain.
    const kinds = [...document.querySelectorAll('[data-test=stack] .staging-icon-btn')].map((b) =>
      b.classList.contains('staging-icon-btn--decoupler') ? 'Decoupler' : b.querySelector('.staging-icon__filled') ? 'Solid motor' : 'Engine');
    expect(kinds).toEqual(['Decoupler', 'Engine', 'Solid motor']);
  });

  it('says why an empty tank is empty, and lists no engine for it: the craft\'s one engine does not draw from it', async () => {
    tanks().open(UPPER_EMPTY);
    const text = tanks().text(UPPER_EMPTY);
    expect(text).toContain('NOT LOADED');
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
    expect(tanks().rows().slice(0, 2)).toEqual(['FL-T800 Booster Tank LH2 + LOX 100%', 'SM-2 Service Tank LH2 + LOX 100%']);
    expect(tanks().all()).toContain('every tank launches full');
    // The open editor followed. Only the engine that draws from it is listed.
    expect(tanks().loadout(UPPER)).toEqual(['LH2 2222.2 MLI', 'LOX 777.8']);
    expect(tanks().engines(UPPER)).toEqual(['LV-H Vacuum Engine stage 3 · LH2 74% + LOX 26% BALANCED']);
    expect(tanks().text(UPPER)).toContain('Automatic: balanced for LV-H Vacuum Engine, the first of its engines to fire.');
  });

  it('shows what each insulation tier would do, from the server\'s catalogue: percent a day, and the cooler\'s power and heat for this tank', () => {
    const hydrogen = s.catalog().resources.find((r) => r.name === 'Liquid Hydrogen')!;
    const stage = (tier: number, n: number) => hydrogen.insulation.find((i) => i.tier === tier)!.stages[n];
    const day = (f: number) => `${(f * 100).toFixed(3)} %/d`;
    const watts = (w: number) => (w < 100 ? w.toFixed(1) : w.toFixed(0));
    // The tier it has: plain insulation, no cooler.
    expect(tanks().thermal(UPPER, 'LH2')).toEqual(['Multi-layer insulation holds 2,222L hw 0.0L', `no cooler | ${day(stage(0, 0).boiloffPerDay)}`]);

    // Pointed at, not chosen: heavy insulation loses a tenth, in the same room.
    tanks().point(UPPER, 'LH2', 'Heavy MLI');
    expect(tanks().thermal(UPPER, 'LH2')).toEqual(['Heavy multi-layer insulation holds 2,116L hw 106L', `no cooler | ${day(stage(1, 0).boiloffPerDay)}`]);
    expect(stage(1, 0).boiloffPerDay / stage(0, 0).boiloffPerDay).toBeCloseTo(0.1, 9);

    // Zero boil-off: three stages, each with what its cooler draws for the 2 020.2 L the tank would hold.
    tanks().point(UPPER, 'LH2', 'ZBO');
    const held = 2222.2222222222 / 1.1;
    expect(tanks().thermal(UPPER, 'LH2')).toEqual([
      'Zero boil-off holds 2,020L hw 202L',
      `cooler off | ${day(stage(3, 0).boiloffPerDay)}`,
      `stage 1 | ${day(stage(3, 1).boiloffPerDay)} | EC ${watts(stage(3, 1).powerPerLitre * held)}W | heat ${watts(stage(3, 1).heatPerLitre * held)}W`,
      `stage 2 | ${day(stage(3, 2).boiloffPerDay)} | EC ${watts(stage(3, 2).powerPerLitre * held)}W | heat ${watts(stage(3, 2).heatPerLitre * held)}W`,
    ]);
    expect(stage(3, 2).boiloffPerDay).toBe(0);
    expect(stage(3, 2).powerPerLitre).toBeGreaterThan(0);
    tanks().point(UPPER, 'LH2', null);
    expect(tanks().loadout(UPPER)[0]).toBe('LH2 2222.2 MLI');
  });

  it('is not balanced again when a second engine, burning something else, joins the stage; both are then listed, the server\'s choice first', async () => {
    const before = loaded('FL-T800 Booster Tank');
    await s.editor('add boosterEngine 3');
    await until('the new engine to be listed', () => tanks().engines(UPPER).length === 2);
    expect(loaded('FL-T800 Booster Tank')).toEqual(before);
    // The first stage's LV-T45 still does not draw from it and is not here.
    expect(tanks().engines(UPPER)).toEqual([
      'LV-T45 Engine stage 3 · RP1 45% + LOX 55% BALANCE',
      'LV-H Vacuum Engine stage 3 · LH2 74% + LOX 26% BALANCED',
    ]);
    expect(tanks().text(UPPER)).toContain('Automatic: balanced for LV-T45 Engine, the first of these to fire.');
  });

  it('is handed back to the server with Automatic, which takes the engine it named, and balanced for the other on request', async () => {
    tanks().click(UPPER, 'AUTOMATIC');
    await done(UPPER, 'the kerosene', () => tanks().loadout(UPPER)[0]?.startsWith('RP1'));
    expect(loaded('FL-T800 Booster Tank')[0]).toBe('RP-1 1350 0, Liquid Oxygen 1650 0');
    expect(tanks().engines(UPPER).map((e) => e.replace(/^.*% /, ''))).toEqual(['BALANCED', 'BALANCE']);

    tanks().balance(UPPER, 'LV-H Vacuum Engine');
    await done(UPPER, 'the hydrogen', () => tanks().loadout(UPPER)[0]?.startsWith('LH2'));
    expect(loaded('FL-T800 Booster Tank')[0]).toBe('Liquid Hydrogen 2222.2 0, Liquid Oxygen 777.8 0');
    expect(tanks().engines(UPPER).map((e) => e.replace(/^.*% /, ''))).toEqual(['BALANCE', 'BALANCED']);
  });

  it('keeps a chosen tier through Balance, with the capacities fitted to it', async () => {
    tanks().open(SERVICE);
    // Zero boil-off for the hydrogen, in the room it has.
    tanks().click(SERVICE, 'ZBO', 'LH2');
    await done(SERVICE, 'the tier', () => tanks().loadout(SERVICE)[0] === 'LH2 269.4 ZBO');
    // Changed by hand: balanced for no engine now, and nothing warns of losing the tier.
    expect(tanks().engines(SERVICE).every((e) => e.endsWith('BALANCE'))).toBe(true);
    expect(tanks().text(SERVICE)).not.toMatch(/discard|(tier|insulation)[^.]*(dropped|lost)/i);

    // Balanced for the kerosene engine and back for the hydrogen one: the
    // hydrogen that returns is new to the tank and plain; so first prove
    // the tier survives a balance that keeps the resource.
    tanks().resize(SERVICE, 'LH2', 220);
    await done(SERVICE, 'the capacity', () => tanks().loadout(SERVICE)[0] === 'LH2 200 ZBO');
    expect(tanks().text(SERVICE)).toContain('FREE 76.3L');
    tanks().balance(SERVICE, 'LV-H Vacuum Engine');
    await done(SERVICE, 'the balance', () => tanks().engines(SERVICE).some((e) => e.endsWith('BALANCED')));
    const [hydrogen, oxygen] = s.doc().parts.find((p) => p.title === 'SM-2 Service Tank')!.tanks;
    expect([hydrogen.resource, hydrogen.tier, oxygen.resource, oxygen.tier]).toEqual(['Liquid Hydrogen', 3, 'Liquid Oxygen', 0]);
    // The engine's proportions, and the tank full with the insulation counted.
    expect(hydrogen.capacity / oxygen.capacity).toBeCloseTo(60 / 21, 6);
    expect(hydrogen.capacity * 1.1 + oxygen.capacity).toBeCloseTo(400, 6);
    expect(tanks().loadout(SERVICE)[0]).toMatch(/^LH2 275\.9 ZBO$/);
    expect(tanks().text(SERVICE)).not.toContain('FREE');
  });

  it('offers a solid motor\'s grain no engine, no other resource and nothing to add', () => {
    tanks().open(SOLID);
    expect(tanks().loadout(SOLID)).toEqual(['SP 1565']);
    expect(tanks().engines(SOLID)).toEqual([]);
    const text = tanks().text(SOLID);
    expect(text).toContain('This part\'s contents are fixed');
    expect(text).not.toContain('BALANCE');
    expect(tanks().menuItems(SOLID, 'SP')).toEqual([]);
    expect(loaded('RT-10 Solid Booster')).toEqual(Array(2).fill('Solid Propellant 1565 0'));
  });

  it('TANK-41, TANK-39: sets a starting amount, empties a tank by hand, and hands it back', async () => {
    const grain = () => s.doc().parts.filter((p) => p.title === 'RT-10 Solid Booster').map((p) => p.tanks.map((t) => t.amount));
    tanks().click(SOLID, 'Empty', 'SP');
    await done(SOLID, 'the empty grain', () => grain().every((g) => g[0] === 0));
    expect(tanks().text(SOLID)).toContain('Σ MASS 0.00t EACH');
    tanks().click(SOLID, 'Full', 'SP');
    await done(SOLID, 'the full grain', () => grain().every((g) => g[0] === 1565));
    // The last tank removed: nothing in it, by the player's choice, and
    // the server does not call it unloaded.
    tanks().click(SERVICE, 'Remove LH2');
    await done(SERVICE, 'one tank', () => tanks().loadout(SERVICE).length === 1);
    tanks().click(SERVICE, 'Remove LOX');
    await done(SERVICE, 'no tank', () => tanks().loadout(SERVICE).length === 0);
    const service = () => s.doc().parts.find((p) => p.title === 'SM-2 Service Tank')!;
    expect([service().tanks.length, service().tanksUninitialised]).toEqual([0, false]);
    expect(tanks().text(SERVICE)).toContain('emptied by hand');
    tanks().click(SERVICE, 'AUTOMATIC');
    await done(SERVICE, 'the server\'s loading', () => tanks().loadout(SERVICE).length === 2);
    expect(service().tanks.every((t) => t.amount === t.capacity)).toBe(true);
  });

  it('TANK-41, TANK-40: starts a tank part full, from the slider and typed, with the masses following the amounts', async () => {
    const LOWER = 'FL-T800 Booster Tank RP1';
    const lower = () => s.doc().parts.filter((p) => p.title === 'FL-T800 Booster Tank')[1];
    tanks().open(LOWER);
    expect(tanks().amounts(LOWER)).toEqual(['RP1 1350 L 100%', 'LOX 1650 L 100%']);
    // A tenth down from the keyboard: one command, the server's answer drawn.
    tanks().slide(LOWER, 'LOX', 'PageDown');
    await done(LOWER, 'nine tenths', () => lower().tanks[1].amount === 1485);
    expect(tanks().amounts(LOWER)[1]).toBe('LOX 1485 L 90%');
    // A quarter, from the keyboard: empty, two tenths and five hundredths.
    tanks().slide(LOWER, 'RP1', 'Home', 'PageUp', 'PageUp', 'ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowRight');
    await done(LOWER, 'a quarter', () => lower().tanks[0].amount === 337.5);
    expect(tanks().amounts(LOWER)[0]).toBe('RP1 337.5 L 25%');
    // The figures are the starting amounts times the catalogue's densities.
    const density = (r: string) => s.catalog().resources.find((x) => x.name === r)!.density;
    const propellant = 337.5 * density('RP-1') + 1485 * density('Liquid Oxygen');
    expect(tanks().text(LOWER)).toContain(`Σ MASS ${(propellant / 1000).toFixed(2)}t`);
    // The row says how full it starts, over both tanks.
    expect(tanks().rows()[2]).toBe(`FL-T800 Booster Tank RP1 + LOX ${Math.round(((337.5 + 1485) / 3000) * 100)}%`);
    expect(tanks().all()).toContain('1 starts part full');
    // A change of capacity keeps the fill fraction (TANK-41): the UI sends it.
    tanks().resize(LOWER, 'RP1', 1000);
    await done(LOWER, 'the capacity', () => lower().tanks[0].capacity === 1000);
    expect(lower().tanks[0].amount).toBeCloseTo(250, 6);
    tanks().slide(LOWER, 'RP1', 'End');
    await done(LOWER, 'full kerosene', () => lower().tanks[0].amount === lower().tanks[0].capacity);
    tanks().slide(LOWER, 'LOX', 'End');
    await done(LOWER, 'full again', () => lower().tanks.every((t) => t.amount === t.capacity));
  });

  it('TANK-39, TANK-22: an emptied tank and a tank not loaded yet are told apart', async () => {
    // The service tank emptied by hand; the solid motors' grain stays.
    while (tanks().loadout(SERVICE).length > 0) {
      const n = tanks().loadout(SERVICE).length;
      tanks().click(SERVICE, `Remove ${tanks().loadout(SERVICE)[0].split(' ')[0]}`);
      await done(SERVICE, 'a tank fewer', () => tanks().loadout(SERVICE).length === n - 1);
    }
    expect(tanks().rows()[1]).toBe('SM-2 Service Tank emptied by hand empty');
    expect(tanks().all()).toContain('1 emptied by hand');
    expect(tanks().all()).not.toContain('not loaded');
    expect(tanks().text(SERVICE)).toContain('EMPTIED');
    expect(tanks().text(SERVICE)).not.toContain('NOT LOADED');
    // Automatic: the server's again, loaded for the engine that draws from it.
    tanks().click(SERVICE, 'AUTOMATIC');
    await done(SERVICE, 'loaded', () => tanks().loadout(SERVICE).length === 2);
    expect(tanks().rows()[1]).toMatch(/^SM-2 Service Tank \S+ \+ LOX 100%$/);
  });

  it('STAGE-20, STAGE-42: marks a tank as feeding another stage, named by what drops it, and the stack says so', async () => {
    // The first stage's tank leaves with the decoupler; the upper stage is never dropped.
    const lower = () => s.doc().parts.filter((p) => p.title === 'FL-T800 Booster Tank')[1];
    const LOWER = 'FL-T800 Booster Tank RP1';
    expect([lower().leavesWith, lower().tankFeeds]).toEqual([1, []]);
    tanks().open(LOWER);
    expect(tanks().feeds(LOWER)).toEqual([
      '[own] Its own: what stage 2 drops LV-T45 Engine',
      '[ ] Also what is never dropped LV-T45 Engine, LV-H Vacuum Engine',
    ]);
    tanks().feed(LOWER, 'Also what is never dropped');
    await done(LOWER, 'the mark', () => lower().tankFeeds.length === 1);
    expect(lower().tankFeeds).toEqual([-1]);
    expect(tanks().feeds(LOWER)[1]).toBe('[x] Also what is never dropped LV-T45 Engine, LV-H Vacuum Engine');
    // Its own stage's engine, and now the upper stage's too.
    expect(lower().tankEngines.length).toBe(3);
    expect(tanks().rows()[2]).toBe('FL-T800 Booster Tank RP1 + LOX, feeds 1 more 100%');
    expect(s.stack.text('.stage-card__drop--feeds')).toBe('drops FL-T800 Booster Tank, also feeding what is never dropped');
    // And off again.
    tanks().feed(LOWER, 'Also what is never dropped');
    await done(LOWER, 'no mark', () => lower().tankFeeds.length === 0);
    expect(document.querySelector('.stage-card__drop--feeds')).toBeNull();
  });

});

describe.skipIf(!serverAvailable)('a kerolox core fed by its boosters, against the real nova-server', () => {
  let s: EditorSession;
  const tanks = () => s.stack.tanks;
  const BOOSTERS = 'FL-T800 Booster Tank ×4';
  const title = (id: number) => s.doc().parts.find((p) => p.id === id)?.title;
  const boosters = () => s.doc().parts.filter((p) => p.title === 'FL-T800 Booster Tank' && p.symmetry.length > 0);
  const coreEngine = () => s.doc().parts.find((p) => p.title === 'LV-T45 Engine' && p.symmetry.length === 0)!;

  beforeAll(async () => {
    s = await startEditor('boosters');
  }, 30_000);
  afterAll(() => s?.stop());

  it('STAGE-6, STAGE-17: by default the core lights after the boosters drop, and each draws only from its own stage', () => {
    expect(s.stack.rows()).toEqual([
      '5: LV-H Vacuum Engine',
      '4: TD-25 Decoupler',
      '3: LV-T45 Engine',
      '2: TD-25 Decoupler ×4',
      '1: LV-T45 Engine ×4',
    ]);
    expect(s.stack.text('[data-test=stack]')).toContain('drops FL-T800 Booster Tank ×4');
    expect(boosters().every((b) => b.tankEngines.map(title).every((t) => t === 'LV-T45 Engine') && !b.tankEngines.includes(coreEngine().id))).toBe(true);
  });

  it('STAGE-20, STAGE-30: the core moved to light at lift-off, and the boosters\' tanks marked to feed it in one switch', async () => {
    // The core engine into the first stage, with the boosters.
    s.stack.drag('LV-T45 Engine', { into: 1 });
    await s.stack.settled('the move', () => s.stack.rows().length === 4);
    expect(s.stack.rows()).toEqual(['4: LV-H Vacuum Engine', '3: TD-25 Decoupler', '2: TD-25 Decoupler ×4', '1: LV-T45 Engine ×4 | LV-T45 Engine']);

    tanks().open(BOOSTERS);
    expect(tanks().feeds(BOOSTERS)).toEqual([
      '[own] Its own: what stage 2 drops LV-T45 Engine ×4',
      '[ ] Also what stage 3 drops LV-T45 Engine',
      '[ ] Also what is never dropped LV-H Vacuum Engine',
    ]);
    tanks().feed(BOOSTERS, 'Also what stage 3 drops');
    await until('the marks', () => !tanks().busy(BOOSTERS) && boosters().every((b) => b.tankFeeds.length === 1));
    // All four in one command, by the core's stage number.
    expect(new Set(boosters().map((b) => b.tankFeeds[0]))).toEqual(new Set([coreEngine().leavesWith]));
    // The core now draws from the boosters' tanks too.
    expect(boosters().every((b) => b.tankEngines.includes(coreEngine().id))).toBe(true);
    // Seen where it is set, and in the stack where the boosters drop.
    expect(tanks().rows()).toContain('FL-T800 Booster Tank ×4 RP1 + LOX, feeds 1 more 100%');
    expect(s.stack.text('.stage-card__drop--feeds')).toBe('drops FL-T800 Booster Tank ×4, also feeding what stage 3 drops');
  });

  it('EDIT-13: a mark is one step of the craft\'s history', async () => {
    s.stack.craft.click('Undo');
    await until('the undo', () => !s.stack.busy() && boosters().every((b) => b.tankFeeds.length === 0));
    expect(document.querySelector('.stage-card__drop--feeds')).toBeNull();
    s.stack.craft.click('Redo');
    await until('the redo', () => boosters().every((b) => b.tankFeeds.length === 1));
    expect(s.stack.text('.stage-card__drop--feeds')).toContain('also feeding what stage 3 drops');
  });

  it('TANK-43, STAGE-42 (Review Focus 3): a mark the document overtook is refused in the server\'s words, inside the tank, and the tank leaves pending', async () => {
    const CRYO = 'CT-2 Cryogenic Tank';
    const cryo = () => s.doc().parts.find((p) => p.title === CRYO)!;
    tanks().open(CRYO);
    const offered = tanks().feeds(CRYO).find((f) => f.startsWith('[ ] Also what stage'))!;
    const label = offered.replace(/^\[ \] /, '').replace(/ drops.*$/, ' drops');
    // The mark is on its way when the stages under the upper one are
    // pulled off the craft: nothing then leaves with the stage it names.
    const release = s.hold();
    tanks().feed(CRYO, label);
    expect(tanks().busy(CRYO)).toBe(true);
    await s.editor('detach');
    await until('the detached stages to be drawn', () => !tanks().rows().some((r) => r.startsWith(BOOSTERS)));
    expect(tanks().busy(CRYO)).toBe(true);
    release();
    await until('the refusal', () => !tanks().busy(CRYO) && !!document.querySelector('.tre__refusal'));
    const said = document.querySelector('.tre__refusal-text')!.textContent!;
    expect(said).toBe('No part of the craft leaves with that stage.');
    expect(cryo().tankFeeds).toEqual([]);
    expect(tanks().feeds(CRYO).some((f) => f.startsWith('[x]'))).toBe(false);
    // Only that tank says so, and it can be dismissed.
    expect(document.querySelectorAll('.tre__refusal')).toHaveLength(1);
    tanks().click(CRYO, 'Dismiss');
    expect(document.querySelector('.tre__refusal')).toBeNull();
  });
});
