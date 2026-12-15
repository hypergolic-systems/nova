<script lang="ts">
  // Save the craft: its name and its description, in the old Modal.
  // Opened from the editor toolbar's SAVE, and from the craft's name on it
  // (stock's name field and description box were on its toolbar).
  //
  //   SAVE CRAFT                                   Saved as "Kerbal X"
  //   Name         [ Kerbal X                    ]
  //   Description  [ A three-stage launcher...   ]
  //   Replaces the saved craft of that name.
  //   [SAVE] [APPLY] [CANCEL]
  //
  // Save: the name and the description become the craft's (RenameCraft,
  // SetCraftDescription, each only if changed), then the craft is saved as
  // a file of its name (SaveCraft), replacing one of that name: saved under
  // another name, the craft takes that name, as stock's did. Apply does the
  // first part alone and writes no file: a craft can be named at any time,
  // an empty one too (EDIT-9). Each step is one command; the dialog waits
  // for each answer and stops at a refusal, which it shows in the server's
  // words.

  import Chip from '../common/Chip.svelte';
  import Modal from '../Modal.svelte';
  import { nameProblem, type CraftFilesModel } from '../../craft/model';

  interface Props {
    open: boolean;
    model: CraftFilesModel;
    onClose: () => void;
  }
  let { open, model, onClose }: Props = $props();

  const DESCRIPTION_MAX = 2000;

  let typedName = $state('');
  let typedDescription = $state('');
  let nameField = $state<HTMLInputElement | null>(null);
  // Filled from the craft each time the dialog opens.
  let wasOpen = false;
  $effect.pre(() => {
    if (open && !wasOpen) {
      typedName = model.name;
      typedDescription = model.description;
    }
    wasOpen = open;
  });
  $effect(() => {
    if (open) nameField?.focus();
  });

  const pending = $derived(model.pending);
  const can = $derived(model.status === 'ready' && !model.stale && pending === null);
  const problem = $derived(nameProblem(typedName));
  const descriptionLength = $derived([...typedDescription].length);
  const tooLong = $derived(descriptionLength > DESCRIPTION_MAX);
  const replaces = $derived(!!model.files?.some((f) => f.name === typedName));
  const changed = $derived(typedName !== model.name || typedDescription !== model.description);
  const refusal = $derived(
    model.refusal && (model.refusal.action === 'save' || model.refusal.action === 'rename' || model.refusal.action === 'describe') ? model.refusal.text : null,
  );
  const subtitle = $derived(
    model.parts === 0 ? ''
    : !model.unsaved && model.savedFile ? `Saved as "${model.savedFile}"`
    : model.savedFile ? `Changed since saved as "${model.savedFile}"`
    : 'Not saved yet',
  );

  /** Make the typed name and description the craft's. */
  async function apply(): Promise<boolean> {
    if (typedDescription !== model.description && !(await model.describe(typedDescription))) return false;
    if (typedName !== model.name && !(await model.rename(typedName))) return false;
    return true;
  }
  async function save(): Promise<void> {
    if (problem || tooLong || model.parts === 0) return;
    if ((await apply()) && (await model.save())) onClose();
  }
  async function applyOnly(): Promise<void> {
    if (problem || tooLong) return;
    if (await apply()) onClose();
  }
  function onkey(e: KeyboardEvent, multiline: boolean): void {
    // Keys typed here are text, not game or page shortcuts.
    e.stopPropagation();
    if (e.key === 'Enter' && (!multiline || e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void save();
    } else if (e.key === 'Escape') onClose();
  }
</script>

<Modal {open} size="dialog" title="Save craft" {subtitle} {onClose}>
  <form class="csd" aria-busy={pending !== null} onsubmit={(e) => { e.preventDefault(); void save(); }}>
    <label class="csd__field">
      <span class="csd__label">Name</span>
      <input
        class="csd__input"
        bind:value={typedName}
        bind:this={nameField}
        aria-label="The craft's name"
        placeholder="Name"
        spellcheck="false"
        disabled={!can}
        onkeydown={(e) => onkey(e, false)}
      />
    </label>
    <label class="csd__field">
      <span class="csd__label">Description</span>
      <textarea
        class="csd__input csd__text"
        bind:value={typedDescription}
        aria-label="The craft's description"
        placeholder="What the craft is for"
        rows="4"
        spellcheck="false"
        disabled={!can}
        onkeydown={(e) => onkey(e, true)}
      ></textarea>
    </label>
    <p class="csd__note" class:csd__note--over={!!problem || tooLong}>
      {#if problem}{problem}
      {:else if tooLong}{descriptionLength - DESCRIPTION_MAX} characters over the {DESCRIPTION_MAX} a description can have.
      {:else if model.parts === 0}An empty craft cannot be saved; Apply names it.
      {:else if replaces}Replaces the saved craft of that name.
      {:else}A new craft file.{/if}
    </p>
    <div class="csd__row">
      <Chip size="md" intent="ok" label="Save" aria-label="Save" disabled={!can || !!problem || tooLong || model.parts === 0} pending={pending === 'save'} title="Save the craft as a file of this name" onclick={() => save()} />
      <Chip size="md" label="Apply" aria-label="Apply" disabled={!can || !!problem || tooLong || !changed} pending={pending === 'rename' || pending === 'describe'} title="Make this the craft's name and description, without saving it" onclick={() => applyOnly()} />
      <Chip size="md" label="Cancel" aria-label="Cancel" onclick={onClose} />
    </div>
    {#if refusal}
      <div class="csd__refusal" role="alert">
        <span>{refusal}</span>
        <Chip size="sm" label="Dismiss" aria-label="Dismiss" onclick={model.dismissRefusal} />
      </div>
    {/if}
  </form>
</Modal>

<style>
  .csd { display: flex; flex-direction: column; gap: 8px; }
  .csd__field { display: grid; grid-template-columns: 96px 1fr; align-items: start; gap: 10px; }
  .csd__label {
    padding-top: 5px;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--fg-mute, var(--fg-dim));
  }
  .csd__input {
    box-sizing: border-box;
    width: 100%;
    padding: 4px 6px;
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid var(--line);
    border-radius: 1px;
    outline: none;
    color: var(--fg);
    font-family: var(--font-mono);
    font-size: 12px;
    user-select: text;
  }
  .csd__input:focus { border-color: var(--accent-dim); }
  .csd__text { min-height: 72px; line-height: 1.4; resize: vertical; }
  .csd__note { margin: 0 0 0 106px; color: var(--fg-dim); font-size: 10px; line-height: 1.35; }
  .csd__note--over { color: var(--warn); }
  .csd__row { display: flex; gap: 6px; margin-left: 106px; }
  .csd :global(.nv-chip__label) { text-transform: uppercase; }
  .csd__refusal {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
    border: 1px solid var(--warn);
    color: var(--warn);
    font-size: 10px;
    line-height: 1.35;
  }
  .csd__refusal span { flex: 1 1 auto; min-width: 0; }
</style>
