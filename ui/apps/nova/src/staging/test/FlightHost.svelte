<script lang="ts">
  // Test host: the staging stack (live) for the flown vessel, on the
  // page's topic client.
  import StagingStack from '../../components/staging/StagingStack.svelte';
  import { useVesselStaging } from '../flight.svelte';

  let { onhighlight }: { onhighlight?: (parts: number[]) => void } = $props();
  const flight = useVesselStaging({ highlight: (p) => onhighlight?.(p) });
</script>

<div data-test="stack"><StagingStack model={flight.staging} ops={flight.ops} /></div>
