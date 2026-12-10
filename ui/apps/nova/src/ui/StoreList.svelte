<script lang="ts">
  // A list of stores with drill-down. A row that sums several stores
  // opens to its members, worst first, eight at a time: on a station
  // with 38 batteries the first eight are the eight to worry about.

  import { effectiveRate, sampleRamp, timeToBound, type Control, type Severity, type Store } from '../design/model';
  import Button from './Button.svelte';
  import StoreRow from './StoreRow.svelte';
  import { fmtQty, fmtRate } from './format';

  interface Props {
    stores: Store[];
    ut: number;
    severityOf?: (store: Store) => Severity;
    /** Column captions above the first row. 'amount': that column only,
     *  for stores that are not flowing (a craft in the editor). */
    captions?: boolean | 'amount';
    /** By store id: a line under that row saying the state of something
     *  that belongs to the store (a tank's cooler), with its one action.
     *  Shown under members, and under a store that has none. */
    actions?: Record<string, { lamp?: boolean; state: string; control?: Control }>;
    oncontrol?: (controlId: string) => void;
    /** Pointer over a row, for lighting what it stands for in the scene. */
    onrowenter?: (store: Store) => void;
    onrowleave?: () => void;
  }
  let { stores, ut, severityOf, captions = true, actions, oncontrol, onrowenter, onrowleave }: Props = $props();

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
  // A caption over a column with nothing in it is noise: tanks at rest
  // have no rate and no time left.
  const flowing = $derived(stores.some((s) => rate(s) !== null || eta(s) !== null));
  // A group of one still opens when its one member has something to say.
  const hasAction = (s: Store): boolean => !!actions && (s.children ?? []).some((c) => actions[c.id]);
</script>

{#snippet action(store: Store)}
  {@const a = actions?.[store.id]}
  {#if a}
    <div class="sl__action">
      {#if a.lamp !== undefined}<span class="sl__lamp" class:sl__lamp--on={a.lamp}></span>{/if}
      <span class="sl__state">{a.state}</span>
      {#if a.control}
        <Button label={a.control.label} pending={a.control.pending} onclick={() => oncontrol?.(a.control!.id)} />
      {/if}
    </div>
  {/if}
{/snippet}

<div class="sl">
  {#if captions && stores.length > 0}
    <div class="sl__captions" aria-hidden="true">
      <span></span><span></span><span>amount</span>
      {#if captions === true && flowing}<span>rate</span><span>time left</span>{/if}
    </div>
  {/if}
  {#each stores as s, i (s.id)}
    {#if s.where && s.where !== stores[i - 1]?.where}
      <div class="sl__group">{s.where}</div>
    {/if}
    {@const expandable = (s.children?.length ?? 0) > (hasAction(s) ? 0 : 1)}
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
      onenter={onrowenter ? () => onrowenter(s) : undefined}
      onleave={onrowleave}
    />
    {#if s.note}<div class="sl__note">{s.note}</div>{/if}
    {#if !s.children?.length}{@render action(s)}{/if}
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
            onenter={onrowenter ? () => onrowenter(c) : undefined}
            onleave={onrowleave}
          />
          {@render action(c)}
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
  .sl__action {
    display: flex;
    align-items: center;
    gap: 6px;
    min-height: var(--nv-row);
    padding-left: 10px;
    color: var(--nv-fg-2);
    font-size: var(--nv-t-micro);
  }
  .sl__lamp { flex: 0 0 7px; width: 7px; height: 7px; border-radius: 50%; border: 1px solid var(--nv-fg-3); }
  .sl__lamp--on { background: var(--nv-on); border-color: var(--nv-on); }
  .sl__state { flex: 1 1 auto; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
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
