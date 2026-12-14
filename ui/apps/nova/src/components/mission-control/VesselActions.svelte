<script lang="ts">
  // What can be done with the selected vessel from the tracking station.
  //
  //   [Fly]  [Rename]  [Recover]  [Terminate]
  //
  // Every button sends a command and waits: dashed while the server has
  // not answered, and if the answer is no, the reason appears underneath
  // in the server's words. Nothing changes on the click itself.
  //
  // Terminate asks once more, in place. It is the only action here that
  // cannot be undone by a quickload-free player, and a modal over the
  // map would be more ceremony than a second, differently placed click.

  import { commandKey, hud, sendFleet } from '../../design/hud.svelte';
  import type { FleetCommand, VesselSummary } from '../../design/model';
  import Button from '../../ui/Button.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import TextField from '../../ui/TextField.svelte';

  interface Props {
    vessel: VesselSummary;
  }
  let { vessel }: Props = $props();

  let mode = $state<'idle' | 'rename' | 'terminate'>('idle');
  let name = $state('');
  let field = $state<HTMLInputElement | null>(null);

  // A different vessel: put away whatever was half-done for the last one.
  $effect(() => {
    void vessel.id;
    mode = 'idle';
  });

  const key = (op: FleetCommand['op']): string => commandKey({ op, vessel: vessel.id });
  const pending = (op: FleetCommand['op']): boolean => !!hud.pending[key(op)];
  const off = (op: FleetCommand['op']): string | undefined => hud.unavailable[op];
  const refusal = $derived(
    hud.refusal && hud.refusal.key.endsWith(`:${vessel.id}`) ? hud.refusal.message : null,
  );

  function send(cmd: FleetCommand): void {
    sendFleet(cmd).then(
      () => (mode = 'idle'),
      () => {},
    );
  }

  function startRename(): void {
    name = vessel.name;
    mode = 'rename';
    queueMicrotask(() => {
      field?.focus();
      field?.select();
    });
  }
</script>

<div class="va">
  {#if mode === 'rename'}
    <div class="va__row">
      <span class="va__grow">
        <TextField
          bind:value={name}
          bind:el={field}
          label="Vessel name"
          disabled={pending('rename')}
          onenter={() => send({ op: 'rename', vessel: vessel.id, name })}
          onescape={() => (mode = 'idle')}
        />
      </span>
      <Button primary label="Rename" pending={pending('rename')} onclick={() => send({ op: 'rename', vessel: vessel.id, name })} />
      <Button label="Cancel" onclick={() => (mode = 'idle')} />
    </div>
  {:else if mode === 'terminate'}
    <div class="va__row">
      <span class="va__grow va__ask">
        End {vessel.name}? It is removed from the programme and cannot be brought back.
      </span>
    </div>
    <div class="va__row">
      <Button primary label="Terminate {vessel.name}" pending={pending('terminate')} onclick={() => send({ op: 'terminate', vessel: vessel.id })} />
      <Button label="Keep it" onclick={() => (mode = 'idle')} />
    </div>
  {:else}
    <div class="va__row">
      <Button primary label="Fly" title={off('fly') ?? 'Take control of this vessel'} disabled={!!off('fly')} pending={pending('fly')} onclick={() => send({ op: 'fly', vessel: vessel.id })} />
      <Button label="Rename" title={off('rename')} disabled={!!off('rename')} onclick={startRename} />
      {#if vessel.recoverable}
        <Button label="Recover" title={off('recover') ?? 'Bring the vessel and its crew back to the space centre'} disabled={!!off('recover')} pending={pending('recover')} onclick={() => send({ op: 'recover', vessel: vessel.id })} />
      {/if}
      <span class="va__grow"></span>
      <Button label="Terminate" title={off('terminate')} disabled={!!off('terminate')} onclick={() => (mode = 'terminate')} />
    </div>
  {/if}
  <Refusal message={refusal} />
</div>

<style>
  .va {
    display: flex;
    flex-direction: column;
    gap: 5px;
    margin-top: 6px;
    padding-top: 6px;
    border-top: 1px solid var(--nv-rule);
  }
  .va__row { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .va__grow { flex: 1 1 auto; min-width: 0; }
  .va__ask { color: var(--nv-fg); line-height: 1.3; }
  /* The rack's buttons are row-sized; these are the rack's main actions. */
  .va :global(.b) { height: 22px; padding: 0 10px; font-size: var(--nv-t-body); line-height: 20px; }
</style>
