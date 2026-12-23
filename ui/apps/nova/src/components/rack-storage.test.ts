// The rack's section disposition as stored by older builds (Review Focus
// 5): `nova.rack.sections` may be missing, corrupt, or name sections that
// no longer exist (`staging`). Each leaves the defaults: Power open, the
// rest closed.

import { describe, expect, it } from 'vitest';
import { RACK_DEFAULTS, readRackSections } from './rack-storage';

const DEFAULTS = { system: false, power: true, thermal: false, prp: false, tank: false, science: false, crew: false, legs: false };

describe('the rack disposition read from storage', () => {
  it('opens Power and closes the rest when nothing is stored', () => {
    expect(RACK_DEFAULTS).toEqual(DEFAULTS);
    expect(readRackSections(null)).toEqual(DEFAULTS);
    expect(readRackSections('')).toEqual(DEFAULTS);
  });

  it('keeps the defaults when what is stored is not JSON, or not an object', () => {
    expect(readRackSections('{bad')).toEqual(DEFAULTS);
    expect(readRackSections('null')).toEqual(DEFAULTS);
    expect(readRackSections('42')).toEqual(DEFAULTS);
    expect(readRackSections('[true]')).toEqual(DEFAULTS);
  });

  it('ignores sections that no longer exist, and values that are not booleans', () => {
    expect(readRackSections('{"staging":true}')).toEqual(DEFAULTS);
    expect(readRackSections('{"power":"no","tank":1}')).toEqual(DEFAULTS);
  });

  it('takes what the player chose for the sections that exist', () => {
    expect(readRackSections('{"power":false,"tank":true,"staging":true}')).toEqual({ ...DEFAULTS, power: false, tank: true });
  });

  it('never hands out the defaults object itself', () => {
    const a = readRackSections(null);
    a.power = false;
    expect(readRackSections(null).power).toBe(true);
    expect(RACK_DEFAULTS.power).toBe(true);
  });
});
