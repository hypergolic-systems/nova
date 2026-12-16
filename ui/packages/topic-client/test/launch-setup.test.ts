// The Launch dialog's channel (docs/superpowers/specs/2026-12-16-launch-dialog-payloads-design.md
// §4-§6): LAUNCH_SETUP as the client holds it, and the mock's re-statement
// of the server's rules for a draft (core.rs `mission`, `launch_setup`).

import { describe, expect, it } from 'vitest';
import { CommandStatus, type EditorCraft, type LaunchSetup } from '../src/gen/nova_topics_pb';
import { CommandError, CraftFilesTopic, EditorCraftTopic, LaunchSetupTopic, TopicClient, type CommandOp, type SocketLike } from '../src/core';
import { MockHost } from '../mock/session';

function connected(fixture = 'none') {
  const host = new MockHost(() => 0);
  host.world.openCraft(fixture);
  host.world.seedCraftFiles('launch');
  host.world.drain();
  const client = new TopicClient({
    now: () => 0,
    createSocket: () => {
      const socket: SocketLike = {
        binaryType: '',
        onopen: null, onmessage: null, onclose: null, onerror: null,
        send: (bytes) => session.receive(bytes),
        close: () => host.disconnect(session),
      };
      const session = host.connect((bytes) => socket.onmessage?.({ data: bytes }), () => socket.onclose?.({}));
      queueMicrotask(() => socket.onopen?.({}));
      return socket;
    },
  });
  client.connect('mem://mock');
  return { host, client };
}

async function status(client: TopicClient, op: CommandOp): Promise<CommandError['status'] | 'ok'> {
  try {
    await client.command(op);
    return 'ok';
  } catch (e) {
    return (e as CommandError).status;
  }
}

const draft = (launcher: string, payloads: string[], name = ''): CommandOp =>
  ({ case: 'setLaunchDraft', value: { draft: { launcher, payloads, name } } });

describe('LaunchSetupTopic against the mock', () => {
  it('launch setup follows the draft', async () => {
    const { client } = connected();
    await Promise.resolve();
    let setup: LaunchSetup | undefined;
    const sub = client.subscribe(LaunchSetupTopic, undefined, (s) => { setup = s.data; });
    await Promise.resolve();
    expect(sub.state.status, 'absent until a draft is set').toBe('absent');

    await client.command(draft('Kerbal X', ['']));
    expect(setup!.launchable).toBe(false);
    expect(setup!.problem).toBe('Payload 1 has no craft');
    expect(setup!.launcherTitle).toBe('Kerbal X');
    expect(setup!.slots).toHaveLength(1);
    expect(setup!.slots[0]).toMatchObject({ slot: 0, position: 'top', diameter: 2.5, length: 4, ratingKg: 3000, craft: '' });
    expect(setup!.defaultName).toBe('Kerbal X');
    expect(setup!.stages).toEqual([]);

    await client.command(draft('Kerbal X', ['Mun Lander II']));
    expect(setup!.launchable).toBe(true);
    expect(setup!.problem).toBe('');
    expect(setup!.defaultName).toBe('Mun Lander II on Kerbal X');
    expect(setup!.slots[0].craft).toBe('Mun Lander II');
    expect(setup!.slots[0].massKg).toBeGreaterThan(0);
    expect(setup!.slots[0].adapterDiameter).toBe(2.5);
    expect(setup!.slots[0].interfaceMismatch).toBe(false);
    expect(setup!.slots[0].nodeDiameter).toBe(2.5);
    // The composed vehicle: the launcher's stages, then the payload's; its
    // mass at launch is the launcher's with the payload in place of the
    // Payload part's stand-in mass.
    const files = client.subscribe(CraftFilesTopic, undefined, () => {}).state.data!.crafts;
    const file = (name: string) => files.find((c) => c.name === name)!;
    expect(file('Kerbal X')).toMatchObject({ payloadSlots: 1, adapters: 0, adapterDiameter: 0 });
    expect(file('Mun Lander II')).toMatchObject({ payloadSlots: 0, adapters: 1, adapterDiameter: 2.5 });
    expect(file('Kerbal X').stages + file('Mun Lander II').stages).toBe(setup!.stages.length);
    expect(setup!.mass).toBeCloseTo(file('Kerbal X').loadedMass - setup!.slots[0].ratingKg + setup!.slots[0].massKg, 6);
    expect(setup!.slots[0].massKg).toBeCloseTo(file('Mun Lander II').loadedMass, 6);
    client.destroy();
  });

  it('refuses by title and names the missing file; never by id', async () => {
    const { client } = connected();
    await Promise.resolve();
    let setup: LaunchSetup | undefined;
    client.subscribe(LaunchSetupTopic, undefined, (s) => { setup = s.data; });
    await client.command(draft('Kerbal X', ['Nothing Here']));
    expect(setup).toMatchObject({ launchable: false, problem: 'No craft file named Nothing Here', defaultName: 'Nothing Here on Kerbal X' });
    await client.command(draft('Kerbal X', ['Kerbal X']));
    expect(setup!.problem).toBe('Kerbal X has payload slots of its own');
    await client.command(draft('Gone', []));
    expect(setup).toMatchObject({ launchable: false, problem: 'No craft file named Gone' });
    // A craft file with no slots goes up alone.
    await client.command(draft('Nova Explorer', [], 'First Light'));
    expect(setup).toMatchObject({ launchable: true, problem: '', defaultName: 'Nova Explorer' });
    expect(setup!.draft?.name).toBe('First Light');
    expect(await status(client, draft('Kerbal X', Array(1025).fill('')))).toBe(CommandStatus.INVALID_ARGUMENT);
    client.destroy();
  });

  it('launches only what is launchable, then is gone; a new launcher is offered its last payloads', async () => {
    const { client } = connected();
    await Promise.resolve();
    let setup: LaunchSetup | undefined;
    const sub = client.subscribe(LaunchSetupTopic, undefined, (s) => { setup = s.data; });
    const mission = (launcher: string, payloads: string[]): CommandOp =>
      ({ case: 'launchMission', value: { draft: { launcher, payloads, name: '' } } });
    await client.command(draft('Kerbal X', ['']));
    expect(await status(client, mission('Kerbal X', ['']))).toBe(CommandStatus.REFUSED);
    expect(sub.state.status).toBe('live');
    await client.command(mission('Kerbal X', ['Mun Lander II']));
    expect(sub.state.status, 'gone once launched').toBe('absent');
    // Another launcher, then this one again: the empty slot is filled with
    // what went up in it last time.
    await client.command(draft('Nova Explorer', []));
    await client.command(draft('Kerbal X', ['']));
    expect(setup!.draft?.payloads).toEqual(['Mun Lander II']);
    expect(setup!.launchable).toBe(true);
    client.destroy();
  });

  it('goes absent when the draft is cleared (the dialog closed)', async () => {
    const { client } = connected();
    await Promise.resolve();
    const sub = client.subscribe(LaunchSetupTopic, undefined, () => {});
    await client.command(draft('Kerbal X', ['']));
    expect(sub.state.status).toBe('live');
    expect(await status(client, { case: 'setLaunchDraft', value: {} })).toBe('ok');
    expect(sub.state.status).toBe('absent');
    client.destroy();
  });

  it('sets a procedural part\'s dimensions, merged, checked whole, undoable', async () => {
    const { client } = connected('launcher');
    await Promise.resolve();
    let doc: EditorCraft | undefined;
    const sub = client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
    doc ??= sub.state.data;
    const payload = doc!.parts.find((p) => p.name === 'NovaPayload')!;
    const tank = doc!.parts.find((p) => p.tankVolume > 0)!;
    const shape = (part: number, dims: Record<string, number>): CommandOp => ({ case: 'setPartShape', value: { part, dims } });
    expect(payload.shape).toEqual({ mass_kg: 3000 });
    expect(payload.dryMass, 'a Payload\'s mass is its mass_kg').toBe(3000);
    await client.command(shape(payload.id, { mass_kg: 5000 }));
    await client.command(shape(payload.id, { length_m: 6 }));
    const after = doc!.parts.find((p) => p.id === payload.id)!;
    expect(after.shape).toEqual({ mass_kg: 5000, length_m: 6 });
    expect(after.dryMass).toBe(5000);
    expect(await status(client, shape(payload.id, { length_m: 5, diameter_m: 11 }))).toBe(CommandStatus.INVALID_ARGUMENT);
    expect(await status(client, shape(payload.id, { width_m: 1 }))).toBe(CommandStatus.INVALID_ARGUMENT);
    expect(doc!.parts.find((p) => p.id === payload.id)!.shape).toEqual({ mass_kg: 5000, length_m: 6 });
    expect(await status(client, shape(tank.id, { length_m: 5 }))).toBe(CommandStatus.REFUSED);
    expect(await status(client, shape(9999, { length_m: 5 }))).toBe(CommandStatus.UNKNOWN_TARGET);
    await client.command({ case: 'undoCraft', value: {} });
    expect(doc!.parts.find((p) => p.id === payload.id)!.shape).toEqual({ mass_kg: 5000 });
    await client.command({ case: 'undoCraft', value: {} });
    expect(doc!.parts.find((p) => p.id === payload.id)!).toMatchObject({ shape: { mass_kg: 3000 }, dryMass: 3000 });
    client.destroy();
  });
});
