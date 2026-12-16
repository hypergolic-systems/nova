// What Nova's editor toolbar asks of KSP's editor: the tools, symmetry,
// angle snap, coordinate space, launch and exit. Each is one EditorAction
// command to nova-server, which passes it on to KSP (specs/topic-protocol.md
// §5.4, "The editor's toolbar"). Never through Dragonglass: what reaches
// the UI from KSP is only what the editor shows (./editor-state.ts).
//
// Nothing is optimistic. A tool lights when KSP says it is in hand, not
// when it is asked for; a control holds still while its command is out.

import { describeFailure, type CommandOp } from '@nova/topic-client/core';
import { useCommands } from '@nova/topic-client/svelte';
import { EditorActionKind, EditorTool } from '@nova/topic-client/proto';
import type { EditorToolName } from './editor-state';

export type ToolbarAction = 'tool' | 'symmetry' | 'method' | 'snap' | 'space' | 'launch' | 'exit';

export interface EditorActionsModel {
  /** The action on its way; null when none is. */
  readonly pending: ToolbarAction | null;
  /** Why the last one was not carried out, in the server's words. */
  readonly refusal: { action: ToolbarAction; text: string } | null;
  /** Each resolves true when the server has passed it on to KSP. */
  tool(tool: EditorToolName): Promise<boolean>;
  /** One step more symmetry, or one fewer. */
  symmetry(more: boolean): Promise<boolean>;
  /** Radial for mirror, or mirror for radial. */
  method(): Promise<boolean>;
  snap(): Promise<boolean>;
  space(): Promise<boolean>;
  launch(): Promise<boolean>;
  exit(): Promise<boolean>;
  dismissRefusal(): void;
}

const TOOLS: Record<EditorToolName, EditorTool> = {
  place: EditorTool.PLACE,
  offset: EditorTool.OFFSET,
  rotate: EditorTool.ROTATE,
  root: EditorTool.ROOT,
};

export function editorActionCommand(kind: EditorActionKind, arg = 0, part = ''): CommandOp {
  return { case: 'editorAction', value: { kind, arg, part } };
}

export function useEditorActions(): EditorActionsModel {
  const commands = useCommands();
  let sent = $state<ToolbarAction | null>(null);
  const refusal = $derived(commands.failure ? { action: commands.failure.key as ToolbarAction, text: describeFailure(commands.failure) } : null);
  function run(action: ToolbarAction, kind: EditorActionKind, arg = 0): Promise<boolean> {
    if (commands.busy) return Promise.resolve(false);
    sent = action;
    return commands.run(action, editorActionCommand(kind, arg));
  }
  return {
    get pending() {
      return commands.busy ? sent : null;
    },
    get refusal() {
      return refusal;
    },
    tool: (t) => run('tool', EditorActionKind.TOOL, TOOLS[t]),
    symmetry: (more) => run('symmetry', EditorActionKind.SYMMETRY, more ? 0 : 1),
    method: () => run('method', EditorActionKind.SYMMETRY_METHOD),
    snap: () => run('snap', EditorActionKind.ANGLE_SNAP),
    space: () => run('space', EditorActionKind.COORDINATE_SPACE),
    launch: () => run('launch', EditorActionKind.LAUNCH),
    exit: () => run('exit', EditorActionKind.EXIT),
    dismissRefusal: () => commands.dismiss(),
  };
}
