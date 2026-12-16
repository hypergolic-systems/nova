// @vitest-environment happy-dom
// A crewed part's seats, from the part menu's "Seats…" (crew seats design
// §2): one row per seat of its definition, its console and a combo box of
// the presets that takes any text; a committed title is one SetSeatTitle,
// and "Passenger" is sent as no title. On the in-memory mock.

import { mount, unmount } from 'svelte';
import { setNovaClient } from '@nova/topic-client/svelte';
import { EditorCraftTopic } from '@nova/topic-client/core';
import { afterEach, describe, expect, it } from 'vitest';
import { until } from '../../staging/test/driver';
import { mockClient } from '../../staging/test/mock';
import type { PartDef } from '../../craft/part-info';
import type { DocPart } from '../../staging/model';
import SeatsPopup from './SeatsPopup.svelte';

let cleanup: (() => void)[] = [];
afterEach(() => {
  for (const c of cleanup) c();
  cleanup = [];
});

async function open() {
  const m = mockClient('lander');
  const doc = m.client.subscribe(EditorCraftTopic, undefined, () => {});
  await until('the document', () => doc.state.data !== undefined);
  setNovaClient(m.client);
  // The lander's Mk1-3 pod: flight controls, an engineering console and a
  // plain seat, titled by default Pilot, Engineer and nothing.
  const pod = m.host.world.craft!.parts.find((p) => p.name === 'pod3')!;
  const part = { id: pod.id, name: pod.name, title: pod.title, seatTitles: ['Pilot', 'Engineer', ''] } as unknown as DocPart;
  const def = {
    name: 'pod3', title: pod.title,
    seats: [{ console: 'flight', remoteBytesPerS: 0 }, { console: 'engineering', remoteBytesPerS: 0 }, { console: '', remoteBytesPerS: 0 }],
  } as unknown as PartDef;
  const target = document.createElement('div');
  document.body.appendChild(target);
  const app = mount(SeatsPopup, { target, props: { part, def, x: 10, y: 10, onclose: () => {} } });
  cleanup.push(() => {
    unmount(app);
    target.remove();
    m.client.destroy();
  });
  return { ...m, target, titles: () => m.host.world.craft!.parts.find((p) => p.id === pod.id)!.seatTitles };
}

const field = (t: HTMLElement, seat: number): HTMLInputElement => t.querySelectorAll<HTMLInputElement>('input.sts__input')[seat];
function commit(input: HTMLInputElement, value: string): void {
  input.value = value;
  input.dispatchEvent(new Event('change', { bubbles: true }));
}

describe('the seats popup', () => {
  it('has a row per seat with its console, showing an untitled seat as Passenger', async () => {
    const { target } = await open();
    const rows = [...target.querySelectorAll('.sts__row')].map((r) => r.querySelector('.sts__console')!.textContent!.trim());
    expect(rows).toEqual(['◉ Flight controls', '⚙ Engineering console', '· No console']);
    expect([0, 1, 2].map((i) => field(target, i).value)).toEqual(['Pilot', 'Engineer', 'Passenger']);
    // The presets are offered to every seat.
    const list = target.querySelector<HTMLDataListElement>(`#${field(target, 0).getAttribute('list')}`)!;
    expect([...list.options].map((o) => o.value)).toEqual(['Pilot', 'Engineer', 'Scientist', 'Passenger']);
  });

  it('a preset or typed title sends setSeatTitle', async () => {
    const s = await open();
    commit(field(s.target, 2), 'Scientist');
    await until('the preset', () => s.titles()?.[2] === 'Scientist');
    commit(field(s.target, 0), 'Commander');
    await until('the typed title', () => s.titles()?.[0] === 'Commander');
    expect(s.sent).toEqual(['setSeatTitle', 'setSeatTitle']);
  });

  it('Passenger sends an empty title', async () => {
    const s = await open();
    commit(field(s.target, 1), 'Passenger');
    await until('no title', () => s.titles()?.[1] === '');
    expect(s.sent).toEqual(['setSeatTitle']);
    // An unchanged seat sends nothing.
    commit(field(s.target, 2), 'Passenger');
    commit(field(s.target, 0), 'Pilot');
    await new Promise((r) => setTimeout(r, 20));
    expect(s.sent).toEqual(['setSeatTitle']);
  });
});
