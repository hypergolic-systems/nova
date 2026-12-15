// The duration format the power section's times to empty and full use:
// the Kerbin calendar (6-hour day, 426-day year), never more than two units.

import { describe, expect, it } from 'vitest';
import { DAY_S, YEAR_S, fmtEta, fmtMass, fmtQty } from './format';

describe('fmtEta', () => {
  it('writes seconds, minutes, hours, days and years, two units at most', () => {
    expect(fmtEta(42)).toBe('42s');
    expect(fmtEta(4 * 60 + 12)).toBe('4m 12s');
    expect(fmtEta(2 * 3600 + 4 * 60 + 59)).toBe('2h 04m');
    expect(fmtEta(3 * DAY_S + 2 * 3600)).toBe('3d 2h');
    expect(fmtEta(YEAR_S + 204 * DAY_S)).toBe('1y 204d');
  });

  it('counts in Kerbin days: six hours is a day', () => {
    expect(fmtEta(6 * 3600 - 1)).toBe('5h 59m');
    expect(fmtEta(6 * 3600)).toBe('1d 0h');
  });

  it('a negative duration is zero, and an unknown one a dash', () => {
    expect(fmtEta(-5)).toBe('0s');
    expect(fmtEta(Infinity)).toBe('—');
    expect(fmtEta(NaN)).toBe('—');
  });
});

describe('fmtQty and fmtMass', () => {
  it('scale to an SI prefix, and mass to tonnes', () => {
    expect(fmtQty(360_000, 'J')).toEqual({ text: '360', unit: 'kJ' });
    expect(fmtQty(1500, 'kg')).toEqual({ text: '1.50', unit: 't' });
    expect(fmtMass(350)).toBe('350 kg');
    expect(fmtMass(1390)).toBe('1.39 t');
  });
});
