# Power

Electrical power: the vessel's bus, batteries, what generates power (solar panels, RTGs, fuel cells), what consumes it and who is served first when there is not enough, what each kind of device does when it is short, and what the player can control. How rules are written and kept: [`README.md`](README.md). Cryocoolers are in [`tanks.md`](tanks.md) (TANK-13 to TANK-15); the ion engine is ENG-18 in [`engines.md`](engines.md).

Units: electric charge is joules (J), its rate watts (W). 1 Wh = 3600 J.

## 1. The bus

**POW-1.** A vessel has one electrical bus. Every battery, generator and consumer on the vessel is on it, wherever it sits on the craft; there is no wiring. Stored charge is joules; every flow is watts.

**POW-2.** Generation is used before batteries are drawn on. Surplus generation charges the batteries; once they are full, generators are turned down to what is used. Power is never wasted or vented.

## 2. Batteries

**POW-3.** A battery is launched full.

**POW-4.** A battery charges and discharges at most at its rated rate, which is its capacity over one hour (a Z-100: 900 kJ, 250 W). A vessel's batteries together supply at most the sum of their rates, so a small pod's battery alone cannot carry a large load.

**POW-5.** Each part's battery holds:

| Kind | Part | Capacity, kJ | Capacity, Wh | Battery mass at 180 kJ/kg, kg | Avionics, W (POW-19) | Hours on avionics alone |
|---|---|---:|---:|---:|---:|---:|
| Battery | Z-100 Rechargeable Battery Pack (`batteryPack`) | 900 | 250 | 5 | — | — |
| Battery | Z-200 Rechargeable Battery Bank (`batteryBankMini`) | 1800 | 500 | 10 | — | — |
| Battery | Z-400 Rechargeable Battery (`ksp.r.largeBatteryPack`) | 3600 | 1000 | 20 | — | — |
| Battery | Z-1k Rechargeable Battery Bank (`batteryBank`) | 9000 | 2500 | 50 | — | — |
| Battery | Z-4K Rechargeable Battery Bank (`batteryBankLarge`) | 36000 | 10000 | 200 | — | — |
| Probe core | Probodobodyne QBE (`probeCoreCube`) | 180 | 50 | 1 | 2 | 25.0 |
| Probe core | RC-XS1 Remote Guidance Unit (`restock-drone-core-0625-1`) | 180 | 50 | 1 | 2 | 25.0 |
| Probe core | RC-001S Remote Guidance Unit (`probeStackSmall`) | 180 | 50 | 1 | 8 | 6.2 |
| Probe core | Probodobodyne Stayputnik (`probeCoreSphere.v2`) | 360 | 100 | 2 | 10 | 10.0 |
| Probe core | Probodobodyne OKTO (`probeCoreOcto.v2`) | 360 | 100 | 2 | 5 | 20.0 |
| Probe core | Probodobodyne HECS (`probeCoreHex.v2`) | 360 | 100 | 2 | 8 | 12.5 |
| Probe core | RC-L01 Remote Guidance Unit (`probeStackLarge`) | 360 | 100 | 2 | 25 | 4.0 |
| Probe core | RC-M001 Remote Guidance Unit (`restock-drone-core-1875-1`) | 360 | 100 | 2 | 8 | 12.5 |
| Probe core | Probodobodyne HECS2 (`HECS2.ProbeCore`) | 900 | 250 | 5 | 15 | 16.7 |
| Probe core | MK2 Drone Core (`mk2DroneCore`) | 900 | 250 | 5 | 20 | 12.5 |
| Probe core | Probodobodyne RoveMate (`roverBody.v2`) | 900 | 250 | 5 | 25 | 10.0 |
| Probe core | RC-XL001 Remote Guidance Unit (`restock-drone-core-375-1`) | 1800 | 500 | 10 | 40 | 12.5 |
| Probe core | MPO Probe (`MpoProbe`) | 9000 | 2500 | 50 | 30 | 83.3 |
| Probe core | MTM Stage (`MtmStage`) | 18000 | 5000 | 100 | 40 | 125.0 |
| Crewed | Mk1 Command Pod (`mk1pod.v2`) | 900 | 250 | 5 | 75 | 3.3 |
| Crewed | SP-1 'Clementine' Reentry Module (`restock-pod-sphere-1`) | 900 | 250 | 5 | 75 | 3.3 |
| Crewed | Mk1 Cockpit (`Mark1Cockpit`) | 1800 | 500 | 10 | 50 | 10.0 |
| Crewed | Mk1 Inline Cockpit (`Mark2Cockpit`) | 1800 | 500 | 10 | 75 | 6.7 |
| Crewed | SP-2 'Tangerine' Reentry Module (`restock-pod-sphere-2`) | 1800 | 500 | 10 | 100 | 5.0 |
| Crewed | Mk1 Lander Can (`landerCabinSmall`) | 2700 | 750 | 15 | 60 | 12.5 |
| Crewed | SP-3 'Mandarin' Reentry Module (`restock-pod-sphere-3`) | 2700 | 750 | 15 | 125 | 6.0 |
| Crewed | Mk2 Cockpit (`mk2Cockpit.Standard`) | 3600 | 1000 | 20 | 75 | 13.3 |
| Crewed | Mk2 Lander Can (`mk2LanderCabin.v2`) | 3600 | 1000 | 20 | 75 | 13.3 |
| Crewed | Mk2 'Acorn' Command Pod (`restock-mk2-pod`) | 3600 | 1000 | 20 | 75 | 13.3 |
| Crewed | Mk2 Inline Cockpit (`mk2Cockpit.Inline`) | 4500 | 1250 | 25 | 75 | 16.7 |
| Crewed | PPD-12 Cupola Module (`cupola`) | 5400 | 1500 | 30 | 100 | 15.0 |
| Crewed | Mk1-3 Command Pod (`mk1-3pod`) | 9000 | 2500 | 50 | 150 | 16.7 |
| Crewed | Mk3 Cockpit (`mk3Cockpit.Shuttle`) | 9000 | 2500 | 50 | 100 | 25.0 |

Every capacity is a round mass of battery at 50 Wh/kg (180 kJ/kg), chosen by the part's class and role, and its rate is one hour (POW-4). For the battery parts that mass is the part's own. For pods and cores it is set by class: small cores 50 Wh (QBE, RC-XS1, RC-001S); cores 100 Wh (Stayputnik, OKTO, HECS, RC-L01, RC-M001); large cores 250 Wh (HECS2, MK2 Drone Core, RoveMate) and 500 Wh (RC-XL001); one-seat capsules 250 Wh (Mk1, SP-1); cockpits and larger cabins in steps of 250 Wh up to 2500 Wh (Mk1-3, Mk3 Cockpit), with more headroom than probe cores of the same size; the SP pods scale with their seats (250, 500, 750 Wh); the two science probes, sized for orbiter missions, 2500 and 5000 Wh. Every value is deliberate. None is derived from another figure of the part, and none is to be put on a rule of so many joules per unit of anything.

**POW-6.** All of a vessel's batteries are one pool and drain equally. No battery is drawn on before another, whatever stage it is on and whatever staging drops first: they discharge in proportion to the charge each holds and charge in proportion to the room each has left, each within its rate (POW-4).

**POW-7.** Each battery has a low-charge alarm: raised when it falls to 10 % of its capacity, cleared when it has risen back to 15 %. The vessel's charge is low while any battery's alarm is raised.
Open: which low-charge warning holds: this alarm per battery at 10 % (cleared at 15 %), with one level of severity, or POW-8's caution below 30 % and alert below 10 % on the total and on each battery?

**POW-8.** The vessel's total charge, and each battery's, has a severity: a caution below 30 % of capacity and an alert below 10 %. The severity changes exactly when the level crosses a threshold either way; a level exactly on a threshold counts as below it while falling. POW-7's alarm stands beside it.

## 3. Generation

**POW-9.** Solar panels and their rated power in full sun:

| Panel | Power, W | Tracks the sun | Deploys | Retracts in flight |
|---|---:|---|---|---|
| OX-STAT (`solarPanels5`) | 90 | no | no (fixed) | |
| SP-W 3x2 (`solarPanels1`) | 150 | yes | yes | yes |
| SP-L 1x6 (`solarPanels2`) | 150 | yes | yes | yes |
| OX-4L 1x6 (`solarPanels4`) | 230 | yes | yes | no |
| OX-4W 3x2 (`solarPanels3`) | 230 | yes | yes | no |
| OX-10C (`solarPanelOX10C`) | 430 | yes | yes | no |
| OX-10L 1x5 (`solarPanelOX10L`) | 430 | yes | yes | no |
| Gigantor XL (`largeSolarPanel`) | 4000 | yes | yes | yes |

The ratings are calibrated at 290 W/m², space-grade gallium arsenide.

**POW-10.** A panel makes power only while its vessel is in sunlight. A vessel is in shadow while any body stands between it and the Sun: the body it orbits, that body's moons, its parent, or any other, each taken as a sphere. Eclipses by moons are included. On the ground it is night while the Sun is below the horizon. Output does not depend on distance from the Sun.

**POW-11.** How much a vessel's panels give depends on how they face each other, not on where the vessel is actually pointing. The vessel is taken to be held at the best attitude for its own panel layout:
- a fixed panel gives its rating times the cosine of the sun's angle to its face;
- a tracking panel turns about its axis and gives its rating times the sine of the sun's angle to that axis;
- the vessel's output is the best total over every direction the sun could be in (200 directions sampled), and each panel is credited a share of it in proportion to its rating;
- only panels that are making power count (deployed, in sunlight).

One panel alone gives its full rating, to the resolution of the sampled directions (over 99 % for a fixed panel); four OX-STATs round a stack give between 120 and 128 W of their 360.

**POW-12.** A deployable panel (all but the OX-STAT) is extended in the editor, and every launch starts with it folded. It makes power only once fully extended. In flight the player extends it, and retracts it if it is retractable; each takes the length of its animation, and a retracting panel goes on making power until it is folded. A panel that is moving takes no command until the move ends. The player acts on one panel at a time, or on all the vessel's panels at once (POW-27); acting on a panel does not act on its symmetry counterparts.

**POW-13.** The PB-NUK RTG gives 125 W when new and decays with plutonium-238's half-life of 32 032 days (87.7 years), in steps of 0.1 % of its output, one about every 46.2 days: its output is 125 W × 0.999 to the power of the whole steps since it first flew, a step every half-life × log₂(1/0.999). Its age counts from the first moment it flies, and is saved. Its 1875 W of waste heat belongs to the thermal model.

**POW-14.** Fuel cells burn liquid hydrogen and liquid oxygen from the tanks their stage can draw from (STAGE-17):

| Part | Power, W | Liquid hydrogen at full power, L/s | Liquid oxygen at full power, L/s |
|---|---:|---:|---:|
| Fuel Cell (`FuelCell`) | 2500 | 0.000496 | 0.000231 |
| Fuel Cell Array (`FuelCellArray`) | 12000 | 0.002381 | 0.001111 |

**POW-15.** A fuel cell runs by itself. It starts when the vessel's total battery charge falls below 20 % and stops when it rises above 80 %. On a vessel with no battery it runs all the time. The player has no switch and cannot change the thresholds; they are per part, in its definition. The thresholds are gameplay in their own right. Their purpose: a fuel cell is not used through an ordinary night. While the panels give nothing the batteries take up the slack until the sun comes back, and the cell starts only when the load is too great for them to last. When the vessel's structure changes or a game is loaded, the cell is set afresh against the thresholds: on below 20 %, off above 80 %.

**POW-16.** A fuel cell holds a small store of reactants of its own, launched full: 1.466 L for the single cell, 5.864 L for the array. It runs from that store and refills it from the tanks at 0.1466 L/s (array 0.5864 L/s) whenever it falls to 10 %, until full. So a cell keeps running for about half an hour after its tanks run dry (33 min for the single cell, 28 min for the array). The store is saved. Refilling is a load of the low class (POW-18), drawing the reactants from the tanks of the cell's stage in the cell's proportions.

**POW-41.** Sources are used in a fixed order; the player does not set it. When more power is available than is wanted, a fuel cell is turned down before solar panels and RTGs, including while the cell is switched on: if the sun returns while it runs, the panels carry what they can and the cell is turned down by as much. Precisely:
- Loads are served first, by class (POW-18). Producers then run as hard as their output can be taken, in order: solar panels and RTGs first, fuel cells after them. Within each of the two every producer is turned down by the same fraction of what it is asked for (a solar panel is asked for its layout's share in sunlight, POW-11; an RTG for its decayed output, POW-13).
- "Taken" means by a load or by a battery charging. A battery charges at most at its rate (POW-4), and the batteries charge as one pool (POW-6). So a switched-on fuel cell gives the loads' demand plus what the batteries can take, less what panels and RTGs give: with the sun back, the cell is turned down by the panels' output. It reaches nothing only when panels and RTGs alone cover the loads and every battery's charge rate (or the batteries are full). It does not charge batteries in preference to the panels.
- Batteries are drawn on last: never while a producer could still give more, so no battery discharges while a switched-on cell has output to spare; a battery discharges only for what the producers cannot give at their limits, the cell's included. A battery is never charged from another.
- The switch itself is POW-15's, on the batteries' total, and is not affected by any of this.

Open: may the player set the order producers are used in, or is it fixed?

**POW-40.** Until KSP has said which way every panel of a vessel faces, the layout is not known and every panel gives its full rating in sunlight.

**POW-42.** A panel whose animation KSP has not described unfolds and folds at once.

## 4. Consumers and who is served first

**POW-18.** When the bus cannot supply every consumer, consumers are served by class, a higher class first; a lower class gets only what the higher ones leave. Within a class a shortage is shared so that every consumer gets the same fraction of what it asks. There are three classes, fixed per kind of device; the player does not set them:

| Class | Electrical consumers in it |
|---|---|
| First (served first; the last to drop out) | avionics of pods and cores (POW-19) |
| Second | radiator pumps (POW-24); cryocoolers (TANK-15); landing-leg motors (POW-24) |
| Third (served last; the class of any consumer not named) | reaction-wheel recharging (POW-22); lights (POW-23); ion engines (ENG-18); the thermometer (POW-24); test loads (POW-21); the refilling of a fuel cell's reactant store (POW-16) |

Engines draw propellant, not power, and for propellant they are served between the second and third classes: where a fuel cell's reactant refill and an engine draw on the same tanks, the engine is served first.

**POW-19.** Every pod, cockpit and probe core draws power for its avionics all the time, in flight and on the pad: from 2 W (QBE, RC-XS1) to 150 W (Mk1-3). The values are in POW-5's table, and also: OKTO2 5 W.

**POW-20.** Running out of power takes nothing away from the player: a vessel with a pod or probe core can be flown however flat its batteries. Starved avionics simply get less power than they ask, with no other effect.
Open: should a vessel whose avionics are starved lose control, as the old code's comments intended ("eventually")?

**POW-21.** Every pod and probe core has a 1000 W test load the player can switch on and off in flight, part by part, to drain the bus. It is off at every launch, load and quickload, is never saved, is served in the low class, and is not counted in the editor's budget (POW-28).
Open: is the test load a player feature, a debugging aid kept out of part data, or dropped?

**POW-22.** A reaction wheel draws its rated power for each axis at full torque, so up to three times its rating with all three axes at full. Each wheel has its own energy store of 10 s at its rating, launched full, which it runs from; it recharges from the bus at its rating, starting when the store falls to 10 % and stopping when full. Recharging is in the low class. A wheel loses torque only when its store is empty and the bus cannot keep up, in proportion to what it gets. Ratings are 50 W per kN·m of torque, averaged over the axes:

| Wheel | Torque, kN·m (pitch / yaw / roll) | Power, W |
|---|---|---:|
| OKTO | 0.3 | 15 |
| HECS, RC-001S | 0.5 | 25 |
| RC-L01 | 1.5 | 75 |
| Mk1 Lander Can | 3 | 150 |
| Mk1 pod, Mk2 'Acorn', Small Inline Reaction Wheel | 5 | 250 |
| MPO | 6 | 300 |
| MK2 Drone Core | 15 / 3 / 3 | 350 |
| Cupola | 9 | 450 |
| HECS2, Mk1 Cockpit, Mk1 Inline Cockpit | 10 | 500 |
| MTM | 12 | 600 |
| Mk1-3, Mk2 Cockpit, Mk2 Inline Cockpit, Mk2 Lander Can, Advanced Inline Stabilizer | 15 | 750 |
| ReStock Plus: Small Radial Gyroscope | 2.5 | 125 |
| ReStock Plus: Medium Reaction Wheel Assembly | 22.5 | 1125 |
| Advanced Reaction Wheel Module, Large | 30 | 1500 |
| Mk3 Cockpit | 40 / 40 / 20 | 1666 |
| ReStock Plus: RC-XS1, RC-M001, RC-XL001 | 0.25, 1, 30 | 12.5, 50, 1500 |

What drains a wheel's store is the torque attitude control asks of it.

**POW-23.** The Illuminator Mk1 spotlight draws 50 W, all the time, from launch. The player has no switch, and it gives no light.
Open: are lights to be designed: a switch, light given, a class of their own?

**POW-24.** Other consumers, and what a shortage does to each:

| Device | Draw | Class | Short of power |
|---|---|---|---|
| Landing legs (LT-1, LT-2, LT-05) | 30, 80, 200 W while moving, nothing at rest | High | the leg moves slower, and stops where it is with no power |
| Radiator pumps (folding radiators) | 2.5 × 10⁻⁶ W per W of cooling: at most 0.0175, 0.0875 and 0.175 W for the three sizes; fixed panels none | Critical | cooling falls with it |
| Thermometer | 10 W while it is observing | Low | nothing: the observation goes on |
| Ion engine | ENG-18 | Low | thrust falls (ENG-18) |
| Avionics | POW-19 | High | nothing (POW-20) |
| Cryocoolers | TANK-13 | High | boil-off rises toward the passive figure (TANK-14) |
| Lights | POW-23 | Low | nothing |

Each draw is set by another system: a leg draws only while it moves (the landing legs'); a radiator pump's draw is per watt of heat it rejects (the thermal model's); the thermometer draws while it observes (science's).

**POW-25.** Antennas draw no power: their transmit power is a figure in the link budget, not a load on the bus. (Engines generate none either: ENG-25.)

## 5. What there is to know, and what the player controls, in flight

**POW-26.** In flight these figures exist for the player to read:
- *Generation*: for each solar panel, what it gives now and what it could give now (zero in shadow or folded), and the panels' total and their rating now; for each RTG, its output, what is left of its output when new, and the loss expected over the next Kerbin year; for each fuel cell, its output against its rating, whether it is running or standing by, and the level of its reactant store and whether it is refilling.
- *Consumption*: for every consumer, its draw; for the OKTO2, its store of commands; for each reaction wheel, its torque and its energy store; for an ion engine, why it tripped; for each cryocooler, its stage, heat and boil-off; for the landing legs, how many are moving.
- *Storage*: the vessel's total charge, stored against capacity, and its net rate; each battery's charge and rate.

**POW-61.** Each consumer has what it asks and what it gets; when the bus is short, there is how much of the demand is not served.

**POW-62.** A level that belongs to a producer has a time to its bound: a fuel cell's reactant store, time to empty or to full; a moving panel's position, time to fully out or folded; an RTG's output against new, as a fraction.

**POW-27.** In flight the player can extend or retract each deployable solar panel (POW-12), and extend every folded panel of the vessel at once, or retract every extended panel that can be retracted. The player can also switch each test load (POW-21) and set each cryocooler's stage (TANK-53).

## 6. In the editor

**POW-28.** In the editor the craft has a power budget from rated figures: generation (each panel's rating, each fuel cell's rating, each RTG's power when new) against consumption (avionics, each wheel's recharge rating, lights, ion engines at full, cryocoolers at their highest stage, radiator pumps at full, at their larger cooling, landing-leg motors at full; test loads not counted), and storage as each battery's capacity and their total. Panels are counted at their full rating whatever their orientation.

**POW-60.** The editor's budget also has the balance at rated figures (a surplus or a deficit) and how long the batteries alone carry the rated loads with no generation (their capacity over the rated consumption; none with no battery). Test loads are not counted (POW-21).

## 7. Noted, not rules

- **The OKTO2** is the only part with a SAS level and a store of commands from the ground (`NovaProbeModule`), and has no battery (`tools/stock-census/README.md` §10.2 item 4). Its store of commands is command and control, not power (ENG-12).
- **Fuel cells hold no charge of their own.** Their only store is their reactants (POW-16) (`tools/stock-census/README.md` §10.2).
