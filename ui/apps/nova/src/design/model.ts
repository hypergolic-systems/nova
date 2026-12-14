// The shape of the data the redesigned UI draws: a fleet, and for each
// vessel a summary cut by subsystem, plus notices (what is wrong now, and
// what will happen when), plus the state of time warp.
//
// These types are a proposal for nova-server's topics. Today the producers
// are the fixture world in ./fixtures.ts (`vite dev`) and the thin adapter
// in ./server-world.svelte.ts, which fills what it can from the topics the
// server already serves (CLOCK, SESSION, VESSELS).
//
// ===========================================================================
// SCOPE, 2026-12-10 (later the same day). The tracking station stays
// STOCK. Nova adds one thing: a vessel hover card. What that needs:
//
//   FROM THE MOD, through Dragonglass (an in-game topic, not nova-server):
//     `NovaVesselPointer` = `VesselPointerWire`, at the END of this file.
//     Which vessel the pointer is over in the stock UI, where the hover
//     started (once; never per frame), which vessel is selected, and
//     where stock's own widgets are.
//     >>> KSP-side agent: that section is the contract. <<<
//
//   FROM NOVA-SERVER, to fill the card:
//     VESSELS entry = `VesselEntry` (item 1 below)   identity line
//     NOTICES       = `Notice`      (item 4 below)   horizon, top notices
//     VESSEL_SUMMARY for the ONE hovered or selected vessel =
//                     `VesselSummary`: tiles and key stores. Subscribed
//                     on hover, released when the card closes.
//     VESSEL_ORBIT  = `OrbitSummary` (item 3)        orbit one-liner
//   Items 2, 5, 6, 7 below (BODIES, WARP, fleet commands, the stop rule)
//   are needed only by the parked full tracking station
//   (components/mission-control, specs/ui-design.md §15) and can wait.
// ===========================================================================

// ===========================================================================
// CHANGES 2026-12-10, FOR THE TRACKING STATION. Server side: read this block.
// (specs/ui-design.md §14 has the reasoning; §14.9 lists it as a table.)
//
// On the wire every id here is the server's uint32 (vessel, notice, body);
// the fixtures use strings and the adapter stringifies. Zero / '' is "none".
//
//  1. VESSELS entry = `VesselEntry` below. The fleet list of 200 vessels is
//     drawn from VESSELS + NOTICES alone and subscribes to nothing per
//     vessel. So the entry must carry, besides id/name/fault:
//       kind, situation, state, body, mission, crew, launchedUt,
//       link, recoverable.
//     `VesselSummary` (the rack: orbit + subsystems) extends it and is only
//     subscribed for the ONE selected vessel.
//  2. BODIES (world scope, static; part of the planned CATALOG): `Body`.
//     Needed to group vessels by sphere of influence as a tree.
//  3. VESSEL_ORBIT = `OrbitSummary`. New fields: `next` (the patch
//     transition ahead: SOI change, impact, atmosphere entry) and the
//     apsis times. Subscribed for the selected vessel only.
//  4. NOTICES (world scope, keyed by notice id, deltas). `Notice` gained:
//       kind 'alarm'    a player-set wake-up, free-standing or not
//       event           what sort of thing it is (burn, soi, depletion ...)
//       stopLead        seconds before `ut` at which warp should stop
//       alarm           the player asked to be woken for this notice
//     A NOTICES frame is sent when a notice is added, removed or its `ut`
//     moves; never because the clock advanced. Escalation is computed by
//     the UI from `cautionLead` / `warningLead` and the clock.
//  5. WARP (world scope) = `WarpState`: the rate ladder KSP offers now, the
//     UT a warp-to is heading for, the stop rules, and why warp last
//     stopped. CLOCK keeps carrying the observed rate.
//  6. Commands the tracking station sends (`FleetCommand`): fly, rename,
//     recover, terminate, setAlarm, addAlarm, setWarp, warpTo,
//     warpToNextStop, stopWarp, setStopRules, requestScene.
//     Only SwitchVessel exists in the schema today.
//  7. The rule for when warp stops is `attentionUt()` below. The server is
//     the one that enforces it (it tells KSP); the UI evaluates the same
//     function only to draw the stop line and label the button. If the
//     server would rather own it outright, send `WarpState.nextStop` and
//     the UI will stop computing.
// ===========================================================================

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
  prp: 'Propulsion',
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
  /** condition: present now. forecast: the simulation computed it.
   *  plan: the player scheduled it (a burn, a docking). alarm: the player
   *  asked to be woken at `ut`, about nothing in particular. */
  kind: 'condition' | 'forecast' | 'plan' | 'alarm';
  /** What sort of thing happens. Drives nothing but wording and, later,
   *  per-sort stop rules; severity never derives from it. */
  event?: NoticeEvent;
  /** When. Null for a condition present now. */
  ut: number | null;
  /** Conditions carry their severity. */
  severity?: Severity;
  /** Forecasts escalate as they approach: seconds of lead time. */
  cautionLead?: number;
  warningLead?: number;
  /** Seconds before `ut` at which warp should stop for this notice, when
   *  the stop rules include it: time to orient for a burn, to watch an
   *  entry. Set by the server per event sort. Default 0. */
  stopLead?: number;
  /** The player asked to be woken for this notice, whatever its kind.
   *  Warp stops for it regardless of the stop rules. */
  alarm?: boolean;
  /** The store or unit row this notice is about, if any. */
  ref?: string;
}

export type NoticeEvent =
  | 'burn'        // a manoeuvre node
  | 'soi'         // sphere-of-influence change
  | 'arrival'     // atmosphere entry, landing, impact, docking
  | 'depletion'   // a store reaches a bound or a reserve
  | 'hazard'      // overheating, cabin air, structural
  | 'comms'       // link lost or regained, relay sets
  | 'light'       // eclipse or night begins or ends
  | 'window'      // a transfer or launch window
  | 'other';

export function noticeSeverity(n: Notice, ut: number): Severity {
  if (n.kind === 'condition') return n.severity ?? 'caution';
  if (n.kind === 'plan' || n.kind === 'alarm' || n.ut === null) return 'advisory';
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
  /** The source's own verdict on this store (a battery's charge gauge,
   *  power.md POW-8), beside any notice that points at it. */
  severity?: Severity;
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
  /** What the value column says while it gives or takes nothing, in place
   *  of its state: "folded", "in shadow". */
  idle?: string;
  control?: Control;
  /** A second line under the row: a level that belongs to the unit (a
   *  fuel cell's reactant store, an RTG's output against new, a panel
   *  unfolding). */
  sub?: UnitSub;
  children?: Unit[];
}

/** A level that belongs to a producer or consumer, drawn as a slim gauge
 *  with what it says and, when it is moving, the time to its bound. */
export interface UnitSub {
  /** What the level is: "reactants", "unfolded". */
  label: string;
  /** The level; its gauge is value over max. Absent: words only. */
  level?: Ramp;
  /** Unit of the level's amount; '%' shows it as a percentage. */
  unit?: string;
  /** Words after the gauge: "refilling", "of 125 W when new". */
  text?: string;
  /** What reaching the bound means: "full", "out", "empty". Shown before
   *  the time while the level moves. */
  heading?: string;
}

export interface Flow {
  label: string;
  unit: string;
  units: Unit[];
  /** Rows in the order given (a priority order), not by size. */
  ordered?: boolean;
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

/** A celestial body, for grouping vessels by sphere of influence. */
export interface Body {
  id: string;
  name: string;
  /** '' for the sun. */
  parent: string;
  /** The body launches leave from and recoveries return to. */
  home?: boolean;
}

/** What the trajectory does next, if it does not simply repeat. */
export interface OrbitTransition {
  kind: 'encounter' | 'escape' | 'entry' | 'impact';
  ut: number;
  /** The body whose sphere of influence is entered, or the surface hit. */
  body: string;
}

export interface OrbitSummary {
  body: string;
  /** Metres above the surface. Null when landed. */
  ap: number | null;
  pe: number | null;
  /** Seconds. */
  period: number | null;
  inclination: number | null;
  /** UT of the next apoapsis and periapsis passage. */
  apUt?: number | null;
  peUt?: number | null;
  next?: OrbitTransition | null;
}

/** 'Vessel': the kind is not known (the server does not send one yet). */
export type VesselKind =
  | 'Station' | 'Probe' | 'Ship' | 'Lander' | 'Base' | 'Relay' | 'Rover' | 'Launcher' | 'Debris' | 'Vessel';

/** Coarse state of motion. The list filters and words rows by it. */
export type Situation = 'prelaunch' | 'landed' | 'splashed' | 'flying' | 'suborbital' | 'orbit' | 'escape';

/** Whether the player can command it now. A command to a vessel with no
 *  link is refused by the server; the UI says so before the click. */
export type Link = 'direct' | 'relay' | 'none' | 'crewed';

/**
 * One row of the fleet: everything the list, its grouping, its search and
 * the map link need, and nothing that changes continuously. This is the
 * VESSELS topic entry. Two hundred of these are held at once.
 */
export interface VesselEntry {
  id: string;
  name: string;
  kind: VesselKind;
  /** "Low Kerbin orbit", "Landed on Minmus", "Ascent". Server-worded. */
  situation: string;
  /** Coarse state, for filters. Optional until the server sends it. */
  state?: Situation;
  /** Body whose sphere of influence it is in. A key into `World.bodies`. */
  body: string;
  /** A name the player gave to a set of vessels flown for one purpose.
   *  Optional; vessels without one group under "No mission". */
  mission?: string;
  crew: number;
  /** UT of launch, for mission elapsed time. */
  launchedUt: number;
  link?: Link;
  /** Landed or splashed on the home body: "Recover" applies. */
  recoverable?: boolean;
  /** Not empty when the resource simulation has stopped (solver-spec
   *  §6.6). Already in the schema. Shown as a warning condition. */
  fault?: string;
}

/** The rack's view of one vessel: VESSEL_SUMMARY + VESSEL_ORBIT. */
export interface VesselSummary extends VesselEntry {
  orbit: OrbitSummary;
  parts: number;
  subsystems: Partial<Record<SubsystemId, Subsystem>>;
}

// --- time warp ---------------------------------------------------------

/** Which notices stop warp. A warning always does; that is not a setting. */
export interface StopRules {
  /** A forecast escalating to caution. */
  caution: boolean;
  /** A planned event's lead time arriving. */
  plan: boolean;
  /** Advisories: eclipses, SOI changes of vessels with nothing planned. */
  advisory: boolean;
}

export const DEFAULT_STOP_RULES: StopRules = { caution: true, plan: true, advisory: false };

export interface WarpState {
  /** Rates KSP offers in the current scene and situation, ascending,
   *  starting at 1. The tracking station's is the rails ladder. */
  ladder: number[];
  /** UT a warp-to is heading for; null when warp is manual or off. */
  targetUt: number | null;
  /** The notice that warp-to is for, if it was aimed at one. */
  targetNoticeId: string | null;
  rules: StopRules;
  /** Why warp last dropped to 1x by itself. Cleared when warp resumes. */
  stoppedBy: { noticeId: string; ut: number; why: StopWhy } | null;
}

export type StopWhy = 'warning' | 'caution' | 'plan' | 'advisory' | 'alarm' | 'condition' | 'target';

/**
 * The next UT at or after `ut` at which this notice wants the player, or
 * null if it never will. This is the definition of "needs attention":
 *
 *   alarm set       ut - stopLead                 always
 *   forecast        ut - warningLead              always
 *                   ut - cautionLead              if rules.caution
 *   plan            ut - stopLead                 if rules.plan
 *   advisory        ut - stopLead                 if rules.advisory
 *                   (a forecast with no leads, or one whose leads have
 *                   all passed, is an advisory until it happens)
 *   condition       never: it is present now and warp has already stopped
 *                   for it; a NEW condition stops warp when it appears,
 *                   which only the server can know.
 *
 * A point already behind `ut` is not returned: warp does not refuse to
 * start because of something the player has already been told.
 */
export function attentionUt(n: Notice, ut: number, rules: StopRules): { ut: number; why: StopWhy } | null {
  if (n.ut === null || n.kind === 'condition') return null;
  const lead = n.stopLead ?? 0;
  const points: { ut: number; why: StopWhy }[] = [];
  if (n.alarm || n.kind === 'alarm') points.push({ ut: n.ut - lead, why: 'alarm' });
  if (n.kind === 'forecast') {
    if (n.warningLead !== undefined) points.push({ ut: n.ut - n.warningLead, why: 'warning' });
    if (n.cautionLead !== undefined && rules.caution) points.push({ ut: n.ut - n.cautionLead, why: 'caution' });
    if (n.warningLead === undefined && n.cautionLead === undefined && rules.advisory) {
      points.push({ ut: n.ut - lead, why: 'advisory' });
    }
  }
  if (n.kind === 'plan' && rules.plan) points.push({ ut: n.ut - lead, why: 'plan' });
  let best: { ut: number; why: StopWhy } | null = null;
  for (const p of points) {
    if (p.ut > ut && (best === null || p.ut < best.ut)) best = p;
  }
  return best;
}

/** The earliest attention point across a set of notices. */
export function nextStop(
  notices: Notice[],
  ut: number,
  rules: StopRules,
): { notice: Notice; ut: number; why: StopWhy } | null {
  let best: { notice: Notice; ut: number; why: StopWhy } | null = null;
  for (const n of notices) {
    const a = attentionUt(n, ut, rules);
    if (a && (best === null || a.ut < best.ut)) best = { notice: n, ...a };
  }
  return best;
}

// --- commands the tracking station sends -------------------------------

/**
 * Operations on the fleet and on time. Each is one `Command` op on the
 * topic channel and is answered by one CommandResult; REFUSED carries a
 * message for the player ("No control link", "Crew aboard: recover
 * instead"). Only `fly` (SwitchVessel) is in the schema today.
 */
export type FleetCommand =
  /** SwitchVessel, then the server changes scene to flight. */
  | { op: 'fly'; vessel: string }
  | { op: 'rename'; vessel: string; name: string }
  | { op: 'recover'; vessel: string }
  | { op: 'terminate'; vessel: string }
  /** Flag an existing notice as an alarm, or clear the flag. */
  | { op: 'setAlarm'; notice: string; on: boolean }
  /** A free-standing alarm. `vessel` may be '' for a programme alarm. */
  | { op: 'addAlarm'; vessel: string; ut: number; title: string }
  /** Manual warp: `rate` is a value from `WarpState.ladder`; 0 pauses. */
  | { op: 'setWarp'; rate: number }
  /** Warp to `ut` at whatever rates get there, stopping early for any
   *  attention point on the way. */
  | { op: 'warpTo'; ut: number; notice?: string }
  | { op: 'warpToNextStop' }
  | { op: 'stopWarp' }
  | { op: 'setStopRules'; rules: StopRules }
  | { op: 'requestScene'; scene: 'spaceCenter' | 'editor' };

export interface World {
  /** UT at the moment the fixture was built. */
  ut0: number;
  vessels: Record<string, VesselSummary>;
  /** Display order is the UI's job; this is unordered. */
  notices: Notice[];
  /** The vessel KSP is flying. '' when none is (the tracking station). */
  activeId: string;
  /** False when the producer has no notices to give (nova-server today):
   *  an empty list then means "not known", and no view may read it as
   *  "nothing is coming". Absent means true. */
  forecasts?: boolean;
  /** Sphere-of-influence tree. Absent until something serves it; the
   *  fleet list then groups by the body names it finds on vessels. */
  bodies?: Body[];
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

// --- the pointer: what the player is pointing at in KSP's own UI --------
//
// Dragonglass topic `NovaVesselPointer`, published by the Nova mod in the
// TRACKSTATION scene and in FLIGHT while the map view is open. It is the
// only thing the hover card needs from KSP.
//
// RULE (owner, 2026-12-10): Nova never tracks a moving 3D position. The
// page is composited from another process and trails the camera by a
// frame or more. The game draws everything that lives in 3D; Nova's
// panels sit still; the only link between them is WHICH vessel is hovered
// or selected. So this topic carries an anchor captured ONCE, when the
// hover starts, and no per-frame positions at all.
//
// Wire format, positional JSON like every other in-game topic:
//
//   [hovered, selected, keepOut]
//
//   hovered   [vessel, source, x, y, w, h] | null
//     vessel  uint32  the server's vessel id (= Vessel.persistentId, D18).
//                     A ghost vessel with no parts has one like any other.
//                     Anything the server does not own: send null.
//     source  0 = map icon (MapNode hover)
//             1 = list row (TrackingStationWidget.OnMouseEnter)
//     x,y,w,h the anchor AT THE MOMENT THE HOVER STARTED, never updated
//             while the same vessel stays hovered:
//               source 0: the cursor position, as a rectangle around it
//                         big enough to hold the icon and the stock
//                         caption label that hover shows (the icon's
//                         screen rect unioned with the caption's, as they
//                         were at that moment). [cursorX, cursorY, 0, 0]
//                         is acceptable; the UI then assumes 48 x 32.
//               source 1: the row's rect, clipped to the visible part of
//                         the list's scroll viewport.
//             Units: CSS pixels of the Dragonglass page, origin top-left,
//             y down:  css = unityScreenPx / devicePixelRatio, y flipped
//             (Unity's origin is bottom-left).
//   selected  uint32  the vessel selected in the stock UI
//                     (SpaceTracking.SelectedVessel; in flight map view
//                     the vessel whose map node is pinned or targeted);
//                     0 for none. No position: the pinned card docks in a
//                     fixed slot.
//   keepOut   [x, y, w, h][]  stock widgets on screen that a card must not
//                     cover, same units. Static per layout. Suggested in
//                     the tracking station: the vessel list panel with its
//                     filter row and tabs (SpaceTracking.listContainer's
//                     panel), the Fly / Terminate / Recover / Track
//                     buttons, the time-warp and clock widget, LeaveBtn,
//                     the application launcher, the KnowledgeBase tabs and
//                     any open KnowledgeBase panel. In flight map view:
//                     whatever stock chrome is visible.
//
// When to send. Event-driven; nothing is sent while nothing changes, and
// nothing is ever sent per frame:
//   - hover starts on a vessel, moves to another vessel, or ends: one
//     frame, immediately. No dwell delay on the KSP side; the UI does its
//     own timing. The icon moving under the cursor (camera pan, warp) is
//     NOT a change.
//   - the selection changes.
//   - keepOut changes: scene entered, resolution or stock UI scale
//     changed, a KnowledgeBase panel opened or closed, list scrolled is
//     NOT a change.
//   - leaving the scene or closing the map: [null, 0, []].
// If the pointer is over a Nova panel, KSP sees no hover and sends null;
// that is correct (the hover card itself takes no pointer input).
//
// Not needed from the mod: names, types, orbits or any vessel state. The
// card takes all of that from nova-server by the id.

export type RectWire = [x: number, y: number, w: number, h: number];
export type PointerTargetWire = [vessel: number, source: 0 | 1, x: number, y: number, w: number, h: number];
export type VesselPointerWire = [hovered: PointerTargetWire | null, selected: number, keepOut: RectWire[]];
export const VESSEL_POINTER_TOPIC = 'NovaVesselPointer';

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface PointerTarget {
  /** As the rest of the UI keys vessels: the uint32 id, stringified. */
  vesselId: string;
  source: 'map' | 'list';
  /** Where the hover started. Fixed for the life of the hover. */
  anchor: Rect;
}

export interface VesselPointer {
  hovered: PointerTarget | null;
  /** '' for none. */
  selectedId: string;
  keepOut: Rect[];
}

/** Assumed size of a map icon and its caption when the mod sends a bare
 *  cursor position. */
const BARE_W = 48;
const BARE_H = 32;

export function decodeVesselPointer(frame: VesselPointerWire): VesselPointer {
  const t = frame[0];
  let hovered: PointerTarget | null = null;
  if (t && t[0]) {
    const bare = t[1] === 0 && t[4] <= 0 && t[5] <= 0;
    hovered = {
      vesselId: String(t[0]),
      source: t[1] === 1 ? 'list' : 'map',
      anchor: bare
        ? { x: t[2] - BARE_W / 2, y: t[3] - BARE_H / 2, w: BARE_W, h: BARE_H }
        : { x: t[2], y: t[3], w: t[4], h: t[5] },
    };
  }
  return {
    hovered,
    selectedId: frame[1] ? String(frame[1]) : '',
    keepOut: (frame[2] ?? []).map((r) => ({ x: r[0], y: r[1], w: r[2], h: r[3] })),
  };
}
