<script lang="ts">
  // Tests only: Dragonglass's PunchThrough as the placeholder it draws,
  // with no compositor behind it (vitest.config.ts aliases the package).
  import type { Snippet } from 'svelte';
  let { id, children }: { id: string; chroma?: readonly [number, number, number]; children?: Snippet } = $props();
</script>

<div class="punch-through" data-punch-id={id}>{@render children?.()}</div>
