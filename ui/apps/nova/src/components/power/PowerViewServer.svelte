<script lang="ts">
  // NEW DATA PATH. The power section from nova-server's topic channel
  // (specs/topic-protocol.md), as TanksViewServer does for tanks.
  //
  // Four subscriptions, each held only while this component is mounted,
  // and each following the active vessel:
  //   session            which vessel is active
  //   vessel structure   part order and titles
  //   vessel power       batteries as ramps, devices, the bus's gauge
  //   vessel tanks       what each cryocooler cools
  //
  // The server sends a frame only when something changes. Between frames
  // the levels shown here are sampled on the simulation clock, ten times a
  // second.
  //
  // Chips send SetSolarDeployed and SetTankCooling. A chip is held
  // pending until the server answers, which it does after the frames that
  // show the effect; a refusal is shown in its words. No light switch is
  // offered (no SetLight yet, issue #113), and no test-load chip (a
  // debugging aid, issue #115: `command` still sends SetTestLoad).

  import { SessionTopic, VesselPowerTopic, VesselStructureTopic, VesselTanksTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useSimClock, useTopic } from '@nova/topic-client/svelte';
  import { commandKey, hasPower, powerFromServer, type PowerCommand, type PowerModel } from './power-model';
  import PowerView from './PowerView.svelte';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const commands = useCommands();
  const clock = useSimClock();

  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const power = useTopic(VesselPowerTopic, () => vesselId);
  const tanks = useTopic(VesselTanksTopic, () => vesselId);

  // No light switch (no SetLight, issue #113), and no test-load chip: the
  // test load is a debugging aid, not a player feature (issue #115). It
  // can still be sent through `command` (tests).
  const OPS: ReadonlySet<PowerCommand['op']> = new Set(['deploy', 'deployAll', 'coolerStage']);

  const model = $derived(
    powerFromServer(
      {
        power: power.data,
        bus: power.data?.bus,
        parts: structure.data?.parts.map((p) => ({ id: p.id, title: p.title })),
        tanks: tanks.data,
        pending: (key) => commands.isPending(key),
        ops: OPS,
      },
      clock.utAt(10),
    ),
  );

  /** Send a command as a chip would. Exported for tests. */
  export function command(c: PowerCommand): void {
    const key = commandKey(c);
    switch (c.op) {
      case 'deploy':
        void commands.run(key, { case: 'setSolarDeployed', value: { parts: [c.partId], extended: c.deployed } });
        break;
      case 'deployAll':
        void commands.run(key, { case: 'setSolarDeployed', value: { parts: c.partIds, extended: c.deployed } });
        break;
      case 'testLoad':
        void commands.run(key, { case: 'setTestLoad', value: { part: c.partId, on: c.on } });
        break;
      case 'coolerStage':
        void commands.run(key, { case: 'setTankCooling', value: { part: c.partId, tank: c.tank, slice: c.slice, stage: c.stage } });
        break;
      case 'light':
        // No SetLight on the protocol yet (issue #113); never offered.
        break;
    }
  }

  /** What the view was last given. Exported for tests. */
  export function current(): PowerModel {
    return model;
  }

  // This view's own commands only: the tracker is this component's.
  const refusal = $derived.by(() => {
    const f = commands.failure;
    return f ? { message: describeFailure(f), dismiss: () => commands.dismiss() } : undefined;
  });

  $effect(() => {
    hasContent = hasPower(model);
  });
</script>

<PowerView {model} oncommand={command} {refusal} stale={power.stale} />
