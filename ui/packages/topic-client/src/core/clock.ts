// The simulation clock as the UI sees it (specs/topic-protocol.md §6.1).
//
// The server states "UT was `ut` at server time `serverTime`, advancing at
// `rate` unless paused". The client knows the offset between the server's
// monotonic clock and its own (estimated from Welcome and Pong), and
// extrapolates. No timers here: `ut()` is a pure read of the local clock.

export interface ClockFrame {
  readonly ut: number;
  readonly rate: number;
  readonly paused: boolean;
  readonly serverTime: number;
  readonly epoch: number;
}

export class SimClock {
  private frame: ClockFrame | undefined;
  private offsetSec = 0;
  private frozenUt: number | undefined;
  private readonly listeners = new Set<() => void>();

  /** `now` returns local monotonic seconds (performance.now() / 1000). */
  constructor(private readonly now: () => number) {}

  /** False until the first Clock frame of the first connection. */
  get known(): boolean {
    return this.frame !== undefined;
  }

  /** Timeline epoch of the last Clock frame, or undefined. */
  get epoch(): number | undefined {
    return this.frame?.epoch;
  }

  /** Warp rate as stated by the server (UT seconds per real second). */
  get rate(): number {
    return this.frame?.rate ?? 0;
  }

  get paused(): boolean {
    return this.frame?.paused ?? false;
  }

  /** True while the connection is down and UT is being held. */
  get frozen(): boolean {
    return this.frozenUt !== undefined;
  }

  /** True when `ut()` is currently advancing. */
  get running(): boolean {
    const f = this.frame;
    return f !== undefined && this.frozenUt === undefined && !f.paused && f.rate !== 0;
  }

  /** server_now - local_now, seconds. */
  get offset(): number {
    return this.offsetSec;
  }

  /** Current universal time. NaN until the clock is known. */
  ut(localNow: number = this.now()): number {
    if (this.frozenUt !== undefined) return this.frozenUt;
    const f = this.frame;
    if (!f) return NaN;
    if (f.paused) return f.ut;
    const dt = localNow + this.offsetSec - f.serverTime;
    return f.ut + f.rate * (dt > 0 ? dt : 0);
  }

  /** Apply a Clock frame. Returns true if the epoch changed. */
  apply(next: ClockFrame): boolean {
    const prev = this.frame;
    this.frame = next;
    this.frozenUt = undefined;
    this.emit();
    return prev !== undefined && prev.epoch !== next.epoch;
  }

  setOffset(offsetSec: number): void {
    if (offsetSec === this.offsetSec) return;
    this.offsetSec = offsetSec;
    this.emit();
  }

  /** Hold UT at its current value until the next Clock frame. */
  freeze(): void {
    if (!this.frame || this.frozenUt !== undefined) return;
    this.frozenUt = this.ut();
    this.emit();
  }

  /** Called when rate, paused, epoch, offset or frozen may have changed. */
  onChange(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private emit(): void {
    for (const fn of [...this.listeners]) fn();
  }
}
