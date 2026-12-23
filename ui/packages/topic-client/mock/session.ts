// TEMPORARY (see world.ts). The server end of the topic protocol for one
// connection, with no transport: bytes in, bytes out. The Vite plugin feeds
// it from a WebSocket; tests can feed it directly.

import { create, fromBinary, toBinary, type MessageInitShape } from '@bufbuild/protobuf';
import {
  AbsentReason,
  ClientMessageSchema,
  CommandStatus,
  EditorActionKind,
  ProtocolVersion,
  RejectReason,
  Scene,
  ServerEventSchema,
  ServerMessageSchema,
  TopicKind,
  type Command,
  type TopicRef,
} from '../src/gen/nova_topics_pb';
import { MOCK_CATALOG, type CraftError } from './craft';
import { MockWorld, type Change, type MockPart, type MockVessel } from './world';

type EventInit = MessageInitShape<typeof ServerEventSchema>;
type PayloadInit = NonNullable<
  Extract<NonNullable<EventInit['kind']>, { case: 'data' }>['value']
>['payload'];

export const MOCK_BUILD = 'mock-topic-server';

/** The world plus every connection to it. */
export class MockHost {
  readonly world = new MockWorld();
  readonly instance = 'mock-' + Math.random().toString(36).slice(2, 10);
  private readonly sessions = new Set<MockSession>();

  /** Server time at which `world.ut` was current. */
  private worldTime: number;

  /** `serverTime` returns monotonic seconds. */
  constructor(private readonly serverTime: () => number) {
    this.worldTime = serverTime();
  }

  connect(out: (bytes: Uint8Array) => void, close: () => void): MockSession {
    const session: MockSession = new MockSession(
      this.world, this.instance, this.serverTime, () => this.worldTime, out, close,
      () => this.tick(),
      (changes) => {
        for (const other of this.sessions) if (other !== session) other.publish(changes);
      },
    );
    this.sessions.add(session);
    return session;
  }

  disconnect(session: MockSession): void {
    this.sessions.delete(session);
  }

  /** Advance the world to now and publish what changed. */
  tick(): void {
    const now = this.serverTime();
    this.world.advance(now - this.worldTime);
    this.worldTime = now;
    this.flush();
  }

  /** Change the world from outside the protocol (dev controls). */
  control(fn: (world: MockWorld) => void): void {
    this.tick();
    fn(this.world);
    this.flush();
  }

  private flush(): void {
    const changes = this.world.drain();
    if (!changes.length) return;
    for (const s of this.sessions) s.publish(changes);
  }
}

export class MockSession {
  private readonly subs = new Map<number, TopicRef>();
  private welcomed = false;

  constructor(
    private readonly world: MockWorld,
    private readonly instance: string,
    private readonly serverTime: () => number,
    /** Server time at which `world.ut` was current. */
    private readonly worldTime: () => number,
    private readonly out: (bytes: Uint8Array) => void,
    private readonly close: () => void,
    /** Bring the world up to now (and publish) before acting on it. */
    private readonly sync: () => void,
    private readonly publishToOthers: (changes: readonly Change[]) => void,
  ) {}

  /** One inbound WebSocket message. */
  receive(bytes: Uint8Array): void {
    const msg = fromBinary(ClientMessageSchema, bytes).kind;
    if (msg.case === 'hello') {
      if (msg.value.protocol !== ProtocolVersion.CURRENT) {
        this.send([{
          kind: {
            case: 'reject',
            value: {
              reason: RejectReason.PROTOCOL_MISMATCH,
              message: `mock server speaks ${ProtocolVersion.CURRENT}, client sent ${msg.value.protocol}`,
              protocol: ProtocolVersion.CURRENT,
              build: MOCK_BUILD,
            },
          },
        }]);
        this.close();
        return;
      }
      this.welcomed = true;
      this.send([{
        kind: {
          case: 'welcome',
          value: {
            protocol: ProtocolVersion.CURRENT,
            build: MOCK_BUILD,
            instance: this.instance,
            serverTime: this.serverTime(),
          },
        },
      }]);
      return;
    }
    if (!this.welcomed) {
      this.close();
      return;
    }
    switch (msg.case) {
      case 'subscribe':
        if (!msg.value.topic) return;
        this.subs.set(msg.value.sub, msg.value.topic);
        this.send([this.snapshot(msg.value.sub, msg.value.topic)]);
        return;
      case 'unsubscribe':
        this.subs.delete(msg.value.sub);
        return;
      case 'ping':
        this.send([{
          kind: { case: 'pong', value: { nonce: msg.value.nonce, serverTime: this.serverTime() } },
        }]);
        return;
      case 'command':
        this.command(msg.value);
        return;
      default:
        return;
    }
  }

  /** Turn world changes into frames for this connection's subscriptions. */
  publish(changes: readonly Change[]): void {
    this.send(this.framesFor(changes));
  }

  // The command's effect and its result travel in one ServerMessage, effect
  // first (specs/topic-protocol.md §8).
  private command(cmd: Command): void {
    const delay = this.world.commandDelayMs;
    if (delay > 0) setTimeout(() => this.answer(cmd), delay);
    else this.answer(cmd);
  }

  private answer(cmd: Command): void {
    this.sync();
    let status = CommandStatus.INVALID_ARGUMENT;
    let message = 'no op';
    if (cmd.op.case === 'setSolarDeployed' || cmd.op.case === 'setTestLoad') {
      // The power view's controls (specs/design/power.md POW-12, POW-21, POW-27).
      const op = cmd.op;
      const out = this.world.powerCommand((bus) =>
        op.case === 'setSolarDeployed'
          ? bus.setSolarDeployed(op.value.parts, op.value.extended, this.world.ut)
          : bus.setTestLoad(op.value.part, op.value.on));
      status = out.status === 'ok' ? CommandStatus.OK
        : out.status === 'refused' ? CommandStatus.REFUSED
        : out.status === 'unknown-target' ? CommandStatus.UNKNOWN_TARGET
        : CommandStatus.INVALID_ARGUMENT;
      message = out.status === 'ok' ? '' : out.message;
    } else if (cmd.op.case === 'setEvaporator') {
      const out = this.world.setEvaporator(cmd.op.value.parts, cmd.op.value.on);
      status = out.status === 'ok' ? CommandStatus.OK
        : out.status === 'unknown-target' ? CommandStatus.UNKNOWN_TARGET
        : CommandStatus.INVALID_ARGUMENT;
      message = out.status === 'ok' ? '' : out.message;
    } else if (cmd.op.case === 'setSas' || cmd.op.case === 'setRcs') {
      // The flight HUD's SAS and RCS lamps (CTL-11).
      const op = cmd.op;
      const err = this.world.setControl(op.value.vessel, op.case === 'setSas' ? 'sas' : 'rcs', op.value.on);
      status = err === undefined ? CommandStatus.OK : CommandStatus.UNKNOWN_TARGET;
      message = err ?? '';
    } else if (cmd.op.case === 'setTankCooling') {
      const { part, tank, stage } = cmd.op.value;
      const err = this.world.setTankCooling(part, tank, stage);
      status = err === undefined ? CommandStatus.OK
        : err === 'unknown-target' ? CommandStatus.UNKNOWN_TARGET
        : CommandStatus.INVALID_ARGUMENT;
      message = err ?? '';
    } else if (
      (cmd.op.case === 'setPartStage' || cmd.op.case === 'moveStage' || cmd.op.case === 'addStage' || cmd.op.case === 'removeStage') &&
      cmd.op.value.vessel !== 0
    ) {
      // The staging commands addressed to a vessel in flight (STAGE-41).
      const op = cmd.op;
      const to = op.case === 'setPartStage' ? op.value.to : undefined;
      const err = this.world.restage(op.value.vessel, (s, part) =>
        op.case === 'setPartStage'
          ? s.setPartStage(
              op.value.parts,
              to?.case === 'stage' ? { stage: to.value }
                : to?.case === 'newStageAt' ? { newStageAt: to.value }
                : to?.case === 'unstaged' ? { unstaged: true }
                : undefined,
              part,
            )
          : op.case === 'moveStage' ? s.moveStage(op.value.stage, op.value.to)
          : op.case === 'addStage' ? s.addStage(op.value.at)
          : s.removeStage(op.value.stage));
      status = !err ? CommandStatus.OK
        : err.status === 'unknown-target' ? CommandStatus.UNKNOWN_TARGET
        : err.status === 'refused' ? CommandStatus.REFUSED
        : CommandStatus.INVALID_ARGUMENT;
      message = err?.message ?? '';
    } else if (
      cmd.op.case === 'setPartStage' || cmd.op.case === 'moveStage' ||
      cmd.op.case === 'addStage' || cmd.op.case === 'removeStage' || cmd.op.case === 'setTankLoadout' ||
      cmd.op.case === 'loadTanksForEngine' || cmd.op.case === 'setTankFeeds' || cmd.op.case === 'setPartShape' ||
      cmd.op.case === 'setSeatTitle' ||
      cmd.op.case === 'setLegsAtLaunch'
    ) {
      const craft = this.world.craft;
      if (!craft) {
        status = CommandStatus.UNAVAILABLE;
        message = 'no craft is open in the editor';
      } else {
        const op = cmd.op;
        const to = op.case === 'setPartStage' ? op.value.to : undefined;
        const err: CraftError | undefined = craft.step(() =>
          op.case === 'setPartStage'
            ? craft.setPartStage(
                op.value.parts,
                to?.case === 'stage' ? { stage: to.value }
                  : to?.case === 'newStageAt' ? { newStageAt: to.value }
                  : to?.case === 'unstaged' ? { unstaged: true }
                  : undefined,
              )
            : op.case === 'setTankLoadout' ? craft.setTankLoadout(op.value.parts, op.value.tanks, op.value.automatic)
            : op.case === 'setTankFeeds' ? craft.setTankFeeds(op.value.parts, op.value.stages)
            : op.case === 'setPartShape' ? craft.setPartShape(op.value.part, op.value.dims)
            : op.case === 'setSeatTitle' ? craft.setSeatTitle(op.value.part, op.value.seat, op.value.title)
            : op.case === 'setLegsAtLaunch' ? craft.setLegsAtLaunch(op.value.parts, op.value.extended)
            : op.case === 'loadTanksForEngine' ? craft.loadTanksForEngine(op.value.parts, op.value.engine)
            : op.case === 'moveStage' ? craft.moveStage(op.value.stage, op.value.to)
            : op.case === 'addStage' ? craft.addStage(op.value.at)
            : craft.removeStage(op.value.stage));
        status = !err ? CommandStatus.OK
          : err.status === 'unknown-target' ? CommandStatus.UNKNOWN_TARGET
          : err.status === 'refused' ? CommandStatus.REFUSED
          : CommandStatus.INVALID_ARGUMENT;
        message = err?.message ?? '';
        if (!err) this.world.craftChanged();
      }
    }
    else if (cmd.op.case === 'undoCraft' || cmd.op.case === 'redoCraft') {
      // History (specs/topic-protocol.md §5.4): one step back, or forward.
      const craft = this.world.craft;
      const err = !craft ? undefined : cmd.op.case === 'undoCraft' ? craft.undo() : craft.redo();
      status = !craft ? CommandStatus.UNAVAILABLE : err ? CommandStatus.REFUSED : CommandStatus.OK;
      message = !craft ? 'no craft is open in the editor' : err?.message ?? '';
      if (craft && !err) this.world.craftChanged();
    } else if (cmd.op.case === 'newCraft') {
      this.world.newCraft();
      status = CommandStatus.OK;
      message = '';
    } else if (cmd.op.case === 'saveCraft' || cmd.op.case === 'openCraft') {
      // Craft files (§5.6). The mock keeps them in memory.
      const why = cmd.op.case === 'saveCraft' ? this.world.saveCraft(cmd.op.value.name) : this.world.openCraftFile(cmd.op.value.name);
      status = !why ? CommandStatus.OK
        : why.startsWith('no craft is open') || why.startsWith('there is no craft named') ? CommandStatus.UNAVAILABLE
        : why.startsWith('there is no craft to save') ? CommandStatus.REFUSED
        : CommandStatus.INVALID_ARGUMENT;
      message = why ?? '';
    } else if (
      cmd.op.case === 'deleteCraftFile' || cmd.op.case === 'renameCraftFile' ||
      cmd.op.case === 'renameCraft' || cmd.op.case === 'setCraftDescription'
    ) {
      const why = cmd.op.case === 'deleteCraftFile' ? this.world.deleteCraftFile(cmd.op.value.name)
        : cmd.op.case === 'renameCraftFile' ? this.world.renameCraftFile(cmd.op.value.name, cmd.op.value.to)
        : cmd.op.case === 'renameCraft' ? this.world.setCraftInfo({ name: cmd.op.value.name })
        : this.world.setCraftInfo({ description: cmd.op.value.description });
      status = !why ? CommandStatus.OK
        : why.startsWith('no craft is open') ? CommandStatus.UNAVAILABLE
        : why.startsWith('there is no craft named') ? CommandStatus.UNKNOWN_TARGET
        : why.startsWith('there is already') ? CommandStatus.REFUSED
        : CommandStatus.INVALID_ARGUMENT;
      message = why ?? '';
    }
    else if (cmd.op.case === 'setLaunchDraft' && !cmd.op.value.draft) {
      // No draft: the dialog closed, nothing is being set up.
      this.world.clearLaunchDraft();
      status = CommandStatus.OK;
    }
    else if (cmd.op.case === 'setLaunchDraft' || cmd.op.case === 'launchMission') {
      // The Launch dialog (LAUNCH_SETUP). The mock has no scenes: a mission
      // may be launched from anywhere, and nothing flies.
      const draft = cmd.op.value.draft ?? { launcher: '', payloads: [], name: '', crew: [], setCrew: false };
      const plain = {
        launcher: draft.launcher, payloads: [...draft.payloads], name: draft.name,
        crew: draft.crew.map((p) => ({ slot: p.slot, part: p.part, seat: p.seat, kerbal: p.kerbal })),
        setCrew: draft.setCrew,
      };
      const why = cmd.op.case === 'setLaunchDraft' ? this.world.setLaunchDraft(plain) : this.world.launchMission(plain);
      status = !why ? CommandStatus.OK : cmd.op.case === 'setLaunchDraft' ? CommandStatus.INVALID_ARGUMENT : CommandStatus.REFUSED;
      message = why ?? '';
    }
    else if (cmd.op.case === 'editorAction') {
      // What only KSP's editor does: checked as the server checks it, and
      // kept as the directive KSP would be sent (specs/topic-protocol.md §5.4).
      const { kind, arg, part } = cmd.op.value;
      const craft = this.world.craft;
      if (kind < EditorActionKind.TOOL || kind > EditorActionKind.DISCARD_HELD) {
        status = CommandStatus.INVALID_ARGUMENT;
        message = `there is no editor action ${kind}`;
      } else if ((kind === EditorActionKind.TOOL && arg > 3) || (kind === EditorActionKind.SYMMETRY && arg > 1)) {
        status = CommandStatus.INVALID_ARGUMENT;
        message = `${arg} is not an argument of the editor action`;
      } else if (!craft) {
        status = CommandStatus.UNAVAILABLE;
        message = 'the game is not in the editor';
      } else if (kind === EditorActionKind.LAUNCH && craft.problem()) {
        status = CommandStatus.REFUSED;
        message = `the craft cannot be launched: ${craft.problem()}`;
      } else if (kind === EditorActionKind.PICK_PART && !MOCK_CATALOG.parts.some((p) => p.name === part)) {
        status = CommandStatus.INVALID_ARGUMENT;
        message = `${part} is not a part that can be picked up`;
      } else {
        const done: { kind: number; arg: number; part?: string } = { kind, arg: kind === EditorActionKind.TOOL || kind === EditorActionKind.SYMMETRY ? arg : 0 };
        if (kind === EditorActionKind.PICK_PART) done.part = part;
        this.world.editorActions.push(done);
        status = CommandStatus.OK;
        message = '';
      }
    }
    const changes = this.world.drain();
    this.publishToOthers(changes);
    this.send([
      ...this.framesFor(changes),
      { kind: { case: 'result', value: { id: cmd.id, status, message } } },
    ]);
  }

  private framesFor(changes: readonly Change[]): EventInit[] {
    const events: EventInit[] = [];
    for (const change of changes) {
      for (const [sub, topic] of this.subs) {
        const ev = this.frameFor(sub, topic, change);
        if (ev) events.push(ev);
      }
    }
    // A reset re-answers every subscription, clock first.
    if (changes.some((c) => c.kind === 'reset')) {
      events.sort((a, b) => Number(isClock(b)) - Number(isClock(a)));
    }
    return events;
  }

  private frameFor(sub: number, topic: TopicRef, change: Change): EventInit | undefined {
    switch (change.kind) {
      case 'reset':
        return this.snapshot(sub, topic);
      case 'clock':
        return topic.kind === TopicKind.CLOCK ? this.snapshot(sub, topic) : undefined;
      case 'session':
        return topic.kind === TopicKind.SESSION ? this.snapshot(sub, topic) : undefined;
      case 'vessels':
        // A vessel coming into or going out of existence answers the
        // subscriptions that were waiting on it or were watching it.
        if (
          topic.kind === TopicKind.VESSEL_STRUCTURE || topic.kind === TopicKind.VESSEL_TANKS ||
          topic.kind === TopicKind.VESSEL_POWER || topic.kind === TopicKind.VESSEL_STAGING ||
          topic.kind === TopicKind.VESSEL_CONTROL || topic.kind === TopicKind.VESSEL_THERMAL
        ) {
          if (change.upserted.includes(topic.id)) return this.snapshot(sub, topic);
          if (change.removed.includes(topic.id)) return absent(sub, AbsentReason.DESTROYED);
          return undefined;
        }
        if (topic.kind !== TopicKind.VESSELS) return undefined;
        return data(sub, true, {
          case: 'vessels',
          value: {
            vessels: change.upserted.map((id) => summary(this.world.vessels.get(id)!)),
            removed: change.removed,
          },
        });
      // A launch being set up is worked out again whenever what it names
      // may have changed: the open document or the craft files.
      case 'craft':
        return topic.kind === TopicKind.EDITOR_CRAFT || (topic.kind === TopicKind.LAUNCH_SETUP && this.world.launchDraft)
          ? this.snapshot(sub, topic) : undefined;
      case 'craft-files':
        return topic.kind === TopicKind.CRAFT_FILES || (topic.kind === TopicKind.LAUNCH_SETUP && this.world.launchDraft)
          ? this.snapshot(sub, topic) : undefined;
      case 'launch-setup':
        return topic.kind === TopicKind.LAUNCH_SETUP ? this.snapshot(sub, topic) : undefined;
      case 'structure':
        // A change of structure is a change of staging too.
        return (topic.kind === TopicKind.VESSEL_STRUCTURE || topic.kind === TopicKind.VESSEL_STAGING) && topic.id === change.vessel
          ? this.snapshot(sub, topic)
          : undefined;
      case 'staging':
        return topic.kind === TopicKind.VESSEL_STAGING && topic.id === change.vessel
          ? this.snapshot(sub, topic)
          : undefined;
      case 'thermal':
        return topic.kind === TopicKind.VESSEL_THERMAL && topic.id === change.vessel
          ? this.snapshot(sub, topic)
          : undefined;
      case 'control':
        return topic.kind === TopicKind.VESSEL_CONTROL && topic.id === change.vessel
          ? this.snapshot(sub, topic)
          : undefined;
      case 'tanks': {
        if (topic.kind !== TopicKind.VESSEL_TANKS || topic.id !== change.vessel) return undefined;
        const vessel = this.world.vessels.get(change.vessel);
        if (!vessel) return undefined;
        return data(sub, true, {
          case: 'tanks',
          value: {
            parts: vessel.parts.filter((p) => change.parts.includes(p.id)).map((p) => partTanks(this.world, p)),
            removed: change.removed,
          },
        });
      }
      case 'power': {
        // Keyed by part; `bus` in every frame, delta or not.
        if (topic.kind !== TopicKind.VESSEL_POWER || topic.id !== change.vessel) return undefined;
        const vessel = this.world.vessels.get(change.vessel);
        const bus = this.world.bus(change.vessel);
        if (!vessel || !bus) return undefined;
        const b = bus.bus();
        return data(sub, true, {
          case: 'power',
          value: {
            parts: vessel.parts.filter((p) => change.parts.includes(p.id)).map((p) => bus.entry(p)),
            removed: change.removed,
            bus: b ? { capacity: b.capacity, gauge: b.gauge } : undefined,
          },
        });
      }
    }
  }

  private snapshot(sub: number, topic: TopicRef): EventInit {
    const w = this.world;
    switch (topic.kind) {
      case TopicKind.CLOCK:
        return data(sub, false, {
          case: 'clock',
          value: { ut: w.ut, rate: w.rate, paused: w.paused, serverTime: this.worldTime(), epoch: w.epoch },
        });
      case TopicKind.SESSION:
        return data(sub, false, {
          case: 'session',
          value: { scene: Scene.FLIGHT, activeVessel: w.activeVessel },
        });
      case TopicKind.VESSELS:
        return data(sub, false, {
          case: 'vessels',
          value: { vessels: [...w.vessels.values()].map(summary) },
        });
      case TopicKind.VESSEL_STRUCTURE:
      case TopicKind.VESSEL_TANKS: {
        const vessel = w.vessels.get(topic.id);
        if (!vessel) return absent(sub);
        return topic.kind === TopicKind.VESSEL_STRUCTURE
          ? data(sub, false, {
              case: 'structure',
              value: {
                vessel: vessel.id,
                name: vessel.name,
                revision: BigInt(vessel.revision),
                parts: vessel.parts.map((p) => ({ id: p.id, parent: p.parent, name: p.name, title: p.title })),
              },
            })
          : data(sub, false, {
              case: 'tanks',
              value: { parts: vessel.parts.filter((p) => p.tanks.length).map((p) => partTanks(w, p)) },
            });
      }
      case TopicKind.VESSEL_STAGING: {
        const vessel = w.vessels.get(topic.id);
        return vessel ? data(sub, false, { case: 'staging', value: vessel.staging.payload(vessel.id) }) : absent(sub);
      }
      case TopicKind.VESSEL_CONTROL: {
        const c = w.controlOf(topic.id);
        return c
          ? data(sub, false, {
              case: 'control',
              value: { vessel: topic.id, sas: c.sas, rcs: c.rcs, inControl: true, controlPoint: 0 },
            })
          : absent(sub);
      }
      case TopicKind.VESSEL_THERMAL:
        return w.thermal && topic.id === 1 && w.vessels.has(1)
          ? data(sub, false, { case: 'thermal', value: w.thermal.payload(1) })
          : absent(sub);
      case TopicKind.VESSEL_POWER: {
        const power = w.powerPayload(topic.id);
        return power ? data(sub, false, { case: 'power', value: power }) : absent(sub);
      }
      case TopicKind.CATALOG:
        return w.serveCatalog ? data(sub, false, { case: 'catalog', value: MOCK_CATALOG }) : absent(sub);
      case TopicKind.CRAFT_FILES:
        return data(sub, false, { case: 'craftFiles', value: w.craftFilesPayload() });
      case TopicKind.LAUNCH_SETUP: {
        const setup = w.launchSetupPayload();
        return setup ? data(sub, false, { case: 'launchSetup', value: setup }) : absent(sub);
      }
      case TopicKind.EDITOR_CRAFT:
        // Never a delta: the whole document, every time.
        return w.craft ? data(sub, false, { case: 'editorCraft', value: w.craft.payload() }) : absent(sub);
      default:
        return absent(sub);
    }
  }

  private send(events: EventInit[]): void {
    if (!events.length) return;
    this.out(toBinary(ServerMessageSchema, create(ServerMessageSchema, { events })));
  }
}

function isClock(ev: EventInit): boolean {
  return ev.kind?.case === 'data' && ev.kind.value.payload?.case === 'clock';
}

function data(sub: number, delta: boolean, payload: PayloadInit): EventInit {
  return { kind: { case: 'data', value: { sub, delta, payload } } };
}

function absent(sub: number, reason = AbsentReason.UNKNOWN): EventInit {
  return { kind: { case: 'absent', value: { sub, reason } } };
}

function summary(v: MockVessel) {
  return { id: v.id, name: v.name };
}

function partTanks(world: MockWorld, p: MockPart) {
  return {
    part: p.id,
    tanks: p.tanks.map((s) => ({
      ...(s.coolingMaxStage > 0
        ? (() => {
            const c = world.coolerOf(p, s);
            return { coolerPower: c.power, coolerRatedPower: c.rated, coolerHeat: c.heat };
          })()
        : {}),
      index: s.index,
      resource: s.resource,
      amount: { ut: s.ut, value: s.value, rate: s.rate, min: 0, max: s.capacity },
      capacity: s.capacity,
      tier: s.tier,
      coolingStage: s.coolingStage,
      coolingMaxStage: s.coolingMaxStage,
      boiloffRate: s.value > 0 && s.rate < 0
        ? (s.coolingStage === 0 ? s.boiloff : s.coolingStage === 1 ? s.boiloff / 4 : 0)
        : 0,
    })),
  };
}
