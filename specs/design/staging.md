# Staging

Stages and the order they fire in, what staging a part does, which tanks feed which engines and in what order they drain, and the staging stack in the editor and in flight. How rules are written and kept: [`README.md`](README.md). What an engine does once ignited is in [`engines.md`](engines.md); what a tank holds is in [`tanks.md`](tanks.md).

Paths, unless written in full:
- *old code*: `legacy/Nova.Core/…` and `legacy/Nova/…`; *old data*: `legacy/configs/overrides/…`

In the old mod, staging was stock KSP's: the order was each part's stock stage number, the stack was Dragonglass's `StagingStack` driving stock's staging, and Nova's parts answered stock's "you have been staged" call. Rules marked Inherited below describe what the player had under that arrangement. Dragonglass's stack component itself (in the Dragonglass repository) was not read for this extraction; what is cited is Nova's side of it.

## 1. Whose staging it is

**STAGE-1 · Designed.** Staging is Nova's own. The firing order is part of the craft, held by the server, and edited through Nova's UI. Stock's staging stack is not used, and nothing bridges to it, not even as a stopgap.
Source: owner, 2026-12-11 (DEC-14).

## 2. Stages and firing order

**STAGE-2 · Inherited.** A craft's staging is an ordered list of stages. One staging action (the staging key or button) fires the next stage whole: every part in it acts in the same instant. With no stage left, staging does nothing.
Source: `Nova/Telemetry/NovaStageTopic.cs` `BuildStageDefinitions` ("the highest-numbered stage going first"); `Nova/Components/NovaEngineModule.cs` `OnActive`, `NovaDecouplerModule.cs` `OnActive`.

**STAGE-3 · Inherited.** The parts that can be put in a stage are those that do something when it fires: engines of every kind, decouplers, and a landing leg that is set to wait for staging.
Source: `IsStageable` in `Nova/Components/NovaEngineModule.cs` (true), `NovaDecouplerModule.cs` (`staged`, true by default), `NovaLandingLegModule.cs` (`RequiresStaging`), `NovaDockingModule.cs` (false). Stock parts that stock staged and Nova has not designed (parachutes, launch clamps) are not Nova parts at all (DEC-6). Whether anything besides engines and decouplers is staged is open: DEC-78.

**STAGE-4 · Provisional.** A part that can be staged may be left out of the order altogether ("Not staged"). It then never fires.
Source: `specs/topic-protocol.md` §5.4; it has no entry in `decisions.md`.

**STAGE-5 · Provisional.** A stage may be empty in the editor: one the player added and has not filled. Launching skips empty stages. A stage that loses its last part to a move or to that part's deletion disappears.
Source: `specs/topic-protocol.md` §5.4; it has no entry in `decisions.md`.

## 3. Default staging

**STAGE-6 · Inherited.** A part is given a place in the order when it joins the craft, by stock's rule. With *k* decouplers between the part and the root: an engine is placed 2*k* stages from the end of the order, and a decoupler 2*k* + 1. So an engine fires before the decoupler above it drops it. A consequence: a core engine with radial boosters on decouplers is placed in the last stage, after the boosters have fired and been dropped, and the player has to move it to light it at lift-off.
Source: the old mod left stock's staging in charge and read the result (`NovaStageTopic.cs` `BuildStageDefinitions`, from `Part.inverseStage`). The rule as written here restates stock's `StageManager.FindStageIndices`. Whether to keep stock's rule verbatim is open: DEC-47.

**STAGE-7 · Provisional.** A part gets its default place once, the first time it is part of the craft. After that only the player moves it: re-attaching it elsewhere does not restage it. Symmetry counterparts land in the same stage.
Source: a choice made in building the editor; it has no entry in `decisions.md`.

## 4. What staging a part does

**STAGE-8 · Inherited.** Staging an engine ignites it. What it then does is ENG-9 onward.
Source: `NovaEngineModule.cs` `OnActive`.

**STAGE-9 · Designed.** Staging a decoupler separates the vessel. The server decides it and splits its own world in that instant: the piece is a vessel of its own, with its own resources, before KSP has moved anything.
Source: owner (DEC-8; `specs/architecture.md` D19, §5.5).

**STAGE-10 · Inherited.** A decoupler releases at one particular face, its *explosive node*: the top node for stack decouplers, the surface-attach face for radial ones (ReStock Plus's inflatable airlock: the bottom node). It cuts the joint with whatever is attached there. If that is the decoupler's parent, the decoupler leaves with the discarded side; if it is a child, the decoupler stays and the child leaves. With nothing attached at that face, nothing separates and the decoupler is spent.
Source: `NovaDecouplerModule.cs` `OnStart`, `DecoupleSingle`; old data `structural/decoupler*.cfg` (`explosiveNodeID`). The editor counts stages by the same rule: what leaves with a decoupler's stage is what its explosive node will cut loose. Where a craft does not say how a decoupler is attached, the joint to the parent is cut. Whether this old rule or the simpler "always the parent's joint" is wanted is DEC-75.

**STAGE-11 · Inherited.** A decoupler pushes the two sides apart with an equal impulse on each:

| Decoupler | Impulse on each side, N·s |
|---|---:|
| TD-06 | 500 |
| TD-12 | 1000 |
| TD-25 | 1500 |
| TD-37 | 2000 |
| TT-38K Radial | 2500 |
| TT-70 Radial | 2600 |
| Hydraulic Detachment Manifold | 4500 |
| ReStock Plus: TT-14 Radial 700; TD-18, TD-18T, TS-18 1250; TD-50, TS-50 2500; AL-1 airlock 250 | |

Source: `NovaDecouplerModule.cs` `DecoupleSingle`, `ApplyForces` (half of `ejectionForce`, in kN, applied to each side for one 0.02 s physics frame); old data `ejectionForce`. A comment in `Nova.Core/Components/Structural/Decoupler.cs` calls `EjectionForce` an impulse in kN·s; the code applies it as a force for one frame, which is the figure above.

**STAGE-12 · Inherited.** A stack decoupler has an editor option, *full separation*: when staged it releases every part attached to it, its parent and all its children, and is left as debris between them; each neighbour gets the impulse of STAGE-11. A radial decoupler has only one face and does not offer it. Because any decoupler can do this, the stock separators were removed from the game.
Source: `NovaDecouplerModule.cs` `DecoupleOmni`, `CanFullSeparate`; `Nova/Telemetry/NovaPartTopic.cs` op `setFullSeparation` (editor only; refused on radial decouplers); old data `structural/separators.cfg`. Stock's separators have no definition and are hidden (DEC-67); ReStock Plus's two separators are defined as plain decouplers.

**STAGE-13 · Provisional.** A decoupler that is its vessel's root separates nothing when staged. A decoupler in no stage never fires.
Source: a choice made in building the server; it has no entry in `decisions.md`.

**STAGE-14 · Provisional.** After a staged separation the player goes on flying the side that has the vessel's root part; the dropped side is a new vessel.
Source: a choice made in building the server; it has no entry in `decisions.md`.

**STAGE-15 · Designed.** A break-up that physics causes (a collision, a joint failing) is reported by KSP to the server, piece by piece; the server works nothing out. If the vessel being flown ends in a break-up, the server chooses what the player flies next: a piece of that break-up that can be controlled (the most massive); otherwise the nearest controllable, stable vessel; otherwise the flight ends at the tracking station. Wreckage that cannot be controlled is never flown.
Source: owner (DEC-8, DEC-16; `specs/architecture.md` D19, D21, §5.7). A piece of "that break-up" is one split off in the 2 s before the vessel ended; that window is a choice made in building, with no entry in `decisions.md`.

## 5. Which tanks feed which engines

**STAGE-16 · Designed.** There are no fuel lines. What an engine can draw from follows from staging. A *stage*, for propellant, is the set of parts that one staging event discards: everything below a decoupler leaves when that decoupler fires. The parts that are never discarded are one more stage.
Source: owner, 2026-12-09 (DEC-7; `specs/architecture.md` D8; `specs/solver-spec.md` §3.5).

**STAGE-17 · Designed.** A tank feeds the engines, fuel cells and thrusters of its own stage, and no others unless it is marked (STAGE-20).
Source: as STAGE-16.

**STAGE-18 · Designed.** The editor and the flight use one rule for "this engine draws from this tank" (STAGE-17 and STAGE-20). It is what decides which engine an empty tank is loaded for (TANK-23).
Source: owner, 2026-12-11 (DEC-10; `specs/architecture.md` §9).

**STAGE-19 · Inherited.** In the old design propellant reach followed the part tree. A decoupler closed the tree to every resource, except that the three stock radial decouplers (TT-38K, TT-70, Hydraulic Detachment Manifold) let RP-1 and Liquid Oxygen flow *upward*: engines on the core drew from radial boosters' tanks, and the boosters' engines could not draw from the core.
Source: `Nova.Core/Components/VirtualVessel.cs` `WalkPartTree`; `Nova.Core/Systems/StagingFlowSystem.cs` `ReachableNodes`; old data `structural/decouplerRadial*.cfg` (`ALLOWED_RESOURCE`, `direction = up`). Nothing flows through a decoupler: marks (STAGE-20) are the designed replacement. A kerolox core engine draws from its radial boosters once their tanks are marked for the core (one switch on the boosters' tank row: STAGE-43), where in the old design it did so with no action by the player. The old editor showed this reach only as a decoupler's "crossfeed" list of resources in the part popup (old UI `editor/PartInfoPopup.svelte`), and in flight grouped engines by the tanks they shared (ENG-21). How marks are made is open: DEC-28.

**STAGE-20 · Designed.** A tank can be marked as feeding particular other stages. A mark is one-way: the marked tank supplies that stage's consumers, and that stage's tanks do not flow back. Booster tanks marked for the core's stage are asparagus staging; a drop tank is a tank in a stage with no engine, marked for the stage that has one.
Source: owner, 2026-12-09 (DEC-7; `specs/solver-spec.md` §3.5). In the editor the player sets marks on the tank's row (STAGE-43); a mark is configuration like any other: one step of undo, saved with the craft, taken by a copy. How marks are named is STAGE-21 and DEC-28.

**STAGE-21 · Provisional.** A mark names a stage by number, and belongs to the part (all of its tanks). The number counts the stages still to fire after that one, so the last stage is 0 and the numbers do not move as earlier stages fire. A mark therefore changes meaning if the player reorders the stages.
Source: DEC-28 (by stage number or by decoupler; per part or per tank; whether marks can change in flight).

**STAGE-42 · Provisional.** In the editor a mark is made by stage number, as a flight counts them (STAGE-21): the number of stages that fire after the one that drops the parts, with "the parts nothing drops" as a choice of its own. A tank can only be marked for a stage that some part of the craft leaves with; marking it for its own stage does nothing and is not kept; a mark that a later reordering leaves pointing at no stage stays on the tank and feeds nothing. A mark can connect an engine to a tank nobody has loaded, which is then loaded for that engine (TANK-23).
Source: DEC-28.

**STAGE-43 · Provisional.** In the editor a tank's marks are set on its row under "Feeds": its own stage first (not a choice), then a switch for each other stage, named by what drops it in the staging stack ("what stage 3 drops", "what is never dropped") with the engines that leave with it, in the order they drain (STAGE-23). A mark that no longer names a stage any part leaves with is listed as feeding nothing, with Remove. A marked tank's row says how many other stages it feeds ("feeds 1 more"), and the staging stack says under a stage what tanks it drops and what else they feed ("drops FL-T800 Booster Tank ×4, also feeding what stage 3 drops").
Source: DEC-108.

**STAGE-22 · Provisional.** Parts dropped by the same staging event are one stage and share propellant: two boosters that leave together feed each other's engines.
Source: `specs/solver-spec.md` §3.5; DEC-29. In the old design each decoupler's subtree was a pool of its own and two boosters shared nothing (`VirtualVessel.cs` `WalkPartTree`: a new node per decoupler).

## 6. Drain order

**STAGE-23 · Designed.** Where an engine can draw from several tanks, a tank that staging discards earlier drains before one discarded later, and tanks that are never discarded drain last. A tank that stays is not touched while one that leaves can supply.
Source: owner, 2026-12-09 (DEC-7; `specs/solver-spec.md` §3.5). (The old design had two levels only: everything below any decoupler drained before the root's tanks, with no order among the rest: `Decoupler.cs` `Priority`, default 1.)

**STAGE-24 · Inherited.** Tanks of equal standing that feed the same engine drain in proportion to what each holds: equal tanks stay equal, and unequal tanks run dry together.
Source: `StagingFlowSystem.cs` `WaterFill` ("drain proportional to amount"); `specs/solver-spec.md` R5. Whether it should instead be an equal fraction of capacity is open: DEC-63.

**STAGE-25 · Designed.** The same order applies to batteries: a battery on a booster is used first. Anything refilled is refilled in the reverse order: what drains first fills last.
Source: owner (DEC-21; `specs/solver-spec.md` §3.5, §9 questions 2 and 11).

## 7. The staging stack in the editor

**STAGE-26 · Inherited.** Stages are numbered as stock numbers them: the last stage to fire is 0, and the first to fire has the highest number.
Source: `NovaStageTopic.cs` (`Stage = inverseStage`; `BuildStageDefinitions` sorts descending, "the highest-numbered stage going first"). Numbering the other way, with 1 firing first, would make a stock player's "stage 0" the highest number. Open: DEC-49.

**STAGE-27 · Provisional.** The stack is drawn like the rocket: the stage that fires first is at the bottom, and each end says which it is in words ("Fires first", "Fires last").
Source: DEC-49; `specs/ui-design.md` §17.1.

**STAGE-28 · Inherited.** A stage lists its parts as icons by kind (engine, decoupler, parachute, clamp, other). Symmetry counterparts that share a stage are one entry. Within a stage decouplers come first, then engines, then the rest.
Source: `NovaStageTopic.cs` `BuildPartsByStage`, `ClassifyKind`, `ComparePresentation`, `BuildCousinsInStage`. Rows against icons is open (DEC-50). As rows: a part is a row with its full title and a shape for its kind (engine, decoupler, both; a solid motor's is filled in); symmetric parts sharing a stage are one row with a count ("×4"); within a stage, parts are in the order they were put there (`specs/topic-protocol.md` §5.4).

**STAGE-29 · Inherited.** Each stage shows the delta-v it gives, in m/s, and its thrust-to-weight ratio at ignition, from Nova's own simulation of the craft burning stage by stage at full throttle. In the editor the ratio is against 9.80665 m/s²; in flight against gravity where the vessel is. A stage that burns nothing shows zero. The figures are refreshed about once a second.
Source: `NovaStageTopic.cs` `Simulate`, `RecomputeEditor`, `RecomputeFlight`, `CacheTtlSeconds`; `Nova.Core/Resources/DeltaVSimulation.cs`. In the editor the craft is burnt on the same simulation as a flight, so reach, feed marks, drain order and staging are the flight's: each stage fires in order at full throttle and burns until the tanks that the next stage with a decoupler drops have stopped feeding anything (the old `DeltaVSimulation`'s rule; with no such stage, until nothing gives thrust), and what it drops counts for nothing after. The figures are vacuum figures (ENG-7). They are recomputed when the craft changes, never per frame. Each stage carries delta-v, thrust-to-weight, thrust, burn time and masses. How they are shown: STAGE-60, STAGE-61. Choices where the old code is silent: STAGE-50 to STAGE-52. Stock's own delta-v readout is off: DEC-24.

**STAGE-50 · Provisional.** A stage's thrust-to-weight ratio is its thrust at ignition over its mass at ignition (after what it drops). (The old code divided the last thrust it saw in the stage by the mass at ignition; the two agree whenever the thrust is constant through the stage.)
Source: DEC-124.

**STAGE-51 · Provisional.** A stage's delta-v is the thrust integrated over the mass the craft actually loses, boil-off included: between two events of the simulation, thrust over mass flow times the log of the mass ratio. (The old code took the engines' effective specific impulse times the log of the mass ratio over each step, which counts boil-off as burnt propellant.)
Source: DEC-124.

**STAGE-52 · Provisional.** A craft that cannot be launched (EDIT-28) shows no delta-v on any stage, and says why; so does a stage whose burn would not end (a cap of 10⁷ s).
Source: DEC-124. The stack reads "No Δv: " and the reason above the stages, with no figures under any stage and no total.

**STAGE-60 · Inherited.** Under each stage the stack shows three figures: its delta-v, the delta-v left from its ignition on (its own and every stage that fires after it: "total"), and its thrust-to-weight ratio. Delta-v is in whole metres a second with thousands grouped ("2,747"); the ratio has two decimals below 10, one below 100 and none above; a stage that burns nothing reads a dash for both.
Source: the old stack, Dragonglass's `ui/packages/instruments/src/flight/StageCard.svelte` (rows ΔV, TOT, TWR), `StagingStack.svelte` (`cumulative`: "this stage's Δv + every stage that fires AFTER it"), `format.ts` (`formatDeltaV`, `formatTwr`; a dash for zero or less), fed by `NovaStageTopic.cs`. (The old stack in flight left out the stage burning now.)

**STAGE-61 · Provisional.** The craft's delta-v in all is in the staging section's headline ("3 stages  Δv 4,750 m/s") and under the stack beside "Fires first".
Source: DEC-142.

**STAGE-30 · Inherited.** The player can move a part to another stage, move it into a new stage between two others, and reorder whole stages. A symmetry group moves together.
Source: `NovaStageTopic.cs` ("DG owns the inbound stage-edit ops (movePart, moveStage, …) and those keep working"); Dragonglass `StageTopic.cs` ops `movePart`, `movePartToNewStage`, `moveStage`. Moves can be made by pointer and by keyboard.

**STAGE-31 · Provisional.** One member of a symmetry group can be moved by itself. The group is then a row in each stage, saying how many of the whole ("×3 of 4", "1 of 4").
Source: `specs/ui-design.md` §17.1, §17.2; it has no entry in `decisions.md`.

**STAGE-32 · Provisional.** "Add stage" adds an empty stage that fires last, to be moved. A stage can be removed only when it holds nothing, detached parts included; removing one that holds parts is refused, with the reason ("the stage still holds 2 parts; move them to another stage first").
Source: DEC-48 (refuse or merge), DEC-62 (where a new stage goes).

**STAGE-33 · Provisional.** A change to the order is shown only when the server has made it. Nothing follows the pointer while a part is carried: the place it would go is marked, and a line says in words what the drop would do. A refused change is shown in the server's words.
Source: `specs/ui-design.md` §17.2; DEC-53 (no drag ghost).

**STAGE-34 · Designed.** A part that is detached and held keeps its place in the staging order and returns to it when re-attached. Deleting the part ends it.
Source: owner (DEC-9).

**STAGE-35 · Provisional.** Detached parts are not listed in the stack. A stage whose parts are all detached says how many keep the place ("2 detached parts keep this place") and cannot be removed. A line under the stack counts all detached parts.
Source: `specs/topic-protocol.md` §5.4 (`CraftStage.loose_parts`); `specs/ui-design.md` §17.3; it has no entry in `decisions.md`.

**STAGE-36 · Provisional.** A copy of a part (Alt-click, or a symmetry counterpart) starts in its source's stage.
Source: DEC-41.

**STAGE-37 · Provisional.** Every change to the staging order is a step the player can undo and redo, with the stages restored exactly.
Source: DEC-39 (64 steps, not saved).

**STAGE-38 · Provisional.** A craft cannot be launched when it has no parts, or when it uses a part that has no Nova definition; the editor then says "Cannot launch" and why. Nothing about staging stops a launch: a craft with no stages, or with no command part, may launch.
Source: `specs/ui-design.md` §16.5, §17.1; DEC-45 (no command part), DEC-52 (how it is shown).

**STAGE-39 · Provisional.** The stack is a section of the editor's vessel view. Closed, it says in a few words what is there: "4 stages", "3 stages, 1 not staged", "Nothing to stage".
Source: `specs/ui-design.md` §17.1; DEC-51 (a section of the rack, or a panel of its own).

## 8. Staging in flight

**STAGE-40 · Inherited.** In flight the stack shows the stages still to fire, which is next, and their parts, with delta-v and thrust-to-weight as in STAGE-29.
Source: `NovaStageTopic.cs` `CollectStageScalars` (`currentStageIdx`, the same frames in flight and editor). The stack has a read-only mode for flight (`specs/ui-design.md` §17.5).

**STAGE-41 · Inherited.** The staging order can be changed in flight as in the editor.
Source: `NovaStageTopic.cs` (the stage-edit ops are not scene-bound; "DG's StagingStack is scene-agnostic").
