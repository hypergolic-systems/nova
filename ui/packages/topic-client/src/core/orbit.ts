// Closed-form evaluation of the VESSEL_ORBIT topic (specs/topic-protocol.md
// §6.6). Like values.ts, pure functions of (frame, universal time): a patch
// is exact between its start and its end, so a view computes where a vessel
// is, and when its next event comes, from the last frame and its own clock.
// The server sends a frame only when the trajectory changes.
//
// Conventions are the schema's (and KSP's): the reference plane is the XY
// plane of the body's inertial frame with +Z north; a hyperbola has a
// negative semi-major axis and its mean anomaly is e·sinh H − H.

/** Structural subset of the generated `Elements` message. */
export interface ElementsLike {
  readonly semiMajorAxis: number;
  readonly eccentricity: number;
  readonly inclination: number;
  readonly lan: number;
  readonly argumentOfPeriapsis: number;
  readonly meanAnomalyAtEpoch: number;
  readonly epoch: number;
}

/** Structural subset of the generated `OrbitPatch` message. */
export interface PatchLike {
  readonly body: number;
  readonly elements?: ElementsLike;
  readonly mu: number;
  readonly startUt: number;
  readonly endUt?: number;
}

/** Structural subset of the generated `OrbitEvent` message. */
export interface OrbitEventLike {
  readonly kind: number;
  readonly ut: number;
  readonly body: number;
  readonly period: number;
  readonly until?: number;
}

export type Vec3 = readonly [number, number, number];

export interface OrbitState {
  /** Metres from the body's centre, in its inertial frame. */
  readonly position: Vec3;
  /** Metres per second. */
  readonly velocity: Vec3;
  /** Distance from the body's centre, metres. */
  readonly radius: number;
}

function eccentricAnomaly(m: number, e: number): number {
  const tau = 2 * Math.PI;
  m = ((((m + Math.PI) % tau) + tau) % tau) - Math.PI;
  let lo = m >= 0 ? m : m - e;
  let hi = m >= 0 ? m + e : m;
  let x = e < 0.8 ? m : m + e * (m >= 0 ? 1 : -1) * 0.85;
  for (let i = 0; i < 64; i++) {
    const f = x - e * Math.sin(x) - m;
    if (f > 0) hi = x;
    else lo = x;
    let next = x - f / (1 - e * Math.cos(x));
    if (!(next > lo && next < hi)) next = 0.5 * (lo + hi);
    if (Math.abs(next - x) <= 1e-15 * (1 + Math.abs(x))) return next;
    x = next;
  }
  return x;
}

function hyperbolicAnomaly(m: number, e: number): number {
  const s = m < 0 ? -1 : 1;
  m = Math.abs(m);
  let x = Math.min(Math.asinh(m / (e - 1)), Math.max(Math.log((2 * m) / e + 1.8), 0) + 1);
  for (let i = 0; i < 128; i++) {
    const f = e * Math.sinh(x) - x - m;
    const next = Math.max(x - f / (e * Math.cosh(x) - 1), 0);
    if (Math.abs(next - x) <= 1e-15 * (1 + Math.abs(x))) return s * next;
    x = next;
  }
  return s * x;
}

/**
 * Where an orbit with these elements about a body of gravitational
 * parameter `mu` is at `ut`. Undefined if the elements are not an orbit.
 */
export function orbitState(mu: number, el: ElementsLike, ut: number): OrbitState | undefined {
  const a = el.semiMajorAxis;
  const e = el.eccentricity;
  if (!(mu > 0) || !Number.isFinite(a) || !(e >= 0) || !Number.isFinite(ut)) return undefined;
  const n = Math.sqrt(mu / Math.abs(a) ** 3);
  const m = el.meanAnomalyAtEpoch + n * (ut - el.epoch);
  let x: number, y: number, vx: number, vy: number, r: number;
  if (e < 1 && a > 0) {
    const ea = eccentricAnomaly(m, e);
    const s = Math.sin(ea), c = Math.cos(ea);
    const b = Math.sqrt(1 - e * e);
    r = a * (1 - e * c);
    const k = Math.sqrt(mu * a) / r;
    [x, y, vx, vy] = [a * (c - e), a * b * s, -k * s, k * b * c];
  } else if (e > 1 && a < 0) {
    const h = hyperbolicAnomaly(m, e);
    const s = Math.sinh(h), c = Math.cosh(h);
    const b = Math.sqrt(e * e - 1);
    r = a * (1 - e * c);
    const k = Math.sqrt(mu * -a) / r;
    [x, y, vx, vy] = [a * (c - e), -a * b * s, -k * s, k * b * c];
  } else {
    return undefined;
  }
  const sl = Math.sin(el.lan), cl = Math.cos(el.lan);
  const si = Math.sin(el.inclination), ci = Math.cos(el.inclination);
  const sw = Math.sin(el.argumentOfPeriapsis), cw = Math.cos(el.argumentOfPeriapsis);
  const p: Vec3 = [cl * cw - sl * sw * ci, sl * cw + cl * sw * ci, sw * si];
  const q: Vec3 = [-cl * sw - sl * cw * ci, -sl * sw + cl * cw * ci, cw * si];
  const at = (u: number, v: number): Vec3 => [p[0] * u + q[0] * v, p[1] * u + q[1] * v, p[2] * u + q[2] * v];
  return { position: at(x, y), velocity: at(vx, vy), radius: r };
}

/**
 * The patch a trajectory is on at `ut`: the last one that has started.
 * (The server drops a patch from the front when the vessel leaves it; this
 * covers the gap until that frame arrives.)
 */
export function patchAt<P extends PatchLike>(patches: readonly P[], ut: number): P | undefined {
  let current: P | undefined;
  for (const p of patches) {
    if (current === undefined || p.startUt <= ut) current = p;
  }
  return current;
}

/** Where a vessel on these patches is at `ut`, and about which body. */
export function trajectoryState(
  patches: readonly PatchLike[],
  ut: number,
): (OrbitState & { body: number }) | undefined {
  const patch = patchAt(patches, ut);
  if (!patch?.elements) return undefined;
  const state = orbitState(patch.mu, patch.elements, ut);
  return state && { ...state, body: patch.body };
}

/**
 * When an event next happens at or after `ut`: its own time, or for one
 * that comes round again (periapsis, apoapsis) the next of its recurrences.
 * Undefined once it is past for good.
 */
export function nextOccurrence(event: OrbitEventLike, ut: number): number | undefined {
  if (event.ut >= ut) return event.ut;
  if (!(event.period > 0)) return undefined;
  const next = event.ut + Math.ceil((ut - event.ut) / event.period) * event.period;
  return event.until !== undefined && next > event.until ? undefined : next;
}

/** The events still to come at `ut`, soonest first, each with its time. */
export function upcomingEvents<E extends OrbitEventLike>(
  events: readonly E[],
  ut: number,
): { event: E; ut: number }[] {
  const out: { event: E; ut: number }[] = [];
  for (const event of events) {
    const at = nextOccurrence(event, ut);
    if (at !== undefined) out.push({ event, ut: at });
  }
  return out.sort((a, b) => a.ut - b.ut);
}
