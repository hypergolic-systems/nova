<script lang="ts">
  // Staging stack — vertical list of StageCards, one per stage, drawn
  // like the rocket: the stage that fires first at the bottom, the last
  // at the top (STAGE-27). The same stack in the editor (`design`, the
  // craft document) and in flight (`live`, the vessel's stages still to
  // fire, the next one marked), on nova-server's staging: it reads
  // nothing of KSP's or Dragonglass's staging.
  //
  // Every change is a StagingIntent handed to `ops.act`, which sends one
  // command. Nothing is optimistic: the cards move when the server's
  // frame comes, which precedes the command's result. Meanwhile the
  // stack takes no second change and the icon or card sent for is
  // dashed. A refusal is shown in the server's words above the stack
  // until dismissed.
  //
  // Input capture. The wrapper paints a near-invisible `alpha: 0.05`
  // background so every pixel in the stack's bounds — including the
  // gaps between cards and the scrollbar gutter — passes Dragonglass's
  // `(alpha > 0)` hit test. Without it, wheel events over the
  // inter-card gaps would pass through to KSP (zoom-camera).
  //
  // Auto-scroll. In flight, when the stage that fires next changes, or the
  // number of stages, the bottom card is brought into view with
  // `block: 'nearest'`. Not in the editor: there the stack is a section of
  // the rack (STAGE-63), and placing an engine must not move the rack.
  //
  // Layout. `compact` is the column at the right edge (flight), zoomed to
  // two thirds; `wide` is a section of the editor's rack at its width and
  // at 1:1. In `wide` the rack scrolls the stack: a drag reads how far its
  // nearest `[data-scroll-root]` has scrolled since it began, and scrolls
  // it while the pointer is held near its top or bottom edge.

  import { ContextMenu, type MenuItem } from '@dragonglass/instruments';
  import Chip from '../common/Chip.svelte';
  import StageCard from './StageCard.svelte';
  import { intentFor, targetAt, type Carried, type DropTarget, type RowBox } from '../../staging/drop';
  import { stackShown, type StageRow, type StagingIntent, type StagingModel, type StagingOps } from '../../staging/model';
  import { buildPartMenu, buildStageMenu } from '../../staging/staging-actions';
  import { expandStageGroups, iconKind, iconName, itemLabel, itemTitle, type PartRenderItem } from '../../staging/stage-render';
  import StagingIcon from './StagingIcon.svelte';
  import { edgeScrollSpeed } from '../../util/edge-scroll';
  import { portal } from '../../util/portal';
  import { capStages } from '../../staging/cap';
  import { onDestroy } from 'svelte';

  let {
    model,
    ops,
    layout = 'compact',
    cap,
  }: {
    model: StagingModel;
    ops: StagingOps;
    layout?: 'compact' | 'wide';
    /** Flight: draw the next stage and at most `count - 1` after it, with a
     *  toggle to every stage (STAGE-64); whether it is open is kept at
     *  `storageKey`. Absent: every stage. */
    cap?: { count: number; storageKey: string };
  } = $props();

  const stages = $derived(model.stages);

  // Read before the first drawing, so a stack kept open is open from the
  // start (and keep-in-view below sees every card).
  function storedOpen(): boolean {
    if (!cap) return false;
    try {
      return localStorage.getItem(cap.storageKey) === '1';
    } catch {
      return false; /* disabled storage: closed */
    }
  }
  let expanded = $state(storedOpen());
  function toggleExpanded(): void {
    expanded = !expanded;
    if (!cap) return;
    try {
      localStorage.setItem(cap.storageKey, expanded ? '1' : '0');
    } catch {
      /* disabled storage: not kept */
    }
  }
  const capped = $derived(cap ? capStages(stages, model.next, cap.count, expanded) : { shown: [...stages], hidden: 0, collapsible: false });
  /** The stages drawn, in firing order. */
  const drawn = $derived(capped.shown);
  /** Top of the drawing first: the last stage drawn. */
  const topDown = $derived([...drawn].reverse());
  const design = $derived(model.mode === 'design');
  const editable = $derived(model.status === 'ready' && !model.busy && !model.stale);

  // ---- What was sent, until it is answered ----------------------------

  /** The icon (group key) or card (`s<id>`) a command is on its way for. */
  let sentKey = $state<string | null>(null);
  $effect(() => {
    if (!model.busy) sentKey = null;
  });
  /** Past 400 ms the head says the stack is waiting. */
  let slow = $state(false);
  $effect(() => {
    if (!model.busy) {
      slow = false;
      return;
    }
    const t = setTimeout(() => (slow = true), 400);
    return () => clearTimeout(t);
  });

  function act(intent: StagingIntent | null, key: string | null): void {
    if (!intent || !editable) return;
    sentKey = key;
    ops.act(intent);
  }

  const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;

  let container = $state<HTMLElement | null>(null);

  $effect(() => {
    void model.next;
    void stages.length;
    // Opening or closing the capped stack changes what is drawn above the
    // next stage: bring it back into view (STAGE-27).
    void drawn.length;
    if (!container || model.mode !== 'live') return;
    const cards = container.querySelectorAll<HTMLElement>('[data-stage-id]');
    const bottom = cards[cards.length - 1];
    bottom?.scrollIntoView?.({ block: 'nearest' });
  });

  // ---- Right-click context menu state ----
  //
  // A single menu lives at the StagingStack level so at most one is
  // open at a time.
  let menu = $state<{ items: MenuItem[]; x: number; y: number } | null>(null);

  function openMenu(items: MenuItem[], e: MouseEvent | KeyboardEvent): void {
    let x = 0;
    let y = 0;
    if (e instanceof MouseEvent) {
      x = e.clientX;
      y = e.clientY;
    } else {
      const target = e.currentTarget as Element | null;
      if (target) {
        const r = target.getBoundingClientRect();
        x = r.right;
        y = r.bottom;
      }
    }
    menu = { items, x, y };
  }

  // Client-only "ungroup" state: group keys whose symmetry group the
  // player has asked to see part by part. The server never learns of it;
  // moves from a single part's icon carry that part alone.
  let ungrouped = $state<Set<string>>(new Set());

  function toggleUngroup(key: string): void {
    const next = new Set(ungrouped);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    ungrouped = next;
  }

  function onPartContext(item: PartRenderItem, stage: number, e: MouseEvent | KeyboardEvent): void {
    if (!editable) return;
    const items = buildPartMenu(item, stage, stages, (i) => act(i, item.group.key), toggleUngroup, (k) => ungrouped.has(k), design);
    openMenu(items, e);
  }

  function onStageContext(stage: StageRow, e: MouseEvent): void {
    if (!editable) return;
    openMenu(buildStageMenu(stage, (i) => act(i, `s${stage.id}`)), e);
  }

  // Hover-to-highlight: the parts an icon stands for, lit in the scene
  // as stock's stager does; leaving clears. An icon that goes from under
  // the pointer (its stage fired, another vessel) hears no leave: its
  // parts are put out when none of them is in the stack any more.
  let lit: readonly number[] | null = null;
  function onPartHover(parts: readonly number[] | null): void {
    lit = parts;
    ops.highlight(parts ? [...parts] : []);
  }
  $effect(() => {
    const shown = new Set<number>();
    for (const st of stages) for (const g of st.groups) for (const p of g.parts) shown.add(p);
    for (const g of model.unstaged) for (const p of g.parts) shown.add(p);
    if (lit && !lit.some((p) => shown.has(p))) onPartHover(null);
  });

  // ---- Drag-and-drop -----------------------------------------
  //
  // Two gesture flavours share the same pointerdown threshold +
  // document-level move/up tracking:
  //
  //   'part'   — the user pressed on a part icon. Dropped on a card, the
  //              part (or its symmetry group, if the icon is the
  //              consolidated one) goes into that stage; dropped near a
  //              card's edge or beyond the end cards, into a new stage
  //              there; on the "not staged" card, out of staging.
  //
  //   'stage'  — the user pressed on a stage card's body, outside any
  //              icon. The drop target is a place between cards; the
  //              stage moves there.
  //
  // Where a drop goes is `drop.targetAt` and what it asks for is
  // `drop.intentFor`, the same functions the menus use. Both read the
  // cards' rectangles as they were when the drag began (`rows`):
  // siblings transform during a stage-drag, and a live read would see
  // the shifted positions and oscillate.

  type DragState =
    | {
        kind: 'part';
        item: PartRenderItem;
        carried: Carried;
        ghostX: number;
        ghostY: number;
        startX: number;
        startY: number;
        rows: RowBox[];
        left: number;
        right: number;
        active: boolean;
        target: DropTarget | null;
        pointerX: number;
        pointerY: number;
        scrolled: number;
      }
    | {
        kind: 'stage';
        stage: StageRow;
        carried: Carried;
        startX: number;
        startY: number;
        currentY: number;
        // Client-px bounds captured at drag start — used to clamp
        // the card's live translateY so it never leaves the visible
        // stack.
        cardInitialTop: number;
        cardInitialBottom: number;
        stackTop: number;
        stackBottom: number;
        rows: RowBox[];
        left: number;
        right: number;
        active: boolean;
        target: DropTarget | null;
        pointerX: number;
        pointerY: number;
        /** How far the scroll root has scrolled since the drag began, px:
         *  the rectangles above are from then. */
        scrolled: number;
      };

  const DRAG_THRESHOLD_PX = 5;
  // The compact `.nova-stager` applies `zoom: 0.67` so authored pixels
  // render as 0.67× visible. The dragged card's transform lives inside that
  // zoom context too, so we scale the client-px cursor delta up by 1/ZOOM.
  // The wide stack is not zoomed.
  const zoom = $derived(layout === 'wide' ? 1 : 0.67);
  // Flex gap between cards, in authored px — must stay in lockstep
  // with `.staging-stack-inner { gap: 6px }` below.
  const STACK_GAP_PX = 6;

  let drag = $state<DragState | null>(null);

  // True for a single frame straddling the drop, so cards snap to
  // translate(0) in the same tick their content changes instead of
  // animating back from their drag-time offsets.
  let settling = $state(false);

  /** The cards' rectangles now, top-down, as drop.ts reads them. */
  function snapshot(): { rows: RowBox[]; left: number; right: number; top: number; bottom: number } {
    const rows: RowBox[] = [];
    const r = container?.getBoundingClientRect();
    for (const el of container ? Array.from(container.querySelectorAll<HTMLElement>('[data-stage-id], [data-unstaged]')) : []) {
      const b = el.getBoundingClientRect();
      const target = el.dataset.stageId !== undefined
        ? { kind: 'stage' as const, stage: Number(el.dataset.stageId) }
        : { kind: 'unstaged' as const };
      rows.push({ target, top: b.top, bottom: b.bottom });
    }
    return { rows, left: r?.left ?? 0, right: r?.right ?? 0, top: r?.top ?? 0, bottom: r?.bottom ?? 0 };
  }

  function onPartDragStart(item: PartRenderItem, from: number, e: PointerEvent): void {
    if (!editable) return;
    const s = snapshot();
    drag = {
      kind: 'part',
      item,
      carried: { kind: 'parts', key: item.group.key, parts: item.group.parts, from },
      ghostX: e.clientX,
      ghostY: e.clientY,
      startX: e.clientX,
      startY: e.clientY,
      rows: s.rows,
      left: s.left,
      right: s.right,
      active: false,
      target: null,
      pointerX: e.clientX,
      pointerY: e.clientY,
      scrolled: 0,
    };
    beginDragListeners();
  }

  function onStageDragStart(stage: StageRow, e: PointerEvent): void {
    if (!editable) return;
    const s = snapshot();
    const card = s.rows.find((r) => r.target.kind === 'stage' && r.target.stage === stage.id);
    drag = {
      kind: 'stage',
      stage,
      carried: { kind: 'stage', key: `s${stage.id}`, stage: stage.id },
      startX: e.clientX,
      startY: e.clientY,
      currentY: e.clientY,
      cardInitialTop: card?.top ?? 0,
      cardInitialBottom: card?.bottom ?? 0,
      stackTop: s.top,
      stackBottom: s.bottom,
      rows: s.rows.filter((r) => r.target.kind === 'stage'),
      left: s.left,
      right: s.right,
      active: false,
      target: null,
      pointerX: e.clientX,
      pointerY: e.clientY,
      scrolled: 0,
    };
    beginDragListeners();
  }

  // Per-card drop hint for a part-drag: the card it would go into, or
  // the edge a new stage would appear at.
  function dropHintFor(stage: StageRow): 'on' | 'above' | 'below' | null {
    if (!drag || drag.kind !== 'part' || !drag.active || !drag.target) return null;
    const t = drag.target;
    if (t.kind === 'stage') return t.stage === stage.id ? 'on' : null;
    if (t.kind === 'gap') {
      // Below the card the gap is before; past the top drawn card, above it.
      const top = drawn[drawn.length - 1];
      if (drawn.some((s) => s.index === t.at)) return t.at === stage.index ? 'below' : null;
      return top && stage.id === top.id && t.at === top.index + 1 ? 'above' : null;
    }
    return null;
  }
  const unstagedHint = $derived(!!drag && drag.kind === 'part' && drag.active && drag.target?.kind === 'unstaged');

  // Authored-pixel translateY for the dragged stage card, clamped so the
  // card stays inside the stack's visible bounds.
  function stageDragTranslate(d: DragState & { kind: 'stage' }): number {
    // The card is laid out where it was, less what has scrolled.
    const delta = d.currentY - d.startY + d.scrolled;
    const minDelta = d.stackTop - d.cardInitialTop;
    const maxDelta = d.stackBottom - d.cardInitialBottom;
    const clamped = Math.max(minDelta, Math.min(maxDelta, delta));
    return clamped / zoom;
  }

  // Sibling shift during a stage-drag, in authored px. In top-down
  // positions (0 is the top card): the dragged card F, the insertion
  // point I (cards above it), and each card N. Cards between slide one
  // slot opposite to the drag, so the drop slot is a visible hole.
  //
  //   I > F (F moving down the drawing): cards with F < N < I shift UP.
  //   I < F (F moving up): cards with I <= N < F shift DOWN.
  function siblingShift(stage: StageRow): number {
    if (!drag || drag.kind !== 'stage' || !drag.active || !drag.target || drag.target.kind !== 'gap') return 0;
    // Positions among the cards drawn (the cap may hide some).
    const n = drawn.length;
    const carried = drag.stage.id;
    const N = n - 1 - drawn.findIndex((s) => s.id === stage.id);
    const F = n - 1 - drawn.findIndex((s) => s.id === carried);
    if (N === F) return 0;
    const I = n - (drag.target.at - (drawn[0]?.index ?? 0));
    const slot = (drag.cardInitialBottom - drag.cardInitialTop) / zoom + STACK_GAP_PX;
    if (I > F && N > F && N < I) return -slot;
    if (I < F && N >= I && N < F) return slot;
    return 0;
  }

  function cardTranslate(stage: StageRow): number | null {
    if (!drag || drag.kind !== 'stage' || !drag.active) return null;
    if (drag.stage.id === stage.id) return stageDragTranslate(drag);
    const s = siblingShift(stage);
    return s === 0 ? null : s;
  }

  // What scrolls the stack (the rack's body, in the wide layout), and where
  // it stood when the drag began.
  let scrollRoot: HTMLElement | null = null;
  let scrollStart = 0;
  let edgeFrame = 0;

  function beginDragListeners(): void {
    scrollRoot = container?.closest<HTMLElement>('[data-scroll-root]') ?? null;
    scrollStart = scrollRoot?.scrollTop ?? 0;
    document.addEventListener('pointermove', onDragMove);
    document.addEventListener('pointerup', onDragEnd);
    document.addEventListener('pointercancel', onDragEnd);
    if (scrollRoot) {
      scrollRoot.addEventListener('scroll', retarget);
      edgeFrame = requestAnimationFrame(edgeScroll);
    }
  }

  /** Where the drag would drop now: the pointer against the rectangles
   *  read when it began, moved by what has scrolled since. */
  function retarget(): void {
    if (!drag) return;
    drag.scrolled = scrollRoot ? scrollRoot.scrollTop - scrollStart : 0;
    if (!drag.active) return;
    const inside = drag.pointerX >= drag.left && drag.pointerX <= drag.right;
    drag.target = inside ? targetAt(drag.carried, drag.pointerY + drag.scrolled, drag.rows, stages) : null;
  }

  /** While a drag is held near the scroll root's top or bottom, scroll it. */
  function edgeScroll(): void {
    if (!drag || !scrollRoot) return;
    if (drag.active) {
      const r = scrollRoot.getBoundingClientRect();
      const step = edgeScrollSpeed(drag.pointerY, r.top, r.bottom);
      if (step !== 0) {
        scrollRoot.scrollTop += step;
        retarget();
      }
    }
    edgeFrame = requestAnimationFrame(edgeScroll);
  }

  function onDragMove(e: PointerEvent): void {
    if (!drag) return;
    drag.pointerX = e.clientX;
    drag.pointerY = e.clientY;
    if (drag.kind === 'part') {
      drag.ghostX = e.clientX;
      drag.ghostY = e.clientY;
    } else {
      drag.currentY = e.clientY;
    }
    if (!drag.active) {
      const dx = e.clientX - drag.startX;
      const dy = e.clientY - drag.startY;
      if (dx * dx + dy * dy >= DRAG_THRESHOLD_PX * DRAG_THRESHOLD_PX) drag.active = true;
    }
    retarget();
  }

  function endDragListeners(): void {
    document.removeEventListener('pointermove', onDragMove);
    document.removeEventListener('pointerup', onDragEnd);
    document.removeEventListener('pointercancel', onDragEnd);
    scrollRoot?.removeEventListener('scroll', retarget);
    cancelAnimationFrame(edgeFrame);
    scrollRoot = null;
  }
  onDestroy(endDragListeners);

  function onDragEnd(): void {
    endDragListeners();
    const d = drag;
    if (d && d.active && d.target) act(intentFor(d.carried, d.target, stages), d.carried.key);
    if (d && d.active && d.kind === 'stage') {
      settling = true;
      drag = null;
      // Two frames: the first paints with transitions off and transforms
      // cleared; the second turns transitions back on.
      requestAnimationFrame(() => requestAnimationFrame(() => (settling = false)));
    } else {
      drag = null;
    }
  }

  const unstagedItems = $derived(expandStageGroups(model.unstaged, ungrouped));
  const showHead = $derived(model.stale || !!model.refusal || (model.busy && slow) || (!!model.previewProblem && stages.length > 0) || model.looseParts > 0);
</script>

{#if stackShown(model)}
  <div class="nova-stager" class:nova-stager--wide={layout === 'wide'} class:nova-stager--stale={model.stale} aria-busy={model.busy} aria-label="Staging">
    {#if showHead}
      <div class="stager-head" data-test="stager-head">
        {#if model.stale}
          <p class="stager-head__line stager-head__line--caution">Connection lost. The order is as last reported and cannot be changed.</p>
        {/if}
        {#if model.busy && slow}
          <p class="stager-head__line">Sent. Waiting for nova-server.</p>
        {/if}
        {#if model.previewProblem && stages.length > 0}
          <p class="stager-head__line" data-test="preview-problem">No Δv: {model.previewProblem}</p>
        {/if}
        {#if model.looseParts > 0}
          <p class="stager-head__line">{plural(model.looseParts, 'part')} detached. {model.looseParts === 1 ? 'It keeps its' : 'They keep their'} place in the order.</p>
        {/if}
        {#if model.refusal}
          <div class="stager-head__refusal" role="alert">
            <span>Not done. {model.refusal}</span>
            <Chip kind="action" intent="idle" size="sm" label="DISMISS" aria-label="Dismiss" title="Dismiss" onclick={() => ops.dismissRefusal()} />
          </div>
        {/if}
      </div>
    {/if}

    <button type="button" class="stager-add" disabled={!editable} title="Add an empty stage that fires last" onclick={() => act({ kind: 'add-stage', at: stages.length }, null)}>+ STAGE</button>

    {#if capped.hidden > 0 || capped.collapsible}
      <!-- The flight stack's cap (STAGE-64): the stages beyond it, or back. -->
      <button type="button" class="stager-add stager-more" data-test="stager-more" aria-expanded={expanded} onclick={toggleExpanded}>
        {capped.hidden > 0 ? `+${capped.hidden} more` : 'Show fewer'}
      </button>
    {/if}

    <div class="staging-stack-inner" bind:this={container}>
      {#each topDown as stage (stage.id)}
        <StageCard
          {stage}
          {layout}
          active={stage.id === model.next}
          dropHint={dropHintFor(stage)}
          translateY={cardTranslate(stage)}
          isDragging={drag?.kind === 'stage' && drag.active && drag.stage.id === stage.id}
          {settling}
          {ungrouped}
          sentKey={model.busy ? sentKey : null}
          {editable}
          onPartContext={(item, e) => onPartContext(item, stage.id, e)}
          {onPartHover}
          onPartDragStart={(item, e) => onPartDragStart(item, stage.id, e)}
          {onStageDragStart}
          {onStageContext}
          onRemove={(s) => act({ kind: 'remove-stage', stage: s.id }, `s${s.id}`)}
        />
      {/each}
      {#if unstagedItems.length > 0}
        <!-- Parts that could fire and are in no stage (editor only). -->
        <section class="stage-card stage-card--unstaged" class:stage-card--drop-on={unstagedHint} data-unstaged aria-label="Not staged">
          <header class="stage-card__head">
            <span class="stage-card__head-label">Not staged</span>
          </header>
          <div class="stage-card__icons">
            {#each unstagedItems as item (item.group.key)}
              <StagingIcon
                iconName={iconName(item.group.kind)}
                kind={iconKind(item.group.kind)}
                partKey={item.group.key}
                label={itemLabel(item)}
          title={itemTitle(item)}
                symmetryCount={item.count}
                sent={model.busy && sentKey === item.group.key}
                oncontext={(e) => onPartContext(item, 0, e)}
                onhover={(on) => onPartHover(on ? item.group.parts : null)}
                ondragstart={(e) => onPartDragStart(item, 0, e)}
              />
            {/each}
          </div>
        </section>
      {/if}
    </div>
  </div>
{/if}

<!-- The menu and the ghost go to <body>: in the editor the stack is inside
     the rack, whose transform and overflow would offset and clip them. -->
{#if menu}
  <div use:portal class="stager-portal">
    <ContextMenu
      items={menu.items}
      x={menu.x}
      y={menu.y}
      onDismiss={() => (menu = null)}
    />
  </div>
{/if}

{#if drag && drag.active && drag.kind === 'part'}
  <!-- Part-drag ghost: a small pill pinned to the cursor naming what is
       carried, by title. Stage-drags don't use a ghost — the card
       itself follows the cursor. -->
  <div
    use:portal
    class="drag-ghost drag-ghost--{iconKind(drag.item.group.kind)}"
    style:left="{drag.ghostX}px"
    style:top="{drag.ghostY}px"
  >
    <div class="drag-ghost__chip">{itemLabel(drag.item)}</div>
  </div>
{/if}

<style>
  /* The stack and what is said above it, scaled as one: Propulsion's
     proportional shrink, so the stack matches Dragonglass's panels. */
  .nova-stager {
    display: flex;
    flex-direction: column;
    align-items: flex-end;
    gap: 6px;
    zoom: 0.67;
    color: var(--fg);
    font-family: var(--font-mono);
    /* Staggered entry, last of the HUD's panels. */
    animation: panelIn 0.8s cubic-bezier(0.2, 0.8, 0.25, 1) backwards;
    animation-delay: 0.5s;
  }
  @keyframes panelIn {
    from {
      opacity: 0;
      transform: translateY(6px);
      filter: blur(2px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
      filter: blur(0);
    }
  }
  .nova-stager--stale .staging-stack-inner {
    opacity: 0.55;
  }

  /* What the stack has to say: connection lost, waiting, no figures,
     detached parts, a refusal in the server's words. */
  .stager-head {
    width: 120px;
    box-sizing: border-box;
    padding: 5px 7px;
    background: var(--bg-panel-solid);
    border: 1px solid var(--line);
    font-size: 8px;
    line-height: 1.35;
    color: var(--fg-dim);
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .stager-head__line {
    margin: 0;
  }
  .stager-head__line--caution {
    color: var(--warn);
  }
  .stager-head__refusal {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 4px;
    padding: 4px 5px;
    border: 1px solid var(--warn);
    color: var(--warn);
  }

  /* Add a stage at the top of the stack (fires last), as stock's
     stager does. */
  .stager-add {
    width: 120px;
    padding: 3px 0;
    font-family: var(--font-mono);
    font-size: 8px;
    letter-spacing: 0.18em;
    color: var(--fg-dim);
    background: var(--bg-panel-solid);
    border: 1px dashed var(--line);
    cursor: pointer;
  }
  .stager-add:hover:not(:disabled) {
    color: var(--accent);
    border-color: var(--line-accent);
  }
  .stager-more {
    border-style: solid;
  }
  .stager-add:disabled {
    cursor: default;
    opacity: 0.5;
  }

  /* Parts that could fire and are in no stage: a card of their own under
     the stages, dashed, so it does not read as a stage. */
  .stage-card--unstaged {
    width: 120px;
    box-sizing: border-box;
    padding: 6px 8px 7px;
    background: var(--bg-panel-solid);
    border: 1px dashed var(--line);
  }
  .stage-card--unstaged.stage-card--drop-on {
    outline: 1px dashed var(--accent);
    outline-offset: 1px;
  }
  .stage-card--unstaged .stage-card__head {
    padding-bottom: 5px;
    border-bottom: 1px solid var(--line);
  }
  .stage-card--unstaged .stage-card__head-label {
    font-size: 7px;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--fg-dim);
  }
  .stage-card--unstaged .stage-card__icons {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 5px;
    margin-top: 6px;
  }

  .staging-stack-inner {
    display: flex;
    flex-direction: column;
    /* 6px authored → ~4 CSS px at the 0.67 zoom below. Tight
       enough that the cards read as a single column but with
       just enough separation that active-card chrome doesn't
       fuse visually into the card above it. */
    gap: 6px;
    /* Near-invisible background so the whole panel hit-tests as
       opaque to the CEF alpha gate (see DragonglassHudAddon
       HitTestAlpha). Alpha ~13/255 — below the threshold of
       visibility but well above the `(bgra >> 24) > 0` hit-test
       floor, so right-click / wheel events over the gaps between
       cards still claim input instead of falling through to KSP's
       camera. Kept higher than the theoretical minimum of 1/255
       because CEF's compositor can round alpha values down during
       IOSurface blits, and we'd rather not leave margin-of-error
       hit-test holes. */
    background: rgba(0, 0, 0, 0.05);
    /* Height cap — half the viewport, divided by the 0.67 zoom so the
       authored constraint renders as 50 vh: the rack docks above the
       stack and keeps the other half. The rest scrolls. */
    max-height: calc(50vh / 0.67);
    overflow-y: auto;
    overflow-x: hidden;
    /* Firefox thin-scrollbar syntax. Chromium uses the
       ::-webkit-scrollbar pseudo-elements below — both compile;
       whichever the browser understands takes effect. */
    scrollbar-width: thin;
    scrollbar-color: var(--line-bright) transparent;
    /* Padding-right gives the scrollbar gutter so the cards don't
       reflow when the scrollbar appears/disappears. */
    padding: 2px 3px 2px 2px;
  }

  /* Chromium scrollbar — matches the instrument aesthetic. Thin
     vertical rail with a muted thumb that brightens on hover. */
  .staging-stack-inner::-webkit-scrollbar {
    width: 6px;
  }
  .staging-stack-inner::-webkit-scrollbar-track {
    background: transparent;
  }
  .staging-stack-inner::-webkit-scrollbar-thumb {
    background: var(--line-bright);
    border-radius: 2px;
  }
  .staging-stack-inner::-webkit-scrollbar-thumb:hover {
    background: var(--accent-dim);
  }

  .stager-portal {
    position: relative;
    z-index: 9999;
  }

  /* Drag ghost — follows the cursor during a drag. Fixed-position
     so the page-scroll transform on the stack container doesn't
     drag us along. Offset via translate so the cursor is at the
     chip's top-left corner rather than dead centre — reads more
     like a grabbed-object affordance. Kind-keyed tints keep it
     consistent with the originating glyph family. */
  .drag-ghost {
    position: fixed;
    z-index: 200;
    pointer-events: none;
    transform: translate(8px, 8px);
    background: var(--bg-panel-solid);
    border: 1px solid var(--line-accent);
    box-shadow:
      0 0 16px rgba(126, 245, 184, 0.25),
      0 4px 14px rgba(0, 0, 0, 0.55);
    padding: 3px 6px;
    font-family: var(--font-mono);
    font-size: 9px;
    letter-spacing: 0.12em;
    color: var(--fg);
    opacity: 0.94;
  }

  .drag-ghost--engine { color: var(--accent); }
  .drag-ghost--decoupler { color: var(--warn); }
  .drag-ghost--other { color: var(--fg-dim); }

  .drag-ghost__chip {
    text-transform: uppercase;
    line-height: 1;
    white-space: nowrap;
  }

  /* Wide: a section of the editor's rack (STAGE-63). Full width, 1:1, and
     no scroller of its own: the rack scrolls. */
  .nova-stager--wide {
    zoom: 1;
    align-items: stretch;
    padding: 4px 12px 10px;
    animation: none;
  }
  .nova-stager--wide .stager-head,
  .nova-stager--wide .stager-add,
  .nova-stager--wide .stage-card--unstaged {
    width: auto;
  }
  .nova-stager--wide .stager-head {
    font-size: 10px;
  }
  .nova-stager--wide .stager-add {
    font-size: 9px;
    padding: 4px 0;
  }
  .nova-stager--wide .stage-card--unstaged .stage-card__head-label {
    font-size: 9px;
  }
  .nova-stager--wide .staging-stack-inner {
    max-height: none;
    overflow: visible;
    padding: 0;
  }
</style>
