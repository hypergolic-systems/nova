import { describe, expect, it } from 'vitest';
import { fmtBurnTime, readoutFigures } from './readout';
import type { StageRow, StagingModel } from './model';

const stage = (id: number, deltaV: number, twr: number, fromHere: number, burnTime = 60): StageRow =>
  ({ id, index: 0, groups: [], partCount: 1, looseParts: 0, drops: [], preview: { deltaV, twr, burnTime }, deltaVFromHere: fromHere }) as unknown as StageRow;

const model = (o: Partial<StagingModel>): Pick<StagingModel, 'status' | 'stages' | 'next' | 'previewProblem' | 'burning'> => ({
  status: 'ready', stages: [], next: undefined, previewProblem: '', burning: undefined, ...o,
});

describe('the flight propulsion readout (STAGE-60)', () => {
  it('with nothing burning, shows the stage that fires next: its delta-v, burn time, what is left from its ignition, its TWR', () => {
    const f = readoutFigures(model({ stages: [stage(7, 1850, 1.624, 5750, 100), stage(3, 3900, 0.86, 3900)], next: 7 }));
    expect(f).toEqual({ of: 'next', stage: '1,850', burnTime: '1m 40s', total: '5,750', twr: '1.62', problem: '' });
  });

  it('while something burns, shows what is burning, and the delta-v left counts it and every stage after', () => {
    const f = readoutFigures(model({
      stages: [stage(7, 0, 0, 2678), stage(3, 2678, 1.49, 2678)],
      next: 7,
      burning: { deltaV: 1210, twr: 1.71, burnTime: 42 },
    }));
    expect(f).toEqual({ of: 'burning', stage: '1,210', burnTime: '42s', total: '3,888', twr: '1.71', problem: '' });
  });

  it('what burns on after the last stage has fired still has its figures, and is all that is left', () => {
    const f = readoutFigures(model({ stages: [], next: undefined, burning: { deltaV: 640, twr: 0.4, burnTime: 3700 } }));
    expect(f).toMatchObject({ of: 'burning', stage: '640', total: '640', burnTime: '1h 01m' });
  });

  it('follows the server\'s next stage, not the first in the list', () => {
    const f = readoutFigures(model({ stages: [stage(7, 1850, 1.6, 5750), stage(3, 3900, 0.86, 3900)], next: 3 }));
    expect(f.stage).toBe('3,900');
  });

  it('reads dashes with nothing left to fire or burning, or before the server has answered', () => {
    expect(readoutFigures(model({ stages: [stage(7, 1850, 1.6, 5750)], next: undefined })).of).toBe('none');
    expect(readoutFigures(model({ status: 'waiting', stages: [stage(7, 1850, 1.6, 5750)], next: 7, burning: { deltaV: 5, twr: 1, burnTime: 1 } })).total).toBe('—');
  });

  it('STAGE-52: passes on why there are no figures', () => {
    expect(readoutFigures(model({ previewProblem: 'no engine' })).problem).toBe('no engine');
  });

  it('writes burn times in seconds, minutes and hours', () => {
    expect([fmtBurnTime(0), fmtBurnTime(9.6), fmtBurnTime(65), fmtBurnTime(7260)]).toEqual(['—', '10s', '1m 05s', '2h 01m']);
  });
});
