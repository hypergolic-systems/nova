// How a resource is written and tinted in the loadout editor.
//
// The code is the app's own where it has one (LH₂, with its subscript, as
// every other row of the vessel view writes it), otherwise the catalogue's
// abbreviation, otherwise the name. The hue is for the split bar alone:
// a composition diagram, the one place where telling resources apart by
// colour is the point (docs/ui-design.md §4).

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

/** Insulation tiers by InsulationTier, as the rest of the view names them.
 *  (The catalogue numbers tiers and does not name them yet.) */
export const TIER_NAMES: { short: string; long: string }[] = [
  { short: 'MLI', long: 'Multi-layer insulation' },
  { short: 'HVY', long: 'Heavy multi-layer insulation' },
  { short: 'BAC', long: 'Broad-area cooling' },
  { short: 'ZBO', long: 'Zero boil-off' },
];

/** "350 kg", "1.39 t". */
export function fmtMass(kg: number): string {
  if (kg >= 1000) return `${(kg / 1000).toPrecision(3)} t`;
  return `${Number(kg.toPrecision(3))} kg`;
}

/** Litres to a tenth, without a trailing ".0". */
export function fmtLitres(litres: number): string {
  return String(Math.round(litres * 10) / 10);
}
