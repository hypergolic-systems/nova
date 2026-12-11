// Screenshots of the Nova UI over game-like backdrops, for judging design
// changes. Drives a headless Chrome over the DevTools protocol.
//
//   1. just ui-dev -- --port 5273 --strictPort
//   2. google-chrome --headless=new --remote-debugging-port=9377 \
//        --user-data-dir=/tmp/nova-shots-profile \
//        --use-gl=angle --use-angle=swiftshader --enable-unsafe-swiftshader \
//        --hide-scrollbars about:blank
//      (SwiftShader, because the navball needs WebGL and a headless box
//      has no GPU.)
//   3. node ui/tools/hud-shots/shot.mjs ui/tools/hud-shots/scenarios.json <outDir> [nameRegex]
//
// The UI is transparent over the game, so a flat background misleads.
// Each scenario names a backdrop: `space`, `kerbin` (day side from orbit),
// `pad` (noon on the launch pad, the worst case for legibility), `plume`
// (night ascent), `map` (the tracking station's map view: a planet, orbit
// lines, vessel markers) or `grey`. They are drawn here as SVG, not taken
// from the game.
//
// scenario: { name, url, w, h, dpr, bg, ls: {localStorage key: value},
//             wait, eval: [js | ms to sleep | {mouse, x, y, held} | {key} ...],
//             clip, print }
// {mouse: 'pressed'|'moved'|'released', x, y} is real pointer input in
// page pixels (`held: true` on a move while the button is down);
// {key: 'ArrowUp'} is a real key press on whatever has focus.
// CDP_PORT overrides the DevTools port; NOWARM=1 skips the warm-up load.
import { createRequire } from 'node:module';
import { writeFileSync, readFileSync, mkdirSync } from 'node:fs';
const require = createRequire(new URL('../../package.json', import.meta.url));
const WebSocket = require('ws');
const PORT = Number(process.env.CDP_PORT ?? 9377);
const [scnFile, out] = process.argv.slice(2);
mkdirSync(out, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const scenarios = JSON.parse(readFileSync(scnFile, 'utf8'));
const only = process.argv[4] ? new RegExp(process.argv[4]) : null;

const svg = (s) => `url("data:image/svg+xml;utf8,${encodeURIComponent(s)}")`;
const stars = `<filter id='s'><feTurbulence type='fractalNoise' baseFrequency='0.9' numOctaves='1' seed='7'/><feColorMatrix values='0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  0 0 0 14 -10.6'/></filter><rect width='100%' height='100%' filter='url(#s)' opacity='0.9'/>`;
const clouds = (seed, op) => `<filter id='c${seed}' x='0' y='0' width='100%' height='100%'><feTurbulence type='fractalNoise' baseFrequency='0.006 0.012' numOctaves='5' seed='${seed}'/><feColorMatrix values='0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  1.9 0 0 0 -0.75'/></filter><rect width='100%' height='100%' filter='url(#c${seed})' opacity='${op}'/>`;
const BG = {
  // Deep space: black, stars, a sunlit vessel hull in the middle.
  space: svg(`<svg xmlns='http://www.w3.org/2000/svg' width='1920' height='1080' preserveAspectRatio='xMidYMid slice' viewBox='0 0 1920 1080'><rect width='100%' height='100%' fill='#020308'/>${stars}<g transform='translate(960 520) rotate(-18)'><rect x='-60' y='-210' width='120' height='420' rx='14' fill='#d9d9d2'/><rect x='-60' y='-210' width='50' height='420' rx='14' fill='#f6f6ee'/><rect x='-60' y='40' width='120' height='26' fill='#30343a'/><path d='M-60 -210 L0 -300 L60 -210Z' fill='#c9c9c2'/><rect x='-330' y='-40' width='260' height='70' fill='#1d3f8f'/><rect x='70' y='-40' width='260' height='70' fill='#2450b0'/><path d='M-40 210 L-64 290 L64 290 L40 210Z' fill='#55585e'/></g></svg>`),
  // Low orbit over the day side: the planet fills the lower two thirds.
  kerbin: svg(`<svg xmlns='http://www.w3.org/2000/svg' width='1920' height='1080' viewBox='0 0 1920 1080' preserveAspectRatio='xMidYMid slice'><defs><radialGradient id='p' cx='50%' cy='260%' r='250%'><stop offset='0.86' stop-color='#1f5fa8'/><stop offset='0.955' stop-color='#3f8fd6'/><stop offset='0.975' stop-color='#9fd0ff'/><stop offset='0.985' stop-color='#5a9be8' stop-opacity='0.5'/><stop offset='1' stop-color='#020308' stop-opacity='0'/></radialGradient><clipPath id='k'><ellipse cx='960' cy='2800' rx='2700' ry='2640'/></clipPath></defs><rect width='100%' height='100%' fill='#020308'/><rect width='100%' height='100%' fill='url(#p)'/><g clip-path='url(#k)'><path d='M200 700 Q500 520 900 640 T1500 560 L1700 900 L300 1000Z' fill='#4f8a3a' opacity='0.85'/><path d='M1200 380 Q1500 300 1800 420 L1900 640 L1300 600Z' fill='#7d9a4a' opacity='0.8'/>${clouds(3, 0.95)}</g></svg>`),
  // Launch pad at noon: bright sky, haze, grass. The worst case for a dark-on-glass UI.
  pad: svg(`<svg xmlns='http://www.w3.org/2000/svg' width='1920' height='1080' viewBox='0 0 1920 1080' preserveAspectRatio='xMidYMid slice'><defs><linearGradient id='sky' x1='0' y1='0' x2='0' y2='1'><stop offset='0' stop-color='#4f97e6'/><stop offset='0.55' stop-color='#a9d2f7'/><stop offset='0.66' stop-color='#e6f1fb'/><stop offset='0.665' stop-color='#6f9a45'/><stop offset='1' stop-color='#4d7a2c'/></linearGradient></defs><rect width='100%' height='100%' fill='url(#sky)'/>${clouds(11, 0.9)}<rect y='716' width='100%' height='364' fill='#5d8a37' opacity='0.92'/><rect x='700' y='740' width='520' height='60' fill='#9a9a94'/><rect x='930' y='180' width='60' height='560' fill='#f4f4ef'/><rect x='930' y='180' width='22' height='560' fill='#ffffff'/><path d='M930 180 L960 110 L990 180Z' fill='#e8e8e2'/><rect x='905' y='560' width='24' height='180' fill='#e9e9e4'/><rect x='991' y='560' width='24' height='180' fill='#dcdcd6'/><rect x='1040' y='150' width='16' height='590' fill='#b5443a'/></svg>`),
  // Ascent at night with the engine plume blowing out the middle of the frame.
  plume: svg(`<svg xmlns='http://www.w3.org/2000/svg' width='1920' height='1080' viewBox='0 0 1920 1080' preserveAspectRatio='xMidYMid slice'><defs><radialGradient id='f' cx='50%' cy='72%' r='46%'><stop offset='0' stop-color='#ffffff'/><stop offset='0.18' stop-color='#fff3c0'/><stop offset='0.42' stop-color='#ffab3a'/><stop offset='0.7' stop-color='#b3400f' stop-opacity='0.75'/><stop offset='1' stop-color='#1a0d12' stop-opacity='0'/></radialGradient><linearGradient id='n' x1='0' y1='0' x2='0' y2='1'><stop offset='0' stop-color='#05070f'/><stop offset='1' stop-color='#1b2338'/></linearGradient></defs><rect width='100%' height='100%' fill='url(#n)'/>${stars}<rect width='100%' height='100%' fill='url(#f)'/><rect x='925' y='210' width='70' height='420' fill='#e9e9e2'/><path d='M925 210 L960 130 L995 210Z' fill='#d2d2cc'/></svg>`),
  // The tracking station's map: black sky, a planet between the panels,
  // orbit lines in the game's blues and greys, a moon, vessel markers.
  map: svg(`<svg xmlns='http://www.w3.org/2000/svg' width='1920' height='1080' viewBox='0 0 1920 1080' preserveAspectRatio='xMidYMid slice'><defs><radialGradient id='pl' cx='38%' cy='34%' r='75%'><stop offset='0' stop-color='#6fb0ee'/><stop offset='0.45' stop-color='#2f6fbd'/><stop offset='0.8' stop-color='#12305e'/><stop offset='1' stop-color='#050b18'/></radialGradient><radialGradient id='at' cx='50%' cy='50%' r='50%'><stop offset='0.86' stop-color='#5aa0ff' stop-opacity='0'/><stop offset='0.93' stop-color='#5aa0ff' stop-opacity='0.35'/><stop offset='1' stop-color='#5aa0ff' stop-opacity='0'/></radialGradient><radialGradient id='mn' cx='36%' cy='32%' r='80%'><stop offset='0' stop-color='#b9b9b4'/><stop offset='0.7' stop-color='#5e5e5c'/><stop offset='1' stop-color='#161617'/></radialGradient><clipPath id='pc'><circle cx='1060' cy='470' r='118'/></clipPath></defs><rect width='100%' height='100%' fill='#010205'/>${stars}<g fill='none' stroke-width='1.6'><ellipse cx='1060' cy='470' rx='168' ry='64' stroke='#3fb6c9' transform='rotate(-14 1060 470)'/><ellipse cx='1060' cy='470' rx='196' ry='92' stroke='#8a8f98' transform='rotate(21 1060 470)' opacity='0.8'/><ellipse cx='1060' cy='470' rx='430' ry='168' stroke='#8a8f98' transform='rotate(-9 1060 470)' opacity='0.75'/><ellipse cx='1085' cy='462' rx='640' ry='250' stroke='#c2c7cf' transform='rotate(-11 1085 462)' opacity='0.7'/><ellipse cx='1040' cy='480' rx='890' ry='372' stroke='#6f7684' transform='rotate(-13 1040 480)' opacity='0.6'/><path d='M1228 452 C1420 300 1700 220 1960 150' stroke='#d08a3a' stroke-dasharray='7 6'/></g><circle cx='1060' cy='470' r='136' fill='url(#at)'/><circle cx='1060' cy='470' r='118' fill='url(#pl)'/><g clip-path='url(#pc)' opacity='0.8'><path d='M980 420 q40 -34 92 -10 t70 46 q-30 40 -84 30 t-78 -66z' fill='#4c8a3c'/><path d='M1090 520 q34 -12 60 12 q-8 34 -44 36 q-30 -14 -16 -48z' fill='#6d9645'/><path d='M962 500 q22 -8 36 14 q-12 22 -32 16z' fill='#4c8a3c'/></g><circle cx='1688' cy='330' r='22' fill='url(#mn)'/><g fill='#d9dde3'><path d='M1224 446 l7 7 -7 7 -7 -7z'/><path d='M902 498 l7 7 -7 7 -7 -7z'/><path d='M1466 566 l7 7 -7 7 -7 -7z'/><path d='M662 404 l7 7 -7 7 -7 -7z'/><path d='M1150 548 l6 6 -6 6 -6 -6z'/><path d='M1716 318 l6 6 -6 6 -6 -6z'/></g><path d='M1224 440 l10 13 -10 13 -10 -13z' fill='none' stroke='#5ccaff' stroke-width='1.6'/></svg>`),
  // Flat mid grey, for judging raw panel tint.
  grey: 'linear-gradient(#7c8088,#7c8088)',
};

let seq = 0; const waiting = new Map(); let logs = [];
async function open() {
  const target = await (await fetch(`http://127.0.0.1:${PORT}/json/new?about:blank`, { method: 'PUT' })).json();
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => ws.on('open', r));
  ws.on('message', (d) => {
    const m = JSON.parse(d);
    if (m.id && waiting.has(m.id)) { waiting.get(m.id)(m); waiting.delete(m.id); }
    if (m.method === 'Runtime.exceptionThrown') logs.push('EXC ' + (m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text).slice(0, 300));
    if (m.method === 'Runtime.consoleAPICalled' && ['error'].includes(m.params.type)) logs.push('err ' + m.params.args.map((a) => a.value ?? a.description).join(' ').slice(0, 300));
  });
  const cdp = (method, params = {}) => new Promise((res) => { const id = ++seq; waiting.set(id, res); ws.send(JSON.stringify({ id, method, params })); });
  return { target, ws, cdp };
}

// Warm-up: the first load after source edits makes Vite recompile and can
// reload the page mid-capture.
if (!process.env.NOWARM) {
  const { target, ws, cdp } = await open();
  await cdp('Page.enable');
  await cdp('Page.navigate', { url: scenarios[0].url });
  await sleep(6000);
  await fetch(`http://127.0.0.1:${PORT}/json/close/${target.id}`);
  ws.close();
}

for (const s of scenarios) {
  if (only && !only.test(s.name)) continue;
  logs = [];
  const { target, ws, cdp } = await open();
  const evaluate = async (expr) => (await cdp('Runtime.evaluate', { expression: expr, awaitPromise: true, returnByValue: true })).result?.result?.value;
  await cdp('Runtime.enable'); await cdp('Page.enable');
  // The browser's own cache outlives a dev-server restart and serves stale modules.
  await cdp('Network.enable'); await cdp('Network.setCacheDisabled', { cacheDisabled: true });
  const w = s.w ?? 1920, h = s.h ?? 1080;
  await cdp('Emulation.setDeviceMetricsOverride', { width: w, height: h, deviceScaleFactor: s.dpr ?? 1, mobile: false });
  await cdp('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });
  const boot = [`try{localStorage.clear();}catch{}`];
  for (const [k, v] of Object.entries(s.ls ?? {})) boot.push(`localStorage.setItem(${JSON.stringify(k)}, ${JSON.stringify(typeof v === 'string' ? v : JSON.stringify(v))});`);
  const bg = BG[s.bg ?? 'space'];
  boot.push(`addEventListener('DOMContentLoaded',()=>{const st=document.createElement('style');st.textContent=${JSON.stringify(`html,body{background:${bg} center/cover no-repeat fixed !important;}`)};document.head.appendChild(st);});`);
  await cdp('Page.addScriptToEvaluateOnNewDocument', { source: boot.join('\n') });
  await cdp('Page.navigate', { url: s.url });
  await sleep(s.wait ?? 5000);
  for (const e of s.eval ?? []) {
    if (typeof e === 'number') await sleep(e);
    else if (e.mouse) {
      // Real pointer input (not a scripted DOM event): pointer capture,
      // hover and hit-testing behave as they do under a hand.
      await cdp('Input.dispatchMouseEvent', { type: `mouse${e.mouse[0].toUpperCase()}${e.mouse.slice(1)}`, x: e.x, y: e.y, button: e.mouse === 'moved' && !e.held ? 'none' : 'left', buttons: e.mouse === 'released' || (e.mouse === 'moved' && !e.held) ? 0 : 1, clickCount: 1 });
    } else if (e.key) {
      for (const type of ['keyDown', 'keyUp']) await cdp('Input.dispatchKeyEvent', { type, key: e.key, code: e.code ?? e.key, windowsVirtualKeyCode: e.vk ?? 0 });
    } else { const r = await evaluate(e); if (s.print) console.log(s.name, '=>', JSON.stringify(r)); }
  }
  const r = await Promise.race([cdp('Page.captureScreenshot', { format: 'png', ...(s.clip ? { clip: { ...s.clip, scale: s.clipScale ?? 1 } } : {}) }), sleep(20000).then(() => null)]);
  if (r?.result?.data) writeFileSync(`${out}/${s.name}.png`, Buffer.from(r.result.data, 'base64'));
  else logs.push('SCREENSHOT TIMED OUT');
  const uniq = [...new Set(logs)];
  console.log(s.name, uniq.length ? uniq.slice(0, 6) : 'ok');
  await fetch(`http://127.0.0.1:${PORT}/json/close/${target.id}`);
  ws.close();
}
