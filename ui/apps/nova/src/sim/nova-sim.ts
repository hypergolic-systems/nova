// Dev-only Nova-aware Ksp wrapper. Delegates everything to a real
// `SimulatedKsp` (so the navball / staging / PAW continue to work
// against the Dragonglass fixtures), but intercepts subscriptions to
// the Nova-prefixed topics — `NovaVesselStructure/<id>`,
// `NovaPart/<id>`, `NovaScience/<id>`, `NovaStorage/<id>` — and
// emits canned frames so the SCI / PWR / RES views have something
// to render in the browser.
//
// The fixture data is shaped to match the live broadcaster's wire
// format (positional tuples). See `nova-topics.ts` for the type-level
// contract; this file is the only place that ever produces those
// tuples by hand (the C# side uses JsonWriter).
//
// A 100 ms internal timer ticks the simulation forward so the science
// indicators show motion: altitude oscillates through Kerbin's atm
// layers (~90 s period), the LTS body marker drifts around the orbit
// ring, and active-slice fidelity ramps + resets at slice boundaries.

import { SimulatedKsp } from '@dragonglass/telemetry/simulated';
import type { Ksp, Topic } from '@dragonglass/telemetry/core';
import type {
  NovaVesselStructureFrame,
  NovaPartFrame,
  NovaPartStructFrame,
  NovaResourceFrame,
  NovaComponentFrame,
  NovaScienceFrame,
  NovaStorageFrame,
  NovaAtmExperimentFrame,
  NovaLtsExperimentFrame,
  NovaScienceFileFrame,
  NovaVesselStateFrame,
  NovaOrbitFrame,
  NovaCommsFrame,
  NovaCrewRosterFrame,
  TankCustomEntry,
} from '../telemetry/nova-topics';

// Match Dragonglass's simulator's active vessel id so flight.vesselId
// resolves consistently. Hard-coded — there's no public getter for it
// on the SimulatedKsp class, but the value is stable across DG versions.
const SIM_VESSEL_ID = 'sim-vessel';

const VESSEL_STRUCT_PREFIX = 'NovaVesselStructure/';
const EDITOR_STRUCT_TOPIC  = 'NovaEditorShipStructure/editor';
const PART_PREFIX     = 'NovaPart/';
const SCIENCE_PREFIX  = 'NovaScience/';
const STORAGE_PREFIX  = 'NovaStorage/';
const STATE_PREFIX    = 'NovaVesselState/';
const ORBIT_PREFIX    = 'NovaOrbit/';
const COMMS_PREFIX    = 'NovaComms/';
const CREW_PREFIX     = 'NovaCrewRoster/';

// `?craft=full` flies a second fixture vessel that carries one of every
// kind of hardware the mod reports, so every section of the vessel view
// and every control can be exercised in a browser. The default stays the
// small probe stack.
const FULL_CRAFT = new URLSearchParams(globalThis.location?.search ?? '').get('craft') === 'full';

// What the controls of the full craft switch. The mod's topics answer no
// command; the state changing in the next frame is the answer.
const sw = {
  solarOut: [true, false] as boolean[],
  radiatorOut: false,
  antennaOut: false,
  engineOn: true,
  reactorOn: false,
  reactorThrottle: 0.4,
  ionTripped: true,
  testLoad: false,
  coolerStage: 1,
  gooOpen: false,
};

// ---------- Time + environment simulation -------------------------

// Kerbin year — used to drive LTS phase / slice boundaries. Real
// Kerbin: 9_203_545 s. Plays back fast enough below to demo a slice
// rollover within ~30 s real time.
const KERBIN_YEAR_S = 9_203_545;
const SLICES_PER_YEAR = 12;
const SLICE_DURATION_S = KERBIN_YEAR_S / SLICES_PER_YEAR;

// One real-time second = this many sim seconds. Tuned so a slice
// elapses in ~30 s real time (you can watch the orange wedge fill
// and snap to the next slice without leaving the tab).
const SIM_TIME_SCALE = SLICE_DURATION_S / 30;

// Atmosphere oscillation. simAltitude sweeps 15 km ↔ 75 km on a 90 s
// real-time period — crosses 18 km / 45 km / 70 km so you watch the
// pointer move across layer boundaries.
const ALT_PERIOD_S = 90;
const ALT_MIN_M = 15_000;
const ALT_MAX_M = 75_000;

const realTimeSec = (): number => performance.now() / 1000;

// LTS subjects that already have files in storage. Slices 0–2 sealed
// at full fidelity; slice 3 mid-fill from a previous attempt; slice 4
// barely started. The active accumulator (currentSliceIndex) is
// driven separately by simNowUT so the fixture doesn't pre-seal it.
const SAVED_LOCAL_LTS: [number, number][] = [
  [0, 1.00],
  [1, 1.00],
  [2, 1.00],
  [3, 0.74],
  [4, 0.31],
];

// ---------- Fixture: a small probe stack with science gear ---------

// Tuple shapes minus the leading partId — fixture builders return
// these and `frameFor` prepends the id.
type InstrumentEntry = [
  instrumentName: string,
  experiments: (NovaAtmExperimentFrame | NovaLtsExperimentFrame)[],
];
type ScienceBody = [instruments: InstrumentEntry[]];
type StorageBody = [
  usedBytes: number,
  capacityBytes: number,
  fileCount: number,
  files: NovaScienceFileFrame[],
];

interface PartFixture {
  id: string;
  name: string;       // KSP internal part name
  title: string;      // Player-facing
  parentId: string | null;
  /** Resources + virtual-component view — published on NovaPart/<id>. */
  build: () => NovaComponentFrame[];
  /** Optional science payload — published on NovaScience/<id> if set. */
  buildScience?: () => ScienceBody;
  /** Optional storage payload — published on NovaStorage/<id> if set. */
  buildStorage?: () => StorageBody;
}

// Each tuple: [name, topAlt]. Mirrors
// `AtmosphericProfileExperiment.Layers["Kerbin"]` C#-side so the sim
// and live wire frames produce identical shapes.
const KERBIN_LAYERS: [string, number][] = [
  ['troposphere',  18_000],
  ['stratosphere', 45_000],
  ['mesosphere',   70_000],
];

// Surface floor (m) — mirror of C# `SurfaceFloorMeters`. Below this
// altitude, layer detection returns null and (in dev sim) the
// telemetry currentLayerName flips to "surface".
const ATM_SURFACE_FLOOR_M = 1_000;

// Effective bottom altitude for fidelity-span purposes — first layer
// floors at the surface; subsequent layers start at the previous
// layer's top.
function layerBottomAlt(layerIdx: number): number {
  return layerIdx === 0
    ? ATM_SURFACE_FLOOR_M
    : KERBIN_LAYERS[layerIdx - 1][1];
}

const INSTRUMENT = '2HOT Thermometer';

// Build a complete-or-partial atm-profile file frame from recorded
// altitude bounds. Fidelity comes from altitude-coverage: span vs
// effective layer span (top - max(prev layer top, surface floor)).
function makeAtmFile(
  layer: 'troposphere' | 'stratosphere' | 'mesosphere',
  recMinAlt: number, recMaxAlt: number,
  producedAt: number,
): NovaScienceFileFrame {
  const idx = KERBIN_LAYERS.findIndex(([n]) => n === layer);
  const [, top] = KERBIN_LAYERS[idx];
  const bottom  = layerBottomAlt(idx);
  const span    = top - bottom;
  const captured = Math.max(0, recMaxAlt - recMinAlt);
  const fidelity = span > 0 ? Math.min(1, captured / span) : 0;
  return [
    `atm-profile@Kerbin:${layer}`,
    'atm-profile',
    fidelity,
    producedAt,
    INSTRUMENT,
    recMinAlt, recMaxAlt,
    0, 0, 0,             // start_ut / end_ut / slice_duration unused
  ];
}

// Build an interpolated lts file. start_ut = startUT, end_ut = endUT,
// slice_duration = SLICE_DURATION_S. Fidelity is recomputed at read
// time, so the cached snapshot is just informational.
function makeLtsFile(sliceIdx: number, startUT: number, endUT: number): NovaScienceFileFrame {
  const span = endUT - startUT;
  const cached = Math.max(0, Math.min(1, span / SLICE_DURATION_S));
  return [
    `lts@Kerbin:SrfLanded:${sliceIdx}`,
    'lts',
    cached,
    startUT,
    INSTRUMENT,
    0, 0,                // direct fields unused
    startUT, endUT, SLICE_DURATION_S,
  ];
}

// Storage seed. Mk1 holds atm-profile records from a prior mission;
// OKTO2 holds lts records. Atm files show varied coverage: tropo only
// got 1–10 km (partial fill); strato fully covered; meso untracked.
const MK1_FILES: NovaScienceFileFrame[] = [
  // Troposphere — covered 1–10 km of the effective 1–18 km span ≈ 53%.
  makeAtmFile('troposphere',  1_000, 10_000, 120),
  // Stratosphere — fully covered.
  makeAtmFile('stratosphere', 18_000, 45_000, 480),
];
const OKTO2_FILES: NovaScienceFileFrame[] = [
  makeLtsFile(0, 0,                                                SLICE_DURATION_S),
  makeLtsFile(1, SLICE_DURATION_S,                                 SLICE_DURATION_S * 2),
  makeLtsFile(2, SLICE_DURATION_S * 2,                             SLICE_DURATION_S * 3),
  makeLtsFile(3, SLICE_DURATION_S * 3 + SLICE_DURATION_S * 0.26,   SLICE_DURATION_S * 4),
  makeLtsFile(4, SLICE_DURATION_S * 4 + SLICE_DURATION_S * 0.69,   SLICE_DURATION_S * 5),
];

// User-toggle state for the two experiments. Mutated by `send()` when
// the SCI tab fires `setExperimentEnabled`. The next emit reads it.
// Defaults OFF — matches the C# defaults so the player has to opt
// each experiment in explicitly.
const simEnabled: Record<string, boolean> = {
  'atm-profile': false,
  'lts':         false,
};

// Atm transit bracket — tracked per real-time tick from `simAltitude`.
// Resets when the vessel crosses a layer boundary.
let simAtmLastLayer: string = '';
let simAtmTransitMin = Infinity;
let simAtmTransitMax = -Infinity;

// LTS recorded-phase bracket — same idea; resets on slice rollover.
let simLtsLastSlice = -1;
let simLtsRecordedMin = Infinity;
let simLtsRecordedMax = -Infinity;

function currentLayerName(altitude: number): string {
  if (altitude < ATM_SURFACE_FLOOR_M) return 'surface';
  for (const [name, top] of KERBIN_LAYERS) if (altitude < top) return name;
  return '';
}

function currentAltitude(): number {
  const phase = (realTimeSec() / ALT_PERIOD_S) * Math.PI * 2;
  // Sine swing centred between min/max.
  const mid = (ALT_MIN_M + ALT_MAX_M) / 2;
  const amp = (ALT_MAX_M - ALT_MIN_M) / 2;
  return mid + Math.sin(phase) * amp;
}

function currentSimUT(): number {
  return realTimeSec() * SIM_TIME_SCALE;
}

function ltsState() {
  const ut = currentSimUT();
  const phase = (ut % KERBIN_YEAR_S) / KERBIN_YEAR_S;
  const sliceIdx = Math.floor(phase * SLICES_PER_YEAR);
  const sliceStart = sliceIdx * SLICE_DURATION_S;
  const intoSlice = (ut % KERBIN_YEAR_S) - sliceStart;
  const phaseInSlice = intoSlice / SLICE_DURATION_S;
  // On odd-indexed slices, simulate "instrument turned on late" — the
  // accumulator lags real elapsed time by 30%, so the slice will seal
  // at partial fidelity. Drives the dull-orange variant in the demo.
  const lagFraction = sliceIdx % 2 === 1 ? 0.3 : 0;
  const activeFid = Math.max(0, Math.min(1, phaseInSlice - lagFraction));
  const willComplete = activeFid + (1 - phaseInSlice) >= 0.99;
  return { phase, sliceIdx, activeFid, willComplete };
}

// Storage display-bytes lerps with each file's fidelity, mirroring
// `DataStorage.DisplayedBytes` C#-side.
function storageDisplayedBytes(files: NovaScienceFileFrame[]): number {
  let total = 0;
  for (const f of files) {
    const exp = f[1];
    const size = exp === 'lts' ? 5_000 : 1_000;
    const fid  = Math.max(0, Math.min(1, f[2]));
    total += fid * size;
  }
  return Math.round(total);
}

function buildThermometerInstrument(): InstrumentEntry {
  const altitude = currentAltitude();
  const lts = ltsState();
  const layerName = currentLayerName(altitude);
  // "surface" is a UI sentinel for sub-floor; doesn't count as being
  // in a real layer for transit / activity purposes.
  const inLayer = layerName !== '' && layerName !== 'surface';

  // Track atm transit bracket. Reset on layer change.
  const atmEnabled = simEnabled['atm-profile'];
  if (atmEnabled && layerName !== simAtmLastLayer) {
    simAtmTransitMin = inLayer ? altitude : Infinity;
    simAtmTransitMax = inLayer ? altitude : -Infinity;
  } else if (atmEnabled && inLayer) {
    simAtmTransitMin = Math.min(simAtmTransitMin, altitude);
    simAtmTransitMax = Math.max(simAtmTransitMax, altitude);
  }
  simAtmLastLayer = layerName;
  const atmHasBracket = simAtmTransitMax >= simAtmTransitMin;

  // Track lts recorded-phase bracket. Reset on slice rollover.
  const ltsEnabled = simEnabled['lts'];
  if (ltsEnabled && lts.sliceIdx !== simLtsLastSlice) {
    simLtsRecordedMin = lts.phase;
    simLtsRecordedMax = lts.phase;
  } else if (ltsEnabled) {
    simLtsRecordedMin = Math.min(simLtsRecordedMin, lts.phase);
    simLtsRecordedMax = Math.max(simLtsRecordedMax, lts.phase);
  }
  simLtsLastSlice = lts.sliceIdx;
  const ltsHasBracket = ltsEnabled && simLtsRecordedMax >= simLtsRecordedMin;

  const atmActive = atmEnabled && inLayer;
  const ltsActive = ltsEnabled;

  // Cheap stand-in for KSP's atmospheric temperature curve so the
  // sim has something plausible to feed the temp plot — lapse rate
  // through the troposphere, isotherm above, with a 100 K floor.
  const tempK = Math.max(100, 290 - altitude * 0.0035);

  const atmFrame: NovaAtmExperimentFrame = [
    'EXA',
    'atm-profile',
    atmActive ? 1 : 0,
    1,                                     // willComplete (atm always 1 today)
    atmEnabled ? 1 : 0,
    layerName,                              // "" / "surface" / layer name
    atmHasBracket ? simAtmTransitMin  : 0,
    atmHasBracket ? simAtmTransitMax  : 0,
    atmEnabled ? 'Mk1 Command Pod' : '',
    'Kerbin',
    altitude,
    tempK,
    KERBIN_LAYERS,
    MK1_FILES.map((f) => [
      f[0].split(':')[1],   // "atm-profile@Kerbin:troposphere" → "troposphere"
      f[2],                  // cached fidelity
    ]),
    [],
  ];
  const ltsFrame: NovaLtsExperimentFrame = [
    'EXL',
    'lts',
    ltsActive ? 1 : 0,
    lts.willComplete ? 1 : 0,
    ltsEnabled ? 1 : 0,
    ltsHasBracket ? simLtsRecordedMin : 0,
    ltsHasBracket ? simLtsRecordedMax : 0,
    ltsEnabled ? 'OKTO2 Probe Core' : '',
    'Kerbin',
    'SrfLanded',
    'Kerbin',
    SLICES_PER_YEAR,
    KERBIN_YEAR_S,
    lts.sliceIdx,
    lts.phase,
    ltsActive ? lts.activeFid : 0,
    SAVED_LOCAL_LTS,
    [],
  ];
  return ['2HOT Thermometer', [atmFrame, ltsFrame]];
}

function buildThermometerScience(): ScienceBody {
  return [[buildThermometerInstrument()]];
}

// ---------- Editor-scene fixtures ----------------------------------

// Mutable fixture state for tanks visible in the editor's Vessel
// window. Each entry has a fixed `volume` (the part prefab's geometric
// capacity) plus a mutable `tanks` list — `setTankCustom` rewrites the
// list in place so the round-trip mirrors the C# Reconfigure path.
//
// The shape is deliberately separate from FIXTURE_PARTS (flight
// fixtures): the two scenes never share a structure frame, and the
// editor side needs mutability that the flight side doesn't.
interface EditorTankFixture {
  id: string;
  name: string;
  title: string;
  parentId: string | null;
  volume: number;
  tanks: { resource: string; capacity: number; contents: number; tier: number }[];
}

// `?scene=editor&craft=pelican` builds the Pelican lander instead of the
// test stack.
const PELICAN_CRAFT = new URLSearchParams(globalThis.location?.search ?? '').get('craft') === 'pelican';

const PELICAN_TANKS: EditorTankFixture[] = [
  {
    id: '7201',
    name: 'cryoTank',
    title: 'CT-4 Cryogenic Tank',
    parentId: '7200',
    volume: 4300,
    tanks: [
      { resource: 'Liquid Hydrogen', capacity: 3200, contents: 3200, tier: 0 },
      { resource: 'Liquid Oxygen',   capacity: 1100, contents: 1100, tier: 0 },
    ],
  },
];

// The rest of the Pelican: parts with no tank. Figures are the rated ones
// the mod reports in the editor, where no solver runs.
const PELICAN_PARTS: { id: string; name: string; title: string; parentId: string | null; build: () => NovaComponentFrame[] }[] = [
  { id: '7200', name: 'landerCabinSmall', title: 'Mk2 Lander Can', parentId: null, build: () => [['C', 0, 0, 0, 0, 38]] },
  { id: '7202', name: 'batteryBank', title: 'Z-1K Battery', parentId: '7200', build: () => [['B', 1, 300_000, 0]] },
  { id: '7203', name: 'batteryBank', title: 'Z-1K Battery', parentId: '7200', build: () => [['B', 1, 300_000, 0]] },
  { id: '7204', name: 'solarPanels5', title: 'OX-STAT Panel', parentId: '7200', build: () => [['S', 0, 0, 1, 0, 0, 30]] },
  { id: '7205', name: 'solarPanels5', title: 'OX-STAT Panel', parentId: '7200', build: () => [['S', 0, 0, 1, 0, 0, 30]] },
  { id: '7206', name: 'liquidEngine3', title: 'LV-909 Terrier', parentId: '7201', build: () => [['E', 0, 3, 0, 0, 0, 60, 345]] },
  { id: '7207', name: 'longAntenna', title: 'Communotron 16', parentId: '7200', build: () => [['A', 1_100_000, 1.2e7, 30, 12, 0, 1, 1]] },
  { id: '7208', name: 'advSasModule', title: 'Small Reaction Wheel', parentId: '7200', build: () => [['W', 0, 0, 1, 0, 30, 12]] },
];

const TEST_STACK_TANKS: EditorTankFixture[] = [
  {
    id: '7001',
    name: 'fuelTank4-2',
    title: 'FL-T800 Kerolox Tank',
    parentId: null,
    volume: 4000,
    tanks: [
      { resource: 'RP-1',          capacity: 1600, contents: 1600, tier: 0 },
      { resource: 'Liquid Oxygen', capacity: 2400, contents: 2400, tier: 0 },
    ],
  },
  {
    id: '7002',
    name: 'monoTank',
    title: 'FL-R10 Monoprop Tank',
    parentId: '7001',
    volume: 1000,
    // Partial fill so the contents-slider visualization has a non-trivial
    // starting state to demo against.
    tanks: [
      { resource: 'Hydrazine', capacity: 1000, contents: 600, tier: 0 },
    ],
  },
  {
    id: '7003',
    name: 'cryoTank',
    title: 'C-2H Hydrolox Tank',
    parentId: '7001',
    volume: 10000,
    tanks: [
      { resource: 'Liquid Hydrogen', capacity: 7400, contents: 7400, tier: 0 },
      { resource: 'Liquid Oxygen',   capacity: 2600, contents: 2600, tier: 0 },
    ],
  },
  {
    id: '7004',
    name: 'xenonTank',
    title: 'PB-X750 Xenon Container',
    parentId: '7001',
    volume: 700,
    // Empty by default — exercises the FREE/unused trailing tile after
    // the user pulls a tank down via drag handle.
    tanks: [
      { resource: 'Xenon', capacity: 700, contents: 0, tier: 0 },
    ],
  },
];

const EDITOR_TANK_FIXTURES: EditorTankFixture[] = PELICAN_CRAFT ? PELICAN_TANKS : TEST_STACK_TANKS;
const EDITOR_SHIP_NAME = PELICAN_CRAFT ? 'Pelican' : 'Editor Test Stack';

function findEditorTank(partId: string): EditorTankFixture | undefined {
  return EDITOR_TANK_FIXTURES.find((p) => p.id === partId);
}

// ---------- Flight-scene fixtures ----------------------------------

const FIXTURE_PARTS: PartFixture[] = [
  {
    id: '5001',
    name: 'mk1pod_v2',
    title: 'Mk1 Command Pod',
    parentId: null,
    build: () => [
      // Battery: 50% SoC, slow drain.
      ['B', 0.5, 200, -0.4],
      // Command idle draw.
      ['C', 0.05, 0, 0, 0, 0.05],
    ],
    // Small science drive — holds the atm-profile files.
    buildStorage: () => [
      storageDisplayedBytes(MK1_FILES),
      51_200,
      MK1_FILES.length,
      MK1_FILES,
    ],
  },
  {
    id: '5002',
    name: 'sensorThermometer',
    title: '2HOT Thermometer',
    parentId: '5001',
    build: () => [],   // no resources / components — pure instrument
    buildScience: buildThermometerScience,
  },
  {
    id: '5003',
    name: 'probeCoreOcto_v2',
    title: 'OKTO2 Probe Core',
    parentId: '5001',
    build: () =>
      FULL_CRAFT
        ? [
            // Probe core with a stored-commands ledger and a test load.
            ['P', 0.02, sw.testLoad ? 1000 : 0, 1000, sw.testLoad ? 1 : 0, 0.02, 3, 5200, 8192, sw.antennaOut ? 40 : 0, 0.17, 12],
          ]
        : [
            // Command idle draw.
            ['C', 0.02, 0, 0, 0, 0.02],
          ],
    // Larger drive on the probe core — holds the LTS files.
    buildStorage: () => [
      storageDisplayedBytes(OKTO2_FILES),
      102_400,
      OKTO2_FILES.length,
      OKTO2_FILES,
    ],
  },
];

const FIXTURE_VESSEL_NAME = FULL_CRAFT ? 'Kestrel' : 'Probe Lab I';

// One of everything. Figures are plausible, not simulated.
const FULL_PARTS: PartFixture[] = [
  {
    id: '6001', name: 'solarPanels4', title: 'OX-4L Solar Array A', parentId: '5001',
    build: () => [['S', sw.solarOut[0] ? 142 : 0, sw.solarOut[0] ? 160 : 0, sw.solarOut[0] ? 1 : 0, 1, 1, 160]],
  },
  {
    id: '6002', name: 'solarPanels4', title: 'OX-4L Solar Array B', parentId: '5001',
    build: () => [['S', sw.solarOut[1] ? 142 : 0, sw.solarOut[1] ? 160 : 0, sw.solarOut[1] ? 1 : 0, 1, 1, 160]],
  },
  {
    id: '6003', name: 'rtg', title: 'PB-NUK Generator', parentId: '5001',
    build: () => [['R', 68, 68, 75, 0.6, 1180, sw.radiatorOut ? 900 : 0, sw.radiatorOut ? 0 : 310, sw.radiatorOut ? 212 : 388, 600, sw.radiatorOut ? -0.04 : 0.012]],
  },
  {
    id: '6004', name: 'fuelCell', title: 'Fuel Cell', parentId: '5001',
    build: () => [['F', 0, 1500, 0, Infinity, 0.82, 0]],
  },
  {
    id: '6005', name: 'batteryBankMini', title: 'Z-200 Battery', parentId: '5001',
    build: () => [['B', 0.64, 720_000, 96]],
  },
  {
    id: '6006', name: 'batteryBankMini', title: 'Z-200 Battery', parentId: '5001',
    build: () => [['B', 0.58, 720_000, 96]],
  },
  {
    id: '6007', name: 'advSasModule', title: 'Advanced Reaction Wheel', parentId: '5001',
    build: () => [['W', 22, 0, 0.71, 0, 150, 60]],
  },
  {
    id: '6008', name: 'foldingRadSmall', title: 'Folding Radiator', parentId: '5001',
    build: () => [['X', sw.radiatorOut ? 1420 : 0, sw.radiatorOut ? 2500 : 0, sw.radiatorOut ? 1 : 0, 1, 1, sw.radiatorOut ? 17 : 0, 30]],
  },
  {
    id: '6009', name: 'HighGainAntenna', title: 'HG-55 High Gain Antenna', parentId: '5001',
    build: () => [['A', 5_700_000, 2.5e10, 240, 40, sw.antennaOut ? 1 : 0, 1, 1]],
  },
  {
    id: '6010', name: 'liquidEngine3', title: 'LV-909 Terrier', parentId: '5001',
    build: () => [['E', sw.engineOn ? 1 : 0, sw.engineOn ? 0 : 3, 0, sw.engineOn ? 0.5 : 0, sw.engineOn ? 30 : 0, 60, 345]],
  },
  {
    id: '6011', name: 'nuclearEngine', title: 'LV-N Nerv', parentId: '5001',
    build: () => [['N', sw.reactorOn ? 3 : 0, sw.reactorOn ? 2140 : 310, sw.reactorOn ? Math.max(0, sw.reactorThrottle - 0.12) : 0, sw.reactorOn ? sw.reactorThrottle : 0,
      sw.reactorOn ? 60 * Math.max(0, sw.reactorThrottle - 0.12) : 0, 60, sw.reactorOn ? 0.9 : 0, sw.reactorOn ? 4.1e7 : 0, 0]],
  },
  {
    id: '6012', name: 'ionEngine', title: 'IX-6315 Dawn', parentId: '5001',
    build: () => [['I', sw.ionTripped ? 1 : 0, sw.ionTripped ? 1 : 0, sw.ionTripped ? 0 : 0.6, 1, sw.ionTripped ? 0.2 : 1, sw.ionTripped ? 402 : 512, 620, sw.ionTripped ? 0 : 5200, sw.ionTripped ? 0 : 1700, sw.ionTripped ? 0 : 1700, 8700]],
  },
  {
    id: '6013', name: 'landingLeg1', title: 'LT-1 Landing Strut', parentId: '5001',
    build: () => [['J', 0, 0, 1, 0, 0, 0, 0, 45], ['J', 0, 0, 1, 0, 0, 0, 0, 45], ['J', 0, 0, 1, 0, 0, 0, 0, 45]],
  },
  {
    id: '6014', name: 'cryoTank', title: 'CT-2 Cryogenic Tank', parentId: '5001',
    build: () => [['T', 3000, [
      ['Liquid Hydrogen', 2000, 1310, 2, sw.coolerStage, 1, sw.coolerStage > 0 ? 0 : 0.012, sw.coolerStage > 0 ? 210 : 0, sw.coolerStage > 0 ? 260 : 0],
      ['Liquid Oxygen', 1000, 640, 0, 0, 0, 0, 0, 0],
    ]]],
  },
  {
    id: '6015', name: 'GooExperiment', title: 'Mystery Goo Containment Unit', parentId: '5001',
    build: () => [['G', sw.gooOpen ? 1 : 0, 2, sw.gooOpen ? 0 : -1, sw.gooOpen ? 0.35 : 0, sw.gooOpen ? 42 : 0, [
      ['mystery-goo-prime', 0, 0, '', 0.004],
      ['mystery-goo-dark', 0, 0, '', 0.004],
    ]]],
  },
];


const flightParts = (): PartFixture[] => (FULL_CRAFT ? [...FIXTURE_PARTS, ...FULL_PARTS] : FIXTURE_PARTS);

// Per-vessel topics the mod publishes beside the per-part ones.
const SIM_T0 = realTimeSec();
function vesselStateFrame(): NovaVesselStateFrame {
  // situation 5 = orbiting.
  return [SIM_VESSEL_ID, FIXTURE_VESSEL_NAME, 5, 'Kerbin', FULL_CRAFT ? 18_400 : 2_100, flightParts().length, 1, 1];
}
function orbitFrame(): NovaOrbitFrame {
  const met = 3 * 3600 + 12 * 60 + (realTimeSec() - SIM_T0);
  return [SIM_VESSEL_ID, 'Kerbin', 252_000, 248_000, 0.003, 0.4, 2 * 3600 + 2 * 60, met, 0];
}
function commsFrame(): NovaCommsFrame {
  const up = !FULL_CRAFT || sw.antennaOut;
  return [SIM_VESSEL_ID, up ? 1 : 0, up ? 48_000 : 0, up ? 420 : 0, up ? 64_000 : 0, 96_000, 8, up ? 'KSC' : '', 0, 0, 0, 0];
}
function crewFrame(): NovaCrewRosterFrame {
  return [SIM_VESSEL_ID, [['5001', 'Jebediah Kerman', 'P', 0, 1]]];
}

/** The full craft's switches. True when the op was one of them. */
function applySwitch(partId: string, op: string, args: unknown[]): boolean {
  const on = args[0] === true;
  switch (op) {
    case 'setSolarDeployed':
      if (partId === '6001') sw.solarOut[0] = on;
      else if (partId === '6002') sw.solarOut[1] = on;
      return true;
    case 'setRadiatorDeployed': sw.radiatorOut = on; return true;
    case 'setAntennaDeployed': sw.antennaOut = on; return true;
    case 'setEngineActive': sw.engineOn = on; return true;
    case 'setReactorActive': sw.reactorOn = on; return true;
    case 'setReactorPlayerThrottle': sw.reactorThrottle = Number(args[0]) || 0; return true;
    case 'setIonResetTrip': sw.ionTripped = false; return true;
    case 'setCommandTestLoad': sw.testLoad = on; return true;
    case 'setGooCoverOpen': sw.gooOpen = on; return true;
    case 'setTankCooler': sw.coolerStage = Number((args[0] as number[])[0]) || 0; return true;
    default: return false;
  }
}

// ---------- The wrapper ---------------------------------------------

// --- Science archive fixture ---------------------------------------
// A programme a few years in: the home system well studied, the inner
// planets started, the outer system untouched. Enough to judge the R&D
// scene with real density (16 bodies, about 700 subjects).

const SCIENCE_ARCHIVE_TOPIC = 'NovaScienceArchive';

type ArchiveSubjectTuple = [variant: string, slice: number, fidelity: number, receivedAtUt: number, sourceVessel: string];

function buildScienceArchive(): [unknown[], unknown[]] {
  const LTS = ['SrfLanded', 'SrfSplashed', 'FlyingLow', 'FlyingHigh', 'InSpaceLow', 'InSpaceHigh'];
  // [body, parent, atmosphere layers, how thoroughly studied 0..1, vessel]
  const bodies: [string, string, string[], number, string][] = [
    ['Sun', '', [], 0.05, 'Jool Explorer'],
    ['Moho', 'Sun', [], 0, ''],
    ['Eve', 'Sun', ['troposphere', 'stratosphere', 'mesosphere', 'thermosphere'], 0.12, 'Eve Atmospheric Probe'],
    ['Gilly', 'Eve', [], 0, ''],
    ['Kerbin', 'Sun', ['troposphere', 'stratosphere', 'mesosphere', 'thermosphere'], 0.92, 'KSS Meridian'],
    ['Mun', 'Kerbin', [], 0.64, 'Pelican'],
    ['Minmus', 'Kerbin', [], 0.48, 'Minmus Base Alpha'],
    ['Duna', 'Sun', ['troposphere', 'stratosphere', 'mesosphere'], 0.27, 'Tumbleweed'],
    ['Ike', 'Duna', [], 0.18, 'Ike Survey Sat'],
    ['Dres', 'Sun', [], 0.09, 'Dres Surveyor 2'],
    ['Jool', 'Sun', ['troposphere', 'stratosphere', 'mesosphere', 'thermosphere'], 0, ''],
    ['Laythe', 'Jool', ['troposphere', 'stratosphere', 'mesosphere'], 0, ''],
    ['Vall', 'Jool', [], 0, ''],
    ['Tylo', 'Jool', [], 0, ''],
    ['Bop', 'Jool', [], 0, ''],
    ['Eeloo', 'Sun', [], 0, ''],
  ];
  // Deterministic pseudo-random in 0..1 so the fixture is stable.
  const noise = (i: number): number => {
    const x = Math.sin(i * 12.9898) * 43758.5453;
    return x - Math.floor(x);
  };
  const summaries: unknown[] = [];
  const grids: unknown[] = [];
  let seed = 1;
  for (const [body, parent, layers, coverage, vessel] of bodies) {
    let archived = 0;
    let possible = 0;
    const subject = (variant: string, slice: number, bias: number): ArchiveSubjectTuple => {
      possible++;
      const r = noise(seed++);
      if (r > coverage * bias) return [variant, slice, 0, 0, ''];
      archived++;
      const fidelity = Math.min(1, 0.35 + noise(seed++) * 0.75);
      return [variant, slice, fidelity, 9_201_600 * (1 + noise(seed++) * 1.2), vessel];
    };
    if (layers.length > 0) {
      grids.push([body, 'atm-profile', layers.map((l, i) => subject(l, -1, 1.2 - i * 0.2))]);
    }
    const situations = LTS.filter((sit) => {
      if (body === 'Sun' || body === 'Jool') return sit.startsWith('InSpace') || (body === 'Jool' && sit.startsWith('Flying'));
      if (sit === 'SrfSplashed') return body === 'Kerbin' || body === 'Eve' || body === 'Laythe';
      if (sit.startsWith('Flying')) return layers.length > 0;
      return true;
    });
    const lts: ArchiveSubjectTuple[] = [];
    situations.forEach((sit, si) => {
      for (let slice = 0; slice < 12; slice++) lts.push(subject(sit, slice, sit.startsWith('InSpace') ? 1.25 : 0.8 - si * 0.05));
    });
    grids.push([body, 'lts', lts]);
    summaries.push([body, parent, archived, possible]);
  }
  return [summaries, grids];
}

const SCIENCE_ARCHIVE_FRAME = buildScienceArchive();

const SPACE_CENTRE_TOPIC = 'NovaSpaceCentre';

export class NovaSimulatedKsp implements Ksp {
  private inner = new SimulatedKsp();

  // Track Nova topic subscribers per topic name. The 100 ms timer
  // re-emits frames to every callback, so live indicators (altitude
  // pointer, LTS active-fidelity, body marker) animate.
  private novaSubs = new Map<string, Set<(frame: unknown, t: number) => void>>();
  private tickHandle: ReturnType<typeof setInterval> | null = null;

  connect(): Promise<void> {
    if (this.tickHandle == null) {
      this.tickHandle = setInterval(() => this.tickEmit(), 100);
    }
    return this.inner.connect();
  }

  destroy(): void {
    if (this.tickHandle != null) {
      clearInterval(this.tickHandle);
      this.tickHandle = null;
    }
    this.novaSubs.clear();
    this.inner.destroy();
  }

  subscribe<T, Ops>(
    topic: Topic<T, Ops>,
    cb: (frame: T, tObserved: number) => void,
  ): () => void {
    if (this.isNovaTopic(topic.name)) {
      return this.subscribeNova(topic.name, cb as (f: unknown, t: number) => void);
    }
    return this.inner.subscribe(topic, cb);
  }

  send: Ksp['send'] = (topic, op, ...args) => {
    // The full craft's switches. Answered like the mod answers: after a
    // moment, by the state in the topic changing.
    if (FULL_CRAFT && topic.name.startsWith(PART_PREFIX) && FULL_PARTS.concat(FIXTURE_PARTS).some((p) => PART_PREFIX + p.id === topic.name)) {
      const partId = topic.name.slice(PART_PREFIX.length);
      const immediate = op === 'setReactorPlayerThrottle';
      setTimeout(() => {
        if (applySwitch(partId, op as string, args as unknown[])) this.tickEmit();
      }, immediate ? 0 : 600);
      return;
    }
    // Intercept editor tank reconfigures. setTankCustom carries the
    // resolved [resource, capacity, contents] triples; rewrite the
    // fixture's tanks array in place and force-emit so the UI sees
    // the round-trip on the next frame rather than waiting on the
    // 100 ms tick.
    if (topic.name.startsWith(PART_PREFIX) && op === 'setTankCustom') {
      const partId = topic.name.slice(PART_PREFIX.length);
      const fixture = findEditorTank(partId);
      const [entries] = args as unknown as [TankCustomEntry[]];
      if (fixture && Array.isArray(entries)) {
        const sumCap = entries.reduce((a, [, c]) => a + (c ?? 0), 0);
        if (sumCap <= fixture.volume + 1e-6) {
          // Mirror C# Reconfigure: every tank's tier resets to MLI on
          // a setTankCustom — the editor TankRowEditor follows up with
          // setTankInsulation in the same debounce burst to re-apply
          // the desired tier vector.
          fixture.tanks = entries
            .filter(([, c]) => (c ?? 0) > 0)
            .map(([resource, capacity, contents]) => ({
              resource,
              capacity,
              contents: Math.min(capacity, Math.max(0, contents)),
              tier: 0,
            }));
          this.tickEmit();
        }
        // Reject silently when the payload exceeds volume — mirrors
        // the C# handler's no-op-and-log behaviour.
      }
      return;
    }

    // Intercept setTankInsulation — fires right after setTankCustom in
    // the same burst, carrying the per-tank tier vector. Without this
    // handler the dev sim emits tier=0 every frame and the seed effect
    // overwrites the user's freshly-clicked tier back to MLI.
    if (topic.name.startsWith(PART_PREFIX) && op === 'setTankInsulation') {
      const partId = topic.name.slice(PART_PREFIX.length);
      const fixture = findEditorTank(partId);
      const [tiers] = args as unknown as [number[]];
      if (fixture && Array.isArray(tiers) && tiers.length === fixture.tanks.length) {
        // Client already validated the volume-penalty invariant; trust
        // the payload (mirrors the C# handler's contract).
        for (let i = 0; i < tiers.length; i++) {
          fixture.tanks[i].tier = tiers[i] | 0;
        }
        this.tickEmit();
      }
      return;
    }

    // Intercept Nova ops we recognise — currently just the experiment
    // toggle. Mutating `simEnabled` makes the next emit reflect the
    // change; we also force-emit immediately so the UI doesn't have to
    // wait for the next 100 ms tick to see the result.
    if (topic.name.startsWith(SCIENCE_PREFIX) && op === 'setExperimentEnabled') {
      // args = [instrumentIndex, experimentId, enabled]; the sim
      // hosts a single Thermometer per instrument-bearing fixture, so
      // we ignore instrumentIndex and key on experimentId only.
      const [, experimentId, enabled] = args as unknown as [number, string, boolean];
      simEnabled[experimentId] = enabled;
      // Reset transit/recorded brackets on disable so re-enable starts fresh.
      if (!enabled) {
        if (experimentId === 'atm-profile') {
          simAtmTransitMin = Infinity;
          simAtmTransitMax = -Infinity;
          simAtmLastLayer = '';
        } else if (experimentId === 'lts') {
          simLtsRecordedMin = Infinity;
          simLtsRecordedMax = -Infinity;
          simLtsLastSlice = -1;
        }
      }
      this.tickEmit();
      return;
    }
    this.inner.send(topic, op, ...args);
  };

  // The launch pad's clicks in the space centre (NovaSpaceCentre,
  // [padClicks]): the dev page's "pad" button stands in for the pad.
  private padClicks = 0;
  /** A click on the launch pad, as the mod counts it. */
  padClick(): void {
    this.padClicks++;
    this.tickEmit();
  }

  private isNovaTopic(name: string): boolean {
    return name === EDITOR_STRUCT_TOPIC
        || name === SPACE_CENTRE_TOPIC
        || name === SCIENCE_ARCHIVE_TOPIC
        || name.startsWith(VESSEL_STRUCT_PREFIX)
        || name.startsWith(PART_PREFIX)
        || name.startsWith(SCIENCE_PREFIX)
        || name.startsWith(STORAGE_PREFIX)
        || name.startsWith(STATE_PREFIX)
        || name.startsWith(ORBIT_PREFIX)
        || name.startsWith(COMMS_PREFIX)
        || name.startsWith(CREW_PREFIX);
  }

  // --- Nova topic dispatch ---

  private subscribeNova(
    topicName: string,
    cb: (frame: unknown, tObserved: number) => void,
  ): () => void {
    let set = this.novaSubs.get(topicName);
    if (!set) {
      set = new Set();
      this.novaSubs.set(topicName, set);
    }
    set.add(cb);

    // Replay the current frame on subscribe — same contract as the
    // live sidecar (subscribers see the latest snapshot immediately).
    const frame = this.frameFor(topicName);
    if (frame !== undefined) cb(frame, realTimeSec());

    return () => {
      set!.delete(cb);
      if (set!.size === 0) this.novaSubs.delete(topicName);
    };
  }

  private tickEmit(): void {
    if (this.novaSubs.size === 0) return;
    const t = realTimeSec();
    for (const [topicName, callbacks] of this.novaSubs) {
      const frame = this.frameFor(topicName);
      if (frame === undefined) continue;
      for (const cb of callbacks) cb(frame, t);
    }
  }

  private frameFor(topicName: string): unknown | undefined {
    if (topicName === SPACE_CENTRE_TOPIC) return [this.padClicks];
    if (topicName === SCIENCE_ARCHIVE_TOPIC) return SCIENCE_ARCHIVE_FRAME;
    if (topicName === VESSEL_STRUCT_PREFIX + SIM_VESSEL_ID) {
      return this.vesselStructureFrame();
    }
    if (topicName === EDITOR_STRUCT_TOPIC) {
      return this.editorShipStructureFrame();
    }
    if (topicName === STATE_PREFIX + SIM_VESSEL_ID) return vesselStateFrame();
    if (topicName === ORBIT_PREFIX + SIM_VESSEL_ID) return orbitFrame();
    if (topicName === COMMS_PREFIX + SIM_VESSEL_ID) return commsFrame();
    if (topicName === CREW_PREFIX + SIM_VESSEL_ID) return crewFrame();
    if (topicName.startsWith(STATE_PREFIX) || topicName.startsWith(ORBIT_PREFIX) || topicName.startsWith(COMMS_PREFIX) || topicName.startsWith(CREW_PREFIX)) return undefined;
    if (topicName.startsWith(PART_PREFIX)) {
      return this.partFrame(topicName.slice(PART_PREFIX.length));
    }
    if (topicName.startsWith(SCIENCE_PREFIX)) {
      return this.scienceFrame(topicName.slice(SCIENCE_PREFIX.length));
    }
    if (topicName.startsWith(STORAGE_PREFIX)) {
      return this.storageFrame(topicName.slice(STORAGE_PREFIX.length));
    }
    return undefined;
  }

  private vesselStructureFrame(): NovaVesselStructureFrame {
    const parts: NovaPartStructFrame[] = flightParts().map((p) => [
      p.id, p.name, p.title, p.parentId,
    ]);
    return [SIM_VESSEL_ID, FIXTURE_VESSEL_NAME, parts];
  }

  private editorShipStructureFrame(): NovaVesselStructureFrame {
    const all = PELICAN_CRAFT ? [...PELICAN_PARTS, ...EDITOR_TANK_FIXTURES] : EDITOR_TANK_FIXTURES;
    const parts: NovaPartStructFrame[] = all.map((p) => [
      p.id, p.name, p.title, p.parentId,
    ]);
    return ['editor', EDITOR_SHIP_NAME, parts];
  }

  private partFrame(partId: string): NovaPartFrame | undefined {
    const tank = findEditorTank(partId);
    if (tank) {
      const resources: NovaResourceFrame[] = tank.tanks.map((t) => [
        t.resource, t.contents, t.capacity, 0,
      ]);
      const components: NovaComponentFrame[] = [
        // Tier echoed from the fixture state so click-set tiers
        // survive the round-trip. Boiloff/EC/heat stay zero — the
        // editor sim doesn't run the LP, so TankRowEditor uses its
        // physics mirror for the prospective and committed readouts.
        ['T', tank.volume, tank.tanks.map((t) => {
          // Editor sim doesn't carry a runtime stage — assume max stage
          // for the tank's tier so the displayed numbers match what
          // the cooler would deliver if turned fully on in flight.
          const maxStage = t.tier === 3 /* ZBO */ ? 2 : t.tier === 2 /* BAC */ ? 1 : 0;
          return [
            t.resource, t.capacity, t.contents,
            t.tier,
            maxStage, // stage — editor view shows the "fully on" picture
            maxStage,
            0, // boiloffFractionPerDay
            0, // coolerEcW
            0, // coolerHeatW
          ];
        })],
      ];
      return [partId, resources, components];
    }
    const p = flightParts().find((q) => q.id === partId) ?? (PELICAN_CRAFT ? PELICAN_PARTS.find((q) => q.id === partId) : undefined);
    if (!p) return undefined;
    return [partId, [], p.build()];
  }

  private scienceFrame(partId: string): NovaScienceFrame | undefined {
    const p = flightParts().find((q) => q.id === partId);
    if (!p?.buildScience) return undefined;
    const [instruments] = p.buildScience();
    return [partId, instruments];
  }

  private storageFrame(partId: string): NovaStorageFrame | undefined {
    const p = flightParts().find((q) => q.id === partId);
    if (!p?.buildStorage) return undefined;
    const [used, cap, count, files] = p.buildStorage();
    return [partId, used, cap, count, files];
  }
}
