<script lang="ts">
  // The craft as a file and as a history, under the craft's name in the
  // editor's rack: undo and redo, and new, open, save, save as.
  //
  //   Undo  Redo                    New  Open  Save  Save as
  //
  // In the game, stock's own Load button and craft browser are not shown
  // and its Ctrl-Z, Ctrl-Y, Save and New go to the server too; this bar is
  // where a craft is opened, and where those can be seen and reached.
  //
  // One thing at a time opens under the bar: the list of saved crafts
  // (CraftBrowser), the name to save under, or the question before the
  // open craft is replaced. The server does not say whether the craft
  // has changes that are not saved, so the question is asked whenever
  // there is a craft to lose, in terms of what will happen and not of
  // what might be lost.
  //
  // Nothing is optimistic: an action is one command, the bar waits for
  // its answer, and a refusal is shown in the server's words.

  import { nameProblem, type CraftFilesModel } from '../../craft/model';
  import Button from '../../ui/Button.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import TextField from '../../ui/TextField.svelte';
  import CraftBrowser from './CraftBrowser.svelte';

  interface Props {
    model: CraftFilesModel;
  }
  let { model }: Props = $props();

  // Through deriveds: the model may be handed over many times a second.
  const status = $derived(model.status);
  const stale = $derived(model.stale);
  const pending = $derived(model.pending);
  const refusal = $derived(model.refusal);
  const undoSteps = $derived(model.undoSteps);
  const redoSteps = $derived(model.redoSteps);
  const parts = $derived(model.parts);
  const name = $derived(model.name);
  const files = $derived(model.files);
  const unsaved = $derived(model.unsaved);
  const description = $derived(model.description);
  const can = $derived(status === 'ready' && !stale && pending === null);

  type Panel = 'open' | 'save-as' | 'new' | 'rename' | 'describe' | null;
  let panel = $state<Panel>(null);
  /** What the server last confirmed it wrote, until something else is done. */
  let saved = $state<string | null>(null);

  function show(p: Panel): void {
    saved = null;
    model.dismissRefusal();
    panel = panel === p ? null : p;
    if (panel === 'save-as' || panel === 'rename') typedName = name;
    if (panel === 'describe') typedDescription = description;
  }
  const steps = (n: number): string => `${n} ${n === 1 ? 'step' : 'steps'}`;

  async function save(as?: string): Promise<void> {
    saved = null;
    if (await model.save(as)) {
      saved = as ?? name;
      panel = null;
    }
  }
  async function startNew(): Promise<void> {
    saved = null;
    if (await model.newCraft()) panel = null;
  }
  function askNew(): void {
    // Nothing to lose: no question.
    if (parts === 0) void startNew();
    else show('new');
  }
  async function open(file: string): Promise<void> {
    saved = null;
    if (await model.open(file)) panel = null;
  }
  async function step(back: boolean): Promise<void> {
    saved = null;
    panel = null;
    await (back ? model.undo() : model.redo());
  }

  // ---- Rename the craft; describe it. Plain fields, awaiting a design.
  let typedDescription = $state('');
  async function rename(): Promise<void> {
    saved = null;
    if (await model.rename(typedName)) panel = null;
  }
  async function describe(): Promise<void> {
    saved = null;
    if (await model.describe(typedDescription)) panel = null;
  }

  // ---- Save as.
  let typedName = $state('');
  let nameField = $state<HTMLInputElement | null>(null);
  const problem = $derived(nameProblem(typedName));
  const replaces = $derived(!!files?.some((f) => f.name === typedName));
  $effect(() => {
    if (panel === 'save-as' || panel === 'rename') nameField?.focus();
  });
</script>

{#if status !== 'offline'}
  <div class="cb" aria-busy={pending !== null}>
    <div class="cb__row">
      <Button
        label="Undo"
        disabled={!can || undoSteps === 0}
        pending={pending === 'undo'}
        title={undoSteps > 0 ? `Undo the last change to the craft (${steps(undoSteps)} back)` : 'Nothing to undo'}
        onclick={() => step(true)}
      />
      <Button
        label="Redo"
        disabled={!can || redoSteps === 0}
        pending={pending === 'redo'}
        title={redoSteps > 0 ? `Redo what was undone (${steps(redoSteps)} forward)` : 'Nothing to redo'}
        onclick={() => step(false)}
      />
      <span class="cb__gap"></span>
      <Button label="New" disabled={!can} pending={pending === 'new'} title="Start a new, empty craft" onclick={askNew} />
      <Button label="Open" disabled={!can} title="Open a saved craft" onclick={() => show('open')} />
      <Button
        label="Save"
        disabled={!can || parts === 0}
        pending={pending === 'save' && panel !== 'save-as'}
        title={parts === 0 ? 'There is no craft to save yet' : `Save as "${name}", replacing the file of that name`}
        onclick={() => save()}
      />
      <Button
        label="Save as"
        disabled={!can || parts === 0}
        title={parts === 0 ? 'There is no craft to save yet' : 'Save under another name'}
        onclick={() => show('save-as')}
      />
    </div>
    <div class="cb__row">
      <Button label="Rename" disabled={!can} title="Rename the craft in the editor" onclick={() => show('rename')} />
      <Button label="Describe" disabled={!can} title="Write what the craft is for" onclick={() => show('describe')} />
      <span class="cb__gap"></span>
      {#if unsaved}<span class="cb__note" role="status">Not saved</span>{/if}
    </div>
    {#if description && panel !== 'describe'}<p class="cb__note">{description}</p>{/if}

    {#if panel === 'rename'}
      <div class="cb__saveas">
        <TextField bind:value={typedName} bind:el={nameField} label="The craft's name" placeholder="Name" disabled={!can} onenter={() => !problem && rename()} onescape={() => (panel = null)} />
        <Button primary label="Rename" disabled={!can || !!problem} pending={pending === 'rename'} onclick={rename} />
        <Button label="Cancel" onclick={() => (panel = null)} />
      </div>
      <p class="cb__note">{problem || 'Renames the craft in the editor. Its saved file keeps its name until the craft is saved.'}</p>
    {:else if panel === 'describe'}
      <div class="cb__saveas">
        <TextField bind:value={typedDescription} label="The craft's description" placeholder="Description" disabled={!can} onenter={describe} onescape={() => (panel = null)} />
        <Button primary label="Set" disabled={!can || [...typedDescription].length > 2000} pending={pending === 'describe'} onclick={describe} />
        <Button label="Cancel" onclick={() => (panel = null)} />
      </div>
    {:else if panel === 'new'}
      <div class="cb__ask">
        <span>Start a new craft? It replaces {name ? `"${name}"` : 'the craft'} in the editor and its undo history. {unsaved ? 'It has changes that are not saved.' : 'What is saved stays saved.'}</span>
        <Button primary label="New craft" disabled={!can} pending={pending === 'new'} onclick={startNew} />
        <Button label="Cancel" onclick={() => (panel = null)} />
      </div>
    {:else if panel === 'save-as'}
      <div class="cb__saveas">
        <TextField
          bind:value={typedName}
          bind:el={nameField}
          label="Name to save the craft under"
          placeholder="Name"
          disabled={!can}
          onenter={() => !problem && save(typedName)}
          onescape={() => (panel = null)}
        />
        <Button primary label="Save" disabled={!can || !!problem} pending={pending === 'save'} onclick={() => save(typedName)} />
        <Button label="Cancel" onclick={() => (panel = null)} />
      </div>
      <p class="cb__note">
        {#if problem}{problem}{:else if replaces}Replaces the saved craft of that name.{:else}A new craft file. The craft in the editor keeps its name.{/if}
      </p>
    {:else if panel === 'open'}
      <CraftBrowser
        {files}
        current={name}
        replacing={parts > 0}
        busy={!can}
        opening={pending?.startsWith('open:') ? pending.slice(5) : null}
        onopen={open}
        ondelete={(file) => void model.deleteFile(file)}
        onrename={(file, to) => void model.renameFile(file, to)}
        onclose={() => (panel = null)}
      />
    {/if}

    {#if saved !== null && !refusal}
      <p class="cb__saved" role="status">Saved as "{saved}".</p>
    {/if}
    {#if refusal}
      <div class="cb__refusal">
        <Refusal message={refusal.text} />
        <Button label="Dismiss" onclick={model.dismissRefusal} />
      </div>
    {/if}
  </div>
{/if}

<style>
  .cb { display: flex; flex-direction: column; gap: 4px; margin-top: 6px; padding-top: 6px; border-top: 1px solid var(--nv-rule); }
  .cb__row { display: flex; align-items: center; gap: 4px; min-width: 0; }
  .cb__gap { flex: 1 1 auto; }
  .cb__ask { display: flex; align-items: flex-start; gap: 6px; line-height: 1.35; color: var(--nv-fg); }
  .cb__ask span { flex: 1 1 auto; min-width: 0; }
  .cb__saveas { display: flex; align-items: center; gap: 6px; }
  .cb__saveas :global(.tf) { flex: 1 1 auto; }
  .cb__note { margin: 0; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .cb__saved { margin: 0; color: var(--nv-fg-2); }
  .cb__refusal { display: flex; align-items: flex-start; gap: 8px; }
  .cb__refusal :global(.rf) { flex: 1 1 auto; min-width: 0; }
</style>
