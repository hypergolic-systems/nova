// Finding nova-server. The UI has two data sources:
//
//   Dragonglass (getKsp())   what only KSP has at frame rate: attitude,
//                            velocity, camera, part screen positions, plus
//                            scene routing and in-scene part highlighting.
//   nova-server (this)       everything the simulation owns.
//
// The server's address reaches the UI one of two ways:
//
//   ?nova=ws://host:port/path   in the page URL. Plain-browser development.
//   The `NovaServer` topic      published by the Nova mod through Dragonglass
//                               once it is connected to the server, and
//                               emptied when the link ends. In game.
//                               (plugins/Nova.Client.Dragonglass/ServerTopic.cs;
//                               specs/topic-protocol.md §2.)
//
// Until an address is known the topic client stays idle and views that have
// an old-path fallback use it.

import { getKsp } from '@dragonglass/telemetry/svelte';
import { topic } from '@dragonglass/telemetry/core';
import { getNovaClient } from '@nova/topic-client/svelte';

/** Wire: [url, token]. An empty url means "no server". */
export const NovaServerTopic = topic<[url: string, token: string]>('NovaServer');

let started = false;

export function connectNovaServer(): void {
  if (started) return;
  started = true;
  const client = getNovaClient();

  const fromUrl = new URLSearchParams(location.search).get('nova');
  // `?nova=off`: no server at all, and do not look for one (the dev
  // entry's way of showing what each view does without it).
  if (fromUrl === 'off') return;
  if (fromUrl) {
    client.connect(fromUrl);
    return;
  }
  getKsp().subscribe(NovaServerTopic, (frame) => {
    const [url, token] = frame;
    if (url) client.connect(url, token ?? '');
    else client.disconnect();
  });
}
