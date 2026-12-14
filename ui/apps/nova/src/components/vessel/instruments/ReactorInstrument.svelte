<script lang="ts">
  // A nuclear engine's reactor: how hot the core is against the three
  // temperatures that matter, and the throttle, which the player sets
  // here by dragging.
  //
  //   Core   ▮▮▮▮▮▮▮▮▮▯▯▯▯▯▯   2,140 K
  //               idle     operating  limit
  //   Throttle ░░▮▮▮▮▮▮▮│▯▯▯▯   set 60%, now 48%
  //
  // The cyan line is where the player set the throttle; the white bar is
  // where the reactor has got to (it slews). The hatched start of the
  // track is the spool range, where the reactor makes no useful thrust.
  // Neither bar is coloured: a core past its limit is a warning only the
  // simulation may raise, as a notice.

  import type { Fact } from '../../../design/model';
  import Facts from '../../../ui/Facts.svelte';
  import { fmtPercent } from '../../../ui/format';
  import type { ReactorReading } from '../../../vessel/view-model';

  interface Props {
    title: string;
    reading: ReactorReading;
    facts: Fact[];
    onthrottle: (fraction: number) => void;
  }
  let { title, reading, facts, onthrottle }: Props = $props();

  const clamp = (v: number): number => Math.max(0, Math.min(1, v));
  // The scale runs a little past the limit so the limit is a mark, not the end.
  const scale = $derived(reading.limitTemp * 1.04);
  const at = (k: number): string => `${(clamp(k / scale) * 100).toFixed(1)}%`;

  /** While dragging, the line follows the pointer, not the echo. */
  let drag = $state<number | null>(null);
  const target = $derived(drag ?? clamp(reading.target));

  function fractionAt(bar: HTMLElement, clientX: number): number {
    const r = bar.getBoundingClientRect();
    return r.width > 0 ? clamp((clientX - r.left) / r.width) : 0;
  }
  function down(e: PointerEvent): void {
    if (e.button !== 0) return;
    e.preventDefault();
    const bar = e.currentTarget as HTMLElement;
    bar.setPointerCapture(e.pointerId);
    drag = fractionAt(bar, e.clientX);
    onthrottle(drag);
  }
  function move(e: PointerEvent): void {
    if (drag === null) return;
    drag = fractionAt(e.currentTarget as HTMLElement, e.clientX);
    onthrottle(drag);
  }
  function up(e: PointerEvent): void {
    if (drag === null) return;
    const bar = e.currentTarget as HTMLElement;
    onthrottle(fractionAt(bar, e.clientX));
    drag = null;
    try {
      bar.releasePointerCapture(e.pointerId);
    } catch {
      /* already released */
    }
  }
  function key(e: KeyboardEvent): void {
    const step = e.key === 'ArrowRight' || e.key === 'ArrowUp' ? 0.05 : e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -0.05 : 0;
    if (step === 0) return;
    e.preventDefault();
    onthrottle(clamp(reading.target + step));
  }
</script>

<div class="rx">
  <div class="rx__title">{title}</div>

  <div class="rx__line">
    <span class="rx__label">Core</span>
    <span class="rx__value">{reading.coreTemp.toFixed(0)}<span class="nv-unit"> K</span></span>
  </div>
  <div
    class="rx__track"
    role="meter"
    aria-label="Core temperature"
    title="Idle {reading.idleTemp} K, operating {reading.operatingTemp} K, limit {reading.limitTemp} K" aria-valuemin={0} aria-valuemax={reading.limitTemp} aria-valuenow={Math.round(reading.coreTemp)}>
    <div class="rx__fill" style:width={at(reading.coreTemp)}></div>
    <span class="rx__mark" style:left={at(reading.idleTemp)}></span>
    <span class="rx__mark" style:left={at(reading.operatingTemp)}></span>
    <span class="rx__mark rx__mark--limit" style:left={at(reading.limitTemp)}></span>
  </div>
  <div class="rx__scale" aria-hidden="true">
    <span style:left={at(reading.idleTemp)}>idle</span>
    <span style:left={at(reading.operatingTemp)}>operating</span>
    <span class="rx__scale-end">limit</span>
  </div>

  <div class="rx__line">
    <span class="rx__label">Throttle</span>
    <span class="rx__value">set {fmtPercent(target)}<span class="nv-dim">, now {fmtPercent(reading.throttle)}</span></span>
  </div>
  <div
    class="rx__track rx__track--set"
    role="slider"
    tabindex="0"
    aria-label="Reactor throttle"
    aria-valuemin={0}
    aria-valuemax={100}
    aria-valuenow={Math.round(target * 100)}
    title="Drag to set the throttle"
    onpointerdown={down}
    onpointermove={move}
    onpointerup={up}
    onpointercancel={up}
    onkeydown={key}
  >
    <div class="rx__spool" style:width="{reading.spoolEnd * 100}%"></div>
    <div class="rx__fill" style:width="{clamp(reading.throttle) * 100}%"></div>
    <span class="rx__set" style:left="{target * 100}%"></span>
  </div>

  {#if facts.length > 0}<Facts {facts} />{/if}
</div>

<style>
  .rx { display: flex; flex-direction: column; gap: 2px; }
  .rx__title { color: var(--nv-fg-2); line-height: var(--nv-row); border-bottom: 1px solid var(--nv-rule); }
  .rx__line { display: flex; justify-content: space-between; align-items: baseline; min-height: var(--nv-row); }
  .rx__label { color: var(--nv-fg-2); }
  .rx__track { position: relative; height: 8px; background: var(--nv-well); }
  .rx__fill { position: absolute; left: 0; top: 0; bottom: 0; background: var(--nv-fg); }
  .rx__mark { position: absolute; top: -2px; bottom: -2px; width: 1px; background: var(--nv-fg-2); }
  .rx__mark--limit { width: 2px; margin-left: -1px; background: var(--nv-fg); }
  .rx__scale { position: relative; height: 14px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .rx__scale span { position: absolute; top: 1px; transform: translateX(-50%); white-space: nowrap; }
  .rx__scale .rx__scale-end { right: 0; transform: none; }
  /* Cyan edge: this one the player sets. */
  .rx__track--set { height: 12px; cursor: ew-resize; touch-action: none; box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--nv-select) 55%, transparent); }
  .rx__spool { position: absolute; left: 0; top: 0; bottom: 0; background: repeating-linear-gradient(135deg, var(--nv-rule-strong) 0 2px, transparent 2px 5px); }
  .rx__set { position: absolute; top: -3px; bottom: -3px; width: 2px; margin-left: -1px; background: var(--nv-select); }
</style>
