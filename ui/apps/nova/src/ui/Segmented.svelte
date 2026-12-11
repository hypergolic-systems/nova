<script lang="ts" generics="T extends string">
  // One choice among a few: which vessels the list shows, how it groups.
  // The chosen option is white with a cyan bar under it (the same bar
  // that marks the selected row in a list); the others are cyan, because
  // they are what a click would do. An option may carry a count.

  interface Option {
    id: T;
    label: string;
    count?: number;
    title?: string;
  }
  interface Props {
    options: Option[];
    value: T;
    /** Accessible name for the group. */
    label: string;
    onchange?: (id: T) => void;
  }
  let { options, value = $bindable(), label, onchange }: Props = $props();

  function pick(id: T): void {
    if (id === value) return;
    value = id;
    onchange?.(id);
  }
</script>

<div class="sg" role="radiogroup" aria-label={label}>
  {#each options as o (o.id)}
    <button
      type="button"
      class="sg__opt"
      class:sg__opt--on={o.id === value}
      role="radio"
      aria-checked={o.id === value}
      title={o.title}
      onclick={() => pick(o.id)}
    >
      {o.label}{#if o.count !== undefined}<span class="sg__n">{o.count}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .sg { display: flex; flex: 0 0 auto; }
  .sg__opt {
    height: 22px;
    padding: 0 8px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--nv-select);
    font: inherit;
    white-space: nowrap;
    cursor: pointer;
  }
  .sg__opt:hover { background: var(--nv-raise); }
  .sg__opt--on { color: var(--nv-fg); font-weight: 700; border-bottom-color: var(--nv-select); cursor: default; }
  .sg__n { margin-left: 5px; color: var(--nv-fg-2); font-weight: 400; }
  .sg__opt--on .sg__n { color: var(--nv-fg); }
</style>
