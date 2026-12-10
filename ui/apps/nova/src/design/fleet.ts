// The fleet as lists: rows, their order, filters, search and grouping.
// Pure functions of (world, clock, query), shared by the flight HUD's
// fleet panel and the tracking station so the two cannot disagree about
// what is urgent or where a vessel belongs.
//
// A row needs only a `VesselEntry` and the vessel's notices: the list
// never touches a vessel's subsystems, so it scales with the VESSELS and
// NOTICES topics alone.

import {
  SEVERITY_RANK,
  noticeSeverity,
  sortNotices,
  type Body,
  type Notice,
  type Severity,
  type VesselEntry,
  type World,
} from './model';

export interface FleetRow {
  vessel: VesselEntry;
  /** Most urgent first. */
  notices: Notice[];
  severity: Severity;
  /** The notice the second line reports, when there is one to act on. */
  lead: Notice | undefined;
  /** UT of the earliest notice; Infinity when there is none. */
  nextUt: number;
}

export type GroupBy = 'body' | 'mission' | 'none';
/** attention: a caution or warning. scheduled: anything coming at all. */
export type Scope = 'attention' | 'scheduled' | 'all';

export interface FleetQuery {
  search: string;
  scope: Scope;
  groupBy: GroupBy;
  /** Debris is left out unless asked for. */
  debris: boolean;
}

export const DEFAULT_QUERY: FleetQuery = { search: '', scope: 'all', groupBy: 'body', debris: false };

export interface FleetGroup {
  id: string;
  title: string;
  /** 1 for a moon under its planet. */
  depth: number;
  /** Caution or warning: shown even while the group is closed. */
  urgent: FleetRow[];
  /** Advisories and plans only: shown while the group is open. */
  scheduled: FleetRow[];
  /** Nothing coming: folded to a count. */
  quiet: FleetRow[];
  total: number;
  warning: number;
  caution: number;
  /** Every notice in the group, for the strip of a closed group. */
  notices: Notice[];
}

/**
 * A server retires a forecast when its time comes (the eclipse has begun;
 * it is no longer a forecast). The fixture world does not, so events that
 * carry no consequence are dropped half a minute after they pass.
 * Forecasts with lead times stay: a battery that was going to be empty is
 * now empty, and that is still the player's problem.
 */
export function isLive(n: Notice, ut: number): boolean {
  if (n.ut === null || n.ut > ut - 30) return true;
  return n.cautionLead !== undefined || n.warningLead !== undefined;
}

export function compareRows(a: FleetRow, b: FleetRow): number {
  return (
    SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity] ||
    a.nextUt - b.nextUt ||
    a.vessel.name.localeCompare(b.vessel.name)
  );
}

/** One row per vessel, most urgent first. One pass over the notices. */
export function buildRows(world: World, ut: number): FleetRow[] {
  const byVessel = new Map<string, Notice[]>();
  for (const n of world.notices) {
    if (!isLive(n, ut)) continue;
    const list = byVessel.get(n.vesselId);
    if (list) list.push(n);
    else byVessel.set(n.vesselId, [n]);
  }
  const rows: FleetRow[] = [];
  for (const vessel of Object.values(world.vessels)) {
    const raw = byVessel.get(vessel.id);
    const notices = raw ? sortNotices(raw, ut) : [];
    const first = notices[0];
    const severity = first ? noticeSeverity(first, ut) : 'nominal';
    let nextUt = Infinity;
    for (const n of notices) nextUt = Math.min(nextUt, n.ut ?? ut);
    rows.push({
      vessel,
      notices,
      severity,
      lead: SEVERITY_RANK[severity] >= SEVERITY_RANK.caution ? first : undefined,
      nextUt,
    });
  }
  return rows.sort(compareRows);
}

const isUrgent = (r: FleetRow): boolean => r.lead !== undefined;

function matches(r: FleetRow, tokens: string[], bodyName: (id: string) => string): boolean {
  if (tokens.length === 0) return true;
  const v = r.vessel;
  const hay = `${v.name} ${v.kind} ${v.situation} ${bodyName(v.body)} ${v.mission ?? ''}`.toLowerCase();
  return tokens.every((t) => hay.includes(t));
}

export interface Filtered {
  rows: FleetRow[];
  /** Counts after search and the debris switch, before scope: the numbers
   *  on the scope tabs, so they say what each tab would show. */
  counts: Record<Scope, number>;
  /** Debris matching the search, whether shown or not. */
  debris: number;
}

/** Search is words, all of which must appear in the vessel's name, kind,
 *  situation, body or mission. "relay duna" is the Duna relays. */
export function filterRows(rows: FleetRow[], q: FleetQuery, bodies: Body[] = []): Filtered {
  const names = new Map(bodies.map((b) => [b.id, b.name]));
  const bodyName = (id: string): string => names.get(id) ?? id;
  const tokens = q.search.toLowerCase().split(/\s+/).filter(Boolean);
  const counts: Record<Scope, number> = { attention: 0, scheduled: 0, all: 0 };
  let debris = 0;
  const out: FleetRow[] = [];
  for (const r of rows) {
    if (!matches(r, tokens, bodyName)) continue;
    if (r.vessel.kind === 'Debris') {
      debris++;
      // Debris that is about to do something to the player is not hidden.
      if (!q.debris && !isUrgent(r)) continue;
    }
    counts.all++;
    if (r.notices.length > 0) counts.scheduled++;
    if (isUrgent(r)) counts.attention++;
    if (q.scope === 'attention' && !isUrgent(r)) continue;
    if (q.scope === 'scheduled' && r.notices.length === 0) continue;
    out.push(r);
  }
  return { rows: out, counts, debris };
}

function emptyGroup(id: string, title: string, depth: number): FleetGroup {
  return { id, title, depth, urgent: [], scheduled: [], quiet: [], total: 0, warning: 0, caution: 0, notices: [] };
}

function add(g: FleetGroup, r: FleetRow): void {
  g.total++;
  if (r.severity === 'warning') g.warning++;
  else if (r.severity === 'caution') g.caution++;
  if (isUrgent(r)) g.urgent.push(r);
  else if (r.notices.length > 0) g.scheduled.push(r);
  else g.quiet.push(r);
  for (const n of r.notices) g.notices.push(n);
}

/**
 * Bodies in the order the list shows them: the home body and its moons
 * first, then every other body in the order the catalogue gives (outward
 * from the sun), each followed by its moons, and the sun itself last.
 * The order is fixed: a group never moves because something in it became
 * urgent, so the player learns where Duna is.
 */
export function bodyOrder(bodies: Body[]): { body: Body; depth: number }[] {
  const sun = bodies.find((b) => b.parent === '');
  const planets = bodies.filter((b) => sun && b.parent === sun.id);
  planets.sort((a, b) => Number(!!b.home) - Number(!!a.home));
  const out: { body: Body; depth: number }[] = [];
  for (const p of planets) {
    out.push({ body: p, depth: 0 });
    for (const m of bodies) if (m.parent === p.id) out.push({ body: m, depth: 1 });
  }
  if (sun) out.push({ body: sun, depth: 0 });
  return out;
}

/** Rows arrive sorted; groups keep that order within themselves. Empty
 *  groups are not returned. */
export function groupRows(rows: FleetRow[], by: GroupBy, bodies: Body[] = []): FleetGroup[] {
  if (by === 'none') {
    const g = emptyGroup('', '', 0);
    for (const r of rows) add(g, r);
    return g.total > 0 ? [g] : [];
  }
  const groups = new Map<string, FleetGroup>();
  const order: string[] = [];
  if (by === 'body') {
    for (const { body, depth } of bodyOrder(bodies)) {
      groups.set(body.id, emptyGroup(body.id, body.parent === '' ? `${body.name} orbit` : body.name, depth));
      order.push(body.id);
    }
  }
  for (const r of rows) {
    const key = by === 'body' ? r.vessel.body : (r.vessel.mission ?? '');
    let g = groups.get(key);
    if (!g) {
      g = emptyGroup(key, key || (by === 'mission' ? 'No mission' : 'Unknown'), 0);
      groups.set(key, g);
      order.push(key);
    }
    add(g, r);
  }
  let list = order.map((k) => groups.get(k)!).filter((g) => g.total > 0);
  if (by === 'mission') {
    // Missions have no natural order: alphabetical, unassigned last.
    list = list.sort((a, b) => Number(a.id === '') - Number(b.id === '') || a.title.localeCompare(b.title));
  }
  // A moon listed without its planet stands at the left margin.
  if (by === 'body') {
    const shown = new Set(list.map((g) => g.id));
    const parent = new Map(bodies.map((b) => [b.id, b.parent]));
    for (const g of list) if (g.depth === 1 && !shown.has(parent.get(g.id) ?? '')) g.depth = 0;
  }
  return list;
}

/** Vessels in warning, and in caution but not warning. */
export function fleetCounts(rows: FleetRow[]): { total: number; warning: number; caution: number } {
  let warning = 0;
  let caution = 0;
  for (const r of rows) {
    if (r.severity === 'warning') warning++;
    else if (r.severity === 'caution') caution++;
  }
  return { total: rows.length, warning, caution };
}
