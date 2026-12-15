// The rack header's vessel name: nova-server's when a server address is
// known (the session's active vessel in VESSELS), the old mod's otherwise.

import { describe, expect, it } from 'vitest';
import { headerName } from './header-name';

const VESSELS = new Map([[7, { name: 'Kerbal X' }], [8, { name: 'Probe' }]]);

describe('the rack header\'s name', () => {
  it('with no server, is the old mod\'s', () => {
    expect(headerName(false, 7, VESSELS, 'Legacy Craft')).toBe('Legacy Craft');
  });

  it('from the server, is the active vessel\'s name in VESSELS', () => {
    expect(headerName(true, 8, VESSELS, 'Legacy Craft')).toBe('Probe');
  });

  it('from the server, with the active vessel missing from VESSELS, is nothing (never its id)', () => {
    expect(headerName(true, 9, VESSELS, 'Legacy Craft')).toBeUndefined();
    expect(headerName(true, undefined, VESSELS, 'Legacy Craft')).toBeUndefined();
    expect(headerName(true, 7, undefined, 'Legacy Craft')).toBeUndefined();
  });
});
