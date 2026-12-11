// @vitest-environment happy-dom
// Undo, redo, save, new and open against the real nova-server (topic
// protocol 8), through the mounted craft bar and craft browser.
//
// The craft is `boosters`, built in the stand-in for KSP's editor. The
// test is the player: it presses the bar's buttons and reads the editor.
// A second, bare subscription is the check that what is shown is the
// server's document and the server's list of files.
//
// Needs the two binaries (`just ui-test-server` builds them).

import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { until } from '../staging/test/driver';
import { serverAvailable, startEditor, type EditorSession } from '../staging/test/server';

describe.skipIf(!serverAvailable)('the craft bar against the real nova-server', () => {
  let s: EditorSession;
  const craft = () => s.stack.craft;
  const tanks = () => s.stack.tanks;
  const BOOSTERS = 'FL-T800 Booster Tank ×4';
  const idle = (what: string, cond: () => boolean = () => true) =>
    until(what, () => document.querySelector('.cb')?.getAttribute('aria-busy') !== 'true' && !s.stack.busy() && cond());
  /** The craft as the editor shows it: the firing order and every tank row. */
  const shown = () => ({ stages: s.stack.rows(), tanks: tanks().rows() });
  /** The craft as the server holds it, without the ids a file does not keep. */
  const held = () => ({
    parts: s.doc().parts.map((p) => [p.title, p.tanks.map((t) => `${t.resource} ${Math.round(t.capacity * 10) / 10} ${t.tier}`).join(', ')]),
    stages: s.doc().stages.map((st) => st.parts.length),
  });

  let saved: { shown: ReturnType<typeof shown>; held: ReturnType<typeof held> };

  beforeAll(async () => {
    s = await startEditor('boosters');
  }, 30_000);
  afterAll(() => s?.stop());

  it('offers undo for a craft that was just built, and nothing to redo', () => {
    // Every part placed was a step of the document's history.
    expect(s.doc().undoSteps).toBeGreaterThan(0);
    expect([craft().enabled('Undo'), craft().enabled('Redo')]).toEqual([true, false]);
    expect([craft().enabled('New'), craft().enabled('Open'), craft().enabled('Save'), craft().enabled('Save as')]).toEqual([true, true, true, true]);
  });

  it('undoes and redoes a staging change', async () => {
    const before = s.stack.rows();
    // The boosters into the core engine's stage.
    s.stack.focus('LV-T45 Engine ×4');
    s.stack.press('Enter', 'ArrowUp', 'ArrowUp', 'ArrowUp', 'Enter');
    await idle('the move', () => s.stack.rows().length === 4);
    const after = s.stack.rows();
    expect(after).not.toEqual(before);

    craft().click('Undo');
    await idle('the undo', () => s.stack.rows().length === 5);
    // Exactly as it was: the stage that had gone is back in its place.
    expect(s.stack.rows()).toEqual(before);
    expect(craft().enabled('Redo')).toBe(true);
    expect(s.doc().redoSteps).toBe(1);

    craft().click('Redo');
    await idle('the redo', () => s.stack.rows().length === 4);
    expect(s.stack.rows()).toEqual(after);
    expect(craft().enabled('Redo')).toBe(false);
  });

  it('undoes and redoes a loadout change', async () => {
    tanks().open(BOOSTERS);
    const before = tanks().slices(BOOSTERS);
    tanks().type(BOOSTERS, 'RP1', '1000');
    await idle('the loadout', () => tanks().slices(BOOSTERS)[0] === 'RP1 1000');

    craft().click('Undo');
    await idle('the undo', () => tanks().slices(BOOSTERS)[0] === before[0]);
    expect(tanks().slices(BOOSTERS)).toEqual(before);
    expect(s.doc().parts.filter((p) => p.title === 'FL-T800 Booster Tank' && p.symmetry.length > 0).every((p) => p.tanks[0].capacity === 1350)).toBe(true);

    craft().click('Redo');
    await idle('the redo', () => tanks().slices(BOOSTERS)[0] === 'RP1 1000');
    expect(tanks().rows().at(-1)).toBe('FL-T800 Booster Tank ×4 RP1 + LOX 88%');
  });

  it('saves the craft under a name typed, and lists it with its parts, stages and dry mass', async () => {
    craft().click('Open');
    expect(craft().text()).toContain('No craft has been saved yet.');
    craft().click('Close');

    craft().click('Save as');
    craft().type('Heavy, staged');
    expect(craft().text()).toContain('A new craft file.');
    [...document.querySelectorAll<HTMLButtonElement>('.cb__saveas button')].find((b) => b.textContent?.trim() === 'Save')!.click();
    await idle('the save', () => craft().text().includes('Saved as'));
    expect(craft().text()).toContain('Saved as "Heavy, staged".');
    saved = { shown: shown(), held: held() };

    // The server's list, and the browser's row from it.
    expect(s.files()?.crafts.map((c) => [c.name, c.parts, c.stages])).toEqual([['Heavy, staged', 20, 4]]);
    craft().click('Open');
    const dry = s.files()!.crafts[0].dryMass;
    expect(craft().files()).toEqual([`Heavy, staged 20 4 ${(dry / 1000).toPrecision(3)} t`]);
    craft().click('Close');
  });

  it('starts a new craft only when told to, and the editor is then empty with no history', async () => {
    craft().click('New');
    expect(craft().text()).toContain('Start a new craft? It replaces "Nova Heavy" in the editor and its undo history.');
    expect(s.doc().parts).toHaveLength(20);
    craft().click('New craft');
    await idle('the empty editor', () => s.stack.all().includes('No parts yet.'));
    expect(s.doc().parts).toHaveLength(0);
    expect(tanks().all()).toBe('No tanks on this craft.');
    expect([craft().enabled('Undo'), craft().enabled('Redo'), craft().enabled('Save')]).toEqual([false, false, false]);
  });

  it('opens the saved craft and restores it: the same parts, loadouts and firing order', async () => {
    craft().click('Open');
    // Nothing in the editor to replace: no question.
    craft().open('Heavy, staged');
    await idle('the craft', () => s.stack.rows().length === 4);
    expect(craft().text()).not.toContain('Opening it replaces');
    // What the editor showed when it was saved, and what the server held.
    expect(shown()).toEqual(saved.shown);
    expect(held()).toEqual(saved.held);
    // In particular the staging the player made and the loadout the
    // boosters were given, not the defaults a new craft would get.
    expect(s.stack.rows()).toContain('2: LV-T45 Engine | LV-T45 Engine ×4');
    expect(tanks().rows().at(-1)).toBe('FL-T800 Booster Tank ×4 RP1 + LOX 88%');
    expect(held().parts).toHaveLength(20);
    // An opened craft's history starts afresh, and it is its own file's craft.
    expect([craft().enabled('Undo'), craft().enabled('Redo')]).toEqual([false, false]);
    craft().click('Open');
    expect(craft().files()[0]).toMatch(/^Heavy, staged in editor 20 4 /);
  });

  it('asks before opening over that craft, and refuses nothing: Save then writes the file of its name', async () => {
    craft().open('Heavy, staged');
    expect(craft().text()).toContain('Opening it replaces the craft in the editor and its undo history.');
    craft().click('Cancel');
    craft().click('Close');
    const before = s.files()!.crafts[0];
    s.stack.click('Add stage');
    await idle('the stage', () => s.stack.rows().length === 5);
    craft().click('Save');
    await idle('the save', () => craft().text().includes('Saved as "Heavy, staged".'));
    // Empty stages are not counted by a file's summary; the file was written again all the same.
    expect(s.files()!.crafts).toHaveLength(1);
    expect(s.files()!.crafts[0]).toMatchObject({ name: before.name, parts: 20 });
  });
});
