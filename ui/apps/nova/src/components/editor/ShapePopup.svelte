<script lang="ts">
  // A procedural part's dimensions (the Payload, the Payload Adapter;
  // docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md §1-§3),
  // opened from the part menu ("Shape…") where the right-click was.
  //
  //   ◇ Payload                                    ×
  //   Diameter          [ 2.5    ] m        0.625–10
  //   Length            [ 4      ] m         0.25–20
  //   Top taper         [ 0      ] × length    0–0.5
  //   ...
  //
  // One field per dimension of the part's definition (CATALOG's
  // PartInfo.shape), showing what the document holds (CraftPart.shape, or
  // the definition's default). A value is sent when it is committed (Enter
  // or leaving the field) as SetPartShape, one step of the craft's history;
  // KSP redraws the part from the server's dimensions. A value outside the
  // range is not sent, and the server's refusal, if any, is said under the
  // fields.

  import { describeFailure } from '@nova/topic-client/core';
  import { useCommands } from '@nova/topic-client/svelte';
  import type { PartDef } from '../../craft/part-info';
  import type { DocPart } from '../../staging/model';
  import { dimLabel, dimUnit } from '../launch/launch-model';

  interface Props {
    part: DocPart;
    def: PartDef;
    /** Where the right-click was, in CSS pixels. */
    x: number;
    y: number;
    onclose: () => void;
  }
  let { part, def, x, y, onclose }: Props = $props();

  const commands = useCommands();
  const dims = $derived(def.shape?.dims ?? []);
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);
  /** A value typed that is not one the dimension takes, by key. */
  let outOfRange = $state<Record<string, string>>({});

  const value = (key: string, fallback: number): number => part.shape?.[key] ?? fallback;
  const show = (v: number): string => String(Number(v.toPrecision(6)));

  function commit(dim: (typeof dims)[number], input: HTMLInputElement): void {
    const v = Number(input.value);
    const now = value(dim.key, dim.defaultValue);
    if (input.value.trim() === '' || !Number.isFinite(v)) {
      input.value = show(now);
      return;
    }
    if (v < dim.min || v > dim.max) {
      outOfRange = { ...outOfRange, [dim.key]: `${dimLabel(dim.key)} is between ${show(dim.min)} and ${show(dim.max)}` };
      return;
    }
    outOfRange = Object.fromEntries(Object.entries(outOfRange).filter(([k]) => k !== dim.key));
    if (v === now) return;
    void commands.run(`shape:${dim.key}`, { case: 'setPartShape', value: { part: part.id, dims: { [dim.key]: v } } });
  }
  function onKey(e: KeyboardEvent, dim: (typeof dims)[number]): void {
    // Keys typed here are numbers, not editor shortcuts.
    e.stopPropagation();
    if (e.key === 'Enter') commit(dim, e.currentTarget as HTMLInputElement);
    else if (e.key === 'Escape') onclose();
  }

  // ----- Placement: beside the pointer, inside the viewport --------

  const MARGIN = 12;
  let el: HTMLDivElement | null = $state(null);
  let placed = $state<{ x: number; y: number } | null>(null);
  $effect(() => {
    if (!el) return;
    const r = el.getBoundingClientRect();
    let px = x + 10;
    if (px + r.width + MARGIN > window.innerWidth) px = x - r.width - 10;
    let py = Math.min(y, window.innerHeight - r.height - MARGIN);
    placed = { x: Math.max(MARGIN, px), y: Math.max(MARGIN, py) };
  });
</script>

<div
  bind:this={el}
  class="shp"
  role="dialog"
  aria-label="Shape of {part.title}"
  style:left="{placed?.x ?? -9999}px"
  style:top="{placed?.y ?? -9999}px"
>
  <header class="shp__titlebar">
    <span class="shp__diamond" aria-hidden="true">◇</span>
    <h2 class="shp__title">{part.title}</h2>
    <button type="button" class="shp__close" aria-label="Close" title="Close" onclick={onclose}>×</button>
  </header>
  <div class="shp__rows">
    {#each dims as d (d.key)}
      {@const v = value(d.key, d.defaultValue)}
      <label class="shp__row">
        <span class="shp__label">{dimLabel(d.key)}</span>
        {#key v}
          <input
            class="shp__input"
            type="number"
            aria-label={dimLabel(d.key)}
            value={show(v)}
            min={d.min}
            max={d.max}
            step="any"
            disabled={commands.isPending(`shape:${d.key}`)}
            onkeydown={(e) => onKey(e, d)}
            onchange={(e) => commit(d, e.currentTarget)}
          />
        {/key}
        <span class="shp__unit">{dimUnit(d.key)}</span>
        <span class="shp__range">{show(d.min)}–{show(d.max)}</span>
      </label>
      {#if outOfRange[d.key]}<p class="shp__note" role="status">{outOfRange[d.key]}</p>{/if}
    {/each}
    {#if refusal}<p class="shp__note" role="alert">{refusal}</p>{/if}
  </div>
</div>

<style>
  /* PartSheet's chassis (the part menu's other popup). */
  .shp {
    position: fixed;
    z-index: 1200;
    width: 352px;
    pointer-events: auto;
    background: var(--bg-panel-strong);
    border: 1px solid var(--line-accent);
    box-shadow: inset 0 0 0 1px rgba(126, 245, 184, 0.045);
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.02em;
    backdrop-filter: blur(14px) saturate(125%);
    -webkit-backdrop-filter: blur(14px) saturate(125%);
  }
  .shp::before {
    content: '';
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    width: 2px;
    background: var(--accent);
    box-shadow: 0 0 8px var(--accent-glow);
    opacity: 0.65;
  }
  .shp__titlebar {
    display: grid;
    grid-template-columns: 14px 1fr 18px;
    align-items: center;
    gap: 8px;
    height: 26px;
    padding: 0 12px;
    background: linear-gradient(90deg, rgba(126, 245, 184, 0.07) 0, rgba(126, 245, 184, 0.03) 60%, transparent 100%);
    border-bottom: 1px solid var(--line);
  }
  .shp__diamond { color: var(--accent); font-family: var(--font-display); font-size: 10px; text-shadow: 0 0 4px var(--accent-glow); }
  .shp__title {
    margin: 0;
    font-family: var(--font-display);
    font-size: 14px;
    letter-spacing: 0.04em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .shp__close {
    appearance: none;
    background: transparent;
    border: 0;
    color: var(--fg-mute);
    font-size: 14px;
    cursor: pointer;
    width: 18px;
    height: 18px;
    padding: 0;
  }
  .shp__close:hover { color: var(--accent); }
  .shp__rows { display: flex; flex-direction: column; gap: 3px; padding: 8px 12px 10px 14px; }
  .shp__row { display: grid; grid-template-columns: minmax(0, 1fr) 68px 52px 64px; align-items: center; column-gap: 6px; min-height: 22px; }
  .shp__label { color: var(--fg-dim); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .shp__unit { color: var(--fg-mute, var(--fg-dim)); font-size: 10px; white-space: nowrap; }
  .shp__range { color: var(--fg-mute, var(--fg-dim)); font-size: 9px; text-align: right; white-space: nowrap; font-variant-numeric: tabular-nums; }
  .shp__input {
    box-sizing: border-box;
    width: 100%;
    padding: 2px 4px;
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid var(--line);
    border-radius: 1px;
    outline: none;
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    text-align: right;
    font-variant-numeric: tabular-nums;
    user-select: text;
    -moz-appearance: textfield;
    appearance: textfield;
  }
  .shp__input::-webkit-inner-spin-button, .shp__input::-webkit-outer-spin-button { -webkit-appearance: none; margin: 0; }
  .shp__input:focus { border-color: var(--accent-dim); }
  .shp__note { margin: 0 0 2px; color: var(--warn); font-size: 10px; line-height: 1.35; }
</style>
