// @vitest-environment happy-dom
// The staging stack against the real nova-server, over a real WebSocket.
//
// A `nova-server` process is started the way the mod starts it (random
// ports, a token, announced on stdout). `nova-scripted-client --editor`
// stands in for KSP's editor: it enters the editor and builds a craft
// there part by part, then takes `detach` and `attach` as lines. This
// test is the player: it mounts the staging stack on the topic client and
// only ever presses keys and buttons and reads what the stack shows. A
// second, bare subscription to the same topic is the check that what is
// shown is the server's document and nothing else.
//
// Needs the two binaries. `just ui-test-server` builds them and runs this
// file; under plain `just ui-test` it is skipped unless they are already
// in target/debug. NOVA_REQUIRE_SERVER=1 makes their absence a failure.

import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface, type Interface } from 'node:readline';
import { EditorCraftTopic, TopicClient, type SocketLike } from '@nova/topic-client/core';
import type { EditorCraft } from '@nova/topic-client/proto';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import type WebSocketType from 'ws';
import { mountStack, until, type Stack } from './test/driver';

// Tests run from the app's directory (ui/apps/nova). Under a DOM
// environment import.meta.url is not a file URL.
// `ws` by require: this file runs with the `browser` condition (for
// Svelte's client runtime), under which an import resolves to ws's stub
// for browsers.
const WebSocket: typeof WebSocketType = createRequire(join(process.cwd(), 'package.json'))('ws');

const target = resolve(process.cwd(), '../../../target/debug');
const serverBin = process.env.NOVA_SERVER_BIN ?? join(target, 'nova-server');
const pilotBin = process.env.NOVA_SCRIPTED_CLIENT_BIN ?? join(target, 'nova-scripted-client');
const available = existsSync(serverBin) && existsSync(pilotBin);
if (!available && process.env.NOVA_REQUIRE_SERVER) {
  throw new Error(`nova-server binaries not found (${serverBin}, ${pilotBin}); run \`just server-build\``);
}

describe.skipIf(!available)('the staging stack against the real nova-server', () => {
  let dataDir: string;
  let server: ChildProcess;
  let pilot: ChildProcess;
  let pilotLines: Interface;
  let client: TopicClient;
  let stack: Stack;
  /** The server's document, from a subscription of the test's own. */
  let doc: EditorCraft | undefined;

  /** One of the editor's moves, made by the stand-in for KSP. */
  async function editor(move: 'detach' | 'attach'): Promise<void> {
    const answer = new Promise<string>((resolve) => pilotLines.once('line', resolve));
    pilot.stdin!.write(move + '\n');
    expect(await answer).toMatch(/^ok revision=\d+$/);
  }

  /** What the server's document says the firing order is: per stage, how
   *  many parts of each title. */
  function truth(): Record<string, number>[] {
    const title = new Map(doc!.parts.map((p) => [p.id, p.title]));
    return doc!.stages.map((s) => {
      const counts: Record<string, number> = {};
      for (const id of s.parts) counts[title.get(id)!] = (counts[title.get(id)!] ?? 0) + 1;
      return counts;
    });
  }
  /** The stack shows the server's order: same stages, same parts in each. */
  function showsTheDocument(): void {
    const shown = stack.firing().map((rows) => {
      const counts: Record<string, number> = {};
      for (const row of rows) {
        if (row.startsWith('Empty')) continue;
        // "Title", "Title ×4", "Title ×3 of 4", "Title 1 of 4"
        const m = /^(.*?)(?: ×(\d+)(?: of \d+)?| 1 of \d+)?$/.exec(row)!;
        counts[m[1]] = (counts[m[1]] ?? 0) + Number(m[2] ?? 1);
      }
      return counts;
    });
    expect(shown).toEqual(truth());
  }

  beforeAll(async () => {
    dataDir = mkdtempSync(join(tmpdir(), 'nova-ui-staging-e2e-'));
    // stdin is a pipe we keep open: the server exits when its parent goes.
    server = spawn(serverBin, ['--data-dir', dataDir, '--linger-secs', '600'], { stdio: ['pipe', 'pipe', 'inherit'] });
    const line = await new Promise<string>((resolve, reject) => {
      createInterface({ input: server.stdout! }).once('line', resolve);
      server.once('exit', (code) => reject(new Error(`nova-server exited with ${code} before announcing`)));
    });
    const announcement: { control: string; topics: string; token: string } = JSON.parse(line).nova_server;

    // KSP's editor: a core stage under an upper stage, with four boosters
    // on radial decouplers around the core, placed in symmetry.
    pilot = spawn(pilotBin, ['--control', announcement.control, '--token', announcement.token, '--editor', 'boosters'], {
      stdio: ['pipe', 'pipe', 'inherit'],
    });
    pilotLines = createInterface({ input: pilot.stdout! });
    const built = await new Promise<string>((resolve, reject) => {
      pilotLines.once('line', resolve);
      pilot.once('exit', (code) => reject(new Error(`nova-scripted-client exited with ${code} before building the craft`)));
    });
    expect(built).toMatch(/^editor craft=boosters parts=20 /);

    client = new TopicClient({
      clientName: 'staging server-e2e.test',
      createSocket: (url) => new WebSocket(url) as unknown as SocketLike,
    });
    client.connect(announcement.topics, announcement.token);
    client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
    stack = mountStack(client);
    await until('the craft to be drawn', () => stack.rows().length > 0);
  }, 30_000);

  afterAll(async () => {
    stack?.destroy();
    client?.destroy();
    pilot?.stdin?.end('quit\n');
    if (server) {
      const exited = new Promise((r) => server.once('exit', r));
      server.stdin!.end();
      await Promise.race([exited, new Promise((r) => setTimeout(r, 3000))]);
    }
    pilot?.kill();
    if (dataDir) rmSync(dataDir, { recursive: true, force: true });
  });

  it('draws the craft as the server staged it by default', () => {
    expect(stack.rows()).toEqual([
      '5: LV-H Vacuum Engine',
      '4: TD-25 Decoupler',
      '3: LV-T45 Engine',
      '2: TD-25 Decoupler ×4',
      '1: LV-T45 Engine ×4',
    ]);
    expect(stack.text('[data-test=headline]')).toBe('5 stages');
    expect(stack.text('[data-test=launch]')).toBe('launchable');
    showsTheDocument();
  });

  it('lights the boosters with the core: a symmetry group carried into another stage', async () => {
    const revision = doc!.revision;
    stack.focus('LV-T45 Engine ×4');
    // Alone in its stage, so the places beside it change nothing and are
    // skipped: stage 2, between 2 and 3, stage 3.
    stack.press('Enter', 'ArrowUp', 'ArrowUp', 'ArrowUp');
    expect(stack.all()).toContain('Into stage 3.');
    stack.press('Enter');
    await stack.settled('the move', () => doc!.revision !== revision);
    // The stage it emptied is gone, in the same step.
    expect(stack.rows()).toEqual([
      '4: LV-H Vacuum Engine',
      '3: TD-25 Decoupler',
      '2: LV-T45 Engine | LV-T45 Engine ×4',
      '1: TD-25 Decoupler ×4',
    ]);
    showsTheDocument();
    // The keyboard is still on what was moved.
    expect(document.activeElement?.closest('.stk__part')?.textContent).toContain('×4');
  });

  it('drops the boosters after they burn: a stage carried to another place', async () => {
    stack.focus('stage 1');
    stack.press('Enter', 'ArrowUp');
    expect(stack.all()).toContain('Here: fires between stage 2 and stage 3.');
    stack.press('Enter');
    await stack.settled('the move', () => stack.rows()[2].startsWith('2: TD-25 Decoupler ×4'));
    expect(stack.rows()).toEqual([
      '4: LV-H Vacuum Engine',
      '3: TD-25 Decoupler',
      '2: TD-25 Decoupler ×4',
      '1: LV-T45 Engine | LV-T45 Engine ×4',
    ]);
    showsTheDocument();
  });

  it('adds a stage, fills it with a new-stage drop elsewhere, and removes an empty one', async () => {
    stack.click('Add stage');
    await stack.settled('the new stage', () => stack.rows().length === 5);
    expect(stack.rows()[0]).toBe('5: Empty');
    expect(doc!.stages).toHaveLength(5);

    // The stack decoupler to a new stage between the engines and the
    // radial decouplers.
    stack.focus('TD-25 Decoupler');
    stack.press(' ', 'ArrowDown', 'ArrowDown');
    expect(stack.all()).toContain('A new stage: fires between stage 1 and stage 2.');
    stack.press('Enter');
    await stack.settled('the move', () => stack.rows()[3] === '2: TD-25 Decoupler');
    // Still five: its old stage went as the new one came.
    expect(stack.rows()).toEqual([
      '5: Empty',
      '4: LV-H Vacuum Engine',
      '3: TD-25 Decoupler ×4',
      '2: TD-25 Decoupler',
      '1: LV-T45 Engine | LV-T45 Engine ×4',
    ]);
    showsTheDocument();

    stack.focus('stage 5');
    stack.press('Delete');
    await stack.settled('the removal', () => stack.rows().length === 4);
    expect(doc!.stages).toHaveLength(4);
    showsTheDocument();
  });

  it('takes one booster engine out of staging by itself, and says so', async () => {
    stack.focus('LV-T45 Engine ×4');
    stack.press('g');
    stack.press('Delete');
    await stack.settled('the move', () => stack.unstaged().length === 1);
    expect(stack.unstaged()).toEqual(['LV-T45 Engine 1 of 4']);
    expect(document.activeElement?.closest('.stk__un')).not.toBeNull();
    expect(stack.rows()[3]).toBe('1: LV-T45 Engine | LV-T45 Engine ×3 of 4');
    expect(stack.text('[data-test=headline]')).toBe('4 stages, 1 not staged');
    const out = doc!.parts.filter((p) => p.stageable && p.stage === 0);
    expect(out).toHaveLength(1);
    expect(out[0].symmetry).toHaveLength(3);

    // And back: carried from "not staged" into stage 1.
    stack.press('Enter', 'ArrowUp', 'ArrowUp');
    expect(stack.all()).toContain('Into stage 1.');
    stack.press('Enter');
    await stack.settled('the move', () => stack.unstaged().length === 0);
    expect(stack.rows()[3]).toBe('1: LV-T45 Engine | LV-T45 Engine ×4');
    showsTheDocument();
  });

  it('shows what the editor does to the craft: a detached stage, a refusal over it, and its return', async () => {
    const before = stack.rows();
    await editor('detach');
    await until('the detached parts to be reported', () => stack.all().includes('detached'));
    // The first stage and everything on it: decoupler, tank, engine, and
    // four boosters of three parts each.
    expect(stack.all()).toContain('15 parts detached.');
    expect(doc!.looseParts).toBe(15);
    expect(stack.rows()).toEqual([
      '4: LV-H Vacuum Engine',
      '3: Empty, or its parts are detached',
      '2: Empty, or its parts are detached',
      '1: Empty, or its parts are detached',
    ]);
    expect(stack.text('[data-test=headline]')).toBe('1 stage');

    // The stages look empty and are not: the server refuses, and says why.
    stack.focus('stage 2');
    stack.press('Delete');
    await stack.settled('the refusal', () => stack.all().includes('Not done.'));
    expect(stack.all()).toMatch(/Not done\. Stage \d+ holds 1 part\(s\); move them first\./);
    expect(stack.rows()).toHaveLength(4);
    expect(doc!.stages).toHaveLength(4);

    await editor('attach');
    await until('the parts to return', () => !stack.all().includes('detached'));
    // Every part is back in the stage it had.
    expect(stack.rows()).toEqual(before);
    showsTheDocument();
    // The refusal stays until dismissed or until the next command.
    stack.click('Dismiss');
    expect(stack.all()).not.toContain('Not done.');
  });
});
