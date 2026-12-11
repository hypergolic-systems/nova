<script lang="ts">
  // One tank's loadout: how its volume is divided, and the controls that
  // divide it.
  //
  //   ▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▮▒│▮▮▮▮▮▮▮▮▮│                the tank: a slice per
  //   LH₂  [ 1800 ] L  +90 L insulation   Fill  Remove   resource, its
  //        MLI  HVY  BAC  ZBO                            insulation hatched,
  //   LOX  [  760 ] L                     Fill  Remove   what is free empty
  //   150 L free of 2.80 kL     Add  RP1  CH₄  N₂H₄  Xe
  //   Dry 350 kg   Propellant 1.04 t   Loaded 1.39 t   For engine  Auto
  //
  // Every control sends the whole loadout once (SetTankLoadout, for every
  // part of the group) and the bar is redrawn from the server's document
  // when it answers. Nothing is shown that the server has not said,
  // except the boundary under the pointer while it is being dragged. The
  // editor does not decide whether a loadout fits: it shows what is free,
  // sends what was asked, and gives the server's reason if it is refused.

  import { addable, filled, freeVolume, penalty, propellantMass, resourceOf, sliceFootprint, withAdded, withBoundary, withCapacity, withTier, without } from '../../loadout/build';
  import type { CatalogDoc, LoadoutSlice, TankGroup } from '../../loadout/model';
  import { qty } from '../../vessel/build';
  import Button from '../../ui/Button.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import { fmtLitres, fmtMass, resourceCode, resourceHue, tierName } from './codes';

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
    /** Load it for the engine that draws from it. */
    onengine: () => void;
    ondismiss: () => void;
  }
  let { tank, catalog, editable, pending, refusal, onapply, onengine, ondismiss }: Props = $props();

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
  function tierTitle(tier: number): string {
    const t = tiers.find((x) => x.tier === tier);
    const name = tierName(tier, catalog).long;
    if (!t) return name;
    const room = t.volumePenalty > 0 ? `takes ${Math.round(t.volumePenalty * 100)}% more room` : 'takes no extra room';
    const cooler = t.coolingMaxStage === 0 ? 'no cryocooler' : t.coolingMaxStage === 1 ? 'one-stage cryocooler' : `${t.coolingMaxStage}-stage cryocooler`;
    // What the server simulates of the tier: the boil-off left with the
    // cooler at full.
    const left = t.boiloffFraction[t.boiloffFraction.length - 1];
    const boiloff = left === undefined || left >= 1 ? '' : left <= 0 ? ', no boil-off with the cooler running' : `, ${Math.round(left * 100)}% of the boil-off with the cooler running`;
    return `${name}: ${room}, ${cooler}${boiloff}`;
  }
</script>

<div class="te" class:te--pending={pending} aria-busy={pending}>
  <!-- The tank, to scale. -->
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="te__bar" bind:this={bar} onpointermove={onmove} onpointerup={onup} onpointercancel={oncancel}>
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
        <div class="te__tiers" role="radiogroup" aria-label="{s.resource} insulation">
          {#each tiers as t (t.tier)}
            <button
              type="button"
              class="te__tier"
              class:te__tier--on={t.tier === s.tier}
              role="radio"
              aria-checked={t.tier === s.tier}
              disabled={!can}
              title={tierTitle(t.tier)}
              onclick={() => t.tier !== s.tier && send(withTier(tank.slices, i, t.tier))}
            >{tierName(t.tier, catalog).short}</button>
          {/each}
          <span class="te__tiernote">{tierName(s.tier, catalog).long}</span>
        </div>
      {/if}
    </div>
  {:else}
    {#if tank.uninitialised}
      <p class="te__none">Not loaded yet. It is loaded for the first engine connected to it; left like this it launches empty.</p>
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
      <span class="te__add">Add</span>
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
    <span class="te__spacer"></span>
    <Button label="For engine" disabled={!can} title="Load it for the engine that draws from it, in the proportions that engine burns" onclick={() => can && onengine()} />
    <Button label="Auto" disabled={!can || tank.uninitialised} title="Return to automatic loading: for the engine that draws from it, or not loaded until one does" onclick={() => send([])} />
  </div>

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

  /* One of a few, as ui/Segmented draws it; here the chosen one is the
     server's, never the click's. */
  .te__tiers { display: flex; align-items: center; padding-left: 14px; }
  .te__tier {
    height: 20px;
    padding: 0 7px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--nv-select);
    font: inherit;
    font-size: var(--nv-t-micro);
    cursor: pointer;
  }
  .te__tier:hover:not(:disabled) { background: var(--nv-raise); }
  .te__tier:disabled { opacity: 0.5; cursor: default; }
  .te__tier--on { color: var(--nv-fg); font-weight: 700; border-bottom-color: var(--nv-select); cursor: default; opacity: 1 !important; }
  .te__tier:focus-visible { outline: 1px solid var(--nv-select); outline-offset: -1px; }
  .te__tiernote { margin-left: 8px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  .te__free { flex-wrap: wrap; row-gap: 2px; }
  .te__freetext { flex: 1 1 auto; color: var(--nv-fg-2); white-space: nowrap; }
  /* Only while a boundary is held past the tank; the server would refuse it. */
  .te__over { color: var(--nv-fg); font-weight: 700; }
  .te__add { color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .te__mass { flex-wrap: wrap; column-gap: 8px; row-gap: 2px; color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
  .te__mass span { white-space: nowrap; }
  .te__mass b { color: var(--nv-fg); }
  .te__spacer { flex: 1 1 auto; }
  .te__none { margin: 0; color: var(--nv-fg-3); line-height: 1.4; }
  .te__sent { margin: 0; color: var(--nv-select); }
  .te__refusal { display: flex; align-items: flex-start; gap: 8px; padding-top: 4px; border-top: 1px solid var(--nv-rule); }
  .te__refusal :global(.rf) { flex: 1 1 auto; min-width: 0; }
</style>
