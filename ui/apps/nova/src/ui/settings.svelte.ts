// UI scale and density. Both are player settings, kept in localStorage
// and applied as a CSS variable and a data attribute on <html>; nothing
// re-renders when they change.
//
// Scale defaults to "auto": proportional to viewport height with 1080
// as the design size, so the HUD covers the same fraction of a 1440p or
// 4K frame as it does at 1080p. `?scale=1.5` and `?density=compact`
// override for a page load (development and screenshots).

export type Density = 'comfortable' | 'compact';

const KEY = 'nova.ui.settings';

interface Stored {
  scale: number | 'auto';
  density: Density;
}

const stored: Stored = { scale: 'auto', density: 'comfortable' };

export const uiSettings = $state<Stored & { effectiveScale: number }>({
  scale: 'auto',
  density: 'comfortable',
  effectiveScale: 1,
});

function autoScale(): number {
  const s = window.innerHeight / 1080;
  return Math.max(1, Math.min(3, Math.round(s * 20) / 20));
}

function apply(): void {
  const scale = uiSettings.scale === 'auto' ? autoScale() : uiSettings.scale;
  uiSettings.effectiveScale = scale;
  const root = document.documentElement;
  root.style.setProperty('--nv-scale', String(scale));
  root.dataset.nvDensity = uiSettings.density;
}

let started = false;

export function applyUiSettings(): void {
  if (started) return;
  started = true;
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) Object.assign(stored, JSON.parse(raw));
  } catch {
    /* unreadable settings: keep defaults */
  }
  uiSettings.scale = stored.scale;
  uiSettings.density = stored.density;
  const q = new URLSearchParams(location.search);
  const qs = Number(q.get('scale'));
  if (qs > 0) uiSettings.scale = qs;
  const qd = q.get('density');
  if (qd === 'compact' || qd === 'comfortable') uiSettings.density = qd;
  apply();
  window.addEventListener('resize', apply);
}

export function setUiSettings(patch: Partial<Stored>): void {
  Object.assign(uiSettings, patch);
  apply();
  try {
    localStorage.setItem(KEY, JSON.stringify({ scale: uiSettings.scale, density: uiSettings.density }));
  } catch {
    /* storage unavailable */
  }
}
