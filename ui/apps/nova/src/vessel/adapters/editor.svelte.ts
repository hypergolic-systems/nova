// THE EDITOR ADAPTER. The craft being built, as the vessel view in design
// mode, from nova-server's craft document alone (EDITOR_CRAFT, CATALOG,
// CRAFT_FILES): its name and part count, whether it can be launched, its
// propulsion (tanks at their starting amounts, engines at rated thrust and
// specific impulse, the craft's mass), its power budget from rated figures
// (POW-28), staging with each stage's delta-v and thrust-to-weight
// (STAGE-29), and the craft bar.
//
// Nothing here reads the old mod's topics (`NovaPart`, `NovaEditorShipStructure`,
// `NovaPartInfo`): nothing serves them under the new client. What the
// document does not describe yet is named as unserved, so its absence is
// not read as "none" (`EDITOR_UNSERVED`); specs/ui-design.md §20 lists what
// each piece waits for.

import { useStageOps } from '@dragonglass/telemetry/svelte';
import { onDestroy } from 'svelte';
import type { CraftFilesModel } from '../../craft/model';
import { useEditorCraft, type EditorCraft } from '../../staging/editor.svelte';
import type { VesselViewModel } from '../view-model';
import { editorModel } from './editor-model';

export { editorModel };

export interface EditorModelRef {
  readonly current: VesselViewModel;
  readonly files: CraftFilesModel;
  /** The document and its models, for what the editor's HUD draws beside
   *  the view (the part menu). */
  readonly craft: EditorCraft;
}

export function useEditorCraftModel(focusPartId: () => string | null): EditorModelRef {
  // Part ids are the server's, which are also KSP's (D18): Dragonglass
  // lights the same parts in the scene.
  const stageOps = useStageOps();
  onDestroy(() => stageOps.setHighlightParts([]));
  const highlight = (ids: string[]): void => stageOps.setHighlightParts(ids);
  const craft = useEditorCraft({ highlight: (ids) => highlight(ids.map(String)) });
  const model = $derived.by(() => {
    const focus = Number(focusPartId());
    return editorModel(craft, Number.isFinite(focus) && focus > 0 ? focus : null, highlight);
  });
  return {
    get current() {
      return model;
    },
    files: craft.files,
    craft,
  };
}
