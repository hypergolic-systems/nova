// The client against the mock server, joined in memory with a shared manual
// clock. The mock world is the ground truth; the invariant under test is
// that the client reproduces it from event-driven frames alone.

import { describe, expect, it } from 'vitest';
import { CommandStatus } from '../src/gen/nova_topics_pb';
import {
  SessionTopic,
  TopicClient,
  VesselStagingTopic,
  VesselStructureTopic,
  VesselTanksTopic,
  VesselsTopic,
  sampleRamp,
  type SocketLike,
} from '../src/core';
import { MockHost } from '../mock/session';
import { SCRIPT_START_UT, type MockWorld } from '../mock/world';

function setup() {
  const t = { now: 0 };
  const host = new MockHost(() => t.now);
  let messages = 0;
  const client = new TopicClient({
    now: () => t.now,
    createSocket: () => {
      const socket: SocketLike = {
        binaryType: '',
        onopen: null, onmessage: null, onclose: null, onerror: null,
        send: (bytes) => session.receive(bytes),
        close: () => host.disconnect(session),
      };
      const session = host.connect(
        (bytes) => { messages++; socket.onmessage?.({ data: bytes }); },
        () => socket.onclose?.({}),
      );
      queueMicrotask(() => socket.onopen?.({}));
      return socket;
    },
  });
  client.connect('mem://mock');
  return { t, host, client, messages: () => messages };
}

function truth(world: MockWorld, vesselId: number): Map<string, number> {
  const out = new Map<string, number>();
  for (const p of world.vessels.get(vesselId)?.parts ?? []) {
    for (const s of p.slices) {
      const v = Math.max(0, Math.min(s.capacity, s.value + s.rate * (world.ut - s.ut)));
      out.set(`${p.id}/${s.tank}/${s.slice}`, v);
    }
  }
  return out;
}

describe('client against the mock server', () => {
  it('reproduces every tank level at every instant from event-driven frames, across burn-out, staging and a revert', async () => {
    const { t, host, client, messages } = setup();
    await Promise.resolve();

    let vesselId: number | undefined;
    const session = client.subscribe(SessionTopic, undefined, (s) => {
      vesselId = s.data?.activeVessel;
    });
    vesselId = session.state.data?.activeVessel;
    expect(vesselId).toBe(1);

    const tanks = client.subscribe(VesselTanksTopic, vesselId, () => {});
    const structure = client.subscribe(VesselStructureTopic, vesselId, () => {});
    const vessels = client.subscribe(VesselsTopic, undefined, () => {});

    const epochs = new Set<number>();
    let sawEmptyBooster = false;
    let sawStaged = false;
    let checks = 0;
    const baseline = messages();

    // 0.37 s steps: deliberately not aligned with any event in the script.
    for (let i = 0; i < 300; i++) {
      t.now += 0.37;
      host.tick();
      const world = host.world;

      // The client's clock is the server's clock.
      expect(client.clock.ut()).toBeCloseTo(world.ut, 9);
      epochs.add(client.clock.epoch!);

      // Every tank the server has, the client has, at the same level.
      const want = truth(world, 1);
      const got = new Map<string, number>();
      for (const [part, entry] of tanks.state.data!) {
        for (const s of entry.slices) {
          got.set(`${part}/${s.tank}/${s.slice}`, sampleRamp(s.amount!, client.clock.ut()));
        }
      }
      expect([...got.keys()].sort()).toEqual([...want.keys()].sort());
      for (const [key, v] of want) {
        expect(got.get(key)).toBeCloseTo(v, 6);
        checks++;
      }

      // Structure and the vessel index agree with the world too.
      expect(structure.state.data!.parts.map((p) => p.id)).toEqual(
        world.vessels.get(1)!.parts.map((p) => p.id),
      );
      expect([...vessels.state.data!.keys()].sort()).toEqual([...world.vessels.keys()].sort());

      if (want.get('6/0/0') === 0) sawEmptyBooster = true;
      if (!want.has('6/0/0')) sawStaged = true;
    }

    // The run covered what it claims to cover.
    expect(checks).toBeGreaterThan(1000);
    expect(sawEmptyBooster).toBe(true);
    expect(sawStaged).toBe(true);
    expect(epochs.size).toBeGreaterThan(1);

    // Event-driven: 300 ticks produced a handful of messages, not 300.
    expect(messages() - baseline).toBeLessThan(40);
  });

  it('sends nothing at all while nothing changes', async () => {
    const { t, host, client, messages } = setup();
    await Promise.resolve();
    client.subscribe(VesselTanksTopic, 1, () => {});
    host.control((w) => w.setPaused(true));
    const before = messages();
    for (let i = 0; i < 1000; i++) {
      t.now += 0.05;
      host.tick();
    }
    expect(messages()).toBe(before);
  });

  it('a cryocooler command changes the boil-off rate, and the effect is visible when the command resolves', async () => {
    const { t, host, client } = setup();
    await Promise.resolve();
    const tanks = client.subscribe(VesselTanksTopic, 1, () => {});
    const lh2 = () => tanks.state.data!.get(2)!.slices[0];

    // Coast phase: first-stage and upper-stage burns are over.
    t.now = 70;
    host.tick();
    expect(host.world.ut).toBe(SCRIPT_START_UT + 70);
    expect(lh2().coolingStage).toBe(0);
    expect(lh2().amount!.rate).toBeLessThan(0);
    expect(lh2().boiloffRate).toBeGreaterThan(0);

    await client.command({ case: 'setTankCooling', value: { part: 2, tank: 0, slice: 0, stage: 2 } });
    expect(lh2().coolingStage).toBe(2);
    expect(lh2().amount!.rate).toBe(0);
    expect(lh2().boiloffRate).toBe(0);

    // The level is continuous across the change.
    const level = sampleRamp(lh2().amount!, client.clock.ut());
    t.now += 10;
    host.tick();
    expect(sampleRamp(lh2().amount!, client.clock.ut())).toBe(level);
  });

  it('refuses a command for something that does not exist, or out of range', async () => {
    const { client } = setup();
    await Promise.resolve();
    await expect(
      client.command({ case: 'setTankCooling', value: { part: 999, tank: 0, slice: 0, stage: 1 } }),
    ).rejects.toMatchObject({ status: CommandStatus.UNKNOWN_TARGET });
    await expect(
      client.command({ case: 'setTankCooling', value: { part: 2, tank: 0, slice: 0, stage: 9 } }),
    ).rejects.toMatchObject({ status: CommandStatus.INVALID_ARGUMENT });
  });

  it('answers a subscription to a vessel that does not exist with absent, and with data once it does', async () => {
    const { t, host, client } = setup();
    await Promise.resolve();
    const debris = client.subscribe(VesselTanksTopic, 2, () => {});
    expect(debris.state.status).toBe('absent');
    t.now = 35; // staging at T+34 creates v-2
    host.tick();
    expect(host.world.vessels.has(2)).toBe(true);
    expect(debris.state.status).toBe('live');
    expect([...debris.state.data!.keys()]).toEqual([6]);
  });

  it("serves the vessel's stages still to fire, and the editor's staging commands change them in flight (STAGE-40, STAGE-41)", async () => {
    const { t, host, client } = setup();
    await Promise.resolve();
    t.now = 1; // the booster has been staged at T+0
    host.tick();
    const staging = client.subscribe(VesselStagingTopic, 1, () => {});
    const ids = () => staging.state.data!.stages.map((s) => s.id);
    expect(staging.state.status).toBe('live');
    expect(ids()).toEqual([2, 3]);
    expect(staging.state.data!.next).toBe(2);
    expect(staging.state.data!.stages[1].preview!.deltaV).toBeGreaterThan(0);

    await client.command({ case: 'moveStage', value: { stage: 3, to: 0, vessel: 1 } });
    expect(ids()).toEqual([3, 2]);
    expect(staging.state.data!.next).toBe(3);
    await client.command({ case: 'addStage', value: { at: 2, vessel: 1 } });
    const added = ids()[2];
    await client.command({ case: 'setPartStage', value: { parts: [5], to: { case: 'stage', value: added }, vessel: 1 } });
    expect(staging.state.data!.stages.map((s) => s.parts)).toEqual([[4], [5]]);
    await client.command({ case: 'addStage', value: { at: 0, vessel: 1 } });
    await client.command({ case: 'removeStage', value: { stage: ids()[0], vessel: 1 } });
    expect(ids()).toEqual([3, added]);

    await expect(client.command({ case: 'moveStage', value: { stage: 3, to: 0, vessel: 99 } }))
      .rejects.toMatchObject({ status: CommandStatus.UNKNOWN_TARGET });
    await expect(client.command({ case: 'removeStage', value: { stage: 3, vessel: 1 } }))
      .rejects.toMatchObject({ status: CommandStatus.REFUSED });
    expect(ids()).toEqual([3, added]);

    // The decoupler fires at T+34: the upper engine's stage is left; the
    // debris has none and cannot be commanded.
    t.now = 35;
    host.tick();
    expect(ids()).toEqual([3]);
    const debris = client.subscribe(VesselStagingTopic, 2, () => {});
    expect(debris.state.data!.stages).toEqual([]);
    await expect(client.command({ case: 'addStage', value: { at: 0, vessel: 2 } }))
      .rejects.toMatchObject({ status: CommandStatus.REFUSED });
  });
});
