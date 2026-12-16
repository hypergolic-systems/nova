<script lang="ts">
  // The card of the part pointed at in the parts browser (EDIT-36,
  // ENG-22): the part menu's sheet (PartSheet), with the part turning at
  // its head. It stands beside the browser, level with the tile, held
  // inside the viewport, and takes no pointer: it is only looked at.
  //
  // The turning part is Dragonglass's punch-through stream
  // (PREVIEW_STREAM_ID), mounted only while KSP says the stream shows this
  // part (`previewing`); before that, and wherever there is no stream, the
  // still picture or the placeholder.

  import { PunchThrough } from '@dragonglass/instruments';
  import type { PartDef } from '../../../craft/part-info';
  import PartSheet from '../PartSheet.svelte';
  import { PREVIEW_STREAM_ID } from './pictures';

  interface Props {
    def: PartDef;
    icon: string | undefined;
    previewing: boolean;
    /** Its left edge, and the top it is level with, in CSS pixels. */
    left: number;
    top: number;
  }
  let { def, icon, previewing, left, top }: Props = $props();

  const VIEWPORT_MARGIN = 12;

  let el = $state<HTMLDivElement | null>(null);
  let y = $state(VIEWPORT_MARGIN);
  $effect(() => {
    void def;
    const h = el?.getBoundingClientRect().height ?? 0;
    y = Math.max(VIEWPORT_MARGIN, Math.min(top, window.innerHeight - h - VIEWPORT_MARGIN));
  });
</script>

<div bind:this={el} class="pcard" style:left="{left}px" style:top="{y}px">
  <PartSheet {def}>
    {#snippet thumb()}
      {#if previewing}
        <PunchThrough id={PREVIEW_STREAM_ID} />
      {:else if icon}
        <img class="pcard__still" src={icon} alt="" draggable="false" />
      {:else}
        <span class="pcard__placeholder">◇</span>
      {/if}
    {/snippet}
  </PartSheet>
</div>

<style>
  .pcard {
    position: fixed;
    z-index: 1200;
    pointer-events: none;
  }
  .pcard__still {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .pcard__placeholder {
    width: 100%;
    height: 100%;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    color: var(--fg-mute);
    font-family: var(--font-display);
    font-size: 28px;
  }
</style>
