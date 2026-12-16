// @vitest-environment happy-dom
// A procedural part's dimensions, from the part menu's "Shape…": one field
// per dimension of its definition, each committed value one SetPartShape;
// a value outside its range is not sent. On the in-memory mock.

import { mount, unmount } from 'svelte';
import { setNovaClient } from '@nova/topic-client/svelte';
import { EditorCraftTopic } from '@nova/topic-client/core';
import { afterEach, describe, expect, it } from 'vitest';
import { until } from '../../staging/test/driver';
import { mockClient } from '../../staging/test/mock';
import type { PartDef } from '../../craft/part-info';
import type { DocPart } from '../../staging/model';
import { SHAPES } from '../../../../../packages/topic-client/mock/craft';
import ShapePopup from './ShapePopup.svelte';

let cleanup: (() => void)[] = [];
afterEach(() => {
  for (const c of cleanup) c();
  cleanup = [];
});

async function open() {
  const m = mockClient('launcher');
  // Connected: the document has arrived.
  const doc = m.client.subscribe(EditorCraftTopic, undefined, () => {});
  await until('the document', () => doc.state.data !== undefined);
  setNovaClient(m.client);
  const payload = m.host.world.craft!.payloadSlots()[0];
  const part = { id: payload.id, name: 'NovaPayload', title: 'Payload', shape: {} } as unknown as DocPart;
  const def = {
    name: 'NovaPayload', title: 'Payload',
    shape: { kind: 'payload', dims: SHAPES.payload.map(([key, min, max, defaultValue]) => ({ key, min, max, defaultValue })) },
  } as unknown as PartDef;
  const target = document.createElement('div');
  document.body.appendChild(target);
  const app = mount(ShapePopup, { target, props: { part, def, x: 10, y: 10, onclose: () => {} } });
  cleanup.push(() => {
    unmount(app);
    target.remove();
    m.client.destroy();
  });
  return { ...m, target, shape: () => m.host.world.craft!.payloadSlots()[0].shape };
}

const field = (t: HTMLElement, label: string): HTMLInputElement => t.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!;
function commit(input: HTMLInputElement, value: string): void {
  input.value = value;
  input.dispatchEvent(new Event('change', { bubbles: true }));
}

describe('the shape popup', () => {
  it('has a field per dimension, with its unit, showing the definition\'s defaults', async () => {
    const { target } = await open();
    const labels = [...target.querySelectorAll('.shp__row')].map((r) => r.querySelector('.shp__label')!.textContent + '|' + r.querySelector('.shp__unit')!.textContent);
    expect(labels).toEqual(['Diameter|m', 'Length|m', 'Top taper|× length', 'Top taper end|× Ø', 'Bottom taper|× length', 'Bottom taper end|× Ø', 'Mass|kg']);
    expect(field(target, 'Diameter').value).toBe('2.5');
    expect(field(target, 'Mass').value).toBe('2000');
  });

  it('sends a committed value as one SetPartShape, and not one outside its range', async () => {
    const s = await open();
    commit(field(s.target, 'Diameter'), '3.75');
    await until('the shape', () => s.shape()?.diameter_m === 3.75);
    expect(s.sent).toEqual(['setPartShape']);
    commit(field(s.target, 'Length'), '40');
    await until('the note', () => s.target.querySelector('[role=status]') !== null);
    expect(s.target.querySelector('[role=status]')!.textContent).toBe('Length is between 0.25 and 20');
    expect(s.sent).toEqual(['setPartShape']);
    // Merged into what the fixture's Payload had.
    expect(s.shape()).toEqual({ mass_kg: 3000, diameter_m: 3.75 });
  });
});
