// Test doubles: a socket the test drives by hand, and a manual clock.

import { create, fromBinary, toBinary, type MessageInitShape } from '@bufbuild/protobuf';
import {
  ClientMessageSchema,
  ProtocolVersion,
  ServerEventSchema,
  ServerMessageSchema,
  TopicKind,
  type ClientMessage,
} from '../src/gen/nova_topics_pb';
import { TopicClient, type SocketLike, type TopicClientOptions } from '../src/core';

export type EventInit = MessageInitShape<typeof ServerEventSchema>;
type Kind = Exclude<ClientMessage['kind'], { case: undefined }>;
type ValueOf<C extends Kind['case']> = Extract<Kind, { case: C }>['value'];

export class FakeSocket implements SocketLike {
  binaryType = '';
  onopen: ((ev: unknown) => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onclose: ((ev: unknown) => void) | null = null;
  onerror: ((ev: unknown) => void) | null = null;
  readonly sent: ClientMessage[] = [];
  closedByClient = false;

  constructor(readonly url: string) {}

  send(data: Uint8Array): void {
    this.sent.push(fromBinary(ClientMessageSchema, data));
  }
  close(): void {
    this.closedByClient = true;
  }

  // ---- driven by the test ----

  /** Messages of one kind sent so far. */
  of<C extends Kind['case']>(kind: C): ValueOf<C>[] {
    return this.sent.filter((m) => m.kind.case === kind).map((m) => m.kind.value as ValueOf<C>);
  }
  /** One ServerMessage carrying these events. */
  push(...events: EventInit[]): void {
    this.onmessage?.({ data: toBinary(ServerMessageSchema, create(ServerMessageSchema, { events })) });
  }
  /** The connection dies. */
  drop(): void {
    this.onclose?.({});
  }
  /** Wire id the client chose for a topic on this connection. */
  subId(kind: TopicKind, id = 0): number {
    const subs = this.of('subscribe').filter((s) => s.topic?.kind === kind && s.topic.id === id);
    if (subs.length === 0) throw new Error(`no subscribe for ${TopicKind[kind]}/${id}`);
    return subs[subs.length - 1].sub;
  }
}

export interface Rig {
  client: TopicClient;
  sockets: FakeSocket[];
  /** Most recent socket. */
  readonly socket: FakeSocket;
  /** Local monotonic seconds; assign to move time. */
  now: number;
  /** Open the latest socket and complete the handshake. */
  handshake(serverTime?: number): FakeSocket;
}

export function rig(options: TopicClientOptions = {}): Rig {
  const sockets: FakeSocket[] = [];
  const r: Rig = {
    sockets,
    now: 0,
    get socket() {
      return sockets[sockets.length - 1];
    },
    client: undefined as unknown as TopicClient,
    handshake(serverTime = r.now) {
      const s = r.socket;
      s.onopen?.({});
      s.push(welcome(serverTime));
      return s;
    },
  };
  r.client = new TopicClient({
    createSocket: (url) => {
      const s = new FakeSocket(url);
      sockets.push(s);
      return s;
    },
    now: () => r.now,
    ...options,
  });
  return r;
}

export function welcome(serverTime = 0, protocol: number = ProtocolVersion.CURRENT): EventInit {
  return { kind: { case: 'welcome', value: { protocol, build: 'test', instance: 'i-1', serverTime } } };
}

export function clock(
  sub: number,
  c: { ut: number; rate?: number; paused?: boolean; serverTime: number; epoch?: number },
): EventInit {
  return {
    kind: {
      case: 'data',
      value: {
        sub,
        payload: {
          case: 'clock',
          value: { rate: 1, paused: false, epoch: 1, ...c },
        },
      },
    },
  };
}

export interface SliceInit {
  ut: number;
  value: number;
  rate: number;
  capacity?: number;
}

export function tanks(
  sub: number,
  parts: Record<number, SliceInit>,
  opts: { delta?: boolean; removed?: number[] } = {},
): EventInit {
  return {
    kind: {
      case: 'data',
      value: {
        sub,
        delta: opts.delta ?? false,
        payload: {
          case: 'tanks',
          value: {
            removed: opts.removed ?? [],
            parts: Object.entries(parts).map(([part, s]) => ({
              part: Number(part),
              slices: [{
                resource: 'Liquid Fuel',
                capacity: s.capacity ?? 100,
                amount: { ut: s.ut, value: s.value, rate: s.rate, min: 0, max: s.capacity ?? 100 },
              }],
            })),
          },
        },
      },
    },
  };
}
