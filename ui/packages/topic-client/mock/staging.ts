// TEMPORARY (see world.ts). A mock vessel's stages still to fire
// (VESSEL_STAGING, specs/topic-protocol.md §5.7) and the editor's four
// staging commands addressed to it. The figures are fixed per stage, not
// worked out: the mock has no burn.

import type { MessageInitShape } from '@bufbuild/protobuf';
import { VesselStagingSchema } from '../src/gen/nova_topics_pb';
import type { CraftError, StageTarget } from './craft';

export interface MockFigures {
  deltaV: number;
  twr: number;
  thrust: number;
  burnTime: number;
  startMass: number;
  endMass: number;
}

export interface MockStage {
  id: number;
  parts: number[];
  figures: MockFigures;
}

const NONE: MockFigures = { deltaV: 0, twr: 0, thrust: 0, burnTime: 0, startMass: 0, endMass: 0 };

const refused = (message: string): CraftError => ({ status: 'refused', message });
const invalid = (message: string): CraftError => ({ status: 'invalid', message });
const unknown = (message: string): CraftError => ({ status: 'unknown-target', message });

/** What a staging command needs to know of a part on the vessel. */
export interface StagedPart {
  title: string;
  stageable: boolean;
}

export class MockStaging {
  constructor(
    public stages: MockStage[],
    private nextId: number = stages.reduce((m, s) => Math.max(m, s.id), 0) + 1,
  ) {}

  /** The pieces' copy: the stages that hold any of `parts`, with only those. */
  keep(parts: ReadonlySet<number>): MockStaging {
    return new MockStaging(
      this.stages
        .map((s) => ({ ...s, parts: s.parts.filter((p) => parts.has(p)) }))
        .filter((s) => s.parts.length > 0),
      this.nextId,
    );
  }

  /** The first stage fires: it is gone. */
  fire(): MockStage | undefined {
    return this.stages.shift();
  }

  payload(vessel: number): MessageInitShape<typeof VesselStagingSchema> {
    return {
      vessel,
      stages: this.stages.map((s) => ({ id: s.id, parts: [...s.parts], looseParts: 0, preview: { ...s.figures } })),
      next: this.stages[0]?.id ?? 0,
    };
  }

  private index(stage: number): number | CraftError {
    const i = this.stages.findIndex((s) => s.id === stage);
    return i < 0 ? unknown('that stage is no longer in the staging order') : i;
  }

  moveStage(stage: number, to: number): CraftError | undefined {
    const i = this.index(stage);
    if (typeof i !== 'number') return i;
    if (to >= this.stages.length) return invalid(`position ${to} is beyond the ${this.stages.length} stages there are`);
    const [s] = this.stages.splice(i, 1);
    this.stages.splice(to, 0, s);
    return undefined;
  }

  addStage(at: number): CraftError | undefined {
    if (at > this.stages.length) return invalid(`position ${at} is beyond the ${this.stages.length} stages there are`);
    this.stages.splice(at, 0, { id: this.nextId++, parts: [], figures: { ...NONE } });
    return undefined;
  }

  removeStage(stage: number): CraftError | undefined {
    const i = this.index(stage);
    if (typeof i !== 'number') return i;
    const held = this.stages[i].parts.length;
    if (held > 0) {
      return refused(`the stage still holds ${held} part${held === 1 ? '' : 's'}; move ${held === 1 ? 'it' : 'them'} to another stage first`);
    }
    this.stages.splice(i, 1);
    return undefined;
  }

  setPartStage(parts: number[], to: StageTarget | undefined, part: (id: number) => StagedPart | undefined): CraftError | undefined {
    if (!to) return invalid('SetPartStage does not say where to');
    if (!parts.length) return invalid('no parts named');
    const seen = new Set<number>();
    for (const id of parts) {
      const p = part(id);
      if (!p) return unknown('that part is no longer on the vessel');
      if (!p.stageable) return refused(`${p.title} does nothing when staged`);
      if (seen.has(id)) return invalid(`${p.title} is named twice`);
      seen.add(id);
    }
    let target: number | undefined;
    if ('stage' in to) {
      const i = this.index(to.stage);
      if (typeof i !== 'number') return i;
      target = to.stage;
    } else if ('newStageAt' in to) {
      if (to.newStageAt > this.stages.length) {
        return invalid(`position ${to.newStageAt} is beyond the ${this.stages.length} stages there are`);
      }
      target = this.nextId++;
      this.stages.splice(to.newStageAt, 0, { id: target, parts: [], figures: { ...NONE } });
    }
    this.stages = this.stages.filter((s) => {
      const before = s.parts.length;
      s.parts = s.parts.filter((p) => !seen.has(p));
      return before === 0 || s.parts.length > 0 || s.id === target;
    });
    this.stages.find((s) => s.id === target)?.parts.push(...parts);
    return undefined;
  }
}
