// nova-server's topics, mirrored into the state the fleet views draw.
//
// The server serves a small part of what design/model.ts asks for:
//
//   CLOCK      ut, rate, paused                  -> hud.ut / rate / paused
//   SESSION    active vessel                     -> world.activeId
//   VESSELS    id, name, fault                   -> world.vessels, and a
//                                                   warning condition for
//                                                   each fault
//
// Everything else a row or the rack could show (kind, situation, body,
// orbit, subsystems, forecasts, plans) has no topic yet and is left
// empty, so the list is flat and unadorned. As the server grows the
// topics, this file grows the mapping and no view changes.
//
// Call once, from a component's setup, in a scene that has no fixture
// world installed.

import { CommandError, SessionTopic, VesselsTopic } from '@nova/topic-client/core';
import { getNovaClient, useSimClock, useTopic } from '@nova/topic-client/svelte';
import { attachServer, hud } from './hud.svelte';
import type { FleetCommand, Notice, VesselSummary, World } from './model';

const NOT_YET = 'nova-server does not take this command yet.';

function send(cmd: FleetCommand): Promise<void> {
  if (cmd.op === 'fly') {
    return getNovaClient()
      .command({ case: 'switchVessel', value: { vessel: Number(cmd.vessel) } })
      .catch((err: unknown) => {
        // REFUSED carries the server's words for the player.
        throw new Error(err instanceof CommandError ? err.message : String(err));
      });
  }
  return Promise.reject(new Error(NOT_YET));
}

export function useServerWorld(): void {
  const clock = useSimClock();
  const vessels = useTopic(VesselsTopic);
  const session = useTopic(SessionTopic);

  attachServer(send, {
    rename: NOT_YET,
    recover: NOT_YET,
    terminate: NOT_YET,
    setAlarm: NOT_YET,
    addAlarm: NOT_YET,
    setWarp: 'Time warp is set in the game until nova-server takes the command.',
    warpTo: 'Time warp is set in the game until nova-server takes the command.',
    warpToNextStop: 'Time warp is set in the game until nova-server takes the command.',
    stopWarp: 'Time warp is set in the game until nova-server takes the command.',
    requestScene: NOT_YET,
  });

  $effect(() => {
    const list = vessels.data;
    if (!list) {
      hud.world = null;
      return;
    }
    const world: World = { ut0: 0, vessels: {}, notices: [], activeId: '', forecasts: false };
    for (const v of list.values()) {
      const id = String(v.id);
      const summary: VesselSummary = {
        id,
        name: v.name || `Vessel ${id}`,
        kind: 'Vessel',
        situation: '',
        body: '',
        crew: 0,
        launchedUt: NaN,
        fault: v.fault || undefined,
        orbit: { body: '', ap: null, pe: null, period: null, inclination: null },
        parts: 0,
        subsystems: {},
      };
      world.vessels[id] = summary;
      if (v.fault) {
        const n: Notice = {
          id: `${id}/fault`,
          vesselId: id,
          subsystem: 'pwr',
          title: 'Resource simulation stopped',
          detail: v.fault,
          kind: 'condition',
          severity: 'warning',
          ut: null,
        };
        world.notices.push(n);
      }
    }
    const active = session.data?.activeVessel;
    world.activeId = active ? String(active) : '';
    hud.world = world;
    if (hud.selectedId !== null && !world.vessels[hud.selectedId]) hud.selectedId = null;
  });

  $effect(() => {
    const ut = clock.utAt(4);
    if (!Number.isNaN(ut)) hud.ut = ut;
    hud.rate = clock.rate;
    hud.paused = clock.paused;
  });
}
