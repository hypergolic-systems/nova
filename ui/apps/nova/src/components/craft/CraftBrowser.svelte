<script lang="ts">
  // The saved crafts, to open one: Nova's craft browser. It replaces
  // stock's, which is not shown in the editor.
  //
  //   Open a craft                                   Close
  //   [ filter                                  ]    (past a dozen)
  //   Name                    Parts  Stages  Dry mass
  //   Kerbal X     in editor     19       4    6.21 t   Open
  //   Nova Explorer                7       3    1.47 t   Open
  //
  // What a row says is what the server's list says of a file: its name,
  // how many parts and stages, its mass with tanks empty and loaded, when
  // it was saved and its description. (Stock's browser also showed a
  // picture and a cost; the files do not carry those.)
  //
  // Opening replaces the craft in the editor and its history, and cannot
  // be undone. When there is a craft to replace, the row asks first, in
  // place, saying what will happen.

  import { filterFiles, nameProblem } from '../../craft/model';
  import type { CraftFileEntry } from '../../staging/model';
  import Button from '../../ui/Button.svelte';
  import TextField from '../../ui/TextField.svelte';
  import { fmtMass } from '../loadout/codes';

  interface Props {
    /** Undefined: the list has not arrived. */
    files: CraftFileEntry[] | undefined;
    /** The name of the craft in the editor, to mark its own file. */
    current: string;
    /** There is a craft in the editor that opening would replace. */
    replacing: boolean;
    /** Nothing can be opened right now. */
    busy: boolean;
    /** The file being opened. */
    opening: string | null;
    onopen: (name: string) => void;
    /** Delete a file; give a file another name. Plain controls, awaiting a design. */
    ondelete: (name: string) => void;
    onrename: (name: string, to: string) => void;
    onclose: () => void;
  }
  let { files, current, replacing, busy, opening, onopen, ondelete, onrename, onclose }: Props = $props();

  let filter = $state('');
  let asking = $state<string | null>(null);
  const shown = $derived(files ? filterFiles(files, filter) : []);
  /** Past this many, a filter is worth its row. */
  const FILTER_FROM = 12;

  // ---- Delete and rename a file: asked in place.
  let deleting = $state<string | null>(null);
  let renaming = $state<string | null>(null);
  let newName = $state('');
  const renameProblem = $derived(nameProblem(newName) || (files?.some((f) => f.name === newName) ? 'There is already a craft of that name.' : ''));
  const savedOn = (seconds: number): string => (seconds > 0 ? new Date(seconds * 1000).toISOString().slice(0, 16).replace('T', ' ') + ' UTC' : '');

  function pick(name: string): void {
    if (replacing) asking = asking === name ? null : name;
    else onopen(name);
  }
</script>

<section class="cf" aria-label="Saved crafts">
  <div class="cf__head">
    <span class="cf__title">Open a craft</span>
    <span class="cf__count">{files ? `${files.length} saved` : ''}</span>
    <Button label="Close" onclick={onclose} />
  </div>

  {#if !files}
    <p class="cf__nothing">Waiting for the list of saved crafts.</p>
  {:else if files.length === 0}
    <p class="cf__nothing">No craft has been saved yet. Save puts the craft in the editor here.</p>
  {:else}
    {#if files.length >= FILTER_FROM}
      <TextField bind:value={filter} label="Filter saved crafts by name" placeholder="Filter by name" clearable />
    {/if}
    <div class="cf__cols" aria-hidden="true">
      <span>Name</span><span>Parts</span><span>Stages</span><span>Dry mass</span><span></span>
    </div>
    <ul class="cf__list">
      {#each shown as f (f.name)}
        <li class="cf__item" class:cf__item--asking={asking === f.name}>
          <div class="cf__file">
            <span class="cf__name" title={f.name}>
              {f.name}{#if f.name === current}{' '}<span class="cf__here">in editor</span>{/if}
            </span>
            <span class="cf__num">{f.parts}</span>
            <span class="cf__num">{f.stages}</span>
            <span class="cf__num">{fmtMass(f.dryMass)}</span>
            <Button
              label="Open"
              disabled={busy}
              pending={opening === f.name && asking !== f.name}
              title="Open {f.name}"
              onclick={() => pick(f.name)}
            />
          </div>
          <div class="cf__more">
            <span>Loaded {fmtMass(f.loadedMass)}</span>
            {#if f.savedAt > 0}<span>saved {savedOn(f.savedAt)}</span>{/if}
            <Button label="Rename" disabled={busy} title="Give the file {f.name} another name" onclick={() => { renaming = renaming === f.name ? null : f.name; newName = f.name; deleting = null; }} />
            <Button label="Delete" disabled={busy} title="Delete the file {f.name}" onclick={() => { deleting = deleting === f.name ? null : f.name; renaming = null; }} />
          </div>
          {#if f.description}<p class="cf__desc">{f.description}</p>{/if}
          {#if deleting === f.name}
            <div class="cf__ask">
              <span>Delete the saved craft "{f.name}"? This cannot be undone. The craft in the editor is not touched.</span>
              <Button primary label="Delete" disabled={busy} onclick={() => { deleting = null; ondelete(f.name); }} />
              <Button label="Cancel" onclick={() => (deleting = null)} />
            </div>
          {/if}
          {#if renaming === f.name}
            <div class="cf__ask">
              <TextField bind:value={newName} label="New name for the file {f.name}" placeholder="Name" disabled={busy} onenter={() => { if (!renameProblem) { renaming = null; onrename(f.name, newName); } }} onescape={() => (renaming = null)} />
              <Button primary label="Rename" disabled={busy || !!renameProblem} onclick={() => { renaming = null; onrename(f.name, newName); }} />
              <Button label="Cancel" onclick={() => (renaming = null)} />
            </div>
            {#if renameProblem && newName !== f.name}<p class="cf__desc">{renameProblem}</p>{/if}
          {/if}
          {#if asking === f.name}
            <div class="cf__ask">
              <span>Opening it replaces the craft in the editor and its undo history.</span>
              <Button primary label="Open" disabled={busy} pending={opening === f.name} onclick={() => onopen(f.name)} />
              <Button label="Cancel" onclick={() => (asking = null)} />
            </div>
          {/if}
        </li>
      {:else}
        <li class="cf__nothing">No saved craft has "{filter}" in its name.</li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .cf { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
  .cf__head { display: flex; align-items: center; gap: 8px; min-height: var(--nv-row); }
  .cf__title { font-weight: 700; }
  .cf__count { flex: 1 1 auto; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .cf__nothing { margin: 0; padding: 2px 0; color: var(--nv-fg-3); line-height: 1.4; list-style: none; }

  /* One grid for the captions and every row, so the figures line up. */
  .cf__cols, .cf__file {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 38px 42px 58px 46px;
    align-items: center;
    column-gap: 6px;
  }
  .cf__cols { color: var(--nv-fg-3); font-size: var(--nv-t-micro); line-height: 16px; border-bottom: 1px solid var(--nv-rule); }
  .cf__cols span:not(:first-child) { text-align: right; }
  .cf__list { margin: 0; padding: 0; list-style: none; }
  .cf__item { border-bottom: 1px solid var(--nv-rule); }
  .cf__item:last-child { border-bottom: 0; }
  .cf__item:hover, .cf__item--asking { background: var(--nv-raise); }
  .cf__file { min-height: var(--nv-row); }
  .cf__file :global(.b) { justify-self: end; }
  .cf__name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .cf__here { margin-left: 8px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .cf__num { text-align: right; color: var(--nv-fg-2); white-space: nowrap; }
  .cf__ask { display: flex; align-items: flex-start; gap: 6px; padding: 2px 0 6px; line-height: 1.35; }
  .cf__ask span { flex: 1 1 auto; min-width: 0; }
</style>
