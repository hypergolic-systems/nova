// Shared once-only init for every Nova scene entry. Module-cache
// semantics mean this file's top-level runs exactly once across all
// entries that import it — `flight.ts`, `editor.ts`, `rnd.ts` all
// pull it in, but the capabilities call lands once.
//
// Lives separately from any one entry so DG's per-scene dynamic-
// import can land any of them first — the entry that wins the race
// still triggers init via the import side-effect chain.

import { getKsp } from '@dragonglass/telemetry/svelte';
import {
  GameTopic,
  CAP_FLIGHT_UI,
  CAP_EDITOR_PAW,
  CAP_EDITOR_STAGING,
  CAP_EDITOR_TOOLBAR,
} from '@dragonglass/telemetry/core';
import novaTokensCss from './theme/nova-tokens.css?inline';
import novaOverridesCss from './theme/nova-overrides.css?inline';
import { loadNovaFonts } from './theme/fonts';
import { applyUiSettings } from './ui/settings.svelte';
import { connectNovaServer } from './server/connect';

// Typeface: bundled, registered through the FontFace API. No network.
loadNovaFonts();

// Adopt Nova's stylesheets after Dragonglass's runtime.css.
// document.adoptedStyleSheets resolves in array order, so appending
// here lets them win over DG's :root defaults without `!important`.
// nova-tokens.css defines the --nv-* tokens and primitives; it does not
// touch Dragonglass's tokens. nova-overrides.css is the theme: it
// re-declares Dragonglass's tokens (panels, foreground, fonts) and
// defines .nova-surface.
// Per-scene CSS (flight.ts, editor.ts) adopts on top of this.
const novaTokensSheet = new CSSStyleSheet();
novaTokensSheet.replaceSync(novaTokensCss);
const novaOverridesSheet = new CSSStyleSheet();
novaOverridesSheet.replaceSync(novaOverridesCss);
document.adoptedStyleSheets = [
  ...document.adoptedStyleSheets,
  novaTokensSheet,
  novaOverridesSheet,
];
applyUiSettings();

// Capabilities Nova owns:
//   flight/ui      — Nova draws navball, staging, tapes. Dragonglass no
//                    longer hides stock's flight chrome for it (its
//                    hiders were removed in dragonglass@62fd082); stock's
//                    flight stager is hidden by Nova.Client
//                    (Editor.HideStockStaging as the flight scene starts,
//                    Patches ShowHideStageStack), as in the editor.
//   editor/paw     — Nova replaces stock right-click PAW with a context
//                    menu. Stock PAW stays active in flight (no
//                    flight/paw declared).
//   editor/staging — Nova mounts its StagingStack in the editor. Stock's
//                    stager there is hidden by Nova.Client itself
//                    (Editor.HideStockStaging, Patches ShowHideStageStack),
//                    not by Dragonglass.
//   editor/toolbar — Nova draws its own Δv / mass / staging analysis;
//                    asks DG to hide ApplicationLauncher (Engineer's
//                    Report, Stock Δv, Alarm Clock, etc.) while in
//                    the editor so the affordances don't double up.
//                    (Stock's top toolbar, which Nova's EditorToolbar
//                    replaces, is hidden by Nova.Client: EditorActions.cs.)
const ksp = getKsp();
ksp.connect().then(() => {
  ksp.send(GameTopic, 'setCapabilities', [
    CAP_FLIGHT_UI,
    CAP_EDITOR_PAW,
    CAP_EDITOR_STAGING,
    CAP_EDITOR_TOOLBAR,
  ]);
});

// Second data source: nova-server's topic channel. Idle until an address
// is known (see server/connect.ts).
connectNovaServer();
