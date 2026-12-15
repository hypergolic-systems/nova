<script lang="ts">
  // The saved crafts, to open one, in the old Modal: Nova's craft browser,
  // opened from the editor toolbar's OPEN. It replaces stock's, which is
  // never shown.
  //
  //   OPEN CRAFT                                    6 saved
  //   [ filter                                  ]    (past a dozen)
  //   NAME                    PARTS  STAGES      MASS
  //   Kerbal X     in editor     19       4    8.63 t   OPEN
  //     dry 6.21 t, saved 13 Dec 2026 20:15     RENAME  DELETE
  //     A three-stage launcher for the Mun.
  //
  // What a row says is what the server's list (CRAFT_FILES) says of a
  // file: its name, parts, stages, mass as launched and with its tanks
  // empty, when it was saved and its description.
  //
  // Opening replaces the craft in the editor and its history, and cannot
  // be undone. When that would lose changes no file holds, the row asks
  // first, in place; otherwise it opens at once, and the dialog closes.
  // Deleting a file asks in place; renaming one opens a field in place and
  // says beforehand why a name will not do. A refusal from the server is
  // said in the row it is about, or under the list.

  import Chip from '../common/Chip.svelte';
  import Modal from '../Modal.svelte';
  import { filterFiles, nameProblem, type CraftFilesModel } from '../../craft/model';
  import { fmtMass } from '../../util/format';

  interface Props {
    open: boolean;
    model: CraftFilesModel;
    onClose: () => void;
  }
  let { open, model, onClose }: Props = $props();

  const files = $derived(model.files);
  const current = $derived(model.savedFile);
  const craftName = $derived(model.name);
  const pending = $derived(model.pending);
  const busy = $derived(!(model.status === 'ready' && !model.stale && pending === null));
  /** Opening would lose changes no file holds: ask first. */
  const replacing = $derived(model.parts > 0 && model.unsaved);
  const opening = $derived(pending?.startsWith('open:') ? pending.slice(5) : null);
  const refusal = $derived(model.refusal);
  /** A refusal about one file is said in its row, if the row is there. */
  const rowRefusal = (file: string): string | null =>
    refusal && (refusal.action === `delete:${file}` || refusal.action === `rename-file:${file}` || refusal.action === `open:${file}`) ? refusal.text : null;
  const listRefusal = $derived(
    refusal && refusal.action.includes(':') && !files?.some((f) => rowRefusal(f.name) !== null) ? refusal.text : null,
  );

  let filter = $state('');
  let asking = $state<string | null>(null);
  let deleting = $state<string | null>(null);
  let renaming = $state<string | null>(null);
  let newName = $state('');
  const shown = $derived(files ? filterFiles(files, filter) : []);
  /** Past this many, a filter is worth its row. */
  const FILTER_FROM = 12;

  // Each opening starts plain.
  let wasOpen = false;
  $effect.pre(() => {
    if (open && !wasOpen) {
      filter = '';
      asking = deleting = renaming = null;
    }
    wasOpen = open;
  });

  const renameProblem = $derived(
    newName === renaming ? ''
    : nameProblem(newName) || (files?.some((f) => f.name === newName) ? 'Another saved craft has that name. Renaming does not replace a file: rename or delete that one first.' : ''),
  );
  const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  /** When a file was written, in the player's own time: "13 Dec 2026 20:15". */
  function savedOn(seconds: number): string {
    const d = new Date(seconds * 1000);
    const two = (n: number): string => String(n).padStart(2, '0');
    return `${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()} ${two(d.getHours())}:${two(d.getMinutes())}`;
  }

  async function openFile(name: string): Promise<void> {
    if (await model.open(name)) onClose();
  }
  function pick(name: string): void {
    model.dismissRefusal();
    if (replacing) asking = asking === name ? null : name;
    else void openFile(name);
  }
  async function rename(file: string): Promise<void> {
    if (renameProblem || newName === file) return;
    if (await model.renameFile(file, newName)) renaming = null;
  }
  async function remove(file: string): Promise<void> {
    if (await model.deleteFile(file)) deleting = null;
  }
  function textKey(e: KeyboardEvent, file: string): void {
    // Keys typed here are text, not game or page shortcuts.
    e.stopPropagation();
    if (e.key === 'Enter') void rename(file);
    else if (e.key === 'Escape') renaming = null;
  }
</script>

<Modal {open} size="dialog" title="Open craft" subtitle={files ? `${files.length} saved` : ''} {onClose}>
  <section class="cod" aria-label="Saved crafts" aria-busy={pending !== null}>
    {#if !files}
      <p class="cod__nothing">Waiting for the list of saved crafts.</p>
    {:else if files.length === 0}
      <p class="cod__nothing">No craft has been saved yet. Save puts the craft in the editor here.</p>
    {:else}
      {#if files.length >= FILTER_FROM}
        <input class="cod__input cod__filter" bind:value={filter} aria-label="Filter saved crafts by name" placeholder="Filter by name" spellcheck="false" onkeydown={(e) => e.stopPropagation()} />
      {/if}
      <div class="cod__cols" aria-hidden="true">
        <span>Name</span><span>Parts</span><span>Stages</span><span>Mass</span><span></span>
      </div>
      <ul class="cod__list">
        {#each shown as f (f.name)}
          <li class="cod__item" class:cod__item--asking={asking === f.name}>
            <div class="cod__file">
              <span class="cod__name" title={f.name}>
                {f.name}{#if f.name === current}{' '}<span class="cod__here">in editor</span>{/if}
              </span>
              <span class="cod__num">{f.parts}</span>
              <span class="cod__num">{f.stages}</span>
              <span class="cod__num" title="As launched: dry, and what its tanks start with">{fmtMass(f.loadedMass)}</span>
              <Chip size="sm" intent="ok" label="Open" aria-label="Open" disabled={busy} pending={opening === f.name && asking !== f.name} title="Open {f.name}" onclick={() => pick(f.name)} />
            </div>
            <div class="cod__more">
              <span class="cod__facts">dry {fmtMass(f.dryMass)}{f.savedAt > 0 ? `, saved ${savedOn(f.savedAt)}` : ''}</span>
              <Chip size="sm" label="Rename" aria-label="Rename" disabled={busy} title="Give the file {f.name} another name" onclick={() => { model.dismissRefusal(); renaming = renaming === f.name ? null : f.name; newName = f.name; deleting = null; asking = null; }} />
              <Chip size="sm" label="Delete" aria-label="Delete" disabled={busy} title="Delete the file {f.name}" onclick={() => { model.dismissRefusal(); deleting = deleting === f.name ? null : f.name; renaming = null; asking = null; }} />
            </div>
            {#if f.description}<p class="cod__desc">{f.description}</p>{/if}
            {#if deleting === f.name}
              <div class="cod__ask">
                <span>Delete the saved craft "{f.name}"? It cannot be undone. {f.name === current ? 'The craft in the editor stays open, and no file holds it then.' : 'The craft in the editor is not touched.'}</span>
                <Chip size="sm" intent="warn" label="Delete" aria-label="Delete" disabled={busy} pending={pending === `delete:${f.name}`} onclick={() => remove(f.name)} />
                <Chip size="sm" label="Cancel" aria-label="Cancel" onclick={() => (deleting = null)} />
              </div>
            {/if}
            {#if renaming === f.name}
              <div class="cod__ask">
                <input class="cod__input" bind:value={newName} aria-label="New name for the file {f.name}" placeholder="Name" spellcheck="false" disabled={busy} onkeydown={(e) => textKey(e, f.name)} />
                <Chip size="sm" intent="ok" label="Rename" aria-label="Rename" disabled={busy || !!renameProblem || newName === f.name} pending={pending === `rename-file:${f.name}`} onclick={() => rename(f.name)} />
                <Chip size="sm" label="Cancel" aria-label="Cancel" onclick={() => (renaming = null)} />
              </div>
              <p class="cod__note" class:cod__note--over={!!renameProblem}>{renameProblem || (f.name === current ? 'Renames the file. The craft in the editor keeps its own name, and is still this file\'s craft.' : 'Renames the file. Its craft, description and date are kept.')}</p>
            {/if}
            {#if rowRefusal(f.name)}
              <p class="cod__refusal" role="alert">{rowRefusal(f.name)}</p>
            {/if}
            {#if asking === f.name}
              <div class="cod__ask">
                <span>Opening it replaces {craftName ? `"${craftName}"` : 'the craft'} in the editor, which has changes no file holds. They are lost, with its undo history.</span>
                <Chip size="sm" intent="warn" label="Open" aria-label="Open" disabled={busy} pending={opening === f.name} onclick={() => openFile(f.name)} />
                <Chip size="sm" label="Cancel" aria-label="Cancel" onclick={() => (asking = null)} />
              </div>
            {/if}
          </li>
        {:else}
          <li class="cod__nothing">No saved craft has "{filter}" in its name.</li>
        {/each}
      </ul>
    {/if}
    {#if listRefusal}
      <div class="cod__list-refusal" role="alert">
        <span>{listRefusal}</span>
        <Chip size="sm" label="Dismiss" aria-label="Dismiss" onclick={model.dismissRefusal} />
      </div>
    {/if}
  </section>
</Modal>

<style>
  .cod { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .cod :global(.nv-chip__label) { text-transform: uppercase; }
  .cod__nothing { margin: 0; padding: 4px 0; color: var(--fg-dim); line-height: 1.4; list-style: none; }

  /* One grid for the captions and every row, so the figures line up. */
  .cod__cols, .cod__file {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 44px 50px 66px 56px;
    align-items: center;
    column-gap: 8px;
  }
  .cod__cols {
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--fg-mute, var(--fg-dim));
    line-height: 18px;
    border-bottom: 1px solid var(--line);
  }
  .cod__cols span:not(:first-child) { text-align: right; }
  .cod__list { margin: 0; padding: 0; list-style: none; }
  .cod__item { padding: 3px 4px; border-bottom: 1px solid var(--line); }
  .cod__item:last-child { border-bottom: 0; }
  .cod__item:hover, .cod__item--asking { background: rgba(126, 245, 184, 0.04); }
  .cod__file { min-height: 22px; }
  .cod__file :global(.nv-chip) { justify-self: end; }
  .cod__name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--fg); font-size: 12px; }
  .cod__here { margin-left: 8px; color: var(--accent-dim, var(--fg-dim)); font-size: 9px; letter-spacing: 0.12em; text-transform: uppercase; }
  .cod__num { text-align: right; color: var(--fg-dim); white-space: nowrap; font-variant-numeric: tabular-nums; }
  .cod__more { display: flex; align-items: center; gap: 4px; min-height: 20px; }
  .cod__facts { flex: 1 1 auto; min-width: 0; color: var(--fg-dim); font-size: 10px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .cod__desc { margin: 2px 0 4px; color: var(--fg-dim); font-size: 10px; line-height: 1.4; white-space: pre-line; overflow-wrap: anywhere; display: -webkit-box; -webkit-line-clamp: 3; line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; }
  .cod__ask { display: flex; align-items: flex-start; gap: 6px; padding: 4px 0 6px; line-height: 1.4; color: var(--fg); }
  .cod__ask > span { flex: 1 1 auto; min-width: 0; }
  .cod__note { margin: 0 0 4px; color: var(--fg-dim); font-size: 10px; line-height: 1.35; }
  .cod__note--over { color: var(--warn); }
  .cod__refusal { margin: 2px 0 4px; color: var(--warn); font-size: 10px; line-height: 1.35; }
  .cod__list-refusal {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 6px;
    padding: 4px 6px;
    border: 1px solid var(--warn);
    color: var(--warn);
    font-size: 10px;
    line-height: 1.35;
  }
  .cod__list-refusal span { flex: 1 1 auto; min-width: 0; }
  .cod__input {
    box-sizing: border-box;
    flex: 1 1 auto;
    min-width: 0;
    padding: 3px 6px;
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid var(--line);
    border-radius: 1px;
    outline: none;
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 11px;
    user-select: text;
  }
  .cod__input:focus { border-color: var(--accent-dim); }
  .cod__filter { margin-bottom: 4px; }
</style>
