<script lang="ts">
  // The one button. Cyan, because cyan is what the player can act on.
  // The label is the action it performs ("Deploy"), never the current
  // state: state is shown by a lamp next to it.
  //
  // `pending` means the command is sent and the world has not answered.
  // The button holds its label, goes dashed and ignores clicks, so a
  // click reads as registered without the view claiming a state the
  // server has not confirmed.

  import type { Snippet } from 'svelte';

  interface Props {
    label?: string;
    pending?: boolean;
    disabled?: boolean;
    /** Filled: the single primary action on a surface. */
    primary?: boolean;
    /** Lit: for a toggle that is currently engaged. */
    engaged?: boolean;
    title?: string;
    onclick?: (e: MouseEvent) => void;
    children?: Snippet;
  }
  let { label, pending = false, disabled = false, primary = false, engaged = false, title, onclick, children }: Props = $props();
</script>

<button
  type="button"
  class="b"
  class:b--pending={pending}
  class:b--primary={primary}
  class:b--engaged={engaged}
  disabled={disabled || pending}
  aria-busy={pending}
  {title}
  {onclick}
>
  {#if children}{@render children()}{:else}{label}{/if}
</button>

<style>
  .b {
    flex: 0 0 auto;
    height: 18px;
    padding: 0 7px;
    border: 1px solid color-mix(in srgb, var(--nv-select) 55%, transparent);
    border-radius: var(--nv-radius);
    background: transparent;
    color: var(--nv-select);
    font: inherit;
    font-size: var(--nv-t-micro);
    line-height: 16px;
    white-space: nowrap;
    cursor: pointer;
    transition: background var(--nv-fast) var(--nv-ease), border-color var(--nv-fast) var(--nv-ease);
  }
  .b:hover:not(:disabled) {
    background: color-mix(in srgb, var(--nv-select) 16%, transparent);
    border-color: var(--nv-select);
  }
  .b:active:not(:disabled) { background: color-mix(in srgb, var(--nv-select) 30%, transparent); }
  .b--primary {
    background: var(--nv-select);
    color: var(--nv-on-ink);
    font-weight: 700;
  }
  .b--primary:hover:not(:disabled) { background: #8ad9ff; }
  .b--engaged {
    border-color: var(--nv-on);
    color: var(--nv-on);
  }
  .b--pending { border-style: dashed; cursor: default; opacity: 0.75; }
  .b:disabled:not(.b--pending) { opacity: 0.4; cursor: default; }
</style>
