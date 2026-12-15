// A real nova-server with a craft open in its editor, for tests that
// mount the UI against it.
//
// `nova-server` is started the way the mod starts it (random ports, a
// token, announced on stdout). `nova-scripted-client --editor <craft>`
// stands in for KSP's editor: it enters the editor, builds the craft part
// by part, and then takes a few of the editor's moves as lines (`detach`,
// `attach`, `add <part> <parent key>`).

import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface, type Interface } from 'node:readline';
import { CatalogTopic, CraftFilesTopic, EditorCraftTopic, TopicClient, type SocketLike } from '@nova/topic-client/core';
import type { Catalog, CraftFiles, EditorCraft } from '@nova/topic-client/proto';
import type WebSocketType from 'ws';
import { mountStack, until, type Stack } from './driver';

// `ws` by require: these tests run with the `browser` condition (for
// Svelte's client runtime), under which an import resolves to ws's stub
// for browsers.
const WebSocket: typeof WebSocketType = createRequire(join(process.cwd(), 'package.json'))('ws');

// Tests run from the app's directory (ui/apps/nova). Under a DOM
// environment import.meta.url is not a file URL.
const target = resolve(process.cwd(), '../../../target/debug');
const serverBin = process.env.NOVA_SERVER_BIN ?? join(target, 'nova-server');
const pilotBin = process.env.NOVA_SCRIPTED_CLIENT_BIN ?? join(target, 'nova-scripted-client');

/** Whether the binaries are there. NOVA_REQUIRE_SERVER=1 makes their
 *  absence a failure rather than a skip. */
export const serverAvailable = existsSync(serverBin) && existsSync(pilotBin);
if (!serverAvailable && process.env.NOVA_REQUIRE_SERVER) {
  throw new Error(`nova-server binaries not found (${serverBin}, ${pilotBin}); run \`just server-build\``);
}

export interface EditorSession {
  client: TopicClient;
  /** The staging stack and the loadout editor, mounted on `client`. */
  stack: Stack;
  /** The server's document, from a subscription of the test's own. */
  doc(): EditorCraft;
  /** The server's catalogue, likewise. */
  catalog(): Catalog;
  /** The server's list of craft files, likewise. */
  files(): CraftFiles | undefined;
  /** Hold what the UI sends until the returned function is called: a
   *  command the UI sends meanwhile reaches the server after whatever
   *  else happens in between (an editor move), as over a slow link. */
  hold(): () => void;
  /** One of the editor's moves, made by the stand-in for KSP. Resolves
   *  with its answer ("ok key=9 revision=12"). */
  editor(move: string): Promise<string>;
  stop(): Promise<void>;
}

export async function startEditor(craft: string): Promise<EditorSession> {
  const dataDir = mkdtempSync(join(tmpdir(), 'nova-ui-editor-e2e-'));
  // stdin is a pipe we keep open: the server exits when its parent goes.
  const server: ChildProcess = spawn(serverBin, ['--data-dir', dataDir, '--linger-secs', '600'], { stdio: ['pipe', 'pipe', 'inherit'] });
  const line = await new Promise<string>((res, rej) => {
    createInterface({ input: server.stdout! }).once('line', res);
    server.once('exit', (code) => rej(new Error(`nova-server exited with ${code} before announcing`)));
  });
  const announcement: { control: string; topics: string; token: string } = JSON.parse(line).nova_server;

  const pilot = spawn(pilotBin, ['--control', announcement.control, '--token', announcement.token, '--editor', craft], { stdio: ['pipe', 'pipe', 'inherit'] });
  const lines: Interface = createInterface({ input: pilot.stdout! });
  const built = await new Promise<string>((res, rej) => {
    lines.once('line', res);
    pilot.once('exit', (code) => rej(new Error(`nova-scripted-client exited with ${code} before building the craft`)));
  });
  if (!built.startsWith(`editor craft=${craft} `)) throw new Error(`the scripted editor said ${JSON.stringify(built)}`);

  let held: unknown[] | null = null;
  let socket: WebSocketType | undefined;
  const client = new TopicClient({
    clientName: 'editor e2e test',
    createSocket: (url) => {
      const ws = new WebSocket(url);
      socket = ws;
      const send = ws.send.bind(ws);
      ws.send = ((bytes: unknown) => (held ? held.push(bytes) : send(bytes as Parameters<typeof send>[0]))) as typeof ws.send;
      return ws as unknown as SocketLike;
    },
  });
  client.connect(announcement.topics, announcement.token);
  let doc: EditorCraft | undefined;
  client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
  let catalog: Catalog | undefined;
  client.subscribe(CatalogTopic, undefined, (c) => { catalog = c.data; });
  let files: CraftFiles | undefined;
  client.subscribe(CraftFilesTopic, undefined, (f) => { files = f.data; });
  const stack = mountStack(client);
  await until('the craft and the catalogue to arrive', () => !!doc && !!catalog && stack.all().length > 0 && !/Waiting for nova-server/.test(stack.all() + stack.tanks.all()));

  return {
    client,
    stack,
    doc: () => doc!,
    catalog: () => catalog!,
    files: () => files,
    hold() {
      held = [];
      return () => {
        const queued = held ?? [];
        held = null;
        for (const bytes of queued) socket?.send(bytes as Parameters<WebSocketType['send']>[0]);
      };
    },
    async editor(move) {
      const answer = new Promise<string>((res) => lines.once('line', res));
      pilot.stdin!.write(move + '\n');
      const said = await answer;
      if (!said.startsWith('ok')) throw new Error(`the scripted editor refused ${JSON.stringify(move)}: ${said}`);
      return said;
    },
    async stop() {
      stack.destroy();
      client.destroy();
      pilot.stdin?.end('quit\n');
      const exited = new Promise((r) => server.once('exit', r));
      server.stdin!.end();
      await Promise.race([exited, new Promise((r) => setTimeout(r, 3000))]);
      pilot.kill();
      rmSync(dataDir, { recursive: true, force: true });
    },
  };
}
