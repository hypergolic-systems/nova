// What a test does to the staging stack and what it reads back, through
// the DOM only: the keys a player presses and the rows a player sees.

import { flushSync, mount, unmount } from 'svelte';
import type { TopicClient } from '@nova/topic-client/core';
import { setNovaClient } from '@nova/topic-client/svelte';
import StackHost from './StackHost.svelte';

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
  /** The tank loadout editor beside the stack. */
  tanks: Tanks;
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

/** The tank loadout editor, as a player meets it. A tank is named by the
 *  start of its row: "CT-2 Cryogenic Tank", "FL-T400 Fuel Tank ×2". */
export interface Tanks {
  /** The rows: "CT-2 Cryogenic Tank ×2 LH₂ + LOX 95%". */
  rows(): string[];
  open(tank: string): void;
  /** The open tank volume's tanks: "LH₂ 1800 BAC", "LOX 760". */
  loadout(tank: string): string[];
  /** Everything the open tank's editor says. */
  text(tank: string): string;
  /** Type a capacity for a resource (by its code) and leave the field. */
  type(tank: string, code: string, litres: string): void;
  /** Press a button of the tank's editor; `code` narrows it to one tank. */
  click(tank: string, label: string, code?: string): void;
  busy(tank: string): boolean;
  /** The open tank's engine rows: "LV-909 … stage 2 CH₄ 44% + LOX 56% Load". */
  engines(tank: string): string[];
  /** Press Balance on the engine row that starts with `engine`. */
  balance(tank: string, engine: string): void;
  /** Point at an insulation tier of a tank (by its short name), as a
   *  pointer resting on it would; null takes the pointer away. */
  point(tank: string, code: string, tier: string | null): void;
  /** What the insulation block under a tank's tiers says, a line each. */
  thermal(tank: string, code: string): string[];
  /** The open tank's starting amounts: "LOX 1200 L 73%". */
  amounts(tank: string): string[];
  /** Press keys on a tank's starting-amount slider. */
  slide(tank: string, code: string, ...keys: string[]): void;
  /** Type a starting amount for a tank and leave the field. */
  typeAmount(tank: string, code: string, litres: string): void;
  /** The open tank's feed rows: "[own] Its own: what stage 2 drops LV-T45 Engine ×4",
   *  "[x] Also what stage 3 drops LV-T45 Engine", "[ ] Also …". */
  feeds(tank: string): string[];
  /** Press the feed switch whose words start with `label` ("Also what stage 3 drops"). */
  feed(tank: string, label: string): void;
  all(): string;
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

  const tankEl = (name: string): HTMLElement => {
    const el = q('.tl__tank').find((t) => clean(t.querySelector('.tl__row')?.textContent).startsWith(name));
    if (!el) throw new Error(`no tank reads ${JSON.stringify(name)}: ${q('.tl__row').map((r) => clean(r.textContent)).join(' / ')}`);
    return el;
  };
  const resourceEl = (name: string, code: string): HTMLElement => {
    const el = [...tankEl(name).querySelectorAll<HTMLElement>('.te__tank')].find((s) => clean(s.querySelector('.te__name')?.textContent) === code);
    if (!el) throw new Error(`${name} has no tank ${code}`);
    return el;
  };
  const tanks: Tanks = {
    rows: () => q('.tl__row').map((r) => clean(r.textContent)),
    open(name) {
      const el = tankEl(name);
      if (!el.querySelector('.te')) el.querySelector<HTMLElement>('.tl__row')!.click();
      flushSync();
    },
    loadout: (name) =>
      [...tankEl(name).querySelectorAll<HTMLElement>('.te__tank')].map((s) =>
        clean(`${s.querySelector('.te__name')?.textContent} ${s.querySelector<HTMLInputElement>('.te__input')?.value} ${s.querySelector('.te__tier--on')?.textContent ?? ''}`),
      ),
    text: (name) => clean(tankEl(name).querySelector('.te')?.textContent),
    type(name, code, litres) {
      const input = resourceEl(name, code).querySelector<HTMLInputElement>('.te__input')!;
      input.focus();
      input.value = litres;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('blur'));
      flushSync();
    },
    click(name, label, code) {
      const within = code ? resourceEl(name, code) : tankEl(name).querySelector<HTMLElement>('.te')!;
      const el = [...within.querySelectorAll<HTMLButtonElement>('button')].find((b) => clean(b.textContent) === label && !b.disabled);
      if (!el) throw new Error(`no enabled button reads ${JSON.stringify(label)} in ${name}${code ? ` / ${code}` : ''}`);
      el.click();
      flushSync();
    },
    busy: (name) => tankEl(name).querySelector('.te')?.getAttribute('aria-busy') === 'true',
    engines: (name) => [...tankEl(name).querySelectorAll<HTMLElement>('.te__engine:not(.te__engine--auto)')].map((e) => clean(e.textContent)),
    balance(name, engine) {
      const row = [...tankEl(name).querySelectorAll<HTMLElement>('.te__engine')].find((e) => clean(e.textContent).startsWith(engine));
      const button = row && [...row.querySelectorAll<HTMLButtonElement>('button')].find((b) => clean(b.textContent) === 'Balance' && !b.disabled);
      if (!button) throw new Error(`no engine row of ${name} starting ${JSON.stringify(engine)} has an enabled Balance`);
      button.click();
      flushSync();
    },
    point(name, code, tier) {
      for (const b of resourceEl(name, code).querySelectorAll<HTMLElement>('.te__tier')) {
        b.dispatchEvent(new Event(tier !== null && clean(b.textContent) === tier ? 'pointerenter' : 'pointerleave'));
      }
      flushSync();
    },
    thermal: (name, code) => [
      clean(resourceEl(name, code).querySelector('.te__tierhead')?.textContent),
      ...[...resourceEl(name, code).querySelectorAll<HTMLElement>('.te__stage')].map((r) => [...r.children].map((c) => clean(c.textContent)).filter(Boolean).join(' | ')),
    ],
    amounts: (name) =>
      [...tankEl(name).querySelectorAll<HTMLElement>('.te__tank')].map((sl) =>
        clean(`${sl.querySelector('.te__name')?.textContent} ${sl.querySelector<HTMLInputElement>('.te__input--amount')?.value} L ${sl.querySelector('.te__pct')?.textContent}`),
      ),
    slide(name, code, ...keys) {
      const track = resourceEl(name, code).querySelector<HTMLElement>('.te__track')!;
      track.focus();
      for (const key of keys) {
        track.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
        flushSync();
      }
    },
    typeAmount(name, code, litres) {
      const input = resourceEl(name, code).querySelector<HTMLInputElement>('.te__input--amount')!;
      input.focus();
      input.value = litres;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('blur'));
      flushSync();
    },
    feeds: (name) =>
      [...tankEl(name).querySelectorAll<HTMLElement>('.te__feed')].map((f) =>
        clean(`${f.classList.contains('te__feed--own') ? '[own]' : f.getAttribute('aria-checked') === 'true' ? '[x]' : f.getAttribute('role') === 'switch' ? '[ ]' : '[stale]'} ${f.textContent}`),
      ),
    feed(name, label) {
      const el = [...tankEl(name).querySelectorAll<HTMLButtonElement>('button.te__feed')].find((b) => clean(b.querySelector('.te__feedname')?.textContent).startsWith(label));
      if (!el || el.disabled) throw new Error(`no enabled feed switch of ${name} reads ${JSON.stringify(label)}: ${tanks.feeds(name).join(' / ')}`);
      el.click();
      flushSync();
    },
    all: () => clean(target.querySelector('.tl')?.textContent),
  };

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
    craft,
    destroy() {
      void unmount(app);
      target.remove();
    },
  };
  return stack;
}
