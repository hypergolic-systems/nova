import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  AbsentReason,
  CommandStatus,
  ProtocolVersion,
  RejectReason,
  TopicKind,
} from '../src/gen/nova_topics_pb';
import {
  CommandError,
  SessionTopic,
  VesselStructureTopic,
  VesselTanksTopic,
  sampleRamp,
  type TopicState,
} from '../src/core';
import { clock, rig, tanks, welcome } from './harness';

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

const noop = () => {};

describe('handshake', () => {
  it('sends Hello with the protocol version first, and nothing else until Welcome', () => {
    const r = rig({ clientName: 'test-ui' });
    r.client.subscribe(SessionTopic, undefined, noop);
    r.client.connect('ws://x', 'secret');
    expect(r.client.connection.status).toBe('connecting');
    r.socket.onopen?.({});
    expect(r.socket.sent).toHaveLength(1);
    expect(r.socket.of('hello')[0]).toMatchObject({
      protocol: ProtocolVersion.CURRENT, client: 'test-ui', token: 'secret',
    });
    r.socket.push(welcome());
    expect(r.client.connection).toMatchObject({ status: 'open', build: 'test', instance: 'i-1' });
  });

  it('always subscribes to the clock', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    expect(s.of('subscribe').map((x) => x.topic?.kind)).toEqual([TopicKind.CLOCK]);
  });

  it('stops for good when the server rejects it', () => {
    const r = rig();
    r.client.connect('ws://x');
    r.socket.onopen?.({});
    r.socket.push({
      kind: { case: 'reject', value: { reason: RejectReason.PROTOCOL_MISMATCH, message: 'old ui' } },
    });
    expect(r.client.connection.status).toBe('rejected');
    expect(r.client.connection.rejection).toEqual({
      reason: RejectReason.PROTOCOL_MISMATCH, message: 'old ui',
    });
    vi.advanceTimersByTime(60_000);
    expect(r.sockets).toHaveLength(1);
  });

  it('treats a Welcome with a different protocol version as a rejection', () => {
    const r = rig();
    r.client.connect('ws://x');
    r.socket.onopen?.({});
    r.socket.push(welcome(0, ProtocolVersion.CURRENT + 1));
    expect(r.client.connection.status).toBe('rejected');
    expect(r.socket.of('subscribe')).toHaveLength(0);
    vi.advanceTimersByTime(60_000);
    expect(r.sockets).toHaveLength(1);
  });
});

describe('subscription ref-counting', () => {
  it('shares one wire subscription among subscribers and releases it with the last', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();

    const a = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    const b = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    const subscribes = () => s.of('subscribe').filter((x) => x.topic?.kind === TopicKind.VESSEL_TANKS);
    expect(subscribes()).toHaveLength(1);
    expect(subscribes()[0].topic?.id).toBe('v-1');

    a.unsubscribe();
    expect(s.of('unsubscribe')).toHaveLength(0);
    b.unsubscribe();
    expect(s.of('unsubscribe').map((u) => u.sub)).toEqual([subscribes()[0].sub]);
  });

  it('keeps the wire subscription count equal to the number of distinct topics held', () => {
    const r = rig();
    r.client.connect('ws://x');
    r.handshake();
    const base = r.client.wireSubscriptionCount; // the clock
    const subs = [
      r.client.subscribe(VesselTanksTopic, 'v-1', noop),
      r.client.subscribe(VesselTanksTopic, 'v-1', noop),
      r.client.subscribe(VesselTanksTopic, 'v-2', noop),
      r.client.subscribe(VesselStructureTopic, 'v-1', noop),
      r.client.subscribe(SessionTopic, undefined, noop),
      r.client.subscribe(SessionTopic, undefined, noop),
    ];
    expect(r.client.wireSubscriptionCount).toBe(base + 4);
    for (const s of subs) s.unsubscribe();
    expect(r.client.wireSubscriptionCount).toBe(base);
  });

  it('treats a repeated unsubscribe as a no-op', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    const a = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    const b = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    a.unsubscribe();
    a.unsubscribe();
    expect(s.of('unsubscribe')).toHaveLength(0);
    b.unsubscribe();
    expect(s.of('unsubscribe')).toHaveLength(1);
  });

  it('never calls a listener inside subscribe(); a late subscriber reads the shared state', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    s.push(tanks(s.subId(TopicKind.VESSEL_TANKS, 'v-1'), { 'p-1': { ut: 0, value: 10, rate: 0 } }));

    const calls: unknown[] = [];
    const late = r.client.subscribe(VesselTanksTopic, 'v-1', (st) => calls.push(st));
    expect(calls).toHaveLength(0);
    expect(late.state.status).toBe('live');
    expect(late.state.data?.get('p-1')?.slices[0].amount?.value).toBe(10);
  });

  it('discards a topic\'s state with its last subscriber and uses a new wire id next time', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    const first = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    const firstId = s.subId(TopicKind.VESSEL_TANKS, 'v-1');
    s.push(tanks(firstId, { 'p-1': { ut: 0, value: 10, rate: 0 } }));
    first.unsubscribe();

    const second = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    expect(second.state.status).toBe('pending');
    expect(second.state.data).toBeUndefined();
    const secondId = s.subId(TopicKind.VESSEL_TANKS, 'v-1');
    expect(secondId).not.toBe(firstId);

    // A frame still in flight for the released subscription changes nothing.
    s.push(tanks(firstId, { 'p-1': { ut: 0, value: 99, rate: 0 } }));
    expect(second.state.status).toBe('pending');
  });

  it('registers subscriptions made before the connection is open and sends them on Welcome', () => {
    const r = rig();
    r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    r.client.connect('ws://x');
    r.socket.onopen?.({});
    expect(r.socket.of('subscribe')).toHaveLength(0);
    r.socket.push(welcome());
    expect(r.socket.of('subscribe').map((x) => x.topic?.kind).sort()).toEqual(
      [TopicKind.CLOCK, TopicKind.VESSEL_TANKS].sort(),
    );
  });
});

describe('topic state', () => {
  function live() {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    const states: TopicState<ReadonlyMap<string, any>>[] = [];
    const sub = r.client.subscribe(VesselTanksTopic, 'v-1', (st) => states.push(st));
    return { r, s, sub, states, id: s.subId(TopicKind.VESSEL_TANKS, 'v-1') };
  }

  it('a delta replaces the entries it names, removes the ones it lists, and leaves the rest untouched', () => {
    const { s, sub, id } = live();
    s.push(tanks(id, {
      a: { ut: 0, value: 1, rate: 0 },
      b: { ut: 0, value: 2, rate: 0 },
      c: { ut: 0, value: 3, rate: 0 },
    }));
    const before = sub.state.data!;
    s.push(tanks(id, { b: { ut: 5, value: 20, rate: -1 } }, { delta: true, removed: ['c'] }));
    const after = sub.state.data!;

    expect(after).not.toBe(before);                 // a new map: Svelte sees the change
    expect([...after.keys()].sort()).toEqual(['a', 'b']);
    expect(after.get('a')).toBe(before.get('a'));   // untouched entry keeps identity
    expect(after.get('b')?.slices[0].amount?.value).toBe(20);
  });

  it('a non-delta frame replaces everything', () => {
    const { s, sub, id } = live();
    s.push(tanks(id, { a: { ut: 0, value: 1, rate: 0 }, b: { ut: 0, value: 2, rate: 0 } }));
    s.push(tanks(id, { z: { ut: 0, value: 9, rate: 0 } }));
    expect([...sub.state.data!.keys()]).toEqual(['z']);
  });

  it('reports an absent entity with its reason and successor, and recovers if data follows', () => {
    const { s, sub, id } = live();
    s.push({
      kind: { case: 'absent', value: { sub: id, reason: AbsentReason.MERGED, successor: 'v-9' } },
    });
    expect(sub.state).toMatchObject({
      status: 'absent', data: undefined, absent: { reason: AbsentReason.MERGED, successor: 'v-9' },
    });
    s.push(tanks(id, { a: { ut: 0, value: 1, rate: 0 } }));
    expect(sub.state.status).toBe('live');
    expect(sub.state.absent).toBeUndefined();
  });

  it('applies one ServerMessage atomically: each listener runs once, after every event', () => {
    const { s, sub, states, id } = live();
    s.push(
      tanks(id, { a: { ut: 0, value: 1, rate: 0 } }),
      tanks(id, { a: { ut: 1, value: 2, rate: 0 } }, { delta: true }),
      tanks(id, { b: { ut: 1, value: 3, rate: 0 } }, { delta: true }),
    );
    expect(states).toHaveLength(1);
    expect([...states[0].data!.keys()]).toEqual(['a', 'b']);
    expect(sub.state).toBe(states[0]);
  });

  it('ignores a payload of the wrong type for the topic', () => {
    const { s, sub, id } = live();
    const warn = vi.spyOn(console, 'warn').mockImplementation(noop);
    s.push(clock(id, { ut: 1, serverTime: 0 }));
    expect(sub.state.status).toBe('pending');
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });
});

describe('timeline epoch (quickload, revert)', () => {
  it('voids every topic when the epoch changes, and the snapshot in the same message replaces it without a gap', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    const seen: TopicState<unknown>[] = [];
    const tk = r.client.subscribe(VesselTanksTopic, 'v-1', (st) => seen.push(st));
    const gone = r.client.subscribe(VesselTanksTopic, 'v-2', noop);
    const clockId = s.subId(TopicKind.CLOCK);
    const v1 = s.subId(TopicKind.VESSEL_TANKS, 'v-1');
    const v2 = s.subId(TopicKind.VESSEL_TANKS, 'v-2');

    s.push(
      clock(clockId, { ut: 5000, serverTime: 0, epoch: 1 }),
      tanks(v1, { a: { ut: 5000, value: 10, rate: -1 } }),
      tanks(v2, { b: { ut: 5000, value: 10, rate: 0 } }),
    );
    seen.length = 0;

    // Quickload: UT rewinds; v-1 is re-sent in the same message, v-2 is not
    // (the server answers it a moment later).
    s.push(
      clock(clockId, { ut: 1000, serverTime: 0, epoch: 2 }),
      tanks(v1, { a: { ut: 1000, value: 80, rate: -1 } }),
    );
    expect(r.client.clock.epoch).toBe(2);
    expect(seen).toHaveLength(1);
    expect(seen[0].status).toBe('live');
    expect(tk.state.data?.get('a')?.slices[0].amount?.value).toBe(80);
    // Nothing from the old timeline survives for the topic not yet re-sent.
    expect(gone.state).toMatchObject({ status: 'pending', data: undefined });

    s.push({ kind: { case: 'absent', value: { sub: v2, reason: AbsentReason.UNKNOWN } } });
    expect(gone.state.status).toBe('absent');
  });

  it('a clock frame in the same epoch voids nothing', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    const tk = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    const clockId = s.subId(TopicKind.CLOCK);
    s.push(clock(clockId, { ut: 0, serverTime: 0 }));
    s.push(tanks(s.subId(TopicKind.VESSEL_TANKS, 'v-1'), { a: { ut: 0, value: 10, rate: 0 } }));
    s.push(clock(clockId, { ut: 50, rate: 100, serverTime: 0 }));
    expect(tk.state.status).toBe('live');
  });
});

describe('interpolation through the client clock', () => {
  it('follows warp, pause and a rewind, sampling one frame the whole time', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    const tk = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    const clockId = s.subId(TopicKind.CLOCK);
    const tanksId = s.subId(TopicKind.VESSEL_TANKS, 'v-1');
    const read = () => sampleRamp(tk.state.data!.get('a')!.slices[0].amount!, r.client.clock.ut());

    s.push(
      clock(clockId, { ut: 1000, rate: 1, serverTime: 0 }),
      tanks(tanksId, { a: { ut: 1000, value: 100, rate: -1, capacity: 100 } }),
    );
    r.now = 10;
    expect(read()).toBe(90);                        // 10 s at 1x

    s.push(clock(clockId, { ut: 1010, rate: 5, serverTime: 10 }));
    r.now = 12;
    expect(read()).toBe(80);                        // 2 s at 5x

    s.push(clock(clockId, { ut: 1020, rate: 5, paused: true, serverTime: 12 }));
    r.now = 100;
    expect(read()).toBe(80);                        // paused

    s.push(clock(clockId, { ut: 1020, rate: 1000, serverTime: 100 }));
    r.now = 101;
    expect(read()).toBe(0);                         // clamped at empty, not -920

    s.push(
      clock(clockId, { ut: 1000, rate: 1, serverTime: 101, epoch: 2 }),
      tanks(tanksId, { a: { ut: 1000, value: 100, rate: -1, capacity: 100 } }),
    );
    r.now = 104;
    expect(read()).toBe(97);                        // rewound and running again
  });

  it('estimates the server-clock offset from the round trip with the least delay', () => {
    const r = rig({ pingIntervalMs: 1000 });
    r.client.connect('ws://x');
    r.now = 10;
    r.socket.onopen?.({});          // Hello sent at local 10
    r.now = 10.4;                   // slow first round trip
    r.socket.push(welcome(1000.3)); // true offset is 990; this sample says 990.1
    const s = r.socket;
    expect(r.client.clock.offset).toBeCloseTo(990.1, 9);

    // The ping sent on Welcome comes back after a 2 ms round trip.
    const ping = s.of('ping')[0];
    r.now = 10.402;
    s.push({ kind: { case: 'pong', value: { nonce: ping.nonce, serverTime: 1000.401 } } });
    expect(r.client.clock.offset).toBeCloseTo(990, 9);

    // A later, slower sample does not displace the better one.
    vi.advanceTimersByTime(1000);
    const ping2 = s.of('ping')[1];
    r.now = 11.9;
    s.push({ kind: { case: 'pong', value: { nonce: ping2.nonce, serverTime: 1001.6 } } });
    expect(r.client.clock.offset).toBeCloseTo(990, 9);
  });
});

describe('reconnect', () => {
  function connected() {
    const r = rig({ reconnectMinMs: 100, reconnectMaxMs: 400 });
    r.client.connect('ws://x');
    const s = r.handshake();
    return { r, s };
  }

  it('keeps the last data, marked stale, and freezes the clock while the connection is down', () => {
    const { r, s } = connected();
    const tk = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    s.push(
      clock(s.subId(TopicKind.CLOCK), { ut: 100, rate: 10, serverTime: 0 }),
      tanks(s.subId(TopicKind.VESSEL_TANKS, 'v-1'), { a: { ut: 100, value: 50, rate: -1 } }),
    );
    r.now = 1;
    s.drop();
    expect(r.client.connection.status).toBe('waiting');
    expect(tk.state).toMatchObject({ status: 'live', stale: true });
    expect(tk.state.data?.get('a')).toBeDefined();
    r.now = 50;
    expect(r.client.clock.frozen).toBe(true);
    expect(r.client.clock.ut()).toBe(110);
  });

  it('resubscribes exactly the topics still held, and the new snapshot clears stale', () => {
    const { r, s } = connected();
    const tk = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    const released = r.client.subscribe(VesselStructureTopic, 'v-1', noop);
    s.push(tanks(s.subId(TopicKind.VESSEL_TANKS, 'v-1'), { a: { ut: 0, value: 50, rate: 0 } }));
    released.unsubscribe();

    s.drop();
    vi.advanceTimersByTime(100);
    expect(r.sockets).toHaveLength(2);
    const s2 = r.handshake();
    expect(s2.of('hello')).toHaveLength(1);
    expect(s2.of('subscribe').map((x) => `${x.topic?.kind}/${x.topic?.id}`).sort()).toEqual(
      [`${TopicKind.CLOCK}/`, `${TopicKind.VESSEL_TANKS}/v-1`].sort(),
    );

    expect(tk.state.stale).toBe(true);
    s2.push(tanks(s2.subId(TopicKind.VESSEL_TANKS, 'v-1'), { b: { ut: 0, value: 7, rate: 0 } }));
    expect(tk.state).toMatchObject({ status: 'live', stale: false });
    expect([...tk.state.data!.keys()]).toEqual(['b']);   // replaced, not merged with stale data
  });

  it('does not merge a delta into stale data', () => {
    const { r, s } = connected();
    const tk = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    s.push(tanks(s.subId(TopicKind.VESSEL_TANKS, 'v-1'), { a: { ut: 0, value: 50, rate: 0 } }));
    s.drop();
    vi.advanceTimersByTime(100);
    const s2 = r.handshake();
    s2.push(tanks(s2.subId(TopicKind.VESSEL_TANKS, 'v-1'), { b: { ut: 0, value: 7, rate: 0 } }, { delta: true }));
    expect([...tk.state.data!.keys()]).toEqual(['b']);
  });

  it('ignores frames addressed with wire ids of the previous connection', () => {
    const { r, s } = connected();
    const a = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    const oldId = s.subId(TopicKind.VESSEL_TANKS, 'v-1');
    s.drop();
    vi.advanceTimersByTime(100);
    const s2 = r.handshake();
    const newId = s2.subId(TopicKind.VESSEL_TANKS, 'v-1');
    expect(newId).not.toBe(oldId);
    s2.push(tanks(oldId, { x: { ut: 0, value: 1, rate: 0 } }));
    expect(a.state.status).toBe('pending');
  });

  it('backs off: the retry delay doubles to the maximum and resets after a successful handshake', () => {
    const { r, s } = connected();
    s.drop();
    const failAfter = (ms: number) => {
      const before = r.sockets.length;
      vi.advanceTimersByTime(ms - 1);
      expect(r.sockets).toHaveLength(before);
      vi.advanceTimersByTime(1);
      expect(r.sockets).toHaveLength(before + 1);
      r.socket.drop();
    };
    failAfter(100);
    failAfter(200);
    failAfter(400);
    failAfter(400);

    vi.advanceTimersByTime(400);
    r.handshake();
    expect(r.client.connection.status).toBe('open');
    r.socket.drop();
    failAfter(100);
  });

  it('moves to a new address when told to, without waiting for the old one', () => {
    const { r, s } = connected();
    r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    r.client.connect('ws://y');
    expect(s.closedByClient).toBe(true);
    expect(r.socket.url).toBe('ws://y');
    const s2 = r.handshake();
    expect(s2.of('subscribe')).toHaveLength(2);
    // The old socket's late close must not disturb the new connection.
    s.drop();
    expect(r.client.connection.status).toBe('open');
  });

  it('unsubscribing while disconnected sends nothing and is not resubscribed', () => {
    const { r, s } = connected();
    const a = r.client.subscribe(VesselTanksTopic, 'v-1', noop);
    s.drop();
    a.unsubscribe();
    vi.advanceTimersByTime(100);
    const s2 = r.handshake();
    expect(s2.of('subscribe').map((x) => x.topic?.kind)).toEqual([TopicKind.CLOCK]);
    expect(s2.of('unsubscribe')).toHaveLength(0);
  });
});

describe('commands', () => {
  const op = {
    case: 'setTankCooling' as const,
    value: { part: 'p-1', tank: 0, slice: 0, stage: 1 },
  };

  function connected() {
    const r = rig({ commandTimeoutMs: 1000, reconnectMinMs: 100 });
    r.client.connect('ws://x');
    return { r, s: r.handshake() };
  }

  it('sends the op with a fresh id and resolves on OK', async () => {
    const { r, s } = connected();
    const p1 = r.client.command(op);
    const p2 = r.client.command(op);
    const sent = s.of('command');
    expect(sent).toHaveLength(2);
    expect(sent[0].id).not.toBe(sent[1].id);
    expect(sent[0].op).toMatchObject({ case: 'setTankCooling', value: { part: 'p-1', stage: 1 } });
    s.push({ kind: { case: 'result', value: { id: sent[1].id, status: CommandStatus.OK } } });
    s.push({ kind: { case: 'result', value: { id: sent[0].id, status: CommandStatus.OK } } });
    await expect(Promise.all([p1, p2])).resolves.toBeDefined();
  });

  it('rejects with the server\'s status and message', async () => {
    const { r, s } = connected();
    const p = r.client.command(op);
    s.push({
      kind: {
        case: 'result',
        value: { id: s.of('command')[0].id, status: CommandStatus.REFUSED, message: 'no cryocooler' },
      },
    });
    await expect(p).rejects.toMatchObject({
      name: 'CommandError', status: CommandStatus.REFUSED, message: 'no cryocooler',
    });
  });

  it('has applied the effect, and told the views, before the promise settles', async () => {
    const { r, s } = connected();
    const order: string[] = [];
    r.client.subscribe(VesselTanksTopic, 'v-1', () => order.push('view'));
    const p = r.client.command(op).then(() => order.push('command'));
    s.push(
      tanks(s.subId(TopicKind.VESSEL_TANKS, 'v-1'), { a: { ut: 0, value: 1, rate: 0 } }),
      { kind: { case: 'result', value: { id: s.of('command')[0].id, status: CommandStatus.OK } } },
    );
    await p;
    expect(order).toEqual(['view', 'command']);
  });

  it('fails at once when not connected, and sends nothing later', async () => {
    const r = rig();
    await expect(r.client.command(op)).rejects.toMatchObject({ status: 'disconnected' });
    r.client.connect('ws://x');
    const s = r.handshake();
    expect(s.of('command')).toHaveLength(0);
  });

  it('fails commands in flight when the connection drops, and does not resend them', async () => {
    const { r, s } = connected();
    const p = r.client.command(op);
    s.drop();
    await expect(p).rejects.toBeInstanceOf(CommandError);
    await expect(p).rejects.toMatchObject({ status: 'disconnected' });
    vi.advanceTimersByTime(100);
    const s2 = r.handshake();
    expect(s2.of('command')).toHaveLength(0);
  });

  it('times out, and a result arriving afterwards is ignored', async () => {
    const { r, s } = connected();
    const p = r.client.command(op);
    const assertion = expect(p).rejects.toMatchObject({ status: 'timeout' });
    vi.advanceTimersByTime(1000);
    await assertion;
    s.push({ kind: { case: 'result', value: { id: s.of('command')[0].id, status: CommandStatus.OK } } });
  });
});
