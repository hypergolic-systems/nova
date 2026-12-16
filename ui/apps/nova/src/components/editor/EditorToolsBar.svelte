<script lang="ts">
  // The editor's bar across the bottom: what KSP's editor does with the
  // part in hand. The craft, its history and its files are the toolbar's
  // across the top (EditorToolbar); the parts browser and the rack stop
  // above this bar (EDITOR_BOTTOM_BAR).
  //
  //   TOOL                       SYMMETRY         ALIGN
  //   PLACE OFFSET ROTATE ROOT   − ×4 + RADIAL    SNAP LOCAL
  //
  // Each button is an EditorAction to nova-server, which passes it on to
  // KSP; never through Dragonglass. What is lit is what KSP says its editor
  // shows (`NovaEditorState`, ./editor-state.ts), not what was pressed.
  // (The subscription is EditorHud's; this component imports nothing of
  // Dragonglass's, so it cannot send to it.)
  //
  // Stock's controls, and where each went:
  //   toolsUI place / move / rotate / root  PLACE OFFSET ROTATE ROOT: EditorAction TOOL
  //   symmetryButton (left, right click)    SYMMETRY − and +: EditorAction SYMMETRY
  //   symmetryButton (middle click)         RADIAL / MIRROR: EditorAction SYMMETRY_METHOD
  //   angleSnapButton                       SNAP: EditorAction ANGLE_SNAP
  //   coordSpaceBtn, radialSymmetryBtn      LOCAL / ABS: EditorAction COORDINATE_SPACE
  //                                         (stock's F key: the gizmo's axes while
  //                                         one is up, else radial symmetry's axis)
  //
  // One action at a time, with the toolbar's (the actions model is
  // shared); a refusal of one of these is said above this bar.

  import Chip from '../common/Chip.svelte';
  import type { EditorActionsModel } from './editor-actions.svelte';
  import { EDITOR_TOOLS, type EditorToolName, type EditorToolState } from './editor-state';

  interface Props {
    /** KSP's editor's actions, shared with the toolbar. */
    actions: EditorActionsModel;
    /** Whether the server has the editor open. */
    ready: boolean;
    /** What KSP's editor shows, from Dragonglass; null while KSP has
     *  said nothing. */
    shows: EditorToolState | null;
  }
  let { actions, ready, shows }: Props = $props();

  const actionPending = $derived(actions.pending);
  const canAct = $derived(ready && actionPending === null);

  const TOOL_LABEL: Record<EditorToolName, string> = { place: 'Place', offset: 'Offset', rotate: 'Rotate', root: 'Root' };
  const TOOL_TITLE: Record<EditorToolName, string> = {
    place: 'Place parts (stock key 1)',
    offset: 'Move a part of the craft by a gizmo (stock key 2)',
    rotate: 'Turn a part of the craft by a gizmo (stock key 3)',
    root: 'Choose another part as the root (stock key 4)',
  };

  /** A refusal of one of this bar's actions. */
  const refusal = $derived(
    actions.refusal && actions.refusal.action !== 'launch' && actions.refusal.action !== 'exit' ? actions.refusal.text : null,
  );
</script>

<footer class="ebb" aria-label="Editor tools" aria-busy={actionPending !== null}>
  <div class="ebb__cell ebb__cell--tools">
    <span class="ebb__label">Tool</span>
    <div class="ebb__row">
      {#each EDITOR_TOOLS as t (t)}
        <Chip
          kind="latch"
          size="sm"
          intent={shows?.tool === t ? 'ok' : 'idle'}
          pressed={shows?.tool === t}
          pending={actionPending === 'tool'}
          disabled={!canAct}
          label={TOOL_LABEL[t]}
          aria-label={TOOL_LABEL[t]}
          title={TOOL_TITLE[t]}
          onclick={() => actions.tool(t)}
        />
      {/each}
    </div>
  </div>

  <div class="ebb__cell ebb__cell--sym">
    <span class="ebb__label">Symmetry</span>
    <div class="ebb__row">
      <Chip size="sm" label="−" aria-label="Fewer" title="One step less symmetry (stock: Shift-X)" disabled={!canAct} pending={actionPending === 'symmetry'} minWidth="20px" onclick={() => actions.symmetry(false)} />
      <span class="ebb__readout" class:ebb__readout--on={(shows?.symmetry ?? 1) > 1} title="Parts a placement makes">
        {shows ? `×${shows.symmetry}` : '—'}
      </span>
      <Chip size="sm" label="+" aria-label="More" title="One step more symmetry (stock: X)" disabled={!canAct} pending={actionPending === 'symmetry'} minWidth="20px" onclick={() => actions.symmetry(true)} />
      <Chip
        size="sm"
        label={shows?.method === 'mirror' ? 'Mirror' : 'Radial'}
        aria-label="Symmetry method"
        title="Radial or mirror symmetry (stock: R)"
        disabled={!canAct}
        pending={actionPending === 'method'}
        minWidth="58px"
        onclick={() => actions.method()}
      />
    </div>
  </div>

  <div class="ebb__cell ebb__cell--align">
    <span class="ebb__label">Align</span>
    <div class="ebb__row">
      <Chip
        kind="latch"
        size="sm"
        intent={shows?.snap ? 'ok' : 'idle'}
        pressed={shows?.snap ?? false}
        label="Snap"
        aria-label="Snap"
        title="Angle snap (stock: C)"
        disabled={!canAct}
        pending={actionPending === 'snap'}
        onclick={() => actions.snap()}
      />
      <Chip
        size="sm"
        label={shows?.space === 'absolute' ? 'Abs' : 'Local'}
        aria-label="Coordinate space"
        title={shows?.space ? 'The axes a gizmo, or radial symmetry, works in: the part\'s own or the editor\'s (stock: F)' : 'Nothing to set the axes of now: a gizmo is not up, and symmetry is not radial'}
        disabled={!canAct || !shows?.space}
        pending={actionPending === 'space'}
        minWidth="44px"
        onclick={() => actions.space()}
      />
    </div>
  </div>

</footer>

{#if refusal}
  <div class="ebb__refusal" role="alert">
    <span class="ebb__refusal-text">{refusal}</span>
    <Chip size="sm" label="Dismiss" aria-label="Dismiss" title="Dismiss" onclick={() => actions.dismissRefusal()} />
  </div>
{/if}

<style>
  /* The toolbar's chassis, across the bottom: cells with a small label,
     divided by etched verticals, centred. */
  .ebb {
    position: fixed;
    left: 0;
    right: 0;
    bottom: 0;
    height: 48px;
    display: flex;
    align-items: stretch;
    justify-content: center;
    background: var(--bg-panel-strong);
    border-top: 1px solid var(--line-accent);
    box-shadow: 0 0 18px rgba(0, 0, 0, 0.55);
    color: var(--fg);
    font-family: var(--font-mono);
    user-select: none;
    z-index: 60;
    pointer-events: auto;
  }
  .ebb__cell {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 4px;
    padding: 5px 10px;
    box-sizing: border-box;
    flex: 0 0 auto;
    border-left: 1px solid var(--line);
  }
  .ebb__cell:first-child { border-left: none; }
  .ebb__row {
    display: flex;
    align-items: center;
    gap: 3px;
  }
  .ebb__label {
    display: inline-flex;
    align-items: center;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--fg-mute, var(--fg-dim));
    line-height: 1;
    height: 10px;
  }
  .ebb__readout {
    min-width: 3ch;
    text-align: center;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--fg-dim);
  }
  .ebb__readout--on {
    color: var(--accent);
    text-shadow: 0 0 4px var(--accent-glow);
  }
  .ebb :global(.nv-chip__label) { text-transform: uppercase; }

  .ebb__refusal {
    position: fixed;
    bottom: 52px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 61;
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: min(720px, 90vw);
    padding: 4px 6px 4px 10px;
    background: var(--bg-panel-strong);
    border: 1px solid var(--warn);
    color: var(--warn);
    font-family: var(--font-mono);
    font-size: 10px;
    line-height: 1.35;
  }
  .ebb__refusal-text { flex: 1 1 auto; min-width: 0; }
</style>
