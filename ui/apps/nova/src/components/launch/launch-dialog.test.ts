// @vitest-environment happy-dom
// The Launch dialog as the space centre opens it (launcher null): the
// player chooses the vehicle from the craft files, a payload craft for its
// slot, and launches; everything it shows of the launch is the server's
// LAUNCH_SETUP. On the in-memory mock of the topic channel.

import { mount, unmount } from 'svelte';
import { setNovaClient } from '@nova/topic-client/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import { until } from '../../staging/test/driver';
import { mockClient } from '../../staging/test/mock';
import LaunchDialog from './LaunchDialog.svelte';

let cleanup: (() => void)[] = [];
afterEach(() => {
  for (const c of cleanup) c();
  cleanup = [];
});

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();
const dialog = (): HTMLElement | null => document.querySelector<HTMLElement>('[role=dialog][aria-label=Launch]');
const button = (label: string): HTMLButtonElement => {
  const b = [...dialog()!.querySelectorAll<HTMLButtonElement>('button')].find((x) => x.getAttribute('aria-label') === label);
  if (!b) throw new Error(`no button ${label}: ${dialog()!.textContent}`);
  return b;
};
const select = (label: string): HTMLSelectElement | null => dialog()?.querySelector<HTMLSelectElement>(`select[aria-label="${label}"]`) ?? null;
function choose(label: string, value: string): void {
  const s = select(label)!;
  s.value = value;
  s.dispatchEvent(new Event('change', { bubbles: true }));
}

function open() {
  const m = mockClient('none', { files: 'launch' });
  setNovaClient(m.client);
  const target = document.createElement('div');
  document.body.appendChild(target);
  let closed = 0;
  const app = mount(LaunchDialog, { target, props: { open: true, launcher: null, onClose: () => closed++ } });
  cleanup.push(() => {
    unmount(app);
    target.remove();
    m.client.destroy();
  });
  return { ...m, closed: () => closed };
}

describe('the Launch dialog from the space centre', () => {
  it('offers every craft file as the vehicle, and nothing can be launched until one is chosen', async () => {
    const s = open();
    await until('the craft files', () => (select('Vehicle')?.options.length ?? 0) > 1);
    const names = [...select('Vehicle')!.options].map((o) => o.value).filter((v) => v);
    expect(names).toContain('Kerbal X');
    expect(names).toContain('Mun Lander II');
    expect(button('Launch mission').disabled).toBe(true);
    expect(clean(dialog()!.textContent)).toContain('Choose the vehicle to launch');
    expect(s.sent).toEqual([]);
  });

  it('sets up the vehicle chosen, its payload, and launches it, showing the server\'s figures', async () => {
    const s = open();
    await until('the craft files', () => (select('Vehicle')?.options.length ?? 0) > 1);
    choose('Vehicle', 'Kerbal X');
    await until('the draft', () => s.host.world.launchDraft?.launcher === 'Kerbal X');
    await until('the problem', () => clean(dialog()!.textContent).includes('Payload 1 has no craft'));

    button('Payloads').click();
    await until('the slot', () => (select('Payload 1')?.options.length ?? 0) > 1);
    expect(clean(dialog()!.textContent)).toContain('Payload 1(top, Ø 2.5 m × 4.0 m, ≤ 3.0 t)');
    // Only payload crafts are offered for a slot.
    expect([...select('Payload 1')!.options].map((o) => o.value)).toEqual(['', 'Mun Lander II']);
    choose('Payload 1', 'Mun Lander II');
    await until('launchable', () => !button('Launch mission').disabled);

    button('Vehicle').click();
    await until('the figures', () => dialog()!.querySelectorAll('[aria-label=Stages] li').length > 0);
    const setup = s.host.world.launchSetupPayload()!;
    expect(dialog()!.querySelectorAll('[aria-label=Stages] li')).toHaveLength(setup.stages.length);

    button('Crew').click();
    await until('the crew tab', () => clean(dialog()!.textContent).includes('Crew is assigned automatically.'));

    button('Launch mission').click();
    await until('closed', () => s.closed() === 1);
    expect(s.host.world.launched).toEqual([expect.objectContaining({ launcher: 'Kerbal X', payloads: ['Mun Lander II'], name: 'Mun Lander II on Kerbal X' })]);
  });

  it('launches under the name the player gives the mission', async () => {
    const s = open();
    await until('the craft files', () => (select('Vehicle')?.options.length ?? 0) > 1);
    choose('Vehicle', 'Mun Lander II');
    await until('launchable', () => !button('Launch mission').disabled);
    const name = dialog()!.querySelector<HTMLInputElement>('input[aria-label="Mission name"]')!;
    name.value = 'Lander test';
    name.dispatchEvent(new Event('input', { bubbles: true }));
    button('Launch mission').click();
    await until('closed', () => s.closed() === 1);
    expect(s.host.world.launched).toEqual([expect.objectContaining({ launcher: 'Mun Lander II', name: 'Lander test' })]);
  });
});
