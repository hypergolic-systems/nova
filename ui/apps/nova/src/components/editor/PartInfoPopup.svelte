<script lang="ts">
  // What a part is, from nova-server's catalogue (CATALOG.parts; EDIT-36,
  // ENG-22, ENG-26), in the old parts-list popup's frame. Opened from the
  // part menu ("Part information") on a part of the craft; it stands where
  // the right-click was and closes from its title bar.
  //
  // Layout (top-to-bottom):
  //   1. Title bar      — diamond glyph · title · close
  //   2. Marquee block  — class line + up to three headline figures
  //   3. Meta strip     — dry mass
  //   4. Detail groups  — one section per thing the part has, the 18-px
  //                       tile rendering the same SVG icon that appears
  //                       in the vessel panel.
  //   5. What the catalogue does not carry yet, in one line, so its
  //      absence is not read as "none".
  //
  // The words and figures are `craft/part-info.ts`'s (`partSheet`), on the
  // server's catalogue alone. The old popup's 3-D preview, manufacturer,
  // description and cost are not served (the preview's render target was
  // the old mod's), and the parts list's hover does not open it yet: the
  // client does not report which entry of stock's parts list is pointed
  // at (EDIT-36).

  import { partSheet, type PartDef } from '../../craft/part-info';
  import { resourceMeta } from '../resource/resource-codes';
  import ComponentIcon, { type ComponentKind } from '../ComponentIcon.svelte';

  interface Props {
    def: PartDef;
    /** Where the right-click was, in CSS pixels. */
    x: number;
    y: number;
    onclose: () => void;
  }
  let { def, x, y, onclose }: Props = $props();

  const sheet = $derived(partSheet(def));

  // ----- Placement ------------------------------------------------

  const VIEWPORT_MARGIN = 12;
  const POINTER_GAP = 10;

  let popupEl: HTMLDivElement | null = $state(null);
  let placed = $state<{ x: number; y: number; flipped: boolean } | null>(null);

  // Beside the pointer, flipped to its left if the right side would clip
  // the viewport, and held inside it vertically.
  $effect(() => {
    if (!popupEl) {
      placed = null;
      return;
    }
    void sheet;
    const rect = popupEl.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let px = x + POINTER_GAP;
    let flipped = false;
    if (px + rect.width + VIEWPORT_MARGIN > vw) {
      px = x - rect.width - POINTER_GAP;
      flipped = true;
    }
    px = Math.max(VIEWPORT_MARGIN, px);
    let py = y;
    if (py + rect.height + VIEWPORT_MARGIN > vh) py = vh - rect.height - VIEWPORT_MARGIN;
    py = Math.max(VIEWPORT_MARGIN, py);
    placed = { x: px, y: py, flipped };
  });

  // ----- Group → SVG icon ------------------------------------------
  //
  // The icon shapes live in ComponentIcon.svelte and are shared with the
  // vessel panel: same shape = same component in editor and flight.
  const GROUP_ICON: Record<string, ComponentKind> = {
    'Engine': 'engine',
    'Solid rocket motor': 'engine',
    'Tank': 'tank',
    'Battery': 'battery',
    'Solar panel': 'solar',
    'RTG': 'rtg',
    'Generator': 'rtg',
    'Fuel cell': 'fuelCell',
    'Reaction wheel': 'wheel',
    'Light': 'light',
    'Avionics': 'probe',
    'Command': 'command',
    'Decoupler': 'decoupler',
    'Ion engine': 'ion',
    'Radiator pump': 'radiator',
    'Cryocoolers': 'tank',
  };
  const marqueeIcon = $derived<ComponentKind | null>(sheet.groups.map((g) => GROUP_ICON[g.label]).find(Boolean) ?? null);

  /** A propellant's colour, by the code the sheet gives it. */
  const propColor = (code: string) => {
    const r = def.engine?.propellants.find((p) => resourceMeta(p.resource).code === code);
    return resourceMeta(r?.resource ?? code);
  };
</script>

<div
  bind:this={popupEl}
  class="pip"
  class:pip--flipped={placed?.flipped}
  class:pip--placed={placed !== null}
  style:left="{(placed?.x ?? -9999)}px"
  style:top="{(placed?.y ?? -9999)}px"
  role="dialog"
  aria-label={sheet.title}
>
  <!-- TITLE BAR ------------------------------------------------ -->
  <header class="pip__titlebar">
    <span class="pip__diamond" aria-hidden="true">◇</span>
    <h2 class="pip__title">{sheet.title}</h2>
    <button type="button" class="pip__pin pip__close" aria-label="Close" title="Close" onclick={onclose}>×</button>
  </header>

  <!-- MARQUEE : class line + headline figures --------------------- -->
  <div class="pip__marquee pip__marquee--nothumb">
    <div class="pip__marquee-stats">
      <div class="pip__class">
        {#if marqueeIcon}
          <span class="pip__class-icon"><ComponentIcon kind={marqueeIcon} /></span>
        {/if}
        <span class="pip__class-text">{sheet.kind}</span>
      </div>
      <div class="pip__class-rule" aria-hidden="true"></div>
      {#if sheet.headline.length > 0}
        <dl class="pip__marquee-grid">
          {#each sheet.headline as s (s.label)}
            <dt>{s.label}</dt>
            <dd>{s.value}</dd>
          {/each}
        </dl>
      {/if}
    </div>
  </div>

  <!-- META STRIP : dry mass --------------------------------------- -->
  <div class="pip__meta">
    <span class="pip__meta-slot">DRY</span>
    <span class="pip__meta-sep" aria-hidden="true">·</span>
    <span class="pip__meta-slot pip__meta-slot--num">{sheet.dryMass}</span>
  </div>

  <!-- COMPONENT GROUPS ------------------------------------------ -->
  <div class="pip__groups">
    {#each sheet.groups as g, i (i)}
      {@const iconKind = GROUP_ICON[g.label]}
      <div class="pip__group-head">
        <span class="pip__icon-tile">
          {#if iconKind}<ComponentIcon kind={iconKind} />{/if}
        </span>
        <span class="pip__group-label">{g.label.toUpperCase()}</span>
        {#if g.hint}
          <span class="pip__group-hint">{g.hint}</span>
        {/if}
      </div>
      {#if g.figures.length > 0}
        <div class="pip__grid">
          {#each g.figures as f (f.label)}
            <div class="pip__cell">
              <span class="pip__cell-label">{f.label.toUpperCase()}</span>
              <span class="pip__cell-value">{f.value}</span>
            </div>
          {/each}
        </div>
      {/if}
      {#if g.propellants && g.propellants.length > 0}
        <div class="pip__prop">
          <span class="pip__prop-label">PROPELLANT</span>
          <span class="pip__prop-list">
            {#each g.propellants as e, j (j)}
              {@const meta = propColor(e.code)}
              <span class="pip__prop-chip"
                    style:--slice-color={meta.color}
                    style:--slice-tint={meta.tint}>
                <em>{e.share}</em>{e.code}
              </span>
              {#if j < g.propellants.length - 1}
                <span class="pip__prop-plus" aria-hidden="true">+</span>
              {/if}
            {/each}
          </span>
        </div>
      {/if}
    {/each}
  </div>

  {#if sheet.waiting.length > 0}
    <p class="pip__desc pip__waiting">Not yet served by nova-server: {sheet.waiting.join('; ')}.</p>
  {/if}
</div>

<style>
  /* Outer shell. Width-locked at 340px so the marquee + detail
     sections share consistent column widths. */
  .pip {
    position: fixed;
    width: 340px;
    z-index: 1200;
    pointer-events: auto;
    opacity: 0;
    transform: translateY(-4px);
    background: var(--bg-panel-strong);
    border: 1px solid var(--line-accent);
    /* No outward box-shadows — they'd render alpha>0 pixels in CEF
       outside the popup's box and steal raycasts away from icons under
       the halo. Inset 1px stays inside the box and is safe. */
    box-shadow: inset 0 0 0 1px rgba(126, 245, 184, 0.045);
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.02em;
    backdrop-filter: blur(14px) saturate(125%);
    -webkit-backdrop-filter: blur(14px) saturate(125%);
    transition: opacity 160ms cubic-bezier(0.2, 0.8, 0.25, 1),
                transform 200ms cubic-bezier(0.16, 1, 0.3, 1);
  }
  .pip--placed {
    opacity: 1;
    transform: translateY(0);
  }
  /* Reading-edge stripe — left edge by default, right when flipped. */
  .pip::before {
    content: '';
    position: absolute;
    top: 0;
    bottom: 0;
    left: 0;
    width: 2px;
    background: var(--accent);
    box-shadow: 0 0 8px var(--accent-glow);
    opacity: 0.65;
  }
  .pip--flipped::before {
    left: auto;
    right: 0;
  }

  /* TITLE BAR ----------------------------------------------------- */
  .pip__titlebar {
    display: grid;
    grid-template-columns: 14px 1fr 18px;
    align-items: center;
    gap: 8px;
    height: 26px;
    padding: 0 12px;
    background:
      linear-gradient(90deg,
        rgba(126, 245, 184, 0.07) 0,
        rgba(126, 245, 184, 0.03) 60%,
        transparent 100%);
    border-bottom: 1px solid var(--line);
  }
  .pip__diamond {
    color: var(--accent);
    font-family: var(--font-display);
    font-size: 10px;
    text-shadow: 0 0 4px var(--accent-glow);
    letter-spacing: 0.2em;
  }
  .pip__title {
    margin: 0;
    font-family: var(--font-display);
    font-size: 14px;
    line-height: 1.05;
    letter-spacing: 0.04em;
    color: var(--fg);
    text-shadow: 0 0 6px rgba(126, 245, 184, 0.08);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pip__pin {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 18px;
    height: 18px;
    color: var(--fg-mute);
    opacity: 0.55;
    transition: color 120ms, opacity 120ms;
  }

  /* MARQUEE ------------------------------------------------------- */
  .pip__marquee {
    display: grid;
    grid-template-columns: 96px 1fr;
    gap: 12px;
    padding: 12px 14px 10px;
  }
  .pip__marquee-stats {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .pip__class {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--accent);
  }
  .pip__class-icon {
    display: inline-flex;
    width: 14px;
    height: 14px;
    color: var(--accent);
    text-shadow: 0 0 4px var(--accent-glow);
  }
  .pip__class-text {
    font-family: var(--font-display);
    font-size: 13px;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--accent);
    text-shadow: 0 0 6px var(--accent-glow);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pip__class-rule {
    height: 1px;
    background: linear-gradient(90deg, var(--line-accent), transparent);
    margin: 2px 0 4px;
  }
  .pip__marquee-grid {
    margin: 0;
    display: grid;
    grid-template-columns: auto 1fr;
    column-gap: 8px;
    row-gap: 3px;
  }
  .pip__marquee-grid dt {
    font-family: var(--font-mono);
    font-size: 7px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--fg-dim);
    align-self: baseline;
    padding-top: 2px;
  }
  .pip__marquee-grid dd {
    margin: 0;
    font-family: var(--font-display);
    font-size: 12px;
    line-height: 1.1;
    color: var(--fg);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.02em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* META STRIP --------------------------------------------------- */
  .pip__meta {
    display: flex;
    align-items: baseline;
    gap: 6px;
    padding: 4px 14px 8px;
    border-bottom: 1px solid var(--line);
    color: var(--fg-dim);
    font-family: var(--font-mono);
    font-size: 9px;
    letter-spacing: 0.16em;
    text-transform: uppercase;
  }
  .pip__meta-slot {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    flex: 0 1 auto;
  }
  .pip__meta-slot--num {
    color: var(--fg);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.04em;
  }
  .pip__meta-sep {
    color: var(--fg-mute);
    flex: 0 0 auto;
  }

  /* DESCRIPTION -------------------------------------------------- */
  .pip__desc {
    margin: 0;
    padding: 8px 14px 12px;
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 10.5px;
    line-height: 1.42;
    border-bottom: 1px solid var(--line);
  }

  /* GROUPS ------------------------------------------------------- */
  .pip__groups {
    display: flex;
    flex-direction: column;
  }
  .pip__group-head {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 14px 4px;
    border-top: 1px solid rgba(26, 35, 53, 0.6);
  }
  .pip__group-head:first-child {
    border-top: none;
  }
  /* Section icon tile — same chrome as the previous monogram tile
     (border, glow, accent background) so the visual hierarchy stays
     consistent; the centre now hosts a 12-px SVG from ComponentIcon
     instead of a single display-font letter. The 12-px child sitting
     in an 18-px frame gives a small breathing margin on each side. */
  .pip__icon-tile {
    flex: 0 0 18px;
    width: 18px;
    height: 18px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--accent);
    background: rgba(126, 245, 184, 0.08);
    border: 1px solid var(--line-accent);
    text-shadow: 0 0 6px var(--accent-glow);
  }
  .pip__group-label {
    flex: 0 1 auto;
    font-family: var(--font-display);
    font-size: 12px;
    letter-spacing: 0.2em;
    color: var(--fg);
    text-transform: uppercase;
  }
  .pip__group-hint {
    flex: 1 1 auto;
    text-align: right;
    font-family: var(--font-mono);
    font-size: 8.5px;
    letter-spacing: 0.16em;
    color: var(--fg-dim);
    text-transform: uppercase;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* KEY-VALUE GRID --------------------------------------------- */
  .pip__grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 1px 14px;
    padding: 4px 14px 8px;
  }
  .pip__cell {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
    min-height: 13px;
    padding: 1px 0;
  }
  .pip__cell-label {
    font-family: var(--font-mono);
    font-size: 7px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--fg-dim);
    flex: 0 0 auto;
  }
  .pip__cell-value {
    font-family: var(--font-display);
    font-size: 12px;
    line-height: 1;
    color: var(--fg);
    font-variant-numeric: tabular-nums;
    letter-spacing: 0.02em;
    text-align: right;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* TANK SLICES ------------------------------------------------- */

  /* PROPELLANT CHIPS ------------------------------------------- */
  .pip__prop {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 2px 14px 8px;
    flex-wrap: wrap;
  }
  .pip__prop-label {
    flex: 0 0 auto;
    font-family: var(--font-mono);
    font-size: 7px;
    letter-spacing: 0.22em;
    color: var(--fg-dim);
    text-transform: uppercase;
  }
  .pip__prop-list {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
    gap: 4px;
    flex-wrap: wrap;
    font-variant-numeric: tabular-nums;
  }
  .pip__prop-chip {
    display: inline-flex;
    align-items: baseline;
    gap: 3px;
    padding: 2px 6px;
    background: var(--slice-tint);
    border-left: 1px solid var(--slice-color);
    font-family: var(--font-display);
    font-size: 11px;
    color: var(--slice-color);
    letter-spacing: 0.06em;
  }
  .pip__prop-chip em {
    font-style: normal;
    font-family: var(--font-mono);
    font-size: 9px;
    color: var(--fg-dim);
  }
  .pip__prop-plus {
    color: var(--fg-mute);
    font-family: var(--font-mono);
    font-size: 10px;
    user-select: none;
  }

  /* DECOUPLER CROSSFEED ---------------------------------------- */
  /* ---- Opened from the part menu: no preview, a close button. ---- */
  .pip__marquee--nothumb { grid-template-columns: 1fr; }
  .pip__close {
    appearance: none;
    background: transparent;
    border: 0;
    padding: 0;
    font: inherit;
    font-size: 14px;
    line-height: 1;
    cursor: pointer;
    opacity: 0.8;
  }
  .pip__close:hover { color: var(--accent); opacity: 1; }
  .pip__waiting { color: var(--fg-mute); font-size: 10px; }
</style>
