<script lang="ts">
  // One part in the parts browser: its still picture (KSP's, over
  // Dragonglass: NovaPartIcons) and its title. A part KSP has sent no
  // picture of (none yet, headless, no Dragonglass) shows the placeholder.

  interface Props {
    name: string;
    title: string;
    /** The still picture as a data URL; undefined: the placeholder. */
    icon: string | undefined;
    /** The card is open on this part. */
    pointed: boolean;
    onclick: () => void;
    onenter: (el: HTMLElement) => void;
    onleave: () => void;
  }
  let { name, title, icon, pointed, onclick, onenter, onleave }: Props = $props();

  let el = $state<HTMLButtonElement | null>(null);
</script>

<button
  bind:this={el}
  type="button"
  class="ptile"
  class:ptile--pointed={pointed}
  data-part={name}
  aria-label={title}
  onclick={(e) => {
    e.stopPropagation();
    onclick();
  }}
  onpointerenter={() => el && onenter(el)}
  onpointerleave={onleave}
>
  <span class="ptile__pic">
    {#if icon}
      <!-- No native drag: the click is the whole gesture. -->
      <img src={icon} alt="" draggable="false" />
    {:else}
      <span class="ptile__placeholder" aria-hidden="true">◇</span>
    {/if}
  </span>
  <span class="ptile__title">{title}</span>
</button>

<style>
  .ptile {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    min-width: 0;
    padding: 5px 3px 4px;
    background: rgba(126, 245, 184, 0.02);
    border: 1px solid var(--line);
    color: var(--fg-dim);
    font: inherit;
    cursor: pointer;
    transition: border-color 140ms ease, background 140ms ease, color 140ms ease;
  }
  .ptile:hover,
  .ptile--pointed {
    border-color: var(--line-accent);
    background: rgba(126, 245, 184, 0.07);
    color: var(--fg);
  }
  .ptile:focus-visible {
    outline: none;
    border-color: var(--accent);
  }
  .ptile__pic {
    width: 48px;
    height: 48px;
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .ptile__pic img {
    width: 100%;
    height: 100%;
    object-fit: contain;
    pointer-events: none;
  }
  .ptile__placeholder {
    width: 100%;
    height: 100%;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    background: rgba(4, 7, 16, 0.6);
    border: 1px solid var(--line);
    color: var(--fg-mute);
    font-family: var(--font-display);
    font-size: 16px;
  }
  .ptile--pointed .ptile__placeholder {
    color: var(--accent);
    text-shadow: 0 0 6px var(--accent-glow);
  }
  .ptile__title {
    width: 100%;
    font-family: var(--font-mono);
    font-size: 9.5px;
    line-height: 1.2;
    letter-spacing: 0.02em;
    text-align: center;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: break-word;
    hyphens: auto;
  }
</style>
