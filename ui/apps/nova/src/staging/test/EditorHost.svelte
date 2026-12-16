<script lang="ts">
  // Test host: the staging stack (design, wide, as in the rack), the editor toolbar (with its
  // craft dialogs) and the editor rack's Tanks section (the old TanksView)
  // on the page's topic client, with the craft's launch state beside them.
  import EditorToolbar from '../../components/editor/EditorToolbar.svelte';
  import EditorToolsBar from '../../components/editor/EditorToolsBar.svelte';
  import { useEditorActions } from '../../components/editor/editor-actions.svelte';
  import TanksView from '../../components/editor/TanksView.svelte';
  import StagingStack from '../../components/staging/StagingStack.svelte';
  import { useEditorCraft } from '../editor.svelte';
  import { stagingHeadline } from '../model';
  import { decodeEditorState, type EditorStateWire, type EditorToolState } from '../../components/editor/editor-state';

  let { onhighlight }: { onhighlight?: (parts: number[]) => void } = $props();
  const craft = useEditorCraft({ highlight: (p) => onhighlight?.(p) });
  const actions = useEditorActions();
  // A part right-clicked in the scene, as EditorHud passes it on.
  let focusPartId = $state<string | null>(null);
  // Whether the rack would draw the Tanks section (its `hasContent`).
  let tanksShown = $state(true);
  // What KSP's editor shows, as the NovaEditorState topic would say it.
  let toolState = $state<EditorToolState | null>(null);
  export function editorState(frame: EditorStateWire): void {
    toolState = decodeEditorState(frame);
  }
  export function focusPart(id: string): void {
    focusPartId = null;
    queueMicrotask(() => (focusPartId = id));
  }
</script>

<h1 data-test="headline">{stagingHeadline(craft.staging)}</h1>
<p data-test="launch">{craft.status ? (craft.status.launchable ? 'launchable' : craft.status.problem) : ''}</p>
<EditorToolbar files={craft.files} status={craft.status} {actions} />
<EditorToolsBar {actions} ready={craft.files.status === 'ready' && craft.files.pending === null} shows={toolState} />
<!-- As in the editor's rack (STAGE-63): wide, in something that scrolls. -->
<div data-test="stack" data-scroll-root><StagingStack model={craft.staging} ops={craft.stagingOps} layout="wide" /></div>
<TanksView model={craft.loadout} {focusPartId} bind:hasContent={tanksShown} />
<p data-test="tanks-section">{tanksShown ? 'shown' : 'left out'}</p>
