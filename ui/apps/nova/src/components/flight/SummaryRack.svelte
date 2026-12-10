<script lang="ts">
  // The vessel rack, drawn from a vessel summary. Top to bottom, in the
  // order a glance deepens into a look:
  //
  //   1. identity and orbit      which vessel, where
  //   2. status tiles            am I OK?
  //   3. horizon                 what happens next, and when?
  //   4. subsystem sections      closed: one headline each. open: detail.
  //
  // The rack shows the vessel being flown unless the player has picked
  // another from the fleet panel; the simulation runs them all, so any
  // vessel can be inspected and commanded without switching to it.

  import type { Snippet } from 'svelte';
  import { hud, flyVessel, isRemote, noticesFor, selectVessel, sendFleet, shownVessel, commandKey } from '../../design/hud.svelte';
  import {
    SUBSYSTEMS,
    SUBSYSTEM_TITLE,
    noticeDue,
    noticeSeverity,
    type Notice,
    type Severity,
    type Subsystem,
    type SubsystemId,
    type VesselSummary,
  } from '../../design/model';
  import SideRack from '../SideRack.svelte';
  import AccordionSection from '../common/AccordionSection.svelte';
  import VesselHeader from '../vessel/VesselHeader.svelte';
  import Button from '../../ui/Button.svelte';
  import Horizon from '../../ui/Horizon.svelte';
  import NoticeList from '../../ui/NoticeList.svelte';
  import StatusTiles from '../../ui/StatusTiles.svelte';
  import { tilesFor, worstSeverity } from '../../design/summary';
  import { fmtEta, fmtMet } from '../../ui/format';
  import SubsystemBody from './SubsystemBody.svelte';

  interface Props {
    /** Under the identity block, where no vessel is being flown: what
     *  can be done with this vessel (the tracking station's actions). */
    actions?: Snippet<[VesselSummary]>;
    /** Where the rack keeps its width and collapsed state. */
    storageKey?: string;
    /** Offer an alarm on each coming notice: warp will stop for it. */
    alarms?: boolean;
  }
  let { actions, storageKey = 'nova.rack', alarms = false }: Props = $props();

  function toggleAlarm(n: Notice): void {
    sendFleet({ op: 'setAlarm', notice: n.id, on: !n.alarm }).catch(() => {});
  }

  const STORAGE_KEY = 'nova.rack.open';
  let open = $state<Record<SubsystemId, boolean>>({
    pwr: true,
    prp: true,
    thm: false,
    lss: false,
    com: false,
    crw: false,
    sci: false,
  });
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) Object.assign(open, JSON.parse(raw));
  } catch {
    /* unreadable: keep defaults */
  }
  $effect(() => {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(open));
    } catch {
      /* storage unavailable */
    }
  });

  const vessel = $derived(shownVessel());
  const notices = $derived(vessel ? noticesFor(vessel.id) : []);
  const remote = $derived(isRemote());
  const activeName = $derived(hud.world ? hud.world.vessels[hud.world.activeId]?.name : '');

  function bySubsystem(id: SubsystemId): Notice[] {
    return notices.filter((n) => n.subsystem === id);
  }

  const severity = (list: Notice[]): Severity => worstSeverity(list, hud.ut);
  const tiles = $derived(tilesFor(vessel, notices, hud.ut));

  // Closed, a section answers with its usual figure, unless something in
  // it needs action, in which case it says what and when.
  function headline(sub: Subsystem, list: Notice[]): string {
    const sev = severity(list);
    if (sev === 'nominal') return sub.headline(hud.ut, sub);
    const n = list.find((x) => noticeSeverity(x, hud.ut) === sev)!;
    return `${n.title}  ${noticeDue(n, hud.ut) ? 'now' : fmtEta(n.ut! - hud.ut)}`;
  }

  let body = $state<HTMLElement | null>(null);
  function reveal(id: SubsystemId): void {
    open[id] = true;
    queueMicrotask(() => {
      body?.querySelector(`[data-section="${id}"]`)?.scrollIntoView({ block: 'nearest' });
    });
  }
</script>

{#if vessel}
  <SideRack {storageKey}>
    <div bind:this={body}>
      <VesselHeader
        name={vessel.name}
        kind={vessel.kind}
        situation={vessel.situation}
        met={fmtMet(hud.ut - vessel.launchedUt)}
        orbit={vessel.orbit}
      >
        {#snippet banner()}
          {#if remote}
            <div class="remote">
              <span class="remote__text">You are flying {activeName}.</span>
              <Button label="Back" onclick={() => selectVessel(null)} />
              <Button
                primary
                label="Fly this"
                pending={!!hud.pending[commandKey({ op: 'fly', vessel: vessel.id })]}
                onclick={() => flyVessel(vessel.id)}
              />
            </div>
          {:else if actions}
            {@render actions(vessel)}
          {/if}
        {/snippet}
      </VesselHeader>

      <div class="block">
        <StatusTiles {tiles} onpick={reveal} />
      </div>

      {#if notices.length > 0}
        <div class="block block--horizon">
          <Horizon {notices} ut={hud.ut} onpick={(n) => reveal(n.subsystem)} />
          <NoticeList {notices} ut={hud.ut} limit={3} onpick={(n) => reveal(n.subsystem)}>
            {#snippet action(n)}
              {#if alarms && n.ut !== null && n.ut > hud.ut}
                <Button
                  engaged={!!n.alarm}
                  pending={!!hud.pending[commandKey({ op: 'setAlarm', notice: n.id })]}
                  disabled={!!hud.unavailable.setAlarm}
                  title={hud.unavailable.setAlarm ?? (n.alarm ? 'Alarm set: warp stops for this. Click to clear.' : 'Set an alarm: warp will stop for this')}
                  onclick={() => toggleAlarm(n)}
                >
                  <svg viewBox="0 0 10 10" width="9" height="9" aria-label={n.alarm ? 'Alarm set' : 'Set alarm'}>
                    <path d="M5 1 C3.2 1 2.4 2.4 2.4 4 L2.4 6 L1.3 7.4 L8.7 7.4 L7.6 6 L7.6 4 C7.6 2.4 6.8 1 5 1 Z" fill={n.alarm ? 'currentColor' : 'none'} stroke="currentColor" stroke-width="1" />
                    <path d="M4 8.6 h2" stroke="currentColor" stroke-width="1.2" />
                  </svg>
                </Button>
              {/if}
            {/snippet}
          </NoticeList>
        </div>
      {:else}
        <div class="block quiet">
          {hud.world?.forecasts === false ? 'No status from the server for this vessel yet.' : 'Nothing scheduled, nothing running out.'}
        </div>
      {/if}

      {#each SUBSYSTEMS as id (id)}
        {@const sub = vessel.subsystems[id]}
        {#if sub}
          {@const list = bySubsystem(id)}
          <AccordionSection
            {id}
            title={SUBSYSTEM_TITLE[id]}
            bind:open={open[id]}
            severity={severity(list)}
            headline={headline(sub, list)}
            lazy
          >
            <SubsystemBody vesselId={vessel.id} subsystem={sub} notices={list} />
          </AccordionSection>
        {/if}
      {/each}
    </div>
  </SideRack>
{/if}

<style>
  .block { padding: 0 var(--nv-s3) var(--nv-s2); }
  .block--horizon { display: flex; flex-direction: column; gap: 2px; padding-top: 2px; }
  .quiet { color: var(--nv-fg-3); }
  .remote {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 6px;
    padding: 5px 0 0;
    border-top: 1px solid var(--nv-rule);
  }
  .remote__text { flex: 1 1 auto; min-width: 0; color: var(--nv-fg-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
</style>
