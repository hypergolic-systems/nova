# Staging

What a stage is, the order stages fire in, what staging a part does, which tanks feed which engines and in what order they drain, and what figures a stage has. How rules are written and kept: [`README.md`](README.md). What an engine does once ignited is in [`engines.md`](engines.md); what a tank holds is in [`tanks.md`](tanks.md). How stages are shown and edited is in `specs/ui-design.md` §17.

Sources, unless written in full: *legacy code* is `legacy/Nova.Core/…` and `legacy/Nova/…`; *legacy data* is `legacy/configs/overrides/…`.

## 1. Whose staging it is

**STAGE-1 · Designed.** Staging is Nova's own. The firing order is part of the craft, saved with it, and changed only through Nova's own commands.
Source: owner, 2026-12-11 (DEC-14).

## 2. Stages and firing order

**STAGE-2 · Inherited.** A craft's staging is an ordered list of stages. One staging action fires the next stage whole: every part in it acts in the same instant. With no stage left, staging does nothing.
Source: `Nova/Telemetry/NovaStageTopic.cs` `BuildStageDefinitions`; `Nova/Components/NovaEngineModule.cs` `OnActive`, `NovaDecouplerModule.cs` `OnActive`.

**STAGE-26 · Designed.** Stages are numbered in firing order: stage 1 fires first, stage 2 next, and so on. A stage keeps its number as the stages before it fire.
Source: owner, 2026-12-14 (DEC-49).

**STAGE-3 · Inherited.** The parts that can be put in a stage are those that do something when it fires: engines of every kind, decouplers, and a landing leg that is set to wait for staging.
Source: `IsStageable` in `Nova/Components/NovaEngineModule.cs`, `NovaDecouplerModule.cs` (`staged`), `NovaLandingLegModule.cs` (`RequiresStaging`), `NovaDockingModule.cs`; DEC-6. Open: DEC-78.

**STAGE-4 · Provisional.** A part that can be staged may be left out of the order altogether ("not staged"). It then never fires.
Source: `specs/topic-protocol.md` §5.4. Open: DEC-156.

**STAGE-5 · Provisional.** A stage may be empty: one the player added and has not filled. Launching skips empty stages. A stage that loses its last part, to a move or to that part's deletion, ceases to exist.
Source: `specs/topic-protocol.md` §5.4. Open: DEC-157.

**STAGE-30 · Inherited.** The player can change the firing order: move a part to another stage, move it into a new stage between two others, take it out of staging (STAGE-4), and reorder whole stages. A symmetry group moves together.
Source: `NovaStageTopic.cs`; Dragonglass `StageTopic.cs` ops `movePart`, `movePartToNewStage`, `moveStage`.

**STAGE-31 · Provisional.** One member of a symmetry group can be moved to another stage by itself.
Source: `specs/ui-design.md` §17.1, §17.2. Open: DEC-158.

**STAGE-32 · Provisional.** The player can add a stage; a new stage fires last. A stage can be removed only when it holds no part, detached parts included; removing a stage that holds parts is refused, with the reason.
Source: DEC-48, DEC-62.

**STAGE-41 · Designed.** The firing order can be changed in flight, as in the editor.
Source: owner, 2026-12-14; `NovaStageTopic.cs`.

**STAGE-40 · Inherited.** In flight, a vessel's stages are those still to fire, and one of them fires next.
Source: `NovaStageTopic.cs` `CollectStageScalars` (`currentStageIdx`).

## 3. What staging a part does

**STAGE-8 · Inherited.** Staging an engine ignites it. What it then does is ENG-9 onward.
Source: `NovaEngineModule.cs` `OnActive`.

**STAGE-9 · Designed.** Staging a decoupler separates the vessel. The separation is decided in that instant: the piece is a vessel of its own, with its own resources, before anything has moved.
Source: owner (DEC-8; `specs/architecture.md` D19, §5.5).

**STAGE-10 · Inherited.** A decoupler releases at one particular face, its *explosive node*: the top node for stack decouplers, the surface-attach face for radial ones (ReStock Plus's inflatable airlock: the bottom node). It cuts the joint with whatever is attached there. If that is the decoupler's parent, the decoupler leaves with the discarded side; if it is a child, the decoupler stays and the child leaves. With nothing attached at that face, nothing separates and the decoupler is spent. Where a craft does not say how a decoupler is attached, the joint to its parent is cut. What leaves with a decoupler's stage (STAGE-16) is what its explosive node cuts loose.
Source: `NovaDecouplerModule.cs` `OnStart`, `DecoupleSingle`; legacy data `structural/decoupler*.cfg` (`explosiveNodeID`). Open: DEC-75.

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

Source: `NovaDecouplerModule.cs` `DecoupleSingle`, `ApplyForces`; legacy data `ejectionForce`.

**STAGE-12 · Inherited.** The player can set a stack decoupler to *full separation* in the editor: when staged it releases every part attached to it, its parent and all its children, and is left as debris between them; each neighbour gets the impulse of STAGE-11. A radial decoupler has one face and cannot be set to it. There are no separator parts: full separation does their work.
Source: `NovaDecouplerModule.cs` `DecoupleOmni`, `CanFullSeparate`; `Nova/Telemetry/NovaPartTopic.cs` op `setFullSeparation`; legacy data `structural/separators.cfg`; DEC-67.

**STAGE-13 · Provisional.** A decoupler that is its vessel's root separates nothing when staged. A decoupler in no stage never fires.
Source: chosen in building the server. Open: DEC-159.

**STAGE-14 · Provisional.** After a staged separation the player goes on flying the side that has the vessel's root part; the dropped side is a new vessel.
Source: chosen in building the server. Open: DEC-160.

**STAGE-15 · Designed.** A break-up that physics causes (a collision, a joint failing) is reported to the simulation piece by piece, as it happened; the simulation works nothing out. If the vessel being flown ends in a break-up, the game chooses what the player flies next: a piece of that break-up that can be controlled (the most massive); otherwise the nearest controllable, stable vessel; otherwise the flight ends at the tracking station. Wreckage that cannot be controlled is never flown. A piece of "that break-up" is one split off in the 2 s before the vessel ended.
Source: owner (DEC-8, DEC-16; `specs/architecture.md` D19, D21, §5.7); the 2 s window: chosen in building.

## 4. Which tanks feed which engines

**STAGE-16 · Designed.** There are no fuel lines. What an engine can draw from follows from staging. A *stage*, for propellant, is the set of parts that one staging event discards: everything below a decoupler leaves when that decoupler fires. The parts that are never discarded are one more stage.
Source: owner, 2026-12-09 (DEC-7; `specs/architecture.md` D8; `specs/solver-spec.md` §3.5).

**STAGE-17 · Designed.** A tank feeds the engines, fuel cells and thrusters of its own stage, and no others unless it is marked (STAGE-20).
Source: as STAGE-16.

**STAGE-18 · Designed.** One rule decides whether an engine draws from a tank, in the editor and in flight (STAGE-17 and STAGE-20). It is what decides which engine an empty tank is loaded for (TANK-23).
Source: owner, 2026-12-11 (DEC-10; `specs/architecture.md` §9).

**STAGE-20 · Designed.** A tank can be marked as feeding particular other stages. A mark is one-way: the marked tank supplies that stage's consumers, and that stage's tanks do not flow back. Booster tanks marked for the core's stage are asparagus staging; a drop tank is a tank in a stage with no engine, marked for the stage that has one.
Source: owner, 2026-12-09 (DEC-7; `specs/solver-spec.md` §3.5). Open: DEC-28.

**STAGE-21 · Provisional.** A mark belongs to the part (all of its tanks) and names a stage by its number (STAGE-26): the stage whose firing drops the parts it feeds, or the parts nothing drops. Because it names a number and not a decoupler, a mark names whatever stage has that number after the player reorders the stages.
Source: DEC-28.

**STAGE-42 · Provisional.** The player sets a tank's marks in the editor. A tank can only be marked for a stage that some part of the craft leaves with; marking it for its own stage does nothing and is not kept. A mark that a later reordering leaves pointing at no stage stays on the tank, feeds nothing, and can be removed. A mark is part of the part's configuration: saved with the craft and taken by a copy. A mark can connect an engine to a tank nobody has loaded, which is then loaded for that engine (TANK-23).
Source: DEC-28, DEC-41.

**STAGE-22 · Provisional.** Parts dropped by the same staging event are one stage and share propellant: two boosters that leave together feed each other's engines.
Source: `specs/solver-spec.md` §3.5; DEC-29.

## 5. Drain order

**STAGE-23 · Designed.** Where an engine can draw from several tanks, a tank that staging discards earlier drains before one discarded later, and tanks that are never discarded drain last. A tank that stays is not touched while one that leaves can supply.
Source: owner, 2026-12-09 (DEC-7; `specs/solver-spec.md` §3.5).

**STAGE-24 · Inherited.** Tanks of equal standing that feed the same engine drain in proportion to what each holds: equal tanks stay equal, and unequal tanks run dry together.
Source: `StagingFlowSystem.cs` `WaterFill`; `specs/solver-spec.md` R5. Open: DEC-63.

**STAGE-25 · Designed.** Drain order is for tanks only. A vessel's batteries are one pool and drain equally, wherever they sit on the craft; staging gives them no order (POW-6). A tank that is refilled is refilled in the reverse of its drain order: what drains first fills last.
Source: owner (DEC-21; `specs/solver-spec.md` §3.5, §9 questions 2 and 11); owner, 2026-12-14 (DEC-122).

## 6. What figures a stage has

**STAGE-29 · Inherited.** Each stage has a delta-v in m/s, a thrust-to-weight ratio at ignition, a thrust, a burn time, and its masses. They come from burning the craft as it is, stage by stage at full throttle, on the same rules as a flight: reach, feed marks, drain order and staging. Each stage fires in order and burns until the tanks that the next stage with a decoupler drops have stopped feeding anything (with no such stage, until nothing gives thrust); what it drops counts for nothing after. The figures are vacuum figures (ENG-7). In the editor the ratio is against 9.80665 m/s²; in flight against gravity where the vessel is. A stage that burns nothing has zero delta-v and a ratio of zero.
Source: `NovaStageTopic.cs` `Simulate`, `RecomputeEditor`, `RecomputeFlight`; `Nova.Core/Resources/DeltaVSimulation.cs`.

**STAGE-50 · Provisional.** A stage's thrust-to-weight ratio is its thrust at ignition over its mass at ignition (after what it drops).
Source: DEC-124.

**STAGE-51 · Provisional.** A stage's delta-v is the thrust integrated over the mass the craft actually loses, boil-off included: between two events of the burn, thrust over mass flow times the log of the mass ratio.
Source: DEC-124.

**STAGE-60 · Inherited.** Each stage also has the delta-v left from its ignition on: its own and that of every stage that fires after it.
Source: Dragonglass `ui/packages/instruments/src/flight/StagingStack.svelte` (`cumulative`), fed by `NovaStageTopic.cs`.

**STAGE-61 · Provisional.** The craft has a delta-v in all: the sum over its stages.
Source: DEC-142.

**STAGE-52 · Provisional.** A craft that cannot be launched (EDIT-28) has no stage figures, and the reason is given. Nor does a craft with a stage whose burn would not end (a cap of 10⁷ s).
Source: DEC-124.
