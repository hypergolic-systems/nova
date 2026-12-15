// @vitest-environment happy-dom
// The flight Power section after the connection to nova-server is lost:
// its figures are the last ones served and no longer advance, and it is
// marked so, as the Tanks section and the staging stack are.

import { flushSync, mount, unmount } from 'svelte';
import { setNovaClient } from '@nova/topic-client/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { until } from '../../staging/test/driver';
import { mockClient } from '../../staging/test/mock';
import PowerViewServer from './PowerViewServer.svelte';

// The view lights parts up through Dragonglass, which is not under test.
vi.mock('@dragonglass/telemetry/svelte', () => ({ useStageOps: () => ({ setHighlightParts: () => {} }) }));

let teardown: (() => void)[] = [];
afterEach(() => {
  for (const t of teardown) t();
  teardown = [];
});

describe('the flight Power section on a lost connection', () => {
  it('keeps the last figures and marks them stale, then not once the connection is back', async () => {
    const m = mockClient('three-stage');
    setNovaClient(m.client);
    const target = document.createElement('div');
    document.body.appendChild(target);
    const app = mount(PowerViewServer, { target, props: {} });
    teardown.push(() => {
      unmount(app);
      target.remove();
      m.client.destroy();
    });
    const section = (): HTMLElement => target.querySelector<HTMLElement>('.pwr')!;
    await until('the power section', () => !!section() && section().textContent!.includes('Z-100'));
    expect(section().classList.contains('pwr--stale')).toBe(false);
    m.drop();
    await until('the stale mark', () => section().classList.contains('pwr--stale'));
    expect(section().textContent).toContain('Z-100');
    await until('the reconnect', () => !section().classList.contains('pwr--stale'));
    flushSync();
  });
});
