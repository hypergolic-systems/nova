# Nova UI design

Status: **proposal, partly implemented** (2026-12-10, branch `ui-design`). Nothing here has been seen in the game; it was built and judged in a browser over drawn backdrops (§12).

This document describes how the Nova UI looks, how it is organised, and why. The code is in `ui/apps/nova/src/`: tokens in `theme/`, primitives in `ui/`, the flight HUD in `components/flight/`, and the data shapes the HUD draws in `design/`.

Screenshots are in [`docs/ui-design/before`](ui-design/before) and [`docs/ui-design/after`](ui-design/after). The same file name in both is the same scene.

## 1. What was wrong

Measured on the UI as found (`before/`):

- **Colour meant nothing in particular.** Mint green was the brand colour, the "open section" colour, the glow, and "OK". Amber was "consuming power", which is normal operation, as well as "low". Each resource had its own hue, so a full hydrazine tank was magenta and a draining one was amber. A glance could not tell decoration from a problem. (`before/crop-rack.png`)
- **Too small to read.** 17 different font sizes from 5.5 px to 22 px; more than half of all text rules were under 11 px. Ten different letter-spacings, most on upper-case labels. (`before/flight-pad.png`)
- **No answer to "am I OK?"** The rack was a stack of sections, each a list of parts. Nothing summarised the vessel. Nothing said when anything would run out, though the simulation knows exactly.
- **No other vessels.** The UI knew about the active vessel only. A mod built for background multi-mission play had nowhere to show a second mission.
- **Screen taken and not used.** A 48 px bar across the whole top edge held three readouts. The rack was a full-height slab whatever it contained; in the editor it was almost entirely empty. (`before/editor.png`)
- **Fonts fetched from Google at run time.** Offline, the UI fell back to a system face.
- **Scenes disagreed.** The main menu badge was neon orange with three endless glow animations; the editor header had its own layout; R&D had its own chips.
- No UI scale: at 4K everything was half the size. (`before/flight-4k.png`)

What was good, and kept: the rack as a place (right edge, resizable, collapsible), accordion sections with a summary in the header, `Chip` as a single control primitive with a pending state, the presentational split in the Tanks panel (a view fed a model by an adapter), and the science instrument drawings.

## 2. Principles

1. **Dark cockpit.** When nothing is wrong, nothing is coloured. A healthy vessel is white text on dark panels and the eye passes over it. This is the convention of airliner flight decks, and it is what makes a single amber tile visible from the corner of the eye. (`after/flight-calm-pad.png`)
2. **Colour is status.** Red: act now. Amber: act soon. Green: something the player switched on is running. Cyan: the player can act on this, or has selected it. Magenta: the player planned this. White: a measurement. There is no brand colour and no per-resource colour.
3. **Time is a first-class quantity.** Every stored quantity shows when it reaches its limit, in the same column. Every warning says when. The simulation computes these exactly, which no other KSP interface can, so they get the best position on every surface: the right-hand edge.
4. **One answer per level of attention.** A glance: seven tiles. A look: what happens next and when. A read: sections, each with a one-line answer while closed. A study: open a section, open a group, see the individual tank.
5. **Groups by default, exceptions by name.** Thirty-eight batteries are one row. A scrubber that has failed is named.
6. **Opaque where there is text, absent where there is none.** The page cannot blur what is behind it (§10), so panels are 92% opaque and sized to their content. The UI gives the screen back by being small, not by being see-through.
7. **The lamp is the state; the button is the action.** They are never the same element. A button is labelled with what a click does.
8. **Nothing animates forever.**

## 3. Flight

```
┌──────────────────────────────────────────────────────────────────────────────────────────┐
│[UT clock│warp│MET│Fleet 14 ▲1 ■3]        [▲ vessel  what  when │Show│Acknowledge│+4]     │
│┌ Fleet ──────── 1m 10m 1h 1d 10d ┐                                   ┌ rack ───────────┐ │
││▲ Dres Surveyor 2    ─▲────────── │                                   │ KSS Meridian     │ │
││  4m 07s Battery empty            │                                   │ orbit            │ │
││■ KSS Meridian       ■──○─◇■─○──  │                                   │ PWR PRP THM LSS… │ │
││  …                               │          the game                 │ ─■──○─◇■──○───── │ │
││› 5 quiet vessels                 │                                   │ ■ now  …         │ │
│└─────────────────────────────────┘                                   │ ■ 2h   …         │ │
│                                                                       │ ▸ Power  +6.2 kW │ │
│ [stages][navball]   (Dragonglass)                                     │ ▸ Propellant …   │ │
└──────────────────────────────────────────────────────────────────────────────────────────┘
```

**Top left: time.** Universal time, warp, mission clock of the vessel being flown, and the fleet button with counts of vessels in warning and caution. As wide as its content. Warp lights magenta while engaged: it is a state the player set and must not forget.

**Top centre: the annunciator.** Absent unless a warning or caution somewhere in the fleet is unacknowledged. It names the vessel, what happens and when. "Show" brings that vessel into the rack; "Acknowledge" removes the entry from the annunciator only. A new entry blinks three times and holds.

**Left: the fleet panel** (§7). Closed by default.

**Right: the rack**, for one vessel. Top to bottom:

- *Identity*: name, kind, situation, mission time, and orbit. Orbit is here and not in the top bar because it belongs to the vessel shown.
- *Tiles*: PWR, PRP, THM, LSS, COM, CRW, SCI, always in that order and those positions. A subsystem the vessel lacks keeps an empty slot. An unlit tile shows its usual figure (battery %, Δv, days of food). A tile in caution or warning fills amber or red and shows the time left instead.
- *Horizon* (§6) and the three most urgent notices.
- *Sections*, one per subsystem. Closed, a section shows a headline: its usual figure, or what is wrong and when. Open, every section has the same three parts in the same order: what is stored, who supplies and who demands, and loose facts.

The rack shows the vessel being flown unless another is picked from the fleet panel. A banner then says which vessel is being flown, with "Back" and "Fly this".

**Bottom left: navball, tapes and staging** are Dragonglass's instruments and are unchanged, apart from their accent now being the "engaged" green.

## 4. Editor, R&D, main menu

- **Editor.** The same rack, the same header (kind reads "Design"), the same section component. The tank editor keeps its layout; its type and colours follow the tokens. The split bar that shows how a tank is divided between two propellants keeps one hue per resource: it is a composition diagram, the one place where telling resources apart by colour is the point. (`after/editor.png`)
- **R&D.** Full screen, opaque. Body tree with completion on the left, detail on the right. Long-term study cells fill with brightness proportional to fidelity; the selected cell is ringed cyan. (`after/rnd.png`)
- **Main menu.** The Nova mark in the UI's face and white. One entrance animation, then still. (`after/mainmenu.png`)

## 5. Visual language

Tokens are in `theme/nova-tokens.css` as `--nv-*`. The file also re-points Dragonglass's tokens (`--fg`, `--accent`, `--bg-panel`, …) at them, which is how views written earlier follow the language without being rewritten.

**Colour**

| Token | Value | Meaning |
|---|---|---|
| `--nv-panel` | `rgb(13 15 18 / 0.92)` | Panel. Neutral, so it separates from both blue planet and black sky. |
| `--nv-fg`, `-2`, `-3` | `#f3f1ea`, `#b9bcc0`, `#8d9197` | Values; labels and units; inert text. All pass AA on the panel over a white backdrop. |
| `--nv-warning` | `#ff5a47` | Act now. |
| `--nv-caution` | `#ffb02e` | Act soon. |
| `--nv-on` | `#62e394` | Switched on by the player and running. |
| `--nv-select` | `#5ccaff` | Interactive, selected, or a line the player set (a reserve). |
| `--nv-plan` | `#e58bff` | Planned by the player: burns, dockings, warp. |

Status is also carried by shape (`ui/StatusMark`): triangle for warning, square for caution, ring for advisory, hollow diamond for a planned event.

Panel edge: a light hairline inside a dark one, so the edge holds against both bright cloud and black space. Radius 2 px. No shadows, no glows, no gradients.

**Type.** One family: B612, commissioned by Airbus for cockpit displays. Tabular figures by default, open counters, distinct `0 O`, `1 l I`. Two weights. It is bundled (inlined, about 46 kB) and nothing is fetched. Sentence case throughout; the three-letter tile codes are the one set of upper-case labels.

| Token | Size | Use |
|---|---|---|
| `--nv-t-micro` | 11 px | Units, captions, tile codes. The floor. |
| `--nv-t-body` | 12 px | Rows. |
| `--nv-t-title` | 13 px | Section titles, annunciator. |
| `--nv-t-name` | 16 px | Vessel name. |
| `--nv-t-clock` | 18 px | The UT clock. |

Weight carries hierarchy: bold for names, totals and times; regular for everything else.

**Space.** A 4 px grid (`--nv-s1`…`-s4`). Row pitch `--nv-row` is 22 px, or 18 px in compact density.

**Motion.** 110 ms for hover and chevrons, 180 ms for the rack sliding. A new warning blinks three times. Nothing else moves except marks drifting along the horizon as time passes.

**Numbers** (`ui/format.ts`). Three significant figures with SI prefixes. A true minus sign. Durations show two units at most and use the Kerbin calendar (6-hour day). Small rates pick per-second, per-hour or per-day to keep two or three digits.

## 6. Components

| Component | What it is |
|---|---|
| `ui/StatusMark` | The status glyph. |
| `ui/Gauge` | The level bar: white fill, quarter marks, optional cyan reserve line. Colour only when flagged. |
| `ui/StoreRow`, `StoreList` | A stored quantity: `code ×count │ gauge │ amount │ rate │ time left`. Same columns everywhere. A group opens to its members, worst first, eight at a time. A cyan tick before the time means "time to the reserve line". |
| `ui/UnitRow`, `FlowList` | A producer or consumer, or a group: lamp, name, count ("3 of 4" when some are not running), note, value, action button. Supply and demand totals are drawn as bars on one scale; demand above supply is hatched, not amber, because a battery may be covering it. |
| `ui/Facts` | Label and value pairs. |
| `ui/Button` | The one button: cyan outline, filled for a primary action, dashed while a command is pending. |
| `ui/StatusTiles` | The seven tiles. |
| `ui/Horizon` | The time strip (below). |
| `ui/NoticeList` | Mark, time, what happens, and what to do about it. |
| `common/AccordionSection` | A section: title, status mark, headline. |
| `SideRack` | The floating rack: content height, resizable, collapsible. |
| `vessel/VesselHeader` | Identity and orbit. Shared by flight and editor. |
| `common/Chip` | The earlier control primitive, still used by the older views; restyled. New code uses `Button`. |

**The horizon** is the one new instrument. It is a strip with a logarithmic time axis from ten seconds to a year, with a mark for every notice. The left third is the next ten minutes; "in forty seconds" and "in two hundred days" share one line. Marks drift left as their time approaches and a mark at the left edge is happening. It appears in the rack for one vessel and in the fleet panel as one row per vessel under a shared axis, where it becomes a timeline of the whole programme.

## 7. Many vessels

The fleet panel lists every vessel, most urgent first (`after/crop-fleet.png`).

- A vessel with a caution or warning has two lines: name and situation, then when and what.
- A vessel with only advisories or plans has one line and its marks on the strip.
- A vessel with nothing coming is folded into "N quiet vessels" at the bottom. A fleet with forty relays costs one row.
- Clicking a row shows that vessel in the rack. It does not switch to it. Controls in the rack work on whichever vessel is shown, because the server runs them all.

Severity belongs to the simulation, not the UI. A forecast carries the lead times at which it becomes a caution and a warning; the UI only compares them with the clock. A battery draining toward an eclipse exit that will save it is not a caution, and only the server knows that.

## 8. Scale

- **Small vessel.** A probe's rack is a short card with four live tiles and three empty slots (`after/flight-probe-warning.png`).
- **Large vessel.** The fixture station has 1,012 parts, 38 batteries, 24 arrays, 34 tanks, 9 crew. Closed, its rack is seven lines. Fully open it scrolls (`after/flight-station-all-open.png`).
- **Density.** Comfortable (22 px rows) or compact (18 px), a setting (`after/flight-station-compact.png`).
- **UI scale.** Proportional to viewport height by default (1080 is 1×), or a fixed number. Applied with CSS `zoom` on each Nova root, which scales layout and hit-testing together (`after/flight-1440p.png`, `after/flight-4k.png`; `after/flight-4k-scale-1.png` is 4K unscaled). Dragonglass's instruments do not scale yet (§11).

## 9. Data the design needs

`design/model.ts` is written as a proposal for these. None is served today.

| Need | Planned topic (topic-protocol §5.1) | Notes |
|---|---|---|
| Fleet list: name, kind, situation, body | `VESSELS` | Defined; needs kind and situation. |
| Per-vessel identity, orbit, launch UT | `VESSEL_SUMMARY`, `VESSEL_ORBIT` | Planned. |
| Stores as `Ramp`s, grouped by resource, with members | `VESSEL_TANKS` (exists), `VESSEL_POWER`, life support | The UI can group; a server-side aggregate would avoid sending 1,000 parts to show seven tiles. |
| Producers and consumers grouped by kind, with state and a note | `VESSEL_POWER`, `VESSEL_THERMAL`, … | The "why" (starved, saturated, no sun) must come from the solver. |
| **Notices**: conditions, forecasts with escalation lead times, planned events; for every vessel | **Not in the plan. New: `NOTICES` (world scope).** | The largest addition. Forecasts fall out of the solver's event queue. |
| Reserve levels per store | Player setting, server-stored | Open. |
| Commands addressed to any vessel | §8 of the protocol | Already vessel-addressed. |
| Switch vessel | A game-level command | Accepted in outline. |

## 10. Cost

The page is an offscreen Chromium composited into the game frame, with a transparent background.

- **No `backdrop-filter`.** It has no pixels to sample. No blur, no `filter`, no `mix-blend-mode`, no box-shadow blur anywhere in the new code. The old grain overlay is gone.
- **One timer at 4 Hz** advances simulation time for interpolated numbers. Nothing runs per frame. The timer idles while the page is hidden.
- **Gauges move by transform**, rounded so the DOM changes only when the bar would move a tenth of a pixel. Horizon marks are rounded to 0.2% of the strip, so a mark a day away updates every few minutes.
- **Closed sections are not mounted** in the summary rack. On the 1,012-part station the rack is about 160 elements with every section closed and about 580 with all seven open (measured); it does not grow with part count until a group is opened, and then by eight rows at a time.
- **Fonts**: 46 kB inlined once, no requests from Nova. Dragonglass's own stylesheet still imports two families from Google Fonts, and its instruments use one of them (§11).
- No animation runs indefinitely in the new code. The older views still contain about twenty endless pulses (§11).

Not measured: frame time in CEF. That needs the game.

## 11. What is done and what is not

**Implemented and running on fixture data** (browser, `just ui-dev`): tokens, bundled type, UI scale and density, all primitives in §6, top bar, annunciator, fleet panel, summary rack with tiles, horizon, notices and generic subsystem sections, remote-vessel inspection, controls with pending state.

**Implemented on real data paths**: the Tanks panel (both adapters) is rebuilt on `StoreList`. The rack frame, header, section component and top bar are used in the game path too. In the game today the player sees the new frame around the older section bodies (`after/flight-today-in-game-kerbin.png`), with no tiles, horizon, annunciator or fleet, because nothing serves that data.

**Brought into line mechanically, not redesigned**: Power, Thermal, Propulsion, System, Crew and Science section bodies, the tank editor, the part info popup, R&D. Type sizes, case, tracking, glows and decorative mint were normalised by script and spot-checked. Their row layouts are their own and do not use the shared columns. The right end state is for each to be replaced by a subsystem topic drawn with the §6 primitives, plus a bespoke instrument only where one earns its place (the reactor, the science instruments).

**Left alone**: Dragonglass's navball, tapes and staging stack. The science instrument drawings and the goo chamber. Positional-JSON topic decoders. `Chip`'s API.

**Known gaps**

- Dragonglass's instruments ignore the UI scale; both `zoom` and a transform misplace the WebGL navball. Their labels are 6–7 px at 1×.
- Dragonglass's `tokens.css` imports Azeret Mono and Unica One from Google Fonts and its instruments use Azeret Mono; offline they fall back.
- The modal and the editor's part popup do not follow the UI scale.
- About twenty endless animations remain in the older views.
- There is no settings surface for scale and density; they are read from `localStorage` and from `?scale=` / `?density=`.
- Sub-pixel hairlines at fractional scales (1.35× at 1440p) are untested in CEF.
- B612 lacks subscript digits, Δ and arrows; those glyphs come from a system fallback font. Seen working in desktop Chrome on Linux only.
- The R&D tech tree, staging setup in the editor, and a map-view presentation are not designed.

## 12. How this was judged

In headless Chrome at 1080p, 1440p and 4K, over four drawn backdrops: black space with a sunlit hull, the day side of a planet from orbit, a launch pad at noon (the hardest case for contrast), and a night ascent with an engine plume. `ui/tools/hud-shots/` holds the driver and the scenario list. The backdrops are SVG, not game frames.

Dev URLs (`just ui-dev`):

| URL | Shows |
|---|---|
| `/` | Station flown, things going wrong elsewhere. |
| `/?fixture=calm` | The same fleet with nothing wrong. |
| `/?fixture=probe` | A probe four minutes from a dead battery. Press Deploy. |
| `/?fixture=ascent` | A launcher mid-burn. |
| `/?fleet=1&show=pelican` | Fleet panel open, another vessel in the rack. |
| `/?warp=1000` | Time passing; cautions escalating. |
| `/?fixture=off` | What the game shows today. |
| `/?scene=editor`, `rnd`, `mainmenu` | The other scenes. |
| `&density=compact`, `&scale=1.5` | Settings. |

## 13. Decisions for the owner

1. **Calendar.** Durations use the Kerbin 6-hour day. Boil-off, which the server reports per 24 hours, is shown per hour to avoid the word "day". Pick one calendar for the simulation's reporting.
2. **Inspecting and commanding a vessel you are not flying.** The design assumes yes: it is what background play means. It needs commands to be accepted for any vessel, subject to comms.
3. **No resource colours.** Resources are told apart by code (LOX, LH₂), not hue, outside the editor's split bar.
4. **No brand colour.** The orange Nova mark on the main menu is now white.
5. **Who sets severity thresholds.** The design has the server attach lead times to each forecast. Defaults, and whether the player tunes them per vessel, are open.
6. **Acknowledge** hides a notice from the annunciator for the session only. Whether it should persist, or snooze, is open.
7. **Default UI scale** is proportional to screen height. The alternative is 1× everywhere with a manual setting.
8. **The rack is 400 px wide by default** (was 320), to fit level, amount, rate and time on one line.
9. **Tile set and order**: PWR, PRP, THM, LSS, COM, CRW, SCI. Fixed positions mean adding one later moves the others.
