<script lang="ts">
  // Test host: one vessel's view at full depth, from what the server
  // serves for it (tanks and power), on the page's topic client, as the
  // flight rack mounts it. Sections named in `open` start open.
  import VesselView from '../../components/vessel/VesselView.svelte';
  import { sortNotices } from '../../design/model';
  import { useServerVessel } from '../adapters/server.svelte';
  import { withRefusal } from '../adapters/world.svelte';
  import { plainModel, type VesselViewModel } from '../view-model';

  let { vesselId, open = ['pwr'], onmodel }: { vesselId: number; open?: string[]; onmodel?: (m: VesselViewModel) => void } = $props();
  // Nothing remembered between tests: each mount starts from `open`.
  const storageKey = `nova.test.${Math.random()}`;
  const server = useServerVessel(() => vesselId, { power: true });
  const model = $derived.by(() => {
    const s = server.current;
    if (!s) return undefined;
    const ut = Number.isNaN(server.ut) ? 0 : server.ut;
    return plainModel(
      {
        id: String(vesselId), name: 'Under test', kind: 'Vessel', situation: '', body: '', crew: 0, parts: 0,
        launchedUt: Number.NaN, orbit: { body: '', ap: null, pe: null, period: null, inclination: null },
        subsystems: s.subsystems,
      },
      sortNotices(s.notices, ut),
      ut,
      {
        loaded: !server.pending,
        forecasts: false,
        extras: withRefusal(s.extras, server.refusal),
        unserved: s.unserved,
        control: (id) => void server.command(id),
      },
    );
  });
  $effect(() => {
    if (model) onmodel?.(model);
  });
</script>

{#if model}
  <VesselView {model} depth="full" {storageKey} defaultOpen={open} />
{/if}
