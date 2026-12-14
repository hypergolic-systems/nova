<script lang="ts">
  // One producer or consumer, or a group of identical ones:
  //
  //   ● Solar arrays ×24                 41.6 kW
  //   ■ CO₂ scrubbers 3 of 4   1 saturated   1.26 kW
  //   ○ Fuel cells ×4   start below 20%      [Start]
  //
  // The lamp is the state; the button is the action. They are never the
  // same element, so a control cannot be misread as a status.

  import { effectiveRate, sampleRamp, timeToBound, type Unit } from '../design/model';
  import Button from './Button.svelte';
  import Gauge from './Gauge.svelte';
  import { fmtEta, fmtPercent, fmtQty } from './format';

  interface Props {
    unit: Unit;
    flowUnit: string;
    member?: boolean;
    open?: boolean;
    ontoggle?: () => void;
    oncontrol?: (controlId: string) => void;
    onenter?: () => void;
    onleave?: () => void;
    /** Simulation time, for a level under the row. */
    ut?: number;
  }
  let { unit, flowUnit, member = false, open, ontoggle, oncontrol, onenter, onleave, ut = 0 }: Props = $props();

  // The level under the row: how full, how much, and when it gets there.
  const sub = $derived.by(() => {
    const s = unit.sub;
    if (!s) return undefined;
    if (!s.level) return { label: s.label, text: s.text };
    const r = s.level;
    const v = sampleRamp(r, ut);
    const f = r.max > 0 ? v / r.max : 0;
    const amount = s.unit === '%' || !s.unit ? fmtPercent(f) : (() => { const q = fmtQty(v, s.unit, r.max); return `${q.text} ${q.unit}`; })();
    const eta = effectiveRate(r, ut) !== 0 ? timeToBound(r, ut) : null;
    const heading = s.heading ?? (effectiveRate(r, ut) > 0 ? 'full' : 'empty');
    return { label: s.label, text: s.text, fraction: f, amount, eta: eta === null ? null : `${heading} ${fmtEta(eta)}` };
  });

  const expandable = $derived(open !== undefined);
  const q = $derived(fmtQty(unit.value, flowUnit));
  const partial = $derived(unit.count > 1 && unit.active > 0 && unit.active < unit.count);
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="ur ur--{unit.state}"
  class:ur--member={member}
  class:ur--switched={!!unit.control}
  class:ur--bare={flowUnit === ''}
  onmouseenter={onenter}
  onmouseleave={onleave}
>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <svelte:element
    this={expandable ? 'button' : 'span'}
    class="ur__main"
    class:ur__main--expandable={expandable}
    type={expandable ? 'button' : undefined}
    aria-expanded={expandable ? open : undefined}
    onclick={expandable ? ontoggle : undefined}
  >
    <span class="ur__lamp" aria-label={unit.state} role="img"></span>
    <span class="ur__name">{unit.name}</span>
    {#if unit.count > 1}
      <span class="ur__count">{partial ? `${unit.active} of ${unit.count}` : `×${unit.count}`}</span>
    {/if}
    {#if expandable}
      <svg class="ur__chev" class:ur__chev--open={open} viewBox="0 0 8 8" aria-hidden="true">
        <path d="M2.5 1.5 L5.5 4 L2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" />
      </svg>
    {/if}
    {#if unit.note}<span class="ur__note">{unit.note}</span>{/if}
  </svelte:element>
  {#if flowUnit === ''}
    <!-- A flow with no unit has rows and no figures: the lamp and the
         note say it all, and only a unit that is not running is worded. -->
    {#if unit.state !== 'on'}<span class="ur__value ur__value--idle">{unit.state}</span>{/if}
  {:else if unit.state === 'on' || unit.value > 0}
    <span class="ur__value">{q.text}<span class="nv-unit"> {q.unit}</span></span>
  {:else}
    <span class="ur__value ur__value--idle">{unit.state === 'fault' ? 'fault' : unit.state}</span>
  {/if}
  {#if unit.control}
    <Button
      label={unit.control.label}
      pending={unit.control.pending}
      onclick={() => oncontrol?.(unit.control!.id)}
    />
  {/if}
</div>
{#if sub}
  <div class="ur__sub" class:ur__sub--member={member}>
    <span class="ur__sub-label">{sub.label}</span>
    {#if sub.fraction !== undefined}
      <span class="ur__sub-gauge"><Gauge fraction={sub.fraction} slim /></span>
      <span class="ur__sub-amount">{sub.amount}</span>
    {/if}
    {#if sub.text}<span class="ur__sub-text">{sub.text}</span>{/if}
    {#if sub.eta}<span class="ur__sub-eta">{sub.eta}</span>{/if}
  </div>
{/if}

<style>
  .ur {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: var(--nv-row);
  }
  .ur--member { color: var(--nv-fg-2); min-height: calc(var(--nv-row) - 2px); }
  .ur__main {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 5px;
    align-self: stretch;
    padding: 0;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
  }
  .ur__main--expandable { cursor: pointer; }
  .ur__main--expandable:hover { background: var(--nv-raise); }
  .ur--member .ur__main { padding-left: 10px; }

  .ur__lamp {
    flex: 0 0 7px;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    border: 1px solid var(--nv-fg-3);
  }
  /* Running is the normal state and gets a quiet lamp. Green is kept for
     equipment the player switched on and can switch off. */
  .ur--on .ur__lamp { background: var(--nv-fg-3); }
  .ur--on.ur--switched .ur__lamp { background: var(--nv-on); border-color: var(--nv-on); }
  .ur--fault .ur__lamp { background: var(--nv-caution); border-color: var(--nv-caution); border-radius: 0; }

  /* Short of room, the note gives way before the name does. */
  .ur__name { flex: 0 1 auto; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ur__count { flex: 0 0 auto; color: var(--nv-fg-2); font-size: var(--nv-t-micro); white-space: nowrap; }
  .ur__chev { flex: 0 0 8px; width: 8px; height: 8px; color: var(--nv-fg-3); transition: transform var(--nv-fast) var(--nv-ease); }
  .ur__chev--open { transform: rotate(90deg); }
  .ur__note {
    flex: 0 1000 auto;
    min-width: 0;
    margin-left: auto;
    color: var(--nv-fg-2);
    font-size: var(--nv-t-micro);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .ur--fault .ur__note, .ur--fault .ur__name { color: var(--nv-caution); }
  .ur__value { flex: 0 0 auto; min-width: 62px; text-align: right; white-space: nowrap; }
  .ur__value--idle { color: var(--nv-fg-3); }
  .ur--bare .ur__value { min-width: 0; }

  /* A level that belongs to the row above: quieter, indented under the
     name, the gauge slim so it is not read as a store of the vessel. */
  .ur__sub {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: calc(var(--nv-row) - 6px);
    margin-top: -3px;
    padding-left: 12px;
    color: var(--nv-fg-2);
    font-size: var(--nv-t-micro);
  }
  .ur__sub--member { padding-left: 22px; }
  .ur__sub-label { flex: 0 0 auto; white-space: nowrap; }
  .ur__sub-gauge { flex: 0 1 72px; min-width: 32px; }
  .ur__sub-amount { flex: 0 0 auto; color: var(--nv-fg); white-space: nowrap; }
  .ur__sub-text { flex: 0 1 auto; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ur__sub-eta { flex: 0 0 auto; margin-left: auto; white-space: nowrap; }
</style>
