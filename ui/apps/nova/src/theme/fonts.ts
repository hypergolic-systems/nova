// Nova's typefaces, bundled: IBM Plex Sans everywhere, IBM Plex Mono
// where a true cell grid is needed (--font-tab). Plex was designed for
// screen rendering at small sizes, has tabular figures, and its strokes
// survive the grayscale anti-aliasing CEF does on macOS, where thin mono
// faces blur.
//
// The game may be offline, so nothing is fetched: the latin subset of
// four weights of each family is inlined into the bundle as data URLs and
// registered through the FontFace API. A constructed stylesheet cannot
// carry @font-face with a relative URL that survives Dragonglass's URL
// space, and a data URL sidesteps the question. Glyphs outside latin
// (subscript digits, Δ, arrows) come from a system fallback font.
//
// Licence: SIL OFL 1.1 (fonts/OFL.txt). Files from @fontsource/ibm-plex-sans
// 5.3.1 and @fontsource/ibm-plex-mono 5.3.2.

import sans400 from './fonts/ibm-plex-sans-latin-400-normal.woff2?inline';
import sans500 from './fonts/ibm-plex-sans-latin-500-normal.woff2?inline';
import sans600 from './fonts/ibm-plex-sans-latin-600-normal.woff2?inline';
import sans700 from './fonts/ibm-plex-sans-latin-700-normal.woff2?inline';
import mono400 from './fonts/ibm-plex-mono-latin-400-normal.woff2?inline';
import mono500 from './fonts/ibm-plex-mono-latin-500-normal.woff2?inline';
import mono600 from './fonts/ibm-plex-mono-latin-600-normal.woff2?inline';
import mono700 from './fonts/ibm-plex-mono-latin-700-normal.woff2?inline';

const FACES = [
  ['IBM Plex Sans', sans400, '400'],
  ['IBM Plex Sans', sans500, '500'],
  ['IBM Plex Sans', sans600, '600'],
  ['IBM Plex Sans', sans700, '700'],
  ['IBM Plex Mono', mono400, '400'],
  ['IBM Plex Mono', mono500, '500'],
  ['IBM Plex Mono', mono600, '600'],
  ['IBM Plex Mono', mono700, '700'],
] as const;

let loaded = false;

export function loadNovaFonts(): void {
  if (loaded || typeof FontFace === 'undefined') return;
  loaded = true;
  for (const [family, src, weight] of FACES) {
    const face = new FontFace(family, `url(${src}) format('woff2')`, { weight, style: 'normal' });
    document.fonts.add(face);
    face.load().catch((err) => console.warn('[nova] font failed to load:', err));
  }
}
