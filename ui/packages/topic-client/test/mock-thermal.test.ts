// The mock topic server's coolant loop, held to the loop's rules as
// invariants (specs/design/thermal.md THERM-6 to THERM-8), so that a view
// looked at against it is looked at against figures that agree.

import { describe, expect, it } from 'vitest';
import { THERMAL_FIXTURES, THERMAL_PARTS } from '../mock/thermal';
import { MockWorld } from '../mock/world';

function world(name: string): MockWorld {
  const w = new MockWorld();
  w.setThermalFixture(name);
  return w;
}

function check(w: MockWorld): void {
  const t = w.thermal!.payload(1);
  const evaporated = t.evaporators.reduce((a, e) => a + e.cooling, 0);
  expect(t.made).toBeCloseTo(t.rejecting + evaporated - (t.coolant?.cold.rate ?? 0), 6);
  expect(t.rejecting).toBeLessThanOrEqual(t.capacity + 1e-9);
}

const warm = (w: MockWorld) => {
  const c = w.thermal!.payload(1).coolant!;
  return 1 - Math.max(0, Math.min(c.capacity, c.cold.value + c.cold.rate * (w.ut - c.cold.ut))) / c.capacity;
};

describe('the mock\'s coolant loop', () => {
  it.each(Object.keys(THERMAL_FIXTURES))('THERM-6: %s: heat made is rejected, evaporated or held, whatever is switched', (name) => {
    const w = world(name);
    for (let i = 0; i < 200; i++) {
      if (i % 60 === 20) w.setEvaporator([THERMAL_PARTS.evaporator], i % 120 === 20);
      w.advance(97);
      check(w);
    }
  });

  it('THERM-8: boiling cools warm coolant without a jump, and spends its ammonia', () => {
    const w = world('full');
    expect(w.setEvaporator([THERMAL_PARTS.evaporator], true).status).toBe('ok');
    let last = warm(w);
    for (let i = 0; i < 100; i++) {
      w.advance(1);
      expect(warm(w)).toBeLessThanOrEqual(last + 1e-9);
      expect(last - warm(w)).toBeLessThan(0.01);
      last = warm(w);
    }
    expect(last).toBeLessThan(0.8);
    expect(w.thermal!.tank().value).toBeLessThan(100);
  });

  it('THERM-8: a part that is not an evaporator is refused', () => {
    expect(world('warming').setEvaporator([THERMAL_PARTS.tank], true).status).toBe('unknown-target');
  });
});
