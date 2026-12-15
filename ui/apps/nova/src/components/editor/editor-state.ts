// What stock's editor shows: its tool, symmetry, angle snap and coordinate
// space. KSP's visual state, published by the Nova mod as the Dragonglass
// topic `NovaEditorState` (plugins/Nova.Client/EditorActions.cs,
// EditorToolState; plugins/Nova.Client.Dragonglass/EditorStateTopic.cs) so
// that Nova's toolbar lights what is in effect. Read-only: the toolbar's
// actions go to nova-server (EditorAction), never to this topic.
//
// Wire format, positional JSON like every other in-game topic:
//
//   [tool, symmetry, mirror, snap, space] | null      (null: not in the editor)
//     tool      0 place, 1 offset, 2 rotate, 3 re-root
//     symmetry  how many parts a placement makes; 1 is none
//     mirror    0 radial, 1 mirror
//     snap      0 off, 1 on (angle snap)
//     space     0 nothing to set the axes of, 1 local, 2 absolute
//
// Sent when a value changes, never per frame.

export const EDITOR_STATE_TOPIC = 'NovaEditorState';

export type EditorStateWire = [tool: number, symmetry: number, mirror: 0 | 1, snap: 0 | 1, space: 0 | 1 | 2] | null;

export type EditorToolName = 'place' | 'offset' | 'rotate' | 'root';
export const EDITOR_TOOLS: readonly EditorToolName[] = ['place', 'offset', 'rotate', 'root'];

export interface EditorToolState {
  tool: EditorToolName;
  /** Parts a placement makes; 1: no symmetry. */
  symmetry: number;
  method: 'radial' | 'mirror';
  snap: boolean;
  /** The axes the coordinate-space toggle sets; null when nothing has any. */
  space: 'local' | 'absolute' | null;
}

/** A frame as the toolbar reads it; null for none, or for one that is not
 *  of this shape. */
export function decodeEditorState(frame: unknown): EditorToolState | null {
  if (!Array.isArray(frame) || frame.length < 5) return null;
  const [tool, symmetry, mirror, snap, space] = frame;
  if (![tool, symmetry, mirror, snap, space].every((n) => typeof n === 'number' && Number.isFinite(n))) return null;
  return {
    tool: EDITOR_TOOLS[tool] ?? 'place',
    symmetry: Math.max(1, Math.round(symmetry)),
    method: mirror === 1 ? 'mirror' : 'radial',
    snap: snap === 1,
    space: space === 1 ? 'local' : space === 2 ? 'absolute' : null,
  };
}
