<script lang="ts">
  // The top of the vessel view: which vessel this is, where it is, and
  // its orbit. The same three lines at every depth and in every scene.
  //
  // Orbit lives here, not in a top bar, because it belongs to the vessel:
  // when the view shows a vessel other than the one being flown, this is
  // that vessel's orbit.

  import type { Snippet } from 'svelte';
  import { fmtDistance, fmtEta } from '../../ui/format';

  interface Props {
    name: string;
    /** "Station, 9 crew", "Probe", "Design". */
    who?: string;
    /** "Low Kerbin orbit". */
    situation?: string;
    /** Mission elapsed time, formatted. */
    met?: string;
    orbit?: {
      ap: number | null;
      pe: number | null;
      period: number | null;
      inclination: number | null;
    };
    /** Under the identity block: "not flying this", or what can be done
     *  with the vessel. */
    banner?: Snippet;
  }
  let { name, who, situation, met, orbit, banner }: Props = $props();

  const ap = $derived(orbit && orbit.ap !== null ? fmtDistance(orbit.ap) : null);
  const pe = $derived(orbit && orbit.pe !== null ? fmtDistance(orbit.pe) : null);
</script>

<header class="vh">
  <div class="vh__row">
    <h2 class="vh__name" title={name}>{name || 'No vessel'}</h2>
    {#if who}<span class="vh__who">{who}</span>{/if}
  </div>
  {#if situation || met}
    <div class="vh__row vh__row--sub">
      <span class="vh__situation">{situation}</span>
      {#if met}<span class="vh__met">{met}</span>{/if}
    </div>
  {/if}
  {#if ap || pe}
    <dl class="vh__orbit">
      {#if ap}<div><dt>Ap</dt><dd>{ap.text}<span class="nv-unit"> {ap.unit}</span></dd></div>{/if}
      {#if pe}
        <div class:vh__neg={orbit!.pe! < 0}>
          <dt>Pe</dt><dd>{pe.text}<span class="nv-unit"> {pe.unit}</span></dd>
        </div>
      {/if}
      {#if orbit?.period}<div><dt>T</dt><dd>{fmtEta(orbit.period)}</dd></div>{/if}
      {#if orbit?.inclination !== null && orbit?.inclination !== undefined}
        <div><dt>i</dt><dd>{orbit.inclination.toFixed(1)}°</dd></div>
      {/if}
    </dl>
  {/if}
  {#if banner}{@render banner()}{/if}
</header>

<style>
  .vh { padding: 10px var(--nv-s3) var(--nv-s2); display: flex; flex-direction: column; gap: 2px; }
  .vh__row { display: flex; align-items: baseline; justify-content: space-between; gap: var(--nv-s2); min-width: 0; }
  .vh__name {
    margin: 0;
    font-size: var(--nv-t-name);
    line-height: 20px;
    font-weight: 700;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .vh__who { flex: 0 0 auto; color: var(--nv-fg-2); white-space: nowrap; }
  .vh__row--sub { color: var(--nv-fg-2); }
  .vh__situation { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .vh__met { flex: 0 0 auto; white-space: nowrap; }
  .vh__orbit { display: flex; gap: var(--nv-s3); margin: 3px 0 0; white-space: nowrap; }
  .vh__orbit div { display: flex; align-items: baseline; gap: 4px; }
  .vh__orbit dt { color: var(--nv-fg-2); font-size: var(--nv-t-micro); }
  .vh__orbit dd { margin: 0; }
  /* A periapsis below the surface: the trajectory ends at the ground. */
  .vh__neg dd { color: var(--nv-fg-2); }
</style>
