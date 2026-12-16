// The mock topic server's electrical bus and editor previews (protocol 11),
// held to the server's rules as invariants (specs/design/power.md,
// specs/design/staging.md). The client is joined to the mock in memory with
// a manual clock; what it holds is what a UI would see.

import { describe, expect, it } from 'vitest';
import {
  ChargeGauge,
  CommandStatus,
  DeployState,
  PowerDeviceKind,
  type PartPower,
  type PowerDevice,
} from '../src/gen/nova_topics_pb';
import { CatalogTopic, EditorCraftTopic, TopicClient, VesselPowerTopic, sampleRamp, type SocketLike } from '../src/core';
import { MockHost } from '../mock/session';
import { CRAFT_FIXTURES, MockCraft, buildCraftFixture } from '../mock/craft';
import { POWER_FIXTURES } from '../mock/world';

function setup(fixture = 'default') {
  const t = { now: 0 };
  const host = new MockHost(() => t.now);
  host.control((w) => w.setPowerFixture(fixture));
  const client = new TopicClient({
    now: () => t.now,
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
  const power = client.subscribe(VesselPowerTopic, 1, () => {});
  /** Advance `seconds` of UT in steps of `step` real seconds at `warp`. */
  const run = (seconds: number, check: () => void = () => {}, warp = 10, step = 0.5) => {
    host.control((w) => w.setWarp(warp));
    // By ticks, not by UT: the default fixture's flight script reverts.
    for (let i = Math.ceil(seconds / (warp * step) - 1e-9); i > 0; i--) {
      t.now += step;
      host.tick();
      check();
    }
  };
  const ut = () => client.clock.ut();
  const device = (part: number, kind: PowerDeviceKind): PowerDevice =>
    power.state.data!.get(part)!.devices.find((d) => d.kind === kind)!;
  const batteries = (): PartPower[] => [...power.state.data!.values()].filter((p) => p.battery);
  const total = () => {
    let level = 0;
    let capacity = 0;
    let rate = 0;
    for (const p of batteries()) {
      level += sampleRamp(p.battery!.charge!, ut());
      capacity += p.battery!.capacity;
      rate += p.battery!.charge!.rate;
    }
    return { level, capacity, rate, fraction: level / capacity };
  };
  return { t, host, client, power, run, ut, device, batteries, total };
}

type Rig = ReturnType<typeof setup>;

/** POW-1, POW-2, POW-4: the bus balances and no battery exceeds its rate. */
function assertBus(r: Rig): void {
  let batteries = 0;
  let devices = 0;
  for (const p of r.power.state.data!.values()) {
    if (p.battery) {
      const rate = p.battery.charge!.rate;
      batteries += rate;
      expect(Math.abs(rate)).toBeLessThanOrEqual(p.battery.maxRate + 1e-6);
    }
    for (const d of p.devices) {
      devices += d.power;
      expect(Math.abs(d.power)).toBeLessThanOrEqual(d.ratedPower + 1e-6);
      if (d.kind === PowerDeviceKind.SOLAR_PANEL) expect(d.power).toBeLessThanOrEqual(d.availablePower + 1e-6);
    }
  }
  expect(batteries).toBeCloseTo(devices, 6);
}

describe('the mock bus follows the server\'s rules', () => {
  it('POW-1, POW-2, POW-4: in every fixture the batteries\' rates sum to the devices\' powers, within each battery\'s rate', async () => {
    for (const name of Object.keys(POWER_FIXTURES)) {
      const r = setup(name);
      await Promise.resolve();
      expect(r.power.state.status, name).toBe('live');
      expect(r.power.state.data!.bus?.capacity).toBe(1_260_000);
      assertBus(r);
      r.run(1200, () => assertBus(r), 50, 0.37);
    }
  });

  it('POW-2: with full batteries in sunlight the generators are turned down to what is used', async () => {
    const r = setup('default');
    await Promise.resolve();
    expect(r.total().rate).toBe(0);
    const made = [...r.power.state.data!.values()].flatMap((p) => p.devices).filter((d) => d.power > 0).reduce((a, d) => a + d.power, 0);
    expect(made).toBeCloseTo(5 + 50, 6); // the avionics and the light
  });

  it('POW-8: the bus gauge turns to caution at 30 % and alert at 10 %, exactly, and each battery\'s with it', async () => {
    const r = setup('shortage');
    await Promise.resolve();
    expect(r.power.state.data!.bus!.gauge).toBe(ChargeGauge.NOMINAL);
    const seen: [ChargeGauge, number][] = [];
    r.run(4000, () => {
      const g = r.power.state.data!.bus!.gauge;
      if (seen.at(-1)?.[0] !== g) seen.push([g, r.total().fraction]);
      for (const p of r.batteries()) {
        const f = sampleRamp(p.battery!.charge!, r.ut()) / p.battery!.capacity;
        if (p.battery!.gauge === ChargeGauge.CAUTION) expect(f).toBeLessThanOrEqual(0.3 + 1e-6);
        if (p.battery!.gauge === ChargeGauge.ALERT) expect(f).toBeLessThanOrEqual(0.1 + 1e-6);
      }
    }, 20, 0.25);
    expect(seen.map((s) => s[0])).toEqual([ChargeGauge.NOMINAL, ChargeGauge.CAUTION, ChargeGauge.ALERT]);
    // Within one step of the crossing (at most 5 s of 350 W of 1.26 MJ).
    expect(seen[1][1]).toBeCloseTo(0.3, 2);
    expect(seen[2][1]).toBeCloseTo(0.1, 2);
  });

  it('POW-7: a battery\'s low alarm is raised at 10 % and cleared at 15 %', async () => {
    const r = setup('alert');
    await Promise.resolve();
    expect(r.batteries().every((p) => p.battery!.low)).toBe(true);
    expect(r.batteries().every((p) => p.battery!.lowBelow === 0.1 * p.battery!.capacity && p.battery!.okAbove === 0.15 * p.battery!.capacity)).toBe(true);
  });

  it('POW-15: the fuel cell starts below a fifth of the batteries\' total and stops above four fifths; POW-41: panels before the cell', async () => {
    const r = setup('low');
    await Promise.resolve();
    const cell = () => r.device(13, PowerDeviceKind.FUEL_CELL);
    expect(cell().on).toBe(false);
    expect([cell().startBelow, cell().stopAbove]).toEqual([0.2, 0.8]);
    const switches: [boolean, number][] = [];
    r.run(5000, () => {
      if ((switches.at(-1)?.[0] ?? false) !== cell().on) switches.push([cell().on, r.total().fraction]);
      if (cell().on && cell().power > 0) {
        // Whatever the sun gives is used before the cell's (POW-41).
        const sun = r.device(11, PowerDeviceKind.SOLAR_PANEL);
        expect(sun.power).toBeCloseTo(sun.availablePower, 6);
        expect(cell().power).toBeLessThan(cell().ratedPower);
      }
      assertBus(r);
    }, 20, 0.25);
    expect(switches.map((s) => s[0])).toEqual([true, false]);
    expect(switches[0][1]).toBeCloseTo(0.2, 2);
    expect(switches[1][1]).toBeCloseTo(0.8, 2);
  });

  it('POW-16: a running cell burns its manifold, refills it from a tenth while fed, and gives nothing once it is dry and unfed', async () => {
    const fed = setup('fuelcell');
    await Promise.resolve();
    const m = fed.device(13, PowerDeviceKind.FUEL_CELL).manifold!;
    expect(m.capacity).toBeCloseTo(1.466, 9);
    expect(m.level!.rate).toBeLessThan(0);
    const dry = setup('alert');
    await Promise.resolve();
    const c = dry.device(13, PowerDeviceKind.FUEL_CELL);
    expect(c.on).toBe(true);
    expect(c.power).toBe(0);
  });

  it('POW-18, POW-21: in a shortage the avionics are served whole and the light and the test load the same fraction', async () => {
    const r = setup('shortage');
    await Promise.resolve();
    const avionics = r.device(1, PowerDeviceKind.LOAD);
    const test = r.device(1, PowerDeviceKind.TEST_LOAD);
    const light = r.device(14, PowerDeviceKind.LIGHT);
    expect(test.on).toBe(true);
    expect(-avionics.power).toBeCloseTo(5, 9);
    expect(-test.power / test.ratedPower).toBeCloseTo(-light.power / light.ratedPower, 9);
    expect(-test.power).toBeLessThan(test.ratedPower);
    // The batteries give at most the sum of their rates (POW-4).
    expect(-r.total().rate).toBeCloseTo(350, 6);
  });

  it('POW-12, POW-27: panels extend and retract on command, the effect before the result; a panel that does not retract is refused in the server\'s words', async () => {
    const r = setup('default');
    await Promise.resolve();
    const state = (id: number) => r.device(id, PowerDeviceKind.SOLAR_PANEL).deploy!.state;
    expect([state(9), state(10)]).toEqual([DeployState.FOLDED, DeployState.FOLDED]);
    expect(r.device(9, PowerDeviceKind.SOLAR_PANEL).availablePower).toBe(0);
    expect(r.device(11, PowerDeviceKind.SOLAR_PANEL).deploy).toBeUndefined();
    await r.client.command({ case: 'setSolarDeployed', value: { parts: [9, 10], extended: true } });
    // The frame showing the change came before the answer.
    expect([state(9), state(10)]).toEqual([DeployState.EXTENDING, DeployState.EXTENDING]);
    expect(r.device(9, PowerDeviceKind.SOLAR_PANEL).deploy!.position!.rate).toBeCloseTo(1 / 4, 9);
    expect(r.device(9, PowerDeviceKind.SOLAR_PANEL).availablePower).toBe(0);
    r.run(7, () => assertBus(r), 1, 0.1);
    expect([state(9), state(10)]).toEqual([DeployState.EXTENDED, DeployState.EXTENDED]);
    expect(r.device(10, PowerDeviceKind.SOLAR_PANEL).availablePower).toBe(230);
    await expect(r.client.command({ case: 'setSolarDeployed', value: { parts: [9, 10], extended: false } })).rejects.toMatchObject({
      status: CommandStatus.REFUSED,
      message: 'OX-4L 1x6 Photovoltaic Panels cannot be retracted once extended',
    });
    expect(state(9)).toBe(DeployState.EXTENDED);
    await r.client.command({ case: 'setSolarDeployed', value: { parts: [9], extended: false } });
    expect(state(9)).toBe(DeployState.RETRACTING);
    // It goes on making power until it has folded.
    expect(r.device(9, PowerDeviceKind.SOLAR_PANEL).availablePower).toBe(150);
    r.run(5, () => {}, 1, 0.1);
    expect(state(9)).toBe(DeployState.FOLDED);
    await expect(r.client.command({ case: 'setSolarDeployed', value: { parts: [2], extended: true } })).rejects.toMatchObject({
      status: CommandStatus.UNKNOWN_TARGET,
    });
  });

  it('POW-21: the test load switches on the player\'s command, and a part with none is refused', async () => {
    const r = setup('default');
    await Promise.resolve();
    expect(r.device(1, PowerDeviceKind.TEST_LOAD).on).toBe(false);
    await r.client.command({ case: 'setTestLoad', value: { part: 1, on: true } });
    expect(r.device(1, PowerDeviceKind.TEST_LOAD).on).toBe(true);
    expect(r.device(1, PowerDeviceKind.TEST_LOAD).power).toBeLessThan(0);
    assertBus(r);
    await expect(r.client.command({ case: 'setTestLoad', value: { part: 2, on: true } })).rejects.toMatchObject({
      status: CommandStatus.UNKNOWN_TARGET,
      message: 'CT-2 Cryogenic Tank has no test load',
    });
  });

  it('POW-13: an RTG says what it gives now, when new, and what it loses over a Kerbin year', async () => {
    const r = setup('default');
    await Promise.resolve();
    const rtg = r.device(12, PowerDeviceKind.RTG);
    expect(rtg.rtg!.newPower).toBe(125);
    expect(rtg.ratedPower).toBeLessThan(125);
    expect(rtg.rtg!.yearLoss).toBeGreaterThan(0);
    expect(rtg.rtg!.yearLoss).toBeLessThan(rtg.ratedPower * 0.01);
  });
});

describe('the mock editor\'s previews (protocol 11)', () => {
  it('STAGE-29, STAGE-50: every fixture that can launch gives each burning stage the rocket equation and its thrust-to-weight at ignition', () => {
    for (const name of CRAFT_FIXTURES) {
      const craft = buildCraftFixture(name)!;
      const doc = craft.payload();
      expect(doc.stages.every((s) => s.preview !== undefined), name).toBe(true);
      if (!doc.launchable) continue;
      expect(doc.previewProblem, name).toBe('');
      for (const s of doc.stages) {
        const p = s.preview!;
        expect(p.deltaV, name).toBeGreaterThanOrEqual(0);
        if (p.deltaV === 0) {
          expect([p.twr, p.thrust]).toEqual([0, 0]);
          continue;
        }
        expect(p.twr).toBeCloseTo(p.thrust / (p.startMass * 9.80665), 9);
        expect(p.endMass).toBeLessThan(p.startMass);
        expect(p.burnTime).toBeGreaterThan(0);
      }
    }
    // A single engine's stage: exactly the rocket equation.
    const two = buildCraftFixture('two-stage')!.payload();
    const first = two.stages[0].preview!;
    expect(first.deltaV).toBeCloseTo(315 * 9.80665 * Math.log(first.startMass / first.endMass), 6);
    expect(two.stages.reduce((a, s) => a + s.preview!.deltaV, 0)).toBeGreaterThan(1000);
  });

  it('STAGE-52: a craft that cannot be launched has no delta-v anywhere, and says why', () => {
    const doc = buildCraftFixture('undefined-part')!.payload();
    expect(doc.launchable).toBe(false);
    expect(doc.previewProblem).toBe(doc.problem);
    expect(doc.stages.every((s) => s.preview!.deltaV === 0 && s.preview!.twr === 0)).toBe(true);
  });

  it('the previews follow the document: a stage change is burnt again', () => {
    const craft = buildCraftFixture('two-stage') as MockCraft;
    const before = craft.payload().stages.map((s) => s.preview!.deltaV);
    craft.moveStage(craft.stages[2].id, 0);
    const after = craft.payload().stages.map((s) => s.preview!.deltaV);
    expect(after).not.toEqual(before);
  });

  it('POW-28: rated figures per part and their sums; cryocoolers at their highest stage; test loads not counted', () => {
    const doc = buildCraftFixture('power')!.payload();
    const all = doc.parts.flatMap((p) => p.ratedPower);
    const kinds = new Set(all.map((r) => r.kind));
    for (const k of [PowerDeviceKind.LOAD, PowerDeviceKind.SOLAR_PANEL, PowerDeviceKind.FUEL_CELL, PowerDeviceKind.RTG, PowerDeviceKind.CRYOCOOLER,
      PowerDeviceKind.LIGHT, PowerDeviceKind.REACTION_WHEEL, PowerDeviceKind.ION_ENGINE, PowerDeviceKind.RADIATOR_PUMP, PowerDeviceKind.LANDING_LEG]) {
      expect(kinds.has(k), PowerDeviceKind[k]).toBe(true);
    }
    expect(kinds.has(PowerDeviceKind.TEST_LOAD)).toBe(false);
    expect(doc.powerBudget.generation).toBeCloseTo(125 + 2500 + 150 * 2 + 230 + 90, 9);
    expect(doc.powerBudget.consumption).toBeCloseTo(-all.filter((r) => r.watts < 0).reduce((a, r) => a + r.watts, 0), 9);
    expect(doc.powerBudget.storage).toBe(360_000 + 900_000);
    expect(doc.parts.reduce((a, p) => a + p.batteryCapacity, 0)).toBe(doc.powerBudget.storage);
  });
});

describe('the mock catalogue\'s parts (ENG-22, EDIT-36)', () => {
  it('lists every defined part with what it is, engines with their class and propellants', async () => {
    const r = setup();
    const catalog = r.client.subscribe(CatalogTopic, undefined, () => {});
    const craft = r.client.subscribe(EditorCraftTopic, undefined, () => {});
    await Promise.resolve();
    const parts = catalog.state.data!.parts;
    const terrier = parts.find((p) => p.title.includes('Terrier'))!;
    expect(terrier.engine!.class).toBe('vacuum');
    expect(terrier.engine!.maxThrust).toBe(60_000);
    expect(terrier.engine!.propellants.reduce((a, x) => a + x.fraction, 0)).toBeCloseTo(1, 12);
    expect(parts.find((p) => p.title === 'Probodobodyne OKTO')!.batteryCapacity).toBe(360_000);
    // Every part of the open craft that has a definition is in it.
    const names = new Set(parts.map((p) => p.name));
    for (const p of craft.state.data!.parts) if (p.title !== 'Mk1-3 Command Pod') expect(names.has(p.name), p.title).toBe(true);
  });

  it('serves the parts\' tree with full keys, and every part in one of its leaves', async () => {
    const r = setup();
    const catalog = r.client.subscribe(CatalogTopic, undefined, () => {});
    await Promise.resolve();
    const { groups, parts } = catalog.state.data!;
    const leaves: string[] = [];
    const walk = (nodes: typeof groups, parent: string) => {
      for (const g of nodes) {
        expect(g.key).toBe(parent ? `${parent}.${g.key.split('.').pop()}` : g.key);
        if (g.children.length === 0) leaves.push(g.key);
        else walk(g.children, g.key);
      }
    };
    walk(groups, '');
    expect(groups.map((g) => g.key)).toContain('tanks');
    expect(leaves).toContain('propulsion.vacuum.methalox');
    for (const p of parts) expect(leaves, p.title).toContain(p.group);
  });
});
