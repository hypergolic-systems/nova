// The editor's craft, from nova-server, for as long as the calling
// component is mounted: the document (EDITOR_CRAFT) and the catalogue
// (CATALOG), the staging stack's model and the tank loadout's, and their
// commands with pending and refused states.
//
// Nothing is optimistic. A command's effect is in the frame that precedes
// its result (specs/topic-protocol.md §8), so the stack redraws from the
// server's document and the control is released in the same step.

import { CatalogTopic, CraftFilesTopic, EditorCraftTopic, describeFailure } from '@nova/topic-client/core';
import { useCommands, useNovaConnection, useTopic } from '@nova/topic-client/svelte';
import { fromNovaServer } from '../util/server-mode';
import { buildStaging, craftStatus, feedStages } from './build';
import { engineGroups, tankGroups } from '../loadout/build';
import type { CraftAction, CraftFilesModel } from '../craft/model';
import type { LoadoutModel } from '../loadout/model';
import type { CraftDoc, CraftStatus, StagingModel, StagingOps, StagingStatus } from './model';
import { catalogFromWire, commandFor, craftFilesFromWire, craftFromWire, historyCommand, automaticLoadoutCommand, deleteCraftFileCommand, describeCraftCommand, renameCraftCommand, renameCraftFileCommand, tankFeedsCommand, loadForEngineCommand, loadoutCommand, newCraftCommand, openCraftCommand, saveCraftCommand } from './wire';

export interface EditorCraft {
  /** Undefined until the server has a document open and has sent it. */
  readonly doc: CraftDoc | undefined;
  readonly status: CraftStatus | undefined;
  readonly staging: StagingModel;
  /** The staging commands, on the document. */
  readonly stagingOps: StagingOps;
  readonly loadout: LoadoutModel;
  /** The craft as a file and a history: undo, redo, new, open, save. */
  readonly files: CraftFilesModel;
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
    !fromNovaServer(connection.current.status) ? 'offline'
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
    get deltaV() {
      return built?.deltaV;
    },
    get previewProblem() {
      return doc?.previewProblem ?? '';
    },
    get busy() {
      return commands.busy;
    },
    get refusal() {
      return refusal;
    },
  };
  const stagingOps: StagingOps = {
    act(intent) {
      void commands.run(KEY, commandFor(intent));
    },
    dismissRefusal: () => commands.dismiss(),
    highlight: (parts) => opts.highlight?.(parts),
  };

  // The tank loadout: the same document, its own commands. A change to
  // one tank does not hold the staging stack still, nor the reverse.
  const catalogTopic = useTopic(CatalogTopic);
  const catalog = $derived(catalogTopic.data ? catalogFromWire(catalogTopic.data) : undefined);
  const tanks = $derived(doc ? tankGroups(doc) : []);
  const engines = $derived(doc ? engineGroups(doc) : []);
  const feeds = $derived(doc ? feedStages(doc) : []);
  const solidMotors = $derived(doc ? doc.parts.filter((p) => p.solidMotor).length : 0);
  const loads = useCommands();
  let sentTank = $state<string | null>(null);
  const loadRefusal = $derived(loads.failure ? { tank: loads.failure.key, text: describeFailure(loads.failure) } : null);

  const loadout: LoadoutModel = {
    get status() {
      return status;
    },
    get stale() {
      return topic.stale;
    },
    get tanks() {
      return tanks;
    },
    get catalog() {
      return catalog;
    },
    get pending() {
      return loads.busy ? sentTank : null;
    },
    get refusal() {
      return loadRefusal;
    },
    apply(tank, slices) {
      // One change at a time over the whole editor: the next is made
      // against the document the last one produced.
      if (loads.busy) return;
      sentTank = tank.key;
      void loads.run(tank.key, loadoutCommand(tank.parts, slices));
    },
    automatic(tank) {
      if (loads.busy) return;
      sentTank = tank.key;
      void loads.run(tank.key, automaticLoadoutCommand(tank.parts));
    },
    get feedStages() {
      return feeds;
    },
    setFeeds(tank, stages) {
      if (loads.busy) return;
      sentTank = tank.key;
      void loads.run(tank.key, tankFeedsCommand(tank.parts, stages));
    },
    get engines() {
      return engines;
    },
    get solidMotors() {
      return solidMotors;
    },
    loadForEngine(tank, engine) {
      if (loads.busy) return;
      sentTank = tank.key;
      void loads.run(tank.key, loadForEngineCommand(tank.parts, engine));
    },
    dismissRefusal: () => loads.dismiss(),
    highlight: (parts) => opts.highlight?.(parts),
  };

  // The craft as a file and as a history. One action at a time; each is
  // answered after the frames that show it.
  const fileList = useTopic(CraftFilesTopic);
  const savedCrafts = $derived(fileList.data ? craftFilesFromWire(fileList.data) : undefined);
  const filing = useCommands();
  let sentAction = $state<CraftAction | null>(null);
  const fileRefusal = $derived(filing.failure ? { action: filing.failure.key as CraftAction, text: describeFailure(filing.failure) } : null);
  function file(action: CraftAction, op: Parameters<typeof filing.run>[1]): Promise<boolean> {
    if (filing.busy) return Promise.resolve(false);
    sentAction = action;
    return filing.run(action, op);
  }

  const files: CraftFilesModel = {
    get status() {
      return status;
    },
    get stale() {
      return topic.stale;
    },
    get name() {
      return doc?.name ?? '';
    },
    get parts() {
      return doc?.parts.length ?? 0;
    },
    get undoSteps() {
      return doc?.undoSteps ?? 0;
    },
    get redoSteps() {
      return doc?.redoSteps ?? 0;
    },
    get description() {
      return doc?.description ?? '';
    },
    get unsaved() {
      return doc?.unsaved ?? false;
    },
    get savedFile() {
      return doc?.savedFile ?? '';
    },
    get files() {
      return savedCrafts;
    },
    get pending() {
      return filing.busy ? sentAction : null;
    },
    get refusal() {
      return fileRefusal;
    },
    undo: () => file('undo', historyCommand(true)),
    redo: () => file('redo', historyCommand(false)),
    newCraft: () => file('new', newCraftCommand()),
    save: (name) => file('save', saveCraftCommand(name ?? '')),
    open: (name) => file(`open:${name}`, openCraftCommand(name)),
    rename: (name) => file('rename', renameCraftCommand(name)),
    describe: (description) => file('describe', describeCraftCommand(description)),
    deleteFile: (name) => file(`delete:${name}`, deleteCraftFileCommand(name)),
    renameFile: (name, to) => file(`rename-file:${name}`, renameCraftFileCommand(name, to)),
    dismissRefusal: () => filing.dismiss(),
  };

  return {
    get doc() {
      return doc;
    },
    get status() {
      return doc ? craftStatus(doc) : undefined;
    },
    staging,
    stagingOps,
    loadout,
    files,
  };
}
