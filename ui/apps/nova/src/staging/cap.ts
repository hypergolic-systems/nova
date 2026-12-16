// The flight stack's cap (STAGE-64): the stage that fires next and at most
// `cap - 1` after it, unless the player has opened the stack to every
// stage. The next stage is never among the hidden ones.

import type { StageRow } from './model';

export interface Capped {
  /** The stages drawn, in firing order. */
  shown: StageRow[];
  /** How many are not drawn. */
  hidden: number;
  /** Opened, with more than the cap to show: it can be closed again. */
  collapsible: boolean;
}

export function capStages(stages: readonly StageRow[], next: number | undefined, cap: number, expanded: boolean): Capped {
  const at = stages.findIndex((s) => s.id === next);
  const start = at < 0 ? 0 : at;
  const shown = expanded ? [...stages] : stages.slice(start, start + cap);
  return { shown, hidden: stages.length - shown.length, collapsible: expanded && stages.length - start > cap };
}
