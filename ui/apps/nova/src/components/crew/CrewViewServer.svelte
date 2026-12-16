<script lang="ts">
  // NEW DATA PATH. The flight Crew section from nova-server's VESSEL_CREW
  // (specs/design/crew.md CREW-7; crew seats design §7), titled from
  // VESSEL_STRUCTURE: every part with seats, a row per seat, empty seats
  // included.

  import { SessionTopic, VesselCrewTopic, VesselStructureTopic } from '@nova/topic-client/core';
  import { useTopic } from '@nova/topic-client/svelte';
  import CrewList from './CrewList.svelte';
  import { seatGroups, type SeatGroup } from './seats';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const crew = useTopic(VesselCrewTopic, () => vesselId);

  const groups = $derived.by((): SeatGroup[] => {
    const c = crew.data;
    if (!c || c.vessel !== vesselId) return [];
    const titles = new Map<number, string>();
    if (structure.data?.vessel === c.vessel) for (const p of structure.data.parts) titles.set(p.id, p.title || p.name);
    return seatGroups(c.parts, titles);
  });

  $effect(() => {
    hasContent = groups.length > 0;
  });
</script>

<CrewList seatGroups={groups} />
