<script lang="ts">
  // What a part is (EDIT-36, ENG-22): the old parts-list popup's content as
  // a view of one part definition from the server's catalogue. It knows
  // nothing of where it is shown or why: the editor opens it from the part
  // menu in the rack; the parts list's hover can host the same card once
  // the client reports which entry is pointed at.
  //
  //   SP-W 3x2 Photovoltaic Panels                     Close
  //   Solar panel                                    dry 25 kg
  //   Gives 150 W      When in full sun
  //   ─────
  //   Solar panel  in full sun
  //     Gives                                          150 W
  //   Not in the catalogue yet: …
  //
  // The headline figures are the one place set large: they are what a
  // player compares between two parts. No picture (the old popup's turning
  // 3-D preview is not built).

  import { PART_INFO_WAITING, type PartSheet } from '../../craft/part-info';
  import Button from '../../ui/Button.svelte';

  interface Props {
    sheet: PartSheet;
    onclose?: () => void;
  }
  let { sheet, onclose }: Props = $props();
</script>

<section class="pi" aria-label="Part information: {sheet.title}">
  <header class="pi__head">
    <h3 class="pi__title">{sheet.title}</h3>
    {#if onclose}<Button label="Close" onclick={onclose} />{/if}
  </header>
  <div class="pi__kind"><span>{sheet.kind}</span><span class="pi__mass">dry {sheet.dryMass}</span></div>
  {#if sheet.headline.length > 0}
    <dl class="pi__headline">
      {#each sheet.headline as f (f.label)}
        <div><dt>{f.label}</dt><dd>{f.value}</dd></div>
      {/each}
    </dl>
  {/if}
  {#each sheet.groups as g, i (`${g.label}${i}`)}
    <div class="pi__group">
      <div class="pi__glabel">{g.label}{#if g.hint}<span class="pi__hint">{g.hint}</span>{/if}</div>
      {#if g.figures.length > 0}
        <dl class="pi__figures">
          {#each g.figures as f (f.label)}
            <dt>{f.label}</dt><dd>{f.value}</dd>
          {/each}
        </dl>
      {/if}
      {#if g.propellants?.length}
        <div class="pi__props">
          <span class="pi__plabel">Burns, by volume</span>
          {#each g.propellants as p (p.code)}<span class="pi__prop"><b>{p.code}</b> {p.share}</span>{/each}
        </div>
      {/if}
    </div>
  {/each}
  <p class="pi__waiting">Not in the server's catalogue yet: {PART_INFO_WAITING.join(', ')}.</p>
</section>

<style>
  .pi { display: flex; flex-direction: column; gap: 2px; padding: 6px 0 8px; border-top: 1px solid var(--nv-rule); }
  .pi__head { display: flex; align-items: center; gap: 8px; min-height: var(--nv-row); }
  .pi__title { flex: 1 1 auto; min-width: 0; margin: 0; font-size: var(--nv-t-title); font-weight: 700; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .pi__kind { display: flex; color: var(--nv-fg-2); }
  .pi__mass { margin-left: auto; }
  /* The figures a player compares between parts: larger, side by side. */
  .pi__headline { display: flex; flex-wrap: wrap; gap: 4px 18px; margin: 4px 0 4px; }
  .pi__headline div { display: flex; flex-direction: column; }
  .pi__headline dt { color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .pi__headline dd { margin: 0; font-size: var(--nv-t-name); font-weight: 700; line-height: 1.15; }
  .pi__group { padding-top: 3px; border-top: 1px solid var(--nv-rule); }
  .pi__glabel { color: var(--nv-fg-2); line-height: var(--nv-row); }
  .pi__hint { margin-left: 6px; color: var(--nv-fg-3); font-size: var(--nv-t-micro); }
  .pi__figures { display: grid; grid-template-columns: auto 1fr; column-gap: var(--nv-s3); margin: 0 0 2px 10px; }
  .pi__figures dt { color: var(--nv-fg-2); }
  .pi__figures dd { margin: 0; text-align: right; }
  .pi__props { display: flex; flex-wrap: wrap; gap: 2px 10px; margin: 0 0 2px 10px; }
  .pi__plabel { color: var(--nv-fg-2); margin-right: auto; }
  .pi__waiting { margin: 4px 0 0; color: var(--nv-fg-3); font-size: var(--nv-t-micro); line-height: 1.35; }
</style>
