// Fixture worlds for developing and judging the HUD without a server.
// Dev only: imported by dev.ts, never by a scene entry, so none of this
// reaches the game bundle.
//
// A design proven on a three-part probe is not proven. The fleet here has
// a 1,012-part crewed station with 38 batteries, 24 solar arrays, 34
// tanks and a faulted scrubber; a probe four minutes from a dead battery;
// a launcher mid-burn; and a dozen other vessels spread from Kerbin to
// Jool, most of them fine. `?fixture=calm` is the same fleet with nothing
// wrong, which is the state the HUD should spend most of its life in.

import { DAY_S, YEAR_S, fmtEtaShort, fmtPercent, fmtQty, fmtSigned } from '../ui/format';
import {
  findStore,
  findUnit,
  sampleRamp,
  timeToBound,
  type Fact,
  type Body,
  type Flow,
  type Link,
  type Notice,
  type Ramp,
  type Situation,
  type Store,
  type Subsystem,
  type SubsystemId,
  type Unit,
  type VesselKind,
  type VesselSummary,
  type World,
} from './model';

/** station, probe, ascent, calm: a flight, with that vessel flown.
 *  programme, quiet, urgent, many, empty: the tracking station's worlds
 *  (nothing flown): the busy programme, the same with nothing wrong, the
 *  quiet one with a single warning, about two hundred vessels, none. */
export type FixtureName =
  | 'station' | 'probe' | 'ascent' | 'calm'
  | 'programme' | 'quiet' | 'urgent' | 'many' | 'empty';

/** A command handler mutates the world in place, as a solver result would. */
export type CommandHandler = (world: World, ut: number) => void;

export interface Fixture {
  world: World;
  commands: Record<string, CommandHandler>;
}

const UT0 = 2 * YEAR_S + 111 * DAY_S + 2 * 3600 + 14 * 60;
const MIN = 60;
const HOUR = 3600;

// --- builders ---------------------------------------------------------

function ramp(value: number, rate: number, max: number): Ramp {
  return { ut: UT0, value, rate, min: 0, max };
}

/** A resource row summing `count` identical stores, with its members. */
function bank(
  id: string,
  code: string,
  name: string,
  unit: string,
  count: number,
  capacityEach: number,
  fill: number,
  rateTotal: number,
  opts: { reserve?: number; memberName?: (i: number) => string; where?: (i: number) => string; spread?: number } = {},
): Store {
  const spread = opts.spread ?? 0.12;
  const children: Store[] = [];
  let sum = 0;
  for (let i = 0; i < count; i++) {
    // Deterministic scatter around the mean so members are not identical.
    const f = Math.max(0.02, Math.min(1, fill + spread * Math.sin(i * 2.399 + count)));
    sum += f;
    children.push({
      id: `${id}/${i}`,
      code,
      name: opts.memberName ? opts.memberName(i) : `${name} ${i + 1}`,
      unit,
      count: 1,
      where: opts.where?.(i),
      amount: ramp(f * capacityEach, rateTotal / count, capacityEach),
    });
  }
  // Rescale so the members sum to the stated fill.
  const k = (fill * count) / sum;
  for (const c of children) c.amount.value = Math.min(c.amount.max, c.amount.value * k);
  return {
    id,
    code,
    name,
    unit,
    count,
    reserve: opts.reserve,
    amount: ramp(fill * capacityEach * count, rateTotal, capacityEach * count),
    children: count > 1 ? children : undefined,
  };
}

function unit(id: string, name: string, count: number, value: number, extra: Partial<Unit> = {}): Unit {
  return { id, name, count, active: count, state: 'on', value, ...extra };
}

const sum = (units: Unit[]): number => units.reduce((a, u) => a + u.value, 0);

function watts(w: number): string {
  const q = fmtQty(w, 'W');
  return `${fmtSigned(q)} ${q.unit}`;
}

function storePercent(s: Store, ut: number): string {
  return fmtPercent(sampleRamp(s.amount, ut) / s.amount.max);
}

/** Power subsystem from a battery row and two unit lists. */
function power(battery: Store, supply: Unit[], demand: Unit[], supplyCapacity: number): Subsystem {
  return {
    id: 'pwr',
    headline: (ut, self) =>
      `${watts(sum(self.flows[0].units) - sum(self.flows[1].units))}  ${storePercent(self.stores[0], ut)}`,
    tile: (ut, self) => storePercent(self.stores[0], ut),
    stores: [battery],
    flows: [
      { label: 'Supply', unit: 'W', units: supply },
      { label: 'Demand', unit: 'W', units: demand },
    ],
    supplyCapacity,
    facts: [],
  };
}

function propellant(stores: Store[], dv?: number): Subsystem {
  const lowest = (ut: number, self: Subsystem): Store =>
    self.stores.reduce((a, b) => (sampleRamp(a.amount, ut) / a.amount.max < sampleRamp(b.amount, ut) / b.amount.max ? a : b));
  return {
    id: 'prp',
    headline: (ut, self) =>
      dv !== undefined ? `Δv ${dv.toLocaleString('en-US')} m/s` : `${lowest(ut, self).code} ${storePercent(lowest(ut, self), ut)}`,
    tile: (ut, self) =>
      dv !== undefined ? (dv >= 1000 ? (dv / 1000).toFixed(1) + 'k' : String(dv)) : storePercent(lowest(ut, self), ut),
    stores,
    flows: [],
    facts: dv !== undefined ? [{ label: 'Δv remaining', value: dv.toLocaleString('en-US'), unit: 'm/s' }] : [],
  };
}

function comms(link: string, rate: string, signal: number, extra: Fact[] = []): Subsystem {
  return {
    id: 'com',
    headline: () => (signal > 0 ? `${link}  ${fmtPercent(signal)}` : 'No link'),
    tile: () => (signal > 0 ? fmtPercent(signal) : 'NONE'),
    stores: [],
    flows: [],
    facts: [
      { label: 'Link', value: signal > 0 ? link : 'None' },
      { label: 'Data rate', value: rate },
      { label: 'Signal', value: fmtPercent(signal), severity: signal < 0.2 ? 'caution' : undefined },
      ...extra,
    ],
  };
}

function science(running: number, data: Store, experiments: Unit[]): Subsystem {
  return {
    id: 'sci',
    headline: (ut, self) => `${running} running  data ${storePercent(self.stores[0], ut)}`,
    tile: (ut, self) => storePercent(self.stores[0], ut),
    stores: [data],
    flows: experiments.length ? [{ label: 'Experiments', unit: 'W', units: experiments }] : [],
    facts: [],
  };
}

function crewSubsystem(names: [string, string, string][], berths: number): Subsystem {
  return {
    id: 'crw',
    headline: () => `${names.length} aboard of ${berths}`,
    tile: () => String(names.length),
    stores: [],
    flows: [],
    facts: names.map(([name, role, where]) => ({ label: name, value: `${role}, ${where}` })),
  };
}

function depletion(
  vesselId: string,
  subsystem: SubsystemId,
  store: Store,
  title: string,
  detail: string | undefined,
  cautionLead: number,
  warningLead: number,
  toFraction = 0,
): Notice | null {
  const r = store.amount;
  if (r.rate >= 0) return null;
  const target = toFraction * r.max;
  if (r.value <= target) return null;
  return {
    id: `${vesselId}/${store.id}/depletion`,
    vesselId,
    subsystem,
    title,
    detail,
    kind: 'forecast',
    ut: UT0 + (r.value - target) / -r.rate,
    cautionLead,
    warningLead,
    ref: store.id,
  };
}

// --- the station ------------------------------------------------------

function station(calm: boolean): { vessel: VesselSummary; notices: Notice[]; commands: Record<string, CommandHandler> } {
  const id = 'kss-meridian';

  const battery = bank('pwr/battery', 'EC', 'Batteries', 'J', 38, 10e6, 0.71, 6200, {
    memberName: (i) => `Z-4K battery ${i + 1}`,
    where: (i) => ['Truss P1', 'Truss S1', 'Node 2', 'Service module'][i % 4],
  });
  const supply: Unit[] = [
    unit('pwr/solar', 'Solar arrays', 24, 41_600, {
      children: Array.from({ length: 24 }, (_, i) =>
        unit(`pwr/solar/${i}`, `Gigantor ${i < 12 ? 'P' : 'S'}${(i % 12) + 1}`, 1, 41_600 / 24 + 40 * Math.sin(i * 1.7), {
          control: { id: `pwr/solar/${i}/deploy`, label: 'Retract', on: true },
        }),
      ),
    }),
    unit('pwr/rtg', 'RTGs', 2, 800),
    unit('pwr/fuelcell', 'Fuel cells', 4, 0, {
      active: 0,
      state: 'standby',
      note: 'start below 20%',
      control: { id: 'pwr/fuelcell/run', label: 'Start', on: false },
    }),
  ];
  const demand: Unit[] = [
    unit('pwr/d/labs', 'Science labs', 3, 11_800),
    unit('pwr/d/lss', 'Life support', 19, 9_200),
    unit('pwr/d/cryo', 'Cryocoolers', 6, 7_400),
    unit('pwr/d/comms', 'Antennas', 5, 2_600),
    unit('pwr/d/isru', 'Fabrication bay', 1, 2_400),
    unit('pwr/d/avionics', 'Avionics', 9, 1_100),
    unit('pwr/d/lights', 'Lighting', 46, 900),
    unit('pwr/d/heaters', 'Heaters', 12, 800),
  ];

  const lox = bank('prp/lox', 'LOX', 'Liquid oxygen', 'L', 12, 8_000, 0.61, 0, {
    memberName: (i) => `CT-8 cryo tank ${i + 1}`,
    where: (i) => `Depot ring ${i < 6 ? 'A' : 'B'}`,
  });
  const lh2 = bank('prp/lh2', 'LH₂', 'Liquid hydrogen', 'L', 12, 20_000, 0.44, -0.012, {
    reserve: 0.3,
    memberName: (i) => `CT-20 cryo tank ${i + 1}`,
    where: (i) => `Depot ring ${i < 6 ? 'A' : 'B'}`,
  });
  const n2h4 = bank('prp/n2h4', 'N₂H₄', 'Hydrazine', 'L', 8, 800, 0.88, 0, {
    memberName: (i) => `FL-R800 RCS tank ${i + 1}`,
  });
  const xe = bank('prp/xe', 'Xe', 'Xenon', 'L', 2, 720, 0.93, 0);

  const o2 = bank('lss/o2', 'O₂', 'Oxygen', 'L', 4, 4_500, 0.82, -0.0031);
  const h2o = bank('lss/h2o', 'H₂O', 'Water', 'L', 6, 1_500, 0.67, -0.0004);
  const food = bank('lss/food', 'Food', 'Food', 'kg', 8, 300, 0.58, -0.00027);
  // Cabin CO₂ partial pressure against the hazard limit. With scrubber B
  // saturated the remaining three cannot keep up.
  const co2: Store = {
    id: 'lss/co2',
    code: 'CO₂',
    name: 'Cabin CO₂',
    unit: 'Pa',
    count: 1,
    hazard: true,
    amount: ramp(640, calm ? 0 : (2000 - 640) / (2 * HOUR + 4 * MIN), 2000),
  };
  const scrubberB: Unit = calm
    ? unit('lss/scrubber/1', 'CO₂ scrubber B', 1, 420)
    : unit('lss/scrubber/1', 'CO₂ scrubber B', 1, 0, {
        active: 0,
        state: 'fault',
        note: 'bed saturated',
        control: { id: 'lss/scrubber/1/regen', label: 'Regenerate' },
      });
  const lssUnits: Unit[] = [
    unit('lss/scrubber', 'CO₂ scrubbers', 4, calm ? 1680 : 1260, {
      active: calm ? 4 : 3,
      state: calm ? 'on' : 'fault',
      note: calm ? undefined : '1 saturated',
      children: [
        unit('lss/scrubber/0', 'CO₂ scrubber A', 1, 420),
        scrubberB,
        unit('lss/scrubber/2', 'CO₂ scrubber C', 1, 420),
        unit('lss/scrubber/3', 'CO₂ scrubber D', 1, 420),
      ],
    }),
    unit('lss/electrolyser', 'Electrolysers', 3, 3_300),
    unit('lss/recycler', 'Water recyclers', 4, 1_900),
    unit('lss/greenhouse', 'Greenhouses', 6, 2_700),
    unit('lss/sabatier', 'Sabatier reactors', 2, 0, {
      active: 0,
      state: 'standby',
      control: { id: 'lss/sabatier/run', label: 'Start', on: false },
    }),
  ];

  const radiators = unit('thm/radiators', 'Radiators', 16, 48_300);
  const heat: Unit[] = [
    unit('thm/h/labs', 'Science labs', 3, 17_900),
    unit('thm/h/cryo', 'Cryocoolers', 6, 11_200),
    unit('thm/h/lss', 'Life support', 19, 9_000),
    unit('thm/h/fab', 'Fabrication bay', 1, 5_800),
    unit('thm/h/avionics', 'Avionics and comms', 14, 4_400),
  ];

  const data = bank('sci/data', 'Data', 'Data storage', 'B', 3, 80e9, 0.61, 4.2e6);

  const crew: [string, string, string][] = [
    ['Valentina Kerman', 'Pilot', 'Command module'],
    ['Bill Kerman', 'Engineer', 'Fabrication bay'],
    ['Bob Kerman', 'Scientist', 'Lab 1'],
    ['Tamara Kerman', 'Scientist', 'Lab 2'],
    ['Gus Kerman', 'Engineer', 'Node 2'],
    ['Linus Kerman', 'Scientist', 'Lab 3'],
    ['Wernher Kerman', 'Scientist', 'Lab 1'],
    ['Mortimer Kerman', 'Engineer', 'Habitat A'],
    ['Gene Kerman', 'Pilot', 'Habitat B'],
  ];

  const vessel: VesselSummary = {
    id,
    name: 'KSS Meridian',
    kind: 'Station',
    situation: 'Low Kerbin orbit',
    state: 'orbit',
    body: 'Kerbin',
    mission: 'Meridian',
    link: 'crewed',
    orbit: { body: 'Kerbin', ap: 252_400, pe: 248_100, period: 2 * HOUR + 2 * MIN, inclination: 0.4 },
    parts: 1012,
    crew: crew.length,
    launchedUt: UT0 - (1 * YEAR_S + 204 * DAY_S + 3 * HOUR),
    subsystems: {
      pwr: power(battery, supply, demand, 46_000),
      prp: propellant([lox, lh2, n2h4, xe]),
      thm: {
        id: 'thm',
        headline: () => `${fmtQty(sum(heat), 'W').text} of 62.0 kW rejected`,
        tile: () => fmtPercent(sum(heat) / 62_000),
        stores: [],
        flows: [
          { label: 'Rejection', unit: 'W', units: [radiators] },
          { label: 'Heat load', unit: 'W', units: heat },
        ],
        supplyCapacity: 62_000,
        facts: [
          { label: 'Hottest part', value: 'Lab 2, 318 K of 340 K' },
          { label: 'Coldest part', value: 'LH₂ tank 7, 19.8 K' },
        ],
      },
      lss: {
        id: 'lss',
        headline: (ut) => {
          const t = timeToBound(food.amount, ut);
          return `${crew.length} crew  ${t === null ? '' : fmtEtaShort(t) + ' of food'}`;
        },
        tile: (ut) => {
          const t = timeToBound(food.amount, ut);
          return t === null ? 'OK' : fmtEtaShort(t);
        },
        stores: [co2, o2, h2o, food],
        flows: [{ label: 'Equipment', unit: 'W', units: lssUnits }],
        facts: [],
      },
      com: comms('KSC via Kerbin Relay 2', '2.4 Mbit/s', 0.78, [{ label: 'Relaying for', value: '3 vessels' }]),
      crw: crewSubsystem(crew, 12),
      sci: science(3, data, [
        unit('sci/x/0', 'Materials bay', 2, 5_200),
        unit('sci/x/1', 'Long-term biology study', 1, 3_900, { note: 'day 41 of 120' }),
      ]),
    },
  };

  const notices: Notice[] = [
    {
      id: `${id}/eclipse-in`,
      vesselId: id,
      subsystem: 'pwr',
      title: 'Eclipse begins',
      detail: '21m in shadow. Batteries bottom out at 64%.',
      kind: 'forecast',
      ut: UT0 + 11 * MIN + 20,
    },
    {
      id: `${id}/los`,
      vesselId: id,
      subsystem: 'com',
      title: 'Signal lost behind Kerbin',
      detail: 'Back in 12m through Kerbin Relay 3.',
      kind: 'forecast',
      ut: UT0 + 37 * MIN + 10,
    },
    {
      id: `${id}/docking`,
      vesselId: id,
      subsystem: 'crw',
      title: 'Mule 3 arrives to dock',
      kind: 'plan',
      ut: UT0 + 1 * HOUR + 12 * MIN,
    },
    {
      id: `${id}/data-full`,
      vesselId: id,
      subsystem: 'sci',
      title: 'Data storage full',
      detail: 'Transmit or the biology study pauses.',
      kind: 'forecast',
      ut: UT0 + (0.39 * 240e9) / 4.2e6,
      cautionLead: 1 * HOUR,
      warningLead: 0,
      ref: 'sci/data',
    },
  ];
  const lh2Reserve = depletion(id, 'prp', lh2, 'LH₂ below reserve', 'Boil-off. Cryocoolers are holding 3 of 12 tanks.', 2 * DAY_S, 0, 0.3);
  if (lh2Reserve) notices.push(lh2Reserve);
  const foodOut = depletion(id, 'lss', food, 'Food runs out', undefined, 30 * DAY_S, 5 * DAY_S);
  if (foodOut) notices.push(foodOut);

  if (!calm) {
    notices.push(
      {
        id: `${id}/scrubber-b`,
        vesselId: id,
        subsystem: 'lss',
        title: 'CO₂ scrubber B saturated',
        detail: 'Regenerate the bed, or start a Sabatier reactor.',
        kind: 'condition',
        ut: null,
        severity: 'caution',
        ref: 'lss/scrubber/1',
      },
      {
        id: `${id}/co2-hazard`,
        vesselId: id,
        subsystem: 'lss',
        title: 'Cabin CO₂ reaches hazard level',
        detail: 'Three scrubbers cannot keep up with nine crew.',
        kind: 'forecast',
        ut: UT0 + 2 * HOUR + 4 * MIN,
        cautionLead: 6 * HOUR,
        warningLead: 20 * MIN,
        ref: 'lss/co2',
      },
    );
  }

  // Handlers reach everything through `world` (the reactive copy the HUD
  // holds), never through the locals above.
  const netPower = (v: VesselSummary): number => {
    const [sup, dem] = v.subsystems.pwr!.flows;
    return sum(sup.units) - sum(dem.units);
  };
  const toggle = (u: Unit, on: boolean, value: number, offNote?: string): void => {
    Object.assign(u, { state: on ? 'on' : 'standby', active: on ? u.count : 0, value: on ? value : 0, note: on ? undefined : offNote });
    if (u.control) Object.assign(u.control, { on, label: on ? 'Stop' : 'Start' });
  };
  const commands: Record<string, CommandHandler> = {
    [`${id}:lss/scrubber/1/regen`]: (world, ut) => {
      const v = world.vessels[id];
      Object.assign(findUnit(v, 'lss/scrubber')!, { active: 4, state: 'on', note: undefined, value: 1680 });
      Object.assign(findUnit(v, 'lss/scrubber/1')!, { active: 1, state: 'on', note: undefined, value: 420, control: undefined });
      const c = findStore(v, 'lss/co2')!;
      c.amount = { ...c.amount, ut, value: sampleRamp(c.amount, ut), rate: -0.06, min: 400 };
      world.notices = world.notices.filter((n) => n.id !== `${id}/scrubber-b` && n.id !== `${id}/co2-hazard`);
    },
    [`${id}:lss/sabatier/run`]: (world) => {
      const u = findUnit(world.vessels[id], 'lss/sabatier')!;
      toggle(u, u.state !== 'on', 1400);
    },
    [`${id}:pwr/fuelcell/run`]: (world, ut) => {
      const v = world.vessels[id];
      const u = findUnit(v, 'pwr/fuelcell')!;
      toggle(u, u.state !== 'on', 6000, 'start below 20%');
      const b = findStore(v, 'pwr/battery')!;
      b.amount = { ...b.amount, ut, value: sampleRamp(b.amount, ut), rate: netPower(v) };
    },
  };

  return { vessel, notices, commands };
}

// --- the probe --------------------------------------------------------

function probe(calm: boolean): { vessel: VesselSummary; notices: Notice[]; commands: Record<string, CommandHandler> } {
  const id = 'dres-surveyor-2';
  const deployed = calm;
  const demand: Unit[] = [
    unit('pwr/d/tx', 'Transmitter', 1, 18),
    unit('pwr/d/avionics', 'Probe core', 1, 9),
    unit('pwr/d/heater', 'Tank heater', 1, 6.3),
  ];
  const solar = unit('pwr/solar', 'Solar arrays', 2, deployed ? 86 : 0, {
    active: deployed ? 2 : 0,
    state: deployed ? 'on' : 'off',
    note: deployed ? undefined : 'retracted',
    control: { id: 'pwr/solar/deploy', label: deployed ? 'Retract' : 'Deploy', on: deployed },
  });
  const battery = bank('pwr/battery', 'EC', 'Battery', 'J', 1, 40_000, deployed ? 0.96 : 0.21, deployed ? 0 : -33.3);
  const n2h4 = bank('prp/n2h4', 'N₂H₄', 'Hydrazine', 'L', 1, 60, 0.74, 0);
  const xe = bank('prp/xe', 'Xe', 'Xenon', 'L', 1, 405, 0.52, 0);
  const data = bank('sci/data', 'Data', 'Data storage', 'B', 1, 2e9, 0.34, 1100);

  const vessel: VesselSummary = {
    id,
    name: 'Dres Surveyor 2',
    kind: 'Probe',
    situation: 'Dres orbit',
    state: 'orbit',
    body: 'Dres',
    mission: 'Dres Survey',
    link: 'direct',
    orbit: { body: 'Dres', ap: 61_200, pe: 58_900, period: 1 * HOUR + 14 * MIN, inclination: 86.2 },
    parts: 14,
    crew: 0,
    launchedUt: UT0 - (1 * YEAR_S + 12 * DAY_S),
    subsystems: {
      pwr: power(battery, [solar], demand, 90),
      prp: propellant([xe, n2h4], 1840),
      com: comms('KSC direct', '12 kbit/s', 0.31),
      sci: science(1, data, [unit('sci/x/0', 'Magnetometer survey', 1, 4, { note: 'orbit 212 of 400' })]),
    },
  };

  const notices: Notice[] = [];
  if (!deployed) {
    const dead = depletion(id, 'pwr', battery, 'Battery empty', 'Solar arrays are retracted. The probe goes silent.', 1 * HOUR, 10 * MIN);
    if (dead) notices.push(dead);
  }

  const commands: Record<string, CommandHandler> = {
    [`${id}:pwr/solar/deploy`]: (world, ut) => {
      const v = world.vessels[id];
      const arrays = findUnit(v, 'pwr/solar')!;
      const on = arrays.state !== 'on';
      Object.assign(arrays, { state: on ? 'on' : 'off', active: on ? 2 : 0, value: on ? 86 : 0, note: on ? undefined : 'retracted' });
      Object.assign(arrays.control!, { on, label: on ? 'Retract' : 'Deploy' });
      const b = findStore(v, 'pwr/battery')!;
      const [sup, dem] = v.subsystems.pwr!.flows;
      b.amount = { ...b.amount, ut, value: sampleRamp(b.amount, ut), rate: sum(sup.units) - sum(dem.units) };
      world.notices = world.notices.filter((n) => n.id !== `${id}/pwr/battery/depletion`);
      if (!on) {
        world.notices.push({
          id: `${id}/pwr/battery/depletion`,
          vesselId: id,
          subsystem: 'pwr',
          title: 'Battery empty',
          detail: 'Solar arrays are retracted. The probe goes silent.',
          kind: 'forecast',
          ut: ut + b.amount.value / -b.amount.rate,
          cautionLead: 1 * HOUR,
          warningLead: 10 * MIN,
          ref: 'pwr/battery',
        });
      }
    },
  };
  return { vessel, notices, commands };
}

// --- the launcher -----------------------------------------------------

function launcher(): { vessel: VesselSummary; notices: Notice[] } {
  const id = 'aurora-7';
  const burn = 48;
  const s2lox: Store = { ...bank('prp/s2/lox', 'LOX', 'Liquid oxygen', 'L', 1, 14_400, 0.19, -(0.19 * 14_400) / burn), where: 'Stage 2' };
  const s2rp1: Store = { ...bank('prp/s2/rp1', 'RP-1', 'Kerosene', 'L', 1, 9_200, 0.2, -(0.2 * 9_200) / (burn + 1.5)), where: 'Stage 2' };
  const s1lox: Store = { ...bank('prp/s1/lox', 'LOX', 'Liquid oxygen', 'L', 1, 2_800, 1, 0), where: 'Stage 1' };
  const s1lh2: Store = { ...bank('prp/s1/lh2', 'LH₂', 'Liquid hydrogen', 'L', 1, 7_600, 1, 0), where: 'Stage 1' };
  const n2h4 = bank('prp/n2h4', 'N₂H₄', 'Hydrazine', 'L', 2, 120, 0.97, -0.02);
  const battery = bank('pwr/battery', 'EC', 'Batteries', 'J', 2, 1.2e6, 0.94, -410);
  const o2 = bank('lss/o2', 'O₂', 'Oxygen', 'L', 1, 900, 0.99, -0.001);
  const food = bank('lss/food', 'Food', 'Food', 'kg', 1, 42, 1, -0.0001);
  const co2: Store = { id: 'lss/co2', code: 'CO₂', name: 'Cabin CO₂', unit: 'Pa', count: 1, hazard: true, amount: ramp(410, 0, 2000) };

  const vessel: VesselSummary = {
    id,
    name: 'Aurora 7',
    kind: 'Launcher',
    situation: 'Ascent over Kerbin',
    state: 'flying',
    body: 'Kerbin',
    link: 'crewed',
    orbit: { body: 'Kerbin', ap: 71_300, pe: -412_000, period: null, inclination: 0.1 },
    parts: 68,
    crew: 3,
    launchedUt: UT0 - (2 * MIN + 41),
    subsystems: {
      pwr: power(
        battery,
        [unit('pwr/fc', 'Fuel cells', 2, 0, { active: 0, state: 'standby', control: { id: 'pwr/fc/run', label: 'Start', on: false } })],
        [unit('pwr/d/avionics', 'Avionics', 3, 240), unit('pwr/d/gimbal', 'Engine gimbals', 3, 120), unit('pwr/d/lss', 'Life support', 2, 50)],
        1800,
      ),
      prp: {
        ...propellant([s2lox, s2rp1, s1lox, s1lh2, n2h4], 3120),
        facts: [
          { label: 'Δv this stage', value: '612', unit: 'm/s' },
          { label: 'Δv remaining', value: '3,120', unit: 'm/s' },
          { label: 'Thrust to weight', value: '2.41' },
        ],
      },
      thm: {
        id: 'thm',
        headline: () => 'Skin 612 K of 1,400 K',
        tile: () => '44%',
        stores: [],
        flows: [],
        facts: [
          { label: 'Hottest part', value: 'Fairing nose, 612 K of 1,400 K' },
          { label: 'Dynamic pressure', value: '11.2 kPa, past max Q' },
        ],
      },
      lss: {
        id: 'lss',
        headline: () => '3 crew  10d of food',
        tile: () => '10d',
        stores: [co2, o2, food],
        flows: [],
        facts: [],
      },
      com: comms('KSC direct', '8.0 Mbit/s', 0.97),
      crw: crewSubsystem(
        [
          ['Jebediah Kerman', 'Pilot', 'Capsule'],
          ['Samantha Kerman', 'Engineer', 'Capsule'],
          ['Neil Kerman', 'Scientist', 'Capsule'],
        ],
        3,
      ),
    },
  };
  const notices: Notice[] = [
    {
      id: `${id}/burnout`,
      vesselId: id,
      subsystem: 'prp',
      title: 'Stage 2 burnout, LOX depleted',
      detail: 'RP-1 residual 3%. Stage 1 ignites on staging.',
      kind: 'forecast',
      ut: UT0 + burn,
      ref: 'prp/s2/lox',
    },
    { id: `${id}/fairing`, vesselId: id, subsystem: 'prp', title: 'Fairing jettison at 55 km', kind: 'plan', ut: UT0 + 31 },
    { id: `${id}/ap`, vesselId: id, subsystem: 'prp', title: 'Apoapsis, circularisation burn', detail: '1,240 m/s, 2m 05s burn.', kind: 'plan', ut: UT0 + 4 * MIN + 32 },
  ];
  return { vessel, notices };
}

// --- the rest of the fleet -------------------------------------------

interface Minor {
  id: string;
  name: string;
  kind: VesselKind;
  situation: string;
  body: string;
  ap: number | null;
  pe: number | null;
  parts: number;
  crew?: number;
  battery?: [capacity: number, fill: number, rate: number];
  tanks?: [code: string, name: string, capacity: number, fill: number, rate: number, reserve?: number][];
  dv?: number;
  link?: [string, string, number];
  mission?: string;
  notices?: Omit<Notice, 'vesselId' | 'id'>[];
}

function stateOf(m: Minor): Situation {
  const s = m.situation.toLowerCase();
  if (s.startsWith('landed')) return 'landed';
  if (s.startsWith('splashed')) return 'splashed';
  if (s.includes('approach') || s.includes('bound for') || s.includes('escape')) return 'escape';
  if (s.includes('ascent') || s.includes('descent')) return 'flying';
  return 'orbit';
}

function linkOf(m: Minor): Link {
  if (m.crew) return 'crewed';
  if (!m.link || m.link[2] <= 0) return 'none';
  return m.link[0].includes(' via ') ? 'relay' : 'direct';
}

function minor(m: Minor): { vessel: VesselSummary; notices: Notice[] } {
  const subsystems: VesselSummary['subsystems'] = {};
  if (m.battery) {
    const [cap, fill, rate] = m.battery;
    const b = bank('pwr/battery', 'EC', 'Batteries', 'J', 1, cap, fill, rate);
    const gen = Math.max(0, rate) + cap / 20_000;
    subsystems.pwr = power(b, [unit('pwr/solar', 'Solar arrays', 2, gen)], [unit('pwr/d/bus', 'Avionics', 1, gen - rate)], gen * 1.2);
  }
  if (m.tanks) {
    subsystems.prp = propellant(
      m.tanks.map(([code, name, cap, fill, rate, reserve], i) => bank(`prp/${i}`, code, name, 'L', 1, cap, fill, rate, { reserve })),
      m.dv,
    );
  }
  if (m.link) subsystems.com = comms(...m.link);
  if (m.crew) {
    const names: [string, string, string][] = Array.from({ length: m.crew }, (_, i) => [
      ['Dilsby', 'Hanbro', 'Mitzy', 'Orlo', 'Seelan', 'Kirrim'][i % 6] + ' Kerman',
      ['Pilot', 'Engineer', 'Scientist'][i % 3],
      'Cabin',
    ]);
    subsystems.crw = crewSubsystem(names, m.crew);
    const food = bank('lss/food', 'Food', 'Food', 'kg', 1, 60 * m.crew, 0.7, -0.00003 * m.crew);
    const o2 = bank('lss/o2', 'O₂', 'Oxygen', 'L', 1, 600 * m.crew, 0.8, -0.00035 * m.crew);
    subsystems.lss = {
      id: 'lss',
      headline: (ut) => `${m.crew} crew  ${fmtEtaShort(timeToBound(food.amount, ut) ?? 0)} of food`,
      tile: (ut) => fmtEtaShort(timeToBound(food.amount, ut) ?? 0),
      stores: [o2, food],
      flows: [],
      facts: [],
    };
  }
  return {
    vessel: {
      id: m.id,
      name: m.name,
      kind: m.kind,
      situation: m.situation,
      state: stateOf(m),
      body: m.body,
      mission: m.mission,
      link: linkOf(m),
      recoverable: m.body === 'Kerbin' && (stateOf(m) === 'landed' || stateOf(m) === 'splashed'),
      orbit: { body: m.body, ap: m.ap, pe: m.pe, period: null, inclination: null },
      parts: m.parts,
      crew: m.crew ?? 0,
      launchedUt: UT0 - 40 * DAY_S,
      subsystems,
    },
    notices: (m.notices ?? []).map((n, i) => ({ ...n, id: `${m.id}/n${i}`, vesselId: m.id })),
  };
}

function minors(calm: boolean): Minor[] {
  const relay = (n: number): Minor => ({
    id: `kerbin-relay-${n}`,
    mission: 'Relay Network',
    name: `Kerbin Relay ${n}`,
    kind: 'Relay',
    situation: 'Keostationary orbit',
    body: 'Kerbin',
    ap: 2_863_330,
    pe: 2_863_330,
    parts: 11,
    battery: [200_000, 1, 0],
    tanks: [['N₂H₄', 'Hydrazine', 40, 0.6 + n * 0.1, 0]],
    dv: 210,
    link: ['KSC direct', '40 Mbit/s', 0.92],
  });
  return [
    {
      id: 'pelican',
      mission: 'Mun Surface',
      name: 'Pelican',
      kind: 'Lander',
      situation: 'Landed on the Mun',
      body: 'Mun',
      ap: null,
      pe: null,
      parts: 41,
      crew: 2,
      battery: [600_000, 0.88, 12],
      tanks: [
        // Reserve set so the line is crossed 5h 30m in, matching the notice.
        ['LH₂', 'Liquid hydrogen', 3_200, 0.63, calm ? 0 : -0.0055, 0.63 - (5.5 * HOUR * 0.0055) / 3_200],
        ['LOX', 'Liquid oxygen', 1_100, 0.66, 0],
      ],
      dv: 1_420,
      link: ['KSC via Mun Relay', '1.1 Mbit/s', 0.64],
      notices: calm
        ? []
        : [
            {
              subsystem: 'prp',
              title: 'LH₂ below return reserve',
              detail: 'Boil-off in sunlight. Ascent needs 1,180 m/s.',
              kind: 'forecast',
              ut: UT0 + 5 * HOUR + 30 * MIN,
              cautionLead: 1 * DAY_S,
              warningLead: 30 * MIN,
              ref: 'prp/0',
            },
            { subsystem: 'pwr', title: 'Lunar night begins', kind: 'forecast', event: 'light', ut: UT0 + 2 * DAY_S + 3 * HOUR },
          ],
    },
    {
      id: 'tumbleweed',
      mission: 'Duna Expedition',
      name: 'Tumbleweed',
      kind: 'Rover',
      situation: 'Landed on Duna',
      body: 'Duna',
      ap: null,
      pe: null,
      parts: 23,
      battery: [90_000, 0.52, calm ? 2 : -3.1],
      link: ['KSC via Duna Transfer Stage', '64 kbit/s', 0.22],
      notices: calm
        ? []
        : [
            {
              subsystem: 'com',
              title: 'Relay sets, no link for 6h',
              detail: 'Queue commands before it goes.',
              kind: 'forecast',
              ut: UT0 + 22 * MIN,
              cautionLead: 1 * HOUR,
              warningLead: 0,
            },
            { subsystem: 'pwr', title: 'Battery empty', detail: 'Dust storm. Arrays at 18%.', kind: 'forecast', ut: UT0 + (0.52 * 90_000) / 3.1, cautionLead: 2 * HOUR, warningLead: 10 * MIN, ref: 'pwr/battery' },
          ],
    },
    {
      id: 'duna-transfer',
      mission: 'Duna Expedition',
      name: 'Duna Transfer Stage',
      kind: 'Ship',
      situation: 'Duna orbit',
      body: 'Duna',
      ap: 412_000,
      pe: 398_000,
      parts: 57,
      battery: [900_000, 1, 0],
      tanks: [
        ['LH₂', 'Liquid hydrogen', 28_000, 0.31, -0.0009],
        ['LOX', 'Liquid oxygen', 9_000, 0.33, 0],
      ],
      dv: 1_960,
      link: ['KSC direct', '220 kbit/s', 0.41],
      notices: [{ subsystem: 'prp', title: 'Return window opens', detail: 'Ejection burn 1,610 m/s.', kind: 'plan', event: 'window', stopLead: 1 * HOUR, ut: UT0 + 61 * DAY_S }],
    },
    {
      id: 'minmus-base',
      mission: 'Minmus Base',
      name: 'Minmus Base Alpha',
      kind: 'Base',
      situation: 'Landed on Minmus',
      body: 'Minmus',
      ap: null,
      pe: null,
      parts: 184,
      crew: 4,
      battery: [8e6, 0.93, 140],
      tanks: [
        ['LOX', 'Liquid oxygen', 24_000, 0.47, 0.004],
        ['LH₂', 'Liquid hydrogen', 60_000, 0.41, 0.009],
      ],
      link: ['KSC direct', '4.0 Mbit/s', 0.83],
      notices: [{ subsystem: 'prp', title: 'LOX tanks full, electrolysis stops', kind: 'forecast', ut: UT0 + (0.53 * 24_000) / 0.004 }],
    },
    {
      id: 'eve-probe',
      mission: 'Eve Descent',
      name: 'Eve Atmospheric Probe',
      kind: 'Probe',
      situation: 'Eve approach',
      body: 'Eve',
      ap: null,
      pe: 82_000,
      parts: 19,
      battery: [60_000, 1, 0],
      tanks: [['N₂H₄', 'Hydrazine', 80, 0.42, 0]],
      dv: 96,
      link: ['KSC direct', '9 kbit/s', 0.27],
      notices: [
        { subsystem: 'prp', title: 'Entry interface at Eve', detail: 'Heat shield forward. Peak 9.2 g.', kind: 'plan', event: 'arrival', stopLead: 10 * MIN, ut: UT0 + 16 * HOUR + 5 * MIN },
        { subsystem: 'prp', title: 'Trim burn, 4.1 m/s', kind: 'plan', event: 'burn', stopLead: 2 * MIN, ut: UT0 + 3 * HOUR + 40 * MIN },
      ],
    },
    {
      id: 'mule-3',
      mission: 'Meridian',
      name: 'Mule 3',
      kind: 'Ship',
      situation: 'Low Kerbin orbit',
      body: 'Kerbin',
      ap: 249_000,
      pe: 231_000,
      parts: 36,
      battery: [400_000, 0.97, 0],
      tanks: [
        ['N₂H₄', 'Hydrazine', 900, 0.71, 0],
        ['LOX', 'Liquid oxygen', 16_000, 1, 0],
      ],
      dv: 480,
      link: ['KSC via Kerbin Relay 1', '2.0 Mbit/s', 0.88],
      notices: [{ subsystem: 'prp', title: 'Docks with KSS Meridian', kind: 'plan', event: 'arrival', stopLead: 5 * MIN, ut: UT0 + 1 * HOUR + 12 * MIN }],
    },
    {
      id: 'jool-explorer',
      mission: 'Jool Tour',
      name: 'Jool Explorer',
      kind: 'Probe',
      situation: 'Sun orbit, bound for Jool',
      body: 'Sun',
      ap: 68.7e9,
      pe: 13.6e9,
      parts: 47,
      battery: [300_000, 1, 0],
      tanks: [['Xe', 'Xenon', 5_600, 0.58, 0]],
      dv: 6_240,
      link: ['KSC direct', '2 kbit/s', 0.12],
      notices: [{ subsystem: 'prp', title: 'Enters Jool sphere of influence', kind: 'forecast', event: 'soi', ut: UT0 + 212 * DAY_S }],
    },
    relay(1),
    relay(2),
    relay(3),
    {
      id: 'mun-relay',
      mission: 'Relay Network',
      name: 'Mun Relay',
      kind: 'Relay',
      situation: 'Mun orbit',
      body: 'Mun',
      ap: 1_800_000,
      pe: 1_750_000,
      parts: 9,
      battery: [150_000, 1, 0],
      tanks: [['N₂H₄', 'Hydrazine', 40, 0.55, 0]],
      dv: 180,
      link: ['KSC direct', '12 Mbit/s', 0.8],
    },
    {
      id: 'ike-survey',
      mission: 'Duna Expedition',
      name: 'Ike Survey Sat',
      kind: 'Probe',
      situation: 'Ike orbit',
      body: 'Ike',
      ap: 52_000,
      pe: 49_000,
      parts: 12,
      battery: [45_000, 0.91, 0.6],
      tanks: [['N₂H₄', 'Hydrazine', 30, 0.38, 0]],
      dv: 74,
      link: ['KSC via Duna Transfer Stage', '48 kbit/s', 0.36],
    },
  ];
}

// --- the wider programme ----------------------------------------------
//
// The tracking station has to be judged on a programme, not on a flight:
// dozens of vessels around a dozen bodies, most of them fine. `more()` is
// the rest of that programme; `crowd()` pads it procedurally to about two
// hundred for the scaling case.

/** Outward from the sun; moons after their planet. */
export const BODIES: Body[] = [
  { id: 'Sun', name: 'Sun', parent: '' },
  { id: 'Moho', name: 'Moho', parent: 'Sun' },
  { id: 'Eve', name: 'Eve', parent: 'Sun' },
  { id: 'Gilly', name: 'Gilly', parent: 'Eve' },
  { id: 'Kerbin', name: 'Kerbin', parent: 'Sun', home: true },
  { id: 'Mun', name: 'Mun', parent: 'Kerbin' },
  { id: 'Minmus', name: 'Minmus', parent: 'Kerbin' },
  { id: 'Duna', name: 'Duna', parent: 'Sun' },
  { id: 'Ike', name: 'Ike', parent: 'Duna' },
  { id: 'Dres', name: 'Dres', parent: 'Sun' },
  { id: 'Jool', name: 'Jool', parent: 'Sun' },
  { id: 'Laythe', name: 'Laythe', parent: 'Jool' },
  { id: 'Vall', name: 'Vall', parent: 'Jool' },
  { id: 'Tylo', name: 'Tylo', parent: 'Jool' },
  { id: 'Bop', name: 'Bop', parent: 'Jool' },
  { id: 'Pol', name: 'Pol', parent: 'Jool' },
  { id: 'Eeloo', name: 'Eeloo', parent: 'Sun' },
];

const slug = (name: string): string => name.toLowerCase().replace(/[^a-z0-9]+/g, '-');

/** A small vessel in one line. Orbits are circular at `alt`. */
function craft(
  name: string,
  kind: VesselKind,
  body: string,
  situation: string,
  extra: Partial<Minor> & { alt?: number } = {},
): Minor {
  const landed = situation.toLowerCase().startsWith('landed');
  const alt = landed ? null : (extra.alt ?? 120_000);
  return {
    id: slug(name),
    name,
    kind,
    situation,
    body,
    ap: alt,
    pe: alt,
    parts: kind === 'Debris' ? 4 : kind === 'Relay' ? 11 : 30,
    battery: kind === 'Debris' ? undefined : [200_000, 1, 0],
    link: kind === 'Debris' ? undefined : ['KSC direct', '1.0 Mbit/s', 0.7],
    ...extra,
  };
}

function more(calm: boolean): Minor[] {
  const relay = (name: string, body: string, sit: string): Minor =>
    craft(name, 'Relay', body, sit, { alt: 1_500_000, mission: 'Relay Network', tanks: [['N₂H₄', 'Hydrazine', 40, 0.7, 0]], dv: 190 });
  const debris = (name: string, body: string, sit: string, notices?: Minor['notices']): Minor =>
    craft(name, 'Debris', body, sit, { notices });
  return [
    // Kerbin
    craft('Skiff', 'Ship', 'Kerbin', 'Low Kerbin orbit', {
      crew: 3,
      mission: 'Meridian',
      tanks: [['N₂H₄', 'Hydrazine', 600, 0.52, 0]],
      dv: 310,
      notices: [
        { subsystem: 'prp', title: 'Deorbit burn, 96 m/s', detail: 'Splashdown east of the space centre.', kind: 'plan', event: 'burn', ut: UT0 + 2 * HOUR + 40 * MIN, stopLead: 2 * MIN, alarm: true },
      ],
    }),
    craft('Polar Survey 4', 'Probe', 'Kerbin', 'Polar Kerbin orbit', {
      alt: 410_000,
      mission: 'Kerbin Survey',
      notices: [{ subsystem: 'sci', title: 'Data storage full, survey pauses', kind: 'forecast', event: 'depletion', ut: UT0 + 3 * DAY_S + 2 * HOUR }],
    }),
    craft('Weather Eye 1', 'Probe', 'Kerbin', 'Keostationary orbit', { alt: 2_863_330, mission: 'Kerbin Survey' }),
    craft('Weather Eye 2', 'Probe', 'Kerbin', 'Keostationary orbit', { alt: 2_863_330, mission: 'Kerbin Survey' }),
    craft('Keo Depot', 'Station', 'Kerbin', 'High Kerbin orbit', {
      alt: 1_200_000,
      parts: 96,
      mission: 'Meridian',
      tanks: [
        ['LH₂', 'Liquid hydrogen', 90_000, 0.72, -0.004],
        ['LOX', 'Liquid oxygen', 30_000, 0.74, 0],
      ],
    }),
    craft('Gull 2', 'Ship', 'Kerbin', 'Splashed down off the space centre', { crew: 2, mission: 'Meridian', parts: 12 }),
    debris('Aurora 6 upper stage', 'Kerbin', 'Low Kerbin orbit', [
      { subsystem: 'prp', title: 'Orbit decays, re-entry', kind: 'forecast', event: 'arrival', ut: UT0 + 9 * DAY_S },
    ]),
    debris('Aurora 5 upper stage', 'Kerbin', 'Low Kerbin orbit'),
    debris('Mule 2 fairing half', 'Kerbin', 'Low Kerbin orbit'),
    // Mun
    craft('Mun Orbital Lab', 'Station', 'Mun', 'Mun orbit', {
      crew: 3,
      parts: 142,
      alt: 60_000,
      mission: 'Mun Surface',
      battery: [4e6, 0.9, 60],
      notices: [{ subsystem: 'lss', title: 'Food for 30 days left', detail: 'Next resupply is not scheduled.', kind: 'forecast', event: 'depletion', ut: UT0 + 8 * DAY_S, cautionLead: 2 * DAY_S, warningLead: 0 }],
    }),
    craft('Crater Hopper', 'Rover', 'Mun', 'Landed on the Mun', {
      mission: 'Mun Surface',
      battery: [120_000, 0.8, 4],
      notices: [{ subsystem: 'pwr', title: 'Lunar night begins', kind: 'forecast', event: 'light', ut: UT0 + 2 * DAY_S + 4 * HOUR }],
    }),
    debris('Pelican descent stage', 'Mun', 'Landed on the Mun'),
    // Minmus
    craft('Minmus Tanker', 'Ship', 'Minmus', 'Minmus orbit', {
      alt: 40_000,
      mission: 'Minmus Base',
      tanks: [
        ['LH₂', 'Liquid hydrogen', 40_000, 0.96, -0.002],
        ['LOX', 'Liquid oxygen', 13_000, 0.97, 0],
      ],
      dv: 2_300,
      notices: [{ subsystem: 'prp', title: 'Transfer burn to Kerbin, 164 m/s', kind: 'plan', event: 'burn', ut: UT0 + 5 * DAY_S + 1 * HOUR, stopLead: 5 * MIN }],
    }),
    relay('Minmus Relay', 'Minmus', 'Minmus orbit'),
    // Duna
    relay('Duna Relay 1', 'Duna', 'Duna orbit'),
    relay('Duna Relay 2', 'Duna', 'Duna orbit'),
    craft('Duna Ascent Vehicle', 'Lander', 'Duna', 'Landed on Duna', {
      mission: 'Duna Expedition',
      parts: 52,
      tanks: [
        ['LOX', 'Liquid oxygen', 6_000, 0.91, calm ? 0 : -0.00002, 0.8],
        ['CH₄', 'Methane', 4_800, 0.93, 0],
      ],
      dv: 1_740,
      notices: calm
        ? []
        : [{ subsystem: 'prp', title: 'LOX below ascent reserve', detail: 'Boil-off. Cooler is off.', kind: 'forecast', event: 'depletion', ut: UT0 + 38 * DAY_S, cautionLead: 20 * DAY_S, warningLead: 2 * DAY_S, ref: 'prp/0' }],
    }),
    craft('Red Dust Base', 'Base', 'Duna', 'Landed on Duna', {
      crew: 4,
      parts: 211,
      mission: 'Duna Expedition',
      battery: [9e6, 0.84, 210],
      notices: [{ subsystem: 'lss', title: 'Resupply lander arrives', kind: 'plan', event: 'arrival', ut: UT0 + 96 * DAY_S, stopLead: 1 * HOUR }],
    }),
    // Eve and Gilly
    relay('Eve Relay', 'Eve', 'Eve orbit'),
    craft('Gilly Sampler', 'Lander', 'Gilly', 'Landed on Gilly', {
      mission: 'Eve Descent',
      tanks: [['N₂H₄', 'Hydrazine', 220, 0.66, 0]],
      dv: 640,
      notices: [{ subsystem: 'prp', title: 'Ascent window to Eve Relay', kind: 'plan', event: 'window', ut: UT0 + 8 * DAY_S + 3 * HOUR, stopLead: 10 * MIN }],
    }),
    // Jool system
    craft('Laythe Scout', 'Probe', 'Laythe', 'Laythe orbit', {
      alt: 90_000,
      mission: 'Jool Tour',
      link: ['KSC via Vall Relay', '6 kbit/s', 0.18],
      notices: [
        { subsystem: 'com', title: 'Passes behind Jool, no link for 46m', kind: 'forecast', event: 'comms', ut: UT0 + 3 * HOUR + 5 * MIN },
        { subsystem: 'prp', title: 'Aerobrake pass', detail: 'Periapsis 41 km.', kind: 'plan', event: 'arrival', ut: UT0 + 1 * DAY_S + 2 * HOUR, stopLead: 5 * MIN },
      ],
    }),
    relay('Vall Relay', 'Vall', 'Vall orbit'),
    craft('Tylo Orbiter', 'Probe', 'Tylo', 'Tylo orbit', {
      alt: 200_000,
      mission: 'Jool Tour',
      tanks: [['N₂H₄', 'Hydrazine', 400, 0.31, 0]],
      dv: 420,
      notices: [{ subsystem: 'prp', title: 'Plane change, 212 m/s', kind: 'plan', event: 'burn', ut: UT0 + 12 * DAY_S, stopLead: 2 * MIN }],
    }),
    craft('Pol Prospector', 'Lander', 'Pol', 'Landed on Pol', { mission: 'Jool Tour' }),
    // Around the sun
    craft('Moho Messenger', 'Probe', 'Sun', 'Sun orbit, bound for Moho', {
      alt: 5.2e9,
      mission: 'Moho Survey',
      tanks: [['Xe', 'Xenon', 4_000, 0.81, 0]],
      dv: 5_100,
      link: ['KSC direct', '4 kbit/s', 0.2],
      notices: [
        { subsystem: 'prp', title: 'Enters Moho sphere of influence', kind: 'forecast', event: 'soi', ut: UT0 + 31 * DAY_S - 4 * HOUR },
        { subsystem: 'prp', title: 'Capture burn at Moho, 2,410 m/s', detail: '38m burn. Miss it and the next pass is in 1y 12d.', kind: 'plan', event: 'burn', ut: UT0 + 31 * DAY_S, stopLead: 10 * MIN, alarm: true },
      ],
    }),
    craft('Eeloo Pathfinder', 'Probe', 'Sun', 'Sun orbit, bound for Eeloo', {
      alt: 70e9,
      mission: 'Eeloo Pathfinder',
      link: ['KSC direct', '0.4 kbit/s', 0.08],
      notices: [{ subsystem: 'prp', title: 'Enters Eeloo sphere of influence', kind: 'forecast', event: 'soi', ut: UT0 + 1 * YEAR_S + 80 * DAY_S }],
    }),
    craft('Kerbin–Duna Cycler', 'Ship', 'Sun', 'Sun orbit', {
      alt: 17e9,
      parts: 88,
      mission: 'Duna Expedition',
      notices: [{ subsystem: 'prp', title: 'Duna flyby, taxi departs', kind: 'plan', event: 'window', ut: UT0 + 143 * DAY_S, stopLead: 1 * DAY_S }],
    }),
    craft('Solar Sentinel', 'Probe', 'Sun', 'Low Sun orbit', { alt: 2.1e9, mission: 'Kerbin Survey' }),
    debris('Jool Explorer kick stage', 'Sun', 'Sun orbit'),
  ];
}

/** Procedural padding to about two hundred vessels: constellations,
 *  survey fleets and debris, with events scattered across the year. */
function crowd(): Minor[] {
  const out: Minor[] = [];
  let k = 0;
  // Deterministic scatter in 0..1.
  const r = (): number => {
    k++;
    const x = Math.sin(k * 12.9898) * 43758.5453;
    return x - Math.floor(x);
  };
  const constellations: [string, string, number][] = [
    ['Kerbin', 'Kerbin Net', 24],
    ['Mun', 'Mun Net', 9],
    ['Minmus', 'Minmus Net', 6],
    ['Duna', 'Duna Net', 12],
    ['Eve', 'Eve Net', 9],
    ['Jool', 'Jool Net', 12],
    ['Laythe', 'Laythe Net', 6],
    ['Dres', 'Dres Net', 4],
    ['Sun', 'Heliostat', 8],
  ];
  for (const [body, name, n] of constellations) {
    for (let i = 1; i <= n; i++) {
      const c = craft(`${name} ${i}`, 'Relay', body, `${body} orbit`, { alt: 1_000_000, mission: 'Relay Network' });
      const x = r();
      if (x < 0.12) {
        c.notices = [{ subsystem: 'prp', title: 'Station-keeping burn, 1.2 m/s', kind: 'plan', event: 'burn', ut: UT0 + (2 + r() * 300) * DAY_S, stopLead: 2 * MIN }];
      } else if (x < 0.2) {
        c.notices = [{ subsystem: 'pwr', title: 'Eclipse season begins', kind: 'forecast', event: 'light', ut: UT0 + (1 + r() * 120) * DAY_S }];
      }
      out.push(c);
    }
  }
  const surveys: [string, string, VesselKind, string, number][] = [
    ['Kerbin', 'Surveyor K', 'Probe', 'Kerbin orbit', 10],
    ['Mun', 'Mun Prospector', 'Rover', 'Landed on the Mun', 6],
    ['Minmus', 'Minmus Miner', 'Base', 'Landed on Minmus', 4],
    ['Duna', 'Duna Scout', 'Rover', 'Landed on Duna', 6],
    ['Ike', 'Ike Hopper', 'Lander', 'Landed on Ike', 3],
    ['Eve', 'Eve Balloon', 'Probe', 'Flying over Eve', 3],
    ['Vall', 'Vall Driller', 'Lander', 'Landed on Vall', 3],
    ['Bop', 'Bop Sampler', 'Lander', 'Landed on Bop', 2],
    ['Eeloo', 'Eeloo Orbiter', 'Probe', 'Eeloo orbit', 2],
    ['Moho', 'Moho Mapper', 'Probe', 'Moho orbit', 3],
    ['Sun', 'Tug', 'Ship', 'Sun orbit', 6],
  ];
  for (const [body, name, kind, sit, n] of surveys) {
    for (let i = 1; i <= n; i++) {
      const c = craft(`${name} ${i}`, kind, body, sit, { mission: `${body} Survey` });
      const x = r();
      if (x < 0.1) {
        c.battery = [80_000, 0.4 + r() * 0.4, -0.4];
        c.notices = [{ subsystem: 'pwr', title: 'Battery empty', kind: 'forecast', event: 'depletion', ut: UT0 + (1 + r() * 6) * HOUR, cautionLead: 2 * HOUR, warningLead: 10 * MIN, ref: 'pwr/battery' }];
      } else if (x < 0.3) {
        c.notices = [{ subsystem: 'sci', title: 'Survey complete', kind: 'forecast', event: 'other', ut: UT0 + (0.2 + r() * 200) * DAY_S }];
      } else if (x < 0.4) {
        c.notices = [{ subsystem: 'prp', title: 'Course correction, 8 m/s', kind: 'plan', event: 'burn', ut: UT0 + (0.1 + r() * 60) * DAY_S, stopLead: 2 * MIN }];
      }
      out.push(c);
    }
  }
  for (let i = 1; i <= 36; i++) {
    const body = ['Kerbin', 'Kerbin', 'Kerbin', 'Mun', 'Duna', 'Sun'][i % 6];
    out.push(craft(`Spent stage ${i}`, 'Debris', body, body === 'Sun' ? 'Sun orbit' : `${body} orbit`));
  }
  return out;
}

// --- assembly ---------------------------------------------------------

export function buildFixture(name: FixtureName): Fixture {
  const world: World = { ut0: UT0, vessels: {}, notices: [], activeId: '', bodies: BODIES };
  const commands: Record<string, CommandHandler> = {};
  if (name === 'empty') return { world, commands };

  const programme = name === 'programme' || name === 'quiet' || name === 'urgent' || name === 'many';
  const calm = name === 'calm' || name === 'quiet' || name === 'urgent';

  const s = station(calm);
  // "urgent" is the quiet programme with one thing going wrong.
  const p = probe(calm && name !== 'urgent');
  const l = launcher();
  for (const part of [s, p, ...(name === 'ascent' ? [l] : [])]) {
    world.vessels[part.vessel.id] = part.vessel;
    world.notices.push(...part.notices);
  }
  Object.assign(commands, s.commands, p.commands);
  const fleet = [...minors(calm), ...(programme ? more(calm) : []), ...(name === 'many' ? crowd() : [])];
  for (const m of fleet) {
    const built = minor(m);
    world.vessels[built.vessel.id] = built.vessel;
    world.notices.push(...built.notices);
  }

  // The tracking station flies nothing.
  world.activeId = programme ? '' : name === 'probe' ? p.vessel.id : name === 'ascent' ? l.vessel.id : s.vessel.id;
  return { world, commands };
}

export type { Flow };
