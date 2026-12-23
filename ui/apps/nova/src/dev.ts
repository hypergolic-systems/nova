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

const params = new URLSearchParams(location.search);
const simulated = params.has('ws') ? null : new NovaSimulatedKsp();
if (simulated) setKsp(simulated);

const nova = params.get('nova');
if (nova !== 'off') {
  const wsScheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
  getNovaClient().connect(nova ?? `${wsScheme}//${location.host}/nova-topics`);
}

const scene = params.get('scene') ?? 'flight';

// The flight rack on the mod's topics (sim/nova-sim):
//   ?craft=full                          a craft with one of everything
//   ?scene=editor&craft=pelican          the Pelican lander in the editor

// The editor's craft document is nova-server's. Against the mock server
// the page picks a fixture (packages/topic-client/mock/craft.ts):
//   ?scene=editor&doc=three-stage|two-stage|large|empty|probe|satellite|
//                     detached|undefined-part|unstaged|power|launcher|lander|none
//     (`power` has one part of every rated electrical kind)
//     (`tanks` has one of each kind of tank, for the loadout editor)
//   &delay=3000     hold every command's answer, to see a pending control
//   &catalog=off    the server has not sent its catalogue yet
//   &files=none     no craft has been saved yet (the craft browser's empty state)
//   &files=launch   the usual files, "Kerbal X" a launcher with a payload slot
//                   and "Mun Lander II" a payload craft for it (the Launch dialog)
// Against a real server (`?nova=ws://...`) the document is whatever is
// open there; `just ui-dev-editor` opens one.
// The parts browser at the left edge draws the mock's catalogue, with the
// placeholder for every picture (no KSP sends any). What KSP holds is set
// by hand: __novaHeld('tank') makes a click throw it away, __novaHeld(null)
// picks again.
if ((scene === 'editor' || scene === 'spacecenter') && !nova) {
  const delay = Number(params.get('delay')) || 0;
  await fetch(`/nova-mock/craft?name=${encodeURIComponent(params.get('doc') ?? 'three-stage')}`).catch(() => {});
  await fetch(`/nova-mock/delay?ms=${delay}`).catch(() => {});
  await fetch(`/nova-mock/catalog?serve=${params.get('catalog') === 'off' ? 0 : 1}`).catch(() => {});
  await fetch(`/nova-mock/files?set=${params.get('files') === 'none' ? 'none' : params.get('files') === 'launch' ? 'launch' : 'some'}`).catch(() => {});
}

// The flight vessel's power on the mock server (packages/topic-client/mock/
// power.ts):
//   ?power=default|low|alert|fuelcell|heat|shortage|night
// `default` plays the 90 s flight script; any other holds it.
if (scene === 'flight' && !nova && params.has('power')) {
  await fetch(`/nova-mock/power?name=${encodeURIComponent(params.get('power')!)}`).catch(() => {});
}

// The space centre: Nova draws only the Launch dialog, opened by a click
// on the launch pad. The browser has no pad: a button stands in for it
// (it bumps the NovaSpaceCentre counter, as the mod does), and so does
// __novaPadClick(). Use `&files=launch` for a launcher and a payload craft.
//   ?scene=spacecenter&files=launch
if (scene === 'spacecenter' && simulated) {
  const pad = (): void => simulated.padClick();
  (window as unknown as { __novaPadClick: () => void }).__novaPadClick = pad;
  const button = document.createElement('button');
  button.textContent = 'Click the launch pad';
  button.setAttribute('data-dev', 'pad');
  Object.assign(button.style, { position: 'fixed', left: '12px', bottom: '12px', zIndex: '1', font: '11px monospace' });
  button.onclick = pad;
  document.body.appendChild(button);
}

const loader: Record<string, () => Promise<{ default: any }>> = {
  spacecenter: () => import('./spacecenter'),
  flight: () => import('./flight'),
  editor: () => import('./editor'),
  rnd: () => import('./rnd'),
  tracking: () => import('./tracking'),
  mainmenu: () => import('./mainmenu'),
};
const target = document.getElementById('app') ?? document.body;
(loader[scene] ?? loader.flight)().then(({ default: Component }) => {
  mount(Component, { target });
});
