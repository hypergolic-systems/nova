import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { CommandStoreSchema, PartNodeSchema, RampSchema, VesselCommsSchema, VesselStructureSchema } from '@nova/topic-client/proto';
import { commandFromServer } from './command-model';

const structure = create(VesselStructureSchema, { vessel: 2, parts: [create(PartNodeSchema, { id: 1, title: 'OKTO2' })] });
const comms = (value: number, rate: number, refill: number, authority = true) =>
  create(VesselCommsSchema, {
    vessel: 2,
    authority,
    stores: [create(CommandStoreSchema, {
      part: 1, capacity: 2000, refill, decay: 0.5, primary: true,
      held: create(RampSchema, { ut: 0, value, rate, min: 0, max: 2000 }),
    })],
  });

describe('stored commands from the server (CMD-8)', () => {
  it('a store running down says what it holds, its flows and when it is empty', () => {
    const m = commandFromServer(comms(1000, -0.5, 0), structure, 100);
    expect(m.stores[0]).toMatchObject({ title: 'OKTO2', bytes: 950, receive: 0, decay: 0.5, net: -0.5 });
    expect(m.stores[0].eta).toEqual({ to: 'empty', seconds: 1900 });
  });

  it('a store refilling says when it is full; a full one holds', () => {
    expect(commandFromServer(comms(1000, 99.5, 100), structure, 0).stores[0].eta).toEqual({ to: 'full', seconds: 1000 / 99.5 });
    expect(commandFromServer(comms(2000, 0, 100), structure, 0).stores[0].eta).toBeUndefined();
  });

  it('CMD-5: says when the vessel has lost its authority', () => {
    expect(commandFromServer(comms(0, 0, 0, false), structure, 0).authority).toBe(false);
  });
});
