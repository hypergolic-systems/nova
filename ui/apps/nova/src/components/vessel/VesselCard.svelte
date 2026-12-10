<script lang="ts">
  // One vessel at a glance: the card that appears when the player points
  // at a vessel in KSP's own tracking station or map view, and stays up
  // for the vessel selected there. It says what the stock UI cannot:
  //
  //   Pelican                                    Lander, 2 crew
  //   Landed on the Mun
  //   PWR  PRP  THM  LSS  COM  CRW  SCI          am I OK?
  //   88%  5h        64d  64%   2
  //   |──────────■──○───────────────             what happens next, when
  //   ■  5h 29m  LH₂ below return reserve
  //   ○   2d 2h  Lunar night begins
  //   LH₂  ▮▮▮▯   2.02 kL  −19.8 L/h  ❘5h 29m    what is running out
  //   EC   ▮▮▮▮    528 kJ  +12.0 W    full 1h
  //
  // It is the rack's first screenful, with the rack's own primitives, at
  // the size of a glance: tiles in their seven fixed places, the horizon
  // strip, the three most urgent notices, the four stores that matter
  // most. Read in the third of a second the pointer rests on a vessel
  // while sweeping across twenty, so nothing in it has to be found: the
  // same thing is always in the same place, and a healthy vessel is a
  // card with no colour in it.
  //
  // Presentation only, and it takes no pointer input: the stock UI under
  // and around it keeps every click.

  import { SUBSYSTEMS, type Notice, type VesselEntry, type VesselSummary } from '../../design/model';
  import { keyStores, orbitLine, storeSeverity, tilesFor } from '../../design/summary';
  import Horizon from '../../ui/Horizon.svelte';
  import NoticeList from '../../ui/NoticeList.svelte';
  import StatusTiles from '../../ui/StatusTiles.svelte';
  import StoreList from '../../ui/StoreList.svelte';

  interface Props {
    /** The fleet-list entry: enough for the identity lines. */
    vessel: VesselEntry;
    /** Tiles, stores and orbit. Arrives a moment after a hover starts
     *  when it has to be subscribed; the card holds its shape until then. */
    summary?: VesselSummary;
    /** This vessel's notices, most urgent first. */
    notices: Notice[];
    ut: number;
    /** False when nothing serves forecasts: an empty list is then "not
     *  known", and the card says so instead of "nothing is coming". */
    forecasts?: boolean;
    /** The selected vessel's card: marked with the selection bar. */
    pinned?: boolean;
  }
  let { vessel, summary, notices, ut, forecasts = true, pinned = false }: Props = $props();

  const STORES = 4;
  const NOTICES = 3;

  const hasSubsystems = $derived(!!summary && SUBSYSTEMS.some((id) => summary.subsystems[id]));
  const tiles = $derived(tilesFor(summary, notices, ut));
  const key = $derived(summary ? keyStores(summary, notices, ut, STORES) : { stores: [], more: 0 });
  // The card lists stores from several subsystems on one ladder; the
  // "where" captions that separate stages in the rack do not apply.
  const stores = $derived(key.stores.map((s) => ({ ...s, where: undefined, children: undefined })));
  const orbit = $derived(summary ? orbitLine(summary.orbit) : '');
  const who = $derived(
    vessel.kind === 'Vessel'
      ? (vessel.crew > 0 ? `${vessel.crew} crew` : '')
      : vessel.crew > 0 ? `${vessel.kind}, ${vessel.crew} crew` : vessel.kind,
  );
</script>

<article class="vc nv nv-panel" class:vc--pinned={pinned} aria-label={vessel.name}>
  <header class="vc__head">
    <div class="vc__line">
      <h3 class="vc__name">{vessel.name}</h3>
      <span class="vc__who">{who}</span>
    </div>
    {#if vessel.situation || orbit}
      <div class="vc__line vc__line--sub">
        <span class="vc__situation">{vessel.situation}</span>
        <span class="vc__orbit">{orbit}</span>
      </div>
    {/if}
  </header>

  {#if hasSubsystems}
    <div class="vc__block"><StatusTiles {tiles} /></div>
  {:else if !summary}
    <!-- Summary on its way: hold the tiles' place so nothing jumps. -->
    <div class="vc__block vc__tiles-hold" aria-hidden="true"></div>
  {/if}

  <div class="vc__block">
    {#if notices.length > 0}
      <Horizon {notices} {ut} />
      <NoticeList {notices} {ut} limit={NOTICES} detail="none" />
    {:else}
      <span class="vc__quiet">
        {forecasts ? 'Nothing scheduled, nothing running out.' : 'No status from the server for this vessel yet.'}
      </span>
    {/if}
  </div>

  {#if stores.length > 0}
    <div class="vc__block vc__stores">
      <StoreList {stores} {ut} captions={false} severityOf={(s) => storeSeverity(s, notices, ut)} />
      {#if key.more > 0}
        <span class="vc__more">{key.more} more {key.more === 1 ? 'store' : 'stores'}</span>
      {/if}
    </div>
  {/if}
</article>

<style>
  .vc {
    width: 360px;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 0 8px;
    /* Takes no input: every click belongs to the game under it. */
    pointer-events: none;
    border-left: 2px solid transparent;
  }
  /* Cyan bar: this is the vessel selected in the game. */
  .vc--pinned { border-left-color: var(--nv-select); }
  .vc__head { padding: 0 10px; display: flex; flex-direction: column; gap: 1px; }
  .vc__line { display: flex; align-items: baseline; justify-content: space-between; gap: var(--nv-s2); min-width: 0; }
  .vc__name {
    margin: 0;
    font-size: var(--nv-t-name);
    line-height: 20px;
    font-weight: 700;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .vc__who { flex: 0 0 auto; color: var(--nv-fg-2); white-space: nowrap; }
  .vc__line--sub { color: var(--nv-fg-2); white-space: nowrap; }
  .vc__situation { overflow: hidden; text-overflow: ellipsis; }
  .vc__orbit { flex: 0 0 auto; color: var(--nv-fg); }
  .vc__block { padding: 0 10px; display: flex; flex-direction: column; gap: 2px; }
  .vc__tiles-hold { height: 35px; background: var(--nv-raise); margin: 0 10px; padding: 0; }
  .vc__quiet { color: var(--nv-fg-3); }
  .vc__stores { padding-top: 5px; border-top: 1px solid var(--nv-rule); }
  /* Nothing in the card can be clicked, so nothing in it is cyan. */
  .vc :global(.nl__more) { color: var(--nv-fg-3); }
  .vc__more { color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
</style>
