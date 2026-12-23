# Nova UI design

How the Nova UI looks, how it is organised, and why. §1 to §3 are the language and the rules every view keeps; §4 and §5 are flight (the top bar and the vessel rack); §6 is the staging stack, shared by flight and the editor; §7 is the editor (its toolbar, the craft dialogs, its rack, the part menu); §8 is the tank loadout editor; §9 is the other scenes.

Component names refer to `ui/apps/nova/src/`: the theme in `theme/`, the shared pieces in `components/common/` and `components/`, the views per subsystem in `components/<subsystem>/`, the staging stack's models in `staging/`, the craft document's models in `loadout/` and `craft/`.

## 1. Principles

- **A console over the scene.** Panels are translucent and let the game show through them, with a fine grain of their own so what shows through reads as a panel's finish, not as a hole. They hug the edges of the screen and leave its middle to the game.
- **One face.** IBM Plex Sans everywhere, IBM Plex Mono only where a column must line up cell by cell. Figures are tabular. Section titles and control labels are upper case.
- **Colour means something, and only a few things.** Dragonglass's mint marks what is running or lit. A flow is green while it charges or fills a store and blue while it draws one down. Amber is caution and red is alarm (§2); nothing else uses them. Everything else is the neutral foreground.
- **A resource has a colour.** Each resource has a short code and a hue (`components/resource/resource-codes.ts`), used on its code tile wherever it appears, and nowhere else. Gauges are neutral; a gauge running low turns to the severity colours.
- **The state is drawn from the server.** A control sends one command and shows that it is waiting until the server answers; nothing moves because it was clicked. A refusal is shown in the server's words.
- **Text a player reads names things by title**, never by id.
- **Fetch nothing at run time.** The fonts are bundled.

## 2. Visual language

Nova adopts Dragonglass's tokens and re-declares some of them in `theme/nova-overrides.css`, adopted after Dragonglass's own sheet:

| Token | Value | Use |
|---|---|---|
| `--bg-panel` | `rgba(12, 20, 32, 0.78)` | Panels: a dark teal, translucent. |
| `--bg-panel-strong` | `rgba(10, 18, 30, 0.84)` | Full-screen panels, dialogs. |
| `--bg-elev` | `rgba(20, 30, 44, 0.70)` | Raised areas inside a panel. |
| `--fg`, `--fg-dim`, `--fg-mute` | `#eef2f8`, `#a8b6cd`, `#7384a0` | Values; labels; inert text. |
| `--accent` | Dragonglass's mint, `#7ef5b8` | Running, lit, selected; electrical charge. |
| `--font-display`, `--font-mono` | IBM Plex Sans | Everything. |
| `--font-tab` | IBM Plex Mono | Cell-grid columns. |

- **Grain.** `.nova-surface` lays a 1.8 % SVG noise over a panel, painted once.
- **Flow.** A rate is green (`--accent`, ▲) while it charges, fills or supplies, sky blue (`--flow-out`, `#62adff`, ▼) while it drains or draws; a rate of zero is muted.
- **Severity.** A gauge (`SegmentGauge`) is a neutral cool white (`--gauge`, `#c3cfdf`), amber below 30 % and red, slowly pulsing, below 10 %. Severity colours the gauge and the figure in trouble, never a name.
- **Resources.** Code tiles: EC mint, RP1 and LF copper, LOX and OX pale cyan, LH2 ice blue, CH4 teal, N2H4 magenta, Xe violet, NH3 periwinkle; codes are at most four characters, in plain letters (LH2, N2H4).
- **The chip** (`common/Chip`) is the one control: an action, a latch (pressed or not) or a stepper (cycles through values), with an intent (idle, ok, warn, alert) shown by a lit stripe on its left edge, in three sizes. While its command is on its way it is dashed and takes no click.
- **The section** (`common/AccordionSection`) has an upper-case title and a summary at its right edge that shows open or closed; a section with nothing to show for the vessel is not drawn. Inside it, `Subheading` and `Subsection` group rows.
- **The gauge** (`SegmentGauge`) is ten cells with the last one partly lit.
- **The dialog** (`Modal`) is a titled panel over a dimmed screen, closed by its × or Escape.
- **The mark.** The main menu carries the orange Hypergolic Systems / NOVA mark (`MainMenuStatus`) above KSP's wordmark: a bar ignites upward, the word resolves under it and a hairline closes it, then it glows, breathing slowly. It takes no pointer input.

## 3. Layering and the scene

- **Every action goes to nova-server**, over its topic channel. What only KSP can do (an editor tool, picking a part up, a launch, leaving the editor) is a command the server checks and passes on to KSP (`specs/topic-protocol.md` §8). The UI never acts on the game through Dragonglass.
- **Dragonglass carries what KSP owns visually** to the UI: attitude and velocities for the navball, which vessel the pointer is on, the editor's tool, symmetry and snap and the part in hand, part highlights, and host configuration (scene routes, capabilities).
- **Visual composition is between the UI and the KSP mod**, over Nova's Dragonglass topics, with no server: pictures of parts, and which part the parts browser's card shows turning. It changes nothing in the game; picking a part up does, and goes to nova-server.
- **Nova UI never tracks a moving 3D position.** The page is composited a frame or more behind the camera, so anything pinned to something in the scene trails it. The game draws what lives in 3D; Nova's panels sit at fixed places; the link between them is which part or vessel is meant, by id. Pointing at a row lights its parts in the scene.
- **Dragging** goes through one helper (`util/drag.ts`): it asks for pointer capture and listens for moves, release and cancel on the document only, because KSP's CEF drops a captured pointer's moves. The drag also ends if the window loses focus or the component goes.
- **Keys typed in a field** do not reach KSP's own bindings.

## 4. Flight

```
┌ T+ 03:12:04 ×1 ▮▮▯▯▯▯▯ │ ORBITING · KERBIN  AP 252 km  T 2h 02m │ ▮▮▮▮▯ KSC  SNR 26 dB ┐┌ rack ─────────┐
│                                                                                       ││ KERBAL X       │
│                                                                                       ││ ▸ SYSTEM       │
│                                  the game                                             ││ ▾ POWER  −1.4kW│
│                                                                                       ││   GENERATION … │
│                                                                                       ││ ▸ TANKS        │
│ ┌ propulsion ┐ ( navball )                                                            │└───────────────┘
│ └────────────┘  SPD   ALT                                                             │   ┌ stack ┐
└───────────────────────────────────────────────────────────────────────────────────────┘   └───────┘
```

- **Top left: the top bar** (`FlightTopBar`), 48 px high, as wide as its cells, then a bezel rule to the rack.
- **Right edge: the vessel rack** (§5), under the top bar and above the staging stack.
- **Right edge, bottom: the staging stack** (§6), where stock's stager is.
- **Bottom left: the navball** with its speed and altitude tapes and the SAS and RCS lamps (Dragonglass's instruments), and beside it Nova's propulsion readout: what is burning now, or with nothing burning the stage that fires next, with its delta-v, burn time and thrust-to-weight; the delta-v left in all; and the throttle. The figures are the server's (STAGE-60), the same as the staging stack's. Nothing on the flight screen shows stock's delta-v, engine or fuel figures.

### 4.1 The top bar

- **Clock.** The mission time of the vessel being flown (T+ from its launch), and under it the warp gauge: seven segments lit to the warp rate, its readout ("×1", "×50"), and whether the warp is on rails or physics.
- **Orbit.** The vessel's situation (PRE-LAUNCH, LANDED, SPLASHED, FLYING, SUB-ORBITAL, ORBITING, ESCAPING) and the body, then apoapsis and periapsis with their units, the period and the inclination. With no orbit (standing on the ground, before the first frame) the figures are dashes and the cell is dim.
- **Link.** Five signal bars, a chip naming where the path goes (KSC) when there is a link and DARK when there is none (a vessel with no antenna has none), and the signal-to-noise ratio in dB. Until the server has said, the chip and the ratio are dashes, never DARK.

## 5. The vessel rack

The rack (`SideRack`, `VesselPanel`) is docked to the right edge: 320 px wide by default, resized by dragging the tab on its left edge (280 px at least) and collapsed by clicking it, sliding off as a drawer with the tab left showing. Width and collapse are kept per scene. Its bottom clears the staging stack.

At its top, always shown, is the vessel's name. Under it the sections, any number open at once, in this order: **System, Crew, Power, Thermal, Propulsion, Landing legs, Tanks, Science.** Power is open by default; which are open is kept across scenes. A section the vessel has nothing for is not drawn. A collapsed section still shows its summary. With the connection to nova-server lost, a section keeps what it last showed, dimmed.

| Section | What it shows |
|---|---|
| System | Authority: where it comes from (a pilot, the store, a core without limit) or that there is none. Stored commands per probe core: the store's level and what comes in, is spent and decays, with the net. With a manned Remote Console: what it generates, what goes into the vessel's own store, and the broadcast offered and delivered (CMD-8). Communications: the link's lamp and signal, signal-to-noise, rate and the slowest hop; under it each antenna with its deploy state and EXT / RET, its RELAY switch, and its power or tripped state (COMM-16, COMM-17). |
| Crew | One group per crewed part, by title, with how many of its seats are filled ("2/3"); a row per seat in seat order: its console's mark (◉ Flight Controls, ⚙ Engineering Console, ⇄ Remote Console, · none), its title (Passenger when untitled), and the kerbal with a trait letter (P, E, S, T) and ★ for a veteran, or "— empty —" dimmed (CREW-7). |
| Power | §5.2. |
| Thermal | §5.3. |
| Propulsion | Engines with a state badge (BURN, IDLE, FLAME, OFF), thrust, and STOP or START to shut a staged engine down and start it again (ENG-11, ENG-20); nuclear engines as cards with the reactor's state, temperature and throttle; ion drives as cards with their heat, power and xenon, and a trip with RESET. |
| Landing legs | EXT or RET for all of the vessel's legs, as the gear key: EXT unless every leg was asked out (LEG-1). A row per leg: its title, what it is doing (folded, extending or retracting with how far, stalled in amber, on the ground), its own EXT / RET, a gauge of what it bears with the load in newtons (amber past 70 % of its strength, red past 90 %), and how much of its travel is used (LEG-17). Pointing at a row lights the leg up. |
| Tanks | §5.1. |
| Science | Instruments, each experiment with its state, a switch to run it, and its drawing (atmospheric profile, temperature plot, orbit coverage, the goo chamber); data storage with VIEW for its files. |

### 5.1 Tanks in flight

**TANK-48.** Two arrangements, switched at the section's head. BY PART (the default): each tank part a node with its title, its rows one per resource: code tile, gauge, held over capacity, rate. BY RESOURCE: each resource a node with its total gauge and total rate, opening to each part with its gauge and amount.

**TANK-49.** A resource boiling off shows its loss under its row, in litres per day and percent of capacity per day (TANK-19), per part and for the resource.

**TANK-50.** A tank with insulation above plain shows its tier's short name; on BAC and ZBO a stepper chip sets the cooler's stage (OFF, ON; OFF, S1, S2), with what the cooler draws and its heat.

**TANK-51.** A tank's gauge turns amber below 30 % full and red below 10 %.

**TANK-52.** A running cryocooler is also a row among Power's loads and Thermal's heat sources: one cooler, one control, three places.

- The stage chip waits, dashed, until the server answers; a refused command is shown under the section in the server's words, with DISMISS.

### 5.2 Power in flight

Rules: `specs/design/power.md` POW-7, -12, -13, -15, -16, -26, -27, -41, -61, -62, and those below. Three subheadings, each with its total in the summary.

**POW-26.**
- *GENERATION*: solar panels as a SOLAR group with their count, what they give now over what they could give now, and EXT ALL or RET ALL, opening to each panel with what it gives over what it could, its state, and EXT or RET; each RTG with its output, a gauge of its output against new and its loss over the next Kerbin year; each fuel cell with its output over its rating, ON or OFF, a gauge of its reactant store, and "held back, no room for its heat" when that is why it gives less than is asked of it.
- *CONSUMPTION*: a row per load: each pod's or core's avionics, and for the OKTO2 its stored-commands gauge; each reaction wheel, opening to its torque and energy store; each light with a LIGHT latch; ion engines, with TRIP·XE or TRIP·HOT when tripped; radiator pumps; cryocoolers with their stage chip, heat and boil-off; all landing legs as one row with how many are moving.
- *STORAGE*: a gauge of the vessel's total charge, stored over capacity and the net rate, and the time to empty or full; then each battery with its gauge, charge and rate.

Rates are unsigned in rows; colour says whether power comes or goes: green for what supplies or charges, blue for what draws or drains.

**POW-27.** A deployable panel's row has EXT or RET; the solar group has EXT ALL (every folded panel) and RET ALL (every extended panel that retracts). A moving panel says so and how long until it is out or folded, and offers no chip. A light's LIGHT latch and a cryocooler's stage chip are on their rows. A chip's words are in its title and its accessible name ("Extend solar panel").

**POW-61.** Loads are listed in the order they are served, under "Served first" and "Served after" (POW-18); a load that gets less than it asks says what it gets of what it asks, and a line under the loads says how much is not served.

**POW-62.** A level that belongs to a producer is drawn under its row with the time to its bound: a fuel cell's reactant store, a moving panel's position, an RTG's output against new.

**POW-7.** While the low-charge alarm is raised, the storage gauge is a caution and "Battery charge low" is written under it. The player sets the alarm's level from the storage group.

- A refused command is shown under the section in the server's words, with DISMISS.

### 5.3 Thermal in flight

**THERM-6.** Three subheadings; one with nothing under it is not drawn.
- *HEAT*: in its summary, the heat made, the heat rejected and, while an evaporator takes any, the heat evaporated. The coolant as one row, tagged NH3: its litres, a gauge of the cold left in it, how warm it is (amber above 70 %, red above 90 %), and whether it is warming or cooling with the time until it is full or cold; full, it says that it takes no more heat. With no ammonia aboard there is no coolant row. Then a row per evaporator: an ON / OFF latch, the heat it takes over its rating, and, while on, the ammonia it spends in litres per hour; with no ammonia aboard, on or off, "no ammonia".
- *HEAT SOURCES*: each RTG with its heat, a gauge of the headroom to its temperature limit, what it sheds and passes on, and the time to its limit; each fuel cell with its heat, and "held back, no room for its heat" when that is why it gives less than is asked of it; each ion engine with its heat and its temperature against its limit; each cryocooler with its stage and its heat, and "held back" when it gets less than its stage asks.
- *RADIATORS*: in the summary, what they reject over what those that are out could. Each with what it rejects over its rating where the vessel is, EXT or RET where it folds, and, when sunlight or air make that rating less than its best, both figures.

The ammonia is a resource in Tanks like any other; how warm it is belongs here. Pointing at a row lights its part up. A refused command is shown under the section in the server's words, with DISMISS.

## 6. The staging stack

Staging is Nova's own (STAGE-1). The stack (`components/staging/StagingStack`, `StageCard`) shows and changes the firing order the server holds, in KSP's style: a column of cards, one per stage, with an icon per part. It reads nothing of KSP's staging. The same stack is in the editor (on the craft document, `EDITOR_CRAFT`) and in flight (on the vessel's stages still to fire, `VESSEL_STAGING`; topic-protocol §5.4, §5.7).

**STAGE-63.** Where the stack is depends on what the scene uses it for. In the editor, where staging is set up beside the tanks it refers to, it is the first section of the rack, STAGING, drawn at the rack's width with each card's number and figures on one row; the rack scrolls it, and a card or icon dragged near the rack's top or bottom edge scrolls the rack. In flight, where it says which stage is next and what follows, it sits where stock's stager is: the right edge, bottom-anchored, drawn at two thirds of its authored size, at most half the screen high and scrolling beyond that (`StagerDock`), with the rack docked above it. The cards, their order and the ways of changing it are the same in both.

**STAGE-27.** The stack is drawn like the rocket: the stage that fires first is at the bottom. A card's badge is its number in the firing order (STAGE-26), "01" at the bottom. In flight the card that fires next is lit in the accent, and the stack keeps it in view.

**STAGE-28.** A card holds an icon per part, by kind: a liquid engine, a solid motor (its own icon), a decoupler; a part of another kind is a "?". An icon's title is the part's title. Symmetry counterparts that share a stage are one icon with a count ("×4"); a symmetry group split over stages is an icon in each, saying how many of the whole ("×3 of 4", "1 of 4"). A group can be shown part by part (Ungroup ×4, Regroup), which changes nothing on the craft.

**STAGE-60.** A card shows ΔV (the stage's delta-v), TOT (the delta-v left from its ignition on) and TWR (its thrust-to-weight ratio at ignition), from the server's figures. Delta-v is in whole metres a second with thousands grouped ("2,747"); the ratio has two decimals below 10, one below 100 and none above; a stage that burns nothing reads a dash.

**STAGE-61.** TOT on the stage that fires first is the craft's delta-v in all.

**STAGE-52.** A craft with no stage figures says "No Δv: " and the reason above the stack; every card reads dashes and none has TOT.

Under a stage that drops tanks, a line names them and what else they are marked to feed: "drops FL-T800 Fuel Tank ×4, also feeding what stage 3 drops" (STAGE-43).

**STAGE-35.** Detached parts are not drawn. A stage whose parts are all detached says how many keep its place, and offers no REMOVE; a line above the stack counts all detached parts and says they keep their place.

In the editor, parts that are in no stage are drawn on a "Not staged" card under the stack.

### 6.1 Changing the order

**STAGE-30.** Every change is made by dragging or from a right-click menu:

| To | Drag | Menu |
|---|---|---|
| Move a part (or its symmetry group) to another stage | its icon onto the card | Move up, Move down |
| Put it in a new stage between two | its icon to the edge between the cards, or past the end ones | Move to new stage above, below |
| Take it out of staging (editor) | its icon onto "Not staged" | Remove from staging |
| Stage a part that is not staged | its icon onto a card | Stage it: a new stage that fires last |
| Move a stage | the card, by its body | |
| Add a stage | + STAGE (fires last) | Add stage above, below |
| Remove an empty stage | REMOVE on the card | Remove stage |

**STAGE-31.** One member of a symmetry group is moved by ungrouping the icon first.

**STAGE-32.** Remove is offered only on a stage that holds nothing, attached or detached.

**STAGE-33.** A change to the order is shown only when the server has made it. A card being dragged follows the pointer within the stack, the others make room, and nothing else moves; a drop sends one command. Until the answer comes the stack takes no second change and the icon or card sent for is dashed; past 400 ms a line says "Sent. Waiting for nova-server." A refusal stays above the stack until dismissed: "Not done. " and the server's words, with DISMISS. With the connection lost the stack says so, keeps the order last reported and takes no change.

- A menu item that would change nothing is offered disabled; nothing the server is known to refuse is offered.
- A card's menu opens on a right-click of its body, a part's on its icon, or with the context-menu key on a focused icon.
- Pointing at an icon lights its parts in the scene.

**STAGE-40.** In flight the stack shows the stages still to fire, which fires next, and their parts, with each stage's figures.

**STAGE-41.** In flight the order is changed from the stack as in the editor, except that a part is never taken out of staging; a stage hidden by STAGE-64 is reached by opening the stack.

**STAGE-64.** In flight the stack shows the stage that fires next and at most the two after it; above them, "+N more" opens it to every stage still to fire, and "Show fewer" closes it again. Whether it is open is kept.

## 7. The editor

```
┌ CRAFT ─────────────────────────────────────────────────── HISTORY ─── FILE ────────────────────────────────┐
│ Kerbal X  Not saved                                       │ UNDO REDO │ NEW OPEN SAVE  LAUNCH EXIT         │
└────────────────────────────────────────────────────────────────────────────────────────────┘┌ rack ──────┐
┌ PARTS ───────────────────────────┐                                                            │ KERBAL X   │
│ [ Search parts                 ] │      the craft                                             │ ▾ STAGING  │
│ AVIONICS   12│ ▾ VACUUM          │                                                            │ ▾ TANKS    │
│ PROPULSION 32│   ▾ METHALOX      │                                                            │ ▸ POWER    │
│ TANKS      61│   ▣ ▣ ▣ ▣         │      ┌ part card ┐                                           │            │
│ POWER      18│ ▸ SOLID           │      (pointing at a tile)                                  │            │
└──────────────┴───────────────────┘                                                            └────────────┘
┌──────────────────── TOOL ─────────────── SYMMETRY ──────── ALIGN ─────────────────────────────────────────┐
│                     PLACE OFFSET ROTATE ROOT │ − ×4 + RADIAL │ SNAP LOCAL                                  │
└────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

Nova's toolbar is across the top in place of stock's, its tools bar across the bottom, Nova's parts browser (§7.7) at the left edge between them in place of KSP's parts list, and the rack at the right edge between them, with the staging stack as its first section (§6, STAGE-63). Where Nova's UI is installed, stock's toolbar, parts list, category bar and part tooltip are not shown.

**EDIT-3.** Parts are placed, attached, mirrored, moved, offset, rotated, re-rooted, copied (Alt-click) and deleted with KSP's own editor controls.

**EDIT-4.** The parts browser offers only parts Nova has a definition for: the parts of `CATALOG`. Where Nova's UI is not installed, KSP's parts list stays and shows only those parts.

### 7.1 The toolbar

Two bars in the top bar's chassis: cells with a small label, separated by etched rules. Across the top, what is done to the craft (`components/editor/EditorToolbar`); across the bottom, centred, what KSP's editor does with the part in hand (`components/editor/EditorToolsBar`).

| Bar | Cell | Controls |
|---|---|---|
| Top | CRAFT | the craft's name and how it stands to its file; a click opens the save dialog |
| Top | HISTORY | UNDO, REDO |
| Top | FILE | NEW, OPEN, SAVE; then LAUNCH and EXIT |
| Bottom | TOOL | PLACE, OFFSET, ROTATE, ROOT, latched on the tool KSP's editor has |
| Bottom | SYMMETRY | − and +, the count ("×4"), RADIAL or MIRROR |
| Bottom | ALIGN | SNAP (latched while angle snap is on), LOCAL or ABS (the axes a gizmo or radial symmetry works in; disabled when neither is up) |

- The top bar fits a screen 1024 points wide: the craft's name is what gives way, cut short.

- What changes the craft document is the server's own commands. Tool, symmetry, snap, coordinate space and exit are `EditorAction`, which the server passes on to KSP. A button lights when KSP says the editor is in that state, not when it is clicked.
- One action at a time, across both bars: the chip pressed is dashed until the answer, and a refusal is said beside the bar it came from (under the top bar, above the bottom one) in the server's words, with DISMISS.
- With no connection to nova-server the bar is drawn with every control disabled and says so.
- LAUNCH is lit when the craft itself can be launched (it has parts, all with a Nova definition); otherwise its title says why (EDIT-28). It opens the Launch dialog (§7.8) for the craft in the editor (EDIT-68) and does not launch by itself; a launcher's empty slots are the dialog's to refuse (PAY-13).

**EDIT-13.** UNDO and REDO walk the server's history, as Ctrl-Z and Ctrl-Y in KSP's editor do; each is enabled when there is a step that way and says how many in its title. Every change to the craft is a step, whichever side made it.

**EDIT-26.** The CRAFT cell says how the craft stands to its file: "Empty" for a craft with no parts, "Not saved yet" for one never saved or opened, "Changed since saved" while it is unsaved, "Saved" otherwise, and "Saved as" and the file's name when that differs from the craft's; with no nova-server address, "No connection to nova-server". It is the server's comparison (`EditorCraft.unsaved`): undoing back to the saved craft says "Saved" again.

**EDIT-23.** NEW, EXIT and opening a file ask first when the craft has changes no file holds, saying what is lost ("Start a new craft? "Kerbal X" has changes no file holds (since it was saved as "Kerbal X"). They are lost, with its undo history."); otherwise they act at once. Leaving the editor loses them because the editor starts a new craft the next time it is entered.

### 7.2 Saving

`components/craft/SaveCraftDialog`, opened by SAVE or by clicking the craft's name.

```
SAVE CRAFT                                  Saved as "Kerbal X"
Name         [ Kerbal X Heavy                     ]
Description  [ A three-stage launcher for the Mun. ]
A new craft file.
[SAVE] [APPLY] [CANCEL]
```

**EDIT-9.** The craft's name and description are set here at any time, an empty craft's too: APPLY makes them the craft's without writing a file.

**EDIT-19.** SAVE makes the name and description the craft's and writes the craft to a file of that name.

**EDIT-20.** Under the name one line says, before anything is written, whether the name will replace a craft file of the save ("Replaces the saved craft of that name.") or make a new one ("A new craft file."). Saved under another name, the craft takes that name.

- A craft with no parts cannot be saved; the dialog says APPLY names it.
- The description is several lines; a count says how much of its 2000 characters is used.
- Each step is one command; the dialog waits for each answer and stops at a refusal, which it shows in the server's words.

### 7.3 Opening

`components/craft/OpenCraftDialog`, opened by OPEN.

```
OPEN CRAFT                                         6 saved
NAME                         PARTS  STAGES      MASS
Kerbal X        in editor       19       4    34.9 t   OPEN
  dry 8.63 t, saved 11 Dec 2026 06:40     RENAME  DELETE
  A three-stage launcher for the Mun.
```

**EDIT-22.** The dialog lists the save's craft files only, by name (EDIT-61). A row is what the server's list says of a file (EDIT-21): name, parts, stages, its mass as launched; under it its dry mass and when it was saved (the player's local time), RENAME and DELETE; then its description. The file the craft in the editor was saved to or opened from is marked "in editor". OPEN asks in the row first when the craft in the editor has changes no file holds (EDIT-23); the dialog closes when the craft has arrived.

**EDIT-24.** DELETE asks in its row, saying whether it is the open craft's file.

**EDIT-25.** RENAME opens a field in the row. A name another file has is refused before anything is sent, with why.

- Past a dozen files there is a filter: every word typed must be in the name.
- Empty: "No craft has been saved yet. Save puts the craft in the editor here."
- A refusal is shown in the row it is about, or under the list.

### 7.4 The editor's rack

`EditorVesselPanel`: the craft's name, then its sections, among them STAGING (the staging stack, §6), TANKS (the tank loadout editor, §8), POWER (§7.5) and THERMAL (§7.9). Everything in it is the craft document, its previews and the catalogue (`EDITOR_CRAFT`, `CATALOG`); it reads no topic of the KSP mod. The UI works out no figure that needs the solver.

**ENG-27.** The rack shows the craft's dry mass and its mass at launch, and the engines on it with their rated thrust and specific impulse, engines of one definition as one row with a count, a solid motor said to be one.

### 7.5 The editor's power section

**POW-28.** The power section in its design mode: GENERATION (panels gathered at full rating, RTGs when new, fuel cells at full), CONSUMPTION (avionics, wheels, lights, ion engines, antennas in relay mode, cryocoolers, radiator pumps, leg motors, each kind gathered), STORAGE (each battery's capacity and their total). No gauges, rates or controls: batteries launch full and nothing runs yet.

**POW-60.** Under the totals, the balance at rated figures ("Surplus at rated figures 270 W", or a deficit) and how long the batteries alone carry the rated loads, in the Kerbin calendar; "no battery" with none.

### 7.6 The part menu and part information

**EDIT-37.** Right-clicking a part in the editor opens Nova's menu of what can be set on that part (a stack decoupler's Full Separation, STAGE-12), in place of KSP's part window, and opens that part's row in the TANKS section and brings it into view (TANK-34). The menu also offers "Part information" (EDIT-60). A menu with no item does not open.

**EDIT-38.** On a landing leg the menu offers "Launch extended", or "Launch folded" on one set to be out. It sets the leg and the rest of its symmetry group, and the editor shows each leg as it will launch.

**EDIT-36.** Pointing at a tile in the parts browser shows the part's card beside the browser, in place of KSP's tooltip: the part information below, with the part turning at its head.

**EDIT-60.** "Part information" opens the part's information beside the click, until closed.

The part information (`components/editor/PartSheet`, in the part menu's `PartInfoPopup` and the parts browser's card) is what the part's definition says, from `CATALOG`: its title; what it is in words and up to three headline figures; dry mass; a group per thing it has, with its icon. What the catalogue does not hold for a part is said in its information, so that its absence is not read as none. Opened from the part menu (EDIT-60), its title bar has × to close it.

**ENG-22.** For an engine: its class, thrust in kN, specific impulse in s, gimbal range in degrees, and its propellants with their proportions.

**PAY-3.** On a part whose shape the player sets (a Payload part, a Payload Adapter, PAY-7) the menu offers "Shape…", which opens its dimensions beside the click (`components/editor/ShapePopup`), until closed:

```
◇ Payload                                    ×
Diameter          [ 2.5    ] m        0.625–10
Length            [ 4      ] m         0.25–20
Top taper         [ 0      ] × length    0–0.5
Top end           [ 0.5    ] × diameter    0–1
Bottom taper      [ 0      ] × length    0–0.5
Bottom end        [ 0.5    ] × diameter    0–1
Mass              [ 2000   ] kg     10–200000
```

- One field per dimension the part's definition has (`CATALOG`), with its unit and range, showing what the craft holds or the definition's default.
- A value is sent when it is committed (Enter, or leaving the field): one step of history. A value outside the range is not sent and the field says the range; the server's refusal is shown under the fields in its words.
- KSP redraws the part from the server's dimensions; the popup works out no geometry.

**ENG-26.** An engine's class (booster, sustainer, vacuum, ionic) names it in its information.

**EDIT-69.** On a part with seats the menu offers "Seats…", which opens its seats beside the click (`components/editor/SeatsPopup`), until closed:

```
◇ Mk1-3 Command Pod                          ×
◉ Flight controls          [ Pilot        ▾ ]
⚙ Engineering console      [ Engineer     ▾ ]
· No console               [ Passenger    ▾ ]
```

- One row per seat of the part's definition (`CATALOG`), in seat order: its console's mark and name, and its title as the craft holds it in a box that offers Pilot, Engineer, Scientist and Passenger and takes any text.
- A title is sent when it is committed (Enter, or leaving the field): one step of history. Passenger is sent as no title. The server's refusal is shown under the rows in its words.

### 7.7 The parts browser

`components/editor/parts/` (`PartsBrowser`, `PartTile`, `PartCard`): a column at the left edge under the toolbar, where KSP's parts list is in stock, drawn from `CATALOG` alone. The categories, their sections and subsections, their order and which part is in which are the catalogue's (`groups`, `PartInfo.group`); the browser gives no group a meaning of its own.

**EDIT-64.** The categories are down the browser's side, each with how many parts it holds; the chosen category's parts are in folding sections and subsections, as tiles of the part's still picture and its title, in order of title. A category, section or subsection with no part is not shown.

**EDIT-65.** The search field keeps the parts whose title, or the title of a group they are in, holds what is typed; categories left with no part are not shown, and with none left the browser says that no part matches. The chosen category stays chosen while it has parts, else the first is chosen.

**EDIT-66.** Clicking a tile picks the part up: a new one of it is in the player's hand, and KSP's editor attaches it as it attaches any held part. While a part, or a subtree taken off the craft, is in hand, clicking a tile or the parts list's empty background throws it away and picks nothing up, as a click on KSP's parts list does. The search field, the category list and the folds of the sections do not throw anything away.

**EDIT-67.** The pointer resting on a tile opens the part's card (EDIT-36) beside the browser; picking the part up or leaving the browser closes it. One part turns at a time.

- What is in hand is KSP's visual state, read from Dragonglass (`NovaEditorState`); picking up and throwing away are `EditorAction`s to nova-server.
- A refusal is shown at the browser's foot in the server's words, with ×.
- With no picture (no graphics device, no Dragonglass) a tile and the card show a placeholder and everything else works.
- Without the catalogue the browser says it is waiting for nova-server's catalogue.

### 7.8 The Launch dialog

`components/launch/LaunchDialog`, one component in the old `Modal`, opened by the editor's LAUNCH (§7.1) and by a click on the space centre's launch pad (§9). Everything in it is the server's: the launch being set up (`LAUNCH_SETUP`), the craft files (`CRAFT_FILES`); each choice is sent as it is made and what comes back is drawn as it is.

```
┌ LAUNCH ──────────────────────────────── Kerbal X ┐
│ [ VEHICLE ] [ PAYLOADS ] [ CREW ]                 │
├───────────────────────────────────────────────────┤
│ Payload 1  (top, Ø 2.5 m × 6.0 m, ≤ 4.2 t)        │
│   [ Mun Lander II            ▾ ]                  │
│   ⚠ 4.6 t: 0.4 t over this payload's mass         │
│ Payload 2  (side, Ø 1.25 m × 2.0 m, ≤ 0.8 t)      │
│   [ choose a craft…          ▾ ]                  │
├───────────────────────────────────────────────────┤
│ MISSION  [ Mun Lander II on Kerbal X ]            │
│ Payload 2 has no craft                   LAUNCH   │
└───────────────────────────────────────────────────┘
```

**PAY-18.** Three tabs. VEHICLE: from the space centre, a list of the save's craft files to choose the vehicle from, each with its mass and how many payloads it takes ("2 payloads") or that it is a payload craft; from the editor, the craft in the editor, not changeable. PAYLOADS: one row per slot. CREW: who sits in each seat, chosen from the roster (EDIT-34, CREW-2; below). The dialog opens on VEHICLE from the space centre and on PAYLOADS from the editor.

**PAY-19.** A slot's row is labelled by its number and its contract: "top" or "side" (on a stack node or a surface), diameter, length and mass ("Payload 1 (top, Ø 2.5 m × 6.0 m, ≤ 4.2 t)"). Its list offers the save's payload crafts, each with its mass. With no Payload part the tab says the vehicle is launched as it is; with no payload craft saved it says what a payload craft is.

**PAY-20.** Under the vehicle, the composed vehicle's mass at launch and each stage's delta-v and thrust-to-weight, as the staging stack numbers its stages; "No figures while it cannot be put together" when it cannot.

**PAY-17.** Under a slot's list, one amber line for each check the chosen craft fails: "4.6 t: 0.4 t over this payload's mass", "*part* sticks out 0.12 m", "Adapter Ø 1.25 m on a 2.5 m node". A check that passes says nothing. None of them dims LAUNCH.

**PAY-15.** MISSION, under the tabs, is the launched vessel's name: empty, it shows the default (the server's) and that is the name.

**PAY-21.** Opened for a launcher, the slots already hold what last went up in them from it.

**CREW-14.** CREW lists every seat of the composed vehicle, titled seats first and then the Passengers, each in part order and seat order, under its part's title (a payload's parts as "*payload* · *part*"). Because titled seats come first, a part with titled and untitled seats is headed twice: once among the titled seats and again among the Passengers. A row is the seat's title, its console's mark and name, and a list of "— empty —" and the available kerbals no other seat holds, each with a trait letter ("Bill Kerman · E"). It opens with the server's suggestion; choosing a kerbal sends the crew of every seat, and from then on the choices are the player's. A vehicle with no seats says it goes up uncrewed.

**CREW-15.** Under a seat, one amber line for each warning (the vehicle's own under the first seat): "Bob Kerman is a Scientist, not a Pilot", "Bob Kerman cannot fly: this seat is the flight controls", "Kerbal X has no pilot at its flight controls and no probe core: it cannot be flown". None of them dims LAUNCH; a refusal (CREW-2) does, with its reason beside it.

- LAUNCH is lit when the server would launch the mission; otherwise the reason is beside it in the server's words ("Payload 2 has no craft", PAY-13). The dialog closes when the server has launched it, and shows the refusal in its place otherwise.
- With no connection to nova-server it says so and LAUNCH stays dim.

### 7.9 The editor's thermal section

**THERM-9.** Drawn for a craft that makes heat or can take it. *HEAT MADE* with its total; *COOLING* with a row each for the radiators in Kerbin's sunlight, the radiators in shadow, the evaporators and the coolant (tagged NH3, in joules), the last two only where the craft has them. Under them, how far the heat goes beyond the radiators in sunlight, or what they have to spare; and, where it goes beyond them, how long the coolant alone takes it, in the Kerbin calendar, or "no coolant". A last line says that all figures are for vacuum. No gauges or controls, as in the power section.

## 8. The tank loadout editor

The TANKS section of the editor's rack (`components/editor/TanksView`, `TankRowEditor`), on the craft document and the catalogue (`EDITOR_CRAFT`, `CATALOG`, `SetTankLoadout`, `LoadTanksForEngine`, `SetTankFeeds`; topic-protocol §5.4, §5.5). It holds no tables of resources, densities, insulation or mixtures: what a resource is and what a tier does come from the catalogue, which engines draw from a tank from the document, and whether a loadout fits is the server's to say.

```
▾ TANKS
  1 not loaded: it launches empty
  ▾ CT-2 Cryogenic Tank            LH2 + LOX              54%
      CAPACITY                                  2650 / 2800 L
      [ LH2 1800 L         | LOX 760 L    | FREE 150 ]
      STARTING AMOUNT
      LH2 ▮▮▮▮▮▮▯▯▯▯   0  F   1200 L   0.08 t
      LOX ▮▮▮▮▮▮▮▮▮▮   0  F    760 L   0.87 t
      THERMAL   MLI  Heavy MLI  BAC  ZBO
        holds 1800 L, hw 90 L   OFF 4.320 %/d   ON 0.432 %/d  3.6 W
      FEEDS
        ■ its own stage
        □ what stage 1 drops: no engine                  FEED
      Σ MASS  996 kg                                    BALANCE
  ▸ FL-T400 Fuel Tank ×4           RP1 + LOX, feeds 1 more  100%
  ▸ FL-T200 Fuel Tank              emptied by hand          empty
```

**TANK-34.** One row per tank volume: its part's title, what it holds ("RP1 + LOX"), and how full it starts (what its tanks start with over their capacity). Right-clicking a tank part in the scene opens its row (EDIT-37). A part's tank volume is divided into tanks, one resource each; its loadout is those tanks (`design/tanks.md`).

**EDIT-63.** Symmetric tanks loaded alike are one row with a count ("×2"), changed as one in one command; a member loaded differently is a row of its own ("1 of 2").

**TANK-35.** CAPACITY: a bar to scale, a tile per tank by the room it takes (capacity and insulation) in its resource's hue, with its code and litres, and FREE for what is left; at the head, what is used of the tank volume.

**TANK-36.** A tank is grown or shrunk by dragging the handle at its right edge, or focusing it and pressing Left or Right; only that tank changes, against what is free. × on a tank removes it.

- Right-clicking the bar offers Change to (another resource, keeping the litres), Add resource (it takes what is free) and Balance for an engine. Only fluids the tank volume may hold are offered.

**TANK-41.** STARTING AMOUNT: per tank, a gauge the player drags or steps with the keys, 0 and F to empty and fill it, the amount in litres (which can be typed), and its mass in tonnes.

**TANK-57.** The gauge sends one change when it is let go, and one per key: Left and Right a hundredth of the tank, Shift or Page Up and Down a tenth, Home empty, End full. Within half a percent of either end it lands on that end exactly.

**TANK-40.** Each tank's starting amount has its mass beside it, and Σ MASS under the tanks is the tank volume's contents in all (for a symmetric row, EACH).

**TANK-42.** A change is sent a quarter of a second after the player's last edit, as the whole loadout, so a run of edits is applied once. Closing the tank's row within that quarter sends the change at once; a change that cannot be sent yet (another on its way, the connection lost) keeps the row open until it goes. Undo steps back through the editor's history.

**TANK-43.** The editor does not decide whether a loadout fits. It shows what is free, sends what was asked, and shows the server's reason when a change is refused, inside the tank volume it is about, which opens; the tank volume goes back to what the server holds.

- One change at a time: while one is on its way, every control of every tank volume waits and is dimmed.
- Hovering a row lights its parts.
- Status lines, drawn in the section: "NO SERVER ADDRESS", "WAITING FOR NOVA-SERVER", "NO CRAFT OPEN", and over the loadouts as last reported "CONNECTION LOST · loadouts as last reported, not to be changed". Only a craft with no tanks leaves the section out. Without the catalogue the loadout can be read, not changed.

### 8.1 Tanks that start empty

**TANK-22.** A tank not loaded yet says so on its row: a grey ring, why, and "empty"; open, its bar reads NOT LOADED and a paragraph says why and what would change it (no engine yet; or no engine draws from it, "It is balanced for one when one does"), ending "Left like this it launches empty."

**TANK-56.** A tank the player emptied reads "emptied by hand" and "empty", its bar EMPTIED, and says what would fill it again (BALANCE, AUTOMATIC where no engine draws from it, RESET for a fixed part, or adding a resource).

**TANK-30.** There is no list of warnings about a craft. The section's note counts tanks not loaded, emptied and starting part full ("1 not loaded: it launches empty"); with none of them there is no note. Nothing is amber: launching a tank empty may be what the player wants.

### 8.2 Insulation

**TANK-18.** THERMAL, under a tank that boils off: the tiers as a track of choices (the catalogue's short names). Pointing at a tier shows what it would do for this tank before it is chosen: what the tank would hold, the litres its hardware takes, and per cooler stage the boil-off and the cooler's power.

**TANK-19.** Boil-off is written as a percentage of capacity per day to three decimals ("0.300 %/d").

- A change of tier keeps the room the tank takes: what it holds becomes what that room holds under the new tier, so a change of tier always fits.

### 8.3 Balance

**TANK-45.** One button beside Σ MASS. BALANCE fills the tank with what the first engine that draws from it burns, in its proportions; it is dimmed while the tank is balanced for that engine. Another engine that draws from it is chosen from the bar's right-click menu (Balance for). Where no engine draws from the tank, AUTOMATIC hands it back to the server, which balances it for the first that comes to.

**ENG-24.** An engine's propellants are shown as percentages by volume ("CH4 44% + LOX 56%"), on BALANCE.

**TANK-29.** A fixed part (a solid motor's grain, a tank built for one resource) offers no other resource, and has RESET in place of BALANCE.

### 8.4 Feed marks

**STAGE-43.** FEEDS: the tank's own stage first (not a choice), then a FEED latch for each other stage, named by what that stage drops, with the engines that leave with it. A mark that names no stage any part leaves with is listed as feeding nothing, with REMOVE. A marked tank's row says how many other stages it feeds ("feeds 1 more"), and the staging stack says it under the stage that drops it (§6). A mark is a stage of the stack, whatever number it has after a reorder (STAGE-21). A solid motor's grain has no FEEDS (ENG-14).

## 9. Other scenes

- **Main menu.** The mark (§2), and nothing else.
- **Space centre.** Nothing but the Launch dialog (§7.8), which a click on the launch pad opens in place of stock's craft list (EDIT-68). The click is KSP's visual state, carried to the UI over Dragonglass; what is launched is set up and launched through nova-server. The runway opens nothing (EDIT-32).
- **R&D.** A full-screen scene in place of stock's building: tabs (the science archive; the tech tree), the bodies with their completion on the left and the selected body's detail on the right: its atmospheric layers, long-term-study cells, and what has been observed. Exit or Escape leaves it.
- **The tracking station and map view are KSP's own** and show Nova's vessels; Nova draws nothing over them.

## 10. Cost

The page is an offscreen Chromium composited into the game frame, with a transparent background.

- **No `backdrop-filter`.** It has no pixels to sample. The grain is one painted texture.
- **A collapsed section is hidden, not unmounted**, so its summary stays current.
- **Fonts** are bundled; nothing is fetched.

## 11. Open questions

1. **Calendar.** Durations use the Kerbin six-hour day, while boil-off is per Earth day of 86 400 s (TANK-19). Whether other rates should follow one calendar is open.
