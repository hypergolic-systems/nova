<script lang="ts">
  // Test host: the staging stack and the tank loadout editor on the
  // page's topic client, as the editor mounts them, with the craft's
  // launch state beside them.
  import CraftBar from '../../components/craft/CraftBar.svelte';
  import TankLoadout from '../../components/loadout/TankLoadout.svelte';
  import StagingStack from '../../components/staging/StagingStack.svelte';
  import { useEditorCraft } from '../editor.svelte';
  import { stagingHeadline } from '../model';

  let { onhighlight }: { onhighlight?: (parts: number[]) => void } = $props();
  const craft = useEditorCraft({ highlight: (p) => onhighlight?.(p) });
</script>

<h1 data-test="headline">{stagingHeadline(craft.staging)}</h1>
<p data-test="launch">{craft.status ? (craft.status.launchable ? 'launchable' : craft.status.problem) : ''}</p>
<CraftBar model={craft.files} />
<StagingStack model={craft.staging} />
<TankLoadout model={craft.loadout} />
