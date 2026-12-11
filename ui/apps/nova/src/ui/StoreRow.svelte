<script lang="ts">
  // One stored quantity on one line:
  //
  //   LH₂ ×12  ▮▮▮▮▯▯▯▯   106 kL   −43.2 L/h   reserve 129d
  //   code     level      amount   rate        time to the bound
  //
  // Every store in the UI uses these columns at these widths, so the eye
  // learns one place for "when does it run out": the right-hand edge.
  // A member row (one tank inside a group) swaps the code for its name.

  import type { Severity } from '../design/model';
  import Gauge from './Gauge.svelte';
  import { fmtEta, fmtEtaShort, type Quantity } from './format';

  interface Props {
    code: string;
    name: string;
    count?: number;
    fraction: number;
    amount: Quantity;
    /** Null when steady. */
    rate: Quantity | null;
    /** Seconds until the bound it is heading for. Null when steady. */
    eta: number | null;
    /** Which bound: decides the word in front of the time. */
    heading?: 'empty' | 'full' | 'limit' | 'reserve';
    severity?: Severity;
    reserve?: number;
    /** Member layout: name in place of code, slimmer gauge. */
    member?: boolean;
    where?: string;
    /** Undefined: not expandable. */
    open?: boolean;
    ontoggle?: () => void;
    onenter?: () => void;
    onleave?: () => void;
  }
  let {
    code,
    name,
    count = 1,
    fraction,
    amount,
    rate,
    eta,
    heading = 'empty',
    severity = 'nominal',
    reserve,
    member = false,
    where,
    open,
    ontoggle,
    onenter,
    onleave,
  }: Props = $props();

  const expandable = $derived(open !== undefined);
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<svelte:element
  this={expandable ? 'button' : 'div'}
  class="sr sr--{severity}"
  class:sr--member={member}
  class:sr--expandable={expandable}
  type={expandable ? 'button' : undefined}
  aria-expanded={expandable ? open : undefined}
  title={member ? (where ? `${name}, ${where}` : name) : name}
  onclick={expandable ? ontoggle : undefined}
  onmouseenter={onenter}
  onmouseleave={onleave}
>
  <span class="sr__id">
    {#if member}
      <span class="sr__name">{name}</span>
    {:else}
      <span class="sr__code">{code}</span>
      {#if count > 1}<span class="sr__count">×{count}</span>{/if}
      {#if expandable}
        <svg class="sr__chev" class:sr__chev--open={open} viewBox="0 0 8 8" aria-hidden="true">
          <path d="M2.5 1.5 L5.5 4 L2.5 6.5" fill="none" stroke="currentColor" stroke-width="1.3" />
        </svg>
      {/if}
    {/if}
  </span>
  <span class="sr__gauge"><Gauge {fraction} {severity} {reserve} slim={member} /></span>
  <span class="sr__amount">{amount.text}<span class="nv-unit"> {amount.unit}</span></span>
  {#if !member}
    <span class="sr__rate">
      {#if rate}
        {rate.text}<span class="nv-unit"> {rate.unit}</span>
      {/if}
    </span>
  {/if}
  <span class="sr__eta">
    {#if eta !== null}
      {#if heading === 'empty'}{fmtEta(eta)}{:else if heading === 'reserve'}<span class="sr__bug" title="Time until the reserve line"></span>{fmtEta(eta)}{:else}<span class="sr__heading">{heading} </span>{fmtEtaShort(eta)}{/if}
    {/if}
  </span>
</svelte:element>

<style>
  .sr {
    display: grid;
    grid-template-columns: 52px minmax(48px, 1fr) 62px 70px 60px;
    align-items: center;
    column-gap: 6px;
    width: 100%;
    min-height: var(--nv-row);
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
  }
  .sr--expandable { cursor: pointer; }
  .sr--expandable:hover { background: var(--nv-raise); }
  /* A member gives its rate column to its name: tanks in a group share
     the group's rate, and the name is what tells them apart. */
  .sr--member { grid-template-columns: minmax(96px, 2fr) minmax(30px, 1fr) 62px 60px; color: var(--nv-fg-2); min-height: calc(var(--nv-row) - 2px); }

  .sr__id { display: flex; align-items: baseline; gap: 3px; min-width: 0; white-space: nowrap; }
  .sr__code { font-weight: 700; }
  .sr__count { color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
  .sr__name { overflow: hidden; text-overflow: ellipsis; padding-left: 10px; }
  .sr__chev { width: 8px; height: 8px; align-self: center; color: var(--nv-fg-3); transition: transform var(--nv-fast) var(--nv-ease); }
  .sr__chev--open { transform: rotate(90deg); }

  .sr__amount, .sr__rate, .sr__eta { text-align: right; white-space: nowrap; }
  .sr__rate { color: var(--nv-fg-2); display: flex; justify-content: flex-end; align-items: baseline; gap: 3px; }
  .sr__eta { font-weight: 700; }
  .sr--member .sr__eta { font-weight: 400; }
  /* The cyan tick is the reserve line from the gauge: this time is the
     time to that line, not to empty. */
  .sr__bug { display: inline-block; width: 2px; height: 9px; margin-right: 4px; background: var(--nv-select); vertical-align: -1px; }
  .sr__heading { font-weight: 400; font-size: var(--nv-t-micro); color: var(--nv-fg-2); margin-right: 3px; }

  /* A flagged store colours its time, the thing to act on, and its gauge.
     The amount stays white: it is a measurement, not a verdict. */
  .sr--caution .sr__eta, .sr--caution .sr__code { color: var(--nv-caution); }
  .sr--warning .sr__eta, .sr--warning .sr__code { color: var(--nv-warning); }
</style>
