# Nova UI design

This document describes how the Nova UI looks, how it is organised, and why. §16 is the vessel view: the one component that shows a vessel in every scene. §14 is the tracking station's scope; §15 is a future direction for it. §17 is the staging stack, §18 the tank loadout editor and §19 the craft bar and craft browser, all Nova's own, on nova-server's craft document. §20 is the editor built on that document, and §21 the power section, the editor's previews and part information.

Component names refer to `ui/apps/nova/src/`: tokens in `theme/`, primitives in `ui/`, the vessel view in `components/vessel/` with its model in `vessel/`, the rest of the flight HUD in `components/flight/`, and the shapes nova-server serves to the UI in `design/`.

## 1. What the design must do

- **Colour means status and nothing else**, so that a glance can tell a problem from decoration (§2).
- **Every word is readable**: few sizes, none under 11 px (§5), and a UI scale that keeps them so at 4K (§8).
- **Answer "am I OK?"**: a summary of the vessel, and when anything will run out, which the simulation knows exactly.
- **Show every vessel**, not only the one being flown: background multi-mission play needs a place for a second mission (§7).
- **Take little of the screen**: panels sized to their content, nothing across the whole of an edge.
- **Fetch nothing at run time**: the fonts are bundled.
- **One language in every scene**: the main menu, the editor and R&D share it.

The rack is a place (right edge, resizable, collapsible), sections are accordions with a summary in the header, there is a single control primitive with a pending state, a view is fed a model by an adapter, and the science instruments are drawings.

## 2. Principles

1. **Dark cockpit.** When nothing is wrong, nothing is coloured. A healthy vessel is white text on dark panels and the eye passes over it. This is the convention of airliner flight decks, and it is what makes a single amber tile visible from the corner of the eye.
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
│ [stages][navball]                                                     │ ▸ Propellant …   │ │
└──────────────────────────────────────────────────────────────────────────────────────────┘
```

**Top left: time.** Universal time, warp, mission clock of the vessel being flown, and the fleet button with counts of vessels in warning and caution. As wide as its content. Warp lights magenta while engaged: it is a state the player set and must not forget.

**Top centre: the annunciator.** Absent unless a warning or caution somewhere in the fleet is unacknowledged. It names the vessel, what happens and when. "Show" brings that vessel into the rack; "Acknowledge" removes the entry from the annunciator only. A new entry blinks three times and holds.

**Left: the fleet panel** (§7). Closed by default.

**Right: the rack**, which is the vessel view (§16) at full depth in a resizable, collapsible frame. It shows the vessel being flown unless another is picked from the fleet panel. A banner then says which vessel is being flown, with "Back" and "Fly this".

**Bottom left: navball, tapes and staging.** The navball and tapes are Dragonglass's instruments, their accent the "engaged" green. The staging stack is Nova's (§17), in its live mode.

## 4. Editor, R&D, main menu

- **Editor.** The vessel view again, in its design mode (§16.5), fed by the craft being built. Its Staging section is Nova's staging stack (§17), from nova-server's craft document. The tank loadout editor (§18) is an instrument of its propulsion section, on the same document. The bar that shows how a tank is divided keeps one hue per resource: it is a composition diagram, the one place where telling resources apart by colour is the point.
- **R&D.** Full screen, opaque. Body tree with completion on the left, detail on the right. Long-term study cells fill with brightness proportional to fidelity; the selected cell is ringed cyan.
- **Main menu.** The Nova mark in the UI's face and white. One entrance animation, then still.

## 5. Visual language

Tokens are in `theme/nova-tokens.css` as `--nv-*`. The file also re-points Dragonglass's tokens (`--fg`, `--accent`, `--bg-panel`, …) at them, so views built on Dragonglass's tokens follow the language.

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

**Type.** One family: B612, commissioned by Airbus for cockpit displays. Tabular figures by default, open counters, distinct `0 O`, `1 l I`. Two weights. It is bundled (inlined, about 46 kB) and nothing is fetched. Sentence case throughout; the three-letter tile codes are the one set of upper-case labels. Resource codes use subscripts everywhere (LH₂, N₂H₄, CH₄).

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
| `ui/UnitRow`, `FlowList` | A producer or consumer, or a group: lamp, name, count ("3 of 4" when some are not running), note, value, action button. Short of room, the note is cut before the name. Supply and demand totals are drawn as bars on one scale that start at the same place, whatever their labels; the part of demand that supply does not cover is hatched, not amber, because a battery may be covering it. A flow with no unit (experiments, antennas) is rows with no figures and no total. |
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
| `staging/StagingStack` | **The staging stack** (§17): stages in firing order from a `StagingModel`, editable in the editor (`design`) and in flight (`live`). |
| `vessel/VesselViewLayer` | The view for what the player points at in KSP's own UI: a glance beside the thing hovered, and the selected vessel docked (§14). |
| `common/AccordionSection` | A section: title, status mark, headline. |
| `SideRack` | The frame for a docked full view: content height, resizable, collapsible. |
| `fleet/FleetList` | The fleet on a shared time axis: rows, optional groups, quiet vessels folded. The flight panel uses it flat; the full tracking station (§15) uses it grouped. |
| `ui/TextField`, `ui/Segmented`, `ui/Refusal` | A text input, a one-of-few choice, and the line that reports a refused command. |

**The horizon** is the one new instrument. It is a strip with a logarithmic time axis from ten seconds to a year, with a mark for every notice. The left third is the next ten minutes; "in forty seconds" and "in two hundred days" share one line. Marks drift left as their time approaches and a mark at the left edge is happening. It appears in the rack for one vessel and in the fleet panel as one row per vessel under a shared axis, where it becomes a timeline of the whole programme.

## 7. Many vessels

The fleet panel lists every vessel, most urgent first. Rows, order and folding are defined once (`design/fleet.ts`) and drawn by `fleet/FleetList`, so every place that lists the fleet agrees about what is urgent.

- A vessel with a caution or warning has two lines: name and situation, then when and what.
- A vessel with only advisories or plans has one line and its marks on the strip.
- A vessel with nothing coming is folded into "N quiet vessels" at the bottom. A fleet with forty relays costs one row.
- Clicking a row shows that vessel in the rack. It does not switch to it. Controls in the rack work on whichever vessel is shown, because the server runs them all.

Severity belongs to the simulation, not the UI. A forecast carries the lead times at which it becomes a caution and a warning; the UI only compares them with the clock. A battery draining toward an eclipse exit that will save it is not a caution, and only the server knows that.

## 8. Scale

- **Small vessel.** A probe's rack is a short card with four live tiles and three empty slots.
- **Large vessel.** A station of 1,012 parts, 38 batteries, 24 arrays, 34 tanks and 9 crew is seven lines with every section closed. Fully open it scrolls.
- **Density.** Comfortable (22 px rows) or compact (18 px), a setting.
- **UI scale.** Proportional to viewport height by default (1080 is 1×), or a fixed number, a setting. Applied with CSS `zoom` on each Nova root, which scales layout and hit-testing together.

## 9. Data the design needs

`design/model.ts` defines the shapes.

| Need | Topic (topic-protocol §5.1) | Notes |
|---|---|---|
| Fleet list: name, kind, situation, body | `VESSELS` | |
| Per-vessel identity, orbit, launch UT | `VESSEL_SUMMARY`, `VESSEL_ORBIT` | |
| Stores as `Ramp`s, grouped by resource, with members | `VESSEL_TANKS`, `VESSEL_POWER`, life support | The UI can group; a server-side aggregate avoids sending 1,000 parts to show seven tiles. |
| Producers and consumers grouped by kind, with state and a note | `VESSEL_POWER`, `VESSEL_THERMAL`, … | The "why" (starved, saturated, no sun) must come from the solver. |
| **Notices**: conditions, forecasts with escalation lead times, planned events; for every vessel | `NOTICES` (world scope) | The largest addition. Forecasts fall out of the solver's event queue. |
| Reserve levels per store | Player setting, server-stored | Open. |
| Commands addressed to any vessel | §8 of the protocol | Vessel-addressed. |
| Switch vessel | A game-level command | |

## 10. Cost

The page is an offscreen Chromium composited into the game frame, with a transparent background.

- **No `backdrop-filter`.** It has no pixels to sample. No blur, no `filter`, no `mix-blend-mode`, no box-shadow blur anywhere, and no grain overlay.
- **One timer at 4 Hz** advances simulation time for interpolated numbers. Nothing runs per frame. The timer idles while the page is hidden.
- **Gauges move by transform**, rounded so the DOM changes only when the bar would move a tenth of a pixel. Horizon marks are rounded to 0.2% of the strip, so a mark a day away updates every few minutes.
- **Closed sections are not mounted.** The vessel view does not grow with part count until a group is opened, and then by eight rows at a time.
- **One set of subscriptions per vessel**, shared by every section. The model is rebuilt only when a frame arrives; numbers move from the clock.
- **Fonts**: 46 kB inlined once; nothing is fetched.
- No animation runs indefinitely.

## 11. Open design work

- The R&D tech tree is not designed.
- What else the live staging stack shows in flight (what has fired, time to burn-out) is not designed (§17.5).
- The map view has the vessel view at a glance and in summary (§14) and nothing else.
- B612 lacks subscript digits, Δ and arrows; those glyphs come from a system fallback font.

## 12. Backdrops the design must hold against

The UI must read at 1080p, 1440p and 4K over four backdrops: black space with a sunlit hull, the day side of a planet from orbit, a launch pad at noon (the hardest case for contrast), and a night ascent with an engine plume.

## 13. Decisions for the owner

1. **Calendar.** Durations use the Kerbin 6-hour day, while boil-off is per Earth day of 86 400 s (TANK-19, DEC-12). Whether other rates should follow one calendar is open.
2. **Inspecting and commanding a vessel you are not flying.** The design assumes yes: it is what background play means. It needs commands to be accepted for any vessel, subject to comms.
3. **No resource colours.** Resources are told apart by code (LOX, LH₂), not hue, outside the editor's split bar.
4. **No brand colour.** The Nova mark on the main menu is white, not orange.
5. **Who sets severity thresholds.** The design has the server attach lead times to each forecast. Defaults, and whether the player tunes them per vessel, are open.
6. **Acknowledge** hides a notice from the annunciator for the session only. Whether it should persist, or snooze, is open.
7. **Default UI scale** is proportional to screen height. The alternative is 1× everywhere with a manual setting.
8. **The vessel view is 400 px wide**, to fit level, amount, rate and time on one line. The rack can be dragged wider; a card cannot.
9. **Tile set and order**: PWR, PRP, THM, LSS, COM, CRW, SCI. Fixed positions mean adding one later moves the others.

## 14. Tracking station: the vessel view over the stock UI

### 14.1 Scope

The tracking station stays KSP's own: its vessel list, its map, its Fly, Recover and Terminate buttons, its warp controls, showing Nova's vessels. Nova adds one thing over it: the vessel view (§16), at a glance for the vessel the player points at and in full for the one selected. A full replacement is a future direction (§15).

### 14.2 The rule for anything near the map

**Nova never tracks a moving 3D position.** The page is rendered in another process and composited into the frame, so anything pinned to a vessel icon trails the camera by a frame or more when the player pans or zooms. The game draws everything that lives in 3D: planets, orbit lines, icons and the labels on them. Nova's panels sit at fixed screen positions. The only link between the two is *which vessel* is hovered or selected. No leader lines, no markers on the map, no per-frame positions on the wire.

### 14.3 What it is for

The stock list says a vessel's name, type and mission time. The stock map says where it is. Neither says whether it is all right, or what happens to it next. The glance answers those two questions in the third of a second the pointer rests on a vessel while sweeping across twenty. Selecting the vessel shows the same thing with everything under it: what each subsystem says, and each one opened to its stores, its equipment and its controls. It is the view the player knows from flight, because it is the same component (§16).

- A glance is 400 px wide and as tall as its content: about 130 px for a quiet relay, about 370 px for a large station. It takes no pointer input. Every click belongs to the stock UI under and around it, and nothing in it is cyan.
- The selected vessel's view takes the pointer: its sections open and its buttons work.

### 14.4 Where it goes

Placement is a pure function of rectangles (`design/place.ts`).

- **Hovering a list row:** to the right of the stock list, its top on the row's top. Sweeping down the list moves the card only vertically, in row steps, beside the row being read.
- **Hovering a map icon:** beside where the pointer was when the hover started: right, else left, else below, else above, else a diagonal. If the icon then drifts (warp, camera), the card does not follow it.
- **An icon under a Nova panel that takes no pointer** (the summary docked in the flight map) can still be hovered. The card then goes beside that panel, not over it.
- **Never over** the thing hovered (the anchor includes stock's own caption label beside the icon), never over a stock widget, always fully on screen. Stock's widgets are not hard-coded: the mod reports their rectangles (`keepOut`), because their size depends on stock's UI scale.
- **The selected vessel** docks in a fixed column on the right edge (`placeDockSlot`). The column depends on the screen and on stock's widgets only, never on the vessel, so the view does not move from one selection to the next; it grows down the column and scrolls inside it. Two columns are tried, flush with the edge and stepped left of a narrow widget on it (the KnowledgeBase tabs), and the one with the taller clear span is used. A stock panel opening in the column shortens it (`keepOut` changes) and the view stays clear.
- Pointing at another vessel shows its glance beside the docked view, which is how two vessels are compared. Pointing at the selected vessel adds nothing.

Timing: the first card appears after the pointer has rested 70 ms, so crossing an icon on the way elsewhere shows nothing. Once a card is up, moving to another vessel swaps it at once. Leaving holds it 120 ms so the gap between two rows does not blink. No fades: the only motion is the card being there or not.

### 14.5 One layer, two scenes

One layer, `VesselViewLayer`, serves the tracking station (where it is the whole of Nova's UI) and the flight HUD's map view. It renders nothing until the mod reports a hover or a selection.

In flight the rack already holds a full view, so the vessel selected in the map docks at *summary* depth (headlines, no input, no chevrons) on the right edge under a short rack or beside a tall one, and "Show" in the fleet panel brings it into the rack. A vessel the rack is already showing gets no card. Cards keep clear of everything Nova and Dragonglass have on the flight screen: the rack, the docked summary, the time bar, the annunciator, the fleet panel, the staging stack and the navball. Panels are 92% opaque, so one over another shows both.

### 14.6 What it needs

**From the mod, through Dragonglass.** The contract is at the end of `src/design/model.ts`.

- The tracking-station scene is mapped to Nova's tracking entry: `topic.SetOverride("TRACKSTATION", "@nova/tracking")` in `NovaUiOverrideAddon`.
- A topic `NovaVesselPointer`, wire `[hovered, selected, keepOut]`:
  - `hovered`: `[vessel, source, x, y, w, h]` or `null`. `vessel` is the server's uint32 id. `source` is 0 for a map icon (`MapNode` hover) or 1 for a list row (`TrackingStationWidget.OnMouseEnter`). The rectangle is captured **once, when the hover starts**: the icon with its caption, or the row. `[cursorX, cursorY, 0, 0]` is accepted.
  - `selected`: uint32 (`SpaceTracking.SelectedVessel`), 0 for none. No position.
  - `keepOut`: `[x, y, w, h][]`, the stock widgets on screen (the list panel, `FlyButton` / `DeleteButton` / `RecoverButton` / `TrackButton`, the clock and warp widget, `LeaveBtn`, the application launcher, the KnowledgeBase tabs and panel).
  - Units: CSS pixels of the page, origin top-left.
  - Sent on change only: a hover starts, moves to another vessel or ends; the selection changes; the widgets move. Never per frame.
- Published in `TRACKSTATION` and in `FLIGHT` while the map is open.
- Open: whether `MapNode` hover and the list's `OnMouseEnter` are convenient to observe from the mod, and whether stock's caption rectangle is available when the hover starts.

**From Dragonglass:** nothing new declared. No stock UI is hidden, so no capability is needed. The docked view is clicked, so the page receives the pointer where the view is and passes it through to KSP everywhere else.

**From nova-server:**

| Need | Topic |
|---|---|
| Name, kind, situation, body, crew, fault | `VESSELS` entry (`VesselEntry`) |
| Notices for the vessel | `NOTICES` (`Notice`) |
| Tiles and stores at a glance | `VESSEL_SUMMARY` (`VesselSummary`), subscribed for the hovered vessel only |
| Orbit line | `VESSEL_ORBIT` (`OrbitSummary`) |
| The selected vessel's sections | The subsystem topics: tanks, power, thermal, life support, comms, crew, science |

A vessel whose resource simulation has stopped shows that as a warning, at every depth.

### 14.7 Cost

Nothing is mounted while nothing is hovered or selected. Placement runs when a hover starts and when a card's size changes; nothing runs per frame and no position arrives per frame. Numbers follow the 4 Hz clock like the rest of the UI. A hover costs no subscription beyond the fleet list and the hovered vessel's summary; the selected vessel holds its subsystem topics while it is selected. No animation.

### 14.9 Decisions for the owner

1. **Selecting a vessel shows its full view**, with controls. The alternative is a read-only pinned card.
2. **Where it docks:** a column on the right edge, stepped left of the KnowledgeBase tabs when that gains height. At 1080p this covers a 400 px strip of the map from below the launcher to above the Fly button. The alternative is flush right under the tabs, which is a third shorter.
3. **Four stores, three notices** at a glance. More makes the card a panel; fewer hides a second problem.
4. **Controls in the tracking station.** The selected vessel's view takes clicks in its column. Stock's own clicks on the map do not reach what is under it. The alternative keeps every Nova surface here inert.
5. **70 ms before the first card.** Zero feels more immediate and flickers when crossing the map.

## 15. Future direction: a Nova tracking station

The owner's decision (2026-12-10) is the vessel view over the stock UI first (§14), and to expand to this later if needed.

### 15.1 The idea

The tracking station as mission control for the programme, with three panels answering one question each, and the game's map between them untouched.

- **Left, where is everything.** The flight HUD's fleet panel with the folds undone: the same `FleetList`, grouped by body (home system first, moons under planets, fixed order), by mission, or flat by urgency. Search matches name, kind, situation, body and mission, all words required ("relay duna"). Scope: needs action, scheduled, all. Debris is left out unless asked for.
- **Bottom, when does it happen.** The programme's horizon: every notice of every vessel on the one log axis, with a magenta line where warp will stop. Under it, the list of what warp stops for, in the order it will stop. Warp to next stop, warp to any entry, pause, manual rate.
- **Right, what is this one doing.** The vessel view (§16) for the selected vessel, in full, with two things this scene adds to it: Fly, Rename, Recover, Terminate under the identity lines, each pending until answered and showing the server's words if refused, and an alarm on each coming notice.

### 15.2 Scaling

Three levels of presence, the same in every group: a vessel with a caution or warning is named even while its group is closed; a vessel with something scheduled is shown while the group is open; a vessel with nothing coming is a count. A closed group keeps its place on the timeline, its strip carrying every mark of every vessel in it. 43 vessels fit one screen open; 217 vessels are 20 group lines and the 4 vessels that need action.

### 15.3 Time

"Needs attention" is defined once (`attentionUt` in `design/model.ts`): a forecast escalating to warning always stops warp; escalating to caution, a planned event's lead time arriving, and advisories stop it according to three switches; an alarm the player set on any notice always does. The stop line on the strip makes the rule visible as a place in time before anything is pressed.

### 15.4 What it would take

Measured against §14, which needs one mod topic and three server topics.

| Piece | Server | Mod | Dragonglass | Can ship over stock? | Effort |
|---|---|---|---|---|---|
| Fleet list (grouped, searched) as a Nova panel | `VESSELS` fields as §14, `NOTICES`, a body catalogue | none | none, if it sits beside stock's list; a capability to hide stock's list if it replaces it | Yes, but two vessel lists on one screen is worse than either. Sensible only once stock's is hidden. | Small |
| Selecting a vessel from Nova's list | none | an op: select and focus a vessel by id (`SpaceTracking.SetVessel`, `PlanetariumCamera.SetTarget`) | route the op | Yes | Small |
| Programme horizon and the stop list, read-only | `NOTICES` with lead times | none | none | **Yes. The cheapest large gain: a strip along the bottom, clear of stock's widgets, that shows what is coming across the fleet.** | Small |
| Warp to next stop, warp to an entry | Stop rules and enforcement; `WARP` topic; commands | carry out the rate changes (KSP is the time master); stock's warp widget coexists and shows the rate | none | Yes: stock's widget keeps working beside it | Medium. The server owns warp limits (`WarpLimit` in the architecture). |
| Alarms on notices | store the flag; include it in the stop rule | none | none | Yes | Small, after the above |
| The selected vessel's view | `VESSEL_SUMMARY`, subsystem topics | none | none | Yes: §14 already has it | None beyond §14 |
| Fly, Recover, Terminate, Rename from Nova | the commands; refusal reasons | scene change on Fly | none | Stock's buttons already do the first three. Only Rename, and refusal reasons, are new. | Small each |
| Replacing stock's widgets altogether | `RequestScene` from the UI | hide `SpaceTracking`'s canvas, keep the map and its input | a `tracking/ui` capability | No: this is the step that is all or nothing | Medium, and the only risky piece: stock's list also drives map filters and object types Nova does not model (asteroids, flags). |

**Per-frame positions.** Nothing in this design uses a projected position: selection is by id in both directions and nothing is drawn on the map. Status marks pinned to map icons are excluded by §14.2. If warnings should be visible on the map itself, the game must draw them (the mod tinting or badging a `MapNode` from server state), not the page.

**Order that would make sense:** the vessel view over stock (§14); then the read-only programme horizon over stock; then warp-to-next-stop, which is where background multi-mission play is most felt; then, only if stock's list has become the weak part, the replacement.

## 16. The vessel view

### 16.1 One view

There is one component, `components/vessel/VesselView`, drawn from one model, `VesselViewModel` (`src/vessel/view-model.ts`), at one of three depths. Every scene that shows a vessel shows it. Separate presentations per scene (a flight rack, a tracking-station card, an editor panel) would share primitives and nothing else: several layouts and several data models for one vessel.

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

Each depth is the one before it with more below. Nothing is rearranged on the way down, so what was read at a glance is still where it was after the vessel is selected, and the tracking station's selected vessel is the flight rack.

### 16.2 The depths

| Depth | Adds | Pointer | Where |
|---|---|---|---|
| `glance` | Identity; tiles; horizon and the three most urgent notices; the four stores that matter most, then a count. | None. The game under it keeps every click, and nothing in it is cyan. | The card beside a vessel pointed at in the stock tracking station or the flight map view. |
| `summary` | One headline per subsystem: its usual figure, or what is wrong and when. No chevrons, and titles are not indented for one. | None. | A vessel selected in the flight map view, docked beside the rack. |
| `full` | Each subsystem opens to its body. A notice or a lit tile opens the section it is about. What to do about a caution or warning is written under it. | Yes. | The flight rack; the vessel selected in the tracking station; the editor; the full tracking station (§15). |

A full view with every section closed is the summary with chevrons. Sections start closed, because the lines above them have already said what is running out; which are open is remembered per scene.

The key stores are chosen the same way everywhere (`design/summary.ts`): those a caution or warning points at, then those running out soonest, then the emptiest. A store where rising is the trouble (cabin CO₂, a temperature, a data store) ranks by how full it is.

The view draws no frame. Flight, the editor and the full tracking station put it in `SideRack`; `VesselViewLayer` puts it in a card. The frame, the depth and two optional slots (a banner under the identity lines, an action at the end of each notice) are all a scene chooses.

### 16.3 The model

`VesselViewModel` is the vessel as `design/model.ts` defines it for nova-server (`VesselSummary`: identity, orbit, and per subsystem its stores, flows and facts), and beside it what a view needs that a server summary does not carry:

| Field | What |
|---|---|
| `vessel`, `notices`, `ut` | The vessel, its notices most urgent first, and the UT its ramps are sampled at. |
| `mode` | `live`, or `design` for a craft in the editor (§16.5). |
| `forecasts`, `loaded` | Whether an empty notice list means "nothing is coming" or "not known"; whether tiles are still on their way (the tile row is reserved while they are). |
| `extras[subsystem]` | The line under a store row (a tank's cooler, a data store's files), the instruments, and which parts each row stands for, so pointing at a row lights them in the scene. |
| `extraSections` | Sections that are not one of the seven (editor staging). |
| `unserved`, `unservedBy` | Subsystems the source cannot describe, named in one line so their absence is not read as "none". |
| `control(id, value?)`, `highlight(parts)` | How a button, a throttle and a hover reach whatever is behind the model. |

Adapters build it (`src/vessel/adapters`). No view knows which is in use.

| Adapter | Source | Used |
|---|---|---|
| `world` | A vessel of the fleet state (`design/hud`): from nova-server's `VESSELS`, `NOTICES` and `VESSEL_SUMMARY`. For the one vessel shown in full it adds `server`. | Glances, summaries, the fleet. |
| `server` | The subsystem topics for one vessel (`VESSEL_TANKS`, `VESSEL_POWER`, `VESSEL_STRUCTURE` and the others). Ramps are passed through, so the model changes only when a frame arrives. | The flight rack; the tracking station's selected vessel. |
| `editor` | nova-server's craft document, its previews and the catalogue (§20): identity, propulsion (tanks at their starting amounts, engines at rated thrust and Isp, the craft's mass), power at rated figures (§21.2), staging, the craft bar. | The editor. |

Where two sources describe the same thing they give the same rows, numbers, tiles, headlines and key stores: batteries become one EC row, tanks one row per resource, identical units one group, and the power headline is worded once.

### 16.4 Sections

Every subsystem body is the same things in the same order (`VesselSection`): stores, supply and demand on one scale, facts, then instruments.

| Section | Stores | Flows | Facts and instruments | Controls |
|---|---|---|---|---|
| Power | EC, opening to each battery | Supply: solar arrays, RTGs, fuel cells. Demand: avionics, ion engines, reaction wheels, cryocoolers, radiator pumps, lights, landing legs. | | Extend / Retract per array and for all; Start / Stop test load; cooler stage |
| Propulsion | Tanks by part or by resource (TANK-48), a cooler line under a cooled tank | Thrust: engines (§16.4.1). Ion engines. | Reactor instrument: core temperature against idle, operating and limit, and the throttle. Editor: the tank loadout editor. | Start / Stop per engine; Start reactor; throttle (drag); Reset trip; cooler stage |
| Thermal | Temperatures toward their limits (RTG, ion core, reactor core), with time to the limit where the rate is known | Rejection: radiators. Heat load: RTGs, ion engines, cryocoolers. | | Extend / Retract radiator; cooler stage |
| Comms | A probe's stored commands | Commands in and out. Antennas. | Link; and while there is one, link rate, slowest hop, signal to noise. With no link, "Link: None". | Extend / Retract antenna |
| Crew | | | One line per kerbal: trait and part | |
| Science | Data storage, opening to each store with its file count | Experiments | The atmosphere and long-term-study drawings with what is covered; the goo chamber | Start / Stop experiment; View files; goo cover |

Life support is a section like the others, with the same parts in the same order.

A cryocooler is three things, so it is in three places with one control: a line under its tank, an electrical load, a source of heat.

Controls keep the rule of §2: the lamp is the state, the button is the action. A button is dashed while its command is pending, until the server answers; a refusal is shown in the server's words.

**What the shared rows do not show**, and why:

- *Current against maximum on one line* (`0.50/1.20 kW`). A row has one value. The maximum is in the note (`of 1.20 kW`) when the unit is producing less than it could.
- *Per-row gauges that are not stores*: the fuel cell's reactant manifold, the reaction wheel's energy buffer, the RTG's decay. They are not store rows: they are words in the note (`buffer 71%`), or a level under the row (§21.1: a cell's reactants, an RTG against new).
- *The reaction wheel's torque power and the sign of its buffer flow.* The row says `turning` and the buffer level.
- *The command ledger's chevron lanes* (magnitude as one to five arrows) and the raw link allocation shown beside the effective inflow. The flows are bars on one scale; the allocation is the capacity track behind the inflow bar.
- *The ion engine card*: paired EC and xenon satisfaction bars, and waste against rejected heat as a tile. Satisfaction is in the note; heat is in Thermal.
- *The reactor's coloured temperature zones.* The bar has marks at idle, operating and limit and no colour: a core past its limit is for the simulation to raise as a notice.
- *Signal bars* for the link. The tile and headline carry the percentage.
- *Trait letters* in tinted pills for crew. The trait is a word.
- *Part icons* on every row.
- *Per-resource colour* on cooler rows (§13, decision 3).

#### 16.4.1 Engines in flight

**ENG-20 (presentation) · Inherited.** In flight every engine has a row: its name, its state in a word (burning, flamed out, idle, off: ENG-20), a Start / Stop control (ENG-11), and its thrust now over its rated thrust in kN.
Source: old UI `prp/PrpView.svelte` (`engineLabel`: BURN, FLAME, IDLE, OFF; Start / Stop on each engine row).

**ENG-21 (presentation) · Inherited.** For each engine the player sees the propellant it can still reach, per propellant, as the amount left over the capacity of all the tanks it draws from (ENG-21). Engines that draw from the same tanks are shown as one group.
Source: `Nova/Telemetry/NovaEngineTopic.cs` `RebuildStructure`; `Nova.Core/Telemetry/EngineFrameFormatter.cs`.

### 16.5 The editor is a mode

A craft being built has no rates, no forecasts and nothing to switch. That is `mode: 'design'` in the model, and the view differs in exactly these ways:

- The horizon and notices give way to one line: "Rated figures. Rates and forecasts begin at launch."
- Flows show rated figures (an array's rated output, a wheel's rated draw). Stores show what is loaded: batteries full, tanks as filled. Rate and time columns are blank and their captions are dropped.
- There are no control buttons. The craft is configured by the tank loadout editor (an instrument of Propulsion), the staging stack and the part menu.
- Nothing is amber or red but "Cannot launch" (EDIT-28, below). A tank loaded empty is dim: it is a choice, and there is no simulation yet to say otherwise.
- It shows what the craft document, its previews and the catalogue describe (§20.1): the craft's name and part count; staging (§17), with each stage's delta-v and thrust-to-weight; propellant and the tank loadouts; engines; the power budget at rated figures; and comms (antennas, their reach, command). Thermal needs a solver; crew and science need a flight.
- Its kind reads "Design".
- An empty craft is not a fault and gets no colour. Detached parts are counted in one grey line under the staging stack (§17.3).

**EDIT-28 (presentation) · Provisional.** When a launch would be refused (EDIT-28), the vessel view says "Cannot launch" and the server's reason, at its top: the one amber line a design has (DEC-52).
Source: chosen while building. Open: DEC-52.

### 16.9 Decisions for the owner

1. **Key stores at every depth.** The alternative makes the glance a different arrangement of the rack.
2. **Sections closed by default**, in flight too. This puts the controls one click away. The alternative is Power open in flight.
3. **Engines and tanks in one section** called Propulsion, under the PRP tile.
4. **A map-selected vessel in flight docks as a summary** beside the rack. The alternatives: it replaces the rack's vessel (intrusive when all the player did was set a target), or nothing.
5. **Derived time left without a forecast.** Where a source reports a level and a rate but no forecast, key stores show a time left ("4m 10s") from them. That is arithmetic on reported numbers, not a forecast, and it raises no caution. The alternative shows no time until the server forecasts one.
6. **The reactor's uncoloured temperature bar** (§16.4).
7. **Consumer kinds in `VESSEL_POWER`.** Rows group consumers by kind (avionics, wheels, coolers, lights) and say why a unit is not running. That needs a kind, or a label, and a per-kind note on each `PowerDevice` (§9), so that every source gives the same rows.
8. **What the PRP tile says.** Percent of the emptiest propellant, or Δv when the vessel reports one, with no unit (`1.8k`): the tile is 42 px wide inside, which does not fit a unit. Pick one: always percent, with Δv in the headline; or Δv with the tile's code reading `Δv`.

## 17. The staging stack

Staging is Nova's own (STAGE-1). The stack shows and changes the firing order that the server holds, in the editor and in flight; it reads nothing of KSP's staging and sends nothing to it. In the editor the order is in the craft document (`EDITOR_CRAFT`, topic-protocol §5.4), in flight in the vessel's staging topic (`VESSEL_STAGING`), and the UI changes it with five commands.

### 17.1 What it shows

```
› Staging                         4 stages  Δv 4,750 m/s
  Fires last                             [Add stage]
  4 │ ▽ LV-909 "Terrier" Liquid Fuel Engine
    │   Δv 1,203 m/s  total 1,203 m/s  TWR 0.84
  3 │ ═ TD-12 Decoupler
    │   Δv —  total 1,203 m/s  TWR —
  2 │ ═ TT-38K Radial Decoupler                   ×4
    │   drops FL-T400 Fuel Tank ×4, also feeding what stage 3 drops
    │   Δv 1,460 m/s  total 2,663 m/s  TWR 1.12
  1 │ ▽ RT-10 "Hammer" Solid Fuel Booster         ×4
    │ ▽ LV-T45 "Swivel" Liquid Fuel Engine
    │   Δv 2,087 m/s  total 4,750 m/s  TWR 1.71
  Fires first                              Δv 4,750 m/s
  Not staged  never fires          (only when there are such parts)
  3 parts detached. They keep their place in the order and return to it when attached again.
```

**STAGE-27 · Provisional.** The stack is drawn like the rocket: the stage that fires first (stage 1) is at the bottom, and each end says which it is in words ("Fires first", "Fires last"). A stage's number is its place in the firing order (STAGE-26).
Source: DEC-49 (numbering). Open: DEC-155 (which way up).

**STAGE-28 · Inherited.** A stage lists its parts, each marked by kind: engine, decoupler, or both; a solid motor's mark is filled in. Symmetry counterparts that share a stage are one entry, with a count ("×4"). Within a stage, decouplers come first, then engines, then the rest.
Source: `Nova/Telemetry/NovaStageTopic.cs` `BuildPartsByStage`, `ClassifyKind`, `ComparePresentation`, `BuildCousinsInStage`. Open: DEC-50.

**STAGE-31 (presentation) · Provisional.** A symmetry group whose members are in different stages is an entry in each stage, saying how many of the whole ("×3 of 4", "1 of 4").
Source: DEC-158.

**STAGE-39 · Provisional.** The stack is a section of the editor's vessel view. Closed, it says in a few words what is there: "4 stages", "3 stages, 1 not staged", "Nothing to stage".
Source: DEC-51.

- **A stage is a block; its parts are rows** in the rack's row pitch, with the full title. A name is read faster than a glyph is decoded, and the rack is 400 px wide. Titles longer than the row are cut with an ellipsis and given in full on hover.
- **The kind is a shape** (`StageGlyph`): a nozzle, two bars pulled apart, or both for a part that is both. A solid motor is the nozzle filled in (§18.5). No colour.
- **Symmetry** is the editor's: grouping is never by name alone, and symmetry is trusted only among parts of one definition and kind in one stage.
- **Scale.** A craft of 15 stages and 85 parts that fire is 25 rows, fits a 1080p rack in compact density, and scrolls in the rack otherwise.
- **What a stage drops, for propellant.** Under the parts of a stage that drops tanks, one quiet line names the tanks and what else they are marked to feed (STAGE-43, §18.3.1). It is not a row and cannot be carried. A line that names a feed is a shade brighter than one that does not.
- **Figures.** Under each stage, its delta-v, the delta-v left from its ignition on, and its thrust-to-weight ratio; the craft's in all in the headline and beside "Fires first" (§21.3).
- **Whether the craft can be launched** is said at the top of the vessel view, not in the stack, because it is about the craft (§16.5).

Empty states, each in words: no server address; waiting for the first frame; no craft open; no parts yet; one part that does not fire; nothing on the craft fires.

### 17.2 Changing the order

**STAGE-30 (presentation) · Inherited.** Every change to the order (STAGE-30) can be made by pointer and by keyboard.
Source: Dragonglass `StageTopic.cs` ops `movePart`, `movePartToNewStage`, `moveStage`.

| To | Pointer | Keyboard |
|---|---|---|
| Move a part (or its symmetry group) to another stage | Drag its row onto the stage | Enter on the row, Up/Down to the stage, Enter |
| Put it in a new stage between two | Drag to the edge between them | The same; the places between stages are stops |
| Take it out of staging | Drag to "Not staged" (shown while a part is carried) | Delete |
| Move one member of a symmetry group | Click the count, then as above | G, then as above |
| Reorder a stage | Drag its number | Enter on the number, Up/Down, Enter |
| Add a stage | "Add stage" | The same |
| Remove an empty stage | "Remove" | Delete on its number |
| Cancel | Escape | Escape |

**STAGE-32 (presentation) · Provisional.** "Add stage" adds the new stage, which fires last; the player then moves it. Remove is offered only on a stage that holds nothing, attached or detached; a refused removal is shown with the reason ("the stage still holds 2 parts; move them to another stage first").
Source: DEC-48, DEC-62.

**STAGE-33 · Provisional.** A change to the order is shown only when the server has made it. Nothing follows the pointer while a part is carried: the place it would go is marked, and a line says in words what the drop would do. A refused change is shown in the server's words.
Source: DEC-53.

- **One tab stop.** Arrows walk the stack; Home and End jump.
- **What is carried** is outlined in cyan where it stands; the place it would go is filled (a stage) or drawn as a line (between stages); the line at the top of the stack says it in words: "A new stage: fires between stage 1 and stage 2." All three change only when the answer changes. The page is composited a frame or more behind the cursor (§14.2), so a ghost would trail it.
- **Only places that change something are offered.** Dropping a part on its own stage, or a stage beside itself, is not a target. Pointer and keyboard share one rule for this.
- **One change at a time.** A drop sends one command. The row is dashed and the stack takes no second change until the server's document comes back, which is in the same message as the result. Past 400 ms the top line says "Sent. Waiting for nova-server."
- **A refusal** stays under the stack until dismissed or the next command: "Not done. The stage still holds 1 part; move it to another stage first." The server writes these for the player (titles, no ids). The stack offers nothing it knows would be refused, so one is seen only when the craft changed between the frame and the click. Other failures (connection lost, no answer, a fault) have a sentence each and never blame the player.
- **Opening a symmetry group is for one move.** After it, what stayed joins again. The keyboard stays on the part that moved, whatever row it is in afterwards.
- Hovering a row lights its parts in the scene, through Dragonglass, by the same part ids.

### 17.3 Detached parts

**STAGE-35 · Provisional.** Detached parts are not listed in the stack. A stage whose parts are all detached says how many keep the place ("2 detached parts keep this place") and offers no Remove. One line under the stack counts all detached parts.
Source: `specs/topic-protocol.md` §5.4 (`CraftStage.loose_parts`). Open: DEC-165.

A subtree the player has pulled off is not in the craft, but its parts keep their stages (EDIT-1); the server says how many each stage holds.

### 17.4 The models and the wire

The UI has its own models of the craft: `CraftDoc` (the document), `StagingIntent` (what the player asked) and `StagingModel` (what the stack draws), with no wire types in them. One adapter turns `EditorCraft` into a `CraftDoc` and intents into commands; a change to the contract is an edit there and nowhere else. Building rows from a document and deciding where a carried thing can go are pure functions.

The stack is an instrument of the vessel view's Staging section (`Instrument` kind `staging`), so the editor remains one view of one model.

### 17.5 One stack for every context

**STAGE-40 (presentation) · Inherited.** In flight the stack shows the stages still to fire, which is next, and their parts, with each stage's figures (STAGE-29).
Source: `NovaStageTopic.cs` `CollectStageScalars`.

**STAGE-41 (presentation) · Designed.** Flight uses Nova's live staging stack, and the firing order can be changed from it in flight as in the editor (§17.2).
Source: owner, 2026-12-14 (DEC-150). Open: DEC-154.

`StagingModel.mode` is `design` or `live`. `live` is the same rows and the same changes, built from the vessel's staging topic (`VESSEL_STAGING`), with the bottom caption reading "Fires next". What else it shows in flight (what has fired, time to burn-out) is not designed.

### 17.9 Decisions for the owner

1. **Which way up** (DEC-155). First to fire at the bottom, as the rocket stands. The alternative reads as a list: first at the top.
2. **Stage numbers.** Decided: 1 fires first (DEC-49, STAGE-26).
3. **Rows with full titles, not icons** (DEC-50). The stack is taller than an icon strip and needs no decoding.
4. **Where it lives** (DEC-51). A section of the editor's rack, so the editor stays one view. It is not on screen while the section is closed; the headline is. The alternative is a second panel at the left edge, as in flight.
5. **"Add stage" adds one that fires last** (DEC-62), to be moved. There is no "insert here" button; dragging a part between two stages makes a stage there.
6. **Amber for "Cannot launch"** (DEC-52). §16.5 says a design shows nothing amber or red. This is the exception: it needs action before launch, and the server, not the UI, says so.
7. **A carried row has no ghost** (DEC-53). If the game shows the lag is small enough, a ghost could follow the pointer.
8. **Removing a stage that still holds parts** is refused by the server (DEC-48; topic-protocol §12, Q4). The UI offers Remove only on stages that hold nothing, attached or detached.

## 18. The tank loadout editor

The tank loadout editor is on the server's data: the craft document and the catalogue (`EDITOR_CRAFT`, `CATALOG`, `SetTankLoadout`, `LoadTanksForEngine`; topic-protocol §5.4, §5.5). It holds no tables of resources, densities, cryogenic properties, tier penalties, boil-off physics or engine mixtures: what a resource is and what insulation does come from the catalogue, what an engine burns and which engines draw from a tank come from the document, and whether a loadout fits is the server's to say. The UI keeps one table: each resource's short code and hue, shared with every row of the vessel view; for a resource it does not know, the catalogue's abbreviation is used.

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

**TANK-34 · Inherited.** The editor lists every tank on the craft, one row each: its name, the resources it holds ("RP1 + LOX"), and a percentage: how full the tank starts (what its slices start with over their capacity). Right-clicking a tank in the scene opens its row and brings it into view.
Source: legacy UI `editor/TanksView.svelte` (`mixSummary`, `fillFraction`, `focusPartId`).

**TANK-47 (presentation) · Provisional.** Symmetric tanks that are loaded alike are one row with a count ("×2"), changed as one in one command; a member loaded differently is a row of its own ("1 of 2"), so nothing is changed that is not shown.
Source: DEC-162.

**TANK-35 · Inherited.** Open, a tank shows a bar to scale: each slice by the room it takes (capacity and insulation), with its resource code and its litres, and what is free as a labelled tile with its litres. The bar draws each slice solid as far as it starts filled.
Source: legacy UI `TankRowEditor.svelte` (`footprintOf`, `unused`); TANK-41.

**TANK-40 · Inherited.** The editor shows the mass of each slice's contents and the tank's total.
Source: legacy UI `TankRowEditor.svelte` (`sumMass`).

**TANK-41 (presentation) · Inherited.** Each slice's starting amount is shown and set with a slider, an Empty and a Full button, and the amount in litres (which can be typed) and tonnes, with its share of the slice. The craft's mass at launch, in the vessel view and in the craft browser (§19.2), counts the starting amounts.
Source: legacy UI `TankRowEditor.svelte` (`setContents`, `onFillPointerDown`).

- **The bar** draws each slice in its resource's hue, solid as far as it starts filled and outlined in the hue beyond, its code and litres drawn twice (dark over the solid part, light over the outline, each cut to its part, so the label reads across both), then its insulation hatched in the same hue. Filled against capacity reads at a glance. This is the one place colour means "which resource" (§4). How much of the volume is taken is under the bar.
- **The slider** is drawn as the vessel view's gauge (white fill, quarter marks; cyan where a hand is on it).
- **A slice** is a resource, a capacity, its mass and, for a resource that boils off, an insulation tier. Under the slices: what is free and the tank's volume; the tank's dry, propellant and loaded mass.
- **The propulsion rows above it** are the document's too: one per propellant over the craft, at the starting amounts.

Empty and partial states, in words: no server address; waiting; no craft; no tanks on the craft; the catalogue not yet arrived (the loadout can be read, not changed, and no "free" figure is given because insulation cannot be priced).

### 18.2 Changing a loadout

| To | Do |
|---|---|
| Set a starting amount | Press or drag on the slider; the keys of TANK-57; type the litres; Empty, Full |
| Mark it as feeding another stage | The stage's switch under Feeds (STAGE-43) |
| Set a capacity | Type it; Enter or leaving the field sends it. Escape, or anything that is not a capacity, puts back what the tank holds. |
| Grow or shrink a slice | Drag its right edge on the bar, or focus the edge and press Left / Right (Shift: a tenth of the tank). Only that slice changes, against what is free; the slices after it shift along. |
| Grow a slice into all that is free | Fill |
| Change insulation | Pick the tier (§18.4) |
| Add a resource | Its button after "Add": it takes what is free. Only fluids the tank may hold are offered. |
| Give a slice to another resource | Change, then the resource: the slice's litres are kept. |
| Remove a slice | Remove. The last slice can go too: the tank is then emptied by hand (TANK-39). |
| Fill it with what an engine burns | Balance, on that engine's row (§18.5) |
| Hand it back to the server | Automatic (§18.5) |

**TANK-36 (presentation) · Inherited.** A slice is grown or shrunk by dragging its right edge on the bar, from the keyboard, or by typing a capacity.
Source: legacy UI `TankRowEditor.svelte` `onCapHandlePointerMove`.

**TANK-42 · Inherited.** Each change to a loadout is applied a quarter of a second after the last edit, and a Revert puts back the loadout the tank had when its row was opened.
Source: legacy UI `TankRowEditor.svelte` (the live-apply effect, `revert`). Open: DEC-32.

**TANK-43 (presentation) · Provisional.** The editor does not decide whether a loadout fits. It shows what is free, sends what was asked, and shows the server's reason when a change is refused ("Not done. 3890.0 L with its insulation is more than the 2800.0 L CT-2 Cryogenic Tank has room for"). The refusal is said inside the tank it is about, and that tank opens if it was closed.
Source: DEC-33.

**TANK-57 · Provisional.** The starting-amount slider sends one change when it is let go, and one per key: Left and Right a hundredth of the slice, Shift or Page Up and Down a tenth, Home empty, End full. Within half a percent of either end it lands on that end exactly; otherwise amounts are kept to a tenth of a litre.
Source: DEC-109.

- **Every change sends the whole loadout** and the editor is redrawn from the server's document when it answers. The field shows what the tank holds, never what was typed.
- **One change at a time.** While one is on its way every control of every tank waits; its bar is dashed, and past 400 ms it says "Sent. Waiting for nova-server."
- **Three things are drawn ahead of the server**, all under the pointer, and nothing else is: the edge being dragged (the bar and the capacity follow it, and the command is sent on release), the starting amount being dragged (the slider, the litres and the bar follow it, sent on release), and the tier being pointed at (§18.4).
- Hovering a row lights its parts.
- Any change can be undone from the craft bar (§19): it is a step of the craft's history (EDIT-13).
- Typing in a field does not reach KSP's own key bindings.

### 18.3 Tanks that start empty

**TANK-22 (presentation) · Designed.** An uninitialised tank's row says that it is not loaded.
Source: owner, 2026-12-11 (DEC-10).

**TANK-30 (presentation) · Designed.** There is no list of warnings or notices about a craft. A tank that is not loaded says so in its own row, and the tanks heading counts them ("2 not loaded: they launch empty").
Source: owner, 2026-12-11 (DEC-11). Open: DEC-43 (dim, or a caution).

**TANK-56 · Provisional.** In the editor a tank the player emptied and a tank not loaded yet look different. Not loaded: a grey advisory ring and the reason on its row, and open, a dashed outline reading "Nothing in it yet". Emptied: "emptied by hand" on its row with no mark, and open, the empty bar reading "Emptied by hand" and what would fill it again. Both read "empty" where the percentage would be, and the tanks heading counts each ("1 not loaded: it launches empty; 1 emptied by hand").
Source: DEC-108.

A tank that is not loaded, open, has a paragraph that says why and what would change it:

- *no engine yet*: the craft has no engine that burns from tanks.
- *no engine draws from it*: there are engines, and none leaves the craft in the same stage as this tank. "It is balanced for one when one does, by attaching one or by changing the staging."

Both end "Left like this it launches empty." It can be filled by hand at once: the Add buttons read "Or fill it by hand". Nothing is amber: launching a tank empty may be what the player wants.

An emptied tank (TANK-39), open, has a line saying it launches empty and what would fill it again: Automatic, Reset for a fixed part, or adding a resource. The heading also counts tanks that start part full ("2 start part full").

### 18.3.1 Feed marks

**STAGE-43 · Provisional.** In the editor a tank's marks are set on its row under "Feeds": its own stage first (not a choice), then a switch for each other stage, named by what drops it in the staging stack ("what stage 3 drops", "what is never dropped") with the engines that leave with it, in the order they drain (STAGE-23). A mark that no longer names a stage any part leaves with is listed as feeding nothing, with Remove (STAGE-42). A marked tank's row says how many other stages it feeds ("feeds 1 more"). The staging stack says under a stage what tanks it drops and what else they feed ("drops FL-T800 Booster Tank ×4, also feeding what stage 3 drops").
Source: DEC-108.

- Its own stage is a grey square; each other stage is a cyan switch, filled when marked. A stage is named by what drops it, with its engines under the name, because what a player wants to say is "the boosters' tanks feed the Mainsail", and the engine's name is what they will look for. A line under the switches says how marked tanks drain (STAGE-23).
- A kerolox core on four boosters is set up with one switch on the boosters' row (one command for the symmetry group), and seen in three places: the switch, the boosters' row ("RP1 + LOX, feeds 1 more"), and the staging stack, under the stage that drops them (§17.1).
- A solid motor's grain has no Feeds: it feeds only its motor (ENG-14).
- Marks are numbers on the wire (`leaves_with`, `tank_feeds`); the UI turns them into the stack's stages, and a mark means whatever stage has that number after a reorder, as the server says (STAGE-21).

### 18.4 Insulation

The tiers are a choice of one under each slice that boils off. Under them is what the tier does, for this slice:

```
MLI  Heavy MLI  BAC  ZBO
Zero boil-off                 holds 1718.2 L, hardware 171.8 L
  cooler off   4.320 %/d
  stage 1      0.432 %/d   EC 3.5 W   heat 3.5 W
  stage 2      0.000 %/d   EC 7.7 W   heat 7.8 W
```

**TANK-18 (presentation) · Inherited.** Pointing at a tier, or focusing it, shows what that tier would do before it is chosen: its name, the slice's boil-off, the cooler's electrical power and heat in watts (one line per cooler stage), the litres its hardware takes, and what the slice would hold. With nothing pointed at, the figures are those of the tier the slice has. The tier choice is offered only on slices of a resource that boils off.
Source: legacy UI `TankRowEditor.svelte` (`hovered`, `predictTier`, `cryoSlices`).

**TANK-19 (presentation) · Designed.** Boil-off is written as a percentage of capacity per day to three decimals ("0.300 %/d") and, in flight, also as litres per day.
Source: owner, 2026-12-11 (DEC-12); legacy UI `TankRowEditor.svelte` `fmtFracPctPerDay`, `tanks/TanksView.svelte` `fmtBoiloff`.

- The tier pointed at has its name in cyan. Power and heat are watts for this slice (the catalogue's watts per litre times what the slice would hold). Every figure is the catalogue's (`Resource.insulation`); nothing is worked out in the UI.
- **A change of tier keeps the room the slice takes.** What it holds becomes what that room holds under the new tier (1 800 L under BAC is 1 718.2 L under ZBO); no other slice moves and nothing free is taken, so a change of tier always fits, on a full tank too. There and back again is where it started.
- A resource that cannot be cooled shows one line per tier ("no cooler").

### 18.5 Balance

"Balance" fills the tank with what an engine burns, in its proportions (TANK-44).

**TANK-45 (presentation) · Provisional.** Balance is offered on a row per engine that draws from the tank, the engine automatic loading would choose (TANK-26) first, each with the stage it fires in and what it burns as percentages by volume. The engine a tank was last balanced for is marked until the loadout is changed by hand. *Automatic* is offered as the last row.
Source: DEC-163.

**ENG-24 · Provisional.** In the editor an engine's propellants are shown as percentages by volume where a tank offers to be balanced for it ("CH₄ 44% + LOX 56%"), and a solid motor is drawn differently from an engine that tanks feed.
Source: DEC-164.

**TANK-29 (presentation) · Provisional.** A fixed part's row offers no other resource and no Balance, only Reset.
Source: DEC-73.

- **Only engines that draw from the tank are listed** (`CraftPart.tank_engines`). An engine elsewhere on the craft is not offered: the server would refuse it. Engines of one definition firing in one stage are one row, with their count.
- **Balance** sends `LoadTanksForEngine` naming that engine.
- **"balanced for this"** stands in place of the button on the row of the engine the tank was last balanced for (`tank_loaded_for`).
- **Automatic** names what it would do: "Automatic leaves it to the server: balanced for LV-909 "Terrier" Liquid Fuel Engine, the first of these to fire." It sends `SetTankLoadout` with no slices. With no engine drawing, it says the tank is emptied to wait for one. On a tank that is not loaded the row says "Automatic is on" and has no button.
- **A tank whose contents the definition fixes** (`tank_fixed`: a solid motor's grain, a tank built for one resource) has no Add and no Change either: "This part's contents are fixed", and Reset.
- **A solid motor** is drawn in the staging stack as the engine's nozzle filled in: an engine is hollow because tanks feed it, a solid motor carries its grain. Its row's title says it burns to empty whatever the throttle.

### 18.6 In flight

**TANK-48 (presentation) · Inherited.** In flight the tanks view shows, for each resource in each tank part, the amount held over its capacity and the rate at which it is changing. It has two arrangements the player switches between: by part (the default) and by resource, where each resource shows its total, its total rate, and then each part.
Source: legacy UI `tanks/TanksView.svelte` (`byResource`, `partTankResources`, `resourceGroups`). Open: DEC-77.

**TANK-49 · Inherited.** A resource that is boiling off shows the loss under its row, in litres per day and percent of capacity per day (TANK-19), for each part and for the resource as a whole.
Source: legacy UI `tanks/TanksView.svelte` `partBoiloff`, `groupBoiloff`.

**TANK-50 (presentation) · Inherited.** A slice with insulation above plain shows a cooling line with its tier. On BAC and ZBO the line carries the cooler's stage and a control that steps it: off and on for BAC; off, stage 1, stage 2 for ZBO. The line also says what the cooler draws against what it needs ("84.0 W of 210 W").
Source: legacy UI `tanks/TanksView.svelte` (`coolingSubLine`, `tankStageLabel`, `cycleCoolingFor`).

**TANK-51 · Inherited.** A tank row turns to a caution below 30 % full and to an alert below 10 %.
Source: legacy UI `tanks/TanksView.svelte` `fillColor`. Open: DEC-77.

**TANK-52 (presentation) · Inherited.** A running cryocooler appears among the vessel's electrical loads in the power view (`PowerDeviceKind.CRYOCOOLER`), and its heat among the heat sources in the thermal view (§16.4).
Source: legacy UI `power/PowerView.svelte`, `thermal/ThermalView.svelte`.

- A cooler running in full says so with what it draws: "BAC cooler running, 210 W"; one the vessel cannot power says what it gets of what it needs (`TankSlice.cooler_power`, `cooler_rated_power`), and its slice is losing more.

## 19. The craft bar and the craft browser

The bar and the browser are on `EDITOR_CRAFT` (`undo_steps`, `redo_steps`), `CRAFT_FILES` and the commands `UndoCraft`, `RedoCraft`, `NewCraft`, `SaveCraft`, `OpenCraft` (topic-protocol §5.4, §5.6). KSP's editor keys and buttons for undo, redo, save and new go to the server; the bar is where those are seen and reached, and where a craft is opened.

### 19.1 The bar

```
Kerbal X                                            Design
19 parts
Undo  Redo                       New  Open  Save  Save as
```

Under the craft's name and part count, at the top of the editor's rack (the vessel view's banner), clear of KSP's editor buttons. Not drawn with no server.

**EDIT-9 (presentation) · Inherited.** The player types the craft's name and description in KSP's name and description fields or in the craft bar (Rename, Describe). Each craft file's name and description are shown in the craft browser (§19.2).
Source: stock `EditorLogic` (`shipNameField`, `shipDescriptionField`); old `Nova/Patches/CraftFilePatches.cs` `BuildCraftFile`.

**EDIT-13 (presentation) · Provisional.** Ctrl-Z and Ctrl-Y in KSP's editor walk the same history as the craft bar's Undo and Redo; the bar says how many steps each way.
Source: chosen while building. Open: DEC-103.

**EDIT-20 (presentation) · Provisional.** Save as asks for a name, starting from the craft's own, and says before anything is written whether that name will replace a craft file of the save or make a new file. After the save the bar says what was written ("Saved as …").
Source: chosen while building. Open: DEC-105.

**EDIT-26 (presentation) · Provisional.** The bar says how the craft stands to its file: "Not saved yet." for a craft never saved or opened, "Changed since saved as "Kerbal X"." while it is unsaved (EDIT-26), and "Saved as "Kerbal X"." otherwise.
Source: chosen while building. Open: DEC-96.

- **Undo, Redo** are lit when the server's history has a step that way, and say how many in their titles. Every change to the craft is a step, whichever side made it: a part placed in KSP's editor, a staging move, a loadout (EDIT-13). KSP's editor rebuilds its scene when the UI opens, undoes or starts a craft.
- **Save** writes the craft under its own name. Under **Save as**'s name field one line says what will happen: "Replaces the saved craft of that name", "A new craft file. The craft in the editor keeps its name", or why the name will not do. After a save the bar says what the server wrote: Saved as "Kerbal X Heavy".
- **The craft as a file.** "Changed since saved as" is white, the one state where something would be lost; it has no colour, because it is not a fault. It is the server's comparison (`EditorCraft.unsaved`), so undoing back to the saved craft says "Saved as" again.
- **New** and **Open** replace the craft in the editor and its history, which cannot be undone. They ask only when the craft has changes no file holds, saying what is lost: "Start a new craft? "Kerbal X" has changes no file holds (since it was saved as "Kerbal X"). They are lost, with its undo history." Otherwise they act at once (EDIT-23).
- **Rename** opens a name field in place, with what it does and does not touch ("The file "X" keeps its name; Save then writes one under the new name"). **Describe** (or **Edit description**) opens a text area of several lines: Enter is a new line, Ctrl+Enter sets it, Escape leaves it; a count says how many of the 2000 characters are used, and past them the button is off and the line says by how much. The description is shown under the bar as written, line breaks kept. Keys typed in a field do not reach KSP.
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

**EDIT-22 (presentation) · Inherited.** The player opens a craft file from Nova's craft browser, which lists the save's craft files only, never other saves' crafts (EDIT-61). KSP's own Load button and craft browser are not shown.
Source: old `Nova/Patches/CraftBrowserPatches.cs`; owner, 2026-12-14.

**EDIT-24 (presentation) · Provisional.** Deleting a craft file is confirmed in place, in the file's row.
Source: chosen while building. Open: DEC-96.

Opens in the rack, under the bar, and pushes the rest down; it follows the UI scale because it is part of the view.

- A row is what the server's list says of a file (EDIT-21): name, parts, stages and its mass as launched (dry and starting amounts); under it, its dry mass and when it was saved (the player's local time), Rename and Delete; then its description, up to three lines. The file the craft in the editor was saved to or opened from (`saved_file`) is marked "in editor"; a file that only shares the craft's name is not.
- Open on a row asks in place when the craft in the editor has changes no file holds, and opens at once otherwise. The browser closes when the craft has arrived.
- **Delete** asks in place, saying whether it is the open craft's file ("The craft in the editor stays open, and no file holds it then"); the filled Delete is the answer.
- **Rename** opens a field in the row. A name another file has is refused before anything is sent, with why: renaming never replaces a file. If the server refuses anyway (the list changed under the click), its words are shown in that row, or under the bar if the row has gone.
- Past a dozen files there is a filter; every word typed must be in the name.
- Empty: "No craft has been saved yet. Save puts the craft in the editor here."

### 19.3 What the list does not show

Whether a craft file carries a picture, its cost, vessel type or size, and whether VAB and SPH crafts are kept apart, are not decided (DEC-107); until they are, the list shows none of them.

### 19.5 Decisions for the owner

1. **Where the bar is**: in the rack under the craft's name, not over KSP's button row.
2. **The browser opens inline** in the rack, not as a window. It is 400 px wide; if files come to carry a picture (DEC-107), a wider list would want a window.
3. **Asking only when changes would be lost** (the server's `unsaved`).
4. **Sorted by name**, as the server sends it. `saved_at` would allow sorting by date; no choice of order is offered.
5. **Mass as launched in the list**, dry mass on the second line.

## 20. The editor on the craft document

### 20.1 What it shows

The editor's vessel view is built from nova-server's craft document, its previews and the catalogue alone; no editor view reads a per-part topic of the KSP mod. It is the flight view in its design mode (§16.5): the craft's name and part count, staging with each stage's figures, propellant and tank loadouts, engines, the power budget, and comms.

- **Identity**: the craft's name and part count; "Design".
- **Propulsion**: one row per resource over the craft at its starting amounts (the PRP tile is how full the craft starts); the engines (ENG-27, below); the tank loadout editor (§18).
- **Power**: at rated figures, from the server's preview (§21.2).
- **Comms**: antennas and their reach, and command (a probe core's command store), at rated figures.
- **Staging**: the stack (§17), with what each stage drops and feeds, and Δv per stage (§21.3).
- **The craft bar** (§19).

**ENG-27 (presentation) · Provisional.** In the editor the propulsion section lists the craft's engines with their rated thrust and specific impulse, engines of one definition as one row with a count, a solid motor said to be one; under them the craft's dry mass and its mass at launch (ENG-27).
Source: chosen while building. Open: DEC-145.

**EDIT-3 (presentation) · Inherited.** Parts are placed, attached, mirrored, moved, offset, rotated, re-rooted, copied (Alt-click) and deleted with KSP's own editor controls.
Source: stock `EditorLogic`.

**EDIT-4 (presentation) · Designed.** KSP's parts list shows only parts Nova has a definition for.
Source: owner, 2026-12-10 (DEC-6).

**EDIT-34 (presentation) · Inherited.** Kerbals are assigned to a crewed craft's seats in KSP's crew panel before launch.
Source: stock `CrewAssignmentDialog`.

**EDIT-37 (presentation) · Inherited.** Right-clicking a part in the editor opens Nova's menu of what can be set on that part (a stack decoupler's full separation, STAGE-12), in place of KSP's part window, and opens that part's row in the tanks list (TANK-34). The menu also offers "Part information" (EDIT-60). A part menu with no item does not open.
Source: old UI `EditorHud.svelte` (`buildItems`), commit `e18fcaa`.

### 20.2 Where the editor's figures come from

The UI works out no figure that needs the solver.

| Rule | What the player sees | Where it comes from |
|---|---|---|
| STAGE-29 | Delta-v and thrust-to-weight per stage, in the stack | The server's preview (`EDITOR_PREVIEW`, topic-protocol §5.4): per stage, in firing order, the delta-v (m/s) and the thrust-to-weight at ignition against 9.80665 m/s², from its own simulation of the burn with its reach and drain-order rules. The document has thrust, Isp, dry mass and amounts, but which tanks each stage's engines drain, in which order, is the solver's. |
| STAGE-12 | Full separation on a stack decoupler, from the part menu | A decoupler option in the document (`CraftPart`), a command to set it, and its flight behaviour. |
| ENG-22, ENG-26 | Pointing at a part in the parts list: class, thrust, Isp, gimbal, propellants with proportions; and for every kind of part its own figures (battery capacity, solar output, probe-core command store, decoupler impulse, crossfeed list, ...) | Part definitions in `CATALOG` (everything a definition states, keyed by part name), and from the client which entry of KSP's parts list is pointed at (a pointer topic like `NovaVesselPointer`, by part name). |
| Power (TANK-13, TANK-52) | The power section: batteries full, solar arrays and RTGs at rated output, fuel cells, avionics, reaction wheels, lights, cryocoolers at their rated draw; the budget | Per-part rated power: each part's batteries (J), producers and consumers (W) with their kind, and each cooled slice's rated cooler draw. The budget (supply against demand at rated figures, time on batteries) is the server's preview. |
| Comms | Antennas and their reach, a probe core's command store | Antennas and command parts in the document, or the catalogue's definitions of them. |
| ENG-21 | Engines grouped by the tanks they reach, with what is left of each propellant | In the editor, a tank's engines (`CraftPart.tank_engines`). In flight, an engine topic. |
| TANK-14, TANK-52 | A cooler's heat among the heat sources | A thermal model and topic. |

### 20.3 Dragging in KSP's browser

KSP's CEF drops a captured pointer's moves. Every drag (a slice's edge, the starting-amount slider, a part or stage in the stack) goes through one helper (`ui/drag.ts`): it asks for pointer capture, and listens for moves, release and cancel on the document only, never on the element. A captured event bubbles to the document too, so each move is handled exactly once whether capture works or not; the drag also ends if the window loses focus or the component goes.

## 21. Power, the editor's previews and part information

### 21.1 The flight power section

The power section on the shared rows, one model at three depths (§16): at a glance the PWR tile and the charge in the key stores with its time; in summary the headline (`−350 W  60%  empty 35m 53s`); in full the section. Rules: `specs/design/power.md` POW-4, -8, -12, -13, -15, -16, -18, -21, -26, -27, -41, -61, -62, and those below. The order of the groups, and of the sources within supply, is open (DEC-147).

**POW-26 (presentation) · Inherited.** The power section has three groups, each with its total:
- *Generation*: solar panels, gathered into a group with its total and its rating now when there is more than one; each panel with what it gives now over what it could give now; each RTG with its output, a gauge of what is left of its output when new, and the loss expected over the next Kerbin year; each fuel cell with its output over its rating, running or standing by, and a gauge of its reactant store, lit while refilling.
- *Consumption*: a row for every device: each pod's or core's avionics with its test-load switch, and for the OKTO2 its stored-commands gauge; each reaction wheel, opening to its torque and its energy store; lights; ion engines, with the reason when tripped; radiator pumps; cryocoolers, with their stage control, heat and boil-off; and all landing legs as one row ("Landing Legs (4)") with how many are moving.
- *Storage*: a gauge of the vessel's total charge, stored over capacity and the net rate; then each battery with its gauge, charge and rate.

Rates are shown without a sign: colour says whether power is coming or going. Pointing at a row lights up its part in the scene.
Source: old UI `power/PowerView.svelte`; `Nova.Core/Telemetry/PartFormatter.cs`. Open: DEC-147.

**POW-27 (presentation) · Inherited.** Each deployable panel's row has Extend or Retract; the solar group has Extend all (every folded panel) and Retract all (every extended panel that can be retracted). A panel that is moving shows so until the move ends, and offers no control. Each test load and each cryocooler's stage are switched from their rows.
Source: old UI `power/PowerView.svelte` (`setSolarDeployed`, `bulkSetSolarDeployed`, `setCommandTestLoad`, `cycleCoolerRow`).

**POW-61 (presentation) · Provisional.** In flight the loads are listed in the order they are served (POW-18): avionics and cryocoolers first, then lights and test loads; a group says "served first" or "served after"; a consumer that gets less than it asks says so ("gets 325 W of 1.00 kW"), and a fact says how much is not served.
Source: chosen while building. Open: DEC-141.

**POW-62 (presentation) · Provisional.** A level that belongs to a producer is drawn under its row with the time to its bound: a fuel cell's reactant store (litres, "empty" or "full" in), a moving panel's position ("out" or "folded" in), an RTG's output against new (a percentage).
Source: chosen while building. Open: DEC-144.

**POW-7 (presentation) · Provisional.** While any battery's low-charge alarm is raised (POW-7), the vessel view shows a "Battery charge low" caution on the power section's charge row.
Source: chosen while building. Open: DEC-97.

**POW-8 (presentation) · Inherited.** In flight the vessel's total charge and each battery have a gauge, coloured by POW-8's severity: a caution below 30 %, an alert below 10 %.
Source: old UI `SegmentGauge.svelte` (`severity`), used by `power/PowerView.svelte` for the storage total and each battery. Open: DEC-97.

- **A level under a row** (`Unit.sub`, `UnitRow`) is part of the shared rows: a slim gauge, its amount and the time to its bound. Slim, indented and quieter than a store, so it is not read as a store of the vessel.
- **The row says a state in a word; the line under it says the rest.** A long title must not cut the note, so a unit giving nothing says why in the value column (`Unit.idle`: folded, extending, in shadow, off), and details (does not retract, turned down and what is available, still giving power, what a starved load gets) go under the row.
- **Controls** say what a click does (Extend, Retract, Extend all, Retract all, Switch on, Switch off, Cooler to stage 1); none is offered that the server would refuse, a moving panel offers none, and a non-retractable panel says "does not retract". A button is dashed until the server answers; a refusal (from a stale view) is shown under the section in the server's words with Dismiss.
- **Colour** is only on the gauges POW-8 flags: the vessel's charge colours its row, its time and the PWR tile, and raises a notice; a battery's own gauge colours its member row. A running fuel cell is not coloured: it is equipment working as designed.

### 21.2 The editor's power section

Generation (panels gathered at full rating, RTGs when new, fuel cells at full), consumption (avionics, wheels, lights, ion engines, cryocoolers, radiator pumps, leg motors, each kind gathered), storage (each battery's capacity and their total), and the budget (POW-28). The headline: `3.25 kW against 2.71 kW  1.26 MJ stored`.

**POW-60 (presentation) · Provisional.** The editor's budget says, beside the totals, the balance at rated figures ("Surplus at rated figures 270 W", or a deficit) and how long the batteries alone carry the rated loads, in the Kerbin calendar; "no battery" with none.
Source: chosen while building. Open: DEC-140.

### 21.3 Delta-v in the staging stack

**STAGE-29 (presentation) · Inherited.** Each stage shows its delta-v and its thrust-to-weight ratio. The figures are recomputed when the craft changes, never per frame, and refreshed about once a second.
Source: `NovaStageTopic.cs` `CacheTtlSeconds`, `RecomputeEditor`, `RecomputeFlight`. Open: DEC-24 (KSP's own delta-v readout is off), DEC-153 (at what pressure).

**STAGE-60 (presentation) · Inherited.** Under each stage the stack shows three figures: its delta-v, the delta-v left from its ignition on ("total"), and its thrust-to-weight ratio. Delta-v is in whole metres a second with thousands grouped ("2,747"); the ratio has two decimals below 10, one below 100 and none above; a stage that burns nothing reads a dash for both.
Source: Dragonglass `ui/packages/instruments/src/flight/StageCard.svelte`, `StagingStack.svelte`, `format.ts` (`formatDeltaV`, `formatTwr`).

**STAGE-61 (presentation) · Provisional.** The craft's delta-v in all is in the staging section's headline ("3 stages  Δv 4,750 m/s") and under the stack beside "Fires first".
Source: DEC-142.

**STAGE-52 (presentation) · Provisional.** A craft with no stage figures (STAGE-52) shows "No Δv: " and the reason above the stages, no figures under any stage, and no total.
Source: DEC-124.

A stage's line reads `Δv 2,887 m/s  total 2,887 m/s  TWR 0.46`. A 15-stage craft fits a 1080p rack in compact density.

### 21.4 Part information

**EDIT-36 (presentation) · Inherited.** Pointing at a part in KSP's parts list shows Nova's part information card in place of KSP's tooltip: what the part is and its Nova figures, with a picture of the part turning in it.
Source: old `Nova/Patches/PartListTooltipPatches.cs`; `Nova/Telemetry/NovaPartPreviewCapture.cs`; old UI `components/editor/PartInfoPopup.svelte` (commit `e18fcaa`).

**EDIT-60 (presentation) · Provisional.** The part menu (EDIT-37) offers "Part information" for any part with a Nova definition; it opens the part's card (EDIT-36) in the rack under the craft bar, until closed or another part's is opened.
Source: chosen while building. Open: DEC-143.

**ENG-22 (presentation) · Inherited.** For an engine the card shows its class, thrust in kN, specific impulse in s, gimbal range in degrees, and its propellants with their proportions (ENG-22).
Source: `Nova.Core/Telemetry/PartInfoFormatter.cs` (the `E` frame); old UI `editor/PartInfoPopup.svelte`.

**ENG-26 (presentation) · Inherited.** An engine's class (booster, sustainer, vacuum, ionic) is shown with the part: on its part information and on the craft's own engine rows.
Source: `Engine.cs` `Class`; `Nova/Components/ComponentFactory.cs` `CreateEngine`.

The card is what a part definition is, from `CATALOG.parts`: the title, what it is in words (an engine by its class), up to three headline figures set large (the figures a player compares), dry mass, then a group per thing it has, and one line naming what the catalogue does not carry for that part. Opened from the part menu it is in the rack, so it follows the UI scale and needs no placement. The card knows nothing of where it is shown: the parts list is reported by the client by part name.

Its content is everything a definition states: manufacturer, description, cost; a battery's rate; a fuel cell's reactant rates; whether a panel tracks or unfolds; an RTG's half-life and heat; a wheel's torque; a decoupler's impulse and crossfeed; a tank's own loadout and flow rate; crew seats, command store; antennas, radiators, data storage, docking ports.
