<script lang="ts">
  // The staging stack: Nova's own, drawn from a StagingModel
  // (src/staging). One component for every context; the model's mode says
  // which.
  //
  //   design   the editor. The order can be changed: carry a part to
  //            another stage, to a place between stages (a new stage), or
  //            out of staging; carry a stage to another place; add and
  //            remove empty stages.
  //   live     flight. The same rows, read-only.
  //
  // Drawn like the rocket: the stage that fires first is at the bottom.
  // A stage that drops tanks says so under its parts, and what else those
  // tanks are marked to feed (STAGE-20): what feeds what is read here.
  //
  //    3 │ ▽ LV-909 "Terrier" Liquid Fuel Engine
  //    2 │ ═ TD-12 Decoupler
  //    1 │ ═ TT-38K Radial Decoupler             ×4
  //      │   drops FL-T400 Fuel Tank ×4, also feeding what is never dropped
  //      │ ▽ RT-10 "Hammer" Solid Fuel Booster   ×4
  //      │ ▽ LV-T45 "Swivel" Liquid Fuel Engine
  //   Fires first
  //
  // Carrying. With the pointer: press and drag. With the keyboard: the
  // stack is one tab stop, Up and Down walk it, Enter picks up what is
  // focused, Up and Down then choose where, Enter puts it down, Escape
  // cancels. Delete takes a part out of staging or removes an empty stage;
  // G splits a symmetry group into its parts and joins it again.
  //
  // Nothing follows the pointer. The page is composited into the game a
  // frame or more behind the cursor (specs/ui-design.md §14.2), so a ghost
  // would trail it. What is carried is marked where it stands and the
  // place it would go is marked; both change only when the answer changes.
  //
  // Nothing is optimistic either: a drop sends one command, the stack
  // holds still (dashed) until the server's document comes back, and a
  // refusal is shown in the server's words.

  import { onDestroy, tick } from 'svelte';
  import { startDrag, type Drag } from '../../ui/drag';
  import { splitGroup } from '../../staging/build';
  import { intentFor, nextTarget, targetAt, targetKey, type Carried, type DropTarget, type RowBox } from '../../staging/drop';
  import { fmtDeltaV, fmtTwr, type StageGroup, type StageRow, type StagingModel } from '../../staging/model';
  import Button from '../../ui/Button.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import StageGlyph from './StageGlyph.svelte';

  interface Props {
    model: StagingModel;
  }
  let { model }: Props = $props();

  const design = $derived(model.mode === 'design');
  // Read through a derived: whoever mounts the stack may hand it the same
  // model many times a second (the editor's vessel view is rebuilt on
  // every frame of the mod's topics), and an effect that read the prop
  // itself would restart each time.
  const busy = $derived(model.busy);
  const stages = $derived(model.stages);
  const unstagedGroups = $derived(model.unstaged);
  const status = $derived(model.status);
  const stale = $derived(model.stale);
  const looseParts = $derived(model.looseParts);
  const partCount = $derived(model.partCount);
  const stageableCount = $derived(model.stageableCount);
  const refusal = $derived(model.refusal);
  /** The order can be changed right now. */
  const editable = $derived(design && !busy && !stale);

  // ---- Rows -------------------------------------------------------------

  interface PartItem {
    key: string;
    group: StageGroup;
    /** The key of the symmetry group this row was split from, if it was. */
    splitFrom: string | null;
    /** Stage id; 0 for unstaged. */
    stage: number;
  }

  // Symmetry groups the player has opened, to move one member by itself.
  // Client state only: the server moves exactly the parts a command names.
  let split = $state<Record<string, true>>({});
  function items(groups: StageGroup[], stage: number): PartItem[] {
    return groups.flatMap((g): PartItem[] =>
      split[g.key] && g.parts.length > 1
        ? splitGroup(g).map((s) => ({ key: s.key, group: s, splitFrom: g.key, stage }))
        : [{ key: g.key, group: g, splitFrom: null, stage }],
    );
  }

  // As drawn: the end of the firing order at the top.
  const rows = $derived([...stages].reverse().map((s) => ({ stage: s, parts: items(s.groups, s.id) })));
  const unstaged = $derived(items(unstagedGroups, 0));
  const ordinal = (s: StageRow): number => s.index + 1;

  /** Every focusable thing, top to bottom. */
  const order = $derived([
    ...rows.flatMap((r) => [`s${r.stage.id}`, ...r.parts.map((p) => p.key)]),
    ...unstaged.map((p) => p.key),
  ]);
  const partByKey = $derived(new Map([...rows.flatMap((r) => r.parts), ...unstaged].map((p) => [p.key, p])));

  // ---- Focus: one tab stop, arrows inside -------------------------------

  let root = $state<HTMLElement | null>(null);
  let current = $state<string | null>(null);
  /** A part of the row last sent somewhere. Its row may come back under
   *  another key (it joined its symmetry group, or left it): the keyboard
   *  follows the part. */
  let follow = $state<number | null>(null);
  const focusKey = $derived.by(() => {
    if (current && order.includes(current)) return current;
    if (follow !== null) for (const [key, p] of partByKey) if (p.group.parts.includes(follow)) return key;
    return order[0] ?? null;
  });
  const el = (key: string): HTMLElement | null => root?.querySelector<HTMLElement>(`[data-key="${key}"]`) ?? null;

  async function focus(key: string | null): Promise<void> {
    if (!key) return;
    current = key;
    // Usually it is already drawn; after a split it is about to be.
    if (!el(key)) await tick();
    el(key)?.focus();
  }

  // A command redraws the stack from the server's document. If the stack
  // had the keyboard, it keeps it, on the thing that was moved.
  let hadFocus = false;
  $effect.pre(() => {
    void order;
    hadFocus = !!root && root.contains(document.activeElement);
  });
  $effect(() => {
    void order;
    if (hadFocus && root && !root.contains(document.activeElement) && focusKey) el(focusKey)?.focus();
  });

  // ---- Carrying ----------------------------------------------------------

  let carried = $state<Carried | null>(null);
  let target = $state<DropTarget | null>(null);
  /** Picked up with the keyboard: the hint line says how to put it down. */
  let byKeyboard = $state(false);
  /** What was last sent, to mark it while the server answers. */
  let sentKey = $state<string | null>(null);

  function carriedFor(key: string): Carried | null {
    if (key.startsWith('s')) return { kind: 'stage', key, stage: Number(key.slice(1)) };
    const p = partByKey.get(key);
    return p ? { kind: 'parts', key, parts: p.group.parts, from: p.stage } : null;
  }
  function drop(): void {
    const c = carried;
    const t = target;
    carried = null;
    target = null;
    byKeyboard = false;
    if (!c || !t) return;
    const intent = intentFor(c, t, stages);
    if (!intent) return;
    send(c, () => model.act(intent));
  }
  function send(c: Carried, act: () => void): void {
    sentKey = c.key;
    current = c.key;
    follow = c.kind === 'parts' ? c.parts[0] : null;
    // Opening a symmetry group is for one move: what stays joins again.
    const from = partByKey.get(c.key)?.splitFrom;
    if (from) delete split[from];
    act();
  }
  function cancel(): void {
    carried = null;
    target = null;
    byKeyboard = false;
    // Escape during a drag: the rest of that press moves nothing.
    press = null;
    stopScrolling();
  }
  // The document changed under a carry (the editor added a part): what is
  // carried may be gone. Put it down where it was.
  $effect(() => {
    if (carried && !order.includes(carried.key)) cancel();
  });
  $effect(() => {
    if (!busy) sentKey = null;
  });

  const targetId = $derived(target ? targetKey(target) : null);

  function describe(t: DropTarget, c: Carried): string {
    const n = stages.length;
    if (t.kind === 'unstaged') return 'Out of staging: it will never fire.';
    if (t.kind === 'stage') {
      const s = stages.find((x) => x.id === t.stage);
      return s ? `Into stage ${ordinal(s)}.` : '';
    }
    const what = c.kind === 'stage' ? 'Here' : 'A new stage';
    if (t.at === 0) return `${what}: fires first.`;
    if (t.at >= n) return `${what}: fires last.`;
    return `${what}: fires between stage ${t.at} and stage ${t.at + 1}.`;
  }
  // A command is answered in milliseconds. Only one that is not gets words.
  let slow = $state(false);
  $effect(() => {
    if (!busy) {
      slow = false;
      return;
    }
    const timer = setTimeout(() => (slow = true), 400);
    return () => clearTimeout(timer);
  });
  const hint = $derived.by(() => {
    if (slow) return 'Sent. Waiting for nova-server.';
    if (!carried) return '';
    if (target) return describe(target, carried);
    return byKeyboard ? 'Up and Down choose where. Enter puts it down, Escape cancels.' : '';
  });

  // ---- Keyboard ----------------------------------------------------------

  function onkeydown(e: KeyboardEvent): void {
    const key = (e.target as HTMLElement | null)?.closest<HTMLElement>('[data-key]')?.dataset.key;
    if (!key) return;
    const step = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0;
    if (carried) {
      if (step) {
        target = nextTarget(carried, target, step, stages) ?? target;
        void tick().then(() => root?.querySelector('.stk__to')?.scrollIntoView({ block: 'nearest' }));
      } else if (e.key === 'Enter' || e.key === ' ') drop();
      else if (e.key === 'Escape') cancel();
      else return;
      e.preventDefault();
      return;
    }
    const at = order.indexOf(key);
    if (step) void focus(order[Math.max(0, Math.min(order.length - 1, at + step))]);
    else if (e.key === 'Home') void focus(order[0]);
    else if (e.key === 'End') void focus(order[order.length - 1]);
    else if (!editable) return;
    else if (e.key === 'Enter' || e.key === ' ') {
      carried = carriedFor(key);
      target = null;
      byKeyboard = true;
    } else if (e.key === 'Delete' || e.key === 'Backspace') remove(key);
    else if (e.key === 'g' || e.key === 'G') toggleSplit(key);
    else return;
    e.preventDefault();
  }

  function remove(key: string): void {
    const c = carriedFor(key);
    if (!c) return;
    if (c.kind === 'stage') {
      const s = stages.find((x) => x.id === c.stage);
      if (s && s.partCount === 0 && s.looseParts === 0) removeStage(s);
      return;
    }
    if (c.from === 0) return;
    send(c, () => model.act({ kind: 'move-parts', parts: c.parts, to: { unstaged: true } }));
  }
  function removeStage(s: StageRow): void {
    sentKey = `s${s.id}`;
    model.act({ kind: 'remove-stage', stage: s.id });
  }
  function addStage(): void {
    // Last to fire: the top of the drawing, where the button is.
    model.act({ kind: 'add-stage', at: stages.length });
  }
  function toggleSplit(key: string): void {
    const p = partByKey.get(key);
    if (!p) return;
    if (p.splitFrom) {
      delete split[p.splitFrom];
      void focus(p.splitFrom);
    } else if (p.group.parts.length > 1) {
      split[p.key] = true;
      void focus(`p${p.group.parts[0]}`);
    }
  }

  // ---- Pointer -----------------------------------------------------------

  const THRESHOLD = 4;
  let press: { key: string; x: number; y: number; id: number; scroller: HTMLElement | null } | null = null;

  function scrollerOf(node: HTMLElement | null): HTMLElement | null {
    for (let n = node?.parentElement ?? null; n; n = n.parentElement) {
      const o = getComputedStyle(n).overflowY;
      if ((o === 'auto' || o === 'scroll') && n.scrollHeight > n.clientHeight) return n;
    }
    return null;
  }
  function boxes(): RowBox[] {
    const out: RowBox[] = [];
    for (const node of root?.querySelectorAll<HTMLElement>('[data-row]') ?? []) {
      const r = node.getBoundingClientRect();
      const id = node.dataset.row!;
      out.push({ target: id === 'unstaged' ? { kind: 'unstaged' } : { kind: 'stage', stage: Number(id) }, top: r.top, bottom: r.bottom });
    }
    return out;
  }
  function onpointerdown(e: PointerEvent): void {
    if (e.button !== 0 || !editable) return;
    const node = (e.target as HTMLElement | null)?.closest<HTMLElement>('[data-key]');
    if (!node?.dataset.key) return;
    // Keyboard carry in progress: a press ends it.
    cancel();
    current = node.dataset.key;
    press = { key: node.dataset.key, x: e.clientX, y: e.clientY, id: e.pointerId, scroller: scrollerOf(root) };
    // Moves are heard on the document, capture or not (ui/drag.ts: KSP's
    // CEF was found to drop a captured pointer's moves).
    drag?.stop();
    drag = startDrag(e, {
      move: onpointermove,
      end: (done, up) => {
        drag = null;
        if (done && up) onpointerup(up);
        else onpointercancel();
      },
    });
  }
  let drag: Drag | null = null;
  onDestroy(() => drag?.stop());
  function onpointermove(e: PointerEvent): void {
    if (!press || e.pointerId !== press.id) return;
    if (!carried) {
      if (Math.hypot(e.clientX - press.x, e.clientY - press.y) < THRESHOLD) return;
      carried = carriedFor(press.key);
      byKeyboard = false;
      if (!carried) return;
    }
    press.y = e.clientY;
    aim();
    // Held near the edge of what scrolls, the stack keeps coming into
    // view while the pointer rests there.
    const s = press.scroller;
    const r = s?.getBoundingClientRect();
    const edge = !r ? 0 : e.clientY < r.top + 28 ? -1 : e.clientY > r.bottom - 28 ? 1 : 0;
    if (edge !== 0 && scrolling === undefined) {
      scrolling = setInterval(() => {
        if (!press?.scroller || !carried) return stopScrolling();
        const box = press.scroller.getBoundingClientRect();
        const dir = press.y < box.top + 28 ? -1 : press.y > box.bottom - 28 ? 1 : 0;
        if (dir === 0) return stopScrolling();
        press.scroller.scrollTop += dir * 14;
        aim();
      }, 50);
    }
  }
  /** The place under the pointer, where it last was. */
  function aim(): void {
    if (!press || !carried) return;
    const next = targetAt(carried, press.y, boxes(), stages);
    if ((next ? targetKey(next) : null) !== targetId) target = next;
  }
  let scrolling: ReturnType<typeof setInterval> | undefined;
  function stopScrolling(): void {
    clearInterval(scrolling);
    scrolling = undefined;
  }
  $effect(() => stopScrolling);
  function onpointerup(e: PointerEvent): void {
    if (!press || e.pointerId !== press.id) return;
    press = null;
    stopScrolling();
    if (carried) drop();
  }
  function onpointercancel(): void {
    cancel();
  }

  // ---- Words --------------------------------------------------------------

  const count = (n: number, one: string, many = one + 's'): string => `${n} ${n === 1 ? one : many}`;
  const summary = $derived(`${count(stageableCount, 'part')} could fire, none staged`);
  const nothing = $derived(
    status === 'offline' ? 'Staging comes from nova-server, and no server address is known.'
    : status === 'waiting' ? 'Waiting for nova-server.'
    : status === 'none' ? 'No craft is open in the editor.'
    : partCount === 0 ? 'No parts yet. Stages appear here as engines and decouplers are attached.'
    : stageableCount === 0 && stages.length === 0
      ? `${partCount === 1 ? 'One part, and it does not fire' : 'Nothing on this craft fires'}. Stages appear here as engines and decouplers are attached.`
    : '',
  );
  function countLabel(p: PartItem): string {
    const n = p.group.parts.length;
    if (n > 1) return n < p.group.of ? `×${n} of ${p.group.of}` : `×${n}`;
    return p.group.of > 1 ? `1 of ${p.group.of}` : '';
  }
</script>

{#snippet part(p: PartItem)}
  {@const n = countLabel(p)}
  {@const canSplit = editable && (p.group.parts.length > 1 || !!p.splitFrom)}
  <div
    class="stk__part"
    class:stk__part--carried={carried?.key === p.key}
    class:stk__part--sent={sentKey === p.key && busy}
    role="listitem"
    onpointerenter={() => model.highlight(p.group.parts)}
    onpointerleave={() => model.highlight([])}
  >
    <button
      type="button"
      class="stk__item"
      data-key={p.key}
      tabindex={focusKey === p.key ? 0 : -1}
      title={p.group.kind === 'solid-motor' ? `${p.group.title}. A solid motor: once lit it burns to empty, whatever the throttle, and cannot be shut down.` : p.group.title}
      aria-label="{p.group.title}{p.group.kind === 'solid-motor' ? ', solid motor' : ''}{n ? `, ${n.replace('×', '')}` : ''}"
      aria-pressed={design ? carried?.key === p.key : undefined}
      onfocus={() => (current = p.key)}
    >
      <StageGlyph kind={p.group.kind} />
      <span class="stk__title">{p.group.title}</span>
    </button>
    {#if n}
      {#if canSplit}
        <button
          type="button"
          class="stk__n stk__n--act"
          tabindex="-1"
          title={p.splitFrom ? 'Join the symmetry group again' : 'Show each part, to move one by itself'}
          onclick={() => toggleSplit(p.key)}
        >{n}</button>
      {:else}
        <span class="stk__n">{n}</span>
      {/if}
    {/if}
  </div>
{/snippet}

{#snippet gap(at: number)}
  <div class="stk__gap" class:stk__to={targetId === `gap:${at}`} aria-hidden="true"></div>
{/snippet}

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="stk stk--{model.mode}"
  class:stk--carrying={!!carried}
  class:stk--stale={stale}
  bind:this={root}
  aria-busy={busy}
  {onkeydown}
  {onpointerdown}
>
  {#if nothing}
    <p class="stk__nothing">{nothing}</p>
  {:else}
    {#if stale}
      <p class="stk__stale">Connection lost. The order is as last reported and cannot be changed.</p>
    {/if}
    <!-- The top of the drawing. While something is carried, this line
         says where it would go: it is always in view, whatever the
         length of the stack. -->
    <div class="stk__bar">
      <span class="stk__summary" class:stk__summary--hint={!!hint} role="status">{hint || (rows.length > 0 ? 'Fires last' : summary)}</span>
      {#if design}
        <Button label="Add stage" disabled={!editable} title="Add an empty stage that fires last" onclick={addStage} />
      {/if}
    </div>

    {#if model.previewProblem && rows.length > 0}
      <!-- STAGE-52: no delta-v anywhere, and why, in the server's words. -->
      <p class="stk__nodv" data-test="preview-problem">No Δv: {model.previewProblem}</p>
    {/if}
    <div class="stk__list" role="list" aria-label="Stages, last to fire at the top">
      {#each rows as r (r.stage.id)}
        {@render gap(r.stage.index + 1)}
        <div
          class="stk__stage"
          class:stk__to={targetId === `stage:${r.stage.id}`}
          class:stk__stage--carried={carried?.key === `s${r.stage.id}`}
          class:stk__stage--sent={sentKey === `s${r.stage.id}` && busy}
          class:stk__stage--empty={r.stage.partCount === 0}
          class:stk__stage--held={r.stage.partCount === 0 && r.stage.looseParts > 0}
          data-row={r.stage.id}
          role="listitem"
        >
          <button
            type="button"
            class="stk__handle"
            data-key="s{r.stage.id}"
            tabindex={focusKey === `s${r.stage.id}` ? 0 : -1}
            aria-label="Stage {ordinal(r.stage)} of {stages.length}, {count(r.stage.partCount, 'part')}"
            aria-pressed={design ? carried?.key === `s${r.stage.id}` : undefined}
            title={design ? 'Drag to change when this stage fires' : undefined}
            onfocus={() => (current = `s${r.stage.id}`)}
          >{ordinal(r.stage)}</button>
          <div class="stk__rows" role="list">
            {#each r.parts as p (p.key)}
              {@render part(p)}
            {:else}
              <div class="stk__empty">
                <!-- A stage whose parts are all detached keeps its place
                     for them, and cannot be removed: no button offers it. -->
                <span>{r.stage.looseParts > 0 ? `${count(r.stage.looseParts, 'detached part')} ${r.stage.looseParts === 1 ? 'keeps' : 'keep'} this place` : 'Empty'}</span>
                {#if design && r.stage.looseParts === 0}
                  <Button label="Remove" disabled={!editable} pending={sentKey === `s${r.stage.id}` && busy} onclick={() => removeStage(r.stage)} />
                {/if}
              </div>
            {/each}
            {#if r.stage.preview && r.stage.partCount > 0 && !model.previewProblem}
              <!-- What the server's burn of the craft gives this stage
                   (STAGE-29), as the old stack read: its delta-v, what is
                   left from its ignition on, and thrust-to-weight at
                   ignition (STAGE-60). A stage that burns nothing reads a
                   dash. -->
              <div class="stk__dv" data-test="stage-dv">
                <span class="stk__dvk">Δv</span><span class="stk__dvv">{fmtDeltaV(r.stage.preview.deltaV)}{#if r.stage.preview.deltaV > 0}<span class="nv-unit"> m/s</span>{/if}</span>
                <span class="stk__dvk">total</span><span class="stk__dvv">{fmtDeltaV(r.stage.deltaVFromHere)}{#if (r.stage.deltaVFromHere ?? 0) > 0}<span class="nv-unit"> m/s</span>{/if}</span>
                <span class="stk__dvk">TWR</span><span class="stk__dvv">{fmtTwr(r.stage.preview.twr)}</span>
              </div>
            {/if}
            {#each r.stage.drops as d (`${d.title}|${d.feeds.join('|')}`)}
              <!-- What this stage drops, for propellant: tanks, and the
                   other stages they are marked to feed (STAGE-20). -->
              <div class="stk__drop" class:stk__drop--feeds={d.feeds.length > 0}>
                drops {d.title}{d.count > 1 ? ` ×${d.count}` : ''}{d.feeds.length > 0 ? `, also feeding ${d.feeds.join(' and ')}` : ''}
              </div>
            {/each}
          </div>
        </div>
      {/each}
      {@render gap(0)}
    </div>
    {#if rows.length > 0}
      <div class="stk__first">
        <span>{design ? 'Fires first' : 'Fires next'}</span>
        {#if model.deltaV !== undefined && model.deltaV > 0}
          <span class="stk__alldv" data-test="craft-dv">Δv in all <b>{fmtDeltaV(model.deltaV)}</b><span class="nv-unit"> m/s</span></span>
        {/if}
      </div>
    {/if}

    {#if unstaged.length > 0 || (carried?.kind === 'parts' && carried.from !== 0)}
      <div class="stk__un" class:stk__to={targetId === 'unstaged'} data-row="unstaged">
        <div class="stk__unhead">Not staged <span class="stk__unnote">never fires</span></div>
        <div class="stk__rows" role="list" aria-label="Not staged">
          {#each unstaged as p (p.key)}
            {@render part(p)}
          {:else}
            <div class="stk__empty"><span>Put a part here to take it out of staging</span></div>
          {/each}
        </div>
      </div>
    {/if}

    {#if looseParts > 0}
      <p class="stk__loose">
        {count(looseParts, 'part')} detached. {looseParts === 1 ? 'It keeps its' : 'They keep their'} place in the order and
        {looseParts === 1 ? 'returns' : 'return'} to it when attached again.
      </p>
    {/if}
  {/if}

  {#if refusal}
    <div class="stk__refusal">
      <Refusal message={refusal} />
      <Button label="Dismiss" onclick={model.dismissRefusal} />
    </div>
  {/if}
</div>

<style>
  .stk { display: flex; flex-direction: column; min-width: 0; }
  .stk--stale .stk__list, .stk--stale .stk__un { opacity: 0.55; }
  .stk__nothing { margin: 0; color: var(--nv-fg-3); line-height: 1.4; }
  .stk__stale { margin: 0 0 4px; color: var(--nv-caution); }

  .stk__bar { display: flex; align-items: center; gap: 8px; min-height: var(--nv-row); }
  .stk__summary { flex: 1 1 auto; min-width: 0; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .stk__summary--hint { color: var(--nv-select); font-size: inherit; }

  .stk__list { display: flex; flex-direction: column; }

  /* A place between stages. It takes no room it does not always take, so
     nothing moves under the pointer when a carry starts. */
  .stk__gap { position: relative; height: 6px; }
  .stk__gap.stk__to::after {
    content: '';
    position: absolute;
    left: 0;
    right: 0;
    top: 1px;
    height: 4px;
    background: var(--nv-select);
  }

  /* One stage: its place in the order on the left, what fires on the right. */
  .stk__stage {
    display: grid;
    grid-template-columns: 26px minmax(0, 1fr);
    background: var(--nv-raise);
    border-radius: var(--nv-radius);
    outline: 1px solid transparent;
    outline-offset: -1px;
  }
  /* Where it would go: filled. What is carried: outlined, where it stands. */
  .stk__stage.stk__to, .stk__un.stk__to {
    outline-color: var(--nv-select);
    background: color-mix(in srgb, var(--nv-select) 18%, transparent);
  }
  .stk__stage--carried { outline-color: var(--nv-select); }
  .stk__stage--carried .stk__handle { color: var(--nv-select); }
  .stk__stage--sent { outline: 1px dashed var(--nv-rule-strong); }

  .stk__handle {
    display: flex;
    align-items: flex-start;
    justify-content: center;
    padding: 0;
    border: 0;
    border-right: 1px solid var(--nv-rule);
    background: transparent;
    color: var(--nv-fg);
    font: inherit;
    font-weight: 700;
    line-height: var(--nv-row);
    cursor: default;
  }
  .stk--design .stk__handle { cursor: grab; }
  .stk--design .stk__handle:hover { background: var(--nv-raise); color: var(--nv-select); }
  .stk__stage--empty .stk__handle { color: var(--nv-fg-3); }

  .stk__rows { display: flex; flex-direction: column; min-width: 0; }

  .stk__part {
    display: flex;
    align-items: center;
    min-width: 0;
    height: var(--nv-row);
    outline: 1px solid transparent;
    outline-offset: -1px;
  }
  .stk--design .stk__part:hover { background: var(--nv-raise); }
  .stk__part--carried { outline-color: var(--nv-select); }
  .stk__part--carried .stk__item { color: var(--nv-select); }
  .stk__part--sent { outline: 1px dashed var(--nv-rule-strong); }

  .stk__item {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
    height: 100%;
    padding: 0 6px;
    border: 0;
    background: transparent;
    color: var(--nv-fg);
    font: inherit;
    text-align: left;
    cursor: default;
  }
  .stk--design .stk__item { cursor: grab; }
  .stk--carrying .stk__item, .stk--carrying .stk__handle { cursor: grabbing; }
  .stk__item:focus-visible, .stk__handle:focus-visible, .stk__n--act:focus-visible {
    outline: 1px solid var(--nv-select);
    outline-offset: -1px;
  }
  .stk__title { flex: 1 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .stk__n {
    flex: 0 0 auto;
    padding: 0 6px;
    border: 0;
    background: transparent;
    color: var(--nv-fg-2);
    font: inherit;
    font-weight: 700;
    line-height: var(--nv-row);
    white-space: nowrap;
  }
  .stk__n--act { cursor: pointer; }
  .stk__n--act:hover { color: var(--nv-select); }

  .stk__empty {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-height: var(--nv-row);
    padding: 0 6px;
    color: var(--nv-fg-3);
  }

  /* A quiet line, not a row: it cannot be carried. */
  /* The stage's figures: three label and value pairs on one line, the
     values in the row colour so they read at a glance down the stack. */
  .stk__dv {
    display: grid;
    grid-template-columns: auto minmax(52px, auto) auto minmax(60px, auto) auto minmax(28px, auto);
    justify-content: start;
    column-gap: 5px;
    padding: 0 6px 3px 26px;
    font-size: var(--nv-t-micro);
    line-height: 15px;
    font-variant-numeric: tabular-nums;
  }
  .stk__dvk { color: var(--nv-fg-3); }
  .stk__dvv { color: var(--nv-fg); text-align: right; white-space: nowrap; margin-right: 8px; }
  .stk__nodv { margin: 0 0 4px; color: var(--nv-fg-2); line-height: 1.35; }
  .stk__alldv { margin-left: auto; color: var(--nv-fg-2); }
  .stk__alldv b { color: var(--nv-fg); }
  .stk__drop { padding: 0 6px 3px 26px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); line-height: 14px; }
  .stk__drop--feeds { color: var(--nv-fg-2); }

  .stk__first { display: flex; align-items: baseline; gap: 8px; padding-left: 1px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); line-height: 14px; }

  .stk__un {
    margin-top: 8px;
    border-top: 1px solid var(--nv-rule);
    outline: 1px solid transparent;
    outline-offset: -1px;
  }
  .stk__unhead { padding: 0 6px; color: var(--nv-fg-2); line-height: var(--nv-row); }
  .stk__unnote { margin-left: 6px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }

  .stk__loose { margin: 8px 0 0; color: var(--nv-fg-2); line-height: 1.4; }
  .stk__refusal { display: flex; align-items: flex-start; gap: 8px; margin-top: 8px; padding-top: 6px; border-top: 1px solid var(--nv-rule); }
  .stk__refusal :global(.rf) { flex: 1 1 auto; min-width: 0; }
</style>
