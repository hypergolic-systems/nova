// The staging stack's pure logic: the rows drawn from a craft document,
// and where something carried can be put down. Invariants, checked over
// every mock fixture as well as hand-built documents.

import { create } from '@bufbuild/protobuf';
import { EditorCraftSchema } from '@nova/topic-client/proto';
import { describe, expect, it } from 'vitest';
import { CRAFT_FIXTURES, buildCraftFixture } from '../../../../packages/topic-client/mock/craft';
import { buildLiveStaging, buildStaging, craftStatus, splitGroup } from './build';
import { intentFor, nextTarget, placesTopDown, targetAt, targetKey, type Carried, type DropTarget, type RowBox } from './drop';
import { fmtDeltaV, fmtTwr, stackShown, stagingHeadline, type CraftDoc, type StageRow, type StagingIntent, type StagingModel } from './model';
import { capStages } from './cap';
import { commandFor, craftFromWire, loadoutCommand } from './wire';

const fixture = (name: string): CraftDoc => craftFromWire(create(EditorCraftSchema, buildCraftFixture(name)!.payload()));

describe('buildStaging', () => {
  it('draws every staged part exactly once, in its stage, and every unstaged stageable part once', () => {
    for (const name of [...CRAFT_FIXTURES]) {
      const doc = fixture(name);
      const b = buildStaging(doc);
      expect(b.stages.map((s) => s.id), name).toEqual(doc.stages.map((s) => s.id));
      b.stages.forEach((row, i) => {
        expect(row.index).toBe(i);
        expect(row.groups.flatMap((g) => g.parts).sort(), `${name} stage ${i}`).toEqual([...doc.stages[i].parts].sort());
        expect(row.partCount).toBe(doc.stages[i].parts.length);
      });
      const loose = doc.parts.filter((p) => p.stageable && p.stage === 0).map((p) => p.id);
      expect(b.unstaged.flatMap((g) => g.parts).sort(), name).toEqual(loose.sort());
      expect(b.stageableCount).toBe(doc.parts.filter((p) => p.stageable).length);
      const keys = [...b.stages.flatMap((s) => s.groups), ...b.unstaged].map((g) => g.key);
      expect(new Set(keys).size, `${name}: row keys are distinct`).toBe(keys.length);
    }
  });

  it('shows a symmetry group that shares a stage as one row, and tells engines from decouplers', () => {
    const b = buildStaging(fixture('three-stage'));
    expect(b.stages.map((s) => s.groups.map((g) => [g.kind, g.parts.length, g.of]))).toEqual([
      // The four boosters are solid motors: told apart from the engine fed by tanks.
      [['solid-motor', 4, 4], ['engine', 1, 1]],
      [['decoupler', 4, 4]],
      [['decoupler', 1, 1]],
      [['engine', 1, 1]],
    ]);
  });

  it('keeps the scale case short: 85 parts that fire are a few dozen rows', () => {
    const b = buildStaging(fixture('large'));
    const rows = b.stages.reduce((n, s) => n + s.groups.length, 0);
    expect(b.stageableCount).toBe(85);
    expect(b.stages).toHaveLength(15);
    expect(rows).toBeLessThanOrEqual(30);
  });

  it('draws a group the player has divided between stages as a row in each, saying how many of the whole', () => {
    const doc = fixture('three-stage');
    const boosters = doc.stages[0].parts.slice(0, 4);
    // Two of the four boosters to the decoupler's stage.
    const moved = boosters.slice(0, 2);
    doc.stages[0].parts = doc.stages[0].parts.filter((id) => !moved.includes(id));
    doc.stages[2].parts.push(...moved);
    for (const p of doc.parts) if (moved.includes(p.id)) p.stage = doc.stages[2].id;
    const b = buildStaging(doc);
    const here = b.stages[0].groups.find((g) => g.kind === 'solid-motor' && g.of === 4)!;
    const there = b.stages[2].groups.find((g) => g.of === 4)!;
    expect([here.parts.length, there.parts.length]).toEqual([2, 2]);
    expect(here.key).not.toBe(there.key);
  });

  it('never groups parts by symmetry alone: a mate of another kind or definition stays a row of its own', () => {
    const doc = fixture('three-stage');
    const [a, b] = doc.stages[0].parts;
    doc.parts.find((p) => p.id === b)!.name = 'somethingElse';
    const rows = buildStaging(doc).stages[0].groups;
    expect(rows.find((g) => g.parts.includes(a))!.parts).not.toContain(b);
    expect(rows.flatMap((g) => g.parts).sort()).toEqual([...doc.stages[0].parts].sort());
  });

  it('splits a group into one row per part, all of them distinct from the group', () => {
    const g = buildStaging(fixture('three-stage')).stages[0].groups[0];
    const singles = splitGroup(g);
    expect(singles.map((s) => s.parts)).toEqual(g.parts.map((id) => [id]));
    expect(new Set([g.key, ...singles.map((s) => s.key)]).size).toBe(5);
  });
});

describe('craftStatus and the headline', () => {
  it('calls an empty craft empty, not broken, and gives a reason for any other craft that cannot launch', () => {
    expect(craftStatus(fixture('empty'))).toMatchObject({ launchable: false, empty: true });
    expect(craftStatus(fixture('three-stage'))).toEqual({ launchable: true, problem: '', looseParts: 0, empty: false });
    // A tank that would go up empty does not stop a launch.
    expect(craftStatus(fixture('no-engine'))).toMatchObject({ launchable: true });
    const bad = craftStatus(fixture('undefined-part'));
    expect(bad).toMatchObject({ launchable: false, empty: false });
    expect(bad.problem).toMatch(/^The craft uses Mk1-3 Command Pod, which has no Nova definition\.$/);
    expect(craftStatus(fixture('detached')).looseParts).toBe(3);
  });

  it('answers the closed section in a few words', () => {
    // The count, then the craft's delta-v where the server has burnt it
    // (STAGE-60), checked in power.test.ts.
    const head = (name: string) => stagingHeadline({ status: 'ready', ...buildStaging(fixture(name)) }).replace(/ {2}Δv [\d,]+ m\/s$/, '');
    expect(head('three-stage')).toBe('4 stages');
    expect(head('unstaged')).toBe('3 stages, 1 not staged');
    expect(head('satellite')).toBe('Nothing to stage');
    expect(head('detached')).toBe('1 stage');
    expect(stagingHeadline({ status: 'none', stages: [], unstaged: [], stageableCount: 0 })).toBe('No craft');
    expect(stagingHeadline({ status: 'offline', stages: [], unstaged: [], stageableCount: 0 })).toBe('No server');
    expect(stagingHeadline({ status: 'waiting', stages: [], unstaged: [], stageableCount: 0 })).toBe('');
  });
});

describe('where a carried thing can go', () => {
  const stages = [
    { id: 11, partCount: 2 },
    { id: 12, partCount: 1 },
    { id: 13, partCount: 0 },
  ];
  const everywhere = placesTopDown(stages);
  const carriedThings: Carried[] = [
    { kind: 'parts', key: 'g1', parts: [1], from: 11 },
    { kind: 'parts', key: 'g1', parts: [1, 2], from: 11 },
    { kind: 'parts', key: 'g3', parts: [3], from: 12 },
    { kind: 'parts', key: 'g9', parts: [9], from: 0 },
    { kind: 'stage', key: 's11', stage: 11 },
    { kind: 'stage', key: 's12', stage: 12 },
    { kind: 'stage', key: 's13', stage: 13 },
  ];

  it('lists every stage, every place between stages and "not staged", top of the drawing first', () => {
    expect(everywhere.map(targetKey)).toEqual(['gap:3', 'stage:13', 'gap:2', 'stage:12', 'gap:1', 'stage:11', 'gap:0', 'unstaged']);
  });

  /** The firing order after an intent, by the protocol's rules. */
  function apply(intent: StagingIntent): (number | 'new')[] {
    const order: (number | 'new')[] = stages.map((s) => s.id);
    if (intent.kind === 'move-stage') {
      order.splice(order.indexOf(intent.stage), 1);
      order.splice(intent.to, 0, intent.stage);
    } else if (intent.kind === 'move-parts' && 'newStageAt' in intent.to) {
      order.splice(intent.to.newStageAt, 0, 'new');
    }
    return order;
  }

  it('asks for nothing when the drop would leave the order as it is, and for something everywhere else', () => {
    for (const c of carriedThings) {
      for (const t of everywhere) {
        const intent = intentFor(c, t, stages);
        const label = `${c.key} -> ${targetKey(t)}`;
        if (c.kind === 'stage') {
          const from = stages.findIndex((s) => s.id === c.stage);
          const moves = t.kind === 'gap' && t.at !== from && t.at !== from + 1;
          expect(!!intent, label).toBe(moves);
          if (intent) {
            // The stage ends up exactly at the place it was dropped.
            const after = apply(intent);
            const below = stages.slice(0, (t as { at: number }).at).map((s) => s.id).filter((id) => id !== c.stage);
            expect(after.slice(0, after.indexOf(c.stage)), label).toEqual(below);
          }
        } else if (t.kind === 'stage') expect(!!intent, label).toBe(t.stage !== c.from);
        else if (t.kind === 'unstaged') expect(!!intent, label).toBe(c.from !== 0);
        else {
          const from = stages.findIndex((s) => s.id === c.from);
          const alone = from >= 0 && stages[from].partCount === c.parts.length;
          expect(!!intent, label).toBe(!(alone && (t.at === from || t.at === from + 1)));
          if (intent) expect(intent).toEqual({ kind: 'move-parts', parts: c.parts, to: { newStageAt: t.at } });
        }
      }
    }
  });

  it('treats a stage that detached parts hold as staying: its last part dropped beside it is a new stage', () => {
    const held = [{ id: 11, partCount: 1, looseParts: 2 }, { id: 12, partCount: 1 }];
    const part: Carried = { kind: 'parts', key: 'g1', parts: [1], from: 11 };
    expect(intentFor(part, { kind: 'gap', at: 1 }, held)).toEqual({ kind: 'move-parts', parts: [1], to: { newStageAt: 1 } });
    expect(intentFor({ ...part, from: 12 }, { kind: 'gap', at: 1 }, held)).toBeNull();
  });

  it('walks the keyboard through exactly the places that change something, in drawing order, both ways', () => {
    for (const c of carriedThings) {
      const useful = everywhere.filter((t) => intentFor(c, t, stages)).map(targetKey);
      const origin = c.kind === 'stage' ? `stage:${c.stage}` : c.from === 0 ? 'unstaged' : `stage:${c.from}`;
      const at = everywhere.map(targetKey).indexOf(origin);
      const below = everywhere.slice(at + 1).filter((t) => intentFor(c, t, stages)).map(targetKey);
      const above = everywhere.slice(0, at).filter((t) => intentFor(c, t, stages)).map(targetKey).reverse();
      const walk = (step: -1 | 1): string[] => {
        const out: string[] = [];
        let t: DropTarget | null = null;
        for (;;) {
          t = nextTarget(c, t, step, stages);
          if (!t) return out;
          out.push(targetKey(t));
        }
      };
      expect(walk(1), `${c.key} down`).toEqual(below);
      expect(walk(-1), `${c.key} up`).toEqual(above);
      expect([...above, ...below].sort(), c.key).toEqual([...useful].sort());
    }
  });

  it('reads the pointer as the keyboard would: only useful places, and every pixel of the stack answers', () => {
    // As drawn: stage 13 on top, 6 px between rows, the unstaged block below.
    const rows: RowBox[] = [
      { target: { kind: 'stage', stage: 13 }, top: 100, bottom: 122 },
      { target: { kind: 'stage', stage: 12 }, top: 128, bottom: 150 },
      { target: { kind: 'stage', stage: 11 }, top: 156, bottom: 200 },
      { target: { kind: 'unstaged' }, top: 230, bottom: 270 },
    ];
    for (const c of carriedThings) {
      let last = -1;
      for (let y = 80; y <= 290; y++) {
        const t = targetAt(c, y, rows, stages);
        if (!t) continue;
        expect(intentFor(c, t, stages), `${c.key} at ${y}`).not.toBeNull();
        // Moving down the screen never moves the target back up the drawing.
        const at = everywhere.map(targetKey).indexOf(targetKey(t));
        expect(at, `${c.key} at ${y}`).toBeGreaterThanOrEqual(last);
        last = at;
      }
    }
    const part: Carried = { kind: 'parts', key: 'g9', parts: [9], from: 0 };
    expect(targetAt(part, 111, rows, stages)).toEqual({ kind: 'stage', stage: 13 });
    expect(targetAt(part, 125, rows, stages)).toEqual({ kind: 'gap', at: 2 });
    expect(targetAt(part, 90, rows, stages)).toEqual({ kind: 'gap', at: 3 });
    expect(targetAt(part, 210, rows, stages)).toEqual({ kind: 'gap', at: 0 });
    const stage: Carried = { kind: 'stage', key: 's13', stage: 13 };
    expect(targetAt(stage, 135, rows, stages)).toBeNull(); // just under itself: no change
    expect(targetAt(stage, 145, rows, stages)).toEqual({ kind: 'gap', at: 1 });
  });
});

describe('buildLiveStaging (STAGE-40)', () => {
  const parts = new Map([
    [4, { name: 'lvt45', title: 'LV-T45 Engine', engine: true, solidMotor: false, decoupler: false }],
    [5, { name: 'td25', title: 'TD-25 Decoupler', engine: false, solidMotor: false, decoupler: true }],
    [6, { name: 'rt10', title: 'RT-10 Solid Booster', engine: true, solidMotor: true, decoupler: false }],
    [7, { name: 'lvh', title: 'LV-H Vacuum Engine', engine: true, solidMotor: false, decoupler: false }],
  ]);
  const preview = (deltaV: number) => ({ deltaV, twr: 1.5, burnTime: 60 });
  const live = {
    vessel: 1, next: 20, previewProblem: '',
    stages: [
      { id: 20, parts: [4, 6], looseParts: 0, preview: preview(1000) },
      { id: 21, parts: [5], looseParts: 0, preview: preview(0) },
      { id: 22, parts: [7, 99], looseParts: 0, preview: preview(2500) },
    ],
  };

  it('draws the stages still to fire in firing order, each part once, by title, with its kind', () => {
    const b = buildLiveStaging(live, parts);
    expect(b.stages.map((s) => s.id)).toEqual([20, 21, 22]);
    expect(b.stages.map((s) => s.groups.map((g) => `${g.title}:${g.kind}`))).toEqual([
      ['LV-T45 Engine:engine', 'RT-10 Solid Booster:solid-motor'], ['TD-25 Decoupler:decoupler'], ['LV-H Vacuum Engine:engine'],
    ]);
    // A part the structure does not name yet is not shown by id.
    expect(b.partCount).toBe(4);
    expect(b.unstaged).toEqual([]);
  });

  it('sums what is left from each stage on (STAGE-60), and gives none when the server gives a reason', () => {
    const b = buildLiveStaging(live, parts);
    expect(b.stages.map((s) => s.deltaVFromHere)).toEqual([3500, 2500, 2500]);
    expect(b.deltaV).toBe(3500);
    const none = buildLiveStaging({ ...live, previewProblem: 'the vessel cannot be burnt' }, parts);
    expect(none.deltaV).toBeUndefined();
    expect(none.stages.every((s) => s.deltaVFromHere === undefined)).toBe(true);
  });

  it('draws a vessel with nothing left to fire as no stages', () => {
    const b = buildLiveStaging({ vessel: 1, next: 0, previewProblem: '', stages: [] }, parts);
    expect(b.stages).toEqual([]);
    expect(b.deltaV).toBeUndefined();
  });
});

describe('the wire adapter', () => {
  it('names each intent as the command the protocol defines for it', () => {
    expect(commandFor({ kind: 'move-parts', parts: [4, 5], to: { stage: 9 } })).toEqual({ case: 'setPartStage', value: { parts: [4, 5], to: { case: 'stage', value: 9 }, vessel: 0 } });
    expect(commandFor({ kind: 'move-parts', parts: [4], to: { newStageAt: 0 } })).toEqual({ case: 'setPartStage', value: { parts: [4], to: { case: 'newStageAt', value: 0 }, vessel: 0 } });
    expect(commandFor({ kind: 'move-parts', parts: [4], to: { unstaged: true } })).toEqual({ case: 'setPartStage', value: { parts: [4], to: { case: 'unstaged', value: true }, vessel: 0 } });
    expect(commandFor({ kind: 'move-stage', stage: 9, to: 2 })).toEqual({ case: 'moveStage', value: { stage: 9, to: 2, vessel: 0 } });
    expect(commandFor({ kind: 'add-stage', at: 3 })).toEqual({ case: 'addStage', value: { at: 3, vessel: 0 } });
    expect(commandFor({ kind: 'remove-stage', stage: 9 })).toEqual({ case: 'removeStage', value: { stage: 9, vessel: 0 } });
    // STAGE-41: the same commands, addressed to a vessel in flight.
    expect(commandFor({ kind: 'move-stage', stage: 9, to: 0 }, 7)).toEqual({ case: 'moveStage', value: { stage: 9, to: 0, vessel: 7 } });
    expect(commandFor({ kind: 'move-parts', parts: [4], to: { stage: 9 } }, 7)).toMatchObject({ value: { vessel: 7 } });
    const tanks = [{ resource: 'RP-1', capacity: 10, tier: 0, amount: 4 }];
    expect(loadoutCommand([4, 5], tanks)).toEqual({ case: 'setTankLoadout', value: { parts: [4, 5], tanks, automatic: false } });
  });

  it('carries the document across unchanged', () => {
    const wire = create(EditorCraftSchema, buildCraftFixture('detached')!.payload());
    const doc = craftFromWire(wire);
    expect(doc).toMatchObject({ name: 'Nova Explorer', looseParts: 3, launchable: true, problem: '', root: wire.root });
    expect(doc.parts.map((p) => [p.id, p.parent, p.stage, p.stageable])).toEqual(wire.parts.map((p) => [p.id, p.parent, p.stage, p.stageable]));
    expect(doc.stages).toEqual(wire.stages.map((s) => ({
      id: s.id, parts: s.parts, looseParts: s.looseParts,
      preview: s.preview ? { deltaV: s.preview.deltaV, twr: s.preview.twr, burnTime: s.preview.burnTime } : undefined,
    })));
    expect(doc.stages.map((s) => s.looseParts)).toEqual([1, 1, 0]);
    expect(doc.parts.map((p) => [p.tankVolume, p.dryMass, p.tankHolds, p.tanks])).toEqual(wire.parts.map((p) => [p.tankVolume, p.dryMass, p.tankHolds, p.tanks.map((t) => ({ resource: t.resource, capacity: t.capacity, amount: t.amount, tier: t.tier }))]));
  });
});

describe('per-stage delta-v in the stack (STAGE-29, STAGE-52, STAGE-60)', () => {
  const wire = (problem = '') => craftFromWire(create(EditorCraftSchema, {
    revision: 1n,
    name: 'Two',
    root: 1,
    parts: [{ id: 1, title: 'A', stageable: true, engine: true, stage: 7 }, { id: 2, parent: 1, title: 'B', stageable: true, engine: true, stage: 8 }],
    stages: [
      { id: 7, parts: [1], preview: problem ? {} : { deltaV: 1800.4, twr: 1.523, burnTime: 60 } },
      { id: 8, parts: [2], preview: problem ? {} : { deltaV: 2400.6, twr: 12.34, burnTime: 90 } },
    ],
    previewProblem: problem,
  }));

  it('each stage carries what is left from its ignition, and the craft its total', () => {
    const built = buildStaging(wire());
    expect(built.stages.map((s) => s.deltaVFromHere)).toEqual([1800.4 + 2400.6, 2400.6]);
    expect(built.deltaV).toBeCloseTo(4201);
    expect(stagingHeadline({ status: 'ready', ...built })).toBe('2 stages  Δv 4,201 m/s');
  });

  it('STAGE-52: a craft that cannot be burnt has no delta-v anywhere', () => {
    const built = buildStaging(wire('it uses a part with no Nova definition'));
    expect(built.deltaV).toBeUndefined();
    expect(built.stages.every((s) => s.deltaVFromHere === undefined)).toBe(true);
    expect(stagingHeadline({ status: 'ready', ...built })).toBe('2 stages');
  });

  it('writes the figures as the old stack did: whole m/s grouped, TWR to two places, a dash for none', () => {
    expect(fmtDeltaV(12345.6)).toBe('12,346');
    expect(fmtDeltaV(0)).toBe('—');
    expect(fmtTwr(1.523)).toBe('1.52');
    expect(fmtTwr(12.34)).toBe('12.3');
    expect(fmtTwr(123.4)).toBe('123');
    expect(fmtTwr(0)).toBe('—');
  });
});

describe('what the stack shows (STAGE-63, STAGE-64)', () => {
  const model = (over: Partial<StagingModel>): StagingModel => ({
    mode: 'design', status: 'ready', stale: false, stages: [], unstaged: [], partCount: 0, stageableCount: 0, looseParts: 0,
    previewProblem: '', busy: false, refusal: null, ...over,
  });
  const row = (id: number, index: number): StageRow => ({ id, index, groups: [], partCount: 0, looseParts: 0, drops: [] });
  const rows = [11, 12, 13, 14, 15].map((id, i) => row(id, i));
  const ids = (r: { shown: StageRow[] }) => r.shown.map((s) => s.id);

  it('shows the stack only when it is ready and has a stage, an unstaged part or something to stage', () => {
    expect(stackShown(model({ status: 'waiting', stages: rows }))).toBe(false);
    expect(stackShown(model({}))).toBe(false);
    expect(stackShown(model({ stages: rows }))).toBe(true);
    expect(stackShown(model({ unstaged: [{ key: 'k', parts: [1], kind: 'engine', title: 't', count: 1 } as unknown as StagingModel['unstaged'][number]] }))).toBe(true);
    expect(stackShown(model({ stageableCount: 1 }))).toBe(true);
  });

  it('keeps the next stage and the two after it, never hiding the next one', () => {
    expect(capStages(rows, 11, 3, false)).toEqual({ shown: rows.slice(0, 3), hidden: 2, collapsible: false });
    expect(ids(capStages(rows, 13, 3, false))).toEqual([13, 14, 15]);
    expect(capStages(rows, 13, 3, false).hidden).toBe(2);
    expect(ids(capStages(rows, 14, 3, false))).toEqual([14, 15]);
    expect(capStages(rows, 14, 3, false).hidden).toBe(3);
    expect(ids(capStages(rows, undefined, 3, false))).toEqual([11, 12, 13]);
    expect(ids(capStages(rows, 99, 3, false))).toEqual([11, 12, 13]);
    expect(capStages(rows, 11, 3, true)).toEqual({ shown: rows, hidden: 0, collapsible: true });
    expect(capStages(rows.slice(0, 3), 11, 3, true).collapsible).toBe(false);
    expect(capStages([], undefined, 3, false)).toEqual({ shown: [], hidden: 0, collapsible: false });
  });
});

describe('dropping on a capped stack (STAGE-64)', () => {
  const rows5 = [11, 12, 13, 14, 15].map((id) => ({ id, partCount: 1 }));
  // Drawn: 13 (top), 12, 11 (bottom); 14 and 15 are hidden above.
  const drawn: RowBox[] = [13, 12, 11].map((id, i) => ({ target: { kind: 'stage', stage: id }, top: i * 110, bottom: i * 110 + 100 }));
  const carried: Carried = { kind: 'parts', key: 'k', parts: [99], from: 0 };

  it('puts a part held above the top drawn card in a new stage just after it, not after the hidden ones', () => {
    expect(targetAt(carried, -5, drawn, rows5)).toEqual({ kind: 'gap', at: 3 });
  });
  it('puts a part held below the bottom drawn card in a new stage just before it', () => {
    expect(targetAt(carried, 400, drawn, rows5)).toEqual({ kind: 'gap', at: 0 });
  });
  it('is unchanged when every card is drawn', () => {
    const all: RowBox[] = [15, 14, 13, 12, 11].map((id, i) => ({ target: { kind: 'stage', stage: id }, top: i * 110, bottom: i * 110 + 100 }));
    expect(targetAt(carried, -5, all, rows5)).toEqual({ kind: 'gap', at: 5 });
  });
});
