<script lang="ts">
  // Test host: the staging stack on the page's topic client, as the
  // editor mounts it, with the craft's launch state beside it.
  import StagingStack from '../../components/staging/StagingStack.svelte';
  import { useEditorCraft } from '../editor.svelte';
  import { stagingHeadline } from '../model';

  let { onhighlight }: { onhighlight?: (parts: number[]) => void } = $props();
  const craft = useEditorCraft({ highlight: (p) => onhighlight?.(p) });
</script>

<h1 data-test="headline">{stagingHeadline(craft.staging)}</h1>
<p data-test="launch">{craft.status ? (craft.status.launchable ? 'launchable' : craft.status.problem) : ''}</p>
<StagingStack model={craft.staging} />
