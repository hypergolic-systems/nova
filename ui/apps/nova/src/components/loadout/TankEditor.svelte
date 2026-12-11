<script lang="ts">
  // One tank's loadout: how its volume is divided, the controls that
  // divide it, and the engines it can be loaded for.
  //
  //   ▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▒│▮▮▮▮▮▮▮▮▮│                the tank: a slice per
  //   LH₂  [ 1800 ] L  +90 L insulation   Fill  Remove   resource, its
  //        MLI  Heavy MLI  BAC  ZBO                      insulation hatched,
  //        room, and what is lost an hour, per tier      what is free empty
  //   LOX  [  760 ] L                     Fill  Remove
  //   150 L free of 2.80 kL     Add  RP1  CH₄  N₂H₄  Xe
  //   Dry 350 kg   Propellant 1.04 t   Loaded 1.39 t
  //   Load for an engine
  //     LV-909 "Terrier"  stage 3   CH₄ 44% + LOX 56%        Load
  //     LV-T45 "Swivel"   stage 1   RP1 40% + LOX 60%        Load
  //   ("matches" in place of Load: the tank holds exactly that already)
  //     Automatic  the first of these to fire that draws...  Automatic
  //
  // A tank starts with nothing in it. The server loads it for the first
  // engine that comes to draw from it, once; after that it is the
  // player's. Until then the bar is an empty outline and the editor says
  // why, and what would change it.
  //
  // Two ways of asking for an engine's propellants, and they differ:
  //   Load       now, for the engine named. Refused if that engine does
  //              not draw from this tank (the server knows; the document
  //              does not say, so the editor cannot grey it out).
  //   Automatic  hand the tank back to the server: loaded for the first
  //              engine to fire that draws from it, or emptied to wait
  //              for one.
  // Both replace what is in the tank and use plain insulation, so both
  // say beforehand which chosen insulation would go.
  //
  // Every control sends one command and the editor is redrawn from the
  // server's document when it answers. Nothing is shown that the server
  // has not said, except the boundary under the pointer while it is being
  // dragged. The editor does not decide whether a loadout fits: it shows
  // what is free, sends what was asked, and gives the server's reason if
  // it is refused.

  import {
    addable, cannotHold, chosenInsulation, filled, freeVolume, mixtureMatches, penalty, propellantMass, resourceOf,
    sliceFootprint, tierLosses, withAdded, withBoundary, withCapacity, withTier, without,
  } from '../../loadout/build';
  import type { CatalogDoc, EngineGroup, LoadoutSlice, TankGroup } from '../../loadout/model';
  import { qty } from '../../vessel/build';
  import Button from '../../ui/Button.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import { fmtLitres, fmtLoss, fmtMass, resourceCode, resourceHue, tierName } from './codes';

  interface Props {
    tank: TankGroup;
    catalog: CatalogDoc | undefined;
    /** Changes are accepted right now. */
    editable: boolean;
    /** This tank's change is on its way. */
    pending: boolean;
    /** Why this tank's last change was not made. */
    refusal: string | null;
    onapply: (slices: LoadoutSlice[]) => void;
    /** The craft's liquid engines, first to fire first. */
    engines: EngineGroup[];
    /** How many solid motors the craft has (they load no tank). */
    solidMotors: number;
    /** Load it for this engine (a part id). */
    onengine: (engine: number) => void;
    ondismiss: () => void;
  }
  let { tank, catalog, engines, solidMotors, editable, pending, refusal, onapply, onengine, ondismiss }: Props = $props();

  // Without the catalogue there are no penalties and no resource list:
  // the loadout can be read, not changed.
  const can = $derived(editable && !!catalog);

  // ---- The boundary being dragged: the one thing shown ahead of the server.
  let drag = $state<{ at: number; slices: LoadoutSlice[] } | null>(null);
  const shown = $derived(drag?.slices ?? tank.slices);

  const free = $derived(freeVolume(tank, shown, catalog));
  const pct = (litres: number): string => `${Math.max(0, (litres / tank.volume) * 100)}%`;
  const more = $derived(addable(tank, tank.slices, catalog));
  const fuel = $derived(propellantMass(shown, catalog));
  const each = $derived(tank.parts.length > 1 ? ' each' : '');
  const tiers = $derived(catalog?.tiers ?? []);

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
  function onkey(e: KeyboardEvent, at: number): void {
    // Keys typed here are numbers, not game or page shortcuts.
    e.stopPropagation();
    if (e.key === 'Enter') (e.currentTarget as HTMLInputElement).blur();
    else if (e.key === 'Escape') {
      delete typed[at];
      (e.currentTarget as HTMLInputElement).blur();
    }
  }

  // ---- Dragging a boundary of the bar.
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
    drag = { at: grip.at, slices: withBoundary(tank, tank.slices, grip.at, litresAt(e.clientX) - before, catalog) };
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
  /** The same boundary from the keyboard: a hundredth of the tank a press. */
  function onhandlekey(e: KeyboardEvent, at: number): void {
    const step = e.key === 'ArrowLeft' ? -1 : e.key === 'ArrowRight' ? 1 : 0;
    if (!step || !can) return;
    e.preventDefault();
    const now = sliceFootprint(tank.slices[at], catalog);
    const next = withBoundary(tank, tank.slices, at, now + step * (e.shiftKey ? 0.1 : 0.01) * tank.volume, catalog);
    if (next.some((s, i) => s.capacity !== tank.slices[i].capacity)) send(next);
  }

  const insulation = (s: LoadoutSlice): number => s.capacity * penalty(s.tier, catalog);
  // ---- Engines.
  const pctOf = (f: number): string => `${Math.round(f * 100)}%`;
  const mixture = (e: EngineGroup): string => e.propellants.map((x) => `${resourceCode(x.resource, catalog)} ${pctOf(x.fraction)}`).join(' + ');
  /** A tank whose definition fixes what it holds, and no engine burns only that. */
  const fixed = $derived(tank.holds.length > 0 && engines.every((e) => cannotHold(tank, e.propellants).length > 0));
  /** Insulation the player chose, which either loading would replace with plain. */
  const kept = $derived(chosenInsulation(tank.slices));
  const keptText = $derived(kept.map((s) => `${tierName(s.tier, catalog).short} on ${resourceCode(s.resource, catalog)}`).join(', '));
  /** Already exactly what loading for this engine would make. */
  function asLoaded(e: EngineGroup): boolean {
    return mixtureMatches(tank.slices, e.propellants) && kept.length === 0 && Math.abs(freeVolume(tank, tank.slices, catalog)) < 0.5;
  }

  // ---- Insulation: what each tier costs and saves, from the catalogue alone.
  const losses = (resource: string) => tierLosses(resource, catalog);
  function coolerText(resource: string, tier: number): string {
    const t = tiers.find((x) => x.tier === tier);
    const r = resourceOf(resource, catalog);
    if (!t || !r || t.coolingMaxStage === 0) return '–';
    // Every stage the cooler can run at, lowest first.
    return t.boiloffFraction.slice(1).map((share) => fmtLoss(r.boiloffPerSecond * 3600 * share)).join(', ');
  }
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
        <span class="te__fill" style:flex-grow={s.capacity}><span class="te__code">{resourceCode(s.resource, catalog)}</span></span>
        {#if insulation(s) > 0}<span class="te__ins" style:flex-grow={insulation(s)}></span>{/if}
        <button
          type="button"
          class="te__grip"
          class:te__grip--on={drag?.at === i}
          disabled={!can}
          aria-label="Boundary after {s.resource}: Left and Right move it"
          onpointerdown={(e) => ondown(e, i)}
          onkeydown={(e) => onhandlekey(e, i)}
        ></button>
      </div>
    {/each}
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
        <span class="te__with">{insulation(s) > 0 ? `+${fmtLitres(insulation(s))} L insulation` : ''}</span>
        <Button label="Fill" disabled={!can || free < 0.1} title="Grow this slice into what is free" onclick={() => send(filled(tank, tank.slices, i, catalog))} />
        <!-- The last slice stays: an empty loadout is how the protocol
             says "load it automatically", so a tank cannot be emptied. -->
        <Button
          label="Remove"
          disabled={!can || tank.slices.length < 2}
          title={tank.slices.length < 2 ? 'A tank holds at least one thing' : undefined}
          onclick={() => send(without(tank.slices, i))}
        />
      </div>
      {#if r?.cryogenic && tiers.length > 0}
        {@const loss = losses(s.resource)}
        <!-- Insulation: a choice of one, over what each choice costs in
             room and loses to boil-off. The figures are the catalogue's:
             the resource's uncooled loss, and the share of it each tier
             leaves. A column that matches its neighbour is shown so. -->
        <div class="te__ins-grid" style:--cols={tiers.length} role="radiogroup" aria-label="{s.resource} insulation">
          <span class="te__ins-label">Insulation</span>
          {#each tiers as t (t.tier)}
            <button
              type="button"
              class="te__tier"
              class:te__tier--on={t.tier === s.tier}
              role="radio"
              aria-checked={t.tier === s.tier}
              disabled={!can}
              title={tierName(t.tier, catalog).long}
              onclick={() => t.tier !== s.tier && send(withTier(tank.slices, i, t.tier))}
            >{tierName(t.tier, catalog).short}</button>
          {/each}
          <span class="te__ins-label">Room</span>
          {#each tiers as t (t.tier)}
            <span class="te__ins-cell" class:te__ins-cell--on={t.tier === s.tier}>+{Math.round(t.volumePenalty * 100)}%</span>
          {/each}
          {#if loss.length > 0}
            <span class="te__ins-label" title="Of the slice's capacity, each hour, with no cooler running">Lost an hour</span>
            {#each loss as l (l.tier)}
              <span class="te__ins-cell" class:te__ins-cell--on={l.tier === s.tier}>{fmtLoss(l.off)}</span>
            {/each}
            <span class="te__ins-label" title="The same with the tier's cooler running, at each of its stages. The cooler is switched in flight.">Cooler on</span>
            {#each loss as l (l.tier)}
              <span class="te__ins-cell" class:te__ins-cell--on={l.tier === s.tier}>{coolerText(s.resource, l.tier)}</span>
            {/each}
          {/if}
        </div>
      {/if}
    </div>
  {:else}
    {#if tank.uninitialised}
      <!-- Not loaded, and why. An unloaded tank is one no engine draws
           from: the server would have loaded it otherwise. -->
      <p class="te__why">
        {#if engines.length === 0}
          There is no engine on the craft yet. This tank is loaded for the first one that comes to draw from it.
        {:else}
          No engine draws from this tank: none leaves the craft in the same stage. It is loaded when one does, by attaching one or by changing the staging.
        {/if}
        Left like this it <b>launches empty</b>.
      </p>
    {:else}
      <p class="te__none">Nothing in this tank.</p>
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

  <!-- Loading for an engine. -->
  {#if fixed}
    <div class="te__engines">
      <div class="te__line">
        <span class="te__eng-note">Built for {tank.holds.join(', ').toLowerCase()}: it is not loaded for an engine.</span>
        <Button label="Reset" disabled={!can} title="Return it to what this part comes with" onclick={() => send([])} />
      </div>
    </div>
  {:else}
    <div class="te__engines">
      <div class="te__eng-head">
        Load for an engine
        <span class="te__eng-sub">what it burns, filling the tank</span>
      </div>
      {#if kept.length > 0}
        <!-- Said before, not after: an engine's loadout is under plain insulation. -->
        <p class="te__eng-warn">Replaces what is in the tank, under plain insulation: {keptText} will be dropped.</p>
      {/if}
      {#each engines as e (e.key)}
        {@const no = cannotHold(tank, e.propellants)}
        {@const same = asLoaded(e)}
        <div class="te__engine" class:te__engine--no={no.length > 0}>
          <span class="te__eng-what">
            <span class="te__eng-name">
              <span class="te__eng-title" title={e.title}>{e.title}</span>
              {#if e.parts.length > 1}<span class="te__eng-n">×{e.parts.length}</span>{/if}
            </span>
            <span class="te__eng-meta">
              <span class="te__eng-stage">{e.stage > 0 ? `stage ${e.stage}` : 'not staged'}</span>
              <span class="te__eng-mix">
                {#if no.length > 0}this tank cannot hold {no.map((r) => resourceCode(r, catalog)).join(', ')}{:else}{mixture(e)}{/if}
              </span>
            </span>
          </span>
          {#if same}
            <span class="te__eng-same" title="The tank already holds exactly what loading for this engine would give it">matches</span>
          {:else}
            <Button
              label="Load"
              disabled={!can || no.length > 0}
              title={no.length > 0 ? undefined : `Load this tank with what ${e.title} burns. Refused if that engine does not draw from this tank.`}
              onclick={() => can && onengine(e.engine)}
            />
          {/if}
        </div>
      {:else}
        <p class="te__eng-none">No engine on the craft that burns from tanks{solidMotors > 0 ? ': a solid motor carries its own propellant' : ''}.</p>
      {/each}
      <div class="te__engine te__engine--auto">
        <span class="te__eng-auto">
          {#if tank.uninitialised}
            Automatic is on: the server loads this tank for the first engine to fire that draws from it.
          {:else if engines.length > 1}
            Or leave it to the server: the first of these to fire that draws from this tank, or empty until one does.
          {:else}
            Or leave it to the server: loaded for the engine that draws from this tank, or empty until one does.
          {/if}
        </span>
        {#if !tank.uninitialised}
          <Button label="Automatic" disabled={!can} title="Hand this tank back: the server loads it, now and once, for the first engine to fire that draws from it" onclick={() => send([])} />
        {/if}
      </div>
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
     one is the server's, never the click's), over a small table of what
     each choice costs and loses. The chosen column is white; the rest
     are quiet. */
  .te__ins-grid {
    display: grid;
    grid-template-columns: 66px repeat(var(--cols), minmax(0, 1fr));
    align-items: center;
    padding-left: 14px;
    font-size: var(--nv-t-micro);
    line-height: 15px;
  }
  .te__ins-label { color: var(--nv-fg-3); white-space: nowrap; }
  .te__ins-cell { text-align: center; color: var(--nv-fg-3); white-space: nowrap; }
  .te__ins-cell--on { color: var(--nv-fg); }
  .te__tier {
    height: 20px;
    padding: 0 2px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--nv-select);
    font: inherit;
    white-space: nowrap;
    cursor: pointer;
  }
  .te__tier:hover:not(:disabled) { background: var(--nv-raise); }
  .te__tier:disabled { opacity: 0.5; cursor: default; }
  .te__tier--on { color: var(--nv-fg); font-weight: 700; border-bottom-color: var(--nv-select); cursor: default; opacity: 1 !important; }
  .te__tier:focus-visible { outline: 1px solid var(--nv-select); outline-offset: -1px; }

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
  .te__eng-warn { margin: 0 0 2px; color: var(--nv-fg); line-height: 1.35; }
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
  .te__engine--no .te__eng-title, .te__engine--no .te__eng-mix { color: var(--nv-fg-3); }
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
