// VESSEL_CONTROL and the SAS and RCS switches through the mock (CTL-11):
// a command reaches the server's state and the topic follows it.

import { describe, expect, it } from 'vitest';
import { TopicClient, VesselControlTopic, type SocketLike } from '../src/core';
import { MockHost } from '../mock/session';

function setup() {
  const t = { now: 0 };
  const host = new MockHost(() => t.now);
  const client = new TopicClient({
    now: () => t.now,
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
  client.connect('mem://mock');
  return { client, control: client.subscribe(VesselControlTopic, 1, () => {}) };
}

describe('VESSEL_CONTROL in the mock', () => {
  it('CTL-11: SetSas and SetRcs switch the lamps and the topic follows', async () => {
    const r = setup();
    await Promise.resolve();
    expect(r.control.state.status).toBe('live');
    expect(r.control.state.data).toMatchObject({ vessel: 1, sas: false, rcs: false });

    await r.client.command({ case: 'setSas', value: { vessel: 1, on: true } });
    expect(r.control.state.data).toMatchObject({ sas: true, rcs: false });
    await r.client.command({ case: 'setRcs', value: { vessel: 1, on: true } });
    expect(r.control.state.data).toMatchObject({ sas: true, rcs: true });
    await r.client.command({ case: 'setSas', value: { vessel: 1, on: false } });
    expect(r.control.state.data).toMatchObject({ sas: false, rcs: true });
  });

  it('a vessel that does not exist is an unknown target', async () => {
    const r = setup();
    await Promise.resolve();
    await expect(r.client.command({ case: 'setSas', value: { vessel: 99, on: true } })).rejects.toMatchObject({
      status: expect.anything(),
    });
  });
});
