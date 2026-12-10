// The orbit topic's closed forms (src/core/orbit.ts): what a view computes
// between frames.

import { describe, expect, it } from 'vitest';
import { nextOccurrence, orbitState, patchAt, trajectoryState, upcomingEvents } from '../src/core/orbit';

const MU = 3.5316e12;
const circular = (a: number) => ({
  semiMajorAxis: a, eccentricity: 0, inclination: 0, lan: 0, argumentOfPeriapsis: 0, meanAnomalyAtEpoch: 0, epoch: 0,
});
const norm = (v: readonly number[]) => Math.hypot(v[0], v[1], v[2]);

describe('orbitState', () => {
  it('a circular orbit goes round at n·t and sqrt(mu/r), a year on as at the start', () => {
    const r = 700_000;
    const n = Math.sqrt(MU / r ** 3);
    for (const ut of [0, 1, 1900, 9_203_545]) {
      const s = orbitState(MU, circular(r), ut)!;
      expect(s.position[0]).toBeCloseTo(r * Math.cos(n * ut), 3);
      expect(s.position[1]).toBeCloseTo(r * Math.sin(n * ut), 3);
      expect(s.position[2]).toBeCloseTo(0, 6);
      expect(norm(s.velocity)).toBeCloseTo(Math.sqrt(MU / r), 9);
      expect(s.radius).toBeCloseTo(r, 6);
    }
  });

  it('conserves energy and angular momentum on an inclined ellipse and on a hyperbola', () => {
    const ellipse = { semiMajorAxis: 1_100_000, eccentricity: 0.35, inclination: 0.6, lan: 1.2, argumentOfPeriapsis: 2.3, meanAnomalyAtEpoch: 0.4, epoch: 5000 };
    const hyperbola = { semiMajorAxis: -900_000, eccentricity: 1.8, inclination: 0.2, lan: 0.3, argumentOfPeriapsis: 1.0, meanAnomalyAtEpoch: -2.0, epoch: 100 };
    for (const el of [ellipse, hyperbola]) {
      const energy = -MU / (2 * el.semiMajorAxis);
      const h = Math.sqrt(MU * el.semiMajorAxis * (1 - el.eccentricity ** 2));
      for (const ut of [el.epoch, el.epoch + 777, el.epoch + 123_456]) {
        const s = orbitState(MU, el, ut)!;
        const [x, y, z] = s.position;
        const [vx, vy, vz] = s.velocity;
        expect(norm(s.velocity) ** 2 / 2 - MU / norm(s.position)).toBeCloseTo(energy, 3);
        expect(norm([y * vz - z * vy, z * vx - x * vz, x * vy - y * vx])).toBeCloseTo(h, -1);
        expect(norm(s.position)).toBeCloseTo(s.radius, 3);
      }
    }
    // Periapsis of the ellipse: at mean anomaly zero, at a(1 - e).
    const atPe = orbitState(MU, { ...ellipse, meanAnomalyAtEpoch: 0 }, ellipse.epoch)!;
    expect(atPe.radius).toBeCloseTo(1_100_000 * 0.65, 3);
  });

  it('has no state for elements that are not an orbit', () => {
    expect(orbitState(MU, { ...circular(7e5), eccentricity: 1 }, 0)).toBeUndefined();
    expect(orbitState(MU, { ...circular(7e5), eccentricity: 1.5 }, 0)).toBeUndefined();
    expect(orbitState(MU, circular(NaN), 0)).toBeUndefined();
    expect(orbitState(0, circular(7e5), 0)).toBeUndefined();
    expect(orbitState(MU, circular(7e5), NaN)).toBeUndefined();
  });
});

describe('patches', () => {
  const patches = [
    { body: 1, elements: circular(700_000), mu: MU, startUt: 0, endUt: 1000 },
    { body: 2, elements: circular(300_000), mu: 6.5138398e10, startUt: 1000, endUt: 5000 },
    { body: 1, elements: circular(900_000), mu: MU, startUt: 5000 },
  ];

  it('the vessel is on the last patch that has started', () => {
    expect(patchAt(patches, -5)!.body).toBe(1);
    expect(patchAt(patches, 999)!.startUt).toBe(0);
    expect(patchAt(patches, 1000)!.body).toBe(2);
    expect(patchAt(patches, 1e9)!.startUt).toBe(5000);
    expect(patchAt([], 0)).toBeUndefined();
  });

  it('and its state is that patch, about that patch\'s body', () => {
    expect(trajectoryState(patches, 500)!.body).toBe(1);
    const atMun = trajectoryState(patches, 2000)!;
    expect(atMun.body).toBe(2);
    expect(atMun.radius).toBeCloseTo(300_000, 6);
    expect(trajectoryState([], 0)).toBeUndefined();
  });
});

describe('events', () => {
  const periapsis = { kind: 1, ut: 100, body: 1, period: 2000, until: 9000 };
  const encounter = { kind: 4, ut: 9000, body: 2, period: 0 };

  it('an event that comes round again is stepped forward by its period, without a frame', () => {
    expect(nextOccurrence(periapsis, 0)).toBe(100);
    expect(nextOccurrence(periapsis, 100)).toBe(100);
    expect(nextOccurrence(periapsis, 101)).toBe(2100);
    expect(nextOccurrence(periapsis, 8000)).toBe(8100);
    expect(nextOccurrence(periapsis, 8200)).toBeUndefined(); // the patch ends first
    expect(nextOccurrence({ ...periapsis, until: undefined }, 1e9)).toBeGreaterThanOrEqual(1e9);
  });

  it('one that happens once is gone when it has passed', () => {
    expect(nextOccurrence(encounter, 8999)).toBe(9000);
    expect(nextOccurrence(encounter, 9001)).toBeUndefined();
  });

  it('upcoming events are in time order as of now', () => {
    const at = (ut: number) => upcomingEvents([encounter, periapsis], ut).map((e) => [e.event.kind, e.ut]);
    expect(at(0)).toEqual([[1, 100], [4, 9000]]);
    expect(at(8500)).toEqual([[4, 9000]]);
    expect(at(9500)).toEqual([]);
  });
});
