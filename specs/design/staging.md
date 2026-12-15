# Staging

What a stage is, the order stages fire in, what staging a part does, which tanks feed which engines and in what order they drain, and what figures a stage has. How rules are written and kept: [`README.md`](README.md). What an engine does once ignited is in [`engines.md`](engines.md); what a tank holds is in [`tanks.md`](tanks.md). How stages are shown and edited is in `specs/ui-design.md` §17.

## 1. Whose staging it is

**STAGE-1.** Staging is Nova's own. The firing order is part of the craft, saved with it, and changed only through Nova's own commands.

## 2. Stages and firing order

**STAGE-2.** A craft's staging is an ordered list of stages. One staging action fires the next stage whole: every part in it acts in the same instant. With no stage left, staging does nothing.

**STAGE-26.** Stages are numbered in firing order: stage 1 fires first, stage 2 next, and so on. A stage keeps its number as the stages before it fire.

**STAGE-3.** The parts that can be put in a stage are engines of every kind and decouplers. Nothing else is staged: landing legs, for example, are not.

**STAGE-4.** A part that can be staged may be left out of the order altogether ("not staged"). It then never fires.

**STAGE-5.** A stage may be empty: one the player added and has not filled. Launching skips empty stages. A stage that loses its last part, to a move or to that part's deletion, ceases to exist.

**STAGE-30.** The player can change the firing order: move a part to another stage, move it into a new stage between two others, take it out of staging (STAGE-4), and reorder whole stages. A symmetry group moves together.

**STAGE-31.** One member of a symmetry group can be moved to another stage by itself.

**STAGE-32.** The player can add a stage; a new stage fires last. A stage can be removed only when it holds no part, detached parts included; removing a stage that holds parts is refused, with the reason.

**STAGE-41.** The firing order of the stages still to fire can be changed in flight, as in the editor.

**STAGE-40.** In flight, a vessel's stages are those still to fire, and one of them fires next.

## 3. What staging a part does

**STAGE-8.** Staging an engine ignites it. What it then does is ENG-9 onward.

**STAGE-9.** Staging a decoupler separates the vessel. The separation is decided in that instant: the piece is a vessel of its own, with its own resources, before anything has moved.

**STAGE-10.** A decoupler releases at one particular face, its *explosive node*: the top node for stack decouplers, the surface-attach face for radial ones (ReStock Plus's inflatable airlock: the bottom node). It cuts the joint with whatever is attached there. If that is the decoupler's parent, the decoupler leaves with the discarded side; if it is a child, the decoupler stays and the child leaves. With nothing attached at that face, nothing separates and the decoupler is spent. Where a craft does not say how a decoupler is attached, the joint to its parent is cut. What leaves with a decoupler's stage (STAGE-16) is what its explosive node cuts loose.

**STAGE-11.** A decoupler pushes the two sides apart with an equal impulse on each:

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

**STAGE-12.** The player can set a stack decoupler to *full separation* in the editor: when staged it releases every part attached to it, its parent and all its children, and is left as debris between them; each neighbour gets the impulse of STAGE-11. A radial decoupler has one face and cannot be set to it. There are no separator parts: full separation does their work.

**STAGE-13.** A decoupler that is its vessel's root separates nothing when staged. A decoupler in no stage never fires.

**STAGE-14.** After a staged separation the player goes on flying the side that has the vessel's root part; the dropped side is a new vessel.

**STAGE-15.** A break-up that physics causes (a collision, a joint failing) is reported to the simulation piece by piece, as it happened; the simulation works nothing out. If the vessel being flown ends in a break-up, the game chooses what the player flies next: a piece of that break-up that can be controlled (the most massive); otherwise the nearest controllable, stable vessel; otherwise the flight ends at the tracking station. Wreckage that cannot be controlled is never flown. A piece of "that break-up" is one split off in the 2 s before the vessel ended.

## 4. Which tanks feed which engines

**STAGE-16.** There are no fuel lines. What an engine can draw from follows from staging. A *stage*, for propellant, is the set of parts that one staging event discards: everything below a decoupler leaves when that decoupler fires. The parts that are never discarded are one more stage.

**STAGE-17.** A tank feeds the engines, fuel cells and thrusters of its own stage, and no others unless it is marked (STAGE-20).

**STAGE-18.** One rule decides whether an engine draws from a tank, in the editor and in flight (STAGE-17 and STAGE-20). It is what decides which engine an empty tank is loaded for (TANK-23).

**STAGE-20.** A tank can be marked as feeding particular other stages. A mark is one-way: the marked tank supplies that stage's consumers, and that stage's tanks do not flow back. Booster tanks marked for the core's stage are asparagus staging; a drop tank is a tank in a stage with no engine, marked for the stage that has one.

**STAGE-21.** A mark belongs to the part (all of its tanks) and names a stage: the stage whose firing drops the parts it feeds, or the parts nothing drops. When the player reorders the stages, in the editor or in flight, a mark stays with the stage it names, whatever number that stage then has.

**STAGE-42.** The player sets a tank's marks in the editor; in flight they do not change. A tank can only be marked for a stage that some part of the craft leaves with; marking it for its own stage does nothing and is not kept. A mark that a later reordering leaves pointing at no stage stays on the tank, feeds nothing, and can be removed. A mark is part of the part's configuration: saved with the craft and taken by a copy. A mark can connect an engine to a tank nobody has loaded, which is then loaded for that engine (TANK-23).

**STAGE-22.** Parts dropped by the same staging event are one stage and share propellant: two boosters that leave together feed each other's engines.

## 5. Drain order

**STAGE-23.** Where an engine can draw from several tanks, a tank that staging discards earlier drains before one discarded later, and tanks that are never discarded drain last. A tank that stays is not touched while one that leaves can supply.

**STAGE-24.** Tanks of equal standing that feed the same engine drain in proportion to what each holds: equal tanks stay equal, and unequal tanks run dry together.

**STAGE-25.** Drain order is for tanks only. A vessel's batteries are one pool and drain equally, wherever they sit on the craft; staging gives them no order (POW-6). A tank that is refilled is refilled in the reverse of its drain order: what drains first fills last.

## 6. What figures a stage has

**STAGE-29.** Each stage has a delta-v in m/s, a thrust-to-weight ratio at ignition, a thrust, a burn time, and its masses. They come from burning the craft as it is, stage by stage at full throttle, on the same rules as a flight: reach, feed marks, drain order and staging. Each stage fires in order and burns until the tanks that the next stage with a decoupler drops have stopped feeding anything (with no such stage, until nothing gives thrust); what it drops counts for nothing after. A stage that burns nothing has zero delta-v and a ratio of zero.

**STAGE-62.** The player chooses the conditions the figures of STAGE-29 are for, in the editor and in flight: vacuum, or a situation. A situation is either *current* or a body's sea level ("Laythe sea level"). Specific impulse and thrust follow the situation's ambient pressure (ENG-7), held for the whole burn; the thrust-to-weight ratio is against the situation's gravity. *Current* is where the vessel is in flight, and the launch site in the editor. In vacuum the ratio is against 9.80665 m/s² in the editor and against gravity where the vessel is in flight.

**STAGE-50.** A stage's thrust-to-weight ratio is its thrust at ignition over its mass at ignition (after what it drops).

**STAGE-51.** A stage's delta-v is the thrust integrated over the mass the craft actually loses, boil-off included: between two events of the burn, thrust over mass flow times the log of the mass ratio.

**STAGE-60.** Each stage also has the delta-v left from its ignition on: its own and that of every stage that fires after it.

**STAGE-61.** The craft has a delta-v in all: the sum over its stages.

**STAGE-52.** A craft that cannot be launched (EDIT-28) has no stage figures, and the reason is given. Nor does a craft with a stage whose burn would not end (a cap of 10⁷ s).
