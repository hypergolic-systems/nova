// @vitest-environment happy-dom
// The staging stack as a player meets it, on the in-memory mock of the
// topic channel: the KSP-style cards (STAGE-27), what a drag or a menu
// sends, a refusal, the states with nothing to fire, and the live stack of
// a vessel in flight (STAGE-40, STAGE-41). The pure logic it rests on is
// in staging.test.ts; the same stack against the real server is in
// server-e2e.test.ts.

import { EditorCraftTopic, TopicClient, type CommandOp, type SocketLike } from '@nova/topic-client/core';
import type { EditorCraft } from '@nova/topic-client/proto';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { CRAFT_FIXTURES } from '../../../../packages/topic-client/mock/craft';
import { MockHost } from '../../../../packages/topic-client/mock/session';
import { fmtDeltaV, fmtTwr } from './model';
import { mountFlightStack, mountStack, until, type Stack } from './test/driver';

let live: { client: TopicClient; stack: Stack }[] = [];
afterEach(() => {
  for (const { client, stack } of live) {
    stack.destroy();
    client.destroy();
  }
  live = [];
});

function connect(host: MockHost, opts: { connect?: boolean } = {}) {
  const sent: CommandOp[] = [];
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
  const real = client.command.bind(client);
  client.command = (op) => {
    sent.push(op);
    return real(op);
  };
  if (opts.connect !== false) client.connect('mem://mock');
  return { client, sent, drop: () => drop() };
}

/** The editor's stack on a mock with `fixture` open. */
async function editor(fixture: string) {
  const host = new MockHost(() => performance.now() / 1000);
  host.world.openCraft(fixture);
  host.world.drain();
  const { client, sent, drop } = connect(host);
  let doc: EditorCraft | undefined;
  client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
  const stack = mountStack(client);
  live.push({ client, stack });
  await until(`${fixture} to be drawn`, () => !!doc && stack.text('[data-test=headline]').length > 0);
  const cases = () => sent.map((o) => String(o.case));
  return { host, client, stack, sent, cases, drop, doc: () => doc! };
}

const THREE_STAGE = [
  '4: LV-909 "Terrier" Liquid Fuel Engine',
  '3: TD-12 Decoupler',
  '2: TT-38K Radial Decoupler ×4',
  '1: RT-10 "Hammer" Solid Fuel Booster ×4 | LV-T45 "Swivel" Liquid Fuel Engine',
];

describe('the cards (STAGE-27)', () => {
  it('draws one card per stage of the document, like the rocket: next to fire at the bottom, each with the server\'s Δv and TWR', async () => {
    const { stack, doc } = await editor('three-stage');
    expect(stack.rows()).toEqual(THREE_STAGE);
    // Top-down, so the document's last stage first.
    const stages = [...doc().stages].reverse();
    expect(stack.figures().map((f) => [f.dv, f.twr])).toEqual(stages.map((s) => [fmtDeltaV(s.preview!.deltaV), fmtTwr(s.preview!.twr)]));
    expect(stack.figures().some((f) => f.dv !== '—')).toBe(true);
    // What is left from each stage on (STAGE-60): the bottom card's total is the craft's.
    const whole = doc().stages.reduce((a, s) => a + s.preview!.deltaV, 0);
    expect(stack.figures()[3].tot).toBe(fmtDeltaV(whole));
    // Nothing fires next in the editor.
    expect(stack.next()).toBeNull();
  });

  it('names every part by title, a symmetry group as one icon with its count, and a solid motor by what it does', async () => {
    const { stack } = await editor('three-stage');
    const hammer = document.querySelector('[aria-label^="RT-10"]')!;
    expect(hammer.getAttribute('title')).toContain('once lit it burns to empty, whatever the throttle');
    expect(hammer.querySelector('.staging-icon__filled')).not.toBeNull();
    expect(hammer.textContent).toContain('×4');
    void stack;
  });

  it('draws every document there is without fault: no stages, one, many, detached, not launchable', async () => {
    for (const name of CRAFT_FIXTURES) {
      const { stack, doc } = await editor(name);
      expect(stack.rows(), name).toHaveLength(doc().stages.length);
      const staged = doc().stages.reduce((n, s) => n + s.parts.length, 0);
      const drawn = stack.firing().flat().reduce((n, row) => n + (/^(Empty|\d+ detached)/.test(row) ? 0 : Number(/×(\d+)/.exec(row)?.[1] ?? 1)), 0);
      expect(drawn, name).toBe(staged);
    }
  });

  it('shows nothing for a craft with no stages, and a one-stage craft as one card', async () => {
    const empty = await editor('empty');
    expect(empty.stack.rows()).toEqual([]);
    const probe = await editor('probe');
    expect(probe.stack.rows()).toEqual([]);
    // One stage: everything but the first moved into it.
    const one = await editor('two-stage');
    for (let n = one.stack.rows().length; n > 1; n--) {
      const top = one.stack.rows()[0];
      one.stack.drag(top.slice(top.indexOf(': ') + 2).split(' | ')[0], { into: 1 });
      await one.stack.settled('the move', () => one.stack.rows().length === n - 1);
    }
    expect(one.stack.rows()).toHaveLength(1);
    expect(one.stack.rows()[0]).toMatch(/^1: /);
  });

  it('says what a stage drops and what else it feeds (STAGE-43), and which stages detached parts hold (STAGE-35)', async () => {
    const fed = await editor('fed');
    expect(fed.stack.text('.stage-card__drop--feeds')).toBe('drops FL-T400 Fuel Tank ×4, also feeding what stage 3 drops');
    const detached = await editor('detached');
    expect(detached.stack.rows()).toEqual([
      '3: LV-909 "Terrier" Liquid Fuel Engine',
      '2: 1 detached part keeps this place',
      '1: 1 detached part keeps this place',
    ]);
    expect(detached.stack.all()).toContain('3 parts detached. They keep their place in the order.');
    // Such a stage cannot be removed: no button, and the menu offers it disabled.
    expect(detached.stack.all()).not.toContain('REMOVE');
    expect(detached.stack.menuItems('stage 2')).toContain('-Remove stage');
  });

  it('lights in the scene the parts an icon stands for, and clears them on leaving', async () => {
    const { stack } = await editor('three-stage');
    stack.hover('RT-10');
    expect(stack.highlighted.map((p) => p.length)).toEqual([4, 0]);
  });
});

describe('changing the order with the pointer', () => {
  it('drops a part on a card: SetPartStage into that card\'s stage', async () => {
    const { stack, sent, doc } = await editor('three-stage');
    const target = doc().stages[1].id; // stage 2: the radial decouplers
    stack.drag('RT-10', { into: 2 });
    await stack.settled('the move');
    expect(sent.at(-1)).toMatchObject({ case: 'setPartStage', value: { to: { case: 'stage', value: target }, vessel: 0 } });
    expect((sent.at(-1)!.value as { parts: number[] }).parts).toHaveLength(4);
    expect(stack.rows()).toEqual([
      '4: LV-909 "Terrier" Liquid Fuel Engine',
      '3: TD-12 Decoupler',
      '2: TT-38K Radial Decoupler ×4 | RT-10 "Hammer" Solid Fuel Booster ×4',
      '1: LV-T45 "Swivel" Liquid Fuel Engine',
    ]);
  });

  it('drops a part between cards: one SetPartStage making a new stage there', async () => {
    const { stack, cases, sent } = await editor('three-stage');
    const before = sent.length;
    stack.drag('TD-12', { below: 2 });
    await stack.settled('the move');
    expect(cases().slice(before)).toEqual(['setPartStage']);
    expect(sent.at(-1)).toMatchObject({ value: { to: { case: 'newStageAt', value: 1 } } });
    // Its old stage, emptied, went in the same step.
    expect(stack.firing().map((s) => s[0])).toEqual([
      'RT-10 "Hammer" Solid Fuel Booster ×4', 'TD-12 Decoupler', 'TT-38K Radial Decoupler ×4', 'LV-909 "Terrier" Liquid Fuel Engine',
    ]);
  });

  it('drags a stage to another place: MoveStage', async () => {
    const { stack, sent, doc } = await editor('three-stage');
    const first = doc().stages[0].id;
    stack.drag('stage 1', { above: 4 });
    await stack.settled('the move');
    expect(sent.at(-1)).toEqual({ case: 'moveStage', value: { stage: first, to: 3, vessel: 0 } });
    expect(stack.rows()[0]).toBe('4: RT-10 "Hammer" Solid Fuel Booster ×4 | LV-T45 "Swivel" Liquid Fuel Engine');
    expect(stack.rows()[3]).toBe('1: TT-38K Radial Decoupler ×4');
  });

  it('sends nothing for a drop where the thing already is', async () => {
    const { stack, sent } = await editor('three-stage');
    stack.drag('RT-10', { into: 1 });
    stack.drag('stage 2', { below: 3 });
    stack.drag('TD-12', { above: 3 });
    await stack.settled('nothing');
    expect(sent).toEqual([]);
    expect(stack.rows()).toEqual(THREE_STAGE);
  });
});

describe('in the editor\'s rack (STAGE-63)', () => {
  it('draws the wide cards with the same contents', async () => {
    const { stack, doc } = await editor('three-stage');
    expect(stack.rows()).toEqual(THREE_STAGE);
    const stages = [...doc().stages].reverse();
    expect(stack.figures().map((f) => [f.dv, f.twr])).toEqual(stages.map((s) => [fmtDeltaV(s.preview!.deltaV), fmtTwr(s.preview!.twr)]));
    expect(document.querySelector('.nova-stager')?.classList.contains('nova-stager--wide')).toBe(true);
  });

  it('drops where the pointer is after the rack scrolled under it (Review Focus 1)', async () => {
    const { stack, sent, doc } = await editor('three-stage');
    const first = doc().stages[0].id;
    // Aimed at stage 2's card; the rack scrolls one card (and its gap)
    // before the drop, so the pointer is over stage 1's by then.
    stack.drag('TD-12', { into: 2 }, { midway: () => stack.scroll(110) });
    await stack.settled('the move');
    expect(sent.at(-1)).toMatchObject({ case: 'setPartStage', value: { to: { case: 'stage', value: first }, vessel: 0 } });
  });

  it('puts its menu and its drag ghost outside the rack, which would clip and offset them', async () => {
    const { stack } = await editor('three-stage');
    const inRack = (sel: string) => document.querySelector(sel)?.closest('[data-scroll-root]') ?? null;
    let ghost: Element | null | undefined;
    let ghostInRack: Element | null = null;
    stack.drag('RT-10', { into: 1 }, { midway: () => { ghost = document.querySelector('.drag-ghost'); ghostInRack = inRack('.drag-ghost'); } });
    expect(ghost).toBeTruthy();
    expect(ghostInRack).toBeNull();
    // The menu, while open.
    document.querySelector<HTMLElement>('[aria-label^="TD-12"]')!.dispatchEvent(new MouseEvent('contextmenu', { clientX: 10, clientY: 10, button: 2, bubbles: true, cancelable: true }));
    flushSync();
    expect(document.querySelector('.ctx-menu__item')).toBeTruthy();
    expect(inRack('.ctx-menu__item')).toBeNull();
    document.querySelector<HTMLButtonElement>('.ctx-menu__dismiss')?.click();
    flushSync();
  });

  it('does not scroll itself when the stage count changes (Review Focus 4)', async () => {
    const { stack } = await editor('three-stage');
    const proto = Element.prototype as unknown as { scrollIntoView?: (o?: unknown) => void };
    const had = proto.scrollIntoView;
    let calls = 0;
    proto.scrollIntoView = () => { calls++; };
    try {
      stack.click('+ STAGE');
      await stack.settled('the new stage', () => stack.rows().length === 5);
      expect(calls).toBe(0);
    } finally {
      proto.scrollIntoView = had;
    }
  });
});

describe('changing the order from the menus', () => {
  it('moves a part to the next stage, and a new stage below it', async () => {
    const { stack } = await editor('three-stage');
    expect(stack.menuItems('TD-12')).toEqual([
      'Move up', 'Move down', '-Move to new stage above', '-Move to new stage below', 'Remove from staging',
    ]);
    stack.menu('TD-12', 'Move up');
    await stack.settled('the move', () => stack.rows().length === 3);
    expect(stack.rows()[0]).toBe('3: LV-909 "Terrier" Liquid Fuel Engine | TD-12 Decoupler');
  });

  it('takes a part out of staging and back, and one member of a group by itself after Ungroup', async () => {
    const { stack, sent } = await editor('three-stage');
    stack.menu('TT-38K', 'Ungroup ×4');
    // A way of looking, not a change to the craft.
    expect(sent).toEqual([]);
    expect(stack.rows()[2]).toBe('2: TT-38K Radial Decoupler 1 of 4 | TT-38K Radial Decoupler 1 of 4 | TT-38K Radial Decoupler 1 of 4 | TT-38K Radial Decoupler 1 of 4');
    stack.menu('TT-38K Radial Decoupler 1 of 4', 'Remove from staging');
    await stack.settled('the move', () => stack.unstaged().length === 1);
    expect(stack.unstaged()).toEqual(['TT-38K Radial Decoupler 1 of 4']);
    expect(stack.text('[data-test=headline]')).toMatch(/^4 stages, 1 not staged/);
    stack.menu('TT-38K Radial Decoupler 1 of 4', 'Stage it: a new stage that fires last');
    await stack.settled('the return', () => stack.unstaged().length === 0);
    expect(stack.rows()[0]).toBe('5: TT-38K Radial Decoupler 1 of 4');
  });

  it('drops a part on "Not staged" to take it out of the order', async () => {
    const { stack, sent } = await editor('unstaged');
    stack.drag('LV-T45', 'unstaged');
    await stack.settled('the move', () => stack.unstaged().length === 2);
    expect(sent.at(-1)).toMatchObject({ case: 'setPartStage', value: { to: { case: 'unstaged' } } });
  });

  it('adds an empty stage that fires last, and removes it again', async () => {
    const { stack, cases } = await editor('three-stage');
    stack.click('+ STAGE');
    await stack.settled('the new stage', () => stack.rows().length === 5);
    expect(stack.rows()[0]).toBe('5: Empty');
    stack.click('Remove stage 5');
    await stack.settled('its removal', () => stack.rows().length === 4);
    expect(cases()).toEqual(['addStage', 'removeStage']);
    stack.menu('stage 4', 'Add stage above');
    await stack.settled('another', () => stack.rows().length === 5);
    stack.menu('stage 5', 'Remove stage');
    await stack.settled('its removal', () => stack.rows().length === 4);
  });
});

describe('a command that is not carried out (Review Focus 3)', () => {
  it('is reported in the server\'s words, leaves the order as the document has it, and can be dismissed', async () => {
    // The stack offers nothing the server would refuse, so a refusal needs
    // the document to have changed under it: here the empty stage is
    // filled on the server between the frame the player sees and the click.
    const { stack, host } = await editor('unstaged');
    const before = stack.rows();
    expect(before[0]).toBe('4: Empty');
    const craft = host.world.craft!;
    const engine = craft.parts.find((p) => p.engine && !craft.stages.some((s) => s.parts.includes(p.id)))!;
    craft.setPartStage([engine.id], { stage: craft.stages[craft.stages.length - 1].id });
    stack.click('Remove stage 4');
    await stack.settled('the refusal', () => stack.all().includes('Not done.'));
    expect(stack.all()).toContain('Not done. The stage still holds 1 part; move it to another stage first.');
    expect(stack.rows()).toEqual(before);
    stack.click('Dismiss');
    expect(stack.all()).not.toContain('Not done.');
  });

  it('holds the stack still while the answer is on its way: nothing optimistic, no second command', async () => {
    const { stack, host, sent } = await editor('three-stage');
    host.world.commandDelayMs = 60;
    stack.drag('RT-10', { into: 2 });
    expect(stack.busy()).toBe(true);
    expect(stack.rows()).toEqual(THREE_STAGE);
    expect(document.querySelector('.staging-icon-btn--sent')?.getAttribute('aria-label')).toContain('RT-10');
    // A second change is not taken meanwhile.
    const count = sent.length;
    stack.drag('TD-12', { into: 4 });
    expect(stack.menuItems('TD-12')).toEqual([]);
    expect(document.querySelector<HTMLButtonElement>('.stager-add')?.disabled).toBe(true);
    expect(sent.length).toBe(count);
    await stack.settled('the answer');
    expect(stack.rows()).not.toEqual(THREE_STAGE);
    expect(document.querySelector('.staging-icon-btn--sent')).toBeNull();
  });

  it('says the connection is lost and stops taking changes, keeping the last order on show', async () => {
    const o = await editor('three-stage');
    o.drop();
    await until('the stale text', () => o.stack.all().includes('Connection lost.'));
    expect(o.stack.rows()).toEqual(THREE_STAGE);
    const count = o.sent.length;
    o.stack.drag('RT-10', { into: 2 });
    expect(o.sent.length).toBe(count);
    await until('the reconnect', () => !o.stack.all().includes('Connection lost.'));
    expect(o.stack.rows()).toEqual(THREE_STAGE);
  });
});

describe('in flight (STAGE-40, STAGE-41)', () => {
  async function flight() {
    const t = { now: 0 };
    const host = new MockHost(() => t.now);
    const { client, sent } = connect(host);
    const stack = mountFlightStack(client);
    live.push({ client, stack });
    const tick = async (to: number, what: string, cond: () => boolean) => {
      t.now = to;
      host.tick();
      await until(what, cond);
    };
    return { t, host, client, sent, stack, tick };
  }

  it('draws the stages still to fire with the next one marked; a fired stage\'s card is gone', async () => {
    const { stack, tick } = await flight();
    await until('the vessel\'s stages', () => stack.rows().length > 0);
    // The booster has been staged at T+0: what is left is the decoupler,
    // then the upper engine.
    await tick(1, 'the first stage to fire', () => stack.rows().length === 2);
    expect(stack.rows()).toEqual(['2: LV-H Vacuum Engine', '1: TD-25 Decoupler']);
    expect(stack.next()).toBe(1);
    expect(stack.figures()[0].dv).toBe(fmtDeltaV(3900));
    // The decoupler fires at T+34: its card goes, the engine fires next.
    await tick(35, 'the decoupler to fire', () => stack.rows().length === 1);
    expect(stack.rows()).toEqual(['1: LV-H Vacuum Engine']);
    expect(stack.next()).toBe(1);
  });

  it('puts out the parts lit by an icon that goes while the pointer is on it (its stage fired)', async () => {
    const { stack, tick } = await flight();
    await tick(1, 'the stages', () => stack.rows().length === 2);
    stack.enter('TD-25');
    expect(stack.highlighted.at(-1)).toHaveLength(1);
    // The decoupler fires at T+34 under the pointer: no mouse-leave comes.
    await tick(35, 'the decoupler to fire', () => stack.rows().length === 1);
    await until('the light to go out', () => stack.highlighted.at(-1)?.length === 0, 2_000);
  });

  it('reorders in flight with MoveStage addressed to the vessel, and draws the order the server sends back', async () => {
    const { stack, sent, tick, host } = await flight();
    await tick(1, 'the stages', () => stack.rows().length === 2);
    stack.drag('stage 2', { below: 1 });
    await stack.settled('the move', () => stack.rows()[0] === '2: TD-25 Decoupler');
    expect(sent.at(-1)).toEqual({ case: 'moveStage', value: { stage: 3, to: 0, vessel: 1 } });
    expect(stack.next()).toBe(1);
    expect(host.world.vessels.get(1)!.staging.stages.map((s) => s.id)).toEqual([3, 2]);
    // Parts are not taken out of staging in flight: they could not be found again.
    expect(stack.menuItems('LV-H')).not.toContain('Remove from staging');
  });
});

describe('the capped flight stack (STAGE-64)', () => {
  beforeEach(() => localStorage.clear());

  async function flight() {
    const t = { now: 0 };
    const host = new MockHost(() => t.now);
    const { client } = connect(host);
    let stack = mountFlightStack(client);
    const entry = { client, stack };
    live.push(entry);
    t.now = 1;
    host.tick();
    await until('the stages', () => stack.rows().length === 2);
    const addStage = async () => {
      const n = stack.rows().length + hiddenCount();
      stack.click('+ STAGE');
      await stack.settled('the new stage', () => stack.rows().length + hiddenCount() === n + 1);
    };
    const hiddenCount = () => Number(/^\+(\d+) more$/.exec(stack.more())?.[1] ?? 0);
    const remount = () => {
      stack.destroy();
      stack = mountFlightStack(client);
      entry.stack = stack;
      return stack;
    };
    return { stack: () => stack, addStage, remount };
  }

  it('has no toggle with three stages or fewer', async () => {
    const f = await flight();
    expect(f.stack().more()).toBe('');
    expect(f.stack().rows()).toHaveLength(2);
  });

  it('shows the next stage and the two after it, and how many more', async () => {
    const f = await flight();
    await f.addStage();
    await f.addStage();
    const s = f.stack();
    expect(s.rows()).toHaveLength(3);
    expect(s.more()).toBe('+1 more');
    // The next stage is the bottom card.
    expect(s.next()).toBe(Number(s.rows().at(-1)!.split(':')[0]));
  });

  it('opens to every stage and closes again', async () => {
    const f = await flight();
    await f.addStage();
    await f.addStage();
    const s = f.stack();
    s.toggleMore();
    expect(s.rows()).toHaveLength(4);
    expect(s.more()).toBe('Show fewer');
    s.toggleMore();
    expect(s.rows()).toHaveLength(3);
  });

  it('keeps the next stage in view when it opens, and when it comes up open (STAGE-27)', async () => {
    const proto = Element.prototype as unknown as { scrollIntoView?: (o?: unknown) => void };
    const had = proto.scrollIntoView;
    const scrolled: Element[] = [];
    proto.scrollIntoView = function (this: Element) { scrolled.push(this); };
    try {
      const f = await flight();
      await f.addStage();
      await f.addStage();
      const lit = () => document.querySelector('.stage-card--active');
      scrolled.length = 0;
      f.stack().toggleMore();
      expect(scrolled.at(-1)).toBe(lit());
      // Entering flight with it kept open: the stack is open from the first
      // drawing, and the next stage is brought into view once all are drawn.
      scrolled.length = 0;
      const again = f.remount();
      await until('the stages again', () => again.rows().length === 4);
      expect(scrolled.at(-1)).toBe(lit());
    } finally {
      proto.scrollIntoView = had;
    }
  });

  it('keeps its expanded state', async () => {
    const f = await flight();
    await f.addStage();
    await f.addStage();
    f.stack().toggleMore();
    const again = f.remount();
    await until('the stages again', () => again.rows().length > 0);
    expect(again.rows()).toHaveLength(4);
  });

  it('a stage added while capped raises the count, and the next stage stays on show (Review Focus 3)', async () => {
    const f = await flight();
    await f.addStage();
    await f.addStage();
    await f.addStage();
    const s = f.stack();
    expect(s.more()).toBe('+2 more');
    expect(s.next()).toBe(Number(s.rows().at(-1)!.split(':')[0]));
  });
});
