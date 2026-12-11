// One set of number and time formats for the whole UI.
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

/** One unit, for tiles and axis labels: "42s", "4m", "2h", "3d", "1y". */
export function fmtEtaShort(seconds: number): string {
  if (!Number.isFinite(seconds)) return '—';
  const s = Math.max(0, Math.floor(seconds));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < DAY_S) return `${Math.floor(s / 3600)}h`;
  if (s < YEAR_S) return `${Math.floor(s / DAY_S)}d`;
  return `${Math.floor(s / YEAR_S)}y`;
}

/** Universal time as the Kerbin calendar: "Y3 D112 4:07:31". */
export function fmtUtClock(ut: number): { date: string; time: string } {
  if (!Number.isFinite(ut) || ut < 0) return { date: 'Y– D–', time: '–:––:––' };
  const t = Math.floor(ut);
  const year = Math.floor(t / YEAR_S) + 1;
  const day = Math.floor((t % YEAR_S) / DAY_S) + 1;
  const h = Math.floor((t % DAY_S) / 3600);
  const m = Math.floor((t % 3600) / 60);
  return { date: `Y${year} D${day}`, time: `${h}:${p2(m)}:${p2(t % 60)}` };
}

/** Mission elapsed time: "T+ 0:12:44", "T+ 3d 2:10:05". */
export function fmtMet(seconds: number): string {
  if (!Number.isFinite(seconds)) return 'T+ –:––:––';
  const sign = seconds < 0 ? 'T−' : 'T+';
  const t = Math.floor(Math.abs(seconds));
  const d = Math.floor(t / DAY_S);
  const h = Math.floor((t % DAY_S) / 3600);
  const m = Math.floor((t % 3600) / 60);
  const hms = `${h}:${p2(m)}:${p2(t % 60)}`;
  return d > 0 ? `${sign} ${d}d ${hms}` : `${sign} ${hms}`;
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

/** A signed rate: "+6.20", "−18.4". A true minus sign, never a hyphen. */
export function fmtSigned(q: Quantity): string {
  if (q.text === '—' || /^[-]?0(\.0+)?$/.test(q.text)) return q.text.replace('-', '');
  return q.text.startsWith('-') ? '−' + q.text.slice(1) : '+' + q.text;
}

/** Altitude or distance in metres: "84.1 km", "11.4 Mm", "2.30 Gm". */
export function fmtDistance(m: number): Quantity {
  if (!Number.isFinite(m)) return { text: '—', unit: 'km' };
  const a = Math.abs(m);
  // A periapsis under the surface is negative: a true minus, like rates.
  const sign = m < 0 ? '−' : '';
  if (a >= 1e9) return { text: sign + digits(a / 1e9), unit: 'Gm' };
  if (a >= 1e6) return { text: sign + digits(a / 1e6), unit: 'Mm' };
  if (a >= 1e3) return { text: sign + digits(a / 1e3), unit: 'km' };
  return { text: sign + a.toFixed(0), unit: 'm' };
}

export function fmtPercent(fraction: number): string {
  if (!Number.isFinite(fraction)) return '—';
  return `${Math.round(Math.max(0, Math.min(1, fraction)) * 100)}%`;
}

/**
 * A rate of change of a stored quantity. Joules per second are watts.
 * Anything else picks the time base that keeps two or three digits:
 * per second, per hour, or per (Kerbin) day.
 */
export function fmtRate(perSecond: number, unit: string): Quantity {
  if (!Number.isFinite(perSecond)) return { text: '—', unit };
  if (unit === 'J') {
    const q = fmtQty(perSecond, 'W');
    return { text: fmtSigned(q), unit: q.unit };
  }
  const a = Math.abs(perSecond);
  if (a === 0) return { text: '0', unit: `${unit}/s` };
  const [mult, base] = a >= 0.1 ? [1, 's'] : a * 3600 >= 0.1 ? [3600, 'h'] : [DAY_S, 'd'];
  const q = fmtQty(perSecond * mult, unit);
  return { text: fmtSigned(q), unit: `${q.unit}/${base}` };
}
