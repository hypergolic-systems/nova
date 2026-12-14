<script lang="ts">
  // Label and value pairs that are not gauges.
  import type { Fact } from '../design/model';
  let { facts }: { facts: Fact[] } = $props();
</script>

<dl class="facts">
  {#each facts as f (f.label)}
    <dt>{f.label}</dt>
    <dd class:nv-sev-caution={f.severity === 'caution'} class:nv-sev-warning={f.severity === 'warning'}>
      {f.value}{#if f.unit}<span class="nv-unit"> {f.unit}</span>{/if}
    </dd>
  {/each}
</dl>

<style>
  .facts {
    display: grid;
    grid-template-columns: auto 1fr;
    column-gap: var(--nv-s3);
    margin: 0;
  }
  dt, dd { min-height: var(--nv-row); display: flex; align-items: center; margin: 0; }
  dt { color: var(--nv-fg-2); white-space: nowrap; }
  dd { justify-content: flex-end; text-align: right; }
</style>
