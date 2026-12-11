// What the player is pointing at in KSP's own UI: the vessel hovered in
// the stock tracking station or map view, the vessel selected there, and
// where stock's widgets are. The Nova mod publishes it as the Dragonglass
// topic `NovaVesselPointer`; design/model.ts is the contract.
//
// Nova never tracks a moving 3D position. The anchor here is where the
// hover started and does not change while the hover lasts.

import { getKsp } from '@dragonglass/telemetry/svelte';
import { topic } from '@dragonglass/telemetry/core';
import { VESSEL_POINTER_TOPIC, decodeVesselPointer, type VesselPointer, type VesselPointerWire } from './model';

export const VesselPointerTopic = topic<VesselPointerWire>(VESSEL_POINTER_TOPIC);

export const pointer = $state<VesselPointer>({ hovered: null, selectedId: '', keepOut: [] });

/** Replace the pointer state. The topic does this in the game; the dev
 *  sandbox's stock mock does it in a browser. */
export function setPointer(next: Partial<VesselPointer>): void {
  Object.assign(pointer, next);
}

let subscribed = false;

/** Follow the mod's topic for the life of the page. Costs nothing while
 *  the mod publishes nothing. */
export function followVesselPointer(): void {
  if (subscribed) return;
  subscribed = true;
  getKsp().subscribe(VesselPointerTopic, (frame) => {
    const next = decodeVesselPointer(frame);
    pointer.hovered = next.hovered;
    pointer.selectedId = next.selectedId;
    pointer.keepOut = next.keepOut;
  });
}
