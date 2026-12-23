// TEMPORARY (see world.ts). A stand-in for a vessel's heat, for looking at
// VESSEL_THERMAL in a browser: a fuel cell and an RTG at fixed figures, two
// radiators, a tank of ammonia and an evaporator. The loop's own rules are
// kept (specs/design/thermal.md THERM-7, THERM-8): the coolant warms and
// cools at exact rates between exact events, and ammonia boils in steps of
// a litre. Nothing here is tied to the mock's electrical bus.

import { levelAt, type CommandOutcome, type Level } from './power';

/** Ammonia, as data/Resources/Nova.toml gives it: J/L from cold to warm,
 *  and J/L to evaporate. */
export const HELD_J_PER_L = 0.6 * 4700 * 40;
const BOILED_J_PER_L = 0.6 * 1_200_000;
const EVAPORATOR_W = 25_000;
const RTG = { heat: 1875, passive: 1800, outlet: 75, thermalMass: 2000, maxTempC: 525, maxPassive: 1800, maxOutlet: 3000 };

/** The parts a thermal fixture puts on the flight script's vessel. */
export const THERMAL_PARTS = { cell: 13, rtg: 12, radiator: 20, shaded: 21, tank: 22, evaporator: 23 } as const;

export interface ThermalSetup {
  /** The fuel cell's heat with nothing to hold it back, watts. */
  cell: number;
  /** The lit radiator's rating now, and at its best; the other's too. */
  lit: number;
  best: number;
  litres: number;
  /** 0 cold, 1 all warm. */
  warm: number;
}

/** How a thermal fixture starts (`/nova-mock/thermal?name=`). */
export const THERMAL_FIXTURES: Record<string, ThermalSetup> = {
  // More heat than the radiators take: the coolant warms (THERM-7).
  warming: { cell: 2125, lit: 700, best: 1000, litres: 100, warm: 0.41 },
  // The load gone down again: the radiators cool it with what they spare.
  cooling: { cell: 400, lit: 700, best: 1000, litres: 100, warm: 0.8 },
  // All warm: the cell is held to what the radiators take (POW-14).
  full: { cell: 2125, lit: 700, best: 1000, litres: 100, warm: 1 },
  // No ammonia aboard: no coolant (THERM-1).
  dry: { cell: 2125, lit: 700, best: 1000, litres: 0, warm: 0 },
};

export class MockThermal {
  on = false;
  private litres: number;
  /** What the capacity is of: a litre behind at most (THERM-8). */
  private stepped: number;
  private cold: Level;
  private boiling = 0;
  private cell = 0;
  private rejecting = 0;

  constructor(private readonly setup: ThermalSetup, private ut: number) {
    this.litres = this.stepped = setup.litres;
    this.cold = { value: (1 - setup.warm) * this.capacity, rate: 0, ut };
    this.solve();
  }

  private get capacity(): number {
    return this.stepped * HELD_J_PER_L;
  }
  private get radiators(): number {
    return this.setup.lit + this.setup.best;
  }

  /** The rates from now on. */
  private solve(): void {
    const { ut, capacity } = this;
    const warm = this.cold.value < capacity;
    const wanted = this.setup.cell + RTG.outlet;
    const excess = wanted - this.radiators;
    this.boiling = !this.on || this.litres <= 0 ? 0 : warm ? EVAPORATOR_W : Math.min(EVAPORATOR_W, Math.max(0, excess));
    // With nowhere for its heat to go the cell is held back.
    const room = this.cold.value > 0 || this.boiling > 0;
    this.cell = excess > 0 && !room ? this.radiators - RTG.outlet : this.setup.cell;
    const made = this.cell + RTG.outlet;
    this.rejecting = warm ? this.radiators : Math.min(made, this.radiators);
    this.cold = { ...this.cold, ut, rate: this.rejecting + this.boiling - made };
    if (Math.abs(this.cold.rate) < 1e-9 || capacity === 0) this.cold.rate = 0;
  }

  /** UT of the next change of rate or of capacity. */
  nextEvent(): number {
    const { value, rate, ut } = this.cold;
    const bound = rate < 0 ? value / -rate : rate > 0 ? (this.capacity - value) / rate : Infinity;
    const step = this.boiling > 0 ? ((this.litres - Math.max(0, this.stepped - 1)) * BOILED_J_PER_L) / this.boiling : Infinity;
    return ut + Math.min(bound, step);
  }

  /** Bring it to `ut`, no later than its next event. */
  settle(ut: number): void {
    const due = ut >= this.nextEvent() - 1e-6;
    this.litres = Math.max(0, this.litres - (this.boiling * (ut - this.ut)) / BOILED_J_PER_L);
    let value = levelAt(this.cold, ut, 0, this.capacity);
    this.ut = ut;
    if (due) {
      if (value < 1) value = 0;
      if (this.capacity - value < 1) value = this.capacity;
      if (this.boiling > 0 && this.litres <= Math.max(0, this.stepped - 1) + 1e-6) {
        const left = value / this.capacity;
        this.stepped = this.litres < 1e-6 ? (this.litres = 0) : this.litres;
        value = left * this.capacity;
      }
    }
    this.cold = { ...this.cold, value, ut };
    this.solve();
  }

  /** Litres in its tank now, and how fast they go. */
  tank(): { value: number; rate: number; ut: number } {
    return { value: this.litres, rate: -this.boiling / BOILED_J_PER_L || 0, ut: this.ut };
  }

  setEvaporator(parts: readonly number[], on: boolean): CommandOutcome {
    if (!parts.length) return { status: 'invalid', message: 'no evaporator named' };
    if (parts.some((p) => p !== THERMAL_PARTS.evaporator)) return { status: 'unknown-target', message: 'that part is not an evaporator' };
    this.on = on;
    this.solve();
    return { status: 'ok', parts: [...parts] };
  }

  payload(vessel: number) {
    const { capacity, setup } = this;
    const radiator = (part: number, rating: number) => ({
      part, rejecting: (this.rejecting * rating) / this.radiators, capacity: rating, rated: setup.best, pump: 0, out: true,
    });
    return {
      vessel,
      rtgs: [{ part: THERMAL_PARTS.rtg, ...RTG, held: { ut: this.ut, value: 0.96 * RTG.thermalMass * RTG.maxTempC, rate: 0, min: 0, max: RTG.thermalMass * RTG.maxTempC } }],
      radiators: [radiator(THERMAL_PARTS.radiator, setup.lit), radiator(THERMAL_PARTS.shaded, setup.best)],
      made: this.cell + RTG.outlet,
      rejecting: this.rejecting,
      capacity: this.radiators,
      coolant: capacity > 0 ? { litres: this.stepped, capacity, cold: { ...this.cold, min: 0, max: capacity } } : undefined,
      evaporators: [{
        part: THERMAL_PARTS.evaporator, on: this.on, cooling: this.boiling, rated: EVAPORATOR_W, litresPerS: this.boiling / BOILED_J_PER_L,
      }],
      fuelCells: [{ part: THERMAL_PARTS.cell, heat: this.cell, heldBack: this.cell < this.setup.cell }],
    };
  }
}
