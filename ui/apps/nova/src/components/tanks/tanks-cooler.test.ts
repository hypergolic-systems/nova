// @vitest-environment happy-dom
// The flight Tanks section's cryocooler chip (specs/design/power.md: a
// cooler is switched by SetTankCooling; specs/ui-design.md: a command is
// pending until the server answers, and a refusal is shown in the
// server's words).
//
// The topic channel is the in-memory mock; its active vessel carries a
// CT-2 tank whose hydrogen has a two-stage cooler.

import { flushSync, mount, unmount } from 'svelte';
import { CommandError } from '@nova/topic-client/core';
import { CommandStatus } from '@nova/topic-client/proto';
import { setNovaClient } from '@nova/topic-client/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { until } from '../../staging/test/driver';
import { mockClient } from '../../staging/test/mock';
import TanksViewServer from './TanksViewServer.svelte';

// The view lights parts up through Dragonglass, which is not under test.
vi.mock('@dragonglass/telemetry/svelte', () => ({ useStageOps: () => ({ setHighlightParts: () => {} }) }));

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();

let teardown: (() => void)[] = [];
afterEach(() => {
  for (const t of teardown) t();
  teardown = [];
});

function open() {
  const m = mockClient('three-stage');
  setNovaClient(m.client);
  const target = document.createElement('div');
  document.body.appendChild(target);
  const app = mount(TanksViewServer, { target, props: {} });
  teardown.push(() => {
    unmount(app);
    target.remove();
    m.client.destroy();
  });
  const chip = (): HTMLElement | null => target.querySelector('[aria-label="Cycle cryocooler stage"]');
  return {
    ...m,
    chip,
    label: () => clean(chip()?.querySelector('.nv-chip__label')?.textContent),
    pending: () => chip()?.classList.contains('nv-chip--pending') ?? false,
    refusal: () => clean(target.querySelector('.tnk__refusal-text')?.textContent),
    dismiss: () => target.querySelector<HTMLButtonElement>('.tnk__refusal button')?.click(),
  };
}

describe('the cryocooler chip in the flight Tanks section', () => {
  it('is pending from the press until the server answers, and then shows the new stage', async () => {
    const v = open();
    await until('the cooler chip', () => v.label() === 'OFF');
    v.host.world.commandDelayMs = 80;
    v.chip()!.click();
    flushSync();
    expect(v.sent).toEqual(['setTankCooling']);
    expect(v.pending()).toBe(true);
    // A second press while it waits sends nothing.
    v.chip()!.click();
    flushSync();
    expect(v.sent).toEqual(['setTankCooling']);
    await until('the answer', () => !v.pending() && v.label() === 'S1');
    expect(v.refusal()).toBe('');
  });

  it('shows a refusal in the server\'s words, and lets it be dismissed', async () => {
    const v = open();
    await until('the cooler chip', () => v.label() === 'OFF');
    v.client.command = () => Promise.reject(new CommandError(CommandStatus.REFUSED, 'the cooler has no power'));
    v.chip()!.click();
    await until('the refusal', () => v.refusal() !== '');
    expect(v.refusal()).toBe('The cooler has no power.');
    expect(v.pending()).toBe(false);
    expect(v.label()).toBe('OFF');
    v.dismiss();
    flushSync();
    expect(v.refusal()).toBe('');
  });
});
