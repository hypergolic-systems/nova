// The craft as a file and as a history: what the editor's craft bar and
// craft browser draw. Nothing here is the wire (staging/wire.ts).
//
// The server keeps the craft files (CRAFT_FILES) and the open document's
// history (undo_steps, redo_steps). The UI lists, opens, saves and steps;
// it holds no copy of either.

import type { CraftFileEntry, StagingStatus } from '../staging/model';

/** What is being asked of the server; `open:<name>` for a file. */
export type CraftAction = 'undo' | 'redo' | 'new' | 'save' | 'rename' | 'describe' | `open:${string}` | `delete:${string}` | `rename-file:${string}`;

export interface CraftFilesModel {
  /** As the staging stack's: why nothing can be done, or `ready`. */
  status: StagingStatus;
  stale: boolean;
  /** The open craft's name and how many parts it has. */
  name: string;
  parts: number;
  /** How many steps can be undone and redone from here. */
  undoSteps: number;
  redoSteps: number;
  /** What the player wrote about the craft. */
  description: string;
  /** The craft differs from what was last saved or opened: the server's word. */
  unsaved: boolean;
  /** The file it was last saved to or opened from; '' if none. */
  savedFile: string;
  /** The craft files, by name. Undefined until the server has sent the list. */
  files: CraftFileEntry[] | undefined;
  /** The action on its way; null when none is. */
  pending: CraftAction | null;
  /** Why the last action was not carried out. */
  refusal: { action: CraftAction; text: string } | null;
  /** Each resolves true when the server has done it (the document and
   *  the list already show it), false when it has not. */
  undo(): Promise<boolean>;
  redo(): Promise<boolean>;
  newCraft(): Promise<boolean>;
  /** Under this name; with none, under the craft's own. */
  save(name?: string): Promise<boolean>;
  open(name: string): Promise<boolean>;
  /** Rename the craft in the editor; no file is touched. */
  rename(name: string): Promise<boolean>;
  describe(description: string): Promise<boolean>;
  /** Delete a craft file, or give it another name. */
  deleteFile(name: string): Promise<boolean>;
  renameFile(name: string, to: string): Promise<boolean>;
  dismissRefusal(): void;
}

/** Whether a typed name could be a craft's: what the server accepts
 *  (not empty, at most 120 characters, no control characters, no space
 *  at either end). Returns why not, or ''. */
export function nameProblem(name: string): string {
  if (name === '') return 'A craft needs a name.';
  if (name !== name.trim()) return 'A name cannot begin or end with a space.';
  if ([...name].length > 120) return 'A name can be 120 characters at most.';
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f]/.test(name)) return 'A name cannot hold control characters.';
  return '';
}

/** The files a filter leaves: every word typed is somewhere in the name. */
export function filterFiles(files: CraftFileEntry[], filter: string): CraftFileEntry[] {
  const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
  return words.length === 0 ? files : files.filter((f) => words.every((w) => f.name.toLowerCase().includes(w)));
}
