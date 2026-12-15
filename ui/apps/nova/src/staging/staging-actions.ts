// Copied from Dragonglass ui/packages/instruments/src/flight/staging-actions.ts at cd6764e; Nova's own from here on.
// Menu-item builders for the staging stack's right-click menus.
//
// Pure functions — no Svelte, no DOM. Each item is a StagingIntent the
// stack hands to its ops; an item that would change nothing (`intentFor`
// says null) is offered disabled, and nothing the server is known to
// refuse is offered at all.
//
// Terminology. Stages are in firing order: index 0 fires first and is
// drawn at the bottom. "Move up" means toward the top of the stack: a
// stage that fires later.

import type { MenuItem } from '@dragonglass/instruments';
import { intentFor, type Carried, type DropTarget } from './drop';
import type { StageRow, StagingIntent } from './model';
import type { PartRenderItem } from './stage-render';

function item(label: string, intent: StagingIntent | null, act: (i: StagingIntent) => void): MenuItem {
  return { label, disabled: !intent, onSelect: () => intent && act(intent) };
}

/**
 * Menu for a right-click on a part icon in a stage (`stage`: its id) or in
 * the parts not staged (`stage` 0). `design`: the editor, where a part can
 * be taken out of staging; in flight a part out of staging could not be
 * found again.
 */
export function buildPartMenu(
  it: PartRenderItem,
  stage: number,
  stages: readonly StageRow[],
  act: (i: StagingIntent) => void,
  toggleUngroup: (key: string) => void,
  isUngrouped: (key: string) => boolean,
  design: boolean,
): MenuItem[] {
  const carried: Carried = { kind: 'parts', key: it.group.key, parts: it.group.parts, from: stage };
  const want = (t: DropTarget) => intentFor(carried, t, stages);
  const i = stages.findIndex((s) => s.id === stage);
  const items: MenuItem[] = [];
  if (i >= 0) {
    const up = stages[i + 1];
    const down = stages[i - 1];
    items.push(
      item('Move up', up ? want({ kind: 'stage', stage: up.id }) : null, act),
      item('Move down', down ? want({ kind: 'stage', stage: down.id }) : null, act),
      item('Move to new stage above', want({ kind: 'gap', at: i + 1 }), act),
      item('Move to new stage below', want({ kind: 'gap', at: i }), act),
    );
    if (design) items.push(item('Remove from staging', want({ kind: 'unstaged' }), act));
  } else {
    items.push(item('Stage it: a new stage that fires last', want({ kind: 'gap', at: stages.length }), act));
  }

  // Ungroup / Regroup: a way of looking, not a change to the craft.
  if (it.groupKey !== null) {
    const key = it.groupKey;
    if (isUngrouped(key)) items.push({ label: 'Regroup', onSelect: () => toggleUngroup(key) });
    else if (it.count > 1) items.push({ label: `Ungroup ×${it.count}`, onSelect: () => toggleUngroup(key) });
  }
  return items;
}

/** Menu for a right-click on a stage card's body. */
export function buildStageMenu(stage: StageRow, act: (i: StagingIntent) => void): MenuItem[] {
  const removable = stage.partCount === 0 && !stage.looseParts;
  return [
    item('Add stage above', { kind: 'add-stage', at: stage.index + 1 }, act),
    item('Add stage below', { kind: 'add-stage', at: stage.index }, act),
    item('Remove stage', removable ? { kind: 'remove-stage', stage: stage.id } : null, act),
  ];
}
