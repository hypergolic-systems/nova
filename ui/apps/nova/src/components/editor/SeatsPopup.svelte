<script lang="ts">
  // A crewed part's seats (crew seats design §2), opened from the part
  // menu ("Seats…") where the right-click was.
  //
  //   ◇ Mk1-3 Command Pod                          ×
  //   ◉ Flight controls          [ Pilot        ▾ ]
  //   ⚙ Engineering console      [ Engineer     ▾ ]
  //   · No console               [ Passenger    ▾ ]
  //
  // One row per seat of the part's definition (CATALOG's PartInfo.seats):
  // its console, and its title as the document holds it
  // (CraftPart.seat_titles), in a combo box of the presets that takes any
  // text. A title is sent when it is committed (Enter or leaving the
  // field) as SetSeatTitle, one step of the craft's history; "Passenger"
  // is sent as no title. The server's refusal, if any, is said under the
  // rows.

  import { describeFailure } from '@nova/topic-client/core';
  import { useCommands } from '@nova/topic-client/svelte';
  import type { PartDef } from '../../craft/part-info';
  import type { DocPart } from '../../staging/model';
  import { SEAT_PRESETS, consoleLabel, consoleMark, seatTitle, storedTitle } from '../crew/seats';

  interface Props {
    part: DocPart;
    def: PartDef;
    /** Where the right-click was, in CSS pixels. */
    x: number;
    y: number;
    onclose: () => void;
  }
  let { part, def, x, y, onclose }: Props = $props();

  const commands = useCommands();
  const seats = $derived(def.seats);
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);
  const listId = $derived(`nova-seat-presets-${part.id}`);

  const stored = (seat: number): string => part.seatTitles?.[seat] ?? '';

  function commit(seat: number, input: HTMLInputElement): void {
    const title = storedTitle(input.value);
    if (title === stored(seat)) {
      input.value = seatTitle(title);
      return;
    }
    void commands.run(`seat:${seat}`, { case: 'setSeatTitle', value: { part: part.id, seat, title } });
  }
  function onKey(e: KeyboardEvent, seat: number): void {
    // Keys typed here are text, not editor shortcuts.
    e.stopPropagation();
    if (e.key === 'Enter') commit(seat, e.currentTarget as HTMLInputElement);
    else if (e.key === 'Escape') onclose();
  }

  // ----- Placement: beside the pointer, inside the viewport --------

  const MARGIN = 12;
  let el: HTMLDivElement | null = $state(null);
  let placed = $state<{ x: number; y: number } | null>(null);
  $effect(() => {
    if (!el) return;
    const r = el.getBoundingClientRect();
    let px = x + 10;
    if (px + r.width + MARGIN > window.innerWidth) px = x - r.width - 10;
    let py = Math.min(y, window.innerHeight - r.height - MARGIN);
    placed = { x: Math.max(MARGIN, px), y: Math.max(MARGIN, py) };
  });
</script>

<div
  bind:this={el}
  class="sts"
  role="dialog"
  aria-label="Seats of {part.title}"
  style:left="{placed?.x ?? -9999}px"
  style:top="{placed?.y ?? -9999}px"
>
  <header class="sts__titlebar">
    <span class="sts__diamond" aria-hidden="true">◇</span>
    <h2 class="sts__title">{part.title}</h2>
    <button type="button" class="sts__close" aria-label="Close" title="Close" onclick={onclose}>×</button>
  </header>
  <datalist id={listId}>
    {#each SEAT_PRESETS as p (p)}<option value={p}></option>{/each}
  </datalist>
  <div class="sts__rows">
    {#each seats as s, i (i)}
      {@const title = seatTitle(stored(i))}
      <label class="sts__row">
        <span class="sts__console"><span class="sts__mark" class:sts__mark--none={!s.console} aria-hidden="true">{consoleMark(s.console)}</span> {consoleLabel(s.console)}</span>
        {#key title}
          <input
            class="sts__input"
            type="text"
            list={listId}
            aria-label="Seat {i + 1} title"
            value={title}
            maxlength="64"
            spellcheck="false"
            disabled={commands.isPending(`seat:${i}`)}
            onkeydown={(e) => onKey(e, i)}
            onchange={(e) => commit(i, e.currentTarget)}
          />
        {/key}
      </label>
    {/each}
    {#if refusal}<p class="sts__note" role="alert">{refusal}</p>{/if}
  </div>
</div>

<style>
  /* PartSheet's chassis (the part menu's other popup). */
  .sts {
    position: fixed;
    z-index: 1200;
    width: 352px;
    pointer-events: auto;
    background: var(--bg-panel-strong);
    border: 1px solid var(--line-accent);
    box-shadow: inset 0 0 0 1px rgba(126, 245, 184, 0.045);
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.02em;
    backdrop-filter: blur(14px) saturate(125%);
    -webkit-backdrop-filter: blur(14px) saturate(125%);
  }
  .sts::before {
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
  .sts__titlebar {
    display: grid;
    grid-template-columns: 14px 1fr 18px;
    align-items: center;
    gap: 8px;
    height: 26px;
    padding: 0 12px;
    background: linear-gradient(90deg, rgba(126, 245, 184, 0.07) 0, rgba(126, 245, 184, 0.03) 60%, transparent 100%);
    border-bottom: 1px solid var(--line);
  }
  .sts__diamond { color: var(--accent); font-family: var(--font-display); font-size: 10px; text-shadow: 0 0 4px var(--accent-glow); }
  .sts__title {
    margin: 0;
    font-family: var(--font-display);
    font-size: 14px;
    letter-spacing: 0.04em;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sts__close {
    appearance: none;
    background: transparent;
    border: 0;
    color: var(--fg-mute);
    font-size: 14px;
    cursor: pointer;
    width: 18px;
    height: 18px;
    padding: 0;
  }
  .sts__close:hover { color: var(--accent); }
  .sts__rows { display: flex; flex-direction: column; gap: 3px; padding: 8px 12px 10px 14px; }
  .sts__row { display: grid; grid-template-columns: minmax(0, 1fr) 150px; align-items: center; column-gap: 8px; min-height: 22px; }
  .sts__console { color: var(--fg-dim); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sts__mark { display: inline-block; width: 14px; color: var(--accent); text-align: center; }
  .sts__mark--none { color: var(--fg-mute, var(--fg-dim)); }
  .sts__input {
    box-sizing: border-box;
    width: 100%;
    padding: 2px 4px;
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid var(--line);
    border-radius: 1px;
    outline: none;
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    user-select: text;
  }
  .sts__input:focus { border-color: var(--accent-dim); }
  .sts__note { margin: 0 0 2px; color: var(--warn); font-size: 10px; line-height: 1.35; }
</style>
