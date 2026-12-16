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
import type { EditorStateWire } from '../../components/editor/editor-state';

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
  /** Drag an icon (by label) or a card ("stage 2") with the pointer.
   *  `midway` runs once the drag has begun, before the drop; where the drop
   *  goes is measured before it. */
  drag(what: string, to: Place, opts?: { midway?: () => void }): void;
  /** The text of the flight stack's "+N more" / "Show fewer" toggle; '' with none. */
  more(): string;
  toggleMore(): void;
  /** Scroll what the stack sits in (the rack's body; the test host's
   *  `[data-scroll-root]`) by `dy` px. */
  scroll(dy: number): void;
  /** The pointer over an icon, and off it again. */
  hover(label: string): void;
  /** Bring the pointer onto an icon and leave it there. */
  enter(label: string): void;
  click(label: string, within?: string): void;
  /** Wait for the stack to hold still after a command, then for `cond`. */
  settled(what: string, cond?: () => boolean): Promise<void>;
  highlighted: number[][];
  /** The editor's Tanks section beside the stack (the old TanksView). */
  tanks: Tanks;
  /** A part right-clicked in the scene (the PAW pulse EditorHud passes on). */
  focusPart(id: number): void;
  /** What KSP's editor shows, as the NovaEditorState topic says it. */
  editorState(frame: EditorStateWire): void;
  /** The editor toolbar and its craft dialogs: undo, redo, new, open, save. */
  craft: CraftBarDriver;
  destroy(): void;
}

/** The editor toolbar and the dialog open over it (open, save, a question). */
export interface CraftBarDriver {
  /** Everything the toolbar, the refusal under it and the open dialog say. */
  text(): string;
  /** Whether a button of the open dialog (other than a saved craft's row's),
   *  or else of the toolbar, can be pressed: by its text or its label. */
  enabled(label: string): boolean;
  click(label: string): void;
  /** The browser's rows: "Kerbal X in editor 19 4 8.63 t". */
  files(): string[];
  /** Press Open on a file's row. */
  open(file: string): void;
  /** Type into the open dialog's first field (the save dialog's name, the
   *  open dialog's filter). */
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
  /** The open dialog's title; '' when none is open. */
  dialog(): string;
}

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();

/** The editor's stack, toolbar (with its craft dialogs) and Tanks section. */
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

  // The toolbar, the refusal under it, and the dialog open over the page
  // (the Modal is portalled to the document's body).
  const toolbar = (): HTMLElement | null => target.querySelector<HTMLElement>('.etb');
  const dialogs = (): HTMLElement[] => [...document.querySelectorAll<HTMLElement>('.md__panel')];
  const scopes = (): HTMLElement[] => [toolbar(), target.querySelector<HTMLElement>('.etb__refusal'), ...dialogs()].filter((e): e is HTMLElement => !!e);
  const named = (b: HTMLButtonElement, label: string): boolean => clean(b.textContent) === label || b.getAttribute('aria-label') === label;
  /** A dialog's own buttons (not a saved craft's row's) first, then the toolbar's. */
  const barButton = (label: string): HTMLButtonElement | undefined => {
    const inDialog = dialogs().flatMap((d) => [...d.querySelectorAll<HTMLButtonElement>('button')]).filter((b) => !b.closest('.cod__file, .cod__more'));
    const onBar = [toolbar(), target.querySelector<HTMLElement>('.etb__refusal')].flatMap((e) => (e ? [...e.querySelectorAll<HTMLButtonElement>('button')] : []));
    return [...inDialog, ...onBar].find((b) => named(b, label));
  };
  const dialogField = <T extends Element>(sel: string): T | null => {
    for (const d of dialogs()) {
      const el = d.querySelector<T>(sel);
      if (el) return el;
    }
    return null;
  };
  const fileRow = (name: string): HTMLElement => {
    const el = [...document.querySelectorAll<HTMLElement>('.cod__item')].find((r) => clean(r.querySelector('.cod__name')?.textContent).replace(/ in editor$/, '') === name);
    if (!el) throw new Error(`no saved craft row ${JSON.stringify(name)}: ${craft.files().join(' / ')}`);
    return el;
  };
  const fileButtons = (name: string, label: string): HTMLButtonElement[] =>
    [...fileRow(name).querySelectorAll<HTMLButtonElement>('button')].filter((b) => named(b, label));
  const typeInto = (el: HTMLInputElement | HTMLTextAreaElement | null, text: string, what: string): void => {
    if (!el) throw new Error(`no ${what} to type in: ${craft.text()}`);
    el.value = text;
    el.dispatchEvent(new Event('input', { bubbles: true }));
    flushSync();
  };
  const craft: CraftBarDriver = {
    text: () => clean(scopes().map((e) => e.textContent).join(' ')),
    enabled: (label) => !!barButton(label) && !barButton(label)!.disabled,
    click(label) {
      const b = barButton(label);
      if (!b || b.disabled) throw new Error(`the toolbar has no enabled button reading ${JSON.stringify(label)}: ${craft.text()}`);
      b.click();
      flushSync();
    },
    files: () => [...document.querySelectorAll<HTMLElement>('.cod__file')].map((r) => clean([...r.children].filter((c) => c.tagName !== 'BUTTON' && !c.classList.contains('nv-chip')).map((c) => c.textContent).join(' '))),
    open(file) {
      const row = [...document.querySelectorAll<HTMLElement>('.cod__file')].find((r) => clean(r.querySelector('.cod__name')?.textContent).startsWith(file));
      const b = row?.querySelector<HTMLButtonElement>('button');
      if (!b || b.disabled) throw new Error(`no saved craft ${JSON.stringify(file)} can be opened: ${craft.files().join(' / ')}`);
      b.click();
      flushSync();
    },
    type: (text) => typeInto(dialogField<HTMLInputElement>('input'), text, 'field'),
    describe: (text) => typeInto(dialogField<HTMLTextAreaElement>('textarea'), text, 'description'),
    file: (name) => clean(fileRow(name).textContent),
    fileButton(name, label, nth = 0) {
      const b = fileButtons(name, label)[nth];
      if (!b || b.disabled) throw new Error(`the row of ${name} has no enabled ${JSON.stringify(label)} (${nth}): ${craft.file(name)}`);
      b.click();
      flushSync();
    },
    typeFile: (name, text) => typeInto(fileRow(name).querySelector<HTMLInputElement>('input'), text, `field in the row of ${name}`),
    fileEnabled: (name, label, nth = 0) => {
      const b = fileButtons(name, label)[nth];
      return !!b && !b.disabled;
    },
    dialog: () => clean(dialogs()[0]?.querySelector('.md__title')?.textContent),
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
    drag(what, to, opts = {}) {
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
      opts.midway?.();
      pointer('pointermove', document, 60, y);
      pointer('pointerup', document, 60, y);
    },
    enter(label) {
      icon(label).dispatchEvent(new MouseEvent('mouseenter'));
      flushSync();
    },
    more: () => clean(stackEl()?.querySelector('[data-test=stager-more]')?.textContent),
    toggleMore() {
      const b = stackEl()?.querySelector<HTMLButtonElement>('[data-test=stager-more]');
      if (!b) throw new Error(`the stack has no more/fewer toggle: ${stack.rows().join(' / ')}`);
      b.click();
      flushSync();
    },
    scroll(dy) {
      const root = target.querySelector<HTMLElement>('[data-scroll-root]');
      if (!root) throw new Error('the stack sits in nothing that scrolls');
      root.scrollTop += dy;
      root.dispatchEvent(new Event('scroll'));
      flushSync();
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
    editorState(frame) {
      (app as unknown as { editorState?(f: EditorStateWire): void }).editorState?.(frame);
      flushSync();
    },
    craft,
    destroy() {
      void unmount(app);
      target.remove();
    },
  };
  return stack;
}
