# Decisions

One log of design decisions, open and decided. How it is used: [`README.md`](README.md) §4. Only the owner closes a decision; closing one means recording the date and the decision here and updating the rules it names.

- An id (`DEC-n`) is stable and never reused. New entries take the next free number.
- *Rules* names the rules a decision affects. "No spec yet" means the system has no behaviour spec (§4); the decision waits there.
- Every Provisional rule points at an entry here.
- This log does not repeat the architecture's own decision table (`specs/architecture.md` §2, D1 to D26) except where a decision fixes what the player sees or can do.
- The vision document's open questions (`specs/game-design.md` §7) stay with that document.

Sources seeded from, on 2026-12-13: `specs/architecture.md` §13; `specs/solver-spec.md` §9; `specs/topic-protocol.md` §12; `specs/ui-design.md` §13, §14.9, §16.9, §17.9, §19.5; `specs/part-data.md` §10–§11; the owner's working sessions of 2026-12-09 to 2026-12-14.

## 1. Decided

| Id | Question | Decision | Date | Rules |
|---|---|---|---|---|
| DEC-1 | What units and propellants does Nova use? | SI units and real propellants: RP-1, liquid oxygen, liquid hydrogen, methane, hydrazine, NTO, xenon, solid. Stock parts take the values of Nova's own data (`legacy/configs/overrides`), not stock's. | 2026-12-10 | TANK-1, ENG-1, ENG-6 |
| DEC-2 | How big is a stock tank? | Stock tank sizes convert to volumes at 5 L per stock unit. (See DEC-71 for the kinds that do not follow it.) | 2026-12-10 | TANK-6 |
| DEC-3 | What of inconsistencies in Nova's part data? | Scaling errors against the data's own rules are corrected; design choices are not touched. | 2026-12-10 | TANK-8 |
| DEC-4 | Hydrogen stages have far less delta-v than in stock. Resize? | No. Hydrogen's low delta-v per tank volume is intended. | 2026-12-10 | ENG-5 |
| DEC-5 | Is there a nuclear thermal engine? | No, until Nova designs its own. | 2026-12-10 | ENG-3 |
| DEC-6 | What is a part nobody has designed? | Nothing has an identity in Nova unless explicitly designed. A part without a Nova definition is hidden in the editor. | 2026-12-10 | ENG-3, ENG-4, STAGE-12, EDIT-4, EDIT-28 |
| DEC-7 | Fuel lines? | No classic fuel lines. Tanks are marked as feeding stages; a tank that staging discards earlier drains before one discarded later, where feed allows. | 2026-12-09 | STAGE-16, STAGE-17, STAGE-20, STAGE-23 |
| DEC-8 | Who decides that a vessel comes apart? | Decoupling is decided by the server; physics break-ups are reported by the client. | date not recorded (2026-12-09 to 2026-12-13) | STAGE-9, STAGE-15 |
| DEC-9 | What happens to a part's configuration while it is detached? | A detached, held part keeps its id and configuration and gets them back on re-attach. | date not recorded | TANK-31, EDIT-1, EDIT-6 |
| DEC-10 | What does a new tank hold, and who may change it? | Editor tanks start uninitialised (no contents, flagged). Connecting an engine creates the initial contents at that engine's mixture. Automatic loading only ever changes a tank the player has not interacted with; any player configuration, adding insulation included, freezes it. Balance is an explicit instruction to load a tank for an engine, and it keeps the player's chosen insulation. | 2026-12-11 | TANK-22, TANK-23, TANK-24, TANK-44, STAGE-18 |
| DEC-11 | Is there a list of things wrong with a craft? | No. There is no list of craft warnings or notices; a tank's own row shows that it is not loaded. An unloaded tank launches empty and launch is not refused. | 2026-12-11 | TANK-30, EDIT-29 |
| DEC-12 | Insulation, coolers and how boil-off is stated? | MLI 100 %; Heavy MLI 10 %, 5 % volume; BAC 10 % passive and 1 % active, 5 % volume, one cooler stage; ZBO 10 % and 0 %, 10 % volume, two stages. Boil-off is expressed per Earth day (86 400 s). | 2026-12-11 | TANK-12, TANK-13, TANK-19 |
| DEC-13 | Is cabin air a tank? | No. Cabin atmosphere is a store distinct from tanks: cabin CO₂ is a hazard level and cannot be vented; tanked gas can. | date not recorded | TANK-21; life support (no spec yet) |
| DEC-14 | Whose staging? | Nova's own: the order is held in the craft document on the server, and stock's staging stack is not used. No stopgap integrations with stock features Nova is replacing. | 2026-12-11 | STAGE-1 |
| DEC-15 | How does a solid motor behave? | It ignites when staged, ignores the throttle and burns to depletion, including after being dropped. | date not recorded | ENG-13 |
| DEC-16 | What does the player fly after a break-up? | The server chooses: a controllable piece of that break-up, else the nearest controllable stable vessel, else the flight ends at the tracking station. | 2026-12-10 | STAGE-15; vessel lifecycle (no spec yet) |
| DEC-17 | Tracking station? | The stock tracking station is the base, with Nova hover cards on top. Nova's UI never tracks moving 3D positions. | 2026-12-10 | Tracking station (no spec yet) |
| DEC-18 | Who owns attitude control? | The client owns SAS and attitude control; the server owns the mode, the targets and the resource accounting. The split is open to revision. | 2026-12-10 | ENG-17; command and control (no spec yet) |
| DEC-19 | May a background vessel's resources lag the clock? | Only while no UI is subscribed to them and nothing else is changing them. An event that should stop time warp must not be passed. (The mechanism is DEC-61.) | 2026-12-10 | Time and warp (no spec yet) |
| DEC-20 | What of a designed feature the implementation cannot support yet? | It is a gap to build, not to drop. | date not recorded | [`README.md`](README.md) §4 rule 4 |
| DEC-120 | Does a fuel cell switch on the vessel's total charge, with thresholds? | Yes: it starts when the batteries together fall below 20 % and stops when they rise above 80 %, and runs all the time with no battery. The thresholds are gameplay in their own right. Not decided, and not to be built: thresholds the player sets, or a manual switch. | 2026-12-13 | POW-15 |
| DEC-121 | When there is more power than is wanted, which source is turned down: every generator by the same fraction, or a fuel cell before solar panels and RTGs? | Sources are prioritised: a fuel cell is turned down first, also while it is switched on. | 2026-12-13 | POW-41 |
| DEC-21 | Where does drain order come from, and what refills first? | Drain order is derived from staging; the store drained first is refilled last. A fuel cell is a producer and yields propellant to loads. Batteries have no drain order (DEC-122). | date not recorded (`specs/solver-spec.md` §9 questions 2, 8, 11) | STAGE-23, STAGE-25, POW-14 |
| DEC-49 | How are stages numbered? | In firing order: stage 1 fires first; a stage keeps its number as earlier stages fire. | 2026-12-14 | STAGE-26, STAGE-21, STAGE-42, STAGE-6 |
| DEC-122 | Do batteries on different stages drain in staging order, or as one pool? | All of a vessel's batteries are one pool and drain equally; staging gives them no order. | 2026-12-14 | POW-6, STAGE-25 |
| DEC-84 | Is a vessel in shadow behind any body, moons included? (How eclipses are found: `specs/architecture.md` §13 item 7.) | Yes: a vessel is in shadow while any body, moons included, stands between it and the Sun. | 2026-12-14 | POW-10 |
| DEC-149 | Does air pressure change an engine's performance? | Yes. Specific impulse follows the engine's Isp curve against ambient pressure; its definition carries the curve (stock engines have one, `atmosphereCurve`). Propellant mass flow at a given throttle does not depend on pressure, so thrust follows from specific impulse and falls in air. | 2026-12-14 | ENG-7, ENG-8, STAGE-29 |
| DEC-150 | Can the firing order be changed in flight? | Yes, as in KSP; flight uses Nova's live staging stack. | 2026-12-14 | STAGE-41, STAGE-30 |
| DEC-40 | Where are cryocoolers when power is short? | Avionics are the last consumers to drop out; cryocoolers are served after them. | 2026-12-14 | TANK-15, POW-18 |
| DEC-107 | Where craft files live, and launch sites. | Craft files belong to a save, one list per save whichever building made them; other saves' crafts are never listed or opened. One launch site, the launch pad. | 2026-12-14 | EDIT-19, EDIT-22, EDIT-61, EDIT-32 |
| DEC-166 | Subassemblies? | None. Nova will design its own modular building later. | 2026-12-14 | EDIT-62 |
| DEC-167 | Crew assignment before launch: stock's or Nova's? | Nova's; stock does not understand Nova's parts. | 2026-12-14 | EDIT-34 |
| DEC-50 | In what order are a stage's parts? | By kind: decouplers, then engines, then the rest. | 2026-12-14 | STAGE-28 |

## 2. Open: tanks, staging, engines

| Id | Question | Provisional answer | Rules |
|---|---|---|---|
| DEC-24 | Is KSP's own delta-v readout switched off? | Off. Nova's own figures are STAGE-29. | STAGE-29 (presentation, `specs/ui-design.md` §21.3) |
| DEC-28 | Are feed marks made by stage number or by decoupler? Per part or per tank? Can they change in flight? | By stage number, per part, fixed at launch. The player sets marks in the editor (STAGE-42). | STAGE-20, STAGE-21, STAGE-42 |
| DEC-29 | Do boosters dropped by the same event share propellant? | They do. | STAGE-22 |
| DEC-32 | Are loadout changes applied a quarter of a second after the last edit, with a Revert to the loadout the tank had when its row was opened (TANK-42); or is every change sent at once as one whole loadout, with no Revert, stepped back with the craft bar's Undo through the editor's history (`specs/ui-design.md` §18.2, §19)? | Every change at once; Undo, no Revert. | TANK-42, TANK-58 |
| DEC-33 | Does the server refuse a bad loadout, or does the UI grey out what would be refused? | The server refuses and the UI shows its reason. | TANK-43 |
| DEC-34 | Several engines that burn different things reach one empty tank. Which loads it? | The earliest to fire, then the first in the craft's order. | TANK-26 |
| DEC-35 | Do only engines load tanks, or also RCS thrusters and fuel cells? | Only engines. | TANK-27 |
| DEC-36 | May a staging change connect an engine to a tank and so load it? | Yes. | TANK-28 |
| DEC-37 | Cooling hydrogen costs about 125 W per 2000 L under BAC (TANK-13). Is that the intended cost? | It stands. | TANK-13 |
| DEC-41 | Does a copy take its source's stage as well as its configuration? | Both. | TANK-32, EDIT-7 |
| DEC-43 | Is an empty tank in the editor shown dim, or as a caution? | Dim, with a grey mark and "empty". | TANK-30 |
| DEC-46 | Which tank outputs vent by default, and is venting automatic or a valve the player works? | Not designed. | TANK-21 |
| DEC-47 | Does default staging follow KSP's rule verbatim (a core engine under radial boosters fires last)? | Verbatim. | STAGE-6 |
| DEC-48 | Is removing a non-empty stage refused, or are its parts merged into a neighbour? | Refused. | STAGE-32 |
| DEC-155 | Which way up is the staging stack drawn? | First to fire at the bottom, as the rocket stands; each end says which it is in words. | STAGE-27 |
| DEC-51 | Is the stack a section of the editor's rack, or a panel of its own? | A section of the rack. | STAGE-39 |
| DEC-52 | "Cannot launch" is shown in amber, though a design otherwise shows no amber. Keep the exception? | Amber. | EDIT-28 |
| DEC-53 | Should something follow the pointer while a part is dragged? | No drag ghost. | STAGE-33 |
| DEC-62 | Where does "Add stage" put the new stage? | Last to fire; the player moves it. | STAGE-32 |
| DEC-63 | Do equal tanks drain in proportion to their level, or by equal fraction of capacity? | In proportion to level. | STAGE-24 |
| DEC-64 | Is a flow limit per connection between stages wanted, besides the limit per tank (TANK-9)? | Not decided. | TANK-9, STAGE-20 |
| DEC-67 | Are jets, the R.A.P.I.E.R., liquid-fuel fuselages and stack separators Nova parts? | No: they have no definition and are hidden. | ENG-4, STAGE-12 |
| DEC-70 | Which resources may a general tank be given: six fluids without NTO, or any fluid? | Any fluid, NTO included; not solid propellant. | TANK-3, TANK-37 |
| DEC-71 | "5 L per stock unit" has no stated exception, but monopropellant is 4 L per unit, xenon 0.05 L, and solids keep stock's mass. Are those intended? | As the part data has them. | TANK-6, TANK-7 |
| DEC-72 | Is a tank that was loaded *automatically* frozen too, or is it reloaded when its engine is replaced by one that burns something else? | Frozen. | TANK-25 |
| DEC-73 | Which tanks have fixed contents? Are single-resource tanks (monopropellant, xenon) reconfigurable like any other tank? | Declared per part (`fixed_contents` in its definition): solid motors and the single-resource tanks. | TANK-29 |
| DEC-74 | What does Balance do to the rest of the tank: rebalance fuel and oxygen within the room they have and leave other slices alone, or fill the whole tank for one engine and remove what that engine does not burn? | The whole tank, for the one engine. | TANK-44 |
| DEC-75 | Which joint does a decoupler cut: the one at its explosive node, or the one to its parent? | The one at its explosive node (STAGE-10). Where a craft does not say how the decoupler is attached: the parent's. | STAGE-10 |
| DEC-76 | Hydrolox: 74 : 26 (the legacy UI's balance) or 75 : 25 (the engines' mixture)? | The engine's definition is the one source. | ENG-1, ENG-2 |
| DEC-77 | Flight tanks view: by part and by resource (TANK-48), or by resource only? Does a low tank raise a caution by level alone, below 30 % and 10 % (TANK-51)? | By resource only, one row per propellant over the vessel opening to its tanks; no caution from level alone: cautions come from the simulation's notices and forecasts. | TANK-48, TANK-51 |
| DEC-78 | What can be staged besides engines and decouplers? Landing legs set to wait for staging (STAGE-3)? | Engines and decouplers only. | STAGE-3 |
| DEC-95 | Does setting only a starting amount make a tank "the player's" (never loaded automatically again, no longer shown as balanced for its engine)? | It does: any loadout with slices that the player sets does. | TANK-55 |
| DEC-96 | Choices for the editor's craft and its files: the craft's description is not a step of undo (like its name); renaming a file does not rename the open craft; deleting the open craft's file leaves the craft open and unsaved; "unsaved" compares the craft with what was last saved or opened and is true for any craft never saved; saving a craft with no parts is refused. | As described (`specs/topic-protocol.md` §5.4, §5.6). | EDIT-11, EDIT-15, EDIT-24, EDIT-25, EDIT-26, EDIT-27 |
| DEC-108 | How the editor shows feed marks and empty tanks: marks as a switch per stage on the tank's row, stages named by what drops them in the stack with their engines, and a line under each stage of the stack for the tanks it drops and what they feed; an emptied tank told from an unloaded one by the bar (solid against dashed) and by "emptied by hand" with no mark. | As described. | STAGE-43, TANK-56 |
| DEC-109 | The starting-amount slider: one command per key press and per release, steps of a hundredth and a tenth, snapping to empty and full within half a percent. | As described. | TANK-57 |
| DEC-145 | The editor's propulsion section: the craft's engines with rated thrust and specific impulse, one row per definition with a count, a solid motor said to be one; under them the craft's dry mass and its mass at launch. | As described (UI, 2026-12-13). | ENG-27 |
| DEC-148 | Make atmospheric engine performance more realistic later, beyond an Isp curve? | The Isp curve alone (ENG-7). | ENG-7 |
| DEC-152 | A slice given another resource: does it keep its insulation tier when the new resource does not boil off, against TANK-11 (tiers only on resources that boil off)? | Not decided. | TANK-11, TANK-38 |
| DEC-153 | At what pressure are a stage's figures given: vacuum, sea level, or both in the editor; ambient in flight? | Vacuum in the editor (STAGE-29). | STAGE-29, ENG-7 |
| DEC-154 | When stages are reordered in flight, do feed marks follow the stage number or the decoupler they meant at launch (see DEC-28); can only stages still to fire be moved? | Not decided. | STAGE-41, STAGE-20, STAGE-21 |
| DEC-156 | May a part that can be staged be left out of the firing order altogether, so that it never fires? | As the rule states. | STAGE-4 |
| DEC-157 | May a stage be empty (one the player added and has not filled, skipped at launch), and does a stage that loses its last part cease to exist? | As the rule states. | STAGE-5 |
| DEC-158 | Can one member of a symmetry group be moved to another stage by itself, the group then shown as an entry in each stage with how many of the whole? | As the rule states. | STAGE-31 |
| DEC-159 | Does a decoupler that is its vessel's root separate nothing when staged, and does a decoupler in no stage never fire? | As the rule states. | STAGE-13 |
| DEC-160 | After a staged separation, does the player go on flying the side that has the vessel's root part, the dropped side becoming a new vessel? | As the rule states. | STAGE-14 |
| DEC-161 | Does a part get its default stage only once, the first time it is part of the craft, so that re-attaching it elsewhere does not restage it? | As the rule states. | STAGE-7 |
| DEC-162 | Does a change to a tank apply in one step to its symmetry counterparts loaded alike, and is a counterpart loaded differently changed, and shown, by itself? | As the rule states. | TANK-47 |
| DEC-163 | Can a tank be balanced only for an engine that draws from it; does it keep the engine it was last balanced for until its loadout is changed by hand; and does *Automatic* make it uninitialised again, loaded at once if an engine draws from it? | As the rule states. | TANK-45 |
| DEC-164 | In the editor, are an engine's propellants shown as percentages by volume where a tank offers to be balanced for it, and is a solid motor drawn differently from an engine that tanks feed? | As the rule states. | ENG-24 |
| DEC-165 | Are detached parts left out of the staging stack, a stage whose parts are all detached saying how many keep its place and offering no Remove, with one line counting them all? | As the rule states. | STAGE-35 |

## 3. Open: power and the editor's craft

| Id | Question | Provisional answer | Rules |
|---|---|---|---|
| DEC-22 | Pod and probe-core battery sizes: 27 "scaling corrections" put every battery at 9 kJ per stock unit, which may undo a deliberate sizing by class of part. | The part data's capacity and rate for every battery: a round mass of battery at 50 Wh/kg chosen by class of part (commits `83e8a03`, `582d622`, `dcfa3bf`; POW-5). Left open for the owner to close. | POW-5 |
| DEC-151 | Staged batteries: should batteries ever drain in staging order? | Not now: one pool (DEC-122). | STAGE-25, POW-6 |
| DEC-124 | The editor's delta-v: thrust-to-weight at ignition (STAGE-50); delta-v over the mass actually lost, boil-off included (STAGE-51); no delta-v for a craft that cannot be launched or a burn without end (STAGE-52). | As described. | STAGE-50, STAGE-51, STAGE-52 |
| DEC-140 | The editor's power budget in words: the balance at rated figures (surplus or deficit) and how long the batteries alone carry the rated loads (storage over consumption, POW-60), beside the three totals. | As described (UI, 2026-12-13). | POW-28, POW-60 |
| DEC-141 | In flight the loads are listed in the order they are served (avionics and cryocoolers, then lights and test loads), a group says "served first" or "served after", a consumer short of power says what it gets of what it asks, and a fact says how much is not served. The class is POW-18's, by device kind. | As described (UI, 2026-12-13). | POW-18, POW-61 |
| DEC-142 | The craft's delta-v in all, in the staging section's headline and under the stack. | As described (UI, 2026-12-13). | STAGE-29, STAGE-61 |
| DEC-143 | Part information on a part already on the craft: an item of the right-click part menu that opens the part's card in the rack under the craft bar, not a popup at the pointer. The card shows a part's kind in words (an engine by its class), up to three headline figures, dry mass, and a group for each thing it has (engine: thrust, specific impulse, gimbal, mass flow, propellants by volume; tank volume; battery capacity; each rated electrical figure; command; decoupler). | As described (UI, 2026-12-13). The parts-list hover shows the same card (EDIT-36). | EDIT-36, EDIT-37, EDIT-60 |
| DEC-144 | A fuel cell row and a panel row each carry a level under them (the reactant store; how far a moving panel is unfolded; an RTG's output against new) with the time to its bound. | As described (UI, 2026-12-13). | POW-26, POW-62 |
| DEC-123 | What a server with no KSP's word on a part's model does: every panel at its full rating (POW-40), panels unfolding at once (POW-42). | As described. | POW-40, POW-42 |
| DEC-65 | How many priority classes are there, and are they fixed per kind of component or set by the player? | Two (`specs/solver-spec.md` §9 question 4). See DEC-40. POW-18 states three, fixed per kind of device: avionics first; radiator pumps, cryocoolers and landing-leg motors second; the rest third (DEC-40). | POW-18 |
| DEC-66 | Producer preference: a fixed rule (free before fuelled) or a rank the player sets? | Fixed (`specs/solver-spec.md` §9 question 3); DEC-121 decided the order, not whether a player may set it. | POW-41 |
| DEC-79 | Fairness within a class: equal satisfaction, or equal rate? | Satisfaction (`specs/solver-spec.md` §9 question 1). | POW-18 |
| DEC-80 | Is a process's role (load or producer) fixed per kind of component? | `specs/solver-spec.md` §9 question 8. | POW-14 |
| DEC-81 | Does the fuel cell start on the vessel's total charge, or when any one battery is low? | Superseded by DEC-120: on the total (2026-12-13). Left for the owner to close. | POW-15 |
| DEC-97 | The battery alarm: which thresholds, on what, and with what severity? POW-8 has a caution below 30 % and an alert below 10 %, on the total and on each battery. | An alarm per battery, raised at 10 % and cleared at 15 %, shown as one caution with no alert level (POW-7). | POW-7, POW-8 |
| DEC-98 | How much do solar panels give: as if the vessel held the best attitude for its own panel layout, whatever it points at (four panels round a stack give about 1.4 panels' worth), or every panel at its full rating whenever the vessel is lit? | The layout rule (POW-11). | POW-11 |
| DEC-99 | Should a vessel whose avionics are starved of power lose control? Comments in `Command.cs` and `Probe.cs`, and commit `e5c01c8`, say it should, "eventually". | No effect. | POW-20 |
| DEC-100 | Lights: the spotlight draws 50 W from launch with no switch, and gives no light (POW-23). Are lights designed: a switch, light given, a class? | As POW-23 states. | POW-23 |
| DEC-101 | The three ReStock Plus drone cores' reaction wheels were written at stock's rate × 1000 (commit `dcfa3bf`, which says so) and corrected to 50 W per kN·m (RC-XS1 25 → 12.5 W, RC-M001 100 → 50 W, RC-XL001 600 → 1500 W). Keep the correction? | Corrected (`tools/stock-census/README.md` §10.1). | POW-22 |
| DEC-102 | The 1000 W test load on every command part: a player feature, a debugging aid kept out of part data, or dropped? (`tools/stock-census/README.md` §10.2 item 11.) | A switch in flight (POW-21). | POW-21 |
| DEC-38 | An offset nudge under 0.1 mm is ignored. | Ignored. | EDIT-17 |
| DEC-39 | History holds 64 steps and is not saved. | So. | EDIT-16, EDIT-18 |
| DEC-45 | May a craft with no command part launch? | Yes. | EDIT-28, EDIT-30 |
| DEC-93 | Craft bar and browser: where the bar is; the browser inline; New and Open ask only when the craft has changes no file holds (`EditorCraft.unsaved`); sorted by name; the list shows the mass as launched, with dry mass and the date under it. | `specs/ui-design.md` §19.5. | EDIT-23; EDIT-19 to EDIT-22 |
| DEC-103 | The editor's history. What is a step (not: loose parts held, put down or deleted; a report that restates the craft)? Does undo restore parts only, configuration returning to defaults, or parts, configuration and staging exactly, configuration lasting through every edit? | Parts, configuration and staging, exactly. | EDIT-12 to EDIT-15 |
| DEC-104 | Craft names and descriptions: a name up to 120 characters with no leading or trailing space and no control characters; a description up to 2000 characters, line breaks allowed. | So. | EDIT-10 |
| DEC-105 | Saving under another name: the file takes the new name, the craft in the editor keeps its own, and counts as saved against that file. Or does Save as rename the craft too? | The craft keeps its name. | EDIT-20 |
| DEC-106 | Is a launch also checked against the launch site being occupied, or a craft having no control source; and, once career exists, against facility limits, parts bought and funds? As refusals or warnings? | None is checked. | EDIT-31 |
| DEC-146 | Does a solar panel left extended in the editor launch extended? | Every launch starts folded. | POW-12 |
| DEC-147 | The flight power section's arrangement against POW-26's three groups: storage first (charge row with time to empty or full, opening to each battery; a fact for what the batteries can move at most); supply in the order sources are used (panels with what they could give where turned down, their state: folded, extending or retracting with when the move ends, in shadow, "does not retract"; fuel cells "turned down", "out of reactants", "starts below 20%" or "running, stops above 80%"); demand in the order served; unsigned rows with a signed headline that says when charge reaches empty or full. Commands: a retract that includes a panel that cannot retract is refused whole; buttons say what a click does ("Switch on", "Switch off"), are dashed until the server answers, and a refusal is shown in the server's words under the section. | As described (UI, 2026-12-13; `specs/ui-design.md` §21). | POW-26, POW-27, POW-15, POW-8 |
| DEC-168 | Does a craft file carry a picture of the craft and its figures (cost, vessel type, size) for the list of crafts? | Not decided. | EDIT-21, EDIT-22 |

## 4. Open: other systems

| Id | Question | Provisional answer, or where it is discussed | Waits for |
|---|---|---|---|
| DEC-23 | Background vessels in an atmosphere: follow the orbit to impact, destroy at 1 kPa as stock does, or model drag? | Kepler orbit to impact. | Vessel lifecycle |
| DEC-25 | A pinned or selected-vessel interactive view in the tracking station, with controls? | Designed in `specs/ui-design.md` §14; not agreed. | Tracking station |
| DEC-26 | A flight `NOTICES` topic: who raises notices, and with what severity? | Not decided. | Notices |
| DEC-27 | Does a malformed definition file refuse every game, or disable that part? | Refuses every game. | Part definitions |
| DEC-30 | Cabin CO₂ capacity: a full cabin store throttles the crew, which contradicts DEC-13. | Not decided (`specs/solver-spec.md` §3.4). | Life support |
| DEC-31 | Approximate cycle skipping. | `specs/solver-spec.md` §6.5, §9 question 17. | Time and warp |
| DEC-42 | The PRP tile's unit: percent, or delta-v with no unit? | `specs/ui-design.md` §16.9 item 7. | Vessel view |
| DEC-44 | Which events are critical enough to stop warp? | First thoughts in `specs/architecture.md` §13 item 10. | Time and warp |
| DEC-54 | Hover of map icons that lie under the docked summary. | From the owner's sessions; `specs/ui-design.md` §14 is the design it concerns. | Tracking station |
| DEC-55 | The annunciator overlaps the time bar at large manual UI scales. | At large manual scales (1.5 at 1080p) the annunciator and the time bar overlap. | Vessel view |
| DEC-56 | A retracted antenna's reach is hidden until it is deployed. | Hidden (from the owner's sessions). | Comms |
| DEC-57 | Two different hatch patterns are in use. | From the owner's sessions; not located in the documents. | Visual system |
| DEC-58 | Which parts the extracted attach nodes cover (what a server with no KSP stacks craft from; `specs/architecture.md` §5.6). | Not decided. | Part definitions |
| DEC-59 | 77 warnings at every start on an install without ReStock Plus. | `specs/part-data.md` §11 item 19. | Part definitions |
| DEC-60 | The two deprecated stock definitions, `HighGainAntenna5` and `Size2LFB`. | Both are defined. | Part definitions |
| DEC-61 | Worker-owned background simulation, and running ahead to a proven horizon. | Agreed in principle, not decided (`specs/architecture.md` §13 item 10). | Time and warp |
| DEC-68 | What the part data leaves half-done: stock propellant left on pods and probes, the OKTO2's missing antenna and battery. | `tools/stock-census/README.md` §10.2; `specs/part-data.md` §11 item 13. | Part definitions |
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
| DEC-92 | Vessel view choices: key stores at every depth; sections closed by default; engines and tanks in one section; a map-selected vessel docks as a summary; derived time left; finer power-device kinds. | `specs/ui-design.md` §16.9 items 1 to 6. | Vessel view |
| DEC-94 | Ablator, parachute drag, and where career data (tech, cost) comes from. | `specs/part-data.md` §11 items 16, 17, 18. | Part definitions |

## 5. Systems with no spec yet

Electrical power and the editor's craft have specs: [`power.md`](power.md) and [`editor.md`](editor.md). The rest, in the order they should be extracted, with the reason for each:

1. **Command and control**: probe cores and their command store, SAS, reaction wheels, RCS, attitude. ENG-12, ENG-17 and ENG-19 depend on it.
2. **Thermal**: radiators, the heat bus, RTG and ion-engine heat. TANK-14, TANK-52 and ENG-18 wait on it.
3. **Vessel lifecycle, time and warp, the tracking station**: mostly decided in `specs/architecture.md`; a spec protects it (DEC-16, DEC-17, DEC-19, DEC-23, DEC-44, DEC-61).
4. **Comms**, then **science**, then **crew and life support**, docking ports and landing legs.
