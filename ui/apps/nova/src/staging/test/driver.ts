// What a test does to the staging stack and what it reads back, through
// the DOM only: what a player sees on the cards, the menus a right-click
// opens and the drags a pointer makes.
//
// happy-dom lays nothing out, so for a drag the driver gives the stack's
// cards rectangles of its own (`layOut`): top-down, 100 px a card with a
// 10 px gap, 120 px wide. The stack reads them as it would a real layout.

import { flushSync, mount, unmount, type Component } from 'svelte';
import type { TopicClient } from '@nova/topic-client/core';
import { setNovaClient } from '@nova/topic-client/svelte';
import EditorHost from './EditorHost.svelte';
import FlightHost from './FlightHost.svelte';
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

/** Where a drag ends, by the stack's own numbers (1 fires first). */
export type Place =
  /** Into that stage. */
  | { into: number }
  /** Just above that stage's card: a part there makes a new stage firing
   *  after it; a stage carried there goes after it. */
  | { above: number }
  /** Just below it. */
  | { below: number }
  /** The "Not staged" card. */
  | 'unstaged';

export interface Stack {
  /** The stages as drawn, top (last to fire) first: "3: TD-25 Decoupler ×4 | LV-T45 Engine";
   *  an empty card says so: "4: Empty". */
  rows(): string[];
  /** The same in firing order, without the ordinals. */
  firing(): string[][];
  /** The "Not staged" card's icons. */
  unstaged(): string[];
  /** Each card's figures, top-down: Δv, the total from it on, TWR. */
  figures(): { dv: string; tot: string; twr: string }[];
  /** The number of the card marked as firing next; null for none. */
  next(): number | null;
  text(selector: string): string;
  /** Everything the stack says, on one line. */
  all(): string;
  busy(): boolean;
  /** The items of the menu a right-click on an icon (its label, or the
   *  start of it) or a card ("stage 2") opens: "Move up", "-Remove stage"
   *  for a disabled one. Closes it again. */
  menuItems(target: string): string[];
  /** Right-click it and choose an item. */
  menu(target: string, item: string): void;
  /** Drag an icon (by label) or a card ("stage 2") with the pointer. */
  drag(what: string, to: Place): void;
  /** The pointer over an icon, and off it again. */
  hover(label: string): void;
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

/** The editor's stack, craft bar and Tanks section. */
export function mountStack(client: TopicClient): Stack {
  return mountHost(client, EditorHost);
}

/** The flown vessel's stack, alone. */
export function mountFlightStack(client: TopicClient): Stack {
  return mountHost(client, FlightHost);
}

const CARD = 100;
const GAP = 10;
const WIDTH = 120;

function rect(top: number, bottom: number): DOMRect {
  return { top, bottom, left: 0, right: WIDTH, x: 0, y: top, width: WIDTH, height: bottom - top, toJSON: () => ({}) } as DOMRect;
}

function mountHost(client: TopicClient, host: Component<{ onhighlight?: (parts: number[]) => void }>): Stack {
  setNovaClient(client);
  const target = document.createElement('div');
  document.body.appendChild(target);
  const highlighted: number[][] = [];
  const app = mount(host, { target, props: { onhighlight: (p: number[]) => highlighted.push(p) } });
  const q = <T extends Element = HTMLElement>(sel: string): T[] => [...target.querySelectorAll<T>(sel)];
  const stackEl = (): HTMLElement | null => target.querySelector('[data-test=stack]');
  const cards = (): HTMLElement[] => [...(stackEl()?.querySelectorAll<HTMLElement>('[data-stage-id]') ?? [])];
  const ordinalOf = (el: Element): number => Number(clean(el.querySelector('.stage-card__num')?.textContent));
  const card = (n: number): HTMLElement => {
    const el = cards().find((c) => ordinalOf(c) === n);
    if (!el) throw new Error(`no stage ${n} in the stack: ${stack.rows().join(' / ')}`);
    return el;
  };
  const icons = (within: Element): string[] => [...within.querySelectorAll('.staging-icon-btn')].map((b) => b.getAttribute('aria-label') ?? '');
  const icon = (label: string): HTMLElement => {
    const all = [...(stackEl()?.querySelectorAll<HTMLElement>('.staging-icon-btn') ?? [])];
    const el = all.find((b) => b.getAttribute('aria-label') === label) ?? all.find((b) => (b.getAttribute('aria-label') ?? '').startsWith(label));
    if (!el) throw new Error(`no icon reads ${JSON.stringify(label)}: ${stack.rows().join(' / ')}`);
    return el;
  };
  const stageRef = (what: string): HTMLElement | null => {
    const m = /^stage (\d+)$/.exec(what);
    return m ? card(Number(m[1])) : null;
  };

  /** Rectangles for the stack's cards (and the "Not staged" card) and the
   *  column that holds them, as a layout would give. */
  function layOut(): void {
    const rows = [...(stackEl()?.querySelectorAll<HTMLElement>('[data-stage-id], [data-unstaged]') ?? [])];
    rows.forEach((el, i) => {
      el.getBoundingClientRect = () => rect(i * (CARD + GAP), i * (CARD + GAP) + CARD);
    });
    const column = stackEl()?.querySelector<HTMLElement>('.staging-stack-inner');
    if (column) column.getBoundingClientRect = () => rect(0, Math.max(0, rows.length * (CARD + GAP) - GAP));
  }
  function yOf(to: Place, carriesStage: boolean): number {
    if (to === 'unstaged') {
      const el = stackEl()?.querySelector<HTMLElement>('[data-unstaged]');
      if (!el) throw new Error('the stack has no "Not staged" card');
      const r = el.getBoundingClientRect();
      return (r.top + r.bottom) / 2;
    }
    const n = 'into' in to ? to.into : 'above' in to ? to.above : to.below;
    const r = card(n).getBoundingClientRect();
    if ('into' in to) return (r.top + r.bottom) / 2;
    // A part goes between cards within 7 px of an edge; a stage by the
    // nearer half.
    const inset = carriesStage ? 20 : 2;
    return 'above' in to ? r.top + inset : r.bottom - inset;
  }
  const pointer = (type: string, el: EventTarget, x: number, y: number): void => {
    const Ctor = (globalThis as { PointerEvent?: typeof MouseEvent }).PointerEvent ?? MouseEvent;
    el.dispatchEvent(new Ctor(type, { clientX: x, clientY: y, button: 0, bubbles: true, cancelable: true }));
    flushSync();
  };
  function rightClick(targetLabel: string): void {
    const el = stageRef(targetLabel) ?? icon(targetLabel);
    el.dispatchEvent(new MouseEvent('contextmenu', { clientX: 10, clientY: 10, button: 2, bubbles: true, cancelable: true }));
    flushSync();
  }
  function closeMenu(): void {
    document.querySelector<HTMLButtonElement>('.ctx-menu__dismiss')?.click();
    flushSync();
  }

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

  const rowOf = (el: HTMLElement): string => {
    const parts = icons(el);
    const said = parts.length > 0 ? parts.join(' | ') : clean(el.querySelector('.stage-card__note')?.textContent);
    return `${ordinalOf(el)}: ${said}`;
  };

  const stack: Stack = {
    rows: () => cards().map(rowOf),
    firing: () => cards().reverse().map((c) => {
      const parts = icons(c);
      return parts.length > 0 ? parts : [clean(c.querySelector('.stage-card__note')?.textContent)];
    }),
    unstaged: () => {
      const el = stackEl()?.querySelector('[data-unstaged]');
      return el ? icons(el) : [];
    },
    figures: () => cards().map((c) => {
      const rows = [...c.querySelectorAll('.stage-card__row')];
      const read = (label: string) => clean(rows.find((r) => clean(r.querySelector('.stage-card__label')?.textContent) === label)?.querySelector('.stage-card__num-text')?.textContent);
      return { dv: read('ΔV'), tot: read('TOT'), twr: read('TWR') };
    }),
    next: () => {
      const el = cards().find((c) => c.classList.contains('stage-card--active'));
      return el ? ordinalOf(el) : null;
    },
    text: (selector) => clean(target.querySelector(selector)?.textContent),
    all: () => clean(stackEl()?.textContent),
    busy: () => stackEl()?.querySelector('.nova-stager')?.getAttribute('aria-busy') === 'true',
    menuItems(what) {
      rightClick(what);
      const items = [...document.querySelectorAll<HTMLButtonElement>('.ctx-menu__item')].map((b) => (b.disabled ? '-' : '') + clean(b.textContent));
      closeMenu();
      return items;
    },
    menu(what, item) {
      rightClick(what);
      const b = [...document.querySelectorAll<HTMLButtonElement>('.ctx-menu__item')].find((x) => clean(x.textContent) === item);
      if (!b || b.disabled) {
        const offered = [...document.querySelectorAll<HTMLButtonElement>('.ctx-menu__item')].map((x) => (x.disabled ? '-' : '') + clean(x.textContent));
        closeMenu();
        throw new Error(`the menu of ${what} offers no ${JSON.stringify(item)}: ${offered.join(', ')}`);
      }
      b.click();
      flushSync();
      closeMenu();
    },
    drag(what, to) {
      layOut();
      const stageCard = stageRef(what);
      const from = stageCard ?? icon(what);
      // A stage is picked up by its head; a part by its icon.
      const grip = stageCard ? stageCard.querySelector<HTMLElement>('.stage-card__head')! : from;
      const start = from.getBoundingClientRect?.() ?? rect(0, 0);
      const y0 = stageCard ? (start.top + start.bottom) / 2 : 5;
      pointer('pointerdown', grip, stageCard ? 60 : 300, y0);
      const y = yOf(to, !!stageCard);
      pointer('pointermove', document, 60, y);
      pointer('pointermove', document, 60, y);
      pointer('pointerup', document, 60, y);
    },
    hover(label) {
      const el = icon(label);
      el.dispatchEvent(new MouseEvent('mouseenter'));
      el.dispatchEvent(new MouseEvent('mouseleave'));
      flushSync();
    },
    click(label, within = '[data-test=stack]') {
      const el = q<HTMLButtonElement>(`${within} button`).find((b) => (clean(b.textContent) === label || b.getAttribute('aria-label') === label) && !b.disabled);
      if (!el) throw new Error(`no enabled button reads ${JSON.stringify(label)} in ${within}`);
      el.click();
      flushSync();
    },
    async settled(what, cond = () => true) {
      await until(what, () => !stack.busy() && cond());
    },
    highlighted,
    tanks,
    focusPart: (id) => (app as unknown as { focusPart?(id: string): void }).focusPart?.(String(id)),
    craft,
    destroy() {
      void unmount(app);
      target.remove();
    },
  };
  return stack;
}
