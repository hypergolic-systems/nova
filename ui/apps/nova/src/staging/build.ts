// CraftDoc -> the rows of the staging stack. Pure.
//
// A stage's parts are drawn as groups: the members of one symmetry group
// that share the stage are one row ("×4") and move as one. Members the
// player has sent to different stages are separate rows there, each
// saying how many of the group it holds.

import { feedStageName, type CraftDoc, type LivePart, type LiveStagingDoc, type CraftStatus, type DocPart, type FeedStage, type StageDrop, type StageGroup, type StagePartKind, type StageRow } from './model';

export interface BuiltStaging {
  stages: StageRow[];
  unstaged: StageGroup[];
  partCount: number;
  stageableCount: number;
  /** Every stage's delta-v together; undefined with no preview. */
  deltaV?: number;
}

function kindOf(p: DocPart): StagePartKind {
  return p.engine && p.decoupler ? 'engine-decoupler' : p.decoupler ? 'decoupler' : p.solidMotor ? 'solid-motor' : 'engine';
}

/** Parts of one stage (or of none), in their order, as groups. */
function groupsOf(ids: readonly number[], byId: ReadonlyMap<number, DocPart>): StageGroup[] {
  const here = new Set(ids);
  const done = new Set<number>();
  const out: StageGroup[] = [];
  for (const id of ids) {
    const p = byId.get(id);
    if (!p || done.has(id)) continue;
    // Symmetry is information from the editor; trust it only as far as
    // it is consistent: same definition, same kind, same stage.
    const kind = kindOf(p);
    const mates = p.symmetry.filter((m) => {
      const o = byId.get(m);
      return m !== id && here.has(m) && !done.has(m) && !!o && o.name === p.name && kindOf(o) === kind;
    });
    const parts = [id, ...mates].sort((a, b) => ids.indexOf(a) - ids.indexOf(b));
    for (const m of parts) done.add(m);
    out.push({
      key: `g${Math.min(...parts)}`,
      kind,
      title: p.title,
      parts,
      of: p.symmetry.length + 1,
    });
  }
  return out;
}

/** What is left from each stage's ignition: its own and every later
 *  stage's delta-v, as the old stack's running total (STAGE-60). Sets
 *  `deltaVFromHere`; returns the craft's total, or undefined with no
 *  figures. */
function runningTotals(stages: StageRow[], previewProblem: string): number | undefined {
  const previewed = stages.every((s) => s.preview) && stages.length > 0 && !previewProblem;
  if (!previewed) return undefined;
  let left = 0;
  for (let i = stages.length - 1; i >= 0; i--) {
    left += stages[i].preview!.deltaV;
    stages[i].deltaVFromHere = left;
  }
  return left;
}

export function buildStaging(doc: CraftDoc): BuiltStaging {
  const byId = new Map(doc.parts.map((p) => [p.id, p]));
  const feeds = feedStages(doc);
  const stages: StageRow[] = doc.stages.map((s, index) => {
    const groups = groupsOf(s.parts, byId);
    return { id: s.id, index, groups, partCount: groups.reduce((n, g) => n + g.parts.length, 0), looseParts: s.looseParts, drops: dropsOf(doc, index + 1, feeds), preview: s.preview };
  });
  const deltaV = runningTotals(stages, doc.previewProblem);
  const unstaged = groupsOf(doc.parts.filter((p) => p.stageable && p.stage === 0).map((p) => p.id), byId);
  return {
    deltaV,
    stages,
    unstaged,
    partCount: doc.parts.length,
    stageableCount: doc.parts.filter((p) => p.stageable).length,
  };
}

/**
 * A vessel's stages still to fire, as the live stack draws them (STAGE-40):
 * `stages[0]` fires next. The wire carries no symmetry for a vessel, so
 * every part is a row of its own; a part the structure does not name yet
 * is left out rather than shown by id.
 */
export function buildLiveStaging(live: LiveStagingDoc, parts: ReadonlyMap<number, LivePart>): BuiltStaging {
  const kind = (p: LivePart): StagePartKind =>
    p.engine && p.decoupler ? 'engine-decoupler' : p.decoupler ? 'decoupler' : p.engine ? (p.solidMotor ? 'solid-motor' : 'engine') : 'other';
  const stages: StageRow[] = live.stages.map((s, index) => {
    const groups: StageGroup[] = [];
    for (const id of s.parts) {
      const p = parts.get(id);
      if (p) groups.push({ key: `p${id}`, kind: kind(p), title: p.title, parts: [id], of: 1 });
    }
    return { id: s.id, index, groups, partCount: groups.length, looseParts: 0, drops: [], preview: s.preview };
  });
  const deltaV = runningTotals(stages, live.previewProblem);
  const partCount = stages.reduce((n, s) => n + s.partCount, 0);
  return { deltaV, stages, unstaged: [], partCount, stageableCount: partCount };
}

/**
 * The craft's stages for propellant (STAGE-16): one per staging event that
 * drops parts, and one for what is never dropped, in the order they drain
 * (STAGE-23): what is dropped first drains first, what stays drains last.
 */
export function feedStages(doc: CraftDoc): FeedStage[] {
  // The server counts only stages that hold a part of the craft.
  const fired = doc.stages.filter((s) => s.parts.length > 0);
  const droppedAt = (n: number): number => {
    const s = n >= 0 ? fired[fired.length - 1 - n] : undefined;
    return s ? doc.stages.indexOf(s) + 1 : 0;
  };
  const out = new Map<number, FeedStage>();
  for (const p of doc.parts) {
    let f = out.get(p.leavesWith);
    if (!f) out.set(p.leavesWith, (f = { number: p.leavesWith, droppedAt: droppedAt(p.leavesWith), engines: [], tanks: 0 }));
    if (p.tankVolume > 0) f.tanks += 1;
    if (p.engine && !p.solidMotor && p.propellants.length > 0) {
      const e = f.engines.find((x) => x.title === p.title);
      if (e) e.count += 1;
      else f.engines.push({ title: p.title, count: 1 });
    }
  }
  const order = (f: FeedStage): number => (f.droppedAt > 0 ? f.droppedAt : Number.MAX_SAFE_INTEGER);
  return [...out.values()].sort((a, b) => order(a) - order(b));
}

/** The tanks the stage at `ordinal` (1 fires first) drops, with what
 *  else each kind of them feeds. */
function dropsOf(doc: CraftDoc, ordinal: number, feeds: FeedStage[]): StageDrop[] {
  const here = feeds.find((f) => f.droppedAt === ordinal);
  if (!here) return [];
  const out: (StageDrop & { key: string })[] = [];
  for (const p of doc.parts) {
    if (p.tankVolume <= 0 || p.leavesWith !== here.number) continue;
    const marked = feeds.filter((f) => f.number !== here.number && p.tankFeeds.includes(f.number)).map(feedStageName);
    const key = `${p.title}|${marked.join('|')}`;
    const d = out.find((x) => x.key === key);
    if (d) d.count += 1;
    else out.push({ key, title: p.title, count: 1, feeds: marked });
  }
  return out.map(({ key: _key, ...d }) => d);
}

/** A group as single parts: what the player sees after asking to move one
 *  member of a symmetry group by itself. */
export function splitGroup(g: StageGroup): StageGroup[] {
  return g.parts.map((id) => ({ ...g, key: `p${id}`, parts: [id] }));
}

/** The server's reason as a sentence. */
function sentence(text: string): string {
  const t = text.trim();
  if (!t) return '';
  const cased = t[0].toUpperCase() + t.slice(1);
  return /[.!?]$/.test(cased) ? cased : cased + '.';
}

export function craftStatus(doc: CraftDoc): CraftStatus {
  const empty = doc.parts.length === 0;
  return {
    launchable: doc.launchable,
    problem: doc.launchable ? '' : sentence(doc.problem) || 'The server gave no reason.',
    looseParts: doc.looseParts,
    empty,
  };
}
