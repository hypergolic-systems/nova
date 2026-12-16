<script lang="ts">
  // Crew section — one Subheading per crewed part, listing the
  // kerbals aboard with their trait. Joins two topics: the per-vessel
  // crew roster (kerbal identity + assigned partId) and the per-vessel
  // structure (partId → display title). Per-part subheading reads
  // "{partTitle}" with a small "{N}" summary on the right (the number
  // of kerbals in that part); each row inside is "{traitGlyph} {name}".
  //
  // Trait glyphs are single-letter pills (P / E / S / T) tinted per
  // role — deliberately *not* the accent-green / warn-amber palette so
  // they read as kerbal-trait labels, not as status indicators that
  // mean "good" or "bad". Tourists fall back to dim grey because
  // they're not a functional role.

  import { useNovaCrewRoster } from '../../telemetry/use-nova-crew-roster.svelte';
  import { useNovaVesselStructure } from '../../telemetry/use-nova-vessel-structure.svelte';
  import type { NovaKerbal } from '../../telemetry/nova-topics';
  import CrewList from './CrewList.svelte';

  interface Props {
    vesselId: string;
    /** Bound out: true when at least one kerbal is aboard. */
    hasContent?: boolean;
  }
  let { vesselId, hasContent = $bindable(true) }: Props = $props();

  const rosterRef = useNovaCrewRoster(() => vesselId);
  const structRef = useNovaVesselStructure(() => vesselId);

  // Lookup: persistent partId → display title. Empty until structure
  // arrives; rows render with the raw id as a fallback so the player
  // sees *something* during the first-frame join.
  const partTitleById = $derived.by(() => {
    const m = new Map<string, string>();
    const s = structRef.current;
    if (s) for (const p of s.parts) m.set(p.id, p.title);
    return m;
  });

  // Group kerbals by partId, preserving the order they arrive on the
  // wire (the mod emits parts in vessel-part-list order, so groups
  // come out in the same order the player sees the vessel laid out
  // in stage/tree views).
  interface CrewGroup {
    key: string;
    partTitle: string;
    kerbals: NovaKerbal[];
  }
  const groups = $derived.by((): CrewGroup[] => {
    const roster = rosterRef.current;
    if (!roster || roster.crew.length === 0) return [];
    const byPart = new Map<string, CrewGroup>();
    const order: string[] = [];
    for (const k of roster.crew) {
      let g = byPart.get(k.partId);
      if (!g) {
        g = { key: k.partId, partTitle: partTitleById.get(k.partId) ?? k.partId, kerbals: [] };
        byPart.set(k.partId, g);
        order.push(k.partId);
      }
      g.kerbals.push(k);
    }
    return order.map((id) => byPart.get(id)!);
  });

  $effect(() => {
    hasContent = groups.length > 0;
  });

</script>

<CrewList {groups} />
