// Invariants of the fleet list and of the warp-stop rule, over the
// fixture programmes.

import { describe, expect, it } from 'vitest';
import { buildFixture } from './fixtures';
import { DEFAULT_QUERY, buildRows, compareRows, filterRows, groupRows } from './fleet';
import { DEFAULT_STOP_RULES, SEVERITY_RANK, attentionUt, decodeVesselPointer, nextStop, noticeSeverity } from './model';
import { keyStores, tilesFor } from './summary';

const worlds = (['programme', 'quiet', 'urgent', 'many'] as const).map((n) => [n, buildFixture(n).world] as const);

describe('fleet rows', () => {
  it.each(worlds)('%s: one row per vessel, sorted most urgent first', (_n, w) => {
    const rows = buildRows(w, w.ut0);
    expect(rows.length).toBe(Object.keys(w.vessels).length);
    for (let i = 1; i < rows.length; i++) expect(compareRows(rows[i - 1], rows[i])).toBeLessThanOrEqual(0);
  });

  it.each(worlds)('%s: grouping loses and duplicates nothing', (_n, w) => {
    const rows = filterRows(buildRows(w, w.ut0), { ...DEFAULT_QUERY, debris: true }, w.bodies).rows;
    for (const by of ['body', 'mission', 'none'] as const) {
      const groups = groupRows(rows, by, w.bodies);
      const ids = groups.flatMap((g) => [...g.urgent, ...g.scheduled, ...g.quiet].map((r) => r.vessel.id));
      expect(ids.length).toBe(rows.length);
      expect(new Set(ids).size).toBe(rows.length);
      for (const g of groups) {
        expect(g.total).toBe(g.urgent.length + g.scheduled.length + g.quiet.length);
        // A row is urgent exactly when it has a caution or warning.
        for (const r of g.urgent) expect(SEVERITY_RANK[r.severity]).toBeGreaterThanOrEqual(SEVERITY_RANK.caution);
        for (const r of [...g.scheduled, ...g.quiet]) expect(SEVERITY_RANK[r.severity]).toBeLessThan(SEVERITY_RANK.caution);
      }
    }
  });

  it.each(worlds)('%s: a filter never hides a caution or warning that matches the search', (_n, w) => {
    const rows = buildRows(w, w.ut0);
    const urgent = rows.filter((r) => r.lead).length;
    for (const scope of ['attention', 'scheduled', 'all'] as const) {
      const f = filterRows(rows, { ...DEFAULT_QUERY, scope }, w.bodies);
      expect(f.rows.filter((r) => r.lead).length).toBe(urgent);
      expect(f.counts.attention).toBe(urgent);
    }
  });

  it('search words must all match', () => {
    const w = buildFixture('many').world;
    const f = filterRows(buildRows(w, w.ut0), { ...DEFAULT_QUERY, search: 'relay duna' }, w.bodies);
    expect(f.rows.length).toBeGreaterThan(0);
    for (const r of f.rows) {
      const hay = `${r.vessel.name} ${r.vessel.kind} ${r.vessel.situation} ${r.vessel.body} ${r.vessel.mission}`.toLowerCase();
      expect(hay).toContain('relay');
      expect(hay).toContain('duna');
    }
  });
});

describe('warp stops', () => {
  it.each(worlds)('%s: warping from stop to stop never passes an escalation unannounced', (_n, w) => {
    // Walk the stops. Between one stop and the next, no notice may become
    // a warning, and with the default rules none may become a caution.
    let ut = w.ut0;
    for (let i = 0; i < 500; i++) {
      const stop = nextStop(w.notices, ut, DEFAULT_STOP_RULES);
      if (!stop) break;
      expect(stop.ut).toBeGreaterThan(ut);
      const justBefore = stop.ut - 1e-3;
      for (const n of w.notices) {
        const was = SEVERITY_RANK[noticeSeverity(n, ut)];
        const now = SEVERITY_RANK[noticeSeverity(n, Math.max(ut, justBefore))];
        if (n.ut !== null && n.ut > ut) expect(now, `${n.id} escalated before the stop`).toBeLessThanOrEqual(Math.max(was, SEVERITY_RANK.advisory));
      }
      ut = stop.ut;
    }
  });

  it('an alarm stops warp whatever the rules', () => {
    const rules = { caution: false, plan: false, advisory: false };
    const n = { id: 'a', vesselId: 'v', subsystem: 'prp' as const, title: 't', kind: 'plan' as const, ut: 1000, stopLead: 60 };
    expect(attentionUt(n, 0, rules)).toBeNull();
    expect(attentionUt({ ...n, alarm: true }, 0, rules)).toEqual({ ut: 940, why: 'alarm' });
    expect(attentionUt({ ...n, alarm: true }, 950, rules)).toBeNull();
  });
});

describe('vessel card data', () => {
  it.each(worlds)('%s: key stores are a subset, flagged stores first, and the count adds up', (_n, w) => {
    for (const v of Object.values(w.vessels)) {
      const notices = w.notices.filter((n) => n.vesselId === v.id);
      const all = Object.values(v.subsystems).flatMap((s) => s?.stores ?? []);
      const key = keyStores(v, notices, w.ut0, 4);
      expect(key.stores.length + key.more).toBe(all.length);
      expect(key.stores.length).toBeLessThanOrEqual(4);
      // A store a caution or warning points at is never among the left out.
      const flagged = notices.filter((n) => n.ref && SEVERITY_RANK[noticeSeverity(n, w.ut0)] >= SEVERITY_RANK.caution).map((n) => n.ref);
      const shown = new Set(key.stores.map((s) => s.id));
      for (const ref of flagged.slice(0, 4)) if (all.some((s) => s.id === ref)) expect(shown.has(ref!)).toBe(true);
      // A tile is lit exactly when its subsystem has a caution or warning.
      const tiles = tilesFor(v, notices, w.ut0);
      for (const [id, t] of Object.entries(tiles)) {
        const worst = Math.max(0, ...notices.filter((n) => n.subsystem === id).map((n) => SEVERITY_RANK[noticeSeverity(n, w.ut0)]));
        expect(t.severity !== 'nominal').toBe(t.present && worst >= SEVERITY_RANK.caution);
      }
    }
  });
});

describe('NovaVesselPointer wire', () => {
  it('decodes a hover, a selection and keep-outs', () => {
    const p = decodeVesselPointer([[4021, 1, 4, 300, 228, 46], 77, [[0, 64, 236, 1010]]]);
    expect(p.hovered).toEqual({ vesselId: '4021', source: 'list', anchor: { x: 4, y: 300, w: 228, h: 46 } });
    expect(p.selectedId).toBe('77');
    expect(p.keepOut).toEqual([{ x: 0, y: 64, w: 236, h: 1010 }]);
  });
  it('a bare cursor position becomes a rectangle around it', () => {
    const p = decodeVesselPointer([[9, 0, 1000, 500, 0, 0], 0, []]);
    expect(p.hovered?.anchor).toEqual({ x: 976, y: 484, w: 48, h: 32 });
    expect(p.selectedId).toBe('');
  });
  it('nothing hovered', () => {
    expect(decodeVesselPointer([null, 0, []])).toEqual({ hovered: null, selectedId: '', keepOut: [] });
  });
});
