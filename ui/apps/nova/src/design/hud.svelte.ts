// The UI's view of the world: fleet, notices, which vessel the rack is
// showing, which notices the player has acknowledged, the state of time
// warp, and a clock.
//
// Two producers fill it:
//   fixture   dev.ts installs a world from ./fixtures.ts. This file then
//             also plays the server: it advances UT, runs warp and its
//             stops, and answers commands after a delay.
//   server    ./server-world.svelte.ts mirrors nova-server's topics into
//             the same state. Commands go to the server; the ones it does
//             not take yet are refused here with a message saying so.
// No view knows which is in use.
//
// Cost: in fixture mode one timer at 4 Hz advances `hud.ut`. Every
// interpolated number on screen derives from it, so text updates four
// times a second and nothing runs per frame. The timer idles while the
// page is hidden.

import type { CommandHandler, Fixture } from './fixtures';
import { buildRows, isLive, type FleetRow } from './fleet';
import {
  DEFAULT_STOP_RULES,
  findControl,
  nextStop,
  sortNotices,
  type FleetCommand,
  type Notice,
  type StopRules,
  type StopWhy,
  type VesselSummary,
  type WarpState,
  type World,
} from './model';

/** KSP's on-rails ladder. */
export const RAILS_LADDER = [1, 5, 10, 50, 100, 1_000, 10_000, 100_000];

interface HudState {
  world: World | null;
  source: 'fixture' | 'server';
  /** Simulation time. */
  ut: number;
  /** UT seconds per real second. */
  rate: number;
  paused: boolean;
  /** Vessel shown in the rack. Null follows the active vessel. */
  selectedId: string | null;
  /** Notice ids the player has acknowledged. */
  acked: Record<string, true>;
  /** Fleet panel open (flight). The tracking station's is always open. */
  watchOpen: boolean;
  warp: WarpState;
  /** Fleet commands awaiting a result, by `commandKey`. */
  pending: Record<string, true>;
  /** The last command the server refused, until the next one is sent. */
  refusal: { key: string; message: string } | null;
  /** Commands the current source cannot carry out, with the reason. A
   *  view disables the control and shows the reason as its tooltip. */
  unavailable: Partial<Record<FleetCommand['op'], string>>;
}

function freshWarp(): WarpState {
  return { ladder: RAILS_LADDER, targetUt: null, targetNoticeId: null, rules: { ...DEFAULT_STOP_RULES }, stoppedBy: null };
}

export const hud = $state<HudState>({
  world: null,
  source: 'fixture',
  ut: 0,
  rate: 1,
  paused: false,
  selectedId: null,
  acked: {},
  watchOpen: false,
  warp: freshWarp(),
  pending: {},
  refusal: null,
  unavailable: {},
});

let commands: Record<string, CommandHandler> = {};
let timer: ReturnType<typeof setInterval> | null = null;
let anchorReal = 0;
let anchorUt = 0;
/** Server mode: where fleet commands go. */
let transport: ((cmd: FleetCommand) => Promise<void>) | null = null;

const TICK_MS = 250;
/** Fixture mode: how long a command takes to be answered. */
const ANSWER_MS = 450;

function reanchor(): void {
  anchorReal = performance.now();
  anchorUt = hud.ut;
}

/** The notice warp would stop for next, by the rules in force. */
export function upcomingStop(): { notice: Notice; ut: number; why: StopWhy } | null {
  const w = hud.world;
  if (!w) return null;
  return nextStop(w.notices, hud.ut, hud.warp.rules);
}

/** Warp-to picks the highest rate that still leaves a moment at each
 *  step, so the approach reads as a deceleration and not a jump. */
function rateFor(remaining: number): number {
  let best = 1;
  for (const r of hud.warp.ladder) if (remaining / r >= 1.5) best = r;
  return best;
}

function step(): void {
  if (hud.source !== 'fixture') return;
  if (hud.paused || document.hidden) {
    reanchor();
    return;
  }
  let next = anchorUt + ((performance.now() - anchorReal) / 1000) * hud.rate;
  const warp = hud.warp;
  if (hud.rate > 1 || warp.targetUt !== null) {
    // What a server does: never let warp carry UT past a point where the
    // player is wanted. Land exactly on it and drop to 1x.
    const stop = upcomingStop();
    const target = warp.targetUt;
    const stopFirst = stop !== null && (target === null || stop.ut <= target);
    const limit = stopFirst ? stop!.ut : target;
    if (limit !== null && next >= limit) {
      hud.ut = limit;
      hud.rate = 1;
      warp.stoppedBy = stopFirst
        ? { noticeId: stop!.notice.id, ut: limit, why: stop!.why }
        : warp.targetNoticeId
          ? { noticeId: warp.targetNoticeId, ut: limit, why: 'target' }
          : null;
      warp.targetUt = null;
      warp.targetNoticeId = null;
      reanchor();
      return;
    }
    if (target !== null && limit !== null) {
      const r = rateFor(limit - next);
      if (r !== hud.rate) {
        hud.ut = next;
        hud.rate = r;
        reanchor();
        return;
      }
    }
  }
  hud.ut = next;
}

export function installWorld(fixture: Fixture, opts: { rate?: number; watchOpen?: boolean; advance?: number } = {}): void {
  hud.source = 'fixture';
  hud.world = fixture.world;
  commands = fixture.commands;
  hud.rate = opts.rate ?? 1;
  hud.ut = fixture.world.ut0 + (opts.advance ?? 0);
  hud.watchOpen = opts.watchOpen ?? false;
  hud.warp = freshWarp();
  hud.unavailable = {};
  reanchor();
  if (timer === null) timer = setInterval(step, TICK_MS);
}

/** Server mode: the adapter owns world, ut, rate and paused from here on. */
export function attachServer(
  send: (cmd: FleetCommand) => Promise<void>,
  unavailable: HudState['unavailable'],
): void {
  hud.source = 'server';
  transport = send;
  hud.unavailable = unavailable;
  hud.warp = freshWarp();
}

/** Manual warp. Fixture stand-in for the `setWarp` command. */
export function setWarp(rate: number): void {
  step();
  hud.rate = rate;
  hud.warp.targetUt = null;
  hud.warp.targetNoticeId = null;
  if (rate > 1) hud.warp.stoppedBy = null;
  reanchor();
}

/** The vessel the rack shows: the selection, else the one being flown. */
export function shownVessel(): VesselSummary | undefined {
  const w = hud.world;
  if (!w) return undefined;
  return w.vessels[hud.selectedId ?? w.activeId] ?? w.vessels[w.activeId];
}

export function isRemote(): boolean {
  const w = hud.world;
  return !!w && w.activeId !== '' && hud.selectedId !== null && hud.selectedId !== w.activeId;
}

export function selectVessel(id: string | null): void {
  hud.selectedId = id !== null && id === hud.world?.activeId ? null : id;
}

/** Flight: fly another vessel. */
export function flyVessel(id: string): void {
  sendFleet({ op: 'fly', vessel: id }).catch(() => {});
}

export function noticesFor(vesselId: string): Notice[] {
  return sortNotices(hud.world?.notices.filter((n) => n.vesselId === vesselId && isLive(n, hud.ut)) ?? [], hud.ut);
}

export function allNotices(): Notice[] {
  return sortNotices(hud.world?.notices.filter((n) => isLive(n, hud.ut)) ?? [], hud.ut);
}

/** The fleet as rows, most urgent first. */
export function fleetRows(): FleetRow[] {
  return hud.world ? buildRows(hud.world, hud.ut) : [];
}

export function acknowledge(id: string): void {
  hud.acked[id] = true;
}

/**
 * Send a player control. The control shows as pending until the world
 * changes under it, the same contract a server command has: the view
 * never flips state on the click.
 */
export function sendControl(vesselId: string, controlId: string): void {
  const v = hud.world?.vessels[vesselId];
  if (!v) return;
  const control = findControl(v, controlId);
  if (!control || control.pending) return;
  control.pending = true;
  setTimeout(() => {
    step();
    control.pending = false;
    const handler = commands[`${vesselId}:${controlId}`];
    if (handler && hud.world) handler(hud.world, hud.ut);
    else if (control.on !== undefined) control.on = !control.on;
  }, ANSWER_MS);
}

// --- fleet commands ---------------------------------------------------

/** One key per thing a command acts on, so a view can ask "is my button
 *  waiting?" and "was my button refused?". */
export function commandKey(cmd: Pick<FleetCommand, 'op'> & { vessel?: string; notice?: string }): string {
  return `${cmd.op}:${cmd.vessel ?? cmd.notice ?? ''}`;
}

/** What the fixture world says to a command: null applies it. */
function fixtureRefusal(cmd: FleetCommand, w: World): string | null {
  if (cmd.op === 'recover') {
    const v = w.vessels[cmd.vessel];
    if (!v?.recoverable) return `${v?.name ?? 'It'} is not on Kerbin's surface.`;
  }
  if (cmd.op === 'terminate') {
    const v = w.vessels[cmd.vessel];
    if (v && v.crew > 0) return `${v.crew} crew aboard. Bring them home or transfer them first.`;
  }
  if (cmd.op === 'rename' && cmd.name.trim() === '') return 'A vessel needs a name.';
  return null;
}

function removeVessel(w: World, id: string): void {
  delete w.vessels[id];
  w.notices = w.notices.filter((n) => n.vesselId !== id);
  if (hud.selectedId === id) hud.selectedId = null;
}

function applyFixture(cmd: FleetCommand, w: World): void {
  switch (cmd.op) {
    case 'fly':
      // In the game the server switches vessel and changes scene to
      // flight; this page has no other scene to go to.
      w.activeId = cmd.vessel;
      hud.selectedId = null;
      break;
    case 'rename':
      w.vessels[cmd.vessel].name = cmd.name.trim();
      break;
    case 'recover':
    case 'terminate':
      removeVessel(w, cmd.vessel);
      break;
    case 'setAlarm': {
      const n = w.notices.find((x) => x.id === cmd.notice);
      if (n) n.alarm = cmd.on;
      break;
    }
    case 'addAlarm':
      w.notices.push({ id: `alarm/${cmd.ut}`, vesselId: cmd.vessel, subsystem: 'com', title: cmd.title, kind: 'alarm', ut: cmd.ut });
      break;
    case 'setWarp':
      if (cmd.rate === 0) {
        step();
        hud.paused = true;
      } else {
        hud.paused = false;
        setWarp(cmd.rate);
      }
      break;
    case 'warpTo':
      step();
      hud.paused = false;
      hud.warp.targetUt = cmd.ut;
      hud.warp.targetNoticeId = cmd.notice ?? null;
      hud.warp.stoppedBy = null;
      reanchor();
      break;
    case 'warpToNextStop': {
      const stop = upcomingStop();
      if (!stop) break;
      step();
      hud.paused = false;
      // Aim past the stop: the stop rule, not the target, ends the warp,
      // so the reason shown is the notice's own.
      hud.warp.targetUt = stop.ut + 1;
      hud.warp.targetNoticeId = stop.notice.id;
      hud.warp.stoppedBy = null;
      reanchor();
      break;
    }
    case 'stopWarp':
      setWarp(1);
      break;
    case 'setStopRules':
      hud.warp.rules = { ...cmd.rules };
      break;
    case 'requestScene':
      break;
  }
}

/**
 * Send a fleet command. Resolves when applied; rejects, with
 * `hud.refusal` set, when refused. The view never changes state on the
 * click: the button is pending until the answer, and the world changes
 * only if the answer is yes.
 */
export function sendFleet(cmd: FleetCommand): Promise<void> {
  const key = commandKey(cmd);
  if (hud.pending[key]) return Promise.resolve();
  const blocked = hud.unavailable[cmd.op];
  if (blocked) {
    hud.refusal = { key, message: blocked };
    return Promise.reject(new Error(blocked));
  }
  hud.refusal = null;
  hud.pending[key] = true;
  const done = (): void => {
    delete hud.pending[key];
  };
  const refuse = (message: string): never => {
    done();
    hud.refusal = { key, message };
    throw new Error(message);
  };
  if (hud.source === 'server' && transport) {
    return transport(cmd).then(done, (err: unknown) => refuse(err instanceof Error ? err.message : String(err)));
  }
  // Time controls answer at once: a pause that takes half a second to
  // land is a different control.
  const instant = cmd.op === 'setWarp' || cmd.op === 'stopWarp' || cmd.op === 'warpTo' || cmd.op === 'warpToNextStop' || cmd.op === 'setStopRules';
  return new Promise<void>((resolve) => setTimeout(resolve, instant ? 0 : ANSWER_MS)).then(() => {
    const w = hud.world;
    if (!w) return refuse('No world.');
    const no = fixtureRefusal(cmd, w);
    if (no) return refuse(no);
    step();
    applyFixture(cmd, w);
    done();
  });
}

export function setStopRule(rule: keyof StopRules, on: boolean): void {
  void sendFleet({ op: 'setStopRules', rules: { ...hud.warp.rules, [rule]: on } }).catch(() => {});
}
