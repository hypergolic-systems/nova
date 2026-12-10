// The shape of the data the redesigned HUD draws: a fleet, and for each
// vessel a summary cut by subsystem, plus notices (what is wrong now, and
// what will happen when).
//
// nova-server does not serve this yet. Today the only producer is the
// fixture world in ./fixtures.ts, used by `vite dev`. The types are
// written as a proposal for the planned VESSELS, VESSEL_SUMMARY and
// per-subsystem topics (docs/topic-protocol.md §5.1) and for a NOTICES
// topic that does not exist in the plan yet; docs/ui-design.md §9 lists
// what the server would need to send.

export type Severity = 'nominal' | 'advisory' | 'caution' | 'warning';

export const SEVERITY_RANK: Record<Severity, number> = {
  nominal: 0,
  advisory: 1,
  caution: 2,
  warning: 3,
};

/** Fixed order, fixed positions: a tile is always in the same place. */
export const SUBSYSTEMS = ['pwr', 'prp', 'thm', 'lss', 'com', 'crw', 'sci'] as const;
export type SubsystemId = (typeof SUBSYSTEMS)[number];

export const SUBSYSTEM_TITLE: Record<SubsystemId, string> = {
  pwr: 'Power',
  prp: 'Propellant',
  thm: 'Thermal',
  lss: 'Life support',
  com: 'Comms',
  crw: 'Crew',
  sci: 'Science',
};

/** Same law as the topic protocol's Ramp (§6.2): linear in UT, clamped. */
export interface Ramp {
  ut: number;
  value: number;
  rate: number;
  min: number;
  max: number;
}

export function sampleRamp(r: Ramp, ut: number): number {
  const v = r.value + r.rate * Math.max(0, ut - r.ut);
  return Math.max(r.min, Math.min(r.max, v));
}

/** Rate actually in effect: zero once pinned at a bound. */
export function effectiveRate(r: Ramp, ut: number): number {
  const v = sampleRamp(r, ut);
  if (r.rate < 0 && v <= r.min) return 0;
  if (r.rate > 0 && v >= r.max) return 0;
  return r.rate;
}

/** Seconds until the ramp reaches the bound it is heading for. */
export function timeToBound(r: Ramp, ut: number): number | null {
  const rate = effectiveRate(r, ut);
  if (rate === 0) return null;
  const v = sampleRamp(r, ut);
  return rate < 0 ? (v - r.min) / -rate : (r.max - v) / rate;
}

/**
 * Something the player may need to know about: a condition present now, a
 * forecast the simulation has computed, or an event the player planned.
 */
export interface Notice {
  id: string;
  vesselId: string;
  subsystem: SubsystemId;
  /** What happens, in the player's words: "Battery empty". */
  title: string;
  /** What to do about it, or why. */
  detail?: string;
  kind: 'condition' | 'forecast' | 'plan';
  /** When. Null for a condition present now. */
  ut: number | null;
  /** Conditions carry their severity. */
  severity?: Severity;
  /** Forecasts escalate as they approach: seconds of lead time. */
  cautionLead?: number;
  warningLead?: number;
  /** The store or unit row this notice is about, if any. */
  ref?: string;
}

export function noticeSeverity(n: Notice, ut: number): Severity {
  if (n.kind === 'condition') return n.severity ?? 'caution';
  if (n.kind === 'plan' || n.ut === null) return 'advisory';
  const dt = n.ut - ut;
  if (n.warningLead !== undefined && dt <= n.warningLead) return 'warning';
  if (n.cautionLead !== undefined && dt <= n.cautionLead) return 'caution';
  return 'advisory';
}

/** Most urgent first: by severity, then by time. Conditions count as now. */
export function sortNotices(list: Notice[], ut: number): Notice[] {
  return [...list].sort((a, b) => {
    const d = SEVERITY_RANK[noticeSeverity(b, ut)] - SEVERITY_RANK[noticeSeverity(a, ut)];
    if (d !== 0) return d;
    return (a.ut ?? ut) - (b.ut ?? ut);
  });
}

/** A quantity held somewhere: one tank, or every tank of a resource. */
export interface Store {
  id: string;
  /** Short code shown in the fixed first column: "EC", "LOX", "CO₂". */
  code: string;
  name: string;
  /** Base unit: "J", "L", "kg", "Pa". */
  unit: string;
  amount: Ramp;
  /** How many physical stores this row sums. 1 for a single tank. */
  count: number;
  /** A level the player wants to stay above, as a fraction of capacity. */
  reserve?: number;
  /** A store where rising is the hazard (cabin CO₂). Fill reads as bad. */
  hazard?: boolean;
  /** A standing remark shown under the row: "boil-off 864 L/d". */
  note?: string;
  /** Where it is: stage or module name, shown when listing members. */
  where?: string;
  children?: Store[];
}

export type UnitState = 'on' | 'off' | 'standby' | 'fault';

export interface Control {
  id: string;
  /** The action, as a verb: "Deploy", "Regenerate", "Start". */
  label: string;
  /** Present for toggles: the current state. */
  on?: boolean;
  pending?: boolean;
}

/** A producer or consumer, or a group of identical ones. */
export interface Unit {
  id: string;
  name: string;
  count: number;
  /** How many of `count` are running. */
  active: number;
  state: UnitState;
  /** Flow in the parent Flow's unit. Positive magnitudes. */
  value: number;
  /** Why it is not doing what it should: "bed saturated". */
  note?: string;
  control?: Control;
  children?: Unit[];
}

export interface Flow {
  label: string;
  unit: string;
  units: Unit[];
}

export interface Fact {
  label: string;
  value: string;
  unit?: string;
  severity?: Severity;
}

export interface Subsystem {
  id: SubsystemId;
  /** One line for the section header: the answer without opening it.
   *  Both functions are handed the subsystem as the view holds it and
   *  must read from that, not from anything captured when it was built:
   *  the view's copy is the one commands change. */
  headline: (ut: number, self: Subsystem) => string;
  /** At most four characters for the status tile. */
  tile: (ut: number, self: Subsystem) => string;
  stores: Store[];
  /** Supply first, then demand, when both exist. */
  flows: Flow[];
  /** Capacity the supply side could reach (W), for the balance bar. */
  supplyCapacity?: number;
  facts: Fact[];
}

export interface OrbitSummary {
  body: string;
  /** Metres above the surface. Null when landed. */
  ap: number | null;
  pe: number | null;
  /** Seconds. */
  period: number | null;
  inclination: number | null;
}

export type VesselKind = 'Station' | 'Probe' | 'Ship' | 'Lander' | 'Base' | 'Relay' | 'Rover' | 'Launcher';

export interface VesselSummary {
  id: string;
  name: string;
  kind: VesselKind;
  /** "Low Kerbin orbit", "Landed on Minmus", "Ascent". */
  situation: string;
  orbit: OrbitSummary;
  parts: number;
  crew: number;
  /** UT of launch, for mission elapsed time. */
  launchedUt: number;
  subsystems: Partial<Record<SubsystemId, Subsystem>>;
}

export interface World {
  /** UT at the moment the fixture was built. */
  ut0: number;
  vessels: Record<string, VesselSummary>;
  /** Display order is the UI's job; this is unordered. */
  notices: Notice[];
  /** The vessel KSP is flying. */
  activeId: string;
}

function walkUnits(units: Unit[], id: string): Unit | undefined {
  for (const u of units) {
    if (u.id === id) return u;
    const c = u.children && walkUnits(u.children, id);
    if (c) return c;
  }
  return undefined;
}

export function findUnit(v: VesselSummary, id: string): Unit | undefined {
  for (const key of SUBSYSTEMS) {
    for (const flow of v.subsystems[key]?.flows ?? []) {
      const u = walkUnits(flow.units, id);
      if (u) return u;
    }
  }
  return undefined;
}

export function findStore(v: VesselSummary, id: string): Store | undefined {
  for (const key of SUBSYSTEMS) {
    for (const s of v.subsystems[key]?.stores ?? []) {
      if (s.id === id) return s;
      const c = s.children?.find((x) => x.id === id);
      if (c) return c;
    }
  }
  return undefined;
}

export function findControl(v: VesselSummary, controlId: string): Control | undefined {
  const visit = (units: Unit[]): Control | undefined => {
    for (const u of units) {
      if (u.control?.id === controlId) return u.control;
      const c = u.children && visit(u.children);
      if (c) return c;
    }
    return undefined;
  };
  for (const key of SUBSYSTEMS) {
    for (const flow of v.subsystems[key]?.flows ?? []) {
      const c = visit(flow.units);
      if (c) return c;
    }
  }
  return undefined;
}

/** "now" for a present condition or a forecast whose time has come. */
export function noticeDue(n: Notice, ut: number): boolean {
  return n.ut === null || n.ut <= ut;
}
