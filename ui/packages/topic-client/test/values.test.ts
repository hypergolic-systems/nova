import { describe, expect, it } from 'vitest';
import { rampEndUt, rampRate, sampleApproach, sampleRamp } from '../src/core';

describe('sampleRamp', () => {
  const draining = { ut: 100, value: 50, rate: -2, min: 0, max: 80 };

  it('is value + rate * elapsed UT', () => {
    expect(sampleRamp(draining, 100)).toBe(50);
    expect(sampleRamp(draining, 110)).toBe(30);
  });

  it('never leaves its bounds, however far it is extrapolated', () => {
    for (const ut of [100, 124.9, 125, 126, 1e9]) {
      const v = sampleRamp(draining, ut);
      expect(v).toBeGreaterThanOrEqual(0);
      expect(v).toBeLessThanOrEqual(80);
    }
    expect(sampleRamp(draining, 1e9)).toBe(0);
    expect(sampleRamp({ ...draining, rate: 3 }, 1e9)).toBe(80);
  });

  it('does not clamp to a bound that was not sent', () => {
    expect(sampleRamp({ ut: 0, value: 0, rate: -1 }, 10)).toBe(-10);
  });

  it('does not extrapolate backwards: before its UT it is its value', () => {
    expect(sampleRamp(draining, 90)).toBe(50);
  });

  it('is its value while the clock is unknown', () => {
    expect(sampleRamp(draining, NaN)).toBe(50);
  });

  it('reports a zero rate once pinned at a bound, and when that happens', () => {
    expect(rampRate(draining, 110)).toBe(-2);
    expect(rampRate(draining, 125)).toBe(0);
    expect(rampEndUt(draining)).toBe(125);
    expect(rampEndUt({ ...draining, rate: 0 })).toBe(Infinity);
  });
});

describe('sampleApproach', () => {
  const cooling = { ut: 0, value: 400, target: 300, tau: 10 };

  it('starts at value and converges on target', () => {
    expect(sampleApproach(cooling, 0)).toBe(400);
    expect(sampleApproach(cooling, 10)).toBeCloseTo(300 + 100 / Math.E, 9);
    expect(sampleApproach(cooling, 1e6)).toBeCloseTo(300, 9);
  });

  it('moves monotonically towards the target', () => {
    let prev = sampleApproach(cooling, 0);
    for (let ut = 1; ut < 100; ut++) {
      const v = sampleApproach(cooling, ut);
      expect(v).toBeLessThan(prev);
      expect(v).toBeGreaterThan(300);
      prev = v;
    }
  });

  it('is constant for a non-positive time constant, and before its UT', () => {
    expect(sampleApproach({ ...cooling, tau: 0 }, 50)).toBe(400);
    expect(sampleApproach(cooling, -5)).toBe(400);
  });
});
