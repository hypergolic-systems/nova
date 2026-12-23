# Power

Electrical power: the vessel's bus, the three kinds of component on it (storage, producers, consumers), the order producers are used in and consumers are served in, what each kind of device does, and what the player can control. How rules are written and kept: [`README.md`](README.md). Cryocoolers are in [`tanks.md`](tanks.md) (TANK-12 to TANK-18, TANK-52); the ion engine is ENG-18 in [`engines.md`](engines.md); antennas are in [`comms.md`](comms.md) (COMM-4 to COMM-8).

Units: electric charge is joules (J), its rate watts (W). 1 Wh = 3600 J.

This spec names no part. What a part has on the bus, and every figure of it (a battery's capacity and rate, a panel's rating, an avionics draw), is in the part's definition (`specs/part-data.md`); the rules here say what those figures mean. Examples use hypothetical parts.

## 1. The system

**POW-1.** A vessel has one electrical bus. Every battery, producer and consumer on the vessel is on it, wherever it sits on the craft; there is no wiring. Stored charge is joules; every flow is watts.

**POW-63.** Every component on the bus is one of three kinds:
- *storage*: a battery (§2), which holds charge and gives it back;
- a *producer*, which gives power: a solar panel, an RTG, a fuel cell, or a constant generator (§3);
- a *consumer*, which asks for power and is served according to its class (§4).

A part may carry any number of them: a command pod may have a battery and avionics, a panel only its generation.

**POW-2.** Generation is used before batteries are drawn on. Surplus generation charges the batteries; once they are full, producers are turned down to what is used. Power is never wasted or vented.

**POW-64.** Every rate on the bus is held constant between the moments the simulation chooses to change it. A quantity that changes continuously and feeds a rate (a vessel's distance from the Sun, an isotope's decay) is handed over in steps, and the size of the step is part of the rule that names it (`specs/solver-spec.md` §6.3).

## 2. Batteries

**POW-3.** A battery is launched full.

**POW-4.** A battery charges and discharges at most at its rate, which its definition states beside its capacity. The two are independent: neither is worked out from the other. A vessel's batteries together supply at most the sum of their rates, so a battery that holds a great deal at a low rate cannot carry a large load alone: a 1 MJ battery rated at 100 W gives 100 W to a 300 W load, and the rest must come from elsewhere.

**POW-6.** All of a vessel's batteries are one pool and drain equally. No battery is drawn on before another, whatever stage it is on and whatever staging drops first: they discharge in proportion to the charge each holds and charge in proportion to the room each has left, each within its rate (POW-4).

**POW-7.** A vessel has a low-charge alarm, raised while its total charge is below a level the player sets.

## 3. Producers

### 3.1 The order producers are used in

**POW-41.** Producers are in two groups, used in a fixed order; the player does not set it:
- the *first group* gives power that costs nothing to make: solar panels, RTGs and constant generators;
- the *second group* spends something to make it: fuel cells, which burn reactants.

When more power is available than is wanted, the second group is turned down before the first, including while a fuel cell is switched on: if the sun returns while a cell runs, the panels carry what they can and the cell is turned down by as much. Precisely:
- Loads are served first, by class (POW-18). Producers then run as hard as their output can be taken, the first group before the second. Within a group every producer is turned down by the same fraction of what it is asked for (a solar panel is asked for its layout's share of what the sunlight gives, POW-10, POW-11; an RTG for its decayed output, POW-13).
- "Taken" means by a load or by a battery charging. A battery charges at most at its rate (POW-4), and the batteries charge as one pool (POW-6). So a switched-on fuel cell gives the loads' demand plus what the batteries can take, less what the first group gives: with the sun back, the cell is turned down by the panels' output. It reaches nothing only when the first group alone covers the loads and every battery's charge rate (or the batteries are full). It does not charge batteries in preference to the first group.
- Batteries are drawn on last: never while a producer could still give more, so no battery discharges while a switched-on cell has output to spare; a battery discharges only for what the producers cannot give at their limits, the cell's included. A battery is never charged from another.
- Whether a fuel cell is switched on is POW-15's, on the batteries' total, and is not affected by any of this.

### 3.2 Sunlight

**POW-10.** A solar panel's rating is its output in full sun at the reference distance, Kerbin's mean distance from the Sun. Elsewhere sunlight falls off with the inverse square of the vessel's distance from the Sun: at twice the reference distance a panel gives a quarter of its rating, at half the distance four times it. A vessel in a planet's system has the sunlight of the planet's distance. The sunlight a vessel's panels see is handed to the simulation in steps of 1 % (POW-64): it is the whole power of 1.01 nearest to the inverse square, so exactly full sun at the reference distance and never more than half a step off elsewhere.

**POW-65.** A panel makes power only while its vessel is in sunlight. A vessel is eclipsed while a body stands between it and the Sun, and the bodies that can eclipse it are those of the planetary system it is in: the planet it orbits, or whose moon it orbits, and every moon of that planet, each taken as a sphere. A vessel orbiting the Mun can be eclipsed by Kerbin, the Mun or Minmus; one orbiting Kerbin by the same three; one orbiting the Sun by nothing. No other body eclipses a vessel, wherever it stands.

**POW-66.** A vessel on the ground is also in shadow while the ground stands between it and the Sun: it is night while the Sun is below its horizon, and terrain (a ridge, a crater wall) shades it as a body does. POW-65 applies on the ground too.

**POW-11.** How much a vessel's panels give depends on how they face each other, not on where the vessel is actually pointing. The vessel is taken to be held at the one attitude that is best for its own panels and radiators together:
- a fixed panel gives its share of the sunlight times the cosine of the sun's angle to its face;
- a tracking panel turns about its axis and gives its share times the sine of the sun's angle to that axis;
- a radiator loses to sunlight what THERM-2 says ([`thermal.md`](thermal.md));
- of the directions the sun could be in (200 sampled), the attitude is the one with the greatest product of what the panels give against their ratings and what the radiators reject against theirs. The vessel's output is the panels' total there, and each panel is credited a share of it in proportion to its rating;
- only panels that are deployed and radiators that are out count. With no such panels, or no such radiators, that factor is 1; so a vessel with no fixed radiator, which alone lose to sunlight, has the best attitude for its panels alone;
- the attitude is chosen again whenever the strength of sunlight steps (POW-10).

One panel alone gives its full share, to the resolution of the sampled directions (over 99 % for a fixed panel). Four identical fixed panels facing out round a stack at right angles to each other give at most √2 of their four ratings, about 35 % of their total. A panel and a flat radiator on one face at Kerbin give 100 % and 62 %, the sun full on both; at Moho, with 6.7 times the sunlight, the vessel turns to 78° from the sun and they give 20 % and 50 %. Mounted at right angles, both give their full share in either place.

**POW-12.** A panel whose definition says it deploys starts every launch folded and makes power only once fully extended. In flight the player extends it, and retracts it if its definition says it retracts; each takes the length of its animation, and a retracting panel goes on making power until it is folded. A panel that is moving takes no command until the move ends. The player acts on one panel at a time, or on all the vessel's panels at once (POW-27); acting on a panel does not act on its symmetry counterparts. A panel that does not deploy is always making power in sunlight.

**POW-40.** Until KSP has said which way every panel of a vessel faces, the layout is not known and every panel gives its full share of the sunlight; the attitude is then the radiators' own best.

**POW-42.** A panel whose animation KSP has not described unfolds and folds at once.

### 3.3 RTGs

**POW-13.** An RTG is powered by the decay of a radioactive isotope. Its definition gives its electrical output when new and the isotope's half-life; its output falls as the isotope decays, halving every half-life. That output is handed to the simulation in steps of 0.1 % of itself (POW-64): it is the output when new × 0.999 to the power of the whole steps since it first flew, a step every half-life × log₂(1/0.999). Its age counts from the first moment it flies, and is saved.

**POW-67.** The same decay makes heat, more of it than electricity, and it falls with the same law. The definition gives the heat when new; the thermal model takes it, and an RTG that cannot reject its heat grows hot.
Open: whether an RTG's electrical output depends on its temperature (a thermoelectric converter gives less as its cold side warms), so that a poorly cooled RTG gives less power.

### 3.4 Fuel cells

**POW-14.** A fuel cell turns reactants into power. Its definition names each reactant and the rate it draws at full output; it draws them in that fixed proportion and in proportion to its output, so a cell turned down to half draws half of each. It takes them from the tanks its stage can draw from (STAGE-17), through its own store (POW-16).

What the reactants give that does not become power is heat, which goes on the vessel's heat bus (THERM-1). The definition gives it at full output, and it is in proportion to the output. A cell runs only as far as its heat has somewhere to go: with no radiator, no evaporator on and no coolant that can still take heat it gives nothing and burns nothing. With coolant that is not yet all warm it runs until the coolant is, and then at the output whose heat the radiators take. So a vessel on fuel cells alone that is short of cooling loses power, for its lesser loads first (POW-18, THERM-5).

A cell of 2.5 kW giving 1.67 kW of heat, on a vessel whose only cooling is 1 kW of radiators, gives 1.5 kW.

**POW-15.** A fuel cell runs by itself. It starts when the vessel's total battery charge falls below one threshold and stops when it rises above another; both are in its definition, the first below the second. On a vessel with no battery it runs all the time. The player has no switch and cannot change the thresholds. The thresholds are gameplay in their own right. Their purpose: a fuel cell is not used through an ordinary night. While the panels give nothing the batteries take up the slack until the sun comes back, and the cell starts only when the load is too great for them to last. (A cell that starts below 20 % and stops above 80 % sits out any night that costs the batteries less than four fifths of their charge.) When the vessel's structure changes or a game is loaded, the cell is set afresh against its thresholds: on below the lower, off above the upper.

**POW-16.** A fuel cell holds a small store of reactants of its own, launched full, whose size and refill rate are in its definition. It runs from that store and refills it from the tanks whenever it falls to 10 %, until full. So a cell keeps running after its tanks run dry for as long as its store lasts at its output: a store sized for half an hour at full output keeps it at full output half an hour. The store is saved. Refilling is a load of the third class (POW-18), drawing the reactants from the tanks of the cell's stage in the cell's proportions. A fuel cell holds no charge of its own: its only store is its reactants.

### 3.5 Constant generators

**POW-68.** A constant generator gives the output its definition states whenever it can be taken, and is turned down as the first group is (POW-41).

## 4. Consumers and who is served first

**POW-18.** When the bus cannot supply every consumer, consumers are served by class, a higher class first; a lower class gets only what the higher ones leave. Within a class a shortage is shared so that every consumer gets the same fraction of what it asks. There are four classes, fixed per kind of device; the player does not set them:

| Class | Electrical consumers in it |
|---|---|
| First (served first; the last to drop out) | avionics of pods and cores (POW-19) |
| Second | radiator pumps (POW-24); cryocoolers (TANK-52); landing-leg motors (POW-24) |
| Third (served last; the class of any consumer not named) | reaction-wheel recharging (POW-22); ion engines (ENG-18); antennas in relay mode or originating a transmission (COMM-5, COMM-6); the thermometer (POW-24); the refilling of a fuel cell's reactant store (POW-16) |
| Lights | lights (POW-23) |

Open: where the lights' class is served among the other three.

Engines draw propellant, not power, and for propellant they are served between the second and third classes: where a fuel cell's reactant refill and an engine draw on the same tanks, the engine is served first.

**POW-19.** Every pod, cockpit and probe core draws power for its avionics all the time, in flight and on the pad, at the rate its definition states.

**POW-20.** A pod or probe core whose avionics get less power than they ask cannot control the vessel. A vessel is out of control until power returns unless a part it can be controlled from (CMD-10: a pod or cockpit with a kerbal who can fly at its Flight Controls, or a probe core) has its avionics fully powered. Out of control it has no attitude control: SAS does not hold, the player's attitude and translation input is ignored, and no gimbal, wheel or RCS thruster acts ([`control.md`](control.md) CTL-1).
Open: what else being out of control takes away (throttle, staging), and whether a piloted pod whose avionics fail differs from a probe core.

**POW-22.** A reaction wheel draws its rated power for each axis at full torque, so up to three times its rating with all three axes at full; the rating is its definition's, for one axis at full torque. Each wheel has its own energy store of 10 s at its rating, launched full, which it runs from; it recharges from the bus at its rating, starting when the store falls to 10 % and stopping when full. Recharging is in the third class. A wheel loses torque only when its store is empty and the bus cannot keep up, in proportion to what it gets. A store that has run out counts as empty until it holds a hundredth of its capacity again. What drains a wheel's store is the torque attitude control asks of it.

**POW-23.** A light is switched on and off by the player, gives light in the scene while on, and draws the power its definition states only while on. Lights are served in a class of their own (POW-18). Lights are otherwise largely undesigned.

**POW-24.** Other consumers, and what a shortage does to each:

| Device | Draws | Short of power |
|---|---|---|
| Landing leg | its motor's power while it moves, nothing at rest | the leg moves slower, and stops where it is with no power |
| Radiator pump | its definition's watts per watt of heat it rejects; a radiator with no pump nothing | cooling falls with it |
| Thermometer | its draw while it is observing | nothing: the observation goes on |
| Ion engine | ENG-18 | thrust falls (ENG-18) |
| Antenna | its transmit power while in relay mode or originating (COMM-5, COMM-6) | trips offline and draws nothing until power recovers (COMM-7) |
| Avionics | POW-19 | the vessel is out of control (POW-20) |
| Cryocooler | TANK-13 | boil-off rises toward the passive figure (TANK-14) |
| Light | POW-23 | not yet designed (POW-23) |

When each draws is set by another system: a leg while it moves (the landing legs'); a radiator pump by the heat it rejects (the thermal model's); an antenna while in relay mode or originating (comms'); the thermometer while it observes (science's). Each one's class is POW-18's.

## 5. What there is to know, and what the player controls, in flight

**POW-26.** In flight these figures exist for the player to read:
- *Generation*: for each solar panel, what it gives now and what it could give now (zero in shadow or folded), and the panels' total and their rating now; for each RTG, its output, what is left of its output when new, and the loss expected over the next Kerbin year; for each fuel cell, its output against its rating, whether it is running or standing by, whether want of anywhere for its heat holds it back (POW-14), and the level of its reactant store and whether it is refilling; for each constant generator, its output.
- *Consumption*: for every consumer, its draw; for each reaction wheel, its torque and its energy store; for an ion engine, why it tripped; for each cryocooler, its stage, heat and boil-off; for the landing legs, how many are moving.
- *Storage*: the vessel's total charge, stored against capacity, and its net rate; each battery's charge and rate.

**POW-61.** Each consumer has what it asks and what it gets; when the bus is short, there is how much of the demand is not served.

**POW-62.** A level that belongs to a producer has a time to its bound: a fuel cell's reactant store, time to empty or to full; a moving panel's position, time to fully out or folded; an RTG's output against new, as a fraction.

**POW-27.** In flight the player can extend or retract each deployable solar panel (POW-12), and extend every folded panel of the vessel at once, or retract every extended panel that can be retracted. The player can also switch each light (POW-23) and set each cryocooler's stage (TANK-53).

## 6. In the editor

**POW-69.** In the editor a deployable panel is folded when the player places it. The player can extend or fold it there, to see the craft either way; this changes nothing else, and it launches folded (POW-12).

**POW-28.** In the editor the craft has a power budget from rated figures: generation (each panel's rating, each fuel cell's rating, each RTG's power when new, each constant generator's output) against consumption (avionics, each wheel's recharge rating, lights, ion engines at full, antennas with relay mode enabled, cryocoolers at their highest stage, radiator pumps at full, at their larger cooling, landing-leg motors at full), and storage as each battery's capacity and their total. Panels are counted at their full rating whatever their orientation and however they are posed.

**POW-60.** The editor's budget also has the balance at rated figures (a surplus or a deficit) and how long the batteries alone carry the rated loads with no generation (their capacity over the rated consumption; none with no battery).
