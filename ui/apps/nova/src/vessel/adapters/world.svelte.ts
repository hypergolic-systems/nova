// A vessel of the fleet state (design/hud.svelte.ts), as the model the
// vessel view draws. The fleet state has two producers and this adapter
// covers both:
//
//   fixture   the vessel is complete as it stands: pass it through.
//   server    VESSELS gives a name and a fault. With `detail`, the
//             adapter also holds this vessel's tanks and power topics
//             and adds them; everything else is named as unserved.
//
// `detail` is for the one vessel shown at full depth. A hover costs no
// per-vessel subscription.

import { hud, noticesFor, sendControl } from '../../design/hud.svelte';
import { sortNotices } from '../../design/model';
import { plainModel, type VesselViewModel } from '../view-model';
import type { ModelRef } from './legacy.svelte';
import { useServerVessel } from './server.svelte';

/** The server's refusal, said in the section whose control sent it. */
export function withRefusal(
  extras: VesselViewModel['extras'],
  refusal: { section: 'pwr' | 'prp'; message: string; dismiss: () => void } | undefined,
): VesselViewModel['extras'] {
  if (!refusal) return extras;
  return { ...extras, [refusal.section]: { ...(extras[refusal.section] ?? {}), refusal: { message: refusal.message, dismiss: refusal.dismiss } } };
}

export function useWorldVesselModel(vesselId: () => string | undefined, opts: { detail?: () => boolean } = {}): ModelRef {
  const wanted = (): number | undefined => {
    const id = vesselId();
    return opts.detail?.() && hud.source === 'server' && id ? Number(id) || undefined : undefined;
  };
  const server = useServerVessel(wanted, { power: true });

  const model = $derived.by<VesselViewModel | undefined>(() => {
    const id = vesselId();
    const world = hud.world;
    const vessel = id && world ? world.vessels[id] : undefined;
    if (!vessel || !world) return undefined;
    const notices = noticesFor(vessel.id);
    if (hud.source !== 'server') {
      return plainModel(vessel, notices, hud.ut, {
        forecasts: world.forecasts !== false,
        control: (controlId) => sendControl(vessel.id, controlId),
      });
    }
    const s = server.current;
    if (!s) return plainModel(vessel, notices, hud.ut, { forecasts: false });
    return plainModel({ ...vessel, subsystems: s.subsystems }, sortNotices([...notices, ...s.notices], hud.ut), hud.ut, {
      loaded: !server.pending,
      forecasts: false,
      extras: withRefusal(
        { ...s.extras, prp: s.extras.prp ? { ...s.extras.prp, stale: server.stale } : undefined },
        server.refusal,
      ),
      unserved: s.unserved,
      unservedBy: 'the server',
      control: (controlId) => void server.command(controlId),
    });
  });

  return {
    get current() {
      return model;
    },
  };
}
