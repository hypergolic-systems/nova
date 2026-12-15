// @vitest-environment happy-dom
// The craft bar and the craft browser as a player meets them, on the
// in-memory mock of the topic channel: undo and redo, new, open, save and
// save as, and every state each can be in.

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
  until(what, () => document.querySelector('.cb')?.getAttribute('aria-busy') !== 'true' && cond());

describe('undo and redo', () => {
  it('are offered only when the server\'s history has a step that way', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    expect([craft.enabled('Undo'), craft.enabled('Redo')]).toEqual([false, false]);
    // A change to the craft is a step to undo.
    s.stack.click('Add stage');
    await idle(s, 'the stage', () => s.stack.rows().length === 5);
    await until('undo to be offered', () => craft.enabled('Undo'));
    expect(craft.enabled('Redo')).toBe(false);
  });

  it('step the server\'s document back and forward: a staging change, then a loadout', async () => {
    const s = await ready('three-stage');
    const { craft, tanks } = s.stack;
    const before = s.stack.rows();
    s.stack.click('Add stage');
    await until('the stage', () => s.stack.rows().length === 5);
    tanks.open('CT-2');
    tanks.resize('CT-2', 'LOX', 500);
    await until('the loadout', () => !tanks.busy('CT-2') && tanks.slices('CT-2')[1] === 'LOX 500 MLI');

    craft.click('Undo');
    await idle(s, 'the loadout back', () => tanks.slices('CT-2')[1] === 'LOX 760 MLI');
    expect(s.stack.rows()).toHaveLength(5);
    craft.click('Undo');
    await idle(s, 'the stage gone', () => s.stack.rows().length === 4);
    expect(s.stack.rows()).toEqual(before);
    expect([craft.enabled('Undo'), craft.enabled('Redo')]).toEqual([false, true]);

    craft.click('Redo');
    await idle(s, 'the stage again', () => s.stack.rows().length === 5);
    craft.click('Redo');
    await idle(s, 'the loadout again', () => tanks.slices('CT-2')[1] === 'LOX 500 MLI');
    expect([craft.enabled('Undo'), craft.enabled('Redo')]).toEqual([true, false]);
    expect(s.sent.filter((c) => c === 'undoCraft' || c === 'redoCraft')).toEqual(['undoCraft', 'undoCraft', 'redoCraft', 'redoCraft']);
  });
});

describe('the craft browser', () => {
  it('lists the saved crafts with their parts, stages and mass as launched, then dry mass and when saved, and marks the file of the craft in the editor', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Open');
    expect(craft.text()).toContain('Open a craft');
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
    // The row's own Open is the question; the filled one is the answer.
    const yes = [...document.querySelectorAll<HTMLButtonElement>('.cf__ask button')].find((b) => b.textContent?.trim() === 'Open')!;
    yes.click();
    await idle(s, 'the tanker', () => s.stack.tanks.rows().length === 7);
    expect(s.sent.filter((c) => c === 'openCraft')).toHaveLength(1);
    expect(s.stack.tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH2 + LOX 100%');
    // The browser closed itself, and the history started afresh.
    expect(craft.files()).toEqual([]);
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
    const files = ['Duna Relay 1', 'Duna Lander', 'Mun Relay', 'Kerbal X'].map((name) => ({ name, parts: 1, stages: 1, dryMass: 1, loadedMass: 1, description: '', savedAt: 0 }));
    expect(filterFiles(files, '').map((f) => f.name)).toHaveLength(4);
    expect(filterFiles(files, 'relay').map((f) => f.name)).toEqual(['Duna Relay 1', 'Mun Relay']);
    expect(filterFiles(files, 'RELAY duna').map((f) => f.name)).toEqual(['Duna Relay 1']);
    expect(filterFiles(files, 'x y')).toEqual([]);
  });
});

describe('saving', () => {
  it('saves under the craft\'s own name and says what the server wrote', async () => {
    const s = await ready('unstaged', { files: false });
    const { craft } = s.stack;
    craft.click('Save');
    await idle(s, 'the save', () => craft.text().includes('Saved as'));
    expect(craft.text()).toContain('Saved as "Kerbal X".');
    craft.click('Open');
    expect(craft.files()).toEqual(['Kerbal X in editor 19 3 34.9 t']);
  });

  it('saves a copy under another name, typed, and warns when the name is taken', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Save as');
    // The field starts at the craft's own name, which is a saved craft.
    expect(document.querySelector<HTMLInputElement>('.cb .tf__input')!.value).toBe('Kerbal X');
    expect(craft.text()).toContain('Replaces the saved craft of that name.');
    craft.type('Kerbal X Heavy');
    expect(craft.text()).toContain('A new craft file. The craft in the editor keeps its name.');
    const save = [...document.querySelectorAll<HTMLButtonElement>('.cb__saveas button')].find((b) => b.textContent?.trim() === 'Save')!;
    save.click();
    await idle(s, 'the save', () => craft.text().includes('Saved as'));
    expect(craft.text()).toContain('Saved as "Kerbal X Heavy".');
    expect(s.host.world.craftFiles.has('Kerbal X Heavy')).toBe(true);
    craft.click('Open');
    // Saved as that name: that file is now the craft's.
    expect(craft.files()).toContain('Kerbal X Heavy in editor 19 4 34.9 t');
  });

  it('does not send a name the server would not take', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Save as');
    for (const [name, why] of [['', 'A craft needs a name.'], [' x', 'A name cannot begin or end with a space.'], ['x'.repeat(121), 'A name can be 120 characters at most.']] as const) {
      craft.type(name);
      expect(craft.text()).toContain(why);
      expect(document.querySelector<HTMLButtonElement>('.cb__saveas .b--primary')!.disabled).toBe(true);
    }
    expect(s.sent).not.toContain('saveCraft');
    expect(nameProblem('Kerbal X')).toBe('');
    expect(nameProblem('tab\there')).not.toBe('');
  });

  it('has nothing to save in an empty editor', async () => {
    const s = await ready('empty');
    expect([s.stack.craft.enabled('Save'), s.stack.craft.enabled('Save as')]).toEqual([false, false]);
  });
});

describe('a new craft', () => {
  it('asks first when there is a craft to replace, and starts afresh when told to', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('New');
    // The server's word: this craft was never saved.
    expect(craft.text()).toContain('Not saved yet.');
    expect(craft.text()).toContain('Start a new craft? "Kerbal X" has changes no file holds. They are lost, with its undo history.');
    expect(s.sent).not.toContain('newCraft');
    craft.click('Cancel');
    expect(s.stack.rows()).toHaveLength(4);
    craft.click('New');
    craft.click('New craft');
    await idle(s, 'the empty editor', () => s.stack.rows().length === 0);
    expect(s.stack.all()).toContain('No parts yet.');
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

describe('the bar when things are not as usual', () => {
  it('holds still while an action is on its way, and shows a refusal in the server\'s words', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    s.host.world.commandDelayMs = 60;
    s.stack.click('Add stage');
    await until('the stage', () => s.stack.rows().length === 5);
    craft.click('Undo');
    expect(document.querySelector('.cb')?.getAttribute('aria-busy')).toBe('true');
    expect(['Redo', 'New', 'Open', 'Save', 'Save as'].map((b) => craft.enabled(b))).toEqual([false, false, false, false, false]);
    // Nothing optimistic: the stage is still there until the server says.
    expect(s.stack.rows()).toHaveLength(5);
    await idle(s, 'the undo', () => s.stack.rows().length === 4);
    s.host.world.commandDelayMs = 0;

    // The file goes while its row is on screen: the server says there is none.
    craft.click('Open');
    s.host.world.craftFiles.delete('Tanker');
    craft.open('Tanker');
    [...document.querySelectorAll<HTMLButtonElement>('.cf__ask button')].find((b) => b.textContent?.trim() === 'Open')!.click();
    await idle(s, 'the refusal', () => craft.text().includes('Not done.'));
    expect(craft.text()).toContain('Not done. There is no craft named "Tanker".');
    expect(s.stack.rows()).toHaveLength(4);
    craft.click('Dismiss');
    expect(craft.text()).not.toContain('Not done.');
  });

  it('is not shown with no server, and offers nothing while no craft is open', async () => {
    const none = await ready('none');
    expect(['Undo', 'Redo', 'New', 'Open', 'Save', 'Save as'].map((b) => none.stack.craft.enabled(b))).toEqual(Array(6).fill(false));
    const offline = openMock('three-stage');
    live.push(offline);
    offline.client.disconnect();
    // With no server there is nothing the bar could do: it is not drawn.
    await until('the bar to go', () => offline.stack.all().includes('no server address is known'));
    expect(offline.stack.all()).not.toContain('Undo');
  });
});

describe('the craft as a file (EditorCraft.unsaved)', () => {
  it('opens and starts afresh without asking when a file holds the craft, and asks again once it changes', async () => {
    const s = await ready('three-stage', { files: false });
    const { craft } = s.stack;
    expect(craft.text()).toContain('Not saved yet.');
    craft.click('Save');
    await idle(s, 'the save', () => craft.text().includes('Saved as "Kerbal X".'));
    s.stack.click('Add stage');
    await idle(s, 'the change', () => craft.text().includes('Changed since saved as "Kerbal X".'));
    craft.click('New');
    expect(craft.text()).toContain('Start a new craft? "Kerbal X" has changes no file holds (since it was saved as "Kerbal X").');
    craft.click('Cancel');
    // Back to what the file holds: nothing would be lost, nothing is asked.
    craft.click('Undo');
    await idle(s, 'the undo', () => craft.text().includes('Saved as "Kerbal X".'));
    craft.click('Open');
    craft.open('Kerbal X');
    await idle(s, 'the open', () => s.sent.includes('openCraft'));
    expect(craft.text()).not.toContain('Opening it replaces');
  });

  it('renames the craft and describes it in place, over several lines', async () => {
    const s = await ready('three-stage');
    const { craft } = s.stack;
    craft.click('Rename');
    expect(craft.enabled('Rename')).toBe(true);
    craft.type('Kerbal Y');
    [...document.querySelectorAll<HTMLButtonElement>('.cb__saveas button')].find((b) => b.textContent?.trim() === 'Rename')!.click();
    await idle(s, 'the name', () => s.host.world.craft!.name === 'Kerbal Y');
    craft.click('Describe');
    craft.describe('Line one.\nLine two.');
    craft.click('Set');
    await idle(s, 'the description', () => s.host.world.craft!.description === 'Line one.\nLine two.');
    expect(document.querySelector('.cb__desc')!.textContent).toBe('Line one.\nLine two.');
    expect(craft.enabled('Edit description')).toBe(true);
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
    await idle(s, 'the refusal', () => craft.file('Tanker').includes('Not done'));
    expect(craft.file('Tanker')).toContain('Not done. There is already a craft named "Spare".');
    expect(s.host.world.craftFiles.has('Tanker')).toBe(true);
  });

  it('deletes a file only when asked twice; a delete whose file has gone is said under the bar', async () => {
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
    await idle(s, 'the refusal', () => craft.text().includes('Not done'));
    expect(craft.files().some((f) => f.startsWith('Relay 1'))).toBe(false);
  });
});
