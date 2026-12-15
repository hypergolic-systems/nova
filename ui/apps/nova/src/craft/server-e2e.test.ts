// @vitest-environment happy-dom
// Undo, redo, save, new and open against the real nova-server, through the
// mounted editor toolbar and its open and save dialogs.
//
// The craft is `boosters`, built in the stand-in for KSP's editor. The
// test is the player: it presses the toolbar's buttons and reads the editor.
// A second, bare subscription is the check that what is shown is the
// server's document and the server's list of files.
//
// Needs the two binaries (`just ui-test-server` builds them).

import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { until } from '../staging/test/driver';
import { serverAvailable, startEditor, type EditorSession } from '../staging/test/server';

describe.skipIf(!serverAvailable)('the editor toolbar\'s craft controls against the real nova-server', () => {
  let s: EditorSession;
  const craft = () => s.stack.craft;
  const tanks = () => s.stack.tanks;
  const BOOSTERS = 'FL-T800 Booster Tank ×4';
  const idle = (what: string, cond: () => boolean = () => true) =>
    until(what, () => document.querySelector('.etb')?.getAttribute('aria-busy') !== 'true' && !s.stack.busy() && cond());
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
    expect([craft().enabled('New'), craft().enabled('Open'), craft().enabled('Save'), craft().enabled('Launch')]).toEqual([true, true, true, true]);
  });

  it('undoes and redoes a staging change', async () => {
    const before = s.stack.rows();
    // The boosters into the core engine's stage.
    s.stack.drag('LV-T45 Engine ×4', { into: 3 });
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
    const before = tanks().loadout(BOOSTERS);
    tanks().resize(BOOSTERS, 'RP1', 1000);
    await idle('the loadout', () => !tanks().busy(BOOSTERS) && tanks().loadout(BOOSTERS)[0] === 'RP1 1000');

    craft().click('Undo');
    await idle('the undo', () => tanks().loadout(BOOSTERS)[0] === before[0]);
    expect(tanks().loadout(BOOSTERS)).toEqual(before);
    expect(s.doc().parts.filter((p) => p.title === 'FL-T800 Booster Tank' && p.symmetry.length > 0).every((p) => p.tanks[0].capacity === 1350)).toBe(true);

    craft().click('Redo');
    await idle('the redo', () => tanks().loadout(BOOSTERS)[0] === 'RP1 1000');
    expect(tanks().rows().at(-1)).toBe('FL-T800 Booster Tank ×4 RP1 + LOX 100%');
  });

  it('saves the craft under a name typed, which becomes its name, and lists it with its parts, stages and dry mass', async () => {
    craft().click('Open');
    expect(craft().text()).toContain('No craft has been saved yet.');
    craft().click('Close');

    craft().click('Save');
    expect(craft().dialog()).toBe('Save craft');
    craft().type('Heavy, staged');
    expect(craft().text()).toContain('A new craft file.');
    craft().click('Save');
    await idle('the save', () => craft().dialog() === '' && /Craft Saved/.test(craft().text()));
    expect(s.doc().name).toBe('Heavy, staged');
    expect(craft().text()).toContain('Heavy, staged');
    saved = { shown: shown(), held: held() };

    // The server's list, and the dialog's row from it.
    expect(s.files()?.crafts.map((c) => [c.name, c.parts, c.stages])).toEqual([['Heavy, staged', 20, 4]]);
    craft().click('Open');
    // The mass as launched: dry, and what the tanks start with.
    const { dryMass, loadedMass } = s.files()!.crafts[0];
    expect(loadedMass).toBeGreaterThan(dryMass);
    expect(craft().files()).toEqual([`Heavy, staged in editor 20 4 ${(loadedMass / 1000).toPrecision(3)} t`]);
    craft().click('Close');
  });

  it('shows a save the server refuses in the dialog, in its words: the craft emptied in KSP\'s editor before the save arrived', async () => {
    craft().click('Save');
    // KSP's editor empties the craft while the save is on its way.
    const release = s.hold();
    craft().click('Save');
    const before = s.doc().parts.length;
    await s.editor('delete 1');
    await until('the empty craft', () => s.doc().parts.length === 0);
    release();
    await idle('the refusal', () => craft().text().includes('There is no craft to save'));
    expect(craft().dialog()).toBe('Save craft');
    expect(document.querySelector('.csd__refusal')!.textContent).toContain('There is no craft to save: the editor is empty.');
    expect(s.files()!.crafts.map((c) => [c.name, c.parts])).toEqual([['Heavy, staged', before]]);
    craft().click('Cancel');
    // Undone, it is the craft that was saved.
    craft().click('Undo');
    await idle('the craft back', () => s.doc().parts.length === before && !s.doc().unsaved);
  });

  it('starts a new craft, asking first only when changes would be lost, and the editor is then empty with no history', async () => {
    // Saved: the file holds it. A change the file does not hold (an empty
    // stage) makes it unsaved, and New asks; undoing it makes it saved
    // again (a comparison, not a dirty bit).
    expect(s.doc().unsaved).toBe(false);
    s.stack.click('+ STAGE');
    await idle('the stage', () => s.doc().unsaved);
    expect(craft().text()).toContain('Changed since saved');
    craft().click('Undo');
    await idle('the undo', () => !s.doc().unsaved);
    expect(craft().text()).toMatch(/Craft Saved Heavy, staged/);
    s.stack.click('+ STAGE');
    await idle('the stage again', () => s.doc().unsaved);
    craft().click('New');
    expect(craft().text()).toContain('Start a new craft? "Heavy, staged" has changes no file holds (since it was saved as "Heavy, staged"). They are lost, with its undo history.');
    expect(s.doc().parts).toHaveLength(20);
    craft().click('New craft');
    await idle('the empty editor', () => s.doc().parts.length === 0 && s.stack.rows().length === 0);
    expect(s.doc().parts).toHaveLength(0);
    expect(tanks().all()).toBe('NO TANKS');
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
    expect(tanks().rows().at(-1)).toBe('FL-T800 Booster Tank ×4 RP1 + LOX 100%');
    expect(held().parts).toHaveLength(20);
    // An opened craft's history starts afresh, and it is its own file's craft.
    expect([craft().enabled('Undo'), craft().enabled('Redo')]).toEqual([false, false]);
    craft().click('Open');
    expect(craft().files()[0]).toMatch(/^Heavy, staged in editor 20 4 /);
  });

  it('opens at once over a craft a file holds, asks once it has changes, and Save then writes the file of its name', async () => {
    // Just opened: the file holds it, nothing would be lost.
    expect(s.doc().unsaved).toBe(false);
    expect(craft().text()).toMatch(/Craft Saved Heavy, staged/);
    craft().open('Heavy, staged');
    expect(craft().text()).not.toContain('Opening it replaces');
    await idle('the reopened craft', () => craft().dialog() === '');
    const before = s.files()!.crafts[0];
    s.stack.click('+ STAGE');
    await idle('the stage', () => s.stack.rows().length === 5 && s.doc().unsaved);
    expect(craft().text()).toContain('Changed since saved');
    craft().click('Open');
    craft().open('Heavy, staged');
    expect(craft().text()).toContain('which has changes no file holds');
    craft().click('Cancel');
    craft().click('Close');
    craft().click('Save');
    craft().click('Save');
    await idle('the save', () => /Craft Saved Heavy, staged/.test(craft().text()));
    // Empty stages are not counted by a file's summary; the file was written again all the same.
    expect(s.files()!.crafts).toHaveLength(1);
    expect(s.files()!.crafts[0]).toMatchObject({ name: before.name, parts: 20 });
  });

  it('renames the craft in the editor (Apply), which a file does not hold until it is saved again', async () => {
    expect(s.doc().unsaved).toBe(false);
    craft().click('Save');
    craft().type('Nova Super Heavy');
    craft().click('Apply');
    await idle('the name', () => s.doc().name === 'Nova Super Heavy' && craft().dialog() === '');
    // The name is part of what a file holds: it is unsaved now.
    expect(s.doc().unsaved).toBe(true);
    expect(craft().text()).toContain('Changed since saved');
    expect(s.files()!.crafts.map((c) => c.name)).toEqual(['Heavy, staged']);
  });

  it('describes the craft over several lines and saves it, and the list shows the description', async () => {
    craft().click('Save');
    craft().describe('Four boosters around a kerolox core.\nThe core lights at lift-off.');
    // Over the limit: said, and not sent.
    const description = document.querySelector<HTMLTextAreaElement>('.csd textarea')!.value;
    craft().describe('x'.repeat(2001));
    expect(craft().text()).toContain('1 characters over the 2000 a description can have.');
    expect(craft().enabled('Save')).toBe(false);
    craft().describe(description);
    craft().click('Save');
    await idle('the save', () => !s.doc().unsaved && s.files()!.crafts.some((c) => c.name === 'Nova Super Heavy'));
    expect(s.doc().description).toBe('Four boosters around a kerolox core.\nThe core lights at lift-off.');
    craft().click('Open');
    expect(craft().file('Nova Super Heavy')).toContain('Four boosters around a kerolox core.');
    expect(craft().files()).toContain(`Nova Super Heavy in editor 20 4 ${(s.files()!.crafts.find((c) => c.name === 'Nova Super Heavy')!.loadedMass / 1000).toPrecision(3)} t`);
  });

  it('renames a file in place, and will not rename one onto another: it says why and sends nothing', async () => {
    craft().fileButton('Heavy, staged', 'Rename');
    craft().typeFile('Heavy, staged', 'Nova Super Heavy');
    // Refused before it is sent: renaming never replaces a file.
    expect(craft().file('Heavy, staged')).toContain('Another saved craft has that name. Renaming does not replace a file');
    expect(craft().fileEnabled('Heavy, staged', 'Rename', 1)).toBe(false);
    craft().typeFile('Heavy, staged', 'Heavy, first try');
    craft().fileButton('Heavy, staged', 'Rename', 1);
    await idle('the rename', () => s.files()!.crafts.some((c) => c.name === 'Heavy, first try'));
    expect(s.files()!.crafts.map((c) => c.name)).toEqual(['Heavy, first try', 'Nova Super Heavy']);
    expect(craft().files().map((f) => f.split(' 20 ')[0])).toEqual(['Heavy, first try', 'Nova Super Heavy in editor']);
  });

  it('deletes a file only when asked twice, in place; deleting the open craft\'s file leaves it open and unsaved', async () => {
    craft().fileButton('Nova Super Heavy', 'Delete');
    expect(craft().file('Nova Super Heavy')).toContain('Delete the saved craft "Nova Super Heavy"? It cannot be undone. The craft in the editor stays open, and no file holds it then.');
    expect(s.files()!.crafts).toHaveLength(2);
    craft().fileButton('Nova Super Heavy', 'Cancel');
    expect(craft().file('Nova Super Heavy')).not.toContain('Delete the saved craft');
    craft().fileButton('Nova Super Heavy', 'Delete');
    craft().fileButton('Nova Super Heavy', 'Delete', 1);
    await idle('the delete', () => s.files()!.crafts.length === 1);
    expect(craft().files().map((f) => f.split(' 20 ')[0])).toEqual(['Heavy, first try']);
    expect(s.doc().parts).toHaveLength(20);
    expect(s.doc().unsaved).toBe(true);
    expect(craft().text()).toContain('Not saved yet');
  });
});
