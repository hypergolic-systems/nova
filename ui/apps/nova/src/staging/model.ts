// Staging, as Nova's views know it. Nothing here is the wire: `wire.ts` is
// the one file that reads nova-server's EDITOR_CRAFT payload and writes its
// commands, so a change to the contract is an edit there and nowhere else.
//
//   CraftDoc        the craft document: parts, firing order, launch state
//   StagingIntent   what the player asked for, before it is a command
//   StagingModel    what the staging stack draws (components/staging)
//
// One stack serves every context. In the editor it is `design`, from the
// craft document (EDITOR_CRAFT). In flight it is `live`, from the vessel's
// stages still to fire (VESSEL_STAGING): the same cards, the next stage to
// fire marked, the order changed by the same commands addressed to the
// vessel (STAGE-40, STAGE-41).

/** One part of the craft, as far as staging and the loadout care. */
export interface DocPart {
  id: number;
  /** 0 for the root. */
  parent: number;
  /** Definition name. */
  name: string;
  /** Display title. */
  title: string;
  /** The stage it is in; 0 for none. */
  stage: number;
  /** It does something when its stage fires. */
  stageable: boolean;
  engine: boolean;
  decoupler: boolean;
  command: boolean;
  /** The rest of its symmetry group that is in the craft. */
  symmetry: number[];
  /** How its tank volume is divided into tanks and what each holds at launch. Empty
   *  while the tank is not loaded yet (`tanksUninitialised`), and for a
   *  tank the player emptied. */
  tanks: DocTank[];
  /** The stage that takes it off the craft, as a stage number (the
   *  stages that fire after it; the last is 0); -1: nothing drops it. */
  leavesWith: number;
  /** A tank: the other stages it is marked as feeding, as stage numbers
   *  in the sense of `leavesWith`. */
  tankFeeds: number[];
  /** An engine: thrust at full throttle, newtons, and specific impulse,
   *  seconds. 0 for anything else. */
  maxThrust: number;
  isp: number;
  /** Its tank has nothing in it and nobody has chosen a loadout: the
   *  server loads it for the first engine connected to it. */
  tanksUninitialised: boolean;
  /** An engine: what it burns, as shares by volume (they sum to 1). */
  propellants: { resource: string; fraction: number }[];
  /** An engine that burns its own grain and ignores the throttle. */
  solidMotor: boolean;
  /** A tank: the engines that draw from it, the one the server would load
   *  it for first. Loading it for any other is refused. */
  tankEngines: number[];
  /** A tank: the engine it was last loaded for; 0 once loaded by hand, or
   *  if that engine has left the craft. */
  tankLoadedFor: number;
  /** A tank whose contents its definition fixes: not to be offered
   *  engine loading or another resource. */
  tankFixed: boolean;
  /** Kilograms, empty. */
  dryMass: number;
  /** Litres its tanks divide; 0 for a part with no tank. */
  tankVolume: number;
  /** The only resources its tank may be given; empty: any. */
  tankHolds: string[];
  /** Its rated electrical figures (POW-28): watts, positive for
   *  generation, negative for consumption; by the server's device kind. */
  ratedPower: { kind: number; watts: number }[];
  /** Joules; 0 for no battery. */
  batteryCapacity: number;
  /** Whether this part carries a communications antenna (COMM-18). */
  hasAntenna?: boolean;
  /** Whether relay mode is enabled at launch (COMM-4, COMM-18). */
  antennaRelay?: boolean;
  /** A procedural part: the dimensions the player has set, by key
   *  (`diameter_m`); the rest are its definition's defaults. */
  shape?: Record<string, number>;
  /** A crewed part: each seat's title (SetSeatTitle), one per seat of
   *  its definition; '' is untitled, read as "Passenger". */
  seatTitles?: string[];
  /** A landing leg, and whether it is out at launch (EDIT-38). */
  hasLeg?: boolean;
  legsExtended?: boolean;
}

/** What a stage gives when the server burns the craft stage by stage
 *  (STAGE-29). */
export interface StagePreview {
  /** m/s. */
  deltaV: number;
  /** Thrust over weight at ignition, against 9.80665 m/s²; 0 if it burns
   *  nothing. */
  twr: number;
  /** Seconds. */
  burnTime: number;
}

export interface DocTank {
  resource: string;
  /** Litres. */
  capacity: number;
  /** Insulation tier, as the server numbers it. */
  tier: number;
  /** Litres in it at launch: 0 to `capacity`. */
  amount: number;
}

export interface DocStage {
  /** Stable while the stage exists; never 0. Not its position. */
  id: number;
  parts: number[];
  /** Detached parts holding a place in the stage (not in `parts`). A
   *  stage can be removed only when it has neither. */
  looseParts: number;
  /** The server's preview; undefined until it has one. */
  preview?: StagePreview;
}

export interface CraftDoc {
  /** Changes with every change to the document. */
  revision: string;
  name: string;
  /** 0 while the craft has no parts. */
  root: number;
  /** Root first, parents before children. Detached parts are not listed. */
  parts: DocPart[];
  /** Firing order: stages[0] fires first. */
  stages: DocStage[];
  /** How many parts are detached (held, or put down unattached). */
  looseParts: number;
  launchable: boolean;
  /** Why not, in the server's words. Empty when launchable. */
  problem: string;
  /** How many steps of the document's history can be undone and redone
   *  from here; 0: the command would be refused. */
  undoSteps: number;
  redoSteps: number;
  /** What the player wrote about the craft. */
  description: string;
  /** The craft differs from what was last saved or opened (or was never
   *  saved): the server's word. */
  unsaved: boolean;
  /** The craft file it was last saved to or opened from; '' if none. */
  savedFile: string;
  /** The craft's power budget from rated figures (POW-28), the server's
   *  sums; undefined until it has one. */
  powerBudget?: { generation: number; consumption: number; storage: number };
  /** Its thermal budget from rated figures (THERM-9), watts and joules,
   *  the server's; undefined until it has one. */
  thermalBudget?: { made: number; rejectedVacuum: number; rejectedSunlit: number; coolantJ: number; evaporators: number };
  /** Why the stages have no preview; '' otherwise. */
  previewProblem: string;
}

/** A vessel's stages still to fire (VESSEL_STAGING, STAGE-40): what the
 *  live stack is built from. */
export interface LiveStagingDoc {
  vessel: number;
  /** stages[0] fires next. `looseParts` is always 0. */
  stages: DocStage[];
  /** The id of stages[0]; 0 when nothing is left to fire. */
  next: number;
  previewProblem: string;
  /** What is burning now, to the moment the next stage would fire
   *  (STAGE-60); undefined when nothing is. */
  burning?: StagePreview;
}

/** What the live stack needs of a part on the vessel: VESSEL_STRUCTURE's
 *  name and title, and what its definition (CATALOG) says it does. */
export interface LivePart {
  name: string;
  title: string;
  engine: boolean;
  solidMotor: boolean;
  decoupler: boolean;
}

/** A craft file the server keeps. Its name is its key. */
export interface CraftFileEntry {
  name: string;
  parts: number;
  stages: number;
  /** Kilograms, tanks empty. */
  dryMass: number;
  /** Kilograms as it would be launched: dry mass and starting amounts. */
  loadedMass: number;
  /** What the player wrote about it; may be empty. */
  description: string;
  /** When the file was written, seconds since 1970 (UTC); 0: unknown. */
  savedAt: number;
  /** Its Payload parts: a launcher has at least one. */
  payloadSlots: number;
  /** Its Payload Adapters: a payload craft has exactly one, and no
   *  Payload part. */
  adapters: number;
  /** Metres: the adapter's diameter when there is exactly one; else 0. */
  adapterDiameter: number;
}

/** Where parts can be sent. */
export type PartDestination =
  | { stage: number }
  /** A new stage at this index of the firing order as it is now. */
  | { newStageAt: number }
  | { unstaged: true };

export type StagingIntent =
  | { kind: 'move-parts'; parts: number[]; to: PartDestination }
  /** `to`: the index the stage has afterwards. */
  | { kind: 'move-stage'; stage: number; to: number }
  | { kind: 'add-stage'; at: number }
  | { kind: 'remove-stage'; stage: number };

// ---- What the stack draws ---------------------------------------------------

/** `solid-motor`: an engine that burns its own grain: once lit it runs to
 *  empty, whatever the throttle. */
export type StagePartKind = 'engine' | 'solid-motor' | 'decoupler' | 'engine-decoupler' | 'other';

/** One row of a stage: a part, or the members of a symmetry group that
 *  share the stage, shown and moved as one. */
export interface StageGroup {
  /** Stable across moves: named for the group's lowest part id. */
  key: string;
  kind: StagePartKind;
  title: string;
  parts: number[];
  /** Size of the whole symmetry group in the craft (1: not symmetric). */
  of: number;
}

export interface StageRow {
  id: number;
  /** Index in the firing order: 0 fires first. */
  index: number;
  groups: StageGroup[];
  partCount: number;
  /** Detached parts that keep their place here. */
  looseParts: number;
  /** The tanks this stage drops when it fires, and what else they feed
   *  (STAGE-16, STAGE-20). Empty when it drops no tank. */
  drops: StageDrop[];
  /** Its delta-v and thrust-to-weight, from the server (STAGE-29). */
  preview?: StagePreview;
  /** Its delta-v and that of every stage that fires after it, m/s: what
   *  is left from its ignition on (STAGE-60). Undefined with no preview. */
  deltaVFromHere?: number;
}

/** Tanks of one kind that one stage drops, alike in what they feed. */
export interface StageDrop {
  title: string;
  count: number;
  /** The other stages they are marked as feeding, by name
   *  (`feedStageName`), in drain order. */
  feeds: string[];
}

/**
 * What one staging event takes off the craft, for propellant: the parts
 * that leave together share their tanks (STAGE-16, STAGE-22). Named by the
 * stage in the stack whose firing drops them; the parts nothing drops are
 * one more.
 */
export interface FeedStage {
  /** The server's stage number (`DocPart.leavesWith`): the stages that
   *  fire after the one that drops it; -1: nothing drops it. */
  number: number;
  /** The stack's number of the stage that drops it (1 fires first); 0:
   *  never dropped. */
  droppedAt: number;
  /** The liquid engines that leave with it: what a mark on a tank feeds. */
  engines: { title: string; count: number }[];
  /** How many tank parts leave with it. */
  tanks: number;
}

/** "what stage 2 drops", "what is never dropped". */
export function feedStageName(s: Pick<FeedStage, 'droppedAt'>): string {
  return s.droppedAt > 0 ? `what stage ${s.droppedAt} drops` : 'what is never dropped';
}

/**
 * Why there is nothing to draw, or `ready`.
 *   offline   no server address is known
 *   waiting   connected or connecting; the topic has not answered
 *   none      the server has no craft open
 */
export type StagingStatus = 'offline' | 'waiting' | 'none' | 'ready';

/** What the stack can ask for. In the editor the commands act on the
 *  document; in flight on the vessel the stack shows. */
export interface StagingOps {
  act(intent: StagingIntent): void;
  dismissRefusal(): void;
  /** Light these parts in the scene; an empty list clears. */
  highlight(parts: number[]): void;
}

export interface StagingModel {
  mode: 'design' | 'live';
  status: StagingStatus;
  /** The data is from a lost connection. */
  stale: boolean;
  /** Firing order: stages[0] fires first. */
  stages: StageRow[];
  /** Parts that could fire and are in no stage. */
  unstaged: StageGroup[];
  /** Parts in the craft, and how many of them can be staged. */
  partCount: number;
  stageableCount: number;
  looseParts: number;
  /** The craft's delta-v, every stage's together (STAGE-60); undefined
   *  until the server has burnt the craft, or when it cannot be. */
  deltaV?: number;
  /** Why the stages have no delta-v (STAGE-52); '' otherwise. */
  previewProblem: string;
  /** A command is on its way: the stack holds still until it is answered. */
  busy: boolean;
  /** Why the last command was not carried out; null when it was. */
  refusal: string | null;
  /** Live: the id of the stage that fires next; undefined in the editor
   *  and when nothing is left to fire (STAGE-40). */
  next?: number;
  /** Live: what is burning now, to the moment the next stage would fire
   *  (STAGE-60); undefined in the editor and when nothing is. */
  burning?: StagePreview;
}

/** The launch state of a craft being designed, for the view around the
 *  stack. */
export interface CraftStatus {
  launchable: boolean;
  /** One sentence; empty when launchable. */
  problem: string;
  looseParts: number;
  /** The craft has no parts yet: an empty state, not a fault. */
  empty: boolean;
}

/** "3 stages", for a section's headline. */
/** Delta-v as the old stack wrote it: whole metres a second, thousands
 *  grouped; a dash for none (STAGE-60). */
export function fmtDeltaV(v: number | undefined): string {
  if (v === undefined || !Number.isFinite(v) || v <= 0) return '—';
  return Math.round(v).toLocaleString('en-US');
}

/** Thrust-to-weight as the old stack wrote it: two decimals below 10, one
 *  below 100, none above; a dash for a stage that burns nothing. */
export function fmtTwr(v: number | undefined): string {
  if (v === undefined || !Number.isFinite(v) || v <= 0) return '—';
  if (v >= 100) return String(Math.round(v));
  if (v >= 10) return v.toFixed(1);
  return v.toFixed(2);
}

export function stagingHeadline(m: Pick<StagingModel, 'status' | 'stages' | 'unstaged' | 'stageableCount'> & Partial<Pick<StagingModel, 'deltaV'>>): string {
  if (m.status !== 'ready') return m.status === 'waiting' ? '' : m.status === 'offline' ? 'No server' : 'No craft';
  if (m.stageableCount === 0 && m.stages.length === 0) return 'Nothing to stage';
  const filled = m.stages.filter((s) => s.partCount > 0).length;
  const loose = m.unstaged.reduce((n, g) => n + g.parts.length, 0);
  const stages = `${filled} ${filled === 1 ? 'stage' : 'stages'}`;
  const counted = loose > 0 ? `${stages}, ${loose} not staged` : stages;
  return m.deltaV !== undefined && m.deltaV > 0 ? `${counted}  Δv ${fmtDeltaV(m.deltaV)} m/s` : counted;
}

/** Whether the stack has anything to draw: a stage, a part in no stage,
 *  or a part that could be staged. */
export function stackShown(model: StagingModel): boolean {
  return model.status === 'ready' && (model.stages.length > 0 || model.unstaged.length > 0 || model.stageableCount > 0);
}
