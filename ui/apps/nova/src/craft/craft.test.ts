// @vitest-environment happy-dom
// The editor toolbar's craft controls and its two dialogs (open, save) as
// a player meets them, on the in-memory mock of the topic channel: undo
// and redo, new, open, save, and every state each can be in.

import { afterEach, describe, expect, it } from 'vitest';
import { until } from '../staging/test/driver';
import { openMock, readyMock, type MockSession } from '../staging/test/mock';
import { filterFiles, nameProblem } from './model';

let live: MockSession[] = [];
afterEach(() => {
  for (const s of live) s.stop();
  live = [];
});
async function ready(fixture: string, opts: { files?: boolean } = {}): Promise<MockSession> {
  const s = await readyMock(fixture, opts);
  live.push(s);
  return s;
}
const idle = (_s: MockSession, what: string, cond: () => boolean = () => true) =>
  until(what, () => document.querySelector('.etb')?.getAttribute('aria-busy') !== 'true' && cond());
/** A button of a question asked in a saved craft's row. */
const ask = (label: string): HTMLButtonElement =>
  [...document.querySelectorAll<HTMLButtonElement>('.cod__ask button')].find((b) => b.textContent?.trim() === label)!;

describe('undo and redo', () => {
  it('are offered only when the server\'s history has a step that way', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    expect([craft.enabled('Undo'), craft.enabled('Redo')]).toEqual([false, false]);
    // A change to the craft is a step to undo.
    s.stack.click('+ STAGE');
    await idle(s, 'the stage', () => s.stack.rows().length === 5);
    await until('undo to be offered', () => craft.enabled('Undo'));
    expect(craft.enabled('Redo')).toBe(false);
  });

  it('step the server\'s document back and forward: a staging change, then a loadout', async () => {
    const s = await ready('three-stage');
    const { craft, tanks } = s.stack;
    const before = s.stack.rows();
    s.stack.click('+ STAGE');
    await until('the stage', () => s.stack.rows().length === 5);
    tanks.open('CT-2');
    tanks.resize('CT-2', 'LOX', 500);
    await until('the loadout', () => !tanks.busy('CT-2') && tanks.loadout('CT-2')[1] === 'LOX 500 MLI');

    craft.click('Undo');
    await idle(s, 'the loadout back', () => tanks.loadout('CT-2')[1] === 'LOX 760 MLI');
    expect(s.stack.rows()).toHaveLength(5);
    craft.click('Undo');
    await idle(s, 'the stage gone', () => s.stack.rows().length === 4);
    expect(s.stack.rows()).toEqual(before);
    expect([craft.enabled('Undo'), craft.enabled('Redo')]).toEqual([false, true]);

    craft.click('Redo');
    await idle(s, 'the stage again', () => s.stack.rows().length === 5);
    craft.click('Redo');
    await idle(s, 'the loadout again', () => tanks.loadout('CT-2')[1] === 'LOX 500 MLI');
    expect([craft.enabled('Undo'), craft.enabled('Redo')]).toEqual([true, false]);
    expect(s.sent.filter((c) => c === 'undoCraft' || c === 'redoCraft')).toEqual(['undoCraft', 'undoCraft', 'redoCraft', 'redoCraft']);
  });
});

describe('the open dialog', () => {
  it('lists the saved crafts with their parts, stages and mass as launched, then dry mass and when saved, and marks the file of the craft in the editor', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Open');
    expect(craft.dialog()).toBe('Open craft');
    expect(craft.text()).toContain('6 saved');
    // Never saved: a file of the same name is not its file.
    expect(craft.files()).toEqual([
      'Eve Ascent and Return 111 15 155 t',
      'Kerbal X 19 4 34.9 t',
      'Nova Explorer 7 3 6.88 t',
      'Relay 1 7 0 205 kg',
      'Tanker 11 2 11.7 t',
      'Two Burners 11 3 8.70 t',
    ]);
    expect(craft.text()).toMatch(/Kerbal X 19 4 34\.9 t Open dry 8\.63 t, saved \d+ \w{3} \d{4} \d\d:\d\d Rename Delete/);
    craft.click('Close');
    expect(craft.files()).toEqual([]);
    expect(craft.dialog()).toBe('');
  });

  it('asks before opening over a craft, saying what will happen, and opens it when told to', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Open');
    craft.open('Tanker');
    // Nothing sent yet: the row asks.
    expect(s.sent).not.toContain('openCraft');
    expect(craft.text()).toContain('Opening it replaces "Kerbal X" in the editor, which has changes no file holds. They are lost, with its undo history.');
    craft.click('Cancel');
    expect(craft.text()).not.toContain('Opening it replaces');
    craft.open('Tanker');
    // The row's own Open is the question; the one under it is the answer.
    ask('Open').click();
    await idle(s, 'the tanker', () => s.stack.tanks.rows().length === 7);
    expect(s.sent.filter((c) => c === 'openCraft')).toHaveLength(1);
    expect(s.stack.tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH2 + LOX 100%');
    // The dialog closed itself, and the history started afresh.
    expect(craft.files()).toEqual([]);
    expect(craft.dialog()).toBe('');
    expect(craft.enabled('Undo')).toBe(false);
  });

  it('opens at once into an empty editor: there is nothing to replace', async () => {
    const s = await ready('empty');
    const { craft } = s.stack;
    craft.click('Open');
    craft.open('Nova Explorer');
    await idle(s, 'the craft', () => s.stack.rows().length === 3);
    expect(craft.text()).not.toContain('Opening it replaces');
  });

  it('says so when nothing has been saved, and while the list has not arrived', async () => {
    const s = await ready('three-stage', { files: false });
    s.stack.craft.click('Open');
    expect(s.stack.craft.text()).toContain('No craft has been saved yet. Save puts the craft in the editor here.');
  });

  it('filters a long list by every word typed', () => {
    const files = ['Duna Relay 1', 'Duna Lander', 'Mun Relay', 'Kerbal X'].map((name) => ({ name, parts: 1, stages: 1, dryMass: 1, loadedMass: 1, description: '', savedAt: 0, payloadSlots: 0, adapters: 0, adapterDiameter: 0 }));
    expect(filterFiles(files, '').map((f) => f.name)).toHaveLength(4);
    expect(filterFiles(files, 'relay').map((f) => f.name)).toEqual(['Duna Relay 1', 'Mun Relay']);
    expect(filterFiles(files, 'RELAY duna').map((f) => f.name)).toEqual(['Duna Relay 1']);
    expect(filterFiles(files, 'x y')).toEqual([]);
  });
});

describe('saving', () => {
  it('saves under the craft\'s own name from the save dialog, and the toolbar says a file holds it', async () => {
    const s = await ready('unstaged', { files: false });
    const { craft } = s.stack;
    expect(craft.text()).toContain('Not saved yet');
    craft.click('Save');
    expect(craft.dialog()).toBe('Save craft');
    expect(document.querySelector<HTMLInputElement>('.csd input')!.value).toBe('Kerbal X');
    expect(craft.text()).toContain('A new craft file.');
    craft.click('Save');
    await idle(s, 'the save', () => craft.dialog() === '');
    expect(craft.text()).toContain('Kerbal X');
    expect(craft.text()).toMatch(/Craft Saved Kerbal X/);
    // The name and description were the craft's already: only the save went.
    expect(s.sent).toEqual(['saveCraft']);
    craft.click('Open');
    expect(craft.files()).toEqual(['Kerbal X in editor 19 3 34.9 t']);
  });

  it('saves under a name typed, which becomes the craft\'s, and says when it replaces a file', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Save');
    // The field starts at the craft's own name, which is a saved craft.
    expect(craft.text()).toContain('Replaces the saved craft of that name.');
    craft.type('Kerbal X Heavy');
    expect(craft.text()).toContain('A new craft file.');
    craft.click('Save');
    await idle(s, 'the save', () => craft.dialog() === '');
    expect(s.host.world.craftFiles.has('Kerbal X Heavy')).toBe(true);
    expect(s.host.world.craft!.name).toBe('Kerbal X Heavy');
    expect(s.sent).toEqual(['renameCraft', 'saveCraft']);
    expect(craft.text()).toMatch(/Craft Saved Kerbal X Heavy/);
    craft.click('Open');
    expect(craft.files()).toContain('Kerbal X Heavy in editor 19 4 34.9 t');
  });

  it('does not send a name the server would not take', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Save');
    for (const [name, why] of [['', 'A craft needs a name.'], [' x', 'A name cannot begin or end with a space.'], ['x'.repeat(121), 'A name can be 120 characters at most.']] as const) {
      craft.type(name);
      expect(craft.text()).toContain(why);
      expect([craft.enabled('Save'), craft.enabled('Apply')]).toEqual([false, false]);
    }
    expect(s.sent).toEqual([]);
    expect(nameProblem('Kerbal X')).toBe('');
    expect(nameProblem('tab\there')).not.toBe('');
  });

  it('shows a refused save in the dialog, in the server\'s words, and stays open', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    s.host.world.saveCraft = () => 'there is no craft to save: the editor is empty';
    craft.click('Save');
    craft.click('Save');
    await idle(s, 'the refusal', () => craft.text().includes('There is no craft to save'));
    expect(craft.dialog()).toBe('Save craft');
    expect(document.querySelector('.csd__refusal')!.textContent).toContain('There is no craft to save: the editor is empty.');
    // Pending no more: it can be tried again.
    expect(craft.enabled('Save')).toBe(true);
    craft.click('Dismiss');
    expect(craft.text()).not.toContain('There is no craft to save');
  });

  it('has nothing to save in an empty editor', async () => {
    const s = await ready('empty');
    expect(s.stack.craft.enabled('Save')).toBe(false);
    expect(s.stack.craft.text()).toContain('Empty');
  });

  it('names an empty craft, which can be done at any time (EDIT-9)', async () => {
    const s = await ready('empty');
    const { craft } = s.stack;
    (document.querySelector<HTMLButtonElement>('.etb__cell--craft')!).click();
    await until('the dialog', () => craft.dialog() === 'Save craft');
    expect(craft.text()).toContain('An empty craft cannot be saved; Apply names it.');
    expect(craft.enabled('Save')).toBe(false);
    craft.type('Duna Lander');
    craft.click('Apply');
    await idle(s, 'the name', () => s.host.world.craft!.name === 'Duna Lander');
    expect(s.sent).toEqual(['renameCraft']);
  });
});

describe('a new craft', () => {
  it('asks first when there is a craft to replace, and starts afresh when told to', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('New');
    // The server's word: this craft was never saved.
    expect(craft.text()).toContain('Not saved yet');
    expect(craft.dialog()).toBe('New craft');
    expect(craft.text()).toContain('Start a new craft? "Kerbal X" has changes no file holds. They are lost, with its undo history.');
    expect(s.sent).not.toContain('newCraft');
    craft.click('Cancel');
    expect(s.stack.rows()).toHaveLength(4);
    craft.click('New');
    craft.click('New craft');
    await idle(s, 'the empty editor', () => s.stack.rows().length === 0);
    expect([craft.enabled('Undo'), craft.enabled('Save')]).toEqual([false, false]);
  });

  it('does not ask in an empty editor', async () => {
    const s = await ready('empty');
    s.stack.craft.click('New');
    await idle(s, 'the answer');
    expect(s.sent).toContain('newCraft');
    expect(s.stack.craft.text()).not.toContain('Start a new craft?');
  });
});

describe('the toolbar when things are not as usual', () => {
  it('holds still while an action is on its way, and shows a refusal in the server\'s words', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    s.host.world.commandDelayMs = 60;
    s.stack.click('+ STAGE');
    await until('the stage', () => s.stack.rows().length === 5);
    craft.click('Undo');
    expect(document.querySelector('.etb')?.getAttribute('aria-busy')).toBe('true');
    expect(['Redo', 'New', 'Open', 'Save', 'Launch', 'Exit', 'Place'].map((b) => craft.enabled(b))).toEqual([false, false, false, false, false, false, false]);
    // Nothing optimistic: the stage is still there until the server says.
    expect(s.stack.rows()).toHaveLength(5);
    await idle(s, 'the undo', () => s.stack.rows().length === 4);
    s.host.world.commandDelayMs = 0;

    // The file goes while its row is on screen: the server says there is none.
    craft.click('Open');
    s.host.world.craftFiles.delete('Tanker');
    craft.open('Tanker');
    ask('Open').click();
    await idle(s, 'the refusal', () => craft.text().includes('There is no craft named'));
    expect(craft.file('Tanker')).toContain('There is no craft named "Tanker".');
    expect(craft.dialog()).toBe('Open craft');
    expect(s.stack.rows()).toHaveLength(4);
  });

  it('offers nothing with no server, or while no craft is open, and says so', async () => {
    const none = await ready('none');
    expect(['Undo', 'Redo', 'New', 'Open', 'Save', 'Launch', 'Exit', 'Place'].map((b) => none.stack.craft.enabled(b))).toEqual(Array(8).fill(false));
    const offline = openMock('three-stage');
    live.push(offline);
    offline.client.disconnect();
    // With no server there is nothing the toolbar could do; it is still
    // drawn (stock's is hidden), with every button off.
    await until('the toolbar to say so', () => offline.stack.craft.text().includes('No connection to nova-server'));
    expect(['Undo', 'Redo', 'New', 'Open', 'Save', 'Launch', 'Exit', 'Place'].map((b) => offline.stack.craft.enabled(b))).toEqual(Array(8).fill(false));
    expect(offline.stack.rows()).toEqual([]);
  });
});

describe('the craft as a file (EditorCraft.unsaved)', () => {
  it('opens and starts afresh without asking when a file holds the craft, and asks again once it changes', async () => {
    const s = await ready('three-stage', { files: false });
    const { craft } = s.stack;
    expect(craft.text()).toContain('Not saved yet');
    craft.click('Save');
    craft.click('Save');
    await idle(s, 'the save', () => /Craft Saved Kerbal X/.test(craft.text()));
    s.stack.click('+ STAGE');
    await idle(s, 'the change', () => craft.text().includes('Changed since saved'));
    craft.click('New');
    expect(craft.text()).toContain('Start a new craft? "Kerbal X" has changes no file holds (since it was saved as "Kerbal X").');
    craft.click('Cancel');
    // Back to what the file holds: nothing would be lost, nothing is asked.
    craft.click('Undo');
    await idle(s, 'the undo', () => /Craft Saved Kerbal X/.test(craft.text()));
    craft.click('Open');
    craft.open('Kerbal X');
    await idle(s, 'the open', () => s.sent.includes('openCraft'));
    expect(craft.text()).not.toContain('Opening it replaces');
  });

  it('renames the craft and describes it over several lines in the save dialog, without saving (Apply)', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Save');
    expect(craft.enabled('Apply')).toBe(false);
    craft.type('Kerbal Y');
    craft.describe('Line one.\nLine two.');
    craft.click('Apply');
    await idle(s, 'the name and description', () => s.host.world.craft!.name === 'Kerbal Y' && s.host.world.craft!.description === 'Line one.\nLine two.');
    expect(craft.dialog()).toBe('');
    expect(s.sent).toEqual(['setCraftDescription', 'renameCraft']);
    expect(s.host.world.craftFiles.has('Kerbal Y')).toBe(false);
    expect(craft.text()).toContain('Kerbal Y');
    // Opened again, it starts from the craft's own.
    craft.click('Save');
    expect(document.querySelector<HTMLTextAreaElement>('.csd textarea')!.value).toBe('Line one.\nLine two.');
    craft.describe('x'.repeat(2001));
    expect(craft.text()).toContain('1 characters over the 2000 a description can have.');
    expect(craft.enabled('Save')).toBe(false);
  });

  it('shows a refused rename of a file in its row, in the server\'s words, when the list changed under the click', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Open');
    craft.fileButton('Tanker', 'Rename');
    craft.typeFile('Tanker', 'Spare');
    expect(craft.fileEnabled('Tanker', 'Rename', 1)).toBe(true);
    // Another file takes the name before the click reaches the server.
    s.host.world.renameCraftFile('Relay 1', 'Spare');
    craft.fileButton('Tanker', 'Rename', 1);
    await idle(s, 'the refusal', () => craft.file('Tanker').includes('There is already'));
    expect(craft.file('Tanker')).toContain('There is already a craft named "Spare".');
    expect(s.host.world.craftFiles.has('Tanker')).toBe(true);
  });

  it('deletes a file only when asked twice; a delete whose file has gone is said under the list', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Open');
    craft.fileButton('Tanker', 'Delete');
    expect(craft.file('Tanker')).toContain('Delete the saved craft "Tanker"? It cannot be undone. The craft in the editor is not touched.');
    expect(s.sent).not.toContain('deleteCraftFile');
    craft.fileButton('Tanker', 'Delete', 1);
    await idle(s, 'the delete', () => !s.host.world.craftFiles.has('Tanker'));
    expect(craft.files().some((f) => f.startsWith('Tanker'))).toBe(false);
    craft.fileButton('Relay 1', 'Delete');
    s.host.world.deleteCraftFile('Relay 1');
    craft.fileButton('Relay 1', 'Delete', 1);
    await idle(s, 'the refusal', () => craft.text().includes('It changed before the command arrived.'));
    expect(craft.files().some((f) => f.startsWith('Relay 1'))).toBe(false);
  });
});
