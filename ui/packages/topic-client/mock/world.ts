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

import { buildCraftFixture, MOCK_CATALOG, MockCraft, type CraftError } from './craft';
import { MockStaging, type StagedPart } from './staging';
import {
  MockBus, battery, coolerWatts, deploy, fuelCell, hasCooler, noOutput, rtgFactor,
  type CommandOutcome, type MockPower,
} from './power';

export const SCRIPT_START_UT = 1000;
const SCRIPT_LENGTH = 90;

export interface MockSlice {
  tank: number;
  slice: number;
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
  slices: MockSlice[];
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
  | { kind: 'structure'; vessel: number }
  | { kind: 'staging'; vessel: number }
  | { kind: 'tanks'; vessel: number; parts: number[]; removed: number[] }
  | { kind: 'power'; vessel: number; parts: number[]; removed: number[] };

function slice(
  tank: number, index: number, resource: string, capacity: number,
  burn: number, extra: Partial<MockSlice> = {},
): MockSlice {
  return {
    tank, slice: index, resource, capacity,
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
  cell: { running: boolean; manifold: number; fed: boolean };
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
      id: 1, parent: 0, name: 'probeCoreOcto.v2', title: 'Probodobodyne OKTO', stage: 2, slices: [],
      power: power({ avionics: 5, testLoad: { watts: 1000, on: setup.testLoad }, battery: battery(360_000, 100, setup.charge, ut) }),
    },
    {
      id: 2, parent: 1, name: 'cryoTank', title: 'CT-2 Cryogenic Tank', stage: 2,
      slices: [
        slice(0, 0, 'Liquid Hydrogen', 2000, 60, { boiloff: 0.01, tier: 2, coolingMaxStage: 2 }),
        slice(0, 1, 'Liquid Oxygen', 700, 21),
      ],
    },
    {
      id: 3, parent: 2, name: 'monoTank', title: 'FL-R25 RCS Tank', stage: 2,
      slices: [slice(0, 0, 'Hydrazine', 250, 0)],
    },
    { id: 4, parent: 2, name: 'vacEngine', title: 'LV-H Vacuum Engine', stage: 2, slices: [] },
    { id: 5, parent: 4, name: 'decoupler', title: 'TD-25 Decoupler', stage: 1, slices: [] },
    {
      id: 6, parent: 5, name: 'boosterTank', title: 'FL-T800 Booster Tank', stage: 1,
      slices: [
        slice(0, 0, 'Liquid Fuel', 1350, 45),
        slice(0, 1, 'Oxidizer', 1650, 55),
      ],
    },
    { id: 7, parent: 6, name: 'boosterEngine', title: 'LV-T45 Engine', stage: 1, slices: [] },
    // The electrical parts, all on the upper stage.
    {
      id: 8, parent: 1, name: 'batteryPack', title: 'Z-100 Rechargeable Battery Pack', stage: 2, slices: [],
      power: power({ battery: battery(900_000, 250, setup.charge, ut) }),
    },
    {
      id: 9, parent: 2, name: 'solarPanels1', title: 'SP-W 3x2 Photovoltaic Panels', stage: 2, slices: [],
      power: power({ solar: { watts: 150, deploy: deploy(4, true, setup.extended, ut) } }),
    },
    {
      id: 10, parent: 2, name: 'solarPanels4', title: 'OX-4L 1x6 Photovoltaic Panels', stage: 2, slices: [],
      power: power({ solar: { watts: 230, deploy: deploy(6, false, setup.extended, ut) } }),
    },
    {
      id: 11, parent: 1, name: 'solarPanels5', title: 'OX-STAT Photovoltaic Panels', stage: 2, slices: [],
      power: power({ solar: { watts: 90 } }),
    },
    {
      id: 13, parent: 2, name: 'FuelCell', title: 'Fuel Cell', stage: 2, slices: [],
      power: power({ fuelCell: fuelCell(ut, setup.cell) }),
    },
    {
      id: 14, parent: 1, name: 'spotLight1.v2', title: 'Illuminator Mk1', stage: 2, slices: [],
      power: power({ light: 50 }),
    },
  ];
  if (setup.rtg) {
    // Some years old: its output has stepped down from 125 W.
    parts.push({
      id: 12, parent: 1, name: 'rtg', title: 'PB-NUK Radioisotope Thermoelectric Generator', stage: 2, slices: [],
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
   *  (the mock has no KSP to carry them out). */
  editorActions: { kind: number; arg: number }[] = [];

  /** The power fixture vessel 1 is launched with, and whether the flight
   *  script plays (the default fixture) or the vessel is left alone. */
  powerFixture = 'default';
  scripted = true;
  /** UT at which the sun last rose for every vessel (see SUN_PERIOD). */
  sunEpoch = SCRIPT_START_UT;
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
      const next = Math.min(script, dry, power);
      if (next > target) break;
      this.ut = next;
      if (dry <= script && dry <= power) {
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
  setTankCooling(partId: number, tank: number, sliceIndex: number, stage: number):
      'unknown-target' | 'invalid-argument' | undefined {
    for (const v of this.vessels.values()) {
      const part = v.parts.find((p) => p.id === partId);
      const s = part?.slices.find((x) => x.tank === tank && x.slice === sliceIndex);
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
      // A cooler short of power shows on its tank's slices too.
      if (coolers.length) this.changes.push({ kind: 'tanks', vessel: v.id, parts: coolers, removed: [] });
    }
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

  /** What a cooled slice's cooler draws now, and at its stage, watts. */
  coolerOf(part: MockPart, s: MockSlice): { power: number; rated: number; heat: number } {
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
        for (const s of p.slices) {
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
    if (!controllable(v)) return { status: 'refused', message: `${v.name} has no command part: its staging cannot be changed` };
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
    for (const p of debris.parts) for (const s of p.slices) { this.settle(s); this.setRate(s, p); }
    this.vessels.set(debris.id, debris);
    this.settlePower();
    this.changes.push(
      { kind: 'vessels', upserted: [debris.id], removed: [] },
      { kind: 'structure', vessel: v.id },
      { kind: 'tanks', vessel: v.id, parts: [], removed: dropped.filter((p) => p.slices.length).map((p) => p.id) },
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
  seedCraftFiles(on: boolean): void {
    this.craftFiles.clear();
    if (on) {
      for (const name of ['three-stage', 'two-stage', 'large', 'tanks', 'satellite', 'engines']) {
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
        loadedMass: c.craftParts().reduce(
          (a, p) => a + p.dryMass + (p.tanks ?? (p.auto ? [] : p.defaultTanks)).reduce((m, t) => m + t.amount * (MOCK_CATALOG.resources.find((r) => r.name === t.resource)?.density ?? 0), 0),
          0,
        ),
        description: c.description,
        savedAt: BigInt(this.savedAt.get(name) ?? 0),
      })),
    };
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
    // Settle the bus at launch; what it is now goes out with the snapshot.
    const before = this.changes;
    this.changes = [];
    this.settlePower();
    this.changes = before;
  }

  /** Bring (value, ut) up to now at the old rate. */
  private settle(s: MockSlice): void {
    s.value = Math.max(0, Math.min(s.capacity, s.value + s.rate * (this.ut - s.ut)));
    s.ut = this.ut;
  }

  private setRate(s: MockSlice, part: MockPart): void {
    const burn = this.burning === part.stage ? s.burn : 0;
    const boiloff = s.coolingStage === 0 ? s.boiloff : s.coolingStage === 1 ? s.boiloff / 4 : 0;
    s.rate = s.value > 0 && burn + boiloff > 0 ? -(burn + boiloff) : 0;
  }

  private dryUt(s: MockSlice): number {
    return s.rate < 0 ? s.ut + s.value / -s.rate : Infinity;
  }

  private nextDryUt(): number {
    let t = Infinity;
    for (const v of this.vessels.values())
      for (const p of v.parts) for (const s of p.slices) t = Math.min(t, this.dryUt(s));
    return t;
  }

  // A tank ran dry at exactly this.ut: set it to zero, not "close to zero",
  // and stop every flow that depended on it (its stage flames out).
  private settleDry(): void {
    for (const v of this.vessels.values()) {
      const touched: number[] = [];
      let flameout = false;
      for (const p of v.parts) {
        for (const s of p.slices) {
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
