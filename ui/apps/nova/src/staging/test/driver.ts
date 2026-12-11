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
  destroy(): void;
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
    destroy() {
      void unmount(app);
      target.remove();
    },
  };
  return stack;
}
