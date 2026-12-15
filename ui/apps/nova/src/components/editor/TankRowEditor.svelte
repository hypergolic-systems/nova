<script lang="ts">
  // Expanded body of a tank row in the editor's Tanks section: one tank
  // (or a symmetry group loaded alike) of nova-server's craft document.
  // Sections under the row:
  //   1. CAPACITY  — stacked segmented bar where each slice is a
  //                  resource allocation, labelled inline. Drag the
  //                  right edge of a slice (or focus it and press Left /
  //                  Right) to grow/shrink it against the trailing
  //                  unused-space tile (`FREE`); right-click the bar to
  //                  add a resource, give a slice to another, or balance
  //                  the tank for an engine.
  //   2. STARTING AMOUNT — one sub-row per slice. The segmented gauge
  //                  IS the slider — drag along its length, or use the
  //                  keys of TANK-57; 0 / F are quick-pegs.
  //   3. THERMAL   — the insulation tier of each slice that boils off,
  //                  with what the tier pointed at would do.
  //   4. BALANCE   — the engines that draw from the tank, the one
  //                  automatic loading takes first, and AUTOMATIC to
  //                  hand the tank back to the server (RESET for a part
  //                  whose contents its definition fixes).
  //   5. FEEDS     — its own stage, and a latch per other stage it can
  //                  be marked as feeding (STAGE-43).
  //
  // Footer carries the loaded propellant mass and a REVERT. Edits to the
  // loadout are made on a working copy and sent as one SetTankLoadout a
  // quarter of a second after the last of them (TANK-42); a drag is sent
  // when it is let go. Balance, Automatic and the feed marks are commands
  // of their own, sent at once. While a change is on its way every
  // control waits; the server's answer is the document, which reseeds
  // the working copy. A refused change puts back what the tank holds and
  // says why, in the server's words, under the tank.
  //
  // No telemetry here: what a resource is and what insulation does come
  // from the server's catalogue; whether a loadout fits is the server's to
  // say. The parent hands commands on to the craft document's model.

  import { onDestroy } from 'svelte';
  import SegmentGauge from '../SegmentGauge.svelte';
  import Chip from '../common/Chip.svelte';
  import { resourceMeta } from '../resource/resource-codes';
  import { ContextMenu, type MenuItem } from '@dragonglass/instruments';
  import {
    addable, amountAt, fillFraction, freeVolume, propellantMass, resourceOf, sliceFootprint,
    tankEngines, tierPreview, withAdded, withAmount, withFootprint, withResource, withTier, without,
  } from '../../loadout/build';
  import type { CatalogDoc, EngineGroup, LoadoutSlice, TankGroup } from '../../loadout/model';
  import { feedStageName, type FeedStage } from '../../staging/model';
  import { startDrag, type Drag } from '../../util/drag';

  interface Props {
    tank: TankGroup;
    catalog: CatalogDoc | undefined;
    /** The craft's liquid engines, first to fire first. */
    engines: EngineGroup[];
    /** How many solid motors the craft has (they load no tank). */
    solidMotors: number;
    /** The craft's stages for propellant, in drain order. */
    feedStages: FeedStage[];
    /** Changes are accepted right now. */
    editable: boolean;
    /** This tank's change is on its way. */
    pending: boolean;
    /** Why this tank's last change was not made, in the server's words. */
    refusal: string | null;
    /** The whole loadout to set (SetTankLoadout); no slices empties it. */
    onApply: (slices: LoadoutSlice[]) => void;
    /** Hand it back to the server (SetTankLoadout, automatic). */
    onAutomatic: () => void;
    /** Balance it for this engine (LoadTanksForEngine). */
    onEngine: (engine: number) => void;
    /** Mark it as feeding these stages (SetTankFeeds). */
    onFeeds: (stages: number[]) => void;
    onDismiss: () => void;
    /** Told whether an edit is waiting that cannot be sent now (changes
     *  are not accepted): the row must stay open until it goes. */
    onHeld?: (held: boolean) => void;
  }
  const {
    tank, catalog, engines, solidMotors, feedStages, editable, pending, refusal,
    onApply, onAutomatic, onEngine, onFeeds, onDismiss, onHeld,
  }: Props = $props();

  const partTitle = $derived(tank.title);
  const volume = $derived(tank.volume);
  // Without the catalogue there are no penalties and no resource list:
  // the loadout can be read, not changed.
  const can = $derived(editable && !!catalog);

  const codeOf = (resource: string): string => {
    const meta = resourceMeta(resource);
    return meta.code !== '?' && meta.color !== resourceMeta('\u0000').color
      ? meta.code
      : resourceOf(resource, catalog)?.abbreviation || meta.code;
  };
  const density = (r: string): number => resourceOf(r, catalog)?.density ?? 0;
  const tiers = $derived(catalog?.tiers ?? []);
  const tierOf = (tier: number) => catalog?.tiers.find((t) => t.tier === tier);
  const tierLabel = (tier: number): string => tierOf(tier)?.abbreviation || `T${tier}`;
  const tierLong = (tier: number): string => tierOf(tier)?.name || `Tier ${tier}`;

  // Compact %/day formatter for boiloff readouts. Three decimals keeps
  // 3.000, 0.300, 0.030, 0.003 in column alignment.
  function fmtFracPctPerDay(frac: number): string {
    return (frac * 100).toFixed(3) + ' %/d';
  }
  // Compact watt formatter — single decimal under 100 W, integer above.
  function fmtW(w: number): string {
    if (Math.abs(w) < 100) return w.toFixed(1);
    return w.toFixed(0);
  }

  // Which (slice, tier) is currently being hover-previewed. One slot
  // for the whole panel — only one mouse, one preview at a time.
  let hovered = $state<{ sliceIdx: number; tier: number } | null>(null);

  // Local working copy of the slice list. Edits land here; the
  // live-apply effect debounce-pushes them up via onApply.
  let slices = $state<LoadoutSlice[]>([]);
  // `propsKey` is the fingerprint the LIVE-APPLY effect compares the
  // current `slices` against to decide whether to dispatch. It's set
  //   (a) by the seed effect when the server's document changes, and
  //   (b) by the live-apply effect right before it dispatches upstream.
  let propsKey = $state<string>('');
  // What the seed effect has already applied. Not reactive on purpose:
  // the seed effect depends only on the tank's slices.
  let lastSyncedProps = '';

  function reseed(): void {
    const incoming = JSON.stringify(tank.slices);
    lastSyncedProps = incoming;
    slices = structuredClone($state.snapshot(tank.slices));
    propsKey = incoming;
    if (pendingApply != null) clearTimeout(pendingApply);
    pendingApply = null;
    saving = false;
  }

  $effect(() => {
    const incoming = JSON.stringify(tank.slices);
    if (incoming !== lastSyncedProps) reseed();
  });

  // A refused change: the working copy goes back to what the tank holds.
  $effect(() => {
    if (refusal) reseed();
  });

  const sumMass = $derived(propellantMass(slices, catalog));
  const sumFootprint = $derived(slices.reduce((a, s) => a + sliceFootprint(s, catalog), 0));
  const unused = $derived(Math.max(0, freeVolume(tank, slices, catalog)));
  const empty = $derived(slices.length === 0);
  const more = $derived(addable(tank, slices, catalog));

  function setContents(i: number, value: number): void {
    slices = withAmount(slices, i, value);
  }
  function removeSlice(i: number): void {
    if (can) slices = without(slices, i);
  }
  function setTier(i: number, tier: number): void {
    if (can && slices[i] && slices[i].tier !== tier) slices = withTier(slices, i, tier, catalog);
  }
  function addResource(name: string): void {
    const next = withAdded(tank, slices, name, catalog);
    if (can && next) slices = next;
  }
  function changeSliceResource(i: number, name: string): void {
    if (can) slices = withResource(slices, i, name, catalog);
  }

  // The set of slices that boil off, paired with their index. Drives the
  // THERMAL section's rows — storables simply don't appear.
  const cryoSlices = $derived.by<Array<{ idx: number; slice: LoadoutSlice }>>(() => {
    const out: Array<{ idx: number; slice: LoadoutSlice }> = [];
    slices.forEach((slice, idx) => {
      if (resourceOf(slice.resource, catalog)?.cryogenic) out.push({ idx, slice });
    });
    return out;
  });
  function stageLabel(stage: number, stages: number): string {
    if (stages === 1) return 'no cooler';
    if (stage === 0) return 'cooler off';
    return stages === 2 ? 'cooler on' : `stage ${stage}`;
  }

  // ---------- CAPACITY-BAR DRAG ----------------------------------
  // Each slice exposes a handle on its right edge. Dragging grows or
  // shrinks ONLY the dragged slice against the trailing FREE pool; the
  // slices after it shift along. The slice keeps its fill fraction
  // (TANK-41). Sent when let go.
  let barEl: HTMLDivElement | null = $state(null);
  let holding = $state(false);
  let live: Drag | null = null;

  function litresAt(clientX: number): number {
    const r = barEl!.getBoundingClientRect();
    return ((clientX - r.left) / Math.max(1, r.width)) * volume;
  }
  function onCapHandlePointerDown(e: PointerEvent, sliceIdx: number): void {
    if (e.button !== 0 || !can || !barEl) return;
    e.preventDefault();
    e.stopPropagation();
    const base = slices;
    const before = base.slice(0, sliceIdx).reduce((a, s) => a + sliceFootprint(s, catalog), 0);
    holding = true;
    live?.stop();
    live = startDrag(e, {
      move: (m) => {
        if (!barEl) return;
        const next = withFootprint(tank, base, sliceIdx, litresAt(m.clientX) - before, catalog);
        // Back where it began (to a tenth of a litre): no change at all,
        // not one rounded to the tenth.
        const same = Math.abs(sliceFootprint(next[sliceIdx], catalog) - sliceFootprint(base[sliceIdx], catalog)) < 0.05;
        slices = same ? base : next;
      },
      end: (done) => {
        live = null;
        if (!done) slices = base;
        holding = false;
      },
    });
  }
  /** The same edge from the keyboard: a hundredth of the tank a press
   *  (Shift: a tenth). */
  function onCapHandleKey(e: KeyboardEvent, sliceIdx: number): void {
    const step = e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1 : 0;
    if (!step || !can) return;
    e.preventDefault();
    e.stopPropagation();
    const now = sliceFootprint(slices[sliceIdx], catalog);
    slices = withFootprint(tank, slices, sliceIdx, now + step * (e.shiftKey ? 0.1 : 0.01) * volume, catalog);
  }

  // ---------- Capacity-bar context menu ---------------------------
  // Right-click on the capacity bar opens a small two-level menu:
  //   • Change to… ▸ / Add resource… ▸ — the fluids the tank may hold
  //     that it does not. Picking one gives the clicked slice its
  //     litres (change) or appends a slice taking what is free (add).
  //   • Balance for… ▸ — the engines that draw from this tank: fill it
  //     with what that engine burns (LoadTanksForEngine).
  // The sub-menu replaces the top-level menu in place.
  let menu = $state<{ items: MenuItem[]; x: number; y: number } | null>(null);

  function openBarMenu(e: MouseEvent): void {
    e.preventDefault();
    e.stopPropagation();
    if (!can) return;
    const sliceEl = (e.target as HTMLElement | null)?.closest('.tre__slice') as HTMLElement | null;
    const isUnused = !!sliceEl?.classList.contains('tre__slice--unused');
    const sliceIdxStr = sliceEl?.getAttribute('data-slice-idx');
    const sliceIdx = sliceIdxStr != null ? parseInt(sliceIdxStr, 10) : -1;
    const x = e.clientX;
    const y = e.clientY;
    const items: MenuItem[] = [];

    const isChange = !isUnused && sliceIdx >= 0;
    if (more.length > 0 && (isChange || unused > 0.05)) {
      items.push({
        label: isChange ? 'Change to… ▸' : 'Add resource… ▸',
        onSelect: () => {
          const sub = more.map((r): MenuItem => ({
            label: r.name,
            onSelect: () => {
              if (isChange) changeSliceResource(sliceIdx, r.name);
              else addResource(r.name);
              menu = null;
            },
          }));
          menu = { items: sub, x, y };
        },
      });
    }
    if (drawing.length > 0 && !tank.fixed) {
      items.push({
        label: 'Balance for… ▸',
        onSelect: () => {
          menu = {
            x, y,
            items: drawing.map((d): MenuItem => ({
              label: d.group.title,
              disabled: d.balanced,
              onSelect: () => { menu = null; balanceFor(d.engine); },
            })),
          };
        },
      });
    }
    if (items.length === 0) return;
    menu = { items, x, y };
  }

  // Portal action: relocate `node` to <body> so descendant
  // `position: fixed` styles resolve against the viewport.
  function portal(node: HTMLElement) {
    document.body.appendChild(node);
    return { destroy() { node.remove(); } };
  }

  // ---------- CONTENTS DRAG --------------------------------------
  // Drag-anywhere on the contents gauge sets the fraction of capacity
  // for that slice. PointerDown seeds an immediate value so a click
  // without movement registers as "set to here". Within half a percent
  // of either end it lands on that end exactly (TANK-57).
  let fillLive: Drag | null = null;
  function fractionFromX(el: HTMLElement, clientX: number): number {
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0) return 0;
    return (clientX - rect.left) / rect.width;
  }
  function onFillPointerDown(e: PointerEvent, sliceIdx: number): void {
    if (e.button !== 0 || !can) return;
    e.preventDefault();
    const el = e.currentTarget as HTMLElement;
    el.focus();
    const base = slices;
    const capacity = base[sliceIdx].capacity;
    holding = true;
    setContents(sliceIdx, amountAt(capacity, fractionFromX(el, e.clientX)));
    fillLive?.stop();
    fillLive = startDrag(e, {
      move: (m) => setContents(sliceIdx, amountAt(capacity, fractionFromX(el, m.clientX))),
      end: (done) => {
        fillLive = null;
        if (!done) slices = base;
        holding = false;
      },
    });
  }
  /** Left and Right a hundredth of the slice, Shift or Page Up and Down
   *  a tenth, Home empty, End full (TANK-57). */
  function onFillKey(e: KeyboardEvent, sliceIdx: number): void {
    const s = slices[sliceIdx];
    if (!s || !can) return;
    const big = e.shiftKey ? 0.1 : 0.01;
    const now = fillFraction(s);
    const to =
      e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? now - big
      : e.key === 'ArrowRight' || e.key === 'ArrowUp' ? now + big
      : e.key === 'PageDown' ? now - 0.1
      : e.key === 'PageUp' ? now + 0.1
      : e.key === 'Home' ? 0
      : e.key === 'End' ? 1
      : null;
    if (to === null) return;
    e.preventDefault();
    e.stopPropagation();
    setContents(sliceIdx, amountAt(s.capacity, Math.round(to * 1000) / 1000));
  }

  // ---------- LIVE APPLY (debounced) -----------------------------
  // Watches the working copy and sends the whole loadout 250 ms after
  // the last edit (TANK-42), not while a drag is held, and only while
  // changes are accepted: one change at a time over the whole editor.
  let pendingApply: number | null = null;
  let saving = $state(false);

  $effect(() => {
    const fingerprint = JSON.stringify(slices);
    if (fingerprint === propsKey) {
      saving = false;
      return;
    }
    saving = true;
    if (pendingApply != null) clearTimeout(pendingApply);
    pendingApply = null;
    if (holding || !can) return;
    pendingApply = window.setTimeout(() => {
      pendingApply = null;
      // Changes stopped being accepted within the pause: wait for them
      // to be again (this effect runs again then).
      if (!can) return;
      propsKey = fingerprint;
      saving = false;
      onApply($state.snapshot(slices).filter((s) => s.capacity > 0));
    }, 250);
  });

  $effect(() => {
    onHeld?.(saving && !can);
  });

  function revert(): void {
    reseed();
  }

  // ---------- BALANCE / AUTOMATIC / FEEDS ------------------------
  /** The engines that draw from this tank, the server's choice first. */
  const drawing = $derived(tankEngines(tank, engines));
  const pctOf = (f: number): string => `${Math.round(f * 100)}%`;
  const mixture = (e: EngineGroup): string => e.propellants.map((x) => `${codeOf(x.resource)} ${pctOf(x.fraction)}`).join(' + ');
  function balanceFor(engine: number): void {
    if (can) onEngine(engine);
  }
  function automatic(): void {
    if (can) onAutomatic();
  }
  /** A solid motor's grain feeds only its motor (ENG-14): no marks. */
  const grain = $derived(tank.holds.length > 0 && tank.holds.every((h) => resourceOf(h, catalog)?.fluid === false));
  const ownStage = $derived(feedStages.find((f) => f.number === tank.leavesWith));
  const otherStages = $derived(feedStages.filter((f) => f.number !== tank.leavesWith));
  /** Marks naming a stage no part now leaves with (STAGE-42). */
  const staleMarks = $derived(tank.feeds.filter((n) => !feedStages.some((f) => f.number === n)));
  function toggleFeed(n: number): void {
    if (can) onFeeds(tank.feeds.includes(n) ? tank.feeds.filter((x) => x !== n) : [...tank.feeds, n]);
  }
  const enginesOf = (f: FeedStage | undefined): string =>
    !f || f.engines.length === 0 ? 'no engine' : f.engines.map((e) => (e.count > 1 ? `${e.title} ×${e.count}` : e.title)).join(', ');

  // Tonnes formatter: 0.00 t / 1.24 t / 12.4 t / 124 t.
  const fmtTonnes = (kg: number): string => {
    const t = kg / 1000;
    if (Math.abs(t) < 0.005) return '0.00';
    if (Math.abs(t) >= 100) return t.toFixed(0);
    if (Math.abs(t) >= 10) return t.toFixed(1);
    return t.toFixed(2);
  };
  const fmtL = (l: number): string => {
    if (Math.abs(l) >= 1000) return Math.round(l).toLocaleString('en-US');
    if (Math.abs(l) >= 100) return l.toFixed(0);
    return l.toFixed(1);
  };

  onDestroy(() => {
    live?.stop();
    fillLive?.stop();
    // An edit still in its pause is sent now: closing the row, or the
    // selection moving on, does not throw it away.
    if (pendingApply != null) {
      clearTimeout(pendingApply);
      pendingApply = null;
      onApply($state.snapshot(slices).filter((s) => s.capacity > 0));
    }
    onHeld?.(false);
  });
</script>

<div class="tre"
     class:tre--pending={pending}
     class:tre--locked={!can}
     data-tank={tank.key}
     aria-busy={pending || saving}
     aria-label={`Tank editor for ${partTitle}`}>
  <!-- CAPACITY stacked bar ---------------------------------------- -->
  <div class="tre__section">
    <div class="tre__section-head">
      <span class="tre__rule"></span>
      <span class="tre__section-title">CAPACITY</span>
      <!-- Total committed footprint (capacity and insulation) vs gross
           volume; without the catalogue insulation cannot be priced, so
           only the volume is given. -->
      <span class="tre__section-meta">
        {#if catalog}{fmtL(sumFootprint)}{' / '}{/if}{fmtL(volume)}<em>L</em>
      </span>
    </div>

    <div class="tre__bar"
         class:tre__bar--unloaded={tank.uninitialised && empty}
         class:tre__bar--emptied={tank.emptied && empty}
         bind:this={barEl}
         data-volume={volume}
         role="presentation"
         oncontextmenu={openBarMenu}>
      {#each slices as s, i (i)}
        {@const meta = resourceMeta(s.resource)}
        {@const fp = sliceFootprint(s, catalog)}
        {@const pct = volume > 0 ? (fp / volume) * 100 : 0}
        <div class="tre__slice"
             class:tre__slice--narrow={pct < 8}
             style:width="{pct}%"
             style:--slice-color={meta.color}
             style:--slice-tint={meta.tint}
             data-slice-idx={i}
             data-code={codeOf(s.resource)}
             data-capacity={Math.round(s.capacity * 10) / 10}
             title="Right-click to change resource">
          <span class="tre__slice-code">{codeOf(s.resource)}</span>
          <span class="tre__slice-cap">{fmtL(s.capacity)}<em>L</em></span>
          {#if can}
            <button type="button"
                    class="tre__slice-x"
                    aria-label="Remove {codeOf(s.resource)}"
                    title="Remove {codeOf(s.resource)}"
                    onclick={() => removeSlice(i)}>×</button>
            <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
            <span class="tre__handle"
                  role="separator"
                  tabindex="0"
                  aria-orientation="vertical"
                  aria-valuenow={Math.round(s.capacity * 10) / 10}
                  aria-label="Drag to resize {codeOf(s.resource)}"
                  onpointerdown={(e) => onCapHandlePointerDown(e, i)}
                  onkeydown={(e) => onCapHandleKey(e, i)}></span>
          {/if}
        </div>
      {/each}
      {#if empty || (catalog && unused > 0.5)}
        <div class="tre__slice tre__slice--unused"
             style:width="{volume > 0 ? (unused / volume) * 100 : 100}%"
             title={more.length > 0 ? 'Right-click to add a resource' : ''}>
          <span class="tre__slice-code">{tank.uninitialised && empty ? 'NOT LOADED' : tank.emptied && empty ? 'EMPTIED' : 'FREE'}</span>
          <span class="tre__slice-cap">{fmtL(unused)}<em>L</em></span>
        </div>
      {/if}
    </div>
    {#if !catalog}
      <p class="tre__why">The catalogue has not arrived from nova-server: the loadout can be read, not changed.</p>
    {/if}
  </div>

  {#if empty}
    <!-- Nothing in it, and why (TANK-22, TANK-56). Not amber: launching
         a tank empty may be what the player wants. -->
    {#if tank.uninitialised}
      <p class="tre__why">
        {#if engines.length === 0}
          There is no engine on the craft yet. This tank is balanced for the first one that comes to draw from it.
        {:else}
          No engine draws from this tank: none leaves the craft in the same stage. It is balanced for one when one does, by attaching one or by changing the staging.
        {/if}
        Left like this it launches empty.{#if more.length > 0} Or fill it by hand: right-click the bar to add a resource.{/if}
      </p>
    {:else}
      <p class="tre__why">
        Nothing in this tank: it was emptied by hand and launches empty. Nothing loads it until it is handed back to
        {tank.fixed ? 'what this part comes with (RESET)' : 'the server (AUTOMATIC)'}, or a resource is added.
      </p>
    {/if}
  {/if}

  <!-- STARTING AMOUNT sliders -------------------------------------- -->
  {#if slices.length > 0}
    <div class="tre__section">
      <div class="tre__section-head">
        <span class="tre__rule"></span>
        <span class="tre__section-title">STARTING AMOUNT</span>
      </div>

      <ul class="tre__contents">
        {#each slices as s, i (i)}
          {@const meta = resourceMeta(s.resource)}
          {@const frac = fillFraction(s)}
          <li class="tre__row" data-code={codeOf(s.resource)}>
            <span class="tre__row-code"
                  style:--slice-color={meta.color}
                  style:--slice-tint={meta.tint}>{codeOf(s.resource)}</span>
            <div class="tre__row-gauge"
                 style:--sg-color-tint={meta.color}
                 style:--sg-glow-tint={meta.glow}
                 style:--sg-tint-tint={meta.tint}
                 onpointerdown={(e) => onFillPointerDown(e, i)}
                 onkeydown={(e) => onFillKey(e, i)}
                 role="slider"
                 tabindex={can ? 0 : -1}
                 aria-disabled={!can}
                 aria-label={`${codeOf(s.resource)} starting amount`}
                 aria-valuemin={0}
                 aria-valuemax={Math.round(s.capacity * 10) / 10}
                 aria-valuenow={Math.round(s.amount * 10) / 10}
                 aria-valuetext="{fmtL(s.amount)} litres, {Math.round(frac * 100)}% of {fmtL(s.capacity)}">
              <SegmentGauge fraction={frac} segments={20} />
            </div>
            <button type="button" class="tre__peg"
                    aria-label="Empty"
                    title="Empty"
                    disabled={!can}
                    onclick={() => setContents(i, 0)}>0</button>
            <button type="button" class="tre__peg"
                    aria-label="Full"
                    title="Full"
                    disabled={!can}
                    onclick={() => setContents(i, s.capacity)}>F</button>
            <span class="tre__row-amount">{fmtL(s.amount)}<em>L</em></span>
            <span class="tre__row-mass" class:tre__row-mass--zero={s.amount * density(s.resource) < 5}>
              {fmtTonnes(s.amount * density(s.resource))}<em>t</em>
            </span>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  <!-- THERMAL section: one row per slice that boils off. The tier
       pointed at (or focused) is previewed before it is chosen; every
       figure is the catalogue's. -->
  {#if cryoSlices.length > 0 && tiers.length > 0}
    <div class="tre__section">
      <div class="tre__section-head">
        <span class="tre__rule"></span>
        <span class="tre__section-title">THERMAL</span>
        <span class="tre__section-sub">insulation · cryocooling</span>
      </div>

      <ul class="tre__therms">
        {#each cryoSlices as { idx, slice } (idx)}
          {@const meta = resourceMeta(slice.resource)}
          {@const hov = hovered?.sliceIdx === idx ? hovered.tier : null}
          {@const previewTier = hov !== null ? hov : slice.tier}
          {@const isPreview = hov !== null && hov !== slice.tier}
          {@const view = tierPreview(slice, previewTier, catalog)}
          <li class="tre__therm-row"
              class:tre__therm-row--previewing={isPreview}
              data-code={codeOf(slice.resource)}>
            <div class="tre__therm-head">
              <span class="tre__row-code"
                    style:--slice-color={meta.color}
                    style:--slice-tint={meta.tint}>{codeOf(slice.resource)}</span>

              <div class="tre__tier-track"
                   role="radiogroup"
                   aria-label={`${codeOf(slice.resource)} insulation tier`}
                   style:--slice-color={meta.color}
                   style:--slice-glow={meta.glow}
                   style:--slice-tint={meta.tint}>
                {#each tiers as t (t.tier)}
                  {@const active = slice.tier === t.tier}
                  <button type="button"
                          class="tre__tier"
                          class:tre__tier--active={active}
                          class:tre__tier--passive={t.coolingMaxStage === 0}
                          role="radio"
                          aria-checked={active}
                          aria-label={t.name}
                          title={t.name}
                          disabled={!can}
                          onpointerenter={() => { hovered = { sliceIdx: idx, tier: t.tier }; }}
                          onpointerleave={() => { if (hovered?.sliceIdx === idx && hovered.tier === t.tier) hovered = null; }}
                          onfocus={() => { hovered = { sliceIdx: idx, tier: t.tier }; }}
                          onblur={() => { if (hovered?.sliceIdx === idx && hovered.tier === t.tier) hovered = null; }}
                          onclick={() => setTier(idx, t.tier)}>
                    <span class="tre__tier-led" aria-hidden="true"></span>
                    <span class="tre__tier-label">{tierLabel(t.tier)}</span>
                    <span class="tre__tier-stage" aria-hidden="true">
                      {#each Array(t.coolingMaxStage) as _, i (i)}
                        <i class="tre__tier-pip"></i>
                      {/each}
                    </span>
                  </button>
                {/each}
              </div>
            </div>

            <!-- What the tier does for this slice: what it holds and the
                 hardware's share of its room, then per cooler stage the
                 boil-off a day, the cooler's power and its heat (TANK-18,
                 TANK-19). Committed tier when nothing is pointed at. -->
            <div class="tre__therm-sub"
                 class:tre__therm-sub--preview={isPreview}>
              <span class="tre__sub-tier"
                    style:--slice-color={meta.color}>{tierLong(previewTier)}</span>
              <span class="tre__sub-field tre__sub-field--boil">
                <span class="tre__sub-label">holds</span>
                <span class="tre__sub-vol">{fmtL(view.capacity)}<em>L</em></span>
              </span>
              <span class="tre__sub-field tre__sub-field--ec">
                <span class="tre__sub-label">hw</span>
                <span class="tre__sub-vol"
                      class:tre__sub-vol--warn={view.hardware > 0.5}>{fmtL(view.hardware)}<em>L</em></span>
              </span>
            </div>
            <ul class="tre__stages" class:tre__therm-sub--preview={isPreview}>
              {#each view.stages as st (st.stage)}
                <li class="tre__stage">
                  <span class="tre__stage-name">{stageLabel(st.stage, view.stages.length)}</span>
                  <span class="tre__sub-pct">{fmtFracPctPerDay(st.boiloffPerDay)}</span>
                  {#if st.stage > 0}
                    <span class="tre__stage-ec">EC {fmtW(st.power)}<em>W</em></span>
                    <span class="tre__stage-heat">heat {fmtW(st.heat)}<em>W</em></span>
                  {/if}
                </li>
              {/each}
            </ul>
          </li>
        {/each}
      </ul>
    </div>
  {/if}

  <!-- BALANCE: the engines that draw from this tank, the server's choice
       first (TANK-45, ENG-24), and the way back to automatic loading. A
       part whose contents are fixed has only RESET (TANK-29). -->
  <div class="tre__section">
    <div class="tre__section-head">
      <span class="tre__rule"></span>
      <span class="tre__section-title">{tank.fixed ? 'CONTENTS' : 'BALANCE'}</span>
      {#if !tank.fixed}<span class="tre__section-sub">what an engine burns, filling the tank</span>{/if}
    </div>
    <ul class="tre__engines">
      {#if tank.fixed}
        <li class="tre__engine tre__engine--auto">
          <span class="tre__engine-note">This part's contents are fixed: it holds what it comes with, and no engine's mixture.</span>
          <span class="tre__chip" class:tre__chip--off={!can}>
            <Chip kind="action" intent="idle" label="RESET" pending={pending} aria-label="Reset" title="Return it to what this part comes with" onclick={automatic} />
          </span>
        </li>
      {:else}
        {#each drawing as e (e.group.key)}
          <li class="tre__engine">
            <span class="tre__engine-what">
              <span class="tre__engine-name" title={e.group.title}>{e.group.title}{#if e.group.parts.length > 1}<em> ×{e.group.parts.length}</em>{/if}</span>
              <span class="tre__engine-meta">{e.group.stage > 0 ? `stage ${e.group.stage}` : 'not staged'} · {mixture(e.group)}</span>
            </span>
            {#if e.balanced}
              <span class="tre__engine-same">BALANCED</span>
            {:else}
              <span class="tre__chip" class:tre__chip--off={!can}>
                <Chip kind="action" intent="ok" label="BALANCE" aria-label="Balance" title="Fill this tank with what {e.group.title} burns, in its proportions. Insulation chosen for a resource that stays is kept." onclick={() => balanceFor(e.engine)} />
              </span>
            {/if}
          </li>
        {:else}
          <li class="tre__engine tre__engine--none">
            No engine draws from this tank{engines.length === 0 && solidMotors > 0 ? ': a solid motor carries its own propellant' : ''}.
          </li>
        {/each}
        <li class="tre__engine tre__engine--auto">
          <span class="tre__engine-note">
            {#if tank.uninitialised}
              Automatic is on: the server balances this tank for the first engine that comes to draw from it.
            {:else if drawing.length > 0}
              Automatic: balanced for {drawing[0].group.title}, the first of {drawing.length === 1 ? 'its engines' : 'these'} to fire.
            {:else}
              Automatic: emptied, to be balanced for the first engine that comes to draw from it.
            {/if}
          </span>
          {#if !tank.uninitialised}
            {#if tank.loadedFor !== 0 && drawing[0]?.balanced}
              <span class="tre__engine-same">AUTO</span>
            {:else}
              <span class="tre__chip" class:tre__chip--off={!can}>
                <Chip kind="action" intent="idle" label="AUTOMATIC" aria-label="Automatic" title="Hand this tank back to the server" onclick={automatic} />
              </span>
            {/if}
          {/if}
        </li>
      {/if}
    </ul>
  </div>

  <!-- FEEDS: its own stage, then a latch per other stage it can be
       marked as feeding, each named by what drops it, with its engines
       (STAGE-43). A solid motor's grain feeds only its motor. -->
  {#if !grain && (otherStages.length > 0 || tank.feeds.length > 0)}
    <div class="tre__section" role="group" aria-label="Which engines this tank feeds">
      <div class="tre__section-head">
        <span class="tre__rule"></span>
        <span class="tre__section-title">FEEDS</span>
        <span class="tre__section-sub">the engines that draw from this tank</span>
      </div>
      <ul class="tre__feeds">
        <li class="tre__feed" data-feed="own">
          <span class="tre__feed-own" aria-hidden="true"></span>
          <span class="tre__feed-what">
            <span class="tre__feed-name">Its own: {ownStage ? feedStageName(ownStage) : 'its stage'}</span>
            <span class="tre__feed-eng">{enginesOf(ownStage)}</span>
          </span>
        </li>
        {#each otherStages as f (f.number)}
          {@const on = tank.feeds.includes(f.number)}
          <li class="tre__feed" data-feed={on ? 'on' : 'off'}>
            <span class="tre__chip" class:tre__chip--off={!can}>
              <Chip kind="latch" intent={on ? 'ok' : 'idle'} pressed={on} label="FEED" minWidth="44px"
                    aria-label={on ? `Stop feeding ${feedStageName(f)}` : `Also feed ${feedStageName(f)}`}
                    title={on ? `Stop feeding ${feedStageName(f)}` : `Also feed the engines of ${feedStageName(f)}`}
                    onclick={() => toggleFeed(f.number)} />
            </span>
            <span class="tre__feed-what">
              <span class="tre__feed-name">Also {feedStageName(f)}</span>
              <span class="tre__feed-eng">{enginesOf(f)}</span>
            </span>
          </li>
        {/each}
        {#each staleMarks as n (n)}
          <li class="tre__feed" data-feed="stale">
            <span class="tre__chip" class:tre__chip--off={!can}>
              <Chip kind="action" intent="idle" label="REMOVE" aria-label="Remove the mark" onclick={() => toggleFeed(n)} />
            </span>
            <span class="tre__feed-what">
              <span class="tre__feed-name">A mark that feeds nothing</span>
              <span class="tre__feed-eng">no stage drops anything under it now</span>
            </span>
          </li>
        {/each}
      </ul>
      <p class="tre__feed-note">Marked tanks drain with the stage they feed, in staging order.</p>
    </div>
  {/if}

  {#if refusal}
    <!-- The server's reason, as it gave it (TANK-43). -->
    <div class="tre__refusal" role="alert">
      <span class="tre__refusal-text">{refusal}</span>
      <Chip kind="action" intent="idle" label="DISMISS" aria-label="Dismiss" title="Dismiss" onclick={onDismiss} />
    </div>
  {/if}

  <!-- FOOTER ------------------------------------------------------- -->
  <div class="tre__footer">
    <span class="tre__footer-mass">
      <span class="tre__label tre__label--dim">Σ MASS</span>
      <span class="tre__footer-mass-value">{catalog ? fmtTonnes(sumMass) : '—'}<em>t</em></span>
      {#if tank.parts.length > 1}<span class="tre__label tre__label--dim">EACH</span>{/if}
      {#if saving || pending}<span class="tre__saving" aria-label="Saving">∙∙∙</span>{/if}
    </span>
    <button type="button" class="tre__revert"
            disabled={JSON.stringify(slices) === propsKey}
            onclick={revert}>REVERT</button>
  </div>
</div>

{#if menu}
  <div use:portal class="tre__menu-portal">
    <ContextMenu items={menu.items} x={menu.x} y={menu.y} onDismiss={() => (menu = null)} />
  </div>
{/if}

<style>
  /* Single-component scope. Indentation depth from the parent panel
     comes from the consuming list's nesting; this body sits flush at
     its parent's content edge with its own internal rhythm. */

  .tre {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 8px 4px 10px 16px;
    border-left: 1px solid var(--line);
    margin-left: 6px;
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--fg);
  }

  /* Section heads carry a leading rule + small caps title + meta. */
  .tre__section {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .tre__section-head {
    display: flex;
    align-items: center;
    gap: 8px;
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.22em;
    color: var(--fg-dim);
  }
  .tre__rule {
    flex: 0 0 12px;
    height: 1px;
    background: var(--line-bright);
  }
  .tre__section-title { flex: 0 0 auto; }
  .tre__section-meta {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0;
    color: var(--accent);
    font-variant-numeric: tabular-nums;
  }
  .tre__section-meta em {
    font-style: normal; font-size: 9px;
    color: var(--fg-dim); margin-left: 3px; letter-spacing: 0.14em;
  }

  /* Stacked capacity bar. Slices are positioned via flex-basis on
     percentage widths; each slice paints its own background ramp from
     its --slice-color so they read as discrete materials side-by-side
     rather than a single tinted strip. The trailing FREE tile uses a
     diagonal hatch so unused volume reads visually different from any
     allocated resource — even at narrow widths. */
  .tre__bar {
    position: relative;
    display: flex;
    align-items: stretch;
    height: 30px;
    border: 1px solid var(--line-bright);
    background:
      linear-gradient(180deg, rgba(0, 0, 0, 0.50) 0%, rgba(0, 0, 0, 0.25) 100%);
    box-shadow: inset 0 1px 0 rgba(0, 0, 0, 0.55);
    user-select: none;
    overflow: hidden;
  }
  .tre__slice {
    position: relative;
    min-width: 0;
    display: flex;
    flex-direction: column;
    justify-content: center;
    align-items: flex-start;
    padding: 0 6px;
    color: var(--fg);
    /* No `overflow: hidden` here. The drag handle is positioned at
       `right: -3px; width: 6px` so half of it extends past the slice
       boundary — and `overflow: hidden` on a parent makes the
       overflowing half non-hit-testable in older Chromium (e.g. the
       CEF version KSP ships). The bar's own overflow: hidden still
       clips at the bar's outer edge, so handles can't escape into the
       panel chrome. Slice-internal text overflow is mitigated by
       `tre__slice--narrow` hiding the L value at small widths. */
    cursor: context-menu;
    background:
      linear-gradient(180deg,
        color-mix(in srgb, var(--slice-color) 28%, transparent) 0%,
        color-mix(in srgb, var(--slice-color) 14%, transparent) 60%,
        color-mix(in srgb, var(--slice-color) 8%,  transparent) 100%),
      var(--slice-tint, transparent);
    box-shadow: inset 1px 0 0 rgba(255, 255, 255, 0.04);
  }
  .tre__slice:first-child { box-shadow: none; }
  .tre__slice--narrow .tre__slice-cap { display: none; }
  .tre__slice--narrow .tre__slice-code { font-size: 9px; }
  .tre__slice-code {
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.16em;
    color: var(--slice-color);
    text-shadow: 0 0 6px color-mix(in srgb, var(--slice-color) 35%, transparent);
    line-height: 1.1;
  }
  .tre__slice-cap {
    font-size: 10px;
    color: var(--fg);
    font-variant-numeric: tabular-nums;
    line-height: 1.1;
  }
  .tre__slice-cap em {
    font-style: normal;
    font-size: 8px;
    color: var(--fg-dim);
    margin-left: 2px;
    letter-spacing: 0.14em;
  }
  .tre__slice-x {
    position: absolute;
    top: 2px;
    right: 8px;
    width: 12px;
    height: 12px;
    line-height: 11px;
    text-align: center;
    color: var(--fg-mute);
    font-size: 12px;
    background: rgba(0, 0, 0, 0.35);
    border: 1px solid transparent;
    opacity: 0;
    transition: opacity 160ms ease, color 160ms ease, border-color 160ms ease;
    cursor: pointer;
  }
  .tre__slice:hover .tre__slice-x { opacity: 0.85; }
  .tre__slice-x:hover { color: var(--alert); border-color: var(--alert); opacity: 1; }

  /* Drag handle: 12 px-wide hit zone straddling the slice's right edge
     (-6 left, +6 right of the boundary). Generous because the boundary
     line itself is only 2 px and KSP's CEF hit-test needs forgiveness.
     Two pieces visualize the affordance ALWAYS so the user can see
     where to grab without hovering first:
       • a 2 px-wide vertical line (accent-dim) sitting on the boundary
       • a small grip pip — 4 px-wide notch in the middle — visible
         against the dim line, snaps to bright accent on hover.
     Hover/active state lifts both pieces to bright accent + glow. */
  .tre__handle {
    position: absolute;
    top: 0;
    bottom: 0;
    right: -6px;
    width: 12px;
    cursor: col-resize;
    z-index: 2;
  }
  .tre__handle::before {
    content: '';
    position: absolute;
    top: 3px;
    bottom: 3px;
    left: 50%;
    margin-left: -1px;
    width: 2px;
    background: var(--accent-dim);
    opacity: 0.55;
    transition: background 160ms ease, opacity 160ms ease, box-shadow 160ms ease;
  }
  .tre__handle::after {
    content: '';
    position: absolute;
    top: 50%;
    left: 50%;
    margin-left: -2px;
    margin-top: -3px;
    width: 4px;
    height: 6px;
    border-left: 1px solid var(--bg-panel-strong);
    border-right: 1px solid var(--bg-panel-strong);
    pointer-events: none;
  }
  .tre__handle:hover::before,
  .tre__handle:active::before {
    background: var(--accent);
    opacity: 1;
    box-shadow: 0 0 6px var(--accent-glow);
  }

  /* Unused-volume tile: diagonal hatch over a darker background. */
  /* Unused-volume tile: diagonal hatch + cursor hint that this is
     interactive (right-click to add a resource). Hover lifts the tile
     into accent territory so it reads as a target. */
  .tre__slice--unused {
    background:
      repeating-linear-gradient(
        45deg,
        rgba(255, 255, 255, 0.025) 0 4px,
        transparent 4px 8px),
      rgba(0, 0, 0, 0.40);
    color: var(--fg-mute);
    cursor: context-menu;
    transition: background 200ms ease, color 200ms ease;
  }
  .tre__slice--unused:hover {
    background:
      repeating-linear-gradient(
        45deg,
        rgba(126, 245, 184, 0.10) 0 4px,
        transparent 4px 8px),
      rgba(126, 245, 184, 0.05);
    color: var(--accent);
  }
  .tre__slice--unused:hover .tre__slice-code {
    color: var(--accent);
    text-shadow: 0 0 5px var(--accent-glow);
  }
  .tre__slice--unused:hover .tre__slice-cap { color: var(--fg); }
  .tre__slice--unused .tre__slice-code {
    color: var(--fg-mute);
    text-shadow: none;
  }
  .tre__slice--unused .tre__slice-cap { color: var(--fg-dim); }
  .tre__slice--unused:focus-visible { outline: 1px solid var(--accent); outline-offset: -2px; }

  /* Contents rows. The gauge is the slider — pointerdown anywhere on
     the row's gauge area sets the value to that x-fraction. The row's
     own background nudges on hover so the row-as-control reads. */
  .tre__contents {
    list-style: none;
    margin: 0; padding: 0;
    display: flex;
    flex-direction: column;
    gap: 0;
  }
  .tre__row {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 4px;
    border-bottom: 1px solid rgba(26, 35, 53, 0.55);
  }
  .tre__row:last-child { border-bottom: 0; }
  .tre__row-code {
    flex: 0 0 36px;
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.14em;
    color: var(--slice-color);
    text-shadow: 0 0 5px color-mix(in srgb, var(--slice-color) 30%, transparent);
    padding: 1px 4px;
    border-left: 2px solid var(--slice-color);
    background: var(--slice-tint, transparent);
  }
  /* Gauge wrapper clips its own glow halo at the wrapper edge so a
     fully-lit rightmost segment doesn't bleed onto the adjacent
     [0] / [F] peg buttons. The padding gives a few pixels of vertical
     room for the glow inside the wrapper before the clip. */
  .tre__row-gauge {
    flex: 1 1 auto;
    min-width: 0;
    cursor: ew-resize;
    padding: 4px 0;
    overflow: hidden;
  }
  .tre__row-gauge:hover :global(.sg) { box-shadow: inset 0 0 0 1px var(--accent-dim); }

  /* Quick-pegs and amount/mass readouts: tabular numerals + tight padding. */
  .tre__peg {
    flex: 0 0 18px;
    height: 18px;
    background: transparent;
    border: 1px solid var(--line);
    color: var(--fg-dim);
    font-family: var(--font-display);
    font-size: 10px;
    line-height: 1;
    letter-spacing: 0.06em;
    cursor: pointer;
    transition: color 160ms ease, border-color 160ms ease;
  }
  .tre__peg:hover {
    color: var(--accent);
    border-color: var(--accent-dim);
  }
  .tre__row-amount {
    flex: 0 0 auto;
    min-width: 56px;
    text-align: right;
    color: var(--fg);
    font-variant-numeric: tabular-nums;
  }
  .tre__row-amount em {
    font-style: normal; font-size: 9px;
    color: var(--fg-dim); margin-left: 3px; letter-spacing: 0.14em;
  }
  .tre__row-mass {
    flex: 0 0 auto;
    min-width: 54px;
    text-align: right;
    color: var(--accent);
    font-variant-numeric: tabular-nums;
  }
  .tre__row-mass--zero { color: var(--fg-mute); }
  .tre__row-mass em {
    font-style: normal; font-size: 9px;
    color: var(--fg-dim); margin-left: 2px; letter-spacing: 0.14em;
  }

  /* ----- THERMAL section ------------------------------------------
     Per-cryo-slice row: code-tile · segmented-tier-track · readout.
     The track reads as one rigid panel-mount control, not four buttons.
     Active blade lights up in the slice's resource colour; inactive
     blades are dim outlines; over-volume tiers carry a hatched alert
     so the gating is visible at a glance without having to click. */
  .tre__section-sub {
    margin-left: auto;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.18em;
    color: var(--fg-mute);
    text-transform: lowercase;
  }
  .tre__therms {
    list-style: none;
    margin: 0; padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  /* Each cryo slice's thermal row is a flex column: primary line on
     top (code + track), stats sub-line below. The sub-line carries the
     numerical readout for the committed or hovered tier — moved out of
     a right-side column so the numbers have room to label themselves
     and reads with the visual grammar of ResourceView's boiloff-sub. */
  .tre__therm-row {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 2px 0 4px;
  }
  .tre__therm-head {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 36px;
  }

  /* The segmented track frame. Single inset bevel, fixed height; the
     blades inside share a 1 px-line divider to read as one control
     panel rather than discrete buttons. Minimum width gives the four
     blades enough breathing room that "BAC" / "HVY" / "MLI" / "ZBO"
     don't crowd their LEDs or stage pips. */
  .tre__tier-track {
    flex: 1 1 auto;
    min-width: 240px;
    display: flex;
    align-items: stretch;
    height: 34px;
    border: 1px solid var(--line-bright);
    background:
      linear-gradient(180deg, rgba(0, 0, 0, 0.55) 0%, rgba(0, 0, 0, 0.32) 100%);
    box-shadow:
      inset 0 1px 0 rgba(0, 0, 0, 0.55),
      inset 0 -1px 0 rgba(255, 255, 255, 0.025);
    overflow: hidden;
    user-select: none;
  }

  /* Individual tier blade. Each carries a top LED telltale (off / dim
     / lit), the tier label centred, and a stage-pip row at the bottom
     edge. The LED is positioned absolutely from the top inside the
     blade's column so its glow doesn't push surrounding layout.
     Font: var(--font-mono) (Azeret Mono — same font part names use).
     The display font (Unica One) at this size in CEF renders muddy;
     mono + uppercase + tracking gives the same caps treatment with
     much crisper antialiasing. */
  .tre__tier {
    position: relative;
    appearance: none;
    background: transparent;
    border: none;
    border-left: 1px solid var(--line);
    padding: 4px 4px 3px;
    flex: 1 1 0;
    min-width: 56px;
    color: var(--fg-dim);
    font-family: var(--font-mono);
    font-weight: 500;
    font-size: 11px;
    line-height: 1;
    letter-spacing: 0.10em;
    text-transform: uppercase;
    text-align: center;
    -webkit-font-smoothing: antialiased;
    -moz-osx-font-smoothing: grayscale;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: flex-end;
    gap: 0;
    transition:
      color 200ms cubic-bezier(0.4, 0, 0.2, 1),
      background 200ms cubic-bezier(0.4, 0, 0.2, 1);
    overflow: hidden;
  }
  .tre__tier:first-of-type { border-left: none; }
  .tre__tier:focus-visible {
    outline: 1px solid var(--accent);
    outline-offset: -2px;
  }

  /* LED telltale: a small dot at the very top of the blade. Off-state
     is a dim hollow ring; hover lifts to dim-fill; active fills in the
     slice colour with a glow. */
  .tre__tier-led {
    position: absolute;
    top: 3px;
    left: 50%;
    transform: translateX(-50%);
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: rgba(0, 0, 0, 0.45);
    border: 1px solid var(--line-bright);
    box-shadow: inset 0 1px 0 rgba(0, 0, 0, 0.45);
    transition:
      background 220ms cubic-bezier(0.4, 0, 0.2, 1),
      border-color 220ms cubic-bezier(0.4, 0, 0.2, 1),
      box-shadow 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tre__tier:hover:not(:disabled) .tre__tier-led {
    border-color: var(--accent-dim);
  }
  .tre__tier-label {
    /* Pin font defensively — flex-column children in CEF have been
       observed inheriting the parent button's font shorthand in
       surprising ways. */
    font-family: var(--font-mono);
    font-weight: 500;
    letter-spacing: inherit;
    text-transform: uppercase;
    margin-top: 9px;
    line-height: 1;
    color: inherit;
    transition: text-shadow 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  /* Stage pips: a tight row at the bottom-right corner. One pip per
     cryocooler stage — empty for passive tiers, single for BAC, double
     for ZBO. Inactive pips are dim outlines, active pips light up in
     the slice colour. */
  .tre__tier-stage {
    position: absolute;
    right: 3px;
    bottom: 2px;
    display: inline-flex;
    gap: 2px;
  }
  .tre__tier-pip {
    width: 3px;
    height: 3px;
    border-radius: 50%;
    background: var(--line-bright);
    transition: background 220ms cubic-bezier(0.4, 0, 0.2, 1),
                box-shadow 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }

  /* Hover (available, not active): wash the blade with a faint
     accent-dim tint and brighten the label. Reads as "this is
     tappable" without competing with the active highlight. */
  .tre__tier:hover:not(:disabled):not(.tre__tier--active) {
    color: var(--fg);
    background: rgba(126, 245, 184, 0.04);
  }

  /* Active blade. Fills in the slice's resource colour at low alpha;
     the LED becomes a lit pip glowing in the same colour. Label
     intensifies and picks up the resource hue with a soft text-shadow.
     A 2-px accent rail at the bottom underlines the choice, anchoring
     it as the committed value (mirrors the contents-row fill-bar
     convention from ResourceView). */
  .tre__tier--active {
    color: var(--slice-color, var(--accent));
    background:
      linear-gradient(180deg,
        color-mix(in srgb, var(--slice-color, var(--accent)) 18%, transparent) 0%,
        color-mix(in srgb, var(--slice-color, var(--accent)) 6%,  transparent) 100%),
      var(--slice-tint, transparent);
    cursor: default;
  }
  .tre__tier--active .tre__tier-label {
    text-shadow: 0 0 6px color-mix(in srgb, var(--slice-color, var(--accent)) 55%, transparent);
  }
  .tre__tier--active .tre__tier-led {
    background:
      radial-gradient(circle at 32% 30%,
        color-mix(in srgb, var(--slice-color, var(--accent)) 30%, white 70%) 0%,
        var(--slice-color, var(--accent)) 60%,
        color-mix(in srgb, var(--slice-color, var(--accent)) 60%, black 40%) 100%);
    border-color: color-mix(in srgb, var(--slice-color, var(--accent)) 60%, white 40%);
    box-shadow:
      0 0 6px color-mix(in srgb, var(--slice-color, var(--accent)) 65%, transparent),
      inset 0 0 0 1px rgba(255, 255, 255, 0.18);
  }
  .tre__tier--active .tre__tier-pip {
    background: var(--slice-color, var(--accent));
    box-shadow: 0 0 4px color-mix(in srgb, var(--slice-color, var(--accent)) 60%, transparent);
  }
  /* Bottom-edge rail anchors the active blade to the track frame —
     subtle horizontal underline in the slice colour. */
  .tre__tier--active::after {
    content: '';
    position: absolute;
    left: 0; right: 0; bottom: 0;
    height: 2px;
    background: var(--slice-color, var(--accent));
    box-shadow: 0 0 6px color-mix(in srgb, var(--slice-color, var(--accent)) 55%, transparent);
    pointer-events: none;
  }

  /* Stats sub-line under each thermal row. CSS grid with named areas
     so geometry is structural (not dependent on browser wrap
     heuristics or font metrics). Row 1 holds the full-width tier
     name, rows 2-3 hold the four stat cells (boil, EC, heat, hw)
     in a 2-column layout. Cell positions are pinned by `grid-area`
     so hover-swapping content can never reflow the layout — only
     the text inside each cell changes. */
  .tre__therm-sub {
    display: grid;
    grid-template-columns: 1fr 1fr;
    grid-template-areas:
      "tier tier"
      "boil ec"
      "heat hw";
    column-gap: 14px;
    row-gap: 3px;
    padding-left: 46px;
    padding-right: 4px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    font-size: 10px;
    line-height: 1.15;
    color: var(--fg-dim);
    -webkit-font-smoothing: antialiased;
    -moz-osx-font-smoothing: grayscale;
  }
  .tre__sub-tier {
    grid-area: tier;
    font-family: var(--font-mono);
    font-weight: 500;
    font-size: 10px;
    letter-spacing: 0.10em;
    text-transform: uppercase;
    color: var(--slice-color, var(--fg-dim));
    text-shadow: 0 0 5px color-mix(in srgb, var(--slice-color, var(--accent)) 22%, transparent);
    transition: color 180ms cubic-bezier(0.4, 0, 0.2, 1),
                text-shadow 180ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .tre__sub-field--boil { grid-area: boil; }
  .tre__sub-field--ec   { grid-area: ec; }
  /* Preview state: tier name swings accent so the player sees at-a-
     glance that this isn't the committed state. */
  .tre__therm-sub--preview .tre__sub-tier {
    color: var(--accent);
    text-shadow: 0 0 6px var(--accent-glow);
  }
  /* Each stat is one field: "LABEL value <unit>". Inline-block + a
     min-width keeps the field's slot constant regardless of which
     number lives there this tick. Pads accommodate the widest value
     each field carries:
       boiloff %/d: "3.000 %/d"     ≈ 60 px
       EC W      : "150 W"          ≈ 42 px
       heat W    : "180 W"          ≈ 42 px
       stores L  : "2,400 L"        ≈ 50 px
       delta L   : "▲ 219 L"        ≈ 60 px (incl. arrow glyph)
     Each value spans (.tre__sub-pct etc.) are inline-block too so
     their internal min-width applies inside the parent field. */
  /* Each stat cell: "LABEL value <unit>". Cells use display: flex so
     the label and value sit on the same baseline. Labels are right-
     aligned in a min-width slot so a hover-swap can't shift the value
     even if the next tier's label is a different length. Values are
     right-aligned so digits column-align across the grid's two cells
     per row. */
  .tre__sub-field {
    display: flex;
    align-items: baseline;
    gap: 6px;
    min-width: 0;
  }
  .tre__sub-label {
    flex: 0 0 32px;
    text-align: right;
    font-family: var(--font-mono);
    font-weight: 500;
    font-size: 9px;
    letter-spacing: 0.08em;
    color: var(--fg-mute);
    text-transform: uppercase;
  }
  .tre__sub-pct,
  .tre__sub-vol {
    flex: 1 1 auto;
    text-align: left;
    min-width: 0;
    white-space: nowrap;
  }
  .tre__sub-pct  { color: var(--warn); }
  .tre__sub-vol  { color: var(--fg); }
  /* Warn-tint the hardware-cost value when the tier carries a
     non-zero penalty, so it reads as a cost at a glance. */
  .tre__sub-vol--warn { color: var(--warn); }
  .tre__therm-sub em {
    font-style: normal; font-size: 8px;
    color: var(--fg-mute); margin-left: 1px; letter-spacing: 0.12em;
  }

  /* Footer: cumulative mass on the left, REVERT on the right.
     Accentuated divider above so the section reads as a tray. */
  .tre__footer {
    display: flex;
    align-items: center;
    gap: 12px;
    padding-top: 6px;
    border-top: 1px solid var(--line);
  }
  .tre__footer-mass {
    display: inline-flex;
    align-items: baseline;
    gap: 6px;
    flex: 1 1 auto;
  }
  .tre__footer-mass-value {
    font-size: 14px;
    color: var(--accent);
    font-variant-numeric: tabular-nums;
    text-shadow: 0 0 6px var(--accent-glow);
  }
  .tre__footer-mass-value em {
    font-style: normal; font-size: 10px;
    color: var(--fg-dim); margin-left: 3px; letter-spacing: 0.14em;
    text-shadow: none;
  }
  .tre__saving {
    color: var(--accent-dim);
    font-size: 12px;
    letter-spacing: 0.4em;
    animation: tre-saving 1.2s ease-in-out infinite;
  }
  @keyframes tre-saving {
    0%, 100% { opacity: 0.35; }
    50%      { opacity: 1; }
  }
  .tre__revert {
    background: transparent;
    border: 1px solid var(--line);
    color: var(--fg-dim);
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.18em;
    padding: 3px 8px;
    cursor: pointer;
    transition: color 160ms ease, border-color 160ms ease, background 160ms ease;
  }
  .tre__revert:hover:not(:disabled) {
    color: var(--warn);
    border-color: var(--warn);
    background: rgba(240, 180, 41, 0.06);
  }
  .tre__revert:disabled { opacity: 0.35; cursor: not-allowed; }

  /* Portal host for the add-resource ContextMenu. Sits at body level
     (via `use:portal`) so the menu's `position: fixed` resolves against
     the viewport. `position: relative` + a high `z-index` creates a new
     stacking context that paints above the FloatingWindow (whose own
     z-index climbs as the user raises it). */
  .tre__menu-portal {
    position: relative;
    z-index: 9999;
  }
  /* ---- Added for nova-server's craft document: what the old editor
     did not have, drawn in its tokens. ---------------------------- */
  .tre--locked .tre__bar { cursor: default; }
  .tre--pending .tre__bar { border-style: dashed; }
  .tre__bar--unloaded { border-style: dashed; }
  .tre__bar--unloaded .tre__slice--unused,
  .tre__bar--emptied .tre__slice--unused { background: transparent; }
  .tre__row-gauge:focus-visible { outline: 1px solid var(--accent); outline-offset: 1px; }
  .tre__handle:focus-visible::before { opacity: 1; background: var(--accent); }
  .tre__peg:disabled { opacity: 0.35; cursor: not-allowed; }
  .tre__tier:disabled { cursor: not-allowed; }

  .tre__why {
    margin: 0;
    color: var(--fg-dim);
    font-family: var(--font-mono);
    font-size: 10px;
    line-height: 1.45;
  }

  .tre__stages {
    list-style: none;
    margin: 2px 0 0;
    padding: 0 4px 0 46px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    font-size: 10px;
    color: var(--fg-dim);
  }
  .tre__stage {
    display: flex;
    flex-wrap: wrap;
    column-gap: 6px;
    align-items: baseline;
    white-space: nowrap;
  }
  .tre__stage > .tre__stage-name { flex: 0 0 54px; }
  .tre__stage > .tre__sub-pct { flex: 0 0 58px; }
  .tre__stage-name { color: var(--fg-mute); }
  .tre__stage-ec { color: var(--accent); }
  .tre__stage-heat { color: color-mix(in srgb, var(--alert) 70%, var(--warn) 30%); }
  .tre__stage em { font-style: normal; color: var(--fg-mute); margin-left: 1px; }

  .tre__engines, .tre__feeds {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .tre__engine, .tre__feed {
    display: flex;
    align-items: center;
    gap: 8px;
    min-height: 22px;
  }
  .tre__engine-what, .tre__feed-what {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .tre__engine-name, .tre__feed-name {
    color: var(--fg);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tre__engine-name em { font-style: normal; color: var(--fg-dim); }
  .tre__engine-meta, .tre__feed-eng {
    font-size: 10px;
    color: var(--fg-dim);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tre__engine-same {
    flex: 0 0 auto;
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.16em;
    color: var(--accent);
  }
  .tre__engine-note {
    flex: 1 1 auto;
    min-width: 0;
    font-size: 10px;
    line-height: 1.4;
    color: var(--fg-dim);
  }
  .tre__engine--none { font-size: 10px; color: var(--fg-mute); }
  .tre__chip { flex: 0 0 auto; display: inline-flex; }
  .tre__chip--off { opacity: 0.35; pointer-events: none; }
  .tre__feed-own {
    flex: 0 0 44px;
    height: 10px;
    display: flex;
    justify-content: center;
  }
  .tre__feed-own::before {
    content: '';
    width: 9px;
    height: 9px;
    background: var(--fg-mute);
  }
  .tre__feed-note { margin: 2px 0 0; font-size: 10px; color: var(--fg-mute); }

  .tre__refusal {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
    border: 1px solid var(--warn);
    color: var(--warn);
    font-size: 10px;
    line-height: 1.35;
  }
  .tre__refusal-text { flex: 1 1 auto; min-width: 0; }
</style>
