// @vitest-environment happy-dom
// The power section on the old mod's per-part topics: what the old view drew
// from them, row by row, in flight and in the editor. The snapshot was taken
// from the old PowerView before its mapping moved out into powerFromLegacy
// so it holds the move to drawing exactly what it drew.

import { flushSync, mount, unmount } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import PowerViewLegacy from './PowerViewLegacy.svelte';

// Dragonglass's transport is not under test: the view sends part commands
// and lights parts up through it.
vi.mock('@dragonglass/telemetry/svelte', () => ({
  getKsp: () => ({ send: () => {} }),
  useStageOps: () => ({ setHighlightParts: () => {} }),
}));
import { LEGACY_PARTS } from './test/legacy-fixture';

const clean = (s: string | null | undefined): string => (s ?? '').replace(/\s+/g, ' ').trim();

/** The section as lines: each group's head, each row, each gauge's level. */
function render(mode: 'flight' | 'editor'): string[] {
  const target = document.createElement('div');
  document.body.appendChild(target);
  const app = mount(PowerViewLegacy, { target, props: { parts: () => ({ current: LEGACY_PARTS }), mode } });
  flushSync();
  const lines = [...target.querySelectorAll('.sh__head, li, .sg')].map((el) =>
    el.classList.contains('sg')
      ? `gauge ${Number(el.getAttribute('aria-valuenow')).toFixed(3)}`
      : `${el.tagName === 'LI' ? '- ' : '# '}${clean(el.textContent)}${el.classList.contains('pwr__row--closed') ? ' [closed]' : ''}`,
  );
  unmount(app);
  target.remove();
  return lines;
}

describe('the power section from the old mod\'s topics', () => {
  it('draws every kind of row as the old view did, in flight', () => {
    expect(render('flight')).toMatchSnapshot();
  });

  it('draws the rated figures as the old view did, in the editor', () => {
    expect(render('editor')).toMatchSnapshot();
  });
});
