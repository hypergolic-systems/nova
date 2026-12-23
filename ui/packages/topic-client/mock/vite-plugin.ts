// TEMPORARY (see world.ts). Runs the mock topic server inside `vite dev`, on
// the dev server's own port:
//
//   ws://<dev host>/nova-topics        the topic channel
//   GET /nova-mock/state               world state as JSON
//   GET /nova-mock/warp?rate=100       set the warp rate
//   GET /nova-mock/pause  | /resume
//   GET /nova-mock/revert              rewind the script (epoch change)
//   GET /nova-mock/drop                close every socket (exercise reconnect)
//   GET /nova-mock/craft?name=large    open a craft fixture in the editor
//                                      (./craft.ts; `none` closes it)
//   GET /nova-mock/delay?ms=3000       hold every command's answer this long
//   GET /nova-mock/catalog?serve=0     stop serving CATALOG (1: serve it)
//   GET /nova-mock/files?set=none      the saved crafts: none, or a shelf of fixtures
//   GET /nova-mock/power?name=low      launch the flight vessel again as a power
//                                      fixture (world.ts POWER_FIXTURES: default,
//                                      low, alert, fuelcell, heat, shortage, night);
//                                      any but `default` holds the flight script
//   GET /nova-mock/thermal?name=warming  launch it again with a coolant loop
//                                      (./thermal.ts THERMAL_FIXTURES: warming,
//                                      cooling, full, dry; `none` without one)
//
// The HTTP controls are a dev convenience and are not part of the protocol.
// Imported by relative path from apps/nova/vite.config.ts so it is compiled
// with the config and never enters the UI bundle.

import { performance } from 'node:perf_hooks';
import type { Plugin } from 'vite';
import { WebSocketServer, type WebSocket } from 'ws';
import { MockHost } from './session';
import type { MockWorld } from './world';

export const MOCK_TOPIC_PATH = '/nova-topics';
const TICK_MS = 50;

export function novaMockTopicServer(): Plugin {
  return {
    name: 'nova-mock-topic-server',
    apply: 'serve',
    configureServer(server) {
      const now = () => performance.now() / 1000;
      const host = new MockHost(now);
      const sockets = new Set<WebSocket>();
      const wss = new WebSocketServer({ noServer: true });

      // Vite's own HMR socket shares this HTTP server; take only our path.
      server.httpServer?.on('upgrade', (req, socket, head) => {
        if (new URL(req.url ?? '/', 'http://x').pathname !== MOCK_TOPIC_PATH) return;
        wss.handleUpgrade(req, socket, head, (ws) => {
          ws.binaryType = 'nodebuffer';
          sockets.add(ws);
          const session = host.connect((bytes) => ws.send(bytes), () => ws.close());
          ws.on('message', (data, isBinary) => {
            if (!isBinary) return;
            try {
              session.receive(data as Buffer);
            } catch (err) {
              server.config.logger.warn(`[nova-mock] bad message: ${String(err)}`);
              ws.close();
            }
          });
          ws.on('close', () => {
            sockets.delete(ws);
            host.disconnect(session);
          });
        });
      });

      const timer = setInterval(() => host.tick(), TICK_MS);
      server.httpServer?.on('close', () => clearInterval(timer));

      server.middlewares.use('/nova-mock', (req, res) => {
        const url = new URL(req.url ?? '/', 'http://x');
        const controls: Record<string, (w: MockWorld) => void> = {
          '/state': () => {},
          '/warp': (w) => w.setWarp(Number(url.searchParams.get('rate') ?? '1') || 1),
          '/pause': (w) => w.setPaused(true),
          '/resume': (w) => w.setPaused(false),
          '/revert': (w) => w.revert(),
          '/drop': () => { for (const ws of sockets) ws.close(); },
          // The editor's craft document: a fixture of ./craft.ts, or `none`.
          '/craft': (w) => w.openCraft(url.searchParams.get('name') ?? 'three-stage'),
          // Serve CATALOG or not (`?serve=0`), to look at a view before it arrives.
          // The saved crafts: a shelf of fixtures (`?set=some`), that and a
          // launcher with a payload craft for it (`?set=launch`), or none.
          '/files': (w) => {
            const set = url.searchParams.get('set');
            w.seedCraftFiles(set === 'none' ? false : set === 'launch' ? 'launch' : true);
          },
          // The flight vessel's electrical state (./world.ts POWER_FIXTURES).
          '/power': (w) => w.setPowerFixture(url.searchParams.get('name') ?? 'default'),
          // The flight vessel's coolant loop (./thermal.ts THERMAL_FIXTURES).
          '/thermal': (w) => w.setThermalFixture(url.searchParams.get('name') ?? 'none'),
          '/catalog': (w) => { w.serveCatalog = url.searchParams.get('serve') !== '0'; },
          // Hold every command's answer, to look at a pending control.
          '/delay': (w) => { w.commandDelayMs = Number(url.searchParams.get('ms') ?? '0') || 0; },
        };
        const control = controls[url.pathname];
        if (!control) {
          res.statusCode = 404;
          res.end('unknown mock control\n');
          return;
        }
        host.control(control);
        const w = host.world;
        res.setHeader('content-type', 'application/json');
        res.end(JSON.stringify({
          ut: w.ut, rate: w.rate, paused: w.paused, epoch: w.epoch,
          connections: sockets.size,
          vessels: [...w.vessels.values()].map((v) => ({ id: v.id, name: v.name, parts: v.parts.length })),
        }) + '\n');
      });
    },
  };
}
