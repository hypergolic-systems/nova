import { describe, expect, it } from 'vitest';
import { readoutFigures } from './readout';
import type { StageRow, StagingModel } from './model';

const stage = (id: number, deltaV: number, twr: number, fromHere: number): StageRow =>
  ({ id, index: 0, groups: [], partCount: 1, looseParts: 0, drops: [], preview: { deltaV, twr }, deltaVFromHere: fromHere }) as unknown as StageRow;

const model = (o: Partial<StagingModel>): Pick<StagingModel, 'status' | 'stages' | 'next' | 'previewProblem'> => ({
  status: 'ready', stages: [], next: undefined, previewProblem: '', ...o,
});

describe('the flight propulsion readout (STAGE-60)', () => {
  it('shows the stage that fires next: its delta-v, what is left from its ignition, its TWR', () => {
    const f = readoutFigures(model({ stages: [stage(7, 1850, 1.624, 5750), stage(3, 3900, 0.86, 3900)], next: 7 }));
    expect(f).toEqual({ stage: '1,850', total: '5,750', twr: '1.62', problem: '' });
  });

  it('follows the server\'s next stage, not the first in the list', () => {
    const f = readoutFigures(model({ stages: [stage(7, 1850, 1.6, 5750), stage(3, 3900, 0.86, 3900)], next: 3 }));
    expect(f.stage).toBe('3,900');
  });

  it('reads dashes with nothing left to fire, or before the server has answered', () => {
    expect(readoutFigures(model({ stages: [stage(7, 1850, 1.6, 5750)], next: undefined })).stage).toBe('—');
    expect(readoutFigures(model({ status: 'waiting', stages: [stage(7, 1850, 1.6, 5750)], next: 7 })).total).toBe('—');
  });

  it('STAGE-52: passes on why there are no figures', () => {
    expect(readoutFigures(model({ previewProblem: 'no engine' })).problem).toBe('no engine');
  });
});
