# Nova UI design

Status: **proposal, partly implemented** (2026-12-10, branch `ui-design`). Nothing here has been seen in the game; it was built and judged in a browser over drawn backdrops (§12). The vessel view was reviewed state by state in a browser on 2026-12-10 (§16.8.1). §16 is the vessel view: the one component that shows a vessel in every scene. §14 is the current tracking-station scope; §15 is a parked alternative. §17 is the staging stack, §18 the tank loadout editor and §19 the craft bar and craft browser, all Nova's own, on nova-server's craft document (2026-12-11). §20 is the editor on that document alone (topic protocol 9, 2026-12-13), with what waits on the server; its screenshots are in [`specs/ui-design/editor9`](ui-design/editor9).

This document describes how the Nova UI looks, how it is organised, and why. The code is in `ui/apps/nova/src/`: tokens in `theme/`, primitives in `ui/`, the vessel view in `components/vessel/` with its model and adapters in `vessel/`, the rest of the flight HUD in `components/flight/`, and the shapes nova-server is being built to serve in `design/`.

Screenshots are in [`specs/ui-design/before`](ui-design/before) and [`specs/ui-design/after`](ui-design/after). The same file name in both is the same scene. The vessel view's (§16) are in [`specs/ui-design/vessel-view`](ui-design/vessel-view); the tracking station's (§14, §15) in [`specs/ui-design/tracking`](ui-design/tracking); the staging stack's (§17) in [`specs/ui-design/staging`](ui-design/staging); the tank loadout editor's (§18) in [`specs/ui-design/loadout`](ui-design/loadout); the craft bar's (§19) in [`specs/ui-design/craft`](ui-design/craft).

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

**Right: the rack**, which is the vessel view (§16) at full depth in a resizable, collapsible frame. It shows the vessel being flown unless another is picked from the fleet panel. A banner then says which vessel is being flown, with "Back" and "Fly this".

**Bottom left: navball, tapes and staging** are Dragonglass's instruments and are unchanged, apart from their accent now being the "engaged" green.

## 4. Editor, R&D, main menu

- **Editor.** The vessel view again, in its design mode (§16.5), fed by the craft being built. Its Staging section is Nova's staging stack (§17), from nova-server's craft document. The tank loadout editor (§18) is an instrument of its propulsion section, rebuilt on the same document. The bar that shows how a tank is divided keeps one hue per resource: it is a composition diagram, the one place where telling resources apart by colour is the point. (`after/editor.png`, `vessel-view/editor-design.png`)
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
| `ui/StoreRow`, `StoreList` | A stored quantity: `code ×count │ gauge │ amount │ rate │ time left`. Same columns everywhere. A group opens to its members, worst first, eight at a time. The rate and time captions appear only when some row has a rate. A cyan tick before the time means "time to the reserve line". A row may carry one line under it for something that belongs to the store (a tank's cooler: lamp, state, button). |
| `ui/UnitRow`, `FlowList` | A producer or consumer, or a group: lamp, name, count ("3 of 4" when some are not running), note, value, action button. Short of room, the note is cut before the name. Supply and demand totals are drawn as bars on one scale that start at the same place; the part of demand that supply does not cover is hatched, not amber, because a battery may be covering it. A flow with no unit (experiments, antennas) is rows with no figures and no total. |
| `ui/Facts` | Label and value pairs. |
| `ui/Button` | The one button: cyan outline, filled for a primary action, dashed while a command is pending. |
| `ui/StatusTiles` | The seven tiles. |
| `ui/Horizon` | The time strip (below). `merge` draws many vessels' marks on one strip with a bounded number of elements; `stopUt` draws where warp will stop. |
| `ui/NoticeList` | Mark, time, what happens, and what to do about it. Optionally a remark and controls at the end of each line. |
| `vessel/VesselView` | **The vessel view** (§16): one vessel, from a `VesselViewModel`, at a depth (`glance`, `summary`, `full`). Used by every scene. Draws no frame. |
| `vessel/VesselSection` | The inside of any subsystem section: stores, supply and demand, facts, instruments. |
| `vessel/VesselHeader` | Identity and orbit: the first three lines of the view at every depth. |
| `vessel/instruments/` | The few drawings that are not rows: the reactor (core temperature, a throttle the player drags), the science drawings, the goo chamber, and in the editor the tank loadout editor (§18) and the staging stack (§17). |
| `loadout/TankLoadout`, `TankEditor` | **The tank loadout editor** (§18): the craft's tanks, each opening to how its volume is divided. |
| `craft/CraftBar`, `CraftBrowser` | **The craft bar** (§19): undo and redo, new, open, save, and the list of saved crafts. |
| `staging/StagingStack` | **The staging stack** (§17): stages in firing order from a `StagingModel`, editable in the editor (`design`), read-only in flight (`live`). |
| `vessel/VesselViewLayer` | The view for what the player points at in KSP's own UI: a glance beside the thing hovered, and the selected vessel docked (§14). |
| `common/AccordionSection` | A section: title, status mark, headline. |
| `SideRack` | The frame for a docked full view: content height, resizable, collapsible. |
| `fleet/FleetList` | The fleet on a shared time axis: rows, optional groups, quiet vessels folded. The flight panel uses it flat; the parked tracking station (§15) uses it grouped. |
| `ui/TextField`, `ui/Segmented`, `ui/Refusal` | A text input, a one-of-few choice, and the line that reports a refused command. Used only by the parked tracking station so far. |
| ~~`common/Chip`~~ | Deleted with the older section bodies (§16.8). `Button` is the one button. |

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
- **Closed sections are not mounted.** On the 1,012-part station the vessel view is about 225 elements with every section closed and about 650 with all seven open (measured); it does not grow with part count until a group is opened, and then by eight rows at a time.
- **One set of subscriptions per vessel.** On the mod's topics the view holds one subscription per part and per topic kind, shared by every section. The section bodies it replaced each held their own (issue #19). On nova-server's topics the model is rebuilt only when a frame arrives; numbers move from the clock.
- **Fonts**: 46 kB inlined once, no requests from Nova. Dragonglass's own stylesheet still imports two families from Google Fonts, and its instruments use one of them (§11).
- No animation runs indefinitely in the new code. The goo chamber and the part popup, which were left alone, still contain endless pulses (§11). The tank loadout editor was rebuilt (§18) and has none.

Not measured: frame time in CEF. That needs the game.

## 11. What is done and what is not

**Implemented and running on fixture data** (browser, `just ui-dev`): tokens, bundled type, UI scale and density, all primitives in §6, top bar, annunciator, fleet panel, the vessel view at all three depths, remote-vessel inspection, controls with pending state.

**Implemented on real data paths**: the vessel view (§16). In the game today it is fed by the mod's topics: identity, tiles, key stores and every section (power, propulsion, thermal, comms, crew, science) with every control that existed, on the shared rows (`after/flight-today-in-game-kerbin.png`, `vessel-view/today-in-game-every-section.png`). There is no horizon, annunciator or fleet, because nothing serves forecasts or other vessels. The editor is the same view in design mode.

**Brought into line mechanically, not redesigned**: the part info popup, R&D. (The tank loadout editor was one of these; it is rebuilt, §18.) Type sizes, case, tracking, glows and decorative mint were normalised by script and spot-checked. Their row layouts are their own.

**Left alone**: Dragonglass's navball, tapes and staging stack. The science instrument drawings and the goo chamber, now instruments of the science section (the goo chamber still has its own upper-case labels and animation). Positional-JSON topic decoders.

**Known gaps**

- Dragonglass's instruments ignore the UI scale; both `zoom` and a transform misplace the WebGL navball. Their labels are 6–7 px at 1×.
- Dragonglass's `tokens.css` imports Azeret Mono and Unica One from Google Fonts and its instruments use Azeret Mono; offline they fall back.
- The modal and the editor's part popup do not follow the UI scale. (The tank loadout editor's own menu, which did not either, is gone: §18.)
- Endless animations remain in the goo chamber and the part popup.
- There is no settings surface for scale and density; they are read from `localStorage` and from `?scale=` / `?density=`.
- Sub-pixel hairlines at fractional scales (1.35× at 1440p) are untested in CEF.
- B612 lacks subscript digits, Δ and arrows; those glyphs come from a system fallback font. Seen working in desktop Chrome on Linux only.
- The R&D tech tree is not designed. Staging in the editor is §17; in flight the stack is still Dragonglass's (§17.8). The map view has the vessel view at a glance and in summary (§14) and nothing else.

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
| `/?fixture=off` | What the game shows today: the vessel view on the mod's topics (a small probe stack). |
| `/?fixture=off&craft=full&nova=off` | The same, for a craft with one of every kind of hardware. Its buttons work. |
| `/?scene=editor`, `rnd`, `mainmenu` | The other scenes. `&craft=pelican` puts the fixture fleet's Pelican in the editor. |
| `/?scene=editor&doc=three-stage` | The editor's craft document on the mock server: `two-stage`, `large` (15 stages, 85 parts that fire), `empty`, `probe`, `satellite`, `detached`, `undefined-part`, `unstaged`, `none`. `&delay=3000` holds every command's answer. `&nova=off`: no server. |
| `/?scene=editor&doc=amounts` | Starting amounts: tanks part full, a slice starting empty, a tank emptied by hand, a tank not loaded yet (§18.3). |
| `/?scene=editor&doc=boosters`, `fed` | A kerolox core on four boosters, lit together; `fed`: the boosters' tanks marked to feed the core (§18.3.1). |
| `/?scene=editor&doc=tanks` | One of each kind of tank, for the loadout editor (§18). `&catalog=off`: before the server's catalogue arrives. |
| `/?scene=staging&doc=…` | The staging stack alone, design and live side by side. |
| `/?fixture=off&power=default` | The flight rack on the server's path, its power from the mock server (§21): `default` (full, day, panels folded), `low` (caution), `alert`, `fuelcell` (the cell running), `shortage` (the test load shed), `night`. |
| `/?scene=editor&doc=power` | One part of every rated electrical kind, for the editor's power section (§21). In the browser `__novaPartInfo('<mock part key>')` opens a part's card as the part menu does. |
| `/?scene=tracking` | The vessel view over a mock of the stock tracking station. Hover its rows and icons for a glance; click one for the full view. `&fixture=quiet`, `urgent`, `many`, `empty`; `&fixture=off` for nova-server's topics (the mock server). |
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
8. **The vessel view is 400 px wide** (the rack was 320), to fit level, amount, rate and time on one line. The rack can be dragged wider; a card cannot.
9. **Tile set and order**: PWR, PRP, THM, LSS, COM, CRW, SCI. Fixed positions mean adding one later moves the others.

## 14. Tracking station: the vessel view over the stock UI

Status: **implemented on fixtures, in a browser, over a drawn mock of the stock UI.** Not seen in the game. The mod does not publish the topic it depends on yet.

### 14.1 Scope

The tracking station stays KSP's own: its vessel list, its map, its Fly, Recover and Terminate buttons, its warp controls, showing Nova's vessels. Nova adds one thing over it: the vessel view (§16), at a glance for the vessel the player points at and in full for the one selected. A full replacement was designed and partly built first; it is parked (§15).

### 14.2 The rule for anything near the map

**Nova never tracks a moving 3D position.** The page is rendered in another process and composited into the frame, so anything pinned to a vessel icon trails the camera by a frame or more when the player pans or zooms. The game draws everything that lives in 3D: planets, orbit lines, icons and the labels on them. Nova's panels sit at fixed screen positions. The only link between the two is *which vessel* is hovered or selected. No leader lines, no markers on the map, no per-frame positions on the wire.

### 14.3 What it is for

The stock list says a vessel's name, type and mission time. The stock map says where it is. Neither says whether it is all right, or what happens to it next. The glance answers those two questions in the third of a second the pointer rests on a vessel while sweeping across twenty (`vessel-view/tracking-1-hover-glance.png`). Selecting the vessel shows the same thing with everything under it: what each subsystem says, and each one opened to its stores, its equipment and its controls (`vessel-view/tracking-2-selected-summary.png`, `tracking-3-selected-full.png`). It is the view the player knows from flight, because it is the same component (§16).

- A glance is 400 px wide and as tall as its content: about 130 px for a quiet relay, about 370 px for the station. It takes no pointer input. Every click belongs to the stock UI under and around it, and nothing in it is cyan.
- The selected vessel's view takes the pointer: its sections open and its buttons work.

### 14.4 Where it goes

Placement is pure functions of rectangles (`design/place.ts`, tested).

- **Hovering a list row:** to the right of the stock list, its top on the row's top. Sweeping down the list moves the card only vertically, in row steps, beside the row being read (`tracking/card-list-row.png`, `card-list-row-bottom.png`).
- **Hovering a map icon:** beside where the pointer was when the hover started: right, else left, else below, else above, else a diagonal. If the icon then drifts (warp, camera), the card does not follow it.
- **An icon under a Nova panel that takes no pointer** (the summary docked in the flight map) can still be hovered. The card then goes beside that panel, not over it.
- **Never over** the thing hovered (the anchor includes stock's own caption label beside the icon), never over a stock widget, always fully on screen (`tracking/card-edge-*.png`). Stock's widgets are not hard-coded: the mod reports their rectangles (`keepOut`), because their size depends on stock's UI scale.
- **The selected vessel** docks in a fixed column on the right edge (`placeDockSlot`). The column depends on the screen and on stock's widgets only, never on the vessel, so the view does not move from one selection to the next; it grows down the column and scrolls inside it. Two columns are tried, flush with the edge and stepped left of a narrow widget on it (the KnowledgeBase tabs), and the one with the taller clear span is used. A stock panel opening in the column shortens it (`keepOut` changes) and the view stays clear.
- Pointing at another vessel shows its glance beside the docked view, which is how two vessels are compared (`vessel-view/tracking-4-selected-and-hover.png`). Pointing at the selected vessel adds nothing.

Timing: the first card appears after the pointer has rested 70 ms, so crossing an icon on the way elsewhere shows nothing. Once a card is up, moving to another vessel swaps it at once. Leaving holds it 120 ms so the gap between two rows does not blink. No fades: the only motion is the card being there or not.

### 14.5 One layer, two scenes

`VesselViewLayer` is mounted by the tracking-station entry (`tracking.ts`, where it is the whole of Nova's UI) and by the flight HUD, for the map view. It renders nothing until the mod reports a hover or a selection.

In flight the rack already holds a full view, so the vessel selected in the map docks at *summary* depth (headlines, no input, no chevrons) on the right edge under a short rack or beside a tall one, and "Show" in the fleet panel brings it into the rack (`vessel-view/flight-3-map-glance-and-summary.png`, `flight-4-map-rack-open.png`). A vessel the rack is already showing gets no card. Cards keep clear of everything Nova and Dragonglass already have on the flight screen: the rack, the time bar, the annunciator, the fleet panel, the staging stack and the navball (`flight-5-map-fleet-open.png`). Panels are 92% opaque, so one over another shows both.

### 14.6 What it needs

**From the mod, through Dragonglass.** `src/design/model.ts`, at the end, is the contract. It did not change when the views were unified.

- One line in `NovaUiOverrideAddon`: `topic.SetOverride("TRACKSTATION", "@nova/tracking")`.
- A topic `NovaVesselPointer`, wire `[hovered, selected, keepOut]`:
  - `hovered`: `[vessel, source, x, y, w, h]` or `null`. `vessel` is the server's uint32 id. `source` is 0 for a map icon (`MapNode` hover) or 1 for a list row (`TrackingStationWidget.OnMouseEnter`). The rectangle is captured **once, when the hover starts**: the icon with its caption, or the row. `[cursorX, cursorY, 0, 0]` is accepted.
  - `selected`: uint32 (`SpaceTracking.SelectedVessel`), 0 for none. No position.
  - `keepOut`: `[x, y, w, h][]`, the stock widgets on screen (the list panel, `FlyButton` / `DeleteButton` / `RecoverButton` / `TrackButton`, the clock and warp widget, `LeaveBtn`, the application launcher, the KnowledgeBase tabs and panel).
  - Units: CSS pixels of the page, origin top-left.
  - Sent on change only: a hover starts, moves to another vessel or ends; the selection changes; the widgets move. Never per frame.
- Published in `TRACKSTATION` and in `FLIGHT` while the map is open.

**From Dragonglass:** nothing new declared. No stock UI is hidden, so no capability is needed. But the docked view is now clicked, so the page must receive the pointer where the view is and pass it through to KSP everywhere else. To confirm in the game.

**From nova-server:**

| Need | Topic | State |
|---|---|---|
| Name, kind, situation, body, crew | `VESSELS` entry (`VesselEntry`) | Has id, name, fault. Needs the rest. |
| Notices for the vessel | `NOTICES` (`Notice`) | Not in the schema. |
| Tiles and stores at a glance | `VESSEL_SUMMARY` (`VesselSummary`), subscribed for the hovered vessel only | Planned. |
| Orbit line | `VESSEL_ORBIT` (`OrbitSummary`) | Planned. |
| The selected vessel's sections | Subsystem topics | `VESSEL_TANKS` and `VESSEL_POWER` exist and are drawn. Thermal, life support, comms, crew, science: planned. |

Against today's server a glance shows a name and, for a vessel whose resource simulation has stopped, that warning. The selected vessel also shows its tanks and power from the two subsystem topics, and one line naming the subsystems the server does not serve yet (`vessel-view/server-today-tracking.png`, against the mock server).

### 14.7 Cost

Nothing is mounted while nothing is hovered or selected. A glance is about 100 elements for a small vessel and 170 for the station. Placement runs when a hover starts and when a card's size changes; nothing runs per frame and no position arrives per frame. Numbers follow the 4 Hz clock like the rest of the UI. A hover costs no subscription beyond the fleet list; the selected vessel holds its subsystem topics while it is selected. No animation.

### 14.8 Not verified

- Stock's actual layout. The mock's list, buttons, clock and tabs are from memory at UI scale 1. The design does not depend on them, since the mod sends the rectangles, but the screenshots do.
- Whether `MapNode` hover and the list's `OnMouseEnter` are convenient to observe from the mod, and whether stock's caption rect is available at hover start.
- Pointer routing in CEF: that the docked view receives clicks and wheel, and that everything outside it reaches KSP. Sub-pixel edges at 1.35× (1440p).
- The server-latency case: the view reserves the tile row while a vessel's topics are on their way, but only the mock server has exercised it.

### 14.9 Decisions for the owner

1. **Selecting a vessel shows its full view**, with controls. It replaces the read-only pinned card. Remove it by not sending `selected`.
2. **Where it docks:** a column on the right edge, stepped left of the KnowledgeBase tabs when that gains height. At 1080p this covers a 400 px strip of the map from below the launcher to above the Fly button. The alternative is flush right under the tabs, which is a third shorter.
3. **Four stores, three notices** at a glance. More makes the card a panel; fewer hides a second problem.
4. **Controls in the tracking station.** The selected vessel's view takes clicks in its column. Stock's own clicks on the map do not reach what is under it. The earlier design kept every Nova surface here inert; this one does not.
5. **70 ms before the first card.** Zero feels more immediate and flickers when crossing the map.

## 15. Future direction: a Nova tracking station (parked)

Status: **designed, built on fixtures, parked** (2026-12-10). The owner's decision is hover cards first, and to expand later if needed. The code is kept runnable and out of the shipped bundle: `components/mission-control/`, `?scene=mission-control` in `just ui-dev`. Screenshots: [`tracking/full/`](ui-design/tracking/full). It was not polished further once parked.

### 15.1 The idea

The tracking station as mission control for the programme, with three panels answering one question each, and the game's map between them untouched (`full/programme.png`, `full/selected.png`).

- **Left, where is everything.** The flight HUD's fleet panel with the folds undone: the same `FleetList`, grouped by body (home system first, moons under planets, fixed order), by mission, or flat by urgency. Search matches name, kind, situation, body and mission, all words required ("relay duna"). Scope: needs action, scheduled, all. Debris is left out unless asked for.
- **Bottom, when does it happen.** The programme's horizon: every notice of every vessel on the one log axis, with a magenta line where warp will stop. Under it, the list of what warp stops for, in the order it will stop. Warp to next stop, warp to any entry, pause, manual rate.
- **Right, what is this one doing.** The vessel view (§16) for the selected vessel, in full, with two things this scene adds to it: Fly, Rename, Recover, Terminate under the identity lines, each pending until answered and showing the server's words if refused, and an alarm on each coming notice (`full/refused.png`, `full/rename-pending.png`).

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
| The selected vessel's view | `VESSEL_SUMMARY`, subsystem topics | none | none | Yes: §14 already ships it | Done: the vessel view |
| Fly, Recover, Terminate, Rename from Nova | the commands; refusal reasons | scene change on Fly | none | Stock's buttons already do the first three. Only Rename, and refusal reasons, are new. | Small each |
| Replacing stock's widgets altogether | `RequestScene` from the UI | hide `SpaceTracking`'s canvas, keep the map and its input | a `tracking/ui` capability | No: this is the step that is all or nothing | Medium, and the only risky piece: stock's list also drives map filters and object types Nova does not model (asteroids, flags). |

**Per-frame positions.** Nothing in the parked design uses a projected position: selection is by id in both directions and nothing is drawn on the map. One idea in its notes did, status marks pinned to map icons, and it is dropped under §14.2. If warnings should be visible on the map itself, the game must draw them (the mod tinting or badging a `MapNode` from server state), not the page.

**Order that would make sense:** the vessel view over stock (§14); then the read-only programme horizon over stock; then warp-to-next-stop, which is where background multi-mission play is most felt; then, only if stock's list has become the weak part, the replacement.

## 16. The vessel view

Status: **implemented** on the dev fixtures, on the mod's topics (what the game runs today) and on the topics nova-server serves. Judged in a browser (§12). Not seen in the game.

### 16.1 One view

Before this there were three presentations of a vessel: the flight rack on the mod's topics (`VesselPanel` and six section bodies, each with its own row layout), the redesigned rack on fixtures (`SummaryRack`), and the tracking station's card (`VesselCard`), plus the editor's own panel. They shared primitives and nothing else: three layouts, two data models.

Now there is one component, `components/vessel/VesselView`, drawn from one model, `VesselViewModel` (`src/vessel/view-model.ts`), at one of three depths. Every scene that shows a vessel shows it.

```
┌──────────────────────────────────────────────┐
│ Pelican                        Lander, 2 crew │ ┐
│ Landed on the Mun               T+ 40d 0:00:05│ │ who and where
│ Ap … Pe … T … i …        (when in orbit)      │ ┘
│ PWR  PRP  THM  LSS  COM  CRW  SCI             │   is it OK: seven tiles, fixed places
│ 88%  5h        64d  64%   2                   │
│ |─────────────■──○──────────────              │ ┐ what happens next:
│ ■  5h 29m  LH₂ below return reserve           │ │ horizon, three notices
│ ○   2d 2h  Lunar night begins                 │ ┘
│ LH₂  ▮▮▮▯  2.02 kL  −19.8 L/h  ❘5h 29m        │ ┐ what is running out:        glance
│ O₂   ▮▮▮▮  0.96 kL  −2.52 L/h   63d 2h        │ │ four stores, time left
│ 1 more store                                  │ ┘ at the right edge       ─────────
│ › Power                          +12.0 W  88% │ ┐
│ › Propulsion ■   LH₂ below return reserve 5h  │ │ what each subsystem says:
│ › Life support            2 crew  64d of food │ │ one headline each           summary
│ › Comms                KSC via Mun Relay  64% │ │
│ › Crew                          2 aboard of 2 │ ┘                         ─────────
│ ⌄ Power                          +12.0 W  88% │ ┐
│   EC   ▮▮▮▮  528 kJ  +12.0 W   full 1h        │ │ a section opened: stores,
│   Supply ▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬  42.0 W  │ │ supply and demand, facts,
│   ● Solar arrays ×2                  42.0 W   │ │ instruments, controls       full
│   Demand ▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬           30.0 W  │ │
│   ● Avionics                         30.0 W   │ ┘
└──────────────────────────────────────────────┘
```

Each depth is the one before it with more below. Nothing is rearranged on the way down, so what was read at a glance is still where it was after the vessel is selected, and the tracking station's selected vessel is the flight rack. `vessel-view/tracking-1-hover-glance.png`, `tracking-2-selected-summary.png`, `tracking-3-selected-full.png` and `flight-2-rack-full.png` are the same vessel.

### 16.2 The depths

| Depth | Adds | Pointer | Where |
|---|---|---|---|
| `glance` | Identity; tiles; horizon and the three most urgent notices; the four stores that matter most, then a count. | None. The game under it keeps every click, and nothing in it is cyan. | The card beside a vessel pointed at in the stock tracking station or the flight map view. |
| `summary` | One headline per subsystem: its usual figure, or what is wrong and when. | None. | A vessel selected in the flight map view, docked beside the rack. |
| `full` | Each subsystem opens to its body. A notice or a lit tile opens the section it is about. What to do about a caution or warning is written under it. | Yes. | The flight rack; the vessel selected in the tracking station; the editor; the parked mission control. |

A full view with every section closed is the summary with chevrons. Sections start closed, because the lines above them have already said what is running out; which are open is remembered per scene.

The key stores are chosen the same way everywhere (`design/summary.ts`): those a caution or warning points at, then those running out soonest, then the emptiest. A store where rising is the trouble (cabin CO₂, a temperature, a data store) ranks by how full it is.

The view draws no frame. Flight, the editor and mission control put it in `SideRack`; `VesselViewLayer` puts it in a card. The frame, the depth and two optional slots (a banner under the identity lines, an action at the end of each notice) are all a scene chooses.

### 16.3 The model

`VesselViewModel` is the vessel as `design/model.ts` already defined it for nova-server (`VesselSummary`: identity, orbit, and per subsystem its stores, flows and facts), unchanged, and beside it what a view needs that a server summary does not carry:

| Field | What |
|---|---|
| `vessel`, `notices`, `ut` | The vessel, its notices most urgent first, and the UT its ramps are sampled at. |
| `mode` | `live`, or `design` for a craft in the editor (§16.5). |
| `forecasts`, `loaded` | Whether an empty notice list means "nothing is coming" or "not known"; whether tiles are still on their way. |
| `extras[subsystem]` | The line under a store row (a tank's cooler, a data store's files), the instruments, and which parts each row stands for, so pointing at a row lights them in the scene. |
| `extraSections` | Sections that are not one of the seven (editor staging). |
| `unserved`, `unservedBy` | Subsystems the source cannot describe, named in one line so their absence is not read as "none". |
| `control(id, value?)`, `highlight(parts)` | How a button, a throttle and a hover reach whatever is behind the model. |

Adapters build it (`src/vessel/adapters`). No view knows which is in use.

| Adapter | Source | Used |
|---|---|---|
| `world` | A vessel of the fleet state (`design/hud`). On fixtures it passes the vessel through. On nova-server it has the name and fault from `VESSELS` and, for the one vessel shown in full, adds `server`. | Dev fixtures; the tracking station. |
| `server` | `VESSEL_TANKS`, `VESSEL_POWER`, `VESSEL_STRUCTURE` for one vessel. Ramps are passed through, so the model changes only when a frame arrives. | The tracking station's selected vessel; the tanks in flight when a server address is known. |
| `legacy` | The topics the KSP mod publishes through Dragonglass: per-part `NovaPart`, `NovaScience`, `NovaStorage`; per-vessel state, orbit, comms and crew. | Flight in the game today. Deleted subsystem by subsystem as the server serves them. |
| `editor` | nova-server's craft document alone (`editor.svelte.ts`, `editor-build.ts`): identity, propulsion (tanks at their starting amounts, engines at rated thrust and Isp, the craft's mass), staging, the craft bar. Power and comms are named unserved (§20). | The editor. |

`legacy-build.ts` and `server-build.ts` are pure functions, and `build.ts` holds what they share (batteries become one EC row, tanks one row per resource, identical units one group, the power headline is worded once). `adapters.test.ts` describes one craft to each in its own terms and requires the same rows, numbers, tiles, headlines and key stores wherever two sources overlap.

### 16.4 Sections

Every subsystem body is the same things in the same order (`VesselSection`): stores, supply and demand on one scale, facts, then instruments. The six bodies that had their own layouts were rebuilt as that:

| Section | Stores | Flows | Facts and instruments | Controls |
|---|---|---|---|---|
| Power | EC, opening to each battery | Supply: solar arrays, RTGs, fuel cells. Demand: avionics, ion engines, reaction wheels, cryocoolers, radiator pumps, lights, landing legs. | | Extend / Retract per array and for all; Start / Stop test load; cooler stage |
| Propulsion (was Propulsion and Tanks) | One row per propellant, opening to its tanks, a cooler line under a cooled tank | Thrust: chemical and nuclear engines. Ion engines. | Reactor instrument: core temperature against idle, operating and limit, and the throttle. Editor: the tank loadout editor. | Start / Shut down; Start reactor; throttle (drag); Reset trip; cooler stage |
| Thermal | Temperatures toward their limits (RTG, ion core, reactor core), with time to the limit where the rate is known | Rejection: radiators. Heat load: RTGs, ion engines, cryocoolers. | | Extend / Retract radiator; cooler stage |
| Comms (was System) | A probe's stored commands | Commands in and out. Antennas. | Link; and while there is one, link rate, slowest hop, signal to noise | Extend / Retract antenna |
| Crew | | | One line per kerbal: trait and part | |
| Science | Data storage, opening to each store with its file count | Experiments | The atmosphere and long-term-study drawings with what is covered; the goo chamber | Start / Stop experiment; View files; goo cover |

Life support has no data on the mod's path and is named as unserved on a crewed vessel. On fixtures it is a section like the others.

A cryocooler is three things, so it is in three places with one control: a line under its tank, an electrical load, a source of heat.

Controls keep the rule of §2: the lamp is the state, the button is the action. The mod's topics answer no command, so a button stays dashed until the state it asked for shows in the data, or four seconds pass. Every legacy control id names the state it asks for, which is how the view knows.

**What did not carry over to the shared rows**, and why:

- *Current against maximum on one line* (`0.50/1.20 kW`). A row has one value. The maximum is in the note (`of 1.20 kW`) when the unit is producing less than it could.
- *Per-row gauges that are not stores*: the fuel cell's reactant manifold, the reaction wheel's energy buffer, the RTG's decay. They are words in the note (`reactants 82%`, `buffer 71%`, `91% of new`). The mod sends a fraction and no capacity, so they cannot be store rows.
- *The reaction wheel's torque power and the sign of its buffer flow.* The row says `turning` and the buffer level.
- *The command ledger's chevron lanes* (magnitude as one to five arrows) and the raw link allocation shown beside the effective inflow. The flows are bars on one scale; the allocation is the capacity track behind the inflow bar.
- *The ion engine card*: paired EC and xenon satisfaction bars, and waste against rejected heat as a tile. Satisfaction is in the note; heat is in Thermal.
- *The reactor's coloured temperature zones.* The bar has marks at idle, operating and limit and no colour: a core past its limit is for the simulation to raise as a notice.
- *Signal bars* for the link. The tile and headline carry the percentage.
- *Trait letters* in tinted pills for crew. The trait is a word.
- *Part icons* on every row.
- *Per-resource colour* on cooler rows (§13, decision 3).

### 16.5 The editor is a mode

A craft being built has no rates, no forecasts and nothing to switch. That is `mode: 'design'` in the model, and the view differs in exactly these ways:

- The horizon and notices give way to one line: "Rated figures. Rates and forecasts begin at launch."
- Flows show rated figures (an array's rated output, a wheel's rated draw). Stores show what is loaded: batteries full, tanks as filled. Rate and time columns are blank and their captions are dropped.
- There are no control buttons. The craft is configured by the tank loadout editor (an instrument of Propulsion) and the part menu.
- Nothing is amber or red. A tank loaded empty is dim: it is a choice, and there is no simulation yet to say otherwise.
- Only what the craft document describes is built: propulsion and staging. Power and comms are named in one line as having no data from nova-server yet (§20); thermal needs a solver; crew and science need a flight.
- It adds the staging section (§17), and its kind reads "Design".
- With a server it says whether the craft can be launched. A craft that cannot is the one amber line a design has: "Cannot launch" and the server's reason. An empty craft is not a fault and gets no colour. Detached parts are counted in one grey line.

`vessel-view/editor-design.png` is the Pelican of the other screenshots on the ground.

### 16.6 What the game shows

**Today** (mod topics, no server address): the rack is the vessel view at full depth for the vessel being flown. It has identity, mission time and orbit; tiles for the subsystems the vessel has; the key stores with rates and time left; every section with its controls. It says "No forecasts yet: this data source reports none" where the horizon would be, because the mod reports what is and not what will be, and severity is the simulation's to give (§7). No notices means no amber or red anywhere except a tripped engine or a flamed-out one, which the mod does report. There is no fleet, no annunciator, and nothing in the tracking station (the mod publishes no pointer topic). `vessel-view/today-in-game-kerbin.png`, `today-in-game-every-section.png`.

**With a server address but today's server:** as above, with tanks from `VESSEL_TANKS`. In the tracking station, a glance is a name; the selected vessel shows tanks and power and names the rest as unserved. `vessel-view/server-today-tracking.png`.

**With `VESSELS` extended, `NOTICES` and `VESSEL_SUMMARY`:** everything in the fixture screenshots, with no change to any view. The `world` adapter grows; the `legacy` adapter shrinks.

### 16.7 Visible changes from unifying

1. The rack gained the key-stores block under the notices. It is what makes the glance the top of the rack.
2. Sections start closed (the redesign opened Power and Propellant; the in-game rack opened Power). Open sections are remembered.
3. The hover card gained mission time and the labelled orbit line, lost its own one-line orbit, and is 400 px wide (was 360).
4. In the tracking station the selected vessel is the full view with controls, in a taller slot, instead of a second read-only card.
5. In flight, a vessel selected in the map view docks as a summary beside the rack.
6. In the game, the rack gained tiles, key stores with time left, mission time and a worded situation ("Kerbin orbit"); "System" became "Comms" and "Tanks" joined "Propulsion".
7. The section title "Propellant" is "Propulsion", since engines are in it.
8. Resource codes use subscripts everywhere (LH₂, N₂H₄, CH₄), as the fixtures did.
9. The editor rack has the same top as flight (tiles, key stores) and no bespoke header.
10. A "5 more" notices link is left-aligned (it was centred by accident).

### 16.8 Deleted

20 files, 8,208 lines: `VesselPanel`, `editor/EditorVesselPanel`, `flight/SummaryRack`, `flight/SubsystemBody`, `vessel/VesselCard`, `vessel/VesselCardLayer`, `power/PowerView`, `prp/PrpView`, `system/SystemView`, `thermal/ThermalView`, `science/ScienceView`, `crew/CrewView`, `tanks/TanksView`, `tanks/TanksViewLegacy`, `tanks/TanksViewServer`, `tanks/tanks-model`, and the primitives only they used: `common/Chip`, `common/Subheading`, `common/Subsection`, `common/Accordion`.

In their place: 2,694 lines in 13 files (`components/vessel/`, `src/vessel/`), of which the mod-topic builder is 973, and 312 lines of adapter tests.

Kept as instruments: the science drawings, `FileListModal`, `MysteryGooChamber`, `editor/TanksView` with `TankRowEditor`.

### 16.8.1 Review in a browser, 2026-12-10

Every state in `ui/tools/hud-shots/vessel-view.json` was looked at in Chrome at 1080p, 1440p and 4K, at scale 1.5 and in compact density, and a script checked every row of every fixture vessel, with every section and group open, for text cut short, rows spilling out of the view and neighbours overlapping. What was wrong and is fixed:

- A demand a hair above supply hatched the whole bar. Only the uncovered part is hatched now.
- Supply and demand bars started at different places when their labels differed in length ("Rejection", "Heat load").
- "rate" and "time left" captions stood over columns with nothing in them (tanks at rest, data stores).
- A long name and a long note cut each other short (`HG-55 High Gain …  retracted, 5.70 Mbit/s at…`). The name wins; a retracted antenna's note is "retracted".
- With no link, Comms showed three rows of dashes. It shows "Link: None".
- A periapsis under the surface used a hyphen for its minus sign.
- At summary depth the section titles were indented for a chevron that is not there.
- In the flight map a glance could land on top of the docked summary, and on the time bar, fleet panel, staging stack or navball: only the rack was avoided.
- At a UI scale above 1 the summary no longer counted the rack as owning the right edge and docked in the middle of the map.
- The editor showed a tank loaded empty in amber.

Found and not fixed:

- **A unitless Δv on the PRP tile.** On the fixtures, a vessel that reports Δv shows `1.8k` or `190` there, beside tiles in percent and time. The tile is 42 px wide inside, which does not fit a unit. See §16.9.
- **The time bar and the annunciator overlap** when the UI scale is set above the automatic one (1.5 at 1080p): the annunciator is centred on the screen and the bar grows into it. Not reached at the automatic scale at 1080p, 1440p or 4K.
- **A glance at scale 1.5 on a 1080p screen** can have nowhere clear to go and then covers part of the staging stack. It takes the place that covers least.
- The science drawings fill progress in the cyan that elsewhere means "you can act on this" (§11, left alone).

### 16.9 Decisions for the owner

1. **Key stores at every depth.** The alternative keeps the rack as it was and makes the glance a different arrangement of it.
2. **Sections closed by default**, in flight too. In the game today this puts the controls one click away. The alternative is Power open in flight.
3. **Engines and tanks in one section** called Propulsion, under the PRP tile.
4. **A map-selected vessel in flight docks as a summary** beside the rack. The alternatives: it replaces the rack's vessel (intrusive when all the player did was set a target), or nothing.
5. **Derived time left on the mod's path.** Key stores show "4m 10s" from the mod's level and rate. That is arithmetic on reported numbers, not a forecast, and it raises no caution. If even that should wait for the server, the adapter can drop rates.
6. **The reactor's uncoloured temperature bar** (§16.4).
7. **nova-server's `PowerDevice` has one kind for every consumer.** The mod's topics distinguish avionics, wheels, coolers, lights; the server path lists them as "Loads" named by part. A finer kind, or a label, in `VESSEL_POWER` would let both sources give the same rows. The same goes for per-kind notes (why a unit is not running), which §9 already asks for.
8. **What the PRP tile says.** Percent of the emptiest propellant, or Δv when the vessel reports one, with no unit (`1.8k`). Pick one: always percent, with Δv in the headline; or Δv with the tile's code reading `Δv`.

### 16.10 Not verified

- Nothing has been seen in the game. The mod-topic path was exercised in a browser against `sim/nova-sim.ts`, which emits hand-written frames in the mod's wire format: a small probe stack, and with `?craft=full` one of every component kind, with switches that answer like the mod (the state changes a moment later). Whether the real mod's values make every note read sensibly is unknown.
- Op names and arguments are unchanged from the deleted views and are checked by `adapters.test.ts` for the ones it covers (solar, cooler), but no op has been sent to the real mod from the new code.
- The legacy pending rule (dashed until the state changes, or four seconds) against real animation times.
- The `server` adapter against the real nova-server. It was run against the mock topic server (`VESSEL_TANKS`); `VESSEL_POWER` only in tests, from hand-built messages.
- Wheel scrolling and clicks on the docked view in CEF (§14.8).

## 17. The staging stack

Status: **implemented for the editor**, on nova-server's craft document (`EDITOR_CRAFT`, topic-protocol §5.4). Seen in a browser against the mock server and against a real `nova-server` with the scripted client standing in for KSP's editor (`just ui-dev-editor`). Not seen in the game. Screenshots: [`specs/ui-design/staging`](ui-design/staging).

Staging is Nova's own. The stack reads nothing of stock's staging and sends nothing to it; in the editor Dragonglass's `StagingStack` (which drives stock's) is gone. The server holds the firing order in the craft document and the UI changes it with five commands.

### 17.1 What it shows

```
› Staging                                   4 stages
  Fires last                             [Add stage]
  4 │ ▽ LV-909 "Terrier" Liquid Fuel Engine
  3 │ ═ TD-12 Decoupler
  2 │ ═ TT-38K Radial Decoupler                   ×4
    │   drops FL-T400 Fuel Tank ×4, also feeding what stage 3 drops
  1 │ ▽ RT-10 "Hammer" Solid Fuel Booster         ×4
    │ ▽ LV-T45 "Swivel" Liquid Fuel Engine
  Fires first
  Not staged  never fires          (only when there are such parts)
  3 parts detached. They keep their place in the order and return to it when attached again.
```

- **Drawn like the rocket.** The stage that fires first is at the bottom, as on the pad and as stock draws it. Each end says which it is, in words. A stage's number is its place in the firing order, 1 first (`staging/stack-three-stage.png`).
- **A stage is a block; its parts are rows** in the rack's row pitch, with the full title. Rows, not icons: a name is read faster than a glyph is decoded, and the rack is 400 px wide.
- **Engines and decouplers are told apart by shape** (`StageGlyph`): a nozzle, two bars pulled apart, or both for a part that is both. A solid motor is the nozzle filled in (§18.5). No colour.
- **Symmetric parts that share a stage are one row** with a count (`×4`). Members the player has sent to different stages are a row in each, saying how many of the whole (`×3 of 4`, `1 of 4`). Grouping is by the editor's symmetry and never by name alone.
- **Scale.** The fixture `large` has 15 stages and 85 parts that fire; it is 25 rows, fits a 1080p rack in compact density, and scrolls in the rack otherwise (`staging/stack-large.png`, `editor-large-compact.png`).
- **The closed section answers in a few words:** "4 stages", "3 stages, 1 not staged", "Nothing to stage".
- **What a stage drops, for propellant.** Under the parts of a stage that drops tanks, one quiet line: which tanks, and what else they are marked to feed (STAGE-20, STAGE-43). It is not a row and cannot be carried. A line that names a feed is a shade brighter than one that does not (`editor9/fed-stack.png`).
- **Whether the craft can be launched** is said at the top of the vessel view, not in the stack, because it is about the craft (§16.5; `staging/stack-undefined-part.png`).

Empty states, each in words (`stack-none.png`, `stack-empty.png`, `stack-probe.png`, `stack-satellite.png`, `stack-offline.png`): no server address; waiting for the first frame; no craft open; no parts yet; one part that does not fire; nothing on the craft fires.

### 17.2 Changing the order

| To | Pointer | Keyboard |
|---|---|---|
| Move a part (or its symmetry group) to another stage | Drag its row onto the stage | Enter on the row, Up/Down to the stage, Enter |
| Put it in a new stage between two | Drag to the edge between them | The same; the places between stages are stops |
| Take it out of staging | Drag to "Not staged" (shown while a part is carried) | Delete |
| Move one member of a symmetry group | Click the count, then as above | G, then as above |
| Reorder a stage | Drag its number | Enter on the number, Up/Down, Enter |
| Add a stage | "Add stage" (it fires last; then move it) | The same |
| Remove an empty stage | "Remove" | Delete on its number |
| Cancel | Escape | Escape |

- **One tab stop.** Arrows walk the stack; Home and End jump.
- **Nothing follows the pointer** (§14.2). The page is composited a frame or more behind the cursor, so a ghost would trail it. What is carried is outlined in cyan where it stands; the place it would go is filled (a stage) or drawn as a line (between stages); the line at the top of the stack says it in words: "A new stage: fires between stage 1 and stage 2." All three change only when the answer changes (`stack-drag-part.png`, `stack-carrying-stage.png`).
- **Only places that change something are offered.** Dropping a part on its own stage, or a stage beside itself, is not a target. Pointer and keyboard share one function for this (`staging/drop.ts`).
- **Nothing is optimistic.** A drop sends one command. The row is dashed and the stack takes no second change until the server's document comes back, which is in the same message as the result. Past 400 ms the top line says "Sent. Waiting for nova-server." (`stack-pending.png`).
- **A refusal is shown in the server's words**, under the stack, until dismissed or the next command: "Not done. The stage still holds 1 part; move it to another stage first." The server writes these for the player (titles, no ids). The stack offers nothing it knows would be refused, so one is seen only when the craft changed between the frame and the click. Other failures (connection lost, no answer, a fault) have a sentence each and never blame the player.
- **Opening a symmetry group is for one move.** After it, what stayed joins again. The keyboard stays on the part that moved, whatever row it is in afterwards.
- Hovering a row lights its parts in the scene, through Dragonglass, by the same part ids.

### 17.3 Detached parts

A subtree the player has pulled off is not in the craft and not listed, but its parts keep their stages. The server says how many each stage holds (`CraftStage.loose_parts`), so such a stage reads "2 detached parts keep this place" and offers no Remove: the server would refuse it. A line under the stack counts them all (`stack-detached.png`).

### 17.4 The code

| File | What |
|---|---|
| `staging/model.ts` | `CraftDoc` (the document), `StagingIntent` (what the player asked), `StagingModel` (what the stack draws). No wire types. |
| `staging/wire.ts` | **The one adapter**: `EditorCraft` to `CraftDoc`, intents to commands. A change to the contract is an edit here. |
| `staging/build.ts` | Rows from a document: groups, counts, the launch status. Pure. |
| `staging/drop.ts` | Where a carried thing can go and what that asks for. Pure. |
| `staging/editor.svelte.ts` | `useEditorCraft()`: the topic, the commands, pending and refused. |
| `components/staging/` | `StagingStack`, `StageGlyph`. |
| `@nova/topic-client` | `EditorCraftTopic`; `CommandTracker` and `useCommands` (which controls are waiting, why the last command was not done). |

The stack is an instrument of the vessel view's Staging section (`Instrument` kind `staging`), so the editor remains one view of one model.

### 17.5 One stack for every context

`StagingModel.mode` is `design` or `live`. `live` is the same rows with nothing to carry and no buttons, the bottom caption reading "Fires next" (`stack-modes.png`). Nothing serves a flight's staging yet (`VESSEL_STAGING` is planned), so the flight HUD still mounts Dragonglass's stack, which is stock's. When the topic exists, flight builds a `StagingModel` from it and mounts this component; what a live stack adds (what has fired, Δv per stage, time to burn-out) is not designed.

### 17.6 Seeing it without the game

- `just ui-dev`, then `/?scene=editor&doc=<fixture>` (§12). The mock topic server holds the document and answers the commands as the server does (`packages/topic-client/mock/craft.ts`).
- `just ui-dev-editor [craft]`: a real `nova-server`, with `nova-scripted-client --editor` building the craft in the stand-in for KSP's editor. `/?scene=editor&nova=ws://127.0.0.1:47601/topics`.
- `ui/tools/hud-shots/staging.json` is the screenshot list. The driver now takes real pointer and key input (`{mouse}`, `{key}`), which is how dragging was checked.

Tests: `staging.test.ts` (rows, drops and the keyboard walk as invariants over every fixture), `stack.test.ts` (the stack mounted in a DOM against the mock: every state, every keyboard change, pending, refused, connection lost), `server-e2e.test.ts` (the stack mounted against a real server: moves, new stages, reordering, a refusal, detach and re-attach; `just ui-test-server`).

### 17.7 The tank loadout editor

Moved to the same document: §18.

### 17.8 Not verified

- Nothing has been seen in the game: dragging in CEF (moves are now heard on the document whether or not pointer capture takes: §20.3), wheel scrolling, the rack's position against the editor's own panels, and that the client hides stock's stack.
- The editor's vessel view takes everything from the server's document (§20); power and comms are named as unserved.
- Symmetry as KSP reports it. The grouping trusts `symmetry` only among parts of one definition and kind in one stage.
- Titles longer than the row are cut with an ellipsis and given in full on hover; KSP's longest titles were not measured.

### 17.9 Decisions for the owner

1. **Which way up.** First to fire at the bottom, as stock and as the rocket stands. The alternative reads as a list: first at the top. One line in `StagingStack`.
2. **Stage numbers.** 1 fires first. Stock numbers the other way (0 fires last), so a stock player's "stage 0" is this stack's highest number.
3. **Rows with full titles, not icons.** The stack is taller than stock's icon strip and needs no decoding.
4. **Where it lives.** A section of the editor's rack, so the editor stays one view. It is not on screen while the section is closed; the headline is. The alternative is a second panel at the left edge, as in flight.
5. **"Add stage" adds one that fires last**, to be moved. There is no "insert here" button; dragging a part between two stages makes a stage there.
6. **Amber for "Cannot launch".** §16.5 says a design shows nothing amber or red. This is the exception: it needs action before launch, and the server, not the UI, says so.
7. **A carried row has no ghost.** If the game shows the lag is small enough, a ghost could follow the pointer.
8. **Removing a stage that still holds parts** is refused by the server (topic-protocol §12, Q4). The UI offers Remove only on stages that hold nothing, attached or detached.

## 18. The tank loadout editor

Status: **implemented**, on nova-server's craft document and catalogue (`EDITOR_CRAFT`, `CATALOG`, `SetTankLoadout`, `LoadTanksForEngine`; topic-protocol §5.4, §5.5, version 8). Seen in a browser against the mock server and against a real `nova-server`. Not seen in the game. Screenshots: [`specs/ui-design/loadout`](ui-design/loadout).

It is the old editor's design (`TankRowEditor` and `TanksView` on `main`) on the server's data. The old one carried its own tables of resources, densities, cryogenic properties, tier penalties, boil-off physics and engine mixture ratios, sent two operations per change on a timer, and had endless animations and a context menu outside the UI scale. This one has no tables: what a resource is and what insulation does come from the catalogue, what an engine burns and which engines draw from a tank come from the document, and whether a loadout fits is the server's to say. §18.9 goes through the old editor feature by feature.

### 18.1 What it shows

```
› Propulsion                                12.0 kL in 7 tanks
  (one row per propellant over the craft, as in flight)
  Tank loadout  1 not loaded: it launches empty
  ⌄ CT-2 Cryogenic Tank                     LH₂ + LOX     54%
      ▮▮LH₂ 1800 L▮▮▮▯▯▯▯▒│▮LOX▯760 L▯│ Free 150 L
      ■ LH₂  [ 1800 ] L  84 kg           Fill  Change  Remove
         starts ▮▮▮▮▮▮▮▮▯▯▯▯ [ 1200 ] L  67%   Empty  Full
           MLI  Heavy MLI  BAC  ZBO
           Broad-area cooling          holds 1800 L, hardware 90 L
             cooler off   4.320 %/d
             cooler on    0.432 %/d   EC 3.6 W   heat 3.7 W
      ■ LOX  [  760 ] L  912 kg          Fill  Change  Remove
      150 L free of 2.80 kL          Add  CH₄  RP1  N₂H₄  Xe
      Dry 350 kg  Propellant 1.04 t  Loaded 1.39 t
      Balance for an engine   what it burns, filling the tank
        LV-909 "Terrier" Liquid Fuel Engine               Balance
        stage 2   CH₄ 44% + LOX 56%
        Automatic leaves it to the server: ...          Automatic
      Feeds
        ■ Its own: what is never dropped      LV-909 "Terrier"
        □ Also what stage 1 drops             no engine
  › FL-T400 Fuel Tank ×4       RP1 + LOX, feeds 1 more   100%
  › FL-T400 Fuel Tank          ○ no engine draws from it  empty
  › FL-T200 Fuel Tank                  emptied by hand   empty
```

- **One row per tank**, with what it holds and how full it starts (what its slices start with over their capacity, TANK-34; how much of the volume is taken is under the bar, open). A symmetry group loaded alike is one row (`×2`) and is changed as one, in one command. A member loaded differently is a row of its own (`1 of 2`), so nothing is changed that is not shown (`loadout/loadout-closed.png`).
- **The bar is the tank, to scale.** Each slice is its capacity in its resource's hue, solid as far as it starts filled and outlined in the hue beyond, with its code and litres (drawn twice, dark over the solid part and light over the outline, each cut to its part, so the label reads across both), then its insulation hatched in the same hue; what is free is a tile that says so. Filled against capacity reads at a glance. This is the one place colour means "which resource" (§4; `editor9/amounts-open.png`).
- **A slice's starting amount** (TANK-41) is the old editor's slider, drawn as the vessel view's gauge (white fill, quarter marks; cyan where a hand is on it), then the litres (also typed), its share of the slice, and Empty and Full. Its mass, and the tank's propellant and loaded mass, follow the amounts.
- **A slice** is a resource, a capacity, its mass and, for a resource that boils off, an insulation tier (`loadout/loadout-open.png`).
- **What is free** and the tank's volume; **mass**: dry, propellant, loaded, each part's.
- **The propulsion rows above it** are the document's too: one per propellant over the craft, every tank full.

Empty and partial states, in words: no server address; waiting; no craft; no tanks on the craft; the catalogue not yet arrived (the loadout can be read, not changed, and no "free" figure is given because insulation cannot be priced: `loadout/loadout-no-catalog.png`).

### 18.2 Changing a loadout

| To | Do |
|---|---|
| Set a starting amount | Press or drag on the slider (sent on release); Left / Right a hundredth, Shift or Page Up / Down a tenth, Home empty, End full; type the litres; Empty, Full (TANK-57) |
| Mark it as feeding another stage | The stage's switch under Feeds (STAGE-43) |
| Set a capacity | Type it; Enter or leaving the field sends it. Escape, or anything that is not a capacity, puts back what the tank holds. |
| Grow or shrink a slice | Drag its right edge on the bar, or focus the edge and press Left / Right (Shift: a tenth of the tank). Only that slice changes, against what is free; the slices after it shift along. |
| Grow a slice into all that is free | Fill |
| Change insulation | Pick the tier (§18.4) |
| Add a resource | Its button after "Add": it takes what is free. Only fluids the tank may hold are offered. |
| Give a slice to another resource | Change, then the resource: the slice's litres are kept (`loadout/loadout-change-resource.png`). |
| Remove a slice | Remove. The last slice can go too: the tank is then emptied by hand (TANK-39). |
| Fill it with what an engine burns | Balance, on that engine's row (§18.5) |
| Hand it back to the server | Automatic (§18.5) |

- **Every change sends the whole loadout once** and the editor is redrawn from the server's document when it answers. The field shows what the tank holds, never what was typed.
- **The editor does not decide whether a loadout fits.** It shows what is free, sends what was asked, and gives the server's reason if it is refused: "Not done. 3890.0 L with its insulation is more than the 2800.0 L CT-2 Cryogenic Tank has room for." (`loadout/loadout-refused.png`). The refusal is said inside the tank it is about, and that tank opens if it was closed.
- **One change at a time.** While one is on its way every control of every tank waits; its bar is dashed, and past 400 ms it says "Sent. Waiting for nova-server." (`loadout/loadout-pending.png`).
- **Three things are drawn ahead of the server**, all under the pointer: the edge being dragged (the bar and the capacity follow it, and the command is sent on release: `loadout/loadout-drag.png`), the starting amount being dragged (the slider, the litres and the bar follow it, sent on release), and the tier being pointed at (§18.4).
- Right-clicking a tank in the scene opens its row and brings it into view. Hovering a row lights its parts.
- Any change can be undone from the craft bar (§19): it is a step of the document's history.

### 18.3 Tanks that start empty

A tank the player is to fill joins the craft with nothing in it. The server balances it, once, for the first engine that comes to draw from it; after that it is the player's (topic-protocol §5.4).

Its row carries the grey ring of an advisory, the reason, and "empty" where the percentage would be; the heading counts them ("2 not loaded: they launch empty"). Open, the bar is a dashed outline reading "Nothing in it yet", and a paragraph says why and what would change it (`loadout/loadout-unloaded.png`, `loadout-no-engine.png`):

- *no engine yet*: the craft has no engine that burns from tanks.
- *no engine draws from it*: there are engines, and none leaves the craft in the same stage as this tank. "It is balanced for one when one does, by attaching one or by changing the staging."

Both end "Left like this it launches empty." It can be filled by hand at once: the Add buttons read "Or fill it by hand". Nothing is amber: launching a tank empty may be what the player wants. (The craft no longer carries a list of warnings; the tank's own row is where this is said.)

**An emptied tank is another state** (TANK-39, TANK-56): the player chose it. Its row reads "emptied by hand" with no mark, and open, the bar is the empty track, solid, reading "Emptied by hand", and a line says it launches empty and what would fill it again (Automatic, Reset for a fixed part, or adding a resource). The heading counts both kinds apart ("1 not loaded: it launches empty; 1 emptied by hand; 2 start part full"; `editor9/amounts-empty-kinds.png`).

### 18.3.1 Feed marks

A tank feeds the engines that leave the craft with it, and can be marked as feeding the engines of other stages, one-way (STAGE-20). Under the engines, "Feeds" lists the craft's stages for propellant in the order they drain: its own first, a grey square that is not a choice, then a cyan switch for each other stage, filled when marked. A stage is named by what drops it in the staging stack ("what stage 3 drops", "what is never dropped"), with the engines that leave with it under its name, because what a player wants to say is "the boosters' tanks feed the Mainsail", and the engine's name is what they will look for (`editor9/fed-loadout.png`). A line under the switches says how marked tanks drain (STAGE-23).

- A kerolox core on four boosters is set up with one switch on the boosters' row (one command for the symmetry group), and seen in three places: the switch, the boosters' row ("RP1 + LOX, feeds 1 more"), and the staging stack, under the stage that drops them (§17.1).
- A mark that a reordering has left pointing at no stage is listed as feeding nothing, with Remove (STAGE-42).
- A solid motor's grain has no Feeds: it feeds only its motor (ENG-14).
- Marks are numbers on the wire (`leaves_with`, `tank_feeds`); the UI turns them into the stack's stages (`staging/build.ts` `feedStages`), and a mark means whatever stage has that number after a reorder, as the server says.

### 18.4 Insulation

The tiers are a choice of one under each slice that boils off. Under them is what the tier does, for this slice (`loadout/loadout-open.png`):

```
MLI  Heavy MLI  BAC  ZBO
Zero boil-off                 holds 1718.2 L, hardware 171.8 L
  cooler off   4.320 %/d
  stage 1      0.432 %/d   EC 3.5 W   heat 3.5 W
  stage 2      0.000 %/d   EC 7.7 W   heat 7.8 W
```

- **Pointing at a tier, or focusing it, shows that tier before it is chosen**, its name in cyan: what the slice would hold under it, the hardware's share of the room, and for every stage of its cooler the boil-off, the cooler's electrical power and its heat. With nothing pointed at it shows the tier the slice has (`loadout/loadout-tier-pointed.png`).
- **Boil-off is percent of capacity a day of 86 400 s**, three decimals, as the old editor wrote it ("%/d"); power and heat are watts for this slice (the catalogue's watts per litre times what the slice would hold). Every figure is the catalogue's (`Resource.insulation`); nothing is worked out in the UI.
- **A change of tier keeps the room the slice takes.** What it holds becomes what that room holds under the new tier (1 800 L under BAC is 1 718.2 L under ZBO); no other slice moves and nothing free is taken, so a change of tier always fits, on a full tank too. There and back again is where it started.
- A resource that cannot be cooled shows one line per tier ("no cooler").

### 18.5 Balance

"Balance" fills the tank with what an engine burns, in its proportions (the old editor's word and button). Under the mass line there is one row per engine that draws from this tank, the server's choice first: its name and count, the stage it fires in, what it burns as percentages by volume (`loadout/loadout-balance.png`, `real-server-balance.png`).

- **Only engines that draw from the tank are listed** (`CraftPart.tank_engines`). An engine elsewhere on the craft is not offered: the server would refuse it. Engines of one definition firing in one stage are one row.
- **Balance** sends `LoadTanksForEngine` naming that engine. Insulation chosen for a resource that stays in the tank is kept, and the capacities are fitted with it counted; a resource new to the tank arrives under plain insulation (`loadout/loadout-balance-kept-tier.png`).
- **"balanced for this"** stands in place of the button on the row of the engine the tank was last balanced for (`tank_loaded_for`). It goes when the loadout is changed by hand.
- **Automatic** is the last row and names what it would do: "Automatic leaves it to the server: balanced for LV-909 "Terrier" Liquid Fuel Engine, the first of these to fire." It sends `SetTankLoadout` with no slices. With no engine drawing, it says the tank is emptied to wait for one. On a tank that is not loaded the row says "Automatic is on" and has no button.
- **A tank whose contents the definition fixes** (`tank_fixed`: a solid motor's grain, a tank built for one resource) has no engine rows, no Add and no Change: "This part's contents are fixed", and Reset (`loadout/loadout-fixed.png`).
- **Solid motors** are drawn in the staging stack as the engine's nozzle filled in: an engine is hollow because tanks feed it, a solid motor carries its grain. The row's title says it burns to empty whatever the throttle (`staging/staging-solid-motors.png`).

### 18.6 In flight

- A cooled slice's line says what its cooler draws against what it needs: "BAC cooler running, 210 W", or "84.0 W of 210 W" when the vessel cannot power it and the slice is losing more (`TankSlice.cooler_power`, `cooler_rated_power`).
- Cryocoolers are their own rows of electrical demand (`PowerDeviceKind.CRYOCOOLER`).
- Boil-off on a propellant row is litres and percent of capacity a day, as the old tanks view wrote it.

### 18.7 The code

| File | What |
|---|---|
| `loadout/model.ts` | `CatalogDoc`, `TankGroup`, `EngineGroup`, `LoadoutModel`. No wire types. |
| `loadout/build.ts` | Tanks from a document; footprint, free volume, mass; each change as a function returning the loadout to send; the engines a tank lists; what a tier would be. Pure. |
| `staging/wire.ts` | The one wire adapter. |
| `staging/editor.svelte.ts` | `useEditorCraft()`: the document, the catalogue and the craft files; the staging, loadout and craft-file models, each with its own pending and refused state. |
| `vessel/adapters/editor-build.ts` | The editor's propulsion section from the document. |
| `components/loadout/` | `TankLoadout` (the rows), `TankEditor` (one tank), `codes.ts` (how a resource and a figure are written). |

What is still a table in the UI: the short code and hue per resource (`components/resource/resource-codes.ts`, shared with every row of the vessel view; the catalogue's abbreviation is used for a resource it does not know).

Tests: `loadout/loadout.test.ts` (grouping, the arithmetic, every change, every edge position, a tier change keeping its room, the engines a tank lists, the tier preview against the catalogue, as invariants), `loadout/editor.test.ts` (the editor mounted against the mock), `loadout/server-e2e.test.ts` and `staging/server-e2e.test.ts` (against a real server: tanks empty until an engine joins their stage, only drawing engines listed, Automatic and Balance, a tier kept through Balance, the insulation figures from the real catalogue, a refusal, four symmetric tanks in one document change).

### 18.8 Not verified, and what waits on the server

Not verified: nothing has been seen in the game. In particular typing into a field in CEF (keys must not reach KSP's own bindings; the field stops them from bubbling in the page, which may not be enough), pointer capture on the bar (the old editor found that CEF dropped captured moves and listened on the document instead; this one captures, which works in Chrome), hovering a tier, and that a right-click's part id reaches the editor as the server's id.

Waiting on the server: see §20.2 for the editor as a whole.

- **The cooler's heat going somewhere.** It is reported and shown; nothing absorbs it until there is a thermal model, and there is no thermal section on the server's path to list it under.

### 18.9 The old editor, feature by feature

| The old editor (`main`) | Now |
|---|---|
| Tank rows: name, mixture, fill | Kept. The figure is how much of the volume is taken (every slice is full). |
| Right-click a tank in the scene to open its row | Kept. |
| Capacity bar: slices to scale with code and litres, a labelled free tile | Restored this round (the first port drew an unlabelled track). |
| Drag a slice's right edge against the free pool | Restored this round (the first port traded with the neighbour). Also from the keyboard. |
| Remove a slice (× on the bar) | Kept, as a button on the slice's row. |
| "Add resource" on the free tile (context menu) | Kept, as buttons. Only fluids the tank may hold, from the catalogue. |
| "Change to" another resource in place (context menu) | Restored this round. |
| "Balance" to engine ratios | Restored this round under its name, for an engine that draws from the tank, with its ratios from the document. |
| Starting amount per slice: slider, empty and full pegs, litres | Restored (protocol 9): the slider, Empty and Full, litres typed or dragged, the share, the mass; the bar shows the fill. |
| Mass per slice, and dry and wet in the footer | Per slice restored this round; the footer kept. |
| Insulation tier track per cryogenic slice | Kept; tier names from the catalogue. |
| Tier swap keeps the slice's footprint | Restored this round (the first port kept the capacity, so a full tank refused). |
| Hover preview of a tier: name, boil-off %/d, EC, heat, hardware litres, capacity after | Restored this round, per cooler stage, from the catalogue. |
| Revert | Undo, on the craft bar (§19): the server's history, not a local copy. |
| Debounced live apply with a "saving" mark | One command per change; the control waits for the answer. |
| Flight: boil-off in L/d and %/d | Restored this round. |
| Flight: cooling line with tier and stage stepper | Kept; now with the cooler's power against rated. |
| Flight: cryocoolers among electrical loads | Restored this round (the server kinds them). |
| Flight: cooler heat in the thermal view | **Waits on the server**: no thermal topic. |

## 19. The craft bar and the craft browser

Status: **implemented**, on `EDITOR_CRAFT` (`undo_steps`, `redo_steps`), `CRAFT_FILES` and the commands `UndoCraft`, `RedoCraft`, `NewCraft`, `SaveCraft`, `OpenCraft` (topic-protocol §5.4, §5.6). Seen in a browser against the mock and a real server. Not seen in the game. Screenshots: [`specs/ui-design/craft`](ui-design/craft).

In the game stock's Load button and craft browser are not shown, so until this there was no way to open a craft. Stock's Ctrl-Z, Ctrl-Y, Save and New already go to the server; the bar is where those can be seen and reached, and where a craft is opened.

### 19.1 The bar

```
Kerbal X                                            Design
19 parts
Undo  Redo                       New  Open  Save  Save as
```

Under the craft's name and part count, at the top of the editor's rack (the vessel view's banner). Not drawn with no server.

- **Undo, Redo** are lit when the server's history has a step that way, and say how many in their titles. Every change to the craft is a step, whichever side made it: a part placed in KSP's editor, a staging move, a loadout (`craft/craft-undo-redo.png`).
- **Save** writes the craft under its own name. **Save as** opens a name field, starting at the craft's name; under it one line says what will happen: "Replaces the saved craft of that name", "A new craft file. The craft in the editor keeps its name", or why the name will not do. After a save the bar says what the server wrote: Saved as "Kerbal X Heavy" (`craft/craft-save-as-new-name.png`, `craft-saved.png`).
- **The craft as a file** is the line under the buttons: "Not saved yet.", "Saved as "Kerbal X".", or "Changed since saved as "Kerbal X"." (white, the one state where something would be lost; no colour, it is not a fault). It is the server's comparison (`EditorCraft.unsaved`), so undoing back to the saved craft says "Saved as" again.
- **New** and **Open** replace the craft in the editor and its history, which cannot be undone. They ask only when the craft has changes no file holds, saying what is lost: "Start a new craft? "Kerbal X" has changes no file holds (since it was saved as "Kerbal X"). They are lost, with its undo history." Otherwise they act at once (`editor9/craft-new-asks.png`).
- **Rename** opens a name field in place, with what it does and does not touch ("The file "X" keeps its name; Save then writes one under the new name"). **Describe** (or **Edit description**) opens a text area of several lines: Enter is a new line, Ctrl+Enter sets it, Escape leaves it; a count says how many of the 2000 characters are used, and past them the button is off and the line says by how much. The description is shown under the bar as written, line breaks kept (`editor9/craft-bar-describe.png`, `craft-bar-described.png`).
- One action at a time; the button that was pressed is dashed until the server answers, and a refusal is shown in its words.

### 19.2 The browser

```
Open a craft   6 saved                               Close
Name                       Parts  Stages      Mass
Eve Ascent and Return        111      15     155 t   Open
  dry 45.0 t, saved 11 Dec 2026 06:40   Rename  Delete
Kerbal X       in editor      19       4    34.9 t   Open
  dry 8.63 t, saved 11 Dec 2026 06:40   Rename  Delete
  A three-stage launcher for the Mun.
Tanker                        11       2    11.7 t   Open
  Opening it replaces "Kerbal X" in the editor, which
  has changes no file holds. ...          Open  Cancel
```

Opens in the rack, under the bar, and pushes the rest down; it follows the UI scale because it is part of the view (`craft/craft-browser.png`, `real-server-craft-browser.png`).

- A row is what the server's list says of a file: name, parts, stages and its mass as launched (dry and starting amounts); under it, its dry mass and when it was saved (the player's local time), Rename and Delete; then its description, up to three lines. The file the craft in the editor was saved to or opened from (`saved_file`) is marked "in editor"; a file that only shares the craft's name is not.
- Open on a row asks in place when the craft in the editor has changes no file holds, and opens at once otherwise. The browser closes when the craft has arrived.
- **Delete** asks in place, saying whether it is the open craft's file ("The craft in the editor stays open, and no file holds it then"); the filled Delete is the answer (`editor9/craft-browser-delete.png`).
- **Rename** opens a field in the row. A name another file has is refused before anything is sent, with why: renaming never replaces a file (`editor9/craft-browser-rename-taken.png`). If the server refuses anyway (the list changed under the click), its words are shown in that row, or under the bar if the row has gone.
- Past a dozen files there is a filter; every word typed must be in the name.
- Empty: "No craft has been saved yet. Save puts the craft in the editor here." (`craft/craft-browser-empty.png`).

Code: `craft/model.ts`, `components/craft/CraftBar.svelte`, `CraftBrowser.svelte`. Tests: `craft/craft.test.ts` (mounted against the mock), `craft/server-e2e.test.ts` (against a real server: undo and redo of a staging change and of a loadout, save as, new, and open restoring the same parts, loadouts and firing order).

### 19.3 What stock's browser showed, and what waits on the server

The old mod kept stock's craft browser and fed it from the craft file's metadata (`CraftBrowserPatches` on `main`).

| Stock's browser, as the old mod fed it | Now |
|---|---|
| Name, part count, stage count | In the list. |
| Mass | The mass as launched in the list, dry mass under it (protocol 9). |
| Cost | **Waits on the server.** |
| Description | Served (protocol 9): written in the bar, several lines, shown under the bar and in the list. |
| Thumbnail | Not provided: KSP has to render it and the file has to carry it (architecture §9). |
| VAB or SPH | **Waits on the server.** |
| Crafts of other saves ("all games") | **Waits on the server**: one directory of craft files. |
| Delete | Served (protocol 9): on the row, asked in place. |
| Rename a file; rename the craft in the editor | Served (protocol 9): Rename on the row, in place, a taken name refused beforehand; Rename on the bar. |
| "Unsaved changes" before Load and New | Served (protocol 9): `EditorCraft.unsaved`. The bar says how the craft stands to its file; New and Open ask only when something would be lost. |
| Overwrite confirmation on save | "Save as" says beforehand that the name is taken. Plain Save writes the craft's own file. |

### 19.4 Not verified

Nothing has been seen in the game: that the bar clears stock's editor buttons, typing a name in CEF, and that KSP's editor rebuilds its scene when the UI opens, undoes or starts a craft (the server tells it; the scripted stand-in for KSP's editor does not rebuild).

### 19.5 New choices

1. **Where the bar is**: in the rack under the craft's name, not over stock's button row.
2. **The browser opens inline** in the rack, not as a window. It is 400 px wide; a wider list with a picture and a description wants a window, when the files carry those.
3. **Asking only when changes would be lost** (the server's `unsaved`).
4. **Sorted by name**, as the server sends it. `saved_at` is there to sort by date; a choice of order is not built.
5. **Mass as launched in the list**, dry mass on the second line (stock's browser showed one mass).

## 20. The editor on the craft document alone

Status: **implemented** (topic protocol 9, 2026-12-13). Seen in a browser against the mock and tested against a real `nova-server`. Not seen in the game. Screenshots: [`specs/ui-design/editor9`](ui-design/editor9) (untracked, like the other screenshot directories); the list is `ui/tools/hud-shots/editor9.json`.

### 20.1 What changed

The editor's vessel view used to be the old mod's per-part topics (`NovaPart`, `NovaEditorShipStructure`) in design mode, with the server's document laid over it. Under the new client nothing serves those topics, so in the game its power section, its engines, the part popup and the right-click menu were empty. Now the view is built from the document alone (`vessel/adapters/editor.svelte.ts`, `editor-build.ts`), and no editor code reads a topic of the old mod:

- **Identity**: the craft's name and part count; "Design".
- **Propulsion**: one row per resource over the craft at its starting amounts (the PRP tile is how full the craft starts); the engines at rated thrust with their specific impulse, one row per definition with a count, a solid motor said to be one (ENG-27); the craft's dry mass and mass at launch; the tank loadout editor (§18).
- **Staging**: the stack (§17), with what each stage drops and feeds.
- **The craft bar** (§19).
- **Power and comms** are named in one line, "No data from nova-server yet for power and comms.", so their absence is not read as "none".
- **The right-click** on a part still opens its tank (Dragonglass's `PawTopic`, which is not the old mod's). The part menu is built from the document and has no item: its one item, a decoupler's full separation, waits on the server (STAGE-12). With no item, no menu opens.
- **The parts list's popup** (ENG-22) is not mounted: it read the old mod's `NovaPartInfo`. `components/editor/PartInfoPopup.svelte` is kept as the old design of what it showed.

### 20.2 What waits on the server, by rule

Superseded for STAGE-29, ENG-22 and power by protocol 11 and §21; the rest stands.

| Rule | What the player had | What is missing |
|---|---|---|
| STAGE-29 | Delta-v and thrust-to-weight per stage, in the stack, refreshed about once a second | A preview from the server: per stage, in firing order, the delta-v (m/s) and the thrust-to-weight at ignition against 9.80665 m/s², from its own simulation of the burn with its reach and drain-order rules (`EDITOR_PREVIEW`, topic-protocol §5.4 "not on the topic yet"). The document has thrust, Isp, dry mass and amounts, but which tanks each stage's engines drain, in which order, is the solver's: the UI does not work it out. |
| STAGE-12 | Full separation on a stack decoupler, from the part menu | A decoupler option in the document (`CraftPart`), a command to set it, and its flight behaviour. The menu's place is kept (EditorHud `itemsFor`). |
| ENG-22, ENG-26 | Pointing at a part in the parts list: class, thrust, Isp, gimbal, propellants with proportions; and for every kind of part its own figures (battery capacity, solar output, probe-core command store, decoupler impulse, crossfeed list, ...) | Part definitions in `CATALOG` (DEC-87 item 3: everything a definition states, keyed by part name), and from the client which part of stock's parts list is pointed at (a pointer topic like `NovaVesselPointer`, by part name). The engine's class is in no message. |
| Power (no spec yet; TANK-13, TANK-52) | The power section in the editor: batteries full, solar arrays and RTGs at rated output, fuel cells, avionics, reaction wheels, lights, cryocoolers at their rated draw | Per-part rated power on the document ("per-part rated power", topic-protocol §5.4 "not on the topic yet"): each part's batteries (J), producers and consumers (W) with their kind, and each cooled slice's rated cooler draw. A power budget (supply against demand at rated figures, time on batteries) would be the server's preview. |
| Comms (no spec yet) | Antennas and their reach, a probe core's command store, in design | Antennas and command parts in the document, or the catalogue's definitions of them. |
| ENG-21 | Engines grouped by the tanks they reach, with what is left of each propellant | In the editor the reverse is served (a tank's engines). For flight, an engine topic. |
| TANK-14, TANK-52 | A cooler's heat among the heat sources | A thermal model and topic. |
| Craft files (DEC-93) | Cost; VAB or SPH; crafts of other saves; a thumbnail | Not in `CraftFileSummary`. No place is left for a thumbnail. |

### 20.3 Dragging in KSP's browser

The old editor found that KSP's CEF dropped a captured pointer's moves, and listened on the document instead. Every drag here (a slice's edge, the starting-amount slider, a part or stage in the stack) now goes through `ui/drag.ts`: it asks for pointer capture, and listens for moves, release and cancel on the document only, never on the element. A captured event bubbles to the document too, so each move is handled exactly once whether capture works or not; the drag also ends if the window loses focus or the component goes. `loadout/editor.test.ts` drives the slider with moves sent to the document alone, as CEF would deliver them. Not checked in the game.

### 20.4 Not verified

Nothing here has been seen in the game: the drags in CEF, typing in the description's text area (keys are stopped from bubbling, which may not be enough to keep them from KSP), the right-click reaching the tank by the server's id, and how the clipped double label looks at the game's UI scales.


## 21. Power, the editor's previews and part information (topic protocol 11)

Status: **implemented**, on `VESSEL_POWER` (protocol 10) and on the editor's previews and the catalogue's part definitions (protocol 11). Tested against the mock and, mounted, against a real `nova-server` with `nova-scripted-client --flight power` and `--editor two-stage` standing in for KSP. Seen in headless Chrome at UI scale 1 and 1.5. Not seen in the game. Screenshots: [`specs/ui-design/power11`](ui-design/power11) (untracked; the list is `ui/tools/hud-shots/power11.json`).

### 21.1 The flight power section

The old flight `PowerView` (on `main`) on the shared rows, one model at three depths (§16): at a glance the PWR tile and the charge in the key stores with its time; in summary the headline (`−350 W  60%  empty 35m 53s`); in full the section. Rules: `specs/design/power.md` POW-4, -8, -12, -13, -15, -16, -18, -21, -26, -27, -41, -61, -62.

```
⌄ Power ■                              Charge below 30 %  now
                         amount    rate   time left
  EC ×2 ▮▯▯▯▯             0.23 MJ  +350 W   full 49m     the bus, opening to each battery
  Supply ▬▬▬▬                                  405 W     sources in the order they are used
  ○ Solar panels ×3   0 W available  standby [Extend all]
     ○ SP-W 3x2 Photovoltaic Panels   folded  [Extend]   state in the value column
     ○ OX-4L 1x6 Photovoltaic Panels  extending           and how far, under it:
       unfolded ▮▮▯▯ 40%                       out 2s
  ● Fuel Cell        running, stops above 80%  405 W
    reactants ▮▮▮▯ 0.88 L  turned down      empty 2h 04m
  Demand ▬                                      55.0 W    consumers in the order they are served
  ● Probodobodyne OKTO               avionics   5.00 W
  ○ Probodobodyne OKTO   test load  off, 1.00 kW [Switch on]
  Batteries charge or give at most              350 W
```

- **A level under a row** (`Unit.sub`, `UnitRow`) is new to the shared rows: a slim gauge, its amount and the time to its bound, for what belongs to a producer (a cell's reactants, a moving panel, an RTG against new). Slim, indented and quieter than a store, so it is not read as a store of the vessel. The old view drew segment gauges with no time; these have the time.
- **The row says a state in a word; the line under it says the rest.** A panel's long title cut its note in the first draft ("SP-W 3x2 Photovoltaic Pane… fol…"). Now a unit giving nothing says why in the value column (`Unit.idle`: folded, extending, in shadow, off), and details (does not retract, turned down and what is available, still giving power, what a starved load gets) go under the row.
- **Order means something.** Supply is listed panels, RTGs, fuel cells (the order they are used, POW-41); demand avionics and cryocoolers, then lights and test loads (the order they are served, POW-18), each group saying "served first" or "served after". A shortage adds a fact: how much is not served.
- **Controls** say what a click does (Extend, Retract, Extend all, Retract all, Switch on, Switch off, Cooler to stage 1); none is offered that the server would refuse, a moving panel offers none, and a non-retractable panel says "does not retract". A button is dashed until the server answers; a refusal (from a stale view, or a path the test drives) is shown under the section in the server's words with Dismiss.
- **Colour**: only the gauges the server flags (POW-8): the bus colours the charge row, its time and the PWR tile, and raises a notice; a battery's own gauge colours its member row. A running fuel cell is not coloured: it is equipment working as designed.
- In the game today the rack is the old mod's path with the server's tanks; where the server serves power, its section replaces the mod's whole.

### 21.2 The editor's power section

The old editor view: generation (panels gathered at full rating, RTGs when new, fuel cells at full), consumption (avionics, wheels, lights, ion engines, cryocoolers, radiator pumps, leg motors, each kind gathered), storage (each battery's capacity and their total), and the budget in two lines: the surplus or deficit at rated figures, and how long the batteries alone carry the loads (POW-28, POW-60). The headline: `3.25 kW against 2.71 kW  1.26 MJ stored`.

### 21.3 Delta-v in the staging stack

Under each stage, as the old stack read: `Δv 2,887 m/s  total 2,887 m/s  TWR 0.46` (STAGE-60): its own delta-v, what is left from its ignition on, and thrust-to-weight at ignition, dashes for a stage that burns nothing. The craft's in all is in the section headline and beside "Fires first" (STAGE-61). A craft the server cannot burn says "No Δv:" and the server's reason above the stages, and shows no figures (STAGE-52). The 15-stage `large` fixture fits a 1080p rack in compact density.

### 21.4 Part information

A card of what a part definition is, from `CATALOG.parts` (`craft/part-info.ts`, `components/editor/PartInfoCard.svelte`): the title, what it is in words (an engine by its class), up to three headline figures set large (the figures a player compares), dry mass, then a group per thing it has, and one line naming what the catalogue does not carry yet for that part. It opens from the right-click part menu ("Part information") in the rack under the craft bar, so it follows the UI scale and needs no placement. The card knows nothing of where it is shown: the parts-list hover can host it once the client reports which entry is pointed at.

### 21.5 What waits on the server or the client

| Rule | What | Missing |
|---|---|---|
| EDIT-36, ENG-22 | The card on pointing at stock's parts list | The client's report of which parts-list entry is pointed at (a pointer topic, by part name). |
| EDIT-36 | Manufacturer, description, cost; a battery's rate; a fuel cell's reactant rates; whether a panel tracks or unfolds; an RTG's half-life and heat; a wheel's torque; a decoupler's impulse and crossfeed; a tank's own loadout and flow rate; crew seats, command store; antennas, radiators, data storage, docking ports | Fields on `PartInfo`. |
| POW-18, POW-61 | The priority class of a consumer | A class on `PowerDevice`; the UI maps kind to class meanwhile (DEC-141). |
| POW-26 | Wheel, ion engine, radiator pump and landing-leg rows in flight; the OKTO2's command store | Those devices simulated (POW-22 to POW-24, command and control). |
| STAGE-40 | Delta-v per stage in flight | A flight staging topic. |
| ENG-26 | An engine's class on the craft's own rows | `class` on `CraftPart`. |

### 21.6 Not verified

Nothing here has been seen in the game. In particular: the flight rack's merge of the mod's sections with the server's power, the part menu's new item in Dragonglass's context menu, and the real figures of stock parts in every row at the game's UI scales. The mock's previews are a simplification (its upper stages read zero in some fixtures); the real server's figures were checked only through the tests.
