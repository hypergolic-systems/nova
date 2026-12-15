<script lang="ts">
  // NEW DATA PATH. Tank data from nova-server's topic channel
  // (docs/topic-protocol.md).
  //
  // Three subscriptions, each held only while this component is mounted:
  //   session            which vessel is active
  //   vessel structure   part order and titles
  //   vessel tanks       per-slice (value, rate, ut) and cooler state
  //
  // The server sends a tanks frame only when a rate changes. Between
  // frames the levels shown here are computed from the simulation clock,
  // ten times a second: enough for text, and it costs nothing while UT is
  // not moving.

  import { SessionTopic, VesselStructureTopic, VesselTanksTopic } from '@nova/topic-client/core';
  import { getNovaClient, useSimClock, useTopic } from '@nova/topic-client/svelte';
  import { buildTankModel } from './tanks-model';
  import TanksView from './TanksView.svelte';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const client = getNovaClient();
  const clock = useSimClock();

  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const tanks = useTopic(VesselTanksTopic, () => vesselId);

  function setCooling(part: number, tank: number, slice: number, stage: number): void {
    client
      .command({ case: 'setTankCooling', value: { part, tank, slice, stage } })
      .catch((err) => console.warn('[nova] setTankCooling:', err));
  }

  const model = $derived(buildTankModel(tanks.data, clock.utAt(10), structure.data?.parts, setCooling));
</script>

<TanksView parts={model} stale={tanks.stale} bind:hasContent />
