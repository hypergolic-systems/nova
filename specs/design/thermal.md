# Thermal

Heat on a vessel: what makes it, where it goes, radiators, coolant, evaporators, and how hot an RTG grows. How rules are written and kept: [`README.md`](README.md). Where a cryocooler's heat comes from is in [`tanks.md`](tanks.md) (TANK-13, TANK-14, TANK-52); an RTG's heat in [`power.md`](power.md) (POW-67), and a fuel cell's (POW-14); an ion engine's in [`engines.md`](engines.md) (ENG-18). Which tank volumes can hold coolant is in [`tanks.md`](tanks.md) (TANK-3).

Units: heat flows are watts (W), heat held is joules (J), temperatures are degrees Celsius (°C), thermal mass is joules per kelvin (J/K).

This spec names no part. Each radiator's, evaporator's and RTG's figures are in its part definition, and the coolant's in its resource definition (`specs/part-data.md`). Examples use hypothetical parts.

## 1. The heat bus

**THERM-1.** Each vessel has one heat bus, its coolant loop, at about 290 K. The parts that make heat put it on the bus; the vessel's radiators, and its evaporators (THERM-8), take it off. Both the parts that make heat and radiators come with their lines filled, so a radiator needs no coolant aboard to work. With none aboard the bus holds nothing: what goes on it is, at every moment, what the radiators take, so a heat source runs only as far as there is radiator capacity for its heat. Coolant aboard gives the bus a heat capacity (THERM-7). What the bus has to share out is room for heat, which is called *cold* here: heat sources use it, radiators provide it, and coolant stores it. Radiators provide it only as heat sources ask for it or as warm coolant has room for it, and no power source runs only to give a radiator something to reject. That is about heat: a radiator's pump (THERM-2) is a load like any other, and may draw on a fuel cell.

**THERM-7.** Ammonia is the coolant, and all of it aboard a vessel is coolant, whichever tanks it is in and whatever stage they belong to; nothing burns it. It gives the bus a heat capacity: litres held × density × specific heat × the swing from cold to warm, which for ammonia (0.6 kg/L, 4700 J/kg·K, 40 K) is 113 kJ/L. All of it is at one temperature, so a vessel's coolant has one figure, from 0 % (cold) to 100 % (warm).
- A craft launches with its coolant cold. The capacity follows what its tanks are launched with, not their size; a tank of ammonia launched empty gives none.
- Heat beyond what the radiators take warms the coolant, at a constant rate for a constant load. A load within the radiators' rating leaves it cold.
- While it is warm at all the radiators run at their full rating, not in proportion to how warm it is, and what they have to spare cools it, until it is cold.
- At 100 % it takes no more: heat sources are held to what the radiators take, in the order of THERM-5, as with no coolant. Nothing worse happens.
- When a vessel comes apart each piece keeps the same percentage, with the ammonia in its own tanks. A tank that is dropped, or destroyed, takes its share of the capacity and of the heat with it, and a piece with no ammonia has no coolant.

100 L of ammonia (60 kg) takes in 11.3 MJ: with 1.5 kW of heat and 500 W of radiators it is warm after 11 280 s, a little over three hours. With the heat off, the 500 W of radiators cool it again in 22 560 s.

## 2. Radiators

**THERM-2.** A radiator takes up to its rating off the heat bus. Its rating lies between its vacuum figure, less what sunlight costs it, and its figure at one atmosphere, in proportion to the ambient pressure up to one atmosphere: at one atmosphere sunlight costs it nothing. Pressure is handed to the simulation in steps of 0.05 atmosphere, the nearest one. A radiator with a pump draws its definition's watts of electricity for each watt it rejects (POW-24); one starved of power rejects that much less.

A radiator of 1 kW in vacuum, with a pump of 0.01 W per watt, rejecting 400 W draws 4 W.

What sunlight costs a radiator depends on how it is mounted, at the one attitude the vessel's panels and radiators are rated at together ([`power.md`](power.md) POW-11), and never on where the vessel is pointing. With S the strength of sunlight against that at Kerbin's mean distance (POW-10) and θ the sun's angle to its face:
- a flat fixed radiator rejects from its outward face, and sunlight on that face costs it 0.377 × S × cos θ of its vacuum figure; with the sun behind it, nothing;
- a fixed fin has two broad faces, one of which the sun can reach: sunlight costs it half as much, 0.19 × S × |cos θ|;
- a folding radiator turns edge-on to the sun: sunlight costs it nothing at any attitude;
- sunlight never costs more than the whole vacuum figure, and in shadow it costs nothing.

(0.377 is the tenth of 1361 W/m² that the face takes in, over the 361 W/m² it radiates at 290 K with an emissivity of 0.9.) A fixed radiator's definition says whether it has one face or two. Which way it faces is the thinnest side of the part's box as KSP reports it, for a flat one pointing away from where the part attaches. Until that is known, sunlight costs it nothing.

A flat radiator of 1 kW with the sun full on it rejects 623 W at Kerbin, nothing at Moho, and 1 kW at either in shadow.

**THERM-3.** A fixed radiator is always out. A folding one starts a flight folded and rejects nothing until it is extended; the player extends and retracts it in flight, and it keeps rejecting until it has folded. Extending and retracting take the length of its animation; one whose animation KSP has not described does both at once.

## 3. Evaporators

**THERM-8.** An evaporator boils ammonia overboard and so takes heat off the bus, up to its rating. It draws no power, gives no thrust and works at any ambient pressure.
- The player switches it on and off in flight. It launches off and never switches itself on.
- While it is on it takes what the radiators leave, up to its rating, including the heat already in the coolant. With the coolant cold and the radiators coping it spends nothing.
- It spends the heat it takes ÷ (density × heat of evaporation) of ammonia, which at 1.2 MJ/kg is 720 kJ/L, from all the vessel's tanks of it in proportion to what they hold, whatever stage they belong to.
- What has boiled is gone, with its mass, its heat capacity and the warmth it had. The coolant's percentage (THERM-7) changes only as heat goes in or out of what is left: it does not jump. The capacity is handed to the simulation in steps of 1 % of what the vessel's ammonia tanks can hold, or the last of it; when nothing evaporates any more it is that of what the tanks hold.
- With no ammonia left it does nothing, the vessel has no coolant, and heat sources are held to the radiators as with none (THERM-1).

Venting warm coolant without boiling it would do nothing: it takes heat and capacity in proportion. Boiling cools what stays. With nothing else going on, coolant that is all warm is cold again when about a seventh of it has boiled: 100 L with an evaporator of 10 kW, in 17 minutes, with 85 L left.

An evaporator of 10 kW on a vessel with 1.5 kW of heat, 500 W of radiators and cold coolant takes 1 kW and spends 5 L an hour.

## 4. RTG heat

**THERM-4.** An RTG's decay heat, less what becomes electricity, warms its own mass; its temperature is the heat its mass holds over its thermal mass. It sheds heat by itself in proportion to how hot it is, up to its rejection figure at its temperature limit (between its vacuum and one-atmosphere figures by pressure, as THERM-2), and passes up to its outlet limit to the vessel's heat bus. At its limit the rest of its heat is lost, and nothing worse happens.

An RTG making 1875 W of waste heat that can shed 1800 W by itself, with no radiator, warms until it sheds the 1800 W; if 1800 W is all it can shed at its limit, it reaches its limit and holds there. With a radiator that takes its last 75 W, it stays cool.
Open: does an RTG at its limit take damage?

## 5. Who is served first

**THERM-5.** An RTG sheds what it can by itself before it puts anything on the bus. On the bus, an RTG's heat and an ion engine's (ENG-18) take the radiators' capacity before anything else. A fuel cell's heat (POW-14) has the place of the loads its power is for: first the heat of making the avionics' power, then cryocoolers, then the heat of making power for the lesser loads. So avionics on a fuel cell outlast the coolers. A cryocooler that gets less than its heat runs that much less (TANK-14). Cryocoolers also come after the avionics for electricity: they are in the second power class (POW-18), so when power is short the avionics have theirs before any cooler runs.

## 6. What there is to know

**THERM-6.** For each RTG: the heat it makes now, what it sheds by itself, what it passes to the radiators, its temperature against its limit, and how long until it reaches its limit when it is warming. For each radiator: what it rejects against its rating where the vessel is, in sunlight or shadow and in the air about it, its best rating anywhere, its pump's draw, and, for a folding one, whether it is out, folded or moving. For each fuel cell: its heat, and whether it is held back: asked for more than it gives, with the reactants to give it, for want of anywhere for its heat to go (POW-14). For the coolant: how many litres, how warm it is, whether it is warming or cooling, and how long until it is all warm or cold at the present rates. For each evaporator: whether it is on, the heat it takes against its rating, and the ammonia it spends. For each cryocooler: its heat, against the heat it would give at the stage it is set to. For the vessel: the heat made and the heat rejected, against what the radiators that are out could reject.

These totals are the heat bus's, and they balance: heat made is heat rejected, plus what the evaporators take, plus what the coolant takes in.
- Heat *made* is what goes on the bus: fuel cells' and coolers' heat, an ion engine's, and what RTGs pass on. What an RTG sheds by itself, warms its own mass with or loses at its limit is not in it.
- Heat *rejected* is what the radiators take. What the evaporators take is counted by itself.
- Heat the coolant takes in is neither made nor rejected; nor is what it gives back made again, so cooling coolant shows as more rejected than made.

**THERM-9.** In the editor the craft has a thermal budget from rated figures, everything at full and everything that unfolds out, in vacuum:
- the heat made: each fuel cell's at its rating, each cryocooler's at its highest stage, each ion engine's at full throttle, and what each RTG when new has beyond what it can shed by itself;
- what the radiators reject, by the rules of THERM-2 with the craft's own mountings: in shadow, and in sunlight at Kerbin's distance;
- the coolant's capacity, from the ammonia the craft is launched with, and the evaporators' ratings;
- how far the heat made goes beyond the radiators in sunlight, or how much they have to spare; and, where it goes beyond them, how long the coolant alone takes the difference, from cold, with no evaporator on.

A fuel cell is counted at its full rating here as in the power budget (POW-28), so a craft whose cells never run at full is better off than its budget. The budget states figures and gives no advice.

A craft with 1667 W of heat, 1 kW of radiators in sunlight and 100 L of ammonia is 667 W beyond its radiators, and its coolant takes that for 16 900 s, 4.7 hours.
