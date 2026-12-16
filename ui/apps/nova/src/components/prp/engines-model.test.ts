import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
  EngineState,
  EngineStatusSchema,
  PartNodeSchema,
  VesselPropulsionSchema,
  VesselStructureSchema,
} from '@nova/topic-client/proto';
import { enginesFromServer } from './engines-model';

const structure = create(VesselStructureSchema, {
  vessel: 7,
  parts: [create(PartNodeSchema, { id: 5, name: 'liquidEngine', title: 'LV-T45 "Swivel"' }), create(PartNodeSchema, { id: 9, name: 'srb', title: 'RT-5 "Flea"' })],
});

const frame = (...engines: [number, EngineState, number, number, boolean?, boolean?][]) =>
  create(VesselPropulsionSchema, {
    vessel: 7,
    throttle: 1,
    engines: engines.map(([part, state, thrust, ratedThrust, solid, shutDown]) => create(EngineStatusSchema, { part, state, thrust, ratedThrust, solid: !!solid, shutDown: !!shutDown })),
  });

describe('the Propulsion section from the server (ENG-20)', () => {
  it('names every engine by title, with its state in a word and its thrust over its rating in kN', () => {
    const m = enginesFromServer(frame([5, EngineState.BURNING, 167_970, 215_000], [9, EngineState.OFF, 0, 162_910, true]), structure);
    expect(m.rows.map((r) => [r.title, r.label, r.thrustKn, r.ratedKn])).toEqual([
      ['LV-T45 "Swivel"', 'BURN', 167.97, 215],
      ['RT-5 "Flea"', 'OFF', 0, 162.91],
    ]);
    expect(m.burning).toBe(1);
  });

  it('ENG-16: a flamed-out engine is a caution, and is counted for the summary', () => {
    const m = enginesFromServer(frame([5, EngineState.FLAMED_OUT, 0, 215_000]), structure);
    expect(m.rows[0]).toMatchObject({ label: 'FLAME', zone: 'caution' });
    expect(m.flamedOut).toBe(1);
  });

  it('an idle engine is muted, an engine whose stage has not fired is drawn off', () => {
    const m = enginesFromServer(frame([5, EngineState.IDLE, 0, 215_000], [9, EngineState.OFF, 0, 162_910]), structure);
    expect(m.rows.map((r) => [r.zone, r.off])).toEqual([['cool', false], ['cool', true]]);
  });

  it('a frame for another vessel than the structure takes no titles from it', () => {
    const other = create(VesselStructureSchema, { vessel: 8, parts: structure.parts });
    expect(enginesFromServer(frame([5, EngineState.IDLE, 0, 1]), other).rows[0].title).toBe('Engine');
  });

  it('no frame, no engines', () => {
    expect(enginesFromServer(undefined, structure).rows).toEqual([]);
  });

  it('ENG-11: an ignited liquid engine offers STOP, a shut-down one START; a solid motor and an unstaged engine offer neither', () => {
    const m = enginesFromServer(frame(
      [5, EngineState.BURNING, 1, 215_000],
      [6, EngineState.OFF, 0, 215_000, false, true],
      [7, EngineState.OFF, 0, 215_000],
      [9, EngineState.BURNING, 1, 162_910, true],
    ), structure);
    expect(m.rows.map((r) => r.control)).toEqual([{ running: true }, { running: false }, undefined, undefined]);
    expect(m.rows[1].meaning).toMatch(/Shut down/);
  });
});
