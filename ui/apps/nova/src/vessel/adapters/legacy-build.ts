// LEGACY DATA PATH, as a pure function. The KSP mod publishes one topic
// per part (`NovaPart/<id>`, `NovaScience/<id>`, `NovaStorage/<id>`) and
// a few per vessel through Dragonglass. This turns a snapshot of them
// into the vessel the view draws: the same `VesselSummary` nova-server
// will serve, built in the page until it does. Each subsystem here is
// deleted when the server serves it.
//
// The same function describes a craft in the editor (`mode: 'design'`):
// the mod resolves the same per-part topics against the ship being
// built. Nothing flows there, so figures are the rated ones, rates are
// zero and nothing can be switched.
//
// Controls are returned as data: a control id maps to the mod ops it
// sends. The hook (legacy.svelte.ts) sends them; tests read them.

import {
  effectiveRate,
  sampleRamp,
  type Control,
  type Fact,
  type Flow,
  type Situation,
  type Store,
  type Subsystem,
  type SubsystemId,
  type Unit,
  type VesselSummary,
} from '../../design/model';
import {
  IonTripReason,
  ReactorState,
  VesselSituation,
  type AtmExperimentState,
  type LtsExperimentState,
  type NovaComms,
  type NovaCrewRoster,
  type NovaOrbit,
  type NovaPart,
  type NovaPartStruct,
  type NovaScience,
  type NovaStorage,
  type NovaVesselState,
  type ScienceFile,
} from '../../telemetry/nova-topics';
import { fmtEta, fmtPercent } from '../../ui/format';
import { experimentLabel } from '../../util/science-labels';
import { resourceMeta } from '../../components/resource/resource-codes';
import {
  batteryStore,
  coolerAction,
  fraction,
  groupUnits,
  lowestStore,
  nextCoolerStage,
  powerSubsystem,
  qty,
  rampAt,
  tankStores,
  totalOf,
  type TankRow,
} from '../build';
import type { ExtraSection, Instrument, SectionExtras, StoreAction, ViewMode } from '../view-model';

export interface PartEntry<T> {
  struct: NovaPartStruct;
  state: T | undefined;
}

/** One op on one of the mod's per-part topics. */
export interface WireOp {
  topic: 'part' | 'science';
  partId: string;
  op: string;
  args: unknown[];
}

export interface LegacyInput {
  vesselId: string;
  /** Editor: the craft's name. Flight takes it from `state`. */
  name?: string;
  state?: NovaVesselState;
  orbit?: NovaOrbit;
  parts: PartEntry<NovaPart>[];
  science?: PartEntry<NovaScience>[];
  storage?: PartEntry<NovaStorage>[];
  crew?: NovaCrewRoster;
  comms?: NovaComms;
}

export interface LegacyOptions {
  mode: ViewMode;
  /** The UT ramps are anchored at. The mod's values are "now". */
  ut: number;
  /** A control already sent and not yet reflected in the topics. */
  pending?: (controlId: string) => boolean;
  /** Editor: the part last right-clicked, for the tank loadout editor. */
  focusPartId?: string | null;
}

export interface LegacyBuilt {
  vessel: VesselSummary;
  extras: Partial<Record<SubsystemId, SectionExtras>>;
  extraSections: ExtraSection[];
  /** Control id to the ops it sends. `value` is for a throttle. */
  ops: Map<string, (value?: number) => WireOp[]>;
  /** Control id of a "View files" button to what it opens. */
  files: Map<string, { storageName: string; files: ScienceFile[] }>;
}

const SPOOL_END = 0.25;
const REACTOR_IDLE_K = 1500;
const REACTOR_OPERATING_K = 2700;
const REACTOR_LIMIT_K = 3100;
const LH2_KG_PER_L = 0.07;
const ATM_SURFACE_FLOOR_M = 1_000;
const KELVIN = 273.15;

const cap = (s: string): string => (s ? s.charAt(0).toUpperCase() + s.slice(1) : '');
const pct = (f: number): string => fmtPercent(f);
const km = (m: number): string => `${(m / 1000).toFixed(1)} km`;

function tripNote(reason: IonTripReason): string {
  if (reason === IonTripReason.XeStarvation) return 'tripped: xenon ran short';
  if (reason === IonTripReason.Overtemp) return 'tripped: too hot';
  return 'tripped';
}

function situationOf(s: NovaVesselState | undefined): { text: string; state?: Situation } {
  if (!s) return { text: '' };
  const b = s.bodyName;
  switch (s.situation) {
    case VesselSituation.Landed: return { text: `Landed on ${b}`, state: 'landed' };
    case VesselSituation.Splashed: return { text: `Splashed down on ${b}`, state: 'splashed' };
    case VesselSituation.Prelaunch: return { text: `On the pad, ${b}`, state: 'prelaunch' };
    case VesselSituation.Flying: return { text: `Flying over ${b}`, state: 'flying' };
    case VesselSituation.SubOrbital: return { text: `Suborbital over ${b}`, state: 'suborbital' };
    case VesselSituation.Orbiting: return { text: `${b} orbit`, state: 'orbit' };
    case VesselSituation.Escaping: return { text: `Escaping ${b}`, state: 'escape' };
    case VesselSituation.Docked: return { text: `Docked, ${b} orbit`, state: 'orbit' };
    default: return { text: b };
  }
}

export function buildLegacy(input: LegacyInput, opts: LegacyOptions): LegacyBuilt {
  const { mode, ut } = opts;
  const live = mode === 'live';
  const ops: LegacyBuilt['ops'] = new Map();
  const files: LegacyBuilt['files'] = new Map();
  const extras: LegacyBuilt['extras'] = {};
  const subsystems: VesselSummary['subsystems'] = {};
  const parts = input.parts.filter((p): p is PartEntry<NovaPart> & { state: NovaPart } => !!p.state);

  /** A control and what it sends. Design mode has no controls: the craft
   *  is configured by the editor's own instruments. */
  function control(id: string, label: string, send: (value?: number) => WireOp[], on?: boolean): Control | undefined {
    if (!live) return undefined;
    ops.set(id, send);
    return { id, label, on, pending: opts.pending?.(id) ?? false };
  }
  const partOp = (partId: string, op: string, ...args: unknown[]): WireOp => ({ topic: 'part', partId, op, args });
  const extra = (id: SubsystemId): SectionExtras => (extras[id] ??= {});
  function tag(section: SubsystemId, rowId: string, partIds: string[]): void {
    (extra(section).parts ??= {})[rowId] = partIds;
  }
  /** Tag a list of units (and a group made of them) with their parts. */
  function grouped(section: SubsystemId, id: string, name: string, units: Unit[], partOf: Map<string, string>, bulk?: Control): Unit[] {
    for (const u of units) tag(section, u.id, [partOf.get(u.id)!]);
    const out = groupUnits(id, name, units, bulk);
    if (out.length === 1 && out[0].children) tag(section, id, units.map((u) => partOf.get(u.id)!));
    return out;
  }

  // Cryocoolers appear three times, as the three things they are: a
  // line under their tank, an electrical load, and a source of heat.
  // One control id, so the three buttons are one command.
  interface Cooler {
    key: string;
    partId: string;
    name: string;
    stage: number;
    maxStage: number;
    tier: number;
    ecW: number;
    heatW: number;
    boiloffPerDay: number;
    control?: Control;
  }
  const coolers: Cooler[] = [];
  const tankRows: TankRow[] = [];
  for (const p of parts) {
    const byResource = new Map<string, TankRow>();
    p.state.tank.forEach((tank, t) => {
      const stages = tank.slices.map((s) => s.stage);
      tank.slices.forEach((s, i) => {
        let cooler: Cooler | undefined;
        if (s.maxStage > 0) {
          const next = nextCoolerStage(s);
          const vector = stages.map((v, j) => (j === i ? next : v));
          cooler = {
            key: `${p.struct.id}:${t}:${i}`,
            partId: p.struct.id,
            name: `${p.struct.title}, ${resourceMeta(s.resource).code}`,
            stage: s.stage,
            maxStage: s.maxStage,
            tier: s.tier,
            ecW: s.coolerEcW,
            heatW: s.coolerHeatW,
            boiloffPerDay: s.boiloffFractionPerDay,
            control: control(`cooler/${p.struct.id}:${t}:${i}/stage/${next}`, coolerAction(s), () => [
              partOp(p.struct.id, 'setTankCooler', vector),
            ]),
          };
          coolers.push(cooler);
        }
        let row = byResource.get(s.resource);
        if (!row) {
          // The solver's rate is per resource on the part: slices of one
          // resource share it.
          const rate = live ? (p.state.resources.find((r) => r.resourceId === s.resource)?.rate ?? 0) : 0;
          row = {
            partId: p.struct.id,
            title: p.struct.title,
            resource: s.resource,
            amount: rampAt(ut, 0, rate, 0),
            boiloff: 0,
            // With several slices of one resource, the first one's
            // cooler is the one shown and switched.
            cooler:
              s.tier > 0
                ? { tier: s.tier, stage: s.stage, maxStage: s.maxStage, controlId: cooler?.control?.id, pending: cooler?.control?.pending }
                : undefined,
          };
          byResource.set(s.resource, row);
          tankRows.push(row);
        }
        row.amount.value += s.contents;
        row.amount.max += s.capacity;
        // The mod reports boil-off as a fraction of capacity per 24 h.
        if (live && s.boiloffFractionPerDay > 0) row.boiloff += (s.capacity * s.boiloffFractionPerDay) / 86_400;
      });
    });
  }

  // --- power ------------------------------------------------------------
  {
    const partOf = new Map<string, string>();
    const at = (u: Unit, partId: string): Unit => (partOf.set(u.id, partId), u);

    const batteries: Store[] = [];
    const solar: Unit[] = [];
    const cells: Unit[] = [];
    const rtgs: Unit[] = [];
    const avionics: Unit[] = [];
    const wheels: Unit[] = [];
    const lights: Unit[] = [];
    const ions: Unit[] = [];
    const pumps: Unit[] = [];
    let capacity = 0;
    let legs = 0;
    let legsMoving = 0;
    let legsW = 0;
    const legParts: string[] = [];
    let anyRetracted = false;
    let anyRetractable = false;
    const solarParts: { id: string; deployed: boolean; retractable: boolean }[] = [];

    for (const p of parts) {
      const pid = p.struct.id;
      const title = p.struct.title;
      const st = p.state;

      if (st.battery.length > 0) {
        let stored = 0;
        let max = 0;
        let rate = 0;
        for (const b of st.battery) {
          stored += b.soc * b.capacity;
          max += b.capacity;
          rate += b.rate;
        }
        // A craft launches with its batteries full.
        batteries.push({ id: `pwr/ec/${pid}`, code: 'EC', name: title, unit: 'J', count: 1, amount: rampAt(ut, live ? stored : max, live ? rate : 0, max) });
        tag('pwr', `pwr/ec/${pid}`, [pid]);
      }

      if (st.solar.length > 0) {
        const s0 = st.solar[0];
        let now = 0;
        let best = 0;
        let rated = 0;
        for (const s of st.solar) {
          now += s.rate;
          best += s.maxRate;
          rated += s.ratedRate;
        }
        capacity += live ? best : rated;
        const u: Unit = { id: `pwr/solar/${pid}`, name: title, count: 1, active: 1, state: 'on', value: live ? now : rated };
        if (live) {
          solarParts.push({ id: pid, deployed: s0.deployed, retractable: s0.retractable });
          if (!s0.deployed) {
            Object.assign(u, { state: 'off', active: 0, note: 'retracted' });
            anyRetracted = true;
            u.control = control(`pwr/solar/${pid}/extend`, 'Extend', () => [partOp(pid, 'setSolarDeployed', true)], false);
          } else {
            if (!s0.sunlit) Object.assign(u, { state: 'standby', active: 0, note: 'no sun' });
            else if (now < best - 0.005) u.note = `of ${qty(best, 'W')}`;
            if (s0.retractable) {
              anyRetractable = true;
              u.control = control(`pwr/solar/${pid}/retract`, 'Retract', () => [partOp(pid, 'setSolarDeployed', false)], true);
            }
          }
        }
        solar.push(at(u, pid));
      }

      st.fuelCell.forEach((fc, i) => {
        capacity += fc.maxOutput;
        const u: Unit = { id: `pwr/cell/${pid}:${i}`, name: title, count: 1, active: 1, state: 'on', value: live ? fc.currentOutput : fc.maxOutput };
        if (live) {
          if (!fc.isActive) Object.assign(u, { state: 'standby', active: 0 });
          u.note = `reactants ${pct(fc.manifoldFraction)}${fc.refillActive ? ', refilling' : ''}`;
        }
        cells.push(at(u, pid));
      });

      st.rtg.forEach((r, i) => {
        capacity += live ? r.currentPower : r.referencePower;
        const u: Unit = { id: `pwr/rtg/${pid}:${i}`, name: title, count: 1, active: 1, state: 'on', value: live ? r.currentRate : r.referencePower };
        if (live && r.referencePower > 0) {
          u.note = `${pct(r.currentPower / r.referencePower)} of new, −${qty(r.declineWattsPerKerbinYear, 'W')} a year`;
        }
        rtgs.push(at(u, pid));
      });

      [...st.command, ...st.probe].forEach((c, i) => {
        const id = `pwr/avionics/${pid}:${i}`;
        const u: Unit = { id, name: title, count: 1, active: 1, state: 'on', value: live ? c.idleRate + c.testLoadRate : c.idleRated };
        if (live && c.testLoadMaxRate > 0) {
          if (c.testLoadActive) u.note = `test load ${qty(c.testLoadRate, 'W')}`;
          u.control = c.testLoadActive
            ? control(`${id}/testload/off`, 'Stop test load', () => [partOp(pid, 'setCommandTestLoad', false)], true)
            : control(`${id}/testload/on`, 'Start test load', () => [partOp(pid, 'setCommandTestLoad', true)], false);
        }
        avionics.push(at(u, pid));
      });

      st.wheel.forEach((w, i) => {
        const u: Unit = { id: `pwr/wheel/${pid}:${i}`, name: title, count: 1, active: 1, state: 'on', value: live ? w.busRate : w.busRated };
        // The motor runs from a buffer; the bus sees only its refill.
        if (live) u.note = `${w.motorRate > 0.005 ? 'turning, ' : ''}buffer ${pct(w.bufferFraction)}${w.refillActive ? ', refilling' : ''}`;
        wheels.push(at(u, pid));
      });

      st.light.forEach((l, i) => {
        lights.push(at({ id: `pwr/light/${pid}:${i}`, name: title, count: 1, active: 1, state: 'on', value: live ? l.rate : l.ratedRate }, pid));
      });

      st.ion.forEach((ion, i) => {
        const u: Unit = { id: `pwr/ion/${pid}:${i}`, name: title, count: 1, active: 1, state: 'on', value: live ? ion.currentEcW : ion.ratedPowerW };
        if (live && ion.tripped) Object.assign(u, { state: 'fault', active: 0, note: tripNote(ion.tripReason) });
        ions.push(at(u, pid));
      });

      st.radiator.forEach((r, i) => {
        if (r.maxEcW <= 0) return;
        pumps.push(at({ id: `pwr/pump/${pid}:${i}`, name: title, count: 1, active: 1, state: 'on', value: live ? r.currentEcW : r.maxEcW }, pid));
      });

      if (st.landingLeg.length > 0) legParts.push(pid);
      for (const leg of st.landingLeg) {
        legs += 1;
        if (leg.isMoving) legsMoving += 1;
        legsW += live ? leg.currentEcW : leg.motorPowerW;
      }
    }

    const coolerLoads = coolers.map((c) =>
      at(
        {
          id: `pwr/cooler/${c.key}`,
          name: c.name,
          count: 1,
          active: c.stage > 0 ? 1 : 0,
          state: c.stage > 0 || !live ? 'on' : 'off',
          value: c.ecW,
          note: c.stage > 0 && c.maxStage > 1 ? `stage ${c.stage}` : undefined,
          control: c.control,
        } satisfies Unit,
        c.partId,
      ),
    );

    const bulk = anyRetracted
      ? control('pwr/solar/extend-all', 'Extend all', () => solarParts.filter((s) => !s.deployed).map((s) => partOp(s.id, 'setSolarDeployed', true)))
      : anyRetractable
        ? control('pwr/solar/retract-all', 'Retract all', () =>
            solarParts.filter((s) => s.deployed && s.retractable).map((s) => partOp(s.id, 'setSolarDeployed', false)), true)
        : undefined;

    const supply = [
      ...grouped('pwr', 'pwr/solar', 'Solar arrays', solar, partOf, bulk),
      ...grouped('pwr', 'pwr/rtg', 'RTGs', rtgs, partOf),
      ...grouped('pwr', 'pwr/cell', 'Fuel cells', cells, partOf),
    ];
    const demand = [
      ...grouped('pwr', 'pwr/avionics', 'Avionics', avionics, partOf),
      ...grouped('pwr', 'pwr/ion', 'Ion engines', ions, partOf),
      ...grouped('pwr', 'pwr/wheel', 'Reaction wheels', wheels, partOf),
      ...grouped('pwr', 'pwr/cooler', 'Cryocoolers', coolerLoads, partOf),
      ...grouped('pwr', 'pwr/pump', 'Radiator pumps', pumps, partOf),
      ...grouped('pwr', 'pwr/light', 'Lights', lights, partOf),
    ];
    if (legs > 0) {
      // Legs draw only while moving, and all of one kind: one row.
      demand.push({
        id: 'pwr/legs',
        name: legs > 1 ? 'Landing legs' : 'Landing leg',
        count: legs,
        active: live ? legsMoving : legs,
        state: !live || legsMoving > 0 ? 'on' : 'standby',
        value: legsW,
        note: live && legsMoving > 0 ? `${legsMoving} moving` : undefined,
      });
      tag('pwr', 'pwr/legs', legParts);
    }
    if (batteries.length > 1) tag('pwr', 'pwr/ec', batteries.map((b) => b.id.slice('pwr/ec/'.length)));
    const sub = powerSubsystem(batteryStore(batteries, ut), supply, demand, capacity, mode);
    if (sub) subsystems.pwr = sub;
  }

  // --- propulsion: what is in the tanks, and what burns it ----------------
  {
    const tanks = tankStores(tankRows, ut);
    const partOf = new Map<string, string>();
    const at = (u: Unit, partId: string): Unit => (partOf.set(u.id, partId), u);
    const chemical: Unit[] = [];
    const nuclear: Unit[] = [];
    const ion: Unit[] = [];
    const instruments: Instrument[] = [];

    for (const p of parts) {
      const pid = p.struct.id;
      const title = p.struct.title;
      const e = p.state.engine[0];
      if (e) {
        const u: Unit = { id: `prp/engine/${pid}`, name: title, count: 1, active: 1, state: 'on', value: (live ? e.currentThrustKn : e.maxThrustKn) * 1000 };
        if (live) {
          if (e.status === 1 || e.flameout) Object.assign(u, { state: 'fault', active: 0, note: 'flameout: no propellant reaches it' });
          else if (e.status === 4) Object.assign(u, { state: 'standby', active: 0, note: 'lit, throttle at zero' });
          else if (e.status !== 0) Object.assign(u, { state: 'off', active: 0 });
          else if (e.currentThrustKn < e.maxThrustKn - 0.01) u.note = `of ${qty(e.maxThrustKn * 1000, 'N')}`;
          u.control = e.active
            ? control(`prp/engine/${pid}/stop`, 'Shut down', () => [partOp(pid, 'setEngineActive', false)], true)
            : control(`prp/engine/${pid}/start`, 'Start', () => [partOp(pid, 'setEngineActive', true)], false);
        } else {
          u.note = `${e.ispS.toFixed(0)} s`;
        }
        chemical.push(at(u, pid));
      }
      const r = p.state.nuclear[0];
      if (r) {
        const running = !r.shutdownRequested && (r.state === ReactorState.Warming || r.state === ReactorState.Throttled || r.state === ReactorState.Idle);
        const burning = r.state === ReactorState.Throttled && r.throttleActual >= SPOOL_END;
        const phase =
          r.state === ReactorState.Cold ? 'cold'
          : r.state === ReactorState.Warming ? 'warming'
          : r.state === ReactorState.Cooling ? 'cooling'
          : r.state === ReactorState.Throttled && r.throttleActual >= 1e-3 ? (burning ? '' : 'spooling')
          : 'idle';
        const u: Unit = {
          id: `prp/reactor/${pid}`,
          name: title,
          count: 1,
          active: burning ? 1 : 0,
          state: !live || burning ? 'on' : running ? 'standby' : 'off',
          value: (live ? r.currentThrustKn : r.maxThrustKn) * 1000,
          note: live ? [phase, r.shutdownRequested ? 'shutting down' : ''].filter(Boolean).join(', ') || undefined : undefined,
          control: running
            ? control(`prp/reactor/${pid}/stop`, 'Shut down', () => [partOp(pid, 'setReactorActive', false)], true)
            : control(`prp/reactor/${pid}/start`, 'Start reactor', () => [partOp(pid, 'setReactorActive', true)], false),
        };
        nuclear.push(at(u, pid));
        if (live) {
          const throttleControl = `prp/reactor/${pid}/throttle`;
          ops.set(throttleControl, (value) => [partOp(pid, 'setReactorPlayerThrottle', Math.max(0, Math.min(1, value ?? 0)))]);
          instruments.push({
            kind: 'reactor',
            id: `prp/reactor/${pid}`,
            title,
            throttleControl,
            reading: {
              coreTemp: r.coreTempK,
              idleTemp: REACTOR_IDLE_K,
              operatingTemp: REACTOR_OPERATING_K,
              limitTemp: REACTOR_LIMIT_K,
              throttle: r.throttleActual,
              target: r.throttleSetpoint,
              spoolEnd: SPOOL_END,
            },
            facts: [
              { label: 'Fission heat', value: qty(r.thermalPowerW, 'W') },
              { label: 'Hydrogen flow', value: (r.lh2FlowKgs / LH2_KG_PER_L).toFixed(1), unit: 'L/s' },
            ],
          });
        }
      }
      const d = p.state.ion[0];
      if (d) {
        const u: Unit = { id: `prp/ion/${pid}`, name: title, count: 1, active: 1, state: 'on', value: 0 };
        if (live) {
          if (d.tripped) {
            Object.assign(u, { state: 'fault', active: 0, note: tripNote(d.tripReason) });
            // Clearing the latch does not relight it: it must be staged again.
            u.control = control(`prp/ion/${pid}/reset`, 'Reset trip', () => [partOp(pid, 'setIonResetTrip')]);
          } else if (d.throttle < 0.005) {
            Object.assign(u, { state: 'standby', active: 0, note: 'throttle at zero' });
          } else {
            u.note = `throttle ${pct(d.throttle)}, power ${pct(d.ecSatisfaction)}, xenon ${pct(d.xeSatisfaction)}`;
          }
        } else {
          u.note = `draws ${qty(d.ratedPowerW, 'W')}`;
        }
        ion.push(at(u, pid));
      }
    }

    const flows: Flow[] = [];
    const thrust = [
      ...grouped('prp', 'prp/engine', 'Chemical engines', chemical, partOf),
      ...grouped('prp', 'prp/reactor', 'Nuclear engines', nuclear, partOf),
    ];
    if (thrust.length > 0) flows.push({ label: live ? 'Thrust' : 'Rated thrust', unit: 'N', units: thrust });
    // The mod reports no thrust figure for ion engines: rows, no total.
    if (ion.length > 0) flows.push({ label: 'Ion engines', unit: '', units: grouped('prp', 'prp/ion', 'Ion engines', ion, partOf) });

    if (!live && tankRows.length > 0) instruments.push({ kind: 'tank-loadout', id: 'prp/loadout', focusPartId: opts.focusPartId ?? null });

    if (tanks.stores.length > 0 || flows.length > 0) {
      subsystems.prp = {
        id: 'prp',
        headline: (t, self) => {
          const low = lowestStore(self.stores, t);
          const kn = self.flows[0]?.unit === 'N' ? totalOf(self.flows[0].units) : 0;
          if (!live) {
            const volume = self.stores.reduce((a, s) => a + s.amount.max, 0);
            const n = new Set(tankRows.map((r) => r.partId)).size;
            return self.stores.length > 0 ? `${qty(volume, 'L')} in ${n} ${n === 1 ? 'tank' : 'tanks'}` : `${qty(kn, 'N')} rated`;
          }
          const level = low ? `${low.code} ${pct(fraction(low, t))}` : '';
          return kn > 0 ? `${qty(kn, 'N')}  ${level}` : level || 'Engines off';
        },
        tile: (t, self) => {
          if (!live) {
            // How full the craft is loaded, over all its tanks.
            const held = self.stores.reduce((a, s) => a + sampleRamp(s.amount, t), 0);
            const room = self.stores.reduce((a, s) => a + s.amount.max, 0);
            return room > 0 ? pct(held / room) : '';
          }
          const low = lowestStore(self.stores, t);
          return low ? pct(fraction(low, t)) : '';
        },
        stores: tanks.stores,
        flows,
        facts: [],
      };
      const x = extra('prp');
      x.storeActions = tanks.actions;
      x.parts = { ...x.parts, ...tanks.parts };
      if (instruments.length > 0) x.instruments = instruments;
    }
  }

  // --- thermal ------------------------------------------------------------
  if (live) {
    const partOf = new Map<string, string>();
    const at = (u: Unit, partId: string): Unit => (partOf.set(u.id, partId), u);
    const radiators: Unit[] = [];
    const loads: Unit[] = [];
    const temps: Store[] = [];
    let coolingMax = 0;

    for (const p of parts) {
      const pid = p.struct.id;
      const title = p.struct.title;
      const st = p.state;
      if (st.radiator.length > 0) {
        let now = 0;
        let max = 0;
        let deployed = true;
        let deployable = false;
        let retractable = true;
        for (const r of st.radiator) {
          now += r.currentCoolingW;
          max += r.maxCoolingW;
          if (!r.isDeployed) deployed = false;
          if (r.isDeployable) {
            deployable = true;
            if (!r.isRetractable) retractable = false;
          }
        }
        coolingMax += deployed ? max : 0;
        const u: Unit = { id: `thm/radiator/${pid}`, name: title, count: 1, active: 1, state: 'on', value: now };
        if (!deployed) Object.assign(u, { state: 'off', active: 0, note: 'retracted' });
        else if (now < max - 0.005) u.note = `of ${qty(max, 'W')}`;
        if (deployable && !deployed) u.control = control(`thm/radiator/${pid}/extend`, 'Extend', () => [partOp(pid, 'setRadiatorDeployed', true)], false);
        else if (deployable && retractable) u.control = control(`thm/radiator/${pid}/retract`, 'Retract', () => [partOp(pid, 'setRadiatorDeployed', false)], true);
        radiators.push(at(u, pid));
      }
      st.rtg.forEach((r, i) => {
        loads.push(at({
          id: `thm/rtg/${pid}:${i}`, name: title, count: 1, active: 1, state: 'on', value: r.wasteHeatW,
          note: r.rejectionW > 0.005 ? `${qty(r.rejectionW, 'W')} shed by its own casing` : undefined,
        }, pid));
        const id = `thm/temp/rtg/${pid}:${i}`;
        temps.push({ id, code: 'RTG', name: `${title} temperature`, unit: '°C', count: 1, hazard: true, amount: { ut, value: r.currentTempC, rate: r.dTdtCps, min: 0, max: r.maxOperatingTempC } });
        tag('thm', id, [pid]);
      });
      st.ion.forEach((ion, i) => {
        const u: Unit = { id: `thm/ion/${pid}:${i}`, name: title, count: 1, active: 1, state: 'on', value: ion.wasteHeatW };
        if (ion.tripped) Object.assign(u, { state: 'fault', active: 0, note: tripNote(ion.tripReason) });
        else if (ion.rejectionW < ion.wasteHeatW - 0.005) u.note = `only ${qty(ion.rejectionW, 'W')} carried away`;
        loads.push(at(u, pid));
        const id = `thm/temp/ion/${pid}:${i}`;
        temps.push({ id, code: 'ION', name: `${title} core temperature, trips at the limit`, unit: '°C', count: 1, hazard: true, amount: { ut, value: ion.coreTempK - KELVIN, rate: 0, min: 0, max: ion.maxOperatingTempK - KELVIN } });
        tag('thm', id, [pid]);
      });
      st.nuclear.forEach((r, i) => {
        const id = `thm/temp/reactor/${pid}:${i}`;
        temps.push({ id, code: 'NTR', name: `${title} core temperature`, unit: 'K', count: 1, hazard: true, amount: { ut, value: r.coreTempK, rate: 0, min: 0, max: REACTOR_LIMIT_K } });
        tag('thm', id, [pid]);
      });
    }
    const coolerHeat = coolers.map((c) =>
      at({
        id: `thm/cooler/${c.key}`,
        name: c.name,
        count: 1,
        active: c.stage > 0 ? 1 : 0,
        state: c.stage > 0 ? 'on' : 'off',
        value: c.heatW,
        note: c.boiloffPerDay > 0 ? `${(c.boiloffPerDay * 100).toFixed(2)}% boils off a day` : undefined,
        control: c.control,
      } satisfies Unit, c.partId),
    );
    const rejection = grouped('thm', 'thm/radiator', 'Radiators', radiators, partOf);
    const load = [...loads.map((u) => (tag('thm', u.id, [partOf.get(u.id)!]), u)), ...grouped('thm', 'thm/cooler', 'Cryocoolers', coolerHeat, partOf)];
    if (rejection.length > 0 || load.length > 0 || temps.length > 0) {
      const flows: Flow[] = [];
      if (rejection.length > 0) flows.push({ label: 'Rejection', unit: 'W', units: rejection });
      if (load.length > 0) flows.push({ label: 'Heat load', unit: 'W', units: load });
      const hottest = (t: number, self: Subsystem): Store | undefined => {
        let hot: Store | undefined;
        for (const s of self.stores) if (!hot || fraction(s, t) > fraction(hot, t)) hot = s;
        return hot;
      };
      subsystems.thm = {
        id: 'thm',
        headline: (t, self) => {
          const hot = hottest(t, self);
          const made = totalOf(self.flows.find((f) => f.label === 'Heat load')?.units ?? []);
          const shed = totalOf(self.flows.find((f) => f.label === 'Rejection')?.units ?? []);
          const balance = `${qty(made, 'W')} made, ${qty(shed, 'W')} rejected`;
          return hot ? `${hot.code} ${pct(fraction(hot, t))} of limit  ${balance}` : balance;
        },
        tile: (t, self) => {
          const hot = hottest(t, self);
          if (hot) return pct(fraction(hot, t));
          return coolingMax > 0 ? pct(totalOf(self.flows[0].units) / coolingMax) : '';
        },
        stores: temps,
        flows,
        // Both sides on one scale only when there is something to compare.
        supplyCapacity: rejection.length > 0 && load.length > 0 ? coolingMax : undefined,
        facts: [],
      };
    }
  }

  // --- comms: the link, the antennas, and a probe's stored commands --------
  {
    const partOf = new Map<string, string>();
    const at = (u: Unit, partId: string): Unit => (partOf.set(u.id, partId), u);
    const ledgers: Store[] = [];
    const antennas: Unit[] = [];
    let received = 0;
    let available = 0;
    let consumed = 0;
    let decayed = 0;

    for (const p of parts) {
      const pid = p.struct.id;
      const title = p.struct.title;
      if (live) {
        p.state.probe.forEach((pr, i) => {
          if (pr.commandCapacityBytes <= 0) return;
          // Full, the buffer takes in only what leaves it, whatever the
          // link could deliver: the three flows then balance to zero.
          const full = pr.commandBytes / pr.commandCapacityBytes >= 0.995;
          const out = pr.commandConsumeBps + pr.commandDecayBps;
          const inflow = full ? Math.min(pr.commandRefillBps, out) : pr.commandRefillBps;
          received += inflow;
          available += pr.commandRefillBps;
          consumed += pr.commandConsumeBps;
          decayed += pr.commandDecayBps;
          const id = `com/cmd/${pid}:${i}`;
          ledgers.push({ id, code: 'CMD', name: title, unit: 'B', count: 1, amount: rampAt(ut, pr.commandBytes, inflow - out, pr.commandCapacityBytes) });
          tag('com', id, [pid]);
        });
      }
      p.state.antenna.forEach((a, i) => {
        const id = `com/antenna/${pid}:${i}`;
        const reach = `${qty(a.maxRateBps, 'bit/s')} at ${qty(a.refDistanceM, 'm')}`;
        const u: Unit = { id, name: title, count: 1, active: 1, state: 'on', value: 0, note: reach };
        if (live && a.isDeployable) {
          if (!a.isDeployed) {
            Object.assign(u, { state: 'off', active: 0, note: 'retracted' });
            u.control = control(`${id}/extend`, 'Extend', () => [partOp(pid, 'setAntennaDeployed', true)], false);
          } else if (a.isRetractable) {
            u.control = control(`${id}/retract`, 'Retract', () => [partOp(pid, 'setAntennaDeployed', false)], true);
          }
        }
        antennas.push(at(u, pid));
      });
    }

    if (ledgers.length > 0 || antennas.length > 0) {
      const c = input.comms;
      const up = live && (c?.hasPathToKsc ?? false);
      const quality = up && c && c.linkMaxRateBps > 0 ? Math.min(1, c.linkRateBps / c.linkMaxRateBps) : 0;
      const db = (snr: number): string => (Number.isFinite(snr) && snr > 0 ? `${10 * Math.log10(snr) >= 0 ? '+' : '−'}${Math.abs(10 * Math.log10(snr)).toFixed(1)} dB` : '—');
      const flows: Flow[] = [];
      if (ledgers.length > 0) {
        flows.push(
          { label: 'Commands in', unit: 'B/s', units: [{ id: 'com/cmd/in', name: 'From the link', count: 1, active: 1, state: 'on', value: received }] },
          {
            label: 'Commands out',
            unit: 'B/s',
            units: [
              { id: 'com/cmd/spent', name: 'Spent on control inputs', count: 1, active: 1, state: 'on', value: consumed },
              { id: 'com/cmd/decay', name: 'Expired', count: 1, active: 1, state: 'on', value: decayed },
            ],
          },
        );
      }
      if (antennas.length > 0) {
        for (const u of antennas) tag('com', u.id, [partOf.get(u.id)!]);
        flows.push({ label: 'Antennas', unit: '', units: antennas });
      }
      // With no link there is no rate, hop or signal to report: one line
      // says so, in place of three rows of dashes.
      const facts: Fact[] = !live
        ? []
        : up && c
          ? [
              { label: 'Link', value: c.peerLabel || 'Connected' },
              { label: 'Link rate', value: `${qty(c.linkRateBps, 'bit/s')} of ${qty(c.linkMaxRateBps, 'bit/s')}` },
              { label: 'Slowest hop to KSC', value: qty(c.bottleneckBps, 'bit/s') },
              { label: 'Signal to noise', value: `${db(c.linkSnr)}, lost below ${db(c.linkSnrFloor)}` },
            ]
          : [{ label: 'Link', value: 'None' }];
      const ledger: Store[] =
        ledgers.length > 1
          ? [{ id: 'com/cmd', code: 'CMD', name: 'Stored commands', unit: 'B', count: ledgers.length, amount: sumOf(ledgers, ut), children: ledgers }]
          : ledgers.map((l) => ({ ...l, name: 'Stored commands' }));
      subsystems.com = {
        id: 'com',
        headline: () => (!live ? `${antennas.length} ${antennas.length === 1 ? 'antenna' : 'antennas'}` : up ? `${c?.peerLabel || 'Linked'}  ${pct(quality)}` : 'No link'),
        tile: () => (!live ? String(antennas.length) : up ? pct(quality) : 'NONE'),
        stores: ledger,
        flows,
        supplyCapacity: ledgers.length > 0 ? available : undefined,
        facts,
      };
    }
  }

  // --- crew -----------------------------------------------------------------
  if (live && input.crew && input.crew.crew.length > 0) {
    const titles = new Map(input.parts.map((p) => [p.struct.id, p.struct.title]));
    const berths = input.state?.crewCapacity ?? 0;
    const crew = input.crew.crew;
    subsystems.crw = {
      id: 'crw',
      headline: () => (berths > 0 ? `${crew.length} aboard of ${berths}` : `${crew.length} aboard`),
      tile: () => String(crew.length),
      stores: [],
      flows: [],
      facts: crew.map((k) => ({
        label: k.veteran ? `${k.name} ★` : k.name,
        value: `${k.trait}, ${titles.get(k.partId) ?? k.partId}`,
      })),
    };
  }

  // --- science ----------------------------------------------------------------
  if (live) {
    const experiments: Unit[] = [];
    const instruments: Instrument[] = [];
    const stores: Store[] = [];
    const actions: Record<string, StoreAction> = {};
    let running = 0;

    for (const p of input.science ?? []) {
      (p.state?.instruments ?? []).forEach((inst, i) => {
        for (const expId of inst.experimentIds) {
          const atm = inst.atmExperiment?.experimentId === expId ? inst.atmExperiment : undefined;
          const lts = inst.ltsExperiment?.experimentId === expId ? inst.ltsExperiment : undefined;
          const enabled = atm?.enabled ?? lts?.enabled ?? false;
          const active = (atm?.active || lts?.active) ?? false;
          if (enabled && active) running += 1;
          const id = `sci/x/${p.struct.id}:${i}:${expId}`;
          const instrument = inst.name || p.struct.title;
          const title = `${experimentLabel(expId)}, ${instrument}`;
          const progress = atm ? atmProgress(atm) : lts ? ltsProgress(lts) : '';
          experiments.push({
            id,
            // The instrument is named over its drawing below; here the
            // row is the experiment.
            name: experimentLabel(expId),
            count: 1,
            active: enabled && active ? 1 : 0,
            state: !enabled ? 'off' : active ? 'on' : 'standby',
            value: 0,
            note: progress,
            control: enabled
              ? control(`${id}/stop`, 'Stop', () => [{ topic: 'science', partId: p.struct.id, op: 'setExperimentEnabled', args: [i, expId, false] }], true)
              : control(`${id}/start`, 'Start', () => [{ topic: 'science', partId: p.struct.id, op: 'setExperimentEnabled', args: [i, expId, true] }], false),
          });
          tag('sci', id, [p.struct.id]);
          const dest = atm?.destinationStorage ?? lts?.destinationStorage ?? '';
          const where: Fact = { label: 'Saves to', value: dest || 'Nowhere: no data storage with room' };
          if (atm) instruments.push({ kind: 'atmosphere', id, title, state: atm, facts: enabled ? [...atmFacts(atm), where] : [] });
          else if (lts) instruments.push({ kind: 'long-term', id, title, state: lts, facts: enabled ? [...ltsFacts(lts), where] : [] });
        }
      });
    }
    for (const p of parts) {
      p.state.goo.forEach((goo, i) => {
        const coverControl = `sci/goo/${p.struct.id}:${i}/cover/${goo.coverOpen ? 'close' : 'open'}`;
        ops.set(coverControl, () => [partOp(p.struct.id, 'setGooCoverOpen', !goo.coverOpen)]);
        instruments.push({ kind: 'goo', id: `sci/goo/${p.struct.id}:${i}`, partId: p.struct.id, title: p.struct.title, goo, coverControl });
      });
    }
    for (const p of input.storage ?? []) {
      const s = p.state;
      if (!s || s.capacityBytes <= 0) continue;
      const id = `sci/data/${p.struct.id}`;
      // Full is the trouble with a data store, not empty.
      stores.push({ id, code: 'Data', name: p.struct.title, unit: 'B', count: 1, hazard: true, amount: rampAt(ut, s.usedBytes, 0, s.capacityBytes) });
      tag('sci', id, [p.struct.id]);
      const open = `${id}/files`;
      files.set(open, { storageName: p.struct.title, files: s.files });
      actions[id] = {
        state: `${s.fileCount} ${s.fileCount === 1 ? 'file' : 'files'}`,
        control: s.fileCount > 0 ? { id: open, label: 'View files' } : undefined,
      };
    }
    if (experiments.length > 0 || instruments.length > 0 || stores.length > 0) {
      const data: Store[] =
        stores.length > 1
          ? [{ id: 'sci/data', code: 'Data', name: 'Data storage', unit: 'B', count: stores.length, hazard: true, amount: sumOf(stores, ut), children: stores }]
          : stores.map((s) => ({ ...s, name: `Data storage, ${s.name}` }));
      subsystems.sci = {
        id: 'sci',
        headline: (t, self) => {
          const d = self.stores[0];
          return `${running} running${d ? `  data ${pct(fraction(d, t))}` : ''}`;
        },
        tile: (t, self) => (self.stores[0] ? pct(fraction(self.stores[0], t)) : String(running)),
        stores: data,
        flows: experiments.length > 0 ? [{ label: 'Experiments', unit: '', units: experiments }] : [],
        facts: [],
      };
      const x = extra('sci');
      x.storeActions = actions;
      if (instruments.length > 0) x.instruments = instruments;
    }
  }

  // --- identity -----------------------------------------------------------------
  const st = input.state;
  const where = situationOf(st);
  const onGround = where.state === 'landed' || where.state === 'splashed' || where.state === 'prelaunch';
  const o = input.orbit;
  const vessel: VesselSummary = {
    id: input.vesselId,
    name: st?.name || input.name || (live ? '' : 'Unnamed craft'),
    kind: 'Vessel',
    situation: live ? where.text : `${input.parts.length} ${input.parts.length === 1 ? 'part' : 'parts'}`,
    state: where.state,
    body: st?.bodyName ?? o?.bodyName ?? '',
    crew: st?.crewCount ?? input.crew?.crew.length ?? 0,
    launchedUt: live && o ? ut - o.missionTime : NaN,
    orbit: {
      body: o?.bodyName ?? st?.bodyName ?? '',
      ap: o && !onGround ? o.apA : null,
      pe: o && !onGround ? o.peA : null,
      period: o && !onGround && o.period > 0 ? o.period : null,
      inclination: o && !onGround ? o.inclination : null,
    },
    parts: st?.partCount ?? input.parts.length,
    subsystems,
  };

  // Staging is not the mod's to describe: the editor adapter adds the
  // section from nova-server's craft document (src/staging).
  const extraSections: ExtraSection[] = [];
  return { vessel, extras, extraSections, ops, files };
}

function sumOf(stores: Store[], ut: number): Store['amount'] {
  let value = 0;
  let rate = 0;
  let max = 0;
  for (const s of stores) {
    value += sampleRamp(s.amount, ut);
    rate += effectiveRate(s.amount, ut);
    max += s.amount.max;
  }
  return rampAt(ut, value, rate, max);
}

// --- experiments: progress in a few words -----------------------------------

const sealed = (m: Map<unknown, number>): number => [...m.values()].filter((f) => f >= 0.999).length;

function atmProgress(s: AtmExperimentState): string {
  if (s.layers.length === 0) return 'no atmosphere here';
  let total = 0;
  for (const f of s.savedLocal.values()) total += Math.min(1, f);
  return `${Math.round((total / s.layers.length) * 100)}%, ${sealed(s.savedLocal)} of ${s.layers.length} layers`;
}

function ltsProgress(s: LtsExperimentState): string {
  let total = 0;
  for (const f of s.savedLocal.values()) total += Math.min(1, f);
  if (s.active && !s.savedLocal.has(s.currentSliceIndex)) total += Math.min(1, s.activeFidelity);
  const done = `${Math.round((total / s.slicesPerYear) * 100)}%, ${sealed(s.savedLocal)} of ${s.slicesPerYear} periods`;
  if (!s.active || s.bodyYearSeconds <= 0) return done;
  const period = s.bodyYearSeconds / s.slicesPerYear;
  const into = s.phase * s.slicesPerYear - s.currentSliceIndex;
  return `${done}, next in ${fmtEta((1 - into) * period)}`;
}

function atmFacts(s: AtmExperimentState): Fact[] {
  const idx = s.layers.findIndex((l) => l.name === s.currentLayerName);
  const bottom = idx === 0 ? ATM_SURFACE_FLOOR_M : idx > 0 ? s.layers[idx - 1].top : 0;
  const layer = idx >= 0 ? s.layers[idx] : undefined;
  const now =
    s.currentLayerName === 'surface' ? `Surface, 0 to ${km(ATM_SURFACE_FLOOR_M)}`
    : !s.currentLayerName ? 'Above the atmosphere'
    : layer ? `${cap(s.currentLayerName)}, ${km(bottom)} to ${km(layer.top)}`
    : cap(s.currentLayerName);
  let seen = 'Nothing yet';
  if (s.transitMaxAlt > s.transitMinAlt) {
    const span = layer ? Math.max(0, layer.top - bottom) : 0;
    const got = span > 0 ? Math.min(1, (s.transitMaxAlt - s.transitMinAlt) / span) : 0;
    seen = `${km(s.transitMinAlt)} to ${km(s.transitMaxAlt)}, ${pct(got)} of the layer`;
  }
  return [
    { label: 'Layer to cover', value: now },
    { label: 'Covered so far', value: seen },
  ];
}

function ltsFacts(s: LtsExperimentState): Fact[] {
  const start = s.currentSliceIndex / s.slicesPerYear;
  const end = (s.currentSliceIndex + 1) / s.slicesPerYear;
  const p1 = (f: number): string => `${(f * 100).toFixed(1)}%`;
  let seen = 'Nothing yet';
  if (s.recordedMaxPhase > s.recordedMinPhase) {
    const got = Math.min(1, (s.recordedMaxPhase - s.recordedMinPhase) / (end - start));
    seen = `${p1(s.recordedMinPhase)} to ${p1(s.recordedMaxPhase)}, ${pct(got)} of the period`;
  }
  return [
    { label: 'Period to cover', value: `${s.currentSliceIndex + 1} of ${s.slicesPerYear}, ${p1(start)} to ${p1(end)} of the year` },
    { label: 'Covered so far', value: seen },
  ];
}
