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
  /** What the craft's status says should be known before launch. */
  notices(): string[];
  /** The tank loadout editor beside the stack. */
  tanks: Tanks;
  destroy(): void;
}

/** The tank loadout editor, as a player meets it. A tank is named by the
 *  start of its row: "CT-2 Cryogenic Tank", "FL-T400 Fuel Tank ×2". */
export interface Tanks {
  /** The rows: "CT-2 Cryogenic Tank ×2 LH₂ + LOX 95%". */
  rows(): string[];
  open(tank: string): void;
  /** The open tank's slices: "LH₂ 1800 BAC", "LOX 760". */
  slices(tank: string): string[];
  /** Everything the open tank's editor says. */
  text(tank: string): string;
  /** Type a capacity for a resource (by its code) and leave the field. */
  type(tank: string, code: string, litres: string): void;
  /** Press a button of the tank's editor; `code` narrows it to one slice. */
  click(tank: string, label: string, code?: string): void;
  busy(tank: string): boolean;
  /** The open tank's engine rows: "LV-909 … stage 2 CH₄ 44% + LOX 56% Load". */
  engines(tank: string): string[];
  /** Press Load on the engine row that starts with `engine`. */
  load(tank: string, engine: string): void;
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
  const sliceEl = (name: string, code: string): HTMLElement => {
    const el = [...tankEl(name).querySelectorAll<HTMLElement>('.te__slice')].find((s) => clean(s.querySelector('.te__name')?.textContent) === code);
    if (!el) throw new Error(`${name} has no slice ${code}`);
    return el;
  };
  const tanks: Tanks = {
    rows: () => q('.tl__row').map((r) => clean(r.textContent)),
    open(name) {
      const el = tankEl(name);
      if (!el.querySelector('.te')) el.querySelector<HTMLElement>('.tl__row')!.click();
      flushSync();
    },
    slices: (name) =>
      [...tankEl(name).querySelectorAll<HTMLElement>('.te__slice')].map((s) =>
        clean(`${s.querySelector('.te__name')?.textContent} ${s.querySelector<HTMLInputElement>('.te__input')?.value} ${s.querySelector('.te__tier--on')?.textContent ?? ''}`),
      ),
    text: (name) => clean(tankEl(name).querySelector('.te')?.textContent),
    type(name, code, litres) {
      const input = sliceEl(name, code).querySelector<HTMLInputElement>('.te__input')!;
      input.focus();
      input.value = litres;
      input.dispatchEvent(new Event('input', { bubbles: true }));
      input.dispatchEvent(new Event('blur'));
      flushSync();
    },
    click(name, label, code) {
      const within = code ? sliceEl(name, code) : tankEl(name).querySelector<HTMLElement>('.te')!;
      const el = [...within.querySelectorAll<HTMLButtonElement>('button')].find((b) => clean(b.textContent) === label && !b.disabled);
      if (!el) throw new Error(`no enabled button reads ${JSON.stringify(label)} in ${name}${code ? ` / ${code}` : ''}`);
      el.click();
      flushSync();
    },
    busy: (name) => tankEl(name).querySelector('.te')?.getAttribute('aria-busy') === 'true',
    engines: (name) => [...tankEl(name).querySelectorAll<HTMLElement>('.te__engine:not(.te__engine--auto)')].map((e) => clean(e.textContent)),
    load(name, engine) {
      const row = [...tankEl(name).querySelectorAll<HTMLElement>('.te__engine')].find((e) => clean(e.textContent).startsWith(engine));
      const button = row && [...row.querySelectorAll<HTMLButtonElement>('button')].find((b) => clean(b.textContent) === 'Load' && !b.disabled);
      if (!button) throw new Error(`no engine row of ${name} starting ${JSON.stringify(engine)} has an enabled Load`);
      button.click();
      flushSync();
    },
    all: () => clean(target.querySelector('.tl')?.textContent),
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
    notices: () => q('[data-test=notices] li').map((li) => clean(li.textContent)),
    tanks,
    destroy() {
      void unmount(app);
      target.remove();
    },
  };
  return stack;
}
