// @vitest-environment happy-dom
// The editor's previews against the real nova-server: each stage's delta-v
// and thrust-to-weight in the staging stack, and the power budget in the
// power section, for a craft the stand-in for KSP's editor has built
// (`nova-scripted-client --editor two-stage`: a probe core and an RTG on a
// hydrolox upper stage, over a kerolox booster). The view is mounted on the
// topic client and read as the player reads it; the figures it shows are
// compared with the server's own on a bare subscription to the document.

import { flushSync, mount, unmount } from 'svelte';
import { setNovaClient } from '@nova/topic-client/svelte';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { fmtDeltaV, fmtTwr } from '../staging/model';
import { until } from '../staging/test/driver';
import { serverAvailable, startEditor, type EditorSession } from '../staging/test/server';
import { fmtEta, fmtQty } from '../ui/format';
import EditorVesselHost from './test/EditorVesselHost.svelte';

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();
/** Words run together where the view sets them apart by layout alone. */
const squash = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, '');

describe.skipIf(!serverAvailable)('the editor\'s previews against the real nova-server', { timeout: 30_000 }, () => {
  let session: EditorSession;
  let target: HTMLElement;
  let app: ReturnType<typeof mount>;
  const q = (sel: string): HTMLElement[] => [...target.querySelectorAll<HTMLElement>(sel)];

  beforeAll(async () => {
    session = await startEditor('two-stage');
    setNovaClient(session.client);
    target = document.createElement('div');
    document.body.appendChild(target);
    app = mount(EditorVesselHost, { target });
    await until('the previews', () => q('[data-test=stage-dv]').length > 0 && clean(target.textContent).includes('Batteries alone'), 15_000);
  }, 30_000);

  afterAll(async () => {
    if (app) unmount(app);
    target?.remove();
    await session?.stop();
  });

  it('STAGE-29, STAGE-60: every stage that fires shows the server\'s delta-v, what is left from it, and its TWR, last to fire at the top', () => {
    flushSync();
    const doc = session.doc();
    const firing = doc.stages.filter((s) => s.parts.length > 0);
    expect(firing.length).toBe(3);
    // Drawn last to fire at the top: reverse the firing order.
    const shown = q('[data-test=stage-dv]').map((el) => squash(el.textContent));
    let left = 0;
    const want = [...firing].reverse().map((s) => {
      left += s.preview!.deltaV;
      const dv = fmtDeltaV(s.preview!.deltaV);
      return squash(`Δv ${dv}${dv === '—' ? '' : ' m/s'} total ${fmtDeltaV(left)} m/s TWR ${fmtTwr(s.preview!.twr)}`);
    });
    expect(shown).toEqual(want);
    // A booster that burns and an upper stage that burns; the decoupler's
    // stage burns nothing and reads a dash.
    expect(firing.filter((s) => s.preview!.deltaV > 0).length).toBe(2);
    expect(shown.some((t) => t.startsWith('Δv—total'))).toBe(true);
    // The craft's total, under the stack and in the section's headline.
    const total = fmtDeltaV(firing.reduce((a, s) => a + s.preview!.deltaV, 0));
    expect(squash(q('[data-test=craft-dv]')[0]?.textContent)).toBe(squash(`Δv in all ${total} m/s`));
    expect(squash(target.textContent)).toContain(squash(`3 stages Δv ${total} m/s`));
    expect(doc.previewProblem).toBe('');
  });

  it('POW-28, POW-60: the power section is the parts\' rated figures and the server\'s budget', () => {
    const doc = session.doc();
    const b = doc.powerBudget!;
    expect(b.generation).toBeGreaterThan(0);
    const text = squash(target.textContent);
    const w = (v: number): string => {
      const x = fmtQty(v, 'W');
      return `${x.text} ${x.unit}`;
    };
    // The headline: generation against consumption, and what is stored.
    expect(text).toContain(squash(`${w(b.generation)} against ${w(b.consumption)}`));
    // Supply and demand totals are the server's sums.
    const totals = q('.fl__total').map((el) => squash(el.textContent));
    expect(totals).toEqual([squash(w(b.generation)), squash(w(b.consumption))]);
    // Every part's rated figure is a row.
    const rated = doc.parts.flatMap((p) => p.ratedPower.map((r) => [p.title, Math.abs(r.watts)] as const));
    for (const [title, watts] of rated) {
      expect(q('.ur').map((el) => squash(el.textContent)).some((t) => t.startsWith(squash(title)) && t.endsWith(squash(w(watts))))).toBe(true);
    }
    // The budget in words.
    const net = fmtQty(Math.abs(b.generation - b.consumption), 'W');
    expect(text).toContain(squash(`${b.generation >= b.consumption ? 'Surplus' : 'Deficit'} at rated figures${net.text} ${net.unit}`));
    expect(text).toContain(squash(`Batteries alone carry the loads for${fmtEta(b.storage / b.consumption)}`));
  });

  it('STAGE-52: a craft that cannot be launched shows no delta-v, and says why', async () => {
    await session.editor('add someOtherModsPod 1');
    await until('the problem', () => q('[data-test=preview-problem]').length > 0);
    expect(session.doc().previewProblem).not.toBe('');
    expect(clean(q('[data-test=preview-problem]')[0].textContent)).toBe(`No Δv: ${session.doc().previewProblem}`);
    expect(q('[data-test=stage-dv]')).toEqual([]);
    expect(q('[data-test=craft-dv]')).toEqual([]);
  });
});
