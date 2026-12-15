<script lang="ts">
  // Test host: the staging stack (design), the craft bar and the editor
  // rack's Tanks section (the old TanksView) on the page's topic client,
  // with the craft's launch state beside them.
  import CraftBar from '../../components/craft/CraftBar.svelte';
  import TanksView from '../../components/editor/TanksView.svelte';
  import StagingStack from '../../components/staging/StagingStack.svelte';
  import { useEditorCraft } from '../editor.svelte';
  import { stagingHeadline } from '../model';

  let { onhighlight }: { onhighlight?: (parts: number[]) => void } = $props();
  const craft = useEditorCraft({ highlight: (p) => onhighlight?.(p) });
  // A part right-clicked in the scene, as EditorHud passes it on.
  let focusPartId = $state<string | null>(null);
  export function focusPart(id: string): void {
    focusPartId = null;
    queueMicrotask(() => (focusPartId = id));
  }
</script>

<h1 data-test="headline">{stagingHeadline(craft.staging)}</h1>
<p data-test="launch">{craft.status ? (craft.status.launchable ? 'launchable' : craft.status.problem) : ''}</p>
<CraftBar model={craft.files} />
<div data-test="stack"><StagingStack model={craft.staging} ops={craft.stagingOps} /></div>
<TanksView model={craft.loadout} {focusPartId} />
