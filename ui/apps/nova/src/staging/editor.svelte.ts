// The editor's craft, from nova-server, for as long as the calling
// component is mounted: the document (EDITOR_CRAFT), the staging stack's
// model, and the staging commands with their pending and refused states.
//
// Nothing is optimistic. A command's effect is in the frame that precedes
// its result (docs/topic-protocol.md §8), so the stack redraws from the
// server's document and the control is released in the same step.

import { EditorCraftTopic, describeFailure } from '@nova/topic-client/core';
import { useCommands, useNovaConnection, useTopic } from '@nova/topic-client/svelte';
import { buildStaging, craftStatus } from './build';
import type { CraftDoc, CraftStatus, StagingModel, StagingStatus } from './model';
import { commandFor, craftFromWire } from './wire';

export interface EditorCraft {
  /** Undefined until the server has a document open and has sent it. */
  readonly doc: CraftDoc | undefined;
  readonly status: CraftStatus | undefined;
  readonly staging: StagingModel;
}

/** Every staging command runs under one key: the stack takes one change
 *  at a time, and each is answered in a few milliseconds. */
const KEY = 'staging';

export function useEditorCraft(opts: { highlight?: (parts: number[]) => void } = {}): EditorCraft {
  const connection = useNovaConnection();
  const topic = useTopic(EditorCraftTopic);
  const commands = useCommands();

  const doc = $derived(topic.data ? craftFromWire(topic.data) : undefined);
  const built = $derived(doc ? buildStaging(doc) : undefined);
  const status = $derived<StagingStatus>(
    connection.current.status === 'idle' || connection.current.status === 'rejected' ? 'offline'
    : doc ? 'ready'
    : topic.status === 'absent' ? 'none'
    : 'waiting',
  );
  const refusal = $derived(commands.failure ? describeFailure(commands.failure) : null);

  const staging: StagingModel = {
    mode: 'design',
    get status() {
      return status;
    },
    get stale() {
      return topic.stale;
    },
    get stages() {
      return built?.stages ?? [];
    },
    get unstaged() {
      return built?.unstaged ?? [];
    },
    get partCount() {
      return built?.partCount ?? 0;
    },
    get stageableCount() {
      return built?.stageableCount ?? 0;
    },
    get looseParts() {
      return doc?.looseParts ?? 0;
    },
    get busy() {
      return commands.busy;
    },
    get refusal() {
      return refusal;
    },
    act(intent) {
      void commands.run(KEY, commandFor(intent));
    },
    dismissRefusal: () => commands.dismiss(),
    highlight: (parts) => opts.highlight?.(parts),
  };

  return {
    get doc() {
      return doc;
    },
    get status() {
      return doc ? craftStatus(doc) : undefined;
    },
    staging,
  };
}
