// Nova's typeface, bundled. The game may be offline, so nothing is
// fetched: the two B612 weights are inlined into the bundle as data URLs
// (about 46 kB of base64, shared by every scene entry) and registered
// through the FontFace API. A constructed stylesheet cannot carry
// @font-face with a relative URL that survives Dragonglass's URL space,
// and a data URL sidesteps the question.
//
// B612 was commissioned by Airbus for cockpit displays: tabular figures
// by default, open counters, and letterforms drawn to stay distinct at
// small sizes on a screen. Licence: SIL OFL 1.1 (fonts/OFL.txt).

import regular from './fonts/B612-Regular.woff2?inline';
import bold from './fonts/B612-Bold.woff2?inline';

let loaded = false;

export function loadNovaFonts(): void {
  if (loaded || typeof FontFace === 'undefined') return;
  loaded = true;
  for (const [src, weight] of [[regular, '400'], [bold, '700']] as const) {
    const face = new FontFace('B612', `url(${src}) format('woff2')`, { weight, style: 'normal' });
    document.fonts.add(face);
    face.load().catch((err) => console.warn('[nova] font failed to load:', err));
  }
}
