<script lang="ts">
  // The horizon: what happens next, on a logarithmic time axis.
  //
  //   now  1m     10m      1h       1d      10d     100d
  //   ■       ▲         ○      ◇                 ○
  //
  // The simulation knows the time of every depletion, eclipse, loss of
  // signal and planned burn exactly, across every vessel, and that is
  // the one thing no other KSP interface can show. A log axis puts
  // "in forty seconds" and "in two hundred days" on the same strip with
  // the near future given the room: the left third is the next ten
  // minutes. Marks drift left as their time approaches; a mark at the
  // left edge is happening.
  //
  // The same component draws a vessel's own strip in the rack and one
  // row per vessel in the fleet panel, where the shared axis turns the
  // list into a timeline of the whole programme.
  //
  // Cost: each mark is one absolutely positioned element whose `left` is
  // rounded to 0.2%, so the DOM changes only when a mark moves about half
  // a pixel. A mark a day away moves once every few minutes.

  import { noticeSeverity, type Notice } from '../design/model';
  import StatusMark from './StatusMark.svelte';
  import { fmtEta, YEAR_S, DAY_S } from './format';

  interface Props {
    notices: Notice[];
    ut: number;
    /** Tick labels under the strip. Off for rows under a shared header. */
    axis?: boolean;
    /** Only the axis, no strip: the shared header. */
    axisOnly?: boolean;
    onpick?: (n: Notice) => void;
  }
  let { notices, ut, axis = true, axisOnly = false, onpick }: Props = $props();

  const MIN_S = 10;
  const MAX_S = YEAR_S;
  const L0 = Math.log10(MIN_S);
  const SPAN = Math.log10(MAX_S) - L0;

  /** 0..1 along the axis for a time `dt` seconds from now. */
  function pos(dt: number): number {
    if (dt <= MIN_S) return 0;
    return Math.min(1, (Math.log10(dt) - L0) / SPAN);
  }

  const TICKS: [number, string][] = [
    [60, '1m'],
    [600, '10m'],
    [3600, '1h'],
    [DAY_S, '1d'],
    [10 * DAY_S, '10d'],
    [100 * DAY_S, '100d'],
  ];

  const marks = $derived(
    notices.map((n) => {
      const dt = n.ut === null ? 0 : n.ut - ut;
      return {
        n,
        dt,
        level: n.kind === 'plan' ? ('plan' as const) : noticeSeverity(n, ut),
        left: (Math.round(pos(dt) * 500) / 5).toFixed(1),
      };
    }),
  );
</script>

<div class="hz" class:hz--axis-only={axisOnly}>
  {#if !axisOnly}
    <div class="hz__strip">
      {#each TICKS as [t] (t)}
        <span class="hz__tick" style:left="{pos(t) * 100}%"></span>
      {/each}
      {#each marks as m (m.n.id)}
        <button
          type="button"
          class="hz__mark"
          style:left="{m.left}%"
          title="{m.n.title}{m.dt <= 0 ? ', now' : ', in ' + fmtEta(m.dt)}"
          onclick={() => onpick?.(m.n)}
        >
          <StatusMark level={m.level} size={9} />
        </button>
      {/each}
    </div>
  {/if}
  {#if axis || axisOnly}
    <div class="hz__axis" aria-hidden="true">
      {#if !axisOnly}<span class="hz__now">now</span>{/if}
      {#each TICKS as [t, label] (t)}
        <span class="hz__label" style:left="{pos(t) * 100}%">{label}</span>
      {/each}
    </div>
  {/if}
</div>

<style>
  .hz { position: relative; padding: 0 5px; }
  .hz__strip {
    position: relative;
    height: 15px;
    border-bottom: 1px solid var(--nv-rule-strong);
    /* "Now" is the left end: a solid stop. */
    border-left: 1px solid var(--nv-fg-2);
  }
  .hz__tick {
    position: absolute;
    bottom: 0;
    width: 1px;
    height: 4px;
    background: var(--nv-rule-strong);
  }
  .hz__mark {
    position: absolute;
    top: 2px;
    width: 11px;
    height: 11px;
    margin-left: -5px;
    padding: 1px;
    border: 0;
    background: none;
    cursor: pointer;
    line-height: 0;
  }
  .hz__axis {
    position: relative;
    height: 13px;
    color: var(--nv-fg-3);
    font-size: 10px;
    line-height: 13px;
  }
  .hz__now { position: absolute; left: -4px; }
  .hz__label { position: absolute; transform: translateX(-50%); }
</style>
