// @vitest-environment happy-dom
// The Svelte bindings: subscriptions follow component lifetime and the
// reactive id; clock readers re-run only while UT is moving.

import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { TopicKind } from '../src/gen/nova_topics_pb';
import { VesselTanksTopic } from '../src/core';
import { setNovaClient, useSimClock, useTopic, type TopicRefState } from '../src/svelte';
import { clock, rig, tanks } from './harness';

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

function connected() {
  const r = rig();
  setNovaClient(r.client);
  r.client.connect('ws://x');
  return { r, s: r.handshake() };
}

const tankSubs = (s: ReturnType<typeof connected>['s']) =>
  s.of('subscribe').filter((x) => x.topic?.kind === TopicKind.VESSEL_TANKS);

describe('useTopic', () => {
  it('holds the subscription exactly as long as the owning effect scope lives', () => {
    const { s } = connected();
    const dispose = $effect.root(() => {
      useTopic(VesselTanksTopic, 'v-1');
    });
    flushSync();
    expect(tankSubs(s)).toHaveLength(1);
    expect(s.of('unsubscribe')).toHaveLength(0);
    dispose();
    expect(s.of('unsubscribe').map((u) => u.sub)).toEqual([tankSubs(s)[0].sub]);
  });

  it('shares one wire subscription between components', () => {
    const { s } = connected();
    const a = $effect.root(() => { useTopic(VesselTanksTopic, 'v-1'); });
    const b = $effect.root(() => { useTopic(VesselTanksTopic, 'v-1'); });
    flushSync();
    expect(tankSubs(s)).toHaveLength(1);
    a();
    expect(s.of('unsubscribe')).toHaveLength(0);
    b();
    expect(s.of('unsubscribe')).toHaveLength(1);
  });

  it('follows a reactive id and never shows the previous id\'s data', () => {
    const { s } = connected();
    let id = $state<string | undefined>('v-1');
    let topic!: TopicRefState<ReadonlyMap<string, unknown>>;
    const dispose = $effect.root(() => {
      topic = useTopic(VesselTanksTopic, () => id);
    });
    flushSync();
    s.push(tanks(s.subId(TopicKind.VESSEL_TANKS, 'v-1'), { a: { ut: 0, value: 1, rate: 0 } }));
    expect(topic.status).toBe('live');
    expect([...topic.data!.keys()]).toEqual(['a']);

    id = 'v-2';
    flushSync();
    expect(topic.status).toBe('pending');
    expect(topic.data).toBeUndefined();
    expect(s.of('unsubscribe').map((u) => u.sub)).toEqual([s.subId(TopicKind.VESSEL_TANKS, 'v-1')]);
    expect(tankSubs(s).map((x) => x.topic?.id)).toEqual(['v-1', 'v-2']);

    // No id: no subscription at all.
    id = undefined;
    flushSync();
    expect(s.of('unsubscribe')).toHaveLength(2);
    expect(topic.status).toBe('pending');
    dispose();
    expect(s.of('unsubscribe')).toHaveLength(2);
  });

  it('is reactive: an effect reading the data re-runs when a frame arrives', () => {
    const { s } = connected();
    const seen: number[] = [];
    const dispose = $effect.root(() => {
      const topic = useTopic(VesselTanksTopic, 'v-1');
      $effect(() => {
        seen.push(topic.data?.size ?? -1);
      });
    });
    flushSync();
    const id = s.subId(TopicKind.VESSEL_TANKS, 'v-1');
    s.push(tanks(id, { a: { ut: 0, value: 1, rate: 0 } }));
    flushSync();
    s.push(tanks(id, { b: { ut: 0, value: 1, rate: 0 } }, { delta: true }));
    flushSync();
    expect(seen).toEqual([-1, 1, 2]);
    dispose();
  });
});

describe('useSimClock', () => {
  it('re-runs a reader as UT advances, and stops while paused', () => {
    const { r, s } = connected();
    const clockId = s.subId(TopicKind.CLOCK);
    s.push(clock(clockId, { ut: 100, rate: 1, serverTime: 0 }));

    const sim = useSimClock();
    const seen: number[] = [];
    const dispose = $effect.root(() => {
      $effect(() => {
        seen.push(sim.utAt(10));
      });
    });
    flushSync();
    expect(seen).toEqual([100]);

    for (let i = 1; i <= 3; i++) {
      r.now = i * 0.1;
      vi.advanceTimersByTime(100);
      flushSync();
    }
    expect(seen).toHaveLength(4);
    expect(seen[3]).toBeCloseTo(100.3, 9);

    // Paused: time passes, timers fire, nothing re-runs.
    s.push(clock(clockId, { ut: 100.3, rate: 1, paused: true, serverTime: 0.3 }));
    flushSync();
    const paused = seen.length;
    for (let i = 0; i < 20; i++) {
      r.now += 0.1;
      vi.advanceTimersByTime(100);
      flushSync();
    }
    expect(seen).toHaveLength(paused);

    // A rewind is seen immediately, without waiting for a tick.
    s.push(clock(clockId, { ut: 5, rate: 1, paused: true, serverTime: r.now, epoch: 2 }));
    flushSync();
    expect(seen[seen.length - 1]).toBe(5);
    expect(sim.epoch).toBe(2);
    dispose();
  });
});
