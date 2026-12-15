// @vitest-environment happy-dom
// The editor's staging stack and tank loadout editor against the real
// nova-server, over a real WebSocket.
//
// A `nova-server` process is started the way the mod starts it (random
// ports, a token, announced on stdout). `nova-scripted-client --editor`
// stands in for KSP's editor: it enters the editor and builds a craft
// there part by part, then takes `detach` and `attach` as lines. The
// staging stack is mounted on the topic client and only ever driven and
// read as a player would. A
// second, bare subscription to the same topic is the check that what is
// shown is the server's document and nothing else. The test is the
// player: it drags icons and cards and opens their menus.
//
// Needs the two binaries. `just ui-test-server` builds them and runs this
// file; under plain `just ui-test` it is skipped unless they are already
// in target/debug. NOVA_REQUIRE_SERVER=1 makes their absence a failure.

import { spawn, type ChildProcess } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface, type Interface } from 'node:readline';
import { EditorCraftTopic, TopicClient, type SocketLike } from '@nova/topic-client/core';
import type { EditorCraft } from '@nova/topic-client/proto';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import type WebSocketType from 'ws';
import { fmtDeltaV, fmtTwr } from './model';
import { mountStack, until, type Stack } from './test/driver';

// Tests run from the app's directory (ui/apps/nova). Under a DOM
// environment import.meta.url is not a file URL.
// `ws` by require: this file runs with the `browser` condition (for
// Svelte's client runtime), under which an import resolves to ws's stub
// for browsers.
const WebSocket: typeof WebSocketType = createRequire(join(process.cwd(), 'package.json'))('ws');

const target = resolve(process.cwd(), '../../../target/debug');
const serverBin = process.env.NOVA_SERVER_BIN ?? join(target, 'nova-server');
const pilotBin = process.env.NOVA_SCRIPTED_CLIENT_BIN ?? join(target, 'nova-scripted-client');
const available = existsSync(serverBin) && existsSync(pilotBin);
if (!available && process.env.NOVA_REQUIRE_SERVER) {
  throw new Error(`nova-server binaries not found (${serverBin}, ${pilotBin}); run \`just server-build\``);
}

describe.skipIf(!available)('the editor against the real nova-server', () => {
  let dataDir: string;
  let server: ChildProcess;
  let pilot: ChildProcess;
  let pilotLines: Interface;
  let client: TopicClient;
  let stack: Stack;
  /** The server's document, from a subscription of the test's own. */
  let doc: EditorCraft | undefined;

  /** One of the editor's moves, made by the stand-in for KSP. */
  async function editor(move: 'detach' | 'attach' | `add ${string} ${number}`): Promise<void> {
    const answer = new Promise<string>((resolve) => pilotLines.once('line', resolve));
    pilot.stdin!.write(move + '\n');
    expect(await answer).toMatch(/^ok (key=\d+ )?revision=\d+$/);
  }

  /** What the server's document says the firing order is: per stage, how
   *  many parts of each title. */
  function truth(): Record<string, number>[] {
    const title = new Map(doc!.parts.map((p) => [p.id, p.title]));
    return doc!.stages.map((s) => {
      const counts: Record<string, number> = {};
      for (const id of s.parts) counts[title.get(id)!] = (counts[title.get(id)!] ?? 0) + 1;
      return counts;
    });
  }
  /** The stack shows the server's order: same stages, same parts in each. */
  function showsTheDocument(): void {
    const shown = stack.firing().map((rows) => {
      const counts: Record<string, number> = {};
      for (const row of rows) {
        if (row.startsWith('Empty') || /^\d+ detached/.test(row)) continue;
        // "Title", "Title ×4", "Title ×3 of 4", "Title 1 of 4"
        const m = /^(.*?)(?: ×(\d+)(?: of \d+)?| 1 of \d+)?$/.exec(row)!;
        counts[m[1]] = (counts[m[1]] ?? 0) + Number(m[2] ?? 1);
      }
      return counts;
    });
    expect(shown).toEqual(truth());
  }

  beforeAll(async () => {
    dataDir = mkdtempSync(join(tmpdir(), 'nova-ui-staging-e2e-'));
    // stdin is a pipe we keep open: the server exits when its parent goes.
    server = spawn(serverBin, ['--data-dir', dataDir, '--linger-secs', '600'], { stdio: ['pipe', 'pipe', 'inherit'] });
    const line = await new Promise<string>((resolve, reject) => {
      createInterface({ input: server.stdout! }).once('line', resolve);
      server.once('exit', (code) => reject(new Error(`nova-server exited with ${code} before announcing`)));
    });
    const announcement: { control: string; topics: string; token: string } = JSON.parse(line).nova_server;

    // KSP's editor: a core stage under an upper stage, with four boosters
    // on radial decouplers around the core, placed in symmetry.
    pilot = spawn(pilotBin, ['--control', announcement.control, '--token', announcement.token, '--editor', 'boosters'], {
      stdio: ['pipe', 'pipe', 'inherit'],
    });
    pilotLines = createInterface({ input: pilot.stdout! });
    const built = await new Promise<string>((resolve, reject) => {
      pilotLines.once('line', resolve);
      pilot.once('exit', (code) => reject(new Error(`nova-scripted-client exited with ${code} before building the craft`)));
    });
    expect(built).toMatch(/^editor craft=boosters parts=20 /);

    client = new TopicClient({
      clientName: 'staging server-e2e.test',
      createSocket: (url) => new WebSocket(url) as unknown as SocketLike,
    });
    client.connect(announcement.topics, announcement.token);
    client.subscribe(EditorCraftTopic, undefined, (s) => { doc = s.data; });
    stack = mountStack(client);
    await until('the craft to be drawn', () => stack.rows().length > 0);
  }, 30_000);

  afterAll(async () => {
    stack?.destroy();
    client?.destroy();
    pilot?.stdin?.end('quit\n');
    if (server) {
      const exited = new Promise((r) => server.once('exit', r));
      server.stdin!.end();
      await Promise.race([exited, new Promise((r) => setTimeout(r, 3000))]);
    }
    pilot?.kill();
    if (dataDir) rmSync(dataDir, { recursive: true, force: true });
  });

  it('draws the craft as the server staged it by default', () => {
    expect(stack.rows()).toEqual([
      '5: LV-H Vacuum Engine',
      '4: TD-25 Decoupler',
      '3: LV-T45 Engine',
      '2: TD-25 Decoupler ×4',
      '1: LV-T45 Engine ×4',
    ]);
    expect(stack.text('[data-test=headline]')).toMatch(/^5 stages Δv [\d,]+ m\/s$/);
    expect(stack.text('[data-test=launch]')).toBe('launchable');
    showsTheDocument();
  });

  it('shows the server\'s figures on each card (STAGE-29, STAGE-60)', () => {
    const stages = [...doc!.stages].reverse();
    expect(stack.figures().map((f) => [f.dv, f.twr])).toEqual(stages.map((st) => [fmtDeltaV(st.preview?.deltaV), fmtTwr(st.preview?.twr)]));
    expect(stack.figures().at(-1)!.tot).toBe(fmtDeltaV(doc!.stages.reduce((a, st) => a + (st.preview?.deltaV ?? 0), 0)));
  });

  it('lights the boosters with the core: a symmetry group dropped on another card', async () => {
    const revision = doc!.revision;
    stack.drag('LV-T45 Engine ×4', { into: 3 });
    await stack.settled('the move', () => doc!.revision !== revision);
    // The stage it emptied is gone, in the same step.
    expect(stack.rows()).toEqual([
      '4: LV-H Vacuum Engine',
      '3: TD-25 Decoupler',
      '2: LV-T45 Engine | LV-T45 Engine ×4',
      '1: TD-25 Decoupler ×4',
    ]);
    showsTheDocument();
  });

  it('drops the boosters after they burn: a card dragged to another place', async () => {
    stack.drag('stage 1', { above: 2 });
    await stack.settled('the move', () => stack.rows()[2].startsWith('2: TD-25 Decoupler ×4'));
    expect(stack.rows()).toEqual([
      '4: LV-H Vacuum Engine',
      '3: TD-25 Decoupler',
      '2: TD-25 Decoupler ×4',
      '1: LV-T45 Engine | LV-T45 Engine ×4',
    ]);
    showsTheDocument();
  });

  it('adds a stage, makes a new stage with a drop between cards, and removes an empty one', async () => {
    stack.click('+ STAGE');
    await stack.settled('the new stage', () => stack.rows().length === 5);
    expect(stack.rows()[0]).toBe('5: Empty');
    expect(doc!.stages).toHaveLength(5);

    // The stack decoupler to a new stage between the engines and the
    // radial decouplers.
    stack.drag('TD-25 Decoupler', { above: 1 });
    await stack.settled('the move', () => stack.rows()[3] === '2: TD-25 Decoupler');
    // Still five: its old stage went as the new one came.
    expect(stack.rows()).toEqual([
      '5: Empty',
      '4: LV-H Vacuum Engine',
      '3: TD-25 Decoupler ×4',
      '2: TD-25 Decoupler',
      '1: LV-T45 Engine | LV-T45 Engine ×4',
    ]);
    showsTheDocument();

    stack.click('Remove stage 5');
    await stack.settled('the removal', () => stack.rows().length === 4);
    expect(doc!.stages).toHaveLength(4);
    showsTheDocument();
  });

  it('takes one booster engine out of staging by itself, and says so', async () => {
    stack.menu('LV-T45 Engine ×4', 'Ungroup ×4');
    stack.menu('LV-T45 Engine 1 of 4', 'Remove from staging');
    await stack.settled('the move', () => stack.unstaged().length === 1);
    expect(stack.unstaged()).toEqual(['LV-T45 Engine 1 of 4']);
    expect(stack.rows()[3]).toBe('1: LV-T45 Engine | LV-T45 Engine ×3 of 4');
    expect(stack.text('[data-test=headline]')).toMatch(/^4 stages, 1 not staged Δv [\d,]+ m\/s$/);
    const out = doc!.parts.filter((p) => p.stageable && p.stage === 0);
    expect(out).toHaveLength(1);
    expect(out[0].symmetry).toHaveLength(3);

    // And back: dropped from "Not staged" on stage 1.
    stack.drag('LV-T45 Engine 1 of 4', { into: 1 });
    await stack.settled('the move', () => stack.unstaged().length === 0);
    // Still shown part by part, as the player asked, until regrouped.
    expect(stack.rows()[3]).toBe('1: LV-T45 Engine | LV-T45 Engine 1 of 4 | LV-T45 Engine 1 of 4 | LV-T45 Engine 1 of 4 | LV-T45 Engine 1 of 4');
    stack.menu('LV-T45 Engine 1 of 4', 'Regroup');
    expect(stack.rows()[3]).toBe('1: LV-T45 Engine | LV-T45 Engine ×4');
    showsTheDocument();
  });

  it('shows what the editor does to the craft: detached stages that say so and cannot be removed, and their return', async () => {
    const before = stack.rows();
    await editor('detach');
    await until('the detached parts to be reported', () => stack.all().includes('detached'));
    // The first stage and everything on it: decoupler, tank, engine, and
    // four boosters of three parts each.
    expect(stack.all()).toContain('15 parts detached.');
    expect(doc!.looseParts).toBe(15);
    // The stages say what holds them, per stage (CraftStage.loose_parts).
    expect(stack.rows()).toEqual([
      '4: LV-H Vacuum Engine',
      '3: 4 detached parts keep this place',
      '2: 1 detached part keeps this place',
      '1: 5 detached parts keep this place',
    ]);
    expect(doc!.stages.map((s) => s.looseParts)).toEqual([5, 1, 4, 0]);
    expect(stack.text('[data-test=headline]')).toMatch(/^1 stage Δv [\d,]+ m\/s$/);

    // The server would refuse to remove such a stage, so the stack does
    // not offer to.
    expect(stack.all()).not.toContain('REMOVE');
    expect(stack.menuItems('stage 2')).toContain('-Remove stage');

    await editor('attach');
    await until('the parts to return', () => !stack.all().includes('detached'));
    // Every part is back in the stage it had.
    expect(stack.rows()).toEqual(before);
    showsTheDocument();
  });

  it('shows a refusal in the server\'s words, the order as the document has it (Review Focus 3)', async () => {
    const before = stack.rows();
    stack.click('+ STAGE');
    await stack.settled('the new stage', () => stack.rows().length === before.length + 1);
    const n = before.length + 1;
    // The stack offers nothing the server would refuse, so a refusal needs
    // the document to change between the frame the player sees and the
    // click: the vacuum engine is put into the empty stage by a command
    // that reaches the server just before the player's Remove.
    const empty = doc!.stages.at(-1)!.id;
    const engine = doc!.parts.find((p) => p.title === 'LV-H Vacuum Engine')!.id;
    const other = client.command({ case: 'setPartStage', value: { parts: [engine], to: { case: 'stage', value: empty }, vessel: 0 } });
    stack.click(`Remove stage ${n}`);
    await other;
    await stack.settled('the refusal', () => stack.all().includes('Not done.'));
    expect(stack.all()).toContain('Not done. The stage still holds 1 part; move it to another stage first.');
    showsTheDocument();
    stack.click('Dismiss');
    expect(stack.all()).not.toContain('Not done.');
    // The engine's own stage, emptied, went with the move: the order reads
    // as it did before the stage was added.
    expect(stack.rows()).toEqual(before);
  });

  // ---- The tank loadout editor, on the same craft ---------------------------

  const tanks = () => stack.tanks;
  const CRYO = 'CT-2 Cryogenic Tank';
  const BOOSTERS = 'FL-T800 Booster Tank ×4';
  /** What the server's document holds for the parts of a title. */
  const loaded = (title: string, symmetric: boolean): string[] =>
    doc!.parts
      .filter((p) => p.title === title && p.symmetry.length > 0 === symmetric)
      .map((p) => p.tanks.map((t) => `${t.resource} ${Math.round(t.capacity * 10) / 10} ${t.tier}`).join(', '));
  const done = (tank: string, what: string, cond: () => boolean) => until(what, () => !tanks().busy(tank) && cond());

  it('lists the craft\'s tanks from the document, the four booster tanks as one row', () => {
    expect(tanks().rows()).toEqual([
      'CT-2 Cryogenic Tank LH2 + LOX 100%',
      'FL-R25 RCS Tank N2H4 100%',
      'FL-T800 Booster Tank RP1 + LOX 100%',
      'FL-T800 Booster Tank ×4 RP1 + LOX 100%',
    ]);
    tanks().open(CRYO);
    // No loadout has been chosen by anyone: the server loaded the tank
    // for the vacuum engine under it, which burns hydrogen and oxygen 60
    // to 21 by volume. Its catalogue says hydrogen is cryogenic (tiers
    // offered) and, in its fixture definitions, that oxygen is not.
    expect(tanks().loadout(CRYO)).toEqual(['LH2 2074.1 MLI', 'LOX 725.9']);
    expect(tanks().text(CRYO)).toContain('CAPACITY 2,800 / 2,800L');
    expect(tanks().text(CRYO)).not.toContain('FREE');
    // 2 074 L of hydrogen at 0.07 and 726 L of oxygen at 1.2.
    expect(tanks().text(CRYO)).toContain('Σ MASS 1.02t');
    expect(doc!.parts.every((p) => !p.tanksUninitialised)).toBe(true);
  });

  it('changes insulation in the room the tank has, on a full tank, and offers no more than the tank holds', async () => {
    // Zero boil-off insulation on a full tank: the hydrogen's room holds less under it, and nothing is refused.
    tanks().click(CRYO, 'ZBO', 'LH2');
    await done(CRYO, 'the tier', () => tanks().loadout(CRYO)[0] === 'LH2 1885.5 ZBO');
    expect(tanks().loadout(CRYO)[1]).toBe('LOX 725.9');
    expect(tanks().text(CRYO)).not.toContain('FREE');
    expect(document.querySelector('.tre__refusal')).toBeNull();

    // More oxygen than there is room for: the edge stops at what is free,
    // and nothing is sent. (A refusal in the server's words, from a change
    // the document overtook, is in components/editor/editor-tanks-e2e.)
    const revision = doc!.revision;
    tanks().resize(CRYO, 'LOX', 2000);
    expect(tanks().loadout(CRYO)).toEqual(['LH2 1885.5 ZBO', 'LOX 725.9']);
    await new Promise((r) => setTimeout(r, 350));
    expect(doc!.revision).toBe(revision);
  });

  it('accepts a capacity that fits', async () => {
    // 1 800 L of hydrogen under zero boil-off takes 1 980 L of the tank.
    tanks().resize(CRYO, 'LH2', 1980);
    await done(CRYO, 'the capacity', () => loaded(CRYO, false)[0].startsWith('Liquid Hydrogen 1800 3'));
    expect(tanks().loadout(CRYO)[0]).toBe('LH2 1800 ZBO');
    expect(tanks().text(CRYO)).toContain('FREE 94.1L');
    expect(tanks().rows()[0]).toBe('CT-2 Cryogenic Tank LH2 + LOX 100%');
    expect(loaded(CRYO, false)).toEqual(['Liquid Hydrogen 1800 3, Liquid Oxygen 725.9 0']);
  });

  it('loads the four symmetric booster tanks in one command, and leaves the core\'s tank alone', async () => {
    const revision = doc!.revision;
    tanks().open(BOOSTERS);
    tanks().resize(BOOSTERS, 'RP1', 1000);
    await done(BOOSTERS, 'the change', () => loaded('FL-T800 Booster Tank', true)[0].startsWith('RP-1 1000 '));
    expect(tanks().loadout(BOOSTERS)[0]).toBe('RP1 1000');
    expect(loaded('FL-T800 Booster Tank', true)).toEqual(Array(4).fill('RP-1 1000 0, Liquid Oxygen 1650 0'));
    expect(loaded('FL-T800 Booster Tank', false)).toEqual(['RP-1 1350 0, Liquid Oxygen 1650 0']);
    // One change to the document: all four, or none.
    expect(doc!.revision).toBe(revision + 1n);
    expect(tanks().rows()[3]).toBe('FL-T800 Booster Tank ×4 RP1 + LOX 100%');
    expect(tanks().text(BOOSTERS)).toContain('FREE 350L');
    // 1 000 L of kerosene at 0.8 and 1 650 L of oxygen at 1.2, each.
    expect(tanks().text(BOOSTERS)).toContain('Σ MASS 2.78t EACH');
  });

  it('adds a resource into what is free, and returns the group to automatic loading', async () => {
    tanks().menu(BOOSTERS, 'FREE', 'Add resource… ▸', 'Hydrazine');
    await done(BOOSTERS, 'the new tank', () => tanks().loadout(BOOSTERS).length === 3);
    expect(tanks().loadout(BOOSTERS)[2]).toBe('N2H4 350');
    expect(loaded('FL-T800 Booster Tank', true)).toEqual(Array(4).fill('RP-1 1000 0, Liquid Oxygen 1650 0, Hydrazine 350 0'));

    // Automatic again: what the booster engine under each burns.
    tanks().click(BOOSTERS, 'AUTOMATIC');
    await done(BOOSTERS, 'the automatic loadout', () => tanks().loadout(BOOSTERS).length === 2 && tanks().loadout(BOOSTERS)[0] === 'RP1 1350');
    expect(loaded('FL-T800 Booster Tank', true)).toEqual(Array(4).fill('RP-1 1350 0, Liquid Oxygen 1650 0'));
    expect(tanks().rows()[3]).toBe('FL-T800 Booster Tank ×4 RP1 + LOX 100%');
  });

  // Last: the craft cannot be burnt from here on.
  it('STAGE-52: a craft that cannot be launched shows no delta-v, and says why', async () => {
    await editor('add someOtherModsPod 1');
    await until('the problem', () => stack.text('[data-test=preview-problem]') !== '');
    expect(doc!.previewProblem).not.toBe('');
    expect(stack.text('[data-test=preview-problem]')).toBe(`No Δv: ${doc!.previewProblem}`);
    const figures = stack.figures();
    expect(figures.length).toBeGreaterThan(0);
    // No figure on any card, and no running total at all.
    expect(figures.every((f) => f.dv === '—' && f.twr === '—' && f.tot === '')).toBe(true);
    expect(stack.text('[data-test=headline]')).toMatch(/^\d+ stages$/);
  });
});
