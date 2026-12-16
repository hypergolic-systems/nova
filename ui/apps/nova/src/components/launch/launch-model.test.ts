// The Launch dialog's rules, pure (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md §5, §6):
// which crafts it offers, and what it says of a slot's checks. The checks
// themselves are the server's (LaunchSlot); this only words them.

import { describe, expect, it } from 'vitest';
import type { CraftFileEntry } from '../../staging/model';
import { crewChoices, crewGroups, crewRows, dimLabel, dimUnit, draftWithCrew, draftWithName, draftWithPayload, payloadChoices, slotRows, vehicleChoices, vehicleStages, warnings, type SeatView, type SetupView, type SlotView } from './launch-model';

const file = (name: string, payloadSlots: number, adapters: number, adapterDiameter = 0, loadedMass = 1000): CraftFileEntry => ({
  name, parts: 5, stages: 2, dryMass: 500, loadedMass, description: '', savedAt: 0, payloadSlots, adapters, adapterDiameter,
});

const FILES: CraftFileEntry[] = [
  file('Kerbal X', 1, 0),
  file('Mun Lander II', 0, 1, 2.5, 4600),
  file('Two Adapters', 0, 2),
  file('Lander With Slot', 1, 1, 1.25),
  file('Plain Rocket', 0, 0),
  file('Probe', 0, 1, 1.25, 800),
];

const clean: SlotView = {
  slot: 0, position: 'top', diameter: 2.5, length: 6, ratingKg: 4200, craft: 'Mun Lander II',
  massKg: 4100, outside: [], adapterDiameter: 2.5, interfaceMismatch: false, nodeDiameter: 2.5,
};

describe('the crafts the dialog offers', () => {
  it('offers only payload crafts for a slot: exactly one adapter and no payload slot', () => {
    expect(payloadChoices(FILES, { ...clean, craft: '' }).map((c) => c.name)).toEqual(['Mun Lander II', 'Probe']);
  });

  it('keeps the slot\'s choice in the list when it is no longer a payload craft file, marked as missing', () => {
    const choices = payloadChoices(FILES, { ...clean, craft: 'Gone' });
    expect(choices.map((c) => c.name)).toEqual(['Mun Lander II', 'Probe', 'Gone']);
    expect(choices.at(-1)!.missing).toBe(true);
    expect(choices[0].missing).toBe(false);
  });

  it('offers every craft file as the vehicle: any craft can be launched alone', () => {
    expect(vehicleChoices(FILES).map((c) => c.name)).toEqual(FILES.map((f) => f.name));
  });
});

describe('a slot\'s warnings', () => {
  it('words each of the server\'s checks', () => {
    const slot: SlotView = {
      ...clean,
      massKg: 4600,
      ratingKg: 4200,
      outside: [{ part: 'FL-T400', metres: 0.3125 }],
      adapterDiameter: 1.25,
      interfaceMismatch: true,
    };
    expect(warnings(slot)).toEqual([
      "4.6 t: 0.4 t over this payload's mass",
      'FL-T400 sticks out 0.31 m',
      'Adapter Ø 1.25 m on a 2.5 m node',
    ]);
  });

  it('says nothing of a slot that passes every check', () => {
    expect(warnings(clean)).toEqual([]);
  });

  it('says nothing of a slot with no craft', () => {
    expect(warnings({ ...clean, craft: '', massKg: 0, adapterDiameter: 0 })).toEqual([]);
  });

  it('names the node the server says the Payload is on, not the Payload\'s own diameter', () => {
    // PAY-17, interface: a 2.5 m Payload on a 1.25 m decoupler, a 2.5 m adapter.
    expect(warnings({ ...clean, diameter: 2.5, adapterDiameter: 2.5, nodeDiameter: 1.25, interfaceMismatch: true })).toEqual(['Adapter Ø 2.5 m on a 1.25 m node']);
    expect(warnings({ ...clean, adapterDiameter: 1.25, nodeDiameter: 5, interfaceMismatch: true })).toEqual(['Adapter Ø 1.25 m on a 5.0 m node']);
  });
});

describe('the rows of the Payloads tab', () => {
  it('labels each slot by its position and its contract, counting from one', () => {
    const setup: SetupView = { slots: [clean, { ...clean, slot: 1, position: 'side', diameter: 1.25, length: 2, ratingKg: 800, craft: '' }], stages: [], mass: 0, seats: [], available: [] };
    const rows = slotRows(setup);
    expect(rows.map((r) => r.label)).toEqual(['Payload 1', 'Payload 2']);
    expect(rows.map((r) => r.contract)).toEqual(['top, Ø 2.5 m × 6.0 m, ≤ 4.2 t', 'side, Ø 1.25 m × 2.0 m, ≤ 0.8 t']);
    expect(rows[0].warnings).toEqual([]);
  });
});

describe('the Vehicle tab\'s figures', () => {
  it('are the server\'s stages, as the staging stack writes them, last-fired first as the stack lists them', () => {
    const setup: SetupView = {
      slots: [],
      stages: [{ preview: { deltaV: 1234.4, twr: 1.456 } }, { preview: { deltaV: 0, twr: 0 } }, { preview: undefined }],
      mass: 12_345,
      seats: [],
      available: [],
    };
    expect(vehicleStages(setup)).toEqual([
      { stage: 2, deltaV: '1,234', twr: '1.46' },
      { stage: 1, deltaV: '—', twr: '—' },
      { stage: 0, deltaV: '—', twr: '—' },
    ]);
  });
});

describe('a draft changed by the player', () => {
  const draft = { launcher: 'Kerbal X', payloads: ['Mun Lander II'], name: '' };
  it('puts a craft in one slot and keeps the others', () => {
    expect(draftWithPayload(draft, 2, 'Probe')).toEqual({ launcher: 'Kerbal X', payloads: ['Mun Lander II', '', 'Probe'], name: '' });
    expect(draftWithPayload(draft, 0, '')).toEqual({ launcher: 'Kerbal X', payloads: [''], name: '' });
    expect(draft.payloads).toEqual(['Mun Lander II']);
  });
  it('names the mission', () => {
    expect(draftWithName(draft, 'Mun One')).toEqual({ ...draft, name: 'Mun One' });
  });
});

// The Crew tab (crew seats design §3): one row per seat in the server's
// order, a picker per seat of the kerbals no other seat holds, and a pick
// that moves a kerbal rather than putting them in two seats.
describe('the Crew tab', () => {
  const seat = (slot: number, part: number, seatIx: number, title: string, console: string, kerbal: string, payload = '', partTitle = 'Mk1-3 Command Pod'): SeatView =>
    ({ slot, part, seat: seatIx, partTitle, payload, title, console, kerbal, warnings: [] });
  const crewSetup: SetupView = {
    slots: [], stages: [], mass: 0,
    seats: [
      seat(0, 3, 0, 'Pilot', 'flight', 'Jebediah Kerman'),
      seat(0, 3, 1, 'Engineer', 'engineering', 'Bill Kerman'),
      seat(1, 2, 0, 'Pilot', 'flight', 'Valentina Kerman', 'Mun Lander II', 'Mk2 Lander Can'),
      seat(0, 3, 2, '', '', ''),
    ],
    available: [
      { name: 'Jebediah Kerman', trait: 'Pilot', veteran: true },
      { name: 'Bill Kerman', trait: 'Engineer', veteran: true },
      { name: 'Bob Kerman', trait: 'Scientist', veteran: true },
      { name: 'Valentina Kerman', trait: 'Pilot', veteran: true },
    ],
  };

  it('crewRows shows untitled seats as Passenger', () => {
    const rows = crewRows(crewSetup);
    expect(rows.map((r) => r.title)).toEqual(['Pilot', 'Engineer', 'Pilot', 'Passenger']);
    expect(rows.map((r) => r.console)).toEqual(['flight', 'engineering', 'flight', '']);
    expect(rows[2]).toMatchObject({ slot: 1, part: 2, seat: 0, payload: 'Mun Lander II', partTitle: 'Mk2 Lander Can', kerbal: 'Valentina Kerman' });
  });

  it('groups the rows under their parts, a payload\'s named with it', () => {
    expect(crewGroups(crewRows(crewSetup)).map((g) => [g.heading, g.rows.length])).toEqual([
      ['Mk1-3 Command Pod', 2],
      ['Mun Lander II · Mk2 Lander Can', 1],
      ['Mk1-3 Command Pod', 1],
    ]);
  });

  it('crewChoices hides kerbals picked elsewhere', () => {
    const rows = crewRows(crewSetup);
    // The engineer's seat: empty first, then Bill (its own) and Bob, who
    // sits nowhere; Jebediah and Valentina are in other seats.
    expect(crewChoices(crewSetup, rows[1]).map((c) => c.name)).toEqual(['', 'Bill Kerman', 'Bob Kerman']);
    expect(crewChoices(crewSetup, rows[3]).map((c) => c.name)).toEqual(['', 'Bob Kerman']);
    expect(crewChoices(crewSetup, rows[3])[1]).toMatchObject({ trait: 'Scientist' });
  });

  it('draftWithCrew moves a kerbal instead of duplicating', () => {
    const draft = { launcher: 'Kerbal X', payloads: ['Mun Lander II'], name: '' };
    const rows = crewRows(crewSetup);
    // Valentina into the passenger seat: her lander seat is emptied.
    const next = draftWithCrew(draft, crewSetup, rows[3], 'Valentina Kerman');
    expect(next.setCrew).toBe(true);
    expect(next.crew).toEqual([
      { slot: 0, part: 3, seat: 0, kerbal: 'Jebediah Kerman' },
      { slot: 0, part: 3, seat: 1, kerbal: 'Bill Kerman' },
      { slot: 1, part: 2, seat: 0, kerbal: '' },
      { slot: 0, part: 3, seat: 2, kerbal: 'Valentina Kerman' },
    ]);
    expect(next).toMatchObject(draft);
    // Emptying a seat sends every row, that one empty.
    expect(draftWithCrew(draft, crewSetup, rows[0], '').crew!.map((p) => p.kerbal)).toEqual(['', 'Bill Kerman', 'Valentina Kerman', '']);
  });
});

describe('a shape\'s dimensions', () => {
  it('take their unit and label from the key', () => {
    expect([dimLabel('diameter_m'), dimUnit('diameter_m')]).toEqual(['Diameter', 'm']);
    expect([dimLabel('mass_kg'), dimUnit('mass_kg')]).toEqual(['Mass', 'kg']);
    // A fraction is of another dimension: a taper's length of the part's
    // length, its end's diameter of the part's diameter.
    expect([dimLabel('top_taper_fraction'), dimUnit('top_taper_fraction')]).toEqual(['Top taper', '× length']);
    expect([dimLabel('bottom_taper_end_fraction'), dimUnit('bottom_taper_end_fraction')]).toEqual(['Bottom taper end', '× Ø']);
  });
});
