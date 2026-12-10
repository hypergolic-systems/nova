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

  import {
    SessionTopic,
    VesselStructureTopic,
    VesselTanksTopic,
    rampRate,
    sampleRamp,
  } from '@nova/topic-client/core';
  import { getNovaClient, useSimClock, useTopic } from '@nova/topic-client/svelte';
  import type { PartTanks, TankSlice } from '@nova/topic-client/proto';
  import type { TankPartModel, TankResourceRow } from './tanks-model';
  import TanksView from './TanksView.svelte';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  // Boil-off is shown per 24-hour day, as the old path did.
  const SECONDS_PER_DAY = 86_400;

  const client = getNovaClient();
  const clock = useSimClock();

  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const tanks = useTopic(VesselTanksTopic, () => vesselId);

  function cycleCooling(part: number, s: TankSlice): void {
    const stage = (s.coolingStage + 1) % (s.coolingMaxStage + 1);
    client
      .command({ case: 'setTankCooling', value: { part, tank: s.tank, slice: s.slice, stage } })
      .catch((err) => console.warn('[nova] setTankCooling:', err));
  }

  function rowsFor(entry: PartTanks, ut: number): TankResourceRow[] {
    const rows = new Map<string, TankResourceRow>();
    for (const s of entry.slices) {
      const amount = s.amount;
      if (!amount) continue;
      let row = rows.get(s.resource);
      if (!row) {
        row = {
          resourceId: s.resource,
          contents: 0,
          capacity: 0,
          rate: 0,
          boiloffLitresPerDay: 0,
          boiloffCapacity: 0,
          // With several slices of one resource, the first one's cooler
          // is the one shown and switched.
          cooling: s.tier > 0
            ? {
                tier: s.tier,
                stage: s.coolingStage,
                maxStage: s.coolingMaxStage,
                cycle: () => cycleCooling(entry.part, s),
              }
            : undefined,
        };
        rows.set(s.resource, row);
      }
      row.contents += sampleRamp(amount, ut);
      row.capacity += s.capacity;
      row.rate += rampRate(amount, ut);
      if (s.boiloffRate > 0) {
        row.boiloffLitresPerDay += s.boiloffRate * SECONDS_PER_DAY;
        row.boiloffCapacity += s.capacity;
      }
    }
    return [...rows.values()];
  }

  const model = $derived.by<TankPartModel[]>(() => {
    const byPart = tanks.data;
    if (!byPart) return [];
    const ut = clock.utAt(10);
    // Structure order where we have it; the tanks topic's own order until
    // the structure arrives.
    const nodes = structure.data?.parts;
    const order = nodes ? nodes.map((n) => n.id).filter((id) => byPart.has(id)) : [...byPart.keys()];
    const titles = new Map(nodes?.map((n) => [n.id, n.title]));
    // Part ids are the server's 32-bit ids, which are also KSP's (D18). The
    // panel's model keys rows by string, as the legacy path does.
    return order.map((id) => ({
      id: String(id),
      title: titles.get(id) ?? String(id),
      resources: rowsFor(byPart.get(id)!, ut),
    }));
  });
</script>

<TanksView parts={model} stale={tanks.stale} bind:hasContent />
