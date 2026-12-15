// What a test does to the staging stack and what it reads back, through
// the DOM only: the keys a player presses and the rows a player sees.

import { flushSync, mount, unmount } from 'svelte';
import type { TopicClient } from '@nova/topic-client/core';
import { setNovaClient } from '@nova/topic-client/svelte';
import StackHost from './StackHost.svelte';
import { tanksDriver, type Tanks } from '../../components/editor/test/tanks-driver';

export async function until(what: string, cond: () => boolean, timeoutMs = 10_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    flushSync();
    if (cond()) return;
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 5));
  }
}

export interface Stack {
  /** The stages as drawn, top (last to fire) first: "3: TD-25 Decoupler ×4 | LV-T45 Engine". */
  rows(): string[];
  /** The same in firing order, without the ordinals. */
  firing(): string[][];
  unstaged(): string[];
  text(selector: string): string;
  /** Everything the stack says, on one line. */
  all(): string;
  busy(): boolean;
  /** Focus the row or stage handle whose text starts with `label`
   *  ("LV-T45 Engine ×4"; "stage 2" for a handle). */
  focus(label: string): void;
  /** Press keys on whatever has the keyboard. */
  press(...keys: string[]): void;
  click(label: string, within?: string): void;
  /** Wait for the stack to hold still after a command, then for `cond`. */
  settled(what: string, cond?: () => boolean): Promise<void>;
  highlighted: number[][];
  /** The editor's Tanks section beside the stack (the old TanksView). */
  tanks: Tanks;
  /** A part right-clicked in the scene (the PAW pulse EditorHud passes on). */
  focusPart(id: number): void;
  /** The craft bar: undo, redo, new, open, save. */
  craft: CraftBarDriver;
  destroy(): void;
}

/** The craft bar and the craft browser under it. */
export interface CraftBarDriver {
  /** Everything the bar and its open panel say. */
  text(): string;
  /** Whether a button of the bar (or its panel) can be pressed. */
  enabled(label: string): boolean;
  click(label: string): void;
  /** The browser's rows: "Kerbal X in editor 19 4 8.63 t". */
  files(): string[];
  /** Press Open on a file's row. */
  open(file: string): void;
  /** Type into the name field (save as) or the filter. */
  type(text: string): void;
  /** Type into the description's text area. */
  describe(text: string): void;
  /** Everything a saved craft's row says (and what opened under it). */
  file(name: string): string;
  /** Press a button in a saved craft's row ("Rename", "Delete", and the
   *  answers under it); the second "Delete" is the confirmation. */
  fileButton(name: string, label: string, nth?: number): void;
  /** Type into the field open in a saved craft's row. */
  typeFile(name: string, text: string): void;
  /** Whether a button in a saved craft's row can be pressed. */
  fileEnabled(name: string, label: string, nth?: number): boolean;
}

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();

export function mountStack(client: TopicClient): Stack {
  setNovaClient(client);
  const target = document.createElement('div');
  document.body.appendChild(target);
  const highlighted: number[][] = [];
  const app = mount(StackHost, { target, props: { onhighlight: (p: number[]) => highlighted.push(p) } });
  const q = <T extends Element = HTMLElement>(sel: string): T[] => [...target.querySelectorAll<T>(sel)];
  const partText = (el: Element): string => clean(el.textContent);
  const stageRows = (): { ordinal: string; parts: string[]; el: HTMLElement }[] =>
    q('.stk__stage').map((el) => ({
      ordinal: clean(el.querySelector('.stk__handle')?.textContent),
      parts: [...el.querySelectorAll('.stk__part, .stk__empty > span')].map(partText),
      el,
    }));

  const tanks = tanksDriver(() => target);

  const bar = (): HTMLElement => target.querySelector<HTMLElement>('.cb')!;
  const barButton = (label: string): HTMLButtonElement | undefined =>
    [...(bar()?.querySelectorAll<HTMLButtonElement>('button') ?? [])].find((b) => clean(b.textContent) === label);
  const fileRow = (name: string): HTMLElement => {
    const el = q('.cf__item').find((r) => clean(r.querySelector('.cf__name')?.textContent).replace(/ in editor$/, '') === name);
    if (!el) throw new Error(`no saved craft row ${JSON.stringify(name)}: ${craft.files().join(' / ')}`);
    return el;
  };
  const fileButtons = (name: string, label: string): HTMLButtonElement[] =>
    [...fileRow(name).querySelectorAll<HTMLButtonElement>('button')].filter((b) => clean(b.textContent) === label);
  const craft: CraftBarDriver = {
    text: () => clean(bar()?.textContent),
    enabled: (label) => !!barButton(label) && !barButton(label)!.disabled,
    click(label) {
      const b = barButton(label);
      if (!b || b.disabled) throw new Error(`the craft bar has no enabled button reading ${JSON.stringify(label)}: ${craft.text()}`);
      b.click();
      flushSync();
    },
    files: () => q('.cf__file').map((r) => clean([...r.children].filter((c) => c.tagName !== 'BUTTON').map((c) => c.textContent).join(' '))),
    open(file) {
      const row = q('.cf__file').find((r) => clean(r.querySelector('.cf__name')?.textContent).startsWith(file));
      const b = row?.querySelector<HTMLButtonElement>('button');
      if (!b || b.disabled) throw new Error(`no saved craft ${JSON.stringify(file)} can be opened: ${craft.files().join(' / ')}`);
      b.click();
      flushSync();
    },
    type(text) {
      const input = bar().querySelector<HTMLInputElement>('.tf__input');
      if (!input) throw new Error('the craft bar has no field to type in');
      input.value = text;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      flushSync();
    },
    describe(text) {
      const area = bar().querySelector<HTMLTextAreaElement>('.cb__text');
      if (!area) throw new Error('the craft bar has no description open');
      area.value = text;
      area.dispatchEvent(new Event('input', { bubbles: true }));
      flushSync();
    },
    file: (name) => clean(fileRow(name).textContent),
    fileButton(name, label, nth = 0) {
      const b = fileButtons(name, label)[nth];
      if (!b || b.disabled) throw new Error(`the row of ${name} has no enabled ${JSON.stringify(label)} (${nth}): ${craft.file(name)}`);
      b.click();
      flushSync();
    },
    typeFile(name, text) {
      const input = fileRow(name).querySelector<HTMLInputElement>('.tf__input');
      if (!input) throw new Error(`the row of ${name} has no field open`);
      input.value = text;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      flushSync();
    },
    fileEnabled: (name, label, nth = 0) => {
      const b = fileButtons(name, label)[nth];
      return !!b && !b.disabled;
    },
  };

  const stack: Stack = {
    rows: () => stageRows().map((r) => `${r.ordinal}: ${r.parts.join(' | ')}`),
    firing: () => stageRows().reverse().map((r) => r.parts),
    unstaged: () => q('.stk__un .stk__part').map(partText),
    text: (selector) => clean(target.querySelector(selector)?.textContent),
    all: () => clean(target.textContent),
    busy: () => target.querySelector('.stk')?.getAttribute('aria-busy') === 'true',
    focus(label) {
      const handle = /^stage (\d+)$/.exec(label);
      const el = handle
        ? q('.stk__handle').find((h) => clean(h.textContent) === handle[1])
        : q('.stk__part').find((p) => partText(p).startsWith(label))?.querySelector<HTMLElement>('.stk__item');
      if (!el) throw new Error(`nothing in the stack reads ${JSON.stringify(label)}: ${stack.all()}`);
      el.focus();
      flushSync();
    },
    press(...keys) {
      for (const key of keys) {
        const el = document.activeElement;
        if (!el || !target.contains(el)) throw new Error(`the stack does not have the keyboard for ${key}`);
        el.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
        flushSync();
      }
    },
    click(label, within = '.stk') {
      const el = q<HTMLButtonElement>(`${within} button`).find((b) => clean(b.textContent) === label && !b.disabled);
      if (!el) throw new Error(`no enabled button reads ${JSON.stringify(label)} in ${within}`);
      el.click();
      flushSync();
    },
    async settled(what, cond = () => true) {
      await until(what, () => !stack.busy() && cond());
    },
    highlighted,
    tanks,
    focusPart: (id) => (app as unknown as { focusPart(id: string): void }).focusPart(String(id)),
    craft,
    destroy() {
      void unmount(app);
      target.remove();
    },
  };
  return stack;
}
