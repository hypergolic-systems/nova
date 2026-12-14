// NOVA-SERVER DATA PATH. What the server serves for one vessel, held
// while the calling component is mounted and following a reactive id:
//
//   VESSEL_STRUCTURE   part order and titles
//   VESSEL_TANKS       levels as ramps, cooler state
//   VESSEL_POWER       batteries as ramps, devices   (only when asked)
//
// An undefined id subscribes to nothing. See server-build.ts for the
// mapping; this file is the subscriptions and the commands.

import { VesselPowerTopic, VesselStructureTopic, VesselTanksTopic } from '@nova/topic-client/core';
import { describeFailure } from '@nova/topic-client/core';
import { useCommands, useSimClock, useTopic } from '@nova/topic-client/svelte';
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
  /** The last command not carried out, in the server's words, and which
   *  section sent it; undefined once dismissed or after the next one. */
  readonly refusal: { section: 'pwr' | 'prp'; message: string; dismiss: () => void } | undefined;
}

export function useServerVessel(vesselId: () => number | undefined, opts: { power?: boolean } = {}): ServerVessel {
  const commands = useCommands();
  const clock = useSimClock();
  const structure = useTopic(VesselStructureTopic, vesselId);
  const tanks = useTopic(VesselTanksTopic, vesselId);
  const power = useTopic(VesselPowerTopic, () => (opts.power ? vesselId() : undefined));

  const built = $derived.by(() => {
    const id = vesselId();
    if (!id) return undefined;
    return buildServer(
      {
        vesselId: String(id),
        parts: structure.data?.parts.map((n) => ({ id: n.id, title: n.title })),
        tanks: tanks.data,
        power: opts.power ? power.data : undefined,
        bus: opts.power ? power.data?.bus : undefined,
      },
      { pending: (c) => commands.isPending(c) },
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
      const cooler = built?.coolers.get(controlId);
      const solar = built?.solar.get(controlId);
      const test = built?.testLoads.get(controlId);
      if (!cooler && !solar && !test) return false;
      // The server answers after the frames that show the effect, so
      // the button is released exactly when the change is on screen.
      // Nothing is shown ahead of it; a refusal is said in its words.
      void commands.run(
        controlId,
        cooler
          ? { case: 'setTankCooling', value: cooler }
          : solar
            ? { case: 'setSolarDeployed', value: solar }
            : { case: 'setTestLoad', value: test! },
      );
      return true;
    },
    get refusal() {
      const f = commands.failure;
      if (!f) return undefined;
      return { section: (f.key.startsWith('cooler/') ? 'prp' : 'pwr') as 'prp' | 'pwr', message: describeFailure(f), dismiss: () => commands.dismiss() };
    },
  };
}
