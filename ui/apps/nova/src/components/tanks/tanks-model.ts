// What the tanks panel draws, independent of where the numbers come from.
// Two adapters produce it: TanksViewLegacy (per-part topics published by the
// KSP mod through Dragonglass) and TanksViewServer (nova-server's topic
// channel). TanksView renders it and knows about neither.

export interface TankCooling {
  /** Insulation tier index: 0 MLI, 1 HVY, 2 BAC, 3 ZBO. */
  tier: number;
  stage: number;
  /** 0 when there is no cryocooler to switch. */
  maxStage: number;
  /** Advance to the next stage, wrapping to off. */
  cycle(): void;
}

/** One resource on one part, summed over that part's tank slices. */
export interface TankResourceRow {
  resourceId: string;
  /** Litres. */
  contents: number;
  capacity: number;
  /** Litres per second, negative when draining. */
  rate: number;
  /** Boil-off, litres per day, and the capacity of the slices it comes from. */
  boiloffLitresPerDay: number;
  boiloffCapacity: number;
  /** Present when the slice has insulation above the MLI baseline. */
  cooling?: TankCooling;
}

export interface TankPartModel {
  id: string;
  title: string;
  resources: TankResourceRow[];
}
