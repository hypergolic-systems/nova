// @vitest-environment happy-dom
// The tank loadout editor as a player meets it, on the in-memory mock of
// the topic channel: what it shows of each kind of tank, every change it can
// make, what insulation would do before it is chosen, and balancing for an
// engine. (The arithmetic is tested in loadout.test.ts; the same
// editor against the real server is in staging/server-e2e.test.ts.)

import { TopicClient, type SocketLike } from '@nova/topic-client/core';
import { afterEach, describe, expect, it } from 'vitest';
import { flushSync } from 'svelte';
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
    craft.setTankLoadout = (parts, tanks, automatic) => {
      commands.push(parts.length);
      return real(parts, tanks, automatic);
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
  it('lists the craft\'s tanks, a symmetry group loaded alike as one row, with what each holds and how full it starts (TANK-34, TANK-41)', async () => {
    const { tanks } = await ready();
    expect(tanks.rows()).toEqual([
      'CT-2 Cryogenic Tank LH₂ + LOX 100%',
      'FL-R25 RCS Fuel Tank N₂H₄ 100%',
      'PB-X150 Xenon Container Xe 100%',
      'FL-T400 Fuel Tank ×2 RP1 + LOX 100%',
      'CT-2 Cryogenic Tank 1 of 2 LH₂ + LOX 100%',
      'CT-2 Cryogenic Tank 1 of 2 CH₄ + LOX 100%',
      'FL-T400 Fuel Tank no engine draws from it empty',
    ]);
    expect(tanks.all()).toContain('1 not loaded: it launches empty');
  });

  it('draws the tank volume to scale: each tank with its capacity, its insulation, and what is free', async () => {
    const { tanks } = await ready();
    tanks.open(CRYO);
    expect(tanks.loadout(CRYO)).toEqual(['LH₂ 1800 BAC', 'LOX 760 MLI']);
    const segs = [...document.querySelectorAll<HTMLElement>('.te__seg')];
    expect(segs.map((s) => s.querySelector('.te__label--ink')!.textContent!.replace(/\s+/g, ' ').trim())).toEqual(['LH₂ 1800 L', 'LOX 760 L']);
    const widths = segs.map((s) => parseFloat(s.style.width));
    expect(widths[0]).toBeCloseTo((1890 / 2800) * 100, 6);
    expect(widths[1]).toBeCloseTo((760 / 2800) * 100, 6);
    // 150 L of 2 800 L is free: a tile, and the line under the tanks.
    expect(document.querySelector('.te__freetile')?.getAttribute('title')).toBe('150 L of the tank volume is free');
    const text = tanks.text(CRYO);
    expect(text).toContain('150 L free of 2.80 kL');
    // Each tank's own mass, and the part's.
    expect(text).toContain('126 kg');
    expect(text).toContain('912 kg');
    expect(text).toMatch(/Dry 350 kg Propellant 1\.04 t Loaded 1\.39 t/);
  });

  it('offers insulation only where it matters, and only fluids the tank may hold', async () => {
    const { tanks } = await ready();
    tanks.open('FL-T400');
    // Kerosene is storable: no tiers. Oxygen boils off: tiers.
    expect(tanks.loadout('FL-T400')).toEqual(['RP1 800', 'LOX 1200 MLI']);
    tanks.open(CRYO);
    // Not electric charge, and not a solid motor's grain: neither is a fluid.
    expect(tanks.text(CRYO)).toMatch(/Add ?CH₄ ?RP1 ?N₂H₄ ?Xe ?Dry/);
  });

  it('offers a tank whose contents are fixed neither another resource nor an engine', async () => {
    const { tanks } = await ready();
    tanks.open('PB-X150');
    const text = tanks.text('PB-X150');
    expect(text).not.toContain('Add');
    expect(text).not.toContain('Change');
    expect(text).not.toContain('Balance');
    expect(text).toContain('This part\'s contents are fixed');
    expect(tanks.engines('PB-X150')).toEqual([]);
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
    expect(tanks.loadout(CRYO)).toEqual(['LH₂ 1800', 'LOX 760']);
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
    await settled(o, CRYO, 'the change', () => o.tanks.loadout(CRYO)[1] === 'LOX 500 MLI');
    expect(o.tanks.text(CRYO)).toContain('410 L free');
    expect(o.tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH₂ + LOX 100%');
    expect(o.commands).toEqual([1]);
  });

  it('sends nothing for a capacity that is not one, or that is what the tank holds already', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    for (const text of ['', '0', '-5', '760', 'abc']) o.tanks.type(CRYO, 'LOX', text);
    expect(o.commands).toEqual([]);
    expect(o.tanks.loadout(CRYO)[1]).toBe('LOX 760 MLI');
  });

  it('changes a tier in the room the tank already takes: it holds less, nothing else moves, and it always fits', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    tanks.click(CRYO, 'Fill', 'LOX');
    await settled(o, CRYO, 'the fill', () => tanks.loadout(CRYO)[1] === 'LOX 910 MLI');
    expect(tanks.text(CRYO)).toContain('0 L free');
    // A full tank, and zero boil-off insulation all the same: the
    // hydrogen's 1 890 L of room holds 1 718.2 L under it.
    tanks.click(CRYO, 'ZBO', 'LH₂');
    await settled(o, CRYO, 'the tier', () => tanks.loadout(CRYO)[0] === 'LH₂ 1718.2 ZBO');
    expect(tanks.loadout(CRYO)[1]).toBe('LOX 910 MLI');
    expect(tanks.text(CRYO)).not.toContain('Not done.');
    // And back: what it held before.
    tanks.click(CRYO, 'BAC', 'LH₂');
    await settled(o, CRYO, 'the tier', () => tanks.loadout(CRYO)[0] === 'LH₂ 1800 BAC');
  });

  it('fills what is free, adds a resource, gives a tank to another resource, removes one', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);

    tanks.click(CRYO, 'RP1');
    await settled(o, CRYO, 'the new tank', () => tanks.loadout(CRYO).length === 3);
    expect(tanks.loadout(CRYO)[2]).toBe('RP1 150');
    expect(tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH₂ + LOX + RP1 100%');

    // Hydrogen's tank to methane: the same litres, and the same cooler,
    // since methane boils off too.
    tanks.click(CRYO, 'Change', 'LH₂');
    expect(tanks.text(CRYO)).toMatch(/Change LH₂ to ?CH₄ ?N₂H₄ ?Xe/);
    tanks.click(CRYO, 'CH₄');
    await settled(o, CRYO, 'the change', () => tanks.loadout(CRYO)[0] === 'CH₄ 1800 BAC');
    // And to hydrazine: storable, and the tank keeps its insulation
    // tier all the same (TANK-38), so no room comes free.
    tanks.click(CRYO, 'Change', 'CH₄');
    tanks.click(CRYO, 'N₂H₄');
    await settled(o, CRYO, 'the change', () => tanks.loadout(CRYO)[0] === 'N₂H₄ 1800');
    expect(tanks.text(CRYO)).toContain('0 L free');
    expect(held(o, o.host.world.craft!.parts.find((p) => p.name === 'cryoTank')!.id)[0]).toBe('Hydrazine 1800 2');

    tanks.click(CRYO, 'Remove', 'LOX');
    await settled(o, CRYO, 'the removal', () => tanks.loadout(CRYO).length === 2);
    tanks.click(CRYO, 'Fill', 'RP1');
    await settled(o, CRYO, 'the fill', () => tanks.loadout(CRYO)[1] === 'RP1 910');
    expect(o.commands).toEqual([1, 1, 1, 1, 1]);
  });

  it('TANK-39: the last tank can be removed, and the tank volume is then empty by the player\'s choice', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open('FL-R25');
    tanks.click('FL-R25', 'Remove', 'N₂H₄');
    await settled(o, 'FL-R25', 'the removal', () => tanks.loadout('FL-R25').length === 0);
    expect(tanks.text('FL-R25')).toContain('emptied by hand');
    const mono = o.host.world.craft!.parts.find((p) => p.name === 'monoTank')!;
    expect(mono.tanks).toEqual([]);
    // Reset hands it back: what the part comes with, full.
    tanks.click('FL-R25', 'Reset');
    await settled(o, 'FL-R25', 'the reset', () => tanks.loadout('FL-R25').length === 1);
    expect(held(o, mono.id)).toEqual(['Hydrazine 250 0']);
  });

  it('TANK-41: a tank starts with the amount typed, or empty, or full, and its mass follows', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    const cryo = o.host.world.craft!.parts.find((p) => p.name === 'cryoTank')!;
    const amounts = () => (cryo.tanks ?? []).map((t) => t.amount);
    const field = () => [...document.querySelectorAll<HTMLInputElement>('input[aria-label="Liquid Oxygen starting amount, litres"]')][0];
    expect(field().value).toBe('760');
    field().value = '380';
    field().dispatchEvent(new Event('input', { bubbles: true }));
    field().dispatchEvent(new FocusEvent('blur'));
    await settled(o, CRYO, 'the amount', () => amounts()[1] === 380);
    expect(tanks.text(CRYO)).toContain('456 kg');
    tanks.click(CRYO, 'Empty', 'LOX');
    await settled(o, CRYO, 'empty', () => amounts()[1] === 0);
    tanks.click(CRYO, 'Full', 'LOX');
    await settled(o, CRYO, 'full', () => amounts()[1] === 760);
    // Resized, it stays as full as it was.
    field().value = '190';
    field().dispatchEvent(new Event('input', { bubbles: true }));
    field().dispatchEvent(new FocusEvent('blur'));
    await settled(o, CRYO, 'a quarter', () => amounts()[1] === 190);
    tanks.type(CRYO, 'LOX', '400');
    await settled(o, CRYO, 'the resize', () => tanks.loadout(CRYO)[1] === 'LOX 400 MLI');
    expect(amounts()[1]).toBe(100);
  });

  it('loads a whole symmetry group in one command', async () => {
    const o = await ready();
    const pair = o.host.world.craft!.parts.filter((p) => p.name === 'tank' && p.symmetry.length > 0).map((p) => p.id);
    expect(pair).toHaveLength(2);
    o.tanks.open('FL-T400');
    o.tanks.type('FL-T400', 'RP1', '500');
    await settled(o, 'FL-T400', 'the change', () => o.tanks.loadout('FL-T400')[0] === 'RP1 500');
    expect(o.commands).toEqual([2]);
    for (const id of pair) expect(held(o, id)).toEqual(['RP-1 500 0', 'Liquid Oxygen 1200 0']);
    // Still one row: the pair is still loaded alike.
    expect(o.tanks.rows()[3]).toBe('FL-T400 Fuel Tank ×2 RP1 + LOX 100%');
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

describe('what insulation does, before it is chosen', () => {
  it('shows the tier a tank has: what it holds, the hardware\'s room, and each cooler stage\'s loss, power and heat', async () => {
    const { tanks } = await ready();
    tanks.open(CRYO);
    const lines = tanks.thermal(CRYO, 'LH₂');
    expect(lines[0]).toBe('Broad-area cooling holds 1800 L, hardware 90 L');
    // Percent of capacity a day of 86 400 s; the cooler's draw in watts for this tank.
    expect(lines[1]).toBe('cooler off | 4.320 %/d');
    expect(lines[2]).toMatch(/^cooler on \| 0\.432 %\/d \| EC \d+\.\d W \| heat \d+\.\d W$/);
    expect(tanks.thermal(CRYO, 'LOX')).toEqual(['Multi-layer insulation holds 760 L', 'no cooler | 1.037 %/d']);
    tanks.open('FL-R25');
    expect(tanks.text('FL-R25')).not.toContain('%/d');
  });

  it('shows the tier pointed at instead, with what the tank would hold under it, and sends nothing', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    tanks.point(CRYO, 'LH₂', 'ZBO');
    const zbo = tanks.thermal(CRYO, 'LH₂');
    expect(zbo[0]).toBe('Zero boil-off holds 1718.2 L, hardware 171.8 L');
    expect(zbo.slice(1).map((l) => l.split(' | ')[0])).toEqual(['cooler off', 'stage 1', 'stage 2']);
    expect(zbo[3]).toMatch(/^stage 2 \| 0\.000 %\/d \| EC /);
    expect(document.querySelector('.te__tierinfo--preview')).not.toBeNull();
    tanks.point(CRYO, 'LH₂', 'MLI');
    expect(tanks.thermal(CRYO, 'LH₂')).toEqual(['Multi-layer insulation holds 1890 L', 'no cooler | 43.200 %/d']);
    tanks.point(CRYO, 'LH₂', 'Heavy MLI');
    expect(tanks.thermal(CRYO, 'LH₂')).toEqual(['Heavy multi-layer insulation holds 1800 L, hardware 90 L', 'no cooler | 4.320 %/d']);
    tanks.point(CRYO, 'LH₂', null);
    expect(tanks.thermal(CRYO, 'LH₂')[0]).toBe('Broad-area cooling holds 1800 L, hardware 90 L');
    expect(document.querySelector('.te__tierinfo--preview')).toBeNull();
    expect(o.commands).toEqual([]);
    expect(tanks.loadout(CRYO)[0]).toBe('LH₂ 1800 BAC');
  });
});

describe('balancing a tank for an engine', () => {
  const CRYO2 = 'CT-2 Cryogenic Tank';
  const FUEL = 'FL-T400 Fuel Tank';

  it('lists the engines that draw from the tank, the server\'s choice first, and says which it is balanced for', async () => {
    const { tanks } = await ready('engines');
    tanks.open(FUEL);
    // The server balanced this tank for the first engine to fire.
    expect(tanks.loadout(FUEL)).toEqual(['CH₄ 888.9 MLI', 'LOX 1111.1 MLI']);
    expect(tanks.engines(FUEL)).toEqual([
      'LV-909 "Terrier" Liquid Fuel Engine stage 3 CH₄ 44% + LOX 56% balanced for this',
      'LV-T45 "Swivel" Liquid Fuel Engine stage 3 RP1 40% + LOX 60% Balance',
    ]);
    expect(tanks.text(FUEL)).toContain('Automatic leaves it to the server: balanced for LV-909 "Terrier" Liquid Fuel Engine, the first of these to fire.');
  });

  it('balances it for the engine chosen, and says so until it is changed by hand', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    tanks.open(FUEL);
    tanks.balance(FUEL, 'LV-T45');
    await settled(o, FUEL, 'the kerosene', () => tanks.loadout(FUEL)[0]?.startsWith('RP1'));
    expect(tanks.loadout(FUEL)).toEqual(['RP1 800', 'LOX 1200 MLI']);
    expect(tanks.engines(FUEL).map((e) => e.replace(/^.*% /, ''))).toEqual(['Balance', 'balanced for this']);
    // A capacity typed: it is the player's loadout now, balanced for neither.
    tanks.type(FUEL, 'RP1', '700');
    await settled(o, FUEL, 'the change', () => tanks.loadout(FUEL)[0] === 'RP1 700');
    expect(tanks.engines(FUEL).map((e) => e.replace(/^.*% /, ''))).toEqual(['Balance', 'Balance']);
    // Automatic hands it back: the server's choice, the first to fire.
    tanks.click(FUEL, 'Automatic');
    await settled(o, FUEL, 'the methane', () => tanks.loadout(FUEL)[0]?.startsWith('CH₄'));
    expect(tanks.engines(FUEL)[0]).toMatch(/balanced for this$/);
  });

  it('keeps the insulation chosen for what stays in the tank, and says nothing of losing it', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    tanks.open(CRYO2);
    // Oxygen under zero boil-off, in its own room; then balanced for the
    // methane engine: oxygen stays and keeps its tier, methane arrives plain.
    tanks.click(CRYO2, 'ZBO', 'LOX');
    await settled(o, CRYO2, 'the tier', () => tanks.loadout(CRYO2)[1]?.endsWith('ZBO'));
    expect(tanks.text(CRYO2)).not.toMatch(/discard|(tier|insulation)[^.]*(dropped|lost)/i);
    tanks.balance(CRYO2, 'LV-909');
    await settled(o, CRYO2, 'the balance', () => tanks.loadout(CRYO2).some((s) => s.startsWith('CH₄')));
    expect(tanks.loadout(CRYO2).find((s) => s.startsWith('LOX'))).toMatch(/ZBO$/);
    expect(tanks.loadout(CRYO2).find((s) => s.startsWith('CH₄'))).toMatch(/MLI$/);
    expect(tanks.text(CRYO2)).toContain('0 L free');
  });

  it('lists no engine for a tank none draws from, though the craft has engines', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    const EMPTY = 'FL-T400 Fuel Tank no engine';
    tanks.open(EMPTY);
    const text = tanks.text(EMPTY);
    expect(text).toContain('Nothing in it yet');
    expect(text).toContain('No engine draws from this tank: none leaves the craft in the same stage.');
    expect(text).toContain('Left like this it launches empty.');
    expect(tanks.engines(EMPTY)).toEqual([]);
    // Already automatic: there is no button to make it so.
    expect(text).toContain('Automatic is on');
    expect(() => tanks.click(EMPTY, 'Automatic')).toThrow(/no enabled button/);
    // Filled by hand instead: it is the player's from then on.
    expect(text).toContain('Or fill it by hand');
    tanks.click(EMPTY, 'RP1');
    await until('the tank', () => tanks.rows().at(-1) === 'FL-T400 Fuel Tank RP1 100%');
    expect(tanks.all()).toContain('every tank launches full');
  });

  it('says there is no engine yet, where there is none', async () => {
    const { tanks } = await ready('no-engine');
    expect(tanks.rows().slice(0, 2)).toEqual(['FL-T400 Fuel Tank no engine yet empty', 'CT-2 Cryogenic Tank no engine yet empty']);
    expect(tanks.all()).toContain('2 not loaded: they launch empty');
    tanks.open('FL-T400');
    expect(tanks.text('FL-T400')).toContain('There is no engine on the craft yet. This tank is balanced for the first one that comes to draw from it.');
    expect(tanks.engines('FL-T400')).toEqual([]);
    expect(tanks.text('FL-T400')).toContain('No engine draws from this tank: a solid motor carries its own propellant.');
  });
});

describe('a change that is not made', () => {
  it('gives the server\'s reason inside the tank, changes nothing, and can be dismissed', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    // More oxygen than the tank has room for.
    tanks.type(CRYO, 'LOX', '2000');
    await settled(o, CRYO, 'the refusal', () => tanks.text(CRYO).includes('Not done.'));
    expect(tanks.text(CRYO)).toContain('Not done. 3890.0 L with its insulation is more than the 2800.0 L CT-2 Cryogenic Tank has room for.');
    expect(tanks.loadout(CRYO)).toEqual(['LH₂ 1800 BAC', 'LOX 760 MLI']);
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
    expect(tanks.loadout(CRYO)[0]).toBe('LH₂ 1800 BAC');
    // Every control of every tank waits for it.
    expect([...document.querySelectorAll<HTMLButtonElement>('.te button')].every((b) => b.disabled)).toBe(true);
    tanks.type('FL-T400', 'RP1', '500');
    await settled(o, CRYO, 'the answer', () => tanks.loadout(CRYO)[0] === 'LH₂ 1718.2 ZBO');
    expect(o.commands).toEqual([1]);
    expect(tanks.loadout('FL-T400')[0]).toBe('RP1 800');
  });

  it('says the connection is lost and takes no changes, keeping the last loadout on show', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.drop();
    await until('the stale text', () => o.tanks.all().includes('Connection lost.'));
    expect(o.tanks.loadout(CRYO)).toEqual(['LH₂ 1800 BAC', 'LOX 760 MLI']);
    expect([...document.querySelectorAll<HTMLButtonElement>('.te button')].every((b) => b.disabled)).toBe(true);
    await until('the reconnect', () => !o.tanks.all().includes('Connection lost.'));
    expect([...document.querySelectorAll<HTMLButtonElement>('.te button')].some((b) => !b.disabled)).toBe(true);
  });
});

describe('starting amounts and an emptied tank (TANK-41, TANK-39)', () => {
  /** A track as wide as 100 px from x = 0, since the test DOM lays nothing out. */
  function track(tank: Element): HTMLElement {
    const el = tank.querySelector<HTMLElement>('.te__track')!;
    el.getBoundingClientRect = () => ({ left: 0, right: 100, width: 100, top: 0, bottom: 14, height: 14, x: 0, y: 0, toJSON: () => ({}) });
    return el;
  }
  const pointer = (type: string, x: number) => new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, button: 0, pointerId: 7 });

  it('says how full each tank starts, tells an emptied tank from one not loaded yet, and counts both', async () => {
    const o = await ready('amounts');
    expect(o.tanks.rows()).toEqual([
      'CT-2 Cryogenic Tank LH₂ + LOX 54%',
      'FL-T400 Fuel Tank CH₄ + LOX 56%',
      'FL-T400 Fuel Tank emptied by hand empty',
      'FL-T400 Fuel Tank no engine draws from it empty',
    ]);
    expect(o.tanks.all()).toContain('1 not loaded: it launches empty; 1 emptied by hand; 2 start part full');
    // Open, the two empty tanks are drawn differently: an outline waiting
    // for the server, and the empty track the player chose.
    o.tanks.open('FL-T400 Fuel Tank emptied');
    o.tanks.open('FL-T400 Fuel Tank no engine');
    const bars = [...document.querySelectorAll('.te__bar')];
    expect(bars.map((b) => [b.classList.contains('te__bar--emptied'), b.classList.contains('te__bar--unloaded'), b.textContent!.trim()])).toEqual([
      [true, false, 'Emptied by hand'],
      [false, true, 'Nothing in it yet'],
    ]);
    expect(o.tanks.text('FL-T400 Fuel Tank emptied')).toContain('emptied by hand and launches empty');
  });

  it('draws each tank solid as far as it starts filled, and gives the amount, its share and its mass', async () => {
    const o = await ready('amounts');
    o.tanks.open(CRYO);
    expect(o.tanks.amounts(CRYO)).toEqual(['LH₂ 1200 L 67%', 'LOX 190 L 25%']);
    const amt = [...document.querySelectorAll<HTMLElement>('.te__amt')].map((a) => parseFloat(a.style.width));
    expect(amt[0]).toBeCloseTo((1200 / 1800) * 100, 6);
    expect(amt[1]).toBeCloseTo(25, 6);
    // Mass follows the amounts: 1200 L × 0.07 + 190 L × 1.2.
    expect(o.tanks.text(CRYO)).toContain('Propellant 312 kg');
    const sliders = [...document.querySelectorAll('.te__track')];
    expect(sliders.map((s) => [s.getAttribute('role'), s.getAttribute('aria-valuenow'), s.getAttribute('aria-valuetext')])).toEqual([
      ['slider', '1200', '1200 litres, 67% of 1800'],
      ['slider', '190', '190 litres, 25% of 760'],
    ]);
  });

  it('sets an amount by dragging, with the moves heard on the document, and sends one command on release', async () => {
    const o = await ready('amounts');
    o.tanks.open(CRYO);
    const lox = [...document.querySelectorAll('.te__tank')][1];
    const t = track(lox);
    const before = o.commands.length;
    t.dispatchEvent(pointer('pointerdown', 50));
    flushSync();
    // Drawn under the pointer at once, nothing sent.
    expect(o.tanks.amounts(CRYO)[1]).toBe('LOX 380 L 50%');
    // As KSP's browser delivers them: to the document, not the element.
    document.dispatchEvent(pointer('pointermove', 80));
    flushSync();
    expect(o.tanks.amounts(CRYO)[1]).toBe('LOX 608 L 80%');
    expect(o.commands.length).toBe(before);
    document.dispatchEvent(pointer('pointerup', 80));
    await settled(o, CRYO, 'the amount', () => held(o, 3).length > 0 && o.host.world.craft!.parts[1].tanks![1].amount === 608);
    expect(o.commands.length).toBe(before + 1);
    expect(o.tanks.amounts(CRYO)[1]).toBe('LOX 608 L 80%');
    // Dragged past the end: full, exactly; a cancelled drag sends nothing.
    t.dispatchEvent(pointer('pointerdown', 140));
    document.dispatchEvent(pointer('pointerup', 140));
    await settled(o, CRYO, 'full', () => o.host.world.craft!.parts[1].tanks![1].amount === 760);
    const sent = o.commands.length;
    t.dispatchEvent(pointer('pointerdown', 10));
    document.dispatchEvent(pointer('pointercancel', 10));
    flushSync();
    expect(o.commands.length).toBe(sent);
    expect(o.tanks.amounts(CRYO)[1]).toBe('LOX 760 L 100%');
  });

  it('sets an amount from the keyboard: a hundredth, a tenth, empty and full', async () => {
    const o = await ready('amounts');
    o.tanks.open(CRYO);
    const lox = () => o.host.world.craft!.parts[1].tanks![1].amount;
    o.tanks.slide(CRYO, 'LOX', 'ArrowRight');
    await settled(o, CRYO, 'a hundredth', () => lox() === 197.6);
    o.tanks.slide(CRYO, 'LOX', 'PageUp');
    await settled(o, CRYO, 'a tenth', () => lox() === 273.6);
    o.tanks.slide(CRYO, 'LOX', 'Home');
    await settled(o, CRYO, 'empty', () => lox() === 0);
    o.tanks.slide(CRYO, 'LOX', 'End');
    await settled(o, CRYO, 'full', () => lox() === 760);
  });
});

describe('feed marks (STAGE-20)', () => {
  it('names each stage a tank could feed by what drops it, with its engines, and marks it with one switch', async () => {
    const o = await ready('boosters');
    const B = 'FL-T400 Fuel Tank ×4';
    o.tanks.open(B);
    expect(o.tanks.feeds(B)).toEqual([
      '[own] Its own: what stage 2 drops LV-T30 "Reliant" Liquid Fuel Engine ×4',
      '[ ] Also what stage 3 drops RE-M3 "Mainsail" Liquid Fuel Engine',
      '[ ] Also what is never dropped LV-909 "Terrier" Liquid Fuel Engine',
    ]);
    expect(document.querySelector('.stk__drop--feeds')).toBeNull();
    o.tanks.feed(B, 'Also what stage 3 drops');
    await settled(o, B, 'the mark', () => o.tanks.feeds(B)[1].startsWith('[x]'));
    expect(o.stack.text('.stk__drop--feeds')).toBe('drops FL-T400 Fuel Tank ×4, also feeding what stage 3 drops');
    expect(o.tanks.rows()).toContain('FL-T400 Fuel Tank ×4 RP1 + LOX, feeds 1 more 100%');
  });

  it('shows a craft already marked, in the stack and on the tank', async () => {
    const o = await ready('fed');
    expect(o.stack.text('.stk__drop--feeds')).toBe('drops FL-T400 Fuel Tank ×4, also feeding what stage 3 drops');
    o.tanks.open('FL-T400 Fuel Tank ×4');
    expect(o.tanks.feeds('FL-T400 Fuel Tank ×4')[1]).toMatch(/^\[x\] Also what stage 3 drops/);
  });
});
