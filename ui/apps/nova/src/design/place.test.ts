// Invariants of card placement: whatever the anchor, the card is on
// screen, clear of the thing hovered and clear of stock's widgets
// whenever a position with those properties exists among the sides it
// tries; and the same hover always gives the same position.

import { describe, expect, it } from 'vitest';
import type { Rect } from './model';
import { placeBeside, placeDockSlot, placeDocked } from './place';

const VIEW = { w: 1920, h: 1080 };
const CARD = { w: 360, h: 320 };
// The stock tracking station, roughly: list, clock, launcher, tabs, buttons.
const STOCK: Rect[] = [
  { x: 0, y: 64, w: 236, h: 1010 },
  { x: 0, y: 0, w: 246, h: 56 },
  { x: 1790, y: 0, w: 130, h: 42 },
  { x: 1882, y: 250, w: 38, h: 120 },
  { x: 1704, y: 1006, w: 216, h: 74 },
];

const hit = (a: Rect, b: Rect): boolean =>
  a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
const inside = (r: Rect): boolean => r.x >= 0 && r.y >= 0 && r.x + r.w <= VIEW.w && r.y + r.h <= VIEW.h;

describe('placeBeside', () => {
  it('map icon anywhere in the open map: on screen, off the anchor, off stock', () => {
    for (let x = 250; x <= 1860; x += 35) {
      for (let y = 10; y <= 1040; y += 35) {
        const anchor: Rect = { x, y, w: 110, h: 30 };
        if (STOCK.some((k) => hit(k, anchor))) continue;
        const r = placeBeside(anchor, 'map', CARD, VIEW, STOCK);
        expect(inside(r), `inside at ${x},${y}`).toBe(true);
        expect(hit(r, anchor), `covers anchor at ${x},${y}`).toBe(false);
        expect(STOCK.some((k) => hit(k, r)), `covers stock at ${x},${y}`).toBe(false);
      }
    }
  });

  it('list row at any height: right of the whole list, never over it', () => {
    for (let y = 100; y <= 1020; y += 23) {
      const row: Rect = { x: 4, y, w: 228, h: 46 };
      const r = placeBeside(row, 'list', CARD, VIEW, STOCK);
      expect(inside(r)).toBe(true);
      expect(r.x).toBeGreaterThanOrEqual(236);
      expect(STOCK.some((k) => hit(k, r))).toBe(false);
    }
  });

  it('list rows share one column, so sweeping the list moves the card only vertically', () => {
    const xs = new Set<number>();
    for (let y = 100; y <= 700; y += 48) xs.add(placeBeside({ x: 4, y, w: 228, h: 46 }, 'list', CARD, VIEW, STOCK).x);
    expect(xs.size).toBe(1);
  });

  it('is a function of its arguments', () => {
    const a: Rect = { x: 1700, y: 900, w: 90, h: 30 };
    expect(placeBeside(a, 'map', CARD, VIEW, STOCK)).toEqual(placeBeside(a, 'map', CARD, VIEW, STOCK));
  });

  it('with nowhere clear, stays on screen and prefers covering a widget to covering the anchor', () => {
    const wall: Rect[] = [{ x: 0, y: 0, w: 1920, h: 1080 }];
    const anchor: Rect = { x: 900, y: 500, w: 60, h: 30 };
    const r = placeBeside(anchor, 'map', CARD, VIEW, wall);
    expect(inside(r)).toBe(true);
    expect(hit(r, anchor)).toBe(false);
  });
});

describe('placeDocked', () => {
  it('finds a slot clear of stock for cards of any plausible height', () => {
    for (let h = 120; h <= 420; h += 20) {
      const r = placeDocked({ w: 360, h }, VIEW, STOCK);
      expect(inside(r)).toBe(true);
      expect(STOCK.some((k) => hit(k, r)), `height ${h}`).toBe(false);
    }
  });
});

describe('placeDocked beside the flight rack', () => {
  it('sits beside a tall rack, not over it and not over the middle of the screen', () => {
    const rack: Rect = { x: 1510, y: 44, w: 402, h: 1000 };
    const r = placeDocked({ w: 404, h: 440 }, VIEW, [rack]);
    expect(hit(r, rack)).toBe(false);
    expect(inside(r)).toBe(true);
    expect(r.x + r.w).toBeLessThanOrEqual(rack.x);
    expect(r.x).toBeGreaterThan(VIEW.w / 2);
  });

  it('uses the edge under a short rack when there is room', () => {
    const rack: Rect = { x: 1510, y: 44, w: 402, h: 300 };
    const r = placeDocked({ w: 404, h: 440 }, VIEW, [rack]);
    expect(hit(r, rack)).toBe(false);
    expect(r.x + r.w).toBeGreaterThan(VIEW.w - 20);
  });

  it('sits beside the rack at a UI scale that widens the rack\'s own margin', () => {
    // At 1.5x the rack ends 12 px short of the screen edge, not 8.
    const rack: Rect = { x: 1307, y: 65, w: 601, h: 1000 };
    const r = placeDocked({ w: 600, h: 660 }, VIEW, [rack]);
    expect(hit(r, rack)).toBe(false);
    expect(r.x + r.w).toBeLessThanOrEqual(rack.x);
    expect(r.x + r.w).toBeGreaterThan(rack.x - 40);
  });
});

describe('placeBeside under a panel that takes no pointer', () => {
  it('a map icon under the docked summary: the glance goes beside the summary, not over it', () => {
    const rack: Rect = { x: 1510, y: 44, w: 402, h: 1000 };
    const summary: Rect = { x: 1098, y: 44, w: 400, h: 440 };
    for (let x = 1100; x <= 1370; x += 30) {
      for (let y = 50; y <= 440; y += 30) {
        const anchor: Rect = { x, y, w: 120, h: 30 };
        const r = placeBeside(anchor, 'map', { w: 400, h: 260 }, VIEW, [rack, summary]);
        expect(inside(r), `inside at ${x},${y}`).toBe(true);
        expect(hit(r, summary), `covers the summary at ${x},${y}`).toBe(false);
        expect(hit(r, rack), `covers the rack at ${x},${y}`).toBe(false);
      }
    }
  });
});

describe('placeDockSlot', () => {
  const W = 400;
  const column = (s: { x: number; y: number; w: number; maxH: number }): Rect => ({ x: s.x, y: s.y, w: s.w, h: s.maxH });

  it('is a column on the right, on screen, clear of every stock widget', () => {
    const s = placeDockSlot(W, VIEW, STOCK);
    expect(inside(column(s))).toBe(true);
    expect(STOCK.some((k) => hit(k, column(s)))).toBe(false);
    expect(s.x + s.w).toBeGreaterThan(VIEW.w - 120);
  });

  it('steps beside a narrow widget on the edge to gain height', () => {
    // Flush right, the tabs at y 250 cut the column in two; beside them
    // it runs from the launcher to the action buttons.
    const s = placeDockSlot(W, VIEW, STOCK);
    expect(s.x + s.w).toBeLessThanOrEqual(1882);
    expect(s.maxH).toBeGreaterThan(800);
  });

  it('does not depend on what is shown: the same screen gives the same slot', () => {
    expect(placeDockSlot(W, VIEW, STOCK)).toEqual(placeDockSlot(W, VIEW, [...STOCK].reverse()));
  });

  it('with nothing reported, hugs the edge below where the launcher is', () => {
    const s = placeDockSlot(W, VIEW, []);
    expect(s).toMatchObject({ x: VIEW.w - W - 8, y: 96 });
    expect(s.y + s.maxH).toBe(VIEW.h - 8);
  });

  it('shrinks under a panel that opens in its column, and stays clear of it', () => {
    // A KnowledgeBase panel opened beside the tabs.
    const panel: Rect = { x: 1560, y: 250, w: 322, h: 400 };
    const s = placeDockSlot(W, VIEW, [...STOCK, panel]);
    expect(hit(panel, column(s))).toBe(false);
    expect(STOCK.some((k) => hit(k, column(s)))).toBe(false);
    expect(s.maxH).toBeGreaterThanOrEqual(240);
  });

  it('on a window too small for any clear span, still gives a usable column', () => {
    const tiny = { w: 640, h: 360 };
    const s = placeDockSlot(W, tiny, [{ x: 0, y: 0, w: 640, h: 360 }]);
    expect(s.maxH).toBeGreaterThanOrEqual(240);
    expect(s.x).toBeGreaterThanOrEqual(8);
  });

  it('scales: a wider view at a larger UI scale is still clear', () => {
    const view = { w: 2560, h: 1440 };
    const stock = STOCK.map((k) => ({ x: (k.x * 2560) / 1920, y: (k.y * 1440) / 1080, w: (k.w * 2560) / 1920, h: (k.h * 1440) / 1080 }));
    const s = placeDockSlot(540, view, stock);
    expect(stock.some((k) => hit(k, column(s)))).toBe(false);
    expect(s.x + s.w).toBeLessThanOrEqual(view.w);
  });
});
