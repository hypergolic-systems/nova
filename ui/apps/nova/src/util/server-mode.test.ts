import { describe, expect, it } from 'vitest';
import { fromNovaServer } from './server-mode';

describe('whether the UI is drawn from nova-server', () => {
  it('is, from the first attempt on, and through a lost connection', () => {
    expect(fromNovaServer('connecting')).toBe(true);
    expect(fromNovaServer('open')).toBe(true);
    expect(fromNovaServer('waiting')).toBe(true);
  });
  it('is not with no address, nor with a server that refused the handshake', () => {
    expect(fromNovaServer('idle')).toBe(false);
    expect(fromNovaServer('rejected')).toBe(false);
  });
});
