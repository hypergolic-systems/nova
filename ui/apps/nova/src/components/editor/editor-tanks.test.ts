// @vitest-environment happy-dom
// The editor rack's Tanks section (the old TanksView and TankRowEditor) as
// a player meets it, on the in-memory mock of the topic channel: what it
// shows of each kind of tank, every change it can make, what insulation
// would do before it is chosen, balancing for an engine, starting amounts,
// feed marks, and a change the server does not make. The arithmetic is
// tested in loadout/loadout.test.ts; the same section against the real
// server is in editor-tanks-e2e.test.ts. Rule ids: specs/ui-design.md §8,
// specs/design/tanks.md, staging.md.

import { TopicClient, type SocketLike } from '@nova/topic-client/core';
import { afterEach, describe, expect, it } from 'vitest';
import { flushSync } from 'svelte';
import { MockHost } from '../../../../../packages/topic-client/mock/session';
import { mountStack, until, type Stack } from '../../staging/test/driver';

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
  // Count the loadout commands the server is asked to carry out, by how
  // many parts each names.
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
  await until(`${fixture} to be drawn`, () => o.tanks.all().length > 0 && !/WAITING FOR NOVA-SERVER$/.test(o.tanks.all()));
  return o;
}
/** Wait for the tank's change to be sent, answered and drawn. */
const settled = (o: { tanks: Stack['tanks'] }, tank: string, what: string, cond: () => boolean = () => true) =>
  until(what, () => !o.tanks.busy(tank) && cond());
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Every control of the open tanks waits: nothing can be pressed. */
const locked = (): boolean =>
  [...document.querySelectorAll<HTMLButtonElement>('.tre button')].every((b) => b.disabled || !!b.closest('.tre__chip--off'))
  && document.querySelectorAll('.tre__handle').length === 0;

const CRYO = 'CT-2 Cryogenic Tank';
/** What the mock server holds for a part's tanks. */
const held = (o: { host: MockHost }, id: number) => {
  const p = o.host.world.craft!.parts.find((x) => x.id === id)!;
  return (p.tanks ?? (p.auto ? [] : p.defaultTanks)).map((t) => `${t.resource} ${t.capacity} ${t.tier}`);
};

describe('what the Tanks section shows', () => {
  it('lists the craft\'s tanks, a symmetry group loaded alike as one row, with what each holds and how full it starts (TANK-34, EDIT-63, TANK-41)', async () => {
    const { tanks } = await ready();
    expect(tanks.rows()).toEqual([
      'CT-2 Cryogenic Tank LH2 + LOX 100%',
      'FL-R25 RCS Fuel Tank N2H4 100%',
      'PB-X150 Xenon Container Xe 100%',
      'FL-T400 Fuel Tank ×2 RP1 + LOX 100%',
      'CT-2 Cryogenic Tank 1 of 2 LH2 + LOX 100%',
      'CT-2 Cryogenic Tank 1 of 2 CH4 + LOX 100%',
      'FL-T400 Fuel Tank no engine draws from it empty',
    ]);
    expect(tanks.all()).toContain('1 not loaded: it launches empty');
  });

  it('TANK-35, TANK-40: draws the tank to scale, each tank by the room it takes with its litres and mass, and what is free', async () => {
    const { tanks } = await ready();
    tanks.open(CRYO);
    expect(tanks.loadout(CRYO)).toEqual(['LH2 1800 BAC', 'LOX 760 MLI']);
    const tiles = [...document.querySelectorAll<HTMLElement>('.tre__tank:not(.tre__tank--unused)')];
    expect(tiles.map((s) => s.textContent!.replace(/\s+/g, ' ').trim())).toEqual(['LH2 1,800L ×', 'LOX 760L ×']);
    // The hydrogen's room counts its insulation (1 800 L under BAC is 1 890 L).
    const widths = tiles.map((s) => parseFloat(s.style.width));
    expect(widths[0]).toBeCloseTo((1890 / 2800) * 100, 6);
    expect(widths[1]).toBeCloseTo((760 / 2800) * 100, 6);
    const text = tanks.text(CRYO);
    expect(text).toContain('CAPACITY 2,650 / 2,800L');
    expect(text).toContain('FREE 150L');
    // Each tank's own mass, and the part's.
    expect(text).toMatch(/LH2 .*0\.13t/);
    expect(text).toMatch(/LOX .*0\.91t/);
    expect(text).toContain('Σ MASS 1.04t');
  });

  it('offers insulation only where it matters, and only fluids the tank may hold', async () => {
    const { tanks } = await ready();
    tanks.open('FL-T400');
    // Kerosene is storable: no tiers. Oxygen boils off: tiers.
    expect(tanks.loadout('FL-T400')).toEqual(['RP1 800', 'LOX 1200 MLI']);
    tanks.open(CRYO);
    // Not electric charge, and not a solid motor's grain: neither is a fluid.
    expect(tanks.menuItems(CRYO, 'FREE')).toEqual(['Add resource… ▸', 'Balance for… ▸']);
    expect(tanks.menuItems(CRYO, 'FREE', 'Add resource… ▸')).toEqual(['Methane', 'RP-1', 'Hydrazine', 'Xenon', 'Ammonia']);
  });

  it('TANK-29: offers a tank whose contents are fixed neither another resource nor an engine', async () => {
    const { tanks } = await ready();
    tanks.open('PB-X150');
    const text = tanks.text('PB-X150');
    expect(text).not.toContain('BALANCE');
    expect(tanks.footer('PB-X150').label).toBe('RESET');
    expect(tanks.engines('PB-X150')).toEqual([]);
    expect(tanks.menuItems('PB-X150', 'Xe')).toEqual([]);
  });

  it('says why there is nothing to show, and the rack leaves the section out only for a craft with no tanks (Review Focus 4)', async () => {
    const section = (o: { stack: Stack }): string => o.stack.text('[data-test="tanks-section"]');
    const none = await ready('none');
    expect(none.tanks.all()).toBe('NO CRAFT OPEN');
    expect(section(none)).toBe('shown');
    const probe = await ready('probe');
    expect(probe.tanks.all()).toBe('NO TANKS');
    expect(section(probe)).toBe('left out');
    const offline = open('tanks', { connect: false });
    await until('offline text', () => offline.tanks.all() === 'NO SERVER ADDRESS');
    expect(section(offline)).toBe('shown');
    const waiting = open('tanks');
    expect(waiting.tanks.all()).toBe('WAITING FOR NOVA-SERVER');
    expect(section(waiting)).toBe('shown');
    const lost = await ready();
    lost.drop();
    await until('the stale text', () => lost.tanks.all().includes('CONNECTION LOST'));
    expect(section(lost)).toBe('shown');
  });

  it('shows a loadout it cannot yet change while the catalogue has not arrived', async () => {
    const { tanks, commands } = await ready('tanks', { catalog: false });
    tanks.open(CRYO);
    expect(tanks.loadout(CRYO)).toEqual(['LH2 1800', 'LOX 760']);
    expect(tanks.text(CRYO)).toContain('the loadout can be read, not changed');
    expect(locked()).toBe(true);
    expect(commands).toEqual([]);
  });

  it('TANK-34: a tank right-clicked in the scene opens its row; a part that is not a tank opens nothing', async () => {
    const o = await ready();
    const pair = o.host.world.craft!.parts.filter((p) => p.name === 'tank' && p.symmetry.length > 0);
    o.stack.focusPart(pair[1].id);
    await until('the row to open', () => !!document.querySelector('.tre'));
    expect(o.tanks.text('FL-T400 Fuel Tank ×2')).toContain('CAPACITY');
    expect(document.querySelectorAll('.tre')).toHaveLength(1);
    const notTank = o.host.world.craft!.parts.find((p) => p.tankVolume <= 0)!;
    o.stack.focusPart(notTank.id);
    await pause(10);
    flushSync();
    expect(document.querySelectorAll('.tre')).toHaveLength(1);
  });

  it('lights in the scene the parts a row stands for', async () => {
    const { stack } = await ready();
    const row = [...document.querySelectorAll('.tv__row')].find((t) => t.textContent?.includes('FL-T400 Fuel Tank ×2'))!;
    row.dispatchEvent(new Event('mouseenter'));
    row.dispatchEvent(new Event('mouseleave'));
    expect(stack.highlighted.map((p) => p.length)).toEqual([2, 0]);
  });
});

describe('changing a loadout', () => {
  it('TANK-36: a tank\'s edge dragged sets its capacity on the server, sent once when let go, and redrawn from its answer', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.tanks.resize(CRYO, 'LOX', 500);
    // Drawn at once, sent after the pause (TANK-42).
    expect(o.tanks.loadout(CRYO)[1]).toBe('LOX 500 MLI');
    expect(o.tanks.busy(CRYO)).toBe(true);
    await settled(o, CRYO, 'the change', () => held(o, o.host.world.craft!.parts.find((p) => p.name === 'cryoTank')!.id)[1] === 'Liquid Oxygen 500 0');
    expect(o.tanks.text(CRYO)).toContain('FREE 410L');
    expect(o.tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH2 + LOX 100%');
    expect(o.commands).toEqual([1]);
  });

  it('TANK-36: a drag only grows into what is free; from the keyboard, a hundredth of the tank a press', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.tanks.resize(CRYO, 'LOX', 5000);
    expect(o.tanks.loadout(CRYO)[1]).toBe('LOX 910 MLI');
    await settled(o, CRYO, 'the fill');
    o.tanks.nudge(CRYO, 'LOX', 'ArrowLeft', 'ArrowLeft');
    expect(o.tanks.loadout(CRYO)[1]).toBe('LOX 854 MLI');
    // Two presses within the pause: one command.
    await settled(o, CRYO, 'the nudge', () => o.host.world.craft!.parts[1].tanks![1].capacity === 854);
    expect(o.commands).toEqual([1, 1]);
  });

  it('TANK-42: a change made just before its row is closed is sent at once, not lost', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.tanks.resize(CRYO, 'LOX', 500);
    // Closed within the pause: the change goes now.
    o.tanks.close(CRYO);
    expect(o.commands).toEqual([1]);
    await until('the change', () => held(o, o.host.world.craft!.parts.find((p) => p.name === 'cryoTank')!.id)[1] === 'Liquid Oxygen 500 0');
    expect(o.tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH2 + LOX 100%');
  });

  it('TANK-42: a change that cannot be sent yet keeps its row open, and is sent once it can be', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.tanks.resize(CRYO, 'LOX', 500);
    // The connection drops within the pause: the change waits.
    o.drop();
    await until('the stale text', () => o.tanks.all().includes('CONNECTION LOST'));
    expect(o.commands).toEqual([]);
    // Closing its row does not throw it away.
    o.tanks.close(CRYO);
    expect(o.tanks.loadout(CRYO)[1]).toBe('LOX 500 MLI');
    expect(o.tanks.busy(CRYO)).toBe(true);
    // Back on line, it is sent.
    await until('the change', () => held(o, o.host.world.craft!.parts.find((p) => p.name === 'cryoTank')!.id)[1] === 'Liquid Oxygen 500 0');
    expect(o.commands).toEqual([1]);
  });

  it('sends nothing for a drag that ends where it began', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.tanks.resize(CRYO, 'LOX', 760);
    await pause(350);
    expect(o.commands).toEqual([]);
    expect(o.tanks.loadout(CRYO)[1]).toBe('LOX 760 MLI');
  });

  it('TANK-18: changes a tier in the room the tank already takes: it holds less, nothing else moves, and it always fits', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    tanks.resize(CRYO, 'LOX', 5000);
    await settled(o, CRYO, 'the fill', () => tanks.loadout(CRYO)[1] === 'LOX 910 MLI' && o.commands.length === 1);
    expect(tanks.text(CRYO)).not.toContain('FREE');
    // A full tank, and zero boil-off insulation all the same: the
    // hydrogen's 1 890 L of room holds 1 718.2 L under it.
    tanks.click(CRYO, 'ZBO', 'LH2');
    await settled(o, CRYO, 'the tier', () => tanks.loadout(CRYO)[0] === 'LH2 1718.2 ZBO' && o.commands.length === 2);
    expect(tanks.loadout(CRYO)[1]).toBe('LOX 910 MLI');
    expect(document.querySelector('.tre__refusal')).toBeNull();
    // And back: what it held before.
    tanks.click(CRYO, 'BAC', 'LH2');
    await settled(o, CRYO, 'the tier', () => tanks.loadout(CRYO)[0] === 'LH2 1800 BAC' && o.commands.length === 3);
  });

  it('TANK-38: adds a resource into what is free, gives a tank to another resource, removes one', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    const cryo = () => held(o, o.host.world.craft!.parts.find((p) => p.name === 'cryoTank')!.id);

    tanks.menu(CRYO, 'FREE', 'Add resource… ▸', 'RP-1');
    await settled(o, CRYO, 'the new tank', () => cryo().length === 3);
    expect(tanks.loadout(CRYO)[2]).toBe('RP1 150');
    expect(tanks.rows()[0]).toBe('CT-2 Cryogenic Tank LH2 + LOX + RP1 100%');

    // Hydrogen's tank to methane: the same litres, and the same cooler,
    // since methane boils off too.
    expect(tanks.menuItems(CRYO, 'LH2', 'Change to… ▸')).toEqual(['Methane', 'Hydrazine', 'Xenon', 'Ammonia']);
    tanks.menu(CRYO, 'LH2', 'Change to… ▸', 'Methane');
    await settled(o, CRYO, 'the change', () => cryo()[0] === 'Methane 1800 2');
    expect(tanks.loadout(CRYO)[0]).toBe('CH4 1800 BAC');
    // And to hydrazine: storable, and the tank keeps its insulation
    // tier all the same, so no room comes free.
    tanks.menu(CRYO, 'CH4', 'Change to… ▸', 'Hydrazine');
    await settled(o, CRYO, 'the change', () => cryo()[0] === 'Hydrazine 1800 2');
    expect(tanks.loadout(CRYO)[0]).toBe('N2H4 1800');
    expect(tanks.text(CRYO)).not.toContain('FREE');

    tanks.click(CRYO, 'Remove LOX');
    await settled(o, CRYO, 'the removal', () => cryo().length === 2);
    tanks.resize(CRYO, 'RP1', 5000);
    await settled(o, CRYO, 'the fill', () => cryo()[1] === 'RP-1 910 0');
    expect(o.commands).toEqual([1, 1, 1, 1, 1]);
  });

  it('TANK-39: the last tank can be removed, and the tank is then empty by the player\'s choice', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open('FL-R25');
    tanks.click('FL-R25', 'Remove N2H4');
    await settled(o, 'FL-R25', 'the removal', () => tanks.loadout('FL-R25').length === 0 && !!o.host.world.craft!.parts.find((p) => p.name === 'monoTank')!.tanks);
    expect(tanks.text('FL-R25')).toContain('emptied by hand');
    expect(tanks.text('FL-R25')).toContain('EMPTIED');
    const mono = o.host.world.craft!.parts.find((p) => p.name === 'monoTank')!;
    expect(mono.tanks).toEqual([]);
    // RESET hands it back: what the part comes with, full.
    tanks.click('FL-R25', 'RESET');
    await settled(o, 'FL-R25', 'the reset', () => tanks.loadout('FL-R25').length === 1);
    expect(held(o, mono.id)).toEqual(['Hydrazine 250 0']);
  });

  it('TANK-41: a tank starts empty, full, or part full, its mass follows, and a resize keeps how full it is', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    const cryo = o.host.world.craft!.parts.find((p) => p.name === 'cryoTank')!;
    const amounts = () => (cryo.tanks ?? []).map((t) => t.amount);
    expect(tanks.amounts(CRYO)[1]).toBe('LOX 760 L 100%');
    tanks.slide(CRYO, 'LOX', 'Home');
    for (let i = 0; i < 5; i++) tanks.slide(CRYO, 'LOX', 'PageUp');
    await settled(o, CRYO, 'the amount', () => amounts()[1] === 380);
    expect(tanks.amounts(CRYO)[1]).toBe('LOX 380 L 50%');
    expect(tanks.text(CRYO)).toMatch(/LOX .*380L 0\.46t/);
    tanks.click(CRYO, 'Empty', 'LOX');
    await settled(o, CRYO, 'empty', () => amounts()[1] === 0);
    tanks.click(CRYO, 'Full', 'LOX');
    await settled(o, CRYO, 'full', () => amounts()[1] === 760);
    // A quarter full, then resized: it stays a quarter full.
    tanks.slide(CRYO, 'LOX', 'Home', 'PageUp', 'PageUp', 'ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowRight', 'ArrowRight');
    await settled(o, CRYO, 'a quarter', () => amounts()[1] === 190);
    tanks.resize(CRYO, 'LOX', 400);
    await settled(o, CRYO, 'the resize', () => cryo.tanks![1].capacity === 400);
    expect(amounts()[1]).toBe(100);
  });

  it('EDIT-63: loads a whole symmetry group in one command', async () => {
    const o = await ready();
    const pair = o.host.world.craft!.parts.filter((p) => p.name === 'tank' && p.symmetry.length > 0).map((p) => p.id);
    expect(pair).toHaveLength(2);
    o.tanks.open('FL-T400 Fuel Tank ×2');
    o.tanks.resize('FL-T400 Fuel Tank ×2', 'RP1', 500);
    await settled(o, 'FL-T400 Fuel Tank ×2', 'the change', () => held(o, pair[0])[0] === 'RP-1 500 0');
    expect(o.commands).toEqual([2]);
    for (const id of pair) expect(held(o, id)).toEqual(['RP-1 500 0', 'Liquid Oxygen 1200 0']);
    // Still one row: the pair is still loaded alike.
    expect(o.tanks.rows()[3]).toBe('FL-T400 Fuel Tank ×2 RP1 + LOX 100%');
  });

  it('EDIT-63: changes only the member shown when a group is loaded differently', async () => {
    const o = await ready();
    const [a, b] = o.host.world.craft!.parts.filter((p) => p.name === 'cryoTank' && p.symmetry.length > 0).map((p) => p.id);
    const before = held(o, a);
    const METHANE = 'CT-2 Cryogenic Tank 1 of 2 CH4';
    o.tanks.open(METHANE);
    o.tanks.resize(METHANE, 'CH4', 900 * 1.1);
    await until('the change', () => held(o, b)[0] === 'Methane 900 3');
    expect(o.commands).toEqual([1]);
    expect(held(o, a)).toEqual(before);
  });
});

describe('what insulation does, before it is chosen (TANK-18, TANK-19)', () => {
  it('shows the tier a tank has: what it holds, the hardware\'s room, and each cooler stage\'s loss, power and heat', async () => {
    const { tanks } = await ready();
    tanks.open(CRYO);
    const lines = tanks.thermal(CRYO, 'LH2');
    expect(lines[0]).toBe('Broad-area cooling holds 1,800L hw 90.0L');
    // Percent of capacity a day of 86 400 s; the cooler's draw in watts for this tank.
    expect(lines[1]).toBe('cooler off | 4.320 %/d');
    expect(lines[2]).toMatch(/^cooler on \| 0\.432 %\/d \| EC \d+\.\dW \| heat \d+\.\dW$/);
    expect(tanks.thermal(CRYO, 'LOX')).toEqual(['Multi-layer insulation holds 760L hw 0.0L', 'no cooler | 1.037 %/d']);
    tanks.open('FL-R25');
    expect(tanks.text('FL-R25')).not.toContain('%/d');
  });

  it('shows the tier pointed at instead, with what the tank would hold under it, and sends nothing', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    tanks.point(CRYO, 'LH2', 'ZBO');
    const zbo = tanks.thermal(CRYO, 'LH2');
    expect(zbo[0]).toBe('Zero boil-off holds 1,718L hw 172L');
    expect(zbo.slice(1).map((l) => l.split(' | ')[0])).toEqual(['cooler off', 'stage 1', 'stage 2']);
    expect(zbo[3]).toMatch(/^stage 2 \| 0\.000 %\/d \| EC/);
    expect(document.querySelector('.tre__therm-sub--preview')).not.toBeNull();
    tanks.point(CRYO, 'LH2', 'MLI');
    expect(tanks.thermal(CRYO, 'LH2')).toEqual(['Multi-layer insulation holds 1,890L hw 0.0L', 'no cooler | 43.200 %/d']);
    tanks.point(CRYO, 'LH2', 'Heavy MLI');
    expect(tanks.thermal(CRYO, 'LH2')).toEqual(['Heavy multi-layer insulation holds 1,800L hw 90.0L', 'no cooler | 4.320 %/d']);
    tanks.point(CRYO, 'LH2', null);
    expect(tanks.thermal(CRYO, 'LH2')[0]).toBe('Broad-area cooling holds 1,800L hw 90.0L');
    expect(document.querySelector('.tre__therm-sub--preview')).toBeNull();
    await pause(300);
    expect(o.commands).toEqual([]);
    expect(tanks.loadout(CRYO)[0]).toBe('LH2 1800 BAC');
  });

  it('keeps the same rows whichever tier is pointed at, so nothing under it moves', async () => {
    const { tanks } = await ready();
    tanks.open(CRYO);
    const rows = () => document.querySelectorAll('.tre__therm-row[data-code="LH2"] .tre__stage').length;
    const committed = rows();
    for (const tier of ['MLI', 'Heavy MLI', 'BAC', 'ZBO', null]) {
      tanks.point(CRYO, 'LH2', tier);
      expect(rows()).toBe(committed);
    }
    // As many as the tier with the most cooler stages has, with "off".
    expect(committed).toBe(3);
  });
});

describe('balancing a tank for an engine (TANK-45, ENG-24)', () => {
  const CRYO2 = 'CT-2 Cryogenic Tank';
  const FUEL = 'FL-T400 Fuel Tank';

  const TERRIER = 'LV-909 "Terrier" Liquid Fuel Engine';
  const SWIVEL = 'LV-T45 "Swivel" Liquid Fuel Engine';

  it('a tank loaded by the server is balanced for the first engine to fire, and BALANCE says so by resting', async () => {
    const { tanks } = await ready('engines');
    tanks.open(FUEL);
    expect(tanks.loadout(FUEL)).toEqual(['CH4 888.9 MLI', 'LOX 1111.1 MLI']);
    // The engines that draw from it, the server's choice first.
    expect(tanks.engines(FUEL)).toEqual([`${TERRIER} (off)`, SWIVEL]);
    // One button, no section declaring it: dimmed while balanced, naming the engine.
    expect(tanks.footer(FUEL)).toEqual({ label: 'BALANCE (off)', title: `Balanced for ${TERRIER}` });
    expect(tanks.text(FUEL)).not.toContain('BALANCED');
    expect(tanks.text(FUEL)).not.toContain('REVERT');
  });

  it('BALANCE fills it for the first engine to fire, with that engine\'s mixture on the button (ENG-24); another engine is chosen from the bar', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    tanks.open(FUEL);
    tanks.balance(FUEL, 'LV-T45');
    await settled(o, FUEL, 'the kerosene', () => tanks.loadout(FUEL)[0]?.startsWith('RP1'));
    expect(tanks.loadout(FUEL)).toEqual(['RP1 800', 'LOX 1200 MLI']);
    expect(tanks.engines(FUEL)).toEqual([TERRIER, `${SWIVEL} (off)`]);
    expect(tanks.footer(FUEL)).toEqual({ label: 'BALANCE', title: `Fill this tank with what ${TERRIER} burns: CH4 44% + LOX 56%` });
    // Resized by hand: it is the player's loadout now, balanced for neither.
    tanks.resize(FUEL, 'RP1', 700);
    await settled(o, FUEL, 'the change', () => tanks.loadout(FUEL)[0] === 'RP1 700' && !tanks.engines(FUEL)[1].endsWith('(off)'));
    expect(tanks.engines(FUEL)).toEqual([TERRIER, SWIVEL]);
    tanks.click(FUEL, 'BALANCE');
    await settled(o, FUEL, 'the methane', () => tanks.loadout(FUEL)[0]?.startsWith('CH4'));
    expect(tanks.footer(FUEL).label).toBe('BALANCE (off)');
  });

  it('balances from the bar\'s menu too', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    tanks.open(FUEL);
    expect(tanks.menuItems(FUEL, 'CH4', 'Balance for… ▸')).toEqual(['LV-909 "Terrier" Liquid Fuel Engine (off)', 'LV-T45 "Swivel" Liquid Fuel Engine']);
    tanks.menu(FUEL, 'CH4', 'Balance for… ▸', 'LV-T45 "Swivel" Liquid Fuel Engine');
    await settled(o, FUEL, 'the kerosene', () => tanks.loadout(FUEL)[0]?.startsWith('RP1'));
  });

  it('keeps the insulation chosen for what stays in the tank, and says nothing of losing it', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    tanks.open(CRYO2);
    // Oxygen under zero boil-off, in its own room; then balanced for the
    // methane engine: oxygen stays and keeps its tier, methane arrives plain.
    tanks.click(CRYO2, 'ZBO', 'LOX');
    await settled(o, CRYO2, 'the tier', () => tanks.loadout(CRYO2)[1]?.endsWith('ZBO') && o.host.world.craft!.parts.some((p) => p.name === 'cryoTank' && p.tanks?.[1]?.tier === 3));
    expect(tanks.text(CRYO2)).not.toMatch(/discard|(tier|insulation)[^.]*(dropped|lost)/i);
    tanks.balance(CRYO2, 'LV-909');
    await settled(o, CRYO2, 'the balance', () => tanks.loadout(CRYO2).some((s) => s.startsWith('CH4')));
    expect(tanks.loadout(CRYO2).find((s) => s.startsWith('LOX'))).toMatch(/ZBO$/);
    expect(tanks.loadout(CRYO2).find((s) => s.startsWith('CH4'))).toMatch(/MLI$/);
    expect(tanks.text(CRYO2)).not.toContain('FREE');
  });

  it('TANK-22: lists no engine for a tank none draws from, though the craft has engines; it can be filled by hand', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    const EMPTY = 'FL-T400 Fuel Tank no engine';
    tanks.open(EMPTY);
    const text = tanks.text(EMPTY);
    expect(text).toContain('NOT LOADED');
    expect(text).toContain('No engine draws from this tank: none leaves the craft in the same stage.');
    expect(text).toContain('Left like this it launches empty.');
    expect(tanks.engines(EMPTY)).toEqual([]);
    // Already automatic: there is no button to make it so.
    expect(tanks.footer(EMPTY).label).toBe('');
    expect(() => tanks.click(EMPTY, 'AUTOMATIC')).toThrow(/no enabled button/);
    // Filled by hand instead: it is the player's from then on.
    expect(text).toContain('Or fill it by hand');
    tanks.menu(EMPTY, 'FREE', 'Add resource… ▸', 'RP-1');
    await until('the tank', () => tanks.rows().at(-1) === 'FL-T400 Fuel Tank RP1 100%');
    // Nothing to count: no note (TANK-30).
    expect(document.querySelector('.tv__note')).toBeNull();
  });

  it('says there is no engine yet, where there is none', async () => {
    const { tanks } = await ready('no-engine');
    expect(tanks.rows().slice(0, 2)).toEqual(['FL-T400 Fuel Tank no engine yet empty', 'CT-2 Cryogenic Tank no engine yet empty']);
    expect(tanks.all()).toContain('2 not loaded: they launch empty');
    tanks.open('FL-T400');
    expect(tanks.text('FL-T400')).toContain('There is no engine on the craft yet. This tank is balanced for the first one that comes to draw from it.');
    expect(tanks.engines('FL-T400')).toEqual([]);
    expect(tanks.footer('FL-T400').label).toBe('');
  });
});

describe('a change that is not made (TANK-43, Review Focus 3)', () => {
  it('gives the server\'s reason inside the tank, puts back what the tank holds, leaves pending, and can be dismissed', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    // The server's document changes under the editor: the tank is smaller
    // than the one drawn, and a change that fitted the drawing does not.
    o.host.world.craft!.parts.find((p) => p.name === 'cryoTank')!.tankVolume = 2000;
    tanks.resize(CRYO, 'LOX', 900);
    await settled(o, CRYO, 'the refusal', () => !!document.querySelector('.tre__refusal'));
    expect(document.querySelector('.tre__refusal')!.textContent).toContain('2790.0 L with its insulation is more than the 2000.0 L CT-2 Cryogenic Tank has room for');
    expect(tanks.loadout(CRYO)).toEqual(['LH2 1800 BAC', 'LOX 760 MLI']);
    expect(tanks.busy(CRYO)).toBe(false);
    expect(locked()).toBe(false);
    // Only that tank says so.
    tanks.open('FL-T400 Fuel Tank ×2');
    expect(tanks.text('FL-T400 Fuel Tank ×2')).not.toContain('room for');
    tanks.click(CRYO, 'Dismiss');
    expect(document.querySelector('.tre__refusal')).toBeNull();
  });

  it('opens the tank a refusal is about', async () => {
    const o = await ready('engines');
    const { tanks } = o;
    const FUEL = 'FL-T400 Fuel Tank';
    tanks.open(FUEL);
    o.host.world.commandDelayMs = 40;
    tanks.balance(FUEL, 'LV-T45');
    // The engine leaves the craft before the command is carried out.
    const engine = o.host.world.craft!.parts.find((p) => p.title.startsWith('LV-T45'))!;
    engine.engine = false;
    tanks.open(FUEL);
    [...document.querySelectorAll<HTMLElement>('.tv__row-head')].find((h) => h.textContent?.includes(FUEL))!.click();
    flushSync();
    expect(document.querySelector('.tre')).toBeNull();
    await until('the refusal', () => !!document.querySelector('.tre__refusal'));
    // In the server's words, naming the engine by its title.
    expect(document.querySelector('.tre__refusal')!.textContent).toContain('LV-T45 "Swivel" Liquid Fuel Engine is not an engine');
  });

  it('holds still while the answer is on its way: nothing optimistic, no second change anywhere', async () => {
    const o = await ready();
    const { tanks } = o;
    tanks.open(CRYO);
    tanks.open('FL-T400 Fuel Tank ×2');
    o.host.world.commandDelayMs = 60;
    tanks.click(CRYO, 'ZBO', 'LH2');
    expect(tanks.busy(CRYO)).toBe(true);
    expect(tanks.busy('FL-T400 Fuel Tank ×2')).toBe(false);
    await until('the change to be sent', () => !!document.querySelector('.tre--pending'));
    expect(tanks.loadout(CRYO)[0]).toBe('LH2 1718.2 ZBO');
    // Every control of every tank waits for it.
    expect(locked()).toBe(true);
    await settled(o, CRYO, 'the answer', () => o.host.world.craft!.parts[1].tanks?.[0].tier === 3);
    expect(tanks.loadout(CRYO)[0]).toBe('LH2 1718.2 ZBO');
    expect(o.commands).toEqual([1]);
    expect(tanks.loadout('FL-T400 Fuel Tank ×2')[0]).toBe('RP1 800');
    expect(locked()).toBe(false);
  });

  it('says the connection is lost and takes no changes, keeping the last loadout on show', async () => {
    const o = await ready();
    o.tanks.open(CRYO);
    o.drop();
    await until('the stale text', () => o.tanks.all().includes('CONNECTION LOST'));
    expect(o.tanks.loadout(CRYO)).toEqual(['LH2 1800 BAC', 'LOX 760 MLI']);
    expect(locked()).toBe(true);
    await until('the reconnect', () => !o.tanks.all().includes('CONNECTION LOST'));
    expect(locked()).toBe(false);
  });
});

describe('starting amounts and an emptied tank (TANK-41, TANK-39, TANK-56)', () => {
  /** A gauge as wide as 100 px from x = 0, since the test DOM lays nothing out. */
  function gauge(code: string): HTMLElement {
    const el = document.querySelector<HTMLElement>(`.tre__row[data-code="${code}"] .tre__row-gauge`)!;
    el.getBoundingClientRect = () => ({ left: 0, right: 100, width: 100, top: 0, bottom: 14, height: 14, x: 0, y: 0, toJSON: () => ({}) });
    return el;
  }
  const pointer = (type: string, x: number) => new PointerEvent(type, { bubbles: true, cancelable: true, clientX: x, button: 0, pointerId: 7 });

  it('says how full each tank starts, tells an emptied tank from one not loaded yet, and counts both', async () => {
    const o = await ready('amounts');
    expect(o.tanks.rows()).toEqual([
      'CT-2 Cryogenic Tank LH2 + LOX 54%',
      'FL-T400 Fuel Tank CH4 + LOX 56%',
      'FL-T400 Fuel Tank emptied by hand empty',
      'FL-T400 Fuel Tank no engine draws from it empty',
    ]);
    expect(o.tanks.all()).toContain('1 not loaded: it launches empty; 1 emptied by hand; 2 start part full');
    // Open, the two empty tanks are drawn differently.
    o.tanks.open('FL-T400 Fuel Tank emptied');
    o.tanks.open('FL-T400 Fuel Tank no engine');
    const bars = [...document.querySelectorAll('.tre__bar')];
    expect(bars.map((b) => [b.classList.contains('tre__bar--emptied'), b.classList.contains('tre__bar--unloaded'), b.querySelector('.tre__tank-code')!.textContent])).toEqual([
      [true, false, 'EMPTIED'],
      [false, true, 'NOT LOADED'],
    ]);
    expect(o.tanks.text('FL-T400 Fuel Tank emptied')).toContain('emptied by hand and launches empty');
  });

  it('gives each tank\'s amount, its share and its mass', async () => {
    const o = await ready('amounts');
    o.tanks.open(CRYO);
    expect(o.tanks.amounts(CRYO)).toEqual(['LH2 1200 L 67%', 'LOX 190 L 25%']);
    // Mass follows the amounts: 1200 L × 0.07 + 190 L × 1.2.
    expect(o.tanks.text(CRYO)).toContain('Σ MASS 0.31t');
    const sliders = [...document.querySelectorAll('.tre__row-gauge')];
    expect(sliders.map((s) => [s.getAttribute('role'), s.getAttribute('aria-valuenow'), s.getAttribute('aria-valuetext')])).toEqual([
      ['slider', '1200', '1,200 litres, 67% of 1,800'],
      ['slider', '190', '190 litres, 25% of 760'],
    ]);
  });

  it('sets an amount by dragging, with the moves heard on the document, and sends one command on release', async () => {
    const o = await ready('amounts');
    o.tanks.open(CRYO);
    const t = gauge('LOX');
    const lox = () => o.host.world.craft!.parts[1].tanks![1].amount;
    const before = o.commands.length;
    t.dispatchEvent(pointer('pointerdown', 50));
    flushSync();
    // Drawn under the pointer at once, nothing sent.
    expect(o.tanks.amounts(CRYO)[1]).toBe('LOX 380 L 50%');
    // As KSP's browser delivers them: to the document, not the element.
    document.dispatchEvent(pointer('pointermove', 80));
    flushSync();
    expect(o.tanks.amounts(CRYO)[1]).toBe('LOX 608 L 80%');
    await pause(300);
    expect(o.commands.length).toBe(before);
    document.dispatchEvent(pointer('pointerup', 80));
    await settled(o, CRYO, 'the amount', () => lox() === 608);
    expect(o.commands.length).toBe(before + 1);
    expect(o.tanks.amounts(CRYO)[1]).toBe('LOX 608 L 80%');
    // Dragged past the end: full, exactly; a cancelled drag sends nothing.
    t.dispatchEvent(pointer('pointerdown', 140));
    document.dispatchEvent(pointer('pointerup', 140));
    await settled(o, CRYO, 'full', () => lox() === 760);
    const sent = o.commands.length;
    t.dispatchEvent(pointer('pointerdown', 10));
    document.dispatchEvent(pointer('pointercancel', 10));
    flushSync();
    await pause(300);
    expect(o.commands.length).toBe(sent);
    expect(o.tanks.amounts(CRYO)[1]).toBe('LOX 760 L 100%');
  });

  it('TANK-57: sets an amount from the keyboard: a hundredth, a tenth, empty and full', async () => {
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

describe('feed marks (STAGE-20, STAGE-43)', () => {
  it('names each stage a tank could feed by what drops it, with its engines, and marks it with one latch', async () => {
    const o = await ready('boosters');
    const B = 'FL-T400 Fuel Tank ×4';
    o.tanks.open(B);
    expect(o.tanks.feeds(B)).toEqual([
      '[own] Its own: what stage 2 drops LV-T30 "Reliant" Liquid Fuel Engine ×4',
      '[ ] Also what stage 3 drops RE-M3 "Mainsail" Liquid Fuel Engine',
      '[ ] Also what is never dropped LV-909 "Terrier" Liquid Fuel Engine',
    ]);
    expect(document.querySelector('.stage-card__drop--feeds')).toBeNull();
    o.tanks.feed(B, 'Also what stage 3 drops');
    await settled(o, B, 'the mark', () => o.tanks.feeds(B)[1].startsWith('[x]'));
    expect(o.stack.text('.stage-card__drop--feeds')).toBe('drops FL-T400 Fuel Tank ×4, also feeding what stage 3 drops');
    expect(o.tanks.rows()).toContain('FL-T400 Fuel Tank ×4 RP1 + LOX, feeds 1 more 100%');
  });

  it('shows a craft already marked, in the stack and on the tank', async () => {
    const o = await ready('fed');
    expect(o.stack.text('.stage-card__drop--feeds')).toBe('drops FL-T400 Fuel Tank ×4, also feeding what stage 3 drops');
    o.tanks.open('FL-T400 Fuel Tank ×4');
    expect(o.tanks.feeds('FL-T400 Fuel Tank ×4')[1]).toMatch(/^\[x\] Also what stage 3 drops/);
  });
});
