// @vitest-environment happy-dom
// Nova's parts browser in the editor: tiles from the server's catalogue,
// a click on one is an EditorAction to nova-server (a pick, or with
// something held a throw-away), and pointing at one asks KSP's side, over
// Dragonglass, for the turning part: once per part, after the pointer has
// rested, and a stop when it leaves the browser.
//
// The topic channel is the in-memory mock; Dragonglass is a stand-in that
// records what is sent and publishes what a test gives it.

import { flushSync, mount, unmount } from 'svelte';
import { setNovaClient } from '@nova/topic-client/svelte';
import { EditorActionKind } from '@nova/topic-client/proto';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { until } from '../../../staging/test/driver';
import { mockClient } from '../../../staging/test/mock';
import { EDITOR_STATE_TOPIC } from '../editor-state';
import { PART_ICONS_TOPIC, PART_PREVIEW_TOPIC } from './pictures';
import PartsBrowser from './PartsBrowser.svelte';

const dg = vi.hoisted(() => {
  const subs = new Map<string, Set<(frame: unknown) => void>>();
  const last = new Map<string, unknown>();
  const sent: { topic: string; op: string; args: unknown[] }[] = [];
  const ksp = {
    subscribe(t: { name: string }, cb: (frame: unknown) => void) {
      let set = subs.get(t.name);
      if (!set) subs.set(t.name, (set = new Set()));
      set.add(cb);
      if (last.has(t.name)) cb(last.get(t.name));
      return () => set!.delete(cb);
    },
    send(t: { name: string }, op: string, ...args: unknown[]) {
      sent.push({ topic: t.name, op, args });
    },
  };
  return {
    ksp,
    sent,
    publish(name: string, frame: unknown) {
      last.set(name, frame);
      for (const cb of subs.get(name) ?? []) cb(frame);
    },
    reset() {
      subs.clear();
      last.clear();
      sent.length = 0;
    },
  };
});
vi.mock('@dragonglass/telemetry/svelte', () => ({ getKsp: () => dg.ksp }));

let teardown: (() => void)[] = [];
afterEach(() => {
  for (const t of teardown.reverse()) t();
  teardown = [];
  dg.reset();
});

async function open() {
  const m = mockClient('three-stage');
  setNovaClient(m.client);
  const target = document.createElement('div');
  document.body.appendChild(target);
  const app = mount(PartsBrowser, { target, props: {} });
  let mounted = true;
  const close = () => {
    if (mounted) unmount(app);
    mounted = false;
  };
  teardown.push(() => {
    close();
    target.remove();
    m.client.destroy();
  });
  await until('the tiles', () => target.querySelectorAll('[data-part]').length > 0);
  return { ...m, target, close };
}

const tiles = (root: Element): HTMLElement[] => [...root.querySelectorAll<HTMLElement>('[data-part]')];
const tile = (root: Element, name: string): HTMLElement => {
  const el = root.querySelector<HTMLElement>(`[data-part="${name}"]`);
  if (!el) throw new Error(`no tile for ${name}: ${tiles(root).map((t) => t.dataset.part).join(', ')}`);
  return el;
};
const categories = (root: Element): HTMLButtonElement[] => [...root.querySelectorAll<HTMLButtonElement>('[data-category]')];
const previews = () => dg.sent.filter((s) => s.topic === PART_PREVIEW_TOPIC);
const pointer = (el: Element, type: string) => {
  el.dispatchEvent(new PointerEvent(type, { bubbles: type !== 'pointerenter' && type !== 'pointerleave' }));
  flushSync();
};
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

describe('the parts browser', () => {
  it('draws a placeholder for every tile when KSP has sent no pictures', async () => {
    const { target } = await open();
    // The icons topic never publishes (a browser, headless KSP): every
    // category's every tile is drawn with the placeholder.
    let seen = 0;
    for (const c of categories(target)) {
      c.click();
      flushSync();
      for (const t of tiles(target)) {
        expect(t.querySelector('img')).toBeNull();
        expect(t.querySelector('.ptile__placeholder')).not.toBeNull();
        seen++;
      }
    }
    expect(seen).toBeGreaterThan(20);
  });

  it('draws the picture KSP sent, and the placeholder for a part it has none of', async () => {
    const { target } = await open();
    dg.publish(PART_ICONS_TOPIC, { probe: 'AAAA' });
    flushSync();
    expect(tile(target, 'probe').querySelector('img')?.getAttribute('src')).toBe('data:image/png;base64,AAAA');
    expect(tile(target, 'wheel').querySelector('img')).toBeNull();
  });

  it('picks the part of a tile clicked with nothing held', async () => {
    const { target, host, sent } = await open();
    tile(target, 'probe').click();
    await until('the pick', () => host.world.editorActions.length === 1);
    expect(host.world.editorActions).toEqual([{ kind: EditorActionKind.PICK_PART, arg: 0, part: 'probe' }]);
    expect(sent).toEqual(['editorAction']);
  });

  it('throws the held part away on a click on a tile, and picks nothing', async () => {
    const { target, host } = await open();
    dg.publish(EDITOR_STATE_TOPIC, [0, 1, 0, 1, 0, 'tank']);
    flushSync();
    tile(target, 'probe').click();
    await until('the throw-away', () => host.world.editorActions.length === 1);
    expect(host.world.editorActions).toEqual([{ kind: EditorActionKind.DISCARD_HELD, arg: 0 }]);
  });

  it("throws the held part away on a click on the browser's background, and does nothing then with nothing held", async () => {
    const { target, host, sent } = await open();
    const list = target.querySelector<HTMLElement>('.pbr__list')!;
    list.click();
    await sleep(20);
    flushSync();
    expect(sent).toEqual([]);
    dg.publish(EDITOR_STATE_TOPIC, [0, 1, 0, 1, 0, 'tank']);
    flushSync();
    list.click();
    await until('the throw-away', () => host.world.editorActions.length === 1);
    expect(host.world.editorActions).toEqual([{ kind: EditorActionKind.DISCARD_HELD, arg: 0 }]);
  });

  it('throws nothing away on a click on the search field, a category or a fold while something is held (EDIT-66)', async () => {
    const { target, host, sent } = await open();
    dg.publish(EDITOR_STATE_TOPIC, [0, 1, 0, 1, 0, 'tank']);
    flushSync();
    target.querySelector<HTMLInputElement>('input[type=search]')!.click();
    for (const c of categories(target)) c.click();
    flushSync();
    const fold = target.querySelector<HTMLElement>('.pbr__list .acs__head');
    expect(fold).not.toBeNull();
    fold!.click();
    flushSync();
    await sleep(20);
    expect(sent).toEqual([]);
    expect(host.world.editorActions).toEqual([]);
    // The list's own empty background still throws it away.
    target.querySelector<HTMLElement>('.pbr__list')!.click();
    await until('the throw-away', () => host.world.editorActions.length === 1);
    expect(host.world.editorActions).toEqual([{ kind: EditorActionKind.DISCARD_HELD, arg: 0 }]);
  });

  it('asks for the turning part once the pointer rests on a tile, only for the last of quick moves', async () => {
    const { target } = await open();
    pointer(tile(target, 'probe'), 'pointerenter');
    pointer(tile(target, 'probe'), 'pointerleave');
    pointer(tile(target, 'wheel'), 'pointerenter');
    await sleep(80);
    expect(previews()).toEqual([]);
    await sleep(150);
    flushSync();
    expect(previews()).toEqual([{ topic: PART_PREVIEW_TOPIC, op: 'show', args: ['wheel'] }]);
    // The card is open on it, by title; the turning part is not mounted
    // until KSP says the stream shows it.
    const card = (): HTMLElement | null => document.querySelector<HTMLElement>('.pcard');
    expect(card()?.textContent).toContain('Small Inline Reaction Wheel');
    expect(card()?.querySelector('[data-punch-id]')).toBeNull();
    dg.publish(PART_PREVIEW_TOPIC, 'wheel');
    flushSync();
    expect(card()?.querySelector('[data-punch-id="nova-part-preview"]')).not.toBeNull();
    // Back on the same part: nothing more is asked.
    pointer(tile(target, 'wheel'), 'pointerleave');
    pointer(tile(target, 'wheel'), 'pointerenter');
    await sleep(200);
    expect(previews()).toHaveLength(1);
  });

  it('stops the turning part when the pointer leaves the browser, and closes the card', async () => {
    const { target } = await open();
    pointer(tile(target, 'probe'), 'pointerenter');
    await sleep(200);
    flushSync();
    expect(document.querySelector('.pcard')).not.toBeNull();
    pointer(tile(target, 'probe'), 'pointerleave');
    pointer(target.querySelector('.pbr')!, 'pointerleave');
    expect(previews().map((p) => p.args)).toEqual([['probe'], ['']]);
    expect(document.querySelector('.pcard')).toBeNull();
    // A tile pointed at and left before the card opened asks nothing.
    pointer(tile(target, 'wheel'), 'pointerenter');
    pointer(tile(target, 'wheel'), 'pointerleave');
    pointer(target.querySelector('.pbr')!, 'pointerleave');
    await sleep(200);
    expect(previews()).toHaveLength(2);
  });

  it('asks again for a part whose stream KSP stopped on its own while its card is open', async () => {
    const { target } = await open();
    pointer(tile(target, 'wheel'), 'pointerenter');
    await sleep(200);
    flushSync();
    dg.publish(PART_PREVIEW_TOPIC, 'wheel');
    flushSync();
    // KSP stops the stream (the topic went away, a failure there).
    dg.publish(PART_PREVIEW_TOPIC, null);
    flushSync();
    pointer(tile(target, 'wheel'), 'pointerleave');
    pointer(tile(target, 'wheel'), 'pointerenter');
    await sleep(200);
    flushSync();
    expect(previews().map((p) => p.args)).toEqual([['wheel'], ['wheel']]);
  });

  it('closes the card and stops the turning part when its part is picked (EDIT-67)', async () => {
    const { target, host } = await open();
    pointer(tile(target, 'probe'), 'pointerenter');
    await sleep(200);
    flushSync();
    expect(document.querySelector('.pcard')).not.toBeNull();
    tile(target, 'probe').click();
    await until('the pick', () => host.world.editorActions.length === 1);
    await until('the card closed', () => document.querySelector('.pcard') === null);
    expect(previews().map((p) => p.args)).toEqual([['probe'], ['']]);
  });

  it('stops the turning part when the browser goes away', async () => {
    const { target, close } = await open();
    pointer(tile(target, 'probe'), 'pointerenter');
    await sleep(200);
    flushSync();
    close();
    expect(previews().map((p) => p.args)).toEqual([['probe'], ['']]);
  });

  it('says so when the search matches nothing, and offers the parts again when it is cleared', async () => {
    const { target } = await open();
    const search = target.querySelector<HTMLInputElement>('input[type=search]')!;
    search.value = 'zzzz';
    search.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();
    expect(tiles(target)).toEqual([]);
    expect(categories(target)).toEqual([]);
    expect(target.querySelector('.pbr__empty')?.textContent).toContain('zzzz');
    search.value = 'terrier';
    search.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();
    expect(tiles(target).map((t) => t.dataset.part)).toEqual(['terrier']);
    expect(categories(target).map((c) => c.dataset.category)).toEqual(['propulsion']);
  });
});
