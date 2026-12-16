<script lang="ts">
  // The editor's toolbar, across the top in place of stock's (which the
  // Nova mod hides: plugins/Nova.Client/EditorActions.cs). Drawn in the
  // flight top bar's chassis: fixed cells, etched verticals, chips.
  //
  //   CRAFT                  HISTORY    FILE
  //   Kerbal X  Not saved    UNDO REDO  NEW OPEN SAVE  LAUNCH EXIT
  //
  // The tools, symmetry and alignment are in the bar across the bottom
  // (EditorToolsBar), on the same actions model: one action at a time
  // across both.
  //
  // Every action goes to nova-server's topic channel, never through
  // Dragonglass. What changes the craft document is the server's own
  // commands; what only KSP's editor can do is EditorAction, which the
  // server passes on to KSP. Which tool, symmetry, snap and coordinate
  // space are in effect is KSP's visual state, read from Dragonglass
  // (`NovaEditorState`, ./editor-state.ts): a button lights when KSP says
  // so, not when it is pressed.
  //
  // Stock's toolbar, control by control (EditorLogic, EditorToolsUI), and
  // where each went:
  //   toolsUI, symmetryButton, angleSnapButton, coordSpaceBtn, radialSymmetryBtn
  //                                         the bottom bar (EditorToolsBar)
  //   newBtn                                NEW: NewCraft (asks first if changes would be lost)
  //   loadBtn                               OPEN: OpenCraftDialog (CRAFT_FILES; OpenCraft,
  //                                         RenameCraftFile, DeleteCraftFile)
  //   saveBtn                               SAVE: SaveCraftDialog (RenameCraft,
  //                                         SetCraftDescription, SaveCraft)
  //   shipNameField                         the craft's name here; set in the save dialog (Apply)
  //                                         at any time, an empty craft too (EDIT-9)
  //   shipDescriptionField                  the save dialog
  //   (Ctrl-Z, Ctrl-Y; stock has no button) UNDO REDO: UndoCraft, RedoCraft
  //   launchBtn                             LAUNCH: the Launch dialog (launch/LaunchDialog: the
  //                                         document with a payload craft in each Payload
  //                                         part, SetLaunchDraft; LaunchMission)
  //   exitBtn                               EXIT: EditorAction EXIT (asks first if changes
  //                                         would be lost: leaving starts a new craft
  //                                         next time)
  //   partPanelBtn                          dropped: the parts list is the one panel
  //   actionPanelBtn                        dropped: Nova replaces action groups; none designed
  //   crewPanelBtn                          dropped: crew assignment is Nova's (EDIT-34, porting
  //                                         issue #38: designed, not built); stock's panel never
  //                                         had effect under Nova.Client
  //   cargoPanelBtn                         dropped: cargo modules are taken off Nova's parts
  //   switchEditorBtn, editorBtnStateToggle dropped: one list of crafts for both buildings
  //                                         (EDIT-61); the building is the one entered
  //   launchSiteSelector                    dropped: there is one site, the pad, chosen by
  //                                         nobody (EDIT-32)
  //   steamBtn                              dropped: Steam Workshop export of .craft files;
  //                                         craft files are the server's
  //   flagBrowserButton                     dropped: the document has no flag
  //
  // Nothing is optimistic: an action is one command, the bar holds still
  // until its answer, and a refusal is said under the bar in the server's
  // words.

  import Chip from '../common/Chip.svelte';
  import Modal from '../Modal.svelte';
  import OpenCraftDialog from '../craft/OpenCraftDialog.svelte';
  import SaveCraftDialog from '../craft/SaveCraftDialog.svelte';
  import LaunchDialog from '../launch/LaunchDialog.svelte';
  import type { CraftFilesModel } from '../../craft/model';
  import type { CraftStatus } from '../../staging/model';
  import type { EditorActionsModel } from './editor-actions.svelte';

  interface Props {
    files: CraftFilesModel;
    /** Whether the craft can be launched, and why not. */
    status: CraftStatus | undefined;
    /** KSP's editor's actions, shared with the bottom bar. */
    actions: EditorActionsModel;
  }
  let { files, status, actions }: Props = $props();

  // Through deriveds: the models may be handed over many times a second.
  const serverStatus = $derived(files.status);
  const stale = $derived(files.stale);
  const filePending = $derived(files.pending);
  const actionPending = $derived(actions.pending);
  const parts = $derived(files.parts);
  const name = $derived(files.name);
  const unsaved = $derived(files.unsaved);
  const savedFile = $derived(files.savedFile);
  const busy = $derived(filePending !== null || actionPending !== null);
  /** The craft document's commands can be sent. */
  const can = $derived(serverStatus === 'ready' && !stale && !busy);
  /** KSP's editor can be acted on: the server has the editor open. */
  const canAct = $derived(serverStatus === 'ready' && !busy);
  /** Something would be lost by replacing the craft or leaving. */
  const losing = $derived(parts > 0 && unsaved);

  type Dialog = 'open' | 'save' | 'new' | 'exit' | 'launch' | null;
  let dialog = $state<Dialog>(null);
  function show(d: Dialog): void {
    files.dismissRefusal();
    actions.dismissRefusal();
    dialog = d;
  }

  /** The craft as a file, in a few words. */
  const fileState = $derived(
    serverStatus === 'offline' ? 'No connection to nova-server'
    : parts === 0 ? 'Empty'
    : !unsaved && savedFile ? (savedFile === name ? 'Saved' : `Saved as ${savedFile}`)
    : savedFile ? 'Changed since saved'
    : 'Not saved yet',
  );

  const steps = (n: number): string => `${n} ${n === 1 ? 'step' : 'steps'}`;

  async function startNew(): Promise<void> {
    if (await files.newCraft()) dialog = null;
  }
  function askNew(): void {
    if (!losing) void startNew();
    else show('new');
  }
  async function leave(): Promise<void> {
    if (await actions.exit()) dialog = null;
  }
  function askExit(): void {
    if (!losing) void leave();
    else show('exit');
  }
  function step(back: boolean): void {
    dialog = null;
    void (back ? files.undo() : files.redo());
  }

  /** A refusal said under the bar: anything not said in an open dialog,
   *  or by the bottom bar (its own actions). */
  const barRefusal = $derived(
    (actions.refusal && actions.refusal.action === 'exit' ? actions.refusal.text : null)
    ?? (files.refusal && dialog !== 'open' && dialog !== 'save' ? files.refusal.text : null),
  );
  function dismiss(): void {
    actions.dismissRefusal();
    files.dismissRefusal();
  }
</script>

<!-- Drawn whatever the connection: stock's toolbar is hidden wherever this
     UI is installed, so with no server the player still sees the bar, with
     nothing it can do. -->
<header class="etb" aria-label="Editor toolbar" aria-busy={busy}>
  <button
    type="button"
    class="etb__cell etb__cell--craft"
    title={parts === 0 ? 'Name and describe the craft' : 'Name, describe and save the craft'}
    disabled={!can}
    onclick={() => show('save')}
  >
    <span class="etb__label">Craft <span class="etb__file" class:etb__file--changed={losing} role="status">{fileState}</span></span>
    <span class="etb__name">{name || 'Untitled'}</span>
  </button>

  <span class="etb__bezel" aria-hidden="true"></span>

  <div class="etb__cell">
    <span class="etb__label">History</span>
    <div class="etb__row">
      <Chip size="sm" label="Undo" aria-label="Undo" disabled={!can || files.undoSteps === 0} pending={filePending === 'undo'} title={files.undoSteps > 0 ? `Undo the last change to the craft (${steps(files.undoSteps)} back)` : 'Nothing to undo'} onclick={() => step(true)} />
      <Chip size="sm" label="Redo" aria-label="Redo" disabled={!can || files.redoSteps === 0} pending={filePending === 'redo'} title={files.redoSteps > 0 ? `Redo what was undone (${steps(files.redoSteps)} forward)` : 'Nothing to redo'} onclick={() => step(false)} />
    </div>
  </div>

  <div class="etb__cell">
    <span class="etb__label">File</span>
    <div class="etb__row">
      <Chip size="sm" label="New" aria-label="New" disabled={!can} pending={filePending === 'new' && dialog !== 'new'} title="Start a new, empty craft" onclick={askNew} />
      <Chip size="sm" label="Open" aria-label="Open" disabled={!can} title="Open a saved craft" onclick={() => show('open')} />
      <Chip size="sm" label="Save" aria-label="Save" disabled={!can || parts === 0} title={parts === 0 ? 'There is no craft to save yet' : 'Name, describe and save the craft'} onclick={() => show('save')} />
    </div>
  </div>

  <div class="etb__cell etb__cell--go">
    <Chip
      size="md"
      intent={status?.launchable ? 'ok' : 'idle'}
      label="Launch"
      aria-label="Launch"
      title={status?.launchable ? 'Set up the launch: the craft, its payloads, the mission' : status?.problem || 'Nothing to launch'}
      disabled={!canAct || !status?.launchable}
      onclick={() => show('launch')}
    />
    <Chip size="md" label="Exit" aria-label="Exit" title="Leave the editor for the space centre" disabled={!canAct} pending={actionPending === 'exit' && dialog !== 'exit'} onclick={askExit} />
  </div>
</header>

{#if barRefusal}
  <div class="etb__refusal" role="alert">
    <span class="etb__refusal-text">{barRefusal}</span>
    <Chip size="sm" label="Dismiss" aria-label="Dismiss" title="Dismiss" onclick={dismiss} />
  </div>
{/if}

<OpenCraftDialog open={dialog === 'open'} model={files} onClose={() => (dialog = null)} />
<SaveCraftDialog open={dialog === 'save'} model={files} onClose={() => (dialog = null)} />
<LaunchDialog open={dialog === 'launch'} launcher="" onClose={() => (dialog = null)} />

<Modal open={dialog === 'new'} size="dialog" title="New craft" onClose={() => (dialog = null)}>
  <div class="etb__ask">
    <p>Start a new craft? {name ? `"${name}"` : 'The craft'} has changes no file holds{savedFile ? ` (since it was saved as "${savedFile}")` : ''}. They are lost, with its undo history.</p>
    <div class="etb__ask-row">
      <Chip size="md" intent="warn" label="New craft" aria-label="New craft" disabled={!can} pending={filePending === 'new'} onclick={startNew} />
      <Chip size="md" label="Cancel" aria-label="Cancel" onclick={() => (dialog = null)} />
    </div>
  </div>
</Modal>

<Modal open={dialog === 'exit'} size="dialog" title="Leave the editor" onClose={() => (dialog = null)}>
  <div class="etb__ask">
    <p>Leave the editor? {name ? `"${name}"` : 'The craft'} has changes no file holds{savedFile ? ` (since it was saved as "${savedFile}")` : ''}. They are lost: the editor starts a new craft next time.</p>
    <div class="etb__ask-row">
      <Chip size="md" intent="warn" label="Leave" aria-label="Leave" disabled={!canAct} pending={actionPending === 'exit'} onclick={leave} />
      <Chip size="md" label="Cancel" aria-label="Cancel" onclick={() => (dialog = null)} />
    </div>
    {#if actions.refusal?.action === 'exit'}<p class="etb__ask-refusal" role="alert">{actions.refusal.text}</p>{/if}
  </div>
</Modal>

<style>
  /* The flight top bar's chassis (FlightTopBar .ftb): a fixed band the
     width of the viewport, cells divided by etched verticals. The rack
     docks below it (EditorVesselPanel, top 48 px). */
  .etb {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    display: flex;
    align-items: stretch;
    height: 48px;
    background: var(--bg-panel-strong);
    border-bottom: 1px solid var(--line-accent);
    box-shadow: 0 0 18px rgba(0, 0, 0, 0.55);
    color: var(--fg);
    font-family: var(--font-mono);
    user-select: none;
    z-index: 60;
    pointer-events: auto;
  }
  .etb__cell {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 4px;
    padding: 5px 10px;
    box-sizing: border-box;
    flex: 0 0 auto;
    border-left: 1px solid var(--line);
  }
  .etb__cell:first-child { border-left: none; }
  .etb__row {
    display: flex;
    align-items: center;
    gap: 3px;
  }
  .etb__label {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--fg-mute, var(--fg-dim));
    line-height: 1;
    height: 10px;
  }

  /* The craft: its name, and whether a file holds it. A button: it opens
     the save dialog, where the name and description are changed. */
  /* The one cell that gives way: on a narrow screen (1024 px) the name
     is cut short rather than LAUNCH and EXIT pushed off the edge. */
  .etb__cell--craft {
    flex: 0 1 240px;
    min-width: 96px;
    overflow: hidden;
    white-space: nowrap;
    appearance: none;
    background: transparent;
    border-top: 0;
    border-right: 0;
    border-bottom: 0;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }
  .etb__cell--craft:hover:not(:disabled) { background: rgba(126, 245, 184, 0.04); }
  .etb__cell--craft:disabled { cursor: default; }
  .etb__cell--craft .etb__label {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .etb__name {
    font-size: 13px;
    color: var(--fg);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .etb__file {
    letter-spacing: 0.12em;
    color: var(--fg-dim);
  }
  /* Something would be lost: brighter, not coloured; it is not a fault. */
  .etb__file--changed { color: var(--fg); }

  .etb__bezel {
    flex: 1 1 auto;
    align-self: center;
    height: 1px;
    margin: 0 6px;
    background: linear-gradient(to right, transparent 0, var(--line) 20%, var(--line) 80%, transparent 100%);
    opacity: 0.7;
  }
  .etb__cell--go {
    flex-direction: row;
    align-items: center;
    gap: 6px;
  }
  .etb :global(.nv-chip__label) { text-transform: uppercase; }

  .etb__refusal {
    position: fixed;
    top: 52px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 61;
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: min(720px, 90vw);
    padding: 4px 6px 4px 10px;
    background: var(--bg-panel-strong);
    border: 1px solid var(--warn);
    color: var(--warn);
    font-family: var(--font-mono);
    font-size: 10px;
    line-height: 1.35;
    pointer-events: auto;
  }
  .etb__refusal-text { flex: 1 1 auto; min-width: 0; }

  .etb__ask p { margin: 0 0 10px; line-height: 1.45; color: var(--fg); }
  .etb__ask-row { display: flex; gap: 6px; }
  .etb__ask-refusal { color: var(--warn) !important; margin-top: 8px !important; }
</style>
