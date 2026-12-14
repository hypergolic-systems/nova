<script lang="ts">
  // One tank's loadout: how its volume is divided, the controls that
  // divide it, what its insulation does, and the engines it can be
  // balanced for. The old editor's design (TankRowEditor on `main`), on
  // nova-server's craft document.
  //
  //   ▮▮▮LH₂ 1800 L▮▮▮▮▮▮▮▒│▮LOX 760 L▮│ Free 150 L    the tank, to scale
  //   LH₂  [ 1800 ] L   126 kg            Fill  Change  Remove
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
  //
  // The bar. Each slice is its capacity in its resource's hue and then its
  // insulation, hatched; what is free is a tile that says so. The right
  // edge of a slice is dragged to grow it into what is free or give room
  // back; the slices after it shift along.
  //
  // Insulation. A change of tier keeps the room the slice takes: what it
  // holds becomes what that room holds under the new tier, so a change
  // always fits. Pointing at a tier (or focusing it) shows what it would
  // be before it is chosen: what the slice would hold, the hardware's
  // share, and for each stage of its cooler the boil-off a day and the
  // cooler's power and heat. The figures are the catalogue's.
  //
  // Balance. Fills the tank with what an engine burns, in its
  // proportions; insulation chosen for a resource that stays is kept.
  // Only the engines that draw from this tank are listed, the one the
  // server would choose first. Automatic hands the tank back to the
  // server, which balances it for that first engine, or empties it to
  // wait for one.
  //
  // A tank starts with nothing in it and the server balances it, once,
  // for the first engine that comes to draw from it. Until then the bar
  // is an empty outline and the editor says why.
  //
  // Every control sends one command and the editor is redrawn from the
  // server's document when it answers. Nothing is shown that the server
  // has not said, except the edge under the pointer while it is dragged
  // and the tier being pointed at. The server decides whether a loadout
  // fits, and its reason is shown if it refuses.

  import {
    addable, filled, freeVolume, penalty, resourceOf, sliceFootprint, tankEngines, tierPreview,
    withAdded, withAmount, withCapacity, withFootprint, withResource, withTier, without, propellantMass,
  } from '../../loadout/build';
  import type { CatalogDoc, EngineGroup, LoadoutSlice, TankGroup } from '../../loadout/model';
  import { qty } from '../../vessel/build';
  import Button from '../../ui/Button.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import { fmtLitres, fmtMass, fmtPerDay, fmtWatts, resourceCode, resourceHue, tierName } from './codes';

  interface Props {
    tank: TankGroup;
    catalog: CatalogDoc | undefined;
    /** The craft's liquid engines, first to fire first. */
    engines: EngineGroup[];
    /** How many solid motors the craft has (they load no tank). */
    solidMotors: number;
    /** Changes are accepted right now. */
    editable: boolean;
    /** This tank's change is on its way. */
    pending: boolean;
    /** Why this tank's last change was not made. */
    refusal: string | null;
    onapply: (slices: LoadoutSlice[]) => void;
    /** Hand it back to automatic loading. */
    onautomatic: () => void;
    /** The stage numbers it could be marked as feeding, and the marking. */
    feedable: number[];
    onfeeds: (stages: number[]) => void;
    /** Balance it for this engine (a part id). */
    onengine: (engine: number) => void;
    ondismiss: () => void;
  }
  let { tank, catalog, engines, solidMotors, editable, pending, refusal, onapply, onautomatic, feedable, onfeeds, onengine, ondismiss }: Props = $props();

  // Without the catalogue there are no penalties and no resource list:
  // the loadout can be read, not changed.
  const can = $derived(editable && !!catalog);

  // ---- The edge being dragged: shown ahead of the server while held.
  let drag = $state<{ at: number; slices: LoadoutSlice[] } | null>(null);
  const shown = $derived(drag?.slices ?? tank.slices);

  const free = $derived(freeVolume(tank, shown, catalog));
  const pct = (litres: number): string => `${Math.max(0, (litres / tank.volume) * 100)}%`;
  const more = $derived(addable(tank, tank.slices, catalog));
  const fuel = $derived(propellantMass(shown, catalog));
  const each = $derived(tank.parts.length > 1 ? ' each' : '');
  const tiers = $derived(catalog?.tiers ?? []);
  const massOf = (s: LoadoutSlice): number => s.amount * (resourceOf(s.resource, catalog)?.density ?? 0);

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

  function send(slices: LoadoutSlice[] | null): void {
    changing = null;
    if (slices && can) onapply(slices);
  }

  // ---- Capacity: typed, committed with Enter or on leaving the field.
  let typed = $state<Record<number, string>>({});
  function commit(at: number, field: HTMLInputElement): void {
    const text = typed[at];
    delete typed[at];
    // The field shows what the tank holds, not what was typed: if the
    // change is made, the server's document will say so.
    if (tank.slices[at]) field.value = fmtLitres(tank.slices[at].capacity);
    if (text === undefined) return;
    const litres = Number(text.replace(',', '.'));
    // Not a capacity: the field goes back to what the tank holds.
    if (!Number.isFinite(litres) || litres <= 0 || litres === tank.slices[at]?.capacity) return;
    send(withCapacity(tank.slices, at, litres));
  }
  // ---- Starting amount: typed the same way (TANK-41).
  let typedAmount = $state<Record<number, string>>({});
  function commitAmount(at: number, field: HTMLInputElement): void {
    const text = typedAmount[at];
    delete typedAmount[at];
    if (tank.slices[at]) field.value = fmtLitres(tank.slices[at].amount);
    if (text === undefined) return;
    const litres = Number(text.replace(',', '.'));
    if (!Number.isFinite(litres) || litres < 0 || litres === tank.slices[at]?.amount) return;
    send(withAmount(tank.slices, at, litres));
  }
  function onamountkey(e: KeyboardEvent, at: number): void {
    e.stopPropagation();
    if (e.key === 'Enter') (e.currentTarget as HTMLInputElement).blur();
    else if (e.key === 'Escape') {
      delete typedAmount[at];
      (e.currentTarget as HTMLInputElement).blur();
    }
  }
  // ---- Feed marks (STAGE-20): the stages this tank also feeds.
  const stageName = (n: number): string => (n < 0 ? 'the parts nothing drops' : `stage ${n}`);
  function togglefeed(n: number): void {
    if (!can) return;
    onfeeds(tank.feeds.includes(n) ? tank.feeds.filter((x) => x !== n) : [...tank.feeds, n]);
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

  // ---- Another resource in a slice's place.
  let changing = $state<number | null>(null);

  // ---- Dragging the right edge of a slice.
  let bar = $state<HTMLElement | null>(null);
  let grip: { id: number; at: number } | null = null;
  function litresAt(clientX: number): number {
    const r = bar!.getBoundingClientRect();
    return ((clientX - r.left) / Math.max(1, r.width)) * tank.volume;
  }
  function ondown(e: PointerEvent, at: number): void {
    if (e.button !== 0 || !can) return;
    grip = { id: e.pointerId, at };
    try {
      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    } catch {
      /* not a live pointer */
    }
    e.preventDefault();
  }
  function onmove(e: PointerEvent): void {
    if (!grip || e.pointerId !== grip.id || !bar) return;
    const before = tank.slices.slice(0, grip.at).reduce((a, s) => a + sliceFootprint(s, catalog), 0);
    drag = { at: grip.at, slices: withFootprint(tank, tank.slices, grip.at, litresAt(e.clientX) - before, catalog) };
  }
  function onup(e: PointerEvent): void {
    if (!grip || e.pointerId !== grip.id) return;
    grip = null;
    const d = drag;
    drag = null;
    if (d && d.slices.some((s, i) => s.capacity !== tank.slices[i].capacity)) send(d.slices);
  }
  function oncancel(): void {
    grip = null;
    drag = null;
  }
  /** The same edge from the keyboard: a hundredth of the tank a press. */
  function onhandlekey(e: KeyboardEvent, at: number): void {
    const step = e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1 : 0;
    if (!step || !can) return;
    e.preventDefault();
    const now = sliceFootprint(tank.slices[at], catalog);
    const next = withFootprint(tank, tank.slices, at, now + step * (e.shiftKey ? 0.1 : 0.01) * tank.volume, catalog);
    if (next.some((s, i) => s.capacity !== tank.slices[i].capacity)) send(next);
  }

  const insulation = (s: LoadoutSlice): number => s.capacity * penalty(s.tier, catalog);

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
  const drawing = $derived(tankEngines(tank, engines));
</script>

<div class="te" class:te--pending={pending} aria-busy={pending}>
  <!-- The tank, to scale. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="te__bar" class:te__bar--unloaded={tank.uninitialised} bind:this={bar} onpointermove={onmove} onpointerup={onup} onpointercancel={oncancel}>
    {#if tank.uninitialised}<span class="te__nothing">Nothing in it yet</span>{/if}
    {#each shown as s, i (s.resource)}
      <div
        class="te__seg"
        style:width={pct(sliceFootprint(s, catalog))}
        style:--hue={resourceHue(s.resource)}
        title="{s.resource}: {fmtLitres(s.capacity)} L{insulation(s) > 0 ? `, and ${fmtLitres(insulation(s))} L of insulation` : ''}"
      >
        <span class="te__fill" style:flex-grow={s.capacity}>
          <span class="te__code">{resourceCode(s.resource, catalog)}</span>
          <span class="te__cap">{fmtLitres(s.capacity)} L</span>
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
    {#if !tank.uninitialised && catalog && free > 0.5}
      <div class="te__freetile" title="{fmtLitres(free)} L of the tank is free">
        <!-- Said in the tile where there is room for the words; the line under the slices says it always. -->
        {#if free / tank.volume >= 0.2}<span>Free</span> <span class="te__cap">{fmtLitres(free)} L</span>{/if}
      </div>
    {/if}
  </div>

  {#each shown as s, i (s.resource)}
    {@const r = resourceOf(s.resource, catalog)}
    <div class="te__slice">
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
        <span class="te__add">starts with</span>
        <input
          class="te__input"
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
        <Button label="Empty" disabled={!can || s.amount === 0} title="Launch with none of it" onclick={() => send(withAmount(tank.slices, i, 0))} />
        <Button label="Full" disabled={!can || s.amount === s.capacity} title="Launch with the slice full" onclick={() => send(withAmount(tank.slices, i, s.capacity))} />
        <span class="te__with" title="What this slice weighs at launch">{catalog ? fmtMass(massOf(s)) : ''}</span>
        <Button label="Fill" disabled={!can || free < 0.1} title="Grow this slice into what is free" onclick={() => send(filled(tank, tank.slices, i, catalog))} />
        {#if !tank.fixed}
          <Button
            label="Change"
            disabled={!can || more.length === 0}
            title="Give this slice's room to another resource"
            onclick={() => (changing = changing === i ? null : i)}
          />
        {/if}
        <!-- The last slice can go too: a tank with no slices is empty by
             the player's choice (TANK-39), and nothing loads it again. -->
        <Button
          label="Remove"
          disabled={!can}
          onclick={() => send(without(tank.slices, i))}
        />
      </div>
      {#if changing === i}
        <div class="te__line te__change">
          <span class="te__add">Change {resourceCode(s.resource, catalog)} to</span>
          {#each more as m (m.name)}
            <Button label={resourceCode(m.name, catalog)} title="{m.name}, in the {fmtLitres(s.capacity)} L this slice has" disabled={!can} onclick={() => send(withResource(tank.slices, i, m.name, catalog))} />
          {/each}
        </div>
      {/if}
      {#if r?.cryogenic && tiers.length > 0}
        {@const at = pointed?.at === i ? pointed.tier : s.tier}
        {@const view = tierPreview(tank.slices[i] ?? s, at, catalog)}
        <!-- Insulation: a choice of one. Under it, the tier pointed at, or
             else the one the slice has: what the slice holds under it,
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
                onclick={() => t.tier !== s.tier && send(withTier(tank.slices, i, t.tier, catalog))}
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
    {#if tank.uninitialised}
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
      <p class="te__none">Nothing in this tank: it was emptied by hand and launches empty. Nothing loads it until it is handed back to Automatic.</p>
    {/if}
  {/each}

  <div class="te__line te__free">
    <span class="te__freetext" class:te__over={!!catalog && free < -0.05}>
      {#if !catalog}
        <!-- What is free depends on the insulation, which only the catalogue prices. -->
        A tank of {qty(tank.volume, 'L')}
      {:else}
        {free < -0.05 ? `${fmtLitres(-free)} L over` : `${fmtLitres(Math.max(0, free))} L free`} of {qty(tank.volume, 'L')}
      {/if}
    </span>
    {#if more.length > 0}
      <span class="te__add">{tank.uninitialised ? 'Or fill it by hand' : 'Add'}</span>
      {#each more as r (r.name)}
        <Button
          label={resourceCode(r.name, catalog)}
          title="Add {r.name}, taking what is free"
          disabled={!can || free < 0.1}
          onclick={() => send(withAdded(tank, tank.slices, r.name, catalog))}
        />
      {/each}
    {/if}
  </div>

  <div class="te__line te__mass">
    <span>Dry <b>{fmtMass(tank.dryMass)}</b></span>
    <span>Propellant <b>{catalog ? fmtMass(fuel) : '—'}</b></span>
    <span>Loaded <b>{catalog ? fmtMass(tank.dryMass + fuel) : '—'}</b>{each}</span>
  </div>

  {#if tank.fixed}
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
          {#if tank.uninitialised}
            Automatic is on: the server balances this tank for the first engine that comes to draw from it.
          {:else if drawing.length > 0}
            Automatic leaves it to the server: balanced for {drawing[0].group.title}, the first of {drawing.length === 1 ? 'its engines' : 'these'} to fire.
          {:else}
            Automatic leaves it to the server: emptied, to be balanced for the first engine that comes to draw from it.
          {/if}
        </span>
        {#if !tank.uninitialised}
          <Button label="Automatic" disabled={!can} title="Hand this tank back to the server" onclick={() => can && onautomatic()} />
        {/if}
      </div>
    </div>
  {/if}

  {#if feedable.length > 0 || tank.feeds.length > 0}
    <!-- Feed marks: plain controls, awaiting a design. -->
    <div class="te__line te__feeds">
      <span class="te__add">Also feeds</span>
      {#each [...new Set([...feedable, ...tank.feeds])] as n (n)}
        <label class="te__feed">
          <input type="checkbox" checked={tank.feeds.includes(n)} disabled={!can} onchange={() => togglefeed(n)} />
          {stageName(n)}
        </label>
      {/each}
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

  /* The tank to scale: slices in their resource's hue, insulation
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
  .te__fill {
    display: flex;
    align-items: center;
    flex-basis: 0;
    min-width: 0;
    padding-left: 5px;
    background: var(--hue);
    color: var(--nv-on-ink);
    overflow: hidden;
  }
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
  /* The boundary after a slice: a grip as wide as a pointer needs, drawn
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

  .te__slice { display: flex; flex-direction: column; }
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
     pointed at would be; white for the tier the slice has, cyan for one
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

  /* Not loaded: the tank is an outline with nothing in it. */
  .te__bar--unloaded {
    align-items: center;
    justify-content: center;
    background: transparent;
    outline: 1px dashed var(--nv-rule-strong);
    outline-offset: -1px;
  }
  .te__nothing { color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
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
  /* Only while a boundary is held past the tank; the server would refuse it. */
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
