<script lang="ts">
  // Vessel rack — docked to the right edge of the viewport with a
  // stack of multi-open accordion sections beneath a permanent
  // vessel-identity header.
  //
  // Per-section open/closed state hydrates from localStorage so the
  // player's rack disposition persists across scene reloads. The
  // default disposition is Power open; everything else collapsed.
  //
  // Vessel identity (name + situation + vital stats) lives in
  // VesselHeader above the Accordion, so it stays visible whether
  // the player has any sections open or all of them collapsed.
  //
  // Each section's content is gated on `flight.vesselId` so the
  // rack shell stays mounted even between vessels (during scene
  // transitions or save loads), while view bodies wait for an
  // active vessel.

  import { onMount } from 'svelte';
  import { useFlightData } from '@dragonglass/telemetry/svelte';
  import { useNovaParts } from '../telemetry/use-nova-parts.svelte';
  import SideRack from './SideRack.svelte';
  import Accordion from './common/Accordion.svelte';
  import AccordionSection from './common/AccordionSection.svelte';
  import VesselHeader from './vessel/VesselHeader.svelte';
  import SystemView from './system/SystemView.svelte';
  import PowerView from './power/PowerView.svelte';
  import ThermalView from './thermal/ThermalView.svelte';
  import PrpView from './prp/PrpView.svelte';
  import TanksViewLegacy from './tanks/TanksViewLegacy.svelte';
  import TanksViewServer from './tanks/TanksViewServer.svelte';
  import { useNovaConnection } from '@nova/topic-client/svelte';
  import ScienceView from './science/ScienceView.svelte';
  import CrewView from './crew/CrewView.svelte';
  import { useNovaVesselState } from '../telemetry/use-nova-vessel-state.svelte';
  import { useOrbit } from '../telemetry/use-orbit.svelte';

  type SectionId =
    | 'system'
    | 'power'
    | 'thermal'
    | 'prp'
    | 'tank'
    | 'science'
    | 'crew';

  const STORAGE_KEY = 'nova.rack.sections';

  // Default disposition: power open on first load; everything else
  // collapsed so the rack reads as a compact spine beneath the
  // always-visible vessel header until the player explicitly opens
  // a subsystem.
  const DEFAULTS: Record<SectionId, boolean> = {
    system: false,
    power: true,
    thermal: false,
    prp: false,
    tank: false,
    science: false,
    crew: false,
  };

  let open = $state<Record<SectionId, boolean>>({ ...DEFAULTS });

  // Each view publishes its current content presence here via a
  // $bindable `hasContent` prop. Default true so the section renders
  // optimistically on the first frame before the view's $effect
  // runs — a one-frame flash of an empty section is preferable to a
  // one-frame flash of a missing-then-appearing section as data
  // arrives. The view's $effect overwrites this on mount.
  let has = $state<Record<SectionId, boolean>>({
    system: true,
    power: true,
    thermal: true,
    prp: true,
    tank: true,
    science: true,
    crew: true,
  });

  onMount(() => {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (!raw) return;
      const parsed = JSON.parse(raw) as Partial<Record<SectionId, boolean>>;
      for (const k of Object.keys(DEFAULTS) as SectionId[]) {
        if (typeof parsed[k] === 'boolean') open[k] = parsed[k] as boolean;
      }
    } catch {
      /* corrupt storage — keep defaults silently */
    }
  });

  $effect(() => {
    const snapshot: Record<SectionId, boolean> = {
      system: open.system,
      power: open.power,
      thermal: open.thermal,
      prp: open.prp,
      tank: open.tank,
      science: open.science,
      crew: open.crew,
    };
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot));
    } catch {
      /* quota / disabled — ignore */
    }
  });

  const flight = useFlightData();
  const vesselState = useNovaVesselState(() => flight.vesselId);
  const orbit = useOrbit(() => flight.vesselId);

  // Views ported to nova-server's topic channel use it whenever a server
  // address is known, and fall back to the old Dragonglass-published
  // topics when there is none (which today means: always, in game).
  const nova = useNovaConnection();
  const hasNovaServer = $derived(nova.current.status !== 'idle');
</script>

<SideRack>
  <!-- IDENTITY — always-visible anchor above the accordion stack. -->
  <VesselHeader
    name={vesselState.current?.name ?? ''}
    situation={vesselState.current?.bodyName}
    orbit={orbit.current
      ? {
          ap: orbit.current.apA,
          pe: orbit.current.peA,
          period: orbit.current.period > 0 ? orbit.current.period : null,
          inclination: orbit.current.inclination,
        }
      : undefined}
  />

  <Accordion>
    <!-- SYSTEM — vessel-wide power/comms/staging overview. -->
    <AccordionSection
      id="system" title="System"
      bind:open={open.system}
      vacant={!has.system}
    >
      {#if flight.vesselId}
        <SystemView vesselId={flight.vesselId} bind:hasContent={has.system} />
      {/if}
    </AccordionSection>

    <!-- CREW — kerbals aboard, grouped by part. Auto-hides when
         the vessel is uncrewed (probe-only flights). -->
    <AccordionSection
      id="crew" title="Crew"
      bind:open={open.crew}
      vacant={!has.crew}
    >
      {#if flight.vesselId}
        <CrewView vesselId={flight.vesselId} bind:hasContent={has.crew} />
      {/if}
    </AccordionSection>

    <!-- POWER — solar, batteries, fuel cells, RTGs, draw/supply. -->
    <AccordionSection
      id="power" title="Power"
      bind:open={open.power}
      vacant={!has.power}
    >
      {#if flight.vesselId}
        <PowerView
          parts={() => useNovaParts(() => flight.vesselId)}
          bind:hasContent={has.power}
        />
      {/if}
    </AccordionSection>

    <!-- THERMAL — radiators, coolers, heat budget. -->
    <AccordionSection
      id="thermal" title="Thermal"
      bind:open={open.thermal}
      vacant={!has.thermal}
    >
      {#if flight.vesselId}
        <ThermalView vesselId={flight.vesselId} bind:hasContent={has.thermal} />
      {/if}
    </AccordionSection>

    <!-- PROPULSION — engines, gimbals, throttles. -->
    <AccordionSection
      id="prp" title="Propulsion"
      bind:open={open.prp}
      vacant={!has.prp}
    >
      {#if flight.vesselId}
        <PrpView vesselId={flight.vesselId} bind:hasContent={has.prp} />
      {/if}
    </AccordionSection>

    <!-- TANKS — by-resource flow rates + per-tank breakdown. -->
    <AccordionSection
      id="tank" title="Tanks"
      bind:open={open.tank}
      vacant={!has.tank}
    >
      {#if hasNovaServer}
        <TanksViewServer bind:hasContent={has.tank} />
      {:else if flight.vesselId}
        <TanksViewLegacy vesselId={flight.vesselId} bind:hasContent={has.tank} />
      {/if}
    </AccordionSection>

    <!-- SCIENCE — experiments, storage, transmission. -->
    <AccordionSection
      id="science" title="Science"
      bind:open={open.science}
      vacant={!has.science}
    >
      {#if flight.vesselId}
        <ScienceView vesselId={flight.vesselId} bind:hasContent={has.science} />
      {/if}
    </AccordionSection>
  </Accordion>
</SideRack>
