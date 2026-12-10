# Nova UI design

Status: **proposal, partly implemented** (2026-12-10, branch `ui-design`). Nothing here has been seen in the game; it was built and judged in a browser over drawn backdrops (§12). §14 (the vessel card over the stock tracking station) is the current tracking-station scope; §15 is a parked alternative.

This document describes how the Nova UI looks, how it is organised, and why. The code is in `ui/apps/nova/src/`: tokens in `theme/`, primitives in `ui/`, the flight HUD in `components/flight/`, and the data shapes the HUD draws in `design/`.

Screenshots are in [`docs/ui-design/before`](ui-design/before) and [`docs/ui-design/after`](ui-design/after). The same file name in both is the same scene. The tracking station's (§14, §15) are in [`docs/ui-design/tracking`](ui-design/tracking).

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
| `ui/Horizon` | The time strip (below). `merge` draws many vessels' marks on one strip with a bounded number of elements; `stopUt` draws where warp will stop. |
| `ui/NoticeList` | Mark, time, what happens, and what to do about it. Optionally a remark and controls at the end of each line. |
| `common/AccordionSection` | A section: title, status mark, headline. |
| `SideRack` | The floating rack: content height, resizable, collapsible. |
| `vessel/VesselHeader` | Identity and orbit. Shared by flight and editor. |
| `vessel/VesselCard`, `VesselCardLayer` | One vessel at a glance, and the layer that shows it for whatever the player points at in KSP's own UI (§14). |
| `fleet/FleetList` | The fleet on a shared time axis: rows, optional groups, quiet vessels folded. The flight panel uses it flat; the parked tracking station (§15) uses it grouped. |
| `ui/TextField`, `ui/Segmented`, `ui/Refusal` | A text input, a one-of-few choice, and the line that reports a refused command. Used only by the parked tracking station so far. |
| `common/Chip` | The earlier control primitive, still used by the older views; restyled. New code uses `Button`. |

**The horizon** is the one new instrument. It is a strip with a logarithmic time axis from ten seconds to a year, with a mark for every notice. The left third is the next ten minutes; "in forty seconds" and "in two hundred days" share one line. Marks drift left as their time approaches and a mark at the left edge is happening. It appears in the rack for one vessel and in the fleet panel as one row per vessel under a shared axis, where it becomes a timeline of the whole programme.

## 7. Many vessels

The fleet panel lists every vessel, most urgent first (`after/crop-fleet.png`). Rows, order and folding come from `design/fleet.ts` and are drawn by `fleet/FleetList`, so every place that lists the fleet agrees about what is urgent.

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
- The R&D tech tree and staging setup in the editor are not designed. The map view has the vessel card (§14) and nothing else.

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
| `/?scene=tracking` | The vessel card over a mock of the stock tracking station. Hover and click its rows and icons. `&fixture=quiet`, `urgent`, `many`, `empty`. |
| `/?scene=mission-control` | The parked full tracking station (§15). `&select=<vessel id>`, same fixtures. |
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

## 14. Tracking station: the vessel card

Status: **implemented on fixtures, in a browser, over a drawn mock of the stock UI.** Not seen in the game. The mod does not publish the topic it depends on yet.

### 14.1 Scope

The tracking station stays KSP's own: its vessel list, its map, its Fly, Recover and Terminate buttons, its warp controls, showing Nova's vessels. Nova adds one thing over it, the card for the vessel the player points at. A full replacement was designed and partly built first; it is parked (§15).

### 14.2 The rule for anything near the map

**Nova never tracks a moving 3D position.** The page is rendered in another process and composited into the frame, so anything pinned to a vessel icon trails the camera by a frame or more when the player pans or zooms. The game draws everything that lives in 3D: planets, orbit lines, icons and the labels on them. Nova's panels sit at fixed screen positions. The only link between the two is *which vessel* is hovered or selected. No leader lines, no markers on the map, no per-frame positions on the wire.

### 14.3 What the card is for

The stock list says a vessel's name, type and mission time. The stock map says where it is. Neither says whether it is all right, or what happens to it next. The card answers those two questions in the third of a second the pointer rests on a vessel while sweeping across twenty.

```
┌──────────────────────────────────────────────┐
│ Pelican                        Lander, 2 crew │  who
│ Landed on the Mun                             │  where (orbit: 248 × 252 km  i 0.4°)
│ PWR  PRP  THM  LSS  COM  CRW  SCI             │  is it OK: the rack's seven tiles,
│ 88%  5h        64d  64%   2                   │  same places, same rule for lighting
│ |─────────────■──○──────────────              │  what happens next: its horizon strip
│ ■  5h 29m  LH₂ below return reserve           │  the three most urgent notices
│ ○   2d 2h  Lunar night begins                 │
│ LH₂  ▮▮▮▯  2.02 kL  −19.8 L/h  ❘5h 29m        │  what is running out: four stores,
│ EC   ▮▮▮▮   528 kJ  +12.0 W    full 1h        │  time left at the right edge
│ 1 more store                                  │
└──────────────────────────────────────────────┘
```

It is the rack's first screenful at the size of a glance, built from the rack's primitives (`StatusTiles`, `Horizon`, `NoticeList`, `StoreList`) with the tile and store logic shared (`design/summary.ts`). A healthy vessel is a card with no colour in it; one amber tile is visible before anything is read (`tracking/card-calm.png`, `card-warning.png`, `card-station.png`).

- **Stores.** Four at most: those a caution or warning points at, then those running out soonest, then the emptiest. A store that is filling or full comes last. The rest are a count ("6 more stores"); the station's thirteen cost one line.
- **Notices.** Three, most urgent first, then a count.
- **Nothing coming:** one grey line, "Nothing scheduled, nothing running out."
- 360 px wide. Height follows content: about 110 px for a quiet relay, about 320 px for the station.
- It takes no pointer input. Every click belongs to the stock UI under and around it, and nothing in it is cyan.

### 14.4 Where it goes

Placed once, when the hover starts, by a pure function (`design/place.ts`, tested), and then still.

- **Hovering a list row:** to the right of the stock list, its top on the row's top. Sweeping down the list moves the card only vertically, in row steps, beside the row being read (`card-list-row.png`, `card-list-row-bottom.png`).
- **Hovering a map icon:** beside where the pointer was when the hover started: right, else left, else below, else above, else a diagonal. If the icon then drifts (warp, camera), the card does not follow it.
- **Never over** the thing hovered (the anchor includes stock's own caption label beside the icon), never over a stock widget, always fully on screen (`card-edge-*.png`). Stock's widgets are not hard-coded: the mod reports their rectangles (`keepOut`), because their size depends on stock's UI scale.
- **The selected vessel** has the same card, marked with the selection bar, in a fixed slot on the right edge clear of stock's widgets (`card-pinned-and-hover.png`). Pointing at another vessel shows its card beside the pinned one, which is how two vessels are compared. Pointing at the selected vessel adds nothing.

Timing: the first card appears after the pointer has rested 70 ms, so crossing an icon on the way elsewhere shows nothing. Once a card is up, moving to another vessel swaps it at once. Leaving holds it 120 ms so the gap between two rows does not blink. No fades: the only motion is the card being there or not.

### 14.5 One component, two scenes

`VesselCardLayer` is mounted by the tracking-station entry (`tracking.ts`, where it is the whole of Nova's UI) and by the flight HUD, for hovering another vessel in map view. It renders nothing until the mod reports a hover or a selection.

### 14.6 What it needs

**From the mod, through Dragonglass.** `src/design/model.ts`, at the end, is the contract.

- One line in `NovaUiOverrideAddon`: `topic.SetOverride("TRACKSTATION", "@nova/tracking")`.
- A topic `NovaVesselPointer`, wire `[hovered, selected, keepOut]`:
  - `hovered`: `[vessel, source, x, y, w, h]` or `null`. `vessel` is the server's uint32 id. `source` is 0 for a map icon (`MapNode` hover) or 1 for a list row (`TrackingStationWidget.OnMouseEnter`). The rectangle is captured **once, when the hover starts**: the icon with its caption, or the row. `[cursorX, cursorY, 0, 0]` is accepted.
  - `selected`: uint32 (`SpaceTracking.SelectedVessel`), 0 for none. No position.
  - `keepOut`: `[x, y, w, h][]`, the stock widgets on screen (the list panel, `FlyButton` / `DeleteButton` / `RecoverButton` / `TrackButton`, the clock and warp widget, `LeaveBtn`, the application launcher, the KnowledgeBase tabs and panel).
  - Units: CSS pixels of the page, origin top-left.
  - Sent on change only: a hover starts, moves to another vessel or ends; the selection changes; the widgets move. Never per frame.
- Published in `TRACKSTATION` and in `FLIGHT` while the map is open.

**From Dragonglass:** nothing new. No stock UI is hidden, so no capability is declared. To confirm in the game: that a page element with `pointer-events: none` passes clicks through to KSP.

**From nova-server:**

| Need | Topic | State |
|---|---|---|
| Name, kind, situation, body, crew | `VESSELS` entry (`VesselEntry`) | Has id, name, fault. Needs the rest. |
| Notices for the vessel | `NOTICES` (`Notice`) | Not in the schema. |
| Tiles and stores | `VESSEL_SUMMARY` (`VesselSummary`), subscribed for the hovered or selected vessel only | Planned. |
| Orbit line | `VESSEL_ORBIT` (`OrbitSummary`) | Planned. |

Against today's server (`design/server-world.svelte.ts` mirrors `CLOCK`, `SESSION`, `VESSELS`) the card shows a name and, for a vessel whose resource simulation has stopped, that warning. Nothing else is served.

### 14.7 Cost

Nothing is mounted while nothing is hovered or selected. A card is about 90 elements. Placement runs when a hover starts and when the card's size changes; nothing runs per frame and no position arrives per frame. The card's numbers follow the 4 Hz clock like the rest of the UI. No animation.

### 14.8 Not verified

- Stock's actual layout. The mock's list, buttons, clock and tabs are from memory at UI scale 1. The design does not depend on them, since the mod sends the rectangles, but the screenshots do.
- Whether `MapNode` hover and the list's `OnMouseEnter` are convenient to observe from the mod, and whether stock's caption rect is available at hover start.
- Click-through in CEF. Sub-pixel edges at 1.35× (1440p).
- The server-latency case: the card reserves the tile row while a summary is on its way, but no topic exists to exercise it.

### 14.9 Decisions for the owner

1. **A pinned card for the selected vessel** is included. It fell out of the same component, and gives comparison. Remove it by not sending `selected`.
2. **Where the pinned card docks:** right edge, below the launcher, sliding down to clear stock's tabs. A fixed slot the owner prefers is a one-line change.
3. **Four stores, three notices.** More makes the card a panel; fewer hides a second problem.
4. **No actions on the card.** Alarms, reserves and renaming would need the card to take clicks, which collides with stock's own clicks on the same vessel. They belong to §15 or to the flight rack.
5. **70 ms before the first card.** Zero feels more immediate and flickers when crossing the map.

## 15. Future direction: a Nova tracking station (parked)

Status: **designed, built on fixtures, parked** (2026-12-10). The owner's decision is hover cards first, and to expand later if needed. The code is kept runnable and out of the shipped bundle: `components/mission-control/`, `?scene=mission-control` in `just ui-dev`. Screenshots: [`tracking/full/`](ui-design/tracking/full). It was not polished further once parked.

### 15.1 The idea

The tracking station as mission control for the programme, with three panels answering one question each, and the game's map between them untouched (`full/programme.png`, `full/selected.png`).

- **Left, where is everything.** The flight HUD's fleet panel with the folds undone: the same `FleetList`, grouped by body (home system first, moons under planets, fixed order), by mission, or flat by urgency. Search matches name, kind, situation, body and mission, all words required ("relay duna"). Scope: needs action, scheduled, all. Debris is left out unless asked for.
- **Bottom, when does it happen.** The programme's horizon: every notice of every vessel on the one log axis, with a magenta line where warp will stop. Under it, the list of what warp stops for, in the order it will stop. Warp to next stop, warp to any entry, pause, manual rate.
- **Right, what is this one doing.** The flight rack for the selected vessel, plus Fly, Rename, Recover, Terminate, each pending until answered and showing the server's words if refused (`full/refused.png`, `full/rename-pending.png`).

### 15.2 Scaling

Three levels of presence, the same in every group: a vessel with a caution or warning is named even while its group is closed; a vessel with something scheduled is shown while the group is open; a vessel with nothing coming is a count. A closed group keeps its place on the timeline, its strip carrying every mark of every vessel in it. 43 vessels fit one screen open; 217 vessels are 20 group lines and the 4 vessels that need action (`full/many.png`, `full/many-search.png`).

### 15.3 Time

"Needs attention" is defined once (`attentionUt` in `design/model.ts`, tested): a forecast escalating to warning always stops warp; escalating to caution, a planned event's lead time arriving, and advisories stop it according to three switches; an alarm the player set on any notice always does. The stop line on the strip makes the rule visible as a place in time before anything is pressed (`full/warp.png`, `full/warp-stopped.png`).

### 15.4 What it would take

Measured against §14, which needs one mod topic and three server topics.

| Piece | Server | Mod | Dragonglass | Can ship over stock? | Effort |
|---|---|---|---|---|---|
| Fleet list (grouped, searched) as a Nova panel | `VESSELS` fields as §14, `NOTICES`, a body catalogue | none | none, if it sits beside stock's list; a capability to hide stock's list if it replaces it | Yes, but two vessel lists on one screen is worse than either. Sensible only once stock's is hidden. | Small: built. |
| Selecting a vessel from Nova's list | none | an op: select and focus a vessel by id (`SpaceTracking.SetVessel`, `PlanetariumCamera.SetTarget`) | route the op | Yes | Small |
| Programme horizon and the stop list, read-only | `NOTICES` with lead times | none | none | **Yes. The cheapest large gain: a strip along the bottom, clear of stock's widgets, that shows what is coming across the fleet.** | Small: built. |
| Warp to next stop, warp to an entry | Stop rules and enforcement; `WARP` topic; commands | carry out the rate changes (KSP is the time master); stock's warp widget coexists and shows the rate | none | Yes: stock's widget keeps working beside it | Medium. The server owning warp limits is in the architecture (`WarpLimit`) and unbuilt. |
| Alarms on notices | store the flag; include it in the stop rule | none | none | Yes | Small, after the above |
| Rack for the selected vessel | `VESSEL_SUMMARY`, subsystem topics | none | none | Yes: it is the pinned card grown to full size | Small: the flight rack |
| Fly, Recover, Terminate, Rename from Nova | the commands; refusal reasons | scene change on Fly | none | Stock's buttons already do the first three. Only Rename, and refusal reasons, are new. | Small each |
| Replacing stock's widgets altogether | `RequestScene` from the UI | hide `SpaceTracking`'s canvas, keep the map and its input | a `tracking/ui` capability | No: this is the step that is all or nothing | Medium, and the only risky piece: stock's list also drives map filters and object types Nova does not model (asteroids, flags). |

**Per-frame positions.** Nothing in the parked design uses a projected position: selection is by id in both directions and nothing is drawn on the map. One idea in its notes did, status marks pinned to map icons, and it is dropped under §14.2. If warnings should be visible on the map itself, the game must draw them (the mod tinting or badging a `MapNode` from server state), not the page.

**Order that would make sense:** the vessel card (§14); then the read-only programme horizon over stock; then warp-to-next-stop, which is where background multi-mission play is most felt; then, only if stock's list has become the weak part, the replacement.
