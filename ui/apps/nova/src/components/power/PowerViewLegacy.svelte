<script lang="ts">
  // LEGACY DATA PATH. The power section from the old mod's per-part
  // NovaPart topics, published through Dragonglass. `parts` is a factory
  // handing back a reactive list of every part on the vessel: flight
  // wires it to `useNovaParts(() => vesselId)`.
  //
  // The old mod's topics answer no command: the only sign a panel took
  // its command is its state turning. So a deploy chip is held pending
  // until the panel's `deployed` matches what was asked, or 4 s after the
  // click (animation slack and a beat).

  import { getKsp } from '@dragonglass/telemetry/svelte';
  import { untrack } from 'svelte';
  import type { NovaPartHandle } from '../../telemetry/use-nova-parts.svelte';
  import { NovaPartTopic } from '../../telemetry/nova-topics';
  import { commandKey, hasPower, powerFromLegacy, type PowerCommand } from './power-model';
  import PowerView from './PowerView.svelte';

  interface Props {
    parts: () => { readonly current: NovaPartHandle[] };
    mode?: 'flight' | 'editor';
    /** Bound out: true when the view has hardware to render. */
    hasContent?: boolean;
  }
  let { parts, mode = 'flight', hasContent = $bindable(true) }: Props = $props();

  // The factory is called once: its hooks bind to this component.
  const vesselParts = untrack(() => parts());
  const ksp = getKsp();

  const PENDING_TIMEOUT_MS = 4000;
  let pending = $state<Record<string, { partId: string; target: boolean; deadline: number }>>({});
  let now = $state(performance.now());
  $effect(() => {
    if (Object.keys(pending).length === 0) return;
    const id = window.setInterval(() => (now = performance.now()), 120);
    return () => window.clearInterval(id);
  });

  function isPending(key: string): boolean {
    const e = pending[key];
    if (!e || now >= e.deadline) return false;
    const s = vesselParts.current.find((p) => p.struct.id === e.partId)?.state?.solar[0];
    // The topic says the panel is where it was asked to be.
    return !(s && s.deployed === e.target);
  }

  function deploy(partId: number, deployed: boolean): void {
    ksp.send(NovaPartTopic(String(partId)), 'setSolarDeployed', deployed);
    pending[commandKey({ op: 'deploy', partId, deployed })] = { partId: String(partId), target: deployed, deadline: performance.now() + PENDING_TIMEOUT_MS };
  }

  function send(c: PowerCommand): void {
    switch (c.op) {
      case 'deploy':
        deploy(c.partId, c.deployed);
        break;
      case 'deployAll':
        // One op per panel: the mod's op takes one.
        for (const id of c.partIds) deploy(id, c.deployed);
        break;
      case 'testLoad':
        ksp.send(NovaPartTopic(String(c.partId)), 'setCommandTestLoad', c.on);
        break;
      case 'coolerStage': {
        // The mod sets every tank of the tank volume at once.
        const volume = vesselParts.current.find((p) => p.struct.id === String(c.partId))?.state?.tank[c.volume];
        if (!volume) break;
        const vector = volume.tanks.map((s) => s.stage);
        vector[c.tank] = c.stage;
        ksp.send(NovaPartTopic(String(c.partId)), 'setTankCooler', vector);
        break;
      }
      case 'light':
        // The old mod has no light switch.
        break;
    }
  }

  const model = $derived(powerFromLegacy(vesselParts.current, { mode, pending: isPending }));

  $effect(() => {
    hasContent = hasPower(model);
  });
</script>

<PowerView {model} oncommand={send} />
