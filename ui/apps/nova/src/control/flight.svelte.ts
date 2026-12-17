// The SAS and RCS lamps of the flight HUD (CTL-11). Where nova-server is the
// source (`util/server-mode.ts`) they read the flown vessel's VESSEL_CONTROL
// and a click sends SetSas or SetRcs; the server directs KSP. Otherwise they
// are the old mod's, through Dragonglass's flight ops and state.
//
// The vessel is the session's active vessel, as in `staging/flight.svelte.ts`.
// A frame for another vessel is never shown. Nothing is optimistic: the lamp
// lights when the server's frame says so.

import { SessionTopic, VesselControlTopic } from '@nova/topic-client/core';
import { useCommands, useNovaConnection, useTopic } from '@nova/topic-client/svelte';
import { fromNovaServer } from '../util/server-mode';

export interface LegacyLamps {
  readonly sas: boolean;
  readonly rcs: boolean;
  setSas(on: boolean): void;
  setRcs(on: boolean): void;
}

export interface Lamps {
  readonly sas: boolean;
  readonly rcs: boolean;
  toggleSas(): void;
  toggleRcs(): void;
}

export function useControlLamps(legacy: LegacyLamps): Lamps {
  const connection = useNovaConnection();
  const session = useTopic(SessionTopic);
  const vessel = $derived(session.data?.activeVessel || undefined);
  const topic = useTopic(VesselControlTopic, () => vessel);
  const commands = useCommands();

  const server = $derived(fromNovaServer(connection.current.status));
  const live = $derived(topic.data && topic.data.vessel === vessel ? topic.data : undefined);

  return {
    get sas() {
      return server ? !!live?.sas : legacy.sas;
    },
    get rcs() {
      return server ? !!live?.rcs : legacy.rcs;
    },
    toggleSas() {
      if (!server) legacy.setSas(!legacy.sas);
      else if (vessel) void commands.run('sas', { case: 'setSas', value: { vessel, on: !live?.sas } });
    },
    toggleRcs() {
      if (!server) legacy.setRcs(!legacy.rcs);
      else if (vessel) void commands.run('rcs', { case: 'setRcs', value: { vessel, on: !live?.rcs } });
    },
  };
}
