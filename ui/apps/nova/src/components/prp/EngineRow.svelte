<script lang="ts">
  // One engine's row in the Propulsion section (specs/ui-design.md §5,
  // specs/design/engines.md ENG-20): its title, its state in a word, its
  // thrust now over its rating. Presentational: drawn by the server's
  // adapter (PropulsionViewServer) and the old mod's (PrpView), which
  // passes its STOP / START chip as `control`.

  import type { Snippet } from 'svelte';
  import ComponentIcon from '../ComponentIcon.svelte';
  import { fmtThrust, type EngineZone } from './engines-model';

  interface Props {
    title: string;
    label: string;
    zone: EngineZone;
    thrustKn: number;
    ratedKn: number;
    /** Not ignited, or shut down: drawn dim. */
    off?: boolean;
    stateTitle?: string;
    control?: Snippet;
    onenter?: () => void;
    onleave?: () => void;
  }
  let { title, label, zone, thrustKn, ratedKn, off = false, stateTitle, control, onenter, onleave }: Props = $props();
</script>

<li class="ce"
    data-zone={zone}
    class:ce--off={off}
    onmouseenter={onenter}
    onmouseleave={onleave}>
  <span class="ce__icon" aria-hidden="true">
    <ComponentIcon kind="engine" />
  </span>
  <span class="ce__name">{title}</span>
  <span class="ce__state ce__state--{zone}" title={stateTitle}>{label}</span>
  {#if control}{@render control()}{/if}
  <span class="ce__thrust"
        class:ce__thrust--zero={thrustKn < 0.001}
        title="Thrust now / rated thrust">
    <b>{fmtThrust(thrustKn)}</b>
    <span class="ce__thrust-sep">/</span>{fmtThrust(ratedKn)}<em>kN</em>
  </span>
</li>

<style>
  /* ── Chemical engine row ─────────────────────────────────────── */
  .ce {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px 6px 14px;
    border-top: 1px solid var(--line);
    position: relative;
    --ce-zone: var(--fg-dim);
    --ce-zone-glow: transparent;
    min-width: 0;
  }
  .ce:first-child { border-top: 0; }
  .ce[data-zone="cool"]    { --ce-zone: var(--fg-dim); --ce-zone-glow: transparent; }
  .ce[data-zone="normal"]  { --ce-zone: var(--accent); --ce-zone-glow: var(--accent-glow); }
  .ce[data-zone="caution"] { --ce-zone: var(--warn);   --ce-zone-glow: var(--warn-glow); }
  .ce[data-zone="danger"]  { --ce-zone: var(--alert);  --ce-zone-glow: rgba(255, 82, 82, 0.55); }

  .ce::before {
    content: '';
    position: absolute;
    left: 0;
    top: 6px;
    bottom: 6px;
    width: 2px;
    background: var(--ce-zone);
    box-shadow: 0 0 6px var(--ce-zone-glow);
    opacity: 0.85;
    transition: background 240ms ease, box-shadow 240ms ease;
  }

  .ce__icon {
    flex: 0 0 auto;
    width: 12px;
    height: 12px;
    color: var(--ce-zone);
    filter: drop-shadow(0 0 3px var(--ce-zone-glow));
    transition: color 240ms ease, filter 240ms ease;
  }
  .ce--off .ce__icon { color: var(--fg-mute); filter: none; }
  .ce__name {
    flex: 1 1 auto;
    min-width: 0;
    color: var(--fg);
    font-family: var(--font-display);
    font-size: 11px;
    letter-spacing: 0.08em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ce--off .ce__name {
    color: var(--fg-dim);
    font-style: italic;
  }
  .ce__state {
    flex: 0 0 auto;
    padding: 1px 5px;
    border: 1px solid currentColor;
    background: rgba(0, 0, 0, 0.28);
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.18em;
    line-height: 1.3;
  }
  .ce__state--cool    { color: var(--fg-mute); }
  .ce__state--normal  { color: var(--accent); }
  .ce__state--caution { color: var(--warn);   animation: prp-pulse 1.6s ease-in-out infinite; }
  .ce__state--danger  { color: var(--alert);  animation: prp-pulse 1.6s ease-in-out infinite; }

  .ce__thrust {
    flex: 0 0 auto;
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
    font-size: 11px;
    color: var(--fg-dim);
    white-space: nowrap;
  }
  .ce__thrust b {
    font-weight: 500;
    color: var(--fg);
  }
  .ce__thrust em {
    font-style: normal;
    color: var(--fg-mute);
    margin-left: 2px;
    font-size: 0.82em;
  }
  .ce__thrust-sep {
    color: var(--fg-mute);
    margin: 0 3px;
  }
  .ce[data-zone="normal"] .ce__thrust b {
    color: var(--accent);
    text-shadow: 0 0 3px var(--accent-glow);
  }
  .ce__thrust--zero b { color: var(--fg-mute); text-shadow: none; }

  @keyframes prp-pulse {
    0%, 100% { opacity: 1; }
    50%      { opacity: 0.55; }
  }
</style>
