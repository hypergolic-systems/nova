// How a seat is named and marked wherever the UI shows one: the editor's
// Seats popup, the Launch dialog's Crew tab and the rack's Crew section
// (crew seats design §2, §3, §7). Pure.

/** A seat's console, as the server names it; '' a plain seat. */
export type SeatConsole = '' | 'flight' | 'engineering' | 'remote';

/** The titles every seat's combo box offers; any other text is taken too. */
export const SEAT_PRESETS = ['Pilot', 'Engineer', 'Scientist', 'Passenger'] as const;

/** The console as the wire says it, or a plain seat for anything else. */
export function seatConsole(s: string): SeatConsole {
  return s === 'flight' || s === 'engineering' || s === 'remote' ? s : '';
}

/** A seat's title as the player reads it: untitled is "Passenger". */
export function seatTitle(title: string): string {
  return title.trim() === '' ? 'Passenger' : title;
}

/** What is stored for a title typed or chosen: trimmed, and "Passenger"
 *  (any case) is no title, as the server stores it. */
export function storedTitle(text: string): string {
  const t = text.trim();
  return t.toLowerCase() === 'passenger' ? '' : t;
}

/** The console's mark: ◉ flight controls, ⚙ engineering, ⇄ remote, · none. */
export function consoleMark(c: string): string {
  switch (seatConsole(c)) {
    case 'flight': return '◉';
    case 'engineering': return '⚙';
    case 'remote': return '⇄';
    default: return '·';
  }
}

/** The console in words. */
export function consoleLabel(c: string): string {
  switch (seatConsole(c)) {
    case 'flight': return 'Flight controls';
    case 'engineering': return 'Engineering console';
    case 'remote': return 'Remote console';
    default: return 'No console';
  }
}

/** A trait's letter, as the crew's pills show it. */
export function traitGlyph(t: string): string {
  switch (t) {
    case 'Pilot': return 'P';
    case 'Engineer': return 'E';
    case 'Scientist': return 'S';
    case 'Tourist': return 'T';
    default: return '?';
  }
}

// ---- The rack's Crew section (crew seats design §7) -------------------------

export interface SeatKerbal {
  name: string;
  trait: string;
  veteran: boolean;
}

/** One seat as the rack draws it. */
export interface SeatRow {
  /** As the player reads it: untitled is "Passenger". */
  title: string;
  console: SeatConsole;
  /** Absent for an empty seat. */
  kerbal?: SeatKerbal;
}

/** A crewed part and its seats. */
export interface SeatGroup {
  key: string;
  partTitle: string;
  seats: SeatRow[];
}

/** What the rack reads of VESSEL_CREW's parts. */
export interface CrewPartView {
  part: number;
  seats: { title: string; console: string; kerbal?: { name: string; trait: string; veteran: boolean } }[];
}

/** Every part with seats, in part order, each seat in seat order, empty
 *  seats included; parts titled from `titles` (by id). */
export function seatGroups(parts: readonly CrewPartView[], titles: ReadonlyMap<number, string>): SeatGroup[] {
  return parts
    .filter((p) => p.seats.length > 0)
    .map((p) => ({
      key: String(p.part),
      partTitle: titles.get(p.part) ?? 'Crew cabin',
      seats: p.seats.map((s) => ({
        title: seatTitle(s.title),
        console: seatConsole(s.console),
        kerbal: s.kerbal ? { name: s.kerbal.name, trait: s.kerbal.trait || 'Tourist', veteran: s.kerbal.veteran } : undefined,
      })),
    }));
}
