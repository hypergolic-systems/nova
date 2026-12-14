<script lang="ts">
  // The time deck: when things happen across the programme, and the
  // controls that move time toward them.
  //
  //   [Pause] [−] 1× [+]                 Next stop in 18m 00s: Tumbleweed, relay sets   [Warp to next stop]
  //   |──■──▲────◇──○──◇───┃────◇──────────○───────◇──────────────◇────
  //   now  1m     10m      1h        1d        10d        100d
  //   Warp stops for  ▲ warnings   [■ Cautions] [◇ Plans] [○ Advisories]
  //   ■  22m 00s  Tumbleweed       Relay sets, no link for 6h                             [Warp here]
  //   ◇   1h 07m  Mule 3           Docks with KSS Meridian         5m before it happens   [Warp here]
  //
  // The strip is the programme's horizon: every notice of every vessel
  // on the one log axis the rest of the UI uses. The magenta line on it
  // is where warp will stop, so the rule the player set is visible as a
  // place in time before they press anything.
  //
  // The list under it is exactly what warp stops for, in the order it
  // will stop. Changing the rules changes the list and moves the line.
  //
  // Warp is a command like any other. The buttons ask; the clock in the
  // top bar and the rate here change when the world says so.

  import { allNotices, hud, selectVessel, sendFleet, setStopRule, upcomingStop } from '../../design/hud.svelte';
  import { attentionUt, noticeDue, type Notice, type StopRules } from '../../design/model';
  import Button from '../../ui/Button.svelte';
  import Horizon from '../../ui/Horizon.svelte';
  import NoticeList from '../../ui/NoticeList.svelte';
  import Refusal from '../../ui/Refusal.svelte';
  import StatusMark from '../../ui/StatusMark.svelte';
  import { fmtEta, fmtEtaShort } from '../../ui/format';

  const notices = $derived(allNotices());
  const stop = $derived(upcomingStop());
  const warp = $derived(hud.warp);
  const warping = $derived(!hud.paused && (hud.rate > 1 || warp.targetUt !== null));

  const name = (id: string): string => hud.world?.vessels[id]?.name ?? 'Programme';

  // What warp stops for, in the order it will stop. What already wants
  // the player is not here: it is in the annunciator and named in the
  // fleet list, and warp has nothing left to stop for on its account
  // until it gets worse, which is an entry here.
  interface Entry { n: Notice; at: number }
  const agenda = $derived.by<Entry[]>(() => {
    const out: Entry[] = [];
    for (const n of notices) {
      const a = attentionUt(n, hud.ut, warp.rules);
      if (a) out.push({ n, at: a.ut });
    }
    return out.sort((a, b) => a.at - b.at);
  });
  const stopAt = $derived(new Map(agenda.map((e) => [e.n.id, e.at])));

  // The time column is when warp stops; the remark is how long that is
  // before the thing itself.
  function note(n: Notice): string | undefined {
    const at = stopAt.get(n.id);
    if (at === undefined || n.ut === null) return undefined;
    const lead = n.ut - at;
    const early = lead >= 1 ? `${fmtEtaShort(lead)} before it happens` : undefined;
    return n.alarm || n.kind === 'alarm' ? (early ? `alarm, ${early}` : 'alarm') : early;
  }

  const ladder = $derived(warp.ladder);
  const rung = $derived.by(() => {
    let i = 0;
    for (let k = 0; k < ladder.length; k++) if (ladder[k] <= hud.rate + 0.01) i = k;
    return i;
  });
  const rateText = $derived(`${Math.round(hud.rate).toLocaleString('en-US')}×`);

  const timeOff = $derived(hud.unavailable.setWarp);
  const send = (cmd: Parameters<typeof sendFleet>[0]): void => {
    sendFleet(cmd).catch(() => {});
  };

  const stopped = $derived.by(() => {
    const s = warp.stoppedBy;
    if (!s || warping) return null;
    const n = hud.world?.notices.find((x) => x.id === s.noticeId);
    return n ? { n, why: s.why } : null;
  });

  const refusal = $derived(
    hud.refusal && /^(setWarp|warpTo|warpToNextStop|stopWarp|setStopRules):/.test(hud.refusal.key) ? hud.refusal.message : null,
  );

  const RULES: { id: keyof StopRules; label: string; level: 'caution' | 'plan' | 'advisory'; title: string }[] = [
    { id: 'caution', label: 'Cautions', level: 'caution', title: 'Stop when a forecast becomes a caution' },
    { id: 'plan', label: 'Plans', level: 'plan', title: 'Stop ahead of burns, arrivals and windows you planned' },
    { id: 'advisory', label: 'Advisories', level: 'advisory', title: 'Stop for everything else the simulation forecasts' },
  ];

  const eta = (n: Notice): string => (noticeDue(n, hud.ut) ? 'now' : `in ${fmtEta(n.ut! - hud.ut)}`);
</script>

{#if hud.world}
  <section class="td nv nv-panel" aria-label="Time">
    <div class="td__bar">
      <div class="td__rate" class:td__rate--off={!!timeOff} title={timeOff}>
        <Button
          label={hud.paused ? 'Resume' : 'Pause'}
          disabled={!!timeOff}
          onclick={() => send({ op: 'setWarp', rate: hud.paused ? Math.max(1, hud.rate) : 0 })}
        />
        <Button title="Slower" disabled={!!timeOff || rung === 0 || hud.paused} onclick={() => send({ op: 'setWarp', rate: ladder[rung - 1] })}>
          <svg viewBox="0 0 8 8" width="8" height="8" aria-label="Slower"><path d="M1.5 4h5" stroke="currentColor" stroke-width="1.4" /></svg>
        </Button>
        <span class="td__x" class:td__x--warp={warping} class:td__x--paused={hud.paused}>
          {hud.paused ? 'Paused' : rateText}
        </span>
        <Button title="Faster" disabled={!!timeOff || rung >= ladder.length - 1 || hud.paused} onclick={() => send({ op: 'setWarp', rate: ladder[rung + 1] })}>
          <svg viewBox="0 0 8 8" width="8" height="8" aria-label="Faster"><path d="M1.5 4h5M4 1.5v5" stroke="currentColor" stroke-width="1.4" /></svg>
        </Button>
      </div>

      <p class="td__say">
        {#if warping}
          {#if stop}
            <span class="td__dim">Warp stops in</span> <b>{fmtEta(stop.ut - hud.ut)}</b>
            <span class="td__dim">for</span> <b>{name(stop.notice.vesselId)}</b>: {stop.notice.title}
          {:else}
            <span class="td__dim">Nothing ahead to stop for. Warp runs until you stop it.</span>
          {/if}
        {:else if stopped}
          <span class="td__dim">Warp stopped for</span> <b>{name(stopped.n.vesselId)}</b>: {stopped.n.title}, <b>{eta(stopped.n)}</b>
        {:else if stop}
          <span class="td__dim">Next stop in</span> <b>{fmtEta(stop.ut - hud.ut)}</b>:
          <b>{name(stop.notice.vesselId)}</b>, {stop.notice.title}
        {:else}
          <span class="td__dim">Nothing ahead that warp would stop for.</span>
        {/if}
      </p>

      <div class="td__go">
        {#if stopped && stopped.n.vesselId}
          <Button label="Show" onclick={() => selectVessel(stopped.n.vesselId)} />
        {/if}
        {#if warping}
          <Button primary label="Stop warp" disabled={!!timeOff} onclick={() => send({ op: 'stopWarp' })} />
        {:else}
          <Button
            primary
            label="Warp to next stop"
            title={timeOff}
            disabled={!!timeOff || !stop || hud.paused}
            onclick={() => send({ op: 'warpToNextStop' })}
          />
        {/if}
      </div>
    </div>

    <div class="td__strip">
      <Horizon {notices} ut={hud.ut} merge stopUt={stop?.ut ?? null} onpick={(n) => selectVessel(n.vesselId || null)} />
    </div>

    <div class="td__rules">
      <span class="td__dim">Warp stops for</span>
      <span class="td__always" title="Warp always stops for a warning, and for anything you set an alarm on">
        <StatusMark level="warning" size={9} /> warnings
      </span>
      {#each RULES as r (r.id)}
        <Button engaged={warp.rules[r.id]} title={r.title} onclick={() => setStopRule(r.id, !warp.rules[r.id])}>
          <span class="td__rule"><StatusMark level={r.level} size={9} />{r.label}</span>
        </Button>
      {/each}
    </div>

    {#if agenda.length > 0}
      <div class="td__agenda">
        <NoticeList
          notices={agenda.map((e) => e.n)}
          ut={hud.ut}
          limit={4}
          detail="none"
          vesselName={name}
          when={(n) => stopAt.get(n.id) ?? n.ut}
          {note}
          onpick={(n) => selectVessel(n.vesselId || null)}
        >
          {#snippet action(n)}
            {#if stopAt.has(n.id)}
              <Button
                label="Warp here"
                title={timeOff ?? 'Warp until this needs you'}
                disabled={!!timeOff || warping || hud.paused}
                onclick={() => send({ op: 'warpTo', ut: stopAt.get(n.id)!, notice: n.id })}
              />
            {/if}
          {/snippet}
        </NoticeList>
      </div>
    {/if}
    {#if refusal}<div class="td__refusal"><Refusal message={refusal} /></div>{/if}
  </section>
{/if}

<style>
  .td {
    position: fixed;
    bottom: 8px;
    /* Between the fleet panel (592 wide) and the rack (400 by default). */
    left: 616px;
    width: min(880px, calc(100vw / var(--nv-scale, 1) - 616px - 424px));
    z-index: 54;
    display: flex;
    flex-direction: column;
  }
  .td__bar { display: flex; align-items: center; gap: var(--nv-s3); padding: 6px var(--nv-s3) 4px; min-width: 0; }
  .td__rate { display: flex; align-items: center; gap: 4px; flex: 0 0 auto; }
  .td__x {
    min-width: 76px;
    padding: 0 6px;
    text-align: center;
    font-size: var(--nv-t-title);
    font-weight: 700;
    line-height: 20px;
  }
  /* Warp is a state the player set: lit magenta while on, as in the top bar. */
  .td__x--warp { background: var(--nv-plan); color: var(--nv-on-ink); border-radius: var(--nv-radius); }
  .td__x--paused { background: var(--nv-fg-2); color: var(--nv-on-ink); border-radius: var(--nv-radius); }
  .td__say {
    flex: 1 1 auto;
    min-width: 0;
    margin: 0;
    text-align: right;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .td__dim { color: var(--nv-fg-2); }
  .td__go { display: flex; gap: 6px; flex: 0 0 auto; }
  .td__bar :global(.b) { height: 22px; line-height: 20px; }
  .td__go :global(.b) { padding: 0 10px; font-size: var(--nv-t-body); }

  .td__strip { padding: 2px var(--nv-s3) 0; }

  .td__rules {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 4px var(--nv-s3) 6px;
    border-top: 1px solid var(--nv-rule);
    margin-top: 2px;
  }
  .td__always { display: inline-flex; align-items: center; gap: 4px; margin-right: 2px; }
  .td__rule { display: inline-flex; align-items: center; gap: 4px; }
  .td__agenda { padding: 0 var(--nv-s3) 6px; }
  .td__refusal { padding: 0 var(--nv-s3) 8px; }
</style>
