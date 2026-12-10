// Invariants of card placement: whatever the anchor, the card is on
// screen, clear of the thing hovered and clear of stock's widgets
// whenever a position with those properties exists among the sides it
// tries; and the same hover always gives the same position.

import { describe, expect, it } from 'vitest';
import type { Rect } from './model';
import { placeBeside, placeDocked } from './place';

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
