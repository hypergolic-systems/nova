<script lang="ts">
  // The tank loadout editor: an instrument of the vessel view's
  // propulsion section in the editor. One row per tank of the craft (a
  // symmetry group loaded alike is one row), each opening to its editor.
  //
  //   › CT-2 Cryogenic Tank ×2          LH₂ + LOX   95%    how full it starts
  //   › FL-T800 Booster Tank ×4  RP1 + LOX, feeds 1   100%   marked to feed another stage
  //   › FL-T400 Fuel Tank          ○ no engine yet   empty  not loaded yet: the server will
  //   › FL-T200 Fuel Tank          emptied by hand   empty  the player's choice: no mark
  //   ⌄ FL-T400 Fuel Tank               RP1 + LOX  100%
  //       ▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮
  //       ...
  //
  // The loadout is the server's craft document (EDITOR_CRAFT) and is
  // changed with SetTankLoadout and LoadTanksForEngine; what a resource or
  // an insulation tier is comes from CATALOG. Nothing here is the mod's
  // topics.
  //
  // A tank starts with nothing in it and is loaded by the server for the
  // first engine that comes to draw from it. Until then its row says so:
  // the grey ring of an advisory (worth knowing, not wrong) and why.

  import { tick } from 'svelte';
  import { tankFill, tankOf } from '../../loadout/build';
  import type { LoadoutModel, TankGroup } from '../../loadout/model';
  import { fmtPercent } from '../../ui/format';
  import StatusMark from '../../ui/StatusMark.svelte';
  import { resourceCode } from './codes';
  import TankEditor from './TankEditor.svelte';

  interface Props {
    model: LoadoutModel;
    /** A part pointed at outside the view (right-clicked in the scene):
     *  its tank opens and comes into view. */
    focusPart?: number | null;
  }
  let { model, focusPart = null }: Props = $props();

  // Through deriveds: the model may be handed over many times a second
  // (see StagingStack).
  const tanks = $derived(model.tanks);
  const status = $derived(model.status);
  const catalog = $derived(model.catalog);
  const stale = $derived(model.stale);
  const pending = $derived(model.pending);
  const refusal = $derived(model.refusal);
  const engines = $derived(model.engines);
  const solidMotors = $derived(model.solidMotors);
  const feedStages = $derived(model.feedStages);

  let open = $state<Record<string, boolean>>({});
  let root = $state<HTMLElement | null>(null);

  $effect(() => {
    const part = focusPart;
    if (!part) return;
    const tank = tankOf(tanks, part);
    if (!tank) return;
    open[tank.key] = true;
    void tick().then(() => root?.querySelector(`[data-tank="${tank.key}"]`)?.scrollIntoView({ block: 'nearest' }));
  });
  // A refusal is said inside the tank's editor: make sure it can be seen.
  $effect(() => {
    if (refusal) open[refusal.tank] = true;
  });

  const mix = (t: TankGroup): string => t.slices.map((s) => resourceCode(s.resource, catalog)).join(' + ');
  // How full it starts: what its slices hold over what they could
  // (TANK-34, as the old editor's figure; TANK-41).
  const fill = (t: TankGroup): string => fmtPercent(tankFill(t.slices));
  const feedNote = (t: TankGroup): string => {
    const n = t.feeds.filter((x) => feedStages.some((f) => f.number === x)).length;
    return n > 0 ? `, feeds ${n} more` : '';
  };
  // An unloaded tank is one no engine draws from: the server would have
  // loaded it otherwise. Which of the two reasons, the craft can say.
  const waiting = $derived(engines.length === 0 ? 'no engine yet' : 'no engine draws from it');
  const unloaded = $derived(tanks.filter((t) => t.uninitialised).reduce((n, t) => n + t.parts.length, 0));
  const emptied = $derived(tanks.filter((t) => t.emptied).reduce((n, t) => n + t.parts.length, 0));
  const partFull = $derived(tanks.filter((t) => t.slices.some((s) => s.amount < s.capacity)).reduce((n, t) => n + t.parts.length, 0));
  const heading = $derived(
    [
      unloaded > 0 ? `${unloaded} not loaded: ${unloaded === 1 ? 'it launches' : 'they launch'} empty` : '',
      emptied > 0 ? `${emptied} emptied by hand` : '',
      partFull > 0 ? `${partFull} ${partFull === 1 ? 'starts' : 'start'} part full` : '',
    ].filter(Boolean).join('; ') || 'every tank launches full',
  );

  const nothing = $derived(
    status === 'offline' ? 'Tank loadouts come from nova-server, and no server address is known.'
    : status === 'waiting' ? 'Waiting for nova-server.'
    : status === 'none' ? 'No craft is open in the editor.'
    : tanks.length === 0 ? 'No tanks on this craft.'
    : '',
  );
</script>

<div class="tl" class:tl--stale={stale} bind:this={root}>
  {#if nothing}
    <p class="tl__nothing">{nothing}</p>
  {:else}
    <div class="tl__head">
      Tank loadout
      <span class="tl__note">{heading}</span>
    </div>
    {#if stale}
      <p class="tl__stale">Connection lost. Loadouts are as last reported and cannot be changed.</p>
    {/if}
    {#each tanks as t (t.key)}
      {@const isOpen = !!open[t.key]}
      <section
        class="tl__tank"
        class:tl__tank--open={isOpen}
        class:tl__tank--unloaded={t.uninitialised}
        data-tank={t.key}
        role="group"
        aria-label={t.title}
        onpointerenter={() => model.highlight(t.parts)}
        onpointerleave={() => model.highlight([])}
      >
        <button type="button" class="tl__row" aria-expanded={isOpen} onclick={() => (open[t.key] = !isOpen)}>
          <svg class="tl__chev" class:tl__chev--open={isOpen} viewBox="0 0 8 8" aria-hidden="true">
            <path d="M2.5 1.5 L5.5 4 L2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" />
          </svg>
          <span class="tl__title" title={t.title}>{t.title}</span>
          {#if t.parts.length > 1 || t.of > 1}
            <span class="tl__n">{t.parts.length > 1 ? (t.parts.length < t.of ? `×${t.parts.length} of ${t.of}` : `×${t.parts.length}`) : `1 of ${t.of}`}</span>
          {/if}
          {#if t.uninitialised}
            <span class="tl__mix tl__why"><StatusMark level="advisory" size={9} />{waiting}</span>
            <span class="tl__used tl__used--empty">empty</span>
          {:else if t.emptied}
            <span class="tl__mix">emptied by hand</span>
            <span class="tl__used tl__used--empty">empty</span>
          {:else}
            <span class="tl__mix">{mix(t)}{feedNote(t)}</span>
            <span class="tl__used" title="How full it starts: litres in it over litres it can hold">{fill(t)}</span>
          {/if}
        </button>
        {#if isOpen}
          <TankEditor
            tank={t}
            {catalog}
            {engines}
            {solidMotors}
            editable={!stale && pending === null}
            pending={pending === t.key}
            refusal={refusal?.tank === t.key ? refusal.text : null}
            onapply={(slices) => model.apply(t, slices)}
            onautomatic={() => model.automatic(t)}
            {feedStages}
            onfeeds={(stages) => model.setFeeds(t, stages)}
            onengine={(engine) => model.loadForEngine(t, engine)}
            ondismiss={model.dismissRefusal}
          />
        {/if}
      </section>
    {/each}
  {/if}
</div>

<style>
  .tl { display: flex; flex-direction: column; min-width: 0; }
  .tl--stale .tl__tank { opacity: 0.55; }
  .tl__nothing { margin: 0; color: var(--nv-fg-3); line-height: 1.4; }
  .tl__stale { margin: 0 0 4px; color: var(--nv-caution); }
  .tl__head { min-height: var(--nv-row); padding: 3px 0; color: var(--nv-fg-2); line-height: 16px; border-bottom: 1px solid var(--nv-rule); }
  .tl__note { margin-left: 6px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }

  .tl__tank { border-bottom: 1px solid var(--nv-rule); }
  .tl__tank:last-child { border-bottom: 0; }

  .tl__row {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    height: var(--nv-row);
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .tl__row:hover { background: var(--nv-raise); }
  .tl__row:focus-visible { outline: 1px solid var(--nv-select); outline-offset: -1px; }
  .tl__chev { flex: 0 0 8px; width: 8px; height: 8px; color: var(--nv-fg-3); transition: transform var(--nv-fast) var(--nv-ease); }
  .tl__chev--open { transform: rotate(90deg); }
  .tl__title { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tl__n { flex: 0 0 auto; color: var(--nv-fg-2); font-weight: 700; white-space: nowrap; }
  .tl__mix { flex: 1 0 auto; text-align: right; color: var(--nv-fg-2); font-size: var(--nv-t-micro); white-space: nowrap; }
  .tl__used { flex: 0 0 38px; text-align: right; font-weight: 700; }
  /* Not loaded: the ring that means "worth knowing", the reason, and the
     word where the figure would be. No colour: nothing is wrong, yet. */
  .tl__why { display: flex; align-items: center; justify-content: flex-end; gap: 5px; }
  .tl__used--empty { font-weight: 400; color: var(--nv-fg-2); }
</style>
