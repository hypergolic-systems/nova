// TEMPORARY (see world.ts). The editor's craft document, as nova-server
// keeps it (server/nova-server/src/craft.rs; specs/topic-protocol.md §5.4),
// re-stated in TypeScript so the staging stack can be developed and looked
// at with no server: the same commands, the same refusals in the same
// words, the same default firing order.
//
// It has no editor behind it. A fixture is a finished craft; the only
// things that change it are the staging and loadout commands. Its tanks are
// therefore already loaded, as if each had met its engine, except where a
// fixture leaves one uninitialised on purpose.
//
// Which engine draws from which tank is the server's rule (solver-spec
// §3.5): both leave the craft with the same stage, or the tank is marked as
// feeding the engine's. One simplification: a decoupler here always cuts
// the joint to its parent (the server follows its explosive node).

import { HELD_J_PER_L } from './thermal';

export interface MockCraftPart {
  id: number;
  /** 0 for the root. */
  parent: number;
  name: string;
  title: string;
  engine: boolean;
  decoupler: boolean;
  command: boolean;
  /** The other parts of its symmetry group. */
  symmetry: number[];
  /** Detached: not part of the craft, but still in the document. */
  loose: boolean;
  /** No Nova definition: the craft cannot be launched. */
  undefinedPart: boolean;
  /** Kilograms, empty. */
  dryMass: number;
  /** Litres its tanks divide; 0: no tank. */
  tankVolume: number;
  /** The only resources its tank may be given; empty: any. */
  tankHolds: string[];
  /** The definition's loadout: what a part with fixed contents holds. */
  defaultTanks: MockTank[];
  /** A tank the player fills: it starts uninitialised and is loaded for
   *  the first engine connected to it. Otherwise its contents are fixed
   *  by the definition until the player says otherwise. */
  auto: boolean;
  /** The loadout an engine or the player gave it. Absent: uninitialised
   *  (`auto`), or the definition's. */
  tanks?: MockTank[];
  /** An engine: what it burns, as shares by volume. */
  propellants: { resource: string; fraction: number }[];
  solidMotor: boolean;
  /** An engine: newtons at full throttle, seconds (vacuum). 0 otherwise. */
  maxThrust: number;
  isp: number;
  /** An engine: its class (a label, ENG-26) and gimbal range, degrees. */
  engineClass: string;
  gimbal: number;
  /** Its rated electrical figures (POW-28): watts by PowerDeviceKind,
   *  positive for generation, negative for consumption. Cryocoolers are
   *  not here: they follow the loadout (see `ratedPower`). */
  power: { kind: number; watts: number }[];
  /** Joules; 0 for no battery. */
  battery: number;
  /** The engine its tanks were last loaded for; 0 once loaded by hand. */
  loadedFor?: number;
  /** Stage numbers its tanks are marked as feeding (SetTankFeeds). */
  feeds?: number[];
  /** A procedural part (Nova's Payload or Payload Adapter): its kind. */
  shapeKind?: ShapeKind;
  /** The dimensions the player has set (SetPartShape), by key; the rest
   *  are its definition's defaults. */
  shape?: Record<string, number>;
  /** A crewed part: each seat's console, in seat order ('' a plain seat). */
  seats?: string[];
  /** Each seat's title (SetSeatTitle); '' untitled. One per seat. */
  seatTitles?: string[];
  /** A landing leg: out at launch (EDIT-38). */
  legsExtended?: boolean;
}

/** A new part's seat titles, from their consoles (CREW-13). */
export function defaultSeatTitles(consoles: readonly string[]): string[] {
  return consoles.map((c) => (c === 'flight' || c === 'remote' ? 'Pilot' : c === 'engineering' ? 'Engineer' : ''));
}

export type ShapeKind = 'payload' | 'adapter';

/** A dimension of a shape as data/Parts/Nova declares it: key, min, max,
 *  default. */
type ShapeDimSpec = [string, number, number, number];

/** The shapes of Nova's own parts (data/Parts/Nova/*.toml). */
export const SHAPES: Record<ShapeKind, ShapeDimSpec[]> = {
  payload: [
    ['diameter_m', 0.625, 10.0, 2.5],
    ['length_m', 0.25, 20.0, 4.0],
    ['top_taper_fraction', 0.0, 0.5, 0.0],
    ['top_taper_end_fraction', 0.0, 1.0, 0.5],
    ['bottom_taper_fraction', 0.0, 0.5, 0.0],
    ['bottom_taper_end_fraction', 0.0, 1.0, 0.5],
    ['mass_kg', 10.0, 200000.0, 2000.0],
  ],
  adapter: [['diameter_m', 0.3125, 10.0, 1.25]],
};

/** A dimension of a part as it stands: what the player set, or its
 *  definition's default. */
export function dimension(p: Pick<MockCraftPart, 'shapeKind' | 'shape'>, key: string): number {
  const spec = p.shapeKind ? SHAPES[p.shapeKind].find(([k]) => k === key) : undefined;
  return p.shape?.[key] ?? spec?.[3] ?? 0;
}

/** The stock node size a diameter is drawn at: the index of the nearest of
 *  KSP's sizes (shape.rs `node_size`). */
export function nodeSize(diameter: number): number {
  let best = 0;
  NODE_DIAMETERS.forEach((d, i) => { if (Math.abs(diameter - d) < Math.abs(diameter - NODE_DIAMETERS[best])) best = i; });
  return best;
}

/** KSP's node sizes by their stock diameters, m (shape.rs `node_diameter`). */
const NODE_DIAMETERS = [0.625, 1.25, 2.5, 3.75, 5.0, 7.5, 10.0];

/** The stock diameter of a node size, m. */
export function nodeDiameter(size: number): number {
  return NODE_DIAMETERS[Math.max(0, Math.min(NODE_DIAMETERS.length - 1, size))];
}

export interface MockTank {
  resource: string;
  /** Litres. */
  capacity: number;
  /** InsulationTier. */
  tier: number;
  /** Litres in it at launch, 0 to capacity. */
  amount: number;
}

/** The CATALOG payload: what nova-server's fixture definitions say, plus
 *  the two cryogens and the noble gas the fixtures leave out. */
const TIERS = [
  { tier: 0, volumePenalty: 0, name: 'Multi-layer insulation', abbreviation: 'MLI', passive: 1, stages: [] as { active: number; carnot: number }[] },
  { tier: 1, volumePenalty: 0.05, name: 'Heavy multi-layer insulation', abbreviation: 'Heavy MLI', passive: 0.1, stages: [] },
  { tier: 2, volumePenalty: 0.05, name: 'Broad-area cooling', abbreviation: 'BAC', passive: 0.1, stages: [{ active: 0.01, carnot: 0.2 }] },
  { tier: 3, volumePenalty: 0.1, name: 'Zero boil-off', abbreviation: 'ZBO', passive: 0.1, stages: [{ active: 0.01, carnot: 0.2 }, { active: 0, carnot: 0.1 }] },
];

/** What each tier does for a tank of a resource, as the server works it
 *  out (server/nova-server/src/catalog.rs): boil-off a day and the
 *  cooler's power and heat per litre, at each stage. */
function insulationOf(r: { density: number; boiloffPerSecond: number; boilingPointK?: number; latentHeat?: number }) {
  if (!(r.boiloffPerSecond > 0)) return [];
  const coolable = (r.boilingPointK ?? 0) > 0 && (r.latentHeat ?? 0) > 0;
  const leak = r.boiloffPerSecond * r.density * (r.latentHeat ?? 0);
  return TIERS.map((t) => ({
    tier: t.tier,
    stages: [
      { boiloffPerDay: r.boiloffPerSecond * 86400 * t.passive, powerPerLitre: 0, heatPerLitre: 0 },
      ...(coolable ? t.stages : []).map((st) => {
        const cop = (st.carnot * r.boilingPointK!) / (280 - r.boilingPointK!);
        const power = (leak * (t.passive - st.active)) / cop;
        return { boiloffPerDay: r.boiloffPerSecond * 86400 * st.active, powerPerLitre: power, heatPerLitre: power * (1 + cop) };
      }),
    ],
  }));
}

/** A node of the parts' tree as CATALOG carries it: its key the full path. */
interface MockGroup { key: string; title: string; children: MockGroup[] }
type GroupSpec = [string, string, GroupSpec[]?];
function group(key: string, title: string, children: GroupSpec[] = []): MockGroup {
  return { key, title, children: children.map(([k, t, c]) => group(`${key}.${k}`, t, c)) };
}

const RESOURCES = [
  { name: 'Electric Charge', abbreviation: 'EC', density: 0, cryogenic: false, boiloffPerSecond: 0, fluid: false },
  { name: 'Liquid Hydrogen', abbreviation: 'LH2', density: 0.07, cryogenic: true, boiloffPerSecond: 5.0e-6, fluid: true, boilingPointK: 20.3, latentHeat: 1000 },
  { name: 'Liquid Oxygen', abbreviation: 'LOX', density: 1.2, cryogenic: true, boiloffPerSecond: 1.2e-7, fluid: true, boilingPointK: 90.2, latentHeat: 213000 },
  { name: 'Methane', abbreviation: 'CH4', density: 0.42, cryogenic: true, boiloffPerSecond: 6.0e-8, fluid: true, boilingPointK: 111.7, latentHeat: 510000 },
  { name: 'RP-1', abbreviation: '', density: 0.8, cryogenic: false, boiloffPerSecond: 0, fluid: true },
  { name: 'Hydrazine', abbreviation: 'N2H4', density: 1.0, cryogenic: false, boiloffPerSecond: 0, fluid: true },
  { name: 'Xenon', abbreviation: 'Xe', density: 2.0, cryogenic: false, boiloffPerSecond: 0, fluid: true },
  { name: 'Ammonia', abbreviation: 'NH3', density: 0.6, cryogenic: false, boiloffPerSecond: 0, fluid: true },
  { name: 'Solid Propellant', abbreviation: 'SP', density: 1.8, cryogenic: false, boiloffPerSecond: 0, fluid: false },
];

export const MOCK_CATALOG = {
  resources: RESOURCES.map((r) => ({
    name: r.name, abbreviation: r.abbreviation, density: r.density, cryogenic: r.cryogenic,
    boiloffPerSecond: r.boiloffPerSecond, fluid: r.fluid, insulation: insulationOf(r),
  })),
  insulation: TIERS.map((t) => ({
    tier: t.tier, volumePenalty: t.volumePenalty, coolingMaxStage: t.stages.length, name: t.name, abbreviation: t.abbreviation,
    boiloffFraction: [t.passive, ...t.stages.map((st) => st.active)],
  })),
  /** Filled in once the fixtures' definitions below are made. */
  parts: [] as ReturnType<typeof catalogueParts>,
  /** The parts' tree, shaped like data/Parts/groups.toml (a subset of
   *  its keys): every key the full path, every mock part in a leaf. */
  groups: [
    group('avionics', 'Avionics', [['probe-cores', 'Probe cores'], ['attitude', 'Attitude'], ['communication', 'Communication']]),
    group('crew', 'Crew', [['command', 'Command']]),
    group('propulsion', 'Propulsion', [
      ['booster', 'Booster', [['kerolox', 'Kerolox']]],
      ['vacuum', 'Vacuum', [['methalox', 'Methalox'], ['hydrolox', 'Hydrolox']]],
      ['solid', 'Solid'],
      ['ion', 'Ion'],
    ]),
    group('tanks', 'Tanks', [['1-25m', '1.25 m'], ['2-5m', '2.5 m'], ['monopropellant', 'Monopropellant'], ['xenon', 'Xenon']]),
    group('power', 'Power', [['storage', 'Storage'], ['generation', 'Generation'], ['heat', 'Heat']]),
    group('structural', 'Structural', [['coupling', 'Coupling'], ['landing', 'Landing'], ['lights', 'Lights']]),
    group('payload', 'Payload', [['payload', 'Payload']]),
  ],
};

/** Capacity and insulation together: what a loadout takes of a tank. */
export function tankFootprint(tanks: readonly MockTank[]): number {
  return tanks.reduce((a, t) => a + t.capacity * (1 + (MOCK_CATALOG.insulation[t.tier]?.volumePenalty ?? 0)), 0);
}

export interface MockStage {
  id: number;
  /** Every part in the stage, detached ones included. */
  parts: number[];
}

export type CraftError =
  | { status: 'unknown-target'; message: string }
  | { status: 'refused'; message: string }
  | { status: 'invalid'; message: string };

export type StageTarget = { stage: number } | { newStageAt: number } | { unstaged: true };

const MAX_STAGES = 1000;
// Shown to a player as they are: no ids, which a player never sees.
const NO_PART = 'that part is no longer in the editor';
const NO_STAGE = 'that stage is no longer in the staging order';

const refused = (message: string): CraftError => ({ status: 'refused', message });
const invalid = (message: string): CraftError => ({ status: 'invalid', message });
const unknown = (message: string): CraftError => ({ status: 'unknown-target', message });

/** Most steps of history a document keeps; the oldest is forgotten. */
export const MAX_HISTORY = 64;

interface Snapshot {
  parts: MockCraftPart[];
  stages: MockStage[];
}

export class MockCraft {
  revision = 1;
  parts: MockCraftPart[] = [];
  stages: MockStage[] = [];
  private nextStage = 1;
  /** The craft before each step, oldest first; and before each undo. */
  private undone: Snapshot[] = [];
  private redone: Snapshot[] = [];

  /** What the player wrote about the craft. Not part of its history. */
  description = '';

  private snapshot(): Snapshot {
    return structuredClone({ parts: this.parts, stages: this.stages });
  }
  private restore(s: Snapshot): void {
    this.parts = structuredClone(s.parts);
    this.stages = structuredClone(s.stages);
    this.revision += 1;
  }
  /** Run a command as one step of history: if it changed the document it
   *  can be undone, and what had been undone can no longer be redone. */
  step(command: () => CraftError | undefined): CraftError | undefined {
    const before = this.snapshot();
    const revision = this.revision;
    const err = command();
    if (!err && this.revision !== revision) {
      this.redone = [];
      this.undone.push(before);
      if (this.undone.length > MAX_HISTORY) this.undone.shift();
    }
    return err;
  }
  undo(): CraftError | undefined {
    const then = this.undone.pop();
    if (!then) return refused('there is nothing to undo');
    this.redone.push(this.snapshot());
    this.restore(then);
    return undefined;
  }
  redo(): CraftError | undefined {
    const then = this.redone.pop();
    if (!then) return refused('there is nothing to redo');
    this.undone.push(this.snapshot());
    this.restore(then);
    return undefined;
  }
  /** How the document stands to the craft files; kept by the world. */
  unsaved = false;
  savedFile = '';
  /** The craft as a file would hold it, to tell whether it has changed. */
  fingerprint(): string {
    return JSON.stringify({ name: this.name, description: this.description, parts: this.parts.filter((p) => !p.loose), stages: this.stages });
  }

  /** A copy with a history of its own: what a craft file holds, opened. */
  copy(): MockCraft {
    const c = new MockCraft(this.name);
    c.parts = structuredClone(this.parts);
    c.stages = structuredClone(this.stages);
    c.nextStage = this.nextStage;
    c.description = this.description;
    return c;
  }

  constructor(public name: string) {}

  private mintStage(): number {
    return this.nextStage++;
  }
  private part(id: number): MockCraftPart | undefined {
    return this.parts.find((p) => p.id === id);
  }
  static stageable(p: MockCraftPart): boolean {
    return p.engine || p.decoupler;
  }

  /** The parts of the craft: everything not detached. */
  craftParts(): MockCraftPart[] {
    return this.parts.filter((p) => !p.loose);
  }
  get looseParts(): number {
    return this.parts.length - this.craftParts().length;
  }

  /** Why the craft cannot be launched, if it cannot. */
  problem(): string {
    const craft = this.craftParts();
    if (craft.length === 0) return 'the craft has no parts';
    const missing = [...new Set(craft.filter((p) => p.undefinedPart).map((p) => p.title))].sort();
    if (missing.length > 0) {
      return `the craft uses ${missing.join(', ')}, which ${missing.length === 1 ? 'has' : 'have'} no Nova definition`;
    }
    return '';
  }

  /** The stage number a part leaves the craft with: the stages that fire
   *  after the one that drops it (stages holding no craft part are not
   *  counted); -1 if nothing drops it. */
  leavesWith(part: MockCraftPart): number {
    const fired = this.stages.filter((s) => s.parts.some((id) => !this.part(id)?.loose));
    let n = -1;
    let p: MockCraftPart | undefined = part;
    while (p) {
      if (p.decoupler && p.parent !== 0) {
        const at = fired.findIndex((s) => s.parts.includes(p!.id));
        if (at >= 0) n = Math.max(n, fired.length - 1 - at);
      }
      p = p.parent === 0 ? undefined : this.part(p.parent);
    }
    return n;
  }

  /** Mark tanks as feeding stages (numbers); all of the parts or none. */
  setTankFeeds(parts: readonly number[], stages: readonly number[]): CraftError | undefined {
    const found = this.tankParts(parts);
    if (!Array.isArray(found)) return found;
    if (stages.some((s) => s < -1)) return invalid('a stage number below that of the parts nothing drops');
    if (new Set(stages).size !== stages.length) return invalid('a stage is named twice');
    const there = new Set(this.craftParts().map((p) => this.leavesWith(p)));
    const missing = stages.find((s) => !there.has(s));
    if (missing !== undefined) {
      return refused(missing === -1 ? 'every part of the craft is dropped by some stage: there is nothing left to feed' : 'no part of the craft leaves with that stage');
    }
    let changed = false;
    for (const p of found) {
      const own = this.leavesWith(p);
      const feeds = [...stages].filter((s) => s !== own).sort((a, b) => a - b);
      if (JSON.stringify(p.feeds ?? []) !== JSON.stringify(feeds)) changed = true;
      p.feeds = feeds;
    }
    if (changed) {
      this.loadNewTanks();
      this.revision += 1;
    }
    return undefined;
  }

  /** The engines that draw from a tank: the first to fire first, then in
   *  craft order. A solid motor burns its own grain and is not listed. */
  enginesDrawingFrom(tank: MockCraftPart): MockCraftPart[] {
    const fires = (p: MockCraftPart): number => {
      const at = this.stages.findIndex((s) => s.parts.includes(p.id));
      return at < 0 ? Number.MAX_SAFE_INTEGER : at;
    };
    const own = this.leavesWith(tank);
    const feeds = tank.feeds ?? [];
    return this.craftParts()
      .filter((p) => p.engine && !p.solidMotor && p.propellants.length > 0 && (this.leavesWith(p) === own || feeds.includes(this.leavesWith(p))))
      .map((p, i) => ({ p, i, at: fires(p) }))
      .sort((a, b) => a.at - b.at || a.i - b.i)
      .map((x) => x.p);
  }

  /** The loadout that fills a tank for an engine, under plain insulation. */
  static engineLoadout(volume: number, engine: MockCraftPart, held: readonly MockTank[] = []): MockTank[] {
    // A resource the tank holds keeps its insulation; a new one gets
    // plain insulation; the capacities fill the volume with it counted.
    const tierOf = (resource: string): number => held.find((t) => t.resource === resource)?.tier ?? 0;
    // A resource that stays is as full as it was; a new one is full.
    const fillOf = (resource: string): number => {
      const was = held.find((t) => t.resource === resource && t.capacity > 0);
      return was ? Math.min(1, Math.max(0, was.amount / was.capacity)) : 1;
    };
    const weight = engine.propellants.reduce((a, x) => a + x.fraction * (1 + (MOCK_CATALOG.insulation[tierOf(x.resource)]?.volumePenalty ?? 0)), 0);
    return engine.propellants.map((x) => {
      const capacity = (volume * x.fraction) / weight;
      return { resource: x.resource, capacity, tier: tierOf(x.resource), amount: capacity * fillOf(x.resource) };
    });
  }

  /** Load every uninitialised tank that an engine draws from, for the
   *  first of them to fire. A tank that has a loadout is never touched. */
  loadNewTanks(): void {
    for (const p of this.craftParts()) {
      if (!p.auto || p.tanks) continue;
      const [engine] = this.enginesDrawingFrom(p);
      if (engine) {
        p.tanks = MockCraft.engineLoadout(p.tankVolume, engine);
        p.loadedFor = engine.id;
      }
    }
  }

  /**
   * The server's default place for every stageable part: with `k`
   * decouplers between a part and the root, an engine goes `2k` stages from
   * the end of the order and a decoupler `2k + 1`.
   */
  stageByDefault(): void {
    const above = new Map<number, number>();
    for (const p of this.parts) {
      const inherited = above.get(p.parent) ?? 0;
      above.set(p.id, inherited + (p.decoupler ? 1 : 0));
      if (!MockCraft.stageable(p)) continue;
      const depth = 2 * inherited + (p.decoupler ? 1 : 0);
      while (this.stages.length <= depth) this.stages.unshift({ id: this.mintStage(), parts: [] });
      this.stages[this.stages.length - 1 - depth].parts.push(p.id);
    }
  }

  /** Arrange the order by hand (a fixture a player has already worked on). */
  arrange(order: number[][]): void {
    this.stages = order.map((parts) => ({ id: this.mintStage(), parts }));
  }

  // ---- The staging commands -------------------------------------------------

  setPartStage(parts: readonly number[], target: StageTarget | undefined): CraftError | undefined {
    if (parts.length === 0) return invalid('no parts named');
    if (!target) return invalid('no target named');
    const seen = new Set<number>();
    for (const id of parts) {
      const part = this.part(id);
      if (!part) return unknown(NO_PART);
      if (!MockCraft.stageable(part)) return refused(`${part.title} does nothing when staged`);
      if (seen.has(id)) return invalid(`${part.title} is named twice`);
      seen.add(id);
    }
    if ('stage' in target && !this.stages.some((s) => s.id === target.stage)) {
      return unknown(NO_STAGE);
    }
    if ('newStageAt' in target) {
      if (target.newStageAt > this.stages.length) {
        return invalid(`position ${target.newStageAt} is beyond the ${this.stages.length} stages there are`);
      }
      if (this.stages.length >= MAX_STAGES) return refused(`a craft may have ${MAX_STAGES} stages`);
    }
    let targetId: number | undefined;
    if ('stage' in target) targetId = target.stage;
    else if ('newStageAt' in target) {
      targetId = this.mintStage();
      this.stages.splice(target.newStageAt, 0, { id: targetId, parts: [] });
    }
    // Out of where they are; a stage emptied by that goes, unless it is
    // where they are going.
    this.stages = this.stages.filter((s) => {
      const before = s.parts.length;
      s.parts = s.parts.filter((id) => !seen.has(id));
      return before === 0 || s.parts.length > 0 || s.id === targetId;
    });
    this.stages.find((s) => s.id === targetId)?.parts.push(...parts);
    this.revision += 1;
    return undefined;
  }

  /**
   * Divide the tank volume of each of `parts` as given, each tank filled
   * to its amount; no tanks empties the tank volume, which is then the player's.
   * `automatic` (no tanks) returns them to automatic loading: loaded for
   * the engine that draws from them, uninitialised if none does (fixed
   * contents: the definition's). All of them or none.
   */
  setTankLoadout(parts: readonly number[], tanks: readonly MockTank[], automatic = false): CraftError | undefined {
    if (automatic && tanks.length > 0) return invalid('automatic loading takes no tanks');
    const named = new Set<string>();
    for (const t of tanks) {
      const resource = MOCK_CATALOG.resources.find((r) => r.name === t.resource);
      if (!resource) return invalid(`there is no resource ${JSON.stringify(t.resource)}`);
      if (!(resource.density > 0)) return refused(`${t.resource} is not something a tank holds`);
      if (named.has(t.resource)) return invalid(`${t.resource} is named twice`);
      named.add(t.resource);
      if (!Number.isFinite(t.capacity) || t.capacity <= 0) return invalid(`a capacity of ${t.capacity} L for ${t.resource}`);
      if (!Number.isInteger(t.tier) || t.tier < 0 || t.tier > 3) return invalid(`insulation tier ${t.tier}`);
      if (!Number.isFinite(t.amount) || t.amount < 0 || t.amount > t.capacity + 1e-6) {
        return invalid(`a starting amount of ${t.amount} L of ${t.resource} in a tank of ${t.capacity} L`);
      }
    }
    const found = this.tankParts(parts);
    if (!Array.isArray(found)) return found;
    const configs: [MockCraftPart, MockTank[] | undefined][] = [];
    for (const p of found) {
      const err = this.checkFits(p, tanks);
      if (err) return err;
      const same = !p.auto && tanks.length > 0 && tanks.length === p.defaultTanks.length &&
        tanks.every((t, i) => t.resource === p.defaultTanks[i].resource && t.capacity === p.defaultTanks[i].capacity && t.tier === p.defaultTanks[i].tier && t.amount === p.defaultTanks[i].amount);
      configs.push([p, automatic || same ? undefined : tanks.map((t) => ({ resource: t.resource, capacity: t.capacity, tier: t.tier, amount: Math.min(t.amount, t.capacity) }))]);
    }
    this.putLoadouts(configs);
    return undefined;
  }

  /**
   * Load the tank of each of `parts` for an engine that draws from it: the
   * one named, or with 0 the first to fire. All of them or none.
   */
  loadTanksForEngine(parts: readonly number[], engine: number): CraftError | undefined {
    const found = this.tankParts(parts);
    if (!Array.isArray(found)) return found;
    const named = engine === 0 ? undefined : this.part(engine);
    if (engine !== 0) {
      if (!named) return unknown(NO_PART);
      if (!named.engine) return refused(`${named.title} is not an engine`);
      if (named.solidMotor) return refused(`${named.title} is a solid motor: it burns only what is cast into it`);
    }
    const configs: [MockCraftPart, MockTank[] | undefined][] = [];
    const engines = new Map<MockCraftPart, number>();
    for (const p of found) {
      const reaching = this.enginesDrawingFrom(p);
      if (named && !reaching.includes(named)) return refused(`${named.title} does not draw from ${p.title}`);
      const chosen = named ?? reaching[0];
      if (!chosen) return refused(`no engine draws from ${p.title}`);
      const tanks = MockCraft.engineLoadout(p.tankVolume, chosen, p.tanks ?? (p.auto ? [] : p.defaultTanks));
      const err = this.checkFits(p, tanks);
      if (err) return err;
      configs.push([p, tanks]);
      engines.set(p, chosen.id);
    }
    this.putLoadouts(configs, engines);
    return undefined;
  }

  private tankParts(parts: readonly number[]): MockCraftPart[] | CraftError {
    if (parts.length === 0) return invalid('no parts named');
    const seen = new Set<number>();
    const out: MockCraftPart[] = [];
    for (const id of parts) {
      const p = this.part(id);
      if (!p) return unknown(NO_PART);
      if (seen.has(id)) return invalid(`${p.title} is named twice`);
      seen.add(id);
      if (p.undefinedPart) return refused(`${p.title} has no Nova definition`);
      if (p.tankVolume <= 0) return refused(`${p.title} has no tank`);
      out.push(p);
    }
    return out;
  }

  private checkFits(p: MockCraftPart, tanks: readonly MockTank[]): CraftError | undefined {
    // A tank holds what it was built for; one built for nothing in
    // particular holds any fluid, and nothing else.
    const allowed = (resource: string): boolean =>
      p.tankHolds.length > 0 ? p.tankHolds.includes(resource) : !!MOCK_CATALOG.resources.find((r) => r.name === resource)?.fluid;
    const not = tanks.find((t) => !allowed(t.resource));
    if (not) return refused(`${p.title} cannot hold ${not.resource}`);
    const footprint = tankFootprint(tanks);
    if (footprint > p.tankVolume + 1e-6) {
      return refused(`${footprint.toFixed(1)} L with its insulation is more than the ${p.tankVolume.toFixed(1)} L ${p.title} has room for`);
    }
    return undefined;
  }

  private putLoadouts(configs: [MockCraftPart, MockTank[] | undefined][], engines?: Map<MockCraftPart, number>): void {
    const before = JSON.stringify(configs.map(([p]) => p.tanks ?? null));
    for (const [p, config] of configs) {
      p.tanks = config;
      p.loadedFor = engines?.get(p) ?? 0;
    }
    this.loadNewTanks();
    if (JSON.stringify(configs.map(([p]) => p.tanks ?? null)) !== before) this.revision += 1;
  }

  /** Title one seat of a part (SetSeatTitle): trimmed, and "Passenger"
   *  (any case) or empty leaves it untitled. */
  setLegsAtLaunch(parts: number[], extended: boolean): CraftError | undefined {
    const found = parts.map((id) => this.part(id));
    if (found.some((p) => !p || !this.isLeg(p))) return unknown('no such landing leg');
    if (found.every((p) => (p!.legsExtended ?? false) === extended)) return undefined;
    for (const p of found) p!.legsExtended = extended;
    this.revision += 1;
    return undefined;
  }

  private isLeg(p: MockCraftPart): boolean {
    return CATALOGUE[p.name]?.power?.some(([kind]) => kind === K.LANDING_LEG) ?? false;
  }

  setSeatTitle(part: number, seat: number, title: string): CraftError | undefined {
    const p = this.part(part);
    if (!p) return unknown(NO_PART);
    if (p.undefinedPart) return refused(`${p.title} has no Nova definition`);
    const seats = p.seats ?? [];
    if (seats.length === 0) return refused(`${p.title} has no seats`);
    if (seat >= seats.length) return invalid(`${p.title} has ${seats.length} ${seats.length === 1 ? 'seat' : 'seats'}`);
    let t = title.trim();
    if (t.toLowerCase() === 'passenger') t = '';
    if ([...t].length > 64) return invalid('a seat title has at most 64 characters');
    const titles = [...(p.seatTitles ?? seats.map(() => ''))];
    if (titles[seat] === t) return undefined;
    titles[seat] = t;
    p.seatTitles = titles;
    this.revision += 1;
    return undefined;
  }

  /** Set dimensions of a procedural part (SetPartShape): merged into what
   *  it has, every key one of its dimensions and every value within its
   *  range, or nothing changes. Its mass is its `mass_kg`. */
  setPartShape(part: number, dims: Readonly<Record<string, number>>): CraftError | undefined {
    const p = this.part(part);
    if (!p) return unknown(NO_PART);
    if (p.undefinedPart) return refused(`${p.title} has no Nova definition`);
    if (!p.shapeKind) return refused(`${p.title} has no dimensions to set`);
    const keys = Object.keys(dims).sort();
    if (keys.length === 0) return invalid('no dimensions named');
    for (const key of keys) {
      const spec = SHAPES[p.shapeKind].find(([k]) => k === key);
      const value = dims[key];
      if (!spec) return invalid(`${p.title}: this part has no dimension \`${key}\``);
      if (!(value >= spec[1] && value <= spec[2])) return invalid(`${p.title}: \`${key}\` = ${value} is not within ${spec[1]} to ${spec[2]}`);
    }
    const merged = { ...(p.shape ?? {}), ...dims };
    if (JSON.stringify(Object.entries(merged).sort()) === JSON.stringify(Object.entries(p.shape ?? {}).sort())) return undefined;
    p.shape = merged;
    if (p.shapeKind === 'payload') p.dryMass = dimension(p, 'mass_kg');
    this.revision += 1;
    return undefined;
  }

  moveStage(stage: number, to: number): CraftError | undefined {
    const from = this.stages.findIndex((s) => s.id === stage);
    if (from < 0) return unknown(NO_STAGE);
    if (to >= this.stages.length) return invalid(`position ${to} is beyond the ${this.stages.length} stages there are`);
    if (from !== to) {
      const [s] = this.stages.splice(from, 1);
      this.stages.splice(to, 0, s);
      this.revision += 1;
    }
    return undefined;
  }

  addStage(at: number): CraftError | undefined {
    if (at > this.stages.length) return invalid(`position ${at} is beyond the ${this.stages.length} stages there are`);
    if (this.stages.length >= MAX_STAGES) return refused(`a craft may have ${MAX_STAGES} stages`);
    this.stages.splice(at, 0, { id: this.mintStage(), parts: [] });
    this.revision += 1;
    return undefined;
  }

  removeStage(stage: number): CraftError | undefined {
    const at = this.stages.findIndex((s) => s.id === stage);
    if (at < 0) return unknown(NO_STAGE);
    const held = this.stages[at].parts.length;
    if (held > 0) {
      const loose = this.stages[at].parts.filter((id) => this.part(id)?.loose).length;
      const s = held === 1 ? '' : 's';
      const which = loose === held ? `${held} detached part${s}` : loose === 0 ? `${held} part${s}` : `${held} parts, ${loose} of them detached`;
      return refused(`the stage still holds ${which}; move ${held === 1 ? 'it' : 'them'} to another stage first`);
    }
    this.stages.splice(at, 1);
    this.revision += 1;
    return undefined;
  }

  // ---- The topic payload ----------------------------------------------------

  /** The EDITOR_CRAFT payload, in protobuf-es init form. */
  payload() {
    const craft = this.craftParts();
    const inCraft = new Set(craft.map((p) => p.id));
    const stageOf = new Map<number, number>();
    for (const s of this.stages) for (const id of s.parts) stageOf.set(id, s.id);
    const problem = this.problem();
    const preview = this.preview();
    const rated = new Map(craft.map((p) => [p.id, ratedPower(p, p.tanks ?? (p.auto ? [] : p.defaultTanks))]));
    const all = [...rated.values()].flat();
    return {
      revision: BigInt(this.revision),
      name: this.name,
      root: craft[0]?.id ?? 0,
      parts: craft.map((p) => ({
        id: p.id,
        parent: p.parent,
        name: p.name,
        title: p.title,
        stage: stageOf.get(p.id) ?? 0,
        stageable: MockCraft.stageable(p),
        engine: p.engine,
        decoupler: p.decoupler,
        command: p.command,
        symmetry: p.symmetry.filter((id) => inCraft.has(id)),
        tanks: (p.tanks ?? (p.auto ? [] : p.defaultTanks)).map((t) => ({ ...t })),
        dryMass: p.dryMass,
        tankVolume: p.tankVolume,
        tankHolds: [...p.tankHolds],
        tanksUninitialised: p.auto && !p.tanks,
        propellants: p.propellants.map((x) => ({ ...x })),
        solidMotor: p.solidMotor,
        tankEngines: p.tankVolume > 0 ? this.enginesDrawingFrom(p).map((e) => e.id) : [],
        tankLoadedFor: p.loadedFor && inCraft.has(p.loadedFor) ? p.loadedFor : 0,
        tankFixed: p.tankVolume > 0 && !p.auto,
        leavesWith: this.leavesWith(p),
        tankFeeds: [...(p.feeds ?? [])],
        maxThrust: p.maxThrust,
        isp: p.isp,
        ratedPower: rated.get(p.id) ?? [],
        batteryCapacity: p.battery,
        shape: { ...(p.shape ?? {}) },
        seatTitles: [...(p.seatTitles ?? [])],
        hasLeg: this.isLeg(p),
        legsExtended: p.legsExtended ?? false,
      })),
      stages: this.stages.map((s, i) => ({
        id: s.id,
        parts: s.parts.filter((id) => inCraft.has(id)),
        looseParts: s.parts.filter((id) => !inCraft.has(id)).length,
        preview: preview.stages[i],
      })),
      looseParts: this.looseParts,
      launchable: problem === '',
      problem,
      undoSteps: this.undone.length,
      redoSteps: this.redone.length,
      description: this.description,
      unsaved: this.unsaved,
      savedFile: this.savedFile,
      // POW-28: the rated figures summed; test loads are not among them.
      powerBudget: {
        generation: all.filter((r) => r.watts > 0).reduce((a, r) => a + r.watts, 0),
        consumption: -all.filter((r) => r.watts < 0).reduce((a, r) => a + r.watts, 0),
        storage: craft.reduce((a, p) => a + p.battery, 0),
      },
      thermalBudget: this.thermalBudget(),
      previewProblem: preview.problem,
    };
  }

  /** THERM-9: rated heat against what takes it (preview.rs). */
  private thermalBudget() {
    const out = { made: 0, rejectedVacuum: 0, rejectedSunlit: 0, coolantJ: 0, evaporators: 0 };
    for (const p of this.craftParts()) {
      const h = CATALOGUE[p.name]?.heat;
      const tanks = p.tanks ?? (p.auto ? [] : p.defaultTanks);
      out.made += (h?.made ?? 0) + coolersAtFull(tanks).heat;
      out.rejectedVacuum += h?.vacuum ?? 0;
      out.rejectedSunlit += h?.sunlit ?? h?.vacuum ?? 0;
      out.evaporators += h?.evaporates ?? 0;
      out.coolantJ += tanks.filter((t) => t.resource === 'Ammonia').reduce((a, t) => a + t.amount * HELD_J_PER_L, 0);
    }
    return out;
  }

  // ---- Payloads (compose.rs) -------------------------------------------------

  /** Its slots: its Payload parts, in the craft's order (parents first). */
  payloadSlots(): MockCraftPart[] {
    return this.craftParts().filter((p) => p.shapeKind === 'payload');
  }
  /** Its Payload Adapters. A payload craft has exactly one. */
  payloadAdapters(): MockCraftPart[] {
    return this.craftParts().filter((p) => p.shapeKind === 'adapter');
  }

  /** Make `id` the root: the links on the way up to the old root turn
   *  round, and the parts are put back in parents-first order. */
  private reroot(id: number): void {
    const byId = new Map(this.parts.map((p) => [p.id, p]));
    const chain: MockCraftPart[] = [];
    for (let p = byId.get(id); p; p = p.parent === 0 ? undefined : byId.get(p.parent)) chain.push(p);
    for (let i = chain.length - 1; i > 0; i--) chain[i].parent = chain[i - 1].id;
    if (chain[0]) chain[0].parent = 0;
    const order: MockCraftPart[] = chain[0] ? [chain[0]] : [];
    for (let i = 0; i < order.length; i++) for (const p of this.parts) if (p.parent === order[i].id && p !== chain[0]) order.push(p);
    this.parts = order;
  }

  /**
   * A payload craft as it is mounted: without its adapter, rooted at the
   * part the adapter was on (compose.rs `strip_adapter`); or why it cannot
   * be one, by title.
   */
  stripAdapter(): MockCraft | string {
    const title = this.name;
    if (this.payloadSlots().length > 0) return `${title} has payload slots of its own`;
    const adapters = this.payloadAdapters();
    if (adapters.length === 0) return `${title} has no payload adapter`;
    if (adapters.length === 2) return `${title} has two payload adapters`;
    if (adapters.length > 2) return `${title} has ${adapters.length} payload adapters`;
    const a = adapters[0];
    const below = this.craftParts().filter((p) => p.parent === a.id);
    if (a.parent === 0 && below.length === 0) return `${title}'s payload adapter is attached to nothing`;
    if (below.length > (a.parent === 0 ? 1 : 0)) return `${title}'s payload adapter is attached to more than one part`;
    const mount = a.parent !== 0 ? a.parent : below[0].id;
    const c = this.copy();
    c.parts = c.parts.filter((p) => !p.loose && p.id !== a.id);
    const kept = new Set(c.parts.map((p) => p.id));
    c.stages = c.stages.map((s) => ({ id: s.id, parts: s.parts.filter((id) => kept.has(id)) })).filter((s) => s.parts.length > 0);
    c.reroot(mount);
    return c;
  }

  /**
   * A launcher with each slot filled by its payload craft (stripped), as
   * one craft (compose.rs `compose`): each payload hangs where its Payload
   * part did, the Payload parts go, and the payloads' stages follow the
   * launcher's, level by level; the launcher's feed marks are moved on by
   * the stages added after them. Where the parts sit is not worked out
   * here: the mock has no attach nodes.
   */
  static compose(launcher: MockCraft, payloads: readonly MockCraft[], title: string): MockCraft {
    const out = launcher.copy();
    out.name = title;
    out.parts = out.parts.filter((p) => !p.loose);
    const slots = out.payloadSlots();
    // A launcher built from its Payload: rooted at the part it is on.
    const root = out.parts[0];
    if (root && root.shapeKind === 'payload') {
      const child = out.parts.find((p) => p.parent === root.id);
      if (child) out.reroot(child.id);
    }
    const gone = new Set(slots.map((p) => p.id));
    out.parts = out.parts.filter((p) => !gone.has(p.id));
    const kept = new Set(out.parts.map((p) => p.id));
    out.stages = out.stages.map((s) => ({ id: s.id, parts: s.parts.filter((id) => kept.has(id)) })).filter((s) => s.parts.length > 0);
    const deepest = Math.max(0, ...payloads.map((c) => c.stages.length));
    for (const p of out.parts) if (p.feeds) p.feeds = p.feeds.map((k) => (k >= 0 ? k + deepest : k));
    let next = Math.max(0, ...out.parts.map((p) => p.id)) + 1;
    const levels: number[][] = Array.from({ length: deepest }, () => []);
    payloads.forEach((payload, i) => {
      const slot = slots[i];
      if (!slot) return;
      const id = new Map(payload.parts.map((p) => [p.id, next++]));
      for (const p of payload.parts) {
        out.parts.push({
          ...structuredClone(p),
          id: id.get(p.id)!,
          parent: p.parent === 0 ? slot.parent : id.get(p.parent) ?? 0,
          symmetry: p.symmetry.filter((m) => id.has(m)).map((m) => id.get(m)!),
          loadedFor: p.loadedFor ? id.get(p.loadedFor) : p.loadedFor,
        });
      }
      payload.stages.forEach((s, k) => levels[k].push(...s.parts.filter((x) => id.has(x)).map((x) => id.get(x)!)));
    });
    for (const parts of levels) out.stages.push({ id: out.mintStage(), parts });
    return out;
  }

  // ---- The previews (STAGE-29, STAGE-50 to STAGE-52) ------------------------

  /**
   * Burn the craft stage by stage, as the server does (preview.rs): each
   * stage that holds parts of the craft fired in order, its engines at full
   * throttle, vacuum figures; a stage burns until the tanks the next stage
   * with a decoupler drops have stopped feeding anything (with no such
   * stage, until nothing gives thrust); what it drops counts for nothing
   * after. Delta-v is F/ṁ · ln(m0/m1) between events; the ratio is the
   * thrust at ignition over the mass at ignition, against 9.80665 m/s². A
   * craft that cannot be launched has no burn, and says why.
   */
  preview(): { stages: StagePreviewInit[]; problem: string } {
    const zero = (): StagePreviewInit => ({ deltaV: 0, twr: 0, thrust: 0, burnTime: 0, startMass: 0, endMass: 0 });
    const out = this.stages.map(zero);
    const problem = this.problem();
    if (problem) return { stages: out, problem };
    const craft = this.craftParts();
    const byId = new Map(craft.map((p) => [p.id, p]));
    const present = new Set(craft.map((p) => p.id));
    const amounts = new Map<number, Map<string, number>>();
    for (const p of craft) {
      const tanks = p.tanks ?? (p.auto ? [] : p.defaultTanks);
      if (tanks.length) amounts.set(p.id, new Map(tanks.map((t) => [t.resource, t.amount])));
    }
    const leaves = new Map(craft.map((p) => [p.id, this.leavesWith(p)]));
    const subtree = (id: number): number[] => {
      const out = [id];
      for (let i = 0; i < out.length; i++) for (const p of craft) if (p.parent === out[i]) out.push(p.id);
      return out;
    };
    const cuts = (p: MockCraftPart): boolean => p.decoupler && p.parent !== 0 && present.has(p.id);
    const mass = (): number => {
      let m = 0;
      for (const id of present) {
        m += byId.get(id)!.dryMass;
        for (const [r, l] of amounts.get(id) ?? []) m += l * density(r);
      }
      return m;
    };
    // The tanks an engine draws from (STAGE-17, STAGE-20); a solid motor
    // burns only its own grain.
    const feeds = (engine: MockCraftPart, tank: MockCraftPart): boolean => {
      if (engine.solidMotor) return tank.id === engine.id;
      const own = leaves.get(tank.id)!;
      const at = leaves.get(engine.id)!;
      return own === at || (tank.feeds ?? []).includes(at);
    };
    const lit = new Set<number>();
    const fired = this.stages.map((st, i) => ({ st, i })).filter(({ st }) => st.parts.some((id) => byId.has(id)));
    for (let k = 0; k < fired.length; k++) {
      const { st, i } = fired[k];
      const p = out[i];
      for (const id of st.parts) {
        const part = byId.get(id);
        if (!part || !present.has(id)) continue;
        if (part.engine) lit.add(id);
      }
      for (const id of st.parts) {
        const part = byId.get(id);
        if (part && cuts(part)) for (const x of subtree(id)) present.delete(x);
      }
      // The tanks whose emptying ends the stage.
      const next = fired.slice(k + 1).find(({ st: n }) => n.parts.some((id) => byId.get(id) && cuts(byId.get(id)!)));
      const trigger = new Set<number>();
      if (next) {
        for (const id of next.st.parts) {
          const part = byId.get(id);
          if (part && cuts(part)) for (const x of subtree(id)) if (present.has(x)) trigger.add(x);
        }
      } else for (const id of present) trigger.add(id);
      p.startMass = mass();
      let elapsed = 0;
      let first = true;
      for (let guard = 0; guard < 10_000; guard++) {
        // What each running engine draws, litres a second, by tank and resource.
        const draws = new Map<string, number>();
        let thrust = 0;
        let flow = 0;
        for (const id of lit) {
          const e = byId.get(id)!;
          if (!present.has(id) || e.propellants.length === 0 || e.isp <= 0) continue;
          const mdot = e.maxThrust / (e.isp * 9.80665);
          const perVolume = e.propellants.reduce((a, x) => a + x.fraction * density(x.resource), 0);
          if (!(perVolume > 0)) continue;
          const litres = mdot / perVolume;
          const plan: [string, number][] = [];
          let starved = false;
          for (const x of e.propellants) {
            const holding = [...present]
              .map((t) => byId.get(t)!)
              .filter((t) => (amounts.get(t.id)?.get(x.resource) ?? 0) > 1e-9 && feeds(e, t));
            if (!holding.length) { starved = true; break; }
            // A tank discarded earlier drains first (STAGE-23); tanks of one
            // standing in proportion to what each holds (STAGE-24).
            const rank = Math.max(...holding.map((t) => leaves.get(t.id)!));
            const first = holding.filter((t) => leaves.get(t.id) === rank);
            const held = first.reduce((a, t) => a + amounts.get(t.id)!.get(x.resource)!, 0);
            for (const t of first) plan.push([`${t.id}|${x.resource}`, (x.fraction * litres * amounts.get(t.id)!.get(x.resource)!) / held]);
          }
          if (starved) continue;
          thrust += e.maxThrust;
          flow += mdot;
          for (const [key, r] of plan) draws.set(key, (draws.get(key) ?? 0) + r);
        }
        const flowing = [...draws.keys()].some((key) => trigger.has(Number(key.split('|')[0])));
        if (!(thrust > 1e-6) || !flowing) break;
        if (first) {
          p.thrust = thrust;
          p.twr = thrust / (p.startMass * 9.80665);
          first = false;
        }
        let dt = 1e7 - elapsed;
        for (const [key, r] of draws) {
          const [id, res] = key.split('|');
          dt = Math.min(dt, amounts.get(Number(id))!.get(res)! / r);
        }
        const m0 = mass();
        for (const [key, r] of draws) {
          const [id, res] = key.split('|');
          const tank = amounts.get(Number(id))!;
          const left = tank.get(res)! - r * dt;
          tank.set(res, left < 1e-9 ? 0 : left);
        }
        elapsed += dt;
        const m1 = mass();
        if (m1 > 0 && m0 > m1) p.deltaV += (thrust / flow) * Math.log(m0 / m1);
        if (elapsed >= 1e7) return { stages: this.stages.map(zero), problem: 'a stage burns without end' };
      }
      p.burnTime = elapsed;
      p.endMass = mass();
      if (p.deltaV === 0) {
        p.twr = 0;
        p.thrust = 0;
      }
    }
    return { stages: out, problem: '' };
  }
}

export interface StagePreviewInit {
  deltaV: number;
  twr: number;
  thrust: number;
  burnTime: number;
  startMass: number;
  endMass: number;
}

/** Kilograms as the craft would be launched: its parts' dry mass and what
 *  their tanks start with (LoadoutTank.amount). */
export function loadedMass(c: MockCraft): number {
  return c.craftParts().reduce(
    (a, p) => a + p.dryMass + (p.tanks ?? (p.auto ? [] : p.defaultTanks)).reduce((m, t) => m + t.amount * density(t.resource), 0),
    0,
  );
}

const density = (resource: string): number => MOCK_CATALOG.resources.find((r) => r.name === resource)?.density ?? 0;

/** A part's rated figures (POW-28): its definition's, and its cryocoolers
 *  at the highest stage each tank's tier has. */
export function ratedPower(p: { power: { kind: number; watts: number }[] }, loadout: readonly MockTank[]): { kind: number; watts: number }[] {
  const out = p.power.map((r) => ({ ...r }));
  const cooling = coolersAtFull(loadout).power;
  if (cooling > 0) out.push({ kind: K.CRYOCOOLER, watts: -cooling });
  return out;
}

/** What a loadout's cryocoolers draw and give off at their highest stage. */
function coolersAtFull(loadout: readonly MockTank[]): { power: number; heat: number } {
  const sum = { power: 0, heat: 0 };
  for (const t of loadout) {
    const r = MOCK_CATALOG.resources.find((x) => x.name === t.resource);
    const stages = r?.insulation[t.tier]?.stages ?? [];
    const top = Math.min(MOCK_CATALOG.insulation[t.tier]?.coolingMaxStage ?? 0, stages.length - 1);
    if (top <= 0) continue;
    sum.power += stages[top].powerPerLitre * t.capacity;
    sum.heat += stages[top].heatPerLitre * t.capacity;
  }
  return sum;
}

// ---- Fixtures ---------------------------------------------------------------

type Kind = 'command' | 'engine' | 'decoupler' | 'plain';

interface MockDef {
  /** The full key of its leaf of MOCK_CATALOG.groups; empty for the part
   *  with no definition. */
  group: string;
  title: string;
  kind: Kind;
  dryMass: number;
  tanks?: MockTank[];
  /** A volume the craft may divide as it likes; absent: what `tanks` take. */
  tankVolume?: number;
  holds?: string[];
  /** An engine: what it burns, by volume. */
  burns?: [string, number][];
  /** An engine that burns its own grain. */
  solid?: boolean;
  /** An engine: kN at full throttle and seconds (specs/design/engines.md ENG-6, ENG-14). */
  kn?: number;
  isp?: number;
  /** An engine's class and gimbal range, degrees. */
  class?: string;
  gimbal?: number;
  /** Rated electrical figures, watts by PowerDeviceKind (POW-28). */
  power?: [number, number][];
  /** Battery, joules. */
  battery?: number;
  /** Rated heat, watts (THERM-9): put on the loop, rejected in shadow and in
   *  Kerbin's sunlight, evaporated. */
  heat?: { made?: number; vacuum?: number; sunlit?: number; evaporates?: number };
  /** A procedural part: the kind of its shape (SHAPES). */
  shape?: ShapeKind;
  /** Its seats' consoles, in seat order ('' a plain seat). */
  seats?: string[];
}
/** PowerDeviceKind, as numbers (nova_topics.proto). */
const K = { LOAD: 1, SOLAR_PANEL: 3, FUEL_CELL: 4, CRYOCOOLER: 5, LIGHT: 7, RTG: 8, REACTION_WHEEL: 9, ION_ENGINE: 10, RADIATOR_PUMP: 11, LANDING_LEG: 12 } as const;
const KEROLOX: [string, number][] = [['RP-1', 2], ['Liquid Oxygen', 3]];
const METHALOX: [string, number][] = [['Methane', 4], ['Liquid Oxygen', 5]];
const d = (group: string, title: string, kind: Kind, dryMass: number, more: Partial<MockDef> = {}): MockDef => ({ group, title, kind, dryMass, ...more });
const t = (resource: string, capacity: number, tier = 0): MockTank => ({ resource, capacity, tier, amount: capacity });

const CATALOGUE: Record<string, MockDef> = {
  // Avionics, battery and reaction wheel as data/Parts gives them (POW-19,
  // POW-22).
  probe: d('avionics.probe-cores', 'Probodobodyne OKTO', 'command', 100, { power: [[K.LOAD, -5], [K.REACTION_WHEEL, -15]], battery: 360_000 }),
  pod: d('crew.command', 'Mk1 Command Pod', 'command', 800, { power: [[K.LOAD, -75], [K.REACTION_WHEEL, -250]], battery: 900_000, seats: ['flight'] }),
  // Flight controls, an engineering console and a plain seat (crew seats
  // design §1).
  pod3: d('crew.command', 'Mk1-3 Command Pod', 'command', 2600, { power: [[K.LOAD, -75], [K.REACTION_WHEEL, -500]], battery: 1_800_000, seats: ['flight', 'engineering', ''] }),
  tank: d('tanks.1-25m', 'FL-T400 Fuel Tank', 'plain', 250, { tanks: [t('RP-1', 800), t('Liquid Oxygen', 1200)] }),
  bigTank: d('tanks.2-5m', 'Rockomax X200-32 Fuel Tank', 'plain', 2000, { tanks: [t('RP-1', 6400), t('Liquid Oxygen', 9600)] }),
  // Cryogenic, with its hydrogen under an active cooler, and not full:
  // 150 L of its 2 800 L are free.
  cryoTank: d('tanks.2-5m', 'CT-2 Cryogenic Tank', 'plain', 350, { tankVolume: 2800, tanks: [t('Liquid Hydrogen', 1800, 2), t('Liquid Oxygen', 760)] }),
  monoTank: d('tanks.monopropellant', 'FL-R25 RCS Fuel Tank', 'plain', 40, { tanks: [t('Hydrazine', 250)], holds: ['Hydrazine'], tankVolume: 250 }),
  xenonTank: d('tanks.xenon', 'PB-X150 Xenon Container', 'plain', 24, { tanks: [t('Xenon', 400)], holds: ['Xenon'], tankVolume: 400 }),
  solar: d('power.generation', 'OX-STAT Photovoltaic Panels', 'plain', 5, { power: [[K.SOLAR_PANEL, 90]] }),
  spw: d('power.generation', 'SP-W 3x2 Photovoltaic Panels', 'plain', 25, { power: [[K.SOLAR_PANEL, 150]] }),
  ox4l: d('power.generation', 'OX-4L 1x6 Photovoltaic Panels', 'plain', 17.5, { power: [[K.SOLAR_PANEL, 230]] }),
  rtg: d('power.generation', 'PB-NUK Radioisotope Thermoelectric Generator', 'plain', 80, { power: [[K.RTG, 125]], heat: { made: 75 } }),
  battery: d('power.storage', 'Z-100 Rechargeable Battery Pack', 'plain', 5, { battery: 900_000 }),
  fuelCell: d('power.generation', 'Fuel Cell', 'plain', 50, { power: [[K.FUEL_CELL, 2500]], heat: { made: 1667 } }),
  light: d('structural.lights', 'Illuminator Mk1', 'plain', 15, { power: [[K.LIGHT, -50]] }),
  wheel: d('avionics.attitude', 'Small Inline Reaction Wheel', 'plain', 50, { power: [[K.REACTION_WHEEL, -250]] }),
  // Its pump at its larger cooling, 10.5 kW, at 0.01 W a watt (POW-24).
  radiator: d('power.heat', 'Thermal Control System (medium)', 'plain', 250, { power: [[K.RADIATOR_PUMP, -105]], heat: { vacuum: 7500 } }),
  // A fixed panel on the side the vessel's panels turn to the sun.
  panelRadiator: d('power.heat', 'Radiator Panel (large)', 'plain', 50, { heat: { vacuum: 1000, sunlit: 623 } }),
  evaporator: d('power.heat', 'Coolant Evaporator', 'plain', 25, { heat: { evaporates: 25_000 } }),
  coolantTank: d('tanks.1-25m', 'FL-T100 Fuel Tank', 'plain', 62.5, { tankVolume: 500, tanks: [t('Ammonia', 100)] }),
  leg: d('structural.landing', 'LT-1 Landing Struts', 'plain', 50, { power: [[K.LANDING_LEG, -30]] }),
  antenna: d('avionics.communication', 'Communotron 16', 'plain', 5),
  terrier: d('propulsion.vacuum.methalox', 'LV-909 "Terrier" Liquid Fuel Engine', 'engine', 500, { burns: METHALOX, kn: 60, isp: 360, class: 'vacuum', gimbal: 4 }),
  swivel: d('propulsion.booster.kerolox', 'LV-T45 "Swivel" Liquid Fuel Engine', 'engine', 1500, { burns: KEROLOX, kn: 215, isp: 315, class: 'booster', gimbal: 3 }),
  reliant: d('propulsion.booster.kerolox', 'LV-T30 "Reliant" Liquid Fuel Engine', 'engine', 1250, { burns: KEROLOX, kn: 240, isp: 304, class: 'booster' }),
  mainsail: d('propulsion.booster.kerolox', 'RE-M3 "Mainsail" Liquid Fuel Engine', 'engine', 6000, { burns: KEROLOX, kn: 1500, isp: 304, class: 'booster', gimbal: 2 }),
  spark: d('propulsion.vacuum.methalox', '48-7S "Spark" Liquid Fuel Engine', 'engine', 130, { burns: METHALOX, kn: 20, isp: 350, class: 'vacuum', gimbal: 3 }),
  dawn: d('propulsion.ion', 'IX-6315 "Dawn" Electric Propulsion System', 'engine', 250, { burns: [['Xenon', 1]], kn: 0.09, isp: 3100, class: 'ionic', power: [[K.ION_ENGINE, -2300]], heat: { made: 782 } }),
  hammer: d('propulsion.solid', 'RT-10 "Hammer" Solid Fuel Booster', 'engine', 750, { solid: true, kn: 227, isp: 235, class: 'booster' }),
  sepratron: d('propulsion.solid', 'Sepratron I', 'engine', 12, { solid: true, kn: 18, isp: 180, class: 'booster' }),
  // A solid motor with its grain as a tank the definition fixes.
  flea: d('propulsion.solid', 'RT-5 "Flea" Solid Fuel Booster', 'engine', 450, { solid: true, kn: 192, isp: 225, class: 'booster', burns: [['Solid Propellant', 1]], tanks: [t('Solid Propellant', 560)], holds: ['Solid Propellant'], tankVolume: 560 }),
  decoupler: d('structural.coupling', 'TD-12 Decoupler', 'decoupler', 40),
  bigDecoupler: d('structural.coupling', 'TD-25 Decoupler', 'decoupler', 160),
  radial: d('structural.coupling', 'TT-38K Radial Decoupler', 'decoupler', 25),
  // The flight script's vessel's engines (world.ts), under its names.
  vacEngine: d('propulsion.vacuum.hydrolox', 'LV-H Vacuum Engine', 'engine', 450, { burns: [['Liquid Hydrogen', 60], ['Liquid Oxygen', 21]], kn: 30, isp: 440, class: 'vacuum' }),
  boosterEngine: d('propulsion.booster.kerolox', 'LV-T45 Engine', 'engine', 1500, { burns: KEROLOX, kn: 215, isp: 315, class: 'booster', gimbal: 3 }),
  // Nova's own parts (data/Parts/Nova): a payload's stand-in, whose mass
  // is its `mass_kg`, and the marker of where a payload craft is mounted.
  NovaPayload: d('payload.payload', 'Payload', 'plain', 2000, { shape: 'payload' }),
  NovaPayloadAdapter: d('payload.payload', 'Payload Adapter', 'plain', 0, { shape: 'adapter' }),
  // A part Nova has no definition for.
  unknownPod: d('', 'Mk1-3 Command Pod', 'command', 0),
};

/** The CATALOG's part definitions (ENG-22, EDIT-36): every part the mock's
 *  fixtures use that has a Nova definition, by name. */
function catalogueParts() {
  return Object.entries(CATALOGUE)
    .filter(([name]) => name !== 'unknownPod')
    .map(([name, def]) => {
      const tanks = def.tanks ?? [];
      const fixed = (def.holds ?? []).length > 0 || new Set(tanks.map((x) => x.resource)).size <= 1;
      const total = (def.burns ?? []).reduce((a, [, r]) => a + r, 0);
      return {
        name,
        title: def.title,
        group: def.group,
        dryMass: def.dryMass,
        command: def.kind === 'command',
        decoupler: def.kind === 'decoupler',
        tankVolume: def.tankVolume ?? tankFootprint(tanks),
        engine: def.kind === 'engine'
          ? {
              class: def.class ?? '',
              maxThrust: (def.kn ?? 0) * 1000,
              isp: def.isp ?? 0,
              gimbalRange: def.gimbal ?? 0,
              propellants: (def.burns ?? []).map(([resource, r]) => ({ resource, fraction: r / total })),
              solidMotor: def.solid ?? false,
            }
          : undefined,
        ratedPower: ratedPower({ power: (def.power ?? []).map(([kind, watts]) => ({ kind, watts })) }, fixed ? tanks : []),
        batteryCapacity: def.battery ?? 0,
        shape: def.shape
          ? { kind: def.shape, dims: SHAPES[def.shape].map(([key, min, max, defaultValue]) => ({ key, min, max, defaultValue })) }
          : undefined,
        seats: (def.seats ?? []).map((console) => ({ console, remoteCommandBytesPerS: 0 })),
      };
    });
}

MOCK_CATALOG.parts.push(...catalogueParts());

/** Builds a craft part by part, as the editor would report it. */
class Builder {
  readonly craft: MockCraft;
  constructor(name: string) {
    this.craft = new MockCraft(name);
  }
  add(def: string, parent = 0): number {
    const { title, kind, dryMass, tanks = [], tankVolume, holds = [], burns = [], solid = false, kn = 0, isp = 0, power = [], battery = 0 } = CATALOGUE[def];
    const id = this.craft.parts.length + 1;
    // A tank the player fills: nothing restricts it, and its definition's
    // loadout is a mixture, not one resource it was built for.
    const auto = holds.length === 0 && new Set(tanks.map((x) => x.resource)).size > 1;
    const total = burns.reduce((a, [, ratio]) => a + ratio, 0);
    this.craft.parts.push({
      id, parent, name: def, title,
      engine: kind === 'engine', decoupler: kind === 'decoupler', command: kind === 'command',
      symmetry: [], loose: false, undefinedPart: def === 'unknownPod',
      dryMass, tankVolume: tankVolume ?? tankFootprint(tanks), tankHolds: holds, defaultTanks: tanks,
      // A fixture is a finished craft: its tanks have been loaded.
      auto, tanks: auto ? tanks.map((x) => ({ ...x })) : undefined,
      propellants: burns.map(([resource, ratio]) => ({ resource, fraction: ratio / total })),
      solidMotor: solid,
      maxThrust: kn * 1000,
      isp,
      engineClass: CATALOGUE[def].class ?? '',
      gimbal: CATALOGUE[def].gimbal ?? 0,
      power: power.map(([kind, watts]) => ({ kind, watts })),
      battery,
      shapeKind: CATALOGUE[def].shape,
      seats: CATALOGUE[def].seats ? [...CATALOGUE[def].seats] : undefined,
      seatTitles: CATALOGUE[def].seats ? defaultSeatTitles(CATALOGUE[def].seats) : undefined,
    });
    return id;
  }
  /** Leave a tank as it is when first put on a craft: nothing in it. */
  unloaded(id: number): number {
    this.craft.parts[id - 1].tanks = undefined;
    return id;
  }
  /** `count` copies of a chain of parts around `parent`, in symmetry.
   *  Returns the ids per chain position: [position][copy]. */
  ring(count: number, parent: number, chain: string[]): number[][] {
    const out: number[][] = chain.map(() => []);
    for (let i = 0; i < count; i++) {
      let on = parent;
      chain.forEach((def, at) => {
        // A chain entry may hang off the first of the chain ("^def").
        const offFirst = def.startsWith('^');
        on = this.add(offFirst ? def.slice(1) : def, offFirst ? out[0][i] : on);
        out[at].push(on);
      });
    }
    for (const group of out) {
      for (const id of group) this.craft.parts[id - 1].symmetry = group.filter((o) => o !== id);
    }
    return out;
  }
  detach(root: number): void {
    const gone = new Set([root]);
    for (const p of this.craft.parts) if (gone.has(p.parent)) gone.add(p.id);
    for (const p of this.craft.parts) if (gone.has(p.id)) p.loose = true;
  }
}

export const CRAFT_FIXTURES = [
  'three-stage', 'two-stage', 'empty', 'probe', 'satellite', 'detached', 'undefined-part', 'unstaged', 'large', 'tanks', 'engines', 'no-engine',
  'boosters', 'fed', 'amounts', 'power', 'heat', 'cooled', 'launcher', 'lander',
] as const;
export type CraftFixture = (typeof CRAFT_FIXTURES)[number];

/** A fixture by name; undefined for `none` (no document is open) and for
 *  any name that is not a fixture. */
export function buildCraftFixture(name: string): MockCraft | undefined {
  switch (name as CraftFixture) {
    case 'empty':
      return new Builder('Untitled Space Craft').craft;

    case 'probe': {
      const b = new Builder('Untitled Space Craft');
      b.add('probe');
      return b.craft;
    }

    case 'satellite': {
      const b = new Builder('Relay 1');
      const core = b.add('probe');
      b.add('rtg', core);
      b.add('antenna', core);
      b.ring(4, core, ['solar']);
      return b.craft;
    }

    case 'power': {
      // One of every kind the editor's power budget counts (POW-28): a
      // probe core's avionics and wheel, a battery, panels, an RTG, a fuel
      // cell, a light, a wheel, a radiator pump, a landing leg, an ion
      // engine with its xenon, and a cryogenic tank whose cooler counts at
      // its highest stage.
      const b = new Builder('Power Survey');
      const core = b.add('probe');
      b.add('battery', core);
      b.add('rtg', core);
      b.add('fuelCell', core);
      b.add('light', core);
      b.add('wheel', core);
      b.add('radiator', core);
      b.ring(2, core, ['spw']);
      b.add('ox4l', core);
      b.add('solar', core);
      b.ring(3, core, ['leg']);
      const cryo = b.add('cryoTank', core);
      const xenon = b.add('xenonTank', cryo);
      b.add('dawn', xenon);
      b.craft.stageByDefault();
      return b.craft;
    }

    case 'heat':
    case 'cooled': {
      // A fuel cell whose heat is more than its one radiator takes, with
      // ammonia for the rest and an evaporator (THERM-9); or with a
      // radiator that copes, and neither.
      const b = new Builder('Kettle');
      const core = b.add('probe');
      b.add('fuelCell', core);
      if (name === 'heat') {
        b.add('panelRadiator', core);
        b.add('evaporator', b.add('coolantTank', core));
      } else {
        b.add('radiator', core);
      }
      return b.craft;
    }

    case 'two-stage':
    case 'detached': {
      const b = new Builder('Nova Explorer');
      const core = b.add('probe');
      b.add('rtg', core);
      const upperTank = b.add('tank', core);
      const upper = b.add('terrier', upperTank);
      const sep = b.add('decoupler', upper);
      const tank = b.add('tank', sep);
      b.add('swivel', tank);
      b.craft.stageByDefault();
      // The booster pulled off and held: its engine and its decoupler keep
      // their stages, which now show empty.
      if (name === 'detached') b.detach(sep);
      return b.craft;
    }

    case 'three-stage':
    case 'undefined-part':
    case 'unstaged': {
      const b = new Builder('Kerbal X');
      const core = b.add(name === 'undefined-part' ? 'unknownPod' : 'probe');
      const upperTank = b.add('cryoTank', core);
      b.add('monoTank', upperTank);
      const upper = b.add('terrier', upperTank);
      const sep = b.add('decoupler', upper);
      const tank = b.add('bigTank', sep);
      const main = b.add('swivel', tank);
      const [radials, , boosters] = b.ring(4, tank, ['radial', 'tank', 'hammer']);
      // As a player would have it: boosters and the core light together.
      b.craft.arrange([[...boosters, main], radials, [sep], [upper]]);
      if (name === 'unstaged') {
        b.craft.setPartStage([upper], { unstaged: true });
        b.craft.addStage(b.craft.stages.length);
      }
      return b.craft;
    }

    case 'tanks': {
      // One of each kind of tank, for the loadout editor: fixed and
      // configurable, restricted and not, a symmetric pair, a pair the
      // player has already loaded differently from each other, and one
      // that no engine has been connected to yet.
      const b = new Builder('Tanker');
      const core = b.add('probe');
      const cryo = b.add('cryoTank', core);
      b.add('monoTank', cryo);
      b.add('xenonTank', cryo);
      const [pair] = b.ring(2, cryo, ['tank']);
      const [odd] = b.ring(2, cryo, ['cryoTank']);
      b.craft.setTankLoadout([odd[1]], [{ resource: 'Methane', capacity: 1000, tier: 3, amount: 1000 }, { resource: 'Liquid Oxygen', capacity: 1250, tier: 0, amount: 1250 }]);
      b.add('terrier', cryo);
      // Below a decoupler with no engine of its own: not loaded yet.
      b.unloaded(b.add('tank', b.add('decoupler', cryo)));
      void pair;
      b.craft.stageByDefault();
      return b.craft;
    }

    case 'engines': {
      // Two engines that burn different things on one stage, for the
      // choice of which to load a tank for: a tank the server loaded for
      // the first of them, one the player has insulated, one below a
      // decoupler that nothing draws from, and solid motors with their
      // grain.
      const b = new Builder('Two Burners');
      const core = b.add('probe');
      const tank = b.unloaded(b.add('tank', core));
      b.add('cryoTank', tank);
      b.add('terrier', tank);
      b.add('swivel', tank);
      b.ring(2, tank, ['radial', 'flea']);
      b.unloaded(b.add('tank', b.add('decoupler', tank)));
      b.craft.stageByDefault();
      b.craft.loadNewTanks();
      return b.craft;
    }

    case 'no-engine': {
      // Tanks and nothing to burn from them: every tank the player fills
      // is still empty.
      const b = new Builder('Depot');
      const core = b.add('probe');
      const tank = b.unloaded(b.add('tank', core));
      b.unloaded(b.add('cryoTank', tank));
      b.add('monoTank', tank);
      b.ring(2, tank, ['radial', 'flea']);
      b.craft.stageByDefault();
      return b.craft;
    }

    case 'boosters':
    case 'fed': {
      // A kerolox core with four boosters on radial decouplers, staged so
      // that the core lights with the boosters at lift-off (the player has
      // moved it: STAGE-6 would light it last). `fed`: the boosters' tanks
      // are marked as feeding the core, which then draws from them first
      // (STAGE-20, STAGE-23).
      const b = new Builder('Nova Heavy');
      const core = b.add('probe');
      const upperTank = b.add('tank', core);
      const upper = b.add('terrier', upperTank);
      const sep = b.add('bigDecoupler', upper);
      const coreTank = b.add('bigTank', sep);
      const main = b.add('mainsail', coreTank);
      const [radials, tanks, engines] = b.ring(4, coreTank, ['radial', 'tank', 'reliant']);
      b.craft.arrange([[...engines, main], radials, [sep], [upper]]);
      // The upper tank was loaded for the Terrier, the rest for kerolox.
      b.craft.parts[upperTank - 1].tanks = MockCraft.engineLoadout(b.craft.parts[upperTank - 1].tankVolume, b.craft.parts[upper - 1]);
      if (name === 'fed') b.craft.setTankFeeds(tanks, [b.craft.leavesWith(b.craft.parts[coreTank - 1])]);
      return b.craft;
    }

    case 'amounts': {
      // Starting amounts (TANK-41) and a tank emptied by hand (TANK-39):
      // a stage launched part full, a tank the player emptied, a tank
      // set to start empty, and one still waiting to be loaded.
      const b = new Builder('Lander');
      const core = b.add('probe');
      const cryo = b.add('cryoTank', core);
      const tank = b.add('tank', cryo);
      b.add('terrier', tank);
      const emptied = b.add('tank', cryo);
      b.unloaded(b.add('tank', b.add('decoupler', cryo)));
      b.craft.stageByDefault();
      b.craft.setTankLoadout([cryo], [
        { resource: 'Liquid Hydrogen', capacity: 1800, tier: 2, amount: 1200 },
        { resource: 'Liquid Oxygen', capacity: 760, tier: 0, amount: 190 },
      ]);
      b.craft.setTankLoadout([tank], [
        { resource: 'Methane', capacity: 888.9, tier: 0, amount: 0 },
        { resource: 'Liquid Oxygen', capacity: 1111.1, tier: 0, amount: 1111.1 },
      ]);
      b.craft.setTankLoadout([emptied], []);
      return b.craft;
    }

    case 'large': {
      // Seven stacked stages, three of them carrying a ring of boosters
      // with separation motors: 15 stages, 85 parts that fire.
      const b = new Builder('Eve Ascent and Return');
      let on = b.add('pod');
      const engines = ['spark', 'terrier', 'terrier', 'swivel', 'swivel', 'mainsail', 'mainsail'];
      engines.forEach((engine, level) => {
        const tank = b.add(level < 3 ? 'tank' : 'bigTank', on);
        on = b.add(engine, tank);
        const ring = level === 2 ? 6 : level === 4 ? 8 : level === 6 ? 4 : 0;
        if (ring) b.ring(ring, tank, ['radial', 'tank', 'hammer', '^sepratron', '^sepratron']);
        if (level < engines.length - 1) on = b.add(level < 4 ? 'decoupler' : 'bigDecoupler', on);
      });
      b.craft.stageByDefault();
      return b.craft;
    }

    case 'launcher': {
      // A launcher (one Payload part, so one slot): a core stage, then a
      // decoupler that lets the payload go once the core has burnt out. The
      // Payload 2.5 m by 4 m (its defaults), rated for 3 t.
      const b = new Builder('Kerbal X');
      const core = b.add('probe');
      const tank = b.add('bigTank', core);
      const main = b.add('swivel', tank);
      const sep = b.add('bigDecoupler', core);
      const payload = b.add('NovaPayload', sep);
      b.craft.arrange([[main], [sep]]);
      b.craft.setPartShape(payload, { mass_kg: 3000 });
      return b.craft;
    }

    case 'lander': {
      // A payload craft: its one Payload Adapter under its engine, 2.5 m,
      // where a launcher's 2.5 m decoupler takes it.
      const b = new Builder('Mun Lander II');
      const core = b.add('pod3');
      const tank = b.add('tank', core);
      const engine = b.add('terrier', tank);
      const adapter = b.add('NovaPayloadAdapter', engine);
      b.craft.setPartShape(adapter, { diameter_m: 2.5 });
      b.craft.parts[tank - 1].tanks = MockCraft.engineLoadout(b.craft.parts[tank - 1].tankVolume, b.craft.parts[engine - 1]);
      b.craft.stageByDefault();
      return b.craft;
    }

    default:
      return undefined;
  }
}
