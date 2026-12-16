<script lang="ts">
  // NEW DATA PATH. The flight Crew section from nova-server's VESSEL_CREW
  // (specs/design/crew.md CREW-7), titled from VESSEL_STRUCTURE: every part
  // with kerbals aboard, its kerbals in seat order.

  import { SessionTopic, VesselCrewTopic, VesselStructureTopic } from '@nova/topic-client/core';
  import { useTopic } from '@nova/topic-client/svelte';
  import CrewList, { type CrewGroup } from './CrewList.svelte';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const crew = useTopic(VesselCrewTopic, () => vesselId);

  const groups = $derived.by((): CrewGroup[] => {
    const c = crew.data;
    if (!c || c.vessel !== vesselId) return [];
    const titles = new Map<number, string>();
    if (structure.data?.vessel === c.vessel) for (const p of structure.data.parts) titles.set(p.id, p.title || p.name);
    return c.parts
      .map((p) => ({ part: p.part, seats: p.seats.length, kerbals: p.seats.flatMap((s) => (s.kerbal ? [s.kerbal] : [])) }))
      .filter((p) => p.kerbals.length > 0)
      .map((p) => ({
        key: String(p.part),
        partTitle: titles.get(p.part) ?? 'Crew cabin',
        seats: p.seats,
        kerbals: p.kerbals.map((k) => ({ name: k.name, trait: k.trait || 'Tourist', veteran: k.veteran })),
      }));
  });

  $effect(() => {
    hasContent = groups.length > 0;
  });
</script>

<CrewList {groups} />
