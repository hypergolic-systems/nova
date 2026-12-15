<script lang="ts">
  // OLD DATA PATH. Tank data from the per-part `NovaPart/<id>` topics the
  // KSP mod publishes through Dragonglass. Used while there is no
  // nova-server to talk to; delete once the server serves vessel tanks
  // in game. The replacement is TanksViewServer.
  //
  // Per-part rate is the LP's per-resource result on that part — there
  // can be several tanks of the same resource on a part (mixed
  // loadouts), but the LP solves at node level via crossfeed, so the
  // rate is attached at the resource level, not the tank. We aggregate
  // tanks of the same resource within a part and show one row per
  // resource per part with the LP's rate.

  import { getKsp } from '@dragonglass/telemetry/svelte';
  import { useNovaParts } from '../../telemetry/use-nova-parts.svelte';
  import type { NovaPartHandle } from '../../telemetry/use-nova-parts.svelte';
  import { NovaPartTopic } from '../../telemetry/nova-topics';
  import type { TankPartModel, TankResourceRow } from './tanks-model';
  import TanksView from './TanksView.svelte';

  interface Props {
    vesselId: string;
    hasContent?: boolean;
  }
  let { vesselId, hasContent = $bindable(true) }: Props = $props();

  const ksp = getKsp();
  const parts = useNovaParts(() => vesselId);

  // Cycle the cooling stage for one tank. The wire op takes the whole
  // per-tank stage vector for the tank volume, with one slot changed.
  function cycleCooling(p: NovaPartHandle, volumeIdx: number, tankIdx: number): void {
    const volume = p.state?.tank[volumeIdx];
    if (!volume) return;
    const tank = volume.tanks[tankIdx];
    const next = (tank.stage + 1) % (tank.maxStage + 1);
    const vector = volume.tanks.map((s, i) => (i === tankIdx ? next : s.stage));
    ksp.send(NovaPartTopic(p.struct.id), 'setTankCooler', vector);
  }

  function rowsFor(p: NovaPartHandle): TankResourceRow[] {
    const rows = new Map<string, TankResourceRow>();
    const volumes = p.state?.tank ?? [];
    for (let v = 0; v < volumes.length; v++) {
      const tanks = volumes[v].tanks;
      for (let i = 0; i < tanks.length; i++) {
        const tank = tanks[i];
        let row = rows.get(tank.resource);
        if (!row) {
          row = {
            resourceId: tank.resource,
            contents: 0,
            capacity: 0,
            // The wire's `resources` array carries the LP's per-resource
            // rate at part level.
            rate: p.state?.resources.find((r) => r.resourceId === tank.resource)?.rate ?? 0,
            boiloffLitresPerDay: 0,
            boiloffCapacity: 0,
            // With several tanks of one resource, the first one's
            // cooler is the one shown and switched.
            cooling: tank.tier > 0
              ? {
                  tier: tank.tier,
                  stage: tank.stage,
                  maxStage: tank.maxStage,
                  cycle: () => cycleCooling(p, v, i),
                  // The old mod's path answers nothing: never held.
                  pending: false,
                }
              : undefined,
          };
          rows.set(tank.resource, row);
        }
        row.contents += tank.contents;
        row.capacity += tank.capacity;
        if (tank.boiloffFractionPerDay > 0) {
          row.boiloffLitresPerDay += tank.capacity * tank.boiloffFractionPerDay;
          row.boiloffCapacity += tank.capacity;
        }
      }
    }
    return [...rows.values()];
  }

  const model = $derived.by<TankPartModel[]>(() =>
    parts.current
      .filter((p) => (p.state?.tank.length ?? 0) > 0)
      .map((p) => ({ id: p.struct.id, title: p.struct.title, resources: rowsFor(p) })),
  );
</script>

<TanksView parts={model} bind:hasContent />
