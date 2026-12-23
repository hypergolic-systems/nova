// Typed topic definitions: which TopicKind, what scope, which payload case
// to expect, and how a payload folds into the state the client keeps.
//
// The wire types are the generated protobuf messages; nothing is re-declared
// here. Keyed topics are kept as an immutable Map so a delta produces a new
// Map (Svelte sees the change) while untouched entries keep their identity.
// Keys are vessel or part ids: the server's 32-bit ids, which are also KSP's.

import {
  TopicKind,
  type BodyList,
  type Catalog,
  type Clock,
  type CraftFiles,
  type EditorCraft,
  type LaunchSetup,
  type BusCharge,
  type PartPower,
  type PartTanks,
  type Session,
  type TopicData,
  type VesselComms,
  type VesselPropulsion,
  type VesselThermal,
  type VesselLegs,
  type VesselCrew,
  type VesselScience,
  type VesselControl,
  type VesselOrbit,
  type VesselStaging,
  type VesselStructure,
  type VesselSummary,
} from '../gen/nova_topics_pb';

type Payload = Exclude<TopicData['payload'], { case: undefined }>;
export type PayloadCase = Payload['case'];
export type PayloadOf<C extends PayloadCase> = Extract<Payload, { case: C }>['value'];

export type TopicScope = 'world' | 'vessel' | 'part';

export interface TopicDef<T, C extends PayloadCase = PayloadCase> {
  readonly kind: TopicKind;
  readonly scope: TopicScope;
  readonly payload: C;
  /** Fold a payload into the previous state. `prev` is undefined for the first frame. */
  reduce(prev: T | undefined, payload: PayloadOf<C>, delta: boolean): T;
}

function plain<C extends PayloadCase>(
  kind: TopicKind,
  scope: TopicScope,
  payload: C,
): TopicDef<PayloadOf<C>, C> {
  return { kind, scope, payload, reduce: (_prev, p) => p };
}

function keyed<C extends PayloadCase, E>(
  kind: TopicKind,
  scope: TopicScope,
  payload: C,
  entries: (p: PayloadOf<C>) => readonly E[],
  removed: (p: PayloadOf<C>) => readonly number[],
  keyOf: (e: E) => number,
): TopicDef<ReadonlyMap<number, E>, C> {
  return {
    kind,
    scope,
    payload,
    reduce(prev, p, delta) {
      const next = new Map<number, E>(delta && prev ? prev : undefined);
      if (delta) for (const k of removed(p)) next.delete(k);
      for (const e of entries(p)) next.set(keyOf(e), e);
      return next;
    },
  };
}

export const ClockTopic: TopicDef<Clock, 'clock'> =
  plain(TopicKind.CLOCK, 'world', 'clock');

export const SessionTopic: TopicDef<Session, 'session'> =
  plain(TopicKind.SESSION, 'world', 'session');

export const VesselsTopic: TopicDef<ReadonlyMap<number, VesselSummary>, 'vessels'> =
  keyed(TopicKind.VESSELS, 'world', 'vessels', (p) => p.vessels, (p) => p.removed, (v) => v.id);

export const VesselStructureTopic: TopicDef<VesselStructure, 'structure'> =
  plain(TopicKind.VESSEL_STRUCTURE, 'vessel', 'structure');

export const VesselTanksTopic: TopicDef<ReadonlyMap<number, PartTanks>, 'tanks'> =
  keyed(TopicKind.VESSEL_TANKS, 'vessel', 'tanks', (p) => p.parts, (p) => p.removed, (e) => e.part);

/**
 * A vessel's power by part, and its batteries together (`bus`: in every
 * frame, delta or not, replacing the last; absent with no battery).
 */
export type VesselPowerState = ReadonlyMap<number, PartPower> & { readonly bus?: BusCharge };

const powerParts = keyed(TopicKind.VESSEL_POWER, 'vessel', 'power', (p) => p.parts, (p) => p.removed, (e) => e.part);

export const VesselPowerTopic: TopicDef<VesselPowerState, 'power'> = {
  ...powerParts,
  reduce(prev, p, delta) {
    const next = powerParts.reduce(prev, p, delta) as Map<number, PartPower> & { bus?: BusCharge };
    next.bus = p.bus;
    return next;
  },
};

/**
 * A vessel's stages still to fire, first to fire first, which fires next,
 * and each stage's figures (specs/topic-protocol.md §5.7). Never a delta:
 * resent whole when the stages change (staging, a separation, a break-up,
 * a reorder). The editor's staging commands act on it with `vessel` set.
 */
export const VesselStagingTopic: TopicDef<VesselStaging, 'staging'> =
  plain(TopicKind.VESSEL_STAGING, 'vessel', 'staging');

/**
 * A vessel's path-to-home summary and per-antenna state
 * (specs/design/comms.md COMM-16). Never a delta.
 */
export const VesselCommsTopic: TopicDef<VesselComms, 'comms'> =
  plain(TopicKind.VESSEL_COMMS, 'vessel', 'comms');

/**
 * A vessel's engines and what each is doing, and its throttle
 * (specs/design/engines.md ENG-20). Never a delta: resent whole when an
 * engine's state or thrust changes, or the throttle.
 */
export const VesselPropulsionTopic: TopicDef<VesselPropulsion, 'propulsion'> =
  plain(TopicKind.VESSEL_PROPULSION, 'vessel', 'propulsion');

/**
 * A vessel's heat: its RTGs, fuel cells and cryocoolers, its radiators and
 * evaporators, and its coolant (specs/design/thermal.md THERM-6). Never a
 * delta.
 */
export const VesselThermalTopic: TopicDef<VesselThermal, 'thermal'> =
  plain(TopicKind.VESSEL_THERMAL, 'vessel', 'thermal');

/** A vessel's landing legs (specs/design/landing-legs.md LEG-17). Never a delta. */
export const VesselLegsTopic: TopicDef<VesselLegs, 'legs'> =
  plain(TopicKind.VESSEL_LEGS, 'vessel', 'legs');

/** Who is aboard a vessel, part by part (specs/design/crew.md CREW-7). Never a delta. */
export const VesselCrewTopic: TopicDef<VesselCrew, 'crew'> =
  plain(TopicKind.VESSEL_CREW, 'vessel', 'crew');

/** A vessel's instruments, stored files and transmission home (specs/design/science.md SCI-9). Never a delta. */
export const VesselScienceTopic: TopicDef<VesselScience, 'science'> =
  plain(TopicKind.VESSEL_SCIENCE, 'vessel', 'science');

/** How a vessel is flown: SAS, RCS, control point, authority (specs/design/control.md). Never a delta. */
export const VesselControlTopic: TopicDef<VesselControl, 'control'> =
  plain(TopicKind.VESSEL_CONTROL, 'vessel', 'control');

/** The celestial bodies, as KSP reported them. Never a delta. */
export const BodiesTopic: TopicDef<BodyList, 'bodies'> =
  plain(TopicKind.BODIES, 'world', 'bodies');

/**
 * Where a vessel is going: its patches and what is coming (core/orbit.ts
 * evaluates them). A frame arrives when the trajectory changes, not as the
 * vessel moves along it.
 */
export const VesselOrbitTopic: TopicDef<VesselOrbit, 'orbit'> =
  plain(TopicKind.VESSEL_ORBIT, 'vessel', 'orbit');

/**
 * The craft document open in the editor (specs/topic-protocol.md §5.4): its
 * parts and its staging. World scope. Never a delta: the whole document is
 * resent on every change. Absent (UNKNOWN) until the editor has been entered.
 */
export const EditorCraftTopic: TopicDef<EditorCraft, 'editorCraft'> =
  plain(TopicKind.EDITOR_CRAFT, 'world', 'editorCraft');

/**
 * What things are (specs/topic-protocol.md §5.5): resources and insulation
 * tiers so far. Static: sent on subscribing, and again only if the
 * definitions in use change.
 */
export const CatalogTopic: TopicDef<Catalog, 'catalog'> =
  plain(TopicKind.CATALOG, 'world', 'catalog');

/**
 * The craft files the server keeps (specs/topic-protocol.md §5.6). World
 * scope. Never a delta: resent whole when a file is written.
 */
export const CraftFilesTopic: TopicDef<CraftFiles, 'craftFiles'> =
  plain(TopicKind.CRAFT_FILES, 'world', 'craftFiles');

/**
 * The launch being set up in the Launch dialog: the launcher, a payload
 * craft per slot, each slot's checks, the mission's default name and its
 * figures. World scope. Never a delta. Absent until a SetLaunchDraft, and
 * again once the mission is launched.
 */
export const LaunchSetupTopic: TopicDef<LaunchSetup, 'launchSetup'> =
  plain(TopicKind.LAUNCH_SETUP, 'world', 'launchSetup');
