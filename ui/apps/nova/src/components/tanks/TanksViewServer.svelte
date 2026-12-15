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
  //
  // The cryocooler chip sends SetTankCooling. It is held pending until the
  // server answers, which it does after the frame that shows the effect;
  // a refusal is shown in the server's words, as the Power section does.

  import { SessionTopic, VesselStructureTopic, VesselTanksTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useSimClock, useTopic } from '@nova/topic-client/svelte';
  import { buildTankModel, coolingKey } from './tanks-model';
  import TanksView from './TanksView.svelte';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const commands = useCommands();
  const clock = useSimClock();

  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const tanks = useTopic(VesselTanksTopic, () => vesselId);

  function setCooling(part: number, tank: number, slice: number, stage: number): void {
    void commands.run(coolingKey(part, tank, slice), { case: 'setTankCooling', value: { part, tank, slice, stage } });
  }

  const model = $derived(
    buildTankModel(tanks.data, clock.utAt(10), structure.data?.parts, setCooling, (key) => commands.isPending(key)),
  );

  // This view's own commands only: the tracker is this component's.
  const refusal = $derived.by(() => {
    const f = commands.failure;
    return f ? { message: describeFailure(f), dismiss: () => commands.dismiss() } : undefined;
  });
</script>

<TanksView parts={model} stale={tanks.stale} {refusal} bind:hasContent />
