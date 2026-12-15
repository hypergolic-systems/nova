<script lang="ts">
  // Where the staging stack sits: where stock puts its stager, at the
  // right edge of the screen, bottom-anchored, in the editor and in
  // flight alike. The rack (SideRack) docks above it: the dock reports
  // its height as `--nova-stager-h` on <html> and the rack's bottom
  // clears it.
  import { onDestroy, type Snippet } from 'svelte';

  let { children }: { children: Snippet } = $props();

  /** Space kept between the screen's edges and the stack, and between
   *  the stack and the rack above it, px. */
  const INSET = 12;

  let el = $state<HTMLElement | null>(null);

  function publish(height: number): void {
    document.documentElement.style.setProperty('--nova-stager-h', height > 0 ? `${height + INSET * 2}px` : '0px');
  }

  $effect(() => {
    if (!el || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver(() => publish(el!.getBoundingClientRect().height));
    ro.observe(el);
    return () => ro.disconnect();
  });
  onDestroy(() => document.documentElement.style.removeProperty('--nova-stager-h'));
</script>

<div class="stager-dock" bind:this={el} style:right="{INSET}px" style:bottom="{INSET}px">
  {@render children()}
</div>

<style>
  .stager-dock {
    position: fixed;
    z-index: 55;
    display: flex;
    flex-direction: column;
    align-items: flex-end;
  }
</style>
