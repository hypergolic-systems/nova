// The editor's craft document (specs/topic-protocol.md §5.4): the topic as
// the client holds it, and the mock's re-statement of the server's
// document, checked against what the protocol promises of every frame.

import { describe, expect, it } from 'vitest';
import { AbsentReason, CommandStatus, TopicKind, type EditorCraft } from '../src/gen/nova_topics_pb';
import { CatalogTopic, CommandError, CraftFilesTopic, EditorCraftTopic, TopicClient, type CommandOp, type SocketLike } from '../src/core';
import { CRAFT_FIXTURES, MOCK_CATALOG, MockCraft, buildCraftFixture, tankFootprint } from '../mock/craft';
import { MockHost } from '../mock/session';
import { rig, type EventInit } from './harness';

function craft(sub: number, value: Partial<Record<string, unknown>>, delta = false): EventInit {
  return { kind: { case: 'data', value: { sub, delta, payload: { case: 'editorCraft', value } } } };
}

describe('EditorCraftTopic', () => {
  it('is absent until a document is open, then replaced whole by every frame', () => {
    const r = rig();
    r.client.connect('ws://x');
    const s = r.handshake();
    const sub = r.client.subscribe(EditorCraftTopic, undefined, () => {});
    const id = s.subId(TopicKind.EDITOR_CRAFT, 0);

    s.push({ kind: { case: 'absent', value: { sub: id, reason: AbsentReason.UNKNOWN } } });
    expect(sub.state).toMatchObject({ status: 'absent', data: undefined });

    s.push(craft(id, { revision: 1n, name: 'A', stages: [{ id: 1, parts: [] }, { id: 2, parts: [] }] }));
    expect(sub.state.data?.stages.map((x) => x.id)).toEqual([1, 2]);

    // Not merged: the second frame is the document.
    s.push(craft(id, { revision: 2n, name: 'A', stages: [{ id: 2, parts: [] }] }));
    expect(sub.state.status).toBe('live');
    expect(sub.state.data?.revision).toBe(2n);
    expect(sub.state.data?.stages.map((x) => x.id)).toEqual([2]);
  });
});

/** What the topic promises of every frame (§5.4), as the server's own test
 *  states it (server/nova-server/tests/editor.rs). */
function checkFrame(c: EditorCraft): void {
  const ids = c.parts.map((p) => p.id);
  expect(new Set(ids).size, 'part ids are distinct').toBe(ids.length);
  expect(ids).not.toContain(0);
  expect(c.root).toBe(ids[0] ?? 0);
  const seen = new Set<number>();
  c.parts.forEach((p, i) => {
    expect(p.parent === 0, 'exactly the first part is the root').toBe(i === 0);
    expect(p.parent === 0 || seen.has(p.parent), 'parents come before children').toBe(true);
    seen.add(p.id);
    for (const m of p.symmetry) expect(seen.has(m) || ids.includes(m)).toBe(true);
    expect(p.symmetry).not.toContain(p.id);
    expect(p.stageable).toBe(p.engine || p.decoupler);
  });
  const staged = new Set<number>();
  const stageIds = new Set<number>();
  for (const s of c.stages) {
    expect(s.id).not.toBe(0);
    expect(stageIds.has(s.id), 'stage ids are distinct').toBe(false);
    stageIds.add(s.id);
    for (const id of s.parts) {
      const part = c.parts.find((p) => p.id === id);
      expect(part, 'a staged part is a part of the craft').toBeDefined();
      expect(part!.stageable).toBe(true);
      expect(part!.stage, 'a part says the stage that lists it').toBe(s.id);
      expect(staged.has(id), 'a part is in one stage').toBe(false);
      staged.add(id);
    }
  }
  for (const p of c.parts) expect(p.stage === 0 || staged.has(p.id)).toBe(true);
  // Protocol 6: a part with a tank says its volume, and its loadout fits it.
  // Protocol 7: or it says that it is not loaded yet, and a notice says so.
  // Protocol 9: or the player emptied it (no slices, not uninitialised):
  // so slices only ever come with a volume.
  for (const p of c.parts) {
    if (p.tanks.length > 0 || p.tanksUninitialised) expect(p.tankVolume > 0, `${p.title}: tanks and a volume go together`).toBe(true);
    for (const t of p.tanks) expect(t.amount >= 0 && t.amount <= t.capacity + 1e-6, `${p.title}: a starting amount within its slice`).toBe(true);
    if (p.tanksUninitialised) expect(p.tanks).toEqual([]);
    if (p.propellants.length > 0) {
      expect(p.engine).toBe(true);
      expect(p.propellants.reduce((a, x) => a + x.fraction, 0)).toBeCloseTo(1, 12);
    }
    expect(p.solidMotor && !p.engine).toBe(false);
    expect(tankFootprint(p.tanks)).toBeLessThanOrEqual(p.tankVolume + 1e-6);
    for (const t of p.tanks) if (p.tankHolds.length > 0) expect(p.tankHolds).toContain(t.resource);
  }
  // Detached parts are counted once, by the stage that keeps their place
  // or by none.
  expect(c.stages.reduce((n, s) => n + s.looseParts, 0)).toBeLessThanOrEqual(c.looseParts);
  expect(c.launchable).toBe(c.problem === '');
}

function connected(fixture: string) {
  const host = new MockHost(() => 0);
  host.world.openCraft(fixture);
  host.world.drain();
  const messages: number[] = [];
  const client = new TopicClient({
    now: () => 0,
    createSocket: () => {
      const socket: SocketLike = {
        binaryType: '',
        onopen: null, onmessage: null, onclose: null, onerror: null,
        send: (bytes) => session.receive(bytes),
        close: () => host.disconnect(session),
      };
      const session = host.connect((bytes) => { messages.push(bytes.length); socket.onmessage?.({ data: bytes }); }, () => socket.onclose?.({}));
      queueMicrotask(() => socket.onopen?.({}));
      return socket;
    },
  });
  client.connect('mem://mock');
  return { host, client, messages };
}

async function status(client: TopicClient, op: CommandOp): Promise<CommandError['status'] | 'ok'> {
  try {
    await client.command(op);
    return 'ok';
  } catch (e) {
    return (e as CommandError).status;
  }
}

describe('the mock craft document', () => {
  it('serves every fixture as a frame that keeps the protocol\'s promises', async () => {
    for (const name of CRAFT_FIXTURES) {
      const { client } = connected(name);
      await Promise.resolve();
      const sub = client.subscribe(EditorCraftTopic, undefined, () => {});
      expect(sub.state.status, name).toBe('live');
      checkFrame(sub.state.data!);
      client.destroy();
    }
    const { client } = connected('none');
    await Promise.resolve();
    expect(client.subscribe(EditorCraftTopic, undefined, () => {}).state.status).toBe('absent');
    client.destroy();
  });

  it('has a fixture at the scale the stack must survive: 15 stages, 80 parts that fire', () => {
    const p = buildCraftFixture('large')!.payload();
    expect(p.stages.length).toBeGreaterThanOrEqual(15);
    expect(p.parts.filter((x) => x.stageable).length).toBeGreaterThanOrEqual(80);
  });

  it('shows a command\'s effect before its result, in one message, and keeps every promise after each', async () => {
    const { client, messages } = connected('three-stage');
    await Promise.resolve();
    let doc: EditorCraft | undefined;
    const sub = client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
    doc = sub.state.data;
    const first = doc!;
    const order = () => doc!.stages.map((s) => s.parts.length);
    expect(order()).toEqual([5, 4, 1, 1]);
    const [boosters, radials, sep, upper] = first.stages;

    const before = messages.length;
    const moved = client.command({ case: 'moveStage', value: { stage: upper.id, to: 0 } });
    // The frame has been applied by the time the command settles...
    await moved;
    expect(doc!.stages.map((s) => s.id)).toEqual([upper.id, boosters.id, radials.id, sep.id]);
    // ...and it came in the same message as the result.
    expect(messages.length - before).toBe(1);
    checkFrame(doc!);

    // One part into a new stage: the stage it leaves holds others and stays.
    const one = boosters.parts[0];
    expect(await status(client, { case: 'setPartStage', value: { parts: [one], to: { case: 'newStageAt', value: 4 } } })).toBe('ok');
    expect(order()).toEqual([1, 4, 4, 1, 1]);
    expect(doc!.stages[4].parts).toEqual([one]);
    checkFrame(doc!);

    // The only part of a stage, moved away: the emptied stage goes.
    expect(await status(client, { case: 'setPartStage', value: { parts: [one], to: { case: 'stage', value: sep.id } } })).toBe('ok');
    expect(order()).toEqual([1, 4, 4, 2]);
    checkFrame(doc!);

    // Out of the order altogether.
    expect(await status(client, { case: 'setPartStage', value: { parts: [...upper.parts], to: { case: 'unstaged', value: true } } })).toBe('ok');
    expect(order()).toEqual([4, 4, 2]);
    expect(doc!.parts.find((p) => p.id === upper.parts[0])).toMatchObject({ stage: 0, stageable: true });
    checkFrame(doc!);

    // An added stage is empty, stays, and can be removed.
    expect(await status(client, { case: 'addStage', value: { at: 0 } })).toBe('ok');
    expect(order()).toEqual([0, 4, 4, 2]);
    const added = doc!.stages[0].id;
    expect(first.stages.map((s) => s.id)).not.toContain(added);
    expect(await status(client, { case: 'removeStage', value: { stage: added } })).toBe('ok');
    expect(order()).toEqual([4, 4, 2]);
    checkFrame(doc!);
    client.destroy();
  });

  it('refuses what the server refuses, changes nothing, and sends no frame', async () => {
    const { client } = connected('detached');
    await Promise.resolve();
    let frames = 0;
    const sub = client.subscribe(EditorCraftTopic, undefined, () => frames++);
    const doc = sub.state.data!;
    expect(doc.looseParts).toBe(3);
    // The detached booster's stages are in the order, and look empty.
    expect(doc.stages.map((s) => s.parts.length)).toEqual([0, 0, 1]);
    const probe = doc.parts.find((p) => !p.stageable)!.id;
    const engine = doc.stages[2].parts[0];
    const refusals: [CommandOp, CommandError['status']][] = [
      [{ case: 'removeStage', value: { stage: doc.stages[0].id } }, CommandStatus.REFUSED],
      [{ case: 'removeStage', value: { stage: 999 } }, CommandStatus.UNKNOWN_TARGET],
      [{ case: 'setPartStage', value: { parts: [probe], to: { case: 'unstaged', value: true } } }, CommandStatus.REFUSED],
      [{ case: 'setPartStage', value: { parts: [], to: { case: 'unstaged', value: true } } }, CommandStatus.INVALID_ARGUMENT],
      [{ case: 'setPartStage', value: { parts: [engine, engine], to: { case: 'unstaged', value: true } } }, CommandStatus.INVALID_ARGUMENT],
      [{ case: 'setPartStage', value: { parts: [engine] } }, CommandStatus.INVALID_ARGUMENT],
      [{ case: 'setPartStage', value: { parts: [engine], to: { case: 'stage', value: 999 } } }, CommandStatus.UNKNOWN_TARGET],
      [{ case: 'setPartStage', value: { parts: [engine], to: { case: 'newStageAt', value: 4 } } }, CommandStatus.INVALID_ARGUMENT],
      [{ case: 'setPartStage', value: { parts: [engine, 999], to: { case: 'unstaged', value: true } } }, CommandStatus.UNKNOWN_TARGET],
      [{ case: 'moveStage', value: { stage: doc.stages[0].id, to: 3 } }, CommandStatus.INVALID_ARGUMENT],
      [{ case: 'addStage', value: { at: 4 } }, CommandStatus.INVALID_ARGUMENT],
    ];
    for (const [op, expected] of refusals) expect(await status(client, op), JSON.stringify(op)).toBe(expected);
    expect(frames).toBe(0);
    expect(sub.state.data).toBe(doc);
    client.destroy();
  });

  it('says which stages detached parts hold, and refuses to remove exactly those', async () => {
    const { client } = connected('detached');
    await Promise.resolve();
    const doc = client.subscribe(EditorCraftTopic, undefined, () => {}).state.data!;
    expect(doc.stages.map((s) => [s.parts.length, s.looseParts])).toEqual([[0, 1], [0, 1], [1, 0]]);
    await expect(client.command({ case: 'removeStage', value: { stage: doc.stages[0].id } })).rejects.toMatchObject({
      status: CommandStatus.REFUSED,
      message: 'the stage still holds 1 detached part; move it to another stage first',
    });
    client.destroy();
  });

  it('serves the catalogue, and names parts by title in what it says to the player', async () => {
    const { client } = connected('undefined-part');
    await Promise.resolve();
    const catalog = client.subscribe(CatalogTopic, undefined, () => {}).state.data!;
    expect(catalog.resources.map((r) => r.name)).toContain('Liquid Hydrogen');
    for (const r of catalog.resources) expect(r.cryogenic).toBe(r.boiloffPerSecond > 0);
    expect(catalog.insulation.map((i) => i.tier)).toEqual([0, 1, 2, 3]);
    const doc = client.subscribe(EditorCraftTopic, undefined, () => {}).state.data!;
    expect(doc.problem).toBe('the craft uses Mk1-3 Command Pod, which has no Nova definition');
    const pod = doc.parts[0].id;
    await expect(client.command({ case: 'setPartStage', value: { parts: [pod], to: { case: 'unstaged', value: true } } })).rejects.toMatchObject({
      message: 'Mk1-3 Command Pod does nothing when staged',
    });
    client.destroy();
  });

  it('loads tanks as the server does: every part named or none, insulation counted, the definition\'s limits kept', async () => {
    const { client } = connected('tanks');
    await Promise.resolve();
    let doc: EditorCraft | undefined;
    const sub = client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
    doc = sub.state.data;
    const of = (name: string) => doc!.parts.filter((p) => p.name === name);
    const tanksOf = (id: number) => doc!.parts.find((p) => p.id === id)!.tanks.map((t) => [t.resource, t.capacity, t.tier]);
    // Each slice full, as a player's first loadout is; `automatic` hands the tank back.
    const load = (parts: number[], tanks: { resource: string; capacity: number; tier?: number }[], automatic = false) =>
      status(client, { case: 'setTankLoadout', value: { parts, tanks: tanks.map((t) => ({ ...t, amount: t.capacity })), automatic } });
    const pair = of('tank').filter((p) => p.symmetry.length > 0).map((p) => p.id);
    const [cryo] = of('cryoTank').map((p) => p.id);
    const xenon = of('xenonTank')[0].id;
    const probe = of('probe')[0].id;
    expect(MOCK_CATALOG.insulation[3].volumePenalty).toBe(0.1);

    // A symmetry group in one command.
    expect(await load(pair, [{ resource: 'Methane', capacity: 2000 }])).toBe('ok');
    for (const id of pair) expect(tanksOf(id)).toEqual([['Methane', 2000, 0]]);
    // All or none: the second part has no tank, so the first is not changed.
    expect(await load([pair[0], probe], [{ resource: 'RP-1', capacity: 10 }])).toBe(CommandStatus.REFUSED);
    expect(tanksOf(pair[0])).toEqual([['Methane', 2000, 0]]);

    // 2 800 L of tank: 2 600 L under zero boil-off is 2 860 L. Refused.
    expect(await load([cryo], [{ resource: 'Liquid Hydrogen', capacity: 2600, tier: 3 }])).toBe(CommandStatus.REFUSED);
    expect(await load([cryo], [{ resource: 'Liquid Hydrogen', capacity: 2545, tier: 3 }])).toBe('ok');
    expect(await load([xenon], [{ resource: 'RP-1', capacity: 10 }])).toBe(CommandStatus.REFUSED);
    const bad: [number[], { resource: string; capacity: number; tier?: number }[]][] = [
      [[], [{ resource: 'RP-1', capacity: 10 }]],
      [[cryo], [{ resource: 'Unobtainium', capacity: 10 }]],
      [[cryo], [{ resource: 'RP-1', capacity: 0 }]],
      [[cryo], [{ resource: 'RP-1', capacity: 10 }, { resource: 'RP-1', capacity: 10 }]],
      [[cryo], [{ resource: 'RP-1', capacity: 10, tier: 4 }]],
      [[cryo, cryo], [{ resource: 'RP-1', capacity: 10 }]],
    ];
    for (const [parts, tanks] of bad) expect(await load(parts, tanks), JSON.stringify([parts, tanks])).toBe(CommandStatus.INVALID_ARGUMENT);
    expect(await load([999], [{ resource: 'RP-1', capacity: 10 }])).toBe(CommandStatus.UNKNOWN_TARGET);

    // Charge is not a fluid.
    expect(MOCK_CATALOG.resources.filter((r) => !r.fluid).map((r) => r.name)).toEqual(['Electric Charge', 'Solid Propellant']);
    expect(await load([cryo], [{ resource: 'Electric Charge', capacity: 10 }])).toBe(CommandStatus.REFUSED);

    // A starting amount is between nothing and the capacity; no slices
    // at all is a tank emptied by hand, which nothing loads (TANK-39, TANK-41).
    expect(await status(client, { case: 'setTankLoadout', value: { parts: [cryo], tanks: [{ resource: 'RP-1', capacity: 10, tier: 0, amount: 11 }], automatic: false } })).toBe(CommandStatus.INVALID_ARGUMENT);
    expect(await status(client, { case: 'setTankLoadout', value: { parts: [cryo], tanks: [{ resource: 'RP-1', capacity: 10, tier: 0, amount: 4 }], automatic: false } })).toBe('ok');
    expect(doc!.parts.find((p) => p.id === cryo)!.tanks.map((t) => t.amount)).toEqual([4]);
    expect(await load([cryo], [])).toBe('ok');
    expect(doc!.parts.find((p) => p.id === cryo)).toMatchObject({ tanks: [], tanksUninitialised: false });

    // Automatic loading: for the engine that draws from
    // the tanks, in the proportions it burns, filling the volume.
    const terrier = of('terrier')[0];
    expect(terrier.propellants.map((x) => x.resource)).toEqual(['Methane', 'Liquid Oxygen']);
    expect(await load(pair, [], true)).toBe('ok');
    for (const id of pair) {
      expect(tanksOf(id)).toEqual(terrier.propellants.map((x) => [x.resource, 2000 * x.fraction, 0]));
    }
    // The same on request, by name; and refused for what cannot be.
    const forEngine = (parts: number[], engine = 0) => status(client, { case: 'loadTanksForEngine', value: { parts, engine } });
    expect(await forEngine([cryo], terrier.id)).toBe('ok');
    expect(tanksOf(cryo)).toEqual(terrier.propellants.map((x) => [x.resource, 2800 * x.fraction, 0]));
    expect(await forEngine([xenon])).toBe(CommandStatus.REFUSED);
    expect(await forEngine([probe])).toBe(CommandStatus.REFUSED);
    expect(await forEngine([cryo], probe)).toBe(CommandStatus.REFUSED);
    expect(await forEngine([cryo], 999)).toBe(CommandStatus.UNKNOWN_TARGET);
    expect(await forEngine([])).toBe(CommandStatus.INVALID_ARGUMENT);

    // The tank below the decoupler has met no engine: nothing in it, the
    // craft says so, and there is nothing to load it for.
    const waiting = doc!.parts.filter((p) => p.tanksUninitialised);
    expect(waiting.map((p) => p.name)).toEqual(['tank']);
    expect(await forEngine([waiting[0].id])).toBe(CommandStatus.REFUSED);
    // Loaded by hand, then returned to automatic: uninitialised again.
    expect(await load([waiting[0].id], [{ resource: 'RP-1', capacity: 10 }])).toBe('ok');
    expect(await load([waiting[0].id], [], true)).toBe('ok');
    expect(doc!.parts.find((p) => p.id === waiting[0].id)!.tanksUninitialised).toBe(true);
    checkFrame(doc!);
    client.destroy();
  });

  it('keeps a history: undo and redo restore the document, a new change closes the way forward', async () => {
    const { client } = connected('two-stage');
    await Promise.resolve();
    let doc: EditorCraft | undefined;
    const sub = client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
    doc = sub.state.data;
    const shape = () => JSON.stringify([doc!.stages.map((s) => [s.id, s.parts]), doc!.parts.map((p) => [p.id, p.stage, p.tanks])]);
    expect([doc!.undoSteps, doc!.redoSteps]).toEqual([0, 0]);
    expect(await status(client, { case: 'undoCraft', value: {} })).toBe(CommandStatus.REFUSED);
    const states = [shape()];
    const engine = doc!.parts.find((p) => p.name === 'terrier')!.id;
    const tank = doc!.parts.find((p) => p.name === 'tank')!.id;
    await client.command({ case: 'setPartStage', value: { parts: [engine], to: { case: 'unstaged', value: true } } });
    states.push(shape());
    await client.command({ case: 'setTankLoadout', value: { parts: [tank], tanks: [{ resource: 'RP-1', capacity: 5, tier: 0, amount: 5 }], automatic: false } });
    states.push(shape());
    await client.command({ case: 'addStage', value: { at: 0 } });
    states.push(shape());
    expect([doc!.undoSteps, doc!.redoSteps]).toEqual([3, 0]);
    // A refused command is no step.
    expect(await status(client, { case: 'removeStage', value: { stage: 9999 } })).toBe(CommandStatus.UNKNOWN_TARGET);
    expect(doc!.undoSteps).toBe(3);
    for (const k of [2, 1, 0]) {
      await client.command({ case: 'undoCraft', value: {} });
      expect(shape(), `undo to ${k}`).toBe(states[k]);
      expect([doc!.undoSteps, doc!.redoSteps]).toEqual([k, 3 - k]);
      checkFrame(doc!);
    }
    for (const k of [1, 2]) {
      await client.command({ case: 'redoCraft', value: {} });
      expect(shape(), `redo to ${k}`).toBe(states[k]);
    }
    await client.command({ case: 'addStage', value: { at: 0 } });
    expect([doc!.undoSteps, doc!.redoSteps]).toEqual([3, 0]);
    expect(await status(client, { case: 'redoCraft', value: {} })).toBe(CommandStatus.REFUSED);
    client.destroy();
  });

  it('keeps craft files: saved, listed, opened as a document with a history of its own', async () => {
    const { client } = connected('two-stage');
    await Promise.resolve();
    let doc: EditorCraft | undefined;
    client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
    let names: string[] = [];
    const files = client.subscribe(CraftFilesTopic, undefined, (s) => { names = s.data?.crafts.map((c) => c.name) ?? []; });
    await Promise.resolve();
    expect(files.state.data?.crafts).toEqual([]);
    await client.command({ case: 'addStage', value: { at: 0 } });
    const saved = doc!;
    await client.command({ case: 'saveCraft', value: { name: '' } });
    await client.command({ case: 'saveCraft', value: { name: 'B side' } });
    expect(names).toEqual(['B side', 'Nova Explorer']);
    expect(files.state.data!.crafts[1]).toMatchObject({ parts: 7, stages: 3 });
    await client.command({ case: 'newCraft', value: {} });
    expect(doc!.parts).toEqual([]);
    expect(await status(client, { case: 'saveCraft', value: { name: 'Empty' } })).toBe(CommandStatus.REFUSED);
    expect(await status(client, { case: 'openCraft', value: { name: 'never saved' } })).toBe(CommandStatus.UNAVAILABLE);
    await client.command({ case: 'openCraft', value: { name: 'Nova Explorer' } });
    expect(doc!.parts.map((p) => [p.name, p.parent, p.stage])).toEqual(saved.parts.map((p) => [p.name, p.parent, p.stage]));
    expect(doc!.stages.map((s) => s.parts)).toEqual(saved.stages.map((s) => s.parts));
    expect([doc!.undoSteps, doc!.redoSteps]).toEqual([0, 0]);
    checkFrame(doc!);
    client.destroy();
  });

  it('answers UNAVAILABLE while no document is open', async () => {
    const { client } = connected('none');
    await Promise.resolve();
    expect(await status(client, { case: 'addStage', value: { at: 0 } })).toBe(CommandStatus.UNAVAILABLE);
    client.destroy();
  });

  it('stages by the server\'s default rule: an engine fires before the decoupler above it drops it', () => {
    const c = buildCraftFixture('two-stage')!;
    const title = (id: number) => c.parts.find((p) => p.id === id)!.name;
    expect(c.stages.map((s) => s.parts.map(title))).toEqual([['swivel'], ['decoupler'], ['terrier']]);
    expect(MockCraft.stageable(c.parts[0])).toBe(false);
  });
});
