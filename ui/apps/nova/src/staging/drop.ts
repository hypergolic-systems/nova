// Where something carried in the staging stack can be put down, and what
// putting it there asks of the server. Pure: the pointer and the keyboard
// both go through here, so they cannot disagree.
//
// Positions are indices into the firing order (0 fires first). A `gap` at
// index i is the place between stage i-1 and stage i: a part dropped there
// makes a new stage at i; a stage dropped there moves to it.

import type { StageRow, StagingIntent } from './model';

export type Carried =
  /** A group of parts, and the stage they are in now (0: none). */
  | { kind: 'parts'; key: string; parts: number[]; from: number }
  | { kind: 'stage'; key: string; stage: number };

export type DropTarget =
  | { kind: 'stage'; stage: number }
  | { kind: 'gap'; at: number }
  | { kind: 'unstaged' };

type Stages = readonly (Pick<StageRow, 'id' | 'partCount'> & { looseParts?: number })[];

export function targetKey(t: DropTarget): string {
  return t.kind === 'stage' ? `stage:${t.stage}` : t.kind === 'gap' ? `gap:${t.at}` : 'unstaged';
}

/** What dropping `carried` on `target` asks for; null if it would change
 *  nothing (the target is where it already is). */
export function intentFor(carried: Carried, target: DropTarget, stages: Stages): StagingIntent | null {
  if (carried.kind === 'stage') {
    if (target.kind !== 'gap') return null;
    const from = stages.findIndex((s) => s.id === carried.stage);
    if (from < 0 || target.at === from || target.at === from + 1) return null;
    return { kind: 'move-stage', stage: carried.stage, to: target.at > from ? target.at - 1 : target.at };
  }
  const parts = carried.parts;
  switch (target.kind) {
    case 'stage':
      if (target.stage === carried.from) return null;
      return { kind: 'move-parts', parts, to: { stage: target.stage } };
    case 'unstaged':
      if (carried.from === 0) return null;
      return { kind: 'move-parts', parts, to: { unstaged: true } };
    case 'gap': {
      // The only parts of their stage, dropped beside it: the server would
      // remove the old stage and leave the new one in its place. (Not so
      // if detached parts hold the old stage: it stays, and the new one
      // is a change.)
      const from = stages.findIndex((s) => s.id === carried.from);
      const alone = from >= 0 && stages[from].partCount === parts.length && !stages[from].looseParts;
      if (alone && (target.at === from || target.at === from + 1)) return null;
      return { kind: 'move-parts', parts, to: { newStageAt: target.at } };
    }
  }
}

/** Every place of the stack from the top of the drawing to the bottom.
 *  The stack is drawn like the rocket: the first stage to fire is at the
 *  bottom, so the top is the end of the firing order. */
export function placesTopDown(stages: Stages): DropTarget[] {
  const out: DropTarget[] = [{ kind: 'gap', at: stages.length }];
  for (let i = stages.length - 1; i >= 0; i--) {
    out.push({ kind: 'stage', stage: stages[i].id }, { kind: 'gap', at: i });
  }
  out.push({ kind: 'unstaged' });
  return out;
}

/** Where `carried` is now, as a place. */
function origin(carried: Carried): DropTarget {
  if (carried.kind === 'stage') return { kind: 'stage', stage: carried.stage };
  return carried.from === 0 ? { kind: 'unstaged' } : { kind: 'stage', stage: carried.from };
}

/**
 * The next place that would change something, moving `step` (-1 up the
 * drawing, +1 down) from `current`, or from where the thing is now.
 * Null when there is none that way.
 */
export function nextTarget(carried: Carried, current: DropTarget | null, step: -1 | 1, stages: Stages): DropTarget | null {
  const places = placesTopDown(stages);
  const at = targetKey(current ?? origin(carried));
  let i = places.findIndex((p) => targetKey(p) === at);
  if (i < 0) return null;
  for (i += step; i >= 0 && i < places.length; i += step) {
    if (intentFor(carried, places[i], stages)) return places[i];
  }
  return null;
}

/** The target under a pointer, from the rows' rectangles (top-down, as
 *  drawn). `y` and the rectangles share one coordinate space. */
export interface RowBox {
  target: DropTarget & { kind: 'stage' | 'unstaged' };
  top: number;
  bottom: number;
}

export function targetAt(carried: Carried, y: number, rows: readonly RowBox[], stages: Stages): DropTarget | null {
  const stageRows = rows.filter((r) => r.target.kind === 'stage');
  const indexOf = (r: RowBox): number => stages.findIndex((s) => r.target.kind === 'stage' && s.id === r.target.stage);
  let hit: DropTarget | null = null;
  const unstaged = rows.find((r) => r.target.kind === 'unstaged');
  if (unstaged && y >= unstaged.top) hit = { kind: 'unstaged' };
  else if (stageRows.length === 0) hit = { kind: 'gap', at: 0 };
  // Above the top row: just after it. The rows drawn may be some of the
  // stages only (the flight stack's cap, STAGE-64): the hidden ones above
  // are not reached by pointing past the top.
  else if (y < stageRows[0].top) hit = { kind: 'gap', at: indexOf(stageRows[0]) + 1 };
  else {
    for (const r of stageRows) {
      const i = indexOf(r);
      if (i < 0 || y > r.bottom) continue;
      const h = r.bottom - r.top;
      // A stage carried goes between rows: the nearer edge. A part goes
      // into the row, or between rows when held near an edge.
      const edge = carried.kind === 'stage' ? h / 2 : Math.min(7, h / 4);
      if (y < r.top + edge) hit = { kind: 'gap', at: i + 1 };
      else if (y > r.bottom - edge) hit = { kind: 'gap', at: i };
      else hit = { kind: 'stage', stage: stages[i].id };
      break;
    }
    // Below the last stage row and above any unstaged block: just before it.
    hit ??= { kind: 'gap', at: Math.max(0, indexOf(stageRows[stageRows.length - 1])) };
  }
  return hit && intentFor(carried, hit, stages) ? hit : null;
}
