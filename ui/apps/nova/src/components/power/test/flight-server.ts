// A real nova-server with a vessel of Nova's stock parts on the launch pad,
// for tests that mount the power section against it.
//
// `nova-server` is started the way the mod starts it (random ports, a
// token, announced on stdout), on the shipped definitions (`data/`) with
// no KSP, and with a GameData directory holding just the craft's PART
// configs (tools/scripted-client/fixtures/power), which is where stock's
// titles come from: titles on VESSEL_STRUCTURE and in refusals are stock's
// ("OX-4L 1x6 Photovoltaic Panels cannot be retracted once extended"). `nova-scripted-client --flight <craft>` stands in for KSP: it
// builds the craft in the editor, reports the panels' geometry, launches
// it, and then holds it, moving time on only when told (lines on its
// standard input; tools/scripted-client/src/flight_session.rs):
//
//   run <seconds>                      advance UT exactly that much
//   until <condition> [<max seconds>]  sun | shade | bus-below <f> |
//                                      bus-above <f> | cell-on | cell-off |
//                                      cell-dry
//   state | devices | quit
//
// Each is answered `ok ut=<ut> bus=<fraction> cell=<on|off|none>` or
// `error: ...`. Between two lines the simulation stands still, so what a
// test does through the UI happens at one UT.
//
// The craft `power`: an OKTO (avionics 5 W, a 360 kJ battery, a 1000 W test
// load), an SP-W 3x2 that retracts (4 s to unfold), an OX-4L 1x6 that does
// not (6 s), a fixed OX-STAT, a Z-100, a fuel cell with no tank (it runs on
// its 1.466 L store of reactants) and a PB-NUK. The pad starts in the night;
// sunrise is about UT 9880 (`until sun`).

import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface, type Interface } from 'node:readline';
import { TopicClient, type SocketLike } from '@nova/topic-client/core';
import type WebSocketType from 'ws';

export { serverAvailable } from '../../../staging/test/server';

// `ws` by require: these tests run with the `browser` condition, under
// which an import resolves to ws's stub for browsers.
const WebSocket: typeof WebSocketType = createRequire(join(process.cwd(), 'package.json'))('ws');

// Tests run from the app's directory (ui/apps/nova).
const repo = resolve(process.cwd(), '../../..');
const target = join(repo, 'target/debug');
const serverBin = process.env.NOVA_SERVER_BIN ?? join(target, 'nova-server');
const pilotBin = process.env.NOVA_SCRIPTED_CLIENT_BIN ?? join(target, 'nova-scripted-client');

export interface FlightSession {
  client: TopicClient;
  vesselId: number;
  /** The vessel's part ids by part name (probeCoreOcto.v2, solarPanels1,
   *  solarPanels4, solarPanels5, batteryPack, FuelCell, rtg, radPanelLg). */
  parts: Record<string, number>;
  /** Advance UT by `seconds`. Resolves with the answer line. */
  run(seconds: number): Promise<string>;
  /** Any line of the protocol (`until cell-on`, `state`). Resolves with
   *  the answer line (for `devices`, its lines and then the answer);
   *  rejects on `error: ...`. */
  send(line: string): Promise<string>;
  stop(): Promise<void>;
}

export async function startFlight(craft = 'power'): Promise<FlightSession> {
  const dataDir = mkdtempSync(join(tmpdir(), 'nova-ui-flight-e2e-'));
  // stdin is a pipe we keep open: the server exits when its parent goes.
  const server: ChildProcess = spawn(
    serverBin,
    [
      '--lockstep', '--dev-commands', '--data-dir', dataDir, '--linger-secs', '600',
      '--gamedata', join(repo, 'tools/scripted-client/fixtures/power/GameData'),
      '--definitions', join(repo, 'data'),
    ],
    { stdio: ['pipe', 'pipe', 'inherit'] },
  );
  const line = await new Promise<string>((res, rej) => {
    createInterface({ input: server.stdout! }).once('line', res);
    server.once('exit', (code) => rej(new Error(`nova-server exited with ${code} before announcing`)));
  });
  const announcement: { control: string; topics: string; token: string } = JSON.parse(line).nova_server;

  const pilot = spawn(pilotBin, ['--lockstep', '--control', announcement.control, '--token', announcement.token, '--flight', craft], {
    stdio: ['pipe', 'pipe', 'inherit'],
  });
  const lines: Interface = createInterface({ input: pilot.stdout! });
  const first = await new Promise<string>((res, rej) => {
    lines.once('line', res);
    pilot.once('exit', (code) => rej(new Error(`nova-scripted-client exited with ${code} before launching`)));
  });
  // flight craft=power vessel=1 parts=probeCoreOcto.v2:8,solarPanels1:9,...
  const m = /^flight craft=(\S+) vessel=(\d+) parts=(\S+)$/.exec(first);
  if (!m || m[1] !== craft) throw new Error(`the scripted flight said ${JSON.stringify(first)}`);
  const parts: Record<string, number> = {};
  for (const entry of m[3].split(',')) {
    const at = entry.lastIndexOf(':');
    parts[entry.slice(0, at)] = Number(entry.slice(at + 1));
  }

  const client = new TopicClient({
    clientName: 'flight e2e test',
    createSocket: (url) => new WebSocket(url) as unknown as SocketLike,
  });
  client.connect(announcement.topics, announcement.token);

  // One line at a time: each answer is to the line before it.
  let queue: Promise<unknown> = Promise.resolve();
  const send = (text: string): Promise<string> => {
    const answer = queue.then(
      () =>
        new Promise<string>((res, rej) => {
          // `devices` writes lines of its own before the answer.
          const said: string[] = [];
          const on = (l: string): void => {
            said.push(l);
            if (!l.startsWith('ok') && !l.startsWith('error')) return;
            lines.off('line', on);
            if (l.startsWith('ok')) res(said.join('\n'));
            else rej(new Error(`the scripted flight refused ${JSON.stringify(text)}: ${l}`));
          };
          lines.on('line', on);
          pilot.stdin!.write(text + '\n');
        }),
    );
    queue = answer.catch(() => {});
    return answer;
  };

  return {
    client,
    vesselId: Number(m[2]),
    parts,
    run: (seconds) => send(`run ${seconds}`),
    send,
    async stop() {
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
