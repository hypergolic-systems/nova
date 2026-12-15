// The `NovaEditorState` topic (./editor-state.ts) as reactive state, for
// the lifetime of the calling component. Subscribing costs nothing while
// the mod publishes nothing (a browser, a test): `current` stays null.

import { getKsp } from '@dragonglass/telemetry/svelte';
import { topic } from '@dragonglass/telemetry/core';
import { onDestroy } from 'svelte';
import { EDITOR_STATE_TOPIC, decodeEditorState, type EditorStateWire, type EditorToolState } from './editor-state';

export const EditorStateTopic = topic<EditorStateWire>(EDITOR_STATE_TOPIC);

export function useEditorState(): { readonly current: EditorToolState | null } {
  let current = $state<EditorToolState | null>(null);
  const unsubscribe = getKsp().subscribe(EditorStateTopic, (frame) => {
    current = decodeEditorState(frame);
  });
  onDestroy(unsubscribe);
  return {
    get current() {
      return current;
    },
  };
}
