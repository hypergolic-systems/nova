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

    // Crew (crew seats design §3): the lander's seats under its pod,
    // titled first, pre-filled by the server.
    button('Crew').click();
    const pilot = 'Pilot, Mun Lander II · Mk1-3 Command Pod';
    const passenger = 'Passenger, Mun Lander II · Mk1-3 Command Pod';
    await until('the crew tab', () => select(pilot) !== null);
    expect(clean(dialog()!.textContent)).toContain('Mun Lander II · Mk1-3 Command Pod');
    expect([select(pilot)!.value, select('Engineer, Mun Lander II · Mk1-3 Command Pod')!.value, select(passenger)!.value])
      .toEqual(['Jebediah Kerman', 'Bill Kerman', '']);
    // A kerbal seated elsewhere is not offered; once the pilot's seat is
    // emptied, Jebediah can go in the passenger seat, and the picks are the
    // player's from now on.
    expect([...select(passenger)!.options].map((o) => o.value)).toEqual(['', 'Bob Kerman', 'Valentina Kerman']);
    choose(pilot, '');
    await until('the pilot\'s seat emptied', () => select(pilot)?.value === '' && s.host.world.launchDraft?.setCrew === true);
    choose(passenger, 'Jebediah Kerman');
    await until('the passenger', () => select(passenger)?.value === 'Jebediah Kerman');
    expect(s.host.world.launchDraft!.crew!.filter((p) => p.kerbal).map((p) => [p.seat, p.kerbal])).toEqual([[1, 'Bill Kerman'], [2, 'Jebediah Kerman']]);
    // Warned, never refused: Bob is no pilot at the flight controls.
    choose(pilot, 'Bob Kerman');
    await until('the warning', () => clean(dialog()!.textContent).includes('Bob Kerman is a Scientist, not a Pilot'));
    expect(clean(dialog()!.textContent)).toContain('Bob Kerman cannot fly: this seat is the flight controls');
    await until('still launchable', () => !button('Launch mission').disabled);
    choose(pilot, '');
    await until('no warning', () => !clean(dialog()!.textContent).includes('Bob Kerman cannot fly'));
    // The pilot's seat now offers Jebediah no longer, Valentina still.
    expect([...select(pilot)!.options].map((o) => o.value)).toEqual(['', 'Bob Kerman', 'Valentina Kerman']);

    await until('launchable', () => !button('Launch mission').disabled);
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
