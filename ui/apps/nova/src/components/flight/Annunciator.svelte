<script lang="ts">
  // The master caution. Top centre, and absent unless a warning or
  // caution somewhere in the fleet has not been acknowledged.
  //
  //   ▲ Dres Surveyor 2   Battery empty   4m 12s      [Show] [Acknowledge]  +2
  //
  // It names the vessel, what happens and when: enough to decide whether
  // to leave what you are doing. "Show" brings that vessel into the rack
  // without switching to it. Acknowledging removes it from here and
  // nowhere else: the tile stays lit and the fleet panel keeps it on top.
  // A new entry blinks three times and then holds steady.

  import { acknowledge, allNotices, hud, selectVessel } from '../../design/hud.svelte';
  import { noticeDue, noticeSeverity } from '../../design/model';
  import StatusMark from '../../ui/StatusMark.svelte';
  import { fmtEta } from '../../ui/format';

  const pending = $derived(
    allNotices().filter((n) => {
      if (hud.acked[n.id]) return false;
      const s = noticeSeverity(n, hud.ut);
      return s === 'warning' || s === 'caution';
    }),
  );
  const top = $derived(pending[0]);
  const sev = $derived(top ? noticeSeverity(top, hud.ut) : 'nominal');
  const vesselName = $derived(top ? (hud.world?.vessels[top.vesselId]?.name ?? '') : '');
  const flying = $derived(top?.vesselId === hud.world?.activeId);
</script>

{#if top}
  <div class="an nv" role="alert">
    {#key top.id + sev}
      <div class="an__bar an__bar--{sev} nv-attention">
        <StatusMark level={sev} size={12} />
        <span class="an__vessel">{vesselName}</span>
        <span class="an__title">{top.title}</span>
        <span class="an__eta">{noticeDue(top, hud.ut) ? 'now' : fmtEta(top.ut! - hud.ut)}</span>
      </div>
    {/key}
    <div class="an__actions nv-panel">
      {#if !flying}
        <button type="button" class="an__btn" onclick={() => selectVessel(top.vesselId)}>Show</button>
      {/if}
      <button type="button" class="an__btn" onclick={() => acknowledge(top.id)}>Acknowledge</button>
      {#if pending.length > 1}
        <button type="button" class="an__btn an__more" title="Open the fleet panel" onclick={() => (hud.watchOpen = true)}>
          +{pending.length - 1}
        </button>
      {/if}
    </div>
  </div>
{/if}

<style>
  .an {
    position: fixed;
    top: 8px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 61;
    display: flex;
    height: 28px;
    max-width: 46vw;
    box-shadow: var(--nv-edge);
    border-radius: var(--nv-radius);
  }
  .an__bar {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 12px;
    min-width: 0;
    color: var(--nv-on-ink);
    font-size: var(--nv-t-title);
    white-space: nowrap;
  }
  .an__bar :global(.sm) { color: var(--nv-on-ink); }
  .an__bar--warning { background: var(--nv-warning); }
  .an__bar--caution { background: var(--nv-caution); }
  .an__vessel { font-weight: 700; }
  .an__title { overflow: hidden; text-overflow: ellipsis; }
  .an__eta { font-weight: 700; margin-left: 4px; }
  .an__actions { display: flex; box-shadow: none; border-radius: 0; }
  .an__btn {
    padding: 0 10px;
    border: 0;
    border-left: 1px solid var(--nv-rule);
    background: none;
    color: var(--nv-select);
    font: inherit;
    cursor: pointer;
  }
  .an__btn:hover { background: var(--nv-raise); }
  .an__more { color: var(--nv-fg); font-weight: 700; }
</style>
