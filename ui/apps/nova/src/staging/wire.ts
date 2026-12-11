// THE WIRE ADAPTER for the editor's craft. The only file in the app that
// knows the shape of nova-server's EDITOR_CRAFT payload and of the editor
// commands (proto/nova_topics.proto; docs/topic-protocol.md §5.4). If the
// contract changes, this is the edit.
//
//   craftFromWire(payload)   EditorCraft        -> CraftDoc
//   commandFor(intent)       StagingIntent      -> the command to send
//   loadoutCommand(...)      a tank loadout     -> the command to send
//   catalogFromWire(payload) Catalog            -> CatalogDoc (resources, tiers)

import type { CommandOp } from '@nova/topic-client/core';
import type { Catalog, EditorCraft } from '@nova/topic-client/proto';
import type { CatalogDoc } from '../loadout/model';
import type { CraftDoc, DocTank, StagingIntent } from './model';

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
      tanks: p.tanks.map((t) => ({ resource: t.resource, capacity: t.capacity, tier: t.tier })),
      dryMass: p.dryMass,
      tankVolume: p.tankVolume,
      tankHolds: [...p.tankHolds],
    })),
    stages: w.stages.map((s) => ({ id: s.id, parts: [...s.parts], looseParts: s.looseParts })),
    looseParts: w.looseParts,
    launchable: w.launchable,
    problem: w.problem,
  };
}

export function commandFor(intent: StagingIntent): CommandOp {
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
        },
      };
    }
    case 'move-stage':
      return { case: 'moveStage', value: { stage: intent.stage, to: intent.to } };
    case 'add-stage':
      return { case: 'addStage', value: { at: intent.at } };
    case 'remove-stage':
      return { case: 'removeStage', value: { stage: intent.stage } };
  }
}

/** Divide the tank volume of every part named the same way, all or none;
 *  an empty list restores their default. */
export function loadoutCommand(parts: number[], tanks: DocTank[]): CommandOp {
  return {
    case: 'setTankLoadout',
    value: { parts, tanks: tanks.map((t) => ({ resource: t.resource, capacity: t.capacity, tier: t.tier })) },
  };
}

export function catalogFromWire(w: Catalog): CatalogDoc {
  return {
    resources: w.resources.map((r) => ({
      name: r.name,
      abbreviation: r.abbreviation,
      density: r.density,
      cryogenic: r.cryogenic,
      boiloffPerSecond: r.boiloffPerSecond,
    })),
    // Indexed by tier on the wire; keyed by it here.
    tiers: w.insulation.map((i) => ({ tier: i.tier, volumePenalty: i.volumePenalty, coolingMaxStage: i.coolingMaxStage })),
  };
}
