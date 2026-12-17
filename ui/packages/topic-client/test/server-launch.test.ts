// The Launch dialog's channel against the real nova-server: LAUNCH_SETUP,
// SetLaunchDraft and SetPartShape over a real WebSocket, with the craft
// files made the way a player makes them (launch-setup.test.ts states the
// same against the mock).
//
// The server runs on its built-in fixture parts with the Payload and the
// Payload Adapter beside them (their definitions from data/Parts/Nova, and
// their PART configs from parts/ for the titles), and none of Nova's other
// parts, whose groups the fixture does not declare.
// `nova-scripted-client --editor probe` stands in for KSP's editor and
// attaches the Payload Adapter and the Payload. The fixture parts have no
// attach nodes (only KSP reports them), so a payload cannot be mounted
// here and the composed mission is not launchable: what the server says
// of each slot, and why, is what is checked.
//
// Needs the two binaries (`just ui-test-server` builds them); skipped under
// plain `just ui-test` unless they are already in target/debug.

import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface, type Interface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import WebSocket from 'ws';
import { CommandStatus, type CraftFiles, type EditorCraft, type LaunchSetup } from '../src/gen/nova_topics_pb';
import {
  CommandError,
  CraftFilesTopic,
  EditorCraftTopic,
  LaunchSetupTopic,
  TopicClient,
  type CommandOp,
  type SocketLike,
} from '../src/core';

const repo = fileURLToPath(new URL('../../../../', import.meta.url));
const target = join(repo, 'target/debug');
const serverBin = process.env.NOVA_SERVER_BIN ?? join(target, 'nova-server');
const pilotBin = process.env.NOVA_SCRIPTED_CLIENT_BIN ?? join(target, 'nova-scripted-client');
const available = existsSync(serverBin) && existsSync(pilotBin);
if (!available && process.env.NOVA_REQUIRE_SERVER) {
  throw new Error(`nova-server binaries not found (${serverBin}, ${pilotBin}); run \`just server-build\``);
}

async function until(what: string, cond: () => boolean, timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (!cond()) {
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 5));
  }
}

async function status(client: TopicClient, op: CommandOp): Promise<CommandError['status'] | 'ok'> {
  try {
    await client.command(op);
    return 'ok';
  } catch (e) {
    return (e as CommandError).status;
  }
}

const draft = (launcher: string, payloads: string[], name = ''): CommandOp =>
  ({ case: 'setLaunchDraft', value: { draft: { launcher, payloads, name } } });

describe.skipIf(!available)('the Launch dialog\'s channel against the real nova-server', () => {
  let dir: string;
  let server: ChildProcess;
  let pilot: ChildProcess;
  let lines: Interface;
  let client: TopicClient;
  let doc: EditorCraft | undefined;
  let files: CraftFiles | undefined;
  let setup: LaunchSetup | undefined;

  /** One of the editor's moves, made by the stand-in for KSP. */
  async function editor(move: string): Promise<void> {
    const answer = new Promise<string>((res) => lines.once('line', res));
    pilot.stdin!.write(move + '\n');
    const said = await answer;
    if (!said.startsWith('ok')) throw new Error(`the scripted editor refused ${JSON.stringify(move)}: ${said}`);
  }

  /** Save the open document as a craft file under this name. */
  async function saveAs(name: string): Promise<void> {
    await client.command({ case: 'renameCraft', value: { name } });
    await client.command({ case: 'saveCraft', value: { name: '' } });
    await until(`the file ${name}`, () => !!files?.crafts.some((c) => c.name === name));
  }

  beforeAll(async () => {
    dir = mkdtempSync(join(tmpdir(), 'nova-ui-launch-e2e-'));
    // KSP's GameData as far as titles go: the fixture's PART configs and
    // the two payload parts'; and the payload parts' definitions alone.
    const gamedata = join(dir, 'GameData');
    const payloadDefinitions = join(dir, 'definitions');
    mkdirSync(join(gamedata, 'Nova'), { recursive: true });
    mkdirSync(payloadDefinitions);
    symlinkSync(join(repo, 'server/nova-server/fixtures/GameData/NovaFixture'), join(gamedata, 'NovaFixture'));
    for (const part of ['NovaPayload', 'NovaPayloadAdapter']) {
      symlinkSync(join(repo, 'parts', part), join(gamedata, 'Nova', part));
      symlinkSync(join(repo, 'data/Parts/Nova', `${part}.toml`), join(payloadDefinitions, `${part}.toml`));
    }
    server = spawn(serverBin, [
      '--data-dir', join(dir, 'data'), '--linger-secs', '600', '--gamedata', gamedata,
      '--definitions', join(repo, 'server/nova-server/fixtures/GameData/Nova/Data'),
      '--definitions', payloadDefinitions,
    ], { stdio: ['pipe', 'pipe', 'inherit'] });
    const line = await new Promise<string>((res, rej) => {
      createInterface({ input: server.stdout! }).once('line', res);
      server.once('exit', (code) => rej(new Error(`nova-server exited with ${code} before announcing`)));
    });
    const announcement: { control: string; topics: string; token: string } = JSON.parse(line).nova_server;

    pilot = spawn(pilotBin, ['--control', announcement.control, '--token', announcement.token, '--editor', 'probe'], { stdio: ['pipe', 'pipe', 'inherit'] });
    lines = createInterface({ input: pilot.stdout! });
    const built = await new Promise<string>((res, rej) => {
      lines.once('line', res);
      pilot.once('exit', (code) => rej(new Error(`nova-scripted-client exited with ${code} before building the craft`)));
    });
    if (!built.startsWith('editor craft=probe ')) throw new Error(`the scripted editor said ${JSON.stringify(built)}`);

    client = new TopicClient({
      clientName: 'launch e2e test',
      createSocket: (url) => new WebSocket(url) as unknown as SocketLike,
    });
    client.connect(announcement.topics, announcement.token);
    client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
    client.subscribe(CraftFilesTopic, undefined, (s) => { files = s.data; });
    client.subscribe(LaunchSetupTopic, undefined, (s) => { setup = s.data; });
    await until('the craft', () => !!doc && doc.parts.length === 1 && !!files);

    // A payload craft: the probe core on its adapter.
    await editor('add NovaPayloadAdapter 1');
    await until('the adapter', () => !!doc?.parts.some((p) => p.name === 'NovaPayloadAdapter'));
    await saveAs('Mun Lander II');
    // A launcher: the adapter taken off, a Payload put on.
    await editor('delete 2');
    await editor('add NovaPayload 1');
    await until('the Payload', () => !!doc?.parts.some((p) => p.name === 'NovaPayload') && !doc.parts.some((p) => p.name === 'NovaPayloadAdapter'));
    await saveAs('Kerbal X');
  }, 30_000);

  afterAll(async () => {
    client?.destroy();
    pilot?.stdin?.end('quit\n');
    if (server) {
      const exited = new Promise((r) => server.once('exit', r));
      server.stdin!.end();
      await Promise.race([exited, new Promise((r) => setTimeout(r, 3000))]);
    }
    pilot?.kill();
    if (dir) rmSync(dir, { recursive: true, force: true });
  });

  it('lists a launcher by its slots and a payload craft by its adapter', () => {
    const file = (name: string) => files!.crafts.find((c) => c.name === name);
    expect(file('Kerbal X')).toMatchObject({ payloadSlots: 1, adapters: 0, adapterDiameter: 0 });
    expect(file('Mun Lander II')).toMatchObject({ payloadSlots: 0, adapters: 1, adapterDiameter: 1.25 });
  });

  it('launch setup follows the draft', async () => {
    expect(setup, 'absent until a draft is set').toBeUndefined();
    await client.command(draft('Kerbal X', ['']));
    expect(setup!.launchable).toBe(false);
    expect(setup!.problem).toBe('Payload 1 has no craft');
    expect(setup!.launcherTitle).toBe('Kerbal X');
    expect(setup!.defaultName).toBe('Kerbal X');
    // The Payload's designed defaults.
    expect(setup!.slots).toHaveLength(1);
    expect(setup!.slots[0]).toMatchObject({ slot: 0, diameter: 2.5, length: 4, ratingKg: 2000, craft: '' });
    expect(setup!.stages).toEqual([]);

    await client.command(draft('Kerbal X', ['Mun Lander II']));
    expect(setup!.defaultName).toBe('Mun Lander II on Kerbal X');
    expect(setup!.slots[0]).toMatchObject({ craft: 'Mun Lander II', adapterDiameter: 1.25 });
    expect(setup!.problem).not.toBe('Payload 1 has no craft');
    // With no attach nodes from KSP the payload cannot be mounted; the
    // reason names it by title.
    expect(setup!.launchable).toBe(setup!.problem === '');
    if (!setup!.launchable) expect(setup!.problem).toContain('Mun Lander II');

    await client.command(draft('Kerbal X', ['Nothing Here']));
    expect(setup).toMatchObject({ launchable: false, problem: 'No craft file named Nothing Here' });
    await client.command(draft('Kerbal X', ['Kerbal X']));
    expect(setup!.problem).toBe('Kerbal X has payload slots of its own');
    expect(await status(client, draft('Kerbal X', Array(1025).fill('')))).toBe(CommandStatus.INVALID_ARGUMENT);
  });

  it('sets the Payload\'s dimensions, refusing a value out of range whole', async () => {
    const payload = doc!.parts.find((p) => p.name === 'NovaPayload')!;
    const shape = (dims: Record<string, number>): CommandOp => ({ case: 'setPartShape', value: { part: payload.id, dims } });
    expect(await status(client, shape({ length_m: 5, diameter_m: 11 }))).toBe(CommandStatus.INVALID_ARGUMENT);
    expect(doc!.parts.find((p) => p.id === payload.id)!.shape).toEqual({});
    await client.command(shape({ mass_kg: 5000 }));
    expect(doc!.parts.find((p) => p.id === payload.id)).toMatchObject({ shape: { mass_kg: 5000 }, dryMass: 5000 });
  });
});
