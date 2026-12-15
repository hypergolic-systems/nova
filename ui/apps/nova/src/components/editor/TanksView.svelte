<script lang="ts">
  // The tanks of the craft being built, from nova-server's craft document
  // (EDITOR_CRAFT, through the loadout model of `staging/editor.svelte`).
  // Each tank — or symmetry group loaded alike (EDIT-63) — is one
  // collapsible row; expanding it reveals the TankRowEditor body where
  // the capacity of its tanks, starting amounts, insulation, balance and feed
  // marks are edited. Right-click on a tank in the 3-D view scrolls the
  // matching row into focus and forces it expanded (parent passes
  // `focusPartId`).
  //
  // Pattern lifted from PowerView's hierarchical tree: chevron + display-
  // font heading, mono numerics in the totals column, hover wash on rows.
  //
  // The row says what the tank holds ("RP1 + LOX"), how many other stages
  // it is marked to feed, and how full it starts (TANK-34). A tank not
  // loaded yet and one the player emptied read differently (TANK-56); the
  // note under the section heading counts them (TANK-30).

  import { tick } from 'svelte';
  import { tankFill, tankOf } from '../../loadout/build';
  import type { LoadoutModel, TankGroup } from '../../loadout/model';
  import { resourceMeta } from '../resource/resource-codes';
  import TankRowEditor from './TankRowEditor.svelte';

  interface Props {
    /** The craft document's tanks, with their commands. */
    model: LoadoutModel;
    /** Part id from the most recent right-click PAW pulse. When this
     *  changes, the matching row scrolls into view and forces open. */
    focusPartId: string | null;
    /** Reported to the rack so the TANKS accordion section hides when
     *  the ship under construction has no tank parts. */
    hasContent?: boolean;
  }
  let { model, focusPartId, hasContent = $bindable(true) }: Props = $props();

  // Through deriveds: the model's getters are read once per change.
  const tanks = $derived(model.tanks);
  const status = $derived(model.status);
  const catalog = $derived(model.catalog);
  const stale = $derived(model.stale);
  const pending = $derived(model.pending);
  const refusal = $derived(model.refusal);
  const engines = $derived(model.engines);
  const feedStages = $derived(model.feedStages);

  // Feed the rack's vacant-hide: a craft with no tank parts collapses the
  // whole TANKS section out of the accordion flow (Review Focus 4). A
  // status line (no address, waiting, no craft, connection lost) is
  // content: the section is drawn to say it.
  $effect(() => {
    hasContent = status !== 'ready' || tanks.length > 0;
  });

  // Compact per-row summary for the collapsed head: resource codes
  // separated by `+`, e.g. "RP1 + LOX" or "LH2".
  function mixSummary(t: TankGroup): string {
    if (t.tanks.length === 0) return '—';
    const codes = new Set<string>();
    for (const s of t.tanks) codes.add(resourceMeta(s.resource).code);
    return Array.from(codes).join(' + ');
  }
  function feedNote(t: TankGroup): string {
    const n = t.feeds.filter((x) => feedStages.some((f) => f.number === x)).length;
    return n > 0 ? `, feeds ${n} more` : '';
  }
  function count(t: TankGroup): string {
    if (t.parts.length > 1) return t.parts.length < t.of ? `×${t.parts.length} of ${t.of}` : `×${t.parts.length}`;
    return t.of > 1 ? `1 of ${t.of}` : '';
  }
  // An unloaded tank is one no engine draws from: the server would have
  // loaded it otherwise. Which of the two reasons, the craft can say.
  const waiting = $derived(engines.length === 0 ? 'no engine yet' : 'no engine draws from it');
  const parts = (pred: (t: TankGroup) => boolean): number => tanks.filter(pred).reduce((n, t) => n + t.parts.length, 0);
  const note = $derived.by(() => {
    const unloaded = parts((t) => t.uninitialised);
    const emptied = parts((t) => t.emptied);
    const partFull = parts((t) => t.tanks.some((s) => s.amount < s.capacity));
    return [
      unloaded > 0 ? `${unloaded} not loaded: ${unloaded === 1 ? 'it launches' : 'they launch'} empty` : '',
      emptied > 0 ? `${emptied} emptied by hand` : '',
      partFull > 0 ? `${partFull} ${partFull === 1 ? 'starts' : 'start'} part full` : '',
    ].filter(Boolean).join('; ') || 'every tank launches full';
  });

  const nothing = $derived(
    status === 'offline' ? 'NO SERVER ADDRESS'
    : status === 'waiting' ? 'WAITING FOR NOVA-SERVER'
    : status === 'none' ? 'NO CRAFT OPEN'
    : tanks.length === 0 ? 'NO TANKS'
    : '',
  );

  // Per-row expansion state. New rows default to closed; the focus
  // pulse from PawTopic forces a row open, and so does a refusal (it is
  // said inside the tank it is about: TANK-43).
  let expanded = $state<Record<string, boolean>>({});
  // A row whose edit cannot be sent yet stays open until it goes: closing
  // it would throw the edit away (TANK-42).
  let held = $state<Record<string, boolean>>({});
  function toggle(key: string): void {
    if (expanded[key] && held[key]) return;
    expanded[key] = !(expanded[key] ?? false);
  }

  let rowEls = $state<Record<string, HTMLLIElement | null>>({});
  $effect(() => {
    const id = Number(focusPartId);
    if (!focusPartId || !Number.isFinite(id)) return;
    const tank = tankOf(tanks, id);
    if (!tank) return;
    expanded[tank.key] = true;
    void tick().then(() => rowEls[tank.key]?.scrollIntoView?.({ behavior: 'smooth', block: 'nearest' }));
  });
  $effect(() => {
    if (refusal) expanded[refusal.tank] = true;
  });
</script>

{#snippet chev(open: boolean)}
  <svg class="tv__chev" class:tv__chev--open={open}
       viewBox="0 0 8 8" aria-hidden="true">
    <path d="M2.2 1.4 L5.8 4 L2.2 6.6" fill="none" stroke="currentColor"
          stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" />
  </svg>
{/snippet}

<section class="tv">
  {#if nothing}
    <p class="tv__empty">
      <span class="tv__empty-rule"></span>
      <span class="tv__empty-text">{nothing}</span>
      <span class="tv__empty-rule"></span>
    </p>
  {:else}
    <p class="tv__note">{note}</p>
    {#if stale}
      <p class="tv__stale">CONNECTION LOST · loadouts as last reported, not to be changed</p>
    {/if}
    <ul class="tv__rows" class:tv__rows--stale={stale}>
      {#each tanks as t (t.key)}
        {@const isOpen = expanded[t.key] ?? false}
        {@const fill = tankFill(t.tanks)}
        <li class="tv__row"
            bind:this={rowEls[t.key]}
            data-tank={t.key}
            onmouseenter={() => model.highlight(t.parts)}
            onmouseleave={() => model.highlight([])}>
          <button type="button" class="tv__row-head"
                  aria-expanded={isOpen}
                  onclick={() => toggle(t.key)}>
            {@render chev(isOpen)}
            <span class="tv__row-name">{t.title}</span>
            {#if count(t)}<span class="tv__row-count">{count(t)}</span>{/if}
            {#if t.uninitialised}
              <span class="tv__row-mix tv__row-mix--why"><span class="tv__ring" aria-hidden="true"></span>{waiting}</span>
              <span class="tv__row-fill tv__row-fill--empty">empty</span>
            {:else if t.emptied}
              <span class="tv__row-mix">emptied by hand</span>
              <span class="tv__row-fill tv__row-fill--empty">empty</span>
            {:else}
              <span class="tv__row-mix">{mixSummary(t)}{feedNote(t)}</span>
              <span class="tv__row-fill"
                    class:tv__row-fill--low={fill < 0.05}
                    title="How full it starts">
                {Math.round(fill * 100)}<em>%</em>
              </span>
            {/if}
          </button>
          {#if isOpen && t.volume > 0}
            <TankRowEditor
              tank={t}
              {catalog}
              {engines}
              solidMotors={model.solidMotors}
              {feedStages}
              editable={!stale && pending === null}
              pending={pending === t.key}
              refusal={refusal?.tank === t.key ? refusal.text : null}
              onApply={(loadout) => model.apply(t, loadout)}
              onAutomatic={() => model.automatic(t)}
              onEngine={(engine) => model.loadForEngine(t, engine)}
              onFeeds={(stages) => model.setFeeds(t, stages)}
              onDismiss={() => model.dismissRefusal()}
              onHeld={(h) => (held[t.key] = h)}
            />
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .tv {
    display: flex;
    flex-direction: column;
    gap: 0;
  }

  .tv__rows {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
  }

  .tv__row {
    border-bottom: 1px solid rgba(26, 35, 53, 0.55);
  }
  .tv__row:last-child { border-bottom: 0; }

  .tv__row-head {
    appearance: none;
    background: transparent;
    border: none;
    width: 100%;
    padding: 6px 4px;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 8px;
    position: relative;
    transition: background 200ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tv__row-head::before {
    content: '';
    position: absolute;
    left: 0;
    top: 4px;
    bottom: 4px;
    width: 2px;
    background: var(--accent);
    opacity: 0;
    transform: scaleY(0);
    transform-origin: top;
    transition:
      opacity 220ms cubic-bezier(0.4, 0, 0.2, 1),
      transform 280ms cubic-bezier(0.16, 1, 0.3, 1);
  }
  .tv__row-head:hover { background: rgba(126, 245, 184, 0.04); }
  .tv__row-head:hover::before {
    opacity: 0.7;
    transform: scaleY(1);
  }
  .tv__row-head[aria-expanded='true']::before {
    opacity: 0.5;
    transform: scaleY(1);
    background: var(--accent-dim);
  }
  .tv__row-head:focus-visible { outline: none; }

  .tv__chev {
    flex: 0 0 8px;
    width: 8px;
    height: 8px;
    color: var(--fg-mute);
    transition:
      transform 280ms cubic-bezier(0.16, 1, 0.3, 1),
      color 220ms cubic-bezier(0.4, 0, 0.2, 1),
      filter 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tv__chev--open { transform: rotate(90deg); }
  .tv__row-head:hover .tv__chev {
    color: var(--accent);
    filter: drop-shadow(0 0 3px var(--accent-glow));
  }

  .tv__row-name {
    flex: 1 1 auto;
    min-width: 0;
    color: var(--fg);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tv__row-mix {
    flex: 0 0 auto;
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.16em;
    color: var(--fg-dim);
  }
  .tv__row-fill {
    flex: 0 0 auto;
    min-width: 32px;
    text-align: right;
    font-variant-numeric: tabular-nums;
    color: var(--accent);
  }
  .tv__row-fill--low { color: var(--warn); }
  .tv__row-fill em {
    font-style: normal;
    font-size: 9px;
    color: var(--fg-dim);
    margin-left: 2px;
    letter-spacing: 0.14em;
  }

  /* Empty state — same etched-rule pattern PowerView uses. */
  .tv__empty {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 18px 0;
    color: var(--fg-mute);
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.22em;
  }
  .tv__empty-rule {
    flex: 1 1 auto;
    height: 1px;
    background: var(--line);
  }
  .tv__empty-text { flex: 0 0 auto; }
  /* ---- Added for nova-server's craft document. ---------------- */
  .tv__note {
    margin: 2px 0 4px;
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.08em;
    color: var(--fg-dim);
  }
  .tv__stale {
    margin: 0 0 4px;
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.08em;
    color: var(--warn);
  }
  .tv__rows--stale { opacity: 0.55; }
  .tv__row-count {
    flex: 0 0 auto;
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.08em;
    color: var(--fg-dim);
  }
  .tv__row-mix--why { display: inline-flex; align-items: center; gap: 5px; }
  .tv__ring {
    width: 7px;
    height: 7px;
    border: 1px solid var(--fg-mute);
    border-radius: 50%;
  }
  .tv__row-fill--empty { color: var(--fg-dim); font-size: 10px; }
</style>
