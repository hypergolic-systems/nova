# Engines

What engines there are and what they burn, their thrust and specific impulse, throttle and ignition, solid motors, gimbal, what happens when an engine runs out, and what the player sees. How rules are written and kept: [`README.md`](README.md). Which tanks an engine draws from is in [`staging.md`](staging.md) §5 and §6.

Paths, unless written in full:
- *old code*: `legacy/Nova.Core/…` and `legacy/Nova/…`; *old data*: `legacy/configs/overrides/…`
- *old UI*: branch `main`, `ui/apps/nova/src/components/…`
- *server*: `server/nova-server/src/…`; a test named without a file is in the file just cited
- *new UI*: `ui/apps/nova/src/…`; *client*: `plugins/Nova.Client/…`

## 1. Kinds and propellants

**ENG-1 · Designed · Ported.** An engine burns one named mixture of real propellants, in fixed proportions by volume:

| Mixture | Propellants, by volume | Mixture density, kg/L | By mass |
|---|---|---:|---|
| Kerolox | RP-1 2 : Liquid Oxygen 3 | 1.04 | RP-1 31 %, oxygen 69 % |
| Hydrolox | Liquid Hydrogen 3 : Liquid Oxygen 1 | 0.3525 | hydrogen 15 %, oxygen 85 % |
| Methalox | Methane 4 : Liquid Oxygen 5 | 0.8533 | methane 22 %, oxygen 78 % |
| Hypergolic | Hydrazine 1 : NTO 1 | 1.225 | hydrazine 41 %, NTO 59 % |
| Monopropellant | Hydrazine | 1.0 | |
| Solid | Solid Propellant | 1.8 | |
| Ion | Xenon (and electrical power: ENG-18) | 2 | |

Source: owner, 2026-12-10 (DEC-1); old data `_finalize/chemistry.cfg`. Port: `data/Parts` (`[[engine.propellant]]`, `chemistry`); `tests/definitions.rs` `everything_nova_ships_reads_strictly_and_every_reference_in_it_resolves`.

**ENG-2 · Inherited · Ported.** The proportions are gameplay values, by volume, not real mixture ratios. The stock tanks were sized against them and against the resource densities; none is to be changed toward its real value without rebalancing the rest.
Source: `_finalize/chemistry.cfg` (header comment). Port: `data/Resources/Nova.toml` repeats the caution. For the owner (DEC-76): the old editor's Balance used a different hydrolox ratio from the old engines themselves, 74 : 26 by volume against the engines' 75 : 25 (old UI `editor/TankRowEditor.svelte` `LOX_PER_FUEL`); the new implementation has one source, the engine's definition.

**ENG-3 · Designed · Ported.** There is no nuclear engine. The old design's nuclear thermal engine is dropped entirely until Nova designs its own; the LV-N "Nerv" and ReStock Plus's "Cherenkov" are not Nova parts and are not offered.
Source: owner, 2026-12-10 (DEC-5). Port: no definition in `data/Parts`; the mixture and the component are gone from the definition format (`defs.rs`). The old model remains as history (`Nova.Core/Components/Propulsion/NuclearEngine.cs`).

**ENG-4 · Inherited · Ported.** There are no air-breathing engines. The old design removed the jet engines and the R.A.P.I.E.R. from the game, and with them the liquid-fuel-only fuselages.
Source: old data `propulsion/jetEngine*.cfg`, `miniJet.cfg`, `rapierEngine.cfg`, `mk3FuselageLF_*.cfg`, `mk2Fuselage.cfg`, `miniFuselage.cfg`, `mk2FuselageShortLiquid.cfg` (each a `!PART`). Port: none has a definition, and a part with no definition is not offered in the editor (DEC-6; client `Editor.cs` `PartFilterId`). Whether they stay removed is open: DEC-67.

**ENG-5 · Designed · Ported.** Hydrogen gives little delta-v per litre of tank: a hydrolox stage on stock-sized tanks has about 40 % less delta-v than the same stage in stock. That is intended. Hydrogen stages need bigger tanks, and nothing is resized to make up for it.
Source: owner, 2026-12-10 (DEC-4; `specs/stock-parts.md` §11 decision 9, §3.4). Port: nothing to build; the definitions carry the old design's volumes and densities.

## 2. The engines

**ENG-6 · Inherited · Ported.** Each engine has a rated thrust and a specific impulse. The old design's values for stock parts are kept (DEC-1).

| Engine | Mixture | Thrust, kN | Specific impulse, s | Gimbal range, ° | Class |
|---|---|---:|---:|---:|---|
| LV-T30 "Reliant" | kerolox | 240 | 304 | none | booster |
| LV-T45 "Swivel" | kerolox | 215 | 315 | 3 | booster |
| RE-I5 "Skipper" | kerolox | 650 | 338 | 2 | sustainer |
| RE-M3 "Mainsail" | kerolox | 1500 | 304 | 2 | booster |
| LFB KR-1x2 "Twin-Boar" (with a 32 000 L tank) | kerolox | 2000 | 304 | 1.5 | booster |
| RE-L10 "Poodle" | hydrolox | 250 | 462 | 5 | vacuum |
| T-1 Toroidal Aerospike "Dart" | hydrolox | 180 | 436 | none | vacuum |
| Kerbodyne KR-2L+ "Rhino" | hydrolox | 2000 | 448 | 4 | vacuum |
| S3 KS-25 "Vector" | hydrolox | 1000 | 452 | 10.5 | vacuum |
| S3 KS-25x4 "Mammoth" | hydrolox | 4000 | 452 | 2 | vacuum |
| LV-909 "Terrier" | methalox | 60 | 360 | 4 | vacuum |
| 48-7S "Spark" | methalox | 20 | 350 | 3 | sustainer |
| LV-1 "Ant" | hypergolic | 2 | 309 | none | booster |
| LV-1R "Spider" | hypergolic | 2 | 304 | 10 | booster |
| 24-77 "Twitch" | hypergolic | 16 | 304 | 8 | booster |
| Mk-55 "Thud" | hypergolic | 120 | 324 | 8 | sustainer |
| O-10 "Puff" | monopropellant | 20 | 240 | 6 | booster |
| IX-6315 "Dawn" | ion | 0.09 | 3100 | none | ionic |

ReStock Plus:

| Engine | Mixture | Thrust, kN | Specific impulse, s | Gimbal range, ° | Class |
|---|---|---:|---:|---:|---|
| LV-303 "Pug" | kerolox | 25 | 330 | none | vacuum |
| LV-T15 "Valiant" | kerolox | 100 | 270 | 5 | booster |
| Mk-1H "Torch" | kerolox | 55 | 295 | 1 | booster |
| RK-1 "Trash Panda" | kerolox | 32 | 300 | 22.5 | booster |
| UR-137 "Schnauzer" | kerolox | 110 | 350 | 3 | vacuum |
| RK-107 "Ursa" | kerolox | 260 | 300 | none | booster |
| KR-1 "Boar" | kerolox | 1000 | 300 | 3 | booster |
| UR-1 "Galleon" | kerolox | 1350 | 305 | 5 | booster |
| UR-2 "Caravel" | hydrolox | 510 | 320 | 2 | sustainer |
| KR-10A "Corgi" | hydrolox | 750 | 355 | 4 | vacuum |

Solid motors are in ENG-14.
Source: old data `propulsion/liquidEngine*.cfg`, `restock-engine-*.cfg`, `ionEngine.cfg`, `omsEngine.cfg` (`thrust`, `isp`, `gimbalRange`, `engineClass`, `novaChemistry`). Port: `data/Parts` (`thrust_n`, `isp_s`, `chemistry`, `[engine.gimbal]`, `class`); every value was compared with the old data for this extraction and matches. Thrust, specific impulse and mixture are simulated; gimbal is not (ENG-17), class is a label (ENG-26), and the Dawn is not simulated at all (ENG-18).

**ENG-7 · Inherited · Ported.** Thrust and specific impulse are the vacuum figures at every altitude. Air pressure changes neither.
Source: `Nova.Core/Components/Propulsion/Engine.cs` (`Thrust`, `Isp`: "vacuum"; `ComputeDerivedFields` has no pressure term). Port: `catalog.rs` `EngineDef` ("Vacuum only: static pressure is not modelled yet").

**ENG-8 · Inherited · Ported.** At full throttle an engine burns thrust ÷ (specific impulse × 9.80665 m/s²) kilograms a second, drawn from its propellants in its mixture's proportions by volume. The Swivel at full throttle burns 69.6 kg/s: 26.8 L/s of RP-1 and 40.2 L/s of oxygen.
Source: `Engine.cs` `ComputeDerivedFields` (`G0`, `massFlow`, `batchMass`, `MaxFlow`). Port: `catalog.rs` `EngineDef::max_mass_flow`, `max_volume_flows`; `resources.rs` tests `a_burning_engine_drains_only_its_own_stage_at_its_mass_flow`, `burn_out_is_an_exact_event_and_consumption_matches_the_integrated_flow`.

## 3. Ignition and throttle

**ENG-9 · Inherited · Ported.** An engine does nothing until its stage fires. Staging ignites it, and it stays ignited: through a quicksave and quickload, and after it is dropped.
Source: `Nova/Components/NovaEngineModule.cs` `OnActive`; `Engine.cs` `Active`, `Save`, `Load`. Port: `core.rs` `op_stage`; `world.rs` `Part::ignited`; `save.rs` (the engine's `active`).

**ENG-10 · Inherited · Ported.** An ignited liquid engine follows the vessel's throttle. Thrust and propellant flow are both proportional to it, from zero to full, with no minimum throttle and no spool-up. Every ignited engine on the vessel gets the same throttle.
Source: `NovaEngineModule.cs` `FixedUpdate`, `ApplyPlayerThrottle` (the vessel's main throttle); `Engine.cs` `OnPreSolve`. Port: `world.rs` `engine_demand`; `resources.rs` test `throttle_scales_consumption_linearly`.

**ENG-11 · Inherited · Not ported.** In flight the player can shut down an ignited engine and start it again, engine by engine, without touching the staging. There is no limit on restarts and nothing is consumed by one. A shut-down engine ignores the throttle.
Source: `Nova/Telemetry/NovaPartTopic.cs` op `setEngineActive` (flight only; not for an ion engine that has tripped); old UI `prp/PrpView.svelte` (Start / Stop on each engine row). Port: there is no such command (`core.rs` `on_topic_command`); an engine that has been staged stays lit for good.

**ENG-12 · Inherited · Not ported.** A probe that has lost its authority to command (its store of commands from the ground has run out) cannot throttle: its engines read a throttle of zero whatever the player sets.
Source: `NovaEngineModule.cs` `FixedUpdate` (`ControlAuthorizedThisTick`); `Nova/Components/NovaVesselModule.cs`. Port: probe control is not simulated (`defs.rs` `INERT_COMPONENTS`: `probe`); the throttle always applies.

## 4. Solid motors

**ENG-13 · Designed · Ported.** A solid motor ignites when it is staged, ignores the throttle, and burns at full until its propellant is gone, including after it has been dropped. (In the old mod a solid motor was an ordinary engine: it followed the throttle and could be shut down.)
Source: owner (DEC-15). Port: `world.rs` `engine_demand`; `tests/editor.rs` `a_solid_motor_burns_from_staging_to_empty_whatever_the_throttle_and_after_it_is_dropped`.

**ENG-14 · Inherited · Ported.** A solid motor carries its own propellant, cast into the part. No tank feeds it, it feeds nothing else, and its contents cannot be changed in the editor (TANK-29).

| Motor | Thrust, kN | Specific impulse, s | Propellant, L | Propellant, kg | Burn time, s |
|---|---:|---:|---:|---:|---:|
| Sepratron I | 18 | 180 | 35 | 63 | 6.2 |
| FM1 "Mite" | 12.5 | 200 | 170 | 306 | 48.0 |
| F3S0 "Shrimp" | 30 | 220 | 375 | 675 | 48.5 |
| RT-5 "Flea" | 192 | 225 | 585 | 1 053 | 12.1 |
| RT-10 "Hammer" | 227 | 235 | 1 565 | 2 817 | 28.6 |
| BACC "Thumper" | 300 | 250 | 3 420 | 6 156 | 50.3 |
| S1 SRB-KD25k "Kickback" | 670 | 268 | 10 835 | 19 503 | 76.5 |
| S2-17 "Thoroughbred" | 1700 | 270 | 33 335 | 60 003 | 93.5 |
| S2-33 "Clydesdale" | 3300 | 272 | 68 335 | 123 003 | 99.4 |
| ReStock Plus: Launch Escape System Jr. | 200 | 180 | 105 | 189 | 1.7 |
| ReStock Plus: RT-1 "Mallet" | 115 | 165 | 335 | 603 | 8.5 |
| ReStock Plus: RT-2 "Striker" | 125 | 165 | 665 | 1 197 | 15.5 |
| ReStock Plus: TCK-2 "Castor" (gimbal 3°) | 1300 | 225 | 24 165 | 43 497 | 73.8 |
| ReStock Plus: STS-1 "Anvil" (gimbal 3°) | 2250 | 238 | 30 000 | 54 000 | 56.0 |

Mass is litres × 1.8 kg/L; burn time is worked from ENG-8 and is not a stored value.
Source: old data `propulsion/solidBooster*.cfg`, `restock-srb-*.cfg`, `restock-engine-les-2.cfg`. Port: `data/Parts` (the same values; `holds = ["Solid Propellant"]` was added in porting). No stock solid motor gimbals: the old design took stock's gimbal off the Thoroughbred and the Clydesdale.

## 5. Running out

**ENG-15 · Inherited · Ported.** An engine short of one propellant runs at the level its scarcest propellant allows, and draws all its propellants at that level, in proportion. It never burns one propellant without the other. With any propellant gone it gives no thrust.
Source: `Nova.Core/Systems/StagingFlowSystem.cs` `Solve` (the coupling pass); `Engine.cs` `NormalizedOutput`. Port: `specs/solver-spec.md` §3.1; `tests/editor.rs` `an_engine_left_burning_empties_exactly_the_tanks_the_editor_loaded_for_it_and_leaves_nothing_over`.

**ENG-16 · Inherited · Not ported.** An engine that was giving thrust and gets none while the throttle is up has *flamed out*: it is marked so, and a flameout effect plays once. It is not shut down. If propellant reaches it again it burns again, and the mark clears; it also clears when the throttle is brought to zero.
Source: `NovaEngineModule.cs` `Update` (`flamedOut`, `wasFlowing`); `Engine.cs` `Flameout`, `EngineStatus`. Port: the thrust does go to zero and does resume (ENG-15). What is missing is the mark: the server reports an engine's thrust fraction and nothing else, so nothing tells the player an engine has flamed out, and no effect plays.

## 6. Gimbal

**ENG-17 · Inherited · Not ported.** An engine with a gimbal range (ENG-6) swivels its thrust to steer. The vessel's attitude control decides the deflection, sharing the work between gimbals, reaction wheels and RCS. A gimbal's authority is proportional to the thrust its engine is giving now: none when the engine is off or starved. The nozzle visibly returns to centre when the engine stops.
Source: `NovaEngineModule.cs` `FixedUpdate` (the gimbal pose), `GetPotentialTorque`; `NovaVesselModule.cs` (four gimbal slots per engine in the attitude solver); `Engine.cs` `GimbalRangeRad`. Port: the definitions carry `[engine.gimbal]` and nothing reads it (`defs.rs` `UNUSED_ATTRIBUTES`); the per-frame output has a gimbal field that is always zero (`proto/nova_control.proto`); stock's own gimbal module is taken off simulated parts. No engine gimbals. Attitude control is the client's for now (DEC-18) and is not built.

## 7. The ion engine

**ENG-18 · Inherited · Not ported.** The IX-6315 "Dawn" burns xenon and electrical power together:
- at full throttle it draws 2300 W and gives 0.09 kN at 3100 s;
- its thrust follows whichever of the two it is shorter of, xenon or power;
- 34 % of the power it draws becomes heat in the engine (782 W at full). The engine can pass up to 1500 W of heat to the vessel's radiators; with nowhere to put it the engine warms from 290 K, and at 1500 K it *trips* (after about 2 h 9 min at full throttle with no radiator);
- it also trips if xenon runs short while power does not (xenon supplied more than 5 % below power supplied);
- a tripped engine is off and ignores the throttle until the player resets the trip, and must then be started again;
- when power is short it is served after avionics and cryocoolers.

Source: `Nova.Core/Components/Propulsion/IonEngine.cs` (`ThrustOutputFraction`, `OnPostSolve`, `Trip`); `Nova/Components/NovaIonEngineModule.cs` `ApplyPlayerThrottle`; `NovaPartTopic.cs` op `setIonResetTrip`; old data `propulsion/ionEngine.cfg`. Port: the definition carries every number (`data/Parts/Stock/ionEngine.toml`), and the component is not simulated (`defs.rs` `INERT_COMPONENTS`: `ion_engine`). In the game the Dawn is a part with mass that gives no thrust and draws nothing.

## 8. RCS thrusters

**ENG-19 · Inherited · Not ported.** RCS thrusters burn hydrazine at 230 s: 1 kN per nozzle for the RV-105 block, 0.1 kN for the RV-1X, 2 kN for the linear port and 0.2 kN for the small one. The Vernor burns hydrazine and NTO 1 : 1 at 280 s and gives 12 kN. Thrusters draw from tanks by the same rule as engines.
Source: `Nova.Core/Components/Propulsion/Rcs.cs`; old data `propulsion/rcsBlock*.cfg`, `rcsLinear*.cfg`, `vernorEngine.cfg`. Port: the definitions carry the numbers (`[rcs]`); the component is not simulated (`defs.rs` `INERT_COMPONENTS`: `rcs`). No thruster fires or uses propellant.

## 9. What the player sees

**ENG-20 · Inherited · Not ported.** In flight every engine has a row: its name, its state in a word, a Start / Stop control (ENG-11), and its thrust now over its rated thrust in kN. The states are burning, flamed out, idle (ignited, no thrust asked) and off.
Source: old UI `prp/PrpView.svelte` (`engineLabel`: BURN, FLAME, IDLE, OFF); `Engine.cs` `EngineStatus`. Port: the server serves no engine data to the UI (`proto/nova_topics.proto` `TopicKind`: structure, tanks, power, orbit). On the server's path the vessel view has no engine rows.

**ENG-21 · Inherited · Not ported.** For each engine the player can see the propellant it can still reach: for each propellant, the amount left over the capacity of all the tanks that engine draws from. Engines that share the same tanks are shown as one group.
Source: `Nova/Telemetry/NovaEngineTopic.cs` `RebuildStructure`, `SampleEngines`; `Nova.Core/Telemetry/EngineFrameFormatter.cs`. Port: nothing serves it. (In the editor, the reverse is served: for each tank, the engines that draw from it: TANK-45.)

**ENG-22 · Inherited · Not ported.** Pointing at an engine in the editor's parts list shows what it is: its class, thrust in kN, specific impulse in s, gimbal range in degrees, and its propellants with their proportions.
Source: `Nova.Core/Telemetry/PartInfoFormatter.cs` (the `E` frame); old UI `editor/PartInfoPopup.svelte`. Port: the data is served: the `CATALOG` topic lists every part the server simulates with what it is (`PartInfo`: title, dry mass, tank volume, rated power, battery, and for an engine `EngineInfo`: class, thrust, specific impulse, gimbal range, propellants by volume, solid or not; `topics.rs` `part_info`), before it is placed; test `tests/editor.rs` `eng22_the_catalogue_says_what_an_engine_is_before_it_is_placed`. The card that shows it is built (`components/editor/PartInfoCard.svelte`; EDIT-36) and opens from the part menu for a part on the craft (EDIT-60). Not ported: what the pointer is on in stock's parts list does not reach the UI on the server path (the old mod published it on `NovaPartInfoTopic`; EDIT-36), so the card does not open on pointing at the parts list.

**ENG-23 · Inherited · Not ported.** An engine's plume and running sound follow the thrust it is actually giving, not the throttle setting: a starved engine's plume shrinks. Igniting, shutting down and flaming out each have their own sound.
Source: `NovaEngineModule.cs` `Update`, `CreateWaterfallControllers` (`throttle` is the thrust fraction). Port: the client plays no engine effects; the definitions' `[effects]` are not acted on (`defs.rs` `INERT_COMPONENTS`).

**ENG-24 · Provisional · Ported.** In the editor an engine's propellants are shown as percentages by volume where a tank offers to be balanced for it ("CH₄ 44% + LOX 56%"), and a solid motor is drawn differently from an engine that tanks feed.
Source: `topics.rs` `engine_propellants`; `specs/ui-design.md` §18.5.

**ENG-27 · Provisional · Ported.** In the editor the propulsion section lists the craft's engines with their rated thrust and specific impulse, engines of one definition as one row with a count, a solid motor said to be one; under them the craft's dry mass and its mass at launch (dry mass and the starting amounts).
Source: new UI `vessel/adapters/editor-build.ts` (`designEngines`, `craftMass`), from `CraftPart.max_thrust`, `isp`, `dry_mass` and the slices' amounts; `loadout/loadout.test.ts` "the editor's view from the document alone". (Before protocol 9 these rows came from the old mod's part topics, which nothing serves under the new client.)

**ENG-25 · Inherited · Ported.** Engines generate no electricity. The old design removed the alternator from every engine and put nothing in its place.
Source: old data `propulsion/liquidEngine*.cfg` (`!MODULE[ModuleAlternator]`). Port: no engine definition has a generator.

**ENG-26 · Inherited · Differs.** An engine's class (booster, sustainer, vacuum, ionic) is a label shown with the part. It changes nothing about how the engine behaves.
Source: `Engine.cs` `Class`; `Nova/Components/ComponentFactory.cs` `CreateEngine`. Port: the definitions carry `class` and the catalogue serves it (`EngineInfo.class`); the part card names an engine by it ("Booster engine"; `craft/part-info.ts`, test `vessel/adapters/power.test.ts` "an engine reads as its class …"). Different: the craft document does not carry it, so it is not shown on the craft's own rows (the propulsion section, the staging stack).
