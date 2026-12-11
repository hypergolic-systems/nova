<script lang="ts">
  // THE vessel view. Every place Nova shows a vessel shows this, from a
  // VesselViewModel (src/vessel), at one of three depths. Each depth is
  // the one before it with more below; nothing is rearranged on the way
  // down, so what was read at a glance is still where it was.
  //
  //   glance    who and where            identity, situation, orbit
  //             is it OK                 the seven tiles
  //             what happens next        horizon and the top notices
  //             what is running out      the few stores that matter
  //   summary   + what each subsystem says, one headline each
  //   full      + each subsystem opens to its body: stores, supply and
  //               demand, facts, instruments, and the controls
  //
  //   hover card (tracking station, map)        glance
  //   a second vessel docked beside the rack    summary
  //   the rack; the tracking station's          full
  //   selected vessel; the editor
  //
  // A glance and a summary take no pointer input (the game under them
  // keeps every click) and so show nothing in cyan. The view draws no
  // frame: the rack, the card layer and the editor each supply theirs.
  //
  // The editor is a mode of the model, not another view: a craft has no
  // forecasts and nothing flows, so the horizon gives way to one line
  // saying so, and rows show rated figures with no rate or time left.

  import { untrack, type Snippet } from 'svelte';
  import {
    SUBSYSTEMS,
    SUBSYSTEM_TITLE,
    noticeDue,
    noticeSeverity,
    type Notice,
    type Severity,
    type Subsystem,
    type SubsystemId,
  } from '../../design/model';
  import { keyStores, storeSeverity, tilesFor, worstSeverity } from '../../design/summary';
  import Horizon from '../../ui/Horizon.svelte';
  import NoticeList from '../../ui/NoticeList.svelte';
  import StatusMark from '../../ui/StatusMark.svelte';
  import StatusTiles from '../../ui/StatusTiles.svelte';
  import StoreList from '../../ui/StoreList.svelte';
  import { fmtEta, fmtMet } from '../../ui/format';
  import { GLANCE_NOTICES, GLANCE_STORES, type Depth, type VesselViewModel } from '../../vessel/view-model';
  import AccordionSection from '../common/AccordionSection.svelte';
  import FileListModal from '../science/FileListModal.svelte';
  import VesselHeader from './VesselHeader.svelte';
  import VesselSection from './VesselSection.svelte';
  import Instruments from './instruments/Instruments.svelte';

  interface Props {
    model: VesselViewModel;
    depth: Depth;
    /** Where the open sections are remembered (full depth). */
    storageKey?: string;
    /** Under the identity lines: "you are flying another vessel", or
     *  what can be done with this one. Full depth only. */
    banner?: Snippet;
    /** At the end of each coming notice (an alarm bell). Full depth only. */
    noticeAction?: Snippet<[Notice]>;
    /** Sections open until the player says otherwise. */
    defaultOpen?: string[];
    /** A section to open now: something outside the view pointed at it
     *  (a part right-clicked in the editor). */
    focus?: string | null;
  }
  let { model, depth, storageKey = 'nova.rack.open', banner, noticeAction, defaultOpen = [], focus = null }: Props = $props();

  const interactive = $derived(depth === 'full');
  const vessel = $derived(model.vessel);
  const design = $derived(model.mode === 'design');
  const ut = $derived(model.ut);

  // Sections start closed: the glance block above them has already said
  // what is running out, and a section is opened to study or to act.
  let open = $state<Record<string, boolean>>({});
  $effect.pre(() => {
    const key = storageKey;
    let stored: Record<string, boolean> = Object.fromEntries(defaultOpen.map((id) => [id, true]));
    try {
      const raw = localStorage.getItem(key);
      if (raw) stored = { ...stored, ...JSON.parse(raw) };
    } catch {
      /* unreadable: start closed */
    }
    open = stored;
  });
  function setOpen(id: string, value: boolean): void {
    open[id] = value;
    try {
      localStorage.setItem(storageKey, JSON.stringify(open));
    } catch {
      /* storage unavailable */
    }
  }

  // Only a new pointing opens the section: the player may close it again.
  $effect(() => {
    const id = focus;
    if (id) untrack(() => setOpen(id, true));
  });

  const who = $derived(
    design ? 'Design'
    : vessel.kind === 'Vessel' ? (vessel.crew > 0 ? `${vessel.crew} crew` : '')
    : vessel.crew > 0 ? `${vessel.kind}, ${vessel.crew} crew` : vessel.kind,
  );
  const met = $derived(!design && Number.isFinite(vessel.launchedUt) ? fmtMet(ut - vessel.launchedUt) : undefined);

  const hasSubsystems = $derived(SUBSYSTEMS.some((id) => vessel.subsystems[id]));
  const tiles = $derived(tilesFor(vessel, model.notices, ut));
  const key = $derived(keyStores(vessel, model.notices, ut, GLANCE_STORES));
  // Stores from several subsystems on one ladder: no stage captions, no
  // drill-down. The section they belong to is where they open.
  const stores = $derived(key.stores.map((s) => ({ ...s, where: undefined, note: undefined, children: undefined })));

  const bySubsystem = (id: SubsystemId): Notice[] => model.notices.filter((n) => n.subsystem === id);
  const severity = (list: Notice[]): Severity => worstSeverity(list, ut);
  // Closed, a section answers with its usual figure, unless something in
  // it needs action, in which case it says what and when.
  function headline(sub: Subsystem, list: Notice[]): string {
    const sev = severity(list);
    if (sev === 'nominal') return sub.headline(ut, sub);
    const n = list.find((x) => noticeSeverity(x, ut) === sev)!;
    return `${n.title}  ${noticeDue(n, ut) ? 'now' : fmtEta(n.ut! - ut)}`;
  }

  let root = $state<HTMLElement | null>(null);
  function reveal(id: SubsystemId): void {
    if (!interactive) return;
    setOpen(id, true);
    queueMicrotask(() => root?.querySelector(`[data-section="${id}"]`)?.scrollIntoView({ block: 'nearest' }));
  }

  const unserved = $derived(model.unserved.map((id) => SUBSYSTEM_TITLE[id].toLowerCase()));
  const list = (words: string[]): string =>
    words.length <= 1 ? words.join('') : `${words.slice(0, -1).join(', ')} and ${words[words.length - 1]}`;
</script>

<div class="vv vv--{depth}" class:vv--inert={!interactive} inert={!interactive} bind:this={root}>
  <VesselHeader
    name={vessel.name}
    {who}
    situation={vessel.situation}
    {met}
    orbit={vessel.orbit}
    banner={interactive ? banner : undefined}
  />

  {#if hasSubsystems}
    <div class="vv__block"><StatusTiles {tiles} onpick={reveal} /></div>
  {:else if !model.loaded}
    <!-- On its way: hold the tiles' place so nothing jumps. -->
    <div class="vv__block"><div class="vv__hold" aria-hidden="true"></div></div>
  {/if}

  <div class="vv__block vv__next">
    {#if design}
      <!-- A craft that cannot be launched is the one thing a design can
           get wrong before there is a simulation to say so. An empty
           craft is not wrong, only not begun. -->
      {#if model.craft && !model.craft.launchable && !model.craft.empty}
        <div class="vv__launch">
          <StatusMark level="caution" size={9} />
          <span><b>Cannot launch.</b> {model.craft.problem}</span>
        </div>
      {/if}
      <!-- What the server says should be known before launch and does
           not stop one (a tank that would go up empty): the grey ring of
           an advisory, in its words. Not amber: nothing is wrong yet. -->
      {#each model.craft?.notices ?? [] as notice (notice)}
        <div class="vv__notice">
          <StatusMark level="advisory" size={9} />
          <span>{notice}</span>
        </div>
      {/each}
      {#if model.craft && model.craft.looseParts > 0}
        <span class="vv__quiet">{model.craft.looseParts} detached {model.craft.looseParts === 1 ? 'part is' : 'parts are'} not part of the craft.</span>
      {/if}
      <span class="vv__quiet">Rated figures. Rates and forecasts begin at launch.</span>
    {:else if model.notices.length > 0}
      <Horizon notices={model.notices} {ut} onpick={(n) => reveal(n.subsystem)} />
      <NoticeList
        notices={model.notices}
        {ut}
        limit={GLANCE_NOTICES}
        detail={interactive ? 'actionable' : 'none'}
        action={interactive ? noticeAction : undefined}
        onpick={(n) => reveal(n.subsystem)}
      />
    {:else if model.forecasts}
      <span class="vv__quiet">Nothing scheduled, nothing running out.</span>
    {:else}
      <span class="vv__quiet">No forecasts yet: this data source reports none.</span>
    {/if}
  </div>

  {#if stores.length > 0}
    <div class="vv__block vv__stores">
      <StoreList {stores} {ut} captions={false} severityOf={(s) => storeSeverity(s, model.notices, ut)} />
      {#if key.more > 0}
        <span class="vv__more">{key.more} more {key.more === 1 ? 'store' : 'stores'}</span>
      {/if}
    </div>
  {/if}

  {#if depth !== 'glance'}
    {#each SUBSYSTEMS as id (id)}
      {@const sub = vessel.subsystems[id]}
      {#if sub}
        {@const notices = bySubsystem(id)}
        <AccordionSection
          {id}
          title={SUBSYSTEM_TITLE[id]}
          open={interactive && !!open[id]}
          ontoggle={(v) => setOpen(id, v)}
          severity={severity(notices)}
          headline={headline(sub, notices)}
          lazy
        >
          <VesselSection subsystem={sub} {notices} {ut} extras={model.extras[id]} {design} oncontrol={model.control} onhighlight={model.highlight} />
        </AccordionSection>
      {/if}
    {/each}
    {#each model.extraSections as x (x.id)}
      <AccordionSection id={x.id} title={x.title} open={interactive && !!open[x.id]} ontoggle={(v) => setOpen(x.id, v)} headline={x.headline} lazy>
        <Instruments instruments={x.instruments} oncontrol={model.control} />
      </AccordionSection>
    {/each}
    {#if unserved.length > 0}
      <p class="vv__unserved">No data {model.unservedBy ? `from ${model.unservedBy} ` : ''}yet for {list(unserved)}.</p>
    {/if}
  {/if}
</div>

{#if model.files}
  <FileListModal open storageName={model.files.storageName} files={model.files.files} onClose={model.files.close} />
{/if}

<style>
  .vv { display: flex; flex-direction: column; min-width: 0; }
  /* Takes no input: every click belongs to the game under it. And since
     nothing in it can be clicked, nothing in it is cyan. */
  .vv--inert { pointer-events: none; }
  .vv--inert :global(.nl__more) { color: var(--nv-fg-3); }
  /* Nothing opens, so there is no chevron, and the titles stand on the
     same left edge as everything above them. */
  .vv--inert :global(.acs__chev) { display: none; }

  .vv__block { padding: 0 var(--nv-s3) var(--nv-s2); display: flex; flex-direction: column; }
  .vv__next { gap: 2px; padding-top: 2px; }
  .vv__hold { height: 35px; background: var(--nv-raise); }
  .vv__quiet { color: var(--nv-fg-3); }
  .vv__launch { display: flex; align-items: baseline; gap: 6px; color: var(--nv-caution); line-height: 1.35; }
  .vv__launch :global(.sm), .vv__notice :global(.sm) { position: relative; top: 1px; }
  .vv__notice { display: flex; align-items: baseline; gap: 6px; color: var(--nv-fg-2); line-height: 1.35; }
  .vv__stores { padding-top: 5px; border-top: 1px solid var(--nv-rule); }
  .vv__more { color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .vv__unserved { margin: 0; padding: 6px var(--nv-s3) 8px; border-top: 1px solid var(--nv-rule); color: var(--nv-fg-3); }
</style>
