# Staging

Stages and the order they fire in, what staging a part does, which tanks feed which engines and in what order they drain, and the staging stack in the editor and in flight. How rules are written and kept: [`README.md`](README.md). What an engine does once ignited is in [`engines.md`](engines.md); what a tank holds is in [`tanks.md`](tanks.md).

Paths, unless written in full:
- *old code*: `legacy/Nova.Core/…` and `legacy/Nova/…`; *old data*: `legacy/configs/overrides/…`
- *server*: `server/nova-server/src/…`; a test named without a file is in the file just cited
- *new UI*: `ui/apps/nova/src/…`; *client*: `plugins/Nova.Client/…`

In the old mod, staging was stock KSP's: the order was each part's stock stage number, the stack was Dragonglass's `StagingStack` driving stock's staging, and Nova's parts answered stock's "you have been staged" call. Rules marked Inherited below describe what the player had under that arrangement. Dragonglass's stack component itself (in the Dragonglass repository) was not read for this extraction; what is cited is Nova's side of it.

## 1. Whose staging it is

**STAGE-1 · Designed · Ported.** Staging is Nova's own. The firing order is part of the craft, held by the server, and edited through Nova's UI. Stock's staging stack is not used, and nothing bridges to it in the meantime.
Source: owner, 2026-12-11 (DEC-14). Port: `craft.rs` `CraftDoc::stages`; `world.rs` `Vessel::stages`; client `Editor.cs` `HideStockStaging`, `Install.cs` (a simulated part has no stock staging icon).

## 2. Stages and firing order

**STAGE-2 · Inherited · Ported.** A craft's staging is an ordered list of stages. One staging action (the staging key or button) fires the next stage whole: every part in it acts in the same instant. With no stage left, staging does nothing.
Source: `Nova/Telemetry/NovaStageTopic.cs` `BuildStageDefinitions` ("the highest-numbered stage going first"); `Nova/Components/NovaEngineModule.cs` `OnActive`, `NovaDecouplerModule.cs` `OnActive`. Port: `core.rs` `op_stage` ("nothing left to stage" is a refusal); client `Patches.cs` (patch 7: stock's staging key becomes the `Stage` command).

**STAGE-3 · Inherited · Differs.** The parts that can be put in a stage are those that do something when it fires: engines of every kind, decouplers, and a landing leg that is set to wait for staging.
Source: `IsStageable` in `Nova/Components/NovaEngineModule.cs` (true), `NovaDecouplerModule.cs` (`staged`, true by default), `NovaLandingLegModule.cs` (`RequiresStaging`), `NovaDockingModule.cs` (false). Port: engines and decouplers only (`craft.rs` `stageable`). Landing legs are not simulated (`defs.rs` `INERT_COMPONENTS`), so a leg cannot be staged. Stock parts that stock staged and Nova has not designed (parachutes, launch clamps) are not Nova parts at all. Open: DEC-78.

**STAGE-4 · Provisional · Ported.** A part that can be staged may be left out of the order altogether ("Not staged"). It then never fires.
Source: `craft.rs` `set_stage` (`StageTarget::Unstaged`); `specs/topic-protocol.md` §5.4.

**STAGE-5 · Provisional · Ported.** A stage may be empty in the editor: one the player added and has not filled. Launching skips empty stages. A stage that loses its last part to a move or to that part's deletion disappears.
Source: `craft.rs` `set_stage`, `add_stage`, `discard_stages`; `specs/topic-protocol.md` §5.4.

## 3. Default staging

**STAGE-6 · Inherited · Ported.** A part is given a place in the order when it joins the craft, by stock's rule. With *k* decouplers between the part and the root: an engine is placed 2*k* stages from the end of the order, and a decoupler 2*k* + 1. So an engine fires before the decoupler above it drops it. A consequence: a core engine with radial boosters on decouplers is placed in the last stage, after the boosters have fired and been dropped, and the player has to move it to light it at lift-off.
Source: the old mod left stock's staging in charge and read the result (`NovaStageTopic.cs` `BuildStageDefinitions`, from `Part.inverseStage`). The rule as written here is the server's restatement of stock's (`craft.rs` `default_depths`, which cites stock's `StageManager.FindStageIndices`); it has not been compared with stock in the game. Port: `craft.rs` `default_depths`, `stage_new_parts`; unit test `new_parts_get_ids_and_a_default_firing_order_that_burns_before_it_drops`. Whether to keep stock's rule verbatim is open: DEC-47.

**STAGE-7 · Provisional · Ported.** A part gets its default place once, the first time it is part of the craft. After that only the player moves it: re-attaching it elsewhere does not restage it. Symmetry counterparts land in the same stage.
Source: `craft.rs` `stage_new_parts` (`staging_decided`); unit test `a_symmetric_pair_shares_a_stage_by_default`.

## 4. What staging a part does

**STAGE-8 · Inherited · Ported.** Staging an engine ignites it. What it then does is ENG-9 onward.
Source: `NovaEngineModule.cs` `OnActive`. Port: `core.rs` `op_stage` (`ignited`).

**STAGE-9 · Designed · Ported.** Staging a decoupler separates the vessel. The server decides it and splits its own world in that instant: the piece is a vessel of its own, with its own resources, before KSP has moved anything.
Source: owner (DEC-8; `specs/architecture.md` D19, §5.5). Port: `core.rs` `separate_at`; `tests/structure.rs` `staging_a_decoupler_splits_the_servers_world_at_once_and_the_directive_carries_the_result`.

**STAGE-10 · Inherited · Ported.** A decoupler releases at one particular face, its *explosive node*: the top node for stack decouplers, the surface-attach face for radial ones (ReStock Plus's inflatable airlock: the bottom node). It cuts the joint with whatever is attached there. If that is the decoupler's parent, the decoupler leaves with the discarded side; if it is a child, the decoupler stays and the child leaves. With nothing attached at that face, nothing separates and the decoupler is spent.
Source: `NovaDecouplerModule.cs` `OnStart`, `DecoupleSingle`; old data `structural/decoupler*.cfg` (`explosiveNodeID`). Port: The editor counts stages the same way: what leaves with a decoupler's stage is what its explosive node will cut loose. `world.rs` `decoupler_cuts` (one function for a flight and for the editor's document), from the definition's `explosive_node`, the craft's attachments and the attach nodes KSP reports; `core.rs` `op_stage`. Tests: `a_decoupler_cuts_the_joint_at_its_explosive_node_and_stays_if_that_faces_away_from_the_root` (the three cases); in the game `nova-editor-loadout` (an upside-down TD-12 stays with the pod). Where a craft does not say how a decoupler is attached, or the server has no attach nodes for it (test fixtures), the joint to the parent is cut, as before. Whether this old rule or the simpler "always the parent's joint" is wanted is still DEC-75.

**STAGE-11 · Inherited · Ported.** A decoupler pushes the two sides apart with an equal impulse on each:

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

Source: `NovaDecouplerModule.cs` `DecoupleSingle`, `ApplyForces` (half of `ejectionForce`, in kN, applied to each side for one 0.02 s physics frame); old data `ejectionForce`. A comment in `Nova.Core/Components/Structural/Decoupler.cs` calls `EjectionForce` an impulse in kN·s; the code applies it as a force for one frame, which is the figure above. Port: `data/Parts` `ejection_impulse_ns`; `core.rs` `separate_at` sends it with the separation.

**STAGE-12 · Inherited · Not ported.** A stack decoupler has an editor option, *full separation*: when staged it releases every part attached to it, its parent and all its children, and is left as debris between them; each neighbour gets the impulse of STAGE-11. A radial decoupler has only one face and does not offer it. Because any decoupler can do this, the stock separators were removed from the game.
Source: `NovaDecouplerModule.cs` `DecoupleOmni`, `CanFullSeparate`; `Nova/Telemetry/NovaPartTopic.cs` op `setFullSeparation` (editor only; refused on radial decouplers); old data `structural/separators.cfg`. Port: no decoupler has options: the craft document has no field for it, no command, no UI (`specs/architecture.md` §9, "Not built"). Stock's separators have no definition and are hidden; ReStock Plus's two separators are defined as plain decouplers.

**STAGE-13 · Provisional · Ported.** A decoupler that is its vessel's root separates nothing when staged. A decoupler in no stage never fires.
Source: `core.rs` `separate_at`; `tests/structure.rs` `a_decoupler_that_is_its_vessels_root_separates_nothing`; `world.rs` `discard_stages`.

**STAGE-14 · Provisional · Ported.** After a staged separation the player goes on flying the side that has the vessel's root part; the dropped side is a new vessel.
Source: `world.rs` `split`; unit test `split_conserves_parts_and_mass_and_keeps_the_root_side_identity`.

**STAGE-15 · Designed · Ported.** A break-up that physics causes (a collision, a joint failing) is reported by KSP to the server, piece by piece; the server works nothing out. If the vessel being flown ends in a break-up, the server chooses what the player flies next: a piece of that break-up that can be controlled (the most massive); otherwise the nearest controllable, stable vessel; otherwise the flight ends at the tracking station. Wreckage that cannot be controlled is never flown.
Source: owner (DEC-8, DEC-16; `specs/architecture.md` D19, D21, §5.7). Port: `world.rs` `choose_active`; unit test `the_next_active_vessel_is_a_controllable_piece_then_the_nearest_controllable_vessel_and_never_wreckage`. A piece of "that break-up" is one split off in the 2 s before the vessel ended (`core.rs` `BREAKUP_WINDOW`).

## 5. Which tanks feed which engines

**STAGE-16 · Designed · Ported.** There are no fuel lines. What an engine can draw from follows from staging. A *stage*, for propellant, is the set of parts that one staging event discards: everything below a decoupler leaves when that decoupler fires. The parts that are never discarded are one more stage.
Source: owner, 2026-12-09 (DEC-7; `specs/architecture.md` D8; `specs/solver-spec.md` §3.5). Port: `world.rs` `discard_stages`, `discard_stages_of`; `resources.rs` test `a_stage_is_what_one_staging_event_discards_and_ranks_follow_the_staging_order`.

**STAGE-17 · Designed · Ported.** A tank feeds the engines, fuel cells and thrusters of its own stage, and no others unless it is marked (STAGE-20).
Source: as STAGE-16. Port: `world.rs` `tank_feeds_stage`; `resources.rs` tests `a_burning_engine_drains_only_its_own_stage_at_its_mass_flow`, `without_a_mark_a_tank_feeds_only_its_own_stage`. (RCS thrusters are not simulated yet: ENG-19.)

**STAGE-18 · Designed · Ported.** The editor and the flight use one rule for "this engine draws from this tank" (STAGE-17 and STAGE-20). It is what decides which engine an empty tank is loaded for (TANK-23).
Source: owner, 2026-12-11 (DEC-10; `specs/architecture.md` §9). Port: `craft.rs` `engines_drawing_from` calls `world.rs` `tank_feeds_stage`.

**STAGE-19 · Inherited · Differs.** In the old design propellant reach followed the part tree. A decoupler closed the tree to every resource, except that the three stock radial decouplers (TT-38K, TT-70, Hydraulic Detachment Manifold) let RP-1 and Liquid Oxygen flow *upward*: engines on the core drew from radial boosters' tanks, and the boosters' engines could not draw from the core.
Source: `Nova.Core/Components/VirtualVessel.cs` `WalkPartTree`; `Nova.Core/Systems/StagingFlowSystem.cs` `ReachableNodes`; old data `structural/decouplerRadial*.cfg` (`ALLOWED_RESOURCE`, `direction = up`). Port: nothing flows through a decoupler; the definitions keep the lists as `decoupler.crossfeed` and nothing reads them. Marks (STAGE-20) are the designed replacement, and the player can now set them in the editor: a kerolox core engine draws from its radial boosters once their tanks are marked for the core (one switch on the boosters' tank row: STAGE-43), where before it did so with no action by the player. The old editor showed this reach only as a decoupler's "crossfeed" list of resources in the part popup (old UI `editor/PartInfoPopup.svelte`), and in flight grouped engines by the tanks they shared (ENG-21). How marks are made is open: DEC-28.

**STAGE-20 · Designed · Ported.** A tank can be marked as feeding particular other stages. A mark is one-way: the marked tank supplies that stage's consumers, and that stage's tanks do not flow back. Booster tanks marked for the core's stage are asparagus staging; a drop tank is a tank in a stage with no engine, marked for the stage that has one.
Source: owner, 2026-12-09 (DEC-7; `specs/solver-spec.md` §3.5). Port: In the editor the player sets marks on the tank's row; a mark is configuration like any other: one step of undo, saved with the craft, taken by a copy. In flight `resources.rs` (tests `tanks_marked_as_feeding_a_stage_feed_it_and_drain_before_the_tanks_that_stay`, `a_mark_is_one_way_and_names_a_stage_not_a_tank`; `tests/flight.rs` `drop_tanks_marked_as_feeding_the_core_drain_first_and_stage_away_cleanly`); in the editor `craft.rs` `set_tank_feeds` (command `SetTankFeeds`; `leaves_with` and `tank_feeds` on the craft topic), test `a_tank_marked_as_feeding_a_stage_supplies_its_engines_and_the_mark_is_configuration`; new UI `TankEditor.svelte` (a switch per stage, STAGE-43) and `StagingStack.svelte` (what each stage drops and feeds); `loadout/server-e2e.test.ts` ("STAGE-20, STAGE-42 …", and "a kerolox core fed by its boosters"), `loadout/editor.test.ts` "feed marks (STAGE-20)". How marks are named is STAGE-21 and DEC-28.

**STAGE-21 · Provisional · Ported.** A mark names a stage by number, and belongs to the part (all of its tanks). The number counts the stages still to fire after that one, so the last stage is 0 and the numbers do not move as earlier stages fire. A mark therefore changes meaning if the player reorders the stages.
Source: `world.rs` `Part::feeds`, `stage_number`. Open (by stage number or by decoupler; per part or per tank; whether marks can change in flight): DEC-28.

**STAGE-42 · Provisional · Ported.** In the editor a mark is made by stage number, as a flight counts them (STAGE-21): the number of stages that fire after the one that drops the parts, with "the parts nothing drops" as a choice of its own. A tank can only be marked for a stage that some part of the craft leaves with; marking it for its own stage does nothing and is not kept; a mark that a later reordering leaves pointing at no stage stays on the tank and feeds nothing. A mark can connect an engine to a tank nobody has loaded, which is then loaded for that engine (TANK-23).
Source: `craft.rs` `set_tank_feeds`, `leaves_with`. Open: DEC-28.

**STAGE-43 · Provisional · Ported.** In the editor a tank's marks are set on its row under "Feeds": its own stage first (not a choice), then a switch for each other stage, named by what drops it in the staging stack ("what stage 3 drops", "what is never dropped") with the engines that leave with it, in the order they drain (STAGE-23). A mark that no longer names a stage any part leaves with is listed as feeding nothing, with Remove. A marked tank's row says how many other stages it feeds ("feeds 1 more"), and the staging stack says under a stage what tanks it drops and what else they feed ("drops FL-T800 Booster Tank ×4, also feeding what stage 3 drops").
Source: new UI `TankEditor.svelte`, `TankLoadout.svelte`, `StagingStack.svelte`; `staging/build.ts` `feedStages`, `dropsOf`; tests as STAGE-20. Open: DEC-108.

**STAGE-22 · Provisional · Differs.** Parts dropped by the same staging event are one stage and share propellant: two boosters that leave together feed each other's engines.
Source: `specs/solver-spec.md` §3.5; `world.rs` `discard_stages`. Port: differs from the old design, where each decoupler's subtree was a pool of its own and two boosters shared nothing (`VirtualVessel.cs` `WalkPartTree`: a new node per decoupler). Open: DEC-29.

## 6. Drain order

**STAGE-23 · Designed · Ported.** Where an engine can draw from several tanks, a tank that staging discards earlier drains before one discarded later, and tanks that are never discarded drain last. A tank that stays is not touched while one that leaves can supply.
Source: owner, 2026-12-09 (DEC-7; `specs/solver-spec.md` §3.5). Port: `resources.rs` `Layout::build` (`rank_of`); `server/nova-solver/tests/staging.rs` `tanks_drain_in_the_order_staging_discards_them`. (The old design had two levels only: everything below any decoupler drained before the root's tanks, with no order among the rest: `Decoupler.cs` `Priority`, default 1.)

**STAGE-24 · Inherited · Ported.** Tanks of equal standing that feed the same engine drain in proportion to what each holds: equal tanks stay equal, and unequal tanks run dry together.
Source: `StagingFlowSystem.cs` `WaterFill` ("drain proportional to amount"). Port: `specs/solver-spec.md` R5; `server/nova-solver/tests/rules.rs` `r5_discharge_is_proportional_to_level`. Whether it should instead be an equal fraction of capacity is open: DEC-63.

**STAGE-25 · Designed · Ported.** The same order applies to batteries: a battery on a booster is used first. Anything refilled is refilled in the reverse order: what drains first fills last.
Source: owner (DEC-21; `specs/solver-spec.md` §3.5, §9 questions 2 and 11). Port: `resources.rs` `Layout::build` (the battery's rank); `server/nova-solver/tests/rules.rs` `r5_charge_uses_drain_rank_in_reverse`.

## 7. The staging stack in the editor

**STAGE-26 · Inherited · Differs.** Stages are numbered as stock numbers them: the last stage to fire is 0, and the first to fire has the highest number.
Source: `NovaStageTopic.cs` (`Stage = inverseStage`; `BuildStageDefinitions` sorts descending, "the highest-numbered stage going first"). Port: the new stack numbers the other way: 1 fires first (new UI `components/staging/StagingStack.svelte` `ordinal`). A stock player's "stage 0" is the new stack's highest number. Open: DEC-49.

**STAGE-27 · Provisional · Ported.** The stack is drawn like the rocket: the stage that fires first is at the bottom, and each end says which it is in words ("Fires first", "Fires last").
Source: new UI `StagingStack.svelte`; `specs/ui-design.md` §17.1. Open: DEC-49.

**STAGE-28 · Inherited · Differs.** A stage lists its parts as icons by kind (engine, decoupler, parachute, clamp, other). Symmetry counterparts that share a stage are one entry. Within a stage decouplers come first, then engines, then the rest.
Source: `NovaStageTopic.cs` `BuildPartsByStage`, `ClassifyKind`, `ComparePresentation`, `BuildCousinsInStage`. Port: a part is a row with its full title and a shape for its kind (engine, decoupler, both; a solid motor's is filled in); symmetric parts sharing a stage are one row with a count ("×4"); within a stage, parts are in the order the server lists them, which is the order they were put there (`specs/topic-protocol.md` §5.4; new UI `staging/build.ts` `buildStaging`). Rows against icons is open: DEC-50.

**STAGE-29 · Inherited · Ported.** Each stage shows the delta-v it gives, in m/s, and its thrust-to-weight ratio at ignition, from Nova's own simulation of the craft burning stage by stage at full throttle. In the editor the ratio is against 9.80665 m/s²; in flight against gravity where the vessel is. A stage that burns nothing shows zero. The figures are refreshed about once a second.
Source: `NovaStageTopic.cs` `Simulate`, `RecomputeEditor`, `RecomputeFlight`, `CacheTtlSeconds`; `Nova.Core/Resources/DeltaVSimulation.cs`. Port, in the editor: the server launches the document into a scratch world and burns it on its own simulation, so reach, feed marks and drain order are the solver's and staging is the flight's (`preview.rs` `Preview::of`): each stage fired in order at full throttle, burning until the tanks the next stage with a decoupler drops have stopped feeding anything (the old `DeltaVSimulation`'s rule; with no such stage, until nothing gives thrust), what it drops counting for nothing after; vacuum figures (ENG-7); the ratio against 9.80665 m/s². It is recomputed when the document changes, never per frame (`core.rs` `refresh_preview`; a 91-part, 60-stage craft takes about 16 ms), and served on each stage (`CraftStage.preview`: delta-v, thrust-to-weight, thrust, burn time, masses). The new stack shows each stage's figures under its parts as the old stack read them (STAGE-60) and the craft's in all (STAGE-61) (`StagingStack.svelte`). Choices where the old code is silent: STAGE-50 to STAGE-52. Tests: `tests/editor.rs` `stage29_one_stage_gives_the_rocket_equation_and_its_thrust_to_weight_at_ignition`, `stage29_a_staged_craft_gives_per_stage_what_a_burn_of_it_in_flight_gives` (against the craft launched and flown through the control channel, within 0.2 %), `stage29_what_a_preview_of_a_large_craft_costs`; in the game `nova-editor-preview` (the slice craft built in the editor: 1675.2 and 1734.5 m/s previewed, 1676.5 and 1735.1 m/s from KSP's own applied thrust and mass in flight, within the stated 1 %); the new UI against the real server, `vessel/editor-preview-server-e2e.test.ts` "STAGE-29, STAGE-60 …" (every stage's figures as shown equal to the server's). In flight there is no staging topic yet (STAGE-40). Stock's own readout stays off (client `NovaClient.cs`, `Patches.cs` patch 26); open, as to stock's readout: DEC-24.

**STAGE-50 · Provisional · Ported.** A stage's thrust-to-weight ratio is its thrust at ignition over its mass at ignition (after what it drops). (The old code divided the last thrust it saw in the stage by the mass at ignition; the two agree whenever the thrust is constant through the stage.)
Source: `preview.rs` `burn_stage`. Open: DEC-124.

**STAGE-51 · Provisional · Ported.** A stage's delta-v is the thrust integrated over the mass the craft actually loses, boil-off included: between two events of the simulation, thrust over mass flow times the log of the mass ratio. (The old code took the engines' effective specific impulse times the log of the mass ratio over each step, which counts boil-off as burnt propellant.)
Source: `preview.rs` `burn_stage`. Open: DEC-124.

**STAGE-52 · Provisional · Ported.** A craft that cannot be launched (EDIT-28) shows no delta-v on any stage, and says why; so does a stage whose burn would not end (a cap of 10⁷ s).
Source: `preview.rs` `Preview::of` (`EditorCraft.preview_problem`); new UI `StagingStack.svelte` ("No Δv: " and the server's reason above the stages; no figures under any stage, no total). Tests: `vessel/adapters/power.test.ts` "STAGE-52 …", `vessel/editor-preview-server-e2e.test.ts` "STAGE-52 …". Open: DEC-124.

**STAGE-60 · Inherited · Ported.** Under each stage the stack shows three figures: its delta-v, the delta-v left from its ignition on (its own and every stage that fires after it: "total"), and its thrust-to-weight ratio. Delta-v is in whole metres a second with thousands grouped ("2,747"); the ratio has two decimals below 10, one below 100 and none above; a stage that burns nothing reads a dash for both.
Source: the old stack, Dragonglass's `ui/packages/instruments/src/flight/StageCard.svelte` (rows ΔV, TOT, TWR), `StagingStack.svelte` (`cumulative`: "this stage's Δv + every stage that fires AFTER it"), `format.ts` (`formatDeltaV`, `formatTwr`; a dash for zero or less), fed by `NovaStageTopic.cs`. Port: new UI `staging/build.ts` (`deltaVFromHere`), `staging/model.ts` (`fmtDeltaV`, `fmtTwr`), `StagingStack.svelte`. Tests: `vessel/adapters/power.test.ts` "per-stage delta-v in the stack …", `vessel/editor-preview-server-e2e.test.ts`. (The old stack in flight left out the stage burning now; there is no flight stack yet, STAGE-40.)

**STAGE-61 · Provisional · Ported.** The craft's delta-v in all is in the staging section's headline ("3 stages  Δv 4,750 m/s") and under the stack beside "Fires first".
Source: new UI `staging/model.ts` `stagingHeadline`, `StagingStack.svelte`. Open: DEC-142.

**STAGE-30 · Inherited · Ported.** The player can move a part to another stage, move it into a new stage between two others, and reorder whole stages. A symmetry group moves together.
Source: `NovaStageTopic.cs` ("DG owns the inbound stage-edit ops (movePart, moveStage, …) and those keep working"); Dragonglass `StageTopic.cs` ops `movePart`, `movePartToNewStage`, `moveStage`. Port: `craft.rs` `set_stage`, `move_stage`; `tests/editor.rs` `staging_commands_show_their_effect_before_their_result`; new UI `staging/drop.ts` (by pointer and by keyboard).

**STAGE-31 · Provisional · Ported.** One member of a symmetry group can be moved by itself. The group is then a row in each stage, saying how many of the whole ("×3 of 4", "1 of 4").
Source: new UI `staging/build.ts` `splitGroup`; `specs/ui-design.md` §17.1, §17.2.

**STAGE-32 · Provisional · Ported.** "Add stage" adds an empty stage that fires last, to be moved. A stage can be removed only when it holds nothing, detached parts included; removing one that holds parts is refused, with the reason ("the stage still holds 2 parts; move them to another stage first").
Source: `craft.rs` `add_stage`, `remove_stage`; new UI `StagingStack.svelte`. Open: DEC-48 (refuse or merge), DEC-62 (where a new stage goes).

**STAGE-33 · Provisional · Ported.** A change to the order is shown only when the server has made it. Nothing follows the pointer while a part is carried: the place it would go is marked, and a line says in words what the drop would do. A refused change is shown in the server's words.
Source: `specs/ui-design.md` §17.2; new UI `StagingStack.svelte`, `staging/editor.svelte.ts`. Open (no drag ghost): DEC-53.

**STAGE-34 · Designed · Ported.** A part that is detached and held keeps its place in the staging order and returns to it when re-attached. Deleting the part ends it.
Source: owner (DEC-9). Port: `craft.rs` `apply`; unit test `a_detached_subtree_keeps_ids_configuration_and_its_place_in_the_order`.

**STAGE-35 · Provisional · Ported.** Detached parts are not listed in the stack. A stage whose parts are all detached says how many keep the place ("2 detached parts keep this place") and cannot be removed. A line under the stack counts all detached parts.
Source: `specs/topic-protocol.md` §5.4 (`CraftStage.loose_parts`); `specs/ui-design.md` §17.3.

**STAGE-36 · Provisional · Ported.** A copy of a part (Alt-click, or a symmetry counterpart) starts in its source's stage.
Source: `craft.rs` `apply` (`copy_of`); `tests/editor.rs` `a_copied_part_starts_with_its_sources_configuration_and_place_in_the_order`. Open: DEC-41.

**STAGE-37 · Provisional · Ported.** Every change to the staging order is a step the player can undo and redo, with the stages restored exactly.
Source: `craft.rs` `History`; `tests/editor.rs` `undo_and_redo_walk_the_history_and_restore_ids_staging_and_loadouts_exactly`. Open (64 steps, not saved): DEC-39.

**STAGE-38 · Provisional · Ported.** A craft cannot be launched when it has no parts, or when it uses a part that has no Nova definition; the editor then says "Cannot launch" and why. Nothing about staging stops a launch: a craft with no stages, or with no command part, may launch.
Source: `craft.rs` `problem`; `specs/ui-design.md` §16.5, §17.1. Open: DEC-45 (no command part), DEC-52 (how it is shown).

**STAGE-39 · Provisional · Ported.** The stack is a section of the editor's vessel view. Closed, it says in a few words what is there: "4 stages", "3 stages, 1 not staged", "Nothing to stage".
Source: `specs/ui-design.md` §17.1; new UI `staging/build.ts`. Open (a section of the rack, or a panel of its own): DEC-51.

## 8. Staging in flight

**STAGE-40 · Inherited · Not ported.** In flight the stack shows the stages still to fire, which is next, and their parts, with delta-v and thrust-to-weight as in STAGE-29.
Source: `NovaStageTopic.cs` `CollectStageScalars` (`currentStageIdx`, the same frames in flight and editor). Port: the server serves no staging for a vessel in flight (`proto/nova_topics.proto` `TopicKind` has none). The flight HUD still mounts Dragonglass's stack (new UI `FlightHud.svelte`), which draws stock's staging, and stock's staging has nothing of Nova's in it. The player sees no stages in flight. The new stack has a read-only mode ready for it (`specs/ui-design.md` §17.5).

**STAGE-41 · Inherited · Not ported.** The staging order can be changed in flight as in the editor.
Source: `NovaStageTopic.cs` (the stage-edit ops are not scene-bound; "DG's StagingStack is scene-agnostic"). Port: the staging commands act on the editor's document only (`core.rs` `op_document`); a vessel's order cannot be changed after launch.
