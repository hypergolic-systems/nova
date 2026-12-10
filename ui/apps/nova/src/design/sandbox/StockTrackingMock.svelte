<script lang="ts">
  // DEV ONLY. A rough stand-in for KSP's stock tracking station, so the
  // vessel card can be judged in a browser: a vessel list down the left,
  // the clock and warp widget top-left, Fly / Recover / Terminate at the
  // bottom right, the leave button and launcher top-right, info tabs on
  // the right edge, and vessel icons scattered over the map.
  //
  // It plays the mod's part: it measures its own widgets into `keepOut`
  // and reports hover (with the anchor where the hover started) and
  // selection through the same pointer state the `NovaVesselPointer`
  // topic fills in the game. It is not Nova's design language and is not
  // meant to be: it is the thing Nova has to sit beside. Positions and
  // sizes are from memory of stock at UI scale 1, not measured.

  import { hud } from '../hud.svelte';
  import { pointer, setPointer } from '../pointer.svelte';
  import type { Rect, VesselEntry } from '../model';

  // Icons placed to exercise every edge. Fractions of the viewport.
  const SPOTS: Record<string, [number, number]> = {
    'kss-meridian': [0.6, 0.43],
    'mule-3': [0.47, 0.47],
    pelican: [0.88, 0.3],
    'dres-surveyor-2': [0.972, 0.55],
    tumbleweed: [0.8, 0.93],
    'eve-probe': [0.16, 0.95],
    'jool-explorer': [0.965, 0.14],
    'minmus-base': [0.34, 0.37],
    skiff: [0.57, 0.52],
    'mun-orbital-lab': [0.9, 0.33],
    'moho-messenger': [0.45, 0.035],
    'duna-transfer': [0.7, 0.72],
    'kerbin-relay-1': [0.5, 0.25],
    'laythe-scout': [0.3, 0.8],
  };

  const vessels = $derived<VesselEntry[]>(
    Object.values(hud.world?.vessels ?? {})
      .filter((v) => v.kind !== 'Debris')
      .sort((a, b) => a.name.localeCompare(b.name)),
  );
  const icons = $derived(vessels.filter((v) => SPOTS[v.id]));

  let root = $state<HTMLElement | null>(null);

  const rectOf = (el: Element): Rect => {
    const r = el.getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height };
  };
  function union(a: Rect, b: Rect): Rect {
    const x = Math.min(a.x, b.x);
    const y = Math.min(a.y, b.y);
    return { x, y, w: Math.max(a.x + a.w, b.x + b.w) - x, h: Math.max(a.y + a.h, b.y + b.h) - y };
  }

  function publishKeepOut(): void {
    if (root) setPointer({ keepOut: [...root.querySelectorAll('[data-keepout]')].map(rectOf) });
  }
  $effect(() => {
    void vessels.length;
    publishKeepOut();
  });

  function enterRow(e: MouseEvent, id: string): void {
    setPointer({ hovered: { vesselId: id, source: 'list', anchor: rectOf(e.currentTarget as Element) } });
  }
  function enterIcon(e: MouseEvent, id: string): void {
    const icon = e.currentTarget as HTMLElement;
    // Stock shows a caption beside the icon on hover; the anchor is both.
    const caption = icon.querySelector('.stk__caption');
    const r = rectOf(icon.querySelector('.stk__glyph')!);
    setPointer({ hovered: { vesselId: id, source: 'map', anchor: caption ? union(r, rectOf(caption)) : r } });
  }
  const leave = (): void => setPointer({ hovered: null });
  const select = (id: string): void => setPointer({ selectedId: pointer.selectedId === id ? '' : id });
</script>

<svelte:window onresize={publishKeepOut} />

<div class="stk" bind:this={root}>
  <div class="stk__time" data-keepout>
    <span class="stk__warp">▶ ▷ ▷ ▷ ▷ ▷ ▷ ▷</span>
    <span class="stk__ut">Y3, D112 - 2h, 14m</span>
  </div>

  <div class="stk__list" data-keepout>
    <div class="stk__filters">
      {#each ['◆', '▲', '●', '■', '✦', '◇', '○'] as f (f)}<span>{f}</span>{/each}
    </div>
    <div class="stk__rows">
      {#each vessels.slice(0, 18) as v (v.id)}
        <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
        <div
          class="stk__row"
          class:stk__row--on={pointer.selectedId === v.id}
          data-row={v.id}
          onmouseenter={(e) => enterRow(e, v.id)}
          onmouseleave={leave}
          onclick={() => select(v.id)}
        >
          <span class="stk__rowicon">◆</span>
          <span class="stk__rowtext">
            <span class="stk__rowname">{v.name}</span>
            <span class="stk__rowinfo">{v.situation}</span>
          </span>
        </div>
      {/each}
    </div>
  </div>

  {#each icons as v (v.id)}
    <!-- svelte-ignore a11y_no_static_element_interactions, a11y_click_events_have_key_events -->
    <div
      class="stk__icon"
      class:stk__icon--on={pointer.selectedId === v.id}
      data-icon={v.id}
      style:left="{SPOTS[v.id][0] * 100}%"
      style:top="{SPOTS[v.id][1] * 100}%"
      onmouseenter={(e) => enterIcon(e, v.id)}
      onmouseleave={leave}
      onclick={() => select(v.id)}
    >
      <span class="stk__glyph"></span>
      <!-- Always laid out, so its rect is known when the hover starts. -->
      <span class="stk__caption" class:stk__caption--on={pointer.hovered?.vesselId === v.id && pointer.hovered.source === 'map'}>{v.name}<br />{v.kind}</span>
    </div>
  {/each}

  <div class="stk__top" data-keepout>
    <span>▣</span><span>▣</span><span>▣</span><span class="stk__leave">⏏</span>
  </div>
  <div class="stk__tabs" data-keepout><span>i</span><span>◎</span><span>≡</span></div>
  <div class="stk__actions" data-keepout>
    <span class="stk__btn stk__btn--bad">✕</span>
    <span class="stk__btn">♻</span>
    <span class="stk__btn stk__btn--go">Fly</span>
  </div>
  <div class="stk__label">mock of the stock tracking station</div>
</div>

<style>
  .stk { position: fixed; inset: 0; z-index: 1; font: 12px/1.2 'DejaVu Sans', sans-serif; color: #c8d2c0; user-select: none; }
  .stk > * { position: absolute; }
  .stk__time, .stk__list, .stk__top, .stk__tabs, .stk__actions {
    background: linear-gradient(#4a4f55, #33373c);
    border: 1px solid #1b1d20;
    box-shadow: inset 0 1px 0 #6a7077;
  }
  .stk__time { top: 0; left: 0; width: 246px; height: 56px; display: flex; flex-direction: column; justify-content: center; gap: 4px; padding: 0 10px; border-radius: 0 0 8px 0; }
  .stk__warp { color: #9be05a; letter-spacing: 3px; }
  .stk__ut { color: #9be05a; font-family: monospace; }
  .stk__list { top: 64px; left: 0; bottom: 6px; width: 236px; display: flex; flex-direction: column; border-radius: 0 6px 6px 0; }
  .stk__filters { display: flex; justify-content: space-between; padding: 8px 10px; color: #e7e9ea; border-bottom: 1px solid #1b1d20; }
  .stk__rows { overflow: hidden; display: flex; flex-direction: column; gap: 2px; padding: 4px; }
  .stk__row { display: flex; align-items: center; gap: 8px; height: 46px; padding: 0 8px; background: #2a2d31; border: 1px solid #17191b; border-radius: 3px; cursor: pointer; }
  .stk__row:hover { background: #3a3f45; }
  .stk__row--on { background: #4d5a3a; border-color: #9be05a; }
  .stk__rowicon { color: #e7e9ea; }
  .stk__rowtext { display: flex; flex-direction: column; min-width: 0; }
  .stk__rowname { color: #f0c64a; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .stk__rowinfo { color: #9aa39a; font-size: 11px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }

  .stk__icon { width: 0; height: 0; cursor: pointer; }
  .stk__glyph { position: absolute; left: -9px; top: -9px; width: 18px; height: 18px; transform: rotate(45deg) scale(0.72); background: #d9dde3; border: 2px solid #20242a; }
  .stk__icon--on .stk__glyph { background: #9be05a; }
  .stk__icon:hover .stk__glyph { background: #ffffff; }
  .stk__caption { position: absolute; left: 14px; top: -14px; white-space: nowrap; color: #e7e9ea; text-shadow: 0 0 3px #000, 0 0 3px #000; visibility: hidden; }
  .stk__caption--on { visibility: visible; }

  .stk__top { top: 0; right: 0; height: 42px; display: flex; align-items: center; gap: 12px; padding: 0 12px; border-radius: 0 0 0 8px; font-size: 18px; }
  .stk__leave { color: #f0c64a; }
  .stk__tabs { right: 0; top: 250px; width: 38px; display: flex; flex-direction: column; align-items: center; gap: 14px; padding: 10px 0; border-radius: 6px 0 0 6px; font-size: 15px; }
  .stk__actions { right: 0; bottom: 0; display: flex; gap: 8px; padding: 10px 12px; border-radius: 8px 0 0 0; }
  .stk__btn { width: 58px; height: 52px; display: grid; place-items: center; background: #2a2d31; border: 1px solid #17191b; border-radius: 6px; font-size: 16px; }
  .stk__btn--bad { color: #e0604a; }
  .stk__btn--go { color: #9be05a; font-weight: 700; }
  .stk__label { left: 250px; bottom: 8px; color: #6f7684; font-size: 11px; }
</style>
