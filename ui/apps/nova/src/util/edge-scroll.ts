// How far a scrolling parent moves, per frame, under a drag held near its
// top or bottom edge: nothing beyond EDGE_PX from the edge, rising
// linearly to EDGE_MAX_STEP at the edge and past it. A parent too short
// for two edge bands does not scroll.

export const EDGE_PX = 40;
export const EDGE_MAX_STEP = 14;

export function edgeScrollSpeed(y: number, top: number, bottom: number): number {
  if (bottom - top < 2 * EDGE_PX) return 0;
  const ramp = (into: number): number => Math.round(EDGE_MAX_STEP * Math.min(1, Math.max(0, (EDGE_PX - into) / EDGE_PX)));
  if (y < top + EDGE_PX) return -ramp(y - top);
  if (y > bottom - EDGE_PX) return ramp(bottom - y);
  return 0;
}
