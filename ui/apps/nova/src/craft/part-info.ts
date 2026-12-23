// A part definition as the player reads it (EDIT-36, ENG-22, ENG-26): what
// the part is, its headline figures, and a group per thing it has. From the
// server's catalogue (`CATALOG.parts`, topic protocol 11) and nothing else,
// so it can describe a part on the craft (the part menu) as well as one
// pointed at in the parts list, once the client reports that hover.
//
// It is the old parts-list popup (`components/editor/PartInfoPopup.svelte`
// on `main`) on the data the server has. What the old popup showed and the
// catalogue does not carry is listed in `PART_INFO_WAITING` and said in
// one line under the figures, so its absence is not read as "none".
//
// Pure: no Svelte, no transport.

import { PowerDeviceKind, type PartInfo as PartInfoWire } from '@nova/topic-client/proto';
import { resourceMeta } from '../components/resource/resource-codes';
import { fmtQty } from '../util/format';

/** What the view needs of a part definition. No wire types. */
export interface PartDef {
  name: string;
  title: string;
  /** Kilograms, tanks empty. */
  dryMass: number;
  command: boolean;
  decoupler: boolean;
  /** Litres; 0 for no tank. */
  tankVolume: number;
  engine?: {
    /** booster, sustainer, vacuum, ionic: a label (ENG-26); '' if none. */
    class: string;
    /** Newtons, vacuum. */
    maxThrust: number;
    /** Seconds, vacuum. */
    isp: number;
    /** Degrees; 0 for none. */
    gimbalRange: number;
    /** Shares by volume, summing to 1. */
    propellants: { resource: string; fraction: number }[];
    solidMotor: boolean;
  };
  /** Watts: positive for generation, negative for consumption. */
  ratedPower: { kind: number; watts: number }[];
  /** Joules; 0 for none. */
  batteryCapacity: number;
  /** A procedural part: its kind and the range of each dimension the
   *  player sets (SetPartShape), in key order. */
  shape?: {
    kind: string;
    dims: { key: string; min: number; max: number; defaultValue: number }[];
  };
  /** Its seats, in seat order (CREW-8); empty for none.
   *  `console` is '' for a plain seat; `remoteBytesPerS` what a pilot at
   *  a Remote Console sends. */
  seats: { console: string; remoteBytesPerS: number }[];
  /** Communications antenna radio figures (COMM-2, COMM-18). */
  antenna?: {
    txPowerW: number;
    gain: number;
    maxRateBps: number;
    refDistanceM: number;
    deployable: boolean;
    retractable: boolean;
  };
  /** A landing leg (LEG-12, LEG-14): newtons, metres, seconds. */
  leg?: { ratedLoad: number; strength: number; travel: number; deploySeconds: number };
}

export function partDefFromWire(w: PartInfoWire): PartDef {
  return {
    name: w.name,
    title: w.title,
    dryMass: w.dryMass,
    command: w.command,
    decoupler: w.decoupler,
    tankVolume: w.tankVolume,
    engine: w.engine
      ? {
          class: w.engine.class,
          maxThrust: w.engine.maxThrust,
          isp: w.engine.isp,
          gimbalRange: w.engine.gimbalRange,
          propellants: w.engine.propellants.map((p) => ({ resource: p.resource, fraction: p.fraction })),
          solidMotor: w.engine.solidMotor,
        }
      : undefined,
    ratedPower: w.ratedPower.map((r) => ({ kind: r.kind, watts: r.watts })),
    batteryCapacity: w.batteryCapacity,
    shape: w.shape
      ? { kind: w.shape.kind, dims: w.shape.dims.map((d) => ({ key: d.key, min: d.min, max: d.max, defaultValue: d.defaultValue })) }
      : undefined,
    seats: w.seats.map((x) => ({ console: x.console, remoteBytesPerS: x.remoteCommandBytesPerS })),
    antenna: w.antenna
      ? {
          txPowerW: w.antenna.txPowerW,
          gain: w.antenna.gain,
          maxRateBps: w.antenna.maxRateBps,
          refDistanceM: w.antenna.refDistanceM,
          deployable: w.antenna.deployable,
          retractable: w.antenna.retractable,
        }
      : undefined,
    leg: w.leg ? { ratedLoad: w.leg.ratedLoad, strength: w.leg.strength, travel: w.leg.travel, deploySeconds: w.leg.deploySeconds } : undefined,
  };
}

export interface PartFigure {
  label: string;
  value: string;
}

export interface PartGroup {
  /** What the part has: "Engine", "Battery". */
  label: string;
  /** A word beside it: "booster", "solid motor". */
  hint?: string;
  figures: PartFigure[];
  /** An engine's propellants: code and share by volume. */
  propellants?: { code: string; share: string }[];
}

export interface PartSheet {
  title: string;
  /** What it is, in words: "Booster engine", "Probe core", "Fuel tank". */
  kind: string;
  /** Up to three figures that say the most about it. */
  headline: PartFigure[];
  dryMass: string;
  groups: PartGroup[];
  /** What the catalogue does not say of it yet (`partWaiting`). */
  waiting: string[];
}

const G0 = 9.80665;

const q = (v: number, unit: string): string => {
  const x = fmtQty(v, unit);
  return `${x.text} ${x.unit}`;
};

const POWER_LABEL: Partial<Record<number, string>> = {
  [PowerDeviceKind.LOAD]: 'Avionics',
  [PowerDeviceKind.SOLAR_PANEL]: 'Solar panel',
  [PowerDeviceKind.FUEL_CELL]: 'Fuel cell',
  [PowerDeviceKind.GENERATOR]: 'Generator',
  [PowerDeviceKind.RTG]: 'RTG',
  [PowerDeviceKind.CRYOCOOLER]: 'Cryocoolers',
  [PowerDeviceKind.LIGHT]: 'Light',
  [PowerDeviceKind.REACTION_WHEEL]: 'Reaction wheel',
  [PowerDeviceKind.ION_ENGINE]: 'Ion engine',
  [PowerDeviceKind.RADIATOR_PUMP]: 'Radiator pump',
  [PowerDeviceKind.LANDING_LEG]: 'Landing-leg motor',
  [PowerDeviceKind.ANTENNA]: 'Antenna',
};

/** What a figure of rated power means, beside its watts. */
const POWER_HINT: Partial<Record<number, string>> = {
  [PowerDeviceKind.SOLAR_PANEL]: 'in full sun',
  [PowerDeviceKind.RTG]: 'when new',
  [PowerDeviceKind.FUEL_CELL]: 'at full output',
  [PowerDeviceKind.LOAD]: 'all the time',
  [PowerDeviceKind.REACTION_WHEEL]: 'recharging',
  [PowerDeviceKind.ION_ENGINE]: 'at full thrust',
  [PowerDeviceKind.CRYOCOOLER]: 'at their highest stage',
  [PowerDeviceKind.RADIATOR_PUMP]: 'at full cooling',
  [PowerDeviceKind.LANDING_LEG]: 'while moving',
  [PowerDeviceKind.ANTENNA]: 'in relay mode or transmitting',
};

function capitalised(s: string): string {
  return s ? s[0].toUpperCase() + s.slice(1) : s;
}

/** The sheet the popup draws for one part definition. */
export function partSheet(def: PartDef): PartSheet {
  const groups: PartGroup[] = [];
  const headline: PartFigure[] = [];
  let kind = 'Structural part';
  const e = def.engine;
  const power = def.ratedPower;
  const producing = power.filter((p) => p.watts > 0);

  if (e) {
    const cls = e.class.trim();
    kind = e.solidMotor ? 'Solid rocket motor' : cls ? `${capitalised(cls)} engine` : 'Engine';
    const flow = e.isp > 0 ? e.maxThrust / (e.isp * G0) : 0;
    const figures: PartFigure[] = [
      { label: 'Thrust', value: q(e.maxThrust, 'N') },
      { label: 'Specific impulse', value: `${Math.round(e.isp)} s` },
    ];
    if (e.gimbalRange > 0) figures.push({ label: 'Gimbal', value: `±${e.gimbalRange.toFixed(1)}°` });
    // What it burns at full throttle (ENG-8): thrust over Isp times g₀.
    if (flow > 0) figures.push({ label: 'Mass flow', value: `${q(flow, 'kg')}/s` });
    groups.push({
      label: e.solidMotor ? 'Solid rocket motor' : 'Engine',
      hint: cls && !e.solidMotor ? cls : e.solidMotor ? 'burns to empty once lit' : undefined,
      figures,
      propellants: e.propellants.map((p) => ({ code: resourceMeta(p.resource).code, share: `${Math.round(p.fraction * 100)}%` })),
    });
    headline.push({ label: 'Thrust', value: q(e.maxThrust, 'N') }, { label: 'Isp', value: `${Math.round(e.isp)} s` });
    if (e.propellants.length > 0) headline.push({ label: 'Burns', value: e.propellants.map((p) => resourceMeta(p.resource).code).join(' + ') });
  }
  if (def.tankVolume > 0) {
    if (!e) {
      kind = 'Tank';
      headline.push({ label: 'Volume', value: q(def.tankVolume, 'L') });
    }
    groups.push({ label: 'Tank', figures: [{ label: 'Volume', value: q(def.tankVolume, 'L') }] });
  }
  if (def.batteryCapacity > 0) {
    // A battery's rate is its capacity over an hour (POW-4); the server's
    // catalogue does not carry it, so it is not shown.
    groups.push({ label: 'Battery', figures: [{ label: 'Capacity', value: `${q(def.batteryCapacity, 'J')} (${q(def.batteryCapacity / 3600, 'Wh')})` }] });
  }
  if (def.leg) {
    const l = def.leg;
    groups.push({
      label: 'Landing leg',
      hint: 'per leg',
      figures: [
        { label: 'Rated load', value: q(l.ratedLoad, 'N') },
        { label: 'Strength', value: q(l.strength, 'N') },
        { label: 'Travel', value: q(l.travel, 'm') },
        { label: 'Deploys in', value: `${Number(l.deploySeconds.toPrecision(2))} s` },
      ],
    });
  }
  for (const p of power) {
    groups.push({
      label: POWER_LABEL[p.kind] ?? 'Electrical device',
      hint: POWER_HINT[p.kind],
      figures: [{ label: p.watts > 0 ? 'Gives' : 'Draws', value: q(Math.abs(p.watts), 'W') }],
    });
  }
  if (def.antenna) {
    const a = def.antenna;
    groups.push({
      label: 'Antenna',
      hint: a.deployable ? (a.retractable ? 'deployable' : 'deployable, one-shot') : 'fixed',
      figures: [
        { label: 'Max rate', value: q(a.maxRateBps, 'bps') },
        { label: 'Ref distance', value: q(a.refDistanceM, 'm') },
        { label: 'Tx power', value: q(a.txPowerW, 'W') },
        { label: 'Gain', value: `${Number(a.gain.toPrecision(3))}` },
      ],
    });
  }
  if (def.command) {
    groups.push({ label: 'Command', figures: [], hint: 'the vessel can be flown from it' });
  }
  if (def.decoupler) {
    groups.push({ label: 'Decoupler', figures: [], hint: 'separates the vessel when its stage fires' });
  }

  if (!e) {
    if (def.antenna) {
    const a = def.antenna;
    groups.push({
      label: 'Antenna',
      hint: a.deployable ? (a.retractable ? 'deployable' : 'deployable, one-shot') : 'fixed',
      figures: [
        { label: 'Max rate', value: q(a.maxRateBps, 'bps') },
        { label: 'Ref distance', value: q(a.refDistanceM, 'm') },
        { label: 'Tx power', value: q(a.txPowerW, 'W') },
        { label: 'Gain', value: `${Number(a.gain.toPrecision(3))}` },
      ],
    });
  }
  if (def.command) {
      kind = 'Command part';
      const avionics = power.find((p) => p.kind === PowerDeviceKind.LOAD);
      if (avionics) headline.push({ label: 'Avionics', value: q(-avionics.watts, 'W') });
      if (def.batteryCapacity > 0) headline.push({ label: 'Battery', value: q(def.batteryCapacity, 'J') });
    } else if (producing.length > 0) {
      const main = producing[0];
      kind = POWER_LABEL[main.kind] ?? 'Generator';
      headline.push({ label: 'Gives', value: q(main.watts, 'W') });
      if (POWER_HINT[main.kind]) headline.push({ label: 'When', value: POWER_HINT[main.kind]! });
    } else if (def.batteryCapacity > 0 && def.tankVolume === 0) {
      kind = 'Battery';
      headline.push({ label: 'Capacity', value: q(def.batteryCapacity, 'J') });
    } else if (def.decoupler) {
      kind = 'Decoupler';
    } else if (def.antenna && def.tankVolume === 0) {
      kind = 'Antenna';
      headline.push(
        { label: 'Max rate', value: q(def.antenna.maxRateBps, 'bps') },
        { label: 'Ref dist', value: q(def.antenna.refDistanceM, 'm') },
        { label: 'Tx', value: q(def.antenna.txPowerW, 'W') },
      );
    } else if (def.leg) {
      kind = 'Landing leg';
      headline.push({ label: 'Rated', value: q(def.leg.ratedLoad, 'N') }, { label: 'Travel', value: q(def.leg.travel, 'm') });
    } else if (power.length > 0 && def.tankVolume === 0) {
      kind = POWER_LABEL[power[0].kind] ?? 'Electrical part';
      headline.push({ label: 'Draws', value: q(-power[0].watts, 'W') });
    }
  }
  return { title: def.title, kind, headline: headline.slice(0, 3), dryMass: q(def.dryMass, 'kg'), groups, waiting: partWaiting(def) };
}

/** What the old popup showed of this part that the server's catalogue does
 *  not carry, by rule (EDIT-36, ENG-22): said under the card so its absence
 *  is not read as "none"; a request to the server (specs/ui-design.md §7.6). */
export function partWaiting(def: PartDef): string[] {
  const out = ['manufacturer, description and cost'];
  const kinds = new Set(def.ratedPower.map((p) => p.kind));
  if (def.batteryCapacity > 0) out.push('the battery\'s rate');
  if (kinds.has(PowerDeviceKind.FUEL_CELL)) out.push('its reactant rates');
  if (kinds.has(PowerDeviceKind.SOLAR_PANEL)) out.push('whether it tracks the sun or unfolds');
  if (kinds.has(PowerDeviceKind.RTG)) out.push('its half-life and heat');
  if (kinds.has(PowerDeviceKind.REACTION_WHEEL)) out.push('the wheel\'s torque');
  if (kinds.has(PowerDeviceKind.RADIATOR_PUMP)) out.push('its cooling');
  if (def.decoupler) out.push('its impulse and crossfeed');
  if (def.tankVolume > 0) out.push('the tank\'s own loadout and flow rate');
  if (def.command) out.push('crew seats and command store');
  return out;
}
