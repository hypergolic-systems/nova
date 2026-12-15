// What a test does to the editor's Tanks section (the old TanksView and
// TankRowEditor, on the craft document) and what it reads back, through
// the DOM only: what a player sees and presses. A tank is named by the
// start of its row: "CT-2 Cryogenic Tank", "FL-T400 Fuel Tank ×2".

import { flushSync } from 'svelte';

export interface Tanks {
  /** The rows: "CT-2 Cryogenic Tank ×2 LH2 + LOX 95%". */
  rows(): string[];
  open(tank: string): void;
  /** Press the head of an open tank's row, as a player closes it. */
  close(tank: string): void;
  /** The open tank's slices: "LH2 1800 BAC", "RP1 800". */
  slices(tank: string): string[];
  /** Everything the open tank's editor says. */
  text(tank: string): string;
  /** Drag the right edge of a slice so that it takes `litres` of the
   *  tank (with its insulation), as a pointer would, and let go. */
  resize(tank: string, code: string, litres: number): void;
  /** Press keys on a slice's right edge. */
  nudge(tank: string, code: string, ...keys: string[]): void;
  /** Press a button or chip of the tank's editor, by its words or its
   *  label; `code` narrows it to one slice's controls. */
  click(tank: string, label: string, code?: string): void;
  /** Right-click the bar on a slice (by its code) or on what is free
   *  ('FREE'), then pick each item in turn. */
  menu(tank: string, on: string, ...items: string[]): void;
  /** What the menu offers after a right-click, without picking. */
  menuItems(tank: string, on: string, ...path: string[]): string[];
  /** A change is waiting to be sent, or on its way. */
  busy(tank: string): boolean;
  /** The open tank's engine rows: "LV-909 … stage 2 · CH4 44% + LOX 56% BALANCE". */
  engines(tank: string): string[];
  /** Press BALANCE on the engine row that starts with `engine`. */
  balance(tank: string, engine: string): void;
  /** Point at an insulation tier of a slice (by its short name); null
   *  takes the pointer away. */
  point(tank: string, code: string, tier: string | null): void;
  /** What the insulation block under a slice says, a line each. */
  thermal(tank: string, code: string): string[];
  /** The open tank's starting amounts: "LOX 1200 L 73%". */
  amounts(tank: string): string[];
  /** Press keys on a slice's starting-amount slider. */
  slide(tank: string, code: string, ...keys: string[]): void;
  /** The open tank's feed rows: "[own] Its own: what stage 2 drops …",
   *  "[x] Also what stage 3 drops …", "[ ] Also …", "[stale] …". */
  feeds(tank: string): string[];
  /** Press the feed latch whose words start with `label`. */
  feed(tank: string, label: string): void;
  /** Lights asked for, as the parts of each request. */
  all(): string;
}

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();

export function tanksDriver(root: () => ParentNode): Tanks {
  const q = <T extends Element = HTMLElement>(sel: string, within: ParentNode = root()): T[] => [...within.querySelectorAll<T>(sel)];
  const rowEl = (name: string): HTMLElement => {
    const el = q('.tv__row').find((t) => clean(t.querySelector('.tv__row-head')?.textContent).startsWith(name));
    if (!el) throw new Error(`no tank reads ${JSON.stringify(name)}: ${q('.tv__row-head').map((r) => clean(r.textContent)).join(' / ')}`);
    return el;
  };
  const editor = (name: string): HTMLElement => {
    const el = rowEl(name).querySelector<HTMLElement>('.tre');
    if (!el) throw new Error(`${name} is not open`);
    return el;
  };
  const scoped = (name: string, code: string): HTMLElement[] => q(`[data-code="${code}"]`, editor(name));
  const sliceEl = (name: string, code: string): HTMLElement => {
    const el = q('.tre__slice', editor(name)).find((s) => s.dataset.code === code);
    if (!el) throw new Error(`${name} has no slice ${code}`);
    return el;
  };
  const buttons = (within: Element[]): HTMLButtonElement[] =>
    within.flatMap((w) => [...(w.matches('button') ? [w as HTMLButtonElement] : []), ...w.querySelectorAll<HTMLButtonElement>('button')]);
  const usable = (b: HTMLButtonElement): boolean => !b.disabled && !b.closest('.tre__chip--off');
  const menuButtons = (): HTMLButtonElement[] => [...document.querySelectorAll<HTMLButtonElement>('.ctx-menu .ctx-menu__item')];
  function rightClick(name: string, on: string): void {
    const target = on === 'FREE' ? editor(name).querySelector<HTMLElement>('.tre__slice--unused') : sliceEl(name, on);
    if (!target) throw new Error(`${name} has nothing free to right-click`);
    target.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 10, clientY: 10 }));
    flushSync();
  }
  function pick(label: string): void {
    const b = menuButtons().find((x) => clean(x.textContent) === label);
    if (!b || b.disabled) throw new Error(`the menu has no enabled ${JSON.stringify(label)}: ${menuButtons().map((x) => clean(x.textContent)).join(' / ')}`);
    b.click();
    flushSync();
  }
  function dismissMenu(): void {
    document.querySelector<HTMLButtonElement>('.ctx-menu .ctx-menu__dismiss')?.click();
    flushSync();
  }
  const pointer = (type: string, x: number) => new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, button: 0, pointerId: 11 });

  const tanks: Tanks = {
    rows: () => q('.tv__row-head').map((r) => clean(r.textContent)),
    open(name) {
      const el = rowEl(name);
      if (!el.querySelector('.tre')) el.querySelector<HTMLElement>('.tv__row-head')!.click();
      flushSync();
    },
    close(name) {
      rowEl(name).querySelector<HTMLElement>('.tv__row-head')!.click();
      flushSync();
    },
    slices: (name) =>
      q('.tre__slice:not(.tre__slice--unused)', editor(name)).map((s) => {
        const code = s.dataset.code!;
        const tier = editor(name).querySelector(`.tre__therm-row[data-code="${code}"] .tre__tier--active .tre__tier-label`)?.textContent;
        return clean(`${code} ${s.dataset.capacity} ${tier ?? ''}`);
      }),
    text: (name) => clean(editor(name).textContent),
    resize(name, code, litres) {
      const bar = editor(name).querySelector<HTMLElement>('.tre__bar')!;
      const volume = Number(bar.dataset.volume);
      // One pixel a litre.
      bar.getBoundingClientRect = () => ({ left: 0, right: volume, width: volume, top: 0, bottom: 30, height: 30, x: 0, y: 0, toJSON: () => ({}) });
      const slices = q('.tre__slice:not(.tre__slice--unused)', bar);
      const at = slices.findIndex((s) => s.dataset.code === code);
      if (at < 0) throw new Error(`${name} has no slice ${code}`);
      const before = slices.slice(0, at).reduce((a, s) => a + (parseFloat(s.style.width) / 100) * volume, 0);
      const handle = slices[at].querySelector<HTMLElement>('.tre__handle');
      if (!handle) throw new Error(`${name}'s ${code} cannot be resized now`);
      handle.dispatchEvent(pointer('pointerdown', before));
      document.dispatchEvent(pointer('pointermove', before + litres));
      document.dispatchEvent(pointer('pointerup', before + litres));
      flushSync();
    },
    nudge(name, code, ...keys) {
      const handle = sliceEl(name, code).querySelector<HTMLElement>('.tre__handle')!;
      for (const key of keys) {
        handle.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
        flushSync();
      }
    },
    click(name, label, code) {
      const within = code ? [...scoped(name, code)] : [editor(name)];
      const el = buttons(within).find((b) => (clean(b.textContent) === label || b.getAttribute('aria-label') === label) && usable(b));
      if (!el) throw new Error(`no enabled button reads ${JSON.stringify(label)} in ${name}${code ? ` / ${code}` : ''}`);
      el.click();
      flushSync();
    },
    menu(name, on, ...items) {
      rightClick(name, on);
      for (const item of items) pick(item);
    },
    menuItems(name, on, ...path) {
      rightClick(name, on);
      for (const item of path) pick(item);
      const out = menuButtons().map((b) => clean(b.textContent) + (b.disabled ? ' (off)' : ''));
      dismissMenu();
      return out;
    },
    busy: (name) => rowEl(name).querySelector('.tre')?.getAttribute('aria-busy') === 'true',
    engines: (name) => q('.tre__engine:not(.tre__engine--auto):not(.tre__engine--none)', editor(name)).map((e) => clean(e.textContent)),
    balance(name, engine) {
      const row = q('.tre__engine', editor(name)).find((e) => clean(e.textContent).startsWith(engine));
      const button = row && [...row.querySelectorAll<HTMLButtonElement>('button')].find((b) => clean(b.textContent) === 'BALANCE' && usable(b));
      if (!button) throw new Error(`no engine row of ${name} starting ${JSON.stringify(engine)} has an enabled BALANCE`);
      button.click();
      flushSync();
    },
    point(name, code, tier) {
      const row = editor(name).querySelector(`.tre__therm-row[data-code="${code}"]`);
      if (!row) throw new Error(`${name}'s ${code} has no insulation`);
      for (const b of row.querySelectorAll<HTMLElement>('.tre__tier')) {
        b.dispatchEvent(new Event(tier !== null && clean(b.querySelector('.tre__tier-label')?.textContent) === tier ? 'pointerenter' : 'pointerleave'));
      }
      flushSync();
    },
    thermal(name, code) {
      const row = editor(name).querySelector(`.tre__therm-row[data-code="${code}"]`);
      if (!row) return [];
      return [
        clean(row.querySelector('.tre__therm-sub')?.textContent),
        ...[...row.querySelectorAll<HTMLElement>('.tre__stage')].map((r) => [...r.children].map((c) => clean(c.textContent)).filter(Boolean).join(' | ')),
      ];
    },
    amounts: (name) =>
      q('.tre__row', editor(name)).map((r) => {
        const g = r.querySelector<HTMLElement>('.tre__row-gauge')!;
        const pct = /, (\d+)% of/.exec(g.getAttribute('aria-valuetext') ?? '')?.[1];
        return `${r.dataset.code} ${g.getAttribute('aria-valuenow')} L ${pct}%`;
      }),
    slide(name, code, ...keys) {
      const track = editor(name).querySelector<HTMLElement>(`.tre__row[data-code="${code}"] .tre__row-gauge`)!;
      track.focus();
      for (const key of keys) {
        track.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
        flushSync();
      }
    },
    feeds: (name) =>
      q('.tre__feed', editor(name)).map((f) => {
        const mark = { own: '[own]', on: '[x]', off: '[ ]', stale: '[stale]' }[f.dataset.feed ?? ''] ?? '?';
        return clean(`${mark} ${f.querySelector('.tre__feed-what')?.textContent}`);
      }),
    feed(name, label) {
      const li = q('.tre__feed', editor(name)).find((f) => clean(f.querySelector('.tre__feed-name')?.textContent).startsWith(label));
      const b = li?.querySelector<HTMLButtonElement>('button');
      if (!b || !usable(b)) throw new Error(`no enabled feed latch of ${name} reads ${JSON.stringify(label)}: ${tanks.feeds(name).join(' / ')}`);
      b.click();
      flushSync();
    },
    all: () => clean(root().querySelector('.tv')?.textContent),
  };
  return tanks;
}
