import type { PartDef } from '../craft/part-info';
// The tank loadout of a craft in the editor, as Nova's views know it.
// Nothing here is the wire (see staging/wire.ts, the one adapter).
//
// A tank volume is litres the craft divides between resources. Each
// division is a tank: a resource, a capacity, an insulation tier, and the
// amount it starts with; the tanks together are the volume's loadout.
// Insulation takes room too: a tank's footprint in the tank volume is its
// capacity times (1 + its tier's volume penalty), and a loadout fits when
// the footprints together are no more than the volume. That rule
// is the server's; the UI uses it to draw the bar and to say how much is
// free, and lets the server be the one to refuse.

import type { DocTank, FeedStage, StagingStatus } from '../staging/model';

export interface CatalogResource {
  /** The key used wherever a resource is named. */
  name: string;
  /** For a readout; may be empty. */
  abbreviation: string;
  /** kg per litre; 0 for what has no mass (electric charge). */
  density: number;
  /** It boils off unless cooled. */
  cryogenic: boolean;
  /** Fraction of a tank's capacity lost per second, uncooled, under
   *  plain insulation. */
  boiloffPerSecond: number;
  /** A tank can hold it. False for electric charge. */
  fluid: boolean;  /** What each insulation tier does for a tank of it, by tier; empty
   *  for a resource that does not boil off. Per stage of the cooler
   *  (index 0: off): the share of the tank's capacity lost a day, and
   *  the cooler's power and heat in watts per litre of capacity. */
  insulation: { tier: number; stages: { boiloffPerDay: number; powerPerLitre: number; heatPerLitre: number }[] }[];
}

export interface CatalogTier {
  tier: number;
  /** Fraction of a tank's capacity its insulation takes of the tank volume. */
  volumePenalty: number;
  /** Highest cryocooler stage a tank of this tier can run; 0: passive. */
  coolingMaxStage: number;
  /** What a player calls the tier, and the short form. */
  name: string;
  abbreviation: string;
  /** The share of a resource's boil-off a tank of this tier still loses
   *  with its cooler at each stage: [0] off, the last at full. */
  boiloffFraction: number[];
}

export interface CatalogDoc {
  resources: CatalogResource[];
  tiers: CatalogTier[];
  /** Every part the server simulates, by name (EDIT-36, ENG-22). */
  parts?: Map<string, PartDef>;
}

export type LoadoutTank = DocTank;

/** One row of the editor: a part with a tank volume, or the members of a
 *  symmetry group that are loaded alike, shown and changed as one. Its
 *  `tanks` are the volume's loadout. */
export interface TankGroup {
  /** Named for the group's lowest part id. */
  key: string;
  parts: number[];
  title: string;
  /** Size of the whole symmetry group in the craft (1: not symmetric). */
  of: number;
  /** Litres, each part. */
  volume: number;
  /** The only resources it may be given; empty: any. */
  holds: string[];
  /** Kilograms, each part. */
  dryMass: number;
  tanks: LoadoutTank[];
  /** Not loaded yet: nothing in it, and no loadout chosen. The server
   *  loads it for the first engine connected to it. */
  uninitialised: boolean;
  /** The player emptied it (TANK-39): no tanks, and not waiting to be
   *  loaded. It launches empty and nothing loads it until Automatic. */
  emptied: boolean;
  /** The engines that draw from it (part ids), the server's choice
   *  first: the first is the one automatic loading would take, and a
   *  balance is accepted for exactly these. */
  engines: number[];
  /** The engine it was last balanced for; 0 once loaded by hand, or if
   *  that engine has left the craft. */
  loadedFor: number;
  /** Its contents are fixed by its definition: it is offered neither an
   *  engine nor another resource. */
  fixed: boolean;
  /** The stage that takes it off the craft, as a stage number; -1: none. */
  leavesWith: number;
  /** The other stages it is marked as feeding, as stage numbers. */
  feeds: number[];
}

/** An engine of the craft a tank could be loaded for, or the members of a
 *  symmetry group of them that fire together: one row of the choice. */
export interface EngineGroup {
  key: string;
  /** The part to name in the command: the group's first. */
  engine: number;
  parts: number[];
  title: string;
  /** Its place in the firing order, 1 first; 0: in no stage, never fires. */
  stage: number;
  /** What it burns, shares by volume (they sum to 1). */
  propellants: { resource: string; fraction: number }[];
}

export interface LoadoutModel {
  /** As the staging stack's: why there is nothing to draw, or `ready`. */
  status: StagingStatus;
  stale: boolean;
  tanks: TankGroup[];
  /** Undefined until the server has sent it: the editor can show a
   *  loadout without it, and change one only with it. */
  catalog: CatalogDoc | undefined;
  /** The tank whose change is on its way; null when none is. */
  pending: string | null;
  /** Why the last change was not made, and to which tank. */
  refusal: { tank: string; text: string } | null;
  /** Load every part of the group this way; an empty list empties it
   *  (the player's choice: nothing loads it again). */
  apply(group: TankGroup, tanks: LoadoutTank[]): void;
  /** Hand the group back to automatic loading (for the engine that draws
   *  from it, if one does; a fixed part's own contents). */
  automatic(tank: TankGroup): void;
  /** The craft's stages for propellant, in drain order: what a tank can
   *  be marked as feeding (all but its own) and what each would reach. */
  feedStages: FeedStage[];
  /** Mark every part of the group as feeding these stages (numbers), in
   *  place of the marks it has; an empty list removes them. */
  setFeeds(tank: TankGroup, stages: number[]): void;
  /** The liquid engines of the craft, first to fire first. Which of them
   *  draw from a tank is the tank's to say (`TankGroup.engines`). */
  engines: EngineGroup[];
  /** Solid motors on the craft: they burn their own grain and load no tank. */
  solidMotors: number;
  /** Balance every part of the group for an engine: what it burns, in
   *  its proportions, filling the tank. Insulation chosen for a resource
   *  that stays is kept. `engine`: the part. */
  loadForEngine(tank: TankGroup, engine: number): void;
  dismissRefusal(): void;
  /** Light these parts in the scene; an empty list clears. */
  highlight(parts: number[]): void;
}
