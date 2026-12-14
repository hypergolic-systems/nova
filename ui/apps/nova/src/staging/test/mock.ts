// The UI mounted on the in-memory mock of the topic channel, for tests.

import { TopicClient, type SocketLike } from '@nova/topic-client/core';
import { MockHost } from '../../../../../packages/topic-client/mock/session';
import { mountStack, until, type Stack } from './driver';

export interface MockSession {
  host: MockHost;
  client: TopicClient;
  stack: Stack;
  /** The command cases the mock server has been sent, in order. */
  sent: string[];
  stop(): void;
}

export function openMock(fixture: string, opts: { files?: boolean } = {}): MockSession {
  const host = new MockHost(() => performance.now() / 1000);
  host.world.openCraft(fixture);
  host.world.seedCraftFiles(opts.files !== false);
  host.world.drain();
  const sent: string[] = [];
  const client = new TopicClient({
    createSocket: () => {
      const socket: SocketLike = {
        binaryType: '',
        onopen: null, onmessage: null, onclose: null, onerror: null,
        send: (bytes) => session.receive(bytes),
        close: () => host.disconnect(session),
      };
      const session = host.connect((bytes) => socket.onmessage?.({ data: bytes }), () => socket.onclose?.({}));
      queueMicrotask(() => socket.onopen?.({}));
      return socket;
    },
  });
  const real = client.command.bind(client);
  client.command = (op) => {
    sent.push(String(op.case));
    return real(op);
  };
  client.connect('mem://mock');
  const stack = mountStack(client);
  return {
    host, client, stack, sent,
    stop() {
      stack.destroy();
      client.destroy();
    },
  };
}

export async function readyMock(fixture: string, opts: { files?: boolean } = {}): Promise<MockSession> {
  const s = openMock(fixture, opts);
  await until(`${fixture} to be drawn`, () => !/Waiting for nova-server/.test(s.stack.all()) && s.stack.craft.text().length > 0);
  return s;
}
