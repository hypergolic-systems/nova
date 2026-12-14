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
    /** Many vessels on one strip (a closed group, the whole programme):
     *  marks that would land on each other are drawn once, as the most
     *  urgent of them, so the strip costs at most a hundred elements
     *  however many notices it stands for. */
    merge?: boolean;
    /** Where warp will stop: a magenta line across the strip. */
    stopUt?: number | null;
    onpick?: (n: Notice) => void;
  }
  let { notices, ut, axis = true, axisOnly = false, merge = false, stopUt = null, onpick }: Props = $props();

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

  type Level = 'warning' | 'caution' | 'plan' | 'advisory' | 'nominal';
  const RANK: Record<Level, number> = { nominal: 0, advisory: 1, plan: 2, caution: 3, warning: 4 };
  interface Mark {
    key: string;
    n: Notice;
    dt: number;
    level: Level;
    left: string;
    /** How many notices this mark stands for. */
    count: number;
  }

  const marks = $derived.by<Mark[]>(() => {
    const all = notices.map((n): Mark => {
      const dt = n.ut === null ? 0 : n.ut - ut;
      const level: Level = n.kind === 'plan' || n.kind === 'alarm' ? 'plan' : noticeSeverity(n, ut);
      // Merged strips snap to 1% so neighbours coincide and collapse.
      const p = merge ? Math.round(pos(dt) * 100) : Math.round(pos(dt) * 500) / 5;
      return { key: n.id, n, dt, level, left: p.toFixed(1), count: 1 };
    });
    if (!merge) return all;
    const buckets = new Map<string, Mark>();
    for (const m of all) {
      const b = buckets.get(m.left);
      if (!b) buckets.set(m.left, { ...m, key: m.left });
      else {
        b.count++;
        if (RANK[m.level] > RANK[b.level] || (RANK[m.level] === RANK[b.level] && m.dt < b.dt)) {
          b.n = m.n;
          b.dt = m.dt;
          b.level = m.level;
        }
      }
    }
    // Most urgent drawn last, so it is on top where marks touch.
    return [...buckets.values()].sort((a, b) => RANK[a.level] - RANK[b.level]);
  });

  const stopLeft = $derived(
    stopUt === null || stopUt <= ut ? null : (Math.round(pos(stopUt - ut) * 500) / 5).toFixed(1),
  );
</script>

<div class="hz" class:hz--axis-only={axisOnly}>
  {#if !axisOnly}
    <div class="hz__strip">
      {#each TICKS as [t] (t)}
        <span class="hz__tick" style:left="{pos(t) * 100}%"></span>
      {/each}
      {#if stopLeft !== null}
        <span class="hz__stop" style:left="{stopLeft}%" title="Warp stops here"></span>
      {/if}
      {#each marks as m (m.key)}
        <button
          type="button"
          class="hz__mark"
          style:left="{m.left}%"
          title="{m.n.title}{m.dt <= 0 ? ', now' : ', in ' + fmtEta(m.dt)}{m.count > 1 ? `, and ${m.count - 1} more` : ''}"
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
  /* Where warp stops. Magenta: the player's plan for time itself. */
  .hz__stop {
    position: absolute;
    top: -2px;
    bottom: -1px;
    width: 2px;
    margin-left: -1px;
    background: var(--nv-plan);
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
