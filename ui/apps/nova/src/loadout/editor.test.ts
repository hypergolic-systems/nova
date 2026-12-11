// @vitest-environment happy-dom
// The tank loadout editor as a player meets it, on the in-memory mock of
// the topic channel: what it shows of each kind of tank, and every change
// it can make. (The arithmetic is tested in loadout.test.ts; the same
// editor against the real server is in staging/server-e2e.test.ts.)

import { TopicClient, type SocketLike } from '@nova/topic-client/core';
import { afterEach, describe, expect, it } from 'vitest';
import { MockHost } from '../../../../packages/topic-client/mock/session';
import { mountStack, until, type Stack } from '../staging/test/driver';

let live: { client: TopicClient; stack: Stack }[] = [];
afterEach(() => {
  for (const { client, stack } of live) {
    stack.destroy();
    client.destroy();
  }
  live = [];
});

function open(fixture: string, opts: { connect?: boolean; catalog?: boolean } = {}) {
  const host = new MockHost(() => performance.now() / 1000);
  host.world.openCraft(fixture);
  host.world.serveCatalog = opts.catalog !== false;
  host.world.drain();
  const commands: number[] = [];
  let drop = (): void => {};
  const client = new TopicClient({
    createSocket: () => {
      const socket: SocketLike = {
        binaryType: '',
        onopen: null, onmessage: null, onclose: null, onerror: null,
        send: (bytes) => session.receive(bytes),
        close: () => host.disconnect(session),
      };
      const session = host.connect((bytes) => socket.onmessage?.({ data: bytes }), () => socket.onclose?.({}));
      queueMicrotask(() => socket.onopen?.({}));
      drop = () => {
        host.disconnect(session);
        socket.onclose?.({});
      };
      return socket;
    },
  });
  // Count the loadout commands the server is asked to carry out.
  const craft = host.world.craft;
  if (craft) {
    const real = craft.setTankLoadout.bind(craft);
    craft.setTankLoadout = (parts, tanks) => {
      commands.push(parts.length);
      return real(parts, tanks);
    };
  }
  if (opts.connect !== false) client.connect('mem://mock');
  const stack = mountStack(client);
  live.push({ client, stack });
  return { host, client, stack, tanks: stack.tanks, commands, drop: () => drop() };
}

async function ready(fixture = 'tanks', opts: { catalog?: boolean } = {}) {
  const o = open(fixture, opts);
  await until(`${fixture} to be drawn`, () => o.tanks.all().length > 0 && !/Waiting for nova-server\.$/.test(o.tanks.all()));
  return o;
}
/** Wait for the tank's change to be answered and drawn. */
const settled = (o: { tanks: Stack['tanks'] }, tank: string, what: string, cond: () => boolean = () => true) =>
  until(what, () => !o.tanks.busy(tank) && cond());

const CRYO = 'CT-2 Cryogenic Tank';
/** What the mock server holds for a part's tanks. */
const held = (o: { host: MockHost }, id: number) => {
  const p = o.host.world.craft!.parts.find((x) => x.id === id)!;
  return (p.tanks ?? (p.auto ? [] : p.defaultTanks)).map((t) => `${t.resource} ${t.capacity} ${t.tier}`);
};

describe('what the loadout editor shows', () => {
  it('lists the craft\'s tanks, a symmetry group loaded alike as one row, with what each holds and how full its volume is', async () => {
    const { tanks } = await ready();
    expect(tanks.rows()).toEqual([
      'CT-2 Cryogenic Tank LH₂ + LOX 95%',
      'FL-R25 RCS Fuel Tank N₂H₄ 100%',
      'PB-X150 Xenon Container Xe 100%',
      'FL-T400 Fuel Tank ×2 RP1 + LOX 100%',
      'CT-2 Cryogenic Tank 1 of 2 LH₂ + LOX 95%',
      'CT-2 Cryogenic Tank 1 of 2 CH₄ + LOX 84%',
      'FL-T400 Fuel Tank Not loaded yet 0%',
    ]);
    expect(tanks.all()).toContain('every tank launches full');
  });

  it('opens a tank to its slices, what is free, and what it weighs, from the catalogue', async () => {
    const { tanks } = await ready();
    tanks.open(CRYO);
    expect(tanks.slices(CRYO)).toEqual(['LH₂ 1800 BAC', 'LOX 760 MLI']);
    const text = tanks.text(CRYO);
    expect(text).toContain('+90 L insulation');
    expect(text).toContain('150 L free of 2.80 kL');
    expect(text).toMatch(/Dry 350 kg Propellant 1\.04 t Loaded 1\.39 t/);
    // The bar is the tank to scale: capacity and insulation of each slice.
    const widths = [...document.querySelectorAll<HTMLElement>('.te__seg')].map((s) => parseFloat(s.style.width));
    expect(widths[0]).toBeCloseTo((1890 / 2800) * 100, 6);
    expect(widths[1]).toBeCloseTo((760 / 2800) * 100, 6);
  });

  it('offers insulation only where it matters, and only the resources the tank may hold', async () => {
    const { tanks } = await ready();
    tanks.open('FL-T400');
    // Kerosene is storable: no tiers. Oxygen boils off: tiers.
    expect(tanks.slices('FL-T400')).toEqual(['RP1 800', 'LOX 1200 MLI']);
    tanks.open('PB-X150');
    expect(tanks.text('PB-X150')).not.toContain('Add');
    tanks.open(CRYO);
    expect(tanks.text(CRYO)).toMatch(/Add ?CH₄ ?RP1 ?N₂H₄ ?Xe/);
    // Electric charge is in the catalogue and is not a thing for a tank.
    expect(tanks.text(CRYO)).not.toContain('EC');
  });

  it('says why there is nothing to show, in each case there is nothing', async () => {
    expect((await ready('none')).tanks.all()).toBe('No craft is open in the editor.');
    expect((await ready('probe')).tanks.all()).toBe('No tanks on this craft.');
    const offline = open('tanks', { connect: false });
    await until('offline text', () => offline.tanks.all().includes('no server address is known'));
    expect(open('tanks').tanks.all()).toBe('Waiting for nova-server.');
  });

  it('shows a loadout it cannot yet change while the catalogue has not arrived', async () => {
    const { tanks, commands } = await ready('tanks', { catalog: false });
    tanks.open(CRYO);
    expect(tanks.slices(CRYO)).toEqual(['LH₂ 1800', 'LOX 760']);
    expect(tanks.text(CRYO)).toContain('the loadout can be read, not changed');
    expect([...document.querySelectorAll<HTMLButtonElement>('.te button')].every((b) => b.disabled)).toBe(true);
    expect(document.querySelector<HTMLInputElement>('.te__input')!.disabled).toBe(true);
    expect(commands).toEqual([]);
  });

  it('lights in the scene the parts a row stands for', async () => {
    const { stack } = await ready();
    const row = [...document.querySelectorAll('.tl__tank')].find((t) => t.textContent?.includes('FL-T400'))!;
    row.dispatchEvent(new Event('pointerenter'));
    row.dispatchEvent(new Event('pointerleave'));
    expect(stack.highlighted.map((p) => p.length)).toEqual([2, 0]);
  });
});

describe('changing a loadout', () => {
  it('sets a capacity typed into the field, on the server, and redraws from its answer', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.tanks.type(CRYO, 'LOX', '500');
    await settled(o, CRYO, 'the change', () => o.tanks.slices(CRYO)[1] === 'LOX 500 MLI');
    expect(o.tanks.text(CRYO)).toContain('410 L free');
    expect(o.tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH₂ + LOX 85%');
    expect(o.commands).toEqual([1]);
  });

  it('sends nothing for a capacity that is not one, or that is what the tank holds already', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    for (const text of ['', '0', '-5', '760', 'abc']) o.tanks.type(CRYO, 'LOX', text);
    expect(o.commands).toEqual([]);
    expect(o.tanks.slices(CRYO)[1]).toBe('LOX 760 MLI');
  });

  it('changes insulation, fills what is free, adds a resource, removes one, and returns to the default', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);

    tanks.click(CRYO, 'ZBO', 'LH₂');
    await settled(o, CRYO, 'the tier', () => tanks.slices(CRYO)[0] === 'LH₂ 1800 ZBO');
    expect(tanks.text(CRYO)).toContain('+180 L insulation');
    expect(tanks.text(CRYO)).toContain('60 L free');

    tanks.click(CRYO, 'RP1');
    await settled(o, CRYO, 'the new slice', () => tanks.slices(CRYO).length === 3);
    expect(tanks.slices(CRYO)[2]).toBe('RP1 60');
    expect(tanks.text(CRYO)).toContain('0 L free');
    expect(tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH₂ + LOX + RP1 100%');

    tanks.click(CRYO, 'Remove', 'LOX');
    await settled(o, CRYO, 'the removal', () => tanks.slices(CRYO).length === 2);
    expect(tanks.text(CRYO)).toContain('760 L free');

    tanks.click(CRYO, 'Fill', 'RP1');
    await settled(o, CRYO, 'the fill', () => tanks.slices(CRYO)[1] === 'RP1 820');

    // Back to automatic loading: for the engine under it, which burns
    // methane and oxygen four to five, filling the tank.
    tanks.click(CRYO, 'Auto');
    await settled(o, CRYO, 'the automatic loadout', () => tanks.slices(CRYO).length === 2 && tanks.slices(CRYO)[0].startsWith('CH₄'));
    expect(tanks.slices(CRYO)).toEqual(['CH₄ 1244.4 MLI', 'LOX 1555.6 MLI']);
    expect(tanks.text(CRYO)).toContain('0 L free');
    expect(o.commands).toEqual([1, 1, 1, 1, 1]);
  });

  it('shows a tank no engine has been connected to as not loaded yet, and loads one for its engine on request', async () => {
    const o = await ready();
    const { tanks } = o;
    const waiting = o.host.world.craft!.parts.find((p) => p.name === 'tank' && p.symmetry.length === 0)!;
    expect(tanks.rows()[6]).toBe('FL-T400 Fuel Tank Not loaded yet 0%');
    tanks.open('FL-T400 Fuel Tank Not loaded');
    expect(tanks.text('FL-T400 Fuel Tank Not loaded')).toContain('Not loaded yet. It is loaded for the first engine connected to it; left like this it launches empty.');
    // Nothing draws from it: the server says so, and it stays as it was.
    tanks.click('FL-T400 Fuel Tank Not loaded', 'For engine');
    await settled(o, 'FL-T400 Fuel Tank Not loaded', 'the refusal', () => tanks.text('FL-T400 Fuel Tank Not loaded').includes('Not done.'));
    expect(tanks.text('FL-T400 Fuel Tank Not loaded')).toContain('Not done. No engine draws from FL-T400 Fuel Tank.');
    expect(waiting.tanks).toBeUndefined();

    // A tank the player has loaded their own way, given back to its engine.
    tanks.open(CRYO);
    tanks.click(CRYO, 'For engine');
    await settled(o, CRYO, 'the engine\'s loadout', () => tanks.slices(CRYO)[0]?.startsWith('CH₄'));
    expect(tanks.slices(CRYO)).toEqual(['CH₄ 1244.4 MLI', 'LOX 1555.6 MLI']);
  });

  it('never empties a tank: its last slice cannot be removed', async () => {
    const { tanks } = await ready();
    tanks.open('FL-R25');
    expect(() => tanks.click('FL-R25', 'Remove', 'N₂H₄')).toThrow(/no enabled button/);
  });

  it('loads a whole symmetry group in one command', async () => {
    const o = await ready();
    const pair = o.host.world.craft!.parts.filter((p) => p.name === 'tank' && p.symmetry.length > 0).map((p) => p.id);
    expect(pair).toHaveLength(2);
    o.tanks.open('FL-T400');
    o.tanks.type('FL-T400', 'RP1', '500');
    await settled(o, 'FL-T400', 'the change', () => o.tanks.slices('FL-T400')[0] === 'RP1 500');
    expect(o.commands).toEqual([2]);
    for (const id of pair) expect(held(o, id)).toEqual(['RP-1 500 0', 'Liquid Oxygen 1200 0']);
    // Still one row: the pair is still loaded alike.
    expect(o.tanks.rows()[3]).toBe('FL-T400 Fuel Tank ×2 RP1 + LOX 85%');
  });

  it('changes only the member shown when a group is loaded differently', async () => {
    const o = await ready();
    const [a, b] = o.host.world.craft!.parts.filter((p) => p.name === 'cryoTank' && p.symmetry.length > 0).map((p) => p.id);
    const before = held(o, a);
    // Two rows read alike up to their contents: this one is found by what it holds.
    [...document.querySelectorAll<HTMLElement>('.tl__row')].find((r) => r.textContent?.includes('CH₄'))!.click();
    await until('the editor to open', () => !!document.querySelector('.te__input'));
    const field = [...document.querySelectorAll<HTMLInputElement>('.te__input')].find((i) => i.getAttribute('aria-label')?.startsWith('Methane'))!;
    field.value = '900';
    field.dispatchEvent(new Event('input', { bubbles: true }));
    field.dispatchEvent(new Event('blur'));
    await until('the change', () => held(o, b)[0] === 'Methane 900 3');
    expect(o.commands).toEqual([1]);
    expect(held(o, a)).toEqual(before);
  });
});

describe('a change that is not made', () => {
  it('gives the server\'s reason inside the tank, changes nothing, and can be dismissed', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    tanks.click(CRYO, 'Fill', 'LOX');
    await settled(o, CRYO, 'the fill', () => tanks.slices(CRYO)[1] === 'LOX 910 MLI');
    // Zero boil-off insulation on a full tank: there is no room for it.
    tanks.click(CRYO, 'ZBO', 'LH₂');
    await settled(o, CRYO, 'the refusal', () => tanks.text(CRYO).includes('Not done.'));
    expect(tanks.text(CRYO)).toContain('Not done. 2890.0 L with its insulation is more than the 2800.0 L CT-2 Cryogenic Tank has room for.');
    expect(tanks.slices(CRYO)).toEqual(['LH₂ 1800 BAC', 'LOX 910 MLI']);
    // Only that tank says so.
    tanks.open('FL-T400');
    expect(tanks.text('FL-T400')).not.toContain('Not done.');
    tanks.click(CRYO, 'Dismiss');
    expect(tanks.text(CRYO)).not.toContain('Not done.');
  });

  it('holds still while the answer is on its way: nothing optimistic, no second change anywhere', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    tanks.open('FL-T400');
    o.host.world.commandDelayMs = 60;
    tanks.click(CRYO, 'ZBO', 'LH₂');
    expect(tanks.busy(CRYO)).toBe(true);
    expect(tanks.busy('FL-T400')).toBe(false);
    expect(tanks.slices(CRYO)[0]).toBe('LH₂ 1800 BAC');
    // Every control of every tank waits for it.
    expect([...document.querySelectorAll<HTMLButtonElement>('.te button')].every((b) => b.disabled)).toBe(true);
    tanks.type('FL-T400', 'RP1', '500');
    await settled(o, CRYO, 'the answer', () => tanks.slices(CRYO)[0] === 'LH₂ 1800 ZBO');
    expect(o.commands).toEqual([1]);
    expect(tanks.slices('FL-T400')[0]).toBe('RP1 800');
  });

  it('says the connection is lost and takes no changes, keeping the last loadout on show', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.drop();
    await until('the stale text', () => o.tanks.all().includes('Connection lost.'));
    expect(o.tanks.slices(CRYO)).toEqual(['LH₂ 1800 BAC', 'LOX 760 MLI']);
    expect([...document.querySelectorAll<HTMLButtonElement>('.te button')].every((b) => b.disabled)).toBe(true);
    await until('the reconnect', () => !o.tanks.all().includes('Connection lost.'));
    expect([...document.querySelectorAll<HTMLButtonElement>('.te button')].some((b) => !b.disabled)).toBe(true);
  });
});
