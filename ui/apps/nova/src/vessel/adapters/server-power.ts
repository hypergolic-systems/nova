// NOVA-SERVER DATA PATH: the power section of a vessel in flight, from
// VESSEL_POWER (and VESSEL_TANKS for what each cryocooler cools). Pure.
//
// It is the old flight power view (`power/PowerView.svelte` on `main`) on
// the shared rows (specs/design/power.md POW-26, POW-27):
//
//   EC ×2   ▮▮▮▯  230 kJ  −42.0 W  1h 31m     the bus, opening to each
//                                             battery, each with its gauge
//   Supply                         ▬▬▬▬ 120 W
//   ● Solar panels ×3  1 folded  [Extend all]  every panel: what it gives,
//     ○ SP-W 3x2   extending                   what it could, unfolding
//       unfolded ▮▮▯ 42%            out 2s
//   ● PB-NUK RTG                      98.7 W   output against new
//   ○ Fuel Cell  standing by          standby  reactant store, and when it
//       reactants ▮▮▮ 1.47 L  starts below 20 % starts or stops
//   Demand  (first-served class first)
//   ● Probodobodyne OKTO  avionics, first 5 W
//   ● Test loads  then     [Switch on]
//
// Nothing here is optimistic: a control is dashed while its command is on
// its way, and every state shown is one a frame said.

import type { PartPower, PartTanks, PowerDevice } from '@nova/topic-client/proto';
import { ChargeGauge, DeployState, PowerDeviceKind, type BusCharge } from '@nova/topic-client/proto';
import { sampleRamp, type Fact, type Notice, type Ramp, type Severity, type Store, type Subsystem, type Unit } from '../../design/model';
import { fmtPercent, fmtQty } from '../../ui/format';
import { resourceMeta } from '../../components/resource/resource-codes';
import { batteryStore, coolerAction, coolerState, groupUnits, nextCoolerStage, powerSubsystem, qty } from '../build';

/** SetSolarDeployed: these panels, extended or retracted. */
export interface SolarCommand {
  parts: number[];
  extended: boolean;
}

/** SetTestLoad. */
export interface TestLoadCommand {
  part: number;
  on: boolean;
}

export interface CoolerCommand {
  part: number;
  /** The tank's index within the part's tank volume. */
  tank: number;
  stage: number;
}

export interface PowerInput {
  vesselId: string;
  power: ReadonlyMap<number, PartPower>;
  tanks?: ReadonlyMap<number, PartTanks>;
  bus?: BusCharge;
  /** Parts in the order to list them. */
  order: number[];
  title: (part: number) => string;
  /** The UT the sums are anchored at. */
  ut: number;
  pending?: (controlId: string) => boolean;
  /** Control ids already given to cooler commands (the propulsion
   *  section's), so the same button in two places is one command. */
  coolers: Map<string, CoolerCommand>;
}

export interface PowerBuilt {
  subsystem: Subsystem | undefined;
  parts: Record<string, string[]>;
  notices: Notice[];
  solar: Map<string, SolarCommand>;
  testLoads: Map<string, TestLoadCommand>;
}

/** Below this many watts a difference is the solver's rounding. */
const EPS = 0.005;

/** POW-18: the class a consumer is served in. Fixed per kind; the server
 *  does not send it (specs/ui-design.md §21: a contract gap). */
export function powerClass(kind: PowerDeviceKind): 'first' | 'after' {
  return kind === PowerDeviceKind.LOAD || kind === PowerDeviceKind.CRYOCOOLER ? 'first' : 'after';
}

const PRODUCERS = new Set([PowerDeviceKind.SOLAR_PANEL, PowerDeviceKind.FUEL_CELL, PowerDeviceKind.GENERATOR, PowerDeviceKind.RTG]);

const severityOfGauge = (g: ChargeGauge | undefined): Severity | undefined =>
  g === ChargeGauge.ALERT ? 'warning' : g === ChargeGauge.CAUTION ? 'caution' : undefined;

const rampOf = (r: { ut: number; value: number; rate: number; min?: number; max?: number }, max: number): Ramp => ({
  ut: r.ut, value: r.value, rate: r.rate, min: r.min ?? 0, max: r.max ?? max,
});

/** What a panel is doing, in a few words, and the level under it while it moves. */
function panelState(d: PowerDevice): { note?: string; sub?: Unit['sub']; generating: boolean } {
  const dep = d.deploy;
  const state = dep?.state ?? DeployState.FIXED;
  const position = dep?.position ? rampOf(dep.position, 1) : undefined;
  switch (state) {
    case DeployState.FOLDED:
      return { note: 'folded', generating: false };
    case DeployState.EXTENDING:
      return { note: 'extending', sub: position && { label: 'unfolded', level: position, unit: '%', heading: 'out' }, generating: false };
    case DeployState.RETRACTING:
      // POW-12: it goes on making power until it is folded.
      return { note: 'retracting', sub: position && { label: 'unfolded', level: position, unit: '%', heading: 'folded' }, generating: true };
    default:
      return { generating: true };
  }
}

export function buildServerPower(input: PowerInput): PowerBuilt {
  const { ut, title } = input;
  const pending = (id: string): boolean => input.pending?.(id) ?? false;
  const batteries: Store[] = [];
  const solar: Unit[] = [];
  const rtgs: Unit[] = [];
  const cells: Unit[] = [];
  const avionics: Unit[] = [];
  const coolers: Unit[] = [];
  const lights: Unit[] = [];
  const testLoads: Unit[] = [];
  const others: Unit[] = [];
  const parts: Record<string, string[]> = {};
  const solarCommands = new Map<string, SolarCommand>();
  const testCommands = new Map<string, TestLoadCommand>();
  let capacity = 0;
  let solarAvailable = 0;
  let maxRate = 0;
  let low = false;
  let shortW = 0;
  const folded: number[] = [];
  const retractable: number[] = [];

  for (const part of input.order) {
    const entry = input.power.get(part);
    if (!entry) continue;
    const b = entry.battery;
    if (b?.charge) {
      const id = `pwr/ec/${part}`;
      batteries.push({
        id, code: 'EC', name: title(part), unit: 'J', count: 1,
        amount: rampOf(b.charge, b.capacity),
        severity: severityOfGauge(b.gauge),
      });
      parts[id] = [String(part)];
      maxRate += b.maxRate;
      if (b.low) low = true;
    }
    entry.devices.forEach((d, i) => {
      const id = `pwr/dev/${part}:${i}`;
      parts[id] = [String(part)];
      const magnitude = Math.abs(d.power);
      const u: Unit = { id, name: title(part), count: 1, active: d.on ? 1 : 0, state: d.on ? 'on' : 'off', value: magnitude };
      if (PRODUCERS.has(d.kind)) {
        // What it could give now: a panel's layout share in sunlight, else
        // its rating. What it gives below that was not wanted (POW-2, POW-41).
        const could = d.kind === PowerDeviceKind.SOLAR_PANEL ? d.availablePower : d.ratedPower;
        if (d.kind === PowerDeviceKind.SOLAR_PANEL) {
          // The row says the state in a word; what more there is to say
          // goes on the line under it, where a long title cannot cut it.
          const p = panelState(d);
          const details: string[] = [];
          u.note = p.note;
          if (d.deploy?.state === DeployState.RETRACTING) details.push('still giving power');
          if (!p.generating || could <= EPS) {
            u.state = 'standby';
            u.active = 0;
            if (p.generating) u.note = 'in shadow';
          } else {
            u.state = 'on';
            u.active = 1;
            capacity += could;
            solarAvailable += could;
            if (magnitude < could - EPS) details.push(`turned down, ${qty(could, 'W')} available`);
          }
          const dep = d.deploy;
          if (dep && dep.state !== DeployState.FIXED) {
            const extend = `solar/${part}/extend`;
            const retract = `solar/${part}/retract`;
            solarCommands.set(extend, { parts: [part], extended: true });
            // Registered for every panel that unfolds, so the server is the
            // one that says no (POW-27); offered only where it would not.
            solarCommands.set(retract, { parts: [part], extended: false });
            if (dep.state === DeployState.FOLDED) {
              folded.push(part);
              u.control = { id: extend, label: 'Extend', pending: pending(extend) };
            } else if (dep.state === DeployState.EXTENDED) {
              if (dep.retractable) {
                retractable.push(part);
                u.control = { id: retract, label: 'Retract', pending: pending(retract) };
              } else {
                details.unshift('does not retract');
              }
            }
          }
          // Giving nothing, the value column says why in a word.
          if (u.state !== 'on' && u.note) {
            u.idle = u.note;
            u.note = undefined;
          }
          if (p.sub) u.sub = { ...p.sub, text: details.join('; ') || undefined };
          else if (details.length > 0) u.sub = { label: details.join('; ') };
          solar.push(u);
        } else if (d.kind === PowerDeviceKind.FUEL_CELL) {
          // POW-15: it runs by itself on the batteries' total.
          const m = d.manifold;
          const noBattery = !input.bus || input.bus.capacity <= 0;
          // Running: it started because the charge fell below the one
          // threshold and stops at the other; standing by, the reverse.
          u.note = noBattery
            ? 'no battery: always on'
            : d.on
              ? `running, stops above ${fmtPercent(d.stopAbove)}`
              : `starts below ${fmtPercent(d.startBelow)}`;
          if (d.on) capacity += d.ratedPower;
          else u.state = 'standby';
          // Short of its rating while running: either its store is dry, or
          // what it could give is not all taken (POW-41: panels and RTGs
          // are used first).
          const dry = !!m?.level && m.capacity > 0 && sampleRamp(rampOf(m.level, m.capacity), ut) <= 1e-9;
          const down = !d.on || magnitude >= d.ratedPower - EPS ? undefined : dry ? 'out of reactants' : 'turned down';
          u.sub = m?.level && m.capacity > 0
            ? { label: m.refilling ? 'reactants, refilling' : 'reactants', level: rampOf(m.level, m.capacity), unit: 'L', text: down }
            : down ? { label: down } : undefined;
          cells.push(u);
        } else {
          // An RTG: what it gives now against when new (POW-13).
          if (magnitude < could - EPS) u.note = `turned down, ${qty(could, 'W')} available`;
          if (d.rtg && d.rtg.newPower > 0) {
            u.sub = {
              label: 'output',
              level: { ut, value: d.ratedPower, rate: 0, min: 0, max: d.rtg.newPower },
              unit: '%',
              text: `of ${qty(d.rtg.newPower, 'W')} new, −${qty(d.rtg.yearLoss, 'W')} a year`,
            };
          }
          capacity += d.on ? could : 0;
          rtgs.push(u);
        }
        return;
      }

      // A consumer. Short of power it gets less than it asks (POW-18).
      const short = d.on && d.ratedPower - magnitude > EPS;
      if (short) shortW += d.ratedPower - magnitude;
      // Under the row, where a long title cannot cut it.
      const shortSub = short ? { label: `gets ${qty(magnitude, 'W')} of ${qty(d.ratedPower, 'W')}` } : undefined;
      if (d.kind === PowerDeviceKind.TEST_LOAD) {
        const id2 = `testload/${part}/${d.on ? 'off' : 'on'}`;
        testCommands.set(id2, { part, on: !d.on });
        u.state = d.on ? 'on' : 'off';
        u.value = d.on ? magnitude : 0;
        u.note = 'test load';
        u.sub = shortSub;
        if (!d.on) u.idle = `off, ${qty(d.ratedPower, 'W')}`;
        u.control = { id: id2, label: d.on ? 'Switch off' : 'Switch on', on: d.on, pending: pending(id2) };
        testLoads.push(u);
      } else if (d.kind === PowerDeviceKind.CRYOCOOLER) {
        const c = coolerOf(input, part);
        u.note = 'cryocooler';
        if (c) {
          u.sub = { label: shortSub ? `${shortSub.label}; ${c.state}` : c.state, text: c.detail };
          if (c.control) u.control = { ...c.control, pending: pending(c.control.id) };
        }
        coolers.push(u);
      } else if (d.kind === PowerDeviceKind.LOAD) {
        u.note = 'avionics';
        u.sub = shortSub;
        avionics.push(u);
      } else if (d.kind === PowerDeviceKind.LIGHT) {
        u.note = 'light';
        u.sub = shortSub;
        lights.push(u);
      } else {
        u.sub = shortSub;
        others.push(u);
      }
    });
  }

  let solarGroup: Unit['control'];
  if (folded.length > 0) {
    const id = 'solar/all/extend';
    solarCommands.set(id, { parts: folded, extended: true });
    solarGroup = { id, label: 'Extend all', pending: pending(id) };
  } else if (retractable.length > 0) {
    const id = 'solar/all/retract';
    solarCommands.set(id, { parts: retractable, extended: false });
    solarGroup = { id, label: 'Retract all', pending: pending(id) };
  }
  const solarRows = groupUnits('pwr/solar', 'Solar panels', solar, solarGroup);
  if (solar.length > 1) {
    // The group says what the panels could give now, beside what they give.
    const g = solarRows[0];
    // What is not running is the exception to name; otherwise, what the
    // panels could give now beside what they give.
    if (!g.note) g.note = `${qty(solarAvailable, 'W')} available`;
  }
  // POW-41: sources in the order they are used.
  const supply = [...solarRows, ...groupUnits('pwr/rtg', 'RTGs', rtgs), ...groupUnits('pwr/cell', 'Fuel cells', cells)];
  // POW-18: consumers in the order they are served.
  const classed = (rows: Unit[], cls: 'first' | 'after'): Unit[] =>
    rows.map((r) => (r.children ? { ...r, note: r.note ? `${r.note}; served ${cls}` : `served ${cls}` } : r));
  const demand = [
    ...classed(groupUnits('pwr/avionics', 'Avionics', avionics), 'first'),
    ...classed(groupUnits('pwr/cooler', 'Cryocoolers', coolers), 'first'),
    ...classed(groupUnits('pwr/light', 'Lights', lights), 'after'),
    ...classed(groupUnits('pwr/test', 'Test loads', testLoads), 'after'),
    ...groupUnits('pwr/other', 'Other loads', others),
  ];
  const battery = batteryStore(batteries, ut);
  if (battery) battery.severity = severityOfGauge(input.bus?.gauge);
  const sub = powerSubsystem(battery, supply, demand, capacity, 'live');
  const notices: Notice[] = [];
  if (!sub) return { subsystem: undefined, parts, notices, solar: solarCommands, testLoads: testCommands };
  sub.flows[1].ordered = true;
  sub.flows[0].ordered = true;
  const facts: Fact[] = [];
  if (shortW > EPS) {
    const q = fmtQty(shortW, 'W');
    facts.push({ label: 'Not served: loads served after are shed first', value: q.text, unit: q.unit });
  }
  if (maxRate > 0) {
    // POW-4: what the batteries can give or take at most.
    const q = fmtQty(maxRate, 'W');
    facts.push({ label: batteries.length > 1 ? 'Batteries charge or give at most' : 'Battery charges or gives at most', value: q.text, unit: q.unit });
  }
  sub.facts = facts;

  // POW-8: the batteries' total, on the charge row and in the notices.
  const gauge = input.bus?.gauge ?? ChargeGauge.NOMINAL;
  if (gauge !== ChargeGauge.NOMINAL) {
    notices.push({
      id: `${input.vesselId}/pwr/gauge`, vesselId: input.vesselId, subsystem: 'pwr',
      title: gauge === ChargeGauge.ALERT ? 'Charge below 10 %' : 'Charge below 30 %',
      kind: 'condition', severity: gauge === ChargeGauge.ALERT ? 'warning' : 'caution', ut: null, ref: sub.stores[0]?.id,
    });
  }
  // POW-7: the server raises this one itself, with its own thresholds.
  if (low) {
    notices.push({
      id: `${input.vesselId}/pwr/low`, vesselId: input.vesselId, subsystem: 'pwr',
      title: 'Battery charge low', kind: 'condition', severity: 'caution', ut: null, ref: sub.stores[0]?.id,
    });
  }
  return { subsystem: sub, parts, notices, solar: solarCommands, testLoads: testCommands };
}

/** A part's cryocooler as the power view shows it: the cooled tank's
 *  tier and stage, its loss and heat, and the button that moves its stage
 *  (the same command as the propulsion section's, TANK-53). */
function coolerOf(input: PowerInput, part: number): { state: string; detail: string; control?: { id: string; label: string } } | undefined {
  const entry = input.tanks?.get(part);
  const s = entry?.tanks.find((x) => x.coolingMaxStage > 0) ?? entry?.tanks.find((x) => x.tier > 0);
  if (!s) return undefined;
  const c = { tier: s.tier, stage: s.coolingStage, maxStage: s.coolingMaxStage, power: s.coolerPower, ratedPower: s.coolerRatedPower };
  const code = resourceMeta(s.resource).code;
  const perDay = s.capacity > 0 ? ((s.boiloffRate * 86_400) / s.capacity) * 100 : 0;
  const detail = `${code} boil-off ${perDay.toFixed(3)} %/d, heat ${qty(s.coolerHeat, 'W')}`;
  let control: { id: string; label: string } | undefined;
  if (s.coolingMaxStage > 0) {
    const stage = nextCoolerStage(c);
    const id = `cooler/${part}:${s.index}/stage/${stage}`;
    input.coolers.set(id, { part, tank: s.index, stage });
    control = { id, label: coolerAction(c) };
  }
  return { state: `${code} ${coolerState(c)}`, detail, control };
}
