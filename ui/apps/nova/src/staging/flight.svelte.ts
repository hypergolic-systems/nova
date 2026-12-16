// The flown vessel's staging, from nova-server, for as long as the calling
// component is mounted: its stages still to fire (VESSEL_STAGING), what its
// parts are (VESSEL_STRUCTURE for titles, CATALOG for what each does), and
// the editor's staging commands addressed to it (STAGE-40, STAGE-41).
//
// The vessel is the session's active vessel, as the rack and the top bar
// find it. A frame for another vessel (one switched away from) is never
// drawn: the stack is empty until the new vessel's frame comes.
//
// Nothing is optimistic, as in the editor: a command's effect is in the
// frame that precedes its result.

import { CatalogTopic, SessionTopic, VesselStagingTopic, VesselStructureTopic, describeFailure } from '@nova/topic-client/core';
import { useCommands, useNovaConnection, useTopic } from '@nova/topic-client/svelte';
import { fromNovaServer } from '../util/server-mode';
import { buildLiveStaging } from './build';
import type { LivePart, StagingModel, StagingOps, StagingStatus } from './model';
import { catalogFromWire, commandFor, vesselStagingFromWire } from './wire';

export interface FlightStaging {
  readonly staging: StagingModel;
  readonly ops: StagingOps;
}

const KEY = 'staging';

export function useVesselStaging(opts: { highlight?: (parts: number[]) => void } = {}): FlightStaging {
  const connection = useNovaConnection();
  const session = useTopic(SessionTopic);
  const vessel = $derived(session.data?.activeVessel || undefined);
  const topic = useTopic(VesselStagingTopic, () => vessel);
  const structure = useTopic(VesselStructureTopic, () => vessel);
  const catalogTopic = useTopic(CatalogTopic);
  const commands = useCommands();

  const live = $derived(topic.data && topic.data.vessel === vessel ? vesselStagingFromWire(topic.data) : undefined);
  const defs = $derived(catalogTopic.data ? catalogFromWire(catalogTopic.data).parts : undefined);
  const parts = $derived.by(() => {
    const out = new Map<number, LivePart>();
    const s = structure.data;
    if (!s || s.vessel !== vessel) return out;
    for (const p of s.parts) {
      const def = defs?.get(p.name);
      out.set(p.id, {
        name: p.name,
        title: p.title || p.name,
        engine: !!def?.engine,
        solidMotor: !!def?.engine?.solidMotor,
        decoupler: !!def?.decoupler,
      });
    }
    return out;
  });
  const built = $derived(live ? buildLiveStaging(live, parts) : undefined);
  const status = $derived<StagingStatus>(
    !fromNovaServer(connection.current.status) ? 'offline'
    : live && parts.size > 0 ? 'ready'
    : !vessel || topic.status === 'absent' ? 'none'
    : 'waiting',
  );
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);

  const staging: StagingModel = {
    mode: 'live',
    get status() {
      return status;
    },
    get stale() {
      return topic.stale;
    },
    get stages() {
      return status === 'ready' ? built!.stages : [];
    },
    unstaged: [],
    get partCount() {
      return built?.partCount ?? 0;
    },
    get stageableCount() {
      return built?.stageableCount ?? 0;
    },
    looseParts: 0,
    get deltaV() {
      return built?.deltaV;
    },
    get previewProblem() {
      return live?.previewProblem ?? '';
    },
    get busy() {
      return commands.busy;
    },
    get refusal() {
      return refusal;
    },
    get next() {
      return live && live.next ? live.next : undefined;
    },
    get burning() {
      return status === 'ready' ? live?.burning : undefined;
    },
  };

  const ops: StagingOps = {
    act(intent) {
      const v = vessel;
      if (!v) return;
      void commands.run(KEY, commandFor(intent, v));
    },
    dismissRefusal: () => commands.dismiss(),
    highlight: (ids) => opts.highlight?.(ids),
  };

  return { staging, ops };
}
