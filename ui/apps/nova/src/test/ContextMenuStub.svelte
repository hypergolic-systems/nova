<script lang="ts">
  // Tests only: Dragonglass's ContextMenu as plain buttons. The real one
  // comes with the whole of @dragonglass/instruments, whose 3-D
  // instruments do not load under vitest (vitest.config.ts aliases it).
  interface Item { label: string; onSelect: () => void; disabled?: boolean }
  let { items, onDismiss }: { items: Item[]; x: number; y: number; onDismiss?: () => void } = $props();
</script>

<div class="ctx-menu" role="menu">
  {#each items as item (item.label)}
    <button type="button" role="menuitem" class="ctx-menu__item" disabled={item.disabled} onclick={() => item.onSelect()}>{item.label}</button>
  {/each}
  <button type="button" class="ctx-menu__dismiss" onclick={() => onDismiss?.()}>dismiss</button>
</div>
