// How fast a scrolling parent moves under a drag held near its edge.
import { describe, expect, it } from 'vitest';
import { edgeScrollSpeed } from './edge-scroll';

describe('edgeScrollSpeed', () => {
  it('is still away from the edges, and fastest at and past them', () => {
    expect(edgeScrollSpeed(200, 0, 400)).toBe(0);
    expect(edgeScrollSpeed(0, 0, 400)).toBe(-14);
    expect(edgeScrollSpeed(-30, 0, 400)).toBe(-14);
    expect(edgeScrollSpeed(400, 0, 400)).toBe(14);
    expect(edgeScrollSpeed(420, 0, 400)).toBe(14);
  });
  it('rises linearly across the edge band', () => {
    expect(edgeScrollSpeed(20, 0, 400)).toBe(-7);
    expect(edgeScrollSpeed(380, 0, 400)).toBe(7);
    expect(edgeScrollSpeed(40, 0, 400)).toBe(0);
  });
  it('does not scroll a parent too short to have two edge bands', () => {
    expect(edgeScrollSpeed(0, 0, 60)).toBe(0);
  });
});
