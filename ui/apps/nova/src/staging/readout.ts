// The flight propulsion readout's figures, from the server's stage figures
// for the flown vessel (VESSEL_STAGING; STAGE-60, STAGE-61): the stage that
// fires next, what is left from its ignition on, and its thrust-to-weight.
// Nothing here is stock's: stock's delta-v is switched off under Nova.

import { fmtDeltaV, fmtTwr, type StagingModel } from './model';

export interface ReadoutFigures {
  /** The next stage's delta-v, as the stack writes it. */
  stage: string;
  /** The delta-v left from the next stage's ignition on. */
  total: string;
  twr: string;
  /** Why there are no figures (STAGE-52); '' otherwise. */
  problem: string;
}

export function readoutFigures(m: Pick<StagingModel, 'status' | 'stages' | 'next' | 'previewProblem'>): ReadoutFigures {
  const none = { stage: '—', total: '—', twr: '—', problem: m.previewProblem };
  if (m.status !== 'ready' || m.next === undefined) return none;
  const next = m.stages.find((s) => s.id === m.next);
  if (!next) return none;
  return {
    stage: fmtDeltaV(next.preview?.deltaV),
    total: fmtDeltaV(next.deltaVFromHere),
    twr: fmtTwr(next.preview?.twr),
    problem: m.previewProblem,
  };
}
