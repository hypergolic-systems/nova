// Copied from Dragonglass ui/packages/instruments/src/flight/stage-render.ts at cd6764e; Nova's own from here on.
// Given a stage's groups (staging/build.ts) and the set of groups the
// player has "Ungrouped" in the UI, produce the icons for that stage.
//
// Three cases per input StageGroup:
//
//   1. Singleton (one part). One icon, count 1, no symmetry machinery.
//
//   2. Consolidated group (several parts, the group's key NOT in the
//      ungrouped set). One icon carrying the `×N` badge; moves take the
//      whole group.
//
//   3. Expanded group (several parts, its key IS in the ungrouped set).
//      One icon per part (`splitGroup`), each count 1, each moved alone,
//      all sharing the group's key so Regroup on any collapses the set.

import { splitGroup } from './build';
import type { StageGroup, StagePartKind } from './model';

/** The colour family of an icon (StagingIcon's tints). */
export type IconKind = 'engine' | 'decoupler' | 'other';

/** A single icon in a stage card, with what its menu and drag need. */
export interface PartRenderItem {
  /** The parts the icon stands for, its title and kind. */
  readonly group: StageGroup;
  /** The key in the ungroup set for the symmetry group this icon belongs
   *  to; null for a part alone. */
  readonly groupKey: string | null;
  /** The consolidated "×N" icon of a group (moves take all of it). */
  readonly isConsolidated: boolean;
  /** Multiplicity for the badge. */
  readonly count: number;
}

export function expandStageGroups(groups: readonly StageGroup[], ungrouped: ReadonlySet<string>): PartRenderItem[] {
  const out: PartRenderItem[] = [];
  for (const g of groups) {
    if (g.parts.length === 1) {
      out.push({ group: g, groupKey: null, isConsolidated: false, count: 1 });
    } else if (!ungrouped.has(g.key)) {
      out.push({ group: g, groupKey: g.key, isConsolidated: true, count: g.parts.length });
    } else {
      for (const one of splitGroup(g)) out.push({ group: one, groupKey: g.key, isConsolidated: false, count: 1 });
    }
  }
  return out;
}

/** KSP's `DefaultIcons` name StagingIcon draws for a kind of part. */
export function iconName(kind: StagePartKind): string {
  switch (kind) {
    case 'engine':
    case 'engine-decoupler':
      return 'LIQUID_ENGINE';
    case 'solid-motor':
      return 'SOLID_BOOSTER';
    case 'decoupler':
      return 'DECOUPLER_VERT';
    case 'other':
      return '';
  }
}

export function iconKind(kind: StagePartKind): IconKind {
  return kind === 'decoupler' ? 'decoupler' : kind === 'other' ? 'other' : 'engine';
}

/** What an icon stands for (its accessible name), by title:
 *  "RT-10 Solid Booster ×4", "TT-38K Radial Decoupler ×3 of 4",
 *  "LV-T45 Engine 1 of 4". */
export function itemLabel(item: PartRenderItem): string {
  const g = item.group;
  const of = g.of > 1 ? (g.parts.length === 1 ? ` 1 of ${g.of}` : g.parts.length === g.of ? ` ×${g.parts.length}` : ` ×${g.parts.length} of ${g.of}`) : g.parts.length > 1 ? ` ×${g.parts.length}` : '';
  return `${g.title}${of}`;
}

/** Its tooltip: the label, and for a solid motor what that means. */
export function itemTitle(item: PartRenderItem): string {
  return item.group.kind === 'solid-motor' ? `${itemLabel(item)}: once lit it burns to empty, whatever the throttle` : itemLabel(item);
}
