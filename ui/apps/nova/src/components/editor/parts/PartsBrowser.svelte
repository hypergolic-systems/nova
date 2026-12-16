<script lang="ts">
  // Nova's parts list in the editor, where stock's was (stock's is hidden
  // by the mod): a column at the left edge under the toolbar. The
  // categories down its side, the chosen one's parts in collapsible
  // sections and subsections of tiles, a search field at the top. The
  // tree and which part is in it are the server's catalogue (CATALOG,
  // ./browser-model.ts); nothing here decides what a group is.
  //
  //   SEARCH ─────────────────────────────
  //   AVIONICS  12 │ ▾ PROBE CORES        4
  //   CREW       3 │  [▫] [▫] [▫]
  //   PROPULSION 9 │ ▸ ATTITUDE           2
  //   ...          │ ▾ COMMUNICATION      1
  //
  // A click on a tile picks the part up, and with something held (a new
  // part, or a subtree taken off the craft) a click on a tile or on the
  // list's empty background throws that away and picks nothing
  // (clickCommand, EDIT-66): an EditorAction to nova-server, which passes
  // it on to KSP. The search field, the categories and the folds never
  // do, so a player can look for a part while carrying one. What is held
  // is KSP's to say (NovaEditorState).
  //
  // The pointer resting on a tile for REST_MS opens the part's card beside
  // the browser and asks KSP's side, over Dragonglass, to turn that part
  // in the preview stream; leaving the browser, picking the part or the
  // browser going away closes the card and stops the stream. That is
  // visual composition, never the server's. One `show` per change of part
  // (PreviewRequest); when KSP stops the stream on its own while a card is
  // open, the next rest on a tile asks again.

  import { onDestroy } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';
  import { getKsp } from '@dragonglass/telemetry/svelte';
  import { topic } from '@dragonglass/telemetry/core';
  import { CatalogTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useTopic } from '@nova/topic-client/svelte';
  import type { PartInfo } from '@nova/topic-client/proto';
  import AccordionSection from '../../common/AccordionSection.svelte';
  import Subsection from '../../common/Subsection.svelte';
  import { partDefFromWire } from '../../../craft/part-info';
  import { useEditorState } from '../editor-state.svelte';
  import { buildTree, clickCommand, pickCategory, type PartNode } from './browser-model';
  import { PART_ICONS_TOPIC, PART_PREVIEW_TOPIC, PreviewRequest, decodeIcons, decodePreview } from './pictures';
  import PartCard from './PartCard.svelte';
  import PartTile from './PartTile.svelte';

  /** How long the pointer rests on a tile before its card opens. */
  const REST_MS = 150;
  /** The browser's width, and the card's gap from it. */
  const WIDTH = 340;
  const CARD_GAP = 8;

  const IconsTopic = topic<unknown>(PART_ICONS_TOPIC);
  const PreviewTopic = topic<unknown, { show(name: string): void }>(PART_PREVIEW_TOPIC);

  const ksp = getKsp();
  const catalog = useTopic(CatalogTopic);
  const editorState = useEditorState();
  // Dev only: what KSP holds, set by hand (the browser has no KSP).
  // __novaHeld('fuelTank'), __novaHeld(null)
  let devHeld = $state<string | null>(null);
  if (import.meta.env.DEV) {
    (window as unknown as { __novaHeld: (n: string | null) => void }).__novaHeld = (n) => (devHeld = n);
  }
  const held = $derived(editorState.current?.held ?? devHeld);

  /** The open card: its part, and where the pointed tile is. */
  let card = $state<{ name: string; top: number } | null>(null);
  const preview = new PreviewRequest();
  let icons = $state.raw<ReadonlyMap<string, string>>(new Map());
  let streamShows = $state<string | null>(null);
  onDestroy(ksp.subscribe(IconsTopic, (frame) => (icons = decodeIcons(frame))));
  onDestroy(
    ksp.subscribe(PreviewTopic, (frame) => {
      streamShows = decodePreview(frame);
      if (card && streamShows !== card.name) preview.forget();
    }),
  );

  // ----- Tree, category, folds ------------------------------------

  let search = $state('');
  let chosen = $state<string | null>(null);
  const tree = $derived(catalog.data ? buildTree(catalog.data, search) : []);
  const category = $derived(pickCategory(tree, chosen));
  const node = $derived(tree.find((n) => n.key === category));
  const parts = $derived(new Map((catalog.data?.parts ?? []).map((p) => [p.name, p])));
  // Folded sections, by key. A new search opens everything again.
  const folded = new SvelteSet<string>();
  const fold = (key: string) => ({
    get: () => !folded.has(key),
    set: (open: boolean) => (open ? folded.delete(key) : folded.add(key)),
  });

  // ----- Clicks ----------------------------------------------------

  const commands = useCommands();
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);
  async function click(tile: string | null): Promise<void> {
    const op = clickCommand(held, tile);
    if (!op || commands.busy) return;
    const picked = held === null;
    if ((await commands.run('parts', op)) && picked) closeCard();
  }
  // The list's own empty background; a fold's head is a button and
  // keeps its click.
  function onListBackground(e: MouseEvent): void {
    if ((e.target as Element | null)?.closest('button, input, [data-part]')) return;
    void click(null);
  }

  // ----- The card and the turning part -----------------------------

  let resting: ReturnType<typeof setTimeout> | undefined;
  function show(next: { name: string; top: number } | null): void {
    card = next;
    const args = preview.want(next?.name ?? null);
    if (args) ksp.send(PreviewTopic, 'show', ...args);
  }
  function enter(name: string, el: HTMLElement): void {
    clearTimeout(resting);
    resting = setTimeout(() => show({ name, top: el.getBoundingClientRect().top }), REST_MS);
  }
  function leaveTile(): void {
    clearTimeout(resting);
  }
  function closeCard(): void {
    clearTimeout(resting);
    show(null);
  }
  onDestroy(closeCard);
  const cardDef = $derived.by(() => {
    const p = card && parts.get(card.name);
    return p ? partDefFromWire(p) : undefined;
  });
</script>

{#snippet tiles(list: PartInfo[], inSection = false)}
  {#if list.length > 0}
    <div class="pbr__tiles" class:pbr__tiles--section={inSection}>
      {#each list as p (p.name)}
        <PartTile
          name={p.name}
          title={p.title}
          icon={icons.get(p.name)}
          pointed={card?.name === p.name}
          onclick={() => void click(p.name)}
          onenter={(el) => enter(p.name, el)}
          onleave={leaveTile}
        />
      {/each}
    </div>
  {/if}
{/snippet}

{#snippet subsections(nodes: PartNode[])}
  {#each nodes as n (n.key)}
    {@const f = fold(n.key)}
    <Subsection title={n.title} bind:open={f.get, f.set}>
      {#snippet summary()}{n.count}{/snippet}
      {@render tiles(n.parts)}
      {@render subsections(n.children)}
    </Subsection>
  {/each}
{/snippet}

<section
  class="pbr nova-surface"
  style:width="{WIDTH}px"
  aria-label="Parts"
  onpointerleave={closeCard}
>
  <header class="pbr__head">
    <input
      type="search"
      class="pbr__search"
      placeholder="Search parts"
      aria-label="Search parts"
      bind:value={search}
      oninput={() => folded.clear()}
    />
  </header>

  <div class="pbr__body">
    {#if !catalog.data}
      <p class="pbr__empty">Waiting for nova-server's catalogue</p>
    {:else if tree.length === 0}
      <p class="pbr__empty">
        {search.trim() ? `No part matches "${search.trim()}".` : 'No part has a Nova definition.'}
      </p>
    {:else}
      <nav class="pbr__cats" aria-label="Categories">
        {#each tree as c (c.key)}
          <button
            type="button"
            class="pbr__cat"
            class:pbr__cat--active={c.key === category}
            aria-pressed={c.key === category}
            data-category={c.key}
            onclick={() => (chosen = c.key)}
          >
            <span class="pbr__cat-name">{c.title}</span>
            <span class="pbr__cat-count">{c.count}</span>
          </button>
        {/each}
      </nav>

      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div class="pbr__list" onclick={onListBackground}>
        {#if node}
          {#each node.children as s (s.key)}
            {@const f = fold(s.key)}
            <AccordionSection id={`parts-${s.key}`} title={s.title} bind:open={f.get, f.set}>
              {#snippet summary()}{s.count}{/snippet}
              {@render tiles(s.parts, true)}
              {@render subsections(s.children)}
            </AccordionSection>
          {/each}
        {/if}
      </div>
    {/if}
  </div>

  {#if refusal}
    <div class="pbr__refusal" role="alert">
      <span class="pbr__refusal-text">{refusal}</span>
      <button type="button" class="pbr__refusal-close" aria-label="Dismiss" onclick={() => commands.dismiss()}>×</button>
    </div>
  {/if}
</section>

{#if card && cardDef}
  <PartCard def={cardDef} icon={icons.get(card.name)} previewing={streamShows === card.name} left={WIDTH + CARD_GAP} top={card.top} />
{/if}

<style>
  /* A column at the left edge, between the toolbar (48 px) and the tools
     bar across the bottom (48 px); the rack keeps the right edge. */
  .pbr {
    position: fixed;
    top: 48px;
    left: 0;
    bottom: 48px;
    display: flex;
    flex-direction: column;
    background: var(--bg-panel);
    border-right: 1px solid var(--line-accent);
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    z-index: 50;
    pointer-events: auto;
    user-select: none;
  }

  .pbr__head {
    flex: 0 0 auto;
    padding: 8px 10px;
    border-bottom: 1px solid var(--line);
  }
  .pbr__search {
    width: 100%;
    box-sizing: border-box;
    padding: 5px 8px;
    background: rgba(4, 7, 16, 0.6);
    border: 1px solid var(--line);
    color: var(--fg);
    font: inherit;
    font-size: 11px;
    letter-spacing: 0.02em;
    outline: none;
    user-select: text;
  }
  .pbr__search::placeholder {
    color: var(--fg-mute);
  }
  .pbr__search:focus {
    border-color: var(--line-accent);
  }

  .pbr__body {
    flex: 1 1 auto;
    min-height: 0;
    display: flex;
  }

  /* Categories: the rack's section heads, standing on their side. */
  .pbr__cats {
    flex: 0 0 112px;
    display: flex;
    flex-direction: column;
    overflow-y: auto;
    border-right: 1px solid var(--line);
  }
  .pbr__cat {
    display: flex;
    align-items: baseline;
    gap: 4px;
    padding: 8px 8px 8px 8px;
    background: transparent;
    border: none;
    border-left: 2px solid transparent;
    border-bottom: 1px solid var(--line);
    color: var(--fg-dim);
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    text-align: left;
    cursor: pointer;
    transition: color 180ms ease, border-left-color 220ms ease, background 220ms ease;
  }
  .pbr__cat:hover {
    color: var(--accent-soft);
    border-left-color: var(--accent-dim);
  }
  .pbr__cat--active {
    color: var(--accent);
    border-left-color: var(--accent);
    text-shadow: 0 0 8px var(--accent-glow);
    background: linear-gradient(to right, rgba(126, 245, 184, 0.06) 0, rgba(126, 245, 184, 0) 100%);
  }
  .pbr__cat-name {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .pbr__cat-count {
    flex: 0 0 auto;
    color: var(--fg-mute);
    font-family: var(--font-mono);
    font-size: 9.5px;
    letter-spacing: 0.04em;
    text-shadow: none;
  }

  .pbr__list {
    flex: 1 1 auto;
    min-width: 0;
    overflow-y: auto;
    padding-bottom: 12px;
  }
  .pbr__tiles {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 4px;
    padding: 4px 0 6px;
  }
  /* Tiles directly in a section sit at a subsection body's indent
     (Subsection's 13 px padding and 3 px margin), so every grid of tiles
     in the list has one left edge and one tile size. */
  .pbr__tiles--section {
    padding-left: 16px;
  }

  .pbr__empty {
    margin: 0;
    padding: 16px 12px;
    color: var(--fg-mute);
    font-size: 11px;
    line-height: 1.4;
  }

  .pbr__refusal {
    flex: 0 0 auto;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 6px 6px 10px;
    border-top: 1px solid var(--warn);
    background: var(--bg-panel-strong);
    color: var(--warn);
    font-size: 10.5px;
    line-height: 1.35;
  }
  .pbr__refusal-text {
    flex: 1 1 auto;
    min-width: 0;
  }
  .pbr__refusal-close {
    flex: 0 0 auto;
    background: transparent;
    border: 0;
    color: var(--fg-mute);
    font: inherit;
    font-size: 14px;
    line-height: 1;
    cursor: pointer;
  }
  .pbr__refusal-close:hover {
    color: var(--accent);
  }
</style>
