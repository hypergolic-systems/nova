// One rule for whether the UI is drawn from nova-server: a server address
// is known and the server has not refused the handshake. With no address,
// or a server that speaks another protocol version (`rejected`, no retry),
// every view takes the old mod's path, which against the new mod is vacant.

import type { ConnectionStatus } from '@nova/topic-client/core';

export function fromNovaServer(status: ConnectionStatus): boolean {
  return status !== 'idle' && status !== 'rejected';
}
