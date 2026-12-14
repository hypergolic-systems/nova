<script lang="ts">
  // The one text input: search, and renaming. A well, like a gauge track,
  // with a cyan edge while it has focus (cyan: the player is acting here).
  //
  // Enter commits, Escape cancels; both are reported and neither changes
  // `value` by itself. `clearable` adds a button that empties the field.

  import type { Snippet } from 'svelte';

  interface Props {
    value: string;
    placeholder?: string;
    /** Accessible name; there is no visible label. */
    label: string;
    clearable?: boolean;
    disabled?: boolean;
    /** The input element, for the owner to focus. */
    el?: HTMLInputElement | null;
    onenter?: (value: string) => void;
    onescape?: () => void;
    /** A glyph before the text (the search lens). */
    lead?: Snippet;
  }
  let {
    value = $bindable(),
    placeholder = '',
    label,
    clearable = false,
    disabled = false,
    el = $bindable(null),
    onenter,
    onescape,
    lead,
  }: Props = $props();

  function onkeydown(e: KeyboardEvent): void {
    // Keys typed here are text, not game or page shortcuts.
    e.stopPropagation();
    if (e.key === 'Enter') onenter?.(value);
    else if (e.key === 'Escape') {
      onescape?.();
      el?.blur();
    }
  }
</script>

<span class="tf" class:tf--disabled={disabled}>
  {#if lead}<span class="tf__lead">{@render lead()}</span>{/if}
  <input
    bind:this={el}
    bind:value
    class="tf__input"
    type="text"
    spellcheck="false"
    autocomplete="off"
    aria-label={label}
    {placeholder}
    {disabled}
    {onkeydown}
  />
  {#if clearable && value !== ''}
    <button type="button" class="tf__clear" aria-label="Clear" onclick={() => { value = ''; el?.focus(); }}>
      <svg viewBox="0 0 8 8" width="8" height="8" aria-hidden="true"><path d="M1 1l6 6M7 1l-6 6" stroke="currentColor" stroke-width="1.3" /></svg>
    </button>
  {/if}
</span>

<style>
  .tf {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    height: 22px;
    padding: 0 6px;
    background: var(--nv-well);
    border-radius: var(--nv-radius);
    box-shadow: inset 0 0 0 1px transparent;
    transition: box-shadow var(--nv-fast) var(--nv-ease);
  }
  .tf:focus-within { box-shadow: inset 0 0 0 1px var(--nv-select); }
  .tf--disabled { opacity: 0.4; }
  .tf__lead { flex: 0 0 auto; display: flex; color: var(--nv-fg-2); }
  .tf__input {
    flex: 1 1 auto;
    min-width: 0;
    padding: 0;
    border: 0;
    outline: 0;
    background: none;
    color: var(--nv-fg);
    font: inherit;
    user-select: text;
  }
  .tf__input::placeholder { color: var(--nv-fg-3); }
  .tf__clear {
    flex: 0 0 auto;
    display: flex;
    padding: 3px;
    border: 0;
    background: none;
    color: var(--nv-fg-2);
    cursor: pointer;
  }
  .tf__clear:hover { color: var(--nv-fg); }
</style>
