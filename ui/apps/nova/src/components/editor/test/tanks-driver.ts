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
  /** The open tank volume's tanks: "LH2 1800 BAC", "RP1 800". */
  loadout(tank: string): string[];
  /** Everything the open tank's editor says. */
  text(tank: string): string;
  /** Drag the right edge of a tank so that it takes `litres` of the
   *  tank (with its insulation), as a pointer would, and let go. */
  resize(tank: string, code: string, litres: number): void;
  /** Press keys on a tank's right edge. */
  nudge(tank: string, code: string, ...keys: string[]): void;
  /** Press a button or chip of the tank's editor, by its words or its
   *  label; `code` narrows it to one tank's controls. */
  click(tank: string, label: string, code?: string): void;
  /** Right-click the bar on a tank (by its code) or on what is free
   *  ('FREE'), then pick each item in turn. */
  menu(tank: string, on: string, ...items: string[]): void;
  /** What the menu offers after a right-click, without picking. */
  menuItems(tank: string, on: string, ...path: string[]): string[];
  /** A change is waiting to be sent, or on its way. */
  busy(tank: string): boolean;
  /** The engines the bar's Balance for menu offers, the server's choice
   *  first; " (off)" on the one the tank is balanced for. */
  engines(tank: string): string[];
  /** Balance the tank for the engine whose title starts with `engine`,
   *  from the bar's menu. */
  balance(tank: string, engine: string): void;
  /** The button beside Σ MASS: "BALANCE", "BALANCE (off)", "AUTOMATIC",
   *  "RESET", or "" for none; then its title. */
  footer(tank: string): { label: string; title: string };
  /** Point at an insulation tier of a tank (by its short name); null
   *  takes the pointer away. */
  point(tank: string, code: string, tier: string | null): void;
  /** What the insulation block under a tank says, a line each. */
  thermal(tank: string, code: string): string[];
  /** The open tank's starting amounts: "LOX 1200 L 73%". */
  amounts(tank: string): string[];
  /** Press keys on a tank's starting-amount slider. */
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
  const tankEl = (name: string, code: string): HTMLElement => {
    const el = q('.tre__tank', editor(name)).find((s) => s.dataset.code === code);
    if (!el) throw new Error(`${name} has no tank ${code}`);
    return el;
  };
  const buttons = (within: Element[]): HTMLButtonElement[] =>
    within.flatMap((w) => [...(w.matches('button') ? [w as HTMLButtonElement] : []), ...w.querySelectorAll<HTMLButtonElement>('button')]);
  const usable = (b: HTMLButtonElement): boolean => !b.disabled && !b.closest('.tre__chip--off');
  const menuButtons = (): HTMLButtonElement[] => [...document.querySelectorAll<HTMLButtonElement>('.ctx-menu .ctx-menu__item')];
  function rightClick(name: string, on: string): void {
    const target = on === 'FREE' ? editor(name).querySelector<HTMLElement>('.tre__tank--unused') : tankEl(name, on);
    if (!target) throw new Error(`${name} has nothing free to right-click`);
    target.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 10, clientY: 10 }));
    flushSync();
  }
  /** Somewhere on the bar to right-click: its first tank, or what is free. */
  const barTarget = (name: string): string => q('.tre__tank:not(.tre__tank--unused)', editor(name))[0]?.dataset.code ?? 'FREE';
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
    loadout: (name) =>
      q('.tre__tank:not(.tre__tank--unused)', editor(name)).map((s) => {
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
      const tanks = q('.tre__tank:not(.tre__tank--unused)', bar);
      const at = tanks.findIndex((s) => s.dataset.code === code);
      if (at < 0) throw new Error(`${name} has no tank ${code}`);
      const before = tanks.slice(0, at).reduce((a, s) => a + (parseFloat(s.style.width) / 100) * volume, 0);
      const handle = tanks[at].querySelector<HTMLElement>('.tre__handle');
      if (!handle) throw new Error(`${name}'s ${code} cannot be resized now`);
      handle.dispatchEvent(pointer('pointerdown', before));
      document.dispatchEvent(pointer('pointermove', before + litres));
      document.dispatchEvent(pointer('pointerup', before + litres));
      flushSync();
    },
    nudge(name, code, ...keys) {
      const handle = tankEl(name, code).querySelector<HTMLElement>('.tre__handle')!;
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
    engines(name) {
      rightClick(name, barTarget(name));
      const offered = menuButtons().some((b) => clean(b.textContent) === 'Balance for… ▸');
      if (offered) pick('Balance for… ▸');
      const out = offered ? menuButtons().map((b) => clean(b.textContent) + (b.disabled ? ' (off)' : '')) : [];
      dismissMenu();
      return out;
    },
    balance(name, engine) {
      rightClick(name, barTarget(name));
      pick('Balance for… ▸');
      const item = menuButtons().find((b) => clean(b.textContent).startsWith(engine));
      if (!item) throw new Error(`${name} cannot be balanced for ${JSON.stringify(engine)}: ${menuButtons().map((b) => clean(b.textContent)).join(' / ')}`);
      pick(clean(item.textContent));
    },
    footer(name) {
      const b = editor(name).querySelector<HTMLButtonElement>('.tre__footer button');
      if (!b) return { label: '', title: '' };
      return { label: clean(b.textContent) + (usable(b) ? '' : ' (off)'), title: b.getAttribute('title') ?? '' };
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
        ...[...row.querySelectorAll<HTMLElement>('.tre__stage:not(.tre__stage--blank)')].map((r) => [...r.children].map((c) => clean(c.textContent)).filter(Boolean).join(' | ')),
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
