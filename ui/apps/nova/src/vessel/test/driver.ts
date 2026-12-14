// The vessel view mounted in a DOM against a topic client, read and driven
// the way a player would: by the words on its rows and its buttons.

import { mount, unmount, flushSync } from 'svelte';
import type { TopicClient } from '@nova/topic-client/core';
import { setNovaClient } from '@nova/topic-client/svelte';
import type { VesselViewModel } from '../view-model';
import ServerVesselHost from './ServerVesselHost.svelte';

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();

export interface MountedVessel {
  /** The model the view was last given. */
  model(): VesselViewModel | undefined;
  /** Every unit row (producer, consumer, group), as its words. */
  units(): string[];
  /** The unit row whose name is `name`, as its words; '' if none. */
  unit(name: string): string;
  /** The line under that row (a level), as its words; '' if none. */
  sub(name: string): string;
  /** The buttons on that row. */
  buttons(name: string): { label: string; pending: boolean; disabled: boolean }[];
  /** Press a button on that row. */
  press(name: string, label: string): void;
  /** Open (or close) a group row. */
  toggle(name: string): void;
  /** The charge row and its members: "EC ×2 … caution". */
  stores(): { text: string; severity: string }[];
  /** Everything the view says, on one line. */
  all(): string;
  /** The section's refusal line; '' if none. */
  refusal(): string;
  destroy(): void;
}

export function mountVessel(client: TopicClient, vesselId: number, open: string[] = ['pwr']): MountedVessel {
  setNovaClient(client);
  const target = document.createElement('div');
  document.body.appendChild(target);
  let last: VesselViewModel | undefined;
  const app = mount(ServerVesselHost, { target, props: { vesselId, open, onmodel: (m: VesselViewModel) => (last = m) } });
  const q = <T extends Element = HTMLElement>(sel: string, root: ParentNode = target): T[] => [...root.querySelectorAll<T>(sel)];
  const row = (name: string): HTMLElement | undefined => q('.ur').find((el) => clean(el.querySelector('.ur__name')?.textContent) === name);
  const need = (name: string): HTMLElement => {
    const el = row(name);
    if (!el) throw new Error(`no row named ${JSON.stringify(name)}: ${q('.ur__name').map((n) => clean(n.textContent)).join(' / ')}`);
    return el;
  };
  return {
    model: () => last,
    units: () => q('.ur').map((el) => clean(el.textContent)),
    unit: (name) => clean(row(name)?.textContent),
    sub(name) {
      const el = row(name);
      const next = el?.nextElementSibling;
      return next?.classList.contains('ur__sub') ? clean(next.textContent) : '';
    },
    buttons: (name) => q<HTMLButtonElement>('button.b', row(name) ?? document.createElement('div')).map((b) => ({ label: clean(b.textContent), pending: b.classList.contains('b--pending'), disabled: b.disabled })),
    press(name, label) {
      // Several rows may share a part's name (its avionics and its test
      // load): the one with that button.
      need(name);
      const rows = q('.ur').filter((el) => clean(el.querySelector('.ur__name')?.textContent) === name);
      const b = rows.flatMap((r) => q<HTMLButtonElement>('button.b', r)).find((x) => clean(x.textContent) === label);
      if (!b) throw new Error(`${name} has no button ${label}: ${clean(need(name).textContent)}`);
      b.click();
      flushSync();
    },
    toggle(name) {
      const b = need(name).querySelector<HTMLButtonElement>('button.ur__main');
      if (!b) throw new Error(`${name} does not open`);
      b.click();
      flushSync();
    },
    stores: () => q('.sr').map((el) => ({ text: clean(el.textContent), severity: [...el.classList].find((c) => /^sr--(nominal|caution|warning|advisory)$/.test(c))?.slice(4) ?? '' })),
    all: () => clean(target.textContent),
    refusal: () => clean(target.querySelector('.rf')?.textContent),
    destroy() {
      unmount(app);
      target.remove();
    },
  };
}
