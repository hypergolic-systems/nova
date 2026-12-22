// The TypeScript client against the real nova-server, over a real WebSocket.
//
// A `nova-server` process is started the way the mod will start it (random
// ports, a token, announced on stdout), and `nova-scripted-client` flies the
// demonstration flight against its control channel, standing in for KSP.
// This test is the UI: it only ever sees the topic channel.
//
// There is no ground truth to compare against here (the mock-backed test has
// the mock's world; this one has a separate process), so the assertions are
// invariants of what the client receives.
//
// Needs the two binaries. `just ui-test-server` builds them and runs this
// file; under plain `just ui-test` it is skipped unless they are already in
// target/debug. Set NOVA_REQUIRE_SERVER=1 to make their absence a failure.

import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { fromBinary } from '@bufbuild/protobuf';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import WebSocket from 'ws';
import { CommandStatus, ServerMessageSchema, type Ramp } from '../src/gen/nova_topics_pb';
import {
  CommandError,
  SessionTopic,
  TopicClient,
  VesselStructureTopic,
  VesselTanksTopic,
  VesselsTopic,
  sampleRamp,
  type SocketLike,
} from '../src/core';

const target = fileURLToPath(new URL('../../../../target/debug/', import.meta.url));
const serverBin = process.env.NOVA_SERVER_BIN ?? join(target, 'nova-server');
const pilotBin = process.env.NOVA_SCRIPTED_CLIENT_BIN ?? join(target, 'nova-scripted-client');
const available = existsSync(serverBin) && existsSync(pilotBin);
if (!available && process.env.NOVA_REQUIRE_SERVER) {
  throw new Error(`nova-server binaries not found (${serverBin}, ${pilotBin}); run \`just server-build\``);
}

interface Announcement {
  control: string;
  topics: string;
  token: string;
  log: string;
}

async function until(what: string, cond: () => boolean, timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (!cond()) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 5));
  }
}

describe.skipIf(!available)('client against the real nova-server', () => {
  let dataDir: string;
  let server: ChildProcess;
  let pilot: ChildProcess | undefined;
  let announcement: Announcement;
  let client: TopicClient;
  /** Per ServerMessage: how many tank-data events it carried. */
  const tankEventsPerMessage: number[] = [];

  beforeAll(async () => {
    dataDir = mkdtempSync(join(tmpdir(), 'nova-ui-e2e-'));
    // stdin is a pipe we keep open: the server exits when its parent goes.
    // --lockstep: the pilot moves the server's clock, at its own pace.
    server = spawn(serverBin, ['--lockstep', '--dev-commands', '--data-dir', dataDir, '--linger-secs', '600'], {
      stdio: ['pipe', 'pipe', 'inherit'],
    });
    const line = await new Promise<string>((resolve, reject) => {
      createInterface({ input: server.stdout! }).once('line', resolve);
      server.once('exit', (code) => reject(new Error(`nova-server exited with ${code} before announcing`)));
    });
    announcement = JSON.parse(line).nova_server;

    client = new TopicClient({
      clientName: 'server-e2e.test',
      createSocket: (url) => {
        const ws = new WebSocket(url);
        ws.on('message', (data: ArrayBuffer, isBinary: boolean) => {
          if (!isBinary) return;
          const msg = fromBinary(ServerMessageSchema, new Uint8Array(data));
          tankEventsPerMessage.push(
            msg.events.filter((e) => e.kind.case === 'data' && e.kind.value.payload.case === 'tanks').length,
          );
        });
        return ws as unknown as SocketLike;
      },
    });
  });

  afterAll(async () => {
    client?.destroy();
    pilot?.kill();
    if (server) {
      const exited = new Promise((r) => server.once('exit', r));
      server.stdin!.end(); // the parent "dies": the server must exit by itself
      await Promise.race([exited, new Promise((r) => setTimeout(r, 3000))]);
      expect(server.exitCode, 'nova-server exits cleanly when its parent closes stdin').toBe(0);
    }
    if (dataDir) rmSync(dataDir, { recursive: true, force: true });
  });

  it('refuses a wrong token and says so, without retrying', async () => {
    const stranger = new TopicClient({
      createSocket: (url) => new WebSocket(url) as unknown as SocketLike,
    });
    stranger.connect(announcement.topics, 'not-the-token');
    await until('rejection', () => stranger.connection.status === 'rejected');
    expect(stranger.connection.rejection?.message).toMatch(/token/);
    stranger.destroy();
  });

  it('follows a scripted flight from event-driven frames: burn-out, staging, revert', async () => {
    client.connect(announcement.topics, announcement.token);
    await until('welcome', () => client.connection.status === 'open');
    expect(client.connection.instance).toBeTruthy();

    let vesselId = 0;
    const session = client.subscribe(SessionTopic, undefined, (s) => {
      vesselId = s.data?.activeVessel ?? 0;
    });
    const vessels = client.subscribe(VesselsTopic, undefined, () => {});
    // No game yet: the session is live and says so; nothing is invented.
    await until('session', () => session.state.status === 'live');
    expect(session.state.data?.activeVessel).toBe(0);
    await until('clock', () => client.clock.epoch !== undefined);
    expect(client.clock.paused).toBe(true);

    // Two passes of the demonstration flight at 20x, with a revert between.
    pilot = spawn(
      pilotBin,
      ['--lockstep', '--control', announcement.control, '--token', announcement.token,
        '--speed', '20', '--passes', '2', '--upper-burn', '6', '--coast', '3'],
      { stdio: ['ignore', 'ignore', 'inherit'] },
    );
    const pilotDone = new Promise<number | null>((r) => pilot!.once('exit', r));

    await until('a vessel', () => vesselId !== 0);
    const v = vesselId;
    const structure = client.subscribe(VesselStructureTopic, v, () => {});

    // Every tank frame, checked as it arrives: a new frame for a tank must
    // start where the previous frame's ramp had got to. That is the whole
    // contract of event-driven telemetry: a client extrapolating the old
    // frame was right up to the instant the new one takes over.
    const last = new Map<string, { ramp: Ramp; epoch: number }>();
    const epochs = new Set<number>();
    let frames = 0;
    let continuityChecks = 0;
    let worstJump = 0;
    let burnOutUt: number | undefined;
    /** RP-1 (litres, rate) in the first tank frame of each timeline. */
    const firstRp1 = new Map<number, [number, number]>();
    const tanks = client.subscribe(VesselTanksTopic, v, (state) => {
      const epoch = client.clock.epoch!;
      epochs.add(epoch);
      if (!state.data) return;
      frames++;
      if (!firstRp1.has(epoch)) {
        const rp1 = [...state.data.values()].flatMap((e) => e.tanks).filter((s) => s.resource === 'RP-1');
        firstRp1.set(epoch, [
          rp1.reduce((sum, s) => sum + s.amount!.value, 0),
          rp1.reduce((sum, s) => sum + s.amount!.rate, 0),
        ]);
      }
      for (const [part, entry] of state.data) {
        for (const s of entry.tanks) {
          const key = `${part}/${s.index}`;
          const ramp = s.amount!;
          const prev = last.get(key);
          if (prev && prev.epoch === epoch && prev.ramp !== ramp) {
            worstJump = Math.max(worstJump, Math.abs(ramp.value - sampleRamp(prev.ramp, ramp.ut)));
            continuityChecks++;
          }
          last.set(key, { ramp, epoch });
          expect(ramp.min).toBe(0);
          expect(ramp.max).toBe(s.capacity);
          expect(ramp.value).toBeGreaterThanOrEqual(0);
          expect(ramp.value).toBeLessThanOrEqual(s.capacity);
          if (s.resource === 'RP-1' && ramp.value === 0 && ramp.rate === 0 && burnOutUt === undefined) {
            burnOutUt = ramp.ut;
          }
        }
      }
    });

    const total = (resource: string): number => {
      let sum = 0;
      for (const entry of tanks.state.data?.values() ?? []) {
        for (const s of entry.tanks) if (s.resource === resource) sum += sampleRamp(s.amount!, client.clock.ut());
      }
      return sum;
    };

    // On the pad, full. (The craft is the scripted flight's fixture, whose
    // size is its own: every part is counted against the first structure.)
    await until('tanks', () => tanks.state.status === 'live' && structure.state.status === 'live');
    expect(structure.state.data!.parts.length).toBeGreaterThan(1);
    expect(structure.state.data!.parts[0].parent).toBe(0);
    const epoch1 = client.clock.epoch!;
    const firstParts = structure.state.data!.parts.map((p) => p.id);
    expect(new Set(firstParts).size).toBe(firstParts.length);
    for (const id of firstParts) expect(Number.isInteger(id) && id > 0 && id < 2 ** 32).toBe(true);

    const rp1AtLaunch = total('RP-1');
    const hydrogenAtLaunch = total('Liquid Hydrogen');
    expect(rp1AtLaunch).toBeGreaterThan(50);

    // The burn: the level the UI shows moves, though almost nothing is sent.
    await until('the burn', () => total('RP-1') < rp1AtLaunch - 50 && total('RP-1') > 0);
    // The pilot steps the server's clock, so the clock says it stands
    // between steps: all motion comes from its frames, none from the wall.
    expect(client.clock.paused).toBe(true);
    expect(client.clock.rate).toBe(1);
    const messagesAtBurn = tankEventsPerMessage.length;
    const tankFramesAtBurn = tankEventsPerMessage.filter((n) => n > 0).length;
    const before = total('RP-1');
    await until('the level to move', () => total('RP-1') < before - 50);
    expect(tankEventsPerMessage.filter((n) => n > 0).length).toBe(tankFramesAtBurn);

    // Burn-out: exactly empty, at a UT that is not on the frame grid.
    await until('burn-out', () => burnOutUt !== undefined);
    expect(total('RP-1')).toBe(0);
    expect(Math.abs(burnOutUt! / 0.02 - Math.round(burnOutUt! / 0.02))).toBeGreaterThan(1e-6);

    // Staging: the booster leaves this vessel and becomes another, and
    // every part is in exactly one of the two.
    await until('staging', () => vessels.state.data!.size === 2);
    await until('structure', () => structure.state.data!.parts.length < firstParts.length);
    expect(structure.state.data!.revision).toBe(2n);
    expect([...tanks.state.data!.values()].flatMap((e) => e.tanks).some((s) => s.resource === 'RP-1')).toBe(false);
    const debrisId = [...vessels.state.data!.keys()].find((id) => id !== v)!;
    const debrisStructure = client.subscribe(VesselStructureTopic, debrisId, () => {});
    await until('debris structure', () => debrisStructure.state.status === 'live');
    const split = [...structure.state.data!.parts, ...debrisStructure.state.data!.parts].map((p) => p.id);
    expect(new Set(split).size).toBe(split.length);
    expect([...split].sort((a, b) => a - b)).toEqual([...firstParts].sort((a, b) => a - b));
    debrisStructure.unsubscribe();
    const debris = client.subscribe(VesselTanksTopic, debrisId, () => {});
    await until('debris tanks', () => debris.state.status === 'live');
    expect([...debris.state.data!.values()].flatMap((e) => e.tanks).map((s) => s.resource).sort())
      .toEqual(['Liquid Oxygen', 'RP-1']);

    // Upper stage burning.
    await until('upper stage', () => total('Liquid Hydrogen') < hydrogenAtLaunch - 10);

    // Revert to launch: a new timeline, in one step.
    await until('revert', () => client.clock.epoch !== epoch1);
    expect(tanks.state.status).toBe('live');     // re-answered in the same message
    expect(debris.state.status).toBe('absent');  // that vessel is not in the restored world
    expect(vessels.state.data!.size).toBe(1);
    expect(structure.state.data!.parts.map((p) => p.id)).toEqual(firstParts);
    // Back on the pad with the tanks as they were at launch, nothing
    // burning.
    expect(firstRp1.get(client.clock.epoch!)).toEqual(firstRp1.get(epoch1));
    expect(firstRp1.get(epoch1)![1]).toBe(0);

    // Second pass: the subscription to the debris vessel comes back by
    // itself when staging recreates it, with the same id.
    await until('second staging', () => debris.state.status === 'live');
    expect(await pilotDone).toBe(0);
    pilot = undefined;

    // The run covered what it claims to cover.
    expect(epochs.size).toBe(2);
    expect(continuityChecks).toBeGreaterThan(10);
    expect(worstJump).toBeLessThan(1e-6);
    // Event-driven: about 6000 physics frames produced a few dozen tank
    // frames (ignition, burn-out, staging, throttle changes), not thousands.
    expect(frames).toBeLessThan(60);
    expect(tankEventsPerMessage.length - messagesAtBurn).toBeGreaterThan(0);

    // KSP has gone: time stops, the world stays.
    expect(client.clock.paused).toBe(true);
    const frozen = total('Liquid Hydrogen');
    await new Promise((r) => setTimeout(r, 100));
    expect(total('Liquid Hydrogen')).toBe(frozen);

    session.unsubscribe();
    vessels.unsubscribe();
    structure.unsubscribe();
    tanks.unsubscribe();
    debris.unsubscribe();
  }, 60_000);

  it('commands: the effect is visible when the promise resolves; quicksave, quickload and revert reset the timeline', async () => {
    const session = client.subscribe(SessionTopic, undefined, () => {});
    await until('session', () => session.state.data !== undefined && session.state.data.activeVessel !== 0);
    const v = session.state.data!.activeVessel;
    const tanks = client.subscribe(VesselTanksTopic, v, () => {});
    await until('tanks', () => tanks.state.status === 'live');
    const cryo = [...tanks.state.data!.entries()].find(([, e]) => e.tanks.some((s) => s.resource === 'Liquid Hydrogen'))!;
    const part = cryo[0];
    const lh2 = () => tanks.state.data!.get(part)!.tanks.find((s) => s.resource === 'Liquid Hydrogen')!;
    // Launched with its cooler running: a hundredth of what plain
    // insulation would lose, for a few watts.
    expect(lh2().coolingStage).toBe(1);
    expect(lh2().coolingMaxStage).toBe(1);
    const cooled = lh2().boiloffRate;
    expect(cooled).toBeCloseTo(2000 * 5e-6 * 0.01, 12);
    expect(lh2().coolerPower).toBeGreaterThan(4);
    expect(lh2().coolerHeat).toBeGreaterThan(lh2().coolerPower);

    await client.command({ case: 'setTankCooling', value: { part, tank: lh2().index, stage: 0 } });
    // No waiting: the frame describing the effect preceded the result.
    // The cooler off: the insulation alone, ten times the loss, no power.
    expect(lh2().coolingStage).toBe(0);
    expect(lh2().boiloffRate).toBeCloseTo(cooled * 10, 12);
    expect(lh2().amount!.rate).toBeCloseTo(-cooled * 10, 12);
    expect(lh2().coolerPower).toBe(0);
    await client.command({ case: 'setTankCooling', value: { part, tank: lh2().index, stage: 1 } });
    expect(lh2().coolingStage).toBe(1);

    await expect(
      client.command({ case: 'setTankCooling', value: { part: 4_000_000_000, tank: 0, stage: 1 } }),
    ).rejects.toMatchObject({ status: CommandStatus.UNKNOWN_TARGET });
    await expect(
      client.command({ case: 'setTankCooling', value: { part, tank: lh2().index, stage: 9 } }),
    ).rejects.toBeInstanceOf(CommandError);
    await expect(client.command({ case: 'loadGame', value: { name: 'no such save' } }))
      .rejects.toMatchObject({ status: CommandStatus.UNAVAILABLE });

    // Quicksave with the cooler on; turn it off; quickload brings it back.
    await client.command({ case: 'quicksave', value: {} });
    const savedAt = client.clock.ut();
    const level = sampleRamp(lh2().amount!, savedAt);
    await client.command({ case: 'setTankCooling', value: { part, tank: lh2().index, stage: 0 } });
    expect(lh2().coolingStage).toBe(0);

    const epoch = client.clock.epoch!;
    const seen: string[] = [];
    const watcher = client.subscribe(VesselTanksTopic, v, (s) => seen.push(s.status));
    await client.command({ case: 'quickload', value: {} });
    expect(client.clock.epoch).toBe(epoch + 1);
    expect(tanks.state.status).toBe('live');
    // The view went from the old timeline to the new one in one
    // notification: it was never shown "pending" in between.
    expect(seen).toEqual(['live']);
    expect(lh2().coolingStage).toBe(1);
    expect(sampleRamp(lh2().amount!, savedAt)).toBeCloseTo(level, 6);
    watcher.unsubscribe();

    // Revert to launch: full tanks, the vessel as launched.
    await client.command({ case: 'revertToLaunch', value: {} });
    expect(client.clock.epoch).toBe(epoch + 2);
    const rp1 = [...tanks.state.data!.values()].flatMap((e) => e.tanks).find((s) => s.resource === 'RP-1')!;
    expect(sampleRamp(rp1.amount!, client.clock.ut())).toBe(1350);
    expect(lh2().coolingStage).toBe(1);

    session.unsubscribe();
    tanks.unsubscribe();
  }, 30_000);
});
