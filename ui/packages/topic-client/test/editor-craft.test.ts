// The editor's craft document (docs/topic-protocol.md §5.4): the topic as
// the client holds it, and the mock's re-statement of the server's
// document, checked against what the protocol promises of every frame.

import { describe, expect, it } from 'vitest';
import { AbsentReason, CommandStatus, TopicKind, type EditorCraft } from '../src/gen/nova_topics_pb';
import { CommandError, EditorCraftTopic, TopicClient, type CommandOp, type SocketLike } from '../src/core';
import { CRAFT_FIXTURES, MockCraft, buildCraftFixture } from '../mock/craft';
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
 *  states it (crates/nova-server/tests/editor.rs). */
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
