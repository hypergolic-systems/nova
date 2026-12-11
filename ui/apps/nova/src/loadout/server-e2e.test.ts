// @vitest-environment happy-dom
// Tanks that start empty and are loaded for their engine, against the
// real nova-server (topic protocol 7).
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
    // Not a reason the craft cannot launch: a notice.
    expect(s.stack.text('[data-test=launch]')).toBe('launchable');
    expect(s.stack.notices()).toEqual([
      'FL-T800 Booster Tank will launch empty: no engine draws from it, and nothing has been loaded.',
      'SM-2 Service Tank will launch empty: no engine draws from it, and nothing has been loaded.',
    ]);
    expect(s.doc().notices).toHaveLength(2);
  });

  it('draws the solid motors apart from the engine fed by tanks', () => {
    // First to fire at the bottom: the engine and the two solid motors.
    // The last stage is the upper stage's, which has nothing to fire yet.
    expect(s.stack.rows()).toEqual(['3: Empty', '2: TD-25 Decoupler', '1: LV-T45 Engine | RT-10 Solid Booster ×2']);
    const kinds = [...document.querySelectorAll('.stk__part svg')].map((g) => g.getAttribute('aria-label'));
    expect(kinds).toEqual(['Decoupler', 'Engine', 'Solid motor']);
  });

  it('says why an empty tank is empty, and is refused a loading for an engine that does not draw from it', async () => {
    tanks().open(UPPER_EMPTY);
    const text = tanks().text(UPPER_EMPTY);
    expect(text).toContain('Nothing in it yet');
    expect(text).toContain('No engine draws from this tank: none leaves the craft in the same stage.');
    expect(text).toContain('Left like this it launches empty.');
    // The craft's one liquid engine is offered; the solid motors are not.
    expect(tanks().engines(UPPER_EMPTY)).toEqual(['LV-T45 Engine stage 1 RP1 45% + LOX 55% Load']);
    const revision = s.doc().revision;
    tanks().load(UPPER_EMPTY, 'LV-T45 Engine');
    await done(UPPER_EMPTY, 'the refusal', () => tanks().text(UPPER_EMPTY).includes('Not done.'));
    expect(tanks().text(UPPER_EMPTY)).toContain('Not done. LV-T45 Engine does not draw from FL-T800 Booster Tank.');
    expect(s.doc().revision).toBe(revision);
    expect(loaded('FL-T800 Booster Tank')[0]).toBe('uninitialised');
    tanks().click(UPPER_EMPTY, 'Dismiss');
  });

  it('is loaded by the server the moment an engine is attached to its stage, for what that engine burns', async () => {
    await s.editor('add vacEngine 2');
    await until('the tanks to be loaded', () => !tanks().all().includes('not loaded'));
    // Hydrogen and oxygen 60 : 21 by volume, filling each tank.
    expect(loaded('FL-T800 Booster Tank')).toEqual(['Liquid Hydrogen 2222.2 0, Liquid Oxygen 777.8 0', 'RP-1 1350 0, Liquid Oxygen 1650 0']);
    expect(loaded('SM-2 Service Tank')).toEqual(['Liquid Hydrogen 296.3 0, Liquid Oxygen 103.7 0']);
    expect(tanks().rows().slice(0, 2)).toEqual(['FL-T800 Booster Tank LH₂ + LOX 100%', 'SM-2 Service Tank LH₂ + LOX 100%']);
    expect(tanks().all()).toContain('every tank launches full');
    expect(s.stack.notices()).toEqual([]);
    // The open editor followed: the tank is drawn, and the engine it wmatches for is marked.
    expect(tanks().slices(UPPER)).toEqual(['LH₂ 2222.2 MLI', 'LOX 777.8']);
    expect(tanks().engines(UPPER)).toEqual([
      'LV-T45 Engine stage 1 RP1 45% + LOX 55% Load',
      'LV-H Vacuum Engine stage 3 LH₂ 74% + LOX 26% matches',
    ]);
  });

  it('previews what each insulation tier costs and loses, from the server\'s catalogue', () => {
    const grid = [...document.querySelector<HTMLElement>('.te__ins-grid')!.children].map((c) => c.textContent!.trim()).join(' ');
    expect(grid).toBe('Insulation MLI Heavy MLI BAC ZBO Room +0% +5% +5% +10% Lost an hour 1.8% 1.8% 1.8% 1.8% Cooler on – – 0% 0.45%, 0%');
  });

  it('is not loaded again when a second engine, burning something else, joins the stage', async () => {
    const before = loaded('FL-T800 Booster Tank');
    await s.editor('add boosterEngine 3');
    await until('the new engine to be listed', () => tanks().engines(UPPER).length === 3);
    expect(loaded('FL-T800 Booster Tank')).toEqual(before);
    expect(tanks().engines(UPPER)).toEqual([
      'LV-T45 Engine stage 1 RP1 45% + LOX 55% Load',
      // Craft order within a stage: this one hangs off the service tank.
      'LV-T45 Engine stage 3 RP1 45% + LOX 55% Load',
      'LV-H Vacuum Engine stage 3 LH₂ 74% + LOX 26% matches',
    ]);
    expect(tanks().text(UPPER)).toContain('Or leave it to the server: the first of these to fire that draws from this tank');
  });

  it('is handed back to the server with Automatic, which chooses for itself, and loaded for the other engine on request', async () => {
    // Automatic: of the two engines that draw from it and fire together,
    // the server takes the first in the craft. That is not the one the
    // tank was first loaded for.
    tanks().click(UPPER, 'Automatic');
    await done(UPPER, 'the kerosene', () => tanks().slices(UPPER)[0]?.startsWith('RP1'));
    expect(loaded('FL-T800 Booster Tank')[0]).toBe('RP-1 1350 0, Liquid Oxygen 1650 0');
    // Every engine that burns that mixture says so, whichever stage it is in.
    expect(tanks().engines(UPPER).map((e) => e.split(' ').pop())).toEqual(['matches', 'matches', 'Load']);

    // The player's choice: the vacuum engine, by name.
    tanks().load(UPPER, 'LV-H Vacuum Engine');
    await done(UPPER, 'the hydrogen', () => tanks().slices(UPPER)[0]?.startsWith('LH₂'));
    expect(loaded('FL-T800 Booster Tank')[0]).toBe('Liquid Hydrogen 2222.2 0, Liquid Oxygen 777.8 0');
    expect(tanks().engines(UPPER).map((e) => e.split(' ').pop())).toEqual(['Load', 'Load', 'matches']);
  });

  it('has room to spare where the definition gives it, warns which insulation a loading drops, and drops it', async () => {
    tanks().open(SERVICE);
    expect(tanks().text(SERVICE)).toContain('0 L free of 400 L');
    tanks().type(SERVICE, 'LH₂', '200');
    await done(SERVICE, 'the capacity', () => tanks().slices(SERVICE)[0] === 'LH₂ 200 MLI');
    expect(tanks().text(SERVICE)).toContain('96.3 L free of 400 L');
    expect(tanks().rows()[1]).toBe('SM-2 Service Tank LH₂ + LOX 76%');

    tanks().click(SERVICE, 'BAC', 'LH₂');
    await done(SERVICE, 'the tier', () => tanks().slices(SERVICE)[0] === 'LH₂ 200 BAC');
    expect(tanks().text(SERVICE)).toContain('86.3 L free');
    // Said before the button is pressed.
    expect(tanks().text(SERVICE)).toContain('Replaces what is in the tank, under plain insulation: BAC on LH₂ will be dropped.');
    // No longer exactly an engine's loadout: both can be asked for.
    expect(tanks().engines(SERVICE).every((e) => e.endsWith('Load'))).toBe(true);

    tanks().load(SERVICE, 'LV-H Vacuum Engine');
    await done(SERVICE, 'the loading', () => tanks().slices(SERVICE)[0] === 'LH₂ 296.3 MLI');
    expect(loaded('SM-2 Service Tank')).toEqual(['Liquid Hydrogen 296.3 0, Liquid Oxygen 103.7 0']);
    expect(tanks().text(SERVICE)).not.toContain('will be dropped');
  });

  it('offers a solid motor\'s grain no engine and nothing to add', () => {
    tanks().open(SOLID);
    expect(tanks().slices(SOLID)).toEqual(['SP 1565']);
    expect(tanks().engines(SOLID)).toEqual([]);
    expect(tanks().text(SOLID)).toContain('Built for solid propellant: it is not loaded for an engine.');
    expect(tanks().text(SOLID)).not.toContain('Add');
    expect(loaded('RT-10 Solid Booster')).toEqual(Array(2).fill('Solid Propellant 1565 0'));
  });
});
