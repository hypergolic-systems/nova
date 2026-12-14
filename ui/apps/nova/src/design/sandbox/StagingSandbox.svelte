<script lang="ts">
  // Dev only (`?scene=staging`): the staging stack by itself, in both of
  // its modes, from whatever craft document the server (or the mock) has
  // open. `live` is what flight will show once the server serves a
  // vessel's staging; here it is the same document, read-only, so the two
  // can be compared side by side.

  import StagingStack from '../../components/staging/StagingStack.svelte';
  import { useEditorCraft } from '../../staging/editor.svelte';
  import type { StagingModel } from '../../staging/model';

  const craft = useEditorCraft();
  const design = craft.staging;
  const live: StagingModel = {
    mode: 'live',
    get status() { return design.status; },
    get stale() { return design.stale; },
    // In flight, stages that have fired are gone and empty ones are skipped.
    get stages() { return design.stages.filter((s) => s.partCount > 0).map((s, index) => ({ ...s, index })); },
    unstaged: [],
    get partCount() { return design.partCount; },
    get stageableCount() { return design.stageableCount; },
    looseParts: 0,
    get deltaV() { return design.deltaV; },
    get previewProblem() { return design.previewProblem; },
    busy: false,
    refusal: null,
    act: () => {},
    dismissRefusal: () => {},
    highlight: () => {},
  };
</script>

<div class="sb">
  <section class="sb__card"><h2>Design (editor)</h2><StagingStack model={design} /></section>
  <section class="sb__card"><h2>Live (flight)</h2><StagingStack model={live} /></section>
</div>

<style>
  .sb { display: flex; align-items: flex-start; gap: 24px; padding: 24px; font-family: var(--nv-font); font-size: var(--nv-t-body); color: var(--nv-fg); }
  .sb__card { width: 376px; padding: 8px 12px 12px; background: var(--nv-panel); box-shadow: var(--nv-edge); border-radius: var(--nv-radius); }
  h2 { margin: 0 0 4px; font-size: var(--nv-t-title); line-height: 28px; }
</style>
