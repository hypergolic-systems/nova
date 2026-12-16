import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
  InstrumentSchema,
  LayerStatusSchema,
  PartNodeSchema,
  RampSchema,
  ScienceStorageSchema,
  StoredFileSchema,
  TransmissionSchema,
  VesselScienceSchema,
  VesselStructureSchema,
} from '@nova/topic-client/proto';
import { scienceFromServer, subjectTitle } from './science-model';

const structure = create(VesselStructureSchema, {
  vessel: 5,
  parts: [create(PartNodeSchema, { id: 1, title: 'OKTO' }), create(PartNodeSchema, { id: 2, title: '2HOT Thermometer' })],
});
const layer = (name: string, bottom: number, top: number, stored: number, archived: number) =>
  create(LayerStatusSchema, { name, bottom, top, stored, archived });

describe('the Science section from the server (SCI-9)', () => {
  it('an instrument says where it is, each layer of the body with what is aboard and at home, and how many are sealed', () => {
    const m = scienceFromServer(create(VesselScienceSchema, {
      vessel: 5,
      instruments: [create(InstrumentSchema, {
        part: 2, experiment: 'atm-profile', enabled: true, body: 'Kerbin', layer: 'stratosphere',
        layers: [layer('troposphere', 1000, 18000, 0, 1), layer('stratosphere', 18000, 45000, 0.4, 0), layer('mesosphere', 45000, 70000, 0, 0)],
      })],
    }), structure, 0);
    const i = m.instruments[0];
    expect(i.title).toBe('2HOT Thermometer');
    expect(i.sealed).toBe(1);
    expect(i.layers.map((l) => [l.name, l.here])).toEqual([['troposphere', false], ['stratosphere', true], ['mesosphere', false]]);
  });

  it('a storage says what it holds; a file on its way home says how much has gone', () => {
    const m = scienceFromServer(create(VesselScienceSchema, {
      vessel: 5,
      storages: [create(ScienceStorageSchema, { part: 1, capacity: 10000, used: 1000, files: [create(StoredFileSchema, { subject: 'atm-profile@Kerbin:troposphere', complete: true })] })],
      sending: create(TransmissionSchema, { subject: 'atm-profile@Kerbin:troposphere', bytes: 1000, sent: create(RampSchema, { ut: 0, value: 0, rate: 250, min: 0, max: 1000 }) }),
    }), structure, 2);
    expect(m.storages[0]).toMatchObject({ title: 'OKTO', used: 1000, capacity: 10000, files: 1 });
    expect(m.sending).toEqual({ subject: 'atm-profile@Kerbin:troposphere', fraction: 0.5 });
  });

  it('names a subject as the player reads it', () => {
    expect(subjectTitle('atm-profile@Kerbin:troposphere')).toBe('Atmospheric profile · Kerbin · troposphere');
  });
});
