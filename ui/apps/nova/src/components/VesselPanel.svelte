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
  import SystemViewServer from './system/SystemViewServer.svelte';
  import PowerViewLegacy from './power/PowerViewLegacy.svelte';
  import PowerViewServer from './power/PowerViewServer.svelte';
  import ThermalView from './thermal/ThermalView.svelte';
  import ThermalViewServer from './thermal/ThermalViewServer.svelte';
  import PrpView from './prp/PrpView.svelte';
  import PropulsionViewServer from './prp/PropulsionViewServer.svelte';
  import TanksViewLegacy from './tanks/TanksViewLegacy.svelte';
  import TanksViewServer from './tanks/TanksViewServer.svelte';
  import { useNovaConnection } from '@nova/topic-client/svelte';
  import { fromNovaServer } from '../util/server-mode';
  import ScienceView from './science/ScienceView.svelte';
  import ScienceViewServer from './science/ScienceViewServer.svelte';
  import CrewView from './crew/CrewView.svelte';
  import CrewViewServer from './crew/CrewViewServer.svelte';
  import LegsViewServer from './legs/LegsViewServer.svelte';
  import { RACK_DEFAULTS, RACK_STORAGE_KEY, readRackSections, type SectionId } from './rack-storage';

  let open = $state<Record<SectionId, boolean>>({ ...RACK_DEFAULTS });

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
    legs: true,
  });

  onMount(() => {
    let raw: string | null = null;
    try {
      raw = localStorage.getItem(RACK_STORAGE_KEY);
    } catch {
      /* storage disabled — keep defaults */
    }
    Object.assign(open, readRackSections(raw));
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
      legs: open.legs,
    };
    try {
      localStorage.setItem(RACK_STORAGE_KEY, JSON.stringify(snapshot));
    } catch {
      /* quota / disabled — ignore */
    }
  });

  const flight = useFlightData();

  // Views ported to nova-server's topic channel use it whenever a server
  // address is known and the server has not refused the handshake, and
  // fall back to the old Dragonglass-published topics otherwise.
  const nova = useNovaConnection();
  const hasNovaServer = $derived(fromNovaServer(nova.current.status));
</script>

<SideRack>
  <!-- IDENTITY — always-visible anchor above the accordion stack. -->
  <VesselHeader vesselId={() => flight.vesselId} />

  <Accordion>
    <!-- SYSTEM — vessel-wide power/comms/staging overview. -->
    <AccordionSection
      id="system" title="System"
      bind:open={open.system}
      vacant={!has.system}
    >
      {#if hasNovaServer}
        <SystemViewServer bind:hasContent={has.system} />
      {:else if flight.vesselId}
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
      {#if hasNovaServer}
        <CrewViewServer bind:hasContent={has.crew} />
      {:else if flight.vesselId}
        <CrewView vesselId={flight.vesselId} bind:hasContent={has.crew} />
      {/if}
    </AccordionSection>

    <!-- POWER — solar, batteries, fuel cells, RTGs, draw/supply. -->
    <AccordionSection
      id="power" title="Power"
      bind:open={open.power}
      vacant={!has.power}
    >
      {#if hasNovaServer}
        <PowerViewServer bind:hasContent={has.power} />
      {:else if flight.vesselId}
        <PowerViewLegacy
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
      {#if hasNovaServer}
        <ThermalViewServer bind:hasContent={has.thermal} />
      {:else if flight.vesselId}
        <ThermalView vesselId={flight.vesselId} bind:hasContent={has.thermal} />
      {/if}
    </AccordionSection>

    <!-- PROPULSION — engines, gimbals, throttles. -->
    <AccordionSection
      id="prp" title="Propulsion"
      bind:open={open.prp}
      vacant={!has.prp}
    >
      {#if hasNovaServer}
        <PropulsionViewServer bind:hasContent={has.prp} />
      {:else if flight.vesselId}
        <PrpView vesselId={flight.vesselId} bind:hasContent={has.prp} />
      {/if}
    </AccordionSection>

    <!-- LANDING LEGS — out or in, what each bears. The server's only:
         the old mod served none. -->
    {#if hasNovaServer}
      <AccordionSection
        id="legs" title="Landing legs"
        bind:open={open.legs}
        vacant={!has.legs}
      >
        <LegsViewServer bind:hasContent={has.legs} />
      </AccordionSection>
    {/if}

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
      {#if hasNovaServer}
        <ScienceViewServer bind:hasContent={has.science} />
      {:else if flight.vesselId}
        <ScienceView vesselId={flight.vesselId} bind:hasContent={has.science} />
      {/if}
    </AccordionSection>
  </Accordion>
</SideRack>
