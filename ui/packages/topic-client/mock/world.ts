// TEMPORARY. A scripted stand-in for nova-server's world, for developing the
// UI in a browser before the Rust server exists. Delete with the rest of
// this directory once `nova-server` serves the topic channel.
//
// It is not a simulation. It keeps tank levels as (value, rate, ut), finds
// the exact UT at which a tank runs dry, and plays a fixed script on a loop:
//
//   T+0    first stage burning (LF/OX draining)
//   T+30   first stage runs dry: an exact event, rates go to zero
//   T+34   staging: the first stage becomes a new vessel
//   T+36   upper stage burning (LH2/LOX draining)
//   T+60   cutoff; LH2 boils off unless the cryocooler is on
//   T+90   revert to launch: UT jumps back, the epoch changes
//
// The only thing the player can change is a cryocooler stage.

import { buildCraftFixture, dimension, loadedMass, MockCraft, nodeDiameter, nodeSize, type CraftError } from './craft';
import { MockStaging, type StagedPart } from './staging';
import {
  MockBus, battery, coolerWatts, deploy, fuelCell, hasCooler, noOutput, rtgFactor,
  type CommandOutcome, type MockPower,
} from './power';
import { MockThermal, THERMAL_FIXTURES, THERMAL_PARTS } from './thermal';

export const SCRIPT_START_UT = 1000;
const SCRIPT_LENGTH = 90;

export interface MockTank {
  /** Its position within the part's tank volume. */
  index: number;
  resource: string;
  capacity: number;
  /** (value, rate, ut): litres, litres per UT second. */
  value: number;
  rate: number;
  ut: number;
  /** Draw while this part's stage is burning, L/s. */
  burn: number;
  /** Boil-off with the cooler off, L/s. */
  boiloff: number;
  tier: number;
  coolingStage: number;
  coolingMaxStage: number;
}

export interface MockPart {
  id: number;
  /** 0 for the root. */
  parent: number;
  name: string;
  title: string;
  stage: number;
  tanks: MockTank[];
  /** What it has on the electrical bus (./power.ts). */
  power?: MockPower;
}

export interface MockVessel {
  id: number;
  name: string;
  revision: number;
  parts: MockPart[];
  /** Its stages still to fire (VESSEL_STAGING). */
  staging: MockStaging;
}

/** What changed during one step, for the transport to turn into frames. */
export type Change =
  | { kind: 'reset' }
  | { kind: 'clock' }
  | { kind: 'session' }
  | { kind: 'vessels'; upserted: number[]; removed: number[] }
  | { kind: 'craft' }
  | { kind: 'craft-files' }
  | { kind: 'launch-setup' }
  | { kind: 'structure'; vessel: number }
  | { kind: 'staging'; vessel: number }
  | { kind: 'control'; vessel: number }
  | { kind: 'tanks'; vessel: number; parts: number[]; removed: number[] }
  | { kind: 'thermal'; vessel: number }
  | { kind: 'power'; vessel: number; parts: number[]; removed: number[] };

/** What a mission is launched from (LaunchDraft). */
export interface LaunchDraft {
  launcher: string;
  payloads: string[];
  name: string;
  /** Who sits where, read only with `setCrew` (else the pre-fill). */
  crew?: SeatPick[];
  setCrew?: boolean;
}

/** A kerbal in a seat (SeatPick): slot 0 the launcher, n payload slot n-1;
 *  the part's id in that craft's document. */
export interface SeatPick {
  slot: number;
  part: number;
  seat: number;
  kerbal: string;
}

/** A seat of the vehicle being launched (crew.rs `SeatRow`). */
interface MockSeatRow {
  slot: number;
  part: number;
  seat: number;
  partTitle: string;
  payload: string;
  title: string;
  console: string;
}

interface MockKerbal {
  name: string;
  trait: string;
  veteran: boolean;
}

/** The roster of a new game (world.rs `starting_roster`). The mock flies
 *  nobody, so all four are always available. */
const ROSTER: readonly MockKerbal[] = [
  { name: 'Jebediah Kerman', trait: 'Pilot', veteran: true },
  { name: 'Bill Kerman', trait: 'Engineer', veteran: true },
  { name: 'Bob Kerman', trait: 'Scientist', veteran: true },
  { name: 'Valentina Kerman', trait: 'Pilot', veteran: true },
];
const PRESET_TRAITS = ['Pilot', 'Engineer', 'Scientist'];
/** The trait a seat's title names, in any case (crew.rs `preset`). */
const preset = (title: string): string | undefined => PRESET_TRAITS.find((t) => t.toLowerCase() === title.toLowerCase());
/** A noun with its indefinite article (crew.rs `a_or_an`). */
const aOrAn = (noun: string): string => `${/^[aeiou]/i.test(noun) ? 'an' : 'a'} ${noun}`;

/** Every seat of a craft about to go up, titled first (crew.rs `seat_rows`). */
function seatRows(crafts: readonly { slot: number; craft: MockCraft; payload: string }[]): MockSeatRow[] {
  const rows: MockSeatRow[] = [];
  for (const { slot, craft, payload } of crafts) {
    for (const p of craft.craftParts()) {
      (p.seats ?? []).forEach((console, seat) => {
        rows.push({ slot, part: p.id, seat, partTitle: p.title, payload, title: p.seatTitles?.[seat] ?? '', console });
      });
    }
  }
  return [...rows.filter((r) => r.title !== ''), ...rows.filter((r) => r.title === '')];
}

/** The server's choice of crew (crew.rs `prefill`). */
function prefill(rows: readonly MockSeatRow[], available: readonly MockKerbal[]): string[] {
  const seated = rows.map(() => '');
  const taken = new Set<string>();
  rows.forEach((r, i) => {
    const t = preset(r.title);
    if (!t) return;
    const k = available.find((k) => k.trait === t && !taken.has(k.name));
    if (k) { taken.add(k.name); seated[i] = k.name; }
  });
  rows.forEach((r, i) => {
    if (r.title === '' || preset(r.title)) return;
    const k = available.find((k) => !taken.has(k.name));
    if (k) { taken.add(k.name); seated[i] = k.name; }
  });
  return seated;
}

/** Who the picks put in each row's seat (crew.rs `placed`). */
function placed(rows: readonly MockSeatRow[], picks: readonly SeatPick[]): string[] {
  const seated = rows.map(() => '');
  for (const p of picks) {
    const i = rows.findIndex((r) => r.slot === p.slot && r.part === p.part && r.seat === p.seat);
    if (i >= 0) seated[i] = p.kerbal;
  }
  return seated;
}

/** What is odd about a kerbal in a seat (crew.rs `warnings`). */
function seatWarnings(row: MockSeatRow, name: string): string[] {
  const k = ROSTER.find((k) => k.name === name);
  if (!k) return [];
  const out: string[] = [];
  const t = preset(row.title);
  if (t && t !== k.trait) out.push(`${k.name} is ${aOrAn(k.trait)}, not ${aOrAn(row.title)}`);
  if (row.console === 'flight' && k.trait !== 'Pilot') out.push(`${k.name} cannot fly: this seat is the flight controls`);
  return out;
}

/** A slot of a launcher and the checks of the craft chosen for it
 *  (LaunchSlot). */
interface MockSlot {
  slot: number;
  position: string;
  diameter: number;
  length: number;
  ratingKg: number;
  craft: string;
  massKg: number;
  outside: { part: string; metres: number }[];
  adapterDiameter: number;
  interfaceMismatch: boolean;
  nodeDiameter: number;
}

interface Mission {
  launcherTitle: string;
  slots: MockSlot[];
  defaultName: string;
  /** Its seats, titled first; none while it cannot be put together. */
  seats: MockSeatRow[];
  /** The craft that would go up, or why none can. */
  craft: MockCraft | string;
}

function tank(
  index: number, resource: string, capacity: number,
  burn: number, extra: Partial<MockTank> = {},
): MockTank {
  return {
    index, resource, capacity,
    value: capacity, rate: 0, ut: SCRIPT_START_UT,
    burn, boiloff: 0, tier: 0, coolingStage: 0, coolingMaxStage: 0,
    ...extra,
  };
}

/** How a power fixture starts (`/nova-mock/power?name=`). */
interface PowerSetup {
  /** Every battery's charge, as a fraction of its capacity. */
  charge: number;
  sun: 'day' | 'night';
  rtg: boolean;
  /** The panels that unfold start extended (a flight already under way). */
  extended: boolean;
  testLoad: boolean;
  cell: { running: boolean; manifold: number; fed: boolean; heatRoom?: number };
}

export const POWER_FIXTURES: Record<string, PowerSetup> = {
  // Just launched in daylight: panels folded, batteries full, the fuel
  // cell standing by, the RTG carrying the avionics and the light.
  default: { charge: 1, sun: 'day', rtg: true, extended: false, testLoad: false, cell: { running: false, manifold: 1, fed: true } },
  // Night, no RTG: the bus below 30 % and falling (POW-8 caution); the
  // fuel cell starts at 20 % (POW-15).
  low: { charge: 0.25, sun: 'night', rtg: false, extended: false, testLoad: false, cell: { running: false, manifold: 1, fed: true } },
  // Below 10 % (POW-8 alert, POW-7 alarm), the fuel cell switched on with
  // nothing left to burn.
  alert: { charge: 0.08, sun: 'night', rtg: false, extended: false, testLoad: false, cell: { running: true, manifold: 0, fed: false } },
  // The fuel cell running since the batteries fell below 20 %, turned down
  // to what the loads and the batteries' rates take (POW-15, POW-41).
  fuelcell: { charge: 0.18, sun: 'night', rtg: false, extended: false, testLoad: false, cell: { running: true, manifold: 0.6, fed: true } },
  // The same with radiators for a twentieth of the cell's heat (POW-14).
  heat: { charge: 0.18, sun: 'night', rtg: false, extended: false, testLoad: false, cell: { running: true, manifold: 0.6, fed: true, heatRoom: 0.05 } },
  // The test load on at night with nothing to generate: the batteries give
  // their 350 W, the avionics are served first and the light and the test
  // load share the rest (POW-4, POW-18, POW-21).
  shortage: { charge: 0.6, sun: 'night', rtg: false, extended: false, testLoad: true, cell: { running: false, manifold: 0, fed: false } },
  // Panels out, in the planet's shadow: they give nothing (POW-10).
  night: { charge: 0.7, sun: 'night', rtg: true, extended: true, testLoad: false, cell: { running: false, manifold: 1, fed: true } },
};

/** Sunlight: a day and a night of this many seconds each orbit. */
export const SUN_PERIOD = 4000;
export const SUN_DAY = 2000;

function launchVessel(setup: PowerSetup = POWER_FIXTURES.default): MockVessel {
  const ut = SCRIPT_START_UT;
  const power = (p: Omit<MockPower, 'out'>): MockPower => ({ ...p, out: noOutput() });
  const parts: MockPart[] = [
    {
      id: 1, parent: 0, name: 'probeCoreOcto.v2', title: 'Probodobodyne OKTO', stage: 2, tanks: [],
      power: power({ avionics: 5, testLoad: { watts: 1000, on: setup.testLoad }, battery: battery(360_000, 100, setup.charge, ut) }),
    },
    {
      id: 2, parent: 1, name: 'cryoTank', title: 'CT-2 Cryogenic Tank', stage: 2,
      tanks: [
        tank(0, 'Liquid Hydrogen', 2000, 60, { boiloff: 0.01, tier: 2, coolingMaxStage: 2 }),
        tank(1, 'Liquid Oxygen', 700, 21),
      ],
    },
    {
      id: 3, parent: 2, name: 'monoTank', title: 'FL-R25 RCS Tank', stage: 2,
      tanks: [tank(0, 'Hydrazine', 250, 0)],
    },
    { id: 4, parent: 2, name: 'vacEngine', title: 'LV-H Vacuum Engine', stage: 2, tanks: [] },
    { id: 5, parent: 4, name: 'decoupler', title: 'TD-25 Decoupler', stage: 1, tanks: [] },
    {
      id: 6, parent: 5, name: 'boosterTank', title: 'FL-T800 Booster Tank', stage: 1,
      tanks: [
        tank(0, 'Liquid Fuel', 1350, 45),
        tank(1, 'Oxidizer', 1650, 55),
      ],
    },
    { id: 7, parent: 6, name: 'boosterEngine', title: 'LV-T45 Engine', stage: 1, tanks: [] },
    // The electrical parts, all on the upper stage.
    {
      id: 8, parent: 1, name: 'batteryPack', title: 'Z-100 Rechargeable Battery Pack', stage: 2, tanks: [],
      power: power({ battery: battery(900_000, 250, setup.charge, ut) }),
    },
    {
      id: 9, parent: 2, name: 'solarPanels1', title: 'SP-W 3x2 Photovoltaic Panels', stage: 2, tanks: [],
      power: power({ solar: { watts: 150, deploy: deploy(4, true, setup.extended, ut) } }),
    },
    {
      id: 10, parent: 2, name: 'solarPanels4', title: 'OX-4L 1x6 Photovoltaic Panels', stage: 2, tanks: [],
      power: power({ solar: { watts: 230, deploy: deploy(6, false, setup.extended, ut) } }),
    },
    {
      id: 11, parent: 1, name: 'solarPanels5', title: 'OX-STAT Photovoltaic Panels', stage: 2, tanks: [],
      power: power({ solar: { watts: 90 } }),
    },
    {
      id: 13, parent: 2, name: 'FuelCell', title: 'Fuel Cell', stage: 2, tanks: [],
      power: power({ fuelCell: fuelCell(ut, setup.cell) }),
    },
    {
      id: 14, parent: 1, name: 'spotLight1.v2', title: 'Illuminator Mk1', stage: 2, tanks: [],
      power: power({ light: 50 }),
    },
  ];
  if (setup.rtg) {
    // Some years old: its output has stepped down from 125 W.
    parts.push({
      id: 12, parent: 1, name: 'rtg', title: 'PB-NUK Radioisotope Thermoelectric Generator', stage: 2, tanks: [],
      power: power({ rtg: { newPower: 125, factor: rtgFactor(8 * 9_203_545) } }),
    });
    parts.sort((a, b) => a.id - b.id);
  }
  // Firing order: the booster engine; the decoupler; the upper engine.
  // The figures are made up, in proportion to the script's burns.
  const staging = new MockStaging([
    { id: 1, parts: [7], figures: { deltaV: 1850, twr: 1.62, thrust: 215_000, burnTime: 30, startMass: 13_550, endMass: 6_150 } },
    { id: 2, parts: [5], figures: { deltaV: 0, twr: 0, thrust: 0, burnTime: 0, startMass: 3_550, endMass: 3_550 } },
    { id: 3, parts: [4], figures: { deltaV: 3900, twr: 0.86, thrust: 30_000, burnTime: 24, startMass: 3_550, endMass: 1_650 } },
  ]);
  return { id: 1, name: 'Mock Explorer', revision: 1, parts, staging };
}

/** A part a stage can hold: an engine or a decoupler. */
function stageable(p: MockPart): boolean {
  return /engine|decoupler/i.test(p.name);
}

/** The player can command it: it has a probe core. */
function controllable(v: MockVessel): boolean {
  return v.parts.some((p) => /probeCore/i.test(p.name));
}

interface ScriptStep {
  at: number;
  run(world: MockWorld): void;
}

const SCRIPT: ScriptStep[] = [
  { at: 0, run: (w) => { w.fireStage(); w.setBurning(1); } },
  { at: 34, run: (w) => w.stage() },
  { at: 36, run: (w) => { w.fireStage(); w.setBurning(2); } },
  { at: 60, run: (w) => w.setBurning(0) },
  { at: SCRIPT_LENGTH, run: (w) => w.revert() },
];

export class MockWorld {
  ut = SCRIPT_START_UT;
  epoch = 1;
  rate = 1;
  paused = false;
  activeVessel = 1;
  vessels = new Map<number, MockVessel>();
  /** The editor's craft document (./craft.ts); undefined: none is open.
   *  It is outside the flight script: a revert leaves it as it is. */
  craft: MockCraft | undefined = buildCraftFixture('three-stage');
  /** Whether CATALOG is served (off: to see a view before it arrives). */
  serveCatalog = true;
  /** Hold every command's answer this long, so a pending state can be seen. */
  commandDelayMs = 0;
  /** Every EditorAction the server would have passed on to KSP, in order
   *  (the mock has no KSP to carry them out); `part` for a pick. */
  editorActions: { kind: number; arg: number; part?: string }[] = [];

  /** The power fixture vessel 1 is launched with, and whether the flight
   *  script plays (the default fixture) or the vessel is left alone. */
  powerFixture = 'default';
  scripted = true;
  /** Vessel 1's heat, with a thermal fixture chosen (./thermal.ts). */
  thermalFixture: string | undefined;
  thermal: MockThermal | undefined;
  /** UT at which the sun last rose for every vessel (see SUN_PERIOD). */
  sunEpoch = SCRIPT_START_UT;
  /** Each vessel's SAS and RCS switches (VESSEL_CONTROL); both start off. */
  private controls = new Map<number, { sas: boolean; rcs: boolean }>();
  /** Each vessel's electrical bus (./power.ts). */
  private buses = new Map<number, MockBus>();
  /** The power entries and coolers last sent, to send only what changed. */
  private sentPower = new Map<number, Map<number, string>>();
  private sentGauge = new Map<number, number>();

  private burning = 0;
  private step = 0;
  private nextVesselId = 2;
  private changes: Change[] = [];

  constructor() {
    this.load();
  }

  /** Changes since the last call. */
  drain(): Change[] {
    const out = this.changes;
    this.changes = [];
    return out;
  }

  /** Advance by `realSeconds` of wall time at the current warp rate. */
  advance(realSeconds: number): void {
    if (this.paused) return;
    let target = this.ut + realSeconds * this.rate;
    for (let guard = 0; guard < 10_000; guard++) {
      const script = this.scripted && this.step < SCRIPT.length ? SCRIPT_START_UT + SCRIPT[this.step].at : Infinity;
      const dry = this.nextDryUt();
      const power = this.nextPowerUt();
      const heat = this.thermal?.nextEvent() ?? Infinity;
      const next = Math.min(script, dry, power, heat);
      if (next > target) break;
      this.ut = next;
      if (heat <= next) {
        this.settleThermal();
      } else if (dry <= script && dry <= power) {
        this.settleDry();
      } else if (power <= script) {
        this.settlePower();
      } else {
        const epoch = this.epoch;
        SCRIPT[this.step++].run(this);
        if (this.epoch !== epoch) {
          // UT was rewound; whatever real time was left over is dropped.
          target = this.ut;
          break;
        }
      }
    }
    this.ut = target;
  }

  setWarp(rate: number): void {
    this.rate = rate;
    this.changes.push({ kind: 'clock' });
  }

  setPaused(paused: boolean): void {
    this.paused = paused;
    this.changes.push({ kind: 'clock' });
  }

  /** Returns an error string, or undefined on success. */
  setTankCooling(partId: number, index: number, stage: number):
      'unknown-target' | 'invalid-argument' | undefined {
    for (const v of this.vessels.values()) {
      const part = v.parts.find((p) => p.id === partId);
      const s = part?.tanks.find((x) => x.index === index);
      if (!part || !s) continue;
      if (!Number.isInteger(stage) || stage < 0 || stage > s.coolingMaxStage) return 'invalid-argument';
      this.settle(s);
      s.coolingStage = stage;
      this.setRate(s, part);
      this.changes.push({ kind: 'tanks', vessel: v.id, parts: [part.id], removed: [] });
      this.settlePower();
      return undefined;
    }
    return 'unknown-target';
  }

  // ---- Power ---------------------------------------------------------------

  /** Choose the power fixture and launch it again (a dev control). */
  setPowerFixture(name: string): void {
    this.powerFixture = POWER_FIXTURES[name] ? name : 'default';
    this.scripted = this.powerFixture === 'default';
    this.revert();
  }

  /** Launch vessel 1 again with a loop to look at, or without (a dev
   *  control; any name that is not a fixture). */
  setThermalFixture(name: string): void {
    this.thermalFixture = THERMAL_FIXTURES[name] ? name : undefined;
    this.scripted = !this.thermalFixture && this.powerFixture === 'default';
    this.revert();
  }

  /** The parts of a thermal fixture, and its loop, on vessel 1. */
  private loadThermal(): void {
    const setup = this.thermalFixture ? THERMAL_FIXTURES[this.thermalFixture] : undefined;
    this.thermal = setup && new MockThermal(setup, this.ut);
    if (!setup) return;
    const { radiator, shaded, tank: ammonia, evaporator } = THERMAL_PARTS;
    const on = (id: number, name: string, title: string, tanks: MockTank[] = []): MockPart => ({ id, parent: 2, name, title, stage: 2, tanks });
    this.vessels.get(1)!.parts.push(
      on(radiator, 'radPanelLg', 'Radiator Panel (large)'),
      on(shaded, 'radPanelLg', 'Radiator Panel (large)'),
      on(ammonia, 'serviceTank', 'FL-T100 Fuel Tank', setup.litres > 0 ? [tank(0, 'Ammonia', setup.litres, 0)] : []),
      on(evaporator, 'NovaEvaporator', 'Coolant Evaporator'),
    );
  }

  /** Bring the loop to now and note it for its topic and its tank's. */
  private settleThermal(): void {
    if (!this.thermal) return;
    this.thermal.settle(this.ut);
    this.changes.push({ kind: 'thermal', vessel: 1 });
    const tank = this.vessels.get(1)?.parts.find((p) => p.id === THERMAL_PARTS.tank);
    if (!tank?.tanks[0]) return;
    Object.assign(tank.tanks[0], this.thermal.tank());
    this.changes.push({ kind: 'tanks', vessel: 1, parts: [tank.id], removed: [] });
  }

  /** The player's SetEvaporator (THERM-8). */
  setEvaporator(parts: readonly number[], on: boolean): CommandOutcome {
    if (!this.thermal) return { status: 'unknown-target', message: 'that part is not an evaporator' };
    this.thermal.settle(this.ut);
    const out = this.thermal.setEvaporator(parts, on);
    this.settleThermal();
    return out;
  }

  /** Is a vessel in sunlight at `ut` (one schedule for every vessel). */
  sunlit(ut = this.ut): boolean {
    const phase = (((ut - this.sunEpoch) % SUN_PERIOD) + SUN_PERIOD) % SUN_PERIOD;
    return phase < SUN_DAY - 1e-9;
  }

  private nextSunUt(): number {
    const phase = (((this.ut - this.sunEpoch) % SUN_PERIOD) + SUN_PERIOD) % SUN_PERIOD;
    return this.ut + (phase < SUN_DAY - 1e-9 ? SUN_DAY - phase : SUN_PERIOD - phase);
  }

  bus(vessel: number): MockBus | undefined {
    const v = this.vessels.get(vessel);
    if (!v) return undefined;
    let b = this.buses.get(vessel);
    if (!b) {
      b = new MockBus(() => this.vessels.get(vessel)?.parts ?? []);
      this.buses.set(vessel, b);
    }
    return b;
  }

  /** The VESSEL_POWER payload of a vessel: every part on its bus. */
  powerPayload(vessel: number) {
    const b = this.bus(vessel);
    if (!b) return undefined;
    const bus = b.bus();
    return { parts: b.entries(), bus: bus ? { capacity: bus.capacity, gauge: bus.gauge } : undefined };
  }

  private nextPowerUt(): number {
    let t = this.nextSunUt();
    for (const id of this.vessels.keys()) t = Math.min(t, this.bus(id)!.nextEvent(this.ut));
    return t;
  }

  /** Bring every bus to now and note what changed for the topics. */
  private settlePower(): void {
    for (const v of this.vessels.values()) {
      const b = this.bus(v.id)!;
      b.settle(this.ut, this.sunlit());
      const sent = this.sentPower.get(v.id) ?? new Map<number, string>();
      this.sentPower.set(v.id, sent);
      const changed: number[] = [];
      const coolers: number[] = [];
      for (const p of v.parts) {
        const now = b.entry(p);
        if (!p.power && !hasCooler(p)) continue;
        const key = JSON.stringify(now);
        if (sent.get(p.id) !== key) {
          changed.push(p.id);
          if (hasCooler(p)) coolers.push(p.id);
          sent.set(p.id, key);
        }
      }
      const gauge = b.bus()?.gauge ?? 0;
      if (changed.length || this.sentGauge.get(v.id) !== gauge) {
        this.sentGauge.set(v.id, gauge);
        this.changes.push({ kind: 'power', vessel: v.id, parts: changed, removed: [] });
      }
      // A cooler short of power shows on its part's tanks too.
      if (coolers.length) this.changes.push({ kind: 'tanks', vessel: v.id, parts: coolers, removed: [] });
    }
  }

  /** What VESSEL_CONTROL says of a vessel, or undefined for no such vessel. */
  controlOf(vessel: number): { sas: boolean; rcs: boolean } | undefined {
    if (!this.vessels.has(vessel)) return undefined;
    return this.controls.get(vessel) ?? { sas: false, rcs: false };
  }

  /** SetSas and SetRcs (CTL-11). Returns an error message, or undefined. */
  setControl(vessel: number, which: 'sas' | 'rcs', on: boolean): string | undefined {
    const now = this.controlOf(vessel);
    if (!now) return `there is no vessel ${vessel}`;
    if (now[which] !== on) {
      this.controls.set(vessel, { ...now, [which]: on });
      this.changes.push({ kind: 'control', vessel });
    }
    return undefined;
  }

  /** The player's SetSolarDeployed and SetTestLoad, on any vessel. */
  powerCommand(run: (bus: MockBus) => CommandOutcome | undefined): CommandOutcome {
    for (const v of this.vessels.values()) {
      const out = run(this.bus(v.id)!);
      if (!out) continue;
      if (out.status === 'unknown-target' && /^no part /.test(out.message)) continue;
      if (out.status === 'ok') this.settlePower();
      return out;
    }
    return run(new MockBus(() => [])) ?? { status: 'unknown-target', message: 'no such part' };
  }

  /** What a cooled tank's cooler draws now, and at its stage, watts. */
  coolerOf(part: MockPart, s: MockTank): { power: number; rated: number; heat: number } {
    const w = coolerWatts(s);
    const f = part.power?.out.coolerFraction ?? 1;
    return { power: w.power * f, rated: w.power, heat: w.heat * f };
  }

  // ---- Script actions ------------------------------------------------------

  setBurning(stage: number): void {
    this.burning = stage;
    for (const v of this.vessels.values()) {
      const touched: number[] = [];
      for (const p of v.parts) {
        for (const s of p.tanks) {
          this.settle(s);
          const before = s.rate;
          this.setRate(s, p);
          if (s.rate !== before && !touched.includes(p.id)) touched.push(p.id);
        }
      }
      if (touched.length) this.changes.push({ kind: 'tanks', vessel: v.id, parts: touched, removed: [] });
    }
  }

  /** Fire the active vessel's next stage, for what only lights engines
   *  (the script says which burn). */
  fireStage(): void {
    const v = this.vessels.get(this.activeVessel);
    if (!v || !v.staging.fire()) return;
    this.changes.push({ kind: 'staging', vessel: v.id });
  }

  /** A staging command addressed to a vessel (STAGE-41). */
  restage(vessel: number, run: (s: MockStaging, part: (id: number) => StagedPart | undefined) => CraftError | undefined): CraftError | undefined {
    const v = this.vessels.get(vessel);
    if (!v) return { status: 'unknown-target', message: 'that vessel no longer exists' };
    if (!controllable(v)) return { status: 'refused', message: `${v.name} has no core and no pilot at its controls: its staging cannot be changed` };
    const err = run(v.staging, (id) => {
      const p = v.parts.find((x) => x.id === id);
      return p ? { title: p.title, stageable: stageable(p) } : undefined;
    });
    if (!err) this.changes.push({ kind: 'staging', vessel });
    return err;
  }

  /** Fire the decoupler: split the first stage off the active vessel into a
   *  vessel of its own. */
  stage(): void {
    const v = this.vessels.get(this.activeVessel);
    if (!v) return;
    const dropped = v.parts.filter((p) => p.stage === 1);
    if (!dropped.length) return;
    this.burning = 0;
    // The decoupler's stage fires, wherever it is in the order (the script
    // drops the booster at T+34 whatever the player has reordered).
    const whole = v.staging;
    whole.stages = whole.stages.filter((st) => !st.parts.some((id) => dropped.some((p) => p.id === id && /decoupler/i.test(p.name))));
    v.parts = v.parts.filter((p) => p.stage !== 1);
    v.staging = whole.keep(new Set(v.parts.map((p) => p.id)));
    v.revision++;
    const droppedIds = new Set(dropped.map((p) => p.id));
    const debris: MockVessel = {
      id: this.nextVesselId++,
      name: v.name + ' Debris',
      revision: 1,
      parts: dropped.map((p) => ({ ...p, parent: droppedIds.has(p.parent) ? p.parent : 0 })),
      staging: whole.keep(droppedIds),
    };
    for (const p of debris.parts) for (const s of p.tanks) { this.settle(s); this.setRate(s, p); }
    this.vessels.set(debris.id, debris);
    this.settlePower();
    this.changes.push(
      { kind: 'vessels', upserted: [debris.id], removed: [] },
      { kind: 'structure', vessel: v.id },
      { kind: 'tanks', vessel: v.id, parts: [], removed: dropped.filter((p) => p.tanks.length).map((p) => p.id) },
    );
  }

  /** The craft files that have been saved, by name. */
  craftFiles = new Map<string, MockCraft>();
  /** When each was saved, seconds since 1970. */
  private savedAt = new Map<string, number>();
  /** The open craft as it was last saved or opened, and to which file. */
  private saved: { file: string; fingerprint: string } | undefined;

  /** Bring the open craft's `unsaved` and `savedFile` up to date. */
  private markSaved(): void {
    const craft = this.craft;
    if (!craft) return;
    craft.savedFile = this.saved?.file ?? '';
    craft.unsaved = craft.craftParts().length > 0 && this.saved?.fingerprint !== craft.fingerprint();
  }

  /** Delete a craft file (DeleteCraftFile). */
  deleteCraftFile(name: string): string | undefined {
    if (name.trim() === '') return 'a craft needs a name to be saved under';
    if (!this.craftFiles.delete(name)) return `there is no craft named ${JSON.stringify(name)}`;
    this.savedAt.delete(name);
    if (this.saved?.file === name) this.saved = undefined;
    this.markSaved();
    this.changes.push({ kind: 'craft-files' }, { kind: 'craft' });
    return undefined;
  }
  /** Give a craft file another name (RenameCraftFile). */
  renameCraftFile(name: string, to: string): string | undefined {
    if (name.trim() === '' || to.trim() === '') return 'a craft needs a name to be saved under';
    const file = this.craftFiles.get(name);
    if (!file) return `there is no craft named ${JSON.stringify(name)}`;
    if (name === to) return undefined;
    if (this.craftFiles.has(to)) return `there is already a craft named ${JSON.stringify(to)}`;
    this.craftFiles.delete(name);
    file.name = to;
    this.craftFiles.set(to, file);
    this.savedAt.set(to, this.savedAt.get(name) ?? 0);
    this.savedAt.delete(name);
    if (this.saved?.file === name) this.saved.file = to;
    this.markSaved();
    this.changes.push({ kind: 'craft-files' }, { kind: 'craft' });
    return undefined;
  }
  /** Rename or describe the open craft (RenameCraft, SetCraftDescription). */
  setCraftInfo(info: { name?: string; description?: string }): string | undefined {
    const craft = this.craft;
    if (!craft) return 'no craft is open in the editor';
    if (info.name !== undefined) {
      if (info.name.trim() === '') return 'a craft needs a name to be saved under';
      if (info.name.trim() !== info.name) return "a craft's name cannot begin or end with a space";
      if ([...info.name].length > 120) return "a craft's name can be 120 characters long";
      if (craft.name !== info.name) craft.revision += 1;
      craft.name = info.name;
    }
    if (info.description !== undefined) {
      if ([...info.description].length > 2000) return 'a description can be 2000 characters long';
      if (craft.description !== info.description) craft.revision += 1;
      craft.description = info.description;
    }
    this.craftChanged();
    return undefined;
  }

  /** Put a few crafts on the shelf, as a player some way into a game
   *  would have; `false` empties it. A dev and test convenience. */
  seedCraftFiles(on: boolean | 'launch'): void {
    this.craftFiles.clear();
    if (on) {
      // `launch`: for the Launch dialog, "Kerbal X" is a launcher with one
      // payload slot, and "Mun Lander II" a payload craft for it.
      const names = ['three-stage', 'two-stage', 'large', 'tanks', 'satellite', 'engines'];
      if (on === 'launch') names.push('launcher', 'lander');
      for (const name of names) {
        const craft = buildCraftFixture(name);
        if (craft) {
          this.craftFiles.set(craft.name, craft);
          this.savedAt.set(craft.name, 1_797_000_000);
        }
      }
    }
    this.changes.push({ kind: 'craft-files' });
  }

  /** Save the open craft under a name (SaveCraft). */
  saveCraft(name: string): string | undefined {
    const craft = this.craft;
    if (!craft) return 'no craft is open in the editor';
    const as = name || craft.name;
    if (as.trim() === '') return 'a craft needs a name to be saved under';
    if (craft.craftParts().length === 0) return 'there is no craft to save: the editor is empty';
    const copy = craft.copy();
    copy.name = as;
    copy.parts = copy.parts.filter((p) => !p.loose);
    this.craftFiles.set(as, copy);
    this.savedAt.set(as, Math.floor(Date.now() / 1000));
    this.saved = { file: as, fingerprint: craft.fingerprint() };
    this.markSaved();
    this.changes.push({ kind: 'craft-files' }, { kind: 'craft' });
    return undefined;
  }
  /** Open a saved craft as the document (OpenCraft). */
  openCraftFile(name: string): string | undefined {
    const file = this.craftFiles.get(name);
    if (!file) return `there is no craft named ${JSON.stringify(name)}`;
    this.craft = file.copy();
    this.saved = { file: name, fingerprint: this.craft.fingerprint() };
    this.markSaved();
    this.changes.push({ kind: 'craft' });
    return undefined;
  }
  /** The CRAFT_FILES payload. */
  craftFilesPayload() {
    return {
      crafts: [...this.craftFiles.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([name, c]) => ({
        name,
        parts: c.craftParts().length,
        stages: c.stages.filter((s) => s.parts.length > 0).length,
        dryMass: c.craftParts().reduce((a, p) => a + p.dryMass, 0),
        loadedMass: loadedMass(c),
        description: c.description,
        savedAt: BigInt(this.savedAt.get(name) ?? 0),
        payloadSlots: c.payloadSlots().length,
        adapters: c.payloadAdapters().length,
        adapterDiameter: c.payloadAdapters().length === 1 ? dimension(c.payloadAdapters()[0], 'diameter_m') : 0,
      })),
    };
  }

  // ---- The Launch dialog (core.rs `mission`, `launch_setup`) ----------------

  /** The launch being set up (SetLaunchDraft); none until one is set and
   *  again once it is launched. */
  launchDraft: LaunchDraft | undefined;
  /** What went up in each slot of a launcher, by the launcher's file name
   *  ('' the editor's document by its name), in this session. */
  private lastPayloads = new Map<string, string[]>();
  /** The missions launched (the mock flies none of them). */
  readonly launched: { name: string; parts: number; launcher: string; payloads: string[] }[] = [];

  private launcherKey(launcher: string): string {
    return launcher || this.craft?.name || '';
  }

  /** Clear the draft (SetLaunchDraft with none): LAUNCH_SETUP goes absent. */
  clearLaunchDraft(): void {
    if (!this.launchDraft) return;
    this.launchDraft = undefined;
    this.changes.push({ kind: 'launch-setup' });
  }

  /** Set the draft (SetLaunchDraft). Another launcher than the draft's has
   *  each slot it leaves empty filled with what went up in it last. */
  setLaunchDraft(draft: LaunchDraft): string | undefined {
    if (draft.payloads.length > 1024) return 'a launch has at most 1024 payloads';
    const payloads = [...draft.payloads];
    if (!this.launchDraft || this.launchDraft.launcher !== draft.launcher) {
      const last = this.lastPayloads.get(this.launcherKey(draft.launcher)) ?? [];
      while (payloads.length < last.length) payloads.push('');
      last.forEach((name, i) => { if (!payloads[i]) payloads[i] = name; });
    }
    const next: LaunchDraft = { launcher: draft.launcher, payloads, name: draft.name, crew: [...(draft.crew ?? [])], setCrew: draft.setCrew ?? false };
    this.keepCrew(next);
    this.launchDraft = next;
    this.changes.push({ kind: 'launch-setup' });
    return undefined;
  }

  /** The player's picks carried into a new draft (core.rs `keep_crew`):
   *  another launcher, the pre-fill again; a slot whose payload changed
   *  loses its picks and its seats are pre-filled from who is left. */
  private keepCrew(draft: LaunchDraft): void {
    const old = this.launchDraft;
    if (!old || old.launcher !== draft.launcher) {
      draft.crew = [];
      draft.setCrew = false;
      return;
    }
    if (!draft.setCrew) return;
    const changed = new Set<number>();
    for (let i = 0; i < Math.max(old.payloads.length, draft.payloads.length); i++) {
      if (old.payloads[i] !== draft.payloads[i]) changed.add(i + 1);
    }
    const rows = this.mission({ ...draft, crew: [], setCrew: false }).seats;
    draft.crew = (draft.crew ?? []).filter((p) => !changed.has(p.slot) && rows.some((r) => r.slot === p.slot && r.part === p.part && r.seat === p.seat));
    if (changed.size === 0) return;
    const taken = new Set(draft.crew.map((p) => p.kerbal));
    const fresh = rows.filter((r) => changed.has(r.slot));
    prefill(fresh, ROSTER.filter((k) => !taken.has(k.name))).forEach((kerbal, i) => {
      if (kerbal) draft.crew!.push({ slot: fresh[i].slot, part: fresh[i].part, seat: fresh[i].seat, kerbal });
    });
  }

  /** Who sits where in a draft: the picks, or the pre-fill. */
  private seated(draft: LaunchDraft, rows: readonly MockSeatRow[]): string[] {
    return draft.setCrew ? placed(rows, draft.crew ?? []) : prefill(rows, ROSTER);
  }

  /** The first reason the picks cannot go up (crew.rs `resolve`). */
  private crewProblem(seated: readonly string[]): string | undefined {
    const seen = new Set<string>();
    for (const name of seated) {
      if (!name) continue;
      if (!ROSTER.some((k) => k.name === name)) return `there is no kerbal called ${name}`;
      if (seen.has(name)) return `${name} is in two seats`;
      seen.add(name);
    }
    return undefined;
  }

  /** The mission a draft names: the launcher, each slot's contract and
   *  checks, and the craft that would go up or the first reason it cannot,
   *  in the server's words. */
  mission(draft: LaunchDraft): Mission {
    const m: Mission = { launcherTitle: '', slots: [], defaultName: '', seats: [], craft: '' };
    let launcher: MockCraft;
    if (draft.launcher === '') {
      if (!this.craft) return { ...m, craft: 'no craft is open in the editor' };
      if (this.craft.problem()) return { ...m, craft: `the craft cannot be launched: ${this.craft.problem()}` };
      launcher = this.craft;
    } else {
      const file = this.craftFiles.get(draft.launcher);
      if (!file) return { ...m, craft: `No craft file named ${draft.launcher}` };
      if (file.problem()) return { ...m, craft: `the craft cannot be launched: ${file.problem()}` };
      launcher = file;
    }
    m.launcherTitle = launcher.name;
    const stands = launcher.payloadSlots();
    let problem: string | undefined;
    const chosen: string[] = [];
    const payloads: MockCraft[] = [];
    const sources: { slot: number; craft: MockCraft; payload: string }[] = [];
    stands.forEach((stand, i) => {
      const name = draft.payloads[i] ?? '';
      // The mock has no attach nodes: every Payload sits on top of a node
      // the size its own diameter would be drawn at.
      const diameter = dimension(stand, 'diameter_m');
      const slot: MockSlot = {
        slot: i, position: 'top',
        diameter, length: dimension(stand, 'length_m'), ratingKg: dimension(stand, 'mass_kg'),
        craft: name, massKg: 0, outside: [], adapterDiameter: 0, interfaceMismatch: false,
        nodeDiameter: nodeDiameter(nodeSize(diameter)),
      };
      m.slots.push(slot);
      if (!name) {
        problem ??= `Payload ${i + 1} has no craft`;
        return;
      }
      const file = this.craftFiles.get(name);
      chosen.push(file?.name ?? name);
      if (!file) {
        problem ??= `No craft file named ${name}`;
        return;
      }
      const adapters = file.payloadAdapters();
      if (adapters.length === 1) slot.adapterDiameter = dimension(adapters[0], 'diameter_m');
      const stripped = file.stripAdapter();
      if (typeof stripped === 'string') {
        problem ??= stripped;
        return;
      }
      slot.massKg = loadedMass(stripped);
      slot.interfaceMismatch = nodeSize(slot.adapterDiameter) !== nodeSize(slot.nodeDiameter);
      payloads.push(stripped);
      sources.push({ slot: i + 1, craft: stripped, payload: file.name });
    });
    m.defaultName = chosen.length === 1 ? `${chosen[0]} on ${m.launcherTitle}` : m.launcherTitle;
    const name = draft.name.trim() === '' ? m.defaultName : draft.name;
    if (problem) m.craft = problem;
    else if (stands.length > 0) {
      m.craft = MockCraft.compose(launcher, payloads, name);
      m.seats = seatRows([{ slot: 0, craft: launcher, payload: '' }, ...sources]);
    } else if (launcher.payloadAdapters().length > 0) {
      // A payload craft goes up alone, without its adapter.
      const alone = launcher.stripAdapter();
      if (typeof alone !== 'string') {
        alone.name = name;
        m.seats = seatRows([{ slot: 0, craft: alone, payload: '' }]);
      }
      m.craft = alone;
    } else {
      m.craft = launcher.copy();
      m.craft.name = name;
      m.seats = seatRows([{ slot: 0, craft: launcher, payload: '' }]);
    }
    return m;
  }

  /** The LAUNCH_SETUP payload, or undefined while no launch is set up. */
  launchSetupPayload() {
    const draft = this.launchDraft;
    if (!draft) return undefined;
    const m = this.mission(draft);
    const composed = typeof m.craft === 'string' ? undefined : m.craft;
    const preview = composed?.preview();
    const seated = this.seated(draft, m.seats);
    const crewProblem = composed ? this.crewProblem(seated) : undefined;
    return {
      draft: { ...draft, payloads: [...draft.payloads], crew: (draft.crew ?? []).map((p) => ({ ...p })), setCrew: draft.setCrew ?? false },
      seats: m.seats.map((r, i) => ({ ...r, kerbal: seated[i], warnings: seatWarnings(r, seated[i]) })),
      available: ROSTER.map((k) => ({ ...k })),
      launcherTitle: m.launcherTitle,
      slots: m.slots,
      defaultName: m.defaultName,
      stages: composed && preview && !preview.problem
        ? preview.stages.map((p, i) => ({ id: i + 1, parts: [], looseParts: 0, preview: p }))
        : [],
      mass: composed ? loadedMass(composed) : 0,
      launchable: composed !== undefined && !crewProblem,
      problem: typeof m.craft === 'string' ? m.craft : crewProblem ?? '',
    };
  }

  /** Launch a mission (LaunchMission): refused, changing nothing, while it
   *  cannot be launched. The mock records it and flies nothing. */
  launchMission(draft: LaunchDraft): string | undefined {
    const m = this.mission(draft);
    if (typeof m.craft === 'string') return m.craft;
    const crewProblem = this.crewProblem(this.seated(draft, m.seats));
    if (crewProblem) return crewProblem;
    this.launched.push({ name: m.craft.name, parts: m.craft.craftParts().length, launcher: draft.launcher, payloads: [...draft.payloads] });
    this.lastPayloads.set(this.launcherKey(draft.launcher), draft.payloads.slice(0, m.slots.length));
    this.launchDraft = undefined;
    this.changes.push({ kind: 'launch-setup' });
    return undefined;
  }

  /** Open a craft fixture in the editor; a name that is not one closes it. */
  openCraft(name: string): void {
    this.craft = buildCraftFixture(name);
    this.saved = undefined;
    this.markSaved();
    this.changes.push({ kind: 'craft' });
  }
  /** A new, empty document (NewCraft). */
  newCraft(): void {
    this.craft = new MockCraft('Untitled Space Craft');
    this.saved = undefined;
    this.markSaved();
    this.changes.push({ kind: 'craft' });
  }
  /** The document changed (a staging command). */
  craftChanged(): void {
    this.markSaved();
    this.changes.push({ kind: 'craft' });
  }

  /** Revert to launch: a new timeline starting at the script's first UT. */
  revert(): void {
    this.epoch++;
    this.ut = SCRIPT_START_UT;
    this.load();
    this.changes = [{ kind: 'reset' }];
  }

  // ---- Internals -----------------------------------------------------------

  private load(): void {
    const setup = POWER_FIXTURES[this.powerFixture] ?? POWER_FIXTURES.default;
    this.vessels = new Map([[1, launchVessel(setup)]]);
    this.activeVessel = 1;
    this.burning = 0;
    this.step = 0;
    this.nextVesselId = 2;
    this.sunEpoch = setup.sun === 'day' ? SCRIPT_START_UT : SCRIPT_START_UT - SUN_DAY;
    this.buses.clear();
    this.sentPower.clear();
    this.sentGauge.clear();
    this.loadThermal();
    // Settle the bus at launch; what it is now goes out with the snapshot.
    const before = this.changes;
    this.changes = [];
    this.settlePower();
    this.changes = before;
  }

  /** Bring (value, ut) up to now at the old rate. */
  private settle(s: MockTank): void {
    s.value = Math.max(0, Math.min(s.capacity, s.value + s.rate * (this.ut - s.ut)));
    s.ut = this.ut;
  }

  private setRate(s: MockTank, part: MockPart): void {
    const burn = this.burning === part.stage ? s.burn : 0;
    const boiloff = s.coolingStage === 0 ? s.boiloff : s.coolingStage === 1 ? s.boiloff / 4 : 0;
    s.rate = s.value > 0 && burn + boiloff > 0 ? -(burn + boiloff) : 0;
  }

  private dryUt(s: MockTank): number {
    return s.rate < 0 ? s.ut + s.value / -s.rate : Infinity;
  }

  private nextDryUt(): number {
    let t = Infinity;
    for (const v of this.vessels.values())
      for (const p of v.parts) for (const s of p.tanks) t = Math.min(t, this.dryUt(s));
    return t;
  }

  // A tank ran dry at exactly this.ut: set it to zero, not "close to zero",
  // and stop every flow that depended on it (its stage flames out).
  private settleDry(): void {
    for (const v of this.vessels.values()) {
      const touched: number[] = [];
      let flameout = false;
      for (const p of v.parts) {
        for (const s of p.tanks) {
          if (this.dryUt(s) > this.ut) continue;
          s.value = 0;
          s.rate = 0;
          s.ut = this.ut;
          if (!touched.includes(p.id)) touched.push(p.id);
          if (s.burn > 0 && this.burning === p.stage) flameout = true;
        }
      }
      if (touched.length) this.changes.push({ kind: 'tanks', vessel: v.id, parts: touched, removed: [] });
      if (flameout) this.setBurning(0);
    }
  }
}
