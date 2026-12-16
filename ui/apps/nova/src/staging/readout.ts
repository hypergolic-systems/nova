// The flight propulsion readout's figures, from the server's stage figures
// for the flown vessel (VESSEL_STAGING; STAGE-60, STAGE-61): what is burning
// now while something is (its delta-v, thrust-to-weight and burn time),
// otherwise the stage that fires next; and the delta-v left in all.
// Nothing here is stock's: stock's delta-v is switched off under Nova.

import { fmtDeltaV, fmtTwr, type StagingModel } from './model';

export interface ReadoutFigures {
  /** Whose figures `stage`, `twr` and `burnTime` are. */
  of: 'burning' | 'next' | 'none';
  /** That stage's delta-v, as the stack writes it. */
  stage: string;
  /** Its burn time at full throttle, "1m 40s"; '—' with none. */
  burnTime: string;
  /** The delta-v left from the next stage's ignition on. */
  total: string;
  twr: string;
  /** Why there are no figures (STAGE-52); '' otherwise. */
  problem: string;
}

export function readoutFigures(m: Pick<StagingModel, 'status' | 'stages' | 'next' | 'previewProblem' | 'burning'>): ReadoutFigures {
  const none: ReadoutFigures = { of: 'none', stage: '—', burnTime: '—', total: '—', twr: '—', problem: m.previewProblem };
  if (m.status !== 'ready') return none;
  const next = m.next !== undefined ? m.stages.find((s) => s.id === m.next) : undefined;
  const after = next?.deltaVFromHere ?? 0;
  const b = m.burning;
  if (b && b.deltaV > 0) {
    return {
      of: 'burning',
      stage: fmtDeltaV(b.deltaV),
      burnTime: fmtBurnTime(b.burnTime),
      total: fmtDeltaV(b.deltaV + after),
      twr: fmtTwr(b.twr),
      problem: m.previewProblem,
    };
  }
  if (!next) return none;
  return {
    of: 'next',
    stage: fmtDeltaV(next.preview?.deltaV),
    burnTime: fmtBurnTime(next.preview?.burnTime),
    total: fmtDeltaV(next.deltaVFromHere),
    twr: fmtTwr(next.preview?.twr),
    problem: m.previewProblem,
  };
}

/** A burn time as "42s", "1m 40s", "1h 05m"; a dash for none. */
export function fmtBurnTime(s: number | undefined): string {
  if (s === undefined || !Number.isFinite(s) || s <= 0) return '—';
  const t = Math.round(s);
  if (t < 60) return `${t}s`;
  if (t < 3600) return `${Math.floor(t / 60)}m ${String(t % 60).padStart(2, '0')}s`;
  return `${Math.floor(t / 3600)}h ${String(Math.floor((t % 3600) / 60)).padStart(2, '0')}m`;
}
