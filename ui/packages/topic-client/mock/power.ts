// TEMPORARY (see world.ts). A vessel's electrical bus, as nova-server keeps
// it (specs/design/power.md; server/nova-server/src/resources.rs, topics.rs),
// re-stated small enough to read, so the power view can be developed with no
// server. It is exact between events, as the server is: every level is a
// ramp (value, rate, ut), and the rates change only at an event of the bus.
//
// What it does, by rule:
//   POW-1   one bus per vessel, no wiring
//   POW-2   generation is used before batteries; surplus charges them;
//           once they are full the generators are turned down
//   POW-4   each battery charges and discharges within its rate; together
//           they give at most the sum of the rates of those holding charge
//   POW-6   batteries (all of one stage here) discharge in proportion to
//           the charge each holds and charge in proportion to the room left
//   POW-7   a battery's low alarm, raised at 10 %, cleared at 15 %
//   POW-8   a gauge per battery and for the bus: below 30 % caution, below
//           10 % alert; a level exactly on a threshold is below it while
//           it is falling
//   POW-12  a panel that unfolds is folded at launch, moves over its
//           animation, makes power only once extended, and goes on making
//           it while it folds
//   POW-13  an RTG's output now, when new, and its loss over a Kerbin year
//   POW-15  a fuel cell switched on below 20 % of the batteries' total and
//           off above 80 %; with no battery, always on
//   POW-16  its manifold of reactants, refilled from a tenth to full
//   POW-18  a shortage is served by class (avionics and coolers first, then
//           lights and test loads), the same fraction within a class
//   POW-21  a 1000 W test load per command part, switched by the player
//   POW-41  a fuel cell is turned down before panels and RTGs
//
// Simplifications, none of which a view can tell apart from the server:
// the sun is a fixed day-and-night schedule; a panel's layout share is 1
// (POW-40, as the server without KSP); the RTG does not step down while
// the mock runs (a step is 46 days); a manifold refills from its stage's
// tanks without their levels moving; a cooler short of power does not
// change its tank's boil-off.

import { MOCK_CATALOG } from './craft';

/** A Kerbin year, and the RTG's half-life, seconds (POW-13). */
export const KERBIN_YEAR_SECONDS = 9_203_545;
export const RTG_HALF_LIFE_SECONDS = 32_032 * 86_400;

/** The gauge levels (POW-8), the low alarm (POW-7). */
export const GAUGE_CAUTION = 0.3;
export const GAUGE_ALERT = 0.1;
export const LOW_BELOW = 0.1;
export const OK_ABOVE = 0.15;

/** 0 nominal, 1 caution, 2 alert: ChargeGauge. */
export type Gauge = 0 | 1 | 2;

/** A level that moves at a constant rate from `ut`. */
export interface Level {
  value: number;
  rate: number;
  ut: number;
}

export interface MockBattery extends Level {
  capacity: number;
  maxRate: number;
  low: boolean;
  gauge: Gauge;
}

export interface MockDeploy extends Level {
  /** The animation's length, seconds; 0 moves at once (POW-42). */
  seconds: number;
  retractable: boolean;
}

export interface MockManifold extends Level {
  capacity: number;
  refilling: boolean;
  /** Litres a second while refilling. */
  refillRate: number;
  /** Its stage has tanks with its reactants: it can be refilled. */
  fed: boolean;
}

export interface MockFuelCell {
  watts: number;
  startBelow: number;
  stopAbove: number;
  /** The controller has it switched on. */
  running: boolean;
  /** Litres a second of the mix at full output. */
  reactants: number;
  /** The share of its output there is room for the heat of (POW-14). */
  heatRoom: number;
  manifold: MockManifold;
}

/** What one part has on the bus. Each is optional. */
export interface MockPower {
  /** Avionics, watts (POW-19). */
  avionics?: number;
  testLoad?: { watts: number; on: boolean };
  light?: number;
  battery?: MockBattery;
  rtg?: { newPower: number; factor: number };
  solar?: { watts: number; deploy?: MockDeploy };
  fuelCell?: MockFuelCell;
  /** What the last solve gave it: watts, all positive. */
  out: PowerOut;
}

export interface PowerOut {
  avionics: number;
  testLoad: number;
  light: number;
  rtg: number;
  solar: number;
  solarAvailable: number;
  cell: number;
  cellHeldBack: boolean;
  /** The cryocooler on its tanks, and what it would draw at its stages. */
  cooler: number;
  coolerRated: number;
  /** The share of its rated draw the cooler gets. */
  coolerFraction: number;
}

export const noOutput = (): PowerOut => ({
  avionics: 0, testLoad: 0, light: 0, rtg: 0, solar: 0, solarAvailable: 0, cell: 0, cellHeldBack: false, cooler: 0, coolerRated: 0, coolerFraction: 0,
});

/** What the solver needs of a part: its power and its cooled tanks. */
export interface PowerPart {
  id: number;
  title: string;
  power?: MockPower;
  tanks: { resource: string; capacity: number; tier: number; coolingStage: number; coolingMaxStage: number }[];
}

const EPS = 1e-9;

export function levelAt(l: Level, ut: number, min = 0, max = Infinity): number {
  return Math.max(min, Math.min(max, l.value + l.rate * (ut - l.ut)));
}

/** Set a level's rate from `ut`, keeping its anchor when the rate is the
 *  same, so that an unchanged ramp is sent unchanged. */
function setRate(l: Level, rate: number, ut: number, min = 0, max = Infinity): boolean {
  const r = Math.abs(rate) < 1e-12 ? 0 : rate;
  if (r === l.rate) return false;
  l.value = levelAt(l, ut, min, max);
  l.ut = ut;
  l.rate = r;
  return true;
}

function snap(l: Level, ut: number, to: number): void {
  l.value = to;
  l.ut = ut;
}

/** A cooled tank's cooler, watts, at the stage it is set to: what the
 *  catalogue says its tier costs per litre (topic-protocol §5.5). */
export function coolerWatts(s: PowerPart['tanks'][number]): { power: number; heat: number } {
  if (s.coolingMaxStage === 0 || s.coolingStage === 0) return { power: 0, heat: 0 };
  const r = MOCK_CATALOG.resources.find((x) => x.name === s.resource);
  const stage = r?.insulation[s.tier]?.stages[s.coolingStage];
  return stage ? { power: stage.powerPerLitre * s.capacity, heat: stage.heatPerLitre * s.capacity } : { power: 0, heat: 0 };
}

export const hasCooler = (p: PowerPart): boolean => p.tanks.some((s) => s.coolingMaxStage > 0);
export const onBus = (p: PowerPart): boolean => !!p.power || hasCooler(p);

/** Is a panel making power: fixed, extended, or still folding (POW-12)? */
export function generating(d: MockDeploy | undefined, ut: number): boolean {
  if (!d) return true;
  if (d.rate < 0) return true;
  return d.rate === 0 && levelAt(d, ut, 0, 1) >= 1;
}

/** A gauge (POW-8): exactly on a threshold counts as below while falling. */
export function gaugeOf(level: number, capacity: number, rate: number): Gauge {
  if (capacity <= 0) return 0;
  const f = level / capacity;
  if (rate < 0) return f <= GAUGE_ALERT + EPS ? 2 : f <= GAUGE_CAUTION + EPS ? 1 : 0;
  return f < GAUGE_ALERT - EPS ? 2 : f < GAUGE_CAUTION - EPS ? 1 : 0;
}

/** Share `total` among items in proportion to `weight`, none above its
 *  `cap` (water-filling). */
function share(total: number, items: { weight: number; cap: number }[]): number[] {
  const out = items.map(() => 0);
  let left = total;
  let open = items.map((it, i) => (it.weight > 0 && it.cap > 0 ? i : -1)).filter((i) => i >= 0);
  for (let guard = 0; guard < 64 && left > 1e-12 && open.length > 0; guard++) {
    const w = open.reduce((a, i) => a + items[i].weight, 0);
    let capped = false;
    for (const i of open) {
      if ((left * items[i].weight) / w >= items[i].cap - out[i]) capped = true;
    }
    if (!capped) {
      for (const i of open) out[i] += (left * items[i].weight) / w;
      left = 0;
      break;
    }
    // Fill those that reach their cap, and share the rest among the others.
    const next: number[] = [];
    let used = 0;
    for (const i of open) {
      const want = (left * items[i].weight) / w;
      if (want >= items[i].cap - out[i]) {
        used += items[i].cap - out[i];
        out[i] = items[i].cap;
      } else next.push(i);
    }
    left -= used;
    open = next;
  }
  return out;
}

export interface BusState {
  /** The batteries together: capacity, and the gauge (POW-8). */
  capacity: number;
  gauge: Gauge;
}

/**
 * The bus of one vessel. `parts` are its parts (only those on the bus are
 * read); `sunlit` says whether the vessel is in sunlight now.
 */
export class MockBus {
  gauge: Gauge = 0;

  constructor(readonly parts: () => PowerPart[]) {}

  private powered(): PowerPart[] {
    return this.parts().filter(onBus);
  }

  private batteries(): MockBattery[] {
    return this.powered().flatMap((p) => (p.power?.battery ? [p.power.battery] : []));
  }

  /** Charge of every battery together, joules, at `ut`; and its rate. */
  total(ut: number): { level: number; capacity: number; rate: number } {
    let level = 0;
    let capacity = 0;
    let rate = 0;
    for (const b of this.batteries()) {
      level += levelAt(b, ut, 0, b.capacity);
      capacity += b.capacity;
      rate += b.rate;
    }
    return { level, capacity, rate };
  }

  bus(): BusState | undefined {
    const bs = this.batteries();
    return bs.length ? { capacity: bs.reduce((a, b) => a + b.capacity, 0), gauge: this.gauge } : undefined;
  }

  /**
   * Bring the bus to `ut`: settle what has reached a bound, switch what a
   * threshold switches, and solve again until nothing more switches.
   */
  settle(ut: number, sunlit: boolean): void {
    for (let guard = 0; guard < 8; guard++) {
      this.solve(ut, sunlit);
      if (!this.switches(ut)) return;
    }
    this.solve(ut, sunlit);
  }

  /** The discrete states, at `ut`: true if any changed. */
  private switches(ut: number): boolean {
    let changed = false;
    for (const p of this.powered()) {
      const pw = p.power;
      if (!pw) continue;
      const b = pw.battery;
      if (b) {
        const level = levelAt(b, ut, 0, b.capacity);
        if (level <= b.capacity * EPS && b.value !== 0 && b.rate <= 0) { snap(b, ut, 0); }
        if (level >= b.capacity * (1 - EPS) && b.value !== b.capacity && b.rate >= 0) { snap(b, ut, b.capacity); }
        const g = gaugeOf(level, b.capacity, b.rate);
        if (g !== b.gauge) { b.gauge = g; changed = true; }
        const f = level / b.capacity;
        if (!b.low && f <= LOW_BELOW + EPS && b.rate <= 0) { b.low = true; changed = true; }
        if (b.low && f >= OK_ABOVE - EPS) { b.low = false; changed = true; }
      }
      const d = pw.solar?.deploy;
      if (d && d.rate !== 0) {
        const at = levelAt(d, ut, 0, 1);
        if ((d.rate > 0 && at >= 1 - EPS) || (d.rate < 0 && at <= EPS)) {
          snap(d, ut, d.rate > 0 ? 1 : 0);
          d.rate = 0;
          changed = true;
        }
      }
      const cell = pw.fuelCell;
      if (cell) {
        const m = cell.manifold;
        const at = levelAt(m, ut, 0, m.capacity);
        if (m.refilling && at >= m.capacity * (1 - EPS)) { snap(m, ut, m.capacity); m.refilling = false; changed = true; }
        if (!m.refilling && m.fed && at <= m.capacity * (0.1 + EPS) && m.rate <= 0) { m.refilling = true; changed = true; }
        if (at <= m.capacity * EPS && m.value !== 0 && m.rate <= 0) snap(m, ut, 0);
      }
    }
    // The fuel cells' controller, on the batteries' total (POW-15).
    const t = this.total(ut);
    const f = t.capacity > 0 ? t.level / t.capacity : 0;
    for (const p of this.powered()) {
      const cell = p.power?.fuelCell;
      if (!cell) continue;
      const want = t.capacity <= 0
        ? true
        : cell.running
          ? !(f >= cell.stopAbove - EPS && t.rate >= 0)
          : f <= cell.startBelow + EPS && t.rate <= 0 || f < cell.startBelow - EPS;
      if (want !== cell.running) { cell.running = want; changed = true; }
    }
    const g = gaugeOf(t.level, t.capacity, t.rate);
    if (g !== this.gauge) { this.gauge = g; changed = true; }
    return changed;
  }

  /** Every flow on the bus at `ut`, from the devices' states. */
  private solve(ut: number, sunlit: boolean): void {
    const parts = this.powered();
    for (const p of parts) if (!p.power) p.power = { out: noOutput() };
    // Producers by curtail rank (POW-41): panels and RTGs, then fuel cells.
    let rank0 = 0;
    let rank1 = 0;
    for (const p of parts) {
      const pw = p.power!;
      const o = pw.out;
      o.solarAvailable = pw.solar && sunlit && generating(pw.solar.deploy, ut) ? pw.solar.watts : 0;
      rank0 += o.solarAvailable;
      if (pw.rtg) rank0 += pw.rtg.newPower * pw.rtg.factor;
      const cell = pw.fuelCell;
      if (cell && cell.running && (levelAt(cell.manifold, ut, 0, cell.manifold.capacity) > cell.manifold.capacity * EPS || cell.manifold.refilling)) rank1 += cell.watts * cell.heatRoom;
    }
    // Loads by class (POW-18).
    let high = 0;
    let low = 0;
    for (const p of parts) {
      const pw = p.power!;
      pw.out.coolerRated = p.tanks.reduce((a, s) => a + coolerWatts(s).power, 0);
      high += (pw.avionics ?? 0) + pw.out.coolerRated;
      low += (pw.light ?? 0) + (pw.testLoad?.on ? pw.testLoad.watts : 0);
    }
    const batteries = parts.filter((p) => p.power!.battery).map((p) => p.power!.battery!);
    const level = (b: MockBattery) => levelAt(b, ut, 0, b.capacity);
    const discharge = batteries.reduce((a, b) => a + (level(b) > b.capacity * EPS ? b.maxRate : 0), 0);
    const charge = batteries.reduce((a, b) => a + (level(b) < b.capacity * (1 - EPS) ? b.maxRate : 0), 0);
    const can = rank0 + rank1 + discharge;
    const fh = high > 0 ? Math.min(1, can / high) : 1;
    const fl = low > 0 ? Math.min(1, Math.max(0, can - fh * high) / low) : 1;
    const demand = fh * high + fl * low;
    // Producers run as hard as their output is taken, by a load or a
    // battery charging; batteries are drawn on last (POW-2, POW-41).
    const taken = Math.min(rank0 + rank1, demand + charge);
    const used0 = Math.min(rank0, taken);
    const used1 = taken - used0;
    const k0 = rank0 > 0 ? used0 / rank0 : 0;
    const k1 = rank1 > 0 ? used1 / rank1 : 0;
    const net = taken - demand;
    const rates = net >= 0
      ? share(net, batteries.map((b) => ({ weight: b.capacity - level(b), cap: b.maxRate })))
      : share(-net, batteries.map((b) => ({ weight: level(b), cap: b.maxRate }))).map((x) => -x);
    batteries.forEach((b, i) => setRate(b, rates[i], ut, 0, b.capacity));
    for (const p of parts) {
      const pw = p.power!;
      const o = pw.out;
      o.avionics = (pw.avionics ?? 0) * fh;
      o.coolerFraction = fh;
      o.cooler = o.coolerRated * fh;
      o.light = (pw.light ?? 0) * fl;
      o.testLoad = pw.testLoad?.on ? pw.testLoad.watts * fl : 0;
      o.solar = o.solarAvailable * k0;
      o.rtg = pw.rtg ? pw.rtg.newPower * pw.rtg.factor * k0 : 0;
      const cell = pw.fuelCell;
      if (cell) {
        const m = cell.manifold;
        const gives = cell.running && (levelAt(m, ut, 0, m.capacity) > m.capacity * EPS || m.refilling);
        o.cell = gives ? cell.watts * cell.heatRoom * k1 : 0;
        o.cellHeldBack = gives && cell.heatRoom < 1 && k1 >= 1 - EPS;
        const burn = cell.watts > 0 ? (o.cell / cell.watts) * cell.reactants : 0;
        setRate(m, (m.refilling ? m.refillRate : 0) - burn, ut, 0, m.capacity);
      }
    }
  }

  /** The next UT after `ut` at which something on the bus switches. */
  nextEvent(ut: number): number {
    let next = Infinity;
    const at = (level: number, rate: number, target: number): void => {
      if (rate === 0) return;
      const t = ut + (target - level) / rate;
      if (t > ut + 1e-9) next = Math.min(next, t);
    };
    for (const p of this.powered()) {
      const pw = p.power;
      if (!pw) continue;
      const b = pw.battery;
      if (b && b.rate !== 0) {
        const level = levelAt(b, ut, 0, b.capacity);
        for (const f of [0, GAUGE_ALERT, OK_ABOVE, GAUGE_CAUTION, 1]) at(level, b.rate, f * b.capacity);
      }
      const d = pw.solar?.deploy;
      if (d && d.rate !== 0) at(levelAt(d, ut, 0, 1), d.rate, d.rate > 0 ? 1 : 0);
      const m = pw.fuelCell?.manifold;
      if (m && m.rate !== 0) {
        const level = levelAt(m, ut, 0, m.capacity);
        for (const f of [0, 0.1, 1]) at(level, m.rate, f * m.capacity);
      }
    }
    const t = this.total(ut);
    if (t.capacity > 0 && t.rate !== 0) {
      const cells = this.powered().flatMap((p) => (p.power?.fuelCell ? [p.power.fuelCell] : []));
      const marks = [GAUGE_ALERT, GAUGE_CAUTION, ...cells.flatMap((c) => [c.startBelow, c.stopAbove])];
      for (const f of marks) at(t.level, t.rate, f * t.capacity);
    }
    return next;
  }

  /** The VESSEL_POWER entry of one part, in protobuf-es init form. */
  entry(p: PowerPart) {
    const pw = p.power ?? { out: noOutput() };
    const o = pw.out;
    const neg = (x: number) => (x === 0 ? 0 : -x);
    const devices: object[] = [];
    const device = (kind: number, rated: number, power: number, on: boolean, more: object = {}) =>
      devices.push({ kind, power, ratedPower: rated, on, availablePower: rated, ...more });
    if (pw.avionics) device(KIND.LOAD, pw.avionics, neg(o.avionics), true);
    if (pw.testLoad) device(KIND.TEST_LOAD, pw.testLoad.watts, neg(o.testLoad), pw.testLoad.on);
    if (pw.light) device(KIND.LIGHT, pw.light, neg(o.light), true);
    if (pw.rtg) {
      const now = pw.rtg.newPower * pw.rtg.factor;
      device(KIND.RTG, now, o.rtg, true, {
        rtg: { newPower: pw.rtg.newPower, yearLoss: now * (1 - Math.pow(2, -KERBIN_YEAR_SECONDS / RTG_HALF_LIFE_SECONDS)) },
      });
    }
    if (pw.solar) {
      const d = pw.solar.deploy;
      device(KIND.SOLAR_PANEL, pw.solar.watts, o.solar, o.solarAvailable > 0, {
        availablePower: o.solarAvailable,
        deploy: d
          ? {
              state: d.rate > 0 ? DEPLOY.EXTENDING : d.rate < 0 ? DEPLOY.RETRACTING : d.value >= 1 ? DEPLOY.EXTENDED : DEPLOY.FOLDED,
              position: { ut: d.ut, value: d.value, rate: d.rate, min: 0, max: 1 },
              retractable: d.retractable,
            }
          : undefined,
      });
    }
    const cell = pw.fuelCell;
    if (cell) {
      const m = cell.manifold;
      device(KIND.FUEL_CELL, cell.watts, o.cell, cell.running, {
        heldBack: o.cellHeldBack,
        startBelow: cell.startBelow,
        stopAbove: cell.stopAbove,
        manifold: { level: { ut: m.ut, value: m.value, rate: m.rate, min: 0, max: m.capacity }, capacity: m.capacity, refilling: m.refilling },
      });
    }
    if (hasCooler(p)) device(KIND.CRYOCOOLER, o.coolerRated, neg(o.cooler), o.coolerRated > 0);
    const b = pw.battery;
    return {
      part: p.id,
      battery: b
        ? {
            charge: { ut: b.ut, value: b.value, rate: b.rate, min: 0, max: b.capacity },
            capacity: b.capacity,
            low: b.low,
            lowBelow: LOW_BELOW * b.capacity,
            okAbove: OK_ABOVE * b.capacity,
            gauge: b.gauge,
            maxRate: b.maxRate,
          }
        : undefined,
      devices,
    };
  }

  /** Every part on the bus. */
  entries() {
    return this.powered().map((p) => this.entry(p));
  }

  // ---- The player's commands -------------------------------------------------

  /** SetSolarDeployed. Checks every part before changing any. */
  setSolarDeployed(ids: readonly number[], extended: boolean, ut: number): CommandOutcome {
    if (ids.length === 0) return { status: 'invalid', message: 'no panel named' };
    const found: { p: PowerPart; d: MockDeploy }[] = [];
    for (const id of ids) {
      const p = this.parts().find((x) => x.id === id);
      if (!p) return { status: 'unknown-target', message: `no part ${id}` };
      const d = p.power?.solar?.deploy;
      if (!d) return { status: 'unknown-target', message: `${p.title} is not a solar panel that unfolds` };
      if (!extended && !d.retractable) return { status: 'refused', message: `${p.title} cannot be retracted once extended` };
      found.push({ p, d });
    }
    const moved: number[] = [];
    for (const { p, d } of found) {
      // The old module ignored a panel that was moving.
      const at = levelAt(d, ut, 0, 1);
      if (d.rate !== 0 || at === (extended ? 1 : 0)) continue;
      snap(d, ut, at);
      if (d.seconds <= 0) {
        d.value = extended ? 1 : 0;
      } else {
        d.rate = (extended ? 1 : -1) / d.seconds;
      }
      moved.push(p.id);
    }
    return { status: 'ok', parts: moved };
  }

  /** SetTestLoad. */
  setTestLoad(id: number, on: boolean): CommandOutcome {
    const p = this.parts().find((x) => x.id === id);
    if (!p) return { status: 'unknown-target', message: `no part ${id}` };
    if (!p.power?.testLoad) return { status: 'unknown-target', message: `${p.title} has no test load` };
    const changed = p.power.testLoad.on !== on;
    p.power.testLoad.on = on;
    return { status: 'ok', parts: changed ? [id] : [] };
  }
}

export type CommandOutcome =
  | { status: 'ok'; parts: number[] }
  | { status: 'unknown-target' | 'refused' | 'invalid'; message: string };

/** PowerDeviceKind and DeployState, as numbers (nova_topics.proto). */
export const KIND = {
  LOAD: 1, GENERATOR: 2, SOLAR_PANEL: 3, FUEL_CELL: 4, CRYOCOOLER: 5, TEST_LOAD: 6, LIGHT: 7, RTG: 8,
  REACTION_WHEEL: 9, ION_ENGINE: 10, RADIATOR_PUMP: 11, LANDING_LEG: 12,
} as const;
const DEPLOY = { FIXED: 0, FOLDED: 1, EXTENDING: 2, EXTENDED: 3, RETRACTING: 4 } as const;

// ---- Power parts, for the mock's flight vessels -----------------------------

export const battery = (capacity: number, maxRate: number, fraction: number, ut: number): MockBattery => ({
  capacity, maxRate, value: capacity * fraction, rate: 0, ut, low: false, gauge: 0,
});

export const deploy = (seconds: number, retractable: boolean, extended: boolean, ut: number): MockDeploy => ({
  seconds, retractable, value: extended ? 1 : 0, rate: 0, ut,
});

/** The RTG's decay factor after `seconds` of age: 0.999 per step (POW-13). */
export function rtgFactor(seconds: number): number {
  const step = RTG_HALF_LIFE_SECONDS * Math.log2(1 / 0.999);
  return Math.pow(0.999, Math.floor(seconds / step));
}

/** The single Fuel Cell (data/Parts/Stock/FuelCell.toml). */
export const fuelCell = (ut: number, opts: { running?: boolean; manifold?: number; fed?: boolean; heatRoom?: number } = {}): MockFuelCell => ({
  watts: 2500,
  startBelow: 0.2,
  stopAbove: 0.8,
  running: opts.running ?? false,
  reactants: 0.000496 + 0.000231,
  heatRoom: opts.heatRoom ?? 1,
  manifold: {
    capacity: 1.466,
    value: 1.466 * (opts.manifold ?? 1),
    rate: 0,
    ut,
    refilling: false,
    refillRate: 0.1466,
    fed: opts.fed ?? true,
  },
});
