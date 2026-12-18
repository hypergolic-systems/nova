# Engines

What engines there are and what they burn, their thrust and specific impulse, throttle and ignition, solid motors, gimbal, what happens when an engine runs out, and what there is to know about an engine. How rules are written and kept: [`README.md`](README.md). Which tanks an engine draws from is in [`staging.md`](staging.md) §5 and §6.

## 1. Kinds and propellants

**ENG-1.** An engine burns one named mixture of propellants, in fixed proportions by volume. The mixture and its proportions are the engine's definition's; the propellants are resources, each with the density its own definition gives (TANK-1). A mixture may also call for electrical power (the ion engine: ENG-18).

**ENG-2.** The proportions are gameplay values, by volume, not real mixture ratios. The tanks are sized against them and against the resource densities; none is to be changed toward its real value without rebalancing the rest. A mixture's proportions have one source, the engine's definition: everything that works with an engine's mixture, balancing a tank for the engine included, takes them from there.

**ENG-3.** There is no nuclear-thermal engine until Nova designs one. A part that is one has no Nova definition and is not offered (EDIT-4).

**ENG-4.** There are no air-breathing engines, and no tanks built only for their fuel. None has a definition, so none is offered in the editor (EDIT-4).

## 2. The engines

**ENG-6.** Each engine has a rated thrust and a specific impulse, both in vacuum (how they change in air is ENG-7), a gimbal range (none, or a range in degrees: ENG-17) and a class (ENG-26), all from its definition (ENG-22).

**ENG-7.** An engine's specific impulse follows its Isp curve against the ambient pressure: the curve gives specific impulse for each pressure, from vacuum up, and every engine's definition carries one. Propellant flow at a given throttle does not depend on pressure (ENG-8), so thrust follows from the specific impulse and the flow: thrust = mass flow × specific impulse × 9.80665 m/s², and an engine gives less thrust in air than in vacuum, in proportion to its lower specific impulse. The rated thrust and specific impulse of ENG-6 are the curve's vacuum point.
Open: is atmospheric performance later made more realistic than the Isp curve alone?

**ENG-8.** At full throttle an engine burns its rated thrust ÷ (its vacuum specific impulse × 9.80665 m/s²) kilograms a second, drawn from its propellants in its mixture's proportions by volume. An engine of 200 kN at 300 s burns 68.0 kg/s; if its mixture is two volumes of a 0.8 kg/L fuel to three of a 1.2 kg/L oxidiser (1.04 kg/L together), that is 26.1 L/s of fuel and 39.2 L/s of oxidiser.

## 3. Ignition and throttle

**ENG-9.** An engine does nothing until its stage fires. Staging ignites it, and it stays ignited: through a quicksave and quickload, and after it is dropped.

**ENG-10.** An ignited liquid engine follows the vessel's throttle. Thrust and propellant flow are both proportional to it, from zero to full, with no minimum throttle and no spool-up. Every ignited engine on the vessel gets the same throttle.

**ENG-11.** In flight the player can shut down an ignited engine and start it again, engine by engine, without touching the staging. There is no limit on restarts and nothing is consumed by one. A shut-down engine ignores the throttle.

**ENG-12.** A vessel without authority (CMD-5: no pilot at its flight controls, and no commands in its store) cannot throttle: its liquid engines take a throttle of zero whatever the player sets.

## 4. Solid motors

**ENG-13.** A solid motor ignites when it is staged, ignores the throttle, and burns at full until its propellant is gone, including after it has been dropped. It cannot be shut down. While its vessel is held waiting for the ground under it ([`../architecture.md`](../architecture.md) §5.10) it does not burn: the vessel is still, and the burn goes on when it is released.

**ENG-14.** A solid motor carries its own propellant, cast into the part. It is not a tank volume (TANK-3): no tank feeds it, it feeds nothing else, and the player cannot give it anything else to burn. Its thrust, specific impulse, propellant and gimbal (most have none) are its definition's like any engine's; its burn time follows from them by ENG-8 and is not a figure of its own.
Open: can the player launch a solid motor with less than its full propellant, or empty it, in the editor?

## 5. Running out

**ENG-15.** An engine short of one propellant runs at the level its scarcest propellant allows, and draws all its propellants at that level, in proportion. It never burns one propellant without the other. With any propellant gone it gives no thrust.

**ENG-16.** An engine that was giving thrust and gets none while the throttle is up has *flamed out*: it is marked so, and a flameout effect plays once. It is not shut down. If propellant reaches it again it burns again, and the mark clears; it also clears when the throttle is brought to zero.

## 6. Gimbal

**ENG-17.** An engine with a gimbal range (ENG-6), solid motors included, swivels its thrust to steer. The vessel's attitude control decides the deflection, sharing the work between gimbals, reaction wheels and RCS ([`control.md`](control.md) CTL-14 to CTL-20): gimbals first, and they also cancel the torque of the engines' own thrust (CTL-15). A gimbal's range is never scaled; the torque it can give is proportional to the thrust its engine is giving now: none when the engine is off or starved. The nozzle returns to centre when the engine stops.

## 7. The ion engine

**ENG-18.** An ion engine burns a propellant and electrical power together. Its definition gives its thrust and specific impulse, the power it draws at full throttle, the share of that power that becomes heat in the engine, the most heat it can pass to the vessel's radiators, its heat capacity, the temperature it starts at, the temperature at which it trips, and how far propellant may fall short of power before it trips:
- its thrust follows whichever of the two it is shorter of, propellant or power;
- the heat it cannot pass on warms the engine from its starting temperature, and at its trip temperature it *trips*;
- it also trips if propellant runs short while power does not (the share of its propellant supplied falls below the share of its power by more than its definition allows);
- a tripped engine is off and ignores the throttle until the player resets the trip, and must then be started again; it cannot be started while tripped;
- when power is short it is served in the third class (POW-18), after avionics and cryocoolers.

An ion engine drawing 2 kW at full throttle, 30 % of it becoming heat, makes 600 W of heat; with radiators that take 400 W the engine warms on the other 200 W.

## 8. RCS thrusters

**ENG-19.** An RCS thruster burns a mixture as an engine does (ENG-1), with a thrust per nozzle and a specific impulse from its definition. Thrusters draw from tanks by the same rule as engines (STAGE-17, STAGE-20): a thruster's stage is the stage its part is discarded with, the stage a tank on that part would have. Each nozzle's thrust, from none to full, is decided by the vessel's attitude control ([`control.md`](control.md)); it fires only while RCS is switched on (CTL-11), and a nozzle at full burns its thrust ÷ (the specific impulse × 9.80665 m/s²) kilograms a second, in proportion to its thrust below full.

## 9. What there is to know about an engine

**ENG-20.** In flight every engine has a state: burning, flamed out (ENG-16), idle (ignited, no thrust asked) or off (not ignited, or shut down). It also has the thrust it is giving now and its rated thrust, in kN.

**ENG-21.** For each engine, and for each propellant it burns, there is the amount it can still reach against the capacity of all the tanks it draws from. Engines that draw from exactly the same tanks share these figures.

**ENG-22.** An engine's definition states its class, its thrust in kN, its specific impulse in s and its Isp curve (ENG-7), its gimbal range in degrees, and its propellants with their proportions. The player can learn all of these about any engine, in the editor, before it is on the craft.

**ENG-23.** An engine's plume and running sound follow the thrust it is actually giving, not the throttle setting: a starved engine's plume shrinks. Igniting, shutting down and flaming out each have their own sound.

**ENG-27.** In the editor the craft has a dry mass and a mass at launch (its dry mass and the starting amounts), and the engines on it with their rated thrust and specific impulse, counted by definition.

**ENG-25.** Engines generate no electricity.

**ENG-26.** An engine's class (booster, sustainer, vacuum, ionic) is part of its definition, for the player's information. It changes nothing about how the engine behaves.
