<script lang="ts">
  // Editor-scope analogue of the flight VesselPanel. Same chassis — a
  // right-docked SideRack with a stack of multi-open accordion sections
  // beneath a permanent ship-identity header — but the section
  // inventory is decoupled from flight's. Flight sections describe a
  // vessel in operation (PWR/THM/PRP/SCI/…); editor sections describe a
  // vessel under construction.
  //
  // Wired sections, all from nova-server's craft document (EDITOR_CRAFT):
  // STAGING (the staging stack, wide, STAGE-63: the editor's place for
  // setting staging up, first because the tanks' feed marks are read in
  // its terms), TANKS (per-tank loadout editing), POWER (the flight
  // PowerView in editor mode, on the server's preview of the craft's rated
  // figures) and THERMAL (what makes heat against what takes it, from the
  // same preview, THERM-9). The rack runs to the bottom of the screen: the editor has no
  // stager dock under it.
  //
  // Two layout deltas from the flight rack:
  //   • Top inset clears KSP's launch/save/load button row in the
  //     editor's top-right, where the flight rack only had to clear its
  //     own 48-px FlightTopBar.
  //   • A distinct localStorage prefix so the editor rack's width +
  //     collapsed disposition is independent of the flight rack's.

  import { onMount } from 'svelte';
  import type { EditorCraft } from '../../staging/editor.svelte';
  import SideRack from '../SideRack.svelte';
  import Accordion from '../common/Accordion.svelte';
  import AccordionSection from '../common/AccordionSection.svelte';
  import TanksView from './TanksView.svelte';
  import PowerViewEditor from '../power/PowerViewEditor.svelte';
  import ThermalViewEditor from '../thermal/ThermalViewEditor.svelte';
  import CommsViewEditor from './CommsViewEditor.svelte';
  import StagingStack from '../staging/StagingStack.svelte';
  import { stackShown } from '../../staging/model';

  interface Props {
    /** The craft document and its models. */
    craft: EditorCraft;
    /** Part id of the most recent right-click PAW pulse, used by
     *  TanksView to focus + auto-expand the matching tank row. */
    focusPartId: string | null;
  }
  const { craft, focusPartId }: Props = $props();

  // Docks below Nova's editor toolbar (EditorToolbar, 48 px, in place of
  // stock's, which is hidden), as flight's rack docks below FlightTopBar.
  const EDITOR_RACK_TOP = 48;
  // And stops above the tools bar across the bottom (EditorToolsBar, 48 px).
  const EDITOR_RACK_BOTTOM = 48;

  type SectionId = 'staging' | 'tanks' | 'power' | 'thermal' | 'comms';

  const STORAGE_KEY = 'nova.editor.rack.sections';

  // Default disposition: every section open.
  const DEFAULTS: Record<SectionId, boolean> = {
    staging: true,
    tanks: true,
    power: true,
    thermal: true,
    comms: true,
  };

  let open = $state<Record<SectionId, boolean>>({ ...DEFAULTS });

  // Per-section content presence, mirrored from each view's $bindable
  // hasContent. Default true so sections render optimistically on the
  // first frame before the view's $effect runs.
  let has = $state<Record<Exclude<SectionId, 'staging'>, boolean>>({
    tanks: true,
    power: true,
    thermal: true,
    comms: true,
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
      staging: open.staging,
      tanks: open.tanks,
      power: open.power,
      thermal: open.thermal,
      comms: open.comms,
    };
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(snapshot));
    } catch {
      /* quota / disabled — ignore */
    }
  });

  const shipName = $derived(craft.doc?.name ?? '');
</script>

<SideRack top={EDITOR_RACK_TOP} bottom={EDITOR_RACK_BOTTOM} storageKey="nova.editor.rack">
  <!-- IDENTITY — always-visible anchor above the accordion stack.
       Brand differs from flight (`◇ VESSEL · EDIT`) so the rack
       announces its scene context; the ship name comes from the
       craft document, not per-vessel flight state. -->
  <header class="evh">
    <span class="evh__brand">◇ VESSEL · EDIT</span>
    <span class="evh__name" title={shipName || 'Unnamed craft'}>
      {shipName || '—'}
    </span>
  </header>

  <Accordion>
    <!-- STAGING — the firing order, set up here (STAGE-63). Vacant while
         the craft has nothing to stage. -->
    <AccordionSection
      id="staging" title="Staging"
      bind:open={open.staging}
      vacant={!stackShown(craft.staging)}
    >
      <StagingStack model={craft.staging} ops={craft.stagingOps} layout="wide" />
    </AccordionSection>

    <!-- TANKS — per-tank loadout editing. Auto-hides until the ship
         has at least one tank part. -->
    <AccordionSection
      id="tanks" title="Tanks"
      bind:open={open.tanks}
      vacant={!has.tanks}
    >
      <TanksView model={craft.loadout} {focusPartId} bind:hasContent={has.tanks} />
    </AccordionSection>

    <!-- POWER — generation/consumption/storage tree for the design
         under construction. -->
    <AccordionSection
      id="power" title="Power"
      bind:open={open.power}
      vacant={!has.power}
    >
      <PowerViewEditor {craft} bind:hasContent={has.power} />
    </AccordionSection>

    <!-- THERMAL — heat made against what takes it. Vacant while the craft
         has neither. -->
    <AccordionSection
      id="thermal" title="Thermal"
      bind:open={open.thermal}
      vacant={!has.thermal}
    >
      <ThermalViewEditor {craft} bind:hasContent={has.thermal} />
    </AccordionSection>

    <!-- COMMS — antennas and launch relay-mode toggles (COMM-18). -->
    <AccordionSection
      id="comms" title="Comms"
      bind:open={open.comms}
      vacant={!has.comms}
    >
      <CommsViewEditor {craft} bind:hasContent={has.comms} />
    </AccordionSection>
  </Accordion>
</SideRack>

<style>
  /* Ship-identity header — mirrors the flight VesselHeader's etched
     chassis-bay treatment, with an added brand line announcing the
     editor scene. */
  .evh {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 11px 14px 10px 14px;
    background:
      linear-gradient(
        to bottom,
        rgba(126, 245, 184, 0.05) 0%,
        rgba(126, 245, 184, 0.00) 100%
      ),
      linear-gradient(
        to right,
        transparent 0%,
        var(--line-accent) 18%,
        var(--line-accent) 82%,
        transparent 100%
      );
    background-position: top left, bottom left;
    background-size: 100% 100%, 100% 1px;
    background-repeat: no-repeat;
  }

  .evh__brand {
    font-family: var(--font-display);
    font-size: 11px;
    letter-spacing: 0.18em;
    color: var(--accent);
    text-shadow: 0 0 6px var(--accent-glow);
  }

  .evh__name {
    font-family: var(--font-display);
    font-size: 16px;
    line-height: 1.05;
    letter-spacing: 0.12em;
    text-transform: uppercase;
    color: var(--fg-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
