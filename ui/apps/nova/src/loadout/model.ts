// The tank loadout of a craft in the editor, as Nova's views know it.
// Nothing here is the wire (see staging/wire.ts, the one adapter).
//
// A tank is a volume the craft divides between resources. Each division is
// a slice: a resource, a capacity, an insulation tier. Every slice launches
// full. Insulation takes room too: a slice's footprint in the tank is its
// capacity times (1 + its tier's volume penalty), and a loadout fits when
// the footprints together are no more than the tank's volume. That rule
// is the server's; the UI uses it to draw the bar and to say how much is
// free, and lets the server be the one to refuse.

import type { DocTank, StagingStatus } from '../staging/model';

export interface CatalogResource {
  /** The key used wherever a resource is named. */
  name: string;
  /** For a readout; may be empty. */
  abbreviation: string;
  /** kg per litre; 0 for what has no mass (electric charge). */
  density: number;
  /** It boils off unless cooled. */
  cryogenic: boolean;
  /** Fraction of a slice's capacity lost per second, uncooled, under
   *  plain insulation. */
  boiloffPerSecond: number;
}

export interface CatalogTier {
  tier: number;
  /** Fraction of a slice's capacity its insulation takes of the volume. */
  volumePenalty: number;
  /** Highest cryocooler stage a slice of this tier can run; 0: passive. */
  coolingMaxStage: number;
}

export interface CatalogDoc {
  resources: CatalogResource[];
  tiers: CatalogTier[];
}

export type LoadoutSlice = DocTank;

/** One row of the editor: a tank part, or the members of a symmetry group
 *  that are loaded alike, shown and changed as one. */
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
  slices: LoadoutSlice[];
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
  /** Load every part of the group this way; an empty list restores the
   *  definition's default. */
  apply(tank: TankGroup, slices: LoadoutSlice[]): void;
  dismissRefusal(): void;
  /** Light these parts in the scene; an empty list clears. */
  highlight(parts: number[]): void;
}
