<script lang="ts">
  // The annunciator row: seven tiles in seven fixed places, one per
  // subsystem. This is the "am I OK?" answer.
  //
  //   PWR  PRP  THM  LSS  COM  CRW  SCI
  //   71%  44%  78%  2h   78%   9   61%
  //
  // Dark cockpit: a tile is unlit when its subsystem is nominal, so a
  // healthy vessel shows seven quiet tiles and the eye passes over them.
  // A tile that needs attention fills solid amber or red and shows the
  // time left in place of its usual figure. A subsystem the vessel does
  // not have keeps its place, empty, so PWR is always first and COM is
  // always fifth whatever is being flown.

  import { SUBSYSTEMS, SUBSYSTEM_TITLE, type Severity, type SubsystemId } from '../design/model';

  export interface Tile {
    /** Absent: the vessel has no such subsystem. */
    present: boolean;
    value: string;
    severity: Severity;
  }

  interface Props {
    tiles: Record<SubsystemId, Tile>;
    onpick?: (id: SubsystemId) => void;
  }
  let { tiles, onpick }: Props = $props();

  const CODE: Record<SubsystemId, string> = {
    pwr: 'PWR',
    prp: 'PRP',
    thm: 'THM',
    lss: 'LSS',
    com: 'COM',
    crw: 'CRW',
    sci: 'SCI',
  };
</script>

<div class="tiles" role="group" aria-label="Subsystem status">
  {#each SUBSYSTEMS as id (id)}
    {@const t = tiles[id]}
    {#if t.present}
      <button
        type="button"
        class="tile tile--{t.severity}"
        title="{SUBSYSTEM_TITLE[id]}{t.severity === 'caution' || t.severity === 'warning' ? ': ' + t.severity : ''}"
        onclick={() => onpick?.(id)}
      >
        <span class="tile__code">{CODE[id]}</span>
        <span class="tile__value">{t.value}</span>
      </button>
    {:else}
      <span class="tile tile--absent" title="No {SUBSYSTEM_TITLE[id].toLowerCase()} on this vessel">
        <span class="tile__code">{CODE[id]}</span>
        <span class="tile__value">&nbsp;</span>
      </span>
    {/if}
  {/each}
</div>

<style>
  .tiles { display: grid; grid-template-columns: repeat(7, 1fr); gap: 2px; }
  .tile {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 1px;
    padding: 3px 5px 4px;
    border: 0;
    background: var(--nv-raise);
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
    cursor: pointer;
    transition: background var(--nv-fast) var(--nv-ease);
  }
  button.tile:hover { background: rgb(255 255 255 / 0.12); }
  .tile__code { font-size: 10px; line-height: 12px; letter-spacing: 0.04em; color: var(--nv-fg-2); }
  .tile__value { font-size: var(--nv-t-title); line-height: 15px; font-weight: 700; white-space: nowrap; }

  .tile--absent { background: transparent; box-shadow: inset 0 0 0 1px var(--nv-rule); cursor: default; }
  .tile--absent .tile__code { color: var(--nv-fg-3); opacity: 0.6; }

  .tile--caution { background: var(--nv-caution); color: var(--nv-on-ink); }
  .tile--warning { background: var(--nv-warning); color: var(--nv-on-ink); }
  .tile--caution .tile__code, .tile--warning .tile__code { color: var(--nv-on-ink); }
  button.tile--caution:hover { background: #ffc55e; }
  button.tile--warning:hover { background: #ff7c6c; }
</style>
