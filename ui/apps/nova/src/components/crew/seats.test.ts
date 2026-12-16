// How seats are named and marked (crew seats design §2, §7), and the
// rack's Crew rows from VESSEL_CREW.

import { describe, expect, it } from 'vitest';
import { consoleMark, seatGroups, seatTitle, storedTitle } from './seats';

describe('a seat\'s title', () => {
  it('reads an untitled seat as Passenger, and stores Passenger as no title', () => {
    expect(seatTitle('')).toBe('Passenger');
    expect(seatTitle('Commander')).toBe('Commander');
    expect(storedTitle(' passenger ')).toBe('');
    expect(storedTitle(' Commander ')).toBe('Commander');
  });

  it('marks each console', () => {
    expect(['flight', 'engineering', 'remote', '', 'other'].map(consoleMark)).toEqual(['◉', '⚙', '⇄', '·', '·']);
  });
});

describe('the rack\'s Crew rows', () => {
  it('lists every seat of every part with seats, empty ones included, titled by the part', () => {
    const groups = seatGroups(
      [
        { part: 4, seats: [] },
        {
          part: 7,
          seats: [
            { title: 'Pilot', console: 'flight', kerbal: { name: 'Jebediah Kerman', trait: 'Pilot', veteran: true } },
            { title: 'Engineer', console: 'engineering' },
            { title: '', console: '', kerbal: { name: 'Bob Kerman', trait: '', veteran: false } },
          ],
        },
      ],
      new Map([[7, 'Mk1-3 Command Pod']]),
    );
    expect(groups).toEqual([
      {
        key: '7',
        partTitle: 'Mk1-3 Command Pod',
        seats: [
          { title: 'Pilot', console: 'flight', kerbal: { name: 'Jebediah Kerman', trait: 'Pilot', veteran: true } },
          { title: 'Engineer', console: 'engineering', kerbal: undefined },
          { title: 'Passenger', console: '', kerbal: { name: 'Bob Kerman', trait: 'Tourist', veteran: false } },
        ],
      },
    ]);
  });
});
