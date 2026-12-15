<script lang="ts">
  // OLD DATA PATH. Tank data from the per-part `NovaPart/<id>` topics the
  // KSP mod publishes through Dragonglass. Used while there is no
  // nova-server to talk to; delete once the server serves vessel tanks
  // in game. The replacement is TanksViewServer.
  //
  // Per-part rate is the LP's per-resource result on that part — there
  // can be multiple slices of the same resource on a part (mixed
  // loadouts), but the LP solves at node level via crossfeed, so the
  // rate is attached at the resource level, not the slice. We aggregate
  // slices of the same resource within a part and show one row per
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

  // Cycle the cooling stage for one slice. The wire op takes the whole
  // per-slice stage vector for the slice's tank, with one slot changed.
  function cycleCooling(p: NovaPartHandle, tankIdx: number, sliceIdx: number): void {
    const tank = p.state?.tank[tankIdx];
    if (!tank) return;
    const slice = tank.slices[sliceIdx];
    const next = (slice.stage + 1) % (slice.maxStage + 1);
    const vector = tank.slices.map((s, i) => (i === sliceIdx ? next : s.stage));
    ksp.send(NovaPartTopic(p.struct.id), 'setTankCooler', vector);
  }

  function rowsFor(p: NovaPartHandle): TankResourceRow[] {
    const rows = new Map<string, TankResourceRow>();
    const tanks = p.state?.tank ?? [];
    for (let t = 0; t < tanks.length; t++) {
      const slices = tanks[t].slices;
      for (let i = 0; i < slices.length; i++) {
        const slice = slices[i];
        let row = rows.get(slice.resource);
        if (!row) {
          row = {
            resourceId: slice.resource,
            contents: 0,
            capacity: 0,
            // The wire's `resources` array carries the LP's per-resource
            // rate at part level.
            rate: p.state?.resources.find((r) => r.resourceId === slice.resource)?.rate ?? 0,
            boiloffLitresPerDay: 0,
            boiloffCapacity: 0,
            // With several slices of one resource, the first one's
            // cooler is the one shown and switched.
            cooling: slice.tier > 0
              ? {
                  tier: slice.tier,
                  stage: slice.stage,
                  maxStage: slice.maxStage,
                  cycle: () => cycleCooling(p, t, i),
                  // The old mod's path answers nothing: never held.
                  pending: false,
                }
              : undefined,
          };
          rows.set(slice.resource, row);
        }
        row.contents += slice.contents;
        row.capacity += slice.capacity;
        if (slice.boiloffFractionPerDay > 0) {
          row.boiloffLitresPerDay += slice.capacity * slice.boiloffFractionPerDay;
          row.boiloffCapacity += slice.capacity;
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
