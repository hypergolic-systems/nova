<script lang="ts">
  // What a staged part does, as a shape. Colour says nothing here: an
  // engine and a decoupler are told apart by outline alone.
  //
  //   engine      a nozzle: narrow throat, bell opening downward, drawn
  //               hollow: it burns what tanks feed it
  //   solid motor the same nozzle drawn solid: it carries its own grain,
  //               and once lit burns to empty whatever the throttle
  //   decoupler   two bars pulled apart
  //   both        a nozzle under a parting line (an engine plate)

  import type { StagePartKind } from '../../staging/model';

  interface Props {
    kind: StagePartKind;
  }
  let { kind }: Props = $props();
  const label = $derived(kind === 'engine' ? 'Engine' : kind === 'solid-motor' ? 'Solid motor' : kind === 'decoupler' ? 'Decoupler' : 'Engine and decoupler');
</script>

<svg class="sg" width="12" height="12" viewBox="0 0 12 12" role="img" aria-label={label}>
  {#if kind === 'engine'}
    <path d="M4.3 1.5 H7.7 V4 L10.2 10.5 H1.8 L4.3 4 Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
  {:else if kind === 'solid-motor'}
    <path d="M4.3 1.5 H7.7 V4 L10.2 10.5 H1.8 L4.3 4 Z" fill="currentColor" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
  {:else if kind === 'decoupler'}
    <path d="M1.5 3.2 H10.5 M1.5 8.8 H10.5" fill="none" stroke="currentColor" stroke-width="1.8" />
    <path d="M6 4.6 V7.4" fill="none" stroke="currentColor" stroke-width="1.2" stroke-dasharray="1 0.9" />
  {:else}
    <path d="M1.5 1.8 H10.5" fill="none" stroke="currentColor" stroke-width="1.8" />
    <path d="M4.6 4.2 H7.4 V5.6 L9.8 10.6 H2.2 L4.6 5.6 Z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
  {/if}
</svg>

<style>
  .sg { flex: 0 0 auto; display: block; }
</style>
