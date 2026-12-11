<script lang="ts">
  // What the server said when it refused a command, in its own words,
  // beside the control that sent it. Not a status colour: nothing is
  // wrong with the vessel, the player was told no.

  interface Props {
    message: string | null | undefined;
  }
  let { message }: Props = $props();
</script>

{#if message}
  <p class="rf" role="status"><span class="rf__lead">Not done.</span> {message}</p>
{/if}

<style>
  .rf { margin: 0; color: var(--nv-fg); line-height: 1.3; }
  .rf__lead { font-weight: 700; }
</style>
