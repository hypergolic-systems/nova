// The flight power section (PowerViewServer) mounted in a DOM against a
// topic client, read and driven the way a player would: by the words on
// its rows and its chips.

import { flushSync, mount, unmount } from 'svelte';
import type { TopicClient } from '@nova/topic-client/core';
import { setNovaClient } from '@nova/topic-client/svelte';
import type { PowerCommand, PowerModel } from '../power-model';
import PowerViewServer from '../PowerViewServer.svelte';

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();

export interface MountedPower {
  /** The model the view was last given. */
  model(): PowerModel;
  /** Send a command as a chip would (also one no chip offers). */
  command(c: PowerCommand): void;
  /** The row whose name is `name` (a part's title, "Probodobodyne OKTO ·
   *  test load", "SOLAR · 3"), as its words; '' if none. */
  row(name: string): string;
  /** The line under that row (its gauge's text, its detail); '' if none. */
  under(name: string): string;
  /** The chips on that row: label, and whether its command is on its way. */
  chips(name: string): { label: string; pending: boolean }[];
  /** Click a chip on that row. */
  press(name: string, label: string): void;
  /** The charge alarms under the storage gauge. */
  alarms(): string[];
  /** Everything the section says, on one line. */
  all(): string;
  /** The refusal line; '' if none. */
  refusal(): string;
  destroy(): void;
}

export function mountPower(client: TopicClient): MountedPower {
  setNovaClient(client);
  const target = document.createElement('div');
  document.body.appendChild(target);
  const app = mount(PowerViewServer, { target, props: {} }) as unknown as { command(c: PowerCommand): void; current(): PowerModel };
  const q = <T extends Element = HTMLElement>(sel: string, root: ParentNode = target): T[] => [...root.querySelectorAll<T>(sel)];
  // The row (or the solar group's head) named `name`.
  const find = (name: string): HTMLElement | undefined =>
    q('li.pwr__row').find((el) => clean(el.querySelector('.pwr__row-name')?.textContent) === name)
    ?? q('.pwr__subgroup-head-wrap').find((el) => clean(el.querySelector('.pwr__subgroup-title')?.textContent) === name);
  const need = (name: string): HTMLElement => {
    const el = find(name);
    if (!el) throw new Error(`no row named ${JSON.stringify(name)}: ${q('.pwr__row-name, .pwr__subgroup-title').map((n) => clean(n.textContent)).join(' / ')}`);
    return el;
  };
  return {
    model: () => app.current(),
    command: (c) => {
      app.command(c);
      flushSync();
    },
    row: (name) => clean(find(name)?.querySelector('.pwr__row-line, .pwr__subgroup-head')?.textContent ?? find(name)?.textContent),
    under: (name) => clean(q('.pwr__row-line--gauge, .pwr__row-line--secondary', find(name) ?? document.createElement('div')).map((l) => l.textContent).join(' ')),
    chips: (name) =>
      q('.nv-chip', find(name) ?? document.createElement('div')).map((c) => ({ label: clean(c.querySelector('.nv-chip__label')?.textContent), pending: c.classList.contains('nv-chip--pending') })),
    press(name, label) {
      const b = q<HTMLButtonElement>('button.nv-chip', need(name)).find((x) => clean(x.querySelector('.nv-chip__label')?.textContent) === label);
      if (!b) throw new Error(`${name} has no chip ${label}: ${clean(need(name).textContent)}`);
      b.click();
      flushSync();
    },
    alarms: () => q('.pwr__alarm').map((a) => clean(a.textContent)),
    all: () => clean(target.textContent),
    refusal: () => clean(target.querySelector('.pwr__refusal-text')?.textContent),
    destroy() {
      unmount(app as unknown as Record<string, unknown>);
      target.remove();
    },
  };
}
