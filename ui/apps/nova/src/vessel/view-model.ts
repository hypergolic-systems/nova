// The one model the vessel view draws, whatever the scene and whatever
// the data source.
//
//   VesselView (components/vessel) renders a VesselViewModel at a depth:
//     glance    identity, tiles, horizon, top notices, key stores
//     summary   the same, plus one headline per subsystem
//     full      the same, with every subsystem openable to its body
//
//   Adapters (./adapters) build the model:
//     world     a vessel of the fleet state (design/hud): the dev
//               fixtures, or nova-server's VESSELS mirrored into it
//     server    what nova-server serves per vessel today (tanks, power)
//     legacy    the topics the KSP mod publishes through Dragonglass
//     editor    the craft being edited, from the same mod topics
//
// The vessel itself is `VesselSummary` from design/model.ts, unchanged:
// the shape nova-server is being built to serve. Everything here is what
// a view needs beside it and a server summary does not carry: controls
// that ride on store rows, the few bespoke instruments, which parts a
// row stands for in the scene, and how to send a control.

import type { Control, Fact, Notice, SubsystemId, VesselSummary } from '../design/model';
import type { LoadoutModel } from '../loadout/model';
import type { CraftStatus, StagingModel, StagingOps } from '../staging/model';
import type { AtmExperimentState, GooState, LtsExperimentState, ScienceFile } from '../telemetry/nova-topics';

export type Depth = 'glance' | 'summary' | 'full';

/** live: a vessel in the simulation. design: a craft in the editor, where
 *  nothing flows and nothing is forecast, so figures are rated ones. */
export type ViewMode = 'live' | 'design';

/** The line under a store row: the state of something that belongs to
 *  that store, and the one thing the player can do about it. */
export interface StoreAction {
  /** Lamp lit: it is running. Absent: no lamp. */
  lamp?: boolean;
  state: string;
  control?: Control;
}

export interface ReactorReading {
  /** Kelvin. */
  coreTemp: number;
  idleTemp: number;
  operatingTemp: number;
  limitTemp: number;
  /** 0..1: where the throttle is, and where it is being driven to. */
  throttle: number;
  target: number;
  /** Below this the reactor is spooling and makes no useful thrust. */
  spoolEnd: number;
}

/** A drawing that earns its place beside the shared rows. Each is
 *  rendered by one component in components/vessel/instruments. */
export type Instrument =
  | { kind: 'reactor'; id: string; title: string; reading: ReactorReading; facts: Fact[]; throttleControl: string }
  | { kind: 'atmosphere'; id: string; title: string; state: AtmExperimentState; facts: Fact[] }
  | { kind: 'long-term'; id: string; title: string; state: LtsExperimentState; facts: Fact[] }
  | { kind: 'goo'; id: string; partId: string; title: string; goo: GooState; coverControl: string }
  /** Editor: the tank loadout editor (components/loadout), on the
   *  server's craft document. `focusPart`: a tank to open and show. */
  | { kind: 'tank-loadout'; id: string; model: LoadoutModel; focusPart: number | null }
  /** The staging stack (components/staging): Nova's own, from the
   *  server's craft document. Editable in the editor. */
  | { kind: 'staging'; id: string; model: StagingModel; ops: StagingOps };

/** What a subsystem's body shows beyond stores, flows and facts. */
export interface SectionExtras {
  /** By store id (a member, or a store with no members). */
  storeActions?: Record<string, StoreAction>;
  instruments?: Instrument[];
  /** Row id (store member or unit) to the parts it stands for, so
   *  pointing at the row can light them in the scene. */
  parts?: Record<string, string[]>;
  /** The numbers are from a lost connection and are not advancing. */
  stale?: boolean;
  /** The last command of this section that was not carried out, in the
   *  server's words, until dismissed or the next command. */
  refusal?: { message: string; dismiss: () => void };
}

/** A section that is not one of the seven subsystems (editor staging). */
export interface ExtraSection {
  id: string;
  title: string;
  headline?: string;
  instruments: Instrument[];
}

/** Something shown over the view on request. */
export interface FilesOverlay {
  storageName: string;
  files: ScienceFile[];
  close: () => void;
}

export interface VesselViewModel {
  vessel: VesselSummary;
  /** False while tiles and stores are still on their way: the view holds
   *  their place so nothing jumps when they arrive. */
  loaded: boolean;
  /** This vessel's notices, most urgent first. */
  notices: Notice[];
  /** The UT every ramp in `vessel` is sampled at. */
  ut: number;
  mode: ViewMode;
  /** Design mode, with a server: whether the craft can be launched, and
   *  what is detached. Absent when no source can say. */
  craft?: CraftStatus;
  /** False when the source cannot forecast: an empty `notices` then means
   *  "not known", never "nothing is coming". */
  forecasts: boolean;
  extras: Partial<Record<SubsystemId, SectionExtras>>;
  extraSections: ExtraSection[];
  /** Subsystems the vessel may well have but the source cannot describe
   *  yet. Named in one line, so their absence is not read as "none". */
  unserved: SubsystemId[];
  /** Who would serve them: "the server". */
  unservedBy?: string;
  files?: FilesOverlay;
  /** Send a control. `value` is for the few that carry one (a throttle). */
  control: (controlId: string, value?: number) => void;
  /** Light these parts in the scene; an empty list clears. */
  highlight: (partIds: string[]) => void;
}

const noop = (): void => {};

/** A model with nothing beside the vessel: for sources that have no
 *  extras, and for tests. */
export function plainModel(
  vessel: VesselSummary,
  notices: Notice[],
  ut: number,
  over: Partial<VesselViewModel> = {},
): VesselViewModel {
  return {
    vessel,
    loaded: true,
    notices,
    ut,
    mode: 'live',
    forecasts: true,
    extras: {},
    extraSections: [],
    unserved: [],
    control: noop,
    highlight: noop,
    ...over,
  };
}

/** Limits of the glance block. More would make the card a panel; fewer
 *  would hide a second problem. */
export const GLANCE_STORES = 4;
export const GLANCE_NOTICES = 3;
