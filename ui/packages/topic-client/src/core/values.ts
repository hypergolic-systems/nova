// Closed-form evaluation of time-varying values (specs/topic-protocol.md §6).
// Pure functions of (frame, universal time): nothing here keeps state, so a
// view can sample the same frame at any UT, in any order.

/** Structural subset of the generated `Ramp` message. */
export interface RampLike {
  readonly ut: number;
  readonly value: number;
  readonly rate: number;
  readonly min?: number;
  readonly max?: number;
}

/** Structural subset of the generated `Approach` message. */
export interface ApproachLike {
  readonly ut: number;
  readonly value: number;
  readonly target: number;
  readonly tau: number;
}

// Elapsed UT since the frame's reference time. Never negative: a frame is
// not extrapolated backwards, because its rate did not apply before `ut`.
// A non-finite `ut` (the clock is not known yet) samples the frame's own
// value.
function elapsed(frameUt: number, ut: number): number {
  const dt = ut - frameUt;
  return dt > 0 && Number.isFinite(dt) ? dt : 0;
}

/** v(t) = clamp(value + rate * max(0, t - ut), min, max). */
export function sampleRamp(r: RampLike, ut: number): number {
  let v = r.value + r.rate * elapsed(r.ut, ut);
  if (r.min !== undefined && v < r.min) v = r.min;
  if (r.max !== undefined && v > r.max) v = r.max;
  return v;
}

/**
 * The rate actually in effect at `ut`: the frame's rate, or 0 once the value
 * is pinned at a bound. (The server sends a new frame at that instant; this
 * only covers the gap until it arrives.)
 */
export function rampRate(r: RampLike, ut: number): number {
  const raw = r.value + r.rate * elapsed(r.ut, ut);
  if (r.rate < 0 && r.min !== undefined && raw <= r.min) return 0;
  if (r.rate > 0 && r.max !== undefined && raw >= r.max) return 0;
  return r.rate;
}

/**
 * UT at which the ramp reaches its bound in the direction of travel, or
 * +Infinity if it never does.
 */
export function rampEndUt(r: RampLike): number {
  if (r.rate < 0 && r.min !== undefined) return r.ut + Math.max(0, (r.value - r.min) / -r.rate);
  if (r.rate > 0 && r.max !== undefined) return r.ut + Math.max(0, (r.max - r.value) / r.rate);
  return Infinity;
}

/** v(t) = target + (value - target) * exp(-max(0, t - ut) / tau). */
export function sampleApproach(a: ApproachLike, ut: number): number {
  if (!(a.tau > 0)) return a.value;
  return a.target + (a.value - a.target) * Math.exp(-elapsed(a.ut, ut) / a.tau);
}
