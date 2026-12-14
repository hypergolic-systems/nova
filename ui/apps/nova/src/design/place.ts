// Where a card goes. A pure function of rectangles, so it can be tested
// and so the answer for a given hover never changes: the card is placed
// once, when the hover starts, and stays there.
//
// Rules, in order:
//   1. Never over the thing hovered (its anchor, which for a map icon
//      includes the stock caption beside it).
//   2. Never over a stock widget (the keep-out rectangles the mod sends).
//   3. Fully on screen.
//   4. Beside the anchor, on the side with room: for a list row, to the
//      right of the list with its top on the row's top; for a map icon,
//      right, then left, then below, then above, then the diagonals.
// If no position satisfies 1 to 3 the one that covers least is used; the
// anchor counts for more than a widget.

import type { Rect } from './model';

export interface Size {
  w: number;
  h: number;
}

const GAP = 12;
const MARGIN = 8;

function overlap(a: Rect, b: Rect): number {
  const w = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
  const h = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
  return w > 0 && h > 0 ? w * h : 0;
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(Math.max(lo, hi), v));
}

function fit(x: number, y: number, card: Size, view: Size): Rect {
  return {
    x: Math.round(clamp(x, MARGIN, view.w - card.w - MARGIN)),
    y: Math.round(clamp(y, MARGIN, view.h - card.h - MARGIN)),
    w: card.w,
    h: card.h,
  };
}

function cost(r: Rect, anchor: Rect | null, keepOut: Rect[]): number {
  let c = anchor ? overlap(r, anchor) * 8 : 0;
  for (const k of keepOut) c += overlap(r, k);
  return c;
}

function best(candidates: Rect[], anchor: Rect | null, keepOut: Rect[]): Rect {
  let pick = candidates[0];
  let least = Infinity;
  for (const c of candidates) {
    const k = cost(c, anchor, keepOut);
    if (k === 0) return c;
    if (k < least) {
      least = k;
      pick = c;
    }
  }
  return pick;
}

/** A card for something hovered at `anchor`. */
export function placeBeside(
  anchor: Rect,
  source: 'map' | 'list',
  card: Size,
  view: Size,
  keepOut: Rect[],
): Rect {
  const right = anchor.x + anchor.w + GAP;
  const left = anchor.x - GAP - card.w;
  const top = anchor.y - (source === 'list' ? 0 : 8);
  const centred = anchor.x + anchor.w / 2 - card.w / 2;
  const candidates: Rect[] = [];
  if (source === 'list') {
    // Clear of the whole list, not just the row: the widest keep-out the
    // row sits in decides where "beside" is.
    let edge = right;
    for (const k of keepOut) if (overlap(k, anchor) > 0) edge = Math.max(edge, k.x + k.w + GAP);
    candidates.push(fit(edge, top, card, view));
    let ledge = left;
    for (const k of keepOut) if (overlap(k, anchor) > 0) ledge = Math.min(ledge, k.x - GAP - card.w);
    candidates.push(fit(ledge, top, card, view));
  }
  candidates.push(
    fit(right, top, card, view),
    fit(left, top, card, view),
    fit(centred, anchor.y + anchor.h + GAP, card, view),
    fit(centred, anchor.y - GAP - card.h, card, view),
    // Beside, but slid up: for an icon low on the screen over a widget.
    fit(right, anchor.y + anchor.h - card.h, card, view),
    fit(left, anchor.y + anchor.h - card.h, card, view),
    // Diagonals: for an icon in a corner, where a widget owns both the
    // side and the row.
    fit(left, anchor.y + anchor.h + GAP, card, view),
    fit(right, anchor.y + anchor.h + GAP, card, view),
    fit(left, anchor.y - GAP - card.h, card, view),
    fit(right, anchor.y - GAP - card.h, card, view),
  );
  if (source === 'map') {
    // An icon lying under a panel that takes no pointer (the summary
    // docked in the flight map) can still be hovered, and then every
    // place beside the icon is over that panel. Go beside the panel.
    for (const k of keepOut) {
      if (overlap(k, anchor) === 0) continue;
      candidates.push(
        fit(k.x - GAP - card.w, top, card, view),
        fit(k.x + k.w + GAP, top, card, view),
        fit(centred, k.y + k.h + GAP, card, view),
        fit(centred, k.y - GAP - card.h, card, view),
      );
    }
  }
  return best(candidates, anchor, keepOut);
}

/** The fixed slot for the selected vessel's card: a corner or edge that
 *  no stock widget is using, tried in a fixed order so it does not move
 *  from one selection to the next. */
export function placeDocked(card: Size, view: Size, keepOut: Rect[]): Rect {
  const r = view.w - card.w - MARGIN;
  const b = view.h - card.h - MARGIN;
  const cx = (view.w - card.w) / 2;
  const candidates = [
    fit(r, 96, card, view),
    fit(r, (view.h - card.h) / 2, card, view),
    fit(r, b, card, view),
  ];
  // Beside a panel that owns the right edge (the flight rack), before
  // giving the edge up altogether.
  for (const k of keepOut) {
    // "Owns the right edge" allows for the panel's own margin, which
    // grows with the UI scale.
    if (k.x + k.w < view.w - 4 * MARGIN || k.w <= 96) continue;
    const x = k.x - GAP - card.w;
    candidates.push(fit(x, Math.max(MARGIN, k.y), card, view), fit(x, (view.h - card.h) / 2, card, view), fit(x, b, card, view));
  }
  candidates.push(fit(cx, b, card, view), fit(cx, MARGIN, card, view), fit(r, MARGIN, card, view));
  return best(candidates, null, keepOut);
}

/** Where the selected vessel's full view docks, and how tall it may be. */
export interface Slot {
  x: number;
  y: number;
  w: number;
  maxH: number;
}

/** Below the application launcher even when the mod has not reported it. */
const DOCK_TOP = 96;
/** A widget this narrow on the right edge is stepped beside, not under. */
const NARROW = 96;

/**
 * The fixed slot for the selected vessel's full view: a column on the
 * right edge, clear of every stock widget. It depends on the screen and
 * on stock's widgets only, never on the vessel, so the view does not move
 * from one selection to the next and may grow and scroll inside it.
 *
 * Two columns are tried: flush with the right edge, and stepped left of
 * a narrow widget on that edge (the KnowledgeBase tabs). The one with the
 * taller free span wins; the edge wins a tie.
 */
export function placeDockSlot(width: number, view: Size, keepOut: Rect[], minH = 240): Slot {
  const flush = Math.max(MARGIN, view.w - width - MARGIN);
  const columns = [flush];
  for (const k of keepOut) {
    if (k.w > 0 && k.w <= NARROW && k.x + k.w >= view.w - MARGIN) columns.push(Math.max(MARGIN, k.x - GAP - width));
  }
  let pick: Slot | null = null;
  for (const x of columns) {
    const blocks = keepOut
      .filter((k) => k.w > 0 && k.h > 0 && k.x < x + width && k.x + k.w > x)
      .map((k) => [k.y - GAP, k.y + k.h + GAP] as const)
      .sort((a, b) => a[0] - b[0]);
    let top = DOCK_TOP;
    const spans: [number, number][] = [];
    for (const [a, b] of blocks) {
      if (a > top) spans.push([top, a]);
      top = Math.max(top, b);
    }
    if (view.h - MARGIN > top) spans.push([top, view.h - MARGIN]);
    for (const [a, b] of spans) {
      if (!pick || b - a > pick.maxH) pick = { x: Math.round(x), y: Math.round(a), w: width, maxH: Math.floor(b - a) };
    }
  }
  // Nowhere clear and tall enough (a tiny window): the top of the edge,
  // whatever it covers. The view scrolls inside what there is.
  if (!pick || pick.maxH < minH) {
    return { x: Math.round(flush), y: DOCK_TOP, w: width, maxH: Math.max(minH, view.h - DOCK_TOP - MARGIN) };
  }
  return pick;
}
