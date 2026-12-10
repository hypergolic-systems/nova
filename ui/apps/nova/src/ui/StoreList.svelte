<script lang="ts">
  // A list of stores with drill-down. A row that sums several stores
  // opens to its members, worst first, eight at a time: on a station
  // with 38 batteries the first eight are the eight to worry about.

  import type { Snippet } from 'svelte';
  import { effectiveRate, sampleRamp, timeToBound, type Severity, type Store } from '../design/model';
  import StoreRow from './StoreRow.svelte';
  import { fmtQty, fmtRate } from './format';

  interface Props {
    stores: Store[];
    ut: number;
    severityOf?: (store: Store) => Severity;
    /** Column captions above the first row. */
    captions?: boolean;
    /** Rendered on a line under a member row: a per-tank control. */
    memberAction?: Snippet<[Store]>;
    /** Pointer over a member row, for highlighting the part in the scene. */
    onmemberenter?: (store: Store) => void;
    onmemberleave?: () => void;
  }
  let { stores, ut, severityOf, captions = true, memberAction, onmemberenter, onmemberleave }: Props = $props();

  const PAGE = 8;
  let open = $state<Record<string, boolean>>({});
  let shown = $state<Record<string, number>>({});

  const fraction = (s: Store): number => (s.amount.max > 0 ? sampleRamp(s.amount, ut) / s.amount.max : 0);
  // The time shown is the time to whatever the store reaches first that
  // the player cares about: the reserve line if there is one above the
  // floor, otherwise the bound.
  function toReserve(s: Store): number | null {
    if (s.reserve === undefined) return null;
    const r = effectiveRate(s.amount, ut);
    const level = sampleRamp(s.amount, ut);
    const line = s.reserve * s.amount.max;
    return r < 0 && level > line ? (level - line) / -r : null;
  }
  function heading(s: Store): 'empty' | 'full' | 'limit' | 'reserve' {
    if (s.hazard) return 'limit';
    if (toReserve(s) !== null) return 'reserve';
    return effectiveRate(s.amount, ut) > 0 ? 'full' : 'empty';
  }
  function eta(s: Store): number | null {
    if (s.hazard && effectiveRate(s.amount, ut) <= 0) return null;
    return toReserve(s) ?? timeToBound(s.amount, ut);
  }
  function rate(s: Store) {
    const r = effectiveRate(s.amount, ut);
    return r === 0 ? null : fmtRate(r, s.unit);
  }
  // Members: emptiest first, or fullest first for a hazard store.
  function members(s: Store): Store[] {
    return [...(s.children ?? [])].sort((a, b) => (s.hazard ? fraction(b) - fraction(a) : fraction(a) - fraction(b)));
  }
</script>

<div class="sl">
  {#if captions && stores.length > 0}
    <div class="sl__captions" aria-hidden="true">
      <span></span><span></span><span>amount</span><span>rate</span><span>time left</span>
    </div>
  {/if}
  {#each stores as s, i (s.id)}
    {#if s.where && s.where !== stores[i - 1]?.where}
      <div class="sl__group">{s.where}</div>
    {/if}
    {@const expandable = (s.children?.length ?? 0) > (memberAction ? 0 : 1)}
    <StoreRow
      code={s.code}
      name={s.count > 1 ? `${s.name}, ${s.count} stores` : s.name}
      count={s.count}
      fraction={fraction(s)}
      amount={fmtQty(sampleRamp(s.amount, ut), s.unit, s.amount.max)}
      rate={rate(s)}
      eta={eta(s)}
      heading={heading(s)}
      severity={severityOf?.(s) ?? 'nominal'}
      reserve={s.reserve}
      open={expandable ? !!open[s.id] : undefined}
      ontoggle={() => (open[s.id] = !open[s.id])}
    />
    {#if s.note}<div class="sl__note">{s.note}</div>{/if}
    {#if expandable && open[s.id]}
      {@const all = members(s)}
      {@const n = shown[s.id] ?? PAGE}
      <div class="sl__members">
        {#each all.slice(0, n) as c (c.id)}
          <StoreRow
            member
            code={c.code}
            name={c.name}
            where={c.where}
            fraction={fraction(c)}
            amount={fmtQty(sampleRamp(c.amount, ut), c.unit, c.amount.max)}
            rate={rate(c)}
            eta={eta(c)}
            heading={heading(c)}
            severity={severityOf?.(c) ?? 'nominal'}
            onenter={onmemberenter ? () => onmemberenter(c) : undefined}
            onleave={onmemberleave}
          />
          {#if memberAction}{@render memberAction(c)}{/if}
        {/each}
        {#if all.length > n}
          <button type="button" class="sl__more" onclick={() => (shown[s.id] = all.length)}>
            Show all {all.length}
          </button>
        {:else if all.length > PAGE}
          <button type="button" class="sl__more" onclick={() => (shown[s.id] = PAGE)}>Show the lowest {PAGE}</button>
        {/if}
      </div>
    {/if}
  {/each}
</div>

<style>
  .sl { display: flex; flex-direction: column; }
  .sl__captions {
    display: grid;
    grid-template-columns: 52px minmax(48px, 1fr) 62px 70px 60px;
    column-gap: 6px;
    color: var(--nv-fg-3);
    font-size: var(--nv-t-micro);
    text-align: right;
    line-height: 14px;
  }
  /* Stores that belong to a stage or module are listed under its name. */
  .sl__group {
    margin-top: 2px;
    color: var(--nv-fg-2);
    line-height: var(--nv-row);
    border-bottom: 1px solid var(--nv-rule);
  }
  .sl__note { margin: -3px 0 2px 58px; color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
  .sl__members {
    display: flex;
    flex-direction: column;
    margin: 0 0 var(--nv-s1) 3px;
    border-left: 1px solid var(--nv-rule-strong);
  }
  .sl__more {
    align-self: flex-start;
    margin: 2px 0 2px 10px;
    padding: 0;
    border: 0;
    background: none;
    color: var(--nv-select);
    font: inherit;
    font-size: var(--nv-t-micro);
    cursor: pointer;
  }
  .sl__more:hover { text-decoration: underline; }
</style>
