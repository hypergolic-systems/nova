// @vitest-environment happy-dom
// Nova's editor toolbar, in place of stock's: each of its buttons is one
// command to nova-server (EditorAction, or the craft document's own), and
// nothing goes to the game through Dragonglass; what it lights is what KSP
// says its editor shows (`NovaEditorState`), not what was pressed.
//
// The topic channel is the in-memory mock. The editor's state is given to
// the toolbar as EditorHud gives it from the Dragonglass topic.

import { EditorActionKind, EditorTool } from '@nova/topic-client/proto';
import { afterEach, describe, expect, it } from 'vitest';
import { until } from '../../staging/test/driver';
import { readyMock, type MockSession } from '../../staging/test/mock';
import { decodeEditorState } from './editor-state';
import toolbarSource from './EditorToolbar.svelte?raw';
import toolsSource from './EditorToolsBar.svelte?raw';
import actionsSource from './editor-actions.svelte.ts?raw';
import openSource from '../craft/OpenCraftDialog.svelte?raw';
import saveSource from '../craft/SaveCraftDialog.svelte?raw';
import chipSource from '../common/Chip.svelte?raw';
import modalSource from '../Modal.svelte?raw';
import launchSource from '../launch/LaunchDialog.svelte?raw';

let live: MockSession[] = [];
afterEach(() => {
  for (const s of live) s.stop();
  live = [];
});

async function ready(fixture = 'three-stage', opts: { files?: boolean | 'launch' } = {}): Promise<MockSession> {
  const s = await readyMock(fixture, opts);
  live.push(s);
  return s;
}

/** The toolbar across the top, and the tools bar across the bottom. */
const bar = (): HTMLElement => document.querySelector<HTMLElement>('.etb')!;
const tools = (): HTMLElement => document.querySelector<HTMLElement>('.ebb')!;
const labels = (el: HTMLElement): string[] => [...el.querySelectorAll('button')].map((b) => b.getAttribute('aria-label')!);
const button = (label: string): HTMLButtonElement => {
  const b = [...document.querySelectorAll<HTMLButtonElement>('.etb button, .ebb button')].find((x) => x.getAttribute('aria-label') === label);
  if (!b) throw new Error(`no button ${label} on either bar: ${bar().textContent} / ${tools().textContent}`);
  return b;
};
const idle = (what: string, cond: () => boolean = () => true) =>
  until(what, () => bar().getAttribute('aria-busy') !== 'true' && tools().getAttribute('aria-busy') !== 'true' && cond());
const lit = (): string[] => [...document.querySelectorAll<HTMLButtonElement>('.etb button[aria-pressed=true], .ebb button[aria-pressed=true]')].map((b) => b.getAttribute('aria-label')!);
const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();


describe('each button of the toolbar', () => {
  it('has the craft, its history, its files, launch and exit across the top, and the tools, symmetry and alignment across the bottom', async () => {
    await ready();
    expect(labels(bar()).slice(1)).toEqual(['Undo', 'Redo', 'New', 'Open', 'Save', 'Launch', 'Exit']);
    expect(labels(tools())).toEqual(['Place', 'Offset', 'Rotate', 'Root', 'Fewer', 'More', 'Symmetry method', 'Snap', 'Coordinate space']);
  });

  it('sends its command to nova-server once', async () => {
    const s = await ready();
    s.stack.editorState([0, 1, 0, 0, 1, null]);
    await until('the state', () => lit().includes('Place'));
    const presses: [string, EditorActionKind, number][] = [
      ['Offset', EditorActionKind.TOOL, EditorTool.OFFSET],
      ['Rotate', EditorActionKind.TOOL, EditorTool.ROTATE],
      ['Root', EditorActionKind.TOOL, EditorTool.ROOT],
      ['Place', EditorActionKind.TOOL, EditorTool.PLACE],
      ['More', EditorActionKind.SYMMETRY, 0],
      ['Fewer', EditorActionKind.SYMMETRY, 1],
      ['Symmetry method', EditorActionKind.SYMMETRY_METHOD, 0],
      ['Snap', EditorActionKind.ANGLE_SNAP, 0],
      ['Coordinate space', EditorActionKind.COORDINATE_SPACE, 0],
    ];
    for (const [label] of presses) {
      button(label).click();
      await idle(`the answer to ${label}`);
    }
    expect(s.host.world.editorActions).toEqual(presses.map(([, kind, arg]) => ({ kind, arg })));
    expect(s.sent).toEqual(presses.map(() => 'editorAction'));
  });

  it('asks before leaving a craft no file holds, and sends Exit once when told to', async () => {
    const s = await ready();
    button('Exit').click();
    expect(s.sent).toEqual([]);
    await until('the question', () => document.querySelector('.md__panel') !== null);
    const dialog = document.querySelector('.md__panel')!;
    expect(clean(dialog.textContent)).toContain('Leave the editor? "Kerbal X" has changes no file holds. They are lost: the editor starts a new craft next time.');
    [...dialog.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.getAttribute('aria-label') === 'Leave')!.click();
    await idle('the exit', () => document.querySelector('.md__panel') === null);
    expect(s.host.world.editorActions).toEqual([{ kind: EditorActionKind.EXIT, arg: 0 }]);
  });

  it('leaves at once when nothing would be lost', async () => {
    const s = await ready('empty');
    button('Exit').click();
    await idle('the exit', () => s.host.world.editorActions.length === 1);
    expect(s.host.world.editorActions).toEqual([{ kind: EditorActionKind.EXIT, arg: 0 }]);
  });

  it('cannot send anything through Dragonglass: nothing it is drawn with imports it', () => {
    for (const source of [toolbarSource, toolsSource, actionsSource, openSource, saveSource, chipSource, modalSource, launchSource]) {
      expect(source).not.toMatch(/from '@dragonglass\//);
    }
  });
});

describe('what the toolbar lights', () => {
  it('is what KSP says its editor shows: the tool, the symmetry, the snap and the axes', async () => {
    const s = await ready();
    // Nothing from KSP yet (a browser, or before the first frame).
    expect(lit()).toEqual([]);
    expect(clean(tools().querySelector('.ebb__readout')?.textContent)).toBe('—');
    s.stack.editorState([2, 4, 0, 1, 2, null]);
    await until('the frame', () => lit().length > 0);
    expect(lit()).toEqual(['Rotate', 'Snap']);
    expect(clean(tools().querySelector('.ebb__readout')?.textContent)).toBe('×4');
    expect(clean(button('Symmetry method').textContent)).toBe('Radial');
    expect(clean(button('Coordinate space').textContent)).toBe('Abs');
    s.stack.editorState([0, 2, 1, 0, 0, null]);
    await until('the next frame', () => lit().includes('Place'));
    expect(lit()).toEqual(['Place']);
    expect(clean(button('Symmetry method').textContent)).toBe('Mirror');
    // No gizmo and mirror symmetry: no axes to set.
    expect(button('Coordinate space').disabled).toBe(true);
    // Pressing a tool lights nothing by itself: KSP has not said so.
    button('Offset').click();
    await idle('the answer');
    expect(lit()).toEqual(['Place']);
  });

  it('reads the wire as the mod writes it, and nothing that is not of its shape', () => {
    expect(decodeEditorState([3, 8, 1, 1, 1, null])).toEqual({ tool: 'root', symmetry: 8, method: 'mirror', snap: true, space: 'local', held: null });
    expect(decodeEditorState(null)).toBeNull();
    expect(decodeEditorState([0, 1])).toBeNull();
    expect(decodeEditorState(['a', 1, 0, 0, 0, null])).toBeNull();
  });

  it('says which part is held, by its KSP name, and nothing of a frame without it', () => {
    expect(decodeEditorState([0, 1, 0, 1, 0, 'fuelTank'])?.held).toBe('fuelTank');
    expect(decodeEditorState([0, 1, 0, 1, 0, null])?.held).toBeNull();
    // The frame of five elements is gone: no compatibility.
    expect(decodeEditorState([0, 1, 0, 1, 0])).toBeNull();
    expect(decodeEditorState([0, 1, 0, 1, 0, 7])).toBeNull();
  });
});

describe('a tool the server refuses', () => {
  it('is said above the tools bar, not under the toolbar', async () => {
    const s = await ready();
    // The game has left the editor, and the page has not heard yet.
    const craft = s.host.world.craft;
    s.host.world.craft = undefined;
    button('Offset').click();
    await idle('the refusal', () => document.querySelector('.ebb__refusal') !== null);
    expect(clean(document.querySelector('.ebb__refusal')!.textContent).toLowerCase()).toContain('the game is not in the editor');
    s.host.world.craft = craft;
    expect(document.querySelector('.etb__refusal')).toBeNull();
  });
});

describe('LAUNCH', () => {
  /** The Launch dialog, when it is open. */
  const dialog = (): HTMLElement | null => document.querySelector<HTMLElement>('[role=dialog][aria-label=Launch]');
  const inDialog = (label: string): HTMLButtonElement => {
    const b = [...dialog()!.querySelectorAll<HTMLButtonElement>('button')].find((x) => x.getAttribute('aria-label') === label);
    if (!b) throw new Error(`no button ${label} in the Launch dialog: ${dialog()!.textContent}`);
    return b;
  };

  it('opens the Launch dialog on the open document, and sends KSP nothing', async () => {
    const s = await ready();
    expect(button('Launch').disabled).toBe(false);
    button('Launch').click();
    await until('the dialog', () => dialog() !== null && s.host.world.launchDraft !== undefined);
    expect(s.host.world.launchDraft).toEqual({ launcher: '', payloads: [], name: '', crew: [], setCrew: false });
    expect(clean(dialog()!.textContent)).toContain('has no Payload part: it is launched as it is.');
    expect(s.host.world.editorActions).toEqual([]);
  });

  it('launches the document with the payload chosen for its slot, and closes', async () => {
    const s = await ready('launcher', { files: 'launch' });
    button('Launch').click();
    await until('the slot and its choices', () => (dialog()?.querySelector<HTMLSelectElement>('select[aria-label="Payload 1"]')?.options.length ?? 0) > 1);
    const pick = dialog()!.querySelector<HTMLSelectElement>('select[aria-label="Payload 1"]')!;
    expect([...pick.options].map((o) => o.value)).toEqual(['', 'Mun Lander II']);
    expect(inDialog('Launch mission').disabled).toBe(true);
    expect(clean(dialog()!.textContent)).toContain('Payload 1 has no craft');
    pick.value = 'Mun Lander II';
    pick.dispatchEvent(new Event('change', { bubbles: true }));
    await until('launchable', () => !inDialog('Launch mission').disabled);
    expect(dialog()!.querySelector<HTMLInputElement>('input[aria-label="Mission name"]')!.placeholder).toBe('Mun Lander II on Kerbal X');
    inDialog('Launch mission').click();
    await until('the dialog to close', () => dialog() === null);
    expect(s.host.world.launched).toEqual([expect.objectContaining({ launcher: '', payloads: ['Mun Lander II'] })]);
    expect(s.sent.filter((c) => c === 'launchMission')).toHaveLength(1);
  });

  it('says a refusal in the dialog in the server\'s words, and stays open', async () => {
    const s = await ready();
    button('Launch').click();
    await until('launchable', () => dialog() !== null && !inDialog('Launch mission').disabled);
    s.host.world.craft!.problem = () => 'TT-38K Radial Decoupler does nothing when staged';
    inDialog('Launch mission').click();
    await until('the refusal', () => dialog()!.querySelector('[role=alert]') !== null);
    expect(clean(dialog()!.querySelector('[role=alert]')!.textContent)).toBe('The craft cannot be launched: TT-38K Radial Decoupler does nothing when staged.');
    expect(s.host.world.launched).toEqual([]);
    expect(document.querySelector('.etb__refusal')).toBeNull();
  });

  it('cannot be asked for while the craft says why it cannot launch', async () => {
    await ready('empty');
    expect(button('Launch').disabled).toBe(true);
  });
});
