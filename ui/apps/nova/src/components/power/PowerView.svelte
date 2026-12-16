<script lang="ts">
  // Power tree: Generation / Consumption / Storage as labelled groups,
  // each with totals on the right. Solar collapses into its own
  // sub-group inside Generation when more than one panel is present.
  // Storage shows an aggregate gauge between its header and its
  // children, and per-battery rows go double-height so the per-cell
  // gauge gets full row width.
  //
  // The view draws a `PowerModel` (power-model.ts) and knows nothing of
  // where it came from: PowerViewLegacy builds it from the old mod's
  // per-part topics, PowerViewServer from nova-server's VESSEL_POWER. A
  // click on a chip hands its command back through `oncommand`.
  //
  // Expand/collapse state is in-memory: it resets when the panel is
  // remounted (vessel switch, hud reload).

  import { useStageOps } from '@dragonglass/telemetry/svelte';
  import { onDestroy } from 'svelte';
  import ComponentIcon from '../ComponentIcon.svelte';
  import SegmentGauge from '../SegmentGauge.svelte';
  import Chip from '../common/Chip.svelte';
  import Subheading from '../common/Subheading.svelte';
  import { siPrefix, fmtMag } from '../../util/units';
  import type { GenRow, LoadRow, PowerCommand, PowerControl, PowerModel } from './power-model';

  interface Props {
    model: PowerModel;
    oncommand?: (command: PowerCommand) => void;
    /** The last command not carried out, in the server's words. */
    refusal?: { message: string; dismiss: () => void };
    /** The figures are from a lost connection and are not advancing. */
    stale?: boolean;
  }
  let { model, oncommand, refusal, stale = false }: Props = $props();
  const isEditor = $derived(model.editor);

  // Anything magnitudinally below this is "zero" for color purposes.
  // Same threshold fmtRate uses to floor display to "0.00" so the
  // color and the digits agree.
  const RATE_EPSILON = 0.005;
  const isZero = (v: number): boolean => Math.abs(v) < RATE_EPSILON;

  // The SOLAR sub-group inside Generation is the only interior fold.
  let solarOpen = $state(true);
  function toggleSolar(): void {
    solarOpen = !solarOpen;
  }

  // Per-row expansion in the consumption section. Wheel rows expand
  // into Torque + Buffer sub-detail; other rows aren't expandable.
  let expandedRow = $state<Record<string, boolean>>({});
  function toggleRow(key: string): void {
    expandedRow[key] = !(expandedRow[key] ?? false);
  }
  function isRowExpanded(key: string): boolean {
    return expandedRow[key] ?? false;
  }

  const genFmt = $derived(fmtRate(model.generation?.total ?? 0));
  const consumeFmt = $derived(fmtRate(model.consumption?.total ?? 0));
  const storedFmt = $derived(fmtCapPair(model.storage?.stored ?? 0, model.storage?.capacity ?? 0));
  const netStorageFmt = $derived(fmtRate(model.storage?.rate ?? 0));

  // Unsigned flow-rate readout. Direction is conveyed by colour and, in
  // flight, an arrow (specs/ui-design.md §2): green ▲ for what supplies or
  // charges, sky blue ▼ for what draws or drains.
  function fmtRate(value: number): { mag: string; unit: string } {
    const abs = Math.abs(value);
    const p = siPrefix(abs);
    return { mag: fmtMag(abs / p.div), unit: p.letter + 'W' };
  }

  // Pair scaling for current/max: both share the prefix selected from
  // the larger absolute value ("0.00/1.50 kW" rather than "0 W/1.50 kW").
  function fmtRatePair(current: number, max: number): { cMag: string; mMag: string; unit: string } {
    const p = siPrefix(Math.max(Math.abs(current), Math.abs(max)));
    return { cMag: fmtMag(current / p.div), mMag: fmtMag(max / p.div), unit: p.letter + 'W' };
  }

  // Stored / capacity pair, in SI-prefixed Joules, on one prefix.
  function fmtCapPair(stored: number, capacity: number): { sMag: string; cMag: string; unit: string } {
    const p = siPrefix(Math.max(Math.abs(stored), Math.abs(capacity)));
    return { sMag: fmtMag(stored / p.div), cMag: fmtMag(capacity / p.div), unit: p.letter + 'J' };
  }

  // Single capacity readout (the editor's storage rows).
  function fmtCap(capacity: number): { mag: string; unit: string } {
    const abs = Math.abs(capacity);
    const p = siPrefix(abs);
    return { mag: fmtMag(abs / p.div), unit: p.letter + 'J' };
  }

  function batteryFraction(stored: number, capacity: number): number {
    return capacity > 0 ? stored / capacity : 0;
  }

  // Hover highlight — reuses Dragonglass's StageTopic.setHighlightParts
  // so the 3-D part lights up in-game when the cursor lands on its row.
  // Clear on leave and on unmount so the highlight doesn't ghost on.
  const stageOps = useStageOps();
  function highlightOn(ids: readonly string[]): void {
    stageOps.setHighlightParts(ids);
  }
  function highlightOff(): void {
    stageOps.setHighlightParts([]);
  }
  onDestroy(() => stageOps.setHighlightParts([]));

  function send(c: PowerControl): void {
    if (c.pending) return;
    oncommand?.(c.command);
  }

  // The class heading goes before the first load of each class.
  function opensClass(rows: LoadRow[], i: number): 'first' | 'after' | undefined {
    const s = rows[i].served;
    return s && (i === 0 || rows[i - 1].served !== s) ? s : undefined;
  }
</script>

{#snippet chev(open: boolean)}
  <svg class="pwr__chev" class:pwr__chev--open={open}
       viewBox="0 0 8 8" aria-hidden="true">
    <path d="M2.2 1.4 L5.8 4 L2.2 6.6" fill="none" stroke="currentColor"
          stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" />
  </svg>
{/snippet}

<!-- A chip on a row. While its command is on its way it is dashed and
     takes no click; a deploy chip then reads "···" in the colour of the
     state it is leaving. Click stops propagation so the row's
     hover-highlight handlers stay coherent. -->
{#snippet control(c: PowerControl)}
  {#if c.pending && c.kind === 'action'}
    <Chip
      kind="action"
      intent={c.intent === 'ok' ? 'idle' : 'ok'}
      pending
      label="···"
      minWidth={c.minWidth}
      aria-label="Solar panel moving"
    />
  {:else}
    <Chip
      kind={c.kind}
      intent={c.intent}
      pressed={c.pressed ?? false}
      pending={c.pending}
      label={c.label}
      minWidth={c.minWidth}
      aria-label={c.aria}
      title={c.title}
      onclick={(e) => { e.stopPropagation(); send(c); }}
    />
  {/if}
{/snippet}

<!-- The rate cell of a generation row: current/max in flight, one
     figure in the editor or where there is no max. -->
{#snippet genRate(r: GenRow)}
  {@const sp = fmtRatePair(r.current, r.max ?? r.current)}
  <span class="pwr__row-rate"
        class:pwr__row-rate--zero={isZero(r.current)}>
    {#if r.max === undefined}
      {sp.cMag}<em>{sp.unit}</em>
    {:else}
      <span class="pwr__row-rate-cur">{sp.cMag}</span><span
        class="pwr__row-rate-max">/{sp.mMag}</span><em>{sp.unit}</em>
    {/if}
  </span>
{/snippet}

<!-- A generation row. Flat when it has nothing to say under it; a
     two-line stack when it has a gauge (an RTG's output against new, a
     fuel cell's manifold, a moving panel's position) or a detail. -->
{#snippet genRowMarkup(r: GenRow, nested: boolean)}
  {#if r.level || r.detail}
    {@const dr = fmtRate(r.decline ?? 0)}
    <li class="pwr__row pwr__row--storage"
        class:pwr__row--rtg={r.kind === 'rtg'}
        class:pwr__row--fuel-cell={r.kind === 'fuelCell'}
        class:pwr__row--nested={nested}
        class:pwr__row--closed={r.closed}
        onmouseenter={() => highlightOn(r.partIds)}
        onmouseleave={highlightOff}>
      <span class="pwr__row-icon">
        <ComponentIcon kind={r.kind} />
      </span>
      <div class="pwr__row-stack">
        <div class="pwr__row-line">
          <span class="pwr__row-name">{r.title}</span>
          {#if r.tag}
            <span class="pwr__fc-tag"
                  class:pwr__fc-tag--on={r.tag.on}
                  class:pwr__fc-tag--off={!r.tag.on}
                  title={r.tag.title}>
              {r.tag.label}
            </span>
          {/if}
          {#if r.state}<span class="pwr__row-state">{r.state}</span>{/if}
          {#if r.control}{@render control(r.control)}{/if}
          {@render genRate(r)}
        </div>
        {#if r.level}
          <div class="pwr__row-line pwr__row-line--gauge" title={r.level.title}>
            <span class="pwr__fc-gauge"
                  class:pwr__fc-gauge--refilling={r.level.refilling}>
              <SegmentGauge fraction={r.level.fraction} />
            </span>
            {#if r.level.text}<span class="pwr__level-text">{r.level.text}</span>{/if}
            {#if r.decline !== undefined}
              <span class="pwr__rtg-decline"
                    title="Predicted output loss over the next Kerbin year">
                ↓ {dr.mag}<em>{dr.unit}/Ky</em>
              </span>
            {/if}
            {#if r.level.eta}<span class="pwr__level-eta">{r.level.eta}</span>{/if}
          </div>
        {/if}
        {#if r.detail}
          <div class="pwr__row-line pwr__row-line--secondary">
            <span class="pwr__cooler-meta pwr__row-detail">{r.detail}</span>
          </div>
        {/if}
      </div>
    </li>
  {:else}
    <li class="pwr__row"
        class:pwr__row--nested={nested}
        class:pwr__row--closed={r.closed}
        onmouseenter={() => highlightOn(r.partIds)}
        onmouseleave={highlightOff}>
      <span class="pwr__row-icon">
        <ComponentIcon kind={r.kind} />
      </span>
      <span class="pwr__row-name">{r.title}</span>
      {#if r.state}<span class="pwr__row-state">{r.state}</span>{/if}
      {#if r.control}{@render control(r.control)}{/if}
      {@render genRate(r)}
    </li>
  {/if}
{/snippet}

<!-- Reaction-wheel row. The collapsed head shows the bus-facing draw
     (refill device's actual delivery). Expanding splits the wheel's
     energy balance into two sub-lines:
       Torque  — instantaneous W into the motor (buffer + bus).
       Buffer  — signed W in/out of the energy buffer (= busRate −
                 motorRate), with the fill gauge.
     `motorRate + bufferRate = busRate` always holds. -->
{#snippet wheelRow(row: LoadRow, w: NonNullable<LoadRow['wheel']>)}
  {@const isOpen = isRowExpanded(row.key)}
  {@const busFmt = fmtRate(row.rate)}
  {@const motorFmt = fmtRate(w.motorRate)}
  {@const bufferFmt = fmtRate(w.bufferRate)}
  <li class="pwr__row pwr__row--wheel"
      class:pwr__row--wheel-open={isOpen}
      onmouseenter={() => highlightOn(row.partIds)}
      onmouseleave={highlightOff}>
    <button type="button" class="pwr__wheel-head"
            aria-expanded={isOpen}
            onclick={() => toggleRow(row.key)}>
      {@render chev(isOpen)}
      <span class="pwr__row-icon">
        <ComponentIcon kind="wheel" />
      </span>
      <span class="pwr__row-name">{row.title}</span>
      <span class="pwr__row-rate"
            class:pwr__row-rate--neg={!isZero(row.rate)}
            class:pwr__row-rate--zero={isZero(row.rate)}>
        {busFmt.mag}<em>{busFmt.unit}</em>
      </span>
    </button>
    {#if isOpen}
      <div class="pwr__wheel-detail">
        <div class="pwr__wheel-detail-line">
          <span class="pwr__wheel-detail-label">Torque</span>
          <span class="pwr__row-rate"
                class:pwr__row-rate--neg={!isZero(w.motorRate)}
                class:pwr__row-rate--zero={isZero(w.motorRate)}>
            {motorFmt.mag}<em>{motorFmt.unit}</em>
          </span>
        </div>
        <div class="pwr__wheel-detail-line pwr__wheel-detail-line--gauge"
             class:pwr__wheel-gauge--refilling={w.refilling}
             title={w.refilling
               ? 'Buffer refilling from bus'
               : 'Buffer (drains during use, refills below 10%)'}>
          <SegmentGauge fraction={w.bufferFraction} />
          <span class="pwr__row-rate"
                class:pwr__row-rate--neg={w.bufferRate > RATE_EPSILON}
                class:pwr__row-rate--zero={isZero(w.bufferRate)}>
            {bufferFmt.mag}<em>{bufferFmt.unit}</em>
          </span>
        </div>
      </div>
    {/if}
  </li>
{/snippet}

<!-- A load with a line under it: a cryocooler (its stage chip, heat and
     boil-off), or a load the bus cannot serve in full. -->
{#snippet stackedLoad(row: LoadRow)}
  {@const r = fmtRate(row.rate)}
  <li class="pwr__row pwr__row--storage"
      class:pwr__row--cooler={row.kind === 'cooler'}
      class:pwr__row--closed={row.closed}
      onmouseenter={() => highlightOn(row.partIds)}
      onmouseleave={highlightOff}>
    <span class="pwr__row-icon">
      <ComponentIcon kind={row.icon} />
    </span>
    <div class="pwr__row-stack">
      <div class="pwr__row-line">
        <span class="pwr__row-name">
          {row.title}{#if row.subname}<em class="pwr__row-subname"
            style:color={row.subname.color}> · {row.subname.text}</em>{/if}
        </span>
        {#if row.control}{@render control(row.control)}{/if}
        <span class="pwr__row-rate pwr__row-rate--col"
              class:pwr__row-rate--neg={!isZero(row.rate)}
              class:pwr__row-rate--zero={isZero(row.rate)}
              title={row.rateTitle}>
          {r.mag}<em>{r.unit}</em>
        </span>
      </div>
      <div class="pwr__row-line pwr__row-line--secondary">
        <span class="pwr__cooler-meta" class:pwr__row-detail={row.kind !== 'cooler'}>{row.detail}</span>
      </div>
    </div>
  </li>
{/snippet}

<!-- A flat load row: avionics, a light, a radiator pump, an ion engine
     (with its trip chip), the landing legs as one row (with how many
     move), a probe (with its stored-commands gauge inline). -->
{#snippet flatLoad(row: LoadRow)}
  {@const r = fmtRate(row.rate)}
  <li class="pwr__row"
      class:pwr__row--ion={row.kind === 'ion'}
      class:pwr__row--tripped={!!row.trip}
      onmouseenter={() => highlightOn(row.partIds)}
      onmouseleave={highlightOff}>
    <span class="pwr__row-chev-spacer" aria-hidden="true"></span>
    <span class="pwr__row-icon">
      <ComponentIcon kind={row.icon} />
    </span>
    <span class="pwr__row-name">
      {row.title}{#if row.subname}<em class="pwr__row-subname"
        style:color={row.subname.color}> · {row.subname.text}</em>{/if}
    </span>
    {#if row.gauge}
      <span class="pwr__cmd-gauge" title={row.gauge.title}>
        <SegmentGauge fraction={row.gauge.fraction} segments={row.gauge.segments} />
      </span>
    {/if}
    {#if row.trip}
      <span class="pwr__ion-trip" title={row.trip.title}>{row.trip.label}</span>
    {/if}
    {#if row.legs && row.legs.moving > 0}
      <span class="pwr__leg-moving"
            title={`${row.legs.moving} of ${row.legs.count} legs in motion`}>
        {row.legs.moving}/{row.legs.count} ▸
      </span>
    {/if}
    {#if row.control}{@render control(row.control)}{/if}
    <span class="pwr__row-rate"
          class:pwr__row-rate--neg={!isZero(row.rate)}
          class:pwr__row-rate--zero={isZero(row.rate)}
          title={row.rateTitle}>
      {r.mag}<em>{r.unit}</em>
    </span>
  </li>
{/snippet}

<section class="pwr" class:pwr--stale={stale} class:pwr--flight={!isEditor}>
  <!-- Generation -------------------------------------------------- -->
  {#if model.generation}
  {@const gen = model.generation}
  <Subheading title="GENERATION">
    {#snippet summary()}
      <span class="pwr__total"
            class:pwr__total--zero={gen.total <= 0}
            class:pwr__total--hot={gen.total > 0}>
        {genFmt.mag}<em>{genFmt.unit}</em>
      </span>
    {/snippet}
        <ul class="pwr__rows">
          {#if gen.solar}
            {@const g = gen.solar}
            {@const sp = fmtRatePair(g.current, g.max ?? g.current)}
            <li class="pwr__subgroup">
              <div class="pwr__subgroup-head-wrap"
                   onmouseenter={() => highlightOn(g.partIds)}
                   onmouseleave={highlightOff}
                   role="presentation">
                <button type="button" class="pwr__subgroup-head"
                        aria-expanded={solarOpen}
                        onclick={toggleSolar}>
                  {@render chev(solarOpen)}
                  <span class="pwr__row-icon pwr__row-icon--accent">
                    <ComponentIcon kind="solar" />
                  </span>
                  <span class="pwr__subgroup-title">
                    SOLAR <em>· {g.count}</em>
                  </span>
                  <span class="pwr__row-rate"
                        class:pwr__row-rate--zero={isZero(g.current)}>
                    {#if g.max === undefined}
                      {sp.cMag}<em>{sp.unit}</em>
                    {:else}
                      <span class="pwr__row-rate-cur">{sp.cMag}</span><span
                        class="pwr__row-rate-max">/{sp.mMag}</span><em>{sp.unit}</em>
                    {/if}
                  </span>
                </button>
                {#if g.control}{@render control(g.control)}{/if}
              </div>
              {#if solarOpen}
                <ul class="pwr__rows pwr__rows--nested">
                  {#each g.rows as r (r.key)}
                    {@render genRowMarkup(r, true)}
                  {/each}
                </ul>
              {/if}
            </li>
          {/if}
          {#each gen.rows as r (r.key)}
            {@render genRowMarkup(r, false)}
          {/each}
        </ul>
  </Subheading>
  {/if}

  <!-- Consumption ------------------------------------------------- -->
  {#if model.consumption}
  {@const con = model.consumption}
  <Subheading title="CONSUMPTION">
    {#snippet summary()}
      <span class="pwr__total"
            class:pwr__total--zero={con.total <= 0}
            class:pwr__total--neg={con.total > 0}>
        {consumeFmt.mag}<em>{consumeFmt.unit}</em>
      </span>
    {/snippet}
        <ul class="pwr__rows">
          {#each con.rows as row, i (row.key)}
            {@const opens = opensClass(con.rows, i)}
            {#if opens}
              <li class="pwr__class">Served {opens}</li>
            {/if}
            {#if !isEditor && row.wheel}
              {@render wheelRow(row, row.wheel)}
            {:else if row.detail}
              {@render stackedLoad(row)}
            {:else}
              {@render flatLoad(row)}
            {/if}
          {/each}
        </ul>
        {#each con.facts as f (f.label)}
          {@const q = fmtRate(f.watts)}
          <div class="pwr__fact"><span>{f.label}</span><span class="pwr__fact-value">{#if f.text}{f.text}{:else}{q.mag}<em>{q.unit}</em>{/if}</span></div>
        {/each}
  </Subheading>
  {/if}

  <!-- Storage ----------------------------------------------------- -->
  <!-- In the editor the section is "what storage exists": no gauge, no
       per-row stored / capacity / rate. Batteries launch full and no
       solver runs, so a quantitative readout would be redundant or
       zero. The header still says the vessel-wide capacity. -->
  {#if model.storage}
  {@const st = model.storage}
  <Subheading title="STORAGE">
    {#snippet summary()}
      {#if isEditor}
        <span class="pwr__total"
              class:pwr__total--zero={st.capacity <= 0}
              class:pwr__total--hot={st.capacity > 0}>
          {storedFmt.cMag}<em>{storedFmt.unit}</em>
        </span>
      {:else}
        <span class="pwr__total pwr__total--stored"
              class:pwr__total--zero={st.capacity <= 0}
              class:pwr__total--caution={st.alarms.some((a) => a.severity === 'caution')}
              class:pwr__total--warning={st.alarms.some((a) => a.severity === 'warning')}>
          <b>{storedFmt.sMag}</b>/{storedFmt.cMag}<em>{storedFmt.unit}</em>
        </span>
        <span class="pwr__row-rate pwr__net"
              class:pwr__row-rate--neg={st.rate < -RATE_EPSILON}
              class:pwr__row-rate--zero={isZero(st.rate)}
              title={st.rate < -RATE_EPSILON ? 'Draining' : st.rate > RATE_EPSILON ? 'Charging' : 'Holding'}>
          {netStorageFmt.mag}<em>{netStorageFmt.unit}</em>
        </span>
      {/if}
    {/snippet}
    <!-- Aggregate gauge — vessel-wide power-health line. -->
    {#if !isEditor}
      <div class="pwr__store-gauge">
        <SegmentGauge fraction={batteryFraction(st.stored, st.capacity)} />
      </div>
      {#each st.alarms as a (a.text)}
        <div class="pwr__alarm pwr__alarm--{a.severity}" role="status">{a.text}</div>
      {/each}
      <!-- How long is the headline of an alarm, not a footnote to it. -->
      {#if st.eta}
        {@const [what, ...when] = st.eta.split(' in ')}
        <div class="pwr__store-eta" class:pwr__store-eta--alarm={st.alarms.length > 0}
             class:pwr__store-eta--warning={st.alarms.some((a) => a.severity === 'warning')}>
          <span>{what} in</span>{" "}<span class="pwr__store-eta-time">{when.join(' in ')}</span>
        </div>
      {/if}
    {/if}
      {#if isEditor}
        <ul class="pwr__rows">
          {#each st.batteries as b (b.key)}
            {@const cf = fmtCap(b.capacity)}
            <li class="pwr__row"
                onmouseenter={() => highlightOn(b.partIds)}
                onmouseleave={highlightOff}>
              <span class="pwr__row-chev-spacer" aria-hidden="true"></span>
              <span class="pwr__row-icon">
                <ComponentIcon kind="battery" />
              </span>
              <span class="pwr__row-name">{b.title}</span>
              <span class="pwr__row-rate"
                    class:pwr__row-rate--zero={b.capacity <= 0}>
                {cf.mag}<em>{cf.unit}</em>
              </span>
            </li>
          {/each}
        </ul>
      {:else}
        <ul class="pwr__rows">
          {#each st.batteries as b (b.key)}
            {@const cp = fmtCapPair(b.stored, b.capacity)}
            {@const rp = fmtRate(b.rate)}
            <li class="pwr__row pwr__row--storage"
                class:pwr__row--caution={b.severity === 'caution'}
                class:pwr__row--warning={b.severity === 'warning'}
                onmouseenter={() => highlightOn(b.partIds)}
                onmouseleave={highlightOff}>
              <span class="pwr__row-icon">
                <ComponentIcon kind="battery" />
              </span>
              <div class="pwr__row-stack">
                <div class="pwr__row-line">
                  <span class="pwr__row-name">{b.title}</span>
                  <span class="pwr__row-rate pwr__row-rate--figures">
                    <span class="pwr__row-rate-stored">{cp.sMag}</span>
                    <span class="pwr__row-rate-cap">/{cp.cMag} {cp.unit}</span>
                    <span class="pwr__row-rate-sep">·</span><span class="pwr__row-rate-net"
                          class:pwr__row-rate-net--charging={b.rate > RATE_EPSILON}
                          class:pwr__row-rate-net--zero={isZero(b.rate)}>{rp.mag} {rp.unit}</span>
                  </span>
                </div>
                <div class="pwr__row-line pwr__row-line--gauge">
                  <SegmentGauge fraction={batteryFraction(b.stored, b.capacity)} />
                </div>
              </div>
            </li>
          {/each}
        </ul>
      {/if}
      {#each st.facts as f (f.label)}
        {@const q = fmtRate(f.watts)}
        <div class="pwr__fact"><span>{f.label}</span><span class="pwr__fact-value">{#if f.text}{f.text}{:else}{q.mag}<em>{q.unit}</em>{/if}</span></div>
      {/each}
  </Subheading>
  {/if}

  {#if refusal}
    <div class="pwr__refusal" role="alert">
      <span class="pwr__refusal-text">{refusal.message}</span>
      <Chip kind="action" intent="idle" label="DISMISS" aria-label="Dismiss" title="Dismiss" onclick={() => refusal.dismiss()} />
    </div>
  {/if}
</section>

<style>
  .pwr {
    display: flex;
    flex-direction: column;
    gap: 0;
  }
  /* As the Tanks section marks figures from a lost connection. */
  .pwr--stale { opacity: 0.55; }

  /* Sibling Subheadings inside Power get a touch of breathing room so
     GEN / CONSUME / STORE read as three labelled groups rather than
     one continuous list. :global() because .sh is rendered by the
     Subheading component and carries its own scope hash. */
  .pwr :global(.sh ~ .sh) {
    margin-top: 10px;
  }

  /* Mechanical chevron — used by the SOLAR subgroup and the per-row
     wheel head. The interior section labels (GEN/CONSUME/STORE) are
     flat Subheadings now and don't carry a chev. */
  .pwr__chev {
    flex: 0 0 8px;
    width: 8px;
    height: 8px;
    color: var(--fg-mute);
    transition:
      transform 280ms cubic-bezier(0.16, 1, 0.3, 1),
      color 220ms cubic-bezier(0.4, 0, 0.2, 1),
      filter 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .pwr__chev--open {
    transform: rotate(90deg);
  }
  .pwr__subgroup-head:hover .pwr__chev {
    color: var(--accent);
    filter: drop-shadow(0 0 3px var(--accent-glow));
  }
  .pwr__subgroup-head:hover .pwr__chev--open {
    transform: rotate(90deg) scale(1.18);
  }
  .pwr__subgroup-head:hover .pwr__chev:not(.pwr__chev--open) {
    transform: scale(1.18);
  }

  /* Storage aggregate gauge — slipped between the Subheading row and
     the per-battery list. Vessel-wide power-health at a glance. */
  .pwr__store-gauge {
    margin: 2px 0 6px;
    padding: 0 2px;
  }
  .pwr__store-gauge :global(.sg) {
    height: 12px;
  }

  .pwr__total {
    flex: 0 0 auto;
    font-size: 11px;
    color: var(--accent);
    font-variant-numeric: tabular-nums;
    transition: color 220ms cubic-bezier(0.4, 0, 0.2, 1),
                text-shadow 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .pwr__total--hot {
    color: var(--accent-soft);
    text-shadow: 0 0 6px var(--accent-glow);
  }
  .pwr__total--neg {
    color: var(--flow-out);
    text-shadow: 0 0 6px var(--flow-out-glow);
  }
  .pwr__total--stored { color: var(--fg); text-shadow: none; }
  .pwr__total--stored b { font-weight: inherit; }
  .pwr__total--caution b { color: var(--warn); }
  .pwr__total--warning b { color: var(--alert); }
  .pwr__net { margin-left: 8px; }
  .pwr__total--zero {
    color: var(--fg-dim);
    text-shadow: none;
  }
  .pwr__total em {
    font-style: normal;
    font-size: 9px;
    color: var(--fg-dim);
    margin-left: 3px;
    letter-spacing: 0.14em;
    text-shadow: none;
  }

  .pwr__rows {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
  }
  .pwr__row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 6px;
    margin: 0 -6px;
    position: relative;
    border-bottom: 1px solid rgba(26, 35, 53, 0.55);
    transition: background 200ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .pwr__row:last-child {
    border-bottom: 0;
  }
  /* Row-level hover: a faint accent wash, plus a leading 2px accent
     bar that grows in. The bar uses a transform-origin top so it
     wipes downward — small detail but it gives each hover a sense
     of direction rather than just "fade in". */
  .pwr__row::before {
    content: '';
    position: absolute;
    left: 0;
    top: 2px;
    bottom: 2px;
    width: 2px;
    background: var(--accent);
    opacity: 0;
    transform: scaleY(0);
    transform-origin: top;
    transition:
      opacity 220ms cubic-bezier(0.4, 0, 0.2, 1),
      transform 280ms cubic-bezier(0.16, 1, 0.3, 1);
  }
  .pwr__row:hover {
    background: rgba(126, 245, 184, 0.04);
  }
  .pwr__row:hover::before {
    opacity: 0.7;
    transform: scaleY(1);
  }

  .pwr__row-icon {
    flex: 0 0 12px;
    display: inline-flex;
    align-items: center;
    color: var(--fg-mute);
    transition: color 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .pwr__row-icon--accent {
    color: var(--accent);
  }
  .pwr__row:hover .pwr__row-icon:not(.pwr__row-icon--accent) {
    color: var(--fg-dim);
  }
  .pwr__row-name {
    flex: 1 1 auto;
    min-width: 0;
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pwr__row-rate {
    flex: 0 0 auto;
    color: var(--flow-in);
    font-family: var(--font-mono);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }
  .pwr__row-rate--neg {
    color: var(--flow-out);
  }
  /* In flight a rate says its direction twice: colour and an arrow. */
  .pwr--flight .pwr__row-rate:not(.pwr__row-rate--zero):not(.pwr__row-rate--figures)::before,
  .pwr--flight .pwr__row-rate-net:not(.pwr__row-rate-net--zero)::before {
    content: '▲';
    font-size: 0.7em;
    margin-right: 3px;
    position: relative;
    top: -1px;
  }
  .pwr--flight .pwr__row-rate--neg::before,
  .pwr--flight .pwr__row-rate-net:not(.pwr__row-rate-net--charging)::before { content: '▼' !important; }

  /* Zero rates render in the same dim tone we use for secondary
     metadata — readable, but visibly "off" against the active green
     and warn-orange siblings. */
  .pwr__row-rate--zero {
    color: var(--fg-dim);
  }
  .pwr__row-rate em {
    font-style: normal;
    font-size: 8px;
    color: var(--fg-dim);
    margin-left: 3px;
    letter-spacing: 0.14em;
  }

  /* Storage row rate is composed of three semantically different
     atoms — stored value (primary), capacity divisor (secondary), net
     rate (signed). Splitting them lets each carry its own colour
     instead of inheriting a single tint that misrepresents one of the
     three. The capacity divisor stays at the primary font size — the
     previous `<em>` rendering at 8 px was unreadable next to the
     11 px stored value. */
  .pwr__row-rate-stored {
    color: var(--fg);
  }
  .pwr__row--caution .pwr__row-rate-stored { color: var(--warn); }
  .pwr__row--warning .pwr__row-rate-stored { color: var(--alert); }
  .pwr__row-rate-cap {
    color: var(--fg-dim);
  }
  /* Solar current/max — same primary/secondary split as stored/cap, so
     a panel reading "0.50/1.20 kW" reads the same way a battery reads
     "0.50/1.20 kJ". Current is the live LP-throttled rate; max is the
     orientation-optimal rate the panel could deliver if asked. */
  .pwr__row-rate-cur {
    color: var(--flow-in);
  }
  .pwr__row-rate--zero .pwr__row-rate-cur { color: inherit; }
  .pwr__row-rate-max {
    color: var(--fg-dim);
  }
  .pwr__row-rate-sep {
    color: var(--fg-dim);
    margin: 0 4px 0 6px;
    letter-spacing: 0;
  }
  /* Battery net rate. Default tint (accent / green) is the
     "providing" state — battery draining onto the bus. The `--neg`
     variant flips to warn (amber) for the "consuming" state — battery
     charging from the bus. Mirrors the system-wide rate-colour
     convention: green out, amber in. */
  .pwr__row-rate-net {
    color: var(--flow-out);
  }
  .pwr__row-rate-net--charging {
    color: var(--flow-in);
  }
  .pwr__row-rate-net--zero {
    color: var(--fg-dim);
  }

  /* Storage rows: double-height so the gauge gets the full row width
     instead of being squeezed beside the name. Icon stays top-aligned
     with the title line. */
  .pwr__row--storage {
    align-items: flex-start;
    padding: 6px 6px;
  }
  .pwr__row--storage .pwr__row-icon {
    margin-top: 1px;
  }
  .pwr__row-stack {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .pwr__row-line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    min-width: 0;
  }
  .pwr__row-line--gauge {
    /* Gauge fills the line; SegmentGauge is `width: 100%` so it
       stretches to whatever space the stack column gives it. */
    padding: 0 1px;
  }

  /* Fuel cell rows: borrow the storage row's double-height layout
     (icon left, two-line stack right), but render two manifold gauges
     side-by-side on the second line. The H/O letter tabs ahead of
     each gauge keep the LH₂ vs LOx assignment legible without forcing
     a wider label column. */
  .pwr__row--fuel-cell .pwr__row-name {
    flex: 1 1 auto;
    min-width: 0;
  }
  .pwr__fc-tag {
    flex: 0 0 auto;
    padding: 0 5px;
    margin: 0 4px 0 0;
    border: 1px solid var(--accent-dim);
    color: var(--accent);
    font-family: var(--font-display);
    font-size: 8px;
    line-height: 11px;
    letter-spacing: 0.16em;
    border-radius: 1px;
    user-select: none;
  }
  /* OFF reads as standby — same dim-grey rhythm we use for zero rates,
     so the row visually quiets down when the cell isn't producing. */
  .pwr__fc-tag--off {
    color: var(--fg-dim);
    border-color: var(--line);
  }
  /* Single mix-manifold gauge spans the full row width. */
  .pwr__fc-gauge {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
    min-width: 0;
  }
  .pwr__fc-gauge :global(.sg) {
    flex: 1 1 auto;
  }
  /* While refill is filling the manifold, brighten the gauge with a
     soft accent glow — the gauge fill already encodes fraction; the
     glow is the "actively refilling from main tanks" cue. */
  .pwr__fc-gauge--refilling :global(.sg) {
    filter: drop-shadow(0 0 2px var(--accent-glow));
  }

  /* RTG row: gauge on line 2 shares space with a small forward-looking
     decline label. Gauge gets the elastic share; the decline is fixed-
     width so it doesn't compress at narrow panel widths. */
  .pwr__row--rtg .pwr__row-line--gauge {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .pwr__row--rtg .pwr__row-line--gauge :global(.sg) {
    flex: 1 1 auto;
  }
  .pwr__rtg-decline {
    flex: 0 0 auto;
    color: var(--fg-dim);
    font-size: 9px;
    line-height: 11px;
    letter-spacing: 0.04em;
    white-space: nowrap;
  }

  /* Empty leading slot used by flat consumer rows so their icons sit
     in the same horizontal column as the wheel-head chevron's icon
     (chev-width + flex gap). Without this the same-row alignment
     drifts visibly when a wheel and a command row sit adjacent. */
  .pwr__row-chev-spacer {
    flex: 0 0 8px;
    width: 8px;
  }

  /* Reaction-wheel row. The head is a button that takes the standard
     row layout (chevron + icon + title + rate); the detail block sits
     below it as a stack of small label/value lines, indented under
     the icon. When closed the detail is unrendered, so the row reads
     identically to a flat consumer row but with a leading chevron. */
  .pwr__row--wheel {
    flex-direction: column;
    align-items: stretch;
    padding: 0;
  }
  .pwr__row--wheel-open {
    padding-bottom: 6px;
  }
  /* Head row inherits the per-row hover/highlight rhythm by reusing
     the standard row paddings. The button is a transparent shell —
     all visual state comes from .pwr__row up top. */
  .pwr__wheel-head {
    appearance: none;
    background: transparent;
    border: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    width: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
    margin: 0;
  }
  .pwr__wheel-head:focus-visible {
    outline: none;
  }
  /* The detail block: indented under the icon column, separated from
     the head by a faint divider that brightens on row hover. The
     label/value rhythm matches the head row's mono font + tabular
     numerals so columns line up vertically. */
  .pwr__wheel-detail {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 2px 6px 0 30px;  /* 30px ≈ chev + icon + gap */
    margin-top: 2px;
    border-top: 1px solid rgba(126, 245, 184, 0.06);
  }
  .pwr__wheel-detail-line {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .pwr__wheel-detail-label {
    flex: 1 1 auto;
    color: var(--fg-dim);
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.04em;
  }
  /* Buffer gauge sub-row: gauge fills the slack, signed rate readout
     sits to the right. The gauge accent on `--refilling` matches the
     fuel-cell convention — soft glow rather than colour shift, since
     the readout's sign already signals direction. */
  .pwr__wheel-detail-line--gauge {
    gap: 8px;
  }
  .pwr__wheel-detail-line--gauge :global(.sg) {
    flex: 1 1 auto;
  }
  .pwr__wheel-gauge--refilling :global(.sg) {
    filter: drop-shadow(0 0 2px var(--accent-glow));
  }

  /* Solar sub-group: a soft header inside Generation, then panels
     listed beneath at the same row rhythm but indented to advertise
     the hierarchy. The L-bracket left-rule reinforces the tree
     metaphor without needing an explicit connector glyph. */
  .pwr__subgroup {
    list-style: none;
    margin: 0;
    padding: 0;
    border-bottom: 1px solid rgba(26, 35, 53, 0.55);
  }
  .pwr__subgroup-head {
    appearance: none;
    background: transparent;
    border: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
    width: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
    margin: 0 -6px;
    position: relative;
    transition: background 200ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .pwr__subgroup-head::before {
    content: '';
    position: absolute;
    left: 0;
    top: 3px;
    bottom: 3px;
    width: 2px;
    background: var(--accent);
    opacity: 0;
    transform: scaleY(0);
    transform-origin: top;
    transition:
      opacity 220ms cubic-bezier(0.4, 0, 0.2, 1),
      transform 280ms cubic-bezier(0.16, 1, 0.3, 1);
  }
  .pwr__subgroup-head:hover {
    background: rgba(126, 245, 184, 0.04);
  }
  .pwr__subgroup-head:hover::before {
    opacity: 1;
    transform: scaleY(1);
  }
  .pwr__subgroup-head:focus-visible {
    outline: none;
    background: rgba(126, 245, 184, 0.05);
  }
  /* SOLAR subgroup sits one register below the GENERATION Subheading
     (9.5px). 9px keeps it visibly subordinate without becoming
     unreadable — the chevron + leading icon are doing most of the
     hierarchy-carrying work, the size just confirms it. */
  .pwr__subgroup-title {
    flex: 1 1 auto;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.20em;
    color: var(--fg-dim);
    transition: color 220ms cubic-bezier(0.4, 0, 0.2, 1);
  }
  .pwr__subgroup-head:hover .pwr__subgroup-title {
    color: var(--accent);
  }
  .pwr__subgroup-title em {
    font-style: normal;
    color: var(--fg-dim);
    letter-spacing: 0.14em;
    margin-left: 3px;
  }
  .pwr__rows--nested {
    padding-left: 16px;
    border-left: 1px solid rgba(126, 245, 184, 0.10);
    margin: 0 0 2px 7px;
  }
  .pwr__row--nested {
    padding-left: 4px;
  }
  .pwr__row--nested .pwr__row-name {
    color: var(--fg-dim);
  }

  /* Landing-leg "in motion" badge. Sits between the row title and the
     rate column on the aggregated row when at least one leg is
     currently deploying/retracting. Borrows the warn palette so the
     badge reads as "this is briefly drawing significant power" — it
     fades back to invisible the moment all legs are stationary. */
  .pwr__leg-moving {
    color: var(--warn);
    font-size: 0.85em;
    letter-spacing: 0.04em;
    margin-left: auto;
    margin-right: 0.6em;
    opacity: 0.85;
  }

  /* Resource-code subname appended to a tank-cooler row title.
     The colour comes from the tank's per-resource tint (inline
     style:color); this rule only carries the typographic frame. */
  .pwr__row-subname {
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.18em;
    font-style: normal;
  }

  /* Rate cell when used in a cooler row — fixed minimum width and
     right-aligned so the button to its left lines up across rows
     regardless of digit count ("200 W" vs "1.5 kW"). */
  .pwr__row-rate--col {
    min-width: 56px;
    text-align: right;
  }

  /* Cooler secondary line — heat + boiloff readout. Use fg-dim so
     the numbers stay readable, not so dim they vanish into the
     panel background. */
  .pwr__cooler-meta {
    flex: 1 1 auto;
    color: var(--fg-dim);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  /* StoredCommands ledger gauge inside a probe row. Sized just narrow
     enough to live between the part name and the LOAD/rate cluster
     without forcing the row to grow vertically. */
  .pwr__cmd-gauge {
    flex: 0 0 auto;
    width: 56px;
    display: inline-flex;
    align-items: center;
  }

  /* Subgroup head wrapper — places the head button and the bulk
     deploy control on one row. The head fills available space; the
     bulk button sits trailing, full-width-aware via flex-basis auto. */
  .pwr__subgroup-head-wrap {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .pwr__subgroup-head-wrap .pwr__subgroup-head {
    flex: 1 1 auto;
    min-width: 0;
  }

  /* Closed solar panel row: dim the text/icon/rate per-element so
     the action button can stay at full strength (it's the only
     interactive surface in a non-functional row). The hover wash
     and indicator bar are still active, since the part is real
     and worth highlighting in the 3-D scene. */
  .pwr__row--closed .pwr__row-icon {
    color: var(--fg-mute);
  }
  .pwr__row--closed .pwr__row-name {
    color: var(--fg-dim);
    font-style: italic;
  }
  .pwr__row--closed .pwr__row-rate {
    color: var(--fg-dim);
  }
  .pwr__row--closed .pwr__row-rate em {
    color: var(--fg-mute);
  }

  /* Ion engine row — same flat-row shell as Command/Light, with two
     extra slots between the name and the rate: a TRIP·{reason} badge
     and a RESET button, both only present when the trip latch is set.
     The whole row tints `--alert` while tripped so the player's eye
     lands on it from across the panel. */
  .pwr__row--ion .pwr__row-icon {
    color: var(--accent);
  }
  .pwr__row--tripped {
    --row-trip-color: var(--alert);
  }
  .pwr__row--tripped .pwr__row-icon,
  .pwr__row--tripped .pwr__row-name {
    color: var(--row-trip-color);
  }
  .pwr__row--tripped .pwr__row-rate,
  .pwr__row--tripped .pwr__row-rate em {
    color: var(--fg-mute);
  }

  .pwr__ion-trip {
    flex: 0 0 auto;
    padding: 1px 5px;
    border: 1px solid var(--alert);
    color: var(--alert);
    background: rgba(60, 12, 12, 0.42);
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.18em;
    line-height: 1.3;
    animation: pwr-ion-pulse 1.4s ease-in-out infinite;
  }

  @keyframes pwr-ion-pulse {
    0%, 100% { opacity: 1; }
    50%      { opacity: 0.55; }
  }

  /* What the server says beyond the old rows, in the old row's type:
     a state word beside the name, a level's amount and time to its
     bound, the heading of each class of service, a fact line, the
     charge alarms and a refused command. */
  .pwr__row-state {
    flex: 0 0 auto;
    color: var(--fg-dim);
    font-size: 9px;
    letter-spacing: 0.04em;
    white-space: nowrap;
  }
  /* A detail under a row: quieter than the row, so it is not read as one. */
  .pwr__row-detail {
    font-size: 10px;
    white-space: normal;
  }
  .pwr__level-text,
  .pwr__level-eta {
    flex: 0 0 auto;
    color: var(--fg-dim);
    font-size: 9px;
    line-height: 11px;
    letter-spacing: 0.04em;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .pwr__class {
    list-style: none;
    padding: 5px 0 2px 0;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.18em;
    text-transform: uppercase;
    color: var(--fg-mute);
  }
  .pwr__fact,
  /* While an alarm is raised the time to empty is its headline. */
  .pwr__store-eta--alarm { align-items: baseline; color: var(--fg-dim); }
  .pwr__store-eta--alarm .pwr__store-eta-time { font-size: 15px; font-weight: 500; color: var(--warn); }
  .pwr__store-eta--warning .pwr__store-eta-time { color: var(--alert); }
  .pwr__store-eta {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    padding: 3px 0 0 0;
    color: var(--fg-dim);
    font-size: 10px;
    font-variant-numeric: tabular-nums;
  }
  .pwr__fact-value em {
    font-style: normal;
    color: var(--fg-mute);
    margin-left: 1px;
  }
  .pwr__alarm {
    padding: 3px 0 0 0;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.18em;
    text-transform: uppercase;
  }
  .pwr__alarm--caution {
    color: var(--warn);
  }
  .pwr__alarm--warning {
    color: var(--alert);
  }
  /* A battery whose own charge is low colours its figure, never its
     name (specs/ui-design.md §2): see .pwr__row-rate-stored. */
  .pwr__refusal {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
    padding: 4px 6px;
    border: 1px solid var(--warn);
    color: var(--warn);
    font-size: 10px;
  }
  .pwr__refusal-text {
    flex: 1 1 auto;
  }
</style>
