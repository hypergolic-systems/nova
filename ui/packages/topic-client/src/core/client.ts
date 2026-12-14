// Client for the Nova topic channel (specs/topic-protocol.md).
//
// Framework-agnostic: no Svelte, no DOM beyond a WebSocket-shaped object.
// The Svelte bindings in ../svelte wrap this.
//
// What it owns:
//   - one WebSocket to nova-server, with handshake and reconnect;
//   - ref-counted subscriptions: any number of local subscribers to the same
//     topic share one wire subscription, released when the last one leaves;
//   - the simulation clock (always subscribed) and the server-clock offset;
//   - commands, each resolved by its CommandResult.

import { create, fromBinary, toBinary, type MessageInitShape } from '@bufbuild/protobuf';
import {
  AbsentReason,
  ClientMessageSchema,
  CommandSchema,
  CommandStatus,
  ProtocolVersion,
  RejectReason,
  ServerMessageSchema,
  type Clock,
  type ServerEvent,
  type TopicAbsent,
  type TopicData,
} from '../gen/nova_topics_pb';
import { SimClock } from './clock';
import { ClockTopic, type TopicDef } from './topics';

// ---- Public types ----------------------------------------------------------

/**
 * State of one topic as the client knows it.
 *   pending  no answer from the server yet (or the timeline was reset)
 *   live     `data` is the topic's state
 *   absent   the entity does not exist; `absent` says why
 * `stale` is true while `data` is carried over from a lost connection.
 */
export interface TopicState<T> {
  readonly status: 'pending' | 'live' | 'absent';
  readonly data: T | undefined;
  readonly stale: boolean;
  /** `successor` is a vessel id, or 0 when there is none. */
  readonly absent?: { readonly reason: AbsentReason; readonly successor: number };
}

export interface Subscription<T> {
  /** Current state. Read this after subscribing; the listener is never called synchronously. */
  readonly state: TopicState<T>;
  /** Idempotent. */
  unsubscribe(): void;
}

export type ConnectionStatus =
  | 'idle'        // no address
  | 'connecting'  // socket opening or handshake in progress
  | 'open'        // Welcome received
  | 'waiting'     // connection lost; a retry is scheduled
  | 'rejected';   // the server refused the handshake; no retry

export interface ConnectionState {
  readonly status: ConnectionStatus;
  readonly url: string | undefined;
  /** From Welcome. */
  readonly build?: string;
  readonly instance?: string;
  /** From Reject, or a local protocol mismatch. */
  readonly rejection?: { readonly reason: RejectReason; readonly message: string };
}

/** The `op` of a Command, in protobuf-es init form. */
export type CommandOp = NonNullable<MessageInitShape<typeof CommandSchema>['op']>;

export class CommandError extends Error {
  constructor(
    /** A status from the server, or a local failure. */
    readonly status: CommandStatus | 'disconnected' | 'timeout',
    message: string,
  ) {
    super(message);
    this.name = 'CommandError';
  }
}

/** The part of the WebSocket interface the client uses. */
export interface SocketLike {
  binaryType: string;
  onopen: ((ev: unknown) => void) | null;
  onmessage: ((ev: { data: unknown }) => void) | null;
  onclose: ((ev: unknown) => void) | null;
  onerror: ((ev: unknown) => void) | null;
  send(data: Uint8Array): void;
  close(): void;
}

export interface TopicClientOptions {
  /** Free text sent in Hello for the server's logs. */
  clientName?: string;
  /** Defaults to `new WebSocket(url)`. */
  createSocket?: (url: string) => SocketLike;
  /** Local monotonic seconds. Defaults to performance.now() / 1000. */
  now?: () => number;
  reconnectMinMs?: number;
  reconnectMaxMs?: number;
  pingIntervalMs?: number;
  commandTimeoutMs?: number;
}

// ---- Internals -------------------------------------------------------------

const PENDING: TopicState<never> = { status: 'pending', data: undefined, stale: false };

interface Shared {
  readonly key: string;
  readonly def: TopicDef<unknown>;
  /** Vessel or part id; 0 for world-scope topics. */
  readonly id: number;
  readonly listeners: Set<(s: TopicState<unknown>) => void>;
  /** Wire subscription id on the current connection; 0 when not subscribed. */
  wireId: number;
  state: TopicState<unknown>;
}

interface PendingCommand {
  resolve(): void;
  reject(err: CommandError): void;
  timer: ReturnType<typeof setTimeout>;
}

interface OffsetSample {
  rtt: number;
  offset: number;
}

const OFFSET_WINDOW = 8;

function topicKey(def: TopicDef<unknown>, id: number): string {
  return def.kind + '/' + id;
}

export class TopicClient {
  readonly clock: SimClock;

  private readonly opts: Required<Omit<TopicClientOptions, 'createSocket'>> & {
    createSocket: (url: string) => SocketLike;
  };

  private conn: ConnectionState = { status: 'idle', url: undefined };
  private readonly connListeners = new Set<(c: ConnectionState) => void>();

  private url: string | undefined;
  private token = '';
  private socket: SocketLike | undefined;
  private retryTimer: ReturnType<typeof setTimeout> | undefined;
  private retryDelayMs: number;
  private pingTimer: ReturnType<typeof setInterval> | undefined;
  private helloSentAt = 0;
  private readonly pings = new Map<number, number>();
  private nextNonce = 1;
  private offsetSamples: OffsetSample[] = [];

  private readonly byKey = new Map<string, Shared>();
  private readonly byWireId = new Map<number, Shared>();
  private nextWireId = 1;

  private readonly commands = new Map<number, PendingCommand>();
  private nextCommandId = 1;

  private destroyed = false;

  constructor(options: TopicClientOptions = {}) {
    this.opts = {
      clientName: options.clientName ?? 'nova-ui',
      createSocket:
        options.createSocket ?? ((url) => new WebSocket(url) as unknown as SocketLike),
      now: options.now ?? (() => performance.now() / 1000),
      reconnectMinMs: options.reconnectMinMs ?? 250,
      reconnectMaxMs: options.reconnectMaxMs ?? 2000,
      pingIntervalMs: options.pingIntervalMs ?? 5000,
      commandTimeoutMs: options.commandTimeoutMs ?? 5000,
    };
    this.retryDelayMs = this.opts.reconnectMinMs;
    this.clock = new SimClock(this.opts.now);
    // The clock is subscribed for the life of the client: every interpolated
    // value depends on it, and its epoch drives timeline resets.
    this.acquire(ClockTopic as TopicDef<unknown>, 0);
  }

  // ---- Connection ----------------------------------------------------------

  get connection(): ConnectionState {
    return this.conn;
  }

  onConnection(fn: (c: ConnectionState) => void): () => void {
    this.connListeners.add(fn);
    return () => this.connListeners.delete(fn);
  }

  /**
   * Connect to a server, or move to a different one. Calling it again with
   * the address already in use is a no-op, unless the server rejected us, in
   * which case it tries again.
   */
  connect(url: string, token = ''): void {
    if (this.destroyed) return;
    if (url === this.url && token === this.token && this.conn.status !== 'rejected') return;
    this.dropSocket();
    this.url = url;
    this.token = token;
    this.retryDelayMs = this.opts.reconnectMinMs;
    this.open();
  }

  /** Drop the connection and forget the address. Subscriptions stay registered. */
  disconnect(): void {
    this.dropSocket();
    this.url = undefined;
    this.setConn({ status: 'idle', url: undefined });
  }

  destroy(): void {
    this.disconnect();
    this.destroyed = true;
    this.byKey.clear();
    this.connListeners.clear();
  }

  // ---- Subscriptions -------------------------------------------------------

  /**
   * Subscribe to a topic. `id` is the vessel or part id (the server's, which
   * are also KSP's: architecture D18) for scoped topics and omitted for world
   * topics. Subscribers to the same topic share one wire
   * subscription; the last `unsubscribe()` releases it and discards its state.
   */
  subscribe<T>(
    def: TopicDef<T, any>,
    id: number | undefined,
    listener: (state: TopicState<T>) => void,
  ): Subscription<T> {
    const shared = this.acquire(def as TopicDef<unknown>, id ?? 0);
    // A wrapper per subscription: the count of holders must not depend on
    // whether two callers happened to pass the same function.
    const fn = (s: TopicState<unknown>) => listener(s as TopicState<T>);
    shared.listeners.add(fn);
    let active = true;
    return {
      get state() {
        return shared.state as TopicState<T>;
      },
      unsubscribe: () => {
        if (!active) return;
        active = false;
        shared.listeners.delete(fn);
        this.release(shared);
      },
    };
  }

  /** Number of topics currently subscribed on the wire (the clock included). */
  get wireSubscriptionCount(): number {
    return this.byWireId.size;
  }

  private acquire(def: TopicDef<unknown>, id: number): Shared {
    const key = topicKey(def, id);
    let shared = this.byKey.get(key);
    if (!shared) {
      shared = { key, def, id, listeners: new Set(), wireId: 0, state: PENDING };
      this.byKey.set(key, shared);
      if (this.conn.status === 'open') this.wireSubscribe(shared);
    }
    return shared;
  }

  private release(shared: Shared): void {
    if (shared.listeners.size > 0 || shared.def === ClockTopic) return;
    this.byKey.delete(shared.key);
    if (shared.wireId !== 0) {
      this.byWireId.delete(shared.wireId);
      if (this.conn.status === 'open') {
        this.send({ kind: { case: 'unsubscribe', value: { sub: shared.wireId } } });
      }
      shared.wireId = 0;
    }
  }

  private wireSubscribe(shared: Shared): void {
    shared.wireId = this.nextWireId++;
    this.byWireId.set(shared.wireId, shared);
    this.send({
      kind: {
        case: 'subscribe',
        value: { sub: shared.wireId, topic: { kind: shared.def.kind, id: shared.id } },
      },
    });
  }

  // ---- Commands ------------------------------------------------------------

  /**
   * Send a command. Resolves when the server reports OK; rejects with a
   * CommandError otherwise. Never queued and never resent: if the connection
   * is down it rejects at once with status 'disconnected'.
   *
   * When the promise resolves, every topic frame describing the command's
   * immediate effect has already been applied (specs/topic-protocol.md §8).
   */
  command(op: CommandOp): Promise<void> {
    if (this.conn.status !== 'open') {
      return Promise.reject(new CommandError('disconnected', 'not connected to nova-server'));
    }
    const id = this.nextCommandId++;
    return new Promise<void>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.commands.delete(id);
        reject(new CommandError('timeout', 'no result from nova-server'));
      }, this.opts.commandTimeoutMs);
      this.commands.set(id, { resolve, reject, timer });
      this.send({ kind: { case: 'command', value: create(CommandSchema, { id, op }) } });
    });
  }

  // ---- Socket lifecycle ----------------------------------------------------

  private open(): void {
    const url = this.url;
    if (!url || this.destroyed) return;
    this.setConn({ status: 'connecting', url });

    let socket: SocketLike;
    try {
      socket = this.opts.createSocket(url);
    } catch {
      this.scheduleRetry();
      return;
    }
    this.socket = socket;
    socket.binaryType = 'arraybuffer';

    socket.onopen = () => {
      if (this.socket !== socket) return;
      this.helloSentAt = this.opts.now();
      this.send({
        kind: {
          case: 'hello',
          value: {
            protocol: ProtocolVersion.CURRENT,
            client: this.opts.clientName,
            token: this.token,
          },
        },
      });
    };
    socket.onmessage = (ev) => {
      if (this.socket !== socket) return;
      this.onMessage(ev.data);
    };
    socket.onerror = () => {
      // A close event always follows; reconnect is driven from there.
    };
    socket.onclose = () => {
      if (this.socket !== socket) return;
      this.socket = undefined;
      this.onConnectionLost();
      if (this.conn.status !== 'rejected') this.scheduleRetry();
    };
  }

  /** Close the socket without triggering the reconnect path. */
  private dropSocket(): void {
    if (this.retryTimer !== undefined) {
      clearTimeout(this.retryTimer);
      this.retryTimer = undefined;
    }
    const socket = this.socket;
    if (socket) {
      this.socket = undefined;
      socket.onopen = socket.onmessage = socket.onclose = socket.onerror = null;
      try {
        socket.close();
      } catch {
        /* already closed */
      }
    }
    this.onConnectionLost();
  }

  /** Everything tied to one connection ends here. */
  private onConnectionLost(): void {
    if (this.pingTimer !== undefined) {
      clearInterval(this.pingTimer);
      this.pingTimer = undefined;
    }
    this.pings.clear();
    this.offsetSamples = [];
    this.clock.freeze();

    for (const [id, cmd] of this.commands) {
      clearTimeout(cmd.timer);
      cmd.reject(new CommandError('disconnected', 'connection to nova-server lost'));
      this.commands.delete(id);
    }

    // Wire ids belong to the dead connection. Data is kept for display and
    // marked stale; the next connection's snapshots replace it.
    this.byWireId.clear();
    const dirty: Shared[] = [];
    for (const shared of this.byKey.values()) {
      shared.wireId = 0;
      if (shared.state.status === 'live' && !shared.state.stale) {
        shared.state = { ...shared.state, stale: true };
        dirty.push(shared);
      }
    }
    this.notify(dirty);
  }

  private scheduleRetry(): void {
    if (this.destroyed || !this.url || this.retryTimer !== undefined) return;
    this.setConn({ status: 'waiting', url: this.url });
    const delay = this.retryDelayMs;
    this.retryDelayMs = Math.min(this.retryDelayMs * 2, this.opts.reconnectMaxMs);
    this.retryTimer = setTimeout(() => {
      this.retryTimer = undefined;
      this.open();
    }, delay);
  }

  private send(init: MessageInitShape<typeof ClientMessageSchema>): void {
    const socket = this.socket;
    if (!socket) return;
    try {
      socket.send(toBinary(ClientMessageSchema, create(ClientMessageSchema, init)));
    } catch (err) {
      console.warn('[nova] send failed:', err);
    }
  }

  private setConn(next: ConnectionState): void {
    this.conn = next;
    for (const fn of [...this.connListeners]) fn(next);
  }

  // ---- Inbound -------------------------------------------------------------

  private onMessage(data: unknown): void {
    let bytes: Uint8Array;
    // By tag as well as by instanceof: a buffer made in another realm (a
    // Node socket under a DOM test environment) is not an instance of this
    // realm's ArrayBuffer.
    if (data instanceof ArrayBuffer || Object.prototype.toString.call(data) === '[object ArrayBuffer]') {
      bytes = new Uint8Array(data as ArrayBuffer);
    }
    else if (ArrayBuffer.isView(data)) bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    else return; // text frames are not part of the protocol

    let events: ServerEvent[];
    try {
      events = fromBinary(ServerMessageSchema, bytes).events;
    } catch (err) {
      console.warn('[nova] dropping undecodable message:', err);
      return;
    }

    // One ServerMessage is one atomic step: apply every event, then notify
    // each affected subscription once, then settle commands. A command's
    // promise therefore resolves after the views have its effect.
    const dirty = new Set<Shared>();
    const settled: (() => void)[] = [];
    for (const ev of events) {
      const k = ev.kind;
      switch (k.case) {
        case 'welcome':
          this.onWelcome(k.value.protocol, k.value.build, k.value.instance, k.value.serverTime);
          break;
        case 'reject':
          this.onReject(k.value.reason, k.value.message);
          return;
        case 'data':
          this.onData(k.value, dirty);
          break;
        case 'absent':
          this.onAbsent(k.value, dirty);
          break;
        case 'result': {
          const cmd = this.commands.get(k.value.id);
          if (!cmd) break;
          this.commands.delete(k.value.id);
          clearTimeout(cmd.timer);
          const { status, message } = k.value;
          settled.push(
            status === CommandStatus.OK
              ? cmd.resolve
              : () => cmd.reject(new CommandError(status, message || CommandStatus[status])),
          );
          break;
        }
        case 'pong':
          this.onPong(k.value.nonce, k.value.serverTime);
          break;
        default:
          break;
      }
    }
    this.notify(dirty);
    for (const fn of settled) fn();
  }

  private onWelcome(protocol: number, build: string, instance: string, serverTime: number): void {
    const url = this.url;
    if (!url) return;
    if (protocol !== ProtocolVersion.CURRENT) {
      this.onReject(
        RejectReason.PROTOCOL_MISMATCH,
        `server speaks topic protocol ${protocol}, this UI speaks ${ProtocolVersion.CURRENT}`,
      );
      return;
    }
    const now = this.opts.now();
    this.addOffsetSample(this.helloSentAt, now, serverTime);
    this.retryDelayMs = this.opts.reconnectMinMs;
    this.setConn({ status: 'open', url, build, instance });

    for (const shared of this.byKey.values()) this.wireSubscribe(shared);

    this.ping();
    this.pingTimer = setInterval(() => this.ping(), this.opts.pingIntervalMs);
  }

  private onReject(reason: RejectReason, message: string): void {
    const url = this.url;
    this.setConn({ status: 'rejected', url, rejection: { reason, message } });
    this.dropSocket();
  }

  private onData(data: TopicData, dirty: Set<Shared>): void {
    const shared = this.byWireId.get(data.sub);
    if (!shared) return; // unsubscribed while the frame was in flight
    const payload = data.payload;
    if (payload.case !== shared.def.payload) {
      console.warn(`[nova] topic ${shared.key}: expected ${shared.def.payload}, got ${payload.case}`);
      return;
    }
    if (shared.def === ClockTopic) this.onClock(payload.value as Clock, dirty);

    const prev = shared.state.status === 'live' && !shared.state.stale ? shared.state.data : undefined;
    shared.state = {
      status: 'live',
      data: shared.def.reduce(prev, payload.value, data.delta),
      stale: false,
    };
    dirty.add(shared);
  }

  private onAbsent(absent: TopicAbsent, dirty: Set<Shared>): void {
    const shared = this.byWireId.get(absent.sub);
    if (!shared) return;
    shared.state = {
      status: 'absent',
      data: undefined,
      stale: false,
      absent: { reason: absent.reason, successor: absent.successor },
    };
    dirty.add(shared);
  }

  private onClock(clock: Clock, dirty: Set<Shared>): void {
    const epochChanged = this.clock.apply({
      ut: clock.ut,
      rate: clock.rate,
      paused: clock.paused,
      serverTime: clock.serverTime,
      epoch: clock.epoch,
    });
    if (!epochChanged) return;
    // The timeline was replaced (load, quickload, revert). Nothing held from
    // the old one is valid. The server follows up with a fresh answer for
    // every subscription, normally in this same message.
    for (const shared of this.byKey.values()) {
      if (shared.def === ClockTopic || shared.state.status === 'pending') continue;
      shared.state = PENDING;
      dirty.add(shared);
    }
  }

  private notify(dirty: Iterable<Shared>): void {
    for (const shared of dirty) {
      for (const fn of [...shared.listeners]) {
        try {
          fn(shared.state);
        } catch (err) {
          console.error('[nova] topic listener threw:', err);
        }
      }
    }
  }

  // ---- Server-clock offset -------------------------------------------------

  private ping(): void {
    if (this.conn.status !== 'open') return;
    const nonce = this.nextNonce++;
    this.pings.set(nonce, this.opts.now());
    this.send({ kind: { case: 'ping', value: { nonce } } });
  }

  private onPong(nonce: number, serverTime: number): void {
    const sentAt = this.pings.get(nonce);
    if (sentAt === undefined) return;
    this.pings.delete(nonce);
    this.addOffsetSample(sentAt, this.opts.now(), serverTime);
  }

  // NTP-style: assume the server stamped the reply midway through the round
  // trip. Of the recent samples, trust the one with the shortest round trip.
  private addOffsetSample(sentAt: number, receivedAt: number, serverTime: number): void {
    this.offsetSamples.push({
      rtt: receivedAt - sentAt,
      offset: serverTime - (sentAt + receivedAt) / 2,
    });
    if (this.offsetSamples.length > OFFSET_WINDOW) this.offsetSamples.shift();
    let best = this.offsetSamples[0];
    for (const s of this.offsetSamples) if (s.rtt < best.rtt) best = s;
    this.clock.setOffset(best.offset);
  }
}
