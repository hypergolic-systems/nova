import { partDefFromWire } from '../craft/part-info';
// THE WIRE ADAPTER for the editor's craft. The only file in the app that
// knows the shape of nova-server's EDITOR_CRAFT payload and of the editor
// commands (proto/nova_topics.proto; specs/topic-protocol.md §5.4). If the
// contract changes, this is the edit.
//
//   craftFromWire(payload)   EditorCraft        -> CraftDoc
//   commandFor(intent, v)    StagingIntent      -> the command to send, for
//                            the editor's craft (v = 0) or a vessel in flight
//   vesselStagingFromWire(p) VesselStaging      -> LiveStagingDoc
//   loadoutCommand(...)      a tank loadout     -> the command to send
//   loadForEngineCommand(..) "load for engine"  -> the command to send
//   catalogFromWire(payload) Catalog            -> CatalogDoc (resources, tiers)
//   historyCommand(back)     undo / redo        -> the command to send
//   craftFilesFromWire(p), saveCraftCommand, openCraftCommand, newCraftCommand,
//   deleteCraftFileCommand, renameCraftFileCommand
//                            the server's craft files (CRAFT_FILES)
//   renameCraftCommand, describeCraftCommand   the open craft's name and description
//   tankFeedsCommand(...)    feed marks        -> the command to send

import type { CommandOp } from '@nova/topic-client/core';
import type { Catalog, CraftFiles, EditorCraft, VesselStaging } from '@nova/topic-client/proto';
import type { CatalogDoc } from '../loadout/model';
import type { CraftDoc, CraftFileEntry, DocStage, DocTank, LiveStagingDoc, StagingIntent } from './model';

export function craftFromWire(w: EditorCraft): CraftDoc {
  return {
    revision: w.revision.toString(),
    name: w.name,
    root: w.root,
    parts: w.parts.map((p) => ({
      id: p.id,
      parent: p.parent,
      name: p.name,
      title: p.title || p.name,
      stage: p.stage,
      stageable: p.stageable,
      engine: p.engine,
      decoupler: p.decoupler,
      command: p.command,
      symmetry: [...p.symmetry],
      tanks: p.tanks.map((t) => ({ resource: t.resource, capacity: t.capacity, tier: t.tier, amount: t.amount })),
      leavesWith: p.leavesWith,
      tankFeeds: [...p.tankFeeds],
      maxThrust: p.maxThrust,
      isp: p.isp,
      dryMass: p.dryMass,
      tankVolume: p.tankVolume,
      tankHolds: [...p.tankHolds],
      tanksUninitialised: p.tanksUninitialised,
      propellants: p.propellants.map((x) => ({ resource: x.resource, fraction: x.fraction })),
      solidMotor: p.solidMotor,
      tankEngines: [...p.tankEngines],
      tankLoadedFor: p.tankLoadedFor,
      tankFixed: p.tankFixed,
      ratedPower: p.ratedPower.map((r) => ({ kind: r.kind, watts: r.watts })),
      batteryCapacity: p.batteryCapacity,
      hasAntenna: p.hasAntenna,
      antennaRelay: p.antennaRelay,
      shape: { ...p.shape },
      seatTitles: [...p.seatTitles],
      hasLeg: p.hasLeg,
      legsExtended: p.legsExtended,
    })),
    stages: w.stages.map(stageFromWire),
    looseParts: w.looseParts,
    launchable: w.launchable,
    problem: w.problem,
    undoSteps: w.undoSteps,
    redoSteps: w.redoSteps,
    description: w.description,
    unsaved: w.unsaved,
    savedFile: w.savedFile,
    powerBudget: w.powerBudget
      ? { generation: w.powerBudget.generation, consumption: w.powerBudget.consumption, storage: w.powerBudget.storage }
      : undefined,
    thermalBudget: w.thermalBudget
      ? {
          made: w.thermalBudget.made,
          rejectedVacuum: w.thermalBudget.rejectedVacuum,
          rejectedSunlit: w.thermalBudget.rejectedSunlit,
          coolantJ: w.thermalBudget.coolantJ,
          evaporators: w.thermalBudget.evaporators,
        }
      : undefined,
    previewProblem: w.previewProblem,
  };
}

function stageFromWire(s: EditorCraft['stages'][number]): DocStage {
  return {
    id: s.id,
    parts: [...s.parts],
    looseParts: s.looseParts,
    preview: s.preview ? { deltaV: s.preview.deltaV, twr: s.preview.twr, burnTime: s.preview.burnTime } : undefined,
  };
}

export function vesselStagingFromWire(w: VesselStaging): LiveStagingDoc {
  return {
    vessel: w.vessel,
    stages: w.stages.map(stageFromWire),
    next: w.next,
    previewProblem: w.previewProblem,
    burning: w.burning ? { deltaV: w.burning.deltaV, twr: w.burning.twr, burnTime: w.burning.burnTime } : undefined,
  };
}

/** The command for an intent: on the editor's craft with `vessel` 0, on
 *  that vessel's stages in flight otherwise (topic protocol §5.7). */
export function commandFor(intent: StagingIntent, vessel = 0): CommandOp {
  switch (intent.kind) {
    case 'move-parts': {
      const to = intent.to;
      return {
        case: 'setPartStage',
        value: {
          parts: intent.parts,
          to: 'stage' in to ? { case: 'stage', value: to.stage }
            : 'newStageAt' in to ? { case: 'newStageAt', value: to.newStageAt }
            : { case: 'unstaged', value: true },
          vessel,
        },
      };
    }
    case 'move-stage':
      return { case: 'moveStage', value: { stage: intent.stage, to: intent.to, vessel } };
    case 'add-stage':
      return { case: 'addStage', value: { at: intent.at, vessel } };
    case 'remove-stage':
      return { case: 'removeStage', value: { stage: intent.stage, vessel } };
  }
}

/** Set relay mode on or off for one or more antennas (COMM-17, COMM-18). */
export function setAntennaRelayCommand(parts: number[], relay: boolean, vessel = 0): CommandOp {
  return { case: 'setAntennaRelay', value: { parts, relay, vessel } };
}

/** Divide the tank volume of every part named the same way, each tank
 *  filled at launch to its amount; all or none. An empty list empties the
 *  tank: it is the player's, and nothing loads it. */
export function loadoutCommand(parts: number[], tanks: DocTank[]): CommandOp {
  return {
    case: 'setTankLoadout',
    value: { parts, tanks: tanks.map((t) => ({ resource: t.resource, capacity: t.capacity, tier: t.tier, amount: t.amount })), automatic: false },
  };
}

/** Return the tanks named to automatic loading: loaded for the engine
 *  that draws from them, or not loaded yet if none does; a part with
 *  fixed contents holds its definition's again. */
export function automaticLoadoutCommand(parts: number[]): CommandOp {
  return { case: 'setTankLoadout', value: { parts, tanks: [], automatic: true } };
}

/** Mark the tanks named as feeding these stages (stage numbers, as
 *  `DocPart.leavesWith` gives them); an empty list removes the marks. */
export function tankFeedsCommand(parts: number[], stages: number[]): CommandOp {
  return { case: 'setTankFeeds', value: { parts, stages } };
}

/** Load the tanks named for an engine that draws from them, in the
 *  proportions it burns: the engine named, or with 0 the one the server
 *  would choose (the first to fire). All or none. */
export function loadForEngineCommand(parts: number[], engine = 0): CommandOp {
  return { case: 'loadTanksForEngine', value: { parts, engine } };
}

export function catalogFromWire(w: Catalog): CatalogDoc {
  return {
    resources: w.resources.map((r) => ({
      name: r.name,
      abbreviation: r.abbreviation,
      density: r.density,
      cryogenic: r.cryogenic,
      boiloffPerSecond: r.boiloffPerSecond,
      fluid: r.fluid,
      insulation: r.insulation.map((i) => ({
        tier: i.tier,
        stages: i.stages.map((st) => ({ boiloffPerDay: st.boiloffPerDay, powerPerLitre: st.powerPerLitre, heatPerLitre: st.heatPerLitre })),
      })),
    })),
    // Indexed by tier on the wire; keyed by it here.
    tiers: w.insulation.map((i) => ({
      tier: i.tier,
      volumePenalty: i.volumePenalty,
      coolingMaxStage: i.coolingMaxStage,
      name: i.name,
      abbreviation: i.abbreviation,
      boiloffFraction: [...i.boiloffFraction],
    })),
    parts: new Map(w.parts.map((p) => [p.name, partDefFromWire(p)])),
  };
}

/** One step back in the document's history, or forward again. KSP's
 *  editor rebuilds its craft to match. */
export function historyCommand(back: boolean): CommandOp {
  return back ? { case: 'undoCraft', value: {} } : { case: 'redoCraft', value: {} };
}

export function craftFilesFromWire(w: CraftFiles): CraftFileEntry[] {
  return w.crafts.map((c) => ({
    name: c.name,
    parts: c.parts,
    stages: c.stages,
    dryMass: c.dryMass,
    loadedMass: c.loadedMass,
    description: c.description,
    savedAt: Number(c.savedAt),
    payloadSlots: c.payloadSlots,
    adapters: c.adapters,
    adapterDiameter: c.adapterDiameter,
  }));
}

/** Save the craft as a craft file; with no name, under its own. */
export function saveCraftCommand(name = ''): CommandOp {
  return { case: 'saveCraft', value: { name } };
}

/** Open a craft file as the document, replacing the open one. */
export function openCraftCommand(name: string): CommandOp {
  return { case: 'openCraft', value: { name } };
}

/** Delete a craft file. The craft in the editor is not touched. */
export function deleteCraftFileCommand(name: string): CommandOp {
  return { case: 'deleteCraftFile', value: { name } };
}

/** Give a craft file another name. Refused if that name is taken. */
export function renameCraftFileCommand(name: string, to: string): CommandOp {
  return { case: 'renameCraftFile', value: { name, to } };
}

/** Rename the craft in the editor (no file is touched). */
export function renameCraftCommand(name: string): CommandOp {
  return { case: 'renameCraft', value: { name } };
}

/** Set the description of the craft in the editor. */
export function describeCraftCommand(description: string): CommandOp {
  return { case: 'setCraftDescription', value: { description } };
}

/** A new, empty document. */
export function newCraftCommand(): CommandOp {
  return { case: 'newCraft', value: {} };
}
