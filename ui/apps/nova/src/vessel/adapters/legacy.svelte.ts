// LEGACY DATA PATH. The vessel being flown, from the topics the KSP mod
// publishes through Dragonglass. This is what the game shows today, and
// it goes when nova-server serves each subsystem.
//
// One set of per-part subscriptions feeds every section (the views this
// replaced each held their own). Where a server address is known, the
// tanks come from nova-server instead, as before.

import { getKsp, useStageOps } from '@dragonglass/telemetry/svelte';
import { SessionTopic } from '@nova/topic-client/core';
import { useNovaConnection, useTopic } from '@nova/topic-client/svelte';
import { onDestroy } from 'svelte';
import { NovaPartTopic, NovaScienceTopic } from '../../telemetry/nova-topics';
import { useComms } from '../../telemetry/use-comms.svelte';
import { useNovaCrewRoster } from '../../telemetry/use-nova-crew-roster.svelte';
import { useNovaEditorParts, useNovaParts, useNovaScienceParts, useNovaStorageParts } from '../../telemetry/use-nova-parts.svelte';
import { useNovaEditorShipStructure } from '../../telemetry/use-nova-editor-ship-structure.svelte';
import { useNovaVesselState } from '../../telemetry/use-nova-vessel-state.svelte';
import { useOrbit } from '../../telemetry/use-orbit.svelte';
import type { CraftFilesModel } from '../../craft/model';
import { useEditorCraft } from '../../staging/editor.svelte';
import { stagingHeadline } from '../../staging/model';
import type { VesselViewModel } from '../view-model';
import { designPropulsion } from './editor-build';
import { buildLegacy, type LegacyBuilt, type WireOp } from './legacy-build';
import { createPending } from './pending.svelte';
import { useServerVessel } from './server.svelte';

export interface ModelRef {
  readonly current: VesselViewModel | undefined;
}

function useSender(): { send: (ops: WireOp[]) => void; highlight: (ids: string[]) => void } {
  const ksp = getKsp();
  const stageOps = useStageOps();
  // A highlight must not outlive the view that asked for it.
  onDestroy(() => stageOps.setHighlightParts([]));
  return {
    send(ops) {
      for (const o of ops) {
        // The op names and arguments are NovaPartOps / NovaScienceOps;
        // the builder is where they are spelled.
        const topic = (o.topic === 'science' ? NovaScienceTopic(o.partId) : NovaPartTopic(o.partId)) as never;
        (ksp.send as (t: never, op: string, ...args: unknown[]) => void)(topic, o.op, ...o.args);
      }
    },
    highlight: (ids) => stageOps.setHighlightParts(ids),
  };
}

/** The vessel KSP is flying. */
export function useLegacyVesselModel(vesselId: () => string | undefined): ModelRef {
  const { send, highlight } = useSender();
  const state = useNovaVesselState(vesselId);
  const orbit = useOrbit(vesselId);
  const parts = useNovaParts(vesselId);
  const science = useNovaScienceParts(vesselId);
  const storage = useNovaStorageParts(vesselId);
  const crew = useNovaCrewRoster(vesselId);
  const comms = useComms(vesselId);
  const pending = createPending();

  // Tanks from nova-server whenever an address is known (today, in the
  // game: never). The server names the vessel; the ids agree (D18).
  const nova = useNovaConnection();
  const connected = $derived(nova.current.status !== 'idle');
  const session = useTopic(SessionTopic);
  const server = useServerVessel(() => (connected ? session.data?.activeVessel || undefined : undefined));
  // The mod's values are "now" and carry no UT. With a server clock they
  // are anchored at it, so both sources are sampled at one time.
  const ut = $derived(connected && !Number.isNaN(server.ut) ? server.ut : 0);

  let filesOpen = $state<string | null>(null);

  const built = $derived.by<LegacyBuilt | undefined>(() => {
    const id = vesselId();
    if (!id) return undefined;
    return buildLegacy(
      { vesselId: id, state: state.current, orbit: orbit.current, parts: parts.current, science: science.current, storage: storage.current, crew: crew.current, comms: comms.current },
      { mode: 'live', ut, pending: pending.has },
    );
  });

  const model = $derived.by<VesselViewModel | undefined>(() => {
    const b = built;
    if (!b) return undefined;
    let vessel = b.vessel;
    let extras = b.extras;
    const s = connected ? server.current : undefined;
    if (s) {
      // Server tanks replace the mod's; engines stay the mod's.
      const mine = b.vessel.subsystems.prp;
      const theirs = s.subsystems.prp;
      const prp = mine && theirs ? { ...mine, stores: theirs.stores } : (theirs ?? (mine ? { ...mine, stores: [] } : undefined));
      const subsystems = { ...b.vessel.subsystems };
      if (prp && (prp.stores.length > 0 || prp.flows.length > 0)) subsystems.prp = prp;
      else delete subsystems.prp;
      vessel = { ...b.vessel, subsystems };
      extras = {
        ...b.extras,
        prp: {
          ...b.extras.prp,
          storeActions: s.extras.prp?.storeActions,
          parts: { ...b.extras.prp?.parts, ...s.extras.prp?.parts },
          stale: server.stale,
        },
      };
    }
    const open = filesOpen ? b.files.get(filesOpen) : undefined;
    return {
      vessel,
      loaded: true,
      notices: [],
      ut,
      mode: 'live',
      // The mod reports what is, not what will be.
      forecasts: false,
      extras,
      extraSections: b.extraSections,
      // No life-support simulation exists on this path at all.
      unserved: (state.current?.crewCapacity ?? 0) > 0 ? ['lss'] : [],
      files: open ? { ...open, close: () => (filesOpen = null) } : undefined,
      control(id, value) {
        if (b.files.has(id)) {
          filesOpen = id;
          return;
        }
        if (server.command(id)) return;
        const op = b.ops.get(id);
        if (!op) return;
        // A throttle is a stream: it is not held pending.
        if (value === undefined) {
          if (pending.has(id)) return;
          pending.mark(id);
        }
        send(op(value));
      },
      highlight,
    };
  });

  return {
    get current() {
      return model;
    },
  };
}

/**
 * The craft in the editor: the same builder in design mode, for what the
 * mod's topics describe (power, propulsion, comms), and nova-server's craft
 * document for what is the server's alone: the name, whether the craft can
 * be launched, and staging. Nothing here reads stock's staging.
 */
export function useEditorCraftModel(focusPartId: () => string | null): ModelRef & { readonly files: CraftFilesModel } {
  const { highlight } = useSender();
  const structure = useNovaEditorShipStructure();
  const parts = useNovaEditorParts();
  // Part ids are the server's, which are also KSP's (D18): Dragonglass
  // lights the same parts in the scene.
  const craft = useEditorCraft({ highlight: (ids) => highlight(ids.map(String)) });

  const model = $derived.by<VesselViewModel>(() => {
    const doc = craft.doc;
    const b = buildLegacy(
      { vesselId: 'editor', name: doc?.name || structure.current?.name, parts: parts.current },
      { mode: 'design', ut: 0 },
    );
    // The document is the craft; the mod's part list is a second opinion
    // that may lag it or be absent. What is in the tanks, and the editor
    // that changes it, are the document's.
    const focus = Number(focusPartId());
    const prp = designPropulsion(doc, craft.loadout, Number.isFinite(focus) && focus > 0 ? focus : null, {
      subsystem: b.vessel.subsystems.prp,
      extras: b.extras.prp,
    });
    const subsystems = { ...b.vessel.subsystems };
    if (prp.subsystem) subsystems.prp = prp.subsystem;
    else delete subsystems.prp;
    const vessel = doc
      ? { ...b.vessel, subsystems, parts: doc.parts.length, situation: `${doc.parts.length} ${doc.parts.length === 1 ? 'part' : 'parts'}` }
      : { ...b.vessel, subsystems };
    return {
      vessel,
      loaded: true,
      notices: [],
      ut: 0,
      mode: 'design',
      craft: craft.status,
      forecasts: false,
      extras: { ...b.extras, prp: prp.extras },
      extraSections: [
        ...b.extraSections,
        {
          id: 'staging',
          title: 'Staging',
          headline: stagingHeadline(craft.staging),
          instruments: [{ kind: 'staging', id: 'staging', model: craft.staging }],
        },
      ],
      unserved: [],
      // Design mode has no switches: the craft is configured by the
      // loadout editor and the part menu.
      control: () => {},
      highlight,
    };
  });

  return {
    get current() {
      return model;
    },
    files: craft.files,
  };
}
