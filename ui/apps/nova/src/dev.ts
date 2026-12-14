// Dev-only entry for `vite dev`. Mirrors what Dragonglass's hud shell
// does in production:
//
//   1. Pull in the runtime stylesheets the sidecar auto-links into
//      its synthesized shell (tokens.css + flight.css). flight.css
//      isn't in DG's runtime.css anymore (left when stock-UI was
//      removed in dragonglass@f1339cc1), but the dev server still
//      needs it for layout. Production lands it via flight.ts's
//      `adoptedStyleSheets` import.
//   2. Install a `NovaSimulatedKsp` fixture so the offline panels
//      have plausible data — UNLESS `?ws=ws://host:port` is in the
//      URL, in which case `getKsp` auto-bootstraps a real
//      `DragonglassTelemetry` against that endpoint (typically the
//      headless `Nova.Sim` binary in mod/Nova.Sim/).
//   3. Point the topic client at nova-server. By default that is the
//      mock topic server the dev server itself runs (same origin, path
//      /nova-topics; see packages/topic-client/mock). `?nova=ws://...`
//      names a real server instead; `?nova=off` leaves the client idle,
//      which shows the old-path fallback of every ported view.
//   4. Dynamic-import the per-scene entry that matches `?scene=...`
//      and mount its default export. Defaults to `flight`.

import '@dragonglass/instruments/theme/tokens.css';
import '@dragonglass/instruments/flight.css';
import { mount } from 'svelte';
import { setKsp } from '@dragonglass/telemetry/svelte';
import { getNovaClient } from '@nova/topic-client/svelte';
import { NovaSimulatedKsp } from './sim/nova-sim';
import type { FixtureName } from './design/fixtures';

const params = new URLSearchParams(location.search);
if (!params.has('ws')) {
  setKsp(new NovaSimulatedKsp());
}

const nova = params.get('nova');
if (nova !== 'off') {
  const wsScheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
  getNovaClient().connect(nova ?? `${wsScheme}//${location.host}/nova-topics`);
}

// Design fixtures: a fleet with summaries and notices, which nothing
// serves yet. On by default for the flight scene; `?fixture=off` shows
// what the game shows today (the mod's topics only).
//   ?fixture=station|probe|ascent|calm   which vessel is flown / fleet mood
//   ?scene=tracking                      the vessel view over a mock of the
//                                        stock tracking station (design/
//                                        sandbox); &stock=off for the view
//                                        layer alone. Hover the mock's rows
//                                        and icons for a glance; click one
//                                        for the full view.
//   ?fixture=off&craft=full              the mod's topics for a craft with
//                                        one of everything (sim/nova-sim)
//   ?scene=editor&craft=pelican          the Pelican lander in the editor
//     &fixture=programme|quiet|urgent|many|empty   which world
//   ?scene=mission-control               the parked full tracking station
//     &select=<vessel id>                its selected vessel
//   ?warp=50                             UT seconds per real second
//   ?t=600                               start this many seconds in
//   ?fleet=1                             fleet panel open
//   ?show=<vessel id>                    rack shows this vessel
const scene = params.get('scene') ?? 'flight';
const programme = scene === 'tracking' || scene === 'mission-control';
const fixture = params.get('fixture') ?? (programme ? 'programme' : 'station');
if ((scene === 'flight' || programme) && fixture !== 'off') {
  const [{ buildFixture }, { installWorld, selectVessel }] = await Promise.all([
    import('./design/fixtures'),
    import('./design/hud.svelte'),
  ]);
  installWorld(buildFixture(fixture as FixtureName), {
    rate: Number(params.get('warp')) || 1,
    advance: Number(params.get('t')) || 0,
    watchOpen: params.get('fleet') === '1',
  });
  const show = params.get('show') ?? params.get('select');
  if (show) selectVessel(show);
}

// What the mod's `NovaVesselPointer` topic would say, settable by hand
// (and by the screenshot driver) in scenes that have no stock mock: the
// flight map view.  __nova.setPointer({ selectedId: 'pelican' })
import('./design/pointer.svelte').then(({ setPointer }) => {
  (window as unknown as { __nova: unknown }).__nova = { setPointer };
});

// The editor's craft document is nova-server's. Against the mock server
// the page picks a fixture (packages/topic-client/mock/craft.ts):
//   ?scene=editor&doc=three-stage|two-stage|large|empty|probe|satellite|
//                     detached|undefined-part|unstaged|power|none
//     (`power` has one part of every rated electrical kind)
//     (`tanks` has one of each kind of tank, for the loadout editor)
//   &delay=3000     hold every command's answer, to see a pending control
//   &catalog=off    the server has not sent its catalogue yet
//   &files=none     no craft has been saved yet (the craft browser's empty state)
//   ?scene=staging&doc=...   the stack alone, design and live side by side
// Against a real server (`?nova=ws://...`) the document is whatever is
// open there; `just ui-dev-editor` opens one.
if ((scene === 'editor' || scene === 'staging') && !nova) {
  const delay = Number(params.get('delay')) || 0;
  await fetch(`/nova-mock/craft?name=${encodeURIComponent(params.get('doc') ?? 'three-stage')}`).catch(() => {});
  await fetch(`/nova-mock/delay?ms=${delay}`).catch(() => {});
  await fetch(`/nova-mock/catalog?serve=${params.get('catalog') === 'off' ? 0 : 1}`).catch(() => {});
  await fetch(`/nova-mock/files?set=${params.get('files') === 'none' ? 'none' : 'some'}`).catch(() => {});
}

// The flight vessel's power on the mock server (packages/topic-client/mock/
// power.ts), with `?fixture=off` (the flight rack on the server's path):
//   ?power=default|low|alert|fuelcell|shortage|night
// `default` plays the 90 s flight script; any other holds it.
if (scene === 'flight' && !nova && params.has('power')) {
  await fetch(`/nova-mock/power?name=${encodeURIComponent(params.get('power')!)}`).catch(() => {});
}

const loader: Record<string, () => Promise<{ default: any }>> = {
  flight: () => import('./flight'),
  editor: () => import('./editor'),
  rnd: () => import('./rnd'),
  tracking: () => import('./tracking'),
  // Parked, dev only: not a scene entry and not in the build.
  'mission-control': () => import('./components/mission-control/MissionControl.svelte'),
  mainmenu: () => import('./mainmenu'),
  // Dev only: the staging stack alone, design and live side by side.
  staging: async () => {
    await import('./init');
    return import('./design/sandbox/StagingSandbox.svelte');
  },
};
const target = document.getElementById('app') ?? document.body;
(loader[scene] ?? loader.flight)().then(({ default: Component }) => {
  mount(Component, { target });
});
// The tracking station is KSP's own UI with Nova's cards over it. In a
// browser a mock stands in for stock and for the mod's pointer topic.
if (scene === 'tracking' && params.get('stock') !== 'off') {
  import('./design/sandbox/StockTrackingMock.svelte').then(({ default: Mock }) => mount(Mock, { target }));
}
