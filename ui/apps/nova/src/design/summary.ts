// What a vessel summary says at a glance, computed once for every place
// that shows it: the rack's tiles and the hover card's tiles are the same
// seven answers, and the card's stores are the rack's stores, fewer.

import {
  SEVERITY_RANK,
  SUBSYSTEMS,
  effectiveRate,
  noticeDue,
  noticeSeverity,
  sampleRamp,
  timeToBound,
  type Notice,
  type OrbitSummary,
  type Severity,
  type Store,
  type SubsystemId,
  type VesselSummary,
} from './model';
import { fmtDistance, fmtEtaShort } from '../ui/format';

export interface Tile {
  /** Absent: the vessel has no such subsystem. */
  present: boolean;
  value: string;
  severity: Severity;
}

/** Worst caution or warning; advisories never light anything. */
export function worstSeverity(list: Notice[], ut: number): Severity {
  let w: Severity = 'nominal';
  for (const n of list) {
    const s = noticeSeverity(n, ut);
    if (SEVERITY_RANK[s] >= SEVERITY_RANK.caution && SEVERITY_RANK[s] > SEVERITY_RANK[w]) w = s;
  }
  return w;
}

/** The seven tiles. A lit tile shows how long there is; an unlit one its
 *  usual figure. */
export function tilesFor(vessel: VesselSummary | undefined, notices: Notice[], ut: number): Record<SubsystemId, Tile> {
  const out = {} as Record<SubsystemId, Tile>;
  for (const id of SUBSYSTEMS) {
    const sub = vessel?.subsystems[id];
    if (!sub) {
      out[id] = { present: false, value: '', severity: 'nominal' };
      continue;
    }
    const list = notices.filter((n) => n.subsystem === id);
    const sev = worstSeverity(list, ut);
    const first = sev === 'nominal' ? undefined : list.find((n) => noticeSeverity(n, ut) === sev);
    const value = first ? (noticeDue(first, ut) ? 'NOW' : fmtEtaShort(first.ut! - ut)) : sub.tile(ut, sub);
    out[id] = { present: true, value, severity: sev };
  }
  return out;
}

/** Severity of one store row: the worst notice that points at it. */
export function storeSeverity(store: Store, notices: Notice[], ut: number): Severity {
  return worstSeverity(notices.filter((n) => n.ref === store.id), ut);
}

/** Seconds until the store reaches what the player cares about first:
 *  the reserve line if one is set above the floor, else the bound it is
 *  heading for. Null when steady. */
export function storeEta(s: Store, ut: number): number | null {
  const r = effectiveRate(s.amount, ut);
  if (s.hazard && r <= 0) return null;
  if (s.reserve !== undefined && r < 0) {
    const level = sampleRamp(s.amount, ut);
    const line = s.reserve * s.amount.max;
    if (level > line) return (level - line) / -r;
  }
  return timeToBound(s.amount, ut);
}

/**
 * The stores worth a line when there is room for only a few, and how
 * many were left out. Order: flagged by a notice, then running out or
 * filling toward a hazard soonest, then the rest by how empty they are.
 * A store that is filling, or full and steady, comes last: nobody needs
 * to be told a battery is charging.
 */
export function keyStores(
  vessel: VesselSummary,
  notices: Notice[],
  ut: number,
  limit: number,
): { stores: Store[]; more: number } {
  interface Scored { s: Store; flagged: number; eta: number; fill: number }
  const all: Scored[] = [];
  for (const id of SUBSYSTEMS) {
    for (const s of vessel.subsystems[id]?.stores ?? []) {
      const rate = effectiveRate(s.amount, ut);
      const towardTrouble = s.hazard ? rate > 0 : rate < 0;
      const fraction = s.amount.max > 0 ? sampleRamp(s.amount, ut) / s.amount.max : 0;
      all.push({
        s,
        flagged: SEVERITY_RANK[storeSeverity(s, notices, ut)],
        eta: towardTrouble ? (storeEta(s, ut) ?? Infinity) : Infinity,
        fill: s.hazard ? 1 - fraction : fraction,
      });
    }
  }
  all.sort((a, b) => b.flagged - a.flagged || a.eta - b.eta || a.fill - b.fill);
  return { stores: all.slice(0, limit).map((x) => x.s), more: Math.max(0, all.length - limit) };
}

/** "248 × 252 km  i 0.4°": periapsis by apoapsis, one unit, or nothing
 *  for a vessel on the ground. */
export function orbitLine(o: OrbitSummary): string {
  if (o.ap === null || o.pe === null) return '';
  const ap = fmtDistance(o.ap);
  const pe = fmtDistance(o.pe);
  const size = ap.unit === pe.unit ? `${pe.text} × ${ap.text} ${ap.unit}` : `${pe.text} ${pe.unit} × ${ap.text} ${ap.unit}`;
  return o.inclination === null ? size : `${size}  i ${o.inclination.toFixed(1)}°`;
}
