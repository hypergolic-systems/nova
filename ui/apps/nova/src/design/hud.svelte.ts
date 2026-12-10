// The HUD's view of the world: fleet, notices, which vessel the rack is
// showing, which notices the player has acknowledged, and a clock.
//
// There is one producer today, the fixture world installed by dev.ts. In
// the game nothing installs a world, `hud.world` stays null, and the
// views that need it do not render; the rack falls back to the sections
// fed by the mod's existing topics. When nova-server serves these topics,
// an adapter fills the same state and no view changes.
//
// Cost: one timer at 4 Hz advances `hud.ut`. Every interpolated number on
// screen derives from it, so text updates four times a second and nothing
// runs per frame. The timer stops while the page is hidden.

import type { CommandHandler, Fixture } from './fixtures';
import { findControl, sortNotices, type Notice, type VesselSummary, type World } from './model';

interface HudState {
  world: World | null;
  /** Simulation time, advanced at 4 Hz. */
  ut: number;
  /** UT seconds per real second. */
  rate: number;
  paused: boolean;
  /** Vessel shown in the rack. Null follows the active vessel. */
  selectedId: string | null;
  /** Notice ids the player has acknowledged. */
  acked: Record<string, true>;
  /** Fleet panel open. */
  watchOpen: boolean;
}

export const hud = $state<HudState>({
  world: null,
  ut: 0,
  rate: 1,
  paused: false,
  selectedId: null,
  acked: {},
  watchOpen: false,
});

let commands: Record<string, CommandHandler> = {};
let timer: ReturnType<typeof setInterval> | null = null;
let anchorReal = 0;
let anchorUt = 0;

const TICK_MS = 250;

function step(): void {
  if (hud.paused || document.hidden) {
    anchorReal = performance.now();
    anchorUt = hud.ut;
    return;
  }
  hud.ut = anchorUt + ((performance.now() - anchorReal) / 1000) * hud.rate;
}

export function installWorld(fixture: Fixture, opts: { rate?: number; watchOpen?: boolean; advance?: number } = {}): void {
  hud.world = fixture.world;
  commands = fixture.commands;
  hud.rate = opts.rate ?? 1;
  hud.ut = fixture.world.ut0 + (opts.advance ?? 0);
  hud.watchOpen = opts.watchOpen ?? false;
  anchorReal = performance.now();
  anchorUt = hud.ut;
  if (timer === null) timer = setInterval(step, TICK_MS);
}

export function setWarp(rate: number): void {
  step();
  anchorReal = performance.now();
  anchorUt = hud.ut;
  hud.rate = rate;
}

/** The vessel the rack shows: the selection, else the one being flown. */
export function shownVessel(): VesselSummary | undefined {
  const w = hud.world;
  if (!w) return undefined;
  return w.vessels[hud.selectedId ?? w.activeId] ?? w.vessels[w.activeId];
}

export function isRemote(): boolean {
  const w = hud.world;
  return !!w && hud.selectedId !== null && hud.selectedId !== w.activeId;
}

export function selectVessel(id: string | null): void {
  hud.selectedId = id !== null && id === hud.world?.activeId ? null : id;
}

/** In the game this is a server command; KSP switches vessel on the result. */
export function flyVessel(id: string): void {
  if (!hud.world) return;
  hud.world.activeId = id;
  hud.selectedId = null;
}

// A server retires a forecast when its time comes (the eclipse has begun;
// it is no longer a forecast). The fixture world does not, so events that
// carry no consequence are dropped here half a minute after they pass.
// Forecasts with lead times stay: a battery that was going to be empty is
// now empty, and that is still the player's problem.
function live(n: Notice): boolean {
  if (n.ut === null || n.ut > hud.ut - 30) return true;
  return n.cautionLead !== undefined || n.warningLead !== undefined;
}

export function noticesFor(vesselId: string): Notice[] {
  return sortNotices(hud.world?.notices.filter((n) => n.vesselId === vesselId && live(n)) ?? [], hud.ut);
}

export function allNotices(): Notice[] {
  return sortNotices(hud.world?.notices.filter(live) ?? [], hud.ut);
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
  }, 450);
}
