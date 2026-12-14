// How a resource is written and tinted in the loadout editor.
//
// The code is the app's own where it has one (LH₂, with its subscript, as
// every other row of the vessel view writes it), otherwise the catalogue's
// abbreviation, otherwise the name. The hue is for the split bar alone:
// a composition diagram, the one place where telling resources apart by
// colour is the point (specs/ui-design.md §4).

import type { CatalogDoc } from '../../loadout/model';
import { resourceMeta } from '../resource/resource-codes';

const NEUTRAL_HUE = resourceMeta('\u0000').color;

export function resourceCode(name: string, catalog: CatalogDoc | undefined): string {
  const meta = resourceMeta(name);
  // A resource the app has no entry for gets the neutral hue and a code
  // made up from its name: the catalogue's abbreviation is better.
  if (meta.color !== NEUTRAL_HUE) return meta.code;
  return catalog?.resources.find((r) => r.name === name)?.abbreviation || meta.code;
}

export function resourceHue(name: string): string {
  return resourceMeta(name).color;
}

/** What an insulation tier is called: the catalogue's names. Without the
 *  catalogue a tier is only its number. */
export function tierName(tier: number, catalog: CatalogDoc | undefined): { short: string; long: string } {
  const t = catalog?.tiers.find((x) => x.tier === tier);
  return { short: t?.abbreviation || `T${tier}`, long: t?.name || `Tier ${tier}` };
}

/** "350 kg", "1.39 t". */
export function fmtMass(kg: number): string {
  if (kg >= 1000) return `${(kg / 1000).toPrecision(3)} t`;
  return `${Number(kg.toPrecision(3))} kg`;
}

/** Litres to a tenth, without a trailing ".0". */
export function fmtLitres(litres: number): string {
  return String(Math.round(litres * 10) / 10);
}

/** A fraction of capacity lost per hour, as a percentage to two figures:
 *  "1.8%", "0.043%", "0%". */
export function fmtLoss(fractionPerHour: number): string {
  if (fractionPerHour <= 0) return '0%';
  return `${Number((fractionPerHour * 100).toPrecision(2))}%`;
}

/** A fraction of capacity lost a day (86 400 s), as the old editor wrote
 *  it: three decimals, so 3.000, 0.300 and 0.030 %/d line up. */
export function fmtPerDay(fractionPerDay: number): string {
  return `${(fractionPerDay * 100).toFixed(3)} %/d`;
}

/** Watts: one decimal under 100, whole above. */
export function fmtWatts(w: number): string {
  return Math.abs(w) < 100 ? w.toFixed(1) : w.toFixed(0);
}
