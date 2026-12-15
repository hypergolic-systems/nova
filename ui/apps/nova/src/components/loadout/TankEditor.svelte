<script lang="ts">
  // One tank volume's loadout: how it is divided into tanks, the controls that
  // divide it, what its insulation does, and the engines it can be
  // balanced for. The old editor's design (TankRowEditor on `main`), on
  // nova-server's craft document.
  //
  //   ▮▮▮LH₂ 1800 L▮▮▯▯▯▯▒│▮LOX 760 L▮│ Free 150 L    the tank volume, to scale:
  //                                                     solid as far as it starts
  //                                                     filled, outlined beyond
  //   LH₂  [ 1800 ] L   126 kg            Fill  Change  Remove
  //     starts ▮▮▮▮▮▮▮▮▮▯▯▯▯▯ [ 1200 ] L  67%   Empty  Full
  //        MLI  Heavy MLI  BAC  ZBO
  //        Broad-area cooling          holds 1800 L, hardware 90 L
  //          cooler off   0.300 %/d
  //          stage 1      0.030 %/d   EC 18.2 W   heat 21.4 W
  //   LOX  [  760 ] L   912 kg            Fill  Change  Remove
  //   150 L free of 2.80 kL                 Add  RP1  CH₄  N₂H₄
  //   Dry 350 kg   Propellant 1.04 t   Loaded 1.39 t
  //   Balance for an engine
  //     LV-909 "Terrier"   stage 3, automatic's choice     Balance
  //     LV-T45 "Swivel"    stage 3                  balanced for this
  //     Or leave it to the server ...                    Automatic
  //   Feeds
  //     its own: what stage 2 drops         LV-T45 Engine ×4
  //     [x] also what is never dropped      RE-M3 Mainsail
  //
  // Starting amount (TANK-41). Each tank starts somewhere between empty
  // and full: the old editor's slider, drawn as the vessel view's gauge
  // (white, quarter marks), with Empty and Full at its end and the litres
  // typed exactly if wanted. The bar above draws the same thing to scale,
  // so how full each tank starts reads at a glance. A press on the
  // slider sets the amount under the pointer and a drag follows it; the
  // command goes on release. From the keyboard: Left and Right a
  // hundredth, Shift or Page Up and Down a tenth, Home empty, End full.
  //
  // Feed marks (STAGE-20). A tank feeds the engines that leave the craft
  // with it; it can be marked as feeding the engines of other stages
  // too, one-way. Each stage is named by what drops it in the stack, with
  // its engines, so "the boosters' tanks feed the core" is one switch on
  // the boosters' row.
  //
  // The bar. Each tank is its capacity in its resource's hue and then its
  // insulation, hatched; what is free is a tile that says so. The right
  // edge of a tank is dragged to grow it into what is free or give room
  // back; the tanks after it shift along.
  //
  // Insulation. A change of tier keeps the room the tank takes: what it
  // holds becomes what that room holds under the new tier, so a change
  // always fits. Pointing at a tier (or focusing it) shows what it would
  // be before it is chosen: what the tank would hold, the hardware's
  // share, and for each stage of its cooler the boil-off a day and the
  // cooler's power and heat. The figures are the catalogue's.
  //
  // Balance. Fills the tank volume with what an engine burns, in its
  // proportions; insulation chosen for a resource that stays is kept.
  // Only the engines that draw from this tank are listed, the one the
  // server would choose first. Automatic hands the tank volume back to the
  // server, which balances it for that first engine, or empties it to
  // wait for one.
  //
  // A tank volume starts with nothing in it and the server balances it, once,
  // for the first engine that comes to draw from it. Until then the bar
  // is an empty outline and the editor says why.
  //
  // Every control sends one command and the editor is redrawn from the
  // server's document when it answers. Nothing is shown that the server
  // has not said, except the edge under the pointer while it is dragged
  // and the tier being pointed at. The server decides whether a loadout
  // fits, and its reason is shown if it refuses.

  import { onDestroy } from 'svelte';
  import {
    addable, amountAt, fillFraction, filled, freeVolume, penalty, resourceOf, tankFootprint, tankEngines, tierPreview,
    withAdded, withAmount, withCapacity, withFootprint, withResource, withTier, without, propellantMass,
  } from '../../loadout/build';
  import type { CatalogDoc, EngineGroup, LoadoutTank, TankGroup } from '../../loadout/model';
  import { feedStageName, type FeedStage } from '../../staging/model';
  import { startDrag, type Drag } from '../../ui/drag';
  import { fmtPercent } from '../../ui/format';
  import { qty } from '../../vessel/build';
  import Button from '../../ui/Button.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import { fmtLitres, fmtMass, fmtPerDay, fmtWatts, resourceCode, resourceHue, tierName } from './codes';

  interface Props {
    group: TankGroup;
    catalog: CatalogDoc | undefined;
    /** The craft's liquid engines, first to fire first. */
    engines: EngineGroup[];
    /** How many solid motors the craft has (they load no tank). */
    solidMotors: number;
    /** Changes are accepted right now. */
    editable: boolean;
    /** This tank volume's change is on its way. */
    pending: boolean;
    /** Why this tank volume's last change was not made. */
    refusal: string | null;
    onapply: (tanks: LoadoutTank[]) => void;
    /** Hand it back to automatic loading. */
    onautomatic: () => void;
    /** The craft's stages for propellant, in drain order (its own among
     *  them), and the marking. */
    feedStages: FeedStage[];
    onfeeds: (stages: number[]) => void;
    /** Balance it for this engine (a part id). */
    onengine: (engine: number) => void;
    ondismiss: () => void;
  }
  let { group, catalog, engines, solidMotors, editable, pending, refusal, onapply, onautomatic, feedStages, onfeeds, onengine, ondismiss }: Props = $props();

  // Without the catalogue there are no penalties and no resource list:
  // the loadout can be read, not changed.
  const can = $derived(editable && !!catalog);

  // ---- What is under the pointer while it is held, drawn ahead of the
  // server: the edge being dragged, or the starting amount being set.
  let drag = $state<{ at: number; tanks: LoadoutTank[] } | null>(null);
  let fillDrag = $state<{ at: number; amount: number } | null>(null);
  const shown = $derived.by(() => {
    const base = drag?.tanks ?? group.tanks;
    return fillDrag ? withAmount(base, fillDrag.at, fillDrag.amount) : base;
  });
  let live: Drag | null = null;
  onDestroy(() => live?.stop());

  const free = $derived(freeVolume(group, shown, catalog));
  const pct = (litres: number): string => `${Math.max(0, (litres / group.volume) * 100)}%`;
  const more = $derived(addable(group, group.tanks, catalog));
  const fuel = $derived(propellantMass(shown, catalog));
  const each = $derived(group.parts.length > 1 ? ' each' : '');
  const tiers = $derived(catalog?.tiers ?? []);
  const massOf = (s: LoadoutTank): number => s.amount * (resourceOf(s.resource, catalog)?.density ?? 0);

  // A change is answered in milliseconds. Only one that is not gets words.
  let slow = $state(false);
  $effect(() => {
    if (!pending) {
      slow = false;
      return;
    }
    const timer = setTimeout(() => (slow = true), 400);
    return () => clearTimeout(timer);
  });

  function send(tanks: LoadoutTank[] | null): void {
    changing = null;
    if (tanks && can) onapply(tanks);
  }

  // ---- Capacity: typed, committed with Enter or on leaving the field.
  let typed = $state<Record<number, string>>({});
  function commit(at: number, field: HTMLInputElement): void {
    const text = typed[at];
    delete typed[at];
    // The field shows what the tank holds, not what was typed: if the
    // change is made, the server's document will say so.
    if (group.tanks[at]) field.value = fmtLitres(group.tanks[at].capacity);
    if (text === undefined) return;
    const litres = Number(text.replace(',', '.'));
    // Not a capacity: the field goes back to what the tank holds.
    if (!Number.isFinite(litres) || litres <= 0 || litres === group.tanks[at]?.capacity) return;
    send(withCapacity(group.tanks, at, litres));
  }
  // ---- Starting amount: typed the same way (TANK-41).
  let typedAmount = $state<Record<number, string>>({});
  function commitAmount(at: number, field: HTMLInputElement): void {
    const text = typedAmount[at];
    delete typedAmount[at];
    if (group.tanks[at]) field.value = fmtLitres(group.tanks[at].amount);
    if (text === undefined) return;
    const litres = Number(text.replace(',', '.'));
    if (!Number.isFinite(litres) || litres < 0 || litres === group.tanks[at]?.amount) return;
    send(withAmount(group.tanks, at, litres));
  }
  function onamountkey(e: KeyboardEvent, at: number): void {
    e.stopPropagation();
    if (e.key === 'Enter') (e.currentTarget as HTMLInputElement).blur();
    else if (e.key === 'Escape') {
      delete typedAmount[at];
      (e.currentTarget as HTMLInputElement).blur();
    }
  }
  // ---- Feed marks (STAGE-20, STAGE-42).
  /** A solid motor's grain feeds only its motor (ENG-14): no marks. */
  const grain = $derived(group.holds.length > 0 && group.holds.every((h) => resourceOf(h, catalog)?.fluid === false));
  const ownStage = $derived(feedStages.find((f) => f.number === group.leavesWith));
  const otherStages = $derived(feedStages.filter((f) => f.number !== group.leavesWith));
  /** Marks naming a stage no part of the craft now leaves with: they stay
   *  on the tank and feed nothing (STAGE-42). */
  const staleMarks = $derived(group.feeds.filter((n) => !feedStages.some((f) => f.number === n)));
  function togglefeed(n: number): void {
    if (!can) return;
    onfeeds(group.feeds.includes(n) ? group.feeds.filter((x) => x !== n) : [...group.feeds, n]);
  }
  const enginesOf = (f: FeedStage | undefined): string =>
    !f || f.engines.length === 0 ? 'no engine' : f.engines.map((e) => (e.count > 1 ? `${e.title} ×${e.count}` : e.title)).join(', ');

  // ---- The starting amount: a slider over each tank's capacity.
  function fractionAt(track: HTMLElement, clientX: number): number {
    const r = track.getBoundingClientRect();
    return r.width > 0 ? (clientX - r.left) / r.width : 0;
  }
  function onfilldown(e: PointerEvent, at: number): void {
    if (e.button !== 0 || !can) return;
    e.preventDefault();
    const track = e.currentTarget as HTMLElement;
    track.focus();
    const capacity = group.tanks[at].capacity;
    fillDrag = { at, amount: amountAt(capacity, fractionAt(track, e.clientX)) };
    live?.stop();
    live = startDrag(e, {
      move: (m) => {
        if (fillDrag) fillDrag = { at, amount: amountAt(capacity, fractionAt(track, m.clientX)) };
      },
      end: (done) => {
        live = null;
        const d = fillDrag;
        fillDrag = null;
        if (done && d && group.tanks[at] && d.amount !== group.tanks[at].amount) send(withAmount(group.tanks, at, d.amount));
      },
    });
  }
  function onfillkey(e: KeyboardEvent, at: number): void {
    const s = group.tanks[at];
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
    const amount = amountAt(s.capacity, Math.round(to * 1000) / 1000);
    if (amount !== s.amount) send(withAmount(group.tanks, at, amount));
  }

  function onkey(e: KeyboardEvent, at: number): void {
    // Keys typed here are numbers, not game or page shortcuts.
    e.stopPropagation();
    if (e.key === 'Enter') (e.currentTarget as HTMLInputElement).blur();
    else if (e.key === 'Escape') {
      delete typed[at];
      (e.currentTarget as HTMLInputElement).blur();
    }
  }

  // ---- Another resource in a tank's place.
  let changing = $state<number | null>(null);

  // ---- Dragging the right edge of a tank.
  let bar = $state<HTMLElement | null>(null);
  function litresAt(clientX: number): number {
    const r = bar!.getBoundingClientRect();
    return ((clientX - r.left) / Math.max(1, r.width)) * group.volume;
  }
  function ondown(e: PointerEvent, at: number): void {
    if (e.button !== 0 || !can) return;
    e.preventDefault();
    live?.stop();
    live = startDrag(e, {
      move: (m) => {
        if (!bar) return;
        const before = group.tanks.slice(0, at).reduce((a, s) => a + tankFootprint(s, catalog), 0);
        drag = { at, tanks: withFootprint(group, group.tanks, at, litresAt(m.clientX) - before, catalog) };
      },
      end: (done) => {
        live = null;
        const d = drag;
        drag = null;
        if (done && d && d.tanks.some((s, i) => s.capacity !== group.tanks[i]?.capacity)) send(d.tanks);
      },
    });
  }
  /** The same edge from the keyboard: a hundredth of the tank volume a press. */
  function onhandlekey(e: KeyboardEvent, at: number): void {
    const step = e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1 : 0;
    if (!step || !can) return;
    e.preventDefault();
    const now = tankFootprint(group.tanks[at], catalog);
    const next = withFootprint(group, group.tanks, at, now + step * (e.shiftKey ? 0.1 : 0.01) * group.volume, catalog);
    if (next.some((s, i) => s.capacity !== group.tanks[i].capacity)) send(next);
  }

  const insulation = (s: LoadoutTank): number => s.capacity * penalty(s.tier, catalog);

  // ---- Insulation: the tier pointed at, before it is chosen.
  let pointed = $state<{ at: number; tier: number } | null>(null);
  const point = (at: number, tier: number): void => {
    pointed = { at, tier };
  };
  const unpoint = (at: number, tier: number): void => {
    if (pointed?.at === at && pointed.tier === tier) pointed = null;
  };
  function stageLabel(stage: number, stages: number): string {
    if (stages === 1) return 'no cooler';
    if (stage === 0) return 'cooler off';
    return stages === 2 ? 'cooler on' : `stage ${stage}`;
  }

  // ---- Engines.
  const pctOf = (f: number): string => `${Math.round(f * 100)}%`;
  const mixture = (e: EngineGroup): string => e.propellants.map((x) => `${resourceCode(x.resource, catalog)} ${pctOf(x.fraction)}`).join(' + ');
  /** The engines that draw from this tank, the server's choice first. */
  const drawing = $derived(tankEngines(group, engines));
</script>

<div class="te" class:te--pending={pending} aria-busy={pending}>
  <!-- The tank volume, to scale. Each tank is solid as far as it starts filled
       and outlined beyond: filled against capacity reads at a glance. -->
  <div class="te__bar" class:te__bar--unloaded={group.uninitialised} class:te__bar--emptied={group.emptied} bind:this={bar}>
    {#if group.uninitialised}<span class="te__nothing">Nothing in it yet</span>{/if}
    {#if group.emptied}<span class="te__nothing">Emptied by hand</span>{/if}
    {#each shown as s, i (s.resource)}
      {@const f = fillFraction(s)}
      <div
        class="te__seg"
        style:width={pct(tankFootprint(s, catalog))}
        style:--hue={resourceHue(s.resource)}
        title="{s.resource}: starts with {fmtLitres(s.amount)} of {fmtLitres(s.capacity)} L{insulation(s) > 0 ? `, and ${fmtLitres(insulation(s))} L of insulation` : ''}"
      >
        <span class="te__fill" style:flex-grow={s.capacity}>
          <span class="te__amt" style:width="{f * 100}%"></span>
          <!-- The label twice: light over the outline, dark over the
               solid fill, each cut to its part, so it reads across both. -->
          <span class="te__label" aria-hidden="true">
            <span class="te__code">{resourceCode(s.resource, catalog)}</span>
            <span class="te__cap">{fmtLitres(s.capacity)} L</span>
          </span>
          <span class="te__label te__label--ink" style:clip-path="inset(0 {100 - f * 100}% 0 0)">
            <span class="te__code">{resourceCode(s.resource, catalog)}</span>
            <span class="te__cap">{fmtLitres(s.capacity)} L</span>
          </span>
        </span>
        {#if insulation(s) > 0}<span class="te__ins" style:flex-grow={insulation(s)}></span>{/if}
        <button
          type="button"
          class="te__grip"
          class:te__grip--on={drag?.at === i}
          disabled={!can}
          aria-label="Right edge of {s.resource}: Left and Right move it"
          onpointerdown={(e) => ondown(e, i)}
          onkeydown={(e) => onhandlekey(e, i)}
        ></button>
      </div>
    {/each}
    {#if !group.uninitialised && !group.emptied && catalog && free > 0.5}
      <div class="te__freetile" title="{fmtLitres(free)} L of the tank volume is free">
        <!-- Said in the tile where there is room for the words; the line under the tanks says it always. -->
        {#if free / group.volume >= 0.2}<span>Free</span> <span class="te__cap">{fmtLitres(free)} L</span>{/if}
      </div>
    {/if}
  </div>

  {#each shown as s, i (s.resource)}
    {@const r = resourceOf(s.resource, catalog)}
    {@const f = fillFraction(s)}
    <div class="te__tank">
      <div class="te__line">
        <span class="te__swatch" style:background={resourceHue(s.resource)}></span>
        <span class="te__name" title={s.resource}>{resourceCode(s.resource, catalog)}</span>
        <input
          class="te__input"
          type="text"
          inputmode="decimal"
          spellcheck="false"
          autocomplete="off"
          aria-label="{s.resource} capacity, litres"
          disabled={!can}
          value={typed[i] ?? fmtLitres(s.capacity)}
          oninput={(e) => (typed[i] = e.currentTarget.value)}
          onblur={(e) => commit(i, e.currentTarget)}
          onkeydown={(e) => onkey(e, i)}
        />
        <span class="te__unit">L</span>
        <span class="te__with" title="What this tank weighs at launch">{catalog ? fmtMass(massOf(s)) : ''}</span>
        <Button label="Fill" disabled={!can || free < 0.1} title="Grow this tank into what is free" onclick={() => send(filled(group, group.tanks, i, catalog))} />
        {#if !group.fixed}
          <Button
            label="Change"
            disabled={!can || more.length === 0}
            title="Give this tank's room to another resource"
            onclick={() => (changing = changing === i ? null : i)}
          />
        {/if}
        <!-- The last tank can go too: a tank volume with no tanks is empty by
             the player's choice (TANK-39), and nothing loads it again. -->
        <Button
          label="Remove"
          disabled={!can}
          onclick={() => send(without(group.tanks, i))}
        />
      </div>
      <!-- The starting amount (TANK-41): a slider over the tank's capacity. -->
      <div class="te__line te__start">
        <span class="te__startlabel">starts</span>
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <div
          class="te__track"
          class:te__track--held={fillDrag?.at === i}
          role="slider"
          tabindex={can ? 0 : -1}
          aria-label="{s.resource} starting amount"
          aria-valuemin={0}
          aria-valuemax={Math.round(s.capacity * 10) / 10}
          aria-valuenow={Math.round(s.amount * 10) / 10}
          aria-valuetext="{fmtLitres(s.amount)} litres, {fmtPercent(f)} of {fmtLitres(s.capacity)}"
          aria-disabled={!can}
          onpointerdown={(e) => onfilldown(e, i)}
          onkeydown={(e) => onfillkey(e, i)}
        >
          <span class="te__trackfill" style:transform="scaleX({f.toFixed(4)})"></span>
          <span class="te__thumb" style:left="{f * 100}%"></span>
        </div>
        <input
          class="te__input te__input--amount"
          type="text"
          inputmode="decimal"
          spellcheck="false"
          autocomplete="off"
          aria-label="{s.resource} starting amount, litres"
          disabled={!can}
          value={typedAmount[i] ?? fmtLitres(s.amount)}
          oninput={(e) => (typedAmount[i] = e.currentTarget.value)}
          onblur={(e) => commitAmount(i, e.currentTarget)}
          onkeydown={(e) => onamountkey(e, i)}
        />
        <span class="te__unit">L</span>
        <span class="te__pct">{fmtPercent(f)}</span>
        <Button label="Empty" disabled={!can || s.amount === 0} title="Launch with none of it" onclick={() => send(withAmount(group.tanks, i, 0))} />
        <Button label="Full" disabled={!can || s.amount === s.capacity} title="Launch with the tank full" onclick={() => send(withAmount(group.tanks, i, s.capacity))} />
      </div>
      {#if changing === i}
        <div class="te__line te__change">
          <span class="te__add">Change {resourceCode(s.resource, catalog)} to</span>
          {#each more as m (m.name)}
            <Button label={resourceCode(m.name, catalog)} title="{m.name}, in the {fmtLitres(s.capacity)} L this tank has" disabled={!can} onclick={() => send(withResource(group.tanks, i, m.name, catalog))} />
          {/each}
        </div>
      {/if}
      {#if r?.cryogenic && tiers.length > 0}
        {@const at = pointed?.at === i ? pointed.tier : s.tier}
        {@const view = tierPreview(group.tanks[i] ?? s, at, catalog)}
        <!-- Insulation: a choice of one. Under it, the tier pointed at, or
             else the one the tank has: what the tank holds under it,
             the hardware's share of the room, and what each stage of its
             cooler loses and draws. -->
        <div class="te__therm">
          <div class="te__tiers" role="radiogroup" aria-label="{s.resource} insulation">
            {#each tiers as t (t.tier)}
              <button
                type="button"
                class="te__tier"
                class:te__tier--on={t.tier === s.tier}
                role="radio"
                aria-checked={t.tier === s.tier}
                disabled={!can}
                title={tierName(t.tier, catalog).long}
                onpointerenter={() => point(i, t.tier)}
                onpointerleave={() => unpoint(i, t.tier)}
                onfocus={() => point(i, t.tier)}
                onblur={() => unpoint(i, t.tier)}
                onclick={() => t.tier !== s.tier && send(withTier(group.tanks, i, t.tier, catalog))}
              >{tierName(t.tier, catalog).short}</button>
            {/each}
          </div>
          <div class="te__tierinfo" class:te__tierinfo--preview={at !== s.tier}>
            <div class="te__tierhead">
              <span class="te__tiername">{tierName(at, catalog).long}</span>
              <span class="te__tierroom">holds {fmtLitres(view.capacity)} L{view.hardware > 0.05 ? `, hardware ${fmtLitres(view.hardware)} L` : ''}</span>
            </div>
            {#each view.stages as st (st.stage)}
              <div class="te__stage">
                <span class="te__stagename">{stageLabel(st.stage, view.stages.length)}</span>
                <span class="te__stagefig">{fmtPerDay(st.boiloffPerDay)}</span>
                <span class="te__stagefig">{st.stage > 0 ? `EC ${fmtWatts(st.power)} W` : ''}</span>
                <span class="te__stagefig">{st.stage > 0 ? `heat ${fmtWatts(st.heat)} W` : ''}</span>
              </div>
            {/each}
          </div>
        </div>
      {/if}
    </div>
  {:else}
    {#if group.uninitialised}
      <!-- Not loaded, and why. An unloaded tank is one no engine draws
           from: the server would have balanced it otherwise. -->
      <p class="te__why">
        {#if engines.length === 0}
          There is no engine on the craft yet. This tank is balanced for the first one that comes to draw from it.
        {:else}
          No engine draws from this tank: none leaves the craft in the same stage. It is balanced for one when one does, by attaching one or by changing the staging.
        {/if}
        Left like this it <b>launches empty</b>.
      </p>
    {:else}
      <p class="te__why">
        Nothing in this tank: it was <b>emptied by hand</b> and launches empty. Nothing loads it until it is handed back to
        {group.fixed ? 'what this part comes with (Reset)' : 'the server (Automatic)'}, or something is added.
      </p>
    {/if}
  {/each}

  <div class="te__line te__free">
    <span class="te__freetext" class:te__over={!!catalog && free < -0.05}>
      {#if !catalog}
        <!-- What is free depends on the insulation, which only the catalogue prices. -->
        A tank volume of {qty(group.volume, 'L')}
      {:else}
        {free < -0.05 ? `${fmtLitres(-free)} L over` : `${fmtLitres(Math.max(0, free))} L free`} of {qty(group.volume, 'L')}
      {/if}
    </span>
    {#if more.length > 0}
      <span class="te__add">{group.uninitialised ? 'Or fill it by hand' : 'Add'}</span>
      {#each more as r (r.name)}
        <Button
          label={resourceCode(r.name, catalog)}
          title="Add {r.name}, taking what is free"
          disabled={!can || free < 0.1}
          onclick={() => send(withAdded(group, group.tanks, r.name, catalog))}
        />
      {/each}
    {/if}
  </div>

  <div class="te__line te__mass">
    <span>Dry <b>{fmtMass(group.dryMass)}</b></span>
    <span>Propellant <b>{catalog ? fmtMass(fuel) : '—'}</b></span>
    <span>Loaded <b>{catalog ? fmtMass(group.dryMass + fuel) : '—'}</b>{each}</span>
  </div>

  {#if group.fixed}
    <!-- Its contents are the definition's: no engine, no other resource. -->
    <div class="te__engines">
      <div class="te__line">
        <span class="te__eng-note">This part's contents are fixed: it is not balanced for an engine, and holds nothing else.</span>
        <Button label="Reset" disabled={!can} title="Return it to what this part comes with" onclick={() => can && onautomatic()} />
      </div>
    </div>
  {:else}
    <div class="te__engines">
      <div class="te__eng-head">
        Balance for an engine
        <span class="te__eng-sub">what it burns, filling the tank</span>
      </div>
      {#each drawing as e (e.group.key)}
        <div class="te__engine">
          <span class="te__eng-what">
            <span class="te__eng-name">
              <span class="te__eng-title" title={e.group.title}>{e.group.title}</span>
              {#if e.group.parts.length > 1}<span class="te__eng-n">×{e.group.parts.length}</span>{/if}
            </span>
            <span class="te__eng-meta">
              <span class="te__eng-stage">{e.group.stage > 0 ? `stage ${e.group.stage}` : 'not staged'}</span>
              <span class="te__eng-mix">{mixture(e.group)}</span>
            </span>
          </span>
          {#if e.balanced}
            <span class="te__eng-same">balanced for this</span>
          {:else}
            <Button
              label="Balance"
              disabled={!can}
              title="Fill this tank with what {e.group.title} burns, in its proportions. Insulation chosen for a resource that stays is kept."
              onclick={() => can && onengine(e.engine)}
            />
          {/if}
        </div>
      {:else}
        <p class="te__eng-none">
          No engine draws from this tank{engines.length === 0 && solidMotors > 0 ? ': a solid motor carries its own propellant' : ''}.
        </p>
      {/each}
      <div class="te__engine te__engine--auto">
        <span class="te__eng-auto">
          {#if group.uninitialised}
            Automatic is on: the server balances this tank for the first engine that comes to draw from it.
          {:else if drawing.length > 0}
            Automatic leaves it to the server: balanced for {drawing[0].group.title}, the first of {drawing.length === 1 ? 'its engines' : 'these'} to fire.
          {:else}
            Automatic leaves it to the server: emptied, to be balanced for the first engine that comes to draw from it.
          {/if}
        </span>
        {#if !group.uninitialised}
          <Button label="Automatic" disabled={!can} title="Hand this tank back to the server" onclick={() => can && onautomatic()} />
        {/if}
      </div>
    </div>
  {/if}

  {#if !grain && (otherStages.length > 0 || group.feeds.length > 0)}
    <!-- Feed marks (STAGE-20): one-way, by stage. Each stage is named by
         what drops it in the stack, with the engines it would reach. -->
    <div class="te__feeds" role="group" aria-label="Which engines this tank feeds">
      <div class="te__eng-head">
        Feeds
        <span class="te__eng-sub">the engines that draw from this tank</span>
      </div>
      <div class="te__feed te__feed--own">
        <span class="te__box te__box--own" aria-hidden="true"></span>
        <span class="te__feedwhat">
          <span class="te__feedname">Its own: {ownStage ? feedStageName(ownStage) : 'its stage'}</span>
          <span class="te__feedeng" title={enginesOf(ownStage)}>{enginesOf(ownStage)}</span>
        </span>
      </div>
      {#each otherStages as f (f.number)}
        {@const on = group.feeds.includes(f.number)}
        <button
          type="button"
          class="te__feed"
          class:te__feed--on={on}
          role="switch"
          aria-checked={on}
          disabled={!can}
          title={on ? `Stop feeding ${feedStageName(f)}` : `Also feed the engines of ${feedStageName(f)}`}
          onclick={() => togglefeed(f.number)}
        >
          <span class="te__box" aria-hidden="true"></span>
          <span class="te__feedwhat">
            <span class="te__feedname">Also {feedStageName(f)}</span>
            <span class="te__feedeng" title={enginesOf(f)}>{enginesOf(f)}</span>
          </span>
        </button>
      {/each}
      {#each staleMarks as n (n)}
        <div class="te__feed te__feed--stale">
          <span class="te__feedwhat">
            <span class="te__feedname">A mark that feeds nothing now</span>
            <span class="te__feedeng">the staging changed: no part leaves with that stage</span>
          </span>
          <Button label="Remove" disabled={!can} onclick={() => togglefeed(n)} />
        </div>
      {/each}
      <p class="te__feednote">Tanks dropped earlier drain first: a marked tank is drawn down before the tanks of a stage dropped later.</p>
    </div>
  {/if}

  {#if !catalog}
    <p class="te__none">Waiting for the server's catalogue: the loadout can be read, not changed.</p>
  {/if}
  {#if slow}<p class="te__sent" role="status">Sent. Waiting for nova-server.</p>{/if}
  {#if refusal}
    <div class="te__refusal">
      <Refusal message={refusal} />
      <Button label="Dismiss" onclick={ondismiss} />
    </div>
  {/if}
</div>

<style>
  .te { display: flex; flex-direction: column; gap: 4px; padding: 4px 0 8px 14px; min-width: 0; }

  /* The tank volume to scale: tanks in their resource's hue, insulation
     hatched in the same hue, what is free left as the empty track. */
  .te__bar {
    display: flex;
    height: 20px;
    background: var(--nv-well);
    border-radius: var(--nv-radius);
    outline: 1px solid transparent;
    outline-offset: 1px;
    overflow: hidden;
  }
  .te--pending .te__bar { outline: 1px dashed var(--nv-rule-strong); }
  .te__seg { position: relative; display: flex; min-width: 0; height: 100%; }
  /* A tank: solid in its hue as far as it starts filled, outlined in
     its hue beyond, so filled against capacity reads at a glance. */
  .te__fill {
    position: relative;
    display: flex;
    align-items: center;
    flex-basis: 0;
    min-width: 0;
    box-shadow: inset 0 0 0 1px var(--hue);
    overflow: hidden;
  }
  .te__amt { position: absolute; top: 0; bottom: 0; left: 0; background: var(--hue); }
  .te__label { position: absolute; inset: 0; display: flex; align-items: center; min-width: 0; padding-left: 5px; color: var(--nv-fg); overflow: hidden; }
  .te__label--ink { color: var(--nv-on-ink); }
  .te__code { font-size: var(--nv-t-micro); font-weight: 700; white-space: nowrap; }
  .te__cap { margin-left: 5px; font-size: var(--nv-t-micro); white-space: nowrap; }
  /* What is free: a tile that says so, in the track's own grey. */
  .te__freetile { flex: 1 1 0; display: flex; align-items: center; min-width: 0; padding-left: 5px; color: var(--nv-fg-2); font-size: var(--nv-t-micro); white-space: nowrap; overflow: hidden; }
  .te__freetile .te__cap { margin-left: 4px; }
  .te__change { padding-left: 14px; flex-wrap: wrap; row-gap: 2px; }
  .te__ins {
    flex-basis: 0;
    min-width: 0;
    background: repeating-linear-gradient(135deg, var(--hue) 0 2px, transparent 2px 4px);
  }
  /* The boundary after a tank: a grip as wide as a pointer needs, drawn
     as a hairline. */
  .te__grip {
    position: absolute;
    top: 0;
    right: -4px;
    z-index: 1;
    width: 9px;
    height: 100%;
    padding: 0;
    border: 0;
    background: linear-gradient(var(--nv-panel-solid), var(--nv-panel-solid)) center / 1px 100% no-repeat;
    cursor: ew-resize;
  }
  .te__grip:disabled { cursor: default; }
  .te__grip:hover:not(:disabled), .te__grip--on, .te__grip:focus-visible {
    outline: 0;
    background: linear-gradient(var(--nv-select), var(--nv-select)) center / 3px 100% no-repeat;
  }

  .te__tank { display: flex; flex-direction: column; }
  .te__line { display: flex; align-items: center; gap: 6px; min-height: var(--nv-row); min-width: 0; }
  .te__swatch { flex: 0 0 8px; width: 8px; height: 8px; }
  .te__name { flex: 0 0 34px; font-weight: 700; white-space: nowrap; }
  .te__input {
    flex: 0 0 58px;
    width: 58px;
    height: 18px;
    padding: 0 5px;
    border: 0;
    border-radius: var(--nv-radius);
    outline: 0;
    background: var(--nv-well);
    box-shadow: inset 0 0 0 1px transparent;
    color: var(--nv-fg);
    font: inherit;
    text-align: right;
    user-select: text;
  }
  .te__input:focus { box-shadow: inset 0 0 0 1px var(--nv-select); }
  .te__input:disabled { opacity: 0.5; }
  .te__unit { flex: 0 0 auto; color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
  .te__with { flex: 1 1 auto; min-width: 0; color: var(--nv-fg-3); font-size: var(--nv-t-micro); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  /* Insulation: one of a few, as ui/Segmented draws it (here the chosen
     one is the server's, never the click's). Under it, what the tier
     pointed at would be; white for the tier the tank has, cyan for one
     only pointed at (cyan: what a click would do). */
  .te__therm { display: flex; flex-direction: column; padding-left: 14px; }
  .te__tiers { display: flex; }
  .te__tier {
    height: 20px;
    padding: 0 8px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--nv-select);
    font: inherit;
    font-size: var(--nv-t-micro);
    white-space: nowrap;
    cursor: pointer;
  }
  .te__tier:hover:not(:disabled) { background: var(--nv-raise); }
  .te__tier:disabled { opacity: 0.5; cursor: default; }
  .te__tier--on { color: var(--nv-fg); font-weight: 700; border-bottom-color: var(--nv-select); cursor: default; opacity: 1 !important; }
  .te__tier:focus-visible { outline: 1px solid var(--nv-select); outline-offset: -1px; }
  .te__tierinfo { display: flex; flex-direction: column; padding: 2px 0 2px 8px; font-size: var(--nv-t-micro); line-height: 15px; }
  .te__tierhead { display: flex; gap: 8px; min-width: 0; }
  .te__tiername { flex: 1 1 auto; min-width: 0; color: var(--nv-fg); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .te__tierinfo--preview .te__tiername { color: var(--nv-select); }
  .te__tierroom { flex: 0 0 auto; color: var(--nv-fg-2); white-space: nowrap; }
  .te__stage { display: grid; grid-template-columns: 70px 76px 1fr 1fr; color: var(--nv-fg-2); }
  .te__stagename { color: var(--nv-fg-3); }
  .te__stagefig { white-space: nowrap; }

  /* Not loaded: the tank volume is an outline with nothing in it. */
  .te__bar--unloaded {
    align-items: center;
    justify-content: center;
    background: transparent;
    outline: 1px dashed var(--nv-rule-strong);
    outline-offset: -1px;
  }
  .te__nothing { color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
  /* Emptied by the player: the empty track itself, solid, not the dashed
     outline of a tank volume waiting to be loaded. */
  .te__bar--emptied { align-items: center; justify-content: center; }

  /* The starting amount: the vessel view's gauge (white, quarter marks)
     made a slider. Cyan where a hand is on it. */
  .te__start { padding-left: 14px; gap: 6px; }
  .te__startlabel { flex: 0 0 auto; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .te__track {
    position: relative;
    flex: 1 1 auto;
    min-width: 48px;
    height: 14px;
    cursor: ew-resize;
    outline: 0;
    touch-action: none;
  }
  .te__track[aria-disabled='true'] { cursor: default; opacity: 0.5; }
  .te__track::before, .te__trackfill {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    top: 3px;
    height: 8px;
    -webkit-mask-image: linear-gradient(90deg, #000 calc(100% - 1px), transparent 0);
    -webkit-mask-size: 25% 100%;
    mask-image: linear-gradient(90deg, #000 calc(100% - 1px), transparent 0);
    mask-size: 25% 100%;
  }
  .te__track::before { background: var(--nv-well); }
  .te__trackfill { background: var(--nv-fg-2); transform-origin: left center; }
  .te__thumb { position: absolute; top: 0; bottom: 0; width: 2px; margin-left: -1px; background: var(--nv-fg); }
  .te__track:hover:not([aria-disabled='true']) .te__thumb,
  .te__track:focus-visible .te__thumb,
  .te__track--held .te__thumb { width: 3px; background: var(--nv-select); }
  .te__track:focus-visible::before { box-shadow: 0 0 0 1px var(--nv-select); }
  .te__input--amount { flex-basis: 54px; width: 54px; }
  .te__pct { flex: 0 0 34px; text-align: right; color: var(--nv-fg-2); font-size: var(--nv-t-micro); }

  /* Feed marks: a switch per stage, the engines it would reach under its
     name. The box is cyan (it can be pressed) and filled when marked. */
  .te__feeds { display: flex; flex-direction: column; margin-top: 2px; padding-top: 2px; border-top: 1px solid var(--nv-rule); }
  .te__feed {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    min-width: 0;
    padding: 2px 4px 2px 0;
    border: 0;
    background: transparent;
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
  }
  button.te__feed { cursor: pointer; }
  button.te__feed:hover:not(:disabled) { background: var(--nv-raise); }
  button.te__feed:focus-visible { outline: 1px solid var(--nv-select); outline-offset: -1px; }
  button.te__feed:disabled { cursor: default; opacity: 0.5; }
  .te__box { flex: 0 0 10px; width: 10px; height: 10px; box-shadow: inset 0 0 0 1px var(--nv-select); }
  .te__feed--on .te__box { background: var(--nv-select); }
  .te__box--own { box-shadow: inset 0 0 0 1px var(--nv-fg-3); background: var(--nv-fg-3); }
  .te__feedwhat { flex: 1 1 auto; display: flex; flex-direction: column; min-width: 0; }
  .te__feedname { line-height: 16px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .te__feed--own .te__feedname { color: var(--nv-fg-2); }
  .te__feedeng { color: var(--nv-fg-3); font-size: var(--nv-t-micro); line-height: 14px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .te__feed--on .te__feedeng { color: var(--nv-fg-2); }
  .te__feednote { margin: 2px 0 0; color: var(--nv-fg-3); font-size: var(--nv-t-micro); line-height: 1.35; }
  .te__why { margin: 2px 0; color: var(--nv-fg-2); line-height: 1.4; }
  .te__why b { color: var(--nv-fg); }

  /* Loading for an engine: one row per engine, the first to fire first. */
  .te__engines { display: flex; flex-direction: column; margin-top: 2px; padding-top: 2px; border-top: 1px solid var(--nv-rule); }
  .te__eng-head { color: var(--nv-fg-2); line-height: var(--nv-row); }
  .te__eng-sub { margin-left: 6px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  /* An engine: its name, then when it fires and what it burns; the one
     thing to do about it at the end of the row. */
  .te__engine { display: flex; align-items: center; gap: 8px; min-width: 0; padding: 2px 0; }
  .te__eng-what { flex: 1 1 auto; display: flex; flex-direction: column; min-width: 0; }
  .te__eng-name { display: flex; gap: 6px; min-width: 0; line-height: 17px; }
  .te__eng-meta { display: flex; gap: 8px; min-width: 0; font-size: var(--nv-t-micro); line-height: 14px; }
  .te__eng-title { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .te__eng-n { flex: 0 0 auto; color: var(--nv-fg-2); font-weight: 700; }
  .te__eng-stage { flex: 0 0 auto; color: var(--nv-fg-3); white-space: nowrap; }
  .te__eng-mix { flex: 0 1 auto; min-width: 0; color: var(--nv-fg-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .te__eng-same { flex: 0 0 auto; color: var(--nv-fg-2); font-size: var(--nv-t-micro); white-space: nowrap; }
  .te__eng-none { margin: 0; color: var(--nv-fg-3); line-height: 1.4; }
  .te__engine--auto { align-items: flex-start; gap: 8px; padding-top: 2px; }
  .te__eng-auto, .te__eng-note { flex: 1 1 auto; min-width: 0; color: var(--nv-fg-3); font-size: var(--nv-t-micro); line-height: 1.35; }

  .te__free { flex-wrap: wrap; row-gap: 2px; }
  .te__freetext { flex: 1 1 auto; color: var(--nv-fg-2); white-space: nowrap; }
  /* Only while a boundary is held past the tank volume; the server would refuse it. */
  .te__over { color: var(--nv-fg); font-weight: 700; }
  .te__add { color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .te__mass { flex-wrap: wrap; column-gap: 8px; row-gap: 2px; color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
  .te__mass span { white-space: nowrap; }
  .te__mass b { color: var(--nv-fg); }
  .te__none { margin: 0; color: var(--nv-fg-3); line-height: 1.4; }
  .te__sent { margin: 0; color: var(--nv-select); }
  .te__refusal { display: flex; align-items: flex-start; gap: 8px; padding-top: 4px; border-top: 1px solid var(--nv-rule); }
  .te__refusal :global(.rf) { flex: 1 1 auto; min-width: 0; }
</style>
