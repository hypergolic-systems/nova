# Decisions

One log of design decisions, open and decided. How it is used: [`README.md`](README.md) §4. Only the owner closes a decision; closing one means recording the date and the decision here and updating the rules it names.

- An id (`DEC-n`) is stable and never reused. New entries take the next free number.
- *Rules* names the rules a decision affects. "No spec yet" means the system has no behaviour spec (§4); the decision waits there.
- This log does not repeat the architecture's own decision table (`specs/architecture.md` §2, D1 to D26) except where a decision fixes what the player sees or can do.
- The vision document's open questions (`specs/game-design.md` §7) stay with that document.

Sources seeded from, on 2026-12-13: `specs/architecture.md` §13; `specs/solver-spec.md` §9; `specs/topic-protocol.md` §12; `specs/ui-design.md` §13, §14.9, §16.9, §17.9, §19.5; `specs/part-data.md` §10–§11; the owner's working sessions of 2026-12-09 to 2026-12-13; and what the extraction of the first three specs found.

## 1. Decided

| Id | Question | Decision | Date | Rules |
|---|---|---|---|---|
| DEC-1 | What units and propellants does Nova use? | SI units and real propellants: RP-1, liquid oxygen, liquid hydrogen, methane, hydrazine, NTO, xenon, solid. The old design's values for stock parts are kept, not replaced by stock's. | 2026-12-10 | TANK-1, ENG-1, ENG-6 |
| DEC-2 | How big is a stock tank? | Stock tank sizes convert to volumes at 5 L per stock unit. (See DEC-71 for the kinds that do not follow it.) | 2026-12-10 | TANK-6 |
| DEC-3 | What of the old data's inconsistencies? | Scaling errors against the old design's own rules are corrected; design choices are not touched. | 2026-12-10 | TANK-8 |
| DEC-4 | Hydrogen stages have far less delta-v than in stock. Resize? | No. Hydrogen's low delta-v per tank volume is intended. | 2026-12-10 | ENG-5 |
| DEC-5 | Is the old nuclear thermal engine carried over? | No. It is dropped entirely, pending Nova's own design. | 2026-12-10 | ENG-3 |
| DEC-6 | What is a part nobody has designed? | Nothing has an identity in Nova unless explicitly designed. A part without a Nova definition is hidden in the editor. | 2026-12-10 | ENG-3, ENG-4, STAGE-12, STAGE-38, EDIT-4 |
| DEC-7 | Fuel lines? | No classic fuel lines. Tanks are marked as feeding stages; a tank that staging discards earlier drains before one discarded later, where feed allows. | 2026-12-09 | STAGE-16, STAGE-17, STAGE-20, STAGE-23 |
| DEC-8 | Who decides that a vessel comes apart? | Decoupling is decided by the server; physics break-ups are reported by the client. | date not recorded (2026-12-09 to 2026-12-13) | STAGE-9, STAGE-15 |
| DEC-9 | What happens to a part's configuration while it is detached? | A detached, held part keeps its id and configuration and gets them back on re-attach. | date not recorded | TANK-31, STAGE-34, EDIT-1, EDIT-6 |
| DEC-10 | What does a new tank hold, and who may change it? | Editor tanks start uninitialised (no contents, flagged). Connecting an engine creates the initial contents at that engine's mixture. Automatic loading only ever changes a tank the player has not interacted with; any player configuration, adding insulation included, freezes it. Balance is an explicit instruction to load a tank for an engine, and it keeps the player's chosen insulation. | 2026-12-11 | TANK-22, TANK-23, TANK-24, TANK-44, STAGE-18 |
| DEC-11 | Is there a list of things wrong with a craft? | No. There is no list of craft warnings or notices; a tank's own row shows that it is not loaded. An unloaded tank launches empty and launch is not refused. | 2026-12-11 | TANK-30, EDIT-29 |
| DEC-12 | Insulation, coolers and how boil-off is stated? | As the old design had them: MLI 100 %; Heavy MLI 10 %, 5 % volume; BAC 10 % passive and 1 % active, 5 % volume, one cooler stage; ZBO 10 % and 0 %, 10 % volume, two stages. Boil-off is expressed per Earth day (86 400 s). | 2026-12-11 | TANK-12, TANK-13, TANK-19 |
| DEC-13 | Is cabin air a tank? | No. Cabin atmosphere is a store distinct from tanks: cabin CO₂ is a hazard level and cannot be vented; tanked gas can. | date not recorded | TANK-21; life support (no spec yet) |
| DEC-14 | Whose staging? | Nova's own: the order is held in the craft document on the server, and stock's staging stack is not used. No stopgap integrations with stock features Nova is replacing. | 2026-12-11 | STAGE-1 |
| DEC-15 | How does a solid motor behave? | It ignites when staged, ignores the throttle and burns to depletion, including after being dropped. | date not recorded | ENG-13 |
| DEC-16 | What does the player fly after a break-up? | The server chooses: a controllable piece of that break-up, else the nearest controllable stable vessel, else the flight ends at the tracking station. | 2026-12-10 | STAGE-15; vessel lifecycle (no spec yet) |
| DEC-17 | Tracking station? | The stock tracking station is the base, with Nova hover cards on top. Nova's UI never tracks moving 3D positions. | 2026-12-10 | Tracking station (no spec yet) |
| DEC-18 | Who owns attitude control? | The client owns SAS and attitude control; the server owns the mode, the targets and the resource accounting. The split is open to revision. | 2026-12-10 | ENG-17; command and control (no spec yet) |
| DEC-19 | May a background vessel's resources lag the clock? | Only while no UI is subscribed to them and nothing else is changing them. An event that should stop time warp must not be passed. (The mechanism is DEC-61.) | 2026-12-10 | Time and warp (no spec yet) |
| DEC-20 | What of a designed feature the implementation cannot support yet? | It is a gap to build, not to drop. | date not recorded | [`README.md`](README.md) §4 rule 4 |
| DEC-120 | Does a fuel cell switch on the vessel's total charge, and is the threshold behaviour kept? | Yes: it starts when the batteries together fall below 20 % and stops when they rise above 80 %, and runs all the time with no battery. The thresholds are gameplay in their own right, no longer a workaround for a solver without prioritised sources. Not decided, and not to be built: thresholds the player sets, or a manual switch. | 2026-12-13 | POW-15 |
| DEC-121 | When there is more power than is wanted, which source is turned down: every generator by the same fraction (old), or a fuel cell before solar panels and RTGs? | Sources are prioritised: a fuel cell is turned down first, also while it is switched on; the old equal curtailment (POW-17) is withdrawn as the old solver's limitation. | 2026-12-13 | POW-17, POW-41 |
| DEC-21 | Where does drain order come from, and what refills first? | Drain order is derived from staging; the store drained first is refilled last. A fuel cell is a producer and yields propellant to loads. | date not recorded (`specs/solver-spec.md` §9 questions 2, 8, 11) | STAGE-23, STAGE-25, POW-14 |

## 2. Open: tanks, staging, engines

| Id | Question | Provisional answer | Rules |
|---|---|---|---|
| DEC-24 | Is stock's delta-v readout switched off? | Off. Nova's own figures are STAGE-29. | STAGE-29 |
| DEC-28 | Are feed marks made by stage number or by decoupler? Per part or per tank? Can they change in flight? | By stage number, per part, fixed at launch. The player sets marks in the editor (STAGE-42). | STAGE-20, STAGE-21 |
| DEC-29 | Do boosters dropped by the same event share propellant? | They do. In the old design they did not. | STAGE-22 |
| DEC-32 | Are loadout changes sent per change, or drafted and applied? The old editor applied each change 0.25 s after the last edit and had a Revert to the loadout the row was opened with. The alternative sends every change at once as one whole loadout, has no Revert, and steps back with the craft bar's Undo through the editor's history (`specs/ui-design.md` §18.2, §19). | Per change. | TANK-42 |
| DEC-33 | Does the server refuse a bad loadout, or does the UI grey out what would be refused? | The server refuses and the UI shows its reason. | TANK-43 |
| DEC-34 | Several engines that burn different things reach one empty tank. Which loads it? | The earliest to fire, then the first in the craft's order. | TANK-26 |
| DEC-35 | Do only engines load tanks, or also RCS thrusters and fuel cells? | Only engines. | TANK-27 |
| DEC-36 | May a staging change connect an engine to a tank and so load it? | Yes. | TANK-28 |
| DEC-37 | Cooling hydrogen costs about 125 W per 2000 L under BAC by the old formulas. Is that the intended cost? | The old formulas stand. | TANK-13 |
| DEC-40 | Which class are cryocoolers in when power is short? | With avionics, as in the old design (TANK-15): a shortage is shared between them. | TANK-15, POW-18 |
| DEC-41 | Does a copy take its source's stage as well as its configuration? | Both. | TANK-32, STAGE-36, EDIT-7 |
| DEC-43 | Is an empty tank in the editor shown dim, or as a caution? | Dim, with a grey mark and "empty". | TANK-30 |
| DEC-46 | Which tank outputs vent by default, and is venting automatic or a valve the player works? | Not designed. | TANK-21 |
| DEC-47 | Does default staging follow stock's rule verbatim (a core engine under radial boosters fires last)? | Verbatim. | STAGE-6 |
| DEC-48 | Is removing a non-empty stage refused, or are its parts merged into a neighbour? | Refused. | STAGE-32 |
| DEC-49 | Which way up is the staging stack, and how are stages numbered? | First to fire at the bottom, numbered 1. Stock numbers the other way. | STAGE-26, STAGE-27 |
| DEC-50 | Rows with titles, or icons? | Rows. | STAGE-28 |
| DEC-51 | Is the stack a section of the editor's rack, or a panel of its own? | A section of the rack. | STAGE-39 |
| DEC-52 | "Cannot launch" is shown in amber, though a design otherwise shows no amber. Keep the exception? | Amber. | STAGE-38, EDIT-28 |
| DEC-53 | Should something follow the pointer while a part is dragged? | No drag ghost. | STAGE-33 |
| DEC-62 | Where does "Add stage" put the new stage? | Last to fire; the player moves it. | STAGE-32 |
| DEC-63 | Do equal tanks drain in proportion to their level, or by equal fraction of capacity? | In proportion to level. | STAGE-24 |
| DEC-64 | Is a flow limit per connection between stages wanted, besides the limit per tank (TANK-9)? | Not decided. | TANK-9, STAGE-20 |
| DEC-67 | Are the parts the old design removed still removed (jets, R.A.P.I.E.R., liquid-fuel fuselages, stack separators)? | They have no definition and are hidden. | ENG-4, STAGE-12 |
| DEC-70 | Which resources may a general tank be given? The old UI offered six and left out NTO; the old code took anything. | Any fluid, NTO included; not solid propellant. | TANK-3, TANK-37 |
| DEC-71 | "5 L per stock unit" has no stated exception, but monopropellant is 4 L per unit, xenon 0.05 L, and solids keep stock's mass. Are those intended? | As the old data had them. | TANK-6, TANK-7 |
| DEC-72 | Is a tank that was loaded *automatically* frozen too, or is it reloaded when its engine is replaced by one that burns something else? | Frozen. | TANK-25 |
| DEC-73 | Which tanks have fixed contents? Should single-resource tanks (monopropellant, xenon) be reconfigurable as every tank was in the old editor? | Declared per part (`fixed_contents` in its definition): solid motors and the single-resource tanks. | TANK-29 |
| DEC-74 | What does Balance do to the rest of the tank? The old one rebalanced fuel and oxygen within the room they had and left other slices alone. The alternative fills the whole tank for one engine and removes what that engine does not burn. | The alternative: the whole tank, for the one engine. | TANK-44 |
| DEC-75 | Which joint does a decoupler cut: the one at its explosive node (the old design), or the one to its parent? | The one at its explosive node, as in the old design (STAGE-10). Where a craft does not say how the decoupler is attached: the parent's. | STAGE-10 |
| DEC-76 | Hydrolox: the old UI balanced at 74 : 26, the old engines burn 75 : 25. Confirm the engines' figure. | The engine's definition is the one source. | ENG-2, TANK-46 |
| DEC-77 | Flight tanks view: is the by-part arrangement wanted back, and should a low tank raise a caution by level alone (old: below 30 % and 10 %)? | By resource only; no caution from level. | TANK-48, TANK-51 |
| DEC-78 | What can be staged besides engines and decouplers? The old design staged landing legs that were set to wait for it. | Engines and decouplers only. | STAGE-3 |
| DEC-95 | Does setting only a starting amount make a tank "the player's" (never loaded automatically again, no longer shown as balanced for its engine)? | It does: any loadout with slices that the player sets does. | TANK-55 |
| DEC-96 | Choices for the editor's craft and its files: the craft's description is not a step of undo (like its name); renaming a file does not rename the open craft; deleting the open craft's file leaves the craft open and unsaved; "unsaved" compares the craft with what was last saved or opened and is true for any craft never saved; saving a craft with no parts is refused. | As described (`specs/topic-protocol.md` §5.4, §5.6). | The editor's craft ([`editor.md`](editor.md)) |
| DEC-108 | How the editor shows feed marks and empty tanks: marks as a switch per stage on the tank's row, stages named by what drops them in the stack with their engines, and a line under each stage of the stack for the tanks it drops and what they feed; an emptied tank told from an unloaded one by the bar (solid against dashed) and by "emptied by hand" with no mark. | As described. | STAGE-43, TANK-56 |
| DEC-109 | The starting-amount slider: one command per key press and per release, steps of a hundredth and a tenth, snapping to empty and full within half a percent. | As described. | TANK-57 |
| DEC-145 | The editor's propulsion section: the craft's engines with rated thrust and specific impulse, one row per definition with a count, a solid motor said to be one; under them the craft's dry mass and its mass at launch. | As described (UI, 2026-12-13). | ENG-27 |

## 3. Open: power and the editor's craft

| Id | Question | Provisional answer | Rules |
|---|---|---|---|
| DEC-22 | Old pod and probe-core battery sizes: 27 "scaling corrections" put every battery at 9 kJ per stock unit, which may have undone a deliberate re-spec by class of part. | The old design's capacity and rate for every battery. The correction was ordered by mistake: the old sizes are designed (a round mass of battery at 50 Wh/kg chosen by class of part, commits `83e8a03`, `582d622`, `dcfa3bf`; POW-5), and a port does not change designed values. Left open for the owner to close. | POW-5 |
| DEC-122 | Batteries on different stages: the old design pooled every battery of a vessel alike (POW-6); STAGE-25 (Designed) draws a battery that staging drops earlier first and charges it last. Is the old pooling wanted anywhere? | STAGE-25 everywhere; within a stage, the old pooling. | POW-6, STAGE-25 |
| DEC-124 | The editor's delta-v where the old code is silent: thrust-to-weight at ignition (STAGE-50); delta-v over the mass actually lost, boil-off included (STAGE-51); no delta-v for a craft that cannot be launched or a burn without end (STAGE-52). | As described. | STAGE-50, STAGE-51, STAGE-52 |
| DEC-140 | The editor's power budget in words: the balance at rated figures (surplus or deficit) and how long the batteries alone carry the rated loads (storage over consumption, POW-60). The old editor view showed the three totals only. | As described (UI, 2026-12-13). | POW-28, POW-60 |
| DEC-141 | In flight the loads are listed in the order they are served (avionics and cryocoolers, then lights and test loads), a group says "served first" or "served after", a consumer short of power says what it gets of what it asks, and a fact says how much is not served. The class is POW-18's, by device kind. | As described (UI, 2026-12-13). | POW-18, POW-61 |
| DEC-142 | The craft's delta-v in all, in the staging section's headline and under the stack (the old stack had it only as the bottom card's running total). | As described (UI, 2026-12-13). | STAGE-29, STAGE-61 |
| DEC-143 | Part information on a part already on the craft: an item of the right-click part menu that opens the part's card in the rack under the craft bar, not a popup at the pointer. The card shows a part's kind in words (an engine by its class), up to three headline figures, dry mass, and a group for each thing it has (engine: thrust, specific impulse, gimbal, mass flow, propellants by volume; tank volume; battery capacity; each rated electrical figure; command; decoupler). | As described (UI, 2026-12-13). The parts-list hover shows the same card (EDIT-36). | EDIT-36, EDIT-37, EDIT-60 |
| DEC-144 | A fuel cell row and a panel row each carry a level under them (the reactant store; how far a moving panel is unfolded; an RTG's output against new) with the time to its bound; the old view drew these as segment gauges without a time. | As described (UI, 2026-12-13). | POW-26, POW-62 |
| DEC-123 | What a server with no KSP's word on a part's model does: every panel at its full rating (POW-40), panels unfolding at once (POW-42). | As described. | POW-40, POW-42 |
| DEC-65 | How many priority classes are there, and are they fixed per kind of component or set by the player? | Two (`specs/solver-spec.md` §9 question 4). See DEC-40. | POW-18 |
| DEC-66 | Producer preference: a fixed rule (free before fuelled) or a rank the player sets? | Fixed (`specs/solver-spec.md` §9 question 3); DEC-121 decided the order, not whether a player may set it. | POW-41 |
| DEC-79 | Fairness within a class: equal satisfaction, or equal rate? | Satisfaction (`specs/solver-spec.md` §9 question 1). | POW-18 |
| DEC-80 | Is a process's role (load or producer) fixed per kind of component? | `specs/solver-spec.md` §9 question 8. | POW-14, POW-17 |
| DEC-81 | The old fuel cell, meant to start on the vessel's *total* charge, started when any one battery was low. | Superseded by DEC-120: on the total (2026-12-13). Left for the owner to close. | POW-15 |
| DEC-84 | Eclipses by daughter bodies. The architecture resolves them (D9); the old design did not (POW-10). How are they found? | Not periodic, so they do not fit the day/night schedule: one-off events found within each sunlight window (`specs/architecture.md` §13 item 7). | POW-10 |
| DEC-97 | The battery alarm. The old design had none in the simulation; its gauges turned to a caution below 30 % and an alert below 10 %, on the total and on each battery. Which thresholds, on what, and with what severity? | An alarm per battery, raised at 10 % and cleared at 15 %, shown as one caution with no alert level (POW-7). | POW-7, POW-8 |
| DEC-98 | How much do solar panels give? The old design assumed the vessel holds the best attitude for its own panel layout (four panels round a stack give about 1.4 panels' worth); it does not look at where the vessel points. The alternative is every panel at its full rating whenever the vessel is lit. | The old layout rule (POW-11). | POW-11 |
| DEC-99 | Should a vessel whose avionics are starved of power lose control? The old code never did; its comments (`Command.cs`, `Probe.cs`) and commit `e5c01c8` say it should, "eventually". | No effect. | POW-20 |
| DEC-100 | Lights. The old spotlight drew 50 W from launch with no switch, and gave no light (stock's module removed, Nova's empty). Are lights designed: a switch, light given, a class? | As the old design had it (POW-23): 50 W from launch, low class, no light. | POW-23 |
| DEC-101 | The three ReStock Plus drone cores' reaction wheels were written at stock's rate × 1000 (commit `dcfa3bf`, which says so) and "corrected" to 50 W per kN·m (RC-XS1 25 → 12.5 W, RC-M001 100 → 50 W, RC-XL001 600 → 1500 W). Keep the correction? | Corrected (`tools/stock-census/README.md` §10.1). | POW-22 |
| DEC-102 | The 1000 W test load on every command part: a player feature, a debugging aid kept out of part data, or dropped? (`tools/stock-census/README.md` §10.2 item 11.) | As the old design had it (POW-21): a switch in flight. | POW-21 |
| DEC-38 | An offset nudge under 0.1 mm is ignored. | Ignored. | EDIT-17 |
| DEC-39 | History holds 64 steps and is not saved. | So. | EDIT-16, EDIT-18; STAGE-37 |
| DEC-45 | May a craft with no command part launch? | Yes. | EDIT-30; STAGE-38 |
| DEC-93 | Craft bar and browser: where the bar is; the browser inline; New and Open ask only when the craft has changes no file holds (`EditorCraft.unsaved`); sorted by name; the list shows the mass as launched, with dry mass and the date under it. | `specs/ui-design.md` §19.5. | EDIT-23; EDIT-19 to EDIT-22 |
| DEC-103 | The editor's history. What is a step (not: loose parts held, put down or deleted; a report that restates the craft), and does undo restore configuration? The old editor's undo was stock's, whose snapshots hold no Nova state, so an undo reset loadouts to defaults. The alternative restores parts, configuration and staging exactly, and keeps configuration through every edit. | The alternative. | EDIT-12 to EDIT-15 |
| DEC-104 | Craft names and descriptions: a name up to 120 characters with no leading or trailing space and no control characters; a description up to 2000 characters, line breaks allowed. | So. | EDIT-10 |
| DEC-105 | Saving under another name: the file takes the new name, the craft in the editor keeps its own, and counts as saved against that file. Or should Save as rename the craft too, as stock's single name field did? | The craft keeps its name. | EDIT-20 |
| DEC-106 | Stock's launch checks are skipped: a vessel already on the pad, a craft with no control source (stock warned), and in career the facility's part, mass and size limits, unbought parts and funds. Which return, and as refusals or as warnings? | None is checked. | EDIT-31 |
| DEC-107 | Where craft files live: one directory for every game, or with each game as stock and the old mod kept them, with VAB and SPH apart and other games' crafts listed? | One directory, no VAB or SPH. | EDIT-19, EDIT-22 |
| DEC-146 | Does a solar panel left extended in the editor launch extended? The old module restored a save's state, and whether the craft file carried the editor state was not traced. | Every launch starts folded. | POW-12 |
| DEC-147 | The flight power section's arrangement against POW-26's three groups: storage first (charge row with time to empty or full, opening to each battery; a fact for what the batteries can move at most); supply in the order sources are used (panels with what they could give where turned down, their state: folded, extending or retracting with when the move ends, in shadow, "does not retract"; fuel cells "turned down", "out of reactants", "starts below 20%" or "running, stops above 80%"); demand in the order served; unsigned rows with a signed headline that says when charge reaches empty or full. Commands: a retract that includes a panel that cannot retract is refused whole; buttons say what a click does ("Switch on", "Switch off"), are dashed until the server answers, and a refusal is shown in the server's words under the section. | As described (UI, 2026-12-13; `specs/ui-design.md` §21). | POW-26, POW-27, POW-15, POW-8 |

## 4. Open: other systems

| Id | Question | Provisional answer, or where it is discussed | Waits for |
|---|---|---|---|
| DEC-23 | Background vessels in an atmosphere: follow the orbit to impact, destroy at 1 kPa as stock does, or model drag? | Kepler orbit to impact. | Vessel lifecycle |
| DEC-25 | A pinned or selected-vessel interactive view in the tracking station, with controls? | Designed in `specs/ui-design.md` §14; not agreed. | Tracking station |
| DEC-26 | A flight `NOTICES` topic: who raises notices, and with what severity? | Not decided. | Notices |
| DEC-27 | Does a malformed definition file refuse every game, or disable that part? | Refuses every game. | Part definitions |
| DEC-30 | Cabin CO₂ capacity: a full cabin store throttles the crew, which contradicts DEC-13. | Not decided (`specs/solver-spec.md` §3.4). | Life support |
| DEC-31 | Approximate cycle skipping. | `specs/solver-spec.md` §6.5, §9 question 17. | Time and warp |
| DEC-42 | The PRP tile's unit: percent, or delta-v with no unit? | `specs/ui-design.md` §16.9 item 8. | Vessel view |
| DEC-44 | Which events are critical enough to stop warp? | First thoughts in `specs/architecture.md` §13 item 10. | Time and warp |
| DEC-54 | Hover of map icons that lie under the docked summary. | From the owner's sessions; `specs/ui-design.md` §14 is the design it concerns. | Tracking station |
| DEC-55 | The annunciator overlaps the time bar at large manual UI scales. | At large manual scales (1.5 at 1080p) the annunciator and the time bar overlap. | Vessel view |
| DEC-56 | A retracted antenna's reach is hidden until it is deployed. | Hidden (from the owner's sessions). | Comms |
| DEC-57 | Two different hatch patterns are in use. | From the owner's sessions; not located in the documents. | Visual system |
| DEC-58 | Which parts the extracted attach nodes cover (what a server with no KSP stacks craft from; `specs/architecture.md` §5.6). | Not decided. | Part definitions |
| DEC-59 | 77 warnings at every start on an install without ReStock Plus. | `specs/part-data.md` §11 item 19. | Part definitions |
| DEC-60 | The two deprecated stock definitions, `HighGainAntenna5` and `Size2LFB`. | Both are defined. | Part definitions |
| DEC-61 | Worker-owned background simulation, and running ahead to a proven horizon. | Agreed in principle, not decided (`specs/architecture.md` §13 item 10). | Time and warp |
| DEC-68 | What the old data left half-done: stock propellant left on pods and probes, the OKTO2's missing antenna and battery. | `tools/stock-census/README.md` §10.2; `specs/part-data.md` §11 item 13. | Part definitions |
| DEC-69 | One calendar: durations use the Kerbin six-hour day while boil-off uses the Earth day. | `specs/ui-design.md` §13 item 1; boil-off is settled by DEC-12. | Time and warp |
| DEC-82 | Solver questions with no player-facing side yet: trajectory tolerance, dynamic range, missing invariants, skipping across short advances. | `specs/solver-spec.md` §9 questions 6, 13, 14, 18. | Solver |
| DEC-83 | Nova-owned body definitions; and whether the consistency check between KSP's files and the server's returns before release. | `specs/architecture.md` §13 item 5. | Part definitions |
| DEC-85 | What Recover is worth. | Nothing (`specs/architecture.md` §13 item 8). | Career |
| DEC-86 | Which vessels are materialised: by distance from the active vessel (2.3 km in, 2.5 km out). | Proposed (`specs/architecture.md` D22). | Vessel lifecycle |
| DEC-87 | Protocol questions: who is told the active vessel first; clock drift tolerance; part definitions in the catalogue; the rate shown under warp; more than one UI client. | `specs/topic-protocol.md` §12 items 1, 2, 3, 5, 6. Item 3 concerns ENG-22. | Protocol |
| DEC-88 | Inspecting and commanding a vessel the player is not flying. | Assumed yes (`specs/ui-design.md` §13 item 2). | Vessel view |
| DEC-89 | Who sets severity thresholds, and does Acknowledge persist? | `specs/ui-design.md` §13 items 5, 6. | Notices |
| DEC-90 | Visual-system choices awaiting the owner: no resource colours, no brand colour, default UI scale, the 400 px view, the tile set and its order. | `specs/ui-design.md` §13 items 3, 4, 7, 8, 9. | Visual system |
| DEC-91 | Tracking station layout: where the selected vessel docks; four stores and three notices at a glance; 70 ms before the first card. | `specs/ui-design.md` §14.9 items 2, 3, 5. | Tracking station |
| DEC-92 | Vessel view choices: key stores at every depth; sections closed by default; engines and tanks in one section; a map-selected vessel docks as a summary; derived time left; finer power-device kinds. | `specs/ui-design.md` §16.9 items 1 to 5, 7. (Item 6, the reactor's bar, fell with DEC-5.) | Vessel view |
| DEC-94 | Ablator, parachute drag, and where career data (tech, cost) comes from. | `specs/part-data.md` §11 items 16, 17, 18. | Part definitions |

## 5. Systems with no spec yet

In the order they should be extracted, with the reason for each:

Electrical power and the editor's craft, first and second in this list when it was written, now have specs: [`power.md`](power.md) and [`editor.md`](editor.md).

3. **Command and control**: probe cores and their command store, SAS, reaction wheels, RCS, attitude. ENG-12, ENG-17 and ENG-19 depend on it.
4. **Thermal**: radiators, the heat bus, RTG and ion-engine heat. TANK-14, TANK-52 and ENG-18 wait on it.
5. **Vessel lifecycle, time and warp, the tracking station**: mostly decided in `specs/architecture.md`; a spec protects it (DEC-16, DEC-17, DEC-19, DEC-23, DEC-44, DEC-61).
6. **Comms**, then **science**, then **crew and life support**, docking ports and landing legs.
