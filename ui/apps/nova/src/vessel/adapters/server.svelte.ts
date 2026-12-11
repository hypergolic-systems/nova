// NOVA-SERVER DATA PATH. What the server serves for one vessel, held
// while the calling component is mounted and following a reactive id:
//
//   VESSEL_STRUCTURE   part order and titles
//   VESSEL_TANKS       levels as ramps, cooler state
//   VESSEL_POWER       batteries as ramps, devices   (only when asked)
//
// An undefined id subscribes to nothing. See server-build.ts for the
// mapping; this file is the subscriptions and the one command.

import { VesselPowerTopic, VesselStructureTopic, VesselTanksTopic } from '@nova/topic-client/core';
import { getNovaClient, useSimClock, useTopic } from '@nova/topic-client/svelte';
import { buildServer, type ServerBuilt } from './server-build';

export interface ServerVessel {
  /** Undefined while there is no id. */
  readonly current: ServerBuilt | undefined;
  /** True until the server has answered for this vessel. */
  readonly pending: boolean;
  readonly stale: boolean;
  /** Simulation time now; NaN until the server has sent a clock. */
  readonly ut: number;
  /** Send a control this adapter owns. False: not one of its controls. */
  command(controlId: string): boolean;
}

export function useServerVessel(vesselId: () => number | undefined, opts: { power?: boolean } = {}): ServerVessel {
  const client = getNovaClient();
  const clock = useSimClock();
  const structure = useTopic(VesselStructureTopic, vesselId);
  const tanks = useTopic(VesselTanksTopic, vesselId);
  const power = useTopic(VesselPowerTopic, () => (opts.power ? vesselId() : undefined));
  const sent = $state<Record<string, true>>({});

  const built = $derived.by(() => {
    const id = vesselId();
    if (!id) return undefined;
    return buildServer(
      {
        vesselId: String(id),
        parts: structure.data?.parts.map((n) => ({ id: n.id, title: n.title })),
        tanks: tanks.data,
        power: opts.power ? power.data : undefined,
      },
      { pending: (c) => !!sent[c] },
    );
  });

  return {
    get current() {
      return built;
    },
    get pending() {
      return tanks.status === 'pending' || (!!opts.power && power.status === 'pending');
    },
    get stale() {
      return tanks.stale;
    },
    get ut() {
      return clock.utAt(4);
    },
    command(controlId) {
      const c = built?.coolers.get(controlId);
      if (!c) return false;
      if (sent[controlId]) return true;
      // The server answers after the frames that show the effect, so
      // the button is released exactly when the new stage is on screen.
      sent[controlId] = true;
      client
        .command({ case: 'setTankCooling', value: c })
        .catch((err: unknown) => console.warn('[nova] setTankCooling:', err))
        .finally(() => delete sent[controlId]);
      return true;
    },
  };
}
