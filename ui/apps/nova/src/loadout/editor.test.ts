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
      'FL-T400 Fuel Tank no engine draws from it empty',
    ]);
    expect(tanks.all()).toContain('1 not loaded: it launches empty');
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
    tanks.click(CRYO, 'Automatic');
    await settled(o, CRYO, 'the automatic loadout', () => tanks.slices(CRYO).length === 2 && tanks.slices(CRYO)[0].startsWith('CH₄'));
    expect(tanks.slices(CRYO)).toEqual(['CH₄ 1244.4 MLI', 'LOX 1555.6 MLI']);
    expect(tanks.text(CRYO)).toContain('0 L free');
    expect(o.commands).toEqual([1, 1, 1, 1, 1]);
  });

  it('shows a tank no engine draws from as empty and says why, and passes on the server\'s refusal to load it', async () => {
    const o = await ready();
    const { tanks } = o;
    const EMPTY = 'FL-T400 Fuel Tank no engine';
    const waiting = o.host.world.craft!.parts.find((p) => p.name === 'tank' && p.symmetry.length === 0)!;
    expect(tanks.rows()[6]).toBe('FL-T400 Fuel Tank no engine draws from it empty');
    expect(tanks.all()).toContain('1 not loaded: it launches empty');
    tanks.open(EMPTY);
    const text = tanks.text(EMPTY);
    expect(text).toContain('Nothing in it yet');
    expect(text).toContain('No engine draws from this tank: none leaves the craft in the same stage.');
    expect(text).toContain('Left like this it launches empty.');
    expect(text).toContain('Or fill it by hand');
    // Already automatic: there is no button to make it so.
    expect(text).toContain('Automatic is on');
    expect(() => tanks.click(EMPTY, 'Automatic')).toThrow(/no enabled button/);
    // The craft has an engine; whether it draws from this tank only the
    // server knows. It does not, and says so.
    expect(tanks.engines(EMPTY)).toEqual(['LV-909 "Terrier" Liquid Fuel Engine stage 2 CH₄ 44% + LOX 56% Load']);
    tanks.load(EMPTY, 'LV-909');
    await settled(o, EMPTY, 'the refusal', () => tanks.text(EMPTY).includes('Not done.'));
    expect(tanks.text(EMPTY)).toContain('Not done. LV-909 "Terrier" Liquid Fuel Engine does not draw from FL-T400 Fuel Tank.');
    expect(waiting.tanks).toBeUndefined();
    // Filled by hand instead: it is the player's from then on.
    tanks.click(EMPTY, 'RP1');
    await until('the slice', () => tanks.rows()[6] === 'FL-T400 Fuel Tank RP1 100%');
    expect(tanks.all()).toContain('every tank launches full');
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

describe('loading a tank for an engine', () => {
  const CRYO2 = 'CT-2 Cryogenic Tank';
  const FUEL = 'FL-T400 Fuel Tank';

  it('lists the engines of the craft, first to fire first, with what each burns, and marks the one the tank is loaded for', async () => {
    const { tanks } = await ready('engines');
    tanks.open(FUEL);
    // The server loaded this tank for the first engine to fire.
    expect(tanks.slices(FUEL)).toEqual(['CH₄ 888.9 MLI', 'LOX 1111.1 MLI']);
    expect(tanks.engines(FUEL)).toEqual([
      'LV-909 "Terrier" Liquid Fuel Engine stage 3 CH₄ 44% + LOX 56% matches',
      'LV-T45 "Swivel" Liquid Fuel Engine stage 3 RP1 40% + LOX 60% Load',
    ]);
    expect(tanks.text(FUEL)).toContain('Or leave it to the server: the first of these to fire that draws from this tank, or empty until one does.');
    // Nothing chosen that a loading would drop: no warning.
    expect(tanks.text(FUEL)).not.toContain('will be dropped');
  });

  it('loads it for the engine chosen, in one command naming that engine', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    tanks.open(FUEL);
    tanks.load(FUEL, 'LV-T45');
    await settled(o, FUEL, 'the kerosene', () => tanks.slices(FUEL)[0]?.startsWith('RP1'));
    expect(tanks.slices(FUEL)).toEqual(['RP1 800', 'LOX 1200 MLI']);
    expect(tanks.engines(FUEL).map((e) => e.split(' ').pop())).toEqual(['Load', 'matches']);
    // Automatic hands it back: the first to fire again.
    tanks.click(FUEL, 'Automatic');
    await settled(o, FUEL, 'the methane', () => tanks.slices(FUEL)[0]?.startsWith('CH₄'));
    expect(tanks.engines(FUEL)[0]).toMatch(/matches$/);
  });

  it('keeps the insulation the player chose for what stays in the tank', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    tanks.open(CRYO2);
    expect(tanks.slices(CRYO2)).toEqual(['LH₂ 1800 BAC', 'LOX 760 MLI']);
    // Oxygen under zero boil-off, then the tank balanced for the methane
    // engine: hydrogen goes, methane comes under plain insulation, and
    // oxygen keeps its tier, with its tenth of room counted.
    tanks.click(CRYO2, 'ZBO', 'LOX');
    await settled(o, CRYO2, 'the tier', () => tanks.slices(CRYO2)[1] === 'LOX 760 ZBO');
    tanks.load(CRYO2, 'LV-909');
    await settled(o, CRYO2, 'the loading', () => tanks.slices(CRYO2)[0]?.startsWith('CH₄'));
    expect(tanks.slices(CRYO2)).toEqual(['CH₄ 1178.9 MLI', 'LOX 1473.7 ZBO']);
    expect(tanks.text(CRYO2)).toContain('0 L free');
  });

  it('offers no engine to a tank built for one thing, and no tank to a solid motor', async () => {
    const { tanks } = await ready('engines');
    tanks.open('RT-5');
    expect(tanks.engines('RT-5')).toEqual([]);
    expect(tanks.text('RT-5')).toContain('Built for solid propellant: it is not loaded for an engine.');
    expect(() => tanks.click('RT-5', 'Automatic')).toThrow(/no enabled button/);
  });

  it('says there is no engine yet, where there is none, and lists only what burns from tanks', async () => {
    const { tanks, stack } = await ready('no-engine');
    expect(tanks.rows().slice(0, 2)).toEqual(['FL-T400 Fuel Tank no engine yet empty', 'CT-2 Cryogenic Tank no engine yet empty']);
    expect(tanks.all()).toContain('2 not loaded: they launch empty');
    tanks.open(FUEL);
    expect(tanks.text(FUEL)).toContain('There is no engine on the craft yet. This tank is loaded for the first one that comes to draw from it.');
    expect(tanks.engines(FUEL)).toEqual([]);
    expect(tanks.text(FUEL)).toContain('No engine on the craft that burns from tanks: a solid motor carries its own propellant.');
    void stack;
  });
});

describe('what insulation would save, before choosing it', () => {
  it('shows each tier\'s room and loss from the catalogue, for what boils off only', async () => {
    const { tanks } = await ready();
    tanks.open(CRYO);
    const grids = [...document.querySelectorAll<HTMLElement>('.te__ins-grid')].map((g) => [...g.children].map((c) => c.textContent!.trim()).join(' '));
    // Hydrogen: 1.8% of capacity an hour under plain insulation; a tenth
    // of that under any heavier tier; a hundredth with a broad-area cooler
    // running; nothing at zero boil-off's second stage.
    expect(grids[0]).toBe('Insulation MLI Heavy MLI BAC ZBO Room +0% +5% +5% +10% Lost an hour 1.8% 0.18% 0.18% 0.18% Cooler on – – 0.018% 0.018%, 0%');
    expect(grids[1]).toBe('Insulation MLI Heavy MLI BAC ZBO Room +0% +5% +5% +10% Lost an hour 0.043% 0.0043% 0.0043% 0.0043% Cooler on – – 0.00043% 0.00043%, 0%');
    tanks.open('FL-R25');
    expect(tanks.text('FL-R25')).not.toContain('Insulation');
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
