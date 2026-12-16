// NOVA-SERVER DATA PATH. The flight top bar's model from the server: the
// vessel flown is the session's active vessel (as the vessel adapters
// find it), mission time is the sim clock's UT now less its launch UT.

import { SessionTopic, VesselCommsTopic, VesselOrbitTopic, VesselsTopic } from '@nova/topic-client/core';
import { useSimClock, useTopic } from '@nova/topic-client/svelte';
import { topBarFromServer, type TopBarModel } from './topbar-model';

export function useServerTopBar(): { readonly current: TopBarModel } {
  const clock = useSimClock();
  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const vessels = useTopic(VesselsTopic);
  const orbit = useTopic(VesselOrbitTopic, () => vesselId);
  const comms = useTopic(VesselCommsTopic, () => vesselId);

  return {
    get current() {
      const id = vesselId;
      return topBarFromServer(
        // The bar shows whole seconds: four refreshes a second are enough.
        { ut: clock.utAt(4), rate: clock.rate, paused: clock.paused },
        id ? vessels.data?.get(id) : undefined,
        id ? orbit.data : undefined,
        id ? comms.data : undefined,
        id ? comms.status : undefined,
      );
    },
  };
}
