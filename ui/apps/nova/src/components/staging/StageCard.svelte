<!-- Copied from Dragonglass ui/packages/instruments/src/flight/StageCard.svelte at cd6764e; Nova's own from here on. -->
<script lang="ts">
  // One card in the staging stack: stage number badge, compact stat rows
  // (ΔV / TOT / TWR), an icon strip for the parts that fire in this
  // stage, and what tanks it drops and what else they feed.
  //
  // Typography + panel treatment mirrors Dragonglass's Propulsion panel
  // so the stack reads as one instrument family: same 120-px width, same
  // 7/8 padding, Unica One readouts at 13 px. The card that fires next
  // in flight (`active`) gets Propulsion's accent chrome; the others sit
  // one step back, values in --fg without the glow.
  //
  // The figures are the server's (STAGE-29, STAGE-60): a stage with no
  // figure shows a dash.

  import { fmtDeltaV, fmtTwr, type StageRow } from '../../staging/model';
  import { expandStageGroups, iconKind, iconName, itemLabel, itemTitle, type PartRenderItem } from '../../staging/stage-render';
  import StagingIcon from './StagingIcon.svelte';

  let {
    stage,
    active,
    dropHint = null,
    translateY,
    isDragging = false,
    settling = false,
    ungrouped,
    sentKey = null,
    editable = false,
    onPartContext,
    onPartHover,
    onPartDragStart,
    onStageDragStart,
    onStageContext,
    onRemove,
    layout = 'compact',
  }: {
    stage: StageRow;
    /** `compact`: the 120-px card of the flight stack, drawn under its
     *  zoom. `wide`: the rack's width at 1:1, the badge and the figures on
     *  one row (STAGE-63). The contents are the same. */
    layout?: 'compact' | 'wide';
    /** The stage that fires next (flight). */
    active: boolean;
    /** Drag-target feedback:
     *    'on'     a part-drag will drop into this stage;
     *    'above'  a part-drag makes a new stage just above this card;
     *    'below'  ... just below it;
     *    null     not a drop target.
     *  Stage-drag has no per-card hint; the sibling-shift hole IS the
     *  insertion indicator. */
    dropHint?: 'on' | 'above' | 'below' | null;
    /** Authored-pixel vertical offset during stage-drag. For the
     *  dragged card itself this is the clamped cursor delta; for
     *  sibling cards it's the shift that opens the drop-slot hole.
     *  Null / absent = rest normally in the flex layout. */
    translateY?: number | null;
    /** True when this card is the one the user is currently dragging. */
    isDragging?: boolean;
    /** True for a single frame right around a drop. Disables the
     *  transform transition so cards snap straight to translate(0). */
    settling?: boolean;
    /** Group keys the player has toggled "Ungroup" on. */
    ungrouped: ReadonlySet<string>;
    /** The icon (group key) or card (`s<id>`) a command is on its way for. */
    sentKey?: string | null;
    /** The order can be changed now (a command is not on its way, the
     *  connection is up). */
    editable?: boolean;
    onPartContext?: (item: PartRenderItem, e: MouseEvent | KeyboardEvent) => void;
    /** Hover: the parts the icon stands for on enter, null on leave. */
    onPartHover?: (parts: readonly number[] | null) => void;
    onPartDragStart?: (item: PartRenderItem, e: PointerEvent) => void;
    /** Left-button pointerdown on the card body (outside any icon):
     *  the whole stage moves as a unit. */
    onStageDragStart?: (stage: StageRow, e: PointerEvent) => void;
    onStageContext?: (stage: StageRow, e: MouseEvent) => void;
    /** Remove this (empty) stage. */
    onRemove?: (stage: StageRow) => void;
  } = $props();

  function onCardPointerDown(e: PointerEvent): void {
    if (e.button !== 0 || !onStageDragStart) return;
    // A press on a part icon or a button is theirs.
    const target = e.target as Element | null;
    if (target?.closest('.staging-icon-btn, button')) return;
    onStageDragStart(stage, e);
  }

  const ordinal = $derived(stage.index + 1);
  const dv = $derived(fmtDeltaV(stage.preview?.deltaV));
  const twr = $derived(fmtTwr(stage.preview?.twr));
  const total = $derived(stage.deltaVFromHere != null ? fmtDeltaV(stage.deltaVFromHere) : null);
  const renderItems = $derived(expandStageGroups(stage.groups, ungrouped));
  const removable = $derived(stage.partCount === 0 && !stage.looseParts);
  const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section
  class="stage-card"
  class:stage-card--wide={layout === 'wide'}
  class:stage-card--active={active}
  class:stage-card--drop-on={dropHint === 'on'}
  class:stage-card--insert-above={dropHint === 'above'}
  class:stage-card--insert-below={dropHint === 'below'}
  class:stage-card--dragging={isDragging}
  class:stage-card--settling={settling}
  class:stage-card--sent={sentKey === `s${stage.id}`}
  data-stage-id={stage.id}
  aria-label={`Stage ${ordinal}${active ? ', fires next' : ''}`}
  onpointerdown={onStageDragStart ? onCardPointerDown : undefined}
  oncontextmenu={onStageContext ? (e) => {
    if ((e.target as Element | null)?.closest('.staging-icon-btn')) return;
    e.preventDefault();
    onStageContext(stage, e);
  } : undefined}
  style:transform={translateY != null ? `translateY(${translateY}px)` : undefined}
>
  <header class="stage-card__head">
    <span class="stage-card__head-label">Stage</span>
    <span class="stage-card__num">{String(ordinal).padStart(2, '0')}</span>
  </header>

  <div class="stage-card__stats">
    <div class="stage-card__row">
      <span class="stage-card__label">&#916;V</span>
      <span class="stage-card__value">
        <span class="stage-card__num-text" class:stage-card__num-text--null={dv === '—'} data-test="dv">
          {dv}
        </span>
      </span>
    </div>
    {#if total}
      <div class="stage-card__row stage-card__row--total">
        <span class="stage-card__label">TOT</span>
        <span class="stage-card__value">
          <span
            class="stage-card__num-text stage-card__num-text--total"
            class:stage-card__num-text--null={total === '—'}
          >
            {total}
          </span>
        </span>
      </div>
    {/if}
    <div class="stage-card__row">
      <span class="stage-card__label">TWR</span>
      <span class="stage-card__value">
        <span class="stage-card__num-text" class:stage-card__num-text--null={twr === '—'} data-test="twr">
          {twr}
        </span>
      </span>
    </div>
  </div>

  {#if renderItems.length > 0}
    <div class="stage-card__icons">
      {#each renderItems as item (item.group.key)}
        <StagingIcon
          iconName={iconName(item.group.kind)}
          kind={iconKind(item.group.kind)}
          partKey={item.group.key}
          label={itemLabel(item)}
          title={itemTitle(item)}
          symmetryCount={item.count}
          sent={sentKey === item.group.key}
          oncontext={onPartContext ? (e) => onPartContext(item, e) : undefined}
          onhover={onPartHover ? (on) => onPartHover(on ? item.group.parts : null) : undefined}
          ondragstart={onPartDragStart ? (e) => onPartDragStart(item, e) : undefined}
        />
      {/each}
    </div>
  {:else}
    <!-- A stage whose parts are all detached keeps its place and cannot be
         removed (STAGE-35); an empty one can. -->
    <div class="stage-card__icons stage-card__icons--empty">
      {#if stage.looseParts > 0}
        <span class="stage-card__note">{plural(stage.looseParts, 'detached part')} {stage.looseParts === 1 ? 'keeps' : 'keep'} this place</span>
      {:else}
        <span class="stage-card__note">Empty</span>
      {/if}
      {#if removable && onRemove}
        <button type="button" class="stage-card__remove" disabled={!editable} aria-label={`Remove stage ${ordinal}`} title="Remove this stage" onclick={() => onRemove(stage)}>REMOVE</button>
      {/if}
    </div>
  {/if}

  {#if stage.drops.length > 0}
    <!-- What tanks this stage drops, and what else they feed (STAGE-43). -->
    <div class="stage-card__drops">
      {#each stage.drops as d (d.title + d.feeds.join('|'))}
        <div class="stage-card__drop" class:stage-card__drop--feeds={d.feeds.length > 0}>
          drops {d.title}{d.count > 1 ? ` ×${d.count}` : ''}{d.feeds.length > 0 ? `, also feeding ${d.feeds.join(', ')}` : ''}
        </div>
      {/each}
    </div>
  {/if}
</section>

<style>
  /* =========================================================
     Card chrome — mirrors Propulsion's .prop for the active
     state; tones down one level for future stages.
     ========================================================= */

  .stage-card {
    width: 120px;
    padding: 6px 8px 7px;
    /* Opaque panel — drops the translucency + backdrop blur so the
       card reads the same against every scene background (the
       transparent treatment behaved inconsistently over bright
       skyboxes). Future stages still sit one step back from the
       active card via a subtler border / dimmer numbers, but now
       on a solid fill. */
    background: var(--bg-panel-solid);
    border: 1px solid var(--line);
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.02em;
    /* Transition the transform so sibling cards animate smoothly
       into the hole as it moves during a stage-drag. Dragged card
       itself overrides this to 'none' (see .stage-card--dragging)
       so it stays glued to the cursor. */
    transition:
      background 220ms ease,
      border-color 220ms ease,
      box-shadow 220ms ease,
      transform 150ms ease;
  }

  /* Active — full Propulsion treatment minus the blur. Same solid
     fill as future cards (so the whole stack paints cleanly against
     any scene), with the accent border + teal glow + inner shadow
     singling out the live stage. */
  .stage-card--active {
    border-color: var(--line-accent);
    box-shadow:
      0 0 22px rgba(126, 245, 184, 0.06),
      inset 0 0 0 1px rgba(126, 245, 184, 0.04);
  }

  /* =========================================================
     Header — "STAGE  05" with Propulsion's label metrics +
     Unica One for the number.
     ========================================================= */

  .stage-card__head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
    padding-bottom: 5px;
    border-bottom: 1px solid var(--line);
  }

  .stage-card__head-label {
    font-family: var(--font-mono);
    font-size: 7px;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    font-weight: 500;
    color: var(--fg-dim);
  }

  .stage-card__num {
    font-family: var(--font-display);
    font-size: 14px;
    line-height: 1;
    color: var(--fg-dim);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.04em;
    transition: color 280ms ease, text-shadow 280ms ease;
  }

  .stage-card--active .stage-card__num {
    color: var(--accent);
    text-shadow: 0 0 8px var(--accent-glow);
  }

  /* =========================================================
     Stat rows — identical rhythm to Propulsion's .prop__stats
     so the two panels parse as one typographic system.
     ========================================================= */

  .stage-card__stats {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: 5px;
  }

  .stage-card__row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
    padding: 1px 0;
    min-height: 13px;
  }

  .stage-card__label {
    font-family: var(--font-mono);
    font-size: 7px;
    letter-spacing: 0.18em;
    color: var(--fg-dim);
    text-transform: uppercase;
    font-weight: 500;
    flex: 0 0 auto;
  }

  .stage-card__value {
    display: inline-flex;
    align-items: last baseline;
    gap: 3px;
    line-height: 1;
  }

  .stage-card__num-text {
    font-family: var(--font-display);
    font-size: 13px;
    line-height: 1;
    color: var(--fg);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.01em;
    transition: color 280ms ease, text-shadow 280ms ease;
  }

  /* Active card: accent + glow — matches Propulsion's .prop__num
     treatment exactly. */
  .stage-card--active .stage-card__num-text {
    color: var(--accent);
    text-shadow: 0 0 8px var(--accent-glow);
  }

  .stage-card__num-text--null {
    color: var(--fg-dim);
    text-shadow: none;
  }

  /* Cumulative-Δv row sits between ΔV and TWR — same numeric weight
     as the per-stage ΔV (13 px Unica One) but rendered in --fg
     without the active-card glow, so the eye still finds per-stage
     ΔV first and reads TOT as the running total it sums into. The
     opacity step keeps it tonally subordinate without making the
     numeric itself smaller. */
  .stage-card__row--total {
    opacity: 0.78;
  }
  .stage-card__num-text--total {
    color: var(--fg);
    text-shadow: none;
  }
  .stage-card--active .stage-card__num-text--total {
    color: var(--fg);
    text-shadow: none;
  }

  /* =========================================================
     Icon strip — separated by the same internal divider
     Propulsion uses between its sections.
     ========================================================= */

  .stage-card__icons {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 5px;
    margin-top: 6px;
    padding-top: 6px;
    border-top: 1px solid var(--line);
  }

  /* Future stages: dim the icon strip in sympathy with the muted
     numeric readouts, so the card reads as a preview at a glance.
     The icons' own --accent / --warn / --info tints still come
     through, just attenuated. */
  .stage-card:not(.stage-card--active) .stage-card__icons {
    opacity: 0.62;
    filter: saturate(0.82);
  }

  /* =========================================================
     Drag-drop feedback. `'drop-on'` = the dragged part will land
     in this stage. Dashed teal outline + accent glow so the
     target reads as a distinct affordance from the standard
     active-stage chrome.
     ========================================================= */

  .stage-card--drop-on {
    outline: 1px dashed var(--accent);
    outline-offset: 1px;
    box-shadow: 0 0 16px rgba(126, 245, 184, 0.18);
  }

  /* Insertion-line hints for stage-drag. The bar sits at the card
     edge where the dragged stage would land; uses the accent colour
     so it reads as a first-class drop affordance. */
  .stage-card {
    position: relative;
  }
  .stage-card--insert-above::before,
  .stage-card--insert-below::after {
    content: '';
    position: absolute;
    left: -2px;
    right: -2px;
    height: 2px;
    background: var(--accent);
    box-shadow: 0 0 8px var(--accent-glow);
    pointer-events: none;
  }
  .stage-card--insert-above::before {
    top: -4px;
  }
  .stage-card--insert-below::after {
    bottom: -4px;
  }

  /* Empty and detached-only stages: a short note where the icons
     would be, and the stage's own remove. */
  .stage-card__icons--empty {
    justify-content: space-between;
    gap: 4px;
  }
  .stage-card__note {
    font-family: var(--font-mono);
    font-size: 8px;
    letter-spacing: 0.06em;
    color: var(--fg-dim);
  }
  .stage-card__remove {
    padding: 1px 4px;
    font-family: var(--font-mono);
    font-size: 7px;
    letter-spacing: 0.18em;
    color: var(--fg-dim);
    background: transparent;
    border: 1px solid var(--line);
    cursor: pointer;
  }
  .stage-card__remove:hover:not(:disabled) {
    color: var(--accent);
    border-color: var(--line-accent);
  }
  .stage-card__remove:disabled {
    cursor: default;
    opacity: 0.5;
  }

  /* What the stage drops (tanks), and the feed marks on them. */
  .stage-card__drops {
    display: flex;
    flex-direction: column;
    gap: 2px;
    margin-top: 5px;
    padding-top: 5px;
    border-top: 1px solid var(--line);
    font-family: var(--font-mono);
    font-size: 8px;
    line-height: 1.3;
    color: var(--fg-dim);
  }
  .stage-card__drop--feeds {
    color: var(--fg);
  }

  /* A command moving this stage is on its way. */
  .stage-card--sent {
    border-style: dashed;
    opacity: 0.7;
  }

  /* Stage-drag cursor cue on the non-icon portions of the card. */
  .stage-card {
    cursor: grab;
  }
  .stage-card:active,
  .stage-card--dragging {
    cursor: grabbing;
  }

  /* Lift the actively-dragged card out of the stack visually:
     stacking context above siblings, a drop shadow that strengthens
     the "picked up" feeling, and explicit `transform` response
     (no transition) so the card stays glued to the cursor. */
  .stage-card--dragging {
    z-index: 20;
    box-shadow:
      0 0 28px rgba(126, 245, 184, 0.18),
      0 12px 28px rgba(0, 0, 0, 0.55),
      inset 0 0 0 1px rgba(126, 245, 184, 0.12);
    transition: none;
  }

  /* Settling: one-frame transform-transition suppression around
     a drop, so cards snap to translate(0) in the same tick that
     their content swaps — instead of animating from their drag-
     time offsets back to the flex layout while the new content
     is already showing. */
  .stage-card--settling {
    transition:
      background 220ms ease,
      border-color 220ms ease,
      box-shadow 220ms ease;
  }

  /* =========================================================
     Wide: a section of the editor's rack (STAGE-63), at its width
     and at 1:1. The badge and the figures share the head row; the
     icons, an empty card's note and what the stage drops run
     under them. Same pieces, same tokens, sized for no zoom.
     ========================================================= */
  .stage-card--wide {
    width: auto;
    display: grid;
    grid-template-columns: auto 1fr;
    grid-template-areas:
      'head stats'
      'icons icons'
      'drops drops';
    column-gap: 14px;
    padding: 8px 10px 9px;
  }
  .stage-card--wide .stage-card__head {
    grid-area: head;
    flex-direction: column;
    align-items: flex-start;
    justify-content: center;
    gap: 1px;
    padding-bottom: 0;
    border-bottom: 0;
  }
  .stage-card--wide .stage-card__head-label {
    font-size: 9px;
  }
  .stage-card--wide .stage-card__num {
    font-size: 18px;
  }
  .stage-card--wide .stage-card__stats {
    grid-area: stats;
    flex-direction: row;
    justify-content: flex-end;
    gap: 16px;
  }
  .stage-card--wide .stage-card__row {
    flex-direction: column;
    align-items: flex-end;
    gap: 1px;
  }
  .stage-card--wide .stage-card__label {
    font-size: 9px;
  }
  .stage-card--wide .stage-card__num-text {
    font-size: 15px;
  }
  .stage-card--wide .stage-card__icons {
    grid-area: icons;
    margin-top: 7px;
    border-top: 1px solid var(--line);
  }
  .stage-card--wide .stage-card__note {
    font-size: 10px;
  }
  .stage-card--wide .stage-card__remove {
    font-size: 9px;
  }
  .stage-card--wide .stage-card__drops {
    grid-area: drops;
    font-size: 10px;
  }
</style>
