// Formats the restored views share that util/units.ts does not have: a
// duration in the Kerbin calendar, a quantity on an SI prefix, a mass.
//
// Durations use the Kerbin calendar (6-hour day, 426-day year), the same
// one the UT clock uses. A duration never shows more than two units:
// the second unit is where the precision a player can act on runs out.

export const DAY_S = 21_600;
export const YEAR_S = 426 * DAY_S;

const p2 = (n: number): string => (n < 10 ? '0' + n : String(n));

/** "42s", "4m 12s", "2h 04m", "3d 2h", "1y 204d". */
export function fmtEta(seconds: number): string {
  if (!Number.isFinite(seconds)) return '—';
  const s = Math.max(0, Math.floor(seconds));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m ${p2(s % 60)}s`;
  if (s < DAY_S) return `${Math.floor(s / 3600)}h ${p2(Math.floor((s % 3600) / 60))}m`;
  if (s < YEAR_S) return `${Math.floor(s / DAY_S)}d ${Math.floor((s % DAY_S) / 3600)}h`;
  return `${Math.floor(s / YEAR_S)}y ${Math.floor((s % YEAR_S) / DAY_S)}d`;
}

export interface Quantity {
  /** Digits, three significant figures where the magnitude allows. */
  text: string;
  /** SI prefix plus base unit: "kW", "MJ", "L". */
  unit: string;
}

const PREFIXES: [number, string][] = [
  [1e9, 'G'],
  [1e6, 'M'],
  [1e3, 'k'],
];

function digits(v: number): string {
  const a = Math.abs(v);
  if (a >= 100) return v.toFixed(0);
  if (a >= 10) return v.toFixed(1);
  return v.toFixed(2);
}

/**
 * A quantity scaled to an SI prefix. `reference` picks the prefix (pass a
 * capacity so amount and capacity share one unit); it defaults to the
 * value itself.
 */
export function fmtQty(value: number, unit: string, reference?: number): Quantity {
  if (!Number.isFinite(value)) return { text: '—', unit };
  // A temperature takes no prefix: nobody reads 1.47 kK.
  if (unit === 'K' || unit === '°C') return { text: Math.abs(value) >= 100 ? value.toFixed(0) : digits(value), unit };
  const ref = Math.abs(reference ?? value);
  // Mass has its own ladder: a thousand kilograms is a tonne, not a "kkg".
  if (unit === 'kg') return ref >= 1000 ? { text: digits(value / 1000), unit: 't' } : { text: digits(value), unit };
  for (const [div, letter] of PREFIXES) {
    if (ref >= div) return { text: digits(value / div), unit: letter + unit };
  }
  if (ref < 0.005) return { text: '0', unit };
  return { text: digits(value), unit };
}

/** "350 kg", "1.39 t". */
export function fmtMass(kg: number): string {
  if (kg >= 1000) return `${(kg / 1000).toPrecision(3)} t`;
  return `${Number(kg.toPrecision(3))} kg`;
}
