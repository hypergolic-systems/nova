// @vitest-environment happy-dom
// The staging stack as a player meets it, on the in-memory mock of the
// topic channel: every state it can be in, and every way of changing the
// order from the keyboard. (Pointer geometry is tested in staging.test.ts;
// the same states against the real server are in server-e2e.test.ts.)

import { TopicClient, type SocketLike } from '@nova/topic-client/core';
import { afterEach, describe, expect, it } from 'vitest';
import { MockHost } from '../../../../packages/topic-client/mock/session';
import { mountStack, until, type Stack } from './test/driver';

let live: { client: TopicClient; stack: Stack }[] = [];
afterEach(() => {
  for (const { client, stack } of live) {
    stack.destroy();
    client.destroy();
  }
  live = [];
});

function open(fixture: string, opts: { connect?: boolean } = {}) {
  const host = new MockHost(() => performance.now() / 1000);
  host.world.openCraft(fixture);
  host.world.drain();
  const sent: string[] = [];
  let drop = (): void => {};
  const client = new TopicClient({
    createSocket: () => {
      const socket: SocketLike = {
        binaryType: '',
        onopen: null, onmessage: null, onclose: null, onerror: null,
        send: (bytes) => { sent.push('m'); session.receive(bytes); },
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
  if (opts.connect !== false) client.connect('mem://mock');
  const stack = mountStack(client);
  live.push({ client, stack });
  return { host, client, stack, sent, drop: () => drop() };
}

async function ready(fixture: string) {
  const o = open(fixture);
  await until(`${fixture} to be drawn`, () => o.stack.all().length > 0 && !/Waiting/.test(o.stack.all()));
  return o;
}

describe('what the stack shows', () => {
  it('draws a three-stage rocket like the rocket: last to fire at the top, symmetric parts as one row', async () => {
    const { stack } = await ready('three-stage');
    expect(stack.rows()).toEqual([
      '4: LV-909 "Terrier" Liquid Fuel Engine',
      '3: TD-12 Decoupler',
      '2: TT-38K Radial Decoupler ×4',
      '1: RT-10 "Hammer" Solid Fuel Booster ×4 | LV-T45 "Swivel" Liquid Fuel Engine',
    ]);
    expect(stack.text('[data-test=headline]')).toMatch(/^4 stages Δv [\d,]+ m\/s$/);
    expect(stack.text('[data-test=launch]')).toBe('launchable');
    expect(stack.all()).toContain('Fires first');
    expect(stack.unstaged()).toEqual([]);
  });

  it('tells engines from decouplers by a labelled shape on every row', async () => {
    const { stack } = await ready('three-stage');
    const kinds = [...document.querySelectorAll('.stk__part')].map((p) => p.querySelector('svg')?.getAttribute('aria-label'));
    expect(kinds).toEqual(['Engine', 'Decoupler', 'Decoupler', 'Solid motor', 'Engine']);
    // A solid motor is drawn solid, and its row says what that means.
    const solid = [...document.querySelectorAll('.stk__item')].find((i) => i.textContent?.includes('Hammer'))!;
    expect(solid.getAttribute('title')).toContain('once lit it burns to empty, whatever the throttle');
    expect(solid.querySelector('path')?.getAttribute('fill')).toBe('currentColor');
    void stack;
  });

  it('says why there is nothing to show, in each case there is nothing', async () => {
    expect((await ready('none')).stack.all()).toContain('No craft is open in the editor.');
    expect((await ready('empty')).stack.all()).toContain('No parts yet.');
    expect((await ready('probe')).stack.all()).toContain('One part, and it does not fire.');
    expect((await ready('satellite')).stack.all()).toContain('Nothing on this craft fires.');
    const offline = open('three-stage', { connect: false });
    await until('offline text', () => offline.stack.all().includes('no server address is known'));
    expect(offline.stack.rows()).toEqual([]);
  });

  it('holds a place for the first frame instead of claiming there is no craft', () => {
    const { stack } = open('three-stage');
    expect(stack.all()).toContain('Waiting for nova-server.');
  });

  it('shows the scale case whole: 15 stages, every part that fires accounted for', async () => {
    const { stack } = await ready('large');
    expect(stack.rows()).toHaveLength(15);
    const counted = stack.firing().flat().reduce((n, row) => n + Number(/×(\d+)$/.exec(row)?.[1] ?? 1), 0);
    expect(counted).toBe(85);
    expect(document.querySelectorAll('.stk__part').length).toBeLessThanOrEqual(30);
  });

  it('reports detached parts, and a craft that cannot be launched, in words', async () => {
    const detached = await ready('detached');
    expect(detached.stack.all()).toContain('3 parts detached. They keep their place in the order');
    expect(detached.stack.rows()).toEqual([
      '3: LV-909 "Terrier" Liquid Fuel Engine',
      '2: 1 detached part keeps this place',
      '1: 1 detached part keeps this place',
    ]);
    // Such a stage cannot be removed, so nothing offers to: no button, and
    // Delete on it sends nothing.
    expect([...document.querySelectorAll('.stk button')].map((b) => b.textContent?.trim())).not.toContain('Remove');
    const count = detached.sent.length;
    detached.stack.focus('stage 2');
    detached.stack.press('Delete');
    expect(detached.sent.length).toBe(count);
    const bad = await ready('undefined-part');
    expect(bad.stack.text('[data-test=launch]')).toBe('The craft uses Mk1-3 Command Pod, which has no Nova definition.');
  });

  it('lists parts that could fire and are in no stage, apart from the stages', async () => {
    const { stack } = await ready('unstaged');
    expect(stack.unstaged()).toEqual(['LV-909 "Terrier" Liquid Fuel Engine']);
    expect(stack.text('[data-test=headline]')).toMatch(/^3 stages, 1 not staged Δv [\d,]+ m\/s$/);
    expect(stack.rows()[0]).toBe('4: Empty');
  });

  it('lights in the scene the parts a row stands for, and clears them on leaving', async () => {
    const { stack } = await ready('three-stage');
    const row = [...document.querySelectorAll('.stk__part')].find((p) => p.textContent?.includes('Hammer'))!;
    row.dispatchEvent(new Event('pointerenter'));
    row.dispatchEvent(new Event('pointerleave'));
    expect(stack.highlighted.map((p) => p.length)).toEqual([4, 0]);
  });
});

describe('changing the order from the keyboard', () => {
  it('is one tab stop, walked with the arrow keys', async () => {
    const { stack } = await ready('three-stage');
    const stops = () => [...document.querySelectorAll('.stk [data-key]')].filter((e) => e.getAttribute('tabindex') === '0');
    expect(stops()).toHaveLength(1);
    stack.focus('stage 4');
    stack.press('ArrowDown', 'ArrowDown');
    expect(document.activeElement?.getAttribute('aria-label')).toBe('Stage 3 of 4, 1 part');
    stack.press('End');
    expect(document.activeElement?.textContent).toContain('Swivel');
    expect(stops()).toHaveLength(1);
    stack.press('Home');
    expect(document.activeElement?.getAttribute('aria-label')).toBe('Stage 4 of 4, 1 part');
  });

  it('carries a symmetry group to another stage, and keeps the keyboard on it', async () => {
    const { stack } = await ready('three-stage');
    stack.focus('RT-10');
    stack.press('Enter');
    expect(stack.all()).toContain('Up and Down choose where. Enter puts it down, Escape cancels.');
    stack.press('ArrowUp');
    expect(stack.all()).toContain('A new stage: fires between stage 1 and stage 2.');
    stack.press('ArrowUp');
    expect(stack.all()).toContain('Into stage 2.');
    stack.press('Enter');
    await stack.settled('the move');
    expect(stack.firing()).toEqual([
      ['LV-T45 "Swivel" Liquid Fuel Engine'],
      ['TT-38K Radial Decoupler ×4', 'RT-10 "Hammer" Solid Fuel Booster ×4'],
      ['TD-12 Decoupler'],
      ['LV-909 "Terrier" Liquid Fuel Engine'],
    ]);
    expect(document.activeElement?.textContent).toContain('Hammer');
  });

  it('keeps the keyboard on a part whose row changes as it moves: out of its group and back into it', async () => {
    const { stack } = await ready('three-stage');
    stack.focus('RT-10');
    stack.press('g', 'ArrowDown', 'Delete');
    await stack.settled('the move', () => stack.unstaged().length === 1);
    expect(document.activeElement?.closest('.stk__un')?.textContent).toContain('1 of 4');
    // Whichever member left, the rest are one row again.
    expect(stack.rows()[3]).toBe('1: RT-10 "Hammer" Solid Fuel Booster ×3 of 4 | LV-T45 "Swivel" Liquid Fuel Engine');
    stack.press('Enter', 'ArrowUp', 'ArrowUp');
    expect(stack.all()).toContain('Into stage 1.');
    stack.press('Enter');
    await stack.settled('the return', () => stack.unstaged().length === 0);
    expect(stack.rows()[3]).toContain('RT-10 "Hammer" Solid Fuel Booster ×4');
    expect(document.activeElement?.closest('.stk__part')?.textContent).toContain('×4');
  });

  it('puts a part between two stages as a new stage, and drops the stage it emptied', async () => {
    const { stack } = await ready('three-stage');
    stack.focus('TD-12 Decoupler');
    stack.press(' ', 'ArrowDown', 'ArrowDown', 'ArrowDown');
    // Its own stage's edges change nothing and are skipped: stage 2, then
    // between 1 and 2, then stage 1.
    expect(stack.all()).toContain('Into stage 1.');
    stack.press('ArrowUp');
    expect(stack.all()).toContain('A new stage: fires between stage 1 and stage 2.');
    stack.press('Enter');
    await stack.settled('the move');
    expect(stack.firing().map((s) => s[0])).toEqual([
      'RT-10 "Hammer" Solid Fuel Booster ×4', 'TD-12 Decoupler', 'TT-38K Radial Decoupler ×4', 'LV-909 "Terrier" Liquid Fuel Engine',
    ]);
  });

  it('carries a stage to another place in the order', async () => {
    const { stack } = await ready('three-stage');
    stack.focus('stage 1');
    stack.press('Enter', 'ArrowUp', 'ArrowUp', 'ArrowUp');
    expect(stack.all()).toContain('Here: fires last.');
    stack.press('Enter');
    await stack.settled('the move');
    expect(stack.rows()[0]).toBe('4: RT-10 "Hammer" Solid Fuel Booster ×4 | LV-T45 "Swivel" Liquid Fuel Engine');
    expect(stack.rows()[3]).toBe('1: TT-38K Radial Decoupler ×4');
  });

  it('sends nothing when a carry is cancelled, or put down where it was', async () => {
    const { stack, sent } = await ready('three-stage');
    const before = stack.rows();
    const count = sent.length;
    stack.focus('RT-10');
    stack.press('Enter', 'ArrowUp', 'Escape');
    stack.press('Enter', 'Enter');
    await stack.settled('nothing');
    expect(stack.rows()).toEqual(before);
    expect(sent.length).toBe(count);
    expect(stack.all()).not.toContain('Up and Down choose where');
  });

  it('takes a part out of staging with Delete, and one member of a group by itself after G', async () => {
    const { stack } = await ready('three-stage');
    stack.focus('TT-38K');
    stack.press('g');
    expect(stack.rows()[2]).toBe('2: TT-38K Radial Decoupler 1 of 4 | TT-38K Radial Decoupler 1 of 4 | TT-38K Radial Decoupler 1 of 4 | TT-38K Radial Decoupler 1 of 4');
    stack.press('Delete');
    await stack.settled('the move', () => stack.unstaged().length === 1);
    expect(stack.unstaged()).toEqual(['TT-38K Radial Decoupler 1 of 4']);
    // The three that stayed are a group again, and say they are three of four.
    expect(stack.rows()[2]).toBe('2: TT-38K Radial Decoupler ×3 of 4');
    expect(stack.text('[data-test=headline]')).toMatch(/^4 stages, 1 not staged Δv [\d,]+ m\/s$/);
  });

  it('opens and joins a symmetry group from its count, with the pointer', async () => {
    const { stack, sent } = await ready('three-stage');
    const count = sent.length;
    stack.click('×4'); // the first as drawn: the radial decouplers
    expect(stack.rows()[2]).toContain('TT-38K Radial Decoupler 1 of 4 | TT-38K Radial Decoupler 1 of 4');
    stack.click('1 of 4');
    expect(stack.rows()[2]).toBe('2: TT-38K Radial Decoupler ×4');
    // A way of looking, not a change to the craft.
    expect(sent.length).toBe(count);
  });

  it('adds an empty stage that fires last, and removes it again', async () => {
    const { stack } = await ready('three-stage');
    stack.click('Add stage');
    await stack.settled('the new stage', () => stack.rows().length === 5);
    expect(stack.rows()[0]).toBe('5: Empty');
    stack.focus('stage 5');
    stack.press('Delete');
    await stack.settled('its removal', () => stack.rows().length === 4);
    expect(stack.rows()[0]).toBe('4: LV-909 "Terrier" Liquid Fuel Engine');
  });
});

describe('a command that is not carried out', () => {
  it('is reported in the server\'s words, changes nothing, and can be dismissed', async () => {
    // The stack offers nothing the server would refuse, so a refusal needs
    // the document to have changed under it: here a stage is filled, on
    // the server, between the frame the player sees and the click.
    const { stack, host } = await ready('unstaged');
    const before = stack.rows();
    expect(before[0]).toBe('4: Empty');
    const craft = host.world.craft!;
    const engine = craft.parts.find((p) => p.engine && !craft.stages.some((s) => s.parts.includes(p.id)))!;
    craft.setPartStage([engine.id], { stage: craft.stages[craft.stages.length - 1].id });
    stack.click('Remove');
    await stack.settled('the refusal', () => stack.all().includes('Not done.'));
    expect(stack.all()).toContain('Not done. The stage still holds 1 part; move it to another stage first.');
    expect(stack.rows()).toEqual(before);
    stack.click('Dismiss');
    expect(stack.all()).not.toContain('Not done.');
  });

  it('holds the stack still while the answer is on its way: nothing optimistic, no second command', async () => {
    const { stack, host, sent } = await ready('three-stage');
    host.world.commandDelayMs = 60;
    const before = stack.rows();
    stack.focus('RT-10');
    stack.press('Enter', 'ArrowUp', 'ArrowUp', 'Enter');
    expect(stack.busy()).toBe(true);
    expect(stack.rows()).toEqual(before);
    expect(document.querySelector('.stk__part--sent')?.textContent).toContain('Hammer');
    // A second change is not accepted meanwhile.
    const count = sent.length;
    stack.press('Enter');
    expect(stack.all()).not.toContain('Up and Down choose where');
    expect(document.querySelector<HTMLButtonElement>('.stk__bar button')?.disabled).toBe(true);
    expect(sent.length).toBe(count);
    await stack.settled('the answer');
    expect(stack.rows()).not.toEqual(before);
    expect(document.querySelector('.stk__part--sent')).toBeNull();
  });

  it('says the connection is lost and stops taking changes, keeping the last order on show', async () => {
    const o = await ready('three-stage');
    const { stack, sent } = o;
    const before = stack.rows();
    o.drop();
    await until('the stale text', () => stack.all().includes('Connection lost.'));
    expect(stack.rows()).toEqual(before);
    expect(document.querySelector<HTMLButtonElement>('.stk__bar button')?.disabled).toBe(true);
    const count = sent.length;
    stack.focus('RT-10');
    stack.press('Enter');
    expect(stack.all()).not.toContain('Up and Down choose where');
    expect(sent.length).toBe(count);
    // The client reconnects by itself; the server's document replaces the stale one.
    await until('the reconnect', () => !stack.all().includes('Connection lost.'));
    expect(stack.rows()).toEqual(before);
    expect(document.querySelector<HTMLButtonElement>('.stk__bar button')?.disabled).toBe(false);
  });
});
