<script lang="ts">
  // NEW DATA PATH. The flight System / Communications section from
  // nova-server's VESSEL_COMMS topic (specs/design/comms.md COMM-16, COMM-17).
  //
  // Subscriptions follow the active vessel:
  //   SESSION           active vessel id
  //   VESSEL_STRUCTURE  part order and display titles
  //   VESSEL_COMMS      path-to-home summary + per-antenna status
  //
  // Chips send SetAntennaDeployed and SetAntennaRelay. A chip is held
  // pending until the server answers; refusals are shown in the server's words.

  import {
    SessionTopic,
    VesselCommsTopic,
    VesselStructureTopic,
    describeFailure,
  } from '@nova/topic-client/core';
  import { DeployState } from '@nova/topic-client/proto';
  import { useCommands, useTopic } from '@nova/topic-client/svelte';
  import { useStageOps } from '@dragonglass/telemetry/svelte';
  import { onDestroy } from 'svelte';
  import ComponentIcon from '../ComponentIcon.svelte';
  import Subheading from '../common/Subheading.svelte';
  import Chip from '../common/Chip.svelte';
  import { siPrefix, fmtMag } from '../../util/units';

  interface Props {
    hasContent?: boolean;
  }
  let { hasContent = $bindable(true) }: Props = $props();

  const commands = useCommands();
  const session = useTopic(SessionTopic);
  const vesselId = $derived(session.data?.activeVessel || undefined);
  const structure = useTopic(VesselStructureTopic, () => vesselId);
  const comms = useTopic(VesselCommsTopic, () => vesselId);

  const stageOps = useStageOps();
  function highlightOn(ids: readonly string[]): void { stageOps.setHighlightParts(ids); }
  function highlightOff(): void { stageOps.setHighlightParts([]); }
  onDestroy(() => stageOps.setHighlightParts([]));

  const titleByPart = $derived.by(() => {
    const map = new Map<number, string>();
    for (const p of structure.data?.parts ?? []) {
      map.set(p.id, p.title || p.name);
    }
    return map;
  });

  const antennas = $derived.by(() => {
    const list = comms.data?.antennas ?? [];
    return list.map((a) => {
      const deploy = a.deploy;
      const state = deploy?.state ?? DeployState.FIXED;
      const isDeployable = deploy !== undefined && state !== DeployState.FIXED;
      const isDeployed = !isDeployable || state === DeployState.EXTENDED || state === DeployState.RETRACTING;
      const isMoving = state === DeployState.EXTENDING || state === DeployState.RETRACTING;
      return {
        partId: a.part,
        partTitle: titleByPart.get(a.part) ?? `Part ${a.part}`,
        txPowerW: a.txPowerW,
        gain: a.gain,
        maxRateBps: a.maxRateBps,
        refDistanceM: a.refDistanceM,
        isDeployable,
        isDeployed,
        isMoving,
        deployState: state,
        isRetractable: deploy?.retractable ?? false,
        relayMode: a.relayMode,
        tripped: a.tripped,
        originating: a.originating,
        powerW: a.powerW,
      };
    });
  });

  const activeCount = $derived(antennas.reduce((n, a) => n + (a.isDeployed && !a.tripped ? 1 : 0), 0));
  const linkUp = $derived(comms.data?.hasPath ?? false);
  const linkRate = $derived(comms.data?.linkRateBps ?? 0);
  const linkMaxRate = $derived(comms.data?.linkMaxRateBps ?? 0);
  const bottleneck = $derived(comms.data?.bottleneckBps ?? 0);
  const slowestHop = $derived(comms.data?.slowestHop ?? '');
  const linkSnr = $derived(comms.data?.linkSnr ?? 0);
  const linkSnrFloor = $derived(comms.data?.linkSnrFloor ?? 0);
  const peerLabel = $derived(comms.data?.peerLabel ?? '');

  function rateBars(rateBps: number, maxRateBps: number): number {
    if (!Number.isFinite(rateBps) || rateBps <= 0) return 0;
    if (!Number.isFinite(maxRateBps) || maxRateBps <= 0) return 0;
    return Math.max(0, Math.min(5, Math.round(5 * Math.min(1, rateBps / maxRateBps))));
  }

  const bars = $derived(linkUp ? rateBars(linkRate, linkMaxRate) : 0);
  const linkPct = $derived(linkUp && linkMaxRate > 0 ? Math.round(100 * Math.min(1, linkRate / linkMaxRate)) : 0);

  function fmtRate(value: number): { mag: string; unit: string } {
    const abs = Math.abs(value);
    const p = siPrefix(abs);
    return { mag: fmtMag(abs / p.div), unit: p.letter + 'bps' };
  }
  function fmtDist(value: number): { mag: string; unit: string } {
    const p = siPrefix(value);
    return { mag: fmtMag(value / p.div), unit: p.letter + 'm' };
  }
  function fmtWatts(value: number): { mag: string; unit: string } {
    const p = siPrefix(value);
    return { mag: fmtMag(value / p.div), unit: p.letter + 'W' };
  }
  function formatSnrDb(snr: number): string {
    if (!Number.isFinite(snr) || snr <= 0) return '— dB';
    const db = 10 * Math.log10(snr);
    return (db >= 0 ? '+' : '') + db.toFixed(1) + ' dB';
  }

  function toggleDeploy(partId: number, extended: boolean): void {
    void commands.run(`ant-deploy:${partId}`, {
      case: 'setAntennaDeployed',
      value: { parts: [partId], extended },
    });
  }

  function toggleRelay(partId: number, relay: boolean): void {
    const v = vesselId;
    if (!v) return;
    void commands.run(`ant-relay:${partId}`, {
      case: 'setAntennaRelay',
      value: { parts: [partId], relay, vessel: v },
    });
  }

  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);

  $effect(() => {
    hasContent = antennas.length > 0;
  });
</script>

<section class="sys" class:sys--stale={comms.stale}>
  {#if antennas.length > 0}
  <Subheading title="Communications">
    {#snippet summary()}
      <span class="sys__chip"
            class:sys__rate-pos={linkUp}
            class:sys__rate-neg={!linkUp}>
        {linkUp ? 'LINKED' : 'DARK'}
      </span>
    {/snippet}

    <div class="sys__sub">
      <div class="link__status" class:link__status--up={linkUp}>
        <span class="link__lamp" aria-hidden="true"></span>
        <span class="link__state">{linkUp ? 'LINKED' : 'DARK'}</span>
        <span class="link__bars" aria-label={`${bars} of 5 bars`}>
          {#each [0, 1, 2, 3, 4] as i (i)}
            <span class="link__bar" class:link__bar--lit={bars > i}></span>
          {/each}
        </span>
        <span class="link__pct">{linkUp ? `${linkPct}%` : '—'}</span>
      </div>

      <dl class="link__readout">
        <dt>Peer</dt>
        <dd>{linkUp ? (peerLabel || '—') : '—'}</dd>
        <dt>SNR</dt>
        <dd>{formatSnrDb(linkSnr)}</dd>
        <dt>Noise Floor</dt>
        <dd>{formatSnrDb(linkSnrFloor)}</dd>
        <dt>Link</dt>
        <dd>{linkUp ? `${fmtRate(linkRate).mag} ${fmtRate(linkRate).unit}` : '—'}</dd>
        <dt>Bottleneck</dt>
        <dd title={slowestHop || undefined}>
          {linkUp ? `${fmtRate(bottleneck).mag} ${fmtRate(bottleneck).unit}` : '—'}
        </dd>
      </dl>

      {#if refusal}
        <p class="sys__refusal">
          <span>{refusal}</span>
          <button type="button" class="sys__dismiss" onclick={() => commands.dismiss()} aria-label="Dismiss">×</button>
        </p>
      {/if}

      <div class="ant">
        <div class="ant__head">
          <span class="ant__head-title">Antennas</span>
          <span class="ant__head-count" title={`${activeCount} of ${antennas.length} online`}>
            {activeCount}<em class="ant__head-of">/</em>{antennas.length}
          </span>
        </div>

        <ul class="ant__list">
          {#each antennas as a (a.partId)}
            {@const rate = fmtRate(a.maxRateBps)}
            {@const dist = fmtDist(a.refDistanceM)}
            {@const pow  = fmtWatts(a.txPowerW)}
            {@const draw = fmtWatts(a.powerW)}
            {@const statsTitle =
              `${rate.mag} ${rate.unit} at ${dist.mag} ${dist.unit}` +
              ` · gain ${fmtMag(a.gain)} · tx ${pow.mag} ${pow.unit}`}
            <li class="ant__row"
                class:ant__row--retracted={a.isDeployable && !a.isDeployed}
                class:ant__row--tripped={a.tripped}
                onmouseenter={() => highlightOn([String(a.partId)])}
                onmouseleave={highlightOff}
                role="presentation">

              <span class="ant__row-icon">
                <ComponentIcon kind="antenna" />
              </span>

              <div class="ant__row-stack">
                <span class="ant__row-name" title={a.partTitle}>
                  {a.partTitle}
                  {#if a.tripped}
                    <span class="ant__badge ant__badge--trip" title="Tripped offline due to power shortage">TRIP</span>
                  {:else if a.powerW > 0.005}
                    <span class="ant__badge ant__badge--draw" title={a.relayMode ? 'Relay draw' : 'Transmitting draw'}>
                      {draw.mag}{draw.unit}
                    </span>
                  {/if}
                </span>
                <span class="ant__row-stats" title={statsTitle}>
                  <span class="ant__stat">{rate.mag}<em>{rate.unit}</em></span>
                  <span class="ant__stat-sep">·</span>
                  <span class="ant__stat">{dist.mag}<em>{dist.unit}</em></span>
                  <span class="ant__stat-sep">·</span>
                  <span class="ant__stat ant__stat--mute">{pow.mag}<em>{pow.unit}</em></span>
                </span>
              </div>

              <span class="ant__ctls">
                <Chip
                  kind="latch"
                  intent={a.tripped ? 'warn' : a.relayMode ? 'ok' : 'idle'}
                  pressed={a.relayMode}
                  pending={commands.isPending(`ant-relay:${a.partId}`)}
                  label="RLY"
                  minWidth="38px"
                  aria-label={a.relayMode ? `Disable relay mode on ${a.partTitle}` : `Enable relay mode on ${a.partTitle}`}
                  title={a.relayMode
                    ? `Relay mode on (draws ${pow.mag} ${pow.unit}) — click to turn off`
                    : `Relay mode off (endpoint only) — click to relay for other vessels (${pow.mag} ${pow.unit})`}
                  onclick={(e) => { e.stopPropagation(); toggleRelay(a.partId, !a.relayMode); }}
                />
                {#if !a.isDeployable}
                  <span class="ant__static" title="Integrated / non-deployable antenna">FIX</span>
                {:else if a.isMoving}
                  <span class="ant__static ant__static--moving"
                        title={a.deployState === DeployState.EXTENDING ? 'Extending' : 'Retracting'}>
                    {a.deployState === DeployState.EXTENDING ? 'EXT…' : 'RET…'}
                  </span>
                {:else if a.isDeployed && !a.isRetractable}
                  <span class="ant__static ant__static--locked" title="Deployed (one-shot — cannot retract)">EXT</span>
                {:else}
                  <Chip
                    kind="latch"
                    intent={a.isDeployed ? 'ok' : 'idle'}
                    pressed={a.isDeployed}
                    pending={commands.isPending(`ant-deploy:${a.partId}`)}
                    label={a.isDeployed ? 'RET' : 'EXT'}
                    minWidth="42px"
                    aria-label={a.isDeployed ? `Retract ${a.partTitle}` : `Extend ${a.partTitle}`}
                    title={a.isDeployed ? 'Currently extended — click to retract' : 'Currently folded — click to extend'}
                    onclick={(e) => { e.stopPropagation(); toggleDeploy(a.partId, !a.isDeployed); }}
                  />
                {/if}
              </span>
            </li>
          {/each}
        </ul>
      </div>
    </div>
  </Subheading>
  {/if}
</section>

<style>
  .sys {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .sys--stale { opacity: 0.72; }

  .sys__chip {
    font-family: var(--font-mono);
    font-size: 11px;
    font-weight: 500;
    letter-spacing: 0.04em;
    font-variant-numeric: tabular-nums;
  }
  .sys__rate-pos { color: var(--accent); }
  .sys__rate-neg { color: var(--warn); }

  .sys__sub {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 6px 8px 8px;
  }

  .sys__refusal {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    margin: 0;
    padding: 4px 6px;
    font-size: 11px;
    color: var(--warn);
    background: rgba(255, 179, 71, 0.08);
    border-left: 2px solid var(--warn);
  }
  .sys__dismiss {
    background: none;
    border: none;
    color: inherit;
    cursor: pointer;
    font-size: 13px;
    line-height: 1;
    padding: 0 2px;
  }

  .link__status {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 5px 8px;
    background: rgba(255, 255, 255, 0.025);
    border: 1px solid var(--line-subtle);
  }
  .link__lamp {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--warn);
    box-shadow: 0 0 6px var(--warn);
  }
  .link__status--up .link__lamp {
    background: var(--accent);
    box-shadow: 0 0 6px var(--accent-glow);
  }
  .link__state {
    font-family: var(--font-display);
    font-size: 11px;
    letter-spacing: 0.14em;
    color: var(--text-primary);
  }
  .link__bars {
    display: inline-flex;
    align-items: flex-end;
    gap: 2px;
    height: 12px;
    margin-left: auto;
  }
  .link__bar {
    width: 3px;
    background: var(--line-strong);
  }
  .link__bar:nth-child(1) { height: 28%; }
  .link__bar:nth-child(2) { height: 46%; }
  .link__bar:nth-child(3) { height: 64%; }
  .link__bar:nth-child(4) { height: 82%; }
  .link__bar:nth-child(5) { height: 100%; }
  .link__bar--lit {
    background: var(--accent);
    box-shadow: 0 0 4px var(--accent-glow);
  }
  .link__pct {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-secondary);
    min-width: 30px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .link__readout {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 3px 10px;
    margin: 0;
    font-size: 11px;
  }
  .link__readout dt {
    color: var(--text-muted);
    text-transform: uppercase;
    letter-spacing: 0.08em;
    font-size: 10px;
  }
  .link__readout dd {
    margin: 0;
    text-align: right;
    font-family: var(--font-mono);
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .ant {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding-top: 4px;
    border-top: 1px solid var(--line-subtle);
  }
  .ant__head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
  }
  .ant__head-title {
    font-family: var(--font-display);
    font-size: 10px;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--text-muted);
  }
  .ant__head-count {
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }
  .ant__head-of {
    font-style: normal;
    color: var(--text-muted);
    margin: 0 1px;
  }

  .ant__list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .ant__row {
    display: grid;
    grid-template-columns: 14px minmax(0, 1fr) auto;
    align-items: center;
    gap: 6px;
    padding: 4px 5px;
    background: rgba(255, 255, 255, 0.02);
    border: 1px solid var(--line-subtle);
  }
  .ant__row--retracted { opacity: 0.62; }
  .ant__row--tripped { border-color: rgba(255, 179, 71, 0.45); }

  .ant__row-icon {
    color: var(--accent);
    display: inline-flex;
    align-items: center;
    justify-content: center;
  }
  .ant__row--retracted .ant__row-icon { color: var(--text-muted); }
  .ant__row--tripped .ant__row-icon { color: var(--warn); }

  .ant__row-stack {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 1px;
  }
  .ant__row-name {
    display: flex;
    align-items: center;
    gap: 5px;
    font-size: 11px;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .ant__badge {
    font-family: var(--font-mono);
    font-size: 9px;
    padding: 0 4px;
    border-radius: 2px;
    flex-shrink: 0;
  }
  .ant__badge--trip {
    color: var(--warn);
    background: rgba(255, 179, 71, 0.14);
    border: 1px solid rgba(255, 179, 71, 0.4);
  }
  .ant__badge--draw {
    color: var(--amber, #f5b971);
    background: rgba(245, 185, 113, 0.1);
  }
  .ant__row-stats {
    display: flex;
    align-items: baseline;
    gap: 4px;
    font-family: var(--font-mono);
    font-size: 10px;
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
  }
  .ant__stat em {
    font-style: normal;
    color: var(--text-muted);
    margin-left: 1px;
  }
  .ant__stat--mute { color: var(--text-muted); }
  .ant__stat-sep { color: var(--line-strong); }

  .ant__ctls {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  .ant__static {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: 42px;
    height: 20px;
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.06em;
    color: var(--text-muted);
    border: 1px solid var(--line-subtle);
  }
  .ant__static--locked {
    color: var(--accent);
    border-color: var(--line-accent);
  }
  .ant__static--moving {
    color: var(--text-secondary);
    border-style: dashed;
  }
</style>
