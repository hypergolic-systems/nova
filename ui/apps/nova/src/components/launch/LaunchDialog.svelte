<script lang="ts">
  // The Launch dialog (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md §6):
  // from the launch pad in the space centre (SpaceCentreHud) and from the
  // editor's LAUNCH (EditorToolbar), in the old Modal.
  //
  //   LAUNCH                                     Kerbal X
  //   [ VEHICLE ] [ PAYLOADS ] [ CREW ]
  //   Payload 1   top, Ø 2.5 m × 6.0 m, ≤ 4.2 t
  //     [ Mun Lander II            ▾ ]
  //     ⚠ 4.6 t: 0.4 t over this payload's mass
  //   ------------------------------------------------------------
  //   MISSION [ Mun Lander II on Kerbal X ]
  //
  // The Crew tab (crew seats design §3): one row per seat, titled seats
  // first, under its part; each a picker of the kerbals no other seat
  // holds. The server pre-fills them; the first pick sends every seat's
  // kerbal (`set_crew`), and a kerbal picked for a second seat leaves the
  // first. Its warnings never refuse.
  //
  //   MK1-3 COMMAND POD
  //   Pilot       ◉ flight        [ Jebediah Kerman · P   ▾ ]
  //   Engineer    ⚙ engineering   [ Bill Kerman · E       ▾ ]
  //   Payload 2 has no craft                          LAUNCH
  //
  // What is being set up is the server's (LAUNCH_SETUP): every change the
  // player makes is a SetLaunchDraft, and the slots, their checks, the
  // default name, the composed vehicle's figures and whether it can be
  // launched come back from the server and are drawn as they are. LAUNCH
  // sends LaunchMission with the same draft; the dialog closes when the
  // server has launched it and says the refusal otherwise. Closing it
  // clears the draft (SetLaunchDraft with none).
  //
  // `launcher`: null in the space centre (the player chooses a craft file
  // on the Vehicle tab); '' in the editor (the open document, not
  // changeable).

  import { CraftFilesTopic, LaunchSetupTopic, describeFailure } from '@nova/topic-client/core';
  import { useCommands, useTopic } from '@nova/topic-client/svelte';
  import Chip from '../common/Chip.svelte';
  import Subheading from '../common/Subheading.svelte';
  import Modal from '../Modal.svelte';
  import { craftFilesFromWire } from '../../staging/wire';
  import { fmtMass } from '../../util/format';
  import { consoleMark } from '../crew/seats';
  import {
    crewChoices,
    crewGroups,
    crewRows,
    draftWithCrew,
    draftWithName,
    draftWithPayload,
    payloadChoices,
    slotRows,
    vehicleChoices,
    vehicleStages,
    type CrewRow,
    type Draft,
  } from './launch-model';

  interface Props {
    open: boolean;
    launcher: string | null;
    onClose: () => void;
  }
  let { open, launcher, onClose }: Props = $props();

  const setupTopic = useTopic(LaunchSetupTopic);
  const fileList = useTopic(CraftFilesTopic);
  const commands = useCommands();
  const files = $derived(fileList.data ? craftFilesFromWire(fileList.data) : undefined);

  type Tab = 'vehicle' | 'payloads' | 'crew';
  let tab = $state<Tab>('vehicle');
  /** The craft file chosen in the space centre; kept between openings. */
  let chosen = $state<string | null>(null);
  /** The launcher the dialog is setting up: the editor's document (''),
   *  or the file chosen; null while none is. */
  const current = $derived(launcher === null ? chosen : launcher);
  let nameText = $state('');

  /** The server's setup, when it is of the launcher shown. */
  const setup = $derived.by(() => {
    const s = setupTopic.data;
    return s && current !== null && s.draft?.launcher === current ? s : undefined;
  });
  /** The draft as the server holds it, or a fresh one. */
  const draft = $derived<Draft | null>(
    current === null ? null
    : setup?.draft
      ? {
          launcher: setup.draft.launcher,
          payloads: [...setup.draft.payloads],
          name: setup.draft.name,
          crew: setup.draft.crew.map((p) => ({ slot: p.slot, part: p.part, seat: p.seat, kerbal: p.kerbal })),
          setCrew: setup.draft.setCrew,
        }
    : { launcher: current, payloads: [], name: '' },
  );
  const rows = $derived(setup ? slotRows(setup) : []);
  const stages = $derived(setup ? vehicleStages(setup) : []);
  const crew = $derived(setup ? crewGroups(crewRows(setup)) : []);
  const busy = $derived(commands.busy);
  const launching = $derived(commands.isPending('launch'));
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);

  function send(d: Draft): void {
    void commands.run('draft', { case: 'setLaunchDraft', value: { draft: d } });
  }

  // Each opening starts on its first tab, with the server told what is
  // being set up (it fills the slots with what last went up in them).
  let wasOpen = false;
  $effect.pre(() => {
    if (open && !wasOpen) {
      tab = launcher === null ? 'vehicle' : 'payloads';
      commands.dismiss();
      if (current !== null) {
        nameText = setup?.draft?.name ?? '';
        send({ launcher: current, payloads: setup?.draft ? [...setup.draft.payloads] : [], name: nameText });
      } else nameText = '';
    } else if (!open && wasOpen) {
      // Closed (cancelled, or launched): nothing is being set up, so the
      // server stops working the setup out for every edit.
      void commands.run('draft', { case: 'setLaunchDraft', value: {} });
    }
    wasOpen = open;
  });

  function chooseLauncher(name: string): void {
    if (!name || name === chosen) return;
    chosen = name;
    nameText = '';
    // The server fills its slots with what last went up in them.
    send({ launcher: name, payloads: [], name: '' });
  }
  function choosePayload(slot: number, craft: string): void {
    if (draft) send(draftWithPayload(draftWithName(draft, nameText), slot, craft));
  }
  function chooseKerbal(row: CrewRow, kerbal: string): void {
    if (draft && setup && kerbal !== row.kerbal) send(draftWithCrew(draftWithName(draft, nameText), setup, row, kerbal));
  }
  function commitName(): void {
    if (draft && nameText !== draft.name) send(draftWithName(draft, nameText));
  }
  async function launch(): Promise<void> {
    if (!draft) return;
    if (await commands.run('launch', { case: 'launchMission', value: { draft: draftWithName(draft, nameText) } })) onClose();
  }
  function textKey(e: KeyboardEvent): void {
    // Keys typed here are text, not game or page shortcuts.
    e.stopPropagation();
    if (e.key === 'Enter') commitName();
  }

  const subtitle = $derived(setup?.launcherTitle ?? (current ? current : ''));
  /** Why LAUNCH is dim: the server's reason, or what is missing here. */
  const problem = $derived(
    current === null ? 'Choose the vehicle to launch'
    : !setup ? (setupTopic.stale ? 'No connection to nova-server' : '')
    : setup.launchable ? ''
    : setup.problem,
  );
  const canLaunch = $derived(!!setup?.launchable && !busy && !setupTopic.stale);
</script>

<Modal {open} size="dialog" title="Launch" {subtitle} {onClose}>
  <section class="ld" aria-label="Launch" aria-busy={busy}>
    <div class="ld__tabs" role="tablist">
      <Chip kind="latch" size="sm" intent={tab === 'vehicle' ? 'ok' : 'idle'} label="Vehicle" aria-label="Vehicle" pressed={tab === 'vehicle'} onclick={() => (tab = 'vehicle')} />
      <Chip kind="latch" size="sm" intent={tab === 'payloads' ? 'ok' : 'idle'} label="Payloads" aria-label="Payloads" pressed={tab === 'payloads'} onclick={() => (tab = 'payloads')} />
      <Chip kind="latch" size="sm" intent={tab === 'crew' ? 'ok' : 'idle'} label="Crew" aria-label="Crew" pressed={tab === 'crew'} onclick={() => (tab = 'crew')} />
    </div>

    <div class="ld__page" role="tabpanel">
      {#if tab === 'vehicle'}
        {#if launcher === null}
          <label class="ld__field">
            <span class="ld__caption">Vehicle</span>
            {#if !files}
              <span class="ld__dim">Waiting for the list of saved crafts.</span>
            {:else if files.length === 0}
              <span class="ld__dim">No craft has been saved yet. Build one in the Vehicle Assembly Building.</span>
            {:else}
              <select class="ld__input" aria-label="Vehicle" value={chosen ?? ''} disabled={busy} onchange={(e) => chooseLauncher(e.currentTarget.value)}>
                {#if chosen === null}<option value="" disabled>choose a craft…</option>{/if}
                {#each vehicleChoices(files) as c (c.name)}
                  <option value={c.name}>{c.name} · {fmtMass(c.mass)}{c.kind ? ` · ${c.kind}` : ''}</option>
                {/each}
              </select>
            {/if}
          </label>
        {:else}
          <p class="ld__field"><span class="ld__caption">Vehicle</span><span class="ld__value">{setup?.launcherTitle || 'The craft in the editor'}</span></p>
        {/if}

        {#if setup && setup.stages.length > 0}
          <p class="ld__field"><span class="ld__caption">Mass at launch</span><span class="ld__value ld__num">{fmtMass(setup.mass)}</span></p>
          <div class="ld__cols" aria-hidden="true"><span>Stage</span><span>Δv m/s</span><span>TWR</span></div>
          <ul class="ld__stages" aria-label="Stages">
            {#each stages as s (s.stage)}
              <li class="ld__stage"><span class="ld__num">{s.stage}</span><span class="ld__num">{s.deltaV}</span><span class="ld__num">{s.twr}</span></li>
            {/each}
          </ul>
        {:else if current !== null}
          <p class="ld__dim">No figures while it cannot be put together.</p>
        {/if}
      {:else if tab === 'payloads'}
        {#if current === null}
          <p class="ld__dim">Choose the vehicle first.</p>
        {:else if !setup}
          <p class="ld__dim">Waiting for nova-server.</p>
        {:else if rows.length === 0}
          <p class="ld__dim">{setup.launcherTitle} has no Payload part: it is launched as it is.</p>
        {:else}
          <ul class="ld__slots">
            {#each rows as r, i (r.slot)}
              <li class="ld__slot">
                <div class="ld__slot-head"><span class="ld__slot-label">{r.label}</span><span class="ld__dim">({r.contract})</span></div>
                <select class="ld__input" aria-label={r.label} value={r.craft} disabled={busy || !files} onchange={(e) => choosePayload(r.slot, e.currentTarget.value)}>
                  <option value="">choose a craft…</option>
                  {#each payloadChoices(files ?? [], setup.slots[i]) as c (c.name)}
                    <option value={c.name}>{c.name}{c.missing ? ' (no such payload craft)' : ` · ${fmtMass(c.mass)}`}</option>
                  {/each}
                </select>
                {#each r.warnings as w}
                  <p class="ld__warn" role="status">⚠ {w}</p>
                {/each}
              </li>
            {/each}
          </ul>
          {#if files && payloadChoices(files, { craft: '', massKg: 0 }).length === 0}
            <p class="ld__dim">No payload craft has been saved: a payload craft has one Payload Adapter and no Payload part.</p>
          {/if}
        {/if}
      {:else if current === null}
        <p class="ld__dim">Choose the vehicle first.</p>
      {:else if !setup}
        <p class="ld__dim">Waiting for nova-server.</p>
      {:else if crew.length === 0}
        <p class="ld__dim">{setup.launchable ? `${setup.launcherTitle} has no seats: it goes up uncrewed.` : 'No seats while it cannot be put together.'}</p>
      {:else}
        <div class="ld__crew">
          {#each crew as g, gi (gi)}
            <Subheading title={g.heading}>
              <ul class="ld__seats">
                {#each g.rows as r (`${r.slot}:${r.part}:${r.seat}`)}
                  <li class="ld__seat">
                    <span class="ld__seat-title">{r.title}</span>
                    <span class="ld__seat-console" class:ld__seat-console--none={!r.console}>{consoleMark(r.console)} {r.console}</span>
                    <select class="ld__input" aria-label="{r.title}, {r.payload ? `${r.payload} · ` : ''}{r.partTitle}" value={r.kerbal} disabled={busy} onchange={(e) => chooseKerbal(r, e.currentTarget.value)}>
                      {#each crewChoices(setup, r) as c (c.name)}
                        <option value={c.name}>{c.label}</option>
                      {/each}
                    </select>
                  </li>
                  {#each r.warnings as w}
                    <li class="ld__warn" role="status">⚠ {w}</li>
                  {/each}
                {/each}
              </ul>
            </Subheading>
          {/each}
        </div>
      {/if}
    </div>

    <footer class="ld__foot">
      <label class="ld__field">
        <span class="ld__caption">Mission</span>
        <input
          class="ld__input"
          aria-label="Mission name"
          bind:value={nameText}
          placeholder={setup?.defaultName ?? ''}
          spellcheck="false"
          disabled={current === null}
          onkeydown={textKey}
          onblur={commitName}
        />
      </label>
      <div class="ld__go">
        {#if refusal}
          <span class="ld__refusal" role="alert">{refusal}</span>
        {:else}
          <span class="ld__problem" role="status">{problem}</span>
        {/if}
        <Chip size="md" intent={canLaunch ? 'ok' : 'idle'} label="Launch" aria-label="Launch mission" title={canLaunch ? 'Launch the mission' : problem || 'Not ready'} disabled={!canLaunch} pending={launching} onclick={launch} />
      </div>
    </footer>
  </section>
</Modal>

<style>
  .ld { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
  .ld :global(.nv-chip__label) { text-transform: uppercase; }
  .ld__tabs { display: flex; gap: 4px; padding-bottom: 6px; border-bottom: 1px solid var(--line); }
  .ld__page { display: flex; flex-direction: column; gap: 6px; min-height: 160px; }
  .ld__dim { margin: 0; color: var(--fg-dim); line-height: 1.4; }
  .ld__field { display: flex; align-items: center; gap: 8px; margin: 0; min-height: 22px; }
  .ld__caption {
    flex: 0 0 112px;
    white-space: nowrap;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--fg-mute, var(--fg-dim));
  }
  .ld__value { color: var(--fg); font-size: 12px; }
  .ld__num { text-align: right; font-variant-numeric: tabular-nums; white-space: nowrap; }

  /* The stages as the staging stack numbers them, its figures beside. */
  .ld__cols, .ld__stage {
    display: grid;
    grid-template-columns: 48px 90px 60px;
    column-gap: 12px;
    align-items: center;
  }
  .ld__cols {
    margin-top: 4px;
    font-family: var(--font-display);
    font-size: 9px;
    letter-spacing: 0.22em;
    text-transform: uppercase;
    color: var(--fg-mute, var(--fg-dim));
    line-height: 18px;
    border-bottom: 1px solid var(--line);
  }
  .ld__cols span { text-align: right; }
  .ld__stages { margin: 0; padding: 0; list-style: none; }
  .ld__stage { padding: 2px 0; border-bottom: 1px solid var(--line); color: var(--fg); }
  .ld__stage:last-child { border-bottom: 0; }

  .ld__slots { margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 8px; }
  .ld__slot { display: flex; flex-direction: column; gap: 3px; padding: 4px; border-bottom: 1px solid var(--line); }
  .ld__slot:last-child { border-bottom: 0; }
  .ld__slot-head { display: flex; align-items: baseline; gap: 8px; }
  .ld__slot-label { color: var(--fg); font-size: 12px; }
  .ld__warn { margin: 0; color: var(--warn); font-size: 10px; line-height: 1.35; }

  /* The Crew tab: title, console, picker; warnings under the row. */
  .ld__crew { display: flex; flex-direction: column; gap: 6px; }
  .ld__seats { margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 3px; }
  .ld__seat { display: grid; grid-template-columns: 112px 112px minmax(0, 1fr); column-gap: 8px; align-items: center; min-height: 22px; }
  .ld__seat-title { color: var(--fg); font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ld__seat-console { color: var(--fg-dim); font-size: 10px; white-space: nowrap; }
  .ld__seat-console--none { color: var(--fg-mute, var(--fg-dim)); }
  .ld__seats .ld__warn { padding-left: 120px; }

  .ld__input {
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
  .ld__input:focus { border-color: var(--accent-dim); }
  .ld__input:disabled { opacity: 0.55; }
  select.ld__input option { background: var(--bg-panel-strong, #0b1512); color: var(--fg); }

  .ld__foot { display: flex; flex-direction: column; gap: 6px; padding-top: 8px; border-top: 1px solid var(--line); }
  .ld__go { display: flex; align-items: center; gap: 8px; }
  .ld__problem, .ld__refusal { flex: 1 1 auto; min-width: 0; font-size: 10px; line-height: 1.35; }
  .ld__problem { color: var(--fg-dim); }
  .ld__refusal { color: var(--warn); }
</style>
