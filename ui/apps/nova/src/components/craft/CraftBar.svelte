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
  //   Changed since saved as "Kerbal X"        Rename  Describe
  //   A three-stage launcher for the Mun. (the description, as written)
  //
  // The second line is the craft as a file: whether what is in the editor
  // is what a file holds (`EditorCraft.unsaved`, the server's comparison,
  // not a dirty bit: undoing back to the saved craft clears it), and
  // under which name. Then the craft's name and its description, each
  // changed in place.
  //
  // One thing at a time opens under the bar: the list of saved crafts
  // (CraftBrowser), the name to save under, the craft's new name, its
  // description, or the question before the open craft is replaced. New
  // and Open ask only when something would be lost: when the craft has
  // changes no file holds. Otherwise they act at once.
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
  const savedFile = $derived(model.savedFile);
  /** Something would be lost by replacing the craft. */
  const losing = $derived(parts > 0 && unsaved);
  /** A refused delete or rename of a file is said in that file's row;
   *  if the row has gone (the list changed under the click), here. */
  const fileRefusal = $derived.by(() => {
    const m = refusal ? /^(delete|rename-file):(.*)$/.exec(refusal.action) : null;
    return m && panel === 'open' && files?.some((f) => f.name === m[2]) ? refusal : null;
  });
  /** The craft as a file, in a few words. */
  const fileState = $derived(
    parts === 0 ? ''
    : !unsaved && savedFile ? `Saved as "${savedFile}".`
    : savedFile ? `Changed since saved as "${savedFile}".`
    : 'Not saved yet.',
  );

  function show(p: Panel): void {
    model.dismissRefusal();
    panel = panel === p ? null : p;
    if (panel === 'save-as' || panel === 'rename') typedName = name;
    if (panel === 'describe') typedDescription = description;
  }
  const steps = (n: number): string => `${n} ${n === 1 ? 'step' : 'steps'}`;

  async function save(as?: string): Promise<void> {
    if (await model.save(as)) panel = null;
  }
  async function startNew(): Promise<void> {
    if (await model.newCraft()) panel = null;
  }
  function askNew(): void {
    // Nothing to lose: no question.
    if (!losing) void startNew();
    else show('new');
  }
  async function open(file: string): Promise<void> {
    if (await model.open(file)) panel = null;
  }
  async function step(back: boolean): Promise<void> {
    panel = null;
    await (back ? model.undo() : model.redo());
  }

  // ---- Rename the craft; describe it.
  let typedDescription = $state('');
  let descriptionField = $state<HTMLTextAreaElement | null>(null);
  const DESCRIPTION_MAX = 2000;
  const descriptionLength = $derived([...typedDescription].length);
  function ondescriptionkey(e: KeyboardEvent): void {
    // Keys typed here are text, not game or page shortcuts. Enter is a
    // new line; Ctrl+Enter sets it; Escape leaves it as it was.
    e.stopPropagation();
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      if (descriptionLength <= DESCRIPTION_MAX) void describe();
    } else if (e.key === 'Escape') panel = null;
  }
  async function rename(): Promise<void> {
    if (await model.rename(typedName)) panel = null;
  }
  async function describe(): Promise<void> {
    if (await model.describe(typedDescription)) panel = null;
  }

  // ---- Save as.
  let typedName = $state('');
  let nameField = $state<HTMLInputElement | null>(null);
  const problem = $derived(nameProblem(typedName));
  const replaces = $derived(!!files?.some((f) => f.name === typedName));
  $effect(() => {
    if (panel === 'save-as' || panel === 'rename') nameField?.focus();
    if (panel === 'describe') descriptionField?.focus();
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
    <div class="cb__row cb__row--file">
      <span class="cb__state" class:cb__state--changed={losing} role="status">{fileState}</span>
      <Button label="Rename" disabled={!can || parts === 0} title="Give the craft in the editor another name" onclick={() => show('rename')} />
      <Button label={description ? 'Edit description' : 'Describe'} disabled={!can || parts === 0} title="Write what the craft is for" onclick={() => show('describe')} />
    </div>
    {#if description && panel !== 'describe'}<p class="cb__desc">{description}</p>{/if}

    {#if panel === 'rename'}
      <div class="cb__saveas">
        <TextField bind:value={typedName} bind:el={nameField} label="The craft's name" placeholder="Name" disabled={!can} onenter={() => !problem && typedName !== name && rename()} onescape={() => (panel = null)} />
        <Button primary label="Rename" disabled={!can || !!problem || typedName === name} pending={pending === 'rename'} onclick={rename} />
        <Button label="Cancel" onclick={() => (panel = null)} />
      </div>
      <p class="cb__note">{problem || (savedFile ? `Renames the craft in the editor. The file "${savedFile}" keeps its name; Save then writes one under the new name.` : 'Renames the craft in the editor. No file is touched.')}</p>
    {:else if panel === 'describe'}
      <div class="cb__describe">
        <textarea
          class="cb__text"
          bind:value={typedDescription}
          bind:this={descriptionField}
          aria-label="The craft's description"
          placeholder="What the craft is for"
          rows="4"
          spellcheck="false"
          disabled={!can}
          onkeydown={ondescriptionkey}
        ></textarea>
        <div class="cb__row">
          <span class="cb__note" class:cb__note--over={descriptionLength > DESCRIPTION_MAX}>
            {descriptionLength > DESCRIPTION_MAX ? `${descriptionLength - DESCRIPTION_MAX} characters over the ${DESCRIPTION_MAX} a description can have` : `${descriptionLength} of ${DESCRIPTION_MAX} characters. Ctrl+Enter sets it.`}
          </span>
          <Button primary label="Set" disabled={!can || descriptionLength > DESCRIPTION_MAX || typedDescription === description} pending={pending === 'describe'} onclick={describe} />
          <Button label="Cancel" onclick={() => (panel = null)} />
        </div>
      </div>
    {:else if panel === 'new'}
      <div class="cb__ask">
        <span>Start a new craft? {name ? `"${name}"` : 'The craft'} has changes no file holds{savedFile ? ` (since it was saved as "${savedFile}")` : ''}. They are lost, with its undo history.</span>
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
        current={savedFile}
        replacing={losing}
        craftName={name}
        refusal={fileRefusal}
        busy={!can}
        opening={pending?.startsWith('open:') ? pending.slice(5) : null}
        onopen={open}
        ondelete={(file) => model.deleteFile(file)}
        onrename={(file, to) => model.renameFile(file, to)}
        onclose={() => (panel = null)}
      />
    {/if}

    {#if refusal && !fileRefusal}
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
  .cb__note { flex: 1 1 auto; min-width: 0; margin: 0; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .cb__note--over { color: var(--nv-fg); font-weight: 700; }
  /* The craft as a file: quiet when a file holds it, plain white when
     something would be lost. No colour: it is not a fault. */
  .cb__state { flex: 1 1 auto; min-width: 0; color: var(--nv-fg-3); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .cb__state--changed { color: var(--nv-fg); }
  .cb__desc { margin: 0; color: var(--nv-fg-2); line-height: 1.4; white-space: pre-line; overflow-wrap: anywhere; }
  .cb__describe { display: flex; flex-direction: column; gap: 4px; }
  .cb__text {
    width: 100%;
    box-sizing: border-box;
    min-height: 62px;
    padding: 4px 6px;
    border: 0;
    border-radius: var(--nv-radius);
    outline: 0;
    background: var(--nv-well);
    box-shadow: inset 0 0 0 1px transparent;
    color: var(--nv-fg);
    font: inherit;
    line-height: 1.4;
    resize: vertical;
    user-select: text;
  }
  .cb__text:focus { box-shadow: inset 0 0 0 1px var(--nv-select); }
  .cb__refusal { display: flex; align-items: flex-start; gap: 8px; }
  .cb__refusal :global(.rf) { flex: 1 1 auto; min-width: 0; }
</style>
